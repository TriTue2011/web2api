#![forbid(unsafe_code)]
//! Grok web: chat và tạo ảnh qua hai đường WebSocket, với máy chủ Grok GIẢ chạy ngay trong bài thử.

use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use axum::Router;
use axum::body::{Body, to_bytes};
use axum::http::Request;
use futures_util::{SinkExt, StreamExt};
use may_chu::cau_hinh::CauHinh;
use may_chu::{AppState, tao_router};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tokio::net::{TcpListener, TcpStream};
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::handshake::server::{ErrorResponse, Request as YeuCauWs, Response as TraWs};
use tower::ServiceExt;

const KHOA_QT: &str = "khoa-quan-tri-gia-grok-0001";
/// Ảnh PNG giả: đủ byte đầu tệp để nhận ra kiểu.
const PNG_B64: &str = "iVBORw0KGgpnaWE=";

struct Tam(PathBuf);

impl Tam {
    fn tao() -> Self {
        static DEM: AtomicU64 = AtomicU64::new(0);
        let p = std::env::temp_dir().join(format!("w2a-grok-{}-{}", std::process::id(), DEM.fetch_add(1, Ordering::Relaxed)));
        fs::create_dir_all(p.join("bi_mat")).expect("tạo thư mục");
        Self(p)
    }

    fn ghi(&self, ten: &str, v: &Value) {
        fs::write(self.0.join(ten), v.to_string()).expect("ghi");
    }
}

impl Drop for Tam {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// (địa chỉ và tài khoản, tin khách gửi)
type So = Arc<Mutex<Vec<(String, Value)>>>;

/// Cách cư xử theo tên tài khoản: `het-*` hết lượt chế độ fast và bản ảnh nét, `cat-*` trả lời nửa chừng, `chet-*` phiên bị từ chối.
#[allow(clippy::result_large_err)]
async fn phuc_vu(so: So, tcp: TcpStream) {
    let (duong, tk) = (Arc::new(Mutex::new(String::new())), Arc::new(Mutex::new(String::new())));
    let (d, t) = (duong.clone(), tk.clone());
    let xem = move |r: &YeuCauWs, p: TraWs| {
        let h = |k: &str| r.headers().get(k).and_then(|v| v.to_str().ok()).unwrap_or("").to_string();
        let ck = h("cookie");
        assert!(h("user-agent").starts_with("web2api/") && h("origin") == "https://grok.com" && !ck.contains("cf_"), "Sai tiêu đề kết nối");
        let ten = ck.split("; ").find_map(|c| c.strip_prefix("sso=")).unwrap_or("").to_string();
        if ten.starts_with("nguon-loi") {
            let mut r = ErrorResponse::new(None);
            *r.status_mut() = tokio_tungstenite::tungstenite::http::StatusCode::BAD_GATEWAY;
            return Err(r);
        }
        if ten.starts_with("chet") || (ten.starts_with("ve-chet") && r.uri().path() == "/ws/imagine/listen") {
            let mut r = ErrorResponse::new(None);
            *r.status_mut() = tokio_tungstenite::tungstenite::http::StatusCode::UNAUTHORIZED;
            return Err(r);
        }
        *d.lock().expect("khoá") = r.uri().to_string();
        *t.lock().expect("khoá") = ten;
        Ok(p)
    };
    let Ok(mut ws) = tokio_tungstenite::accept_hdr_async(tcp, xem).await else { return };
    let (duong, tk) = (duong.lock().expect("khoá").clone(), tk.lock().expect("khoá").clone());
    let mut che_do = String::new();
    while let Some(Ok(Message::Text(m))) = ws.next().await {
        let v: Value = serde_json::from_str(&m).expect("json");
        so.lock().expect("khoá").push((format!("{duong} {tk}"), v.clone()));
        let sk = |e: Value| json!({"session_id": "s1", "event": e});
        let chu = |kenh: &str, c: &str| sk(json!({"type": "response.chunk", "chunk": {"text": {"channel": kenh, "text": c}}}));
        let anh = |ma: &str, pt: u32, b: &str| json!({"type": "image", "image_id": ma, "percentage_complete": pt, "blob": format!("data:image/png;base64,{b}")});
        let xong = |ma: &str, chan: bool| json!({"type": "json", "image_id": ma, "current_status": "completed", "moderated": chan});
        let noi_dung = &v["item"]["content"][0];
        if v["event"]["type"].as_str() == Some("response.create") && (tk.starts_with("vo-nghia") || tk.starts_with("lap-nghi")) {
            // Chỉ gửi tin vô nghĩa hoặc lặp y nguyên một khung suy nghĩ, không bao giờ trả lời.
            let tin = if tk.starts_with("lap-nghi") { chu("ANALYSIS", "đang nghĩ") } else { sk(json!({"type": "nhip"})) };
            for _ in 0..100 {
                tokio::time::sleep(std::time::Duration::from_millis(100)).await;
                if ws.send(Message::text(tin.to_string())).await.is_err() {
                    return;
                }
            }
            return;
        }
        if v["event"]["type"].as_str() == Some("response.create") && tk.starts_with("thua-chu") {
            // Chữ thưa nhưng đều: tổng lâu hơn hạn 1 s của máy giả, từng quãng ngắn hơn hạn.
            for c in ["Một ", "hai ", "ba"] {
                tokio::time::sleep(std::time::Duration::from_millis(600)).await;
                if ws.send(Message::text(chu("CHANNEL_ASSISTANT_RESPONSE", c).to_string())).await.is_err() {
                    return;
                }
            }
            let _ = ws.send(Message::text(sk(json!({"type": "response.done", "response": {"status": "completed"}})).to_string())).await;
            continue;
        }
        let ra = match v["event"]["type"].as_str() {
            // Như Grok thật: mã người dùng trong địa chỉ phải là của phiên này. Ở đây phiên «mat-an» hay «an» là của «u-an».
            Some("session.create") if !duong.ends_with(&format!("?uid=u-{}", tk.strip_prefix("mat-").unwrap_or(&tk))) => {
                let _ = ws.send(Message::text(sk(json!({"type": "session.moved"})).to_string())).await;
                return;
            }
            Some("session.create") => {
                che_do = v["event"]["session"]["model"].as_str().expect("chế độ").to_string();
                vec![sk(json!({"type": "session.created"})), sk(json!({"type": "conversation.attached", "conversation": {"id": "s1"}}))]
            }
            Some("response.create") if tk.starts_with("het") && che_do == "fast" => {
                if tk == "het-chat-doi-phien" {
                    while !so.lock().expect("khoá").is_empty() {
                        tokio::task::yield_now().await;
                    }
                }
                vec![sk(json!({"type": "response.grok.output", "output": {"stream_error": {"kind": "usage_limit_reached"}}}))]
            }
            Some("response.create") => {
                let tt = if tk.starts_with("cat") { "incomplete" } else { "completed" };
                vec![chu("ANALYSIS", "đang nghĩ"), chu("KENH_LA", "Thinking about your request"), chu("CHANNEL_ASSISTANT_RESPONSE", &format!("{che_do} ")), chu("CHANNEL_ASSISTANT_RESPONSE", &tk), sk(json!({"type": "response.done", "response": {"status": tt}}))]
            }
            Some(_) => vec![],
            None if noi_dung["type"] == "reset" => vec![],
            None if tk == "het-doi-phien" && noi_dung["properties"]["enable_pro"] == true => {
                // Bài thử xoá sổ sau khi thay phiên rồi mới cho bản nét báo hết lượt.
                while !so.lock().expect("khoá").is_empty() {
                    tokio::task::yield_now().await;
                }
                vec![json!({"type": "error", "err_code": "rate_limit_exceeded"})]
            }
            None if tk.starts_with("het") && noi_dung["properties"]["enable_pro"] == true => vec![json!({"type": "error", "err_code": "rate_limit_exceeded"})],
            None if noi_dung["text"] == "blob hỏng" => vec![anh("a", 100, "%%%"), xong("a", false)],
            None if noi_dung["text"] == "blob rỗng" => vec![anh("a", 100, ""), xong("a", false)],
            None if noi_dung["text"] == "ảnh thừa hỏng" => vec![
                anh("a", 50, "bmhhcA=="), anh("b", 100, "%%%"), xong("b", false),
                anh("a", 100, PNG_B64), xong("a", false),
            ],
            None if noi_dung["text"] == "ảnh thừa hỏng đến trước" => vec![
                anh("b", 100, "%%%"), xong("b", false),
                anh("a", 100, PNG_B64), xong("a", false),
            ],
            None => {
                let chan = noi_dung["text"] == "cấm";
                vec![anh("a", 50, "bmhhcA=="), anh("a", 100, PNG_B64), xong("a", chan)]
            }
        };
        for r in ra {
            if ws.send(Message::text(r.to_string())).await.is_err() {
                return;
            }
        }
    }
}

async fn dung(tk: &[&str]) -> (Tam, So, Router) {
    dung_khoa(tk, None).await
}

/// Có khoá chính thì kho bí mật do máy chủ tự ghi (mã hoá), không đặt sẵn bản rõ.
async fn dung_khoa(tk: &[&str], khoa: Option<&'static str>) -> (Tam, So, Router) {
    let (tam, so, state) = dung_state(tk, khoa, None).await;
    (tam, so, tao_router(state))
}

async fn dung_state(tk: &[&str], khoa: Option<&'static str>, may_dn: Option<String>) -> (Tam, So, AppState) {
    let l = TcpListener::bind("127.0.0.1:0").await.expect("mở cổng");
    let (so, goc) = (So::default(), format!("http://{}", l.local_addr().expect("địa chỉ")));
    let s = so.clone();
    tokio::spawn(async move {
        while let Ok((tcp, _)) = l.accept().await {
            tokio::spawn(phuc_vu(s.clone(), tcp));
        }
    });
    let tam = Tam::tao();
    tam.ghi("modules.json", &json!({"modules": [{"id": "grok-web", "cau_hinh_cong_khai": {"goc_thu": goc}}]}));
    let phien: serde_json::Map<String, Value> = tk
        .iter()
        .enumerate()
        .map(|(i, t)| (format!("{t}@example.com"), json!({"luc": i + 1, "du_lieu": {"cookies": {"sso": t, "x-userid": format!("u-{t}"), "cf_clearance": "bo"}}})))
        .collect();
    if khoa.is_none() {
        tam.ghi("bi_mat/grok-web.json", &json!({"phien_dang_nhap_tu_dong": phien}));
    }
    let dir = tam.0.to_string_lossy().into_owned();
    let ch = CauHinh::tu_tra_cuu(|k| match k {
        "WEB2API_DATA" => Some(dir.clone()),
        "WEB2API_ADMIN_KEY" => Some(KHOA_QT.into()),
        "WEB2API_TEST_CHO_PHEP_LOOPBACK" => Some("1".into()),
        "WEB2API_KHOA_CHINH" => khoa.map(str::to_owned),
        "GROK_CLI_BIN" => Some(if khoa.is_some() { "/bin/true" } else { "tat" }.into()),
        "WEB2API_MAY_DANG_NHAP_URL" => may_dn.clone(),
        "WEB2API_MAY_DANG_NHAP_KEY" => may_dn.as_ref().map(|_| "khoa-dich-vu-gia-0001".into()),
        _ => None,
    });
    (tam, so, AppState::moi(ch).expect("AppState"))
}

async fn goi(app: &Router, duong: &str, than: Value) -> (u16, String) {
    goi_pt(app, "POST", duong, than).await
}

async fn goi_pt(app: &Router, pt: &str, duong: &str, than: Value) -> (u16, String) {
    let yc = Request::builder().method(pt).uri(duong)
        .header("host", "testserver")
        .header("authorization", format!("Bearer {KHOA_QT}"))
        .header("content-type", "application/json")
        .extension(axum::extract::ConnectInfo(std::net::SocketAddr::from(([127, 0, 0, 1], 1234))))
        .body(Body::from(than.to_string()))
        .expect("yêu cầu");
    let r = app.clone().oneshot(yc).await.expect("gọi");
    let ma = r.status().as_u16();
    (ma, String::from_utf8_lossy(&to_bytes(r.into_body(), 1 << 20).await.expect("thân")).into_owned())
}

async fn chat(app: &Router, model: &str, noi_dung: Value) -> (u16, String) {
    let (ma, t) = goi(app, "/v1/chat/completions", json!({"model": model, "messages": [{"role": "user", "content": noi_dung}]})).await;
    let v: Value = serde_json::from_str(&t).expect("json");
    (ma, v["choices"][0]["message"]["content"].as_str().or_else(|| v["error"]["code"].as_str()).unwrap_or("").to_string())
}

async fn anh(app: &Router, prompt: &str) -> (u16, Value) {
    let (ma, t) = goi(app, "/v1/images/generations", json!({"model": "grok/imagine", "prompt": prompt, "size": "1024x1792"})).await;
    (ma, serde_json::from_str(&t).expect("json"))
}

#[tokio::test(flavor = "multi_thread")]
async fn anh_thua_hong_den_truoc_khung_dau_cua_anh_tot() {
    let (_t, _so, app) = dung(&["ve-gia"]).await;
    let (ma, v) = anh(&app, "ảnh thừa hỏng đến trước").await;
    assert_eq!(ma, 200, "{v}");
    assert_eq!(v["data"].as_array().map(Vec::len), Some(1));
    assert_eq!(v["data"][0]["b64_json"], PNG_B64);
}

#[tokio::test(flavor = "multi_thread")]
async fn anh_xong_co_blob_hong_hoac_rong_thi_bao_loi_nguon() {
    let (_t, _so, app) = dung(&["tk-gia"]).await;
    for prompt in ["blob hỏng", "blob rỗng"] {
        let (ma, v) = anh(&app, prompt).await;
        assert_eq!(ma, 502, "{prompt}: {v}");
        assert!(v["error"]["code"] != "timeout", "{prompt}: {v}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn anh_thua_hong_van_tra_du_anh_tot() {
    let (_t, _so, app) = dung(&["tk-gia"]).await;
    let (ma, v) = anh(&app, "ảnh thừa hỏng").await;
    assert_eq!(ma, 200, "{v}");
    assert_eq!(v["data"].as_array().expect("ảnh").len(), 1);
    assert_eq!(v["data"][0]["b64_json"], PNG_B64);
}

#[tokio::test(flavor = "multi_thread")]
async fn model_hong_thi_tu_choi_con_thieu_tep_van_goi_duoc() {
    let (tam, so, app) = dung(&["tk-gia"]).await;
    assert_eq!(anh(&app, "hình tròn").await.0, 200);
    so.lock().expect("khoá").clear();
    fs::write(tam.0.join("model.json"), b"{").expect("ghi JSON hỏng");
    assert_ne!(anh(&app, "hình tròn").await.0, 200);
    assert!(so.lock().expect("khoá").is_empty(), "không gọi nguồn khi cài đặt model hỏng");
    fs::remove_file(tam.0.join("model.json")).expect("xoá");
    assert_eq!(anh(&app, "hình tròn").await.0, 200);
}

#[tokio::test(flavor = "multi_thread")]
async fn chat_bo_phan_suy_nghi_va_doc_tep_gui_kem() {
    let (_t, so, app) = dung(&["an"]).await;
    // «ten,tuoi\nLan,7» mã base64.
    let tep = json!([{"type": "text", "text": "Lan mấy tuổi?"}, {"type": "file", "file": {"filename": "ds.csv", "file_data": "data:text/csv;base64,dGVuLHR1b2kKTGFuLDc="}}]);
    assert_eq!(chat(&app, "grok/auto", tep).await, (200, "fast an".into()));
    let gui = so.lock().expect("khoá").clone();
    assert_eq!(gui[0].0, "/ws/mgw/?uid=u-an an");
    let loi_nhan = gui[1].1["event"]["item"]["x_grok"]["input_chunks"][0]["text"]["text"].as_str().expect("lời nhắn");
    assert!(loi_nhan.contains("Lan mấy tuổi?") && loi_nhan.contains("ds.csv") && loi_nhan.contains("Lan,7"), "{loi_nhan}");
    let (_, luong) = goi(&app, "/v1/chat/completions", json!({"model": "grok/fast", "stream": true, "messages": [{"role": "user", "content": "chào"}]})).await;
    assert!(luong.contains("\"content\":\"an\"") && !luong.contains("đang nghĩ") && luong.ends_with("data: [DONE]\n\n"), "{luong}");
}

#[tokio::test(flavor = "multi_thread")]
async fn het_luot_thi_doi_tai_khoan_roi_doi_che_do() {
    let (_t, _so, app) = dung(&["chet", "het-1", "tot"]).await;
    assert_eq!(chat(&app, "grok/auto", json!("a")).await, (200, "fast tot".into()));
    let (_t, _so, app) = dung(&["het-1", "het-2"]).await;
    assert_eq!(chat(&app, "grok/auto", json!("a")).await, (200, "auto het-1".into()));
    assert_eq!(chat(&app, "grok/fast", json!("a")).await.0, 429, "mọi tài khoản đang nghỉ vẫn thử tài khoản cuối và báo đúng hết lượt");
    let (_t, _so, app) = dung(&["tot"]).await;
    assert_eq!(chat(&app, "grok/che-do-moi", json!("a")).await, (200, "che-do-moi tot".into()), "chế độ Grok mới đặt ra dùng được ngay");
    assert_eq!(chat(&app, "grok/a b", json!("a")).await.0, 400);
    let (_t, _so, app) = dung(&["cat"]).await;
    assert_eq!(chat(&app, "grok/auto", json!("a")).await, (502, "upstream_error".into()), "nửa câu không được coi là đã xong");
}

#[tokio::test(flavor = "multi_thread")]
async fn ve_anh_bo_ban_nhap_va_ha_net_khi_het_luot() {
    let (_t, so, app) = dung(&["het-1"]).await;
    let (ma, v) = anh(&app, "con mèo").await;
    assert_eq!((ma, &v["data"]), (200, &json!([{"b64_json": PNG_B64}])), "{v}");
    let net: Vec<Value> = so.lock().expect("khoá").iter().map(|x| x.1["item"]["content"][0]["properties"].clone()).filter(|p| !p.is_null()).collect();
    assert_eq!(net.iter().map(|p| (p["enable_pro"].clone(), p["aspect_ratio"].clone())).collect::<Vec<_>>(), [(json!(true), json!("9:16")), (json!(false), json!("9:16"))]);
    let (ma, v) = anh(&app, "cấm").await;
    assert_eq!((ma, v["error"]["code"].as_str()), (400, Some("content_policy_violation")));
}

#[tokio::test(flavor = "multi_thread")]
async fn chua_dang_nhap_thi_noi_ro() {
    let (_t, so, app) = dung(&[]).await;
    assert_ne!(chat(&app, "grok/auto", json!("a")).await.0, 200);
    assert!(so.lock().expect("khoá").is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn cookie_dan_tay_dung_duoc_ngay_du_chua_co_tai_khoan_nao() {
    let (tam, _so, app) = dung(&[]).await;
    let mf = fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/../../modules/grok-web/manifest.json")).expect("manifest");
    fs::create_dir_all(tam.0.join("modules/grok-web")).expect("thư mục");
    tam.ghi("modules/grok-web/manifest.json", &serde_json::from_slice(&mf).expect("json"));
    let cai = async |ck: &str| goi(&app, "/api/modules/grok-web/cai", json!({"cau_hinh": {"tai_khoan": {"them": [ck]}}})).await;
    let (st, t) = cai("x-userid=u-an").await;
    assert_eq!(st, 400, "{t}");
    assert!(t.contains("thiếu «sso»"), "{t}");
    let (st, t) = cai("sso=an; x-userid=u-an; cf_clearance=bo").await;
    assert_eq!(st, 200, "{t}");
    let (st, t) = chat(&app, "grok/auto", json!("chào")).await;
    assert_eq!(st, 200, "{t}");
}

#[tokio::test(flavor = "multi_thread")]
async fn phien_web_gan_dung_tai_khoan_va_ve_duoc_khi_chi_co_sso() {
    let (tam, so, app) = dung_khoa(&[], Some("000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f")).await;
    let mf = fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/../../modules/grok-web/manifest.json")).expect("manifest");
    fs::create_dir_all(tam.0.join("modules/grok-web")).expect("thư mục");
    tam.ghi("modules/grok-web/manifest.json", &serde_json::from_slice(&mf).expect("json"));
    let mut ids = Vec::new();
    for e in ["mot@example.com", "hai@example.com"] {
        let (ma, t) = goi(&app, "/api/tai-khoan/da-luu", json!({"email": e, "mat_khau": "mat-khau-gia", "module_id": "grok-web"})).await;
        assert_eq!(ma, 200, "{t}");
        let v: Value = serde_json::from_str(&t).expect("json");
        ids.push(v["tai_khoan"]["id"].as_str().or_else(|| v["id"].as_str()).expect("id").to_string());
    }
    let dan = async |i: usize, ck: &str| goi_pt(&app, "PUT", &format!("/api/tai-khoan/da-luu/{}/phien-web", ids[i]), json!({"cookie": ck})).await;
    let web = async || {
        let v: Value = serde_json::from_str(&goi_pt(&app, "GET", "/api/tai-khoan/duong-dung", Value::Null).await.1).expect("json");
        ids.iter().map(|id| {
            let tk = v["tai_khoan"].as_array().expect("tài khoản").iter().find(|t| t["id"] == **id).expect("tài khoản").clone();
            tk["duong"].as_array().expect("đường").iter().find(|d| d["dich"] == "web").expect("cửa web")["trang_thai"].as_str().expect("chữ").to_string()
        }).collect::<Vec<_>>()
    };
    let (ma, t) = dan(0, "sso=mat-mot; cf_clearance=bo").await;
    assert_eq!(ma, 200, "{t}");
    assert!(!t.contains("mat-mot"));
    assert_eq!(web().await, ["san_sang", "chua_co_phien"]);
    let kho = || fs::read(tam.0.join("bi_mat/grok-web.json")).expect("kho");
    let truoc = kho();
    assert!(!String::from_utf8_lossy(&truoc).contains("mat-mot"), "phiên phải nằm trong kho ở dạng mã hoá");
    for sai in ["x-userid=u-hai", "sso=chet-hai"] {
        let (ma, t) = dan(1, sai).await;
        assert_eq!(ma, 400, "{t}");
        assert!(!t.contains("chet-hai"));
        assert_eq!(kho(), truoc, "phiên sai không được đụng vào kho");
    }
    assert!(goi_pt(&app, "GET", "/v1/models", Value::Null).await.1.contains("grok/imagine"));
    assert_eq!(anh(&app, "con mèo").await.0, 200);
    // Chưa biết mã người dùng thì Grok không cho trò chuyện: nói rõ, không gửi gì, không làm hỏng cửa vẽ.
    let so_goi = so.lock().expect("khoá").len();
    assert_eq!(chat(&app, "grok/fast", json!("chào")).await.0, 503);
    assert_eq!(so.lock().expect("khoá").len(), so_goi);
    assert_eq!(anh(&app, "con mèo").await.0, 200);
    // Grok CLI của cùng email giữ mã người dùng: dán phiên thiếu mã thì w2a điền giúp, phiên của người khác bị từ chối.
    let bam: String = Sha256::digest(b"mot@example.com").iter().take(12).map(|b| format!("{b:02x}")).collect();
    fs::create_dir_all(tam.0.join("bi_mat/mo-dun/grok-cli").join(&bam)).expect("thư mục");
    tam.ghi(&format!("bi_mat/mo-dun/grok-cli/{bam}/auth.json"), &json!({"x": {"user_id": "u-mot", "email": "mot@example.com"}}));
    let truoc = kho();
    assert_eq!(dan(0, "sso=mat-hai").await.0, 400);
    assert_eq!(kho(), truoc);
    assert_eq!(dan(0, "sso=mat-mot").await.0, 200);
    assert_eq!(chat(&app, "grok/fast", json!("chào")).await, (200, "fast mat-mot".into()));
    assert!(so.lock().expect("khoá").iter().any(|x| x.0 == "/ws/mgw/?uid=u-mot mat-mot"));
    tam.ghi(&format!("bi_mat/mo-dun/grok-cli/{bam}/auth.json"), &json!({}));
    // Phiên bị từ chối giữa chừng: báo đúng cửa của đúng tài khoản, dán phiên mới thì dùng lại được.
    assert_eq!(dan(0, "sso=ve-chet").await.0, 200);
    assert_eq!(anh(&app, "con mèo").await.0, 503);
    assert_eq!(web().await, ["can_phien_moi", "chua_co_phien"]);
    assert_eq!(dan(0, "sso=mat-moi").await.0, 200);
    assert_eq!(web().await, ["san_sang", "chua_co_phien"]);
    assert_eq!(goi_pt(&app, "DELETE", &format!("/api/tai-khoan/da-luu/{}/phien-web", ids[0]), Value::Null).await.0, 200);
    assert_eq!(web().await, ["chua_co_phien", "chua_co_phien"]);
}

/// Máy chủ chỉ gửi tin vô nghĩa đều đặn: phải báo hết giờ (hạn 1 s ở máy giả; 15 phút thật), không để khách chờ mãi.
#[tokio::test(flavor = "multi_thread")]
async fn chi_co_tin_vo_nghia_thi_het_gio() {
    let (_t, _so, app) = dung(&["vo-nghia"]).await;
    let cho = std::time::Duration::from_secs(5);
    let (ma, t) = tokio::time::timeout(cho, chat(&app, "grok/auto", json!("a"))).await.expect("tin vô nghĩa làm khách chờ mãi");
    assert_eq!((ma, t.as_str()), (504, "timeout"));
}

/// Đã gửi câu hỏi cho tài khoản đầu thì hết giờ cũng không gửi lại bằng tài khoản khác.
#[tokio::test(flavor = "multi_thread")]
async fn da_gui_cau_hoi_thi_het_gio_khong_doi_tai_khoan() {
    let (_t, so, app) = dung(&["vo-nghia-a", "tot-b"]).await;
    let cho = std::time::Duration::from_secs(3);
    let (ma, t) = tokio::time::timeout(cho, chat(&app, "grok/auto", json!("a"))).await.expect("tin vô nghĩa làm khách chờ mãi");
    assert_eq!((ma, t.as_str()), (504, "timeout"));
    let gui = so.lock().expect("khoá");
    let nhan: Vec<&str> = gui.iter().filter(|(_, v)| v["event"]["type"] == "response.create").map(|(d, _)| d.as_str()).collect();
    assert_eq!(nhan, ["/ws/mgw/?uid=u-vo-nghia-a vo-nghia-a"]);
    assert!(!gui.iter().any(|(d, v)| d.ends_with(" tot-b") && v["event"]["type"] == "conversation.item.create"));
}

/// Khung suy nghĩ lặp y nguyên phải hết giờ theo hạn dữ liệu, không chờ tới trần tuyệt đối.
#[tokio::test(flavor = "multi_thread")]
async fn lap_y_nguyen_khung_suy_nghi_thi_het_gio() {
    let (_t, _so, app) = dung(&["lap-nghi"]).await;
    let cho = std::time::Duration::from_secs(3);
    let (ma, t) = tokio::time::timeout(cho, chat(&app, "grok/auto", json!("a"))).await.expect("khung suy nghĩ lặp làm lùi hạn");
    assert_eq!((ma, t.as_str()), (504, "timeout"));
}

/// Chữ tới thưa nhưng đều, tổng lâu hơn hạn, thì vẫn nhận đủ câu.
#[tokio::test(flavor = "multi_thread")]
async fn chu_thua_nhung_deu_van_nhan_du() {
    let (_t, _so, app) = dung(&["thua-chu"]).await;
    assert_eq!(chat(&app, "grok/auto", json!("a")).await, (200, "Một hai ba".into()));
}

/// Máy đăng nhập giả: trạng thái lượt và cookie của từng hồ sơ do bài thử đặt, ghi lại mọi lời gọi.
#[derive(Default)]
struct MayDn {
    state: String,
    cookies: Vec<(&'static str, Value)>,
    goi: Vec<(String, Value)>,
}

async fn may_dn_gia() -> (String, Arc<Mutex<MayDn>>) {
    let m = Arc::new(Mutex::new(MayDn::default()));
    let app = Router::new()
        .fallback(async |axum::extract::State(m): axum::extract::State<Arc<Mutex<MayDn>>>, uri: axum::http::Uri, than: String| {
            let mut m = m.lock().expect("khoá");
            let duong = uri.path().to_owned();
            m.goi.push((duong.clone(), serde_json::from_str(&than).unwrap_or(Value::Null)));
            axum::Json(if duong.ends_with("/phien") {
                json!({"cookies": m.cookies.iter().find(|(t, _)| duong.contains(t)).map(|(_, c)| c.clone())})
            } else {
                json!({"state": m.state, "ma": null})
            })
        })
        .with_state(m.clone());
    let l = TcpListener::bind("127.0.0.1:0").await.expect("mở cổng");
    let goc = format!("http://{}", l.local_addr().expect("địa chỉ"));
    tokio::spawn(async move { axum::serve(l, app).await });
    (goc, m)
}

async fn luu_tk(tam: &Tam, app: &Router, email: &str) -> String {
    let mf = fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/../../modules/grok-web/manifest.json")).expect("manifest");
    fs::create_dir_all(tam.0.join("modules/grok-web")).expect("thư mục");
    tam.ghi("modules/grok-web/manifest.json", &serde_json::from_slice(&mf).expect("json"));
    let (ma, t) = goi(app, "/api/tai-khoan/da-luu", json!({"email": email, "mat_khau": "mat-khau-gia", "module_id": "grok-web"})).await;
    assert_eq!(ma, 200, "{t}");
    serde_json::from_str::<Value>(&t).expect("json")["tai_khoan"]["id"].as_str().expect("id").to_owned()
}

async fn cua_web(app: &Router, id: &str) -> String {
    let v: Value = serde_json::from_str(&goi_pt(app, "GET", "/api/tai-khoan/duong-dung", Value::Null).await.1).expect("json");
    let tk = v["tai_khoan"].as_array().expect("tài khoản").iter().find(|t| t["id"] == *id).expect("tài khoản").clone();
    tk["duong"].as_array().expect("đường").iter().find(|d| d["dich"] == "web").expect("cửa web")["trang_thai"].as_str().expect("chữ").to_owned()
}

async fn cho_xong(app: &Router, id: &str) -> Value {
    for _ in 0..150 {
        let (ma, t) = goi_pt(app, "GET", &format!("/api/tai-khoan/da-luu/{id}/phien-web/mo"), Value::Null).await;
        let v: Value = serde_json::from_str(&t).expect("json");
        if ma != 200 || v["giai_doan"] != "dang_chay" {
            return v;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    panic!("lượt đăng nhập tay không kết thúc");
}

#[tokio::test(flavor = "multi_thread")]
async fn dang_nhap_tay_mot_lan_luu_phien_dung_tai_khoan() {
    let (goc, may) = may_dn_gia().await;
    let (tam, _so, state) = dung_state(&[], Some("000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f"), Some(goc)).await;
    let app = tao_router(state);
    let (mot, hai) = (luu_tk(&tam, &app, "tay-mot@example.com").await, luu_tk(&tam, &app, "tay-hai@example.com").await);
    let mo = async |id: &str| goi(&app, &format!("/api/tai-khoan/da-luu/{id}/phien-web/mo"), json!({})).await;
    let dat = |st: &str, ck: Value| {
        let mut m = may.lock().expect("khoá");
        (m.state, m.cookies) = (st.into(), vec![("grok-tay-", ck)]);
        m.goi.clear();
    };
    let da_huy = || may.lock().expect("khoá").goi.iter().any(|(d, _)| d.ends_with("/huy"));

    // Cửa CLI của tài khoản này đang giữ mã người dùng «u-tay»: đăng nhập nhầm người ở cửa web phải bị nhận ra.
    let bam: String = Sha256::digest(b"tay-mot@example.com").iter().take(12).map(|b| format!("{b:02x}")).collect();
    fs::create_dir_all(tam.0.join("bi_mat/mo-dun/grok-cli").join(&bam)).expect("thư mục");
    tam.ghi(&format!("bi_mat/mo-dun/grok-cli/{bam}/auth.json"), &json!({"x": {"user_id": "u-tay", "email": "tay-mot@example.com"}}));
    dat("xong", json!({"sso": "mat-nguoi-la", "x-userid": "u-nguoi-la"}));
    assert_eq!(mo(&mot).await.0, 200);
    assert!(cho_xong(&app, &mot).await["huong_dan"].as_str().expect("chữ").contains("tài khoản khác"));
    assert_eq!(cua_web(&app, &mot).await, "chua_co_phien");

    dat("cho_nguoi", json!({"sso": "mat-tay", "x-userid": "u-tay"}));
    assert_eq!(mo(&mot).await.0, 200);
    assert_eq!(mo(&mot).await.0, 409, "đang chờ người thì không mở thêm cửa sổ");
    let dan = goi_pt(&app, "PUT", &format!("/api/tai-khoan/da-luu/{mot}/phien-web"), json!({"cookie": "sso=mat-dan"})).await;
    assert_eq!(dan.0, 409, "lượt đang chạy sẽ ghi đè phiên vừa dán: {}", dan.1);
    assert_eq!(cua_web(&app, &mot).await, "chua_co_phien");
    may.lock().expect("khoá").state = "xong".into();
    // CLI ở đây không xin được mã: cửa web vẫn tính là xong, chỉ nhắc phần còn thiếu.
    let v = cho_xong(&app, &mot).await;
    assert!(v["giai_doan"] == "thanh_cong" && v["huong_dan"].as_str().is_some_and(|c| c.contains("còn lại chưa nối được") && !c.contains("chưa đối chiếu")), "{v}");
    assert!(!da_huy());
    assert_eq!(may.lock().expect("khoá").goi[0].1, json!({"lam_moi": false}));
    assert_eq!((cua_web(&app, &mot).await, cua_web(&app, &hai).await), ("san_sang".into(), "chua_co_phien".into()));
    assert_eq!(anh(&app, "con mèo").await.0, 200);

    // Đăng nhập nhầm tài khoản đã lưu ở chỗ khác, hết giờ, phiên bị từ chối: đều không lưu, nói rõ lý do, đóng trình duyệt.
    for (st, ck, cau) in [
        ("xong", json!({"sso": "tay", "x-userid": "u-tay"}), "tài khoản khác"),
        ("xong", json!({"sso": "khac", "x-userid": "u-tay"}), "tài khoản khác"),
        ("het_gio", json!({"sso": "x"}), "Hết giờ"),
        ("da_dong", json!({"sso": "x"}), "đã đóng"),
        ("xong", json!({"sso": "chet-hai"}), "không nhận phiên"),
    ] {
        dat(st, ck);
        assert_eq!(mo(&hai).await.0, 200);
        let v = cho_xong(&app, &hai).await;
        assert!(v["giai_doan"] == "loi" && v["huong_dan"].as_str().is_some_and(|c| c.contains(cau)), "{st}: {v}");
        assert!(da_huy(), "{st}");
        assert_eq!(cua_web(&app, &hai).await, "chua_co_phien");
    }

    dat("cho_nguoi", json!({"sso": "x"}));
    assert_eq!(mo(&hai).await.0, 200);
    assert_eq!(goi(&app, &format!("/api/tai-khoan/da-luu/{hai}/tam-dung"), json!({"tam_dung": true})).await.0, 200);
    assert!(cho_xong(&app, &hai).await["huong_dan"].as_str().expect("chữ").contains("tạm dừng"));
    assert!(da_huy());
    assert_eq!(mo(&hai).await.0, 409, "đang tạm dừng thì không mở");

    may.lock().expect("khoá").goi.clear();
    assert_eq!(goi_pt(&app, "DELETE", &format!("/api/tai-khoan/da-luu/{mot}"), Value::Null).await.0, 200);
    for lan in 0.. {
        let ds: Vec<String> = may.lock().expect("khoá").goi.iter().map(|(d, _)| d.clone()).collect();
        if ds.iter().any(|d| d.starts_with("/v1/grok-tay/grok-tay-tay-mot") && d.matches('/').count() == 3) {
            break;
        }
        assert!(lan < 50, "xoá tài khoản mà hồ sơ đăng nhập vẫn còn trên máy đăng nhập: {ds:?}");
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
}

/// Nguồn trục trặc khác phiên chết: chỉ phiên chết mới được thôi tự làm mới và gọi người.
#[tokio::test(flavor = "multi_thread")]
async fn kiem_phien_phan_biet_nguon_truc_trac_voi_phien_chet() {
    let (_t, _so, state) = dung_state(&[], None, None).await;
    let n = state.nha_cung_cap.tat_ca().into_iter().find(|n| n.id() == "grok-web").expect("Grok Web");
    for (sso, tam_thoi) in [("nguon-loi", true), ("chet-a", false)] {
        assert_eq!(n.kiem_phien(&json!({"cookies": {"sso": sso}})).await.expect_err("phải hỏng").tam_thoi, tam_thoi, "{sso}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn ve_ban_thuong_ghi_loi_dung_phien_vua_thay() {
    let (_t, so, state) = dung_state(&[], None, None).await;
    let n = state.nha_cung_cap.tat_ca().into_iter().find(|n| n.id() == "grok-web").expect("Grok Web");
    let dat = |sso: &str| {
        let phien = json!({"tk-gia": {"du_lieu": {"cookies": {"sso": sso}}}});
        n.nap_phien(phien.as_object().expect("phiên"));
    };
    dat("het-doi-phien");
    let app = tao_router(state);
    let ve = tokio::spawn(async move { anh(&app, "hình tròn").await });
    tokio::time::timeout(std::time::Duration::from_secs(3), async {
        while !so.lock().expect("khoá").iter().any(|(_, v)| v["item"]["content"][0]["properties"]["enable_pro"] == true) {
            tokio::task::yield_now().await;
        }
    }).await.expect("đã yêu cầu bản nét");
    dat("ve-chet-moi");
    assert!(n.phien_hong().is_empty());
    so.lock().expect("khoá").clear();
    assert_ne!(ve.await.expect("lượt vẽ").0, 200);
    assert_eq!(n.phien_hong(), ["tk-gia"], "bản thường bị từ chối bằng chính phiên mới");
}

#[tokio::test(flavor = "multi_thread")]
async fn chat_het_luot_phien_cu_khong_ghi_nghi_phien_moi() {
    let (_t, so, state) = dung_state(&[], None, None).await;
    let n = state.nha_cung_cap.tat_ca().into_iter().find(|n| n.id() == "grok-web").expect("Grok Web");
    let dat = |sso: &str| {
        let phien = json!({"tk-gia": {"du_lieu": {"cookies": {"sso": sso, "x-userid": format!("u-{sso}")}}}});
        n.nap_phien(phien.as_object().expect("phiên"));
    };
    dat("het-chat-doi-phien");
    let app = tao_router(state);
    let cu = app.clone();
    let luot = tokio::spawn(async move { chat(&cu, "grok/fast", json!("câu đầu")).await });
    tokio::time::timeout(std::time::Duration::from_secs(3), async {
        while !so.lock().expect("khoá").iter().any(|(_, v)| v["event"]["type"] == "response.create") {
            tokio::task::yield_now().await;
        }
    }).await.expect("phiên cũ đã gửi câu hỏi");
    dat("phien-moi");
    so.lock().expect("khoá").clear();
    assert_eq!(luot.await.expect("lượt cũ").0, 429);
    assert_eq!(chat(&app, "grok/fast", json!("câu sau")).await, (200, "fast phien-moi".into()));
}

#[tokio::test(flavor = "multi_thread")]
async fn phien_dang_nhap_tay_hong_thi_tu_lam_moi_mot_lan() {
    let (goc, may) = may_dn_gia().await;
    let (tam, _so, state) = dung_state(&[], Some("000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f"), Some(goc)).await;
    let app = tao_router(state.clone());
    let (duoc, hong, dan) = (luu_tk(&tam, &app, "lam-duoc@example.com").await, luu_tk(&tam, &app, "lam-hong@example.com").await, luu_tk(&tam, &app, "dan-tay@example.com").await);
    may.lock().expect("khoá").state = "xong".into();
    may.lock().expect("khoá").cookies = vec![("lam-duoc", json!({"sso": "ve-chet"})), ("lam-hong", json!({"sso": "ve-chet-2"}))];
    for id in [&duoc, &hong] {
        assert_eq!(goi(&app, &format!("/api/tai-khoan/da-luu/{id}/phien-web/mo"), json!({})).await.0, 200);
        let v = cho_xong(&app, id).await;
        assert!(v["giai_doan"] == "thanh_cong" && v["huong_dan"].as_str().is_some_and(|c| c.contains("chưa đối chiếu")), "{v}");
    }
    assert_eq!(goi_pt(&app, "PUT", &format!("/api/tai-khoan/da-luu/{dan}/phien-web"), json!({"cookie": "sso=ve-chet-3"})).await.0, 200);
    assert_ne!(anh(&app, "con mèo").await.0, 200);
    for id in [&duoc, &hong, &dan] {
        assert_eq!(cua_web(&app, id).await, "can_phien_moi");
    }
    {
        let mut m = may.lock().expect("khoá");
        m.cookies = vec![("lam-duoc", json!({"sso": "mat-moi"})), ("lam-hong", json!({"sso": "chet-han"}))];
        // Nhà cung cấp không đổi phiên chính: dịch vụ báo hết giờ, máy vẫn thử phiên đang có.
        m.state = "het_gio".into();
        m.goi.clear();
    }
    let nen = tokio::spawn(may_chu::api_tai_khoan::tu_dang_nhap_lai::chay_nen(state));
    tokio::time::sleep(std::time::Duration::from_secs(24)).await;
    nen.abort();
    assert_eq!([cua_web(&app, &duoc).await, cua_web(&app, &hong).await, cua_web(&app, &dan).await], ["san_sang", "can_phien_moi", "can_phien_moi"]);
    let m = may.lock().expect("khoá");
    let mo: Vec<_> = m.goi.iter().filter(|(d, _)| d.ends_with("/mo")).collect();
    assert!(mo.len() == 2 && mo.iter().all(|(_, t)| t["lam_moi"] == true), "mỗi hồ sơ đúng một lần, phiên dán tay thì không: {mo:?}");
}
