#![forbid(unsafe_code)]
//! zte-e2633 chạy bằng Rust với một bộ phát GIẢ trên 127.0.0.1: TLS thật, chứng chỉ tự ký dựng lúc chạy; bộ phát tự kiểm thứ tự
//! trường, header `check` và mật khẩu đã băm như thiết bị thật.

mod chung_module;
#[path = "chung_module/tls_gia.rs"]
mod tls_gia;

use std::net::SocketAddr;
use std::sync::{Arc, Mutex};

use axum::Router;
use axum::body::Bytes;
use axum::extract::State;
use axum::http::{HeaderMap, Method, Uri};
use axum::response::{IntoResponse, Response};
use chung_module::{Tam, goi, khoa_khach, qt};
use may_chu::kho_web::bam_sha256;
use serde_json::{Value, json};
use tokio::net::{TcpListener, TcpStream};
use tokio_rustls::TlsAcceptor;
use tokio_rustls::server::TlsStream;

const MAT_KHAU: &str = "mật-khẩu giả&=+";
const CAI: &str = "/api/modules/zte-e2633/cai";

#[derive(Clone)]
struct BoPhat {
    cong: u16,
    nhan: Arc<Mutex<Vec<String>>>,
    tls: Arc<Mutex<TlsAcceptor>>,
    van_tay: String,
}

struct NgheTls(TcpListener, Arc<Mutex<TlsAcceptor>>);

impl axum::serve::Listener for NgheTls {
    type Io = TlsStream<TcpStream>;
    type Addr = SocketAddr;

    async fn accept(&mut self) -> (Self::Io, Self::Addr) {
        loop {
            let (s, dc) = self.0.accept().await.expect("nhận");
            let tls = self.1.lock().expect("khoá").clone();
            if let Ok(s) = tls.accept(s).await {
                return (s, dc);
            }
        }
    }

    fn local_addr(&self) -> std::io::Result<Self::Addr> {
        self.0.local_addr()
    }
}

async fn tra_loi(State(b): State<BoPhat>, m: Method, u: Uri, h: HeaderMap, than: Bytes) -> Response {
    b.nhan.lock().expect("khoá").push(format!("{m} {u}"));
    let co_phien = h.get("cookie").is_some_and(|c| c.to_str().is_ok_and(|c| c.split("; ").any(|c| c == "zte_sess=phien-gia")));
    match (m, u.to_string().as_str()) {
        (Method::GET, "/") => ([("set-cookie", "la=1; path=/")], "<script>addParameter(\"_sessionTOKEN\", \"4455\");</script>").into_response(),
        (Method::GET, "/function_module/login_module/login_page/logintoken_lua.lua") => "<ajax_response_xml_root>99887</ajax_response_xml_root>".into_response(),
        (Method::POST, "/") => {
            let than = String::from_utf8(than.to_vec()).expect("chữ");
            let bam = bam_sha256(format!("{MAT_KHAU}99887").as_bytes());
            let mong = format!("Username=xem&Password={bam}&action=login&Frm_Logintoken=&captchaCode=&_sessionTOKEN=4455");
            let ok = than == mong && h.get("check").is_some_and(|c| *c == bam_sha256(than.as_bytes())) && h.contains_key("referer");
            if ok { ([("set-cookie", "zte_sess=phien-gia; path=/; HttpOnly")], "{}").into_response() } else { "页面过期".into_response() }
        }
        (Method::GET, "/getpage.lua?pid=1005&nextpage=topo_lua.lua&Action=GetALLClients") if co_phien => json!({"clientsData": [
            {"MACAddress": "AA:00:00:00:00:01", "HostName": "may\u{7}-1", "IPAddress": "192.168.1.9", "AccessType": "2", "RSSI": "-51", "Key": "khong-duoc-lot"},
            {"MACAddress": "hỏng"},
        ]}).to_string().into_response(),
        _ => "<html>đăng nhập</html>".into_response(),
    }
}

async fn bo_phat() -> BoPhat {
    let nghe = TcpListener::bind("127.0.0.1:0").await.expect("mở cổng");
    let (tls, cert) = tls_gia::nhan_tls();
    let b = BoPhat {
        cong: nghe.local_addr().expect("cổng").port(),
        nhan: Arc::default(),
        tls: Arc::new(Mutex::new(tls)),
        van_tay: bam_sha256(&cert),
    };
    let app = Router::new().fallback(tra_loi).with_state(b.clone());
    let nghe = NgheTls(nghe, b.tls.clone());
    tokio::spawn(async move { axum::serve(nghe, app).await });
    b
}

impl BoPhat {
    fn cau_hinh(&self, mat_khau: &str) -> Value {
        json!({"cau_hinh": {"dia_chi": format!("https://127.0.0.1:{}/", self.cong), "tai_khoan": "xem", "mat_khau": mat_khau}})
    }

    fn da_nhan(&self) -> Vec<String> {
        std::mem::take(&mut self.nhan.lock().expect("khoá"))
    }
}

#[tokio::test]
async fn cai_doc_may_wifi_va_chi_dung_mot_phien() {
    let b = bo_phat().await;
    let tam = Tam::tao(&["zte-e2633"]);
    let khach = khoa_khach(&tam);
    let st = tam.trang_thai();
    for dc in ["https://8.8.8.8", "https://router.lan", "https://169.254.169.254", "https://127.0.0.1:1/a?b", "ftp://192.168.1.1"] {
        let mut c = b.cau_hinh(MAT_KHAU);
        c["cau_hinh"]["dia_chi"] = json!(dc);
        assert_eq!(qt(&st, "POST", CAI, c).await.0, 400, "{dc}");
    }
    assert_eq!(goi(&st, "POST", CAI, None, b.cau_hinh(MAT_KHAU)).await.0, 401);
    assert_eq!(goi(&st, "POST", CAI, Some(&khach), b.cau_hinh(MAT_KHAU)).await.0, 403);
    assert!(b.da_nhan().is_empty());
    let (ma, v) = qt(&st, "POST", CAI, b.cau_hinh("sai-zzzz")).await;
    assert!(ma == 400 && v["loi"].as_str().is_some_and(|l| l.contains("từ chối đăng nhập") && !l.contains("zzzz")), "{v}");
    assert!(tam.doc("modules.json").is_empty(), "sai mật khẩu thì không lưu");

    b.da_nhan();
    let (ma, v) = qt(&st, "POST", CAI, b.cau_hinh(MAT_KHAU)).await;
    assert_eq!(ma, 200, "{v}");
    assert!(tam.doc("bi_mat/zte-e2633.json").contains(&b.van_tay), "ghi nhớ vân tay ngay lượt đầu");
    assert!(!tam.doc("modules.json").contains("giả&=+"));
    let (ma, v) = qt(&st, "GET", "/api/thiet-bi", Value::Null).await;
    let chu = v.to_string();
    assert_eq!(ma, 200, "{v}");
    for mong in ["aa0000000001", "\"may-1\"", "\"5G\"", "192.168.1.9", "\"gia_tri\":\"len\"", "-51"] {
        assert!(chu.contains(mong), "thiếu {mong}: {chu}");
    }
    assert!(!chu.contains("khong-duoc-lot") && !chu.contains("phien-gia"), "{chu}");
    // Bấm Lưu lại không đổi gì: dùng tiếp phiên đang có.
    assert_eq!(qt(&st, "POST", CAI, b.cau_hinh(MAT_KHAU)).await.0, 200);
    let nhan = b.da_nhan();
    assert_eq!(nhan.iter().filter(|c| c.starts_with("POST")).count(), 1, "{nhan:?}");
    assert!(nhan.iter().all(|c| c == "POST / " || c == "POST /" || c.starts_with("GET /")), "{nhan:?}");
}

#[tokio::test]
async fn chung_chi_doi_thi_khong_gui_gi_va_phai_tin_lai() {
    let b = bo_phat().await;
    let tam = Tam::tao(&["zte-e2633"]);
    let st = tam.trang_thai();
    assert_eq!(qt(&st, "POST", CAI, b.cau_hinh(MAT_KHAU)).await.0, 200);
    let (tls, cert) = tls_gia::nhan_tls();
    *b.tls.lock().expect("khoá") = tls;
    b.da_nhan();

    // Khởi động lại rồi đọc nền: không tự tin chứng chỉ mới.
    let st = tam.trang_thai();
    may_chu::module_rust::nap_tu_dia(&st);
    let (ma, v) = qt(&st, "POST", CAI, b.cau_hinh(MAT_KHAU)).await;
    assert_eq!(ma, 400, "{v}");
    assert!(v["loi"].as_str().is_some_and(|l| l.contains("đã đổi")) && b.da_nhan().is_empty(), "{v}");
    let (tin, vt) = (v["tin_chung_chi"].clone(), bam_sha256(&cert));
    assert_eq!(tin["ma_hien_thi"], format!("{}…{}", &vt[..8], &vt[56..]));
    let than = json!({"cau_hinh": {}, "ve": tin["ve"], "ma_hien_thi": tin["ma_hien_thi"]});
    let (ma, v) = qt(&st, "POST", "/api/modules/zte-e2633/tin-chung-chi", than).await;
    assert_eq!(ma, 200, "{v}");
    let (_, v) = qt(&st, "GET", "/api/modules/zte-e2633/suc-khoe", Value::Null).await;
    assert!(v.to_string().contains("\"so_may\":1"), "{v}");
}
