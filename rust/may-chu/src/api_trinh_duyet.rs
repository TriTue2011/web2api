//! Các tuyến quản trị `/api/trinh-duyet/*` (tương thích `app/novnc.py`).
//!
//! Toàn bộ 14 tuyến bắt buộc xác thực quản trị (`chan_khach` + `phien_quan_tri`) và
//! trả tiêu đề `Cache-Control: no-store`. Các thao tác nhạy cảm (đặt mật khẩu VNC,
//! bật/tắt màn hình xem, mở xem và xin vé cho hồ sơ `chi_xem`) yêu cầu step-up;
//! riêng hiển thị lại mật khẩu VNC bắt buộc phiên web quản trị kèm bằng chứng tươi.

mod novnc;

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::net::{IpAddr, SocketAddr};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use axum::Router;
use axum::extract::{Path, Request, State};
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, post, put};
use base64::Engine as _;
use chon_model_rs::thuan::id_hop_le;
use rand::{RngCore, rngs::OsRng};
use serde_json::{Map, Value, json};
use tokio::sync::watch;
use zeroize::Zeroizing;

use crate::AppState;
use crate::gemini_web::khoi_phuc::doc_cau_hinh_may_dang_nhap;
use crate::gemini_web::luong_moi::tach_tat_ca_cookie;
use crate::kho::{doc_manifest_nhom_va_loai_module, nap_snapshot_va_model};
use crate::kho_web::{bam_sha256, sinh_token};
use crate::loi::LoiApi;
use crate::module_rust::trong_mang_nha;
use crate::module_rust::vnc_xa::{HoSoMo, LoiTrinhDuyet, VncXa};
use crate::ssrf::kiem_va_phan_giai_url;
use crate::thoi_gian::{ghi_iso_utc_secs, unix_now_secs};
use crate::xac_thuc_web::{
    chan_khach, doc_than, doc_than_giu, doc_than_tuy_chon, ghi_nhat_ky, json_tra, kiem_step_up,
    loi, nguoi_thuc_hien_tu_phien, phien_quan_tri, xac_thuc_bang_chung_tuoi_web,
};

const TOI_DA_VE: usize = 10_000_usize;
const THOI_HAN_VE_GIAY: i64 = 60_i64;
const THOI_HAN_PHIEN_GIAY: i64 = 8_i64 * 3_600_i64;
const GIOI_HAN_VNC_SO_LAN: usize = 10_usize;
const GIOI_HAN_VNC_CUA_SO: Duration = Duration::from_secs(60_u64);
const TRAN_PHAN_HOI_JSON: usize = 256_usize * 1024_usize;
const TRAN_ANH_MAN_HINH: usize = 1_536_usize * 1024_usize;
const TRAN_TEN_WORKSPACE: usize = 100_usize;
const TRAN_URL_BAT_DAU: usize = 2_048_usize;
const CONG_NOVNC_MAC_DINH: u16 = 6080_u16;
pub(crate) const MAY_DANG_NHAP_ID: &str = "may-dang-nhap";

/// Địa chỉ noVNC: khai riêng thì dùng nguyên giao thức đã khai; không
/// khai thì suy máy từ `base_url` nhưng dùng http cho cổng 6080 nội bộ,
/// vì API đăng nhập có thể đi qua cổng ngoài HTTPS còn websockify ở
/// cổng 6080 chỉ nói HTTP.
fn dich_novnc(khai_rieng: Option<&str>, host_url: &str) -> String {
    match khai_rieng.map(str::trim).filter(|s| !s.is_empty()) {
        Some(u) => u.trim_end_matches('/').to_owned(),
        None => format!("http://{host_url}:{CONG_NOVNC_MAC_DINH}"),
    }
}

#[cfg(test)]
mod kiem_dich_novnc {
    use super::dich_novnc;

    #[test]
    fn khai_rieng_giu_nguyen_giao_thuc_da_khai() {
        assert_eq!(
            dich_novnc(Some("https://may-nha:6080"), "may-nha"),
            "https://may-nha:6080"
        );
        assert_eq!(
            dich_novnc(Some("http://may-nha:6080/"), "may-nha"),
            "http://may-nha:6080"
        );
    }

    #[test]
    fn khong_khai_dung_http_cong_6080_noi_bo() {
        // base_url là HTTPS qua cổng ngoài cũng không kéo theo cổng 6080.
        assert_eq!(dich_novnc(None, "may-nha"), "http://may-nha:6080");
        assert_eq!(dich_novnc(Some("  "), "[::1]"), "http://[::1]:6080");
    }
}
/// Chỉ hồ sơ Firefox đọc lại được cookie sau khi đóng.
const LOAI_MAC_DINH: &str = "firefox";
const TRAN_COOKIE: usize = 64 * 1024;
/// Trường của một hồ sơ được trả ra ngoài; dịch vụ thêm gì khác thì bỏ.
const TRUONG_HO_SO: [&str; 7] = ["ho_so", "ten", "loai", "trang_thai", "dang_mo", "thu_cong", "luc_mo"];

#[derive(Debug, Clone)]
struct VeNoVnc {
    module: String,
    ho_so: String,
    het_han: i64,
    nguoi_dung_id: Option<String>,
}

#[derive(Debug)]
struct PhienNoVnc {
    module: String,
    ho_so: String,
    het_han: i64,
    nguoi_dung_id: Option<String>,
    /// Bị bỏ cùng phiên: gỡ phiên khỏi sổ bằng đường nào thì màn hình đang mở của phiên đó cũng đứt.
    con_song: watch::Sender<()>,
}

/// Số màn hình mở cùng lúc cho một hồ sơ.
const TRAN_PHIEN_MOI_HO_SO: usize = 4;

enum KetQuaDoiVe {
    Duoc { phien: String, module: String, ho_so: String },
    /// Chạm trần số phiên; vé chưa bị tiêu.
    DuPhien { module: String, ho_so: String },
    Sai,
}

struct PhienMo {
    dich: HoSoGhim,
    het_han: i64,
    con_song: watch::Receiver<()>,
}

#[derive(Debug, Clone)]
#[allow(dead_code)]
struct HoSoGhim {
    scheme: String,
    host: String,
    port: u16,
    duong: String,
    ip: IpAddr,
    host_hdr: String,
    /// `Authorization` riêng của màn hình này; đã đánh dấu nhạy cảm nên in ra cũng không thấy giá trị.
    auth: Option<HeaderValue>,
    loai: String,
    chi_xem: bool,
    luc_mo: String,
}

#[derive(Default)]
struct NoiBoTrinhDuyet {
    ve: HashMap<String, VeNoVnc>,
    phien: HashMap<String, PhienNoVnc>,
    ho_so: HashMap<(String, String), HoSoGhim>,
    gioi_han_vnc: HashMap<String, VecDeque<Instant>>,
}

/// Trạng thái bộ nhớ cho vé, phiên, hồ sơ đã ghim và giới hạn tần suất VNC.
#[derive(Default)]
pub struct TrangThaiTrinhDuyet {
    noi_bo: Mutex<NoiBoTrinhDuyet>,
}

fn giu<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

impl TrangThaiTrinhDuyet {
    /// Thu hồi toàn bộ vé và phiên noVNC gắn với người dùng (và vé/phiên không gắn người dùng).
    pub fn thu_hoi_theo_nguoi_dung(&self, nguoi_dung_id: &str) {
        let id = nguoi_dung_id.trim();
        if id.is_empty() {
            return;
        }
        let mut st = giu(&self.noi_bo);
        st.ve
            .retain(|_, v| v.nguoi_dung_id.as_deref().is_some_and(|u| u != id));
        st.phien
            .retain(|_, p| p.nguoi_dung_id.as_deref().is_some_and(|u| u != id));
    }

    fn kiem_gioi_han_vnc(&self, nguoi_goi: &str) -> Result<(), LoiApi> {
        let now = Instant::now();
        let mut st = giu(&self.noi_bo);
        if st.gioi_han_vnc.len() > 1_000_usize {
            st.gioi_han_vnc.retain(|_, q| {
                q.back()
                    .is_some_and(|cuoi| now.duration_since(*cuoi) < GIOI_HAN_VNC_CUA_SO)
            });
        }
        let ds = st.gioi_han_vnc.entry(nguoi_goi.to_owned()).or_default();
        while let Some(dau) = ds.front() {
            if now.duration_since(*dau) >= GIOI_HAN_VNC_CUA_SO {
                ds.pop_front();
            } else {
                break;
            }
        }
        if ds.len() >= GIOI_HAN_VNC_SO_LAN {
            return Err(LoiApi::new(
                429_u16,
                "Đặt mật khẩu xem trình duyệt quá nhiều lần — thử lại sau một phút.",
                Some("rate_limit_error"),
                None,
            ));
        }
        ds.push_back(now);
        Ok(())
    }

    fn don_het_han(st: &mut NoiBoTrinhDuyet, now: i64) {
        st.ve.retain(|_, v| v.het_han >= now);
        st.phien.retain(|_, p| p.het_han >= now);
    }

    fn cap_ve(&self, module: &str, ho_so: &str, nguoi_dung_id: Option<String>) -> String {
        let ve = sinh_token();
        let bam = bam_sha256(ve.as_bytes());
        let now = unix_now_secs();
        let mut st = giu(&self.noi_bo);
        Self::don_het_han(&mut st, now);
        while st.ve.len() >= TOI_DA_VE {
            if let Some(cu_nhat) = st
                .ve
                .iter()
                .min_by_key(|(_, v)| v.het_han)
                .map(|(k, _)| k.clone())
            {
                st.ve.remove(&cu_nhat);
            } else {
                break;
            }
        }
        st.ve.insert(
            bam,
            VeNoVnc {
                module: module.to_owned(),
                ho_so: ho_so.to_owned(),
                het_han: now.saturating_add(THOI_HAN_VE_GIAY),
                nguoi_dung_id,
            },
        );
        ve
    }

    fn thay_ho_so_xem(
        &self,
        module: &str,
        ho_so_moi: &str,
        ghim: HoSoGhim,
        nguoi_dung_id: Option<String>,
    ) -> String {
        let ve = sinh_token();
        let bam = bam_sha256(ve.as_bytes());
        let now = unix_now_secs();
        let mut st = giu(&self.noi_bo);
        Self::don_het_han(&mut st, now);

        let cac_cu: Vec<String> = st
            .ho_so
            .iter()
            .filter_map(|((m, hs), v)| {
                if m == module && v.chi_xem {
                    Some(hs.clone())
                } else {
                    None
                }
            })
            .collect();
        for hs_cu in cac_cu {
            st.ve.retain(|_, v| !(v.module == module && v.ho_so == hs_cu));
            st.phien
                .retain(|_, p| !(p.module == module && p.ho_so == hs_cu));
            st.ho_so.remove(&(module.to_owned(), hs_cu));
        }

        st.ho_so
            .insert((module.to_owned(), ho_so_moi.to_owned()), ghim);

        while st.ve.len() >= TOI_DA_VE {
            if let Some(cu_nhat) = st
                .ve
                .iter()
                .min_by_key(|(_, v)| v.het_han)
                .map(|(k, _)| k.clone())
            {
                st.ve.remove(&cu_nhat);
            } else {
                break;
            }
        }
        st.ve.insert(
            bam,
            VeNoVnc {
                module: module.to_owned(),
                ho_so: ho_so_moi.to_owned(),
                het_han: now.saturating_add(THOI_HAN_VE_GIAY),
                nguoi_dung_id,
            },
        );
        ve
    }

    /// Ghi hồ sơ vừa mở. Màn hình đổi địa chỉ thì vé và phiên cũ bị thu hồi: phiên đang xem không bao giờ nhảy sang nơi khác.
    fn ghi_ho_so_mo(&self, module: &str, ho_so: &str, ghim: HoSoGhim) {
        let mut st = giu(&self.noi_bo);
        let khoa = (module.to_owned(), ho_so.to_owned());
        if st.ho_so.get(&khoa).is_some_and(|c| (&c.scheme, &c.host, c.port, c.ip) != (&ghim.scheme, &ghim.host, ghim.port, ghim.ip)) {
            st.ve.retain(|_, v| !(v.module == module && v.ho_so == ho_so));
            st.phien.retain(|_, p| !(p.module == module && p.ho_so == ho_so));
        }
        st.ho_so.insert(khoa, ghim);
    }

    /// Nguyên tử: kiểm vé, kiểm trần, tiêu vé và tạo phiên trong một lần giữ khoá.
    fn doi_ve(&self, ve: &str, tran: usize) -> KetQuaDoiVe {
        let bam = bam_sha256(ve.as_bytes());
        let now = unix_now_secs();
        let mut st = giu(&self.noi_bo);
        Self::don_het_han(&mut st, now);
        let Some(v) = st.ve.get(&bam).cloned() else { return KetQuaDoiVe::Sai };
        if !st.ho_so.contains_key(&(v.module.clone(), v.ho_so.clone())) {
            st.ve.remove(&bam);
            return KetQuaDoiVe::Sai;
        }
        let cung = st.phien.values().filter(|p| p.module == v.module && p.ho_so == v.ho_so).count();
        if cung >= TRAN_PHIEN_MOI_HO_SO || st.phien.len() >= tran {
            return KetQuaDoiVe::DuPhien { module: v.module, ho_so: v.ho_so };
        }
        st.ve.remove(&bam);
        let phien = sinh_token();
        st.phien.insert(
            bam_sha256(phien.as_bytes()),
            PhienNoVnc {
                module: v.module.clone(),
                ho_so: v.ho_so.clone(),
                het_han: now.saturating_add(THOI_HAN_PHIEN_GIAY),
                nguoi_dung_id: v.nguoi_dung_id,
                con_song: watch::Sender::new(()),
            },
        );
        KetQuaDoiVe::Duoc { phien, module: v.module, ho_so: v.ho_so }
    }

    fn phien_mo(&self, bam_phien: &str) -> Option<PhienMo> {
        let mut st = giu(&self.noi_bo);
        Self::don_het_han(&mut st, unix_now_secs());
        let p = st.phien.get(bam_phien)?;
        let dich = st.ho_so.get(&(p.module.clone(), p.ho_so.clone()))?.clone();
        Some(PhienMo { dich, het_han: p.het_han, con_song: p.con_song.subscribe() })
    }

    fn tim_ho_so(&self, module: &str, ho_so: &str) -> Option<bool> {
        let st = giu(&self.noi_bo);
        st.ho_so
            .get(&(module.to_owned(), ho_so.to_owned()))
            .map(|hs| hs.chi_xem)
    }

    fn thu_hoi_ho_so(&self, module: &str, ho_so: &str) {
        let mut st = giu(&self.noi_bo);
        st.ve.retain(|_, v| !(v.module == module && v.ho_so == ho_so));
        st.phien
            .retain(|_, p| !(p.module == module && p.ho_so == ho_so));
        st.ho_so.remove(&(module.to_owned(), ho_so.to_owned()));
    }

    /// Module bị gỡ, tắt hay cài lại: mọi màn hình mở qua bản cũ đứt ngay.
    pub(crate) fn thu_hoi_module(&self, module: &str) {
        let mut st = giu(&self.noi_bo);
        st.ve.retain(|_, v| v.module != module);
        st.phien.retain(|_, p| p.module != module);
        st.ho_so.retain(|(m, _), _| m != module);
    }

    fn thu_hoi_tat_ca_phien(&self) -> usize {
        let mut st = giu(&self.noi_bo);
        let so_phien = st.phien.len();
        st.ve.clear();
        st.phien.clear();
        so_phien
    }
}

/// Dựng `Router` cho toàn bộ 14 tuyến `/api/trinh-duyet/*`.
pub fn tao_router() -> Router<AppState> {
    Router::new()
        .merge(novnc::tao_router())
        .route("/api/trinh-duyet/mat-khau-vnc", put(dat_mat_khau_vnc))
        .route(
            "/api/trinh-duyet/mat-khau-vnc/trang-thai",
            get(trang_thai_mat_khau_vnc),
        )
        .route("/api/trinh-duyet/mat-khau-vnc/hien", post(hien_mat_khau_vnc))
        .route("/api/trinh-duyet/man-hinh/bat-tat", post(bat_tat_man_hinh))
        .route(
            "/api/trinh-duyet/man-hinh/trang-thai",
            get(trang_thai_man_hinh),
        )
        .route("/api/trinh-duyet/phien", delete(thu_hoi_het_phien))
        .route(
            "/api/trinh-duyet/{module}",
            get(danh_sach_ho_so).post(tao_workspace),
        )
        .route("/api/trinh-duyet/{module}/mo", post(mo_trinh_duyet))
        .route("/api/trinh-duyet/{module}/xem", post(xem_trinh_duyet))
        .route("/api/trinh-duyet/{module}/man-hinh", get(man_hinh_anh))
        .route("/api/trinh-duyet/{module}/{ho_so}/ve", post(xin_ve))
        .route("/api/trinh-duyet/{module}/{ho_so}/dong", post(dong_trinh_duyet))
        .route(
            "/api/trinh-duyet/{module}/{ho_so}/cookie-sang-module",
            post(cookie_sang_module),
        )
}

fn them_no_store(mut resp: Response) -> Response {
    resp.headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    resp
}

fn loi_khong_co_quan_ly_man_hinh() -> LoiApi {
    LoiApi::new(
        404_u16,
        "Không có module đang chạy hỗ trợ quản lý màn hình xem",
        Some("not_found_error"),
        None,
    )
}

fn loi_khong_tim_thay_module(module: &str) -> LoiApi {
    LoiApi::new(
        404_u16,
        format!("Không tìm thấy module «{module}»"),
        Some("not_found_error"),
        None,
    )
}

fn loi_khong_ho_tro(module: &str, viec: &str) -> LoiApi {
    LoiApi::new(
        501_u16,
        format!("Module «{module}» không hỗ trợ {viec}"),
        Some("not_implemented_error"),
        None,
    )
}

fn loi_module_chua_ho_tro_ho_so(state: &AppState, module: &str, viec: &str) -> LoiApi {
    if module != MAY_DANG_NHAP_ID {
        return if state.module_rust.tim(module).is_some() { loi_khong_ho_tro(module, viec) } else { loi_khong_tim_thay_module(module) };
    }
    match doc_cau_hinh_may_dang_nhap(&state.cau_hinh, state.bo_giai_ma.as_ref()) {
        Ok(Some(_)) => loi_khong_ho_tro(module, viec),
        Ok(None) => loi_khong_tim_thay_module(module),
        Err(_) => {
            tracing::warn!("Không đọc được cấu hình may-dang-nhap");
            LoiApi::new(
                502_u16,
                "Không đọc được cấu hình dịch vụ đăng nhập.",
                Some("server_error"),
                None,
            )
        }
    }
}

fn trinh_duyet_cua(state: &AppState, module: &str, viec: &str) -> Result<Arc<VncXa>, LoiApi> {
    state.module_rust.tim(module).and_then(|m| m.trinh_duyet()).ok_or_else(|| loi_module_chua_ho_tro_ho_so(state, module, viec))
}

fn loi_trinh_duyet(e: LoiTrinhDuyet) -> LoiApi {
    let loai = if e.ma < 500 { "invalid_request_error" } else { "server_error" };
    LoiApi::new(e.ma, e.cau, Some(loai), None)
}

fn ghi_ho_so(state: &AppState, module: &str, ho_so: &str, hanh_dong: &str, dat: bool, chu: &str) {
    let mut them = BTreeMap::new();
    for (k, v) in [("module", module), ("ho_so", ho_so), ("hanh_dong", hanh_dong), ("ket_qua", if dat { "thanh_cong" } else { "that_bai" })] {
        them.insert(k.to_owned(), Value::String(v.to_owned()));
    }
    ghi_nhat_ky(state, "trinh_duyet", if dat { "thong_tin" } else { "loi" }, chu, them);
}

/// Hồ sơ đã đóng có phiên Google không, xét theo cookie nó giữ. `None`: không kiểm được (hồ sơ đang mở, không phải Firefox…).
pub(crate) async fn da_dang_nhap_google(td: &VncXa, ho_so: &str) -> Option<bool> {
    let cookie = td.cookie(ho_so, "google.com").await.ok()?;
    let co = tach_tat_ca_cookie(&cookie);
    Some(["SID", "__Secure-1PSID"].iter().any(|k| co.contains_key(*k)))
}

/// Kiểm và ghim địa chỉ màn hình dịch vụ vừa trả; tách tài khoản trong địa chỉ thành tiêu đề riêng.
async fn ghim_man_hinh(state: &AppState, mo: &HoSoMo) -> Result<HoSoGhim, LoiApi> {
    let hong = || {
        LoiApi::new(502_u16, "Địa chỉ màn hình do dịch vụ trình duyệt trả về không hợp lệ hoặc bị chặn.", Some("server_error"), None)
    };
    let mut u = reqwest::Url::parse(&mo.dich).map_err(|_| hong())?;
    let auth = match (u.username(), u.password()) {
        ("", None) => None,
        // Mã hoá phần trăm nghĩa là có ký tự lạ: dịch vụ chỉ dùng chữ và số.
        (ten, mk) if !ten.contains('%') && !mk.unwrap_or("").contains('%') => {
            let tho = Zeroizing::new(format!("{ten}:{}", mk.unwrap_or("")));
            let tho = Zeroizing::new(format!("Basic {}", base64::engine::general_purpose::STANDARD.encode(tho.as_bytes())));
            let mut v = HeaderValue::from_str(&tho).map_err(|_| hong())?;
            v.set_sensitive(true);
            Some(v)
        }
        _ => return Err(hong()),
    };
    if u.set_username("").is_err() || u.set_password(None).is_err() || u.query().is_some() || u.fragment().is_some() || u.path() != "/" {
        return Err(hong());
    }
    let (url, host, port, ip) = kiem_va_phan_giai_url(u.as_str(), state.cau_hinh.cho_phep_loopback).await.map_err(|_| hong())?;
    if !trong_mang_nha(ip) {
        return Err(hong());
    }
    let host_hdr = if host.contains(':') { format!("[{host}]:{port}") } else { format!("{host}:{port}") };
    Ok(HoSoGhim {
        scheme: url.scheme().to_owned(),
        host,
        port,
        duong: String::new(),
        ip,
        host_hdr,
        auth,
        loai: mo.loai.clone(),
        chi_xem: false,
        luc_mo: ghi_iso_utc_secs(unix_now_secs()),
    })
}

fn kiem_tra_ho_so_id(ho_so: &str) -> Result<(), LoiApi> {
    if (16_usize..=64_usize).contains(&ho_so.len())
        && ho_so
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    {
        return Ok(());
    }
    Err(LoiApi::new(
        400_u16,
        "Mã hồ sơ không hợp lệ (cần 16-64 ký tự hex thường)",
        Some("invalid_request_error"),
        None,
    ))
}

fn sinh_ho_so_id() -> String {
    let mut buf = [0_u8; 12];
    OsRng.fill_bytes(&mut buf);
    let mut ra = String::with_capacity(24_usize);
    for byte in buf {
        use std::fmt::Write as _;
        let _ = write!(ra, "{byte:02x}");
    }
    ra
}

fn kiem_url_bat_dau(url: &str) -> Result<(), LoiApi> {
    if url.is_empty() {
        return Ok(());
    }
    let loi_sai = || {
        LoiApi::new(
            400_u16,
            format!(
                "Trường «url» cần là http(s), có tên máy, không chứa mật khẩu, tối đa {TRAN_URL_BAT_DAU} ký tự"
            ),
            Some("invalid_request_error"),
            None,
        )
    };
    if url.len() > TRAN_URL_BAT_DAU || !url.bytes().all(|b| (b'!'..=b'~').contains(&b)) {
        return Err(loi_sai());
    }
    let parsed = reqwest::Url::parse(url).map_err(|_| loi_sai())?;
    if !matches!(parsed.scheme(), "http" | "https")
        || parsed.host_str().is_none()
        || !parsed.username().is_empty()
        || parsed.password().is_some()
    {
        return Err(loi_sai());
    }
    Ok(())
}

fn kiem_ten_workspace(than: &Map<String, Value>) -> Result<String, LoiApi> {
    let loi_sai = || {
        LoiApi::new(
            400_u16,
            format!("Nhập tên workspace (1–{TRAN_TEN_WORKSPACE} ký tự, không xuống dòng)"),
            Some("invalid_request_error"),
            None,
        )
    };
    let raw = than.get("ten").and_then(Value::as_str).ok_or_else(loi_sai)?;
    let ten = raw.trim();
    if ten.is_empty()
        || ten.chars().count() > TRAN_TEN_WORKSPACE
        || !ten.chars().all(|c| {
            !c.is_control()
                && !matches!(
                    c,
                    '\u{200B}'..='\u{200F}'
                        | '\u{2028}'..='\u{202E}'
                        | '\u{2066}'..='\u{2069}'
                )
        })
    {
        return Err(loi_sai());
    }
    Ok(ten.to_owned())
}

fn loi_dich_vu_thanh_502(status: reqwest::StatusCode, kq: Option<&Value>, mac_dinh: &str) -> LoiApi {
    let msg = match kq.and_then(|v| v.get("ma_loi")).and_then(Value::as_str) {
        Some("sai_khoa_dich_vu") => "Khoá dịch vụ không đúng hoặc hết hạn",
        Some("tinh_nang_tat") => "Tính năng xem trình duyệt đang tắt trên dịch vụ",
        _ if status == reqwest::StatusCode::UNAUTHORIZED => "Khoá dịch vụ không đúng hoặc hết hạn",
        _ => mac_dinh,
    };
    LoiApi::new(502_u16, msg, Some("server_error"), None)
}

async fn doc_than_co_tran(mut resp: reqwest::Response, tran_bytes: usize) -> Result<Vec<u8>, ()> {
    let tran_u64 = u64::try_from(tran_bytes).unwrap_or(u64::MAX);
    if let Some(len) = resp.content_length()
        && len > tran_u64
    {
        return Err(());
    }
    let mut buf = Vec::new();
    while let Some(manh) = resp.chunk().await.map_err(|_| ())? {
        let tong = buf.len().checked_add(manh.len()).ok_or(())?;
        if tong > tran_bytes {
            return Err(());
        }
        buf.extend_from_slice(&manh);
    }
    Ok(buf)
}

async fn doc_va_xay_client_dv(state: &AppState) -> Result<(reqwest::Client, String, Zeroizing<String>), LoiApi> {
    let cfg = doc_cau_hinh_may_dang_nhap(&state.cau_hinh, state.bo_giai_ma.as_ref())
        .map_err(|_| {
            tracing::warn!("Không đọc được cấu hình may-dang-nhap");
            LoiApi::new(
                502_u16,
                "Không đọc được cấu hình dịch vụ đăng nhập.",
                Some("server_error"),
                None,
            )
        })?
        .ok_or_else(loi_khong_co_quan_ly_man_hinh)?;

    let (parsed_url, host, port, resolved_ip) =
        kiem_va_phan_giai_url(&cfg.base_url, state.cau_hinh.cho_phep_loopback)
            .await
            .map_err(|_| {
                tracing::warn!("Địa chỉ dịch vụ may-dang-nhap không hợp lệ hoặc bị chặn SSRF");
                LoiApi::new(
                    502_u16,
                    "Địa chỉ dịch vụ đăng nhập không hợp lệ hoặc bị chặn.",
                    Some("server_error"),
                    None,
                )
            })?;

    if parsed_url.query().is_some()
        || parsed_url.fragment().is_some()
        || !matches!(parsed_url.path(), "" | "/")
    {
        return Err(LoiApi::new(
            502_u16,
            "Địa chỉ dịch vụ đăng nhập không hợp lệ.",
            Some("server_error"),
            None,
        ));
    }

    let base = parsed_url.as_str().trim_end_matches('/').to_owned();
    let mut builder = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(10_u64))
        .timeout(Duration::from_secs(30_u64));
    if host.parse::<IpAddr>().is_err() {
        builder = builder.resolve(&host, SocketAddr::new(resolved_ip, port));
    }
    let client = builder.build().map_err(|_| {
        LoiApi::new(
            502_u16,
            "Không khởi tạo được kết nối tới dịch vụ đăng nhập.",
            Some("server_error"),
            None,
        )
    })?;

    Ok((client, base, Zeroizing::new(cfg.khoa_dich_vu)))
}

async fn goi_dv_json(
    state: &AppState,
    method: reqwest::Method,
    duong: &str,
    than_json: Option<Value>,
    loi_mac_dinh: &str,
) -> Result<Value, LoiApi> {
    let (client, base, khoa_dv) = doc_va_xay_client_dv(state).await?;
    let url = format!("{base}{duong}");
    let auth_header = Zeroizing::new(format!("Bearer {}", khoa_dv.as_str()));
    let mut yc = client
        .request(method, url)
        .header(reqwest::header::AUTHORIZATION, auth_header.as_str());
    if let Some(body) = than_json {
        yc = yc.json(&body);
    }
    let resp = yc.send().await.map_err(|_| {
        tracing::warn!(duong, "Không kết nối được tới dịch vụ may-dang-nhap");
        LoiApi::new(502_u16, loi_mac_dinh, Some("server_error"), None)
    })?;
    let status = resp.status();
    let bytes = doc_than_co_tran(resp, TRAN_PHAN_HOI_JSON)
        .await
        .map_err(|_| LoiApi::new(502_u16, loi_mac_dinh, Some("server_error"), None))?;
    let val: Option<Value> = serde_json::from_slice(&bytes).ok();
    if !status.is_success() {
        return Err(loi_dich_vu_thanh_502(status, val.as_ref(), loi_mac_dinh));
    }
    let Some(kq) = val else {
        return Err(LoiApi::new(502_u16, loi_mac_dinh, Some("server_error"), None));
    };
    if kq.get("ok").and_then(Value::as_bool) != Some(true) {
        return Err(loi_dich_vu_thanh_502(status, Some(&kq), loi_mac_dinh));
    }
    Ok(kq)
}

fn bao_boc(kq: Result<Response, LoiApi>) -> Response {
    let resp = match kq {
        Ok(r) => r,
        Err(e) => e.into_response(),
    };
    them_no_store(resp)
}

async fn dat_mat_khau_vnc(State(state): State<AppState>, req: Request) -> Response {
    bao_boc(xu_ly_dat_mat_khau_vnc(&state, req).await)
}

async fn xu_ly_dat_mat_khau_vnc(state: &AppState, req: Request) -> Result<Response, LoiApi> {
    chan_khach(state, &req)?;
    let phien = phien_quan_tri(state, &req)?;
    kiem_step_up(state, &phien)?;
    let nguoi_goi = nguoi_thuc_hien_tu_phien(&phien);
    state.api_trinh_duyet.kiem_gioi_han_vnc(&nguoi_goi)?;

    let than = doc_than(state, req).await?;
    let mk = match than.get("mat_khau") {
        Some(Value::String(s))
            if (1_usize..=8_usize).contains(&s.len())
                && s.bytes().all(|b| (b'!'..=b'~').contains(&b)) =>
        {
            Zeroizing::new(s.clone())
        }
        _ => {
            return Err(LoiApi::new(
                400_u16,
                "Mật khẩu xem trình duyệt chỉ dùng 1–8 ký tự (chữ, số, ký tự thường; không khoảng trắng, không dấu)",
                Some("invalid_request_error"),
                None,
            ));
        }
    };

    let kq = goi_dv_json(
        state,
        reqwest::Method::PUT,
        "/v1/novnc/mat-khau",
        Some(json!({ "mat_khau": mk.as_str() })),
        "Dịch vụ không đặt được mật khẩu xem trình duyệt",
    )
    .await?;
    thu_hoi_phien_dang_nhap(state);
    let da_nap_lai = kq
        .get("da_nap_lai")
        .and_then(Value::as_bool)
        .unwrap_or(false);

    let mut them = BTreeMap::new();
    them.insert(
        "hanh_dong".to_owned(),
        Value::String("dat_mat_khau_vnc".to_owned()),
    );
    them.insert("ket_qua".to_owned(), Value::String("thanh_cong".to_owned()));
    them.insert("da_nap_lai".to_owned(), Value::Bool(da_nap_lai));
    ghi_nhat_ky(
        state,
        "trinh_duyet",
        "thong_tin",
        "Đặt mật khẩu xem trình duyệt",
        them,
    );

    Ok(json_tra(json!({ "ok": true, "da_nap_lai": da_nap_lai })))
}

async fn trang_thai_mat_khau_vnc(State(state): State<AppState>, req: Request) -> Response {
    bao_boc(xu_ly_trang_thai_mat_khau_vnc(&state, req).await)
}

async fn xu_ly_trang_thai_mat_khau_vnc(state: &AppState, req: Request) -> Result<Response, LoiApi> {
    chan_khach(state, &req)?;
    let _phien = phien_quan_tri(state, &req)?;
    let kq = goi_dv_json(
        state,
        reqwest::Method::GET,
        "/v1/novnc/mat-khau/trang-thai",
        None,
        "Dịch vụ không trả được trạng thái mật khẩu xem trình duyệt",
    )
    .await?;
    let da_dat = kq.get("da_dat").and_then(Value::as_bool).unwrap_or(false);
    Ok(json_tra(json!({ "da_dat": da_dat })))
}

async fn hien_mat_khau_vnc(State(state): State<AppState>, req: Request) -> Response {
    bao_boc(xu_ly_hien_mat_khau_vnc(&state, req).await)
}

async fn xu_ly_hien_mat_khau_vnc(state: &AppState, req: Request) -> Result<Response, LoiApi> {
    let chan = chan_khach(state, &req);
    chan?;
    let phien = phien_quan_tri(state, &req)?;
    let nguoi_goi = nguoi_thuc_hien_tu_phien(&phien);
    state.api_trinh_duyet.kiem_gioi_han_vnc(&nguoi_goi)?;
    if phien.is_none() {
        return Err(loi(
            401_u16,
            "Cần đăng nhập phiên web bằng cookie để thực hiện thao tác này.",
            "unauthorized",
        ));
    }

    let (req, than) = doc_than_giu(state, req).await?;
    let fut = xac_thuc_bang_chung_tuoi_web(state, &req, &than);
    drop(req);
    let _nd = fut.await?;

    let kq = goi_dv_json(
        state,
        reqwest::Method::GET,
        "/v1/novnc/mat-khau",
        None,
        "Dịch vụ không trả được mật khẩu xem trình duyệt",
    )
    .await?;
    let mat_khau = kq
        .get("mat_khau")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(|s| Zeroizing::new(s.to_owned()))
        .ok_or_else(|| {
            LoiApi::new(
                502_u16,
                "Dịch vụ không trả được mật khẩu xem trình duyệt",
                Some("server_error"),
                None,
            )
        })?;

    let mut them = BTreeMap::new();
    them.insert(
        "hanh_dong".to_owned(),
        Value::String("hien_mat_khau_vnc".to_owned()),
    );
    them.insert("ket_qua".to_owned(), Value::String("thanh_cong".to_owned()));
    ghi_nhat_ky(
        state,
        "trinh_duyet",
        "thong_tin",
        "Hiển thị lại mật khẩu xem trình duyệt sau xác thực lại",
        them,
    );

    Ok(json_tra(json!({ "ok": true, "mat_khau": mat_khau.as_str() })))
}

fn thu_hoi_phien_dang_nhap(state: &AppState) {
    let mut st = giu(&state.api_trinh_duyet.noi_bo);
    st.ve.retain(|_, v| v.module != MAY_DANG_NHAP_ID);
    st.phien.retain(|_, p| p.module != MAY_DANG_NHAP_ID);
}

async fn bat_tat_man_hinh(State(state): State<AppState>, req: Request) -> Response {
    bao_boc(xu_ly_bat_tat_man_hinh(&state, req).await)
}

async fn xu_ly_bat_tat_man_hinh(state: &AppState, req: Request) -> Result<Response, LoiApi> {
    chan_khach(state, &req)?;
    let phien = phien_quan_tri(state, &req)?;
    kiem_step_up(state, &phien)?;
    let nguoi_goi = nguoi_thuc_hien_tu_phien(&phien);
    state.api_trinh_duyet.kiem_gioi_han_vnc(&nguoi_goi)?;

    let than = doc_than(state, req).await?;
    let bat = than.get("bat").and_then(Value::as_bool).ok_or_else(|| {
        LoiApi::new(
            400_u16,
            "Trường «bat» phải là true hoặc false (không nhận chuỗi hay số).",
            Some("invalid_request_error"),
            None,
        )
    })?;

    let kq = goi_dv_json(
        state,
        reqwest::Method::PUT,
        "/v1/novnc/bat-tat",
        Some(json!({ "bat": bat })),
        "Dịch vụ không bật/tắt được màn hình xem",
    )
    .await?;

    let bat_kq = kq.get("bat").and_then(Value::as_bool).unwrap_or(bat);
    if kq.get("bat").and_then(Value::as_bool) == Some(false) {
        thu_hoi_phien_dang_nhap(state);
    }
    let dang_chay = kq
        .get("dang_chay")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let da_ap_dung = kq
        .get("da_ap_dung")
        .and_then(Value::as_bool)
        .unwrap_or(false);

    let mut them = BTreeMap::new();
    them.insert(
        "hanh_dong".to_owned(),
        Value::String("bat_tat_novnc".to_owned()),
    );
    them.insert("ket_qua".to_owned(), Value::String("thanh_cong".to_owned()));
    them.insert("bat".to_owned(), Value::Bool(bat));
    let tom_tat = if bat {
        "Bật màn hình xem noVNC"
    } else {
        "Tắt màn hình xem noVNC"
    };
    ghi_nhat_ky(state, "trinh_duyet", "thong_tin", tom_tat, them);

    Ok(json_tra(json!({
        "ok": true,
        "bat": bat_kq,
        "dang_chay": dang_chay,
        "da_ap_dung": da_ap_dung,
    })))
}

async fn trang_thai_man_hinh(State(state): State<AppState>, req: Request) -> Response {
    bao_boc(xu_ly_trang_thai_man_hinh(&state, req).await)
}

async fn xu_ly_trang_thai_man_hinh(state: &AppState, req: Request) -> Result<Response, LoiApi> {
    chan_khach(state, &req)?;
    let _phien = phien_quan_tri(state, &req)?;
    let kq = goi_dv_json(
        state,
        reqwest::Method::GET,
        "/v1/novnc/trang-thai",
        None,
        "Dịch vụ không trả được trạng thái màn hình xem",
    )
    .await?;
    Ok(json_tra(json!({
        "ok": true,
        "bat": kq.get("bat").and_then(Value::as_bool).unwrap_or(false),
        "dang_chay": kq.get("dang_chay").and_then(Value::as_bool).unwrap_or(false),
        "x11vnc": kq.get("x11vnc").and_then(Value::as_bool).unwrap_or(false),
        "websockify": kq.get("websockify").and_then(Value::as_bool).unwrap_or(false),
        "da_dat": kq.get("da_dat").and_then(Value::as_bool).unwrap_or(false),
    })))
}

async fn thu_hoi_het_phien(State(state): State<AppState>, req: Request) -> Response {
    bao_boc(xu_ly_thu_hoi_het_phien(&state, req))
}

fn xu_ly_thu_hoi_het_phien(state: &AppState, req: Request) -> Result<Response, LoiApi> {
    chan_khach(state, &req)?;
    let _phien = phien_quan_tri(state, &req)?;
    let so_phien = state.api_trinh_duyet.thu_hoi_tat_ca_phien();
    let mut them = BTreeMap::new();
    them.insert(
        "hanh_dong".to_owned(),
        Value::String("thu_hoi_phien".to_owned()),
    );
    them.insert("ket_qua".to_owned(), Value::String("thanh_cong".to_owned()));
    ghi_nhat_ky(
        state,
        "trinh_duyet",
        "thong_tin",
        &format!("Thu hồi toàn bộ {so_phien} phiên noVNC"),
        them,
    );
    Ok(json_tra(json!({ "ok": true, "so_phien": so_phien })))
}

async fn danh_sach_ho_so(
    State(state): State<AppState>,
    Path(module): Path<String>,
    req: Request,
) -> Response {
    bao_boc(xu_ly_danh_sach_ho_so(&state, &module, req).await)
}

async fn xu_ly_danh_sach_ho_so(
    state: &AppState,
    module: &str,
    req: Request,
) -> Result<Response, LoiApi> {
    chan_khach(state, &req)?;
    let _phien = phien_quan_tri(state, &req)?;
    let ds = trinh_duyet_cua(state, module, "liệt kê hồ sơ")?.danh_sach().await.map_err(loi_trinh_duyet)?;
    let loc = |h: &Value| TRUONG_HO_SO.iter().filter_map(|k| Some(((*k).to_owned(), h.get(*k)?.clone()))).collect::<Map<String, Value>>();
    Ok(json_tra(Value::Array(ds.iter().filter(|h| h.is_object()).map(|h| Value::Object(loc(h))).collect())))
}

async fn tao_workspace(
    State(state): State<AppState>,
    Path(module): Path<String>,
    req: Request,
) -> Response {
    bao_boc(xu_ly_tao_workspace(&state, &module, req).await)
}

async fn xu_ly_tao_workspace(
    state: &AppState,
    module: &str,
    req: Request,
) -> Result<Response, LoiApi> {
    chan_khach(state, &req)?;
    let _phien = phien_quan_tri(state, &req)?;
    let than = doc_than(state, req).await?;
    let ten = kiem_ten_workspace(&than)?;
    let ho_so = trinh_duyet_cua(state, module, "tạo workspace")?.tao(&ten).await.map_err(loi_trinh_duyet)?;
    if kiem_tra_ho_so_id(&ho_so).is_err() {
        return Err(LoiApi::new(502_u16, "Dịch vụ trình duyệt trả mã hồ sơ không hợp lệ.", Some("server_error"), None));
    }
    ghi_ho_so(state, module, &ho_so, "tao", true, &format!("Tạo workspace {ho_so} ({module})"));
    Ok(json_tra(json!({ "ho_so": ho_so, "ten": ten })))
}

async fn mo_trinh_duyet(
    State(state): State<AppState>,
    Path(module): Path<String>,
    req: Request,
) -> Response {
    bao_boc(xu_ly_mo_trinh_duyet(&state, &module, req).await)
}

async fn xu_ly_mo_trinh_duyet(
    state: &AppState,
    module: &str,
    req: Request,
) -> Result<Response, LoiApi> {
    chan_khach(state, &req)?;
    let phien = phien_quan_tri(state, &req)?;
    let than = doc_than(state, req).await?;

    let loai = match than.get("loai") {
        None | Some(Value::Null) => None,
        Some(Value::String(s)) if !s.trim().is_empty() => Some(s.trim()),
        Some(_) => {
            return Err(LoiApi::new(
                400_u16,
                "Trường «loai» (loại trình duyệt) phải là chuỗi không rỗng",
                Some("invalid_request_error"),
                None,
            ));
        }
    };

    let tu_sinh = matches!(than.get("ho_so"), None | Some(Value::Null));
    let ho_so = match than.get("ho_so") {
        None | Some(Value::Null) => sinh_ho_so_id(),
        Some(Value::String(s)) => {
            kiem_tra_ho_so_id(s.trim())?;
            s.trim().to_owned()
        }
        Some(_) => {
            return Err(LoiApi::new(
                400_u16,
                "Trường «ho_so» phải là chuỗi",
                Some("invalid_request_error"),
                None,
            ));
        }
    };

    let url = match than.get("url") {
        None | Some(Value::Null) => None,
        Some(Value::String(s)) => {
            kiem_url_bat_dau(s)?;
            Some(s.as_str()).filter(|s| !s.is_empty())
        }
        Some(_) => {
            return Err(LoiApi::new(
                400_u16,
                format!(
                    "Trường «url» cần là http(s), có tên máy, không chứa mật khẩu, tối đa {TRAN_URL_BAT_DAU} ký tự"
                ),
                Some("invalid_request_error"),
                None,
            ));
        }
    };

    let td = trinh_duyet_cua(state, module, "mở trình duyệt")?;
    // Không nêu loại thì hồ sơ có sẵn giữ đúng loại của nó: mở bằng trình duyệt khác là hỏng hồ sơ.
    let loai = match loai {
        Some(loai) => loai.to_owned(),
        None => td.danh_sach().await.map_err(loi_trinh_duyet)?
            .iter()
            .find(|h| h["ho_so"] == ho_so.as_str())
            .and_then(|h| h["loai"].as_str())
            .unwrap_or(LOAI_MAC_DINH)
            .to_owned(),
    };
    let ghim = match td.mo(&ho_so, &loai, url).await.map_err(loi_trinh_duyet) {
        Ok(mo) => {
            let kq = ghim_man_hinh(state, &mo).await;
            if kq.is_err() && tu_sinh && td.dong(&ho_so, true).await.is_err() {
                tracing::warn!("Không đóng bù được trình duyệt vừa mở sau khi ghim màn hình thất bại");
            }
            kq
        }
        Err(e) => Err(e),
    };
    let ghim = ghim.inspect_err(|_| ghi_ho_so(state, module, &ho_so, "mo", false, &format!("Không mở được hồ sơ trình duyệt {ho_so} ({module})")))?;
    state.api_trinh_duyet.ghi_ho_so_mo(module, &ho_so, ghim);
    let ve = state.api_trinh_duyet.cap_ve(module, &ho_so, phien.map(|p| p.nguoi_dung_id));
    ghi_ho_so(state, module, &ho_so, "mo", true, &format!("Mở hồ sơ trình duyệt {ho_so} ({module})"));
    Ok(json_tra(json!({ "ho_so": ho_so, "ve": ve, "url": format!("/novnc/dang-nhap?ve={ve}") })))
}

async fn xem_trinh_duyet(
    State(state): State<AppState>,
    Path(module): Path<String>,
    req: Request,
) -> Response {
    bao_boc(xu_ly_xem_trinh_duyet(&state, &module, req).await)
}

async fn xu_ly_xem_trinh_duyet(
    state: &AppState,
    module: &str,
    req: Request,
) -> Result<Response, LoiApi> {
    chan_khach(state, &req)?;
    let phien = phien_quan_tri(state, &req)?;
    kiem_step_up(state, &phien)?;

    if module != MAY_DANG_NHAP_ID {
        return Err(loi_khong_tim_thay_module(module));
    }

    let cfg = doc_cau_hinh_may_dang_nhap(&state.cau_hinh, state.bo_giai_ma.as_ref())
        .map_err(|_| {
            tracing::warn!("Không đọc được cấu hình may-dang-nhap");
            LoiApi::new(
                502_u16,
                "Không đọc được cấu hình dịch vụ đăng nhập.",
                Some("server_error"),
                None,
            )
        })?
        .ok_or_else(loi_khong_co_quan_ly_man_hinh)?;

    let (parsed_cfg, _host_cfg, _port_cfg, _ip_cfg) =
        kiem_va_phan_giai_url(&cfg.base_url, state.cau_hinh.cho_phep_loopback)
            .await
            .map_err(|_| {
                tracing::warn!("Địa chỉ dịch vụ may-dang-nhap không hợp lệ hoặc bị chặn SSRF");
                LoiApi::new(
                    502_u16,
                    "Địa chỉ dịch vụ đăng nhập không hợp lệ hoặc bị chặn.",
                    Some("server_error"),
                    None,
                )
            })?;
    if parsed_cfg.query().is_some()
        || parsed_cfg.fragment().is_some()
        || !matches!(parsed_cfg.path(), "" | "/")
    {
        return Err(LoiApi::new(
            502_u16,
            "Địa chỉ dịch vụ đăng nhập không hợp lệ.",
            Some("server_error"),
            None,
        ));
    }

    let than = doc_than_tuy_chon(state, req).await?;
    let tai_khoan_id = match than.get("tai_khoan_id") {
        None | Some(Value::Null) => None,
        Some(Value::String(s)) if !s.trim().is_empty() => Some(s.as_str()),
        Some(_) => {
            return Err(LoiApi::new(
                400_u16,
                "Trường «tai_khoan_id» phải là chuỗi không rỗng",
                Some("invalid_request_error"),
                None,
            ));
        }
    };

    let kq_tt = goi_dv_json(
        state,
        reqwest::Method::GET,
        "/v1/novnc/mat-khau/trang-thai",
        None,
        "Dịch vụ không trả được trạng thái mật khẩu xem trình duyệt",
    )
    .await?;
    match kq_tt.get("da_dat").and_then(Value::as_bool) {
        Some(true) => {}
        Some(false) => {
            return Err(LoiApi::new(
                400_u16,
                "Chưa đặt mật khẩu xem trình duyệt — hãy đặt trong «Bảo mật & người dùng» trước khi mở màn hình xem.",
                Some("invalid_request_error"),
                None,
            ));
        }
        None => {
            return Err(LoiApi::new(
                502_u16,
                "Dịch vụ không trả được trạng thái mật khẩu xem trình duyệt",
                Some("server_error"),
                None,
            ));
        }
    }

    let host_raw = parsed_cfg.host_str().ok_or_else(|| {
        LoiApi::new(
            502_u16,
            "Địa chỉ dịch vụ đăng nhập thiếu tên máy chủ.",
            Some("server_error"),
            None,
        )
    })?;
    let host_sach = host_raw.trim_start_matches('[').trim_end_matches(']');
    let host_url = if host_sach.contains(':') {
        format!("[{host_sach}]")
    } else {
        host_sach.to_owned()
    };
    let khai_rieng = std::env::var("WEB2API_NOVNC_URL").ok();
    let dich = dich_novnc(khai_rieng.as_deref(), &host_url);
    let (url_dich, host_ghim, port_ghim, ip_ghim) =
        kiem_va_phan_giai_url(&dich, state.cau_hinh.cho_phep_loopback)
            .await
            .map_err(|_| {
                tracing::warn!("Đích xem trình duyệt không hợp lệ hoặc bị chặn SSRF");
                LoiApi::new(
                    502_u16,
                    "Đích xem trình duyệt không hợp lệ hoặc bị chặn.",
                    Some("server_error"),
                    None,
                )
            })?;

    if url_dich.query().is_some()
        || url_dich.fragment().is_some()
        || !matches!(url_dich.path(), "" | "/")
    {
        return Err(LoiApi::new(
            502_u16,
            "Đích xem trình duyệt không hợp lệ.",
            Some("server_error"),
            None,
        ));
    }
    if !trong_mang_nha(ip_ghim) {
        return Err(LoiApi::new(
            502_u16,
            "Đích xem trình duyệt không nằm trong mạng nhà.",
            Some("server_error"),
            None,
        ));
    }
    let host_hdr = if host_ghim.contains(':') {
        format!("[{host_ghim}]:{port_ghim}")
    } else {
        format!("{host_ghim}:{port_ghim}")
    };
    // Mở từ một tài khoản thì cửa sổ của đúng tài khoản đó phải nằm trên cùng.
    if let Some(id) = tai_khoan_id {
        let ban_ghi = crate::api_tai_khoan::kho_tk::tim_theo_id(&state.cau_hinh, state.bo_giai_ma.as_ref(), id)?
            .ok_or_else(|| LoiApi::new(404_u16, "Không tìm thấy tài khoản.", Some("not_found_error"), None))?;
        crate::api_tai_khoan::may_dang_nhap::dua_len_tren(state, &ban_ghi).await;
    }
    let ho_so = sinh_ho_so_id();
    let ghim = HoSoGhim {
        scheme: url_dich.scheme().to_owned(),
        host: host_ghim,
        port: port_ghim,
        duong: String::new(),
        ip: ip_ghim,
        host_hdr,
        auth: None,
        loai: "xem".to_owned(),
        chi_xem: true,
        luc_mo: ghi_iso_utc_secs(unix_now_secs()),
    };
    let nguoi_dung_id = phien.as_ref().map(|p| p.nguoi_dung_id.clone());
    let ve = state
        .api_trinh_duyet
        .thay_ho_so_xem(module, &ho_so, ghim, nguoi_dung_id);

    let mut them = BTreeMap::new();
    them.insert("module".to_owned(), Value::String(module.to_owned()));
    them.insert("ho_so".to_owned(), Value::String(ho_so.clone()));
    them.insert("hanh_dong".to_owned(), Value::String("xem".to_owned()));
    them.insert("ket_qua".to_owned(), Value::String("thanh_cong".to_owned()));
    ghi_nhat_ky(
        state,
        "trinh_duyet",
        "thong_tin",
        &format!("Mở xem trình duyệt đang đăng nhập ({module})"),
        them,
    );

    Ok(json_tra(json!({
        "ho_so": ho_so,
        "ve": ve,
        "url": format!("/novnc/dang-nhap?ve={ve}"),
    })))
}

async fn man_hinh_anh(
    State(state): State<AppState>,
    Path(module): Path<String>,
    req: Request,
) -> Response {
    bao_boc(xu_ly_man_hinh_anh(&state, &module, req).await)
}

async fn xu_ly_man_hinh_anh(
    state: &AppState,
    module: &str,
    req: Request,
) -> Result<Response, LoiApi> {
    chan_khach(state, &req)?;
    let _phien = phien_quan_tri(state, &req)?;
    if module != MAY_DANG_NHAP_ID {
        return Err(loi_khong_tim_thay_module(module));
    }

    let (client, base, khoa_dv) = doc_va_xay_client_dv(state).await?;
    let auth_header = Zeroizing::new(format!("Bearer {}", khoa_dv.as_str()));
    let resp = client
        .get(format!("{base}/v1/man-hinh"))
        .header(reqwest::header::AUTHORIZATION, auth_header.as_str())
        .send()
        .await
        .map_err(|_| {
            tracing::warn!("Không kết nối được tới dịch vụ may-dang-nhap khi chụp màn hình");
            LoiApi::new(
                502_u16,
                "Không lấy được ảnh màn hình từ dịch vụ",
                Some("server_error"),
                None,
            )
        })?;

    if resp.status() == reqwest::StatusCode::NOT_FOUND {
        return Err(LoiApi::new(
            404_u16,
            "Chưa có trình duyệt nào đang mở",
            Some("not_found_error"),
            None,
        ));
    }
    if !resp.status().is_success() {
        return Err(LoiApi::new(
            502_u16,
            "Ảnh màn hình từ dịch vụ không hợp lệ",
            Some("server_error"),
            None,
        ));
    }

    let bytes = doc_than_co_tran(resp, TRAN_ANH_MAN_HINH)
        .await
        .map_err(|_| {
            LoiApi::new(
                502_u16,
                "Ảnh màn hình từ dịch vụ không hợp lệ",
                Some("server_error"),
                None,
            )
        })?;
    if bytes.len() < 2_usize || bytes[0] != 0xFF_u8 || bytes[1] != 0xD8_u8 {
        return Err(LoiApi::new(
            502_u16,
            "Ảnh màn hình từ dịch vụ không hợp lệ",
            Some("server_error"),
            None,
        ));
    }

    let mut tra = (StatusCode::OK, bytes).into_response();
    tra.headers_mut()
        .insert(header::CONTENT_TYPE, HeaderValue::from_static("image/jpeg"));
    tra.headers_mut().insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    Ok(tra)
}

async fn xin_ve(
    State(state): State<AppState>,
    Path((module, ho_so)): Path<(String, String)>,
    req: Request,
) -> Response {
    bao_boc(xu_ly_xin_ve(&state, &module, &ho_so, req))
}

fn xu_ly_xin_ve(
    state: &AppState,
    module: &str,
    ho_so: &str,
    req: Request,
) -> Result<Response, LoiApi> {
    chan_khach(state, &req)?;
    let phien = phien_quan_tri(state, &req)?;
    kiem_tra_ho_so_id(ho_so)?;

    if module == MAY_DANG_NHAP_ID {
        doc_cau_hinh_may_dang_nhap(&state.cau_hinh, state.bo_giai_ma.as_ref())
            .map_err(|_| LoiApi::new(502_u16, "Không đọc được cấu hình dịch vụ đăng nhập.", Some("server_error"), None))?
            .ok_or_else(loi_khong_co_quan_ly_man_hinh)?;
    } else {
        trinh_duyet_cua(state, module, "mở trình duyệt")?;
    }
    let Some(chi_xem) = state.api_trinh_duyet.tim_ho_so(module, ho_so) else {
        return Err(LoiApi::new(
            404_u16,
            format!("Hồ sơ {ho_so} chưa được mở"),
            Some("not_found_error"),
            None,
        ));
    };
    if chi_xem {
        kiem_step_up(state, &phien)?;
    }

    let nguoi_dung_id = phien.as_ref().map(|p| p.nguoi_dung_id.clone());
    let ve = state.api_trinh_duyet.cap_ve(module, ho_so, nguoi_dung_id);

    let mut them = BTreeMap::new();
    them.insert("module".to_owned(), Value::String(module.to_owned()));
    them.insert("ho_so".to_owned(), Value::String(ho_so.to_owned()));
    them.insert("hanh_dong".to_owned(), Value::String("xin_ve".to_owned()));
    them.insert("ket_qua".to_owned(), Value::String("thanh_cong".to_owned()));
    ghi_nhat_ky(
        state,
        "trinh_duyet",
        "thong_tin",
        &format!("Cấp vé mới cho hồ sơ {ho_so} ({module})"),
        them,
    );

    Ok(json_tra(json!({
        "ho_so": ho_so,
        "ve": ve,
        "url": format!("/novnc/dang-nhap?ve={ve}"),
    })))
}

async fn dong_trinh_duyet(
    State(state): State<AppState>,
    Path((module, ho_so)): Path<(String, String)>,
    req: Request,
) -> Response {
    bao_boc(xu_ly_dong_trinh_duyet(&state, &module, &ho_so, req).await)
}

async fn xu_ly_dong_trinh_duyet(
    state: &AppState,
    module: &str,
    ho_so: &str,
    req: Request,
) -> Result<Response, LoiApi> {
    chan_khach(state, &req)?;
    let _phien = phien_quan_tri(state, &req)?;
    kiem_tra_ho_so_id(ho_so)?;

    let than = doc_than_tuy_chon(state, req).await?;
    let giu_phien = match than.get("giu_phien") {
        None => true,
        Some(Value::Bool(b)) => *b,
        Some(_) => {
            return Err(LoiApi::new(
                400_u16,
                "Trường «giu_phien» phải là true/false",
                Some("invalid_request_error"),
                None,
            ));
        }
    };

    // THU HỒI TRƯỚC: dù module thiếu hoặc lỗi, quyền truy cập cục bộ vẫn bị cắt ngay.
    let chi_xem = module == MAY_DANG_NHAP_ID && state.api_trinh_duyet.tim_ho_so(module, ho_so) == Some(true);
    state.api_trinh_duyet.thu_hoi_ho_so(module, ho_so);
    if chi_xem {
        ghi_ho_so(state, module, ho_so, "thu_hoi_quyen_xem", true, &format!("Thu hồi quyền xem hồ sơ {ho_so} ({module})"));
        return Err(LoiApi::new(
            501_u16,
            "Quyền xem đã bị thu hồi. Hồ sơ chỉ xem không có trình duyệt riêng để đóng.",
            Some("not_implemented_error"),
            None,
        ));
    }
    let td = trinh_duyet_cua(state, module, "đóng trình duyệt")?;
    if let Err(e) = td.dong(ho_so, giu_phien).await {
        ghi_ho_so(state, module, ho_so, "dong", false, &format!("Đóng hồ sơ {ho_so} ({module}): dịch vụ lỗi, quyền xem đã thu hồi"));
        let ma = StatusCode::from_u16(e.ma).unwrap_or(StatusCode::BAD_GATEWAY);
        let cau = format!("{} Vé và phiên xem đã bị thu hồi.", e.cau);
        let than = json!({"error": {"message": cau, "type": "server_error", "code": null}, "da_thu_hoi": true});
        return Ok((ma, axum::Json(than)).into_response());
    }
    ghi_ho_so(state, module, ho_so, "dong", true, &format!("Đóng hồ sơ trình duyệt {ho_so} ({module})"));
    let mut ra = json!({ "ok": true, "da_thu_hoi": true });
    if giu_phien {
        let dang_nhap = da_dang_nhap_google(&td, ho_so).await == Some(true);
        if let Some(d) = crate::api_danh_tinh::sau_khi_dong_ho_so(state, ho_so, dang_nhap) {
            ra["danh_tinh"] = d;
        }
    }
    Ok(json_tra(ra))
}

async fn cookie_sang_module(
    State(state): State<AppState>,
    Path((module, ho_so)): Path<(String, String)>,
    req: Request,
) -> Response {
    bao_boc(xu_ly_cookie_sang_module(&state, &module, &ho_so, req).await)
}

async fn xu_ly_cookie_sang_module(
    state: &AppState,
    module: &str,
    ho_so: &str,
    req: Request,
) -> Result<Response, LoiApi> {
    chan_khach(state, &req)?;
    let _phien = phien_quan_tri(state, &req)?;
    kiem_tra_ho_so_id(ho_so)?;

    let than = doc_than(state, req).await?;
    let module_dich = than
        .get("module_dich")
        .and_then(Value::as_str)
        .filter(|s| id_hop_le(s))
        .ok_or_else(|| {
            LoiApi::new(
                404_u16,
                "Không có module đích này (cần id của module đã cài, xem GET /api/modules/catalog)",
                Some("not_found_error"),
                None,
            )
        })?;

    let snap = nap_snapshot_va_model(&state.cau_hinh.data_dir);
    if !snap.catalog.contains_key(module_dich) {
        return Err(LoiApi::new(
            404_u16,
            "Không có module đích này (cần id của module đã cài, xem GET /api/modules/catalog)",
            Some("not_found_error"),
            None,
        ));
    }

    let truong = than
        .get("truong")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| {
            LoiApi::new(
                400_u16,
                "Trường «truong» phải là trường mà module đích khai nhận cookie (nhan_cookie trong manifest)",
                Some("invalid_request_error"),
                None,
            )
        })?;

    let (_, _, manifests) = doc_manifest_nhom_va_loai_module(&state.cau_hinh.data_dir);
    let khai = manifests
        .get(module_dich)
        .and_then(|v| v.get("truong_cau_hinh"))
        .and_then(Value::as_array)
        .and_then(|ds| {
            ds.iter().find(|t| {
                t.get("khoa").and_then(Value::as_str) == Some(truong)
            })
        })
        .and_then(|t| {
            let kieu = t.get("kieu").and_then(Value::as_str)?;
            if !matches!(kieu, "bi_mat" | "danh_sach_bi_mat") {
                return None;
            }
            let mien = t.get("nhan_cookie")
                .and_then(Value::as_object)
                .and_then(|nc| nc.get("mien"))
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())?;
            Some((mien, kieu == "danh_sach_bi_mat"))
        })
        .ok_or_else(|| {
            LoiApi::new(
                400_u16,
                "Trường «truong» phải là trường mà module đích khai nhận cookie (nhan_cookie trong manifest)",
                Some("invalid_request_error"),
                None,
            )
        })?;

    let (mien_khai, la_danh_sach) = khai;
    let mien_req = match than.get("mien") {
        None | Some(Value::Null) => None,
        Some(Value::String(s)) if s.is_empty() => None,
        Some(Value::String(s)) => Some(s.as_str()),
        Some(_) => {
            return Err(LoiApi::new(
                400_u16,
                "Trường «mien» khác tên miền mà module đích khai nhận cookie — bỏ trống để dùng tên miền đã khai",
                Some("invalid_request_error"),
                None,
            ));
        }
    };
    if let Some(m) = mien_req
        && m != mien_khai
    {
        return Err(LoiApi::new(
            400_u16,
            "Trường «mien» khác tên miền mà module đích khai nhận cookie — bỏ trống để dùng tên miền đã khai",
            Some("invalid_request_error"),
            None,
        ));
    }

    let td = trinh_duyet_cua(state, module, "lấy cookie từ hồ sơ")?;
    let viec = format!("Cookie hồ sơ {ho_so} ({module}) sang {module_dich}/{truong}");
    let hong = |e: LoiApi| {
        ghi_ho_so(state, module, ho_so, "cookie_sang_module", false, &format!("{viec}: {}", e.thong_diep));
        e
    };
    let cookie = td.cookie(ho_so, mien_khai).await.map_err(|e| hong(loi_trinh_duyet(e)))?;
    if cookie.is_empty() {
        return Err(hong(LoiApi::new(
            404_u16,
            format!("Hồ sơ chưa có cookie nào của {mien_khai}. Mở trình duyệt, đăng nhập, bấm «Đóng · giữ phiên» rồi thử lại."),
            Some("not_found_error"),
            None,
        )));
    }
    if cookie.len() > TRAN_COOKIE || !cookie.bytes().all(|b| (b' '..=b'~').contains(&b)) {
        return Err(hong(LoiApi::new(502_u16, "Cookie dịch vụ trình duyệt trả về không hợp lệ.", Some("server_error"), None)));
    }
    let gia_tri = if la_danh_sach { json!({"them": [cookie.as_str()]}) } else { json!(cookie.as_str()) };
    // Đi đúng đường cài của trang Module: nhà cung cấp kiểm cookie, đạt mới lưu và dùng ngay.
    let cai = crate::api_modules::cai_module(state, module_dich, &Map::from_iter([(truong.to_owned(), gia_tri)])).await;
    let ma = cai.status();
    let tho = axum::body::to_bytes(cai.into_body(), TRAN_PHAN_HOI_JSON).await.unwrap_or_default();
    let mut ra: Value = serde_json::from_slice(&tho).unwrap_or(Value::Null);
    let dat = ra["ok"] == true;
    if ra.get("ok").is_some() {
        // Chỉ cookie MỚI mới có kết quả riêng: đã lưu từ trước thì đây là 0.
        ra["da_them"] = json!(ra["ket_qua_tung_khoa"].as_array().map_or(0, |ds| ds.iter().filter(|k| k["ok"] == true).count()));
    }
    ghi_ho_so(state, module, ho_so, "cookie_sang_module", dat, &format!("{viec}: {}", if dat { "đã nhận" } else { "không nhận" }));
    Ok((ma, axum::Json(ra)).into_response())
}
