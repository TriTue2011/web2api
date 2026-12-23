//! Bắt tay `Noise_XX_25519_AESGCM_SHA256` (bên mở đầu) và mã hoá tin sau bắt tay, theo The Noise Protocol Framework bản 34.
//! Phần mật mã dùng thư viện; ở đây chỉ là thứ tự trộn khoá. Khoá tĩnh sinh mới mỗi kết nối: máy chủ nhận người dùng bằng
//! token trong địa chỉ, không bằng khoá này.

use aes_gcm::aead::{Aead, KeyInit, Payload};
use aes_gcm::{Aes256Gcm, Nonce};
use hmac::{Hmac, Mac};
use sha2::{Digest, Sha256};
use x25519_dalek::{PublicKey, StaticSecret};

const TEN: &[u8] = b"Noise_XX_25519_AESGCM_SHA256";
/// Một tin Noise dài tối đa 65535 byte, trong đó 16 byte là thẻ xác thực.
pub const TIN_TOI_DA: usize = 65_535 - 16;

#[derive(Debug, PartialEq, Eq)]
pub struct Hong;

fn hmac(khoa: &[u8], phan: &[&[u8]]) -> [u8; 32] {
    // HMAC nhận khoá dài bất kỳ nên không có nhánh lỗi.
    let mut m = <Hmac<Sha256> as Mac>::new_from_slice(khoa).expect("HMAC nhận mọi độ dài khoá");
    for p in phan {
        m.update(p);
    }
    m.finalize().into_bytes().into()
}

fn hkdf2(ck: &[u8; 32], vao: &[u8]) -> ([u8; 32], [u8; 32]) {
    let tam = hmac(ck, &[vao]);
    let a = hmac(&tam, &[&[1]]);
    let b = hmac(&tam, &[&a, &[2]]);
    (a, b)
}

/// Một chiều mã hoá: khoá và số đếm.
pub struct MatMa {
    khoa: Aes256Gcm,
    dem: u64,
}

impl MatMa {
    fn moi(khoa: &[u8; 32]) -> Self {
        Self { khoa: Aes256Gcm::new(khoa.into()), dem: 0 }
    }

    fn nonce(&mut self) -> Result<[u8; 12], Hong> {
        let mut n = [0_u8; 12];
        n[4..].copy_from_slice(&self.dem.to_be_bytes());
        self.dem = self.dem.checked_add(1).filter(|d| *d < u64::MAX).ok_or(Hong)?;
        Ok(n)
    }

    fn dong(&mut self, aad: &[u8], ro: &[u8]) -> Result<Vec<u8>, Hong> {
        let n = self.nonce()?;
        self.khoa.encrypt(Nonce::from_slice(&n), Payload { msg: ro, aad }).map_err(|_| Hong)
    }

    fn mo(&mut self, aad: &[u8], kin: &[u8]) -> Result<Vec<u8>, Hong> {
        let n = self.nonce()?;
        self.khoa.decrypt(Nonce::from_slice(&n), Payload { msg: kin, aad }).map_err(|_| Hong)
    }

    pub fn ma_hoa(&mut self, ro: &[u8]) -> Result<Vec<u8>, Hong> {
        self.dong(&[], ro)
    }

    pub fn giai_ma(&mut self, kin: &[u8]) -> Result<Vec<u8>, Hong> {
        self.mo(&[], kin)
    }
}

struct DoiXung {
    ck: [u8; 32],
    h: [u8; 32],
}

impl DoiXung {
    fn tron_h(&mut self, d: &[u8]) {
        self.h = Sha256::new().chain_update(self.h).chain_update(d).finalize().into();
    }

    fn tron_khoa(&mut self, rieng: &StaticSecret, chung: &PublicKey) -> Result<MatMa, Hong> {
        let dh = rieng.diffie_hellman(chung);
        if !dh.was_contributory() {
            return Err(Hong);
        }
        let (ck, k) = hkdf2(&self.ck, dh.as_bytes());
        self.ck = ck;
        Ok(MatMa::moi(&k))
    }

    fn dong(&mut self, k: &mut MatMa, ro: &[u8]) -> Result<Vec<u8>, Hong> {
        let kin = k.dong(&self.h, ro)?;
        self.tron_h(&kin);
        Ok(kin)
    }

    fn mo(&mut self, k: &mut MatMa, kin: &[u8]) -> Result<Vec<u8>, Hong> {
        let ro = k.mo(&self.h, kin)?;
        self.tron_h(kin);
        Ok(ro)
    }
}

fn khoa_cong_khai(b: &[u8]) -> Result<PublicKey, Hong> {
    <[u8; 32]>::try_from(b).map(PublicKey::from).map_err(|_| Hong)
}

/// Bên mở đầu, đã gửi tin 1 và đang chờ tin 2.
pub struct BatTay {
    dx: DoiXung,
    e: StaticSecret,
    s: StaticSecret,
}

impl BatTay {
    /// Trả tin 1 cần gửi.
    pub fn bat_dau() -> (Self, Vec<u8>) {
        Self::voi_khoa(rand::random::<[u8; 32]>().into(), rand::random::<[u8; 32]>().into())
    }

    fn voi_khoa(e: StaticSecret, s: StaticSecret) -> (Self, Vec<u8>) {
        let mut h = [0_u8; 32];
        h[..TEN.len()].copy_from_slice(TEN);
        let mut dx = DoiXung { ck: h, h };
        dx.tron_h(&[]); // lời mở đầu rỗng
        let e_ck = PublicKey::from(&e);
        dx.tron_h(e_ck.as_bytes());
        dx.tron_h(&[]); // nội dung rỗng, chưa có khoá nên không mã hoá
        (Self { dx, e, s }, e_ck.as_bytes().to_vec())
    }

    /// Nhận tin 2. Trả (tin 3 cần gửi, chiều gửi, chiều nhận).
    pub fn ket_thuc(mut self, tin2: &[u8]) -> Result<(Vec<u8>, MatMa, MatMa), Hong> {
        if tin2.len() < 32 + 48 + 16 {
            return Err(Hong);
        }
        let (re, con) = tin2.split_at(32);
        let (rs_kin, noi_dung) = con.split_at(48);
        let re = khoa_cong_khai(re)?;
        self.dx.tron_h(re.as_bytes());
        let mut k = self.dx.tron_khoa(&self.e, &re)?;
        let rs = khoa_cong_khai(&self.dx.mo(&mut k, rs_kin)?)?;
        let mut k = self.dx.tron_khoa(&self.e, &rs)?;
        self.dx.mo(&mut k, noi_dung)?;

        let mut tin3 = self.dx.dong(&mut k, PublicKey::from(&self.s).as_bytes())?;
        let mut k = self.dx.tron_khoa(&self.s, &re)?;
        tin3.extend(self.dx.dong(&mut k, &[])?);
        let (gui, nhan) = hkdf2(&self.dx.ck, &[]);
        Ok((tin3, MatMa::moi(&gui), MatMa::moi(&nhan)))
    }
}
