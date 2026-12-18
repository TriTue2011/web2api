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
use reqwest::header::{AUTHORIZATION, ACCEPT, COOKIE, HeaderMap, LOCATION, REFERER, SET_COOKIE};
use serde_json::Value;
use sha1::{Digest, Sha1};

use super::client::{LoaiLoiGemini, LoiGeminiWeb};
use super::converter::{tao_rid_khoi_dau, tao_uuid_v4_hoa, tao_zx};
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
pub const KHA_NANG_CLIENT_MAC_DINH: &[u64] = &[4, 33, 22, 5, 6, 8, 16, 19, 20, 38, 41, 52];

/// Trần bộ đệm tối đa cho bộ tách khung WebChannel (16 MiB).
pub const TOI_DA_BO_DEM_WEBCHANNEL: usize = 16 * 1024 * 1024;

/// Giới hạn độ sâu lồng tối đa khi giải mã/duyệt cấu trúc để chống đệ quy vô hạn.
const GIOI_HAN_DO_SAU: usize = 64;

/// Danh sách mã lỗi số biểu thị hết hạn mức trên khung WebChannel.
const MA_HAN_MUC_SO: &[i64] = &[1037, 1058, 1061, 1062];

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
        if gia_tri.is_empty() {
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
    pub model_slugs: Vec<String>,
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

    Some(ThongTinPhienMoi {
        snlm0e,
        build_label,
        session_id,
        ngon_ngu,
        server_token,
        api_key,
        w3yyqf,
        process_session_base_url,
        model_slugs,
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

/// Trả `(model_id, model_number, mode_category)` cho mã model ổn định.
pub fn thong_so_model_moi(ten_model: &str) -> (&'static str, u64, u64) {
    match ten_model {
        "gemini-3-flash" => ("fbb127bbb056c959", 1_u64, 1_u64),
        "gemini-3-pro" => ("9d8ca3786ebdfbea", 3_u64, 3_u64),
        _ => ("fbb127bbb056c959", 6_u64, 6_u64),
    }
}

/// Dựng 4 header `*-bin` chuẩn Protobuf dùng trong `$httpHeaders`.
pub fn tao_header_model_moi(
    ten_model: &str,
    ngon_ngu: &str,
    build_label: &str,
    session_uuid: &str,
    request_uuid: &str,
    mui_gio: &str,
) -> BTreeMap<String, String> {
    let (model_id, model_number, _) = thong_so_model_moi(ten_model);
    let mut kha_nang_bytes = Vec::new();
    for &k in KHA_NANG_CLIENT_MAC_DINH {
        kha_nang_bytes.extend_from_slice(&ma_hoa_varint(k));
    }

    let mut sub_18_5 = BanTinProto::new();
    them_varint(&mut sub_18_5, 1, 3_u64);
    let mut sub_18 = BanTinProto::new();
    them_chuoi(&mut sub_18, 1, build_label);
    them_msg(&mut sub_18, 5, sub_18_5);

    let mut sub_20 = BanTinProto::new();
    them_msg(&mut sub_20, 1, goi_duration_100ms());
    them_msg(&mut sub_20, 2, goi_timestamp(now_millis()));
    them_chuoi(&mut sub_20, 3, mui_gio);

    let mut sub_29 = BanTinProto::new();
    them_varint(&mut sub_29, 1, 1_u64);
    them_varint(&mut sub_29, 5, 1_u64);

    let mut msg_chinh = BanTinProto::new();
    them_varint(&mut msg_chinh, 1, 1_u64);
    them_chuoi(&mut msg_chinh, 5, model_id);
    them_chuoi(&mut msg_chinh, 7, ngon_ngu);
    them_varint(&mut msg_chinh, 8, 0_u64);
    them_bytes(&mut msg_chinh, 9, kha_nang_bytes);
    them_varint(&mut msg_chinh, 12, 1_u64);
    them_varint(&mut msg_chinh, 15, model_number);
    them_chuoi(&mut msg_chinh, 17, session_uuid);
    them_msg(&mut msg_chinh, 18, sub_18);
    them_msg(&mut msg_chinh, 20, sub_20);
    them_chuoi(&mut msg_chinh, 28, mui_gio);
    them_msg(&mut msg_chinh, 29, sub_29);

    let mut msg_73010989 = BanTinProto::new();
    them_varint(&mut msg_73010989, 1, 0_u64);

    let mut msg_73010990 = BanTinProto::new();
    them_varint(&mut msg_73010990, 1, 0_u64);
    them_varint(&mut msg_73010990, 2, 0_u64);
    them_varint(&mut msg_73010990, 3, 0_u64);

    let req_id = if request_uuid.is_empty() {
        session_uuid
    } else {
        request_uuid
    };
    let mut msg_525005358 = BanTinProto::new();
    them_chuoi(&mut msg_525005358, 1, req_id);
    them_varint(&mut msg_525005358, 2, 1_u64);

    let mut ket_qua = BTreeMap::new();
    ket_qua.insert(
        "x-goog-ext-525001261-bin".to_string(),
        STANDARD.encode(ma_hoa_proto(&msg_chinh)),
    );
    ket_qua.insert(
        "x-goog-ext-73010989-bin".to_string(),
        STANDARD.encode(ma_hoa_proto(&msg_73010989)),
    );
    ket_qua.insert(
        "x-goog-ext-73010990-bin".to_string(),
        STANDARD.encode(ma_hoa_proto(&msg_73010990)),
    );
    ket_qua.insert(
        "x-goog-ext-525005358-bin".to_string(),
        STANDARD.encode(ma_hoa_proto(&msg_525005358)),
    );
    ket_qua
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
}

/// Kiểm tra khung có yêu cầu đóng kênh `[2, ["close"]]` hay không.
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
        && arr[0].as_i64() == Some(2_i64)
        && let Some(inner) = arr[1].as_array()
        && inner.iter().any(|v| v.as_str() == Some("close"))
    {
        return true;
    }
    arr.iter().any(|muc| la_khung_dong_noi_bo(muc, do_sau + 1))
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
        Some(n) if MA_HAN_MUC_SO.contains(&n) => {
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
        if matches!(
            lay_duong_dan_proto(uv, &[9, 1]),
            Some(GiaTriProto::Varint(2))
        ) {
            su_kien.done = true;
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
    {
        return None;
    }
    Some(su_kien)
}

// ---------------------------------------------------------------------------
// 6. Context/Prompt/End payload & Dịch vụ phụ BotGuard HTTP.
// ---------------------------------------------------------------------------

/// Mã hoá khung ngữ cảnh (`ofs=0`) cho một lượt trò chuyện mới.
pub fn tao_context_payload(
    prompt_in_meta: bool,
    prompt: &str,
    ten_model: &str,
    ngon_ngu: &str,
    request_uuid: &str,
    botguard_response: &str,
    botguard_salt: &str,
) -> Vec<u8> {
    let (model_id, _, mode_category) = thong_so_model_moi(ten_model);

    let mut co_hoi_thoai = BanTinProto::new();
    them_varint(&mut co_hoi_thoai, 1, 1_u64);
    them_varint(&mut co_hoi_thoai, 5, 1_u64);

    let mut app_info = BanTinProto::new();
    them_varint(&mut app_info, 1, 1_u64);
    them_chuoi(&mut app_info, 2, model_id);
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
    them_varint(&mut meta, 7, 0_u64);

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
    them_varint(&mut hoi_thoai, 50, 0_u64);
    them_varint(&mut hoi_thoai, 54, 0_u64);
    them_chuoi(&mut hoi_thoai, 60, request_uuid);
    them_bytes(&mut hoi_thoai, 62, Vec::new());
    them_varint(&mut hoi_thoai, 68, 0_u64);
    them_varint(&mut hoi_thoai, 69, 1_u64);
    them_varint(&mut hoi_thoai, 80, mode_category);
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
pub fn tao_prompt_payload(prompt: &str) -> Vec<u8> {
    let mut msg_9 = BanTinProto::new();
    them_chuoi(&mut msg_9, 1, prompt);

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
            "Đường truyền mới (processSession) yêu cầu dịch vụ phụ BotGuard — đặt W2A_GEMINI_BOTGUARD_URL hoặc dùng W2A_GEMINI_DUONG_TRUYEN=cu.",
        ));
    };

    if !account_id_hop_le(account_id) {
        return Err(LoiGeminiWeb::botguard_loi(
            "Mã tài khoản BotGuard không hợp lệ",
        ));
    }

    let base = raw_url.trim_end_matches('/');
    let target_url = format!("{base}/phien/{account_id}/snapshot");
    let (parsed_url, host, port, resolved_ip) =
        kiem_va_phan_giai_url(&target_url, cho_phep_loopback)
            .await
            .map_err(|e| {
                LoiGeminiWeb::botguard_loi(format!("Địa chỉ dịch vụ phụ BotGuard bị từ chối: {e}"))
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
                LoiGeminiWeb::botguard_loi("Không khởi tạo được kết nối tới dịch vụ phụ BotGuard")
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
            LoiGeminiWeb::botguard_loi("Dịch vụ phụ BotGuard hết thời gian phản hồi")
        } else {
            LoiGeminiWeb::botguard_loi("Không kết nối được dịch vụ phụ BotGuard")
        }
    })?;

    if !resp.status().is_success() {
        return Err(LoiGeminiWeb::botguard_loi(format!(
            "Dịch vụ phụ BotGuard trả về mã HTTP {}",
            resp.status().as_u16()
        )));
    }

    let text = doc_text_gioi_han(resp, TOI_DA_PHAN_HOI_BOTGUARD, "botguard_snapshot")
        .await
        .map_err(|_| LoiGeminiWeb::botguard_loi("Không đọc được phản hồi dịch vụ phụ BotGuard"))?;
    let val: Value = serde_json::from_str(&text).map_err(|_| {
        LoiGeminiWeb::botguard_loi("Phản hồi dịch vụ phụ BotGuard không phải JSON hợp lệ")
    })?;

    let response = val
        .get("response")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| {
            LoiGeminiWeb::botguard_loi("Phản hồi dịch vụ phụ BotGuard thiếu trường response")
        })?
        .to_string();
    let salt = val
        .get("salt")
        .and_then(Value::as_str)
        .ok_or_else(|| {
            LoiGeminiWeb::botguard_loi("Phản hồi dịch vụ phụ BotGuard thiếu trường salt")
        })?
        .to_string();

    Ok(KetQuaBotGuard { response, salt })
}

// ---------------------------------------------------------------------------
// 7. Vòng đời bootstrap_app & chay_luot_process_session.
// ---------------------------------------------------------------------------

fn kiem_ma_http(status: reqwest::StatusCode, buoc: &str) -> Result<(), LoiGeminiWeb> {
    let ma = status.as_u16();
    if ma == 401 || ma == 403 {
        return Err(LoiGeminiWeb::xac_thuc(format!(
            "Xác thực bị từ chối ở bước {buoc} (HTTP {ma})"
        )));
    }
    if ma == 429 {
        return Err(LoiGeminiWeb::han_muc(format!(
            "Giới hạn lượt gọi ở bước {buoc} (HTTP 429)"
        )));
    }
    if !status.is_success() {
        return Err(LoiGeminiWeb::may_chu(format!(
            "Máy chủ trả về lỗi ở bước {buoc} (HTTP {ma})"
        )));
    }
    Ok(())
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
    let cookie_header = tao_header_cookie(cookies);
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

    cap_nhat_cookies_tu_set_cookie(resp.headers(), cookies);

    if resp.url().host_str().is_some_and(|h| h.eq_ignore_ascii_case("accounts.google.com")) {
        return Err(LoiGeminiWeb::xac_thuc(
            "Phiên cookie hết hạn: bị chuyển hướng tới accounts.google.com",
        ));
    }
    if resp.status().is_redirection() {
        let sang_dang_nhap = resp
            .headers()
            .get(LOCATION)
            .and_then(|v| v.to_str().ok())
            .is_some_and(|loc| loc.to_ascii_lowercase().contains("accounts.google.com"));
        if sang_dang_nhap {
            return Err(LoiGeminiWeb::xac_thuc(
                "Phiên cookie hết hạn: chuyển hướng tới accounts.google.com",
            ));
        }
        return Err(LoiGeminiWeb::may_chu(format!(
            "Trang /app chuyển hướng bất thường (HTTP {})",
            resp.status().as_u16()
        )));
    }

    kiem_ma_http(resp.status(), "bootstrap_app")?;

    let html = tokio::time::timeout(
        timeout_dur,
        doc_text_gioi_han(resp, TOI_DA_BO_DEM_WEBCHANNEL, "bootstrap_app"),
    )
    .await
    .map_err(|_| LoiGeminiWeb::het_gio("Hết thời gian chờ khi đọc nội dung /app"))??;

    trich_thong_tin_phien(&html).ok_or_else(|| {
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
    kiem_ma_http(resp.status(), &buoc)
}

/// Chạy trọn 1 lượt sinh nội dung qua WebChannel `processSession` và phát từng delta vào `tx`.
#[allow(clippy::too_many_arguments)]
pub async fn chay_luot_process_session(
    http_client: &reqwest::Client,
    url_goc_trang: &str,
    thong_tin: &ThongTinPhienMoi,
    cookies_map: &BTreeMap<String, String>,
    prompt: &str,
    ten_model: &str,
    tx: tokio::sync::mpsc::Sender<String>,
    botguard_url: Option<&str>,
    botguard_key: Option<&str>,
    account_id: &str,
    cho_phep_loopback: bool,
    max_resp_bytes: usize,
    timeout_dur: Duration,
) -> Result<(), LoiGeminiWeb> {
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

    let model_headers = tao_header_model_moi(
        ten_model,
        &thong_tin.ngon_ngu,
        &thong_tin.build_label,
        &session_uuid,
        &request_uuid,
        "UTC",
    );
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
    let cookie_header = tao_header_cookie(cookies_map);
    if chuoi_an_toan_header(&cookie_header) {
        base_headers.push((COOKIE, cookie_header));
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
        &base_headers,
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

    kiem_ma_http(r_bind.status(), "processSession_bind")?;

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

    // 2. Gọi BotGuard snapshot trước khi gửi khung ngữ cảnh ofs=0.
    let bg = goi_botguard_snapshot(
        http_client,
        botguard_url,
        botguard_key,
        account_id,
        prompt,
        cho_phep_loopback,
        timeout_dur,
    )
    .await?;

    let context_bytes = tao_context_payload(
        false,
        "",
        ten_model,
        &thong_tin.ngon_ngu,
        &request_uuid,
        &bg.response,
        &bg.salt,
    );
    let prompt_bytes = tao_prompt_payload(prompt);

    let ket_qua: Result<(), LoiGeminiWeb> = async {
        // 3. Gửi khung ngữ cảnh ofs=0
        gui_khung_webchannel(
            http_client,
            &process_url,
            &base_headers,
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
            &base_headers,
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

        kiem_ma_http(r_stream.status(), "processSession_stream")?;

        gui_khung_webchannel(
            http_client,
            &process_url,
            &base_headers,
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
        let mut truoc = String::new();
        let mut last_seq = -1_i64;
        let mut dem_su_kien = 0_usize;
        let mut done_seen = false;
        let mut tong_bytes = 0_usize;
        let han_luong = tokio::time::Instant::now() + timeout_dur;

        loop {
            let chunk_opt = tokio::time::timeout_at(han_luong, r_stream.chunk())
                .await
                .map_err(|_| LoiGeminiWeb::het_gio("Hết thời gian chờ luồng phản hồi processSession"))?
                .map_err(|_| LoiGeminiWeb::may_chu("Lỗi đọc luồng phản hồi processSession"))?;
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

            for khung in &cac_khung {
                kiem_loi_khung_webchannel(khung)?;
                if la_khung_dong(khung) {
                    if dem_su_kien == 0 {
                        return Err(LoiGeminiWeb::may_chu(
                            "kênh processSession đóng trước khi có dữ liệu",
                        ));
                    }
                    return Ok(());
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

                if !su_kien.text.is_empty() {
                    let delta = if let Some(rest) = su_kien.text.strip_prefix(&truoc) {
                        rest.to_string()
                    } else {
                        su_kien.text.clone()
                    };
                    truoc = su_kien.text;
                    if !delta.is_empty() && tx.send(delta).await.is_err() {
                        return Ok(());
                    }
                }

                if su_kien.done {
                    done_seen = true;
                }
                if done_seen && !su_kien.conversation_token.is_empty() {
                    return Ok(());
                }
            }
        }

        if dem_su_kien == 0 {
            return Err(LoiGeminiWeb::may_chu(
                "đáp án không đúng cấu trúc processSession",
            ));
        }
        Ok(())
    }
    .await;

    // 5. Đảm bảo gửi khung kết thúc ofs=2 và TYPE=terminate khi kết thúc.
    let end_payload = tao_end_payload();
    if let Err(err_end) = gui_khung_webchannel(
        http_client,
        &process_url,
        &base_headers,
        &gsessionid,
        &sid,
        rid_ke(),
        last_aid,
        2_u64,
        &end_payload,
        timeout_dur,
    )
    .await
    {
        if matches!(err_end.loai, LoaiLoiGemini::XacThuc) {
            return Err(err_end);
        }
        tracing::debug!("gemini-web: không gửi được khung kết thúc processSession");
    }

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
        &base_headers,
    );
    if req_term.send().await.is_err() {
        tracing::debug!("gemini-web: đóng kênh processSession lỗi");
    }

    ket_qua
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
}
