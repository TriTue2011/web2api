#![allow(dead_code)]
#![forbid(unsafe_code)]

use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::sync::atomic::{AtomicU64, Ordering};

use axum::Router;
use axum::body::{Body, to_bytes};
use axum::http::{HeaderMap, Method, Request, StatusCode};
use axum::routing::post;
use axum::Json;
use serde_json::{Value, json};
use tower::ServiceExt;

use may_chu::cau_hinh::CauHinh;
use may_chu::crypto::{
    BoBamSha256, BoGiaiMaKhoa, PHIEN_BAN_MA_HOA, TIEN_TO_MA_HOA,
};
use may_chu::kho::{
    doc_admin_key_chi_doc, duong_an_toan_trong_goc, kiem_tra_tep_khoa_chinh, tinh_aad,
};
use may_chu::ssrf::{kiem_va_phan_giai_url, la_ip_hop_le};
use may_chu::xac_thuc::{BoDemDongThoi, DanhTinh, LoaiNguoiGoi, kiem_tra_pham_vi};
use may_chu::{AppState, phien_ban, tao_router};

const KHOA_QT_GIA: &str = "khoa-quan-tri-gia-0001";
const KHOA_KHACH_1: &str = "w2a_0000000000000000000000000000000000000000001";
const KHOA_KHACH_2: &str = "w2a_0000000000000000000000000000000000000000002";
const KHOA_KHACH_CU: &str = "w2a_0000000000000000000000000000000000000000003";

const BAM_1: &str = "1111111111111111111111111111111111111111111111111111111111111111";
const BAM_2: &str = "2222222222222222222222222222222222222222222222222222222222222222";
const BAM_CU: &str = "3333333333333333333333333333333333333333333333333333333333333333";

const KHOA_CHINH_HEX: &str = "000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f";

struct ThuMucTam {
    duong_dan: PathBuf,
}

impl ThuMucTam {
    fn tao(nhan: &str) -> Self {
        static DEM: AtomicU64 = AtomicU64::new(0);
        let id = DEM.fetch_add(1, Ordering::Relaxed);
        let pid = std::process::id();
        let dir = std::env::temp_dir().join(format!("w2a-may-chu-test-{nhan}-{pid}-{id}"));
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

/// Stub băm ánh xạ các khoá giả trong test (không tự cài SHA-256).
struct BoBamStub {
    bang: BTreeMap<Vec<u8>, String>,
}

impl BoBamStub {
    fn mac_dinh() -> Arc<Self> {
        let mut bang = BTreeMap::new();
        bang.insert(KHOA_KHACH_1.as_bytes().to_vec(), BAM_1.to_string());
        bang.insert(KHOA_KHACH_2.as_bytes().to_vec(), BAM_2.to_string());
        bang.insert(KHOA_KHACH_CU.as_bytes().to_vec(), BAM_CU.to_string());
        Arc::new(Self { bang })
    }
}

impl BoBamSha256 for BoBamStub {
    fn bam_hex(&self, du_lieu: &[u8]) -> Result<String, String> {
        if let Some(hex) = self.bang.get(du_lieu) {
            return Ok(hex.clone());
        }
        Ok("ffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff".to_string())
    }
}

#[derive(Clone)]
struct GoiMaStub {
    khoa: [u8; 32],
    nonce: [u8; 12],
    aad: Vec<u8>,
    ban_ma: Vec<u8>,
    ban_ro: Vec<u8>,
}

/// Stub giải mã W2A1 kiểm đúng khoá + nonce + AAD + bản mã đã đăng ký (không tự cài AES-GCM).
#[derive(Default)]
struct BoGiaiMaStub {
    danh_sach: Mutex<Vec<GoiMaStub>>,
}

impl BoGiaiMaStub {
    fn moi() -> Arc<Self> {
        Arc::new(Self::default())
    }

    fn dong_goi(&self, khoa: &[u8; 32], nonce: &[u8; 12], aad: &[u8], ban_ro: &[u8]) -> Vec<u8> {
        let mut ban_ma = ban_ro.to_vec();
        ban_ma.extend_from_slice(&[0xaa_u8; 16]);
        let mut out = Vec::with_capacity(17 + ban_ma.len());
        out.extend_from_slice(TIEN_TO_MA_HOA);
        out.push(PHIEN_BAN_MA_HOA);
        out.extend_from_slice(nonce);
        out.extend_from_slice(&ban_ma);
        self.danh_sach
            .lock()
            .expect("lock")
            .push(GoiMaStub {
                khoa: *khoa,
                nonce: *nonce,
                aad: aad.to_vec(),
                ban_ma,
                ban_ro: ban_ro.to_vec(),
            });
        out
    }
}

impl BoGiaiMaKhoa for BoGiaiMaStub {
    fn giai_ma(
        &self,
        khoa: &[u8; 32],
        nonce: &[u8; 12],
        ban_ma_va_tag: &[u8],
        aad: &[u8],
    ) -> Result<Vec<u8>, String> {
        let ds = self.danh_sach.lock().expect("lock");
        for m in ds.iter() {
            if &m.khoa == khoa
                && &m.nonce == nonce
                && m.ban_ma.as_slice() == ban_ma_va_tag
                && m.aad.as_slice() == aad
            {
                return Ok(m.ban_ro.clone());
            }
        }
        Err("Giải mã W2A1 stub thất bại (sai khoá, sai AAD hoặc dữ liệu hỏng)".to_string())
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
    let state = AppState::voi_crypto(ch, BoGiaiMaStub::moi(), BoBamStub::mac_dinh())
        .expect("khởi tạo AppState");
    tao_router(state)
}

async fn doc_json(resp: axum::response::Response) -> (StatusCode, HeaderMap, Value) {
    let status = resp.status();
    let headers = resp.headers().clone();
    let bytes = to_bytes(resp.into_body(), 1024 * 1024)
        .await
        .expect("đọc thân phản hồi");
    let json: Value = serde_json::from_slice(&bytes).expect("phản hồi là JSON hợp lệ");
    (status, headers, json)
}

fn ghi_khoa_khach(dir: &Path, gia_tri: Value) {
    let raw = serde_json::to_vec_pretty(&gia_tri).expect("serialize");
    fs::write(dir.join("khoa_khach.json"), raw).expect("ghi khoa_khach.json");
}

fn ghi_manifest_module(dir: &Path, id: &str, tien_to: &str, cung_cap: &[&str]) {
    let mod_dir = dir.join("modules").join(id);
    fs::create_dir_all(&mod_dir).expect("tạo thư mục module");
    let mf = json!({
        "id": id,
        "ten": format!("Module {id}"),
        "mo_ta": "Module giả lập kiểm thử",
        "loai": "ai",
        "giao_thuc": "openai",
        "tien_to": tien_to,
        "hang": "A",
        "truong_cau_hinh": [],
        "tai_nguyen": {"mang_ra": []},
        "cung_cap": cung_cap
    });
    fs::write(
        mod_dir.join("manifest.json"),
        serde_json::to_vec_pretty(&mf).expect("serialize"),
    )
    .expect("ghi manifest");
}

fn ghi_modules_da_cai(dir: &Path, ids: &[&str]) {
    let ds: Vec<Value> = ids
        .iter()
        .map(|id| {
            json!({
                "id": id,
                "cai_luc": "2026-01-01T00:00:00Z",
                "cau_hinh_cong_khai": {}
            })
        })
        .collect();
    fs::write(
        dir.join("modules.json"),
        serde_json::to_vec_pretty(&json!({ "modules": ds })).expect("serialize"),
    )
    .expect("ghi modules.json");
}



use axum::extract::State;
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use base64::Engine as _;

/// Máy chủ OpenAI + GitHub giả. Token giả là JWT không chữ ký.
#[derive(Clone, Default)]
struct Gia {
    /// access token → các câu trả lời lần lượt (mã, header thêm, thân); hết thì lặp câu cuối. Không có → 401.
    tra: Arc<Mutex<HashMap<String, Vec<(u16, Vec<(&'static str, String)>, String)>>>>,
    /// refresh token → (mã, thân). Không có → 400 refresh_token_reused.
    oauth: Arc<Mutex<HashMap<String, (u16, Value)>>>,
    goi: Arc<Mutex<Vec<(HeaderMap, Value)>>>,
    hoi_muc: Arc<Mutex<Vec<HeaderMap>>>,
    tra_muc: Arc<Mutex<Option<(u16, Value)>>>,
    lam_moi: Arc<Mutex<Vec<Value>>>,
    models: Arc<Mutex<Vec<String>>>,
    /// access token → model duy nhất gói đó có.
    model_rieng: Arc<Mutex<HashMap<String, &'static str>>>,
    da_gui_dau: Arc<tokio::sync::Notify>,
    gui_tiep: Arc<tokio::sync::Notify>,
}

fn token(email: &str, exp: u64, so: u32) -> String {
    let b = |v: Value| base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(v.to_string());
    let c = json!({"exp": exp, "so": so, "https://api.openai.com/profile": {"email": email},
        "https://api.openai.com/auth": {"chatgpt_account_id": format!("acc-{email}"), "chatgpt_plan_type": "plus"}});
    format!("{}.{}.gia", b(json!({"alg":"none"})), b(c))
}

const XA: u64 = 4_000_000_000;

async fn may_chu(g: Gia) -> u16 {
    async fn responses(State(g): State<Gia>, h: HeaderMap, Json(b): Json<Value>) -> Response {
        let k = h["authorization"].to_str().expect("auth").trim_start_matches("Bearer ").to_string();
        g.goi.lock().expect("lock").push((h, b));
        let mut tra = g.tra.lock().expect("lock");
        let Some(ds) = tra.get_mut(&k) else {
            return (StatusCode::UNAUTHORIZED, Json(json!({"error":{"code":"token_expired","message":"hết hạn"}}))).into_response();
        };
        let (ma, hd, than) = if ds.len() > 1 { ds.remove(0) } else { ds[0].clone() };
        // «|» trong thân = nghỉ 50 ms, để hai phần tới bằng hai gói mạng riêng.
        // «||» thì chờ lượt khác ghi nghỉ xong mới gửi phần sau.
        let cho = than.contains("||").then(|| (g.da_gui_dau.clone(), g.gui_tiep.clone()));
        let phan: Vec<String> = than.replace("||", "|").split('|').map(str::to_string).collect();
        let than = Body::from_stream(futures_util::stream::unfold((phan.into_iter().enumerate(), cho), |(mut p, mut cho)| async move {
            let (i, k) = p.next()?;
            if i > 0 && let Some((da_gui_dau, gui_tiep)) = cho.take() {
                da_gui_dau.notify_one();
                gui_tiep.notified().await;
            }
            tokio::time::sleep(std::time::Duration::from_millis(if i > 0 { 50 } else { 0 })).await;
            Some((Ok::<_, std::io::Error>(k), (p, cho)))
        }));
        let mut r = (StatusCode::from_u16(ma).expect("mã"), than).into_response();
        for (a, v) in hd {
            r.headers_mut().insert(a, v.parse().expect("header"));
        }
        r
    }
    async fn oauth(State(g): State<Gia>, Json(b): Json<Value>) -> Response {
        g.lam_moi.lock().expect("lock").push(b.clone());
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        // Như thật: refresh token chỉ dùng được một lần.
        let (ma, v) = g.oauth.lock().expect("lock").remove(b["refresh_token"].as_str().expect("rt"))
            .unwrap_or((400, json!({"error": {"code": "refresh_token_reused"}})));
        if v["cho"] == true {
            g.da_gui_dau.notify_one();
            g.gui_tiep.notified().await;
        }
        (StatusCode::from_u16(ma).expect("mã"), Json(v)).into_response()
    }
    async fn models(State(g): State<Gia>, req: axum::extract::Request) -> Json<Value> {
        g.models.lock().expect("lock").push(req.uri().query().unwrap_or("").to_string());
        let k = req.headers()["authorization"].to_str().expect("auth").trim_start_matches("Bearer ").to_string();
        if let Some(m) = g.model_rieng.lock().expect("lock").get(&k) {
            return Json(json!({"models": [{"slug": m, "visibility": "list"}]}));
        }
        Json(json!({"models": [
            {"slug":"gpt-b","display_name":"B","visibility":"list","priority":2,"supported_reasoning_levels":[{"effort":"high"},{"effort":"low"}]},
            {"slug":"gpt-an","display_name":"Ẩn","visibility":"hide","priority":0},
            {"slug":"gpt-a","display_name":"A","visibility":"list","priority":1}]}))
    }
    async fn han_muc(State(g): State<Gia>, h: HeaderMap) -> Response {
        g.hoi_muc.lock().expect("sổ").push(h);
        let (ma, v) = g.tra_muc.lock().expect("sổ").clone().unwrap_or((403, json!({})));
        if v["cho"] == true {
            g.da_gui_dau.notify_one();
            g.gui_tiep.notified().await;
        }
        (StatusCode::from_u16(ma).expect("mã"), Json(v)).into_response()
    }
    let app = Router::new()
        .route("/backend-api/codex/responses", post(responses))
        .route("/backend-api/codex/models", get(models))
        .route("/backend-api/wham/usage", get(han_muc))
        .route("/oauth/token", post(oauth))
        .route("/repos/openai/codex/releases/latest", get(|| async { Json(json!({"tag_name":"rust-v9.8.7"})) }))
        .with_state(g);
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let cong = l.local_addr().expect("addr").port();
    tokio::spawn(async move { let _ = axum::serve(l, app).await; });
    cong
}

fn sse(ds: &[Value]) -> String {
    ds.iter().map(|v| format!("event: {}\ndata: {v}\n\n", v["type"].as_str().unwrap_or(""))).collect()
}

fn tra_chu(chu: &str) -> (u16, Vec<(&'static str, String)>, String) {
    (200, vec![], sse(&[
        json!({"type":"response.created","response":{}}),
        json!({"type":"response.output_item.added","output_index":0,"item":{"type":"message"}}),
        json!({"type":"response.output_text.delta","output_index":0,"delta":chu}),
        json!({"type":"response.output_item.done","output_index":0,"item":{"type":"message","content":[{"type":"output_text","text":chu}]}}),
        json!({"type":"response.completed","response":{"usage":{"input_tokens":7,"output_tokens":2,"total_tokens":9,"input_tokens_details":{"cached_tokens":4}}}}),
    ]))
}

fn tep_tk(dir: &Path) -> PathBuf {
    dir.join("bi_mat/mo-dun/openaicodex/tai_khoan.json")
}

fn doc_kho(dir: &Path) -> Value {
    serde_json::from_slice(&fs::read(tep_tk(dir)).expect("đọc kho")).expect("json")
}

/// Kho như bản Python để lại: mỗi phần tử (mã, access, refresh).
fn ghi_kho(dir: &Path, ds: &[(&str, &str, &str)]) {
    let ds: Vec<Value> = ds.iter().map(|(m, a, r)| json!({"ma_tai_khoan":m,"access_token":a,"refresh_token":r,
        "email":"","plan":"","expires_at":0,"trang_thai":"hoat_dong","device_id":"giu-nguyen","so_401":0,"restore_at":null})).collect();
    fs::create_dir_all(tep_tk(dir).parent().expect("cha")).expect("thư mục");
    fs::write(tep_tk(dir), json!({"tai_khoan": ds}).to_string()).expect("ghi kho");
}

fn cai(dir: &Path, cong: u16, hat: &[&str]) {
    ghi_manifest_module(dir, "openaicodex", "openaicodex", &["chat"]);
    fs::write(dir.join("modules.json"), json!({"modules":[{"id":"openaicodex","cai_luc":"2026-01-01T00:00:00Z",
        "cau_hinh_cong_khai":{"co_so_url":format!("http://127.0.0.1:{cong}")}}]}).to_string()).expect("modules");
    if !hat.is_empty() {
        fs::create_dir_all(dir.join("bi_mat")).expect("bi_mat");
        fs::write(dir.join("bi_mat/openaicodex.json"), json!({"refresh_token": hat}).to_string()).expect("hạt");
    }
}

fn app(dir: &Path) -> Router {
    app_voi_cau_hinh(cau_hinh_tu_map(dir, &[("WEB2API_TEST_CHO_PHEP_LOOPBACK", "1")]))
}

async fn goi(app: &Router, than: Value) -> (StatusCode, HeaderMap, String) {
    let r = app.clone().oneshot(Request::builder().method(Method::POST).uri("/v1/chat/completions")
        .header("Authorization", format!("Bearer {KHOA_QT_GIA}")).body(Body::from(than.to_string())).expect("req")).await.expect("resp");
    let (st, h) = (r.status(), r.headers().clone());
    let b = to_bytes(r.into_body(), 1024 * 1024).await.expect("body");
    (st, h, String::from_utf8_lossy(&b).to_string())
}

fn hoi() -> Value {
    json!({"model":"openaicodex/gpt-a","messages":[{"role":"user","content":"chào"}]})
}

fn js(s: &str) -> Value {
    serde_json::from_str(s).unwrap_or_else(|_| panic!("không phải JSON: {s}"))
}

fn chu(b: &str) -> String {
    js(b)["choices"][0]["message"]["content"].as_str().unwrap_or("").to_string()
}

/// Dựng máy với các tài khoản (email, exp) kèm refresh token `rt-<email>`; trả access token từng tài khoản.
async fn dung(nhan: &str, tk: &[(&str, u64)]) -> (ThuMucTam, Gia, Vec<String>, u16) {
    let (tmp, g) = (ThuMucTam::tao(nhan), Gia::default());
    let at: Vec<String> = tk.iter().map(|(e, x)| token(e, *x, 1)).collect();
    let rt: Vec<String> = tk.iter().map(|(e, _)| format!("rt-{e}")).collect();
    let ma: Vec<String> = tk.iter().map(|(e, _)| format!("tk-{e}")).collect();
    ghi_kho(tmp.path(), &(0..tk.len()).map(|i| (ma[i].as_str(), at[i].as_str(), rt[i].as_str())).collect::<Vec<_>>());
    let cong = may_chu(g.clone()).await;
    cai(tmp.path(), cong, &[]);
    (tmp, g, at, cong)
}

fn dat(g: &Gia, at: &str, tra: Vec<(u16, Vec<(&'static str, String)>, String)>) {
    g.tra.lock().expect("lock").insert(at.to_string(), tra);
}

fn dat_oauth(g: &Gia, rt: &str, at: &str, rt_moi: &str) {
    g.oauth.lock().expect("lock").insert(rt.into(), (200, json!({"access_token":at,"refresh_token":rt_moi,"expires_in":3600})));
}

fn tam_dung_codex(state: &AppState, email: &[&str]) {
    state.nha_cung_cap.dat_tam_dung(BTreeMap::from([(
        "openaicodex".to_string(),
        email.iter().map(|e| e.to_lowercase()).collect(),
    )]));
}

#[tokio::test]
async fn han_muc_tach_hai_cua_so_va_do_lai_dung_tai_khoan() {
    let email = email_cua_bai("cx_han_muc");
    let (t, g, at, _) = dung("cx_han_muc", &[(&email, XA)]).await;
    let mut tra = tra_chu("ổn");
    tra.1 = vec![
        ("x-codex-primary-used-percent", "23".into()),
        ("x-codex-primary-window-minutes", "300".into()),
        ("x-codex-primary-reset-at", "2000000000".into()),
        ("x-codex-secondary-used-percent", "71".into()),
        ("x-codex-secondary-window-minutes", "10080".into()),
        ("x-codex-secondary-reset-at", "2000500000".into()),
    ];
    dat(&g, &at[0], vec![tra]);
    let ch = cau_hinh_tu_map(t.path(), &[("WEB2API_TEST_CHO_PHEP_LOOPBACK", "1")]);
    let state = AppState::voi_crypto(ch, BoGiaiMaStub::moi(), BoBamStub::mac_dinh()).expect("AppState");
    let app = tao_router(state.clone());
    let n = state.nha_cung_cap.tim("openaicodex").expect("Codex");
    let lk = n.lien_ket().expect("liên kết");
    assert!(lk.cac_muc(&email).is_empty());
    assert_eq!(goi(&app, hoi()).await.0, StatusCode::OK);
    let ds = lk.cac_muc(&email.to_uppercase());
    assert_eq!(ds.len(), 2);
    let luc = ds[0]["luc_do"].as_u64().expect("giây epoch");
    assert!(luc > 0);
    assert_eq!(ds[0], json!({
        "ten":"chinh", "nhan":"5 giờ", "con_lai":null, "tong":null,
        "da_dung_pct":23.0, "reset_luc":2000000000, "luc_do":luc
    }));
    assert_eq!(ds[1], json!({
        "ten":"phu", "nhan":"7 ngày", "con_lai":null, "tong":null,
        "da_dung_pct":71.0, "reset_luc":2000500000, "luc_do":luc
    }));
    assert_eq!(lk.han_muc(&email).expect("mức gộp")["da_dung_pct"], json!(71.0));
    assert!(lk.cac_muc(&email_cua_bai("cx_khac")).is_empty());

    // Đảo độ dài để phát hiện nhãn chép cứng theo tên cửa sổ.
    let moi = json!({"plan_type":"plus","rate_limit":{
        "primary_window":{"used_percent":81,"reset_at":2000600000,"limit_window_seconds":604800},
        "secondary_window":{"used_percent":12.5,"reset_at":2000100000,"limit_window_seconds":18000}
    }});
    *g.tra_muc.lock().expect("sổ") = Some((200, moi.clone()));
    lk.do_lai(&email).expect("có cách hỏi").await.expect("đo lại");
    {
        let ds = g.hoi_muc.lock().expect("sổ");
        assert_eq!(ds.len(), 1);
        let h = &ds[0];
        let chat = g.goi.lock().expect("sổ");
        for k in ["authorization", "chatgpt-account-id", "originator", "user-agent"] {
            assert_eq!(h[k], chat[0].0[k]);
        }
    }
    let ds = lk.cac_muc(&email);
    assert_eq!(ds.len(), 2);
    assert_eq!(ds[0]["nhan"], "7 ngày");
    assert_eq!(ds[0]["da_dung_pct"], json!(81.0));
    assert_eq!(ds[0]["reset_luc"], json!(2000600000));
    assert_eq!(ds[1]["nhan"], "5 giờ");
    assert_eq!(ds[1]["da_dung_pct"], json!(12.5));
    assert_eq!(ds[1]["reset_luc"], json!(2000100000));
    let gop = lk.han_muc(&email).expect("mức gộp");
    assert_eq!(gop["goi"], "plus");
    assert_eq!(gop["da_dung_pct"], json!(81.0));

    let mut la = moi.clone();
    la["plan_type"] = json!("free");
    la["rate_limit"]["primary_window"]["used_percent"] = json!(4);
    la["rate_limit"]["secondary_window"]["used_percent"] = json!("sai");
    let mut thieu_phu = la.clone();
    thieu_phu["rate_limit"].as_object_mut().expect("cửa sổ").remove("secondary_window");
    let mut thieu_chinh = moi.clone();
    thieu_chinh["rate_limit"].as_object_mut().expect("cửa sổ").remove("primary_window");
    thieu_chinh["rate_limit"]["secondary_window"]["used_percent"] = json!(105);
    let mut sai_ca_hai = la.clone();
    sai_ca_hai["rate_limit"]["primary_window"]["used_percent"] = json!(-1);
    let mut thieu_hoi = moi.clone();
    thieu_hoi["rate_limit"]["primary_window"].as_object_mut().expect("cửa sổ").remove("reset_at");
    let mut thieu_do_dai = moi.clone();
    thieu_do_dai["rate_limit"]["secondary_window"].as_object_mut().expect("cửa sổ").remove("limit_window_seconds");
    let mut qua_tran = moi;
    qua_tran["dem"] = json!("x".repeat(256 * 1024));
    for (ma, than) in [
        (403, json!({"error":{"message":format!("{} {email}", at[0])}})),
        (200, sai_ca_hai),
        (200, json!({"rate_limit":{}})),
        (200, json!({"rate_limit":{"primary_window":null,"secondary_window":null}})),
        (200, thieu_hoi),
        (200, thieu_do_dai),
        (200, qua_tran),
    ] {
        *g.tra_muc.lock().expect("sổ") = Some((ma, than));
        let loi = lk.do_lai(&email).expect("có cách hỏi").await.expect_err("phải báo lỗi");
        assert!(!loi.is_empty() && !loi.contains(&at[0]) && !loi.contains(&email) && !loi.contains("://"));
        if ma == 403 {
            assert!(loi.contains("403"));
        }
        assert_eq!(lk.cac_muc(&email), ds, "không ghi đè số cũ");
        assert_eq!(lk.han_muc(&email).expect("mức gộp"), gop);
    }
    assert_eq!(g.hoi_muc.lock().expect("sổ").len(), 8);

    // Một cửa sổ sai hoặc vắng mặt không làm mất mẫu hợp lệ của cửa sổ kia.
    for than in [la, thieu_phu] {
        *g.tra_muc.lock().expect("sổ") = Some((200, than));
        lk.do_lai(&email).expect("đo").await.expect("nhận cửa sổ chính");
        let sau = lk.cac_muc(&email);
        assert_eq!(sau.len(), 2);
        assert_eq!(sau[0]["da_dung_pct"], json!(4.0));
        assert_eq!(sau[1], ds[1]);
        assert_eq!(lk.han_muc(&email).expect("mức gộp")["goi"], "free");
    }
    let chinh = lk.cac_muc(&email)[0].clone();
    *g.tra_muc.lock().expect("sổ") = Some((200, thieu_chinh));
    lk.do_lai(&email).expect("đo").await.expect("nhận cửa sổ phụ");
    let sau = lk.cac_muc(&email);
    assert_eq!(sau.len(), 2);
    assert_eq!(sau[0], chinh);
    assert_eq!(sau[1]["da_dung_pct"], json!(100.0));
    assert_eq!(lk.han_muc(&email).expect("mức gộp")["da_dung_pct"], json!(100.0));

    // Tên gói phản chiếu mã phiên: giữ gói cũ, vẫn nhận số đo hợp lệ.
    for goi in [at[0].clone(), format!("Bearer {}", at[0]), format!("rt-{email}")] {
        *g.tra_muc.lock().expect("sổ") = Some((200, json!({"plan_type":goi,"rate_limit":{
            "secondary_window":{"used_percent":35,"reset_at":null,"limit_window_seconds":18000}
        }})));
        lk.do_lai(&email).expect("đo").await.expect("nhận cửa sổ phụ");
        let gop = lk.han_muc(&email).expect("mức gộp");
        assert_eq!(gop["da_dung_pct"], json!(35.0));
        assert!(gop["goi"] == "plus", "không thay gói bằng mã phiên");
        assert!(n.goi_tai_khoan(&email).as_deref() == Some("plus"), "không lưu mã phiên vào gói");
    }
}

#[tokio::test]
async fn han_muc_cung_email_bo_qua_phien_dau_da_chet() {
    let email = email_cua_bai("cx_muc_hai_phien");
    let (t, g, at, _) = dung("cx_muc_hai_phien", &[(&email, XA)]).await;
    let sau = token(&email, XA, 2);
    ghi_kho(t.path(), &[("tk-dau", &at[0], "rt-dau"), ("tk-sau", &sau, "rt-sau")]);
    let mut kho = doc_kho(t.path());
    kho["tai_khoan"][0]["trang_thai"] = json!("vo_hieu");
    fs::write(tep_tk(t.path()), kho.to_string()).expect("ghi kho");
    let mut tra = tra_chu("ổn");
    tra.1 = vec![
        ("x-codex-primary-used-percent", "23".into()),
        ("x-codex-primary-window-minutes", "300".into()),
    ];
    dat(&g, &sau, vec![tra]);
    *g.tra_muc.lock().expect("sổ") = Some((200, json!({"plan_type":"plus","rate_limit":{
        "primary_window":{"used_percent":42,"reset_at":null,"limit_window_seconds":18000},
        "secondary_window":null
    }})));
    let ch = cau_hinh_tu_map(t.path(), &[("WEB2API_TEST_CHO_PHEP_LOOPBACK", "1")]);
    let state = AppState::voi_crypto(ch, BoGiaiMaStub::moi(), BoBamStub::mac_dinh()).expect("AppState");
    let app = tao_router(state.clone());
    let n = state.nha_cung_cap.tim("openaicodex").expect("Codex");
    let lk = n.lien_ket().expect("liên kết");
    assert_eq!(lk.dung_duoc(&email), Some(true));
    assert_eq!(goi(&app, hoi()).await.0, StatusCode::OK);
    assert_eq!(lk.cac_muc(&email)[0]["da_dung_pct"], json!(23.0));
    lk.do_lai(&email).expect("đo").await.expect("dùng phiên sau");
    assert_eq!(lk.cac_muc(&email)[0]["da_dung_pct"], json!(42.0));
    let gop = lk.han_muc(&email).expect("mức gộp");
    assert_eq!(gop["da_dung_pct"], json!(42.0));
    assert_eq!(gop["goi"], "plus");
    assert_eq!(gop["luc_do"], lk.cac_muc(&email)[0]["luc_do"]);
    let ds = g.hoi_muc.lock().expect("sổ");
    assert_eq!(ds.len(), 1);
    assert_eq!(ds[0]["authorization"].to_str().expect("phiên"), format!("Bearer {sau}"));
}

#[tokio::test]
async fn chat_chi_bao_mot_cua_so_giu_nguyen_cua_so_con_lai() {
    let email = email_cua_bai("cx_muc_giu_phu");
    let (t, g, at, _) = dung("cx_muc_giu_phu", &[(&email, XA)]).await;
    *g.tra_muc.lock().expect("sổ") = Some((200, json!({"plan_type":"plus","rate_limit":{
        "primary_window":{"used_percent":11,"reset_at":2000100000,"limit_window_seconds":18000},
        "secondary_window":{"used_percent":71,"reset_at":2000600000,"limit_window_seconds":604800}
    }})));
    let mut tra = tra_chu("ổn");
    tra.1 = vec![
        ("x-codex-primary-used-percent", "29".into()),
        ("x-codex-primary-window-minutes", "300".into()),
        ("x-codex-primary-reset-at", "2000100000".into()),
    ];
    dat(&g, &at[0], vec![tra]);
    let ch = cau_hinh_tu_map(t.path(), &[("WEB2API_TEST_CHO_PHEP_LOOPBACK", "1")]);
    let state = AppState::voi_crypto(ch, BoGiaiMaStub::moi(), BoBamStub::mac_dinh()).expect("AppState");
    let app = tao_router(state.clone());
    let n = state.nha_cung_cap.tim("openaicodex").expect("Codex");
    let lk = n.lien_ket().expect("liên kết");
    lk.do_lai(&email).expect("đo").await.expect("đủ hai cửa sổ");
    let truoc = lk.cac_muc(&email);
    assert_eq!(truoc.len(), 2);
    // Sang giây khác để phát hiện việc thay nhầm thời điểm đo cửa sổ phụ.
    tokio::time::sleep(std::time::Duration::from_millis(1100)).await;
    for _ in 0..2 {
        assert_eq!(goi(&app, hoi()).await.0, StatusCode::OK);
        let sau = lk.cac_muc(&email);
        assert_eq!(sau.len(), 2);
        assert_eq!(sau[0]["da_dung_pct"], json!(29.0));
        assert!(sau[0]["luc_do"].as_u64().expect("lúc đo") > truoc[0]["luc_do"].as_u64().expect("lúc cũ"));
        assert_eq!(sau[1], truoc[1], "giữ cả số và thời điểm đo cửa sổ phụ");
        assert_ne!(sau[0]["luc_do"], sau[1]["luc_do"]);
        let gop = lk.han_muc(&email).expect("mức gộp");
        assert_eq!(gop["da_dung_pct"], json!(71.0));
        assert_eq!(gop["luc_do"], sau[1]["luc_do"]);
    }
}

#[tokio::test]
async fn han_muc_bo_qua_cua_so_phu_da_hoi_nhung_van_hien_so_cu() {
    let email = email_cua_bai("cx_muc_da_hoi");
    let (t, g, at, _) = dung("cx_muc_da_hoi", &[(&email, XA)]).await;
    let mut tra = tra_chu("ổn");
    tra.1 = vec![
        ("x-codex-primary-used-percent", "29".into()),
        ("x-codex-primary-reset-at", XA.to_string()),
        ("x-codex-secondary-used-percent", "100".into()),
        ("x-codex-secondary-reset-at", "1".into()),
    ];
    dat(&g, &at[0], vec![tra]);
    let ch = cau_hinh_tu_map(t.path(), &[("WEB2API_TEST_CHO_PHEP_LOOPBACK", "1")]);
    let state = AppState::voi_crypto(ch, BoGiaiMaStub::moi(), BoBamStub::mac_dinh()).expect("AppState");
    let app = tao_router(state.clone());
    let n = state.nha_cung_cap.tim("openaicodex").expect("Codex");
    let lk = n.lien_ket().expect("liên kết");
    assert_eq!(goi(&app, hoi()).await.0, StatusCode::OK);
    let ds = lk.cac_muc(&email);
    assert_eq!(ds.len(), 2);
    assert_eq!(ds[1]["da_dung_pct"], json!(100.0));
    assert_eq!(ds[1]["reset_luc"], json!(1));
    let gop = lk.han_muc(&email).expect("mức gộp");
    assert_eq!(gop["da_dung_pct"], json!(29.0));
    assert_eq!(gop["hoi_luc"].as_f64(), Some(XA as f64));
    assert_eq!(gop["luc_do"], ds[0]["luc_do"]);

    // Cả hai cửa sổ đều đã hồi thì không còn mẫu để gộp.
    *g.tra_muc.lock().expect("sổ") = Some((200, json!({"rate_limit":{
        "primary_window":{"used_percent":98,"reset_at":1,"limit_window_seconds":18000},
        "secondary_window":null
    }})));
    lk.do_lai(&email).expect("đo").await.expect("đo lại");
    let sau = lk.cac_muc(&email);
    assert_eq!(sau[0]["da_dung_pct"], json!(98.0));
    assert_eq!(sau[1], ds[1]);
    let gop = lk.han_muc(&email).expect("mức gộp");
    assert!(gop["da_dung_pct"].is_null());
    assert!(gop["hoi_luc"].is_null());
    assert!(gop["luc_do"].is_null());
}

#[tokio::test]
async fn do_lai_han_muc_bo_rieng_cua_so_khong_co_phan_tram_hop_le() {
    let email = email_cua_bai("cx_do_thieu_pct");
    let (t, g, _, _) = dung("cx_do_thieu_pct", &[(&email, XA)]).await;
    let ch = cau_hinh_tu_map(t.path(), &[("WEB2API_TEST_CHO_PHEP_LOOPBACK", "1")]);
    let state = AppState::voi_crypto(ch, BoGiaiMaStub::moi(), BoBamStub::mac_dinh()).expect("AppState");
    let n = state.nha_cung_cap.tim("openaicodex").expect("Codex");
    let lk = n.lien_ket().expect("liên kết");
    let mut muc = json!({"plan_type":"plus","rate_limit":{
        "primary_window":{"used_percent":null,"reset_at":2000100000,"limit_window_seconds":18000},
        "secondary_window":{"used_percent":37,"reset_at":2000600000,"limit_window_seconds":604800}
    }});
    for p in [Value::Null, json!(-1), json!("sai")] {
        muc["rate_limit"]["primary_window"]["used_percent"] = p;
        *g.tra_muc.lock().expect("sổ") = Some((200, muc.clone()));
        lk.do_lai(&email).expect("đo").await.expect("nhận cửa sổ phụ");
        let ds = lk.cac_muc(&email);
        assert_eq!(ds.len(), 1);
        assert_eq!(ds[0]["ten"], "phu");
        assert_eq!(ds[0]["nhan"], "7 ngày");
        assert_eq!(ds[0]["da_dung_pct"], json!(37.0));
        assert_eq!(ds[0]["reset_luc"], json!(2000600000));
        assert!(ds[0]["luc_do"].as_u64().is_some_and(|s| s > 0));
        assert_eq!(lk.han_muc(&email).expect("mức gộp")["da_dung_pct"], json!(37.0));
    }
    let ds = lk.cac_muc(&email);

    // Thiếu trường là phản hồi sai khuôn.
    muc["rate_limit"]["primary_window"].as_object_mut().expect("cửa sổ").remove("used_percent");
    *g.tra_muc.lock().expect("sổ") = Some((200, muc));
    lk.do_lai(&email).expect("đo").await.expect_err("thiếu trường");
    assert_eq!(lk.cac_muc(&email), ds);
}

#[tokio::test]
async fn do_lai_han_muc_ve_muon_khong_de_mau_tu_chat() {
    let email = email_cua_bai("cx_do_muon_chat");
    let (t, g, at, _) = dung("cx_do_muon_chat", &[(&email, XA)]).await;
    let mut tra = tra_chu("ổn");
    tra.1 = vec![
        ("x-codex-primary-used-percent", "68".into()),
        ("x-codex-primary-window-minutes", "300".into()),
        ("x-codex-primary-reset-at", "2000100000".into()),
    ];
    dat(&g, &at[0], vec![tra]);
    *g.tra_muc.lock().expect("sổ") = Some((200, json!({"cho":true,"plan_type":"free","rate_limit":{
        "primary_window":{"used_percent":11,"reset_at":2000000000,"limit_window_seconds":18000},
        "secondary_window":null
    }})));
    let ch = cau_hinh_tu_map(t.path(), &[("WEB2API_TEST_CHO_PHEP_LOOPBACK", "1")]);
    let state = AppState::voi_crypto(ch, BoGiaiMaStub::moi(), BoBamStub::mac_dinh()).expect("AppState");
    let app = tao_router(state.clone());
    let n = state.nha_cung_cap.tim("openaicodex").expect("Codex");
    let lk = n.lien_ket().expect("liên kết");
    let chat = async {
        g.da_gui_dau.notified().await;
        assert_eq!(goi(&app, hoi()).await.0, StatusCode::OK);
        let ds = lk.cac_muc(&email);
        assert_eq!(ds[0]["da_dung_pct"], json!(68.0));
        let gop = lk.han_muc(&email).expect("mức gộp");
        g.gui_tiep.notify_one();
        (ds, gop)
    };
    let (truoc, (ds, gop)) = tokio::time::timeout(std::time::Duration::from_secs(5), async {
        tokio::join!(lk.do_lai(&email).expect("đo"), chat)
    }).await.expect("hai lượt phải kết thúc");
    truoc.expect("lượt đo trước");
    assert_eq!(lk.cac_muc(&email), ds, "giữ mẫu mới từ chat");
    assert_eq!(lk.han_muc(&email).expect("mức gộp"), gop, "không đổi gói theo mẫu cũ");
}

#[tokio::test]
async fn do_lai_ve_muon_van_ghi_cua_so_phu_khi_chat_chi_bao_chinh() {
    let email = email_cua_bai("cx_do_muon_phu");
    let (t, g, at, _) = dung("cx_do_muon_phu", &[(&email, XA)]).await;
    let mut tra = tra_chu("ổn");
    tra.1 = vec![
        ("x-codex-primary-used-percent", "68".into()),
        ("x-codex-primary-window-minutes", "300".into()),
        ("x-codex-primary-reset-at", XA.to_string()),
    ];
    dat(&g, &at[0], vec![tra]);
    *g.tra_muc.lock().expect("sổ") = Some((200, json!({"cho":true,"plan_type":"plus","rate_limit":{
        "primary_window":{"used_percent":11,"reset_at":XA,"limit_window_seconds":18000},
        "secondary_window":{"used_percent":71,"reset_at":XA,"limit_window_seconds":604800}
    }})));
    let ch = cau_hinh_tu_map(t.path(), &[("WEB2API_TEST_CHO_PHEP_LOOPBACK", "1")]);
    let state = AppState::voi_crypto(ch, BoGiaiMaStub::moi(), BoBamStub::mac_dinh()).expect("AppState");
    let app = tao_router(state.clone());
    let n = state.nha_cung_cap.tim("openaicodex").expect("Codex");
    let lk = n.lien_ket().expect("liên kết");
    let chat = async {
        g.da_gui_dau.notified().await;
        let da_nhan = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).expect("giờ").as_secs();
        // Tách giây gửi yêu cầu đo khỏi giây gửi chat và nhận phản hồi đo.
        tokio::time::sleep(std::time::Duration::from_millis(1100)).await;
        assert_eq!(goi(&app, hoi()).await.0, StatusCode::OK);
        let ds = lk.cac_muc(&email);
        assert_eq!(ds.len(), 1);
        assert_eq!(ds[0]["da_dung_pct"], json!(68.0));
        g.gui_tiep.notify_one();
        (da_nhan, ds[0].clone())
    };
    let (kq, (da_nhan, chinh)) = tokio::time::timeout(std::time::Duration::from_secs(5), async {
        tokio::join!(lk.do_lai(&email).expect("đo"), chat)
    }).await.expect("hai lượt phải kết thúc");
    kq.expect("đo lại");
    let ds = lk.cac_muc(&email);
    assert_eq!(ds.len(), 2);
    assert_eq!(ds[0], chinh, "không đè mẫu chat mới hơn");
    assert_eq!(ds[1]["ten"], "phu");
    assert_eq!(ds[1]["da_dung_pct"], json!(71.0));
    assert_eq!(ds[1]["reset_luc"], json!(XA));
    let luc_phu = ds[1]["luc_do"].as_u64().expect("lúc gửi đo");
    assert!(luc_phu > 0 && luc_phu <= da_nhan);
    assert!(luc_phu < ds[0]["luc_do"].as_u64().expect("lúc gửi chat"));
    let gop = lk.han_muc(&email).expect("mức gộp");
    assert_eq!(gop["goi"], "plus");
    assert_eq!(gop["da_dung_pct"], json!(71.0));
    assert_eq!(gop["luc_do"], ds[1]["luc_do"]);
}

#[tokio::test]
async fn do_lai_han_muc_ve_muon_khong_de_so_moi() {
    let email = email_cua_bai("cx_do_muon");
    let (t, g, _, _) = dung("cx_do_muon", &[(&email, XA)]).await;
    let ch = cau_hinh_tu_map(t.path(), &[("WEB2API_TEST_CHO_PHEP_LOOPBACK", "1")]);
    let state = AppState::voi_crypto(ch, BoGiaiMaStub::moi(), BoBamStub::mac_dinh()).expect("AppState");
    let n = state.nha_cung_cap.tim("openaicodex").expect("Codex");
    let lk = n.lien_ket().expect("liên kết");
    let muc = |cho: bool, goi: &str, pct: u64| json!({"cho":cho,"plan_type":goi,"rate_limit":{
        "primary_window":{"used_percent":pct,"reset_at":null,"limit_window_seconds":18000},
        "secondary_window":null
    }});
    *g.tra_muc.lock().expect("sổ") = Some((200, muc(true, "free", 11)));
    let sau = async {
        g.da_gui_dau.notified().await;
        *g.tra_muc.lock().expect("sổ") = Some((200, muc(false, "plus", 72)));
        lk.do_lai(&email).expect("đo").await.expect("lượt sau");
        let ds = lk.cac_muc(&email);
        assert_eq!(ds[0]["da_dung_pct"], json!(72.0));
        g.gui_tiep.notify_one();
        ds
    };
    let (truoc, ds) = tokio::time::timeout(std::time::Duration::from_secs(5), async {
        tokio::join!(lk.do_lai(&email).expect("đo"), sau)
    }).await.expect("hai lượt phải kết thúc");
    truoc.expect("lượt trước");
    assert_eq!(g.hoi_muc.lock().expect("sổ").len(), 2);
    assert_eq!(lk.cac_muc(&email), ds, "giữ cả số đo và thời điểm mới");
    assert_eq!(lk.han_muc(&email).expect("mức gộp")["goi"], "plus");
}

#[tokio::test]
async fn do_lai_han_muc_tam_dung_khi_cho_khoa_lam_moi() {
    let email = email_cua_bai("cx_do_cho_khoa");
    let (t, g, _, _) = dung("cx_do_cho_khoa", &[(&email, 1000)]).await;
    g.oauth.lock().expect("sổ").insert(format!("rt-{email}"), (503, json!({"cho":true})));
    let ch = cau_hinh_tu_map(t.path(), &[("WEB2API_TEST_CHO_PHEP_LOOPBACK", "1")]);
    let state = AppState::voi_crypto(ch, BoGiaiMaStub::moi(), BoBamStub::mac_dinh()).expect("AppState");
    let n = state.nha_cung_cap.tim("openaicodex").expect("Codex");
    let lk = n.lien_ket().expect("liên kết");
    tokio::time::timeout(std::time::Duration::from_secs(5), async {
        // Lượt lấy danh sách model đang giữ khoá và chờ OAuth trả lỗi tạm.
        g.da_gui_dau.notified().await;
        let mut do_lai = lk.do_lai(&email).expect("đo");
        std::future::poll_fn(|cx| {
            assert!(std::future::Future::poll(do_lai.as_mut(), cx).is_pending());
            std::task::Poll::Ready(())
        }).await;
        tokio::task::yield_now().await;
        tam_dung_codex(&state, &[&email]);
        g.gui_tiep.notify_one();
        do_lai.await.expect_err("đã tạm dừng");
    }).await.expect("không treo khi chờ khoá");
    assert_eq!(g.lam_moi.lock().expect("sổ").len(), 1, "không gửi thêm yêu cầu OAuth");
    assert!(g.hoi_muc.lock().expect("sổ").is_empty());
    assert_eq!(lk.dung_duoc(&email), Some(true));
}

#[tokio::test]
async fn loi_oauth_khi_do_lai_khong_lo_ma_trong_log_va_loi() {
    struct NhatKy(Arc<Mutex<String>>);

    impl tracing::field::Visit for NhatKy {
        fn record_debug(&mut self, _: &tracing::field::Field, v: &dyn std::fmt::Debug) {
            self.0.lock().expect("sổ").push_str(&format!("{v:?}"));
        }
    }

    impl tracing::Subscriber for NhatKy {
        fn enabled(&self, m: &tracing::Metadata<'_>) -> bool {
            *m.level() == tracing::Level::WARN
        }

        fn new_span(&self, _: &tracing::span::Attributes<'_>) -> tracing::span::Id {
            tracing::span::Id::from_u64(1)
        }

        fn record(&self, _: &tracing::span::Id, _: &tracing::span::Record<'_>) {}
        fn record_follows_from(&self, _: &tracing::span::Id, _: &tracing::span::Id) {}
        fn enter(&self, _: &tracing::span::Id) {}
        fn exit(&self, _: &tracing::span::Id) {}

        fn event(&self, e: &tracing::Event<'_>) {
            e.record(&mut NhatKy(self.0.clone()));
        }
    }

    let email = email_cua_bai("cx_do_loi_oauth");
    let (t, g, at, _) = dung("cx_do_loi_oauth", &[(&email, XA)]).await;
    let rt = format!("rt-{email}");
    let so = Arc::new(Mutex::new(String::new()));
    let _giu = tracing::subscriber::set_default(NhatKy(so.clone()));
    let ch = cau_hinh_tu_map(t.path(), &[("WEB2API_TEST_CHO_PHEP_LOOPBACK", "1")]);
    let state = AppState::voi_crypto(ch, BoGiaiMaStub::moi(), BoBamStub::mac_dinh()).expect("AppState");
    let n = state.nha_cung_cap.tim("openaicodex").expect("Codex");
    let lk = n.lien_ket().expect("liên kết");
    *g.tra_muc.lock().expect("sổ") = Some((401, json!({})));
    g.oauth.lock().expect("sổ").insert(rt.clone(), (503, json!({"error":{"code":format!("{} {rt}", at[0])}})));
    let loi = lk.do_lai(&email).expect("đo").await.expect_err("OAuth từ chối");
    assert_eq!(g.lam_moi.lock().expect("sổ").len(), 1);
    let log = so.lock().expect("sổ");
    assert!(log.contains("máy chủ đăng nhập từ chối cấp token"), "phải thu được cảnh báo OAuth");
    for ma in [&at[0], &rt] {
        assert!(!log.contains(ma), "lộ mã trong nhật ký");
        assert!(!loi.contains(ma), "lộ mã trong lỗi");
    }
}

#[tokio::test]
async fn do_lai_han_muc_tam_dung_khong_goi_mang_va_bo_dung_lam_moi_phien() {
    let email = email_cua_bai("cx_do_dung");
    let (t, g, _, _) = dung("cx_do_dung", &[(&email, 1000)]).await;
    let moi = token(&email, XA, 2);
    dat_oauth(&g, &format!("rt-{email}"), &moi, "rt-gia-moi");
    *g.tra_muc.lock().expect("sổ") = Some((200, json!({"plan_type":"plus","rate_limit":{
        "primary_window":{"used_percent":8,"reset_at":null,"limit_window_seconds":5400},
        "secondary_window":null
    }})));
    let ch = cau_hinh_tu_map(t.path(), &[("WEB2API_TEST_CHO_PHEP_LOOPBACK", "1")]);
    let state = AppState::voi_crypto(ch, BoGiaiMaStub::moi(), BoBamStub::mac_dinh()).expect("AppState");
    tam_dung_codex(&state, &[&email]);
    let n = state.nha_cung_cap.tim("openaicodex").expect("Codex");
    let lk = n.lien_ket().expect("liên kết");
    let loi = lk.do_lai(&email).expect("có cách hỏi").await.expect_err("đang tạm dừng");
    assert!(loi.contains("tạm dừng"));
    assert!(g.hoi_muc.lock().expect("sổ").is_empty());
    assert!(g.lam_moi.lock().expect("sổ").is_empty());
    assert!(g.goi.lock().expect("sổ").is_empty());
    assert!(g.models.lock().expect("sổ").is_empty());

    tam_dung_codex(&state, &[]);
    lk.do_lai(&email).expect("có cách hỏi").await.expect("đo lại");
    assert_eq!(g.lam_moi.lock().expect("sổ").len(), 1);
    let hoi = g.hoi_muc.lock().expect("sổ");
    assert_eq!(hoi.len(), 1);
    assert_eq!(hoi[0]["authorization"].to_str().expect("phiên"), format!("Bearer {moi}"));
    let ds = lk.cac_muc(&email);
    assert_eq!(ds.len(), 1);
    assert_eq!(ds[0]["nhan"], "90 phút");
    assert_eq!(ds[0]["da_dung_pct"], json!(8.0));
    assert_eq!(ds[0]["reset_luc"], Value::Null);
}

#[tokio::test]
async fn tam_dung_codex_khong_gui_phien_va_bo_dung_chat_duoc_ngay() {
    let (a, b) = (email_cua_bai("cx_dung_a"), email_cua_bai("cx_dung_b"));
    let (t, g, at, _) = dung("cx_dung", &[(&a, XA), (&b, XA)]).await;
    dat(&g, &at[0], vec![tra_chu("từ a")]);
    dat(&g, &at[1], vec![tra_chu("từ b")]);
    let ch = cau_hinh_tu_map(t.path(), &[("WEB2API_TEST_CHO_PHEP_LOOPBACK", "1")]);
    let state = AppState::voi_crypto(ch, BoGiaiMaStub::moi(), BoBamStub::mac_dinh()).expect("AppState");
    let app = tao_router(state.clone());

    tam_dung_codex(&state, &[&a]);
    let truoc = g.goi.lock().expect("sổ").len();
    for _ in 0..2 {
        let (st, _, v) = goi(&app, hoi()).await;
        assert_eq!(st, StatusCode::OK, "{v}");
        assert_eq!(chu(&v), "từ b");
    }
    {
        let ds = g.goi.lock().expect("sổ");
        assert_eq!(ds.len() - truoc, 2);
        for (h, _) in &ds[truoc..] {
            assert_eq!(h["authorization"].to_str().expect("phiên"), format!("Bearer {}", at[1]));
            assert_eq!(h["chatgpt-account-id"].to_str().expect("tài khoản"), format!("acc-{b}"));
        }
    }
    assert!(g.lam_moi.lock().expect("sổ").is_empty());

    tam_dung_codex(&state, &[&a, &b]);
    let so_luot = || (
        g.goi.lock().expect("sổ").len(),
        g.lam_moi.lock().expect("sổ").len(),
        g.models.lock().expect("sổ").len(),
    );
    let moc = so_luot();
    let (st, _, v) = goi(&app, hoi()).await;
    assert_eq!(st, StatusCode::SERVICE_UNAVAILABLE, "{v}");
    assert_eq!(js(&v)["error"]["code"], "accounts_paused", "{v}");
    assert_eq!(so_luot(), moc);

    tam_dung_codex(&state, &[]);
    let (st, _, v) = goi(&app, hoi()).await;
    assert_eq!(st, StatusCode::OK, "{v}");
    assert_eq!(g.goi.lock().expect("sổ").len(), moc.0 + 1);
    let n = state.nha_cung_cap.tat_ca().into_iter().find(|n| n.id() == "openaicodex").expect("Codex");
    assert!(n.phien_hong().is_empty());
    assert!(n.nghi(&a).is_empty() && n.nghi(&b).is_empty());

    // Chỉ để A hoạt động để kiểm tra đúng phiên vừa bỏ dừng.
    tam_dung_codex(&state, &[&b]);
    let (st, _, v) = goi(&app, hoi()).await;
    assert_eq!(st, StatusCode::OK, "{v}");
    assert_eq!(chu(&v), "từ a");
    assert_eq!(g.goi.lock().expect("sổ").last().expect("lượt").0["authorization"].to_str().expect("phiên"), format!("Bearer {}", at[0]));
    assert!(g.lam_moi.lock().expect("sổ").is_empty());
}

#[tokio::test]
async fn dich_yeu_cau_va_cau_tra_loi_co_nhieu_loi_goi() {
    let (_t, g, at, _) = dung("cx_dich", &[("a", XA)]).await;
    dat(&g, &at[0], vec![(200, vec![], sse(&[
        json!({"type":"response.output_item.added","output_index":0,"item":{"type":"reasoning"}}),
        json!({"type":"response.output_item.added","output_index":1,"item":{"type":"function_call","call_id":"c1","name":"f","arguments":""}}),
        json!({"type":"response.function_call_arguments.delta","output_index":1,"delta":"{\"x\""}),
        json!({"type":"response.function_call_arguments.delta","output_index":1,"delta":":1}"}),
        json!({"type":"response.output_item.done","output_index":1,"item":{"type":"function_call","call_id":"c1","name":"f","arguments":"{\"x\":1}"}}),
        json!({"type":"response.output_item.done","output_index":2,"item":{"type":"function_call","call_id":"c2","name":"g","arguments":"{}"}}),
        json!({"type":"response.completed","response":{"usage":{"input_tokens":3,"output_tokens":1}}}),
    ]))]);
    let than = json!({"model":"openaicodex/gpt-a","max_tokens":9,"temperature":0.1,"reasoning_effort":"low",
        "tools":[{"type":"function","function":{"name":"f","parameters":{"type":"object"}}}],
        "tool_choice":{"type":"function","function":{"name":"f"}},
        "response_format":{"type":"json_schema","json_schema":{"name":"k","schema":{}}},
        "messages":[{"role":"system","content":"S1"},{"role":"developer","content":"S2"},
            {"role":"user","content":[{"type":"text","text":"xem"},{"type":"image_url","image_url":{"url":"data:image/png;base64,AA=="}}]},
            {"role":"assistant","content":null,"tool_calls":[{"id":"c0","type":"function","function":{"name":"f","arguments":"{}"}}]},
            {"role":"tool","tool_call_id":"c0","content":"kq"}]});
    let app = app(_t.path());
    let (st, _, b) = goi(&app, than.clone()).await;
    assert_eq!(st, StatusCode::OK, "{b}");
    let (h, gui) = g.goi.lock().expect("lock")[0].clone();
    assert_eq!((h["originator"].as_bytes(), h["chatgpt-account-id"].as_bytes()), (&b"web2api"[..], &b"acc-a"[..]));
    let mut gui_so = gui.clone();
    let khoa_dem = gui_so.as_object_mut().expect("obj").remove("prompt_cache_key").expect("có khoá đệm");
    assert_eq!(khoa_dem, json!(h["session-id"].to_str().expect("sid")));
    assert_eq!(gui_so, json!({"model":"gpt-a","stream":true,"store":false,"instructions":"S1\n\nS2","reasoning":{"effort":"low"},
        "tools":[{"type":"function","name":"f","parameters":{"type":"object"},"strict":false}],
        "tool_choice":{"type":"function","name":"f"},"text":{"format":{"type":"json_schema","name":"k","schema":{}}},
        "input":[
            {"type":"message","role":"user","content":[{"type":"input_text","text":"xem"},{"type":"input_image","image_url":"data:image/png;base64,AA=="}]},
            {"type":"function_call","call_id":"c0","name":"f","arguments":"{}"},
            {"type":"function_call_output","call_id":"c0","output":"kq"}]}));
    let c = js(&b)["choices"][0].clone();
    assert_eq!(c["finish_reason"], json!("tool_calls"));
    assert_eq!(c["message"]["tool_calls"], json!([
        {"id":"c1","type":"function","function":{"name":"f","arguments":"{\"x\":1}"}},
        {"id":"c2","type":"function","function":{"name":"g","arguments":"{}"}}]), "hai lời gọi riêng, tham số không bị cộng đôi");

    let mut s = than;
    s["stream"] = json!(true);
    s["stream_options"] = json!({"include_usage":true});
    let (_, h, b) = goi(&app, s).await;
    assert!(h["content-type"].to_str().expect("ct").starts_with("text/event-stream"));
    let ds: Vec<Value> = b.split("\n\n").filter_map(|k| k.strip_prefix("data: ")).filter(|k| *k != "[DONE]").map(js).collect();
    let goi_cc: Vec<&Value> = ds.iter().filter_map(|d| d["choices"][0]["delta"]["tool_calls"].get(0)).collect();
    assert_eq!(goi_cc.iter().map(|t| t["index"].as_u64().expect("index")).collect::<Vec<_>>(), [0, 0, 0, 1, 1]);
    assert_eq!(ds.last().expect("cuối")["usage"]["total_tokens"], json!(4));
    assert!(b.ends_with("data: [DONE]\n\n"));
}

fn ve_xong(anh: &str) -> (u16, Vec<(&'static str, String)>, String) {
    (200, vec![], sse(&[
        json!({"type":"response.output_item.added","output_index":0,"item":{"type":"image_generation_call"}}),
        json!({"type":"response.output_item.done","output_index":0,"item":{"type":"image_generation_call","result":anh}}),
        json!({"type":"response.completed","response":{}}),
    ]))
}

#[tokio::test]
async fn het_luot_ve_thi_doi_tai_khoan_ma_van_chat_bang_tai_khoan_cu() {
    let (t, g, at, _) = dung("cx_anh", &[("a", XA), ("b", XA)]).await;
    let het = (200, vec![], sse(&[
        json!({"type":"response.output_item.added","output_index":0,"item":{"type":"image_generation_call"}}),
        json!({"type":"response.failed","response":{"error":{"code":"rate_limit_exceeded","message":"hết lượt vẽ"}}}),
    ]));
    dat(&g, &at[0], vec![het, tra_chu("từ a")]);
    dat(&g, &at[1], vec![ve_xong("iVBORw0KGgpnaWE=")]);
    let app = app(t.path());
    let ve = async |than: Value| {
        let r = app.clone().oneshot(Request::builder().method(Method::POST).uri("/v1/images/generations")
            .header("Authorization", format!("Bearer {KHOA_QT_GIA}")).body(Body::from(than.to_string())).expect("req")).await.expect("resp");
        let st = r.status();
        (st, js(&String::from_utf8_lossy(&to_bytes(r.into_body(), 1 << 20).await.expect("body"))))
    };
    let (st, v) = ve(json!({"model":"openaicodex/image","prompt":"con mèo"})).await;
    assert_eq!((st, &v["data"]), (StatusCode::OK, &json!([{"b64_json":"iVBORw0KGgpnaWE="}])), "{v}");
    let gui = g.goi.lock().expect("lock")[0].1.clone();
    assert_eq!((&gui["model"], &gui["tools"]), (&json!("gpt-a"), &json!([{"type":"image_generation","size":"1536x1024","output_format":"png"}])));
    assert_eq!(chu(&goi(&app, hoi()).await.2), "từ a", "hết lượt vẽ không làm tài khoản ngừng chat");
}

/// Tài khoản hết lượt vẽ thuộc gói khác: tài khoản kế phải vẽ bằng model của chính nó.
#[tokio::test]
async fn het_luot_ve_thi_tai_khoan_goi_khac_ve_bang_model_cua_no() {
    let (t, g, at, _) = dung("cx_anh_goi", &[("a", XA), ("b", XA)]).await;
    g.model_rieng.lock().expect("lock").extend([(at[0].clone(), "gpt-chi-a"), (at[1].clone(), "gpt-chi-b")]);
    dat(&g, &at[0], vec![(200, vec![], sse(&[
        json!({"type":"response.output_item.added","output_index":0,"item":{"type":"image_generation_call"}}),
        json!({"type":"response.failed","response":{"error":{"code":"rate_limit_exceeded","message":"hết lượt vẽ"}}}),
    ]))]);
    dat(&g, &at[1], vec![ve_xong("iVBORw0KGgpnaWE=")]);
    let r = app(t.path()).oneshot(Request::builder().method(Method::POST).uri("/v1/images/generations")
        .header("Authorization", format!("Bearer {KHOA_QT_GIA}")).body(Body::from(json!({"model":"openaicodex/image","prompt":"con mèo"}).to_string())).expect("req")).await.expect("resp");
    assert_eq!(r.status(), StatusCode::OK);
    let gui: Vec<Value> = g.goi.lock().expect("lock").iter().map(|(_, b)| b["model"].clone()).collect();
    assert_eq!(gui, [json!("gpt-chi-a"), json!("gpt-chi-b")]);
}

#[tokio::test]
async fn pdf_gui_nguyen_con_tep_chu_thanh_loi_nhan() {
    let (t, g, at, _) = dung("cx_tep", &[("a", XA)]).await;
    dat(&g, &at[0], vec![tra_chu("ok")]);
    let app = app(t.path());
    let tep = |ten: &str, b: &str| json!({"model":"openaicodex/gpt-a","messages":[{"role":"user","content":[{"type":"file","file":{"filename":ten,"file_data":b}}]}]});
    // «%PDF-1.7», «xin chào», và byte không phải tệp nào.
    for (ten, b) in [("a.pdf", "JVBERi0xLjc="), ("b.txt", "eGluIGNow6Bv")] {
        assert_eq!(goi(&app, tep(ten, b)).await.0, StatusCode::OK);
    }
    let phan: Vec<Value> = g.goi.lock().expect("lock").iter().map(|x| x.1["input"][0]["content"][0].clone()).collect();
    assert_eq!(phan[0], json!({"type":"input_file","filename":"a.pdf","file_data":"data:application/pdf;base64,JVBERi0xLjc="}));
    assert!(phan[1]["type"] == "input_text" && phan[1]["text"].as_str().is_some_and(|c| c.contains("b.txt") && c.contains("xin chào")), "{}", phan[1]);
    let (st, _, b) = goi(&app, tep("c.bin", "AAECAw==")).await;
    assert!(st == StatusCode::BAD_REQUEST && b.contains("c.bin"), "{b}");
}

#[tokio::test]
async fn hai_luot_401_cung_luc_chi_lam_moi_mot_lan_va_luu_refresh_moi_truoc_khi_dung() {
    let (t, g, _, _) = dung("cx_401", &[("a", XA)]).await;
    let moi = token("a", XA, 2);
    dat_oauth(&g, "rt-a", &moi, "rt-a-2");
    dat(&g, &moi, vec![tra_chu("xin chào")]);
    let app = app(t.path());
    let ((s1, _, b1), (s2, _, b2)) = tokio::join!(goi(&app, hoi()), goi(&app, hoi()));
    assert_eq!((s1, s2), (StatusCode::OK, StatusCode::OK), "{b1} {b2}");
    assert_eq!(chu(&b1), "xin chào");
    let lm = g.lam_moi.lock().expect("lock").clone();
    assert_eq!(lm.len(), 1, "refresh token chỉ được dùng một lần");
    assert_eq!(lm[0]["grant_type"], json!("refresh_token"));
    let k = doc_kho(t.path());
    assert_eq!(k["tai_khoan"][0]["refresh_token"], json!("rt-a-2"));
    assert_eq!(k["tai_khoan"][0]["access_token"], json!(moi));
    assert_eq!(k["tai_khoan"][0]["device_id"], json!("giu-nguyen"), "trường của bản Python còn nguyên");
    // Khởi động lại đọc được phiên mới, không làm mới thêm.
    let (st, _, _) = goi(&self::app(t.path()), hoi()).await;
    assert_eq!((st, g.lam_moi.lock().expect("lock").len()), (StatusCode::OK, 1));
}

#[tokio::test]
async fn khach_ngat_giua_luc_lam_moi_van_luu_refresh_moi() {
    let (t, g, _, _) = dung("cx_ngat", &[("a", XA)]).await;
    dat_oauth(&g, "rt-a", &token("a", XA, 2), "rt-a-2");
    let app = app(t.path());
    // Token còn hạn nhưng bị từ chối: chỉ lượt chat này làm mới, không có tác vụ nền nào làm hộ.
    let _ = tokio::time::timeout(std::time::Duration::from_millis(20), goi(&app, hoi())).await;
    tokio::time::sleep(std::time::Duration::from_millis(400)).await;
    assert_eq!(doc_kho(t.path())["tai_khoan"][0]["refresh_token"], json!("rt-a-2"));
    assert_eq!(g.lam_moi.lock().expect("lock").len(), 1);
}

#[tokio::test]
async fn kho_khong_ghi_duoc_thi_khong_dot_refresh_token() {
    let (t, g, _, _) = dung("cx_kho", &[("a", XA)]).await;
    let moi = token("a", XA, 2);
    dat_oauth(&g, "rt-a", &moi, "rt-a-2");
    dat(&g, &moi, vec![tra_chu("ok")]);
    let app = app(t.path());
    // Kho hỏng SAU khi máy đã chạy: một tệp thường chiếm chỗ thư mục.
    let tm = tep_tk(t.path()).parent().expect("cha").to_path_buf();
    fs::rename(&tm, tm.with_extension("cat")).expect("dời");
    fs::write(&tm, b"chan").expect("chặn");
    let (st, _, b) = goi(&app, hoi()).await;
    assert!(st.is_server_error(), "{st} {b}");
    assert!(g.lam_moi.lock().expect("lock").is_empty(), "chưa chắc ghi được thì không gọi OAuth");
    // Kho ghi được lại thì tự chạy tiếp, không cần khởi động lại.
    fs::remove_file(&tm).expect("bỏ chặn");
    fs::rename(tm.with_extension("cat"), &tm).expect("trả");
    assert_eq!(goi(&app, hoi()).await.0, StatusCode::OK);
}

#[tokio::test]
async fn refresh_chet_thi_chuyen_tai_khoan_bao_nguyen_nhan_va_nho_qua_khoi_dong_lai() {
    let (t, g, at, _) = dung("cx_chet", &[("a", XA), ("b", XA)]).await;
    dat(&g, &at[1], vec![tra_chu("từ b")]);
    let app = app(t.path());
    let (st, _, b) = goi(&app, hoi()).await;
    assert_eq!((st, chu(&b).as_str()), (StatusCode::OK, "từ b"));
    assert_eq!(doc_kho(t.path())["tai_khoan"][0]["trang_thai"], json!("vo_hieu"));
    let truoc = g.lam_moi.lock().expect("lock").len();
    let app = self::app(t.path());
    assert_eq!(goi(&app, hoi()).await.0, StatusCode::OK);
    assert_eq!(g.lam_moi.lock().expect("lock").len(), truoc, "tài khoản đã chết không bị thử lại");
    g.tra.lock().expect("lock").clear();
    let (st, _, b) = goi(&app, hoi()).await;
    assert_eq!(st, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(js(&b)["error"]["code"], json!("no_account_available"));
    assert!(b.contains("tài khoản 1") && b.contains("đăng nhập lại"), "{b}");
    assert!(!b.contains("rt-") && !b.contains(&at[0]));
}

#[tokio::test]
async fn het_han_muc_chuyen_tai_khoan_va_tra_retry_after_khi_het_ca_hai() {
    let (t, g, at, _) = dung("cx_429", &[("a", XA), ("b", XA)]).await;
    let het = |giay: u64| {
        let luc = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).expect("giờ").as_secs() + giay;
        (429, vec![("x-codex-primary-used-percent", "100".to_string())],
            json!({"error":{"type":"usage_limit_reached","message":"hết lượt","resets_at":luc}}).to_string())
    };
    dat(&g, &at[0], vec![het(5000)]);
    dat(&g, &at[1], vec![tra_chu("từ b"), tra_chu("từ b"), het(900)]);
    let app = app(t.path());
    let tinh_nang = || async {
        let v = api(&app, Method::GET, "/api/tinh-nang", Some(KHOA_QT_GIA), Value::Null).await.1;
        let m = v["modules"].as_array().expect("modules").iter().find(|m| m["id"] == "openaicodex").expect("codex").clone();
        (m["het_luot"].clone(), v["kha_nang_lien_ket"]["anh"].clone(), m["cung_cap"].clone())
    };
    let (het_luot, anh, cc) = tinh_nang().await;
    assert_eq!((het_luot, anh), (json!(false), json!(1)), "bản Rust vẽ được ảnh dù manifest chưa khai");
    assert!(cc.as_array().is_some_and(|a| a.contains(&json!("anh"))), "{cc}");
    assert_eq!(chu(&goi(&app, hoi()).await.2), "từ b");
    assert_eq!(chu(&goi(&app, hoi()).await.2), "từ b");
    assert_eq!(g.goi.lock().expect("lock").len(), 3, "lượt hai không gọi lại tài khoản đang hết hạn mức");
    let (st, h, b) = goi(&app, hoi()).await;
    assert_eq!(st, StatusCode::TOO_MANY_REQUESTS, "{b}");
    let cho: u64 = h["retry-after"].to_str().expect("ra").parse().expect("số");
    assert!((800..=900).contains(&cho), "{cho}");
    assert_eq!(tinh_nang().await.0, json!(true), "mọi tài khoản hết lượt thì các danh sách xếp nơi này xuống cuối");
}

#[tokio::test]
async fn het_han_muc_chuyen_tai_khoan_giu_nguyen_nam_tin() {
    let (t, g, at, _) = dung("cx_429_nam_tin", &[("a", XA), ("b", XA)]).await;
    dat(&g, &at[0], vec![(429, vec![],
        json!({"error":{"type":"usage_limit_reached","message":"hết lượt"}}).to_string())]);
    dat(&g, &at[1], vec![tra_chu("từ b")]);
    let mut y = hoi();
    let tin = [("user", "hỏi một"), ("assistant", "đáp một"), ("user", "hỏi hai"),
        ("assistant", "đáp hai"), ("user", "hỏi ba")];
    y["messages"] = json!(tin.iter().map(|(vai, noi_dung)| json!({"role":vai,"content":noi_dung})).collect::<Vec<_>>());
    let (st, _, b) = goi(&app(t.path()), y).await;
    assert_eq!(st, StatusCode::OK, "{b}");
    assert_eq!(chu(&b), "từ b");
    let goi = g.goi.lock().expect("lock");
    assert_eq!(goi.len(), 2);
    assert_eq!(goi[0].0["authorization"].to_str().expect("auth"), format!("Bearer {}", at[0]));
    assert_eq!(goi[1].0["authorization"].to_str().expect("auth"), format!("Bearer {}", at[1]));
    assert_eq!(goi[0].1, goi[1].1);
    let yc = &goi[1].1;
    assert_eq!(yc["store"], json!(false));
    let input = yc["input"].as_array().expect("input");
    assert_eq!(input.len(), tin.len());
    for (m, (vai, noi_dung)) in input.iter().zip(tin) {
        assert_eq!(m["role"], vai);
        assert_eq!(m["content"][0]["text"], noi_dung);
    }
}

fn het_han_muc_giua_cau() -> (u16, Vec<(&'static str, String)>, String) {
    let dau = sse(&[
        json!({"type":"response.created","response":{}}),
        json!({"type":"response.output_item.added","output_index":0,"item":{"type":"message"}}),
        json!({"type":"response.output_text.delta","output_index":0,"delta":"câu trả lời dở"}),
    ]);
    let loi = sse(&[
        json!({"type":"response.failed","response":{"error":{"code":"usage_limit_reached","message":"hết lượt"}}}),
    ]);
    (200, vec![], format!("{dau}|{loi}"))
}

#[tokio::test]
async fn doc_tron_de_sau_tai_khoan_vua_bi_luot_khac_ghi_nghi() {
    let (t, g, at, _) = dung("cx_nghi_giua_cau", &[("a", XA), ("b", XA), ("c", XA)]).await;
    let mut cau_do = het_han_muc_giua_cau();
    cau_do.2 = cau_do.2.replace('|', "||");
    let het = || (429, vec![], json!({"error":{"code":"usage_limit_reached","message":"hết lượt"}}).to_string());
    dat(&g, &at[0], vec![cau_do, het()]);
    dat(&g, &at[1], vec![het(), tra_chu("từ b")]);
    dat(&g, &at[2], vec![tra_chu("lượt khác"), tra_chu("từ c")]);
    let app = app(t.path());
    let luot_khac = async {
        g.da_gui_dau.notified().await;
        let (_, _, b) = goi(&app, hoi()).await;
        g.gui_tiep.notify_one();
        assert_eq!(chu(&b), "lượt khác", "{b}");
    };
    let ((st, _, b), ()) = tokio::time::timeout(std::time::Duration::from_secs(5), async {
        tokio::join!(goi(&app, hoi()), luot_khac)
    }).await.expect("không được treo khi hai lượt gọi xen nhau");
    assert_eq!(st, StatusCode::OK, "{b}");
    assert_eq!(chu(&b), "từ c", "b vừa bị lượt khác ghi nghỉ: {b}");
    let goi = g.goi.lock().expect("lock");
    assert_eq!(goi.len(), 5);
    for ((h, _), i) in goi.iter().zip([0, 0, 1, 2, 2]) {
        assert_eq!(h["authorization"].to_str().expect("auth"), format!("Bearer {}", at[i]));
    }
}

#[tokio::test]
async fn doc_tron_giu_loi_giua_cau_khi_tai_khoan_con_lai_khong_dung_duoc() {
    let (t, g, at, _) = dung("cx_giu_loi_giua_cau", &[("a", XA), ("b", XA)]).await;
    dat(&g, &at[0], vec![het_han_muc_giua_cau()]);
    // Không đặt phản hồi cho b: nhận 401 rồi làm mới thất bại vì refresh token đã dùng.
    let (st, _, b) = goi(&app(t.path()), hoi()).await;
    assert_eq!(st, StatusCode::TOO_MANY_REQUESTS, "{b}");
    assert_eq!(js(&b)["error"]["code"], json!("usage_limit_reached"), "{b}");
    assert!(!b.contains("câu trả lời dở"), "{b}");
    let goi = g.goi.lock().expect("lock");
    assert_eq!(goi.len(), 2);
    assert_eq!(goi[0].0["authorization"].to_str().expect("auth"), format!("Bearer {}", at[0]));
    assert_eq!(goi[1].0["authorization"].to_str().expect("auth"), format!("Bearer {}", at[1]));
    assert_eq!(g.lam_moi.lock().expect("lock").len(), 1);
}

#[tokio::test]
async fn doc_tron_giu_loi_giua_cau_khi_tai_khoan_con_lai_403_khong_ma() {
    let (t, g, at, _) = dung("cx_giu_loi_giua_cau_403", &[("a", XA), ("b", XA)]).await;
    dat(&g, &at[0], vec![het_han_muc_giua_cau()]);
    dat(&g, &at[1], vec![chan_tron()]);
    let (st, _, b) = goi(&app(t.path()), hoi()).await;
    assert_eq!(st, StatusCode::TOO_MANY_REQUESTS, "{b}");
    assert_eq!(js(&b)["error"]["code"], json!("usage_limit_reached"), "{b}");
    assert!(!b.contains("câu trả lời dở"), "{b}");
    let goi = g.goi.lock().expect("lock");
    assert_eq!(goi.len(), 2);
    assert_eq!(goi[0].0["authorization"].to_str().expect("auth"), format!("Bearer {}", at[0]));
    assert_eq!(goi[1].0["authorization"].to_str().expect("auth"), format!("Bearer {}", at[1]));
}

#[tokio::test]
async fn doc_tron_het_han_muc_giua_cau_bo_cau_do_va_chuyen_tai_khoan() {
    let (t, g, at, _) = dung("cx_het_giua_cau", &[("a", XA), ("b", XA)]).await;
    dat(&g, &at[0], vec![het_han_muc_giua_cau()]);
    dat(&g, &at[1], vec![tra_chu("Câu trả lời trọn vẹn từ b.")]);
    let (st, _, b) = goi(&app(t.path()), hoi()).await;
    assert_eq!(st, StatusCode::OK, "{b}");
    assert_eq!(chu(&b), "Câu trả lời trọn vẹn từ b.");
    assert!(!b.contains("câu trả lời dở"), "{b}");
    let goi = g.goi.lock().expect("lock");
    assert_eq!(goi.len(), 2);
    assert_eq!(goi[0].0["authorization"].to_str().expect("auth"), format!("Bearer {}", at[0]));
    assert_eq!(goi[1].0["authorization"].to_str().expect("auth"), format!("Bearer {}", at[1]));
}

#[tokio::test]
async fn doc_tron_mot_tai_khoan_het_han_muc_giua_cau_chi_goi_mot_lan() {
    let (t, g, at, _) = dung("cx_het_giua_cau_mot_tk", &[("a", XA)]).await;
    dat(&g, &at[0], vec![het_han_muc_giua_cau()]);
    let app = app(t.path());
    let (st, _, b) = tokio::time::timeout(std::time::Duration::from_secs(5), goi(&app, hoi()))
        .await.expect("không được treo khi tài khoản duy nhất hết hạn mức");
    assert_eq!(st, StatusCode::TOO_MANY_REQUESTS, "{b}");
    assert_eq!(js(&b)["error"]["code"], json!("usage_limit_reached"));
    assert!(!b.contains("câu trả lời dở"), "{b}");
    assert_eq!(g.goi.lock().expect("lock").len(), 1, "không thử lại tài khoản vừa hết hạn mức");
}

/// Lượt thường dùng mãi một tài khoản; chỉ lượt xin chia đều mới luân phiên, và không làm đổi tài khoản của lượt thường.
#[tokio::test]
async fn chia_deu_chi_ap_cho_luot_xin_chia_deu() {
    let (t, g, at, _) = dung("cx_chia_deu", &[("a", XA), ("b", XA)]).await;
    for ma in &at {
        dat(&g, ma, (0..4).map(|_| tra_chu("ổn")).collect());
    }
    let app = app(t.path());
    let mut chia = hoi();
    chia["chia_deu"] = json!(true);
    for y in [hoi(), chia.clone(), chia.clone(), hoi(), chia.clone(), chia, hoi()] {
        assert_eq!(goi(&app, y).await.0, StatusCode::OK);
    }
    let goi = g.goi.lock().expect("lock");
    let dung: Vec<usize> = goi.iter().map(|x| usize::from(x.0["authorization"].to_str().expect("auth") == format!("Bearer {}", at[1]))).collect();
    assert_eq!(dung, [0, 0, 1, 0, 0, 1, 0]);
    assert!(goi.iter().all(|x| !x.1.to_string().contains("chia_deu")), "không gửi trường riêng của w2a ra ngoài");
}

/// Xin chia đều mà tài khoản tới lượt đã hết hạn mức thì vẫn sang tài khoản còn lại.
#[tokio::test]
async fn chia_deu_gap_tai_khoan_het_luot_thi_sang_tai_khoan_kia() {
    let (t, g, at, _) = dung("cx_chia_deu_het", &[("a", XA), ("b", XA)]).await;
    dat(&g, &at[0], vec![tra_chu("một"), tra_chu("ba")]);
    dat(&g, &at[1], vec![het_han_muc_giua_cau()]);
    let app = app(t.path());
    let mut y = hoi();
    y["chia_deu"] = json!(true);
    assert_eq!(chu(&goi(&app, y.clone()).await.2), "một");
    assert_eq!(chu(&goi(&app, y).await.2), "ba");
}

#[tokio::test]
async fn doc_tron_ca_hai_tai_khoan_het_han_muc_giua_cau_tra_loi_khong_treo() {
    let (t, g, at, _) = dung("cx_het_giua_cau_ca_hai", &[("a", XA), ("b", XA)]).await;
    dat(&g, &at[0], vec![het_han_muc_giua_cau()]);
    dat(&g, &at[1], vec![het_han_muc_giua_cau()]);
    let app = app(t.path());
    let (st, _, b) = tokio::time::timeout(std::time::Duration::from_secs(5), goi(&app, hoi()))
        .await.expect("không được treo khi cả hai tài khoản hết hạn mức");
    assert_eq!(st, StatusCode::TOO_MANY_REQUESTS, "{b}");
    assert!(!b.contains("câu trả lời dở"), "{b}");
    let goi = g.goi.lock().expect("lock");
    assert_eq!(goi.len(), 2);
    assert_eq!(goi[0].0["authorization"].to_str().expect("auth"), format!("Bearer {}", at[0]));
    assert_eq!(goi[1].0["authorization"].to_str().expect("auth"), format!("Bearer {}", at[1]));
}

#[tokio::test]
async fn loi_trong_luong_truoc_chu_dau_thi_chuyen_sau_chu_dau_thi_bao_loi() {
    let (t, g, at, _) = dung("cx_luong", &[("a", XA), ("b", XA)]).await;
    let hong = json!({"type":"response.failed","response":{"error":{"code":"rate_limit_exceeded","message":"chậm lại"}}});
    dat(&g, &at[0], vec![(200, vec![], sse(&[json!({"type":"response.created","response":{}}), hong.clone()]))]);
    dat(&g, &at[1], vec![(200, vec![],
        format!("{}|{}", sse(&[json!({"type":"response.output_text.delta","output_index":0,"delta":"dở"})]), sse(&[hong])))]);
    let app = app(t.path());
    let mut y = hoi();
    y["stream"] = json!(true);
    let (st, _, b) = goi(&app, y).await;
    assert_eq!(st, StatusCode::OK);
    assert!(b.contains("dở") && b.contains("rate_limit_exceeded") && !b.contains("[DONE]"), "{b}");
    let (st, _, b) = goi(&app, hoi()).await;
    assert_eq!(st, StatusCode::TOO_MANY_REQUESTS, "không trả câu dở như câu đủ: {b}");
}

#[tokio::test]
async fn yeu_cau_sai_tra_ngay_khong_do_loi_tai_khoan() {
    let (t, g, at, _) = dung("cx_400", &[("a", XA), ("b", XA)]).await;
    dat(&g, &at[0], vec![(400, vec![], json!({"error":{"message":format!("sai {}", at[0]),"code":"invalid_value"}}).to_string()), tra_chu("ổn")]);
    let app = app(t.path());
    let (st, _, b) = goi(&app, hoi()).await;
    assert_eq!(st, StatusCode::BAD_REQUEST);
    assert!(!b.contains(&at[0]), "token bị lộ: {b}");
    assert_eq!(chu(&goi(&app, hoi()).await.2), "ổn", "tài khoản đầu vẫn được dùng");
}

/// Cờ `het_luot` của Codex trên trang tính năng: true khi không còn tài khoản nào trả lời được.
async fn codex_het_luot(app: &Router) -> Value {
    let v = api(app, Method::GET, "/api/tinh-nang", Some(KHOA_QT_GIA), Value::Null).await.1;
    v["modules"].as_array().expect("modules").iter().find(|m| m["id"] == "openaicodex").expect("codex")["het_luot"].clone()
}

fn chan_tron() -> (u16, Vec<(&'static str, String)>, String) {
    (403, vec![], "<html>Access denied</html>".to_string())
}

#[tokio::test]
async fn moi_tai_khoan_cung_403_tron_thi_khong_ai_bi_ghi_nghi() {
    let (t, g, at, _) = dung("cx_403_het", &[("a", XA), ("b", XA)]).await;
    dat(&g, &at[0], vec![chan_tron()]);
    dat(&g, &at[1], vec![(403, vec![], json!({"error":{"message":"blocked"}}).to_string())]);
    let app = app(t.path());
    let (st, _, b) = goi(&app, hoi()).await;
    assert_eq!(st, StatusCode::BAD_GATEWAY, "{b}");
    assert_eq!(js(&b)["error"]["code"], json!("upstream_forbidden"), "{b}");
    assert!(!b.contains(&at[0]) && !b.contains(&at[1]), "token bị lộ: {b}");
    assert_eq!(g.goi.lock().expect("lock").len(), 2, "thử cả hai tài khoản");
    assert_eq!(codex_het_luot(&app).await, json!(false), "403 trơn ở mọi tài khoản không được làm cả bể nghỉ");
    // IP hết bị chặn: lượt sau dùng lại ngay tài khoản đầu, không chờ 300 s.
    dat(&g, &at[0], vec![tra_chu("từ a")]);
    dat(&g, &at[1], vec![tra_chu("từ b")]);
    assert_eq!(chu(&goi(&app, hoi()).await.2), "từ a");
    assert_eq!(g.goi.lock().expect("lock").len(), 3);
}

#[tokio::test]
async fn tai_khoan_sau_thanh_cong_thi_moi_ghi_so_cac_tai_khoan_403_truoc() {
    let (t, g, at, _) = dung("cx_403_sau", &[("a", XA), ("b", XA)]).await;
    dat(&g, &at[0], vec![chan_tron()]);
    dat(&g, &at[1], vec![tra_chu("từ b")]);
    let app = app(t.path());
    assert_eq!(chu(&goi(&app, hoi()).await.2), "từ b");
    assert_eq!(g.goi.lock().expect("lock").len(), 2);
    // b trả lời được ⇒ lỗi nằm ở a: a nghỉ, lượt sau đi thẳng b.
    assert_eq!(chu(&goi(&app, hoi()).await.2), "từ b");
    assert_eq!(g.goi.lock().expect("lock").len(), 3, "a đã bị ghi nghỉ nên không được gọi lại");
}

/// Soát 26/12: 403 trơn ở a, 403 kèm mã ở b (b bị đánh dấu) ⇒ không được báo «chưa tài khoản nào bị đánh dấu».
#[tokio::test]
async fn tron_403_tron_va_403_co_ma_thi_bao_het_tai_khoan() {
    let (t, g, at, _) = dung("cx_403_tron_ma", &[("a", XA), ("b", XA)]).await;
    dat(&g, &at[0], vec![chan_tron()]);
    dat(&g, &at[1], vec![(403, vec![], json!({"error":{"code":"account_deactivated","message":"khoá"}}).to_string())]);
    let app = app(t.path());
    let (st, _, b) = goi(&app, hoi()).await;
    assert_eq!(st, StatusCode::SERVICE_UNAVAILABLE, "{b}");
    assert_eq!(js(&b)["error"]["code"], json!("no_account_available"), "{b}");
}

#[tokio::test]
async fn bon_403_kem_ma_cau_truc_van_danh_dau_ngay_nhu_cu() {
    let (t, g, at, _) = dung("cx_403_ma", &[("a", XA), ("b", XA)]).await;
    dat(&g, &at[0], vec![(403, vec![], json!({"error":{"code":"account_deactivated","message":"khoá"}}).to_string())]);
    dat(&g, &at[1], vec![(403, vec![], json!({"error":{"code":"verification_required","message":"xác minh"}}).to_string())]);
    let app = app(t.path());
    let (st, _, b) = goi(&app, hoi()).await;
    assert_eq!(st, StatusCode::SERVICE_UNAVAILABLE, "{b}");
    assert_eq!(js(&b)["error"]["code"], json!("no_account_available"), "{b}");
    assert_eq!(codex_het_luot(&app).await, json!(true), "có mã thật thì đánh dấu ngay, không cần chờ tài khoản khác");
    assert_eq!(g.goi.lock().expect("lock").len(), 2);
}

#[tokio::test]
async fn token_dan_vao_doi_dung_mot_lan_va_model_lay_tu_openai() {
    let (t, g) = (ThuMucTam::tao("cx_hat"), Gia::default());
    let cong = may_chu(g.clone()).await;
    cai(t.path(), cong, &["rt-moi", "rt-da-dung"]);
    let at = token("moi", XA, 1);
    dat_oauth(&g, "rt-moi", &at, "rt-moi-2");
    dat(&g, &at, vec![tra_chu("chạy")]);
    let app = app(t.path());
    let (st, _, b) = goi(&app, hoi()).await;
    assert_eq!((st, chu(&b).as_str()), (StatusCode::OK, "chạy"));
    let _ = goi(&self::app(t.path()), hoi()).await;
    assert_eq!(g.lam_moi.lock().expect("lock").len(), 2, "mỗi token dán vào chỉ đổi một lần, kể cả sau khởi động lại");
    let k = doc_kho(t.path());
    assert_eq!(k["tai_khoan"].as_array().expect("ds").len(), 1);
    assert!(!k["hat_giong_da_doi"].to_string().contains("rt-"), "chỉ lưu băm");

    // Sổ trên đĩa của bản cũ không có mức: vẫn đọc được, mức lấy theo model đang có.
    fs::write(t.path().join("model_so.json"), json!({"modules": {"openaicodex": {"gpt-a": {"con": true}, "gpt-b": {"con": true}, "image": {"con": true}}}}).to_string()).expect("sổ cũ");
    let (mut ids, mut muc) = (Vec::new(), Vec::new());
    for _ in 0..50 {
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        let r = app.clone().oneshot(Request::builder().uri("/v1/models").header("Authorization", format!("Bearer {KHOA_QT_GIA}")).body(Body::empty()).expect("req")).await.expect("resp");
        let (_, _, v) = doc_json(r).await;
        ids = v["data"].as_array().expect("data").iter().map(|m| m["id"].as_str().expect("id").to_string()).collect();
        muc = v["data"].as_array().expect("data").iter().map(|m| m.get("muc").cloned()).collect();
        if muc.iter().any(Option::is_some) {
            break;
        }
    }
    assert_eq!(ids, ["openaicodex/gpt-a", "openaicodex/gpt-b", "openaicodex/image"]);
    assert_eq!(muc, [None, Some(json!(["high", "low"])), None], "mức giữ nguyên thứ tự hãng trả; không có thì không hiện trường");
    assert_eq!(g.models.lock().expect("lock")[0], "client_version=9.8.7");
}

#[tokio::test]
async fn kho_cua_python_co_san_thi_khong_doi_lai_token_da_dan() {
    let (t, g, at, cong) = dung("cx_py", &[("a", XA)]).await;
    cai(t.path(), cong, &["rt-goc-da-doi-o-python"]);
    dat(&g, &at[0], vec![tra_chu("ok")]);
    assert_eq!(goi(&app(t.path()), hoi()).await.0, StatusCode::OK);
    assert!(g.lam_moi.lock().expect("lock").is_empty());
}

#[tokio::test]
async fn kho_hong_hoac_dia_chi_la_thi_khong_chay_va_khong_ghi_de() {
    let (t, g, _, _) = dung("cx_hong", &[("a", XA)]).await;
    fs::write(tep_tk(t.path()), b"{hong").expect("ghi");
    assert_ne!(goi(&app(t.path()), hoi()).await.0, StatusCode::OK);
    assert_eq!(fs::read(tep_tk(t.path())).expect("đọc"), b"{hong");
    let (t2, g2, at2, cong2) = dung("cx_url", &[("a", XA)]).await;
    dat(&g2, &at2[0], vec![tra_chu("ok")]);
    let _ = cong2;
    let khong_loopback = app_voi_cau_hinh(cau_hinh_tu_map(t2.path(), &[]));
    assert_ne!(goi(&khong_loopback, hoi()).await.0, StatusCode::OK);
    assert!(g.goi.lock().expect("lock").is_empty() && g2.goi.lock().expect("lock").is_empty());
}

// ── Liên kết bằng mã ────────────────────────────────────────────────────────

/// OpenAI giả cho luồng mã thiết bị: `duyet` = kết quả hỏi mã; `doi` = câu trả lời đổi mã; ghi lại form đã gửi.
#[derive(Clone, Default)]
struct GiaMa {
    duyet: Arc<Mutex<Option<(u16, Value)>>>,
    doi: Arc<Mutex<Value>>,
    form: Arc<Mutex<Vec<HashMap<String, String>>>>,
    xin: Arc<AtomicU64>,
}

async fn may_chu_ma(g: GiaMa) -> u16 {
    async fn usercode(State(g): State<GiaMa>, Json(b): Json<Value>) -> Json<Value> {
        assert_eq!(b, json!({"client_id": "app_EMoamEEZ73f0CkXaXp7hrann"}));
        let n = g.xin.fetch_add(1, Ordering::SeqCst);
        Json(json!({"device_auth_id": format!("d{n}"), "user_code": format!("ABCD-{n}"), "interval": "1"}))
    }
    async fn hoi(State(g): State<GiaMa>, Json(b): Json<Value>) -> Response {
        assert!(b["device_auth_id"].is_string() && b["user_code"].is_string(), "{b}");
        let (ma, v) = g.duyet.lock().expect("lock").clone().unwrap_or((403, json!({})));
        (StatusCode::from_u16(ma).expect("mã"), Json(v)).into_response()
    }
    // Đổi mã gửi form; làm mới gửi JSON và luôn bị từ chối như phiên đã thu hồi.
    async fn doi(State(g): State<GiaMa>, f: Result<axum::Form<HashMap<String, String>>, axum::extract::rejection::FormRejection>) -> Response {
        let Ok(axum::Form(f)) = f else {
            return (StatusCode::BAD_REQUEST, Json(json!({"error": "invalid_grant"}))).into_response();
        };
        g.form.lock().expect("lock").push(f);
        Json(g.doi.lock().expect("lock").clone()).into_response()
    }
    let app = Router::new()
        .route("/api/accounts/deviceauth/usercode", post(usercode))
        .route("/api/accounts/deviceauth/token", post(hoi))
        .route("/oauth/token", post(doi))
        .route("/backend-api/codex/responses", post(|| async { (StatusCode::OK, tra_chu("đã liên kết").2) }))
        .route("/backend-api/codex/models", get(|| async { Json(json!({"models":[{"slug":"gpt-a","visibility":"list"}]})) }))
        .with_state(g);
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let cong = l.local_addr().expect("addr").port();
    tokio::spawn(async move { let _ = axum::serve(l, app).await; });
    cong
}

/// Máy với mã hoá thật: lưu tài khoản cần khoá chính.
fn cau_hinh_that(dir: &Path) -> CauHinh {
    cau_hinh_tu_map(dir, &[("WEB2API_TEST_CHO_PHEP_LOOPBACK", "1"), ("WEB2API_KHOA_CHINH", KHOA_CHINH_HEX)])
}

fn app_that(dir: &Path) -> Router {
    tao_router(AppState::moi(cau_hinh_that(dir)).expect("AppState"))
}

fn kho_that(dir: &Path) -> Value {
    may_chu::kho::doc_tep_bi_mat_rel_json(&cau_hinh_that(dir), "bi_mat/mo-dun/openaicodex/tai_khoan.json", &may_chu::crypto::BoGiaiMaW2a1)
        .expect("đọc").expect("có kho")
}

async fn api(app: &Router, pt: Method, duong: &str, khoa: Option<&str>, than: Value) -> (StatusCode, Value) {
    let mut b = Request::builder().method(pt).uri(duong).header("Host", "testserver").header("Content-Type", "application/json")
        .extension(axum::extract::ConnectInfo(std::net::SocketAddr::from((Ipv4Addr::LOCALHOST, 1234))));
    if let Some(k) = khoa {
        b = b.header("Authorization", format!("Bearer {k}"));
    }
    let r = app.clone().oneshot(b.body(Body::from(than.to_string())).expect("req")).await.expect("resp");
    let st = r.status();
    let b = to_bytes(r.into_body(), 1024 * 1024).await.expect("body");
    (st, serde_json::from_slice(&b).unwrap_or(Value::Null))
}

/// Máy có module Codex (chưa tài khoản nào) và một tài khoản ChatGPT đã lưu.
/// Email riêng cho từng bài: sổ lượt đang chạy và trần số lần đăng nhập tính theo email, dùng chung cả tiến trình.
fn email_cua_bai(nhan: &str) -> String {
    format!("{nhan}@example.com")
}

async fn dung_lien_ket(nhan: &str) -> (ThuMucTam, GiaMa, Router, String) {
    let (tmp, g) = (ThuMucTam::tao(nhan), GiaMa::default());
    let cong = may_chu_ma(g.clone()).await;
    cai(tmp.path(), cong, &[]);
    for id in ["openaicodex", "chatgpt-web"] {
        let nguon = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../modules/{id}/manifest.json"));
        fs::create_dir_all(tmp.path().join(format!("modules/{id}"))).expect("thư mục");
        fs::copy(nguon, tmp.path().join(format!("modules/{id}/manifest.json"))).expect("manifest");
    }
    let app = app_that(tmp.path());
    let (st, v) = api(&app, Method::POST, "/api/tai-khoan/da-luu", Some(KHOA_QT_GIA),
        json!({"email": email_cua_bai(nhan).to_uppercase(), "mat_khau": "mat-khau-gia", "module_id": "chatgpt-web"})).await;
    assert_eq!(st, StatusCode::OK, "{v}");
    let id = v["tai_khoan"]["id"].as_str().expect("id").to_string();
    (tmp, g, app, id)
}

async fn duong_codex(app: &Router) -> Value {
    let (_, v) = api(app, Method::GET, "/api/tai-khoan/duong-dung", Some(KHOA_QT_GIA), Value::Null).await;
    v["tai_khoan"][0]["duong"].as_array().expect("đường").iter().find(|d| d["dich"] == "codex").expect("codex")["trang_thai"].clone()
}

async fn noi_them(app: &Router) -> Value {
    api(app, Method::GET, "/api/tai-khoan/da-luu", Some(KHOA_QT_GIA), Value::Null).await.1["tai_khoan"][0]["noi_them"].clone()
}

async fn cho_xong(app: &Router, id: &str) -> Value {
    for _ in 0..100 {
        let (st, v) = api(app, Method::POST, &format!("/api/tai-khoan/da-luu/{id}/lien-ket-codex/hoan-tat"), Some(KHOA_QT_GIA), json!({})).await;
        assert_eq!(st, StatusCode::OK, "{v}");
        if v["dang_cho"] != true {
            return v;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    panic!("chờ mãi không xong");
}

fn duyet(g: &GiaMa, email: &str) -> String {
    let at = token(email, XA, 9);
    *g.doi.lock().expect("lock") = json!({"access_token": at, "refresh_token": "rt-moi", "id_token": "x"});
    *g.duyet.lock().expect("lock") = Some((200, json!({"authorization_code":"ma-uy-quyen","code_challenge":"c","code_verifier":"kiem"})));
    at
}

#[tokio::test]
async fn tam_dung_codex_khi_cho_duyet_khong_nhan_phien_moi() {
    let nhan = "cx_dung_cho_duyet";
    let email = email_cua_bai(nhan);
    let (tmp, g, app_cu, id) = dung_lien_ket(nhan).await;
    drop(app_cu);
    let state = AppState::moi(cau_hinh_that(tmp.path())).expect("AppState");
    let app = tao_router(state.clone());
    let n = state.nha_cung_cap.tat_ca().into_iter().find(|n| n.id() == "openaicodex").expect("Codex");
    let lk = n.lien_ket().expect("liên kết");
    let duong = format!("/api/tai-khoan/da-luu/{id}/lien-ket-codex");
    let (st, v) = api(&app, Method::POST, &duong, Some(KHOA_QT_GIA), json!({})).await;
    assert_eq!((st, &v["ma_thiet_bi"]), (StatusCode::OK, &json!("ABCD-0")), "{v}");
    let (st, v) = api(&app, Method::POST, &format!("{duong}/hoan-tat"), Some(KHOA_QT_GIA), json!({})).await;
    assert_eq!(st, StatusCode::OK, "{v}");
    assert_eq!(v["dang_cho"], true, "{v}");
    assert!(g.form.lock().expect("sổ").is_empty());

    tam_dung_codex(&state, &[&email]);
    let tep = tep_tk(tmp.path());
    let doc_tep = || match fs::read(&tep) {
        Ok(b) => Some(b),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => panic!("không đọc được kho: {e}"),
    };
    let truoc = doc_tep();
    assert_eq!(lk.dung_duoc(&email), None);
    let ds = api(&app, Method::GET, "/api/tai-khoan/da-luu", Some(KHOA_QT_GIA), Value::Null).await;
    assert_eq!(ds.0, StatusCode::OK);
    assert_eq!(ds.1["tai_khoan"].as_array().expect("danh sách").len(), 1);

    duyet(&g, &email);
    let v = tokio::time::timeout(std::time::Duration::from_secs(2), cho_xong(&app, &id))
        .await.expect("phải kết thúc lượt đang chờ");
    assert_eq!(v["thanh_cong"], false, "{v}");
    assert_ne!(v["ma_loi"], "email_khong_khop", "{v}");
    assert_eq!(doc_tep(), truoc, "không ghi phiên mới");

    // Bỏ dừng để phát hiện cả phiên bị che trong bộ nhớ.
    tam_dung_codex(&state, &[]);
    assert_eq!(lk.dung_duoc(&email), None);
    assert_eq!(duong_codex(&app).await, "chua_lien_ket");
    let sau = api(&app, Method::GET, "/api/tai-khoan/da-luu", Some(KHOA_QT_GIA), Value::Null).await;
    assert_eq!(sau.0, StatusCode::OK);
    assert_eq!(sau.1["tai_khoan"], ds.1["tai_khoan"]);
    assert_eq!(doc_tep(), truoc);
}

#[tokio::test]
async fn lien_ket_bang_ma_roi_chat_ngay_khong_khoi_dong_lai() {
    let (tmp, g, app, id) = dung_lien_ket("cx_lk").await;
    let duong = format!("/api/tai-khoan/da-luu/{id}/lien-ket-codex");
    // Quyền: không khoá, khoá khách, id lạ.
    ghi_khoa_khach(tmp.path(), json!({"khoa":[{"id":"k1","nhan":"Khách","bat":true,"pham_vi":["chat"],
        "bam":may_chu::kho_web::bam_sha256(KHOA_KHACH_1.as_bytes()),"so_luot":0}]}));
    for d in [duong.clone(), format!("{duong}/hoan-tat")] {
        assert_eq!(api(&app, Method::POST, &d, None, json!({})).await.0, StatusCode::UNAUTHORIZED);
        assert_eq!(api(&app, Method::POST, &d, Some(KHOA_KHACH_1), json!({})).await.0, StatusCode::FORBIDDEN);
        let la = d.replace(&id, "tk-0000000000000000");
        assert_eq!(api(&app, Method::POST, &la, Some(KHOA_QT_GIA), json!({})).await.0, StatusCode::NOT_FOUND);
    }
    assert_eq!(g.xin.load(Ordering::SeqCst), 0);

    assert_eq!(duong_codex(&app).await, "chua_lien_ket");
    let n = noi_them(&app).await;
    assert_eq!((&n["ten"], &n["duoc"], &n["chua_noi"]), (&json!("Codex"), &json!(false), &json!(true)), "nối được mà chưa nối thì trang vẫn mời: {n}");
    let (st, v) = api(&app, Method::POST, &duong, Some(KHOA_QT_GIA), json!({})).await;
    assert_eq!((st, &v["ma_thiet_bi"]), (StatusCode::OK, &json!("ABCD-0")), "{v}");
    assert!(v["auth_url"].as_str().expect("url").ends_with("/codex/device"));
    // Bấm lại khi mã còn hạn: đưa đúng mã cũ, không xin mã mới.
    assert_eq!(api(&app, Method::POST, &duong, Some(KHOA_QT_GIA), json!({})).await.1["ma_thiet_bi"], "ABCD-0");
    assert_eq!(g.xin.load(Ordering::SeqCst), 1);
    let (_, v) = api(&app, Method::POST, &format!("{duong}/hoan-tat"), Some(KHOA_QT_GIA), json!({})).await;
    assert_eq!((&v["thanh_cong"], &v["dang_cho"]), (&json!(false), &json!(true)));

    // Lỗi tạm của OpenAI không làm hỏng lượt đang chờ.
    *g.duyet.lock().expect("lock") = Some((503, json!({})));
    tokio::time::sleep(std::time::Duration::from_millis(1200)).await;
    let at = duyet(&g, &email_cua_bai("cx_lk"));
    let v = cho_xong(&app, &id).await;
    assert_eq!(v["thanh_cong"], true, "{v}");
    let f = g.form.lock().expect("lock")[0].clone();
    assert_eq!((f["grant_type"].as_str(), f["code"].as_str(), f["code_verifier"].as_str()), ("authorization_code", "ma-uy-quyen", "kiem"));
    assert!(f["redirect_uri"].ends_with("/deviceauth/callback"));

    assert_eq!(kho_that(tmp.path())["tai_khoan"][0]["refresh_token"], "rt-moi");
    assert_eq!(duong_codex(&app).await, "san_sang");
    let n = noi_them(&app).await;
    assert_eq!((&n["module_id"], &n["duoc"], &n["chua_noi"]), (&json!("openaicodex"), &json!(true), &json!(false)), "{n}");
    assert_eq!((&n["vai_tro"], &n["nghi"]), (&json!("dang_dung"), &json!([])), "{n}");
    let (st, _, b) = goi(&app, hoi()).await;
    assert_eq!((st, chu(&b).as_str()), (StatusCode::OK, "đã liên kết"));
    assert!(!v.to_string().contains(&at));
    assert!(!fs::read(tep_tk(tmp.path())).expect("đọc").windows(6).any(|w| w == b"rt-moi"), "kho phải mã hoá");

    // Xoá tài khoản đã lưu thì phiên Codex cũng bị bỏ, cả trên đĩa.
    assert_eq!(api(&app, Method::DELETE, &format!("/api/tai-khoan/da-luu/{id}"), Some(KHOA_QT_GIA), Value::Null).await.0, StatusCode::OK);
    assert_eq!(kho_that(tmp.path())["tai_khoan"], json!([]));
    assert_eq!(goi(&app, hoi()).await.0, StatusCode::SERVICE_UNAVAILABLE);
}

#[tokio::test]
async fn duyet_nham_tai_khoan_khac_thi_khong_nhan_phien() {
    let (tmp, g, app, id) = dung_lien_ket("cx_lk_nham").await;
    duyet(&g, "nguoi-khac@example.com");
    api(&app, Method::POST, &format!("/api/tai-khoan/da-luu/{id}/lien-ket-codex"), Some(KHOA_QT_GIA), json!({})).await;
    let v = cho_xong(&app, &id).await;
    assert_eq!((&v["thanh_cong"], &v["ma_loi"]), (&json!(false), &json!("email_khong_khop")));
    assert_eq!(kho_that(tmp.path())["tai_khoan"], json!([]));
    assert_eq!(duong_codex(&app).await, "chua_lien_ket");
}

#[tokio::test]
async fn phien_chet_thi_bao_can_dang_nhap_lai_va_lien_ket_lai_thay_dung_tai_khoan() {
    let (tmp, g, app, id) = dung_lien_ket("cx_lk_lai").await;
    let duong = format!("/api/tai-khoan/da-luu/{id}");
    duyet(&g, &email_cua_bai("cx_lk_lai"));
    // Phiên đầu có token đã hết hạn, và OpenAI từ chối làm mới.
    g.doi.lock().expect("lock")["access_token"] = json!(token(&email_cua_bai("cx_lk_lai"), 1000, 1));
    api(&app, Method::POST, &format!("{duong}/lien-ket-codex"), Some(KHOA_QT_GIA), json!({})).await;
    assert_eq!(cho_xong(&app, &id).await["thanh_cong"], true);
    let ma_cu = kho_that(tmp.path())["tai_khoan"][0]["ma_tai_khoan"].clone();
    assert_eq!(goi(&app, hoi()).await.0, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(duong_codex(&app).await, "can_dang_nhap_lai");

    duyet(&g, &email_cua_bai("cx_lk_lai"));
    let (st, v) = api(&app, Method::POST, &format!("{duong}/thu-lai-codex"), Some(KHOA_QT_GIA), json!({})).await;
    assert_eq!((st, &v["ma_thiet_bi"]), (StatusCode::OK, &json!("ABCD-1")), "{v}");
    assert_eq!(cho_xong(&app, &id).await["thanh_cong"], true);
    let kho = kho_that(tmp.path());
    assert_eq!((kho["tai_khoan"].as_array().map(Vec::len), &kho["tai_khoan"][0]["ma_tai_khoan"]), (Some(1), &ma_cu));
    assert_eq!(duong_codex(&app).await, "san_sang");
    assert_eq!(goi(&app, hoi()).await.0, StatusCode::OK);
}

#[tokio::test]
async fn chua_cai_module_van_lien_ket_duoc_nhung_khong_hien_ra_ngoai() {
    let tmp = ThuMucTam::tao("cx_lk_chua_cai");
    for id in ["openaicodex", "chatgpt-web"] {
        let nguon = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../modules/{id}/manifest.json"));
        fs::create_dir_all(tmp.path().join(format!("modules/{id}"))).expect("thư mục");
        fs::copy(nguon, tmp.path().join(format!("modules/{id}/manifest.json"))).expect("manifest");
    }
    let app = app_that(tmp.path());
    let (st, v) = api(&app, Method::POST, "/api/tai-khoan/da-luu", Some(KHOA_QT_GIA),
        json!({"email": email_cua_bai("cx_lk_lai"), "mat_khau": "mat-khau-gia", "module_id": "chatgpt-web"})).await;
    assert_eq!(st, StatusCode::OK, "{v}");
    let id = v["tai_khoan"]["id"].as_str().expect("id").to_string();
    assert_eq!(duong_codex(&app).await, "chua_lien_ket");
    let (st, v) = api(&app, Method::POST, &format!("/api/tai-khoan/da-luu/{id}/lien-ket-codex/hoan-tat"), Some(KHOA_QT_GIA), json!({})).await;
    assert_eq!((st, &v["ma_loi"]), (StatusCode::OK, &json!("chua_bat_dau")), "{v}");
    let (_, v) = api(&app, Method::GET, "/v1/models", Some(KHOA_QT_GIA), Value::Null).await;
    assert!(!v.to_string().contains("openaicodex"), "{v}");
    assert_ne!(goi(&app, hoi()).await.0, StatusCode::SERVICE_UNAVAILABLE, "chưa có tài khoản thì coi như không có module");
}

// ── Đăng nhập bằng mật khẩu rồi nối luôn ────────────────────────────────────

/// Dịch vụ đăng nhập giả: ghi địa chỉ cấp quyền nhận được, trả địa chỉ quay về dựng từ `ve`.
type DichVu = Arc<Mutex<(Vec<String>, fn(&str) -> Value, String)>>;

async fn dich_vu_dang_nhap(ve: fn(&str) -> Value, email: String) -> (String, DichVu) {
    let g: DichVu = Arc::new(Mutex::new((Vec::new(), ve, email)));
    async fn onboard(State(g): State<DichVu>, Json(b): Json<Value>) -> Json<Value> {
        g.lock().expect("lock").0.push(b["lien_ket_url"].as_str().unwrap_or("").to_string());
        Json(json!({"state": "success"}))
    }
    async fn token_web(State(g): State<DichVu>) -> Json<Value> {
        let g = g.lock().expect("lock");
        let mut v = (g.1)(g.0.last().expect("đã gọi onboard"));
        v["access_token"] = json!(token(&g.2, XA, 1));
        Json(v)
    }
    let app = Router::new()
        .route("/v1/openai-native/onboard", post(onboard))
        .route("/v1/openai-native/{ho_so}/onboard-status", get(|| async { Json(json!({"state": "success"})) }))
        .route("/v1/openai-native/{ho_so}/token", get(token_web))
        .with_state(g.clone());
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let url = format!("http://{}", l.local_addr().expect("addr"));
    tokio::spawn(async move { axum::serve(l, app).await });
    (url, g)
}

fn thong_so(url: &str) -> HashMap<String, String> {
    reqwest::Url::parse(url).expect("url").query_pairs().into_owned().collect()
}

fn quay_ve(url: &str) -> Value {
    if url.is_empty() {
        return json!({});
    }
    json!({"lien_ket_callback": format!("http://localhost:1455/auth/callback?code=ma-web&state={}", thong_so(url)["state"])})
}

async fn dung_dang_nhap(nhan: &str, ve: fn(&str) -> Value) -> (ThuMucTam, GiaMa, DichVu, Router, String) {
    let (tmp, g, _, id) = dung_lien_ket(nhan).await;
    fs::create_dir_all(tmp.path().join("modules/may-dang-nhap")).expect("thư mục");
    let mf = json!({"id": "may-dang-nhap", "ten": "Máy đăng nhập", "tien_to": "mdn", "cung_cap": ["dang_nhap_trinh_duyet"]});
    fs::write(tmp.path().join("modules/may-dang-nhap/manifest.json"), mf.to_string()).expect("manifest");
    let (url, dv) = dich_vu_dang_nhap(ve, email_cua_bai(nhan)).await;
    let ch = cau_hinh_tu_map(tmp.path(), &[("WEB2API_TEST_CHO_PHEP_LOOPBACK", "1"), ("WEB2API_KHOA_CHINH", KHOA_CHINH_HEX),
        ("WEB2API_MAY_DANG_NHAP_URL", &url), ("WEB2API_MAY_DANG_NHAP_KEY", "khoa-dich-vu-gia")]);
    let app = tao_router(AppState::moi(ch).expect("AppState"));
    (tmp, g, dv, app, id)
}

/// Sổ lượt đang chạy dùng chung cả tiến trình theo mã tài khoản, mà các bài dưới dùng cùng một email.
static LAN_LUOT: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

async fn bam_dang_nhap(app: &Router, id: &str, noi_kem: bool) -> Value {
    let duong = format!("/api/tai-khoan/da-luu/{id}/dang-nhap");
    api(app, Method::POST, &duong, Some(KHOA_QT_GIA), json!({"module_id": "may-dang-nhap", "noi_kem": noi_kem})).await.1
}

#[tokio::test(flavor = "multi_thread")]
async fn dang_nhap_mat_khau_xong_la_chat_duoc_khong_nhap_ma() {
    let _giu = LAN_LUOT.lock().await;
    let (tmp, g, dv, app, id) = dung_dang_nhap("cx_dn", quay_ve).await;
    duyet(&g, &email_cua_bai("cx_dn"));
    let v = bam_dang_nhap(&app, &id, true).await;
    assert_eq!(v["thanh_cong"], true, "{v}");
    let url = dv.lock().expect("lock").0[0].clone();
    let q = thong_so(&url);
    assert!(url.starts_with("https://auth.openai.com/oauth/authorize?"), "{url}");
    assert_eq!((q["redirect_uri"].as_str(), q["code_challenge_method"].as_str()), ("http://localhost:1455/auth/callback", "S256"));
    let f = g.form.lock().expect("lock")[0].clone();
    let thach = base64::Engine::encode(&base64::engine::general_purpose::URL_SAFE_NO_PAD, sha2::Digest::finalize(sha2::Digest::chain_update(<sha2::Sha256 as sha2::Digest>::new(), &f["code_verifier"])));
    assert_eq!((f["code"].as_str(), &f["redirect_uri"], &thach), ("ma-web", &q["redirect_uri"], &q["code_challenge"]));
    assert_eq!((g.xin.load(Ordering::SeqCst), duong_codex(&app).await), (0, json!("san_sang")));
    let (st, _, b) = goi(&app, hoi()).await;
    assert_eq!((st, chu(&b).as_str()), (StatusCode::OK, "đã liên kết"));
    // Mã dùng một lần không nằm lại trong kho phiên web.
    let kho = may_chu::kho::doc_tep_bi_mat_rel_json(&cau_hinh_that(tmp.path()), "bi_mat/chatgpt-web.json", &may_chu::crypto::BoGiaiMaW2a1).expect("đọc").expect("có");
    assert!(!kho.to_string().contains("ma-web"));
    // Phiên còn sống thì lần đăng nhập sau không xin cấp quyền lại.
    assert_eq!(bam_dang_nhap(&app, &id, true).await["thanh_cong"], true);
    assert_eq!(dv.lock().expect("lock").0[1], "");
}

#[tokio::test(flavor = "multi_thread")]
async fn khong_tich_noi_kem_thi_dang_nhap_xong_la_xong() {
    let _giu = LAN_LUOT.lock().await;
    let (_tmp, g, dv, app, id) = dung_dang_nhap("cx_dn_free", quay_ve).await;
    let v = bam_dang_nhap(&app, &id, false).await;
    assert_eq!((&v["thanh_cong"], &v["huong_dan"]), (&json!(true), &json!("")), "{v}");
    assert_eq!(dv.lock().expect("lock").0, [""], "không được nhờ dịch vụ mở trang cấp quyền Codex");
    assert_eq!((duong_codex(&app).await, g.form.lock().expect("lock").len()), (json!("chua_lien_ket"), 0));
}

#[tokio::test(flavor = "multi_thread")]
async fn noi_kem_hong_thi_van_la_dang_nhap_xong_va_noi_ro_ly_do() {
    let _giu = LAN_LUOT.lock().await;
    let khac: fn(&str) -> Value = |_| json!({"lien_ket_callback": "http://localhost:1455/auth/callback?code=ma&state=la"});
    let kem: fn(&str) -> Value = |_| json!({"lien_ket_loi": "trang dừng ở /trang-la"});
    let sdt: fn(&str) -> Value = |_| json!({"lien_ket_loi": "can_so_dien_thoai"});
    for (nhan, email, ve, chu) in [("cx_dn_state", "", khac, "hết hạn"), ("cx_dn_loi", "", kem, "/trang-la"),
        ("cx_dn_sdt", "", sdt, "số điện thoại"),
        ("cx_dn_nham", "nguoi-khac@example.com", quay_ve as fn(&str) -> Value, "tài khoản ChatGPT khác")] {
        let (_tmp, g, _, app, id) = dung_dang_nhap(nhan, ve).await;
        let chu_that = email_cua_bai(nhan);
        duyet(&g, if email.is_empty() { &chu_that } else { email });
        let v = bam_dang_nhap(&app, &id, true).await;
        assert_eq!((&v["thanh_cong"], &v["can_nguoi"]), (&json!(true), &json!(false)), "{v}");
        assert!(v["huong_dan"].as_str().is_some_and(|h| h.contains(chu)), "{v}");
        // Trang theo dõi lượt chạy nền cũng phải thấy lý do, không chỉ chữ «đã đăng nhập».
        let tt = api(&app, Method::GET, &format!("/api/tai-khoan/da-luu/{id}/dang-nhap-trang-thai?module_id=may-dang-nhap"), Some(KHOA_QT_GIA), Value::Null).await.1;
        assert!(tt["giai_doan"] == "thanh_cong" && tt["huong_dan"].as_str().is_some_and(|h| h.contains(chu)), "{tt}");
        assert_eq!(duong_codex(&app).await, "chua_lien_ket");
    }
}

#[tokio::test]
async fn luong_het_han_muc_giua_cau_thi_luot_sau_dung_tai_khoan_khac() {
    let (t, g, at, _) = dung("cx_luong_het_giua_cau", &[("a", XA), ("b", XA)]).await;
    dat(&g, &at[0], vec![het_han_muc_giua_cau(), tra_chu("từ a")]);
    dat(&g, &at[1], vec![tra_chu("từ b")]);
    let app = app(t.path());
    let mut y = hoi();
    y["stream"] = json!(true);
    let (st, _, b) = goi(&app, y).await;
    assert_eq!(st, StatusCode::OK);
    assert!(b.contains("câu trả lời dở") && b.contains("usage_limit_reached") && !b.contains("[DONE]"), "{b}");
    let (st, _, b) = goi(&app, hoi()).await;
    assert_eq!(st, StatusCode::OK, "{b}");
    assert_eq!(chu(&b), "từ b");
    let goi = g.goi.lock().expect("lock");
    assert_eq!(goi.len(), 2);
    assert_eq!(goi[1].0["authorization"].to_str().expect("auth"), format!("Bearer {}", at[1]));
}

#[tokio::test(flavor = "multi_thread")]
async fn dang_doi_ma_thi_mo_trang_moi_khong_huy_nhung_go_phai_huy() {
    let _giu = LAN_LUOT.lock().await;
    for go in [false, true] {
        let nhan = if go { "cx_go_dang_doi" } else { "cx_mo_dang_doi" };
        let email = email_cua_bai(nhan);
        let t = ThuMucTam::tao(nhan);
        let (_tmp, g, _, _, _) = dung_dang_nhap(nhan, quay_ve).await;
        let access = duyet(&g, &email);
        let da_den = Arc::new(tokio::sync::Notify::new());
        let cho_tra = Arc::new(tokio::sync::Notify::new());
        let dich_vu = Router::new().route("/oauth/token", post({
            let da_den = da_den.clone();
            let cho_tra = cho_tra.clone();
            move || {
                let da_den = da_den.clone();
                let cho_tra = cho_tra.clone();
                let access = access.clone();
                async move {
                    da_den.notify_one();
                    tokio::time::timeout(std::time::Duration::from_secs(10), cho_tra.notified()).await.expect("chờ cho trả phiên");
                    Json(json!({"access_token": access, "refresh_token": "rt-gia", "expires_in": 3600}))
                }
            }
        }));
        let lang_nghe = tokio::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.expect("mở cổng");
        let cong = lang_nghe.local_addr().expect("địa chỉ").port();
        tokio::spawn(async move { axum::serve(lang_nghe, dich_vu).await });
        cai(t.path(), cong, &[]);
        let ch = cau_hinh_tu_map(t.path(), &[("WEB2API_TEST_CHO_PHEP_LOOPBACK", "1"),
            ("WEB2API_KHOA_CHINH", KHOA_CHINH_HEX), ("WEB2API_CHO_DOC_RO", "1")]);
        let state = AppState::moi(ch).expect("AppState");
        let n = state.nha_cung_cap.tat_ca().into_iter().find(|n| n.id() == "openaicodex").expect("Codex");
        let lk = n.lien_ket().expect("liên kết");
        let url = lk.mo_dang_nhap(&email).await.expect("mở").expect("trang cấp quyền");
        let ve = quay_ve(&url);
        let callback = ve["lien_ket_callback"].as_str().expect("địa chỉ quay về");
        let nhan = lk.nhan_dang_nhap(&email, callback);
        tokio::pin!(nhan);
        tokio::select! {
            _ = da_den.notified() => {}
            _ = &mut nhan => panic!("chưa trả phiên"),
            _ = tokio::time::sleep(std::time::Duration::from_secs(5)) => panic!("máy OAuth chưa nhận yêu cầu đổi mã"),
        }
        if go {
            lk.go(&email);
        } else {
            assert!(lk.mo_dang_nhap(&email).await.expect("mở lại").is_some());
        }
        cho_tra.notify_one();
        let kq = tokio::time::timeout(std::time::Duration::from_secs(5), nhan).await.expect("chờ nhận phiên");
        if go {
            assert_eq!(kq, Err("lượt cấp quyền đã bị huỷ".into()));
            assert_eq!(lk.dung_duoc(&email), None);
            assert!(matches!(lk.tien_do(&email), may_chu::nha_cung_cap::TienDoLienKet::ChuaBatDau));
        } else {
            assert_eq!(kq, Ok(()));
            assert_eq!(lk.dung_duoc(&email), Some(true));
            assert!(matches!(lk.tien_do(&email), may_chu::nha_cung_cap::TienDoLienKet::Xong));
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn dan_token_o_trang_module_dung_duoc_ngay_va_token_chet_khong_duoc_luu() {
    let (t, g) = (ThuMucTam::tao("cx_dan"), Gia::default());
    let cong = may_chu(g.clone()).await;
    cai(t.path(), cong, &[]);
    let mf = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../modules/openaicodex/manifest.json");
    fs::copy(mf, t.path().join("modules/openaicodex/manifest.json")).expect("manifest");
    let app = app_that(t.path());
    let dan = async |rt: &str| api(&app, Method::POST, "/api/modules/openaicodex/cai", Some(KHOA_QT_GIA), json!({"cau_hinh": {"refresh_token": {"them": [rt]}}})).await;

    let (st, v) = dan("rt-da-chet-lau-roi").await;
    assert_eq!((st, &v["ok"]), (StatusCode::BAD_REQUEST, &json!(false)), "{v}");
    assert!(!v["ket_qua_tung_khoa"][0]["loi"].as_str().expect("lý do").is_empty() && !v.to_string().contains("rt-da"), "{v}");
    assert!(!t.path().join("bi_mat/openaicodex.json").exists(), "token chết không được lưu");

    let at = token("moi", XA, 1);
    dat_oauth(&g, "rt-con-song", &at, "rt-moi-2");
    dat(&g, &at, vec![tra_chu("chạy"), tra_chu("chạy")]);
    let (st, v) = dan("rt-con-song").await;
    assert_eq!((st, &v["ok"]), (StatusCode::OK, &json!(true)), "{v}");
    let (st, _, b) = goi(&app, hoi()).await;
    assert_eq!((st, chu(&b).as_str()), (StatusCode::OK, "chạy"));

    // Lưu lại và khởi động lại đều không đổi token lần nữa.
    assert_eq!(dan("rt-con-song").await.0, StatusCode::OK);
    assert_eq!(goi(&app_that(t.path()), hoi()).await.0, StatusCode::OK);
    assert_eq!(g.lam_moi.lock().expect("lock").len(), 2);
    assert_eq!(kho_that(t.path())["tai_khoan"].as_array().expect("ds").len(), 1);

    // Xoá khoá chỉ bỏ token đã dán; tài khoản đã thêm là của trang Tài khoản.
    assert_eq!(api(&app, Method::DELETE, "/api/modules/openaicodex/khoa", Some(KHOA_QT_GIA), Value::Null).await.0, StatusCode::OK);
    assert_eq!(kho_that(t.path())["tai_khoan"].as_array().expect("ds").len(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn dan_lai_token_bi_tu_choi_van_bao_loi_va_khong_doi_lai() {
    let (t, g) = (ThuMucTam::tao("cx_dan_chet"), Gia::default());
    let cong = may_chu(g.clone()).await;
    cai(t.path(), cong, &[]);
    let mf = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../modules/openaicodex/manifest.json");
    fs::copy(mf, t.path().join("modules/openaicodex/manifest.json")).expect("manifest");
    let hat = "rt-gia-bi-tu-choi";
    let bi_mat = t.path().join("bi_mat/openaicodex.json");
    fs::create_dir_all(bi_mat.parent().expect("thư mục")).expect("tạo thư mục");
    fs::write(&bi_mat, json!({"refresh_token":[hat]}).to_string()).expect("ghi token cấu hình");
    let kho = t.path().join("bi_mat/mo-dun/openaicodex/tai_khoan.json");
    fs::create_dir_all(kho.parent().expect("thư mục")).expect("tạo thư mục kho");
    fs::write(&kho, json!({"tai_khoan":[],"hat_giong_da_doi":[]}).to_string()).expect("ghi kho");
    let ch = cau_hinh_tu_map(t.path(), &[("WEB2API_TEST_CHO_PHEP_LOOPBACK", "1"), ("WEB2API_KHOA_CHINH", KHOA_CHINH_HEX), ("WEB2API_CHO_DOC_RO", "1")]);
    let app = tao_router(AppState::moi(ch).expect("AppState"));
    tokio::time::timeout(std::time::Duration::from_secs(5), async {
        loop {
            if !g.lam_moi.lock().expect("lock").is_empty()
                && kho_that(t.path())["hat_giong_bi_tu_choi"].as_array().is_some_and(|ds| ds.len() == 1)
            {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    }).await.expect("lượt nền ghi dấu từ chối");
    drop(app);
    assert_eq!(kho_that(t.path())["hat_giong_da_doi"], json!([]));
    fs::remove_file(bi_mat).expect("bỏ token cấu hình trước khi dán lại");
    let app = app_that(t.path());
    let (st, v) = api(&app, Method::POST, "/api/modules/openaicodex/cai", Some(KHOA_QT_GIA),
        json!({"cau_hinh":{"refresh_token":{"them":[hat]}}})).await;
    assert_eq!((st, &v["ok"]), (StatusCode::BAD_REQUEST, &json!(false)), "{v}");
    assert!(!v["ket_qua_tung_khoa"][0]["loi"].as_str().expect("lý do").is_empty());
    assert_eq!(g.lam_moi.lock().expect("lock").len(), 1);
    assert_eq!(kho_that(t.path())["tai_khoan"], json!([]));
    // Token chết dán tay thẳng vào cũng phải ghi dấu: dán lần hai không gửi lại.
    for _ in 0..2 {
        let (st, v) = api(&app, Method::POST, "/api/modules/openaicodex/cai", Some(KHOA_QT_GIA),
            json!({"cau_hinh":{"refresh_token":{"them":["rt-gia-chet-dan-tay"]}}})).await;
        assert_eq!((st, &v["ok"]), (StatusCode::BAD_REQUEST, &json!(false)), "{v}");
    }
    assert_eq!(g.lam_moi.lock().expect("lock").len(), 2);
    assert_eq!(kho_that(t.path())["hat_giong_bi_tu_choi"].as_array().expect("từ chối").len(), 2);
}

#[tokio::test(flavor = "multi_thread")]
async fn ghi_kho_giu_truong_la_va_tach_hat_da_doi_nhung_khong_nhan() {
    let (t, g) = (ThuMucTam::tao("cx_kho_hat"), Gia::default());
    let cong = may_chu(g.clone()).await;
    cai(t.path(), cong, &[]);
    let mf = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../modules/openaicodex/manifest.json");
    fs::copy(mf, t.path().join("modules/openaicodex/manifest.json")).expect("manifest");
    let kho = t.path().join("bi_mat/mo-dun/openaicodex/tai_khoan.json");
    fs::create_dir_all(kho.parent().expect("thư mục")).expect("tạo thư mục kho");
    let la = json!({"muc":[1, false, {"ten":"giả"}]});
    let day = format!("day:{BAM_1}");
    let trung = format!("trung:{BAM_2}");
    let chet = format!("chet:{BAM_CU}");
    fs::write(&kho, json!({
        "tai_khoan":[],
        "hat_giong_da_doi":[],
        "hat_giong_khong_nhan":[day, trung],
        "hat_giong_bi_tu_choi":[chet],
        "truong_la":la
    }).to_string()).expect("ghi kho cũ");
    let ch = cau_hinh_tu_map(t.path(), &[("WEB2API_TEST_CHO_PHEP_LOOPBACK", "1"), ("WEB2API_KHOA_CHINH", KHOA_CHINH_HEX), ("WEB2API_CHO_DOC_RO", "1")]);
    let app = tao_router(AppState::moi(ch).expect("AppState"));
    let hat = "rt-gia-ghi-kho";
    dat_oauth(&g, hat, &token("gia-ghi-kho", XA, 1), "rt-gia-ghi-kho-moi");
    let (st, v) = api(&app, Method::POST, "/api/modules/openaicodex/cai", Some(KHOA_QT_GIA),
        json!({"cau_hinh":{"refresh_token":{"them":[hat]}}})).await;
    assert_eq!((st, &v["ok"]), (StatusCode::OK, &json!(true)), "{v}");
    let v = kho_that(t.path());
    assert_eq!(v["truong_la"], la);
    assert_eq!(v["hat_giong_da_doi"].as_array().expect("đã đổi").len(), 1);
    assert_eq!(v["hat_giong_bi_tu_choi"], json!([chet]));
    assert_eq!(v["hat_giong_khong_nhan"], json!([day, trung]));
}

#[tokio::test(flavor = "multi_thread")]
async fn be_day_dan_lai_token_khong_bao_thanh_cong_hay_doi_lai() {
    use may_chu::be_tai_khoan::TOI_DA_MOI_LOAI;

    let (t, g) = (ThuMucTam::tao("cx_be_day"), Gia::default());
    let cong = may_chu(g.clone()).await;
    cai(t.path(), cong, &[]);
    let mf = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../modules/openaicodex/manifest.json");
    fs::copy(mf, t.path().join("modules/openaicodex/manifest.json")).expect("manifest");
    let app = app_that(t.path());
    let dan = async |rt: &str| api(&app, Method::POST, "/api/modules/openaicodex/cai", Some(KHOA_QT_GIA),
        json!({"cau_hinh":{"refresh_token":{"them":[rt]}}})).await;
    for i in 0..TOI_DA_MOI_LOAI {
        let hat = format!("rt-gia-{i}");
        let at = token(&format!("gia-{i}"), XA, 1);
        dat_oauth(&g, &hat, &at, &format!("rt-gia-moi-{i}"));
        let (st, v) = dan(&hat).await;
        assert_eq!((st, &v["ok"]), (StatusCode::OK, &json!(true)), "{v}");
    }
    let hat = "rt-gia-vuot-so";
    dat_oauth(&g, hat, &token("gia-vuot-so", XA, 1), "rt-gia-vuot-so-moi");
    let truoc = g.lam_moi.lock().expect("lock").len();
    for _ in 0..2 {
        let (st, v) = dan(hat).await;
        assert_eq!((st, &v["ok"]), (StatusCode::BAD_REQUEST, &json!(false)), "{v}");
        let loi = v["ket_qua_tung_khoa"][0]["loi"].as_str().expect("lý do");
        assert!(loi.contains("Đã đủ"), "{loi}");
        assert_eq!(kho_that(t.path())["tai_khoan"].as_array().expect("ds").len(), TOI_DA_MOI_LOAI + 1);
        assert!(kho_that(t.path()).to_string().contains("rt-gia-vuot-so-moi"));
    }
    assert_eq!(g.lam_moi.lock().expect("lock").len(), truoc + 1);
    let app = app_that(t.path());
    let (st, v) = api(&app, Method::POST, "/api/modules/openaicodex/cai", Some(KHOA_QT_GIA),
        json!({"cau_hinh":{"refresh_token":{"them":[hat]}}})).await;
    assert_eq!((st, &v["ok"]), (StatusCode::BAD_REQUEST, &json!(false)), "{v}");
    assert!(v["ket_qua_tung_khoa"][0]["loi"].as_str().expect("lý do").contains("Đã đủ"));
    assert_eq!(g.lam_moi.lock().expect("lock").len(), truoc + 1);
    assert_eq!(kho_that(t.path())["tai_khoan"].as_array().expect("ds").len(), TOI_DA_MOI_LOAI + 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn doi_token_giu_truong_la_cap_goc_cua_kho() {
    let (t, g) = (ThuMucTam::tao("cx_giu_truong_la"), Gia::default());
    let cong = may_chu(g.clone()).await;
    cai(t.path(), cong, &[]);
    let mf = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../modules/openaicodex/manifest.json");
    fs::copy(mf, t.path().join("modules/openaicodex/manifest.json")).expect("manifest");
    let kho = t.path().join("bi_mat/mo-dun/openaicodex/tai_khoan.json");
    fs::create_dir_all(kho.parent().expect("thư mục")).expect("tạo thư mục kho");
    let la = json!({"nhan":"gia","cac_muc":[1,true,null]});
    fs::write(&kho, json!({"tai_khoan":[],"hat_giong_da_doi":[],"truong_la":la}).to_string()).expect("ghi kho");
    let ch = cau_hinh_tu_map(t.path(), &[("WEB2API_TEST_CHO_PHEP_LOOPBACK", "1"), ("WEB2API_KHOA_CHINH", KHOA_CHINH_HEX), ("WEB2API_CHO_DOC_RO", "1")]);
    let app = tao_router(AppState::moi(ch).expect("AppState"));
    dat_oauth(&g, "rt-gia-giu-truong", &token("gia-moi", XA, 1), "rt-gia-moi");
    let (st, v) = api(&app, Method::POST, "/api/modules/openaicodex/cai", Some(KHOA_QT_GIA),
        json!({"cau_hinh":{"refresh_token":{"them":["rt-gia-giu-truong"]}}})).await;
    assert_eq!((st, &v["ok"]), (StatusCode::OK, &json!(true)), "{v}");
    let da_luu = kho_that(t.path());
    assert_eq!(da_luu["truong_la"], la);
    assert_eq!(da_luu["tai_khoan"].as_array().expect("ds").len(), 1);
}

#[tokio::test]
async fn chat_tu_choi_tra_refusal_cho_ca_luong_va_ban_tron() {
    let email = email_cua_bai("cx_tu_choi");
    let (t, _g, _, _) = dung("cx_tu_choi", &[(&email, XA)]).await;
    let dich_vu = Router::new().fallback(|| async {
        let mut luong = String::new();
        for sk in [
            json!({"type":"response.refusal.delta","output_index":0,"content_index":0,"delta":"Không thể"}),
            json!({"type":"response.output_item.done","output_index":0,"item":{"type":"message","content":[
                {"type":"refusal","refusal":"Không thể"},
                {"type":"refusal","refusal":" thực hiện"}
            ]}}),
            json!({"type":"response.completed","response":{}}),
        ] {
            luong.push_str(&format!("data: {sk}\n\n"));
        }
        ([("content-type", "text/event-stream")], luong)
    });
    let lang_nghe = tokio::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.expect("mở cổng");
    let cong = lang_nghe.local_addr().expect("địa chỉ").port();
    tokio::spawn(async move { axum::serve(lang_nghe, dich_vu).await });
    let tam = ThuMucTam::tao("cx_tu_choi_cau_hinh");
    cai(tam.path(), cong, &[]);
    fs::copy(tam.path().join("modules.json"), t.path().join("modules.json")).expect("đổi máy giả");
    let ch = cau_hinh_tu_map(t.path(), &[("WEB2API_TEST_CHO_PHEP_LOOPBACK", "1"),
        ("WEB2API_KHOA_CHINH", KHOA_CHINH_HEX), ("WEB2API_CHO_DOC_RO", "1")]);
    let app = tao_router(AppState::moi(ch).expect("AppState"));
    for stream in [false, true] {
        let mut yc = hoi();
        yc["stream"] = json!(stream);
        yc["response_format"] = json!({"type":"json_schema","json_schema":{"name":"mau","schema":{"type":"object"}}});
        let (st, _, b) = goi(&app, yc).await;
        assert_eq!(st, StatusCode::OK);
        let raw: &[u8] = b.as_ref();
        if stream {
            let luong = std::str::from_utf8(raw).expect("luồng");
            let mut tu_choi = String::new();
            for dong in luong.lines().filter_map(|s| s.strip_prefix("data: ")).filter(|s| *s != "[DONE]") {
                let khuc: Value = serde_json::from_str(dong).expect("khúc chat");
                let delta = &khuc["choices"][0]["delta"];
                assert!(delta["content"].is_null());
                if let Some(s) = delta["refusal"].as_str() {
                    tu_choi.push_str(s);
                }
            }
            assert_eq!(tu_choi, "Không thể thực hiện");
            assert!(luong.contains("[DONE]"));
        } else {
            let v: Value = serde_json::from_slice(raw).expect("bản trọn");
            let tin = &v["choices"][0]["message"];
            assert_eq!(tin.get("content"), Some(&Value::Null));
            assert_eq!(tin["refusal"], "Không thể thực hiện");
        }
    }
}

#[tokio::test]
async fn ollama_giu_loi_goi_da_xong_khi_codex_het_token() {
    let email = email_cua_bai("cx_ngat_goi");
    let (t, _g, _, _) = dung("cx_ngat_goi", &[(&email, XA)]).await;
    let dich_vu = Router::new().fallback(|| async {
        let mut luong = String::new();
        for sk in [
            json!({"type":"response.output_item.added","output_index":0,"item":{
                "type":"function_call","id":"fc_a","call_id":"call_a",
                "name":"doc_nhiet_do","arguments":"","status":"in_progress"
            }}),
            json!({"type":"response.function_call_arguments.delta","output_index":0,
                "item_id":"fc_a","delta":"{\"phong\":\"khach\"}"}),
            json!({"type":"response.function_call_arguments.done","output_index":0,
                "item_id":"fc_a","arguments":"{\"phong\":\"khach\"}"}),
            json!({"type":"response.output_item.done","output_index":0,"item":{
                "type":"function_call","id":"fc_a","call_id":"call_a",
                "name":"doc_nhiet_do","arguments":"{\"phong\":\"khach\"}","status":"completed"
            }}),
            json!({"type":"response.output_item.added","output_index":1,"item":{
                "type":"function_call","id":"fc_b","call_id":"call_b",
                "name":"doc_nhiet_do","arguments":"","status":"in_progress"
            }}),
            json!({"type":"response.function_call_arguments.delta","output_index":1,
                "item_id":"fc_b","delta":"{\"phong\":\"ngu\"}"}),
            json!({"type":"response.incomplete","response":{
                "status":"incomplete","incomplete_details":{"reason":"max_output_tokens"}
            }}),
        ] {
            luong.push_str(&format!("data: {sk}\n\n"));
        }
        ([("content-type", "text/event-stream")], luong)
    });
    let lang_nghe = tokio::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.expect("mở cổng");
    let cong = lang_nghe.local_addr().expect("địa chỉ").port();
    tokio::spawn(async move { axum::serve(lang_nghe, dich_vu).await });
    let tam = ThuMucTam::tao("cx_ngat_goi_cau_hinh");
    cai(tam.path(), cong, &[]);
    fs::copy(tam.path().join("modules.json"), t.path().join("modules.json")).expect("đổi máy giả");
    let ch = cau_hinh_tu_map(t.path(), &[("WEB2API_TEST_CHO_PHEP_LOOPBACK", "1"),
        ("WEB2API_KHOA_CHINH", KHOA_CHINH_HEX), ("WEB2API_CHO_DOC_RO", "1")]);
    let app = tao_router(AppState::moi(ch).expect("AppState"));
    for stream in [false, true] {
        let yc = json!({"model":hoi()["model"],"stream":stream,
            "messages":[{"role":"user","content":"Đọc nhiệt độ hai phòng"}],
            "tools":[{"type":"function","function":{"name":"doc_nhiet_do","parameters":{
                "type":"object","properties":{"phong":{"type":"string"}},"required":["phong"]
            }}}]});
        let req = Request::post("/api/chat")
            .header("authorization", format!("Bearer {KHOA_QT_GIA}"))
            .header("content-type", "application/json")
            .body(Body::from(yc.to_string())).expect("yêu cầu");
        let resp = app.clone().oneshot(req).await.expect("phản hồi");
        assert_eq!(resp.status(), StatusCode::OK);
        let ra = to_bytes(resp.into_body(), 1 << 20).await.expect("đọc phản hồi");
        let ds: Vec<Value> = serde_json::Deserializer::from_slice(&ra).into_iter()
            .collect::<Result<_, _>>().expect("JSON hoặc NDJSON");
        let goi: Vec<_> = ds.iter().filter_map(|v| v["message"].get("tool_calls")).collect();
        assert_eq!(goi.len(), 1);
        assert_eq!(goi[0], &json!([{"id":"call_a","function":{
            "index":0,"name":"doc_nhiet_do","arguments":{"phong":"khach"}
        }}]));
        let cuoi = ds.last().expect("dòng cuối");
        assert_eq!(cuoi["done"], true);
        assert_eq!(cuoi["done_reason"], "length");
    }
}

/// Codex đã có phiên và một tài khoản ChatGPT đã lưu cùng email; trả đường `/api/tai-khoan/da-luu/<id>`.
async fn dung_tk_noi_codex(nhan: &str) -> (ThuMucTam, Gia, Vec<String>, Router, String) {
    let email = email_cua_bai(nhan);
    let (t, g, at, _) = dung(nhan, &[(&email, XA)]).await;
    for id in ["openaicodex", "chatgpt-web"] {
        let nguon = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../modules/{id}/manifest.json"));
        fs::create_dir_all(t.path().join(format!("modules/{id}"))).expect("thư mục");
        fs::copy(nguon, t.path().join(format!("modules/{id}/manifest.json"))).expect("manifest");
    }
    // Kho phiên của máy giả ghi thẳng, chưa mã hoá.
    let ch = cau_hinh_tu_map(t.path(), &[("WEB2API_TEST_CHO_PHEP_LOOPBACK", "1"), ("WEB2API_KHOA_CHINH", KHOA_CHINH_HEX), ("WEB2API_CHO_DOC_RO", "1")]);
    let app = tao_router(AppState::moi(ch).expect("AppState"));
    let (st, v) = api(&app, Method::POST, "/api/tai-khoan/da-luu", Some(KHOA_QT_GIA),
        json!({"email": email, "mat_khau": "mat-khau-gia", "module_id": "chatgpt-web"})).await;
    assert_eq!(st, StatusCode::OK, "{v}");
    let duong = format!("/api/tai-khoan/da-luu/{}", v["tai_khoan"]["id"].as_str().expect("id"));
    (t, g, at, app, duong)
}

/// Xem một tài khoản đã nối mà chưa có số thì máy chủ tự đo đúng một lần; đọc thường hay không có khoá thì không hỏi ai.
#[tokio::test]
async fn xem_chi_tiet_tu_do_han_muc_mot_lan_va_chi_khi_duoc_nho() {
    let (_t, g, _, app, duong) = dung_tk_noi_codex("cx_tu_do").await;
    *g.tra_muc.lock().expect("sổ") = Some((200, json!({"plan_type":"plus","rate_limit":{
        "primary_window":{"used_percent":40,"reset_at":2000100000,"limit_window_seconds":18000},
        "secondary_window":{"used_percent":12,"reset_at":2000600000,"limit_window_seconds":604800}
    }})));
    let da_hoi = || g.hoi_muc.lock().expect("sổ").len();
    let (_, ct) = api(&app, Method::GET, &format!("{duong}/chi-tiet"), Some(KHOA_QT_GIA), Value::Null).await;
    assert_eq!(ct["han_muc"]["hoi_duoc"], true, "{ct}");
    assert_eq!((ct["han_muc"]["muc"].clone(), da_hoi()), (json!([]), 0), "đọc thường không được hỏi nhà cung cấp");
    let xem = format!("{duong}/chi-tiet?do=1");
    assert_eq!(api(&app, Method::GET, &xem, None, Value::Null).await.0, StatusCode::UNAUTHORIZED);
    assert_eq!(da_hoi(), 0, "không có khoá thì không được làm máy chủ đi hỏi");
    for _ in 0..2 {
        let (st, ct) = api(&app, Method::GET, &xem, Some(KHOA_QT_GIA), Value::Null).await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(ct["han_muc"]["muc"][0]["da_dung_pct"], json!(40.0), "{ct}");
        assert_eq!(da_hoi(), 1, "số còn mới thì không hỏi lại");
    }
}

#[tokio::test]
async fn han_muc_hien_hanh_bo_cua_so_chinh_da_hoi_nhung_giu_mau_do() {
    let (t, g, _, _, duong) = dung_tk_noi_codex("cx_qua_gio_hoi").await;
    let ch = cau_hinh_tu_map(t.path(), &[("WEB2API_TEST_CHO_PHEP_LOOPBACK", "1"), ("WEB2API_KHOA_CHINH", KHOA_CHINH_HEX), ("WEB2API_CHO_DOC_RO", "1")]);
    let state = AppState::moi(ch).expect("AppState");
    let app = tao_router(state.clone());
    *g.tra_muc.lock().expect("sổ") = Some((200, json!({"plan_type":"plus","rate_limit":{
        "primary_window":{"used_percent":100,"reset_at":1,"limit_window_seconds":18000},
        "secondary_window":{"used_percent":12,"reset_at":2000600000,"limit_window_seconds":604800}
    }})));
    let (st, ct) = api(&app, Method::GET, &format!("{duong}/chi-tiet?do=1"), Some(KHOA_QT_GIA), Value::Null).await;
    assert_eq!(st, StatusCode::OK, "{ct}");
    let muc = ct["han_muc"]["muc"].as_array().expect("danh sách hạn mức");
    assert_eq!(muc.len(), 2, "{ct}");
    assert_eq!(muc[0].get("da_dung_pct"), Some(&json!(100.0)), "{ct}");
    assert_eq!(muc[0]["reset_luc"], 1);
    assert_eq!(muc[1]["da_dung_pct"], json!(12.0), "{ct}");
    let n = state.nha_cung_cap.tat_ca().into_iter().find(|n| n.id() == "openaicodex").expect("Codex");
    let han = n.lien_ket().expect("liên kết").han_muc(&email_cua_bai("cx_qua_gio_hoi")).expect("hạn mức");
    assert_eq!(han["da_dung_pct"], json!(12.0), "{han}");
    assert_eq!(han["hoi_luc"].as_f64(), Some(2000600000.0));
}

/// Đo hỏng thì vẫn trả chi tiết; tài khoản tạm dừng thì không hỏi.
#[tokio::test]
async fn xem_chi_tiet_do_hong_van_tra_va_tam_dung_thi_khong_hoi() {
    let (_t, g, _, app, duong) = dung_tk_noi_codex("cx_tu_do_hong").await;
    *g.tra_muc.lock().expect("sổ") = Some((500, json!({})));
    for (dung, lan) in [(true, 0), (false, 1)] {
        let (st, v) = api(&app, Method::POST, &format!("{duong}/tam-dung"), Some(KHOA_QT_GIA), json!({"tam_dung": dung})).await;
        assert_eq!(st, StatusCode::OK, "{v}");
        let (st, ct) = api(&app, Method::GET, &format!("{duong}/chi-tiet?do=1"), Some(KHOA_QT_GIA), Value::Null).await;
        assert_eq!((st, ct["han_muc"]["muc"].clone()), (StatusCode::OK, json!([])));
        assert_eq!(g.hoi_muc.lock().expect("sổ").len(), lan, "tạm dừng: {dung}");
    }
}

/// Codex chạy bằng phiên nối vào tài khoản ChatGPT: lượt phải được ghi cho chính tài khoản đó (27/12/2026 không ghi cho ai).
#[tokio::test]
async fn luot_codex_ghi_vao_tai_khoan_chatgpt_da_noi() {
    let (_t, g, at, app, duong) = dung_tk_noi_codex("cx_so_luot").await;
    dat(&g, &at[0], vec![tra_chu("ổn")]);
    let (st, v) = api(&app, Method::POST, "/v1/chat/completions", Some(KHOA_QT_GIA), hoi()).await;
    assert_eq!(st, StatusCode::OK, "{v}");
    let (_, ct) = api(&app, Method::GET, &format!("{duong}/chi-tiet"), Some(KHOA_QT_GIA), Value::Null).await;
    assert_eq!((&ct["dung"]["thanh_cong"], &ct["dung"]["that_bai"]), (&json!(1), &json!(0)), "{ct}");
}
