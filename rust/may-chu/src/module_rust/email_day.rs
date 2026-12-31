//! Nói chuyện với máy chủ thư: IMAP để đọc, SMTP để gửi. Mật khẩu chỉ đi sau khi đã có TLS và chứng chỉ đã được kiểm.

use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use rustls::pki_types::ServerName;
use rustls::{ClientConfig, RootCertStore};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufStream};
use tokio::net::TcpStream;
use tokio::time::timeout;
use tokio_rustls::TlsConnector;
use tokio_rustls::client::TlsStream;

use super::sach;
use super::tls_ghim::{self, VanTay};

const DONG_TOI_DA: u64 = 64 * 1024;
const HET_GIO: Duration = Duration::from_secs(20);

#[derive(Debug)]
pub(super) enum LoiThu {
    /// Mạng hỏng: thử lại sau được.
    Mang(String),
    /// Máy chủ không nhận tài khoản: thử lại chỉ làm khoá tài khoản.
    DangNhap(String),
}

impl LoiThu {
    pub(super) fn cau(&self) -> &str {
        match self {
            Self::Mang(c) | Self::DangNhap(c) => c,
        }
    }
}

type Kq<T> = Result<T, LoiThu>;

fn mang<T>(c: impl Into<String>) -> Kq<T> {
    Err(LoiThu::Mang(c.into()))
}

fn dut(_: std::io::Error) -> LoiThu {
    LoiThu::Mang("máy chủ thư ngắt kết nối".into())
}

/// Cách tin chứng chỉ của máy chủ thư.
#[derive(Clone, Copy)]
pub(super) enum Tin {
    /// Theo nhà cấp chứng chỉ, như trình duyệt.
    NhaCap,
    /// Chứng chỉ tự ký: đúng vân tay đã nhớ. `None` là lượt cài đầu tiên, nhận và ghi lại.
    Ghim(Option<VanTay>),
}

pub(super) struct NoiToi {
    /// Tên để kiểm chứng chỉ.
    pub ten: String,
    pub dia_chi: SocketAddr,
    pub tin: Tin,
}

type Day = BufStream<TlsStream<TcpStream>>;

/// Chờ có hạn: máy chủ im lặng cũng là mất kết nối.
async fn han<T>(viec: impl Future<Output = Kq<T>>) -> Kq<T> {
    timeout(HET_GIO, viec).await.unwrap_or_else(|_| mang("máy chủ thư không trả lời kịp"))
}

async fn noi_tcp(n: &NoiToi) -> Kq<TcpStream> {
    han(async { TcpStream::connect(n.dia_chi).await.map_err(|_| LoiThu::Mang("không nối được tới máy chủ thư; kiểm lại tên máy và cổng".into())) }).await
}

async fn bat_tay(n: &NoiToi, tcp: TcpStream) -> Kq<(Day, Option<VanTay>)> {
    let ten = ServerName::try_from(n.ten.clone()).map_err(|_| LoiThu::Mang("tên máy chủ thư sai".into()))?;
    let (ch, kiem) = match n.tin {
        Tin::Ghim(g) => tls_ghim::cau_hinh(g).map(|(c, k)| (c, Some(k))),
        Tin::NhaCap => {
            // `ring` như phần còn lại của máy chủ, xem `tls_ghim::cau_hinh`.
            #[allow(deprecated)]
            let nha = Arc::new(rustls::crypto::ring::default_provider());
            let goc = RootCertStore { roots: webpki_roots::TLS_SERVER_ROOTS.to_vec() };
            ClientConfig::builder_with_provider(nha)
                .with_safe_default_protocol_versions()
                .map(|b| (b.with_root_certificates(goc).with_no_client_auth(), None))
        }
    }
    .map_err(|_| LoiThu::Mang("không dựng được TLS".into()))?;
    let kq = timeout(HET_GIO, TlsConnector::from(Arc::new(ch)).connect(ten, tcp)).await;
    match kq {
        Ok(Ok(s)) => Ok((BufStream::new(s), kiem.and_then(|k| k.thay()))),
        _ if kiem.as_ref().is_some_and(|k| k.doi().is_some()) => {
            mang("chứng chỉ của máy chủ thư đã đổi nên chưa gửi mật khẩu; nếu đúng là anh vừa đổi thì xoá «van_tay_imap», «van_tay_smtp» của hộp thư rồi lưu lại")
        }
        Ok(Err(_)) => mang("chứng chỉ của máy chủ thư không hợp lệ; máy chủ nội bộ dùng chứng chỉ tự ký thì đặt «verify_ssl»: false cho hộp thư"),
        Err(_) => mang("máy chủ thư không trả lời kịp"),
    }
}

async fn doc_dong<S: tokio::io::AsyncBufRead + Unpin>(s: &mut S) -> Kq<Vec<u8>> {
    let mut d = Vec::new();
    let n = s.take(DONG_TOI_DA).read_until(b'\n', &mut d).await.map_err(dut)?;
    if n == 0 || d.last() != Some(&b'\n') {
        return mang("máy chủ thư ngắt kết nối");
    }
    while matches!(d.last(), Some(b'\r' | b'\n')) {
        d.pop();
    }
    Ok(d)
}

/// Câu máy chủ trả, để hiện cho người dùng.
fn loi_may(d: &[u8]) -> String {
    sach(&String::from_utf8_lossy(d), 160)
}

// ───────────── IMAP ─────────────

pub(super) struct Imap {
    s: Day,
    lenh: u32,
}

/// Một dòng trả lời của IMAP cùng các khối dữ liệu kèm theo.
struct TraLoi {
    chu: String,
    khoi: Vec<Vec<u8>>,
}

pub(super) struct HopThu {
    pub so_thu: u32,
    pub validity: u32,
    pub uid_toi: u32,
}

/// `[UNAVAILABLE]` là dịch vụ xác thực của nhà cung cấp đang tạm ngừng, không phải sai mật khẩu: tính là lỗi mạng
/// để thử lại sớm, thay vì đếm vào số lần sai mật khẩu rồi dừng hỏi thư cả ngày.
fn loi_dang_nhap(e: &str) -> LoiThu {
    if e.to_ascii_uppercase().contains("[UNAVAILABLE]") {
        LoiThu::Mang(format!("máy chủ IMAP đang tạm ngừng, thử lại sau ({e})"))
    } else {
        LoiThu::DangNhap(format!("máy chủ IMAP từ chối đăng nhập ({e})"))
    }
}

/// Số đứng ngay sau `khoa` trong một dòng.
fn so_sau(s: &str, khoa: &str) -> Option<u32> {
    let i = s.find(khoa)? + khoa.len();
    s[i..].split(|c: char| !c.is_ascii_digit()).next()?.parse().ok()
}

impl Imap {
    pub(super) async fn mo(n: &NoiToi, user: &str, mat_khau: &str) -> Kq<(Self, Option<VanTay>)> {
        let (s, vt) = bat_tay(n, noi_tcp(n).await?).await?;
        let mut i = Self { s, lenh: 0 };
        han(async {
            if !doc_dong(&mut i.s).await?.starts_with(b"* OK") {
                return mang("máy chủ không phải IMAP hoặc đang từ chối kết nối");
            }
            // Gửi dạng khối đếm byte: mật khẩu có ký tự nào cũng không lẫn sang lệnh khác.
            i.s.write_all(format!("a0 LOGIN {{{}}}\r\n", user.len()).as_bytes()).await.map_err(dut)?;
            i.cho_moi().await?;
            i.s.write_all(format!("{user} {{{}}}\r\n", mat_khau.len()).as_bytes()).await.map_err(dut)?;
            i.cho_moi().await?;
            i.s.write_all(mat_khau.as_bytes()).await.map_err(dut)?;
            i.s.write_all(b"\r\n").await.map_err(dut)?;
            i.s.flush().await.map_err(dut)
        })
        .await?;
        match i.doc_het("a0", 0).await? {
            Ok(_) => Ok((i, vt)),
            Err(e) => Err(loi_dang_nhap(&e)),
        }
    }

    async fn cho_moi(&mut self) -> Kq<()> {
        self.s.flush().await.map_err(dut)?;
        let d = doc_dong(&mut self.s).await?;
        if d.starts_with(b"+") { Ok(()) } else { Err(loi_dang_nhap(&loi_may(&d))) }
    }

    /// Đọc tới dòng kết của lệnh `nhan`. Trong: `Err` là máy chủ từ chối lệnh, kết nối vẫn dùng tiếp được.
    async fn doc_het(&mut self, nhan: &str, tran: usize) -> Kq<Result<Vec<TraLoi>, String>> {
        han(async {
            let (mut ds, mut con) = (Vec::new(), tran);
            loop {
                let mut t = TraLoi { chu: String::new(), khoi: Vec::new() };
                loop {
                    let d = doc_dong(&mut self.s).await?;
                    let d = String::from_utf8_lossy(&d);
                    t.chu.push_str(&d);
                    let khoi = d.strip_suffix('}').and_then(|d| d.rsplit_once('{')).and_then(|(_, n)| n.parse::<usize>().ok());
                    let Some(n) = khoi else { break };
                    if n > con {
                        return mang("máy chủ thư gửi quá nhiều dữ liệu");
                    }
                    con -= n;
                    let mut k = vec![0; n];
                    self.s.read_exact(&mut k).await.map_err(dut)?;
                    t.khoi.push(k);
                }
                if let Some(kq) = t.chu.strip_prefix(nhan).and_then(|k| k.strip_prefix(' ')) {
                    return Ok(if kq.starts_with("OK") { Ok(ds) } else { Err(loi_may(kq.as_bytes())) });
                }
                if t.chu.starts_with("* BYE") {
                    return mang("máy chủ thư ngắt kết nối");
                }
                if ds.len() >= 10_000 {
                    return mang("máy chủ thư gửi quá nhiều dữ liệu");
                }
                ds.push(t);
            }
        })
        .await
    }

    async fn goi(&mut self, lenh: &str, tran: usize) -> Kq<Result<Vec<TraLoi>, String>> {
        self.lenh += 1;
        let nhan = format!("a{}", self.lenh);
        han(async {
            self.s.write_all(format!("{nhan} {lenh}\r\n").as_bytes()).await.map_err(dut)?;
            self.s.flush().await.map_err(dut)
        })
        .await?;
        self.doc_het(&nhan, tran).await
    }

    /// `ghi` là có đánh dấu đã đọc; không thì mở kiểu chỉ xem.
    pub(super) async fn mo_hop_thu(&mut self, ghi: bool) -> Kq<HopThu> {
        let ds = match self.goi(if ghi { "SELECT INBOX" } else { "EXAMINE INBOX" }, 0).await? {
            Ok(ds) => ds,
            Err(e) => return mang(format!("không mở được hộp thư đến ({e})")),
        };
        let tim = |khoa: &str| ds.iter().find_map(|t| so_sau(&t.chu, khoa));
        let so_thu = ds.iter().find_map(|t| t.chu.strip_prefix("* ")?.strip_suffix(" EXISTS")?.parse().ok()).unwrap_or(0);
        let validity = tim("[UIDVALIDITY ").unwrap_or(0);
        let uid_toi = match tim("[UIDNEXT ") {
            Some(n) => n,
            None => self.tim("ALL").await?.last().map_or(1, |n| n + 1),
        };
        Ok(HopThu { so_thu, validity, uid_toi })
    }

    /// UID của các thư khớp điều kiện, tăng dần.
    pub(super) async fn tim(&mut self, dieu_kien: &str) -> Kq<Vec<u32>> {
        let ds = self.goi(&format!("UID SEARCH {dieu_kien}"), 0).await?.or_else(|e| mang(format!("máy chủ thư không cho tìm ({e})")))?;
        let mut ra: Vec<u32> = ds
            .iter()
            .filter_map(|t| t.chu.strip_prefix("* SEARCH"))
            .flat_map(|s| s.split_ascii_whitespace().filter_map(|n| n.parse().ok()))
            .collect();
        ra.sort_unstable();
        Ok(ra)
    }

    /// Nội dung một thư. `None`: thư không còn hoặc lớn quá `tran`. Máy chủ từ chối FETCH là lỗi mạng để thử lại:
    /// coi như thư lớn quá thì nơi gọi ghi dấu đã xử lý và thư lệnh bị bỏ vĩnh viễn dù lỗi chỉ tạm thời.
    pub(super) async fn doc_thu(&mut self, uid: u32, tran: usize) -> Kq<Option<Vec<u8>>> {
        let co = |ds: &[TraLoi]| ds.iter().find_map(|t| so_sau(&t.chu, "RFC822.SIZE "));
        let ds = self.goi(&format!("UID FETCH {uid} (RFC822.SIZE)"), 0).await?.map_err(|e| LoiThu::Mang(format!("máy chủ thư chưa cho đọc thư ({e})")))?;
        if co(&ds).is_none_or(|n| n as usize > tran) {
            return Ok(None);
        }
        let ds = self.goi(&format!("UID FETCH {uid} (BODY.PEEK[])"), tran + 1024).await?.map_err(|e| LoiThu::Mang(format!("máy chủ thư chưa cho đọc thư ({e})")))?;
        Ok(ds.into_iter().find_map(|t| t.khoi.into_iter().next()))
    }

    /// Trong các thư gần nhất, có mấy thư mang dấu `Authentication-Results`, trên tổng số đã xem.
    pub(super) async fn dem_dong_dau(&mut self, so_thu: u32) -> Kq<(usize, usize)> {
        if so_thu == 0 {
            return Ok((0, 0));
        }
        let lenh = format!("FETCH {}:{so_thu} (BODY.PEEK[HEADER.FIELDS (AUTHENTICATION-RESULTS)])", so_thu.saturating_sub(19).max(1));
        // Đo hỏng mà trả (0, 0) thì nơi gọi lưu «máy chủ không đóng dấu» và mọi thư lệnh sau đó bị bỏ qua.
        let ds = self.goi(&lenh, 1024 * 1024).await?.map_err(|e| LoiThu::Mang(format!("chưa đo được dấu xác thực người gửi ({e})")))?;
        let khoi: Vec<&Vec<u8>> = ds.iter().filter_map(|t| t.khoi.first()).collect();
        Ok((khoi.iter().filter(|k| !k.trim_ascii().is_empty()).count(), khoi.len()))
    }

    pub(super) async fn danh_dau_da_doc(&mut self, uid: u32) -> Kq<()> {
        // Máy chủ từ chối lệnh (NO/BAD) là lỗi để nơi gọi ghi log, không được nuốt mất.
        self.goi(&format!("UID STORE {uid} +FLAGS.SILENT (\\Seen)"), 0)
            .await?
            .map_err(|e| LoiThu::Mang(format!("máy chủ thư không cho đánh dấu đã đọc ({e})")))?;
        Ok(())
    }

    pub(super) async fn dong(mut self) {
        let _ = self.goi("LOGOUT", 0).await;
    }
}

// ───────────── SMTP ─────────────

pub(super) struct Smtp {
    s: Day,
}

/// Một câu trả lời SMTP: mã và các dòng.
async fn smtp_doc<S: tokio::io::AsyncBufRead + Unpin>(s: &mut S) -> Kq<(u16, String)> {
    let mut chu = String::new();
    for _ in 0..100 {
        let d = String::from_utf8_lossy(&doc_dong(s).await?).into_owned();
        let (ma, con) = (d.get(..3).and_then(|m| m.parse().ok()).unwrap_or(0), d.get(4..).unwrap_or(""));
        chu.push_str(con);
        chu.push('\n');
        if d.as_bytes().get(3) != Some(&b'-') {
            return Ok((ma, chu));
        }
    }
    mang("máy chủ gửi thư trả lời sai khuôn")
}

async fn smtp_goi<S: tokio::io::AsyncBufRead + tokio::io::AsyncWrite + Unpin>(s: &mut S, lenh: &str) -> Kq<(u16, String)> {
    han(async {
        s.write_all(lenh.as_bytes()).await.map_err(dut)?;
        s.write_all(b"\r\n").await.map_err(dut)?;
        s.flush().await.map_err(dut)?;
        smtp_doc(s).await
    })
    .await
}

fn can(kq: (u16, String), mong: u16, viec: &str) -> Kq<String> {
    if kq.0 == mong { Ok(kq.1) } else { mang(format!("máy chủ gửi thư từ chối {viec} ({} {})", kq.0, loi_may(kq.1.as_bytes()))) }
}

impl Smtp {
    /// `starttls`: cổng 587, nâng lên TLS trước khi nói bất cứ gì khác. Máy chủ không nâng được thì dừng, không gửi trần.
    pub(super) async fn mo(n: &NoiToi, starttls: bool, user: &str, mat_khau: &str) -> Kq<(Self, Option<VanTay>)> {
        let tcp = noi_tcp(n).await?;
        let chao = "EHLO web2api.localhost";
        let (mut s, vt) = if starttls {
            let mut t = BufStream::new(tcp);
            can(han(smtp_doc(&mut t)).await?, 220, "kết nối")?;
            can(smtp_goi(&mut t, chao).await?, 250, "lời chào")?;
            can(smtp_goi(&mut t, "STARTTLS").await?, 220, "nâng lên TLS")?;
            // `into_inner` bỏ mọi thứ đã nhận trước khi có TLS: chữ kẻ đứng giữa chèn vào không lọt sang phiên mã hoá.
            bat_tay(n, t.into_inner()).await?
        } else {
            let (mut s, vt) = bat_tay(n, tcp).await?;
            can(han(smtp_doc(&mut s)).await?, 220, "kết nối")?;
            (s, vt)
        };
        let kha_nang = can(smtp_goi(&mut s, chao).await?, 250, "lời chào")?.to_ascii_uppercase();
        let kieu: Vec<&str> = kha_nang.lines().filter_map(|l| l.strip_prefix("AUTH")).flat_map(str::split_ascii_whitespace).collect();
        let kq = if kieu.contains(&"PLAIN") || !kieu.contains(&"LOGIN") {
            smtp_goi(&mut s, &format!("AUTH PLAIN {}", STANDARD.encode(format!("\0{user}\0{mat_khau}")))).await?
        } else {
            let mut kq = smtp_goi(&mut s, "AUTH LOGIN").await?;
            for v in [user, mat_khau] {
                if kq.0 == 334 {
                    kq = smtp_goi(&mut s, &STANDARD.encode(v)).await?;
                }
            }
            kq
        };
        match kq.0 {
            235 => Ok((Self { s }, vt)),
            // 4xx là máy chủ đang bận, không phải sai mật khẩu.
            400..=499 => mang(format!("máy chủ gửi thư đang bận ({})", loi_may(kq.1.as_bytes()))),
            _ => Err(LoiThu::DangNhap(format!("máy chủ gửi thư từ chối đăng nhập ({} {})", kq.0, loi_may(kq.1.as_bytes())))),
        }
    }

    /// Địa chỉ đã được nơi gọi kiểm: chỉ ký tự thường, không khoảng trắng hay dấu ngoặc.
    pub(super) async fn gui(mut self, tu: &str, toi: &str, thu: &[u8]) -> Kq<()> {
        can(smtp_goi(&mut self.s, &format!("MAIL FROM:<{tu}>")).await?, 250, "người gửi")?;
        can(smtp_goi(&mut self.s, &format!("RCPT TO:<{toi}>")).await?, 250, "người nhận")?;
        can(smtp_goi(&mut self.s, "DATA").await?, 354, "nội dung")?;
        let mut than = Vec::with_capacity(thu.len() + 64);
        for d in thu.split_inclusive(|b| *b == b'\n') {
            // Dòng bắt đầu bằng dấu chấm phải gấp đôi, nếu không máy chủ tưởng là hết thư.
            if d.starts_with(b".") {
                than.push(b'.');
            }
            than.extend_from_slice(d);
        }
        if !than.ends_with(b"\r\n") {
            than.extend_from_slice(b"\r\n");
        }
        than.push(b'.');
        timeout(Duration::from_secs(120), self.s.write_all(&than)).await.map_err(|_| LoiThu::Mang("gửi nội dung quá lâu".into()))?.map_err(dut)?;
        can(smtp_goi(&mut self.s, "").await?, 250, "bức thư")?;
        let _ = smtp_goi(&mut self.s, "QUIT").await;
        Ok(())
    }
}
