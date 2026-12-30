#![forbid(unsafe_code)]

use std::fs;
use std::net::{Ipv4Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use axum::Router;
use axum::body::{Body, to_bytes};
use axum::extract::{ConnectInfo, State};
use axum::http::{HeaderMap, Request, StatusCode, header};
use axum::response::{IntoResponse, Json, Response};
use axum::routing::{get, put};
use hmac::{Hmac, Mac};
use may_chu::{AppState, cau_hinh::CauHinh, tao_router};
use serde_json::{Value, json};
use sha1::Sha1;
use tokio::net::TcpListener;
use tower::ServiceExt;

const KHOA_QT_GIA: &str = "AIzaSyKIEMNGHIEM-000000000000000000009";
const MK_ADMIN: &str = "MatKhauAdminMau-2026";
const MK_USER: &str = "MatKhauUserMau-2026";
const KHOA_DV_GIA: &str = "khoa-dv-mau-test";
const MK_VNC_MAU: &str = "Abcd1234";
const HO_SO_MAU: &str = "0123456789abcdef01234567";
const JPEG_MAU: &[u8] = &[0xFF_u8, 0xD8_u8, 0xFF_u8, 0xE0_u8, 0x00_u8, 0x10_u8];

fn goc_kho() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap()
}

struct ThuMucTam(PathBuf);

static KHOA_TM: std::sync::Mutex<()> = std::sync::Mutex::new(());

impl ThuMucTam {
    fn tao() -> Self {
        let _g = KHOA_TM.lock().unwrap_or_else(|e| e.into_inner());
        static DEM: AtomicU64 = AtomicU64::new(0_u64);
        let so = DEM.fetch_add(1_u64, Ordering::Relaxed);
        let p = goc_kho()
            .join(".pytest-tmp-rust-trinh-duyet")
            .join(format!("{}-{so}", std::process::id()));
        fs::create_dir_all(&p).unwrap();
        Self(p)
    }
}

impl Drop for ThuMucTam {
    fn drop(&mut self) {
        let _g = KHOA_TM.lock().unwrap_or_else(|e| e.into_inner());
        let _ = fs::remove_dir_all(&self.0);
        let _ = fs::remove_dir(goc_kho().join(".pytest-tmp-rust-trinh-duyet"));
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
    than: Value,
) -> (StatusCode, HeaderMap, Value) {
    let request = yc
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(than.to_string()))
        .unwrap();
    ket_qua_raw(app, request).await.pipe_json()
}

async fn goi_rong(app: &Router, yc: axum::http::request::Builder) -> (StatusCode, HeaderMap, Value) {
    let request = yc.body(Body::empty()).unwrap();
    ket_qua_raw(app, request).await.pipe_json()
}

trait PipeJson {
    fn pipe_json(self) -> (StatusCode, HeaderMap, Value);
}

impl PipeJson for (StatusCode, HeaderMap, Vec<u8>) {
    fn pipe_json(self) -> (StatusCode, HeaderMap, Value) {
        let json = serde_json::from_slice(&self.2).unwrap_or(Value::Null);
        (self.0, self.1, json)
    }
}

async fn ket_qua_raw(app: &Router, yc: Request<Body>) -> (StatusCode, HeaderMap, Vec<u8>) {
    let r = app.clone().oneshot(yc).await.unwrap();
    let (dau, than) = r.into_parts();
    let bytes = to_bytes(than, 2_usize * 1024_usize * 1024_usize)
        .await
        .unwrap();
    (dau.status, dau.headers, bytes.to_vec())
}

fn kiem_no_store(headers: &HeaderMap, nhan: &str) {
    let cc = headers
        .get(header::CACHE_CONTROL)
        .and_then(|v| v.to_str().ok());
    assert_eq!(cc, Some("no-store"), "thiếu Cache-Control: no-store ở {nhan}");
}

async fn thiet_lap_admin(app: &Router) -> (String, String) {
    let (ma, _, _) = goi(
        app,
        yeu_cau("POST", "/api/thiet-lap"),
        json!({
            "ma_thiet_lap": KHOA_QT_GIA,
            "ten_dang_nhap": "admin-mau",
            "mat_khau": MK_ADMIN,
        }),
    )
    .await;
    assert_eq!(ma, 200);
    j_cookie_tu_dang_nhap(app, "admin-mau", MK_ADMIN).await
}

async fn j_cookie_tu_dang_nhap(app: &Router, ten: &str, mk: &str) -> (String, String) {
    let (ma, dau, j) = goi(
        app,
        yeu_cau("POST", "/api/dang-nhap"),
        json!({ "ten_dang_nhap": ten, "mat_khau": mk }),
    )
    .await;
    assert_eq!(ma, 200);
    let cookie = dau[header::SET_COOKIE]
        .to_str()
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_owned();
    let csrf = j["csrf"].as_str().unwrap().to_owned();
    (cookie, csrf)
}

async fn xac_nhan_lai(app: &Router, cookie: &str, csrf: &str) {
    let (ma, _, _) = goi(
        app,
        yeu_cau("POST", "/api/toi/xac-nhan-lai")
            .header(header::COOKIE, cookie)
            .header("x-csrf-token", csrf),
        json!({ "mat_khau": MK_ADMIN }),
    )
    .await;
    assert_eq!(ma, 200);
}

fn ghi_manifest_gemini_mau(data_dir: &Path) {
    let dir = data_dir.join("modules").join("gemini-web");
    fs::create_dir_all(&dir).unwrap();
    let manifest = json!({
        "id": "gemini-web",
        "ten": "Gemini Web Mau",
        "tien_to": "gemini-web",
        "cung_cap": ["chat"],
        "truong_cau_hinh": [
            {
                "khoa": "cookies",
                "kieu": "danh_sach_bi_mat",
                "nhan_cookie": { "mien": "gemini.google.com" }
            },
            {
                "khoa": "api_key",
                "kieu": "bi_mat"
            }
        ]
    });
    fs::write(dir.join("manifest.json"), manifest.to_string()).unwrap();
}

fn doc_tat_ca_nhat_ky(data_dir: &Path) -> String {
    let dir = data_dir.join("nhat_ky");
    let Ok(entries) = fs::read_dir(&dir) else {
        return String::new();
    };
    let mut gop = String::new();
    for entry in entries.flatten() {
        if let Ok(nd) = fs::read_to_string(entry.path()) {
            gop.push_str(&nd);
            gop.push('\n');
        }
    }
    gop
}

fn giai_base32_test(s: &str) -> Vec<u8> {
    let mut dem: u32 = 0_u32;
    let mut bit: u16 = 0_u16;
    let mut kq = Vec::new();
    for c in s.chars().filter(|c| !c.is_whitespace() && !matches!(c, '-' | '=')) {
        let so = match c.to_ascii_uppercase() {
            c @ 'A'..='Z' => u16::from(c as u8 - b'A'),
            c @ '2'..='7' => u16::from(c as u8 - b'2') + 26_u16,
            _ => panic!("ký tự base32 không hợp lệ: {c}"),
        };
        bit = (bit << 5_u32) | so;
        dem += 5_u32;
        if dem >= 8_u32 {
            dem -= 8_u32;
            kq.push((bit >> dem) as u8);
        }
    }
    kq
}

fn sinh_totp_buoc(bi_mat: &str, buoc: i64) -> String {
    let khoa = giai_base32_test(bi_mat);
    let mut hmac = Hmac::<Sha1>::new_from_slice(&khoa).unwrap();
    hmac.update(&(buoc as u64).to_be_bytes());
    let tag = hmac.finalize().into_bytes();
    let offset = usize::from(tag[19] & 0x0f_u8);
    let gia_tri =
        u32::from_be_bytes(tag[offset..offset + 4].try_into().unwrap()) & 0x7fff_ffff_u32;
    format!("{:06}", gia_tri % 1_000_000_u32)
}

fn buoc_totp_hien_tai() -> i64 {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64;
    now.div_euclid(30_i64)
}

#[derive(Default)]
struct TrangThaiMock {
    da_dat: bool,
    mat_khau: String,
    bat: bool,
    man_hinh_mode: u8, // 0 = 404, 1 = JPEG hợp lệ, 2 = dữ liệu hỏng
    loi_override: Option<(u16, &'static str)>,
}

fn mock_kiem_khoa(headers: &HeaderMap) -> bool {
    let mong_doi = format!("Bearer {KHOA_DV_GIA}");
    headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        == Some(mong_doi.as_str())
}

fn mock_loi_override(st: &TrangThaiMock) -> Option<Response> {
    st.loi_override.map(|(ma, ma_loi)| {
        let status = StatusCode::from_u16(ma).unwrap_or(StatusCode::BAD_REQUEST);
        (
            status,
            Json(json!({ "ok": false, "ma_loi": ma_loi, "loi": "chi-tiet-noi-bo-bi-mat" })),
        )
            .into_response()
    })
}

async fn mock_dat_mk(
    State(state): State<Arc<Mutex<TrangThaiMock>>>,
    headers: HeaderMap,
    axum::Json(than): axum::Json<Value>,
) -> Response {
    if !mock_kiem_khoa(&headers) {
        return (
            StatusCode::UNAUTHORIZED,
            Json(json!({ "ok": false, "ma_loi": "sai_khoa_dich_vu" })),
        )
            .into_response();
    }
    let mut st = state.lock().unwrap();
    if let Some(resp) = mock_loi_override(&st) {
        return resp;
    }
    let mk = than["mat_khau"].as_str().unwrap_or("").to_owned();
    st.mat_khau = mk;
    st.da_dat = true;
    Json(json!({ "ok": true, "da_nap_lai": true })).into_response()
}

async fn mock_trang_thai_mk(
    State(state): State<Arc<Mutex<TrangThaiMock>>>,
    headers: HeaderMap,
) -> Response {
    if !mock_kiem_khoa(&headers) {
        return (
            StatusCode::UNAUTHORIZED,
            Json(json!({ "ok": false, "ma_loi": "sai_khoa_dich_vu" })),
        )
            .into_response();
    }
    let st = state.lock().unwrap();
    if let Some(resp) = mock_loi_override(&st) {
        return resp;
    }
    Json(json!({ "ok": true, "da_dat": st.da_dat })).into_response()
}

async fn mock_hien_mk(
    State(state): State<Arc<Mutex<TrangThaiMock>>>,
    headers: HeaderMap,
) -> Response {
    if !mock_kiem_khoa(&headers) {
        return (
            StatusCode::UNAUTHORIZED,
            Json(json!({ "ok": false, "ma_loi": "sai_khoa_dich_vu" })),
        )
            .into_response();
    }
    let st = state.lock().unwrap();
    if let Some(resp) = mock_loi_override(&st) {
        return resp;
    }
    Json(json!({ "ok": true, "mat_khau": st.mat_khau })).into_response()
}

async fn mock_bat_tat(
    State(state): State<Arc<Mutex<TrangThaiMock>>>,
    headers: HeaderMap,
    axum::Json(than): axum::Json<Value>,
) -> Response {
    if !mock_kiem_khoa(&headers) {
        return (
            StatusCode::UNAUTHORIZED,
            Json(json!({ "ok": false, "ma_loi": "sai_khoa_dich_vu" })),
        )
            .into_response();
    }
    let mut st = state.lock().unwrap();
    if let Some(resp) = mock_loi_override(&st) {
        return resp;
    }
    let bat = than["bat"].as_bool().unwrap_or(false);
    st.bat = bat;
    Json(json!({ "ok": true, "bat": bat, "dang_chay": bat, "da_ap_dung": true })).into_response()
}

async fn mock_trang_thai_novnc(
    State(state): State<Arc<Mutex<TrangThaiMock>>>,
    headers: HeaderMap,
) -> Response {
    if !mock_kiem_khoa(&headers) {
        return (
            StatusCode::UNAUTHORIZED,
            Json(json!({ "ok": false, "ma_loi": "sai_khoa_dich_vu" })),
        )
            .into_response();
    }
    let st = state.lock().unwrap();
    if let Some(resp) = mock_loi_override(&st) {
        return resp;
    }
    Json(json!({
        "ok": true,
        "bat": st.bat,
        "dang_chay": st.bat,
        "x11vnc": st.bat,
        "websockify": st.bat,
        "da_dat": st.da_dat,
    }))
    .into_response()
}

async fn mock_man_hinh(
    State(state): State<Arc<Mutex<TrangThaiMock>>>,
    headers: HeaderMap,
) -> Response {
    if !mock_kiem_khoa(&headers) {
        return (StatusCode::UNAUTHORIZED, "unauthorized").into_response();
    }
    let mode = state.lock().unwrap().man_hinh_mode;
    match mode {
        0_u8 => (StatusCode::NOT_FOUND, "chua mo").into_response(),
        1_u8 => (
            StatusCode::OK,
            [(header::CONTENT_TYPE, "image/jpeg")],
            JPEG_MAU.to_vec(),
        )
            .into_response(),
        _ => (
            StatusCode::OK,
            [(header::CONTENT_TYPE, "text/plain")],
            b"not-a-jpeg".to_vec(),
        )
            .into_response(),
    }
}

async fn khoi_dong_mock_dv() -> (String, Arc<Mutex<TrangThaiMock>>, tokio::task::JoinHandle<()>) {
    let st = Arc::new(Mutex::new(TrangThaiMock::default()));
    let router = Router::new()
        .route("/v1/novnc/mat-khau", put(mock_dat_mk).get(mock_hien_mk))
        .route("/v1/novnc/mat-khau/trang-thai", get(mock_trang_thai_mk))
        .route("/v1/novnc/bat-tat", put(mock_bat_tat))
        .route("/v1/novnc/trang-thai", get(mock_trang_thai_novnc))
        .route("/v1/man-hinh", get(mock_man_hinh))
        .with_state(Arc::clone(&st));
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let handle = tokio::spawn(async move {
        axum::serve(listener, router).await.unwrap();
    });
    (format!("http://127.0.0.1:{}", addr.port()), st, handle)
}

const TAT_CA_14_TUYEN: &[(&str, &str)] = &[
    ("PUT", "/api/trinh-duyet/mat-khau-vnc"),
    ("GET", "/api/trinh-duyet/mat-khau-vnc/trang-thai"),
    ("POST", "/api/trinh-duyet/mat-khau-vnc/hien"),
    ("POST", "/api/trinh-duyet/man-hinh/bat-tat"),
    ("GET", "/api/trinh-duyet/man-hinh/trang-thai"),
    ("DELETE", "/api/trinh-duyet/phien"),
    ("GET", "/api/trinh-duyet/may-dang-nhap"),
    ("POST", "/api/trinh-duyet/may-dang-nhap"),
    ("POST", "/api/trinh-duyet/may-dang-nhap/mo"),
    ("POST", "/api/trinh-duyet/may-dang-nhap/xem"),
    ("GET", "/api/trinh-duyet/may-dang-nhap/man-hinh"),
    (
        "POST",
        "/api/trinh-duyet/may-dang-nhap/0123456789abcdef01234567/ve",
    ),
    (
        "POST",
        "/api/trinh-duyet/may-dang-nhap/0123456789abcdef01234567/dong",
    ),
    (
        "POST",
        "/api/trinh-duyet/may-dang-nhap/0123456789abcdef01234567/cookie-sang-module",
    ),
];

#[tokio::test]
async fn tat_ca_14_tuyen_tu_choi_401_thieu_xac_thuc_va_403_khoa_khach_va_user() {
    let tam = ThuMucTam::tao();
    let app = tao_app(&tam.0, &[("WEB2API_ADMIN_KEY", KHOA_QT_GIA)]);

    for &(pp, duong) in TAT_CA_14_TUYEN {
        let (ma, dau, _) = goi(&app, yeu_cau(pp, duong), json!({})).await;
        assert_eq!(ma, 401, "thiếu auth {pp} {duong}");
        kiem_no_store(&dau, &format!("{pp} {duong} (401)"));
    }

    let (admin_cookie, admin_csrf) = thiet_lap_admin(&app).await;
    xac_nhan_lai(&app, &admin_cookie, &admin_csrf).await;

    let (ma, _, j_khach) = goi(
        &app,
        yeu_cau("POST", "/api/toi/khoa")
            .header(header::COOKIE, &admin_cookie)
            .header("x-csrf-token", &admin_csrf),
        json!({ "nhan": "khach-test", "pham_vi": ["chat"] }),
    )
    .await;
    assert_eq!(ma, 200);
    let khoa_khach = j_khach["khoa_tho"].as_str().unwrap();

    for &(pp, duong) in TAT_CA_14_TUYEN {
        let (ma, dau, _) = goi(
            &app,
            yeu_cau(pp, duong).header(header::AUTHORIZATION, format!("Bearer {khoa_khach}")),
            json!({}),
        )
        .await;
        assert_eq!(ma, 403, "khoá khách {pp} {duong}");
        kiem_no_store(&dau, &format!("{pp} {duong} (403 khách)"));
    }

    // Người dùng vai user thường cũng bị từ chối 403 trên cả 14 tuyến.
    let (ma, _, _) = goi(
        &app,
        yeu_cau("POST", "/api/nguoi-dung")
            .header(header::COOKIE, &admin_cookie)
            .header("x-csrf-token", &admin_csrf),
        json!({
            "ten_dang_nhap": "user-mau",
            "mat_khau": MK_USER,
            "vai": "user",
            "pham_vi_toi_da": ["chat"],
        }),
    )
    .await;
    assert_eq!(ma, 200);
    let (user_cookie, user_csrf) = j_cookie_tu_dang_nhap(&app, "user-mau", MK_USER).await;

    for &(pp, duong) in TAT_CA_14_TUYEN {
        let (ma, dau, _) = goi(
            &app,
            yeu_cau(pp, duong)
                .header(header::COOKIE, &user_cookie)
                .header("x-csrf-token", &user_csrf),
            json!({}),
        )
        .await;
        assert_eq!(ma, 403, "user thường {pp} {duong}");
        kiem_no_store(&dau, &format!("{pp} {duong} (403 user)"));
    }
}

#[tokio::test]
async fn chua_cau_hinh_may_dang_nhap_tra_404_va_kiem_tra_400() {
    let tam = ThuMucTam::tao();
    ghi_manifest_gemini_mau(&tam.0);
    let app = tao_app(&tam.0, &[("WEB2API_ADMIN_KEY", KHOA_QT_GIA)]);
    let auth = format!("Bearer {KHOA_QT_GIA}");

    // Chưa cấu hình -> 404 rõ ràng (riêng /mat-khau-vnc/hien chặn Bearer trước với 401).
    let duong_ve = format!("/api/trinh-duyet/may-dang-nhap/{HO_SO_MAU}/ve");
    let duong_dong = format!("/api/trinh-duyet/may-dang-nhap/{HO_SO_MAU}/dong");
    let duong_cookie = format!("/api/trinh-duyet/may-dang-nhap/{HO_SO_MAU}/cookie-sang-module");
    let cac_404: &[(&str, &str, Value)] = &[
        ("PUT", "/api/trinh-duyet/mat-khau-vnc", json!({ "mat_khau": MK_VNC_MAU })),
        ("GET", "/api/trinh-duyet/mat-khau-vnc/trang-thai", json!({})),
        ("POST", "/api/trinh-duyet/man-hinh/bat-tat", json!({ "bat": true })),
        ("GET", "/api/trinh-duyet/man-hinh/trang-thai", json!({})),
        ("POST", "/api/trinh-duyet/may-dang-nhap/xem", json!({})),
        ("GET", "/api/trinh-duyet/may-dang-nhap/man-hinh", json!({})),
        ("GET", "/api/trinh-duyet/may-dang-nhap", json!({})),
        ("POST", "/api/trinh-duyet/may-dang-nhap", json!({ "ten": "Ho so 1" })),
        ("POST", "/api/trinh-duyet/may-dang-nhap/mo", json!({})),
        ("POST", duong_ve.as_str(), json!({})),
        ("POST", duong_dong.as_str(), json!({})),
        (
            "POST",
            duong_cookie.as_str(),
            json!({ "module_dich": "gemini-web", "truong": "cookies" }),
        ),
    ];
    for &(pp, duong, ref than) in cac_404 {
        let (ma, dau, _) = goi(
            &app,
            yeu_cau(pp, duong).header(header::AUTHORIZATION, &auth),
            than.clone(),
        )
        .await;
        assert_eq!(ma, 404, "chưa cấu hình {pp} {duong}");
        kiem_no_store(&dau, &format!("{pp} {duong} (404)"));
    }

    let (ma, dau, _) = goi(
        &app,
        yeu_cau("POST", "/api/trinh-duyet/mat-khau-vnc/hien")
            .header(header::AUTHORIZATION, &auth),
        json!({ "mat_khau": MK_ADMIN }),
    )
    .await;
    assert_eq!(ma, 401);
    kiem_no_store(&dau, "hien Bearer");

    let (ma, dau, j) = goi_rong(
        &app,
        yeu_cau("DELETE", "/api/trinh-duyet/phien").header(header::AUTHORIZATION, &auth),
    )
    .await;
    assert_eq!(ma, 200);
    assert_eq!(j, json!({ "ok": true, "so_phien": 0 }));
    kiem_no_store(&dau, "DELETE phien");

    let app = tao_app(&tam.0, &[("WEB2API_ADMIN_KEY", KHOA_QT_GIA)]);
    // Kiểm tra đầu vào 400.
    for mk_sai in [json!(""), json!("123456789"), json!("ab cd"), json!("việt"), json!(123)] {
        let (ma, _, _) = goi(
            &app,
            yeu_cau("PUT", "/api/trinh-duyet/mat-khau-vnc").header(header::AUTHORIZATION, &auth),
            json!({ "mat_khau": mk_sai }),
        )
        .await;
        assert_eq!(ma, 400, "mat_khau sai: {mk_sai}");
    }

    for bat_sai in [json!("true"), json!(1), json!(null)] {
        let (ma, _, _) = goi(
            &app,
            yeu_cau("POST", "/api/trinh-duyet/man-hinh/bat-tat")
                .header(header::AUTHORIZATION, &auth),
            json!({ "bat": bat_sai }),
        )
        .await;
        assert_eq!(ma, 400, "bat sai: {bat_sai}");
    }

    let ten_dai = "a".repeat(101_usize);
    for ten_sai in [json!(""), json!("   "), json!("a\nb"), json!(ten_dai), json!(42)] {
        let (ma, _, _) = goi(
            &app,
            yeu_cau("POST", "/api/trinh-duyet/may-dang-nhap")
                .header(header::AUTHORIZATION, &auth),
            json!({ "ten": ten_sai }),
        )
        .await;
        assert_eq!(ma, 400, "ten sai: {ten_sai}");
    }

    for than_sai in [
        json!({ "loai": "" }),
        json!({ "loai": 123 }),
        json!({ "ho_so": "short" }),
        json!({ "ho_so": "ABCDEF0123456789" }),
        json!({ "url": "ftp://example.com" }),
        json!({ "url": "http://user:pass@example.com" }),
        json!({ "url": "http://example.com/a b" }),
    ] {
        let (ma, _, _) = goi(
            &app,
            yeu_cau("POST", "/api/trinh-duyet/may-dang-nhap/mo")
                .header(header::AUTHORIZATION, &auth),
            than_sai.clone(),
        )
        .await;
        assert_eq!(ma, 400, "mo sai: {than_sai}");
    }

    let (ma, _, _) = goi(
        &app,
        yeu_cau("POST", "/api/trinh-duyet/may-dang-nhap/khong-hop-le/ve")
            .header(header::AUTHORIZATION, &auth),
        json!({}),
    )
    .await;
    assert_eq!(ma, 400);

    let (ma, _, _) = goi(
        &app,
        yeu_cau("POST", &format!("/api/trinh-duyet/may-dang-nhap/{HO_SO_MAU}/dong"))
            .header(header::AUTHORIZATION, &auth),
        json!({ "giu_phien": "true" }),
    )
    .await;
    assert_eq!(ma, 400);

    // cookie-sang-module: module đích không tồn tại -> 404, trường không có nhan_cookie / sai miền -> 400.
    let (ma, _, _) = goi(
        &app,
        yeu_cau(
            "POST",
            &format!("/api/trinh-duyet/may-dang-nhap/{HO_SO_MAU}/cookie-sang-module"),
        )
        .header(header::AUTHORIZATION, &auth),
        json!({ "module_dich": "khong-ton-tai", "truong": "cookies" }),
    )
    .await;
    assert_eq!(ma, 404);

    let (ma, _, _) = goi(
        &app,
        yeu_cau(
            "POST",
            &format!("/api/trinh-duyet/may-dang-nhap/{HO_SO_MAU}/cookie-sang-module"),
        )
        .header(header::AUTHORIZATION, &auth),
        json!({ "module_dich": "gemini-web", "truong": "api_key" }),
    )
    .await;
    assert_eq!(ma, 400);

    let (ma, _, _) = goi(
        &app,
        yeu_cau(
            "POST",
            &format!("/api/trinh-duyet/may-dang-nhap/{HO_SO_MAU}/cookie-sang-module"),
        )
        .header(header::AUTHORIZATION, &auth),
        json!({ "module_dich": "gemini-web", "truong": "cookies", "mien": "example.com" }),
    )
    .await;
    assert_eq!(ma, 400);
}

#[tokio::test]
async fn luong_day_du_voi_mock_may_dang_nhap_step_up_bang_chung_tuoi_va_2fa() {
    let tam = ThuMucTam::tao();
    ghi_manifest_gemini_mau(&tam.0);
    let (mock_url, mock_state, mock_task) = khoi_dong_mock_dv().await;

    let app = tao_app(
        &tam.0,
        &[
            ("WEB2API_ADMIN_KEY", KHOA_QT_GIA),
            ("WEB2API_MAY_DANG_NHAP_URL", &mock_url),
            ("WEB2API_MAY_DANG_NHAP_KEY", KHOA_DV_GIA),
            ("WEB2API_TEST_CHO_PHEP_LOOPBACK", "1"),
        ],
    );

    let (admin_cookie, admin_csrf) = thiet_lap_admin(&app).await;

    // 1. Không cần step-up cho GET trang-thai.
    let (ma, dau, j_tt) = goi_rong(
        &app,
        yeu_cau("GET", "/api/trinh-duyet/mat-khau-vnc/trang-thai")
            .header(header::COOKIE, &admin_cookie),
    )
    .await;
    assert_eq!(ma, 200);
    assert_eq!(j_tt, json!({ "da_dat": false }));
    kiem_no_store(&dau, "trang-thai mat-khau-vnc");

    // 2. Chưa đặt mật khẩu -> POST /xem (có Bearer miễn step-up) trả 400.
    let bearer_auth = format!("Bearer {KHOA_QT_GIA}");
    let (ma, _, _) = goi_rong(
        &app,
        yeu_cau("POST", "/api/trinh-duyet/may-dang-nhap/xem")
            .header(header::AUTHORIZATION, &bearer_auth),
    )
    .await;
    assert_eq!(ma, 400);

    // 3. Phiên web chưa step-up bị chặn 403 trên PUT /mat-khau-vnc, POST /bat-tat, POST /xem.
    let (ma, _, j_su) = goi(
        &app,
        yeu_cau("PUT", "/api/trinh-duyet/mat-khau-vnc")
            .header(header::COOKIE, &admin_cookie)
            .header("x-csrf-token", &admin_csrf),
        json!({ "mat_khau": MK_VNC_MAU }),
    )
    .await;
    assert_eq!(ma, 403);
    assert_eq!(j_su["error"]["code"], "step_up_required");

    let (ma, _, _) = goi(
        &app,
        yeu_cau("POST", "/api/trinh-duyet/man-hinh/bat-tat")
            .header(header::COOKIE, &admin_cookie)
            .header("x-csrf-token", &admin_csrf),
        json!({ "bat": true }),
    )
    .await;
    assert_eq!(ma, 403);

    let (ma, _, _) = goi_rong(
        &app,
        yeu_cau("POST", "/api/trinh-duyet/may-dang-nhap/xem")
            .header(header::COOKIE, &admin_cookie)
            .header("x-csrf-token", &admin_csrf),
    )
    .await;
    assert_eq!(ma, 403);

    // 4. Xác nhận lại step-up -> đặt mật khẩu VNC thành công.
    xac_nhan_lai(&app, &admin_cookie, &admin_csrf).await;
    let (ma, dau, j_dat) = goi(
        &app,
        yeu_cau("PUT", "/api/trinh-duyet/mat-khau-vnc")
            .header(header::COOKIE, &admin_cookie)
            .header("x-csrf-token", &admin_csrf),
        json!({ "mat_khau": MK_VNC_MAU }),
    )
    .await;
    assert_eq!(ma, 200);
    assert_eq!(j_dat, json!({ "ok": true, "da_nap_lai": true }));
    kiem_no_store(&dau, "PUT mat-khau-vnc");

    let (ma, _, j_tt2) = goi_rong(
        &app,
        yeu_cau("GET", "/api/trinh-duyet/mat-khau-vnc/trang-thai")
            .header(header::COOKIE, &admin_cookie),
    )
    .await;
    assert_eq!(ma, 200);
    assert_eq!(j_tt2, json!({ "da_dat": true }));

    // 5. POST /mat-khau-vnc/hien: chặn Bearer, bắt mật khẩu tươi trên web session.
    let (ma, _, _) = goi(
        &app,
        yeu_cau("POST", "/api/trinh-duyet/mat-khau-vnc/hien")
            .header(header::AUTHORIZATION, &bearer_auth),
        json!({ "mat_khau": MK_ADMIN }),
    )
    .await;
    assert_eq!(ma, 401);

    let (ma, _, _) = goi(
        &app,
        yeu_cau("POST", "/api/trinh-duyet/mat-khau-vnc/hien")
            .header(header::COOKIE, &admin_cookie)
            .header("x-csrf-token", &admin_csrf),
        json!({ "mat_khau": "SaiMatKhauAdmin-123" }),
    )
    .await;
    assert_eq!(ma, 401);

    let (ma, dau, j_hien) = goi(
        &app,
        yeu_cau("POST", "/api/trinh-duyet/mat-khau-vnc/hien")
            .header(header::COOKIE, &admin_cookie)
            .header("x-csrf-token", &admin_csrf),
        json!({ "mat_khau": MK_ADMIN }),
    )
    .await;
    assert_eq!(ma, 200);
    assert_eq!(j_hien, json!({ "ok": true, "mat_khau": MK_VNC_MAU }));
    kiem_no_store(&dau, "POST mat-khau-vnc/hien");

    // 6. Bật/tắt và trạng thái màn hình noVNC.
    let (ma, _, j_bt) = goi(
        &app,
        yeu_cau("POST", "/api/trinh-duyet/man-hinh/bat-tat")
            .header(header::COOKIE, &admin_cookie)
            .header("x-csrf-token", &admin_csrf),
        json!({ "bat": true }),
    )
    .await;
    assert_eq!(ma, 200);
    assert_eq!(
        j_bt,
        json!({ "ok": true, "bat": true, "dang_chay": true, "da_ap_dung": true })
    );

    let (ma, dau, j_mh_tt) = goi_rong(
        &app,
        yeu_cau("GET", "/api/trinh-duyet/man-hinh/trang-thai")
            .header(header::COOKIE, &admin_cookie),
    )
    .await;
    assert_eq!(ma, 200);
    assert_eq!(
        j_mh_tt,
        json!({
            "ok": true,
            "bat": true,
            "dang_chay": true,
            "x11vnc": true,
            "websockify": true,
            "da_dat": true,
        })
    );
    kiem_no_store(&dau, "GET man-hinh/trang-thai");

    // 7. Mở xem và xin vé (đòi step-up vì chi_xem == true), đóng hồ sơ thu hồi cục bộ.
    let (ma, dau, j_xem) = goi_rong(
        &app,
        yeu_cau("POST", "/api/trinh-duyet/may-dang-nhap/xem")
            .header(header::COOKIE, &admin_cookie)
            .header("x-csrf-token", &admin_csrf),
    )
    .await;
    assert_eq!(ma, 200);
    kiem_no_store(&dau, "POST may-dang-nhap/xem");
    let hs1 = j_xem["ho_so"].as_str().unwrap().to_owned();
    let ve1 = j_xem["ve"].as_str().unwrap().to_owned();
    assert_eq!(hs1.len(), 24_usize);
    assert_eq!(j_xem["url"].as_str().unwrap(), format!("/novnc/dang-nhap?ve={ve1}"));

    // Phiên web mới chưa step-up gọi xin vé cho hồ sơ chi_xem phải bị 403.
    let (cookie_moi, csrf_moi) = j_cookie_tu_dang_nhap(&app, "admin-mau", MK_ADMIN).await;
    let (ma, _, j_ve_su) = goi_rong(
        &app,
        yeu_cau("POST", &format!("/api/trinh-duyet/may-dang-nhap/{hs1}/ve"))
            .header(header::COOKIE, &cookie_moi)
            .header("x-csrf-token", &csrf_moi),
    )
    .await;
    assert_eq!(ma, 403);
    assert_eq!(j_ve_su["error"]["code"], "step_up_required");

    // Phiên đã step-up xin vé thành công.
    let (ma, _, j_ve2) = goi_rong(
        &app,
        yeu_cau("POST", &format!("/api/trinh-duyet/may-dang-nhap/{hs1}/ve"))
            .header(header::COOKIE, &admin_cookie)
            .header("x-csrf-token", &admin_csrf),
    )
    .await;
    assert_eq!(ma, 200);
    assert_eq!(j_ve2["ho_so"].as_str().unwrap(), hs1);

    // Gọi /xem lần 2 thu hồi hồ sơ cũ.
    let (ma, _, j_xem2) = goi_rong(
        &app,
        yeu_cau("POST", "/api/trinh-duyet/may-dang-nhap/xem")
            .header(header::COOKIE, &admin_cookie)
            .header("x-csrf-token", &admin_csrf),
    )
    .await;
    assert_eq!(ma, 200);
    let hs2 = j_xem2["ho_so"].as_str().unwrap().to_owned();
    assert_ne!(hs1, hs2);

    let (ma, _, _) = goi_rong(
        &app,
        yeu_cau("POST", &format!("/api/trinh-duyet/may-dang-nhap/{hs1}/ve"))
            .header(header::AUTHORIZATION, &bearer_auth),
    )
    .await;
    assert_eq!(ma, 404);

    // Đóng hồ sơ hs2 -> thu hồi trước rồi trả 501 (may-dang-nhap thiếu trinh_duyet_dong).
    let (ma, _, _) = goi_rong(
        &app,
        yeu_cau("POST", &format!("/api/trinh-duyet/may-dang-nhap/{hs2}/dong"))
            .header(header::AUTHORIZATION, &bearer_auth),
    )
    .await;
    assert_eq!(ma, 501);

    let (ma, _, _) = goi_rong(
        &app,
        yeu_cau("POST", &format!("/api/trinh-duyet/may-dang-nhap/{hs2}/ve"))
            .header(header::AUTHORIZATION, &bearer_auth),
    )
    .await;
    assert_eq!(ma, 404);

    // Các tuyến thiếu phương thức trên may-dang-nhap trả 501 khi đã cấu hình.
    let duong_cookie_mau = format!("/api/trinh-duyet/may-dang-nhap/{HO_SO_MAU}/cookie-sang-module");
    for (pp, duong, than) in [
        ("GET", "/api/trinh-duyet/may-dang-nhap", json!({})),
        ("POST", "/api/trinh-duyet/may-dang-nhap", json!({ "ten": "Workspace 1" })),
        ("POST", "/api/trinh-duyet/may-dang-nhap/mo", json!({ "url": "https://example.com" })),
        (
            "POST",
            duong_cookie_mau.as_str(),
            json!({ "module_dich": "gemini-web", "truong": "cookies" }),
        ),
    ] {
        let (ma, _, _) = goi(
            &app,
            yeu_cau(pp, duong).header(header::AUTHORIZATION, &bearer_auth),
            than,
        )
        .await;
        assert_eq!(ma, 501, "may-dang-nhap đã cấu hình {pp} {duong}");
    }

    // 8. Ảnh màn hình JPEG + nosniff + no-store, 404 khi chưa mở, 502 khi dữ liệu hỏng.
    {
        mock_state.lock().unwrap().man_hinh_mode = 0_u8;
    }
    let (ma, dau, _) = ket_qua_raw(
        &app,
        yeu_cau("GET", "/api/trinh-duyet/may-dang-nhap/man-hinh")
            .header(header::AUTHORIZATION, &bearer_auth)
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(ma, 404);
    kiem_no_store(&dau, "man-hinh 404");

    {
        mock_state.lock().unwrap().man_hinh_mode = 2_u8;
    }
    let (ma, _, _) = ket_qua_raw(
        &app,
        yeu_cau("GET", "/api/trinh-duyet/may-dang-nhap/man-hinh")
            .header(header::AUTHORIZATION, &bearer_auth)
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(ma, 502);

    {
        mock_state.lock().unwrap().man_hinh_mode = 1_u8;
    }
    let (ma, dau, bytes) = ket_qua_raw(
        &app,
        yeu_cau("GET", "/api/trinh-duyet/may-dang-nhap/man-hinh")
            .header(header::AUTHORIZATION, &bearer_auth)
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(ma, 200);
    assert_eq!(bytes, JPEG_MAU);
    assert_eq!(dau[header::CONTENT_TYPE], "image/jpeg");
    assert_eq!(dau[header::X_CONTENT_TYPE_OPTIONS], "nosniff");
    kiem_no_store(&dau, "man-hinh jpeg");

    // 9. Ánh xạ lỗi thượng nguồn -> 502 cố định, không lộ bí mật nội bộ.
    {
        mock_state.lock().unwrap().loi_override = Some((403_u16, "tinh_nang_tat"));
    }
    let (ma, _, j_tat) = goi_rong(
        &app,
        yeu_cau("GET", "/api/trinh-duyet/man-hinh/trang-thai")
            .header(header::AUTHORIZATION, &bearer_auth),
    )
    .await;
    assert_eq!(ma, 502);
    assert!(!j_tat.to_string().contains("chi-tiet-noi-bo-bi-mat"));
    assert!(
        j_tat["error"]["message"]
            .as_str()
            .unwrap()
            .contains("tắt")
    );
    {
        mock_state.lock().unwrap().loi_override = Some((401_u16, "sai_khoa_dich_vu"));
    }
    let (ma, _, j_sai) = goi_rong(
        &app,
        yeu_cau("GET", "/api/trinh-duyet/man-hinh/trang-thai")
            .header(header::AUTHORIZATION, &bearer_auth),
    )
    .await;
    assert_eq!(ma, 502);
    assert!(
        j_sai["error"]["message"]
            .as_str()
            .unwrap()
            .contains("Khoá dịch vụ")
    );
    {
        mock_state.lock().unwrap().loi_override = None;
    }

    // 10. DELETE /api/trinh-duyet/phien.
    let (ma, dau, j_del) = goi_rong(
        &app,
        yeu_cau("DELETE", "/api/trinh-duyet/phien").header(header::AUTHORIZATION, &bearer_auth),
    )
    .await;
    assert_eq!(ma, 200);
    assert_eq!(j_del, json!({ "ok": true, "so_phien": 0 }));
    kiem_no_store(&dau, "DELETE phien mock");

    // Không cấp vé khi mã tài khoản sai kiểu hoặc rỗng.
    for id in [json!(123), json!(false), json!([]), json!({}), json!(""), json!("   ")] {
        let (ma, _, j) = goi(
            &app,
            yeu_cau("POST", "/api/trinh-duyet/may-dang-nhap/xem")
                .header(header::AUTHORIZATION, &bearer_auth),
            json!({ "tai_khoan_id": id }),
        )
        .await;
        assert_eq!(ma, 400);
        assert_eq!(j["error"]["type"], "invalid_request_error");
        assert_eq!(j["error"]["message"], "Trường «tai_khoan_id» phải là chuỗi không rỗng");
        assert!(j.get("ve").is_none());
    }

    // Đóng hồ sơ chỉ xem chỉ ghi nhận thu hồi quyền xem.
    let (ma, _, j) = goi(
        &app,
        yeu_cau("POST", "/api/trinh-duyet/may-dang-nhap/xem")
            .header(header::AUTHORIZATION, &bearer_auth),
        json!({ "tai_khoan_id": null }),
    )
    .await;
    assert_eq!(ma, 200);
    let ho_so = j["ho_so"].as_str().unwrap();
    // Đếm trước và sau khi đóng, không dựa vào mã hồ sơ có được ghi nguyên văn hay không.
    let dem_nhat_ky = || {
        let nhat_ky = doc_tat_ca_nhat_ky(&tam.0);
        let thu_hoi = nhat_ky
            .lines()
            .filter(|dong| {
                dong.contains(r#""hanh_dong":"thu_hoi_quyen_xem""#) && dong.contains(r#""ket_qua":"thanh_cong""#)
            })
            .count();
        let da_dong = nhat_ky.lines().filter(|dong| dong.contains(r#""hanh_dong":"dong""#)).count();
        (thu_hoi, da_dong)
    };
    let (thu_hoi_truoc, da_dong_truoc) = dem_nhat_ky();
    let (ma, _, j) = goi_rong(
        &app,
        yeu_cau("POST", &format!("/api/trinh-duyet/may-dang-nhap/{ho_so}/dong"))
            .header(header::AUTHORIZATION, &bearer_auth),
    )
    .await;
    assert_eq!(ma, 501);
    assert_eq!(j["error"]["type"], "not_implemented_error");
    assert_eq!(j["error"]["message"], "Quyền xem đã bị thu hồi. Hồ sơ chỉ xem không có trình duyệt riêng để đóng.");
    let (thu_hoi_sau, da_dong_sau) = dem_nhat_ky();
    assert_eq!(thu_hoi_sau, thu_hoi_truoc + 1, "thiếu nhật ký thu hồi quyền xem");
    assert_eq!(da_dong_sau, da_dong_truoc, "không được ghi là đã đóng");

    // 11. Kiểm tra 2FA trên POST /api/trinh-duyet/mat-khau-vnc/hien.
    let (ma, _, j_bd) = goi(
        &app,
        yeu_cau("POST", "/api/toi/2fa/bat-dau")
            .header(header::COOKIE, &admin_cookie)
            .header("x-csrf-token", &admin_csrf),
        json!({ "mat_khau": MK_ADMIN }),
    )
    .await;
    assert_eq!(ma, 200);
    let bi_mat_2fa = j_bd["bi_mat"].as_str().unwrap().to_owned();
    let buoc = buoc_totp_hien_tai();
    let ma_bat = sinh_totp_buoc(&bi_mat_2fa, buoc);
    let (ma, _, _) = goi(
        &app,
        yeu_cau("POST", "/api/toi/2fa/xac-nhan")
            .header(header::COOKIE, &admin_cookie)
            .header("x-csrf-token", &admin_csrf),
        json!({ "ma": ma_bat }),
    )
    .await;
    assert_eq!(ma, 200);

    // Đã bật 2FA: chỉ gửi mật khẩu bị 401 can_ma_2fa.
    let (ma, _, j_can) = goi(
        &app,
        yeu_cau("POST", "/api/trinh-duyet/mat-khau-vnc/hien")
            .header(header::COOKIE, &admin_cookie)
            .header("x-csrf-token", &admin_csrf),
        json!({ "mat_khau": MK_ADMIN }),
    )
    .await;
    assert_eq!(ma, 401);
    assert_eq!(j_can["error"]["code"], "can_ma_2fa");

    // Mã 2FA tươi (bước kế tiếp) -> 200.
    let ma_tuoi = sinh_totp_buoc(&bi_mat_2fa, buoc + 1_i64);
    let (ma, dau, j_hien_2fa) = goi(
        &app,
        yeu_cau("POST", "/api/trinh-duyet/mat-khau-vnc/hien")
            .header(header::COOKIE, &admin_cookie)
            .header("x-csrf-token", &admin_csrf),
        json!({ "ma_2fa": ma_tuoi }),
    )
    .await;
    assert_eq!(ma, 200);
    assert_eq!(j_hien_2fa, json!({ "ok": true, "mat_khau": MK_VNC_MAU }));
    kiem_no_store(&dau, "hien 2FA");

    // 12. Nhật ký không được chứa mật khẩu VNC hay khoá dịch vụ.
    let nhat_ky = doc_tat_ca_nhat_ky(&tam.0);
    assert!(!nhat_ky.contains(MK_VNC_MAU), "nhật ký lộ mật khẩu VNC");
    assert!(!nhat_ky.contains(KHOA_DV_GIA), "nhật ký lộ khoá dịch vụ");
    assert!(nhat_ky.contains("hien_mat_khau_vnc"));
    assert!(nhat_ky.contains("\"kenh\":\"trinh_duyet\""));

    mock_task.abort();
}

#[tokio::test]
async fn gioi_han_tan_suat_vnc_10_lan_60_giay_tra_429() {
    let tam = ThuMucTam::tao();
    let app = tao_app(&tam.0, &[("WEB2API_ADMIN_KEY", KHOA_QT_GIA)]);
    let bearer_auth = format!("Bearer {KHOA_QT_GIA}");

    for lan in 0_usize..10_usize {
        let (ma, dau, _) = match lan % 3_usize {
            0_usize => {
                goi(
                    &app,
                    yeu_cau("PUT", "/api/trinh-duyet/mat-khau-vnc")
                        .header(header::AUTHORIZATION, &bearer_auth),
                    json!({ "mat_khau": MK_VNC_MAU }),
                )
                .await
            }
            1_usize => {
                goi(
                    &app,
                    yeu_cau("POST", "/api/trinh-duyet/mat-khau-vnc/hien")
                        .header(header::AUTHORIZATION, &bearer_auth),
                    json!({}),
                )
                .await
            }
            _ => {
                goi(
                    &app,
                    yeu_cau("POST", "/api/trinh-duyet/man-hinh/bat-tat")
                        .header(header::AUTHORIZATION, &bearer_auth),
                    json!({ "bat": true }),
                )
                .await
            }
        };
        assert_ne!(ma, 429, "lần thứ {lan} chưa được chạm trần");
        kiem_no_store(&dau, "rate limit < 10");
    }

    let (ma, dau, j_429) = goi(
        &app,
        yeu_cau("PUT", "/api/trinh-duyet/mat-khau-vnc")
            .header(header::AUTHORIZATION, &bearer_auth),
        json!({ "mat_khau": MK_VNC_MAU }),
    )
    .await;
    assert_eq!(ma, 429);
    assert_eq!(j_429["error"]["type"], "rate_limit_error");
    assert_eq!(j_429["error"]["code"], 429);
    kiem_no_store(&dau, "rate limit 429");
}
