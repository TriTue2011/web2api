//! Module `viettel-ai` với máy giả trả đúng dạng trong tài liệu của Viettel. Chưa thử với khoá thật.

mod chung_module;

use std::sync::{Arc, Mutex};

use axum::Router;
use axum::body::{Body, Bytes, to_bytes};
use axum::extract::Request;
use axum::http::{HeaderMap, StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use may_chu::{AppState, tao_router};
use serde_json::{Value, json};
use tower::ServiceExt;

use chung_module::{KHOA_QT, Tam, goi, khoa_khach, qt};

const T_HET: &str = "token-gia-het-luot-0001";
const T_TOT: &str = "token-gia-con-luot-0002";
const T_SAI: &str = "token-gia-sai-000000003";
// Hai token mà lúc cài (kiểm bằng câu «xin chào») còn dùng được, sau đó máy giả trả 403 trơn như lớp chặn mạng.
const T_CHAN_A: &str = "token-gia-chan-a-0000005";
const T_CHAN_B: &str = "token-gia-chan-b-0000006";
const HUB: &str = "khoa-gia-model-hub-0001";
const HUB_HAI: &str = "khoa-gia-model-hub-0002";
const ANH: &str = "data:image/png;base64,iVBORw0KGgoH";

type So = Arc<Mutex<Vec<(String, String)>>>;

fn js(ma: u16, v: Value) -> Response {
    (StatusCode::from_u16(ma).expect("mã"), axum::Json(v)).into_response()
}

fn tieng(chu: &'static str) -> Response {
    ([("content-type", "audio/mpeg")], chu).into_response()
}

fn het_luot(giay: &'static str) -> Response {
    (StatusCode::TOO_MANY_REQUESTS, [("retry-after", giay)], axum::Json(json!({"code": 429, "error": {"message": "Hết lượt"}}))).into_response()
}

fn tra(duong: &str, khoa: &str, than: &str) -> Response {
    if let Some(d) = duong.strip_prefix("/model-as-a-service/v1") {
        if khoa != format!("Bearer {HUB}") && khoa != format!("Bearer {HUB_HAI}") {
            return js(401, json!({"error": {"message": "Authentication Error.", "code": "401"}}));
        }
        let v: Value = serde_json::from_str(than).unwrap_or(Value::Null);
        return match d {
            "/models" => js(200, json!({"data": [{"id": "VAI-1.3"}, {"id": "vai-tts"}, {"id": "vai/VT-Embed-1B-v2"}, {"id": "BAAI/bge-reranker-v2-m3"}]})),
            "/audio/speech" if v["input"] == "lỗi rồi hết" && khoa == format!("Bearer {HUB}") => js(500, json!({"error": {"message": "Lỗi máy chủ"}})),
            "/audio/speech" if v["input"] == "lỗi rồi hết" => het_luot("30"),
            "/audio/speech" if v["input"] == "hết cả hai" => het_luot(if khoa == format!("Bearer {HUB}") { "30" } else { "10" }),
            "/audio/speech" if v["input"] == "hẹn quá trần" => het_luot("900"),
            "/audio/speech" if v["input"] == "hẹn dài" => het_luot("180"),
            "/audio/speech" if v["input"] == "còn một" && khoa == format!("Bearer {HUB}") => het_luot("30"),
            // Model Hub thật trả 500 khi thiếu giọng.
            "/audio/speech" if v["voice"].is_null() => js(500, json!({"error": {"message": "voice"}})),
            "/audio/speech" => tieng("HUB"),
            "/audio/transcriptions" if khoa == format!("Bearer {HUB_HAI}") => het_luot("10"),
            "/audio/transcriptions" => js(200, json!({"text": "từ hub"})),
            "/chat/completions" => js(200, json!({"id": "x", "object": "chat.completion", "choices": [{"index": 0, "message": {"role": "assistant", "content": "chào"}, "finish_reason": "stop"}]})),
            "/ocr" => js(200, json!({"pages": [{"markdown": "Biển số: 30A"}, {"markdown": "trang 2"}]})),
            _ => js(404, json!({"detail": "Not Found"})),
        };
    }
    let het = than.contains(T_HET);
    match duong {
        _ if than.contains(T_SAI) => js(200, json!({"code": 401, "vi_message": format!("Token {T_SAI} không hợp lệ")})),
        // 403 trơn (không mã cấu trúc): giống lớp chặn mạng/vùng, không nói gì về token.
        "/tts/speech_synthesis" if (than.contains(T_CHAN_A) || than.contains(T_CHAN_B)) && !than.contains("xin chào") => {
            js(403, json!({"code": 403, "vi_message": "Forbidden"}))
        }
        "/tts/speech_synthesis" if than.contains("lỗi rồi hết") && !het => js(500, json!({"code": 500})),
        "/tts/speech_synthesis" if than.contains("hẹn dài") => het_luot("120"),
        "/tts/speech_synthesis" if than.contains("hẹn riêng") && het => het_luot("120"),
        "/tts/speech_synthesis" if than.contains("hẹn riêng") => {
            (StatusCode::PAYMENT_REQUIRED, [("retry-after", "10")], axum::Json(json!({"code": 402}))).into_response()
        }
        "/tts/speech_synthesis" if than.contains("hết gói") => {
            (StatusCode::PAYMENT_REQUIRED, [("retry-after", "7200")], axum::Json(json!({"code": 402}))).into_response()
        }
        "/tts/speech_synthesis" if than.contains("hết cả hai") => het_luot(if het { "30" } else { "10" }),
        "/tts/speech_synthesis" if het && than.contains("còn một") => het_luot("30"),
        // Lúc cài token này còn lượt, sau đó mới hết.
        "/tts/speech_synthesis" if het && !than.contains("xin chào") => js(429, json!({"code": 429, "vi_message": "Hết lượt"})),
        "/tts/speech_synthesis" => tieng("TRAI-NGHIEM"),
        "/asr/recognize" if het => (StatusCode::PAYMENT_REQUIRED, [("retry-after", "10")], axum::Json(json!({"message": "Hết lượt"}))).into_response(),
        "/asr/recognize" => js(200, json!({"code": 200, "message": "SUCCESS", "response": {"result": [{"transcript": "xin"}, {"transcript": "chào"}]}})),
        "/plate/detect_plate" => js(200, json!({"confident": 0.98, "number": "30A-000.00"})),
        _ => js(404, json!({"detail": "Not Found"})),
    }
}

async fn may() -> (String, So) {
    let tai = tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("mở cổng");
    let goc = format!("http://{}", tai.local_addr().expect("địa chỉ"));
    let so: So = Arc::default();
    let s = so.clone();
    let app = Router::new().fallback(move |uri: Uri, dau: HeaderMap, than: Bytes| {
        let s = s.clone();
        async move {
            let khoa = dau.get("authorization").and_then(|v| v.to_str().ok()).unwrap_or("").to_string();
            let than = String::from_utf8_lossy(&than).into_owned();
            if uri.path() == "/model-as-a-service/v1/audio/speech" && khoa == format!("Bearer {HUB_HAI}") && than.contains("hết cả hai") {
                tokio::time::sleep(std::time::Duration::from_millis(1100)).await;
            }
            let r = tra(uri.path(), &khoa, &than);
            s.lock().expect("khoá").push((uri.to_string(), than));
            r
        }
    });
    tokio::spawn(async move { axum::serve(tai, app).await });
    (goc, so)
}

fn da_goi(so: &So, duong: &str) -> Vec<String> {
    so.lock().expect("khoá").iter().filter(|g| g.0 == duong).map(|g| g.1.clone()).collect()
}

async fn cai(st: &AppState, goc: &str, ch: Value) -> (u16, Value) {
    let mut ch = ch;
    ch["goc_thu"] = json!(goc);
    qt(st, "POST", "/api/modules/viettel-ai/cai", json!({"cau_hinh": ch})).await
}

async fn tho(st: &AppState, duong: &str, kieu: &str, khoa: &str, than: Vec<u8>) -> (u16, String, String) {
    let b = Request::builder().method("POST").uri(duong).header("host", "127.0.0.1").header("content-type", kieu).header("authorization", format!("Bearer {khoa}"));
    let r = tao_router(st.clone()).oneshot(b.body(Body::from(than)).expect("yêu cầu")).await.expect("gọi");
    let ma = r.status().as_u16();
    let kieu = r.headers().get("content-type").and_then(|v| v.to_str().ok()).unwrap_or("").to_string();
    (ma, kieu, String::from_utf8_lossy(&to_bytes(r.into_body(), 4 << 20).await.expect("thân")).into_owned())
}

async fn doc(st: &AppState, them: Value) -> (u16, String, String) {
    let mut v = json!({"model": "viettel-ai/vai-tts", "input": "chào cả nhà", "voice": "alloy"});
    v.as_object_mut().expect("đối tượng").extend(them.as_object().cloned().unwrap_or_default());
    tho(st, "/v1/audio/speech", "application/json", KHOA_QT, v.to_string().into_bytes()).await
}

async fn nghe(st: &AppState, khoa: &str) -> (u16, String, String) {
    let than = "--R\r\nContent-Disposition: form-data; name=\"model\"\r\n\r\nviettel-ai/vai-stt\r\n--R\r\nContent-Disposition: form-data; name=\"file\"; filename=\"ghi-am-rieng.wav\"\r\nContent-Type: audio/wav\r\n\r\nRIFF\r\n--R--\r\n";
    tho(st, "/v1/audio/transcriptions", "multipart/form-data; boundary=R", khoa, than.as_bytes().to_vec()).await
}

fn hoi(model: &str, anh: bool) -> Value {
    let mut khoi = vec![json!({"type": "text", "text": "đọc giúp"})];
    if anh {
        khoi.push(json!({"type": "image_url", "image_url": {"url": ANH}}));
    }
    json!({"model": format!("viettel-ai/{model}"), "messages": [{"role": "user", "content": khoi}]})
}

async fn doc_co_tieu_de(st: &AppState, chu: &str) -> Response {
    let than = json!({"model": "viettel-ai/vai-tts", "input": chu});
    let yc = Request::builder().method("POST").uri("/v1/audio/speech")
        .header("host", "127.0.0.1").header("content-type", "application/json")
        .header("authorization", format!("Bearer {KHOA_QT}"))
        .body(Body::from(than.to_string())).expect("yêu cầu");
    tao_router(st.clone()).oneshot(yc).await.expect("gọi")
}

#[tokio::test]
async fn hai_khoa_429_tra_retry_after_ngan_nhat_con_khoa_song_thi_khong_gan() {
    let (goc, so) = may().await;
    for (ch, duong, giay) in [
        (json!({"api_keys": [HUB, HUB_HAI]}), "/model-as-a-service/v1/audio/speech", "10"),
        (json!({"token_trai_nghiem": [T_HET, T_TOT]}), "/tts/speech_synthesis", "60"),
    ] {
        for (chu, ma) in [("hết cả hai", 429), ("còn một", 200)] {
            let tam = Tam::tao(&["viettel-ai"]);
            let st = tam.trang_thai();
            assert_eq!(cai(&st, &goc, ch.clone()).await.0, 200);
            // Khoá Hub từng đọc được: lời hẹn tính từ lúc nhận phản hồi, dù nguồn trả chậm.
            if ch.get("api_keys").is_some() {
                for _ in 0..2 {
                    assert_eq!(doc_co_tieu_de(&st, "đọc thử").await.status(), StatusCode::OK);
                }
            }
            let truoc = da_goi(&so, duong).len();
            let r = doc_co_tieu_de(&st, chu).await;
            assert_eq!(r.status().as_u16(), ma, "{duong}: {chu}");
            assert_eq!(da_goi(&so, duong).len(), truoc + 2, "phải thử cả hai khoá");
            let cho = r.headers().get("retry-after").and_then(|v| v.to_str().ok());
            assert_eq!(cho, (ma == 429).then_some(giay), "{duong}: {chu}");
            if ma == 429 {
                let lai = doc_co_tieu_de(&st, chu).await;
                assert_eq!(lai.status(), StatusCode::TOO_MANY_REQUESTS);
                assert_eq!(lai.headers()["retry-after"], giay);
                assert_eq!(da_goi(&so, duong).len(), truoc + 2);
            }
        }
    }
}

#[tokio::test]
async fn khoa_hub_chua_tung_doc_duoc_nghi_dai() {
    let (goc, so) = may().await;
    let tam = Tam::tao(&["viettel-ai"]);
    let st = tam.trang_thai();
    assert_eq!(cai(&st, &goc, json!({"api_keys": [HUB, HUB_HAI]})).await.0, 200);
    let r = doc_co_tieu_de(&st, "hết cả hai").await;
    assert_eq!(r.status(), StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(r.headers()["retry-after"], "86399");
    // Lượt sau không gọi nguồn: sổ vẫn giữ luật nghỉ 24 giờ.
    let lai = doc_co_tieu_de(&st, "hết cả hai").await;
    assert_eq!(lai.status(), StatusCode::TOO_MANY_REQUESTS);
    let con = lai.headers()["retry-after"].to_str().expect("tiêu đề").parse::<u64>().expect("số giây");
    assert!((86398..=86400).contains(&con), "nghỉ 24 giờ: {con}");
    assert_eq!(da_goi(&so, "/model-as-a-service/v1/audio/speech").len(), 2);
}

#[tokio::test]
async fn khoa_hub_hen_qua_tran_nghi() {
    let (goc, so) = may().await;
    let tam = Tam::tao(&["viettel-ai"]);
    let st = tam.trang_thai();
    assert_eq!(cai(&st, &goc, json!({"api_keys": [HUB]})).await.0, 200);
    assert_eq!(doc_co_tieu_de(&st, "đọc thử").await.status(), StatusCode::OK);
    for _ in 0..2 {
        let r = doc_co_tieu_de(&st, "hẹn quá trần").await;
        assert_eq!(r.status(), StatusCode::TOO_MANY_REQUESTS);
        assert_eq!(r.headers()["retry-after"], "900");
    }
    assert_eq!(da_goi(&so, "/model-as-a-service/v1/audio/speech").len(), 2);
}

#[tokio::test]
async fn khoa_hub_loi_may_chu_van_duoc_thu_ngay() {
    let (goc, so) = may().await;
    let tam = Tam::tao(&["viettel-ai"]);
    let st = tam.trang_thai();
    assert_eq!(cai(&st, &goc, json!({"api_keys": [HUB, HUB_HAI]})).await.0, 200);
    let r = doc_co_tieu_de(&st, "lỗi rồi hết").await;
    assert_eq!(r.status(), StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(r.headers()["retry-after"], "1");
    assert_eq!(doc_co_tieu_de(&st, "đọc thử").await.status(), StatusCode::OK);
    assert_eq!(da_goi(&so, "/model-as-a-service/v1/audio/speech").len(), 3);
}

#[tokio::test]
async fn token_khong_nghi_thi_khong_bat_khach_cho_hub() {
    let (goc, so) = may().await;
    for (token, chu) in [
        (vec![T_CHAN_A], "hết cả hai"),
        (vec![T_TOT], "lỗi rồi hết"),
        (vec![T_HET, T_TOT], "lỗi rồi hết"),
    ] {
        let tam = Tam::tao(&["viettel-ai"]);
        let st = tam.trang_thai();
        assert_eq!(cai(&st, &goc, json!({"token_trai_nghiem": token, "api_keys": [HUB_HAI]})).await.0, 200);
        let truoc = da_goi(&so, "/tts/speech_synthesis").len();
        let hub = da_goi(&so, "/model-as-a-service/v1/audio/speech").len();
        for _ in 0..2 {
            let r = doc_co_tieu_de(&st, chu).await;
            assert_eq!(r.status(), StatusCode::TOO_MANY_REQUESTS);
            assert_eq!(r.headers()["retry-after"], "1");
        }
        assert_eq!(da_goi(&so, "/tts/speech_synthesis").len(), truoc + token.len() + 1);
        assert_eq!(da_goi(&so, "/model-as-a-service/v1/audio/speech").len(), hub + 1);
    }
}

#[tokio::test]
async fn token_429_hen_dai_hon_so_nghi() {
    let (goc, so) = may().await;
    let tam = Tam::tao(&["viettel-ai"]);
    let st = tam.trang_thai();
    assert_eq!(cai(&st, &goc, json!({"token_trai_nghiem": [T_TOT]})).await.0, 200);
    let truoc = da_goi(&so, "/tts/speech_synthesis").len();
    for _ in 0..2 {
        let r = doc_co_tieu_de(&st, "hẹn dài").await;
        assert_eq!(r.status(), StatusCode::TOO_MANY_REQUESTS);
        assert_eq!(r.headers()["retry-after"], "120");
    }
    assert_eq!(da_goi(&so, "/tts/speech_synthesis").len(), truoc + 1);
}

#[tokio::test]
async fn token_lay_han_muon_hon_tung_khoa_roi_moi_chon_han_som() {
    let (goc, so) = may().await;
    for (token, chu, giay) in [
        (vec![T_HET, T_TOT], "hẹn riêng", "120"),
        (vec![T_TOT], "hết gói", "7200"),
    ] {
        let tam = Tam::tao(&["viettel-ai"]);
        let st = tam.trang_thai();
        assert_eq!(cai(&st, &goc, json!({"token_trai_nghiem": token})).await.0, 200);
        let truoc = da_goi(&so, "/tts/speech_synthesis").len();
        for _ in 0..2 {
            let r = doc_co_tieu_de(&st, chu).await;
            assert_eq!(r.status(), StatusCode::TOO_MANY_REQUESTS);
            assert_eq!(r.headers()["retry-after"], giay);
        }
        assert_eq!(da_goi(&so, "/tts/speech_synthesis").len(), truoc + token.len());
    }
}

#[tokio::test]
async fn hub_khong_rut_ngan_loi_hen_dai_cua_token() {
    let (goc, so) = may().await;
    let tam = Tam::tao(&["viettel-ai"]);
    let st = tam.trang_thai();
    assert_eq!(cai(&st, &goc, json!({"token_trai_nghiem": [T_TOT], "api_keys": [HUB]})).await.0, 200);
    let truoc = da_goi(&so, "/tts/speech_synthesis").len();
    for _ in 0..2 {
        let r = doc_co_tieu_de(&st, "hẹn dài").await;
        assert_eq!(r.status(), StatusCode::TOO_MANY_REQUESTS);
        assert_eq!(r.headers()["retry-after"], "120");
    }
    assert_eq!(da_goi(&so, "/tts/speech_synthesis").len(), truoc + 1);
    assert_eq!(da_goi(&so, "/model-as-a-service/v1/audio/speech").len(), 1);
}

#[tokio::test]
async fn hai_nguon_het_luot_lay_han_som_nhat_theo_viec() {
    let (goc, so) = may().await;
    let tam = Tam::tao(&["viettel-ai"]);
    let st = tam.trang_thai();
    assert_eq!(cai(&st, &goc, json!({"token_trai_nghiem": [T_HET], "api_keys": [HUB_HAI]})).await.0, 200);
    let r = doc_co_tieu_de(&st, "hết cả hai").await;
    assert_eq!(r.status(), StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(r.headers()["retry-after"], "59");
    let lai = doc_co_tieu_de(&st, "hết cả hai").await;
    assert_eq!(lai.status(), StatusCode::TOO_MANY_REQUESTS);
    let con = lai.headers()["retry-after"].to_str().expect("tiêu đề").parse::<u64>().expect("số giây");
    assert!((58..=59).contains(&con), "phải trừ thời gian chờ Hub: {con}");
    assert_eq!(da_goi(&so, "/model-as-a-service/v1/audio/speech").len(), 1);

    let than = "--R\r\nContent-Disposition: form-data; name=\"model\"\r\n\r\nviettel-ai/vai-stt\r\n--R\r\nContent-Disposition: form-data; name=\"file\"; filename=\"thu.wav\"\r\nContent-Type: audio/wav\r\n\r\nRIFF\r\n--R--\r\n";
    for giay in ["3600", "3600"] {
        let yc = Request::builder().method("POST").uri("/v1/audio/transcriptions")
            .header("host", "127.0.0.1").header("content-type", "multipart/form-data; boundary=R")
            .header("authorization", format!("Bearer {KHOA_QT}"))
            .body(Body::from(than)).expect("yêu cầu");
        let r = tao_router(st.clone()).oneshot(yc).await.expect("gọi");
        assert_eq!(r.status(), StatusCode::TOO_MANY_REQUESTS);
        assert_eq!(r.headers()["retry-after"], giay);
    }
    assert_eq!(da_goi(&so, "/asr/recognize").len(), 1);
    assert_eq!(da_goi(&so, "/model-as-a-service/v1/audio/transcriptions").len(), 1);
}

#[tokio::test]
async fn token_429_thieu_retry_after_dung_so_nghi_cua_viec() {
    let (goc, so) = may().await;
    let tam = Tam::tao(&["viettel-ai"]);
    let st = tam.trang_thai();
    assert_eq!(cai(&st, &goc, json!({"token_trai_nghiem": [T_HET]})).await.0, 200);
    let truoc = da_goi(&so, "/tts/speech_synthesis").len();
    for _ in 0..2 {
        let r = doc_co_tieu_de(&st, "đọc thử").await;
        assert_eq!(r.status(), StatusCode::TOO_MANY_REQUESTS);
        let cho = r.headers().get("retry-after").and_then(|v| v.to_str().ok()).and_then(|s| s.parse::<u64>().ok());
        assert!(cho.is_some_and(|n| (1..=60).contains(&n)), "thời gian nghỉ: {cho:?}");
    }
    assert_eq!(da_goi(&so, "/tts/speech_synthesis").len(), truoc + 1);
}

#[tokio::test]
async fn goi_trai_nghiem_truoc_roi_model_hub() {
    let (goc, so) = may().await;
    let tam = Tam::tao(&["viettel-ai"]);
    let khach = khoa_khach(&tam);
    let st = tam.trang_thai();
    let (ma, v) = cai(&st, &goc, json!({"token_trai_nghiem": [T_SAI, T_HET, T_TOT], "api_keys": [HUB]})).await;
    let ok: Vec<bool> = v["ket_qua_tung_khoa"].as_array().into_iter().flatten().map(|k| k["ok"] == true).collect();
    assert_eq!((ma, ok), (200, vec![true, false, true, true]), "{v}");
    assert!(!v.to_string().contains(T_SAI), "lời báo lỗi của Viettel chép lại token thì phải che: {v}");
    assert!(!tam.doc("bi_mat/viettel-ai.json").contains(T_SAI), "token sai không được giữ");

    // Token hết lượt nhường token kế và nghỉ; giọng lạ của khách chuẩn OpenAI đổi về giọng có thật.
    for _ in 0..2 {
        assert_eq!(doc(&st, Value::Null).await, (200, "audio/mpeg".into(), "TRAI-NGHIEM".into()));
    }
    let gui: Vec<Value> = da_goi(&so, "/tts/speech_synthesis").iter().skip(3).map(|t| serde_json::from_str(t).expect("JSON")).collect();
    assert_eq!(gui.iter().map(|v| v["token"].as_str().unwrap_or("")).collect::<Vec<_>>(), [T_HET, T_TOT, T_TOT]);
    assert_eq!((&gui[1]["voice"], &gui[1]["tts_return_option"]), (&json!("hn-quynhanh"), &json!(3)));
    // Dạng gói Trải nghiệm không có thì sang Model Hub, kèm giọng.
    assert_eq!(doc(&st, json!({"response_format": "opus"})).await.2, "HUB");

    // Nghe: hạn mức tính riêng từng việc nên token vừa hết lượt đọc vẫn được thử; tên tệp của khách không gửi đi.
    let (ma, _, chu) = nghe(&st, KHOA_QT).await;
    assert_eq!((ma, serde_json::from_str::<Value>(&chu).expect("JSON")), (200, json!({"text": "xin chào"})));
    let gui = da_goi(&so, "/asr/recognize");
    assert!(gui.len() == 2 && gui.iter().all(|t| !t.contains("ghi-am-rieng") && t.contains("am-thanh.wav")));

    // Ảnh: biển số, giấy tờ; thiếu ảnh thì nói thiếu ảnh. Model khác là trò chuyện của Model Hub.
    let chat = async |m: &str, anh: bool| qt(&st, "POST", "/v1/chat/completions", hoi(m, anh)).await;
    let chu = |v: &Value| v["choices"][0]["message"]["content"].as_str().unwrap_or("").to_string();
    let (ma, v) = chat("bien-so", true).await;
    assert!(ma == 200 && chu(&v).contains("30A-000.00") && chu(&v).contains("0.98"), "{v}");
    assert_eq!(chu(&chat("car_registration", true).await.1), "Biển số: 30A\n\ntrang 2");
    let gui: Value = serde_json::from_str(&da_goi(&so, "/model-as-a-service/v1/ocr")[0]).expect("JSON");
    assert_eq!(gui, json!({"model": "car_registration", "document": {"type": "image_url", "image_url": ANH}}));
    let (ma, v) = chat("bien-so", false).await;
    assert_eq!((ma, v["error"]["code"].as_str()), (400, Some("missing_image")), "{v}");
    assert_eq!(chu(&chat("VAI-1.3", false).await.1), "chào");

    // Mỗi model khai đúng việc của nó.
    let mut ds = Vec::new();
    for _ in 0..50 {
        let (_, v) = qt(&st, "GET", "/v1/models", Value::Null).await;
        ds = v["data"].as_array().into_iter().flatten().filter_map(|m| m["id"].as_str().map(str::to_string)).collect();
        if ds.iter().any(|m| m.ends_with("VAI-1.3")) {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    for m in ["VAI-1.3", "vai-tts", "vai-stt", "vai/VT-Embed-1B-v2", "bien-so", "car_registration"] {
        assert_eq!(ds.iter().filter(|d| **d == format!("viettel-ai/{m}")).count(), 1, "{m}: {ds:?}");
    }

    // Không khoá thì 401; khách không cài được module.
    assert_eq!(goi(&st, "POST", "/v1/audio/speech", None, json!({"model": "viettel-ai/vai-tts", "input": "a"})).await.0, 401);
    assert_eq!(nghe(&st, "khoa-la").await.0, 401);
    let (ma, _) = goi(&st, "POST", "/api/modules/viettel-ai/cai", Some(&khach), json!({"cau_hinh": {"api_keys": [HUB]}})).await;
    assert!(ma == 401 || ma == 403, "{ma}");
}

#[tokio::test]
async fn chi_co_mot_nguon() {
    let (goc, so) = may().await;
    let tam = Tam::tao(&["viettel-ai"]);
    let st = tam.trang_thai();
    for ch in [json!({}), json!({"token_trai_nghiem": [T_SAI]})] {
        let (ma, v) = cai(&st, &goc, ch).await;
        assert_eq!(ma, 400, "{v}");
    }

    // Chỉ có gói Trải nghiệm: việc cần Model Hub thì nói cần khoá nào.
    assert_eq!(cai(&st, &goc, json!({"token_trai_nghiem": [T_HET]})).await.0, 200);
    let (ma, v) = qt(&st, "POST", "/v1/chat/completions", hoi("VAI-1.3", false)).await;
    assert!(ma == 501 && v.to_string().contains("Model Hub"), "{ma} {v}");
    // Hết lượt: lần đầu trả lời của Viettel, lần sau không gọi lại.
    assert_eq!(doc(&st, Value::Null).await.0, 429);
    let truoc = da_goi(&so, "/tts/speech_synthesis").len();
    assert_eq!(doc(&st, Value::Null).await.0, 429);
    assert_eq!(da_goi(&so, "/tts/speech_synthesis").len(), truoc);

    // Chỉ có Model Hub.
    let tam = Tam::tao(&["viettel-ai"]);
    let st = tam.trang_thai();
    assert_eq!(cai(&st, &goc, json!({"api_keys": [HUB]})).await.0, 200);
    assert_eq!(doc(&st, Value::Null).await.2, "HUB");
    assert!(nghe(&st, KHOA_QT).await.2.contains("từ hub"));
    let (ma, v) = qt(&st, "POST", "/v1/chat/completions", hoi("bien-so", true)).await;
    assert!(ma == 501 && v.to_string().contains("Trải nghiệm"), "{ma} {v}");
}

/// Token đã gọi (theo thứ tự) cho việc đọc, bỏ `bo_qua` lượt đầu (các lượt kiểm khi cài).
fn token_da_goi_doc(so: &So, bo_qua: usize) -> Vec<String> {
    da_goi(so, "/tts/speech_synthesis")
        .iter()
        .skip(bo_qua)
        .map(|t| serde_json::from_str::<Value>(t).expect("JSON")["token"].as_str().unwrap_or("").to_string())
        .collect()
}

#[tokio::test]
async fn token_403_tron_chi_nghi_khi_token_sau_doc_duoc() {
    let (goc, so) = may().await;
    let tam = Tam::tao(&["viettel-ai"]);
    let st = tam.trang_thai();
    assert_eq!(cai(&st, &goc, json!({"token_trai_nghiem": [T_CHAN_A, T_TOT]})).await.0, 200);
    let truoc = da_goi(&so, "/tts/speech_synthesis").len();
    for _ in 0..2 {
        assert_eq!(doc(&st, Value::Null).await, (200, "audio/mpeg".into(), "TRAI-NGHIEM".into()));
    }
    // Lượt 1: A bị 403 rồi T_TOT đọc được ⇒ lúc đó mới cho A nghỉ; lượt 2 không gọi A nữa.
    assert_eq!(token_da_goi_doc(&so, truoc), [T_CHAN_A, T_TOT, T_TOT]);
}

#[tokio::test]
async fn moi_token_cung_403_tron_thi_khong_token_nao_bi_ghi_nghi() {
    let (goc, so) = may().await;
    let tam = Tam::tao(&["viettel-ai"]);
    let st = tam.trang_thai();
    assert_eq!(cai(&st, &goc, json!({"token_trai_nghiem": [T_CHAN_A, T_CHAN_B]})).await.0, 200);
    let truoc = da_goi(&so, "/tts/speech_synthesis").len();
    for _ in 0..2 {
        let (ma, _, than) = doc(&st, Value::Null).await;
        assert_eq!(ma, 502, "{than}");
        assert!(than.contains("upstream_forbidden"), "mọi token cùng 403 phải báo upstream_forbidden: {than}");
        assert!(!than.contains(T_CHAN_A) && !than.contains(T_CHAN_B), "lộ token: {than}");
    }
    // Không ai bị đánh dấu: lượt 2 vẫn thử lại cả hai token (trước đây lượt 2 trả 429 «đang nghỉ» mà không gọi).
    assert_eq!(token_da_goi_doc(&so, truoc), [T_CHAN_A, T_CHAN_B, T_CHAN_A, T_CHAN_B]);
}

#[tokio::test]
async fn token_403_roi_token_sau_het_luot_thi_token_403_khong_bi_ghi() {
    let (goc, so) = may().await;
    let tam = Tam::tao(&["viettel-ai"]);
    let st = tam.trang_thai();
    assert_eq!(cai(&st, &goc, json!({"token_trai_nghiem": [T_CHAN_A, T_HET]})).await.0, 200);
    let truoc = da_goi(&so, "/tts/speech_synthesis").len();
    let r = doc_co_tieu_de(&st, "đọc thử").await;
    assert_eq!(r.status(), StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(r.headers()["retry-after"], "1");
    assert_eq!(doc(&st, Value::Null).await.0, 502);
    // T_HET (429) nghỉ ngay; T_CHAN_A chưa có bằng chứng nên lượt 2 vẫn được thử lại.
    assert_eq!(token_da_goi_doc(&so, truoc), [T_CHAN_A, T_HET, T_CHAN_A]);
}
