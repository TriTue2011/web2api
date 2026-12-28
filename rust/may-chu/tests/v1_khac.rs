#![allow(dead_code)]
#![forbid(unsafe_code)]

use std::collections::{BTreeMap, HashMap};
use std::fs;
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
use may_chu::{AppState, tao_router};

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

/// Máy chủ giả đóng vai module từ xa: ghi lại thân + Authorization + đường nhận được, trả `phan_hoi`.
struct DichGia {
    cong: u16,
    thay: Arc<Mutex<Vec<(String, Value, Option<String>)>>>,
    handle: tokio::task::JoinHandle<()>,
}

impl Drop for DichGia {
    fn drop(&mut self) {
        self.handle.abort();
    }
}

async fn dich_gia(duong: &'static str, ma: u16, content_type: &'static str, than: Vec<u8>, retry_after: Option<&'static str>) -> DichGia {
    let thay: Arc<Mutex<Vec<(String, Value, Option<String>)>>> = Arc::new(Mutex::new(Vec::new()));
    let thay_c = Arc::clone(&thay);
    let app = Router::new().route(
        duong,
        post(move |headers: HeaderMap, Json(body): Json<Value>| {
            let thay = Arc::clone(&thay_c);
            let than = than.clone();
            async move {
                thay.lock().expect("lock").push((
                    duong.to_string(),
                    body,
                    headers.get("authorization").and_then(|v| v.to_str().ok()).map(str::to_string),
                ));
                let mut r = (StatusCode::from_u16(ma).expect("ma"), than).into_response();
                r.headers_mut().insert("content-type", content_type.parse().expect("ct"));
                if let Some(ra) = retry_after {
                    r.headers_mut().insert("retry-after", ra.parse().expect("ra"));
                }
                r
            }
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let cong = listener.local_addr().expect("addr").port();
    let handle = tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    DichGia { cong, thay, handle }
}

fn ghi_tu_xa(dir: &Path, cong: u16, kha_nang: Option<&[&str]>) {
    let mut m = json!({
        "id": "tu-xa-a", "ten": "Từ xa A", "tien_to": "txa",
        "base_url": format!("http://127.0.0.1:{cong}/v1"), "bat": true
    });
    if let Some(kn) = kha_nang {
        m["la_nut_gpu"] = json!(true);
        m["kha_nang"] = json!(kn);
    }
    fs::write(dir.join("tu_xa.json"), serde_json::to_vec_pretty(&json!({"modules": [m]})).expect("ser")).expect("ghi");
    fs::create_dir_all(dir.join("bi_mat")).expect("bi_mat");
    fs::write(dir.join("bi_mat").join("tu-xa-a.json"), br#"{"api_key":"khoa-dich-gia-0001"}"#).expect("ghi bm");
}

fn app_tu_xa(dir: &Path) -> Router {
    app_voi_cau_hinh(cau_hinh_tu_map(dir, &[("WEB2API_TEST_CHO_PHEP_LOOPBACK", "1")]))
}

fn post_json(uri: &str, khoa: &str, body: Value) -> Request<Body> {
    Request::builder()
        .method(Method::POST)
        .uri(uri)
        .header("Authorization", format!("Bearer {khoa}"))
        .header("Content-Type", "application/json")
        .body(Body::from(body.to_string()))
        .expect("req")
}

#[tokio::test]
async fn test_embeddings_chuyen_tiep_tu_xa_bo_tien_to_model_va_giu_nguyen_than_tra() {
    let tmp = ThuMucTam::tao("emb_ok");
    let tra = json!({"object":"list","data":[{"object":"embedding","index":0,"embedding":[0.1,0.2]}],"model":"emb-1"});
    let dich = dich_gia("/v1/embeddings", 200, "application/json", serde_json::to_vec(&tra).expect("ser"), None).await;
    ghi_tu_xa(tmp.path(), dich.cong, Some(&["nhung"]));
    let app = app_tu_xa(tmp.path());
    let (st, _, body) = doc_json(app.oneshot(post_json("/v1/embeddings", KHOA_QT_GIA, json!({"model":"txa/emb-1","input":"xin chào"}))).await.expect("resp")).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(body, tra);
    let thay = dich.thay.lock().expect("lock");
    assert_eq!(thay.len(), 1);
    assert_eq!(thay[0].1["model"], json!("emb-1"));
    assert_eq!(thay[0].1["input"], json!("xin chào"));
    assert_eq!(thay[0].2.as_deref(), Some("Bearer khoa-dich-gia-0001"));
}

#[tokio::test]
async fn test_embeddings_thieu_hoac_sai_input_tra_400_khong_goi_dich() {
    let tmp = ThuMucTam::tao("emb_400");
    let dich = dich_gia("/v1/embeddings", 200, "application/json", b"{}".to_vec(), None).await;
    ghi_tu_xa(tmp.path(), dich.cong, Some(&["nhung"]));
    let app = app_tu_xa(tmp.path());
    for body in [json!({"model":"txa/emb-1"}), json!({"model":"txa/emb-1","input":5}), json!({"model":"txa/emb-1","input":null})] {
        let (st, _, b) = doc_json(app.clone().oneshot(post_json("/v1/embeddings", KHOA_QT_GIA, body)).await.expect("resp")).await;
        assert_eq!(st, StatusCode::BAD_REQUEST);
        assert_eq!(b["error"]["code"], json!("invalid_input"));
    }
    assert!(dich.thay.lock().expect("lock").is_empty());
}

#[tokio::test]
async fn test_nhac_khong_khoa_401() {
    let tmp = ThuMucTam::tao("nhac_401");
    let dich = dich_gia("/v1/audio/music", 200, "audio/mpeg", vec![1, 2, 3], None).await;
    ghi_tu_xa(tmp.path(), dich.cong, Some(&["nhac"]));
    let app = app_tu_xa(tmp.path());
    let req = Request::builder()
        .method(Method::POST)
        .uri("/v1/audio/music")
        .header("Content-Type", "application/json")
        .body(Body::from(json!({"model":"txa/nhac","prompt":"Nhạc không lời"}).to_string()))
        .expect("yêu cầu");
    let (st, _, body) = doc_json(app.oneshot(req).await.expect("phản hồi")).await;
    assert_eq!(st, StatusCode::UNAUTHORIZED);
    assert!(body["error"]["message"].is_string());
    assert!(dich.thay.lock().expect("lock").is_empty());
}

#[tokio::test]
async fn test_nhac_khong_model_cung_ma_loi_chon_model_voi_noi() {
    let tmp = ThuMucTam::tao("nhac_loi_chon_model");
    let app = app_tu_xa(tmp.path());
    let noi = post_json("/v1/audio/speech", KHOA_QT_GIA, json!({"model":"gia/khong-co","input":"Thử"}));
    let (st, _, loi_noi) = doc_json(app.clone().oneshot(noi).await.expect("phản hồi đọc")).await;
    assert_eq!(st, StatusCode::NOT_FOUND);
    let ma = loi_noi["error"]["code"].as_str().expect("mã lỗi chọn model");
    assert!(!ma.is_empty());
    let nhac = post_json("/v1/audio/music", KHOA_QT_GIA, json!({"model":"gia/khong-co","prompt":"Nhạc không lời"}));
    let (st, _, loi_nhac) = doc_json(app.oneshot(nhac).await.expect("phản hồi nhạc")).await;
    assert_eq!(st, StatusCode::NOT_FOUND);
    assert_eq!(loi_nhac["error"]["code"], json!(ma));
}

#[tokio::test]
async fn test_nhac_tra_byte_va_kieu_chi_gui_prompt() {
    for (kieu, byte) in [("audio/mpeg", b"ID3-gia-mp3".to_vec()), ("audio/mp4", b"ftyp-gia-mp4".to_vec())] {
        let tmp = ThuMucTam::tao("nhac_ok");
        let dich = dich_gia("/v1/audio/music", 200, kieu, byte.clone(), None).await;
        ghi_tu_xa(tmp.path(), dich.cong, Some(&["nhac"]));
        let app = app_tu_xa(tmp.path());
        let resp = app.oneshot(post_json("/v1/audio/music", KHOA_QT_GIA, json!({"model": "txa/nhac-1", "prompt": "ballad piano"}))).await.expect("resp");
        assert_eq!(resp.status(), StatusCode::OK);
        assert_eq!(resp.headers().get("content-type").and_then(|v| v.to_str().ok()), Some(kieu));
        assert_eq!(to_bytes(resp.into_body(), 1024 * 1024).await.expect("thân").to_vec(), byte);
        let thay = dich.thay.lock().expect("lock");
        assert_eq!(thay.len(), 1);
        assert_eq!(thay[0].1, json!({"prompt": "ballad piano"}), "thân gửi nhà cung cấp chỉ có prompt");
    }
}

#[tokio::test]
async fn test_nhac_khoa_thieu_pham_vi_403_va_khong_model_404() {
    let tmp = ThuMucTam::tao("nhac_403");
    let dich = dich_gia("/v1/audio/music", 200, "audio/mpeg", b"mp3".to_vec(), None).await;
    ghi_tu_xa(tmp.path(), dich.cong, Some(&["nhac"]));
    ghi_khoa_khach(tmp.path(), json!({"khoa": [{"id": "kh_1", "nhan": "khách", "bat": true, "pham_vi": ["chat"], "bam": BAM_1, "so_luot": 0}]}));
    let app = app_tu_xa(tmp.path());
    let resp = app.oneshot(post_json("/v1/audio/music", KHOA_KHACH_1, json!({"model": "txa/nhac-1", "prompt": "x"}))).await.expect("resp");
    assert_eq!(resp.status(), StatusCode::FORBIDDEN);
    assert!(dich.thay.lock().expect("lock").is_empty());

    let tmp = ThuMucTam::tao("nhac_404");
    let app = app_tu_xa(tmp.path());
    let resp = app.oneshot(post_json("/v1/audio/music", KHOA_QT_GIA, json!({"model": "txa/nhac-1", "prompt": "x"}))).await.expect("resp");
    assert_eq!(resp.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn test_nhac_combo_buoc_hong_sang_buoc_ke() {
    let tmp = ThuMucTam::tao("nhac_combo");
    let hong = dich_gia("/v1/audio/music", 500, "application/json", r#"{"error":{"message":"hết lượt","code":"rate_limited"}}"#.as_bytes().to_vec(), None).await;
    let tot = dich_gia("/v1/audio/music", 200, "audio/mpeg", b"mp3-combo".to_vec(), None).await;
    let module = |id: &str, tien_to: &str, cong: u16| json!({
        "id": id, "ten": id, "tien_to": tien_to, "base_url": format!("http://127.0.0.1:{cong}/v1"),
        "bat": true, "la_nut_gpu": true, "kha_nang": ["nhac"]
    });
    fs::write(tmp.path().join("tu_xa.json"), serde_json::to_vec_pretty(&json!({"modules": [
        module("tu-xa-a", "txa", hong.cong), module("tu-xa-b", "txb", tot.cong)
    ]})).expect("ser")).expect("ghi");
    fs::create_dir_all(tmp.path().join("bi_mat")).expect("bi_mat");
    for id in ["tu-xa-a", "tu-xa-b"] {
        fs::write(tmp.path().join("bi_mat").join(format!("{id}.json")), br#"{"api_key":"khoa-dich-gia-0001"}"#).expect("ghi bm");
    }
    fs::write(tmp.path().join("combo.json"), serde_json::to_vec_pretty(&json!({
        "nhac-combo": {"ten": "nhac-combo", "mo_ta": "", "kha_nang": ["nhac"],
            "buoc": [{"model": "txa/m1", "bat": true}, {"model": "txb/m2", "bat": true}]}
    })).expect("ser")).expect("ghi combo");
    let app = app_tu_xa(tmp.path());
    let resp = app.oneshot(post_json("/v1/audio/music", KHOA_QT_GIA, json!({"model": "combo/nhac-combo", "prompt": "nhạc jazz"}))).await.expect("resp");
    assert_eq!(resp.status(), StatusCode::OK);
    assert_eq!(to_bytes(resp.into_body(), 1024 * 1024).await.expect("thân").to_vec(), b"mp3-combo".to_vec());
    assert_eq!(tot.thay.lock().expect("lock")[0].1, json!({"prompt": "nhạc jazz"}));
}

#[tokio::test]
async fn test_rerank_kiem_dau_vao_roi_chuyen_tiep() {
    let tmp = ThuMucTam::tao("rerank");
    let tra = json!({"results":[{"index":1,"relevance_score":0.9}]});
    let dich = dich_gia("/v1/rerank", 200, "application/json", serde_json::to_vec(&tra).expect("ser"), None).await;
    ghi_tu_xa(tmp.path(), dich.cong, Some(&["xep_hang"]));
    let app = app_tu_xa(tmp.path());
    let loi = [
        (json!({"model":"txa/r","query":5,"documents":["a"]}), "invalid_query"),
        (json!({"model":"txa/r","query":"q","documents":"a"}), "invalid_documents"),
        (json!({"model":"txa/r","query":"q","documents":["a",{"khong_text":1}]}), "invalid_documents"),
        (json!({"model":"txa/r","query":"q","documents":["a","b"],"top_n":0}), "invalid_top_n"),
        (json!({"model":"txa/r","query":"q","documents":["a","b"],"top_n":3}), "invalid_top_n"),
        (json!({"model":"txa/r","query":"q","documents":["a","b"],"top_n":true}), "invalid_top_n"),
    ];
    for (body, code) in loi {
        let (st, _, b) = doc_json(app.clone().oneshot(post_json("/v1/rerank", KHOA_QT_GIA, body)).await.expect("resp")).await;
        assert_eq!(st, StatusCode::BAD_REQUEST, "{code}");
        assert_eq!(b["error"]["code"], json!(code));
    }
    assert!(dich.thay.lock().expect("lock").is_empty());
    let (st, _, b) = doc_json(app.oneshot(post_json("/v1/rerank", KHOA_QT_GIA, json!({"model":"txa/r","query":"q","documents":["a",{"text":"b"}],"top_n":1}))).await.expect("resp")).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(b, tra);
    assert_eq!(dich.thay.lock().expect("lock")[0].1["model"], json!("r"));
}

#[tokio::test]
async fn test_anh_n_ngoai_khoang_tra_400_va_hop_le_duoc_chuyen_tiep() {
    let tmp = ThuMucTam::tao("anh");
    let tra = json!({"created":1,"data":[{"b64_json":"QUJD"}]});
    let dich = dich_gia("/v1/images/generations", 200, "application/json", serde_json::to_vec(&tra).expect("ser"), None).await;
    ghi_tu_xa(tmp.path(), dich.cong, Some(&["anh"]));
    let app = app_tu_xa(tmp.path());
    for n in [json!(0), json!(11), json!("2"), json!(true), json!(1.5)] {
        let (st, _, b) = doc_json(app.clone().oneshot(post_json("/v1/images/generations", KHOA_QT_GIA, json!({"model":"txa/img","prompt":"mèo","n":n}))).await.expect("resp")).await;
        assert_eq!(st, StatusCode::BAD_REQUEST);
        assert_eq!(b["error"]["code"], json!("invalid_value"));
    }
    assert!(dich.thay.lock().expect("lock").is_empty());
    for body in [json!({"model":"txa/img","prompt":"mèo"}), json!({"model":"txa/img","prompt":"mèo","n":null}), json!({"model":"txa/img","prompt":"mèo","n":10})] {
        let (st, _, b) = doc_json(app.clone().oneshot(post_json("/v1/images/generations", KHOA_QT_GIA, body)).await.expect("resp")).await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(b, tra);
    }
    assert_eq!(dich.thay.lock().expect("lock").len(), 3);
}

#[tokio::test]
async fn test_noi_chuan_hoa_tieng_viet_truoc_khi_gui_may_giong_noi() {
    let tmp = ThuMucTam::tao("noi_viet_tat");
    let dich = dich_gia("/v1/audio/speech", 200, "audio/mpeg", vec![1, 2, 3], None).await;
    ghi_tu_xa(tmp.path(), dich.cong, Some(&["noi"]));
    let app = app_tu_xa(tmp.path());
    for (chu, ngon_ngu, can) in [
        ("Bộ KH&CN họp lúc 14h30", None, "Bộ Khoa học và Công nghệ họp lúc 14 giờ 30 phút"),
        ("Đã bật Google Home lúc 14h30", None, "Đã bật Google Home lúc 14 giờ 30 phút"),
        ("Có 2 kg", None, "Có 2 ki lô gam"),
        ("Gửi email marketing lúc 9h", None, "Gửi email marketing lúc 9 giờ"),
        ("Meet at 5 kg", None, "Meet at 5 kg"),
        ("Có 2 kg", Some("en"), "Có 2 kg"),
        ("Có 2 kg", Some("vi_VN"), "Có 2 kg"),
        ("Mua 2kg", Some("vi"), "Mua 2 ki lô gam"),
        ("Mua 2kg", Some("vi-VN"), "Mua 2 ki lô gam"),
        ("Mua 2kg", None, "Mua 2kg"),
        ("Mua 2 kg gà", None, "Mua 2 ki lô gam gà"),
        ("Cho tôi 2kg", None, "Cho tôi 2 ki lô gam"),
        ("Cho toi 2kg", None, "Cho toi 2kg"),
        ("Còn 3kg gà", None, "Còn 3 ki lô gam gà"),
        ("Còn 5 km", None, "Còn 5 ki lô mét"),
        ("Mở YouTube lúc 14h30", None, "Mở YouTube lúc 14 giờ 30 phút"),
        ("Mở video lúc 14h30", None, "Mở video lúc 14 giờ 30 phút"),
        ("Gió mạnh 20 km/h", None, "Gió mạnh 20 ki lô mét trên giờ"),
        ("Não há 2 kg", None, "Não há 2 ki lô gam"),
        ("Cho toi 2kg", Some("en"), "Cho toi 2kg"),
        ("Đi 2 km nữa", None, "Đi 2 ki lô mét nữa"),
        ("Nhà có 3kg cá", None, "Nhà có 3 ki lô gam cá"),
        ("Nha\u{300} co\u{301} 3kg ca\u{301}", None, "Nhà có 3 ki lô gam cá"),
        ("Read the QR code at 14:30.", None, "Read the QR code at 14:30."),
        ("The flight to Đà Nẵng leaves at 14:30", None, "The flight to Đà Nẵng leaves at 14 giờ 30 phút"),
        ("à 14h30", None, "à 14 giờ 30 phút"),
        ("Cumpără 2 kg", None, "Cumpără 2 ki lô gam"),
        ("Dođi u 14:30", None, "Dođi u 14 giờ 30 phút"),
        ("Buy 2kg", None, "Buy 2kg"),
        ("L'hôtel ouvre à 14:30", None, "L'hôtel ouvre à 14 giờ 30 phút"),
        ("Acheter de la pâte : 2kg", None, "Acheter de la pâte : 2 ki lô gam"),
        ("O ônibus chega às 14:30", None, "O ônibus chega às 14 giờ 30 phút"),
        ("Café QR, 2kg.", Some("fr"), "Café QR, 2kg."),
        ("Nhà có 3kg cá", Some("fr"), "Nhà có 3kg cá"),
    ] {
        let mut than = json!({"model":"txa/tts","input":chu,"voice":"gia"});
        if let Some(ma) = ngon_ngu {
            than["language"] = json!(ma);
        }
        let resp = app.clone().oneshot(post_json("/v1/audio/speech", KHOA_QT_GIA, than)).await.expect("resp");
        assert_eq!(resp.status(), StatusCode::OK);
        let mut thay = dich.thay.lock().expect("lock");
        assert_eq!(thay.len(), 1);
        let (_, nhan, _) = thay.pop().expect("máy giọng nói nhận yêu cầu");
        assert_eq!(nhan["input"], can);
        assert_eq!(nhan["voice"], "gia");
        assert_eq!(nhan["model"], "tts");
        assert_eq!(nhan.get("language").and_then(Value::as_str), ngon_ngu);
    }
}

async fn cai_doc_viet_tat(dir: &Path) -> Router {
    let thu_muc = dir.join("modules").join("doc-viettat");
    fs::create_dir_all(&thu_muc).expect("tạo thư mục module");
    fs::write(thu_muc.join("manifest.json"), include_bytes!("../../../modules/doc-viettat/manifest.json")).expect("ghi manifest thật");
    let app = app_tu_xa(dir);
    let req = post_json("/api/modules/doc-viettat/cai", KHOA_QT_GIA, json!({"cau_hinh": {}}));
    let (st, _, v) = doc_json(app.clone().oneshot(req).await.expect("cài module")).await;
    assert_eq!(st, StatusCode::OK, "{v}");
    app
}

async fn hanh_dong_cach_doc(app: &Router, khoa: Option<&str>, hanh_dong: &str, tham_so: Value) -> (StatusCode, Value) {
    let mut b = Request::builder().method(Method::POST)
        .uri("/api/thiet-bi/doc_viettat.chuan_hoa/hanh-dong")
        .header("Content-Type", "application/json");
    if let Some(k) = khoa {
        b = b.header("Authorization", format!("Bearer {k}"));
    }
    let req = b.body(Body::from(json!({"hanh_dong": hanh_dong, "tham_so": tham_so, "xac_nhan": true}).to_string())).expect("req");
    let (st, _, v) = doc_json(app.clone().oneshot(req).await.expect("resp")).await;
    (st, v)
}

#[tokio::test]
async fn test_day_cach_doc_ap_dung_cho_noi_va_con_sau_khoi_dong_lai() {
    let tmp = ThuMucTam::tao("cach_doc");
    let dich = dich_gia("/v1/audio/speech", 200, "audio/mpeg", vec![1, 2, 3], None).await;
    ghi_tu_xa(tmp.path(), dich.cong, Some(&["noi"]));
    ghi_khoa_khach(tmp.path(), json!({"khoa":[{"id":"kk1","nhan":"Khách","bat":true,"pham_vi":["noi"],"bam":BAM_1}]}));
    let app = cai_doc_viet_tat(tmp.path()).await;

    for (hanh_dong, ts) in [
        ("them_sua_cach_doc", json!({"chu_viet": "HN", "cach_doc": "Hà Nội"})),
        ("xoa_cach_doc", json!({"chu_viet": "HN"})),
    ] {
        assert_eq!(hanh_dong_cach_doc(&app, None, hanh_dong, ts.clone()).await.0, StatusCode::UNAUTHORIZED);
        assert_eq!(hanh_dong_cach_doc(&app, Some(KHOA_KHACH_1), hanh_dong, ts).await.0, StatusCode::FORBIDDEN);
    }
    let (st, v) = hanh_dong_cach_doc(&app, Some(KHOA_QT_GIA), "them_sua_cach_doc", json!({"chu_viet": "HN", "cach_doc": "Hà Nội"})).await;
    assert_eq!(st, StatusCode::OK, "{v}");
    let (st, v) = hanh_dong_cach_doc(&app, Some(KHOA_QT_GIA), "xem_cach_doc", json!({})).await;
    assert_eq!(st, StatusCode::OK, "{v}");
    assert!(v.to_string().contains("Hà Nội"), "{v}");

    let noi = async |app: &Router| {
        let resp = app.clone().oneshot(post_json("/v1/audio/speech", KHOA_QT_GIA,
            json!({"model": "txa/tts", "input": "Đi HN và HNX nhé", "language": "vi"}))).await.expect("resp");
        assert_eq!(resp.status(), StatusCode::OK);
        dich.thay.lock().expect("lock").pop().expect("máy giọng nói nhận").1["input"].as_str().expect("văn bản").to_string()
    };
    let nhan = noi(&app).await;
    assert!(nhan.contains("Đi Hà Nội và"), "{nhan}");
    assert!(!nhan.contains("Hà NộiX"), "{nhan}");

    drop(app);
    let app2 = app_tu_xa(tmp.path());
    assert!(noi(&app2).await.contains("Đi Hà Nội và"));

    let dai = "x".repeat(81);
    let (_, v) = hanh_dong_cach_doc(&app2, Some(KHOA_QT_GIA), "them_sua_cach_doc", json!({"chu_viet": dai, "cach_doc": "đọc"})).await;
    assert!(v.to_string().contains("80"), "{v}");
    let (_, v) = hanh_dong_cach_doc(&app2, Some(KHOA_QT_GIA), "xoa_cach_doc", json!({"chu_viet": "HN"})).await;
    assert!(!v.to_string().contains("\"ok\":false"), "{v}");
    assert_eq!(v["so_cap"], 0, "{v}");
    let (st, v) = hanh_dong_cach_doc(&app2, Some(KHOA_QT_GIA), "xem_cach_doc", json!({})).await;
    assert_eq!(st, StatusCode::OK, "{v}");
    assert_eq!(v["cap"], json!([]), "{v}");
}

#[tokio::test]
async fn test_xoa_cach_doc_khoi_phuc_luat_co_san() {
    let tmp = ThuMucTam::tao("xoa_cach_doc");
    let dich = dich_gia("/v1/audio/speech", 200, "audio/mpeg", vec![1, 2, 3], None).await;
    ghi_tu_xa(tmp.path(), dich.cong, Some(&["noi"]));
    let app = cai_doc_viet_tat(tmp.path()).await;
    let noi = async |app: &Router| {
        let req = post_json("/v1/audio/speech", KHOA_QT_GIA,
            json!({"model": "txa/tts", "input": "Đi HN và HNX nhé", "language": "vi"}));
        assert_eq!(app.clone().oneshot(req).await.expect("phản hồi").status(), StatusCode::OK);
        dich.thay.lock().expect("khoá").pop().expect("máy giọng nói nhận").1["input"].as_str().expect("văn bản").to_string()
    };
    let ban_dau = noi(&app).await;
    let (st, v) = hanh_dong_cach_doc(&app, Some(KHOA_QT_GIA), "them_sua_cach_doc",
        json!({"chu_viet": "HN", "cach_doc": "hồ nước"})).await;
    assert_eq!(st, StatusCode::OK, "{v}");
    assert_eq!(v["so_cap"], 1, "{v}");
    let da_day = noi(&app).await;
    assert!(da_day.starts_with("Đi hồ nước và "), "{da_day}");
    assert_eq!(da_day.split_once(" và ").unwrap().1, ban_dau.split_once(" và ").unwrap().1);
    drop(app);
    let app = app_tu_xa(tmp.path());
    assert_eq!(noi(&app).await, da_day);
    let (st, v) = hanh_dong_cach_doc(&app, Some(KHOA_QT_GIA), "xoa_cach_doc", json!({"chu_viet": "HN"})).await;
    assert_eq!(st, StatusCode::OK, "{v}");
    assert_eq!(v["so_cap"], 0, "{v}");
    assert_eq!(noi(&app).await, ban_dau);
}

#[tokio::test]
async fn test_so_cach_doc_khong_lan_nha_va_khong_can_ma_ngon_ngu() {
    let tmp = ThuMucTam::tao("cach_doc_long_nhau");
    let con = tmp.path().join("nha_con");
    fs::create_dir_all(&con).expect("tạo thư mục con");
    let dich = dich_gia("/v1/audio/speech", 200, "audio/mpeg", vec![1, 2, 3], None).await;
    ghi_tu_xa(tmp.path(), dich.cong, Some(&["noi"]));
    ghi_tu_xa(&con, dich.cong, Some(&["noi"]));
    let ngoai = app_tu_xa(tmp.path());
    let trong = cai_doc_viet_tat(&con).await;
    let (st, v) = hanh_dong_cach_doc(&trong, Some(KHOA_QT_GIA), "them_sua_cach_doc",
        json!({"chu_viet": "HN", "cach_doc": "hồ nước"})).await;
    assert_eq!(st, StatusCode::OK, "{v}");
    assert_eq!(v["so_cap"], 1, "{v}");

    for (app, chu, ngon_ngu, can) in [
        (&ngoai, "Đi HN", Some("vi"), "Đi Hà Nội"),
        (&ngoai, "HN", None, "HN"),
        (&trong, "HN", None, "hồ nước"),
        (&trong, "**HN**", None, "hồ nước"),
        (&trong, "HN 2kg", None, "hồ nước 2kg"),
        (&trong, "HNX 2kg", None, "HNX 2kg"),
        (&trong, "HN", Some("en"), "HN"),
        (&trong, "Đi HN", Some("vi"), "Đi hồ nước"),
    ] {
        let mut than = json!({"model": "txa/tts", "input": chu});
        if let Some(ma) = ngon_ngu {
            than["language"] = json!(ma);
        }
        let req = post_json("/v1/audio/speech", KHOA_QT_GIA, than);
        assert_eq!(app.clone().oneshot(req).await.expect("phản hồi").status(), StatusCode::OK);
        let (_, nhan, _) = dich.thay.lock().expect("khoá").pop().expect("máy giọng nói nhận");
        assert_eq!(nhan["input"], can, "{chu}");
    }
}

#[tokio::test]
async fn test_so_cach_doc_khong_ghi_noi_dung_vao_nhat_ky() {
    let tmp = ThuMucTam::tao("cach_doc_nhat_ky");
    let app = cai_doc_viet_tat(tmp.path()).await;
    let chu = "chữ riêng thử nghiệm";
    let doc = "cách đọc riêng thử nghiệm";
    for (viec, ts) in [
        ("them_sua_cach_doc", json!({"chu_viet": chu, "cach_doc": doc})),
        ("xoa_cach_doc", json!({"chu_viet": chu})),
    ] {
        let (st, v) = hanh_dong_cach_doc(&app, Some(KHOA_QT_GIA), viec, ts).await;
        assert_eq!(st, StatusCode::OK, "{v}");
        assert_eq!(v["ok"], true, "{v}");
    }
    let req = Request::builder().method(Method::GET).uri("/api/nhat-ky")
        .header("Authorization", format!("Bearer {KHOA_QT_GIA}"))
        .body(Body::empty()).expect("yêu cầu");
    let (st, _, v) = doc_json(app.oneshot(req).await.expect("nhật ký")).await;
    assert_eq!(st, StatusCode::OK);
    let nhat_ky = v.to_string();
    assert!(!nhat_ky.contains(chu) && !nhat_ky.contains(doc), "nội dung sổ không vào nhật ký");
}

#[tokio::test]
async fn test_so_cach_doc_chua_duyet_khong_doi_so() {
    let tmp = ThuMucTam::tao("cach_doc_duyet");
    let app = cai_doc_viet_tat(tmp.path()).await;
    let ts = json!({"chu_viet": "HN", "cach_doc": "hồ nước"});
    for (viec, tham_so, so_cap) in [
        ("them_sua_cach_doc", ts.clone(), 0),
        ("xoa_cach_doc", json!({"chu_viet": "HN"}), 1),
    ] {
        if so_cap == 1 {
            let (st, v) = hanh_dong_cach_doc(&app, Some(KHOA_QT_GIA), "them_sua_cach_doc", ts.clone()).await;
            assert_eq!(st, StatusCode::OK, "{v}");
            assert_eq!(v["so_cap"], 1, "{v}");
        }
        let req = post_json("/api/thiet-bi/doc_viettat.chuan_hoa/hanh-dong", KHOA_QT_GIA,
            json!({"hanh_dong": viec, "tham_so": tham_so, "xac_nhan": false}));
        let resp = app.clone().oneshot(req).await.expect("phản hồi");
        assert!(!resp.status().is_server_error());
        let (st, v) = hanh_dong_cach_doc(&app, Some(KHOA_QT_GIA), "xem_cach_doc", json!({})).await;
        assert_eq!(st, StatusCode::OK, "{v}");
        assert_eq!(v["so_cap"], so_cap, "{viec} chưa được duyệt");
    }
}

#[tokio::test]
async fn test_so_cach_doc_qua_tran_cap_bao_ro() {
    let tmp = ThuMucTam::tao("cach_doc_tran");
    let app = cai_doc_viet_tat(tmp.path()).await;
    for i in 0..500 {
        let ts = json!({"chu_viet": format!("CHU{i}"), "cach_doc": "đọc"});
        let (st, v) = hanh_dong_cach_doc(&app, Some(KHOA_QT_GIA), "them_sua_cach_doc", ts).await;
        assert_eq!(st, StatusCode::OK, "{v}");
        assert_eq!(v["so_cap"], i + 1, "{v}");
    }
    let (_, v) = hanh_dong_cach_doc(&app, Some(KHOA_QT_GIA), "them_sua_cach_doc", json!({"chu_viet": "MOI", "cach_doc": "mới"})).await;
    assert!(v.to_string().contains("500"), "{v}");
    let (st, v) = hanh_dong_cach_doc(&app, Some(KHOA_QT_GIA), "them_sua_cach_doc", json!({"chu_viet": "CHU0", "cach_doc": "sửa được"})).await;
    assert_eq!(st, StatusCode::OK, "{v}");
    assert!(!v.to_string().contains("\"ok\":false"), "{v}");
    assert_eq!(v["cach_doc"], "sửa được", "{v}");
    assert_eq!(v["so_cap"], 500, "{v}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn test_so_cach_doc_ghi_dong_thoi_tren_nhieu_luong() {
    let tmp = ThuMucTam::tao("cach_doc_nhieu_luong");
    let app = cai_doc_viet_tat(tmp.path()).await;
    let cho = Arc::new(tokio::sync::Barrier::new(20));
    let mut viec = Vec::new();
    for i in 0..20 {
        let app = app.clone();
        let cho = cho.clone();
        viec.push(tokio::spawn(async move {
            cho.wait().await;
            hanh_dong_cach_doc(&app, Some(KHOA_QT_GIA), "them_sua_cach_doc",
                json!({"chu_viet": format!("CHU{i}"), "cach_doc": format!("đọc {i}")})).await
        }));
    }
    let mut so_cap = Vec::new();
    for v in viec {
        let (st, ket_qua) = v.await.expect("việc ghi");
        assert_eq!(st, StatusCode::OK, "{ket_qua}");
        so_cap.push(ket_qua["so_cap"].as_u64().expect("số cặp"));
    }
    so_cap.sort_unstable();
    assert_eq!(so_cap, (1..=20).collect::<Vec<u64>>());
    let (st, v) = hanh_dong_cach_doc(&app, Some(KHOA_QT_GIA), "xem_cach_doc", json!({})).await;
    assert_eq!(st, StatusCode::OK, "{v}");
    let cap = v["cap"].as_array().expect("danh sách cặp");
    assert_eq!(cap.len(), 20);
    for i in 0..20 {
        assert!(cap.contains(&json!({"chu_viet": format!("CHU{i}"), "cach_doc": format!("đọc {i}")})));
    }
}

#[tokio::test]
async fn test_so_cach_doc_ghi_cung_luc_va_tep_hong_khong_bi_ghi_de() {
    let tmp = ThuMucTam::tao("cach_doc_song_song");
    let dich = dich_gia("/v1/audio/speech", 200, "audio/mpeg", vec![1, 2, 3], None).await;
    ghi_tu_xa(tmp.path(), dich.cong, Some(&["noi"]));
    let app = cai_doc_viet_tat(tmp.path()).await;
    // Dạy ở dạng dấu tách rời, đọc và xoá bằng dạng NFC vẫn khớp.
    let (st, v) = hanh_dong_cach_doc(&app, Some(KHOA_QT_GIA), "them_sua_cach_doc",
        json!({"chu_viet": "cafe\u{301}", "cach_doc": "cà phê"})).await;
    assert_eq!(st, StatusCode::OK, "{v}");
    assert_eq!(v["chu_viet"], "café", "{v}");
    let (st, v) = hanh_dong_cach_doc(&app, Some(KHOA_QT_GIA), "xoa_cach_doc", json!({"chu_viet": "café"})).await;
    assert_eq!((st, v["so_cap"].as_u64()), (StatusCode::OK, Some(0)), "{v}");

    let mut viec = Vec::new();
    for i in 0..20 {
        let app = app.clone();
        viec.push(tokio::spawn(async move {
            hanh_dong_cach_doc(&app, Some(KHOA_QT_GIA), "them_sua_cach_doc",
                json!({"chu_viet": format!("CHU{i}"), "cach_doc": "đọc"})).await
        }));
    }
    for v in viec {
        assert_eq!(v.await.expect("việc ghi").0, StatusCode::OK);
    }
    let (st, v) = hanh_dong_cach_doc(&app, Some(KHOA_QT_GIA), "xem_cach_doc", json!({})).await;
    assert_eq!((st, v["so_cap"].as_u64()), (StatusCode::OK, Some(20)), "không cặp nào bị mất: {v}");

    fn tim_tep_so(dir: &Path) -> PathBuf {
        for e in fs::read_dir(dir).expect("đọc thư mục").flatten() {
            let p = e.path();
            if p.is_dir() {
                let q = tim_tep_so(&p);
                if q.exists() {
                    return q;
                }
            } else if p.file_name().is_some_and(|t| t == "cach-doc.json") {
                return p;
            }
        }
        dir.join("khong-co.json")
    }
    let tep = tim_tep_so(tmp.path());
    assert!(tep.exists(), "phải có tệp sổ");
    fs::write(&tep, "{hong").expect("làm hỏng tệp sổ");
    assert_ne!(hanh_dong_cach_doc(&app, Some(KHOA_QT_GIA), "xem_cach_doc", json!({})).await.0, StatusCode::OK);
    assert_ne!(hanh_dong_cach_doc(&app, Some(KHOA_QT_GIA), "them_sua_cach_doc",
        json!({"chu_viet": "MOI", "cach_doc": "mới"})).await.0, StatusCode::OK);
    // Hành động trực tiếp vẫn báo lỗi sổ cho chủ nhà.
    assert_ne!(hanh_dong_cach_doc(&app, Some(KHOA_QT_GIA), "chuan_hoa_doc",
        json!({"van_ban": "Đi HN nhé"})).await.0, StatusCode::OK);
    // Đường giọng nói vẫn dùng luật có sẵn khi sổ hỏng.
    let req = post_json("/v1/audio/speech", KHOA_QT_GIA,
        json!({"model": "txa/tts", "input": "Đi HN lúc 14h30", "language": "vi"}));
    let resp = app.clone().oneshot(req).await.expect("phản hồi");
    assert_eq!(resp.status(), StatusCode::OK);
    let (_, nhan, _) = dich.thay.lock().expect("khoá").pop().expect("máy giọng nói nhận yêu cầu");
    assert_eq!(nhan["input"], "Đi Hà Nội lúc 14 giờ 30 phút");
    assert_eq!(fs::read_to_string(&tep).expect("đọc lại tệp sổ"), "{hong", "tệp hỏng không bị ghi đè");
}

#[tokio::test]
async fn test_noi_qua_tran_sau_chuan_hoa_tra_400_khong_goi_dich() {
    let tmp = ThuMucTam::tao("noi_qua_tran");
    let dich = dich_gia("/v1/audio/speech", 200, "audio/mpeg", vec![1, 2, 3], None).await;
    ghi_tu_xa(tmp.path(), dich.cong, Some(&["noi"]));
    let app = app_tu_xa(tmp.path());
    let chu = "Có 2 kg ".repeat(1500);
    assert!(chu.chars().count() < 20_000);
    let than = json!({"model":"txa/tts","input":chu});
    let resp = app.oneshot(post_json("/v1/audio/speech", KHOA_QT_GIA, than)).await.expect("resp");
    let (st, _, loi) = doc_json(resp).await;
    assert_eq!(st, StatusCode::BAD_REQUEST);
    assert_eq!(loi["error"]["code"], "input_too_long");
    assert_eq!(loi["error"]["message"], "Văn bản sau khi chuẩn hoá dài quá 20.000 ký tự, hãy chia nhỏ.");
    assert!(dich.thay.lock().expect("lock").is_empty());
}

#[tokio::test]
async fn test_noi_viet_tat_co_chu_d_va_hoa_thuong_xen_ke_khong_can_ma_ngon_ngu() {
    let tmp = ThuMucTam::tao("noi_viet_tat_hoa");
    let dich = dich_gia("/v1/audio/speech", 200, "audio/mpeg", vec![1, 2, 3], None).await;
    ghi_tu_xa(tmp.path(), dich.cong, Some(&["noi"]));
    let app = app_tu_xa(tmp.path());
    for chu in ["HĐND họp lúc 14h30", "ThS họp lúc 14h30"] {
        let mut nhan = Vec::new();
        for ngon_ngu in [Some("vi"), None] {
            let mut than = json!({"model":"txa/tts","input":chu});
            if let Some(ma) = ngon_ngu {
                than["language"] = json!(ma);
            }
            let resp = app.clone().oneshot(post_json("/v1/audio/speech", KHOA_QT_GIA, than)).await.expect("resp");
            assert_eq!(resp.status(), StatusCode::OK);
            let (_, than, _) = dich.thay.lock().expect("lock").pop().expect("máy giọng nói nhận yêu cầu");
            nhan.push(than["input"].as_str().expect("văn bản").to_string());
        }
        assert!(nhan[0].ends_with("họp lúc 14 giờ 30 phút"), "{chu}");
        assert_eq!(nhan[1], nhan[0], "{chu}");
    }
}

#[tokio::test]
async fn test_noi_tra_am_thanh_nhi_phan_nguyen_ven_va_loi_dich_giu_retry_after() {
    let tmp = ThuMucTam::tao("noi");
    let mp3: Vec<u8> = vec![0xFF, 0xFB, 0x90, 0x00, 0x01, 0x02, 0x03];
    let dich = dich_gia("/v1/audio/speech", 200, "audio/mpeg", mp3.clone(), None).await;
    ghi_tu_xa(tmp.path(), dich.cong, Some(&["noi"]));
    let app = app_tu_xa(tmp.path());
    let resp = app.clone().oneshot(post_json("/v1/audio/speech", KHOA_QT_GIA, json!({"model":"txa/tts","input":"chào","voice":"alloy"}))).await.expect("resp");
    assert_eq!(resp.status(), StatusCode::OK);
    assert_eq!(resp.headers().get("content-type").and_then(|v| v.to_str().ok()), Some("audio/mpeg"));
    let raw = to_bytes(resp.into_body(), 1024 * 1024).await.expect("body");
    assert_eq!(raw.as_ref(), mp3.as_slice());

    let tmp2 = ThuMucTam::tao("noi429");
    let loi = br#"{"error":{"message":"qua tai","type":"rate_limit_error","code":"rate_limit_exceeded"}}"#.to_vec();
    let dich2 = dich_gia("/v1/audio/speech", 429, "application/json", loi, Some("7")).await;
    ghi_tu_xa(tmp2.path(), dich2.cong, Some(&["noi"]));
    let app2 = app_tu_xa(tmp2.path());
    let resp2 = app2.oneshot(post_json("/v1/audio/speech", KHOA_QT_GIA, json!({"model":"txa/tts","input":"chào","voice":"alloy"}))).await.expect("resp");
    assert_eq!(resp2.status(), StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(resp2.headers().get("retry-after").and_then(|v| v.to_str().ok()), Some("7"));
}

#[tokio::test]
async fn test_khoa_khach_thieu_pham_vi_nhung_tra_403_khong_goi_dich() {
    let tmp = ThuMucTam::tao("emb_scope");
    let dich = dich_gia("/v1/embeddings", 200, "application/json", b"{}".to_vec(), None).await;
    ghi_tu_xa(tmp.path(), dich.cong, Some(&["nhung"]));
    ghi_khoa_khach(tmp.path(), json!({"khoa":[{"id":"kk1","nhan":"Chỉ chat","bat":true,"pham_vi":["chat"],"bam":BAM_1}]}));
    let app = app_tu_xa(tmp.path());
    let (st, _, b) = doc_json(app.oneshot(post_json("/v1/embeddings", KHOA_KHACH_1, json!({"model":"txa/emb-1","input":"x"}))).await.expect("resp")).await;
    assert_eq!(st, StatusCode::FORBIDDEN);
    assert_eq!(b["error"]["code"], json!("insufficient_scope"));
    assert!(dich.thay.lock().expect("lock").is_empty());
}

#[tokio::test]
async fn test_module_tu_xa_khong_co_kha_nang_nhung_tra_501_capability_not_supported() {
    for kn in [None, Some(&["chat"][..])] {
        let tmp = ThuMucTam::tao("emb_kn");
        let dich = dich_gia("/v1/embeddings", 200, "application/json", b"{}".to_vec(), None).await;
        ghi_tu_xa(tmp.path(), dich.cong, kn);
        let app = app_tu_xa(tmp.path());
        let (st, _, b) = doc_json(app.oneshot(post_json("/v1/embeddings", KHOA_QT_GIA, json!({"model":"txa/emb-1","input":"x"}))).await.expect("resp")).await;
        assert_eq!(st, StatusCode::NOT_IMPLEMENTED);
        assert_eq!(b["error"]["code"], json!("capability_not_supported"));
        assert!(dich.thay.lock().expect("lock").is_empty());
    }
}

#[tokio::test]
async fn test_module_python_cuc_bo_tra_501_not_yet_ported_thay_vi_404() {
    let tmp = ThuMucTam::tao("emb_py");
    ghi_manifest_module(tmp.path(), "mod-py", "mp", &["chat", "nhung"]);
    ghi_modules_da_cai(tmp.path(), &["mod-py"]);
    let app = app_tu_xa(tmp.path());
    let (st, _, b) = doc_json(app.oneshot(post_json("/v1/embeddings", KHOA_QT_GIA, json!({"model":"mp/emb","input":"x"}))).await.expect("resp")).await;
    assert_eq!(st, StatusCode::NOT_IMPLEMENTED);
    assert_eq!(b["error"]["code"], json!("not_yet_ported"));
}

#[tokio::test]
async fn test_sai_phuong_thuc_405_va_duong_van_la_404() {
    let tmp = ThuMucTam::tao("pt405");
    let app = app_tu_xa(tmp.path());
    for duong in ["/v1/embeddings", "/v1/rerank", "/v1/images/generations", "/v1/audio/speech"] {
        let req = Request::builder().method(Method::GET).uri(duong).header("Authorization", format!("Bearer {KHOA_QT_GIA}")).body(Body::empty()).expect("req");
        let (st, h, _) = doc_json(app.clone().oneshot(req).await.expect("resp")).await;
        assert_eq!(st, StatusCode::METHOD_NOT_ALLOWED, "{duong}");
        assert_eq!(h.get("allow").and_then(|v| v.to_str().ok()), Some("POST"));
    }
    let (st, _, b) = doc_json(app.oneshot(post_json("/v1/khong-ton-tai", KHOA_QT_GIA, json!({}))).await.expect("resp")).await;
    assert_eq!(st, StatusCode::NOT_FOUND);
    assert_eq!(b["error"]["code"], json!("unknown_endpoint"));
}

/// Combo ở các đường ngoài chat: bước đầu hết hạn mức thì sang bước kế, giữ nguyên thân nhị phân, và chỉ khoá đúng phạm vi mới gọi được.
#[tokio::test]
async fn test_combo_ngoai_chat_chuyen_buoc_va_giu_pham_vi() {
    let mp3: Vec<u8> = vec![0xFF, 0xFB, 0x90, 0x00, 0x01];
    let het = br#"{"error":{"message":"het luot","type":"rate_limit_error","code":"rate_limit_exceeded"}}"#.to_vec();
    let anh = serde_json::to_vec(&json!({"created":1,"data":[{"b64_json":"QUJD"}]})).expect("ser");
    for (duong, kn, kieu, tra) in [("/v1/images/generations", "anh", "application/json", anh), ("/v1/audio/speech", "noi", "audio/mpeg", mp3)] {
        let tmp = ThuMucTam::tao("combo_khac");
        let a = dich_gia(duong, 429, "application/json", het.clone(), Some("7")).await;
        let b = dich_gia(duong, 200, kieu, tra.clone(), None).await;
        let muc = |id: &str, tt: &str, cong: u16| json!({"id": id, "ten": id, "tien_to": tt, "bat": true, "la_nut_gpu": true,
            "kha_nang": [kn], "base_url": format!("http://127.0.0.1:{cong}/v1")});
        fs::write(tmp.path().join("tu_xa.json"), json!({"modules": [muc("tu-xa-a", "txa", a.cong), muc("tu-xa-b", "txb", b.cong)]}).to_string()).expect("ghi");
        fs::create_dir_all(tmp.path().join("bi_mat")).expect("bi_mat");
        for id in ["tu-xa-a", "tu-xa-b"] {
            fs::write(tmp.path().join("bi_mat").join(format!("{id}.json")), br#"{"api_key":"khoa-dich-gia-0001"}"#).expect("ghi bm");
        }
        fs::write(tmp.path().join("combo.json"), json!({"du-phong": {"ten": "du-phong", "mo_ta": "", "kha_nang": [kn],
            "buoc": [{"model": "txa/m1", "bat": true}, {"model": "txb/m2", "bat": true}]}}).to_string()).expect("ghi combo");
        ghi_khoa_khach(tmp.path(), json!({"khoa":[{"id":"kk1","nhan":"Chỉ chat","bat":true,"pham_vi":["chat"],"bam":BAM_1}]}));
        let app = app_tu_xa(tmp.path());
        let than = json!({"model": "combo/du-phong", "prompt": "mèo", "input": "chào", "voice": "v"});

        let r = app.clone().oneshot(post_json(duong, KHOA_KHACH_1, than.clone())).await.expect("resp");
        assert_eq!(r.status(), StatusCode::FORBIDDEN, "{duong}");
        assert!(a.thay.lock().expect("lock").is_empty());

        let r = app.clone().oneshot(post_json(duong, KHOA_QT_GIA, than)).await.expect("resp");
        assert_eq!(r.status(), StatusCode::OK, "{duong}");
        assert_eq!(r.headers()["content-type"], kieu);
        assert_eq!(r.headers()["x-web2api-route"], "txb/m2");
        assert_eq!(to_bytes(r.into_body(), 1024).await.expect("body").as_ref(), tra.as_slice());
        assert_eq!(a.thay.lock().expect("lock").len(), 1);
        assert_eq!(b.thay.lock().expect("lock")[0].1["model"], "m2");

        let (st, _, l) = doc_json(app.oneshot(post_json(duong, KHOA_QT_GIA, json!({"model": "combo/khong-co", "input": "x"}))).await.expect("resp")).await;
        assert_eq!((st, l["error"]["code"].as_str()), (StatusCode::NOT_FOUND, Some("model_not_found")));
    }
}
