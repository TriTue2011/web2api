//! Lớp làm sạch câu trả lời qua đúng cổng `/v1/chat/completions` (nguồn dựng sẵn và module từ xa), và câu báo sai model cho khách.

mod chung_module;

use std::sync::{Arc, Mutex};

use axum::body::{Body, to_bytes};
use axum::http::Request;
use axum::response::IntoResponse;
use axum::routing::post;
use chung_module::{KHOA_QT, Tam, goi, khoa_khach, qt};
use may_chu::nha_cung_cap::{BoxFutureChat, NhaCungCapChat, PhanHoiChat, ThongTinModel};
use may_chu::{AppState, tao_router};
use serde_json::{Value, json};
use tower::ServiceExt;

/// Câu trả lời đúng khuôn model suy luận chạy tại nhà.
const THO: &str = "<think>\nNgười dùng hỏi giờ.\n</think>\n\nBảy giờ ạ.<|im_end|>";

fn khung(chu: &str, het: Value) -> Vec<u8> {
    format!("data: {}\n\n", json!({"id": "c1", "object": "chat.completion.chunk", "choices": [{"index": 0, "delta": {"content": chu}, "finish_reason": het}]})).into_bytes()
}

/// Cả câu cắt thành khúc 3 ký tự: mọi thẻ đều bị cắt đôi.
fn cac_khuc(chu: &str) -> Vec<Vec<u8>> {
    let ky: Vec<char> = chu.chars().collect();
    let mut ra: Vec<Vec<u8>> = ky.chunks(3).map(|k| khung(&k.iter().collect::<String>(), Value::Null)).collect();
    ra.push(khung("", json!("stop")));
    ra.push(b"data: [DONE]\n\n".to_vec());
    ra
}

fn tron(chu: &str) -> Value {
    json!({"id": "c1", "object": "chat.completion", "choices": [{"index": 0, "message": {"role": "assistant", "content": chu}, "finish_reason": "stop"}]})
}

struct Gia(Mutex<String>);

impl NhaCungCapChat for Gia {
    fn id(&self) -> &str {
        "gia"
    }
    fn ten(&self) -> &str {
        "gia"
    }
    fn tien_to(&self) -> &str {
        "gia"
    }
    fn cung_cap(&self) -> Vec<String> {
        vec!["chat".into()]
    }
    fn danh_sach_models(&self) -> Vec<ThongTinModel> {
        vec![ThongTinModel { id: "gia/mot".into(), nhan: None, kha_nang: vec!["chat".into()], muc: vec![] }]
    }
    fn chat<'a>(&'a self, _: &'a Value, stream: bool) -> BoxFutureChat<'a> {
        let chu = self.0.lock().expect("khoá").clone();
        Box::pin(async move { Ok(if stream { PhanHoiChat::Sse(cac_khuc(&chu)) } else { PhanHoiChat::Json(tron(&chu).to_string().into_bytes()) }) })
    }
}

async fn tho(st: &AppState, model: &str, cau: &str, stream: bool) -> String {
    let than = json!({"model": model, "stream": stream, "messages": [{"role": "user", "content": cau}]});
    let yc = Request::builder().method("POST").uri("/v1/chat/completions").header("host", "127.0.0.1").header("content-type", "application/json")
        .header("authorization", format!("Bearer {KHOA_QT}")).body(Body::from(than.to_string())).expect("yêu cầu");
    let r = tao_router(st.clone()).oneshot(yc).await.expect("gọi");
    assert_eq!(r.status().as_u16(), 200);
    String::from_utf8(to_bytes(r.into_body(), 1 << 20).await.expect("thân").to_vec()).expect("chữ")
}

/// (câu trả lời, phần suy nghĩ) khách nhận được.
async fn nhan(st: &AppState, model: &str, cau: &str, stream: bool) -> (String, String) {
    let t = tho(st, model, cau, stream).await;
    if !stream {
        let v: Value = serde_json::from_str(&t).expect("json");
        let m = &v["choices"][0]["message"];
        return (m["content"].as_str().unwrap_or("").into(), m["reasoning_content"].as_str().unwrap_or("").into());
    }
    assert!(t.trim_end().ends_with("data: [DONE]") && t.contains("\"finish_reason\":\"stop\""), "{t}");
    let gop = |k: &str| t.lines().filter_map(|l| serde_json::from_str::<Value>(l.strip_prefix("data: ")?).ok()).filter_map(|v| v["choices"][0]["delta"][k].as_str().map(str::to_string)).collect::<String>();
    (gop("content"), gop("reasoning_content"))
}

/// Máy AI tại nhà giả: trả `THO` không stream hoặc stream.
async fn may_xa() -> u16 {
    let app = axum::Router::new().route("/v1/chat/completions", post(|axum::Json(v): axum::Json<Value>| async move {
        if v["stream"] == true { ([("content-type", "text/event-stream")], cac_khuc(THO).concat()).into_response() } else { axum::Json(tron(THO)).into_response() }
    }));
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("mở cổng");
    let cong = l.local_addr().expect("địa chỉ").port();
    tokio::spawn(async move { axum::serve(l, app).await });
    cong
}

#[tokio::test]
async fn nguon_dung_san_va_tu_xa_deu_duoc_lam_sach() {
    let tam = Tam::tao(&[]);
    let cong = may_xa().await;
    tam.ghi("tu_xa.json", &json!({"modules": [{"id": "tu-xa-a", "ten": "Từ xa A", "tien_to": "txa", "base_url": format!("http://127.0.0.1:{cong}/v1"), "bat": true}]}));
    tam.ghi("bi_mat/tu-xa-a.json", &json!({"api_key": "khoa-dich-gia-0001"}));
    let st = tam.trang_thai();
    st.nha_cung_cap.dang_ky(Arc::new(Gia(Mutex::new(THO.into()))));
    for model in ["gia/mot", "txa/chat-1"] {
        for stream in [false, true] {
            let kq = nhan(&st, model, "mấy giờ", stream).await;
            assert_eq!(kq, ("Bảy giờ ạ.".into(), String::new()), "{model} stream={stream}");
            // Người dùng tự viết thẻ: câu trả lời giữ nguyên từng chữ.
            let kq = nhan(&st, model, "chép lại <think>a</think><|im_end|>", stream).await;
            assert_eq!(kq, (THO.into(), String::new()), "{model} stream={stream}");
        }
    }
}

#[tokio::test]
async fn cong_cu_gia_lap_van_loc_chu_sau_khi_dich() {
    let tam = Tam::tao(&[]);
    let st = tam.trang_thai();
    let gia = Arc::new(Gia(Mutex::default()));
    st.nha_cung_cap.dang_ky(gia.clone());
    for stream in [false, true] {
        for khuon in [false, true] {
            let mut than = json!({
                "model": "gia/mot",
                "stream": stream,
                "messages": [{"role": "user", "content": "trả lời ngắn"}],
                "tools": [{"type": "function", "function": {
                    "name": "gia", "description": "Đọc mẫu", "parameters": {"type": "object", "properties": {}}
                }}]
            });
            let dap = if khuon {
                than["response_format"] = json!({"type": "json_object"});
                "{\"a\":1}"
            } else {
                "Đáp."
            };
            *gia.0.lock().expect("khoá") = format!("<think>\nẩn\n</think>\n{dap}<|im_end|>");
            let (ma, v) = if stream {
                let yc = Request::builder().method("POST").uri("/v1/chat/completions").header("host", "127.0.0.1").header("content-type", "application/json")
                    .header("authorization", format!("Bearer {KHOA_QT}")).body(Body::from(than.to_string())).expect("yêu cầu");
                let r = tao_router(st.clone()).oneshot(yc).await.expect("gọi");
                let ma = r.status().as_u16();
                let s = String::from_utf8(to_bytes(r.into_body(), 1 << 20).await.expect("thân").to_vec()).expect("chữ");
                assert!(s.trim_end().ends_with("data: [DONE]"), "{s}");
                let mut chu = String::new();
                for d in s.lines().filter_map(|d| d.strip_prefix("data: ")).filter(|d| *d != "[DONE]") {
                    let v: Value = serde_json::from_str(d).expect("JSON");
                    let delta = &v["choices"][0]["delta"];
                    assert!(delta.get("reasoning_content").is_none());
                    chu.push_str(delta["content"].as_str().unwrap_or(""));
                }
                (ma, json!({"content": chu}))
            } else {
                let (ma, v) = qt(&st, "POST", "/v1/chat/completions", than).await;
                (ma, v["choices"][0]["message"].clone())
            };
            assert_eq!(ma, 200);
            assert!(v.get("reasoning_content").is_none());
            assert_eq!(v["content"], dap, "stream={stream}, khuôn={khuon}");
        }
    }
}

/// Câu trả lời thật có mã, HTML, bảng, lời bài hát: khách nhận đúng từng chữ.
#[tokio::test]
async fn chu_that_khong_mat_chu_nao() {
    let tam = Tam::tao(&[]);
    let st = tam.trang_thai();
    let gia = Arc::new(Gia(Mutex::default()));
    st.nha_cung_cap.dang_ky(gia.clone());
    let bai_hat = "La la la la.\n".repeat(400);
    for chu in ["Mẫu:\n```xml\n<think>\na\n</think>\n```\n<b>đậm</b> </s>", "| 0 | 0 |\n| 0 | 0 |\n", bai_hat.as_str()] {
        *gia.0.lock().expect("khoá") = chu.to_string();
        for stream in [false, true] {
            assert_eq!(nhan(&st, "gia/mot", "viết giúp", stream).await, (chu.to_string(), String::new()), "stream={stream}");
        }
    }
    let chu = "<think> là thẻ mở, </think> là thẻ đóng.";
    *gia.0.lock().expect("khoá") = chu.to_string();
    for stream in [false, true] {
        assert_eq!(nhan(&st, "gia/mot", "viết giúp", stream).await, (" là thẻ đóng.".into(), String::new()));
        assert_eq!(nhan(&st, "gia/mot", "giải thích <think>", stream).await, (chu.into(), String::new()));
    }
}

/// Khách gọi model lạ: câu lỗi không kể module họ không thấy ở `/v1/models`. Quản trị vẫn thấy đủ tiền tố.
#[tokio::test]
async fn khach_goi_model_la_khong_biet_nha_cai_module_gi() {
    let tam = Tam::tao(&["tro-ly", "dich"]);
    let st = tam.trang_thai();
    st.nha_cung_cap.dang_ky(Arc::new(Gia(Mutex::new("x".into()))));
    assert_eq!(qt(&st, "POST", "/api/modules/tro-ly/cai", json!({"cau_hinh": {}})).await.0, 200);
    let khoa = khoa_khach(&tam);
    let (ma, v) = goi(&st, "GET", "/v1/models", Some(&khoa), json!({})).await;
    assert!(ma == 200 && v.to_string().contains("gia/mot"), "{v}");
    for (duong, than) in [
        ("/v1/chat/completions", json!({"model": "la/khong-co", "messages": [{"role": "user", "content": "chào"}]})),
        ("/v1/embeddings", json!({"model": "la/khong-co", "input": "chào"})),
    ] {
        let (ma, v) = goi(&st, "POST", duong, Some(&khoa), than.clone()).await;
        let tin = v["error"]["message"].as_str().unwrap_or("");
        assert_eq!((ma, v["error"]["code"].as_str()), (404, Some("model_not_found")), "{duong}: {v}");
        assert!(tin.contains("gia/") && !tin.contains("tro_ly"), "{duong}: {tin}");
        let (ma, v) = qt(&st, "POST", duong, than).await;
        let tin = v["error"]["message"].as_str().unwrap_or("");
        assert!(ma == 404 && tin.contains("gia/") && tin.contains("tro_ly/"), "quản trị vẫn thấy đủ, {duong}: {tin}");
    }
    // Đoán trúng tiền tố của module có trong kho mà chưa cấu hình: khách không được xác nhận là nó có mặt.
    let hoi = json!({"model": "dich/x", "messages": [{"role": "user", "content": "chào"}]});
    let (_, v) = goi(&st, "POST", "/v1/chat/completions", Some(&khoa), hoi).await;
    assert!(v["error"]["code"] != "module_not_configured" && !v.to_string().contains("/api/modules"), "{v}");
}
