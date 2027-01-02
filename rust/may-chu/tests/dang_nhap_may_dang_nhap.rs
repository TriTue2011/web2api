#![forbid(unsafe_code)]
//! Đăng nhập web tự động qua dịch vụ `may-dang-nhap` (dịch vụ GIẢ cục bộ): Gemini, Grok, Claude, ChatGPT.
//! Kiểm: luồng onboard → trạng thái → mã 2FA → lưu phiên; leo thang quyền/IDOR; bí mật không lọt ra phản hồi;
//! URL dịch vụ bị chặn SSRF; trần thử mỗi giờ.

use std::collections::HashMap;
use std::fs;
use std::net::{Ipv4Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use axum::Router;
use axum::body::{Body, Bytes, to_bytes};
use axum::extract::{ConnectInfo, State};
use axum::http::{HeaderMap, Method, Request, StatusCode, Uri, header};
use axum::response::{IntoResponse, Response};
use base64::Engine as _;
use may_chu::cau_hinh::CauHinh;
use may_chu::kho_web::bam_sha256;
use may_chu::{AppState, tao_router};
use serde_json::{Value, json};
use tower::ServiceExt;

const KHOA_QT_GIA: &str = "AIzaSyKIEMNGHIEM-000000000000000000009";
const KHOA_KHACH_GIA: &str = "khoa-khach-gia-dang-nhap-001";
const KHOA_DV_GIA: &str = "khoa-dich-vu-gia-0001";
const MK_GIA: &str = "mat-khau-gia-RIENG-0001";
const TOTP_GIA: &str = "GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ";
const MODULE_DN: &str = "may-dang-nhap";

fn goc_kho() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap()
}

static KHOA_TM: Mutex<()> = Mutex::new(());

struct ThuMucTam(PathBuf);

impl ThuMucTam {
    fn tao() -> Self {
        static DEM: AtomicU64 = AtomicU64::new(0_u64);
        let _g = KHOA_TM.lock().unwrap_or_else(|e| e.into_inner());
        let so = DEM.fetch_add(1_u64, Ordering::Relaxed);
        let p = goc_kho()
            .join(".pytest-tmp-rust-dn-mdn")
            .join(format!("{}-{so}", std::process::id()));
        fs::create_dir_all(&p).unwrap();
        Self(p)
    }
}

impl Drop for ThuMucTam {
    fn drop(&mut self) {
        let _g = KHOA_TM.lock().unwrap_or_else(|e| e.into_inner());
        let _ = fs::remove_dir_all(&self.0);
        let _ = fs::remove_dir(goc_kho().join(".pytest-tmp-rust-dn-mdn"));
    }
}

fn ghi_tep(duong: &Path, noi_dung: &[u8]) {
    if let Some(cha) = duong.parent() {
        fs::create_dir_all(cha).unwrap();
    }
    fs::write(duong, noi_dung).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(duong, fs::Permissions::from_mode(0o600_u32));
    }
}

fn ma_tk_tu_email(email: &str) -> String {
    let bam = bam_sha256(email.trim().to_lowercase().as_bytes());
    format!("tk-{}", &bam[..16_usize])
}

fn cai_module_dn(data_dir: &Path) {
    let mf = json!({"id": MODULE_DN, "ten": "Máy đăng nhập", "tien_to": "mdn", "cung_cap": ["dang_nhap_trinh_duyet"]});
    ghi_tep(
        &data_dir.join(format!("modules/{MODULE_DN}/manifest.json")),
        serde_json::to_vec(&mf).unwrap().as_slice(),
    );
}

fn ghi_kho_tk(data_dir: &Path, ban_ghi: &[Value]) {
    let mut m = serde_json::Map::new();
    for b in ban_ghi {
        let id = ma_tk_tu_email(b["email"].as_str().unwrap());
        let mut b = b.clone();
        b["id"] = json!(id);
        m.insert(id, b);
    }
    ghi_tep(
        &data_dir.join("bi_mat/_tai_khoan_da_luu.json"),
        serde_json::to_vec(&Value::Object(m)).unwrap().as_slice(),
    );
}

/// Lưu qua API như người dùng (kho mã hoá), trả mã tài khoản.
async fn luu_tk(app: &Router, than: Value) -> String {
    let (ma, tho, b) = goi(app, yc_admin("POST", "/api/tai-khoan/da-luu"), Some(than)).await;
    assert_eq!(ma, StatusCode::OK, "{tho}");
    b["tai_khoan"]["id"].as_str().unwrap().to_owned()
}

// ── Dịch vụ giả ──────────────────────────────────────────────────────────────

#[derive(Default)]
struct Gia {
    /// Hàng đợi phản hồi theo «METHOD đường»: lấy phần tử đầu, còn một phần tử thì lặp lại.
    kich_ban: Mutex<HashMap<String, Vec<(u16, Value)>>>,
    /// (method, đường, Authorization, thân JSON)
    goi: Mutex<Vec<(String, String, String, Value)>>,
}

/// Bỏ phần băm email ở cuối tên hồ sơ để kịch bản viết được bằng tên đọc hiểu; cách đặt tên có test riêng.
fn bo_bam(duong: &str) -> String {
    duong.split('/').map(|d| d.split_once("--").filter(|(_, b)| b.len() == 12).map_or(d, |(a, _)| a)).collect::<Vec<_>>().join("/")
}

async fn tra_loi_gia(
    State(g): State<Arc<Gia>>,
    method: Method,
    uri: Uri,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let duong = bo_bam(uri.path());
    let khoa = format!("{method} {duong}");
    let auth = headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_owned();
    let mut than: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
    if let Some(p) = than["profile"].as_str().map(bo_bam) {
        than["profile"] = json!(p);
    }
    g.goi
        .lock()
        .unwrap()
        .push((method.to_string(), duong, auth.clone(), than));
    if auth != format!("Bearer {KHOA_DV_GIA}") {
        return (StatusCode::UNAUTHORIZED, axum::Json(json!({"detail": "sai khoá"}))).into_response();
    }
    let mut ks = g.kich_ban.lock().unwrap();
    let Some(hang) = ks.get_mut(&khoa) else {
        return (StatusCode::NOT_FOUND, axum::Json(json!({"detail": "không có"}))).into_response();
    };
    let (ma, v) = if hang.len() > 1 {
        hang.remove(0)
    } else {
        hang[0].clone()
    };
    (StatusCode::from_u16(ma).unwrap(), axum::Json(v)).into_response()
}

async fn dung_dich_vu_gia(kich_ban: Vec<(&str, u16, Value)>) -> (String, Arc<Gia>) {
    let g = Arc::new(Gia::default());
    {
        let mut ks = g.kich_ban.lock().unwrap();
        for (khoa, ma, v) in kich_ban {
            ks.entry(khoa.to_owned()).or_default().push((ma, v));
        }
    }
    let app = Router::new().fallback(tra_loi_gia).with_state(g.clone());
    let lis = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let cong = lis.local_addr().unwrap().port();
    tokio::spawn(async move {
        let _ = axum::serve(lis, app).await;
    });
    (format!("http://127.0.0.1:{cong}"), g)
}

fn tao_app(du_lieu: &Path, url_dv: Option<&str>) -> Router {
    let cau_hinh = CauHinh::tu_tra_cuu(|ten| match ten {
        "WEB2API_DATA" => Some(du_lieu.to_string_lossy().into_owned()),
        "WEB2API_ADMIN_KEY" => Some(KHOA_QT_GIA.to_owned()),
        "WEB2API_TEST_CHO_PHEP_LOOPBACK" => Some("1".to_owned()),
        "GROK_CLI_BIN" => Some("tat".to_owned()),
        "WEB2API_MAY_DANG_NHAP_URL" => url_dv.map(str::to_owned),
        "WEB2API_MAY_DANG_NHAP_KEY" => url_dv.map(|_| KHOA_DV_GIA.to_owned()),
        _ => None,
    });
    tao_router(AppState::moi(cau_hinh).unwrap())
}

fn yc(phuong_thuc: &str, duong: &str) -> axum::http::request::Builder {
    Request::builder()
        .method(phuong_thuc)
        .uri(duong)
        .header(header::HOST, "testserver")
        .extension(ConnectInfo(SocketAddr::from((Ipv4Addr::LOCALHOST, 12345_u16))))
}

fn yc_admin(phuong_thuc: &str, duong: &str) -> axum::http::request::Builder {
    yc(phuong_thuc, duong).header(header::AUTHORIZATION, format!("Bearer {KHOA_QT_GIA}"))
}

async fn goi(
    app: &Router,
    builder: axum::http::request::Builder,
    than: Option<Value>,
) -> (StatusCode, String, Value) {
    let req = match than {
        Some(v) => builder
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(v.to_string()))
            .unwrap(),
        None => builder.body(Body::empty()).unwrap(),
    };
    let resp = app.clone().oneshot(req).await.unwrap();
    let (parts, body) = resp.into_parts();
    let bytes = to_bytes(body, 1024_usize * 1024_usize).await.unwrap();
    let tho = String::from_utf8_lossy(&bytes).into_owned();
    let json = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    (parts.status, tho, json)
}

async fn dang_nhap(app: &Router, id: &str) -> (StatusCode, String, Value) {
    goi(
        app,
        yc_admin("POST", &format!("/api/tai-khoan/da-luu/{id}/dang-nhap")),
        Some(json!({ "module_id": MODULE_DN })),
    )
    .await
}

fn goi_den(g: &Gia, method: &str, duong: &str) -> Vec<Value> {
    g.goi
        .lock()
        .unwrap()
        .iter()
        .filter(|(m, d, _, _)| m == method && d == duong)
        .map(|(_, _, _, t)| t.clone())
        .collect()
}

fn doc_module_bi_mat(data_dir: &Path, id: &str) -> Value {
    let raw = fs::read(data_dir.join(format!("bi_mat/{id}.json"))).unwrap();
    serde_json::from_slice(&raw).expect("tệp bí mật module phải đọc được ở chế độ không khoá chính")
}

fn doc_so_ket_qua(data_dir: &Path, id: &str) -> Value {
    let raw = fs::read(data_dir.join("bi_mat/_tai_khoan_da_luu_ket_qua_dang_nhap.json")).unwrap();
    serde_json::from_slice::<Value>(&raw).unwrap()[id].clone()
}

fn jwt_gia(het_han_sau_giay: i64) -> String {
    let b = base64::engine::general_purpose::URL_SAFE_NO_PAD;
    let now = i64::try_from(
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs(),
    )
    .unwrap();
    format!(
        "{}.{}.chu-ky-gia",
        b.encode(br#"{"alg":"none"}"#),
        b.encode(json!({"exp": now + het_han_sau_giay}).to_string())
    )
}

// ── Gemini (Google) ─────────────────────────────────────────────────────────

#[tokio::test(flavor = "multi_thread")]
async fn gemini_thanh_cong_luu_cookie_thay_ban_cu_va_khong_lo_bi_mat() {
    let tam = ThuMucTam::tao();
    cai_module_dn(&tam.0);
    let email = "gem.nguoi-dung@example.com";
    ghi_kho_tk(
        &tam.0,
        &[json!({"email": email, "mat_khau": MK_GIA, "bi_mat": MK_GIA, "totp_secret": TOTP_GIA, "module_id": "gemini-web"})],
    );
    let (url, g) = dung_dich_vu_gia(vec![
        ("POST /v1/gemini-web/onboard", 200, json!({"ok": true, "state": "running"})),
        ("GET /v1/gemini-web/google-gem-nguoi-dung/onboard-status", 200, json!({"ok": true, "state": "success"})),
        (
            "GET /v1/gemini-web/google-gem-nguoi-dung/cookies",
            200,
            json!({"ok": true, "cookies": {"__Secure-1PSID": "psid-gia-111", "__Secure-1PSIDTS": "ts-gia-222", "SAPISID": "sap-gia-333"}}),
        ),
    ])
    .await;
    let app = tao_app(&tam.0, Some(&url));
    let id = ma_tk_tu_email(email);

    let (ma, tho, body) = dang_nhap(&app, &id).await;
    assert_eq!(ma, StatusCode::OK, "{tho}");
    assert_eq!(body["thanh_cong"], true, "{tho}");
    assert_eq!(body["can_nguoi"], false);
    for bi_mat in [MK_GIA, TOTP_GIA, "psid-gia-111", "sap-gia-333", KHOA_DV_GIA] {
        assert!(!tho.contains(bi_mat), "phản hồi lộ bí mật: {bi_mat}");
    }

    let onboard = goi_den(&g, "POST", "/v1/gemini-web/onboard");
    assert_eq!(onboard.len(), 1);
    assert_eq!(onboard[0]["profile"], "google-gem-nguoi-dung");
    assert_eq!(onboard[0]["email"], email);
    assert_eq!(g.goi.lock().unwrap()[0].2, format!("Bearer {KHOA_DV_GIA}"));

    let kho = doc_module_bi_mat(&tam.0, "gemini-web");
    let ds = kho["cookies"].as_array().unwrap();
    assert_eq!(ds.len(), 1);
    let ck = ds[0].as_str().unwrap();
    assert!(ck.contains("__Secure-1PSID=psid-gia-111") && ck.contains("SAPISID=sap-gia-333"));
    assert_eq!(doc_so_ket_qua(&tam.0, &id)["ket_qua"], "thanh_cong");

    // Đăng nhập lần hai thay đúng bản cũ của tài khoản này, không chồng thêm.
    g.kich_ban.lock().unwrap().insert(
        "GET /v1/gemini-web/google-gem-nguoi-dung/cookies".to_owned(),
        vec![(200, json!({"ok": true, "cookies": {"__Secure-1PSID": "psid-gia-999", "__Secure-1PSIDTS": "ts-gia-888", "SAPISID": "sap-gia-777"}}))],
    );
    let (_, tho, body) = dang_nhap(&app, &id).await;
    assert_eq!(body["thanh_cong"], true, "{tho}");
    let kho = doc_module_bi_mat(&tam.0, "gemini-web");
    let ds = kho["cookies"].as_array().unwrap();
    assert_eq!(ds.len(), 1, "phải thay bản cũ, không chồng");
    assert!(ds[0].as_str().unwrap().contains("psid-gia-999"));
}

#[tokio::test(flavor = "multi_thread")]
async fn gemini_thieu_cookie_psid_thi_khong_bao_thanh_cong() {
    let tam = ThuMucTam::tao();
    cai_module_dn(&tam.0);
    let email = "gem.thieu-psid@example.com";
    ghi_kho_tk(&tam.0, &[json!({"email": email, "mat_khau": MK_GIA, "module_id": "gemini-web"})]);
    let (url, _g) = dung_dich_vu_gia(vec![
        ("POST /v1/gemini-web/onboard", 200, json!({"ok": true, "state": "success"})),
        ("GET /v1/gemini-web/google-gem-thieu-psid/cookies", 200, json!({"ok": true, "cookies": {"SAPISID": "x"}})),
    ])
    .await;
    let app = tao_app(&tam.0, Some(&url));
    let (_, tho, body) = dang_nhap(&app, &ma_tk_tu_email(email)).await;
    assert_eq!(body["thanh_cong"], false, "{tho}");
    assert_eq!(body["ma_loi"], "thieu_cookie_psid");
    assert!(!tam.0.join("bi_mat/gemini-web.json").exists());
}

// ── Grok ────────────────────────────────────────────────────────────────────

#[tokio::test(flavor = "multi_thread")]
async fn grok_email_mat_khau_gui_cach_email_va_luu_phien() {
    let tam = ThuMucTam::tao();
    cai_module_dn(&tam.0);
    let email = "grok.nguoi@example.com";
    ghi_kho_tk(&tam.0, &[json!({"email": email, "mat_khau": MK_GIA, "module_id": "grok-web"})]);
    let (url, g) = dung_dich_vu_gia(vec![
        ("POST /v1/grok-web/onboard", 200, json!({"ok": true, "state": "success"})),
        ("GET /v1/grok-web/grok-grok-nguoi/session", 200, json!({"ok": true, "cookies": {"sso": "sso-gia-555"}})),
    ])
    .await;
    let app = tao_app(&tam.0, Some(&url));
    let (ma, tho, body) = dang_nhap(&app, &ma_tk_tu_email(email)).await;
    assert_eq!(ma, StatusCode::OK, "{tho}");
    assert_eq!(body["thanh_cong"], true, "{tho}");
    assert!(!tho.contains("sso-gia-555") && !tho.contains(MK_GIA));
    let onboard = goi_den(&g, "POST", "/v1/grok-web/onboard");
    assert_eq!(onboard[0]["method"], "email");
    assert_eq!(onboard[0]["password"], MK_GIA);
    let kho = doc_module_bi_mat(&tam.0, "grok-web");
    assert_eq!(
        kho["phien_dang_nhap_tu_dong"][email]["du_lieu"]["cookies"]["sso"],
        "sso-gia-555"
    );
}

// ── Claude ──────────────────────────────────────────────────────────────────

#[tokio::test(flavor = "multi_thread")]
async fn claude_qua_google_keo_cookie_gap_429_thi_thu_lai_va_luu_ca_hai_phien() {
    let tam = ThuMucTam::tao();
    cai_module_dn(&tam.0);
    let dich = "dich-thu-lai@example.test";
    let google = "google.chu@example.com";
    let id_google = ma_tk_tu_email(google);
    ghi_kho_tk(
        &tam.0,
        &[
            json!({"email": dich, "mat_khau": "", "module_id": "claude-web",
                   "dang_nhap_bang": "google", "tai_khoan_dnh_id": id_google}),
            json!({"email": google, "mat_khau": MK_GIA, "bi_mat": MK_GIA, "module_id": "gemini-web"}),
        ],
    );
    let (url, g) = dung_dich_vu_gia(vec![
        ("POST /v1/claude-web/onboard", 200, json!({"ok": true, "state": "success"})),
        ("GET /v1/gemini-web/google-google-chu/cookies", 429, json!({})),
        ("GET /v1/gemini-web/google-google-chu/cookies", 200, json!({
            "ok": true, "cookies": {"__Secure-1PSID": "p-moi", "__Secure-1PSIDTS": "t", "SAPISID": "s"}
        })),
        ("GET /v1/claude-web/google-google-chu/session", 200, json!({"session_key": "phien-gia"})),
    ])
    .await;
    let app = tao_app(&tam.0, Some(&url));
    let (ma, _, body) = dang_nhap(&app, &ma_tk_tu_email(dich)).await;
    assert_eq!(ma, StatusCode::OK);
    assert_eq!(body["thanh_cong"], true);
    assert_eq!(goi_den(&g, "GET", "/v1/gemini-web/google-google-chu/cookies").len(), 2);
    assert_eq!(goi_den(&g, "GET", "/v1/claude-web/google-google-chu/session").len(), 1);
    let gemini = doc_module_bi_mat(&tam.0, "gemini-web");
    assert!(gemini["cookie_dang_nhap_tu_dong"][google].as_str().unwrap().contains("__Secure-1PSID=p-moi"));
    let claude = doc_module_bi_mat(&tam.0, "claude-web");
    assert_eq!(claude["phien_dang_nhap_tu_dong"][dich]["du_lieu"]["session_key"], "phien-gia");
}

#[tokio::test(flavor = "multi_thread")]
async fn claude_qua_google_dung_tai_khoan_va_ho_so_cua_google_da_chon() {
    let tam = ThuMucTam::tao();
    cai_module_dn(&tam.0);
    let dich = "claude.dich@example.com";
    let google = "google.chu@example.com";
    let id_google = ma_tk_tu_email(google);
    ghi_kho_tk(
        &tam.0,
        &[
            json!({"email": dich, "mat_khau": "mk-dich-gia-0001", "bi_mat": "mk-dich-gia-0001", "module_id": "claude-web",
                   "dang_nhap_bang": "google", "tai_khoan_dnh_id": id_google}),
            json!({"email": google, "mat_khau": "mk-google-gia-0001", "bi_mat": "mk-google-gia-0001", "module_id": "gemini-web"}),
        ],
    );
    let (url, g) = dung_dich_vu_gia(vec![
        ("POST /v1/claude-web/onboard", 200, json!({"ok": true, "state": "success"})),
        ("GET /v1/claude-web/google-google-chu/session", 200, json!({"profile": "google-google-chu", "session_key": "sk-ant-gia-777", "email": google})),
    ])
    .await;
    let app = tao_app(&tam.0, Some(&url));
    let (ma, tho, body) = dang_nhap(&app, &ma_tk_tu_email(dich)).await;
    assert_eq!(ma, StatusCode::OK, "{tho}");
    assert_eq!(body["thanh_cong"], true, "{tho}");
    let onboard = goi_den(&g, "POST", "/v1/claude-web/onboard");
    assert_eq!(onboard[0]["profile"], "google-google-chu");
    assert_eq!(onboard[0]["email"], google);
    assert_eq!(onboard[0]["password"], "mk-google-gia-0001");
    assert!(!tho.contains("sk-ant-gia-777") && !tho.contains("mk-dich-gia-0001"));
    let kho = doc_module_bi_mat(&tam.0, "claude-web");
    assert_eq!(kho["phien_dang_nhap_tu_dong"][dich]["du_lieu"]["session_key"], "sk-ant-gia-777");
}

/// Hai tài khoản nhờ chung một Google thì chung hồ sơ trình duyệt: lượt của người sau không được tính cho người trước đang chờ mã.
#[tokio::test(flavor = "multi_thread")]
async fn ho_so_google_dung_chung_da_sang_luot_nguoi_khac_thi_khong_nhan_ket_qua_cua_ho() {
    let tam = ThuMucTam::tao();
    cai_module_dn(&tam.0);
    let (truoc, sau, google) = ("claude.truoc@example.com", "claude.sau@example.com", "google.chung@example.com");
    let id_google = ma_tk_tu_email(google);
    let nho = |email: &str| json!({"email": email, "mat_khau": MK_GIA, "bi_mat": MK_GIA, "module_id": "claude-web", "dang_nhap_bang": "google", "tai_khoan_dnh_id": id_google});
    ghi_kho_tk(&tam.0, &[nho(truoc), nho(sau), json!({"email": google, "mat_khau": MK_GIA, "bi_mat": MK_GIA, "module_id": "gemini-web"})]);
    let (url, _g) = dung_dich_vu_gia(vec![
        ("POST /v1/claude-web/onboard", 200, json!({"ok": true, "state": "need_code"})),
        ("POST /v1/claude-web/onboard", 200, json!({"ok": true, "state": "success"})),
        ("GET /v1/claude-web/google-google-chung/onboard-status", 200, json!({"ok": true, "state": "success", "message": "bước của người sau"})),
        ("GET /v1/claude-web/google-google-chung/session", 200, json!({"profile": "google-google-chung", "session_key": "sk-ant-gia-888", "email": google})),
    ])
    .await;
    let app = tao_app(&tam.0, Some(&url));
    let (_, tho, b) = dang_nhap(&app, &ma_tk_tu_email(truoc)).await;
    assert_eq!(b["cho_2fa"], true, "{tho}");
    let (_, tho, b) = dang_nhap(&app, &ma_tk_tu_email(sau)).await;
    assert_eq!(b["thanh_cong"], true, "{tho}");
    let duong = format!("/api/tai-khoan/da-luu/{}/dang-nhap-trang-thai?module_id={MODULE_DN}", ma_tk_tu_email(truoc));
    let (_, tho, b) = goi(&app, yc_admin("GET", &duong), None).await;
    assert_eq!((&b["giai_doan"], &b["buoc"]), (&json!("khong_co_luot"), &json!("")), "{tho}");
    let phien = doc_module_bi_mat(&tam.0, "claude-web")["phien_dang_nhap_tu_dong"].clone();
    assert!(phien[sau].is_object() && phien[truoc].is_null(), "phiên của người sau bị lưu cho người trước");
}

/// Tài khoản Google cho đăng nhập nhờ bị tạm dừng: giữa lượt thì đóng phiên và dừng, dừng từ trước thì không gửi gì của nó đi.
#[tokio::test(flavor = "multi_thread")]
async fn tam_dung_google_cho_nho_thi_luot_dang_nhap_dung_theo() {
    let tam = ThuMucTam::tao();
    cai_module_dn(&tam.0);
    let (dich, google) = ("claude.dich@example.com", "google.chu@example.com");
    for id in ["claude-web", "gemini-web"] {
        cai_module_chu(&tam.0, id);
    }
    let tt = "/v1/claude-web/google-google-chu/onboard-status";
    let (url, g) = dung_dich_vu_gia(vec![
        ("POST /v1/claude-web/onboard", 200, json!({"ok": true, "state": "running"})),
        (&format!("GET {tt}"), 200, json!({"ok": true, "state": "running"})),
        ("POST /v1/session/google-google-chu/close", 200, json!({"ok": true})),
    ])
    .await;
    let app = tao_app_ma_hoa(&tam.0, &url);
    let id_google = luu_tk(&app, json!({"email": google, "mat_khau": "mk-google-gia-0001", "module_id": "gemini-web"})).await;
    let id_dich = luu_tk(&app, json!({"email": dich, "module_id": "claude-web", "dang_nhap_bang": "google", "tai_khoan_dnh_id": id_google})).await;
    let luot = tokio::spawn({
        let (app, id) = (app.clone(), id_dich.clone());
        async move { dang_nhap(&app, &id).await }
    });
    for _ in 0..200 {
        if !goi_den(&g, "GET", tt).is_empty() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    }
    let duong = format!("/api/tai-khoan/da-luu/{id_google}/tam-dung");
    assert_eq!(goi(&app, yc_admin("POST", &duong), Some(json!({"tam_dung": true}))).await.0, StatusCode::OK);
    let (_, tho, body) = tokio::time::timeout(std::time::Duration::from_secs(20), luot).await.expect("lượt phải dừng").unwrap();
    assert_eq!(body["ma_loi"], "google_tam_dung", "{tho}");
    assert_eq!(goi_den(&g, "POST", "/v1/session/google-google-chu/close").len(), 1, "phải đóng phiên trình duyệt");

    let (_, tho, body) = dang_nhap(&app, &id_dich).await;
    assert_eq!(body["ma_loi"], "google_tam_dung", "{tho}");
    assert_eq!(goi_den(&g, "POST", "/v1/claude-web/onboard").len(), 1, "không gửi thêm lượt nào");
}

#[tokio::test(flavor = "multi_thread")]
async fn claude_chon_cach_ho_so_dung_dung_tai_khoan_google_do() {
    let tam = ThuMucTam::tao();
    cai_module_dn(&tam.0);
    let dich = "claude.hai@example.com";
    let google = "google.chu@example.com";
    let id_google = ma_tk_tu_email(google);
    ghi_kho_tk(
        &tam.0,
        &[
            json!({"email": dich, "mat_khau": "", "module_id": "claude-web",
                   "cach_dang_nhap": "google", "ho_so_google": id_google}),
            json!({"email": google, "mat_khau": "mk-google-gia-0001", "bi_mat": "mk-google-gia-0001", "module_id": "gemini-web"}),
        ],
    );
    let (url, g) = dung_dich_vu_gia(vec![
        ("POST /v1/claude-web/onboard", 200, json!({"ok": true, "state": "success"})),
        ("GET /v1/claude-web/google-google-chu/session", 200, json!({"profile": "google-google-chu", "session_key": "sk-ant-gia-777", "email": google})),
    ])
    .await;
    let app = tao_app(&tam.0, Some(&url));
    let (ma, tho, body) = dang_nhap(&app, &ma_tk_tu_email(dich)).await;
    assert_eq!(ma, StatusCode::OK, "{tho}");
    assert_eq!(body["thanh_cong"], true, "{tho}");
    let onboard = goi_den(&g, "POST", "/v1/claude-web/onboard");
    assert_eq!(onboard[0]["profile"], "google-google-chu");
    assert_eq!(onboard[0]["email"], google);
    assert_eq!(onboard[0]["password"], "mk-google-gia-0001");
    assert!(!tho.contains("sk-ant-gia-777") && !tho.contains("mk-dich-gia-0001"));
    let kho = doc_module_bi_mat(&tam.0, "claude-web");
    assert_eq!(kho["phien_dang_nhap_tu_dong"][dich]["du_lieu"]["session_key"], "sk-ant-gia-777");
    // Danh sách cho giao diện biết tài khoản này nhờ tài khoản nào và đang giữ vai gì trong bể.
    let (_, tho, ds) = goi(&app, yc_admin("GET", "/api/tai-khoan/da-luu"), None).await;
    let dong = |id: &str| ds["tai_khoan"].as_array().unwrap().iter().find(|t| t["id"] == id).cloned().unwrap();
    assert_eq!(dong(&ma_tk_tu_email(dich))["tai_khoan_goc"], id_google, "{tho}");
    assert_eq!(dong(&ma_tk_tu_email(dich))["vai_tro"], "dang_dung", "{tho}");
    assert_eq!(dong(&ma_tk_tu_email(dich))["nghi"], json!([]), "{tho}");
    assert_eq!(dong(&id_google)["tai_khoan_goc"], "", "{tho}");
}

#[tokio::test(flavor = "multi_thread")]
async fn claude_email_thang_khong_gui_mat_khau_cho_ma_roi_gui_ma_2fa() {
    let tam = ThuMucTam::tao();
    cai_module_dn(&tam.0);
    let email = "hop.thu.thu@example.com";
    ghi_kho_tk(
        &tam.0,
        &[json!({"email": email, "mat_khau": MK_GIA, "bi_mat": MK_GIA, "module_id": "claude-web", "dang_nhap_bang": "truc_tiep"})],
    );
    let (url, g) = dung_dich_vu_gia(vec![
        ("POST /v1/claude-web/onboard-email", 200, json!({"ok": true, "state": "need_code"})),
        ("GET /v1/claude-web/claude-hop-thu-thu/onboard-status", 200, json!({"ok": true, "state": "need_code", "message": "chờ mã"})),
        ("POST /v1/claude-web/claude-hop-thu-thu/onboard-2fa-code", 200, json!({"ok": true})),
    ])
    .await;
    let app = tao_app(&tam.0, Some(&url));
    let id = ma_tk_tu_email(email);

    let (_, tho, body) = dang_nhap(&app, &id).await;
    assert_eq!(body["cho_2fa"], true, "{tho}");
    assert_eq!(body["thanh_cong"], false);
    assert!(body["huong_dan"].as_str().unwrap().contains("email"));
    let onboard = goi_den(&g, "POST", "/v1/claude-web/onboard-email");
    assert!(onboard[0].get("password").is_none(), "đường email thẳng không được gửi mật khẩu");
    assert!(!tho.contains(MK_GIA));
    assert_eq!(doc_so_ket_qua(&tam.0, &id)["ket_qua"], "can_nguoi");

    // Tiến độ.
    let (ma, _, tt) = goi(
        &app,
        yc_admin("GET", &format!("/api/tai-khoan/da-luu/{id}/dang-nhap-trang-thai?module_id={MODULE_DN}")),
        None,
    )
    .await;
    assert_eq!(ma, StatusCode::OK);
    assert_eq!(tt["giai_doan"], "cho_2fa");
    assert_eq!(tt["cho_2fa"], true);

    // Mã sai định dạng: không gọi dịch vụ.
    let (_, _, sai) = goi(
        &app,
        yc_admin("POST", &format!("/api/tai-khoan/da-luu/{id}/ma-2fa")),
        Some(json!({"module_id": MODULE_DN, "ma": "12ab"})),
    )
    .await;
    assert_eq!(sai["thanh_cong"], false);
    assert_eq!(sai["ma_loi"], "ma_2fa_sai_dinh_dang");
    assert!(goi_den(&g, "POST", "/v1/claude-web/claude-hop-thu-thu/onboard-2fa-code").is_empty());

    // Mã đúng định dạng: tới dịch vụ đúng đường, đúng thân.
    let (ma, tho, ok) = goi(
        &app,
        yc_admin("POST", &format!("/api/tai-khoan/da-luu/{id}/ma-2fa")),
        Some(json!({"module_id": MODULE_DN, "ma": "123456"})),
    )
    .await;
    assert_eq!(ma, StatusCode::OK, "{tho}");
    assert_eq!(ok["thanh_cong"], true);
    assert_eq!(
        goi_den(&g, "POST", "/v1/claude-web/claude-hop-thu-thu/onboard-2fa-code"),
        vec![json!({"code": "123456"})]
    );
}

/// Lượt chờ mã 2FA (hoặc quá hạn chờ) kết thúc ở đường hỏi trạng thái: phiên phải được LƯU ở đó, đúng một lần.
#[tokio::test(flavor = "multi_thread")]
async fn nhap_ma_2fa_xong_thi_phien_duoc_luu_o_duong_hoi_trang_thai() {
    let tam = ThuMucTam::tao();
    cai_module_dn(&tam.0);
    let email = "grok.haibuoc@example.com";
    ghi_kho_tk(&tam.0, &[json!({"email": email, "mat_khau": MK_GIA, "bi_mat": MK_GIA, "module_id": "grok-web"})]);
    let phien = "/v1/grok-web/grok-grok-haibuoc/session";
    let (url, g) = dung_dich_vu_gia(vec![
        ("POST /v1/grok-web/onboard", 200, json!({"ok": true, "state": "need_code"})),
        ("GET /v1/grok-web/grok-grok-haibuoc/onboard-status", 200, json!({"ok": true, "state": "running"})),
        ("GET /v1/grok-web/grok-grok-haibuoc/onboard-status", 200, json!({"ok": true, "state": "success"})),
        ("POST /v1/grok-web/grok-grok-haibuoc/onboard-2fa-code", 200, json!({"ok": true})),
        (&format!("GET {phien}"), 200, json!({"ok": true, "cookies": {"sso": "gia-tri-gia"}})),
    ])
    .await;
    let app = tao_app(&tam.0, Some(&url));
    let id = ma_tk_tu_email(email);
    let (_, tho, b) = dang_nhap(&app, &id).await;
    assert_eq!(b["cho_2fa"], true, "{tho}");
    let (_, _, b) = goi(
        &app,
        yc_admin("POST", &format!("/api/tai-khoan/da-luu/{id}/ma-2fa")),
        Some(json!({"module_id": MODULE_DN, "ma": "123456"})),
    )
    .await;
    assert_eq!(b["thanh_cong"], true);
    let mut gd = Vec::new();
    for _ in 0..3 {
        let duong = format!("/api/tai-khoan/da-luu/{id}/dang-nhap-trang-thai?module_id={MODULE_DN}");
        gd.push(goi(&app, yc_admin("GET", &duong), None).await.2["giai_doan"].clone());
    }
    assert_eq!(gd, ["dang_chay", "thanh_cong", "thanh_cong"]);
    let luu = doc_module_bi_mat(&tam.0, "grok-web");
    assert_eq!(luu["phien_dang_nhap_tu_dong"][email]["du_lieu"]["cookies"]["sso"], "gia-tri-gia");
    assert_eq!(doc_so_ket_qua(&tam.0, &id)["ket_qua"], "thanh_cong");
    assert_eq!(goi_den(&g, "GET", phien).len(), 1, "chỉ lấy phiên một lần");
}

/// Người tích ô xác minh trong màn hình xem, dịch vụ tự làm nốt: phiên được lưu và chốt «cần người» được gỡ.
#[tokio::test(flavor = "multi_thread")]
async fn nguoi_xu_ly_xong_thi_luu_phien_va_go_chot() {
    let tam = ThuMucTam::tao();
    cai_module_dn(&tam.0);
    let email = "grok.tich@example.com";
    ghi_kho_tk(&tam.0, &[json!({"email": email, "mat_khau": MK_GIA, "bi_mat": MK_GIA, "module_id": "grok-web"})]);
    let (url, g) = dung_dich_vu_gia(vec![
        ("POST /v1/grok-web/onboard", 200, json!({"ok": true, "state": "need_manual"})),
        ("GET /v1/grok-web/grok-grok-tich/onboard-status", 200, json!({"ok": true, "state": "need_manual"})),
        ("GET /v1/grok-web/grok-grok-tich/onboard-status", 200, json!({"ok": true, "state": "running"})),
        ("GET /v1/grok-web/grok-grok-tich/onboard-status", 200, json!({"ok": true, "state": "success"})),
        ("GET /v1/grok-web/grok-grok-tich/session", 200, json!({"ok": true, "cookies": {"sso": "gia-tri-gia"}})),
    ])
    .await;
    let app = tao_app(&tam.0, Some(&url));
    let id = ma_tk_tu_email(email);
    let (_, tho, b) = dang_nhap(&app, &id).await;
    assert!(b["can_nguoi"] == true && tho.contains("Theo dõi trực tiếp"), "{tho}");
    let mut gd = Vec::new();
    for _ in 0..3 {
        let duong = format!("/api/tai-khoan/da-luu/{id}/dang-nhap-trang-thai?module_id={MODULE_DN}");
        gd.push(goi(&app, yc_admin("GET", &duong), None).await.2["giai_doan"].clone());
    }
    assert_eq!(gd, ["can_nguoi", "dang_chay", "thanh_cong"]);
    assert_eq!(doc_module_bi_mat(&tam.0, "grok-web")["phien_dang_nhap_tu_dong"][email]["du_lieu"]["cookies"]["sso"], "gia-tri-gia");
    // Chốt đã gỡ: lượt sau không kèm kiem_tra_lai vẫn tới được dịch vụ.
    dang_nhap(&app, &id).await;
    assert_eq!(goi_den(&g, "POST", "/v1/grok-web/onboard").len(), 2);
}

/// Trang báo xong nhưng phiên không lấy được thì giao diện không được báo «Đã đăng nhập».
#[tokio::test(flavor = "multi_thread")]
async fn hoi_trang_thai_khong_bao_thanh_cong_khi_chua_luu_duoc_phien() {
    let tam = ThuMucTam::tao();
    cai_module_dn(&tam.0);
    let email = "grok.hong@example.com";
    ghi_kho_tk(&tam.0, &[json!({"email": email, "mat_khau": MK_GIA, "bi_mat": MK_GIA, "module_id": "grok-web"})]);
    let (url, _g) = dung_dich_vu_gia(vec![
        ("GET /v1/grok-web/grok-grok-hong/onboard-status", 200, json!({"ok": true, "state": "success"})),
        ("GET /v1/grok-web/grok-grok-hong/session", 200, json!({"ok": true})),
    ])
    .await;
    let app = tao_app(&tam.0, Some(&url));
    let id = ma_tk_tu_email(email);
    let duong = format!("/api/tai-khoan/da-luu/{id}/dang-nhap-trang-thai?module_id={MODULE_DN}");
    let (_, tho, b) = goi(&app, yc_admin("GET", &duong), None).await;
    assert_eq!((&b["giai_doan"], &b["ma_loi"]), (&json!("loi"), &json!("phien_rong")), "{tho}");
}

#[tokio::test(flavor = "multi_thread")]
async fn chua_chay_luot_nao_thi_khong_bao_dang_chay() {
    let tam = ThuMucTam::tao();
    cai_module_dn(&tam.0);
    let email = "chua.chay@example.com";
    ghi_kho_tk(&tam.0, &[json!({"email": email, "mat_khau": MK_GIA, "module_id": "grok-web"})]);
    let (url, _g) = dung_dich_vu_gia(vec![("GET /v1/grok-web/grok-chua-chay/onboard-status", 200, json!({"state": "none", "message": "Chưa có phiên onboard"}))]).await;
    let duong = format!("/api/tai-khoan/da-luu/{}/dang-nhap-trang-thai?module_id={MODULE_DN}", ma_tk_tu_email(email));
    let (_, tho, b) = goi(&tao_app(&tam.0, Some(&url)), yc_admin("GET", &duong), None).await;
    assert_eq!(b["giai_doan"], "khong_co_luot", "{tho}");
}

// ── ChatGPT ─────────────────────────────────────────────────────────────────

#[tokio::test(flavor = "multi_thread")]
async fn chatgpt_mac_dinh_duong_openai_goc_token_con_han_thi_thanh_cong() {
    let tam = ThuMucTam::tao();
    cai_module_dn(&tam.0);
    let email = "gpt.nguoi@example.com";
    ghi_kho_tk(&tam.0, &[json!({"email": email, "mat_khau": MK_GIA, "module_id": "chatgpt-web"})]);
    let token = jwt_gia(86_400);
    let (url, g) = dung_dich_vu_gia(vec![
        ("POST /v1/openai-native/onboard", 200, json!({"ok": true, "state": "success"})),
        ("GET /v1/openai-native/openai-gpt-nguoi/token", 200, json!({"ok": true, "access_token": token})),
    ])
    .await;
    let app = tao_app(&tam.0, Some(&url));
    let (_, tho, body) = dang_nhap(&app, &ma_tk_tu_email(email)).await;
    assert_eq!(body["thanh_cong"], true, "{tho}");
    assert!(!tho.contains(&token));
    assert_eq!(goi_den(&g, "POST", "/v1/openai-native/onboard")[0]["profile"], "openai-gpt-nguoi");
    let kho = doc_module_bi_mat(&tam.0, "chatgpt-web");
    assert_eq!(kho["phien_dang_nhap_tu_dong"][email]["du_lieu"]["access_token"], token);
}

#[tokio::test(flavor = "multi_thread")]
async fn chatgpt_token_het_han_khong_duoc_bao_thanh_cong_gia() {
    let tam = ThuMucTam::tao();
    cai_module_dn(&tam.0);
    let email = "gpt.het-han@example.com";
    ghi_kho_tk(&tam.0, &[json!({"email": email, "mat_khau": MK_GIA, "module_id": "chatgpt-web"})]);
    let (url, _g) = dung_dich_vu_gia(vec![
        ("POST /v1/openai-native/onboard", 200, json!({"ok": true, "state": "success"})),
        ("GET /v1/openai-native/openai-gpt-het-han/token", 200, json!({"ok": true, "access_token": jwt_gia(-3_600)})),
    ])
    .await;
    let app = tao_app(&tam.0, Some(&url));
    let id = ma_tk_tu_email(email);
    let (_, tho, body) = dang_nhap(&app, &id).await;
    assert_eq!(body["thanh_cong"], false, "{tho}");
    assert_eq!(body["ma_loi"], "phien_chet");
    assert_eq!(body["can_nguoi"], true);
    assert!(!tam.0.join("bi_mat/chatgpt-web.json").exists(), "không lưu phiên đã chết");
    assert_eq!(doc_so_ket_qua(&tam.0, &id)["ket_qua"], "can_nguoi");
}

// ── Trạng thái cần người / lỗi ──────────────────────────────────────────────

#[tokio::test(flavor = "multi_thread")]
async fn captcha_va_xac_minh_dung_can_nguoi_khong_tu_vuot() {
    let tam = ThuMucTam::tao();
    cai_module_dn(&tam.0);
    let e1 = "cap.mot@example.com";
    let e2 = "cap.hai@example.com";
    ghi_kho_tk(
        &tam.0,
        &[
            json!({"email": e1, "mat_khau": MK_GIA, "module_id": "gemini-web"}),
            json!({"email": e2, "mat_khau": MK_GIA, "module_id": "gemini-web"}),
        ],
    );
    let (url, g) = dung_dich_vu_gia(vec![
        ("POST /v1/gemini-web/onboard", 200, json!({"ok": true, "state": "running"})),
        ("GET /v1/gemini-web/google-cap-mot/onboard-status", 200, json!({"ok": true, "state": "need_captcha"})),
        ("GET /v1/gemini-web/google-cap-hai/onboard-status", 200, json!({"ok": true, "state": "need_human", "error": "xac_minh_selfie"})),
    ])
    .await;
    let app = tao_app(&tam.0, Some(&url));

    let (_, _, b1) = dang_nhap(&app, &ma_tk_tu_email(e1)).await;
    assert_eq!(b1["can_nguoi"], true);
    assert_eq!(b1["ma_loi"], "gap_captcha");
    let (_, _, b2) = dang_nhap(&app, &ma_tk_tu_email(e2)).await;
    assert_eq!(b2["can_nguoi"], true);
    assert_eq!(b2["ma_loi"], "xac_minh_selfie");
    assert!(b2["huong_dan"].as_str().unwrap().contains("selfie"));
    // Không bao giờ lấy cookie khi chưa thành công.
    assert!(goi_den(&g, "GET", "/v1/gemini-web/google-cap-mot/cookies").is_empty());
    assert!(!tam.0.join("bi_mat/gemini-web.json").exists());
}

#[tokio::test(flavor = "multi_thread")]
async fn that_bai_va_tran_thu_moi_gio_chan_lan_thu_tu() {
    let tam = ThuMucTam::tao();
    cai_module_dn(&tam.0);
    let email = "tran.thu@example.com";
    ghi_kho_tk(&tam.0, &[json!({"email": email, "mat_khau": MK_GIA, "module_id": "grok-web"})]);
    let (url, g) = dung_dich_vu_gia(vec![
        ("POST /v1/grok-web/onboard", 200, json!({"ok": true, "state": "failed", "error": "bất kỳ"})),
    ])
    .await;
    let app = tao_app(&tam.0, Some(&url));
    let id = ma_tk_tu_email(email);
    for _ in 0..3 {
        let (_, _, b) = dang_nhap(&app, &id).await;
        assert_eq!(b["ma_loi"], "dang_nhap_that_bai");
        assert_eq!(b["thanh_cong"], false);
        assert_eq!(b["can_nguoi"], false);
    }
    let (_, _, b) = dang_nhap(&app, &id).await;
    assert_eq!(b["ma_loi"], "qua_tran_thu");
    assert_eq!(goi_den(&g, "POST", "/v1/grok-web/onboard").len(), 3, "lần thứ tư không được tới dịch vụ");
    let so = doc_so_ket_qua(&tam.0, &id);
    assert_eq!((&so["ket_qua"], &so["ma_loi"]), (&json!("that_bai"), &json!("dang_nhap_that_bai")), "lượt chưa thử không đè lý do hỏng thật");
}

// ── Cấu hình, SSRF, khoá dịch vụ ────────────────────────────────────────────

#[tokio::test(flavor = "multi_thread")]
async fn chua_cau_hinh_dich_vu_bao_can_nguoi_ro_rang() {
    let tam = ThuMucTam::tao();
    cai_module_dn(&tam.0);
    let email = "chua.cau-hinh@example.com";
    ghi_kho_tk(&tam.0, &[json!({"email": email, "mat_khau": MK_GIA, "module_id": "grok-web"})]);
    let app = tao_app(&tam.0, None);
    let (ma, _, b) = dang_nhap(&app, &ma_tk_tu_email(email)).await;
    assert_eq!(ma, StatusCode::OK);
    assert_eq!(b["ma_loi"], "chua_cau_hinh");
    assert_eq!(b["can_nguoi"], true);
}

#[tokio::test(flavor = "multi_thread")]
async fn url_dich_vu_la_dia_chi_metadata_bi_chan_ssrf() {
    let tam = ThuMucTam::tao();
    cai_module_dn(&tam.0);
    let email = "ssrf.thu@example.com";
    ghi_kho_tk(&tam.0, &[json!({"email": email, "mat_khau": MK_GIA, "module_id": "grok-web"})]);
    let app = tao_app(&tam.0, Some("http://169.254.169.254"));
    let (_, tho, b) = dang_nhap(&app, &ma_tk_tu_email(email)).await;
    assert_eq!(b["ma_loi"], "url_dich_vu_bi_chan", "{tho}");
    assert_eq!(b["thanh_cong"], false);
}

#[tokio::test(flavor = "multi_thread")]
async fn dich_vu_tu_choi_khoa_thi_bao_sai_khoa_khong_lo_bi_mat() {
    let tam = ThuMucTam::tao();
    cai_module_dn(&tam.0);
    let email = "sai.khoa@example.com";
    ghi_kho_tk(&tam.0, &[json!({"email": email, "mat_khau": MK_GIA, "module_id": "grok-web"})]);
    let (url, _g) = dung_dich_vu_gia(vec![(
        "POST /v1/grok-web/onboard",
        401,
        json!({"detail": format!("echo {MK_GIA}")}),
    )])
    .await;
    let app = tao_app(&tam.0, Some(&url));
    let (_, tho, b) = dang_nhap(&app, &ma_tk_tu_email(email)).await;
    assert_eq!(b["ma_loi"], "sai_khoa_dich_vu");
    assert!(!tho.contains(MK_GIA), "không được lặp lại nội dung phản hồi lỗi của dịch vụ");
}

// ── Quyền, IDOR, phạm vi ────────────────────────────────────────────────────

#[tokio::test(flavor = "multi_thread")]
async fn quyen_khong_khoa_401_khoa_khach_403_id_la_404_module_khac_van_chua_ho_tro() {
    let tam = ThuMucTam::tao();
    cai_module_dn(&tam.0);
    let email = "quyen.thu@example.com";
    ghi_kho_tk(&tam.0, &[json!({"email": email, "mat_khau": MK_GIA, "module_id": "grok-web"})]);
    ghi_tep(
        &tam.0.join("khoa_khach.json"),
        serde_json::to_vec(&json!({"khoa": [{"id": "kk_01", "nhan": "k", "bat": true, "pham_vi": ["chat"], "bam": bam_sha256(KHOA_KHACH_GIA.as_bytes())}]}))
            .unwrap()
            .as_slice(),
    );
    let (url, g) = dung_dich_vu_gia(vec![("POST /v1/grok-web/onboard", 200, json!({"ok": true, "state": "success"}))]).await;
    let app = tao_app(&tam.0, Some(&url));
    let id = ma_tk_tu_email(email);
    let duong = format!("/api/tai-khoan/da-luu/{id}/dang-nhap");

    let (ma, _, _) = goi(&app, yc("POST", &duong), Some(json!({"module_id": MODULE_DN}))).await;
    assert_eq!(ma, StatusCode::UNAUTHORIZED);
    let (ma, _, _) = goi(
        &app,
        yc("POST", &duong).header(header::AUTHORIZATION, format!("Bearer {KHOA_KHACH_GIA}")),
        Some(json!({"module_id": MODULE_DN})),
    )
    .await;
    assert_eq!(ma, StatusCode::FORBIDDEN);
    for (m, d, t) in [
        ("GET", format!("/api/tai-khoan/da-luu/{id}/dang-nhap-trang-thai?module_id={MODULE_DN}"), None),
        ("POST", format!("/api/tai-khoan/da-luu/{id}/ma-2fa"), Some(json!({"module_id": MODULE_DN, "ma": "123456"}))),
    ] {
        let (ma, _, _) = goi(&app, yc(m, &d), t.clone()).await;
        assert_eq!(ma, StatusCode::UNAUTHORIZED, "{m} {d}");
        let (ma, _, _) = goi(
            &app,
            yc(m, &d).header(header::AUTHORIZATION, format!("Bearer {KHOA_KHACH_GIA}")),
            t,
        )
        .await;
        assert_eq!(ma, StatusCode::FORBIDDEN, "{m} {d}");
    }
    assert!(g.goi.lock().unwrap().is_empty(), "không xác thực thì dịch vụ không bị chạm tới");

    // IDOR: id lạ.
    let (ma, _, b) = goi(
        &app,
        yc_admin("POST", "/api/tai-khoan/da-luu/tk-ffffffffffffffff/dang-nhap"),
        Some(json!({"module_id": MODULE_DN})),
    )
    .await;
    assert_eq!(ma, StatusCode::NOT_FOUND);
    assert_eq!(b["error"]["code"], "khong_tim_thay");
    assert!(g.goi.lock().unwrap().is_empty());

    // Module thực thi khác không dùng đường này (giữ hành vi cũ).
    cai_module_khac(&tam.0);
    let (ma, _, b) = goi(&app, yc_admin("POST", &duong), Some(json!({"module_id": "mod-khac"}))).await;
    assert_eq!(ma, StatusCode::BAD_GATEWAY);
    assert_eq!(b["error"]["code"], "chua_ho_tro");
    assert!(g.goi.lock().unwrap().is_empty());
}

fn cai_module_khac(data_dir: &Path) {
    let mf = json!({"id": "mod-khac", "ten": "Khác", "tien_to": "mk", "cung_cap": ["chat"]});
    ghi_tep(
        &data_dir.join("modules/mod-khac/manifest.json"),
        serde_json::to_vec(&mf).unwrap().as_slice(),
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn module_so_huu_la_khong_co_trong_bang_thi_can_nguoi_khong_goi_dich_vu() {
    let tam = ThuMucTam::tao();
    cai_module_dn(&tam.0);
    let email = "la.module@example.com";
    ghi_kho_tk(&tam.0, &[json!({"email": email, "mat_khau": MK_GIA, "module_id": "mot-module-la"})]);
    let (url, g) = dung_dich_vu_gia(vec![]).await;
    let app = tao_app(&tam.0, Some(&url));
    let (ma, _, b) = dang_nhap(&app, &ma_tk_tu_email(email)).await;
    assert_eq!(ma, StatusCode::OK);
    assert_eq!(b["can_nguoi"], true);
    assert_eq!(b["ma_loi"], "khong_ho_tro");
    assert!(g.goi.lock().unwrap().is_empty());
}

// ── Giao diện gửi module sở hữu, chốt cần người, trần thử, vòng kín tới nhà cung cấp ──

fn cai_module_chu(data_dir: &Path, id: &str) {
    let mf = json!({"id": id, "ten": id, "tien_to": "mc", "cung_cap": ["chat"]});
    ghi_tep(
        &data_dir.join(format!("modules/{id}/manifest.json")),
        serde_json::to_vec(&mf).unwrap().as_slice(),
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn giao_dien_gui_module_so_huu_van_vao_duong_moi_con_module_la_thi_khong() {
    let tam = ThuMucTam::tao();
    cai_module_chu(&tam.0, "grok-web");
    cai_module_chu(&tam.0, "mod-la");
    let email = "chon.module@example.com";
    ghi_kho_tk(&tam.0, &[json!({"email": email, "mat_khau": MK_GIA, "module_id": "grok-web"})]);
    let (url, g) = dung_dich_vu_gia(vec![
        ("POST /v1/grok-web/onboard", 200, json!({"ok": true, "state": "success"})),
        ("GET /v1/grok-web/grok-chon-module/session", 200, json!({"ok": true, "cookies": {"sso": "x-gia"}})),
    ])
    .await;
    let app = tao_app(&tam.0, Some(&url));
    let id = ma_tk_tu_email(email);
    // module_id = module sở hữu (không cần cài may-dang-nhap) → đường mới.
    let (ma, tho, b) = goi(
        &app,
        yc_admin("POST", &format!("/api/tai-khoan/da-luu/{id}/dang-nhap")),
        Some(json!({"module_id": "grok-web"})),
    )
    .await;
    assert_eq!(ma, StatusCode::OK, "{tho}");
    assert_eq!(b["thanh_cong"], true, "{tho}");
    // module_id là module khác, không phải module sở hữu cũng không phải máy đăng nhập → giữ chua_ho_tro.
    let (ma, _, b) = goi(
        &app,
        yc_admin("POST", &format!("/api/tai-khoan/da-luu/{id}/dang-nhap")),
        Some(json!({"module_id": "mod-la"})),
    )
    .await;
    assert_eq!(ma, StatusCode::BAD_GATEWAY);
    assert_eq!(b["error"]["code"], "chua_ho_tro");
    assert_eq!(goi_den(&g, "POST", "/v1/grok-web/onboard").len(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn sau_captcha_dat_chot_khong_ban_them_tru_khi_nguoi_bam_kiem_tra_lai() {
    let tam = ThuMucTam::tao();
    cai_module_dn(&tam.0);
    let email = "chot.captcha@example.com";
    ghi_kho_tk(&tam.0, &[json!({"email": email, "mat_khau": MK_GIA, "module_id": "gemini-web"})]);
    let (url, g) = dung_dich_vu_gia(vec![
        ("POST /v1/gemini-web/onboard", 200, json!({"ok": true, "state": "need_captcha"})),
    ])
    .await;
    let app = tao_app(&tam.0, Some(&url));
    let id = ma_tk_tu_email(email);

    let (_, _, b) = dang_nhap(&app, &id).await;
    assert_eq!(b["ma_loi"], "gap_captcha");
    assert_eq!(goi_den(&g, "POST", "/v1/gemini-web/onboard").len(), 1);

    // Bấm lại KHÔNG kèm kiem_tra_lai: chốt chặn, nhà cung cấp không bị chạm thêm.
    let (_, _, b) = dang_nhap(&app, &id).await;
    assert_eq!(b["thanh_cong"], false);
    assert_eq!(b["can_nguoi"], true);
    assert_eq!(goi_den(&g, "POST", "/v1/gemini-web/onboard").len(), 1, "chốt phải chặn lượt tự động");

    // Người bấm «Kiểm tra lại»: gỡ chốt, thử lại đúng một lượt.
    let (_, _, b) = goi(
        &app,
        yc_admin("POST", &format!("/api/tai-khoan/da-luu/{id}/dang-nhap")),
        Some(json!({"module_id": MODULE_DN, "kiem_tra_lai": true})),
    )
    .await;
    assert_eq!(b["ma_loi"], "gap_captcha");
    assert_eq!(goi_den(&g, "POST", "/v1/gemini-web/onboard").len(), 2);
}

#[tokio::test(flavor = "multi_thread")]
async fn loi_cau_hinh_cua_ta_khong_an_vao_tran_thu_moi_gio() {
    let tam = ThuMucTam::tao();
    cai_module_dn(&tam.0);
    let email = "cau.hinh-sau@example.com";
    ghi_kho_tk(&tam.0, &[json!({"email": email, "mat_khau": MK_GIA, "module_id": "grok-web"})]);
    let id = ma_tk_tu_email(email);
    let chua = tao_app(&tam.0, None);
    for _ in 0..5 {
        let (_, _, b) = dang_nhap(&chua, &id).await;
        assert_eq!(b["ma_loi"], "chua_cau_hinh");
    }
    // Sau khi anh điền cấu hình, lượt đầu tiên phải chạy được chứ không bị khoá một giờ.
    let (url, g) = dung_dich_vu_gia(vec![
        ("POST /v1/grok-web/onboard", 200, json!({"ok": true, "state": "success"})),
        ("GET /v1/grok-web/grok-cau-hinh-sau/session", 200, json!({"ok": true, "cookies": {"sso": "y-gia"}})),
    ])
    .await;
    let co = tao_app(&tam.0, Some(&url));
    let (_, tho, b) = dang_nhap(&co, &id).await;
    assert_eq!(b["thanh_cong"], true, "{tho}");
    assert_eq!(goi_den(&g, "POST", "/v1/grok-web/onboard").len(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn gemini_chi_co_psid_psidts_thi_khong_bao_thanh_cong_gia() {
    let tam = ThuMucTam::tao();
    cai_module_dn(&tam.0);
    let email = "chi.psid@example.com";
    ghi_kho_tk(&tam.0, &[json!({"email": email, "mat_khau": MK_GIA, "module_id": "gemini-web"})]);
    let (url, _g) = dung_dich_vu_gia(vec![
        ("POST /v1/gemini-web/onboard", 200, json!({"ok": true, "state": "success"})),
        ("GET /v1/gemini-web/google-chi-psid/cookies", 200, json!({"ok": true, "cookies": {"__Secure-1PSID": "a-gia", "__Secure-1PSIDTS": "b-gia"}})),
    ])
    .await;
    let app = tao_app(&tam.0, Some(&url));
    let (_, tho, b) = dang_nhap(&app, &ma_tk_tu_email(email)).await;
    assert_eq!(b["thanh_cong"], false, "{tho}");
    assert_eq!(b["ma_loi"], "cookie_chua_du");
    assert!(!tam.0.join("bi_mat/gemini-web.json").exists());
}

#[tokio::test(flavor = "multi_thread")]
async fn vong_kin_cookie_vua_luu_duoc_nha_cung_cap_gemini_nap_len() {
    use may_chu::gemini_web::GeminiWebProvider;
    let tam = ThuMucTam::tao();
    cai_module_dn(&tam.0);
    let email = "vong.kin@example.com";
    ghi_kho_tk(&tam.0, &[json!({"email": email, "mat_khau": MK_GIA, "module_id": "gemini-web"})]);
    let (url, _g) = dung_dich_vu_gia(vec![
        ("POST /v1/gemini-web/onboard", 200, json!({"ok": true, "state": "success"})),
        (
            "GET /v1/gemini-web/google-vong-kin/cookies",
            200,
            json!({"ok": true, "cookies": {"__Secure-1PSID": "psid-vk", "__Secure-1PSIDTS": "ts-vk", "SAPISID": "sap-vk", "NID": "nid-vk"}}),
        ),
    ])
    .await;
    let cau_hinh = CauHinh::tu_tra_cuu(|ten| match ten {
        "WEB2API_DATA" => Some(tam.0.to_string_lossy().into_owned()),
        "WEB2API_ADMIN_KEY" => Some(KHOA_QT_GIA.to_owned()),
        "WEB2API_TEST_CHO_PHEP_LOOPBACK" => Some("1".to_owned()),
        "GROK_CLI_BIN" => Some("tat".to_owned()),
        "WEB2API_MAY_DANG_NHAP_URL" => Some(url.clone()),
        "WEB2API_MAY_DANG_NHAP_KEY" => Some(KHOA_DV_GIA.to_owned()),
        "WEB2API_GEMINI_BAT_BUOC_COOKIE_DAY_DU" => Some("1".to_owned()),
        _ => None,
    });
    let state = AppState::moi(cau_hinh.clone()).unwrap();
    let app = tao_router(state.clone());
    let (_, tho, b) = dang_nhap(&app, &ma_tk_tu_email(email)).await;
    assert_eq!(b["thanh_cong"], true, "{tho}");

    // Dựng lại nhà cung cấp trên đúng thư mục dữ liệu (như khi khởi động lại máy chủ), bật «bắt buộc cookie đầy đủ».
    let ncc = GeminiWebProvider::khoi_tao(
        &cau_hinh,
        state.bo_giai_ma.as_ref());
    assert_eq!(ncc.trang_thai_cac_tai_khoan().len(), 1, "nhà cung cấp phải nạp được tài khoản vừa đăng nhập");
}

// ── Nạp nóng vào nhà cung cấp đang chạy ─────────────────────────────────────

struct NccGia {
    nhan: Arc<Mutex<Vec<Value>>>,
}

impl may_chu::nha_cung_cap::NhaCungCapChat for NccGia {
    fn id(&self) -> &str {
        "gemini-web"
    }
    fn ten(&self) -> &str {
        "giả"
    }
    fn tien_to(&self) -> &str {
        "gemini-web"
    }
    fn cung_cap(&self) -> Vec<String> {
        vec!["chat".to_owned()]
    }
    fn danh_sach_models(&self) -> Vec<may_chu::nha_cung_cap::ThongTinModel> {
        Vec::new()
    }
    fn chat<'a>(&'a self, _than: &'a Value, _stream: bool) -> may_chu::nha_cung_cap::BoxFutureChat<'a> {
        Box::pin(async { Err(may_chu::loi::LoiApi::new(501_u16, "giả", None, None)) })
    }
    fn nap_phien(&self, phien: &serde_json::Map<String, Value>) {
        self.nhan.lock().unwrap().push(Value::Object(phien.clone()));
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn dang_nhap_xong_nap_nong_cookie_vao_nha_cung_cap_thay_ban_cu_cua_chinh_tai_khoan() {
    let tam = ThuMucTam::tao();
    cai_module_dn(&tam.0);
    let email = "nap.nong@example.com";
    ghi_kho_tk(&tam.0, &[json!({"email": email, "mat_khau": MK_GIA, "module_id": "gemini-web"})]);
    let (url, g) = dung_dich_vu_gia(vec![
        ("POST /v1/gemini-web/onboard", 200, json!({"ok": true, "state": "success"})),
        (
            "GET /v1/gemini-web/google-nap-nong/cookies",
            200,
            json!({"ok": true, "cookies": {"__Secure-1PSID": "lan-1", "__Secure-1PSIDTS": "t1", "SAPISID": "s1"}}),
        ),
    ])
    .await;
    let cau_hinh = CauHinh::tu_tra_cuu(|ten| match ten {
        "WEB2API_DATA" => Some(tam.0.to_string_lossy().into_owned()),
        "WEB2API_ADMIN_KEY" => Some(KHOA_QT_GIA.to_owned()),
        "WEB2API_TEST_CHO_PHEP_LOOPBACK" => Some("1".to_owned()),
        "GROK_CLI_BIN" => Some("tat".to_owned()),
        "WEB2API_MAY_DANG_NHAP_URL" => Some(url.clone()),
        "WEB2API_MAY_DANG_NHAP_KEY" => Some(KHOA_DV_GIA.to_owned()),
        _ => None,
    });
    let mut state = AppState::moi(cau_hinh).unwrap();
    let nhan = Arc::new(Mutex::new(Vec::new()));
    let so = may_chu::nha_cung_cap::SoNhaCungCap::moi();
    so.dang_ky(Arc::new(NccGia { nhan: nhan.clone() }));
    state.nha_cung_cap = Arc::new(so);
    let app = tao_router(state);
    let id = ma_tk_tu_email(email);

    let (_, tho, b) = dang_nhap(&app, &id).await;
    assert_eq!(b["thanh_cong"], true, "{tho}");
    g.kich_ban.lock().unwrap().insert(
        "GET /v1/gemini-web/google-nap-nong/cookies".to_owned(),
        vec![(200, json!({"ok": true, "cookies": {"__Secure-1PSID": "lan-2", "__Secure-1PSIDTS": "t2", "SAPISID": "s2"}}))],
    );
    let (_, tho, b) = dang_nhap(&app, &id).await;
    assert_eq!(b["thanh_cong"], true, "{tho}");

    let ds = nhan.lock().unwrap().clone();
    assert_eq!(ds.len(), 2);
    for (i, d) in ds.iter().enumerate() {
        assert_eq!(d.as_object().unwrap().len(), 1);
        assert!(d[email].as_str().unwrap().contains(&format!("__Secure-1PSID=lan-{}", i + 1)), "{d}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn gemini_that_thay_dung_tai_khoan_cu_va_giu_tai_khoan_khac_khi_nap_nong() {
    use may_chu::gemini_web::GeminiWebProvider;
    use may_chu::nha_cung_cap::NhaCungCapChat as _;
    let tam = ThuMucTam::tao();
    ghi_tep(
        &tam.0.join("bi_mat/gemini-web.json"),
        serde_json::to_vec(&json!({"cookies": [
            "__Secure-1PSID=a-cu; __Secure-1PSIDTS=ta; SAPISID=sa",
            "__Secure-1PSID=b-khac; __Secure-1PSIDTS=tb; SAPISID=sb"
        ], "cookie_dang_nhap_tu_dong": {"a@example.com": "__Secure-1PSID=a-cu; __Secure-1PSIDTS=ta; SAPISID=sa"}}))
        .unwrap()
        .as_slice(),
    );
    let cau_hinh = CauHinh::tu_tra_cuu(|ten| match ten {
        "WEB2API_DATA" => Some(tam.0.to_string_lossy().into_owned()),
        "WEB2API_ADMIN_KEY" => Some(KHOA_QT_GIA.to_owned()),
        _ => None,
    });
    let state = AppState::moi(cau_hinh.clone()).unwrap();
    let ncc = GeminiWebProvider::khoi_tao(&cau_hinh, state.bo_giai_ma.as_ref());
    assert_eq!(ncc.trang_thai_cac_tai_khoan().len(), 2);
    let nap = |v: Value| ncc.nap_phien(v.as_object().unwrap());
    nap(json!({"a@example.com": "__Secure-1PSID=a-moi; __Secure-1PSIDTS=tn; SAPISID=sn"}));
    assert!(ncc.co_psidts_khop(0, "tn"));
    assert_eq!(ncc.trang_thai_cac_tai_khoan().len(), 2, "thay bản cũ, không chồng; tài khoản khác còn nguyên");
    // Cookie không có PSID thì không nạp.
    nap(json!({"a@example.com": "__Secure-1PSID=a-moi; __Secure-1PSIDTS=tn; SAPISID=sn", "c@example.com": "SAPISID=chi-mot-minh"}));
    assert_eq!(ncc.trang_thai_cac_tai_khoan().len(), 2);
    // Tài khoản đăng nhập tự động bị xoá thì thôi dùng; cookie khai tay còn nguyên.
    nap(json!({}));
    assert_eq!(ncc.trang_thai_cac_tai_khoan().len(), 1);
    assert!(ncc.co_psidts_khop(0, "tb"));
}

// ── Giao diện: form «Thêm tài khoản» chỉ hiện cách «Đăng nhập» khi module làm được ─────────────────

#[tokio::test(flavor = "multi_thread")]
async fn danh_sach_tinh_nang_bao_dang_nhap_tu_dong_theo_bang_duong_khong_theo_ten() {
    let tam = ThuMucTam::tao();
    // Dùng đúng manifest thật của kho để không dựng lại sai luật kiem_manifest.
    for id in ["chatgpt-web", "grok-web", "dich"] {
        let nguon = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../modules/{id}/manifest.json"));
        ghi_tep(
            &tam.0.join(format!("modules/{id}/manifest.json")),
            fs::read(&nguon).unwrap_or_else(|e| panic!("{}: {e}", nguon.display())).as_slice(),
        );
    }
    let app = tao_app(&tam.0, None);
    let (st, tho, b) = goi(&app, yc_admin("GET", "/api/tinh-nang"), None).await;
    assert_eq!(st, StatusCode::OK, "{tho}");
    let ds = b["modules"].as_array().unwrap_or_else(|| panic!("không có danh sách module: {tho}"));
    let tim = |id: &str| ds.iter().find(|m| m["id"] == id).unwrap_or_else(|| panic!("thiếu {id}: {tho}"));
    for id in ["chatgpt-web", "grok-web"] {
        assert_eq!(tim(id)["dang_nhap_tu_dong"], true, "{id}");
        let cach = if ["chatgpt-web", "claude-web", "grok-web"].contains(&id) { json!(["google", "email"]) } else { json!(["email"]) };
        assert_eq!(tim(id)["cach_dang_nhap_ho_tro"], cach, "{id}");
        assert_eq!(tim(id)["giu_tai_khoan_chung"], id == "gemini-web", "{id}");
    }
    assert_eq!(tim("dich")["dang_nhap_tu_dong"], false);
    assert_eq!(tim("dich")["cach_dang_nhap_ho_tro"], json!([]));
}

/// Nút «Theo dõi trực tiếp» chỉ hiện khi module khai `trinh_duyet_xem` đã liên kết. Dịch vụ đăng nhập tự nối, không ai cài.
#[tokio::test(flavor = "multi_thread")]
async fn may_dang_nhap_tu_noi_thi_duoc_bao_la_da_lien_ket() {
    for (url, dung) in [(Some("http://127.0.0.1:9"), true), (None, false)] {
        let tam = ThuMucTam::tao();
        for id in [MODULE_DN, "vnc-xa"] {
            let nguon = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../modules/{id}/manifest.json"));
            ghi_tep(&tam.0.join(format!("modules/{id}/manifest.json")), &fs::read(nguon).unwrap());
        }
        let app = tao_app(&tam.0, url);
        let (_, tho, b) = goi(&app, yc_admin("GET", "/api/tinh-nang"), None).await;
        let tim = |id: &str| b["modules"].as_array().unwrap().iter().find(|m| m["id"] == id).unwrap_or_else(|| panic!("thiếu {id}: {tho}"));
        assert_eq!(tim(MODULE_DN)["da_lien_ket"], dung);
        assert!(tim(MODULE_DN)["cung_cap"].as_array().unwrap().contains(&json!("trinh_duyet_xem")));
        assert_eq!(tim("vnc-xa")["da_lien_ket"], false);
    }
}

// ── Mã xác minh đọc từ Gmail ─────────────────────────────────────────────────

#[path = "chung_module/tls_gia.rs"]
#[allow(dead_code)]
mod tls_gia;

mod gmail_gia {
    use std::sync::{Arc, Mutex};

    use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufStream};

    use super::tls_gia;

    pub const MAT_KHAU: &str = "matkhauungdung01";

    /// Các thư trong hộp (UID là vị trí + 1) và mọi lệnh đã nhận. Mở hộp xong lần đầu thì thư `toi_sau` mới tới.
    pub struct Hop {
        pub thu: Mutex<Vec<String>>,
        pub toi_sau: Mutex<Vec<String>>,
        pub lenh: Mutex<Vec<String>>,
    }

    pub async fn dung(thu: Vec<String>, toi_sau: Vec<String>) -> (String, Arc<Hop>) {
        let hop = Arc::new(Hop { thu: Mutex::new(thu), toi_sau: Mutex::new(toi_sau), lenh: Mutex::default() });
        let nghe = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let goc = format!("https://127.0.0.1:{}", nghe.local_addr().unwrap().port());
        let (tls, h) = (tls_gia::nhan_tls().0, hop.clone());
        tokio::spawn(async move {
            while let Ok((s, _)) = nghe.accept().await {
                let (tls, h) = (tls.clone(), h.clone());
                tokio::spawn(async move { phuc_vu(BufStream::new(tls.accept(s).await.ok()?), h).await });
            }
        });
        (goc, hop)
    }

    async fn phuc_vu<S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin>(mut s: BufStream<S>, h: Arc<Hop>) -> Option<()> {
        async fn noi<S: tokio::io::AsyncWrite + tokio::io::AsyncRead + Unpin>(s: &mut BufStream<S>, c: &str) -> Option<()> {
            s.write_all(c.as_bytes()).await.ok()?;
            s.flush().await.ok()
        }
        noi(&mut s, "* OK gia\r\n").await?;
        let mut d = String::new();
        let mut khoi = String::new();
        for _ in 0..2 {
            d.clear();
            s.read_line(&mut d).await.ok()?;
            let n: usize = d.trim_end().rsplit_once('{')?.1.trim_end_matches('}').parse().ok()?;
            noi(&mut s, "+ moi\r\n").await?;
            let mut b = vec![0; n];
            s.read_exact(&mut b).await.ok()?;
            khoi = String::from_utf8(b).ok()?;
        }
        d.clear();
        s.read_line(&mut d).await.ok()?;
        if khoi != MAT_KHAU {
            return noi(&mut s, "a0 NO sai\r\n").await;
        }
        noi(&mut s, "a0 OK vao\r\n").await?;
        loop {
            d.clear();
            if s.read_line(&mut d).await.ok()? == 0 {
                return Some(());
            }
            let (nhan, lenh) = d.trim_end().split_once(' ')?;
            let so = |c: &str| c.split(|c: char| !c.is_ascii_digit()).find(|t| !t.is_empty()).and_then(|n| n.parse::<usize>().ok()).unwrap_or(0);
            let ra = {
                h.lenh.lock().unwrap().push(lenh.to_string());
                let mut thu = h.thu.lock().unwrap();
                if lenh.starts_with("EXAMINE") {
                    let n = thu.len();
                    thu.append(&mut h.toi_sau.lock().unwrap());
                    format!("* {n} EXISTS\r\n* OK [UIDVALIDITY 7] x\r\n* OK [UIDNEXT {}] x\r\n", n + 1)
                } else if let Some(c) = lenh.strip_prefix("UID SEARCH UID ") {
                    let ds: Vec<String> = (1..=thu.len()).filter(|u| *u >= so(c) || *u == thu.len()).map(|u| u.to_string()).collect();
                    format!("* SEARCH {}\r\n", ds.join(" "))
                } else if let Some(c) = lenh.strip_prefix("UID FETCH ") {
                    let t = &thu[so(c) - 1];
                    if c.contains("SIZE") { format!("* 1 FETCH (RFC822.SIZE {})\r\n", t.len()) } else { format!("* 1 FETCH (BODY[] {{{}}}\r\n{t})\r\n", t.len()) }
                } else {
                    String::new()
                }
            };
            noi(&mut s, &format!("{ra}{nhan} OK xong\r\n")).await?;
        }
    }
}

/// Thư mã xác minh như Gmail giao: dấu xác nhận người gửi do Gmail ghi, rồi tới các dòng của người gửi.
fn thu_ma(toi: &str, tu_mien: &str, xac_nhan: &str, ma: &str) -> String {
    format!(
        "Authentication-Results: mx.google.com; dmarc={xac_nhan} header.from={tu_mien}\r\nFrom: Claude <no-reply@{tu_mien}>\r\nTo: {toi}\r\n\
         Subject: Dang nhap\r\nContent-Type: text/html; charset=utf-8\r\n\r\n<p style=\"color:#333333\">Ma:</p><div>{ma}</div><p>Het han sau 10 phut</p>\r\n"
    )
}

async fn cai_doc_ma(app: &Router, goc: &str, mk: &str) -> (StatusCode, String, Value) {
    let ch = json!({"cau_hinh": {"email": "hopthuthu@gmail.com", "mat_khau_ung_dung": mk, "goc_thu": goc}});
    goi(app, yc_admin("POST", "/api/modules/doc-ma-hop-thu/cai"), Some(ch)).await
}

#[tokio::test(flavor = "multi_thread")]
async fn luu_muse_khong_can_mat_khau_con_grok_thi_can() {
    let tam = ThuMucTam::tao();
    cai_module_chu(&tam.0, "muse2api");
    cai_module_chu(&tam.0, "grok-web");
    let app = tao_app_ma_hoa(&tam.0, "http://127.0.0.1:9");
    let luu = async |module: &str| {
        let than = json!({"email": "moi@example.com", "module_id": module, "cach_dang_nhap": "email"});
        goi(&app, yc_admin("POST", "/api/tai-khoan/da-luu"), Some(than)).await
    };
    assert_eq!((luu("muse2api").await.0, luu("grok-web").await.0), (StatusCode::OK, StatusCode::BAD_REQUEST));
}

/// Đã lưu tài khoản Meta cho Muse thì thêm meta.ai chỉ cần email; không lấy mật khẩu của email khác.
#[tokio::test(flavor = "multi_thread")]
async fn meta_ai_dung_mat_khau_da_luu_cho_muse_cung_email() {
    let tam = ThuMucTam::tao();
    cai_module_dn(&tam.0);
    for id in ["muse2api", "meta-ai"] {
        cai_module_chu(&tam.0, id);
    }
    // Cùng email ở hai nhóm nên hai bản ghi khác mã, tính theo email và nhóm.
    let ma = |email: &str, nhom: &str| format!("tk-{}", &bam_sha256(format!("{email}\0{nhom}").as_bytes())[..16]);
    let kho: serde_json::Map<String, Value> = [("khac@example.com", "mk-khac", "muse2api", "muse"), ("chu@example.com", "mk-muse", "muse2api", "muse"), ("chu@example.com", "", "meta-ai", "meta")]
        .iter()
        .map(|(email, mk, module, nhom)| {
            let id = ma(email, nhom);
            (id.clone(), json!({"id": id, "email": email, "mat_khau": mk, "module_id": module, "phan_vung": nhom, "cach_dang_nhap": "email"}))
        })
        .collect();
    ghi_tep(&tam.0.join("bi_mat/_tai_khoan_da_luu.json"), Value::Object(kho).to_string().as_bytes());
    let (url, g) = dung_dich_vu_gia(vec![("POST /v1/meta-ai/onboard", 200, json!({"ok": true, "state": "failed"}))]).await;
    let app = tao_app(&tam.0, Some(&url));
    let kq = dang_nhap(&app, &ma("chu@example.com", "meta")).await;
    let gui = goi_den(&g, "POST", "/v1/meta-ai/onboard");
    assert_eq!(gui.len(), 1, "{kq:?}");
    assert_eq!((gui[0]["email"].as_str(), gui[0]["password"].as_str()), (Some("chu@example.com"), Some("mk-muse")));
}

/// Địa chỉ Gmail không nói lên cách đăng nhập ChatGPT: vào thẳng trang ChatGPT, không gửi mật khẩu của nó cho Google. Chỉ khi ChatGPT đòi mã
/// trong thư mới mở Gmail, và chỉ bằng phiên Google đã lưu sẵn.
#[tokio::test(flavor = "multi_thread")]
async fn chatgpt_dung_dia_chi_gmail_thi_khong_dang_nhap_google_truoc() {
    // (có tài khoản Google cùng địa chỉ, dịch vụ báo gì, số lần mở Gmail, mã được điền)
    let ca = [
        ("a", false, json!({"ok": true, "state": "need_code", "ma_qua_email": true}), false),
        ("b", true, json!({"ok": true, "state": "success"}), false),
        ("c", true, json!({"ok": true, "state": "need_code", "ma_qua_email": false}), false),
        ("d", true, json!({"ok": true, "state": "need_code", "ma_qua_email": true}), true),
        // Tài khoản Google đó đang tạm dừng: để người dùng tự nhập mã.
        ("e-dung", true, json!({"ok": true, "state": "need_code", "ma_qua_email": true}), false),
    ];
    for (ten, co_google, bao, mo_gmail) in ca {
        let tam = ThuMucTam::tao();
        cai_module_dn(&tam.0);
        cai_module_chu(&tam.0, "chatgpt-web");
        let email = format!("thang.vao.{ten}@gmail.com");
        cai_module_chu(&tam.0, "gemini-web");
        let hs = format!("thang-vao-{ten}");
        let doc_ma = format!("/v1/google/google-{hs}/ma-xac-minh");
        let (tt, ma2) = (format!("GET /v1/openai-native/openai-{hs}/onboard-status"), format!("/v1/openai-native/openai-{hs}/onboard-2fa-code"));
        let (url, g) = dung_dich_vu_gia(vec![
            (&format!("POST {doc_ma}"), 200, json!({"ma": "246810"})),
            ("POST /v1/gemini-web/onboard", 200, json!({"ok": true, "state": "success"})),
            ("POST /v1/openai-native/onboard", 200, json!({"ok": true, "state": "running"})),
            (&tt, 200, bao),
            (&tt, 200, json!({"ok": true, "state": "failed"})),
            (&format!("POST {ma2}"), 200, json!({"ok": true})),
        ])
        .await;
        let truoc = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs();
        let app = tao_app_ma_hoa(&tam.0, &url);
        if co_google {
            let gg = luu_tk(&app, json!({"email": email, "mat_khau": "mk-google-gia-0002", "module_id": "gemini-web"})).await;
            if ten == "e-dung" {
                assert_eq!(goi(&app, yc_admin("POST", &format!("/api/tai-khoan/da-luu/{gg}/tam-dung")), Some(json!({"tam_dung": true}))).await.0, StatusCode::OK);
            }
        }
        let id = luu_tk(&app, json!({"email": email, "mat_khau": MK_GIA, "module_id": "chatgpt-web", "cach_dang_nhap": "email"})).await;
        dang_nhap(&app, &id).await;
        assert_eq!(goi_den(&g, "POST", "/v1/openai-native/onboard").len(), 1, "{ten}");
        assert!(goi_den(&g, "POST", "/v1/gemini-web/onboard").is_empty(), "{ten}: không được đăng nhập Google");
        let doc = goi_den(&g, "POST", &doc_ma);
        assert_eq!(!doc.is_empty(), mo_gmail, "{ten}: chỉ mở Gmail khi ChatGPT đòi mã trong thư");
        assert!(doc.iter().all(|d| d["tu"].as_u64().is_some_and(|t| t.abs_diff(truoc) <= 2)), "{ten}: mốc thư là lúc bắt đầu lượt: {doc:?}");
        assert_eq!(goi_den(&g, "POST", &ma2).len(), usize::from(mo_gmail), "{ten}");
    }
}

/// ChatGPT khoá tài khoản: đăng nhập bằng email thì xoá, địa chỉ là Gmail cũng xoá. Đăng nhập qua Google thì giữ Gmail nhưng khoá hẳn
/// đường ChatGPT: không bật lại, không đăng nhập lại, lưu đè cũng không mở; hộp thư Gmail vẫn dùng bình thường.
#[tokio::test(flavor = "multi_thread")]
async fn chatgpt_khoa_tai_khoan_thi_xoa_neu_dang_nhap_bang_email_va_khoa_han_neu_qua_google() {
    let tam = ThuMucTam::tao();
    cai_module_dn(&tam.0);
    for id in ["chatgpt-web", "gemini-web"] {
        cai_module_chu(&tam.0, id);
    }
    let khoa = json!({"ok": true, "state": "failed", "error": "x", "error_code": "account_deactivated"});
    let (url, g) = dung_dich_vu_gia(vec![("POST /v1/openai-native/onboard", 200, khoa.clone()), ("POST /v1/chatgpt/onboard", 200, khoa)]).await;
    let app = tao_app_ma_hoa(&tam.0, &url);
    let bang_email = luu_tk(&app, json!({"email": "bi.khoa.a@gmail.com", "mat_khau": MK_GIA, "module_id": "chatgpt-web", "cach_dang_nhap": "email"})).await;
    let hop_thu = luu_tk(&app, json!({"email": "bi.khoa.b@gmail.com", "mat_khau": "mk-google-gia-0003", "module_id": "gemini-web"})).await;
    let than = json!({"email": "bi.khoa.b@gmail.com", "module_id": "chatgpt-web", "cach_dang_nhap": "google", "ho_so_google": hop_thu});
    let qua_google = luu_tk(&app, than.clone()).await;
    let xem = async || {
        let (_, tho, ds) = goi(&app, yc_admin("GET", "/api/tai-khoan/da-luu"), None).await;
        let cac = ds["tai_khoan"].as_array().unwrap_or_else(|| panic!("{tho}")).clone();
        [&bang_email, &qua_google, &hop_thu].map(|id| cac.iter().find(|t| t["id"] == **id).map(|t| (t["bi_cam"] == true, t["trang_thai"] == "tam_dung")))
    };
    dang_nhap(&app, &bang_email).await;
    dang_nhap(&app, &qua_google).await;
    let mong = [None, Some((true, true)), Some((false, false))];
    assert_eq!(xem().await, mong);

    let (ma, _, b) = goi(&app, yc_admin("POST", &format!("/api/tai-khoan/da-luu/{qua_google}/tam-dung")), Some(json!({"tam_dung": false}))).await;
    assert_eq!((ma, &b["error"]["code"]), (StatusCode::CONFLICT, &json!("tai_khoan_bi_cam")));
    let mut mo = than;
    mo["trang_thai"] = json!("");
    luu_tk(&app, mo).await;
    dang_nhap(&app, &qua_google).await;
    assert_eq!(xem().await, mong, "lưu đè không mở khoá");
    assert_eq!(goi_den(&g, "POST", "/v1/chatgpt/onboard").len(), 1, "đã khoá thì không mở trình duyệt nữa");
}

/// Người dùng đóng trang khi lượt còn chạy: lượt vẫn đi hết và kết quả vẫn vào sổ (đo thật 27/12/2026: trước đó mất kết quả).
#[tokio::test(flavor = "multi_thread")]
async fn dong_trang_giua_chung_thi_luot_van_chay_het() {
    let tam = ThuMucTam::tao();
    cai_module_dn(&tam.0);
    cai_module_chu(&tam.0, "chatgpt-web");
    let tt = "GET /v1/openai-native/openai-dong-trang/onboard-status";
    let (url, g) = dung_dich_vu_gia(vec![
        ("POST /v1/openai-native/onboard", 200, json!({"ok": true, "state": "running"})),
        (tt, 200, json!({"ok": true, "state": "running"})),
        (tt, 200, json!({"ok": true, "state": "failed", "error": "x", "error_code": "account_deactivated"})),
    ])
    .await;
    let app = tao_app_ma_hoa(&tam.0, &url);
    let id = luu_tk(&app, json!({"email": "dong.trang@gmail.com", "mat_khau": MK_GIA, "module_id": "chatgpt-web", "cach_dang_nhap": "email"})).await;
    let goi_dn = dang_nhap(&app, &id);
    tokio::select! {
        _ = goi_dn => panic!("lượt phải còn đang chạy khi đóng trang"),
        () = async { while goi_den(&g, "POST", "/v1/openai-native/onboard").is_empty() { tokio::time::sleep(std::time::Duration::from_millis(5)).await } } => {}
    }
    for _ in 0..300 {
        let (_, _, ds) = goi(&app, yc_admin("GET", "/api/tai-khoan/da-luu"), None).await;
        if ds["tai_khoan"].as_array().is_some_and(Vec::is_empty) {
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    panic!("đóng trang thì kết quả «bị khoá» bị mất, tài khoản vẫn còn");
}

/// Mở màn hình từ một tài khoản thì đúng cửa sổ của tài khoản đó được đưa lên trước; lượt vừa cần người cũng tự đưa cửa sổ của nó lên.
/// Tài khoản không có thật thì không gọi gì; không khoá hay khoá khách thì bị chặn trước đó.
#[tokio::test(flavor = "multi_thread")]
async fn mo_man_hinh_thi_dua_dung_cua_so_can_nguoi_len_tren() {
    let tam = ThuMucTam::tao();
    cai_module_dn(&tam.0);
    cai_module_chu(&tam.0, "chatgpt-web");
    let (url, g) = dung_dich_vu_gia(vec![
        ("POST /v1/openai-native/onboard", 200, json!({"ok": true, "state": "need_code", "ma_qua_email": false})),
        ("GET /v1/novnc/mat-khau/trang-thai", 200, json!({"ok": true, "da_dat": true})),
        ("POST /v1/session/openai-len-mot/len-tren", 200, json!({"ok": true})),
        ("POST /v1/session/openai-len-hai/len-tren", 200, json!({"ok": true})),
    ])
    .await;
    let app = tao_app_ma_hoa(&tam.0, &url);
    let mut id = Vec::new();
    for ten in ["len.mot", "len.hai"] {
        id.push(luu_tk(&app, json!({"email": format!("{ten}@example.com"), "mat_khau": MK_GIA, "module_id": "chatgpt-web", "cach_dang_nhap": "email"})).await);
    }
    let len = |ten: &str| goi_den(&g, "POST", &format!("/v1/session/openai-{ten}/len-tren")).len();
    dang_nhap(&app, &id[0]).await;
    dang_nhap(&app, &id[1]).await;
    assert_eq!((len("len-mot"), len("len-hai")), (1, 1), "vừa cần người thì cửa sổ đó lên trước");
    let xem = "/api/trinh-duyet/may-dang-nhap/xem";
    let (ma, tho, _) = goi(&app, yc_admin("POST", xem), Some(json!({"tai_khoan_id": id[0]}))).await;
    assert_eq!(ma, StatusCode::OK, "{tho}");
    assert_eq!((len("len-mot"), len("len-hai")), (2, 1));
    goi(&app, yc_admin("POST", xem), Some(json!({"tai_khoan_id": "tk-khong-co"}))).await;
    goi(&app, yc("POST", xem), Some(json!({"tai_khoan_id": id[1]}))).await;
    assert_eq!((len("len-mot"), len("len-hai")), (2, 1));
}

/// Mã gửi về Gmail mà chưa có tài khoản Google cùng địa chỉ: mở hộp thư bằng chính email và mật khẩu đang lưu. Google từ chối thì chờ
/// người nhập mã, và không gửi lại mật khẩu đó cho Google.
#[tokio::test(flavor = "multi_thread")]
async fn muse_doc_ma_trong_gmail_bang_mat_khau_dang_luu() {
    for (ten, google_nhan) in [("nhan", true), ("tuchoi", false)] {
        let tam = ThuMucTam::tao();
        cai_module_dn(&tam.0);
        cai_module_chu(&tam.0, "muse2api");
        let email = format!("mo.thu.{ten}@googlemail.com");
        ghi_kho_tk(&tam.0, &[json!({"email": email, "mat_khau": MK_GIA, "module_id": "muse2api", "cach_dang_nhap": "email"})]);
        let hs = format!("mo-thu-{ten}");
        let doc_ma = format!("POST /v1/google/google-{hs}/ma-xac-minh");
        let (tt, ma2) = (format!("GET /v1/muse-web/muse-{hs}/onboard-status"), format!("POST /v1/muse-web/muse-{hs}/onboard-2fa-code"));
        let (url, g) = dung_dich_vu_gia(vec![
            (&doc_ma, 404, json!({"detail": "chưa đăng nhập"})),
            (&doc_ma, if google_nhan { 200 } else { 404 }, json!({"ma": "123456"})),
            ("POST /v1/gemini-web/onboard", 200, json!({"ok": true, "state": if google_nhan { "success" } else { "failed" }, "error": "wrong_password"})),
            ("POST /v1/muse-web/onboard", 200, json!({"ok": true, "state": "running"})),
            (&tt, 200, json!({"ok": true, "state": "need_code"})),
            (&tt, 200, json!({"ok": true, "state": if google_nhan { "failed" } else { "need_code" }})),
            (&ma2, 200, json!({"ok": true})),
        ])
        .await;
        let app = tao_app(&tam.0, Some(&url));
        let id = ma_tk_tu_email(&email);
        dang_nhap(&app, &id).await;
        let mo = goi_den(&g, "POST", "/v1/gemini-web/onboard");
        assert_eq!((mo.len(), mo[0]["email"].as_str(), mo[0]["password"].as_str()), (1, Some(email.as_str()), Some(MK_GIA)));
        let ma = goi_den(&g, "POST", ma2.trim_start_matches("POST "));
        assert_eq!(ma.first().and_then(|m| m["code"].as_str()), google_nhan.then_some("123456"));
        if !google_nhan {
            dang_nhap(&app, &id).await;
            assert_eq!(goi_den(&g, "POST", "/v1/gemini-web/onboard").len(), 1);
        }
    }
}

/// Google đòi tích ô xác minh ở Gmail: người dùng tích xong thì w2a tự đọc mã, điền và lưu phiên.
#[tokio::test(flavor = "multi_thread")]
async fn nguoi_dung_tich_o_gmail_xong_thi_may_tu_lam_not() {
    let tam = ThuMucTam::tao();
    cai_module_dn(&tam.0);
    cai_module_chu(&tam.0, "muse2api");
    let email = "mo.thu.tich@googlemail.com";
    ghi_kho_tk(&tam.0, &[json!({"email": email, "mat_khau": MK_GIA, "module_id": "muse2api", "cach_dang_nhap": "email"})]);
    let doc_ma = "POST /v1/google/google-mo-thu-tich/ma-xac-minh";
    let gg = "GET /v1/gemini-web/google-mo-thu-tich/onboard-status";
    let tt = "GET /v1/muse-web/muse-mo-thu-tich/onboard-status";
    let ma2 = "/v1/muse-web/muse-mo-thu-tich/onboard-2fa-code";
    let (url, g) = dung_dich_vu_gia(vec![
        (doc_ma, 404, json!({"detail": "chưa đăng nhập"})),
        (doc_ma, 200, json!({"ma": "654321"})),
        ("POST /v1/gemini-web/onboard", 200, json!({"ok": true, "state": "need_captcha"})),
        (gg, 200, json!({"ok": true, "state": "need_captcha"})),
        (gg, 200, json!({"ok": true, "state": "running"})),
        (gg, 200, json!({"ok": true, "state": "success"})),
        ("POST /v1/muse-web/onboard", 200, json!({"ok": true, "state": "running"})),
        (tt, 200, json!({"ok": true, "state": "need_code"})),
        (&format!("POST {ma2}"), 200, json!({"ok": true})),
    ])
    .await;
    let app = tao_app(&tam.0, Some(&url));
    let (_, tho, body) = dang_nhap(&app, &ma_tk_tu_email(email)).await;
    assert!(body["cho_2fa"] == true && tho.contains("tích ô"), "{tho}");
    for _ in 0..100 {
        if !goi_den(&g, "POST", ma2).is_empty() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    assert_eq!(goi_den(&g, "POST", ma2), vec![json!({"code": "654321"})]);
}

/// Module đọc mã thật, thêm một trường để trỏ tới máy chủ thư giả.
fn chep_module_doc_ma(tam: &Path) {
    let mut mf: Value = serde_json::from_slice(&fs::read(goc_kho().join("modules/doc-ma-hop-thu/manifest.json")).unwrap()).unwrap();
    mf["truong_cau_hinh"].as_array_mut().unwrap().push(json!({"khoa": "goc_thu", "nhan": "Gốc thử", "kieu": "chuoi", "bat_buoc": false, "mac_dinh": null, "mo_ta": "test"}));
    ghi_tep(&tam.join("modules/doc-ma-hop-thu/manifest.json"), mf.to_string().as_bytes());
    ghi_tep(&tam.join("modules/doc-ma-hop-thu/module.py"), b"");
}

#[tokio::test(flavor = "multi_thread")]
async fn muse_khong_can_mat_khau_va_tu_doc_ma_trong_gmail() {
    let tam = ThuMucTam::tao();
    cai_module_dn(&tam.0);
    ghi_tep(&tam.0.join("modules/muse2api/manifest.json"), &fs::read(goc_kho().join("modules/muse2api/manifest.json")).unwrap());
    ghi_tep(&tam.0.join("modules/muse2api/module.py"), b"");
    chep_module_doc_ma(&tam.0);
    let email = "hop.thu.thu+w2a@gmail.com";
    ghi_kho_tk(&tam.0, &[json!({"email": email, "mat_khau": "", "module_id": "muse2api", "cach_dang_nhap": "email"})]);
    let hs = "muse-hop-thu-thu-w2a";
    let (tt, ma2, phien) = (format!("GET /v1/muse-web/{hs}/onboard-status"), format!("POST /v1/muse-web/{hs}/onboard-2fa-code"), format!("GET /v1/muse-web/{hs}/session"));
    let (url, g) = dung_dich_vu_gia(vec![
        ("POST /v1/muse-web/onboard", 200, json!({"ok": true, "state": "running"})),
        (&tt, 200, json!({"ok": true, "state": "need_code"})),
        (&tt, 200, json!({"ok": true, "state": "success"})),
        (&ma2, 200, json!({"ok": true})),
        (&phien, 200, json!({"ok": true, "cookies": {"phien": "gia-999"}})),
    ])
    .await;
    // Ai cũng xin được một địa chỉ @muse.ai cho Muse của mình, nên mã từ đó không được tin.
    let (goc, _hop) = gmail_gia::dung(vec![], vec![thu_ma(email, "account.meta.com", "pass", "445566"), thu_ma(email, "muse.ai", "pass", "222222")]).await;
    let app = tao_app(&tam.0, Some(&url));
    assert_eq!(cai_doc_ma(&app, &goc, "matk hauu ngdu ng01").await.0, StatusCode::OK);
    // Giao diện đọc cờ này để không bắt nhập mật khẩu.
    let (_, _, ds) = goi(&app, yc_admin("GET", "/api/tinh-nang"), None).await;
    let khai = |id: &str| ds["modules"].as_array().unwrap().iter().find(|m| m["id"] == id).map(|m| m["khong_can_mat_khau"].clone());
    assert_eq!(khai("muse2api"), Some(json!(true)), "{ds}");

    let (_, tho, body) = dang_nhap(&app, &ma_tk_tu_email(email)).await;
    assert_eq!(body["thanh_cong"], true, "{tho}");
    assert_eq!(goi_den(&g, "POST", &format!("/v1/muse-web/{hs}/onboard-2fa-code")), vec![json!({"code": "445566"})]);
    assert_eq!(goi_den(&g, "POST", "/v1/muse-web/onboard")[0]["password"], "");
    assert_eq!(doc_module_bi_mat(&tam.0, "muse2api")["phien_dang_nhap_tu_dong"][email]["du_lieu"]["cookies"]["phien"], "gia-999");
}

#[tokio::test(flavor = "multi_thread")]
async fn co_module_doc_hop_thu_thi_tu_dien_ma_claude_roi_luu_phien() {
    let tam = ThuMucTam::tao();
    cai_module_dn(&tam.0);
    chep_module_doc_ma(&tam.0);
    let email = "hop.thu.thu+w2b@gmail.com";
    ghi_kho_tk(&tam.0, &[json!({"email": email, "mat_khau": MK_GIA, "bi_mat": MK_GIA, "module_id": "claude-web", "dang_nhap_bang": "truc_tiep"})]);
    let hs = "claude-hop-thu-thu-w2b";
    let (tt, ma2, phien) = (format!("GET /v1/claude-web/{hs}/onboard-status"), format!("POST /v1/claude-web/{hs}/onboard-2fa-code"), format!("GET /v1/claude-web/{hs}/session"));
    let cho = json!({"ok": true, "state": "need_code"});
    let (url, g) = dung_dich_vu_gia(vec![
        ("POST /v1/claude-web/onboard-email", 200, cho.clone()),
        (&tt, 200, cho.clone()),
        // Vừa nhận mã, dịch vụ còn báo chờ mã thêm một nhịp.
        (&tt, 200, cho),
        (&tt, 200, json!({"ok": true, "state": "success"})),
        (&ma2, 200, json!({"ok": true})),
        (&phien, 200, json!({"ok": true, "session_key": "sk-ant-gia-888"})),
    ])
    .await;
    // Thư cũ có mã; sau khi mở hộp mới tới: thư giả mạo, thư của tài khoản khác, thư thật, thư quảng cáo.
    let (goc, hop) = gmail_gia::dung(
        vec![thu_ma(email, "mail.anthropic.com", "pass", "111111")],
        vec![
            thu_ma(email, "mail.anthropic.com", "pass", "445566"),
            thu_ma(email, "mail.anthropic.com", "fail", "222222"),
            thu_ma("nguoi.khac@gmail.com", "mail.anthropic.com", "pass", "333333"),
            thu_ma(email, "evilanthropic.com", "pass", "777777"),
        ],
    )
    .await;
    let app = tao_app(&tam.0, Some(&url));
    let (ma, tho, _) = cai_doc_ma(&app, &goc, "sai-mat-khau").await;
    assert!(ma == StatusCode::BAD_REQUEST && tho.contains("mật khẩu ứng dụng") && !tho.contains("sai-mat-khau"), "{tho}");
    let (ma, tho, _) = cai_doc_ma(&app, &goc, "matk hauu ngdu ng01").await;
    assert_eq!(ma, StatusCode::OK, "{tho}");

    let (ma, _, ds) = goi(&app, yc_admin("GET", "/api/ma-xac-minh/hop-thu"), None).await;
    assert_eq!((ma, ds["hop_thu"][0]["module"].as_str()), (StatusCode::OK, Some("doc-ma-hop-thu")), "{ds}");
    assert_eq!(goi(&app, yc("GET", "/api/ma-xac-minh/hop-thu"), None).await.0, StatusCode::UNAUTHORIZED);

    let (_, tho, body) = dang_nhap(&app, &ma_tk_tu_email(email)).await;
    assert_eq!(body["thanh_cong"], true, "{tho}");
    assert_eq!(goi_den(&g, "POST", &format!("/v1/claude-web/{hs}/onboard-2fa-code")), vec![json!({"code": "445566"})]);
    assert!(!tho.contains("445566"));
    assert_eq!(doc_module_bi_mat(&tam.0, "claude-web")["phien_dang_nhap_tu_dong"][email]["du_lieu"]["session_key"], "sk-ant-gia-888");
    let lenh = hop.lenh.lock().unwrap().join("\n");
    assert!(lenh.contains("EXAMINE") && !lenh.contains("SELECT") && !lenh.contains("STORE") && !lenh.contains("BODY[]"), "{lenh}");
}

// ── Dán nhiều tài khoản một lúc ─────────────────────────────────────────────

const KHOA_CHINH_GIA: &str = "000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f";

/// Như [`tao_app`] nhưng có khoá chính, vì lưu tài khoản thì kho phải mã hoá được.
/// Giây chờ khi máy đăng nhập báo bận, đặt cho app dựng bởi `tao_app_ma_hoa`.
const CHO_BAN_GIAY: u64 = 2;

fn tao_app_ma_hoa(du_lieu: &Path, url_dv: &str) -> Router {
    let cau_hinh = CauHinh::tu_tra_cuu(|ten| match ten {
        "WEB2API_DATA" => Some(du_lieu.to_string_lossy().into_owned()),
        "WEB2API_ADMIN_KEY" => Some(KHOA_QT_GIA.to_owned()),
        "WEB2API_KHOA_CHINH" => Some(KHOA_CHINH_GIA.to_owned()),
        "WEB2API_TEST_CHO_PHEP_LOOPBACK" => Some("1".to_owned()),
        "GROK_CLI_BIN" => Some("tat".to_owned()),
        "WEB2API_MAY_DANG_NHAP_URL" => Some(url_dv.to_owned()),
        "WEB2API_MAY_DANG_NHAP_KEY" => Some(KHOA_DV_GIA.to_owned()),
        // Máy bận thì chờ 2 giây (thật là 30) rồi thử lại chính tài khoản đó.
        "WEB2API_MAY_DANG_NHAP_CHO_BAN_GIAY" => Some(CHO_BAN_GIAY.to_string()),
        _ => None,
    });
    tao_router(AppState::moi(cau_hinh).unwrap())
}

async fn cho_luot_xong(app: &Router) -> Value {
    for _ in 0..200 {
        let (_, _, tt) = goi(app, yc_admin("GET", "/api/tai-khoan/dang-nhap-hang-loat/trang-thai"), None).await;
        if tt["trang_thai_luot"] == "hoan_thanh" {
            return tt;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    panic!("lượt không kết thúc");
}

#[tokio::test(flavor = "multi_thread")]
async fn dan_nhieu_tai_khoan_luu_het_roi_dang_nhap_lan_luot() {
    let tam = ThuMucTam::tao();
    cai_module_chu(&tam.0, "grok-web");
    let (url, g) = dung_dich_vu_gia(vec![
        ("POST /v1/grok-web/onboard", 200, json!({"ok": true, "state": "failed"})),
        ("POST /v1/grok-web/onboard", 200, json!({"ok": true, "state": "success"})),
        ("GET /v1/grok-web/grok-hai/session", 200, json!({"ok": true, "cookies": {"sso": "sso-hai"}})),
    ])
    .await;
    let app = tao_app_ma_hoa(&tam.0, &url);
    let van_ban = format!("mot@example.com|{MK_GIA}|JBSWY3DPEHPK3PXP\nhai@example.com|{MK_GIA}\nba@example.com|cookie=x\nmoi@example.com");
    let than = json!({"module_id": "grok-web", "van_ban": van_ban});
    let duong = "/api/tai-khoan/dang-nhap-tu-dong/bat-dau";
    let (ma, tho, b) = goi(&app, yc_admin("POST", duong), Some(than.clone())).await;
    assert_eq!((ma, &b["tong"]), (StatusCode::OK, &json!(4)), "{tho}");
    assert!(!tho.contains(MK_GIA));
    // Đang chạy thì không mở thêm lượt.
    let (ma, _, b) = goi(&app, yc_admin("POST", duong), Some(than)).await;
    assert_eq!((ma, &b["error"]["code"]), (StatusCode::CONFLICT, &json!("da_co_luot_chay")));

    let tt = cho_luot_xong(&app).await;
    let kq: Vec<_> = tt["ket_qua"].as_array().unwrap().iter().map(|k| (k["trang_thai"].as_str().unwrap(), k["ma_loi"].as_str().unwrap())).collect();
    assert_eq!(kq, [("loi", "dang_nhap_that_bai"), ("xong", ""), ("bo_qua", "khong_nhan_cookie"), ("loi", "invalid_value")]);
    let onboard = goi_den(&g, "POST", "/v1/grok-web/onboard");
    assert_eq!((onboard.len(), &onboard[0]["totp_secret"], &onboard[1]["password"]), (2, &json!("JBSWY3DPEHPK3PXP"), &json!(MK_GIA)));
    assert_eq!(goi_den(&g, "GET", "/v1/grok-web/grok-hai/session").len(), 1);

    // «Đăng nhập tất cả»: chỉ còn tài khoản chưa đăng nhập được.
    let theo_module = json!({"module_id": "grok-web", "module_so_huu": "grok-web", "chi_chua_co_ho_so": true});
    let (ma, tho, b) = goi(&app, yc_admin("POST", "/api/tai-khoan/da-luu/dang-nhap-theo-module"), Some(theo_module)).await;
    assert_eq!((ma, &b["tong"]), (StatusCode::OK, &json!(1)), "{tho}");
    let tt = cho_luot_xong(&app).await;
    assert_eq!(tt["ket_qua"][0]["email"], "mot@example.com");
}

#[tokio::test(flavor = "multi_thread")]
async fn bam_dung_thi_tai_khoan_con_lai_khong_dang_nhap() {
    let tam = ThuMucTam::tao();
    cai_module_chu(&tam.0, "grok-web");
    let (url, g) = dung_dich_vu_gia(vec![("POST /v1/grok-web/onboard", 200, json!({"ok": true, "state": "failed"}))]).await;
    let app = tao_app_ma_hoa(&tam.0, &url);
    let than = json!({"module_id": "grok-web", "van_ban": format!("mot@example.com|{MK_GIA}\nhai@example.com|{MK_GIA}")});
    let (ma, tho, _) = goi(&app, yc_admin("POST", "/api/tai-khoan/dang-nhap-tu-dong/bat-dau"), Some(than.clone())).await;
    assert_eq!(ma, StatusCode::OK, "{tho}");
    tokio::time::sleep(std::time::Duration::from_secs(1)).await;
    let (ma, _, _) = goi(&app, yc_admin("POST", "/api/tai-khoan/dang-nhap-hang-loat/dung"), None).await;
    assert_eq!(ma, StatusCode::OK);
    let tt = cho_luot_xong(&app).await;
    assert_eq!((&tt["ket_qua"][1]["trang_thai"], &tt["ket_qua"][1]["ma_loi"]), (&json!("bo_qua"), &json!("da_dung")));
    tokio::time::sleep(std::time::Duration::from_secs(6)).await;
    assert_eq!(goi_den(&g, "POST", "/v1/grok-web/onboard").len(), 1);
    // Không khoá thì không vào được.
    let (ma, _, _) = goi(&app, yc("POST", "/api/tai-khoan/dang-nhap-tu-dong/bat-dau"), Some(than)).await;
    assert_eq!(ma, StatusCode::UNAUTHORIZED);
}

/// Máy đăng nhập bận (đủ trần trình duyệt) giữa lượt dán nhiều tài khoản: thử lại chính tài khoản đó thay vì ghi «thất bại»
/// rồi bỏ đi (đo 24/12/2026: tài khoản thứ ba trở đi nhận «Đã mở 2 trình duyệt», thử lại lúc rảnh thì được ngay).
#[tokio::test(flavor = "multi_thread")]
async fn dan_nhieu_tai_khoan_gap_may_ban_thi_cho_roi_thu_lai_chinh_tai_khoan_do() {
    let tam = ThuMucTam::tao();
    cai_module_chu(&tam.0, "grok-web");
    // Hai tài khoản chờ người nhập mã giữ hết chỗ nhiều phút liền (đo 27/12/2026): bỏ cuộc sau vài lần là hỏng oan.
    let ban = ("POST /v1/grok-web/onboard", 200, json!({"ok": true, "state": "failed",
        "error": "Đã mở 2 trình duyệt (trần 2) — thử lại sau.", "error_code": "dang_ban"}));
    let (url, g) = dung_dich_vu_gia(vec![
        ban.clone(), ban.clone(), ban.clone(), ban.clone(), ban,
        ("POST /v1/grok-web/onboard", 200, json!({"ok": true, "state": "success"})),
        ("GET /v1/grok-web/grok-banloat/session", 200, json!({"ok": true, "cookies": {"sso": "sso-mot"}})),
    ])
    .await;
    // Email riêng: trần thử mỗi giờ là sổ chung của cả tiến trình test, dùng chung email với test khác thì cạn oan.
    let app = tao_app_ma_hoa(&tam.0, &url);
    let than = json!({"module_id": "grok-web", "van_ban": format!("banloat@example.com|{MK_GIA}")});
    let (ma, tho, _) = goi(&app, yc_admin("POST", "/api/tai-khoan/dang-nhap-tu-dong/bat-dau"), Some(than)).await;
    assert_eq!(ma, StatusCode::OK, "{tho}");
    let mut tt = Value::Null;
    for _ in 0..900 {
        let (_, _, t) = goi(&app, yc_admin("GET", "/api/tai-khoan/dang-nhap-hang-loat/trang-thai"), None).await;
        if t["trang_thai_luot"] == "hoan_thanh" {
            tt = t;
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    assert_eq!((&tt["ket_qua"][0]["trang_thai"], &tt["ket_qua"][0]["ma_loi"]), (&json!("xong"), &json!("")), "{tt}");
    assert_eq!(goi_den(&g, "POST", "/v1/grok-web/onboard").len(), 6);
}

/// Bấm «Dừng» đúng lúc đang chờ máy đăng nhập hết bận: hết giờ chờ cũng không đăng nhập thêm.
#[tokio::test(flavor = "multi_thread")]
async fn bam_dung_luc_dang_cho_may_ban_thi_khong_thu_lai() {
    let tam = ThuMucTam::tao();
    cai_module_chu(&tam.0, "grok-web");
    let (url, g) = dung_dich_vu_gia(vec![
        ("POST /v1/grok-web/onboard", 200, json!({"ok": true, "state": "failed",
            "error": "Đã mở 2 trình duyệt (trần 2) — thử lại sau.", "error_code": "dang_ban"})),
        ("POST /v1/grok-web/onboard", 200, json!({"ok": true, "state": "success"})),
    ])
    .await;
    // Email riêng: trần thử mỗi giờ là sổ chung của cả tiến trình test.
    let app = tao_app_ma_hoa(&tam.0, &url);
    let than = json!({"module_id": "grok-web", "van_ban": format!("dungcho@example.com|{MK_GIA}")});
    let (ma, tho, _) = goi(&app, yc_admin("POST", "/api/tai-khoan/dang-nhap-tu-dong/bat-dau"), Some(than)).await;
    assert_eq!(ma, StatusCode::OK, "{tho}");
    // Chờ lần gọi đầu (máy báo bận) tới nơi, rồi bấm «Dừng» khi lượt còn đang chờ máy hết bận (CHO_BAN_GIAY giây).
    let mut den = 0;
    for _ in 0..400 {
        den = goi_den(&g, "POST", "/v1/grok-web/onboard").len();
        if den >= 1 {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    }
    assert_eq!(den, 1, "lần gọi đầu chưa tới máy giả");
    // Cho phản hồi «bận» về tới lượt đăng nhập (lượt đang ngủ chờ máy hết bận) rồi mới bấm «Dừng».
    tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    assert_eq!(goi_den(&g, "POST", "/v1/grok-web/onboard").len(), 1);
    let (ma, _, _) = goi(&app, yc_admin("POST", "/api/tai-khoan/dang-nhap-hang-loat/dung"), None).await;
    assert_eq!(ma, StatusCode::OK);
    // Quá giờ chờ máy bận (CHO_BAN_GIAY giây) hai giây: nếu «Dừng» không có tác dụng thì lần thử lại đã tới.
    tokio::time::sleep(std::time::Duration::from_secs(CHO_BAN_GIAY + 2)).await;
    assert_eq!(goi_den(&g, "POST", "/v1/grok-web/onboard").len(), 1);
}

#[tokio::test]
async fn mo_phien_web_chan_thieu_quyen_va_tai_khoan_khong_co() {
    let tam = ThuMucTam::tao();
    let goc = &tam.0;
    cai_module_dn(goc);
    let khach = json!({"khoa": [{
        "id": "khach-gia", "nhan": "Khách", "bat": true,
        "pham_vi": ["chat"], "so_luot": 0,
        "bam": bam_sha256(KHOA_KHACH_GIA.as_bytes())
    }]});
    ghi_tep(&goc.join("khoa_khach.json"), khach.to_string().as_bytes());
    let app = tao_app(goc, None);
    let id = ma_tk_tu_email("khong-co@example.invalid");
    let duong = format!("/api/tai-khoan/da-luu/{id}/phien-web/mo");

    let (ma, _, _) = goi(&app, yc("POST", &duong), Some(json!({}))).await;
    assert_eq!(ma, StatusCode::UNAUTHORIZED);

    let khach = yc("POST", &duong)
        .header(header::AUTHORIZATION, format!("Bearer {KHOA_KHACH_GIA}"));
    let (ma, _, _) = goi(&app, khach, Some(json!({}))).await;
    assert_eq!(ma, StatusCode::FORBIDDEN);

    let (ma, _, _) = goi(&app, yc_admin("POST", &duong), Some(json!({}))).await;
    assert_eq!(ma, StatusCode::NOT_FOUND);
}
