//! Tuyến `/api/thiet-bi/*`: thực thể thiết bị, xác nhận/ghi đè rủi ro, thực hiện hành động và sự kiện SSE.
//!
//! Tuyến `GET /api/thiet-bi/su-kien` là luồng SSE thật (`text/event-stream; charset=utf-8`):
//! giữ người nghe suốt vòng đời luồng, phát sự kiện mới và nhịp `: giu_ket_noi` giữ kết nối,
//! áp đầy đủ trần người nghe (`BoPhatSuKien` -> `429 too_many_listeners` + `Retry-After: 30`),
//! lọc sự kiện `phe_duyet*` chỉ cho `QuanTri`, và đóng dấu trường `nguon` do lõi quản lý.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::fs;
use std::future::Future;
use std::io::ErrorKind;
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::{Arc, Mutex, MutexGuard};
use std::task::{Context, Poll};
use std::time::{Duration, Instant};

use axum::Router;
use axum::body::{Body, Bytes, HttpBody};
use hyper::body::Frame;
use axum::extract::{Request, State};
use axum::http::{HeaderMap, HeaderName, HeaderValue, Method, StatusCode, header};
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
/// Nhịp giữ kết nối SSE; tới mỗi nhịp phải kiểm lại quyền của người nghe.
const NHIP_GIU_KET_NOI: Duration = Duration::from_secs(15_u64);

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
    /// Mã vật lý mà nguồn biết chủ nhà không cho lộ diện, kể cả mục nguồn không kê ra.
    fn khong_lo_dien(&self) -> BoxFuture<'_, BTreeSet<String>> {
        Box::pin(async { BTreeSet::new() })
    }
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

    pub(crate) fn phat(&self, sk: Value, snap: Option<&kho::ThongTinSnapshot>) {
        let mut st = khoa(&self.noi_bo);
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
    quet_lan_cuoi: Option<Instant>,
}

/// Trạng thái tuyến thiết bị lưu trong `TrangThaiQuanTri`.
#[derive(Default)]
pub struct TrangThaiThietBi {
    nguon: Mutex<Vec<Arc<dyn NguonThucThe>>>,
    bo_phat: Arc<BoPhatSuKien>,
    tan_suat: Mutex<BoGioiHanTanSuat>,
    khoa_ghi: Mutex<()>,
}

/// Giây chờ tới khi mốc cũ nhất ra khỏi cửa sổ phút, làm tròn lên để thử lại đúng lúc báo không còn bị giữ.
fn giay_cho_phut(da_qua: f64) -> u64 {
    (60.0 - da_qua).ceil().max(1.0) as u64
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
        // Quét định kỳ cả hai bản đồ dưới cùng khoá để mục hết cửa sổ không tích luỹ theo số khoá từng dùng.
        let den_luc_quet = st
            .quet_lan_cuoi
            .is_none_or(|lan_cuoi| now.duration_since(lan_cuoi) >= Duration::from_secs(60_u64));
        if den_luc_quet {
            st.burst.retain(|_, ds| {
                ds.retain(|t| now.duration_since(*t) < Duration::from_secs(5_u64));
                !ds.is_empty()
            });
            st.phut.retain(|_, ds| {
                ds.retain(|t| now.duration_since(*t) < Duration::from_secs(60_u64));
                !ds.is_empty()
            });
            st.quet_lan_cuoi = Some(now);
        }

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
            let cho = giay_cho_phut(da_qua);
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

#[cfg(test)]
mod kiem_tan_suat {
    use super::*;

    #[test]
    fn quet_dinh_ky_don_muc_het_han_duoi_nguong_va_giu_muc_con_han() {
        let tb = TrangThaiThietBi::moi();
        let now = Instant::now();
        let Some(cu) = now.checked_sub(Duration::from_secs(61_u64)) else {
            return;
        };
        {
            let mut st = khoa(&tb.tan_suat);
            st.burst.insert("khoa-cu".to_string(), vec![cu]);
            st.phut
                .insert(("khoa-cu".to_string(), "nha.den".to_string()), vec![cu]);
            st.burst.insert("khoa-con-han".to_string(), vec![now; 64]);
            st.quet_lan_cuoi = Some(cu);
        }
        // Mục còn hạn vẫn bị giới hạn tần suất như cũ.
        assert!(tb.kiem_tra_tan_suat("khoa-con-han", "nha.den").is_err());
        let st = khoa(&tb.tan_suat);
        assert!(!st.burst.contains_key("khoa-cu"));
        assert!(!st
            .phut
            .contains_key(&("khoa-cu".to_string(), "nha.den".to_string())));
        assert!(st.burst.contains_key("khoa-con-han"));
    }

    #[test]
    fn retry_after_phut_lam_tron_len() {
        // Mốc cũ nhất mới 31,4 giây: còn 28,6 giây, báo 28 thì thử lại vẫn bị giữ.
        assert_eq!(giay_cho_phut(31.4), 29);
        assert_eq!(giay_cho_phut(59.0), 1);
        assert_eq!(giay_cho_phut(60.0), 1);
    }
}

#[cfg(test)]
mod kiem_sse {
    use super::*;

    #[test]
    fn thu_hep_pham_vi_loc_lai_su_kien_dang_cho() {
        let tam = std::env::temp_dir().join(format!("w2a-sse-pham-vi-{}", std::process::id()));
        let _ = fs::remove_dir_all(&tam);
        fs::create_dir_all(&tam).unwrap();
        let snap = kho::nap_snapshot_va_model(&tam);
        let tb = TrangThaiThietBi::moi();
        let giu = tb
            .dang_ky_listener(
                LoaiNguoiGoi::Khach,
                "kk_loc",
                vec!["thiet_bi:su_kien_doc".to_string()],
            )
            .unwrap();
        let sk = json!({"loai": "trang_thai", "module": "nha-gia", "id": "nha.den"});
        tb.phat_su_kien(sk.clone(), Some(&snap));
        giu.cap_nhat_pham_vi(vec!["thiet_bi:su_kien_doc".to_string()], &snap);
        assert_eq!(giu.rut_su_kien(), vec![sk.clone()]);

        tb.phat_su_kien(sk, Some(&snap));
        giu.cap_nhat_pham_vi(vec!["thiet_bi:doc".to_string()], &snap);
        assert!(giu.rut_su_kien().is_empty());
        let _ = fs::remove_dir_all(&tam);
    }

    /// Khoá không còn trong sổ (đã thu hồi) thì tới nhịp kiểm lại quyền luồng tự đóng;
    /// đặt hạn kiểm ngay hiện tại nên không chờ 15 giây thật, không cần `test-util`.
    #[tokio::test]
    async fn khoa_bi_thu_hoi_thi_luong_sse_tu_dong() {
        let tam = std::env::temp_dir().join(format!("w2a-sse-thu-hoi-{}", std::process::id()));
        let _ = fs::remove_dir_all(&tam);
        fs::create_dir_all(&tam).unwrap();
        fs::write(tam.join("khoa_khach.json"), "{\"khoa\":[]}").unwrap();
        let cau_hinh = crate::cau_hinh::CauHinh::tu_tra_cuu(|ten| {
            if ten == "WEB2API_DATA" {
                Some(tam.to_string_lossy().into_owned())
            } else {
                None
            }
        });
        let state = AppState::moi(cau_hinh).unwrap();
        let tb = TrangThaiThietBi::moi();
        let giu = tb
            .dang_ky_listener(
                LoaiNguoiGoi::Khach,
                "kk_sse",
                vec!["thiet_bi:su_kien_doc".to_string()],
            )
            .unwrap();
        let mut tieu_de = HeaderMap::new();
        tieu_de.insert(
            header::AUTHORIZATION,
            HeaderValue::from_static("Bearer khoa-da-thu-hoi"),
        );
        let mut luong = LuongSse {
            giu,
            state,
            tieu_de,
            mo_rong: Default::default(),
            da_gui_nhip_dau: true,
            han_kiem_lai: tokio::time::Instant::now(),
            cho: Box::pin(tokio::time::sleep(Duration::from_millis(500))),
        };
        let khung = std::future::poll_fn(|cx| Pin::new(&mut luong).poll_frame(cx)).await;
        assert!(khung.is_none(), "khoá bị thu hồi thì luồng phải tự đóng");
        drop(luong);
        let _ = fs::remove_dir_all(&tam);
    }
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
            ("lo-dien", Method::PUT) => dat_lo_dien(&state, &id, req).await,
            ("xac-nhan", Method::POST) => xac_nhan(&state, &id, req).await,
            ("hanh-dong", Method::POST) => tuyen_hanh_dong(&state, &id, req).await,
            ("rui-ro" | "lo-dien" | "xac-nhan" | "hanh-dong", _) => loi_no_store(loi_405()),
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

/// Mục không ai khai lộ diện thì theo loại, như mặc định của Home Assistant: đồ dùng hằng ngày và số đo về chính căn nhà thì lộ, nút chỉnh
/// và số đo kỹ thuật của máy thì không. Hai bảng dưới là từ vựng đóng của chuẩn đó, không phải tên thiết bị. Thêm `occupancy` vì cảm
/// biến Zigbee báo có người bằng lớp này. Loại ngoài chuẩn (công cụ, camera, mục riêng của module) thì lộ.
fn lo_dien_mac_dinh(loai: &str, lop: &str) -> bool {
    match loai {
        "binary_sensor" => matches!(lop, "door" | "garage_door" | "lock" | "motion" | "opening" | "presence" | "window" | "occupancy"),
        "sensor" => matches!(
            lop,
            "aqi" | "carbon_monoxide" | "carbon_dioxide" | "humidity" | "pm10" | "pm25" | "temperature" | "volatile_organic_compounds"
        ),
        "button" | "event" | "number" | "select" | "text" | "update" => false,
        _ => true,
    }
}

/// Trợ lý có tính mục này là đồ trong nhà không: quản trị đặt, rồi tới nguồn khai, rồi tới mặc định theo loại. Đây là chuyện gọn hay
/// rối, KHÔNG phải quyền: mục không lộ diện vẫn điều khiển được khi gọi đủ tên.
pub(crate) fn lo_dien(m: &Map<String, Value>) -> bool {
    m.get("lo_dien") != Some(&Value::Bool(false))
}

/// Mục module khai `"dung_ngay": true`: đồ thường ngày (đèn, quạt, loa, điều hòa) hay công cụ chỉ tra cứu, tính toán. Quản trị không
/// phải xác nhận từng mục. Lời khai không có giá trị với mục mức nguy hiểm, mục của bên thứ ba, và mục «doc» có việc không phải đọc.
fn dung_ngay(entity: &Map<String, Value>, rr_mac_dinh: &str) -> bool {
    let cac_viec = || entity.get("tinh_nang").and_then(Value::as_array).into_iter().flatten();
    entity.get("dung_ngay") == Some(&Value::Bool(true))
        && rr_mac_dinh != "nguy_hiem"
        && entity.get("thuoc_tinh").is_none_or(|t| t["nguon_ngoai"] != true)
        && !cac_viec().any(|t| t.get("dau_van_tay").is_some())
        && (rr_mac_dinh != "doc" || cac_viec().all(|t| t.get("rui_ro").is_none_or(|r| r == "doc")))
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
        if dung_ngay(entity, &rr_mac_dinh) {
            // Mức quản trị đã NÂNG thì giữ; mức đã hạ là cho định nghĩa cũ nên không dùng.
            let hieu_luc = ghi_de.get(id_thuc_the).filter(|r| bac_rui_ro(r) > bac_rui_ro(&rr_mac_dinh)).unwrap_or(&rr_mac_dinh).clone();
            return (rr_mac_dinh, hieu_luc, false);
        }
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

/// Mức rủi ro quản trị đặt, dấu băm đã xác nhận, và mục quản trị cho lộ diện hay ẩn.
type SoThietBi = (BTreeMap<String, String>, BTreeMap<String, String>, BTreeMap<String, bool>);

fn doc_ghi_de_va_xac_nhan(state: &AppState) -> Result<SoThietBi, LoiApi> {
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
    let lo = doc.get("lo_dien").and_then(Value::as_object).into_iter().flatten();
    Ok((ghi_de, da_xn, lo.filter_map(|(k, v)| Some((k.clone(), v.as_bool()?))).collect()))
}

/// `None`: bỏ lựa chọn của quản trị, theo lại nguồn.
fn luu_lo_dien(state: &AppState, id_thuc_the: &str, lo: Option<bool>) -> Result<(), LoiApi> {
    let _guard = khoa(&state.quan_tri.thiet_bi.khoa_ghi);
    let mut du_lieu = doc_kho_thiet_bi_raw(state)?;
    let so = du_lieu.entry("lo_dien").or_insert_with(|| json!({}));
    if !so.is_object() {
        *so = json!({});
    }
    if let Some(so) = so.as_object_mut() {
        match lo {
            Some(b) => so.insert(id_thuc_the.to_string(), Value::Bool(b)),
            None => so.remove(id_thuc_the),
        };
    }
    luu_kho_thiet_bi_raw(state, &du_lieu)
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

/// Quản trị tự XEM trên web một mục chỉ đọc mà lõi vừa đổi định nghĩa: chưa xác nhận lại cũng xem được, không thì mỗi bản mới một lần
/// lời nhắc hẹn im lặng. Chỉ cho người ngồi ở web: trợ lý gọi bằng «quan_tri», nó vẫn phải chờ xác nhận. Định nghĩa từ bên ngoài thì không.
fn tu_xem_muc_moi(ai: &DanhTinh, item: &Map<String, Value>, hanh_dong: &str) -> bool {
    let khai = Map::from_iter(item.iter().filter(|(k, _)| *k != "rui_ro").map(|(k, v)| (k.clone(), v.clone())));
    ai.loai == LoaiNguoiGoi::QuanTri
        && ai.id.starts_with("nguoi_dung:")
        && item.get("da_nang_rui_ro") != Some(&Value::Bool(true))
        && item.get("cho_xac_nhan") == Some(&Value::Bool(true))
        && item.get("rui_ro_mac_dinh").and_then(Value::as_str) == Some("doc")
        && viec_chi_doc(&khai, hanh_dong)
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

fn dung_ban_ghi_thuc_the(
    id_thuc_the: &str,
    mod_id: &str,
    raw: &Map<String, Value>,
    (ghi_de, da_xn, lo): &SoThietBi,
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

    let lop = thuoc_tinh.get("device_class").and_then(Value::as_str).unwrap_or("");
    let lo_dien = lo.get(id_thuc_the).copied().or_else(|| raw.get("lo_dien")?.as_bool()).unwrap_or_else(|| lo_dien_mac_dinh(loai, lop));

    let mut muc = Map::new();
    muc.insert("lo_dien".to_string(), Value::Bool(lo_dien));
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
    // Quản trị đã nâng mức thì việc đọc cũng theo mức đã nâng, kể cả khi định nghĩa vừa đổi nên còn chờ xác nhận.
    if ghi_de.get(id_thuc_the).is_some_and(|r| {
        bac_rui_ro(r) > bac_rui_ro(muc["rui_ro_mac_dinh"].as_str().unwrap_or(""))
    }) {
        muc.insert("da_nang_rui_ro".to_string(), Value::Bool(true));
    }
    // Định nghĩa do bên thứ ba viết có thể đổi giữa lúc quản trị đọc và lúc bấm duyệt ⇒ nêu băm để lượt duyệt gửi lại đúng bản đã đọc.
    if muc["thuoc_tinh"]["nguon_ngoai"] == true {
        let bam = bam_tinh_nang(&muc["tinh_nang"], muc["rui_ro_mac_dinh"].as_str());
        muc.insert("bam_dinh_nghia".to_string(), Value::String(bam));
    }
    if let Some(ma) = raw.get("ma_vat_ly").and_then(Value::as_str).filter(|m| !m.is_empty()) {
        muc.insert("ma_vat_ly".to_string(), Value::String(ma.to_string()));
    }
    muc.insert("module".to_string(), Value::String(mod_id.to_string()));
    muc.insert("trang_thai".to_string(), trang_thai);
    muc
}

/// Gộp mục trùng vật lý: chỉ một mục còn lộ diện, mục thừa tắt và trỏ tới mục giữ. Mục quản trị đặt tay không đổi,
/// nhưng một bản đặt tay lộ diện thì bản trùng kia không tự lộ diện theo mặc định.
fn gop_vat_ly(ds: &mut [Map<String, Value>], khong_lo: &BTreeSet<String>, dat_tay: &BTreeMap<String, bool>) {
    let chu = |m: &Map<String, Value>, k: &str| m.get(k).and_then(Value::as_str).unwrap_or("").to_string();
    for m in ds.iter_mut() {
        if dat_tay.contains_key(&chu(m, "id")) {
            continue;
        }
        if khong_lo.contains(&chu(m, "ma_vat_ly")) && !chu(m, "ma_vat_ly").is_empty() {
            m.insert("lo_dien".into(), Value::Bool(false));
        }
    }
    let mut nhom: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    for (i, m) in ds.iter().enumerate() {
        let ma = chu(m, "ma_vat_ly");
        if !ma.is_empty() && m.get("lo_dien") == Some(&Value::Bool(true)) {
            nhom.entry(ma).or_default().push(i);
        }
    }
    for (ma, cac) in nhom {
        if cac.len() < 2 {
            continue;
        }
        let dat: Vec<usize> = cac.iter().copied().filter(|&i| dat_tay.contains_key(&chu(&ds[i], "id"))).collect();
        let xep = |&i: &usize| {
            let m = &ds[i];
            // Đang kết nối thắng bản không đọc được trạng thái, bản mất kết nối đứng cuối.
            let mat = match m.get("trang_thai").and_then(|t| t.get("mat_ket_noi")) {
                Some(&Value::Bool(false)) => 0_u8,
                Some(&Value::Bool(true)) => 2_u8,
                _ => 1_u8,
            };
            let cho = m.get("cho_xac_nhan") == Some(&Value::Bool(true));
            let goc = ma.starts_with(&format!("{}:", chu(m, "module")));
            // Rủi ro chặt hơn, còn sống, không chờ xác nhận, nguồn gốc của mã, rồi id nhỏ hơn.
            (std::cmp::Reverse(bac_rui_ro(&chu(m, "rui_ro"))), mat, cho, !goc, chu(m, "id"))
        };
        let giu = if dat.is_empty() {
            *cac.iter().min_by_key(|i| xep(i)).expect("nhóm không rỗng")
        } else {
            *dat.iter().min_by_key(|&&i| chu(&ds[i], "id")).expect("có mục đặt tay")
        };
        let id_giu = chu(&ds[giu], "id");
        // Mục giữ không có khu mà mục kia có thì lấy khu và tên của mục kia; tên cũ giữ để tìm `q=` vẫn ra.
        if chu(&ds[giu], "khu").is_empty()
            && let Some(&kia) = cac.iter().find(|&&i| i != giu && !chu(&ds[i], "khu").is_empty())
        {
            let (khu, ten, ten_cu) = (ds[kia].get("khu").cloned().unwrap_or(Value::Null), chu(&ds[kia], "ten"), chu(&ds[giu], "ten"));
            ds[giu].insert("khu".into(), khu);
            if !ten_cu.is_empty() && ten_cu != ten {
                ds[giu].insert("ten_khac".into(), json!([ten_cu]));
            }
            ds[giu].insert("ten".into(), Value::String(ten));
        }
        for i in cac {
            if i != giu && !dat_tay.contains_key(&chu(&ds[i], "id")) {
                ds[i].insert("lo_dien".into(), Value::Bool(false));
                ds[i].insert("trung_voi".into(), Value::String(id_giu.clone()));
            }
        }
    }
}

/// Gộp danh sách thực thể từ mọi `NguonThucThe` đã đăng ký kèm lọc và rủi ro hiệu lực.
pub(crate) async fn lay_danh_sach_thuc_the(
    state: &AppState,
    loc_q: Option<&str>,
    loc_loai: Option<&str>,
    loc_khu: Option<&str>,
    loc_module: Option<&str>,
    loc_rui_ro: Option<&str>,
) -> Result<(Vec<Map<String, Value>>, Vec<Value>), LoiApi> {
    let so = doc_ghi_de_va_xac_nhan(state)?;
    let ds_nguon = state.quan_tri.thiet_bi.danh_sach_nguon();
    let mut ket_qua = Vec::new();
    let mut khong_lo = BTreeSet::new();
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
            Ok(Ok(ds)) => Some(ds),
            Ok(Err(e)) => {
                loi_module.push(json!({"module": mod_id, "loi": e}));
                None
            }
            Err(_) => {
                loi_module.push(json!({"module": mod_id, "loi": "quá hạn gọi thuc_the"}));
                None
            }
        };

        // Nguồn đang lỗi vẫn phải góp mã cần ẩn nó còn nhớ, không thì bản trùng bên nguồn kia hiện lại.
        if let Ok(ma) = tokio::time::timeout(Duration::from_secs(5_u64), nguon.khong_lo_dien()).await {
            khong_lo.extend(ma);
        }
        let Some(raw_entities) = raw_entities else {
            continue;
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
                tracing::warn!(module = %mod_id, thuc_the = %e_id, "Thực thể sai tiền tố, bỏ qua");
                continue;
            }
            if !id_da_co.insert(e_id.to_string()) {
                tracing::warn!(module = %mod_id, thuc_the = %e_id, "Thực thể trùng id, bỏ qua");
                continue;
            }
            ids.push(e_id.to_string());
            hop_le.push(dung_ban_ghi_thuc_the(
                e_id,
                &mod_id,
                obj,
                &so,
                Value::Null,
            ));
        }

        if !ids.is_empty() {
            match tokio::time::timeout(Duration::from_secs(5_u64), nguon.trang_thai(ids)).await {
                Ok(Ok(tt_map)) => {
                    for muc in &mut hop_le {
                        if let Some(id_s) = muc.get("id").and_then(Value::as_str)
                            && let Some(tt) = tt_map.get(id_s)
                        {
                            muc.insert("trang_thai".to_string(), tt.clone());
                        }
                    }
                }
                Ok(Err(_)) => {
                    // Giữ danh sách thiết bị với `trang_thai: null`, chỉ báo lỗi cố định, không trả nguyên lỗi nguồn.
                    loi_module.push(json!({"module": mod_id, "loi": "không đọc được trạng thái thiết bị"}));
                }
                Err(_) => {
                    loi_module.push(json!({"module": mod_id, "loi": "quá hạn đọc trạng thái thiết bị"}));
                }
            }
        }

        ket_qua.extend(hop_le);
    }

    gop_vat_ly(&mut ket_qua, &khong_lo, &so.2);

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
                let ten_khac = item.get("ten_khac").and_then(Value::as_array).is_some_and(|ds| {
                    ds.iter().filter_map(Value::as_str).any(|t| bo_dau(t).contains(qc))
                });
                if !bo_dau(ten).contains(qc) && !bo_dau(id).contains(qc) && !ten_khac {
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

fn tim_nguon_theo_id(state: &AppState, id_thuc_the: &str) -> Option<Arc<dyn NguonThucThe>> {
    let (tien_to, _) = id_thuc_the.split_once('.')?;
    state
        .quan_tri
        .thiet_bi
        .danh_sach_nguon()
        .into_iter()
        .find(|n| n.tien_to() == tien_to)
}

/// Mã lỗi khi nguồn của một thực thể không trả lời: lỗi là 502, quá hạn là 504.
fn ma_loi_nguon(qua_han: bool) -> u16 {
    if qua_han { 504_u16 } else { 502_u16 }
}

/// Lấy thông tin và trạng thái của một thực thể theo `id`: `None` là không có thật.
/// Nguồn lỗi trả 502, quá hạn trả 504; 503 chỉ khi chưa có nguồn nào sẵn sàng cho mã này.
/// Kết quả lấy từ danh sách đã gộp trùng để `lo_dien` khớp đường danh sách.
pub(crate) async fn lay_mot_thuc_the(
    state: &AppState,
    id_thuc_the: &str,
) -> Result<Option<Map<String, Value>>, LoiApi> {
    let Some(nguon) = tim_nguon_theo_id(state, id_thuc_the) else {
        return Err(LoiApi::new(
            503_u16,
            format!("Module cho thực thể «{id_thuc_the}» chưa sẵn sàng."),
            Some("api_error"),
            Some("module_unavailable"),
        ));
    };
    let raw_entities = match tokio::time::timeout(
        Duration::from_secs(5_u64),
        nguon.thuc_the(),
    )
    .await
    {
        Ok(Ok(ds)) => ds,
        // Module không trả lời khác hẳn thiết bị không có: nói nhầm thì yêu cầu duyệt bị bỏ, người hỏi tưởng thiết bị đã bị gỡ.
        // Câu báo chung, không lộ lỗi gốc của nguồn.
        Ok(Err(_)) => {
            return Err(LoiApi::new(
                ma_loi_nguon(false),
                format!("Module «{}» lỗi, chưa đọc được thiết bị. Thử lại sau ít phút.", nguon.id()),
                Some("server_error"),
                Some("upstream_error"),
            ));
        }
        Err(_) => {
            return Err(LoiApi::new(
                ma_loi_nguon(true),
                format!("Module «{}» quá hạn, chưa đọc được thiết bị. Thử lại sau ít phút.", nguon.id()),
                Some("server_error"),
                Some("upstream_timeout"),
            ));
        }
    };

    let Some(raw) = raw_entities
        .iter()
        .filter_map(Value::as_object)
        .find(|o| o.get("id").and_then(Value::as_str) == Some(id_thuc_the))
    else {
        return Ok(None);
    };

    let (ds, _loi_module) = lay_danh_sach_thuc_the(state, None, None, None, None, None).await?;
    if let Some(muc) = ds.into_iter().find(|m| m.get("id").and_then(Value::as_str) == Some(id_thuc_the)) {
        return Ok(Some(muc));
    }

    // Danh sách bỏ mục này (trùng id hay sai tiền tố) thì dựng thẳng như trước.
    let so = doc_ghi_de_va_xac_nhan(state)?;
    let trang_thai = match tokio::time::timeout(
        Duration::from_secs(5_u64),
        nguon.trang_thai(vec![id_thuc_the.to_string()]),
    )
    .await
    {
        Ok(Ok(mut tt_map)) => tt_map.remove(id_thuc_the).unwrap_or(Value::Null),
        _ => Value::Null,
    };

    Ok(Some(dung_ban_ghi_thuc_the(
        id_thuc_the,
        nguon.id(),
        raw,
        &so,
        trang_thai,
    )))
}

/// Chỉ trạng thái hiện tại của một thực thể, không đọc lại cả danh sách. `None`: không có nguồn, nguồn lỗi hay quá 3 giây.
pub(crate) async fn doc_trang_thai(state: &AppState, id_thuc_the: &str) -> Option<Value> {
    let nguon = tim_nguon_theo_id(state, id_thuc_the)?;
    let mut tt = tokio::time::timeout(Duration::from_secs(3), nguon.trang_thai(vec![id_thuc_the.to_string()])).await.ok()?.ok()?;
    tt.remove(id_thuc_the)
}

/// Gọi trực tiếp `NguonThucThe::thuc_hien_cho` cho thực thể (dùng lại bởi `phe_duyet.rs`).
pub(crate) async fn goi_module_thuc_hien(
    state: &AppState,
    nguoi_goi: &str,
    id_thuc_the: &str,
    hanh_dong: &str,
    tham_so: &Map<String, Value>,
) -> Result<Value, LoiApi> {
    let Some(nguon) = tim_nguon_theo_id(state, id_thuc_the) else {
        return Err(LoiApi::new(
            502_u16,
            format!("Module cho thực thể «{id_thuc_the}» hiện không sẵn sàng."),
            Some("server_error"),
            Some("upstream_error"),
        ));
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
    let nguy_hiem = hanh_dong_nguy_hiem(item, hanh_dong) && !tu_xem_muc_moi(danh_tinh, item, hanh_dong);

    if nguy_hiem {
        if la_quan_tri {
            if !xac_nhan {
                let mut them = BTreeMap::new();
                them.insert("thuc_the".to_string(), Value::String(id_thuc_the.to_string()));
                them.insert("hanh_dong".to_string(), Value::String(hanh_dong.to_string()));
                them.insert("nguoi_goi".to_string(), Value::String(nguoi_goi.clone()));
                them.insert("nguon".to_string(), Value::String(nguon_dau.to_string()));
                state.xac_thuc_web.ghi_nhat_ky(
                    state,
                    "thiet_bi",
                    "canh_bao",
                    &format!(
                        "Từ chối 409: hành động nguy hiểm «{hanh_dong}» trên «{id_thuc_the}» cần quản trị xác nhận"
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
        them.insert("thuc_the".to_string(), Value::String(id_thuc_the.to_string()));
        them.insert("hanh_dong".to_string(), Value::String(hanh_dong.to_string()));
        them.insert("nguoi_goi".to_string(), Value::String(nguoi_goi.clone()));
        them.insert("nguon".to_string(), Value::String(nguon_dau.to_string()));
        state.xac_thuc_web.ghi_nhat_ky(
            state,
            "thiet_bi",
            "canh_bao",
            &format!("«{nguoi_goi}» ra lệnh nguy hiểm «{hanh_dong}» trên «{id_thuc_the}»"),
            them,
        );
    }

    let kq = match goi_module_thuc_hien(state, nguoi_goi, id_thuc_the, hanh_dong, tham_so).await {
        Ok(v) => v,
        Err(e) => {
            let mut them = BTreeMap::new();
            them.insert("thuc_the".to_string(), Value::String(id_thuc_the.to_string()));
            them.insert("hanh_dong".to_string(), Value::String(hanh_dong.to_string()));
            them.insert("nguoi_goi".to_string(), Value::String(nguoi_goi.clone()));
            them.insert("nguon".to_string(), Value::String(nguon_dau.to_string()));
            them.insert("loi".to_string(), Value::String(e.thong_diep.clone()));
            state.xac_thuc_web.ghi_nhat_ky(
                state,
                "thiet_bi",
                "loi",
                &format!("Module lỗi khi thực hiện «{hanh_dong}» trên «{id_thuc_the}»"),
                them,
            );
            return Err(e);
        }
    };

    let luoc_do = lay_luoc_do_tham_so(&tinh_nang, hanh_dong);
    let ts_sach = lam_sach_tham_so(tham_so, luoc_do);
    let mut them = BTreeMap::new();
    them.insert("thuc_the".to_string(), Value::String(id_thuc_the.to_string()));
    them.insert("hanh_dong".to_string(), Value::String(hanh_dong.to_string()));
    them.insert("nguoi_goi".to_string(), Value::String(nguoi_goi.clone()));
    them.insert("nguon".to_string(), Value::String(nguon_dau.to_string()));
    them.insert("tham_so".to_string(), Value::Object(ts_sach));
    state.xac_thuc_web.ghi_nhat_ky(
        state,
        "thiet_bi",
        "thong_tin",
        &format!("Thực hiện thành công hành động «{hanh_dong}» trên «{id_thuc_the}»"),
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

    let (mut ds, mut loi_module) = match lay_danh_sach_thuc_the(
        &state,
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

    if danh_tinh.loai == LoaiNguoiGoi::Khach {
        let duoc_xem = |mod_id: Option<&str>| {
            danh_tinh.pham_vi.iter().any(|pv| {
                khop_pham_vi(pv, "thiet_bi:doc", mod_id, Some(&snap))
                    || khop_pham_vi(pv, "thiet_bi:ghi", mod_id, Some(&snap))
            })
        };
        ds.retain(|e| duoc_xem(e.get("module").and_then(Value::as_str)));
        loi_module.retain(|e| duoc_xem(e.get("module").and_then(Value::as_str)));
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

impl GiuListener {
    /// Cập nhật phạm vi lọc sự kiện khi quyền của người nghe thay đổi mà vẫn còn quyền nghe.
    fn cap_nhat_pham_vi(&self, pham_vi: Vec<String>, snap: &kho::ThongTinSnapshot) {
        let mut st = khoa(&self.bo_phat.noi_bo);
        if let Some(muc) = st.nghe.iter_mut().find(|m| m.id_nghe == self.id_nghe) {
            muc.pham_vi = pham_vi;
            // Sự kiện đang chờ có thể đã được nhận theo quyền cũ.
            let mut hang_doi = std::mem::take(&mut muc.hang_doi);
            hang_doi.retain(|sk| duoc_nhan_su_kien(muc, sk, Some(snap)));
            muc.hang_doi = hang_doi;
        }
    }
}

/// Thân phản hồi SSE giữ `GiuListener` suốt vòng đời luồng; đóng thân là nhả slot người nghe.
struct LuongSse {
    giu: GiuListener,
    state: AppState,
    tieu_de: HeaderMap,
    /// Địa chỉ kết nối lúc mở luồng: kiểm phiên web cần nó để nhận ra HTTPS sau proxy và IP quản trị được phép.
    mo_rong: axum::http::Extensions,
    da_gui_nhip_dau: bool,
    han_kiem_lai: tokio::time::Instant,
    cho: Pin<Box<tokio::time::Sleep>>,
}

impl LuongSse {
    /// Xác thực và kiểm phạm vi lại như lúc mở luồng; `None` là không còn quyền nghe.
    /// Chỗ đồng thời (`_slot`) chỉ giữ trong một lượt kiểm này rồi thả ngay.
    fn kiem_lai_quyen(&self) -> Option<()> {
        let mut req = Request::new(Body::empty());
        *req.headers_mut() = self.tieu_de.clone();
        *req.extensions_mut() = self.mo_rong.clone();
        let (danh_tinh, _phien, _slot) = xac_thuc_v1(&self.state, &req).ok()?;
        let snap = kho::nap_snapshot_va_model(&self.state.cau_hinh.data_dir);
        kiem_tra_pham_vi(
            &danh_tinh,
            &["thiet_bi:su_kien_doc", "thiet_bi:su_kien"],
            None,
            Some(&snap),
        )
        .ok()?;
        self.giu.cap_nhat_pham_vi(danh_tinh.pham_vi, &snap);
        Some(())
    }
}

impl HttpBody for LuongSse {
    type Data = Bytes;
    type Error = std::io::Error;

    fn poll_frame(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<Option<Result<Frame<Self::Data>, Self::Error>>> {
        loop {
            let den_han = tokio::time::Instant::now() >= self.han_kiem_lai;
            if den_han {
                // Kiểm quyền trước khi rút, kể cả khi hàng đợi luôn có sự kiện.
                if self.kiem_lai_quyen().is_none() {
                    return Poll::Ready(None);
                }
                self.han_kiem_lai = tokio::time::Instant::now() + NHIP_GIU_KET_NOI;
            }
            let cac_sk = self.giu.rut_su_kien();
            if !cac_sk.is_empty() {
                let mut out = String::new();
                for sk in cac_sk {
                    if let Ok(s) = serde_json::to_string(&sk) {
                        out.push_str(&dong_sse(&s));
                    }
                }
                if !out.is_empty() {
                    return Poll::Ready(Some(Ok(Frame::data(Bytes::from(out)))));
                }
            }
            if !self.da_gui_nhip_dau || den_han {
                // Gửi nhịp đầu và nhịp định kỳ khi không có sự kiện.
                self.da_gui_nhip_dau = true;
                return Poll::Ready(Some(Ok(Frame::data(Bytes::from_static(
                    b": giu_ket_noi\n\n",
                )))));
            }
            match self.cho.as_mut().poll(cx) {
                Poll::Pending => return Poll::Pending,
                Poll::Ready(()) => {
                    self.cho = Box::pin(tokio::time::sleep(Duration::from_millis(500)));
                }
            }
        }
    }
}

/// Luồng SSE cho `GET /api/thiet-bi/su-kien`: giữ kết nối, phát sự kiện mới.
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

    // Luồng SSE thật: giữ listener trong thân phản hồi suốt vòng đời luồng, chờ sự kiện mới.
    // Mọi sự kiện `phe_duyet*` đã được lọc chỉ phát cho `QuanTri` tại `BoPhatSuKien::phat`.
    let luong = LuongSse {
        giu,
        state: state.clone(),
        tieu_de: req.headers().clone(),
        mo_rong: req.extensions().clone(),
        da_gui_nhip_dau: false,
        han_kiem_lai: tokio::time::Instant::now() + NHIP_GIU_KET_NOI,
        cho: Box::pin(tokio::time::sleep(Duration::from_millis(500))),
    };

    let mut resp = Response::new(Body::new(luong));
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
    let item = match lay_mot_thuc_the(state, &thuc_the_id).await {
        Ok(Some(v)) => v,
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
    let item = match lay_mot_thuc_the(state, id_thuc_the).await {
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

    let item = match lay_mot_thuc_the(state, id_thuc_the).await {
        Ok(v) => v,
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

    let mut them = BTreeMap::new();
    them.insert("thuc_the".to_string(), Value::String(id_thuc_the.to_string()));
    them.insert("rui_ro".to_string(), Value::String(rui_ro.to_string()));
    them.insert("nguoi_goi".to_string(), Value::String(nguoi_goi));
    state.xac_thuc_web.ghi_nhat_ky(
        state,
        "thiet_bi",
        "thong_tin",
        &format!("Đặt rủi ro «{rui_ro}» cho thực thể «{id_thuc_the}»"),
        them,
    );

    json_no_store(json!({
        "ok": true,
        "id": id_thuc_the,
        "rui_ro": rui_ro,
    }))
}

/// Cho trợ lý tính hay thôi tính một mục là đồ trong nhà. Không mở thêm quyền nào nên không đòi xác nhận lại như mức rủi ro.
async fn dat_lo_dien(state: &AppState, id_thuc_the: &str, req: Request) -> Response {
    let (nguoi_goi, _) = match nguoi_goi_quan_tri(state, &req) {
        Ok(v) => v,
        Err(e) => return loi_no_store(e),
    };
    let than = match doc_than_json_mac_dinh(state, req).await {
        Ok(t) => t,
        Err(e) => return loi_no_store(e),
    };
    let lo = match than.get("lo_dien") {
        Some(Value::Bool(b)) => Some(*b),
        Some(Value::Null) => None,
        _ => {
            return loi_no_store(LoiApi::new(
                400_u16,
                "Trường «lo_dien» phải là true, false, hoặc null để theo lại nguồn.",
                Some("invalid_request_error"),
                Some("invalid_request"),
            ));
        }
    };
    match lay_mot_thuc_the(state, id_thuc_the).await {
        Ok(Some(_)) => {}
        Ok(None) => {
            return loi_no_store(LoiApi::new(404_u16, "Không tìm thấy thực thể.", Some("invalid_request_error"), Some("not_found")));
        }
        Err(e) => return loi_no_store(e),
    }
    if let Err(e) = luu_lo_dien(state, id_thuc_the, lo) {
        return loi_no_store(e);
    }
    let them = BTreeMap::from([
        ("thuc_the".to_string(), Value::String(id_thuc_the.to_string())),
        ("nguoi_goi".to_string(), Value::String(nguoi_goi)),
    ]);
    let viec = match lo {
        Some(true) => "Cho lộ diện",
        Some(false) => "Ẩn khỏi trợ lý",
        None => "Theo lại nguồn việc lộ diện của",
    };
    state.xac_thuc_web.ghi_nhat_ky(state, "thiet_bi", "thong_tin", &format!("{viec} thực thể «{id_thuc_the}»"), them);
    json_no_store(json!({"ok": true, "id": id_thuc_the, "lo_dien": lo}))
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
    let item = match lay_mot_thuc_the(state, id_thuc_the).await {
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

    let item = match lay_mot_thuc_the(state, id_thuc_the).await {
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

    /// Đồ thường ngày và công cụ tra cứu dùng ngay; còn lại vẫn khoá tới khi quản trị xác nhận.
    #[test]
    fn dung_ngay_chi_mo_dung_loai() {
        let xet = |m: Value, ghi_de: &[(&str, &str)]| {
            let gd = ghi_de.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
            let (_, hl, cho) = tinh_rui_ro_hieu_luc("nha.a", m.as_object().expect("bảng"), &gd, &BTreeMap::new());
            (hl, cho)
        };
        let muc = |md: &str, them: Value| {
            let mut m = json!({"rui_ro_mac_dinh": md, "dung_ngay": true, "tinh_nang": [{"hanh_dong": "bat"}]});
            m.as_object_mut().expect("bảng").extend(them.as_object().expect("bảng").clone());
            m
        };
        let mo = |r: &str| (r.to_string(), false);
        let khoa = |cho: bool| ("nguy_hiem".to_string(), cho);
        assert_eq!(xet(muc("ghi", json!({})), &[]), mo("ghi"));
        assert_eq!(xet(muc("doc", json!({})), &[]), mo("doc"));
        assert_eq!(xet(muc("ghi", json!({})), &[("nha.a", "nguy_hiem")]), khoa(false), "quản trị nâng thì giữ");
        assert_eq!(xet(muc("ghi", json!({})), &[("nha.a", "doc")]), mo("ghi"), "mức hạ cho định nghĩa cũ không sống lại");
        assert_eq!(xet(muc("nguy_hiem", json!({})), &[]), khoa(false));
        assert_eq!(xet(muc("ghi", json!({"dung_ngay": false})), &[]), khoa(true));
        assert_eq!(xet(muc("ghi", json!({"dung_ngay": "true"})), &[]), khoa(true));
        assert_eq!(xet(muc("ghi", json!({"thuoc_tinh": {"nguon_ngoai": true}})), &[]), khoa(true));
        assert_eq!(xet(muc("ghi", json!({"tinh_nang": [{"hanh_dong": "goi", "dau_van_tay": "x"}]})), &[]), khoa(true));
        assert_eq!(xet(muc("doc", json!({"tinh_nang": [{"hanh_dong": "xoa", "rui_ro": "ghi"}]})), &[]), khoa(true));
    }

    #[test]
    fn quan_tri_o_web_tu_xem_duoc_muc_chi_doc_vua_doi_dinh_nghia() {
        let ai = |loai, id: &str| DanhTinh { loai, id: id.into(), pham_vi: Vec::new() };
        let muc = |mac_dinh: &str, cho: bool, ngoai: bool| {
            json!({"rui_ro": "nguy_hiem", "rui_ro_mac_dinh": mac_dinh, "cho_xac_nhan": cho, "thuoc_tinh": {"nguon_ngoai": ngoai},
                "tinh_nang": [{"hanh_dong": "xem"}, {"hanh_dong": "xoa", "rui_ro": "ghi"}, {"hanh_dong": "mo", "rui_ro": "nguy_hiem"}]})
            .as_object().cloned().unwrap_or_default()
        };
        let web = ai(LoaiNguoiGoi::QuanTri, "nguoi_dung:nd_1");
        assert!(tu_xem_muc_moi(&web, &muc("doc", true, false), "xem"));
        // Quản trị đã nâng lên nguy hiểm thì đọc cũng không tự xem được, dù định nghĩa vừa đổi.
        let mut da_nang = muc("doc", true, false);
        da_nang.insert("da_nang_rui_ro".into(), json!(true));
        assert!(!tu_xem_muc_moi(&web, &da_nang, "xem"));
        assert_eq!((ma_loi_nguon(false), ma_loi_nguon(true)), (502, 504));
        for (nguoi, m, viec) in [
            (&web, muc("doc", true, false), "xoa"),
            (&web, muc("doc", true, false), "mo"),
            (&web, muc("ghi", true, false), "xem"),
            (&web, muc("doc", true, true), "xem"),
            // Đã xác nhận mà vẫn «nguy hiểm» là quản trị tự nâng: giữ.
            (&web, muc("doc", false, false), "xem"),
            (&ai(LoaiNguoiGoi::QuanTri, "quan_tri"), muc("doc", true, false), "xem"),
            (&ai(LoaiNguoiGoi::Khach, "nguoi_dung:nd_2"), muc("doc", true, false), "xem"),
        ] {
            assert!(!tu_xem_muc_moi(nguoi, &m, viec), "{} {viec}", nguoi.id);
        }
    }

    #[test]
    fn gop_vat_ly_giu_mot_muc_lo_dien() {
        let muc = |id: &str, ma: Option<&str>, rr: &str, mat: bool, cho: bool, module: &str, khu: &str, ten: &str| {
            let mut m = json!({"id": id, "ten": ten, "khu": khu, "lo_dien": true, "rui_ro": rr, "cho_xac_nhan": cho,
                "module": module, "trang_thai": {"mat_ket_noi": mat}});
            if let Some(ma) = ma {
                m["ma_vat_ly"] = json!(ma);
            }
            m.as_object().cloned().unwrap_or_default()
        };
        let lo = |ds: &[Map<String, Value>]| ds.iter().map(|m| m["lo_dien"] == true).collect::<Vec<_>>();
        // Cùng mã còn một mục lộ diện, mục thừa trỏ tới mục giữ.
        let mut ds = vec![muc("a.1", Some("mqtt:x"), "ghi", false, false, "mqtt", "", "Ổ"), muc("b.1", Some("mqtt:x"), "ghi", false, false, "home_assistant", "", "Ổ")];
        gop_vat_ly(&mut ds, &BTreeSet::new(), &BTreeMap::new());
        assert_eq!(lo(&ds), [true, false]);
        assert_eq!(ds[1]["trung_voi"], "a.1");
        // Trùng tên khác mã còn hai; không mã giữ nguyên.
        let mut ds = vec![muc("a.1", Some("mqtt:x"), "ghi", false, false, "mqtt", "", "Ổ"), muc("b.1", Some("mqtt:y"), "ghi", false, false, "home_assistant", "", "Ổ"),
            muc("c.1", None, "ghi", false, false, "mqtt", "", "Ổ")];
        gop_vat_ly(&mut ds, &BTreeSet::new(), &BTreeMap::new());
        assert_eq!(lo(&ds), [true, true, true]);
        // Mã trong khong_lo thì tắt; đặt tay thì giữ.
        let khong: BTreeSet<String> = ["mqtt:x".to_string()].into();
        let mut ds = vec![muc("a.1", Some("mqtt:x"), "ghi", false, false, "mqtt", "", "Ổ")];
        gop_vat_ly(&mut ds, &khong, &BTreeMap::new());
        assert_eq!(lo(&ds), [false]);
        let dat: BTreeMap<String, bool> = [("a.1".to_string(), true)].into();
        let mut ds = vec![muc("a.1", Some("mqtt:x"), "ghi", false, false, "mqtt", "", "Ổ"), muc("b.1", Some("mqtt:x"), "ghi", false, false, "home_assistant", "", "Ổ")];
        gop_vat_ly(&mut ds, &khong, &dat);
        assert_eq!(lo(&ds), [true, false], "đặt tay giữ, mục kia tắt vì khong_lo");
        // Bên nguy hiểm được giữ; mục mất kết nối nhường mục còn sống.
        let mut ds = vec![muc("a.1", Some("mqtt:x"), "ghi", false, false, "mqtt", "", "Ổ"), muc("b.1", Some("mqtt:x"), "nguy_hiem", false, false, "home_assistant", "", "Ổ")];
        gop_vat_ly(&mut ds, &BTreeSet::new(), &BTreeMap::new());
        assert_eq!(lo(&ds), [false, true]);
        let mut ds = vec![muc("a.1", Some("mqtt:x"), "ghi", true, false, "mqtt", "", "Ổ"), muc("b.1", Some("mqtt:x"), "ghi", false, false, "home_assistant", "", "Ổ")];
        gop_vat_ly(&mut ds, &BTreeSet::new(), &BTreeMap::new());
        assert_eq!(lo(&ds), [false, true]);
        // Mục giữ lấy khu và tên của mục kia; tên cũ còn để tìm `q=`.
        let mut ds = vec![muc("a.1", Some("mqtt:x"), "ghi", false, false, "mqtt", "", "Tên MQTT"), muc("b.1", Some("mqtt:x"), "ghi", false, false, "home_assistant", "Bếp", "Ổ bếp")];
        gop_vat_ly(&mut ds, &BTreeSet::new(), &BTreeMap::new());
        assert_eq!((ds[0]["khu"].as_str(), ds[0]["ten"].as_str()), (Some("Bếp"), Some("Ổ bếp")));
        assert_eq!(ds[0]["ten_khac"], json!(["Tên MQTT"]));
        // Cùng rủi ro: bản không đọc được trạng thái nhường bản đang kết nối.
        let mut ds = vec![muc("a.1", Some("mqtt:x"), "ghi", false, false, "mqtt", "", "Ổ"), muc("b.1", Some("mqtt:x"), "ghi", false, false, "home_assistant", "", "Ổ")];
        ds[0].insert("trang_thai".into(), Value::Null);
        gop_vat_ly(&mut ds, &BTreeSet::new(), &BTreeMap::new());
        assert_eq!(lo(&ds), [false, true]);
        // Quản trị đặt tay một bản lộ diện thì bản trùng kia không tự lộ diện.
        let dat: BTreeMap<String, bool> = [("b.1".to_string(), true)].into();
        let mut ds = vec![muc("a.1", Some("mqtt:x"), "ghi", false, false, "mqtt", "", "Ổ"), muc("b.1", Some("mqtt:x"), "ghi", false, false, "home_assistant", "", "Ổ")];
        gop_vat_ly(&mut ds, &BTreeSet::new(), &dat);
        assert_eq!(lo(&ds), [false, true]);
        assert_eq!(ds[0]["trung_voi"], "b.1");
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
