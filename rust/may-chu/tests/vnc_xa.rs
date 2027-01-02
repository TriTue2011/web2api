#![forbid(unsafe_code)]
//! Module `vnc-xa`: hồ sơ trình duyệt, màn hình có mật khẩu riêng từng lượt, cookie sang module và nhận hồ sơ làm tài khoản.
//! Dịch vụ trình duyệt, màn hình và claude.ai đều là GIẢ trên loopback.

mod chung_module;

use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};

use axum::Json;
use axum::body::Bytes;
use axum::extract::State;
use axum::http::{HeaderMap, Method, StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use axum::routing::Router;
use base64::Engine as _;
use chung_module::{KHOA_QT, Tam, goi, khoa_khach, qt};
use futures_util::StreamExt;
use may_chu::{AppState, tao_router};
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio_tungstenite::tungstenite::client::IntoClientRequest;

const KHOA_DV: &str = "khoa-dich-vu-gia-trinh-duyet-0001";
const MAT_KHAU: &str = "matkhaumanhinhgia0001";
const HS: &str = "aaaaaaaaaaaaaaaaaaaaaaaa";
const HS_CU: &str = "bbbbbbbbbbbbbbbbbbbbbbbb";
const GOC: &str = "/api/trinh-duyet/vnc-xa";

#[derive(Default)]
struct Kho {
    ho_so: Vec<Value>,
    /// `hồ sơ|miền` → cookie
    cookie: HashMap<String, String>,
    dich: String,
    /// Bắt đường này trả mã và câu lỗi cho trước.
    loi: Option<(&'static str, u16, &'static str)>,
    goi: Vec<(String, Value)>,
}
type Dv = Arc<Mutex<Kho>>;

async fn dich_vu(State(dv): State<Dv>, m: Method, uri: Uri, h: HeaderMap, b: Bytes) -> Response {
    let loi = |ma: u16, c: &str| (StatusCode::from_u16(ma).expect("mã"), Json(json!({"detail": c}))).into_response();
    if h.get("authorization").and_then(|v| v.to_str().ok()) != Some(&format!("Bearer {KHOA_DV}")) {
        return loi(401, "Khoá không đúng.");
    }
    let than: Value = serde_json::from_slice(&b).unwrap_or(Value::Null);
    let duong = uri.path().to_string();
    let mut k = dv.lock().expect("khoá");
    k.goi.push((format!("{m} {uri}"), than.clone()));
    if let Some((d, ma, c)) = k.loi
        && duong.ends_with(d)
    {
        return loi(ma, c);
    }
    let doan: Vec<&str> = duong.trim_start_matches('/').split('/').collect();
    match (m.as_str(), doan.as_slice()) {
        ("GET", ["ho-so"]) => Json(Value::Array(k.ho_so.clone())).into_response(),
        ("POST", ["ho-so"]) => {
            k.ho_so.push(json!({"ho_so": HS, "ten": than["ten"], "loai": than["loai"], "dang_mo": false, "bi_mat": MAT_KHAU}));
            Json(json!({"ho_so": HS, "ten": than["ten"]})).into_response()
        }
        ("POST", ["ho-so", "mo"]) => {
            let dich = k.dich.clone();
            if let Some(h) = k.ho_so.iter_mut().find(|h| h["ho_so"] == than["ho_so"]) {
                h["dang_mo"] = json!(true);
            }
            Json(json!({"ho_so": than["ho_so"], "loai": than["loai"], "dich": dich})).into_response()
        }
        ("POST", ["ho-so", id, "dong"]) => {
            if let Some(h) = k.ho_so.iter_mut().find(|h| h["ho_so"] == *id) {
                h["dang_mo"] = json!(false);
            }
            Json(json!({"ok": true})).into_response()
        }
        ("GET", ["ho-so", id, "cookie"]) => {
            if k.ho_so.iter().any(|h| h["ho_so"] == *id && h["dang_mo"] == true) {
                return loi(409, "Hồ sơ đang mở — đóng (giữ phiên) rồi lấy cookie.");
            }
            let c = k.cookie.get(&format!("{id}|{}", uri.query().unwrap_or("").trim_start_matches("mien="))).cloned().unwrap_or_default();
            Json(json!({"so_cookie": c.split("; ").count(), "cookie": c})).into_response()
        }
        _ => loi(404, "Không có đường này."),
    }
}

/// Màn hình noVNC đòi đúng tài khoản của lượt mở, giống websockify thật chạy với `--auth-plugin BasicHTTPAuth`.
async fn man_hinh() -> String {
    let l = TcpListener::bind("127.0.0.1:0").await.expect("cổng");
    let dc = l.local_addr().expect("địa chỉ").to_string();
    let dung = format!("Basic {}", base64::engine::general_purpose::STANDARD.encode(format!("w2a:{MAT_KHAU}")));
    tokio::spawn(async move {
        while let Ok((mut s, _)) = l.accept().await {
            let dung = dung.clone();
            tokio::spawn(async move {
                let (mut dau, mut b) = (vec![], [0; 1]);
                while !dau.ends_with(b"\r\n\r\n") {
                    if s.read(&mut b).await.unwrap_or(0) == 0 {
                        return;
                    }
                    dau.push(b[0]);
                }
                let chu = String::from_utf8(dau).expect("đầu yêu cầu");
                let lay = |t: &str| chu.lines().find_map(|l| l.split_once(": ").filter(|(k, _)| k.eq_ignore_ascii_case(t)).map(|x| x.1.to_string()));
                if lay("authorization").as_deref() != Some(&dung) {
                    let _ = s.write_all(b"HTTP/1.1 401 Unauthorized\r\nWWW-Authenticate: Basic\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").await;
                    return;
                }
                if chu.starts_with("GET /websockify") {
                    let ma = tokio_tungstenite::tungstenite::handshake::derive_accept_key(lay("sec-websocket-key").expect("khoá ws").as_bytes());
                    let tra = format!("HTTP/1.1 101 Switching Protocols\r\nConnection: Upgrade\r\nUpgrade: websocket\r\nSec-WebSocket-Accept: {ma}\r\nSec-WebSocket-Protocol: binary\r\n\r\n");
                    s.write_all(tra.as_bytes()).await.expect("bắt tay");
                    let mut ws = tokio_tungstenite::WebSocketStream::from_raw_socket(s, tokio_tungstenite::tungstenite::protocol::Role::Server, None).await;
                    while let Some(Ok(_)) = ws.next().await {}
                    return;
                }
                let _ = s.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: 5\r\nConnection: close\r\n\r\nnoVNC").await;
            });
        }
    });
    format!("http://w2a:{MAT_KHAU}@{dc}")
}

async fn nghe(app: Router) -> String {
    let l = TcpListener::bind("127.0.0.1:0").await.expect("cổng");
    let goc = format!("http://{}", l.local_addr().expect("địa chỉ"));
    tokio::spawn(async move { axum::serve(l, app.into_make_service_with_connect_info::<SocketAddr>()).await });
    goc
}

struct May {
    tam: Tam,
    st: AppState,
    dv: Dv,
    goc: String,
    http: reqwest::Client,
}

async fn claude_gia(h: HeaderMap) -> Response {
    if h.get("cookie").and_then(|c| c.to_str().ok()) == Some("sessionKey=sk-that") {
        return Json(json!([{"uuid": "cccc-3", "capabilities": ["chat"]}])).into_response();
    }
    (StatusCode::FORBIDDEN, Json(json!({"error": {"details": {"error_code": "account_session_invalid"}}}))).into_response()
}

async fn dung() -> May {
    let dv = Dv::default();
    dv.lock().expect("khoá").dich = man_hinh().await;
    let url = nghe(Router::new().fallback(dich_vu).with_state(dv.clone())).await;
    let claude = nghe(Router::new().fallback(claude_gia)).await;
    let tam = Tam::tao(&["vnc-xa", "claude-web"]);
    tam.ghi("modules.json", &json!({"modules": [{"id": "claude-web", "cau_hinh_cong_khai": {"base_url": claude}}]}));
    let st = tam.trang_thai();
    let (ma, v) = qt(&st, "POST", "/api/modules/vnc-xa/cai", json!({"cau_hinh": {"dich_vu_url": url, "khoa_dich_vu": KHOA_DV}})).await;
    assert_eq!(ma, 200, "{v}");
    let goc = nghe(tao_router(st.clone())).await;
    let http = reqwest::Client::builder().redirect(reqwest::redirect::Policy::none()).no_proxy().build().expect("client");
    May { tam, st, dv, goc, http }
}

impl May {
    fn co_ho_so(&self, id: &str, loai: &str, dang_mo: bool) {
        self.dv.lock().expect("khoá").ho_so.push(json!({"ho_so": id, "ten": "x", "loai": loai, "dang_mo": dang_mo}));
    }

    async fn qt(&self, pt: &str, duong: &str, than: Value) -> (u16, Value) {
        let (ma, v) = qt(&self.st, pt, duong, than).await;
        let chu = v.to_string();
        assert!(!chu.contains(MAT_KHAU) && !chu.contains(KHOA_DV) && !chu.contains("sk-"), "lọt bí mật ở {duong}: {chu}");
        (ma, v)
    }

    /// Đổi vé lấy phiên xem: `/novnc/s/<phiên>`.
    async fn phien(&self, ve: &str) -> String {
        let r = self
            .http
            .post(format!("{}/novnc/dang-nhap", self.goc))
            .header("content-type", "application/x-www-form-urlencoded")
            .header("origin", &self.goc)
            .body(format!("ve={ve}"))
            .send()
            .await
            .expect("gọi");
        assert_eq!(r.status(), 303);
        r.headers()["location"].to_str().expect("location").split_once("/vnc.html").expect("vnc.html").0.to_string()
    }

    async fn trang(&self, phien: &str) -> u16 {
        self.http.get(format!("{}{phien}/vnc.html", self.goc)).send().await.expect("gọi").status().as_u16()
    }

    async fn mo(&self, than: Value) -> String {
        let (ma, v) = self.qt("POST", &format!("{GOC}/mo"), than).await;
        assert_eq!(ma, 200, "{v}");
        let ve = v["ve"].as_str().expect("vé").to_string();
        assert_eq!(v["url"], format!("/novnc/dang-nhap?ve={ve}"));
        ve
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn tao_mo_xem_dong_tron_vong() {
    let m = dung().await;
    let (_, tn) = m.qt("GET", "/api/tinh-nang", json!({})).await;
    let vnc = tn["modules"].as_array().expect("mảng").iter().find(|x| x["id"] == "vnc-xa").expect("có module").clone();
    assert!(vnc["da_lien_ket"] == true && vnc["cung_cap"].as_array().expect("mảng").contains(&json!("trinh_duyet")), "{vnc}");

    assert_eq!(m.qt("POST", GOC, json!({"ten": "Việc nhà"})).await, (200, json!({"ho_so": HS, "ten": "Việc nhà"})));
    let (_, ds) = m.qt("GET", GOC, json!({})).await;
    assert_eq!(ds, json!([{"ho_so": HS, "ten": "Việc nhà", "loai": "firefox", "dang_mo": false}]));

    let ve = m.mo(json!({"ho_so": HS, "url": "https://claude.ai/"})).await;
    let mo = m.dv.lock().expect("khoá").goi.last().cloned().expect("có gọi");
    assert_eq!(mo, ("POST /ho-so/mo".into(), json!({"ho_so": HS, "loai": "firefox", "url": "https://claude.ai/"})));
    let p = m.phien(&ve).await;
    assert_eq!(m.trang(&p).await, 200, "màn hình đòi tài khoản riêng của lượt mở");
    let mut y = format!("{}{p}/websockify", m.goc.replace("http", "ws")).into_client_request().expect("yêu cầu");
    y.headers_mut().insert("origin", "null".parse().expect("origin"));
    y.headers_mut().insert("sec-websocket-protocol", "binary".parse().expect("giao thức"));
    let s = TcpStream::connect(m.goc.trim_start_matches("http://")).await.expect("nối");
    let (mut ws, _) = tokio_tungstenite::client_async(y, s).await.expect("bắt tay qua màn hình có mật khẩu");

    // Nút «Đăng nhập tay» mở rồi xin vé riêng.
    let (ma, v) = m.qt("POST", &format!("{GOC}/{HS}/ve"), json!({})).await;
    assert_eq!(ma, 200, "{v}");

    // Mở lại mà màn hình nằm ở nơi khác: phiên cũ không được nhảy theo.
    m.dv.lock().expect("khoá").dich = man_hinh().await;
    let ve = m.mo(json!({"ho_so": HS})).await;
    assert_eq!(m.trang(&p).await, 401);
    let het = tokio::time::timeout(std::time::Duration::from_secs(5), ws.next()).await.expect("phải đứt");
    assert!(!matches!(het, Some(Ok(_))), "{het:?}");
    let p = m.phien(&ve).await;
    assert_eq!(m.trang(&p).await, 200);

    assert_eq!(m.qt("POST", &format!("{GOC}/{HS}/dong"), json!({"giu_phien": true})).await, (200, json!({"ok": true, "da_thu_hoi": true})));
    assert_eq!(m.trang(&p).await, 401);
    assert_eq!(m.qt("POST", &format!("{GOC}/{HS}/ve"), json!({})).await.0, 404, "đã đóng thì hết vé");
    let nhat_ky: String = std::fs::read_dir(m.tam.duong("nhat_ky"))
        .expect("có nhật ký")
        .map(|t| std::fs::read_to_string(t.expect("tệp").path()).expect("đọc"))
        .collect();
    assert!(nhat_ky.contains("Mở hồ sơ trình duyệt") && !nhat_ky.contains(MAT_KHAU), "{nhat_ky}");

    // Cài lại hay gỡ module: màn hình mở qua bản cũ đứt ngay.
    for (pt, d) in [("POST", "cai"), ("DELETE", "khoa")] {
        let ve = m.mo(json!({"ho_so": HS})).await;
        let (p, ve) = (m.phien(&ve).await, m.qt("POST", &format!("{GOC}/{HS}/ve"), json!({})).await.1["ve"].clone());
        assert_eq!(m.trang(&p).await, 200);
        let (ma, v) = m.qt(pt, &format!("/api/modules/vnc-xa/{d}"), json!({"cau_hinh": {}})).await;
        assert_eq!(ma, 200, "{v}");
        assert_eq!(m.trang(&p).await, 401, "{d}");
        let r = m.http.post(format!("{}/novnc/dang-nhap", m.goc)).header("origin", &m.goc)
            .header("content-type", "application/x-www-form-urlencoded").body(format!("ve={}", ve.as_str().expect("vé"))).send().await.expect("gọi");
        assert_eq!(r.status(), 401, "vé xin trước cũng hết giá trị");
    }
    assert_eq!(m.qt("GET", GOC, json!({})).await.0, 404);
}

#[tokio::test(flavor = "multi_thread")]
async fn ho_so_co_san_duoc_mo_dung_loai_trinh_duyet() {
    let m = dung().await;
    m.co_ho_so(HS_CU, "chromium", false);
    m.mo(json!({"ho_so": HS_CU})).await;
    assert_eq!(m.dv.lock().expect("khoá").goi.last().expect("có gọi").1["loai"], "chromium");
}

#[tokio::test(flavor = "multi_thread")]
async fn khong_khoa_khoa_khach_va_doi_ho_so_deu_bi_chan() {
    let m = dung().await;
    let khach = khoa_khach(&m.tam);
    m.co_ho_so(HS, "firefox", false);
    m.mo(json!({"ho_so": HS})).await;
    let truoc = m.dv.lock().expect("khoá").goi.len();
    for (pt, duong) in [
        ("GET", GOC.to_string()),
        ("POST", GOC.to_string()),
        ("POST", format!("{GOC}/mo")),
        ("POST", format!("{GOC}/{HS}/ve")),
        ("POST", format!("{GOC}/{HS}/dong")),
        ("POST", format!("{GOC}/{HS}/cookie-sang-module")),
        ("POST", "/api/danh-tinh/nhan-ho-so".to_string()),
    ] {
        let than = json!({"ten": "x", "ho_so": HS, "email": "a@example.invalid", "module_dich": "claude-web", "truong": "cookies"});
        assert_eq!(goi(&m.st, pt, &duong, None, than.clone()).await.0, 401, "{pt} {duong}");
        assert_eq!(goi(&m.st, pt, &duong, Some(&khach), than).await.0, 403, "{pt} {duong}");
    }
    assert_eq!(m.dv.lock().expect("khoá").goi.len(), truoc, "bị chặn thì không được chạm tới dịch vụ");
    assert_eq!(m.trang(&m.phien(&m.mo(json!({"ho_so": HS})).await).await).await, 200, "lượt gọi bị chặn không đóng được hồ sơ");

    // Cùng mã hồ sơ nhưng qua module khác, hoặc hồ sơ chưa mở: không có vé.
    for d in [format!("/api/trinh-duyet/may-dang-nhap/{HS}/ve"), format!("/api/trinh-duyet/claude-web/{HS}/ve"), format!("{GOC}/{HS_CU}/ve")] {
        assert_eq!(m.qt("POST", &d, json!({})).await.0, 404, "{d}");
    }
    assert_eq!(m.qt("POST", &format!("{GOC}/..%2F..%2Fetc/dong"), json!({})).await.0, 400);
}

#[tokio::test(flavor = "multi_thread")]
async fn dich_vu_loi_hoac_tra_dia_chi_la() {
    let m = dung().await;
    m.co_ho_so(HS, "firefox", false);
    let ve = m.mo(json!({"ho_so": HS})).await;
    let p = m.phien(&ve).await;
    m.dv.lock().expect("khoá").loi = Some(("/dong", 500, "hỏng"));
    let (ma, v) = m.qt("POST", &format!("{GOC}/{HS}/dong"), json!({})).await;
    assert_eq!((ma, &v["da_thu_hoi"]), (502, &json!(true)), "{v}");
    assert_eq!(m.trang(&p).await, 401, "dịch vụ lỗi thì quyền xem vẫn bị cắt");

    m.dv.lock().expect("khoá").loi = Some(("/mo", 429, "Đã đạt trần 3 hồ sơ mở đồng thời."));
    let (ma, v) = m.qt("POST", &format!("{GOC}/mo"), json!({"ho_so": HS})).await;
    assert_eq!((ma, &v["error"]["message"]), (429, &json!("Đã đạt trần 3 hồ sơ mở đồng thời.")));

    m.dv.lock().expect("khoá").loi = None;
    for dich in ["http://w2a:x@93.184.216.34:80", "http://w2a:x@169.254.169.254", "file:///etc/passwd", "http://w2a:x@127.0.0.1:9/khac", "http://w2a:%0d%0a@127.0.0.1:9", "hỏng"] {
        m.dv.lock().expect("khoá").dich = dich.into();
        assert_eq!(m.qt("POST", &format!("{GOC}/mo"), json!({"ho_so": HS})).await.0, 502, "{dich}");
        assert_eq!(m.qt("POST", &format!("{GOC}/{HS}/ve"), json!({})).await.0, 404, "{dich}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn cookie_sang_module_phai_dung_duoc_moi_bao_xong() {
    let m = dung().await;
    m.co_ho_so(HS, "firefox", false);
    let duong = format!("{GOC}/{HS}/cookie-sang-module");
    let than = json!({"mien": "claude.ai", "module_dich": "claude-web", "truong": "cookies"});
    let dat = |c: &str| m.dv.lock().expect("khoá").cookie.insert(format!("{HS}|claude.ai"), c.to_string());
    let kho = || m.tam.doc("bi_mat/claude-web.json");

    let (ma, v) = m.qt("POST", &duong, than.clone()).await;
    assert!(ma == 404 && v["error"]["message"].as_str().expect("câu").contains("chưa có cookie nào của claude.ai"), "{v}");
    dat("a=1; sessionKey=sk-la-lam-day");
    let (ma, v) = m.qt("POST", &duong, than.clone()).await;
    assert_eq!((ma, &v["ok"], &v["da_them"]), (400, &json!(false), &json!(0)), "{v}");
    assert!(!kho().contains("sk-la"));
    dat("a=1; sessionKey=sk-that\u{7}");
    assert_eq!(m.qt("POST", &duong, than.clone()).await.0, 502);

    dat("a=1; sessionKey=sk-that; b=2");
    let (ma, v) = m.qt("POST", &duong, than.clone()).await;
    assert_eq!((ma, &v["ok"], &v["da_them"]), (200, &json!(true), &json!(1)), "{v}");
    assert!(kho().contains("sk-that"));
    let (ma, v) = m.qt("POST", &duong, than.clone()).await;
    assert_eq!((ma, &v["da_them"]), (200, &json!(0)), "gửi lại cookie đã có thì không tính là thêm: {v}");

    m.mo(json!({"ho_so": HS})).await;
    let (ma, v) = m.qt("POST", &duong, than).await;
    assert!(ma == 409 && v["error"]["message"].as_str().expect("câu").contains("đang mở"), "{v}");
    let la = json!({"mien": "google.com", "module_dich": "claude-web", "truong": "cookies"});
    assert_eq!(m.qt("POST", &duong, la).await.0, 400, "không lấy cookie của miền mà module đích không khai");
}

#[tokio::test(flavor = "multi_thread")]
async fn cookie_sang_module_khong_de_mien_hay_ho_so_doi_duong_goi() {
    let m = dung().await;
    m.co_ho_so(HS, "firefox", false);
    for (hs, mien) in [
        (HS.to_string(), "claude.ai&mien=khac"),
        (HS.to_string(), "claude.ai#khac"),
        (HS.to_string(), "claude.ai khac"),
        (format!("{HS}%2Fkhac"), "claude.ai"),
    ] {
        let truoc = m.dv.lock().expect("khoá").goi.len();
        let than = json!({"mien": mien, "module_dich": "claude-web", "truong": "cookies"});
        let (ma, _) = m.qt("POST", &format!("{GOC}/{hs}/cookie-sang-module"), than).await;
        assert_eq!(ma, 400);
        let dv = m.dv.lock().expect("khoá");
        assert!(!dv.goi[truoc..].iter().any(|(d, _)| d.contains("/cookie?")));
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn nhan_ho_so_lam_tai_khoan_khong_cuop_duoc_ho_so() {
    let m = dung().await;
    m.co_ho_so(HS, "firefox", false);
    m.co_ho_so(HS_CU, "firefox", true);
    let duong = "/api/danh-tinh/nhan-ho-so";
    let (ma, v) = m.qt("POST", duong, json!({"ho_so": HS, "email": "a@example.invalid"})).await;
    assert_eq!((ma, &v["trang_thai_dang_nhap"], &v["kiem_tin_hieu"]), (201, &json!("chua_dang_nhap"), &json!("cookie_ho_so")), "{v}");
    let id = v["danh_tinh"]["id"].as_str().expect("id").to_string();

    // Đăng nhập xong rồi đóng: trạng thái tự nâng; lần sau không đọc được cookie thì không bị hạ.
    m.dv.lock().expect("khoá").cookie.insert(format!("{HS}|google.com"), "SID=x; NID=y".into());
    let dong = format!("{GOC}/{HS}/dong");
    assert_eq!(m.qt("POST", &dong, json!({})).await.1["danh_tinh"], json!({"id": id, "trang_thai_dang_nhap": "dang_nhap"}));
    m.dv.lock().expect("khoá").cookie.clear();
    let (ma, v) = m.qt("POST", duong, json!({"ho_so": HS, "email": "a@example.invalid"})).await;
    assert_eq!((ma, &v["trang_thai_dang_nhap"], &v["da_co_san"]), (200, &json!("dang_nhap"), &json!(true)), "{v}");

    for (than, ma, code) in [
        (json!({"ho_so": HS, "email": "ke-khac@example.invalid"}), 409, "ho_so_da_gan"),
        (json!({"ho_so": HS_CU, "email": "b@example.invalid"}), 409, "ho_so_dang_mo"),
        (json!({"ho_so": "cccccccccccccccccccccccc", "email": "b@example.invalid"}), 404, "ho_so_khong_co"),
    ] {
        let (st, v) = m.qt("POST", duong, than).await;
        assert_eq!((st, &v["error"]["code"]), (ma, &json!(code)), "{v}");
        assert!(!v.to_string().contains("a@example"), "không nói hồ sơ đang thuộc về ai");
    }
    m.dv.lock().expect("khoá").ho_so[1]["dang_mo"] = json!(false);
    let (st, v) = m.qt("POST", duong, json!({"ho_so": HS_CU, "email": "a@example.invalid"})).await;
    assert_eq!((st, &v["error"]["code"]), (409, &json!("email_da_gan_ho_so_khac")), "{v}");

    // Xoá danh tính chỉ gỡ gắn: hồ sơ có sẵn của người dùng còn nguyên.
    assert_eq!(m.qt("DELETE", &format!("/api/danh-tinh/{id}"), json!({})).await.0, 200);
    let cuoi = m.dv.lock().expect("khoá").goi.last().cloned().expect("có gọi");
    assert_eq!(cuoi, (format!("POST /ho-so/{HS}/dong"), json!({"giu_phien": true})));
}

#[tokio::test(flavor = "multi_thread")]
async fn khoa_dich_vu_sai_thi_khong_cai_duoc() {
    let m = dung().await;
    assert!(m.goc.starts_with("http") && KHOA_QT != KHOA_DV);
    let (ma, v) = m.qt("POST", "/api/modules/vnc-xa/cai", json!({"cau_hinh": {"khoa_dich_vu": "khoa-khac-hoan-toan-0000000"}})).await;
    assert!(ma == 400 && v.to_string().contains("không nhận khoá"), "{ma} {v}");
}
