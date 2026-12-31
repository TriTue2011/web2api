//! Các tuyến xác thực của giao diện.
//!
//! Ngoại lệ mở có chủ đích: thiết lập chỉ trả cờ trạng thái hoặc nhận mã thiết
//! lập một lần với cổng IP quản trị. Đăng nhập nhận mật khẩu và giới hạn sai;
//! bước 2FA nhận vé gắn IP, có hạn 5 phút và bị thu hồi ngay khi dùng.

mod gioi_han;
pub(crate) mod mang;
pub(crate) mod nhat_ky;
mod tu_phuc_vu;

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

use axum::Router;
use axum::body::to_bytes;
use axum::extract::{MatchedPath, Request, State};
use axum::http::{HeaderMap, HeaderValue, Method, header};
use axum::response::{IntoResponse, Json, Response};
use axum::routing::{delete, get, patch, post};
use serde_json::{Map, Value, json};

use crate::AppState;
use crate::crypto::so_bang_thoi_gian_hang;
use crate::kho_web::{self, NguoiDung, PhienWeb};
use crate::loi::LoiApi;
use crate::xac_thuc::{LoaiNguoiGoi, tim_khoa_khach_theo_bam, xac_thuc_bearer};

use self::gioi_han::GioiHan;
pub(crate) use self::mang::xac_dinh_https;
use self::mang::{DiaChiKhach, ip_khach_an_toan};
pub use self::mang::{CauHinhWeb, la_proxy_tin_cay};
pub(crate) use self::tu_phuc_vu::{chuan_hoa_pham_vi, kiem_nhan_khoa, van_tay};

type Than = Map<String, Value>;

#[derive(Default)]
pub struct TrangThaiWeb {
    gioi_han: Mutex<GioiHan>,
    ve_2fa: Mutex<KhoVe>,
    nhat_ky: Mutex<nhat_ky::KhoNhatKy>,
    // Chỉ giữ khi kiểm-rồi-ghi, sau khi đọc thân yêu cầu và băm mật khẩu.
    ghi: Mutex<()>,
    the_he_khoa_khach: AtomicU64,
}

impl TrangThaiWeb {
    pub(crate) fn khoa_ghi(&self) -> MutexGuard<'_, ()> {
        giu(&self.ghi)
    }

    pub(crate) fn the_he_khoa_khach(&self) -> u64 {
        self.the_he_khoa_khach.load(Ordering::Acquire)
    }

    pub(crate) fn tang_the_he_khoa_khach(&self) {
        self.the_he_khoa_khach.fetch_add(1_u64, Ordering::Release);
    }

    pub(crate) fn ghi_nhat_ky(
        &self,
        state: &AppState,
        kenh: &str,
        muc: &str,
        tom_tat: &str,
        them: BTreeMap<String, Value>,
    ) {
        giu(&self.nhat_ky).ghi(state, kenh, muc, tom_tat, them);
    }

    pub(crate) fn khoa_nhat_ky(&self) -> MutexGuard<'_, nhat_ky::KhoNhatKy> {
        giu(&self.nhat_ky)
    }

    pub(crate) fn che_chuoi_nhat_ky(&self, state: &AppState, van_ban: &str) -> String {
        nhat_ky::che_chuoi_cong_khai(state, van_ban)
    }
}

#[derive(Default)]
struct KhoVe {
    thu_tu: VecDeque<String>,
    ve: HashMap<String, Ve>,
}

struct Ve {
    nguoi_dung_id: String,
    ip: Option<std::net::IpAddr>,
    het_han: Instant,
}

const TOI_DA_VE_2FA: usize = 1000;
const TOI_DA_VE_2FA_MOI_NGUOI: usize = 5;

impl KhoVe {
    fn tao(&mut self, nguoi_dung_id: &str, ip: DiaChiKhach) -> Option<String> {
        // Vé gắn IP: không xác định được IP thì vé cấp ra không bao giờ dùng được.
        ip.ip?;
        let now = Instant::now();
        self.ve.retain(|_, v| v.het_han > now);
        self.thu_tu.retain(|bam| self.ve.contains_key(bam));
        // Trần theo tài khoản: vé mới chỉ thay vé cũ của chính tài khoản đó,
        // không xoá vé còn hạn của người khác khi kho chạm trần chung.
        while self.ve.values().filter(|v| v.nguoi_dung_id == nguoi_dung_id).count()
            >= TOI_DA_VE_2FA_MOI_NGUOI
        {
            let Some(vi_tri) = self.thu_tu.iter().position(|bam| {
                self.ve.get(bam).is_some_and(|v| v.nguoi_dung_id == nguoi_dung_id)
            }) else { break; };
            if let Some(bam_cu) = self.thu_tu.remove(vi_tri) {
                self.ve.remove(&bam_cu);
            }
        }
        if self.ve.len() >= TOI_DA_VE_2FA {
            return None;
        }
        let ve = kho_web::sinh_token();
        let bam = kho_web::bam_sha256(ve.as_bytes());
        self.thu_tu.push_back(bam.clone());
        self.ve.insert(bam, Ve {
            nguoi_dung_id: nguoi_dung_id.to_owned(),
            ip: ip.ip,
            het_han: now + Duration::from_secs(300),
        });
        Some(ve)
    }

    fn dung(&mut self, ve: &str, ip: DiaChiKhach) -> Option<String> {
        if !kho_web::la_dang_token(ve) {
            return None;
        }
        let bam = kho_web::bam_sha256(ve.as_bytes());
        let ve = self.ve.remove(&bam)?;
        self.thu_tu.retain(|x| *x != bam);
        (ve.het_han > Instant::now() && ve.ip.is_some() && ve.ip == ip.ip)
            .then_some(ve.nguoi_dung_id)
    }

    /// Kiểm vé còn dùng được mà không tiêu vé, để phân biệt thiếu mã với vé hết hạn.
    fn con_hop_le(&self, ve: &str, ip: DiaChiKhach) -> bool {
        if !kho_web::la_dang_token(ve) {
            return false;
        }
        let bam = kho_web::bam_sha256(ve.as_bytes());
        self.ve.get(&bam).is_some_and(|ve| {
            ve.het_han > Instant::now() && ve.ip.is_some() && ve.ip == ip.ip
        })
    }

    fn thu_hoi(&mut self, id: &str) {
        self.ve.retain(|_, ve| ve.nguoi_dung_id != id);
        self.thu_tu.retain(|bam| self.ve.contains_key(bam));
    }
}

#[cfg(test)]
mod kiem_thu_ve_ip_none {
    use super::*;

    #[test]
    fn ve_da_luu_ip_none_khong_dung_duoc() {
        let khong_co_ip = DiaChiKhach { ip: None, vong_lap_truc_tiep: false };
        let mut kho = KhoVe::default();
        assert!(kho.tao("nd_mau", khong_co_ip).is_none());
        // Vé cũ đã lưu với ip: None cũng không được chấp nhận ở bước dùng vé.
        let ve_none = kho_web::sinh_token();
        let bam = kho_web::bam_sha256(ve_none.as_bytes());
        kho.thu_tu.push_back(bam.clone());
        kho.ve.insert(bam, Ve {
            nguoi_dung_id: "nd_mau".to_owned(),
            ip: None,
            het_han: Instant::now() + Duration::from_secs(300),
        });
        assert!(!kho.con_hop_le(&ve_none, khong_co_ip));
        assert!(kho.dung(&ve_none, khong_co_ip).is_none());
    }
}

fn giu<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

pub fn tao_router() -> Router<AppState> {
    Router::new()
        .route("/api/thiet-lap", get(dispatch).post(dispatch))
        .route("/api/dang-nhap", post(dispatch))
        .route("/api/dang-nhap/2fa", post(dispatch))
        .route("/api/dang-xuat", post(dispatch))
        .route("/api/toi", get(dispatch))
        .route("/api/toi/mat-khau", post(dispatch))
        .route("/api/toi/khoa", get(dispatch).post(dispatch))
        .route("/api/toi/khoa/{id}", delete(dispatch))
        .route("/api/toi/xac-nhan-lai", post(dispatch))
        .route("/api/toi/2fa", get(dispatch))
        .route("/api/toi/2fa/bat-dau", post(dispatch))
        .route("/api/toi/2fa/xac-nhan", post(dispatch))
        .route("/api/toi/2fa/tat", post(dispatch))
        .route("/api/toi/2fa/tao-lai-ma-khoi-phuc", post(dispatch))
        .route("/api/nguoi-dung", get(dispatch).post(dispatch))
        .route("/api/nguoi-dung/{id}", patch(dispatch).delete(dispatch))
        .route("/api/nguoi-dung/{id}/tat-2fa", post(dispatch))
        .route("/api/nguoi-dung/{id}/dat-lai-mat-khau", post(dispatch))
        .route("/api/bao-mat/khoa-dang-nhap", get(dispatch))
        .route("/api/bao-mat/khoa-dang-nhap/bo-chan", post(dispatch))
        .route("/api/bao-mat/trang-thai", get(dispatch))
}

async fn dispatch(State(state): State<AppState>, req: Request) -> Response {
    let duong = req.extensions().get::<MatchedPath>().map_or("", MatchedPath::as_str).to_owned();
    let mut tra = match xu_ly(&state, &duong, req).await {
        Ok(tra) => tra,
        Err(e) => e.into_response(),
    };
    tra.headers_mut().insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    tra
}

async fn xu_ly(state: &AppState, duong: &str, req: Request) -> Result<Response, LoiApi> {
    if !matches!(duong, "/api/thiet-lap" | "/api/dang-nhap" | "/api/dang-nhap/2fa") {
        chan_khach(state, &req)?;
    }
    match duong {
        "/api/thiet-lap" if *req.method() == Method::POST => thiet_lap(state, req).await,
        "/api/thiet-lap" => Ok(json_tra(json!({"can_thiet_lap": !state.kho_web.co_admin()}))),
        "/api/dang-nhap" => dang_nhap(state, req).await,
        "/api/dang-nhap/2fa" => dang_nhap_2fa(state, req).await,
        "/api/dang-xuat" => dang_xuat(state, &req),
        "/api/toi" => tu_phuc_vu::thong_tin(state, &req),
        "/api/toi/mat-khau" => tu_phuc_vu::doi_mat_khau(state, req).await,
        "/api/toi/khoa" if *req.method() == Method::POST => tu_phuc_vu::tao_khoa(state, req).await,
        "/api/toi/khoa" => tu_phuc_vu::danh_sach_khoa(state, &req),
        "/api/toi/khoa/{id}" => tu_phuc_vu::xoa_khoa(state, &req),
        "/api/toi/xac-nhan-lai" => tu_phuc_vu::xac_nhan_lai(state, req).await,
        "/api/toi/2fa" => tu_phuc_vu::trang_thai_2fa(state, &req),
        "/api/toi/2fa/bat-dau" => tu_phuc_vu::bat_dau_2fa(state, req).await,
        "/api/toi/2fa/xac-nhan" => tu_phuc_vu::xac_nhan_2fa(state, req).await,
        "/api/toi/2fa/tat" => tu_phuc_vu::tat_2fa(state, req, false).await,
        "/api/toi/2fa/tao-lai-ma-khoi-phuc" => tu_phuc_vu::tat_2fa(state, req, true).await,
        "/api/nguoi-dung" if *req.method() == Method::POST => tu_phuc_vu::tao_nguoi_dung(state, req).await,
        "/api/nguoi-dung" => tu_phuc_vu::danh_sach_nguoi_dung(state, &req),
        "/api/nguoi-dung/{id}" if *req.method() == Method::PATCH => tu_phuc_vu::sua_nguoi_dung(state, req).await,
        "/api/nguoi-dung/{id}" => tu_phuc_vu::xoa_nguoi_dung(state, &req),
        "/api/nguoi-dung/{id}/tat-2fa" => tu_phuc_vu::quan_tri_tat_2fa(state, &req),
        "/api/nguoi-dung/{id}/dat-lai-mat-khau" => tu_phuc_vu::dat_lai_mat_khau(state, req).await,
        "/api/bao-mat/khoa-dang-nhap" => {
            can_quan_tri(state, &req)?;
            Ok(json_tra(json!({"khoa": giu(&state.xac_thuc_web.gioi_han).danh_sach()})))
        }
        "/api/bao-mat/khoa-dang-nhap/bo-chan" => bo_chan(state, req).await,
        "/api/bao-mat/trang-thai" => {
            can_quan_tri(state, &req)?;
            let (trong, so) = state.cau_hinh.xac_thuc_web.trang_thai_cong_ip();
            let bang_ron = trong.then_some("Cổng IP quản trị đang tắt (WEB2API_QT_IP_CHO_PHEP trống). Bất kỳ IP nào cũng có thể truy cập nếu có quyền quản trị.");
            Ok(json_tra(json!({"cong_ip_quan_tri_trong": trong, "bang_ron": bang_ron, "so_mang": so})))
        }
        _ => Err(loi(404, "Không tìm thấy đường yêu cầu.", "not_found")),
    }
}

pub(crate) fn loi(ma: u16, thong_diep: &str, code: &str) -> LoiApi {
    LoiApi::new(ma, thong_diep, None, Some(code))
}

pub(crate) fn json_tra(than: Value) -> Response {
    Json(than).into_response()
}

pub(crate) fn ghi_nhat_ky(
    state: &AppState,
    kenh: &str,
    muc: &str,
    tom_tat: &str,
    them: BTreeMap<String, Value>,
) {
    giu(&state.xac_thuc_web.nhat_ky).ghi(state, kenh, muc, tom_tat, them);
}

pub(crate) fn nguoi_thuc_hien_tu_phien(phien: &Option<PhienWeb>) -> String {
    match phien {
        None => "quan_tri".to_owned(),
        Some(p) => format!("nguoi_dung:{}", p.nguoi_dung_id),
    }
}

fn chuoi<'a>(than: &'a Than, ten: &str) -> &'a str {
    than.get(ten).and_then(Value::as_str).unwrap_or("")
}

pub(crate) fn chuoi_tuy_chon_str<'a>(than: &'a Than, ten: &str) -> Result<&'a str, LoiApi> {
    match than.get(ten) {
        None | Some(Value::Null) => Ok(""),
        Some(Value::String(s)) => Ok(s.as_str()),
        Some(_) => Err(LoiApi::new(
            400,
            format!("Trường «{ten}» phải là chuỗi."),
            None,
            Some("invalid_value"),
        )),
    }
}

fn header_chuoi<'a>(headers: &'a HeaderMap, ten: &str) -> &'a str {
    headers.get(ten).and_then(|s| s.to_str().ok()).unwrap_or("")
}

fn kiem_json(req: &Request) -> Result<(), LoiApi> {
    let kieu = header_chuoi(req.headers(), "content-type").split(';').next().unwrap_or("");
    if !kieu.trim().eq_ignore_ascii_case("application/json") {
        return Err(loi(415, "Chỉ chấp nhận Content-Type: application/json", "unsupported_media_type"));
    }
    Ok(())
}

pub(crate) async fn doc_than(state: &AppState, req: Request) -> Result<Than, LoiApi> {
    doc_than_giu(state, req).await.map(|(_, than)| than)
}

pub(crate) async fn doc_than_tuy_chon(state: &AppState, req: Request) -> Result<Than, LoiApi> {
    let gioi_han = state.cau_hinh.than_toi_da_bytes();
    let mb = state.cau_hinh.than_toi_da_mb;
    crate::tuyen::kiem_tra_content_length(req.headers(), gioi_han, mb)?;
    let bytes = to_bytes(req.into_body(), gioi_han).await.map_err(|_| {
        LoiApi::new(
            413_u16,
            format!("Thân yêu cầu vượt trần {mb} MB (thân JSON; người vận hành đổi bằng WEB2API_THAN_TOI_DA_MB)"),
            None,
            Some("request_too_large"),
        )
    })?;
    if bytes.iter().all(|b| b.is_ascii_whitespace()) {
        return Ok(Map::new());
    }
    let v: Value = serde_json::from_slice(&bytes)
        .map_err(|_| loi(400_u16, "Thân yêu cầu không phải JSON hợp lệ", "invalid_request"))?;
    match v {
        Value::Object(than) => Ok(than),
        _ => Err(loi(400_u16, "Thân yêu cầu phải là đối tượng JSON", "invalid_request")),
    }
}

pub(crate) async fn doc_than_giu(state: &AppState, req: Request) -> Result<(Request, Than), LoiApi> {
    let gioi_han = state.cau_hinh.than_toi_da_bytes();
    let mb = state.cau_hinh.than_toi_da_mb;
    crate::tuyen::kiem_tra_content_length(req.headers(), gioi_han, mb)?;
    let (parts, body) = req.into_parts();
    let bytes = to_bytes(body, gioi_han).await.map_err(|_| {
        LoiApi::new(413, format!("Thân yêu cầu vượt trần {mb} MB (thân JSON; người vận hành đổi bằng WEB2API_THAN_TOI_DA_MB)"),
            None, Some("request_too_large"))
    })?;
    let v: Value = serde_json::from_slice(&bytes)
        .map_err(|_| loi(400, "Thân yêu cầu không phải JSON hợp lệ", "invalid_request"))?;
    match v {
        Value::Object(than) => Ok((Request::from_parts(parts, axum::body::Body::empty()), than)),
        _ => Err(loi(400, "Thân yêu cầu phải là đối tượng JSON", "invalid_request")),
    }
}

pub(crate) fn ip_khach(state: &AppState, req: &Request) -> DiaChiKhach {
    ip_khach_an_toan(&state.cau_hinh.xac_thuc_web, req)
}

pub(crate) fn kiem_gioi_han_ip_xac_thuc(state: &AppState, req: &Request) -> Result<(), LoiApi> {
    let cfg = &state.cau_hinh.xac_thuc_web;
    let ip = ip_khach(state, req);
    let (bam_khoa, co_bearer) = gioi_han::bam_khoa_thu(req.headers());
    giu(&state.xac_thuc_web.gioi_han).ip_kiem(cfg, ip, &bam_khoa, co_bearer)
}

pub(crate) fn ghi_sai_ip_xac_thuc(state: &AppState, req: &Request) {
    let cfg = &state.cau_hinh.xac_thuc_web;
    let ip = ip_khach(state, req);
    let (bam_khoa, _) = gioi_han::bam_khoa_thu(req.headers());
    giu(&state.xac_thuc_web.gioi_han).ip_sai(cfg, ip, &bam_khoa);
}

pub(crate) fn xac_thuc_v1(
    state: &AppState,
    req: &Request,
) -> Result<(crate::xac_thuc::DanhTinh, Option<PhienWeb>, crate::xac_thuc::GiuChoDongThoi), LoiApi> {
    if req.headers().contains_key(header::AUTHORIZATION) {
        let cfg = &state.cau_hinh.xac_thuc_web;
        let ip = ip_khach(state, req);
        let (bam_khoa, co_bearer) = gioi_han::bam_khoa_thu(req.headers());
        giu(&state.xac_thuc_web.gioi_han).ip_kiem(cfg, ip, &bam_khoa, co_bearer)?;
        let danh_tinh = match xac_thuc_bearer(
            &state.cau_hinh,
            &state.kho_xac_thuc,
            state.bo_giai_ma.as_ref(),
            state.bo_bam.as_ref(),
            req.headers(),
        ) {
            Ok(dt) => {
                giu(&state.xac_thuc_web.gioi_han).ip_dung(cfg, ip, &bam_khoa, co_bearer);
                dt
            }
            Err(e) => {
                if e.ma == 401 {
                    giu(&state.xac_thuc_web.gioi_han).ip_sai(cfg, ip, &bam_khoa);
                }
                return Err(e);
            }
        };
        let khach_id = if danh_tinh.loai == LoaiNguoiGoi::Khach {
            Some(danh_tinh.id.as_str())
        } else {
            None
        };
        let giu_slot = state.bo_dem_dong_thoi.giu_cho(khach_id)?;
        return Ok((danh_tinh, None, giu_slot));
    }

    let cfg = &state.cau_hinh.xac_thuc_web;
    let ip = ip_khach(state, req);
    let (bam_khoa, _) = gioi_han::bam_khoa_thu(req.headers());
    giu(&state.xac_thuc_web.gioi_han).ip_kiem(cfg, ip, &bam_khoa, false)?;
    let (nd, phien) = match kiem_phien(state, req, true) {
        Ok(kq) => kq,
        Err(loi) => {
            if loi.ma == 401 {
                giu(&state.xac_thuc_web.gioi_han).ip_sai(cfg, ip, &bam_khoa);
            }
            return Err(loi);
        }
    };
    if nd.vai != "admin" {
        return Err(LoiApi::cam_truy_cap());
    }
    let giu_slot = state.bo_dem_dong_thoi.giu_cho(None)?;
    Ok((
        crate::xac_thuc::DanhTinh {
            loai: LoaiNguoiGoi::QuanTri,
            id: format!("nguoi_dung:{}", nd.id),
            pham_vi: vec!["*".to_string()],
        },
        Some(phien),
        giu_slot,
    ))
}

pub(crate) fn nguoi_goi_quan_tri(state: &AppState, req: &Request) -> Result<(String, Option<PhienWeb>), LoiApi> {
    chan_khach(state, req)?;
    let phien = phien_quan_tri(state, req)?;
    let ten = if let Some(ref p) = phien {
        format!("nguoi_dung:{}", p.nguoi_dung_id)
    } else {
        "quan_tri".to_string()
    };
    Ok((ten, phien))
}

fn bang_bearer(state: &AppState, req: &Request) -> Result<LoaiNguoiGoi, LoiApi> {
    xac_thuc_bearer(&state.cau_hinh, &state.kho_xac_thuc, state.bo_giai_ma.as_ref(),
        state.bo_bam.as_ref(), req.headers()).map(|x| x.loai)
}

/// Chặn khoá khách gọi API quản trị/trang quản trị, kể cả khi Bearer kèm cookie.
pub fn chan_khach(state: &AppState, req: &Request) -> Result<(), LoiApi> {
    let Some((kieu, token)) = header_chuoi(req.headers(), "authorization").trim().split_once(' ')
    else { return Ok(()); };
    let token = token.trim();
    if !kieu.eq_ignore_ascii_case("bearer") || token.is_empty() {
        return Ok(());
    }
    if khoa_quan_tri(state, token).unwrap_or(false) {
        return Ok(());
    }
    if let Ok(bam) = state.bo_bam.bam_hex(token.as_bytes())
        && let Ok(ds) = state.kho_xac_thuc.lay_khoa_khach(&state.cau_hinh)
        && tim_khoa_khach_theo_bam(&ds, &bam, crate::thoi_gian::unix_now_secs()).is_some()
    {
        tracing::warn!("Từ chối khoá khách trên đường quản trị");
        return Err(LoiApi::cam_truy_cap());
    }
    Ok(())
}

fn ten_cookie(https: bool) -> &'static str {
    if https { "__Host-w2a_phien" } else { "w2a_phien" }
}

fn lay_token(req: &Request, https: bool) -> Option<String> {
    let ten = ten_cookie(https);
    let mut ds = req.headers().get_all(header::COOKIE).iter()
        .filter_map(|h| h.to_str().ok()).flat_map(|h| h.split(';'))
        .filter_map(|c| c.trim().split_once('='))
        .filter_map(|(k, v)| (k == ten).then_some(v));
    let token = ds.next()?;
    (ds.next().is_none() && kho_web::la_dang_token(token)).then(|| token.to_owned())
}

fn kiem_csrf(req: &Request, phien: &PhienWeb) -> Result<(), LoiApi> {
    if matches!(*req.method(), Method::POST | Method::PUT | Method::PATCH | Method::DELETE) {
        let token = header_chuoi(req.headers(), "x-csrf-token").trim();
        if !kho_web::la_dang_token(token)
            || !so_bang_thoi_gian_hang(token.as_bytes(), phien.csrf.as_bytes())
        {
            return Err(LoiApi::new(403, "Sai hoặc thiếu token CSRF.",
                Some("permission_error"), Some("csrf_token_invalid")));
        }
    }
    Ok(())
}

pub(crate) fn kiem_phien(
    state: &AppState, req: &Request, cho_quan_tri: bool,
) -> Result<(NguoiDung, PhienWeb), LoiApi> {
    if req.headers().contains_key(header::AUTHORIZATION) {
        return Err(loi(401, "Cần đăng nhập phiên web bằng cookie để thực hiện thao tác này.", "unauthorized"));
    }
    let phien = match xac_dinh_https(state, req) {
        Ok(https) => match lay_token(req, https) {
            Some(tok) => state.kho_web.xac_thuc_phien(&tok)?,
            None => None,
        },
        Err(_) => None,
    }
    .ok_or_else(|| {
        if cho_quan_tri { LoiApi::thieu_hoac_sai_khoa() }
        else { loi(401, "Cần đăng nhập phiên web để thực hiện thao tác này.", "unauthorized") }
    })?;
    let nd = state.kho_web.tim_id(&phien.nguoi_dung_id)?
        .filter(|nd| nd.bat)
        .ok_or_else(|| loi(401, "Tài khoản không tồn tại hoặc đã bị tắt.", "unauthorized"))?;
    if nd.vai == "admin" {
        state.cau_hinh.xac_thuc_web.kiem_ip_quan_tri(req)?;
    } else if cho_quan_tri {
        return Err(LoiApi::cam_truy_cap());
    }
    kiem_csrf(req, &phien)?;
    Ok((nd, phien))
}

fn ghi_canh_bao_dang_nhap_thanh_cong(
    state: &AppState,
    ten: &str,
    ip: DiaChiKhach,
    ua: &str,
    so_that_bai: usize,
    la_2fa: bool,
) {
    let thiet_bi_moi = giu(&state.xac_thuc_web.gioi_han).kiem_va_ghi_nhan_thiet_bi(ten, ip, ua);
    let ten_che = nhat_ky::che_chuoi(state, ten);
    let ten_sach = loi_openai_thuan_rs::thuan::nhac_lai(&ten_che, 128);
    let mut them = BTreeMap::new();
    them.insert("ten_dang_nhap".to_owned(), Value::String(ten_sach.clone()));
    if let Some(addr) = ip.ip {
        them.insert("ip".to_owned(), Value::String(addr.to_string()));
    }
    if thiet_bi_moi {
        tracing::warn!(ten_dang_nhap = %ten_sach, "Đăng nhập từ thiết bị/IP chưa từng thấy");
        giu(&state.xac_thuc_web.nhat_ky).ghi(
            state,
            "quan_tri",
            "canh_bao",
            &format!("Đăng nhập từ thiết bị/IP chưa từng thấy: «{ten_sach}»"),
            them.clone(),
        );
    }
    if so_that_bai > 0 {
        tracing::warn!(
            ten_dang_nhap = %ten_sach,
            so_that_bai,
            "Đăng nhập thành công sau nhiều lần thất bại"
        );
        giu(&state.xac_thuc_web.nhat_ky).ghi(
            state,
            "quan_tri",
            "canh_bao",
            &format!("Đăng nhập thành công sau {so_that_bai} lần đăng nhập thất bại: «{ten_sach}»"),
            them.clone(),
        );
    }
    let tom_tat = if la_2fa {
        format!("Đăng nhập 2FA thành công cho «{ten_sach}»")
    } else {
        format!("Đăng nhập web thành công: «{ten_sach}»")
    };
    giu(&state.xac_thuc_web.nhat_ky).ghi(state, "quan_tri", "thong_tin", &tom_tat, them);
}

fn ghi_canh_bao_dang_nhap_that_bai(
    state: &AppState,
    ten_tai_khoan: Option<&str>,
    sai_2fa: bool,
) {
    let ten_sach = match ten_tai_khoan {
        Some(ten) => {
            let ten_che = nhat_ky::che_chuoi(state, ten);
            loi_openai_thuan_rs::thuan::nhac_lai(&ten_che, 128)
        }
        None => "…".to_owned(),
    };
    let mut them = BTreeMap::new();
    them.insert("ten_dang_nhap".to_owned(), Value::String(ten_sach.clone()));
    let tom_tat = if sai_2fa {
        format!("Đăng nhập thất bại: sai mã 2FA cho «{ten_sach}»")
    } else {
        format!("Đăng nhập thất bại: sai mật khẩu cho «{ten_sach}»")
    };
    giu(&state.xac_thuc_web.nhat_ky).ghi(state, "quan_tri", "canh_bao", &tom_tat, them);
}

pub(crate) fn phien_quan_tri(state: &AppState, req: &Request) -> Result<Option<PhienWeb>, LoiApi> {
    state.cau_hinh.xac_thuc_web.kiem_ip_quan_tri(req)?;
    let cfg = &state.cau_hinh.xac_thuc_web;
    let ip = ip_khach(state, req);
    let (bam_khoa, co_bearer) = gioi_han::bam_khoa_thu(req.headers());
    giu(&state.xac_thuc_web.gioi_han).ip_kiem(cfg, ip, &bam_khoa, co_bearer)?;
    if req.headers().contains_key(header::AUTHORIZATION) {
        match bang_bearer(state, req) {
            Ok(LoaiNguoiGoi::QuanTri) => {
                giu(&state.xac_thuc_web.gioi_han).ip_dung(cfg, ip, &bam_khoa, co_bearer);
                return Ok(None);
            }
            Ok(LoaiNguoiGoi::Khach) => return Err(LoiApi::cam_truy_cap()),
            Err(loi) => {
                if loi.ma == 401 {
                    giu(&state.xac_thuc_web.gioi_han).ip_sai(cfg, ip, &bam_khoa);
                }
                return Err(loi);
            }
        }
    }
    match kiem_phien(state, req, true) {
        Ok((_, p)) => Ok(Some(p)),
        Err(loi) => {
            if loi.ma == 401 {
                giu(&state.xac_thuc_web.gioi_han).ip_sai(cfg, ip, &bam_khoa);
            }
            Err(loi)
        }
    }
}

pub fn can_quan_tri(state: &AppState, req: &Request) -> Result<(), LoiApi> {
    chan_khach(state, req)?;
    phien_quan_tri(state, req).map(|_| ())
}

pub(crate) fn kiem_step_up(state: &AppState, phien: &Option<PhienWeb>) -> Result<(), LoiApi> {
    if phien
        .as_ref()
        .is_some_and(|p| !p.da_xac_nhan_lai(state.kho_web.stepup_cua_so_giay()))
    {
        return Err(LoiApi::new(403, "Thao tác quản trị yêu cầu xác nhận lại.",
            Some("permission_error"), Some("step_up_required")));
    }
    Ok(())
}

fn khoa_quan_tri(state: &AppState, thu: &str) -> Result<bool, LoiApi> {
    let khoa = state.kho_xac_thuc.lay_admin_key(&state.cau_hinh, state.bo_giai_ma.as_ref())
        .map_err(|_| loi(500, "Lỗi cấu hình khoá quản trị trên máy chủ.", "admin_key_unreadable"))?;
    Ok(khoa.is_some_and(|khoa| so_bang_thoi_gian_hang(thu.as_bytes(), khoa.as_bytes())))
}

fn dat_phien(state: &AppState, nd: &NguoiDung, https: bool) -> Result<Response, LoiApi> {
    let (phien, token) = state.kho_web.tao_phien_cho_nguoi_dung(nd)?.ok_or_else(loi_dang_nhap)?;
    let mut tra = json_tra(json!({"ok": true, "csrf": phien.csrf, "nguoi_dung": nd.sach()}));
    let secure = if https { "; Secure" } else { "" };
    let cookie = format!("{}={token}; HttpOnly; Path=/; SameSite=Strict{secure}", ten_cookie(https));
    let mut cookie = HeaderValue::from_str(&cookie)
        .map_err(|_| loi(500, "Không thể đặt cookie phiên.", "invalid_session"))?;
    cookie.set_sensitive(true);
    tra.headers_mut().insert(header::SET_COOKIE, cookie);
    Ok(tra)
}

fn loi_dang_nhap() -> LoiApi {
    LoiApi::new(401, "Sai tên đăng nhập hoặc mật khẩu.",
        Some("invalid_request_error"), Some("invalid_credentials"))
}

fn loi_ve() -> LoiApi {
    loi(401, "Vé xác thực không hợp lệ hoặc đã hết hạn.", "ve_khong_hop_le")
}

async fn thiet_lap(state: &AppState, req: Request) -> Result<Response, LoiApi> {
    let cfg = &state.cau_hinh.xac_thuc_web;
    cfg.kiem_ip_quan_tri(&req)?;
    let ip = ip_khach(state, &req);
    let https = xac_dinh_https(state, &req)?;
    let (bam_khoa, co_bearer) = gioi_han::bam_khoa_thu(req.headers());
    giu(&state.xac_thuc_web.gioi_han).ip_kiem(cfg, ip, &bam_khoa, co_bearer)?;
    state.kho_web.nguoi_dung()?;
    state.kho_web.kiem_tra_kho_phien()?;
    if state.kho_web.co_admin() {
        return Err(loi(409, "Hệ thống đã có tài khoản quản trị viên. Không thể thiết lập lại.", "already_setup"));
    }
    kiem_json(&req)?;
    let than = doc_than(state, req).await?;
    let ma = chuoi_tuy_chon_str(&than, "ma_thiet_lap")?.trim();
    let ten = chuoi_tuy_chon_str(&than, "ten_dang_nhap")?;
    if ten.trim().is_empty() {
        return Err(loi(400, "Thiếu trường «ten_dang_nhap».", "invalid_value"));
    }
    let mat_khau = chuoi_tuy_chon_str(&than, "mat_khau")?;
    if mat_khau.trim().is_empty() {
        return Err(loi(400, "Thiếu trường «mat_khau».", "invalid_value"));
    }
    let ma_luu = state.kho_web.doc_ma_thiet_lap()?;
    if ma.is_empty() || (!ma_luu.is_some_and(|m| so_bang_thoi_gian_hang(m.as_bytes(), ma.as_bytes()))
        && !khoa_quan_tri(state, ma)?)
    {
        giu(&state.xac_thuc_web.gioi_han).ip_sai(cfg, ip, &bam_khoa);
        return Err(loi(401, "Mã thiết lập không chính xác.", "invalid_setup_code"));
    }
    let ten = kho_web::kiem_ten_dang_nhap(ten)?;
    kho_web::kiem_mat_khau_moi(mat_khau, &ten)?;
    let bam = state.kho_web.bam_mat_khau(mat_khau.to_owned()).await?;
    let _ghi = giu(&state.xac_thuc_web.ghi);
    state.kho_web.kiem_tra_kho_phien()?;
    let nd = NguoiDung::moi(ten, "admin".into(), bam, vec!["*".into()]);
    state.kho_web.tao_nguoi_dung(nd.clone(), true)?;
    state.kho_xac_thuc.xoa_cache_khoa_khach_va_nguoi_dung();
    // Tài khoản đã ghi: lỗi dọn mã/cấp phiên không được báo như thiết lập thất bại chung,
    // vì thử lại sẽ nhận 409. Nói rõ đã tạo và hướng dẫn đăng nhập.
    let da_tao = || loi(500,
        "Tài khoản quản trị đã được tạo nhưng chưa hoàn tất thiết lập. Hãy đăng nhập bằng tên và mật khẩu vừa tạo.",
        "admin_created_login_required");
    state.kho_web.xoa_ma_thiet_lap().map_err(|_| da_tao())?;
    dat_phien(state, &nd, https).map_err(|_| da_tao())
}

async fn dang_nhap(state: &AppState, req: Request) -> Result<Response, LoiApi> {
    let cfg = &state.cau_hinh.xac_thuc_web;
    let ip = ip_khach(state, &req);
    let https = xac_dinh_https(state, &req)?;
    let ua = header_chuoi(req.headers(), "user-agent").to_owned();
    let (bam_khoa, co_bearer) = gioi_han::bam_khoa_thu(req.headers());
    giu(&state.xac_thuc_web.gioi_han).ip_kiem(cfg, ip, &bam_khoa, co_bearer)?;
    state.kho_web.kiem_tra_kho_phien()?;
    kiem_json(&req)?;
    // Giữ metadata cần cho cổng IP sau khi mật khẩu đúng mà không giữ thân yêu cầu.
    let qua_cong_ip = cfg.kiem_ip_quan_tri(&req);
    let than = doc_than(state, req).await?;
    let ten_tho = chuoi(&than, "ten_dang_nhap");
    let ten = kho_web::kiem_ten_dang_nhap(ten_tho).ok();
    let mat_khau = chuoi(&than, "mat_khau");
    let mut dem_ten = false;
    let mut ten_da_tra: Option<String> = None;
    let nd = if let Some(ten) = ten.as_deref()
        && !mat_khau.is_empty() && !giu(&state.xac_thuc_web.gioi_han).ten_khoa(ip, ten)
    {
        // Lỗi kho tài khoản là lỗi máy chủ, không phải sai mật khẩu:
        // truyền lên, không tính lần sai cho IP/tên.
        let kq = state.kho_web.tim_ten(ten)?;
        dem_ten = true;
        ten_da_tra = kq.as_ref().map(|nd| nd.ten_dang_nhap.clone());
        kq.filter(|nd| nd.bat)
    } else { None };
    let bam = nd.as_ref().map(|nd| nd.bam_mat_khau.clone());
    let dung = state.kho_web.kiem_mat_khau(mat_khau.to_owned(), bam).await?;
    let Some(nd) = nd.filter(|_| dung) else {
        let mut han = giu(&state.xac_thuc_web.gioi_han);
        if dem_ten && let Some(ten) = ten.as_deref() {
            han.ten_sai(cfg, ip, ten);
        }
        han.ip_sai(cfg, ip, &bam_khoa);
        drop(han);
        ghi_canh_bao_dang_nhap_that_bai(state, ten_da_tra.as_deref(), false);
        return Err(loi_dang_nhap());
    };
    let _ghi = giu(&state.xac_thuc_web.ghi);
    let nd = state.kho_web.tim_id(&nd.id)?.filter(|m| m.bat && m.bam_mat_khau == nd.bam_mat_khau)
        .ok_or_else(loi_dang_nhap)?;
    if nd.vai == "admin" && qua_cong_ip.is_err() {
        // Ngoài cổng IP quản trị: trả cùng lỗi đăng nhập chung và ghi lần sai
        // như sai mật khẩu, tránh lộ mật khẩu đúng qua lỗi cổng riêng.
        drop(_ghi);
        let mut han = giu(&state.xac_thuc_web.gioi_han);
        han.ten_sai(cfg, ip, &nd.ten_dang_nhap);
        han.ip_sai(cfg, ip, &bam_khoa);
        drop(han);
        ghi_canh_bao_dang_nhap_that_bai(state, Some(nd.ten_dang_nhap.as_str()), false);
        return Err(loi_dang_nhap());
    }
    if state.kho_web.trang_thai_2fa(&nd.id)?.0 {
        if ip.ip.is_none() {
            return Err(loi(503,
                "Không xác định được địa chỉ IP khách nên chưa cấp vé xác thực hai bước. Kiểm tra cấu hình proxy rồi thử lại.",
                "client_ip_unknown"));
        }
        let Some(ve) = giu(&state.xac_thuc_web.ve_2fa).tao(&nd.id, ip) else {
            return Err(loi(429,
                "Quá nhiều vé xác thực hai bước đang chờ. Thử lại sau.",
                "rate_limit_exceeded"));
        };
        return Ok((axum::http::StatusCode::UNAUTHORIZED, Json(json!({
            "error": {"message": "Cần mã xác thực hai bước (2FA).", "type": "authentication_error",
                "code": "can_ma_2fa", "ve": ve},
            "ve": ve,
        }))).into_response());
    }
    let so_that_bai = giu(&state.xac_thuc_web.gioi_han).ten_dung(cfg, ip, &nd.ten_dang_nhap);
    let tra = dat_phien(state, &nd, https)?;
    drop(_ghi);
    ghi_canh_bao_dang_nhap_thanh_cong(state, &nd.ten_dang_nhap, ip, &ua, so_that_bai, false);
    Ok(tra)
}

/// Xác minh bằng chứng tươi cho phiên web quản trị (từ chối Bearer admin).
/// Dùng cho các thao tác tiết lộ bí mật nhạy cảm như `POST /api/trinh-duyet/mat-khau-vnc/hien`.
///
/// Toàn bộ thao tác đọc `req: &Request` (`!Sync` do `axum::body::Body`) được thực hiện đồng bộ
/// trước khi dựng `async move`, bảo đảm `Future` trả về luôn `Send`.
pub(crate) fn xac_thuc_bang_chung_tuoi_web<'a>(
    state: &'a AppState,
    req: &Request,
    than: &Than,
) -> impl std::future::Future<Output = Result<NguoiDung, LoiApi>> + Send + use<'a> {
    let chuan_bi: Result<Result<(NguoiDung, DiaChiKhach, String, String), NguoiDung>, LoiApi> = (|| {
        let (nd, _) = kiem_phien(state, req, true)?;
        let ip = ip_khach(state, req);
        let bat_2fa = state.kho_web.trang_thai_2fa(&nd.id)?.0;
        if bat_2fa {
            let ma = chuoi_tuy_chon_str(than, "ma_2fa")?.trim();
            if ma.is_empty() {
                return Err(loi(
                    401_u16,
                    "Tài khoản đã bật 2FA: cần cung cấp «ma_2fa» tươi để thực hiện thao tác này.",
                    "can_ma_2fa",
                ));
            }
            if !kiem_ma_2fa(state, ip, &nd.id, ma)? {
                return Err(loi(
                    401_u16,
                    "Mã xác thực hai bước không chính xác.",
                    "invalid_totp",
                ));
            }
            return Ok(Err(nd));
        }

        let mk = chuoi_tuy_chon_str(than, "mat_khau")?;
        if mk.is_empty() {
            return Err(loi(
                401_u16,
                "Cần nhập mật khẩu quản trị viên để thực hiện thao tác này.",
                "invalid_credentials",
            ));
        }
        let (bam_khoa, _) = gioi_han::bam_khoa_thu(req.headers());
        Ok(Ok((nd, ip, mk.to_owned(), bam_khoa)))
    })();

    async move {
        let (nd, ip, mk, bam_khoa) = match chuan_bi {
            Ok(Ok(v)) => v,
            Ok(Err(nd_2fa)) => return Ok(nd_2fa),
            Err(e) => return Err(e),
        };
        let cfg = &state.cau_hinh.xac_thuc_web;
        if let Err(e) = tu_phuc_vu::kiem_mat_khau(state, &nd, &mk, ip, || {
            loi(
                401_u16,
                "Mật khẩu quản trị viên không chính xác.",
                "invalid_credentials",
            )
        })
        .await
        {
            giu(&state.xac_thuc_web.gioi_han).ip_sai(cfg, ip, &bam_khoa);
            return Err(e);
        }
        let _ = giu(&state.xac_thuc_web.gioi_han).ten_dung(cfg, ip, &nd.ten_dang_nhap);
        Ok(nd)
    }
}

pub(crate) fn kiem_ma_2fa(state: &AppState, ip: DiaChiKhach, id: &str, ma: &str) -> Result<bool, LoiApi> {
    giu(&state.xac_thuc_web.gioi_han).hai_buoc_kiem(ip, id)?;
    let dung = state.kho_web.xac_thuc_ma_2fa(id, ma)?;
    if !dung {
        giu(&state.xac_thuc_web.gioi_han).hai_buoc_sai(&state.cau_hinh.xac_thuc_web, ip, id);
    }
    Ok(dung)
}

async fn dang_nhap_2fa(state: &AppState, req: Request) -> Result<Response, LoiApi> {
    let cfg = &state.cau_hinh.xac_thuc_web;
    let ip = ip_khach(state, &req);
    let https = xac_dinh_https(state, &req)?;
    let ua = header_chuoi(req.headers(), "user-agent").to_owned();
    let (bam_khoa, co_bearer) = gioi_han::bam_khoa_thu(req.headers());
    let qua_cong_ip = cfg.kiem_ip_quan_tri(&req);
    giu(&state.xac_thuc_web.gioi_han).ip_kiem(cfg, ip, &bam_khoa, co_bearer)?;
    kiem_json(&req)?;
    let than = doc_than(state, req).await?;
    let ve = chuoi_tuy_chon_str(&than, "ve")?;
    let ma = chuoi_tuy_chon_str(&than, "ma")?;
    if ve.is_empty() {
        return Err(loi_ve());
    }
    if ma.trim().is_empty() {
        // Kiểm vé nhưng không tiêu vé khi chưa nhập mã.
        if !giu(&state.xac_thuc_web.ve_2fa).con_hop_le(ve, ip) {
            giu(&state.xac_thuc_web.gioi_han).ip_sai(cfg, ip, &bam_khoa);
            return Err(loi_ve());
        }
        return Err(loi(401, "Cần nhập mã xác thực hai bước (2FA).", "can_ma_2fa"));
    }
    let _ghi = giu(&state.xac_thuc_web.ghi);
    let id_opt = giu(&state.xac_thuc_web.ve_2fa).dung(ve, ip);
    let Some(id) = id_opt else {
        drop(_ghi);
        giu(&state.xac_thuc_web.gioi_han).ip_sai(cfg, ip, &bam_khoa);
        return Err(loi_ve());
    };
    let nd = state.kho_web.tim_id(&id)?.filter(|m| m.bat).ok_or_else(loi_ve)?;
    if nd.vai == "admin" { qua_cong_ip?; }
    state.kho_web.kiem_tra_kho_phien()?;
    if !kiem_ma_2fa(state, ip, &id, ma)? {
        drop(_ghi);
        let mut han = giu(&state.xac_thuc_web.gioi_han);
        han.ten_sai(cfg, ip, &nd.ten_dang_nhap);
        han.ip_sai(cfg, ip, &bam_khoa);
        drop(han);
        ghi_canh_bao_dang_nhap_that_bai(state, Some(nd.ten_dang_nhap.as_str()), true);
        return Err(loi(401, "Mã xác thực hai bước không chính xác.", "invalid_totp"));
    }
    let so_that_bai = giu(&state.xac_thuc_web.gioi_han).ten_dung(cfg, ip, &nd.ten_dang_nhap);
    let tra = dat_phien(state, &nd, https)?;
    drop(_ghi);
    ghi_canh_bao_dang_nhap_thanh_cong(state, &nd.ten_dang_nhap, ip, &ua, so_that_bai, true);
    Ok(tra)
}

fn dang_xuat(state: &AppState, req: &Request) -> Result<Response, LoiApi> {
    let _ghi = giu(&state.xac_thuc_web.ghi);
    let (_, phien) = kiem_phien(state, req, false)?;
    state.kho_web.thu_hoi_phien(&phien.bam)?;
    state.api_trinh_duyet.thu_hoi_theo_nguoi_dung(&phien.nguoi_dung_id);
    let mut tra = json_tra(json!({"ok": true}));
    for cookie in [
        "__Host-w2a_phien=; Max-Age=0; HttpOnly; Path=/; SameSite=Strict; Secure",
        "w2a_phien=; Max-Age=0; HttpOnly; Path=/; SameSite=Strict",
    ] {
        tra.headers_mut().append(header::SET_COOKIE, HeaderValue::from_static(cookie));
    }
    Ok(tra)
}

async fn bo_chan(state: &AppState, req: Request) -> Result<Response, LoiApi> {
    can_quan_tri(state, &req)?;
    let than = doc_than(state, req).await?;
    let loai = chuoi_tuy_chon_str(&than, "loai")?;
    let gia_tri = match loai {
        "tai_khoan" => {
            let ten = chuoi_tuy_chon_str(&than, "ten")?;
            if ten.trim().is_empty() {
                return Err(loi(400, "Cần tên tài khoản cần bỏ chặn.", "invalid_input"));
            }
            ten
        }
        "ip" => {
            let ip = chuoi_tuy_chon_str(&than, "ip")?;
            if ip.trim().is_empty() {
                return Err(loi(400, "Cần địa chỉ IP cần bỏ chặn.", "invalid_input"));
            }
            ip
        }
        "tat_ca" => "",
        _ => return Err(loi(400, "«loai» phải là tai_khoan, ip hoặc tat_ca.", "invalid_input")),
    };
    let so = giu(&state.xac_thuc_web.gioi_han).bo_chan(loai, gia_tri.trim());
    tracing::info!(da_bo = so, "Quản trị bỏ chặn đăng nhập");
    Ok(json_tra(json!({"ok": true, "da_bo": so})))
}

#[cfg(test)]
mod kiem_thu {
    use super::*;

    #[test]
    fn ve_hai_buoc_het_han_gan_ip_va_chi_dung_mot_lan() {
        {
            let khong_co_ip = DiaChiKhach { ip: None, vong_lap_truc_tiep: false };
            let mut kho = KhoVe::default();
            let ve = kho_web::sinh_token();
            let bam = kho_web::bam_sha256(ve.as_bytes());
            kho.thu_tu.push_back(bam.clone());
            kho.ve.insert(bam, Ve {
                nguoi_dung_id: "nd_mau".to_owned(),
                ip: None,
                het_han: Instant::now() + Duration::from_secs(300),
            });
            assert!(kho.dung(&ve, khong_co_ip).is_none());
            assert!(kho.tao("nd_mau", khong_co_ip).is_none());
        }
        let mut kho = KhoVe::default();
        let ip = DiaChiKhach { ip: Some(std::net::Ipv4Addr::LOCALHOST.into()), vong_lap_truc_tiep: true };
        let het_han = kho.tao("nd_mau", ip).unwrap();
        let bam = kho_web::bam_sha256(het_han.as_bytes());
        kho.ve.get_mut(&bam).unwrap().het_han = Instant::now();
        assert!(kho.dung(&het_han, ip).is_none());

        let sai_ip = kho.tao("nd_mau", ip).unwrap();
        let khong_co_ip = DiaChiKhach { ip: None, vong_lap_truc_tiep: false };
        assert!(kho.dung(&sai_ip, khong_co_ip).is_none());
        assert!(kho.dung(&sai_ip, ip).is_none());

        // Không xác định được IP thì không cấp vé (vé cấp ra không dùng được).
        assert!(kho.tao("nd_mau", khong_co_ip).is_none());

        let mot_lan = kho.tao("nd_mau", ip).unwrap();
        assert_eq!(kho.dung(&mot_lan, ip).as_deref(), Some("nd_mau"));
        assert!(kho.dung(&mot_lan, ip).is_none());
    }

    #[test]
    fn ve_hai_buoc_tran_theo_tai_khoan_khong_xoa_ve_nguoi_khac() {
        let ip = DiaChiKhach { ip: Some(std::net::Ipv4Addr::LOCALHOST.into()), vong_lap_truc_tiep: true };
        let mut kho = KhoVe::default();
        let dau = kho.tao("nd_a", ip).unwrap();
        for _ in 0..TOI_DA_VE_2FA_MOI_NGUOI {
            kho.tao("nd_a", ip).unwrap();
        }
        assert_eq!(
            kho.ve.values().filter(|v| v.nguoi_dung_id == "nd_a").count(),
            TOI_DA_VE_2FA_MOI_NGUOI
        );
        assert!(kho.dung(&dau, ip).is_none(), "vé cũ nhất của chính tài khoản bị thay");

        // Kho đầy vé còn hạn của người khác: từ chối cấp mới, không xoá vé của họ.
        let mut day = KhoVe::default();
        let ve_dau = day.tao("nd_dau", ip).unwrap();
        for i in 1..TOI_DA_VE_2FA {
            day.tao(&format!("nd_{i}"), ip).unwrap();
        }
        assert!(day.tao("nd_moi", ip).is_none());
        assert_eq!(day.dung(&ve_dau, ip).as_deref(), Some("nd_dau"));
    }
}
