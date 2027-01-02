//! Đường truyền WebChannel `processSession` cho module `gemini_web` (clean-room).
//!
//! Cài đặt độc lập hoàn toàn bằng Rust thuần + `reqwest` + `sha1` + `base64` dựa trên
//! đặc tả giao thức WebChannel v8 + Protobuf wire format + ký `SAPISIDHASH`:
//!
//! 1. Bootstrap `GET /app`: trích xuất các trường `WIZ_global_data`
//!    (`SNlM0e`, `cfb2h`, `FdrFJe`, `TuX5cc`, `PI9WOb`, `d2zJAe`, `W3Yyqf`,
//!    `GK6dn`/`HUGLxb`, danh sách slug model).
//! 2. Kiểm tra an toàn URL `processSession` (chống SSRF / rò cookie sang máy
//!    chủ lạ khi HTML trang chủ bị đầu độc).
//! 3. Ký yêu cầu `SAPISIDHASH` / `SAPISID1PHASH` / `SAPISID3PHASH` (SHA-1)
//!    từ toàn bộ bộ cookie Google (`SAPISID`, `__Secure-1PAPISID`, `__Secure-3PAPISID`).
//! 4. Tạo 4 header model nhị phân Protobuf (`x-goog-ext-525001261-bin`,
//!    `x-goog-ext-73010989-bin`, `x-goog-ext-73010990-bin`, `x-goog-ext-525005358-bin`).
//! 5. Mở phiên WebChannel v8: `bind` (`count=0`) -> gọi dịch vụ phụ BotGuard
//!    (`goi_botguard_snapshot`) -> gửi khung ngữ cảnh `ofs=0` -> mở long-poll `GET`
//!    (`RID=rpc, TYPE=xmlhttp`) -> gửi khung prompt `ofs=1` -> tách khung
//!    `<số_byte>\n<JSON>` -> giải mã sự kiện protobuf -> phát delta văn bản ->
//!    gửi khung kết thúc `ofs=2` và `TYPE=terminate`.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::{self, Write as _};
use std::net::{IpAddr, SocketAddr};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use base64::{Engine as _, engine::general_purpose::STANDARD};
use reqwest::header::{AUTHORIZATION, ACCEPT, COOKIE, HeaderMap, REFERER, SET_COOKIE, USER_AGENT};
use serde_json::Value;
use sha1::{Digest, Sha1};

use super::client::{LoaiLoiGemini, LoiGeminiWeb};
use super::converter::{ModelKhaDung, tao_rid_khoi_dau, tao_uuid_v4_hoa, tao_zx};
use super::tep::TepDaTai;
use crate::ssrf::kiem_va_phan_giai_url;
use crate::thoi_gian::unix_now_secs;

/// Máy chủ web Gemini mặc định.
pub const NGUON_MAC_DINH: &str = "https://gemini.google.com";

/// Mã wire type chuẩn Protobuf.
pub const KIEU_VARINT: u8 = 0;
pub const KIEU_CO_DINH_64: u8 = 1;
pub const KIEU_DO_DAI: u8 = 2;
pub const KIEU_CO_DINH_32: u8 = 5;

/// Các capability id chuẩn do client web khai báo trong header model.
pub const KHA_NANG_CLIENT_MAC_DINH: &[u64] = &[4, 33, 22, 5, 6, 8, 16, 19, 20, 38, 41, 43, 52];

/// Trần bộ đệm tối đa cho bộ tách khung WebChannel (16 MiB).
pub const TOI_DA_BO_DEM_WEBCHANNEL: usize = 16 * 1024 * 1024;

/// Giới hạn độ sâu lồng tối đa khi giải mã/duyệt cấu trúc để chống đệ quy vô hạn.
const GIOI_HAN_DO_SAU: usize = 64;

/// Danh sách mã lỗi số biểu thị hết hạn mức trên khung WebChannel.
const MA_HAN_MUC_SO: &[i64] = &[
    1023, 1030, 1031, 1032, 1036, 1037, 1053, 1055, 1056, 1058, 1061, 1062, 1068, 1069, 1071,
    1075, 1087, 1093, 1094, 1161, 1173, 1214,
];

/// Kiểm tra mã lỗi số có thuộc nhóm giới hạn hạn mức hay không.
pub fn la_ma_han_muc(ma: i64) -> bool {
    MA_HAN_MUC_SO.contains(&ma)
}

/// Trần đọc phản hồi HTTP nội bộ cho `/app`, `bind` và BotGuard (1 MiB cho JSON BotGuard).
const TOI_DA_PHAN_HOI_BOTGUARD: usize = 1024 * 1024;

// ---------------------------------------------------------------------------
// 1. Bộ mã hoá / giải mã Protobuf wire tối thiểu.
// ---------------------------------------------------------------------------

/// Giá trị một trường trong thông điệp Protobuf wire.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GiaTriProto {
    Varint(u64),
    Bytes(Vec<u8>),
    Fixed64(u64),
    Fixed32(u32),
    Message(BTreeMap<u32, Vec<GiaTriProto>>),
}

/// Bản tin Protobuf dạng ánh xạ `{số_trường: danh_sách_giá_trị}` hỗ trợ repeated fields.
pub type BanTinProto = BTreeMap<u32, Vec<GiaTriProto>>;

/// Mã hoá số nguyên không dấu thành chuỗi byte varint base-128.
pub fn ma_hoa_varint(mut gia_tri: u64) -> Vec<u8> {
    let mut ra = Vec::with_capacity(10);
    while gia_tri > 0x7F {
        ra.push(((gia_tri & 0x7F) as u8) | 0x80);
        gia_tri >>= 7;
    }
    ra.push(gia_tri as u8);
    ra
}

/// Đọc một varint base-128 tại `vi_tri`; trả `(gia_tri, vi_tri_ke)`.
pub fn doc_varint(bo_dem: &[u8], mut vi_tri: usize) -> Result<(u64, usize), String> {
    let mut gia_tri = 0_u64;
    let mut dich = 0_u32;
    let tong = bo_dem.len();
    while vi_tri < tong {
        let b = bo_dem[vi_tri];
        vi_tri += 1;
        gia_tri |= u64::from(b & 0x7F) << dich;
        if (b & 0x80) == 0 {
            return Ok((gia_tri, vi_tri));
        }
        dich += 7;
        if dich > 63 {
            return Err("Varint vượt quá 64 bit".to_string());
        }
    }
    Err("Varint bị cắt cụt".to_string())
}

fn ma_hoa_muc_proto(so_truong: u32, gia_tri: &GiaTriProto, ra: &mut Vec<u8>) {
    let truong_u64 = u64::from(so_truong);
    match gia_tri {
        GiaTriProto::Varint(v) => {
            ra.extend_from_slice(&ma_hoa_varint((truong_u64 << 3) | u64::from(KIEU_VARINT)));
            ra.extend_from_slice(&ma_hoa_varint(*v));
        }
        GiaTriProto::Bytes(du_lieu) => {
            ra.extend_from_slice(&ma_hoa_varint((truong_u64 << 3) | u64::from(KIEU_DO_DAI)));
            ra.extend_from_slice(&ma_hoa_varint(du_lieu.len() as u64));
            ra.extend_from_slice(du_lieu);
        }
        GiaTriProto::Fixed64(v) => {
            ra.extend_from_slice(&ma_hoa_varint((truong_u64 << 3) | u64::from(KIEU_CO_DINH_64)));
            ra.extend_from_slice(&v.to_le_bytes());
        }
        GiaTriProto::Fixed32(v) => {
            ra.extend_from_slice(&ma_hoa_varint((truong_u64 << 3) | u64::from(KIEU_CO_DINH_32)));
            ra.extend_from_slice(&v.to_le_bytes());
        }
        GiaTriProto::Message(sub) => {
            let du_lieu = ma_hoa_proto(sub);
            ra.extend_from_slice(&ma_hoa_varint((truong_u64 << 3) | u64::from(KIEU_DO_DAI)));
            ra.extend_from_slice(&ma_hoa_varint(du_lieu.len() as u64));
            ra.extend_from_slice(&du_lieu);
        }
    }
}

/// Mã hoá `BanTinProto` thành chuỗi byte Protobuf wire.
pub fn ma_hoa_proto(ban_tin: &BanTinProto) -> Vec<u8> {
    let mut ra = Vec::new();
    for (&so_truong, ds_gia_tri) in ban_tin {
        for gia_tri in ds_gia_tri {
            ma_hoa_muc_proto(so_truong, gia_tri, &mut ra);
        }
    }
    ra
}

/// Giải mã chuỗi byte Protobuf wire thành `BanTinProto`.
pub fn giai_ma_proto(du_lieu: &[u8]) -> Result<BanTinProto, String> {
    giai_ma_proto_voi_do_sau(du_lieu, 0)
}

fn giai_ma_proto_voi_do_sau(du_lieu: &[u8], do_sau: usize) -> Result<BanTinProto, String> {
    if do_sau > GIOI_HAN_DO_SAU {
        return Err("Độ sâu lồng Protobuf vượt giới hạn cho phép".to_string());
    }
    let mut truong = BanTinProto::new();
    let mut vi_tri = 0_usize;
    let tong = du_lieu.len();
    while vi_tri < tong {
        let (khoa, sau_khoa) = doc_varint(du_lieu, vi_tri)?;
        vi_tri = sau_khoa;
        let so_truong_u64 = khoa >> 3;
        if so_truong_u64 == 0 || so_truong_u64 > u64::from(u32::MAX) {
            return Err("Số trường protobuf không hợp lệ".to_string());
        }
        let so_truong = so_truong_u64 as u32;
        let loai = (khoa & 0x07) as u8;

        let gia_tri = match loai {
            KIEU_VARINT => {
                let (v, sau) = doc_varint(du_lieu, vi_tri)?;
                vi_tri = sau;
                GiaTriProto::Varint(v)
            }
            KIEU_DO_DAI => {
                let (do_dai_u64, sau_len) = doc_varint(du_lieu, vi_tri)?;
                let do_dai = usize::try_from(do_dai_u64)
                    .map_err(|_| "Độ dài trường protobuf vượt giới hạn bộ nhớ".to_string())?;
                let ket_thuc = sau_len
                    .checked_add(do_dai)
                    .ok_or_else(|| "Trường length-delimited bị tràn số".to_string())?;
                if ket_thuc > tong {
                    return Err("Trường length-delimited bị cắt cụt".to_string());
                }
                let slice = du_lieu[sau_len..ket_thuc].to_vec();
                vi_tri = ket_thuc;
                GiaTriProto::Bytes(slice)
            }
            KIEU_CO_DINH_64 => {
                let ket_thuc = vi_tri
                    .checked_add(8)
                    .ok_or_else(|| "Trường fixed64 bị cắt cụt".to_string())?;
                if ket_thuc > tong {
                    return Err("Trường fixed64 bị cắt cụt".to_string());
                }
                let mut buf = [0_u8; 8];
                buf.copy_from_slice(&du_lieu[vi_tri..ket_thuc]);
                vi_tri = ket_thuc;
                GiaTriProto::Fixed64(u64::from_le_bytes(buf))
            }
            KIEU_CO_DINH_32 => {
                let ket_thuc = vi_tri
                    .checked_add(4)
                    .ok_or_else(|| "Trường fixed32 bị cắt cụt".to_string())?;
                if ket_thuc > tong {
                    return Err("Trường fixed32 bị cắt cụt".to_string());
                }
                let mut buf = [0_u8; 4];
                buf.copy_from_slice(&du_lieu[vi_tri..ket_thuc]);
                vi_tri = ket_thuc;
                GiaTriProto::Fixed32(u32::from_le_bytes(buf))
            }
            _ => return Err(format!("Wire type không hỗ trợ: {loai}")),
        };

        truong.entry(so_truong).or_default().push(gia_tri);
    }
    Ok(truong)
}

fn lay_truong_dau(ban_tin: &BanTinProto, so_truong: u32) -> Option<&GiaTriProto> {
    ban_tin.get(&so_truong).and_then(|ds| ds.first())
}

/// Đi theo đường dẫn số trường, tự giải mã bản tin lồng khi gặp `Bytes`.
pub fn lay_duong_dan_proto(ban_tin: &BanTinProto, duong_dan: &[u32]) -> Option<GiaTriProto> {
    if duong_dan.is_empty() {
        return Some(GiaTriProto::Message(ban_tin.clone()));
    }
    if duong_dan.len() > GIOI_HAN_DO_SAU {
        return None;
    }
    let mut hien_tai_owned: Option<GiaTriProto> = None;
    for (idx, &so_truong) in duong_dan.iter().enumerate() {
        let map_ref = match hien_tai_owned.as_ref() {
            None => ban_tin,
            Some(GiaTriProto::Message(m)) => m,
            Some(_) => return None,
        };
        let gia_tri = lay_truong_dau(map_ref, so_truong)?;
        let ke_tiep = match gia_tri {
            GiaTriProto::Bytes(b) => {
                let sub = giai_ma_proto_voi_do_sau(b, idx + 1).ok()?;
                GiaTriProto::Message(sub)
            }
            other => {
                if idx + 1 < duong_dan.len() && !matches!(other, GiaTriProto::Message(_)) {
                    return None;
                }
                other.clone()
            }
        };
        hien_tai_owned = Some(ke_tiep);
    }
    hien_tai_owned
}

/// Lấy trường cuối theo `duong_dan` và giải mã UTF-8 (không giải mã lồng lớp cuối).
pub fn lay_chuoi_proto(ban_tin: &BanTinProto, duong_dan: &[u32]) -> Option<String> {
    let (&cuoi, dau) = duong_dan.split_last()?;
    let sub_owned: BanTinProto;
    let cha: &BanTinProto = if dau.is_empty() {
        ban_tin
    } else {
        match lay_duong_dan_proto(ban_tin, dau)? {
            GiaTriProto::Message(m) => {
                sub_owned = m;
                &sub_owned
            }
            _ => return None,
        }
    };
    match lay_truong_dau(cha, cuoi)? {
        GiaTriProto::Bytes(b) => String::from_utf8(b.clone()).ok(),
        _ => None,
    }
}

fn them_varint(ban_tin: &mut BanTinProto, so_truong: u32, gia_tri: u64) {
    ban_tin
        .entry(so_truong)
        .or_default()
        .push(GiaTriProto::Varint(gia_tri));
}

fn them_bytes(ban_tin: &mut BanTinProto, so_truong: u32, du_lieu: Vec<u8>) {
    ban_tin
        .entry(so_truong)
        .or_default()
        .push(GiaTriProto::Bytes(du_lieu));
}

fn them_chuoi(ban_tin: &mut BanTinProto, so_truong: u32, chuoi: &str) {
    them_bytes(ban_tin, so_truong, chuoi.as_bytes().to_vec());
}

fn them_msg(ban_tin: &mut BanTinProto, so_truong: u32, sub: BanTinProto) {
    ban_tin
        .entry(so_truong)
        .or_default()
        .push(GiaTriProto::Message(sub));
}

// ---------------------------------------------------------------------------
// 2. Tách full cookie + ký yêu cầu SAPISIDHASH.
// ---------------------------------------------------------------------------

fn lam_sach_chuoi_cookie(s: &str) -> String {
    s.trim().chars().filter(|&c| !c.is_control()).collect()
}

/// Tách mọi cặp `ten=gia_tri` từ chuỗi header `Cookie` thô.
pub fn tach_tat_ca_cookie(chuoi: &str) -> BTreeMap<String, String> {
    let mut ket_qua = BTreeMap::new();
    for phan in chuoi.split(';') {
        let phan = phan.trim();
        if phan.is_empty() {
            continue;
        }
        let Some((ten_raw, gia_tri_raw)) = phan.split_once('=') else {
            continue;
        };
        let ten = lam_sach_chuoi_cookie(ten_raw);
        let gia_tri = lam_sach_chuoi_cookie(gia_tri_raw.trim().trim_matches('"'));
        if !ten.is_empty() && !gia_tri.is_empty() {
            ket_qua.insert(ten, gia_tri);
        }
    }
    ket_qua
}

/// Ghép bộ cookie thành chuỗi giá trị cho header `Cookie`.
pub fn tao_header_cookie(cookies: &BTreeMap<String, String>) -> String {
    cookies
        .iter()
        .filter(|(k, v)| !k.is_empty() && !v.is_empty())
        .map(|(k, v)| format!("{k}={v}"))
        .collect::<Vec<_>>()
        .join("; ")
}

/// Đọc ngày hết hạn cookie theo các thành phần ngày, tháng, năm và giờ GMT.
fn doc_han_cookie(raw: &str) -> Option<i64> {
    let mut ngay = None;
    let mut thang = None;
    let mut nam = None;
    let mut gio = None;
    let cac_thang = [
        "jan", "feb", "mar", "apr", "may", "jun",
        "jul", "aug", "sep", "oct", "nov", "dec",
    ];
    for muc in raw.split(|c: char| {
        matches!(c, '\t' | ' '..='/' | ';'..='@' | '['..='`' | '{'..='~')
    }).filter(|s| !s.is_empty()) {
        if gio.is_none() && muc.contains(':') {
            let mut ds = muc.split(':');
            let doc_so = |s: &str| {
                (s.len() <= 2 && s.bytes().all(|b| b.is_ascii_digit()))
                    .then(|| s.parse::<i64>().ok()).flatten()
            };
            let h = doc_so(ds.next()?)?;
            let m = doc_so(ds.next()?)?;
            let s = doc_so(ds.next()?)?;
            if ds.next().is_some() || h > 23 || m > 59 || s > 59 {
                return None;
            }
            gio = Some(h * 3600 + m * 60 + s);
        } else if thang.is_none()
            && let Some(t) = cac_thang.iter().position(|t| muc.eq_ignore_ascii_case(t))
        {
            thang = Some(t);
        } else if muc.bytes().all(|b| b.is_ascii_digit()) {
            if ngay.is_none() && muc.len() <= 2 {
                ngay = muc.parse::<i64>().ok();
            } else if nam.is_none() && (2..=4).contains(&muc.len()) {
                nam = muc.parse::<i64>().ok();
            }
        }
    }
    let nam = match nam? {
        n @ 0..=69 => n + 2000,
        n @ 70..=99 => n + 1900,
        n => n,
    };
    let thang = thang?;
    let ngay = ngay?;
    let nhuan = nam % 4 == 0 && (nam % 100 != 0 || nam % 400 == 0);
    let so_ngay = [31_i64, 28 + i64::from(nhuan), 31, 30, 31, 30, 31, 31, 30, 31, 30, 31];
    if nam < 1601 || ngay < 1 || ngay > so_ngay[thang] {
        return None;
    }
    let truoc_nam = |n: i64| {
        let n = n - 1;
        n * 365 + n / 4 - n / 100 + n / 400
    };
    let ngay_unix = truoc_nam(nam) - truoc_nam(1970)
        + so_ngay[..thang].iter().sum::<i64>() + ngay - 1;
    Some(ngay_unix * 86400 + gio?)
}

/// Max-Age hợp lệ được ưu tiên hơn Expires.
fn cookie_da_het_han(raw: &str) -> bool {
    let mut max_age = None;
    let mut expires = None;
    for muc in raw.split(';').skip(1) {
        let Some((ten, gia_tri)) = muc.split_once('=') else {
            continue;
        };
        let gia_tri = gia_tri.trim();
        if ten.trim().eq_ignore_ascii_case("Max-Age") {
            let so = gia_tri.strip_prefix('-').unwrap_or(gia_tri);
            if !so.is_empty() && so.bytes().all(|b| b.is_ascii_digit()) {
                max_age = Some(gia_tri.starts_with('-') || so.bytes().all(|b| b == b'0'));
            }
        } else if ten.trim().eq_ignore_ascii_case("Expires")
            && let Some(han) = doc_han_cookie(gia_tri)
        {
            expires = Some(han);
        }
    }
    max_age.unwrap_or_else(|| expires.is_some_and(|han| han <= unix_now_secs()))
}

/// Cập nhật bộ cookie từ các header `Set-Cookie` trong phản hồi HTTP.
pub fn cap_nhat_cookies_tu_set_cookie(
    headers: &HeaderMap,
    cookies: &mut BTreeMap<String, String>,
) {
    for hv in headers.get_all(SET_COOKIE) {
        let Ok(raw) = hv.to_str() else {
            continue;
        };
        let phan_dau = raw.split(';').next().unwrap_or("").trim();
        let Some((ten_raw, gia_tri_raw)) = phan_dau.split_once('=') else {
            continue;
        };
        let ten = lam_sach_chuoi_cookie(ten_raw);
        let gia_tri = lam_sach_chuoi_cookie(gia_tri_raw.trim().trim_matches('"'));
        if ten.is_empty() {
            continue;
        }
        if gia_tri.is_empty() || cookie_da_het_han(raw) {
            cookies.remove(&ten);
        } else {
            cookies.insert(ten, gia_tri);
        }
    }
}

fn bam_sapisid(tien_to_nguon: &str, ts: i64, gia_tri: &str, nguon: &str) -> String {
    // SAPISIDHASH là cơ chế ký cố định của giao thức web Google (không dùng lưu mật khẩu).
    let thong_diep = format!("{tien_to_nguon}{ts} {gia_tri} {nguon}");
    let digest = Sha1::digest(thong_diep.as_bytes());
    let mut hex = String::with_capacity(40);
    for &byte in digest.as_slice() {
        let _ = write!(hex, "{byte:02x}");
    }
    hex
}

/// Tạo giá trị header `Authorization` dạng `SAPISIDHASH` / `SAPISID1PHASH` / `SAPISID3PHASH`.
///
/// Trả chuỗi rỗng nếu bộ cookie không có `SAPISID`.
pub fn tao_header_uy_quyen(
    cookies: &BTreeMap<String, String>,
    nguon: &str,
    ma_nguon: Option<&str>,
    thoi_diem: Option<i64>,
) -> String {
    let Some(sapisid) = cookies.get("SAPISID").filter(|s| !s.is_empty()) else {
        return String::new();
    };
    let ts = thoi_diem.unwrap_or_else(unix_now_secs);
    let tien_to_nguon = match ma_nguon {
        Some(m) if !m.is_empty() => format!("{m} "),
        _ => String::new(),
    };

    let mut cac_phan = vec![format!(
        "SAPISIDHASH {ts}_{}_u",
        bam_sapisid(&tien_to_nguon, ts, sapisid, nguon)
    )];
    for (ten_cookie, nhan) in [
        ("__Secure-1PAPISID", "SAPISID1PHASH"),
        ("__Secure-3PAPISID", "SAPISID3PHASH"),
    ] {
        if let Some(gia_tri) = cookies.get(ten_cookie).filter(|s| !s.is_empty()) {
            cac_phan.push(format!(
                "{nhan} {ts}_{}_u",
                bam_sapisid(&tien_to_nguon, ts, gia_tri, nguon)
            ));
        }
    }
    cac_phan.join(" ")
}

// ---------------------------------------------------------------------------
// 3. Bootstrap từ HTML /app + kiểm tra an toàn URL processSession.
// ---------------------------------------------------------------------------

/// Các tham số bootstrap trích xuất từ trang `/app`.
#[derive(Clone, PartialEq, Eq)]
pub struct ThongTinPhienMoi {
    pub snlm0e: String,
    pub build_label: String,
    pub session_id: String,
    pub ngon_ngu: String,
    pub server_token: String,
    pub api_key: String,
    pub w3yyqf: String,
    pub process_session_base_url: Option<String>,
    /// Nơi nhận tệp tải lên do trang khai.
    pub tai_len_url: Option<String>,
    pub kenh_tai_len: String,
    pub client_pctx: String,
    pub model_slugs: Vec<String>,
    pub rotation_settings: Option<super::client::CauHinhXoayCookie>,
}

impl fmt::Debug for ThongTinPhienMoi {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ThongTinPhienMoi")
            .field("snlm0e", &"***")
            .field("build_label", &self.build_label)
            .field("session_id", &self.session_id)
            .field("ngon_ngu", &self.ngon_ngu)
            .field("server_token", &"***")
            .field("api_key", &"***")
            .field("w3yyqf", &"***")
            .field("process_session_base_url", &self.process_session_base_url)
            .field("model_slugs", &self.model_slugs)
            .field("rotation_settings", &self.rotation_settings)
            .finish()
    }
}

fn giai_escape_json(gia_tri: &str) -> String {
    let wrapped = format!("\"{gia_tri}\"");
    if let Ok(s) = serde_json::from_str::<String>(&wrapped) {
        s
    } else {
        gia_tri.replace("\\/", "/")
    }
}

fn bo_qua_khoang_trang(bytes: &[u8], mut pos: usize) -> usize {
    while pos < bytes.len() && bytes[pos].is_ascii_whitespace() {
        pos += 1;
    }
    pos
}

fn tim_gia_tri_chuoi_json(html: &str, khoa: &str) -> Option<String> {
    let bytes = html.as_bytes();
    let mau = format!("\"{khoa}\"");
    for (idx, _) in html.match_indices(&mau) {
        let mut pos = bo_qua_khoang_trang(bytes, idx + mau.len());
        if bytes.get(pos) != Some(&b':') {
            continue;
        }
        pos = bo_qua_khoang_trang(bytes, pos + 1);
        if bytes.get(pos) != Some(&b'"') {
            continue;
        }
        let bat_dau = pos + 1;
        pos = bat_dau;
        while pos < bytes.len() {
            let b = bytes[pos];
            if b == b'"' {
                return Some(giai_escape_json(&html[bat_dau..pos]));
            }
            if b == b'\\' {
                pos += 1;
                if let Some(ch) = html[pos..].chars().next() {
                    pos += ch.len_utf8();
                } else {
                    break;
                }
                continue;
            }
            pos += 1;
        }
    }
    None
}

fn tim_w3yyqf(html: &str) -> Option<String> {
    let bytes = html.as_bytes();
    let khoa = "W3Yyqf";
    for (idx, _) in html.match_indices(khoa) {
        if idx == 0 || bytes[idx - 1] != b'"' {
            continue;
        }
        let mut pos = idx + khoa.len();
        if bytes.get(pos) == Some(&b'\\') {
            pos += 1;
        }
        if bytes.get(pos) != Some(&b'"') {
            continue;
        }
        pos = bo_qua_khoang_trang(bytes, pos + 1);
        if bytes.get(pos) != Some(&b':') {
            continue;
        }
        pos = bo_qua_khoang_trang(bytes, pos + 1);
        if bytes.get(pos) == Some(&b'\\') {
            pos += 1;
        }
        if bytes.get(pos) != Some(&b'"') {
            continue;
        }
        let bat_dau = pos + 1;
        pos = bat_dau;
        while pos < bytes.len() && bytes[pos].is_ascii_digit() {
            pos += 1;
        }
        if pos - bat_dau < 20 {
            continue;
        }
        let ket_thuc_so = pos;
        if bytes.get(pos) == Some(&b'\\') {
            pos += 1;
        }
        if bytes.get(pos) == Some(&b'"') {
            return Some(html[bat_dau..ket_thuc_so].to_string());
        }
    }
    None
}

fn tim_url_co_the_escape(html: &str, khoa: &str) -> Option<String> {
    let bytes = html.as_bytes();
    for (idx, _) in html.match_indices(khoa) {
        if idx == 0 || bytes[idx - 1] != b'"' {
            continue;
        }
        let mut pos = idx + khoa.len();
        if bytes.get(pos) == Some(&b'\\') {
            pos += 1;
        }
        if bytes.get(pos) != Some(&b'"') {
            continue;
        }
        pos = bo_qua_khoang_trang(bytes, pos + 1);
        if bytes.get(pos) != Some(&b':') {
            continue;
        }
        pos = bo_qua_khoang_trang(bytes, pos + 1);
        let co_escape_mo = if bytes.get(pos) == Some(&b'\\') {
            pos += 1;
            true
        } else {
            false
        };
        if bytes.get(pos) != Some(&b'"') {
            continue;
        }
        let bat_dau = pos + 1;
        pos = bat_dau;
        let mut ket_thuc: Option<usize> = None;
        while pos < bytes.len() {
            let b = bytes[pos];
            if b == b'"' {
                ket_thuc = Some(pos);
                break;
            }
            if b == b'\\' {
                if co_escape_mo && bytes.get(pos + 1) == Some(&b'"') {
                    ket_thuc = Some(pos);
                    break;
                }
                pos += 1;
                if let Some(ch) = html[pos..].chars().next() {
                    pos += ch.len_utf8();
                } else {
                    break;
                }
                continue;
            }
            pos += 1;
        }
        let Some(end) = ket_thuc else {
            continue;
        };
        let raw = &html[bat_dau..end];
        if raw.is_empty() {
            continue;
        }
        let mut sach = giai_escape_json(raw);
        if !sach.starts_with("http://") && !sach.starts_with("https://") {
            sach = sach.replace("\\/", "/");
        }
        if sach.starts_with("http://") || sach.starts_with("https://") {
            return Some(sach);
        }
    }
    None
}

fn la_model_slug_hop_le(slug: &str) -> bool {
    let Some(phan_sau) = slug.strip_prefix("gemini-") else {
        return false;
    };
    let bytes = phan_sau.as_bytes();
    let mut i = 0_usize;
    let mut dem_so_dau = 0_usize;
    while i < bytes.len() && bytes[i].is_ascii_digit() {
        i += 1;
        dem_so_dau += 1;
    }
    if dem_so_dau == 0 {
        return false;
    }
    if bytes.get(i) == Some(&b'.') {
        i += 1;
        let mut dem_so_phu = 0_usize;
        while i < bytes.len() && bytes[i].is_ascii_digit() {
            i += 1;
            dem_so_phu += 1;
        }
        if dem_so_phu == 0 {
            return false;
        }
    }
    if bytes.get(i) != Some(&b'-') {
        return false;
    }
    i += 1;
    if i >= bytes.len() {
        return false;
    }
    bytes[i..]
        .iter()
        .all(|&b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

fn tim_model_slugs(html: &str) -> Vec<String> {
    let mut tap = BTreeSet::new();
    let bytes = html.as_bytes();
    for (idx, _) in html.match_indices("\"gemini-") {
        let bat_dau = idx + 1;
        let mut pos = bat_dau;
        while pos < bytes.len() && bytes[pos] != b'"' && bytes[pos] != b'\\' {
            pos += 1;
        }
        if bytes.get(pos) == Some(&b'"') {
            let ung_vien = &html[bat_dau..pos];
            if la_model_slug_hop_le(ung_vien) {
                tap.insert(ung_vien.to_string());
            }
        }
    }
    tap.into_iter().collect()
}

/// Bóc thông tin phiên `WIZ_global_data` từ HTML `/app`.
///
/// Thiếu `SNlM0e` -> trả `None` để tầng gọi báo lỗi cấu trúc.
pub fn trich_thong_tin_phien(html: &str) -> Option<ThongTinPhienMoi> {
    trich_thong_tin_phien_voi_origin(html, NGUON_MAC_DINH, false)
}

/// Bóc thông tin phiên `WIZ_global_data` từ HTML `/app` với tuỳ chọn loopback cho URL xoay cookie.
pub fn trich_thong_tin_phien_voi_origin(
    html: &str,
    origin: &str,
    cho_phep_loopback: bool,
) -> Option<ThongTinPhienMoi> {
    let snlm0e = tim_gia_tri_chuoi_json(html, "SNlM0e")?;
    let build_label = tim_gia_tri_chuoi_json(html, "cfb2h").unwrap_or_default();
    let session_id = tim_gia_tri_chuoi_json(html, "FdrFJe").unwrap_or_default();
    let ngon_ngu = tim_gia_tri_chuoi_json(html, "TuX5cc")
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "vi".to_string());
    let server_token = tim_gia_tri_chuoi_json(html, "PI9WOb").unwrap_or_default();
    let api_key = tim_gia_tri_chuoi_json(html, "d2zJAe").unwrap_or_default();
    let w3yyqf = tim_w3yyqf(html).unwrap_or_default();
    let process_session_base_url =
        tim_url_co_the_escape(html, "GK6dn").or_else(|| tim_url_co_the_escape(html, "HUGLxb"));
    let model_slugs = tim_model_slugs(html);
    let rotation_settings =
        super::client::phan_tich_cau_hinh_xoay_tu_html_voi_tuy_chon(html, origin, cho_phep_loopback);

    Some(ThongTinPhienMoi {
        snlm0e,
        build_label,
        session_id,
        ngon_ngu,
        server_token,
        api_key,
        w3yyqf,
        process_session_base_url,
        tai_len_url: tim_url_co_the_escape(html, "h1eoVe"),
        kenh_tai_len: tim_gia_tri_chuoi_json(html, "qKIAYe").filter(|s| chuoi_an_toan_header(s)).unwrap_or_default(),
        client_pctx: tim_gia_tri_chuoi_json(html, "Ylro7b").filter(|s| chuoi_an_toan_header(s)).unwrap_or_default(),
        model_slugs,
        rotation_settings,
    })
}

/// Kiểm tra an toàn URL `processSession` trích từ HTML trước khi gửi cookie.
///
/// - Nếu `url_trich` rỗng: dùng chính `url_goc_trang`.
/// - Nếu `url_goc_trang` là `https://gemini.google.com` (hoặc miền `.google.com`):
///   chỉ cho phép `https` tới đúng `gemini.google.com`, `*.google.com` hoặc
///   `*.googleapis.com` (không userinfo) để chặn HTML độc lái cookie đi nơi khác.
/// - Nếu `url_goc_trang` là địa chỉ kiểm thử tuỳ chỉnh: chỉ cho phép đúng cùng
///   `(scheme, host, port)` với `url_goc_trang`.
pub fn kiem_url_process_session(
    url_goc_trang: &str,
    url_trich: Option<&str>,
) -> Result<String, String> {
    let goc_raw = url_goc_trang.trim();
    let goc_sach = if goc_raw.is_empty() {
        NGUON_MAC_DINH
    } else {
        goc_raw.trim_end_matches('/')
    };
    let parsed_goc = reqwest::Url::parse(goc_sach)
        .map_err(|e| format!("URL gốc không hợp lệ: {e}"))?;

    let Some(dich_tho) = url_trich.map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok(format!("{goc_sach}/v1/processSession"));
    };

    let parsed = reqwest::Url::parse(dich_tho)
        .map_err(|_| "URL processSession thiếu scheme hoặc hostname hợp lệ".to_string())?;
    if parsed.scheme() != "http" && parsed.scheme() != "https" {
        return Err("URL processSession thiếu scheme hoặc hostname hợp lệ".to_string());
    }
    let Some(host_dich_raw) = parsed.host_str() else {
        return Err("URL processSession thiếu scheme hoặc hostname hợp lệ".to_string());
    };
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err("URL processSession không được chứa thông tin đăng nhập".to_string());
    }

    let host_dich = host_dich_raw.to_ascii_lowercase();
    let host_goc = parsed_goc.host_str().unwrap_or("").to_ascii_lowercase();
    let la_mien_that = parsed_goc.scheme() == "https"
        && (host_goc == "gemini.google.com" || host_goc.ends_with(".google.com"));

    if la_mien_that {
        let hop_le = parsed.scheme() == "https"
            && parsed.port().is_none_or(|p| p == 443_u16)
            && (host_dich == "gemini.google.com"
                || host_dich.ends_with(".google.com")
                || host_dich.ends_with(".googleapis.com"));
        if !hop_le {
            return Err("URL processSession trỏ ra ngoài miền Google được phép".to_string());
        }
    } else if (
        parsed.scheme(),
        host_dich.as_str(),
        parsed.port_or_known_default(),
    ) != (
        parsed_goc.scheme(),
        host_goc.as_str(),
        parsed_goc.port_or_known_default(),
    ) {
        return Err("URL processSession không khớp máy chủ kiểm thử gốc".to_string());
    }

    let mut ket_qua = parsed.clone();
    ket_qua.set_query(None);
    ket_qua.set_fragment(None);
    let duong = parsed.path().trim_end_matches('/');
    let duong_moi = if duong.ends_with("/v1/processSession") {
        duong.to_string()
    } else {
        format!("{duong}/v1/processSession")
    };
    ket_qua.set_path(&duong_moi);
    Ok(ket_qua.to_string())
}

// ---------------------------------------------------------------------------
// 4. Header model nhị phân Protobuf (`*-bin`).
// ---------------------------------------------------------------------------

fn now_millis() -> u64 {
    match SystemTime::now().duration_since(UNIX_EPOCH) {
        Ok(d) => u64::try_from(d.as_millis()).unwrap_or(u64::MAX),
        Err(_) => 0_u64,
    }
}

fn goi_duration_100ms() -> BanTinProto {
    let mut msg = BanTinProto::new();
    them_varint(&mut msg, 1, 0_u64);
    them_varint(&mut msg, 2, 100_000_000_u64);
    msg
}

fn goi_timestamp(epoch_ms: u64) -> BanTinProto {
    let mut msg = BanTinProto::new();
    them_varint(&mut msg, 1, epoch_ms / 1000_u64);
    them_varint(&mut msg, 2, (epoch_ms % 1000_u64) * 1_000_000_u64);
    msg
}

/// Mức suy luận do người dùng chọn (tương ứng trường protobuf `81`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MucSuyLuan {
    Thap = 1,
    TrungBinh = 4,
    Cao = 2,
}

impl MucSuyLuan {
    /// Trả giá trị số nguyên protobuf cho trường `81` (và header `15`/`16`).
    pub fn gia_tri_proto(self) -> u64 {
        match self {
            Self::Thap => 1_u64,
            Self::TrungBinh => 4_u64,
            Self::Cao => 2_u64,
        }
    }

    /// Chuẩn hoá chuỗi mức suy luận (`"low"`, `"medium"`, `"high"`, có thể kèm
    /// tiền tố `"thinking_level_"`). Trả `None` cho chuỗi rỗng, `"auto"`, hoặc giá trị khác.
    pub fn tu_chuoi(s: &str) -> Option<Self> {
        let chuan = s.trim().to_ascii_lowercase();
        let ten = chuan.strip_prefix("thinking_level_").unwrap_or(&chuan);
        match ten {
            "low" => Some(Self::Thap),
            "medium" => Some(Self::TrungBinh),
            "high" => Some(Self::Cao),
            _ => None,
        }
    }
}

/// Ngữ cảnh đầy đủ dùng để dựng cả header model JSPB lẫn Protobuf nhị phân.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NguCanhHeaderModel {
    pub model_id: String,
    pub model_number: u64,
    pub capacity: u64,
    pub capacity_field: u32,
    pub thinking: bool,
    pub thinking_level: u64,
    pub temporary: bool,
    pub language: String,
    pub build_label: String,
    pub session_uuid: String,
    pub request_uuid: String,
    pub timezone: String,
    pub capability_ids: Vec<u64>,
    pub slug: Option<String>,
    pub slug_index: usize,
}

impl NguCanhHeaderModel {
    /// Tạo ngữ cảnh từ model do tài khoản công bố và thông tin phiên.
    pub fn tu_model(
        model: &ModelKhaDung,
        language: &str,
        build_label: &str,
        session_uuid: &str,
        request_uuid: &str,
        timezone: &str,
    ) -> Self {
        Self {
            model_id: model.model_id.clone(),
            model_number: model.model_number,
            capacity: model.capacity,
            capacity_field: model.capacity_field,
            thinking: model.thinking,
            thinking_level: 1_u64,
            temporary: false,
            language: language.to_string(),
            build_label: build_label.to_string(),
            session_uuid: session_uuid.to_string(),
            request_uuid: request_uuid.to_string(),
            timezone: timezone.to_string(),
            capability_ids: KHA_NANG_CLIENT_MAC_DINH.to_vec(),
            slug: None,
            slug_index: 24_usize,
        }
    }
}

/// Dựng mảng JSON thưa 29 phần tử cho `x-goog-ext-525001261-jspb`.
pub fn tao_header_model_jspb(ctx: &NguCanhHeaderModel, include_model: bool) -> String {
    let mut header: Vec<Value> = vec![Value::Null; 29_usize];
    header[0_usize] = Value::from(1_u64);
    header[6_usize] = Value::String(ctx.language.clone());
    if ctx.temporary {
        header[7_usize] = Value::from(1_u64);
    }
    header[8_usize] =
        Value::Array(ctx.capability_ids.iter().copied().map(Value::from).collect());
    if include_model {
        header[14_usize] = Value::from(ctx.model_number);
        if ctx.thinking || ctx.thinking_level != 1_u64 {
            header[15_usize] = Value::from(ctx.thinking_level);
        }
    }
    if !ctx.session_uuid.is_empty() {
        header[16_usize] = Value::String(ctx.session_uuid.clone());
    }
    if !ctx.build_label.is_empty() {
        header[17_usize] = Value::Array(vec![Value::String(ctx.build_label.clone())]);
    }
    if include_model
        && let Some(ref slug) = ctx.slug
        && !slug.is_empty()
        && ctx.slug_index < header.len()
    {
        header[ctx.slug_index] = Value::String(slug.clone());
    }
    header[27_usize] = Value::String(ctx.timezone.clone());
    header[28_usize] = if include_model {
        serde_json::json!([1_u64, null, null, null, 1_u64])
    } else {
        serde_json::json!([1_u64])
    };
    serde_json::to_string(&header).unwrap_or_else(|_| "[]".to_string())
}

/// Dựng header nhị phân base64 Protobuf cho `x-goog-ext-525001261-bin`.
pub fn tao_header_model_bin(ctx: &NguCanhHeaderModel) -> String {
    let mut kha_nang_bytes = Vec::new();
    for &k in &ctx.capability_ids {
        kha_nang_bytes.extend_from_slice(&ma_hoa_varint(k));
    }

    let mut sub_18_5 = BanTinProto::new();
    them_varint(&mut sub_18_5, 1_u32, 3_u64);
    let mut sub_18 = BanTinProto::new();
    them_chuoi(&mut sub_18, 1_u32, &ctx.build_label);
    them_msg(&mut sub_18, 5_u32, sub_18_5);

    let mut sub_20 = BanTinProto::new();
    them_msg(&mut sub_20, 1_u32, goi_duration_100ms());
    them_msg(&mut sub_20, 2_u32, goi_timestamp(now_millis()));
    them_chuoi(&mut sub_20, 3_u32, &ctx.timezone);

    let mut sub_29 = BanTinProto::new();
    them_varint(&mut sub_29, 1_u32, 1_u64);
    them_varint(&mut sub_29, 5_u32, 1_u64);

    let mut msg_chinh = BanTinProto::new();
    them_varint(&mut msg_chinh, 1_u32, 1_u64);
    them_chuoi(&mut msg_chinh, 5_u32, &ctx.model_id);
    them_chuoi(&mut msg_chinh, 7_u32, &ctx.language);
    them_varint(
        &mut msg_chinh,
        8_u32,
        if ctx.temporary { 1_u64 } else { 0_u64 },
    );
    them_bytes(&mut msg_chinh, 9_u32, kha_nang_bytes);
    let truong_dl = if ctx.capacity_field == 13_u32 {
        13_u32
    } else {
        12_u32
    };
    them_varint(&mut msg_chinh, truong_dl, ctx.capacity);
    them_varint(&mut msg_chinh, 15_u32, ctx.model_number);
    if ctx.thinking || ctx.thinking_level != 1_u64 {
        them_varint(&mut msg_chinh, 16_u32, ctx.thinking_level);
    }
    them_chuoi(&mut msg_chinh, 17_u32, &ctx.session_uuid);
    them_msg(&mut msg_chinh, 18_u32, sub_18);
    them_msg(&mut msg_chinh, 20_u32, sub_20);
    them_chuoi(&mut msg_chinh, 28_u32, &ctx.timezone);
    them_msg(&mut msg_chinh, 29_u32, sub_29);

    STANDARD.encode(ma_hoa_proto(&msg_chinh))
}

/// Dựng đủ 7 header chọn model (JSPB và Protobuf nhị phân).
pub fn tao_bo_header_model(
    ctx: &NguCanhHeaderModel,
    include_model: bool,
) -> BTreeMap<String, String> {
    let mut msg_73010989 = BanTinProto::new();
    them_varint(&mut msg_73010989, 1_u32, 0_u64);

    let mut msg_73010990 = BanTinProto::new();
    them_varint(&mut msg_73010990, 1_u32, 0_u64);
    them_varint(&mut msg_73010990, 2_u32, 0_u64);
    them_varint(&mut msg_73010990, 3_u32, 0_u64);

    let req_id = if ctx.request_uuid.is_empty() {
        ctx.session_uuid.as_str()
    } else {
        ctx.request_uuid.as_str()
    };
    let mut msg_525005358 = BanTinProto::new();
    them_chuoi(&mut msg_525005358, 1_u32, req_id);
    them_varint(&mut msg_525005358, 2_u32, 1_u64);

    let hdr_525005358_jspb = serde_json::to_string(&serde_json::json!([req_id, 1_u64]))
        .unwrap_or_else(|_| "[]".to_string());

    let mut ket_qua = BTreeMap::new();
    ket_qua.insert(
        "x-goog-ext-525001261-jspb".to_string(),
        tao_header_model_jspb(ctx, include_model),
    );
    ket_qua.insert(
        "x-goog-ext-525001261-bin".to_string(),
        tao_header_model_bin(ctx),
    );
    ket_qua.insert(
        "x-goog-ext-73010989-jspb".to_string(),
        if include_model {
            "[0]".to_string()
        } else {
            "[]".to_string()
        },
    );
    ket_qua.insert(
        "x-goog-ext-73010989-bin".to_string(),
        STANDARD.encode(ma_hoa_proto(&msg_73010989)),
    );
    ket_qua.insert(
        "x-goog-ext-73010990-bin".to_string(),
        STANDARD.encode(ma_hoa_proto(&msg_73010990)),
    );
    ket_qua.insert("x-goog-ext-525005358-jspb".to_string(), hdr_525005358_jspb);
    ket_qua.insert(
        "x-goog-ext-525005358-bin".to_string(),
        STANDARD.encode(ma_hoa_proto(&msg_525005358)),
    );
    ket_qua
}

/// Dựng 4 header `*-bin` chuẩn Protobuf dùng trong `$httpHeaders`.
pub fn tao_header_model_moi(
    model: &ModelKhaDung,
    ngon_ngu: &str,
    build_label: &str,
    session_uuid: &str,
    request_uuid: &str,
    mui_gio: &str,
) -> BTreeMap<String, String> {
    let ctx = NguCanhHeaderModel::tu_model(
        model,
        ngon_ngu,
        build_label,
        session_uuid,
        request_uuid,
        mui_gio,
    );
    tao_bo_header_model(&ctx, true)
        .into_iter()
        .filter(|(k, _)| k.ends_with("-bin"))
        .collect()
}

// ---------------------------------------------------------------------------
// 5. Tách khung WebChannel & giải mã sự kiện.
// ---------------------------------------------------------------------------

/// Tách luồng khung `<số_byte>\n<JSON>` của Google WebChannel v8.
///
/// Độ dài khung tính theo số byte UTF-8 nên nội dung đa byte (tiếng Việt)
/// không bị lệch ranh giới ngay cả khi dữ liệu bị cắt giữa chừng.
#[derive(Debug, Default)]
pub struct BoTachKhungWebChannel {
    bo_dem: Vec<u8>,
}

impl BoTachKhungWebChannel {
    /// Tạo bộ tách khung rỗng.
    pub fn new() -> Self {
        Self::default()
    }

    /// Nạp thêm một mảnh byte vào bộ đệm và trả về danh sách khung JSON hoàn chỉnh.
    pub fn nap(&mut self, du_lieu: &[u8]) -> Result<Vec<Value>, String> {
        let tong_sau = self
            .bo_dem
            .len()
            .checked_add(du_lieu.len())
            .ok_or_else(|| "Bộ đệm WebChannel bị tràn kích thước".to_string())?;
        if tong_sau > TOI_DA_BO_DEM_WEBCHANNEL {
            return Err("Bộ đệm WebChannel vượt quá giới hạn tối đa 16 MiB".to_string());
        }
        self.bo_dem.extend_from_slice(du_lieu);

        let mut cac_khung = Vec::new();
        let mut vi_tri = 0_usize;
        let tong = self.bo_dem.len();

        while vi_tri < tong {
            while vi_tri < tong && matches!(self.bo_dem[vi_tri], b'\r' | b'\n' | b'\t' | b' ') {
                vi_tri += 1;
            }
            if vi_tri >= tong {
                break;
            }
            let Some(rel_nl) = self.bo_dem[vi_tri..].iter().position(|&b| b == b'\n') else {
                break;
            };
            let dau_xuong_dong = vi_tri + rel_nl;
            let dong_do_dai = &self.bo_dem[vi_tri..dau_xuong_dong];
            let Ok(dong_str) = std::str::from_utf8(dong_do_dai) else {
                vi_tri = dau_xuong_dong + 1;
                continue;
            };
            let Ok(do_dai) = dong_str.trim().parse::<usize>() else {
                // Dòng tiền tố chống XSSI (vd )]}') hoặc chữ rác ở đầu dòng: bỏ qua.
                vi_tri = dau_xuong_dong + 1;
                continue;
            };
            if do_dai > TOI_DA_BO_DEM_WEBCHANNEL {
                return Err("Kích thước khung WebChannel vượt quá giới hạn tối đa".to_string());
            }
            let bat_dau = dau_xuong_dong + 1;
            let Some(ket_thuc) = bat_dau.checked_add(do_dai) else {
                return Err("Kích thước khung WebChannel bị tràn số".to_string());
            };
            if ket_thuc > tong {
                break;
            }
            let payload = &self.bo_dem[bat_dau..ket_thuc];
            vi_tri = ket_thuc;
            if let Ok(val) = serde_json::from_slice::<Value>(payload) {
                cac_khung.push(val);
            } else {
                tracing::debug!(
                    bytes = payload.len(),
                    "gemini-web: bỏ qua khung WebChannel hỏng"
                );
            }
        }

        if vi_tri > 0 {
            self.bo_dem.drain(..vi_tri);
        }
        Ok(cac_khung)
    }
}

/// Một sự kiện đã giải mã từ khung phản hồi `processSession`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SuKienPhienMoi {
    pub seq: i64,
    pub cid: String,
    pub rid: String,
    pub rcid: String,
    pub text: String,
    pub model_id: String,
    pub model_name: String,
    pub done: bool,
    pub conversation_token: String,
    /// Địa chỉ các ảnh Gemini vừa vẽ.
    pub anh: Vec<String>,
    /// Mọi địa chỉ http(s) nằm trong khối video (trường 60 của nội dung giàu), theo thứ tự gặp.
    pub video: Vec<String>,
    /// Mọi địa chỉ http(s) nằm trong khối nhạc (trường 87 của nội dung giàu), theo thứ tự gặp.
    pub nhac: Vec<String>,
    /// Khung này có khối nhạc hay không: phân biệt bản sửa rút hết URL với khung không cập nhật nhạc.
    pub nhac_co: bool,
}

/// Kiểm tra khung có yêu cầu đóng kênh `[AID, ["close"]]` hay không.
pub fn la_khung_dong(khung: &Value) -> bool {
    la_khung_dong_noi_bo(khung, 0)
}

fn la_khung_dong_noi_bo(khung: &Value, do_sau: usize) -> bool {
    if do_sau > GIOI_HAN_DO_SAU {
        return false;
    }
    let Some(arr) = khung.as_array() else {
        return false;
    };
    if arr.len() >= 2
        && arr[0].as_i64().is_some_and(|aid| aid >= 0)
        && let Some(inner) = arr[1].as_array()
        && inner.first().and_then(Value::as_str) == Some("close")
    {
        return true;
    }
    arr.iter().any(|muc| la_khung_dong_noi_bo(muc, do_sau + 1))
}

/// Tách lệnh đóng để xử lý các sự kiện đứng trước nó trong cùng một mảng.
fn tach_lenh_dong(mut khung: Value) -> impl Iterator<Item = Value> {
    let dong = khung.as_array_mut().and_then(|ds| {
        let i = ds.iter().position(la_khung_dong)?;
        (i > 0).then(|| Value::Array(ds.split_off(i)))
    });
    std::iter::once(khung).chain(dong)
}

/// Tìm `array id` lớn nhất trong khung WebChannel.
pub fn lay_aid_lon_nhat(khung: &Value) -> Option<i64> {
    lay_aid_lon_nhat_noi_bo(khung, 0)
}

fn lay_aid_lon_nhat_noi_bo(khung: &Value, do_sau: usize) -> Option<i64> {
    if do_sau > GIOI_HAN_DO_SAU {
        return None;
    }
    let arr = khung.as_array()?;
    if arr.len() >= 2
        && let Some(aid) = arr[0].as_i64()
        && arr[1].is_array()
    {
        return Some(aid);
    }
    let mut lon_nhat: Option<i64> = None;
    for muc in arr {
        if let Some(tim) = lay_aid_lon_nhat_noi_bo(muc, do_sau + 1) {
            lon_nhat = Some(match lon_nhat {
                Some(cur) => cur.max(tim),
                None => tim,
            });
        }
    }
    lon_nhat
}

/// Tìm SID trong phản hồi bind WebChannel (mảng chứa `["c", "<sid>", ...]`).
pub fn trich_sid_tu_bind(van_ban: &str) -> Option<String> {
    let mut sach = van_ban.trim_start();
    if let Some(sau) = sach.strip_prefix(")]}'") {
        sach = sau.trim_start_matches(['\r', '\n']);
    }
    let mut bo_tach = BoTachKhungWebChannel::new();
    let mut khung_ds = bo_tach.nap(sach.as_bytes()).unwrap_or_default();
    if khung_ds.is_empty()
        && let Ok(val) = serde_json::from_str::<Value>(sach)
    {
        khung_ds.push(val);
    }

    fn tim_sid(nut: &Value, do_sau: usize) -> Option<String> {
        if do_sau > GIOI_HAN_DO_SAU {
            return None;
        }
        let arr = nut.as_array()?;
        for muc in arr {
            if let Some(inner) = muc.as_array()
                && inner.len() >= 2
                && inner[0].as_str() == Some("c")
                && let Some(sid) = inner[1].as_str()
                && !sid.is_empty()
            {
                return Some(sid.to_string());
            }
            if let Some(found) = tim_sid(muc, do_sau + 1) {
                return Some(found);
            }
        }
        None
    }

    for khung in &khung_ds {
        if let Some(sid) = tim_sid(khung, 0) {
            return Some(sid);
        }
    }
    None
}

fn chuan_hoa_ma_loi(ma: &Value) -> Option<i64> {
    if let Some(n) = ma.as_i64() {
        return Some(n);
    }
    if let Some(s) = ma.as_str() {
        let trimmed = s.trim();
        if !trimmed.is_empty() && trimmed.bytes().all(|b| b.is_ascii_digit()) {
            return trimmed.parse::<i64>().ok();
        }
    }
    None
}

fn xu_ly_doi_tuong_loi(loi: &serde_json::Map<String, Value>) -> LoiGeminiWeb {
    let mut ma = loi.get("code").and_then(chuan_hoa_ma_loi);
    let chi_tiet = loi
        .get("details")
        .and_then(Value::as_array)
        .or_else(|| loi.get("errorDetails").and_then(Value::as_array));

    if let Some(ds) = chi_tiet {
        for muc in ds {
            if let Some(obj) = muc.as_object() {
                if let Some(ma_val) = obj.get("code")
                    && let Some(ma_ct) = chuan_hoa_ma_loi(ma_val)
                {
                    ma = Some(ma_ct);
                }
            } else if let Some(arr) = muc.as_array() {
                for con in arr {
                    if let Some(con_arr) = con.as_array()
                        && let Some(dau) = con_arr.first()
                        && let Some(ma_ct) = chuan_hoa_ma_loi(dau)
                    {
                        ma = Some(ma_ct);
                    }
                }
            }
        }
    }

    match ma {
        Some(401) => LoiGeminiWeb::xac_thuc("phiên processSession bị từ chối (401)"),
        Some(429) => LoiGeminiWeb::han_muc("gemini.google.com giới hạn lượt gọi processSession"),
        Some(n) if la_ma_han_muc(n) => {
            LoiGeminiWeb::han_muc("gemini.google.com giới hạn lượt gọi processSession")
        }
        Some(n) => LoiGeminiWeb::may_chu(format!("processSession báo lỗi có cấu trúc (mã {n})")),
        None => LoiGeminiWeb::may_chu("processSession báo lỗi có cấu trúc"),
    }
}

/// Phát hiện đối tượng `{"error": ...}` trong khung WebChannel và trả lỗi theo cấu trúc/mã số.
pub fn kiem_loi_khung_webchannel(khung: &Value) -> Result<(), LoiGeminiWeb> {
    kiem_loi_noi_bo(khung, 0)
}

fn kiem_loi_noi_bo(nut: &Value, do_sau: usize) -> Result<(), LoiGeminiWeb> {
    if do_sau > GIOI_HAN_DO_SAU {
        return Ok(());
    }
    match nut {
        Value::Object(obj) => {
            if let Some(Value::Object(loi)) = obj.get("error") {
                return Err(xu_ly_doi_tuong_loi(loi));
            }
            for v in obj.values() {
                kiem_loi_noi_bo(v, do_sau + 1)?;
            }
        }
        Value::Array(arr) => {
            for v in arr {
                kiem_loi_noi_bo(v, do_sau + 1)?;
            }
        }
        _ => {}
    }
    Ok(())
}

fn giai_ma_payload_chuoi(gia_tri: &str, su_kien: &mut SuKienPhienMoi) {
    if gia_tri == "noop" || gia_tri == "CgA=" || gia_tri.len() < 24 {
        return;
    }
    let Ok(tho) = STANDARD.decode(gia_tri) else {
        return;
    };
    let Ok(ban_tin) = giai_ma_proto(&tho) else {
        return;
    };
    let Some(GiaTriProto::Message(hop)) = lay_duong_dan_proto(&ban_tin, &[2, 7, 1, 4, 4]) else {
        return;
    };

    let ung_vien_opt = match lay_duong_dan_proto(&hop, &[5]) {
        Some(GiaTriProto::Message(m)) => Some(m),
        _ => None,
    };

    let van_ban = ung_vien_opt
        .as_ref()
        .and_then(|uv| lay_chuoi_proto(uv, &[2, 1]))
        .filter(|s| !s.is_empty())
        .or_else(|| lay_chuoi_proto(&hop, &[27, 1, 2, 3]).filter(|s| !s.is_empty()));
    if let Some(t) = van_ban {
        su_kien.text = t;
    }

    if let Some(mid) = lay_chuoi_proto(&hop, &[40]).filter(|s| !s.is_empty()) {
        su_kien.model_id = mid;
    }
    if let Some(mname) = lay_chuoi_proto(&hop, &[43]).filter(|s| !s.is_empty()) {
        su_kien.model_name = mname;
    }
    if let Some(token) = lay_chuoi_proto(&hop, &[26]).filter(|s| !s.is_empty()) {
        su_kien.conversation_token = token;
    }
    if let Some(cid) = lay_chuoi_proto(&hop, &[2, 1]).filter(|s| !s.is_empty()) {
        su_kien.cid = cid;
    }
    if let Some(rid) = lay_chuoi_proto(&hop, &[2, 2]).filter(|s| !s.is_empty()) {
        su_kien.rid = rid;
    }
    if let Some(ref uv) = ung_vien_opt {
        if let Some(rcid) = lay_chuoi_proto(uv, &[1]).filter(|s| !s.is_empty()) {
            su_kien.rcid = rcid;
        }
        if let Some(GiaTriProto::Message(ve)) = lay_duong_dan_proto(uv, &[13, 8]) {
            let muc = ve.get(&1).into_iter().flatten().filter_map(|g| match g {
                GiaTriProto::Bytes(b) => giai_ma_proto(b).ok(),
                GiaTriProto::Message(m) => Some(m.clone()),
                _ => None,
            });
            su_kien.anh = muc.filter_map(|m| lay_chuoi_proto(&m, &[1, 4, 4])).filter(|u| u.starts_with("http")).collect();
        }
        if let Some(khoi) = lay_duong_dan_proto(uv, &[13, 60]) {
            gom_url(&khoi, 0, &mut su_kien.video);
        }
        if let Some(khoi) = lay_duong_dan_proto(uv, &[13, 87]) {
            let mut ds = Vec::new();
            gom_url(&khoi, 0, &mut ds);
            // Giữ đúng bản kết quả cuối khi Gemini sửa nội dung, kể cả bản sửa rút hết URL.
            su_kien.nhac = ds;
            su_kien.nhac_co = true;
        }
        if matches!(
            lay_duong_dan_proto(uv, &[9, 1]),
            Some(GiaTriProto::Varint(2))
        ) {
            su_kien.done = true;
        }
    }
}

/// Gom mọi chuỗi http(s) trong một giá trị protobuf (trường con có thể đã giải hoặc còn ở dạng bytes).
fn gom_url(g: &GiaTriProto, do_sau: usize, ra: &mut Vec<String>) {
    if do_sau > GIOI_HAN_DO_SAU {
        return;
    }
    match g {
        GiaTriProto::Message(m) => m.values().flatten().for_each(|x| gom_url(x, do_sau + 1, ra)),
        GiaTriProto::Bytes(b) => match std::str::from_utf8(b) {
            Ok(u) if u.starts_with("https://") || u.starts_with("http://") => ra.push(u.to_string()),
            _ => {
                if let Ok(m) = giai_ma_proto(b) {
                    gom_url(&GiaTriProto::Message(m), do_sau + 1, ra);
                }
            }
        },
        _ => {}
    }
}

/// Bỏ dấu trích nguồn nội bộ (`[cite: 1, 2]`, `[cite_start]`) mà trang web tự đổi thành nút xem nguồn. Chưa xong thì giữ lại phần
/// đuôi có thể là một dấu đang tới dở.
fn bo_dau_trich_nguon(chu: &str, xong: bool) -> String {
    const DAU: &str = "[cite";
    let mut ra = String::new();
    let mut con = chu;
    while let Some(i) = con.find('[') {
        let (truoc, tu) = con.split_at(i);
        ra.push_str(truoc);
        let trong = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '_' | ':' | ',' | ' ');
        let het = tu[1..].find(|c: char| !trong(c)).map(|j| j + 1);
        match het {
            Some(j) if tu[j..].starts_with(']')
                && (&tu[..j] == "[cite_start"
                    || tu[..j].strip_prefix("[cite:").is_some_and(|ds| {
                        ds.split(',').all(|so| {
                            let so = so.trim();
                            !so.is_empty() && so.bytes().all(|b| b.is_ascii_digit())
                        })
                    })) => con = &tu[j + 1..],
            None if !xong && (tu.starts_with(DAU) || DAU.starts_with(tu)) => return ra,
            _ => {
                ra.push('[');
                con = &tu[1..];
            }
        }
    }
    ra.push_str(con);
    ra
}

/// Bỏ các liên kết giữ chỗ (`http://googleusercontent.com/…_content/0`) mà trang web thay bằng ảnh. Chưa xong thì giữ lại phần
/// đuôi có thể là đầu của một liên kết như vậy, để đoạn chữ đã phát không phải rút lại.
fn bo_cho_dat_anh(chu: &str, xong: bool) -> String {
    const DAU: [&str; 2] = ["http://googleusercontent.com/", "https://googleusercontent.com/"];
    let chu = bo_dau_trich_nguon(chu, xong);
    let mut ra = String::new();
    let mut con = chu.as_str();
    while let Some(i) = con.find("http") {
        let (truoc, tu) = con.split_at(i);
        let het = tu.find(|c: char| c.is_whitespace() || matches!(c, ')' | ']' | '"')).unwrap_or(tu.len());
        ra.push_str(truoc);
        let la_cho_dat = DAU.iter().any(|d| tu.starts_with(d));
        let do_dang = !xong && het == tu.len() && DAU.iter().any(|d| d.starts_with(&tu[..het]));
        if do_dang || (la_cho_dat && !xong && het == tu.len()) {
            return ra;
        }
        if !la_cho_dat {
            ra.push_str(&tu[..het]);
        }
        con = &tu[het..];
    }
    ra.push_str(con);
    ra
}

/// Phần chữ phát được khi câu còn đang viết: bỏ lại liên kết ở cuối. Đường dẫn viết dở thì Gemini tạm bọc nó thành một liên kết khác,
/// viết xong lại sửa, nên phát sớm là phải rút lại.
fn bo_lien_ket_dang_viet(chu: &str) -> &str {
    let mut tu = 0;
    while let Some(i) = chu[tu..].find(['[', 'h']).map(|i| i + tu) {
        let con = &chu[i..];
        let het = if con.starts_with('[') {
            match con.find([']', '\n']) {
                Some(j) if con[j..].starts_with("](") => {
                    let mut sau = 0_i32;
                    con[j + 1..].char_indices().find(|(_, c)| {
                        sau += i32::from(*c == '(') - i32::from(*c == ')');
                        sau == 0 || matches!(c, '\n' | ' ')
                    }).map(|(k, c)| j + 1 + k + c.len_utf8())
                }
                Some(j) => Some(j + 1),
                None => None,
            }
        } else if con.starts_with("http") {
            con.find(char::is_whitespace)
        } else {
            tu = i + 1;
            continue;
        };
        match het {
            Some(h) if h < con.len() => tu = i + h,
            _ => return &chu[..i],
        }
    }
    chu
}

/// Ghép toàn văn Gemini gửi lại từng lượt thành các đoạn nối tiếp nhau.
#[derive(Default)]
pub(super) struct GhepChu {
    da_phat: String,
    moi_nhat: String,
    sua_da_phat: bool,
    /// Người nhận lấy một lần trọn câu (không stream): không phát gì giữa chừng, hết luồng mới phát bản toàn văn cuối. Gemini hay sửa
    /// đoạn đã viết, mà các đoạn nối tiếp thì không rút lại được chữ cũ.
    chi_ban_cuoi: bool,
}

impl GhepChu {
    pub(super) fn moi(chi_ban_cuoi: bool) -> Self {
        Self { chi_ban_cuoi, ..Self::default() }
    }

    /// Nhận toàn văn mới, trả đoạn cần phát thêm.
    pub(super) fn nap(&mut self, chu: &str, xong: bool) -> String {
        self.moi_nhat = chu.to_string();
        if self.chi_ban_cuoi {
            return String::new();
        }
        let sach = bo_cho_dat_anh(chu, xong);
        let sach = if xong { sach.as_str() } else { bo_lien_ket_dang_viet(&sach) };
        if !xong && self.da_phat.starts_with(sach) {
            return String::new();
        }
        let Some(them) = sach.strip_prefix(self.da_phat.as_str()) else {
            self.sua_da_phat = true;
            return String::new();
        };
        let them = them.to_string();
        self.da_phat = sach.to_string();
        them
    }

    pub(super) fn kiem_phan_da_phat(&self) -> Result<(), LoiGeminiWeb> {
        if self.sua_da_phat {
            return Err(LoiGeminiWeb::may_chu("Gemini sửa đoạn chữ đã phát"));
        }
        Ok(())
    }

    /// Hết luồng: phát nốt phần còn giữ lại.
    pub(super) fn het(&mut self) -> String {
        let cuoi = std::mem::take(&mut self.moi_nhat);
        if cuoi.is_empty() {
            String::new()
        } else if self.chi_ban_cuoi {
            bo_cho_dat_anh(&cuoi, true)
        } else {
            self.nap(&cuoi, true)
        }
    }
}

/// Giải mã một khung WebChannel thành `SuKienPhienMoi` hoặc `None` (keepalive/noop).
pub fn giai_ma_khung_webchannel(khung: &Value) -> Option<SuKienPhienMoi> {
    enum PhanTuPayload<'a> {
        Chuoi(&'a str),
        Mang(&'a [Value]),
    }

    fn gom<'a>(
        nut: &'a Value,
        seq: &mut i64,
        ds_payload: &mut Vec<PhanTuPayload<'a>>,
        do_sau: usize,
    ) {
        if do_sau > GIOI_HAN_DO_SAU {
            return;
        }
        match nut {
            Value::Array(arr) => {
                if arr.len() >= 2
                    && let Some(s) = arr[0].as_i64()
                    && let Some(inner) = arr[1].as_array()
                {
                    *seq = (*seq).max(s);
                    ds_payload.push(PhanTuPayload::Mang(inner.as_slice()));
                    return;
                }
                for muc in arr {
                    gom(muc, seq, ds_payload, do_sau + 1);
                }
            }
            Value::Object(obj) => {
                for muc in obj.values() {
                    gom(muc, seq, ds_payload, do_sau + 1);
                }
            }
            Value::String(s) => {
                ds_payload.push(PhanTuPayload::Chuoi(s.as_str()));
            }
            _ => {}
        }
    }

    let mut seq = 0_i64;
    let mut ds_payload = Vec::new();
    gom(khung, &mut seq, &mut ds_payload, 0);
    if ds_payload.is_empty() {
        return None;
    }

    let mut su_kien = SuKienPhienMoi {
        seq,
        ..SuKienPhienMoi::default()
    };
    for p in ds_payload {
        match p {
            PhanTuPayload::Mang(arr) => {
                for muc in arr {
                    if let Some(s) = muc.as_str() {
                        giai_ma_payload_chuoi(s, &mut su_kien);
                    }
                }
            }
            PhanTuPayload::Chuoi(s) => {
                giai_ma_payload_chuoi(s, &mut su_kien);
            }
        }
    }

    if su_kien.cid.is_empty()
        && su_kien.rid.is_empty()
        && su_kien.rcid.is_empty()
        && su_kien.text.is_empty()
        && su_kien.model_id.is_empty()
        && !su_kien.done
        && su_kien.conversation_token.is_empty()
        && su_kien.anh.is_empty()
        && su_kien.video.is_empty()
        && su_kien.nhac.is_empty()
        && !su_kien.nhac_co
    {
        return None;
    }
    Some(su_kien)
}

// ---------------------------------------------------------------------------
// 6. Context/Prompt/End payload & Dịch vụ phụ BotGuard HTTP.
// ---------------------------------------------------------------------------

/// Tuỳ chọn mở rộng cho một lượt `processSession`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TuyChonLuotMoi {
    pub temporary: bool,
    pub thinking_level: Option<MucSuyLuan>,
    pub personal_context_disabled: Option<bool>,
    pub tep: Vec<TepDaTai>,
    /// Công cụ chọn sẵn trên trang web cho lượt này.
    pub cong_cu: CongCu,
    /// Chỉ phát bản toàn văn cuối, cho đường không stream.
    pub chi_ban_cuoi: bool,
}

/// Công cụ chọn sẵn trên trang Gemini (nút «Tạo hình ảnh», «Tạo video»).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CongCu {
    #[default]
    Khong,
    Ve,
    /// `doc`: khung dọc 9:16; không thì ngang 16:9 (trang web chỉ có hai khung này).
    Video { doc: bool },
    Nhac,
}

impl CongCu {
    /// (cờ ở trường 3 của cờ hội thoại, chế độ ở trường 50). Số hiệu theo trang web, đối chiếu luuquangvu/gemini_webapi
    /// `utils/media_tools.py` (`_TOOL_FLAG`, `_TOOL_MODE`).
    fn so_hieu(self) -> Option<(u8, u64)> {
        match self {
            Self::Khong => None,
            Self::Ve => Some((3, 14)),
            Self::Video { .. } => Some((4, 11)),
            Self::Nhac => Some((5, 21)),
        }
    }
}

fn them_tep(ban_tin: &mut BanTinProto, so_truong: u32, tep: &[TepDaTai]) {
    for t in tep {
        let mut noi = BanTinProto::new();
        them_chuoi(&mut noi, 1, &t.url);
        them_varint(&mut noi, 2, 3);
        them_chuoi(&mut noi, 4, t.kieu);
        them_chuoi(&mut noi, 5, &t.uuid);
        let mut cuoi = BanTinProto::new();
        them_varint(&mut cuoi, 1, 0);
        let mut muc = BanTinProto::new();
        them_msg(&mut muc, 1, noi);
        them_chuoi(&mut muc, 2, &t.ten);
        them_msg(&mut muc, 9, cuoi);
        them_msg(ban_tin, so_truong, muc);
    }
}

/// Mã hoá khung ngữ cảnh (`ofs=0`) cho một lượt trò chuyện mới.
pub fn tao_context_payload(
    prompt_in_meta: bool,
    prompt: &str,
    model: &ModelKhaDung,
    ngon_ngu: &str,
    request_uuid: &str,
    botguard_response: &str,
    botguard_salt: &str,
) -> Vec<u8> {
    tao_context_payload_day_du(
        prompt_in_meta,
        prompt,
        model,
        ngon_ngu,
        request_uuid,
        botguard_response,
        botguard_salt,
        &TuyChonLuotMoi::default(),
    )
}

/// Mã hoá khung ngữ cảnh (`ofs=0`) đầy đủ kèm tuỳ chọn temporary/thinking_level/personal_context.
#[allow(clippy::too_many_arguments)]
pub fn tao_context_payload_day_du(
    prompt_in_meta: bool,
    prompt: &str,
    model: &ModelKhaDung,
    ngon_ngu: &str,
    request_uuid: &str,
    botguard_response: &str,
    botguard_salt: &str,
    tuy_chon: &TuyChonLuotMoi,
) -> Vec<u8> {
    let mut co_hoi_thoai = BanTinProto::new();
    them_varint(&mut co_hoi_thoai, 1, 1_u64);
    let so_hieu = tuy_chon.cong_cu.so_hieu();
    if let Some((co, _)) = so_hieu {
        them_bytes(&mut co_hoi_thoai, 3, vec![co]);
    }
    them_varint(&mut co_hoi_thoai, 5, 1_u64);

    let mut app_info = BanTinProto::new();
    them_varint(&mut app_info, 1, 1_u64);
    them_chuoi(&mut app_info, 2, &model.model_id);
    them_chuoi(&mut app_info, 3, ngon_ngu);
    them_chuoi(&mut app_info, 4, request_uuid);
    them_msg(&mut app_info, 5, co_hoi_thoai.clone());

    let mut meta = BanTinProto::new();
    them_bytes(
        &mut meta,
        1,
        if prompt_in_meta {
            prompt.as_bytes().to_vec()
        } else {
            Vec::new()
        },
    );
    them_varint(&mut meta, 2, 0_u64);
    them_tep(&mut meta, 4, &tuy_chon.tep);
    them_varint(&mut meta, 7, 0_u64);
    if so_hieu.is_some() {
        let mut chon = BanTinProto::new();
        if let CongCu::Video { doc } = tuy_chon.cong_cu {
            // Khung hình video: 1 = 16:9, 2 = 9:16.
            let mut khung = BanTinProto::new();
            them_varint(&mut khung, 4, if doc { 2 } else { 1 });
            them_msg(&mut chon, 1, khung);
        }
        them_varint(&mut chon, 11, 3);
        let mut cong_cu = BanTinProto::new();
        them_msg(&mut cong_cu, 7, chon);
        them_msg(&mut meta, 10, cong_cu);
    }

    let mut msg_ngon_ngu = BanTinProto::new();
    them_chuoi(&mut msg_ngon_ngu, 1, ngon_ngu);

    let mut msg_7 = BanTinProto::new();
    them_varint(&mut msg_7, 1, 0_u64);

    let mut msg_16 = BanTinProto::new();
    them_bytes(&mut msg_16, 7, vec![0x9b, 0x04]);

    let mut msg_18_1 = BanTinProto::new();
    them_varint(&mut msg_18_1, 1, 0_u64);
    let mut msg_18 = BanTinProto::new();
    them_msg(&mut msg_18, 1, msg_18_1);

    let mut msg_23 = BanTinProto::new();
    them_msg(&mut msg_23, 8, co_hoi_thoai);

    let mut msg_42 = BanTinProto::new();
    them_varint(&mut msg_42, 1, 1_u64);

    let mut hoi_thoai = BanTinProto::new();
    them_msg(&mut hoi_thoai, 1, meta);
    them_msg(&mut hoi_thoai, 2, msg_ngon_ngu);
    them_chuoi(&mut hoi_thoai, 4, botguard_response);
    them_chuoi(&mut hoi_thoai, 5, botguard_salt);
    them_msg(&mut hoi_thoai, 7, msg_7);
    them_varint(&mut hoi_thoai, 8, 1_u64);
    them_varint(&mut hoi_thoai, 11, 1_u64);
    them_varint(&mut hoi_thoai, 12, 0_u64);
    them_msg(&mut hoi_thoai, 16, msg_16);
    them_msg(&mut hoi_thoai, 18, msg_18);
    them_varint(&mut hoi_thoai, 19, 0_u64);
    them_msg(&mut hoi_thoai, 23, msg_23);
    them_varint(&mut hoi_thoai, 28, 1_u64);
    them_bytes(&mut hoi_thoai, 31, vec![4, 52, 27, 28, 48, 16, 19, 12, 41]);
    them_msg(&mut hoi_thoai, 42, msg_42);
    if tuy_chon.temporary {
        them_varint(&mut hoi_thoai, 46_u32, 1_u64);
    }
    them_varint(&mut hoi_thoai, 50, so_hieu.map_or(0, |(_, che_do)| che_do));
    them_varint(&mut hoi_thoai, 54, 0_u64);
    if so_hieu.is_some() {
        them_bytes(&mut hoi_thoai, 55, Vec::new());
        if let CongCu::Video { doc } = tuy_chon.cong_cu {
            // Mã tính năng đã chọn: 16 = khung ngang, 17 = khung dọc.
            let mut tinh_nang = BanTinProto::new();
            them_bytes(&mut tinh_nang, 1, vec![if doc { 17 } else { 16 }]);
            them_msg(&mut hoi_thoai, 56, tinh_nang);
        } else {
            them_bytes(&mut hoi_thoai, 56, Vec::new());
        }
    }
    them_chuoi(&mut hoi_thoai, 60, request_uuid);
    them_bytes(&mut hoi_thoai, 62, Vec::new());
    let tat_ngu_canh = if !tuy_chon.temporary && tuy_chon.personal_context_disabled == Some(true) {
        1_u64
    } else {
        0_u64
    };
    them_varint(&mut hoi_thoai, 68_u32, tat_ngu_canh);
    them_varint(&mut hoi_thoai, 69, 1_u64);
    if model.mode_category > 0_u64 {
        them_varint(&mut hoi_thoai, 80, model.mode_category);
    }
    if let Some(lv) = tuy_chon.thinking_level {
        them_varint(&mut hoi_thoai, 81_u32, lv.gia_tri_proto());
    } else if model.thinking {
        them_varint(&mut hoi_thoai, 81_u32, MucSuyLuan::Thap.gia_tri_proto());
    }
    them_varint(&mut hoi_thoai, 92, 1_u64);
    them_varint(&mut hoi_thoai, 97, 0_u64);
    them_varint(&mut hoi_thoai, 99, 1_u64);

    let mut msg_8_5 = BanTinProto::new();
    them_msg(&mut msg_8_5, 1, hoi_thoai);
    them_varint(&mut msg_8_5, 4, 1_u64);

    let mut msg_8 = BanTinProto::new();
    them_msg(&mut msg_8, 5, msg_8_5);

    let mut khung_1 = BanTinProto::new();
    them_msg(&mut khung_1, 1, app_info);
    them_varint(&mut khung_1, 2, 0_u64);
    them_msg(&mut khung_1, 8, msg_8);

    let mut ngoai = BanTinProto::new();
    them_msg(&mut ngoai, 1, khung_1);
    ma_hoa_proto(&ngoai)
}

/// Mã hoá khung prompt (`ofs=1`).
pub fn tao_prompt_payload(prompt: &str, tep: &[TepDaTai]) -> Vec<u8> {
    let mut msg_9 = BanTinProto::new();
    them_chuoi(&mut msg_9, 1, prompt);
    if !tep.is_empty() {
        let mut kem = BanTinProto::new();
        them_tep(&mut kem, 3, tep);
        them_msg(&mut msg_9, 3, kem);
    }

    let mut msg_2 = BanTinProto::new();
    them_varint(&mut msg_2, 1, 1_u64);
    them_msg(&mut msg_2, 9, msg_9);

    let mut ngoai = BanTinProto::new();
    them_msg(&mut ngoai, 2, msg_2);
    ma_hoa_proto(&ngoai)
}

/// Mã hoá khung kết thúc lượt (`ofs=2`).
pub fn tao_end_payload() -> Vec<u8> {
    let mut msg_4 = BanTinProto::new();
    them_varint(&mut msg_4, 1, 1_u64);

    let mut ngoai = BanTinProto::new();
    them_msg(&mut ngoai, 4, msg_4);
    ma_hoa_proto(&ngoai)
}

/// Kết quả attestation BotGuard trả về từ dịch vụ phụ.
#[derive(Clone, PartialEq, Eq)]
pub struct KetQuaBotGuard {
    pub response: String,
    pub salt: String,
}

impl fmt::Debug for KetQuaBotGuard {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("KetQuaBotGuard")
            .field("response", &"***")
            .field("salt", &"***")
            .finish()
    }
}

fn account_id_hop_le(account_id: &str) -> bool {
    !account_id.is_empty()
        && account_id.len() <= 128
        && account_id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

/// Gọi dịch vụ phụ BotGuard HTTP (`POST {base}/phien/{account_id}/snapshot`).
pub async fn goi_botguard_snapshot(
    http_client: &reqwest::Client,
    botguard_url_opt: Option<&str>,
    botguard_key_opt: Option<&str>,
    account_id: &str,
    prompt: &str,
    cho_phep_loopback: bool,
    timeout_dur: Duration,
) -> Result<KetQuaBotGuard, LoiGeminiWeb> {
    let Some(raw_url) = botguard_url_opt.map(str::trim).filter(|s| !s.is_empty()) else {
        return Err(LoiGeminiWeb::botguard_chua_cau_hinh(
            "Đường truyền mới chưa được cấu hình dịch vụ BotGuard.",
        ));
    };

    if !account_id_hop_le(account_id) {
        tracing::warn!(
            ma_loai = "botguard_invalid_request",
            "gemini-web: mã tài khoản BotGuard không hợp lệ"
        );
        return Err(LoiGeminiWeb::botguard_loi_voi_ma(
            "botguard_invalid_request",
            "Yêu cầu tới dịch vụ BotGuard không hợp lệ.",
        ));
    }

    let base = raw_url.trim_end_matches('/');
    let target_url = format!("{base}/phien/{account_id}/snapshot");
    let (parsed_url, host, port, resolved_ip) =
        kiem_va_phan_giai_url(&target_url, cho_phep_loopback)
            .await
            .map_err(|e| {
                tracing::warn!(
                    ma_loai = "botguard_connection_error",
                    chi_tiet = %e,
                    "gemini-web: địa chỉ dịch vụ BotGuard bị từ chối"
                );
                LoiGeminiWeb::botguard_loi_voi_ma(
                    "botguard_connection_error",
                    "Không kết nối được dịch vụ BotGuard.",
                )
            })?;

    let client = if host.parse::<IpAddr>().is_ok() {
        http_client.clone()
    } else {
        reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(Duration::from_secs(10))
            .timeout(timeout_dur)
            .resolve(&host, SocketAddr::new(resolved_ip, port))
            .build()
            .map_err(|_| {
                tracing::warn!(
                    ma_loai = "botguard_connection_error",
                    "gemini-web: không khởi tạo được kết nối HTTP tới dịch vụ BotGuard"
                );
                LoiGeminiWeb::botguard_loi_voi_ma(
                    "botguard_connection_error",
                    "Không kết nối được dịch vụ BotGuard.",
                )
            })?
    };

    let body = serde_json::json!({
        "query_text": prompt,
        "cid": "",
        "rid": "",
        "rcid": "",
    });
    let mut req = client
        .post(parsed_url.as_str())
        .timeout(timeout_dur)
        .json(&body);
    if let Some(key) = botguard_key_opt.map(str::trim).filter(|s| !s.is_empty()) {
        req = req.header(AUTHORIZATION, format!("Bearer {key}"));
    }

    let resp = req.send().await.map_err(|e| {
        if e.is_timeout() {
            tracing::warn!(
                ma_loai = "botguard_timeout",
                "gemini-web: dịch vụ BotGuard hết thời gian phản hồi"
            );
            LoiGeminiWeb::botguard_loi_voi_ma(
                "botguard_timeout",
                "Dịch vụ BotGuard hết thời gian phản hồi.",
            )
        } else {
            tracing::warn!(
                ma_loai = "botguard_connection_error",
                "gemini-web: không kết nối được dịch vụ BotGuard"
            );
            LoiGeminiWeb::botguard_loi_voi_ma(
                "botguard_connection_error",
                "Không kết nối được dịch vụ BotGuard.",
            )
        }
    })?;

    if !resp.status().is_success() {
        tracing::warn!(
            ma_loai = "botguard_protocol_error",
            ma_http = resp.status().as_u16(),
            "gemini-web: dịch vụ BotGuard trả mã HTTP lỗi"
        );
        return Err(LoiGeminiWeb::botguard_loi_voi_ma(
            "botguard_protocol_error",
            "Dịch vụ BotGuard trả phản hồi không hợp lệ.",
        ));
    }

    let text = doc_text_gioi_han(resp, TOI_DA_PHAN_HOI_BOTGUARD, "botguard_snapshot")
        .await
        .map_err(|_| {
            tracing::warn!(
                ma_loai = "botguard_protocol_error",
                "gemini-web: không đọc được phản hồi dịch vụ BotGuard"
            );
            LoiGeminiWeb::botguard_loi_voi_ma(
                "botguard_protocol_error",
                "Dịch vụ BotGuard trả phản hồi không hợp lệ.",
            )
        })?;
    let val: Value = serde_json::from_str(&text).map_err(|_| {
        tracing::warn!(
            ma_loai = "botguard_protocol_error",
            "gemini-web: phản hồi dịch vụ BotGuard không phải JSON hợp lệ"
        );
        LoiGeminiWeb::botguard_loi_voi_ma(
            "botguard_protocol_error",
            "Dịch vụ BotGuard trả phản hồi không hợp lệ.",
        )
    })?;

    let response = val
        .get("response")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| {
            tracing::warn!(
                ma_loai = "botguard_protocol_error",
                "gemini-web: phản hồi dịch vụ BotGuard thiếu trường response"
            );
            LoiGeminiWeb::botguard_loi_voi_ma(
                "botguard_protocol_error",
                "Dịch vụ BotGuard trả phản hồi không hợp lệ.",
            )
        })?
        .to_string();
    let salt = val
        .get("salt")
        .and_then(Value::as_str)
        .ok_or_else(|| {
            tracing::warn!(
                ma_loai = "botguard_protocol_error",
                "gemini-web: phản hồi dịch vụ BotGuard thiếu trường salt"
            );
            LoiGeminiWeb::botguard_loi_voi_ma(
                "botguard_protocol_error",
                "Dịch vụ BotGuard trả phản hồi không hợp lệ.",
            )
        })?
        .to_string();

    Ok(KetQuaBotGuard { response, salt })
}

// ---------------------------------------------------------------------------
// 7. Vòng đời bootstrap_app & chay_luot_process_session.
// ---------------------------------------------------------------------------

fn kiem_ma_http_voi_headers(
    status: reqwest::StatusCode,
    headers: &HeaderMap,
    buoc: &str,
) -> Result<(), LoiGeminiWeb> {
    let ma = status.as_u16();
    if ma == 401_u16 {
        return Err(LoiGeminiWeb::xac_thuc(format!(
            "Xác thực bị từ chối ở bước {buoc} (HTTP 401)"
        )));
    }
    if ma == 403_u16 {
        return Err(LoiGeminiWeb::bi_chan_truy_cap(format!(
            "Truy cập bị từ chối ở bước {buoc} (HTTP 403)"
        )));
    }
    if ma == 429_u16 {
        let cho_giay = LoiGeminiWeb::trich_retry_after_giay(headers);
        return Err(LoiGeminiWeb::han_muc_voi_cho(
            format!("Giới hạn lượt gọi ở bước {buoc} (HTTP 429)"),
            cho_giay,
        ));
    }
    if !status.is_success() {
        return Err(LoiGeminiWeb::may_chu(format!(
            "Máy chủ trả về lỗi ở bước {buoc} (HTTP {ma})"
        )));
    }
    Ok(())
}

fn la_url_loopback(url_str: &str) -> bool {
    let Ok(parsed) = reqwest::Url::parse(url_str) else {
        return false;
    };
    let Some(host) = parsed.host_str() else {
        return false;
    };
    let h = host.trim();
    if let Some(v6) = h.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
        return v6
            .parse::<std::net::Ipv6Addr>()
            .is_ok_and(|ip| ip.is_loopback());
    }
    h.eq_ignore_ascii_case("localhost") || h.parse::<IpAddr>().is_ok_and(|ip| ip.is_loopback())
}

async fn doc_text_gioi_han(
    mut resp: reqwest::Response,
    toi_da_bytes: usize,
    buoc: &str,
) -> Result<String, LoiGeminiWeb> {
    if let Some(len) = resp.content_length()
        && len > u64::try_from(toi_da_bytes).unwrap_or(u64::MAX)
    {
        return Err(LoiGeminiWeb::may_chu(format!(
            "Phản hồi ở bước {buoc} vượt giới hạn kích thước"
        )));
    }
    let mut buf = Vec::new();
    while let Some(manh) = resp
        .chunk()
        .await
        .map_err(|_| LoiGeminiWeb::may_chu(format!("Lỗi đọc phản hồi ở bước {buoc}")))?
    {
        let tong = buf.len().checked_add(manh.len()).ok_or_else(|| {
            LoiGeminiWeb::may_chu(format!("Phản hồi ở bước {buoc} tràn kích thước"))
        })?;
        if tong > toi_da_bytes {
            return Err(LoiGeminiWeb::may_chu(format!(
                "Phản hồi ở bước {buoc} vượt giới hạn kích thước"
            )));
        }
        buf.extend_from_slice(&manh);
    }
    String::from_utf8(buf).map_err(|_| {
        LoiGeminiWeb::may_chu(format!("Phản hồi ở bước {buoc} không phải UTF-8 hợp lệ"))
    })
}

fn chuoi_an_toan_header(s: &str) -> bool {
    !s.is_empty() && !s.bytes().any(|b| b < 0x20 || b == 0x7f)
}

/// Tải trang `{url_goc}/app`, cập nhật `Set-Cookie` và trích xuất `ThongTinPhienMoi`.
pub async fn bootstrap_app(
    http_client: &reqwest::Client,
    url_goc: &str,
    cookies: &mut BTreeMap<String, String>,
    timeout_dur: Duration,
) -> Result<ThongTinPhienMoi, LoiGeminiWeb> {
    bootstrap_app_voi_ua(http_client, url_goc, cookies, timeout_dur, None).await
}

/// Tải trang `{url_goc}/app` kèm tuỳ chọn `User-Agent`, cập nhật `Set-Cookie` và trích xuất `ThongTinPhienMoi`.
pub async fn bootstrap_app_voi_ua(
    http_client: &reqwest::Client,
    url_goc: &str,
    cookies: &mut BTreeMap<String, String>,
    timeout_dur: Duration,
    user_agent: Option<&str>,
) -> Result<ThongTinPhienMoi, LoiGeminiWeb> {
    let goc_sach = url_goc.trim().trim_end_matches('/');
    let goc = if goc_sach.is_empty() {
        NGUON_MAC_DINH
    } else {
        goc_sach
    };
    let app_url = format!("{goc}/app");

    let mut req = http_client
        .get(&app_url)
        .header(
            ACCEPT,
            "text/html,application/xhtml+xml,application/xml;q=0.9,*/*;q=0.8",
        )
        .timeout(timeout_dur);
    if let Some(ua) = user_agent
        && chuoi_an_toan_header(ua)
    {
        req = req.header(USER_AGENT, ua);
    }
    let cookie_header = super::client::tao_header_cookie_cho_url(cookies, &app_url);
    if chuoi_an_toan_header(&cookie_header) {
        req = req.header(COOKIE, cookie_header);
    }

    let resp = req.send().await.map_err(|e| {
        if e.is_timeout() {
            LoiGeminiWeb::het_gio("Hết thời gian chờ khi tải trang /app")
        } else {
            LoiGeminiWeb::may_chu("Không kết nối được máy chủ khi tải trang /app")
        }
    })?;

    if resp.url().host_str().is_some_and(|h| h.eq_ignore_ascii_case("accounts.google.com")) {
        return Err(LoiGeminiWeb::xac_thuc(
            "Phiên cookie hết hạn: bị chuyển hướng tới accounts.google.com",
        ));
    }
    if super::client::la_redirect_dang_nhap(resp.status(), resp.headers(), goc) {
        return Err(LoiGeminiWeb::xac_thuc(
            "Phiên cookie hết hạn: chuyển hướng tới accounts.google.com",
        ));
    }
    if resp.status().is_redirection() {
        return Err(LoiGeminiWeb::may_chu(format!(
            "Trang /app chuyển hướng bất thường (HTTP {})",
            resp.status().as_u16()
        )));
    }

    let ma_http = resp.status().as_u16();
    if ma_http != 401_u16 && ma_http != 403_u16 {
        cap_nhat_cookies_tu_set_cookie(resp.headers(), cookies);
    }
    kiem_ma_http_voi_headers(resp.status(), resp.headers(), "bootstrap_app")?;

    let html = tokio::time::timeout(
        timeout_dur,
        doc_text_gioi_han(resp, TOI_DA_BO_DEM_WEBCHANNEL, "bootstrap_app"),
    )
    .await
    .map_err(|_| LoiGeminiWeb::het_gio("Hết thời gian chờ khi đọc nội dung /app"))??;

    let la_loopback = la_url_loopback(goc);
    trich_thong_tin_phien_voi_origin(&html, goc, la_loopback).ok_or_else(|| {
        LoiGeminiWeb::may_chu("Trang /app thiếu mã phiên SNlM0e hoặc cấu trúc không hợp lệ")
    })
}

fn ap_dung_base_headers(
    mut req: reqwest::RequestBuilder,
    base_headers: &[(reqwest::header::HeaderName, String)],
) -> reqwest::RequestBuilder {
    for (ten, gia_tri) in base_headers {
        req = req.header(ten, gia_tri.as_str());
    }
    req
}

#[allow(clippy::too_many_arguments)]
async fn gui_khung_webchannel(
    http_client: &reqwest::Client,
    process_url: &str,
    base_headers: &[(reqwest::header::HeaderName, String)],
    cookies_map: &mut BTreeMap<String, String>,
    gsessionid: &str,
    sid: &str,
    rid_str: String,
    last_aid: i64,
    offset: u64,
    payload: &[u8],
    timeout_dur: Duration,
) -> Result<(), LoiGeminiWeb> {
    let aid_str = last_aid.to_string();
    let zx = tao_zx();
    let ofs_str = offset.to_string();
    let data_b64 = STANDARD.encode(payload);

    let req = ap_dung_base_headers(
        http_client
            .post(process_url)
            .query(&[
                ("VER", "8"),
                ("gsessionid", gsessionid),
                ("SID", sid),
                ("RID", rid_str.as_str()),
                ("AID", aid_str.as_str()),
                ("zx", zx.as_str()),
                ("t", "1"),
            ])
            .form(&[
                ("count", "1"),
                ("ofs", ofs_str.as_str()),
                ("req0___data__", data_b64.as_str()),
            ])
            .timeout(timeout_dur),
        base_headers,
    );

    let buoc = format!("processSession_frame_{offset}");
    let resp = req.send().await.map_err(|e| {
        if e.is_timeout() {
            LoiGeminiWeb::het_gio(format!("Hết thời gian chờ ở bước {buoc}"))
        } else {
            LoiGeminiWeb::may_chu(format!("Lỗi kết nối ở bước {buoc}"))
        }
    })?;
    let ma_http = resp.status().as_u16();
    if ma_http != 401_u16 && ma_http != 403_u16 {
        cap_nhat_cookies_tu_set_cookie(resp.headers(), cookies_map);
    }
    kiem_ma_http_voi_headers(resp.status(), resp.headers(), &buoc)
}

/// Người nhận bỏ đi giữa chừng thì thôi, không phải lỗi; Gemini sửa chữ
/// đã phát ở bản cuối thì báo lỗi trước khi gửi thêm đoạn nào.
pub(super) async fn phat_not(
    ghep: &mut GhepChu,
    tx: &tokio::sync::mpsc::Sender<String>,
) -> Result<(), LoiGeminiWeb> {
    let con = ghep.het();
    ghep.kiem_phan_da_phat()?;
    if !con.is_empty() {
        let _ = tx.send(con).await;
    }
    Ok(())
}

/// Chạy trọn 1 lượt sinh nội dung qua WebChannel `processSession` và phát từng delta vào `tx`.
#[allow(clippy::too_many_arguments)]
pub async fn chay_luot_process_session(
    http_client: &reqwest::Client,
    url_goc_trang: &str,
    thong_tin: &ThongTinPhienMoi,
    cookies_map: &BTreeMap<String, String>,
    prompt: &str,
    model: &ModelKhaDung,
    tx: tokio::sync::mpsc::Sender<String>,
    botguard_url: Option<&str>,
    botguard_key: Option<&str>,
    account_id: &str,
    cho_phep_loopback: bool,
    max_resp_bytes: usize,
    timeout_dur: Duration,
) -> Result<(), LoiGeminiWeb> {
    chay_luot_process_session_voi_tuy_chon(
        http_client,
        url_goc_trang,
        thong_tin,
        cookies_map,
        prompt,
        model,
        tx,
        botguard_url,
        botguard_key,
        account_id,
        cho_phep_loopback,
        max_resp_bytes,
        timeout_dur,
        &TuyChonLuotMoi::default(),
    )
    .await
}

/// Chạy trọn 1 lượt `processSession` kèm tuỳ chọn `temporary`, `thinking_level`.
#[allow(clippy::too_many_arguments)]
pub async fn chay_luot_process_session_voi_tuy_chon(
    http_client: &reqwest::Client,
    url_goc_trang: &str,
    thong_tin: &ThongTinPhienMoi,
    cookies_map: &BTreeMap<String, String>,
    prompt: &str,
    model: &ModelKhaDung,
    tx: tokio::sync::mpsc::Sender<String>,
    botguard_url: Option<&str>,
    botguard_key: Option<&str>,
    account_id: &str,
    cho_phep_loopback: bool,
    max_resp_bytes: usize,
    timeout_dur: Duration,
    tuy_chon: &TuyChonLuotMoi,
) -> Result<(), LoiGeminiWeb> {
    chay_luot_process_session_voi_bang_chung(
        http_client,
        url_goc_trang,
        thong_tin,
        cookies_map,
        prompt,
        model,
        tx,
        botguard_url,
        botguard_key,
        account_id,
        cho_phep_loopback,
        max_resp_bytes,
        timeout_dur,
        tuy_chon,
        None,
        None,
    )
    .await
}

/// Chạy trọn 1 lượt `processSession` kèm tuỳ chọn mở rộng, bằng chứng BotGuard có sẵn và `User-Agent`.
#[allow(clippy::too_many_arguments)]
pub async fn chay_luot_process_session_voi_bang_chung(
    http_client: &reqwest::Client,
    url_goc_trang: &str,
    thong_tin: &ThongTinPhienMoi,
    cookies_map: &BTreeMap<String, String>,
    prompt: &str,
    model: &ModelKhaDung,
    tx: tokio::sync::mpsc::Sender<String>,
    botguard_url: Option<&str>,
    botguard_key: Option<&str>,
    account_id: &str,
    cho_phep_loopback: bool,
    max_resp_bytes: usize,
    timeout_dur: Duration,
    tuy_chon: &TuyChonLuotMoi,
    bang_chung_san: Option<&KetQuaBotGuard>,
    user_agent: Option<&str>,
) -> Result<(), LoiGeminiWeb> {
    let mut ck = cookies_map.clone();
    chay_luot_process_session_voi_cookies_mut(
        http_client,
        url_goc_trang,
        thong_tin,
        &mut ck,
        prompt,
        model,
        tx,
        botguard_url,
        botguard_key,
        account_id,
        cho_phep_loopback,
        max_resp_bytes,
        timeout_dur,
        tuy_chon,
        bang_chung_san,
        user_agent,
        &|| Ok(()),
    )
    .await
    .map(|_| ())
}

async fn gui_delta_co_han(
    tx: &tokio::sync::mpsc::Sender<String>,
    delta: String,
    han_luong: tokio::time::Instant,
) -> Result<bool, LoiGeminiWeb> {
    if delta.is_empty() {
        return Ok(true);
    }
    tokio::time::timeout_at(han_luong, tx.send(delta))
        .await
        .map(|kq| kq.is_ok())
        .map_err(|_| LoiGeminiWeb::het_gio("Hết thời gian chờ luồng phản hồi processSession"))
}

async fn phat_not_co_han(
    ghep: &mut GhepChu,
    tx: &tokio::sync::mpsc::Sender<String>,
    han_luong: tokio::time::Instant,
) -> Result<(), LoiGeminiWeb> {
    let delta = ghep.het();
    ghep.kiem_phan_da_phat()?;
    gui_delta_co_han(tx, delta, han_luong).await?;
    Ok(())
}

async fn ket_thuc_luong_eof(
    dem_su_kien: usize,
    done_seen: bool,
    ghep: &mut GhepChu,
    tx: &tokio::sync::mpsc::Sender<String>,
    han_luong: tokio::time::Instant,
) -> Result<(), LoiGeminiWeb> {
    if dem_su_kien == 0 {
        return Err(LoiGeminiWeb::may_chu(
            "đáp án không đúng cấu trúc processSession",
        ));
    }
    if !done_seen {
        return Err(LoiGeminiWeb::may_chu("Phản hồi processSession chưa hoàn tất"));
    }
    phat_not_co_han(ghep, tx, han_luong).await
}

fn header_kenh_hien_tai(
    co_so: &[(reqwest::header::HeaderName, String)],
    cookies: &BTreeMap<String, String>,
    url: &str,
) -> Vec<(reqwest::header::HeaderName, String)> {
    let mut headers = co_so.to_vec();
    let cookie = super::client::tao_header_cookie_cho_url(cookies, url);
    if !cookie.is_empty() && chuoi_an_toan_header(&cookie) {
        headers.push((COOKIE, cookie));
    }
    headers
}

async fn don_kenh_sau_luot<T>(
    ket_qua: Result<Vec<String>, LoiGeminiWeb>,
    ket_thuc: Result<T, LoiGeminiWeb>,
    req_term: reqwest::RequestBuilder,
) -> Result<Vec<String>, LoiGeminiWeb> {
    if ket_thuc.is_err() {
        tracing::debug!("gemini-web: không gửi được khung kết thúc processSession");
    }
    if req_term.send().await.is_err() {
        tracing::debug!("gemini-web: đóng kênh processSession lỗi");
    }
    ket_qua
}

/// Chạy trọn 1 lượt `processSession` và cập nhật `Set-Cookie` trực tiếp vào `cookies_map`
/// trước khi kiểm tra mã lỗi 429/5xx (bỏ qua 401/403). Trả địa chỉ các ảnh Gemini vẽ trong lượt.
#[allow(clippy::too_many_arguments)]
pub async fn chay_luot_process_session_voi_cookies_mut(
    http_client: &reqwest::Client,
    url_goc_trang: &str,
    thong_tin: &ThongTinPhienMoi,
    cookies_map: &mut BTreeMap<String, String>,
    prompt: &str,
    model: &ModelKhaDung,
    tx: tokio::sync::mpsc::Sender<String>,
    botguard_url: Option<&str>,
    botguard_key: Option<&str>,
    account_id: &str,
    cho_phep_loopback: bool,
    max_resp_bytes: usize,
    timeout_dur: Duration,
    tuy_chon: &TuyChonLuotMoi,
    bang_chung_san: Option<&KetQuaBotGuard>,
    user_agent: Option<&str>,
    con_duoc_gui: &(dyn Fn() -> Result<(), LoiGeminiWeb> + Send + Sync),
) -> Result<Vec<String>, LoiGeminiWeb> {
    let process_url = kiem_url_process_session(
        url_goc_trang,
        thong_tin.process_session_base_url.as_deref(),
    )
    .map_err(|e| LoiGeminiWeb::may_chu(format!("địa chỉ processSession không hợp lệ: {e}")))?;

    let session_uuid = tao_uuid_v4_hoa();
    let request_uuid = tao_uuid_v4_hoa();
    let mut rid = tao_rid_khoi_dau();
    let mut rid_ke = || -> String {
        rid = rid.saturating_add(1);
        rid.to_string()
    };

    let mut ctx = NguCanhHeaderModel::tu_model(
        model,
        &thong_tin.ngon_ngu,
        &thong_tin.build_label,
        &session_uuid,
        &request_uuid,
        "UTC",
    );
    ctx.temporary = tuy_chon.temporary;
    if let Some(lv) = tuy_chon.thinking_level {
        ctx.thinking = true;
        ctx.thinking_level = lv.gia_tri_proto();
    }
    let model_headers: BTreeMap<String, String> = tao_bo_header_model(&ctx, true)
        .into_iter()
        .filter(|(k, _)| k.ends_with("-bin"))
        .collect();
    let ma_nguon_opt = (!thong_tin.w3yyqf.is_empty()).then_some(thong_tin.w3yyqf.as_str());
    let uy_quyen = tao_header_uy_quyen(cookies_map, NGUON_MAC_DINH, ma_nguon_opt, None);

    let mut bang_header_kenh: Vec<(String, String)> = Vec::new();
    if !uy_quyen.is_empty() {
        bang_header_kenh.push(("Authorization".to_string(), uy_quyen));
    }
    bang_header_kenh.push(("X-Goog-AuthUser".to_string(), "0".to_string()));
    if !thong_tin.api_key.is_empty() {
        bang_header_kenh.push(("X-Goog-Api-Key".to_string(), thong_tin.api_key.clone()));
    }
    if !thong_tin.server_token.is_empty() {
        bang_header_kenh.push((
            "X-Server-Token".to_string(),
            thong_tin.server_token.clone(),
        ));
    }
    for (k, v) in model_headers {
        bang_header_kenh.push((k, v));
    }
    bang_header_kenh.push((
        "X-WebChannel-Content-Type".to_string(),
        "application/x-protobuf".to_string(),
    ));

    let chuoi_http_headers = bang_header_kenh
        .into_iter()
        .filter(|(k, v)| chuoi_an_toan_header(k) && chuoi_an_toan_header(v))
        .map(|(k, v)| format!("{k}:{v}"))
        .collect::<Vec<_>>()
        .join("\r\n");

    let mut base_headers = vec![
        (
            reqwest::header::ORIGIN,
            NGUON_MAC_DINH.to_string(),
        ),
        (REFERER, format!("{NGUON_MAC_DINH}/")),
        (ACCEPT, "*/*".to_string()),
    ];
    if let Some(ua) = user_agent
        && chuoi_an_toan_header(ua)
    {
        base_headers.push((USER_AGENT, ua.to_string()));
    }

    // 1. Bind kênh WebChannel (count=0)
    let rid_bind = rid_ke();
    let zx_bind = tao_zx();
    let r_bind = ap_dung_base_headers(
        http_client
            .post(&process_url)
            .query(&[
                ("VER", "8"),
                ("RID", rid_bind.as_str()),
                ("CVER", "22"),
                ("X-HTTP-Session-Id", "gsessionid"),
                ("$httpHeaders", chuoi_http_headers.as_str()),
                ("zx", zx_bind.as_str()),
                ("t", "1"),
            ])
            .form(&[("count", "0")])
            .timeout(timeout_dur),
        &header_kenh_hien_tai(&base_headers, cookies_map, &process_url),
    )
    .send()
    .await
    .map_err(|e| {
        if e.is_timeout() {
            LoiGeminiWeb::het_gio("Hết thời gian chờ khi bind processSession")
        } else {
            LoiGeminiWeb::may_chu("Không kết nối được khi bind processSession")
        }
    })?;

    let bind_ma = r_bind.status().as_u16();
    if bind_ma != 401_u16 && bind_ma != 403_u16 {
        cap_nhat_cookies_tu_set_cookie(r_bind.headers(), cookies_map);
    }
    kiem_ma_http_voi_headers(r_bind.status(), r_bind.headers(), "processSession_bind")?;

    let gsessionid_opt = r_bind
        .headers()
        .get("x-http-session-id")
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);

    let gioi_han_bind = if max_resp_bytes > 0 {
        max_resp_bytes.min(TOI_DA_BO_DEM_WEBCHANNEL)
    } else {
        TOI_DA_BO_DEM_WEBCHANNEL
    };
    let bind_text = tokio::time::timeout(
        timeout_dur,
        doc_text_gioi_han(r_bind, gioi_han_bind, "processSession_bind"),
    )
    .await
    .map_err(|_| LoiGeminiWeb::het_gio("Hết thời gian chờ khi đọc phản hồi bind"))??;

    let sid = trich_sid_tu_bind(&bind_text);
    let (Some(sid), Some(gsessionid)) = (sid, gsessionid_opt) else {
        return Err(LoiGeminiWeb::may_chu(
            "phản hồi bind processSession thiếu SID hoặc gsessionid",
        ));
    };

    let mut last_aid = 0_i64;
    if let Ok(khung_bind) = BoTachKhungWebChannel::new().nap(bind_text.as_bytes()) {
        for k in &khung_bind {
            if let Some(aid_bind) = lay_aid_lon_nhat(k) {
                last_aid = last_aid.max(aid_bind);
            }
        }
    }

    // 2. Dùng bằng chứng BotGuard có sẵn hoặc gọi dịch vụ phụ HTTP trước khi gửi khung ngữ cảnh ofs=0.
    let bg = match bang_chung_san {
        Some(bg_san) => bg_san.clone(),
        None => {
            goi_botguard_snapshot(
                http_client,
                botguard_url,
                botguard_key,
                account_id,
                prompt,
                cho_phep_loopback,
                timeout_dur,
            )
            .await?
        }
    };

    let context_bytes = tao_context_payload_day_du(
        false,
        "",
        model,
        &thong_tin.ngon_ngu,
        &request_uuid,
        &bg.response,
        &bg.salt,
        tuy_chon,
    );
    let prompt_bytes = tao_prompt_payload(prompt, &tuy_chon.tep);

    // Mở kênh và lấy bằng chứng mất vài giây: tài khoản bị tạm dừng trong lúc đó thì câu hỏi không được rời máy.
    con_duoc_gui()?;
    let ket_qua: Result<Vec<String>, LoiGeminiWeb> = async {
        // 3. Gửi khung ngữ cảnh ofs=0
        gui_khung_webchannel(
            http_client,
            &process_url,
            &header_kenh_hien_tai(&base_headers, cookies_map, &process_url),
            cookies_map,
            &gsessionid,
            &sid,
            rid_ke(),
            last_aid,
            0_u64,
            &context_bytes,
            timeout_dur,
        )
        .await?;

        // 4. Mở back-channel GET stream + đẩy khung prompt ofs=1
        let aid_stream = last_aid.to_string();
        let zx_stream = tao_zx();
        let mut r_stream = ap_dung_base_headers(
            http_client
                .get(&process_url)
                .query(&[
                    ("gsessionid", gsessionid.as_str()),
                    ("VER", "8"),
                    ("RID", "rpc"),
                    ("SID", sid.as_str()),
                    ("AID", aid_stream.as_str()),
                    ("CI", "0"),
                    ("TYPE", "xmlhttp"),
                    ("zx", zx_stream.as_str()),
                    ("t", "1"),
                ])
                .timeout(timeout_dur),
            &header_kenh_hien_tai(&base_headers, cookies_map, &process_url),
        )
        .send()
        .await
        .map_err(|e| {
            if e.is_timeout() {
                LoiGeminiWeb::het_gio("Hết thời gian chờ khi mở luồng processSession")
            } else {
                LoiGeminiWeb::may_chu("Không mở được luồng processSession")
            }
        })?;

        let stream_ma = r_stream.status().as_u16();
        if stream_ma != 401_u16 && stream_ma != 403_u16 {
            cap_nhat_cookies_tu_set_cookie(r_stream.headers(), cookies_map);
        }
        kiem_ma_http_voi_headers(r_stream.status(), r_stream.headers(), "processSession_stream")?;

        // Khung kế mới mang câu hỏi: kiểm lần nữa vì mở luồng nhận cũng phải chờ mạng.
        con_duoc_gui()?;
        gui_khung_webchannel(
            http_client,
            &process_url,
            &header_kenh_hien_tai(&base_headers, cookies_map, &process_url),
            cookies_map,
            &gsessionid,
            &sid,
            rid_ke(),
            last_aid,
            1_u64,
            &prompt_bytes,
            timeout_dur,
        )
        .await?;

        let mut bo_tach = BoTachKhungWebChannel::new();
        let mut ghep = GhepChu::moi(tuy_chon.chi_ban_cuoi);
        let mut anh = Vec::new();
        let mut last_seq = -1_i64;
        let mut dem_su_kien = 0_usize;
        let mut done_seen = false;
        let mo_luong = std::time::Instant::now();
        let mut tong_bytes = 0_usize;
        let han_luong = tokio::time::Instant::now() + timeout_dur;

        loop {
            let chunk_opt = tokio::time::timeout_at(han_luong, r_stream.chunk())
                .await
                .map_err(|_| LoiGeminiWeb::het_gio("Hết thời gian chờ luồng phản hồi processSession"))?
                .map_err(|e| {
                    if e.is_timeout() {
                        LoiGeminiWeb::het_gio("Hết thời gian chờ luồng phản hồi processSession")
                    } else {
                        LoiGeminiWeb::may_chu("Lỗi đọc luồng phản hồi processSession")
                    }
                })?;
            let Some(manh) = chunk_opt else {
                break;
            };
            tong_bytes = tong_bytes
                .checked_add(manh.len())
                .ok_or_else(|| LoiGeminiWeb::may_chu("Phản hồi processSession tràn kích thước"))?;
            if max_resp_bytes > 0 && tong_bytes > max_resp_bytes {
                return Err(LoiGeminiWeb::may_chu(
                    "Phản hồi processSession vượt giới hạn kích thước",
                ));
            }

            let cac_khung = bo_tach.nap(&manh).map_err(|e| {
                LoiGeminiWeb::may_chu(format!("Khung WebChannel không hợp lệ: {e}"))
            })?;

            for khung in cac_khung.into_iter().flat_map(tach_lenh_dong) {
                let khung = &khung;
                kiem_loi_khung_webchannel(khung)?;
                if la_khung_dong(khung) {
                    if dem_su_kien == 0 {
                        return Err(LoiGeminiWeb::may_chu(
                            "kênh processSession đóng trước khi có dữ liệu",
                        ));
                    }
                    ket_thuc_luong_eof(dem_su_kien, done_seen, &mut ghep, &tx, han_luong).await?;
                    return Ok(anh);
                }
                if let Some(aid_moi) = lay_aid_lon_nhat(khung)
                    && aid_moi > last_aid
                {
                    last_aid = aid_moi;
                }

                let Some(su_kien) = giai_ma_khung_webchannel(khung) else {
                    continue;
                };
                if su_kien.seq <= last_seq {
                    continue;
                }
                last_seq = su_kien.seq;
                dem_su_kien += 1;

                if matches!(tuy_chon.cong_cu, CongCu::Video { .. }) {
                    if !su_kien.video.is_empty() {
                        anh = su_kien.video;
                    }
                } else if matches!(tuy_chon.cong_cu, CongCu::Nhac) {
                    if su_kien.nhac_co {
                        anh = su_kien.nhac;
                    }
                } else if !su_kien.anh.is_empty() {
                    anh = su_kien.anh;
                }
                if dem_su_kien == 1 {
                    tracing::info!(ms = mo_luong.elapsed().as_millis(), "gemini-web: Gemini bắt đầu trả lời");
                }
                if !su_kien.text.is_empty() {
                    let delta = ghep.nap(&su_kien.text, su_kien.done);
                    ghep.kiem_phan_da_phat()?;
                    if !gui_delta_co_han(&tx, delta, han_luong).await? {
                        return Ok(anh);
                    }
                }

                if su_kien.done {
                    done_seen = true;
                }
                if done_seen && !su_kien.conversation_token.is_empty() {
                    phat_not_co_han(&mut ghep, &tx, han_luong).await?;
                    return Ok(anh);
                }
            }
        }

        ket_thuc_luong_eof(dem_su_kien, done_seen, &mut ghep, &tx, han_luong).await?;
        Ok(anh)
    }
    .await;

    // 5. Đảm bảo gửi khung kết thúc ofs=2 và TYPE=terminate khi kết thúc.
    let end_payload = tao_end_payload();
    let ket_thuc = gui_khung_webchannel(
        http_client,
        &process_url,
        &header_kenh_hien_tai(&base_headers, cookies_map, &process_url),
        cookies_map,
        &gsessionid,
        &sid,
        rid_ke(),
        last_aid,
        2_u64,
        &end_payload,
        timeout_dur,
    )
    .await;

    let term_rid = rid_ke();
    let term_zx = tao_zx();
    let req_term = ap_dung_base_headers(
        http_client
            .post(&process_url)
            .query(&[
                ("VER", "8"),
                ("gsessionid", gsessionid.as_str()),
                ("SID", sid.as_str()),
                ("RID", term_rid.as_str()),
                ("TYPE", "terminate"),
                ("zx", term_zx.as_str()),
                ("t", "1"),
            ])
            .timeout(Duration::from_secs(10)),
        &header_kenh_hien_tai(&base_headers, cookies_map, &process_url),
    );
    don_kenh_sau_luot(ket_qua, ket_thuc, req_term).await
}

// ---------------------------------------------------------------------------
// 8. Kiểm thử đơn vị.
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_sapisidhash_khop_vector_chuan() {
        let mut cookies = BTreeMap::new();
        cookies.insert("SAPISID".to_string(), "sapi_abc".to_string());
        cookies.insert("__Secure-1PAPISID".to_string(), "1p_def".to_string());
        cookies.insert("__Secure-3PAPISID".to_string(), "3p_ghi".to_string());

        let co_ma = tao_header_uy_quyen(
            &cookies,
            NGUON_MAC_DINH,
            Some("12345678901234567890"),
            Some(1_700_000_000_i64),
        );
        assert_eq!(
            co_ma,
            "SAPISIDHASH 1700000000_1ab560838485c04a4b5920627d1b043264ef2af3_u \
             SAPISID1PHASH 1700000000_d5be56f723fdb0979191b571b37d8224a4f6460b_u \
             SAPISID3PHASH 1700000000_a18d5809d432ff7697f7e5b3828fd11dd94435b5_u"
        );

        let khong_ma = tao_header_uy_quyen(
            &cookies,
            NGUON_MAC_DINH,
            None,
            Some(1_700_000_000_i64),
        );
        assert_eq!(
            khong_ma,
            "SAPISIDHASH 1700000000_306e9a81db4b798c075c82d79ec2e36d6bc20d1f_u \
             SAPISID1PHASH 1700000000_93c59e64f0fdf3229b105157da2372952bd0ed0d_u \
             SAPISID3PHASH 1700000000_4ebf8122512fb67dc5cc00050f8b420893ac7b7c_u"
        );

        let thieu_sapi = BTreeMap::from([("__Secure-1PAPISID".to_string(), "only_1p".to_string())]);
        assert_eq!(
            tao_header_uy_quyen(&thieu_sapi, NGUON_MAC_DINH, None, Some(1_700_000_000_i64)),
            ""
        );
    }

    #[test]
    fn test_set_cookie_het_han_khong_gui_lai_va_khong_ky() {
        for raw in [
            "SAPISID=deleted; Max-Age=0; Path=/",
            "SAPISID=deleted; max-age=-1",
            "SAPISID=deleted; Expires=Thu, 01 Jan 1970 00:00:00 GMT",
            "SAPISID=deleted; expires=Wednesday, 09-Jun-21 10:18:14 GMT",
            "SAPISID=deleted; Expires=Thu, 01 Jan 1970 00:00:00 GMT; Max-Age=sai",
            "SAPISID=deleted; Max-Age=0; Expires=Fri, 01 Jan 2100 00:00:00 GMT",
        ] {
            let mut cookies = tach_tat_ca_cookie("SAPISID=gia-cu; KHAC=gia");
            let mut headers = HeaderMap::new();
            headers.insert(SET_COOKIE, raw.parse().expect("header"));
            cap_nhat_cookies_tu_set_cookie(&headers, &mut cookies);
            assert_eq!(tao_header_cookie(&cookies), "KHAC=gia");
            assert!(tao_header_uy_quyen(&cookies, NGUON_MAC_DINH, None, None).is_empty());
        }

        let mut cookies = BTreeMap::new();
        let mut headers = HeaderMap::new();
        headers.insert(SET_COOKIE, "SAPISID=gia-moi; Max-Age=60; Expires=Thu, 01 Jan 1970 00:00:00 GMT"
            .parse().expect("header"));
        cap_nhat_cookies_tu_set_cookie(&headers, &mut cookies);
        assert_eq!(tao_header_cookie(&cookies), "SAPISID=gia-moi");
    }

    #[test]
    fn test_header_kenh_theo_cookie_moi_nhat() {
        let url = "https://gemini.google.com/processSession";
        let client = reqwest::Client::new();
        let co_so = vec![(ACCEPT, "*/*".to_string())];
        let mut cookies = tach_tat_ca_cookie("__Secure-1PSIDTS=gia-cu");
        let tao_yeu_cau = |cookies: &BTreeMap<String, String>| {
            ap_dung_base_headers(
                client.post(url),
                &header_kenh_hien_tai(&co_so, cookies, url),
            ).build().expect("tạo yêu cầu")
        };
        let cu = tao_yeu_cau(&cookies);
        assert_eq!(cu.headers()[COOKIE], "__Secure-1PSIDTS=gia-cu");
        let mut headers = HeaderMap::new();
        headers.insert(SET_COOKIE, "__Secure-1PSIDTS=gia-moi; Path=/".parse().expect("header"));
        cap_nhat_cookies_tu_set_cookie(&headers, &mut cookies);
        let moi = tao_yeu_cau(&cookies);
        assert_eq!(moi.headers()[COOKIE], "__Secure-1PSIDTS=gia-moi");
        assert_eq!(moi.headers().get_all(COOKIE).iter().count(), 1);
        headers.insert(SET_COOKIE, "__Secure-1PSIDTS=; Path=/".parse().expect("header"));
        cap_nhat_cookies_tu_set_cookie(&headers, &mut cookies);
        assert!(!tao_yeu_cau(&cookies).headers().contains_key(COOKIE));
    }

    #[test]
    fn test_khung_dong_dung_lenh_dau_voi_aid_khac_nhau() {
        for aid in [0_i64, 2, 5, 123] {
            let raw = serde_json::json!([[aid, ["close"]]]).to_string();
            let du_lieu = format!("{}\n{raw}", raw.len());
            let ds = BoTachKhungWebChannel::new().nap(du_lieu.as_bytes()).expect("tách khung");
            assert_eq!(ds.len(), 1);
            assert!(la_khung_dong(&ds[0]));
        }
        assert!(!la_khung_dong(&serde_json::json!([[2, ["noop", "close"]]])));
        assert!(!la_khung_dong(&serde_json::json!([[-1, ["close"]]])));
        assert!(!la_khung_dong(&serde_json::json!([["5", ["close"]]])));
    }

    #[test]
    fn test_tach_lenh_dong_giu_su_kien_dung_truoc_trong_cung_mang() {
        let khung = serde_json::json!([[4, ["du-lieu"]], [5, ["close"]]]);
        let ra: Vec<serde_json::Value> = tach_lenh_dong(khung).collect();
        assert_eq!(
            ra,
            [
                serde_json::json!([[4, ["du-lieu"]]]),
                serde_json::json!([[5, ["close"]]])
            ]
        );
        assert!(!la_khung_dong(&ra[0]));
    }

    #[test]
    fn test_ghep_chu_giu_bieu_thuc_chi_so_cite() {
        let chu = "result = data[cite_id] + data[cite][cite_start][cite: 1, 2]";
        let mong_doi = "result = data[cite_id] + data[cite]";
        let mut ghep = GhepChu::moi(true);
        assert!(ghep.nap(chu, true).is_empty());
        assert_eq!(ghep.het(), mong_doi);

        let mut ghep = GhepChu::moi(false);
        let mut ra = ghep.nap("result = data[cit", false);
        ra.push_str(&ghep.nap(chu, true));
        ra.push_str(&ghep.het());
        assert_eq!(ra, mong_doi);
        assert_eq!(bo_dau_trich_nguon("[cite: ][cite: 1,][cite_2]", true), "[cite: ][cite: 1,][cite_2]");
    }

    #[test]
    fn test_ghep_chu_bao_loi_khi_sua_phan_da_phat() {
        let mut ghep = GhepChu::moi(false);
        assert_eq!(ghep.nap("Giá 10", false), "Giá 10");
        assert!(ghep.kiem_phan_da_phat().is_ok());
        assert!(ghep.nap("Giá 12 đồng", true).is_empty());
        assert!(ghep.kiem_phan_da_phat().is_err());

        let mut ghep = GhepChu::moi(false);
        assert_eq!(ghep.nap("Giá 10", false), "Giá 10");
        assert!(ghep.nap("Giá 1", true).is_empty());
        assert!(ghep.kiem_phan_da_phat().is_err());

        let mut ghep = GhepChu::moi(true);
        assert!(ghep.nap("Giá 10", false).is_empty());
        assert!(ghep.nap("Giá 12 đồng", true).is_empty());
        assert_eq!(ghep.het(), "Giá 12 đồng");
        assert!(ghep.kiem_phan_da_phat().is_ok());
    }

    #[tokio::test]
    async fn test_eof_thieu_done_khong_phat_ban_cuoi() {
        let (tx, mut rx) = tokio::sync::mpsc::channel(1);
        let mut ghep = GhepChu::moi(true);
        assert!(ghep.nap("Chưa hoàn tất", false).is_empty());
        let han = tokio::time::Instant::now() + Duration::from_secs(1);
        assert!(ket_thuc_luong_eof(1, false, &mut ghep, &tx, han).await.is_err());
        assert!(matches!(rx.try_recv(), Err(tokio::sync::mpsc::error::TryRecvError::Empty)));
        assert!(ghep.nap("Đã hoàn tất", true).is_empty());
        assert!(ket_thuc_luong_eof(2, true, &mut ghep, &tx, han).await.is_ok());
        assert_eq!(rx.try_recv().expect("bản cuối"), "Đã hoàn tất");
    }

    #[test]
    fn test_webchannel_xu_ly_su_kien_truoc_lenh_dong_cung_mang() {
        let su_kien = serde_json::json!([4, ["du-lieu-gia"]]);
        let dong = serde_json::json!([5, ["close"]]);
        let mang = serde_json::json!([su_kien, dong]).to_string();
        let du_lieu = format!("{}\n{mang}\n", mang.len());
        let cac_khung = BoTachKhungWebChannel::new()
            .nap(du_lieu.as_bytes()).expect("tách khung");
        let mut ds = cac_khung.into_iter().flat_map(tach_lenh_dong);
        let truoc = ds.next().expect("sự kiện trước khi đóng");
        assert!(!la_khung_dong(&truoc));
        assert_eq!(truoc, serde_json::json!([su_kien]));
        assert_eq!(lay_aid_lon_nhat(&truoc), Some(4));
        let sau = ds.next().expect("lệnh đóng");
        assert!(la_khung_dong(&sau));
        assert_eq!(sau, serde_json::json!([dong]));
        assert!(ds.next().is_none());
    }

    #[tokio::test]
    async fn test_het_han_khi_kenh_nhan_day_ca_delta_va_ban_cuoi() {
        let (tx, mut rx) = tokio::sync::mpsc::channel(1);
        tx.send("Đã đầy".to_string()).await.expect("gửi trước");
        let mut ghep = GhepChu::moi(true);
        assert!(ghep.nap("Bản cuối", true).is_empty());
        let han = tokio::time::Instant::now() + Duration::from_millis(20);
        let kq = tokio::time::timeout(
            Duration::from_secs(1),
            gui_delta_co_han(&tx, "Đoạn mới".to_string(), han),
        ).await.expect("không được treo khi gửi delta");
        assert!(kq.is_err());
        let kq = tokio::time::timeout(
            Duration::from_secs(1),
            phat_not_co_han(&mut ghep, &tx, han),
        ).await.expect("không được treo khi phát nốt");
        assert!(kq.is_err());
        assert_eq!(rx.try_recv().expect("đoạn cũ"), "Đã đầy");
        assert!(rx.try_recv().is_err());
    }

    #[tokio::test]
    async fn test_loi_xac_thuc_khi_don_kenh_van_terminate_va_giu_anh() {
        let listener = tokio::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0))
            .await.expect("mở máy giả");
        let dia_chi = listener.local_addr().expect("địa chỉ máy giả");
        let (tx, mut rx) = tokio::sync::mpsc::channel(1);
        let app = axum::Router::new().route(
            "/processSession",
            axum::routing::post(move |uri: axum::http::Uri| {
                let tx = tx.clone();
                async move {
                    tx.send(uri.query().unwrap_or_default().to_string()).await.expect("ghi yêu cầu");
                    axum::http::StatusCode::OK
                }
            }),
        );
        let may = tokio::spawn(async move {
            axum::serve(listener, app).await.expect("chạy máy giả");
        });
        let ket_thuc = kiem_ma_http_voi_headers(
            reqwest::StatusCode::UNAUTHORIZED,
            &HeaderMap::new(),
            "processSession_end",
        );
        assert!(matches!(&ket_thuc, Err(e) if matches!(e.loai, LoaiLoiGemini::XacThuc)));
        let anh = vec!["https://anh.invalid/gia".to_string()];
        let req = reqwest::Client::builder().no_proxy().build().expect("client")
            .post(format!("http://{dia_chi}/processSession"))
            .query(&[("TYPE", "terminate")])
            .timeout(Duration::from_secs(2));
        let kq = don_kenh_sau_luot(Ok(anh.clone()), ket_thuc, req).await;
        assert!(matches!(kq, Ok(ds) if ds == anh));
        assert_eq!(rx.try_recv().expect("phải đóng kênh"), "TYPE=terminate");
        may.abort();
    }

    #[test]
    fn test_protobuf_roundtrip_varint_va_nested() {
        for v in [0_u64, 1_u64, 127_u64, 128_u64, 300_u64, u64::from(u32::MAX), u64::MAX] {
            let encoded = ma_hoa_varint(v);
            let (decoded, next) = doc_varint(&encoded, 0).expect("giải mã varint thất bại");
            assert_eq!(decoded, v);
            assert_eq!(next, encoded.len());
        }

        let mut sub_2 = BanTinProto::new();
        them_chuoi(&mut sub_2, 1, "Xin chào Việt Nam");
        them_varint(&mut sub_2, 3, 2_u64);

        let mut msg = BanTinProto::new();
        them_varint(&mut msg, 1, 42_u64);
        them_msg(&mut msg, 2, sub_2);
        msg.entry(4).or_default().push(GiaTriProto::Fixed64(0x1122_3344_5566_7788_u64));
        msg.entry(5).or_default().push(GiaTriProto::Fixed32(0xAABB_CCDD_u32));

        let wire = ma_hoa_proto(&msg);
        let decoded = giai_ma_proto(&wire).expect("giải mã protobuf thất bại");

        assert_eq!(
            lay_duong_dan_proto(&decoded, &[1]),
            Some(GiaTriProto::Varint(42_u64))
        );
        assert_eq!(
            lay_chuoi_proto(&decoded, &[2, 1]),
            Some("Xin chào Việt Nam".to_string())
        );
        assert_eq!(
            lay_duong_dan_proto(&decoded, &[2, 3]),
            Some(GiaTriProto::Varint(2_u64))
        );
        assert_eq!(
            lay_duong_dan_proto(&decoded, &[4]),
            Some(GiaTriProto::Fixed64(0x1122_3344_5566_7788_u64))
        );
        assert_eq!(
            lay_duong_dan_proto(&decoded, &[5]),
            Some(GiaTriProto::Fixed32(0xAABB_CCDD_u32))
        );
    }

    #[test]
    fn test_bo_tach_khung_cat_manh_utf8_va_gioi_han_bo_dem() {
        let json_str = r##"[[1,["Xin chào thế giới tiếng Việt có dấu: ăâđêôơư"]]]"##;
        let khung_bytes = format!("{}\n{json_str}", json_str.len()).into_bytes();
        let mut goi = Vec::from(b")]}'\n".as_slice());
        goi.extend_from_slice(&khung_bytes);

        // Cắt đúng giữa các ký tự UTF-8 đa byte.
        let diem_cat = goi
            .iter()
            .position(|&b| b >= 0x80)
            .expect("phải có byte UTF-8 đa byte")
            + 1;

        let mut bo_tach = BoTachKhungWebChannel::new();
        let dot_1 = bo_tach.nap(&goi[..diem_cat]).expect("nạp mảnh 1 thất bại");
        assert!(dot_1.is_empty());

        let dot_2 = bo_tach.nap(&goi[diem_cat..]).expect("nạp mảnh 2 thất bại");
        assert_eq!(dot_2.len(), 1);
        assert_eq!(
            dot_2[0][0][1][0].as_str(),
            Some("Xin chào thế giới tiếng Việt có dấu: ăâđêôơư")
        );

        // Kiểm trần bộ đệm 16 MiB.
        let mut bo_tach_tran = BoTachKhungWebChannel::new();
        let qua_lon = vec![b'a'; TOI_DA_BO_DEM_WEBCHANNEL + 1];
        assert!(bo_tach_tran.nap(&qua_lon).is_err());
    }

    #[test]
    fn test_trich_thong_tin_phien_va_kiem_url_process_session() {
        let html_du = r##"<script>
            WIZ_global_data = {
                "SNlM0e": "snl_secret_123",
                "cfb2h": "boq_bard-web_20261218.01",
                "FdrFJe": "99887766",
                "TuX5cc": "vi",
                "PI9WOb": "srv_tok_xyz",
                "d2zJAe": "api-key-gia-kiem-thu-001",
                "W3Yyqf": "1234567890123456789012",
                "GK6dn": "https:\/\/gemini.google.com\/u\/0",
                "models": ["gemini-3-flash", "gemini-2.5-pro", "gemini-3-flash"]
            };
        </script>"##;

        let tt = trich_thong_tin_phien(html_du).expect("phải trích được thông tin phiên");
        assert_eq!(tt.snlm0e, "snl_secret_123");
        assert_eq!(tt.build_label, "boq_bard-web_20261218.01");
        assert_eq!(tt.session_id, "99887766");
        assert_eq!(tt.ngon_ngu, "vi");
        assert_eq!(tt.server_token, "srv_tok_xyz");
        assert_eq!(tt.api_key, "api-key-gia-kiem-thu-001");
        assert_eq!(tt.w3yyqf, "1234567890123456789012");
        assert_eq!(
            tt.process_session_base_url.as_deref(),
            Some("https://gemini.google.com/u/0")
        );
        assert_eq!(
            tt.model_slugs,
            vec!["gemini-2.5-pro".to_string(), "gemini-3-flash".to_string()]
        );

        let dbg = format!("{tt:?}");
        assert!(!dbg.contains("snl_secret_123"));
        assert!(!dbg.contains("srv_tok_xyz"));
        assert!(!dbg.contains("api-key-gia-kiem-thu-001"));
        assert!(!dbg.contains("1234567890123456789012"));
        assert!(dbg.contains("***"));

        let html_thieu = r##"{"cfb2h": "boq_test"}"##;
        assert!(trich_thong_tin_phien(html_thieu).is_none());

        assert_eq!(
            kiem_url_process_session(
                "https://gemini.google.com",
                Some("https://clients6.google.com/assistant")
            )
            .expect("miền Google hợp lệ"),
            "https://clients6.google.com/assistant/v1/processSession"
        );
        assert!(
            kiem_url_process_session("https://gemini.google.com", Some("https://evil.example/api"))
                .is_err()
        );
        assert!(
            kiem_url_process_session(
                "https://gemini.google.com",
                Some("https://user:pass@gemini.google.com")
            )
            .is_err()
        );
        assert_eq!(
            kiem_url_process_session("http://127.0.0.1:9001", Some("http://127.0.0.1:9001/mock"))
                .expect("origin kiểm thử hợp lệ"),
            "http://127.0.0.1:9001/mock/v1/processSession"
        );
        assert!(
            kiem_url_process_session("http://127.0.0.1:9001", Some("http://127.0.0.1:9002/mock"))
                .is_err()
        );
    }

    #[test]
    fn test_giai_ma_khung_webchannel_va_kiem_loi() {
        let mut ung_vien = BanTinProto::new();
        them_chuoi(&mut ung_vien, 1, "rc_1");
        let mut msg_uv_text = BanTinProto::new();
        them_chuoi(&mut msg_uv_text, 1, "Xin chào từ processSession");
        them_msg(&mut ung_vien, 2, msg_uv_text);
        let mut msg_uv_done = BanTinProto::new();
        them_varint(&mut msg_uv_done, 1, 2_u64);
        them_msg(&mut ung_vien, 9, msg_uv_done);

        let mut msg_ids = BanTinProto::new();
        them_chuoi(&mut msg_ids, 1, "c_1");
        them_chuoi(&mut msg_ids, 2, "r_1");

        let mut hop = BanTinProto::new();
        them_msg(&mut hop, 2, msg_ids);
        them_msg(&mut hop, 5, ung_vien);
        them_chuoi(&mut hop, 26, "conv_tok_abc");
        them_chuoi(&mut hop, 40, "fbb127bbb056c959");
        them_chuoi(&mut hop, 43, "gemini-3-flash");

        let mut m4_b = BanTinProto::new();
        them_msg(&mut m4_b, 4, hop);
        let mut m4_a = BanTinProto::new();
        them_msg(&mut m4_a, 4, m4_b);
        let mut m1 = BanTinProto::new();
        them_msg(&mut m1, 1, m4_a);
        let mut m7 = BanTinProto::new();
        them_msg(&mut m7, 7, m1);
        let mut outer = BanTinProto::new();
        them_msg(&mut outer, 2, m7);

        let b64 = STANDARD.encode(ma_hoa_proto(&outer));
        let khung = serde_json::json!([[7, [b64]]]);

        let sk = giai_ma_khung_webchannel(&khung).expect("phải giải mã được sự kiện");
        assert_eq!(sk.seq, 7);
        assert_eq!(sk.cid, "c_1");
        assert_eq!(sk.rid, "r_1");
        assert_eq!(sk.rcid, "rc_1");
        assert_eq!(sk.text, "Xin chào từ processSession");
        assert_eq!(sk.model_id, "fbb127bbb056c959");
        assert_eq!(sk.model_name, "gemini-3-flash");
        assert!(sk.done);
        assert_eq!(sk.conversation_token, "conv_tok_abc");

        let khung_401 = serde_json::json!({"error": {"code": 401}});
        let Err(err_401) = kiem_loi_khung_webchannel(&khung_401) else {
            panic!("401 phải trả lỗi");
        };
        assert!(matches!(err_401.loai, LoaiLoiGemini::XacThuc));

        let khung_429 = serde_json::json!({"error": {"code": 429}});
        let Err(err_429) = kiem_loi_khung_webchannel(&khung_429) else {
            panic!("429 phải trả lỗi");
        };
        assert!(matches!(err_429.loai, LoaiLoiGemini::HanMuc));

        let khung_1058 = serde_json::json!({
            "error": {
                "code": 400,
                "details": [{"code": 1058}]
            }
        });
        let Err(err_1058) = kiem_loi_khung_webchannel(&khung_1058) else {
            panic!("1058 phải trả lỗi");
        };
        assert!(matches!(err_1058.loai, LoaiLoiGemini::HanMuc));
    }

    #[test]
    fn test_header_model_jspb_va_bin_voi_tuy_chon() {
        assert!(KHA_NANG_CLIENT_MAC_DINH.contains(&43_u64));

        let model = ModelKhaDung { model_id: "ma-la".into(), model_number: 3, ..Default::default() };
        let mut ctx = NguCanhHeaderModel::tu_model(
            &model,
            "vi",
            "boq_test",
            "sess-1",
            "req-1",
            "UTC",
        );
        ctx.temporary = true;
        ctx.capacity = 2_u64;
        ctx.capacity_field = 13_u32;
        ctx.thinking = true;
        ctx.thinking_level = MucSuyLuan::TrungBinh.gia_tri_proto();

        let jspb_str = tao_header_model_jspb(&ctx, true);
        let jspb: Value = serde_json::from_str(&jspb_str).expect("JSPB phải là JSON hợp lệ");
        assert_eq!(jspb[0_usize], Value::from(1_u64));
        assert_eq!(jspb[6_usize], Value::from("vi"));
        assert_eq!(jspb[7_usize], Value::from(1_u64));
        assert_eq!(jspb[14_usize], Value::from(3_u64));
        assert_eq!(jspb[15_usize], Value::from(4_u64));
        assert_eq!(jspb[16_usize], Value::from("sess-1"));
        assert_eq!(jspb[17_usize][0_usize], Value::from("boq_test"));
        assert_eq!(jspb[27_usize], Value::from("UTC"));
        assert_eq!(jspb[28_usize][0_usize], Value::from(1_u64));
        assert_eq!(jspb[28_usize][4_usize], Value::from(1_u64));
        let caps = jspb[8_usize].as_array().expect("JSPB[8] phải là mảng");
        assert!(caps.iter().any(|v| v.as_u64() == Some(43_u64)));

        let bin_b64 = tao_header_model_bin(&ctx);
        let bin_bytes = STANDARD.decode(&bin_b64).expect("bin phải là base64 hợp lệ");
        let decoded = giai_ma_proto(&bin_bytes).expect("bin phải là protobuf hợp lệ");
        assert_eq!(
            lay_duong_dan_proto(&decoded, &[8_u32]),
            Some(GiaTriProto::Varint(1_u64))
        );
        assert!(!decoded.contains_key(&12_u32));
        assert_eq!(
            lay_duong_dan_proto(&decoded, &[13_u32]),
            Some(GiaTriProto::Varint(2_u64))
        );
        assert_eq!(
            lay_duong_dan_proto(&decoded, &[15_u32]),
            Some(GiaTriProto::Varint(3_u64))
        );
        assert_eq!(
            lay_duong_dan_proto(&decoded, &[16_u32]),
            Some(GiaTriProto::Varint(4_u64))
        );

        let bo = tao_bo_header_model(&ctx, true);
        assert_eq!(bo.len(), 7_usize);
        assert!(bo.contains_key("x-goog-ext-525001261-jspb"));
        assert!(bo.contains_key("x-goog-ext-525001261-bin"));
        assert_eq!(bo.get("x-goog-ext-73010989-jspb").map(String::as_str), Some("[0]"));
        assert!(bo.contains_key("x-goog-ext-73010989-bin"));
        assert!(bo.contains_key("x-goog-ext-73010990-bin"));
        assert!(bo.contains_key("x-goog-ext-525005358-jspb"));
        assert!(bo.contains_key("x-goog-ext-525005358-bin"));

        assert_eq!(decoded.get(&5_u32).and_then(|v| v.first()), Some(&GiaTriProto::Bytes(b"ma-la".to_vec())));
        let bin_only = tao_header_model_moi(
            &model,
            "vi",
            "boq_test",
            "sess-1",
            "req-1",
            "UTC",
        );
        assert_eq!(bin_only.len(), 4_usize);
        assert!(bin_only.keys().all(|k| k.ends_with("-bin")));
    }

    /// Dãy toàn văn đo trên Gemini thật 24/12/2026: đường dẫn viết dở bị bọc tạm thành liên kết khác rồi mới sửa lại.
    #[test]
    fn ghep_chu_khong_lap_khi_gemini_sua_duong_dan() {
        let ds = ["Giá 134,5 theo [Bá", "Giá 134,5 theo [Báo Mới]([https://baomoi.com/gia-](https://baomoi.com/gia-)", "Giá 134,5 theo [Báo Mới](https://baomoi.com/gia-sjc.epi)",
            "Giá 134,5 theo [Báo Mới](https://baomoi.com/gia-sjc.epi). Xem https://a.vn/x_(y)", "Giá 134,5 theo [Báo Mới](https://baomoi.com/gia-sjc.epi). Xem https://a.vn/x_(y)z và a[1], [ghi chú]"];
        let mut g = GhepChu::default();
        let mut ra: Vec<String> = ds.iter().map(|d| g.nap(d, false)).collect();
        assert_eq!(ra[..4], ["Giá 134,5 theo ", "", "", "[Báo Mới](https://baomoi.com/gia-sjc.epi). Xem "]);
        ra.push(g.het());
        assert_eq!(ra.concat(), ds[4]);
        assert_eq!(g.het(), "");
        // Sửa đoạn đã phát thì không rút lại được: không nối phần sau («Giá 10» thành «Giá 102 đồng»), mà báo lỗi luồng.
        let mut g = GhepChu::default();
        assert_eq!((g.nap("Giá 10", false), g.nap("Giá 12 đồng", false)), ("Giá 10".into(), String::new()));
        assert!(g.kiem_phan_da_phat().is_err());
        // Đường không stream: chỉ bản cuối, kể cả khi nó ngắn hơn bản trước.
        for (ds, cuoi) in [(["Xin chào Lan", "Xin chào Mai!"], "Xin chào Mai!"), (["Xin chào Lan nhé", "Xin chào"], "Xin chào")] {
            let mut g = GhepChu::moi(true);
            assert_eq!((g.nap(ds[0], false), g.nap(ds[1], true), g.het(), g.het()), (String::new(), String::new(), cuoi.into(), String::new()));
        }
        for (vao, ra) in [("a [b]", "a "), ("a [b] c", "a [b] c"), ("hhttp", "h"), ("mảng[i] = 1", "mảng[i] = 1"), ("[x](y z", "[x](y z"), ("- [ ] việc", "- [ ] việc")] {
            assert_eq!(bo_lien_ket_dang_viet(vao), ra, "{vao}");
        }
    }

    #[test]
    fn khoi_nhac_tach_video_cap_nhat_va_rut_url() {
        fn khung(seq: i64, nhac: Option<&[&str]>, video: &[&str]) -> serde_json::Value {
            let mut rich = BanTinProto::new();
            if !video.is_empty() {
                let mut khoi = BanTinProto::new();
                for u in video {
                    them_chuoi(&mut khoi, 1, u);
                }
                them_msg(&mut rich, 60, khoi);
            }
            if let Some(ds) = nhac {
                let mut khoi = BanTinProto::new();
                for u in ds {
                    them_chuoi(&mut khoi, 1, u);
                }
                them_msg(&mut rich, 87, khoi);
            }
            let mut uv = BanTinProto::new();
            them_chuoi(&mut uv, 1, "rc_1");
            let mut text = BanTinProto::new();
            them_chuoi(&mut text, 1, "Nhạc đây");
            them_msg(&mut uv, 2, text);
            them_msg(&mut uv, 13, rich);
            let mut done = BanTinProto::new();
            them_varint(&mut done, 1, 2);
            them_msg(&mut uv, 9, done);

            let mut ids = BanTinProto::new();
            them_chuoi(&mut ids, 1, "c_1");
            them_chuoi(&mut ids, 2, "r_1");
            let mut hop = BanTinProto::new();
            them_msg(&mut hop, 2, ids);
            them_msg(&mut hop, 5, uv);
            them_chuoi(&mut hop, 26, "ma-hoi-thoai");

            let mut m4_b = BanTinProto::new();
            them_msg(&mut m4_b, 4, hop);
            let mut m4_a = BanTinProto::new();
            them_msg(&mut m4_a, 4, m4_b);
            let mut m1 = BanTinProto::new();
            them_msg(&mut m1, 1, m4_a);
            let mut m7 = BanTinProto::new();
            them_msg(&mut m7, 7, m1);
            let mut outer = BanTinProto::new();
            them_msg(&mut outer, 2, m7);
            serde_json::json!([[seq, [STANDARD.encode(ma_hoa_proto(&outer))]]])
        }

        let sk = giai_ma_khung_webchannel(&khung(
            1,
            Some(&["https://vi-du.test/bai.mp3"]),
            &["https://vi-du.test/bai.mp4"],
        ))
        .expect("sự kiện nhạc");
        assert_eq!(sk.nhac, vec!["https://vi-du.test/bai.mp3".to_string()]);
        assert_eq!(sk.video, vec!["https://vi-du.test/bai.mp4".to_string()]);
        assert!(sk.nhac_co);

        let sk = giai_ma_khung_webchannel(&khung(2, Some(&["https://vi-du.test/bai-2.mp3"]), &[]))
            .expect("sự kiện sửa nhạc");
        assert_eq!(sk.nhac, vec!["https://vi-du.test/bai-2.mp3".to_string()]);
        assert!(sk.video.is_empty() && sk.nhac_co);

        let sk = giai_ma_khung_webchannel(&khung(3, Some(&[]), &[])).expect("sự kiện rút nhạc");
        assert!(sk.nhac.is_empty() && sk.nhac_co);

        let sk = giai_ma_khung_webchannel(&khung(4, None, &[])).expect("sự kiện không nhạc");
        assert!(sk.nhac.is_empty() && !sk.nhac_co);
    }

    #[test]
    fn cho_dat_anh_khong_lot_ra_chu() {
        let g = "Đây:\n\nhttp://googleusercontent.com/image_generation_content/0";
        assert_eq!(bo_cho_dat_anh(g, true), "Đây:\n\n");
        assert_eq!(bo_cho_dat_anh(&format!("{g}\nxong"), false), "Đây:\n\n\nxong");
        // Mỗi đoạn đã phát phải là phần đầu của đoạn sau.
        let mut truoc = String::new();
        for i in (0..=g.len()).filter(|i| g.is_char_boundary(*i)) {
            let nay = bo_cho_dat_anh(&g[..i], false);
            assert!(nay.starts_with(&truoc) || truoc.trim_end_matches(['h', 't']) == nay, "{truoc:?} {nay:?}");
            truoc = nay;
        }
        assert_eq!(bo_cho_dat_anh("[cite_start]Mã 4711[cite: 1, 2].", true), "Mã 4711.");
        assert_eq!(["Mã[", "Mã[cite: 1", "Mã[cite: 1]"].map(|c| bo_cho_dat_anh(c, false)), ["Mã", "Mã", "Mã"]);
        for giu in ["a[0] và [ghi chú](x)", "[cite", "danh sách [1, 2]"] {
            assert_eq!(bo_cho_dat_anh(giu, true), giu);
        }
        let that = "Xem https://vi-du.test/a và http://b.test";
        assert_eq!(bo_cho_dat_anh(that, true), that);
        assert_eq!(bo_cho_dat_anh(that, false), that);
    }

    #[test]
    fn test_context_payload_day_du_temporary_va_thinking() {
        let tuy_chon = TuyChonLuotMoi {
            temporary: true,
            thinking_level: Some(MucSuyLuan::Cao),
            personal_context_disabled: Some(true),
            ..Default::default()
        };
        let wire = tao_context_payload_day_du(
            false,
            "",
            &ModelKhaDung { model_id: "ma-la".into(), mode_category: 9, ..Default::default() },
            "vi",
            "req-1",
            "bg_resp",
            "bg_salt",
            &tuy_chon,
        );
        let decoded = giai_ma_proto(&wire).expect("context payload phải là protobuf hợp lệ");
        let Some(GiaTriProto::Message(hoi_thoai)) =
            lay_duong_dan_proto(&decoded, &[1_u32, 8_u32, 5_u32, 1_u32])
        else {
            panic!("không tìm thấy bản tin hoi_thoai trong context payload");
        };
        assert_eq!(
            lay_duong_dan_proto(&hoi_thoai, &[46_u32]),
            Some(GiaTriProto::Varint(1_u64))
        );
        assert_eq!(
            lay_duong_dan_proto(&hoi_thoai, &[68_u32]),
            Some(GiaTriProto::Varint(0_u64))
        );
        assert_eq!(lay_duong_dan_proto(&hoi_thoai, &[80_u32]), Some(GiaTriProto::Varint(9_u64)));
        assert_eq!(
            lay_duong_dan_proto(&hoi_thoai, &[81_u32]),
            Some(GiaTriProto::Varint(2_u64))
        );
    }

    #[test]
    fn test_context_payload_theo_cong_cu() {
        // Trường lá ở dạng thô: `lay_duong_dan_proto` luôn cố giải bytes thành message, kể cả ở phần tử cuối.
        fn tho(m: &BanTinProto, cha: &[u32], k: u32) -> Option<GiaTriProto> {
            match lay_duong_dan_proto(m, cha)? {
                GiaTriProto::Message(x) => x.get(&k)?.first().cloned(),
                _ => None,
            }
        }
        let wire = |cong_cu| {
            let tc = TuyChonLuotMoi { cong_cu, ..Default::default() };
            let m = giai_ma_proto(&tao_context_payload_day_du(false, "", &ModelKhaDung::default(), "vi", "r", "b", "s", &tc)).expect("proto");
            let ht = [1, 8, 5, 1];
            [tho(&m, &[1, 1, 5], 3), tho(&m, &ht, 50), tho(&m, &ht, 55), tho(&m, &ht, 56), tho(&m, &[1, 8, 5, 1, 56], 1), tho(&m, &[1, 8, 5, 1, 1, 10, 7, 1], 4), tho(&m, &[1, 8, 5, 1, 1, 10, 7], 11)]
        };
        let b = |x: &[u8]| Some(GiaTriProto::Bytes(x.to_vec()));
        let v = |x: u64| Some(GiaTriProto::Varint(x));
        // Chat thường: không cờ công cụ, chế độ 0, không trường 55/56/10.
        assert_eq!(wire(CongCu::Khong), [None, v(0), None, None, None, None, None]);
        // Vẽ ảnh giữ nguyên như trước khi có video.
        assert_eq!(wire(CongCu::Ve), [b(&[3]), v(14), b(&[]), b(&[]), None, None, v(3)]);
        let ngang = wire(CongCu::Video { doc: false });
        assert_eq!([&ngang[0], &ngang[1], &ngang[2], &ngang[4], &ngang[5], &ngang[6]], [&b(&[4]), &v(11), &b(&[]), &b(&[16]), &v(1), &v(3)]);
        let doc = wire(CongCu::Video { doc: true });
        assert_eq!([&doc[4], &doc[5]], [&b(&[17]), &v(2)]);
        // Nhạc: cờ 5, chế độ 21, không tùy chọn thời lượng hay thể loại.
        let nhac = wire(CongCu::Nhac);
        assert_eq!([&nhac[0], &nhac[1], &nhac[5], &nhac[6]], [&b(&[5]), &v(21), &None, &v(3)]);
    }

    #[test]
    fn test_gom_url_trong_khoi_video() {
        let mut trong = BanTinProto::new();
        them_chuoi(&mut trong, 8, "https://a.test/xem-truoc");
        them_chuoi(&mut trong, 8, "https://a.test/v.mp4");
        them_chuoi(&mut trong, 2, "khong-phai-url");
        let mut ngoai = BanTinProto::new();
        them_bytes(&mut ngoai, 1, ma_hoa_proto(&trong));
        them_varint(&mut ngoai, 3, 7);
        let mut ra = Vec::new();
        gom_url(&GiaTriProto::Message(ngoai), 0, &mut ra);
        assert_eq!(ra, ["https://a.test/xem-truoc", "https://a.test/v.mp4"]);
    }

    #[test]
    fn test_ma_han_muc_mo_rong() {
        for ma in [1030_i64, 1056_i64, 1214_i64] {
            let khung = serde_json::json!({
                "error": {
                    "code": 400,
                    "details": [{"code": ma}]
                }
            });
            let Err(err) = kiem_loi_khung_webchannel(&khung) else {
                panic!("mã {ma} phải trả lỗi hạn mức");
            };
            assert!(matches!(err.loai, LoaiLoiGemini::HanMuc));
        }
        assert!(la_ma_han_muc(1037_i64));
        assert!(!la_ma_han_muc(1060_i64));
        assert!(!la_ma_han_muc(999_i64));
    }

    #[test]
    fn test_muc_suy_luan_tu_chuoi() {
        assert_eq!(MucSuyLuan::tu_chuoi("low"), Some(MucSuyLuan::Thap));
        assert_eq!(MucSuyLuan::tu_chuoi("HIGH"), Some(MucSuyLuan::Cao));
        assert_eq!(
            MucSuyLuan::tu_chuoi("thinking_level_medium"),
            Some(MucSuyLuan::TrungBinh)
        );
        assert_eq!(MucSuyLuan::tu_chuoi("auto"), None);
        assert_eq!(MucSuyLuan::tu_chuoi(""), None);
        assert_eq!(MucSuyLuan::Thap.gia_tri_proto(), 1_u64);
        assert_eq!(MucSuyLuan::TrungBinh.gia_tri_proto(), 4_u64);
        assert_eq!(MucSuyLuan::Cao.gia_tri_proto(), 2_u64);
    }
}
