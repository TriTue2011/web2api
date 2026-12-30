#![forbid(unsafe_code)]

use std::fmt::Write as _;
use std::fs;
use std::net::{Ipv4Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use axum::Router;
use axum::body::{Body, to_bytes};
use axum::extract::ConnectInfo;
use axum::http::{HeaderMap, Request, StatusCode, header};
use may_chu::AppState;
use may_chu::cau_hinh::CauHinh;
use may_chu::crypto::{
    BoGiaiMaKhoa, BoGiaiMaW2a1, TIEN_TO_MA_HOA, bam_sha256, ma_hoa_goi_w2a1, tach_goi_w2a1,
};
use may_chu::tao_router;
use may_chu::thoi_gian::{ghi_iso_utc_secs, parse_iso_utc_secs, unix_now_secs};
use serde_json::{Value, json};
use tower::ServiceExt;

const KHOA_QT_GIA: &str = "AIzaSyKIEMNGHIEM-000000000000000000009";
const MK_ADMIN: &str = "MatKhauAdminMau-2026";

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
            .join(".pytest-tmp-rust-khoa-phien")
            .join(format!("{}-{so}", std::process::id()));
        fs::create_dir_all(&p).unwrap();
        Self(p)
    }
}

impl Drop for ThuMucTam {
    fn drop(&mut self) {
        let _g = KHOA_TM.lock().unwrap_or_else(|e| e.into_inner());
        let _ = fs::remove_dir_all(&self.0);
        let _ = fs::remove_dir(goc_kho().join(".pytest-tmp-rust-khoa-phien"));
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
    tao_router(AppState::moi(cau_hinh).unwrap())
}

fn khoa_chinh_mau() -> ([u8; 32], String) {
    let mut bytes = [0_u8; 32];
    let mut hex = String::with_capacity(64);
    for (i, slot) in bytes.iter_mut().enumerate() {
        let b = u8::try_from(i).unwrap();
        *slot = b;
        let _ = write!(hex, "{b:02x}");
    }
    (bytes, hex)
}

fn yeu_cau(phuong_thuc: &str, duong: &str) -> axum::http::request::Builder {
    Request::builder()
        .method(phuong_thuc)
        .uri(duong)
        .header(header::HOST, "testserver")
        .extension(ConnectInfo(SocketAddr::from((Ipv4Addr::LOCALHOST, 12345))))
}

fn voi_bearer(yc: axum::http::request::Builder, khoa: &str) -> axum::http::request::Builder {
    yc.header(header::AUTHORIZATION, format!("Bearer {khoa}"))
}

async fn goi(
    app: &Router,
    yc: axum::http::request::Builder,
    than: Value,
) -> (StatusCode, HeaderMap, Value) {
    let request = yc
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(than.to_string()))
        .unwrap();
    ket_qua(app, request).await
}

async fn goi_rong(app: &Router, yc: axum::http::request::Builder) -> (StatusCode, HeaderMap, Value) {
    let request = yc.body(Body::empty()).unwrap();
    ket_qua(app, request).await
}

async fn goi_tho(
    app: &Router,
    yc: axum::http::request::Builder,
    than: &'static str,
) -> (StatusCode, HeaderMap, Value) {
    let request = yc
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(than))
        .unwrap();
    ket_qua(app, request).await
}

async fn ket_qua(app: &Router, yc: Request<Body>) -> (StatusCode, HeaderMap, Value) {
    let r = app.clone().oneshot(yc).await.unwrap();
    let (dau, than) = r.into_parts();
    let bytes = to_bytes(than, 1024 * 1024).await.unwrap();
    let json = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    (dau.status, dau.headers, json)
}

fn kiem_no_store(dau: &HeaderMap, ngu_canh: &str) {
    assert_eq!(
        dau.get(header::CACHE_CONTROL).and_then(|v| v.to_str().ok()),
        Some("no-store"),
        "thiếu Cache-Control: no-store cho {ngu_canh}"
    );
}

fn ghi_tep_phien_w2a1(data_dir: &Path, khoa: &[u8; 32], module: &str, tk: &str, val: &Value) -> PathBuf {
    let rel = format!("bi_mat/phien/{module}/{tk}.json");
    let p = data_dir.join(&rel);
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    let raw = serde_json::to_vec_pretty(val).unwrap();
    let ct = ma_hoa_goi_w2a1(khoa, &raw, rel.as_bytes()).unwrap();
    fs::write(&p, ct).unwrap();
    p
}

fn doc_tep_phien_w2a1(data_dir: &Path, khoa: &[u8; 32], module: &str, tk: &str) -> (Vec<u8>, Value) {
    let rel = format!("bi_mat/phien/{module}/{tk}.json");
    let p = data_dir.join(&rel);
    let raw = fs::read(&p).unwrap();
    let (nonce, ban_ma) = tach_goi_w2a1(&raw).unwrap();
    let pt = BoGiaiMaW2a1
        .giai_ma(khoa, nonce, ban_ma, rel.as_bytes())
        .unwrap();
    let val: Value = serde_json::from_slice(&pt).unwrap();
    (raw, val)
}

const TAT_CA_TUYEN: &[(&str, &str)] = &[
    ("GET", "/api/khoa-khach"),
    ("POST", "/api/khoa-khach"),
    ("PATCH", "/api/khoa-khach"),
    ("PATCH", "/api/khoa-khach/kk_000000000000"),
    ("DELETE", "/api/khoa-khach/kk_000000000000"),
    ("POST", "/api/khoa-khach/kk_000000000000/xoay"),
    ("GET", "/api/phien"),
    ("DELETE", "/api/phien/mod-a/tk-1"),
    ("POST", "/api/phien/mod-a/tk-1/kiem"),
    ("GET", "/api/ma-xac-minh/hop-thu"),
];

#[tokio::test]
async fn moi_tuyen_tra_401_khi_thieu_xac_thuc_va_no_store() {
    let tam = ThuMucTam::tao();
    let app = tao_app(&tam.0, &[("WEB2API_ADMIN_KEY", KHOA_QT_GIA)]);
    for &(pp, duong) in TAT_CA_TUYEN {
        let (ma, dau, _) = goi(&app, yeu_cau(pp, duong), json!({})).await;
        assert_eq!(ma, StatusCode::UNAUTHORIZED, "{pp} {duong}");
        kiem_no_store(&dau, &format!("{pp} {duong} (401)"));
    }
}

#[tokio::test]
async fn khoa_khach_bi_chan_403_tren_ca_10_tuyen() {
    let tam = ThuMucTam::tao();
    let app = tao_app(&tam.0, &[("WEB2API_ADMIN_KEY", KHOA_QT_GIA)]);

    let (ma, dau, j_tao) = goi(
        &app,
        voi_bearer(yeu_cau("POST", "/api/khoa-khach"), KHOA_QT_GIA),
        json!({ "nhan": "Khoá test toàn quyền", "pham_vi": ["*"] }),
    )
    .await;
    assert_eq!(ma, StatusCode::OK);
    kiem_no_store(&dau, "POST /api/khoa-khach");
    let khoa_khach = j_tao["khoa"]["khoa"].as_str().unwrap();

    for &(pp, duong) in TAT_CA_TUYEN {
        let (ma, dau, _) = goi(&app, voi_bearer(yeu_cau(pp, duong), khoa_khach), json!({})).await;
        assert_eq!(ma, StatusCode::FORBIDDEN, "{pp} {duong}");
        kiem_no_store(&dau, &format!("{pp} {duong} (403)"));
    }
}

#[tokio::test]
async fn sua_khoa_khach_nhan_rong_xoa_nhan_cu() {
    let tam = ThuMucTam::tao();
    let app = tao_app(&tam.0, &[("WEB2API_ADMIN_KEY", KHOA_QT_GIA)]);

    let (ma, _, j_tao) = goi(
        &app,
        voi_bearer(yeu_cau("POST", "/api/khoa-khach"), KHOA_QT_GIA),
        json!({ "nhan": "Nhãn mẫu" }),
    )
    .await;
    assert_eq!(ma, StatusCode::OK);
    let id = j_tao["khoa"]["id"].as_str().unwrap();

    let (ma, dau, j_sua) = goi(
        &app,
        voi_bearer(yeu_cau("PATCH", &format!("/api/khoa-khach/{id}")), KHOA_QT_GIA),
        json!({ "nhan": "" }),
    )
    .await;
    assert_eq!(ma, StatusCode::OK);
    kiem_no_store(&dau, "PATCH /api/khoa-khach/{id}");
    assert_eq!(j_sua["ok"], true);
    assert_eq!(j_sua["khoa"]["nhan"], "");

    let (ma, _, j_ds) = goi_rong(
        &app,
        voi_bearer(yeu_cau("GET", "/api/khoa-khach"), KHOA_QT_GIA),
    )
    .await;
    assert_eq!(ma, StatusCode::OK);
    assert_eq!(j_ds["khoa"][0]["id"], id);
    assert_eq!(j_ds["khoa"][0]["nhan"], "");
}

#[tokio::test]
async fn step_up_bat_buoc_voi_phien_web_admin() {
    let tam = ThuMucTam::tao();
    let app = tao_app(&tam.0, &[("WEB2API_ADMIN_KEY", KHOA_QT_GIA)]);

    let (ma, dau, j_tl) = goi(
        &app,
        yeu_cau("POST", "/api/thiet-lap"),
        json!({
            "ma_thiet_lap": KHOA_QT_GIA,
            "ten_dang_nhap": "admin-mau",
            "mat_khau": MK_ADMIN,
        }),
    )
    .await;
    assert_eq!(ma, StatusCode::OK);
    let cookie = dau[header::SET_COOKIE]
        .to_str()
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_owned();
    let csrf = j_tl["csrf"].as_str().unwrap().to_owned();

    // Không có step-up: POST tạo, POST xoay, DELETE phải trả 403 step_up_required TRƯỚC khi đọc thân/ID.
    let (ma, dau, j) = goi_tho(
        &app,
        yeu_cau("POST", "/api/khoa-khach")
            .header(header::COOKIE, &cookie)
            .header("x-csrf-token", &csrf),
        "{json-hong",
    )
    .await;
    assert_eq!(ma, StatusCode::FORBIDDEN);
    assert_eq!(j["error"]["code"], "step_up_required");
    kiem_no_store(&dau, "POST /api/khoa-khach step-up");

    let (ma, dau, j) = goi_tho(
        &app,
        yeu_cau("POST", "/api/khoa-khach/kk_khong_co/xoay")
            .header(header::COOKIE, &cookie)
            .header("x-csrf-token", &csrf),
        "{json-hong",
    )
    .await;
    assert_eq!(ma, StatusCode::FORBIDDEN);
    assert_eq!(j["error"]["code"], "step_up_required");
    kiem_no_store(&dau, "POST /api/khoa-khach/{id}/xoay step-up");

    let (ma, dau, j) = goi_rong(
        &app,
        yeu_cau("DELETE", "/api/khoa-khach/kk_khong_co")
            .header(header::COOKIE, &cookie)
            .header("x-csrf-token", &csrf),
    )
    .await;
    assert_eq!(ma, StatusCode::FORBIDDEN);
    assert_eq!(j["error"]["code"], "step_up_required");
    kiem_no_store(&dau, "DELETE /api/khoa-khach/{id} step-up");

    // Tạo khoá bằng Bearer admin rồi kiểm tra PATCH không cần step-up.
    let (ma, _, j_tao) = goi(
        &app,
        voi_bearer(yeu_cau("POST", "/api/khoa-khach"), KHOA_QT_GIA),
        json!({ "nhan": "Khoá ban đầu" }),
    )
    .await;
    assert_eq!(ma, StatusCode::OK);
    let id = j_tao["khoa"]["id"].as_str().unwrap().to_owned();

    let (ma, dau, j_patch) = goi(
        &app,
        yeu_cau("PATCH", &format!("/api/khoa-khach/{id}"))
            .header(header::COOKIE, &cookie)
            .header("x-csrf-token", &csrf),
        json!({ "nhan": "Đã sửa không step-up" }),
    )
    .await;
    assert_eq!(ma, StatusCode::OK);
    assert_eq!(j_patch["khoa"]["nhan"], "Đã sửa không step-up");
    kiem_no_store(&dau, "PATCH /api/khoa-khach/{id}");

    // Leo thang quyền: phiên quá hạn xác nhận lại không được nới phạm vi, bật lại hay đổi hạn của khoá (chỉ nhãn là được).
    for than in [json!({ "pham_vi": ["*"] }), json!({ "bat": true }), json!({ "het_han": null }), json!({ "het_han": "" }), json!({ "het_han": null, "pham_vi": ["thiet_bi:ghi"] })] {
        let (ma, _, j) = goi(
            &app,
            yeu_cau("PATCH", &format!("/api/khoa-khach/{id}"))
                .header(header::COOKIE, &cookie)
                .header("x-csrf-token", &csrf),
            than.clone(),
        )
        .await;
        assert_eq!(ma, StatusCode::FORBIDDEN, "{than}");
        assert_eq!(j["error"]["code"], "step_up_required", "{than}");
    }

    // Xác nhận lại step-up -> POST/xoay/DELETE hoạt động bình thường.
    let (ma, _, _) = goi(
        &app,
        yeu_cau("POST", "/api/toi/xac-nhan-lai")
            .header(header::COOKIE, &cookie)
            .header("x-csrf-token", &csrf),
        json!({ "mat_khau": MK_ADMIN }),
    )
    .await;
    assert_eq!(ma, StatusCode::OK);

    let (ma, _, j_tao_web) = goi(
        &app,
        yeu_cau("POST", "/api/khoa-khach")
            .header(header::COOKIE, &cookie)
            .header("x-csrf-token", &csrf),
        json!({ "nhan": "Khoá tạo qua web" }),
    )
    .await;
    assert_eq!(ma, StatusCode::OK);
    let id_web = j_tao_web["khoa"]["id"].as_str().unwrap().to_owned();

    let (ma, _, _) = goi_rong(
        &app,
        yeu_cau("POST", &format!("/api/khoa-khach/{id_web}/xoay"))
            .header(header::COOKIE, &cookie)
            .header("x-csrf-token", &csrf),
    )
    .await;
    assert_eq!(ma, StatusCode::OK);

    let (ma, _, j_xoa) = goi_rong(
        &app,
        yeu_cau("DELETE", &format!("/api/khoa-khach/{id_web}"))
            .header(header::COOKIE, &cookie)
            .header("x-csrf-token", &csrf),
    )
    .await;
    assert_eq!(ma, StatusCode::OK);
    assert_eq!(j_xoa, json!({ "ok": true, "da_xoa": true }));
}

#[tokio::test]
async fn vong_doi_khoa_khach_tao_xem_sua_xoay_xoa_va_goi_v1_models() {
    let tam = ThuMucTam::tao();
    let app = tao_app(&tam.0, &[("WEB2API_ADMIN_KEY", KHOA_QT_GIA)]);

    // 1. Tạo khoá mặc định ({}) -> pham_vi ["chat"], nhan "Khoá khách".
    let (ma, dau, j_tao) = goi(
        &app,
        voi_bearer(yeu_cau("POST", "/api/khoa-khach"), KHOA_QT_GIA),
        json!({}),
    )
    .await;
    assert_eq!(ma, StatusCode::OK);
    kiem_no_store(&dau, "POST /api/khoa-khach");
    assert_eq!(j_tao["ok"], true);
    let k1_obj = j_tao["khoa"].as_object().unwrap();
    let id = k1_obj["id"].as_str().unwrap().to_owned();
    let khoa_1 = k1_obj["khoa"].as_str().unwrap().to_owned();
    assert!(khoa_1.starts_with("w2a_"));
    assert_eq!(k1_obj["nhan"], "Khoá khách");
    assert_eq!(k1_obj["pham_vi"], json!(["chat"]));
    assert_eq!(k1_obj["bat"], true);
    assert_eq!(k1_obj["co_khoa_cu"], false);
    assert_eq!(k1_obj["so_luot"], 0);
    assert!(!k1_obj.contains_key("bam"));
    assert!(!k1_obj.contains_key("bam_cu"));

    let bam_1 = bam_sha256(khoa_1.as_bytes());
    let p_kho = tam.0.join("khoa_khach.json");
    let raw_kho = fs::read_to_string(&p_kho).unwrap();
    assert!(!raw_kho.contains(&khoa_1), "khoa_khach.json không được lưu khoá thô");
    assert!(raw_kho.contains(&bam_1));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = fs::metadata(&p_kho).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
    }

    // Chèn trường lạ và bam_cu hết hạn để kiểm tra giữ trường lạ + dọn lười bam_cu.
    let mut kho_val: Value = serde_json::from_str(&raw_kho).unwrap();
    kho_val["truong_la_goc"] = json!("giu_nguyen");
    kho_val["khoa"][0]["truong_la_muc"] = json!(42);
    kho_val["khoa"][0]["bam_cu"] = json!("a".repeat(64));
    kho_val["khoa"][0]["cu_het_han"] = json!("2020-01-01T00:00:00+00:00");
    fs::write(&p_kho, serde_json::to_vec_pretty(&kho_val).unwrap()).unwrap();

    // 2. Gọi /v1/models với khoá mới -> 200.
    let (ma, _, _) = goi_rong(&app, voi_bearer(yeu_cau("GET", "/v1/models"), &khoa_1)).await;
    assert_eq!(ma, StatusCode::OK);

    // 3. GET /api/khoa-khach -> có pham_vi_hieu_luc, co_khoa_cu=false, không lộ khoá thô hay băm.
    let (ma, dau, j_ds) = goi_rong(
        &app,
        voi_bearer(yeu_cau("GET", "/api/khoa-khach"), KHOA_QT_GIA),
    )
    .await;
    assert_eq!(ma, StatusCode::OK);
    kiem_no_store(&dau, "GET /api/khoa-khach");
    assert_eq!(j_ds["ok"], true);
    let muc = j_ds["khoa"][0].as_object().unwrap();
    assert_eq!(muc["id"], id);
    assert_eq!(muc["pham_vi_hieu_luc"], json!(["chat"]));
    assert_eq!(muc["co_khoa_cu"], false);
    assert!(!muc.contains_key("khoa"));
    assert!(!muc.contains_key("bam"));
    assert!(!muc.contains_key("bam_cu"));

    // 4. PATCH /api/khoa-khach/{id}: sửa nhãn, phạm vi, tắt, đặt het_han, không trả pham_vi_hieu_luc.
    let hh_tuong_lai = ghi_iso_utc_secs(unix_now_secs() + 3600_i64);
    let (ma, dau, j_sua) = goi(
        &app,
        voi_bearer(yeu_cau("PATCH", &format!("/api/khoa-khach/{id}")), KHOA_QT_GIA),
        json!({
            "nhan": "Khoá A",
            "pham_vi": ["chat", "anh"],
            "bat": false,
            "het_han": hh_tuong_lai,
        }),
    )
    .await;
    assert_eq!(ma, StatusCode::OK);
    kiem_no_store(&dau, "PATCH /api/khoa-khach/{id}");
    let sua_obj = j_sua["khoa"].as_object().unwrap();
    assert_eq!(sua_obj["nhan"], "Khoá A");
    assert_eq!(sua_obj["pham_vi"], json!(["chat", "anh"]));
    assert_eq!(sua_obj["bat"], false);
    assert_eq!(sua_obj["het_han"], hh_tuong_lai);
    assert!(!sua_obj.contains_key("pham_vi_hieu_luc"));
    assert!(!sua_obj.contains_key("khoa"));

    // Xác nhận trường lạ được giữ và bam_cu hết hạn đã bị dọn lười.
    let kho_sau: Value = serde_json::from_slice(&fs::read(&p_kho).unwrap()).unwrap();
    assert_eq!(kho_sau["truong_la_goc"], "giu_nguyen");
    assert_eq!(kho_sau["khoa"][0]["truong_la_muc"], 42);
    assert!(kho_sau["khoa"][0].get("bam_cu").is_none());
    assert!(kho_sau["khoa"][0].get("cu_het_han").is_none());

    // Khoá đã tắt -> /v1/models 401.
    let (ma, _, _) = goi_rong(&app, voi_bearer(yeu_cau("GET", "/v1/models"), &khoa_1)).await;
    assert_eq!(ma, StatusCode::UNAUTHORIZED);

    // PATCH không path, nhan chỉ khoảng trắng -> giữ nhãn cũ, không có het_han -> giữ het_han cũ.
    let (ma, dau, j_sua2) = goi(
        &app,
        voi_bearer(yeu_cau("PATCH", "/api/khoa-khach"), KHOA_QT_GIA),
        json!({ "id": id, "bat": true, "nhan": "   " }),
    )
    .await;
    assert_eq!(ma, StatusCode::OK);
    kiem_no_store(&dau, "PATCH /api/khoa-khach");
    assert_eq!(j_sua2["khoa"]["bat"], true);
    assert_eq!(j_sua2["khoa"]["nhan"], "Khoá A");
    assert_eq!(j_sua2["khoa"]["het_han"], hh_tuong_lai);

    // Xoá het_han bằng "" rồi đặt lại và xoá bằng null.
    let (ma, _, j_hh_rong) = goi(
        &app,
        voi_bearer(yeu_cau("PATCH", &format!("/api/khoa-khach/{id}")), KHOA_QT_GIA),
        json!({ "het_han": "" }),
    )
    .await;
    assert_eq!(ma, StatusCode::OK);
    assert!(j_hh_rong["khoa"]["het_han"].is_null());

    // 5. Xoay khoá với thân rỗng -> mặc định 7 ngày, cả khoá cũ lẫn mới đều gọi được /v1/models.
    let (ma, dau, j_xoay1) = goi_rong(
        &app,
        voi_bearer(yeu_cau("POST", &format!("/api/khoa-khach/{id}/xoay")), KHOA_QT_GIA),
    )
    .await;
    assert_eq!(ma, StatusCode::OK);
    kiem_no_store(&dau, "POST /api/khoa-khach/{id}/xoay");
    let khoa_2 = j_xoay1["khoa"]["khoa"].as_str().unwrap().to_owned();
    assert_ne!(khoa_2, khoa_1);
    assert_eq!(j_xoay1["khoa"]["co_khoa_cu"], true);
    let cu_hh = j_xoay1["khoa"]["cu_het_han"].as_str().unwrap();
    assert!(parse_iso_utc_secs(cu_hh).unwrap() > unix_now_secs());

    let (ma, _, _) = goi_rong(&app, voi_bearer(yeu_cau("GET", "/v1/models"), &khoa_1)).await;
    assert_eq!(ma, StatusCode::OK);
    let (ma, _, _) = goi_rong(&app, voi_bearer(yeu_cau("GET", "/v1/models"), &khoa_2)).await;
    assert_eq!(ma, StatusCode::OK);

    // 6. Xoay khoá với cu_giay: 0 -> khoá cũ hết hạn ngay lập tức.
    let (ma, _, j_xoay2) = goi(
        &app,
        voi_bearer(yeu_cau("POST", &format!("/api/khoa-khach/{id}/xoay")), KHOA_QT_GIA),
        json!({ "cu_giay": 0_i64 }),
    )
    .await;
    assert_eq!(ma, StatusCode::OK);
    let khoa_3 = j_xoay2["khoa"]["khoa"].as_str().unwrap().to_owned();
    assert_eq!(j_xoay2["khoa"]["co_khoa_cu"], false);

    let (ma, _, _) = goi_rong(&app, voi_bearer(yeu_cau("GET", "/v1/models"), &khoa_2)).await;
    assert_eq!(ma, StatusCode::UNAUTHORIZED);
    let (ma, _, _) = goi_rong(&app, voi_bearer(yeu_cau("GET", "/v1/models"), &khoa_3)).await;
    assert_eq!(ma, StatusCode::OK);

    // Nhật ký không bao giờ chứa khoá thô hay SHA-256 hash.
    let nhat_ky_dir = tam.0.join("nhat_ky");
    if nhat_ky_dir.is_dir() {
        for entry in fs::read_dir(&nhat_ky_dir).unwrap().flatten() {
            let txt = fs::read_to_string(entry.path()).unwrap();
            for bi_mat in [
                khoa_1.as_str(),
                khoa_2.as_str(),
                khoa_3.as_str(),
                bam_1.as_str(),
            ] {
                assert!(!txt.contains(bi_mat), "nhật ký làm lộ bí mật khoá khách");
            }
        }
    }

    // 7. DELETE khoá -> da_xoa: true; xoá lần 2 -> da_xoa: false (KHÔNG 404).
    let (ma, dau, j_xoa1) = goi_rong(
        &app,
        voi_bearer(yeu_cau("DELETE", &format!("/api/khoa-khach/{id}")), KHOA_QT_GIA),
    )
    .await;
    assert_eq!(ma, StatusCode::OK);
    kiem_no_store(&dau, "DELETE /api/khoa-khach/{id}");
    assert_eq!(j_xoa1, json!({ "ok": true, "da_xoa": true }));

    let (ma, _, _) = goi_rong(&app, voi_bearer(yeu_cau("GET", "/v1/models"), &khoa_3)).await;
    assert_eq!(ma, StatusCode::UNAUTHORIZED);

    let (ma, _, j_xoa2) = goi_rong(
        &app,
        voi_bearer(yeu_cau("DELETE", &format!("/api/khoa-khach/{id}")), KHOA_QT_GIA),
    )
    .await;
    assert_eq!(ma, StatusCode::OK);
    assert_eq!(j_xoa2, json!({ "ok": true, "da_xoa": false }));
}

#[tokio::test]
async fn khoa_khach_dau_vao_sai_va_kho_hong() {
    let tam = ThuMucTam::tao();
    let app = tao_app(&tam.0, &[("WEB2API_ADMIN_KEY", KHOA_QT_GIA)]);

    // POST đầu vào sai.
    let (ma, _, j) = goi(
        &app,
        voi_bearer(yeu_cau("POST", "/api/khoa-khach"), KHOA_QT_GIA),
        json!({ "het_han": "khong-phai-iso" }),
    )
    .await;
    assert_eq!(ma, StatusCode::BAD_REQUEST);
    assert_eq!(j["error"]["code"], "invalid_value");

    let (ma, _, j) = goi(
        &app,
        voi_bearer(yeu_cau("POST", "/api/khoa-khach"), KHOA_QT_GIA),
        json!({ "pham_vi": [] }),
    )
    .await;
    assert_eq!(ma, StatusCode::BAD_REQUEST);
    assert_eq!(j["error"]["code"], "invalid_value");

    let nhan_dai = "a".repeat(201);
    let (ma, _, j) = goi(
        &app,
        voi_bearer(yeu_cau("POST", "/api/khoa-khach"), KHOA_QT_GIA),
        json!({ "nhan": nhan_dai }),
    )
    .await;
    assert_eq!(ma, StatusCode::BAD_REQUEST);
    assert_eq!(j["error"]["code"], "invalid_value");

    // Tạo 1 khoá hợp lệ để kiểm PATCH / xoay.
    let (ma, _, j_tao) = goi(
        &app,
        voi_bearer(yeu_cau("POST", "/api/khoa-khach"), KHOA_QT_GIA),
        json!({ "nhan": "Khoá kiểm lỗi" }),
    )
    .await;
    assert_eq!(ma, StatusCode::OK);
    let id = j_tao["khoa"]["id"].as_str().unwrap().to_owned();

    // Xoay với cu_giay sai kiểu / vượt biên.
    for xau in [
        json!(-1_i64),
        json!(2_592_001_i64),
        json!(true),
        json!(1.5_f64),
        json!("60"),
    ] {
        let (ma, _, j) = goi(
            &app,
            voi_bearer(yeu_cau("POST", &format!("/api/khoa-khach/{id}/xoay")), KHOA_QT_GIA),
            json!({ "cu_giay": xau }),
        )
        .await;
        assert_eq!(ma, StatusCode::BAD_REQUEST, "cu_giay={xau}");
        assert_eq!(j["error"]["code"], "invalid_value");
    }

    let (ma, _, j) = goi_rong(
        &app,
        voi_bearer(yeu_cau("POST", "/api/khoa-khach/kk_khong_co/xoay"), KHOA_QT_GIA),
    )
    .await;
    assert_eq!(ma, StatusCode::NOT_FOUND);
    assert_eq!(j["error"]["code"], "key_not_found");

    // PATCH thiếu id / bat sai kiểu / het_han sai / không tồn tại.
    let (ma, _, j) = goi(
        &app,
        voi_bearer(yeu_cau("PATCH", "/api/khoa-khach"), KHOA_QT_GIA),
        json!({ "bat": false }),
    )
    .await;
    assert_eq!(ma, StatusCode::BAD_REQUEST);
    assert_eq!(j["error"]["code"], 400);

    for bat_sai in [json!("true"), json!(1_i64)] {
        let (ma, _, j) = goi(
            &app,
            voi_bearer(yeu_cau("PATCH", &format!("/api/khoa-khach/{id}")), KHOA_QT_GIA),
            json!({ "bat": bat_sai }),
        )
        .await;
        assert_eq!(ma, StatusCode::BAD_REQUEST);
        assert_eq!(j["error"]["code"], "invalid_request");
    }

    let (ma, _, j) = goi(
        &app,
        voi_bearer(yeu_cau("PATCH", &format!("/api/khoa-khach/{id}")), KHOA_QT_GIA),
        json!({ "het_han": "sai" }),
    )
    .await;
    assert_eq!(ma, StatusCode::BAD_REQUEST);
    assert_eq!(j["error"]["code"], "invalid_value");

    let (ma, _, j) = goi(
        &app,
        voi_bearer(yeu_cau("PATCH", "/api/khoa-khach/kk_khong_co"), KHOA_QT_GIA),
        json!({ "bat": false }),
    )
    .await;
    assert_eq!(ma, StatusCode::NOT_FOUND);
    assert_eq!(j["error"]["code"], "key_not_found");

    // Kho hỏng -> 503 guest_key_store_unreadable và không ghi đè tệp hỏng.
    let p_kho = tam.0.join("khoa_khach.json");
    let noi_dung_hong = b"{json-hong";
    fs::write(&p_kho, noi_dung_hong).unwrap();

    for (pp, duong, than) in [
        ("GET", "/api/khoa-khach", json!({})),
        ("POST", "/api/khoa-khach", json!({ "nhan": "moi" })),
        ("PATCH", "/api/khoa-khach/kk_x", json!({ "bat": false })),
        ("POST", "/api/khoa-khach/kk_x/xoay", json!({})),
        ("DELETE", "/api/khoa-khach/kk_x", json!({})),
    ] {
        let (ma, dau, j) = goi(&app, voi_bearer(yeu_cau(pp, duong), KHOA_QT_GIA), than).await;
        assert_eq!(ma, StatusCode::SERVICE_UNAVAILABLE, "{pp} {duong}");
        assert_eq!(j["error"]["code"], "guest_key_store_unreadable");
        kiem_no_store(&dau, &format!("{pp} {duong} (503)"));
    }
    assert_eq!(fs::read(&p_kho).unwrap(), noi_dung_hong);
}

#[tokio::test]
async fn khoa_khach_get_tinh_pham_vi_hieu_luc_theo_chu_so_huu() {
    let tam = ThuMucTam::tao();
    let app = tao_app(&tam.0, &[("WEB2API_ADMIN_KEY", KHOA_QT_GIA)]);

    let bam_a = "b".repeat(64);
    let bam_b = "c".repeat(64);
    let bam_c = "d".repeat(64);
    fs::write(
        tam.0.join("nguoi_dung.json"),
        serde_json::to_vec_pretty(&json!({
            "nguoi_dung": [
                {
                    "id": "nd_bat",
                    "ten_dang_nhap": "user-bat",
                    "vai": "user",
                    "bat": true,
                    "pham_vi_toi_da": ["chat"],
                    "bam_mat_khau": "gia"
                },
                {
                    "id": "nd_tat",
                    "ten_dang_nhap": "user-tat",
                    "vai": "user",
                    "bat": false,
                    "pham_vi_toi_da": ["chat"],
                    "bam_mat_khau": "gia"
                }
            ]
        }))
        .unwrap(),
    )
    .unwrap();
    fs::write(
        tam.0.join("khoa_khach.json"),
        serde_json::to_vec_pretty(&json!({
            "khoa": [
                {
                    "id": "kk_1",
                    "nhan": "Chu bat",
                    "bat": true,
                    "pham_vi": ["chat", "anh"],
                    "chu_id": "nd_bat",
                    "bam": bam_a
                },
                {
                    "id": "kk_2",
                    "nhan": "Chu tat",
                    "bat": true,
                    "pham_vi": ["chat"],
                    "chu_id": "nd_tat",
                    "bam": bam_b
                },
                {
                    "id": "kk_3",
                    "nhan": "Chu mat",
                    "bat": true,
                    "pham_vi": ["chat"],
                    "chu_id": "nd_khong_co",
                    "bam": bam_c
                }
            ]
        }))
        .unwrap(),
    )
    .unwrap();

    let (ma, _, j) = goi_rong(
        &app,
        voi_bearer(yeu_cau("GET", "/api/khoa-khach"), KHOA_QT_GIA),
    )
    .await;
    assert_eq!(ma, StatusCode::OK);
    let ds = j["khoa"].as_array().unwrap();
    assert_eq!(ds[0]["pham_vi_hieu_luc"], json!(["chat"]));
    assert_eq!(ds[1]["pham_vi_hieu_luc"], json!([]));
    assert_eq!(ds[2]["pham_vi_hieu_luc"], json!([]));
}

#[tokio::test]
async fn phien_w2a1_giai_ma_kiem_xoa_va_khong_lo_du_lieu() {
    let tam = ThuMucTam::tao();
    let (khoa_chinh, khoa_hex) = khoa_chinh_mau();
    let app = tao_app(
        &tam.0,
        &[
            ("WEB2API_ADMIN_KEY", KHOA_QT_GIA),
            ("WEB2API_KHOA_CHINH", &khoa_hex),
        ],
    );

    // Chưa có thư mục bi_mat/phien -> danh sách rỗng, không có trường "ok".
    let (ma, dau, j_rong) = goi_rong(&app, voi_bearer(yeu_cau("GET", "/api/phien"), KHOA_QT_GIA)).await;
    assert_eq!(ma, StatusCode::OK);
    kiem_no_store(&dau, "GET /api/phien rong");
    assert_eq!(
        j_rong,
        json!({ "phien": [], "tong": 0, "can_dang_nhap_tong": 0 })
    );

    let hh_tuong_lai = ghi_iso_utc_secs(unix_now_secs() + 86_400_i64);
    let hh_qua_khu = ghi_iso_utc_secs(unix_now_secs() - 60_i64);
    ghi_tep_phien_w2a1(
        &tam.0,
        &khoa_chinh,
        "mod-a",
        "tk-song",
        &json!({
            "tai_khoan": "tk-song",
            "luc_luu": "2026-01-01T00:00:00+00:00",
            "luc_kiem": Value::Null,
            "het_han": hh_tuong_lai,
            "trang_thai": "con_song",
            "so_lan_loi": 0,
            "du_lieu": { "cookie": "BI_MAT_PHIEN_KHONG_DUOC_LO" }
        }),
    );
    ghi_tep_phien_w2a1(
        &tam.0,
        &khoa_chinh,
        "mod-b",
        "tk-het",
        &json!({
            "tai_khoan": "tk-het",
            "luc_luu": "2026-01-01T00:00:00+00:00",
            "luc_kiem": Value::Null,
            "het_han": hh_qua_khu,
            "trang_thai": "con_song",
            "so_lan_loi": 1,
            "du_lieu": { "cookie": "BI_MAT_PHIEN_HET_HAN" }
        }),
    );

    let (ma, dau, j_ds) = goi_rong(&app, voi_bearer(yeu_cau("GET", "/api/phien"), KHOA_QT_GIA)).await;
    assert_eq!(ma, StatusCode::OK);
    kiem_no_store(&dau, "GET /api/phien");
    assert!(j_ds.get("ok").is_none());
    assert_eq!(j_ds["tong"], 2);
    assert_eq!(j_ds["can_dang_nhap_tong"], 1);
    let txt_ds = j_ds.to_string();
    assert!(!txt_ds.contains("du_lieu"));
    assert!(!txt_ds.contains("BI_MAT_PHIEN_KHONG_DUOC_LO"));
    assert!(!txt_ds.contains("BI_MAT_PHIEN_HET_HAN"));
    assert_eq!(j_ds["phien"][0]["module"], "mod-a");
    assert_eq!(j_ds["phien"][0]["trang_thai"], "con_song");
    assert_eq!(j_ds["phien"][1]["module"], "mod-b");
    assert_eq!(j_ds["phien"][1]["trang_thai"], "can_dang_nhap");

    // Phiên hết hạn được ghi lại ở dạng W2A1.
    let (raw_het, val_het) = doc_tep_phien_w2a1(&tam.0, &khoa_chinh, "mod-b", "tk-het");
    assert!(raw_het.starts_with(TIEN_TO_MA_HOA));
    assert_eq!(val_het["trang_thai"], "can_dang_nhap");

    // Chưa kiểm được với nhà cung cấp -> ghi trạng thái chưa rõ và giờ kiểm; bỏ qua thân.
    let (ma, dau, j_kiem) = goi_tho(
        &app,
        voi_bearer(yeu_cau("POST", "/api/phien/mod-a/tk-song/kiem"), KHOA_QT_GIA),
        "{khong-can-json-hop-le",
    )
    .await;
    assert_eq!(ma, StatusCode::OK);
    kiem_no_store(&dau, "POST /api/phien/{m}/{t}/kiem");
    assert_eq!(j_kiem["ok"], true);
    assert_eq!(j_kiem["module"], "mod-a");
    assert_eq!(j_kiem["tai_khoan"], "tk-song");
    assert_eq!(j_kiem["trang_thai"], "chua_ro");
    assert!(j_kiem["luc_kiem"].as_str().is_some());
    assert!(!j_kiem.to_string().contains("du_lieu"));

    let (raw_song, val_song) = doc_tep_phien_w2a1(&tam.0, &khoa_chinh, "mod-a", "tk-song");
    assert!(raw_song.starts_with(TIEN_TO_MA_HOA));
    assert_eq!(val_song["trang_thai"], "chua_ro");
    assert!(val_song["luc_kiem"].as_str().is_some());
    assert_eq!(val_song["luc_kiem"], j_kiem["luc_kiem"]);

    // ID không hợp lệ -> 400.
    for (pp, duong) in [
        ("DELETE", "/api/phien/BAD_UPPER/tk-song"),
        ("DELETE", "/api/phien/mod-a/a.b"),
        ("POST", "/api/phien/mod-a/BAD/kiem"),
    ] {
        let (ma, _, j) = goi_rong(&app, voi_bearer(yeu_cau(pp, duong), KHOA_QT_GIA)).await;
        assert_eq!(ma, StatusCode::BAD_REQUEST, "{pp} {duong}");
        assert_eq!(j["error"]["message"], "id module hoặc tài khoản không hợp lệ");
    }

    // Xoá phiên -> 200; xoá lại hoặc kiểm phiên đã mất -> 404.
    let (ma, dau, j_xoa) = goi_rong(
        &app,
        voi_bearer(yeu_cau("DELETE", "/api/phien/mod-a/tk-song"), KHOA_QT_GIA),
    )
    .await;
    assert_eq!(ma, StatusCode::OK);
    kiem_no_store(&dau, "DELETE /api/phien/{m}/{t}");
    assert_eq!(
        j_xoa,
        json!({ "ok": true, "module": "mod-a", "tai_khoan": "tk-song" })
    );

    let (ma, _, _) = goi_rong(
        &app,
        voi_bearer(yeu_cau("DELETE", "/api/phien/mod-a/tk-song"), KHOA_QT_GIA),
    )
    .await;
    assert_eq!(ma, StatusCode::NOT_FOUND);

    let (ma, _, _) = goi_rong(
        &app,
        voi_bearer(yeu_cau("POST", "/api/phien/mod-a/tk-song/kiem"), KHOA_QT_GIA),
    )
    .await;
    assert_eq!(ma, StatusCode::NOT_FOUND);

    // Tệp phiên W2A1 hỏng -> GET /api/phien trả 500 session_store_error (fail-closed).
    fs::write(
        tam.0.join("bi_mat/phien/mod-b/tk-het.json"),
        b"W2A1\x01du-lieu-bi-hong-khong-giai-ma-duoc",
    )
    .unwrap();
    let (ma, dau, j_loi) = goi_rong(&app, voi_bearer(yeu_cau("GET", "/api/phien"), KHOA_QT_GIA)).await;
    assert_eq!(ma, StatusCode::INTERNAL_SERVER_ERROR);
    assert_eq!(j_loi["error"]["code"], "session_store_error");
    kiem_no_store(&dau, "GET /api/phien 500");
}

#[tokio::test]
async fn xem_phien_cho_doc_ro_khong_khoa_qua_han_van_tra_200() {
    let tam = ThuMucTam::tao();
    let app = tao_app(
        &tam.0,
        &[
            ("WEB2API_ADMIN_KEY", KHOA_QT_GIA),
            ("WEB2API_CHO_DOC_RO", "1"),
        ],
    );
    let hh_qua_khu = ghi_iso_utc_secs(unix_now_secs() - 3_600);
    let p = tam.0.join("bi_mat/phien/mod-a/tk-het.json");
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    let goc = serde_json::to_vec_pretty(&json!({
        "tai_khoan": "tk-het",
        "luc_luu": "2026-01-01T00:00:00+00:00",
        "luc_kiem": Value::Null,
        "het_han": hh_qua_khu,
        "trang_thai": "con_song",
        "so_lan_loi": 0,
        "du_lieu": { "cookie": "BI_MAT_PHIEN_RO_QUA_HAN" }
    }))
    .unwrap();
    fs::write(&p, &goc).unwrap();

    let (ma, dau, j_ds) = goi_rong(&app, voi_bearer(yeu_cau("GET", "/api/phien"), KHOA_QT_GIA)).await;
    assert_eq!(ma, StatusCode::OK);
    kiem_no_store(&dau, "GET /api/phien cho doc ro khong khoa");
    assert_eq!(j_ds["tong"], 1);
    assert_eq!(j_ds["can_dang_nhap_tong"], 1);
    assert_eq!(j_ds["phien"][0]["module"], "mod-a");
    assert_eq!(j_ds["phien"][0]["tai_khoan"], "tk-het");
    assert_eq!(j_ds["phien"][0]["trang_thai"], "can_dang_nhap");
    assert!(!j_ds.to_string().contains("BI_MAT_PHIEN_RO_QUA_HAN"));
    assert_eq!(fs::read(&p).unwrap(), goc);
}

#[tokio::test]
async fn kiem_phien_thieu_khoa_chinh_tra_503() {
    let tam = ThuMucTam::tao();
    let app = tao_app(
        &tam.0,
        &[
            ("WEB2API_ADMIN_KEY", KHOA_QT_GIA),
            ("WEB2API_CHO_DOC_RO", "1"),
        ],
    );
    let p = tam.0.join("bi_mat/phien/mod-a/tk-1.json");
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(
        &p,
        serde_json::to_vec_pretty(&json!({
            "tai_khoan": "tk-1",
            "trang_thai": "con_song",
            "so_lan_loi": 0,
            "du_lieu": {}
        }))
        .unwrap(),
    )
    .unwrap();

    let (ma, dau, j) = goi_rong(
        &app,
        voi_bearer(yeu_cau("POST", "/api/phien/mod-a/tk-1/kiem"), KHOA_QT_GIA),
    )
    .await;
    assert_eq!(ma, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(j["error"]["code"], "thieu_khoa_chinh");
    kiem_no_store(&dau, "POST /api/phien/{m}/{t}/kiem 503");
}

#[tokio::test]
async fn phien_dung_json_nhung_khong_phai_doi_tuong_thi_bao_kho_hong() {
    let tam = ThuMucTam::tao();
    let (khoa_chinh, hex) = khoa_chinh_mau();
    let app = tao_app(
        &tam.0,
        &[
            ("WEB2API_ADMIN_KEY", KHOA_QT_GIA),
            ("WEB2API_KHOA_CHINH", &hex),
        ],
    );
    for noi_dung in [json!(["mảng"]), json!("chuỗi"), json!(7)] {
        ghi_tep_phien_w2a1(&tam.0, &khoa_chinh, "mod-a", "tk-1", &noi_dung);
        for (cach, duong) in [("GET", "/api/phien"), ("POST", "/api/phien/mod-a/tk-1/kiem")] {
            let (ma, _, j) = goi_rong(&app, voi_bearer(yeu_cau(cach, duong), KHOA_QT_GIA)).await;
            assert!(ma.is_server_error(), "{cach} {duong} với {noi_dung}: {ma} {j}");
        }
    }
}

#[tokio::test]
async fn kiem_phien_khong_ho_tro_giu_nguyen_tep_va_canh_bao() {
    let tam = ThuMucTam::tao();
    let (khoa_chinh, hex) = khoa_chinh_mau();
    let app = tao_app(
        &tam.0,
        &[
            ("WEB2API_ADMIN_KEY", KHOA_QT_GIA),
            ("WEB2API_KHOA_CHINH", &hex),
        ],
    );
    let now = unix_now_secs();
    let luc_kiem = ghi_iso_utc_secs(now - 3600);
    let p = ghi_tep_phien_w2a1(
        &tam.0,
        &khoa_chinh,
        "mod-a",
        "tk-1",
        &json!({
            "tai_khoan": "tk-1",
            "trang_thai": "can_dang_nhap",
            "luc_kiem": luc_kiem,
            "het_han": ghi_iso_utc_secs(now + 86400),
            "so_lan_loi": 1,
            "du_lieu": {}
        }),
    );
    let truoc = fs::read(&p).unwrap();

    let (ma, dau, j) = goi_rong(
        &app,
        voi_bearer(yeu_cau("POST", "/api/phien/mod-a/tk-1/kiem"), KHOA_QT_GIA),
    )
    .await;
    assert_eq!(ma, StatusCode::OK);
    kiem_no_store(&dau, "POST /api/phien/{m}/{t}/kiem");
    assert_eq!(j["ho_tro_kiem"], false);
    assert_eq!(j["thong_bao"], "Module không hỗ trợ kiểm phiên.");
    assert!(fs::read(&p).unwrap() == truoc);

    let (ma, dau, j) = goi_rong(
        &app,
        voi_bearer(yeu_cau("GET", "/api/phien"), KHOA_QT_GIA),
    )
    .await;
    assert_eq!(ma, StatusCode::OK);
    kiem_no_store(&dau, "GET /api/phien");
    assert_eq!(j["can_dang_nhap_tong"], 1);
    assert_eq!(j["phien"][0]["trang_thai"], "can_dang_nhap");
    assert_eq!(j["phien"][0]["luc_kiem"], luc_kiem);
    assert!(fs::read(&p).unwrap() == truoc);
}

#[tokio::test]
async fn hop_thu_ma_xac_minh_tra_danh_sach_rong() {
    let tam = ThuMucTam::tao();
    let app = tao_app(&tam.0, &[("WEB2API_ADMIN_KEY", KHOA_QT_GIA)]);

    let (ma, dau, j) = goi_rong(
        &app,
        voi_bearer(yeu_cau("GET", "/api/ma-xac-minh/hop-thu"), KHOA_QT_GIA),
    )
    .await;
    assert_eq!(ma, StatusCode::OK);
    kiem_no_store(&dau, "GET /api/ma-xac-minh/hop-thu");
    assert_eq!(j, json!({ "hop_thu": [] }));
    assert!(j.get("ok").is_none());
}
