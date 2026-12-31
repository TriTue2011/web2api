//! Cửa webhook chung của lõi: `POST /api/webhook/{module}/{ma}`.
//!
//! Tuyến mở có bù đắp bảo mật: chặn khoá khách Bearer, giới hạn IP sai xác thực,
//! so sánh bí mật theo thời gian hằng (kèm bí mật giả khi module không tồn tại),
//! kiểm chữ ký HMAC-SHA256 trên thân thô, trần kích thước đọc trước khi phân tích,
//! chống phát lại FIFO theo `(module, id_su_kien)`, hạn dòng + trần đồng thời theo
//! module, đóng dấu `nguon_ngoai: true`, và chuyển tiếp `tin_vao` tới cổng kênh vào.

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::fmt::Write as _;
use std::net::IpAddr;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use axum::Router;
use axum::body::{Body, to_bytes};
use axum::extract::{Path, Request, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::Response;
use axum::routing::post;
use hmac::{Hmac, Mac};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::Sha256;

use crate::AppState;
use crate::crypto::{sha256_hex, so_bang_thoi_gian_hang};
use crate::kho::{doc_bi_mat_module_json, nap_snapshot_va_model};
use crate::loi::LoiApi;
use crate::quan_tri::gui_ra::BoxFuture;
use crate::quan_tri::kenh_vao;
use crate::quan_tri::tien_ich::{env_f64, gan_no_store, json_no_store, loi_no_store};
use crate::ssrf::kiem_va_phan_giai_url_cong_khai;
use crate::xac_thuc_web::{chan_khach, ghi_sai_ip_xac_thuc, kiem_gioi_han_ip_xac_thuc};

type HmacSha256 = Hmac<Sha256>;

const TRAN_MAC_DINH_BYTE: usize = 65_536;
const TTL_PHAT_LAI: Duration = Duration::from_secs(600);
const TRAN_PHAT_LAI: usize = 10_000;
const CUA_SO_HAN_DONG: Duration = Duration::from_secs(60);
const TRAN_TIN_VAO_MOI_LAN: usize = 20;
const MA_GIA: &str = "0000000000000000000000000000000000000000000000000000000000000000";

/// Cấu hình webhook khai trong manifest của module hoặc provider Rust.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CauHinhWebhook {
    pub bi_mat: Option<String>,
    pub chu_ky: Option<String>,
    pub thuat_toan: String,
    pub tran_byte: Option<usize>,
}

impl Default for CauHinhWebhook {
    fn default() -> Self {
        Self {
            bi_mat: None,
            chu_ky: None,
            thuat_toan: "hmac-sha256".to_string(),
            tran_byte: Some(TRAN_MAC_DINH_BYTE),
        }
    }
}

/// Phân tích khối `webhook` trong `manifest.json` của module.
pub fn cau_hinh_webhook_tu_value(val: &Value) -> Option<CauHinhWebhook> {
    let obj = val.as_object()?;
    let bi_mat = obj
        .get("bi_mat")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let chu_ky = obj
        .get("chu_ky")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let thuat_toan = obj
        .get("thuat_toan")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("hmac-sha256")
        .to_string();
    let tran_byte = obj
        .get("tran_byte")
        .and_then(Value::as_u64)
        .filter(|&n| n > 0)
        .and_then(|n| usize::try_from(n).ok());
    Some(CauHinhWebhook {
        bi_mat,
        chu_ky,
        thuat_toan,
        tran_byte,
    })
}

/// Giao diện trừu tượng cho module xử lý webhook trong máy chủ Rust.
pub trait WebhookProvider: Send + Sync {
    fn id(&self) -> &str;
    fn cau_hinh(&self) -> CauHinhWebhook;
    fn id_su_kien(&self, body: &Value) -> Option<String> {
        let _ = body;
        None
    }
    fn xu_ly(&self, payload: Value) -> BoxFuture<'_, Result<Value, String>>;
}

#[derive(Default)]
struct BoDemWebhook {
    dang_giu: HashSet<(String, String)>,
    da_thay: HashMap<(String, String), Instant>,
    thu_tu_thay: VecDeque<(String, String)>,
    han_dong: HashMap<String, VecDeque<Instant>>,
    dang_chay: HashMap<String, usize>,
}

/// Trạng thái trong bộ nhớ của cổng webhook. Sao chép rẻ để tác vụ nền giữ được.
#[derive(Default, Clone)]
pub struct TrangThaiWebhook {
    providers: Arc<Mutex<BTreeMap<String, Arc<dyn WebhookProvider>>>>,
    bo_dem: Arc<Mutex<BoDemWebhook>>,
}

impl TrangThaiWebhook {
    pub fn moi() -> Self {
        Self::default()
    }

    /// Đăng ký hoặc ghi đè một nhà cung cấp webhook (dùng khi tích hợp hoặc kiểm thử).
    pub fn dang_ky(&self, provider: Arc<dyn WebhookProvider>) {
        let id = provider.id().to_string();
        giu(&self.providers).insert(id, provider);
    }

    /// Gỡ bỏ nhà cung cấp webhook theo `id`.
    pub fn bo_dang_ky(&self, id: &str) {
        giu(&self.providers).remove(id);
    }

    /// Lấy bản sao `Arc` của nhà cung cấp webhook nếu đã đăng ký.
    pub fn lay_provider(&self, id: &str) -> Option<Arc<dyn WebhookProvider>> {
        giu(&self.providers).get(id).cloned()
    }

    /// Xoá trạng thái chống phát lại, hạn dòng và đồng thời (dùng trong kiểm thử).
    pub fn dat_lai_trang_thai(&self) {
        let mut b = giu(&self.bo_dem);
        b.dang_giu.clear();
        b.da_thay.clear();
        b.thu_tu_thay.clear();
        b.han_dong.clear();
        b.dang_chay.clear();
    }
}

fn giu<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

struct GiuDongThoiWebhook<'a> {
    trang_thai: &'a TrangThaiWebhook,
    module: String,
}

impl Drop for GiuDongThoiWebhook<'_> {
    fn drop(&mut self) {
        let mut b = giu(&self.trang_thai.bo_dem);
        if let Some(dem) = b.dang_chay.get_mut(&self.module) {
            *dem = dem.saturating_sub(1);
            if *dem == 0 {
                b.dang_chay.remove(&self.module);
            }
        }
    }
}

/// Kiểm tra URL webhook ra ngoài an toàn chống SSRF (chặn RFC1918/ULA/loopback/link-local/metadata/CGNAT/userinfo).
pub async fn kiem_url_webhook_an_toan(
    raw: &str,
    cho_phep_loopback: bool,
) -> Result<(reqwest::Url, String, u16, IpAddr), String> {
    kiem_va_phan_giai_url_cong_khai(raw, cho_phep_loopback).await
}

fn tran_than_mb() -> f64 {
    env_f64("WEB2API_WEBHOOK_THAN_TOI_DA_MB", 1.0)
}

fn tin_phut() -> usize {
    env_f64("WEB2API_WEBHOOK_TIN_PHUT", 60.0).floor().max(0.0) as usize
}

fn dong_thoi_toi_da() -> usize {
    env_f64("WEB2API_WEBHOOK_DONG_THOI", 4.0).floor().max(0.0) as usize
}

const TRAN_THOI_GIAN_GIAY: f64 = 3600.0;

fn thoi_gian_giay() -> f64 {
    env_f64("WEB2API_WEBHOOK_THOI_GIAN_GIAY", 30.0).min(TRAN_THOI_GIAN_GIAY)
}

fn mb_sang_byte(mb: f64) -> usize {
    let raw = mb * 1024.0 * 1024.0;
    if !raw.is_finite() || raw <= 0.0 {
        return 1;
    }
    let tran_max = 1024.0 * 1024.0 * 1024.0 * 4.0;
    if raw >= tran_max {
        usize::MAX
    } else {
        raw.floor() as usize
    }
}

fn phan_hoi_trong(status: StatusCode) -> Response {
    let mut resp = Response::new(Body::empty());
    *resp.status_mut() = status;
    gan_no_store(&mut resp);
    resp
}

fn ghi_nhat_ky(
    state: &AppState,
    module: &str,
    ket_qua: &str,
    do_dai: usize,
    id_su_kien: Option<&str>,
    ms: f64,
) {
    let muc = if matches!(ket_qua, "ok" | "phat_lai") {
        "thong_tin"
    } else {
        "canh_bao"
    };
    let mut them = BTreeMap::new();
    them.insert("module".to_string(), Value::String(module.to_string()));
    them.insert("ket_qua".to_string(), Value::String(ket_qua.to_string()));
    them.insert("do_dai".to_string(), json!(do_dai));
    them.insert("ms".to_string(), json!(ms));
    if let Some(id) = id_su_kien {
        let bam = sha256_hex(format!("{module}:{id}").as_bytes());
        them.insert("id_bam".to_string(), Value::String(bam[..16].to_string()));
    } else {
        them.insert("id_bam".to_string(), Value::Null);
    }
    let tom_tat = format!("webhook {module} -> {ket_qua}");
    state
        .xac_thuc_web
        .ghi_nhat_ky(state, "webhook", muc, &tom_tat, them);
}

fn lay_bi_mat(state: &AppState, module: &str, khoa_bi_mat: &str) -> Option<String> {
    let val = match doc_bi_mat_module_json(&state.cau_hinh, module, state.bo_giai_ma.as_ref()) {
        Ok(Some(v)) => v,
        Ok(None) => return None,
        Err(e) => {
            tracing::warn!(module = %module, loi = %e, "Không đọc được kho bí mật webhook (đóng khi lỗi)");
            return None;
        }
    };
    val.as_object()
        .and_then(|o| o.get(khoa_bi_mat))
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

fn kiem_chu_ky(cfg: &CauHinhWebhook, bi_mat: &str, than_tho: &[u8], headers: &HeaderMap) -> bool {
    let Some(khai) = cfg.chu_ky.as_deref() else {
        return true;
    };
    let Some(ten_header_raw) = khai.strip_prefix("header:") else {
        return false;
    };
    let ten_header = ten_header_raw.trim();
    if ten_header.is_empty() {
        return false;
    }
    if cfg.thuat_toan != "hmac-sha256" {
        return false;
    }
    let mut gia_tri_opt: Option<&str> = None;
    for (k, v) in headers.iter() {
        if k.as_str().eq_ignore_ascii_case(ten_header) {
            gia_tri_opt = v.to_str().ok().map(str::trim);
            break;
        }
    }
    let Some(gia_tri) = gia_tri_opt.filter(|s| !s.is_empty()) else {
        return false;
    };

    let Ok(mut mac) = HmacSha256::new_from_slice(bi_mat.as_bytes()) else {
        return false;
    };
    mac.update(than_tho);
    let digest = mac.finalize().into_bytes();
    let mut ky_hex = String::with_capacity(64);
    for b in digest {
        let _ = write!(&mut ky_hex, "{b:02x}");
    }

    let ung_vien = if gia_tri
        .get(..7)
        .is_some_and(|p| p.eq_ignore_ascii_case("sha256="))
    {
        &gia_tri[7..]
    } else {
        gia_tri
    };
    so_bang_thoi_gian_hang(ung_vien.as_bytes(), ky_hex.as_bytes())
}

fn don_het_han_phat_lai(b: &mut BoDemWebhook, bay_gio: Instant) {
    loop {
        let nen_xoa = match b.thu_tu_thay.front() {
            None => false,
            Some(cu) => match b.da_thay.get(cu) {
                Some(&moc) => bay_gio.saturating_duration_since(moc) >= TTL_PHAT_LAI,
                None => true,
            },
        };
        if !nen_xoa {
            break;
        }
        if let Some(k) = b.thu_tu_thay.pop_front() {
            b.da_thay.remove(&k);
        }
    }
}

struct GiuMaPhatLai {
    trang_thai: TrangThaiWebhook,
    khoa: Option<(String, String)>,
}

impl Drop for GiuMaPhatLai {
    fn drop(&mut self) {
        // Kể cả khi yêu cầu bị huỷ trong lúc chờ module.
        if let Some(khoa) = &self.khoa {
            giu(&self.trang_thai.bo_dem).dang_giu.remove(khoa);
        }
    }
}

impl GiuMaPhatLai {
    fn xac_nhan(mut self) {
        let Some(khoa) = self.khoa.take() else {
            return;
        };
        let mut b = giu(&self.trang_thai.bo_dem);
        b.dang_giu.remove(&khoa);
        let bay_gio = Instant::now();
        don_het_han_phat_lai(&mut b, bay_gio);
        while b.da_thay.len() >= TRAN_PHAT_LAI {
            let Some(cu) = b.thu_tu_thay.pop_front() else {
                break;
            };
            b.da_thay.remove(&cu);
        }
        b.thu_tu_thay.push_back(khoa.clone());
        b.da_thay.insert(khoa, bay_gio);
    }
}

/// Kiểm tra và giữ mã dưới cùng một khoá. Chỉ mã đã xác nhận mới tính TTL.
fn giu_ma_phat_lai(
    trang_thai: &TrangThaiWebhook,
    module: &str,
    id_su_kien: Option<&str>,
) -> Option<GiuMaPhatLai> {
    let khoa = id_su_kien
        .filter(|s| !s.is_empty())
        .map(|id| (module.to_string(), id.to_string()));
    if let Some(k) = &khoa {
        let mut b = giu(&trang_thai.bo_dem);
        don_het_han_phat_lai(&mut b, Instant::now());
        if b.da_thay.contains_key(k) || !b.dang_giu.insert(k.clone()) {
            return None;
        }
    }
    Some(GiuMaPhatLai {
        trang_thai: trang_thai.clone(),
        khoa,
    })
}

fn kiem_han_dong(trang_thai: &TrangThaiWebhook, module: &str) -> Result<(), LoiApi> {
    let gioi_han = tin_phut();
    if gioi_han == 0 {
        return Err(LoiApi::new(
            429_u16,
            "Quá nhiều webhook cho module này — thử lại sau.",
            Some("rate_limit_error"),
            Some("rate_limit_exceeded"),
        )
        .voi_tieu_de("Retry-After", "60"));
    }
    let bay_gio = Instant::now();
    let mut b = giu(&trang_thai.bo_dem);
    let hang = b.han_dong.entry(module.to_string()).or_default();
    while let Some(&dau) = hang.front() {
        if bay_gio.saturating_duration_since(dau) >= CUA_SO_HAN_DONG {
            hang.pop_front();
        } else {
            break;
        }
    }
    if hang.len() >= gioi_han {
        let cho = hang
            .front()
            .map(|&dau| {
                let da_qua = bay_gio.saturating_duration_since(dau);
                CUA_SO_HAN_DONG
                    .saturating_sub(da_qua)
                    .as_secs()
                    .saturating_add(1)
            })
            .unwrap_or(1)
            .max(1);
        return Err(LoiApi::new(
            429_u16,
            "Quá nhiều webhook cho module này — thử lại sau.",
            Some("rate_limit_error"),
            Some("rate_limit_exceeded"),
        )
        .voi_tieu_de("Retry-After", cho.to_string()));
    }
    hang.push_back(bay_gio);
    Ok(())
}

fn giu_cho_dong_thoi<'a>(
    trang_thai: &'a TrangThaiWebhook,
    module: &str,
) -> Result<GiuDongThoiWebhook<'a>, LoiApi> {
    let gioi_han = dong_thoi_toi_da();
    let mut b = giu(&trang_thai.bo_dem);
    let dang = b.dang_chay.get(module).copied().unwrap_or(0);
    if dang >= gioi_han {
        return Err(LoiApi::new(
            429_u16,
            "Module đang bận xử lý webhook — thử lại sau.",
            Some("rate_limit_error"),
            Some("rate_limit_exceeded"),
        )
        .voi_tieu_de("Retry-After", "5"));
    }
    b.dang_chay.insert(module.to_string(), dang + 1);
    Ok(GiuDongThoiWebhook {
        trang_thai,
        module: module.to_string(),
    })
}

fn kiem_content_length(headers: &HeaderMap, tran: usize) -> Result<(), LoiApi> {
    let Some(val) = headers.get(header::CONTENT_LENGTH) else {
        return Ok(());
    };
    let s = val
        .to_str()
        .map_err(|_| {
            LoiApi::new(
                400_u16,
                "Header Content-Length không hợp lệ",
                Some("invalid_request_error"),
                Some("invalid_content_length"),
            )
        })?
        .trim();
    if s.is_empty() || !s.bytes().all(|b| b.is_ascii_digit()) {
        return Err(LoiApi::new(
            400_u16,
            "Header Content-Length không hợp lệ",
            Some("invalid_request_error"),
            Some("invalid_content_length"),
        ));
    }
    let chuan = s.trim_start_matches('0');
    let so_str = if chuan.is_empty() { "0" } else { chuan };
    let tran_str = tran.to_string();
    if so_str.len() > tran_str.len() || !so_str.parse::<usize>().is_ok_and(|n| n <= tran) {
        return Err(LoiApi::new(
            413_u16,
            format!("Thân webhook vượt trần {tran} byte (đổi bằng WEB2API_WEBHOOK_THAN_TOI_DA_MB)"),
            Some("invalid_request_error"),
            Some("request_too_large"),
        ));
    }
    Ok(())
}

/// Xử lý `POST /api/webhook/{module}/{ma}`.
pub async fn nhan_webhook(
    State(state): State<AppState>,
    Path((module, ma)): Path<(String, String)>,
    req: Request,
) -> Response {
    let bat_dau = Instant::now();
    let ms = || bat_dau.elapsed().as_secs_f64() * 1000.0;

    // 1. Chặn khoá khách Bearer trước mọi thứ.
    if let Err(loi) = chan_khach(&state, &req) {
        return loi_no_store(loi);
    }

    // 2. Chặn IP đã vượt ngưỡng sai xác thực.
    if let Err(loi) = kiem_gioi_han_ip_xac_thuc(&state, &req) {
        return loi_no_store(loi);
    }

    // 3. Tra cứu provider Rust hoặc module đang chạy có khai `webhook` trong manifest.
    let provider_opt = state.quan_tri.webhook.lay_provider(&module);
    let cfg_opt: Option<CauHinhWebhook> = if let Some(ref prov) = provider_opt {
        Some(prov.cau_hinh())
    } else {
        let snap = nap_snapshot_va_model(&state.cau_hinh.data_dir);
        if snap.dang_chay.contains(&module) {
            snap.catalog
                .get(&module)
                .and_then(|c| c.webhook.as_ref())
                .and_then(cau_hinh_webhook_tu_value)
        } else {
            None
        }
    };

    let Some(cfg) = cfg_opt else {
        // So sánh giả để cân bằng thời gian khi module không tồn tại.
        let _ = so_bang_thoi_gian_hang(ma.as_bytes(), MA_GIA.as_bytes());
        ghi_sai_ip_xac_thuc(&state, &req);
        ghi_nhat_ky(&state, &module, "khong_co", 0, None, ms());
        return phan_hoi_trong(StatusCode::NOT_FOUND);
    };

    // 4. Đọc bí mật từ `bi_mat/<module>.json` (đóng khi lỗi -> 503).
    let bi_mat_opt = cfg
        .bi_mat
        .as_deref()
        .filter(|s| !s.is_empty())
        .and_then(|khoa| lay_bi_mat(&state, &module, khoa));
    let Some(bi_mat) = bi_mat_opt else {
        ghi_nhat_ky(&state, &module, "thieu_cau_hinh", 0, None, ms());
        return loi_no_store(LoiApi::new(
            503_u16,
            "Webhook của module chưa được cấu hình bí mật",
            Some("server_error"),
            Some("webhook_chua_cau_hinh"),
        ));
    };

    // 5. So sánh bí mật trên URL theo thời gian hằng.
    if !so_bang_thoi_gian_hang(ma.as_bytes(), bi_mat.as_bytes()) {
        ghi_sai_ip_xac_thuc(&state, &req);
        ghi_nhat_ky(&state, &module, "sai_bi_mat", 0, None, ms());
        return phan_hoi_trong(StatusCode::NOT_FOUND);
    }

    // 6. Tách header + metadata (giữ `ConnectInfo` trong `extensions`) và đọc thân có trần.
    let (parts, body) = req.into_parts();
    let req_headers = parts.headers.clone();
    let req_meta = Request::from_parts(parts, Body::empty());

    let tran_module = cfg.tran_byte.unwrap_or(TRAN_MAC_DINH_BYTE).max(1);
    let tran_byte = mb_sang_byte(tran_than_mb()).min(tran_module).max(1);
    if let Err(loi) = kiem_content_length(&req_headers, tran_byte) {
        if loi.ma == 413 {
            ghi_nhat_ky(&state, &module, "vuot_tran", 0, None, ms());
        }
        return loi_no_store(loi);
    }
    let than_tho = match to_bytes(body, tran_byte).await {
        Ok(b) => b,
        Err(_) => {
            ghi_nhat_ky(&state, &module, "vuot_tran", 0, None, ms());
            return loi_no_store(LoiApi::new(
                413_u16,
                format!("Thân webhook vượt trần {tran_byte} byte (đổi bằng WEB2API_WEBHOOK_THAN_TOI_DA_MB)"),
                Some("invalid_request_error"),
                Some("request_too_large"),
            ));
        }
    };
    let do_dai = than_tho.len();

    // 7. Xác thực chữ ký HMAC-SHA256 trên thân thô nếu module khai `chu_ky`.
    if !kiem_chu_ky(&cfg, &bi_mat, &than_tho, &req_headers) {
        ghi_sai_ip_xac_thuc(&state, &req_meta);
        ghi_nhat_ky(&state, &module, "sai_chu_ky", do_dai, None, ms());
        return phan_hoi_trong(StatusCode::NOT_FOUND);
    }

    // 8. Phân tích JSON đối tượng (sai định dạng -> 404 trống).
    let parsed: Option<Value> = serde_json::from_slice(&than_tho).ok();
    let Some(Value::Object(mut payload_map)) = parsed else {
        ghi_nhat_ky(&state, &module, "sai_dinh_dang", do_dai, None, ms());
        return phan_hoi_trong(StatusCode::NOT_FOUND);
    };

    // 9. Chống phát lại theo `(module, id_su_kien)` (TTL 600s, trần 10.000 FIFO).
    let id_su_kien = provider_opt
        .as_ref()
        .and_then(|p| p.id_su_kien(&Value::Object(payload_map.clone())))
        .filter(|s| !s.is_empty());
    let Some(giu_ma) = giu_ma_phat_lai(&state.quan_tri.webhook, &module, id_su_kien.as_deref()) else {
        ghi_nhat_ky(&state, &module, "phat_lai", do_dai, id_su_kien.as_deref(), ms());
        return phan_hoi_trong(StatusCode::OK);
    };

    // 10. Hạn dòng và trần đồng thời theo module.
    if let Err(loi) = kiem_han_dong(&state.quan_tri.webhook, &module) {
        return loi_no_store(loi);
    }
    let giu_slot = match giu_cho_dong_thoi(&state.quan_tri.webhook, &module) {
        Ok(g) => g,
        Err(loi) => return loi_no_store(loi),
    };

    // 11. Đóng dấu nguồn ngoài và gọi provider (501 nếu chỉ mới có manifest chưa port sang Rust).
    payload_map.insert("nguon_ngoai".to_string(), Value::Bool(true));
    let Some(provider) = provider_opt else {
        drop(giu_slot);
        ghi_nhat_ky(&state, &module, "chua_ho_tro", do_dai, id_su_kien.as_deref(), ms());
        return loi_no_store(LoiApi::new(
            501_u16,
            "Module webhook chưa được chuyển sang máy chủ Rust thuần.",
            Some("not_implemented_error"),
            Some("not_yet_ported"),
        ));
    };

    let timeout = Duration::try_from_secs_f64(thoi_gian_giay())
        .unwrap_or_else(|_| Duration::from_secs(30_u64));
    let kq_goi = tokio::time::timeout(timeout, provider.xu_ly(Value::Object(payload_map))).await;
    drop(giu_slot);

    let ket_qua = match kq_goi {
        Ok(Ok(val)) => val,
        Ok(Err(_)) => {
            tracing::warn!(module = %module, "Module webhook trả lỗi khi xử lý");
            ghi_nhat_ky(&state, &module, "loi_module", do_dai, id_su_kien.as_deref(), ms());
            return loi_no_store(LoiApi::new(
                500_u16,
                "Module xử lý webhook thất bại",
                Some("server_error"),
                Some("webhook_loi_module"),
            ));
        }
        Err(_) => {
            ghi_nhat_ky(&state, &module, "het_gio", do_dai, id_su_kien.as_deref(), ms());
            return loi_no_store(LoiApi::new(
                504_u16,
                "Module xử lý webhook quá lâu",
                Some("server_error"),
                Some("webhook_het_gio"),
            ));
        }
    };

    let Value::Object(mut ket_qua_map) = ket_qua else {
        ghi_nhat_ky(&state, &module, "sai_phan_hoi", do_dai, id_su_kien.as_deref(), ms());
        return loi_no_store(LoiApi::new(
            500_u16,
            "Module webhook trả về sai định dạng",
            Some("server_error"),
            Some("webhook_sai_dinh_dang"),
        ));
    };

    // 12. Giao cả hàng đợi cho tác vụ nền; chuyển hết mới xác nhận mã, tác vụ
    // hỏng thì mã được nhả để bên gửi gửi lại. Huỷ yêu cầu không huỷ việc chuyển tin.
    let mut hang: VecDeque<Value> = match ket_qua_map.remove("tin_vao") {
        Some(Value::Array(ds)) => ds.into_iter().filter(Value::is_object).collect(),
        _ => VecDeque::new(),
    };
    if hang.is_empty() {
        giu_ma.xac_nhan();
    } else {
        let trang_thai = state.clone();
        let ten_module = module.clone();
        let chuyen_tin = tokio::spawn(async move {
            while !hang.is_empty() {
                let so_tin = hang.len().min(TRAN_TIN_VAO_MOI_LAN);
                for tin in hang.drain(..so_tin) {
                    kenh_vao::nhan_tin(&trang_thai, &ten_module, tin).await;
                }
                if !hang.is_empty() {
                    tokio::task::yield_now().await;
                }
            }
            giu_ma.xac_nhan();
        });
        if chuyen_tin.await.is_err() {
            ghi_nhat_ky(&state, &module, "loi_module", do_dai, id_su_kien.as_deref(), ms());
            return loi_no_store(LoiApi::new(
                500_u16,
                "Module xử lý webhook thất bại",
                Some("server_error"),
                Some("webhook_loi_module"),
            ));
        }
    }

    // 13. Ghi nhật ký và trả JSON 200 (không chứa `tin_vao`).
    ghi_nhat_ky(&state, &module, "ok", do_dai, id_su_kien.as_deref(), ms());
    json_no_store(Value::Object(ket_qua_map))
}

/// Dựng router con cho `/api/webhook/{module}/{ma}`.
pub fn tao_router() -> Router<AppState> {
    Router::new().route("/api/webhook/{module}/{ma}", post(nhan_webhook))
}
