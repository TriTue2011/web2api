#![forbid(unsafe_code)]
//! Màn hình trình duyệt từ xa: đổi vé, chuyển tiếp trang noVNC và WebSocket. Dịch vụ trình duyệt là GIẢ, nghe đúng cổng 6080 trên
//! một địa chỉ loopback riêng; máy chủ web2api chạy thật trên một cổng để thử được WebSocket.

use std::fs;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU8, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::extract::Request;
use axum::response::{IntoResponse, Response};
use axum::{Json, Router};
use futures_util::{SinkExt, StreamExt};
use may_chu::cau_hinh::CauHinh;
use may_chu::{AppState, tao_router};
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;

const KHOA_QT: &str = "khoa-quan-tri-gia-novnc-0001";

struct Tam(PathBuf);

impl Drop for Tam {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

type DaNhan = Arc<Mutex<Vec<String>>>;

async fn dich_vu(req: Request) -> Response {
    assert_eq!(req.uri().path(), "/v1/novnc/mat-khau/trang-thai");
    Json(json!({"ok": true, "da_dat": true})).into_response()
}

/// Nghe một cổng, trả dữ liệu thô cho từng kiểu yêu cầu như websockify thật.
async fn man_hinh(l: TcpListener, nhan: DaNhan) {
    while let Ok((mut s, _)) = l.accept().await {
        let nhan = nhan.clone();
        tokio::spawn(async move {
            let mut dau = vec![];
            let mut b = [0; 1];
            while !dau.ends_with(b"\r\n\r\n") {
                if s.read(&mut b).await.unwrap_or(0) == 0 {
                    return;
                }
                dau.push(b[0]);
            }
            let chu = String::from_utf8(dau).expect("đầu yêu cầu");
            nhan.lock().expect("khoá").push(chu.clone());
            let duong = chu.split(' ').nth(1).expect("đường").to_string();
            if duong == "/websockify" {
                let khoa = chu.lines().find_map(|l| l.to_ascii_lowercase().starts_with("sec-websocket-key:").then(|| l[18..].trim().to_string()));
                let nhan_lai = tokio_tungstenite::tungstenite::handshake::derive_accept_key(khoa.expect("khoá ws").as_bytes());
                let tra = format!(
                    "HTTP/1.1 101 Switching Protocols\r\nConnection: Upgrade\r\nUpgrade: websocket\r\nSec-WebSocket-Accept: {nhan_lai}\r\nSec-WebSocket-Protocol: binary\r\n\r\n"
                );
                s.write_all(tra.as_bytes()).await.expect("bắt tay");
                let vai = tokio_tungstenite::tungstenite::protocol::Role::Server;
                let mut ws = tokio_tungstenite::WebSocketStream::from_raw_socket(s, vai, None).await;
                ws.send(Message::binary(b"RFB 003.008\n".to_vec())).await.expect("gửi");
                while let Some(Ok(m)) = ws.next().await {
                    if m.is_binary() && ws.send(m).await.is_err() {
                        return;
                    }
                }
                return;
            }
            let (ma, them) = match duong.as_str() {
                "/chuyen" => ("302 Found", "Location: http://noi-khac.example/\r\n"),
                "/hoi-mk" => ("401 Unauthorized", "WWW-Authenticate: Basic\r\n"),
                _ => ("200 OK", "Set-Cookie: la=1\r\nContent-Security-Policy: default-src *\r\n"),
            };
            let tra = format!("HTTP/1.1 {ma}\r\nContent-Type: text/html\r\n{them}Content-Length: 5\r\nConnection: close\r\n\r\nnoVNC");
            let _ = s.write_all(tra.as_bytes()).await;
        });
    }
}

struct May {
    goc: String,
    http: reqwest::Client,
    nhan: DaNhan,
    _tam: Tam,
}

async fn dung() -> May {
    static DEM: AtomicU64 = AtomicU64::new(0);
    static IP: AtomicU8 = AtomicU8::new(2);
    let p = std::env::temp_dir().join(format!("w2a-novnc-{}-{}", std::process::id(), DEM.fetch_add(1, Ordering::Relaxed)));
    fs::create_dir_all(&p).expect("thư mục");
    // Mỗi bài một địa chỉ 127.0.0.x: cổng 6080 là cố định.
    let ip = format!("127.0.0.{}", IP.fetch_add(1, Ordering::Relaxed));
    let dv = TcpListener::bind(format!("{ip}:0")).await.expect("cổng dịch vụ");
    let dv_url = format!("http://{}", dv.local_addr().expect("địa chỉ"));
    tokio::spawn(async move { axum::serve(dv, Router::new().fallback(dich_vu)).await });
    let nhan = DaNhan::default();
    let mh = TcpListener::bind(format!("{ip}:6080")).await.expect("cổng 6080");
    tokio::spawn(man_hinh(mh, nhan.clone()));

    let dir = p.to_string_lossy().into_owned();
    let ch = CauHinh::tu_tra_cuu(|k| match k {
        "WEB2API_DATA" => Some(dir.clone()),
        "WEB2API_ADMIN_KEY" => Some(KHOA_QT.into()),
        "WEB2API_TEST_CHO_PHEP_LOOPBACK" => Some("1".into()),
        "WEB2API_MAY_DANG_NHAP_URL" => Some(dv_url.clone()),
        "WEB2API_MAY_DANG_NHAP_KEY" => Some("khoa-dich-vu-gia".into()),
        _ => None,
    });
    let app = tao_router(AppState::moi(ch).expect("AppState"));
    let l = TcpListener::bind("127.0.0.1:0").await.expect("cổng");
    let goc = format!("http://{}", l.local_addr().expect("địa chỉ"));
    tokio::spawn(async move { axum::serve(l, app.into_make_service_with_connect_info::<SocketAddr>()).await });
    let http = reqwest::Client::builder().redirect(reqwest::redirect::Policy::none()).no_proxy().build().expect("client");
    May { goc, http, nhan, _tam: Tam(p) }
}

impl May {
    async fn quan_tri(&self, duong: &str) -> Value {
        let r = self.http.post(format!("{}{duong}", self.goc)).bearer_auth(KHOA_QT).json(&json!({})).send().await.expect("gọi");
        assert_eq!(r.status(), 200, "{duong}");
        r.json().await.expect("json")
    }

    async fn ve(&self) -> String {
        self.quan_tri("/api/trinh-duyet/may-dang-nhap/xem").await["ve"].as_str().expect("vé").to_string()
    }

    async fn doi(&self, ve: &str, origin: Option<&str>) -> reqwest::Response {
        let mut y = self
            .http
            .post(format!("{}/novnc/dang-nhap", self.goc))
            .header("content-type", "application/x-www-form-urlencoded")
            .body(format!("ve={ve}"));
        if let Some(o) = origin {
            y = y.header("origin", o);
        }
        y.send().await.expect("gọi")
    }

    /// Đường gốc của một phiên vừa mở: `/novnc/s/<phiên>`.
    async fn phien(&self) -> String {
        let r = self.doi(&self.ve().await, Some(&self.goc)).await;
        assert_eq!(r.status(), 303);
        let toi = r.headers()["location"].to_str().expect("location").to_string();
        assert!(toi.ends_with("/vnc.html?autoconnect=1&resize=scale&path=websockify"), "{toi}");
        toi.split_once("/vnc.html").expect("vnc.html").0.to_string()
    }

    async fn lay(&self, duong: &str) -> reqwest::Response {
        self.http.get(format!("{}{duong}", self.goc)).send().await.expect("gọi")
    }

    async fn mo_ws(&self, phien: &str) -> tokio_tungstenite::WebSocketStream<TcpStream> {
        let mut y = format!("{}{phien}/websockify", self.goc.replace("http", "ws")).into_client_request().expect("yêu cầu");
        y.headers_mut().insert("origin", "null".parse().expect("origin"));
        y.headers_mut().insert("sec-websocket-protocol", "binary".parse().expect("giao thức"));
        let s = TcpStream::connect(self.goc.trim_start_matches("http://")).await.expect("nối");
        let (mut ws, r) = tokio_tungstenite::client_async(y, s).await.expect("bắt tay");
        assert_eq!(r.headers()["sec-websocket-protocol"], "binary");
        assert_eq!(ws.next().await.expect("tin").expect("tin").into_data().as_ref(), b"RFB 003.008\n");
        ws
    }
}

fn co_bao_ve(r: &reqwest::Response) {
    let h = r.headers();
    assert_eq!(h["content-security-policy"], "sandbox allow-scripts allow-forms allow-pointer-lock");
    assert_eq!(h["access-control-allow-origin"], "*");
    assert_eq!(h["x-content-type-options"], "nosniff");
    assert_eq!(h["cache-control"], "no-store");
    assert_eq!(h["x-frame-options"], "DENY");
}

#[tokio::test(flavor = "multi_thread")]
async fn ve_dung_mot_lan_va_phai_dung_origin() {
    let m = dung().await;
    let ve = m.ve().await;
    // Xem trang nút bao nhiêu lần vé vẫn còn.
    for _ in 0..2 {
        let r = m.lay(&format!("/novnc/dang-nhap?ve={ve}")).await;
        assert_eq!(r.status(), 200);
        assert_eq!(r.headers()["referrer-policy"], "same-origin");
        assert!(r.headers()["content-security-policy"].to_str().expect("csp").starts_with("default-src 'none'"));
        assert!(!r.text().await.expect("chữ").contains("<script"));
    }
    assert_eq!(m.lay("/novnc/dang-nhap?ve=%22%3E%3Cscript%3E").await.status(), 400);
    for o in [None, Some("null"), Some("http://la.example"), Some("http://127.0.0.1:1")] {
        assert_eq!(m.doi(&ve, o).await.status(), 403, "{o:?}");
    }
    assert_eq!(m.doi(&ve, Some(&m.goc)).await.status(), 303);
    let r = m.doi(&ve, Some(&m.goc)).await;
    assert_eq!(r.status(), 401);
    let lai = r.text().await.expect("chữ");
    let sai = m.doi(&"a".repeat(43), Some(&m.goc)).await;
    assert_eq!((sai.status().as_u16(), sai.text().await.expect("chữ")), (401, lai), "không được cho biết vé sai hay đã dùng");
}

#[tokio::test(flavor = "multi_thread")]
async fn than_doi_ve_co_tran_va_so_phien_co_tran() {
    let m = dung().await;
    let duong = format!("{}/novnc/dang-nhap", m.goc);
    let r = m.http.post(&duong).header("origin", &m.goc).json(&json!({"ve": "x"})).send().await.expect("gọi");
    assert_eq!(r.status(), 415);
    assert_eq!(m.doi(&"a".repeat(5000), Some(&m.goc)).await.status(), 413);

    let ho_so = m.quan_tri("/api/trinh-duyet/may-dang-nhap/xem").await["ho_so"].as_str().expect("hồ sơ").to_string();
    let xin = format!("/api/trinh-duyet/may-dang-nhap/{ho_so}/ve");
    for _ in 0..4 {
        let ve = m.quan_tri(&xin).await["ve"].as_str().expect("vé").to_string();
        assert_eq!(m.doi(&ve, Some(&m.goc)).await.status(), 303);
    }
    let ve = m.quan_tri(&xin).await["ve"].as_str().expect("vé").to_string();
    assert_eq!(m.doi(&ve, Some(&m.goc)).await.status(), 429);
}

#[tokio::test(flavor = "multi_thread")]
async fn trang_novnc_bi_cach_ly_va_khong_lot_bi_mat_hai_chieu() {
    let m = dung().await;
    let p = m.phien().await;
    let r = m
        .http
        .get(format!("{}{p}/app/ui.js?v=1", m.goc))
        .header("cookie", "phien=bi-mat")
        .bearer_auth("bi-mat")
        .header("origin", "null")
        .send()
        .await
        .expect("gọi");
    assert_eq!(r.status(), 200);
    co_bao_ve(&r);
    assert!(r.headers().get("set-cookie").is_none());
    assert_eq!(r.text().await.expect("chữ"), "noVNC");
    let gui = m.nhan.lock().expect("khoá").last().cloned().expect("yêu cầu");
    assert!(gui.starts_with("GET /app/ui.js?v=1 "), "{gui}");
    assert!(!gui.contains("bi-mat") && !gui.to_ascii_lowercase().contains("origin"), "{gui}");

    for (duong, ma) in [("chuyen", 502), ("hoi-mk", 502), ("a/%2e%2e/b", 400), ("a%5cb", 400), ("a//b", 400)] {
        // Gửi thô để client không tự rút gọn «..».
        let mut s = TcpStream::connect(m.goc.trim_start_matches("http://")).await.expect("nối");
        let y = format!("GET {p}/{duong} HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n");
        s.write_all(y.as_bytes()).await.expect("gửi");
        let mut tra = String::new();
        s.read_to_string(&mut tra).await.expect("đọc");
        assert!(tra.starts_with(&format!("HTTP/1.1 {ma} ")), "{duong}: {tra}");
        let thuong = tra.to_ascii_lowercase();
        assert!(thuong.contains("sandbox allow-scripts") && !thuong.contains("www-authenticate") && !thuong.contains("noi-khac"));
    }
    let r = m.http.post(format!("{}{p}/vnc.html", m.goc)).send().await.expect("gọi");
    assert_eq!((r.status().as_u16(), r.headers()["allow"].to_str().expect("allow")), (405, "GET, HEAD"));
    co_bao_ve(&r);
}

#[tokio::test(flavor = "multi_thread")]
async fn phien_gia_bi_tu_choi_va_van_bi_cach_ly() {
    let m = dung().await;
    let gia = "b".repeat(43);
    for d in [format!("/novnc/s/{gia}/vnc.html"), format!("/novnc/s/{gia}/websockify")] {
        let r = m.lay(&d).await;
        assert_eq!(r.status(), 401, "{d}");
        co_bao_ve(&r);
    }
    for d in ["/novnc", "/novnc/", "/novnc/khac", "/novnc/s/"] {
        let r = m.lay(d).await;
        assert_eq!(r.status(), 404, "{d}");
        co_bao_ve(&r);
    }
    assert!(m.nhan.lock().expect("khoá").is_empty(), "phiên giả không được chạm tới dịch vụ");
}

#[tokio::test(flavor = "multi_thread")]
async fn man_hinh_chay_hai_chieu_va_dut_ngay_khi_thu_hoi() {
    let m = dung().await;
    let p = m.phien().await;
    let mut ws = m.mo_ws(&p).await;
    let to = vec![7_u8; 300_000];
    ws.send(Message::binary(to.clone())).await.expect("gửi");
    assert_eq!(ws.next().await.expect("tin").expect("tin").into_data().as_ref(), to);

    let r = m.http.delete(format!("{}/api/trinh-duyet/phien", m.goc)).bearer_auth(KHOA_QT).send().await.expect("gọi");
    assert_eq!(r.status(), 200);
    let het = tokio::time::timeout(Duration::from_secs(5), ws.next()).await.expect("phải đứt");
    assert!(!matches!(het, Some(Ok(_))), "{het:?}");
    assert_eq!(m.lay(&format!("{p}/vnc.html")).await.status(), 401);

    // Mở màn hình mới thì màn hình của lượt xem trước cũng đứt.
    let mut cu = m.mo_ws(&m.phien().await).await;
    m.ve().await;
    let het = tokio::time::timeout(Duration::from_secs(5), cu.next()).await.expect("phải đứt");
    assert!(!matches!(het, Some(Ok(_))), "{het:?}");
}

