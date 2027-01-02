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


use axum::response::IntoResponse;

/// Một lượt tới máy chủ giả: (đường, khoá Bearer, X-Proxy-Token, thân JSON).
type Thay = Arc<Mutex<Vec<(String, String, Option<String>, Value)>>>;

#[derive(Clone, Default)]
struct KichBan {
    /// (đường kết thúc bằng, khoá) → (mã, thân)
    theo: Arc<Mutex<HashMap<(String, String), (u16, String)>>>,
    thay: Thay,
}

async fn may_chu_gia(kb: KichBan) -> (u16, tokio::task::JoinHandle<()>) {
    let app = Router::new().fallback(axum::routing::any(move |uri: axum::http::Uri, headers: HeaderMap, body: Body| {
        let kb = kb.clone();
        async move {
            let raw = to_bytes(body, 1024 * 1024).await.expect("body");
            let j: Value = serde_json::from_slice(&raw).unwrap_or(Value::Null);
            let khoa = headers.get("authorization").and_then(|v| v.to_str().ok()).and_then(|v| v.strip_prefix("Bearer ")).unwrap_or("").to_string();
            let proxy = headers.get("x-proxy-token").and_then(|v| v.to_str().ok()).map(str::to_string);
            let duong = uri.path().to_string();
            kb.thay.lock().expect("lock").push((duong.clone(), khoa.clone(), proxy, j));
            let kich = kb.theo.lock().expect("lock").iter().find(|((d, k), _)| duong.ends_with(d.as_str()) && *k == khoa).map(|(_, v)| v.clone());
            let (ma, than) = kich.unwrap_or((200, json!({"created":1,"data":[{"b64_json":"QUJD"}],"choices":[{"index":0,"message":{"role":"assistant","content":"ok"},"finish_reason":"stop"}]}).to_string()));
            let mut r = (StatusCode::from_u16(ma).expect("ma"), than).into_response();
            r.headers_mut().insert("content-type", "application/json".parse().expect("ct"));
            r
        }
    }));
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let cong = l.local_addr().expect("addr").port();
    (cong, tokio::spawn(async move { let _ = axum::serve(l, app).await; }))
}

fn ghi_module_gemini(dir: &Path, base: &str, khoa: &[&str], proxy_token: Option<&str>) {
    ghi_manifest_module(dir, "gemini-api", "gemini-api", &["chat", "anh", "video"]);
    fs::write(
        dir.join("modules.json"),
        serde_json::to_vec_pretty(&json!({"modules":[{"id":"gemini-api","cai_luc":"2026-01-01T00:00:00Z","cau_hinh_cong_khai":{"base_url":base}}]})).expect("ser"),
    ).expect("ghi");
    fs::create_dir_all(dir.join("bi_mat")).expect("bi_mat");
    let mut bm = json!({"api_keys": khoa});
    if let Some(t) = proxy_token {
        bm["proxy_token"] = json!(t);
    }
    fs::write(dir.join("bi_mat").join("gemini-api.json"), serde_json::to_vec(&bm).expect("ser")).expect("ghi bm");
}

fn app_g(dir: &Path) -> Router {
    app_voi_cau_hinh(cau_hinh_tu_map(dir, &[("WEB2API_TEST_CHO_PHEP_LOOPBACK", "1")]))
}

async fn post_g(app: &Router, uri: &str, body: Value) -> (StatusCode, HeaderMap, Vec<u8>) {
    let resp = app.clone().oneshot(Request::builder().method(Method::POST).uri(uri)
        .header("Authorization", format!("Bearer {KHOA_QT_GIA}")).header("Content-Type", "application/json")
        .body(Body::from(body.to_string())).expect("req")).await.expect("resp");
    let st = resp.status();
    let h = resp.headers().clone();
    (st, h, to_bytes(resp.into_body(), 1024 * 1024).await.expect("body").to_vec())
}

fn lan_goi(kb: &KichBan) -> Vec<(String, String)> {
    // Bỏ lời gọi nền lấy danh sách model: không thuộc việc đang kiểm.
    kb.thay.lock().expect("lock").iter().filter(|(d, _, _, _)| !d.ends_with("/models")).map(|(d, k, _, _)| (d.clone(), k.clone())).collect()
}

#[tokio::test]
async fn test_chat_di_duong_v1beta_openai_bo_models_va_gui_proxy_token() {
    let tmp = ThuMucTam::tao("g_chat");
    let kb = KichBan::default();
    let (cong, _h) = may_chu_gia(kb.clone()).await;
    // base_url chỉ là gốc proxy: phải tự thêm /v1beta/openai
    ghi_module_gemini(tmp.path(), &format!("http://127.0.0.1:{cong}"), &["khoa-aaaa-0001"], Some("proxy-bi-mat-1"));
    let app = app_g(tmp.path());
    let (st, _, b) = post_g(&app, "/v1/chat/completions", json!({"model":"gemini-api/models/gemini-2.5-flash","messages":[{"role":"user","content":"chào"}]})).await;
    assert_eq!(st, StatusCode::OK, "{}", String::from_utf8_lossy(&b));
    let t: Vec<_> = kb.thay.lock().expect("lock").iter().filter(|x| !x.0.ends_with("/models")).cloned().collect();
    assert_eq!(t[0].0, "/v1beta/openai/chat/completions");
    assert_eq!(t[0].2.as_deref(), Some("proxy-bi-mat-1"));
    assert_eq!(t[0].3["model"], json!("gemini-2.5-flash"));
}

#[tokio::test]
async fn test_anh_di_duong_images_generations_va_khoa_bi_tu_choi_chi_nghi_rieng_anh() {
    let tmp = ThuMucTam::tao("g_anh");
    let kb = KichBan::default();
    kb.theo.lock().expect("lock").insert(("/images/generations".into(), "khoa-aaaa-0001".into()), (403, json!({"error":{"message":"Imagen is not available on the free tier"}}).to_string()));
    let (cong, _h) = may_chu_gia(kb.clone()).await;
    ghi_module_gemini(tmp.path(), &format!("http://127.0.0.1:{cong}/v1beta/openai"), &["khoa-aaaa-0001", "khoa-bbbb-0002"], None);
    let app = app_g(tmp.path());
    let (st, _, b) = post_g(&app, "/v1/images/generations", json!({"model":"gemini-api/imagen-4.0-generate-001","prompt":"mèo","n":1})).await;
    assert_eq!(st, StatusCode::OK, "{}", String::from_utf8_lossy(&b));
    assert!(String::from_utf8_lossy(&b).contains("b64_json"));
    assert_eq!(lan_goi(&kb), vec![
        ("/v1beta/openai/images/generations".to_string(), "khoa-aaaa-0001".to_string()),
        ("/v1beta/openai/images/generations".to_string(), "khoa-bbbb-0002".to_string()),
    ]);
    // Lượt ảnh sau: khoá a nghỉ riêng việc ảnh → chỉ gọi khoá b.
    let (st2, _, _) = post_g(&app, "/v1/images/generations", json!({"model":"gemini-api/imagen-4.0-generate-001","prompt":"chó"})).await;
    assert_eq!(st2, StatusCode::OK);
    let l = lan_goi(&kb);
    assert_eq!(l.len(), 3);
    assert_eq!(l[2].1, "khoa-bbbb-0002");
    // Nhưng khoá a vẫn dùng được cho CHAT (nghỉ theo khả năng, không theo khoá).
    let mut thay_a = false;
    for _ in 0..4 {
        let (st3, _, _) = post_g(&app, "/v1/chat/completions", json!({"model":"gemini-api/gemini-2.5-flash","messages":[{"role":"user","content":"x"}]})).await;
        assert_eq!(st3, StatusCode::OK);
    }
    for (d, k) in lan_goi(&kb) {
        if d.ends_with("/chat/completions") && k == "khoa-aaaa-0001" {
            thay_a = true;
        }
    }
    assert!(thay_a, "khoá bị từ chối ảnh vẫn phải dùng được cho chat");
}

#[tokio::test]
async fn test_chan_vung_tra_loi_ngay_khong_thu_khoa_khac_va_them_goi_y_proxy() {
    let tmp = ThuMucTam::tao("g_vung");
    let kb = KichBan::default();
    for k in ["khoa-aaaa-0001", "khoa-bbbb-0002"] {
        kb.theo.lock().expect("lock").insert(("/chat/completions".into(), k.into()), (400, json!({"error":{"message":"User location is not supported for the API use."}}).to_string()));
    }
    let (cong, _h) = may_chu_gia(kb.clone()).await;
    ghi_module_gemini(tmp.path(), &format!("http://127.0.0.1:{cong}"), &["khoa-aaaa-0001", "khoa-bbbb-0002"], None);
    let app = app_g(tmp.path());
    let (st, _, b) = post_g(&app, "/v1/chat/completions", json!({"model":"gemini-api/gemini-2.5-flash","messages":[{"role":"user","content":"x"}]})).await;
    assert_eq!(st, StatusCode::BAD_REQUEST);
    let txt = String::from_utf8_lossy(&b);
    assert!(txt.contains("proxy"), "thiếu gợi ý proxy: {txt}");
    assert_eq!(lan_goi(&kb).len(), 1, "chặn vùng là lỗi của máy chủ, không thử khoá khác");
}

#[tokio::test]
async fn test_moi_khoa_403_tron_o_anh_tra_502_goc_va_khong_khoa_nao_bi_ghi_nghi() {
    let tmp = ThuMucTam::tao("g_het");
    let kb = KichBan::default();
    for k in ["khoa-aaaa-0001", "khoa-bbbb-0002"] {
        kb.theo.lock().expect("lock").insert(("/images/generations".into(), k.into()), (403, json!({"error":{"message":"not available"}}).to_string()));
    }
    let (cong, _h) = may_chu_gia(kb.clone()).await;
    ghi_module_gemini(tmp.path(), &format!("http://127.0.0.1:{cong}"), &["khoa-aaaa-0001", "khoa-bbbb-0002"], None);
    let app = app_g(tmp.path());
    let (st, _, b) = post_g(&app, "/v1/images/generations", json!({"model":"gemini-api/imagen-4.0-generate-001","prompt":"mèo"})).await;
    // 403 trơn ở mọi khoá: có thể IP máy chủ bị chặn chứ chưa chắc khoá hỏng ⇒ 502 nói rõ, không đổ 403 cho khách.
    assert_eq!(st, StatusCode::BAD_GATEWAY, "{}", String::from_utf8_lossy(&b));
    assert!(String::from_utf8_lossy(&b).contains("upstream_forbidden"));
    assert_eq!(lan_goi(&kb).len(), 2);
    let (st2, _, b2) = post_g(&app, "/v1/images/generations", json!({"model":"gemini-api/imagen-4.0-generate-001","prompt":"mèo"})).await;
    assert_eq!(st2, StatusCode::BAD_GATEWAY);
    // Không khoá nào bị ghi nghỉ (trước đây lượt 2 không gọi thêm vì cả hai bị coi là hỏng 24 giờ).
    assert_eq!(lan_goi(&kb).len(), 4, "mọi khoá cùng 403 thì chưa ai có bằng chứng hỏng, lượt sau thử lại");
    let txt = format!("{}{}", String::from_utf8_lossy(&b), String::from_utf8_lossy(&b2));
    assert!(!txt.contains("khoa-aaaa-0001") && !txt.contains("khoa-bbbb-0002"), "lộ khoá: {txt}");
}

#[tokio::test]
async fn test_anh_403_tron_khoa_sau_dat_thi_khoa_truoc_moi_nghi_rieng_viec_anh() {
    let tmp = ThuMucTam::tao("g_403_ghi");
    let kb = KichBan::default();
    kb.theo.lock().expect("lock").insert(("/images/generations".into(), "khoa-aaaa-0001".into()), (403, json!({"error":{"message":"Forbidden"}}).to_string()));
    let (cong, _h) = may_chu_gia(kb.clone()).await;
    ghi_module_gemini(tmp.path(), &format!("http://127.0.0.1:{cong}"), &["khoa-aaaa-0001", "khoa-bbbb-0002"], None);
    let app = app_g(tmp.path());
    for _ in 0..3 {
        let (st, _, b) = post_g(&app, "/v1/images/generations", json!({"model":"gemini-api/imagen-4.0-generate-001","prompt":"mèo"})).await;
        assert_eq!(st, StatusCode::OK, "{}", String::from_utf8_lossy(&b));
    }
    // Xoay vòng đưa khoá a lên đầu ở lượt 1 và lượt 3: lượt 1 a bị 403 rồi b đạt ⇒ a nghỉ có hạn nên lượt 3 không gọi a nữa.
    let l: Vec<String> = lan_goi(&kb).into_iter().map(|(_, k)| k).collect();
    assert_eq!(l, ["khoa-aaaa-0001", "khoa-bbbb-0002", "khoa-bbbb-0002", "khoa-bbbb-0002"]);
}

#[tokio::test]
async fn test_anh_403_roi_khoa_sau_429_thi_khoa_403_khong_bi_ghi_nghi() {
    let tmp = ThuMucTam::tao("g_403_429");
    let kb = KichBan::default();
    kb.theo.lock().expect("lock").insert(("/images/generations".into(), "khoa-aaaa-0001".into()), (403, json!({"error":{"message":"Forbidden"}}).to_string()));
    kb.theo.lock().expect("lock").insert(("/images/generations".into(), "khoa-bbbb-0002".into()), (429, json!({"error":{"message":"het"}}).to_string()));
    let (cong, _h) = may_chu_gia(kb.clone()).await;
    ghi_module_gemini(tmp.path(), &format!("http://127.0.0.1:{cong}"), &["khoa-aaaa-0001", "khoa-bbbb-0002"], None);
    let app = app_g(tmp.path());
    let anh = || json!({"model":"gemini-api/imagen-4.0-generate-001","prompt":"mèo"});
    let (st, _, _) = post_g(&app, "/v1/images/generations", anh()).await;
    assert_eq!(st, StatusCode::TOO_MANY_REQUESTS);
    let (st2, _, b2) = post_g(&app, "/v1/images/generations", anh()).await;
    assert_eq!(st2, StatusCode::BAD_GATEWAY, "{}", String::from_utf8_lossy(&b2));
    // b (429) nghỉ; a chưa có bằng chứng nên lượt 2 vẫn được thử lại (trước đây a bị cho nghỉ 24 giờ ngay lượt 1).
    let l: Vec<String> = lan_goi(&kb).into_iter().map(|(_, k)| k).collect();
    assert_eq!(l, ["khoa-aaaa-0001", "khoa-bbbb-0002", "khoa-aaaa-0001"]);
}

#[tokio::test]
async fn test_anh_429_roi_khoa_sau_403_thi_van_tra_429() {
    let tmp = ThuMucTam::tao("g_429_403");
    let kb = KichBan::default();
    kb.theo.lock().expect("lock").insert(("/images/generations".into(), "khoa-aaaa-0001".into()), (429, json!({"error":{"message":"het"}}).to_string()));
    kb.theo.lock().expect("lock").insert(("/images/generations".into(), "khoa-bbbb-0002".into()), (403, json!({"error":{"message":"Forbidden"}}).to_string()));
    let (cong, _h) = may_chu_gia(kb.clone()).await;
    ghi_module_gemini(tmp.path(), &format!("http://127.0.0.1:{cong}"), &["khoa-aaaa-0001", "khoa-bbbb-0002"], None);
    let app = app_g(tmp.path());
    // 403 trơn đến SAU lỗi hết hạn mức: không được ghi đè lời của khoá đầu.
    let (st, _, b) = post_g(&app, "/v1/images/generations", json!({"model":"gemini-api/imagen-4.0-generate-001","prompt":"mèo"})).await;
    assert_eq!(st, StatusCode::TOO_MANY_REQUESTS, "{}", String::from_utf8_lossy(&b));
}

/// Máy Google giả cho Veo: ghi (phương thức, đường, query, khoá ở `x-goog-api-key`).
type VetVeo = Arc<Mutex<Vec<(String, String, String, String)>>>;

const MP4_GIA: &[u8] = b"\0\0\0\x18ftypmp42\0\0\0\0mp42isom-video-gia";

async fn may_veo_gia(vet: VetVeo) -> u16 {
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let cong = l.local_addr().expect("addr").port();
    // Máy thứ hai (khác máy của base_url) cho chặng chuyển hướng: khoá phải bị bỏ khi sang đây.
    let l2 = tokio::net::TcpListener::bind("127.0.0.2:0").await.expect("bind 2");
    let cong2 = l2.local_addr().expect("addr 2").port();
    let hoi = Arc::new(AtomicU64::new(0));
    let app = Router::new().fallback(axum::routing::any(move |m: Method, uri: axum::http::Uri, h: HeaderMap| {
        let (vet, hoi) = (vet.clone(), hoi.clone());
        async move {
            let khoa = h.get("x-goog-api-key").and_then(|v| v.to_str().ok()).unwrap_or("").to_string();
            let duong = uri.path().to_string();
            vet.lock().expect("lock").push((m.to_string(), duong.clone(), uri.query().unwrap_or("").to_string(), khoa.clone()));
            let j = |ma: u16, v: Value| (StatusCode::from_u16(ma).expect("ma"), [("content-type", "application/json")], v.to_string()).into_response();
            match (duong.as_str(), khoa.as_str()) {
                ("/v1beta/models/veo-gia:predictLongRunning", "khoa-aaaa-0001") => {
                    j(429, json!({"error": {"code": 429, "message": "Quota exceeded, limit: 0", "status": "RESOURCE_EXHAUSTED"}}))
                }
                ("/v1beta/models/veo-gia:predictLongRunning", "khoa-bbbb-0002") => j(200, json!({"name": "models/veo-gia/operations/op-1"})),
                ("/v1beta/models/veo-gia/operations/op-1", "khoa-bbbb-0002") => {
                    if hoi.fetch_add(1, Ordering::SeqCst) == 0 {
                        j(200, json!({"name": "models/veo-gia/operations/op-1"}))
                    } else {
                        let uri = format!("http://127.0.0.1:{cong}/v1beta/files/v1:download?alt=media");
                        j(200, json!({"done": true, "response": {"generateVideoResponse": {"generatedSamples": [{"video": {"uri": uri}}]}}}))
                    }
                }
                // Cùng máy với base_url → có khoá; chuyển hướng sang máy khác thì khoá phải bị bỏ.
                ("/v1beta/files/v1:download", "khoa-bbbb-0002") => {
                    (StatusCode::FOUND, [("location", format!("http://127.0.0.2:{cong2}/cdn/v1.mp4"))]).into_response()
                }
                ("/cdn/v1.mp4", "") => (StatusCode::OK, [("content-type", "video/mp4")], MP4_GIA.to_vec()).into_response(),
                ("/v1beta/openai/models", _) => j(200, json!({"data": [{"id": "models/gemini-2.5-flash"}]})),
                ("/v1beta/models", k) if !k.is_empty() => j(200, json!({"models": [
                    {"name": "models/gemini-2.5-flash", "supportedGenerationMethods": ["generateContent"]},
                    {"name": "models/veo-gia", "supportedGenerationMethods": ["predictLongRunning"]},
                ]})),
                _ => j(404, json!({"error": {"message": "không có"}})),
            }
        }
    }));
    let app2 = app.clone();
    tokio::spawn(async move { let _ = axum::serve(l, app).await; });
    tokio::spawn(async move { let _ = axum::serve(l2, app2).await; });
    cong
}

async fn lay_g(app: &Router, uri: &str) -> (StatusCode, Vec<u8>) {
    let resp = app.clone().oneshot(Request::builder().method(Method::GET).uri(uri)
        .header("Authorization", format!("Bearer {KHOA_QT_GIA}")).body(Body::empty()).expect("req")).await.expect("resp");
    let st = resp.status();
    (st, to_bytes(resp.into_body(), 1024 * 1024).await.expect("body").to_vec())
}

#[tokio::test(flavor = "multi_thread")]
async fn test_veo_xoay_khoa_hoi_thao_tac_va_tai_bo_khoa_khi_sang_may_khac() {
    let tmp = ThuMucTam::tao("g_veo");
    let vet = VetVeo::default();
    let cong = may_veo_gia(vet.clone()).await;
    ghi_module_gemini(tmp.path(), &format!("http://127.0.0.1:{cong}"), &["khoa-aaaa-0001", "khoa-bbbb-0002"], None);
    let app = app_g(tmp.path());
    let (st, _, b) = post_g(&app, "/v1/videos", json!({"model": "gemini-api/veo-gia", "prompt": "mèo chạy", "seconds": "8", "size": "1280x720"})).await;
    assert_eq!(st, StatusCode::OK, "{}", String::from_utf8_lossy(&b));
    let id = serde_json::from_slice::<Value>(&b).expect("json")["id"].as_str().expect("id").to_string();
    let mut v = Value::Null;
    for _ in 0..120 {
        let (_, b) = lay_g(&app, &format!("/v1/videos/{id}")).await;
        v = serde_json::from_slice(&b).expect("json");
        if v["status"] != "in_progress" {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(250)).await;
    }
    assert_eq!(v["status"], "completed", "{v} — các lượt gọi: {:?}", vet.lock().expect("lock"));
    assert_eq!(lay_g(&app, &format!("/v1/videos/{id}/content")).await, (StatusCode::OK, MP4_GIA.to_vec()));
    let ds = vet.lock().expect("lock").clone();
    let goi: Vec<(&str, &str)> = ds.iter().filter(|x| !x.1.ends_with("/models")).map(|x| (x.1.as_str(), x.3.as_str())).collect();
    assert_eq!(goi, vec![
        ("/v1beta/models/veo-gia:predictLongRunning", "khoa-aaaa-0001"),
        ("/v1beta/models/veo-gia:predictLongRunning", "khoa-bbbb-0002"),
        ("/v1beta/models/veo-gia/operations/op-1", "khoa-bbbb-0002"),
        ("/v1beta/models/veo-gia/operations/op-1", "khoa-bbbb-0002"),
        ("/v1beta/files/v1:download", "khoa-bbbb-0002"),
        ("/cdn/v1.mp4", ""),
    ]);
    assert!(ds.iter().all(|x| !x.2.contains("khoa-")), "khoá không bao giờ vào URL: {ds:?}");
    // Danh sách model: model Veo (chỉ có ở API gốc) hiện với khả năng «video», model chat giữ nguyên.
    // Danh sách nạp ở nền: hỏi lại tới khi có.
    let mut m = Value::Null;
    for _ in 0..40 {
        let (st, b) = lay_g(&app, "/v1/models").await;
        assert_eq!(st, StatusCode::OK);
        m = serde_json::from_slice(&b).expect("json");
        if m.to_string().contains("gemini-api/veo-gia") {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(250)).await;
    }
    let tim = |id: &str| m["data"].as_array().and_then(|a| a.iter().find(|x| x["id"] == id).cloned()).unwrap_or(Value::Null);
    assert!(tim("gemini-api/veo-gia").to_string().contains("video"), "{m}");
    assert!(!tim("gemini-api/gemini-2.5-flash").to_string().contains("video"), "{m}");
}

#[tokio::test(flavor = "multi_thread")]
async fn test_veo_trang_thai_json_dut_thi_hoi_lai() {
    let tmp = ThuMucTam::tao("g_veo_json_dut");
    let hoi = Arc::new(AtomicU64::new(0));
    let hoi2 = hoi.clone();
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let cong = l.local_addr().expect("addr").port();
    let app_gia = Router::new().fallback(axum::routing::any(move |uri: axum::http::Uri| {
        let hoi = hoi2.clone();
        async move {
            let duong = uri.path().to_string();
            let j = |ma: u16, v: Value| {
                (StatusCode::from_u16(ma).expect("ma"), [("content-type", "application/json")], v.to_string()).into_response()
            };
            match duong.as_str() {
                "/v1beta/models/veo-gia:predictLongRunning" => {
                    j(200, json!({"name": "models/veo-gia/operations/op-1"}))
                }
                "/v1beta/models/veo-gia/operations/op-1" => {
                    if hoi.fetch_add(1, Ordering::SeqCst) == 0 {
                        // Thân JSON bị đứt giữa chừng: phải hỏi lại, không báo hỏng ngay.
                        (StatusCode::OK, [("content-type", "application/json")], "{\"done\":").into_response()
                    } else {
                        let uri = format!("http://127.0.0.1:{cong}/v1beta/files/v1:download?alt=media");
                        j(200, json!({"done": true, "response": {"generateVideoResponse": {"generatedSamples": [{"video": {"uri": uri}}]}}}))
                    }
                }
                "/v1beta/files/v1:download" => {
                    (StatusCode::OK, [("content-type", "video/mp4")], MP4_GIA.to_vec()).into_response()
                }
                "/v1beta/openai/models" => j(200, json!({"data": [{"id": "models/gemini-2.5-flash"}]})),
                "/v1beta/models" => j(200, json!({"models": [
                    {"name": "models/veo-gia", "supportedGenerationMethods": ["predictLongRunning"]},
                ]})),
                _ => j(404, json!({"error": {"message": "không có"}})),
            }
        }
    }));
    tokio::spawn(async move { let _ = axum::serve(l, app_gia).await; });
    ghi_module_gemini(tmp.path(), &format!("http://127.0.0.1:{cong}"), &["khoa-aaaa-0001"], None);
    let app = app_g(tmp.path());
    let (st, _, b) = post_g(&app, "/v1/videos", json!({"model": "gemini-api/veo-gia", "prompt": "mèo chạy"})).await;
    assert_eq!(st, StatusCode::OK, "{}", String::from_utf8_lossy(&b));
    let id = serde_json::from_slice::<Value>(&b).expect("json")["id"].as_str().expect("id").to_string();
    let mut v = Value::Null;
    for _ in 0..120 {
        let (_, b) = lay_g(&app, &format!("/v1/videos/{id}")).await;
        v = serde_json::from_slice(&b).expect("json");
        if v["status"] != "in_progress" {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(250)).await;
    }
    assert_eq!(v["status"], "completed", "{v}");
    assert!(hoi.load(Ordering::SeqCst) >= 2, "phải hỏi lại sau JSON đứt");
    assert_eq!(lay_g(&app, &format!("/v1/videos/{id}/content")).await, (StatusCode::OK, MP4_GIA.to_vec()));
}

async fn kiem_veo_tu_choi_truoc_khi_goi_google(mut than: Value) {
    let tmp = ThuMucTam::tao("g_veo_tu_choi");
    let vet = VetVeo::default();
    let cong = may_veo_gia(vet.clone()).await;
    ghi_module_gemini(tmp.path(), &format!("http://127.0.0.1:{cong}"), &["khoa-bbbb-0002"], None);
    let app = app_g(tmp.path());
    than["model"] = json!("gemini-api/veo-gia");
    than["prompt"] = json!("mây");
    let (st, _, b) = post_g(&app, "/v1/videos", than).await;
    if st == StatusCode::OK {
        let j: Value = serde_json::from_slice(&b).unwrap();
        let id = j["id"].as_str().unwrap();
        let mut viec = Value::Null;
        for _ in 0..40 {
            let (_, b) = lay_g(&app, &format!("/v1/videos/{id}")).await;
            viec = serde_json::from_slice(&b).unwrap();
            if viec["status"] != "in_progress" {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
        assert_eq!(viec["status"], "failed");
    } else {
        assert_eq!(st, StatusCode::BAD_REQUEST);
        let j: Value = serde_json::from_slice(&b).unwrap();
        assert_eq!(j["error"]["code"], "invalid_video_request");
    }
    assert!(!vet.lock().unwrap().iter().any(|x| x.1.ends_with(":predictLongRunning")));
}

#[tokio::test]
async fn test_veo_khong_tao_nhieu_mau_cho_mot_tep() {
    kiem_veo_tu_choi_truoc_khi_goi_google(json!({"sample_count": 2})).await;
}

#[tokio::test]
async fn test_veo_khong_tu_doi_video_vuong_thanh_ngang() {
    kiem_veo_tu_choi_truoc_khi_goi_google(json!({"aspect_ratio": "1:1"})).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn test_veo_tai_qua_tien_to_proxy_giu_query() {
    let tmp = ThuMucTam::tao("g_veo_proxy");
    let l = tokio::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
    let cong = l.local_addr().unwrap().port();
    let may = Router::new().fallback(axum::routing::any(|uri: axum::http::Uri, h: HeaderMap| async move {
        match uri.path() {
            "/gemini/v1beta/openai/models" => Json(json!({"data": []})).into_response(),
            "/gemini/v1beta/models" => Json(json!({"models": [
                {"name": "models/veo-gia", "supportedGenerationMethods": ["predictLongRunning"]}
            ]})).into_response(),
            "/gemini/v1beta/models/veo-gia:predictLongRunning" => {
                Json(json!({"name": "models/veo-gia/operations/op-gia"})).into_response()
            }
            "/gemini/v1beta/models/veo-gia/operations/op-gia" => {
                Json(json!({"done": true, "response": {"generateVideoResponse": {"generatedSamples": [
                    {"video": {"uri": "https://generativelanguage.googleapis.com/v1beta/files/mau:download?alt=media"}}
                ]}}})).into_response()
            }
            "/gemini/v1beta/files/mau:download"
                if uri.query() == Some("alt=media") && h.contains_key("x-goog-api-key") =>
            {
                (StatusCode::OK, [("content-type", "video/mp4")], MP4_GIA.to_vec()).into_response()
            }
            _ => StatusCode::NOT_FOUND.into_response(),
        }
    }));
    tokio::spawn(async move { let _ = axum::serve(l, may).await; });
    ghi_module_gemini(tmp.path(), &format!("http://127.0.0.1:{cong}/gemini/v1beta/openai"), &["khoa-bbbb-0002"], None);
    let app = app_g(tmp.path());
    let (st, _, b) = post_g(&app, "/v1/videos", json!({"model": "gemini-api/veo-gia", "prompt": "mây"})).await;
    assert_eq!(st, StatusCode::OK);
    let j: Value = serde_json::from_slice(&b).unwrap();
    let id = j["id"].as_str().unwrap();
    let mut viec = Value::Null;
    for _ in 0..40 {
        let (_, b) = lay_g(&app, &format!("/v1/videos/{id}")).await;
        viec = serde_json::from_slice(&b).unwrap();
        if viec["status"] != "in_progress" {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    assert_eq!(viec["status"], "completed");
    assert_eq!(lay_g(&app, &format!("/v1/videos/{id}/content")).await, (StatusCode::OK, MP4_GIA.to_vec()));
}

#[tokio::test(flavor = "multi_thread")]
async fn test_veo_hoi_lai_khi_dut_than_phan_hoi() {
    use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};

    let tmp = ThuMucTam::tao("g_veo_dut_than");
    let l = tokio::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
    let goc = format!("http://{}", l.local_addr().unwrap());
    let uri = format!("{goc}/v1beta/files/mau");
    let so_hoi = Arc::new(AtomicU64::new(0));
    let dem = so_hoi.clone();
    let may = tokio::spawn(async move {
        while let Ok((mut ket_noi, _)) = l.accept().await {
            let dem = dem.clone();
            let uri = uri.clone();
            tokio::spawn(async move {
                let mut doc = BufReader::new(&mut ket_noi);
                let mut dong = String::new();
                if doc.read_line(&mut dong).await.unwrap() == 0 {
                    return;
                }
                let duong = dong.split_whitespace().nth(1).unwrap().to_owned();
                let mut dai = 0_usize;
                loop {
                    dong.clear();
                    if doc.read_line(&mut dong).await.unwrap() == 0 || dong == "\r\n" {
                        break;
                    }
                    if let Some((ten, gia_tri)) = dong.split_once(':')
                        && ten.eq_ignore_ascii_case("content-length")
                    {
                        dai = gia_tri.trim().parse().unwrap();
                    }
                }
                doc.read_exact(&mut vec![0_u8; dai]).await.unwrap();
                let than = if duong.ends_with(":predictLongRunning") {
                    json!({"name": "models/veo-gia/operations/op-1"}).to_string().into_bytes()
                } else if duong.ends_with("/operations/op-1") {
                    if dem.fetch_add(1, Ordering::SeqCst) == 0 {
                        // Gửi đủ tiêu đề nhưng đóng kết nối trước khi đủ thân.
                        ket_noi.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 100\r\nConnection: close\r\n\r\n{").await.unwrap();
                        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
                        return;
                    }
                    json!({"done": true, "response": {"generateVideoResponse": {
                        "generatedSamples": [{"video": {"uri": uri}}]
                    }}}).to_string().into_bytes()
                } else if duong.ends_with("/files/mau") {
                    MP4_GIA.to_vec()
                } else {
                    json!({"data": [], "models": [
                        {"name": "models/veo-gia", "supportedGenerationMethods": ["predictLongRunning"]}
                    ]}).to_string().into_bytes()
                };
                let dau = format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", than.len());
                ket_noi.write_all(dau.as_bytes()).await.unwrap();
                ket_noi.write_all(&than).await.unwrap();
            });
        }
    });
    ghi_module_gemini(tmp.path(), &goc, &["khoa-aaaa-0001"], None);
    let app = app_g(tmp.path());
    let (st, _, b) = post_g(&app, "/v1/videos", json!({"model": "gemini-api/veo-gia", "prompt": "mây"})).await;
    assert_eq!(st, StatusCode::OK);
    let id = serde_json::from_slice::<Value>(&b).unwrap()["id"].as_str().unwrap().to_owned();
    let mut v = Value::Null;
    for _ in 0..120 {
        let (_, b) = lay_g(&app, &format!("/v1/videos/{id}")).await;
        v = serde_json::from_slice(&b).unwrap();
        if v["status"] != "in_progress" {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(250)).await;
    }
    may.abort();
    assert_eq!(v["status"], "completed");
    assert_eq!(so_hoi.load(Ordering::SeqCst), 2);
    assert_eq!(lay_g(&app, &format!("/v1/videos/{id}/content")).await, (StatusCode::OK, MP4_GIA.to_vec()));
}
