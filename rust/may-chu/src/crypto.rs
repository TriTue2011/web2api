//! Tiện ích kiểm tra định dạng khoá, gói W2A1, so sánh thời gian hằng và trait mở rộng cho SHA-256 / AES-GCM.

pub const TIEN_TO_MA_HOA: &[u8; 4] = b"W2A1";
pub const PHIEN_BAN_MA_HOA: u8 = 0x01;
pub const DO_DAI_NONCE: usize = 12;
pub const DO_DAI_TAG: usize = 16;
pub const DO_DAI_KHOA: usize = 32;
pub const DO_DAI_DAU_TEP: usize = TIEN_TO_MA_HOA.len() + 1 + DO_DAI_NONCE;

/// So sánh hai lát byte theo thời gian hằng (không rẽ nhánh sớm theo nội dung khi cùng độ dài).
pub fn so_bang_thoi_gian_hang(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut khac: u8 = 0;
    for (&x, &y) in a.iter().zip(b.iter()) {
        khac |= x ^ y;
    }
    std::hint::black_box(khac) == 0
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

/// Trait trừu tượng cho băm SHA-256 (không tự cài thuật toán băm khi chưa duyệt crate `sha2`).
pub trait BoBamSha256: Send + Sync {
    fn bam_hex(&self, du_lieu: &[u8]) -> Result<String, String>;
}

/// Bản cài đặt mặc định đóng-khi-lỗi khi chưa được phép dùng crate `sha2`.
pub struct BoBamChuaDuyet;

impl BoBamSha256 for BoBamChuaDuyet {
    fn bam_hex(&self, _du_lieu: &[u8]) -> Result<String, String> {
        Err("Chưa có crate `sha2` được duyệt để băm SHA-256 khoá khách".to_string())
    }
}

/// Trait trừu tượng cho giải mã AES-256-GCM (không tự cài thuật toán mã hoá khi chưa duyệt crate `aes-gcm`).
pub trait BoGiaiMaKhoa: Send + Sync {
    fn giai_ma(
        &self,
        khoa: &[u8; 32],
        nonce: &[u8; 12],
        ban_ma_va_tag: &[u8],
        aad: &[u8],
    ) -> Result<Vec<u8>, String>;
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
