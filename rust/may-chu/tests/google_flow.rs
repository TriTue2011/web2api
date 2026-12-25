#![forbid(unsafe_code)]
//! Module `google-flow` với máy đăng nhập GIẢ. Chưa thử với trang Flow thật.

mod chung_module;

use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::Router;
use axum::body::Bytes;
use axum::http::{HeaderMap, StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use may_chu::AppState;
use serde_json::{Value, json};

use chung_module::{KHOA_QT, Tam, goi, khoa_khach, qt};

const KHOA_DV: &str = "khoa-dich-vu-gia-0001-abcdef";
const MP4: &[u8] = b"\0\0\0\x18ftypisomgia";
const PNG: &str = "data:image/png;base64,iVBORw0KGgoH";

type So = Arc<Mutex<Vec<Value>>>;

/// Cách cư xử theo hồ sơ: phần giữa «google-» và «@» là mã lỗi muốn nhận; «tot» thì trả video.
fn tra(khoa: &str, than: &Value) -> Response {
    let loi = |ma: u16, ma_loi: &str| (StatusCode::from_u16(ma).expect("mã"), axum::Json(json!({"ma_loi": ma_loi, "detail": "bí mật của dịch vụ"}))).into_response();
    if khoa != format!("Bearer {KHOA_DV}") {
        return loi(401, "");
    }
    match than["profile"].as_str().unwrap_or("").trim_start_matches("google-") {
        "tot" => ([("content-type", "video/mp4")], MP4).into_response(),
        "rac" => ([("content-type", "video/mp4")], "<html>").into_response(),
        "hetluot" => loi(429, "het_luot"),
        "ban" => loi(429, "ho_so_dang_ban"),
        "hetphien" => loi(401, "can_dang_nhap"),
        "chan" => loi(403, "google_chan"),
        "tat" => loi(403, "tinh_nang_tat"),
        "cham" => loi(504, "qua_gio"),
        _ => loi(500, ""),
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
            assert_eq!(uri.path(), "/v1/google/flow/video");
            let than: Value = serde_json::from_slice(&than).expect("JSON");
            let r = tra(dau.get("authorization").and_then(|v| v.to_str().ok()).unwrap_or(""), &than);
            s.lock().expect("khoá").push(than);
            r
        }
    });
    tokio::spawn(async move { axum::serve(tai, app).await });
    (goc, so)
}

fn da_goi(so: &So) -> Vec<String> {
    so.lock().expect("khoá").drain(..).map(|v| v["profile"].as_str().unwrap_or("").replace("google-", "")).collect()
}

/// Kho tạm có máy đăng nhập giả và module đã cài với các tài khoản này.
async fn dung(goc: &str, tai_khoan: &str) -> (Tam, AppState) {
    let tam = Tam::tao(&["google-flow"]);
    tam.ghi("bi_mat/may-dang-nhap.json", &json!({"khoa_dich_vu": KHOA_DV, "dich_vu_url": goc}));
    let st = tam.trang_thai();
    let (ma, v) = qt(&st, "POST", "/api/modules/google-flow/cai", json!({"cau_hinh": {"tai_khoan": tai_khoan}})).await;
    assert_eq!(ma, 200, "{v}");
    (tam, st)
}

/// Gửi yêu cầu rồi chờ tới khi xong; trả bản ghi cuối.
async fn tao(st: &AppState, them: Value) -> Value {
    let mut than = json!({"model": "google-flow/video", "prompt": "mèo đi dạo"});
    than.as_object_mut().expect("đối tượng").extend(them.as_object().cloned().unwrap_or_default());
    let (ma, v) = qt(st, "POST", "/v1/videos", than).await;
    assert_eq!(ma, 200, "{v}");
    let duong = format!("/v1/videos/{}", v["id"].as_str().expect("mã"));
    for _ in 0..200 {
        let (_, v) = qt(st, "GET", &duong, Value::Null).await;
        if v["status"] != "in_progress" {
            return v;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("video không xong");
}

#[tokio::test]
async fn doi_tai_khoan_khi_loi_thuoc_tai_khoan() {
    let (goc, so) = may().await;
    let (tam, st) = dung(&goc, "hetluot@gmail.com, HetPhien@gmail.com;ban@gmail.com\ntot@gmail.com,tot@gmail.com").await;

    let v = tao(&st, json!({"aspect_ratio": "9:16", "image": PNG})).await;
    assert_eq!(v["status"], "completed", "{v}");
    {
        let s = so.lock().expect("khoá");
        let cuoi = s.last().expect("đã gọi");
        assert_eq!((&cuoi["prompt"], &cuoi["khung_hinh"], &cuoi["anh"]), (&json!("mèo đi dạo"), &json!("9:16"), &json!("iVBORw0KGgoH")));
        assert!(cuoi["han_giay"].as_u64().is_some_and(|h| h < 15 * 60), "dịch vụ phải dừng trước hạn của máy chủ");
    }
    let lan_dau = da_goi(&so);
    assert_eq!(lan_dau.last().map(String::as_str), Some("tot"), "{lan_dau:?}");

    // Hết điểm và hết phiên thì nghỉ, không gọi lại; chỉ bận thì vẫn được thử.
    assert_eq!(tao(&st, json!({})).await["status"], "completed");
    let lan_sau = da_goi(&so);
    assert!(!lan_sau.iter().any(|t| t == "hetluot" || t == "hetphien"), "{lan_sau:?}");

    // Gửi nhầm vào đường vẽ ảnh thì từ chối, không tạo video.
    let (ma, v) = qt(&st, "POST", "/v1/images/generations", json!({"model": "google-flow/video", "prompt": "mèo"})).await;
    assert!((400..=501).contains(&ma), "{ma} {v}");
    assert!(da_goi(&so).is_empty(), "không được gọi máy đăng nhập");

    // Khách không cài được module; thiếu khoá thì 401.
    let khach = khoa_khach(&tam);
    let (ma, _) = goi(&st, "POST", "/api/modules/google-flow/cai", Some(&khach), json!({"cau_hinh": {"tai_khoan": "a@gmail.com"}})).await;
    assert!(ma == 401 || ma == 403, "{ma}");
    assert_eq!(goi(&st, "POST", "/v1/videos", None, json!({"model": "google-flow/video", "prompt": "a"})).await.0, 401);
}

#[tokio::test]
async fn google_chan_hay_qua_gio_thi_dung_han() {
    let (goc, so) = may().await;
    for (tk, ma_loi) in [("chan", "upstream_blocked"), ("cham", "timeout"), ("tat", "feature_disabled"), ("rac", "no_video"), ("la", "upstream_error")] {
        let (_tam, st) = dung(&goc, &format!("{tk}@gmail.com,tot@gmail.com")).await;
        let v = tao(&st, json!({})).await;
        assert_eq!((v["status"].as_str(), v["error"]["code"].as_str()), (Some("failed"), Some(ma_loi)), "{v}");
        assert_eq!(da_goi(&so), [tk], "không được thử tài khoản khác hay gửi lại");
        assert!(!v.to_string().contains("bí mật") && !v.to_string().contains(KHOA_DV), "không chép lời của dịch vụ: {v}");
    }
}

#[tokio::test]
async fn cau_hinh_sai_thi_noi_ro() {
    let tam = Tam::tao(&["google-flow"]);
    let st = tam.trang_thai();
    for ch in ["", " , ", "khong-phai-email"] {
        let (ma, v) = qt(&st, "POST", "/api/modules/google-flow/cai", json!({"cau_hinh": {"tai_khoan": ch}})).await;
        assert_eq!(ma, 400, "{ch}: {v}");
    }
    // Chưa nối máy đăng nhập: báo đúng lý do.
    assert_eq!(qt(&st, "POST", "/api/modules/google-flow/cai", json!({"cau_hinh": {"tai_khoan": "tot@gmail.com"}})).await.0, 200);
    let v = tao(&st, json!({})).await;
    assert_eq!(v["error"]["code"], "service_not_configured", "{v}");
    // Model này chỉ tạo video.
    let (ma, _) = goi(&st, "POST", "/v1/chat/completions", Some(KHOA_QT), json!({"model": "google-flow/video", "messages": [{"role": "user", "content": "chào"}]})).await;
    assert!((400..502).contains(&ma), "{ma}");
}
