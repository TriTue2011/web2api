//! Module `anh-ai` với máy giả trả đúng dạng trong tài liệu từng nơi. Chưa thử với khoá thật.

mod chung_module;

use std::sync::{Arc, Mutex};

use axum::Router;
use axum::body::{Body, Bytes, to_bytes};
use axum::extract::Request;
use axum::http::{HeaderMap, StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as B64;
use may_chu::{AppState, tao_router};
use serde_json::{Value, json};
use tower::ServiceExt;

use chung_module::{KHOA_QT, Tam, goi, khoa_khach, qt};

const PNG: &[u8] = &[0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a, 7];
const K1: &str = "khoa-gia-mot-000000000001";
const K2: &str = "khoa-gia-hai-000000000002";

struct Goi {
    phuong_thuc: axum::http::Method,
    duong: String,
    dau: HeaderMap,
    than: String,
}

impl Goi {
    fn d(&self, k: &str) -> &str {
        self.dau.get(k).and_then(|v| v.to_str().ok()).unwrap_or("")
    }
    fn json(&self) -> Value {
        serde_json::from_str(&self.than).unwrap_or(Value::Null)
    }
}

struct May {
    goc: String,
    goi: Arc<Mutex<Vec<Goi>>>,
}

impl May {
    /// Máy giả: `tra(địa chỉ gốc của chính nó, lời gọi)`.
    async fn bat(tra: impl Fn(&str, &Goi) -> Response + Send + Sync + 'static) -> Self {
        let tai = std::net::TcpListener::bind("127.0.0.1:0").expect("mở cổng");
        let goc = format!("http://{}", tai.local_addr().expect("địa chỉ"));
        let goi: Arc<Mutex<Vec<Goi>>> = Arc::default();
        let (so, g, tra) = (goi.clone(), goc.clone(), Arc::new(tra));
        let app = Router::new().fallback(move |phuong_thuc: axum::http::Method, uri: Uri, dau: HeaderMap, than: Bytes| {
            let (so, g, tra) = (so.clone(), g.clone(), tra.clone());
            async move {
                let l = Goi { phuong_thuc, duong: uri.to_string(), dau, than: String::from_utf8_lossy(&than).into_owned() };
                let kq = tra(&g, &l);
                so.lock().expect("khoá").push(l);
                kq
            }
        });
        // Máy giả chạy luồng riêng để bài thử URL chậm chặn được mà không chặn lượt gọi.
        std::thread::spawn(move || {
            let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().expect("runtime máy giả");
            rt.block_on(async move {
                tai.set_nonblocking(true).expect("không chặn");
                let tai = tokio::net::TcpListener::from_std(tai).expect("cổng máy giả");
                let _ = axum::serve(tai, app).await;
            });
        });
        Self { goc, goi }
    }
    fn tim<T>(&self, dau: &str, xem: impl Fn(&Goi) -> T) -> Vec<T> {
        self.goi.lock().expect("khoá").iter().filter(|g| g.duong.starts_with(dau)).map(xem).collect()
    }
}

fn js(ma: u16, v: Value) -> Response {
    (StatusCode::from_u16(ma).expect("mã"), axum::Json(v)).into_response()
}

fn khong_co() -> Response {
    js(404, json!({"detail": "Not Found"}))
}

async fn cai(st: &AppState, ch: Value) -> (u16, Value) {
    qt(st, "POST", "/api/modules/anh-ai/cai", json!({"cau_hinh": ch})).await
}

async fn ve(st: &AppState, model: &str, them: Value) -> (u16, Value) {
    let mut than = json!({"model": model, "prompt": "con mèo"});
    than.as_object_mut().expect("đối tượng").extend(them.as_object().cloned().unwrap_or_default());
    qt(st, "POST", "/v1/images/generations", than).await
}

async fn sua(st: &AppState, khoa: Option<&str>, model: &str, tep: &[(&str, &[u8])]) -> (u16, Value) {
    let mut than = Vec::new();
    for (k, v) in [("model", model), ("prompt", "đội mũ")] {
        than.extend(format!("--RANH\r\nContent-Disposition: form-data; name=\"{k}\"\r\n\r\n{v}\r\n").into_bytes());
    }
    for (k, v) in tep {
        than.extend(format!("--RANH\r\nContent-Disposition: form-data; name=\"{k}\"; filename=\"a.png\"\r\nContent-Type: image/png\r\n\r\n").into_bytes());
        than.extend_from_slice(v);
        than.extend_from_slice(b"\r\n");
    }
    than.extend_from_slice(b"--RANH--\r\n");
    let mut b = Request::builder().method("POST").uri("/v1/images/edits").header("host", "127.0.0.1").header("content-type", "multipart/form-data; boundary=RANH");
    if let Some(k) = khoa {
        b = b.header("authorization", format!("Bearer {k}"));
    }
    let r = tao_router(st.clone()).oneshot(b.body(Body::from(than)).expect("yêu cầu")).await.expect("gọi");
    let ma = r.status().as_u16();
    let tho = to_bytes(r.into_body(), 4 << 20).await.expect("thân");
    (ma, serde_json::from_slice(&tho).unwrap_or(Value::Null))
}

fn dung_mot_anh(v: &Value) {
    // Base64 trần: giao diện và SDK tự thêm `data:`.
    assert_eq!((v["data"].as_array().map(Vec::len), v["data"][0]["b64_json"].as_str()), (Some(1), Some(B64.encode(PNG).as_str())), "{v}");
}

#[tokio::test]
async fn gemini_mot_anh_hong_van_tra_anh_con_lai() {
    let may = May::bat(|_, g| {
        let d = g.duong.as_str();
        if d.contains("generateContent") {
            return js(200, json!({"candidates": [{"finishReason": "STOP", "content": {"parts": [
                {"inlineData": {"mimeType": "image/png", "data": B64.encode(PNG)}},
                {"inlineData": {"mimeType": "image/png", "data": "!!!hong"}}
            ]}}]}));
        }
        if d.starts_with("/v1beta/models") {
            return js(200, json!({"models": []}));
        }
        khong_co()
    })
    .await;
    let tam = Tam::tao(&["anh-ai"]);
    let st = tam.trang_thai();
    assert_eq!(cai(&st, json!({"nha_cung_cap": "gemini", "api_keys": [K1], "goc_thu": may.goc})).await.0, 200);
    let (ma, v) = ve(&st, "anh_ai/gemini/ve-image", json!({"n": 2})).await;
    assert_eq!((ma, v["data"].as_array().map(Vec::len)), (200, Some(1)), "{v}");
    assert!(v.to_string().contains("Chỉ vẽ được 1/2"), "{v}");
}

#[tokio::test]
async fn sdwebui_luot_sau_rong_van_tra_anh_luot_truoc() {
    let dem = Arc::new(Mutex::new(0_usize));
    let dem2 = dem.clone();
    let may = May::bat(move |_, g| {
        let d = g.duong.as_str();
        if d.starts_with("/sdapi/v1/txt2img") {
            let mut n = dem2.lock().expect("khoá");
            *n += 1;
            return if *n == 1 {
                js(200, json!({"images": [B64.encode(PNG), B64.encode(PNG)]}))
            } else {
                js(200, json!({"images": []}))
            };
        }
        if d.starts_with("/sdapi/v1/sd-models") {
            return js(200, json!([]));
        }
        khong_co()
    })
    .await;
    let tam = Tam::tao(&["anh-ai"]);
    let st = tam.trang_thai();
    assert_eq!(cai(&st, json!({"nha_cung_cap": "sdwebui", "base_url": may.goc, "api_keys": [K1]})).await.0, 200);
    let (ma, v) = ve(&st, "anh_ai/sdwebui/mau", json!({"n": 3})).await;
    assert_eq!((ma, v["data"].as_array().map(Vec::len)), (200, Some(2)), "{v}");
    assert!(v.to_string().contains("Chỉ vẽ được 2/3"), "{v}");
}

/// Như `Tam::trang_thai` nhưng cả lượt gọi chỉ có một giây.
fn trang_thai_han_mot_giay(tam: &Tam) -> AppState {
    let dir = tam.duong("").to_string_lossy().into_owned();
    let ch = may_chu::cau_hinh::CauHinh::tu_tra_cuu(|k| match k {
        "WEB2API_DATA" => Some(dir.clone()),
        "WEB2API_ADMIN_KEY" => Some(chung_module::KHOA_QT.into()),
        "WEB2API_TEST_CHO_PHEP_LOOPBACK" | "WEB2API_PHAN_HOI_TOI_DA_GIAY" => Some("1".into()),
        _ => None,
    });
    AppState::moi(ch).expect("trạng thái")
}

#[tokio::test]
async fn custom_url_hong_khong_lam_mat_anh_nhung_sau() {
    // URL đầu tải chậm hơn hạn toàn yêu cầu: ảnh nhúng phía sau phải được giải
    // trước và trả về, không mất theo lượt bị huỷ vì hết hạn.
    let may = May::bat(|goc, g| {
        let d = g.duong.as_str();
        if d.starts_with("/cham.png") {
            std::thread::sleep(std::time::Duration::from_secs(3));
            return khong_co();
        }
        if d.starts_with("/v1/images/generations") {
            return js(200, json!({"data": [
                {"url": format!("{goc}/cham.png")},
                {"b64_json": B64.encode(PNG)}
            ]}));
        }
        if d.starts_with("/v1/models") {
            // Model được gọi phải có trong danh mục, kẻo bị từ chối 400 trước khi vẽ.
            return js(200, json!({"data": [{"id": "mau", "modalities": ["image"], "architecture": {"modality": "text->image", "output_modalities": ["image"]}}]}));
        }
        khong_co()
    })
    .await;
    let tam = Tam::tao(&["anh-ai"]);
    let st = trang_thai_han_mot_giay(&tam);
    assert_eq!(cai(&st, json!({"nha_cung_cap": "custom:may-nha", "base_url": may.goc.clone(), "api_keys": [K1], "goc_thu": may.goc})).await.0, 200);
    let (ma, v) = ve(&st, "anh_ai/custom:may-nha/mau", json!({"n": 2})).await;
    assert_eq!((ma, v["data"].as_array().map(Vec::len)), (200, Some(1)), "{v}");
    assert_eq!(v["data"][0]["b64_json"].as_str(), Some(B64.encode(PNG).as_str()), "{v}");
}

#[tokio::test]
async fn custom_chat_url_cham_khong_lam_mat_anh_data_sau() {
    // Đường chat: URL tải chậm đứng trước ảnh nhúng `data:` trong `message.images`.
    let may = May::bat(|goc, g| {
        let d = g.duong.as_str();
        if d.starts_with("/cham.png") {
            std::thread::sleep(std::time::Duration::from_secs(3));
            return khong_co();
        }
        if d.starts_with("/v1/chat/completions") {
            return js(200, json!({"choices": [{"message": {"images": [
                {"image_url": {"url": format!("{goc}/cham.png")}},
                {"image_url": {"url": format!("data:image/png;base64,{}", B64.encode(PNG))}}
            ]}}]}));
        }
        if d.starts_with("/v1/models") {
            // Model được gọi phải có trong danh mục, kẻo bị từ chối 400 trước khi vẽ.
            return js(200, json!({"data": [{"id": "mau", "modalities": ["image"], "architecture": {"modality": "text->image", "output_modalities": ["image"]}}]}));
        }
        khong_co()
    })
    .await;
    let tam = Tam::tao(&["anh-ai"]);
    let st = trang_thai_han_mot_giay(&tam);
    assert_eq!(cai(&st, json!({"nha_cung_cap": "custom:may-nha", "base_url": may.goc.clone(), "api_keys": [K1], "goc_thu": may.goc})).await.0, 200);
    let (ma, v) = ve(&st, "anh_ai/custom:may-nha/mau", json!({"n": 2})).await;
    assert_eq!((ma, v["data"].as_array().map(Vec::len)), (200, Some(1)), "{v}");
    assert_eq!(v["data"][0]["b64_json"].as_str(), Some(B64.encode(PNG).as_str()), "{v}");
}

#[tokio::test]
async fn bfl_va_cloudflare_thieu_luoc_do_chi_chan_kich_thuoc_khach_chon() {
    let dem_schema = Arc::new(Mutex::new(0_usize));
    let dem_schema2 = dem_schema.clone();
    let may = May::bat(move |_, g| {
        let d = g.duong.as_str();
        if d.starts_with("/v1/credits") {
            return js(200, json!({}));
        }
        if d.contains("/models/search") {
            return js(200, json!({"result": []}));
        }
        if d.starts_with("/openapi.json") {
            return js(503, json!({}));
        }
        if d.contains("/models/schema") {
            let mut n = dem_schema2.lock().expect("khoá");
            *n += 1;
            // Lượt đầu lược đồ hỏng hẳn, lượt sau trả 200 nhưng thiếu `result.input`.
            return if *n == 1 { js(503, json!({})) } else { js(200, json!({"result": {"khac": 1}})) };
        }
        khong_co()
    })
    .await;
    let tam = Tam::tao(&["anh-ai"]);
    let st = tam.trang_thai();
    assert_eq!(cai(&st, json!({"nha_cung_cap": "black_forest_labs", "api_keys": [K1], "goc_thu": may.goc})).await.0, 200);
    let (ma, v) = ve(&st, "anh_ai/black_forest_labs/mau", json!({"size": "1536x1024"})).await;
    assert_eq!((ma, v["error"]["code"].as_str()), (502, Some("schema_unavailable")), "{v}");
    assert!(may.tim("/v1/mau", |_| ()).is_empty(), "chưa được gửi việc tính tiền");

    let tam = Tam::tao(&["anh-ai"]);
    let st = tam.trang_thai();
    assert_eq!(cai(&st, json!({"nha_cung_cap": "cloudflare_ai", "api_keys": [K1], "goc_thu": may.goc,
        "account_id": "0123456789abcdef0123456789abcdef"})).await.0, 200);
    let (ma, v) = ve(&st, "anh_ai/cloudflare_ai/mau", json!({"size": "1536x1024"})).await;
    assert_eq!((ma, v["error"]["code"].as_str()), (502, Some("schema_unavailable")), "{v}");
    assert!(may.tim("/client/v4/accounts/", |g| g.duong.clone()).iter().all(|d| !d.contains("/run/")), "chưa được gửi việc tính tiền");
    // Lược đồ 200 nhưng thiếu `result.input`/`properties` cũng phải chặn như thiếu lược đồ.
    let (ma, v) = ve(&st, "anh_ai/cloudflare_ai/mau", json!({"size": "1536x1024"})).await;
    assert_eq!((ma, v["error"]["code"].as_str()), (502, Some("schema_unavailable")), "{v}");
    assert!(may.tim("/client/v4/accounts/", |g| g.duong.clone()).iter().all(|d| !d.contains("/run/")), "chưa được gửi việc tính tiền");
}

#[tokio::test]
async fn cloudflare_khoa_hong_luc_doc_luoc_do_thu_khoa_ke_trong_cung_luot() {
    // Một lượt vẽ duy nhất: khoá đầu bị 401 lúc đọc lược đồ thì phải thử khoá kế
    // ngay trong lượt đó, không chờ lượt vẽ sau xoay khoá khởi đầu.
    let may = May::bat(|_, g| {
        let d = g.duong.as_str();
        if d.contains("/models/search") {
            return js(200, json!({"result": []}));
        }
        if d.contains("/models/schema") {
            if g.d("authorization").contains(K1) {
                return js(401, json!({"errors": [{"code": 9106}]}));
            }
            return js(200, json!({"result": {"input": {"properties": {
                "prompt": {"type": "string"}, "width": {"type": "integer"}, "height": {"type": "integer"}
            }}}}));
        }
        if d.contains("/run/") {
            return PNG.into_response();
        }
        khong_co()
    })
    .await;
    let tam = Tam::tao(&["anh-ai"]);
    let st = tam.trang_thai();
    assert_eq!(cai(&st, json!({"nha_cung_cap": "cloudflare_ai", "api_keys": [K1, K2], "goc_thu": may.goc,
        "account_id": "0123456789abcdef0123456789abcdef"})).await.0, 200);
    let (ma, v) = ve(&st, "anh_ai/cloudflare_ai/mau", json!({"size": "1536x1024"})).await;
    assert_eq!(ma, 200, "{v}");
    dung_mot_anh(&v);
    let goi = may.tim("/client/v4/accounts/", |g| (g.duong.clone(), g.d("authorization").to_string()));
    let schema: Vec<&str> = goi.iter().filter(|(d, _)| d.contains("/models/schema")).map(|(_, a)| a.as_str()).collect();
    assert_eq!(schema.len(), 2, "{schema:?}");
    assert!(schema[0].contains(K1) && schema[1].contains(K2), "{schema:?}");
    let chay: Vec<&str> = goi.iter().filter(|(d, _)| d.contains("/run/")).map(|(_, a)| a.as_str()).collect();
    assert_eq!(chay.len(), 1, "{chay:?}");
    assert!(chay[0].contains(K2), "{chay:?}");
}

#[tokio::test]
async fn custom_kiem_khoa_tu_choi_error_null() {
    // Có trường `error` dù giá trị `null` vẫn là phản hồi lỗi, không xác nhận khoá.
    let may = May::bat(|_, g| {
        if g.duong.starts_with("/v1/models") {
            return js(200, json!({"error": null, "data": []}));
        }
        khong_co()
    })
    .await;
    let tam = Tam::tao(&["anh-ai"]);
    let st = tam.trang_thai();
    assert_ne!(cai(&st, json!({"nha_cung_cap": "custom:may-nha", "base_url": may.goc, "api_keys": [K1]})).await.0, 200);
}

#[tokio::test]
async fn custom_kiem_khoa_tu_choi_phan_hoi_loi_va_data_khong_phai_mang() {
    let dem = Arc::new(Mutex::new(0_usize));
    let dem2 = dem.clone();
    let may = May::bat(move |_, g| {
        if g.duong.starts_with("/v1/models") {
            let mut n = dem2.lock().expect("khoá");
            *n += 1;
            return match *n {
                1 => js(200, json!({"error": {"message": "API key invalid"}})),
                2 => js(200, json!({"data": {}})),
                _ => js(200, json!({"data": []})),
            };
        }
        khong_co()
    })
    .await;
    let tam = Tam::tao(&["anh-ai"]);
    let st = tam.trang_thai();
    let ch = json!({"nha_cung_cap": "custom:may-nha", "base_url": may.goc, "api_keys": [K1]});
    assert_ne!(cai(&st, ch.clone()).await.0, 200, "đối tượng error không được coi là khoá hợp lệ");
    assert_ne!(cai(&st, ch.clone()).await.0, 200, "data không phải mảng không được coi là hợp lệ");
    let (ma, v) = cai(&st, ch).await;
    assert_eq!(ma, 200, "data rỗng vẫn đạt: {v}");
}

#[tokio::test]
async fn custom_lay_lai_danh_muc_sau_khi_data_khong_phai_mang() {
    let dem = Mutex::new(0_usize);
    let may = May::bat(move |_, g| {
        if g.duong.starts_with("/v1/models") {
            let mut n = dem.lock().expect("khoá");
            *n += 1;
            return match *n {
                1 => js(200, json!({"data": []})),
                2 => js(200, json!({"data": {}})),
                _ => js(200, json!({"data": [{"id": "mau-image", "modalities": ["image"], "architecture": {"modality": "text->image", "output_modalities": ["image"]}}]})),
            };
        }
        khong_co()
    })
    .await;
    let tam = Tam::tao(&["anh-ai"]);
    let st = tam.trang_thai();
    assert_eq!(cai(&st, json!({"nha_cung_cap": "custom:may-nha", "base_url": may.goc, "api_keys": [K1]})).await.0, 200);
    for _ in 0..100 {
        let (ma, v) = qt(&st, "GET", "/v1/models", Value::Null).await;
        assert_eq!(ma, 200, "{v}");
        if v["data"].as_array().is_some_and(|ds| ds.iter().any(|m| m["id"] == "anh_ai/custom:may-nha/mau-image")) {
            assert!(may.tim("/v1/models", |_| ()).len() >= 3, "phải gọi lại máy chủ sau phản hồi hỏng");
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    panic!("Không lấy lại được danh mục, số lần gọi máy chủ: {}", may.tim("/v1/models", |_| ()).len());
}

#[tokio::test]
async fn cloudflare_khoa_hong_luc_doc_luoc_do_thi_thu_khoa_ke_du_khach_chon_kich() {
    let may = May::bat(|_, g| {
        let d = g.duong.as_str();
        if d.contains("/models/schema") {
            return if g.d("authorization").contains(K1) { js(401, json!({"errors": [{"message": "khoá sai"}]})) } else { js(503, json!({})) };
        }
        if d.contains("/models/search") { js(200, json!({"result": []})) } else { khong_co() }
    })
    .await;
    let tam = Tam::tao(&["anh-ai"]);
    let st = tam.trang_thai();
    assert_eq!(cai(&st, json!({"nha_cung_cap": "cloudflare_ai", "api_keys": [K1, K2], "goc_thu": may.goc,
        "account_id": "0123456789abcdef0123456789abcdef"})).await.0, 200);
    let than = json!({"size": "1536x1024"});
    ve(&st, "anh_ai/cloudflare_ai/mau", than.clone()).await;
    ve(&st, "anh_ai/cloudflare_ai/mau", than).await;
    let hoi = may.tim("/client/v4/accounts/", |g| (g.duong.contains("/models/schema"), g.d("authorization").contains(K2)));
    assert!(hoi.iter().any(|&(luoc_do, khoa_ke)| luoc_do && khoa_ke), "khoá đầu bị từ chối phải thử khoá kế: {hoi:?}");
}

#[tokio::test]
async fn fal_theo_luoc_do_va_dia_chi_ho_tra() {
    let may = May::bat(|goc, g| {
        let d = g.duong.as_str();
        if d.starts_with("/api/openapi") {
            assert!(g.d("authorization").is_empty(), "tài liệu công khai không cần khoá");
            let ten = d.split("endpoint_id=").nth(1).unwrap_or("");
            return js(200, json!({
                "paths": {format!("/{ten}"): {"post": {"requestBody": {"content": {"application/json": {"schema": {"$ref": "#/components/schemas/In"}}}}}}},
                "components": {"schemas": {"In": {"properties": {
                    "prompt": {"type": "string"}, "num_images": {"type": "integer", "maximum": 4},
                    "image_size": {"anyOf": [{"$ref": "#/components/schemas/S"}, {"type": "string", "enum": ["square"]}]}}}, "S": {"type": "object"}}}
            }));
        }
        if d.starts_with("/v1/models") {
            let ds = if d.contains("category=text-to-image") { json!([{"endpoint_id": "fal-ai/flux/schnell"}]) } else { json!([]) };
            return js(200, json!({"models": ds}));
        }
        match d {
            "/fal-ai/flux/schnell" => js(200, json!({"status_url": format!("{goc}/fal-ai/flux/requests/1/status"), "response_url": format!("{goc}/fal-ai/flux/requests/1")})),
            "/fal-ai/hong/x" => js(200, json!({"status_url": format!("{goc}/hong/status"), "response_url": format!("{goc}/hong")})),
            "/fal-ai/la/x" => js(200, json!({"status_url": "https://la.example/status", "response_url": "https://la.example/r"})),
            "/fal-ai/flux/requests/1/status" => js(200, json!({"status": "COMPLETED"})),
            "/hong/status" => js(200, json!({"status": "COMPLETED", "error": "Runner chết", "error_type": "runner_error"})),
            "/fal-ai/flux/requests/1" => js(200, json!({"images": [{"url": format!("{goc}/kho/a.png")}, {"url": format!("{goc}/kho/a.png")}]})),
            "/kho/a.png" => PNG.into_response(),
            _ => khong_co(),
        }
    })
    .await;
    let tam = Tam::tao(&["anh-ai"]);
    let khach = khoa_khach(&tam);
    tam.ghi("khoa_khach.json", &json!({"khoa": [{"id": "kh_1", "nhan": "khách", "bat": true, "pham_vi": ["chat"], "bam": may_chu::kho_web::bam_sha256(khach.as_bytes()), "so_luot": 0}]}));
    let st = tam.trang_thai();
    let than = json!({"model": "anh_ai/fal_ai/fal-ai/flux/schnell", "prompt": "mèo"});
    assert_ne!(ve(&st, "anh_ai/fal_ai/a", Value::Null).await.0, 200, "chưa cài thì không gọi được");
    let (ma, v) = cai(&st, json!({"nha_cung_cap": "fal_ai", "api_keys": [K1], "goc_thu": may.goc})).await;
    assert_eq!(ma, 200, "{v}");

    let (ma, v) = ve(&st, "anh_ai/fal_ai/fal-ai/flux/schnell", json!({"n": 2, "size": "1024x1792"})).await;
    assert!(ma == 200 && v["data"].as_array().map(Vec::len) == Some(2) && v["output_format"] == "png", "{v}");
    let gui = may.tim("/fal-ai/flux/schnell", |g| (g.d("authorization").to_string(), g.json()));
    assert_eq!(gui, [(format!("Key {K1}"), json!({"prompt": "con mèo", "num_images": 2, "image_size": {"width": 1024, "height": 1792}}))]);
    assert_eq!(may.tim("/fal-ai/flux/requests/", |g| g.d("authorization") == format!("Key {K1}")), [true, true]);
    assert!(may.tim("/kho/", |g| g.d("authorization").is_empty()).iter().all(|x| *x), "tải ảnh không kèm khoá");

    // Báo COMPLETED kèm lỗi là hỏng; địa chỉ theo dõi lạ thì không đem khoá tới.
    let (ma, v) = ve(&st, "anh_ai/fal_ai/fal-ai/hong/x", Value::Null).await;
    assert!(ma == 502 && v.to_string().contains("Runner chết"), "{ma} {v}");
    let (ma, v) = ve(&st, "anh_ai/fal_ai/fal-ai/la/x", Value::Null).await;
    assert_eq!((ma, v["error"]["code"].as_str()), (502, Some("invalid_upstream_url")), "{v}");
    // Model không nhận ảnh gốc thì nói thẳng, không vẽ ảnh mới rồi coi như đã sửa.
    let truoc = may.tim("/fal-ai/flux/schnell", |_| ()).len();
    let (ma, v) = sua(&st, Some(KHOA_QT), "anh_ai/fal_ai/fal-ai/flux/schnell", &[("image", PNG)]).await;
    assert_eq!((ma, v["error"]["code"].as_str()), (400, Some("image_edit_not_supported")), "{v}");
    assert_eq!(may.tim("/fal-ai/flux/schnell", |_| ()).len(), truoc);

    // Khoá: không có thì 401, khoá khách không có phạm vi ảnh thì 403, khách không cài được module.
    assert_eq!(goi(&st, "POST", "/v1/images/generations", None, than.clone()).await.0, 401);
    assert_eq!(goi(&st, "POST", "/v1/images/generations", Some(&khach), than).await.0, 403);
    assert_eq!(sua(&st, None, "anh_ai/fal_ai/a", &[("image", PNG)]).await.0, 401);
    assert_eq!(sua(&st, Some(&khach), "anh_ai/fal_ai/a", &[("image", PNG)]).await.0, 403);
    let (ma, _) = goi(&st, "POST", "/api/modules/anh-ai/cai", Some(&khach), json!({"cau_hinh": {"nha_cung_cap": "gemini"}})).await;
    assert!(ma == 401 || ma == 403, "{ma}");

    // Model tự lấy về hiện ở /v1/models và gọi lại được đúng tên đó.
    let mut id = Value::Null;
    for _ in 0..50 {
        let (_, v) = qt(&st, "GET", "/v1/models", Value::Null).await;
        id = v["data"].as_array().into_iter().flatten().map(|m| m["id"].clone()).find(|i| i.as_str().is_some_and(|i| i.starts_with("anh_ai/"))).unwrap_or(Value::Null);
        if !id.is_null() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    assert_eq!(id, "anh_ai/fal_ai/fal-ai/flux/schnell");
    assert_eq!(ve(&st, id.as_str().expect("id"), json!({"n": 2})).await.0, 200);
}

#[tokio::test]
async fn fal_thieu_luoc_do_chi_chan_kich_thuoc_khach_chon() {
    let may = May::bat(|goc, g| match g.duong.as_str() {
        d if d.starts_with("/v1/models") => js(200, json!({"models": []})),
        d if d.starts_with("/api/openapi") => js(503, json!({})),
        "/fal-ai/x" => js(200, json!({"status_url": format!("{goc}/trang-thai"), "response_url": format!("{goc}/ket-qua")})),
        "/trang-thai" => js(200, json!({"status": "COMPLETED"})),
        "/ket-qua" => js(200, json!({"images": [{"url": format!("{goc}/anh.png")}]})),
        "/anh.png" => PNG.into_response(),
        _ => khong_co(),
    })
    .await;
    let tam = Tam::tao(&["anh-ai"]);
    let st = tam.trang_thai();
    assert_eq!(cai(&st, json!({"nha_cung_cap": "fal_ai", "api_keys": [K1], "goc_thu": may.goc})).await.0, 200);
    for kich in ["1536x1024", "1024x1024"] {
        let (ma, v) = ve(&st, "anh_ai/fal_ai/fal-ai/x", json!({"size": kich})).await;
        assert_eq!((ma, v["error"]["code"].as_str()), (502, Some("schema_unavailable")), "{v}");
    }
    assert!(may.tim("/fal-ai/x", |_| ()).is_empty(), "chưa được gửi việc tính tiền");
    let (ma, v) = ve(&st, "anh_ai/fal_ai/fal-ai/x", Value::Null).await;
    assert_eq!(ma, 200, "{v}");
    dung_mot_anh(&v);
    assert_eq!(may.tim("/fal-ai/x", |g| g.json()), [json!({"prompt": "con mèo"})]);
}

#[tokio::test]
async fn fal_lay_ket_qua_429_thi_hoi_lai_ket_qua_khong_gui_ve_lai() {
    let dem = Arc::new(Mutex::new(0_usize));
    let dem2 = dem.clone();
    let may = May::bat(move |goc, g| {
        let d = g.duong.as_str();
        if d.starts_with("/api/openapi") {
            return js(200, json!({"paths": {"/fal-ai/x": {"post": {"requestBody": {"content": {"application/json": {"schema": {"properties": {"prompt": {"type": "string"}}}}}}}}}}));
        }
        if d.starts_with("/v1/models") {
            return js(200, json!({"models": []}));
        }
        match d {
            "/fal-ai/x" => js(200, json!({"status_url": format!("{goc}/fal-ai/x/status"), "response_url": format!("{goc}/fal-ai/x/ket")})),
            "/fal-ai/x/status" => js(200, json!({"status": "COMPLETED"})),
            "/fal-ai/x/ket" => {
                let mut n = dem2.lock().expect("khoá");
                *n += 1;
                if *n == 1 { js(429, json!({"detail": "hết lượt"})) } else { js(200, json!({"images": [{"url": format!("{goc}/kho/a.png")}]})) }
            }
            "/kho/a.png" => PNG.into_response(),
            _ => khong_co(),
        }
    })
    .await;
    let tam = Tam::tao(&["anh-ai"]);
    let st = tam.trang_thai();
    assert_eq!(cai(&st, json!({"nha_cung_cap": "fal_ai", "api_keys": [K1, K2], "goc_thu": may.goc})).await.0, 200);
    let (ma, v) = ve(&st, "anh_ai/fal_ai/fal-ai/x", Value::Null).await;
    assert_eq!(ma, 200, "{v}");
    dung_mot_anh(&v);
    assert_eq!(may.tim("/fal-ai/x", |g| g.duong.clone()).iter().filter(|d| *d == "/fal-ai/x").count(), 1, "không gửi việc vẽ lần hai");
    assert_eq!(may.tim("/fal-ai/x/ket", |g| g.phuong_thuc == "GET" && g.d("authorization") == format!("Key {K1}")), [true, true]);
}

#[tokio::test]
async fn fal_lay_ket_qua_429_keo_dai_khong_doi_khoa_hay_gui_ve_lai() {
    let may = May::bat(|goc, g| match g.duong.as_str() {
        d if d.starts_with("/v1/models") => js(200, json!({"models": []})),
        d if d.starts_with("/api/openapi") => js(200, json!({
            "paths": {"/fal-ai/x": {"post": {"requestBody": {"content": {"application/json": {"schema": {"properties": {"prompt": {"type": "string"}}}}}}}}}
        })),
        "/fal-ai/x" => js(200, json!({"status_url": format!("{goc}/trang-thai"), "response_url": format!("{goc}/ket-qua")})),
        "/trang-thai" => js(200, json!({"status": "COMPLETED"})),
        "/ket-qua" => js(429, json!({"detail": "hết lượt"})),
        _ => khong_co(),
    })
    .await;
    let tam = Tam::tao(&["anh-ai"]);
    let st = tam.trang_thai();
    assert_eq!(cai(&st, json!({"nha_cung_cap": "fal_ai", "api_keys": [K1, K2], "goc_thu": may.goc})).await.0, 200);
    let (ma, v) = ve(&st, "anh_ai/fal_ai/fal-ai/x", Value::Null).await;
    assert_eq!((ma, v["error"]["code"].as_str()), (502, Some("upstream_error")), "{v}");
    assert_eq!(may.tim("/", |g| g.phuong_thuc == "POST").into_iter().filter(|x| *x).count(), 1);
    assert_eq!(may.tim("/fal-ai/x", |g| g.phuong_thuc == "POST" && g.d("authorization") == format!("Key {K1}")), [true]);
    assert_eq!(may.tim("/trang-thai", |g| g.phuong_thuc == "GET"), [true]);
    let cac_lan = may.tim("/ket-qua", |g| g.phuong_thuc == "GET" && g.d("authorization") == format!("Key {K1}"));
    assert!(cac_lan.len() > 1 && cac_lan.iter().all(|x| *x), "chỉ hỏi lại kết quả bằng khoá đã gửi việc");
}

#[tokio::test]
async fn fal_ket_qua_khong_co_anh_thi_khong_hoi_lai() {
    let may = May::bat(|goc, g| match g.duong.as_str() {
        d if d.starts_with("/v1/models") => js(200, json!({"models": []})),
        d if d.starts_with("/api/openapi") => js(200, json!({"paths": {"/fal-ai/x": {"post": {"requestBody": {"content": {"application/json": {"schema": {"properties": {"prompt": {}}}}}}}}}})),
        "/fal-ai/x" => js(200, json!({"status_url": format!("{goc}/xac-nhan"), "response_url": format!("{goc}/ket-qua")})),
        "/xac-nhan" => js(200, json!({"status": "COMPLETED"})),
        "/ket-qua" => js(200, json!({"images": []})),
        _ => khong_co(),
    })
    .await;
    let tam = Tam::tao(&["anh-ai"]);
    let st = tam.trang_thai();
    assert_eq!(cai(&st, json!({"nha_cung_cap": "fal_ai", "api_keys": [K1, K2], "goc_thu": may.goc})).await.0, 200);
    let (ma, v) = ve(&st, "anh_ai/fal_ai/fal-ai/x", Value::Null).await;
    assert_eq!((ma, v["error"]["code"].as_str()), (502, Some("no_image")), "{v}");
    assert_eq!(may.tim("/ket-qua", |g| g.phuong_thuc == "GET"), [true]);
    assert_eq!(may.tim("/fal-ai/x", |g| g.phuong_thuc == "POST"), [true]);
}

#[tokio::test]
async fn tai_hong_anh_dau_van_giu_anh_sau_khong_ve_bu() {
    let may = May::bat(|goc, g| match g.duong.as_str() {
        "/v1/models" => js(200, json!({"data": []})),
        "/v1/images/generations" => js(200, json!({"data": [
            {"url": format!("{goc}/hong.png")},
            {"b64_json": B64.encode(PNG)},
            {"url": format!("{goc}/duoc.png")}
        ]})),
        "/duoc.png" => PNG.into_response(),
        _ => khong_co(),
    })
    .await;
    let tam = Tam::tao(&["anh-ai"]);
    let st = tam.trang_thai();
    assert_eq!(cai(&st, json!({"nha_cung_cap": "custom:thu", "base_url": format!("{}/v1", may.goc), "api_keys": [K1]})).await.0, 200);
    let (ma, v) = ve(&st, "anh_ai/custom:thu/ve", json!({"n": 3})).await;
    assert_eq!(ma, 200, "{v}");
    assert_eq!(v["data"].as_array().map(Vec::len), Some(2), "{v}");
    assert_eq!(v["data"][0]["b64_json"], B64.encode(PNG));
    assert_eq!(v["data"][1]["b64_json"], B64.encode(PNG));
    assert!(v.to_string().contains("Chỉ vẽ được 2/3 ảnh"), "{v}");
    assert_eq!(may.tim("/v1/images/generations", |g| g.phuong_thuc == "POST"), [true]);
    assert_eq!(may.tim("/duoc.png", |g| g.phuong_thuc == "GET"), [true]);
}

#[tokio::test]
async fn fal_tai_hong_mot_anh_thi_tra_anh_da_co_kem_canh_bao() {
    let may = May::bat(|goc, g| {
        let d = g.duong.as_str();
        if d.starts_with("/api/openapi") {
            return js(200, json!({"paths": {"/fal-ai/x": {"post": {"requestBody": {"content": {"application/json": {"schema": {"properties": {"prompt": {"type": "string"}, "num_images": {"type": "integer"}}}}}}}}}}));
        }
        if d.starts_with("/v1/models") {
            return js(200, json!({"models": []}));
        }
        match d {
            "/fal-ai/x" => js(200, json!({"status_url": format!("{goc}/fal-ai/x/status"), "response_url": format!("{goc}/fal-ai/x/ket")})),
            "/fal-ai/x/status" => js(200, json!({"status": "COMPLETED"})),
            "/fal-ai/x/ket" => js(200, json!({"images": [{"url": format!("{goc}/kho/a.png")}, {"url": format!("{goc}/kho/hong.png")}]})),
            "/kho/a.png" => PNG.into_response(),
            _ => khong_co(),
        }
    })
    .await;
    let tam = Tam::tao(&["anh-ai"]);
    let st = tam.trang_thai();
    assert_eq!(cai(&st, json!({"nha_cung_cap": "fal_ai", "api_keys": [K1], "goc_thu": may.goc})).await.0, 200);
    let (ma, v) = ve(&st, "anh_ai/fal_ai/fal-ai/x", json!({"n": 2})).await;
    assert_eq!((ma, v["data"].as_array().map(Vec::len)), (200, Some(1)), "{v}");
    assert!(v.to_string().contains("Chỉ vẽ được 1/2"), "{v}");
    assert_eq!(may.tim("/fal-ai/x", |g| g.duong.clone()).iter().filter(|d| *d == "/fal-ai/x").count(), 1, "không vẽ bù");
}

#[tokio::test]
async fn fal_thieu_luoc_do_ma_co_kich_thuoc_thi_khong_gui_ve() {
    let may = May::bat(|_, g| {
        if g.duong.starts_with("/v1/models") {
            return js(200, json!({"models": []}));
        }
        khong_co()
    })
    .await;
    let tam = Tam::tao(&["anh-ai"]);
    let st = tam.trang_thai();
    assert_eq!(cai(&st, json!({"nha_cung_cap": "fal_ai", "api_keys": [K1], "goc_thu": may.goc})).await.0, 200);
    let (ma, v) = ve(&st, "anh_ai/fal_ai/fal-ai/x", json!({"size": "1536x1024"})).await;
    assert_eq!((ma, v["error"]["code"].as_str()), (502, Some("schema_unavailable")), "{v}");
    assert!(may.tim("/fal-ai/x", |_| ()).is_empty(), "chưa gửi việc tính tiền");
}

#[tokio::test]
async fn gemini_lay_models_khoa_dau_hong_thi_thu_khoa_sau() {
    let may = May::bat(|_, g| {
        if g.duong.contains("pageSize=1000") {
            if g.d("x-goog-api-key") == K1 {
                return js(401, json!({"error": {"message": "khoá hỏng"}}));
            }
            return js(200, json!({"models": [{"name": "models/ve-image", "supportedGenerationMethods": ["generateContent"]}]}));
        }
        if g.duong.starts_with("/v1beta/models") {
            return js(200, json!({"models": []}));
        }
        khong_co()
    })
    .await;
    let tam = Tam::tao(&["anh-ai"]);
    let st = tam.trang_thai();
    assert_eq!(cai(&st, json!({"nha_cung_cap": "gemini", "api_keys": [K1, K2], "goc_thu": may.goc})).await.0, 200);
    let mut thay = false;
    for _ in 0..50 {
        let (_, v) = qt(&st, "GET", "/v1/models", Value::Null).await;
        thay = v["data"].as_array().into_iter().flatten().any(|m| m["id"] == "anh_ai/gemini/ve-image");
        if thay {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    assert!(thay, "khoá sau lấy được danh sách model");
}

#[tokio::test]
async fn gemini_doi_proxy_khong_nhap_lai_khoa_thi_khong_gui_khoa_cu() {
    let tra = |_: &str, g: &Goi| {
        if g.duong.starts_with("/v1beta/models") {
            return js(200, json!({"models": []}));
        }
        khong_co()
    };
    let cu = May::bat(tra).await;
    let moi = May::bat(tra).await;
    let tam = Tam::tao(&["anh-ai"]);
    let st = tam.trang_thai();
    let (ma, v) = cai(&st, json!({"nha_cung_cap": "gemini", "base_url": cu.goc, "api_keys": [K1], "goc_thu": cu.goc})).await;
    assert_eq!(ma, 200, "{v}");
    // Đổi proxy, giữ khoá cũ bằng «giu» chứ không gõ lại: cài phải hỏng
    // vì thiếu khoá, và máy mới không nhận yêu cầu nào chứa khoá cũ.
    let (ma, v) = cai(&st, json!({"nha_cung_cap": "gemini", "base_url": moi.goc, "api_keys": {"giu": [0], "them": []}, "goc_thu": moi.goc})).await;
    assert_ne!(ma, 200, "{v}");
    assert!(
        moi.tim("/", |g| g.d("x-goog-api-key").to_string()).iter().all(|k| k != K1),
        "khoá cũ không được gửi sang proxy mới"
    );
}

#[tokio::test]
async fn fal_nhom_dau_hong_van_hien_nhom_sau() {
    let may = May::bat(|_, g| {
        let d = g.duong.as_str();
        if d.contains("category=text-to-image") {
            return js(500, json!({"detail": "hỏng"}));
        }
        if d.contains("category=image-to-image") {
            return js(200, json!({"models": [{"endpoint_id": "fal-ai/sua"}]}));
        }
        if d.starts_with("/v1/models") {
            return js(200, json!({"models": []}));
        }
        khong_co()
    })
    .await;
    let tam = Tam::tao(&["anh-ai"]);
    let st = tam.trang_thai();
    assert_eq!(cai(&st, json!({"nha_cung_cap": "fal_ai", "api_keys": [K1], "goc_thu": may.goc})).await.0, 200);
    let mut thay = false;
    for _ in 0..50 {
        let (_, v) = qt(&st, "GET", "/v1/models", Value::Null).await;
        thay = v["data"].as_array().into_iter().flatten().any(|m| m["id"] == "anh_ai/fal_ai/fal-ai/sua");
        if thay {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    assert!(thay, "nhóm image-to-image vẫn hiện dù nhóm đầu hỏng");
}

#[tokio::test]
async fn huggingface_nhom_dau_hong_van_hien_nhom_sau() {
    let may = May::bat(|_, g| {
        let d = g.duong.as_str();
        if d.contains("inference_provider=hf-inference") {
            return js(500, json!({"error": "hỏng"}));
        }
        if d.contains("inference_provider=fal-ai") {
            return js(200, json!([{"id": "mau/anh"}]));
        }
        if d.starts_with("/api/whoami-v2") {
            return js(200, json!({}));
        }
        khong_co()
    })
    .await;
    let tam = Tam::tao(&["anh-ai"]);
    let st = tam.trang_thai();
    assert_eq!(cai(&st, json!({"nha_cung_cap": "huggingface", "api_keys": [K1], "goc_thu": may.goc})).await.0, 200);
    let mut thay = false;
    for _ in 0..50 {
        let (_, v) = qt(&st, "GET", "/v1/models", Value::Null).await;
        thay = v["data"].as_array().into_iter().flatten().any(|m| m["id"] == "anh_ai/huggingface/mau/anh");
        if thay {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    assert!(thay, "nhóm fal-ai vẫn hiện dù nhóm hf-inference hỏng");
}

#[tokio::test]
async fn gemini_models_rong_lan_dau_khong_bi_ghi_dem() {
    let dem = Arc::new(Mutex::new(0_usize));
    let dem2 = dem.clone();
    let may = May::bat(move |_, g| {
        let d = g.duong.as_str();
        if d.contains("pageSize=1000") {
            let mut n = dem2.lock().expect("khoá");
            *n += 1;
            return if *n == 1 {
                js(200, json!({}))
            } else {
                js(200, json!({"models": [{"name": "models/ve-image", "supportedGenerationMethods": ["generateContent"]}]}))
            };
        }
        if d.starts_with("/v1beta/models") {
            return js(200, json!({"models": []}));
        }
        khong_co()
    })
    .await;
    let tam = Tam::tao(&["anh-ai"]);
    let st = tam.trang_thai();
    assert_eq!(cai(&st, json!({"nha_cung_cap": "gemini", "api_keys": [K1], "goc_thu": may.goc})).await.0, 200);
    let mut thay = false;
    for _ in 0..100 {
        let (_, v) = qt(&st, "GET", "/v1/models", Value::Null).await;
        thay = v["data"].as_array().into_iter().flatten().any(|m| m["id"] == "anh_ai/gemini/ve-image");
        if thay {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    assert!(thay, "lần làm mới sau phải lấy lại được danh sách model");
}

#[tokio::test]
async fn fal_mot_nhom_models_hong_van_hien_nhom_da_lay() {
    let may = May::bat(|_, g| {
        let d = g.duong.as_str();
        if d.contains("category=image-to-image") {
            return js(500, json!({"detail": "hỏng"}));
        }
        if d.contains("category=text-to-image") {
            return js(200, json!({"models": [{"endpoint_id": "fal-ai/flux/schnell"}]}));
        }
        if d.starts_with("/v1/models") {
            return js(200, json!({"models": []}));
        }
        khong_co()
    })
    .await;
    let tam = Tam::tao(&["anh-ai"]);
    let st = tam.trang_thai();
    assert_eq!(cai(&st, json!({"nha_cung_cap": "fal_ai", "api_keys": [K1], "goc_thu": may.goc})).await.0, 200);
    let mut thay = false;
    for _ in 0..50 {
        let (_, v) = qt(&st, "GET", "/v1/models", Value::Null).await;
        thay = v["data"].as_array().into_iter().flatten().any(|m| m["id"] == "anh_ai/fal_ai/fal-ai/flux/schnell");
        if thay {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    assert!(thay, "nhóm text-to-image đã lấy được vẫn hiện dù nhóm sau hỏng");
}

#[tokio::test]
async fn huggingface_mot_nhom_models_hong_van_hien_nhom_da_lay() {
    let may = May::bat(|_, g| {
        let d = g.duong.as_str();
        if d.starts_with("/api/whoami-v2") {
            return js(200, json!({}));
        }
        if d.contains("inference_provider=fal-ai") {
            return js(500, json!({"error": "hỏng"}));
        }
        if d.contains("inference_provider=hf-inference") {
            return js(200, json!([{"id": "mau/ve-anh"}]));
        }
        khong_co()
    })
    .await;
    let tam = Tam::tao(&["anh-ai"]);
    let st = tam.trang_thai();
    assert_eq!(cai(&st, json!({"nha_cung_cap": "huggingface", "api_keys": [K1], "goc_thu": may.goc})).await.0, 200);
    let mut thay = false;
    for _ in 0..50 {
        let (_, v) = qt(&st, "GET", "/v1/models", Value::Null).await;
        thay = v["data"].as_array().into_iter().flatten().any(|m| m["id"] == "anh_ai/huggingface/mau/ve-anh");
        if thay {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    assert!(thay, "nhóm hf-inference đã lấy được vẫn hiện dù nhóm sau hỏng");
}

#[tokio::test]
async fn custom_chat_thieu_model_giu_loi_chat() {
    let may = May::bat(|_, g| match g.duong.as_str() {
        "/v1/models" => js(200, json!({"data": []})),
        "/v1/images/generations" => js(404, json!({"error": {"code": "endpoint_not_found", "message": "Thiếu đường ảnh"}})),
        "/v1/chat/completions" => js(404, json!({"error": {"code": "model_not_found", "message": "Thiếu model chat"}})),
        _ => khong_co(),
    })
    .await;
    let tam = Tam::tao(&["anh-ai"]);
    let st = tam.trang_thai();
    let (ma, v) = cai(&st, json!({"nha_cung_cap": "custom:may-nha", "base_url": format!("{}/v1", may.goc), "api_keys": [K1], "goc_thu": may.goc})).await;
    assert_eq!(ma, 200, "{v}");
    let (ma, v) = ve(&st, "anh_ai/custom:may-nha/ve", Value::Null).await;
    assert_eq!((ma, v["error"]["code"].as_str()), (404, Some("model_not_found")), "{v}");
    assert!(v["error"]["message"].as_str().is_some_and(|s| s.contains("Thiếu model chat")), "{v}");
    assert_eq!(may.tim("/v1/chat/completions", |_| ()).len(), 1);
}

#[tokio::test]
async fn custom_doi_base_url_nhap_lai_khoa_cu_van_gui() {
    let tra = |_: &str, g: &Goi| match g.duong.as_str() {
        "/v1/models" if g.d("authorization") == format!("Bearer {K1}") => js(200, json!({"data": []})),
        "/v1/models" => js(401, json!({"error": {"message": "thiếu khoá"}})),
        _ => khong_co(),
    };
    let cu = May::bat(tra).await;
    let moi = May::bat(tra).await;
    let tam = Tam::tao(&["anh-ai"]);
    let st = tam.trang_thai();
    let (ma, v) = cai(&st, json!({"nha_cung_cap": "custom:may-nha", "base_url": format!("{}/v1", cu.goc), "api_keys": [K1], "goc_thu": cu.goc})).await;
    assert_eq!(ma, 200, "{v}; đường nhận: {:?}", cu.tim("/", |g| g.duong.clone()));
    let (ma, v) = cai(&st, json!({"nha_cung_cap": "custom:may-nha", "base_url": format!("{}/v1", moi.goc), "api_keys": [K1], "goc_thu": moi.goc})).await;
    assert_eq!(ma, 200, "{v}");
    assert!(moi.tim("/v1/models", |g| g.phuong_thuc == axum::http::Method::GET && g.d("authorization") == format!("Bearer {K1}")).iter().any(|x| *x));
}

#[tokio::test]
async fn custom_doi_base_url_khong_lay_khoa_qua_giu() {
    let tra = |_: &str, g: &Goi| match g.duong.as_str() {
        "/v1/models" => js(200, json!({"data": []})),
        _ => khong_co(),
    };
    let cu = May::bat(tra).await;
    let moi = May::bat(tra).await;
    let tam = Tam::tao(&["anh-ai"]);
    let st = tam.trang_thai();
    let (ma, v) = cai(&st, json!({"nha_cung_cap": "custom:may-nha", "base_url": format!("{}/v1", cu.goc), "api_keys": [K1], "goc_thu": cu.goc})).await;
    assert_eq!(ma, 200, "{v}");
    let (ma, v) = cai(&st, json!({"nha_cung_cap": "custom:may-nha", "base_url": format!("{}/v1", moi.goc), "api_keys": {"giu": [0], "them": []}, "goc_thu": moi.goc})).await;
    assert_eq!(ma, 200, "{v}");
    let goi = moi.goi.lock().expect("khoá");
    let mut get = goi.iter().filter(|g| g.phuong_thuc == axum::http::Method::GET);
    assert!(get.clone().any(|g| g.duong == "/v1/models"), "phải kiểm máy mới");
    assert!(get.all(|g| !g.dau.contains_key("authorization")), "mọi GET tới máy mới đều không kèm khoá");
}

#[tokio::test]
async fn custom_doi_base_url_co_giu_va_them_chi_gui_khoa_them() {
    let tra = |_: &str, g: &Goi| match g.duong.as_str() {
        "/v1/models" => js(200, json!({"data": []})),
        _ => khong_co(),
    };
    let cu = May::bat(tra).await;
    let moi = May::bat(tra).await;
    let tam = Tam::tao(&["anh-ai"]);
    let st = tam.trang_thai();
    let (ma, v) = cai(&st, json!({"nha_cung_cap": "custom:may-nha", "base_url": format!("{}/v1", cu.goc), "api_keys": [K1], "goc_thu": cu.goc})).await;
    assert_eq!(ma, 200, "{v}");
    let (ma, v) = cai(&st, json!({"nha_cung_cap": "custom:may-nha", "base_url": format!("{}/v1", moi.goc), "api_keys": {"giu": [0], "them": [K2]}, "goc_thu": moi.goc})).await;
    assert_eq!(ma, 200, "{v}");
    let get = moi.tim("/v1/models", |g| g.d("authorization") == format!("Bearer {K2}"));
    assert!(!get.is_empty(), "phải kiểm máy mới");
    assert!(get.iter().all(|x| *x), "chỉ gửi khoá nhập thêm tới máy mới");
}

#[tokio::test]
async fn gemini_danh_sach_rong_khong_doi_khoa() {
    let may = May::bat(|_, g| match g.duong.as_str() {
        "/v1beta/models?pageSize=1" => js(200, json!({"models": []})),
        "/v1beta/models?pageSize=1000" if g.d("x-goog-api-key") == K1 => js(200, json!({"models": []})),
        "/v1beta/models?pageSize=1000" => js(200, json!({"models": [{"name": "models/ve-image", "supportedGenerationMethods": ["generateContent"]}]})),
        "/v1beta/models/ve:generateContent" => js(200, json!({"candidates": [{"content": {"parts": [{"inlineData": {"data": B64.encode(PNG)}}]}}]})),
        _ => khong_co(),
    })
    .await;
    let tam = Tam::tao(&["anh-ai"]);
    let st = tam.trang_thai();
    assert_eq!(cai(&st, json!({"nha_cung_cap": "gemini", "api_keys": [K1, K2], "goc_thu": may.goc})).await.0, 200);
    let duong = "/v1beta/models?pageSize=1000";
    for _ in 0..50 {
        if !may.tim(duong, |_| ()).is_empty() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    for _ in 0..3 {
        let (_, v) = qt(&st, "GET", "/v1/models", Value::Null).await;
        assert!(!v["data"].as_array().into_iter().flatten().any(|m| m["id"] == "anh_ai/gemini/ve-image"));
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    assert_eq!(may.tim(duong, |g| g.d("x-goog-api-key") == K1), [true]);
    assert_eq!(ve(&st, "anh_ai/gemini/ve", Value::Null).await.0, 200);
    assert_eq!(may.tim("/v1beta/models/ve:", |g| g.d("x-goog-api-key") == K1), [true]);
}

#[tokio::test]
async fn gemini_lay_danh_sach_hong_thi_lan_sau_lay_lai() {
    let lan = Mutex::new(0_usize);
    let may = May::bat(move |_, g| match g.duong.as_str() {
        "/v1beta/models?pageSize=1" => js(200, json!({"models": []})),
        "/v1beta/models?pageSize=1000" => {
            let mut n = lan.lock().expect("khoá");
            *n += 1;
            if *n == 1 {
                return js(500, json!({"error": {"message": "tạm hỏng"}}));
            }
            js(200, json!({"models": [{"name": "models/ve-image", "supportedGenerationMethods": ["generateContent"]}]}))
        }
        _ => khong_co(),
    })
    .await;
    let tam = Tam::tao(&["anh-ai"]);
    let st = tam.trang_thai();
    assert_eq!(cai(&st, json!({"nha_cung_cap": "gemini", "api_keys": [K1, K2], "goc_thu": may.goc})).await.0, 200);
    let mut thay = false;
    for _ in 0..50 {
        let (_, v) = qt(&st, "GET", "/v1/models", Value::Null).await;
        thay = v["data"].as_array().into_iter().flatten().any(|m| m["id"] == "anh_ai/gemini/ve-image");
        if thay {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    assert!(thay, "lấy hỏng không được ghi mốc làm mới thành công");
    assert_eq!(may.tim("/v1beta/models?pageSize=1000", |g| g.d("x-goog-api-key") == K1), [true, true]);
}

#[tokio::test]
async fn gemini_lam_moi_tra_rong_giu_danh_sach_cu() {
    let lan = Arc::new(Mutex::new(0_usize));
    let lan2 = lan.clone();
    let may = May::bat(move |_, g| match g.duong.as_str() {
        "/v1beta/models?pageSize=1" => js(200, json!({"models": []})),
        "/v1beta/models?pageSize=1000" => {
            let mut n = lan2.lock().expect("khoá");
            *n += 1;
            if *n == 1 {
                js(200, json!({"models": [{"name": "models/ve-image", "supportedGenerationMethods": ["generateContent"]}]}))
            } else {
                js(200, json!({"models": []}))
            }
        }
        _ => khong_co(),
    })
    .await;
    let tam = Tam::tao(&["anh-ai"]);
    let st = tam.trang_thai();
    assert_eq!(cai(&st, json!({"nha_cung_cap": "gemini", "api_keys": [K1], "goc_thu": may.goc})).await.0, 200);
    let mut thay = false;
    for _ in 0..50 {
        let (_, v) = qt(&st, "GET", "/v1/models", Value::Null).await;
        thay = v["data"].as_array().into_iter().flatten().any(|m| m["id"] == "anh_ai/gemini/ve-image");
        if thay {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    assert!(thay, "lần đầu phải có model cũ");
}

#[tokio::test]
async fn cloudflare_luoc_do_429_thi_doi_khoa_de_sua_anh() {
    let may = May::bat(|_, g| {
        if g.duong.contains("/models/search") {
            return js(200, json!({"result": []}));
        }
        if g.duong.contains("/models/schema") {
            if g.d("authorization").contains(K1) {
                return js(429, json!({"errors": [{"message": "hết lượt"}]}));
            }
            return js(200, json!({"result": {"input": {"properties": {"multipart": {}}}}}));
        }
        if g.duong.contains("/run/") {
            return PNG.into_response();
        }
        khong_co()
    })
    .await;
    let tam = Tam::tao(&["anh-ai"]);
    let st = tam.trang_thai();
    let ch = json!({"nha_cung_cap": "cloudflare_ai", "api_keys": [K1, K2], "account_id": "0123456789abcdef0123456789abcdef", "goc_thu": may.goc});
    assert_eq!(cai(&st, ch).await.0, 200);
    for _ in 0..2 {
        let (ma, v) = sua(&st, Some(KHOA_QT), "anh_ai/cloudflare_ai/@cf/x", &[("image", PNG)]).await;
        assert_eq!(ma, 200, "{v}");
        dung_mot_anh(&v);
    }
    assert!(may.tim("/client/v4/accounts/", |g| g.duong.contains("/models/schema") && g.d("authorization").contains(K1)).iter().any(|x| *x));
    assert_eq!(may.tim("/client/v4/accounts/", |g| g.duong.contains("/run/")).iter().filter(|x| **x).count(), 2);
}

#[tokio::test]
async fn cloudflare_sua_anh_doi_khoa_khi_lay_luoc_do_bi_429() {
    let may = May::bat(|_, g| match g.duong.as_str() {
        d if d.contains("/ai/models/search") => js(200, json!({"result": []})),
        d if d.contains("/ai/models/schema") && g.d("authorization") == format!("Bearer {K1}") => js(429, json!({"errors": []})),
        d if d.contains("/ai/models/schema") && g.d("authorization") == format!("Bearer {K2}") => {
            js(200, json!({"result": {"input": {"properties": {"multipart": {"type": "object"}}}}}))
        }
        d if d.ends_with("/ai/run/@cf/a/sua") => PNG.into_response(),
        _ => khong_co(),
    })
    .await;
    let tam = Tam::tao(&["anh-ai"]);
    let st = tam.trang_thai();
    let tai_khoan = "0123456789abcdef0123456789abcdef";
    assert_eq!(cai(&st, json!({"nha_cung_cap": "cloudflare_ai", "account_id": tai_khoan, "api_keys": [K1, K2], "goc_thu": may.goc})).await.0, 200);
    let (ma, v) = sua(&st, Some(KHOA_QT), "anh_ai/cloudflare_ai/@cf/a/sua", &[("image", PNG)]).await;
    assert_eq!(ma, 200, "{v}");
    dung_mot_anh(&v);
    let goc = format!("/client/v4/accounts/{tai_khoan}/ai");
    assert_eq!(may.tim(&format!("{goc}/models/schema"), |g| (
        g.phuong_thuc == "GET", g.d("authorization") == format!("Bearer {K1}"), g.d("authorization") == format!("Bearer {K2}")
    )), [(true, true, false), (true, false, true)]);
    assert_eq!(may.tim(&format!("{goc}/run/"), |g| {
        g.phuong_thuc == "POST" && g.d("authorization") == format!("Bearer {K2}") && g.than.contains("input_image_0")
    }), [true]);
}

#[tokio::test]
async fn cloudflare_luoc_do_429_van_ve_bang_cau_mo_ta() {
    let may = May::bat(|_, g| match g.duong.as_str() {
        d if d.contains("/ai/models/search") => js(200, json!({"result": []})),
        d if d.contains("/ai/models/schema") => js(429, json!({"errors": []})),
        d if d.ends_with("/ai/run/@cf/x") => PNG.into_response(),
        _ => khong_co(),
    })
    .await;
    let tam = Tam::tao(&["anh-ai"]);
    let st = tam.trang_thai();
    let tai_khoan = "0123456789abcdef0123456789abcdef";
    assert_eq!(cai(&st, json!({"nha_cung_cap": "cloudflare_ai", "account_id": tai_khoan, "api_keys": [K1], "goc_thu": may.goc})).await.0, 200);
    let (ma, v) = ve(&st, "anh_ai/cloudflare_ai/@cf/x", Value::Null).await;
    assert_eq!(ma, 200, "{v}");
    dung_mot_anh(&v);
    let goc = format!("/client/v4/accounts/{tai_khoan}/ai");
    assert_eq!(may.tim(&format!("{goc}/models/schema"), |g| g.d("authorization") == format!("Bearer {K1}")), [true]);
    assert_eq!(may.tim(&format!("{goc}/run/"), |g| {
        g.phuong_thuc == "POST" && g.d("authorization") == format!("Bearer {K1}") && g.json() == json!({"prompt": "con mèo"})
    }), [true]);
}

#[tokio::test]
async fn huggingface_gui_khoa_khi_tim_noi_ve_va_van_co_duong_du_phong() {
    let may = May::bat(|_, g| match g.duong.as_str() {
        "/api/whoami-v2" => js(200, json!({})),
        d if d.starts_with("/api/models?") => js(200, json!([])),
        d if d.starts_with("/api/models/gia/ve?") && g.d("authorization") == format!("Bearer {K1}") => {
            js(200, json!({"inferenceProviderMapping": {"fal-ai": {"status": "live", "task": "text-to-image", "providerId": "gia/anh"}}}))
        }
        d if d.starts_with("/api/models/") => js(429, json!({"error": "hết lượt"})),
        "/fal-ai/gia/anh" => js(200, json!({"images": [{"url": format!("data:image/png;base64,{}", B64.encode(PNG))}]})),
        "/hf-inference/models/gia/du-phong" => PNG.into_response(),
        _ => khong_co(),
    })
    .await;
    let tam = Tam::tao(&["anh-ai"]);
    let st = tam.trang_thai();
    assert_eq!(cai(&st, json!({"nha_cung_cap": "huggingface", "api_keys": [K1], "goc_thu": may.goc})).await.0, 200);
    for model in ["gia/ve", "gia/du-phong"] {
        let (ma, v) = ve(&st, &format!("anh_ai/huggingface/{model}"), Value::Null).await;
        assert_eq!(ma, 200, "{v}");
        dung_mot_anh(&v);
    }
    assert_eq!(may.tim("/api/models/", |g| g.phuong_thuc == "GET" && g.d("authorization") == format!("Bearer {K1}")), [true, true]);
    assert_eq!(may.tim("/fal-ai/gia/anh", |g| g.phuong_thuc == "POST"), [true]);
    assert_eq!(may.tim("/hf-inference/models/", |g| g.duong.clone()), ["/hf-inference/models/gia/du-phong"]);
}

#[tokio::test]
async fn khoa_khong_bi_dem_sang_noi_khac() {
    let may = May::bat(|_, g| {
        let gg = g.d("x-goog-api-key");
        match g.duong.split('?').next().unwrap_or("") {
            "/v1beta/models" if gg == K1 || gg == K2 => js(200, json!({"models": []})),
            "/v1beta/models" => js(400, json!({"error": {"code": 400, "message": "API key not valid", "details": [{"reason": "API_KEY_INVALID"}]}})),
            "/api/whoami-v2" => js(401, json!({"message": "Incorrect API key provided: khoa-gi****0001"})),
            "/v1beta/models/ve:generateContent" if gg == K1 => js(429, json!({"error": {"message": "hết"}})),
            "/v1beta/models/ve:generateContent" => js(200, json!({"candidates": [{"content": {"parts": [
                {"thought": true, "inlineData": {"mimeType": "image/png", "data": B64.encode([PNG, b"nhap"].concat())}},
                {"text": "đây"}, {"inlineData": {"mimeType": "image/png", "data": B64.encode(PNG)}}]}, "finishReason": "STOP"}]})),
            "/v1beta/models/cam:generateContent" => js(200, json!({"candidates": [{"finishReason": "IMAGE_SAFETY"}]})),
            "/v1beta/models/chu:generateContent" => js(200, json!({"candidates": [{"content": {"parts": [{"text": "không vẽ"}]}, "finishReason": "STOP"}]})),
            _ => khong_co(),
        }
    })
    .await;
    let tam = Tam::tao(&["anh-ai"]);
    let st = tam.trang_thai();
    let (ma, v) = cai(&st, json!({"nha_cung_cap": "gemini", "api_keys": ["khoa-hong-0000000000", K1, K2], "goc_thu": may.goc})).await;
    assert_eq!((ma, v["ket_qua_tung_khoa"].as_array().map(|a| a.iter().map(|k| k["ok"] == true).collect::<Vec<_>>())), (200, Some(vec![false, true, true])), "{v}");
    assert!(!tam.doc("bi_mat/anh-ai.json").contains("khoa-hong"), "khoá sai không được giữ");

    // Khoá một hết lượt thì khoá hai vẽ; lượt sau không thử lại khoá đang nghỉ. Bản nháp «thought» không phải ảnh trả lời.
    for _ in 0..3 {
        let (ma, v) = ve(&st, "anh_ai/gemini/ve", Value::Null).await;
        assert_eq!(ma, 200, "{v}");
        dung_mot_anh(&v);
    }
    let gui = may.tim("/v1beta/models/ve:", |g| (g.d("x-goog-api-key") == K1, g.json()["generationConfig"]["imageConfig"]["aspectRatio"].clone(), g.duong.contains("key=")));
    assert_eq!(gui.iter().filter(|g| g.0).count(), 1);
    assert!(gui.iter().all(|g| g.1 == "16:9" && !g.2), "{gui:?}");
    for (m, code) in [("cam", "content_policy_violation"), ("chu", "no_image")] {
        assert_eq!(ve(&st, &format!("anh_ai/gemini/{m}"), Value::Null).await.1["error"]["code"], code);
    }

    // Gọi tên nơi khác, hay đường dẫn lạ trong tên model: từ chối trước khi ra mạng.
    let truoc = may.goi.lock().expect("khoá").len();
    for (m, code) in [("anh_ai/huggingface/a/b", "model_not_found"), ("anh_ai/stability_ai/core", "model_not_found"), ("anh_ai/gemini/../x", "invalid_model"), ("anh_ai/gemini/ve?key=1", "invalid_model")] {
        let (ma, v) = ve(&st, m, Value::Null).await;
        assert_eq!((ma, v["error"]["code"].as_str()), (400, Some(code)), "{m}: {v}");
    }
    assert_eq!(may.goi.lock().expect("khoá").len(), truoc);

    // Đổi nơi cung cấp mà để trống khoá: khoá cũ không được gửi sang nơi mới, cấu hình cũ còn nguyên.
    let (ma, v) = cai(&st, json!({"nha_cung_cap": "huggingface"})).await;
    assert!(ma == 400 && v["loi"].as_str().is_some_and(|l| l.contains("Chưa nhập khoá")), "{v}");
    assert!(may.tim("/api/whoami-v2", |_| ()).is_empty());
    let (ma, v) = cai(&st, json!({"nha_cung_cap": "huggingface", "api_keys": {"them": ["khoa-moi-sai-00000001"]}})).await;
    assert!(ma == 400 && !v.to_string().contains("khoa-gi"), "không chuyển phần khoá họ nhắc lại: {v}");
    assert_eq!(may.tim("/api/whoami-v2", |g| g.d("authorization").to_string()), ["Bearer khoa-moi-sai-00000001"]);
    assert_eq!(ve(&st, "anh_ai/gemini/ve", Value::Null).await.0, 200);

    // Khởi động lại vẫn dùng được từ đĩa; khoá không lộ ở trạng thái.
    let st2 = tam.trang_thai();
    assert_eq!(ve(&st2, "anh_ai/gemini/ve", Value::Null).await.0, 200);
    let (_, v) = goi(&st2, "GET", "/health", None, Value::Null).await;
    assert!(!v.to_string().contains(K1) && !v.to_string().contains(K2), "{v}");
}

#[tokio::test]
async fn doi_dia_chi_giu_ten_khong_gui_khoa_cu() {
    let cu = May::bat(|_, _| js(200, json!({"data": []}))).await;
    let moi = May::bat(|_, _| js(200, json!({"data": []}))).await;
    let tam = Tam::tao(&["anh-ai"]);
    let st = tam.trang_thai();
    assert_eq!(cai(&st, json!({"nha_cung_cap": "custom:thu", "base_url": format!("{}/v1", cu.goc), "api_keys": [K1]})).await.0, 200);
    assert!(cu.tim("/v1/models", |g| g.d("authorization") == format!("Bearer {K1}")).contains(&true));
    assert_eq!(cai(&st, json!({"nha_cung_cap": "custom:thu", "base_url": format!("{}/v1", moi.goc)})).await.0, 200);
    let gui = moi.tim("/v1/models", |g| g.phuong_thuc == "GET" && g.d("authorization").is_empty());
    assert!(!gui.is_empty() && gui.iter().all(|x| *x), "máy mới phải được kiểm không kèm khoá cũ");
    assert!(!tam.doc("bi_mat/anh-ai.json").contains(K1));
}

#[tokio::test]
async fn bfl_cloudflare_huggingface_nvidia() {
    let may = May::bat(|goc, g| {
        let anh = || B64.encode(PNG);
        let than = |p: Value| json!({"post": {"requestBody": {"content": {"application/json": {"schema": p}}}}});
        let fmt = json!({"anyOf": [{"$ref": "#/components/schemas/F"}, {"type": "null"}]});
        match g.duong.as_str() {
            "/openapi.json" => js(200, json!({"components": {"schemas": {"F": {"enum": ["jpeg", "png"]}}}, "paths": {
                "/v1/flux-2-pro": than(json!({"required": ["prompt"], "properties": {"prompt": {"type": "string"}, "input_image": {"anyOf": [{"type": "string"}]}, "width": {"minimum": 64.0}, "height": {}, "output_format": fmt}})),
                "/v1/flux-3-video": than(json!({"required": ["prompt"], "properties": {"prompt": {"type": "string"}, "aspect_ratio": {}, "duration": {}}})),
                "/v1/credits": {"get": {}}}})),
            "/v1/credits" => js(200, json!({"credits": 1})),
            "/v1/flux-2-pro" => js(200, json!({"id": "1", "polling_url": format!("{goc}/theo-doi")})),
            "/theo-doi" if g.d("x-key") == K1 => js(200, json!({"status": "Ready", "result": {"sample": format!("{goc}/kho.png")}})),
            "/kho.png" => PNG.into_response(),

            d if d.contains("/ai/models/search") => js(200, json!({"result": [{"name": "@cf/a/hai"}]})),
            d if d.contains("/ai/models/schema") && d.ends_with("hai") => js(200, json!({"result": {"input": {"properties": {"multipart": {"type": "object"}}}}})),
            d if d.contains("/ai/models/schema") => js(200, json!({"result": {"input": {"properties": {"prompt": {"type": "string"}, "steps": {}}}}})),
            d if d.ends_with("/ai/run/@cf/a/hai") => js(200, json!({"result": {"image": anh()}})),
            d if d.ends_with("/ai/run/@cf/a/mot") => PNG.into_response(),

            "/api/whoami-v2" => js(200, json!({"name": "a"})),
            d if d.starts_with("/api/models/to/fal") => js(200, json!({"inferenceProviderMapping": {"fal-ai": {"status": "live", "providerId": "fal-ai/x", "task": "text-to-image"}}})),
            d if d.starts_with("/api/models/to/khac") => js(200, json!({"inferenceProviderMapping": {"replicate": {"status": "live", "task": "text-to-image"}}})),
            d if d.starts_with("/api/models/to/hf") => js(200, json!({"inferenceProviderMapping": {"hf-inference": {"status": "live", "task": "text-to-image"}}})),
            "/hf-inference/models/to/hf" => PNG.into_response(),
            "/fal-ai/fal-ai/x" => js(200, json!({"images": [{"url": format!("{goc}/kho.png")}]})),

            "/v1/genai/black-forest-labs/flux.2-klein-4b" if g.d("authorization") != format!("Bearer {K1}") => js(401, json!({"title": "Unauthorized"})),
            "/v1/genai/black-forest-labs/flux.2-klein-4b" if g.json()["prompt"].is_null() => js(422, json!({"detail": [{"msg": "Field required"}]})),
            "/v1/genai/black-forest-labs/flux.2-klein-4b" => js(200, json!({"artifacts": [{"base64": anh(), "finishReason": "SUCCESS"}]})),
            _ => khong_co(),
        }
    })
    .await;
    let tam = Tam::tao(&["anh-ai"]);
    let st = tam.trang_thai();
    let dat = |nha: &str, khoa: &str| json!({"nha_cung_cap": nha, "api_keys": [khoa], "goc_thu": may.goc, "account_id": "0123456789abcdef0123456789abcdef"});

    assert_eq!(cai(&st, dat("black_forest_labs", K1)).await.0, 200);
    let (ma, v) = ve(&st, "anh_ai/black_forest_labs/flux-2-pro", Value::Null).await;
    assert_eq!(ma, 200, "{v}");
    dung_mot_anh(&v);
    dung_mot_anh(&sua(&st, Some(KHOA_QT), "anh_ai/black_forest_labs/flux-2-pro", &[("image", PNG)]).await.1);
    let gui = may.tim("/v1/flux-2-pro", Goi::json);
    assert_eq!(gui[1], json!({"prompt": "đội mũ", "input_image": B64.encode(PNG)}), "sửa ảnh thì giữ kích thước gốc");
    assert_eq!(ve(&st, "anh_ai/black_forest_labs/flux-3-video", Value::Null).await.1["error"]["code"], "model_not_found");

    let (ma, v) = cai(&st, json!({"nha_cung_cap": "cloudflare_ai", "api_keys": [K2], "account_id": "../x"})).await;
    assert!(ma == 400 && v.to_string().contains("32 ký tự"), "{v}");
    assert_eq!(cai(&st, dat("cloudflare_ai", K2)).await.0, 200);
    dung_mot_anh(&ve(&st, "anh_ai/cloudflare_ai/@cf/a/mot", Value::Null).await.1);
    dung_mot_anh(&ve(&st, "anh_ai/cloudflare_ai/@cf/a/hai", Value::Null).await.1);
    let run = "/client/v4/accounts/0123456789abcdef0123456789abcdef/ai/run/@cf/a/";
    assert_eq!(may.tim(&format!("{run}mot"), Goi::json), [json!({"prompt": "con mèo"})], "model không khai kích thước thì không gửi");
    assert!(may.tim(&format!("{run}hai"), |g| g.d("content-type").starts_with("multipart/form-data") && g.than.contains("1792"))[0]);

    assert_eq!(cai(&st, dat("huggingface", "khoa-hf-000000000001")).await.0, 200);
    dung_mot_anh(&ve(&st, "anh_ai/huggingface/to/hf", Value::Null).await.1);
    dung_mot_anh(&ve(&st, "anh_ai/huggingface/to/fal", Value::Null).await.1);
    let (ma, v) = ve(&st, "anh_ai/huggingface/to/khac", Value::Null).await;
    assert!(ma == 400 && v.to_string().contains("replicate"), "{v}");
    assert_eq!(sua(&st, Some(KHOA_QT), "anh_ai/huggingface/to/hf", &[("image", PNG)]).await.0, 400);

    let (ma, v) = cai(&st, dat("nvidia_nim_image", "khoa-nvidia-sai-000001")).await;
    assert!(ma == 400 && v["loi"].as_str().is_some_and(|l| l.contains("401")), "{v}");
    let (ma, v) = cai(&st, dat("nvidia_nim_image", K1)).await;
    assert_eq!(ma, 200, "{v}");
    let (_, v) = ve(&st, "anh_ai/nvidia_nim_image/black-forest-labs/flux.2-klein-4b", json!({"n": 3})).await;
    assert_eq!(v["data"].as_array().map(Vec::len), Some(3), "mỗi lượt một ảnh thì gọi đủ ba lượt: {v}");
    let gui = may.tim("/v1/genai/", Goi::json);
    assert_eq!(gui.last(), Some(&json!({"prompt": "con mèo", "width": 1344, "height": 768})));
    let (_, v) = ve(&st, "anh_ai/nvidia_nim_image/black-forest-labs/flux.2-klein-4b", json!({"response_format": "url"})).await;
    assert_eq!(v["data"][0]["url"], format!("data:image/png;base64,{}", B64.encode(PNG)));
    let (ma, v) = ve(&st, "anh_ai/nvidia_nim_image/a", json!({"n": 5})).await;
    assert_eq!((ma, v["error"]["code"].as_str()), (400, Some("invalid_value")));
    for (nha, cau) in [("flow", "CAPTCHA"), ("stability_ai", "đã đóng"), ("la", "một trong")] {
        let (ma, v) = cai(&st, dat(nha, K1)).await;
        assert!(ma == 400 && v["loi"].as_str().is_some_and(|l| l.contains(cau)), "{v}");
    }
}

#[tokio::test]
async fn may_chu_tu_khai_va_sdwebui() {
    let may = May::bat(|goc, g| match g.duong.as_str() {
        "/v1/models" => js(200, json!({"data": [{"id": "ve"}, {"id": "chat", "architecture": {"output_modalities": ["text"]}}]})),
        "/v1/images/generations" | "/v1/images/edits" if g.than.contains("qua-chat") => khong_co(),
        "/v1/images/generations" if g.json()["model"] == "link-la" => js(200, json!({"data": [{"url": "http://169.254.169.254/latest"}]})),
        "/v1/images/generations" => js(200, json!({"data": [{"url": "/media/a.png"}]})),
        "/v1/images/edits" => js(200, json!({"data": [{"b64_json": B64.encode(PNG)}]})),
        "/v1/chat/completions" if g.json()["model"] == "qua-chat-hong" => js(500, json!({"error": {"message": "máy chat hỏng"}})),
        "/v1/chat/completions" if g.json()["model"] == "qua-chat" => {
            js(200, json!({"choices": [{"message": {"content": "", "images": [{"type": "image_url", "image_url": {"url": format!("data:image/png;base64,{}", B64.encode(PNG))}}]}}]}))
        }
        "/v1/chat/completions" => js(200, json!({"choices": [{"message": {"content": format!("xem ![x]({goc}/bi-mat)")}}]})),
        "/media/a.png" => PNG.into_response(),
        "/sdapi/v1/sd-models" => js(200, json!([{"model_name": "sdxl 1.0"}])),
        "/sdapi/v1/txt2img" | "/sdapi/v1/img2img" => js(200, json!({"images": [B64.encode(PNG), B64.encode(PNG), B64.encode(PNG)]})),
        _ => khong_co(),
    })
    .await;
    let tam = Tam::tao(&["anh-ai"]);
    let st = tam.trang_thai();
    assert_eq!(cai(&st, json!({"nha_cung_cap": "custom:nha"})).await.0, 400, "thiếu địa chỉ");
    let (ma, v) = cai(&st, json!({"nha_cung_cap": "custom:nha", "base_url": may.goc})).await;
    assert_eq!(ma, 200, "máy trong nhà có thể không cần khoá: {v}");
    dung_mot_anh(&ve(&st, "anh_ai/custom:nha/ve", Value::Null).await.1);
    dung_mot_anh(&ve(&st, "anh_ai/custom:nha/qua-chat", Value::Null).await.1);
    let (ma, v) = ve(&st, "anh_ai/custom:nha/qua-chat-hong", Value::Null).await;
    assert_eq!((ma, v["error"]["code"].as_str()), (502, Some("upstream_error")), "lỗi chat thật không bị lỗi 404 đường ảnh che: {v}");
    dung_mot_anh(&sua(&st, Some(KHOA_QT), "anh_ai/custom:nha/ve", &[("image[]", PNG), ("image[]", PNG), ("mask", PNG)]).await.1);
    assert!(may.tim("/v1/images/edits", |g| g.than.matches("name=\"image[]\"").count() == 2 && g.than.contains("name=\"mask\""))[0]);
    // Link do máy chủ hay model trả về không dẫn được tới địa chỉ nội bộ; link nằm trong chữ thì không tải.
    assert_ne!(ve(&st, "anh_ai/custom:nha/link-la", Value::Null).await.0, 200);
    assert_ne!(ve(&st, "anh_ai/custom:nha/qua-chat-link", Value::Null).await.0, 200);
    assert!(may.tim("/bi-mat", |_| ()).is_empty());
    let (ma, v) = sua(&st, Some(KHOA_QT), "anh_ai/custom:nha/ve", &[("image", b"<html>")]).await;
    assert_eq!((ma, v["error"]["code"].as_str()), (400, Some("invalid_image")));

    assert_eq!(cai(&st, json!({"nha_cung_cap": "sdwebui", "base_url": may.goc})).await.0, 200);
    let (ma, v) = ve(&st, "anh_ai/sdwebui/sdxl 1.0", json!({"n": 2})).await;
    assert!(ma == 200 && v["data"].as_array().map(Vec::len) == Some(2), "{v}");
    assert_eq!(may.tim("/sdapi/v1/txt2img", |g| (g.json()["override_settings"]["sd_model_checkpoint"].clone(), g.json()["batch_size"].clone())), [(json!("sdxl 1.0"), json!(2))]);
    dung_mot_anh(&sua(&st, Some(KHOA_QT), "anh_ai/sdwebui/sdxl 1.0", &[("image", PNG)]).await.1);
}

#[tokio::test]
async fn sua_anh_khong_tu_doi_n_sai_thanh_mot() {
    let may = May::bat(|_, g| match g.duong.as_str() {
        "/v1/models" => js(200, json!({"data": [{"id": "ve"}]})),
        "/v1/images/edits" => js(200, json!({"data": [{"b64_json": B64.encode(PNG)}]})),
        _ => khong_co(),
    })
    .await;
    let tam = Tam::tao(&["anh-ai"]);
    let st = tam.trang_thai();
    assert_eq!(cai(&st, json!({"nha_cung_cap": "custom:nha", "base_url": may.goc})).await.0, 200);
    let mut than = Vec::new();
    for (k, v) in [("model", "anh_ai/custom:nha/ve"), ("prompt", "đội mũ"), ("n", "ba")] {
        than.extend(format!("--RANH\r\nContent-Disposition: form-data; name=\"{k}\"\r\n\r\n{v}\r\n").into_bytes());
    }
    than.extend_from_slice(b"--RANH\r\nContent-Disposition: form-data; name=\"image\"; filename=\"a.png\"\r\nContent-Type: image/png\r\n\r\n");
    than.extend_from_slice(PNG);
    than.extend_from_slice(b"\r\n--RANH--\r\n");
    let req = Request::builder()
        .method("POST")
        .uri("/v1/images/edits")
        .header("host", "testserver")
        .header("authorization", format!("Bearer {KHOA_QT}"))
        .header("content-type", "multipart/form-data; boundary=RANH")
        .body(Body::from(than))
        .expect("yêu cầu");
    let r = tao_router(st).oneshot(req).await.expect("gọi");
    assert_eq!(r.status(), StatusCode::BAD_REQUEST);
    let tho = to_bytes(r.into_body(), 4 << 20).await.expect("thân");
    let v: Value = serde_json::from_slice(&tho).expect("JSON");
    assert_eq!(v["error"]["code"], "invalid_value");
    assert!(may.tim("/v1/images/edits", |_| ()).is_empty());
}

#[tokio::test]
async fn custom_doi_dia_chi_giu_ten_thi_khong_gui_khoa_cu() {
    let tra = |_: &str, g: &Goi| match g.duong.as_str() {
        "/v1/models" => js(200, json!({"data": [{"id": "ve"}]})),
        "/v1/images/generations" => js(200, json!({"data": [{"url": "/media/a.png"}]})),
        "/media/a.png" => PNG.into_response(),
        _ => khong_co(),
    };
    let may1 = May::bat(tra).await;
    let may2 = May::bat(tra).await;
    let tam = Tam::tao(&["anh-ai"]);
    let st = tam.trang_thai();
    assert_eq!(cai(&st, json!({"nha_cung_cap": "custom:nha", "base_url": may1.goc, "api_keys": [K1]})).await.0, 200);
    assert_eq!(cai(&st, json!({"nha_cung_cap": "custom:nha", "base_url": may2.goc})).await.0, 200);
    assert!(may2.tim("/v1/models", |g| g.d("authorization").contains(K1)).iter().all(|x| !*x), "khoá máy cũ không sang máy mới");
}

/// Máy Gemini giả cho việc vẽ: mỗi khoá có một kết quả riêng (`kq(khoá)`), danh sách model mở cho mọi khoá.
async fn may_gemini_ve(kq: impl Fn(&str) -> Response + Send + Sync + 'static) -> May {
    May::bat(move |_, g| match g.duong.split('?').next().unwrap_or("") {
        "/v1beta/models" => js(200, json!({"models": []})),
        "/v1beta/models/ve:generateContent" => kq(g.d("x-goog-api-key")),
        _ => khong_co(),
    })
    .await
}

fn gemini_ve_duoc() -> Response {
    js(200, json!({"candidates": [{"content": {"parts": [{"inlineData": {"mimeType": "image/png", "data": B64.encode(PNG)}}]}, "finishReason": "STOP"}]}))
}

fn khoa_da_goi_ve(may: &May) -> Vec<&'static str> {
    may.tim("/v1beta/models/ve:", |g| if g.d("x-goog-api-key") == K1 { "K1" } else { "K2" })
}

#[tokio::test]
async fn khoa_403_tron_chi_nghi_khi_khoa_sau_ve_duoc() {
    let may = may_gemini_ve(|k| if k == K1 { js(403, json!({"error": {"message": "Forbidden", "status": "PERMISSION_DENIED"}})) } else { gemini_ve_duoc() }).await;
    let tam = Tam::tao(&["anh-ai"]);
    let st = tam.trang_thai();
    assert_eq!(cai(&st, json!({"nha_cung_cap": "gemini", "api_keys": [K1, K2], "goc_thu": may.goc})).await.0, 200);
    for _ in 0..4 {
        let (ma, v) = ve(&st, "anh_ai/gemini/ve", Value::Null).await;
        assert_eq!(ma, 200, "{v}");
        dung_mot_anh(&v);
    }
    // Điểm xuất phát xoay vòng nên không đoán thứ tự; K1 bị 403 đúng một lần rồi K2 vẽ được ⇒ K1 nghỉ có hạn và 3 lượt
    // sau không gọi K1 nữa (nếu không ghi nghỉ thì xoay vòng sẽ đưa K1 lên đầu thêm một lần trong 4 lượt).
    let l = khoa_da_goi_ve(&may);
    assert_eq!((l.iter().filter(|k| **k == "K1").count(), l.len()), (1, 5), "{l:?}");
}

#[tokio::test]
async fn moi_khoa_cung_403_tron_thi_tra_loi_goc_va_khong_khoa_nao_bi_ghi_nghi() {
    let may = may_gemini_ve(|_| js(403, json!({"error": {"message": "Forbidden", "status": "PERMISSION_DENIED"}}))).await;
    let tam = Tam::tao(&["anh-ai"]);
    let st = tam.trang_thai();
    assert_eq!(cai(&st, json!({"nha_cung_cap": "gemini", "api_keys": [K1, K2], "goc_thu": may.goc})).await.0, 200);
    for _ in 0..2 {
        let (ma, v) = ve(&st, "anh_ai/gemini/ve", Value::Null).await;
        assert_eq!((ma, v["error"]["code"].as_str()), (502, Some("upstream_forbidden")), "{v}");
        assert!(v.to_string().contains("Forbidden") && !v.to_string().contains(K1) && !v.to_string().contains(K2), "{v}");
    }
    // Không ai bị ghi: lượt 2 vẫn thử lại cả hai khoá (trước đây lượt 2 trả lời «khoá bị từ chối» mà không gọi).
    assert_eq!(khoa_da_goi_ve(&may).len(), 4);
}

#[tokio::test]
async fn khoa_403_roi_khoa_sau_het_luot_thi_khoa_403_khong_bi_ghi() {
    let may = may_gemini_ve(|k| if k == K1 { js(403, json!({"error": {"message": "Forbidden"}})) } else { js(429, json!({"error": {"message": "hết"}})) }).await;
    let tam = Tam::tao(&["anh-ai"]);
    let st = tam.trang_thai();
    assert_eq!(cai(&st, json!({"nha_cung_cap": "gemini", "api_keys": [K1, K2], "goc_thu": may.goc})).await.0, 200);
    assert_eq!(ve(&st, "anh_ai/gemini/ve", Value::Null).await.0, 429);
    assert_eq!(ve(&st, "anh_ai/gemini/ve", Value::Null).await.0, 502);
    // K2 (429) nghỉ ngay; K1 chưa có bằng chứng nên lượt 2 vẫn được thử lại: K1 hai lần, K2 một lần (trước đây K1 bị nghỉ ngay
    // từ lượt 1 nên lượt 2 không gọi gì).
    let l = khoa_da_goi_ve(&may);
    assert_eq!((l.iter().filter(|k| **k == "K1").count(), l.iter().filter(|k| **k == "K2").count()), (2, 1), "{l:?}");
}

#[tokio::test]
async fn bon_403_kem_ma_khoa_sai_cau_truc_van_danh_dau_ngay() {
    let hong = || js(403, json!({"error": {"code": 403, "message": "API key not valid", "details": [{"reason": "API_KEY_INVALID"}]}}));
    let may = may_gemini_ve(move |k| if k == K1 { hong() } else { js(429, json!({"error": {"message": "hết"}})) }).await;
    let tam = Tam::tao(&["anh-ai"]);
    let st = tam.trang_thai();
    assert_eq!(cai(&st, json!({"nha_cung_cap": "gemini", "api_keys": [K1, K2], "goc_thu": may.goc})).await.0, 200);
    for _ in 0..2 {
        let _ = ve(&st, "anh_ai/gemini/ve", Value::Null).await;
    }
    // Mã cấu trúc «khoá sai» có sẵn ⇒ K1 nghỉ ngay lượt 1 (không đợi khoá khác), lượt 2 không còn khoá nào để gọi:
    // mỗi khoá đúng một lần (nếu coi là 403 trơn thì K1 được thử lại ở lượt 2).
    let l = khoa_da_goi_ve(&may);
    assert_eq!((l.iter().filter(|k| **k == "K1").count(), l.len()), (1, 2), "{l:?}");
}
