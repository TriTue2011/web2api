//! Phần vừa đủ của MQTT 3.1.1 để nghe chủ đề (QoS 0) và gửi lệnh có xác nhận (QoS 1).

use std::net::SocketAddr;
use std::time::Duration;

use tokio::io::{AsyncRead, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpStream;
use tokio::net::tcp::{OwnedReadHalf, OwnedWriteHalf};
use tokio::time::timeout;

/// Hai đầu im lặng quá mức này là máy chủ coi như mất nối.
pub(super) const GIU_NOI: Duration = Duration::from_secs(60);
/// Gói lớn hơn thì đọc bỏ, không giữ trong bộ nhớ.
const GOI_TOI_DA: usize = 256 * 1024;

pub(super) struct LoiNoi {
    pub cau: String,
    /// Máy chủ không nhận tài khoản: thử lại ngay chỉ bị khoá địa chỉ.
    pub tu_choi: bool,
}

impl LoiNoi {
    pub(super) fn mang(cau: impl Into<String>) -> Self {
        Self { cau: cau.into(), tu_choi: false }
    }

    fn tu_choi(cau: &str) -> Self {
        Self { cau: cau.into(), tu_choi: true }
    }
}

pub(super) enum Goi {
    Tin { chu_de: String, than: Vec<u8> },
    /// Mã lượt đăng ký và số bộ lọc bị từ chối.
    DaDangKy(u16, usize),
    DaNhanLenh(u16),
    Khac,
}

pub(super) type Doc = BufReader<OwnedReadHalf>;

fn goi(loai: u8, than: &[u8]) -> Vec<u8> {
    let mut ra = vec![loai];
    let mut n = than.len();
    loop {
        let b = (n % 128) as u8;
        n /= 128;
        ra.push(if n > 0 { b | 0x80 } else { b });
        if n == 0 {
            break;
        }
    }
    ra.extend_from_slice(than);
    ra
}

/// Chuỗi kèm độ dài hai byte. Nơi gọi đã bảo đảm không quá 65.535 byte.
fn chuoi(ra: &mut Vec<u8>, s: &[u8]) {
    ra.extend_from_slice(&(s.len() as u16).to_be_bytes());
    ra.extend_from_slice(s);
}

/// Đọc một gói. `None` là gói quá lớn đã bỏ qua.
async fn doc_tho<R: AsyncRead + Unpin>(r: &mut R) -> std::io::Result<(u8, Option<Vec<u8>>)> {
    let dau = r.read_u8().await?;
    let mut n = 0_usize;
    for i in 0..4 {
        let b = r.read_u8().await?;
        n |= usize::from(b & 0x7f) << (7 * i);
        if b & 0x80 == 0 {
            break;
        }
        if i == 3 {
            return Err(std::io::ErrorKind::InvalidData.into());
        }
    }
    if n > GOI_TOI_DA {
        tokio::io::copy(&mut r.take(n as u64), &mut tokio::io::sink()).await?;
        return Ok((dau, None));
    }
    let mut than = vec![0; n];
    r.read_exact(&mut than).await?;
    Ok((dau, Some(than)))
}

fn hieu(dau: u8, than: Vec<u8>) -> Option<Goi> {
    let hai = |i: usize| Some(u16::from_be_bytes([*than.get(i)?, *than.get(i + 1)?]));
    Some(match dau >> 4 {
        3 => {
            let n = usize::from(hai(0)?);
            let chu_de = String::from_utf8(than.get(2..2 + n)?.to_vec()).ok()?;
            let bo = 2 + n + if dau & 0x06 == 0 { 0 } else { 2 };
            Goi::Tin { chu_de, than: than.get(bo..)?.to_vec() }
        }
        4 => Goi::DaNhanLenh(hai(0)?),
        9 => Goi::DaDangKy(hai(0)?, than.get(2..)?.iter().filter(|m| **m > 2).count()),
        _ => Goi::Khac,
    })
}

pub(super) async fn doc_goi(r: &mut Doc) -> Result<Goi, String> {
    // Vòng gửi hỏi thăm mỗi nửa nhịp, nên im lâu hơn một nhịp rưỡi là đường truyền đã chết.
    match timeout(GIU_NOI * 3 / 2, doc_tho(r)).await {
        Ok(Ok((dau, than))) => Ok(than.and_then(|t| hieu(dau, t)).unwrap_or(Goi::Khac)),
        Ok(Err(_)) => Err("máy chủ MQTT ngắt kết nối".into()),
        Err(_) => Err("máy chủ MQTT không còn trả lời".into()),
    }
}

/// Nối và đăng nhập. Mã phiên ngẫu nhiên: máy chủ đá phiên cũ ra khi có phiên mới trùng mã.
pub(super) async fn noi(dc: SocketAddr, user: &str, mat_khau: &str) -> Result<(Doc, OwnedWriteHalf), LoiNoi> {
    let mang = |s: &str| LoiNoi::mang(s);
    let viec = async {
        let s = TcpStream::connect(dc).await.map_err(|_| mang("không nối được tới máy chủ MQTT; kiểm lại địa chỉ và cổng"))?;
        let _ = s.set_nodelay(true);
        let (r, mut w) = s.into_split();
        let co = 0x02 | if user.is_empty() { 0 } else { 0x80 } | if user.is_empty() || mat_khau.is_empty() { 0 } else { 0x40 };
        let mut than = Vec::new();
        chuoi(&mut than, b"MQTT");
        than.extend_from_slice(&[4, co]);
        than.extend_from_slice(&(GIU_NOI.as_secs() as u16).to_be_bytes());
        chuoi(&mut than, format!("w2a-{}", &crate::kho_web::sinh_token()[..16]).as_bytes());
        for (bit, s) in [(0x80, user), (0x40, mat_khau)] {
            if co & bit != 0 {
                chuoi(&mut than, s.as_bytes());
            }
        }
        w.write_all(&goi(0x10, &than)).await.map_err(|_| mang("máy chủ MQTT ngắt kết nối"))?;
        let mut r = BufReader::new(r);
        let tra = doc_tho(&mut r).await.map_err(|_| mang("máy chủ ngắt kết nối khi đăng nhập; kiểm lại cổng và tài khoản"))?;
        match (tra.0, tra.1.as_deref()) {
            (0x20, Some([_, 0])) => Ok((r, w)),
            (0x20, Some([_, 4 | 5])) => Err(LoiNoi::tu_choi("máy chủ MQTT từ chối tài khoản hoặc mật khẩu")),
            (0x20, Some([_, 3])) => Err(mang("máy chủ MQTT đang bận")),
            (0x20, _) => Err(LoiNoi::tu_choi("máy chủ MQTT từ chối kết nối")),
            _ => Err(mang("máy ở địa chỉ này không nói MQTT")),
        }
    };
    timeout(Duration::from_secs(10), viec).await.unwrap_or_else(|_| Err(mang("máy chủ MQTT không trả lời")))
}

pub(super) fn goi_dang_ky(ma: u16, loc: &[impl AsRef<str>]) -> Vec<u8> {
    let mut than = ma.to_be_bytes().to_vec();
    for l in loc {
        chuoi(&mut than, l.as_ref().as_bytes());
        than.push(0);
    }
    goi(0x82, &than)
}

pub(super) fn goi_lenh(ma: u16, chu_de: &str, than_tin: &str, giu: bool) -> Vec<u8> {
    let mut than = Vec::new();
    chuoi(&mut than, chu_de.as_bytes());
    than.extend_from_slice(&ma.to_be_bytes());
    than.extend_from_slice(than_tin.as_bytes());
    goi(0x32 | u8::from(giu), &than)
}

pub(super) fn goi_hoi_tham() -> Vec<u8> {
    goi(0xC0, &[])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn goi_dai_ngan_deu_doc_lai_dung() {
        for n in [0, 1, 127, 128, 20_000] {
            let g = goi_lenh(7, "a/b", &"x".repeat(n), true);
            let (dau, than) = doc_tho(&mut g.as_slice()).await.expect("đọc");
            let Some(Goi::Tin { chu_de, than }) = hieu(dau, than.expect("thân")) else { panic!("phải là tin") };
            assert_eq!((chu_de.as_str(), than.len()), ("a/b", n));
        }
        let to = goi(0x30, &vec![0; GOI_TOI_DA + 1]);
        assert!(doc_tho(&mut to.as_slice()).await.expect("bỏ qua").1.is_none());
        assert!(doc_tho(&mut [0x30, 0xff, 0xff, 0xff, 0xff, 1].as_slice()).await.is_err());
        for hong in [vec![], vec![0], vec![0, 9, b'a'], vec![0, 1, 0xff]] {
            assert!(hieu(0x30, hong).is_none());
        }
    }
}
