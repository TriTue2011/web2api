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
use base64::engine::general_purpose::{STANDARD as B64, URL_SAFE_NO_PAD};
use may_chu::cau_hinh::CauHinh;
use may_chu::crypto::bam_sha256;
use may_chu::{AppState, tao_router};
use serde_json::{Value, json};
use tower::ServiceExt;

const KHOA_QT: &str = "khoa-quan-tri-gia-gpt-0001";

const KHOA_DV: &str = "khoa-gia-cua-dich-vu-gui-tin-0123456789";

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

fn ma_tk(ten: &str) -> String {
    format!("tk-{}", &bam_sha256(format!("{ten}@example.com").as_bytes())[..16])
}

/// Khoá phiên có hạn sau `ngay` ngày.
fn jwt(sub: &str, ngay: u64) -> String {
    let nay = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).expect("giờ").as_secs();
    let c = json!({"sub": sub, "exp": nay + ngay * 86_400, "https://api.openai.com/auth": {"chatgpt_plan_type": "free"}});
    format!("e30.{}.chu-ky-gia", URL_SAFE_NO_PAD.encode(c.to_string()))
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
    if let Some((ho_so, "refresh-jwt")) = uri.path().strip_prefix("/v1/chatgpt/").and_then(|d| d.split_once('/')) {
        assert_eq!(bearer, "khoa-dich-vu-gia");
        // Hồ sơ của tài khoản «lac» đang mở phiên của người khác.
        let sub = if ho_so.starts_with("openai-lac-") { "nguoi-khac" } else { "a" };
        return axum::Json(json!({"ok": true, "access_token": jwt(sub, 9)})).into_response();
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
        "/backend-api/models" => json!({"models": [{"slug": "gpt-x", "title": "GPT X"}, {"slug": format!("rieng-{}", ten_trong(&bearer)), "title": "Riêng"}]}),
        "/backend-api/conversation/init" => json!({"limits_progress": [{"feature_name": "image_gen", "remaining": 25, "reset_after": "2027"}]}),
        // Tài khoản «nho» bật bộ nhớ và không tắt được; tài khoản «tat» bật nhưng tắt được.
        "/backend-api/settings/user" => {
            let da_tat = k.so.lock().expect("sổ").iter().any(|(d, b, _)| d.ends_with("/account_user_setting") && *b == bearer);
            json!({"settings": {"m3m": bearer == khoa("nho") || (bearer == khoa("tat") && !da_tat)}})
        }
        _ => json!({}),
    };
    axum::Json(v).into_response()
}

async fn dung(doi: bool, tk: &[&str]) -> (Tam, So, Router) {
    let ds = tk.iter().map(|t| (*t, khoa(t), "")).collect::<Vec<_>>();
    let (tam, so, st) = dung_voi(doi, &ds).await;
    (tam, so, tao_router(st))
}

/// Mỗi tài khoản: (tên, khoá phiên, hồ sơ trình duyệt đã tạo ra phiên).
async fn dung_voi(doi: bool, tk: &[(&str, String, &str)]) -> (Tam, So, AppState) {
    dung_kem_dich_vu(doi, tk, None).await
}

async fn dung_kem_dich_vu(doi: bool, tk: &[(&str, String, &str)], dich_vu: Option<String>) -> (Tam, So, AppState) {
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
    let phien: Value = tk.iter().enumerate().map(|(i, (t, k, h))| (format!("{t}@example.com"), json!({"luc": i + 1, "ho_so": h, "du_lieu": {"access_token": k}}))).collect::<serde_json::Map<_, _>>().into();
    let luu: Value = tk.iter().map(|(t, _, _)| (ma_tk(t), json!({"id": ma_tk(t), "email": format!("{t}@example.com"), "mat_khau": "mk-gia", "bi_mat": "mk-gia", "module_id": "chatgpt-web"}))).collect::<serde_json::Map<_, _>>().into();
    ghi("bi_mat/_tai_khoan_da_luu.json", luu);
    ghi("bi_mat/chatgpt-web.json", json!({"phien_dang_nhap_tu_dong": phien}));
    ghi("modules.json", json!({"modules": [{"id": "chatgpt-web", "cai_luc": "2026-01-01T00:00:00Z", "cau_hinh_cong_khai": {"co_so_url": goc}}]}));
    let d = tam.0.to_string_lossy().to_string();
    let khoa_tep = tam.0.join("khoa-dich-vu-gui-tin");
    fs::write(&khoa_tep, KHOA_DV).expect("ghi khoá");
    let ch = CauHinh::tu_tra_cuu(|k| match k {
        "WEB2API_DATA" => Some(d.clone()),
        "WEB2API_ADMIN_KEY" => Some(KHOA_QT.to_string()),
        "WEB2API_TEST_CHO_PHEP_LOOPBACK" => Some("1".to_string()),
        "WEB2API_MAY_DANG_NHAP_URL" => Some(goc.clone()),
        "WEB2API_MAY_DANG_NHAP_KEY" => Some("khoa-dich-vu-gia".to_string()),
        "WEB2API_CHATGPT2API_URL" => dich_vu.clone(),
        "WEB2API_CHATGPT2API_KEY_FILE" => Some(khoa_tep.to_string_lossy().to_string()),
        _ => None,
    });
    (tam, so, AppState::moi(ch).expect("AppState"))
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

/// Phiên sắp hết hạn được thay từ hồ sơ trình duyệt, không đăng nhập lại; phiên của người khác hay phiên dán tay thì không đụng.
#[tokio::test(flavor = "multi_thread")]
async fn phien_sap_het_han_thi_doc_lai_tu_ho_so_va_chi_nhan_dung_nguoi() {
    let ho_so = |t: &str| format!("openai-{t}--{}", &bam_sha256(format!("{t}@example.com").as_bytes())[..12]);
    let (cu, xa) = (jwt("a", 1), jwt("a", 8));
    let tk = [("a", cu.clone(), &*ho_so("a")), ("lac", cu.clone(), &*ho_so("lac")), ("tay", cu.clone(), ""), ("xa", xa.clone(), &*ho_so("xa"))];
    let (tam, so, st) = dung_voi(true, &tk).await;
    tokio::spawn(may_chu::api_tai_khoan::tu_dang_nhap_lai::chay_nen(st.clone()));
    let luu = || -> Value { serde_json::from_slice(&fs::read(tam.0.join("bi_mat/chatgpt-web.json")).expect("đọc")).expect("json") };
    let khoa_cua = |v: &Value, t: &str| v["phien_dang_nhap_tu_dong"][format!("{t}@example.com")]["du_lieu"]["access_token"].as_str().expect("khoá").to_string();
    for _ in 0..80 {
        if duong(&so).iter().filter(|d| d.ends_with("/refresh-jwt")).count() == 2 && khoa_cua(&luu(), "a") != cu {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    let v = luu();
    assert_eq!((khoa_cua(&v, "lac"), khoa_cua(&v, "tay"), khoa_cua(&v, "xa")), (cu.clone(), cu.clone(), xa));
    let moi = khoa_cua(&v, "a");
    assert_ne!(moi, cu);
    assert!(!duong(&so).iter().any(|d| d.contains("onboard")), "đọc lại phiên không phải đăng nhập");

    let sk = st.nha_cung_cap.tat_ca().iter().find(|n| n.id() == "chatgpt-web").and_then(|n| n.trang_thai_suc_khoe()).expect("sức khoẻ");
    let a = &sk["tai_khoan"][0];
    assert_eq!(a["goi"], "free");
    assert!(a["phien_het_luc"].as_u64() > sk["tai_khoan"][1]["phien_het_luc"].as_u64(), "phiên mới được dùng ngay, không phải khởi động lại: {sk}");
}

fn ten_trong(khoa: &str) -> String {
    let c = khoa.split('.').nth(1).and_then(|p| URL_SAFE_NO_PAD.decode(p).ok()).and_then(|b| serde_json::from_slice::<Value>(&b).ok());
    c.and_then(|c| Some(c["sub"].as_str()?.to_string())).unwrap_or_default()
}

/// Bộ nhớ ChatGPT bật thì câu của người gọi này hiện ra ở câu trả lời cho người gọi khác: phải tắt, không tắt được thì không dùng.
#[tokio::test(flavor = "multi_thread")]
async fn bo_nho_chatgpt_phai_tat_khong_tat_duoc_thi_khong_dung() {
    let (_t, so, app) = dung(false, &["nho", "tat"]).await;
    // Lượt đầu chạy làm mới nền; chờ cả hai tài khoản đã được xét.
    goi(&app, "/v1/chat/completions", json!({"model": "chatgpt-web/auto", "messages": [{"role": "user", "content": "hi"}]})).await;
    let doc = |t: &str| so.lock().expect("sổ").iter().filter(|(d, b, _)| d.ends_with("/settings/user") && *b == khoa(t)).count();
    for _ in 0..100 {
        if doc("nho") >= 2 && doc("tat") >= 2 {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    so.lock().expect("sổ").clear();
    for _ in 0..3 {
        let (ma, b) = goi(&app, "/v1/chat/completions", json!({"model": "chatgpt-web/auto", "messages": [{"role": "user", "content": "hi"}]})).await;
        assert_eq!(ma, 200, "{b}");
    }
    let gui: Vec<String> = so.lock().expect("sổ").iter().filter(|(d, _, _)| d.ends_with("/f/conversation")).map(|(_, b, _)| b.clone()).collect();
    assert!(gui.len() == 3 && gui.iter().all(|b| *b == khoa("tat")), "chỉ gửi bằng tài khoản đã tắt được bộ nhớ: {gui:?}");

    let (_t, so, app) = dung(false, &["nho"]).await;
    goi(&app, "/v1/chat/completions", json!({"model": "chatgpt-web/auto", "messages": [{"role": "user", "content": "hi"}]})).await;
    for _ in 0..100 {
        if so.lock().expect("sổ").iter().filter(|(d, _, _)| d.ends_with("/settings/user")).count() >= 2 {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    let (ma, b) = goi(&app, "/v1/chat/completions", json!({"model": "chatgpt-web/auto", "messages": [{"role": "user", "content": "hi"}]})).await;
    assert!(ma == 503 && b.contains("account_memory_on"), "{ma} {b}");
}
