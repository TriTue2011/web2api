#![forbid(unsafe_code)]
//! ChatGPT Web với máy chủ GIẢ chạy ngay trong bài thử. Bài này giữ hợp đồng của w2a; nó không chứng minh chatgpt.com thật trả lời.

use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use axum::Router;
use axum::body::{Body, to_bytes};
use axum::http::{HeaderMap, Method, Request, StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as B64;
use may_chu::cau_hinh::CauHinh;
use may_chu::{AppState, tao_router};
use serde_json::{Value, json};
use tower::ServiceExt;

const KHOA_QT: &str = "khoa-quan-tri-gia-gpt-0001";

struct Tam(PathBuf);

impl Drop for Tam {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// (đường, khoá phiên, thân) của mọi yêu cầu tới máy giả.
type So = Arc<Mutex<Vec<(String, String, Vec<u8>)>>>;

#[derive(Clone)]
struct Kich {
    so: So,
    /// Máy chủ có đòi xác minh trước khi nhận tin không.
    doi: bool,
}

fn khoa(ten: &str) -> String {
    format!("khoa-phien-gia-dung-de-thu-{ten}")
}

fn png() -> Vec<u8> {
    [&[0x89, b'P', b'N', b'G', 13, 10, 26, 10, 0, 0, 0, 13][..], b"IHDR", &[0, 0, 0, 5, 0, 0, 1, 0]].concat()
}

async fn gia(k: Kich, goc: String, uri: Uri, h: HeaderMap, than: axum::body::Bytes) -> Response {
    let bearer = h.get("authorization").and_then(|v| v.to_str().ok()).and_then(|v| v.strip_prefix("Bearer ")).unwrap_or("").to_string();
    k.so.lock().expect("sổ").push((uri.path().to_string(), bearer.clone(), than.to_vec()));
    if bearer == khoa("chet") {
        return (StatusCode::UNAUTHORIZED, r#"{"detail":"hết hạn"}"#).into_response();
    }
    let v = match uri.path() {
        "/backend-api/sentinel/chat-requirements" => json!({"token": "ma-luot", "turnstile": {"required": k.doi}, "proofofwork": {"required": k.doi}}),
        "/backend-api/f/conversation" => {
            assert_eq!(h["openai-sentinel-chat-requirements-token"], "ma-luot");
            let ds = [
                json!({"v": {"message": {"id": "a", "author": {"role": "assistant"}, "channel": "final", "content": {"parts": [""]}}, "conversation_id": "hoi-1"}}),
                json!({"p": "/message/content/parts/0", "o": "append", "v": "Tokyo"}), json!({"v": " nhé"}),
            ];
            let s: String = ds.iter().map(|d| format!("event: delta\ndata: {d}\n\n")).chain(["data: [DONE]\n\n".to_string()]).collect();
            return ([("content-type", "text/event-stream")], s).into_response();
        }
        "/backend-api/conversation/hoi-1" => json!({"mapping": {"t": {"message": {"content": {"parts": [{"asset_pointer": "sediment://file_ve", "metadata": {"generation": {}}}]}}}}}),
        "/backend-api/files/download/file_ve" => json!({"download_url": format!("{goc}/kho/ve.png")}),
        "/kho/ve.png" => return png().into_response(),
        "/backend-api/files" => json!({"file_id": "file_1", "upload_url": format!("{goc}/kho/len?sig=1")}),
        "/backend-api/transcribe" => json!({"text": "xin chào"}),
        "/backend-api/models" => json!({"models": [{"slug": "gpt-x", "title": "GPT X"}]}),
        "/backend-api/conversation/init" => json!({"limits_progress": [{"feature_name": "image_gen", "remaining": 25, "reset_after": "2027"}]}),
        _ => json!({}),
    };
    axum::Json(v).into_response()
}

async fn dung(doi: bool, tk: &[&str]) -> (Tam, So, Router) {
    static DEM: AtomicU64 = AtomicU64::new(0);
    let tam = Tam(std::env::temp_dir().join(format!("w2a-gpt-{}-{}", std::process::id(), DEM.fetch_add(1, Ordering::Relaxed))));
    fs::create_dir_all(tam.0.join("bi_mat")).expect("tạo thư mục");
    let ghi = |ten: &str, v: Value| fs::write(tam.0.join(ten), v.to_string()).expect("ghi");
    let nghe = tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("cổng");
    let goc = format!("http://{}", nghe.local_addr().expect("địa chỉ"));
    let k = Kich { so: So::default(), doi };
    let (so, g) = (Arc::clone(&k.so), goc.clone());
    let may = Router::new().fallback(move |_: Method, uri, h, than| gia(k.clone(), g.clone(), uri, h, than));
    tokio::spawn(async move { axum::serve(nghe, may).await });
    let phien: Value = tk.iter().enumerate().map(|(i, t)| (format!("{t}@example.com"), json!({"luc": i + 1, "du_lieu": {"access_token": khoa(t)}}))).collect::<serde_json::Map<_, _>>().into();
    ghi("bi_mat/chatgpt-web.json", json!({"phien_dang_nhap_tu_dong": phien}));
    ghi("modules.json", json!({"modules": [{"id": "chatgpt-web", "cai_luc": "2026-01-01T00:00:00Z", "cau_hinh_cong_khai": {"co_so_url": goc}}]}));
    let d = tam.0.to_string_lossy().to_string();
    let ch = CauHinh::tu_tra_cuu(|k| match k {
        "WEB2API_DATA" => Some(d.clone()),
        "WEB2API_ADMIN_KEY" => Some(KHOA_QT.to_string()),
        "WEB2API_TEST_CHO_PHEP_LOOPBACK" => Some("1".to_string()),
        _ => None,
    });
    (tam, so, tao_router(AppState::moi(ch).expect("AppState")))
}

async fn gui(app: &Router, duong: &str, kieu: &str, than: Vec<u8>) -> (u16, String) {
    let yc = Request::post(duong).header("Authorization", format!("Bearer {KHOA_QT}")).header("Content-Type", kieu).body(Body::from(than)).expect("yêu cầu");
    let r = app.clone().oneshot(yc).await.expect("phản hồi");
    let ma = r.status().as_u16();
    (ma, String::from_utf8_lossy(&to_bytes(r.into_body(), 1 << 22).await.expect("thân")).to_string())
}

async fn goi(app: &Router, duong: &str, than: Value) -> (u16, String) {
    gui(app, duong, "application/json", than.to_string().into_bytes()).await
}

fn duong(so: &So) -> Vec<String> {
    so.lock().expect("sổ").iter().map(|(d, _, _)| d.clone()).collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn may_chu_doi_xac_minh_thi_bao_ro_va_khong_gui_tin() {
    let (_t, so, app) = dung(true, &["a"]).await;
    let (ma, b) = goi(&app, "/v1/chat/completions", json!({"model": "chatgpt-web/auto", "messages": [{"role": "user", "content": "hi"}]})).await;
    let v: Value = serde_json::from_str(&b).expect("json");
    assert_eq!((ma, &v["error"]["code"]), (501, &json!("verification_required")), "{b}");
    assert!(b.contains("turnstile") && b.contains("proofofwork"), "{b}");
    assert!(!duong(&so).iter().any(|d| d.ends_with("/f/conversation")));
}

#[tokio::test(flavor = "multi_thread")]
async fn may_chu_khong_doi_thi_gui_tin_kem_anh_va_phat_luong() {
    let (_t, so, app) = dung(false, &["chet", "a"]).await;
    let anh = format!("data:image/png;base64,{}", B64.encode(png()));
    let nd = json!([{"type": "text", "text": "gì đây"}, {"type": "image_url", "image_url": {"url": anh}}]);
    let (ma, b) = goi(&app, "/v1/chat/completions", json!({"model": "chatgpt-web/gpt-x", "messages": [{"role": "user", "content": nd}]})).await;
    let v: Value = serde_json::from_str(&b).expect("json");
    assert_eq!((ma, &v["choices"][0]["message"]["content"]), (200, &json!("Tokyo nhé")), "{b}");
    {
        let so = so.lock().expect("sổ");
        // Kho tệp là máy khác: không được nhận khoá phiên.
        let kho = so.iter().find(|(d, _, _)| d == "/kho/len").expect("tải lên");
        assert_eq!((kho.1.as_str(), &kho.2), ("", &png()));
        let gui: Value = so.iter().find(|(d, _, _)| d.ends_with("/f/conversation")).map(|(_, _, b)| serde_json::from_slice(b).expect("thân")).expect("gửi tin");
        assert_eq!((&gui["model"], &gui["messages"][0]["content"]["parts"][0]["asset_pointer"]), (&json!("gpt-x"), &json!("sediment://file_1")));
    }
    let (ma, b) = goi(&app, "/v1/chat/completions", json!({"model": "chatgpt-web/auto", "stream": true, "messages": [{"role": "user", "content": "hi"}]})).await;
    assert!(ma == 200 && b.contains("Tokyo") && b.contains(" nhé") && b.contains("[DONE]"), "{b}");
    let (ma, b) = goi(&app, "/v1/images/generations", json!({"model": "chatgpt-web/image", "prompt": "táo"})).await;
    let v: Value = serde_json::from_str(&b).expect("json");
    assert_eq!((ma, &v["data"][0]["b64_json"]), (200, &json!(B64.encode(png()))), "{b}");
}

#[tokio::test(flavor = "multi_thread")]
async fn giong_noi_thanh_chu_va_danh_sach_model_dung_thuc_te() {
    let (_t, so, app) = dung(true, &["a"]).await;
    let than = "--X\r\nContent-Disposition: form-data; name=\"model\"\r\n\r\nchatgpt-web/transcribe\r\n--X\r\nContent-Disposition: form-data; name=\"file\"; filename=\"rieng-tu.wav\"\r\nContent-Type: audio/wav\r\n\r\nRIFF\r\n--X--\r\n";
    let (ma, b) = gui(&app, "/v1/audio/transcriptions", "multipart/form-data; boundary=X", than.into()).await;
    assert_eq!((ma, b.as_str()), (200, r#"{"text":"xin chào"}"#));
    assert!(!so.lock().expect("sổ").iter().any(|(_, _, b)| String::from_utf8_lossy(b).contains("rieng-tu")));

    for _ in 0..50 {
        if duong(&so).iter().any(|d| d.ends_with("/chat-requirements")) {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    let r = app.clone().oneshot(Request::get("/v1/models").header("Authorization", format!("Bearer {KHOA_QT}")).body(Body::empty()).expect("yêu cầu")).await.expect("phản hồi");
    let b = String::from_utf8_lossy(&to_bytes(r.into_body(), 1 << 20).await.expect("thân")).to_string();
    assert!(b.contains("chatgpt-web/transcribe") && !b.contains("chatgpt-web/gpt-x"), "{b}");
}
