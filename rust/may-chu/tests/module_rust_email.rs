//! email bản Rust với máy chủ IMAP và SMTP giả, có TLS thật.

mod chung_module;
#[path = "chung_module/tls_gia.rs"]
mod tls_gia;

use std::sync::{Arc, Mutex};
use std::time::Duration;

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use chung_module::{Tam, khoa_khach, goi, qt};
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, BufStream};
use tokio::net::{TcpListener, TcpStream};
use tokio_rustls::TlsAcceptor;

const CAI: &str = "/api/modules/email/cai";
const MAT_KHAU: &str = "mk gia \"0001\" \\ đ";
const DAU: &str = "Authentication-Results: mx.vi-du.vn; dkim=pass header.d=cong-ty.vn; dmarc=pass header.from=cong-ty.vn\r\n";

#[derive(Default)]
struct Kho {
    /// (UID, đã đọc, nội dung)
    thu: Vec<(u32, bool, String)>,
    lenh: Vec<String>,
    da_gui: Vec<(String, String, String)>,
    mat_khau_nhan: usize,
    /// Ngắt kết nối khi FETCH thư này, như mất mạng giữa lượt hỏi.
    ngat_uid: Option<u32>,
    /// Trả `NO [UNAVAILABLE]` khi FETCH thư này; `tu_choi_than` thì chỉ từ chối lệnh lấy nội dung.
    tu_choi_uid: Option<u32>,
    tu_choi_than: bool,
    /// Trả `NO` cho lệnh FETCH đầu thư mẫu lúc cài.
    tu_choi_mau: bool,
    /// Trả `NO` cho lệnh đánh dấu đã đọc (UID STORE).
    tu_choi_store: bool,
    /// Chặn lần SELECT đầu tiên của vòng hỏi, không chặn EXAMINE lúc cài.
    chan_select: Option<(Arc<tokio::sync::Notify>, Arc<tokio::sync::Notify>)>,
    /// LOGIN bị trả `NO [UNAVAILABLE]` như dịch vụ xác thực tạm ngừng.
    dang_nhap_tam: bool,
}

#[derive(Clone)]
struct May {
    kho: Arc<Mutex<Kho>>,
    tls: Arc<Mutex<TlsAcceptor>>,
    imap: u16,
    smtp: u16,
}

trait Day: AsyncRead + AsyncWrite + Unpin + Send {}
impl<T: AsyncRead + AsyncWrite + Unpin + Send> Day for T {}

async fn dong<S: Day>(s: &mut BufStream<S>) -> Option<String> {
    let mut d = String::new();
    (s.read_line(&mut d).await.ok()? > 0).then(|| d.trim_end().to_string())
}

async fn noi<S: Day>(s: &mut BufStream<S>, c: &str) -> Option<()> {
    s.write_all(c.as_bytes()).await.ok()?;
    s.flush().await.ok()
}

async fn khoi<S: Day>(s: &mut BufStream<S>, d: &str) -> Option<String> {
    let n: usize = d.rsplit_once('{')?.1.trim_end_matches('}').parse().ok()?;
    noi(s, "+ moi\r\n").await?;
    let mut b = vec![0; n];
    s.read_exact(&mut b).await.ok()?;
    String::from_utf8(b).ok()
}

async fn imap<S: Day>(s: S, kho: Arc<Mutex<Kho>>) -> Option<()> {
    let mut s = BufStream::new(s);
    noi(&mut s, "* OK giả\r\n").await?;
    let d = dong(&mut s).await?;
    khoi(&mut s, &d).await?;
    let d = dong(&mut s).await?;
    let mk = khoi(&mut s, &d).await?;
    dong(&mut s).await?;
    kho.lock().unwrap().mat_khau_nhan += 1;
    if kho.lock().unwrap().dang_nhap_tam {
        return noi(&mut s, "a0 NO [UNAVAILABLE] tam ngung\r\n").await;
    }
    if mk != MAT_KHAU {
        return noi(&mut s, "a0 NO [AUTHENTICATIONFAILED] sai\r\n").await;
    }
    noi(&mut s, "* CAPABILITY IMAP4rev1\r\na0 OK xong\r\n").await?;
    while let Some(d) = dong(&mut s).await {
        let (nhan, lenh) = d.split_once(' ')?;
        if lenh.starts_with("SELECT") {
            let chan = kho.lock().unwrap().chan_select.take();
            if let Some((toi, tha)) = chan {
                toi.notify_one();
                tha.notified().await;
            }
        }
        let mut ra = String::new();
        let (mut ngat, mut tu_choi) = (false, false);
        {
            let mut k = kho.lock().unwrap();
            k.lenh.push(lenh.to_string());
            let so = |c: &str| c.split(|c: char| !c.is_ascii_digit()).find(|t| !t.is_empty()).and_then(|n| n.parse::<u32>().ok()).unwrap_or(0);
            if lenh.starts_with("SELECT") || lenh.starts_with("EXAMINE") {
                let toi = k.thu.last().map_or(1, |t| t.0 + 1);
                ra = format!("* {} EXISTS\r\n* OK [UIDVALIDITY 7] x\r\n* OK [UIDNEXT {toi}] x\r\n", k.thu.len());
            } else if let Some(c) = lenh.strip_prefix("UID SEARCH UID ") {
                // Như máy chủ thật: `n:*` luôn gồm thư cuối.
                let (n, cuoi) = (so(c), k.thu.last().map_or(0, |t| t.0));
                let ds: Vec<String> = k.thu.iter().filter(|t| !t.1 && (t.0 >= n || t.0 == cuoi)).map(|t| t.0.to_string()).collect();
                ra = format!("* SEARCH {}\r\n", ds.join(" "));
            } else if let Some(c) = lenh.strip_prefix("UID FETCH ") {
                ngat = k.ngat_uid == Some(so(c));
                tu_choi = k.tu_choi_uid == Some(so(c)) && (!k.tu_choi_than || !c.contains("SIZE"));
                let t = k.thu.iter().find(|t| t.0 == so(c));
                if let Some(t) = t {
                    ra = if c.contains("SIZE") {
                        format!("* 1 FETCH (UID {} RFC822.SIZE {})\r\n", t.0, if t.2.contains("LON") { 9_000_000 } else { t.2.len() })
                    } else {
                        format!("* 1 FETCH (UID {} BODY[] {{{}}}\r\n{})\r\n", t.0, t.2.len(), t.2)
                    };
                }
            } else if lenh.starts_with("FETCH ") {
                tu_choi = k.tu_choi_mau;
                for t in &k.thu {
                    let dau = if t.2.starts_with("Authentication-Results") { DAU } else { "" };
                    ra += &format!("* 1 FETCH (BODY[HEADER.FIELDS (AUTHENTICATION-RESULTS)] {{{}}}\r\n{dau}\r\n)\r\n", dau.len() + 2);
                }
            } else if let Some(c) = lenh.strip_prefix("UID STORE ") {
                tu_choi = k.tu_choi_store;
                if !tu_choi {
                    let n = so(c);
                    k.thu.iter_mut().filter(|t| t.0 == n).for_each(|t| t.1 = true);
                }
            }
        }
        if ngat {
            return None;
        }
        if tu_choi {
            noi(&mut s, &format!("{nhan} NO [UNAVAILABLE] tam thoi\r\n")).await?;
            continue;
        }
        noi(&mut s, &format!("{ra}{nhan} OK xong\r\n")).await?;
    }
    Some(())
}

async fn smtp(tcp: TcpStream, may: May) -> Option<()> {
    let tls = may.tls.lock().unwrap().clone();
    if may.smtp % 2 == 0 {
        return smtp_noi(tls.accept(tcp).await.ok()?, may.kho, true).await;
    }
    let mut s = BufStream::new(tcp);
    noi(&mut s, "220 giả\r\n").await?;
    dong(&mut s).await?;
    noi(&mut s, "250-giả\r\n250 STARTTLS\r\n").await?;
    assert_eq!(dong(&mut s).await?, "STARTTLS", "không được nói gì khác trước khi có TLS");
    noi(&mut s, "220 đi\r\n").await?;
    smtp_noi(tls.accept(s.into_inner()).await.ok()?, may.kho, false).await
}

async fn smtp_noi<S: Day>(s: S, kho: Arc<Mutex<Kho>>, chao: bool) -> Option<()> {
    let mut s = BufStream::new(s);
    if chao {
        noi(&mut s, "220 giả\r\n").await?;
    }
    let (mut tu, mut toi) = (String::new(), String::new());
    while let Some(d) = dong(&mut s).await {
        let tra = if d.starts_with("EHLO") {
            "250-giả\r\n250 AUTH LOGIN PLAIN"
        } else if let Some(m) = d.strip_prefix("AUTH PLAIN ") {
            kho.lock().unwrap().mat_khau_nhan += 1;
            let dung = STANDARD.decode(m).ok()? == format!("\0nha@vi-du.vn\0{MAT_KHAU}").as_bytes();
            if dung { "235 vào" } else { "535 5.7.8 sai" }
        } else if let Some(m) = d.strip_prefix("MAIL FROM:") {
            tu = m.to_string();
            "250 ok"
        } else if let Some(m) = d.strip_prefix("RCPT TO:") {
            toi = m.to_string();
            if m.contains("khong-co") { "550 không có hộp thư này" } else { "250 ok" }
        } else if d == "DATA" {
            noi(&mut s, "354 gửi đi\r\n").await?;
            let mut than = String::new();
            loop {
                let d = dong(&mut s).await?;
                if d == "." {
                    break;
                }
                than += d.strip_prefix('.').unwrap_or(&d);
                than += "\r\n";
            }
            kho.lock().unwrap().da_gui.push((tu.clone(), toi.clone(), than));
            "250 nhận"
        } else {
            "221 chào"
        };
        noi(&mut s, &format!("{tra}\r\n")).await?;
    }
    Some(())
}

async fn may(starttls: bool) -> May {
    let nghe_imap = TcpListener::bind("127.0.0.1:0").await.unwrap();
    // Hệ điều hành thường chỉ cấp cổng một loại chẵn hoặc lẻ, nên tự lấy cổng kế bên.
    let nghe_smtp = loop {
        let cong = TcpListener::bind("127.0.0.1:0").await.unwrap().local_addr().unwrap().port();
        if let Ok(n) = TcpListener::bind(("127.0.0.1", (cong & !1) | u16::from(starttls))).await {
            break n;
        }
    };
    let m = May {
        kho: Arc::default(),
        tls: Arc::new(Mutex::new(tls_gia::nhan_tls().0)),
        imap: nghe_imap.local_addr().unwrap().port(),
        smtp: nghe_smtp.local_addr().unwrap().port(),
    };
    let (a, b) = (m.clone(), m.clone());
    tokio::spawn(async move {
        while let Ok((s, _)) = nghe_imap.accept().await {
            let (tls, kho) = (a.tls.lock().unwrap().clone(), a.kho.clone());
            tokio::spawn(async move { imap(tls.accept(s).await.ok()?, kho).await });
        }
    });
    tokio::spawn(async move {
        while let Ok((s, _)) = nghe_smtp.accept().await {
            tokio::spawn(smtp(s, b.clone()));
        }
    });
    m
}

impl May {
    fn cau_hinh(&self, them: Value) -> Value {
        let mut h = json!({"id": "nha", "imap_host": "127.0.0.1", "imap_port": self.imap, "smtp_host": "127.0.0.1", "smtp_port": self.smtp,
            "user": "nha@vi-du.vn", "verify_ssl": false, "allowed_senders": ["sep@cong-ty.vn"], "poll_seconds": 20});
        for (k, v) in them.as_object().unwrap() {
            h[k] = v.clone();
        }
        json!({"cau_hinh": {"tai_khoan": json!([h]).to_string(), "mat_khau": [MAT_KHAU]}})
    }

    fn them_thu(&self, uid: u32, dau: &str, than: &str) {
        self.kho.lock().unwrap().thu.push((uid, false, format!("{dau}Subject: Viec nha\r\nMessage-ID: <{uid}@x>\r\n\r\n{than}\r\n")));
    }

    fn da_gui(&self) -> Vec<(String, String, String)> {
        std::mem::take(&mut self.kho.lock().unwrap().da_gui)
    }

    fn dat(&self, f: impl FnOnce(&mut Kho)) {
        f(&mut self.kho.lock().unwrap());
    }
}

/// Chờ tới khi điều kiện đúng, tối đa 10 giây.
async fn cho(mut dk: impl FnMut() -> bool) -> bool {
    for _ in 0..200 {
        if dk() {
            return true;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    false
}

fn than_thu(tho: &str) -> String {
    use mail_parser::MessageParser;
    MessageParser::default().parse(tho.as_bytes()).unwrap().body_text(0).unwrap().trim().to_string()
}

const SEP: &str = "From: Sep <sep@cong-ty.vn>\r\n";

fn cai_nhanh(m: &May) -> Value {
    let mut c = m.cau_hinh(json!({"poll_seconds": 1}));
    c["cau_hinh"]["poll_toi_thieu_giay"] = json!(1);
    c
}

fn dau(tam: &Tam) -> Option<u64> {
    serde_json::from_str::<Value>(&tam.doc("du_lieu/email/da_doc.json")).unwrap_or_default()["nha"]["uid"].as_u64()
}

/// Cài xong, mốc đã ghi tới thư 3, người gửi đã có vai: thư thêm sau đó là lệnh mới, vòng hỏi chạy mỗi giây.
async fn san_sang() -> (May, Tam, may_chu::AppState) {
    let m = may(false).await;
    for uid in 1..=3 {
        m.them_thu(uid, &format!("{DAU}{SEP}"), "may-la");
    }
    let tam = Tam::tao(&["email"]);
    let st = tam.trang_thai();
    assert_eq!(qt(&st, "POST", CAI, cai_nhanh(&m)).await.0, 200);
    assert!(cho(|| dau(&tam) == Some(3)).await, "lượt đầu chỉ ghi mốc");
    let vai = json!({"module": "email", "nguoi_id": "sep@cong-ty.vn", "vai": "quan_tri", "ten": "Sếp"});
    assert_eq!(qt(&st, "PUT", "/api/kenh-vao/nguoi", vai).await.0, 200);
    (m, tam, st)
}

#[tokio::test]
async fn gui_thu_qua_tls_va_starttls() {
    for starttls in [false, true] {
        let m = may(starttls).await;
        let tam = Tam::tao(&["email"]);
        let st = tam.trang_thai();
        let (ma, v) = qt(&st, "POST", CAI, m.cau_hinh(json!({}))).await;
        assert_eq!(ma, 200, "{v}");
        let gui = |nd: Value| { let st = st.clone(); async move { qt(&st, "POST", "/api/gui/email", json!({"noi_dung": nd})).await } };
        // Không nêu người nhận thì về chính hộp thư; dấu chấm đầu dòng phải tới nơi nguyên vẹn.
        let (ma, v) = gui(json!({"van_ban": "Báo động\n.dòng chấm\n."})).await;
        assert_eq!(ma, 200, "{v}");
        let ds = m.da_gui();
        assert_eq!((ds[0].0.as_str(), ds[0].1.as_str()), ("<nha@vi-du.vn>", "<nha@vi-du.vn>"));
        assert_eq!(than_thu(&ds[0].2).replace("\r\n", "\n"), "Báo động\n.dòng chấm\n.");
        assert!(ds[0].2.contains("Auto-Submitted: auto-generated"), "{}", ds[0].2);
        // Tiêu đề chèn đầu thư giả thì chỉ thành chữ.
        gui(json!({"van_ban": "a", "tieu_de": "x\r\nBcc: ke@gian.com", "nguoi_nhan": "ban@vi-du.vn"})).await;
        let ds = m.da_gui();
        assert!(ds.len() == 1 && !ds[0].2.lines().any(|d| d.starts_with("Bcc")), "{ds:?}");
        for sai in [json!({"van_ban": ""}), json!({"van_ban": "a", "nguoi_nhan": "a@b.vn>\r\nRCPT TO:<c@d.vn"}), json!({"van_ban": "a", "nguoi_nhan": "khong-co@b.vn"})] {
            let (ma, v) = gui(sai.clone()).await;
            assert!(ma >= 400, "{sai} {v}");
        }
        assert!(m.da_gui().is_empty());
    }
}

#[tokio::test]
async fn cai_kiem_that_va_khong_dua_mat_khau_cho_may_gia_mao() {
    let m = may(true).await;
    let tam = Tam::tao(&["email"]);
    let st = tam.trang_thai();
    let mut sai = m.cau_hinh(json!({}));
    sai["cau_hinh"]["mat_khau"] = json!(["sai-zzzz"]);
    let (ma, v) = qt(&st, "POST", CAI, sai).await;
    assert!(ma == 400 && v.to_string().contains("mật khẩu ứng dụng") && !v.to_string().contains("zzzz"), "{v}");
    let truoc = m.kho.lock().unwrap().mat_khau_nhan;
    // Chứng chỉ tự ký mà vẫn đòi nhà cấp chứng chỉ xác nhận: hỏng trước khi mật khẩu đi ra.
    assert_eq!(qt(&st, "POST", CAI, m.cau_hinh(json!({"verify_ssl": true}))).await.0, 400);
    assert_eq!(m.kho.lock().unwrap().mat_khau_nhan, truoc);
    for k in [json!({"imap_host": "169.254.169.254", "imap_port": 993}), json!({"smtp_host": "smtp.vi-du.vn", "smtp_port": 25}), json!({"user": "x"})] {
        assert_eq!(qt(&st, "POST", CAI, m.cau_hinh(k.clone())).await.0, 400, "{k}");
    }
    let truoc = m.kho.lock().unwrap().mat_khau_nhan;
    let mut thieu = m.cau_hinh(json!({}));
    thieu["cau_hinh"]["mat_khau"] = json!(["a", "b"]);
    assert_eq!(qt(&st, "POST", CAI, thieu).await.0, 400);
    assert_eq!(m.kho.lock().unwrap().mat_khau_nhan, truoc);

    assert_eq!(qt(&st, "POST", CAI, m.cau_hinh(json!({}))).await.0, 200);
    let truoc = m.kho.lock().unwrap().mat_khau_nhan;
    *m.tls.lock().unwrap() = tls_gia::nhan_tls().0;
    let (ma, v) = qt(&st, "POST", "/api/gui/email", json!({"noi_dung": {"van_ban": "a"}})).await;
    assert!(ma >= 400, "{v}");
    assert_eq!(m.kho.lock().unwrap().mat_khau_nhan, truoc, "chứng chỉ đổi thì mật khẩu không được đi ra");
    // Khách không gửi được, không cài được.
    let k = khoa_khach(&tam);
    assert_eq!(goi(&st, "POST", CAI, Some(&k), m.cau_hinh(json!({}))).await.0, 403);
    assert_eq!(goi(&st, "POST", CAI, None, m.cau_hinh(json!({}))).await.0, 401);
}

#[tokio::test]
async fn nhan_lenh_dung_nguoi_mot_lan_va_tra_loi_ve_nguoi_gui() {
    let m = may(false).await;
    let sep = "From: Sep <sep@cong-ty.vn>\r\n";
    for uid in 1..=3 {
        m.them_thu(uid, &format!("{DAU}{sep}"), "may-la");
    }
    let tam = Tam::tao(&["email"]);
    let st = tam.trang_thai();
    assert_eq!(qt(&st, "POST", CAI, m.cau_hinh(json!({}))).await.0, 200);
    let dau = || serde_json::from_str::<Value>(&tam.doc("du_lieu/email/da_doc.json")).unwrap_or_default()["nha"]["uid"].as_u64();
    assert_eq!(dau(), Some(3), "mốc ghi ngay lúc cài");
    // Mốc không còn cho biết vòng hỏi đầu đã xong: chờ đúng lệnh tìm thư của nó, kẻo thư thêm bên dưới rơi vào vòng sắp bị thay.
    assert!(cho(|| m.kho.lock().unwrap().lenh.iter().any(|l| l.contains("UID SEARCH"))).await, "vòng hỏi đầu chưa chạy");
    let vai = json!({"module": "email", "nguoi_id": "sep@cong-ty.vn", "vai": "quan_tri", "ten": "Sếp"});
    let (ma, v) = qt(&st, "PUT", "/api/kenh-vao/nguoi", vai).await;
    assert_eq!(ma, 200, "{v}");
    assert!(m.da_gui().is_empty(), "thư cũ chưa đọc không được chạy như lệnh");

    m.them_thu(4, "From: Sep <sep@cong-ty.vn>\r\n", "may-la");
    m.them_thu(5, &format!("{DAU}From: ke@gian.com\r\n"), "may-la");
    m.them_thu(6, &format!("{DAU}{sep}"), "may-la\r\n\r\n> LON");
    m.them_thu(7, &format!("{DAU}{sep}"), "may-la\r\n\r\nTrân trọng");
    // Lưu lại cấu hình thì vòng hỏi mới chạy ngay, khỏi chờ 20 giây; vòng cũ phải tự dừng. Vòng mới hỏi mỗi 1 giây (hạ sàn
    // `poll_toi_thieu_giay` xuống 1 cho máy giả) để phần «gỡ module thì thôi hỏi» ở cuối chỉ cần chờ vài nhịp.
    let mut cai_nhanh = m.cau_hinh(json!({"poll_seconds": 1}));
    cai_nhanh["cau_hinh"]["poll_toi_thieu_giay"] = json!(1);
    assert_eq!(qt(&st, "POST", CAI, cai_nhanh).await.0, 200);
    assert!(cho(|| dau() == Some(7)).await);
    let mut ds = Vec::new();
    assert!(cho(|| { ds.extend(m.da_gui()); !ds.is_empty() }).await, "không có trả lời");
    tokio::time::sleep(Duration::from_millis(500)).await;
    ds.extend(m.da_gui());
    assert_eq!(ds.len(), 1, "{ds:?}");
    assert_eq!(ds[0].1, "<sep@cong-ty.vn>");
    assert!(!than_thu(&ds[0].2).contains("Lệnh không hợp lệ"), "{}", ds[0].2);
    let doc: Vec<u32> = m.kho.lock().unwrap().thu.iter().filter(|t| t.1).map(|t| t.0).collect();
    assert_eq!(doc, [7], "chỉ thư đã chạy lệnh mới bị đánh dấu đã đọc");

    // Nhịp 1 giây phải có tác dụng thật (sàn 20 giây cũ sẽ không cho lệnh nào tới trong 10 giây này), kẻo phần «thôi hỏi» bên
    // dưới xanh giả vì chưa tới nhịp hỏi tiếp.
    let n0 = m.kho.lock().unwrap().lenh.len();
    assert!(cho(|| m.kho.lock().unwrap().lenh.len() > n0).await, "vòng hỏi không chạy lại sau 1 giây");
    // Gỡ module thì thôi hỏi thư. Lượt hỏi đang dở lúc gỡ cho chạy nốt (số lệnh đứng yên) rồi mới tính mốc.
    assert_eq!(qt(&st, "DELETE", "/api/modules/email", Value::Null).await.0, 200);
    let mut truoc = m.kho.lock().unwrap().lenh.len();
    for _ in 0..20 {
        tokio::time::sleep(Duration::from_millis(400)).await;
        let nay = m.kho.lock().unwrap().lenh.len();
        if nay == truoc {
            break;
        }
        truoc = nay;
    }
    tokio::time::sleep(Duration::from_millis(2500)).await;
    assert_eq!(m.kho.lock().unwrap().lenh.len(), truoc);
}

#[tokio::test]
async fn thu_toi_sau_khi_cai_khong_bi_luot_hoi_dau_bo_qua() {
    // Hộp nhận lệnh ngay từ lúc cài; thư mới tới trước khi vòng hỏi đầu đọc UIDNEXT.
    let m = may(false).await;
    let (toi, tha) = (Arc::new(tokio::sync::Notify::new()), Arc::new(tokio::sync::Notify::new()));
    m.dat(|k| k.chan_select = Some((toi.clone(), tha.clone())));
    for uid in 1..=3 {
        m.them_thu(uid, &format!("{DAU}{SEP}"), "may-la");
    }
    let tam = Tam::tao(&["email"]);
    let st = tam.trang_thai();
    let cai = cai_nhanh(&m);
    assert_eq!(qt(&st, "POST", CAI, cai).await.0, 200);
    assert_eq!(dau(&tam), Some(3), "mốc lúc cài phải được ghi ngay khi cài");
    tokio::time::timeout(Duration::from_secs(10), toi.notified()).await.expect("vòng hỏi đầu chưa mở hộp");
    m.them_thu(4, &format!("{DAU}{SEP}"), "may-la");
    let vai = json!({"module": "email", "nguoi_id": "sep@cong-ty.vn", "vai": "quan_tri", "ten": "Sếp"});
    assert_eq!(qt(&st, "PUT", "/api/kenh-vao/nguoi", vai).await.0, 200);
    tha.notify_one();
    assert!(cho(|| !m.kho.lock().unwrap().da_gui.is_empty()).await, "vòng hỏi đầu bỏ qua thư mới");
    assert_eq!(qt(&st, "POST", CAI, cai_nhanh(&m)).await.0, 200);
    let mut ds = Vec::new();
    assert!(cho(|| { ds.extend(m.da_gui()); dau(&tam) == Some(4) && !ds.is_empty() }).await, "thư tới sau khi cài bị bỏ qua");
    // Chờ qua vài nhịp hỏi nữa: thư mới chỉ được giao đúng một lần.
    tokio::time::sleep(Duration::from_millis(2500)).await;
    ds.extend(m.da_gui());
    assert_eq!(ds.len(), 1, "thư tới sau khi cài bị giao trùng: {ds:?}");
}

#[tokio::test]
async fn hop_chi_gui_khong_de_lai_moc_cho_hop_nhan_cung_ma() {
    let a = may(false).await;
    let b = may(false).await;
    a.them_thu(100, &format!("{DAU}{SEP}"), "may-la");
    for uid in 1..=3 {
        b.them_thu(uid, &format!("{DAU}{SEP}"), "may-la");
    }
    let tam = Tam::tao(&["email"]);
    let st = tam.trang_thai();
    assert_eq!(qt(&st, "POST", CAI, a.cau_hinh(json!({"allowed_senders": []}))).await.0, 200);
    assert!(a.kho.lock().unwrap().lenh.iter().any(|l| l.starts_with("EXAMINE")), "hộp chỉ gửi vẫn phải kiểm IMAP");
    assert_eq!(a.kho.lock().unwrap().mat_khau_nhan, 2, "phải kiểm cả IMAP và SMTP");
    // Hai máy cùng trả UIDVALIDITY 7, cùng mã «nha» nhưng UID của B thấp hơn A.
    assert_eq!(qt(&st, "POST", CAI, cai_nhanh(&b)).await.0, 200);
    assert!(cho(|| b.kho.lock().unwrap().lenh.iter().any(|l| l.starts_with("UID SEARCH"))).await);
    assert_eq!(dau(&tam), Some(3), "hộp B không được kế thừa mốc 100 của A");
    let vai = json!({"module": "email", "nguoi_id": "sep@cong-ty.vn", "vai": "quan_tri", "ten": "Sếp"});
    assert_eq!(qt(&st, "PUT", "/api/kenh-vao/nguoi", vai).await.0, 200);
    b.them_thu(4, &format!("{DAU}{SEP}"), "may-la");
    let mut ds = Vec::new();
    assert!(cho(|| { ds.extend(b.da_gui()); dau(&tam) == Some(4) && !ds.is_empty() }).await, "B bỏ qua thư mới có UID thấp hơn mốc của A");
    assert_eq!(ds.len(), 1);
    assert!(a.da_gui().is_empty());
}

#[tokio::test]
async fn store_bi_tu_choi_van_giao_lenh_mot_lan() {
    #[derive(Clone, Default)]
    struct NhatKy(Arc<Mutex<Vec<u8>>>);

    impl std::io::Write for NhatKy {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(buf);
            Ok(buf.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    let nhat_ky = NhatKy::default();
    let ghi = nhat_ky.clone();
    let theo_doi = tracing_subscriber::fmt()
        .with_ansi(false)
        .without_time()
        .with_max_level(tracing::Level::WARN)
        .with_writer(move || ghi.clone())
        .finish();
    let _giu = tracing::subscriber::set_default(theo_doi);
    let (m, tam, _st) = san_sang().await;
    m.dat(|k| k.tu_choi_store = true);
    m.them_thu(4, &format!("{DAU}{SEP}"), "may-la");
    let mut ds = Vec::new();
    assert!(cho(|| { ds.extend(m.da_gui()); dau(&tam) == Some(4) && !ds.is_empty() }).await, "STORE bị từ chối mà lệnh không được giao");
    // Đã thử đánh dấu (lệnh STORE có trong vết máy giả, nơi gọi ghi log khi hỏng) nhưng thư vẫn chưa đọc.
    assert!(m.kho.lock().unwrap().lenh.iter().any(|l| l.starts_with("UID STORE 4")), "chưa hề thử đánh dấu đã đọc");
    assert!(!m.kho.lock().unwrap().thu.iter().find(|t| t.0 == 4).unwrap().1, "thư bị coi là đã đọc dù STORE bị từ chối");
    let log = String::from_utf8_lossy(&nhat_ky.0.lock().unwrap()).into_owned();
    assert!(log.lines().any(|d| d.contains("WARN") && d.contains("email: không đánh dấu được thư đã đọc")
        && d.contains("uid=4") && d.contains("NO [UNAVAILABLE]")), "thiếu cảnh báo STORE bị từ chối: {log}");
    tokio::time::sleep(Duration::from_millis(2500)).await;
    ds.extend(m.da_gui());
    assert_eq!(ds.len(), 1, "lệnh bị giao trùng khi STORE bị từ chối: {ds:?}");
}

#[tokio::test]
async fn mat_mang_giua_luot_khong_mat_lenh_da_ghi_dau() {
    let (m, tam, _st) = san_sang().await;
    m.dat(|k| k.ngat_uid = Some(5));
    m.them_thu(4, &format!("{DAU}{SEP}"), "may-la");
    m.them_thu(5, &format!("{DAU}{SEP}"), "may-la");
    // Thư 4 đã ghi dấu rồi mới mất mạng ở thư 5: lệnh 4 vẫn phải được giao và trả lời.
    let mut ds = Vec::new();
    assert!(cho(|| { ds.extend(m.da_gui()); dau(&tam) == Some(4) && !ds.is_empty() }).await, "lệnh 4 bị mất khi mất mạng ở thư 5");
    m.dat(|k| k.ngat_uid = None);
    assert!(cho(|| { ds.extend(m.da_gui()); dau(&tam) == Some(5) && ds.len() >= 2 }).await, "thư 5 không được thử lại");
    tokio::time::sleep(Duration::from_millis(500)).await;
    ds.extend(m.da_gui());
    assert_eq!(ds.len(), 2, "{ds:?}");
}

#[tokio::test]
async fn fetch_bi_tu_choi_tam_thoi_thi_thu_lai_khong_bo_thu() {
    let (m, tam, _st) = san_sang().await;
    // Từ chối ngay lệnh hỏi cỡ thư.
    m.dat(|k| k.tu_choi_uid = Some(4));
    m.them_thu(4, &format!("{DAU}{SEP}"), "may-la");
    assert!(cho(|| m.kho.lock().unwrap().lenh.iter().any(|l| l.starts_with("UID FETCH 4"))).await);
    tokio::time::sleep(Duration::from_millis(1500)).await;
    assert_eq!(dau(&tam), Some(3), "thư bị ghi dấu đã xử lý dù máy chủ chỉ từ chối tạm thời");
    assert!(m.da_gui().is_empty());
    m.dat(|k| k.tu_choi_uid = None);
    let mut ds = Vec::new();
    assert!(cho(|| { ds.extend(m.da_gui()); dau(&tam) == Some(4) && !ds.is_empty() }).await, "thư 4 không được thử lại");
    // Từ chối lệnh lấy nội dung cũng vậy.
    m.dat(|k| {
        k.tu_choi_uid = Some(5);
        k.tu_choi_than = true;
    });
    m.them_thu(5, &format!("{DAU}{SEP}"), "may-la");
    assert!(cho(|| m.kho.lock().unwrap().lenh.iter().any(|l| l.starts_with("UID FETCH 5 (BODY"))).await);
    tokio::time::sleep(Duration::from_millis(1500)).await;
    assert_eq!(dau(&tam), Some(4), "thư bị ghi dấu đã xử lý dù chưa lấy được nội dung");
    m.dat(|k| {
        k.tu_choi_uid = None;
        k.tu_choi_than = false;
    });
    assert!(cho(|| { ds.extend(m.da_gui()); dau(&tam) == Some(5) && ds.len() >= 2 }).await, "thư 5 không được thử lại");
}

#[tokio::test]
async fn do_dong_dau_hong_thi_khong_luu_cau_hinh() {
    let (m, tam, st) = san_sang().await;
    m.dat(|k| k.tu_choi_mau = true);
    let (ma, v) = qt(&st, "POST", CAI, cai_nhanh(&m)).await;
    assert_eq!(ma, 400, "đo dấu xác thực hỏng mà vẫn lưu cấu hình: {v}");
    m.dat(|k| k.tu_choi_mau = false);
    // Kết quả đo cũ (máy chủ có đóng dấu) phải còn nguyên: thư lệnh tiếp theo vẫn được nhận.
    m.them_thu(4, &format!("{DAU}{SEP}"), "may-la");
    let mut ds = Vec::new();
    assert!(cho(|| { ds.extend(m.da_gui()); dau(&tam) == Some(4) && !ds.is_empty() }).await, "thư lệnh bị bỏ vì kết quả đo cũ bị ghi đè");
}

#[tokio::test]
async fn dang_nhap_tam_ngung_khong_tinh_sai_mat_khau() {
    let m = may(false).await;
    let tam = Tam::tao(&["email"]);
    let st = tam.trang_thai();
    m.dat(|k| k.dang_nhap_tam = true);
    let (ma, v) = qt(&st, "POST", CAI, m.cau_hinh(json!({}))).await;
    assert!(ma == 400 && v.to_string().contains("tạm ngừng") && !v.to_string().contains("mật khẩu ứng dụng"), "{v}");
    m.dat(|k| k.dang_nhap_tam = false);
    assert_eq!(qt(&st, "POST", CAI, m.cau_hinh(json!({}))).await.0, 200);
}
