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

#[tokio::test]
async fn test_healthz_va_health_mo_khong_lo_bi_mat() {
    let tmp = ThuMucTam::tao("health");
    let app = app_voi_cau_hinh(cau_hinh_tu_map(tmp.path(), &[]));

    for duong in ["/healthz", "/health"] {
        let req = Request::builder()
            .method(Method::GET)
            .uri(duong)
            .body(Body::empty())
            .expect("req");
        let resp = app.clone().oneshot(req).await.expect("resp");
        let (status, _, body) = doc_json(resp).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body.get("ok"), Some(&json!(true)));
        assert_eq!(body.get("phien_ban"), Some(&json!(phien_ban())));
        let text = body.to_string();
        assert!(!text.contains(KHOA_QT_GIA));
        assert!(!text.contains("admin_key"));
    }
}

#[tokio::test]
async fn test_v1_khong_khoa_tra_401() {
    let tmp = ThuMucTam::tao("v1_no_auth");
    let app = app_voi_cau_hinh(cau_hinh_tu_map(tmp.path(), &[]));

    let req = Request::builder()
        .method(Method::GET)
        .uri("/v1/models")
        .body(Body::empty())
        .expect("req");
    let (status, headers, body) = doc_json(app.oneshot(req).await.expect("resp")).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    assert_eq!(headers.get("www-authenticate").and_then(|v| v.to_str().ok()), Some("Bearer"));
    assert_eq!(body["error"]["code"], json!("invalid_api_key"));
}

#[tokio::test]
async fn test_v1_sai_khoa_tra_401() {
    let tmp = ThuMucTam::tao("v1_bad_auth");
    let app = app_voi_cau_hinh(cau_hinh_tu_map(tmp.path(), &[]));

    let req = Request::builder()
        .method(Method::GET)
        .uri("/v1/models")
        .header("Authorization", "Bearer khoa-sai-khong-hop-le")
        .body(Body::empty())
        .expect("req");
    let (status, _, body) = doc_json(app.oneshot(req).await.expect("resp")).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    assert_eq!(body["error"]["code"], json!("invalid_api_key"));
}

#[tokio::test]
async fn test_api_quan_tri_khong_khoa_tra_401() {
    let tmp = ThuMucTam::tao("api_no_auth");
    let app = app_voi_cau_hinh(cau_hinh_tu_map(tmp.path(), &[]));

    let req = Request::builder()
        .method(Method::GET)
        .uri("/api/modules")
        .body(Body::empty())
        .expect("req");
    let (status, _, body) = doc_json(app.oneshot(req).await.expect("resp")).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    assert_eq!(body["error"]["code"], json!("invalid_api_key"));
}

#[tokio::test]
async fn test_api_quan_tri_khoa_khach_tra_403() {
    let tmp = ThuMucTam::tao("api_guest_403");
    ghi_khoa_khach(
        tmp.path(),
        json!({
            "khoa": [{
                "id": "kk_001",
                "nhan": "Khách",
                "bat": true,
                "pham_vi": ["*"],
                "bam": BAM_1
            }]
        }),
    );
    let app = app_voi_cau_hinh(cau_hinh_tu_map(tmp.path(), &[]));

    let req = Request::builder()
        .method(Method::GET)
        .uri("/api/modules")
        .header("Authorization", format!("Bearer {KHOA_KHACH_1}"))
        .body(Body::empty())
        .expect("req");
    let (status, _, body) = doc_json(app.clone().oneshot(req).await.expect("resp")).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(body["error"]["code"], json!("forbidden"));

    // Khoá quản trị hợp lệ trả 200 trên /api/modules (đã chuyển sang máy chủ Rust)
    let req_qt = Request::builder()
        .method(Method::GET)
        .uri("/api/modules")
        .header("Authorization", format!("Bearer {KHOA_QT_GIA}"))
        .body(Body::empty())
        .expect("req");
    let (status_qt, _, body_qt) = doc_json(app.clone().oneshot(req_qt).await.expect("resp")).await;
    assert_eq!(status_qt, StatusCode::OK);
    assert!(body_qt["modules"].is_array());

    // Khoá quản trị hợp lệ vẫn trả 501 not_yet_ported trên đường /api/* chưa chuyển
    let req_chua = Request::builder()
        .method(Method::GET)
        .uri("/api/chua-chuyen-test")
        .header("Authorization", format!("Bearer {KHOA_QT_GIA}"))
        .body(Body::empty())
        .expect("req");
    let (status_chua, _, body_chua) = doc_json(app.oneshot(req_chua).await.expect("resp")).await;
    assert_eq!(status_chua, StatusCode::NOT_IMPLEMENTED);
    assert_eq!(body_chua["error"]["code"], json!("not_yet_ported"));
}

#[tokio::test]
async fn test_trang_dc_html_khoa_khach_tra_403() {
    let tmp = ThuMucTam::tao("dc_html_403");
    ghi_khoa_khach(
        tmp.path(),
        json!({
            "khoa": [{
                "id": "kk_001",
                "nhan": "Khách",
                "bat": true,
                "pham_vi": ["*"],
                "bam": BAM_1
            }]
        }),
    );
    let web = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../web");
    let app = app_voi_cau_hinh(cau_hinh_tu_map(
        tmp.path(),
        &[("WEB2API_WEB_DIR", web.to_str().expect("đường thư mục web"))],
    ));

    let req = Request::builder()
        .method(Method::GET)
        .uri("/He-thong%2edc%2ehtml")
        .header("Authorization", format!("Bearer {KHOA_KHACH_1}"))
        .body(Body::empty())
        .expect("req");
    let (status, _, body) = doc_json(app.clone().oneshot(req).await.expect("resp")).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(body["error"]["code"], json!("forbidden"));

    let req_khong_co = Request::builder()
        .method(Method::GET)
        .uri("/Khong-ton-tai.dc.html")
        .header("Authorization", format!("Bearer {KHOA_KHACH_1}"))
        .body(Body::empty())
        .expect("req");
    let (status_kc, _, body_kc) = doc_json(app.clone().oneshot(req_khong_co).await.expect("resp")).await;
    assert_eq!(status_kc, StatusCode::FORBIDDEN);
    assert_eq!(body_kc["error"]["code"], json!("forbidden"));

    let req_qt = Request::builder()
        .method(Method::GET)
        .uri("/He-thong.dc.html")
        .header("Authorization", format!("Bearer {KHOA_QT_GIA}"))
        .body(Body::empty())
        .expect("req");
    let resp_qt = app.clone().oneshot(req_qt).await.expect("resp");
    assert_eq!(resp_qt.status(), StatusCode::OK);
    assert!(resp_qt.headers()["content-type"].to_str().unwrap().starts_with("text/html"));

    let req_no_auth = Request::builder()
        .method(Method::GET)
        .uri("/He-thong.dc.html")
        .body(Body::empty())
        .expect("req");
    let resp = app.oneshot(req_no_auth).await.expect("resp");
    assert_eq!(resp.status(), StatusCode::OK);
    assert!(resp.headers()["content-type"].to_str().unwrap().starts_with("text/html"));
}

#[tokio::test]
async fn test_khoa_khach_pham_vi_module_a_goi_module_b_tra_403_idor() {
    let tmp = ThuMucTam::tao("idor_mod");
    ghi_manifest_module(tmp.path(), "mod-a", "ma", &["chat"]);
    ghi_manifest_module(tmp.path(), "mod-b", "mb", &["chat"]);
    ghi_modules_da_cai(tmp.path(), &["mod-a", "mod-b"]);
    ghi_khoa_khach(
        tmp.path(),
        json!({
            "khoa": [{
                "id": "kk_mod_a",
                "nhan": "Chỉ mod-a",
                "bat": true,
                "pham_vi": ["chat@mod-a"],
                "bam": BAM_1
            }]
        }),
    );
    let app = app_voi_cau_hinh(cau_hinh_tu_map(tmp.path(), &[]));

    let req = Request::builder()
        .method(Method::POST)
        .uri("/v1/chat/completions")
        .header("Authorization", format!("Bearer {KHOA_KHACH_1}"))
        .header("Content-Type", "application/json")
        .body(Body::from(
            json!({
                "model": "mb/chat-1",
                "messages": [{"role": "user", "content": "xin chào"}]
            })
            .to_string(),
        ))
        .expect("req");
    let (status, _, body) = doc_json(app.oneshot(req).await.expect("resp")).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(body["error"]["code"], json!("insufficient_scope"));
}

#[tokio::test]
async fn test_khoa_khach_mo_rong_scope_header_tra_403() {
    let tmp = ThuMucTam::tao("scope_expand");
    ghi_khoa_khach(
        tmp.path(),
        json!({
            "khoa": [{
                "id": "kk_chat",
                "nhan": "Chỉ chat",
                "bat": true,
                "pham_vi": ["chat"],
                "bam": BAM_1
            }]
        }),
    );
    let app = app_voi_cau_hinh(cau_hinh_tu_map(tmp.path(), &[]));

    for header_ten in ["X-Web2api-Scope", "X-Scope"] {
        let req = Request::builder()
            .method(Method::GET)
            .uri("/v1/models")
            .header("Authorization", format!("Bearer {KHOA_KHACH_1}"))
            .header(header_ten, "anh")
            .body(Body::empty())
            .expect("req");
        let (status, _, body) = doc_json(app.clone().oneshot(req).await.expect("resp")).await;
        assert_eq!(status, StatusCode::FORBIDDEN);
        assert_eq!(body["error"]["code"], json!("insufficient_scope"));
    }
}

#[test]
fn test_khoa_khach_sao_khong_bao_gom_kha_nang_nguy_hiem() {
    let dt = DanhTinh {
        loai: LoaiNguoiGoi::Khach,
        id: "kk_sao".to_string(),
        pham_vi: vec!["*".to_string()],
    };
    assert!(kiem_tra_pham_vi(&dt, &["chat"], None, None).is_ok());
    assert!(kiem_tra_pham_vi(&dt, &["anh"], None, None).is_ok());
    assert!(kiem_tra_pham_vi(&dt, &["trinh_duyet"], None, None).is_err());
    assert!(kiem_tra_pham_vi(&dt, &["thiet_bi:ghi"], None, None).is_err());
    assert!(kiem_tra_pham_vi(&dt, &["gui:mod-a"], None, None).is_err());
    // Khả năng lạ phải đóng-khi-lỗi (coi là nguy hiểm).
    assert!(kiem_tra_pham_vi(&dt, &["kha_nang_la_chua_biet"], None, None).is_err());
}

#[tokio::test]
async fn test_khoa_khach_bi_tat_hoac_het_han_tra_401() {
    let tmp = ThuMucTam::tao("disabled_or_expired");
    ghi_khoa_khach(
        tmp.path(),
        json!({
            "khoa": [
                {
                    "id": "kk_tat",
                    "nhan": "Tắt",
                    "bat": false,
                    "pham_vi": ["chat"],
                    "bam": BAM_1
                },
                {
                    "id": "kk_het_han",
                    "nhan": "Hết hạn",
                    "bat": true,
                    "pham_vi": ["chat"],
                    "bam": BAM_2,
                    "het_han": "2020-01-01T00:00:00Z"
                }
            ]
        }),
    );
    let app = app_voi_cau_hinh(cau_hinh_tu_map(tmp.path(), &[]));

    for token in [KHOA_KHACH_1, KHOA_KHACH_2] {
        let req = Request::builder()
            .method(Method::GET)
            .uri("/v1/models")
            .header("Authorization", format!("Bearer {token}"))
            .body(Body::empty())
            .expect("req");
        let (status, _, body) = doc_json(app.clone().oneshot(req).await.expect("resp")).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED);
        assert_eq!(body["error"]["code"], json!("invalid_api_key"));
    }
}

#[tokio::test]
async fn test_khoa_khach_xoay_khoa_bam_cu_con_han_va_het_han() {
    let tmp = ThuMucTam::tao("rotate_key");
    ghi_khoa_khach(
        tmp.path(),
        json!({
            "khoa": [{
                "id": "kk_xoay",
                "nhan": "Xoay còn hạn",
                "bat": true,
                "pham_vi": ["chat"],
                "bam": BAM_1,
                "bam_cu": BAM_CU,
                "cu_het_han": "2099-01-01T00:00:00Z"
            }]
        }),
    );
    let app = app_voi_cau_hinh(cau_hinh_tu_map(tmp.path(), &[]));

    // Khoá mới và khoá cũ còn hạn đều hợp lệ.
    for token in [KHOA_KHACH_1, KHOA_KHACH_CU] {
        let req = Request::builder()
            .method(Method::GET)
            .uri("/v1/models")
            .header("Authorization", format!("Bearer {token}"))
            .body(Body::empty())
            .expect("req");
        let (status, _, _) = doc_json(app.clone().oneshot(req).await.expect("resp")).await;
        assert_eq!(status, StatusCode::OK);
    }

    // Cập nhật cu_het_han về quá khứ → khoá cũ bị 401, khoá mới vẫn 200 (kiểm tra stat-cache nạp lại!).
    ghi_khoa_khach(
        tmp.path(),
        json!({
            "khoa": [{
                "id": "kk_xoay",
                "nhan": "Xoay đã hết hạn rồi",
                "bat": true,
                "pham_vi": ["chat"],
                "bam": BAM_1,
                "bam_cu": BAM_CU,
                "cu_het_han": "2020-01-01T00:00:00Z"
            }]
        }),
    );

    let req_cu = Request::builder()
        .method(Method::GET)
        .uri("/v1/models")
        .header("Authorization", format!("Bearer {KHOA_KHACH_CU}"))
        .body(Body::empty())
        .expect("req");
    let (st_cu, _, _) = doc_json(app.clone().oneshot(req_cu).await.expect("resp")).await;
    assert_eq!(st_cu, StatusCode::UNAUTHORIZED);

    let req_moi = Request::builder()
        .method(Method::GET)
        .uri("/v1/models")
        .header("Authorization", format!("Bearer {KHOA_KHACH_1}"))
        .body(Body::empty())
        .expect("req");
    let (st_moi, _, _) = doc_json(app.oneshot(req_moi).await.expect("resp")).await;
    assert_eq!(st_moi, StatusCode::OK);
}

#[tokio::test]
async fn test_khoa_khach_chu_bi_tat_hoac_ha_tran_tra_401_403() {
    let tmp = ThuMucTam::tao("owner_policy");
    ghi_khoa_khach(
        tmp.path(),
        json!({
            "khoa": [
                {
                    "id": "kk_chu_tat",
                    "nhan": "Chủ tắt",
                    "bat": true,
                    "pham_vi": ["chat"],
                    "chu_id": "nd_tat",
                    "bam": BAM_1
                },
                {
                    "id": "kk_chu_ha_tran",
                    "nhan": "Chủ hạ trần",
                    "bat": true,
                    "pham_vi": ["*"],
                    "chu_id": "nd_anh",
                    "bam": BAM_2
                }
            ]
        }),
    );
    fs::write(
        tmp.path().join("nguoi_dung.json"),
        serde_json::to_vec_pretty(&json!({
            "nguoi_dung": [
                {"id": "nd_tat", "vai": "user", "bat": false, "pham_vi_toi_da": ["chat"]},
                {"id": "nd_anh", "vai": "user", "bat": true, "pham_vi_toi_da": ["anh"]}
            ]
        }))
        .expect("serialize"),
    )
    .expect("ghi nguoi_dung.json");

    let app = app_voi_cau_hinh(cau_hinh_tu_map(tmp.path(), &[]));

    // Chủ bị tắt → 401
    let req_tat = Request::builder()
        .method(Method::GET)
        .uri("/v1/models")
        .header("Authorization", format!("Bearer {KHOA_KHACH_1}"))
        .body(Body::empty())
        .expect("req");
    let (st_tat, _, _) = doc_json(app.clone().oneshot(req_tat).await.expect("resp")).await;
    assert_eq!(st_tat, StatusCode::UNAUTHORIZED);

    // Chủ hạ trần xuống ["anh"] → gọi /v1/chat/completions bị 403 insufficient_scope
    let req_ha = Request::builder()
        .method(Method::POST)
        .uri("/v1/chat/completions")
        .header("Authorization", format!("Bearer {KHOA_KHACH_2}"))
        .header("Content-Type", "application/json")
        .body(Body::from(
            json!({"model": "x/y", "messages": [{"role": "user", "content": "hi"}]}).to_string(),
        ))
        .expect("req");
    let (st_ha, _, body_ha) = doc_json(app.oneshot(req_ha).await.expect("resp")).await;
    assert_eq!(st_ha, StatusCode::FORBIDDEN);
    assert_eq!(body_ha["error"]["code"], json!("insufficient_scope"));
}

#[tokio::test]
async fn test_khoa_khach_hong_tra_503_cho_dang_w2a_va_401_cho_chuoi_la() {
    let tmp = ThuMucTam::tao("corrupt_guest_store");
    fs::write(tmp.path().join("khoa_khach.json"), b"{khong phai json").expect("ghi tệp hỏng");
    let app = app_voi_cau_hinh(cau_hinh_tu_map(tmp.path(), &[]));

    let req_w2a = Request::builder()
        .method(Method::GET)
        .uri("/v1/models")
        .header("Authorization", format!("Bearer {KHOA_KHACH_1}"))
        .body(Body::empty())
        .expect("req");
    let (st_w2a, _, body_w2a) = doc_json(app.clone().oneshot(req_w2a).await.expect("resp")).await;
    assert_eq!(st_w2a, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(body_w2a["error"]["code"], json!("guest_key_store_unreadable"));

    let req_la = Request::builder()
        .method(Method::GET)
        .uri("/v1/models")
        .header("Authorization", "Bearer chuoi-la-khong-phai-w2a")
        .body(Body::empty())
        .expect("req");
    let (st_la, _, body_la) = doc_json(app.clone().oneshot(req_la).await.expect("resp")).await;
    assert_eq!(st_la, StatusCode::UNAUTHORIZED);
    assert_eq!(body_la["error"]["code"], json!("invalid_api_key"));

    // Khoá quản trị vẫn hoạt động bình thường dù khoa_khach.json hỏng.
    let req_qt = Request::builder()
        .method(Method::GET)
        .uri("/v1/models")
        .header("Authorization", format!("Bearer {KHOA_QT_GIA}"))
        .body(Body::empty())
        .expect("req");
    let (st_qt, _, _) = doc_json(app.oneshot(req_qt).await.expect("resp")).await;
    assert_eq!(st_qt, StatusCode::OK);
}

#[test]
fn test_admin_key_w2a1_va_chong_ha_cap_ban_ro() {
    let tmp = ThuMucTam::tao("admin_w2a1");
    let stub = BoGiaiMaStub::moi();
    let khoa: [u8; 32] = [
        0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20, 21, 22, 23, 24,
        25, 26, 27, 28, 29, 30, 31,
    ];
    let nonce = [7_u8; 12];
    let admin_path = tmp.path().join("admin_key");
    let goi = stub.dong_goi(&khoa, &nonce, b"admin_key", KHOA_QT_GIA.as_bytes());
    fs::write(&admin_path, goi).expect("ghi admin_key W2A1");

    let mut ch = CauHinh::tu_tra_cuu(|ten| match ten {
        "WEB2API_DATA" => Some(tmp.path().to_string_lossy().to_string()),
        "WEB2API_KHOA_CHINH" => Some(KHOA_CHINH_HEX.to_string()),
        _ => None,
    });
    assert_eq!(
        doc_admin_key_chi_doc(&ch, stub.as_ref()).expect("giải mã W2A1"),
        Some(KHOA_QT_GIA.to_string())
    );

    // Hạ cấp về bản rõ khi đã cấu hình khoá chính và !cho_doc_ro → phải từ chối!
    fs::write(&admin_path, KHOA_QT_GIA.as_bytes()).expect("ghi bản rõ");
    assert!(doc_admin_key_chi_doc(&ch, stub.as_ref()).is_err());

    // Bật WEB2API_CHO_DOC_RO=1 (và !bat_buoc_ma_hoa) → cho phép đọc di trú.
    ch.cho_doc_ro = true;
    assert_eq!(
        doc_admin_key_chi_doc(&ch, stub.as_ref()).expect("cho_doc_ro"),
        Some(KHOA_QT_GIA.to_string())
    );

    // Khi bat_buoc_ma_hoa=1, CauHinh tự ép cho_doc_ro=false → từ chối bản rõ.
    let ch_bat_buoc = CauHinh::tu_tra_cuu(|ten| match ten {
        "WEB2API_DATA" => Some(tmp.path().to_string_lossy().to_string()),
        "WEB2API_KHOA_CHINH" => Some(KHOA_CHINH_HEX.to_string()),
        "WEB2API_BAT_BUOC_MA_HOA" => Some("1".to_string()),
        "WEB2API_CHO_DOC_RO" => Some("1".to_string()),
        _ => None,
    });
    assert!(!ch_bat_buoc.cho_doc_ro);
    assert!(doc_admin_key_chi_doc(&ch_bat_buoc, stub.as_ref()).is_err());
}

#[test]
fn test_khoa_chinh_tep_trong_data_hoac_quyen_rong_bi_tu_choi() {
    let tmp = ThuMucTam::tao("master_key_file");
    let data_dir = tmp.path().join("data");
    fs::create_dir_all(&data_dir).expect("tạo data");

    // 1. Tệp khoá chính nằm TRONG data_dir → từ chối.
    let trong_data = data_dir.join("master.key");
    fs::write(&trong_data, KHOA_CHINH_HEX).expect("ghi");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&trong_data, fs::Permissions::from_mode(0o600)).expect("chmod");
    }
    assert!(kiem_tra_tep_khoa_chinh(&trong_data, &data_dir).is_err());

    // 2. Tệp khoá chính ngoài data_dir nhưng quyền rộng (0644) → từ chối trên Unix.
    let ngoai_data = tmp.path().join("master_outside.key");
    fs::write(&ngoai_data, KHOA_CHINH_HEX).expect("ghi");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&ngoai_data, fs::Permissions::from_mode(0o644)).expect("chmod");
        assert!(kiem_tra_tep_khoa_chinh(&ngoai_data, &data_dir).is_err());

        // Đổi sang 0600 → hợp lệ!
        fs::set_permissions(&ngoai_data, fs::Permissions::from_mode(0o600)).expect("chmod");
    }
    assert!(kiem_tra_tep_khoa_chinh(&ngoai_data, &data_dir).is_ok());

    // 3. Tệp khoá chính toàn byte giống nhau (entropy < 8) → từ chối.
    let khoa_yeu = tmp.path().join("weak.key");
    fs::write(&khoa_yeu, [0x42_u8; 32]).expect("ghi");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&khoa_yeu, fs::Permissions::from_mode(0o600)).expect("chmod");
    }
    assert!(kiem_tra_tep_khoa_chinh(&khoa_yeu, &data_dir).is_err());
}

#[test]
fn test_duong_dan_traversal_bi_tu_choi() {
    let tmp = ThuMucTam::tao("traversal");
    let data_dir = tmp.path().join("data");
    fs::create_dir_all(data_dir.join("bi_mat")).expect("tạo bi_mat");

    assert!(duong_an_toan_trong_goc(&data_dir, "../ngoai.json").is_err());
    assert!(duong_an_toan_trong_goc(&data_dir, "bi_mat/../../ngoai.json").is_err());
    assert!(duong_an_toan_trong_goc(&data_dir, "/etc/passwd").is_err());
    assert!(duong_an_toan_trong_goc(&data_dir, "bi_mat\\..\\x.json").is_err());
    assert!(duong_an_toan_trong_goc(&data_dir, "").is_err());

    let hop_le = duong_an_toan_trong_goc(&data_dir, "bi_mat/tu-xa-a.json").expect("hợp lệ");
    assert_eq!(
        tinh_aad(&hop_le, &data_dir).expect("aad"),
        "bi_mat/tu-xa-a.json"
    );

    #[cfg(unix)]
    {
        let dich_ngoai = tmp.path().join("ngoai.json");
        fs::write(&dich_ngoai, b"{}").expect("ghi");
        let link_trong = data_dir.join("bi_mat").join("link.json");
        std::os::unix::fs::symlink(&dich_ngoai, &link_trong).expect("symlink");
        assert!(duong_an_toan_trong_goc(&data_dir, "bi_mat/link.json").is_err());
    }
}

#[tokio::test]
async fn test_ssrf_chan_loopback_link_local_cgnat_userinfo() {
    // Chặn loopback khi !cho_phep_loopback
    assert!(!la_ip_hop_le(IpAddr::V4(Ipv4Addr::new(127, 0, 0, 1)), false));
    assert!(la_ip_hop_le(IpAddr::V4(Ipv4Addr::new(127, 0, 0, 1)), true));
    assert!(!la_ip_hop_le(IpAddr::V6(Ipv6Addr::LOCALHOST), false));
    // Chặn unspecified, link-local, CGNAT, multicast
    assert!(!la_ip_hop_le(IpAddr::V4(Ipv4Addr::UNSPECIFIED), true));
    assert!(!la_ip_hop_le(IpAddr::V4(Ipv4Addr::new(169, 254, 169, 254)), true));
    assert!(!la_ip_hop_le(IpAddr::V4(Ipv4Addr::new(100, 64, 0, 1)), true));
    assert!(!la_ip_hop_le(IpAddr::V4(Ipv4Addr::new(224, 0, 0, 1)), true));
    // Chặn IPv6-mapped IPv4 và 6to4 nhúng loopback/link-local
    let mapped_ll: IpAddr = "::ffff:169.254.169.254".parse().expect("parse");
    assert!(!la_ip_hop_le(mapped_ll, true));
    let six_to_four_loopback: IpAddr = "2002:7f00:1::".parse().expect("parse");
    assert!(!la_ip_hop_le(six_to_four_loopback, false));
    // Cho phép LAN RFC 1918 & ULA
    assert!(la_ip_hop_le(IpAddr::V4(Ipv4Addr::new(192, 168, 1, 220)), false));
    assert!(la_ip_hop_le(IpAddr::V4(Ipv4Addr::new(10, 0, 0, 5)), false));
    assert!(la_ip_hop_le("fd00::1".parse().expect("parse"), false));

    // Chặn userinfo & scheme lạ
    assert!(kiem_va_phan_giai_url("http://user:pass@192.168.1.10:8080/v1", false).await.is_err());
    assert!(kiem_va_phan_giai_url("file:///etc/passwd", false).await.is_err());
    assert!(kiem_va_phan_giai_url("http://169.254.169.254/latest", false).await.is_err());
    assert!(kiem_va_phan_giai_url("http://100.64.0.2:8000/v1", false).await.is_err());
    assert!(kiem_va_phan_giai_url("http://127.0.0.1:8000/v1", false).await.is_err());
    assert!(kiem_va_phan_giai_url("http://192.168.1.220:8000/v1", false).await.is_ok());
}

#[test]
fn test_tran_dong_thoi_tra_429_va_giai_phong_khi_drop() {
    let bo_dem = BoDemDongThoi::moi(Some(3), Some(2));
    let g1 = bo_dem.giu_cho(Some("kk_1")).expect("slot 1");
    let g2 = bo_dem.giu_cho(Some("kk_1")).expect("slot 2");
    assert_eq!(bo_dem.dang_chay(), (2, 2));

    // Vượt trần khách (2) → 429 + Retry-After
    let err_khach = bo_dem.giu_cho(Some("kk_1")).err().expect("phải 429");
    assert_eq!(err_khach.ma, 429);
    assert!(err_khach.tieu_de.iter().any(|(k, _)| k == "Retry-After"));

    // Khách khác vẫn giữ được slot thứ 3 toàn cục, slot thứ 4 vượt trần toàn cục.
    let g3 = bo_dem.giu_cho(Some("kk_2")).expect("slot 3");
    let err_toan_cuc = bo_dem.giu_cho(None).err().expect("phải 429 toàn cục");
    assert_eq!(err_toan_cuc.ma, 429);

    drop(g1);
    drop(g2);
    drop(g3);
    assert_eq!(bo_dem.dang_chay(), (0, 0));

    // Sau khi drop, lại giữ được slot mới.
    let _g_moi = bo_dem.giu_cho(Some("kk_1")).expect("slot sau drop");
}

#[tokio::test]
async fn test_v1_models_rong_khong_module_khong_loi() {
    let tmp = ThuMucTam::tao("models_empty");
    let app = app_voi_cau_hinh(cau_hinh_tu_map(tmp.path(), &[]));

    let req = Request::builder()
        .method(Method::GET)
        .uri("/v1/models")
        .header("Authorization", format!("Bearer {KHOA_QT_GIA}"))
        .body(Body::empty())
        .expect("req");
    let (status, _, body) = doc_json(app.oneshot(req).await.expect("resp")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body, json!({"object": "list", "data": []}));
}

#[tokio::test]
async fn test_v1_models_loc_theo_pham_vi_va_model_tat() {
    let tmp = ThuMucTam::tao("models_filter");
    ghi_manifest_module(tmp.path(), "mod-a", "ma", &["chat"]);
    ghi_manifest_module(tmp.path(), "mod-b", "mb", &["anh"]);
    ghi_modules_da_cai(tmp.path(), &["mod-a", "mod-b"]);

    fs::write(
        tmp.path().join("model.json"),
        serde_json::to_vec_pretty(&json!({
            "mod-a": {"tat": ["ma/model-tat"], "mac_dinh": {}}
        }))
        .expect("serialize"),
    )
    .expect("ghi model.json");

    fs::write(
        tmp.path().join("model_so.json"),
        serde_json::to_vec_pretty(&json!({
            "phien": 1,
            "modules": {
                "mod-a": {
                    "ma/model-1": {"nhan": "M1", "con": true},
                    "ma/model-tat": {"nhan": "Tat", "con": true}
                },
                "mod-b": {
                    "mb/img-1": {"nhan": "Img1", "con": true}
                }
            }
        }))
        .expect("serialize"),
    )
    .expect("ghi model_so.json");

    ghi_khoa_khach(
        tmp.path(),
        json!({
            "khoa": [{
                "id": "kk_chat_a",
                "nhan": "Chỉ chat mod-a",
                "bat": true,
                "pham_vi": ["chat@mod-a"],
                "bam": BAM_1
            }]
        }),
    );

    let app = app_voi_cau_hinh(cau_hinh_tu_map(tmp.path(), &[]));
    let req = Request::builder()
        .method(Method::GET)
        .uri("/v1/models")
        .header("Authorization", format!("Bearer {KHOA_KHACH_1}"))
        .body(Body::empty())
        .expect("req");
    let (status, _, body) = doc_json(app.oneshot(req).await.expect("resp")).await;
    assert_eq!(status, StatusCode::OK);
    let arr = body["data"].as_array().expect("data là mảng");
    let ids: Vec<&str> = arr.iter().filter_map(|x| x["id"].as_str()).collect();
    assert_eq!(ids, vec!["ma/model-1"]);
}

#[tokio::test]
async fn test_v1_chat_than_vuot_tran_tra_413() {
    let tmp = ThuMucTam::tao("chat_413");
    let ch = cau_hinh_tu_map(tmp.path(), &[("WEB2API_THAN_TOI_DA_MB", "0.0001")]);
    let app = app_voi_cau_hinh(ch);

    let than_lon = json!({
        "model": "txa/m1",
        "messages": [{"role": "user", "content": "a".repeat(1024)}]
    })
    .to_string();
    let req = Request::builder()
        .method(Method::POST)
        .uri("/v1/chat/completions")
        .header("Authorization", format!("Bearer {KHOA_QT_GIA}"))
        .header("Content-Type", "application/json")
        .body(Body::from(than_lon))
        .expect("req");
    let (status, _, body) = doc_json(app.oneshot(req).await.expect("resp")).await;
    assert_eq!(status, StatusCode::PAYLOAD_TOO_LARGE);
    assert_eq!(body["error"]["code"], json!("request_too_large"));
}

#[tokio::test]
async fn test_v1_chat_chuyen_tiep_tu_xa_chuan_hoa_tool_calls() {
    let tmp = ThuMucTam::tao("chat_forward");
    let seen_body: Arc<Mutex<Option<Value>>> = Arc::new(Mutex::new(None));
    let seen_auth: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));
    let seen_body_c = Arc::clone(&seen_body);
    let seen_auth_c = Arc::clone(&seen_auth);

    let mock_upstream = Router::new().route(
        "/v1/chat/completions",
        post(move |headers: HeaderMap, Json(body): Json<Value>| {
            let sb = Arc::clone(&seen_body_c);
            let sa = Arc::clone(&seen_auth_c);
            async move {
                *sa.lock().expect("lock") = headers
                    .get("authorization")
                    .and_then(|v| v.to_str().ok())
                    .map(str::to_string);
                *sb.lock().expect("lock") = Some(body);
                Json(json!({
                    "id": "chatcmpl-test-1",
                    "object": "chat.completion",
                    "choices": [{
                        "index": 0,
                        "message": {
                            "role": "assistant",
                            "tool_calls": [{
                                "id": "call_1",
                                "type": "function",
                                "function": {"name": "lay_tin", "arguments": "{}"}
                            }]
                        },
                        "finish_reason": "stop"
                    }]
                }))
            }
        }),
    );

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind mock");
    let addr = listener.local_addr().expect("addr");
    let server_handle = tokio::spawn(async move {
        let _ = axum::serve(listener, mock_upstream).await;
    });

    fs::write(
        tmp.path().join("tu_xa.json"),
        serde_json::to_vec_pretty(&json!({
            "modules": [{
                "id": "tu-xa-a",
                "ten": "Từ xa A",
                "tien_to": "txa",
                "base_url": format!("http://127.0.0.1:{}/v1", addr.port()),
                "bat": true
            }]
        }))
        .expect("serialize"),
    )
    .expect("ghi tu_xa.json");

    fs::create_dir_all(tmp.path().join("bi_mat")).expect("tạo bi_mat");
    fs::write(
        tmp.path().join("bi_mat").join("tu-xa-a.json"),
        serde_json::to_vec_pretty(&json!({
            "api_key": "khoa-dich-gia-0001"
        }))
        .expect("serialize"),
    )
    .expect("ghi bí mật");

    let ch = cau_hinh_tu_map(tmp.path(), &[("WEB2API_TEST_CHO_PHEP_LOOPBACK", "1")]);
    let app = app_voi_cau_hinh(ch);

    let req = Request::builder()
        .method(Method::POST)
        .uri("/v1/chat/completions")
        .header("Authorization", format!("Bearer {KHOA_QT_GIA}"))
        .header("Content-Type", "application/json")
        .body(Body::from(
            json!({
                "model": "txa/chat-1",
                "messages": [{"role": "user", "content": "gọi công cụ"}],
                "extra_content": {"thought_signature": "sig_123"}
            })
            .to_string(),
        ))
        .expect("req");

    let (status, _, body) = doc_json(app.oneshot(req).await.expect("resp")).await;
    server_handle.abort();

    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["choices"][0]["finish_reason"], json!("tool_calls"));
    assert_eq!(
        seen_auth.lock().expect("lock").as_deref(),
        Some("Bearer khoa-dich-gia-0001")
    );
    let forwarded = seen_body.lock().expect("lock").clone().expect("body");
    assert_eq!(forwarded["model"], json!("chat-1"));
    assert_eq!(
        forwarded["extra_content"]["thought_signature"],
        json!("sig_123")
    );
}

#[tokio::test]
async fn test_v1_chat_stream_model_la_tra_loi_chon_model_khong_phai_501() {
    let tmp = ThuMucTam::tao("chat_stream_501");
    let app = app_voi_cau_hinh(cau_hinh_tu_map(tmp.path(), &[]));

    let req = Request::builder()
        .method(Method::POST)
        .uri("/v1/chat/completions")
        .header("Authorization", format!("Bearer {KHOA_QT_GIA}"))
        .header("Content-Type", "application/json")
        .body(Body::from(
            json!({
                "model": "txa/chat-1",
                "stream": true,
                "messages": [{"role": "user", "content": "hi"}]
            })
            .to_string(),
        ))
        .expect("req");
    let (status, _, body) = doc_json(app.oneshot(req).await.expect("resp")).await;
    assert_ne!(status, StatusCode::NOT_IMPLEMENTED, "stream đã hỗ trợ: {body}");
    assert!(status.is_client_error() || status == StatusCode::SERVICE_UNAVAILABLE, "{status} {body}");
}

#[tokio::test]
async fn test_v1_sai_phuong_thuc_405_va_duong_la_404() {
    let tmp = ThuMucTam::tao("v1_405_404");
    let app = app_voi_cau_hinh(cau_hinh_tu_map(tmp.path(), &[]));

    let req_405 = Request::builder()
        .method(Method::POST)
        .uri("/v1/models")
        .header("Authorization", format!("Bearer {KHOA_QT_GIA}"))
        .body(Body::empty())
        .expect("req");
    let (st_405, hdr_405, body_405) = doc_json(app.clone().oneshot(req_405).await.expect("resp")).await;
    assert_eq!(st_405, StatusCode::METHOD_NOT_ALLOWED);
    assert_eq!(hdr_405.get("allow").and_then(|v| v.to_str().ok()), Some("GET"));
    assert_eq!(body_405["error"]["code"], json!("method_not_allowed"));

    let req_404 = Request::builder()
        .method(Method::GET)
        .uri("/v1/khong-ton-tai?api_key=bi-mat-khong-duoc-lo")
        .header("Authorization", format!("Bearer {KHOA_QT_GIA}"))
        .body(Body::empty())
        .expect("req");
    let (st_404, _, body_404) = doc_json(app.oneshot(req_404).await.expect("resp")).await;
    assert_eq!(st_404, StatusCode::NOT_FOUND);
    assert_eq!(body_404["error"]["code"], json!("unknown_endpoint"));
    let msg = body_404["error"]["message"].as_str().unwrap_or("");
    assert!(msg.contains("/v1/khong-ton-tai"));
    assert!(!msg.contains("bi-mat-khong-duoc-lo"));
}

#[tokio::test]
async fn test_tieu_de_bao_mat_co_mat_tren_moi_phan_hoi() {
    let tmp = ThuMucTam::tao("security_headers");
    let app = app_voi_cau_hinh(cau_hinh_tu_map(tmp.path(), &[]));

    let cac_yeu_cau = [
        ("/healthz", None),
        ("/v1/models", None),
        ("/v1/khong-co", Some(KHOA_QT_GIA)),
        ("/api/modules", None),
    ];

    for (uri, token) in cac_yeu_cau {
        let mut builder = Request::builder().method(Method::GET).uri(uri);
        if let Some(t) = token {
            builder = builder.header("Authorization", format!("Bearer {t}"));
        }
        let resp = app
            .clone()
            .oneshot(builder.body(Body::empty()).expect("req"))
            .await
            .expect("resp");
        let headers = resp.headers();
        assert_eq!(
            headers
                .get("x-content-type-options")
                .and_then(|v| v.to_str().ok()),
            Some("nosniff"),
            "thiếu nosniff ở {uri}"
        );
        assert_eq!(
            headers.get("x-frame-options").and_then(|v| v.to_str().ok()),
            Some("DENY"),
            "thiếu DENY ở {uri}"
        );
        assert_eq!(
            headers.get("referrer-policy").and_then(|v| v.to_str().ok()),
            Some("no-referrer"),
            "thiếu no-referrer ở {uri}"
        );
    }
}
