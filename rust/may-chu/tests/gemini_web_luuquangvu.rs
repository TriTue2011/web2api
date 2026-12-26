#![forbid(unsafe_code)]

mod chung_gemini;

use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::body::{Body, Bytes, to_bytes};
use axum::extract::{Path as AxumPath, Query, State as AxumState};
use axum::http::{HeaderMap, Method, Request, StatusCode};
use axum::response::Response;
use axum::routing::{get, post};
use axum::Router;
use base64::{Engine as _, engine::general_purpose::STANDARD};
use serde_json::{Value, json};
use tower::ServiceExt;

use may_chu::cau_hinh::CauHinh;
use may_chu::crypto::{BoBamSha256, BoGiaiMaKhoa};
use may_chu::gemini_web::GeminiWebProvider;
use may_chu::gemini_web::client::{
    CauHinhXoayCookie, LoaiLoiGemini, RPC_GET_USER_STATUS, TrangThaiTaiKhoan,
    dong_bo_kho_cookie_da_tai_khoan, dong_bo_tep_cookie_json, generate_stream_cu_voi_cookies,
    hop_nhat_cookie_khong_ghi_de_cu, init_cu_voi_cookies, kiem_khung_wrb_loi_rpc,
    lay_ngu_canh_xoay_cookie, lay_trang_thai_nguoi_dung, phan_tich_ket_qua_get_user_status,
    phan_tich_personal_context_disabled, tinh_khoang_xoay_tiep, xoay_1psidts,
};
use may_chu::gemini_web::converter::{phan_tich_models_tu_rpc, tinh_dung_luong_model};
use may_chu::gemini_web::luong_moi::{
    BanTinProto, GiaTriProto, bootstrap_app_voi_ua, giai_ma_proto, kiem_loi_khung_webchannel,
    lay_duong_dan_proto, ma_hoa_proto,
};
use may_chu::nha_cung_cap::{NhaCungCapChat, PhanHoiChat};
use may_chu::{AppState, tao_router};

const KHOA_QT_GIA: &str = "khoa-quan-tri-gia-lqv-0001";
const BOTGUARD_KEY_GIA: &str = "khoa-botguard-gia-lqv-0001";

struct ThuMucTam {
    duong_dan: PathBuf,
}

impl ThuMucTam {
    fn tao(nhan: &str) -> Self {
        static DEM: AtomicU64 = AtomicU64::new(0);
        let id = DEM.fetch_add(1_u64, Ordering::Relaxed);
        let pid = std::process::id();
        let dir = std::env::temp_dir().join(format!("w2a-gemini-lqv-{nhan}-{pid}-{id}"));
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

struct BoBamStub;

impl BoBamSha256 for BoBamStub {
    fn bam_hex(&self, _du_lieu: &[u8]) -> Result<String, String> {
        Ok("eeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee".to_string())
    }
}

struct BoGiaiMaStub;

impl BoGiaiMaKhoa for BoGiaiMaStub {
    fn giai_ma(
        &self,
        _khoa: &[u8; 32],
        _nonce: &[u8; 12],
        _ban_ma_va_tag: &[u8],
        _aad: &[u8],
    ) -> Result<Vec<u8>, String> {
        Err("không dùng W2A1 trong test này".to_string())
    }
}

fn cau_hinh_tu_map(data_dir: &Path, them: &[(&str, &str)]) -> CauHinh {
    let mut map: HashMap<String, String> = HashMap::new();
    map.insert(
        "WEB2API_DATA".to_string(),
        data_dir.to_string_lossy().to_string(),
    );
    map.insert("WEB2API_ADMIN_KEY".to_string(), KHOA_QT_GIA.to_string());
    for &(k, v) in them {
        map.insert(k.to_string(), v.to_string());
    }
    CauHinh::tu_tra_cuu(|ten| map.get(ten).cloned())
}

fn app_voi_cau_hinh(ch: CauHinh) -> Router {
    let state = AppState::voi_crypto(ch, Arc::new(BoGiaiMaStub), Arc::new(BoBamStub))
        .expect("khởi tạo AppState");
    tao_router(state)
}

fn ghi_tep_cookie_0600(dir: &Path, ten: &str, noi_dung: &[u8]) -> PathBuf {
    let p = dir.join(ten);
    fs::write(&p, noi_dung).expect("ghi tệp cookie");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&p, fs::Permissions::from_mode(0o600)).expect("chmod 0600");
    }
    p
}

async fn doc_json(resp: Response) -> (StatusCode, HeaderMap, Value) {
    let status = resp.status();
    let headers = resp.headers().clone();
    let bytes = to_bytes(resp.into_body(), 2 * 1024 * 1024)
        .await
        .expect("đọc thân phản hồi");
    let json: Value = serde_json::from_slice(&bytes).expect("phản hồi JSON hợp lệ");
    (status, headers, json)
}

fn phan_tich_sse(raw: &[u8]) -> Vec<Value> {
    let txt = std::str::from_utf8(raw).expect("SSE UTF-8");
    let mut kq = Vec::new();
    for khoi in txt.split("\n\n") {
        let s = khoi.trim();
        if s.is_empty() {
            continue;
        }
        let du_lieu = s
            .strip_prefix("data: ")
            .expect("khối SSE phải bắt đầu bằng data: ");
        if du_lieu == "[DONE]" {
            kq.push(json!("[DONE]"));
        } else {
            kq.push(serde_json::from_str::<Value>(du_lieu).expect("khung SSE JSON hợp lệ"));
        }
    }
    kq
}

fn tao_khung_wrb(text: &str) -> String {
    let inner =
        json!([null, ["cid-1", "rid-1", "rcid-1"], null, null, [["cid-1", text]]]).to_string();
    json!(["wrb.fr", "hNvQH", inner, null, null, null, "generic"]).to_string()
}

fn lay_cookie_header(headers: &HeaderMap) -> String {
    headers
        .get("cookie")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_string()
}

fn tach_psid_tu_cookie_hdr(headers: &HeaderMap) -> String {
    let raw = lay_cookie_header(headers);
    for phan in raw.split(';') {
        let s = phan.trim();
        if let Some(val) = s.strip_prefix("__Secure-1PSID=") {
            return val.trim().to_string();
        }
    }
    String::new()
}

fn trich_truong_form(body: &[u8], ten: &str) -> Option<String> {
    let s = std::str::from_utf8(body).ok()?;
    let url = reqwest::Url::parse(&format!("http://localhost/?{s}")).ok()?;
    for (k, v) in url.query_pairs() {
        if k == ten {
            return Some(v.into_owned());
        }
    }
    None
}

fn tao_su_kien_protobuf_b64(text: &str, done: bool) -> String {
    let mut uv = BanTinProto::new();
    uv.insert(1_u32, vec![GiaTriProto::Bytes(b"rcid-1".to_vec())]);
    let mut t_msg = BanTinProto::new();
    t_msg.insert(1_u32, vec![GiaTriProto::Bytes(text.as_bytes().to_vec())]);
    uv.insert(2_u32, vec![GiaTriProto::Message(t_msg)]);
    if done {
        let mut d_msg = BanTinProto::new();
        d_msg.insert(1_u32, vec![GiaTriProto::Varint(2_u64)]);
        uv.insert(9_u32, vec![GiaTriProto::Message(d_msg)]);
    }

    let mut ids = BanTinProto::new();
    ids.insert(1_u32, vec![GiaTriProto::Bytes(b"cid-1".to_vec())]);
    ids.insert(2_u32, vec![GiaTriProto::Bytes(b"rid-1".to_vec())]);

    let mut hop = BanTinProto::new();
    hop.insert(2_u32, vec![GiaTriProto::Message(ids)]);
    hop.insert(5_u32, vec![GiaTriProto::Message(uv)]);
    if done {
        hop.insert(26_u32, vec![GiaTriProto::Bytes(b"conv-tok-1".to_vec())]);
    }

    let mut m4b = BanTinProto::new();
    m4b.insert(4_u32, vec![GiaTriProto::Message(hop)]);
    let mut m4a = BanTinProto::new();
    m4a.insert(4_u32, vec![GiaTriProto::Message(m4b)]);
    let mut m1 = BanTinProto::new();
    m1.insert(1_u32, vec![GiaTriProto::Message(m4a)]);
    let mut m7 = BanTinProto::new();
    m7.insert(7_u32, vec![GiaTriProto::Message(m1)]);
    let mut ngoai = BanTinProto::new();
    ngoai.insert(2_u32, vec![GiaTriProto::Message(m7)]);

    STANDARD.encode(ma_hoa_proto(&ngoai))
}

fn tao_yeu_cau_chat(than: Value) -> Request<Body> {
    Request::builder()
        .method(Method::POST)
        .uri("/v1/chat/completions")
        .header("Authorization", format!("Bearer {KHOA_QT_GIA}"))
        .header("Content-Type", "application/json")
        .body(Body::from(than.to_string()))
        .expect("req")
}

async fn khoi_chay_router(app: Router) -> (String, tokio::task::JoinHandle<()>) {
    khoi_chay_router_goc(chung_gemini::co_model(app)).await
}

/// Máy giả tự trả lời mọi thứ, kể cả danh sách model.
async fn khoi_chay_router_goc(app: Router) -> (String, tokio::task::JoinHandle<()>) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind mock");
    let addr = listener.local_addr().expect("addr");
    let handle = tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    (format!("http://127.0.0.1:{}", addr.port()), handle)
}

#[tokio::test]
async fn test_gui_du_header_cookie_va_dong_bo_set_cookie() {
    #[derive(Clone, Default)]
    struct MockState {
        cookie_get: Arc<Mutex<Vec<String>>>,
        cookie_post: Arc<Mutex<Vec<String>>>,
        da_gui_set_cookie: Arc<AtomicUsize>,
    }

    let st = MockState::default();
    let app_mock = Router::new()
        .route(
            "/app",
            get(|AxumState(s): AxumState<MockState>, headers: HeaderMap| async move {
                s.cookie_get
                    .lock()
                    .expect("lock")
                    .push(lay_cookie_header(&headers));
                Response::builder()
                    .status(StatusCode::OK)
                    .body(Body::from(r##"<html>"SNlM0e":"snl-cookie-1"</html>"##))
                    .expect("resp")
            }),
        )
        .route(
            "/_/BardChatUi/data/batchexecute",
            post(
                |AxumState(s): AxumState<MockState>, headers: HeaderMap| async move {
                    s.cookie_post
                        .lock()
                        .expect("lock")
                        .push(lay_cookie_header(&headers));
                    let out = format!(")]}}'\n{}\n", tao_khung_wrb("ok-full-cookie"));
                    let mut builder = Response::builder().status(StatusCode::OK);
                    if s.da_gui_set_cookie.fetch_add(1_usize, Ordering::Relaxed) == 0_usize {
                        builder = builder
                            .header("set-cookie", "__Secure-1PSIDTS=ts-xoay-moi; Path=/")
                            .header("set-cookie", "SID=sid-xoay-moi; Path=/");
                    }
                    builder.body(Body::from(out)).expect("resp")
                },
            ),
        )
        .with_state(st.clone());

    let (base_url, mock_srv) = khoi_chay_router(app_mock).await;
    let tmp = ThuMucTam::tao("full_cookie");
    let cookie_day_du = "__Secure-1PSID=psid-full-1; __Secure-1PSIDTS=ts-ban-dau; SAPISID=sapi-gia-1; SID=sid-gia-1; OSID=osid-gia-1; HSID=hsid-gia-1";
    let cookie_path = ghi_tep_cookie_0600(
        tmp.path(),
        "cookies_full.json",
        serde_json::to_vec(&json!([cookie_day_du]))
            .expect("json")
            .as_slice(),
    );
    let cookie_str = cookie_path.to_string_lossy().to_string();

    let app = app_voi_cau_hinh(cau_hinh_tu_map(
        tmp.path(),
        &[
            ("W2A_GEMINI_COOKIES_FILE", &cookie_str),
            ("W2A_GEMINI_BASE_URL", &base_url),
            ("WEB2API_TEST_CHO_PHEP_LOOPBACK", "1"),
        ],
    ));

    // Lượt 1
    let (st_1, _, body_1) = doc_json(
        app.clone()
            .oneshot(tao_yeu_cau_chat(json!({
                "model": "gemini-web/gemini-3-flash",
                "messages": [{"role": "user", "content": "Lượt 1"}]
            })))
            .await
            .expect("resp"),
    )
    .await;
    assert_eq!(st_1, StatusCode::OK);
    assert_eq!(body_1["choices"][0]["message"]["content"], json!("ok-full-cookie"));

    // Lượt 2 (kiểm tra Set-Cookie đã được đồng bộ)
    let (st_2, _, _) = doc_json(
        app.oneshot(tao_yeu_cau_chat(json!({
            "model": "gemini-web/gemini-3-flash",
            "messages": [{"role": "user", "content": "Lượt 2"}]
        })))
        .await
        .expect("resp"),
    )
    .await;
    assert_eq!(st_2, StatusCode::OK);
    mock_srv.abort();

    {
        let gets = st.cookie_get.lock().expect("lock");
        assert_eq!(gets.len(), 1_usize);
        let c_get = &gets[0_usize];
        assert!(c_get.contains("SAPISID=sapi-gia-1"));
        assert!(c_get.contains("SID=sid-gia-1"));
        assert!(c_get.contains("OSID=osid-gia-1"));

        let posts = st.cookie_post.lock().expect("lock");
        assert_eq!(posts.len(), 2_usize);
        let c_post_1 = &posts[0_usize];
        assert!(c_post_1.contains("SAPISID=sapi-gia-1"));
        assert!(c_post_1.contains("SID=sid-gia-1"));
        assert!(c_post_1.contains("OSID=osid-gia-1"));

        let c_post_2 = &posts[1_usize];
        assert!(c_post_2.contains("__Secure-1PSIDTS=ts-xoay-moi"));
        assert!(c_post_2.contains("SID=sid-xoay-moi"));
    }

    // Kiểm tra W2A_GEMINI_BAT_BUOC_COOKIE_DAY_DU=1 từ chối tệp chỉ có PSID/PSIDTS
    let cookie_thieu_path = ghi_tep_cookie_0600(
        tmp.path(),
        "cookies_only_psid.json",
        br#"["__Secure-1PSID=psid-only-1; __Secure-1PSIDTS=ts-only-1"]"#,
    );
    let cookie_thieu_str = cookie_thieu_path.to_string_lossy().to_string();
    let app_strict = app_voi_cau_hinh(cau_hinh_tu_map(
        tmp.path(),
        &[
            ("W2A_GEMINI_COOKIES_FILE", &cookie_thieu_str),
            ("W2A_GEMINI_BAT_BUOC_COOKIE_DAY_DU", "1"),
        ],
    ));
    let (st_strict, _, body_strict) = doc_json(
        app_strict
            .oneshot(tao_yeu_cau_chat(json!({
                "model": "gemini-web/gemini-3-flash",
                "messages": [{"role": "user", "content": "Kiểm tra cookie đầy đủ"}]
            })))
            .await
            .expect("resp"),
    )
    .await;
    assert_eq!(st_strict, StatusCode::UNAUTHORIZED);
    assert_eq!(body_strict["error"]["code"], json!("can_dang_nhap"));
}

#[tokio::test]
async fn test_xoay_cookie_doc_interval_bat_ke_ma_http_va_dong_bo_tep() {
    #[derive(Clone)]
    struct RotateConfig {
        status: StatusCode,
        body: String,
        set_cookie: Option<String>,
    }

    let cfg = Arc::new(Mutex::new(RotateConfig {
        status: StatusCode::TOO_MANY_REQUESTS,
        body: ")]}'\n[[\"identity.hfcr\", 480]]\n".to_string(),
        set_cookie: Some("__Secure-1PSIDTS=ts-429-moi; Path=/".to_string()),
    }));

    let app_mock = Router::new()
        .route(
            "/RotateCookiesPage",
            get(|| async {
                Response::builder()
                    .status(StatusCode::OK)
                    .body(Body::from(
                        r##"<script>init('tok-gia-1', 594, 0, 0, 600);</script>"##,
                    ))
                    .expect("resp")
            }),
        )
        .route(
            "/RotateCookies",
            post(|AxumState(c): AxumState<Arc<Mutex<RotateConfig>>>| async move {
                let snap = c.lock().expect("lock").clone();
                let mut builder = Response::builder().status(snap.status);
                if let Some(sc) = snap.set_cookie {
                    builder = builder.header("set-cookie", sc);
                }
                builder.body(Body::from(snap.body)).expect("resp")
            }),
        )
        .with_state(Arc::clone(&cfg));

    let (base_url, mock_srv) = khoi_chay_router(app_mock).await;
    let http_client = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .expect("http client");

    let mut ban_goc = BTreeMap::new();
    ban_goc.insert("__Secure-1PSID".to_string(), "psid-xoay-gia-1".to_string());
    ban_goc.insert("__Secure-1PSIDTS".to_string(), "ts-xoay-cu".to_string());

    let mut cookies = ban_goc.clone();
    let ch_xoay = CauHinhXoayCookie {
        page_url: format!("{base_url}/RotateCookiesPage"),
        og_pid: 594_i64,
        rot: 0_i64,
        exp_id: 0_i64,
    };
    let ngu_canh = lay_ngu_canh_xoay_cookie(
        &http_client,
        &ch_xoay,
        &mut cookies,
        &base_url,
        Duration::from_secs(5_u64),
    )
    .await
    .expect("lấy ngữ cảnh xoay cookie");
    assert_eq!(ngu_canh.token, "tok-gia-1");
    assert_eq!(ngu_canh.khoang_giay, 600_u64);

    // Case (a): HTTP 429 CÓ identity.hfcr + Set-Cookie -> Ok và đồng bộ tệp 0600
    let kq_a = xoay_1psidts(
        &http_client,
        &ngu_canh,
        &mut cookies,
        Duration::from_secs(5_u64),
    )
    .await
    .expect("429 có identity.hfcr phải trả Ok");
    assert_eq!(kq_a.khoang_xoay_giay, Some(480_u64));
    assert_eq!(kq_a.ma_http, 429_u16);
    assert_eq!(
        cookies.get("__Secure-1PSIDTS").map(String::as_str),
        Some("ts-429-moi")
    );

    let tmp = ThuMucTam::tao("rotate_sync");
    let cookie_path = tmp.path().join("synced_cookies.json");
    let changed = dong_bo_tep_cookie_json(&cookie_path, &ban_goc, &cookies)
        .expect("đồng bộ tệp cookie lần 1");
    assert!(changed.contains(&"__Secure-1PSIDTS".to_string()));
    let noi_dung: Value =
        serde_json::from_slice(&fs::read(&cookie_path).expect("đọc tệp")).expect("json");
    assert_eq!(noi_dung["cookies"]["__Secure-1PSIDTS"], json!("ts-429-moi"));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = fs::metadata(&cookie_path)
            .expect("metadata")
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(mode, 0o600);
    }
    let changed_2 = dong_bo_tep_cookie_json(&cookie_path, &cookies, &cookies)
        .expect("đồng bộ tệp cookie lần 2 không đổi");
    assert!(changed_2.is_empty());

    // Case (b): HTTP 429 KHÔNG có identity.hfcr -> Err(HanMuc), backoff gấp đôi 600 -> 1200
    {
        let mut c = cfg.lock().expect("lock");
        c.status = StatusCode::TOO_MANY_REQUESTS;
        c.body = "rate limited".to_string();
        c.set_cookie = None;
    }
    let err_b = xoay_1psidts(
        &http_client,
        &ngu_canh,
        &mut cookies,
        Duration::from_secs(5_u64),
    )
    .await
    .expect_err("429 không có identity.hfcr phải lỗi");
    assert_eq!(err_b.loai, LoaiLoiGemini::HanMuc);
    assert_eq!(tinh_khoang_xoay_tiep(Err(&err_b), 600_u64), 1200_u64);

    // Case (c): HTTP 401 KỂ CẢ CÓ identity.hfcr -> Err(XacThuc)
    {
        let mut c = cfg.lock().expect("lock");
        c.status = StatusCode::UNAUTHORIZED;
        c.body = ")]}'\n[[\"identity.hfcr\", 480]]\n".to_string();
        c.set_cookie = None;
    }
    let err_c = xoay_1psidts(
        &http_client,
        &ngu_canh,
        &mut cookies,
        Duration::from_secs(5_u64),
    )
    .await
    .expect_err("401 phải báo lỗi xác thực");
    assert_eq!(err_c.loai, LoaiLoiGemini::XacThuc);

    mock_srv.abort();
}

#[tokio::test]
async fn test_auth_error_danh_dau_chua_xac_thuc_va_bo_qua_o_luot_sau() {
    let hits: Arc<Mutex<HashMap<String, usize>>> = Arc::new(Mutex::new(HashMap::new()));
    let app_mock = Router::new()
        .route(
            "/app",
            get(|| async {
                Response::builder()
                    .status(StatusCode::OK)
                    .body(Body::from(r##"<html>"SNlM0e":"snl-auth-1"</html>"##))
                    .expect("resp")
            }),
        )
        .route(
            "/_/BardChatUi/data/batchexecute",
            post(
                |AxumState(h): AxumState<Arc<Mutex<HashMap<String, usize>>>>,
                 headers: HeaderMap| async move {
                    let psid = tach_psid_tu_cookie_hdr(&headers);
                    {
                        let mut map = h.lock().expect("lock");
                        *map.entry(psid.clone()).or_insert(0_usize) += 1_usize;
                    }
                    if psid == "psid-hong-auth-1" {
                        let out = ")]}'\n[[\"wrb.fr\",\"hNvQH\",null,null,null,[7]]]\n";
                        return Response::builder()
                            .status(StatusCode::OK)
                            .body(Body::from(out))
                            .expect("resp");
                    }
                    let out = format!(")]}}'\n{}\n", tao_khung_wrb(&format!("ok-{psid}")));
                    Response::builder()
                        .status(StatusCode::OK)
                        .body(Body::from(out))
                        .expect("resp")
                },
            ),
        )
        .with_state(Arc::clone(&hits));

    let (base_url, mock_srv) = khoi_chay_router(app_mock).await;
    let tmp = ThuMucTam::tao("auth_rpc7");
    let cookie_path = ghi_tep_cookie_0600(
        tmp.path(),
        "cookies_auth.json",
        serde_json::to_vec(&json!([
            "__Secure-1PSID=psid-hong-auth-1; __Secure-1PSIDTS=ts-1",
            "__Secure-1PSID=psid-tot-auth-2; __Secure-1PSIDTS=ts-2"
        ]))
        .expect("json")
        .as_slice(),
    );
    let cookie_str = cookie_path.to_string_lossy().to_string();
    let ch = cau_hinh_tu_map(
        tmp.path(),
        &[
            ("W2A_GEMINI_COOKIES_FILE", &cookie_str),
            ("W2A_GEMINI_BASE_URL", &base_url),
            ("WEB2API_TEST_CHO_PHEP_LOOPBACK", "1"),
        ],
    );
    let http_client = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .expect("http client");
    let provider = GeminiWebProvider::khoi_tao_neu_co(&ch, &BoGiaiMaStub, http_client)
        .expect("khởi tạo GeminiWebProvider");

    let body = json!({
        "model": "gemini-web/gemini-3-flash",
        "messages": [{"role": "user", "content": "Kiểm tra lỗi RPC 7"}]
    });

    // Lượt 1: TK1 lỗi RPC 7 -> đánh dấu ChuaXacThuc, xoay sang TK2
    let kq_1 = provider.chat(&body, false).await.expect("lượt 1 thành công");
    let PhanHoiChat::Json(raw_1) = kq_1 else {
        panic!("phải trả JSON không stream");
    };
    let val_1: Value = serde_json::from_slice(&raw_1).expect("json");
    assert_eq!(
        val_1["choices"][0]["message"]["content"],
        json!("ok-psid-tot-auth-2")
    );

    let trang_thai = provider.trang_thai_cac_tai_khoan();
    assert_eq!(trang_thai.len(), 2_usize);
    assert_eq!(trang_thai[0_usize].1, TrangThaiTaiKhoan::ChuaXacThuc);
    assert_eq!(trang_thai[1_usize].1, TrangThaiTaiKhoan::SanSang);

    // Lượt 2 và 3: TK1 không được gọi lại, TK2 xử lý cả hai
    for _ in 0_usize..2_usize {
        let kq = provider.chat(&body, false).await.expect("lượt sau thành công");
        let PhanHoiChat::Json(raw) = kq else {
            panic!("phải trả JSON không stream");
        };
        let val: Value = serde_json::from_slice(&raw).expect("json");
        assert_eq!(
            val["choices"][0]["message"]["content"],
            json!("ok-psid-tot-auth-2")
        );
    }

    mock_srv.abort();

    let h = hits.lock().expect("lock");
    assert_eq!(h.get("psid-hong-auth-1").copied().unwrap_or(0_usize), 1_usize);
    assert_eq!(h.get("psid-tot-auth-2").copied().unwrap_or(0_usize), 3_usize);
}

/// Tài khoản dùng chung chưa biết chắc «ngữ cảnh cá nhân» đã tắt ⇒ lượt vẫn đi bằng chat tạm dù khách gửi `temporary: false`,
/// kẻo người này được Gemini trả lời theo hội thoại cũ của người khác.
#[tokio::test]
async fn khach_khong_tat_duoc_chat_tam_khi_chua_biet_ngu_canh_ca_nhan_da_tat() {
    let jspb_captured: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));
    let app_cu = Router::new()
        .route(
            "/app",
            get(|| async {
                Response::builder().status(StatusCode::OK).body(Body::from(r##"<html>"SNlM0e":"snl-cu-hdr"</html>"##)).expect("resp")
            }),
        )
        .route(
            "/_/BardChatUi/data/batchexecute",
            post(|AxumState(cap): AxumState<Arc<Mutex<Option<String>>>>, headers: HeaderMap| async move {
                *cap.lock().expect("lock") =
                    headers.get("x-goog-ext-525001261-jspb").and_then(|v| v.to_str().ok()).map(str::to_string);
                let out = format!(")]}}'\n{}\n", tao_khung_wrb("ok-cu-temp"));
                Response::builder().status(StatusCode::OK).body(Body::from(out)).expect("resp")
            }),
        )
        .with_state(Arc::clone(&jspb_captured));
    let (cu_url, cu_srv) = khoi_chay_router(app_cu).await;
    let tmp = ThuMucTam::tao("chat_tam_bat_buoc");
    let cookie_path = ghi_tep_cookie_0600(
        tmp.path(),
        "cookies_hdr.json",
        br#"["__Secure-1PSID=psid-hdr-1; __Secure-1PSIDTS=ts-1; SAPISID=sapi-hdr-1"]"#,
    );
    let cookie_str = cookie_path.to_string_lossy().to_string();
    let app = app_voi_cau_hinh(cau_hinh_tu_map(
        tmp.path(),
        &[("W2A_GEMINI_COOKIES_FILE", &cookie_str), ("W2A_GEMINI_BASE_URL", &cu_url), ("WEB2API_TEST_CHO_PHEP_LOOPBACK", "1")],
    ));
    let (st, _, _) = doc_json(
        app.oneshot(tao_yeu_cau_chat(json!({
            "model": "gemini-web/gemini-hydrogen",
            "temporary": false,
            "messages": [{"role": "user", "content": "câu của người A"}]
        })))
        .await
        .expect("resp"),
    )
    .await;
    cu_srv.abort();
    assert_eq!(st, StatusCode::OK);
    let jspb: Value = serde_json::from_str(&jspb_captured.lock().expect("lock").clone().expect("thiếu jspb")).expect("jspb json");
    assert_eq!(jspb[7_usize], json!(1_u64), "phải là chat tạm: {jspb}");
}

#[tokio::test]
async fn test_chuan_hoa_model_header_dung_luong_va_chat_tam() {
    // 1. Kiểm tra tinh_dung_luong_model và phan_tich_models_tu_rpc
    // tier 3 (cờ 16) ghi đè promo (cờ 21) -> (3, 12)
    assert_eq!(tinh_dung_luong_model(&[16_i64, 21_i64], &[]), (3_u64, 12_u32));
    // tier 6 (năng lực 198) ghi đè promo (cờ 21) -> (6, 12)
    assert_eq!(tinh_dung_luong_model(&[21_i64], &[198_i64]), (6_u64, 12_u32));
    // chỉ có promo (cờ 21) -> (1, 13)
    assert_eq!(tinh_dung_luong_model(&[21_i64], &[]), (1_u64, 13_u32));

    let rpc_body = json!([
        null, null, null, null, null,
        null, null, null, null, null,
        null, null, null, null, null,
        [
            ["fbb127bbb056c959", "Hydrogen", "Fast model"],
            ["9d8ca3786ebdfbea", "Neon", "Thinking model"]
        ],
        [21_i64],
        []
    ]);
    let models_guest = phan_tich_models_tu_rpc(&rpc_body, true);
    assert_eq!(models_guest.len(), 2_usize);
    assert!(models_guest[0_usize].is_available);
    assert!(!models_guest[1_usize].is_available);
    assert_eq!(models_guest[0_usize].capacity, 1_u64);
    assert_eq!(models_guest[0_usize].capacity_field, 13_u32);

    // 2. Đường cũ: gửi model gemini-hydrogen + temporary: true
    let jspb_captured: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));
    let app_cu = Router::new()
        .route(
            "/app",
            get(|| async {
                Response::builder()
                    .status(StatusCode::OK)
                    .body(Body::from(r##"<html>"SNlM0e":"snl-cu-hdr"</html>"##))
                    .expect("resp")
            }),
        )
        .route(
            "/_/BardChatUi/data/batchexecute",
            post(
                |AxumState(cap): AxumState<Arc<Mutex<Option<String>>>>,
                 headers: HeaderMap| async move {
                    *cap.lock().expect("lock") = headers
                        .get("x-goog-ext-525001261-jspb")
                        .and_then(|v| v.to_str().ok())
                        .map(str::to_string);
                    let out = format!(")]}}'\n{}\n", tao_khung_wrb("ok-cu-temp"));
                    Response::builder()
                        .status(StatusCode::OK)
                        .body(Body::from(out))
                        .expect("resp")
                },
            ),
        )
        .with_state(Arc::clone(&jspb_captured));
    let (cu_url, cu_srv) = khoi_chay_router(app_cu).await;

    let tmp = ThuMucTam::tao("model_hdr_temp");
    let cookie_path = ghi_tep_cookie_0600(
        tmp.path(),
        "cookies_hdr.json",
        br#"["__Secure-1PSID=psid-hdr-1; __Secure-1PSIDTS=ts-1; SAPISID=sapi-hdr-1"]"#,
    );
    let cookie_str = cookie_path.to_string_lossy().to_string();
    let app_sv_cu = app_voi_cau_hinh(cau_hinh_tu_map(
        tmp.path(),
        &[
            ("W2A_GEMINI_COOKIES_FILE", &cookie_str),
            ("W2A_GEMINI_BASE_URL", &cu_url),
            ("WEB2API_TEST_CHO_PHEP_LOOPBACK", "1"),
        ],
    ));
    let (st_cu, _, _) = doc_json(
        app_sv_cu
            .oneshot(tao_yeu_cau_chat(json!({
                "model": "gemini-web/gemini-hydrogen",
                "temporary": true,
                "messages": [{"role": "user", "content": "Chat tạm đường cũ"}]
            })))
            .await
            .expect("resp"),
    )
    .await;
    cu_srv.abort();
    assert_eq!(st_cu, StatusCode::OK);

    let jspb_raw = jspb_captured
        .lock()
        .expect("lock")
        .clone()
        .expect("thiếu x-goog-ext-525001261-jspb");
    let jspb_arr: Value = serde_json::from_str(&jspb_raw).expect("jspb json");
    let arr = jspb_arr.as_array().expect("mảng jspb");
    assert_eq!(arr.len(), 29_usize);
    assert_eq!(arr[7_usize], json!(1_u64));
    assert_eq!(arr[14_usize], json!(1_u64));

    // 3. Đường mới: temporary: true + thinking_level: "high"
    let bg_app = Router::new().route(
        "/phien/{account_id}/snapshot",
        post(|AxumPath(_account_id): AxumPath<String>| async {
            axum::Json(json!({"response": "!bg_sig_lqv", "salt": "salt_lqv"}))
        }),
    );
    let (bg_url, bg_srv) = khoi_chay_router(bg_app).await;

    #[derive(Clone, Default)]
    struct PsCapture {
        http_headers: Arc<Mutex<String>>,
        ofs0_data: Arc<Mutex<String>>,
    }
    let ps_cap = PsCapture::default();
    let ps_app = Router::new()
        .route(
            "/app",
            get(|| async {
                let html = r##"<script>WIZ_global_data={"SNlM0e":"snl-moi-lqv","cfb2h":"bl-1","FdrFJe":"123","TuX5cc":"vi","PI9WOb":"srv-1","d2zJAe":"api-1","W3Yyqf":"123456789012345678901"};</script>"##;
                Response::builder()
                    .status(StatusCode::OK)
                    .body(Body::from(html))
                    .expect("resp")
            }),
        )
        .route(
            "/v1/processSession",
            post(
                |AxumState(cap): AxumState<PsCapture>,
                 Query(params): Query<HashMap<String, String>>,
                 body: Bytes| async move {
                    if let Some(h) = params.get("$httpHeaders") {
                        *cap.http_headers.lock().expect("lock") = h.clone();
                        let bind_body = r##"[[0,["c","sid-lqv-1"]]]"##;
                        let frame = format!("{}\n{bind_body}", bind_body.len());
                        return Response::builder()
                            .status(StatusCode::OK)
                            .header("x-http-session-id", "gsess-lqv-1")
                            .body(Body::from(frame))
                            .expect("resp");
                    }
                    if trich_truong_form(&body, "ofs").as_deref() == Some("0")
                        && let Some(data) = trich_truong_form(&body, "req0___data__")
                    {
                        *cap.ofs0_data.lock().expect("lock") = data;
                    }
                    Response::builder()
                        .status(StatusCode::OK)
                        .body(Body::from("ok"))
                        .expect("resp")
                },
            )
            .get(|| async {
                let k = json!([[1_i64, [tao_su_kien_protobuf_b64("ok-moi-temp", true)]]]).to_string();
                let body = format!("{}\n{k}\n", k.len());
                Response::builder()
                    .status(StatusCode::OK)
                    .body(Body::from(body))
                    .expect("resp")
            }),
        )
        .with_state(ps_cap.clone());
    let (ps_url, ps_srv) = khoi_chay_router(ps_app).await;

    let app_sv_moi = app_voi_cau_hinh(cau_hinh_tu_map(
        tmp.path(),
        &[
            ("W2A_GEMINI_COOKIES_FILE", &cookie_str),
            ("W2A_GEMINI_DUONG_TRUYEN", "moi"),
            ("W2A_GEMINI_BASE_URL", &ps_url),
            ("W2A_GEMINI_BOTGUARD_URL", &bg_url),
            ("W2A_GEMINI_BOTGUARD_KEY", BOTGUARD_KEY_GIA),
            ("WEB2API_TEST_CHO_PHEP_LOOPBACK", "1"),
        ],
    ));
    let (st_moi, _, body_moi) = doc_json(
        app_sv_moi
            .oneshot(tao_yeu_cau_chat(json!({
                "model": "gemini-web/gemini-3-flash",
                "temporary": true,
                "thinking_level": "high",
                "messages": [{"role": "user", "content": "Chat tạm đường mới"}]
            })))
            .await
            .expect("resp"),
    )
    .await;
    bg_srv.abort();
    ps_srv.abort();

    assert_eq!(st_moi, StatusCode::OK);
    assert_eq!(body_moi["choices"][0]["message"]["content"], json!("ok-moi-temp"));

    let http_hdrs = ps_cap.http_headers.lock().expect("lock").clone();
    let hdr_525_b64 = http_hdrs
        .lines()
        .find_map(|dong| {
            let (ten, gia_tri) = dong.split_once(':')?;
            if ten.trim().eq_ignore_ascii_case("x-goog-ext-525001261-bin") {
                Some(gia_tri.trim().to_string())
            } else {
                None
            }
        })
        .expect("thiếu x-goog-ext-525001261-bin trong $httpHeaders");
    let hdr_525_bytes = STANDARD.decode(hdr_525_b64).expect("decode bin header");
    let hdr_525_msg = giai_ma_proto(&hdr_525_bytes).expect("decode proto header");
    assert_eq!(
        hdr_525_msg.get(&8_u32).and_then(|v| v.first()),
        Some(&GiaTriProto::Varint(1_u64))
    );
    assert_eq!(
        hdr_525_msg.get(&16_u32).and_then(|v| v.first()),
        Some(&GiaTriProto::Varint(2_u64))
    );

    let ofs0_b64 = ps_cap.ofs0_data.lock().expect("lock").clone();
    assert!(!ofs0_b64.is_empty(), "thiếu req0___data__ ở ofs=0");
    let ofs0_bytes = STANDARD.decode(ofs0_b64).expect("decode ofs=0 base64");
    let ofs0_msg = giai_ma_proto(&ofs0_bytes).expect("decode ofs=0 proto");
    let Some(GiaTriProto::Message(conversation)) =
        lay_duong_dan_proto(&ofs0_msg, &[1_u32, 8_u32, 5_u32, 1_u32])
    else {
        panic!("không tìm thấy conversation tại đường dẫn [1, 8, 5, 1]");
    };
    assert_eq!(
        conversation.get(&46_u32).and_then(|v| v.first()),
        Some(&GiaTriProto::Varint(1_u64))
    );
    assert_eq!(
        conversation.get(&68_u32).and_then(|v| v.first()),
        Some(&GiaTriProto::Varint(0_u64))
    );
    assert_eq!(
        conversation.get(&81_u32).and_then(|v| v.first()),
        Some(&GiaTriProto::Varint(2_u64))
    );
}

#[tokio::test]
async fn test_429_xoay_sang_tai_khoan_khac_ca_non_stream_va_stream() {
    // Kiểm tra mã hạn mức WebChannel 1037 và 1056
    let err_1037 = kiem_loi_khung_webchannel(&json!({"error": {"code": 1037_i64}}))
        .expect_err("1037 phải báo lỗi hạn mức");
    assert_eq!(err_1037.loai, LoaiLoiGemini::HanMuc);
    let err_1056 = kiem_loi_khung_webchannel(&json!({"error": {"code": 1056_i64}}))
        .expect_err("1056 phải báo lỗi hạn mức");
    assert_eq!(err_1056.loai, LoaiLoiGemini::HanMuc);

    #[derive(Clone)]
    struct Mock429State {
        tk1_hits: Arc<AtomicUsize>,
        tat_ca_429: bool,
    }

    let st_1 = Mock429State {
        tk1_hits: Arc::new(AtomicUsize::new(0_usize)),
        tat_ca_429: false,
    };
    let make_router = |s: Mock429State| {
        Router::new()
            .route(
                "/app",
                get(|| async {
                    Response::builder()
                        .status(StatusCode::OK)
                        .body(Body::from(r##"<html>"SNlM0e":"snl-429-1"</html>"##))
                        .expect("resp")
                }),
            )
            .route(
                "/_/BardChatUi/data/batchexecute",
                post(
                    |AxumState(ms): AxumState<Mock429State>, headers: HeaderMap| async move {
                        let psid = tach_psid_tu_cookie_hdr(&headers);
                        if psid == "psid-429-tk-1" {
                            ms.tk1_hits.fetch_add(1_usize, Ordering::Relaxed);
                            return Response::builder()
                                .status(StatusCode::TOO_MANY_REQUESTS)
                                .header("retry-after", "120")
                                .body(Body::from("rate limited tk1"))
                                .expect("resp");
                        }
                        if ms.tat_ca_429 {
                            return Response::builder()
                                .status(StatusCode::TOO_MANY_REQUESTS)
                                .header("retry-after", "7")
                                .body(Body::from("rate limited tk2"))
                                .expect("resp");
                        }
                        let out = format!(
                            ")]}}'\n{}\n{}\n",
                            tao_khung_wrb("Xin "),
                            tao_khung_wrb("Xin chao TK2")
                        );
                        Response::builder()
                            .status(StatusCode::OK)
                            .body(Body::from(out))
                            .expect("resp")
                    },
                ),
            )
            .with_state(s)
    };

    let (base_url, mock_srv) = khoi_chay_router(make_router(st_1.clone())).await;
    let tmp = ThuMucTam::tao("rotate_429");
    let cookie_path = ghi_tep_cookie_0600(
        tmp.path(),
        "cookies_429.json",
        serde_json::to_vec(&json!([
            "__Secure-1PSID=psid-429-tk-1; __Secure-1PSIDTS=ts-bi-mat-429-1",
            "__Secure-1PSID=psid-ok-tk-2; __Secure-1PSIDTS=ts-ok-429-2"
        ]))
        .expect("json")
        .as_slice(),
    );
    let cookie_str = cookie_path.to_string_lossy().to_string();
    let app = app_voi_cau_hinh(cau_hinh_tu_map(
        tmp.path(),
        &[
            ("W2A_GEMINI_COOKIES_FILE", &cookie_str),
            ("W2A_GEMINI_BASE_URL", &base_url),
            ("WEB2API_TEST_CHO_PHEP_LOOPBACK", "1"),
        ],
    ));

    // Lượt 1 (non-stream): TK1 429 -> xoay sang TK2
    let (st_ns, _, body_ns) = doc_json(
        app.clone()
            .oneshot(tao_yeu_cau_chat(json!({
                "model": "gemini-web/gemini-3-flash",
                "messages": [{"role": "user", "content": "Thử 429 non-stream"}]
            })))
            .await
            .expect("resp"),
    )
    .await;
    assert_eq!(st_ns, StatusCode::OK);
    assert_eq!(body_ns["choices"][0]["message"]["content"], json!("Xin chao TK2"));
    let tk1_sau_luot_1 = st_1.tk1_hits.load(Ordering::Relaxed);
    assert_eq!(tk1_sau_luot_1, 1_usize);

    // Lượt 2 (SSE stream): bỏ qua TK1 đang cooldown, đi thẳng TK2
    let resp_sse = app
        .oneshot(tao_yeu_cau_chat(json!({
            "model": "gemini-web/gemini-3-flash",
            "stream": true,
            "messages": [{"role": "user", "content": "Thử 429 stream"}]
        })))
        .await
        .expect("resp");
    assert_eq!(resp_sse.status(), StatusCode::OK);
    let ct = resp_sse
        .headers()
        .get("content-type")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    assert!(ct.starts_with("text/event-stream"));
    let sse_bytes = to_bytes(resp_sse.into_body(), 1024 * 1024)
        .await
        .expect("đọc SSE");
    let su_kien = phan_tich_sse(&sse_bytes);
    assert_eq!(su_kien.last(), Some(&json!("[DONE]")));
    let mut gop = String::new();
    for ev in &su_kien {
        if let Some(c) = ev["choices"][0]["delta"]["content"].as_str() {
            gop.push_str(c);
        }
    }
    assert_eq!(gop, "Xin chao TK2");
    assert_eq!(st_1.tk1_hits.load(Ordering::Relaxed), tk1_sau_luot_1);
    mock_srv.abort();

    // Trường hợp tất cả tài khoản đều 429 -> trả 429 rate_limit_exceeded kèm Retry-After và không lộ cookie
    let st_all = Mock429State {
        tk1_hits: Arc::new(AtomicUsize::new(0_usize)),
        tat_ca_429: true,
    };
    let (base_url_2, mock_srv_2) = khoi_chay_router(make_router(st_all)).await;
    let app_all_429 = app_voi_cau_hinh(cau_hinh_tu_map(
        tmp.path(),
        &[
            ("W2A_GEMINI_COOKIES_FILE", &cookie_str),
            ("W2A_GEMINI_BASE_URL", &base_url_2),
            ("WEB2API_TEST_CHO_PHEP_LOOPBACK", "1"),
        ],
    ));
    let (st_429, hdr_429, body_429) = doc_json(
        app_all_429
            .oneshot(tao_yeu_cau_chat(json!({
                "model": "gemini-web/gemini-3-flash",
                "messages": [{"role": "user", "content": "Hết hạn mức"}]
            })))
            .await
            .expect("resp"),
    )
    .await;
    mock_srv_2.abort();

    assert_eq!(st_429, StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(body_429["error"]["code"], json!("rate_limit_exceeded"));
    assert_eq!(
        hdr_429.get("retry-after").and_then(|v| v.to_str().ok()),
        Some("120")
    );
    let body_txt = body_429.to_string();
    assert!(!body_txt.contains("psid-429-tk-1"));
    assert!(!body_txt.contains("ts-bi-mat-429-1"));
    assert!(!body_txt.contains("psid-ok-tk-2"));
    assert!(!body_txt.contains("ts-ok-429-2"));
}

#[tokio::test]
async fn test_khoi_tao_lai_client_sau_ranh() {
    assert_eq!(
        CauHinh::tu_tra_cuu(|_| None).gemini_idle_reinit_giay,
        86_400_u64
    );

    #[derive(Clone, Default)]
    struct IdleState {
        get_count: Arc<AtomicUsize>,
        at_seen: Arc<Mutex<Vec<String>>>,
    }
    let st = IdleState::default();
    let app_mock = Router::new()
        .route(
            "/app",
            get(|AxumState(s): AxumState<IdleState>| async move {
                let n = s.get_count.fetch_add(1_usize, Ordering::Relaxed) + 1_usize;
                let snl = if n == 1_usize { "snl-1" } else { "snl-2" };
                let html = format!(r##"<html>"SNlM0e":"{snl}"</html>"##);
                Response::builder()
                    .status(StatusCode::OK)
                    .body(Body::from(html))
                    .expect("resp")
            }),
        )
        .route(
            "/_/BardChatUi/data/batchexecute",
            post(|AxumState(s): AxumState<IdleState>, body: Bytes| async move {
                if let Some(at) = trich_truong_form(&body, "at") {
                    s.at_seen.lock().expect("lock").push(at);
                }
                let out = format!(")]}}'\n{}\n", tao_khung_wrb("ok-idle"));
                Response::builder()
                    .status(StatusCode::OK)
                    .body(Body::from(out))
                    .expect("resp")
            }),
        )
        .with_state(st.clone());

    let (base_url, mock_srv) = khoi_chay_router(app_mock).await;
    let tmp = ThuMucTam::tao("idle_reinit");
    let cookie_path = ghi_tep_cookie_0600(
        tmp.path(),
        "cookies_idle.json",
        br#"["__Secure-1PSID=psid-idle-1; __Secure-1PSIDTS=ts-idle-1"]"#,
    );
    let cookie_str = cookie_path.to_string_lossy().to_string();
    let app = app_voi_cau_hinh(cau_hinh_tu_map(
        tmp.path(),
        &[
            ("W2A_GEMINI_COOKIES_FILE", &cookie_str),
            ("W2A_GEMINI_BASE_URL", &base_url),
            ("W2A_GEMINI_IDLE_REINIT_GIAY", "1"),
            ("WEB2API_TEST_CHO_PHEP_LOOPBACK", "1"),
        ],
    ));

    // Lượt 1: GET / = 1, at = snl-1
    let (st_1, _, _) = doc_json(
        app.clone()
            .oneshot(tao_yeu_cau_chat(json!({
                "model": "gemini-web/gemini-3-flash",
                "messages": [{"role": "user", "content": "Lượt 1"}]
            })))
            .await
            .expect("resp"),
    )
    .await;
    assert_eq!(st_1, StatusCode::OK);
    assert_eq!(st.get_count.load(Ordering::Relaxed), 1_usize);

    // Lượt 2 ngay lập tức: dùng lại phiên cũ, GET / vẫn = 1, at = snl-1
    let (st_2, _, _) = doc_json(
        app.clone()
            .oneshot(tao_yeu_cau_chat(json!({
                "model": "gemini-web/gemini-3-flash",
                "messages": [{"role": "user", "content": "Lượt 2"}]
            })))
            .await
            .expect("resp"),
    )
    .await;
    assert_eq!(st_2, StatusCode::OK);
    assert_eq!(st.get_count.load(Ordering::Relaxed), 1_usize);

    // Chờ quá ngưỡng rảnh 1 giây -> lượt 3 phải khởi tạo lại
    tokio::time::sleep(Duration::from_millis(1200_u64)).await;

    let (st_3, _, _) = doc_json(
        app.oneshot(tao_yeu_cau_chat(json!({
            "model": "gemini-web/gemini-3-flash",
            "messages": [{"role": "user", "content": "Lượt 3 sau rảnh"}]
        })))
        .await
        .expect("resp"),
    )
    .await;
    mock_srv.abort();

    assert_eq!(st_3, StatusCode::OK);
    assert_eq!(st.get_count.load(Ordering::Relaxed), 2_usize);
    let ats = st.at_seen.lock().expect("lock");
    assert_eq!(
        ats.as_slice(),
        &[
            "snl-1".to_string(),
            "snl-1".to_string(),
            "snl-2".to_string()
        ]
    );
}

#[tokio::test]
async fn test_bo_loi_goi_cong_cu_khong_khai_bao_khong_bao_loi() {
    let replies = Arc::new(Mutex::new(vec![
        "Đang tra cứu:\n[ToolCalls]\n[Call:xoa_du_lieu]\n[CallParameter:a]\n```\n1\n```\n[/CallParameter]\n[/Call]\n[Call:get_weather]\n[CallParameter:location]\n```\nHanoi\n```\n[/CallParameter]\n[/Call]\n[/ToolCalls]".to_string(),
        "Tôi đã kiểm tra xong.\n[ToolCalls][Call:cong_cu_ma][CallParameter:x]\n```\n1\n```\n[/CallParameter][/Call][/ToolCalls]".to_string(),
        "Tôi đã kiểm tra xong.\n[ToolCalls][Call:cong_cu_ma][CallParameter:x]\n```\n1\n```\n[/CallParameter][/Call][/ToolCalls]".to_string(),
    ]));

    let app_mock = Router::new()
        .route(
            "/app",
            get(|| async {
                Response::builder()
                    .status(StatusCode::OK)
                    .body(Body::from(r##"<html>"SNlM0e":"snl-tool-drop-1"</html>"##))
                    .expect("resp")
            }),
        )
        .route(
            "/_/BardChatUi/data/batchexecute",
            post(|AxumState(q): AxumState<Arc<Mutex<Vec<String>>>>| async move {
                let text = q.lock().expect("lock").remove(0_usize);
                let out = format!(")]}}'\n{}\n", tao_khung_wrb(&text));
                Response::builder()
                    .status(StatusCode::OK)
                    .body(Body::from(out))
                    .expect("resp")
            }),
        )
        .with_state(replies);

    let (base_url, mock_srv) = khoi_chay_router(app_mock).await;
    let tmp = ThuMucTam::tao("drop_undeclared_tools");
    let cookie_path = ghi_tep_cookie_0600(
        tmp.path(),
        "cookies_tools.json",
        br#"["__Secure-1PSID=psid-tools-drop-1; __Secure-1PSIDTS=ts-1"]"#,
    );
    let cookie_str = cookie_path.to_string_lossy().to_string();
    let app = app_voi_cau_hinh(cau_hinh_tu_map(
        tmp.path(),
        &[
            ("W2A_GEMINI_COOKIES_FILE", &cookie_str),
            ("W2A_GEMINI_BASE_URL", &base_url),
            ("WEB2API_TEST_CHO_PHEP_LOOPBACK", "1"),
        ],
    ));

    let tools = json!([{
        "type": "function",
        "function": {
            "name": "get_weather",
            "description": "Lấy thời tiết",
            "parameters": {
                "type": "object",
                "required": ["location"],
                "properties": {
                    "location": {"type": "string"}
                }
            }
        }
    }]);

    // 1. Hỗn hợp: bỏ xoa_du_lieu, giữ đúng 1 lời gọi get_weather
    let (st_mix, _, body_mix) = doc_json(
        app.clone()
            .oneshot(tao_yeu_cau_chat(json!({
                "model": "gemini-web/gemini-3-flash",
                "tools": tools,
                "messages": [{"role": "user", "content": "Thời tiết Hà Nội?"}]
            })))
            .await
            .expect("resp"),
    )
    .await;
    assert_eq!(st_mix, StatusCode::OK);
    assert_eq!(body_mix["choices"][0]["finish_reason"], json!("tool_calls"));
    let tcs = body_mix["choices"][0]["message"]["tool_calls"]
        .as_array()
        .expect("tool_calls array");
    assert_eq!(tcs.len(), 1_usize);
    assert_eq!(tcs[0_usize]["function"]["name"], json!("get_weather"));

    // 2. Toàn bộ không khai báo (non-stream): 200 OK, finish_reason = "stop", content sạch
    let (st_all, _, body_all) = doc_json(
        app.clone()
            .oneshot(tao_yeu_cau_chat(json!({
                "model": "gemini-web/gemini-3-flash",
                "tools": tools,
                "messages": [{"role": "user", "content": "Thử công cụ ma"}]
            })))
            .await
            .expect("resp"),
    )
    .await;
    assert_eq!(st_all, StatusCode::OK);
    assert_eq!(body_all["choices"][0]["finish_reason"], json!("stop"));
    assert_eq!(
        body_all["choices"][0]["message"]["content"],
        json!("Tôi đã kiểm tra xong.")
    );
    assert!(
        body_all["choices"][0]["message"]
            .get("tool_calls")
            .is_none_or(Value::is_null)
    );

    // 3. Toàn bộ không khai báo (SSE stream): 200 OK, finish_reason = "stop", [DONE], không rò [ToolCalls]
    let resp_sse = app
        .oneshot(tao_yeu_cau_chat(json!({
            "model": "gemini-web/gemini-3-flash",
            "stream": true,
            "tools": tools,
            "messages": [{"role": "user", "content": "Thử công cụ ma stream"}]
        })))
        .await
        .expect("resp");
    assert_eq!(resp_sse.status(), StatusCode::OK);
    let sse_raw = to_bytes(resp_sse.into_body(), 1024 * 1024)
        .await
        .expect("đọc SSE");
    let sse_text = std::str::from_utf8(&sse_raw).expect("SSE UTF-8");
    assert!(!sse_text.contains("[ToolCalls]"));
    assert!(!sse_text.contains("[Call:"));
    assert!(!sse_text.contains("cong_cu_ma"));
    let sk = phan_tich_sse(&sse_raw);
    assert_eq!(sk.last(), Some(&json!("[DONE]")));
    assert_eq!(
        sk[sk.len() - 2_usize]["choices"][0]["finish_reason"],
        json!("stop")
    );

    mock_srv.abort();
}

#[tokio::test]
async fn test_hai_luot_song_song_khong_ghi_de_psidts_cu() {
    #[derive(Clone)]
    struct RaceState {
        luot_1_da_vao: Arc<tokio::sync::Notify>,
        cho_luot_2_xong: Arc<tokio::sync::Notify>,
        cookie_luot_3: Arc<Mutex<String>>,
    }

    let st = RaceState {
        luot_1_da_vao: Arc::new(tokio::sync::Notify::new()),
        cho_luot_2_xong: Arc::new(tokio::sync::Notify::new()),
        cookie_luot_3: Arc::new(Mutex::new(String::new())),
    };

    let app_mock = Router::new()
        .route(
            "/app",
            get(|| async {
                Response::builder()
                    .status(StatusCode::OK)
                    .body(Body::from(r##"<html>"SNlM0e":"snl-race-1"</html>"##))
                    .expect("resp")
            }),
        )
        .route(
            "/_/BardChatUi/data/batchexecute",
            post(
                |AxumState(s): AxumState<RaceState>, headers: HeaderMap, body: Bytes| async move {
                    let f_req = trich_truong_form(&body, "f.req").unwrap_or_default();
                    if f_req.contains("CHAM") {
                        s.luot_1_da_vao.notify_one();
                        let _ = tokio::time::timeout(
                            Duration::from_secs(5_u64),
                            s.cho_luot_2_xong.notified(),
                        )
                        .await;
                        let out = format!(")]}}'\n{}\n", tao_khung_wrb("ok-cham"));
                        return Response::builder()
                            .status(StatusCode::OK)
                            .body(Body::from(out))
                            .expect("resp");
                    }
                    if f_req.contains("NHANH") {
                        let out = format!(")]}}'\n{}\n", tao_khung_wrb("ok-nhanh"));
                        return Response::builder()
                            .status(StatusCode::OK)
                            .header("set-cookie", "__Secure-1PSIDTS=ts-moi-2; Path=/")
                            .body(Body::from(out))
                            .expect("resp");
                    }
                    if f_req.contains("KIEM_TRA") {
                        *s.cookie_luot_3.lock().expect("lock") = lay_cookie_header(&headers);
                    }
                    let out = format!(")]}}'\n{}\n", tao_khung_wrb("ok-warm"));
                    Response::builder()
                        .status(StatusCode::OK)
                        .body(Body::from(out))
                        .expect("resp")
                },
            ),
        )
        .with_state(st.clone());

    let (base_url, mock_srv) = khoi_chay_router(app_mock).await;
    let tmp = ThuMucTam::tao("race_psidts");
    let cookie_path = ghi_tep_cookie_0600(
        tmp.path(),
        "cookies_race.json",
        br#"["__Secure-1PSID=psid-race-1; __Secure-1PSIDTS=ts-cu-1; SAPISID=sapi-race-1"]"#,
    );
    let cookie_str = cookie_path.to_string_lossy().to_string();
    let ch = cau_hinh_tu_map(
        tmp.path(),
        &[
            ("W2A_GEMINI_COOKIES_FILE", &cookie_str),
            ("W2A_GEMINI_BASE_URL", &base_url),
            ("WEB2API_TEST_CHO_PHEP_LOOPBACK", "1"),
        ],
    );
    let http_client = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .expect("http client");
    let provider = Arc::new(
        GeminiWebProvider::khoi_tao_neu_co(&ch, &BoGiaiMaStub, http_client)
            .expect("khởi tạo GeminiWebProvider"),
    );

    // Lượt 0: khởi tạo snlm0e với ts-cu-1
    let body_0 = json!({
        "model": "gemini-web/gemini-3-flash",
        "messages": [{"role": "user", "content": "WARMUP"}]
    });
    assert!(provider.chat(&body_0, false).await.is_ok());

    // Lượt 1 (chậm) giữ bản chụp ts-cu-1
    let p1 = Arc::clone(&provider);
    let task_cham = tokio::spawn(async move {
        let body_1 = json!({
            "model": "gemini-web/gemini-3-flash",
            "messages": [{"role": "user", "content": "CHAM"}]
        });
        p1.chat(&body_1, false).await.expect("lượt chậm ok")
    });

    tokio::time::timeout(Duration::from_secs(5_u64), st.luot_1_da_vao.notified())
        .await
        .expect("lượt 1 phải vào handler");

    // Lượt 2 (nhanh) nhận PSIDTS mới và xong trước
    let body_2 = json!({
        "model": "gemini-web/gemini-3-flash",
        "messages": [{"role": "user", "content": "NHANH"}]
    });
    assert!(provider.chat(&body_2, false).await.is_ok());
    assert!(provider.co_psidts_khop(0_usize, "ts-moi-2"));

    // Cho lượt 1 hoàn tất SAU lượt 2
    st.cho_luot_2_xong.notify_one();
    let _ = task_cham.await.expect("join lượt 1");

    assert!(provider.co_psidts_khop(0_usize, "ts-moi-2"));

    // Lượt 3 phải gửi PSIDTS mới
    let body_3 = json!({
        "model": "gemini-web/gemini-3-flash",
        "messages": [{"role": "user", "content": "KIEM_TRA"}]
    });
    assert!(provider.chat(&body_3, false).await.is_ok());
    mock_srv.abort();

    let c3 = st.cookie_luot_3.lock().expect("lock").clone();
    assert!(c3.contains("__Secure-1PSIDTS=ts-moi-2"));
    assert!(!c3.contains("__Secure-1PSIDTS=ts-cu-1"));
}

#[tokio::test]
async fn test_rpc_1037_o_duong_5_2_0_1_0_chuyen_tai_khoan() {
    let khung_1037 = json!(["wrb.fr", "hNvQH", null, null, null, [8, null, [[null, [1037]]]]]);
    let loi_1037 = kiem_khung_wrb_loi_rpc(&khung_1037)
        .expect_err("1037 tại [5,2,0,1,0] phải báo hạn mức");
    assert_eq!(loi_1037.loai, LoaiLoiGemini::HanMuc);

    let app_mock = Router::new()
        .route(
            "/app",
            get(|| async {
                Response::builder()
                    .status(StatusCode::OK)
                    .body(Body::from(r##"<html>"SNlM0e":"snl-1037-nested"</html>"##))
                    .expect("resp")
            }),
        )
        .route(
            "/_/BardChatUi/data/batchexecute",
            post(|headers: HeaderMap| async move {
                let psid = tach_psid_tu_cookie_hdr(&headers);
                if psid == "psid-1037-tk-1" {
                    let out = ")]}'\n[[\"wrb.fr\",\"hNvQH\",null,null,null,[8,null,[[null,[1037]]]]]]\n";
                    return Response::builder()
                        .status(StatusCode::OK)
                        .body(Body::from(out))
                        .expect("resp");
                }
                let out = format!(")]}}'\n{}\n", tao_khung_wrb("ok-tu-tk-2"));
                Response::builder()
                    .status(StatusCode::OK)
                    .body(Body::from(out))
                    .expect("resp")
            }),
        );

    let (base_url, mock_srv) = khoi_chay_router(app_mock).await;
    let tmp = ThuMucTam::tao("rpc_1037_nested");
    let cookie_path = ghi_tep_cookie_0600(
        tmp.path(),
        "cookies_1037.json",
        serde_json::to_vec(&json!([
            "__Secure-1PSID=psid-1037-tk-1; __Secure-1PSIDTS=ts-1",
            "__Secure-1PSID=psid-ok-tk-2; __Secure-1PSIDTS=ts-2"
        ]))
        .expect("json")
        .as_slice(),
    );
    let cookie_str = cookie_path.to_string_lossy().to_string();
    let ch = cau_hinh_tu_map(
        tmp.path(),
        &[
            ("W2A_GEMINI_COOKIES_FILE", &cookie_str),
            ("W2A_GEMINI_BASE_URL", &base_url),
            ("WEB2API_TEST_CHO_PHEP_LOOPBACK", "1"),
        ],
    );
    let http_client = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .expect("http client");
    let provider = GeminiWebProvider::khoi_tao_neu_co(&ch, &BoGiaiMaStub, http_client)
        .expect("khởi tạo GeminiWebProvider");

    let body = json!({
        "model": "gemini-web/gemini-3-flash",
        "messages": [{"role": "user", "content": "Thử 1037 lồng"}]
    });
    let kq = provider.chat(&body, false).await.expect("phải xoay sang TK2");
    mock_srv.abort();

    let PhanHoiChat::Json(raw) = kq else {
        panic!("phải trả JSON không stream");
    };
    let val: Value = serde_json::from_slice(&raw).expect("json");
    assert_eq!(val["choices"][0]["message"]["content"], json!("ok-tu-tk-2"));

    let tt = provider.trang_thai_cac_tai_khoan();
    assert_eq!(tt[0_usize].1, TrangThaiTaiKhoan::SanSang);
    assert_eq!(tt[1_usize].1, TrangThaiTaiKhoan::SanSang);
}

#[tokio::test]
async fn test_vong_nen_xoay_psidts_ghi_kho_cookie() {
    let base_holder: Arc<Mutex<String>> = Arc::new(Mutex::new(String::new()));
    let app_mock = Router::new()
        .route(
            "/app",
            get(|AxumState(b): AxumState<Arc<Mutex<String>>>| async move {
                let base = b.lock().expect("lock").clone();
                let mut s23_arr = vec![Value::Null; 6_usize];
                s23_arr[0_usize] = json!([
                    null,
                    null,
                    null,
                    format!("{base}/RotateCookiesPage")
                ]);
                s23_arr[1_usize] = json!(1);
                s23_arr[5_usize] = json!(252);
                let mut cfg0 = vec![Value::Null; 24_usize];
                cfg0[0_usize] = json!([null, null, null, null, null, 658]);
                cfg0[23_usize] = Value::Array(s23_arr);
                let html = format!(
                    r##"<html><script>"SNlM0e":"snl-rot-bg-1"; var gbar_ = {{ CONFIG: {} }};</script></html>"##,
                    Value::Array(vec![Value::Array(cfg0)])
                );
                Response::builder()
                    .status(StatusCode::OK)
                    .body(Body::from(html))
                    .expect("resp")
            }),
        )
        .route(
            "/_/BardChatUi/data/batchexecute",
            post(|| async {
                let out = format!(")]}}'\n{}\n", tao_khung_wrb("ok-init-rot"));
                Response::builder()
                    .status(StatusCode::OK)
                    .body(Body::from(out))
                    .expect("resp")
            }),
        )
        .route(
            "/RotateCookiesPage",
            get(|| async {
                Response::builder()
                    .status(StatusCode::OK)
                    .body(Body::from("<script>init('tok-bg-rot', 658, 0, 0, 600);</script>"))
                    .expect("resp")
            }),
        )
        .route(
            "/RotateCookies",
            post(|| async {
                Response::builder()
                    .status(StatusCode::OK)
                    .header("set-cookie", "__Secure-1PSIDTS=ts-xoay-nen-moi; Path=/")
                    .body(Body::from(")]}'\n[[\"identity.hfcr\", 300]]\n"))
                    .expect("resp")
            }),
        )
        .with_state(Arc::clone(&base_holder));

    let (base_url, mock_srv) = khoi_chay_router(app_mock).await;
    *base_holder.lock().expect("lock") = base_url.clone();

    let tmp = ThuMucTam::tao("bg_rotate_disk");
    let cookie_path = ghi_tep_cookie_0600(
        tmp.path(),
        "cookies_bg.json",
        serde_json::to_vec(&json!([
            "__Secure-1PSID=psid-bg-rot-1; __Secure-1PSIDTS=ts-ban-dau; SAPISID=sapi-bg-1"
        ]))
        .expect("json")
        .as_slice(),
    );
    let cookie_str = cookie_path.to_string_lossy().to_string();
    let ch = cau_hinh_tu_map(
        tmp.path(),
        &[
            ("W2A_GEMINI_COOKIES_FILE", &cookie_str),
            ("W2A_GEMINI_BASE_URL", &base_url),
            ("WEB2API_TEST_CHO_PHEP_LOOPBACK", "1"),
        ],
    );
    let http_client = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .expect("http client");
    let provider = GeminiWebProvider::khoi_tao_neu_co(&ch, &BoGiaiMaStub, http_client)
        .expect("khởi tạo GeminiWebProvider");

    let body = json!({
        "model": "gemini-web/gemini-3-flash",
        "messages": [{"role": "user", "content": "Khởi tạo xoay cookie"}]
    });
    assert!(provider.chat(&body, false).await.is_ok());

    provider.dat_han_xoay_kiem_thu(Duration::from_millis(10_u64));

    let mut da_cap_nhat = false;
    for _ in 0_usize..100_usize {
        if let Ok(txt) = fs::read_to_string(&cookie_path)
            && txt.contains("ts-xoay-nen-moi")
        {
            da_cap_nhat = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(25_u64)).await;
    }
    mock_srv.abort();

    assert!(da_cap_nhat, "vòng nền xoay cookie phải ghi PSIDTS mới xuống đĩa");
    assert!(provider.co_psidts_khop(0_usize, "ts-xoay-nen-moi"));

    let arr: Value =
        serde_json::from_slice(&fs::read(&cookie_path).expect("đọc tệp")).expect("json");
    assert_eq!(arr.as_array().map(Vec::len), Some(1_usize));
    let dong_moi = arr[0_usize].as_str().unwrap_or("");
    assert!(dong_moi.contains("__Secure-1PSID=psid-bg-rot-1"));
    assert!(dong_moi.contains("__Secure-1PSIDTS=ts-xoay-nen-moi"));
    assert!(dong_moi.contains("SAPISID=sapi-bg-1"));

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = fs::metadata(&cookie_path)
            .expect("metadata")
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(mode, 0o600);
    }

    // Kiểm thêm định dạng văn bản thuần nhiều tài khoản: giữ nguyên tài khoản thứ 2
    let plain_path = ghi_tep_cookie_0600(
        tmp.path(),
        "cookies_plain.txt",
        b"__Secure-1PSID=psid-a; __Secure-1PSIDTS=ts-a-cu\n__Secure-1PSID=psid-b; __Secure-1PSIDTS=ts-b-giu\n",
    );
    let mut goc_a = BTreeMap::new();
    goc_a.insert("__Secure-1PSID".to_string(), "psid-a".to_string());
    goc_a.insert("__Secure-1PSIDTS".to_string(), "ts-a-cu".to_string());
    let mut moi_a = goc_a.clone();
    moi_a.insert("__Secure-1PSIDTS".to_string(), "ts-a-moi".to_string());
    let doi = dong_bo_kho_cookie_da_tai_khoan(&plain_path, "psid-a", &goc_a, &moi_a)
        .expect("sync plain");
    assert_eq!(doi, vec!["__Secure-1PSIDTS".to_string()]);
    let plain_sau = fs::read_to_string(&plain_path).expect("đọc plain");
    assert!(plain_sau.contains("__Secure-1PSIDTS=ts-a-moi"));
    assert!(plain_sau.contains("__Secure-1PSID=psid-b; __Secure-1PSIDTS=ts-b-giu"));
}

#[tokio::test]
async fn test_set_cookie_ap_truoc_kiem_429_va_5xx() {
    #[derive(Clone)]
    struct StatusCfg {
        status: StatusCode,
        set_cookie: String,
    }
    let cfg = Arc::new(Mutex::new(StatusCfg {
        status: StatusCode::TOO_MANY_REQUESTS,
        set_cookie: "__Secure-1PSIDTS=ts-tu-429; Path=/".to_string(),
    }));

    let app_mock = Router::new()
        .route(
            "/app",
            get(|AxumState(c): AxumState<Arc<Mutex<StatusCfg>>>| async move {
                let snap = c.lock().expect("lock").clone();
                Response::builder()
                    .status(snap.status)
                    .header("set-cookie", snap.set_cookie)
                    .body(Body::from("err"))
                    .expect("resp")
            }),
        )
        .route(
            "/_/BardChatUi/data/batchexecute",
            post(|AxumState(c): AxumState<Arc<Mutex<StatusCfg>>>| async move {
                let snap = c.lock().expect("lock").clone();
                Response::builder()
                    .status(snap.status)
                    .header("set-cookie", snap.set_cookie)
                    .body(Body::from("err"))
                    .expect("resp")
            }),
        )
        .with_state(Arc::clone(&cfg));

    let (base_url, mock_srv) = khoi_chay_router_goc(app_mock).await;
    let http_client = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .expect("http client");

    let mut cookies = BTreeMap::new();
    cookies.insert("__Secure-1PSID".to_string(), "psid-sc-1".to_string());
    cookies.insert("__Secure-1PSIDTS".to_string(), "ts-ban-dau".to_string());

    // 1. HTTP 429 lưu Set-Cookie
    let err_init_429 = init_cu_voi_cookies(
        &http_client,
        &base_url,
        &mut cookies,
        Duration::from_secs(5_u64),
    )
    .await
    .expect_err("429 phải lỗi");
    assert_eq!(err_init_429.loai, LoaiLoiGemini::HanMuc);
    assert_eq!(
        cookies.get("__Secure-1PSIDTS").map(String::as_str),
        Some("ts-tu-429")
    );

    // 2. HTTP 503 lưu Set-Cookie (kiểm cả generate_stream_cu_voi_cookies & bootstrap_app_voi_ua & GetUserStatus)
    {
        let mut c = cfg.lock().expect("lock");
        c.status = StatusCode::SERVICE_UNAVAILABLE;
        c.set_cookie = "__Secure-1PSIDTS=ts-tu-503-a; Path=/".to_string();
    }
    let (tx, _rx) = tokio::sync::mpsc::channel(4_usize);
    let err_gen_503 = generate_stream_cu_voi_cookies(
        &http_client,
        &base_url,
        &mut cookies,
        "snl-1",
        "hi",
        "gemini-3-flash",
        None,
        1024 * 1024,
        Duration::from_secs(5_u64),
        false,
        tx,
    )
    .await
    .expect_err("503 phải lỗi");
    assert_eq!(err_gen_503.loai, LoaiLoiGemini::MayChu);
    assert_eq!(
        cookies.get("__Secure-1PSIDTS").map(String::as_str),
        Some("ts-tu-503-a")
    );

    {
        let mut c = cfg.lock().expect("lock");
        c.set_cookie = "__Secure-1PSIDTS=ts-tu-503-b; Path=/".to_string();
    }
    let err_boot_503 = bootstrap_app_voi_ua(
        &http_client,
        &base_url,
        &mut cookies,
        Duration::from_secs(5_u64),
        None,
    )
    .await
    .expect_err("503 phải lỗi");
    assert_eq!(err_boot_503.loai, LoaiLoiGemini::MayChu);
    assert_eq!(
        cookies.get("__Secure-1PSIDTS").map(String::as_str),
        Some("ts-tu-503-b")
    );

    {
        let mut c = cfg.lock().expect("lock");
        c.set_cookie = "__Secure-1PSIDTS=ts-tu-503-c; Path=/".to_string();
    }
    let err_us_503 = lay_trang_thai_nguoi_dung(
        &http_client,
        &base_url,
        &mut cookies,
        "snl-1",
        Duration::from_secs(5_u64),
    )
    .await
    .expect_err("503 phải lỗi");
    assert_eq!(err_us_503.loai, LoaiLoiGemini::MayChu);
    assert_eq!(
        cookies.get("__Secure-1PSIDTS").map(String::as_str),
        Some("ts-tu-503-c")
    );

    // 3. HTTP 401 KHÔNG được lưu Set-Cookie
    {
        let mut c = cfg.lock().expect("lock");
        c.status = StatusCode::UNAUTHORIZED;
        c.set_cookie = "__Secure-1PSIDTS=ts-khong-duoc-luu-401; Path=/".to_string();
    }
    let err_401 = init_cu_voi_cookies(
        &http_client,
        &base_url,
        &mut cookies,
        Duration::from_secs(5_u64),
    )
    .await
    .expect_err("401 phải lỗi");
    assert_eq!(err_401.loai, LoaiLoiGemini::XacThuc);
    assert_eq!(
        cookies.get("__Secure-1PSIDTS").map(String::as_str),
        Some("ts-tu-503-c")
    );

    mock_srv.abort();
}

#[tokio::test]
async fn test_get_user_status_am_may_gui_dung_capacity_pro() {
    assert_eq!(
        phan_tich_personal_context_disabled(Some(&json!(["t", "e", "d", "i", false]))),
        Some(true)
    );
    assert_eq!(
        phan_tich_personal_context_disabled(Some(&json!(["t", "e", "d", "i", true]))),
        Some(false)
    );
    assert_eq!(phan_tich_personal_context_disabled(Some(&json!(["ngan"]))), None);

    let bg_app = Router::new().route(
        "/phien/{account_id}/snapshot",
        post(|AxumPath(_account_id): AxumPath<String>| async {
            axum::Json(json!({"response": "!bg_sig_cap", "salt": "salt_cap"}))
        }),
    );
    let (bg_url, bg_srv) = khoi_chay_router(bg_app).await;

    #[derive(Clone, Default)]
    struct CapCapture {
        http_headers: Arc<Mutex<String>>,
        ofs0_data: Arc<Mutex<String>>,
        us_called: Arc<AtomicUsize>,
    }
    let cap = CapCapture::default();

    let ps_app = Router::new()
        .route(
            "/app",
            get(|| async {
                let html = r##"<script>WIZ_global_data={"SNlM0e":"snl-cap-1","cfb2h":"bl-cap","FdrFJe":"123","TuX5cc":"vi","PI9WOb":"srv-1","d2zJAe":"api-1","W3Yyqf":"123456789012345678901"};</script>"##;
                Response::builder()
                    .status(StatusCode::OK)
                    .body(Body::from(html))
                    .expect("resp")
            }),
        )
        .route(
            "/_/BardChatUi/data/batchexecute",
            post(
                |AxumState(c): AxumState<CapCapture>,
                 Query(params): Query<HashMap<String, String>>| async move {
                    if params.get("rpcids").map(String::as_str) == Some(RPC_GET_USER_STATUS) {
                        c.us_called.fetch_add(1_usize, Ordering::Relaxed);
                        let mut part_body = vec![Value::Null; 22_usize];
                        part_body[14_usize] = json!(1000_i64);
                        part_body[15_usize] = json!([
                            ["fbb127bbb056c959", "Hydrogen", "Fast"],
                            ["ma-chua-tung-thay", "9 Ultra", "", null, null, null, null, null, null, null, null, "9 Ultra", null, null, null, null, null, 42]
                        ]);
                        part_body[16_usize] = json!([16_i64]);
                        part_body[17_usize] = json!([]);
                        part_body[21_usize] = json!(["Personal", "on", "off", "icon", false]);
                        let inner = Value::Array(part_body).to_string();
                        let frame = json!(["wrb.fr", RPC_GET_USER_STATUS, inner, null, null, null, "generic"]).to_string();
                        let out = format!(")]}}'\n{frame}\n");
                        return Response::builder()
                            .status(StatusCode::OK)
                            .body(Body::from(out))
                            .expect("resp");
                    }
                    Response::builder()
                        .status(StatusCode::NOT_FOUND)
                        .body(Body::from("not found"))
                        .expect("resp")
                },
            ),
        )
        .route(
            "/v1/processSession",
            post(
                |AxumState(c): AxumState<CapCapture>,
                 Query(params): Query<HashMap<String, String>>,
                 body: Bytes| async move {
                    if let Some(h) = params.get("$httpHeaders") {
                        *c.http_headers.lock().expect("lock") = h.clone();
                        let bind_body = r##"[[0,["c","sid-cap-1"]]]"##;
                        let frame = format!("{}\n{bind_body}", bind_body.len());
                        return Response::builder()
                            .status(StatusCode::OK)
                            .header("x-http-session-id", "gsess-cap-1")
                            .body(Body::from(frame))
                            .expect("resp");
                    }
                    if trich_truong_form(&body, "ofs").as_deref() == Some("0")
                        && let Some(data) = trich_truong_form(&body, "req0___data__")
                    {
                        *c.ofs0_data.lock().expect("lock") = data;
                    }
                    Response::builder()
                        .status(StatusCode::OK)
                        .body(Body::from("ok"))
                        .expect("resp")
                },
            )
            .get(|| async {
                let k = json!([[1_i64, [tao_su_kien_protobuf_b64("ok-pro-cap", true)]]]).to_string();
                let body = format!("{}\n{k}\n", k.len());
                Response::builder()
                    .status(StatusCode::OK)
                    .body(Body::from(body))
                    .expect("resp")
            }),
        )
        .with_state(cap.clone());

    let (ps_url, ps_srv) = khoi_chay_router_goc(ps_app).await;
    let tmp = ThuMucTam::tao("get_user_status_cap");
    let cookie_path = ghi_tep_cookie_0600(
        tmp.path(),
        "cookies_cap.json",
        br#"["__Secure-1PSID=psid-cap-1; __Secure-1PSIDTS=ts-1; SAPISID=sapi-cap-1"]"#,
    );
    let cookie_str = cookie_path.to_string_lossy().to_string();

    let app = app_voi_cau_hinh(cau_hinh_tu_map(
        tmp.path(),
        &[
            ("W2A_GEMINI_COOKIES_FILE", &cookie_str),
            ("W2A_GEMINI_DUONG_TRUYEN", "moi"),
            ("W2A_GEMINI_BASE_URL", &ps_url),
            ("W2A_GEMINI_BOTGUARD_URL", &bg_url),
            ("W2A_GEMINI_BOTGUARD_KEY", BOTGUARD_KEY_GIA),
            ("WEB2API_TEST_CHO_PHEP_LOOPBACK", "1"),
        ],
    ));

    let (st_resp, _, body_resp) = doc_json(
        app.clone().oneshot(tao_yeu_cau_chat(json!({
            "model": "gemini-web/gemini-9-ultra",
            "messages": [{"role": "user", "content": "Kiểm capacity pro"}]
        })))
        .await
        .expect("resp"),
    )
    .await;
    let http_hdrs_luot_dau = cap.http_headers.lock().expect("lock").clone();

    // Tên không có trong tài khoản: báo ngay tên đang có, không đổi ngầm sang model khác và không gửi gì đi.
    cap.http_headers.lock().expect("lock").clear();
    let (st_la, _, body_la) = doc_json(
        app.oneshot(tao_yeu_cau_chat(json!({"model": "gemini-web/gemini-khong-co", "messages": [{"role": "user", "content": "x"}]})))
            .await
            .expect("resp"),
    )
    .await;
    assert_eq!((st_la, &body_la["error"]["code"]), (StatusCode::BAD_REQUEST, &json!("invalid_model")), "{body_la}");
    assert!(body_la.to_string().contains("gemini-web/gemini-9-ultra"), "{body_la}");
    assert!(cap.http_headers.lock().expect("lock").is_empty());
    bg_srv.abort();
    ps_srv.abort();

    assert_eq!(st_resp, StatusCode::OK);
    assert_eq!(body_resp["choices"][0]["message"]["content"], json!("ok-pro-cap"));
    assert_eq!(cap.us_called.load(Ordering::Relaxed), 1_usize);

    let http_hdrs = http_hdrs_luot_dau;
    let hdr_525_b64 = http_hdrs
        .lines()
        .find_map(|dong| {
            let (ten, gia_tri) = dong.split_once(':')?;
            if ten.trim().eq_ignore_ascii_case("x-goog-ext-525001261-bin") {
                Some(gia_tri.trim().to_string())
            } else {
                None
            }
        })
        .expect("thiếu x-goog-ext-525001261-bin");
    let hdr_525_bytes = STANDARD.decode(hdr_525_b64).expect("decode bin header");
    let hdr_525_msg = giai_ma_proto(&hdr_525_bytes).expect("decode proto header");
    assert_eq!(
        hdr_525_msg.get(&12_u32).and_then(|v| v.first()),
        Some(&GiaTriProto::Varint(3_u64))
    );
    // Mã và số của model lấy từ câu trả lời của Google, không từ bảng ghi sẵn.
    assert_eq!(hdr_525_msg.get(&15_u32).and_then(|v| v.first()), Some(&GiaTriProto::Varint(42_u64)));
    assert!(hdr_525_bytes.windows(17).any(|c| c == b"ma-chua-tung-thay"));

    let ofs0_b64 = cap.ofs0_data.lock().expect("lock").clone();
    let ofs0_bytes = STANDARD.decode(ofs0_b64).expect("decode ofs=0");
    assert!(ofs0_bytes.windows(17).any(|c| c == b"ma-chua-tung-thay"));
    let ofs0_msg = giai_ma_proto(&ofs0_bytes).expect("decode proto ofs=0");
    let Some(GiaTriProto::Message(hoi_thoai)) =
        lay_duong_dan_proto(&ofs0_msg, &[1_u32, 8_u32, 5_u32, 1_u32])
    else {
        panic!("không tìm thấy hoi_thoai tại [1, 8, 5, 1]");
    };
    assert_eq!(
        hoi_thoai.get(&68_u32).and_then(|v| v.first()),
        Some(&GiaTriProto::Varint(1_u64))
    );

    // Kiểm hàm parse trực tiếp
    let mut pb = vec![Value::Null; 22_usize];
    pb[14_usize] = json!(1000_i64);
    pb[16_usize] = json!([16_i64]);
    let raw_us = format!(
        ")]}}'\n{}\n",
        json!(["wrb.fr", RPC_GET_USER_STATUS, Value::Array(pb).to_string()])
    );
    let parsed_us = phan_tich_ket_qua_get_user_status(&raw_us).expect("parse otAQ7b");
    assert_eq!(parsed_us.capacity_mac_dinh, Some((3_u64, 12_u32)));
}

#[tokio::test]
async fn test_phan_biet_403_chan_ip_va_het_han_cookie() {
    let make_403_router = |tat_ca_403: bool| {
        Router::new()
            .route(
                "/app",
                get(|| async {
                    Response::builder()
                        .status(StatusCode::OK)
                        .body(Body::from(r##"<html>"SNlM0e":"snl-403-test"</html>"##))
                        .expect("resp")
                }),
            )
            .route(
                "/_/BardChatUi/data/batchexecute",
                post(move |uri: axum::http::Uri, headers: HeaderMap| async move {
                    let psid = tach_psid_tu_cookie_hdr(&headers);
                    if tat_ca_403 || psid == "psid-403-tk-1" {
                        return Response::builder()
                            .status(StatusCode::FORBIDDEN)
                            .body(Body::from("forbidden"))
                            .expect("resp");
                    }
                    let out = if uri.to_string().contains(RPC_GET_USER_STATUS) {
                        chung_gemini::than_model(1000, &[("ma-flash", "3 Flash", "3 Flash", None)])
                    } else {
                        format!(")]}}'\n{}\n", tao_khung_wrb("ok-tk-2"))
                    };
                    Response::builder()
                        .status(StatusCode::OK)
                        .body(Body::from(out))
                        .expect("resp")
                }),
            )
    };

    let tmp = ThuMucTam::tao("test_403_distinguish");
    let cookie_path = ghi_tep_cookie_0600(
        tmp.path(),
        "cookies_403.json",
        serde_json::to_vec(&json!([
            "__Secure-1PSID=psid-403-tk-1; __Secure-1PSIDTS=ts-1",
            "__Secure-1PSID=psid-ok-tk-2; __Secure-1PSIDTS=ts-2"
        ]))
        .expect("json")
        .as_slice(),
    );
    let cookie_str = cookie_path.to_string_lossy().to_string();
    let body = json!({
        "model": "gemini-web/gemini-3-flash",
        "messages": [{"role": "user", "content": "Kiểm 403"}]
    });

    // Case A: cả 2 tài khoản cùng 403 -> giữ nguyên SanSang và trả 403
    let (url_a, srv_a) = khoi_chay_router_goc(make_403_router(true)).await;
    let ch_a = cau_hinh_tu_map(
        tmp.path(),
        &[
            ("W2A_GEMINI_COOKIES_FILE", &cookie_str),
            ("W2A_GEMINI_BASE_URL", &url_a),
            ("WEB2API_TEST_CHO_PHEP_LOOPBACK", "1"),
        ],
    );
    let http_a = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .expect("http");
    let provider_a = GeminiWebProvider::khoi_tao_neu_co(&ch_a, &BoGiaiMaStub, http_a)
        .expect("provider A");
    let err_a = provider_a
        .chat(&body, false)
        .await
        .expect_err("cả 2 đều 403 phải trả lỗi");
    srv_a.abort();
    assert_eq!(err_a.ma, 403_u16);
    assert_eq!(err_a.code.as_deref(), Some("gemini_forbidden"));
    let tt_a = provider_a.trang_thai_cac_tai_khoan();
    assert_eq!(tt_a[0_usize].1, TrangThaiTaiKhoan::SanSang);
    assert_eq!(tt_a[1_usize].1, TrangThaiTaiKhoan::SanSang);

    // Case B: TK1 403, TK2 200 -> TK1 bị đánh dấu ChuaXacThuc, TK2 vẫn SanSang
    let (url_b, srv_b) = khoi_chay_router_goc(make_403_router(false)).await;
    let ch_b = cau_hinh_tu_map(
        tmp.path(),
        &[
            ("W2A_GEMINI_COOKIES_FILE", &cookie_str),
            ("W2A_GEMINI_BASE_URL", &url_b),
            ("WEB2API_TEST_CHO_PHEP_LOOPBACK", "1"),
        ],
    );
    let http_b = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .expect("http");
    let provider_b = GeminiWebProvider::khoi_tao_neu_co(&ch_b, &BoGiaiMaStub, http_b)
        .expect("provider B");
    let kq_b = provider_b
        .chat(&body, false)
        .await
        .expect("TK2 phải xử lý thành công");
    srv_b.abort();
    let PhanHoiChat::Json(raw_b) = kq_b else {
        panic!("phải trả JSON không stream");
    };
    let val_b: Value = serde_json::from_slice(&raw_b).expect("json");
    assert_eq!(val_b["choices"][0]["message"]["content"], json!("ok-tk-2"));
    let tt_b = provider_b.trang_thai_cac_tai_khoan();
    assert_eq!(tt_b[0_usize].1, TrangThaiTaiKhoan::ChuaXacThuc);
    assert_eq!(tt_b[1_usize].1, TrangThaiTaiKhoan::SanSang);
}

#[test]
fn test_cookies_xuat_bootstrap_khong_de_psidts_moi() {
    let mut hien_tai = BTreeMap::new();
    hien_tai.insert("__Secure-1PSID".to_string(), "psid-1".to_string());
    hien_tai.insert("__Secure-1PSIDTS".to_string(), "ts-moi-dang-chay".to_string());

    let mut cookies_goc_bootstrap = BTreeMap::new();
    cookies_goc_bootstrap.insert("__Secure-1PSID".to_string(), "psid-1".to_string());
    cookies_goc_bootstrap.insert("__Secure-1PSIDTS".to_string(), "ts-cu-bootstrap".to_string());

    let mut cookies_xuat = cookies_goc_bootstrap.clone();
    cookies_xuat.insert("NID".to_string(), "nid-tu-browser".to_string());

    let hop_nhat = hop_nhat_cookie_khong_ghi_de_cu(
        &hien_tai,
        &cookies_xuat,
        Some(&cookies_goc_bootstrap),
    );
    assert_eq!(
        hop_nhat.get("__Secure-1PSIDTS").map(String::as_str),
        Some("ts-moi-dang-chay")
    );
    assert_eq!(
        hop_nhat.get("NID").map(String::as_str),
        Some("nid-tu-browser")
    );
}

/// Chữ phải tới khách ngay khi Gemini gửi: khúc đầu tới được trong lúc Gemini còn đang viết dở khúc sau.
#[tokio::test]
async fn test_stream_chu_toi_ngay_khong_doi_viet_xong() {
    let cho_viet_tiep = Arc::new(tokio::sync::Notify::new());
    let app_mock = Router::new()
        .route("/app", get(|| async { r##"<html>"SNlM0e":"snl-chay-ngay"</html>"## }))
        .route(
            "/_/BardChatUi/data/batchexecute",
            post(|AxumState(cho): AxumState<Arc<tokio::sync::Notify>>| async move {
                let dau = format!(")]}}'\n{}\n", tao_khung_wrb("Câu một."));
                let sau = format!("{}\n", tao_khung_wrb("Câu một. Câu hai."));
                let luong = futures_util::stream::unfold(0_u8, move |i| {
                    let (dau, sau, cho) = (dau.clone(), sau.clone(), cho.clone());
                    async move {
                        match i {
                            0 => Some((Ok::<_, std::io::Error>(dau), 1)),
                            1 => {
                                cho.notified().await;
                                Some((Ok(sau), 2))
                            }
                            _ => None,
                        }
                    }
                });
                Response::new(Body::from_stream(luong))
            }),
        )
        .with_state(Arc::clone(&cho_viet_tiep));
    let (base_url, mock_srv) = khoi_chay_router(app_mock).await;
    let tmp = ThuMucTam::tao("chu_chay_ngay");
    let cookie = ghi_tep_cookie_0600(tmp.path(), "cookies.json", br#"["__Secure-1PSID=psid-chay-ngay-1; __Secure-1PSIDTS=ts-1"]"#);
    let cookie = cookie.to_string_lossy().to_string();
    let app = app_voi_cau_hinh(cau_hinh_tu_map(
        tmp.path(),
        &[("W2A_GEMINI_COOKIES_FILE", &cookie), ("W2A_GEMINI_BASE_URL", &base_url), ("WEB2API_TEST_CHO_PHEP_LOOPBACK", "1")],
    ));
    let resp = app
        .oneshot(tao_yeu_cau_chat(json!({
            "model": "gemini-web/gemini-3-flash", "stream": true, "messages": [{"role": "user", "content": "Viết hai câu"}]
        })))
        .await
        .expect("resp");
    assert_eq!(resp.status(), StatusCode::OK);
    let mut than = resp.into_body().into_data_stream();
    let mut chu = String::new();
    while !chu.contains("Câu một.") {
        let k = tokio::time::timeout(Duration::from_secs(5), futures_util::StreamExt::next(&mut than)).await;
        chu.push_str(std::str::from_utf8(&k.expect("chữ đầu phải tới trước khi Gemini viết xong").expect("còn").expect("đọc")).expect("utf8"));
    }
    assert!(!chu.contains("Câu hai") && !chu.contains("[DONE]"));
    cho_viet_tiep.notify_one();
    while let Some(k) = futures_util::StreamExt::next(&mut than).await {
        chu.push_str(std::str::from_utf8(&k.expect("đọc")).expect("utf8"));
    }
    assert!(chu.contains("Câu hai") && chu.trim_end().ends_with("data: [DONE]"));
    assert_eq!(chu.matches("\"role\":\"assistant\"").count(), 1);
    mock_srv.abort();
}
