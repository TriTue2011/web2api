//! Tuyến `/api/thiet-bi/*`: thực thể thiết bị, xác nhận/ghi đè rủi ro, thực hiện hành động và sự kiện SSE.
//!
//! # Lưu ý giới hạn SSE hiện tại
//! Vì `tokio-stream` và `futures-util` không phải phụ thuộc trực tiếp của `rust/may-chu/Cargo.toml`,
//! tuyến `GET /api/thiet-bi/su-kien` trả phản hồi `200 OK` kiểu `text/event-stream; charset=utf-8`
//! theo dạng snapshot: xả toàn bộ sự kiện đang chờ cho người nghe (hoặc `: giu_ket_noi\n\n` nếu rỗng),
//! vẫn áp đầy đủ trần người nghe (`BoPhatSuKien` -> `429 too_many_listeners` + `Retry-After: 30`),
//! lọc sự kiện `phe_duyet*` chỉ cho `QuanTri`, và đóng dấu trường `nguon` do lõi quản lý.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::fs;
use std::future::Future;
use std::io::ErrorKind;
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use axum::Router;
use axum::body::Body;
use axum::extract::{Request, State};
use axum::http::{HeaderName, HeaderValue, Method, StatusCode, header};
use axum::response::Response;
use axum::routing::{any, get};
use serde_json::{Map, Value, json};

use crate::AppState;
use crate::crypto::sha256_hex;
use crate::kho;
use crate::loi::LoiApi;
use crate::thoi_gian::{ghi_iso_utc_secs, unix_now_secs};
use crate::xac_thuc::{DanhTinh, LoaiNguoiGoi, khop_pham_vi, kiem_tra_pham_vi};
use crate::xac_thuc_web::{kiem_step_up, nguoi_goi_quan_tri, xac_thuc_v1};

use super::phe_duyet;
use super::tien_ich::{
    bo_dau, doc_query_params, doc_than_json_mac_dinh, doc_than_json_tuy_chon,
    ghi_nguyen_tu_quyen, json_no_store, json_status_no_store, loi_no_store,
    percent_decode_path, query_get_trimmed,
};

pub const RUI_RO_HOP_LE: &[&str] = &["doc", "ghi", "nguy_hiem"];
pub const GIA_TRI_SU_KIEN_TOI_DA_BYTE: usize = 4096;
pub const DO_SAU_GIA_TRI_TOI_DA: usize = 4;
pub const TRAN_THAM_SO_BYTE: usize = 8192;
pub const RETRY_AFTER_NGHE_QUA_TRAN: u64 = 30;
const TRAN_HANG_DOI_MOI_NGHE: usize = 100;

/// Future hộp hoá có `Send` để định nghĩa trait `NguonThucThe` tương thích dyn-dispatch.
pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// Nguồn cung cấp thực thể thiết bị: các module trong `module_rust` (hoặc mock trong kiểm thử tích hợp).
///
/// `thuc_hien` trả `{"ok": true}` khi xong, `{"ok": false, "loi": "<câu cho người dùng>"}` khi không làm được.
pub trait NguonThucThe: Send + Sync {
    fn id(&self) -> &str;
    fn tien_to(&self) -> &str;
    fn thuc_the(&self) -> BoxFuture<'_, Result<Vec<Value>, String>>;
    fn trang_thai(
        &self,
        ids: Vec<String>,
    ) -> BoxFuture<'_, Result<BTreeMap<String, Value>, String>>;
    fn thuc_hien(
        &self,
        id_thuc_the: String,
        hanh_dong: String,
        tham_so: Map<String, Value>,
    ) -> BoxFuture<'_, Result<Value, String>>;
    /// Như `thuc_hien` nhưng biết ai gọi (`quan_tri`, `nguoi_dung:<id>` hoặc mã khoá khách). Module giữ dữ liệu riêng của từng
    /// người thì cài hàm này. Lệnh được duyệt mang mã của người yêu cầu, không phải của người duyệt.
    fn thuc_hien_cho(
        &self,
        _nguoi_goi: String,
        id_thuc_the: String,
        hanh_dong: String,
        tham_so: Map<String, Value>,
    ) -> BoxFuture<'_, Result<Value, String>> {
        self.thuc_hien(id_thuc_the, hanh_dong, tham_so)
    }
}

// ───────────── 5 hàm thuần port từ rust/thiet-bi-thuan-rs/src/port.rs ─────────────

pub fn ma_bo_loc(mut ma: Vec<String>) -> Vec<String> {
    ma.sort_unstable();
    ma.dedup();
    ma
}

pub fn ma_su_kien_hop_le(ma: &str) -> bool {
    (1_usize..=64_usize).contains(&ma.len())
        && ma
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'.' | b':' | b'-'))
}

pub fn dong_sse(json_su_kien: &str) -> String {
    format!("data: {json_su_kien}\n\n")
}

pub fn rui_ro_hop_le(rui_ro: &str, tap_hop: &[&str]) -> bool {
    tap_hop.contains(&rui_ro)
}

pub fn ly_do_qua_dai(ly_do: &str) -> bool {
    ly_do.chars().nth(500_usize).is_some()
}

// ───────────── Trạng thái & Bộ phát sự kiện SSE ─────────────

struct MucNghe {
    id_nghe: u64,
    loai: LoaiNguoiGoi,
    id_danh_tinh: String,
    pham_vi: Vec<String>,
    hang_doi: VecDeque<Value>,
}

#[derive(Default)]
struct NoiBoPhat {
    tiep_theo: u64,
    nghe: Vec<MucNghe>,
    /// Sổ dấu đáng tin cậy do lõi ghi khi đọc danh mục; sự kiện chỉ có `id` vẫn bị lọc.
    han_che: BTreeSet<String>,
}

/// Bộ phát sự kiện SSE có áp trần toàn cục/theo danh tính và lọc `phe_duyet*` chỉ cho `QuanTri`.
#[derive(Default)]
pub struct BoPhatSuKien {
    noi_bo: Mutex<NoiBoPhat>,
}

/// Tay cầm RAII giữ một slot người nghe SSE; tự huỷ đăng ký khi `Drop`.
pub struct GiuListener {
    bo_phat: Arc<BoPhatSuKien>,
    id_nghe: u64,
}

impl GiuListener {
    /// Lấy và xoá toàn bộ sự kiện đang chờ cho người nghe này.
    pub fn rut_su_kien(&self) -> Vec<Value> {
        let mut st = khoa(&self.bo_phat.noi_bo);
        let Some(nghe) = st.nghe.iter_mut().find(|m| m.id_nghe == self.id_nghe) else {
            return Vec::new();
        };
        nghe.hang_doi.drain(..).collect()
    }
}

impl Drop for GiuListener {
    fn drop(&mut self) {
        let mut st = khoa(&self.bo_phat.noi_bo);
        st.nghe.retain(|m| m.id_nghe != self.id_nghe);
    }
}

fn env_usize_duong(ten: &str, mac_dinh: usize) -> usize {
    std::env::var(ten)
        .ok()
        .and_then(|s| s.trim().parse::<usize>().ok())
        .filter(|v| *v > 0_usize)
        .unwrap_or(mac_dinh)
}

fn nghe_toi_da_moi_danh_tinh() -> usize {
    env_usize_duong("WEB2API_SSE_NGHE_TOI_DA_MOI_DANH_TINH", 8_usize)
}

fn nghe_toi_da_toan_cuc() -> usize {
    env_usize_duong("WEB2API_SSE_NGHE_TOI_DA_TOAN_CUC", 256_usize)
}

fn tran_luot_thiet_bi() -> usize {
    env_usize_duong("WEB2API_THIET_BI_TRAN_LUOT", 8_usize)
}

fn tran_phut_thiet_bi() -> usize {
    env_usize_duong("WEB2API_THIET_BI_TRAN_PHUT", 30_usize)
}

fn duoc_nhan_su_kien(nghe: &MucNghe, sk: &Value, snap: Option<&kho::ThongTinSnapshot>) -> bool {
    let loai_sk = sk
        .as_object()
        .and_then(|o| o.get("loai"))
        .and_then(Value::as_str);
    if let Some(loai) = loai_sk
        && (loai == "phe_duyet_moi"
            || loai == "phe_duyet_xong"
            || loai == "phe_duyet_tu_choi"
            || loai.starts_with("phe_duyet"))
    {
        return nghe.loai == LoaiNguoiGoi::QuanTri;
    }
    // Sự kiện của thực thể hạn chế chỉ quản trị/chủ nhà nhận, bất kể phạm vi khoá.
    // Dấu «chi_trong_nha» do lõi đóng tại điểm phát theo bản ghi đã chuẩn hoá (bao_su_kien
    // tra danh mục, phat tra sổ dấu hạn chế và ghi đè dấu bên gửi tự gắn). Sự kiện nội bộ
    // thường không mang dấu vẫn đi đường cũ và lọc theo phạm vi ở dưới.
    if let Some(o) = sk.as_object()
        && o.get("rieng_tu").and_then(Value::as_str) == Some("chi_trong_nha")
    {
        return nghe.loai == LoaiNguoiGoi::QuanTri;
    }
    if nghe.loai == LoaiNguoiGoi::QuanTri {
        return true;
    }
    let module = sk
        .as_object()
        .and_then(|o| o.get("module"))
        .and_then(Value::as_str);
    nghe.pham_vi.iter().any(|pv| {
        khop_pham_vi(pv, "thiet_bi:su_kien_doc", module, snap)
            || khop_pham_vi(pv, "thiet_bi:su_kien", module, snap)
    })
}

impl BoPhatSuKien {
    pub fn dang_ky(
        self: &Arc<Self>,
        loai: LoaiNguoiGoi,
        id_danh_tinh: &str,
        pham_vi: Vec<String>,
    ) -> Result<GiuListener, LoiApi> {
        let mut st = khoa(&self.noi_bo);
        if st.nghe.len() >= nghe_toi_da_toan_cuc() {
            return Err(LoiApi::new(
                429_u16,
                "Quá nhiều người nghe sự kiện, thử lại sau.",
                Some("rate_limit_error"),
                Some("too_many_listeners"),
            )
            .voi_tieu_de("Retry-After", RETRY_AFTER_NGHE_QUA_TRAN.to_string()));
        }
        let dem_dt = st
            .nghe
            .iter()
            .filter(|m| m.loai == loai && m.id_danh_tinh == id_danh_tinh)
            .count();
        if dem_dt >= nghe_toi_da_moi_danh_tinh() {
            return Err(LoiApi::new(
                429_u16,
                "Danh tính này đã mở quá nhiều luồng nghe sự kiện, thử lại sau.",
                Some("rate_limit_error"),
                Some("too_many_listeners"),
            )
            .voi_tieu_de("Retry-After", RETRY_AFTER_NGHE_QUA_TRAN.to_string()));
        }
        st.tiep_theo = st.tiep_theo.wrapping_add(1_u64);
        let id_nghe = st.tiep_theo;
        st.nghe.push(MucNghe {
            id_nghe,
            loai,
            id_danh_tinh: id_danh_tinh.to_string(),
            pham_vi,
            hang_doi: VecDeque::new(),
        });
        Ok(GiuListener {
            bo_phat: Arc::clone(self),
            id_nghe,
        })
    }

    /// Ghi dấu hạn chế từ bản ghi danh mục đã chuẩn hoá, không tin dấu do bên phát sự kiện tự gắn.
    pub(crate) fn ghi_nhan_han_che(&self, id_thuc_the: &str, han_che: bool) {
        let mut st = khoa(&self.noi_bo);
        if han_che {
            st.han_che.insert(id_thuc_the.to_string());
        } else {
            st.han_che.remove(id_thuc_the);
        }
    }

    pub(crate) fn phat(&self, mut sk: Value, snap: Option<&kho::ThongTinSnapshot>) {
        let mut st = khoa(&self.noi_bo);
        // Sự kiện trạng thái hợp lệ có thể chỉ mang `id`: gắn dấu từ sổ của lõi trước khi phân phối.
        let id_sk = sk
            .as_object()
            .and_then(|o| o.get("id").or_else(|| o.get("thuc_the")))
            .and_then(Value::as_str)
            .map(str::to_string);
        if let Some(id) = id_sk
            && st.han_che.contains(&id)
            && let Some(obj) = sk.as_object_mut()
        {
            obj.insert("rieng_tu".to_string(), Value::String("chi_trong_nha".to_string()));
        }
        for nghe in &mut st.nghe {
            if duoc_nhan_su_kien(nghe, &sk, snap) && nghe.hang_doi.len() < TRAN_HANG_DOI_MOI_NGHE {
                nghe.hang_doi.push_back(sk.clone());
            }
        }
    }
}

#[derive(Default)]
struct BoGioiHanTanSuat {
    burst: BTreeMap<String, Vec<Instant>>,
    phut: BTreeMap<(String, String), Vec<Instant>>,
}

/// Trạng thái tuyến thiết bị lưu trong `TrangThaiQuanTri`.
#[derive(Default)]
pub struct TrangThaiThietBi {
    nguon: Mutex<Vec<Arc<dyn NguonThucThe>>>,
    bo_phat: Arc<BoPhatSuKien>,
    tan_suat: Mutex<BoGioiHanTanSuat>,
    khoa_ghi: Mutex<()>,
}

impl TrangThaiThietBi {
    pub fn moi() -> Self {
        Self::default()
    }

    /// Đăng ký nguồn thực thể thiết bị; nguồn cùng `id()` đang có thì được thay.
    pub fn dang_ky_nguon(&self, nguon: Arc<dyn NguonThucThe>) {
        let mut ds = khoa(&self.nguon);
        ds.retain(|n| n.id() != nguon.id());
        ds.push(nguon);
    }

    pub fn bo_dang_ky_nguon(&self, id: &str) {
        khoa(&self.nguon).retain(|n| n.id() != id);
    }

    /// Giữ tạm một slot người nghe SSE để kiểm tra trần `429 too_many_listeners`.
    pub fn giu_listener_tam(&self, loai: LoaiNguoiGoi, id: &str) -> Result<GiuListener, LoiApi> {
        let pv = if loai == LoaiNguoiGoi::QuanTri {
            vec!["*".to_string()]
        } else {
            vec!["thiet_bi:su_kien_doc".to_string()]
        };
        self.bo_phat.dang_ky(loai, id, pv)
    }

    pub(crate) fn dang_ky_listener(
        &self,
        loai: LoaiNguoiGoi,
        id: &str,
        pham_vi: Vec<String>,
    ) -> Result<GiuListener, LoiApi> {
        self.bo_phat.dang_ky(loai, id, pham_vi)
    }

    pub(crate) fn phat_su_kien(&self, sk: Value, snap: Option<&kho::ThongTinSnapshot>) {
        self.bo_phat.phat(sk, snap);
    }

    pub(crate) fn danh_sach_nguon(&self) -> Vec<Arc<dyn NguonThucThe>> {
        khoa(&self.nguon).clone()
    }

    fn kiem_tra_tan_suat(&self, id_khoa: &str, id_thuc_the: &str) -> Result<(), LoiApi> {
        let now = Instant::now();
        let tran_luot = tran_luot_thiet_bi();
        let tran_phut = tran_phut_thiet_bi();
        let mut st = khoa(&self.tan_suat);

        let ds_burst = st.burst.entry(id_khoa.to_string()).or_default();
        ds_burst.retain(|t| now.duration_since(*t) < Duration::from_secs(5_u64));
        if ds_burst.len() >= tran_luot {
            return Err(LoiApi::new(
                429_u16,
                format!("Vượt quá giới hạn tần suất lệnh dồn ({tran_luot} lệnh/5 giây)."),
                Some("rate_limit_error"),
                Some("rate_limit_exceeded"),
            )
            .voi_tieu_de("Retry-After", "5"));
        }
        ds_burst.push(now);

        let khoa_kt = (id_khoa.to_string(), id_thuc_the.to_string());
        let ds_phut = st.phut.entry(khoa_kt).or_default();
        ds_phut.retain(|t| now.duration_since(*t) < Duration::from_secs(60_u64));
        if ds_phut.len() >= tran_phut {
            let cu_nhat = ds_phut[0];
            let da_qua = now.duration_since(cu_nhat).as_secs_f64();
            let cho = (60.0 - da_qua).max(1.0) as u64;
            return Err(LoiApi::new(
                429_u16,
                format!(
                    "Vượt quá giới hạn tần suất ({tran_phut} lệnh/phút) cho thực thể «{id_thuc_the}»."
                ),
                Some("rate_limit_error"),
                Some("rate_limit_exceeded"),
            )
            .voi_tieu_de("Retry-After", cho.to_string()));
        }
        ds_phut.push(now);
        Ok(())
    }
}

fn khoa<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

// ───────────── Router & Dispatch ─────────────

pub fn tao_router() -> Router<AppState> {
    Router::new()
        .route("/api/thiet-bi", get(lay_thiet_bi))
        .route("/api/thiet-bi/{*duong}", any(dispatch_con))
}

async fn dispatch_con(State(state): State<AppState>, req: Request) -> Response {
    let raw_duong = req
        .uri()
        .path()
        .strip_prefix("/api/thiet-bi/")
        .unwrap_or("")
        .to_string();
    let method = req.method().clone();

    if raw_duong.is_empty() {
        return if method == Method::GET {
            lay_thiet_bi(State(state), req).await
        } else {
            loi_no_store(loi_405())
        };
    }

    if raw_duong == "su-kien" {
        return match method {
            Method::GET => sse_su_kien(&state, req),
            Method::POST => bao_su_kien(&state, req).await,
            _ => loi_no_store(loi_405()),
        };
    }

    if let Some((raw_id, sub)) = raw_duong.split_once('/') {
        let id = percent_decode_path(raw_id);
        if id.is_empty() || id.contains('\0') {
            return loi_no_store(LoiApi::new(
                404_u16,
                "Không tìm thấy đường yêu cầu.",
                Some("invalid_request_error"),
                Some("not_found"),
            ));
        }
        return match (sub, method) {
            ("rui-ro", Method::PUT) => dat_rui_ro(&state, &id, req).await,
            ("xac-nhan", Method::POST) => xac_nhan(&state, &id, req).await,
            ("hanh-dong", Method::POST) => tuyen_hanh_dong(&state, &id, req).await,
            ("rui-ro" | "xac-nhan" | "hanh-dong", _) => loi_no_store(loi_405()),
            _ => loi_no_store(LoiApi::new(
                404_u16,
                "Không tìm thấy đường yêu cầu.",
                Some("invalid_request_error"),
                Some("not_found"),
            )),
        };
    }

    let id = percent_decode_path(&raw_duong);
    if id.is_empty() || id.contains('\0') {
        return loi_no_store(LoiApi::new(
            404_u16,
            "Không tìm thấy thực thể.",
            Some("invalid_request_error"),
            Some("not_found"),
        ));
    }

    match method {
        Method::GET => lay_chi_tiet(&state, &id, req).await,
        _ => loi_no_store(loi_405()),
    }
}

fn loi_405() -> LoiApi {
    LoiApi::new(
        405_u16,
        "Phương thức HTTP không được hỗ trợ.",
        Some("invalid_request_error"),
        Some("method_not_allowed"),
    )
}

// ───────────── JSON chuẩn hoá sắp xếp khoá (băm ổn định) ─────────────

pub(crate) fn json_chuan_sap_xep(val: &Value) -> String {
    match val {
        Value::Null => "null".to_string(),
        Value::Bool(b) => if *b { "true" } else { "false" }.to_string(),
        Value::Number(n) => n.to_string(),
        Value::String(s) => serde_json::to_string(s).unwrap_or_else(|_| "\"\"".to_string()),
        Value::Array(arr) => {
            let phan: Vec<String> = arr.iter().map(json_chuan_sap_xep).collect();
            format!("[{}]", phan.join(","))
        }
        Value::Object(map) => {
            let mut keys: Vec<&String> = map.keys().collect();
            keys.sort_unstable();
            let phan: Vec<String> = keys
                .into_iter()
                .map(|k| {
                    let ks = serde_json::to_string(k).unwrap_or_else(|_| "\"\"".to_string());
                    let vs = json_chuan_sap_xep(&map[k]);
                    format!("{ks}:{vs}")
                })
                .collect();
            format!("{{{}}}", phan.join(","))
        }
    }
}

pub(crate) fn bam_tinh_nang(tinh_nang: &Value, rui_ro_mac_dinh: Option<&str>) -> String {
    let tn = match tinh_nang {
        Value::Null => json!([]),
        other => other.clone(),
    };
    let rr = rui_ro_mac_dinh.unwrap_or("nguy_hiem");
    let obj = json!({
        "tinh_nang": tn,
        "rui_ro_mac_dinh": rr,
    });
    let chuan = json_chuan_sap_xep(&obj);
    // Mục mang `dau_van_tay` là định nghĩa do bên thứ ba viết: họ chọn được đầu vào nên 64 bit không đủ chống hai định nghĩa trùng băm.
    let ngoai = obj["tinh_nang"].as_array().is_some_and(|ds| ds.iter().any(|t| t.get("dau_van_tay").is_some()));
    sha256_hex(chuan.as_bytes())[..if ngoai { 64 } else { 16 }].to_string()
}

pub(crate) fn tinh_rui_ro_hieu_luc(
    id_thuc_the: &str,
    entity: &Map<String, Value>,
    ghi_de: &BTreeMap<String, String>,
    da_xn: &BTreeMap<String, String>,
) -> (String, String, bool) {
    let rr_mac_dinh = entity
        .get("rui_ro_mac_dinh")
        .and_then(Value::as_str)
        .filter(|s| rui_ro_hop_le(s, RUI_RO_HOP_LE))
        .unwrap_or("nguy_hiem")
        .to_string();

    let tn_val = entity.get("tinh_nang").cloned().unwrap_or_else(|| json!([]));
    let tn_rong = match &tn_val {
        Value::Array(arr) => arr.is_empty(),
        Value::Null => true,
        _ => false,
    };

    if rr_mac_dinh == "doc" && tn_rong {
        let rr_hieu_luc = ghi_de
            .get(id_thuc_the)
            .cloned()
            .unwrap_or_else(|| rr_mac_dinh.clone());
        return (rr_mac_dinh, rr_hieu_luc, false);
    }

    let bam = bam_tinh_nang(&tn_val, Some(&rr_mac_dinh));
    if da_xn.get(id_thuc_the).map(String::as_str) != Some(bam.as_str()) {
        let cho_xn = rr_mac_dinh != "nguy_hiem";
        return (rr_mac_dinh, "nguy_hiem".to_string(), cho_xn);
    }

    let rr_hieu_luc = ghi_de
        .get(id_thuc_the)
        .cloned()
        .unwrap_or_else(|| rr_mac_dinh.clone());
    (rr_mac_dinh, rr_hieu_luc, false)
}

// ───────────── Lưu trữ JSON phẳng <DATA>/thiet_bi.json (0o600) ─────────────

fn duong_kho_thiet_bi(state: &AppState) -> Result<PathBuf, LoiApi> {
    kho::duong_an_toan_trong_goc(&state.cau_hinh.data_dir, "thiet_bi.json").map_err(|_| {
        LoiApi::new(
            503_u16,
            "Không đọc được kho thiết bị (thiet_bi.json), không ghi đè.",
            Some("server_error"),
            Some("store_unreadable"),
        )
    })
}

fn doc_kho_thiet_bi_raw(state: &AppState) -> Result<Map<String, Value>, LoiApi> {
    let p = duong_kho_thiet_bi(state)?;
    let raw = match fs::read(&p) {
        Ok(b) => b,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Map::new()),
        Err(_) => {
            return Err(LoiApi::new(
                503_u16,
                "Không đọc được kho thiết bị (thiet_bi.json), không ghi đè.",
                Some("server_error"),
                Some("store_unreadable"),
            ));
        }
    };
    let val: Value = serde_json::from_slice(&raw).map_err(|_| {
        LoiApi::new(
            503_u16,
            "Không đọc được kho thiết bị (thiet_bi.json), không ghi đè.",
            Some("server_error"),
            Some("store_unreadable"),
        )
    })?;
    match val {
        Value::Object(map) => Ok(map),
        _ => Err(LoiApi::new(
            503_u16,
            "Không đọc được kho thiết bị (thiet_bi.json), không ghi đè.",
            Some("server_error"),
            Some("store_unreadable"),
        )),
    }
}

fn luu_kho_thiet_bi_raw(state: &AppState, du_lieu: &Map<String, Value>) -> Result<(), LoiApi> {
    let p = duong_kho_thiet_bi(state)?;
    let raw = serde_json::to_vec_pretty(du_lieu).map_err(|_| {
        LoiApi::new(
            500_u16,
            "Không tuần tự hoá được kho thiết bị.",
            Some("server_error"),
            Some("internal_error"),
        )
    })?;
    ghi_nguyen_tu_quyen(&p, &raw, 0o600_u32).map_err(|_| {
        LoiApi::new(
            500_u16,
            "Không ghi được kho thiết bị (thiet_bi.json).",
            Some("server_error"),
            Some("store_write_failed"),
        )
    })
}

fn doc_ghi_de_va_xac_nhan(
    state: &AppState,
) -> Result<(BTreeMap<String, String>, BTreeMap<String, String>), LoiApi> {
    let _guard = khoa(&state.quan_tri.thiet_bi.khoa_ghi);
    let doc = doc_kho_thiet_bi_raw(state)?;
    let mut ghi_de = BTreeMap::new();
    if let Some(obj) = doc.get("ghi_de_rui_ro").and_then(Value::as_object) {
        for (k, v) in obj {
            if let Some(s) = v.as_str()
                && rui_ro_hop_le(s, RUI_RO_HOP_LE)
            {
                ghi_de.insert(k.clone(), s.to_string());
            }
        }
    }
    let mut da_xn = BTreeMap::new();
    if let Some(obj) = doc.get("da_xac_nhan").and_then(Value::as_object) {
        for (k, v) in obj {
            if let Some(s) = v.as_str() {
                da_xn.insert(k.clone(), s.to_string());
            } else {
                da_xn.insert(k.clone(), gia_tri_thanh_chuoi(v));
            }
        }
    }
    Ok((ghi_de, da_xn))
}

fn luu_ghi_de_rui_ro(
    state: &AppState,
    id_thuc_the: &str,
    rui_ro: &str,
    tinh_nang: Option<&Value>,
    rui_ro_mac_dinh: Option<&str>,
) -> Result<(), LoiApi> {
    if !rui_ro_hop_le(rui_ro, RUI_RO_HOP_LE) {
        return Err(LoiApi::new(
            400_u16,
            format!("Mức rủi ro không hợp lệ: «{rui_ro}» (chỉ nhận: doc, ghi, nguy_hiem)"),
            Some("invalid_request_error"),
            Some("invalid_request"),
        ));
    }
    let _guard = khoa(&state.quan_tri.thiet_bi.khoa_ghi);
    let mut du_lieu = doc_kho_thiet_bi_raw(state)?;
    let ghi_de = du_lieu
        .entry("ghi_de_rui_ro".to_string())
        .or_insert_with(|| Value::Object(Map::new()));
    if !ghi_de.is_object() {
        *ghi_de = Value::Object(Map::new());
    }
    if let Some(map) = ghi_de.as_object_mut() {
        map.insert(id_thuc_the.to_string(), Value::String(rui_ro.to_string()));
    }
    if let Some(tn) = tinh_nang {
        let da_xn = du_lieu
            .entry("da_xac_nhan".to_string())
            .or_insert_with(|| Value::Object(Map::new()));
        if !da_xn.is_object() {
            *da_xn = Value::Object(Map::new());
        }
        if let Some(map) = da_xn.as_object_mut() {
            map.insert(
                id_thuc_the.to_string(),
                Value::String(bam_tinh_nang(tn, rui_ro_mac_dinh)),
            );
        }
    }
    luu_kho_thiet_bi_raw(state, &du_lieu)
}

/// Mục của bên thứ ba: lượt duyệt hay đặt rủi ro phải nêu đúng băm định nghĩa người duyệt đã xem; thiếu hoặc lệch ⇒ 409.
fn kiem_bam_da_xem(item: &Map<String, Value>, than: &Map<String, Value>) -> Result<(), LoiApi> {
    match item.get("bam_dinh_nghia") {
        Some(b) if than.get("bam_dinh_nghia") != Some(b) => Err(LoiApi::new(
            409_u16,
            "Định nghĩa của mục này do bên thứ ba viết: cần gửi «bam_dinh_nghia» của bản vừa xem. Bản hiện tại khác hoặc yêu cầu thiếu băm; hãy tải lại và đọc lại trước khi duyệt.",
            Some("invalid_request_error"),
            Some("definition_changed"),
        )),
        _ => Ok(()),
    }
}

/// Bậc của mức rủi ro, thấp tới cao; mức lạ coi như cao nhất.
fn bac_rui_ro(s: &str) -> u8 {
    match s {
        "doc" => 0,
        "ghi" => 1,
        _ => 2,
    }
}

fn luu_xac_nhan_thuc_the(
    state: &AppState,
    id_thuc_the: &str,
    tinh_nang: &Value,
    rui_ro: Option<&str>,
    rui_ro_mac_dinh: Option<&str>,
) -> Result<(), LoiApi> {
    if let Some(rr) = rui_ro
        && !rui_ro_hop_le(rr, RUI_RO_HOP_LE)
    {
        return Err(LoiApi::new(
            400_u16,
            format!("Mức rủi ro không hợp lệ: «{rr}» (hợp lệ: doc, ghi, nguy_hiem)"),
            Some("invalid_request_error"),
            Some("invalid_request"),
        ));
    }
    let _guard = khoa(&state.quan_tri.thiet_bi.khoa_ghi);
    let mut du_lieu = doc_kho_thiet_bi_raw(state)?;
    if let Some(rr) = rui_ro {
        let ghi_de = du_lieu
            .entry("ghi_de_rui_ro".to_string())
            .or_insert_with(|| Value::Object(Map::new()));
        if !ghi_de.is_object() {
            *ghi_de = Value::Object(Map::new());
        }
        if let Some(map) = ghi_de.as_object_mut() {
            map.insert(id_thuc_the.to_string(), Value::String(rr.to_string()));
        }
    }
    let bam = Value::String(bam_tinh_nang(tinh_nang, rui_ro_mac_dinh));
    // Mức đã HẠ là quyết định cho định nghĩa cũ (hoặc đặt lúc mục chưa nạp, chưa ai thấy định nghĩa): định nghĩa đổi mà không chọn lại thì về mặc định, không sống lại lặng lẽ. Mức đã
    // NÂNG thì giữ.
    if rui_ro.is_none()
        && du_lieu.get("da_xac_nhan").and_then(|m| m.get(id_thuc_the)) != Some(&bam)
        && let Some(ghi_de) = du_lieu.get_mut("ghi_de_rui_ro").and_then(Value::as_object_mut)
        && ghi_de.get(id_thuc_the).and_then(Value::as_str).is_some_and(|r| bac_rui_ro(r) < bac_rui_ro(rui_ro_mac_dinh.unwrap_or("nguy_hiem")))
    {
        ghi_de.remove(id_thuc_the);
    }
    let da_xn = du_lieu
        .entry("da_xac_nhan".to_string())
        .or_insert_with(|| Value::Object(Map::new()));
    if !da_xn.is_object() {
        *da_xn = Value::Object(Map::new());
    }
    if let Some(map) = da_xn.as_object_mut() {
        map.insert(id_thuc_the.to_string(), bam);
    }
    luu_kho_thiet_bi_raw(state, &du_lieu)
}

// ───────────── Lược đồ tham số & làm sạch (SEC-004a / SEC-004b) ─────────────

pub(crate) fn lay_luoc_do_tham_so<'a>(tinh_nang: &'a Value, hanh_dong: &str) -> Option<&'a Value> {
    let arr = tinh_nang.as_array()?;
    for tn in arr {
        let Some(obj) = tn.as_object() else {
            continue;
        };
        let ten_hd = obj
            .get("hanh_dong")
            .or_else(|| obj.get("ten"))
            .or_else(|| obj.get("name"))
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or("");
        if ten_hd == hanh_dong {
            let ld = obj
                .get("tham_so")
                .or_else(|| obj.get("parameters"))
                .or_else(|| obj.get("luoc_do"))
                .or_else(|| obj.get("schema"));
            if let Some(v) = ld
                && v.is_object()
            {
                return Some(v);
            }
        }
    }
    None
}

/// Module đánh dấu `"chi_quan_tri": true` cho hành động mà khoá khách không được gọi, kể cả qua hàng chờ phê duyệt.
fn hanh_dong_khai(tinh_nang: &Value, hanh_dong: &str, truong: &str, gia_tri: &Value) -> bool {
    tinh_nang.as_array().into_iter().flatten().any(|tn| {
        tn.get(truong) == Some(gia_tri) && cac_hanh_dong_ho_tro(&json!([tn])).iter().any(|h| h == hanh_dong)
    })
}

/// Việc này chỉ đọc không. Xét theo TỪNG hành động: hành động tự khai `rui_ro` thì theo đó (một mục khai «doc» vẫn có thể có việc
/// ghi, vd máy trong mạng có «Cho ra Internet»); không khai thì theo mức module khai cho cả mục. Lời khai của module chỉ dùng khi
/// mức HIỆU LỰC (`rui_ro`, xem [`tinh_rui_ro_hieu_luc`]) vẫn là mức module khai: quản trị đã đặt đè, hay module chưa được xác nhận,
/// thì mọi hành động theo mức hiệu lực. Mục của bên thứ ba thì không bao giờ là «chỉ đọc»: mọi lượt gọi đều gửi dữ liệu ra ngoài nhà.
pub(crate) fn viec_chi_doc(item: &Map<String, Value>, hanh_dong: &str) -> bool {
    if item.get("thuoc_tinh").is_some_and(|t| t["nguon_ngoai"] == true) {
        return false;
    }
    let hieu_luc = item.get("rui_ro").and_then(Value::as_str);
    if let Some(r) = hieu_luc.filter(|r| Some(*r) != item.get("rui_ro_mac_dinh").and_then(Value::as_str)) {
        return r == "doc";
    }
    let khai = item.get("tinh_nang").and_then(Value::as_array).into_iter().flatten().find_map(|tn| {
        cac_hanh_dong_ho_tro(&json!([tn])).iter().any(|h| h == hanh_dong).then(|| tn.get("rui_ro").and_then(Value::as_str)).flatten()
    });
    khai.or_else(|| item.get("rui_ro_mac_dinh").and_then(Value::as_str)) == Some("doc")
}

pub(crate) fn hanh_dong_chi_quan_tri(tinh_nang: &Value, hanh_dong: &str) -> bool {
    hanh_dong_khai(tinh_nang, hanh_dong, "chi_quan_tri", &Value::Bool(true))
}

/// Mức rủi ro dùng để quyết định hỏi xác nhận. Mức của thực thể thì quản trị hạ được; hành động tự khai `"rui_ro": "nguy_hiem"`
/// (mở khoá cửa) thì không: lần nào cũng phải xác nhận.
pub(crate) fn hanh_dong_nguy_hiem(item: &Map<String, Value>, hanh_dong: &str) -> bool {
    item.get("rui_ro").and_then(Value::as_str).unwrap_or("nguy_hiem") == "nguy_hiem"
        || item.get("tinh_nang").is_some_and(|tn| hanh_dong_khai(tn, hanh_dong, "rui_ro", &json!("nguy_hiem")))
}

pub(crate) fn cac_hanh_dong_ho_tro(tinh_nang: &Value) -> Vec<String> {
    let mut kq = Vec::new();
    let Some(arr) = tinh_nang.as_array() else {
        return kq;
    };
    for tn in arr {
        if let Some(s) = tn.as_str() {
            kq.push(s.trim().to_string());
        } else if let Some(obj) = tn.as_object() {
            let ten = obj
                .get("hanh_dong")
                .or_else(|| obj.get("ten"))
                .or_else(|| obj.get("name"))
                .and_then(Value::as_str)
                .unwrap_or("");
            kq.push(ten.trim().to_string());
        }
    }
    kq
}

fn gia_tri_thanh_chuoi(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Null => "None".to_string(),
        Value::Bool(b) => if *b { "True" } else { "False" }.to_string(),
        Value::Number(n) => n.to_string(),
        other => serde_json::to_string(other).unwrap_or_default(),
    }
}

fn che_do_dai(v: &Value) -> Value {
    let do_dai = gia_tri_thanh_chuoi(v).chars().count();
    Value::String(format!("…che(độ dài {do_dai})"))
}

fn lam_sach_gia_tri(val: &Value, spec: Option<&Value>) -> Value {
    let Some(spec_obj) = spec.and_then(Value::as_object) else {
        return match val {
            Value::Object(map) => {
                let mut kq = Map::new();
                for (k, v) in map {
                    kq.insert(k.clone(), che_do_dai(v));
                }
                Value::Object(kq)
            }
            Value::Array(arr) => Value::Array(arr.iter().map(che_do_dai).collect()),
            other => che_do_dai(other),
        };
    };

    if spec_obj.get("bi_mat").and_then(Value::as_bool) == Some(true) {
        return match val {
            Value::Array(arr) => {
                Value::Array(arr.iter().map(|_| Value::String("…che".to_string())).collect())
            }
            _ => Value::String("…che".to_string()),
        };
    }

    if let Value::Object(map) = val {
        let Some(props) = spec_obj.get("properties").and_then(Value::as_object) else {
            let mut kq = Map::new();
            for (k, v) in map {
                kq.insert(k.clone(), che_do_dai(v));
            }
            return Value::Object(kq);
        };
        let mut kq = Map::new();
        for (k, v) in map {
            if let Some(p_spec) = props.get(k) {
                kq.insert(k.clone(), lam_sach_gia_tri(v, p_spec.is_object().then_some(p_spec)));
            } else {
                kq.insert(k.clone(), che_do_dai(v));
            }
        }
        return Value::Object(kq);
    }

    if let Value::Array(arr) = val {
        let items_spec = spec_obj.get("items").filter(|v| v.is_object());
        if let Some(it) = items_spec {
            return Value::Array(
                arr.iter()
                    .map(|x| lam_sach_gia_tri(x, Some(it)))
                    .collect(),
            );
        }
        return Value::Array(arr.iter().map(che_do_dai).collect());
    }

    // Chữ tự do người dùng gõ vẫn có thể chứa mật khẩu, mã: nhật ký che cùng cách với kho trí nhớ.
    match val {
        Value::String(s) => Value::String(crate::rieng_tu::che::an_bi_mat(s)),
        v => v.clone(),
    }
}

/// Làm sạch tham số theo lược đồ: `bi_mat: true` -> `"…che"`, khoá lạ/thiếu lược đồ -> `"…che(độ dài N)"`.
pub(crate) fn lam_sach_tham_so(ts: &Map<String, Value>, luoc_do: Option<&Value>) -> Map<String, Value> {
    let props = luoc_do
        .and_then(Value::as_object)
        .and_then(|o| o.get("properties"))
        .and_then(Value::as_object);
    let Some(props_map) = props else {
        let mut kq = Map::new();
        for (k, v) in ts {
            kq.insert(k.clone(), che_do_dai(v));
        }
        return kq;
    };
    let mut sach = Map::new();
    for (k, v) in ts {
        if let Some(p_spec) = props_map.get(k) {
            sach.insert(k.clone(), lam_sach_gia_tri(v, p_spec.is_object().then_some(p_spec)));
        } else {
            sach.insert(k.clone(), che_do_dai(v));
        }
    }
    sach
}

pub(crate) fn kiem_tra_non_finite_va_do_sau(
    val: &Value,
    ten: &str,
    do_sau: usize,
    toi_da_do_sau: usize,
) -> Result<(), LoiApi> {
    if do_sau > toi_da_do_sau {
        let nhan = if ten.is_empty() { "gốc" } else { ten };
        return Err(LoiApi::new(
            400_u16,
            format!("Độ sâu tham số «{nhan}» vượt quá mức cho phép (tối đa {toi_da_do_sau} tầng)"),
            Some("invalid_request_error"),
            Some("invalid_request"),
        ));
    }
    match val {
        Value::Number(n) => {
            if let Some(f) = n.as_f64()
                && !f.is_finite()
            {
                let nhan = if ten.is_empty() { "số" } else { ten };
                return Err(LoiApi::new(
                    400_u16,
                    format!("Tham số «{nhan}» không được là NaN hoặc Infinity"),
                    Some("invalid_request_error"),
                    Some("invalid_request"),
                ));
            }
        }
        Value::Object(map) => {
            for (k, v) in map {
                let ten_con = if ten.is_empty() {
                    k.clone()
                } else {
                    format!("{ten}.{k}")
                };
                kiem_tra_non_finite_va_do_sau(v, &ten_con, do_sau + 1_usize, toi_da_do_sau)?;
            }
        }
        Value::Array(arr) => {
            for (i, item) in arr.iter().enumerate() {
                let ten_con = format!("{ten}[{i}]");
                kiem_tra_non_finite_va_do_sau(item, &ten_con, do_sau + 1_usize, toi_da_do_sau)?;
            }
        }
        _ => {}
    }
    Ok(())
}

fn ten_kieu_json(v: &Value) -> &'static str {
    match v {
        Value::Null => "NoneType",
        Value::Bool(_) => "bool",
        Value::Number(n) if n.is_i64() || n.is_u64() => "int",
        Value::Number(_) => "float",
        Value::String(_) => "str",
        Value::Array(_) => "list",
        Value::Object(_) => "dict",
    }
}

fn gia_tri_so_f64(v: &Value) -> Option<f64> {
    v.as_number().and_then(|n| n.as_f64()).filter(|f| f.is_finite())
}

fn kiem_tra_gia_tri_theo_luoc_do(
    val: &Value,
    spec: &Value,
    ten: &str,
    do_sau: usize,
) -> Result<(), LoiApi> {
    if do_sau > 6_usize {
        return Err(LoiApi::new(
            400_u16,
            format!("Độ sâu tham số «{ten}» vượt quá mức cho phép (tối đa 6 tầng)"),
            Some("invalid_request_error"),
            Some("invalid_request"),
        ));
    }
    let Some(spec_obj) = spec.as_object() else {
        return Ok(());
    };

    // 1. Kiểm tra type
    if let Some(p_type) = spec_obj.get("type") {
        let ds_type: Vec<&str> = match p_type {
            Value::String(s) => vec![s.as_str()],
            Value::Array(arr) => arr.iter().filter_map(Value::as_str).collect(),
            _ => Vec::new(),
        };
        if !ds_type.is_empty() {
            let mut hop_le = false;
            for t in &ds_type {
                let khop = match *t {
                    "string" => val.is_string(),
                    "integer" => val
                        .as_number()
                        .is_some_and(|n| n.is_i64() || n.is_u64()),
                    "number" => val
                        .as_number()
                        .and_then(|n| n.as_f64())
                        .is_some_and(f64::is_finite),
                    "boolean" => val.is_boolean(),
                    "null" => val.is_null(),
                    "array" => val.is_array(),
                    "object" => val.is_object(),
                    _ => false,
                };
                if khop {
                    hop_le = true;
                    break;
                }
            }
            if !hop_le {
                return Err(LoiApi::new(
                    400_u16,
                    format!(
                        "Tham số «{ten}» không đúng kiểu (mong muốn {p_type}, nhận {})",
                        ten_kieu_json(val)
                    ),
                    Some("invalid_request_error"),
                    Some("invalid_request"),
                ));
            }
        }
    }

    // 2. Số: hữu hạn, minimum, maximum, exclusiveMinimum, exclusiveMaximum
    if let Some(n) = val.as_number() {
        let Some(v_num) = n.as_f64().filter(|f| f.is_finite()) else {
            return Err(LoiApi::new(
                400_u16,
                format!("Tham số «{ten}» không được là NaN hoặc Infinity"),
                Some("invalid_request_error"),
                Some("invalid_request"),
            ));
        };
        if let Some(min_v) = spec_obj.get("minimum").and_then(gia_tri_so_f64)
            && v_num < min_v
        {
            return Err(LoiApi::new(
                400_u16,
                format!("Tham số «{ten}» ({val}) nhỏ hơn mức tối thiểu ({min_v})"),
                Some("invalid_request_error"),
                Some("invalid_request"),
            ));
        }
        if let Some(max_v) = spec_obj.get("maximum").and_then(gia_tri_so_f64)
            && v_num > max_v
        {
            return Err(LoiApi::new(
                400_u16,
                format!("Tham số «{ten}» ({val}) vượt quá mức tối đa ({max_v})"),
                Some("invalid_request_error"),
                Some("invalid_request"),
            ));
        }
        if let Some(ex_min) = spec_obj.get("exclusiveMinimum") {
            if ex_min.as_bool() == Some(true) {
                if let Some(min_v) = spec_obj.get("minimum").and_then(gia_tri_so_f64)
                    && v_num <= min_v
                {
                    return Err(LoiApi::new(
                        400_u16,
                        format!("Tham số «{ten}» ({val}) phải lớn hơn ({min_v})"),
                        Some("invalid_request_error"),
                        Some("invalid_request"),
                    ));
                }
            } else if let Some(em) = gia_tri_so_f64(ex_min)
                && v_num <= em
            {
                return Err(LoiApi::new(
                    400_u16,
                    format!("Tham số «{ten}» ({val}) phải lớn hơn ({em})"),
                    Some("invalid_request_error"),
                    Some("invalid_request"),
                ));
            }
        }
        if let Some(ex_max) = spec_obj.get("exclusiveMaximum") {
            if ex_max.as_bool() == Some(true) {
                if let Some(max_v) = spec_obj.get("maximum").and_then(gia_tri_so_f64)
                    && v_num >= max_v
                {
                    return Err(LoiApi::new(
                        400_u16,
                        format!("Tham số «{ten}» ({val}) phải nhỏ hơn ({max_v})"),
                        Some("invalid_request_error"),
                        Some("invalid_request"),
                    ));
                }
            } else if let Some(em) = gia_tri_so_f64(ex_max)
                && v_num >= em
            {
                return Err(LoiApi::new(
                    400_u16,
                    format!("Tham số «{ten}» ({val}) phải nhỏ hơn ({em})"),
                    Some("invalid_request_error"),
                    Some("invalid_request"),
                ));
            }
        }
    }

    // 3. Chuỗi: minLength, maxLength
    if let Some(s) = val.as_str() {
        let len_char = s.chars().count();
        if let Some(min_l) = spec_obj.get("minLength").and_then(Value::as_u64)
            && (len_char as u64) < min_l
        {
            return Err(LoiApi::new(
                400_u16,
                format!("Độ dài tham số «{ten}» nhỏ hơn mức tối thiểu ({min_l})"),
                Some("invalid_request_error"),
                Some("invalid_request"),
            ));
        }
        if let Some(max_l) = spec_obj.get("maxLength").and_then(Value::as_u64)
            && (len_char as u64) > max_l
        {
            return Err(LoiApi::new(
                400_u16,
                format!("Độ dài tham số «{ten}» vượt quá mức tối đa ({max_l})"),
                Some("invalid_request_error"),
                Some("invalid_request"),
            ));
        }
    }

    // 4. Enum
    if let Some(enum_arr) = spec_obj.get("enum").and_then(Value::as_array)
        && !enum_arr.contains(val)
    {
        return Err(LoiApi::new(
            400_u16,
            format!("Giá trị tham số «{ten}» không nằm trong enum cho phép"),
            Some("invalid_request_error"),
            Some("invalid_request"),
        ));
    }

    // 5. Đệ quy array
    if let Some(arr) = val.as_array() {
        if let Some(min_i) = spec_obj.get("minItems").and_then(Value::as_u64)
            && (arr.len() as u64) < min_i
        {
            return Err(LoiApi::new(
                400_u16,
                format!("Số phần tử của «{ten}» nhỏ hơn tối thiểu ({min_i})"),
                Some("invalid_request_error"),
                Some("invalid_request"),
            ));
        }
        if let Some(max_i) = spec_obj.get("maxItems").and_then(Value::as_u64)
            && (arr.len() as u64) > max_i
        {
            return Err(LoiApi::new(
                400_u16,
                format!("Số phần tử của «{ten}» vượt quá tối đa ({max_i})"),
                Some("invalid_request_error"),
                Some("invalid_request"),
            ));
        }
        if let Some(items_spec) = spec_obj.get("items").filter(|v| v.is_object()) {
            for (i, item_val) in arr.iter().enumerate() {
                let ten_con = format!("{ten}[{i}]");
                kiem_tra_gia_tri_theo_luoc_do(item_val, items_spec, &ten_con, do_sau + 1_usize)?;
            }
        }
    }

    // 6. Đệ quy object
    if let Some(map) = val.as_object() {
        if let Some(req_arr) = spec_obj.get("required").and_then(Value::as_array) {
            for r in req_arr {
                if let Some(r_str) = r.as_str()
                    && !map.contains_key(r_str)
                {
                    let ten_hien = if ten.is_empty() {
                        r_str.to_string()
                    } else {
                        format!("{ten}.{r_str}")
                    };
                    return Err(LoiApi::new(
                        400_u16,
                        format!("Thiếu tham số bắt buộc: «{ten_hien}»"),
                        Some("invalid_request_error"),
                        Some("invalid_request"),
                    ));
                }
            }
        }
        if let Some(props) = spec_obj.get("properties").and_then(Value::as_object) {
            let cho_phep_them = spec_obj
                .get("additionalProperties")
                .and_then(Value::as_bool)
                != Some(false);
            if !cho_phep_them {
                for k in map.keys() {
                    if !props.contains_key(k) {
                        let ten_k = if ten.is_empty() {
                            k.clone()
                        } else {
                            format!("{ten}.{k}")
                        };
                        return Err(LoiApi::new(
                            400_u16,
                            format!("Tham số «{ten_k}» không được phép theo lược đồ"),
                            Some("invalid_request_error"),
                            Some("invalid_request"),
                        ));
                    }
                }
            }
            for (k, sub_v) in map {
                if let Some(p_spec) = props.get(k)
                    && p_spec.is_object()
                {
                    let ten_k = if ten.is_empty() {
                        k.clone()
                    } else {
                        format!("{ten}.{k}")
                    };
                    kiem_tra_gia_tri_theo_luoc_do(sub_v, p_spec, &ten_k, do_sau + 1_usize)?;
                }
            }
        }
    }

    Ok(())
}

/// Kiểm tra tham số đầu vào so với lược đồ khai báo trong `tinh_nang`.
pub(crate) fn kiem_tra_tham_so(
    tinh_nang: &Value,
    hanh_dong: &str,
    tham_so: &Map<String, Value>,
) -> Result<(), LoiApi> {
    let val_ts = Value::Object(tham_so.clone());
    kiem_tra_non_finite_va_do_sau(&val_ts, "", 0_usize, 10_usize)?;
    let raw = serde_json::to_vec(&val_ts).map_err(|_| {
        LoiApi::new(
            400_u16,
            "Tham số không serialize được thành JSON",
            Some("invalid_request_error"),
            Some("invalid_request"),
        )
    })?;
    let luoc_do = lay_luoc_do_tham_so(tinh_nang, hanh_dong);
    // Chuỗi mà module tự khai `maxLength` lớn hơn trần chung (tệp âm thanh mã base64…) thì theo mức khai đó, kiểm ở lược đồ
    // bên dưới. Yêu cầu của khách vẫn bị hàng chờ duyệt giữ ở trần chung.
    let khai_rieng: usize = tham_so
        .iter()
        .filter(|(k, _)| {
            luoc_do.is_some_and(|l| l["properties"][k.as_str()]["maxLength"].as_u64().is_some_and(|n| n > TRAN_THAM_SO_BYTE as u64))
        })
        .filter_map(|(_, v)| v.as_str().map(str::len))
        .sum();
    if raw.len().saturating_sub(khai_rieng) > TRAN_THAM_SO_BYTE {
        return Err(LoiApi::new(
            400_u16,
            "Kích thước tham số vượt quá giới hạn 8 KB",
            Some("invalid_request_error"),
            Some("invalid_request"),
        ));
    }
    let Some(luoc_do) = luoc_do else {
        return Ok(());
    };
    kiem_tra_gia_tri_theo_luoc_do(&val_ts, luoc_do, "", 0_usize)
}

// ───────────── Tra cứu & thực thi thực thể dùng chung ─────────────

fn nhom_hien_thi(entity: &Map<String, Value>) -> Value {
    match entity.get("nhom").and_then(Value::as_str) {
        Some(n) if !n.trim().is_empty() => {
            Value::String(n.chars().take(40_usize).collect())
        }
        _ => Value::Null,
    }
}

/// Thực thể hạn chế: bản ghi có trường `rieng_tu` (đã chuẩn hoá ở [`dung_ban_ghi_thuc_the`]).
/// Dấu dùng chung cho trợ lý và các cổng quyền; không dựng dấu thứ hai.
pub(crate) fn thuc_the_han_che(item: &Map<String, Value>) -> bool {
    item.contains_key("rieng_tu")
}

/// Chỉ quản trị/chủ nhà đã xác thực ngoài MCP được truy cập mục hạn chế.
fn duoc_truy_cap_thuc_the(
    danh_tinh: Option<&DanhTinh>,
    qua_mcp: bool,
    item: &Map<String, Value>,
) -> bool {
    !thuc_the_han_che(item)
        || (!qua_mcp
            && !crate::cong_mcp::qua_mcp()
            && danh_tinh.is_some_and(|dt| dt.loai == LoaiNguoiGoi::QuanTri))
}

pub(crate) fn duoc_thay_thuc_the(danh_tinh: &DanhTinh, item: &Map<String, Value>) -> bool {
    duoc_truy_cap_thuc_the(Some(danh_tinh), false, item)
}

#[cfg(test)]
#[tokio::test]
async fn rieng_tu_giu_dau_qua_trang_thai_va_kiem_nguon_that() {
    let qt = DanhTinh {
        loai: LoaiNguoiGoi::QuanTri,
        id: "mcp".to_string(),
        pham_vi: vec!["mcp".to_string()],
    };
    let khach = DanhTinh {
        loai: LoaiNguoiGoi::Khach,
        id: "quan_tri".to_string(),
        pham_vi: vec!["*".to_string()],
    };
    let dung = |raw: &Map<String, Value>| {
        dung_ban_ghi_thuc_the(
            "gia.muc",
            "gia",
            raw,
            &BTreeMap::new(),
            &BTreeMap::new(),
            json!({"rieng_tu": "thuong"}),
        )
    };
    let thuong = dung(&Map::new());
    assert!(!thuong.contains_key("rieng_tu"));
    assert!(duoc_thay_thuc_the(&khach, &thuong));

    for dau in [
        json!("chi_trong_nha"),
        json!("thuong"),
        json!("gia_tri_la"),
        json!(""),
        Value::Null,
        json!(false),
        json!(0),
        json!([]),
        json!({}),
    ] {
        let mut raw = Map::new();
        raw.insert("rieng_tu".to_string(), dau);
        let muc = dung(&raw);
        assert_eq!(muc["rieng_tu"], "chi_trong_nha");
        assert!(thuc_the_han_che(&muc));
        assert!(!duoc_thay_thuc_the(&khach, &muc));
        assert!(!duoc_truy_cap_thuc_the(None, false, &muc));
        assert!(duoc_thay_thuc_the(&qt, &muc));
        crate::cong_mcp::trong_nguon_mcp(async {
            tokio::task::yield_now().await;
            assert!(!duoc_thay_thuc_the(&qt, &muc));
            assert!(duoc_thay_thuc_the(&qt, &thuong));
        })
        .await;
        assert!(duoc_thay_thuc_the(&qt, &muc));
    }
}

fn dung_ban_ghi_thuc_the(
    id_thuc_the: &str,
    mod_id: &str,
    raw: &Map<String, Value>,
    ghi_de: &BTreeMap<String, String>,
    da_xn: &BTreeMap<String, String>,
    trang_thai: Value,
) -> Map<String, Value> {
    let (rr_mac_dinh, rr_hieu_luc, cho_xac_nhan) =
        tinh_rui_ro_hieu_luc(id_thuc_the, raw, ghi_de, da_xn);
    let ten = raw
        .get("ten")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .unwrap_or(id_thuc_the);
    let loai = raw
        .get("loai")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .unwrap_or("thiet_bi");
    let khu = raw.get("khu").cloned().unwrap_or(Value::Null);
    let thuoc_tinh = raw
        .get("thuoc_tinh")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    let tinh_nang = raw
        .get("tinh_nang")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();

    let mut muc = Map::new();
    muc.insert("id".to_string(), Value::String(id_thuc_the.to_string()));
    muc.insert("ten".to_string(), Value::String(ten.to_string()));
    muc.insert("loai".to_string(), Value::String(loai.to_string()));
    muc.insert("khu".to_string(), khu);
    muc.insert("nhom".to_string(), nhom_hien_thi(raw));
    muc.insert("thuoc_tinh".to_string(), Value::Object(thuoc_tinh));
    muc.insert("tinh_nang".to_string(), Value::Array(tinh_nang));
    muc.insert("rui_ro_mac_dinh".to_string(), Value::String(rr_mac_dinh));
    muc.insert("rui_ro".to_string(), Value::String(rr_hieu_luc));
    muc.insert("cho_xac_nhan".to_string(), Value::Bool(cho_xac_nhan));
    // Định nghĩa do bên thứ ba viết có thể đổi giữa lúc quản trị đọc và lúc bấm duyệt ⇒ nêu băm để lượt duyệt gửi lại đúng bản đã đọc.
    if muc["thuoc_tinh"]["nguon_ngoai"] == true {
        let bam = bam_tinh_nang(&muc["tinh_nang"], muc["rui_ro_mac_dinh"].as_str());
        muc.insert("bam_dinh_nghia".to_string(), Value::String(bam));
    }
    muc.insert("module".to_string(), Value::String(mod_id.to_string()));
    // Không khai `rieng_tu` thì giữ hành vi cũ; đã khai bất kỳ giá trị nào (kể cả lạ, rỗng, null,
    // sai kiểu) đều chuẩn hoá thành hạn chế nhất, không để dấu mất khi ghép trạng thái.
    if raw.contains_key("rieng_tu") {
        muc.insert("rieng_tu".to_string(), Value::String("chi_trong_nha".to_string()));
    }
    muc.insert("trang_thai".to_string(), trang_thai);
    muc
}

/// Gộp danh sách thực thể từ mọi `NguonThucThe` đã đăng ký kèm lọc và rủi ro hiệu lực.
/// `cho_phep` xét ngay khi dựng bản ghi, trước khi đọc trạng thái, tìm kiếm và tính tổng.
#[allow(clippy::too_many_arguments)]
async fn lay_danh_sach_thuc_the_loc(
    state: &AppState,
    cho_phep: &(dyn Fn(&Map<String, Value>) -> bool + Sync),
    loc_q: Option<&str>,
    loc_loai: Option<&str>,
    loc_khu: Option<&str>,
    loc_module: Option<&str>,
    loc_rui_ro: Option<&str>,
) -> Result<(Vec<Map<String, Value>>, Vec<Value>), LoiApi> {
    let (ghi_de, da_xn) = doc_ghi_de_va_xac_nhan(state)?;
    let ds_nguon = state.quan_tri.thiet_bi.danh_sach_nguon();
    let mut ket_qua = Vec::new();
    let mut loi_module = Vec::new();
    let mut id_da_co = BTreeSet::new();

    for nguon in ds_nguon {
        let mod_id = nguon.id().to_string();
        let tien_to = format!("{}.", nguon.tien_to());
        let raw_entities = match tokio::time::timeout(
            Duration::from_secs(5_u64),
            nguon.thuc_the(),
        )
        .await
        {
            Ok(Ok(ds)) => ds,
            Ok(Err(_)) => {
                // Lỗi thô của nguồn có thể chứa nội dung mục hạn chế: chỉ báo chung.
                loi_module.push(json!({"module": mod_id, "loi": "module không trả danh mục"}));
                continue;
            }
            Err(_) => {
                loi_module.push(json!({"module": mod_id, "loi": "quá hạn gọi thuc_the"}));
                continue;
            }
        };

        let mut hop_le = Vec::new();
        let mut ids = Vec::new();
        for item in raw_entities {
            let Some(obj) = item.as_object() else {
                continue;
            };
            let Some(e_id) = obj.get("id").and_then(Value::as_str) else {
                continue;
            };
            if !e_id.starts_with(&tien_to) {
                tracing::warn!(module = %mod_id, "Thực thể sai tiền tố, bỏ qua");
                continue;
            }
            if !id_da_co.insert(e_id.to_string()) {
                tracing::warn!(module = %mod_id, "Thực thể trùng id, bỏ qua");
                continue;
            }
            let muc = dung_ban_ghi_thuc_the(
                e_id,
                &mod_id,
                obj,
                &ghi_de,
                &da_xn,
                Value::Null,
            );
            // Ghi cả hai chiều để nguồn bỏ hạn chế thì dấu cũ cũng mất ngay ở lượt đọc danh sách.
            state.quan_tri.thiet_bi.bo_phat.ghi_nhan_han_che(e_id, thuc_the_han_che(&muc));
            // Lọc quyền trước khi xin trạng thái: mục không được thấy không bị đọc trạng thái,
            // không vào tìm kiếm, bộ lọc hay tổng số của người gọi.
            if cho_phep(&muc) {
                ids.push(e_id.to_string());
                hop_le.push(muc);
            }
        }

        if !ids.is_empty()
            && let Ok(Ok(tt_map)) = tokio::time::timeout(
                Duration::from_secs(5_u64),
                nguon.trang_thai(ids),
            )
            .await
        {
            for muc in &mut hop_le {
                if let Some(id_s) = muc.get("id").and_then(Value::as_str)
                    && let Some(tt) = tt_map.get(id_s)
                {
                    muc.insert("trang_thai".to_string(), tt.clone());
                }
            }
        }

        ket_qua.extend(hop_le);
    }

    let q_chuan = loc_q
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(bo_dau);

    let loc_lai = ket_qua
        .into_iter()
        .filter(|item| {
            if let Some(ref qc) = q_chuan {
                let ten = item.get("ten").and_then(Value::as_str).unwrap_or("");
                let id = item.get("id").and_then(Value::as_str).unwrap_or("");
                if !bo_dau(ten).contains(qc) && !bo_dau(id).contains(qc) {
                    return false;
                }
            }
            if let Some(l) = loc_loai
                && item.get("loai").and_then(Value::as_str) != Some(l)
            {
                return false;
            }
            if let Some(k) = loc_khu
                && item.get("khu").and_then(Value::as_str) != Some(k)
            {
                return false;
            }
            if let Some(m) = loc_module
                && item.get("module").and_then(Value::as_str) != Some(m)
            {
                return false;
            }
            if let Some(r) = loc_rui_ro
                && item.get("rui_ro").and_then(Value::as_str) != Some(r)
            {
                return false;
            }
            true
        })
        .collect();

    Ok((loc_lai, loi_module))
}

/// Đường thông thường không kèm danh tính: mặc định loại mục hạn chế, trước khi đọc trạng thái.
/// Nơi có danh tính đã xác thực dùng bản `_cho`; chỉ tích hợp trợ lý kiểm vai thật mới dùng bản `_noi_bo`.
#[allow(clippy::too_many_arguments)]
pub(crate) async fn lay_danh_sach_thuc_the(
    state: &AppState,
    loc_q: Option<&str>,
    loc_loai: Option<&str>,
    loc_khu: Option<&str>,
    loc_module: Option<&str>,
    loc_rui_ro: Option<&str>,
) -> Result<(Vec<Map<String, Value>>, Vec<Value>), LoiApi> {
    lay_danh_sach_thuc_the_loc(state, &|item| duoc_truy_cap_thuc_the(None, false, item), loc_q, loc_loai, loc_khu, loc_module, loc_rui_ro).await
}

/// Đường nội bộ đáng tin cậy cho trợ lý tự kiểm vai thật trước khi gọi; không dùng cho cổng ngoài.
#[allow(clippy::too_many_arguments)]
pub(crate) async fn lay_danh_sach_thuc_the_noi_bo(
    state: &AppState,
    loc_q: Option<&str>,
    loc_loai: Option<&str>,
    loc_khu: Option<&str>,
    loc_module: Option<&str>,
    loc_rui_ro: Option<&str>,
) -> Result<(Vec<Map<String, Value>>, Vec<Value>), LoiApi> {
    lay_danh_sach_thuc_the_loc(state, &|item| !crate::cong_mcp::qua_mcp() || !thuc_the_han_che(item), loc_q, loc_loai, loc_khu, loc_module, loc_rui_ro).await
}

/// Danh sách cho một danh tính đã xác thực; `qua_mcp` thì mục hạn chế luôn bị loại,
/// bất kể phạm vi khoá hay quyền bao quanh.
#[allow(clippy::too_many_arguments)]
pub(crate) async fn lay_danh_sach_thuc_the_cho(
    state: &AppState,
    danh_tinh: &DanhTinh,
    qua_mcp: bool,
    loc_q: Option<&str>,
    loc_loai: Option<&str>,
    loc_khu: Option<&str>,
    loc_module: Option<&str>,
    loc_rui_ro: Option<&str>,
) -> Result<(Vec<Map<String, Value>>, Vec<Value>), LoiApi> {
    lay_danh_sach_thuc_the_loc(
        state,
        &|item| duoc_truy_cap_thuc_the(Some(danh_tinh), qua_mcp, item),
        loc_q,
        loc_loai,
        loc_khu,
        loc_module,
        loc_rui_ro,
    )
    .await
}

fn tim_nguon_theo_id(state: &AppState, id_thuc_the: &str) -> Option<Arc<dyn NguonThucThe>> {
    let (tien_to, _) = id_thuc_the.split_once('.')?;
    state
        .quan_tri
        .thiet_bi
        .danh_sach_nguon()
        .into_iter()
        .find(|n| n.tien_to() == tien_to)
}

/// Tra danh mục và kiểm quyền trước khi đọc trạng thái hoặc thực hiện hành động.
async fn tra_ban_ghi_thuc_the(
    state: &AppState,
    cho_phep: &(dyn Fn(&Map<String, Value>) -> bool + Sync),
    id_thuc_the: &str,
) -> Result<Option<(Arc<dyn NguonThucThe>, Map<String, Value>)>, LoiApi> {
    let Some(nguon) = tim_nguon_theo_id(state, id_thuc_the) else {
        return Ok(None);
    };
    let raw_entities = match tokio::time::timeout(
        Duration::from_secs(5_u64),
        nguon.thuc_the(),
    )
    .await
    {
        Ok(Ok(ds)) => ds,
        _ => return Ok(None),
    };

    let Some(raw) = raw_entities
        .iter()
        .filter_map(Value::as_object)
        .find(|o| o.get("id").and_then(Value::as_str) == Some(id_thuc_the))
    else {
        return Ok(None);
    };

    let (ghi_de, da_xn) = doc_ghi_de_va_xac_nhan(state)?;
    let muc = dung_ban_ghi_thuc_the(
        id_thuc_the,
        nguon.id(),
        raw,
        &ghi_de,
        &da_xn,
        Value::Null,
    );
    state
        .quan_tri
        .thiet_bi
        .bo_phat
        .ghi_nhan_han_che(id_thuc_the, thuc_the_han_che(&muc));
    if !cho_phep(&muc) {
        return Ok(None);
    }
    Ok(Some((nguon, muc)))
}

/// Giữ nguyên `null` nếu nguồn trả trạng thái có giá trị `null`.
async fn doc_trang_thai_tu_nguon(
    nguon: &dyn NguonThucThe,
    id_thuc_the: &str,
    han: Duration,
) -> Option<Value> {
    let mut tt = tokio::time::timeout(
        han,
        nguon.trang_thai(vec![id_thuc_the.to_string()]),
    )
    .await
    .ok()?
    .ok()?;
    tt.remove(id_thuc_the)
}

/// Lấy thông tin và trạng thái của một thực thể theo `id`.
async fn lay_mot_thuc_the_loc(
    state: &AppState,
    cho_phep: &(dyn Fn(&Map<String, Value>) -> bool + Sync),
    id_thuc_the: &str,
) -> Result<Option<Map<String, Value>>, LoiApi> {
    let Some((nguon, mut muc)) = tra_ban_ghi_thuc_the(state, cho_phep, id_thuc_the).await? else {
        return Ok(None);
    };
    let trang_thai = doc_trang_thai_tu_nguon(
        nguon.as_ref(),
        id_thuc_the,
        Duration::from_secs(5_u64),
    )
    .await
    .unwrap_or(Value::Null);
    muc.insert("trang_thai".to_string(), trang_thai);
    Ok(Some(muc))
}

/// Đường thông thường không kèm danh tính: mục hạn chế trả như không tồn tại,
/// và không xin trạng thái từ module. Nơi có danh tính dùng bản `_cho`.
pub(crate) async fn lay_mot_thuc_the(
    state: &AppState,
    id_thuc_the: &str,
) -> Result<Option<Map<String, Value>>, LoiApi> {
    lay_mot_thuc_the_loc(state, &|item| duoc_truy_cap_thuc_the(None, false, item), id_thuc_the).await
}

/// Đường nội bộ đáng tin cậy cho trợ lý tự kiểm vai thật và quản trị đã xác thực lại;
/// không dùng cho cổng ngoài.
pub(crate) async fn lay_mot_thuc_the_noi_bo(
    state: &AppState,
    id_thuc_the: &str,
) -> Result<Option<Map<String, Value>>, LoiApi> {
    lay_mot_thuc_the_loc(state, &|item| !crate::cong_mcp::qua_mcp() || !thuc_the_han_che(item), id_thuc_the).await
}

/// Một mục cho danh tính đã xác thực; `qua_mcp` thì mục hạn chế luôn như không tồn tại.
pub(crate) async fn lay_mot_thuc_the_cho(
    state: &AppState,
    danh_tinh: &DanhTinh,
    qua_mcp: bool,
    id_thuc_the: &str,
) -> Result<Option<Map<String, Value>>, LoiApi> {
    lay_mot_thuc_the_loc(
        state,
        &|item| duoc_truy_cap_thuc_the(Some(danh_tinh), qua_mcp, item),
        id_thuc_the,
    )
    .await
}

async fn doc_trang_thai_loc(
    state: &AppState,
    cho_phep: &(dyn Fn(&Map<String, Value>) -> bool + Sync),
    id_thuc_the: &str,
) -> Option<Value> {
    let (nguon, _) = tra_ban_ghi_thuc_the(state, cho_phep, id_thuc_the).await.ok()??;
    doc_trang_thai_tu_nguon(nguon.as_ref(), id_thuc_the, Duration::from_secs(3)).await
}

/// Không kèm danh tính thì mục hạn chế trả như không tồn tại.
pub(crate) async fn doc_trang_thai(state: &AppState, id_thuc_the: &str) -> Option<Value> {
    doc_trang_thai_loc(
        state,
        &|item| duoc_truy_cap_thuc_the(None, false, item),
        id_thuc_the,
    )
    .await
}

/// Trạng thái qua đường nội bộ đáng tin cậy cho trợ lý tự kiểm vai thật.
pub(crate) async fn doc_trang_thai_noi_bo(state: &AppState, id_thuc_the: &str) -> Option<Value> {
    if crate::cong_mcp::qua_mcp() {
        return doc_trang_thai(state, id_thuc_the).await;
    }
    let nguon = tim_nguon_theo_id(state, id_thuc_the)?;
    doc_trang_thai_tu_nguon(nguon.as_ref(), id_thuc_the, Duration::from_secs(3)).await
}

/// Trạng thái cho danh tính đã xác thực; mục hạn chế qua MCP hoặc với khách trả `None`
/// như mục không tồn tại, và không xin trạng thái từ module.
pub(crate) async fn doc_trang_thai_cho(
    state: &AppState,
    danh_tinh: &DanhTinh,
    qua_mcp: bool,
    id_thuc_the: &str,
) -> Option<Value> {
    doc_trang_thai_loc(
        state,
        &|item| duoc_truy_cap_thuc_the(Some(danh_tinh), qua_mcp, item),
        id_thuc_the,
    )
    .await
}

/// Gọi trực tiếp `NguonThucThe::thuc_hien_cho` cho thực thể (dùng lại bởi `phe_duyet.rs`).
pub(crate) async fn goi_module_thuc_hien(
    state: &AppState,
    nguoi_goi: &str,
    id_thuc_the: &str,
    hanh_dong: &str,
    tham_so: &Map<String, Value>,
) -> Result<Value, LoiApi> {
    let nguon = if crate::cong_mcp::qua_mcp() {
        let Some((nguon, _)) = tra_ban_ghi_thuc_the(
            state,
            &|item| duoc_truy_cap_thuc_the(None, true, item),
            id_thuc_the,
        )
        .await? else {
            return Err(LoiApi::new(
                404_u16,
                format!("Không tìm thấy thực thể «{id_thuc_the}»"),
                Some("invalid_request_error"),
                Some("not_found"),
            ));
        };
        nguon
    } else {
        let Some(nguon) = tim_nguon_theo_id(state, id_thuc_the) else {
            return Err(LoiApi::new(
                502_u16,
                format!("Module cho thực thể «{id_thuc_the}» hiện không sẵn sàng."),
                Some("server_error"),
                Some("upstream_error"),
            ));
        };
        nguon
    };
    let loi = |cau: &str| LoiApi::new(502_u16, cau, Some("server_error"), Some("upstream_error"));
    let kq = nguon
        .thuc_hien_cho(
            nguoi_goi.to_string(),
            id_thuc_the.to_string(),
            hanh_dong.to_string(),
            tham_so.clone(),
        )
        .await
        .map_err(|_| loi("Module lỗi khi thực hiện hành động."))?;
    // Module nói không làm được thì đó là lỗi: đừng trả 200 rồi ghi nhật ký «thành công».
    if kq.get("ok") == Some(&Value::Bool(false)) {
        let cau = kq.get("loi").and_then(Value::as_str).unwrap_or("Module không thực hiện được hành động.");
        return Err(loi(cau));
    }
    Ok(kq)
}

/// Như [`thuc_hien_hanh_dong`] nhưng biết nguồn gọi: qua MCP thì mục hạn chế luôn bị
/// từ chối như không tồn tại, trước khi gọi module, bất kể quyền bao quanh.
#[allow(clippy::too_many_arguments)]
pub(crate) async fn thuc_hien_hanh_dong_cho(
    state: &AppState,
    danh_tinh: &DanhTinh,
    qua_mcp: bool,
    item: &Map<String, Value>,
    id_thuc_the: &str,
    hanh_dong: &str,
    tham_so: &Map<String, Value>,
    xac_nhan: bool,
    ly_do: &str,
) -> Result<(StatusCode, Value), LoiApi> {
    if !duoc_truy_cap_thuc_the(Some(danh_tinh), qua_mcp, item) {
        return Err(LoiApi::new(404_u16, format!("Không tìm thấy thực thể «{id_thuc_the}»"), Some("invalid_request_error"), Some("not_found")));
    }
    thuc_hien_hanh_dong(state, danh_tinh, item, id_thuc_the, hanh_dong, tham_so, xac_nhan, ly_do).await
}

/// Cổng thực hiện hành động thiết bị dùng chung (`200` thực thi ngay hoặc `202` vào hàng chờ phê duyệt).
#[allow(clippy::too_many_arguments)]
pub(crate) async fn thuc_hien_hanh_dong(
    state: &AppState,
    danh_tinh: &DanhTinh,
    item: &Map<String, Value>,
    id_thuc_the: &str,
    hanh_dong: &str,
    tham_so: &Map<String, Value>,
    xac_nhan: bool,
    ly_do: &str,
) -> Result<(StatusCode, Value), LoiApi> {
    // Mục hạn chế với người không được thấy trả như không tồn tại, từ chối trước khi gọi module.
    if !duoc_thay_thuc_the(danh_tinh, item) {
        return Err(LoiApi::new(404_u16, format!("Không tìm thấy thực thể «{id_thuc_the}»"), Some("invalid_request_error"), Some("not_found")));
    }
    let han_che = thuc_the_han_che(item);
    // Nhật ký của mục hạn chế chỉ giữ thông tin vận hành: không id, hành động, tham số, lý do hay lỗi thô.
    let id_log = if han_che { "thuc-the-han-che" } else { id_thuc_the };
    let hd_log = if han_che { "hanh-dong-han-che" } else { hanh_dong };
    let tinh_nang = item
        .get("tinh_nang")
        .cloned()
        .unwrap_or_else(|| json!([]));
    let cac_hd = cac_hanh_dong_ho_tro(&tinh_nang);
    if !cac_hd.iter().any(|h| h == hanh_dong) {
        return Err(LoiApi::new(
            400_u16,
            format!(
                "Hành động «{hanh_dong}» không nằm trong tính năng hỗ trợ của thực thể «{id_thuc_the}»"
            ),
            Some("invalid_request_error"),
            Some("invalid_action"),
        ));
    }

    // Trước cả kiểm tham số và hàng chờ: người duyệt không nên phải xét thứ khách không bao giờ được làm.
    if danh_tinh.loai != LoaiNguoiGoi::QuanTri && hanh_dong_chi_quan_tri(&tinh_nang, hanh_dong) {
        return Err(LoiApi::new(
            403_u16,
            "Hành động này chỉ dành cho quản trị.",
            Some("permission_error"),
            Some("admin_only_action"),
        ));
    }
    kiem_tra_tham_so(&tinh_nang, hanh_dong, tham_so)?;

    if danh_tinh.loai == LoaiNguoiGoi::Khach {
        state
            .quan_tri
            .thiet_bi
            .kiem_tra_tan_suat(&danh_tinh.id, id_thuc_the)?;
    }

    let la_quan_tri = danh_tinh.loai == LoaiNguoiGoi::QuanTri;
    let nguoi_goi = &danh_tinh.id;
    let nguon_dau = if la_quan_tri { "quan_tri" } else { "http" };
    let nguy_hiem = hanh_dong_nguy_hiem(item, hanh_dong);

    if nguy_hiem {
        if la_quan_tri {
            if !xac_nhan {
                let mut them = BTreeMap::new();
                them.insert("thuc_the".to_string(), Value::String(id_log.to_string()));
                them.insert("hanh_dong".to_string(), Value::String(hd_log.to_string()));
                them.insert("nguoi_goi".to_string(), Value::String(nguoi_goi.clone()));
                them.insert("nguon".to_string(), Value::String(nguon_dau.to_string()));
                state.xac_thuc_web.ghi_nhat_ky(
                    state,
                    "thiet_bi",
                    "canh_bao",
                    &format!(
                        "Từ chối 409: hành động nguy hiểm «{hd_log}» trên «{id_log}» cần quản trị xác nhận"
                    ),
                    them,
                );
                return Err(LoiApi::new(
                    409_u16,
                    format!(
                        "Hành động «{hanh_dong}» trên thực thể «{id_thuc_the}» có mức rủi ro nguy hiểm, cần gửi kèm «xac_nhan: true»."
                    ),
                    Some("invalid_request_error"),
                    Some("can_xac_nhan"),
                ));
            }
        } else {
            let pd = phe_duyet::them_hang_cho(
                state,
                nguoi_goi,
                id_thuc_the,
                hanh_dong,
                tham_so,
                ly_do,
                Some(&tinh_nang),
            )?;
            let pd_id = pd
                .get("id")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let mut them = BTreeMap::new();
            them.insert("phe_duyet_id".to_string(), Value::String(pd_id.clone()));
            them.insert("thuc_the".to_string(), Value::String(id_thuc_the.to_string()));
            them.insert("hanh_dong".to_string(), Value::String(hanh_dong.to_string()));
            them.insert("nguoi_goi".to_string(), Value::String(nguoi_goi.clone()));
            them.insert("nguon".to_string(), Value::String(nguon_dau.to_string()));
            them.insert("ly_do".to_string(), Value::String(ly_do.to_string()));
            state.xac_thuc_web.ghi_nhat_ky(
                state,
                "thiet_bi",
                "thong_tin",
                &format!(
                    "Tạo yêu cầu phê duyệt {pd_id}: «{nguoi_goi}» yêu cầu «{hanh_dong}» trên «{id_thuc_the}» (nguy hiểm)"
                ),
                them,
            );
            return Ok((
                StatusCode::ACCEPTED,
                json!({
                    "ok": true,
                    "phe_duyet_id": pd_id,
                    "trang_thai": "cho_phe_duyet",
                    "cho_phe_duyet": true,
                }),
            ));
        }
    }

    // Ghi ý định TRƯỚC khi chạm thiết bị: máy chủ sập giữa chừng vẫn còn dấu vết ai đã ra lệnh.
    if nguy_hiem {
        let mut them = BTreeMap::new();
        them.insert("thuc_the".to_string(), Value::String(id_log.to_string()));
        them.insert("hanh_dong".to_string(), Value::String(hd_log.to_string()));
        them.insert("nguoi_goi".to_string(), Value::String(nguoi_goi.clone()));
        them.insert("nguon".to_string(), Value::String(nguon_dau.to_string()));
        state.xac_thuc_web.ghi_nhat_ky(
            state,
            "thiet_bi",
            "canh_bao",
            &format!("«{nguoi_goi}» ra lệnh nguy hiểm «{hd_log}» trên «{id_log}»"),
            them,
        );
    }

    let kq = match goi_module_thuc_hien(state, nguoi_goi, id_thuc_the, hanh_dong, tham_so).await {
        Ok(v) => v,
        Err(e) => {
            let mut them = BTreeMap::new();
            them.insert("thuc_the".to_string(), Value::String(id_log.to_string()));
            them.insert("hanh_dong".to_string(), Value::String(hd_log.to_string()));
            them.insert("nguoi_goi".to_string(), Value::String(nguoi_goi.clone()));
            them.insert("nguon".to_string(), Value::String(nguon_dau.to_string()));
            if !han_che {
                them.insert("loi".to_string(), Value::String(e.thong_diep.clone()));
            }
            state.xac_thuc_web.ghi_nhat_ky(
                state,
                "thiet_bi",
                "loi",
                &format!("Module lỗi khi thực hiện «{hd_log}» trên «{id_log}»"),
                them,
            );
            // Lỗi thô của module cho mục hạn chế không được trả nguyên ra ngoài.
            if han_che {
                return Err(LoiApi::new(
                    e.ma,
                    "Module lỗi khi thực hiện hành động.",
                    Some("server_error"),
                    Some("upstream_error"),
                ));
            }
            return Err(e);
        }
    };

    let luoc_do = lay_luoc_do_tham_so(&tinh_nang, hanh_dong);
    let ts_sach = lam_sach_tham_so(tham_so, luoc_do);
    let mut them = BTreeMap::new();
    them.insert("thuc_the".to_string(), Value::String(id_log.to_string()));
    them.insert("hanh_dong".to_string(), Value::String(hd_log.to_string()));
    them.insert("nguoi_goi".to_string(), Value::String(nguoi_goi.clone()));
    them.insert("nguon".to_string(), Value::String(nguon_dau.to_string()));
    if !han_che {
        them.insert("tham_so".to_string(), Value::Object(ts_sach));
    }
    state.xac_thuc_web.ghi_nhat_ky(
        state,
        "thiet_bi",
        "thong_tin",
        &format!("Thực hiện thành công hành động «{hd_log}» trên «{id_log}»"),
        them,
    );

    Ok((StatusCode::OK, kq))
}

// ───────────── Handlers HTTP ─────────────

async fn lay_thiet_bi(State(state): State<AppState>, req: Request) -> Response {
    let (danh_tinh, _phien, _slot) = match xac_thuc_v1(&state, &req) {
        Ok(v) => v,
        Err(e) => return loi_no_store(e),
    };
    let params = doc_query_params(req.uri().query());
    let q = query_get_trimmed(&params, "q");
    let loai = query_get_trimmed(&params, "loai");
    let khu = query_get_trimmed(&params, "khu");
    let module = query_get_trimmed(&params, "module");
    let rui_ro = query_get_trimmed(&params, "rui_ro");

    let snap = kho::nap_snapshot_va_model(&state.cau_hinh.data_dir);
    if let Err(e) = kiem_tra_pham_vi(
        &danh_tinh,
        &["thiet_bi:doc", "thiet_bi:ghi"],
        module.as_deref(),
        Some(&snap),
    ) {
        return loi_no_store(e);
    }

    let (mut ds, loi_module) = match lay_danh_sach_thuc_the_cho(
        &state,
        &danh_tinh,
        false,
        q.as_deref(),
        loai.as_deref(),
        khu.as_deref(),
        module.as_deref(),
        rui_ro.as_deref(),
    )
    .await
    {
        Ok(v) => v,
        Err(e) => return loi_no_store(e),
    };

    // Mục hạn chế biến mất hẳn khỏi danh sách và các bộ lọc của người không được thấy.
    ds.retain(|e| duoc_thay_thuc_the(&danh_tinh, e));
    if danh_tinh.loai == LoaiNguoiGoi::Khach {
        ds.retain(|e| {
            let mod_id = e.get("module").and_then(Value::as_str);
            danh_tinh.pham_vi.iter().any(|pv| {
                khop_pham_vi(pv, "thiet_bi:doc", mod_id, Some(&snap))
                    || khop_pham_vi(pv, "thiet_bi:ghi", mod_id, Some(&snap))
            })
        });
    }

    let loc_loai = ma_bo_loc(
        ds.iter()
            .filter_map(|e| e.get("loai").and_then(Value::as_str).map(str::to_string))
            .collect(),
    );
    let loc_khu = ma_bo_loc(
        ds.iter()
            .filter_map(|e| e.get("khu").and_then(Value::as_str).map(str::to_string))
            .collect(),
    );
    let loc_module = ma_bo_loc(
        ds.iter()
            .filter_map(|e| e.get("module").and_then(Value::as_str).map(str::to_string))
            .collect(),
    );

    let thuc_the_json: Vec<Value> = ds.into_iter().map(Value::Object).collect();
    json_no_store(json!({
        "thuc_the": thuc_the_json,
        "loi_module": loi_module,
        "loai": loc_loai,
        "khu": loc_khu,
        "module": loc_module,
        "rui_ro": ["doc", "ghi", "nguy_hiem"],
    }))
}

/// Snapshot SSE stub cho `GET /api/thiet-bi/su-kien`.
///
/// Hiện trả phản hồi một lượt (trả `: giu_ket_noi\n\n` khi hàng đợi trống) vì
/// `Cargo.toml` chưa có `tokio-stream`/`futures-util`.
fn sse_su_kien(state: &AppState, req: Request) -> Response {
    let (danh_tinh, _phien, _slot) = match xac_thuc_v1(state, &req) {
        Ok(v) => v,
        Err(e) => return loi_no_store(e),
    };
    let snap = kho::nap_snapshot_va_model(&state.cau_hinh.data_dir);
    if let Err(e) = kiem_tra_pham_vi(
        &danh_tinh,
        &["thiet_bi:su_kien_doc", "thiet_bi:su_kien"],
        None,
        Some(&snap),
    ) {
        return loi_no_store(e);
    }

    let giu = match state.quan_tri.thiet_bi.dang_ky_listener(
        danh_tinh.loai,
        &danh_tinh.id,
        danh_tinh.pham_vi.clone(),
    ) {
        Ok(g) => g,
        Err(e) => return loi_no_store(e),
    };

    // Snapshot một lượt (vì crate `tokio-stream`/`futures-util` không có trong Cargo.toml).
    // Mọi sự kiện `phe_duyet*` đã được lọc chỉ phát cho `QuanTri` tại `BoPhatSuKien::phat`.
    let cac_sk = giu.rut_su_kien();
    drop(giu);

    let body_text = if cac_sk.is_empty() {
        ": giu_ket_noi\n\n".to_string()
    } else {
        let mut out = String::new();
        for sk in cac_sk {
            if let Ok(s) = serde_json::to_string(&sk) {
                out.push_str(&dong_sse(&s));
            }
        }
        if out.is_empty() {
            ": giu_ket_noi\n\n".to_string()
        } else {
            out
        }
    };

    let mut resp = Response::new(Body::from(body_text));
    *resp.status_mut() = StatusCode::OK;
    let headers = resp.headers_mut();
    headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("text/event-stream; charset=utf-8"),
    );
    headers.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("no-cache"),
    );
    headers.insert(
        header::CONNECTION,
        HeaderValue::from_static("keep-alive"),
    );
    headers.insert(
        HeaderName::from_static("x-accel-buffering"),
        HeaderValue::from_static("no"),
    );
    resp
}

fn do_sau_gia_tri(obj: &Value, hien: usize) -> usize {
    match obj {
        Value::Object(map) => {
            if map.is_empty() {
                hien + 1_usize
            } else {
                map.values()
                    .map(|v| do_sau_gia_tri(v, hien + 1_usize))
                    .max()
                    .unwrap_or(hien + 1_usize)
            }
        }
        Value::Array(arr) => {
            if arr.is_empty() {
                hien + 1_usize
            } else {
                arr.iter()
                    .map(|v| do_sau_gia_tri(v, hien + 1_usize))
                    .max()
                    .unwrap_or(hien + 1_usize)
            }
        }
        _ => hien,
    }
}

fn nguon_cua_danh_tinh(dt: &DanhTinh) -> String {
    if dt.loai == LoaiNguoiGoi::QuanTri {
        "quan_tri".to_string()
    } else if !dt.id.is_empty() {
        format!("khach:{}", dt.id)
    } else {
        "khong_ro".to_string()
    }
}

fn chuan_hoa_su_kien(than: &Map<String, Value>, nguon: &str) -> Result<Value, LoiApi> {
    let e_id = than
        .get("id")
        .or_else(|| than.get("thuc_the"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| {
            LoiApi::new(
                400_u16,
                "Thiếu hoặc sai trường «id»",
                Some("invalid_request_error"),
                Some("invalid_request"),
            )
        })?;

    let loai = match than.get("loai") {
        None | Some(Value::Null) => "trang_thai",
        Some(Value::String(s)) if !s.is_empty() => s.as_str(),
        Some(Value::String(_)) => "trang_thai",
        Some(_) => {
            return Err(LoiApi::new(
                400_u16,
                "Trường «loai» không hợp lệ (mẫu: ^[A-Za-z0-9_.:-]{1,64}$)",
                Some("invalid_request_error"),
                Some("invalid_request"),
            ));
        }
    };
    if !ma_su_kien_hop_le(loai) {
        return Err(LoiApi::new(
            400_u16,
            "Trường «loai» không hợp lệ (mẫu: ^[A-Za-z0-9_.:-]{1,64}$)",
            Some("invalid_request_error"),
            Some("invalid_request"),
        ));
    }
    if loai.starts_with("phe_duyet") {
        return Err(LoiApi::new(
            400_u16,
            "Loại sự kiện «phe_duyet*» được dành riêng cho hệ thống.",
            Some("invalid_request_error"),
            Some("invalid_request"),
        ));
    }

    let gia_tri = than.get("gia_tri").cloned().unwrap_or(Value::Null);
    let van_ban = serde_json::to_vec(&gia_tri).map_err(|_| {
        LoiApi::new(
            400_u16,
            "Trường «gia_tri» không serialize được thành JSON",
            Some("invalid_request_error"),
            Some("invalid_request"),
        )
    })?;
    if van_ban.len() > GIA_TRI_SU_KIEN_TOI_DA_BYTE {
        return Err(LoiApi::new(
            413_u16,
            format!("Trường «gia_tri» vượt trần {GIA_TRI_SU_KIEN_TOI_DA_BYTE} byte"),
            Some("invalid_request_error"),
            Some("payload_too_large"),
        ));
    }
    if do_sau_gia_tri(&gia_tri, 0_usize) > DO_SAU_GIA_TRI_TOI_DA {
        return Err(LoiApi::new(
            400_u16,
            format!("Trường «gia_tri» lồng quá sâu (tối đa {DO_SAU_GIA_TRI_TOI_DA})"),
            Some("invalid_request_error"),
            Some("invalid_request"),
        ));
    }

    Ok(json!({
        "id": e_id,
        "thuc_the": e_id,
        "loai": loai,
        "gia_tri": gia_tri,
        "nguon": nguon,
    }))
}

async fn bao_su_kien(state: &AppState, req: Request) -> Response {
    let (danh_tinh, _phien, _slot) = match xac_thuc_v1(state, &req) {
        Ok(v) => v,
        Err(e) => return loi_no_store(e),
    };
    let snap = kho::nap_snapshot_va_model(&state.cau_hinh.data_dir);
    if let Err(e) = kiem_tra_pham_vi(&danh_tinh, &["thiet_bi:su_kien"], None, Some(&snap)) {
        return loi_no_store(e);
    }
    let than = match doc_than_json_mac_dinh(state, req).await {
        Ok(t) => t,
        Err(e) => return loi_no_store(e),
    };
    let nguon = nguon_cua_danh_tinh(&danh_tinh);
    let mut sk = match chuan_hoa_su_kien(&than, &nguon) {
        Ok(v) => v,
        Err(e) => return loi_no_store(e),
    };
    let thuc_the_id = sk
        .get("thuc_the")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let item = match tra_ban_ghi_thuc_the(
        state,
        &|item| duoc_thay_thuc_the(&danh_tinh, item),
        &thuc_the_id,
    )
    .await
    {
        Ok(Some((_, v))) => v,
        Ok(None) => {
            return loi_no_store(LoiApi::new(
                404_u16,
                format!("Thực thể «{thuc_the_id}» không tồn tại trong danh mục lõi"),
                Some("invalid_request_error"),
                Some("not_found"),
            ));
        }
        Err(e) => return loi_no_store(e),
    };
    let mod_id = item.get("module").and_then(Value::as_str);
    if let Err(e) = kiem_tra_pham_vi(&danh_tinh, &["thiet_bi:su_kien"], mod_id, Some(&snap)) {
        return loi_no_store(e);
    }
    if let Some(obj) = sk.as_object_mut() {
        // Chỉ lấy dấu từ bản ghi do lõi dựng.
        obj.remove("rieng_tu");
        if let Some(dau) = item.get("rieng_tu") {
            obj.insert("rieng_tu".to_string(), dau.clone());
        }
        if let Some(m) = mod_id {
            obj.insert("module".to_string(), Value::String(m.to_string()));
        }
        obj.insert(
            "luc".to_string(),
            Value::String(ghi_iso_utc_secs(unix_now_secs())),
        );
    }
    state.quan_tri.thiet_bi.phat_su_kien(sk, Some(&snap));
    json_no_store(json!({"ok": true}))
}

async fn lay_chi_tiet(state: &AppState, id_thuc_the: &str, req: Request) -> Response {
    let (danh_tinh, _phien, _slot) = match xac_thuc_v1(state, &req) {
        Ok(v) => v,
        Err(e) => return loi_no_store(e),
    };
    let snap = kho::nap_snapshot_va_model(&state.cau_hinh.data_dir);
    if let Err(e) =
        kiem_tra_pham_vi(&danh_tinh, &["thiet_bi:doc", "thiet_bi:ghi"], None, Some(&snap))
    {
        return loi_no_store(e);
    }
    // Lọc theo danh tính ngay trong lớp truy cập, trước khi module bị xin trạng thái.
    let item = match lay_mot_thuc_the_cho(state, &danh_tinh, false, id_thuc_the).await {
        Ok(Some(v)) => v,
        Ok(None) => {
            return loi_no_store(LoiApi::new(
                404_u16,
                format!("Không tìm thấy thực thể «{id_thuc_the}»"),
                Some("invalid_request_error"),
                Some("not_found"),
            ));
        }
        Err(e) => return loi_no_store(e),
    };
    let mod_id = item.get("module").and_then(Value::as_str);
    if let Err(e) = kiem_tra_pham_vi(
        &danh_tinh,
        &["thiet_bi:doc", "thiet_bi:ghi"],
        mod_id,
        Some(&snap),
    ) {
        return loi_no_store(e);
    }
    let trang_thai = item.get("trang_thai").cloned().unwrap_or(Value::Null);
    json_no_store(json!({
        "thuc_the": Value::Object(item),
        "trang_thai": trang_thai,
    }))
}

async fn dat_rui_ro(state: &AppState, id_thuc_the: &str, req: Request) -> Response {
    let (nguoi_goi, phien) = match nguoi_goi_quan_tri(state, &req) {
        Ok(v) => v,
        Err(e) => return loi_no_store(e),
    };
    // Hạ mức rủi ro / xác nhận mục mới bỏ được cổng hỏi lại và hàng chờ duyệt (vốn đòi xác nhận lại) ⇒ cũng đòi xác nhận lại.
    if let Err(e) = kiem_step_up(state, &phien) {
        return loi_no_store(e);
    }
    let than = match doc_than_json_mac_dinh(state, req).await {
        Ok(t) => t,
        Err(e) => return loi_no_store(e),
    };
    let Some(rui_ro) = than.get("rui_ro").and_then(Value::as_str) else {
        return loi_no_store(LoiApi::new(
            400_u16,
            "Trường «rui_ro» không hợp lệ (hợp lệ: doc, ghi, nguy_hiem)",
            Some("invalid_request_error"),
            Some("invalid_request"),
        ));
    };
    if !rui_ro_hop_le(rui_ro, RUI_RO_HOP_LE) {
        return loi_no_store(LoiApi::new(
            400_u16,
            format!("Mức rủi ro không hợp lệ: «{rui_ro}» (hợp lệ: doc, ghi, nguy_hiem)"),
            Some("invalid_request_error"),
            Some("invalid_request"),
        ));
    }

    // Đã xác thực quản trị và xác nhận lại; không cần đọc trạng thái.
    let item = match tra_ban_ghi_thuc_the(
        state,
        &|item| !crate::cong_mcp::qua_mcp() || !thuc_the_han_che(item),
        id_thuc_the,
    )
    .await
    {
        Ok(v) => v.map(|(_, muc)| muc),
        Err(e) => return loi_no_store(e),
    };
    if let Some(e) = item.as_ref().and_then(|o| kiem_bam_da_xem(o, &than).err()) {
        return loi_no_store(e);
    }
    let tn = item.as_ref().and_then(|o| o.get("tinh_nang"));
    let rr_md = item
        .as_ref()
        .and_then(|o| o.get("rui_ro_mac_dinh"))
        .and_then(Value::as_str);

    if let Err(e) = luu_ghi_de_rui_ro(state, id_thuc_the, rui_ro, tn, rr_md) {
        return loi_no_store(e);
    }

    // Nhật ký mục hạn chế chỉ giữ thông tin vận hành, không ghi id thực thể.
    let han_che = item.as_ref().is_some_and(thuc_the_han_che);
    let id_log = if han_che { "thuc-the-han-che" } else { id_thuc_the };
    let mut them = BTreeMap::new();
    them.insert("thuc_the".to_string(), Value::String(id_log.to_string()));
    them.insert("rui_ro".to_string(), Value::String(rui_ro.to_string()));
    them.insert("nguoi_goi".to_string(), Value::String(nguoi_goi));
    state.xac_thuc_web.ghi_nhat_ky(
        state,
        "thiet_bi",
        "thong_tin",
        &format!("Đặt rủi ro «{rui_ro}» cho thực thể «{id_log}»"),
        them,
    );

    json_no_store(json!({
        "ok": true,
        "id": id_thuc_the,
        "rui_ro": rui_ro,
    }))
}

async fn xac_nhan(state: &AppState, id_thuc_the: &str, req: Request) -> Response {
    let (nguoi_goi, phien) = match nguoi_goi_quan_tri(state, &req) {
        Ok(v) => v,
        Err(e) => return loi_no_store(e),
    };
    // Hạ mức rủi ro / xác nhận mục mới bỏ được cổng hỏi lại và hàng chờ duyệt (vốn đòi xác nhận lại) ⇒ cũng đòi xác nhận lại.
    if let Err(e) = kiem_step_up(state, &phien) {
        return loi_no_store(e);
    }
    // Đã xác thực quản trị và xác nhận lại; không cần đọc trạng thái.
    let item = match tra_ban_ghi_thuc_the(
        state,
        &|item| !crate::cong_mcp::qua_mcp() || !thuc_the_han_che(item),
        id_thuc_the,
    )
    .await
    {
        Ok(Some((_, v))) => v,
        Ok(None) => {
            return loi_no_store(LoiApi::new(
                404_u16,
                format!("Không tìm thấy thực thể «{id_thuc_the}»"),
                Some("invalid_request_error"),
                Some("not_found"),
            ));
        }
        Err(e) => return loi_no_store(e),
    };

    let than = match doc_than_json_tuy_chon(state, req).await {
        Ok(v) => v.unwrap_or_default(),
        Err(e) => return loi_no_store(e),
    };

    if let Err(e) = kiem_bam_da_xem(&item, &than) {
        return loi_no_store(e);
    }

    let rui_ro = match than.get("rui_ro") {
        None | Some(Value::Null) => None,
        Some(Value::String(s)) if rui_ro_hop_le(s.as_str(), RUI_RO_HOP_LE) => Some(s.as_str()),
        Some(other) => {
            return loi_no_store(LoiApi::new(
                400_u16,
                format!("Mức rủi ro không hợp lệ: {other} (hợp lệ: doc, ghi, nguy_hiem)"),
                Some("invalid_request_error"),
                Some("invalid_request"),
            ));
        }
    };

    let tn = item
        .get("tinh_nang")
        .cloned()
        .unwrap_or_else(|| json!([]));
    let rr_md = item.get("rui_ro_mac_dinh").and_then(Value::as_str);

    if let Err(e) = luu_xac_nhan_thuc_the(state, id_thuc_the, &tn, rui_ro, rr_md) {
        return loi_no_store(e);
    }

    let mut them = BTreeMap::new();
    them.insert("thuc_the".to_string(), Value::String(id_thuc_the.to_string()));
    them.insert("nguoi_goi".to_string(), Value::String(nguoi_goi));
    state.xac_thuc_web.ghi_nhat_ky(
        state,
        "thiet_bi",
        "thong_tin",
        &format!("Quản trị xác nhận thực thể «{id_thuc_the}»"),
        them,
    );

    json_no_store(json!({"ok": true, "id": id_thuc_the}))
}

async fn tuyen_hanh_dong(state: &AppState, id_thuc_the: &str, req: Request) -> Response {
    let (danh_tinh, phien, _slot) = match xac_thuc_v1(state, &req) {
        Ok(v) => v,
        Err(e) => return loi_no_store(e),
    };
    let snap = kho::nap_snapshot_va_model(&state.cau_hinh.data_dir);
    if let Err(e) = kiem_tra_pham_vi(&danh_tinh, &["thiet_bi:ghi"], None, Some(&snap)) {
        return loi_no_store(e);
    }

    let than = match doc_than_json_mac_dinh(state, req).await {
        Ok(t) => t,
        Err(e) => return loi_no_store(e),
    };

    let hanh_dong = match than.get("hanh_dong") {
        None | Some(Value::Null) => "",
        Some(Value::String(s)) => s.trim(),
        Some(_) => {
            return loi_no_store(LoiApi::new(
                400_u16,
                "Thiếu hoặc sai trường «hanh_dong»",
                Some("invalid_request_error"),
                Some("invalid_request"),
            ));
        }
    };
    if hanh_dong.is_empty() {
        return loi_no_store(LoiApi::new(
            400_u16,
            "Thiếu trường «hanh_dong»",
            Some("invalid_request_error"),
            Some("invalid_request"),
        ));
    }

    let tham_so = match than.get("tham_so") {
        None | Some(Value::Null) => Map::new(),
        Some(Value::Object(m)) => m.clone(),
        Some(_) => {
            return loi_no_store(LoiApi::new(
                400_u16,
                "«tham_so» phải là đối tượng từ điển",
                Some("invalid_request_error"),
                Some("invalid_request"),
            ));
        }
    };

    let xac_nhan_co = match than.get("xac_nhan") {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(_) => {
            return loi_no_store(LoiApi::new(
                400_u16,
                "«xac_nhan» phải là true hoặc false",
                Some("invalid_request_error"),
                Some("invalid_request"),
            ));
        }
    };

    let ly_do = match than.get("ly_do") {
        None | Some(Value::Null) => String::new(),
        Some(Value::String(s)) => s.clone(),
        Some(other) => gia_tri_thanh_chuoi(other),
    };
    if ly_do_qua_dai(&ly_do) {
        return loi_no_store(LoiApi::new(
            400_u16,
            "Độ dài «ly_do» vượt quá giới hạn cho phép (tối đa 500 ký tự)",
            Some("invalid_request_error"),
            Some("invalid_request"),
        ));
    }

    let item = match lay_mot_thuc_the_cho(state, &danh_tinh, false, id_thuc_the).await {
        Ok(Some(v)) => v,
        Ok(None) => {
            return loi_no_store(LoiApi::new(
                404_u16,
                format!("Không tìm thấy thực thể «{id_thuc_the}»"),
                Some("invalid_request_error"),
                Some("not_found"),
            ));
        }
        Err(e) => return loi_no_store(e),
    };

    if !duoc_thay_thuc_the(&danh_tinh, &item) {
        return loi_no_store(LoiApi::new(404_u16, format!("Không tìm thấy thực thể «{id_thuc_the}»"), Some("invalid_request_error"), Some("not_found")));
    }
    let mod_id = item.get("module").and_then(Value::as_str);
    if let Err(e) = kiem_tra_pham_vi(&danh_tinh, &["thiet_bi:ghi"], mod_id, Some(&snap)) {
        return loi_no_store(e);
    }

    if hanh_dong_nguy_hiem(&item, hanh_dong)
        && danh_tinh.loai == LoaiNguoiGoi::QuanTri
        && let Err(e) = kiem_step_up(state, &phien)
    {
        return loi_no_store(e);
    }

    match thuc_hien_hanh_dong(
        state,
        &danh_tinh,
        &item,
        id_thuc_the,
        hanh_dong,
        &tham_so,
        xac_nhan_co,
        &ly_do,
    )
    .await
    {
        Ok((status, body)) => json_status_no_store(status, body),
        Err(e) => loi_no_store(e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rieng_tu_chuan_hoa_va_chi_quan_tri_thay() {
        let dung = |raw: Value| {
            dung_ban_ghi_thuc_the("m.x", "m", raw.as_object().expect("đối tượng"), &BTreeMap::new(), &BTreeMap::new(), Value::Null)
        };
        let thuong = dung(json!({"id": "m.x", "ten": "Thường"}));
        assert!(!thuc_the_han_che(&thuong), "không khai rieng_tu thì giữ hành vi cũ");
        for la in [json!("chi_trong_nha"), json!("la"), json!(""), Value::Null, json!(123), json!(true), json!({})] {
            let muc = dung(json!({"id": "m.x", "ten": "Hạn chế", "rieng_tu": la}));
            assert_eq!(muc.get("rieng_tu").and_then(Value::as_str), Some("chi_trong_nha"), "{la}");
            assert!(thuc_the_han_che(&muc));
        }
        let han_che = dung(json!({"id": "m.x", "rieng_tu": "la"}));
        let qt = DanhTinh { loai: LoaiNguoiGoi::QuanTri, id: "qt".into(), pham_vi: vec!["*".into()] };
        let khach = DanhTinh { loai: LoaiNguoiGoi::Khach, id: "kh_1".into(), pham_vi: vec!["*".into()] };
        assert!(duoc_thay_thuc_the(&qt, &han_che) && duoc_thay_thuc_the(&qt, &thuong));
        assert!(!duoc_thay_thuc_the(&khach, &han_che), "khoá khách đủ phạm vi vẫn không thấy mục hạn chế");
        assert!(duoc_thay_thuc_the(&khach, &thuong), "mục thường không bị ảnh hưởng");
        let qt_mcp = DanhTinh { loai: LoaiNguoiGoi::QuanTri, id: "mcp".into(), pham_vi: vec!["mcp".into()] };
        assert!(!duoc_thay_thuc_the(&qt_mcp, &han_che), "quản trị ngoài MCP vẫn thấy mục hạn chế; MCP bị chặn ở đường qua_mcp");
        assert!(duoc_thay_thuc_the(&qt_mcp, &thuong), "MCP vẫn thấy mục thường");
    }

    #[test]
    fn su_kien_chi_co_id_cua_muc_han_che_khong_toi_khach() {
        let bo = Arc::new(BoPhatSuKien::default());
        let khach = bo
            .dang_ky(LoaiNguoiGoi::Khach, "kh_1", vec!["thiet_bi:su_kien_doc".into()])
            .expect("đăng ký khách");
        let qt = bo
            .dang_ky(LoaiNguoiGoi::QuanTri, "qt", vec!["*".into()])
            .expect("đăng ký quản trị");
        // Dấu lấy từ danh mục đáng tin cậy; sự kiện phát ra không mang `rieng_tu`.
        bo.ghi_nhan_han_che("m.han", true);
        bo.phat(json!({"loai": "trang_thai", "id": "m.han", "gia_tri": {"dau": "DAU_HAN_CHE"}}), None);
        bo.phat(json!({"loai": "trang_thai", "id": "m.thuong", "gia_tri": {"bat": true}}), None);
        let sk_khach = khach.rut_su_kien();
        assert_eq!(sk_khach.len(), 1_usize, "{sk_khach:?}");
        assert_eq!(sk_khach[0]["id"], "m.thuong");
        assert!(!json!(sk_khach).to_string().contains("DAU_HAN_CHE"));
        assert_eq!(qt.rut_su_kien().len(), 2_usize, "quản trị vẫn nhận cả hai sự kiện");
    }

    /// Lời khai của module (cả mục lẫn từng hành động) chỉ dùng khi quản trị chưa đặt đè; đặt đè hay chưa xác nhận thì theo hiệu lực.
    #[test]
    fn viec_chi_doc_theo_muc_quan_tri_dat_de() {
        let muc = |md: &str, hl: Option<&str>| {
            let mut m = json!({"rui_ro_mac_dinh": md, "tinh_nang": [{"hanh_dong": "xem", "rui_ro": "doc"}, {"hanh_dong": "bat"}]});
            if let Some(h) = hl {
                m["rui_ro"] = json!(h);
            }
            m.as_object().cloned().unwrap_or_default()
        };
        assert!(viec_chi_doc(&muc("doc", None), "bat") && viec_chi_doc(&muc("ghi", None), "xem") && !viec_chi_doc(&muc("ghi", None), "bat"));
        assert!(viec_chi_doc(&muc("ghi", Some("ghi")), "xem"), "chưa đặt đè: theo khai từng hành động");
        assert!(!viec_chi_doc(&muc("doc", Some("ghi")), "bat"), "quản trị nâng lên ghi");
        assert!(!viec_chi_doc(&muc("ghi", Some("nguy_hiem")), "xem"), "chưa xác nhận / nâng lên nguy hiểm: lời khai «doc» không dùng");
        let mut ngoai = muc("ghi", Some("doc"));
        assert!(viec_chi_doc(&ngoai, "bat"));
        ngoai.insert("thuoc_tinh".into(), json!({"nguon_ngoai": true}));
        assert!(!viec_chi_doc(&ngoai, "bat") && !viec_chi_doc(&ngoai, "xem"), "gọi bên thứ ba luôn là việc có tác động, dù quản trị hạ mức");
    }

    #[test]
    fn dinh_nghia_ben_thu_ba_bam_day_du_con_muc_cua_nha_giu_bam_cu() {
        assert_eq!(bam_tinh_nang(&json!([{"hanh_dong": "bat"}]), Some("ghi")).len(), 16);
        assert_eq!(bam_tinh_nang(&json!([{"hanh_dong": "goi", "dau_van_tay": "x"}]), Some("ghi")).len(), 64);
    }

    #[test]
    fn nhat_ky_che_mat_khau_trong_chu_tu_do() {
        let ld = json!({"properties": {"noi_dung": {"type": "string"}}});
        let ts = json!({"noi_dung": "mật khẩu: Gia-Lap-123456"}).as_object().cloned().unwrap_or_default();
        let ra = lam_sach_tham_so(&ts, Some(&ld));
        assert!(!ra["noi_dung"].to_string().contains("Gia-Lap-123456"), "{ra:?}");
    }

    #[test]
    fn kiem_5_ham_thuan() {
        let ma = ["z", "Đ", "a", "z"].map(str::to_owned).to_vec();
        assert_eq!(ma_bo_loc(ma), vec!["a", "z", "Đ"]);
        assert!(ma_su_kien_hop_le("moi:ma-ui_1.0"));
        assert!(!ma_su_kien_hop_le(""));
        assert!(!ma_su_kien_hop_le(&"a".repeat(65_usize)));
        assert!(!ma_su_kien_hop_le("ma\n"));
        assert_eq!(dong_sse(r#"{"a":1}"#), "data: {\"a\":1}\n\n");
        assert!(rui_ro_hop_le("doc", RUI_RO_HOP_LE));
        assert!(!rui_ro_hop_le("la", RUI_RO_HOP_LE));
        assert!(!ly_do_qua_dai(&"a".repeat(500_usize)));
        assert!(ly_do_qua_dai(&"a".repeat(501_usize)));
    }

    #[test]
    fn kiem_lam_sach_va_luoc_do() {
        let tn = json!([{
            "hanh_dong": "bat",
            "tham_so": {
                "type": "object",
                "required": ["muc"],
                "additionalProperties": false,
                "properties": {
                    "muc": {"type": "integer", "minimum": 0, "maximum": 100},
                    "mat_khau": {"type": "string", "bi_mat": true}
                }
            }
        }]);
        let mut ok_ts = Map::new();
        ok_ts.insert("muc".to_string(), json!(50));
        ok_ts.insert("mat_khau".to_string(), json!("bi_mat_123"));
        assert!(kiem_tra_tham_so(&tn, "bat", &ok_ts).is_ok());

        let ld = lay_luoc_do_tham_so(&tn, "bat");
        let sach = lam_sach_tham_so(&ok_ts, ld);
        assert_eq!(sach.get("muc"), Some(&json!(50)));
        assert_eq!(sach.get("mat_khau"), Some(&json!("…che")));

        let mut sai_ts = Map::new();
        sai_ts.insert("muc".to_string(), json!(101));
        assert!(kiem_tra_tham_so(&tn, "bat", &sai_ts).is_err());

        let mut la_ts = Map::new();
        la_ts.insert("muc".to_string(), json!(10));
        la_ts.insert("la".to_string(), json!("xyz"));
        assert!(kiem_tra_tham_so(&tn, "bat", &la_ts).is_err());
        let sach_la = lam_sach_tham_so(&la_ts, ld);
        assert_eq!(sach_la.get("la"), Some(&json!("…che(độ dài 3)")));
    }

    #[test]
    fn rieng_tu_chuan_hoa_va_quyen() {
        let dung = |raw: Value| {
            dung_ban_ghi_thuc_the("m.x", "m", raw.as_object().expect("đối tượng"), &BTreeMap::new(), &BTreeMap::new(), json!({"dau": "trang-thai"}))
        };
        assert!(!thuc_the_han_che(&dung(json!({"id": "m.x"}))), "không khai thì giữ hành vi cũ");
        for gia in [json!("chi_trong_nha"), json!("la"), json!(""), Value::Null, json!(1), json!(true), json!({})] {
            let muc = dung(json!({"id": "m.x", "rieng_tu": gia}));
            assert_eq!(muc["rieng_tu"], "chi_trong_nha", "{gia}");
            assert_eq!(muc["trang_thai"]["dau"], "trang-thai", "ghép trạng thái không mất dấu");
        }
        let han = dung(json!({"id": "m.x", "rieng_tu": "chi_trong_nha"}));
        let thuong = dung(json!({"id": "m.x"}));
        let qt = DanhTinh { loai: LoaiNguoiGoi::QuanTri, id: "qt".into(), pham_vi: vec![] };
        let khach = DanhTinh { loai: LoaiNguoiGoi::Khach, id: "kh_1".into(), pham_vi: vec!["*".into()] };
        assert!(duoc_thay_thuc_the(&qt, &han));
        assert!(!duoc_thay_thuc_the(&khach, &han), "phạm vi bao quanh không mở mục hạn chế");
        assert!(duoc_thay_thuc_the(&khach, &thuong));
    }

    #[test]
    fn su_kien_han_che_chi_quan_tri_nhan() {
        let bo = Arc::new(BoPhatSuKien::default());
        let g_qt = bo.dang_ky(LoaiNguoiGoi::QuanTri, "qt", vec!["*".into()]).expect("qt");
        let g_khach = bo.dang_ky(LoaiNguoiGoi::Khach, "k1", vec!["*".into()]).expect("khach");
        bo.phat(json!({"loai": "trang_thai", "id": "m.x", "rieng_tu": "chi_trong_nha", "gia_tri": "dau-rieng"}), None);
        bo.phat(json!({"loai": "trang_thai", "id": "m.y"}), None);
        assert_eq!(g_qt.rut_su_kien().len(), 2);
        let sk = g_khach.rut_su_kien();
        assert_eq!(sk.len(), 1);
        assert_eq!(sk[0]["id"], "m.y");
    }

    #[test]
    fn kiem_bo_phat_loc_phe_duyet() {
        let bo = Arc::new(BoPhatSuKien::default());
        let g_qt = bo
            .dang_ky(LoaiNguoiGoi::QuanTri, "qt", vec!["*".to_string()])
            .expect("qt");
        let g_khach = bo
            .dang_ky(
                LoaiNguoiGoi::Khach,
                "k1",
                vec!["thiet_bi:su_kien_doc".to_string()],
            )
            .expect("khach");
        bo.phat(json!({"loai": "phe_duyet_moi", "id": "pd_1"}), None);
        bo.phat(json!({"loai": "trang_thai", "id": "den.1"}), None);
        assert_eq!(g_qt.rut_su_kien().len(), 2_usize);
        let sk_k = g_khach.rut_su_kien();
        assert_eq!(sk_k.len(), 1_usize);
        assert_eq!(sk_k[0].get("loai").and_then(Value::as_str), Some("trang_thai"));
    }
}
