#![forbid(unsafe_code)]

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use axum::body::{Body, to_bytes};
use axum::http::{HeaderMap, Method, Request, StatusCode, header};
use axum::response::{IntoResponse, Json};
use axum::routing::{get, post};
use axum::Router;
use serde_json::{Value, json};
use tokio::net::TcpListener;
use tower::ServiceExt;

use may_chu::cau_hinh::CauHinh;
use may_chu::crypto::sha256_hex;
use may_chu::{AppState, tao_router};

const KHOA_QT: &str = "khoa-quan-tri-api-modules-0001";
const KHOA_KHACH: &str = "w2a_khach_api_modules_000000000000000000000001";

struct ThuMucTam {
    duong_dan: PathBuf,
}

impl ThuMucTam {
    fn tao(nhan: &str) -> Self {
        static DEM: AtomicU64 = AtomicU64::new(0);
        let id = DEM.fetch_add(1_u64, Ordering::Relaxed);
        let pid = std::process::id();
        let dir = std::env::temp_dir().join(format!("w2a-api-modules-test-{nhan}-{pid}-{id}"));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("tạo thư mục tạm");
        Self { duong_dan: dir }
    }

    fn path(&self) -> &Path {
        &self.duong_dan
    }
}

impl Drop for ThuMucTam {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.duong_dan);
    }
}

fn ghi_khoa_khach(data_dir: &Path) {
    let bam = sha256_hex(KHOA_KHACH.as_bytes());
    let noi_dung = json!({
        "khoa": [
            {
                "id": "khach-test-1",
                "nhan": "Khách test",
                "bat": true,
                "pham_vi": ["chat"],
                "bam": bam,
                "so_luot": 0_u64
            }
        ]
    });
    fs::write(
        data_dir.join("khoa_khach.json"),
        serde_json::to_vec(&noi_dung).expect("json"),
    )
    .expect("ghi khoa_khach.json");
}

fn tao_app(data_dir: &Path, them: &[(&str, &str)]) -> Router {
    ghi_khoa_khach(data_dir);
    let mut env: HashMap<String, String> = HashMap::new();
    env.insert(
        "WEB2API_DATA".to_string(),
        data_dir.to_string_lossy().to_string(),
    );
    env.insert("WEB2API_ADMIN_KEY".to_string(), KHOA_QT.to_string());
    env.insert("WEB2API_TEST_CHO_PHEP_LOOPBACK".to_string(), "1".to_string());
    env.insert("WEB2API_THU_CHAT_GIAN_CACH_GIAY".to_string(), "5".to_string());
    for (k, v) in them {
        env.insert((*k).to_string(), (*v).to_string());
    }
    let cau_hinh = CauHinh::tu_tra_cuu(|ten| env.get(ten).cloned());
    let state = AppState::moi(cau_hinh).expect("tạo AppState");
    tao_router(state)
}

fn tao_module_python(data_dir: &Path, id: &str, tien_to: &str, can_module: &[&str], co_jwt: bool) {
    let dir = data_dir.join("modules").join(id);
    fs::create_dir_all(&dir).expect("tạo thư mục module");
    let manifest = json!({
        "id": id,
        "ten": format!("Module {id}"),
        "mo_ta": "Module giả lập Python",
        "loai": "ai",
        "giao_thuc": "openai",
        "tien_to": tien_to,
        "hang": "A",
        "phien_ban": "1.0.0",
        "cung_cap": ["chat"],
        "can_module": can_module,
        "truong_cau_hinh": [
            {
                "khoa": "api_key",
                "nhan": "Khoá API",
                "kieu": "bi_mat",
                "bat_buoc": true
            }
        ],
        "tai_nguyen": {}
    });
    fs::write(
        dir.join("manifest.json"),
        serde_json::to_vec_pretty(&manifest).expect("manifest json"),
    )
    .expect("ghi manifest.json");
    let code = if co_jwt {
        "def jwt_trang_thai():\n    return {}\n"
    } else {
        "def chat():\n    return {}\n"
    };
    fs::write(dir.join("module.py"), code).expect("ghi module.py");
}

fn tao_req(method: Method, uri: &str, token: Option<&str>, body: Option<Value>) -> Request<Body> {
    let mut builder = Request::builder().method(method).uri(uri);
    if let Some(tok) = token {
        builder = builder.header(header::AUTHORIZATION, format!("Bearer {tok}"));
    }
    if let Some(v) = body {
        let raw = serde_json::to_vec(&v).expect("body json");
        builder
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(raw))
            .expect("req")
    } else {
        builder.body(Body::empty()).expect("req")
    }
}

async fn doc_resp(resp: axum::response::Response) -> (StatusCode, HeaderMap, Value) {
    let status = resp.status();
    let headers = resp.headers().clone();
    let bytes = to_bytes(resp.into_body(), 4 * 1024 * 1024)
        .await
        .expect("đọc body");
    let val = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    (status, headers, val)
}

async fn khoi_dong_mock_openai(api_key_dung: &str) -> String {
    let key = api_key_dung.to_string();
    let app = Router::new()
        .route(
            "/v1/models",
            get({
                let key = key.clone();
                move |req: Request<Body>| {
                    let key = key.clone();
                    async move {
                        let auth = req
                            .headers()
                            .get(header::AUTHORIZATION)
                            .and_then(|v| v.to_str().ok())
                            .unwrap_or("");
                        if auth == "Bearer khoa-het-han-muc" {
                            return (
                                StatusCode::TOO_MANY_REQUESTS,
                                Json(json!({ "error": { "message": "rate limited" } })),
                            )
                                .into_response();
                        }
                        if auth != format!("Bearer {key}") {
                            return (
                                StatusCode::UNAUTHORIZED,
                                Json(json!({ "error": { "message": "invalid key" } })),
                            )
                                .into_response();
                        }
                        (
                            StatusCode::OK,
                            Json(json!({
                                "object": "list",
                                "data": [
                                    { "id": "gpt-mini", "name": "GPT Mini" },
                                    { "id": "gpt-pro", "name": "GPT Pro" }
                                ]
                            })),
                        )
                            .into_response()
                    }
                }
            }),
        )
        .route(
            "/v1/chat/completions",
            post({
                let key = key.clone();
                move |req: Request<Body>| {
                    let key = key.clone();
                    async move {
                        let auth = req
                            .headers()
                            .get(header::AUTHORIZATION)
                            .and_then(|v| v.to_str().ok())
                            .unwrap_or("");
                        if auth != format!("Bearer {key}") {
                            return (
                                StatusCode::UNAUTHORIZED,
                                Json(json!({ "error": { "message": "invalid key" } })),
                            )
                                .into_response();
                        }
                        (
                            StatusCode::OK,
                            Json(json!({
                                "id": "chatcmpl-test",
                                "object": "chat.completion",
                                "choices": [
                                    {
                                        "index": 0_u64,
                                        "message": { "role": "assistant", "content": "OK" },
                                        "finish_reason": "stop"
                                    }
                                ]
                            })),
                        )
                            .into_response()
                    }
                }
            }),
        );

    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("local_addr");
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    format!("http://{addr}/v1")
}

async fn khoi_dong_mock_openai_khong_v1() -> String {
    let app = Router::new().route(
        "/models",
        get(|| async {
            (
                StatusCode::OK,
                Json(json!({
                    "object": "list",
                    "data": [{ "id": "deepseek-chat" }]
                })),
            )
        }),
    );
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("local_addr");
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    format!("http://{addr}/v1")
}

async fn khoi_dong_mock_gpu_node() -> String {
    let app = Router::new()
        .route(
            "/health",
            get(|| async {
                (
                    StatusCode::OK,
                    Json(json!({
                        "ok": true,
                        "phien_ban": "0.2.0",
                        "gpu": [
                            {
                                "ten": "RTX 4090",
                                "vram_tong_mb": 24576,
                                "vram_dung_mb": 4096,
                                "nhiet_c": 52,
                                "tai_pct": 18
                            }
                        ],
                        "mo_hinh_da_nap": ["qwen-7b"],
                        "hang_doi": { "dang_chay": 1, "cho": 0 }
                    })),
                )
            }),
        )
        .route(
            "/.well-known/w2a-node",
            get(|| async {
                (
                    StatusCode::OK,
                    Json(json!({
                        "id": "gpu-nha-1",
                        "ten": "Máy GPU phòng khách",
                        "kha_nang": ["chat", "nghe"],
                        "mo_hinh": ["qwen-7b"],
                        "gioi_han_dong_thoi": 2
                    })),
                )
            }),
        )
        .route(
            "/v1/models",
            get(|| async {
                (
                    StatusCode::OK,
                    Json(json!({
                        "data": [{ "id": "qwen-7b" }]
                    })),
                )
            }),
        );
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("local_addr");
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    format!("http://{addr}/v1")
}

#[tokio::test]
async fn xac_thuc_401_403_405_tren_toan_bo_27_tuyen() {
    let tm = ThuMucTam::tao("auth-matrix");
    let app = tao_app(tm.path(), &[("WEB2API_RL_LOI_XAC_THUC", "0")]);

    let bang: &[(&str, Method, Method, &str)] = &[
        ("/api/tinh-nang", Method::GET, Method::POST, "GET"),
        ("/api/modules", Method::GET, Method::POST, "GET"),
        ("/api/modules/catalog", Method::GET, Method::POST, "GET"),
        ("/api/modules/thong-bao", Method::GET, Method::POST, "GET"),
        (
            "/api/modules/do-thi-phu-thuoc",
            Method::GET,
            Method::POST,
            "GET",
        ),
        (
            "/api/modules/cai-theo-ke-hoach",
            Method::POST,
            Method::GET,
            "POST",
        ),
        ("/api/modules/nap-lai", Method::POST, Method::GET, "POST"),
        ("/api/modules/tu-xa", Method::POST, Method::GET, "POST"),
        (
            "/api/modules/tu-xa/preset",
            Method::GET,
            Method::POST,
            "GET",
        ),
        (
            "/api/modules/tu-xa/kiem-tra",
            Method::POST,
            Method::GET,
            "POST",
        ),
        (
            "/api/modules/do-nut-gpu",
            Method::POST,
            Method::GET,
            "POST",
        ),
        (
            "/api/modules/demo/ke-hoach-cai",
            Method::GET,
            Method::POST,
            "GET",
        ),
        (
            "/api/modules/demo/bat-tat",
            Method::POST,
            Method::GET,
            "POST",
        ),
        ("/api/modules/demo/cai", Method::POST, Method::GET, "POST"),
        (
            "/api/modules/demo/tin-chung-chi",
            Method::POST,
            Method::GET,
            "POST",
        ),
        ("/api/modules/demo", Method::DELETE, Method::GET, "DELETE"),
        (
            "/api/modules/demo/khoa",
            Method::DELETE,
            Method::POST,
            "DELETE",
        ),
        (
            "/api/modules/demo/suc-khoe",
            Method::GET,
            Method::POST,
            "GET",
        ),
        (
            "/api/modules/demo/jwt-trang-thai",
            Method::GET,
            Method::POST,
            "GET",
        ),
        (
            "/api/modules/demo/thu-chat",
            Method::POST,
            Method::GET,
            "POST",
        ),
        (
            "/api/modules/demo/cau-hinh",
            Method::GET,
            Method::POST,
            "GET",
        ),
        (
            "/api/modules/demo/model",
            Method::GET,
            Method::DELETE,
            "GET, PUT",
        ),
        (
            "/api/modules/demo/model",
            Method::PUT,
            Method::POST,
            "GET, PUT",
        ),
        (
            "/api/modules/demo/lam-moi-model",
            Method::POST,
            Method::GET,
            "POST",
        ),
        (
            "/api/modules/demo/model-so",
            Method::GET,
            Method::POST,
            "GET",
        ),
        (
            "/api/modules/demo/model-bo-sung",
            Method::GET,
            Method::DELETE,
            "GET, PUT",
        ),
        (
            "/api/modules/demo/model-bo-sung",
            Method::PUT,
            Method::POST,
            "GET, PUT",
        ),
    ];

    assert_eq!(bang.len(), 27_usize);

    for (uri, method_ok, method_sai, allow_expected) in bang {
        let (st_401, hdr_401, _) = doc_resp(
            app.clone()
                .oneshot(tao_req(method_ok.clone(), uri, None, None))
                .await
                .expect("resp 401"),
        )
        .await;
        assert_eq!(st_401, StatusCode::UNAUTHORIZED, "{method_ok} {uri}");
        assert_eq!(
            hdr_401
                .get(header::CACHE_CONTROL)
                .and_then(|v| v.to_str().ok()),
            Some("no-store"),
            "{method_ok} {uri}"
        );

        let (st_403, _, _) = doc_resp(
            app.clone()
                .oneshot(tao_req(method_ok.clone(), uri, Some(KHOA_KHACH), None))
                .await
                .expect("resp 403"),
        )
        .await;
        assert_eq!(st_403, StatusCode::FORBIDDEN, "{method_ok} {uri}");

        let (st_405, hdr_405, _) = doc_resp(
            app.clone()
                .oneshot(tao_req(method_sai.clone(), uri, Some(KHOA_QT), None))
                .await
                .expect("resp 405"),
        )
        .await;
        assert_eq!(st_405, StatusCode::METHOD_NOT_ALLOWED, "{method_sai} {uri}");
        assert_eq!(
            hdr_405.get(header::ALLOW).and_then(|v| v.to_str().ok()),
            Some(*allow_expected),
            "{method_sai} {uri}"
        );
    }
}

#[tokio::test]
async fn tinh_nang_khi_modules_rong_va_mcp_mui_gio() {
    let tm = ThuMucTam::tao("tinh-nang-rong");
    let app = tao_app(tm.path(), &[("WEB2API_MCP_BAT", "1"), ("TZ", "UTC")]);

    let (st, _, body) = doc_resp(
        app.clone()
            .oneshot(tao_req(Method::GET, "/api/tinh-nang", Some(KHOA_QT), None))
            .await
            .expect("resp"),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(body["kha_nang_da_cai"]["mcp"], json!(1_u64));
    assert_eq!(body["mui_gio"], json!("UTC"));
    assert_eq!(body["co_combo"], json!(false));
    assert!(body["modules"].is_array());
    assert_eq!(body["phien"]["tong"], json!(0_u64));

    let app_bad_tz = tao_app(tm.path(), &[("TZ", "../etc/passwd")]);
    let (st2, _, body2) = doc_resp(
        app_bad_tz
            .oneshot(tao_req(Method::GET, "/api/tinh-nang", Some(KHOA_QT), None))
            .await
            .expect("resp"),
    )
    .await;
    assert_eq!(st2, StatusCode::OK);
    assert_eq!(body2["mui_gio"], Value::Null);
}

#[tokio::test]
async fn vong_doi_tu_xa_kiem_tra_thu_chat_model_bo_sung_va_go() {
    let tm = ThuMucTam::tao("tu-xa-lifecycle");
    let api_key = "khoa-mau-tu-xa-000000";
    let base_url = khoi_dong_mock_openai(api_key).await;
    let base_khong_v1 = khoi_dong_mock_openai_khong_v1().await;
    let app = tao_app(tm.path(), &[]);

    // 1. Preset
    let (st_p, _, body_p) = doc_resp(
        app.clone()
            .oneshot(tao_req(
                Method::GET,
                "/api/modules/tu-xa/preset",
                Some(KHOA_QT),
                None,
            ))
            .await
            .expect("preset"),
    )
    .await;
    assert_eq!(st_p, StatusCode::OK);
    assert!(body_p["preset"].as_array().is_some_and(|a| !a.is_empty()));

    // 2. SSRF bị chặn
    let (st_ssrf, _, _) = doc_resp(
        app.clone()
            .oneshot(tao_req(
                Method::POST,
                "/api/modules/tu-xa/kiem-tra",
                Some(KHOA_QT),
                Some(json!({ "base_url": "http://169.254.169.254/latest/meta-data" })),
            ))
            .await
            .expect("ssrf"),
    )
    .await;
    assert_eq!(st_ssrf, StatusCode::BAD_REQUEST);

    // 3. Kiểm tra ok + mo_hinh + fallback /models không /v1 + sai khoa + han_muc
    let (st_k_ok, _, body_k_ok) = doc_resp(
        app.clone()
            .oneshot(tao_req(
                Method::POST,
                "/api/modules/tu-xa/kiem-tra",
                Some(KHOA_QT),
                Some(json!({ "base_url": base_url, "api_key": api_key, "model": "gpt-mini" })),
            ))
            .await
            .expect("kiem tra ok"),
    )
    .await;
    assert_eq!(st_k_ok, StatusCode::OK);
    assert_eq!(body_k_ok["ok"], json!(true));
    assert_eq!(body_k_ok["mo_hinh_co"], json!(true));
    assert_eq!(body_k_ok["so_model"], json!(2_u64));

    let (_, _, body_k_mh) = doc_resp(
        app.clone()
            .oneshot(tao_req(
                Method::POST,
                "/api/modules/tu-xa/kiem-tra",
                Some(KHOA_QT),
                Some(json!({ "base_url": base_url, "api_key": api_key, "model": "khong-co" })),
            ))
            .await
            .expect("kiem tra mo_hinh"),
    )
    .await;
    assert_eq!(body_k_mh["ok"], json!(false));
    assert_eq!(body_k_mh["loai"], json!("mo_hinh"));

    let (_, _, body_k_401) = doc_resp(
        app.clone()
            .oneshot(tao_req(
                Method::POST,
                "/api/modules/tu-xa/kiem-tra",
                Some(KHOA_QT),
                Some(json!({ "base_url": base_url, "api_key": "sai-khoa" })),
            ))
            .await
            .expect("kiem tra 401"),
    )
    .await;
    assert_eq!(body_k_401["loai"], json!("khoa"));

    let (_, _, body_k_429) = doc_resp(
        app.clone()
            .oneshot(tao_req(
                Method::POST,
                "/api/modules/tu-xa/kiem-tra",
                Some(KHOA_QT),
                Some(json!({ "base_url": base_url, "api_key": "khoa-het-han-muc" })),
            ))
            .await
            .expect("kiem tra 429"),
    )
    .await;
    assert_eq!(body_k_429["loai"], json!("han_muc"));

    let (_, _, body_k_fb) = doc_resp(
        app.clone()
            .oneshot(tao_req(
                Method::POST,
                "/api/modules/tu-xa/kiem-tra",
                Some(KHOA_QT),
                Some(json!({ "base_url": base_khong_v1 })),
            ))
            .await
            .expect("kiem tra fallback"),
    )
    .await;
    assert_eq!(body_k_fb["ok"], json!(true));
    assert_eq!(body_k_fb["so_model"], json!(1_u64));

    // 4. Đăng ký từ xa + trùng id/tiền tố -> 409
    let (st_add, _, body_add) = doc_resp(
        app.clone()
            .oneshot(tao_req(
                Method::POST,
                "/api/modules/tu-xa",
                Some(KHOA_QT),
                Some(json!({
                    "id": "tx-demo",
                    "ten": "Remote Demo",
                    "tien_to": "tx",
                    "base_url": base_url,
                    "api_key": api_key
                })),
            ))
            .await
            .expect("them tu xa"),
    )
    .await;
    assert_eq!(st_add, StatusCode::OK);
    assert_eq!(body_add["ok"], json!(true));
    assert_eq!(body_add["suc_khoe"]["ok"], json!(true));
    let body_add_str = body_add.to_string();
    assert!(!body_add_str.contains(api_key), "không được lộ api_key");

    let (st_dup, _, _) = doc_resp(
        app.clone()
            .oneshot(tao_req(
                Method::POST,
                "/api/modules/tu-xa",
                Some(KHOA_QT),
                Some(json!({
                    "id": "tx-demo",
                    "ten": "Dup",
                    "tien_to": "tx2",
                    "base_url": base_url
                })),
            ))
            .await
            .expect("dup id"),
    )
    .await;
    assert_eq!(st_dup, StatusCode::CONFLICT);

    let (st_dup_tt, _, _) = doc_resp(
        app.clone()
            .oneshot(tao_req(
                Method::POST,
                "/api/modules/tu-xa",
                Some(KHOA_QT),
                Some(json!({
                    "id": "tx-demo-2",
                    "ten": "Dup tt",
                    "tien_to": "tx",
                    "base_url": base_url
                })),
            ))
            .await
            .expect("dup prefix"),
    )
    .await;
    assert_eq!(st_dup_tt, StatusCode::CONFLICT);

    // 5. Bật/tắt
    let (st_bt_400, _, _) = doc_resp(
        app.clone()
            .oneshot(tao_req(
                Method::POST,
                "/api/modules/tx-demo/bat-tat",
                Some(KHOA_QT),
                Some(json!({})),
            ))
            .await
            .expect("bat tat 400"),
    )
    .await;
    assert_eq!(st_bt_400, StatusCode::BAD_REQUEST);

    let (st_bt, _, body_bt) = doc_resp(
        app.clone()
            .oneshot(tao_req(
                Method::POST,
                "/api/modules/tx-demo/bat-tat",
                Some(KHOA_QT),
                Some(json!({ "bat": false })),
            ))
            .await
            .expect("bat tat false"),
    )
    .await;
    assert_eq!(st_bt, StatusCode::OK);
    assert_eq!(body_bt["bat"], json!(false));

    let _ = app
        .clone()
        .oneshot(tao_req(
            Method::POST,
            "/api/modules/tx-demo/bat-tat",
            Some(KHOA_QT),
            Some(json!({ "bat": true })),
        ))
        .await
        .expect("bat tat true");

    // 6. Thử chat + model sai tiền tố + cooldown 429
    let (st_tc_400, _, body_tc_400) = doc_resp(
        app.clone()
            .oneshot(tao_req(
                Method::POST,
                "/api/modules/tx-demo/thu-chat",
                Some(KHOA_QT),
                Some(json!({ "model": "khac/gpt-mini" })),
            ))
            .await
            .expect("thu chat 400"),
    )
    .await;
    assert_eq!(st_tc_400, StatusCode::BAD_REQUEST);
    assert_eq!(
        body_tc_400["error"]["code"],
        json!("model_khong_thuoc_module")
    );

    let (st_tc, _, body_tc) = doc_resp(
        app.clone()
            .oneshot(tao_req(
                Method::POST,
                "/api/modules/tx-demo/thu-chat",
                Some(KHOA_QT),
                Some(json!({ "model": "tx/gpt-mini" })),
            ))
            .await
            .expect("thu chat ok"),
    )
    .await;
    assert_eq!(st_tc, StatusCode::OK);
    assert_eq!(body_tc["ok"], json!(true));
    assert_eq!(body_tc["tra_loi_ngan"], json!("OK"));

    let (st_tc_429, _, body_tc_429) = doc_resp(
        app.clone()
            .oneshot(tao_req(
                Method::POST,
                "/api/modules/tx-demo/thu-chat",
                Some(KHOA_QT),
                Some(json!({ "model": "tx/gpt-mini" })),
            ))
            .await
            .expect("thu chat 429"),
    )
    .await;
    assert_eq!(st_tc_429, StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(body_tc_429["error"]["code"], json!("thu_chat_qua_nhanh"));

    // 7. Làm mới model & model-so
    let (st_lm, _, body_lm) = doc_resp(
        app.clone()
            .oneshot(tao_req(
                Method::POST,
                "/api/modules/tx-demo/lam-moi-model",
                Some(KHOA_QT),
                None,
            ))
            .await
            .expect("lam moi"),
    )
    .await;
    assert_eq!(st_lm, StatusCode::OK);
    assert_eq!(body_lm["ho_tro"], json!(true));
    assert_eq!(body_lm["ket_qua"], json!("ok"));

    let (st_ms, _, body_ms) = doc_resp(
        app.clone()
            .oneshot(tao_req(
                Method::GET,
                "/api/modules/tx-demo/model-so",
                Some(KHOA_QT),
                None,
            ))
            .await
            .expect("model so"),
    )
    .await;
    assert_eq!(st_ms, StatusCode::OK);
    assert_eq!(body_ms["models"].as_array().map(Vec::len), Some(2_usize));

    // 8. Model GET/PUT + bo_qua + model_disabled + tran mac_dinh
    let (st_m_put, _, body_m_put) = doc_resp(
        app.clone()
            .oneshot(tao_req(
                Method::PUT,
                "/api/modules/tx-demo/model",
                Some(KHOA_QT),
                Some(json!({
                    "tat": ["tx/gpt-pro", "tx/khong-co"],
                    "mac_dinh": { "chat": "tx/gpt-mini" }
                })),
            ))
            .await
            .expect("put model"),
    )
    .await;
    assert_eq!(st_m_put, StatusCode::OK);
    assert_eq!(body_m_put["bo_qua"], json!(["tx/khong-co"]));
    assert_eq!(body_m_put["dang_bat"], json!(1_u64));

    let (st_m_dis, _, body_m_dis) = doc_resp(
        app.clone()
            .oneshot(tao_req(
                Method::PUT,
                "/api/modules/tx-demo/model",
                Some(KHOA_QT),
                Some(json!({
                    "tat": ["tx/gpt-pro"],
                    "mac_dinh": { "chat": "tx/gpt-pro" }
                })),
            ))
            .await
            .expect("model disabled"),
    )
    .await;
    assert_eq!(st_m_dis, StatusCode::BAD_REQUEST);
    assert_eq!(body_m_dis["error"]["code"], json!("model_disabled"));

    // 9. Model bổ sung GET/PUT + 413 > 64 KiB
    let (st_bs_put, _, body_bs_put) = doc_resp(
        app.clone()
            .oneshot(tao_req(
                Method::PUT,
                "/api/modules/tx-demo/model-bo-sung",
                Some(KHOA_QT),
                Some(json!({ "models": [{ "id": "custom-1", "nhan": "Custom 1" }] })),
            ))
            .await
            .expect("put bo sung"),
    )
    .await;
    assert_eq!(st_bs_put, StatusCode::OK);
    assert_eq!(body_bs_put["models"].as_array().map(Vec::len), Some(1_usize));

    let qua_lon = "x".repeat(70 * 1024);
    let (st_bs_413, _, _) = doc_resp(
        app.clone()
            .oneshot(
                Request::builder()
                    .method(Method::PUT)
                    .uri("/api/modules/tx-demo/model-bo-sung")
                    .header(header::AUTHORIZATION, format!("Bearer {KHOA_QT}"))
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(qua_lon))
                    .expect("req 413"),
            )
            .await
            .expect("413"),
    )
    .await;
    assert_eq!(st_bs_413, StatusCode::PAYLOAD_TOO_LARGE);

    // 10. Xoá khoá module từ xa -> 400 module_tu_xa
    let (st_xk, _, body_xk) = doc_resp(
        app.clone()
            .oneshot(tao_req(
                Method::DELETE,
                "/api/modules/tx-demo/khoa",
                Some(KHOA_QT),
                None,
            ))
            .await
            .expect("xoa khoa tu xa"),
    )
    .await;
    assert_eq!(st_xk, StatusCode::BAD_REQUEST);
    assert_eq!(body_xk["ma"], json!("module_tu_xa"));

    // 11. Gỡ module từ xa
    let (st_del, _, body_del) = doc_resp(
        app.clone()
            .oneshot(tao_req(
                Method::DELETE,
                "/api/modules/tx-demo",
                Some(KHOA_QT),
                None,
            ))
            .await
            .expect("del tu xa"),
    )
    .await;
    assert_eq!(st_del, StatusCode::OK);
    assert_eq!(body_del["loai"], json!("tu_xa"));
}

#[tokio::test]
async fn do_nut_gpu_va_ssrf() {
    let tm = ThuMucTam::tao("gpu-node");
    let url = khoi_dong_mock_gpu_node().await;
    let app = tao_app(tm.path(), &[]);

    let (st, _, body) = doc_resp(
        app.clone()
            .oneshot(tao_req(
                Method::POST,
                "/api/modules/do-nut-gpu",
                Some(KHOA_QT),
                Some(json!({ "base_url": url })),
            ))
            .await
            .expect("do gpu"),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(body["ok"], json!(true));
    assert_eq!(body["co_w2a"], json!(true));
    assert_eq!(body["id"], json!("gpu-nha-1"));
    assert_eq!(body["gpu"][0]["ten"], json!("RTX 4090"));

    let (st_ssrf, _, _) = doc_resp(
        app.clone()
            .oneshot(tao_req(
                Method::POST,
                "/api/modules/do-nut-gpu",
                Some(KHOA_QT),
                Some(json!({ "base_url": "http://169.254.169.254/v1" })),
            ))
            .await
            .expect("ssrf gpu"),
    )
    .await;
    assert_eq!(st_ssrf, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn module_python_501_phu_thuoc_409_va_path_traversal() {
    let tm = ThuMucTam::tao("python-501");
    tao_module_python(tm.path(), "mod-cha", "mc", &[], true);
    tao_module_python(tm.path(), "mod-con", "mn", &["mod-cha"], false);
    let app = tao_app(tm.path(), &[]);

    // nap-lai phát hiện thêm 2 module
    let (st_nl, _, body_nl) = doc_resp(
        app.clone()
            .oneshot(tao_req(
                Method::POST,
                "/api/modules/nap-lai",
                Some(KHOA_QT),
                None,
            ))
            .await
            .expect("nap lai"),
    )
    .await;
    assert_eq!(st_nl, StatusCode::OK);
    assert_eq!(body_nl["them"].as_array().map(Vec::len), Some(2_usize));

    // Các đường không chạy Python trả 501 module_chua_co_ban_rust
    let (st_cai, _, body_cai) = doc_resp(
        app.clone()
            .oneshot(tao_req(
                Method::POST,
                "/api/modules/mod-cha/cai",
                Some(KHOA_QT),
                Some(json!({ "cau_hinh": { "api_key": "abc" } })),
            ))
            .await
            .expect("cai 501"),
    )
    .await;
    assert_eq!(st_cai, StatusCode::NOT_IMPLEMENTED);
    assert_eq!(body_cai["error"]["code"], json!("module_chua_co_ban_rust"));

    let (st_tcc, _, body_tcc) = doc_resp(
        app.clone()
            .oneshot(tao_req(
                Method::POST,
                "/api/modules/mod-cha/tin-chung-chi",
                Some(KHOA_QT),
                Some(json!({ "cau_hinh": {}, "ve": "v1", "ma_hien_thi": "aa..bb" })),
            ))
            .await
            .expect("tcc 501"),
    )
    .await;
    assert_eq!(st_tcc, StatusCode::NOT_IMPLEMENTED);
    assert_eq!(body_tcc["error"]["code"], json!("module_chua_co_ban_rust"));

    // Khớp hợp đồng Python app/tuyen.py:1395-1398: module chỉ có trong catalog, chưa cấu hình
    // trong modules.json trả 404 not_found; trường hợp đã có trong modules.json (501 not_yet_ported)
    // và module từ xa (200 với khoa[]) được kiểm ở tests/quan_tri_co_ban.rs::suc_khoe_module_404_501_va_tu_xa_200.
    let (st_sk, _, body_sk) = doc_resp(
        app.clone()
            .oneshot(tao_req(
                Method::GET,
                "/api/modules/mod-cha/suc-khoe",
                Some(KHOA_QT),
                None,
            ))
            .await
            .expect("sk 404"),
    )
    .await;
    assert_eq!(st_sk, StatusCode::NOT_FOUND);
    assert_eq!(body_sk["error"]["code"], json!("not_found"));

    let (st_jwt, _, body_jwt) = doc_resp(
        app.clone()
            .oneshot(tao_req(
                Method::GET,
                "/api/modules/mod-cha/jwt-trang-thai",
                Some(KHOA_QT),
                None,
            ))
            .await
            .expect("jwt 501"),
    )
    .await;
    assert_eq!(st_jwt, StatusCode::NOT_IMPLEMENTED);
    assert_eq!(body_jwt["error"]["code"], json!("module_chua_co_ban_rust"));

    let (st_jwt_404, _, _) = doc_resp(
        app.clone()
            .oneshot(tao_req(
                Method::GET,
                "/api/modules/mod-con/jwt-trang-thai",
                Some(KHOA_QT),
                None,
            ))
            .await
            .expect("jwt 404"),
    )
    .await;
    assert_eq!(st_jwt_404, StatusCode::NOT_FOUND);

    let (st_tc, _, body_tc) = doc_resp(
        app.clone()
            .oneshot(tao_req(
                Method::POST,
                "/api/modules/mod-cha/thu-chat",
                Some(KHOA_QT),
                Some(json!({})),
            ))
            .await
            .expect("tc 501"),
    )
    .await;
    assert_eq!(st_tc, StatusCode::NOT_IMPLEMENTED);
    assert_eq!(body_tc["error"]["code"], json!("module_chua_co_ban_rust"));

    let (st_lm, _, body_lm) = doc_resp(
        app.clone()
            .oneshot(tao_req(
                Method::POST,
                "/api/modules/mod-cha/lam-moi-model",
                Some(KHOA_QT),
                None,
            ))
            .await
            .expect("lm 501"),
    )
    .await;
    assert_eq!(st_lm, StatusCode::NOT_IMPLEMENTED);
    assert_eq!(body_lm["error"]["code"], json!("module_chua_co_ban_rust"));

    // Path traversal -> 400
    let (st_trav, _, _) = doc_resp(
        app.clone()
            .oneshot(tao_req(
                Method::GET,
                "/api/modules/..%2Fbi_mat/suc-khoe",
                Some(KHOA_QT),
                None,
            ))
            .await
            .expect("traversal"),
    )
    .await;
    assert_eq!(st_trav, StatusCode::BAD_REQUEST);

    // cau-hinh -> 200
    let (st_ch, _, body_ch) = doc_resp(
        app.clone()
            .oneshot(tao_req(
                Method::GET,
                "/api/modules/mod-cha/cau-hinh",
                Some(KHOA_QT),
                None,
            ))
            .await
            .expect("cau hinh"),
    )
    .await;
    assert_eq!(st_ch, StatusCode::OK);
    assert_eq!(body_ch["id"], json!("mod-cha"));

    // cai-theo-ke-hoach sai kế hoạch -> 409 ke_hoach_cu
    let (st_kh, _, body_kh) = doc_resp(
        app.clone()
            .oneshot(tao_req(
                Method::POST,
                "/api/modules/cai-theo-ke-hoach",
                Some(KHOA_QT),
                Some(json!({ "id_": "mod-con", "ke_hoach": ["mod-khac"] })),
            ))
            .await
            .expect("ke hoach cu"),
    )
    .await;
    assert_eq!(st_kh, StatusCode::CONFLICT);
    assert_eq!(body_kh["ma"], json!("ke_hoach_cu"));

    // Xoá mod-cha đang được mod-con cần -> 409 module_dang_duoc_can
    let (st_dep, _, body_dep) = doc_resp(
        app.clone()
            .oneshot(tao_req(
                Method::DELETE,
                "/api/modules/mod-cha",
                Some(KHOA_QT),
                None,
            ))
            .await
            .expect("del dep"),
    )
    .await;
    assert_eq!(st_dep, StatusCode::CONFLICT);
    assert_eq!(body_dep["ma"], json!("module_dang_duoc_can"));
    assert_eq!(body_dep["dang_duoc_can_boi"], json!(["mod-con"]));

    // Xoá khoá mod-con -> 200
    let (st_xk, _, body_xk) = doc_resp(
        app.clone()
            .oneshot(tao_req(
                Method::DELETE,
                "/api/modules/mod-con/khoa",
                Some(KHOA_QT),
                None,
            ))
            .await
            .expect("xoa khoa"),
    )
    .await;
    assert_eq!(st_xk, StatusCode::OK);
    assert_eq!(body_xk["ok"], json!(true));

    // Gỡ mod-con -> hoi_giu_phu_thuoc chứa mod-cha
    let (st_go_con, _, body_go_con) = doc_resp(
        app.clone()
            .oneshot(tao_req(
                Method::DELETE,
                "/api/modules/mod-con",
                Some(KHOA_QT),
                None,
            ))
            .await
            .expect("go con"),
    )
    .await;
    assert_eq!(st_go_con, StatusCode::OK);
    assert_eq!(body_go_con["hoi_giu_phu_thuoc"], json!(["mod-cha"]));
}

/// Máy OpenAI giả ghi lại thân `chat/completions` cuối cùng nó nhận.
async fn khoi_dong_mock_ghi_than() -> (String, std::sync::Arc<std::sync::Mutex<Option<Value>>>) {
    let ghi: std::sync::Arc<std::sync::Mutex<Option<Value>>> = std::sync::Arc::default();
    let g = ghi.clone();
    let app = Router::new()
        .route("/v1/models", get(|| async { Json(json!({"object": "list", "data": [{"id": "mo-hinh-nha"}]})) }))
        .route(
            "/v1/chat/completions",
            post(move |Json(than): Json<Value>| {
                let g = g.clone();
                async move {
                    *g.lock().expect("khoá") = Some(than);
                    Json(json!({"id": "c", "object": "chat.completion", "choices": [
                        {"index": 0_u64, "message": {"role": "assistant", "content": "{\"co_nguoi\":true}"}, "finish_reason": "stop"}
                    ]}))
                }
            }),
        );
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("local_addr");
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    (format!("http://{addr}/v1"), ghi)
}

#[tokio::test]
async fn nut_ai_tai_nha_nhan_loi_dan_truoc_anh_va_model_hien_ngay_khi_dang_ky() {
    let tm = ThuMucTam::tao("noi-ai-local");
    let app = tao_app(tm.path(), &[]);
    let anh = json!({"type": "image_url", "image_url": {"url": "data:image/jpeg;base64,AAAA"}});
    let dan = json!({"type": "text", "text": "Có người không? Chỉ trả JSON."});
    for (id, tien_to, nut_gpu) in [("ai-nha", "nha", true), ("ai-xa", "xa", false)] {
        let (url, ghi) = khoi_dong_mock_ghi_than().await;
        let (st, _, body) = doc_resp(
            app.clone()
                .oneshot(tao_req(
                    Method::POST,
                    "/api/modules/tu-xa",
                    Some(KHOA_QT),
                    Some(json!({"id": id, "ten": id, "tien_to": tien_to, "base_url": url, "la_nut_gpu": nut_gpu})),
                ))
                .await
                .expect("đăng ký"),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "{body}");

        // Model hiện ngay ở /v1/models, không cần gọi «làm mới model».
        let (st_m, _, models) =
            doc_resp(app.clone().oneshot(tao_req(Method::GET, "/v1/models", Some(KHOA_QT), None)).await.expect("models")).await;
        assert_eq!(st_m, StatusCode::OK);
        let can = format!("{tien_to}/mo-hinh-nha");
        assert!(models["data"].as_array().expect("data").iter().any(|m| m["id"] == json!(can)), "{models}");

        // Gửi đúng hình dạng HA: ảnh trước, lời dặn sau.
        let (st_c, _, tl) = doc_resp(
            app.clone()
                .oneshot(tao_req(
                    Method::POST,
                    "/v1/chat/completions",
                    Some(KHOA_QT),
                    Some(json!({"model": can, "messages": [
                        {"role": "system", "content": "hệ thống"},
                        {"role": "user", "content": [anh.clone(), dan.clone()]},
                    ]})),
                ))
                .await
                .expect("chat"),
        )
        .await;
        assert_eq!(st_c, StatusCode::OK, "{tl}");
        let nhan = ghi.lock().expect("khoá").clone().expect("máy giả phải nhận thân");
        let mong = if nut_gpu { json!([dan.clone(), anh.clone()]) } else { json!([anh.clone(), dan.clone()]) };
        assert_eq!(nhan["messages"][1]["content"], mong, "{id}");
        assert_eq!(nhan["messages"][0]["content"], json!("hệ thống"));

        // Đường combo cũng phải qua cùng lớp nối.
        let ten_combo = format!("cb-{tien_to}");
        let (st_cb, _, cb) = doc_resp(
            app.clone()
                .oneshot(tao_req(
                    Method::PUT,
                    &format!("/api/combo/{ten_combo}"),
                    Some(KHOA_QT),
                    Some(json!({"buoc": [{"model": can}]})),
                ))
                .await
                .expect("combo"),
        )
        .await;
        assert_eq!(st_cb, StatusCode::OK, "{cb}");
        *ghi.lock().expect("khoá") = None;
        let (st_c2, _, tl2) = doc_resp(
            app.clone()
                .oneshot(tao_req(
                    Method::POST,
                    "/v1/chat/completions",
                    Some(KHOA_QT),
                    Some(json!({"model": format!("combo/{ten_combo}"), "messages": [{"role": "user", "content": [anh.clone(), dan.clone()]}]})),
                ))
                .await
                .expect("chat combo"),
        )
        .await;
        assert_eq!(st_c2, StatusCode::OK, "{tl2}");
        let nhan2 = ghi.lock().expect("khoá").clone().expect("máy giả phải nhận thân qua combo");
        assert_eq!(nhan2["messages"][0]["content"], mong, "combo {id}");
    }
}

#[tokio::test]
async fn put_model_id_cu_kho_khong_dau_lan_nang_cap_dau() {
    use std::sync::{Arc, Mutex};

    // Kho thật sự của bản cũ: không có phien_ban_id, ID đã lưu là bí
    // danh thu/nho của model gốc thu/nho. PUT đầu tiên sau nâng cấp
    // gửi lại đúng bí danh đó phải được chuẩn hóa, không bị từ chối.
    let tm = ThuMucTam::tao("model-id-cu-kho-khong-dau");
    let app = tao_app(tm.path(), &[]);
    let ds = Arc::new(Mutex::new(json!([{"id": "thu/nho"}, {"id": "lon"}])));
    nguon_model_thu(&app, ds.clone()).await;
    fs::write(
        tm.path().join("model.json"),
        serde_json::to_vec(&json!({
            "nguon-thu": {"tat": ["thu/nho"], "mac_dinh": {"chat": "thu/lon"}}
        })).unwrap(),
    ).unwrap();
    let (st, body) = goi_model_thu(&app, Some(json!({
        "tat": ["thu/nho"],
        "mac_dinh": {"chat": "thu/lon"}
    }))).await;
    assert_eq!(st, StatusCode::OK, "{body}");
    assert_eq!(body["tat"], json!(["thu/thu/nho"]));
    assert_eq!(body["mac_dinh"]["chat"], "thu/lon");
}

#[tokio::test]
async fn put_kho_chua_dong_dau_giu_nguyen_id_tat_cu_tren_dia() {
    use std::sync::{Arc, Mutex};

    let tm = ThuMucTam::tao("model-giu-id-cu-tren-dia");
    let app = tao_app(tm.path(), &[]);
    let ds = Arc::new(Mutex::new(json!([{"id": "thu/nho"}, {"id": "lon"}])));
    nguon_model_thu(&app, ds.clone()).await;
    let tep = tm.path().join("model.json");
    fs::write(
        &tep,
        serde_json::to_vec(&json!({
            "nguon-thu": {"tat": ["thu/nho", "thu/vang"], "mac_dinh": {}}
        })).unwrap(),
    ).unwrap();

    let (st, body) = goi_model_thu(&app, Some(json!({
        "mac_dinh": {"chat": "thu/lon"}
    }))).await;
    assert_eq!(st, StatusCode::OK, "{body}");
    assert_eq!(body["tat"], json!(["thu/thu/nho"]));
    assert_eq!(body["mac_dinh"]["chat"], "thu/lon");

    let kho: Value = serde_json::from_slice(&fs::read(&tep).unwrap()).unwrap();
    let muc = &kho["nguon-thu"];
    assert!(muc.get("phien_ban_id").is_some(), "{muc}");
    assert_eq!(muc["tat"], json!(["thu/thu/nho", "thu/vang"]));
    assert_eq!(muc["mac_dinh"]["chat"], "thu/lon");

    // Sau khi đóng dấu, cả hai ID đều không được đổi sang model khác.
    *ds.lock().unwrap() = json!([
        {"id": "thu/thu/nho"}, {"id": "thu/vang"}, {"id": "lon"}
    ]);
    let (st, body) = goi_model_thu(&app, None).await;
    assert_eq!(st, StatusCode::OK, "{body}");
    assert_eq!(body["tat"], json!([]));
    assert_eq!(body["mac_dinh"]["chat"], "thu/lon");

    *ds.lock().unwrap() = json!([{"id": "vang"}, {"id": "lon"}]);
    let (st, body) = goi_model_thu(&app, None).await;
    assert_eq!(st, StatusCode::OK, "{body}");
    assert_eq!(body["tat"], json!(["thu/vang"]));
}

#[tokio::test]
async fn put_model_giu_khoa_khac_trong_muc_module() {
    use std::sync::{Arc, Mutex};

    let tm = ThuMucTam::tao("model-giu-khoa-khac");
    let app = tao_app(tm.path(), &[]);
    nguon_model_thu(&app, Arc::new(Mutex::new(json!([
        {"id": "nho"}, {"id": "lon"}
    ])))).await;
    let tep = tm.path().join("model.json");
    fs::write(
        &tep,
        serde_json::to_vec(&json!({
            "nguon-thu": {"muc_thu": {"m": "medium"}, "tat": [], "mac_dinh": {}}
        })).unwrap(),
    ).unwrap();

    let (st, body) = goi_model_thu(&app, Some(json!({
        "tat": ["thu/nho"],
        "mac_dinh": {"chat": "thu/lon"}
    }))).await;
    assert_eq!(st, StatusCode::OK, "{body}");
    let kho: Value = serde_json::from_slice(&fs::read(&tep).unwrap()).unwrap();
    let muc = &kho["nguon-thu"];
    assert_eq!(muc["muc_thu"], json!({"m": "medium"}));
    assert_eq!(muc["tat"], json!(["thu/nho"]));
    assert_eq!(muc["mac_dinh"], json!({"chat": "thu/lon"}));
    assert!(muc.get("phien_ban_id").is_some());
}

#[tokio::test]
async fn tat_muc_high_thi_gom_chon_muc_chua_tat() {
    use std::sync::{Arc, Mutex};

    // Tắt `m-high`, chưa lưu `muc`: `gom` phải ghi mức chưa tắt cao
    // nhất như đường gọi, không ghi `high` đã tắt.
    let tm = ThuMucTam::tao("tat-muc-high-gom");
    let app = tao_app(tm.path(), &[]);
    nguon_model_thu(
        &app,
        Arc::new(Mutex::new(json!([
            {"id": "m-low", "nhan": "M (low)"},
            {"id": "m-medium", "nhan": "M (medium)"},
            {"id": "m-high", "nhan": "M (high)"},
            {"id": "m-xhigh", "nhan": "M (xhigh)"}
        ]))),
    )
    .await;
    let (st, body) = goi_model_thu(&app, Some(json!({"tat": ["thu/m-high"]}))).await;
    assert_eq!(st, StatusCode::OK, "{body}");
    let muc = body["gom"]
        .as_array()
        .expect("gom")
        .iter()
        .find(|m| m["id"] == json!("thu/m"))
        .expect("mục thu/m");
    assert_eq!(muc["muc"], json!("xhigh"), "{body}");
}

#[tokio::test]
async fn put_muc_mot_nhom_khong_xoa_lua_chon_nhom_khac() {
    use std::sync::{Arc, Mutex};

    let tm = ThuMucTam::tao("put-muc-hai-nhom");
    let app = tao_app(tm.path(), &[]);
    nguon_model_thu(
        &app,
        Arc::new(Mutex::new(json!([
            {"id": "m-low", "nhan": "M (low)"},
            {"id": "m-high", "nhan": "M (high)"},
            {"id": "n-low", "nhan": "N (low)"},
            {"id": "n-high", "nhan": "N (high)"}
        ]))),
    )
    .await;
    let (st, body) =
        goi_model_thu(&app, Some(json!({"muc": {"thu/m": "low"}}))).await;
    assert_eq!(st, StatusCode::OK, "{body}");
    let (st, body) =
        goi_model_thu(&app, Some(json!({"muc": {"thu/n": "high"}}))).await;
    assert_eq!(st, StatusCode::OK, "{body}");
    let gom = body["gom"].as_array().expect("gom");
    let muc_cua = |id: &str| {
        gom.iter()
            .find(|m| m["id"] == json!(id))
            .expect("mục gom")["muc"]
            .clone()
    };
    assert_eq!(muc_cua("thu/m"), json!("low"), "{body}");
    assert_eq!(muc_cua("thu/n"), json!("high"), "{body}");
}

#[tokio::test]
async fn nhom_muc_khong_co_high_van_gom_va_luu_muc() {
    use std::sync::{Arc, Mutex};

    // Nguồn chỉ có low/medium: không được thử nhận nhóm từ «m-high».
    let tm = ThuMucTam::tao("nhom-muc-khong-high");
    let app = tao_app(tm.path(), &[]);
    nguon_model_thu(&app, Arc::new(Mutex::new(json!([
        {"id": "m-low", "nhan": "M (low)"},
        {"id": "m-medium", "nhan": "M (medium)"}
    ])))).await;
    let (st, body) = goi_model_thu(&app, Some(json!({
        "muc": {"thu/m": "medium"}
    }))).await;
    assert_eq!(st, StatusCode::OK, "{body}");
    let gom = body["gom"].as_array().expect("gom");
    assert_eq!(gom.len(), 1, "{body}");
    assert_eq!(gom[0]["id"], json!("thu/m"));
    assert_eq!(gom[0]["muc"], json!("medium"));
    let (st, _, models) = doc_resp(
        app.clone()
            .oneshot(tao_req(Method::GET, "/v1/models", Some(KHOA_QT), None))
            .await
            .expect("models"),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert!(
        models["data"].as_array().expect("data").iter().any(|m| m["id"] == json!("thu/m")),
        "{models}"
    );
}

#[tokio::test]
async fn ma_nguon_tu_mang_tien_to_van_gom_mot_dong() {
    use std::sync::{Arc, Mutex};

    let tm = ThuMucTam::tao("ma-nguon-tu-mang-tien-to");
    let app = tao_app(tm.path(), &[]);
    nguon_model_thu(&app, Arc::new(Mutex::new(json!([
        {"id": "thu/m-low", "nhan": "M (low)"},
        {"id": "thu/m-high", "nhan": "M (high)"}
    ])))).await;
    let (st, _, models) = doc_resp(
        app.clone()
            .oneshot(tao_req(Method::GET, "/v1/models", Some(KHOA_QT), None))
            .await
            .expect("models"),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let ids: Vec<&str> = models["data"]
        .as_array()
        .expect("data")
        .iter()
        .filter_map(|m| m["id"].as_str())
        .collect();
    assert_eq!(ids, vec!["thu/m"], "{models}");
}

#[tokio::test]
async fn tat_ma_goc_truong_cu_bao_tat_het() {
    use std::sync::{Arc, Mutex};

    let tm = ThuMucTam::tao("tat-ma-goc-truong-cu");
    let app = tao_app(tm.path(), &[]);
    nguon_model_thu(&app, Arc::new(Mutex::new(json!([
        {"id": "m-low", "nhan": "M (low)"},
        {"id": "m-high", "nhan": "M (high)"}
    ])))).await;
    let (st, body) = goi_model_thu(&app, Some(json!({"tat": ["thu/m"]}))).await;
    assert_eq!(st, StatusCode::OK, "{body}");
    assert_eq!(body["dang_bat"], json!(0), "{body}");
    assert_eq!(body["tat"], json!(["thu/m"]), "{body}");
    assert!(
        body["models"].as_array().expect("models").iter().all(|m| m["bat"] == json!(false)),
        "{body}"
    );
    assert_eq!(body["gom"][0]["bat"], json!(false), "{body}");
}

#[tokio::test]
async fn put_muc_cung_mac_dinh_da_tat_400_khong_doi_dia() {
    use std::sync::{Arc, Mutex};

    let tm = ThuMucTam::tao("put-muc-mac-dinh-da-tat");
    let app = tao_app(tm.path(), &[]);
    nguon_model_thu(&app, Arc::new(Mutex::new(json!([
        {"id": "m-low", "nhan": "M (low)"},
        {"id": "m-medium", "nhan": "M (medium)"},
        {"id": "m-high", "nhan": "M (high)"}
    ])))).await;
    let tep = tm.path().join("model.json");
    fs::write(
        &tep,
        serde_json::to_vec(&json!({
            "nguon-thu": {"tat": [], "mac_dinh": {}, "muc": {"thu/m": "low"}}
        })).unwrap(),
    ).unwrap();
    let truoc = fs::read(&tep).unwrap();
    let (st, body) = goi_model_thu(&app, Some(json!({
        "muc": {"thu/m": "medium"},
        "tat": ["thu/m"],
        "mac_dinh": {"chat": "thu/m"}
    }))).await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{body}");
    assert_eq!(fs::read(&tep).unwrap(), truoc, "400 thì model.json không đổi");
}

#[tokio::test]
async fn put_chi_tat_khong_mat_muc() {
    use std::sync::{Arc, Mutex};

    let tm = ThuMucTam::tao("put-chi-tat-khong-mat-muc");
    let app = tao_app(tm.path(), &[]);
    nguon_model_thu(&app, Arc::new(Mutex::new(json!([
        {"id": "m-low", "nhan": "M (low)"},
        {"id": "m-high", "nhan": "M (high)"},
        {"id": "thuong", "nhan": "Thường"}
    ])))).await;

    let (st, body) = goi_model_thu(&app, Some(json!({
        "muc": {"thu/m": "low"}
    }))).await;
    assert_eq!(st, StatusCode::OK, "{body}");

    // PUT chỉ gửi tat, không gửi muc: mức đã lưu phải còn nguyên.
    let (st, body) = goi_model_thu(&app, Some(json!({
        "tat": ["thu/thuong"]
    }))).await;
    assert_eq!(st, StatusCode::OK, "{body}");

    let (st, body) = goi_model_thu(&app, None).await;
    assert_eq!(st, StatusCode::OK, "{body}");
    let muc_m = body["gom"]
        .as_array()
        .expect("gom")
        .iter()
        .find(|m| m["id"] == json!("thu/m"))
        .expect("gom phải có thu/m");
    assert_eq!(muc_m["muc"], json!("low"), "{body}");

    let kho: Value = serde_json::from_slice(
        &fs::read(tm.path().join("model.json")).expect("đọc model.json"),
    )
    .expect("model.json là JSON");
    assert_eq!(kho["nguon-thu"]["muc"], json!({"thu/m": "low"}), "{kho}");
    assert_eq!(kho["nguon-thu"]["tat"], json!(["thu/thuong"]), "{kho}");
}

#[tokio::test]
async fn combo_buoc_m_high_ra_dung_kha_nang() {
    use std::sync::{Arc, Mutex};

    let tm = ThuMucTam::tao("combo-buoc-m-high");
    let app = tao_app(tm.path(), &[]);
    nguon_model_thu(&app, Arc::new(Mutex::new(json!([
        {"id": "m-low", "nhan": "M (low)"},
        {"id": "m-high", "nhan": "M (high)"},
        {"id": "thuong", "nhan": "Thường"}
    ])))).await;

    let (st, _, body) = doc_resp(
        app.clone()
            .oneshot(tao_req(
                Method::PUT,
                "/api/combo/cb-muc",
                Some(KHOA_QT),
                Some(json!({"buoc": [{"model": "thu/m-high"}, {"model": "thu/thuong"}]})),
            ))
            .await
            .expect("đặt combo"),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{body}");

    // Bỏ sót bước m-high thì combo sẽ nhận cả khả năng nghe của bước còn lại.
    let tep = tm.path().join("model_so.json");
    let mut so: Value = serde_json::from_slice(&fs::read(&tep).unwrap()).unwrap();
    so["modules"]["nguon-thu"]["m-high"]["kha_nang"] = json!(["chat"]);
    so["modules"]["nguon-thu"]["thuong"]["kha_nang"] = json!(["chat", "nghe"]);
    fs::write(&tep, serde_json::to_vec(&so).unwrap()).unwrap();

    let (st, _, models) = doc_resp(
        app.clone()
            .oneshot(tao_req(Method::GET, "/v1/models", Some(KHOA_QT), None))
            .await
            .expect("models"),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{models}");
    let ds = models["data"].as_array().expect("data");
    let goc = ds.iter().find(|m| m["id"] == "thu/m").expect("thu/m");
    let thuong = ds.iter().find(|m| m["id"] == "thu/thuong").expect("thu/thuong");
    assert_eq!(goc["kha_nang"], json!(["chat"]), "{models}");
    assert_eq!(thuong["kha_nang"], json!(["chat", "nghe"]), "{models}");
    let combo = ds
        .iter()
        .find(|m| m["id"] == json!("combo/cb-muc"))
        .expect("phải có combo/cb-muc");
    // Bước ghi m-high phải tìm thấy mục thu/m đã gộp để lấy khả năng.
    assert_eq!(combo["kha_nang"], json!(["chat"]), "{models}");
}

#[tokio::test]
async fn nguon_nhan_m_high_va_khong_nhan_khi_tat_ma_goc() {
    use std::sync::{Arc, Mutex};

    let tm = ThuMucTam::tao("nguon-nhan-m-high");
    let app = tao_app(tm.path(), &[]);
    let da_nhan = nguon_model_thu(&app, Arc::new(Mutex::new(json!([
        {"id": "m-low", "nhan": "M (low)"},
        {"id": "m-high", "nhan": "M (high)"}
    ])))).await;

    let (st, _, body) = doc_resp(
        app.clone()
            .oneshot(tao_req(
                Method::POST,
                "/v1/chat/completions",
                Some(KHOA_QT),
                Some(json!({
                    "model": "thu/m",
                    "messages": [{"role": "user", "content": "chào"}]
                })),
            ))
            .await
            .expect("chat thu/m"),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{body}");
    assert_eq!(
        *da_nhan.lock().expect("khoá"),
        ["m-high"],
        "gọi thu/m thì nguồn phải nhận m-high"
    );

    let (st, body) = goi_model_thu(&app, Some(json!({
        "tat": ["thu/m"]
    }))).await;
    assert_eq!(st, StatusCode::OK, "{body}");

    let so_lan_truoc = da_nhan.lock().expect("khoá").len();
    for model in ["thu/m", "thu/m-high"] {
        let (st, _, body) = doc_resp(
            app.clone()
                .oneshot(tao_req(
                    Method::POST,
                    "/v1/chat/completions",
                    Some(KHOA_QT),
                    Some(json!({
                        "model": model,
                        "messages": [{"role": "user", "content": "chào"}]
                    })),
                ))
                .await
                .expect("chat khi đã tắt"),
        )
        .await;
        assert_eq!(st, StatusCode::NOT_FOUND, "{model}: {body}");
    }
    assert_eq!(
        da_nhan.lock().expect("khoá").len(),
        so_lan_truoc,
        "model đã tắt thì nguồn không được nhận thêm cuộc gọi nào"
    );
}

#[tokio::test]
async fn gom_muc_model_va_tat_ma_goc() {
    use std::sync::{Arc, Mutex};

    let tm = ThuMucTam::tao("gom-muc-model");
    let app = tao_app(tm.path(), &[]);
    let da_nhan = nguon_model_thu(&app, Arc::new(Mutex::new(json!([
        {"id": "m-low", "nhan": "M (low)"},
        {"id": "m-medium", "nhan": "M (medium)"},
        {"id": "m-high", "nhan": "M (high)"},
        {"id": "m-xhigh", "nhan": "M (xhigh)"},
        {"id": "don-high", "nhan": "Đơn (high)"},
        {"id": "thuong", "nhan": "Thường"}
    ])))).await;

    let (st, body) = goi_model_thu(&app, None).await;
    assert_eq!(st, StatusCode::OK, "{body}");
    let gom = body["gom"].as_array().expect("gom");
    assert_eq!(gom.len(), 3, "{body}");
    assert_eq!(gom[0]["id"], "thu/m");
    assert_eq!(gom[0]["nhan"], "M");
    assert_eq!(gom[0]["cac_muc"], json!(["low", "medium", "high", "xhigh"]));
    assert_eq!(gom[0]["muc"], "high");
    assert_eq!(gom[1]["id"], "thu/don-high");
    assert_eq!(gom[1]["cac_muc"], json!([]));
    assert_eq!(gom[1]["muc"], Value::Null);
    assert_eq!(gom[2]["id"], "thu/thuong");

    let (st, _, models) = doc_resp(
        app.clone()
            .oneshot(tao_req(Method::GET, "/v1/models", Some(KHOA_QT), None))
            .await
            .expect("models"),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{models}");
    let ids: Vec<&str> = models["data"]
        .as_array()
        .expect("data")
        .iter()
        .filter_map(|m| m["id"].as_str())
        .filter(|id| id.starts_with("thu/"))
        .collect();
    assert_eq!(ids, ["thu/don-high", "thu/m", "thu/thuong"], "{models}");

    let (st, body) = goi_model_thu(&app, Some(json!({"muc": {"thu/m": "low"}}))).await;
    assert_eq!(st, StatusCode::OK, "{body}");
    let (st, body) = goi_model_thu(&app, None).await;
    assert_eq!(st, StatusCode::OK, "{body}");
    assert_eq!(body["gom"][0]["muc"], "low");

    let goi_ma_goc = || {
        let req = tao_req(
            Method::POST,
            "/v1/chat/completions",
            Some(KHOA_QT),
            Some(json!({"model": ids[1], "messages": [{"role": "user", "content": "chào"}]})),
        );
        app.clone().oneshot(req)
    };
    let (st, _, body) = doc_resp(goi_ma_goc().await.unwrap()).await;
    assert_eq!(st, StatusCode::OK, "{body}");
    assert_eq!(*da_nhan.lock().expect("khoá"), ["m-low"]);

    let tep = tm.path().join("model.json");
    let truoc = fs::read(&tep).unwrap();
    for than in [json!({"muc": {"thu/m": "ultra"}}), json!({"muc": {"thu/la": "low"}})] {
        let (st, body) = goi_model_thu(&app, Some(than)).await;
        assert_eq!(st, StatusCode::BAD_REQUEST, "{body}");
        assert_eq!(fs::read(&tep).unwrap(), truoc);
    }

    let (st, body) = goi_model_thu(&app, Some(json!({"tat": ["thu/m"]}))).await;
    assert_eq!(st, StatusCode::OK, "{body}");
    let (st, body) = goi_model_thu(&app, None).await;
    assert_eq!(st, StatusCode::OK, "{body}");
    assert_eq!(body["gom"][0]["bat"], false);
    assert_eq!(body["gom"][0]["muc"], "low");

    let (st, body) = goi_model_thu(&app, Some(json!({"tat": []}))).await;
    assert_eq!(st, StatusCode::OK, "{body}");
    let (st, body) = goi_model_thu(&app, None).await;
    assert_eq!(st, StatusCode::OK, "{body}");
    assert_eq!(body["gom"][0]["bat"], true);
    assert_eq!(body["gom"][0]["muc"], "low");

    let (st, _, body) = doc_resp(goi_ma_goc().await.unwrap()).await;
    assert_eq!(st, StatusCode::OK, "{body}");
    assert_eq!(*da_nhan.lock().expect("khoá"), ["m-low", "m-low"]);
}

#[tokio::test]
async fn tat_cu_ma_goc_bat_lai_duoc_model_vang_van_giu() {
    use std::sync::{Arc, Mutex};

    let tm = ThuMucTam::tao("tat-cu-ma-goc");
    let app = tao_app(tm.path(), &[]);
    let da_nhan = nguon_model_thu(&app, Arc::new(Mutex::new(json!([
        {"id": "m-low"}, {"id": "m-high"}
    ])))).await;
    let tep = tm.path().join("model.json");
    fs::write(
        &tep,
        serde_json::to_vec(&json!({
            "nguon-thu": {"tat": ["thu/m", "thu/vang"], "mac_dinh": {}}
        })).unwrap(),
    ).unwrap();

    let (st, body) = goi_model_thu(&app, Some(json!({"tat": []}))).await;
    assert_eq!(st, StatusCode::OK, "{body}");
    let kho: Value = serde_json::from_slice(&fs::read(&tep).unwrap()).unwrap();
    let tat = kho["nguon-thu"]["tat"].as_array().expect("tat");
    assert!(tat.iter().any(|x| x == "thu/vang"), "{kho}");
    assert!(!tat.iter().any(|x| x == "thu/m"), "{kho}");

    for model in ["thu/m", "thu/m-high"] {
        let (st, _, body) = doc_resp(
            app.clone()
                .oneshot(tao_req(
                    Method::POST,
                    "/v1/chat/completions",
                    Some(KHOA_QT),
                    Some(json!({"model": model, "messages": [{"role": "user", "content": "chào"}]})),
                ))
                .await
                .expect("chat"),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "{model}: {body}");
    }
    assert_eq!(*da_nhan.lock().expect("khoá"), ["m-high", "m-high"]);

    let (st, body) = goi_model_thu(&app, Some(json!({"tat": ["thu/m"]}))).await;
    assert_eq!(st, StatusCode::OK, "{body}");
    let so_lan_truoc = da_nhan.lock().expect("khoá").len();
    for model in ["thu/m", "thu/m-high"] {
        let (st, _, body) = doc_resp(
            app.clone()
                .oneshot(tao_req(
                    Method::POST,
                    "/v1/chat/completions",
                    Some(KHOA_QT),
                    Some(json!({"model": model, "messages": [{"role": "user", "content": "chào"}]})),
                ))
                .await
                .expect("chat"),
        )
        .await;
        assert_eq!(st, StatusCode::NOT_FOUND, "{model}: {body}");
    }
    assert_eq!(
        da_nhan.lock().expect("khoá").len(),
        so_lan_truoc,
        "model đã tắt thì nguồn không được nhận thêm cuộc gọi nào"
    );
}

#[tokio::test]
async fn put_chi_mac_dinh_giu_dung_model_da_phan_giai_khi_id_trung_xuat_hien() {
    use std::sync::{Arc, Mutex};

    let tm = ThuMucTam::tao("model-kho-cu-id-trung");
    let app = tao_app(tm.path(), &[]);
    let ds = Arc::new(Mutex::new(json!([{"id": "thu/nho"}, {"id": "lon"}])));
    nguon_model_thu(&app, ds.clone()).await;
    fs::write(
        tm.path().join("model.json"),
        serde_json::to_vec(&json!({
            "nguon-thu": {"tat": ["thu/nho", "thu/vang"], "mac_dinh": {}}
        })).unwrap(),
    ).unwrap();

    let (st, body) = goi_model_thu(&app, Some(json!({
        "mac_dinh": {"chat": "thu/lon"}
    }))).await;
    assert_eq!(st, StatusCode::OK, "{body}");
    assert_eq!(body["tat"], json!(["thu/thu/nho"]));

    *ds.lock().unwrap() = json!([{"id": "nho"}, {"id": "thu/nho"}, {"id": "lon"}]);
    let (st, body) = goi_model_thu(&app, None).await;
    assert_eq!(st, StatusCode::OK, "{body}");
    assert_eq!(body["tat"], json!(["thu/thu/nho"]));
    assert_eq!(body["mac_dinh"]["chat"], "thu/lon");
    let models = body["models"].as_array().unwrap();
    assert!(models.iter().any(|m| m["id"] == "thu/nho" && m["bat"] == true));
    assert!(models.iter().any(|m| m["id"] == "thu/thu/nho" && m["bat"] == false));
}

#[tokio::test]
async fn put_chi_mac_dinh_giu_nguyen_id_tat_chua_phan_giai() {
    use std::sync::{Arc, Mutex};

    // PUT chỉ sửa mặc định vẫn giữ nguyên ID tắt chưa xác định.
    let tm = ThuMucTam::tao("model-put-chi-mac-dinh");
    let app = tao_app(tm.path(), &[]);
    let ds = Arc::new(Mutex::new(json!([{"id": "lon"}])));
    nguon_model_thu(&app, ds.clone()).await;
    fs::write(
        tm.path().join("model.json"),
        serde_json::to_vec(&json!({
            "nguon-thu": {"tat": ["thu/nho"], "mac_dinh": {}}
        })).unwrap(),
    ).unwrap();
    let (st, body) = goi_model_thu(&app, Some(json!({
        "mac_dinh": {"chat": "thu/lon"}
    }))).await;
    assert_eq!(st, StatusCode::OK, "{body}");
    let kho: Value = serde_json::from_slice(
        &fs::read(tm.path().join("model.json")).unwrap(),
    ).unwrap();
    assert!(kho["nguon-thu"].get("phien_ban_id").is_some());
    assert_eq!(kho["nguon-thu"]["tat"], json!(["thu/nho"]));

    *ds.lock().unwrap() = json!([{"id": "thu/nho"}, {"id": "lon"}]);
    let (st, body) = goi_model_thu(&app, None).await;
    assert_eq!(st, StatusCode::OK, "{body}");
    assert_eq!(body["tat"], json!([]));
    assert_eq!(body["mac_dinh"]["chat"], "thu/lon");

    *ds.lock().unwrap() = json!([{"id": "nho"}, {"id": "lon"}]);
    let (st, body) = goi_model_thu(&app, None).await;
    assert_eq!(st, StatusCode::OK, "{body}");
    assert_eq!(body["tat"], json!(["thu/nho"]));
    assert_eq!(body["mac_dinh"]["chat"], "thu/lon");
}

#[tokio::test]
async fn put_tat_kho_cu_giu_model_tam_vang_khi_tat_them() {
    use std::sync::{Arc, Mutex};

    let tm = ThuMucTam::tao("model-kho-cu-tat-them");
    let app = tao_app(tm.path(), &[]);
    let ds = Arc::new(Mutex::new(json!([{"id": "nho"}, {"id": "lon"}])));
    nguon_model_thu(&app, ds.clone()).await;
    fs::write(
        tm.path().join("model.json"),
        serde_json::to_vec(&json!({
            "nguon-thu": {"tat": ["thu/nho"], "mac_dinh": {}}
        })).unwrap(),
    ).unwrap();

    *ds.lock().unwrap() = json!([{"id": "lon"}]);
    let (st, body) = goi_model_thu(&app, Some(json!({"tat": ["thu/lon"]}))).await;
    assert_eq!(st, StatusCode::OK, "{body}");
    assert_eq!(body["tat"], json!(["thu/lon"]));

    *ds.lock().unwrap() = json!([{"id": "nho"}, {"id": "lon"}]);
    let (st, body) = goi_model_thu(&app, None).await;
    assert_eq!(st, StatusCode::OK, "{body}");
    assert_eq!(body["tat"], json!(["thu/nho", "thu/lon"]));
    assert_eq!(body["dang_bat"], 0);
}

#[tokio::test]
async fn put_bi_danh_tat_khong_tat_nham_model_dang_la_mac_dinh() {
    use std::sync::{Arc, Mutex};

    // Hai model gốc nho và thu/nho cùng bật, thu/thu/nho là mặc định.
    // nho tạm vắng, giao diện cũ gửi tat ["thu/nho"] để tắt nho:
    // không chắc chắn thì phải từ chối, không tắt nhầm mặc định.
    let tm = ThuMucTam::tao("model-bi-danh-tat-mac-dinh");
    let app = tao_app(tm.path(), &[]);
    let ds = Arc::new(Mutex::new(json!([{"id": "thu/nho"}, {"id": "lon"}])));
    nguon_model_thu(&app, ds.clone()).await;
    fs::write(
        tm.path().join("model.json"),
        serde_json::to_vec(&json!({
            "nguon-thu": {"tat": [], "mac_dinh": {"chat": "thu/thu/nho"}, "phien_ban_id": 2}
        })).unwrap(),
    ).unwrap();
    let (st, body) = goi_model_thu(&app, Some(json!({
        "tat": ["thu/nho"]
    }))).await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{body}");
    let (st, body) = goi_model_thu(&app, None).await;
    assert_eq!(st, StatusCode::OK, "{body}");
    assert_eq!(body["tat"], json!([]));
    assert_eq!(body["mac_dinh"]["chat"], "thu/thu/nho");
}

#[tokio::test]
async fn model_kho_cu_co_id_da_go_van_dong_dau_va_giu_id_moi() {
    use std::sync::{Arc, Mutex};

    // Kho cũ còn ID của model đã gỡ hẳn: lần ghi đầu vẫn phải đóng
    // dấu phiên bản, để ID mới không bị đổi nhầm khi model tạm vắng.
    let tm = ThuMucTam::tao("model-kho-cu-id-da-go");
    let app = tao_app(tm.path(), &[]);
    let ds = Arc::new(Mutex::new(json!([{"id": "thu/nho"}, {"id": "nho"}, {"id": "lon"}])));
    nguon_model_thu(&app, ds.clone()).await;
    fs::write(
        tm.path().join("model.json"),
        serde_json::to_vec(&json!({
            "nguon-thu": {"tat": ["thu/da-go"], "mac_dinh": {}}
        })).unwrap(),
    ).unwrap();
    let (st, body) = goi_model_thu(&app, Some(json!({
        "tat": ["thu/nho"],
        "mac_dinh": {"chat": "thu/thu/nho"}
    }))).await;
    assert_eq!(st, StatusCode::OK, "{body}");
    assert_eq!(body["tat"], json!(["thu/nho"]));
    assert_eq!(body["mac_dinh"]["chat"], "thu/thu/nho");
    let tep: Value = serde_json::from_slice(
        &fs::read(tm.path().join("model.json")).unwrap(),
    ).unwrap();
    assert!(tep["nguon-thu"].get("phien_ban_id").is_some(), "{tep}");

    // Model gốc nho tạm vắng, PUT {} không được đổi thu/nho thành
    // thu/thu/nho hay làm mất mặc định.
    *ds.lock().unwrap() = json!([{"id": "thu/nho"}, {"id": "lon"}]);
    let (st, body) = goi_model_thu(&app, Some(json!({}))).await;
    assert_eq!(st, StatusCode::OK, "{body}");
    assert_eq!(body["mac_dinh"]["chat"], "thu/thu/nho");

    // Model hiện lại: cài đặt giữ nguyên như đã đặt.
    *ds.lock().unwrap() = json!([{"id": "thu/nho"}, {"id": "nho"}, {"id": "lon"}]);
    let (st, body) = goi_model_thu(&app, None).await;
    assert_eq!(st, StatusCode::OK, "{body}");
    assert_eq!(body["tat"], json!(["thu/nho"]));
    assert_eq!(body["mac_dinh"]["chat"], "thu/thu/nho");
}

#[tokio::test]
async fn model_mac_dinh_null_bi_tu_choi_va_giu_cai_dat() {
    use std::sync::{Arc, Mutex};

    let tm = ThuMucTam::tao("model-mac-dinh-null");
    let app = tao_app(tm.path(), &[]);
    let ds = Arc::new(Mutex::new(json!([{"id": "nho"}, {"id": "lon"}])));
    nguon_model_thu(&app, ds).await;
    let (st, body) = goi_model_thu(&app, Some(json!({
        "tat": ["thu/nho"],
        "mac_dinh": {"chat": "thu/lon"}
    }))).await;
    assert_eq!(st, StatusCode::OK, "{body}");
    assert_eq!(body["mac_dinh"]["chat"], "thu/lon");

    let tep = tm.path().join("model.json");
    let truoc = fs::read(&tep).unwrap();
    let (st, body) = goi_model_thu(&app, Some(json!({
        "mac_dinh": {"chat": null}
    }))).await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{body}");
    assert_eq!(fs::read(&tep).unwrap(), truoc);

    let (st, body) = goi_model_thu(&app, None).await;
    assert_eq!(st, StatusCode::OK, "{body}");
    assert_eq!(body["mac_dinh"]["chat"], "thu/lon");
    assert_eq!(body["tat"], json!(["thu/nho"]));

    // Sai kiểu khác vẫn bị từ chối, không ghi đè cài đặt.
    let (st, body) = goi_model_thu(&app, Some(json!({
        "mac_dinh": {"chat": false}
    }))).await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{body}");
}

#[tokio::test]
async fn do_nut_gpu_ma_kha_nang_la_chi_bo_ma_la() {
    let tm = ThuMucTam::tao("do-nut-ma-la");
    let app = tao_app(tm.path(), &[]);
    let nguon = Router::new().route(
        "/.well-known/w2a-node",
        get(|| async {
            Json(json!({
                "id": "may-gpu",
                "ten": "Máy GPU giả",
                "kha_nang": ["chat", "ma-la-moi"],
                "mo_hinh": ["nho"],
                "gioi_han_dong_thoi": 2
            }))
        }),
    );
    let url = chay_nguon_gia(nguon).await;
    let req = tao_req(
        Method::POST,
        "/api/modules/do-nut-gpu",
        Some(KHOA_QT),
        Some(json!({"base_url": url})),
    );
    let (st, _, body) = doc_resp(app.oneshot(req).await.unwrap()).await;
    assert_eq!(st, StatusCode::OK, "{body}");
    assert_eq!(body["co_w2a"], true, "{body}");
    assert_eq!(body["id"], "may-gpu", "{body}");
    assert_eq!(body["kha_nang"], json!(["chat"]), "{body}");
}

#[tokio::test]
async fn model_put_id_khong_xac_dinh_giu_nguyen_cai_dat() {
    use std::sync::{Arc, Mutex};

    // Va chạm thật: ID đã lưu thu/nho của model gốc nho tạm vắng trùng
    // bí danh cũ của model gốc thu/nho, PUT bằng bí danh phải bị từ chối
    // thay vì tắt nhầm model kia, và cài đặt cũ còn nguyên khi model về.
    let tm = ThuMucTam::tao("model-id-va-cham");
    let app = tao_app(tm.path(), &[]);
    let ds = Arc::new(Mutex::new(json!([{"id": "nho"}, {"id": "lon"}])));
    nguon_model_thu(&app, ds.clone()).await;
    let (st, body) = goi_model_thu(&app, Some(json!({
        "tat": ["thu/nho"],
        "mac_dinh": {"chat": "thu/lon"}
    }))).await;
    assert_eq!(st, StatusCode::OK, "{body}");

    *ds.lock().unwrap() = json!([{"id": "thu/nho"}, {"id": "thu/lon"}]);
    for sai in [
        json!({"tat": ["thu/nho"]}),
        json!({"mac_dinh": {"chat": "thu/lon"}}),
    ] {
        let (st, body) = goi_model_thu(&app, Some(sai)).await;
        assert_eq!(st, StatusCode::BAD_REQUEST, "{body}");
    }

    *ds.lock().unwrap() = json!([{"id": "nho"}, {"id": "lon"}]);
    let (st, body) = goi_model_thu(&app, None).await;
    assert_eq!(st, StatusCode::OK, "{body}");
    assert_eq!(body["tat"], json!(["thu/nho"]));
    assert_eq!(body["mac_dinh"]["chat"], "thu/lon");

    // ID lạ không phải bí danh thì bỏ qua, không từ chối cả yêu cầu.
    let (st, body) = goi_model_thu(&app, Some(json!({
        "tat": ["thu/nho", "thu/khong-co"]
    }))).await;
    assert_eq!(st, StatusCode::OK, "{body}");
    assert_eq!(body["tat"], json!(["thu/nho"]));
}

#[tokio::test]
async fn model_put_bi_danh_khong_co_trong_kho_cu_bi_tu_choi() {
    use std::sync::{Arc, Mutex};

    // Hai model gốc nho và thu/nho cùng bật, chưa đặt mặc định; nho tạm
    // vắng, giao diện chưa tải lại gửi tat thu/nho để tắt nho thì phải bị
    // từ chối thay vì đổi thành thu/thu/nho tắt nhầm model còn lại.
    let tm = ThuMucTam::tao("model-bi-danh-khong-trong-kho");
    let app = tao_app(tm.path(), &[]);
    let ds = Arc::new(Mutex::new(json!([{"id": "nho"}, {"id": "thu/nho"}])));
    nguon_model_thu(&app, ds.clone()).await;

    *ds.lock().unwrap() = json!([{"id": "thu/nho"}]);
    let (st, body) = goi_model_thu(&app, Some(json!({"tat": ["thu/nho"]}))).await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{body}");

    let (st, body) = goi_model_thu(&app, None).await;
    assert_eq!(st, StatusCode::OK, "{body}");
    assert_eq!(body["tat"], json!([]), "{body}");
    let models = body["models"].as_array().unwrap();
    assert!(models.iter().any(|m| m["id"] == "thu/thu/nho" && m["bat"] == true));
}

#[tokio::test]
async fn model_put_khong_lay_model_da_tat_lam_bang_chung_doi_mac_dinh() {
    use std::sync::{Arc, Mutex};

    let tm = ThuMucTam::tao("model-mac-dinh-bi-danh-da-tat");
    let app = tao_app(tm.path(), &[]);
    let day_du = json!([{"id": "nho"}, {"id": "thu/nho"}]);
    let ds = Arc::new(Mutex::new(day_du.clone()));
    nguon_model_thu(&app, ds.clone()).await;
    let (st, body) = goi_model_thu(&app, Some(json!({
        "tat": ["thu/thu/nho"]
    }))).await;
    assert_eq!(st, StatusCode::OK, "{body}");
    assert_eq!(body["tat"], json!(["thu/thu/nho"]));

    *ds.lock().unwrap() = json!([{"id": "thu/nho"}]);
    let (st, body) = goi_model_thu(&app, Some(json!({
        "tat": [],
        "mac_dinh": {"chat": "thu/nho"}
    }))).await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{body}");

    *ds.lock().unwrap() = day_du;
    let (st, body) = goi_model_thu(&app, None).await;
    assert_eq!(st, StatusCode::OK, "{body}");
    assert_eq!(body["tat"], json!(["thu/thu/nho"]));
    assert_eq!(body["mac_dinh"], json!({}));
}

#[tokio::test]
async fn model_put_bo_qua_id_la_khi_co_id_hop_le() {
    let tm = ThuMucTam::tao("model-bo-qua-id-la");
    let app = tao_app(tm.path(), &[]);
    let nguon = Router::new().route(
        "/v1/models",
        get(|| async { Json(json!({"data": [{"id": "nho"}, {"id": "lon"}]})) }),
    );
    let url = chay_nguon_gia(nguon).await;
    let req = tao_req(
        Method::POST,
        "/api/modules/tu-xa",
        Some(KHOA_QT),
        Some(json!({"id": "nguon-thu", "ten": "Nguồn thử", "tien_to": "thu", "base_url": url})),
    );
    let (st, _, body) = doc_resp(app.clone().oneshot(req).await.unwrap()).await;
    assert_eq!(st, StatusCode::OK, "{body}");

    let duong = "/api/modules/nguon-thu/model";
    let req = tao_req(
        Method::PUT,
        duong,
        Some(KHOA_QT),
        Some(json!({
            "tat": ["thu/nho", "thu/la"],
            "mac_dinh": {"chat": "thu/lon", "nhom-la": "thu/khac"}
        })),
    );
    let (st, _, body) = doc_resp(app.clone().oneshot(req).await.unwrap()).await;
    assert_eq!(st, StatusCode::OK, "{body}");
    assert_eq!(body["bo_qua"], json!(["thu/khac", "thu/la"]));

    let req = tao_req(Method::GET, duong, Some(KHOA_QT), None);
    let (st, _, body) = doc_resp(app.oneshot(req).await.unwrap()).await;
    assert_eq!(st, StatusCode::OK, "{body}");
    assert_eq!(body["tat"], json!(["thu/nho"]));
    assert_eq!(body["mac_dinh"], json!({"chat": "thu/lon"}));
}

#[tokio::test]
async fn do_nut_bo_manifest_loi_va_thu_models() {
    let tm = ThuMucTam::tao("nut-manifest-loi");
    let app = tao_app(tm.path(), &[]);
    for manifest in [
        json!({"error": "Không tìm thấy nút", "mo_hinh": null}),
        json!({"error": "Không tìm thấy nút", "id": "nut-thu"}),
        json!({"mo_hinh": null}),
        json!({"kha_nang": "chat"}),
        json!({"mo_hinh": [123]}),
    ] {
        let nguon = Router::new()
            .route("/health", get(|| async { StatusCode::SERVICE_UNAVAILABLE }))
            .route(
                "/.well-known/w2a-node",
                get(move || {
                    let manifest = manifest.clone();
                    async move { Json(manifest) }
                }),
            )
            .route(
                "/v1/models",
                get(|| async { Json(json!({"data": [{"id": "nho"}]})) }),
            );
        let url = chay_nguon_gia(nguon).await;
        let req = tao_req(
            Method::POST,
            "/api/modules/do-nut-gpu",
            Some(KHOA_QT),
            Some(json!({"base_url": url})),
        );
        let (st, _, body) = doc_resp(app.clone().oneshot(req).await.unwrap()).await;
        assert_eq!(st, StatusCode::OK, "{body}");
        assert_eq!(body["co_w2a"], false, "{body}");
        assert_eq!(body["ok"], true, "{body}");
        assert_eq!(body["mo_hinh"], json!(["nho"]), "{body}");
    }
}

async fn chay_nguon_gia(nguon: Router) -> String {
    let listener = TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0)).await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(listener, nguon).await.unwrap();
    });
    format!("http://{addr}/v1")
}

async fn dang_ky_nguon_thu(app: &Router, url: &str) {
    let req = tao_req(
        Method::POST,
        "/api/modules/tu-xa",
        Some(KHOA_QT),
        Some(json!({
            "id": "nguon-thu",
            "ten": "Nguồn thử",
            "tien_to": "thu",
            "base_url": url
        })),
    );
    let (st, _, body) = doc_resp(app.clone().oneshot(req).await.unwrap()).await;
    assert_eq!(st, StatusCode::OK, "{body}");
    assert_eq!(body["suc_khoe"]["ok"], true, "{body}");
}

async fn goi_model_thu(app: &Router, than: Option<Value>) -> (StatusCode, Value) {
    let method = if than.is_some() { Method::PUT } else { Method::GET };
    let req = tao_req(method, "/api/modules/nguon-thu/model", Some(KHOA_QT), than);
    let (st, _, body) = doc_resp(app.clone().oneshot(req).await.unwrap()).await;
    (st, body)
}

async fn nguon_model_thu(
    app: &Router,
    ds: std::sync::Arc<std::sync::Mutex<Value>>,
) -> std::sync::Arc<std::sync::Mutex<Vec<String>>> {
    // Mỗi nguồn ghi riêng các model nhận được khi gọi chat.
    let da_nhan = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let ghi = da_nhan.clone();
    let nguon = Router::new()
        .route(
            "/v1/models",
            get(move || {
                let ds = ds.clone();
                async move {
                    Json(json!({
                        "object": "list",
                        "data": ds.lock().expect("khoá").clone()
                    }))
                }
            }),
        )
        .route(
            "/v1/chat/completions",
            post(move |Json(than): Json<Value>| {
                let ghi = ghi.clone();
                async move {
                    let model = than["model"].as_str().expect("model").to_string();
                    ghi.lock().expect("khoá").push(model.clone());
                    Json(json!({
                        "id": "chatcmpl-test",
                        "object": "chat.completion",
                        "model": model,
                        "choices": [
                            {
                                "index": 0_u64,
                                "message": { "role": "assistant", "content": "OK" },
                                "finish_reason": "stop"
                            }
                        ]
                    }))
                }
            }),
        );
    dang_ky_nguon_thu(app, &chay_nguon_gia(nguon).await).await;
    da_nhan
}

#[tokio::test]
async fn model_tam_vang_khong_doi_id_da_luu() {
    let tm = ThuMucTam::tao("model-tam-vang");
    let app = tao_app(tm.path(), &[]);
    let day_du = json!([{"id": "nho"}, {"id": "thu/nho"}]);
    let ds = std::sync::Arc::new(std::sync::Mutex::new(day_du.clone()));
    nguon_model_thu(&app, ds.clone()).await;

    let cai_dat = json!({
        "tat": ["thu/nho"],
        "mac_dinh": {"chat": "thu/thu/nho"}
    });
    let (st, body) = goi_model_thu(&app, Some(cai_dat.clone())).await;
    assert_eq!(st, StatusCode::OK, "{body}");
    assert_eq!(body["tat"], cai_dat["tat"]);
    assert_eq!(body["mac_dinh"], cai_dat["mac_dinh"]);

    *ds.lock().unwrap() = json!([{"id": "thu/nho"}]);
    let (st, body) = goi_model_thu(&app, Some(json!({}))).await;
    assert_eq!(st, StatusCode::OK, "{body}");
    assert_eq!(body["tat"], json!([]));
    assert_eq!(body["mac_dinh"], cai_dat["mac_dinh"]);
    assert_eq!(body["dang_bat"], 1);

    *ds.lock().unwrap() = day_du;
    let (st, body) = goi_model_thu(&app, None).await;
    assert_eq!(st, StatusCode::OK, "{body}");
    assert_eq!(body["tat"], cai_dat["tat"]);
    assert_eq!(body["mac_dinh"], cai_dat["mac_dinh"]);
}

#[tokio::test]
async fn put_model_nhan_id_cu_cho_tat_va_mac_dinh() {
    let tm = ThuMucTam::tao("model-put-id-cu");
    let app = tao_app(tm.path(), &[]);
    let ds = std::sync::Arc::new(std::sync::Mutex::new(json!([{"id": "thu/nho"}])));
    nguon_model_thu(&app, ds).await;

    let (st, body) = goi_model_thu(&app, Some(json!({"tat": ["thu/thu/nho"]}))).await;
    assert_eq!(st, StatusCode::OK, "{body}");
    assert_eq!(body["tat"], json!(["thu/thu/nho"]));

    let (st, body) = goi_model_thu(&app, Some(json!({"tat": ["thu/nho"]}))).await;
    assert_eq!(st, StatusCode::OK, "{body}");
    assert_eq!(body["tat"], json!(["thu/thu/nho"]));
    assert_eq!(body["bo_qua"], json!([]));

    // Bí danh mặc định cần bằng chứng từ chính mặc định đã lưu.
    let (st, body) = goi_model_thu(
        &app,
        Some(json!({"tat": [], "mac_dinh": {"chat": "thu/thu/nho"}})),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{body}");

    let (st, body) = goi_model_thu(
        &app,
        Some(json!({"tat": [], "mac_dinh": {"chat": "thu/nho"}})),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{body}");
    assert_eq!(body["mac_dinh"], json!({"chat": "thu/thu/nho"}));
    assert_eq!(body["bo_qua"], json!([]));

    let (st, body) = goi_model_thu(&app, None).await;
    assert_eq!(st, StatusCode::OK, "{body}");
    assert_eq!(body["tat"], json!([]));
    assert_eq!(body["mac_dinh"], json!({"chat": "thu/thu/nho"}));
}

#[tokio::test]
async fn put_model_khong_lay_mac_dinh_nhom_khac_de_doi_bi_danh() {
    use std::sync::{Arc, Mutex};

    let tm = ThuMucTam::tao("model-bi-danh-khac-nhom");
    let app = tao_app(tm.path(), &[]);
    nguon_model_thu(&app, Arc::new(Mutex::new(json!([{"id": "thu/nho"}])))).await;
    let (st, body) = goi_model_thu(&app, Some(json!({
        "mac_dinh": {"chat": "thu/thu/nho"}
    }))).await;
    assert_eq!(st, StatusCode::OK, "{body}");
    let tep = tm.path().join("model.json");
    let truoc = fs::read(&tep).unwrap();

    let (st, body) = goi_model_thu(&app, Some(json!({
        "mac_dinh": {"noi": "thu/nho"}
    }))).await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{body}");
    assert_eq!(fs::read(&tep).unwrap(), truoc);

    let (st, body) = goi_model_thu(&app, None).await;
    assert_eq!(st, StatusCode::OK, "{body}");
    assert_eq!(body["mac_dinh"], json!({"chat": "thu/thu/nho"}));
}

#[tokio::test]
async fn put_model_sai_kieu_khong_xoa_cai_dat() {
    let tm = ThuMucTam::tao("model-put-sai-kieu");
    let app = tao_app(tm.path(), &[]);
    let ds = std::sync::Arc::new(std::sync::Mutex::new(json!([
        {"id": "nho"}, {"id": "lon"}
    ])));
    nguon_model_thu(&app, ds).await;
    let cai_dat = json!({
        "tat": ["thu/nho"],
        "mac_dinh": {"chat": "thu/lon"}
    });
    let (st, body) = goi_model_thu(&app, Some(cai_dat.clone())).await;
    assert_eq!(st, StatusCode::OK, "{body}");

    for sai in [
        json!({"tat": [123], "mac_dinh": {"chat": false}}),
        json!({"tat": ["thu/lon", 123], "mac_dinh": {}}),
        json!({"tat": [], "mac_dinh": {"chat": false}}),
    ] {
        let (st, body) = goi_model_thu(&app, Some(sai)).await;
        assert_eq!(st, StatusCode::BAD_REQUEST, "{body}");
        let (st, body) = goi_model_thu(&app, None).await;
        assert_eq!(st, StatusCode::OK, "{body}");
        assert_eq!(body["tat"], cai_dat["tat"]);
        assert_eq!(body["mac_dinh"], cai_dat["mac_dinh"]);
    }

    let (st, body) = goi_model_thu(&app, Some(json!({"tat": [], "mac_dinh": {}}))).await;
    assert_eq!(st, StatusCode::OK, "{body}");
    assert_eq!(body["tat"], json!([]));
    assert_eq!(body["mac_dinh"], json!({}));
}

#[tokio::test]
async fn thu_chat_boc_mot_lop_va_chi_do_khi_chua_chon_model() {
    use std::sync::{Arc, Mutex};

    for (chon, gui, so_luot_do) in [
        (Some("thu/thu/nho"), "thu/nho", 0_u64),
        (Some("thu/nho"), "nho", 0_u64),
        (None, "thu/nho", 1_u64),
    ] {
        let tm = ThuMucTam::tao("thu-chat-id");
        let app = tao_app(tm.path(), &[]);
        let dem = Arc::new(AtomicU64::new(0));
        let ghi = Arc::new(Mutex::new(Vec::<Value>::new()));
        let nguon = Router::new()
            .route("/v1/models", get({
                let dem = dem.clone();
                move || {
                    let luot = dem.fetch_add(1, Ordering::SeqCst);
                    async move {
                        let ds = if luot < 2 {
                            json!([{"id": "thu/nho"}, {"id": "nho"}])
                        } else {
                            json!([{"id": "thu/nho"}])
                        };
                        Json(json!({"object": "list", "data": ds}))
                    }
                }
            }))
            .route("/v1/chat/completions", post({
                let ghi = ghi.clone();
                move |Json(than): Json<Value>| {
                    let ghi = ghi.clone();
                    async move {
                        ghi.lock().unwrap().push(than["model"].clone());
                        Json(json!({"choices": [{"message": {"role": "assistant", "content": "OK"}}]}))
                    }
                }
            }));
        dang_ky_nguon_thu(&app, &chay_nguon_gia(nguon).await).await;
        let (st, ds) = goi_model_thu(&app, None).await;
        assert_eq!(st, StatusCode::OK, "{ds}");
        let than = if let Some(mid) = chon {
            let muc = ds["models"].as_array().unwrap().iter()
                .find(|m| m["id"] == mid).expect("ID định tuyến");
            json!({"model": muc["id"]})
        } else {
            json!({})
        };
        let truoc = dem.load(Ordering::SeqCst);
        let req = tao_req(Method::POST, "/api/modules/nguon-thu/thu-chat", Some(KHOA_QT), Some(than));
        let (st, _, body) = doc_resp(app.oneshot(req).await.unwrap()).await;
        assert_eq!(st, StatusCode::OK, "{body}");
        assert_eq!(body["ok"], true, "{body}");
        assert_eq!(*ghi.lock().unwrap(), vec![json!(gui)]);
        assert_eq!(dem.load(Ordering::SeqCst) - truoc, so_luot_do);
    }
}

#[tokio::test]
async fn thu_chat_khong_nhan_json_loi_hoac_thieu_cau_tra_loi() {
    for phan_hoi in [
        r#"{"error":{"message":"Lỗi giả"},"choices":[{"message":{"content":"OK"}}]}"#,
        r#"{"status":"ok"}"#,
        r#"{"choices":[{"message":{"content":""}}]}"#,
        r#"{"choices":"#,
    ] {
        let tm = ThuMucTam::tao("thu-chat-json-loi");
        let app = tao_app(tm.path(), &[]);
        let nguon = Router::new()
            .route("/v1/models", get(|| async {
                Json(json!({"object": "list", "data": [{"id": "nho"}]}))
            }))
            .route("/v1/chat/completions", post(move || async move {
                ([(header::CONTENT_TYPE, "application/json")], phan_hoi)
            }));
        dang_ky_nguon_thu(&app, &chay_nguon_gia(nguon).await).await;
        let req = tao_req(
            Method::POST,
            "/api/modules/nguon-thu/thu-chat",
            Some(KHOA_QT),
            Some(json!({"model": "thu/nho"})),
        );
        let (st, _, body) = doc_resp(app.oneshot(req).await.unwrap()).await;
        assert_eq!(st, StatusCode::OK, "{body}");
        assert_eq!(body["ok"], false, "{body}");
        assert_eq!(body["ma_loi"], "dich_vu_loi");
        assert_eq!(body["tra_loi_ngan"], Value::Null);
        assert!(!body.to_string().contains("Lỗi giả"));
    }
}

#[tokio::test]
async fn thu_chat_dung_san_tra_sse_khong_bao_thanh_cong() {
    use std::sync::Arc;
    use may_chu::nha_cung_cap::{BoxFutureChat, NhaCungCapChat, PhanHoiChat, ThongTinModel};

    struct NguonSse;

    impl NhaCungCapChat for NguonSse {
        fn id(&self) -> &str {
            "nguon-sse"
        }

        fn ten(&self) -> &str {
            "Nguồn SSE giả"
        }

        fn tien_to(&self) -> &str {
            "thu"
        }

        fn cung_cap(&self) -> Vec<String> {
            vec!["chat".into()]
        }

        fn danh_sach_models(&self) -> Vec<ThongTinModel> {
            vec![ThongTinModel {
                id: "nho".into(),
                nhan: None,
                kha_nang: vec!["chat".into()],
                muc: vec![],
            }]
        }

        fn chat<'a>(&'a self, than: &'a Value, stream: bool) -> BoxFutureChat<'a> {
            assert!(!stream);
            assert_eq!(than["stream"], false);
            Box::pin(async { Ok(PhanHoiChat::Sse(Vec::new())) })
        }
    }

    let tm = ThuMucTam::tao("thu-chat-dung-san-sse");
    let cau_hinh = CauHinh::tu_tra_cuu(|ten| match ten {
        "WEB2API_DATA" => Some(tm.path().to_string_lossy().to_string()),
        "WEB2API_ADMIN_KEY" => Some(KHOA_QT.to_string()),
        _ => None,
    });
    let state = AppState::moi(cau_hinh).expect("tạo AppState");
    state.nha_cung_cap.dang_ky(Arc::new(NguonSse));
    let app = tao_router(state);
    let (st, _, body) = doc_resp(
        app.oneshot(tao_req(
            Method::POST,
            "/api/modules/nguon-sse/thu-chat",
            Some(KHOA_QT),
            Some(json!({"model": "thu/nho"})),
        ))
        .await
        .expect("thử chat"),
    ).await;
    assert_eq!(st, StatusCode::OK, "{body}");
    assert_eq!(body["ok"], false, "{body}");
    assert_eq!(body["ma_loi"], "dich_vu_loi");
    assert_eq!(body["model"], "thu/nho");
    assert!(body["tra_loi_ngan"].is_null());
}

#[tokio::test]
async fn thu_chat_sse_khong_bao_thanh_cong() {
    let tm = ThuMucTam::tao("thu-chat-sse");
    let app = tao_app(tm.path(), &[]);
    let nguon = Router::new()
        .route("/v1/models", get(|| async {
            Json(json!({"object": "list", "data": [{"id": "nho"}]}))
        }))
        .route("/v1/chat/completions", post(|| async {
            (
                [(header::CONTENT_TYPE, "text/event-stream")],
                "data: {\"error\":{\"message\":\"Lỗi giả\"}}\n\n",
            )
        }));
    dang_ky_nguon_thu(&app, &chay_nguon_gia(nguon).await).await;
    let req = tao_req(
        Method::POST,
        "/api/modules/nguon-thu/thu-chat",
        Some(KHOA_QT),
        Some(json!({"model": "thu/nho"})),
    );
    let (st, _, body) = doc_resp(app.oneshot(req).await.unwrap()).await;
    assert_eq!(st, StatusCode::OK, "{body}");
    assert_eq!(body["ok"], false, "{body}");
    assert_eq!(body["ma_loi"], "dich_vu_loi");
    assert_eq!(body["tra_loi_ngan"], Value::Null);
    assert!(!body.to_string().contains("Lỗi giả"));
}

#[tokio::test]
async fn model_co_phien_ban_id_tam_vang_roi_hien_lai_giu_nguyen_id() {
    use std::sync::{Arc, Mutex};

    // Tệp đã có phien_ban_id thì không bao giờ tự đổi ID: model gốc
    // nho tạm vắng, PUT {} trong lúc vắng không tắt nhầm thu/thu/nho
    // và không mất mặc định; model hiện lại vẫn giữ nguyên cài đặt.
    let tm = ThuMucTam::tao("model-phien-ban-id");
    let app = tao_app(tm.path(), &[]);
    let ds = Arc::new(Mutex::new(json!([{"id": "nho"}, {"id": "lon"}])));
    nguon_model_thu(&app, ds.clone()).await;
    let (st, body) = goi_model_thu(&app, Some(json!({
        "tat": ["thu/nho"],
        "mac_dinh": {"chat": "thu/lon"}
    }))).await;
    assert_eq!(st, StatusCode::OK, "{body}");

    *ds.lock().unwrap() = json!([{"id": "thu/nho"}, {"id": "thu/lon"}]);
    let (st, body) = goi_model_thu(&app, Some(json!({}))).await;
    assert_eq!(st, StatusCode::OK, "{body}");
    assert_eq!(body["tat"], json!([]), "{body}");

    *ds.lock().unwrap() = json!([{"id": "nho"}, {"id": "lon"}]);
    let (st, body) = goi_model_thu(&app, None).await;
    assert_eq!(st, StatusCode::OK, "{body}");
    assert_eq!(body["tat"], json!(["thu/nho"]));
    assert_eq!(body["mac_dinh"]["chat"], "thu/lon");
    let models = body["models"].as_array().unwrap();
    assert!(models.iter().any(|m| m["id"] == "thu/nho" && m["bat"] == false));
    assert!(models.iter().any(|m| m["id"] == "thu/lon" && m["mac_dinh"] == true));
}

#[tokio::test]
async fn model_kho_cu_tam_vang_chua_dong_dau_khi_put_rong() {
    use std::sync::{Arc, Mutex};

    // Chờ model hiện lại để phân giải ID cũ.
    let tm = ThuMucTam::tao("model-kho-cu-tam-vang");
    let app = tao_app(tm.path(), &[]);
    let ds = Arc::new(Mutex::new(json!([{"id": "lon"}])));
    nguon_model_thu(&app, ds.clone()).await;
    fs::write(
        tm.path().join("model.json"),
        serde_json::to_vec(&json!({
            "nguon-thu": {"tat": ["thu/nho"], "mac_dinh": {}}
        }))
        .unwrap(),
    )
    .unwrap();
    let tep = tm.path().join("model.json");
    let truoc = fs::read(&tep).unwrap();
    let (st, body) = goi_model_thu(&app, Some(json!({}))).await;
    assert_eq!(st, StatusCode::OK, "{body}");
    assert_eq!(body["ok"], true);
    assert_eq!(body["tat"], json!([]));
    assert_eq!(body["bo_qua"], json!([]));
    assert_eq!(fs::read(&tep).unwrap(), truoc);

    *ds.lock().unwrap() = json!([{"id": "thu/nho"}, {"id": "lon"}]);
    let (st, body) = goi_model_thu(&app, None).await;
    assert_eq!(st, StatusCode::OK, "{body}");
    assert_eq!(body["tat"], json!(["thu/thu/nho"]), "{body}");
    let models = body["models"].as_array().unwrap();
    assert!(models.iter().any(|m| m["id"] == "thu/thu/nho" && m["bat"] == false));

    *ds.lock().unwrap() = json!([{"id": "nho"}, {"id": "thu/nho"}]);
    let (st, body) = goi_model_thu(&app, None).await;
    assert_eq!(st, StatusCode::OK, "{body}");
    assert_eq!(body["tat"], json!(["thu/nho"]));
}

#[tokio::test]
async fn model_kho_cu_mac_dinh_tam_vang_chua_dong_dau_khi_put_rong() {
    use std::sync::{Arc, Mutex};

    let tm = ThuMucTam::tao("model-kho-cu-mac-dinh-tam-vang");
    let app = tao_app(tm.path(), &[]);
    let ds = Arc::new(Mutex::new(json!([{"id": "lon"}])));
    nguon_model_thu(&app, ds.clone()).await;
    let tep = tm.path().join("model.json");
    let truoc = serde_json::to_vec(&json!({
        "nguon-thu": {"tat": [], "mac_dinh": {"chat": "thu/nho"}}
    })).unwrap();
    fs::write(&tep, &truoc).unwrap();

    let (st, body) = goi_model_thu(&app, Some(json!({}))).await;
    assert_eq!(st, StatusCode::OK, "{body}");
    assert_eq!(body["mac_dinh"], json!({}));
    assert_eq!(fs::read(&tep).unwrap(), truoc);

    *ds.lock().unwrap() = json!([{"id": "thu/nho"}, {"id": "lon"}]);
    let (st, body) = goi_model_thu(&app, None).await;
    assert_eq!(st, StatusCode::OK, "{body}");
    assert_eq!(body["mac_dinh"], json!({"chat": "thu/thu/nho"}));
    let models = body["models"].as_array().unwrap();
    assert!(models.iter().any(|m| m["id"] == "thu/thu/nho" && m["mac_dinh"] == true));
}

#[tokio::test]
async fn model_tu_xa_giu_cai_dat_cu_va_uu_tien_id_hien_hanh() {
    use std::sync::{Arc, Mutex};

    let tm = ThuMucTam::tao("model-id-cu");
    let app = tao_app(tm.path(), &[]);
    let ds = Arc::new(Mutex::new(json!([{"id": "nho"}, {"id": "lon"}])));
    nguon_model_thu(&app, ds.clone()).await;
    let (st, body) = goi_model_thu(&app, Some(json!({
        "tat": ["thu/nho"],
        "mac_dinh": {"chat": "thu/lon"}
    }))).await;
    assert_eq!(st, StatusCode::OK, "{body}");

    // Giả đúng dạng bản cũ để lại: tệp cài đặt chưa có phien_ban_id,
    // nên ID cũ mới được đổi sang ID hiện hành ở các bước dưới.
    let tep = tm.path().join("model.json");
    let mut root: Value = serde_json::from_slice(&fs::read(&tep).unwrap()).unwrap();
    for v in root.as_object_mut().unwrap().values_mut() {
        v.as_object_mut().unwrap().remove("phien_ban_id");
    }
    fs::write(&tep, serde_json::to_vec(&root).unwrap()).unwrap();

    *ds.lock().unwrap() = json!([
        {"id": "nho"}, {"id": "thu/nho"}, {"id": "lon"}, {"id": "thu/lon"}
    ]);
    let (st, body) = goi_model_thu(&app, None).await;
    assert_eq!(st, StatusCode::OK, "{body}");
    assert_eq!(body["tat"], json!(["thu/nho"]));
    assert_eq!(body["mac_dinh"]["chat"], "thu/lon");

    *ds.lock().unwrap() = json!([{"id": "thu/nho"}, {"id": "thu/lon"}]);
    let (st, body) = goi_model_thu(&app, None).await;
    assert_eq!(st, StatusCode::OK, "{body}");
    assert_eq!(body["tat"], json!(["thu/thu/nho"]));
    assert_eq!(body["mac_dinh"]["chat"], "thu/thu/lon");
    let models = body["models"].as_array().unwrap();
    assert!(models.iter().any(|m| m["id"] == "thu/thu/nho" && m["bat"] == false));
    assert!(models.iter().any(|m| m["id"] == "thu/thu/lon" && m["mac_dinh"] == true));

    let (st, body) = goi_model_thu(&app, Some(json!({}))).await;
    assert_eq!(st, StatusCode::OK, "{body}");
    assert_eq!(body["tat"], json!(["thu/thu/nho"]));
    assert_eq!(body["mac_dinh"]["chat"], "thu/thu/lon");

    *ds.lock().unwrap() = json!([
        {"id": "nho"}, {"id": "thu/nho"}, {"id": "lon"}, {"id": "thu/lon"}
    ]);
    let (st, body) = goi_model_thu(&app, None).await;
    assert_eq!(st, StatusCode::OK, "{body}");
    assert_eq!(body["tat"], json!(["thu/thu/nho"]));
    assert_eq!(body["mac_dinh"]["chat"], "thu/thu/lon");
}

#[tokio::test]
async fn put_tat_khong_lam_mat_mac_dinh_tam_vang() {
    use std::sync::{Arc, Mutex};

    let tm = ThuMucTam::tao("model-tam-vang");
    let app = tao_app(tm.path(), &[]);
    let ds = Arc::new(Mutex::new(json!([{"id": "nho"}, {"id": "lon"}])));
    nguon_model_thu(&app, ds.clone()).await;
    let (st, body) = goi_model_thu(&app, Some(json!({"mac_dinh": {"chat": "thu/lon"}}))).await;
    assert_eq!(st, StatusCode::OK, "{body}");
    assert_eq!(body["mac_dinh"]["chat"], "thu/lon");

    *ds.lock().unwrap() = json!([{"id": "nho"}]);
    let (st, body) = goi_model_thu(&app, Some(json!({"tat": ["thu/nho"]}))).await;
    assert_eq!(st, StatusCode::OK, "{body}");
    assert_eq!(body["tat"], json!(["thu/nho"]));

    *ds.lock().unwrap() = json!([{"id": "nho"}, {"id": "lon"}]);
    let (st, body) = goi_model_thu(&app, None).await;
    assert_eq!(st, StatusCode::OK, "{body}");
    assert_eq!(body["mac_dinh"]["chat"], "thu/lon");
    let (st, body) = goi_model_thu(&app, Some(json!({"tat": ["thu/lon"]}))).await;
    assert_eq!(st, StatusCode::OK, "{body}");
    assert_eq!(body["mac_dinh"], json!({}));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn hai_put_dong_thoi_giu_ca_tat_va_mac_dinh() {
    use std::sync::Arc;

    let tm = ThuMucTam::tao("model-put-dong-thoi");
    let app = tao_app(tm.path(), &[]);
    let rao = Arc::new(tokio::sync::Barrier::new(2));
    let dem = Arc::new(AtomicU64::new(0));
    let nguon = Router::new().route("/v1/models", get(move || {
        let rao = rao.clone();
        let luot = dem.fetch_add(1, Ordering::SeqCst);
        async move {
            // Cho hai lượt PUT cùng lấy xong danh sách model trước khi ghi.
            if luot == 1 || luot == 2 {
                rao.wait().await;
            }
            Json(json!({"object": "list", "data": [{"id": "nho"}, {"id": "lon"}]}))
        }
    }));
    dang_ky_nguon_thu(&app, &chay_nguon_gia(nguon).await).await;
    let a = app.clone();
    let b = app.clone();
    let tat = tokio::spawn(async move {
        goi_model_thu(&a, Some(json!({"tat": ["thu/nho"]}))).await
    });
    let mac_dinh = tokio::spawn(async move {
        goi_model_thu(&b, Some(json!({"mac_dinh": {"chat": "thu/lon"}}))).await
    });
    for ket_qua in [tat.await.unwrap(), mac_dinh.await.unwrap()] {
        assert_eq!(ket_qua.0, StatusCode::OK, "{}", ket_qua.1);
    }
    let (st, body) = goi_model_thu(&app, None).await;
    assert_eq!(st, StatusCode::OK, "{body}");
    assert_eq!(body["tat"], json!(["thu/nho"]));
    assert_eq!(body["mac_dinh"]["chat"], "thu/lon");
}

#[tokio::test]
async fn kho_cai_dat_model_hong_khong_duoc_doc_rong_hay_ghi_de() {
    use std::sync::{Arc, Mutex};

    let tm = ThuMucTam::tao("model-kho-hong");
    let app = tao_app(tm.path(), &[]);
    nguon_model_thu(&app, Arc::new(Mutex::new(json!([{"id": "nho"}, {"id": "lon"}])))).await;
    let (st, body) = goi_model_thu(&app, Some(json!({
        "tat": ["thu/nho"],
        "mac_dinh": {"chat": "thu/lon"}
    }))).await;
    assert_eq!(st, StatusCode::OK, "{body}");
    let tep = fs::read_dir(tm.path()).unwrap()
        .filter_map(|m| m.ok().map(|m| m.path()))
        .find(|p| {
            p.extension().is_some_and(|e| e == "json")
                && fs::read(p).ok()
                    .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
                    .is_some_and(|v| v["nguon-thu"]["tat"] == json!(["thu/nho"]))
        })
        .expect("tệp cài đặt đã lưu");
    fs::write(&tep, b"{").unwrap();
    for than in [None, Some(json!({"tat": []}))] {
        let (st, body) = goi_model_thu(&app, than).await;
        assert_eq!(st, StatusCode::INTERNAL_SERVER_ERROR, "{body}");
        assert!(body.to_string().contains("store_unreadable"), "{body}");
        assert_eq!(fs::read(&tep).unwrap(), b"{");
    }
}

#[tokio::test]
async fn tinh_nang_bao_loi_khi_kho_tu_xa_hong() {
    let tm = ThuMucTam::tao("tinh-nang-kho-hong");
    let app = tao_app(tm.path(), &[]);
    fs::write(tm.path().join("tu_xa.json"), b"{").unwrap();
    let req = tao_req(Method::GET, "/api/tinh-nang", Some(KHOA_QT), None);
    let (st, _, body) = doc_resp(app.oneshot(req).await.unwrap()).await;
    assert_eq!(st, StatusCode::INTERNAL_SERVER_ERROR, "{body}");
    assert!(body.to_string().contains("store_unreadable"), "{body}");
}

#[tokio::test]
async fn nut_gpu_giu_health_am_tinh_khi_manifest_mat_ket_noi() {
    use std::io::{BufRead, BufReader, Write};

    let tm = ThuMucTam::tao("gpu-health-am");
    let app = tao_app(tm.path(), &[]);
    let listener = std::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0)).unwrap();
    let addr = listener.local_addr().unwrap();
    let may = std::thread::spawn(move || {
        for luot in 0..3 {
            let (mut ket_noi, _) = listener.accept().unwrap();
            let mut doc = BufReader::new(&ket_noi);
            let mut dong = String::new();
            doc.read_line(&mut dong).unwrap();
            let duong = dong.split_whitespace().nth(1).unwrap().to_string();
            loop {
                dong.clear();
                if doc.read_line(&mut dong).unwrap() == 0 || dong == "\r\n" {
                    break;
                }
            }
            let (ma, than) = match luot {
                0 => {
                    assert_eq!(duong, "/health");
                    ("200 OK", r#"{"ok":false}"#)
                }
                1 => {
                    assert_eq!(duong, "/.well-known/w2a-node");
                    // Đóng kết nối trước khi gửi phản hồi.
                    continue;
                }
                _ => {
                    assert_eq!(duong, "/v1/models");
                    ("404 Not Found", "{}")
                }
            };
            write!(
                ket_noi,
                "HTTP/1.1 {ma}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{than}",
                than.len()
            ).unwrap();
        }
    });
    let req = tao_req(
        Method::POST,
        "/api/modules/do-nut-gpu",
        Some(KHOA_QT),
        Some(json!({"base_url": format!("http://{addr}/v1")})),
    );
    let (st, _, body) = doc_resp(app.oneshot(req).await.unwrap()).await;
    assert_eq!(st, StatusCode::OK, "{body}");
    may.join().unwrap();
    assert_eq!(body["ok"], false);
    assert_eq!(body["co_w2a"], false);
    assert_eq!(body["telemetry"]["ok"], false);
}

#[tokio::test]
async fn nut_gpu_co_manifest_khong_bao_khoe_khi_health_loi() {
    let tm = ThuMucTam::tao("gpu-health-loi");
    let app = tao_app(tm.path(), &[]);
    let nguon = Router::new()
        .route("/health", get(|| async { StatusCode::SERVICE_UNAVAILABLE }))
        .route("/.well-known/w2a-node", get(|| async {
            Json(json!({
                "id": "nut-thu",
                "ten": "Nút thử",
                "kha_nang": ["chat"],
                "mo_hinh": ["nho"]
            }))
        }));
    let url = chay_nguon_gia(nguon).await;
    let req = tao_req(
        Method::POST,
        "/api/modules/do-nut-gpu",
        Some(KHOA_QT),
        Some(json!({"base_url": url})),
    );
    let (st, _, body) = doc_resp(app.oneshot(req).await.unwrap()).await;
    assert_eq!(st, StatusCode::OK, "{body}");
    assert_eq!(body["ok"], true);
    assert_eq!(body["co_w2a"], true);
    assert_eq!(body["id"], "nut-thu");
    assert_eq!(body["telemetry"]["ok"], false);
}

/// Nguồn từ xa phản chiếu khoá vào tên model: tên model được lưu và trả nguyên ở `/v1/models`, nên model đó phải bị bỏ
/// ngay lúc thăm dò (Codex 2 soát 9c9524c: đăng ký nay tự ghi sổ model, đường lộ không cần quản trị bấm thêm).
#[tokio::test]
async fn model_co_ten_chua_khoa_cua_nguon_khong_hien_o_v1_models() {
    const KHOA_NGUON: &str = "khoa-gia-nguon-tu-xa-0001";
    let app_gia = Router::new().route(
        "/v1/models",
        get(|| async {
            Json(json!({"object": "list", "data": [
                {"id": "mo-hinh-sach"},
                {"id": format!("lo-{KHOA_NGUON}")},
                {"id": "mo-hinh-nhan-lo", "name": format!("nhãn {KHOA_NGUON}")},
            ]}))
        }),
    );
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("local_addr");
    tokio::spawn(async move {
        let _ = axum::serve(listener, app_gia).await;
    });
    let tm = ThuMucTam::tao("ten-model-chua-khoa");
    let app = tao_app(tm.path(), &[]);
    let (st, _, body) = doc_resp(
        app.clone()
            .oneshot(tao_req(
                Method::POST,
                "/api/modules/tu-xa",
                Some(KHOA_QT),
                Some(json!({"id": "nguon-lo", "ten": "nguon-lo", "tien_to": "lo", "base_url": format!("http://{addr}/v1"), "api_key": KHOA_NGUON,
                    // Giá trị header ngắn trùng tình cờ với tên model thường: không được làm mất «mo-hinh-sach».
                    "header_them": {"X-Vung": "sach"}})),
            ))
            .await
            .expect("đăng ký"),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{body}");
    assert!(!body.to_string().contains(KHOA_NGUON), "{body}");
    let (_, _, models) =
        doc_resp(app.clone().oneshot(tao_req(Method::GET, "/v1/models", Some(KHOA_QT), None)).await.expect("models")).await;
    let ds = models["data"].as_array().expect("data");
    assert!(ds.iter().any(|m| m["id"] == json!("lo/mo-hinh-sach")), "{models}");
    assert!(!models.to_string().contains(KHOA_NGUON), "khoá không được lộ ở /v1/models: {models}");
    assert!(!ds.iter().any(|m| m["id"] == json!("lo/mo-hinh-nhan-lo")), "{models}");
}

async fn khoi_dong_mock_don(app_gia: Router) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("local_addr");
    tokio::spawn(async move {
        let _ = axum::serve(listener, app_gia).await;
    });
    format!("http://{addr}/v1")
}

#[tokio::test]
async fn kiem_tra_tu_xa_gui_header_them() {
    let url = khoi_dong_mock_don(Router::new().route(
        "/v1/models",
        get(|req: Request<Body>| async move {
            let dung = req.headers().get("x-api-key").and_then(|v| v.to_str().ok()) == Some("khoa-header-gia");
            if dung {
                Json(json!({"object": "list", "data": [{"id": "m1"}]})).into_response()
            } else {
                (StatusCode::UNAUTHORIZED, Json(json!({"error": {"message": "thiếu header"}}))).into_response()
            }
        }),
    ))
    .await;
    let tm = ThuMucTam::tao("kiem-tra-header");
    let app = tao_app(tm.path(), &[]);
    let (st, _, body) = doc_resp(
        app.oneshot(tao_req(
            Method::POST,
            "/api/modules/tu-xa/kiem-tra",
            Some(KHOA_QT),
            Some(json!({"base_url": url, "header_them": {"X-API-Key": "khoa-header-gia"}})),
        ))
        .await
        .expect("kiểm tra"),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{body}");
    assert_eq!(body["ok"], true, "{body}");
}

#[tokio::test]
async fn do_nut_gpu_chi_co_models_van_ok_va_telemetry_chua_doc_duoc() {
    let url = khoi_dong_mock_don(
        Router::new()
            .route("/health", get(|| async { StatusCode::SERVICE_UNAVAILABLE }))
            .route("/.well-known/w2a-node", get(|| async { Json(json!({"error": "not found"})) }))
            .route(
                "/v1/models",
                get(|| async { Json(json!({"object": "list", "data": [{"id": "gpu-m1"}]})) }),
            ),
    )
    .await;
    let tm = ThuMucTam::tao("do-nut-gpu-models");
    let app = tao_app(tm.path(), &[]);
    let (st, _, body) = doc_resp(
        app.oneshot(tao_req(
            Method::POST,
            "/api/modules/do-nut-gpu",
            Some(KHOA_QT),
            Some(json!({"base_url": url})),
        ))
        .await
        .expect("dò nút"),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{body}");
    assert_eq!(body["ok"], true, "{body}");
    assert_eq!(body["co_w2a"], false, "{body}");
    assert_eq!(body["telemetry"]["ok"], false, "{body}");
    assert_eq!(body["mo_hinh"][0], "gpu-m1", "{body}");
}

#[tokio::test]
async fn them_tu_xa_trung_tien_to_bi_chan_409() {
    let url = khoi_dong_mock_don(Router::new().route(
        "/v1/models",
        get(|| async { Json(json!({"object": "list", "data": [{"id": "m1"}]})) }),
    ))
    .await;
    let tm = ThuMucTam::tao("trung-tien-to");
    let app = tao_app(tm.path(), &[]);
    for id in ["nguon-a", "nguon-b"] {
        let (st, _, body) = doc_resp(
            app.clone()
                .oneshot(tao_req(
                    Method::POST,
                    "/api/modules/tu-xa",
                    Some(KHOA_QT),
                    Some(json!({"id": id, "ten": id, "tien_to": "qwen", "base_url": url})),
                ))
                .await
                .expect("đăng ký"),
        )
        .await;
        if id == "nguon-a" {
            assert_eq!(st, StatusCode::OK, "{body}");
        } else {
            assert_eq!(st, StatusCode::CONFLICT, "{body}");
        }
    }
}

#[tokio::test]
async fn thu_chat_tu_xa_than_loi_200_khong_bao_thanh_cong_va_id_goc_duoc_them_tien_to() {
    let url = khoi_dong_mock_don(
        Router::new()
            .route(
                "/v1/models",
                get(|| async { Json(json!({"object": "list", "data": [{"id": "openai/gpt-mini"}]})) }),
            )
            .route(
                "/v1/chat/completions",
                post(|| async { Json(json!({"error": {"message": "Model unavailable"}})) }),
            ),
    )
    .await;
    let tm = ThuMucTam::tao("thu-chat-loi-200");
    let app = tao_app(tm.path(), &[]);
    let (st, _, body) = doc_resp(
        app.clone()
            .oneshot(tao_req(
                Method::POST,
                "/api/modules/tu-xa",
                Some(KHOA_QT),
                Some(json!({"id": "nguon-openai", "ten": "nguon-openai", "tien_to": "openai", "base_url": url})),
            ))
            .await
            .expect("đăng ký"),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{body}");

    let (st, _, body) = doc_resp(
        app.clone()
            .oneshot(tao_req(Method::GET, "/api/modules/nguon-openai/model", Some(KHOA_QT), None))
            .await
            .expect("danh sách model"),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{body}");
    assert_eq!(body["models"][0]["id"], "openai/openai/gpt-mini", "{body}");

    let (st, _, body) = doc_resp(
        app.oneshot(tao_req(
            Method::POST,
            "/api/modules/nguon-openai/thu-chat",
            Some(KHOA_QT),
            Some(json!({"model": "openai/openai/gpt-mini"})),
        ))
        .await
        .expect("thử chat"),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{body}");
    assert_eq!(body["ok"], false, "{body}");
}
