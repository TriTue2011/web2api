//! Cổng gửi ra đích danh của lõi: `POST /api/gui/{module}`.
//!
//! Mọi tin gửi ra ngoài đi qua một cửa duy nhất có xác thực hai lớp, phạm vi riêng
//! `gui:<module>` (từ chối khoá khách wildcard `*`), bắt buộc chỉ định `kenh_id` khi
//! có nhiều đích, chống SSRF và chặn redirect khi gọi HTTP ra ngoài, hạn dòng theo
//! `(nguoi_goi, module)` và trần đồng thời toàn cục. Nội dung tin không bao giờ
//! được ghi vào nhật ký hay phản chiếu ra phản hồi.

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::future::Future;
use std::net::SocketAddr;
use std::pin::Pin;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use axum::Router;
use axum::body::to_bytes;
use axum::extract::{Path, Request, State};
use axum::http::{HeaderMap, Method, header};
use axum::response::Response;
use axum::routing::post;
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::AppState;
use crate::crypto::sha256_hex;
use crate::kho::nap_snapshot_va_model;
use crate::loi::LoiApi;
use crate::quan_tri::tien_ich::{
    TepMultipart, doc_multipart, env_f64, env_usize, json_no_store, la_multipart_header,
    loi_no_store,
};
use crate::ssrf::kiem_va_phan_giai_url_cong_khai;
use crate::xac_thuc::{DanhTinh, LoaiNguoiGoi, kiem_tra_pham_vi};
use crate::xac_thuc_web::xac_thuc_v1;

const CUA_SO_HAN_DONG: Duration = Duration::from_secs(60);
const MAC_DINH_TIN_PHUT: usize = 20;
const MAC_DINH_DONG_THOI: usize = 8;
const MAC_DINH_NOI_DUNG_BYTE: usize = 16 * 1024;
const MAC_DINH_THOI_GIAN_GIAY: f64 = 60.0;
const TRAN_THOI_GIAN_GIAY: f64 = 3600.0;
const MAC_DINH_TEP_MB: f64 = 25.0;

pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// Thông tin một đích gửi do module kênh ra cung cấp.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KenhDich {
    pub kenh_id: String,
    pub ten: Option<String>,
}

/// Giao diện trừu tượng cho module cung cấp kênh gửi ra (`kenh_ra`).
pub trait KenhRaProvider: Send + Sync {
    fn id(&self) -> &str;
    fn kenh_ra(&self) -> Result<Vec<KenhDich>, String>;
    fn gui_tin(&self, dich: KenhDich, noi_dung: Value) -> BoxFuture<'_, Result<Value, String>>;
}

#[derive(Default)]
struct BoGioiHanGuiRa {
    han_dong: HashMap<(String, String), VecDeque<Instant>>,
    dang_chay: usize,
}

/// Trạng thái trong bộ nhớ của cổng gửi ra (nhà cung cấp + hạn dòng + trần đồng thời).
#[derive(Default)]
pub struct TrangThaiGuiRa {
    providers: Mutex<BTreeMap<String, Arc<dyn KenhRaProvider>>>,
    gioi_han: Mutex<BoGioiHanGuiRa>,
}

impl TrangThaiGuiRa {
    pub fn moi() -> Self {
        Self::default()
    }

    /// Đăng ký hoặc ghi đè một nhà cung cấp kênh gửi ra (dùng khi tích hợp hoặc kiểm thử).
    pub fn dang_ky(&self, provider: Arc<dyn KenhRaProvider>) {
        let id = provider.id().to_string();
        giu(&self.providers).insert(id, provider);
    }

    /// Gỡ bỏ nhà cung cấp kênh gửi ra theo `id`.
    pub fn bo_dang_ky(&self, id: &str) {
        giu(&self.providers).remove(id);
    }

    /// Lấy bản sao `Arc` của nhà cung cấp kênh gửi ra nếu đã đăng ký.
    pub fn lay_provider(&self, id: &str) -> Option<Arc<dyn KenhRaProvider>> {
        giu(&self.providers).get(id).cloned()
    }

    /// Mã các module đang nhận gửi tin ra.
    pub(crate) fn ds_id(&self) -> Vec<String> {
        giu(&self.providers).keys().cloned().collect()
    }

    /// Xoá sạch trạng thái hạn dòng và bộ đếm đồng thời (dùng trong kiểm thử).
    pub fn dat_lai_trang_thai(&self) {
        let mut g = giu(&self.gioi_han);
        g.han_dong.clear();
        g.dang_chay = 0;
    }
}

fn giu<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

struct GiuDongThoiGui<'a> {
    trang_thai: &'a TrangThaiGuiRa,
}

impl Drop for GiuDongThoiGui<'_> {
    fn drop(&mut self) {
        let mut g = giu(&self.trang_thai.gioi_han);
        g.dang_chay = g.dang_chay.saturating_sub(1);
    }
}

fn tin_phut() -> usize {
    env_usize("WEB2API_GUI_TIN_PHUT", MAC_DINH_TIN_PHUT)
}

fn dong_thoi_toi_da() -> usize {
    env_usize("WEB2API_GUI_DONG_THOI", MAC_DINH_DONG_THOI)
}

fn noi_dung_toi_da_byte() -> usize {
    env_usize("WEB2API_GUI_NOI_DUNG_TOI_DA_BYTE", MAC_DINH_NOI_DUNG_BYTE).max(1)
}

fn thoi_gian_giay() -> f64 {
    env_f64("WEB2API_GUI_THOI_GIAN_GIAY", MAC_DINH_THOI_GIAN_GIAY).min(TRAN_THOI_GIAN_GIAY)
}

fn mb_sang_byte(mb: f64) -> usize {
    let raw = mb * 1024.0 * 1024.0;
    if !raw.is_finite() || raw <= 0.0 {
        return 1;
    }
    let tran_max = 1024.0 * 1024.0 * 1024.0 * 4.0; // trần bảo vệ 4 GiB tránh tràn ép kiểu
    if raw >= tran_max {
        usize::MAX
    } else {
        raw.floor() as usize
    }
}

fn loi_han_dong(retry_after: u64) -> LoiApi {
    LoiApi::new(
        429_u16,
        "Vượt trần gửi ra — thử lại sau.",
        Some("rate_limit_error"),
        Some("rate_limit_exceeded"),
    )
    .voi_tieu_de("Retry-After", retry_after.to_string())
}

fn kiem_han_dong(trang_thai: &TrangThaiGuiRa, nguoi_goi: &str, module: &str) -> Result<(), LoiApi> {
    let gioi_han = tin_phut();
    if gioi_han == 0 {
        return Err(loi_han_dong(60));
    }
    let bay_gio = Instant::now();
    let khoa = (nguoi_goi.to_string(), module.to_string());
    let mut g = giu(&trang_thai.gioi_han);
    let moc = g.han_dong.entry(khoa).or_default();
    while let Some(&dau) = moc.front() {
        if bay_gio.saturating_duration_since(dau) >= CUA_SO_HAN_DONG {
            moc.pop_front();
        } else {
            break;
        }
    }
    if moc.len() >= gioi_han {
        let con_lai = moc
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
        return Err(loi_han_dong(con_lai));
    }
    moc.push_back(bay_gio);
    Ok(())
}

fn giu_cho_dong_thoi(trang_thai: &TrangThaiGuiRa) -> Result<GiuDongThoiGui<'_>, LoiApi> {
    let gioi_han = dong_thoi_toi_da();
    let mut g = giu(&trang_thai.gioi_han);
    if g.dang_chay >= gioi_han {
        return Err(loi_han_dong(1));
    }
    g.dang_chay += 1;
    Ok(GiuDongThoiGui { trang_thai })
}

fn ghi_nhat_ky(state: &AppState, module: &str, kenh_id: Option<&str>, ket_qua: &str, do_dai: usize) {
    let muc = if ket_qua == "ok" {
        "thong_tin"
    } else {
        "canh_bao"
    };
    let mut them = BTreeMap::new();
    them.insert("module".to_string(), Value::String(module.to_string()));
    if let Some(kid) = kenh_id {
        let bam_day_du = sha256_hex(format!("{module}:{kid}").as_bytes());
        them.insert(
            "kenh_bam".to_string(),
            Value::String(bam_day_du[..16].to_string()),
        );
    } else {
        them.insert("kenh_bam".to_string(), Value::Null);
    }
    them.insert("ket_qua".to_string(), Value::String(ket_qua.to_string()));
    them.insert("do_dai".to_string(), json!(do_dai));
    let tom_tat = format!("gui_ra {module} -> {ket_qua}");
    state
        .xac_thuc_web
        .ghi_nhat_ky(state, "gui_ra", muc, &tom_tat, them);
}

fn co_pham_vi_gui(danh_tinh: &DanhTinh, module: &str) -> bool {
    if danh_tinh.loai == LoaiNguoiGoi::QuanTri {
        return true;
    }
    // Khác nhánh cũ: khoá khách wildcard `*` bị TỪ CHỐI tường minh — phải cấp đúng `gui:<module>`.
    let ma = module.replace('-', "_");
    let p1 = format!("gui:{module}");
    let p2 = format!("gui:{ma}");
    danh_tinh.pham_vi.iter().any(|p| p == &p1 || p == &p2)
}

fn chuan_hoa_ds_kenh(ds: Vec<KenhDich>) -> Result<Vec<KenhDich>, LoiApi> {
    let mut ra = Vec::with_capacity(ds.len());
    for muc in ds {
        let kid = muc.kenh_id.trim();
        if kid.is_empty() {
            return Err(LoiApi::new(
                502_u16,
                "Module gửi ra lỗi.",
                Some("server_error"),
                Some("module_loi"),
            ));
        }
        ra.push(KenhDich {
            kenh_id: kid.to_string(),
            ten: muc.ten,
        });
    }
    Ok(ra)
}

/// Gửi yêu cầu HTTP ra ngoài đã qua kiểm chống SSRF (chặn RFC1918/ULA/loopback/link-local/metadata/CGNAT/userinfo),
/// ghim IP đã phân giải, tắt redirect, áp timeout và trần byte phản hồi.
pub async fn gui_http_ra_ngoai(
    state: &AppState,
    url: &str,
    method: Method,
    headers: &[(String, String)],
    body: Option<Vec<u8>>,
    tran_phan_hoi_bytes: usize,
) -> Result<(u16, Vec<u8>), LoiApi> {
    let (url_sach, host, port, ip) =
        kiem_va_phan_giai_url_cong_khai(url, state.cau_hinh.cho_phep_loopback)
            .await
            .map_err(|_| {
                LoiApi::new(
                    400_u16,
                    "Địa chỉ đích bị từ chối bởi chính sách chống SSRF.",
                    Some("invalid_request_error"),
                    Some("ssrf_blocked"),
                )
            })?;

    let req_method = reqwest::Method::from_bytes(method.as_str().as_bytes()).map_err(|_| {
        LoiApi::new(
            400_u16,
            "Phương thức HTTP không hợp lệ.",
            Some("invalid_request_error"),
            Some("invalid_method"),
        )
    })?;

    let timeout = Duration::try_from_secs_f64(thoi_gian_giay())
        .unwrap_or_else(|_| Duration::from_secs_f64(MAC_DINH_THOI_GIAN_GIAY));
    let client = reqwest::Client::builder()
        .resolve(&host, SocketAddr::new(ip, port))
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(10))
        .timeout(timeout)
        .build()
        .map_err(|e| {
            tracing::warn!(loi = %e, "Không tạo được HTTP client gửi ra");
            LoiApi::new(
                502_u16,
                "Không khởi tạo được kết nối gửi ra.",
                Some("server_error"),
                Some("gui_that_bai"),
            )
        })?;

    let mut builder = client.request(req_method, url_sach);
    for (k, v) in headers {
        builder = builder.header(k.as_str(), v.as_str());
    }
    if let Some(b) = body {
        builder = builder.body(b);
    }

    let mut resp = builder.send().await.map_err(|e| {
        if e.is_timeout() {
            LoiApi::new(
                504_u16,
                "Kết nối gửi ra quá thời gian.",
                Some("server_error"),
                Some("gui_timeout"),
            )
        } else {
            tracing::warn!("Gửi HTTP ra ngoài thất bại");
            LoiApi::new(
                502_u16,
                "Gửi thất bại.",
                Some("server_error"),
                Some("gui_that_bai"),
            )
        }
    })?;

    let status = resp.status().as_u16();
    if let Some(cl) = resp.content_length()
        && cl > tran_phan_hoi_bytes as u64
    {
        return Err(LoiApi::new(
            502_u16,
            "Phản hồi từ đích gửi ra vượt trần kích thước cho phép.",
            Some("server_error"),
            Some("response_too_large"),
        ));
    }

    let mut out = Vec::new();
    while let Some(chunk) = resp.chunk().await.map_err(|_| {
        LoiApi::new(
            502_u16,
            "Lỗi khi đọc phản hồi từ đích gửi ra.",
            Some("server_error"),
            Some("gui_that_bai"),
        )
    })? {
        if out.len().saturating_add(chunk.len()) > tran_phan_hoi_bytes {
            return Err(LoiApi::new(
                502_u16,
                "Phản hồi từ đích gửi ra vượt trần kích thước cho phép.",
                Some("server_error"),
                Some("response_too_large"),
            ));
        }
        out.extend_from_slice(&chunk);
    }

    Ok((status, out))
}

/// Lấy danh sách đích gửi hợp lệ của một module kênh ra đã đăng ký.
/// Mọi kênh đang gửi được, kèm module của nó. Module đọc kênh hỏng thì bỏ qua module đó.
pub(crate) fn moi_kenh(state: &AppState) -> Vec<(String, KenhDich)> {
    let mot = |m: String| lay_danh_sach_kenh(state, &m).unwrap_or_default().into_iter().map(move |k| (m.clone(), k));
    state.quan_tri.gui_ra.ds_id().into_iter().flat_map(mot).collect()
}

pub(crate) fn lay_danh_sach_kenh(state: &AppState, module: &str) -> Result<Vec<KenhDich>, LoiApi> {
    let provider = state.quan_tri.gui_ra.lay_provider(module).ok_or_else(|| {
        LoiApi::new(
            404_u16,
            "Không có module gửi ra này.",
            Some("invalid_request_error"),
            Some("module_khong_co"),
        )
    })?;
    let ds = provider.kenh_ra().map_err(|_| {
        tracing::warn!(module = %module, "module.kenh_ra() trả lỗi");
        LoiApi::new(
            502_u16,
            "Module gửi ra lỗi.",
            Some("server_error"),
            Some("module_loi"),
        )
    })?;
    chuan_hoa_ds_kenh(ds)
}

/// Gửi một câu báo tới mọi nơi nhận báo quản trị đã cấu hình (`cau_hinh_bao` của sổ thiết bị, như báo người lạ). Chưa bật hoặc
/// chưa có nơi nhận thì thôi: người gọi đã ghi nhật ký, báo qua kênh chỉ là thêm. Không bao giờ trả lỗi cho người gọi.
pub(crate) async fn bao_noi_nhan_bao(state: &AppState, van_ban: &str, nguoi_goi: &str) {
    let Ok(so) = super::so_thiet_bi::doc_so_thiet_bi(state) else { return };
    let Some(ch) = so.get("cau_hinh_bao").and_then(Value::as_object) else { return };
    if !ch.get("bat").and_then(Value::as_bool).unwrap_or(false) {
        return;
    }
    for d in ch.get("dich").and_then(Value::as_array).map(Vec::as_slice).unwrap_or(&[]) {
        let Some(mid) = d.get("module").and_then(Value::as_str).filter(|s| !s.is_empty()) else { continue };
        let kid = d.get("kenh_id").and_then(Value::as_str).filter(|s| !s.is_empty());
        if gui_den_dich(state, mid, kid, json!({"van_ban": van_ban}), nguoi_goi).await.is_err() {
            tracing::warn!(module = %mid, "gửi câu báo quản trị thất bại");
        }
    }
}

/// Gửi tin đến đích qua module chỉ định — hàm nội bộ dùng chung cho API, sổ thiết bị và kênh vào.
pub(crate) async fn gui_den_dich(
    state: &AppState,
    module: &str,
    kenh_id: Option<&str>,
    noi_dung: Value,
    nguoi_goi: &str,
) -> Result<String, LoiApi> {
    let do_dai = serde_json::to_vec(&noi_dung).map(|v| v.len()).unwrap_or(0);
    gui_den_dich_voi_do_dai(state, module, kenh_id, noi_dung, nguoi_goi, do_dai).await
}

/// Như [`gui_den_dich`], nhưng gặp trần của chính cổng này (429) thì chờ tới lượt, tối đa `cho`. Trần chặn TRƯỚC khi tin rời máy nên
/// gửi lại không thể thành hai tin, còn bỏ là mất tin. Dùng cho tin có người đang đợi: câu trả lời, nhắc hẹn.
pub(crate) async fn gui_cho_luot(
    state: &AppState,
    module: &str,
    kenh_id: Option<&str>,
    noi_dung: Value,
    nguoi_goi: &str,
    cho: Duration,
) -> Result<String, LoiApi> {
    let han = Instant::now() + cho;
    loop {
        let e = match gui_den_dich(state, module, kenh_id, noi_dung.clone(), nguoi_goi).await {
            Ok(k) => return Ok(k),
            Err(e) => e,
        };
        let sau = e.tieu_de.iter().find(|(k, _)| k == "Retry-After").and_then(|(_, v)| v.parse().ok()).map(Duration::from_secs);
        match sau {
            Some(d) if e.ma == 429 && Instant::now() + d <= han => tokio::time::sleep(d).await,
            _ => return Err(e),
        }
    }
}

async fn gui_den_dich_voi_do_dai(
    state: &AppState,
    module: &str,
    kenh_id: Option<&str>,
    noi_dung: Value,
    nguoi_goi: &str,
    do_dai: usize,
) -> Result<String, LoiApi> {
    let provider = state.quan_tri.gui_ra.lay_provider(module).ok_or_else(|| {
        LoiApi::new(
            404_u16,
            "Không có module gửi ra này.",
            Some("invalid_request_error"),
            Some("module_khong_co"),
        )
    })?;

    let ds_kenh = chuan_hoa_ds_kenh(provider.kenh_ra().map_err(|_| {
        tracing::warn!(module = %module, "module.kenh_ra() trả lỗi");
        LoiApi::new(
            502_u16,
            "Module gửi ra lỗi.",
            Some("server_error"),
            Some("module_loi"),
        )
    })?)?;

    if ds_kenh.is_empty() {
        return Err(LoiApi::new(
            503_u16,
            "Module chưa có đích gửi nào.",
            Some("server_error"),
            Some("chua_co_kenh"),
        ));
    }

    let k_id = match kenh_id.map(str::trim).filter(|s| !s.is_empty()) {
        Some(id) => id.to_string(),
        None => {
            if ds_kenh.len() > 1 {
                return Err(LoiApi::new(
                    400_u16,
                    "Phải nêu rõ «kenh_id» khi module có nhiều đích gửi.",
                    Some("invalid_request_error"),
                    Some("kenh_required"),
                ));
            }
            ds_kenh[0].kenh_id.clone()
        }
    };

    let dich = ds_kenh
        .into_iter()
        .find(|d| d.kenh_id == k_id)
        .ok_or_else(|| {
            LoiApi::new(
                404_u16,
                "Không có đích gửi này.",
                Some("invalid_request_error"),
                Some("kenh_khong_co"),
            )
        })?;

    // Giữ chỗ trước, tính suất sau: lượt bị từ chối vì đang đầy không được ăn mất suất tin mỗi phút.
    let giu_slot = giu_cho_dong_thoi(&state.quan_tri.gui_ra)?;
    kiem_han_dong(&state.quan_tri.gui_ra, nguoi_goi, module)?;

    let timeout = Duration::try_from_secs_f64(thoi_gian_giay())
        .unwrap_or_else(|_| Duration::from_secs_f64(MAC_DINH_THOI_GIAN_GIAY));
    let kq_goi = tokio::time::timeout(timeout, provider.gui_tin(dich, noi_dung)).await;
    drop(giu_slot);

    let ket_qua = match kq_goi {
        Ok(Ok(val)) => val,
        Ok(Err(_)) => {
            ghi_nhat_ky(state, module, Some(&k_id), "loi_module", do_dai);
            tracing::warn!(module = %module, "gui_tin() của module trả lỗi");
            return Err(LoiApi::new(
                502_u16,
                "Gửi thất bại.",
                Some("server_error"),
                Some("gui_that_bai"),
            ));
        }
        Err(_) => {
            ghi_nhat_ky(state, module, Some(&k_id), "timeout", do_dai);
            return Err(LoiApi::new(
                504_u16,
                "Module gửi ra quá thời gian.",
                Some("server_error"),
                Some("gui_timeout"),
            ));
        }
    };

    // Lõi không tin `ok` không phải bool thật `true`.
    let Some(obj) = ket_qua.as_object() else {
        ghi_nhat_ky(state, module, Some(&k_id), "ok_sai", do_dai);
        return Err(LoiApi::new(
            502_u16,
            "Gửi thất bại.",
            Some("server_error"),
            Some("gui_that_bai"),
        ));
    };
    match obj.get("ok") {
        Some(Value::Bool(true)) => {
            ghi_nhat_ky(state, module, Some(&k_id), "ok", do_dai);
            Ok(k_id)
        }
        Some(Value::Bool(false)) => {
            ghi_nhat_ky(state, module, Some(&k_id), "that_bai", do_dai);
            Err(LoiApi::new(
                502_u16,
                "Gửi thất bại.",
                Some("server_error"),
                Some("gui_that_bai"),
            ))
        }
        _ => {
            ghi_nhat_ky(state, module, Some(&k_id), "ok_sai", do_dai);
            Err(LoiApi::new(
                502_u16,
                "Gửi thất bại.",
                Some("server_error"),
                Some("gui_that_bai"),
            ))
        }
    }
}

fn kiem_content_length_byte(headers: &HeaderMap, tran: usize, thong_diep: &str) -> Result<(), LoiApi> {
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
            thong_diep,
            Some("invalid_request_error"),
            Some("request_too_large"),
        ));
    }
    Ok(())
}

async fn doc_than_gui(req: Request) -> Result<(Option<String>, Value, usize), LoiApi> {
    if la_multipart_header(req.headers()) {
        let tran_tong_mb = env_f64("WEB2API_TEP_TOI_DA_MB", MAC_DINH_TEP_MB);
        let tran_tong_bytes = mb_sang_byte(tran_tong_mb);
        let yc = doc_multipart(req, tran_tong_bytes, tran_tong_mb).await?;

        let tran_tep_mb = env_f64("WEB2API_GUI_TEP_TOI_DA_MB", MAC_DINH_TEP_MB);
        let tran_tep_bytes = mb_sang_byte(tran_tep_mb);
        let ds_tep: Vec<&TepMultipart> = yc
            .tep
            .iter()
            .filter(|t| t.ten_truong == "tep" || t.ten_truong == "tep[]")
            .collect();
        let mut tong_tep: usize = 0;
        for t in &ds_tep {
            tong_tep = tong_tep.saturating_add(t.du_lieu.len());
        }
        if tong_tep > tran_tep_bytes {
            return Err(LoiApi::new(
                413_u16,
                format!("Tổng dung lượng tệp đính kèm gửi ra vượt trần {tran_tep_mb} MB (đổi bằng WEB2API_GUI_TEP_TOI_DA_MB)"),
                Some("invalid_request_error"),
                Some("request_too_large"),
            ));
        }

        let kenh_id = yc.lay_truong("kenh_id").map(str::to_string);
        let tho = yc.lay_truong("noi_dung").unwrap_or("{}");
        let parsed: Value = serde_json::from_str(tho).map_err(|_| {
            LoiApi::new(
                400_u16,
                "Trường «noi_dung» phải là JSON object.",
                Some("invalid_request_error"),
                Some("invalid_request"),
            )
        })?;
        let mut map: Map<String, Value> = match parsed {
            Value::Object(m) => m,
            _ => {
                return Err(LoiApi::new(
                    400_u16,
                    "Trường «noi_dung» phải là JSON object.",
                    Some("invalid_request_error"),
                    Some("invalid_request"),
                ));
            }
        };
        if !ds_tep.is_empty() {
            let mang_tep: Vec<Value> = ds_tep
                .into_iter()
                .map(|t| {
                    json!({
                        "ten": t.ten_tep,
                        "kieu": t.content_type,
                        "du_lieu": STANDARD.encode(&t.du_lieu),
                    })
                })
                .collect();
            map.insert("_tep".to_string(), Value::Array(mang_tep));
        }
        let do_dai = tho.len().saturating_add(tong_tep);
        return Ok((kenh_id, Value::Object(map), do_dai));
    }

    let tran = noi_dung_toi_da_byte();
    let thong_diep_vuot = format!(
        "Nội dung gửi ra vượt trần {tran} byte (đổi bằng WEB2API_GUI_NOI_DUNG_TOI_DA_BYTE)"
    );
    kiem_content_length_byte(req.headers(), tran, &thong_diep_vuot)?;
    let bytes = to_bytes(req.into_body(), tran).await.map_err(|_| {
        LoiApi::new(
            413_u16,
            thong_diep_vuot,
            Some("invalid_request_error"),
            Some("request_too_large"),
        )
    })?;

    let val: Value = serde_json::from_slice(&bytes).map_err(|_| {
        LoiApi::new(
            400_u16,
            "Thân phải là JSON object.",
            Some("invalid_request_error"),
            Some("invalid_request"),
        )
    })?;
    let mut obj = match val {
        Value::Object(m) => m,
        _ => {
            return Err(LoiApi::new(
                400_u16,
                "Thân phải là JSON object.",
                Some("invalid_request_error"),
                Some("invalid_request"),
            ));
        }
    };

    let kenh_id = match obj.remove("kenh_id") {
        None | Some(Value::Null) => None,
        Some(Value::String(s)) => Some(s),
        Some(_) => {
            return Err(LoiApi::new(
                400_u16,
                "Trường «kenh_id» phải là chuỗi.",
                Some("invalid_request_error"),
                Some("invalid_request"),
            ));
        }
    };

    let noi_dung = match obj.remove("noi_dung") {
        None => Value::Object(Map::new()),
        Some(v @ Value::Object(_)) => v,
        Some(_) => {
            return Err(LoiApi::new(
                400_u16,
                "Trường «noi_dung» phải là object.",
                Some("invalid_request_error"),
                Some("invalid_request"),
            ));
        }
    };

    Ok((kenh_id, noi_dung, bytes.len()))
}

/// Xử lý `POST /api/gui/{module}`.
pub async fn gui_ra(
    State(state): State<AppState>,
    Path(module): Path<String>,
    req: Request,
) -> Response {
    match xu_ly_gui_ra(&state, &module, req).await {
        Ok(resp) => resp,
        Err(loi) => loi_no_store(loi),
    }
}

async fn xu_ly_gui_ra(state: &AppState, module: &str, req: Request) -> Result<Response, LoiApi> {
    let (danh_tinh, _phien, _giu_slot) = xac_thuc_v1(state, &req)?;
    let snap = nap_snapshot_va_model(&state.cau_hinh.data_dir);
    let gui_mod = format!("gui:{module}");
    let gui_mod_gach = format!("gui:{}", module.replace('-', "_"));
    kiem_tra_pham_vi(
        &danh_tinh,
        &["gui_tin", gui_mod.as_str(), gui_mod_gach.as_str()],
        Some(module),
        Some(&snap),
    )?;
    if !co_pham_vi_gui(&danh_tinh, module) {
        return Err(LoiApi::thieu_pham_vi(format!(
            "Khoá không có quyền gửi ra qua module này (cần phạm vi «gui:{module}»)."
        )));
    }

    let id_khoa = danh_tinh.id.clone();
    let (kenh_id, noi_dung, do_dai) = doc_than_gui(req).await?;
    let kenh = gui_den_dich_voi_do_dai(
        state,
        module,
        kenh_id.as_deref(),
        noi_dung,
        &id_khoa,
        do_dai,
    )
    .await?;

    Ok(json_no_store(json!({
        "ok": true,
        "kenh": kenh,
    })))
}

/// Dựng router con cho `/api/gui/{module}`.
pub fn tao_router() -> Router<AppState> {
    Router::new().route("/api/gui/{module}", post(gui_ra))
}
