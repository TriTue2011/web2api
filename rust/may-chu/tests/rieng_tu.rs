//! Cổng riêng tư: máy giả đóng vai AI trên mạng, ghi lại đúng những byte nó nhận được.

mod chung_module;

use std::sync::{Arc, Mutex};

use axum::Router;
use axum::body::{Body, Bytes, to_bytes};
use axum::extract::Request;
use axum::http::Uri;
use axum::response::{IntoResponse, Response};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as B64;
use may_chu::{AppState, tao_router};
use serde_json::{Value, json};
use tower::ServiceExt;

use chung_module::{KHOA_QT, Tam, goi, khoa_khach, qt};

const THU: &str = "an.binh@example.com";
const SO: &str = "0912345678";

/// AI giả: chép lại câu người dùng vừa hỏi, mỗi khúc ba ký tự.
fn tra(duong: &str, than: &Value) -> Response {
    if duong.ends_with("/models") {
        return axum::Json(json!({"data": [{"id": "m"}]})).into_response();
    }
    let cuoi = &than["messages"].as_array().and_then(|a| a.last()).cloned().unwrap_or_default()["content"];
    let chu = cuoi.as_str().or_else(|| cuoi[0]["text"].as_str()).unwrap_or("").to_string();
    let khuc = |d: Value, k: Value| format!("data: {}\n\n", json!({"id": "x", "object": "chat.completion.chunk", "choices": [{"index": 0, "delta": d, "finish_reason": k}]}));
    if than["stream"] == true {
        let ds: Vec<char> = chu.chars().collect();
        let than: String = ds.chunks(3).map(|c| khuc(json!({"content": c.iter().collect::<String>()}), Value::Null)).collect();
        return ([("content-type", "text/event-stream")], than + &khuc(json!({}), json!("stop")) + "data: [DONE]\n\n").into_response();
    }
    axum::Json(json!({"id": "x", "object": "chat.completion", "choices": [{"index": 0, "message": {"role": "assistant", "content": chu,
        "tool_calls": [{"id": "1", "type": "function", "function": {"name": "gui", "arguments": json!({"toi": chu}).to_string()}}]}, "finish_reason": "stop"}]}))
    .into_response()
}

async fn may() -> (String, Arc<Mutex<Vec<String>>>) {
    let tai = tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("mở cổng");
    let goc = format!("http://{}/v1", tai.local_addr().expect("địa chỉ"));
    let so: Arc<Mutex<Vec<String>>> = Arc::default();
    let s = so.clone();
    let app = Router::new().fallback(move |uri: Uri, than: Bytes| {
        let s = s.clone();
        async move {
            if uri.path().ends_with("/models") {
                return tra(uri.path(), &Value::Null);
            }
            let than = String::from_utf8_lossy(&than).into_owned();
            let r = tra(uri.path(), &serde_json::from_str(&than).unwrap_or_default());
            s.lock().expect("khoá").push(than);
            r
        }
    });
    tokio::spawn(async move { axum::serve(tai, app).await });
    (goc, so)
}

async fn dung() -> (Tam, AppState, Arc<Mutex<Vec<String>>>, String) {
    let (goc, so) = may().await;
    let tam = Tam::tao(&["grok-api"]);
    let khach = khoa_khach(&tam);
    let st = tam.trang_thai();
    let (ma, v) = qt(&st, "POST", "/api/modules/grok-api/cai", json!({"cau_hinh": {"api_keys": ["khoa-gia-0000000001"], "base_url": goc}})).await;
    assert_eq!(ma, 200, "{v}");
    (tam, st, so, khach)
}

fn cuoi(so: &Arc<Mutex<Vec<String>>>) -> String {
    so.lock().expect("khoá").last().cloned().unwrap_or_default()
}

async fn luong(st: &AppState, than: Value) -> String {
    let b = Request::builder().method("POST").uri("/v1/chat/completions").header("host", "127.0.0.1").header("content-type", "application/json").header("authorization", format!("Bearer {KHOA_QT}"));
    let r = tao_router(st.clone()).oneshot(b.body(Body::from(than.to_string())).expect("yêu cầu")).await.expect("gọi");
    assert_eq!(r.status().as_u16(), 200);
    let tho = to_bytes(r.into_body(), 4 << 20).await.expect("thân");
    String::from_utf8_lossy(&tho).lines().filter_map(|d| serde_json::from_str::<Value>(d.strip_prefix("data: ")?).ok()).filter_map(|v| v["choices"][0]["delta"]["content"].as_str().map(str::to_string)).collect()
}

fn hoi(content: Value) -> Value {
    json!({"model": "grok-api/m", "messages": [{"role": "user", "content": content}]})
}

#[tokio::test]
async fn ai_ngoai_nha_khong_thay_thong_tin_rieng_con_nguoi_hoi_van_nhan_du() {
    let (_tam, st, so, _) = dung().await;
    let cau = format!("Nhắn bé Bông ở Ngõ Cây Đa, số {SO}, thư {THU}");
    assert_eq!(qt(&st, "PUT", "/api/rieng-tu", json!({"tu_rieng": ["bé Bông", "Ngõ Cây Đa"]})).await.0, 200);

    let (ma, v) = qt(&st, "POST", "/v1/chat/completions", hoi(json!(cau))).await;
    let m = &v["choices"][0]["message"];
    assert_eq!((ma, m["content"].as_str()), (200, Some(cau.as_str())), "{v}");
    let doi: Value = serde_json::from_str(m["tool_calls"][0]["function"]["arguments"].as_str().expect("chuỗi")).expect("JSON");
    assert_eq!(doi["toi"], cau);
    let mut than = hoi(json!(cau));
    than["stream"] = json!(true);
    assert_eq!(luong(&st, than).await, cau);

    // Qua combo cũng phải đi đúng cổng này.
    let (ma, v) = qt(&st, "PUT", "/api/combo/nha", json!({"buoc": [{"model": "grok-api/m"}]})).await;
    assert!(ma == 200 || ma == 201, "{ma} {v}");
    let (ma, v) = qt(&st, "POST", "/v1/chat/completions", json!({"model": "combo/nha", "messages": [{"role": "user", "content": cau}]})).await;
    assert_eq!((ma, v["choices"][0]["message"]["content"].as_str()), (200, Some(cau.as_str())), "{v}");

    let nhan = so.lock().expect("khoá").clone();
    assert_eq!(nhan.len(), 3);
    for t in &nhan {
        assert!(![SO, THU, "Bông", "Cây Đa"].iter().any(|x| t.contains(x)), "lộ ra ngoài: {t}");
        assert!(t.contains("[[SDT_1]]") && t.contains("[[EMAIL_1]]") && t.contains("[[RIENG_1]]"), "{t}");
        assert!(!t.contains("null"), "không thêm trường rỗng vào thân: {t}");
    }

    // Câu không có gì riêng thì đi nguyên văn, không kèm lời dặn.
    qt(&st, "POST", "/v1/chat/completions", hoi(json!("mấy giờ rồi"))).await;
    assert_eq!(serde_json::from_str::<Value>(&cuoi(&so)).expect("JSON")["messages"], json!([{"role": "user", "content": "mấy giờ rồi"}]));
}

#[tokio::test]
async fn anh_mat_vi_tri_va_cam_duoc_tep_ra_ngoai() {
    let (tam, st, so, khach) = dung().await;
    let k = |ten: &[u8], du: &[u8]| [&u32::try_from(du.len()).expect("ngắn").to_be_bytes()[..], ten, du, b"crc!"].concat();
    let sach = [&b"\x89PNG\r\n\x1a\n"[..], &k(b"IHDR", b"kich"), &k(b"IEND", b"")].concat();
    let anh = [&b"\x89PNG\r\n\x1a\n"[..], &k(b"IHDR", b"kich"), &k(b"eXIf", b"VI-DO-NHA"), &k(b"IEND", b"")].concat();
    let hoi_anh = |a: &[u8]| hoi(json!([{"type": "text", "text": "ảnh gì"}, {"type": "image_url", "image_url": {"url": format!("data:image/png;base64,{}", B64.encode(a))}}]));
    assert_eq!(qt(&st, "POST", "/v1/chat/completions", hoi_anh(&anh)).await.0, 200);
    assert_eq!(serde_json::from_str::<Value>(&cuoi(&so)).expect("JSON"), hoi_anh(&sach).as_object().map(|o| { let mut o = o.clone(); o["model"] = json!("m"); Value::Object(o) }).expect("đối tượng"));

    assert_eq!(qt(&st, "PUT", "/api/rieng-tu", json!({"tep_ra_ngoai": false})).await.0, 200);
    let truoc = so.lock().expect("khoá").len();
    let (ma, v) = qt(&st, "POST", "/v1/chat/completions", hoi_anh(&anh)).await;
    assert_eq!((ma, v["error"]["code"].as_str()), (403, Some("privacy_blocked")), "{v}");
    assert_eq!(so.lock().expect("khoá").len(), truoc, "không được gửi gì đi");
    assert_eq!(qt(&st, "POST", "/v1/chat/completions", hoi(json!("chữ thì vẫn hỏi được"))).await.0, 200);

    // Chỉ quản trị xem và đổi được; khách không tự nới được.
    for (pt, d) in [("GET", "/api/rieng-tu"), ("PUT", "/api/rieng-tu"), ("POST", "/api/rieng-tu/thu")] {
        assert_eq!(goi(&st, pt, d, None, json!({"tep_ra_ngoai": true, "van_ban": "a"})).await.0, 401, "{pt} {d}");
        assert_eq!(goi(&st, pt, d, Some(&khach), json!({"tep_ra_ngoai": true, "van_ban": "a"})).await.0, 403, "{pt} {d}");
    }
    let (_, v) = qt(&st, "GET", "/api/rieng-tu", Value::Null).await;
    assert_eq!(v, json!({"che_chu": true, "tep_ra_ngoai": false, "tu_rieng": []}));
    let (_, v) = qt(&st, "POST", "/api/rieng-tu/thu", json!({"van_ban": format!("số {SO}")})).await;
    assert_eq!(v, json!({"gui_di": "số [[SDT_1]]", "da_che": {"SDT": 1}}));
    for xau in [json!({"che_chu": 1}), json!({"tu_rieng": ["a"]}), json!({"tu_rieng": "bé Bông"}), json!({"tu_rieng": ["x[[EMAIL_1]]"]})] {
        assert_eq!(qt(&st, "PUT", "/api/rieng-tu", xau.clone()).await.0, 400, "{xau}");
    }

    // Kho cài đặt hỏng thì dừng, không gửi như thể chưa cấm gì.
    std::fs::write(tam.duong("bi_mat/_rieng_tu.json"), "hong").expect("ghi");
    let truoc = so.lock().expect("khoá").len();
    assert_eq!(qt(&st, "POST", "/v1/chat/completions", hoi(json!("chào"))).await.0, 503);
    assert_eq!(so.lock().expect("khoá").len(), truoc);
}
