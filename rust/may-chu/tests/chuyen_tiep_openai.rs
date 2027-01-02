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


use std::sync::atomic::AtomicUsize;

use axum::response::IntoResponse;

/// Một lượt gọi tới máy chủ giả: (khoá Bearer, thân JSON).
type Thay = Arc<Mutex<Vec<(String, Value)>>>;

/// Kịch bản máy chủ giả theo KHOÁ: mã trả về, thân, Retry-After. Khoá không có trong bảng → 200 + thân mặc định.
#[derive(Clone, Default)]
struct KichBan {
    theo_khoa: Arc<Mutex<HashMap<String, (u16, String, Option<String>)>>>,
    thay: Thay,
    models: Arc<Mutex<Vec<String>>>,
    so_models: Arc<AtomicUsize>,
}

async fn may_chu_gia(kb: KichBan) -> (u16, tokio::task::JoinHandle<()>) {
    let kb_c = kb.clone();
    let kb_m = kb.clone();
    let app = Router::new()
        .route(
            "/v1/chat/completions",
            post(move |headers: HeaderMap, Json(body): Json<Value>| {
                let kb = kb_c.clone();
                async move {
                    let khoa = headers
                        .get("authorization")
                        .and_then(|v| v.to_str().ok())
                        .and_then(|v| v.strip_prefix("Bearer "))
                        .unwrap_or("")
                        .to_string();
                    kb.thay.lock().expect("lock").push((khoa.clone(), body.clone()));
                    let (ma, than, ra) = kb
                        .theo_khoa
                        .lock()
                        .expect("lock")
                        .get(&khoa)
                        .cloned()
                        .unwrap_or((200, json!({"id":"c1","object":"chat.completion","choices":[{"index":0,"message":{"role":"assistant","content":format!("ok-{khoa}")},"finish_reason":"stop"}]}).to_string(), None));
                    let mut r = (StatusCode::from_u16(ma).expect("ma"), than).into_response();
                    r.headers_mut().insert("content-type", "application/json".parse().expect("ct"));
                    if let Some(ra) = ra {
                        r.headers_mut().insert("retry-after", ra.parse().expect("ra"));
                    }
                    r
                }
            }),
        )
        .route(
            "/v1/models",
            axum::routing::get(move || {
                let kb = kb_m.clone();
                async move {
                    kb.so_models.fetch_add(1, Ordering::SeqCst);
                    let ds: Vec<Value> = kb.models.lock().expect("lock").iter().map(|m| json!({"id": m, "object": "model"})).collect();
                    Json(json!({"object":"list","data":ds}))
                }
            }),
        );
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let cong = l.local_addr().expect("addr").port();
    (cong, tokio::spawn(async move { let _ = axum::serve(l, app).await; }))
}

fn ghi_module_grok(dir: &Path, cong: u16, khoa: &[&str]) {
    ghi_manifest_module(dir, "grok-api", "grok-api", &["chat"]);
    fs::write(
        dir.join("modules.json"),
        serde_json::to_vec_pretty(&json!({"modules":[{"id":"grok-api","cai_luc":"2026-01-01T00:00:00Z","cau_hinh_cong_khai":{"base_url":format!("http://127.0.0.1:{cong}/v1")}}]})).expect("ser"),
    ).expect("ghi");
    fs::create_dir_all(dir.join("bi_mat")).expect("bi_mat");
    fs::write(dir.join("bi_mat").join("grok-api.json"), serde_json::to_vec(&json!({"api_keys": khoa})).expect("ser")).expect("ghi bm");
}

fn app_grok(dir: &Path) -> Router {
    app_voi_cau_hinh(cau_hinh_tu_map(dir, &[("WEB2API_TEST_CHO_PHEP_LOOPBACK", "1")]))
}

fn chat_body(stream: bool) -> Value {
    json!({"model":"grok-api/grok-4","stream":stream,"messages":[{"role":"user","content":"chào"}]})
}

async fn goi_chat(app: &Router, stream: bool) -> (StatusCode, HeaderMap, Vec<u8>) {
    let resp = app.clone().oneshot(Request::builder().method(Method::POST).uri("/v1/chat/completions")
        .header("Authorization", format!("Bearer {KHOA_QT_GIA}")).header("Content-Type", "application/json")
        .body(Body::from(chat_body(stream).to_string())).expect("req")).await.expect("resp");
    let st = resp.status();
    let h = resp.headers().clone();
    let b = to_bytes(resp.into_body(), 1024 * 1024).await.expect("body").to_vec();
    (st, h, b)
}

fn khoa_da_goi(kb: &KichBan) -> Vec<String> {
    kb.thay.lock().expect("lock").iter().map(|(k, _)| k.clone()).collect()
}

#[tokio::test]
async fn test_xoay_vong_khoa_va_bo_tien_to_model() {
    let tmp = ThuMucTam::tao("xv");
    let kb = KichBan::default();
    let (cong, _h) = may_chu_gia(kb.clone()).await;
    ghi_module_grok(tmp.path(), cong, &["khoa-aaaa-0001", "khoa-bbbb-0002"]);
    let app = app_grok(tmp.path());
    for _ in 0..3 {
        let (st, _, _) = goi_chat(&app, false).await;
        assert_eq!(st, StatusCode::OK);
    }
    assert_eq!(khoa_da_goi(&kb), vec!["khoa-aaaa-0001", "khoa-bbbb-0002", "khoa-aaaa-0001"]);
    assert_eq!(kb.thay.lock().expect("lock")[0].1["model"], json!("grok-4"));
}

#[tokio::test]
async fn test_het_han_muc_429_doi_khoa_cung_luot_va_khoa_do_nghi_theo_retry_after() {
    let tmp = ThuMucTam::tao("429");
    let kb = KichBan::default();
    kb.theo_khoa.lock().expect("lock").insert("khoa-aaaa-0001".into(), (429, json!({"error":{"message":"qua tai","code":"rate_limit_exceeded"}}).to_string(), Some("120".into())));
    let (cong, _h) = may_chu_gia(kb.clone()).await;
    ghi_module_grok(tmp.path(), cong, &["khoa-aaaa-0001", "khoa-bbbb-0002"]);
    let app = app_grok(tmp.path());
    let (st, _, b) = goi_chat(&app, false).await;
    assert_eq!(st, StatusCode::OK, "{}", String::from_utf8_lossy(&b));
    assert_eq!(khoa_da_goi(&kb), vec!["khoa-aaaa-0001", "khoa-bbbb-0002"]);
    // Lượt sau: khoá a đang nghỉ nên KHÔNG bị gọi lại.
    let (st2, _, _) = goi_chat(&app, false).await;
    assert_eq!(st2, StatusCode::OK);
    assert_eq!(khoa_da_goi(&kb), vec!["khoa-aaaa-0001", "khoa-bbbb-0002", "khoa-bbbb-0002"]);
}

#[tokio::test]
async fn test_khoa_sai_401_nghi_va_doi_khoa() {
    let tmp = ThuMucTam::tao("401");
    let kb = KichBan::default();
    kb.theo_khoa.lock().expect("lock").insert("khoa-aaaa-0001".into(), (401, json!({"error":{"message":"Incorrect API key khoa-aaaa-0001"}}).to_string(), None));
    let (cong, _h) = may_chu_gia(kb.clone()).await;
    ghi_module_grok(tmp.path(), cong, &["khoa-aaaa-0001", "khoa-bbbb-0002"]);
    let app = app_grok(tmp.path());
    let (st, _, _) = goi_chat(&app, false).await;
    assert_eq!(st, StatusCode::OK);
    let (st2, _, _) = goi_chat(&app, false).await;
    assert_eq!(st2, StatusCode::OK);
    assert_eq!(khoa_da_goi(&kb), vec!["khoa-aaaa-0001", "khoa-bbbb-0002", "khoa-bbbb-0002"]);
}

#[tokio::test]
async fn test_moi_khoa_nghi_tra_429_retry_after_va_khong_lo_khoa() {
    let tmp = ThuMucTam::tao("het");
    let kb = KichBan::default();
    for k in ["khoa-aaaa-0001", "khoa-bbbb-0002"] {
        kb.theo_khoa.lock().expect("lock").insert(k.into(), (429, json!({"error":{"message":format!("het han muc {k}")}}).to_string(), Some("30".into())));
    }
    let (cong, _h) = may_chu_gia(kb.clone()).await;
    ghi_module_grok(tmp.path(), cong, &["khoa-aaaa-0001", "khoa-bbbb-0002"]);
    let app = app_grok(tmp.path());
    let _ = goi_chat(&app, false).await;
    let so_goi = khoa_da_goi(&kb).len();
    let (st, h, b) = goi_chat(&app, false).await;
    assert_eq!(st, StatusCode::TOO_MANY_REQUESTS);
    assert!(h.get("retry-after").is_some());
    let txt = String::from_utf8_lossy(&b);
    assert!(txt.contains("rate_limit"), "{txt}");
    assert!(!txt.contains("khoa-aaaa-0001") && !txt.contains("khoa-bbbb-0002"), "lộ khoá: {txt}");
    assert_eq!(khoa_da_goi(&kb).len(), so_goi, "mọi khoá đang nghỉ thì không được gọi thêm");
}

#[tokio::test]
async fn test_loi_5xx_thu_them_dung_mot_khoa_roi_tra_loi() {
    let tmp = ThuMucTam::tao("5xx");
    let kb = KichBan::default();
    for k in ["khoa-aaaa-0001", "khoa-bbbb-0002", "khoa-cccc-0003"] {
        kb.theo_khoa.lock().expect("lock").insert(k.into(), (503, json!({"error":{"message":"bao tri"}}).to_string(), None));
    }
    let (cong, _h) = may_chu_gia(kb.clone()).await;
    ghi_module_grok(tmp.path(), cong, &["khoa-aaaa-0001", "khoa-bbbb-0002", "khoa-cccc-0003"]);
    let app = app_grok(tmp.path());
    let (st, _, _) = goi_chat(&app, false).await;
    assert_eq!(st, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(khoa_da_goi(&kb).len(), 2, "5xx chỉ thử thêm đúng một khoá");
}

#[tokio::test]
async fn test_400_khoa_chua_ro_bi_coi_la_hong_khi_khoa_khac_tra_200() {
    let tmp = ThuMucTam::tao("400");
    let kb = KichBan::default();
    kb.theo_khoa.lock().expect("lock").insert("khoa-aaaa-0001".into(), (400, json!({"error":{"message":"API key not valid"}}).to_string(), None));
    let (cong, _h) = may_chu_gia(kb.clone()).await;
    ghi_module_grok(tmp.path(), cong, &["khoa-aaaa-0001", "khoa-bbbb-0002"]);
    let app = app_grok(tmp.path());
    let (st, _, _) = goi_chat(&app, false).await;
    assert_eq!(st, StatusCode::OK);
    let (st2, _, _) = goi_chat(&app, false).await;
    assert_eq!(st2, StatusCode::OK);
    assert_eq!(khoa_da_goi(&kb), vec!["khoa-aaaa-0001", "khoa-bbbb-0002", "khoa-bbbb-0002"]);
}

#[tokio::test]
async fn test_400_moi_khoa_deu_400_tra_loi_goc_va_khong_danh_dau() {
    let tmp = ThuMucTam::tao("400all");
    let kb = KichBan::default();
    for k in ["khoa-aaaa-0001", "khoa-bbbb-0002"] {
        kb.theo_khoa.lock().expect("lock").insert(k.into(), (400, json!({"error":{"message":"thân sai"}}).to_string(), None));
    }
    let (cong, _h) = may_chu_gia(kb.clone()).await;
    ghi_module_grok(tmp.path(), cong, &["khoa-aaaa-0001", "khoa-bbbb-0002"]);
    let app = app_grok(tmp.path());
    let (st, _, b) = goi_chat(&app, false).await;
    assert_eq!(st, StatusCode::BAD_REQUEST);
    assert!(String::from_utf8_lossy(&b).contains("thân sai"));
    let (st2, _, _) = goi_chat(&app, false).await;
    assert_eq!(st2, StatusCode::BAD_REQUEST);
    assert_eq!(khoa_da_goi(&kb).len(), 4, "không khoá nào bị đánh dấu nghỉ");
}

#[tokio::test]
async fn test_stream_tra_sse_nguyen_van() {
    let tmp = ThuMucTam::tao("sse");
    let kb = KichBan::default();
    let sse = "data: {\"choices\":[{\"delta\":{\"content\":\"xin\"}}]}\n\ndata: [DONE]\n\n".to_string();
    kb.theo_khoa.lock().expect("lock").insert("khoa-aaaa-0001".into(), (200, sse.clone(), None));
    let (cong, _h) = may_chu_gia(kb.clone()).await;
    ghi_module_grok(tmp.path(), cong, &["khoa-aaaa-0001"]);
    let app = app_grok(tmp.path());
    let (st, h, b) = goi_chat(&app, true).await;
    assert_eq!(st, StatusCode::OK);
    assert!(h.get("content-type").and_then(|v| v.to_str().ok()).unwrap_or("").starts_with("text/event-stream"));
    assert_eq!(String::from_utf8_lossy(&b), sse);
}

#[tokio::test]
async fn test_v1_models_lay_tu_nha_cung_cap_khong_viet_cung() {
    let tmp = ThuMucTam::tao("models");
    let kb = KichBan::default();
    *kb.models.lock().expect("lock") = vec!["grok-4".into(), "grok-4-mini".into()];
    let (cong, _h) = may_chu_gia(kb.clone()).await;
    ghi_module_grok(tmp.path(), cong, &["khoa-aaaa-0001"]);
    let app = app_grok(tmp.path());
    let mut thay_du = false;
    for _ in 0..50 {
        let (st, _, b) = {
            let resp = app.clone().oneshot(Request::builder().method(Method::GET).uri("/v1/models").header("Authorization", format!("Bearer {KHOA_QT_GIA}")).body(Body::empty()).expect("req")).await.expect("resp");
            let st = resp.status();
            let h = resp.headers().clone();
            (st, h, to_bytes(resp.into_body(), 1024 * 1024).await.expect("body").to_vec())
        };
        assert_eq!(st, StatusCode::OK);
        let txt = String::from_utf8_lossy(&b).to_string();
        if txt.contains("grok-api/grok-4-mini") && txt.contains("grok-api/grok-4\"") {
            thay_du = true;
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    assert!(thay_du, "danh sách model phải lấy từ GET /models của nhà cung cấp");
}

#[tokio::test]
async fn test_base_url_vao_mang_rieng_bi_chan_ssrf_khong_gui_khoa() {
    let tmp = ThuMucTam::tao("ssrf");
    ghi_manifest_module(tmp.path(), "grok-api", "grok-api", &["chat"]);
    fs::write(tmp.path().join("modules.json"), serde_json::to_vec(&json!({"modules":[{"id":"grok-api","cai_luc":"2026-01-01T00:00:00Z","cau_hinh_cong_khai":{"base_url":"http://169.254.169.254/v1"}}]})).expect("ser")).expect("ghi");
    fs::create_dir_all(tmp.path().join("bi_mat")).expect("bi_mat");
    fs::write(tmp.path().join("bi_mat").join("grok-api.json"), br#"{"api_keys":["khoa-aaaa-0001"]}"#).expect("ghi");
    let app = app_voi_cau_hinh(cau_hinh_tu_map(tmp.path(), &[]));
    let (st, _, b) = goi_chat(&app, false).await;
    assert_eq!(st, StatusCode::BAD_GATEWAY);
    assert!(String::from_utf8_lossy(&b).contains("ssrf_blocked"));
}

/// Đích giả gửi khúc đầu rồi CHỜ `mo` mới gửi tiếp: bên nhận nào gom trọn thân sẽ không bao giờ thấy khúc đầu.
/// `hong` = sau khi mở thì cắt ngang luồng thay vì kết thúc tử tế.
async fn may_chu_nho_giot(mo: Arc<tokio::sync::Notify>, hong: bool) -> (u16, tokio::task::JoinHandle<()>) {
    let app = Router::new().route(
        "/v1/chat/completions",
        post(move || {
            let mo = Arc::clone(&mo);
            async move {
                let luong = futures_util::stream::unfold(0_u8, move |buoc| {
                    let mo = Arc::clone(&mo);
                    async move {
                        match buoc {
                            0 => Some((Ok::<_, std::io::Error>("data: {\"n\":1}\n\n".to_string()), 1)),
                            1 => {
                                mo.notified().await;
                                if hong {
                                    Some((Err(std::io::Error::other("đứt")), 2))
                                } else {
                                    Some((Ok("data: {\"n\":2}\n\ndata: [DONE]\n\n".to_string()), 2))
                                }
                            }
                            _ => None,
                        }
                    }
                });
                ([("content-type", "text/event-stream")], Body::from_stream(luong)).into_response()
            }
        }),
    );
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let cong = l.local_addr().expect("addr").port();
    (cong, tokio::spawn(async move { let _ = axum::serve(l, app).await; }))
}

async fn mo_stream(app: &Router) -> axum::response::Response {
    let req = Request::builder().method(Method::POST).uri("/v1/chat/completions")
        .header("Authorization", format!("Bearer {KHOA_QT_GIA}")).header("Content-Type", "application/json")
        .body(Body::from(chat_body(true).to_string())).expect("req");
    tokio::time::timeout(std::time::Duration::from_secs(5), app.clone().oneshot(req))
        .await.expect("phải trả tiêu đề ngay, không chờ hết luồng").expect("resp")
}

#[tokio::test]
async fn test_stream_chuyen_tung_khuc_khong_cho_nguon_gui_xong() {
    use futures_util::StreamExt;
    let tmp = ThuMucTam::tao("sse_giot");
    let mo = Arc::new(tokio::sync::Notify::new());
    let (cong, _h) = may_chu_nho_giot(Arc::clone(&mo), false).await;
    ghi_module_grok(tmp.path(), cong, &["khoa-aaaa-0001"]);
    let resp = mo_stream(&app_grok(tmp.path())).await;
    assert_eq!(resp.status(), StatusCode::OK);
    let mut luong = resp.into_body().into_data_stream();
    let dau = tokio::time::timeout(std::time::Duration::from_secs(5), luong.next())
        .await.expect("khúc đầu phải tới khi nguồn CHƯA gửi xong").expect("có khúc").expect("khúc tốt");
    assert_eq!(dau.as_ref(), b"data: {\"n\":1}\n\n");
    mo.notify_one();
    let mut con_lai = Vec::new();
    while let Some(k) = luong.next().await {
        con_lai.extend_from_slice(&k.expect("khúc tốt"));
    }
    assert_eq!(con_lai, b"data: {\"n\":2}\n\ndata: [DONE]\n\n");
}

#[tokio::test]
async fn test_stream_dut_giua_chung_bao_loi_sse_khong_gia_vo_xong() {
    let tmp = ThuMucTam::tao("sse_dut");
    let mo = Arc::new(tokio::sync::Notify::new());
    let (cong, _h) = may_chu_nho_giot(Arc::clone(&mo), true).await;
    ghi_module_grok(tmp.path(), cong, &["khoa-aaaa-0001"]);
    let resp = mo_stream(&app_grok(tmp.path())).await;
    mo.notify_one();
    let b = tokio::time::timeout(std::time::Duration::from_secs(5), to_bytes(resp.into_body(), 1024 * 1024))
        .await.expect("không treo").expect("thân kết thúc tử tế");
    let s = String::from_utf8_lossy(&b).to_string();
    assert!(s.starts_with("data: {\"n\":1}\n\n"), "{s}");
    assert!(s.contains("\"code\":\"stream_interrupted\""), "{s}");
    assert!(!s.contains("[DONE]"), "luồng đứt không được báo là xong: {s}");
    assert!(!s.contains("khoa-aaaa-0001"));
}

fn ghi_tu_xa(dir: &Path, cong: u16) {
    fs::write(dir.join("tu_xa.json"), serde_json::to_vec(&json!({"modules":[{
        "id":"tu-xa-a","ten":"Từ xa A","tien_to":"txa","base_url":format!("http://127.0.0.1:{cong}/v1"),"bat":true
    }]})).expect("ser")).expect("ghi");
    fs::create_dir_all(dir.join("bi_mat")).expect("bi_mat");
    fs::write(dir.join("bi_mat").join("tu-xa-a.json"), br#"{"api_key":"khoa-dich-gia-0001"}"#).expect("ghi bm");
}

fn req_tu_xa() -> Request<Body> {
    Request::builder().method(Method::POST).uri("/v1/chat/completions")
        .header("Authorization", format!("Bearer {KHOA_QT_GIA}")).header("Content-Type", "application/json")
        .body(Body::from(json!({"model":"txa/chat-1","stream":true,"messages":[{"role":"user","content":"hi"}]}).to_string()))
        .expect("req")
}

#[tokio::test]
async fn test_stream_module_tu_xa_tung_khuc_va_giu_cho_dong_thoi_toi_khi_khach_ngat() {
    use futures_util::StreamExt;
    let han = std::time::Duration::from_secs(5);
    let tmp = ThuMucTam::tao("sse_tu_xa");
    let mo = Arc::new(tokio::sync::Notify::new());
    let (cong, _h) = may_chu_nho_giot(Arc::clone(&mo), false).await;
    ghi_tu_xa(tmp.path(), cong);
    let app = app_voi_cau_hinh(cau_hinh_tu_map(tmp.path(), &[
        ("WEB2API_TEST_CHO_PHEP_LOOPBACK", "1"),
        ("WEB2API_V1_DONG_THOI_TOAN_CUC", "1"),
    ]));
    let resp = tokio::time::timeout(han, app.clone().oneshot(req_tu_xa())).await.expect("tiêu đề ngay").expect("resp");
    assert_eq!(resp.status(), StatusCode::OK);
    assert!(resp.headers()["content-type"].to_str().expect("ct").starts_with("text/event-stream"));
    let mut luong = resp.into_body().into_data_stream();
    let dau = tokio::time::timeout(han, luong.next()).await.expect("khúc đầu").expect("có").expect("tốt");
    assert_eq!(dau.as_ref(), b"data: {\"n\":1}\n\n");

    // Đang nhận chữ vẫn chiếm chỗ: lượt thứ hai bị từ chối; khách ngắt thì chỗ trả lại.
    let hai = app.clone().oneshot(req_tu_xa()).await.expect("resp");
    assert_eq!(hai.status(), StatusCode::TOO_MANY_REQUESTS);
    drop(luong);
    let ba = tokio::time::timeout(han, app.oneshot(req_tu_xa())).await.expect("tiêu đề ngay").expect("resp");
    assert_eq!(ba.status(), StatusCode::OK);
}

/// `gioi_han_dong_thoi` của module từ xa: lượt quá giới hạn xếp hàng (không bị từ chối ngay), và chỉ được chạy khi
/// lượt trước trả chỗ — luồng đang chảy vẫn giữ chỗ tới khi khách ngắt.
#[tokio::test]
async fn test_module_tu_xa_qua_gioi_han_dong_thoi_thi_xep_hang_toi_khi_luong_truoc_xong() {
    use futures_util::StreamExt;
    let han = std::time::Duration::from_secs(5);
    let tmp = ThuMucTam::tao("tu_xa_hang_doi");
    let mo = Arc::new(tokio::sync::Notify::new());
    let (cong, _h) = may_chu_nho_giot(Arc::clone(&mo), false).await;
    ghi_tu_xa(tmp.path(), cong);
    let p = tmp.path().join("tu_xa.json");
    let mut v: Value = serde_json::from_slice(&fs::read(&p).expect("đọc")).expect("json");
    v["modules"][0]["gioi_han_dong_thoi"] = json!(1);
    fs::write(&p, serde_json::to_vec(&v).expect("ser")).expect("ghi");
    let app = app_voi_cau_hinh(cau_hinh_tu_map(tmp.path(), &[("WEB2API_TEST_CHO_PHEP_LOOPBACK", "1")]));

    let mot = tokio::time::timeout(han, app.clone().oneshot(req_tu_xa())).await.expect("tiêu đề ngay").expect("resp");
    assert_eq!(mot.status(), StatusCode::OK);
    let mut luong = mot.into_body().into_data_stream();
    tokio::time::timeout(han, luong.next()).await.expect("khúc đầu").expect("có").expect("tốt");

    let app2 = app.clone();
    let hai = tokio::spawn(async move { app2.oneshot(req_tu_xa()).await.expect("resp").status() });
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    assert!(!hai.is_finished(), "lượt thứ hai phải chờ trong hàng khi lượt đầu còn đang chảy");
    drop(luong);
    let ma = tokio::time::timeout(han, hai).await.expect("lượt hai chạy khi lượt đầu trả chỗ").expect("join");
    assert_eq!(ma, StatusCode::OK);
}

/// Lượt đang xếp hàng chờ một module chậm không được giữ chỗ chung của /v1: nguồn khác vẫn phải gọi được.
#[tokio::test]
async fn test_luot_xep_hang_module_tu_xa_tra_tam_cho_chung_cho_nguon_khac() {
    use futures_util::StreamExt;
    let han = std::time::Duration::from_secs(5);
    let tmp = ThuMucTam::tao("tu_xa_hang_doi_cho_chung");
    let mo = Arc::new(tokio::sync::Notify::new());
    let (cong, _h) = may_chu_nho_giot(Arc::clone(&mo), false).await;
    ghi_tu_xa(tmp.path(), cong);
    let p = tmp.path().join("tu_xa.json");
    let mut v: Value = serde_json::from_slice(&fs::read(&p).expect("đọc")).expect("json");
    v["modules"][0]["gioi_han_dong_thoi"] = json!(1);
    fs::write(&p, serde_json::to_vec(&v).expect("ser")).expect("ghi");
    let app = app_voi_cau_hinh(cau_hinh_tu_map(tmp.path(), &[
        ("WEB2API_TEST_CHO_PHEP_LOOPBACK", "1"),
        ("WEB2API_V1_DONG_THOI_TOAN_CUC", "2"),
    ]));

    let mot = tokio::time::timeout(han, app.clone().oneshot(req_tu_xa())).await.expect("tiêu đề ngay").expect("resp");
    let mut luong = mot.into_body().into_data_stream();
    tokio::time::timeout(han, luong.next()).await.expect("khúc đầu").expect("có").expect("tốt");
    let app2 = app.clone();
    let hai = tokio::spawn(async move { app2.oneshot(req_tu_xa()).await.expect("resp").status() });
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    assert!(!hai.is_finished(), "lượt hai phải đang xếp hàng");

    let khac = Request::builder().method(Method::POST).uri("/v1/chat/completions")
        .header("Authorization", format!("Bearer {KHOA_QT_GIA}")).header("Content-Type", "application/json")
        .body(Body::from(json!({"model":"nguon-khac/x","messages":[{"role":"user","content":"hi"}]}).to_string()))
        .expect("req");
    let ma = tokio::time::timeout(han, app.clone().oneshot(khac)).await.expect("không treo").expect("resp").status();
    assert_ne!(ma, StatusCode::TOO_MANY_REQUESTS, "lượt đang chờ module chậm không được chiếm chỗ chung");

    drop(luong);
    assert_eq!(tokio::time::timeout(han, hai).await.expect("lượt hai chạy").expect("join"), StatusCode::OK);
}

#[tokio::test]
async fn test_stream_module_tu_xa_loi_truoc_byte_dau_tra_dung_ma_va_che_khoa() {
    let tmp = ThuMucTam::tao("sse_tu_xa_loi");
    let kb = KichBan::default();
    let loi = json!({"error":{"message":"khoá khoa-dich-gia-0001 hết lượt","type":"rate_limit_error","code":"rate_limit_exceeded"}}).to_string();
    kb.theo_khoa.lock().expect("lock").insert("khoa-dich-gia-0001".into(), (429, loi, Some("7".into())));
    let (cong, _h) = may_chu_gia(kb).await;
    ghi_tu_xa(tmp.path(), cong);
    let (st, h, b) = doc_json(app_grok(tmp.path()).oneshot(req_tu_xa()).await.expect("resp")).await;
    assert_eq!(st, StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(h.get("retry-after").and_then(|v| v.to_str().ok()), Some("7"));
    assert!(!b.to_string().contains("khoa-dich-gia-0001"), "{b}");
}

#[tokio::test]
async fn test_stream_im_lang_chen_keep_alive_va_van_nhan_du_phan_sau() {
    use futures_util::StreamExt;
    let tmp = ThuMucTam::tao("sse_giu");
    let mo = Arc::new(tokio::sync::Notify::new());
    let (cong, _h) = may_chu_nho_giot(Arc::clone(&mo), false).await;
    ghi_module_grok(tmp.path(), cong, &["khoa-aaaa-0001"]);
    let app = app_voi_cau_hinh(cau_hinh_tu_map(tmp.path(), &[
        ("WEB2API_TEST_CHO_PHEP_LOOPBACK", "1"),
        ("WEB2API_SSE_GIU_GIAY", "0.05"),
    ]));
    let mut luong = mo_stream(&app).await.into_body().into_data_stream();
    let mut nhan = String::new();
    while !nhan.contains(": keep-alive\n\n") {
        let k = tokio::time::timeout(std::time::Duration::from_secs(5), luong.next()).await.expect("không treo");
        nhan.push_str(&String::from_utf8_lossy(&k.expect("có").expect("tốt")));
    }
    assert!(nhan.starts_with("data: {\"n\":1}\n\n: keep-alive"), "{nhan}");
    mo.notify_one();
    while let Some(k) = luong.next().await {
        nhan.push_str(&String::from_utf8_lossy(&k.expect("tốt")));
    }
    assert!(nhan.ends_with("data: {\"n\":2}\n\ndata: [DONE]\n\n"), "{nhan}");
}

#[tokio::test]
async fn test_stream_goi_cong_cu_sua_finish_reason_stop_thanh_tool_calls() {
    let tmp = ThuMucTam::tao("sse_tool");
    let kb = KichBan::default();
    let sse = concat!(
        "data: {\"choices\":[{\"index\":0,\"delta\":{\"tool_calls\":[{\"index\":0,\"id\":\"c1\",\"type\":\"function\",\"function\":{\"name\":\"f\",\"arguments\":\"{}\"}}]},\"finish_reason\":null}]}\n\n",
        "data: {\"choices\":[{\"index\":0,\"delta\":{},\"finish_reason\":\"stop\"}]}\n\n",
        "data: [DONE]\n\n"
    );
    kb.theo_khoa.lock().expect("lock").insert("khoa-aaaa-0001".into(), (200, sse.to_string(), None));
    let (cong, _h) = may_chu_gia(kb).await;
    ghi_module_grok(tmp.path(), cong, &["khoa-aaaa-0001"]);
    let (_, _, b) = goi_chat(&app_grok(tmp.path()), true).await;
    let s = String::from_utf8_lossy(&b).to_string();
    assert!(s.contains("\"finish_reason\":\"tool_calls\""), "{s}");
    assert!(!s.contains("\"finish_reason\":\"stop\""), "{s}");
    assert!(s.ends_with("data: [DONE]\n\n"));
}

#[tokio::test]
async fn test_stream_eof_truoc_done_thi_bao_stream_interrupted() {
    let tmp = ThuMucTam::tao("sse_eof");
    let kb = KichBan::default();
    let sse = "data: {\"choices\":[{\"index\":0,\"delta\":{\"content\":\"dở\"},\"finish_reason\":null}]}\n\n";
    kb.theo_khoa.lock().expect("lock").insert("khoa-aaaa-0001".into(), (200, sse.to_string(), None));
    let (cong, _h) = may_chu_gia(kb).await;
    ghi_module_grok(tmp.path(), cong, &["khoa-aaaa-0001"]);
    let (_, _, b) = goi_chat(&app_grok(tmp.path()), true).await;
    let s = String::from_utf8_lossy(&b).to_string();
    assert!(s.contains("stream_interrupted"), "{s}");
}

#[tokio::test]
async fn test_stream_done_trong_delta_hoac_duoi_do_khong_ket_thuc_luong() {
    for duoi in ["", "data: [DONE]", "data: [DONE]\r\n", "data: [DONE]\ndata: thêm\n\n"] {
        let tmp = ThuMucTam::tao("sse_done_gia");
        let kb = KichBan::default();
        let delta = "data: {\"choices\":[{\"index\":0,\"delta\":{\"content\":\"đã nhận [DONE]\"},\"finish_reason\":null}]}\n\n";
        kb.theo_khoa.lock().expect("lock").insert("khoa-aaaa-0001".into(), (200, format!("{delta}{duoi}"), None));
        let (cong, _h) = may_chu_gia(kb).await;
        ghi_module_grok(tmp.path(), cong, &["khoa-aaaa-0001"]);
        let (ma, _, b) = goi_chat(&app_grok(tmp.path()), true).await;
        assert_eq!(ma, StatusCode::OK);
        let s = String::from_utf8_lossy(&b);
        assert!(s.starts_with(delta), "{s}");
        assert_eq!(s.matches("stream_interrupted").count(), 1, "{s}");
        let cuoi = s.trim_end().rsplit("\n\n").next().expect("sự kiện cuối");
        let loi: Value = serde_json::from_str(cuoi.strip_prefix("data: ").expect("dữ liệu lỗi")).expect("JSON");
        assert_eq!(loi["error"]["code"], "stream_interrupted");
        if !duoi.ends_with("\n\n") {
            assert!(!s[delta.len()..].contains("data: [DONE]"), "{s}");
        }
    }
}

#[tokio::test]
async fn test_stream_done_tron_ven_bo_duoi_do() {
    let tmp = ThuMucTam::tao("sse_done_duoi");
    let kb = KichBan::default();
    let sse = "data: {\"n\":1}\r\n\r\ndata: [DONE]\r\n\r\ndata: dở";
    kb.theo_khoa.lock().expect("lock").insert("khoa-aaaa-0001".into(), (200, sse.into(), None));
    let (cong, _h) = may_chu_gia(kb).await;
    ghi_module_grok(tmp.path(), cong, &["khoa-aaaa-0001"]);
    let (ma, _, b) = goi_chat(&app_grok(tmp.path()), true).await;
    assert_eq!(ma, StatusCode::OK);
    let s = String::from_utf8_lossy(&b);
    assert!(s.contains("data: [DONE]"), "{s}");
    assert!(!s.contains("stream_interrupted") && !s.contains("dở"), "{s}");
}

#[tokio::test]
async fn test_stream_dong_ngay_sau_done_dau_tien() {
    let tmp = ThuMucTam::tao("sse_done_dau");
    let kb = KichBan::default();
    let dau = "data: {\"n\":1}\n\ndata: [DONE]\n\n";
    let sse = format!("{dau}data: {{\"n\":2}}\n\ndata: [DONE]\n\n");
    kb.theo_khoa.lock().expect("lock").insert("khoa-aaaa-0001".into(), (200, sse, None));
    let (cong, _h) = may_chu_gia(kb).await;
    ghi_module_grok(tmp.path(), cong, &["khoa-aaaa-0001"]);
    let (ma, _, b) = goi_chat(&app_grok(tmp.path()), true).await;
    assert_eq!(ma, StatusCode::OK);
    assert_eq!(String::from_utf8_lossy(&b), dau);
}

#[tokio::test]
async fn test_khoa_tung_chay_model_nay_404_thi_thu_khoa_ke() {
    let tmp = ThuMucTam::tao("404ke");
    let kb = KichBan::default();
    let (cong, _h) = may_chu_gia(kb.clone()).await;
    ghi_module_grok(tmp.path(), cong, &["khoa-aaaa-0001", "khoa-bbbb-0002"]);
    let app = app_grok(tmp.path());
    assert_eq!(goi_chat(&app, false).await.0, StatusCode::OK);
    assert_eq!(goi_chat(&app, false).await.0, StatusCode::OK);
    dat_khoa(&kb, "khoa-aaaa-0001", 404, json!({"error": {"message": "model not found"}}), None);
    assert_eq!(goi_chat(&app, false).await.0, StatusCode::OK);
    assert_eq!(
        khoa_da_goi(&kb),
        vec!["khoa-aaaa-0001", "khoa-bbbb-0002", "khoa-aaaa-0001", "khoa-bbbb-0002"]
    );
}

#[tokio::test]
async fn test_khoa_tung_chay_model_nay_404_khoa_ke_429_thi_giu_hen() {
    let tmp = ThuMucTam::tao("404_429");
    let kb = KichBan::default();
    let (cong, _h) = may_chu_gia(kb.clone()).await;
    ghi_module_grok(tmp.path(), cong, &["khoa-aaaa-0001", "khoa-bbbb-0002"]);
    let app = app_grok(tmp.path());
    assert_eq!(goi_chat(&app, false).await.0, StatusCode::OK);
    assert_eq!(goi_chat(&app, false).await.0, StatusCode::OK);
    dat_khoa(&kb, "khoa-aaaa-0001", 404, json!({"error": {"message": "model not found"}}), None);
    dat_khoa(&kb, "khoa-bbbb-0002", 429, json!({"error": {"message": "hết lượt"}}), Some("30"));
    let (ma, tieu_de, _) = goi_chat(&app, false).await;
    assert_eq!(ma, StatusCode::TOO_MANY_REQUESTS);
    let giay = tieu_de.get("retry-after").expect("có hẹn").to_str().expect("chuỗi").parse::<u64>().expect("số giây");
    assert!((28..=30).contains(&giay));
}

#[tokio::test]
async fn test_khoa_429_khoa_ke_404_thi_giu_hen() {
    let tmp = ThuMucTam::tao("429_404");
    let kb = KichBan::default();
    let (cong, _h) = may_chu_gia(kb.clone()).await;
    ghi_module_grok(tmp.path(), cong, &["khoa-aaaa-0001", "khoa-bbbb-0002"]);
    let app = app_grok(tmp.path());
    dat_khoa(&kb, "khoa-aaaa-0001", 429, json!({"error": {"message": "hết lượt"}}), Some("30"));
    dat_khoa(&kb, "khoa-bbbb-0002", 404, json!({"error": {"message": "model not found"}}), None);
    let (ma, tieu_de, _) = goi_chat(&app, false).await;
    assert_eq!(ma, StatusCode::TOO_MANY_REQUESTS);
    let giay = tieu_de.get("retry-after").expect("có hẹn").to_str().expect("chuỗi").parse::<u64>().expect("số giây");
    assert!((28..=30).contains(&giay));
}

#[tokio::test]
async fn test_chat_retry_after_am_dung_hen_mac_dinh() {
    let tmp = ThuMucTam::tao("chat_hen_am");
    let kb = KichBan::default();
    dat_khoa(&kb, "khoa-aaaa-0001", 429, json!({"error": {"message": "hết lượt"}}), Some("-10"));
    let (cong, _h) = may_chu_gia(kb).await;
    ghi_module_grok(tmp.path(), cong, &["khoa-aaaa-0001"]);
    let (ma, tieu_de, _) = goi_chat(&app_grok(tmp.path()), false).await;
    assert_eq!(ma, StatusCode::TOO_MANY_REQUESTS);
    let giay = tieu_de.get("retry-after").expect("có hẹn").to_str().expect("chuỗi").parse::<u64>().expect("số giây");
    assert!((58..=60).contains(&giay));
}

fn dat_khoa(kb: &KichBan, khoa: &str, ma: u16, than: Value, retry_after: Option<&str>) {
    kb.theo_khoa.lock().expect("lock").insert(khoa.into(), (ma, than.to_string(), retry_after.map(str::to_string)));
}

#[tokio::test]
async fn test_khoa_nghi_vi_400_da_doi_chieu_va_401_khong_bao_het_han_muc() {
    let tmp = ThuMucTam::tao("nghi400_401");
    let kb = KichBan::default();
    let (cong, _h) = may_chu_gia(kb.clone()).await;
    ghi_module_grok(tmp.path(), cong, &["khoa-aaaa-0001", "khoa-bbbb-0002"]);
    let app = app_grok(tmp.path());
    dat_khoa(&kb, "khoa-aaaa-0001", 400, json!({"error": {"message": "từ chối"}}), None);
    assert_eq!(goi_chat(&app, false).await.0, StatusCode::OK);
    dat_khoa(&kb, "khoa-bbbb-0002", 401, json!({"error": {"message": "từ chối"}}), None);
    assert_eq!(goi_chat(&app, false).await.0, StatusCode::UNAUTHORIZED);
    let (ma, tieu_de, b) = goi_chat(&app, false).await;
    assert_eq!(ma, StatusCode::BAD_GATEWAY);
    assert!(!tieu_de.contains_key("retry-after"));
    let loi: Value = serde_json::from_slice(&b).expect("JSON lỗi");
    assert_eq!(loi["error"]["code"], "invalid_api_key");
    assert_eq!(khoa_da_goi(&kb).len(), 3);
}

#[tokio::test]
async fn test_khoa_nghi_vi_401_khong_bao_het_han_muc() {
    let tmp = ThuMucTam::tao("nghi401");
    let kb = KichBan::default();
    dat_khoa(&kb, "khoa-aaaa-0001", 401, json!({"error": {"message": "Unauthorized"}}), None);
    let (cong, _h) = may_chu_gia(kb.clone()).await;
    ghi_module_grok(tmp.path(), cong, &["khoa-aaaa-0001"]);
    let app = app_grok(tmp.path());
    assert_eq!(goi_chat(&app, false).await.0, StatusCode::UNAUTHORIZED);
    let (ma, _, b) = goi_chat(&app, false).await;
    assert_eq!(ma, StatusCode::UNAUTHORIZED);
    let s = String::from_utf8_lossy(&b);
    assert!(!s.contains("hết hạn mức") && !s.contains("khoa-aaaa-0001"), "{s}");
    assert_eq!(khoa_da_goi(&kb).len(), 1);
}

#[tokio::test]
async fn test_403_tron_khoa_sau_tra_200_thi_khoa_truoc_moi_nghi_co_han() {
    let tmp = ThuMucTam::tao("403a");
    let kb = KichBan::default();
    dat_khoa(&kb, "khoa-aaaa-0001", 403, json!({"error": {"message": "Forbidden"}}), None);
    let (cong, _h) = may_chu_gia(kb.clone()).await;
    ghi_module_grok(tmp.path(), cong, &["khoa-aaaa-0001", "khoa-bbbb-0002"]);
    let app = app_grok(tmp.path());
    for _ in 0..3 {
        assert_eq!(goi_chat(&app, false).await.0, StatusCode::OK);
    }
    // Lượt 1: a bị 403 rồi b trả 200 ⇒ lúc đó mới cho a nghỉ; lượt 2, 3 không gọi a nữa.
    assert_eq!(khoa_da_goi(&kb), vec!["khoa-aaaa-0001", "khoa-bbbb-0002", "khoa-bbbb-0002", "khoa-bbbb-0002"]);
}

#[tokio::test]
async fn test_403_khoa_tung_chay_duoc_van_doi_khoa_ke_va_nghi_khi_khoa_sau_tra_200() {
    let tmp = ThuMucTam::tao("403b");
    let kb = KichBan::default();
    let (cong, _h) = may_chu_gia(kb.clone()).await;
    ghi_module_grok(tmp.path(), cong, &["khoa-aaaa-0001", "khoa-bbbb-0002"]);
    let app = app_grok(tmp.path());
    // Khởi động: a rồi b đều chạy được (khác trường hợp 400, khoá từng chạy được mà nay 403 vẫn phải đổi sang khoá kế).
    assert_eq!(goi_chat(&app, false).await.0, StatusCode::OK);
    assert_eq!(goi_chat(&app, false).await.0, StatusCode::OK);
    dat_khoa(&kb, "khoa-aaaa-0001", 403, json!({"error": {"message": "Forbidden"}}), None);
    for _ in 0..3 {
        assert_eq!(goi_chat(&app, false).await.0, StatusCode::OK);
    }
    assert_eq!(
        khoa_da_goi(&kb),
        vec!["khoa-aaaa-0001", "khoa-bbbb-0002", "khoa-aaaa-0001", "khoa-bbbb-0002", "khoa-bbbb-0002", "khoa-bbbb-0002"]
    );
}

#[tokio::test]
async fn test_403_moi_khoa_deu_403_tra_502_goc_va_khong_danh_dau_ai() {
    let tmp = ThuMucTam::tao("403all");
    let kb = KichBan::default();
    for k in ["khoa-aaaa-0001", "khoa-bbbb-0002"] {
        dat_khoa(&kb, k, 403, json!({"error": {"message": "Forbidden-goc"}}), None);
    }
    let (cong, _h) = may_chu_gia(kb.clone()).await;
    ghi_module_grok(tmp.path(), cong, &["khoa-aaaa-0001", "khoa-bbbb-0002"]);
    let app = app_grok(tmp.path());
    for _ in 0..2 {
        let (st, _, b) = goi_chat(&app, false).await;
        let txt = String::from_utf8_lossy(&b);
        assert_eq!(st, StatusCode::BAD_GATEWAY, "{txt}");
        assert!(txt.contains("Forbidden-goc") && txt.contains("upstream_forbidden"), "{txt}");
        assert!(!txt.contains("khoa-aaaa-0001") && !txt.contains("khoa-bbbb-0002"), "lộ khoá: {txt}");
    }
    // Không ai bị ghi: lượt 2 vẫn thử lại cả hai khoá (trước đây lượt 2 trả 429 «mọi khoá đang nghỉ» mà không gọi).
    assert_eq!(khoa_da_goi(&kb).len(), 4);
}

#[tokio::test]
async fn test_403_roi_khoa_sau_429_thi_khoa_403_khong_bi_ghi_va_giu_retry_after() {
    let tmp = ThuMucTam::tao("403r");
    let kb = KichBan::default();
    dat_khoa(&kb, "khoa-aaaa-0001", 403, json!({"error": {"message": "Forbidden"}}), None);
    dat_khoa(&kb, "khoa-bbbb-0002", 429, json!({"error": {"message": "het"}}), Some("30"));
    let (cong, _h) = may_chu_gia(kb.clone()).await;
    ghi_module_grok(tmp.path(), cong, &["khoa-aaaa-0001", "khoa-bbbb-0002"]);
    let app = app_grok(tmp.path());
    let (st, h, _) = goi_chat(&app, false).await;
    assert_eq!(st, StatusCode::TOO_MANY_REQUESTS);
    assert!(h.get("retry-after").is_some(), "403 không được làm mất Retry-After của khoá 429");
    let _ = goi_chat(&app, false).await;
    // b (429) nghỉ; a chưa có bằng chứng nên lượt 2 vẫn được thử lại.
    assert_eq!(khoa_da_goi(&kb), vec!["khoa-aaaa-0001", "khoa-bbbb-0002", "khoa-aaaa-0001"]);
}

#[tokio::test]
async fn test_429_roi_khoa_sau_403_thi_van_tra_429_kem_retry_after() {
    let tmp = ThuMucTam::tao("429r403");
    let kb = KichBan::default();
    dat_khoa(&kb, "khoa-aaaa-0001", 429, json!({"error": {"message": "het"}}), Some("30"));
    dat_khoa(&kb, "khoa-bbbb-0002", 403, json!({"error": {"message": "Forbidden"}}), None);
    let (cong, _h) = may_chu_gia(kb.clone()).await;
    ghi_module_grok(tmp.path(), cong, &["khoa-aaaa-0001", "khoa-bbbb-0002"]);
    let app = app_grok(tmp.path());
    // 403 trơn đến SAU lỗi hết hạn mức của khoá a: không được ghi đè lời của a (mất Retry-After, hoặc đổi thành 502).
    let (st, h, b) = goi_chat(&app, false).await;
    assert_eq!(st, StatusCode::TOO_MANY_REQUESTS, "{}", String::from_utf8_lossy(&b));
    assert!(h.get("retry-after").is_some());
}
