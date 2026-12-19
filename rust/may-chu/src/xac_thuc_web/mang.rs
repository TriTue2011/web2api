//! Địa chỉ hiệu lực và chính sách cookie của xác thực web.

use std::net::{IpAddr, SocketAddr};

use axum::extract::{ConnectInfo, Request};
use axum::http::{header, uri::Authority};

use crate::{AppState, loi::LoiApi};

#[derive(Clone)]
struct Mang {
    ip: IpAddr,
    do_dai: u32,
}

impl Mang {
    fn doc(muc: &str) -> Option<Self> {
        let (dia_chi, tien_to) = muc.split_once('/').unwrap_or((muc, ""));
        let ip: IpAddr = dia_chi.parse().ok()?;
        let max = if ip.is_ipv4() { 32 } else { 128 };
        let do_dai = if muc.contains('/') { tien_to.parse().ok()? } else { max };
        (do_dai <= max).then_some(Self { ip, do_dai })
    }

    fn chua(&self, ip: IpAddr) -> bool {
        match (self.ip, ip) {
            (IpAddr::V4(a), IpAddr::V4(b)) => {
                (u32::from(a) ^ u32::from(b)).leading_zeros() >= self.do_dai
            }
            (IpAddr::V6(a), IpAddr::V6(b)) => {
                (u128::from(a) ^ u128::from(b)).leading_zeros() >= self.do_dai
            }
            _ => false,
        }
    }
}

#[derive(Clone)]
pub struct CauHinhWeb {
    pub tin_proxy: bool,
    pub public_url: Option<String>,
    ip_quan_tri: Option<Vec<Mang>>,
    proxy_tin_cay: Option<Vec<Mang>>,
    pub(super) nhat_ky_chuoi_bam: bool,
    pub(super) sai_toi_da: u32,
    pub(super) sai_toan_cuc: u32,
    pub(super) khoa_phut: u32,
    pub(super) rl_loi: u32,
    pub(super) rl_cua_so: u32,
    pub(super) rl_khoa: u32,
    pub(crate) phien_ranh_gio: i64,
    pub(crate) phien_toi_da_ngay: i64,
    pub(crate) stepup_giay: i64,
    pub(crate) hang_cho_scrypt: usize,
}

impl std::fmt::Debug for CauHinhWeb {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CauHinhWeb")
            .field("tin_proxy", &self.tin_proxy)
            .field("co_public_url", &self.public_url.is_some())
            .finish_non_exhaustive()
    }
}

impl CauHinhWeb {
    pub fn tu_tra_cuu(tra: impl Fn(&str) -> Option<String>) -> Self {
        let so = |ten, mac_dinh, toi_thieu| {
            tra(ten)
                .and_then(|s| s.trim().parse::<u32>().ok())
                .filter(|s| *s >= toi_thieu)
                .unwrap_or(mac_dinh)
        };
        let danh_sach = |ten| {
            let tho = tra(ten).unwrap_or_default();
            let cac_muc: Vec<_> = tho.split(',').map(str::trim).filter(|s| !s.is_empty()).collect();
            (!cac_muc.is_empty()).then(|| cac_muc.into_iter().filter_map(Mang::doc).collect())
        };
        let so_i64 = |ten, mac_dinh| {
            tra(ten)
                .and_then(|s| s.trim().parse::<i64>().ok())
                .filter(|s| *s > 0)
                .unwrap_or(mac_dinh)
        };
        let hang_cho_scrypt = tra("WEB2API_DANG_NHAP_HANG_CHO_TOI_DA")
            .filter(|s| !s.trim().is_empty())
            .or_else(|| tra("WEB2API_SCRYPT_HANG_CHO_TOI_DA"))
            .and_then(|s| s.trim().parse::<usize>().ok())
            .filter(|s| *s > 0)
            .unwrap_or(16);
        Self {
            tin_proxy: tra("WEB2API_TIN_PROXY")
                .is_some_and(|s| matches!(s.trim().to_ascii_lowercase().as_str(), "1" | "true" | "yes" | "on")),
            public_url: tra("WEB2API_PUBLIC_URL").filter(|s| !s.trim().is_empty()),
            ip_quan_tri: danh_sach("WEB2API_QT_IP_CHO_PHEP"),
            proxy_tin_cay: danh_sach("WEB2API_TRUST_PROXY"),
            nhat_ky_chuoi_bam: tra("WEB2API_NHAT_KY_CHUOI_BAM").is_none_or(|s| s.trim() != "0"),
            sai_toi_da: so("WEB2API_DANG_NHAP_SAI_TOI_DA", 5, 1),
            sai_toan_cuc: so("WEB2API_DANG_NHAP_TOAN_CUC_SAI_TOI_DA", 50, 1),
            khoa_phut: so("WEB2API_DANG_NHAP_KHOA_PHUT", 15, 1),
            rl_loi: so("WEB2API_RL_LOI_XAC_THUC", 30, 0),
            rl_cua_so: so("WEB2API_RL_CUA_SO_GIAY", 60, 1),
            rl_khoa: so("WEB2API_RL_KHOA_GIAY", 60, 0),
            phien_ranh_gio: so_i64("WEB2API_PHIEN_WEB_RANH_GIO", 8),
            phien_toi_da_ngay: so_i64("WEB2API_PHIEN_WEB_TOI_DA_NGAY", 7),
            stepup_giay: so_i64("WEB2API_STEPUP_GIAY", 900),
            hang_cho_scrypt,
        }
    }

    fn tin_cay_ip(&self, ip: IpAddr) -> bool {
        ip.is_loopback()
            || self.proxy_tin_cay.as_ref().is_some_and(|mangs| mangs.iter().any(|mang| mang.chua(ip)))
    }

    pub(super) fn kiem_ip_quan_tri(&self, req: &Request) -> Result<(), LoiApi> {
        let Some(mangs) = &self.ip_quan_tri else { return Ok(()); };
        let ip = ip_khach_an_toan(self, req);
        if ip.vong_lap_truc_tiep || ip.ip.is_some_and(|ip| mangs.iter().any(|mang| mang.chua(ip))) {
            return Ok(());
        }
        Err(LoiApi::new(403, "Không có quyền truy cập.", Some("permission_error"), Some("ip_not_allowed")))
    }

    pub(super) fn trang_thai_cong_ip(&self) -> (bool, usize) {
        (self.ip_quan_tri.is_none(), self.ip_quan_tri.as_ref().map_or(0, Vec::len))
    }
}

fn ip_peer(req: &Request) -> Option<IpAddr> {
    req.extensions().get::<ConnectInfo<SocketAddr>>().map(|x| x.0.ip().to_canonical())
}

pub fn la_proxy_tin_cay(cau_hinh: &CauHinhWeb, req: &Request) -> bool {
    ip_peer(req).is_some_and(|ip| cau_hinh.tin_cay_ip(ip))
}

#[derive(Clone, Copy)]
pub(super) struct DiaChiKhach {
    pub ip: Option<IpAddr>,
    pub vong_lap_truc_tiep: bool,
}

pub(super) fn ip_khach_an_toan(cau_hinh: &CauHinhWeb, req: &Request) -> DiaChiKhach {
    let Some(peer) = ip_peer(req) else {
        return DiaChiKhach { ip: None, vong_lap_truc_tiep: false };
    };
    let mut headers = req.headers().get_all("x-forwarded-for").iter();
    let xff = headers.next();
    if xff.is_none_or(|v| v.as_bytes().is_empty()) && headers.next().is_none() {
        return DiaChiKhach { ip: Some(peer), vong_lap_truc_tiep: peer.is_loopback() };
    }
    if !cau_hinh.tin_cay_ip(peer) {
        return DiaChiKhach { ip: Some(peer), vong_lap_truc_tiep: false };
    }
    // Đọc từ phía proxy về phía khách. Header mơ hồ đi qua cổng IP ở trạng thái
    // không xác định, tránh coi nhầm địa chỉ proxy đã được cho phép là địa chỉ khách.
    let ip = xff
        .and_then(|v| v.to_str().ok())
        .filter(|_| req.headers().get_all("x-forwarded-for").iter().count() == 1)
        .and_then(|chuoi| {
            for dia_chi in chuoi.rsplit(',') {
                let ip = dia_chi.trim().parse::<IpAddr>().ok()?.to_canonical();
                if !cau_hinh.tin_cay_ip(ip) {
                    return Some(ip);
                }
            }
            None
        });
    DiaChiKhach { ip, vong_lap_truc_tiep: false }
}

fn x_forwarded_proto_la_https(req: &Request) -> bool {
    let mut co_gia_tri = false;
    for gia_tri in req.headers().get_all("x-forwarded-proto").iter() {
        let Ok(chuoi) = gia_tri.to_str() else {
            return false;
        };
        for phan in chuoi.split(',').map(str::trim).filter(|s| !s.is_empty()) {
            if !phan.eq_ignore_ascii_case("https") {
                return false;
            }
            co_gia_tri = true;
        }
    }
    co_gia_tri
}

pub(super) fn la_https(state: &AppState, req: &Request) -> bool {
    let cau_hinh = &state.cau_hinh.xac_thuc_web;
    let chap_nhan_xfp = cau_hinh.tin_proxy
        && (cau_hinh.proxy_tin_cay.is_none() || la_proxy_tin_cay(cau_hinh, req));
    if req.uri().scheme_str() == Some("https")
        || (chap_nhan_xfp && x_forwarded_proto_la_https(req))
    {
        return true;
    }
    let public = crate::host::dia_chi_cong_khai(state);
    let host = req.headers().get(header::HOST)
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.parse::<Authority>().ok());
    match (public, host) {
        (Some(public), Some(host)) if public.scheme() == "https" => {
            public
                .host_str()
                .is_some_and(|s| s.trim_end_matches('.').eq_ignore_ascii_case(host.host().trim_end_matches('.')))
        }
        _ => false,
    }
}
