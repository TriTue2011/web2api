//! Tiện ích kiểm tra định dạng khoá, gói W2A1, so sánh thời gian hằng và SHA-256 / AES-256-GCM.

use aes_gcm::aead::{Aead, KeyInit, Payload};
use aes_gcm::{Aes256Gcm, Nonce};
use base64::Engine as _;
use base64::engine::general_purpose::{STANDARD, STANDARD_NO_PAD, URL_SAFE, URL_SAFE_NO_PAD};
use rand::{RngCore, rngs::OsRng};
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;
use zeroize::Zeroizing;

pub const TIEN_TO_MA_HOA: &[u8; 4] = b"W2A1";
pub const PHIEN_BAN_MA_HOA: u8 = 0x01;
pub const DO_DAI_NONCE: usize = 12;
pub const DO_DAI_TAG: usize = 16;
pub const DO_DAI_KHOA: usize = 32;
pub const DO_DAI_DAU_TEP: usize = TIEN_TO_MA_HOA.len() + 1 + DO_DAI_NONCE;

/// So sánh hai lát byte theo thời gian hằng (không rẽ nhánh sớm theo nội dung khi cùng độ dài).
pub fn so_bang_thoi_gian_hang(a: &[u8], b: &[u8]) -> bool {
    a.ct_eq(b).into()
}

/// Kiểm tra độ dài 32 byte và tối thiểu 8 byte phân biệt cho khoá chính.
pub fn kiem_tra_khoa_hop_le(k: &[u8]) -> Result<[u8; 32], String> {
    if k.len() != DO_DAI_KHOA {
        return Err(format!("Khoá chính cần đúng {DO_DAI_KHOA} byte"));
    }
    let mut da_thay = [false; 256];
    let mut so_phan_biet: usize = 0;
    for &b in k {
        if !da_thay[b as usize] {
            da_thay[b as usize] = true;
            so_phan_biet += 1;
        }
    }
    if so_phan_biet < 8 {
        return Err("Khoá chính không an toàn: entropy quá thấp hoặc toàn byte lặp".to_string());
    }
    let mut out = [0_u8; 32];
    out.copy_from_slice(k);
    Ok(out)
}

/// Giải mã chuỗi hex 64 ký tự thành khoá 32 byte hợp lệ.
pub fn giai_ma_hex_32(s: &str) -> Result<[u8; 32], String> {
    let trimmed = s.trim();
    if trimmed.len() != 64 || !trimmed.is_ascii() {
        return Err(format!(
            "Khoá chính dạng hex cần đúng 64 ký tự hex (nhận {} ký tự)",
            trimmed.len()
        ));
    }
    let mut buf = [0_u8; 32];
    let bytes = trimmed.as_bytes();
    for i in 0..32 {
        let cap = std::str::from_utf8(&bytes[i * 2..i * 2 + 2])
            .map_err(|_| "Chuỗi hex khoá chính không hợp lệ".to_string())?;
        buf[i] = u8::from_str_radix(cap, 16)
            .map_err(|_| "Chuỗi hex khoá chính chứa ký tự không phải hex".to_string())?;
    }
    kiem_tra_khoa_hop_le(&buf)
}

/// Kiểm tra nhanh chuỗi có hình dạng base64 43–44 ký tự (khoá 32 byte mã hoá base64 chuẩn hoặc urlsafe).
pub fn co_the_la_base64_khoa(s: &str) -> bool {
    let t = s.trim();
    if t.len() != 43 && t.len() != 44 {
        return false;
    }
    t.bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/' | b'=' | b'-' | b'_'))
}

/// Giải mã chuỗi khoá chính từ hex (64 ký tự) hoặc base64 (chuẩn/urlsafe, có/không padding),
/// kiểm tra chặt đúng 32 byte và tối thiểu 8 byte phân biệt (khớp `app/ham_khoa.py`).
pub fn giai_ma_chuoi_khoa(s: &str) -> Result<[u8; 32], String> {
    let trimmed = s.trim();
    if trimmed.len() == 64
        && trimmed.is_ascii()
        && trimmed.bytes().all(|b| b.is_ascii_hexdigit())
    {
        return giai_ma_hex_32(trimmed);
    }
    for engine in [&URL_SAFE, &URL_SAFE_NO_PAD, &STANDARD, &STANDARD_NO_PAD] {
        if let Ok(bytes) = engine.decode(trimmed) {
            return kiem_tra_khoa_hop_le(&Zeroizing::new(bytes));
        }
    }
    Err(format!(
        "Khoá chính không hợp lệ (cần 64 ký tự hex hoặc base64 giải mã đúng {DO_DAI_KHOA} byte)"
    ))
}

/// Tách header gói mã hoá `W2A1` thành `(nonce, ban_ma_va_tag)`.
pub fn tach_goi_w2a1(raw: &[u8]) -> Result<(&[u8; 12], &[u8]), String> {
    if !raw.starts_with(TIEN_TO_MA_HOA) {
        return Err("Dữ liệu không mang tiền tố W2A1".to_string());
    }
    if raw.len() < DO_DAI_DAU_TEP + DO_DAI_TAG {
        return Err("Dữ liệu tệp mã hoá quá ngắn hoặc bị cắt cụt".to_string());
    }
    let phien_ban = raw[TIEN_TO_MA_HOA.len()];
    if phien_ban != PHIEN_BAN_MA_HOA {
        return Err(format!("Phiên bản gói mã hoá không hỗ trợ: {phien_ban:#04x}"));
    }
    let nonce: &[u8; 12] = raw[5..17]
        .try_into()
        .map_err(|_| "Không đọc được nonce W2A1".to_string())?;
    let ban_ma = &raw[17..];
    Ok((nonce, ban_ma))
}

/// Trait trừu tượng cho băm SHA-256.
pub trait BoBamSha256: Send + Sync {
    fn bam_hex(&self, du_lieu: &[u8]) -> Result<String, String>;
}

/// Băm SHA-256 và trả về chuỗi 64 ký tự hex thường.
pub fn sha256_hex(du_lieu: &[u8]) -> String {
    format!("{:x}", Sha256::digest(du_lieu))
}

/// Bí danh tương thích cho `sha256_hex` (dùng bởi `kho_web`, `xac_thuc`, `xac_thuc_web`).
pub fn bam_sha256(du_lieu: &[u8]) -> String {
    sha256_hex(du_lieu)
}

/// Bản cài đặt SHA-256 thực.
pub struct BoBamSha256Thuc;

impl BoBamSha256 for BoBamSha256Thuc {
    fn bam_hex(&self, du_lieu: &[u8]) -> Result<String, String> {
        Ok(sha256_hex(du_lieu))
    }
}

/// Bí danh tương thích cho `BoBamSha256Thuc` (dùng được ở cả vị trí kiểu lẫn giá trị).
pub use self::BoBamSha256Thuc as BoBamSha256That;

/// Bản cài đặt mặc định đóng-khi-lỗi khi chưa được phép dùng crate `sha2`.
pub struct BoBamChuaDuyet;

impl BoBamSha256 for BoBamChuaDuyet {
    fn bam_hex(&self, _du_lieu: &[u8]) -> Result<String, String> {
        Err("Chưa có crate `sha2` được duyệt để băm SHA-256 khoá khách".to_string())
    }
}

/// Trait trừu tượng cho giải mã AES-256-GCM.
pub trait BoGiaiMaKhoa: Send + Sync {
    fn giai_ma(
        &self,
        khoa: &[u8; 32],
        nonce: &[u8; 12],
        ban_ma_va_tag: &[u8],
        aad: &[u8],
    ) -> Result<Vec<u8>, String>;
}

/// Bản cài đặt giải mã AES-256-GCM thực cho gói W2A1.
pub struct BoGiaiMaW2a1;

impl BoGiaiMaKhoa for BoGiaiMaW2a1 {
    fn giai_ma(
        &self,
        khoa: &[u8; 32],
        nonce: &[u8; 12],
        ban_ma_va_tag: &[u8],
        aad: &[u8],
    ) -> Result<Vec<u8>, String> {
        if ban_ma_va_tag.len() < DO_DAI_TAG {
            return Err("Dữ liệu W2A1 quá ngắn, thiếu tag xác thực".to_string());
        }
        Aes256Gcm::new_from_slice(khoa)
            .map_err(|_| "Khoá chính AES-256-GCM không hợp lệ".to_string())?
            .decrypt(
                Nonce::from_slice(nonce),
                Payload {
                    msg: ban_ma_va_tag,
                    aad,
                },
            )
            .map_err(|_| {
                "Giải mã W2A1 thất bại (sai khoá chính, tráo tệp AAD hoặc dữ liệu hỏng)"
                    .to_string()
            })
    }
}

/// Bí danh tương thích cho `BoGiaiMaW2a1` (dùng được ở cả vị trí kiểu lẫn giá trị).
pub use self::BoGiaiMaW2a1 as BoGiaiMaKhoaThat;

/// Mã hoá bản rõ thành gói nhị phân `W2A1` (tiền tố 4B + phiên bản 1B + nonce 12B + ciphertext + tag 16B).
pub fn ma_hoa_goi_w2a1(khoa: &[u8; 32], ban_ro: &[u8], aad: &[u8]) -> Result<Vec<u8>, String> {
    let mut nonce = [0_u8; DO_DAI_NONCE];
    OsRng.fill_bytes(&mut nonce);
    let ban_ma = Aes256Gcm::new_from_slice(khoa)
        .map_err(|_| "Khoá chính AES-256-GCM không hợp lệ".to_string())?
        .encrypt(
            Nonce::from_slice(&nonce),
            Payload { msg: ban_ro, aad },
        )
        .map_err(|_| "Mã hoá W2A1 thất bại".to_string())?;
    let mut goi = Vec::with_capacity(DO_DAI_DAU_TEP + ban_ma.len());
    goi.extend_from_slice(TIEN_TO_MA_HOA);
    goi.push(PHIEN_BAN_MA_HOA);
    goi.extend_from_slice(&nonce);
    goi.extend_from_slice(&ban_ma);
    Ok(goi)
}

/// Bí danh tương thích cho `ma_hoa_goi_w2a1` theo thứ tự tham số `(raw, aad, khoa)`.
pub fn dong_goi_w2a1(raw: &[u8], aad: &[u8], khoa: &[u8; 32]) -> Result<Vec<u8>, String> {
    ma_hoa_goi_w2a1(khoa, raw, aad)
}

/// Bản cài đặt mặc định đóng-khi-lỗi khi chưa được phép dùng crate `aes-gcm`.
pub struct BoGiaiMaChuaDuyet;

impl BoGiaiMaKhoa for BoGiaiMaChuaDuyet {
    fn giai_ma(
        &self,
        _khoa: &[u8; 32],
        _nonce: &[u8; 12],
        _ban_ma_va_tag: &[u8],
        _aad: &[u8],
    ) -> Result<Vec<u8>, String> {
        Err("Chưa có crate `aes-gcm` được duyệt để giải mã tệp W2A1".to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const KHOA_HEX_MAU: &str =
        "000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f";
    const AAD_MAU: &[u8] = b"bi_mat/mo-dun/gemini-web/tai_khoan.json";
    const CT_META_PY_B64: &str = "VzJBMQH3UTUdnXdQvOAySyUlVllNn+8jJb+v6vcerQ4ESfFbbqMEqeeOYDbHz4Bnbe64gLrcVZJnzJ/qDTLPx3BL0YU943fpgjaalfapGsN6QDnHkwSnvt408YcQaLuE50FS0ti6W9tTL3isvdOeBMtZlbM9x+zYi2iHepE=";

    #[test]
    fn bam_sha256_khop_vector() {
        assert_eq!(
            sha256_hex(b""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(bam_sha256(b""), sha256_hex(b""));
        assert!(sha256_hex(b"psid-py-w2a1-001").starts_with("8592f2fa750a"));
    }

    #[test]
    fn giai_ma_vector_w2a1_tu_python() {
        let khoa = giai_ma_hex_32(KHOA_HEX_MAU).expect("khoá mẫu hợp lệ");
        let raw = STANDARD.decode(CT_META_PY_B64).expect("base64 hợp lệ");
        let (nonce, ban_ma) = tach_goi_w2a1(&raw).expect("tách gói W2A1 hợp lệ");
        let pt = BoGiaiMaW2a1
            .giai_ma(&khoa, nonce, ban_ma, AAD_MAU)
            .expect("giải mã vector Python thành công");
        let val: serde_json::Value =
            serde_json::from_slice(&pt).expect("bản rõ phải là JSON hợp lệ");
        let muc = val
            .get("ban_ghi")
            .and_then(|v| v.get("tk-8592f2fa750a"))
            .expect("thiếu ban_ghi.tk-8592f2fa750a");
        assert_eq!(
            muc.get("email").and_then(|v| v.as_str()),
            Some("py-w2a1@example.invalid")
        );
        assert_eq!(
            muc.get("ho_so").and_then(|v| v.as_str()),
            Some("google-py-w2a1")
        );
    }

    #[test]
    fn ma_hoa_va_giai_ma_vong_tron_w2a1() {
        let khoa = giai_ma_hex_32(KHOA_HEX_MAU).expect("khoá mẫu hợp lệ");
        let ban_ro = br#"{"bi_mat":"xin-chao-w2a1"}"#;
        let goi = ma_hoa_goi_w2a1(&khoa, ban_ro, AAD_MAU).expect("mã hoá thành công");
        let (nonce, ban_ma) = tach_goi_w2a1(&goi).expect("tách gói hợp lệ");
        let giai = BoGiaiMaW2a1
            .giai_ma(&khoa, nonce, ban_ma, AAD_MAU)
            .expect("giải mã thành công");
        assert_eq!(giai, ban_ro);

        let goi_wrap = dong_goi_w2a1(ban_ro, AAD_MAU, &khoa).expect("đóng gói thành công");
        let (nonce_w, ban_ma_w) = tach_goi_w2a1(&goi_wrap).expect("tách gói wrap hợp lệ");
        let giai_wrap = BoGiaiMaKhoaThat
            .giai_ma(&khoa, nonce_w, ban_ma_w, AAD_MAU)
            .expect("giải mã wrap thành công");
        assert_eq!(giai_wrap, ban_ro);
    }

    #[test]
    fn tu_choi_du_lieu_hong_aad_sai_va_khoa_sai() {
        let khoa = giai_ma_hex_32(KHOA_HEX_MAU).expect("khoá mẫu hợp lệ");
        let khoa_sai =
            giai_ma_hex_32("1f1e1d1c1b1a191817161514131211100f0e0d0c0b0a09080706050403020100")
                .expect("khoá sai hợp lệ");
        let ban_ro = b"noi dung bi mat";
        let goi = ma_hoa_goi_w2a1(&khoa, ban_ro, AAD_MAU).expect("mã hoá thành công");

        let mut goi_hong = goi.clone();
        goi_hong[DO_DAI_DAU_TEP] ^= 0x01;
        let (nonce_h, ban_ma_h) = tach_goi_w2a1(&goi_hong).expect("header vẫn hợp lệ");
        assert!(
            BoGiaiMaW2a1
                .giai_ma(&khoa, nonce_h, ban_ma_h, AAD_MAU)
                .is_err()
        );

        let (nonce, ban_ma) = tach_goi_w2a1(&goi).expect("tách gói hợp lệ");
        assert!(
            BoGiaiMaW2a1
                .giai_ma(&khoa, nonce, ban_ma, b"bi_mat/khac.json")
                .is_err()
        );
        assert!(
            BoGiaiMaW2a1
                .giai_ma(&khoa_sai, nonce, ban_ma, AAD_MAU)
                .is_err()
        );
    }

    #[test]
    fn giai_ma_chuoi_khoa_hex_va_base64() {
        let tu_hex = giai_ma_chuoi_khoa(KHOA_HEX_MAU).expect("hex hợp lệ");
        assert_eq!(tu_hex, giai_ma_hex_32(KHOA_HEX_MAU).expect("hex mẫu hợp lệ"));

        let khoa_mau: [u8; 32] = [
            0xfb, 0xff, 0xfe, 0x03, 0x04, 0x05, 0x06, 0x07,
            0x08, 0x09, 0x0a, 0x0b, 0x0c, 0x0d, 0x0e, 0x0f,
            0x10, 0x11, 0x12, 0x13, 0x14, 0x15, 0x16, 0x17,
            0x18, 0x19, 0x1a, 0x1b, 0x1c, 0x1d, 0x1e, 0x1f,
        ];

        let b64_std = STANDARD.encode(khoa_mau);
        assert!(b64_std.contains('+') && b64_std.contains('/') && b64_std.ends_with('='));
        assert_eq!(giai_ma_chuoi_khoa(&b64_std).expect("STANDARD hợp lệ"), khoa_mau);

        let b64_std_no_pad = STANDARD_NO_PAD.encode(khoa_mau);
        assert!(b64_std_no_pad.len() == 43 && !b64_std_no_pad.ends_with('='));
        assert_eq!(
            giai_ma_chuoi_khoa(&b64_std_no_pad).expect("STANDARD_NO_PAD hợp lệ"),
            khoa_mau
        );

        let b64_url = URL_SAFE.encode(khoa_mau);
        assert!(b64_url.contains('-') && b64_url.contains('_') && b64_url.ends_with('='));
        assert_eq!(giai_ma_chuoi_khoa(&b64_url).expect("URL_SAFE hợp lệ"), khoa_mau);

        let b64_url_no_pad = URL_SAFE_NO_PAD.encode(khoa_mau);
        assert!(b64_url_no_pad.len() == 43 && !b64_url_no_pad.ends_with('='));
        assert_eq!(
            giai_ma_chuoi_khoa(&b64_url_no_pad).expect("URL_SAFE_NO_PAD hợp lệ"),
            khoa_mau
        );

        let b64_yeu = STANDARD.encode([0x42_u8; 32]);
        let loi_yeu = giai_ma_chuoi_khoa(&b64_yeu).expect_err("phải từ chối khoá entropy thấp");
        assert!(loi_yeu.contains("entropy"), "lỗi thực tế: {loi_yeu}");

        let b64_ngan = STANDARD.encode([0x01_u8; 16]);
        assert!(giai_ma_chuoi_khoa(&b64_ngan).is_err());
    }
}
