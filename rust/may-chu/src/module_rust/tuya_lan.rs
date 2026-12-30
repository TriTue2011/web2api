//! Giao thức Tuya trong mạng nhà (TCP 6668), bản 3.1 và 3.3: khung `55AA`, thân JSON mã hoá AES-128-ECB bằng khoá riêng của
//! thiết bị, CRC32. ECB và CRC là quy định của giao thức, không phải lựa chọn ở đây.
//!
//! Chưa có bản 3.4/3.5 (thương lượng khoá phiên). Thiết bị chỉ nhớ vài kết nối nên mỗi lượt hỏi mở một kết nối rồi đóng ngay.
//! Thiết bị chạy pin không mở cổng này: không nối được là bình thường, không phải lỗi của nhà.

use std::net::{IpAddr, SocketAddr};
use std::time::Duration;

use aes_gcm::aes::Aes128;
use aes_gcm::aes::cipher::{Block, BlockDecrypt, BlockEncrypt, KeyInit};
use serde_json::{Map, Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

use crate::thoi_gian::unix_now_secs;

pub const CONG_MAC_DINH: u16 = 6668;
const DAU: u32 = 0x0000_55AA;
const DUOI: u32 = 0x0000_AA55;
const LENH_DAT: u32 = 7;
const LENH_HOI: u32 = 10;
const TRAN_KHUNG: usize = 64 * 1024;
const HET_GIO: Duration = Duration::from_secs(2);
/// Đầu của thân bản 3.3: «3.3» và 12 byte 0.
const DAU_33: usize = 15;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LoiLan {
    /// Chưa gửi được gì: thử đường khác là an toàn.
    KhongNoiDuoc,
    KhongTraLoi,
    /// Ghép nối lại thiết bị là Tuya đổi khoá; mạng không hỏng.
    SaiKhoa,
    TuChoi,
    DuLieuLa,
}

impl LoiLan {
    pub fn cau(self) -> &'static str {
        match self {
            Self::KhongNoiDuoc => "không nối được thiết bị trong mạng nhà",
            Self::KhongTraLoi => "thiết bị không trả lời",
            Self::SaiKhoa => "local key không đúng hoặc đã đổi (ghép nối lại thiết bị là khoá đổi)",
            Self::TuChoi => "thiết bị từ chối lệnh",
            Self::DuLieuLa => "thiết bị trả dữ liệu lạ",
        }
    }
}

#[derive(Clone)]
pub struct DiaChiLan {
    pub ma: String,
    pub ip: IpAddr,
    pub cong: u16,
    pub ban_33: bool,
}

fn crc32(b: &[u8]) -> u32 {
    !b.iter().fold(!0_u32, |c, x| (0..8).fold(c ^ u32::from(*x), |c, _| if c & 1 == 1 { (c >> 1) ^ 0xEDB8_8320 } else { c >> 1 }))
}

fn aes(khoa: &str) -> Result<Aes128, LoiLan> {
    Aes128::new_from_slice(khoa.as_bytes()).map_err(|_| LoiLan::SaiKhoa)
}

fn ma_hoa(khoa: &str, ro: &[u8]) -> Result<Vec<u8>, LoiLan> {
    let c = aes(khoa)?;
    let dem = 16 - ro.len() % 16;
    let mut b = ro.to_vec();
    b.resize(ro.len() + dem, dem as u8);
    for k in b.chunks_exact_mut(16) {
        c.encrypt_block(Block::<Aes128>::from_mut_slice(k));
    }
    Ok(b)
}

fn giai_ma(khoa: &str, ma: &[u8]) -> Result<Vec<u8>, LoiLan> {
    if ma.is_empty() || !ma.len().is_multiple_of(16) {
        return Err(LoiLan::SaiKhoa);
    }
    let c = aes(khoa)?;
    let mut b = ma.to_vec();
    for k in b.chunks_exact_mut(16) {
        c.decrypt_block(Block::<Aes128>::from_mut_slice(k));
    }
    let dem = usize::from(b[b.len() - 1]);
    if !(1..=16).contains(&dem) || b[b.len() - dem..].iter().any(|x| usize::from(*x) != dem) {
        return Err(LoiLan::SaiKhoa);
    }
    b.truncate(b.len() - dem);
    Ok(b)
}

fn dong_khung(lenh: u32, than: &[u8]) -> Vec<u8> {
    let mut b = Vec::with_capacity(than.len() + 24);
    for n in [DAU, 1, lenh, than.len() as u32 + 8] {
        b.extend(n.to_be_bytes());
    }
    b.extend(than);
    b.extend(crc32(&b).to_be_bytes());
    b.extend(DUOI.to_be_bytes());
    b
}

fn so_u32(b: &[u8], i: usize) -> u32 {
    b.get(i..i + 4).and_then(|x| x.try_into().ok()).map_or(0, u32::from_be_bytes)
}

/// Thân thô của khung đầu tiên; `Ok(None)` khi chưa nhận đủ byte.
fn cat_khung(b: &[u8]) -> Result<Option<&[u8]>, LoiLan> {
    if b.len() < 16 {
        return Ok(None);
    }
    let dai = so_u32(b, 12) as usize;
    if so_u32(b, 0) != DAU || !(8..=TRAN_KHUNG).contains(&dai) {
        return Err(LoiLan::DuLieuLa);
    }
    let het = 16 + dai;
    if b.len() < het {
        return Ok(None);
    }
    if so_u32(b, het - 4) != DUOI || so_u32(b, het - 8) != crc32(&b[..het - 8]) {
        return Err(LoiLan::DuLieuLa);
    }
    Ok(Some(&b[16..het - 8]))
}

/// Thân khung trả lời: thường có 4 byte mã trả đứng trước, có thiết bị thì không.
fn mo_than(tho: &[u8], khoa: &str) -> Result<Value, LoiLan> {
    let mo = |b: &[u8]| {
        let ro = if b.starts_with(b"{") {
            b.to_vec()
        } else {
            giai_ma(khoa, if b.starts_with(b"3.3") { b.get(DAU_33..).unwrap_or(&[]) } else { b })?
        };
        serde_json::from_slice(&ro).map_err(|_| LoiLan::SaiKhoa)
    };
    match tho.get(4..) {
        Some(sau) => mo(sau).or_else(|_| mo(tho)),
        None => mo(tho),
    }
}

async fn giao_dich(d: &DiaChiLan, khoa: &str, lenh: u32, noi_dung: &Value) -> Result<Value, LoiLan> {
    let ro = noi_dung.to_string();
    let than = if d.ban_33 {
        let mut b = b"3.3".to_vec();
        b.resize(DAU_33, 0);
        b.extend(ma_hoa(khoa, ro.as_bytes())?);
        b
    } else {
        ro.into_bytes()
    };
    let noi = tokio::time::timeout(HET_GIO, TcpStream::connect(SocketAddr::new(d.ip, d.cong)));
    let mut s = noi.await.ok().and_then(Result::ok).ok_or(LoiLan::KhongNoiDuoc)?;
    let trao_doi = async {
        s.write_all(&dong_khung(lenh, &than)).await.map_err(|_| LoiLan::KhongTraLoi)?;
        let mut b = Vec::new();
        let mut khuc = [0_u8; 4096];
        loop {
            let n = s.read(&mut khuc).await.map_err(|_| LoiLan::KhongTraLoi)?;
            if n == 0 {
                return Err(LoiLan::KhongTraLoi);
            }
            b.extend_from_slice(&khuc[..n]);
            if let Some(tho) = cat_khung(&b)? {
                return Ok(tho.to_vec());
            }
        }
    };
    let tho = tokio::time::timeout(HET_GIO, trao_doi).await.map_err(|_| LoiLan::KhongTraLoi)??;
    // Lệnh đặt: thiết bị 3.3 hay trả đúng 4 byte mã, không có thân; 0 là đã làm.
    if lenh == LENH_DAT && tho.len() <= 4 {
        return match <[u8; 4]>::try_from(tho.as_slice()) {
            Ok(ma) if u32::from_be_bytes(ma) == 0 => Ok(Value::Null),
            Ok(_) => Err(LoiLan::TuChoi),
            // Bản 3.1 có thiết bị xác nhận bằng khung rỗng; 1–3 byte thì không phải mã trả nào cả.
            Err(_) if tho.is_empty() => Ok(Value::Null),
            Err(_) => Err(LoiLan::DuLieuLa),
        };
    }
    mo_than(&tho, khoa)
}

/// Mọi điểm dữ liệu hiện tại: `{"1": true, "2": …}`.
pub async fn hoi(d: &DiaChiLan, khoa: &str) -> Result<Map<String, Value>, LoiLan> {
    let mut v = giao_dich(d, khoa, LENH_HOI, &json!({"gwId": d.ma, "devId": d.ma})).await?;
    match v["dps"].take() {
        Value::Object(o) if !o.is_empty() => Ok(o),
        _ => Err(LoiLan::DuLieuLa),
    }
}

pub async fn dat(d: &DiaChiLan, khoa: &str, diem: &str, gia_tri: &Value) -> Result<(), LoiLan> {
    let than = json!({"gwId": d.ma, "devId": d.ma, "uid": "", "t": unix_now_secs(), "dps": {diem: gia_tri}});
    giao_dich(d, khoa, LENH_DAT, &than).await.map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;

    const KHOA: &str = "0123456789abcdef";

    #[test]
    fn crc_va_aes_dung_vecto_chuan() {
        assert_eq!(crc32(b"123456789"), 0xCBF4_3926);
        // FIPS-197, phụ lục C.1.
        let khoa: Vec<u8> = (0..16).collect();
        let c = Aes128::new_from_slice(&khoa).expect("khoá");
        let mut b: Vec<u8> = (0..16).map(|i| i * 0x11).collect();
        c.encrypt_block(Block::<Aes128>::from_mut_slice(&mut b));
        assert_eq!(b.iter().map(|x| format!("{x:02x}")).collect::<String>(), "69c4e0d86a7b0430d8cdb78070b4c55a");
        for n in [0, 1, 15, 16, 17] {
            let ro = vec![7_u8; n];
            assert_eq!(giai_ma(KHOA, &ma_hoa(KHOA, &ro).expect("mã")).expect("giải"), ro);
        }
        assert_eq!(giai_ma("fedcba9876543210", &ma_hoa(KHOA, b"{}").expect("mã")), Err(LoiLan::SaiKhoa));
        assert_eq!(ma_hoa("ngan", b"x"), Err(LoiLan::SaiKhoa));
    }

    #[test]
    fn khung_thieu_hong_va_la_khong_lam_sap() {
        let k = dong_khung(LENH_HOI, b"abc");
        for i in 0..k.len() {
            assert_eq!(cat_khung(&k[..i]), Ok(None), "{i}");
        }
        assert_eq!(cat_khung(&k), Ok(Some(&b"abc"[..])));
        for i in [0, 14, 17, k.len() - 6, k.len() - 1] {
            let mut h = k.clone();
            h[i] ^= 0x55;
            assert!(!matches!(cat_khung(&h), Ok(Some(_))), "{i}");
        }
        for tho in [&b""[..], b"abc", b"3.3", b"\0\0\0\0", b"\0\0\0\x013.3"] {
            assert!(mo_than(tho, KHOA).is_err());
        }
        let mut co_ma_tra = vec![0; 4];
        co_ma_tra.extend(ma_hoa(KHOA, b"{\"dps\":{\"1\":true}}").expect("mã"));
        assert_eq!(mo_than(&co_ma_tra, KHOA), Ok(json!({"dps": {"1": true}})));
        assert_eq!(mo_than(&co_ma_tra[4..], KHOA), Ok(json!({"dps": {"1": true}})));
    }

    #[tokio::test]
    async fn chi_dung_bon_byte_khong_moi_la_da_lam() {
        for (than, mong) in [
            (&[0_u8, 0, 0, 0][..], Ok(())),
            (&[], Ok(())),
            (&[0, 0, 0, 1], Err(LoiLan::TuChoi)),
            (&[0], Err(LoiLan::DuLieuLa)),
            (&[0, 0, 0], Err(LoiLan::DuLieuLa)),
        ] {
            let nghe = tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("cổng");
            let dc = nghe.local_addr().expect("địa chỉ");
            let khung = dong_khung(LENH_DAT, than);
            tokio::spawn(async move {
                let (mut s, _) = nghe.accept().await.expect("nối");
                let _ = s.read(&mut [0_u8; 1024]).await;
                let _ = s.write_all(&khung).await;
            });
            let d = DiaChiLan { ma: "tb".into(), ip: dc.ip(), cong: dc.port(), ban_33: true };
            assert_eq!(dat(&d, KHOA, "1", &json!(true)).await, mong, "{than:?}");
        }
    }
}
