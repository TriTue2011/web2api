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
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as B64;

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


/// MD5 theo RFC 1321, chỉ để đóng gói CONTROL 3.1 theo quy định giao thức.
fn md5_hex(b: &[u8]) -> String {
    const S: [u32; 64] = [7,12,17,22,7,12,17,22,7,12,17,22,7,12,17,22,5,9,14,20,5,9,14,20,5,9,14,20,5,9,14,20,4,11,16,23,4,11,16,23,4,11,16,23,4,11,16,23,6,10,15,21,6,10,15,21,6,10,15,21,6,10,15,21];
    const K: [u32; 64] = [0xd76aa478,0xe8c7b756,0x242070db,0xc1bdceee,0xf57c0faf,0x4787c62a,0xa8304613,0xfd469501,0x698098d8,0x8b44f7af,0xffff5bb1,0x895cd7be,0x6b901122,0xfd987193,0xa679438e,0x49b40821,0xf61e2562,0xc040b340,0x265e5a51,0xe9b6c7aa,0xd62f105d,0x02441453,0xd8a1e681,0xe7d3fbc8,0x21e1cde6,0xc33707d6,0xf4d50d87,0x455a14ed,0xa9e3e905,0xfcefa3f8,0x676f02d9,0x8d2a4c8a,0xfffa3942,0x8771f681,0x6d9d6122,0xfde5380c,0xa4beea44,0x4bdecfa9,0xf6bb4b60,0xbebfbc70,0x289b7ec6,0xeaa127fa,0xd4ef3085,0x04881d05,0xd9d4d039,0xe6db99e5,0x1fa27cf8,0xc4ac5665,0xf4292244,0x432aff97,0xab9423a7,0xfc93a039,0x655b59c3,0x8f0ccc92,0xffeff47d,0x85845dd1,0x6fa87e4f,0xfe2ce6e0,0xa3014314,0x4e0811a1,0xf7537e82,0xbd3af235,0x2ad7d2bb,0xeb86d391];
    let (mut a0, mut b0, mut c0, mut d0) = (0x67452301_u32, 0xefcdab89_u32, 0x98badcfe_u32, 0x10325476_u32);
    let mut m = b.to_vec();
    let bit = (b.len() as u64).wrapping_mul(8);
    m.push(0x80);
    while m.len() % 64 != 56 { m.push(0); }
    m.extend(bit.to_le_bytes());
    for khuc in m.chunks_exact(64) {
        let w: Vec<u32> = khuc.chunks_exact(4).map(|x| u32::from_le_bytes(x.try_into().unwrap_or([0; 4]))).collect();
        let (mut a, mut b, mut c, mut d) = (a0, b0, c0, d0);
        for i in 0..64 {
            let (f, g) = match i / 16 {
                0 => ((b & c) | (!b & d), i),
                1 => ((d & b) | (!d & c), (5 * i + 1) % 16),
                2 => (b ^ c ^ d, (3 * i + 5) % 16),
                _ => (c ^ (b | !d), (7 * i) % 16),
            };
            let tmp = d;
            d = c;
            c = b;
            b = b.wrapping_add(a.wrapping_add(f).wrapping_add(K[i]).wrapping_add(w[g]).rotate_left(S[i]));
            a = tmp;
        }
        a0 = a0.wrapping_add(a); b0 = b0.wrapping_add(b); c0 = c0.wrapping_add(c); d0 = d0.wrapping_add(d);
    }
    [a0, b0, c0, d0].iter().flat_map(|x| x.to_le_bytes()).map(|x| format!("{x:02x}")).collect()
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
    let than = if d.ban_33 && lenh == LENH_DAT {
        let mut b = b"3.3".to_vec();
        b.resize(DAU_33, 0);
        b.extend(ma_hoa(khoa, ro.as_bytes())?);
        b
    } else if d.ban_33 {
        // DP_QUERY 3.3: thân mã hoá trực tiếp, không đầu phiên bản.
        ma_hoa(khoa, ro.as_bytes())?
    } else if lenh == LENH_DAT {
        // CONTROL 3.1: "3.1" + 16 ký tự giữa của md5 + base64(AES(JSON)).
        let ma = B64.encode(ma_hoa(khoa, ro.as_bytes())?);
        let bam = md5_hex(format!("data={ma}||lpv=3.1||{khoa}").as_bytes());
        format!("3.1{}{ma}", &bam[8..24]).into_bytes()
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
            while let Some(tho) = cat_khung(&b)? {
                // Thiết bị hay tự báo trạng thái (lệnh 8) trước khi xác nhận lệnh đặt: bỏ qua, chờ đúng khung xác nhận.
                if lenh != LENH_DAT || so_u32(&b, 8) == LENH_DAT {
                    return Ok(tho.to_vec());
                }
                let het = tho.len() + 24;
                b.drain(..het);
            }
        }
    };
    let tho = tokio::time::timeout(HET_GIO, trao_doi).await.map_err(|_| LoiLan::KhongTraLoi)??;
    if lenh == LENH_DAT {
        // Có thiết bị xác nhận bằng khung rỗng; 1–3 byte không phải mã trả.
        if tho.is_empty() {
            return Ok(Value::Null);
        }
        let than = tho.get(4..).ok_or(LoiLan::DuLieuLa)?;
        if so_u32(&tho, 0) != 0 {
            return Err(LoiLan::TuChoi);
        }
        if than.is_empty() {
            return Ok(Value::Null);
        }
        return mo_than(than, khoa).map_err(|_| LoiLan::DuLieuLa);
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
    fn md5_dung_mau_rfc_1321() {
        assert_eq!(md5_hex(b""), "d41d8cd98f00b204e9800998ecf8427e");
        assert_eq!(md5_hex(b"abc"), "900150983cd24fb0d6963f7d28e17f72");
        assert_eq!(md5_hex(b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789"), "d174ab98d277d9f5a5611c2c9f419d9f");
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
    async fn ma_tu_choi_co_than_khong_phai_loi_khoa() {
        for than in [&b"\0\0\0\x01{\"loi\":true}"[..], b"\0\0\0\x02khong-phai-json"] {
            let nghe = tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("cổng");
            let dc = nghe.local_addr().expect("địa chỉ");
            let khung = dong_khung(LENH_DAT, than);
            let may = tokio::spawn(async move {
                let (mut s, _) = nghe.accept().await.expect("nối");
                let mut dau = [0; 16];
                s.read_exact(&mut dau).await.expect("đầu");
                let mut b = vec![0; so_u32(&dau, 12) as usize];
                s.read_exact(&mut b).await.expect("thân");
                s.write_all(&khung).await.expect("trả lời");
            });
            let d = DiaChiLan { ma: "tb".into(), ip: dc.ip(), cong: dc.port(), ban_33: true };
            assert_eq!(dat(&d, KHOA, "20", &json!(true)).await, Err(LoiLan::TuChoi));
            may.await.expect("thiết bị giả");
        }
    }

    #[tokio::test]
    async fn khung_trang_thai_den_truoc_khong_thay_cho_khung_xac_nhan() {
        for (ma_tra, mong) in [(0_u8, Ok(())), (1, Err(LoiLan::TuChoi))] {
            let nghe = tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("cổng");
            let dc = nghe.local_addr().expect("địa chỉ");
            let mut tra = dong_khung(8, b"\0\0\0\0{\"dps\":{\"20\":true}}");
            tra.extend(dong_khung(LENH_DAT, &[0, 0, 0, ma_tra]));
            let may = tokio::spawn(async move {
                let (mut s, _) = nghe.accept().await.expect("nối");
                let mut dau = [0; 16];
                s.read_exact(&mut dau).await.expect("đầu");
                let mut b = vec![0; so_u32(&dau, 12) as usize];
                s.read_exact(&mut b).await.expect("thân");
                s.write_all(&tra).await.expect("trả lời");
            });
            let d = DiaChiLan { ma: "tb".into(), ip: dc.ip(), cong: dc.port(), ban_33: true };
            assert_eq!(dat(&d, KHOA, "20", &json!(true)).await, mong);
            may.await.expect("thiết bị giả");
        }
    }

    #[tokio::test]
    async fn hoi_31_gui_ro_dat_31_gui_ban_ma_va_nhan_khung_rong() {
        let nghe = tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("cổng");
        let dc = nghe.local_addr().expect("địa chỉ");
        let may = tokio::spawn(async move {
            for lenh in [LENH_HOI, LENH_DAT] {
                let (mut s, _) = nghe.accept().await.expect("nối");
                let mut dau = [0; 16];
                s.read_exact(&mut dau).await.expect("đầu");
                assert_eq!(so_u32(&dau, 8), lenh);
                let mut b = vec![0; so_u32(&dau, 12) as usize];
                s.read_exact(&mut b).await.expect("thân");
                let than = &b[..b.len() - 8];
                let tra = if lenh == LENH_HOI {
                    assert_eq!(serde_json::from_slice::<Value>(than).expect("JSON rõ"), json!({"gwId": "tb", "devId": "tb"}));
                    dong_khung(lenh, b"\0\0\0\0{\"dps\":{\"20\":false}}")
                } else {
                    assert_eq!(&than[..3], b"3.1");
                    assert!(than[3..19].iter().all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase()));
                    let ma = B64.decode(&than[19..]).expect("base64");
                    let ro = giai_ma(KHOA, &ma).expect("bản mã");
                    let v: Value = serde_json::from_slice(&ro).expect("JSON");
                    assert_eq!(v["devId"], "tb");
                    assert_eq!(v["dps"], json!({"20": true}));
                    dong_khung(lenh, &[])
                };
                s.write_all(&tra).await.expect("trả lời");
            }
        });
        let d = DiaChiLan { ma: "tb".into(), ip: dc.ip(), cong: dc.port(), ban_33: false };
        assert_eq!(hoi(&d, KHOA).await.expect("hỏi")["20"], false);
        assert_eq!(dat(&d, KHOA, "20", &json!(true)).await, Ok(()));
        may.await.expect("thiết bị giả");
    }

    #[tokio::test]
    async fn hoi_33_ma_hoa_khong_dau_dat_33_co_dau() {
        let nghe = tokio::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0)).await.expect("cổng");
        let dc = nghe.local_addr().expect("địa chỉ");
        let may = tokio::spawn(async move {
            for lenh in [10_u32, 7] {
                let (mut s, _) = nghe.accept().await.expect("nối");
                let mut dau = [0; 16];
                s.read_exact(&mut dau).await.expect("đầu");
                assert_eq!(so_u32(&dau, 8), lenh);
                let mut b = vec![0; so_u32(&dau, 12) as usize];
                s.read_exact(&mut b).await.expect("thân");
                let than = &b[..b.len() - 8];
                let ma = if lenh == 10 {
                    assert!(!than.starts_with(b"3.3"));
                    than
                } else {
                    assert_eq!(&than[..3], b"3.3");
                    assert_eq!(&than[3..15], &[0; 12]);
                    &than[15..]
                };
                assert!(!ma.is_empty() && ma.len().is_multiple_of(16));
                let ro = giai_ma(KHOA, ma).expect("bản mã");
                let v: Value = serde_json::from_slice(&ro).expect("JSON");
                let tra = if lenh == 10 {
                    assert_eq!(v, json!({"gwId": "tb", "devId": "tb"}));
                    dong_khung(lenh, b"\0\0\0\0{\"dps\":{\"20\":false}}")
                } else {
                    assert_eq!(v["devId"], "tb");
                    assert_eq!(v["dps"], json!({"20": true}));
                    dong_khung(lenh, &[0; 4])
                };
                s.write_all(&tra).await.expect("trả lời");
            }
        });
        let d = DiaChiLan { ma: "tb".into(), ip: dc.ip(), cong: dc.port(), ban_33: true };
        assert_eq!(hoi(&d, KHOA).await.expect("hỏi")["20"], false);
        assert_eq!(dat(&d, KHOA, "20", &json!(true)).await, Ok(()));
        may.await.expect("thiết bị giả");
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
