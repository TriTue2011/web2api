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

/// Một lần gọi tới đích giả: đường, Content-Type, thân thô, Authorization.
type LanGoi = (String, String, Vec<u8>, Option<String>);

/// Máy chủ giả đóng vai module từ xa nhận multipart: ghi lại THÂN THÔ để test đọc lại tên trường/tệp đã gửi.
struct DichTepGia {
    cong: u16,
    thay: Arc<Mutex<Vec<LanGoi>>>,
    handle: tokio::task::JoinHandle<()>,
}

impl Drop for DichTepGia {
    fn drop(&mut self) {
        self.handle.abort();
    }
}

async fn dich_tep_gia(duong: &'static str, ma: u16, content_type: &'static str, than: Vec<u8>, retry_after: Option<&'static str>) -> DichTepGia {
    let thay: Arc<Mutex<Vec<LanGoi>>> = Arc::new(Mutex::new(Vec::new()));
    let thay_c = Arc::clone(&thay);
    let app = Router::new().route(
        duong,
        post(move |headers: HeaderMap, body: axum::body::Bytes| {
            let thay = Arc::clone(&thay_c);
            let than = than.clone();
            async move {
                thay.lock().expect("lock").push((
                    duong.to_string(),
                    headers.get("content-type").and_then(|v| v.to_str().ok()).unwrap_or("").to_string(),
                    body.to_vec(),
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
    DichTepGia { cong, thay, handle }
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


const RANH: &str = "----w2a-bien-gioi-thu";

/// Dựng thân multipart: (tên trường, Some(tên tệp) nếu là tệp, kiểu, nội dung).
fn thoi_multipart(phan: &[(&str, Option<&str>, &str, &[u8])]) -> Vec<u8> {
    let mut out = Vec::new();
    for (ten, tep, kieu, nd) in phan {
        out.extend_from_slice(format!("--{RANH}\r\n").as_bytes());
        match tep {
            Some(t) => out.extend_from_slice(format!("Content-Disposition: form-data; name=\"{ten}\"; filename=\"{t}\"\r\nContent-Type: {kieu}\r\n\r\n").as_bytes()),
            None => out.extend_from_slice(format!("Content-Disposition: form-data; name=\"{ten}\"\r\n\r\n").as_bytes()),
        }
        out.extend_from_slice(nd);
        out.extend_from_slice(b"\r\n");
    }
    out.extend_from_slice(format!("--{RANH}--\r\n").as_bytes());
    out
}

fn post_mp(uri: &str, khoa: &str, phan: &[(&str, Option<&str>, &str, &[u8])]) -> Request<Body> {
    Request::builder()
        .method(Method::POST)
        .uri(uri)
        .header("Authorization", format!("Bearer {khoa}"))
        .header("Content-Type", format!("multipart/form-data; boundary={RANH}"))
        .body(Body::from(thoi_multipart(phan)))
        .expect("req")
}

fn chua(hay: &[u8], kim: &str) -> bool {
    let k = kim.as_bytes();
    hay.windows(k.len()).any(|w| w == k)
}

const WAV: &[u8] = b"RIFF\x00\x01\x02\x03WAVEfmt ";

#[tokio::test]
async fn test_nghe_chuyen_tiep_tu_xa_bo_tien_to_giu_ten_truong_va_tep_nguyen_ven() {
    let tmp = ThuMucTam::tao("nghe_ok");
    let tra = "{\"text\":\"xin chào\"}".as_bytes().to_vec();
    let dich = dich_tep_gia("/v1/audio/transcriptions", 200, "application/json", tra.clone(), None).await;
    ghi_tu_xa(tmp.path(), dich.cong, Some(&["nghe"]));
    let app = app_tu_xa(tmp.path());
    let resp = app.oneshot(post_mp("/v1/audio/transcriptions", KHOA_QT_GIA, &[
        ("model", None, "", b"txa/whisper-1"),
        ("timestamp_granularities[]", None, "", b"word"),
        ("file", Some("../../thu muc/loi a.wav"), "audio/wav", WAV),
    ])).await.expect("resp");
    assert_eq!(resp.status(), StatusCode::OK);
    assert_eq!(to_bytes(resp.into_body(), 1024 * 1024).await.expect("b").as_ref(), tra.as_slice());
    let thay = dich.thay.lock().expect("lock");
    assert_eq!(thay.len(), 1);
    assert_eq!(thay[0].3.as_deref(), Some("Bearer khoa-dich-gia-0001"));
    assert!(thay[0].1.starts_with("multipart/form-data; boundary="), "{}", thay[0].1);
    let than = &thay[0].2;
    assert!(chua(than, "name=\"model\"\r\n\r\nwhisper-1\r\n"), "model phải bỏ tiền tố");
    assert!(!chua(than, "txa/"));
    assert!(chua(than, "name=\"timestamp_granularities[]\""), "giữ nguyên hậu tố [] của khách");
    assert!(chua(than, "name=\"file\"; filename=\"loi a.wav\""), "tên tệp phải được làm sạch");
    assert!(chua(than, "audio/wav"));
    assert!(than.windows(WAV.len()).any(|w| w == WAV), "nội dung tệp phải nguyên vẹn");
}

#[tokio::test]
async fn test_nghe_dau_vao_sai_tra_400_hoac_415_khong_goi_dich() {
    let tmp = ThuMucTam::tao("nghe_400");
    let dich = dich_tep_gia("/v1/audio/transcriptions", 200, "application/json", b"{}".to_vec(), None).await;
    ghi_tu_xa(tmp.path(), dich.cong, Some(&["nghe"]));
    let app = app_tu_xa(tmp.path());
    let ca: Vec<(Vec<(&str, Option<&str>, &str, &[u8])>, &str)> = vec![
        (vec![("model", None, "", b"txa/w")], "missing_file"),
        (vec![("model", None, "", b"txa/w"), ("file", None, "", b"chu-khong-phai-tep")], "missing_file"),
        (vec![("model", None, "", b"txa/w"), ("file", Some("a.wav"), "audio/wav", WAV), ("file", Some("b.wav"), "audio/wav", WAV)], "too_many_files"),
    ];
    for (phan, code) in ca {
        let (st, _, b) = doc_json(app.clone().oneshot(post_mp("/v1/audio/transcriptions", KHOA_QT_GIA, &phan)).await.expect("resp")).await;
        assert_eq!(st, StatusCode::BAD_REQUEST, "{code}");
        assert_eq!(b["error"]["code"], json!(code));
    }
    // Không phải multipart → 415; multipart hỏng (thiếu boundary) → 400 invalid_multipart.
    let req = Request::builder().method(Method::POST).uri("/v1/audio/transcriptions")
        .header("Authorization", format!("Bearer {KHOA_QT_GIA}")).header("Content-Type", "application/json")
        .body(Body::from("{}")).expect("req");
    let (st, _, b) = doc_json(app.clone().oneshot(req).await.expect("resp")).await;
    assert_eq!(st, StatusCode::UNSUPPORTED_MEDIA_TYPE);
    assert_eq!(b["error"]["code"], json!("unsupported_media_type"));
    let req = Request::builder().method(Method::POST).uri("/v1/audio/transcriptions")
        .header("Authorization", format!("Bearer {KHOA_QT_GIA}")).header("Content-Type", "multipart/form-data")
        .body(Body::from("rac")).expect("req");
    let (st, _, b) = doc_json(app.oneshot(req).await.expect("resp")).await;
    assert_eq!(st, StatusCode::BAD_REQUEST);
    assert_eq!(b["error"]["code"], json!("invalid_multipart"));
    assert!(dich.thay.lock().expect("lock").is_empty());
}

#[tokio::test]
async fn test_anh_sua_kiem_dau_vao_roi_chuyen_tiep_nhieu_anh_va_mat_na() {
    let tmp = ThuMucTam::tao("sua_ok");
    let tra = br#"{"created":1,"data":[{"b64_json":"QUJD"}]}"#.to_vec();
    let dich = dich_tep_gia("/v1/images/edits", 200, "application/json", tra.clone(), None).await;
    ghi_tu_xa(tmp.path(), dich.cong, Some(&["anh_sua"]));
    let app = app_tu_xa(tmp.path());
    let png: &[u8] = b"\x89PNG\r\n\x1a\nXYZ";
    let loi: Vec<(Vec<(&str, Option<&str>, &str, &[u8])>, &str)> = vec![
        (vec![("model", None, "", b"txa/i"), ("prompt", None, "", b"mau")], "missing_file"),
        (vec![("model", None, "", b"txa/i"), ("image", Some("a.png"), "image/png", png)], "missing_prompt"),
        (vec![("model", None, "", b"txa/i"), ("prompt", None, "", b"   "), ("image", Some("a.png"), "image/png", png)], "missing_prompt"),
        (vec![("model", None, "", b"txa/i"), ("prompt", None, "", b"mau"), ("image", Some("a.png"), "image/png", png), ("mask", Some("m1.png"), "image/png", png), ("mask", Some("m2.png"), "image/png", png)], "too_many_files"),
        (vec![("model", None, "", b"txa/i"), ("prompt", None, "", b"mau"), ("image", Some("a.png"), "image/png", png), ("n", None, "", b"11")], "invalid_value"),
        (vec![("model", None, "", b"txa/i"), ("prompt", None, "", b"mau"), ("image", Some("a.png"), "image/png", png), ("n", None, "", b"hai")], "invalid_value"),
    ];
    for (phan, code) in loi {
        let (st, _, b) = doc_json(app.clone().oneshot(post_mp("/v1/images/edits", KHOA_QT_GIA, &phan)).await.expect("resp")).await;
        assert_eq!(st, StatusCode::BAD_REQUEST, "{code}");
        assert_eq!(b["error"]["code"], json!(code));
    }
    assert!(dich.thay.lock().expect("lock").is_empty());
    let resp = app.oneshot(post_mp("/v1/images/edits", KHOA_QT_GIA, &[
        ("model", None, "", b"txa/i"), ("prompt", None, "", b"them mu"), ("n", None, "", b"2"),
        ("image[]", Some("a.png"), "image/png", png), ("image[]", Some("b.png"), "image/png", png),
        ("mask", Some("m.png"), "image/png", png),
    ])).await.expect("resp");
    assert_eq!(resp.status(), StatusCode::OK);
    assert_eq!(to_bytes(resp.into_body(), 1024 * 1024).await.expect("b").as_ref(), tra.as_slice());
    let thay = dich.thay.lock().expect("lock");
    assert_eq!(thay.len(), 1);
    let than = &thay[0].2;
    assert!(chua(than, "name=\"image[]\"; filename=\"a.png\""));
    assert!(chua(than, "name=\"image[]\"; filename=\"b.png\""));
    assert!(chua(than, "name=\"mask\"; filename=\"m.png\""));
    assert!(chua(than, "name=\"model\"\r\n\r\ni\r\n"));
}

#[tokio::test]
async fn test_loi_dich_giu_ma_va_retry_after_nhu_cac_duong_json() {
    let tmp = ThuMucTam::tao("nghe_429");
    let loi = br#"{"error":{"message":"qua tai","type":"rate_limit_error","code":"rate_limit_exceeded"}}"#.to_vec();
    let dich = dich_tep_gia("/v1/audio/transcriptions", 429, "application/json", loi, Some("9")).await;
    ghi_tu_xa(tmp.path(), dich.cong, Some(&["nghe"]));
    let app = app_tu_xa(tmp.path());
    let resp = app.oneshot(post_mp("/v1/audio/transcriptions", KHOA_QT_GIA, &[("model", None, "", b"txa/w"), ("file", Some("a.wav"), "audio/wav", WAV)])).await.expect("resp");
    assert_eq!(resp.status(), StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(resp.headers().get("retry-after").and_then(|v| v.to_str().ok()), Some("9"));
}

#[tokio::test]
async fn test_dich_tra_201_thi_giu_nguyen_ket_qua() {
    let tmp = ThuMucTam::tao("nghe_201");
    let tra = br#"{"text":"xin chao"}"#.to_vec();
    let dich = dich_tep_gia("/v1/audio/transcriptions", 201, "application/json", tra.clone(), None).await;
    ghi_tu_xa(tmp.path(), dich.cong, Some(&["nghe"]));
    let app = app_tu_xa(tmp.path());
    let resp = app.oneshot(post_mp("/v1/audio/transcriptions", KHOA_QT_GIA, &[("model", None, "", b"txa/w"), ("file", Some("a.wav"), "audio/wav", WAV)])).await.expect("resp");
    assert_eq!(resp.status(), StatusCode::CREATED);
    assert_eq!(to_bytes(resp.into_body(), 1024 * 1024).await.expect("b").as_ref(), tra.as_slice());
}

#[tokio::test]
async fn test_dich_tra_201_json_hong_thi_bao_loi_cong() {
    let tmp = ThuMucTam::tao("nghe_201_hong");
    let dich = dich_tep_gia("/v1/audio/transcriptions", 201, "application/json", b"khong-phai-json".to_vec(), None).await;
    ghi_tu_xa(tmp.path(), dich.cong, Some(&["nghe"]));
    let app = app_tu_xa(tmp.path());
    let resp = app.oneshot(post_mp("/v1/audio/transcriptions", KHOA_QT_GIA, &[("model", None, "", b"txa/w"), ("file", Some("a.wav"), "audio/wav", WAV)])).await.expect("resp");
    let (ma, _, v) = doc_json(resp).await;
    assert_eq!(ma, StatusCode::BAD_GATEWAY);
    assert_eq!(v["error"]["code"], "upstream_error");
    assert_eq!(dich.thay.lock().expect("lock").len(), 1);
}

#[tokio::test]
async fn test_dich_tra_204_rong_thi_bao_loi_cong() {
    let tmp = ThuMucTam::tao("nghe_204");
    let dich = dich_tep_gia("/v1/audio/transcriptions", 204, "application/json", Vec::new(), None).await;
    ghi_tu_xa(tmp.path(), dich.cong, Some(&["nghe"]));
    let app = app_tu_xa(tmp.path());
    let resp = app.oneshot(post_mp("/v1/audio/transcriptions", KHOA_QT_GIA, &[("model", None, "", b"txa/w"), ("file", Some("a.wav"), "audio/wav", WAV)])).await.expect("resp");
    let (ma, _, v) = doc_json(resp).await;
    assert_eq!(ma, StatusCode::BAD_GATEWAY);
    assert_eq!(v["error"]["code"], "upstream_error");
    assert_eq!(dich.thay.lock().expect("lock").len(), 1);
}

#[tokio::test]
async fn test_chat_dich_tra_201_thi_nhan_ket_qua_200() {
    let tmp = ThuMucTam::tao("chat_201");
    let tra = br#"{"choices":[{"message":{"role":"assistant","content":"duoc"},"finish_reason":"stop"}]}"#.to_vec();
    let dich = dich_tep_gia("/v1/chat/completions", 201, "application/json", tra, None).await;
    ghi_tu_xa(tmp.path(), dich.cong, Some(&["chat"]));
    let app = app_tu_xa(tmp.path());
    let req = Request::builder().method(Method::POST).uri("/v1/chat/completions")
        .header("Authorization", format!("Bearer {KHOA_QT_GIA}")).header("Content-Type", "application/json")
        .body(Body::from(json!({"model": "txa/w", "messages": [{"role": "user", "content": "chào"}]}).to_string())).expect("yêu cầu");
    let (ma, _, v) = doc_json(app.oneshot(req).await.expect("phản hồi")).await;
    assert_eq!(ma, StatusCode::OK, "{v}");
    assert_eq!(v["choices"][0]["message"]["content"], "duoc");
}

#[tokio::test]
async fn test_khoa_khach_thieu_pham_vi_tra_403_truoc_khi_doc_than_va_khong_goi_dich() {
    let tmp = ThuMucTam::tao("nghe_scope");
    let dich = dich_tep_gia("/v1/audio/transcriptions", 200, "application/json", b"{}".to_vec(), None).await;
    ghi_tu_xa(tmp.path(), dich.cong, Some(&["nghe", "anh_sua"]));
    ghi_khoa_khach(tmp.path(), json!({"khoa":[{"id":"kk1","nhan":"Chỉ chat","bat":true,"pham_vi":["chat"],"bam":BAM_1}]}));
    let app = app_tu_xa(tmp.path());
    for duong in ["/v1/audio/transcriptions", "/v1/images/edits"] {
        let (st, _, b) = doc_json(app.clone().oneshot(post_mp(duong, KHOA_KHACH_1, &[("model", None, "", b"txa/w"), ("file", Some("a.wav"), "audio/wav", WAV)])).await.expect("resp")).await;
        assert_eq!(st, StatusCode::FORBIDDEN, "{duong}");
        assert_eq!(b["error"]["code"], json!("insufficient_scope"));
    }
    assert!(dich.thay.lock().expect("lock").is_empty());
}

#[tokio::test]
async fn test_khong_khoa_401_sai_phuong_thuc_405_va_than_vuot_tran_413() {
    let tmp = ThuMucTam::tao("nghe_cong");
    let dich = dich_tep_gia("/v1/audio/transcriptions", 200, "application/json", b"{}".to_vec(), None).await;
    ghi_tu_xa(tmp.path(), dich.cong, Some(&["nghe"]));
    let cfg = cau_hinh_tu_map(tmp.path(), &[("WEB2API_TEST_CHO_PHEP_LOOPBACK", "1"), ("WEB2API_THAN_TOI_DA_MB", "1")]);
    let app = app_voi_cau_hinh(cfg);
    let req = Request::builder().method(Method::POST).uri("/v1/audio/transcriptions")
        .header("Content-Type", format!("multipart/form-data; boundary={RANH}")).body(Body::from(thoi_multipart(&[("model", None, "", b"txa/w")]))).expect("req");
    assert_eq!(app.clone().oneshot(req).await.expect("resp").status(), StatusCode::UNAUTHORIZED);
    for duong in ["/v1/audio/transcriptions", "/v1/images/edits"] {
        let req = Request::builder().method(Method::GET).uri(duong).header("Authorization", format!("Bearer {KHOA_QT_GIA}")).body(Body::empty()).expect("req");
        let (st, h, _) = doc_json(app.clone().oneshot(req).await.expect("resp")).await;
        assert_eq!(st, StatusCode::METHOD_NOT_ALLOWED, "{duong}");
        assert_eq!(h.get("allow").and_then(|v| v.to_str().ok()), Some("POST"));
    }
    let to = vec![7_u8; 1024 * 1024 + 10];
    let (st, _, b) = doc_json(app.oneshot(post_mp("/v1/audio/transcriptions", KHOA_QT_GIA, &[("model", None, "", b"txa/w"), ("file", Some("a.wav"), "audio/wav", &to)])).await.expect("resp")).await;
    assert_eq!(st, StatusCode::PAYLOAD_TOO_LARGE);
    assert_eq!(b["error"]["code"], json!("request_too_large"));
    assert!(dich.thay.lock().expect("lock").is_empty());
}

#[tokio::test]
async fn test_module_khong_co_kha_nang_va_module_python_cuc_bo() {
    for kn in [None, Some(&["chat"][..])] {
        let tmp = ThuMucTam::tao("nghe_kn");
        let dich = dich_tep_gia("/v1/audio/transcriptions", 200, "application/json", b"{}".to_vec(), None).await;
        ghi_tu_xa(tmp.path(), dich.cong, kn);
        let app = app_tu_xa(tmp.path());
        let (st, _, b) = doc_json(app.oneshot(post_mp("/v1/audio/transcriptions", KHOA_QT_GIA, &[("model", None, "", b"txa/w"), ("file", Some("a.wav"), "audio/wav", WAV)])).await.expect("resp")).await;
        assert_eq!(st, StatusCode::NOT_IMPLEMENTED);
        assert_eq!(b["error"]["code"], json!("capability_not_supported"));
        assert!(dich.thay.lock().expect("lock").is_empty());
    }
    let tmp = ThuMucTam::tao("nghe_py");
    ghi_manifest_module(tmp.path(), "mod-py", "mp", &["chat", "nghe"]);
    ghi_modules_da_cai(tmp.path(), &["mod-py"]);
    let app = app_tu_xa(tmp.path());
    let (st, _, b) = doc_json(app.oneshot(post_mp("/v1/audio/transcriptions", KHOA_QT_GIA, &[("model", None, "", b"mp/w"), ("file", Some("a.wav"), "audio/wav", WAV)])).await.expect("resp")).await;
    assert_eq!(st, StatusCode::NOT_IMPLEMENTED);
    assert_eq!(b["error"]["code"], json!("not_yet_ported"));
}
