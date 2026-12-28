#![forbid(unsafe_code)]

use std::fs;
use std::net::{Ipv4Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use axum::Router;
use axum::body::{Body, to_bytes};
use axum::extract::ConnectInfo;
use axum::http::{HeaderMap, Request, StatusCode, header};
use may_chu::{AppState, api_danh_tinh, cau_hinh::CauHinh, kho_web::bam_sha256};
use serde_json::{Value, json};
use tower::ServiceExt;

const KHOA_QT_GIA: &str = "AIzaSyKIEMNGHIEM-000000000000000000009";
const KHOA_KHACH_GIA: &str = "khoa-khach-gia-danh-tinh-001";
const HO_SO_MAU: &str = "0123456789abcdef0123456789abcdef";

const TAT_CA_TUYEN: &[(&str, &str)] = &[
    ("GET", "/api/danh-tinh"),
    ("POST", "/api/danh-tinh"),
    ("GET", "/api/danh-tinh/chua-gan?module_id=mod-a"),
    ("POST", "/api/danh-tinh/tao-va-gan"),
    ("POST", "/api/danh-tinh/go-theo-module"),
    ("POST", "/api/danh-tinh/nhan-ho-so"),
    ("GET", "/api/danh-tinh/dt-0000000000000000"),
    ("DELETE", "/api/danh-tinh/dt-0000000000000000"),
    ("POST", "/api/danh-tinh/dt-0000000000000000/gan"),
    ("POST", "/api/danh-tinh/dt-0000000000000000/go"),
];

fn goc_kho() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap()
}

static KHOA_TM: std::sync::Mutex<()> = std::sync::Mutex::new(());

struct ThuMucTam(PathBuf);

impl ThuMucTam {
    fn tao() -> Self {
        let _g = KHOA_TM.lock().unwrap_or_else(|e| e.into_inner());
        static DEM: AtomicU64 = AtomicU64::new(0);
        let so = DEM.fetch_add(1, Ordering::Relaxed);
        let p = goc_kho()
            .join(".pytest-tmp-rust-danh-tinh")
            .join(format!("{}-{so}", std::process::id()));
        fs::create_dir_all(&p).unwrap();
        Self(p)
    }
}

impl Drop for ThuMucTam {
    fn drop(&mut self) {
        let _g = KHOA_TM.lock().unwrap_or_else(|e| e.into_inner());
        let _ = fs::remove_dir_all(&self.0);
        let _ = fs::remove_dir(goc_kho().join(".pytest-tmp-rust-danh-tinh"));
    }
}

fn tao_app(du_lieu: &Path, tuy_chon: &[(&str, &str)]) -> Router {
    let cau_hinh = CauHinh::tu_tra_cuu(|ten| {
        if ten == "WEB2API_DATA" {
            return Some(du_lieu.to_string_lossy().into_owned());
        }
        tuy_chon
            .iter()
            .find(|(bien, _)| *bien == ten)
            .map(|(_, v)| (*v).to_owned())
    });
    let state = AppState::moi(cau_hinh).unwrap();
    api_danh_tinh::tao_router().with_state(state)
}

fn cai_module_gia(du_lieu: &Path, id: &str, tien_to: &str) {
    let tm = du_lieu.join("modules").join(id);
    fs::create_dir_all(&tm).unwrap();
    let manifest = json!({
        "id": id,
        "ten": id,
        "tien_to": tien_to,
        "cung_cap": ["chat"],
    });
    fs::write(tm.join("manifest.json"), manifest.to_string()).unwrap();
}

fn ghi_khoa_khach_gia(du_lieu: &Path) {
    let bam = bam_sha256(KHOA_KHACH_GIA.as_bytes());
    let noi_dung = json!({
        "khoa": [{
            "id": "kk_test01",
            "nhan": "Khoa khach test",
            "bat": true,
            "pham_vi": ["chat"],
            "bam": bam,
            "so_luot": 0,
        }]
    });
    fs::write(du_lieu.join("khoa_khach.json"), noi_dung.to_string()).unwrap();
}

fn ghi_tep_kho_tho(du_lieu: &Path, raw: &[u8]) {
    let tm = du_lieu.join("bi_mat");
    fs::create_dir_all(&tm).unwrap();
    fs::write(tm.join("danh_tinh.json"), raw).unwrap();
}

fn yeu_cau(phuong_thuc: &str, duong: &str) -> axum::http::request::Builder {
    Request::builder()
        .method(phuong_thuc)
        .uri(duong)
        .header(header::HOST, "testserver")
        .extension(ConnectInfo(SocketAddr::from((Ipv4Addr::LOCALHOST, 12345))))
}

async fn goi(
    app: &Router,
    yc: axum::http::request::Builder,
    than: Option<Value>,
) -> (StatusCode, HeaderMap, Value) {
    let request = match than {
        Some(v) => yc
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(v.to_string()))
            .unwrap(),
        None => yc.body(Body::empty()).unwrap(),
    };
    let resp = app.clone().oneshot(request).await.unwrap();
    let (dau, than_resp) = resp.into_parts();
    let bytes = to_bytes(than_resp, 1024_usize * 1024_usize).await.unwrap();
    let json = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    (dau.status, dau.headers, json)
}

async fn goi_qt(
    app: &Router,
    phuong_thuc: &str,
    duong: &str,
    than: Option<Value>,
) -> (StatusCode, HeaderMap, Value) {
    goi(
        app,
        yeu_cau(phuong_thuc, duong)
            .header(header::AUTHORIZATION, format!("Bearer {KHOA_QT_GIA}")),
        than,
    )
    .await
}

fn kiem_no_store(headers: &HeaderMap, nhan: &str) {
    assert_eq!(
        headers.get(header::CACHE_CONTROL).and_then(|v| v.to_str().ok()),
        Some("no-store"),
        "{nhan} thiếu Cache-Control: no-store"
    );
}

#[tokio::test]
async fn xac_thuc_401_403_va_no_store_tren_moi_tuyen() {
    let tam = ThuMucTam::tao();
    cai_module_gia(&tam.0, "mod-a", "moda");
    ghi_khoa_khach_gia(&tam.0);
    let app = tao_app(&tam.0, &[("WEB2API_ADMIN_KEY", KHOA_QT_GIA)]);

    for &(pp, duong) in TAT_CA_TUYEN {
        let than = matches!(pp, "POST").then(|| json!({}));
        let (ma, dau, _) = goi(&app, yeu_cau(pp, duong), than.clone()).await;
        assert_eq!(ma, StatusCode::UNAUTHORIZED, "thiếu khoá {pp} {duong}");
        kiem_no_store(&dau, &format!("401 {pp} {duong}"));

        let (ma, dau, _) = goi(
            &app,
            yeu_cau(pp, duong).header(header::AUTHORIZATION, format!("Bearer {KHOA_KHACH_GIA}")),
            than,
        )
        .await;
        assert_eq!(ma, StatusCode::FORBIDDEN, "khoá khách {pp} {duong}");
        kiem_no_store(&dau, &format!("403 {pp} {duong}"));
    }
}

#[tokio::test]
async fn vong_doi_crud_gan_go_va_xoa_day_du() {
    let tam = ThuMucTam::tao();
    cai_module_gia(&tam.0, "mod-a", "moda");
    cai_module_gia(&tam.0, "mod-b", "modb");
    let app = tao_app(&tam.0, &[("WEB2API_ADMIN_KEY", KHOA_QT_GIA)]);

    // Ban đầu rỗng.
    let (ma, dau, j) = goi_qt(&app, "GET", "/api/danh-tinh", None).await;
    assert_eq!(ma, StatusCode::OK);
    kiem_no_store(&dau, "GET danh-tinh rỗng");
    assert_eq!(j, json!({ "danh_tinh": [] }));

    // Lỗi kiểm dữ liệu đầu vào.
    let (ma, dau, j) = goi_qt(&app, "POST", "/api/danh-tinh", Some(json!({ "email": "sai" }))).await;
    assert_eq!(ma, StatusCode::BAD_REQUEST);
    kiem_no_store(&dau, "POST invalid_email");
    assert_eq!(j["error"]["code"], "invalid_email");

    let (ma, _, j) = goi_qt(
        &app,
        "POST",
        "/api/danh-tinh",
        Some(json!({ "email": "a@example.invalid", "nhan": "bad\x01label" })),
    )
    .await;
    assert_eq!(ma, StatusCode::BAD_REQUEST);
    assert_eq!(j["error"]["code"], "invalid_value");

    // Tạo mới: chuẩn hoá email, id xác định, đúng 8 trường công khai.
    let email_chuan = "alice@example.invalid";
    let id_mong_doi = format!("dt-{}", &bam_sha256(email_chuan.as_bytes())[..16]);
    let (ma, dau, j) = goi_qt(
        &app,
        "POST",
        "/api/danh-tinh",
        Some(json!({ "email": "  Alice@Example.INVALID  ", "nhan": "  Chính  " })),
    )
    .await;
    assert_eq!(ma, StatusCode::CREATED);
    kiem_no_store(&dau, "POST tao");
    let dt = &j["danh_tinh"];
    assert_eq!(dt.as_object().unwrap().len(), 8);
    assert_eq!(dt["id"], id_mong_doi);
    assert_eq!(dt["email"], email_chuan);
    assert_eq!(dt["nhan"], "Chính");
    assert!(dt["ngay_tao"].as_str().is_some_and(|s| s.ends_with("+00:00")));
    assert_eq!(dt["gan"], json!([]));
    assert_eq!(dt["trang_thai_dang_nhap"], "chua_dang_nhap");
    assert_eq!(dt["ho_so_trinh_duyet"], "");
    assert_eq!(dt["ho_so_do_nhan"], false);

    // Trùng email khác hoa/thường → 400 email_ton_tai.
    let (ma, dau, j) = goi_qt(
        &app,
        "POST",
        "/api/danh-tinh",
        Some(json!({ "email": "ALICE@example.invalid" })),
    )
    .await;
    assert_eq!(ma, StatusCode::BAD_REQUEST);
    kiem_no_store(&dau, "POST email_ton_tai");
    assert_eq!(j["error"]["code"], "email_ton_tai");

    // GET một bản ghi & 404.
    let (ma, _, j) = goi_qt(&app, "GET", &format!("/api/danh-tinh/{id_mong_doi}"), None).await;
    assert_eq!(ma, StatusCode::OK);
    assert_eq!(j["danh_tinh"]["id"], id_mong_doi);

    let (ma, dau, j) = goi_qt(&app, "GET", "/api/danh-tinh/dt-khongtontai", None).await;
    assert_eq!(ma, StatusCode::NOT_FOUND);
    kiem_no_store(&dau, "GET 404");
    assert_eq!(j["error"]["code"], "danh_tinh_khong_co");

    // GAN: kiểm module_id chưa strip, kiểm module đã cài trước khi tìm danh tính.
    let (ma, _, j) = goi_qt(
        &app,
        "POST",
        &format!("/api/danh-tinh/{id_mong_doi}/gan"),
        Some(json!({ "module_id": " mod-a " })),
    )
    .await;
    assert_eq!(ma, StatusCode::BAD_REQUEST);
    assert_eq!(j["error"]["code"], "invalid_value");

    let (ma, _, j) = goi_qt(
        &app,
        "POST",
        "/api/danh-tinh/dt-khongtontai/gan",
        Some(json!({ "module_id": "chua-cai" })),
    )
    .await;
    assert_eq!(ma, StatusCode::NOT_FOUND);
    assert_eq!(j["error"]["code"], "module_chua_cai");

    let (ma, _, j) = goi_qt(
        &app,
        "POST",
        "/api/danh-tinh/dt-khongtontai/gan",
        Some(json!({ "module_id": "mod-a" })),
    )
    .await;
    assert_eq!(ma, StatusCode::NOT_FOUND);
    assert_eq!(j["error"]["code"], "danh_tinh_khong_co");

    // Gắn mod-b rồi mod-a (kiểm sắp xếp) và gắn lặp luỹ đẳng.
    let (ma, _, j) = goi_qt(
        &app,
        "POST",
        &format!("/api/danh-tinh/{id_mong_doi}/gan"),
        Some(json!({ "module_id": "mod-b" })),
    )
    .await;
    assert_eq!(ma, StatusCode::OK);
    assert_eq!(j["danh_tinh"]["gan"], json!(["mod-b"]));

    let (ma, _, j) = goi_qt(
        &app,
        "POST",
        &format!("/api/danh-tinh/{id_mong_doi}/gan"),
        Some(json!({ "module_id": "mod-a" })),
    )
    .await;
    assert_eq!(ma, StatusCode::OK);
    assert_eq!(j["danh_tinh"]["gan"], json!(["mod-a", "mod-b"]));

    let (ma, _, j) = goi_qt(
        &app,
        "POST",
        &format!("/api/danh-tinh/{id_mong_doi}/gan"),
        Some(json!({ "module_id": "mod-a" })),
    )
    .await;
    assert_eq!(ma, StatusCode::OK);
    assert_eq!(j["danh_tinh"]["gan"], json!(["mod-a", "mod-b"]));

    // Xoá khi còn gắn → 409 con_tai_khoan liệt kê module đã sắp xếp.
    let (ma, dau, j) = goi_qt(&app, "DELETE", &format!("/api/danh-tinh/{id_mong_doi}"), None).await;
    assert_eq!(ma, StatusCode::CONFLICT);
    kiem_no_store(&dau, "DELETE 409");
    assert_eq!(j["error"]["code"], "con_tai_khoan");
    assert!(j["error"]["message"].as_str().unwrap().contains("mod-a, mod-b"));

    // Gỡ một module chưa gắn → 404 khong_gan (không cần module đã cài).
    let (ma, _, j) = goi_qt(
        &app,
        "POST",
        &format!("/api/danh-tinh/{id_mong_doi}/go"),
        Some(json!({ "module_id": "chua-cai" })),
    )
    .await;
    assert_eq!(ma, StatusCode::NOT_FOUND);
    assert_eq!(j["error"]["code"], "khong_gan");

    // Gỡ mod-a và mod-b rồi xoá thành công.
    for m in ["mod-a", "mod-b"] {
        let (ma, _, _) = goi_qt(
            &app,
            "POST",
            &format!("/api/danh-tinh/{id_mong_doi}/go"),
            Some(json!({ "module_id": m })),
        )
        .await;
        assert_eq!(ma, StatusCode::OK);
    }

    let (ma, dau, j) = goi_qt(&app, "DELETE", &format!("/api/danh-tinh/{id_mong_doi}"), None).await;
    assert_eq!(ma, StatusCode::OK);
    kiem_no_store(&dau, "DELETE ok");
    assert_eq!(j, json!({ "ok": true }));
}

#[tokio::test]
async fn tao_va_gan_chua_gan_va_go_theo_module() {
    let tam = ThuMucTam::tao();
    cai_module_gia(&tam.0, "mod-a", "moda");
    cai_module_gia(&tam.0, "mod-b", "modb");
    let app = tao_app(&tam.0, &[("WEB2API_ADMIN_KEY", KHOA_QT_GIA)]);

    // chua-gan: thiếu module_id → 422 JSON, sai khuôn → 400, chưa cài → 404.
    let (ma, dau, j) = goi_qt(&app, "GET", "/api/danh-tinh/chua-gan", None).await;
    assert_eq!(ma, StatusCode::UNPROCESSABLE_ENTITY);
    kiem_no_store(&dau, "chua-gan 422");
    assert_eq!(j["error"]["code"], "invalid_value");

    let (ma, _, j) = goi_qt(&app, "GET", "/api/danh-tinh/chua-gan?module_id=", None).await;
    assert_eq!(ma, StatusCode::BAD_REQUEST);
    assert_eq!(j["error"]["code"], "invalid_value");

    let (ma, _, j) = goi_qt(&app, "GET", "/api/danh-tinh/chua-gan?module_id=khong-co", None).await;
    assert_eq!(ma, StatusCode::NOT_FOUND);
    assert_eq!(j["error"]["code"], "module_chua_cai");

    // tao-va-gan mới → 201 da_co_san: false.
    let (ma, _, j) = goi_qt(
        &app,
        "POST",
        "/api/danh-tinh/tao-va-gan",
        Some(json!({ "email": "bob@example.invalid", "nhan": "Gốc", "module_id": "mod-a" })),
    )
    .await;
    assert_eq!(ma, StatusCode::CREATED);
    assert_eq!(j["da_co_san"], false);
    assert_eq!(j["danh_tinh"]["gan"], json!(["mod-a"]));

    // tao-va-gan email đã tồn tại vẫn kiểm nhan.
    let (ma, _, j) = goi_qt(
        &app,
        "POST",
        "/api/danh-tinh/tao-va-gan",
        Some(json!({ "email": "bob@example.invalid", "nhan": "bad\nnhan", "module_id": "mod-b" })),
    )
    .await;
    assert_eq!(ma, StatusCode::BAD_REQUEST);
    assert_eq!(j["error"]["code"], "invalid_value");

    // tao-va-gan email đã tồn tại → 200 da_co_san: true, không ghi đè nhan.
    let (ma, _, j) = goi_qt(
        &app,
        "POST",
        "/api/danh-tinh/tao-va-gan",
        Some(json!({ "email": "BOB@example.invalid", "nhan": "Mới", "module_id": "mod-b" })),
    )
    .await;
    assert_eq!(ma, StatusCode::OK);
    assert_eq!(j["da_co_san"], true);
    assert_eq!(j["danh_tinh"]["nhan"], "Gốc");
    assert_eq!(j["danh_tinh"]["gan"], json!(["mod-a", "mod-b"]));

    // Thêm một danh tính thứ hai chỉ gắn mod-b.
    let (ma, _, _) = goi_qt(
        &app,
        "POST",
        "/api/danh-tinh/tao-va-gan",
        Some(json!({ "email": "carol@example.invalid", "module_id": "mod-b" })),
    )
    .await;
    assert_eq!(ma, StatusCode::CREATED);

    // chua-gan có khoảng trắng được strip và lọc đúng.
    let (ma, _, j) = goi_qt(&app, "GET", "/api/danh-tinh/chua-gan?module_id=%20mod-a%20", None).await;
    assert_eq!(ma, StatusCode::OK);
    assert_eq!(j["module_id"], "mod-a");
    let ds = j["danh_tinh"].as_array().unwrap();
    assert_eq!(ds.len(), 1);
    assert_eq!(ds[0]["email"], "carol@example.invalid");

    // Xoá manifest mod-b để kiểm go-theo-module KHÔNG yêu cầu module đã cài.
    fs::remove_dir_all(tam.0.join("modules").join("mod-b")).unwrap();
    let (ma, _, j) = goi_qt(
        &app,
        "POST",
        "/api/danh-tinh/go-theo-module",
        Some(json!({ "module_id": "mod-b" })),
    )
    .await;
    assert_eq!(ma, StatusCode::OK);
    assert_eq!(j, json!({ "ok": true, "da_go": 2 }));

    let (ma, _, j) = goi_qt(
        &app,
        "POST",
        "/api/danh-tinh/go-theo-module",
        Some(json!({ "module_id": "mod-b" })),
    )
    .await;
    assert_eq!(ma, StatusCode::OK);
    assert_eq!(j, json!({ "ok": true, "da_go": 0 }));
}

#[tokio::test]
async fn nhan_ho_so_kiem_tham_so_va_tra_503() {
    let tam = ThuMucTam::tao();
    let app = tao_app(&tam.0, &[("WEB2API_ADMIN_KEY", KHOA_QT_GIA)]);

    let co_khoang_trang = format!(" {HO_SO_MAU} ");
    for ho_so_sai in ["abc", "0123456789ABCDEF", co_khoang_trang.as_str()] {
        let (ma, dau, j) = goi_qt(
            &app,
            "POST",
            "/api/danh-tinh/nhan-ho-so",
            Some(json!({ "ho_so": ho_so_sai, "email": "a@example.invalid" })),
        )
        .await;
        assert_eq!(ma, StatusCode::BAD_REQUEST, "ho_so={ho_so_sai}");
        kiem_no_store(&dau, "nhan-ho-so 400");
        assert_eq!(j["error"]["code"], "invalid_value");
    }

    let (ma, _, j) = goi_qt(
        &app,
        "POST",
        "/api/danh-tinh/nhan-ho-so",
        Some(json!({ "ho_so": HO_SO_MAU, "email": "sai" })),
    )
    .await;
    assert_eq!(ma, StatusCode::BAD_REQUEST);
    assert_eq!(j["error"]["code"], "invalid_email");

    let (ma, dau, j) = goi_qt(
        &app,
        "POST",
        "/api/danh-tinh/nhan-ho-so",
        Some(json!({ "ho_so": HO_SO_MAU, "email": "a@example.invalid", "nhan": "WS" })),
    )
    .await;
    assert_eq!(ma, StatusCode::SERVICE_UNAVAILABLE);
    kiem_no_store(&dau, "nhan-ho-so 503");
    assert_eq!(j["error"]["type"], "api_error");
    assert_eq!(j["error"]["code"], "chua_co_trinh_duyet");
}

#[tokio::test]
async fn xoa_danh_tinh_co_ho_so_tra_canh_bao_dung() {
    let tam = ThuMucTam::tao();
    let app = tao_app(&tam.0, &[("WEB2API_ADMIN_KEY", KHOA_QT_GIA)]);
    let du_lieu = json!({
        "danh_tinh": [
            {
                "id": "dt-nhan",
                "email": "nhan@example.invalid",
                "nhan": "",
                "gan": [],
                "trang_thai_dang_nhap": "dang_nhap",
                "ho_so_trinh_duyet": HO_SO_MAU,
                "ho_so_do_nhan": true,
            },
            {
                "id": "dt-tudangnhap",
                "email": "tu@example.invalid",
                "nhan": "",
                "gan": [],
                "trang_thai_dang_nhap": "dang_nhap",
                "ho_so_trinh_duyet": HO_SO_MAU,
                "ho_so_do_nhan": false,
            }
        ]
    });
    ghi_tep_kho_tho(&tam.0, du_lieu.to_string().as_bytes());

    let (ma, _, j) = goi_qt(&app, "DELETE", "/api/danh-tinh/dt-nhan", None).await;
    assert_eq!(ma, StatusCode::OK);
    assert_eq!(j["ok"], true);
    assert!(j["canh_bao"].as_str().unwrap().contains("chỉ gỡ gắn"));
    assert!(j["canh_bao"].as_str().unwrap().contains("GIỮ NGUYÊN"));

    let (ma, _, j) = goi_qt(&app, "DELETE", "/api/danh-tinh/dt-tudangnhap", None).await;
    assert_eq!(ma, StatusCode::OK);
    assert_eq!(j["ok"], true);
    assert!(j["canh_bao"].as_str().unwrap().contains("đóng hồ sơ trình duyệt"));
    assert!(j["canh_bao"].as_str().unwrap().contains("đăng xuất"));
}

#[tokio::test]
async fn xoa_khi_thieu_trinh_duyet_bao_chua_dong_va_giu_ma_ho_so() {
    let tam = ThuMucTam::tao();
    let app = tao_app(&tam.0, &[("WEB2API_ADMIN_KEY", KHOA_QT_GIA)]);
    let du_lieu = json!({
        "danh_tinh": [{
            "id": "dt-thu",
            "email": "tu@example.invalid",
            "nhan": "",
            "gan": [],
            "trang_thai_dang_nhap": "dang_nhap",
            "ho_so_trinh_duyet": HO_SO_MAU,
            "ho_so_do_nhan": false,
        }]
    });
    ghi_tep_kho_tho(&tam.0, du_lieu.to_string().as_bytes());

    let (ma, _, j) = goi_qt(&app, "DELETE", "/api/danh-tinh/dt-thu", None).await;
    assert_eq!(ma, StatusCode::OK);
    assert_eq!(j["ok"], true);
    assert_eq!(j["da_dong_ho_so"], false);
    assert_eq!(j["ho_so"], HO_SO_MAU);
    assert!(j["canh_bao"].as_str().unwrap().contains("chưa đóng hồ sơ trình duyệt"));
    let (ma, _, j) = goi_qt(&app, "GET", "/api/danh-tinh", None).await;
    assert_eq!(ma, StatusCode::OK);
    assert_eq!(j["danh_tinh"], json!([]));
}

#[tokio::test]
async fn ma_hoa_w2a1_va_fail_closed_503() {
    let tam = ThuMucTam::tao();
    let chinh = (0_u8..32).map(|b| format!("{b:02x}")).collect::<String>();
    let app = tao_app(
        &tam.0,
        &[("WEB2API_ADMIN_KEY", KHOA_QT_GIA), ("WEB2API_KHOA_CHINH", &chinh)],
    );

    let (ma, _, j) = goi_qt(
        &app,
        "POST",
        "/api/danh-tinh",
        Some(json!({ "email": "bi-mat@example.invalid", "nhan": "Riêng" })),
    )
    .await;
    assert_eq!(ma, StatusCode::CREATED);
    assert_eq!(j["danh_tinh"]["email"], "bi-mat@example.invalid");

    // Tệp trên đĩa phải bắt đầu bằng W2A1 và không chứa email bản rõ.
    let raw = fs::read(tam.0.join("bi_mat/danh_tinh.json")).unwrap();
    assert!(raw.starts_with(b"W2A1"));
    assert!(!String::from_utf8_lossy(&raw).contains("bi-mat@example.invalid"));

    // Đọc lại bằng cùng khoá chính → thành công.
    let (ma, _, j) = goi_qt(&app, "GET", "/api/danh-tinh", None).await;
    assert_eq!(ma, StatusCode::OK);
    assert_eq!(j["danh_tinh"].as_array().unwrap().len(), 1);

    // Đổi khoá chính sai → 503 identity_store_unreadable.
    let sai = (1_u8..=32).map(|b| format!("{b:02x}")).collect::<String>();
    let app_sai = tao_app(
        &tam.0,
        &[("WEB2API_ADMIN_KEY", KHOA_QT_GIA), ("WEB2API_KHOA_CHINH", &sai)],
    );
    let (ma, dau, j) = goi_qt(&app_sai, "GET", "/api/danh-tinh", None).await;
    assert_eq!(ma, StatusCode::SERVICE_UNAVAILABLE);
    kiem_no_store(&dau, "503 sai khoá");
    assert_eq!(j["error"]["type"], "server_error");
    assert_eq!(j["error"]["code"], "identity_store_unreadable");

    // Bản rõ khi đã đặt khoá chính → từ chối 503.
    ghi_tep_kho_tho(&tam.0, br#"{"danh_tinh":[]}"#);
    let (ma, _, j) = goi_qt(&app, "GET", "/api/danh-tinh", None).await;
    assert_eq!(ma, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(j["error"]["code"], "identity_store_unreadable");

    // Không đặt khoá chính: kiểm đối tượng rỗng {} → [], và schema hỏng → 503.
    let app_ro = tao_app(&tam.0, &[("WEB2API_ADMIN_KEY", KHOA_QT_GIA)]);
    ghi_tep_kho_tho(&tam.0, b"{}");
    let (ma, _, j) = goi_qt(&app_ro, "GET", "/api/danh-tinh", None).await;
    assert_eq!(ma, StatusCode::OK);
    assert_eq!(j, json!({ "danh_tinh": [] }));

    for hong in [
        &b"{not-json"[..],
        &b"[]"[..],
        &br#"{"khac": 1}"#[..],
        &br#"{"danh_tinh": "sai"}"#[..],
        &br#"{"danh_tinh": [{}]}"#[..],
        &br#"{"danh_tinh": [{"id": 123}]}"#[..],
    ] {
        ghi_tep_kho_tho(&tam.0, hong);
        let (ma, dau, j) = goi_qt(&app_ro, "GET", "/api/danh-tinh", None).await;
        assert_eq!(ma, StatusCode::SERVICE_UNAVAILABLE);
        kiem_no_store(&dau, "503 schema hỏng");
        assert_eq!(j["error"]["type"], "server_error");
        assert_eq!(j["error"]["code"], "identity_store_unreadable");
    }

    // Ghi khi kho đang hỏng cũng bị khoá 503, không ghi đè tệp.
    let (ma, _, j) = goi_qt(
        &app_ro,
        "POST",
        "/api/danh-tinh",
        Some(json!({ "email": "moi@example.invalid" })),
    )
    .await;
    assert_eq!(ma, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(j["error"]["code"], "identity_store_unreadable");
}
