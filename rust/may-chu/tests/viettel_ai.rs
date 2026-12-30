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
// Lúc kiểm khi cài còn đọc được, sau đó Viettel trả trang HTML bảo trì với HTTP 200.
const T_BAO_TRI: &str = "token-gia-bao-tri-000007";
// Luôn trả HTTP 200 với thân rỗng, kể cả lúc kiểm khi cài.
const T_RONG: &str = "token-gia-than-rong-00008";
const HUB: &str = "khoa-gia-model-hub-0001";
const HUB_B: &str = "khoa-gia-model-hub-0002";
const ANH: &str = "data:image/png;base64,iVBORw0KGgoH";

type So = Arc<Mutex<Vec<(String, String)>>>;

fn js(ma: u16, v: Value) -> Response {
    (StatusCode::from_u16(ma).expect("mã"), axum::Json(v)).into_response()
}

fn tieng(chu: &'static str) -> Response {
    ([("content-type", "audio/mpeg")], chu).into_response()
}

/// Một khung MP3 hợp lệ đủ dữ liệu (MPEG 2.5 Layer III, 8 kbps, 8000 Hz, dài 72 byte) chứa chữ nhận diện.
fn khung_mp3(chu: &str) -> Vec<u8> {
    let mut ra = [b"\xff\xe3\x18\0".as_slice(), chu.as_bytes()].concat();
    ra.resize(72, 0);
    ra
}

/// Tiếng của gói Trải nghiệm: khung MP3 hợp lệ để qua phép xác thực dạng âm thanh.
fn tieng_mp3(chu: &'static str) -> Response {
    ([("content-type", "audio/mpeg")], khung_mp3(chu)).into_response()
}

fn tra(duong: &str, khoa: &str, than: &str) -> Response {
    if let Some(d) = duong.strip_prefix("/model-as-a-service/v1") {
        let khoa_b = khoa == format!("Bearer {HUB_B}");
        if khoa != format!("Bearer {HUB}") && !khoa_b {
            return js(401, json!({"error": {"message": "Authentication Error.", "code": "401"}}));
        }
        let v: Value = serde_json::from_str(than).unwrap_or(Value::Null);
        if d == "/audio/speech" {
            let hen = match v["input"].as_str() {
                Some("hết lượt") => Some(if khoa_b { "10" } else { "30" }),
                Some("lỗi rồi hết lượt") if !khoa_b => return js(503, json!({"error": {"message": "Bảo trì"}})),
                Some("lỗi rồi hết lượt") => Some("600"),
                Some("hết nghỉ giữa lượt") => Some(if khoa_b { "600" } else { "1" }),
                Some("hẹn dài") => Some("900"),
                Some("còn một khoá") if !khoa_b => Some("30"),
                _ => None,
            };
            if let Some(hen) = hen {
                let mut r = js(429, json!({"error": {"message": "Hết lượt ở Hub", "code": "rate_limit_exceeded"}}));
                r.headers_mut().insert("retry-after", hen.parse().expect("tiêu đề"));
                return r;
            }
        }
        return match d {
            "/models" => js(200, json!({"data": [{"id": "VAI-1.3"}, {"id": "vai-tts"}, {"id": "vai/VT-Embed-1B-v2"}, {"id": "BAAI/bge-reranker-v2-m3"}]})),
            // Model Hub thật trả 500 khi thiếu giọng.
            "/audio/speech" if v["voice"].is_null() => js(500, json!({"error": {"message": "voice"}})),
            "/audio/speech" => tieng("HUB"),
            "/audio/transcriptions" if than.contains("HUB-HET-429") => {
                let mut r = js(429, json!({"error": {"message": "Hết lượt ở Hub", "code": "rate_limit_exceeded"}}));
                r.headers_mut().insert("retry-after", "900".parse().expect("tiêu đề"));
                r
            }
            // Yêu cầu srt thì Hub trả phụ đề SRT thật, không trả JSON thay thế.
            "/audio/transcriptions" if than.contains("srt") => {
                ([("content-type", "text/plain; charset=utf-8")], "1\n00:00:00,000 --> 00:00:01,000\ntừ hub\n").into_response()
            }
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
        // Lúc cài token này còn lượt, sau đó mới hết.
        "/tts/speech_synthesis" if het && !than.contains("xin chào") => js(429, json!({"code": 429, "vi_message": "Hết lượt"})),
        "/tts/speech_synthesis" if than.contains(T_BAO_TRI) && !than.contains("xin chào") => {
            ([("content-type", "text/html")], "<html><body>Bảo trì hệ thống</body></html>").into_response()
        }
        "/tts/speech_synthesis" if than.contains(T_RONG) => tieng(""),
        "/tts/speech_synthesis" => tieng_mp3("TRAI-NGHIEM"),
        "/asr/recognize" if than.contains("NGHE-HET-429") => js(429, json!({"code": 429, "message": "Hết lượt"})),
        "/asr/recognize" if het => js(402, json!({"message": "Hết lượt"})),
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
            if khoa == format!("Bearer {HUB_B}") && than.contains("hết nghỉ giữa lượt") {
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

async fn phan_hoi(st: &AppState, duong: &str, kieu: &str, khoa: &str, than: Vec<u8>) -> Response {
    let b = Request::builder().method("POST").uri(duong).header("host", "127.0.0.1").header("content-type", kieu).header("authorization", format!("Bearer {khoa}"));
    tao_router(st.clone()).oneshot(b.body(Body::from(than)).expect("yêu cầu")).await.expect("gọi")
}

async fn tho(st: &AppState, duong: &str, kieu: &str, khoa: &str, than: Vec<u8>) -> (u16, String, String) {
    let r = phan_hoi(st, duong, kieu, khoa, than).await;
    let ma = r.status().as_u16();
    let kieu = r.headers().get("content-type").and_then(|v| v.to_str().ok()).unwrap_or("").to_string();
    (ma, kieu, String::from_utf8_lossy(&to_bytes(r.into_body(), 4 << 20).await.expect("thân")).into_owned())
}

async fn doc(st: &AppState, them: Value) -> (u16, String, String) {
    let mut v = json!({"model": "viettel-ai/vai-tts", "input": "chào cả nhà", "voice": "alloy"});
    v.as_object_mut().expect("đối tượng").extend(them.as_object().cloned().unwrap_or_default());
    tho(st, "/v1/audio/speech", "application/json", KHOA_QT, v.to_string().into_bytes()).await
}

/// Đọc mặc định, giữ nguyên thân byte để so toàn bộ tiếng trả về.
async fn doc_bytes(st: &AppState) -> (u16, String, Vec<u8>) {
    let v = json!({"model": "viettel-ai/vai-tts", "input": "chào cả nhà", "voice": "alloy"});
    let r = phan_hoi(st, "/v1/audio/speech", "application/json", KHOA_QT, v.to_string().into_bytes()).await;
    let ma = r.status().as_u16();
    let kieu = r.headers().get("content-type").and_then(|v| v.to_str().ok()).unwrap_or("").to_string();
    (ma, kieu, to_bytes(r.into_body(), 4 << 20).await.expect("thân").to_vec())
}

async fn doc_co_tieu_de(st: &AppState, chu: &str) -> Response {
    let v = json!({"model": "viettel-ai/vai-tts", "input": chu});
    phan_hoi(st, "/v1/audio/speech", "application/json", KHOA_QT, v.to_string().into_bytes()).await
}

fn kiem_hen(r: &Response, han: u64) -> u64 {
    assert_eq!(r.status(), StatusCode::TOO_MANY_REQUESTS);
    let giay = r.headers().get("retry-after").expect("có Retry-After")
        .to_str().expect("chuỗi").parse::<u64>().expect("số giây");
    assert!((han - 2..=han).contains(&giay), "nhận {giay} s, hạn {han} s");
    giay
}

#[tokio::test]
async fn khoa_429_hen_theo_so_nghi_cua_viec() {
    let (goc, _) = may().await;
    for (da_dung, chu, han) in [
        (true, "hết lượt", 10),
        (true, "hẹn dài", 600),
        (false, "hết lượt", 10),
    ] {
        let tam = Tam::tao(&["viettel-ai"]);
        let st = tam.trang_thai();
        assert_eq!(cai(&st, &goc, json!({"api_keys": [HUB, HUB_B]})).await.0, 200);
        if da_dung {
            for _ in 0..2 {
                assert_eq!(doc(&st, Value::Null).await.0, 200);
            }
        }
        // Lượt đầu vừa hết khoá; lượt sau mọi khoá đã nghỉ.
        for _ in 0..2 {
            kiem_hen(&doc_co_tieu_de(&st, chu).await, han);
        }
    }
}

#[tokio::test]
async fn khoa_429_con_khoa_khong_nghi_hoac_vua_het_nghi() {
    let (goc, so) = may().await;
    for (chu, da_dung) in [("lỗi rồi hết lượt", false), ("hết nghỉ giữa lượt", true)] {
        let tam = Tam::tao(&["viettel-ai"]);
        let st = tam.trang_thai();
        assert_eq!(cai(&st, &goc, json!({"api_keys": [HUB, HUB_B]})).await.0, 200);
        if da_dung {
            for _ in 0..2 {
                assert_eq!(doc(&st, Value::Null).await.0, 200);
            }
        }
        let duong = "/model-as-a-service/v1/audio/speech";
        let truoc = da_goi(&so, duong).len();
        let r = doc_co_tieu_de(&st, chu).await;
        assert_eq!(r.status(), StatusCode::TOO_MANY_REQUESTS);
        assert_eq!(da_goi(&so, duong).len(), truoc + 2);
        // Khoá trả 503 không bị ghi nghỉ nên cũng dùng lại được ngay.
        let giay = r.headers().get("retry-after").expect("có Retry-After").to_str().expect("chuỗi").parse::<u64>().expect("số giây");
        assert_eq!(giay, 1, "đã có khoá dùng lại được");
        assert_eq!(doc(&st, Value::Null).await.0, 200);
    }
}

#[tokio::test]
async fn con_khoa_dung_duoc_thi_khong_hen() {
    let (goc, _) = may().await;
    let tam = Tam::tao(&["viettel-ai"]);
    let st = tam.trang_thai();
    assert_eq!(cai(&st, &goc, json!({"api_keys": [HUB, HUB_B]})).await.0, 200);
    let r = doc_co_tieu_de(&st, "còn một khoá").await;
    assert_eq!(r.status(), StatusCode::OK);
    assert!(!r.headers().contains_key("retry-after"));
}

#[tokio::test]
async fn token_429_hen_theo_so_nghi_bo_qua_token_chua_nghi() {
    let (goc, _) = may().await;
    for token in [json!([T_HET]), json!([T_CHAN_A, T_HET])] {
        let tam = Tam::tao(&["viettel-ai"]);
        let st = tam.trang_thai();
        assert_eq!(cai(&st, &goc, json!({"token_trai_nghiem": token})).await.0, 200);
        kiem_hen(&doc_co_tieu_de(&st, "hết lượt").await, 60);
        if token == json!([T_HET]) {
            kiem_hen(&doc_co_tieu_de(&st, "hết lượt").await, 60);
        }
    }
}

#[tokio::test]
async fn hub_429_chi_doi_hen_khi_token_het_nghi_som_hon() {
    let (goc, _) = may().await;
    for (token, chu, han, doi) in [
        (T_HET, "hết lượt", 30, false),
        (T_HET, "hẹn dài", 60, true),
        (T_CHAN_A, "hẹn dài", 600, false),
    ] {
        let tam = Tam::tao(&["viettel-ai"]);
        let st = tam.trang_thai();
        assert_eq!(cai(&st, &goc, json!({"api_keys": [HUB], "token_trai_nghiem": [token]})).await.0, 200);
        // Cho khoá Hub đọc được trước, không dùng token.
        assert_eq!(doc(&st, json!({"response_format": "opus"})).await.2, "HUB");
        for luot in 0..2 {
            let r = doc_co_tieu_de(&st, chu).await;
            let giay = kiem_hen(&r, han);
            let than = to_bytes(r.into_body(), 4 << 20).await.expect("thân");
            let v: Value = serde_json::from_slice(&than).expect("JSON");
            let cau = v["error"]["message"].as_str().expect("thông điệp");
            if doi || luot == 1 {
                assert!(cau.contains(&format!("sau {giay} s")), "{cau}");
            } else {
                assert!(cau.contains("Hết lượt ở Hub"), "{cau}");
            }
        }
    }
}

fn than_nghe(dinh_dang: Option<&str>, noi_dung: &str) -> Vec<u8> {
    let dang = dinh_dang.map_or(String::new(), |d| format!("--R\r\nContent-Disposition: form-data; name=\"response_format\"\r\n\r\n{d}\r\n"));
    format!("--R\r\nContent-Disposition: form-data; name=\"model\"\r\n\r\nviettel-ai/vai-stt\r\n{dang}--R\r\nContent-Disposition: form-data; name=\"file\"; filename=\"ghi-am-rieng.wav\"\r\nContent-Type: audio/wav\r\n\r\n{noi_dung}\r\n--R--\r\n").into_bytes()
}

async fn nghe(st: &AppState, khoa: &str) -> (u16, String, String) {
    tho(st, "/v1/audio/transcriptions", "multipart/form-data; boundary=R", khoa, than_nghe(None, "RIFF")).await
}

fn hoi(model: &str, anh: bool) -> Value {
    let mut khoi = vec![json!({"type": "text", "text": "đọc giúp"})];
    if anh {
        khoi.push(json!({"type": "image_url", "image_url": {"url": ANH}}));
    }
    json!({"model": format!("viettel-ai/{model}"), "messages": [{"role": "user", "content": khoi}]})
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
        let (ma, kieu, than) = doc_bytes(&st).await;
        assert_eq!((ma, kieu), (200, "audio/mpeg".into()));
        assert_eq!(than, khung_mp3("TRAI-NGHIEM"));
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

#[tokio::test]
async fn toc_do_ngoai_khoang_goi_trai_nghiem_sang_model_hub_khong_kep() {
    let (goc, so) = may().await;
    let tam = Tam::tao(&["viettel-ai"]);
    let st = tam.trang_thai();
    assert_eq!(cai(&st, &goc, json!({"api_keys": [HUB], "token_trai_nghiem": [T_TOT]})).await.0, 200);
    let truoc = da_goi(&so, "/tts/speech_synthesis").len();
    assert_eq!(doc(&st, json!({"speed": 1.5})).await.2, "HUB");
    assert_eq!(da_goi(&so, "/tts/speech_synthesis").len(), truoc, "không gọi gói Trải nghiệm với tốc độ đã bị kẹp");
    // Trong khoảng thì vẫn dùng gói Trải nghiệm trước như cũ.
    assert_eq!(doc(&st, json!({"speed": 1.2})).await.0, 200);
    assert_eq!(da_goi(&so, "/tts/speech_synthesis").len(), truoc + 1);
}

#[tokio::test]
async fn toc_do_ngoai_khoang_khong_co_model_hub_thi_bao_ro() {
    let (goc, so) = may().await;
    let tam = Tam::tao(&["viettel-ai"]);
    let st = tam.trang_thai();
    assert_eq!(cai(&st, &goc, json!({"token_trai_nghiem": [T_TOT]})).await.0, 200);
    let truoc = da_goi(&so, "/tts/speech_synthesis").len();
    let (ma, _, than) = doc(&st, json!({"speed": 1.5})).await;
    assert_eq!(ma, 400, "{than}");
    assert!(than.contains("unsupported_speed"), "{than}");
    assert_eq!(da_goi(&so, "/tts/speech_synthesis").len(), truoc);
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
        let (ma, kieu, than) = doc_bytes(&st).await;
        assert_eq!((ma, kieu), (200, "audio/mpeg".into()));
        assert_eq!(than, khung_mp3("TRAI-NGHIEM"));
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
    assert_eq!(doc(&st, Value::Null).await.0, 429);
    assert_eq!(doc(&st, Value::Null).await.0, 502);
    // T_HET (429) nghỉ ngay; T_CHAN_A chưa có bằng chứng nên lượt 2 vẫn được thử lại.
    assert_eq!(token_da_goi_doc(&so, truoc), [T_CHAN_A, T_HET, T_CHAN_A]);
}

#[tokio::test]
async fn html_bao_tri_khong_coi_la_tieng_va_token_than_rong_khong_duoc_giu() {
    let (goc, so) = may().await;
    let tam = Tam::tao(&["viettel-ai"]);
    let st = tam.trang_thai();
    // Token thân rỗng lúc kiểm khi cài: báo không dùng được và không giữ lại.
    let (ma, v) = cai(&st, &goc, json!({"api_keys": [HUB], "token_trai_nghiem": [T_RONG]})).await;
    let ok: Vec<bool> = v["ket_qua_tung_khoa"].as_array().into_iter().flatten().map(|k| k["ok"] == true).collect();
    assert_eq!((ma, ok), (200, vec![true, false]), "{v}");
    assert!(!tam.doc("bi_mat/viettel-ai.json").contains(T_RONG), "token thân rỗng không được giữ");

    // Gói trả trang HTML bảo trì với HTTP 200: không trả HTML như audio/mpeg, sang Model Hub.
    assert_eq!(cai(&st, &goc, json!({"api_keys": [HUB], "token_trai_nghiem": [T_BAO_TRI]})).await.0, 200);
    let truoc = da_goi(&so, "/tts/speech_synthesis").len();
    assert_eq!(doc(&st, Value::Null).await.2, "HUB");
    assert!(da_goi(&so, "/tts/speech_synthesis").len() > truoc, "phải thử gói Trải nghiệm trước");
}

#[tokio::test]
async fn nghe_dinh_dang_srt_sang_model_hub_khong_tra_json_thay_the() {
    let (goc, so) = may().await;
    let tam = Tam::tao(&["viettel-ai"]);
    let st = tam.trang_thai();
    assert_eq!(cai(&st, &goc, json!({"api_keys": [HUB], "token_trai_nghiem": [T_TOT]})).await.0, 200);
    let (ma, kieu, chu) = tho(&st, "/v1/audio/transcriptions", "multipart/form-data; boundary=R", KHOA_QT, than_nghe(Some("srt"), "RIFF")).await;
    assert_eq!(ma, 200, "{chu}");
    assert!(kieu.starts_with("text/plain"), "srt không phải JSON, nhận content-type {kieu}: {chu}");
    assert_eq!(chu, "1\n00:00:00,000 --> 00:00:01,000\ntừ hub\n", "srt phải là phụ đề của Model Hub nguyên văn");
    assert!(da_goi(&so, "/asr/recognize").is_empty(), "gói Trải nghiệm không được nhận yêu cầu srt");
    // Định dạng thường vẫn dùng gói Trải nghiệm trước.
    let (ma, _, chu) = nghe(&st, KHOA_QT).await;
    assert_eq!((ma, serde_json::from_str::<Value>(&chu).expect("JSON")), (200, json!({"text": "xin chào"})));
}

#[tokio::test]
async fn nghe_srt_khong_hen_theo_token_trai_nghiem_dang_nghi() {
    let (goc, _) = may().await;
    let tam = Tam::tao(&["viettel-ai"]);
    let st = tam.trang_thai();
    assert_eq!(cai(&st, &goc, json!({"api_keys": [HUB], "token_trai_nghiem": [T_TOT]})).await.0, 200);
    // Token vừa hết lượt nhận dạng (429, nghỉ 60 s); Model Hub vẫn nghe được định dạng thường.
    let (ma, _, chu) = tho(&st, "/v1/audio/transcriptions", "multipart/form-data; boundary=R", KHOA_QT, than_nghe(None, "NGHE-HET-429")).await;
    assert_eq!(ma, 200, "{chu}");
    // srt chỉ Model Hub phục vụ được: Hub hẹn dài thì giữ nguyên lời hẹn của Hub (trần 600 s),
    // không rút ngắn theo token Trải nghiệm sắp hết nghỉ.
    let r = phan_hoi(&st, "/v1/audio/transcriptions", "multipart/form-data; boundary=R", KHOA_QT, than_nghe(Some("srt"), "HUB-HET-429")).await;
    kiem_hen(&r, 600);
}
