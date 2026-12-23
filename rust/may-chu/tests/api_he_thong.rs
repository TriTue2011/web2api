#![forbid(unsafe_code)]

use std::fs;
use std::net::{Ipv4Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use axum::Router;
use axum::body::{Body, to_bytes};
use axum::extract::ConnectInfo;
use axum::http::{HeaderMap, Request, StatusCode, header};
use may_chu::cau_hinh::CauHinh;
use may_chu::crypto::sha256_hex;
use may_chu::{AppState, phien_ban, tao_router};
use serde_json::{Value, json};
use tower::ServiceExt;

const KHOA_QT_GIA: &str = "khoa-quan-tri-kiem-thu-he-thong-0001";
const KHOA_KHACH_GIA: &str = "w2a_khach_kiem_thu_he_thong_00000000000000001";
const LOI_DO_QUA_DAY: &str = "Đo quá dày: mỗi người dùng chỉ được đo 1 lần/giây.";

struct ThuMucTam(PathBuf);

impl ThuMucTam {
    fn tao(nhan: &str) -> Self {
        static DEM: AtomicU64 = AtomicU64::new(0);
        let so = DEM.fetch_add(1, Ordering::Relaxed);
        let pid = std::process::id();
        let dir = std::env::temp_dir().join(format!("w2a-api-he-thong-{nhan}-{pid}-{so}"));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("tạo thư mục tạm");
        Self(dir)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for ThuMucTam {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn tao_app(data_dir: &Path, tuy_chon: &[(&str, &str)]) -> Router {
    let cau_hinh = CauHinh::tu_tra_cuu(|ten| {
        if ten == "WEB2API_DATA" {
            return Some(data_dir.to_string_lossy().into_owned());
        }
        tuy_chon
            .iter()
            .find(|(bien, _)| *bien == ten)
            .map(|(_, v)| (*v).to_owned())
    });
    let state = AppState::moi(cau_hinh).expect("khởi tạo AppState");
    tao_router(state)
}

fn tao_yeu_cau(method: &str, uri: &str, bearer: Option<&str>) -> Request<Body> {
    let mut builder = Request::builder()
        .method(method)
        .uri(uri)
        .header(header::HOST, "testserver")
        .extension(ConnectInfo(SocketAddr::from((Ipv4Addr::LOCALHOST, 12345))));
    if let Some(khoa) = bearer {
        builder = builder.header(header::AUTHORIZATION, format!("Bearer {khoa}"));
    }
    builder.body(Body::empty()).expect("dựng request")
}

async fn goi(app: &Router, req: Request<Body>) -> (StatusCode, HeaderMap, Value) {
    let resp = app.clone().oneshot(req).await.expect("gọi router");
    let status = resp.status();
    let headers = resp.headers().clone();
    let bytes = to_bytes(resp.into_body(), 1024 * 1024)
        .await
        .expect("đọc thân phản hồi");
    let body: Value = serde_json::from_slice(&bytes).expect("phản hồi phải là JSON hợp lệ");
    (status, headers, body)
}

fn ghi_khoa_khach(data_dir: &Path, khoa_tho: &str) {
    let bam = sha256_hex(khoa_tho.as_bytes());
    let noi_dung = json!({
        "khoa": [{
            "id": "kk_he_thong_1",
            "nhan": "Khách kiểm thử hệ thống",
            "bat": true,
            "pham_vi": ["*"],
            "bam": bam,
        }]
    });
    fs::write(
        data_dir.join("khoa_khach.json"),
        serde_json::to_vec_pretty(&noi_dung).expect("serialize khoa_khach.json"),
    )
    .expect("ghi khoa_khach.json");
}

fn ghi_manifest_module(data_dir: &Path, manifest: &Value) {
    let id = manifest
        .get("id")
        .and_then(Value::as_str)
        .expect("manifest phải có id");
    let dir = data_dir.join("modules").join(id);
    fs::create_dir_all(&dir).expect("tạo thư mục module");
    fs::write(
        dir.join("manifest.json"),
        serde_json::to_vec_pretty(manifest).expect("serialize manifest"),
    )
    .expect("ghi manifest.json");
}

#[tokio::test]
async fn he_thong_401_khi_thieu_khoa() {
    let tam = ThuMucTam::tao("401");
    let app = tao_app(tam.path(), &[("WEB2API_ADMIN_KEY", KHOA_QT_GIA)]);

    for (method, uri) in [
        ("GET", "/api/he-thong"),
        ("POST", "/api/he-thong/do-tai-nguyen"),
    ] {
        let (ma, headers, _) = goi(&app, tao_yeu_cau(method, uri, None)).await;
        assert_eq!(ma, StatusCode::UNAUTHORIZED, "{method} {uri}");
        assert_eq!(
            headers.get(header::CACHE_CONTROL).and_then(|v| v.to_str().ok()),
            Some("no-store"),
            "{method} {uri}"
        );
    }
}

#[tokio::test]
async fn he_thong_403_khi_dung_khoa_khach() {
    let tam = ThuMucTam::tao("403");
    ghi_khoa_khach(tam.path(), KHOA_KHACH_GIA);
    let app = tao_app(tam.path(), &[("WEB2API_ADMIN_KEY", KHOA_QT_GIA)]);

    for (method, uri) in [
        ("GET", "/api/he-thong"),
        ("POST", "/api/he-thong/do-tai-nguyen"),
    ] {
        let (ma, headers, body) = goi(&app, tao_yeu_cau(method, uri, Some(KHOA_KHACH_GIA))).await;
        assert_eq!(ma, StatusCode::FORBIDDEN, "{method} {uri}");
        assert_eq!(body["error"]["code"], json!("forbidden"), "{method} {uri}");
        assert_eq!(
            headers.get(header::CACHE_CONTROL).and_then(|v| v.to_str().ok()),
            Some("no-store"),
            "{method} {uri}"
        );
    }
}

#[tokio::test]
async fn he_thong_405_sai_phuong_thuc_kem_allow() {
    let tam = ThuMucTam::tao("405");
    let app = tao_app(tam.path(), &[("WEB2API_ADMIN_KEY", KHOA_QT_GIA)]);

    let (ma, headers, body) =
        goi(&app, tao_yeu_cau("POST", "/api/he-thong", Some(KHOA_QT_GIA))).await;
    assert_eq!(ma, StatusCode::METHOD_NOT_ALLOWED);
    assert_eq!(headers.get(header::ALLOW).and_then(|v| v.to_str().ok()), Some("GET"));
    assert_eq!(
        headers.get(header::CACHE_CONTROL).and_then(|v| v.to_str().ok()),
        Some("no-store")
    );
    assert_eq!(body["error"]["code"], json!("method_not_allowed"));

    let (ma, headers, body) = goi(
        &app,
        tao_yeu_cau("GET", "/api/he-thong/do-tai-nguyen", Some(KHOA_QT_GIA)),
    )
    .await;
    assert_eq!(ma, StatusCode::METHOD_NOT_ALLOWED);
    assert_eq!(headers.get(header::ALLOW).and_then(|v| v.to_str().ok()), Some("POST"));
    assert_eq!(
        headers.get(header::CACHE_CONTROL).and_then(|v| v.to_str().ok()),
        Some("no-store")
    );
    assert_eq!(body["error"]["code"], json!("method_not_allowed"));
}

#[tokio::test]
async fn he_thong_200_khai_bao_va_hinh_dang_json() {
    let tam = ThuMucTam::tao("200-khai-bao");
    let app = tao_app(
        tam.path(),
        &[
            ("WEB2API_ADMIN_KEY", KHOA_QT_GIA),
            ("WEB2API_MAY_RAM_MB", "16384"),
            ("WEB2API_MAY_CPU", "8"),
        ],
    );

    let (ma, headers, body) =
        goi(&app, tao_yeu_cau("GET", "/api/he-thong", Some(KHOA_QT_GIA))).await;
    assert_eq!(ma, StatusCode::OK);
    assert_eq!(
        headers.get(header::CACHE_CONTROL).and_then(|v| v.to_str().ok()),
        Some("no-store")
    );
    assert_eq!(body["phien_ban"], json!(phien_ban()));

    let ram_may = &body["ram"]["may"];
    assert_eq!(ram_may["tong"], json!(16384_u64 * 1024_u64 * 1024_u64));
    assert!(ram_may["trong"].is_null());
    assert_eq!(ram_may["nguon"], json!("khai_bao"));

    let ram_container = body["ram"]["container"]
        .as_object()
        .expect("ram.container phải là object");
    assert!(ram_container.contains_key("gioi_han"));
    assert!(ram_container.contains_key("dang_dung"));

    let cpu = body["cpu"].as_object().expect("cpu phải là object");
    assert_eq!(cpu.get("so_nhan_may"), Some(&json!(8_u64)));
    assert_eq!(cpu.get("nguon"), Some(&json!("khai_bao")));
    assert!(cpu.contains_key("gioi_han_container"));

    let dia = body["dia"].as_object().expect("dia phải là object");
    assert_eq!(
        dia.get("thu_muc"),
        Some(&json!(tam.path().to_string_lossy().into_owned()))
    );
    assert!(dia.contains_key("tong"));
    assert!(dia.contains_key("trong"));
    assert!(dia.contains_key("loi"));
    if dia.get("loi").is_some_and(Value::is_null) {
        assert!(dia.get("tong").is_some_and(Value::is_u64));
        assert!(dia.get("trong").is_some_and(Value::is_u64));
    }

    assert!(body.as_object().is_some_and(|o| o.contains_key("gpu")));
}

#[tokio::test]
async fn he_thong_200_doc_tu_proc_khi_khong_khai_bao() {
    let tam = ThuMucTam::tao("200-proc");
    let app = tao_app(tam.path(), &[("WEB2API_ADMIN_KEY", KHOA_QT_GIA)]);

    let (ma, _, body) = goi(&app, tao_yeu_cau("GET", "/api/he-thong", Some(KHOA_QT_GIA))).await;
    assert_eq!(ma, StatusCode::OK);
    assert_eq!(body["ram"]["may"]["nguon"], json!("doc_tu_proc"));
    assert_eq!(body["cpu"]["nguon"], json!("doc_tu_proc"));
}

#[tokio::test]
async fn do_tai_nguyen_200_va_429_gioi_han_mot_lan_giay() {
    let tam = ThuMucTam::tao("do-tai-nguyen");
    ghi_manifest_module(
        tam.path(),
        &json!({
            "id": "mod-noi-bo",
            "ten": "Module nội bộ",
            "mo_ta": "Kiểm thử đo tài nguyên nội bộ",
            "loai": "ai",
            "giao_thuc": "openai",
            "tien_to": "noi-bo",
            "hang": "A",
            "truong_cau_hinh": [],
            "tai_nguyen": { "mang_ra": [] }
        }),
    );
    ghi_manifest_module(
        tam.path(),
        &json!({
            "id": "mod-phu",
            "ten": "Module dịch vụ phụ",
            "mo_ta": "Kiểm thử đo tài nguyên dịch vụ phụ",
            "loai": "ai",
            "giao_thuc": "openai",
            "tien_to": "phu",
            "hang": "A",
            "truong_cau_hinh": [],
            "dich_vu_phu": ["container-khong-ton-tai-w2a-test"],
            "tai_nguyen": { "mang_ra": [], "gpu": true }
        }),
    );
    fs::write(
        tam.path().join("tu_xa.json"),
        serde_json::to_vec_pretty(&json!({
            "modules": [{
                "id": "mod-tu-xa",
                "ten": "Module từ xa",
                "tien_to": "tu-xa",
                "base_url": "https://example.invalid"
            }]
        }))
        .expect("serialize tu_xa.json"),
    )
    .expect("ghi tu_xa.json");
    fs::write(
        tam.path().join("tai-nguyen.json"),
        serde_json::to_vec_pretty(&json!({
            "chi_phi_nap": { "mod-noi-bo": 12.5 }
        }))
        .expect("serialize tai-nguyen.json"),
    )
    .expect("ghi tai-nguyen.json");

    let app = tao_app(
        tam.path(),
        &[
            ("WEB2API_ADMIN_KEY", KHOA_QT_GIA),
            ("WEB2API_DO_CUA_SO_GIAY", "0.05"),
            ("WEB2API_MAY_RAM_MB", "8192"),
        ],
    );

    let (ma, headers, body) = goi(
        &app,
        tao_yeu_cau("POST", "/api/he-thong/do-tai-nguyen", Some(KHOA_QT_GIA)),
    )
    .await;
    assert_eq!(ma, StatusCode::OK);
    assert_eq!(
        headers.get(header::CACHE_CONTROL).and_then(|v| v.to_str().ok()),
        Some("no-store")
    );

    let luc = body["luc"].as_str().expect("luc phải là chuỗi ISO-8601");
    assert!(luc.contains('T') && luc.ends_with("+00:00"), "luc={luc}");
    let cua_so = body["cua_so_cpu_giay"]
        .as_f64()
        .expect("cua_so_cpu_giay phải là số");
    assert!(cua_so >= 0.01, "cua_so={cua_so}");
    assert_eq!(body["do_chuan"], json!({ "tracemalloc": false }));

    let tong = body["tong"].as_object().expect("tong phải là object");
    assert_eq!(tong.get("ram_may"), Some(&json!(8192.0)));
    assert!(tong.contains_key("ram_loi_mb"));
    assert!(tong.contains_key("cpu_loi_pct"));
    assert!(tong.contains_key("gpu"));
    assert!(tong.contains_key("chua_quy_cho_module_mb"));

    let noi_bo = &body["module"]["mod-noi-bo"];
    assert_eq!(noi_bo["nguon"], json!("chua_do"));
    assert_eq!(noi_bo["rieng"], json!(false));
    assert_eq!(noi_bo["goc"], json!("quet_tham_chieu"));
    assert!(noi_bo["ram_mb"].is_null());
    assert!(noi_bo["cpu_pct"].is_null());
    assert_eq!(noi_bo["nap_mb"], json!(12.5));

    let phu = &body["module"]["mod-phu"];
    assert_eq!(phu["nguon"], json!("chua_do"));
    assert_eq!(phu["rieng"], json!(true));
    assert_eq!(phu["goc"], json!("cgroup"));
    assert!(phu["ram_mb"].is_null());
    assert!(phu["cpu_pct"].is_null());
    if body["tong"]["gpu"].is_null() {
        assert_eq!(phu["gpu"], json!("cần GPU, máy này không có"));
    }

    let tu_xa = &body["module"]["mod-tu-xa"];
    assert_eq!(tu_xa["nguon"], json!("chua_do"));
    assert_eq!(tu_xa["rieng"], json!(true));
    assert_eq!(tu_xa["goc"], json!("cgroup"));
    assert!(tu_xa["ram_mb"].is_null());
    assert!(tu_xa["cpu_pct"].is_null());

    // Gọi lại ngay (< 1 giây) -> 429 + Retry-After: 1 + Cache-Control: no-store
    let (ma_429, headers_429, body_429) = goi(
        &app,
        tao_yeu_cau("POST", "/api/he-thong/do-tai-nguyen", Some(KHOA_QT_GIA)),
    )
    .await;
    assert_eq!(ma_429, StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(
        headers_429.get(header::RETRY_AFTER).and_then(|v| v.to_str().ok()),
        Some("1")
    );
    assert_eq!(
        headers_429.get(header::CACHE_CONTROL).and_then(|v| v.to_str().ok()),
        Some("no-store")
    );
    assert_eq!(body_429, json!({ "loi": LOI_DO_QUA_DAY }));
}
