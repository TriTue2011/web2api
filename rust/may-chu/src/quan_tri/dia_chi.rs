//! Quản lý địa chỉ truy cập công khai (`/api/dia-chi`) và soạn hướng dẫn kết nối (`/api/ket-noi`).
//!
//! Thứ tự ưu tiên 3 nguồn (khớp `app/dia_chi.py`):
//!   (1) Giá trị đã đặt qua web: `<DATA>/dia_chi.json` (JSON công khai, quyền `0644`).
//!   (2) Biến môi trường: `WEB2API_PUBLIC_URL` (`state.cau_hinh.xac_thuc_web.public_url`).
//!   (3) Suy ra từ yêu cầu HTTP đang tới (`Host`), cờ `dang_doan = true`.
//!
//! Chỉ tin `X-Forwarded-Proto` / `X-Forwarded-Host` khi `WEB2API_TIN_PROXY=1` và mọi giá trị
//! tách theo dấu phẩy gộp lại chỉ còn đúng 1 giá trị duy nhất.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::ErrorKind;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};

use axum::Router;
use axum::extract::{ConnectInfo, Request, State};
use axum::http::HeaderMap;
use axum::response::Response;
use axum::routing::get;
use serde_json::{Value, json};

use crate::AppState;
use crate::kho;
use crate::loi::LoiApi;
use crate::quan_tri::tien_ich::{
    doc_than_json_mac_dinh, ghi_nguyen_tu_quyen, json_no_store, loi_no_store, xoa_tep_neu_co,
};
use crate::xac_thuc_web::can_quan_tri;

const TOI_DA_URL: usize = 2048;
const TOI_DA_HEADER: usize = 260;

pub fn tao_router() -> Router<AppState> {
    Router::new()
        .route("/api/dia-chi", get(xem_dia_chi).put(dat_dia_chi))
        .route("/api/ket-noi", get(huong_dan_ket_noi))
}

fn loi_400(thong_diep: impl Into<String>) -> LoiApi {
    LoiApi::new(
        400_u16,
        thong_diep,
        Some("invalid_request_error"),
        Some("invalid_request"),
    )
}

fn nhan_ten_may_hop_le(nhan: &str) -> bool {
    let b = nhan.as_bytes();
    !b.is_empty()
        && b.len() <= 63
        && b[0] != b'-'
        && b[b.len() - 1] != b'-'
        && b.iter()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == b'-' || *c == b'_')
}

fn ten_may_ascii_hop_le(s: &str) -> bool {
    if s.is_empty() || s.len() > 253 {
        return false;
    }
    let bo_cham_cuoi = s.strip_suffix('.').unwrap_or(s);
    if bo_cham_cuoi.is_empty() {
        return false;
    }
    bo_cham_cuoi.split('.').all(nhan_ten_may_hop_le)
}

fn chuan_hoa_ten_may(ten: &str) -> Option<String> {
    if ten.is_empty() {
        return None;
    }
    let bo_ngoac = ten
        .strip_prefix('[')
        .and_then(|s| s.strip_suffix(']'))
        .unwrap_or(ten);
    if let Ok(ip) = bo_ngoac.parse::<IpAddr>() {
        return Some(match ip {
            IpAddr::V6(v6) => format!("[{v6}]"),
            IpAddr::V4(v4) => v4.to_string(),
        });
    }
    let ascii = if ten.is_ascii() {
        ten.to_ascii_lowercase()
    } else {
        // Dùng bộ phân tích IDNA sẵn có trong reqwest::Url (không nhập crate `url` trực tiếp).
        let u = reqwest::Url::parse(&format!("http://{ten}")).ok()?;
        let host = u.host_str()?.to_ascii_lowercase();
        if !host.is_ascii() {
            return None;
        }
        host
    };
    ten_may_ascii_hop_le(&ascii).then_some(ascii)
}

fn tach_host_va_cong(gia_tri: &str) -> Option<(&str, Option<u16>)> {
    if let Some(sau_mo) = gia_tri.strip_prefix('[') {
        let (addr, con_lai) = sau_mo.split_once(']')?;
        if addr.is_empty() || addr.parse::<Ipv6Addr>().is_err() {
            return None;
        }
        if con_lai.is_empty() {
            return Some((addr, None));
        }
        let cong_str = con_lai.strip_prefix(':')?;
        if cong_str.is_empty() || !cong_str.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        let cong = cong_str.parse::<u16>().ok()?;
        if cong == 0_u16 {
            return None;
        }
        return Some((addr, Some(cong)));
    }

    if let Some((host, cong_str)) = gia_tri.split_once(':') {
        if cong_str.contains(':')
            || host.is_empty()
            || cong_str.is_empty()
            || !cong_str.bytes().all(|b| b.is_ascii_digit())
        {
            return None;
        }
        let cong = cong_str.parse::<u16>().ok()?;
        if cong == 0_u16 {
            return None;
        }
        Some((host, Some(cong)))
    } else {
        (!gia_tri.is_empty()).then_some((gia_tri, None))
    }
}

fn chuan_hoa_authority(gia_tri: &str) -> Option<String> {
    if gia_tri.is_empty()
        || gia_tri.chars().count() > TOI_DA_HEADER
        || gia_tri
            .chars()
            .any(|c| c.is_control() || c.is_whitespace() || matches!(c, '/' | '?' | '#' | '@' | '\\'))
    {
        return None;
    }
    let (host_tho, cong) = tach_host_va_cong(gia_tri)?;
    let ten = chuan_hoa_ten_may(host_tho)?;
    Some(match cong {
        Some(p) => format!("{ten}:{p}"),
        None => ten,
    })
}

fn la_ky_tu_duong_hop_le(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'~' | b'-' | b'/')
}

fn duong_hop_le(path: &str) -> bool {
    if path.is_empty() {
        return true;
    }
    let bytes = path.as_bytes();
    if bytes[0] != b'/' {
        return false;
    }
    let mut i: usize = 0;
    while i < bytes.len() {
        let b = bytes[i];
        if la_ky_tu_duong_hop_le(b) {
            i += 1;
        } else if b == b'%'
            && i + 2 < bytes.len()
            && bytes[i + 1].is_ascii_hexdigit()
            && bytes[i + 2].is_ascii_hexdigit()
        {
            i += 3;
        } else {
            return false;
        }
    }
    true
}

/// Kiểm tra và chuẩn hoá URL công khai (khớp `app/dia_chi.py:kiem_tra_va_chuan_hoa_url`).
/// Thông điệp lỗi tuyệt đối không nhắc lại URL đầu vào.
pub fn kiem_tra_va_chuan_hoa_url(url: &str) -> Result<String, LoiApi> {
    let sach = url.trim();
    if sach.is_empty() {
        return Err(loi_400("Địa chỉ URL không được để trống"));
    }
    if sach.chars().count() > TOI_DA_URL {
        return Err(loi_400(format!(
            "Địa chỉ URL quá dài (tối đa {TOI_DA_URL} ký tự)"
        )));
    }
    if sach.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return Err(loi_400(
            "Địa chỉ URL chứa ký tự không hợp lệ (khoảng trắng hoặc ký tự điều khiển)",
        ));
    }

    let Some((scheme_tho, sau_scheme)) = sach.split_once("://") else {
        return Err(loi_400("URL phải dùng giao thức http hoặc https"));
    };
    let scheme = scheme_tho.to_ascii_lowercase();
    if scheme != "http" && scheme != "https" {
        return Err(loi_400("URL phải dùng giao thức http hoặc https"));
    }

    let vi_tri_cat = sau_scheme
        .find(['/', '?', '#'])
        .unwrap_or(sau_scheme.len());
    let netloc = &sau_scheme[..vi_tri_cat];
    let duoi = &sau_scheme[vi_tri_cat..];

    if netloc.contains('@') {
        return Err(loi_400("URL không được chứa thông tin xác thực (user:pass)"));
    }

    let (path_tho, co_query, co_fragment) = if let Some((truoc_frag, _)) = duoi.split_once('#') {
        if let Some((truoc_q, _)) = truoc_frag.split_once('?') {
            (truoc_q, true, true)
        } else {
            (truoc_frag, false, true)
        }
    } else if let Some((truoc_q, _)) = duoi.split_once('?') {
        (truoc_q, true, false)
    } else {
        (duoi, false, false)
    };

    if co_query {
        return Err(loi_400("URL không được chứa tham số query (?…)"));
    }
    if co_fragment {
        return Err(loi_400("URL không được chứa đoạn neo (#…)"));
    }

    let authority = chuan_hoa_authority(netloc).ok_or_else(|| {
        loi_400("URL thiếu hoặc sai tên máy chủ / cổng (cổng 1–65535; tên máy chỉ chữ, số, «-», «.»)")
    })?;
    let path = path_tho.trim_end_matches('/');
    if !duong_hop_le(path) {
        return Err(loi_400(
            "Đường dẫn trong URL chỉ được gồm chữ, số, «-», «.», «_», «~», «/» và «%XX»",
        ));
    }

    Ok(format!("{scheme}://{authority}{path}"))
}

fn mot_gia_tri(headers: &HeaderMap, ten: &str) -> Option<String> {
    let mut tap = BTreeSet::new();
    for dong in headers.get_all(ten) {
        let Ok(s) = dong.to_str() else {
            return None;
        };
        for phan in s.split(',') {
            let trimmed = phan.trim();
            if !trimmed.is_empty() {
                tap.insert(trimmed.to_string());
            }
        }
    }
    if tap.len() == 1 {
        tap.into_iter().next()
    } else {
        None
    }
}

fn loc_header_proto(proto: Option<String>) -> Option<String> {
    let dau = proto?.to_ascii_lowercase();
    (dau == "http" || dau == "https").then_some(dau)
}

fn may_chu_cua_ket_noi(connect_addr: Option<SocketAddr>) -> String {
    if let Some(addr) = connect_addr {
        let ip = addr.ip().to_canonical();
        let ten = match ip {
            IpAddr::V6(v6) => format!("[{v6}]"),
            IpAddr::V4(v4) => v4.to_string(),
        };
        if addr.port() != 0_u16 {
            return format!("{ten}:{}", addr.port());
        }
        return ten;
    }
    "localhost".to_string()
}

pub(crate) fn suy_ra_dia_chi(
    state: &AppState,
    scheme_goc: Option<&str>,
    headers: &HeaderMap,
    connect_addr: Option<SocketAddr>,
) -> String {
    let mut scheme = match scheme_goc {
        Some("https") => "https".to_string(),
        _ => "http".to_string(),
    };
    let mut host = mot_gia_tri(headers, "host")
        .and_then(|v| chuan_hoa_authority(&v))
        .unwrap_or_else(|| may_chu_cua_ket_noi(connect_addr));

    if state.cau_hinh.xac_thuc_web.duoc_tin_proxy(connect_addr) {
        if let Some(x_proto) = loc_header_proto(mot_gia_tri(headers, "x-forwarded-proto")) {
            scheme = x_proto;
        }
        if let Some(x_host) = mot_gia_tri(headers, "x-forwarded-host")
            .and_then(|v| chuan_hoa_authority(&v))
        {
            host = x_host;
        }
    }

    format!("{scheme}://{host}")
}

fn parse_phan_so_c(s: &str) -> Option<u32> {
    if s.is_empty() {
        return None;
    }
    if let Some(hex) = s.strip_prefix("0x").or_else(|| s.strip_prefix("0X")) {
        if hex.is_empty() {
            return None;
        }
        u32::from_str_radix(hex, 16).ok()
    } else if s.len() > 1 && s.starts_with('0') {
        u32::from_str_radix(&s[1..], 8).ok()
    } else {
        s.parse::<u32>().ok()
    }
}

/// Hiểu IPv4 dạng cũ như `inet_aton` (`2130706433`, `127.1`, `0x7f.1`).
fn parse_ipv4_aton(s: &str) -> Option<Ipv4Addr> {
    let phan: Vec<&str> = s.split('.').collect();
    if phan.is_empty() || phan.len() > 4 {
        return None;
    }
    let mut gia_tri = Vec::with_capacity(phan.len());
    for p in &phan {
        gia_tri.push(parse_phan_so_c(p)?);
    }
    let ip_u32 = match gia_tri.as_slice() {
        [a] => *a,
        [a, b] if *a <= 0xff && *b <= 0x00ff_ffff => (a << 24) | b,
        [a, b, c] if *a <= 0xff && *b <= 0xff && *c <= 0xffff => (a << 24) | (b << 16) | c,
        [a, b, c, d] if *a <= 0xff && *b <= 0xff && *c <= 0xff && *d <= 0xff => {
            (a << 24) | (b << 16) | (c << 8) | d
        }
        _ => return None,
    };
    Some(Ipv4Addr::from(ip_u32))
}

fn la_global_v4(ip: Ipv4Addr) -> bool {
    let o = ip.octets();
    if ip.is_unspecified()
        || o[0] == 0
        || ip.is_loopback()
        || ip.is_private()
        || ip.is_link_local()
        || ip.is_multicast()
        || ip.is_broadcast()
        || ip.is_documentation()
        || o[0] >= 240
    {
        return false;
    }
    // CGNAT 100.64.0.0/10
    if o[0] == 100 && (o[1] & 0b1100_0000) == 64 {
        return false;
    }
    // IETF protocol assignments 192.0.0.0/24 và benchmark 198.18.0.0/15
    if (o[0] == 192 && o[1] == 0 && o[2] == 0) || (o[0] == 198 && (o[1] == 18 || o[1] == 19)) {
        return false;
    }
    true
}

fn la_global_v6(ip: Ipv6Addr) -> bool {
    if let Some(v4) = ip.to_ipv4_mapped() {
        return la_global_v4(v4);
    }
    let seg = ip.segments();
    let oct = ip.octets();
    if ip.is_unspecified() || ip.is_loopback() || ip.is_multicast() {
        return false;
    }
    // Link-local fe80::/10, ULA fc00::/7, documentation 2001:db8::/32
    if (seg[0] & 0xffc0) == 0xfe80
        || (oct[0] & 0xfe) == 0xfc
        || (seg[0] == 0x2001 && seg[1] == 0x0db8)
    {
        return false;
    }
    // Global unicast 2000::/3
    (seg[0] & 0xe000) == 0x2000
}

fn la_dia_chi_internet(host: &str) -> bool {
    let h = host
        .trim_start_matches('[')
        .trim_end_matches(']')
        .trim_end_matches('.')
        .to_ascii_lowercase();
    if h == "localhost" || h.ends_with(".localhost") || h.ends_with(".local") {
        return false;
    }
    if let Ok(ip) = h.parse::<IpAddr>() {
        return match ip {
            IpAddr::V4(v4) => la_global_v4(v4),
            IpAddr::V6(v6) => la_global_v6(v6),
        };
    }
    if let Some(v4) = parse_ipv4_aton(&h) {
        return la_global_v4(v4);
    }
    true
}

fn tach_scheme_va_host(url: &str) -> (&str, &str) {
    let Some((scheme, sau)) = url.split_once("://") else {
        return ("", "");
    };
    let netloc = sau.split(['/', '?', '#']).next().unwrap_or("");
    let host = if let Some(v6) = netloc.strip_prefix('[') {
        v6.split(']').next().unwrap_or("")
    } else {
        netloc.split(':').next().unwrap_or("")
    };
    (scheme, host)
}

fn kiem_tra_canh_bao(url: &str, dang_doan: bool) -> Vec<String> {
    let mut canh_bao = Vec::new();
    if dang_doan {
        canh_bao.push(
            "Địa chỉ đang được suy đoán từ yêu cầu hiện tại, hãy đặt địa chỉ chính thức qua PUT /api/dia-chi hoặc biến WEB2API_PUBLIC_URL.".to_string(),
        );
    }
    let (scheme, host) = tach_scheme_va_host(url);
    if scheme.eq_ignore_ascii_case("http") && la_dia_chi_internet(host) {
        canh_bao.push(
            "Đang chạy không mã hoá (HTTP công khai), khoá đi rõ chữ — đặt HTTPS (qua một dịch vụ đường hầm) trước khi đưa cho người ngoài.".to_string(),
        );
    }
    canh_bao
}

enum DocDiaChi {
    KhongCo,
    GiaTri(String),
    Hong,
}

fn doc_dia_chi_da_dat(state: &AppState) -> DocDiaChi {
    let Ok(p) = kho::duong_an_toan_trong_goc(&state.cau_hinh.data_dir, "dia_chi.json") else {
        return DocDiaChi::Hong;
    };
    let raw = match fs::read(&p) {
        Ok(b) => b,
        Err(e) if e.kind() == ErrorKind::NotFound => return DocDiaChi::KhongCo,
        Err(_) => return DocDiaChi::Hong,
    };
    let Ok(val) = serde_json::from_slice::<Value>(&raw) else {
        return DocDiaChi::Hong;
    };
    match val.as_object().and_then(|o| o.get("url")) {
        Some(Value::String(s)) => DocDiaChi::GiaTri(s.clone()),
        _ => DocDiaChi::Hong,
    }
}

fn lay_thong_tin_dia_chi(
    state: &AppState,
    scheme_goc: Option<&str>,
    headers: &HeaderMap,
    connect_addr: Option<SocketAddr>,
) -> Value {
    let mut hong = Vec::new();
    let mut url: Option<String> = None;
    let mut nguon: Option<&'static str> = None;

    match doc_dia_chi_da_dat(state) {
        DocDiaChi::KhongCo => {}
        DocDiaChi::Hong => {
            hong.push(
                "Tệp dia_chi.json trong thư mục dữ liệu bị hỏng — đã bỏ qua; đặt lại bằng PUT /api/dia-chi."
                    .to_string(),
            );
        }
        DocDiaChi::GiaTri(da_dat) => {
            if !da_dat.is_empty() {
                match kiem_tra_va_chuan_hoa_url(&da_dat) {
                    Ok(u) => {
                        url = Some(u);
                        nguon = Some("da_dat");
                    }
                    Err(e) => {
                        hong.push(format!(
                            "Địa chỉ trong dia_chi.json không hợp lệ ({e}) — đã bỏ qua; đặt lại bằng PUT /api/dia-chi."
                        ));
                    }
                }
            }
        }
    }

    if url.is_none()
        && let Some(tu_bien) = state
            .cau_hinh
            .xac_thuc_web
            .public_url
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
    {
        match kiem_tra_va_chuan_hoa_url(tu_bien) {
            Ok(u) => {
                url = Some(u);
                nguon = Some("bien_moi_truong");
            }
            Err(e) => {
                hong.push(format!(
                    "Biến WEB2API_PUBLIC_URL không hợp lệ ({e}) — đã bỏ qua."
                ));
            }
        }
    }

    let (url_cuoi, nguon_cuoi) = match (url, nguon) {
        (Some(u), Some(n)) => (u, n),
        _ => (
            suy_ra_dia_chi(state, scheme_goc, headers, connect_addr),
            "suy_ra",
        ),
    };
    let dang_doan = nguon_cuoi == "suy_ra";
    let mut canh_bao = hong;
    canh_bao.extend(kiem_tra_canh_bao(&url_cuoi, dang_doan));

    json!({
        "url": url_cuoi,
        "nguon": nguon_cuoi,
        "dang_doan": dang_doan,
        "tin_proxy": state.cau_hinh.xac_thuc_web.tin_proxy,
        "canh_bao": canh_bao,
    })
}

async fn xem_dia_chi(State(state): State<AppState>, req: Request) -> Response {
    if let Err(e) = can_quan_tri(&state, &req) {
        return loi_no_store(e);
    }
    let scheme = req.uri().scheme_str().map(str::to_string);
    let connect_addr = req
        .extensions()
        .get::<ConnectInfo<SocketAddr>>()
        .map(|ci| ci.0);
    json_no_store(lay_thong_tin_dia_chi(
        &state,
        scheme.as_deref(),
        req.headers(),
        connect_addr,
    ))
}

async fn dat_dia_chi(State(state): State<AppState>, req: Request) -> Response {
    if let Err(e) = can_quan_tri(&state, &req) {
        return loi_no_store(e);
    }
    let scheme = req.uri().scheme_str().map(str::to_string);
    let connect_addr = req
        .extensions()
        .get::<ConnectInfo<SocketAddr>>()
        .map(|ci| ci.0);
    let headers = req.headers().clone();

    let than = match doc_than_json_mac_dinh(&state, req).await {
        Ok(m) => m,
        Err(e) => return loi_no_store(e),
    };
    let Some(url_val) = than.get("url") else {
        return loi_no_store(loi_400(
            "Thân yêu cầu phải có trường «url» (chuỗi hoặc null)",
        ));
    };

    let duong_tep = match kho::duong_an_toan_trong_goc(&state.cau_hinh.data_dir, "dia_chi.json") {
        Ok(p) => p,
        Err(e) => {
            return loi_no_store(LoiApi::new(
                500_u16,
                format!("Không xác định được đường dẫn dia_chi.json: {e}"),
                Some("server_error"),
                Some("storage_error"),
            ));
        }
    };

    match url_val {
        Value::Null => {
            if let Err(e) = xoa_tep_neu_co(&duong_tep) {
                return loi_no_store(LoiApi::new(
                    500_u16,
                    format!("Không xoá được dia_chi.json: {e}"),
                    Some("server_error"),
                    Some("storage_error"),
                ));
            }
            state.xac_thuc_web.ghi_nhat_ky(
                &state,
                "quan_tri",
                "thong_tin",
                "Xoá địa chỉ truy cập đã đặt (đặt lại về tự động)",
                BTreeMap::new(),
            );
        }
        Value::String(s) => {
            let url_chuan = match kiem_tra_va_chuan_hoa_url(s) {
                Ok(u) => u,
                Err(e) => return loi_no_store(e),
            };
            let raw = match serde_json::to_vec(&json!({ "url": url_chuan })) {
                Ok(b) => b,
                Err(e) => {
                    return loi_no_store(LoiApi::new(
                        500_u16,
                        format!("Không tuần tự hoá được dia_chi.json: {e}"),
                        Some("server_error"),
                        Some("storage_error"),
                    ));
                }
            };
            if let Err(e) = ghi_nguyen_tu_quyen(&duong_tep, &raw, 0o644) {
                return loi_no_store(LoiApi::new(
                    500_u16,
                    format!("Không ghi được dia_chi.json: {e}"),
                    Some("server_error"),
                    Some("storage_error"),
                ));
            }
            let mut them = BTreeMap::new();
            them.insert("url".to_string(), Value::String(url_chuan.clone()));
            state.xac_thuc_web.ghi_nhat_ky(
                &state,
                "quan_tri",
                "thong_tin",
                &format!("Đổi địa chỉ truy cập thành công: {url_chuan}"),
                them,
            );
        }
        _ => {
            return loi_no_store(loi_400("Trường «url» phải là chuỗi hoặc null"));
        }
    }

    json_no_store(lay_thong_tin_dia_chi(
        &state,
        scheme.as_deref(),
        &headers,
        connect_addr,
    ))
}

async fn huong_dan_ket_noi(State(state): State<AppState>, req: Request) -> Response {
    if let Err(e) = can_quan_tri(&state, &req) {
        return loi_no_store(e);
    }
    let scheme = req.uri().scheme_str().map(str::to_string);
    let connect_addr = req
        .extensions()
        .get::<ConnectInfo<SocketAddr>>()
        .map(|ci| ci.0);
    let info = lay_thong_tin_dia_chi(&state, scheme.as_deref(), req.headers(), connect_addr);
    let url = info.get("url").and_then(Value::as_str).unwrap_or("http://localhost");
    let base_url = format!("{url}/v1");
    let canh_bao = info
        .get("canh_bao")
        .cloned()
        .unwrap_or_else(|| Value::Array(Vec::new()));

    let mau_curl = format!(
        "curl -s -H \"Authorization: Bearer <KHOÁ>\" \\\n  -H \"Content-Type: application/json\" \\\n  -d '{{\"model\": \"<tiền-tố>/<tên-model>\", \"messages\": [{{\"role\": \"user\", \"content\": \"Xin chào\"}}]}}' \\\n  {base_url}/chat/completions"
    );
    let mau_python = format!(
        "from openai import OpenAI\n\nclient = OpenAI(\n    base_url=\"{base_url}\",\n    api_key=\"<KHOÁ>\",\n)\ntra_loi = client.chat.completions.create(\n    model=\"<tiền-tố>/<tên-model>\",\n    messages=[{{\"role\": \"user\", \"content\": \"Xin chào\"}}],\n)\nprint(tra_loi.choices[0].message.content)"
    );

    let ung_dung = json!({
        "base_url": base_url,
        "api_key": "<KHOÁ>",
        "mo_ta": "Điền vào phần cấu hình OpenAI của ứng dụng khách (như Open WebUI, LibreChat, Cline, Cursor…).",
    });

    let trong_nha = json!({
        "base_url": "http://<IP-máy-chủ>:3031/v1",
        "curl": "curl -s -H \"Authorization: Bearer <KHOÁ>\" \\\n  -H \"Content-Type: application/json\" \\\n  -d '{\"model\": \"<tiền-tố>/<tên-model>\", \"messages\": [{\"role\": \"user\", \"content\": \"Xin chào\"}]}' \\\n  http://<IP-máy-chủ>:3031/v1/chat/completions",
        "python": "from openai import OpenAI\n\nclient = OpenAI(base_url=\"http://<IP-máy-chủ>:3031/v1\", api_key=\"<KHOÁ>\")\ntra_loi = client.chat.completions.create(\n    model=\"<tiền-tố>/<tên-model>\",\n    messages=[{\"role\": \"user\", \"content\": \"Xin chào\"}],\n)\nprint(tra_loi.choices[0].message.content)",
        "mo_ta": "Dùng trong mạng nội bộ (LAN). Thay <IP-máy-chủ> bằng địa chỉ IP của máy chạy web2api.",
    });

    let qua_domain = json!({
        "base_url": "https://<tên-miền>/v1",
        "curl": "curl -s -H \"Authorization: Bearer <KHOÁ>\" \\\n  -H \"Content-Type: application/json\" \\\n  -d '{\"model\": \"<tiền-tố>/<tên-model>\", \"messages\": [{\"role\": \"user\", \"content\": \"Xin chào\"}]}' \\\n  https://<tên-miền>/v1/chat/completions",
        "python": "from openai import OpenAI\n\nclient = OpenAI(base_url=\"https://<tên-miền>/v1\", api_key=\"<KHOÁ>\")\ntra_loi = client.chat.completions.create(\n    model=\"<tiền-tố>/<tên-model>\",\n    messages=[{\"role\": \"user\", \"content\": \"Xin chào\"}],\n)\nprint(tra_loi.choices[0].message.content)",
        "mo_ta": "Dùng qua Internet với HTTPS (ví dụ qua một đường hầm HTTPS/tunnel). Thay <tên-miền> bằng tên miền đã cấu hình.",
    });

    json_no_store(json!({
        "base_url": base_url,
        "curl": mau_curl,
        "python": mau_python,
        "ung_dung": ung_dung,
        "trong_nha": trong_nha,
        "qua_domain": qua_domain,
        "canh_bao": canh_bao,
    }))
}
