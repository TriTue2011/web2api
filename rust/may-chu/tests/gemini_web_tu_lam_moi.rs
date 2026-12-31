#![forbid(unsafe_code)]

mod chung_gemini;

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::Router;
use axum::body::{Body, Bytes, to_bytes};
use axum::extract::{Path as AxumPath, Query, State as AxumState};
use axum::http::{HeaderMap, Method, Request, StatusCode};
use axum::response::Response;
use axum::routing::{get, post};
use base64::{
    Engine as _,
    engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD},
};
use serde_json::{Value, json};
use tower::ServiceExt;

use may_chu::cau_hinh::CauHinh;
use may_chu::crypto::{
    BoBamSha256, BoGiaiMaKhoa, BoGiaiMaW2a1, TIEN_TO_MA_HOA, giai_ma_hex_32, ma_hoa_goi_w2a1,
    sha256_hex,
};
use may_chu::gemini_web::khoi_phuc::{REL_TEP_COOKIE_BEN, doc_cookies_ben_voi_crypto};
use may_chu::gemini_web::luong_moi::{BanTinProto, GiaTriProto, ma_hoa_proto};
use may_chu::{AppState, tao_router};

const KHOA_QT_GIA: &str = "khoa-qt-gia-tu-lam-moi-0001";
const KHOA_KHACH_GEMINI: &str = "w2a_0000000000000000000000000000000000000000002";
const KHOA_KHACH_SAO: &str = "w2a_0000000000000000000000000000000000000000003";
const KHOA_CHINH_HEX_GIA: &str =
    "000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f";
const KHOA_DN_GIA: &str = "khoa-dn-gia-0001";
const MAT_KHAU_GIA: &str = "mat-khau-gia-test-01";
const TOTP_GIA: &str = "AAAAAAAAAAAAAAAA";
const BOTGUARD_KEY_GIA: &str = "khoa-botguard-gia-tlm-00001";

// Vector W2A1 thật do Python `app.ham_khoa.ma_hoa` tạo với KHOA_CHINH_HEX_GIA.
const CT_TK_PY_B64: &str = "VzJBMQHAZaEKuMHuJ1dTTFQX1BOW6fAGa0xbMIsUlvURrQlI3T2BfxSptN/zjpKSsgtK9Wvno8qKLnwdZjc+TqexKBIXfBaien/vEG6DyZywPH1LwsWlbTQHCKndAXhvzLsOb/RlbxhEasqoZIf3CWraaeOAYoV6nLt4I7klMQFzfByUA69xX0RWEL4+jpblGVcT9CqSPdRgN0tpWNV7OZ3yTR78TIP6+SI3L0jyFHK9126ztb7IFOQgZ1An6keVSl1bFCrCt0Zp/WRpOJfZoBLkZo40q+8j";
const CT_META_PY_B64: &str = "VzJBMQH3UTUdnXdQvOAySyUlVllNn+8jJb+v6vcerQ4ESfFbbqMEqeeOYDbHz4Bnbe64gLrcVZJnzJ/qDTLPx3BL0YU943fpgjaalfapGsN6QDnHkwSnvt408YcQaLuE50FS0ti6W9tTL3isvdOeBMtZlbM9x+zYi2iHepE=";

struct ThuMucTam {
    duong_dan: PathBuf,
}

impl ThuMucTam {
    fn tao(nhan: &str) -> Self {
        static DEM: AtomicU64 = AtomicU64::new(0_u64);
        let id = DEM.fetch_add(1_u64, Ordering::Relaxed);
        let pid = std::process::id();
        let dir = std::env::temp_dir().join(format!("w2a-gemini-tlm-{nhan}-{pid}-{id}"));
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
    fn bam_hex(&self, du_lieu: &[u8]) -> Result<String, String> {
        Ok(sha256_hex(du_lieu))
    }
}

struct BoGiaiMaStub;

impl BoGiaiMaStub {
    fn rong() -> Self {
        Self
    }
}

impl BoGiaiMaKhoa for BoGiaiMaStub {
    fn giai_ma(
        &self,
        _khoa: &[u8; 32],
        _nonce: &[u8; 12],
        _ban_ma_va_tag: &[u8],
        _aad: &[u8],
    ) -> Result<Vec<u8>, String> {
        Err("BoGiaiMaStub không dùng cho dữ liệu mã hoá W2A1".to_string())
    }
}

fn id_mo_python(psid: &str) -> String {
    let hex = sha256_hex(psid.as_bytes());
    format!("tk-{}", &hex[..12_usize])
}

fn app_thuc(ch: CauHinh) -> Router {
    let state = AppState::moi(ch).expect("khởi tạo AppState::moi");
    tao_router(state)
}

fn cau_hinh_tu_map(data_dir: &Path, them: &[(&str, &str)]) -> CauHinh {
    let mut map: HashMap<String, String> = HashMap::new();
    map.insert(
        "WEB2API_DATA".to_string(),
        data_dir.to_string_lossy().to_string(),
    );
    map.insert("WEB2API_ADMIN_KEY".to_string(), KHOA_QT_GIA.to_string());
    map.insert("WEB2API_TEST_CHO_PHEP_LOOPBACK".to_string(), "1".to_string());
    map.insert("WEB2API_GEMINI_LAM_MOI_GIAY".to_string(), "0".to_string());
    for &(k, v) in them {
        map.insert(k.to_string(), v.to_string());
    }
    CauHinh::tu_tra_cuu(|ten| map.get(ten).cloned())
}

fn app_voi_crypto(ch: CauHinh, bo_giai_ma: Arc<dyn BoGiaiMaKhoa>) -> Router {
    let state =
        AppState::voi_crypto(ch, bo_giai_ma, Arc::new(BoBamStub)).expect("khởi tạo AppState");
    tao_router(state)
}

fn ghi_tep_voi_quyen(dir: &Path, rel: &str, noi_dung: &[u8], mode: u32) -> PathBuf {
    let p = dir.join(rel);
    if let Some(cha) = p.parent() {
        fs::create_dir_all(cha).expect("tạo thư mục cha");
    }
    fs::write(&p, noi_dung).expect("ghi tệp");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&p, fs::Permissions::from_mode(mode)).expect("chmod tệp");
    }
    #[cfg(not(unix))]
    let _ = mode;
    p
}

fn ghi_tep_cookie_0600(dir: &Path, ten: &str, noi_dung: &[u8]) -> PathBuf {
    ghi_tep_voi_quyen(dir, ten, noi_dung, 0o600_u32)
}

fn ghi_tep_cookie_0400(dir: &Path, ten: &str, noi_dung: &[u8]) -> PathBuf {
    ghi_tep_voi_quyen(dir, ten, noi_dung, 0o400_u32)
}

fn ghi_bi_mat_tho(dir: &Path, rel: &str, noi_dung: &[u8]) {
    let _ = ghi_tep_voi_quyen(dir, rel, noi_dung, 0o600_u32);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mut cha_opt = dir.join(rel).parent().map(Path::to_path_buf);
        while let Some(cha) = cha_opt {
            if cha == dir {
                break;
            }
            fs::set_permissions(&cha, fs::Permissions::from_mode(0o700_u32)).expect("chmod 0700");
            cha_opt = cha.parent().map(Path::to_path_buf);
        }
    }
}

fn ghi_bi_mat_w2a1(dir: &Path, rel: &str, gia_tri: &Value) {
    let khoa = giai_ma_hex_32(KHOA_CHINH_HEX_GIA).expect("giải mã khoá chính test");
    let raw = serde_json::to_vec(gia_tri).expect("serialize bí mật");
    let goi = ma_hoa_goi_w2a1(&khoa, &raw, rel.as_bytes()).expect("mã hoá W2A1 thật");
    ghi_bi_mat_tho(dir, rel, &goi);
}

#[tokio::test]
async fn test_ho_so_suy_tu_email_khong_trung_dau_cau_hay_mien() {
    use may_chu::gemini_web::khoi_phuc::{
        KetQuaDangNhapLai, TaiKhoanLuuGemini, ThamSoDangNhapLai,
        goi_dang_nhap_lai_may_dang_nhap, kiem_ho_so_hop_le,
    };

    let (dv, da_nhan, may) = may_onboard_gia().await;
    let dau = "x".repeat(60);
    for email in [
        "gia.01@mot.invalid".to_string(),
        "gia-01@mot.invalid".to_string(),
        "gia.01@hai.invalid".to_string(),
        " GIA.01@MOT.INVALID ".to_string(),
        format!("{dau}1@mot.invalid"),
        format!("{dau}2@mot.invalid"),
    ] {
        let tai_khoan = TaiKhoanLuuGemini {
            id: "tk-gia".to_string(),
            email,
            mat_khau: String::new(),
            totp_secret: String::new(),
            ho_so: None,
            cach_dang_nhap: "google".to_string(),
        };
        let kq = goi_dang_nhap_lai_may_dang_nhap(&ThamSoDangNhapLai {
            cau_hinh_dv: &dv,
            tai_khoan: &tai_khoan,
            cho_phep_loopback: true,
            cho_toi_da: Duration::from_secs(5),
            poll_ms: 10,
        }).await;
        assert!(matches!(kq, KetQuaDangNhapLai::CanNguoi { .. }));
    }
    may.abort();
    let ds = da_nhan.lock().expect("khoá");
    assert_eq!(ds.len(), 6);
    assert_ne!(ds[0], ds[1]);
    assert_ne!(ds[0], ds[2]);
    assert_eq!(ds[0], ds[3]);
    assert_ne!(ds[4], ds[5]);
    assert_eq!(kiem_ho_so_hop_le(&ds[4]).expect("tên hợp lệ"), ds[4]);
}

#[tokio::test]
async fn test_dang_nhap_lai_khong_dung_ho_so_du_phong_trung_ho_so_chinh() {
    use may_chu::gemini_web::khoi_phuc::{
        KetQuaDangNhapLai, ThamSoDangNhapLai, doc_tai_khoan_da_luu_gemini,
        goi_dang_nhap_lai_may_dang_nhap,
    };

    let tmp = ThuMucTam::tao("ho-so-du-phong");
    let kho = json!({
        "a_du_phong": {
            "nhom": "google",
            "email": "phu@thu.invalid",
            "cach_dang_nhap": "google",
            "ho_so_google": null,
            "ho_so": " google-chinh "
        },
        "b_chinh": {
            "nhom": "google",
            "email": "chinh@thu.invalid",
            "cach_dang_nhap": "google",
            "ho_so_google": "google-chinh"
        },
        "c_rieng": {
            "nhom": "google",
            "email": "rieng@thu.invalid",
            "cach_dang_nhap": "google",
            "ho_so_google": "  ",
            "ho_so": " google-da-luu "
        }
    });
    ghi_bi_mat_tho(tmp.path(), "bi_mat/_tai_khoan_da_luu.json", kho.to_string().as_bytes());
    let ch = cau_hinh_tu_map(tmp.path(), &[]);
    let tai_khoan = doc_tai_khoan_da_luu_gemini(&ch, &BoGiaiMaStub::rong())
        .expect("đọc kho tài khoản");
    assert_eq!(tai_khoan.len(), 3);

    let (dv, da_nhan, may) = may_onboard_gia().await;
    for tk in &tai_khoan {
        let kq = goi_dang_nhap_lai_may_dang_nhap(&ThamSoDangNhapLai {
            cau_hinh_dv: &dv,
            tai_khoan: tk,
            cho_phep_loopback: true,
            cho_toi_da: Duration::from_secs(5),
            poll_ms: 10,
        }).await;
        assert!(matches!(kq, KetQuaDangNhapLai::CanNguoi { .. }));
    }
    may.abort();

    let ds = da_nhan.lock().expect("khoá");
    assert_eq!(ds.len(), 3);
    assert_ne!(ds[0], ds[1]);
    let bam = sha256_hex(tai_khoan[0].email.as_bytes());
    assert_eq!(ds[0], format!("google-phu_{}", &bam[..24]));
    assert_eq!(ds[1], "google-chinh");
    assert_eq!(ds[2], "google-da-luu");
}

#[tokio::test]
async fn test_dang_nhap_lai_khong_nhan_ho_so_cu_cua_email_co_hai_id() {
    use may_chu::gemini_web::khoi_phuc::{
        KetQuaDangNhapLai, ThamSoDangNhapLai, doc_tai_khoan_da_luu_gemini,
        goi_dang_nhap_lai_may_dang_nhap,
    };

    let tmp = ThuMucTam::tao("ho-so-hai-id");
    let kho = json!({
        "a": {"nhom": "google", "email": "a@example.invalid", "cach_dang_nhap": "google",
              "ho_so_google": null, "ho_so": "google-p"},
        "b": {"nhom": "google", "email": "b@example.invalid", "cach_dang_nhap": "google"}
    });
    let metadata = json!({"ban_ghi": {
        "id-1": {"email": " B@example.invalid ", "ho_so": "google-p"},
        "id-2": {"email": "b@example.invalid", "ho_so": "google-q"}
    }});
    ghi_bi_mat_tho(tmp.path(), "bi_mat/_tai_khoan_da_luu.json", kho.to_string().as_bytes());
    ghi_bi_mat_tho(tmp.path(), "bi_mat/mo-dun/gemini-web/tai_khoan.json", metadata.to_string().as_bytes());
    let ch = cau_hinh_tu_map(tmp.path(), &[]);
    let tai_khoan = doc_tai_khoan_da_luu_gemini(&ch, &BoGiaiMaStub::rong()).expect("đọc kho");
    assert_eq!(tai_khoan.len(), 2);

    let (dv, da_nhan, may) = may_onboard_gia().await;
    for tk in &tai_khoan {
        let kq = goi_dang_nhap_lai_may_dang_nhap(&ThamSoDangNhapLai {
            cau_hinh_dv: &dv,
            tai_khoan: tk,
            cho_phep_loopback: true,
            cho_toi_da: Duration::from_secs(5),
            poll_ms: 10,
        }).await;
        assert!(matches!(kq, KetQuaDangNhapLai::CanNguoi { .. }));
    }
    may.abort();

    let ds = da_nhan.lock().expect("khoá");
    assert_eq!(ds.len(), 2);
    let bam = sha256_hex(b"a@example.invalid");
    assert_eq!(ds[0], format!("google-a_{}", &bam[..24]));
    assert_eq!(ds[1], "google-q");
}

#[tokio::test]
async fn test_dang_nhap_lai_khong_suy_trung_ho_so_da_luu_cua_email_khac() {
    use may_chu::gemini_web::khoi_phuc::{
        KetQuaDangNhapLai, ThamSoDangNhapLai, doc_tai_khoan_da_luu_gemini,
        goi_dang_nhap_lai_may_dang_nhap, kiem_ho_so_hop_le,
    };

    let tmp = ThuMucTam::tao("ho-so-trung-ten-suy");
    let bam = sha256_hex(b"a@example.invalid");
    let ten_b = format!("google-a_{}", &bam[..24]);
    let kho = json!({
        "a": {"nhom": "google", "email": "a@example.invalid", "cach_dang_nhap": "google"},
        "b": {"nhom": "google", "email": "b@example.invalid", "cach_dang_nhap": "google",
              "ho_so_google": ten_b}
    });
    ghi_bi_mat_tho(tmp.path(), "bi_mat/_tai_khoan_da_luu.json", kho.to_string().as_bytes());
    let ch = cau_hinh_tu_map(tmp.path(), &[]);
    let tai_khoan = doc_tai_khoan_da_luu_gemini(&ch, &BoGiaiMaStub::rong()).expect("đọc kho");
    assert_eq!(tai_khoan.len(), 2);

    let (dv, da_nhan, may) = may_onboard_gia().await;
    for tk in &tai_khoan {
        let kq = goi_dang_nhap_lai_may_dang_nhap(&ThamSoDangNhapLai {
            cau_hinh_dv: &dv,
            tai_khoan: tk,
            cho_phep_loopback: true,
            cho_toi_da: Duration::from_secs(5),
            poll_ms: 10,
        }).await;
        assert!(matches!(kq, KetQuaDangNhapLai::CanNguoi { .. }));
    }
    may.abort();

    let ds = da_nhan.lock().expect("khoá");
    assert_eq!(ds.len(), 2);
    assert_eq!(ds[1], ten_b);
    assert_ne!(ds[0], ds[1]);
    assert!(kiem_ho_so_hop_le(&ds[0]).is_ok());
    assert!(ds[0].len() <= 64);
}

async fn may_onboard_gia() -> (
    may_chu::gemini_web::khoi_phuc::CauHinhMayDangNhap,
    Arc<Mutex<Vec<String>>>,
    tokio::task::JoinHandle<()>,
) {
    use may_chu::gemini_web::khoi_phuc::CauHinhMayDangNhap;

    let da_nhan = Arc::new(Mutex::new(Vec::<String>::new()));
    let ghi_nhan = da_nhan.clone();
    let app = Router::new().route(
        "/v1/gemini-web/onboard",
        post(move |axum::Json(than): axum::Json<Value>| {
            let ghi_nhan = ghi_nhan.clone();
            async move {
                let ho_so = than["profile"].as_str().expect("tên hồ sơ").to_string();
                ghi_nhan.lock().expect("khoá").push(ho_so);
                axum::Json(json!({"state": "need_human"}))
            }
        }),
    );
    let listener = tokio::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0))
        .await
        .expect("mở máy giả");
    let dv = CauHinhMayDangNhap {
        base_url: format!("http://{}", listener.local_addr().expect("địa chỉ")),
        khoa_dich_vu: KHOA_DN_GIA.to_string(),
    };
    let may = tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    (dv, da_nhan, may)
}

#[tokio::test]
async fn test_onboard_phan_biet_ho_so_suy_va_uu_tien_ho_so_da_luu() {
    use may_chu::gemini_web::khoi_phuc::{
        KetQuaDangNhapLai, TaiKhoanLuuGemini, ThamSoDangNhapLai,
        goi_dang_nhap_lai_may_dang_nhap, kiem_ho_so_hop_le,
    };

    let (dv, da_nhan, may) = may_onboard_gia().await;
    let dau = "x".repeat(60);
    let ds = [
        ("a.b@mot.invalid".to_string(), None),
        ("a-b@mot.invalid".to_string(), None),
        ("a.b@hai.invalid".to_string(), None),
        (" A.B@MOT.INVALID ".to_string(), None),
        (format!("{dau}a@mot.invalid"), None),
        (format!("{dau}b@mot.invalid"), None),
        ("a.b@mot.invalid".to_string(), Some("google-da-luu".to_string())),
    ];
    for (email, ho_so) in ds {
        let tk = TaiKhoanLuuGemini {
            id: "gia".to_string(),
            email,
            mat_khau: MAT_KHAU_GIA.to_string(),
            totp_secret: String::new(),
            ho_so,
            cach_dang_nhap: "google".to_string(),
        };
        let kq = goi_dang_nhap_lai_may_dang_nhap(&ThamSoDangNhapLai {
            cau_hinh_dv: &dv,
            tai_khoan: &tk,
            cho_phep_loopback: true,
            cho_toi_da: Duration::from_secs(5),
            poll_ms: 10,
        }).await;
        assert!(matches!(kq, KetQuaDangNhapLai::CanNguoi { .. }));
    }
    may.abort();

    let ds = da_nhan.lock().expect("khoá");
    assert_eq!(ds.len(), 7);
    assert_ne!(ds[0], ds[1]);
    assert_ne!(ds[0], ds[2]);
    assert_eq!(ds[0], ds[3]);
    assert_ne!(ds[4], ds[5]);
    assert_eq!(ds[6], "google-da-luu");
    assert!(ds.iter().all(|hs| kiem_ho_so_hop_le(hs).is_ok()));
}

#[test]
fn test_doc_ho_so_du_phong_khi_ho_so_google_rong() {
    use may_chu::gemini_web::khoi_phuc::doc_tai_khoan_da_luu_gemini;

    let tmp = ThuMucTam::tao("ho_so_du_phong");
    let ch = cau_hinh_tu_map(tmp.path(), &[]);
    for gia_tri in [Value::Null, json!("   ")] {
        let ds = json!({"gia": {
            "module_id": "gemini-web",
            "email": "gia@mot.invalid",
            "cach_dang_nhap": "google",
            "ho_so_google": gia_tri,
            "ho_so": " google-gia "
        }});
        ghi_bi_mat_tho(tmp.path(), "bi_mat/_tai_khoan_da_luu.json", ds.to_string().as_bytes());
        let tk = doc_tai_khoan_da_luu_gemini(&ch, &BoGiaiMaStub::rong()).expect("đọc kho");
        assert_eq!(tk.len(), 1);
        assert_eq!(tk[0].ho_so.as_deref(), Some("google-gia"));
    }
}

#[test]
fn test_co_tu_dang_nhap_sai_kieu_thi_tam_tat() {
    use may_chu::gemini_web::khoi_phuc::tu_dang_nhap_lai_bat;

    let tmp = ThuMucTam::tao("co_dang_nhap");
    let ch = cau_hinh_tu_map(tmp.path(), &[]);
    let bo = BoGiaiMaStub::rong();
    assert!(tu_dang_nhap_lai_bat(&ch, &bo));
    for (val, bat) in [
        (json!({}), true),
        (json!({"bat": true}), true),
        (json!({"bat": false}), false),
        (json!({"bat": "false"}), false),
        (json!({"bat": null}), false),
    ] {
        ghi_bi_mat_tho(tmp.path(), "bi_mat/_tu_dang_nhap_lai.json", val.to_string().as_bytes());
        assert_eq!(tu_dang_nhap_lai_bat(&ch, &bo), bat);
    }
}

#[test]
fn test_khoa_co_san_khong_che_loi_doc_url_dich_vu() {
    use may_chu::gemini_web::khoi_phuc::doc_cau_hinh_may_dang_nhap;

    let tmp = ThuMucTam::tao("loi_url_dich_vu");
    let mut ch = cau_hinh_tu_map(tmp.path(), &[]);
    ch.may_dang_nhap_key = Some(KHOA_DN_GIA.to_string());
    ch.may_dang_nhap_url = None;
    let bo = BoGiaiMaStub::rong();
    assert!(doc_cau_hinh_may_dang_nhap(&ch, &bo).expect("chưa có tệp").is_some());
    ghi_bi_mat_tho(tmp.path(), "bi_mat/may-dang-nhap.json", b"{");
    assert!(doc_cau_hinh_may_dang_nhap(&ch, &bo).is_err());
}

#[test]
fn test_ghi_nhat_ky_noi_sau_dong_thieu_xuong_dong() {
    use may_chu::gemini_web::khoi_phuc::ghi_nhat_ky_gemini;

    let tmp = ThuMucTam::tao("nhat_ky_thieu_xuong_dong");
    let p = ghi_tep_cookie_0600(tmp.path(), "nhat_ky/nhat_ky.jsonl", br#"{"ms":1}"#);
    ghi_nhat_ky_gemini(tmp.path(), &BoBamStub, "thong_tin", "Thử", Default::default());
    let noi_dung = fs::read_to_string(p).expect("đọc nhật ký");
    let ds: Vec<Value> = noi_dung.lines()
        .map(|dong| serde_json::from_str(dong).expect("dòng JSON hợp lệ"))
        .collect();
    assert_eq!(ds.len(), 2);
    assert_eq!(ds[0], json!({"ms":1}));
    assert_eq!(ds[1]["tom_tat"], "Thử");
}

fn ghi_metadata_tai_khoan_w2a1(dir: &Path, ds: &[(&str, &str, &str)]) {
    let mut ban_ghi = serde_json::Map::new();
    for &(psid, email, ho_so) in ds {
        ban_ghi.insert(
            id_mo_python(psid),
            json!({
                "email": email,
                "ho_so": ho_so,
            }),
        );
    }
    ghi_bi_mat_w2a1(
        dir,
        "bi_mat/mo-dun/gemini-web/tai_khoan.json",
        &json!({ "ban_ghi": ban_ghi }),
    );
}

fn ghi_khoa_khach(dir: &Path, gia_tri: &Value) {
    let raw = serde_json::to_vec_pretty(gia_tri).expect("serialize khoa_khach.json");
    fs::write(dir.join("khoa_khach.json"), raw).expect("ghi khoa_khach.json");
}

async fn doc_json(resp: Response) -> (StatusCode, HeaderMap, Value) {
    let status = resp.status();
    let headers = resp.headers().clone();
    let bytes = to_bytes(resp.into_body(), 2_usize * 1024_usize * 1024_usize)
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

fn tach_cookie_theo_ten(headers: &HeaderMap, ten: &str) -> String {
    let tien_to = format!("{ten}=");
    let raw = headers
        .get("cookie")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    for phan in raw.split(';') {
        let s = phan.trim();
        if let Some(val) = s.strip_prefix(&tien_to) {
            return val.trim().to_string();
        }
    }
    String::new()
}

fn tao_req_chat(bearer: &str, body: Value) -> Request<Body> {
    Request::builder()
        .method(Method::POST)
        .uri("/v1/chat/completions")
        .header("Authorization", format!("Bearer {bearer}"))
        .header("Content-Type", "application/json")
        .body(Body::from(body.to_string()))
        .expect("tạo req chat")
}

fn tao_req_get_auth(uri: &str, bearer: Option<&str>) -> Request<Body> {
    let mut builder = Request::builder().method(Method::GET).uri(uri);
    if let Some(k) = bearer {
        builder = builder.header("Authorization", format!("Bearer {k}"));
    }
    builder.body(Body::empty()).expect("tạo req GET")
}

fn doc_tat_ca_nhat_ky(data_dir: &Path) -> String {
    let tm = data_dir.join("nhat_ky");
    let Ok(entries) = fs::read_dir(&tm) else {
        return String::new();
    };
    let mut gop = String::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_file()
            && let Ok(txt) = fs::read_to_string(&path)
        {
            gop.push_str(&txt);
            gop.push('\n');
        }
    }
    gop
}

fn cac_dong_nhat_ky_json(data_dir: &Path) -> Vec<Value> {
    doc_tat_ca_nhat_ky(data_dir)
        .lines()
        .map(str::trim)
        .filter(|d| !d.is_empty())
        .filter_map(|d| serde_json::from_str::<Value>(d).ok())
        .collect()
}

#[derive(Clone, Default)]
struct MockGeminiState {
    che_do_theo_psid: HashMap<String, String>,
    set_cookie_ts_khi_init: Arc<Mutex<Option<String>>>,
    set_cookie_ts_theo_psid: HashMap<String, String>,
    xoay_ts_tu_lan_init: Option<(usize, String)>,
    bat_buoc_ts_cho_batch: Option<String>,
    ts_init_da_nhan: Arc<Mutex<Vec<String>>>,
    ts_batch_da_nhan: Arc<Mutex<Vec<String>>>,
    so_lan_init: Arc<AtomicUsize>,
    so_lan_batch_401: Arc<AtomicUsize>,
    so_lan_batch_200: Arc<AtomicUsize>,
    stream_cho_psid: HashMap<String, Vec<String>>,
    cho_phep_tat_ca_401: Arc<AtomicBool>,
    ma_loi_stale: Option<StatusCode>,
    bat_chan_batch: Arc<AtomicBool>,
    da_mo_chan_batch: Arc<AtomicBool>,
    da_vao_batch: Option<Arc<tokio::sync::Notify>>,
    chan_batch: Option<Arc<tokio::sync::Notify>>,
}

async fn chay_mock_gemini(state: MockGeminiState) -> (String, tokio::task::JoinHandle<()>) {
    let app = Router::new()
        .route(
            "/app",
            get(
                |AxumState(st): AxumState<MockGeminiState>, headers: HeaderMap| async move {
                    let lan = st.so_lan_init.fetch_add(1_usize, Ordering::SeqCst) + 1_usize;
                    let psid = tach_cookie_theo_ten(&headers, "__Secure-1PSID");
                    let psidts = tach_cookie_theo_ten(&headers, "__Secure-1PSIDTS");
                    st.ts_init_da_nhan.lock().expect("lock").push(psidts);

                    if st.cho_phep_tat_ca_401.load(Ordering::SeqCst)
                        || st.che_do_theo_psid.get(&psid).map(String::as_str) == Some("401_all")
                    {
                        return Response::builder()
                            .status(StatusCode::UNAUTHORIZED)
                            .body(Body::from("unauthorized"))
                            .expect("resp");
                    }

                    let mut builder = Response::builder().status(StatusCode::OK);
                    let ts_rieng = st.set_cookie_ts_theo_psid.get(&psid).cloned();
                    let ts_co_dinh = st.set_cookie_ts_khi_init.lock().expect("lock").clone();
                    let ts_xoay = ts_rieng.or(ts_co_dinh).or_else(|| {
                        st.xoay_ts_tu_lan_init
                            .as_ref()
                            .filter(|(tu_lan, _)| lan >= *tu_lan)
                            .map(|(_, ts_moi)| ts_moi.clone())
                    });
                    if let Some(ts_moi) = ts_xoay {
                        builder = builder.header(
                            "set-cookie",
                            format!("__Secure-1PSIDTS={ts_moi}; Path=/"),
                        );
                    }
                    builder
                        .body(Body::from(r##"<html>"SNlM0e":"snl-mock-001"</html>"##))
                        .expect("resp")
                },
            ),
        )
        .route(
            "/_/BardChatUi/data/batchexecute",
            post(
                |AxumState(st): AxumState<MockGeminiState>,
                 headers: HeaderMap,
                 _body: Bytes| async move {
                    let psid = tach_cookie_theo_ten(&headers, "__Secure-1PSID");
                    let psidts = tach_cookie_theo_ten(&headers, "__Secure-1PSIDTS");
                    st.ts_batch_da_nhan
                        .lock()
                        .expect("lock")
                        .push(psidts.clone());

                    if st.bat_chan_batch.load(Ordering::SeqCst) {
                        if let Some(ref notify_vao) = st.da_vao_batch {
                            notify_vao.notify_waiters();
                        }
                        if let Some(ref notify_chan) = st.chan_batch {
                            let cho = notify_chan.notified();
                            tokio::pin!(cho);
                            cho.as_mut().enable();
                            if !st.da_mo_chan_batch.load(Ordering::SeqCst) {
                                let _ = tokio::time::timeout(Duration::from_secs(5_u64), cho).await;
                            }
                        }
                    }

                    if st.cho_phep_tat_ca_401.load(Ordering::SeqCst) {
                        st.so_lan_batch_401.fetch_add(1_usize, Ordering::SeqCst);
                        return Response::builder()
                            .status(StatusCode::UNAUTHORIZED)
                            .body(Body::from("cookie expired"))
                            .expect("resp");
                    }

                    let che_do = st
                        .che_do_theo_psid
                        .get(&psid)
                        .map(String::as_str)
                        .unwrap_or("ok");
                    if che_do == "400_all" {
                        return Response::builder()
                            .status(StatusCode::BAD_REQUEST)
                            .body(Body::from("bad request"))
                            .expect("resp");
                    }
                    if che_do == "401_all" || che_do == "401" {
                        st.so_lan_batch_401.fetch_add(1_usize, Ordering::SeqCst);
                        return Response::builder()
                            .status(StatusCode::UNAUTHORIZED)
                            .body(Body::from("cookie expired"))
                            .expect("resp");
                    }

                    if let Some(ref ts_yeu_cau) = st.bat_buoc_ts_cho_batch
                        && psidts != *ts_yeu_cau
                    {
                        st.so_lan_batch_401.fetch_add(1_usize, Ordering::SeqCst);
                        return Response::builder()
                            .status(st.ma_loi_stale.unwrap_or(StatusCode::UNAUTHORIZED))
                            .body(Body::from("stale psidts"))
                            .expect("resp");
                    }

                    st.so_lan_batch_200.fetch_add(1_usize, Ordering::SeqCst);
                    if let Some(khung_list) = st.stream_cho_psid.get(&psid) {
                        let mut out = String::from(")]}'\n");
                        for muc in khung_list {
                            out.push_str(&tao_khung_wrb(muc));
                            out.push('\n');
                        }
                        return Response::builder()
                            .status(StatusCode::OK)
                            .body(Body::from(out))
                            .expect("resp");
                    }

                    let text = format!("tra-loi-cua-{psid}");
                    let out = format!(")]}}'\n{}\n", tao_khung_wrb(&text));
                    Response::builder()
                        .status(StatusCode::OK)
                        .body(Body::from(out))
                        .expect("resp")
                },
            ),
        )
        .with_state(state);

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind mock gemini");
    let addr = listener.local_addr().expect("addr mock gemini");
    let handle = tokio::spawn(async move {
        let _ = axum::serve(listener, chung_gemini::co_model(app)).await;
    });
    (format!("http://127.0.0.1:{}", addr.port()), handle)
}

#[derive(Clone)]
struct MockMayDangNhapState {
    khoa_dung: String,
    cong_mo_onboard: Option<Arc<tokio::sync::Notify>>,
    da_mo_onboard: Arc<AtomicBool>,
    trang_thai_onboard: String,
    cac_trang_thai_poll: Arc<Mutex<Vec<String>>>,
    cookies_tra_ve: HashMap<String, String>,
    so_lan_onboard: Arc<AtomicUsize>,
    so_lan_poll: Arc<AtomicUsize>,
    so_lan_cookies: Arc<AtomicUsize>,
    co_loi_auth: Arc<AtomicBool>,
    cookies_tra_429_dau: Arc<AtomicBool>,
    onboard_da_nhan: Arc<Mutex<Vec<(String, String)>>>,
}

impl MockMayDangNhapState {
    fn kiem_auth(&self, headers: &HeaderMap) -> bool {
        let mong_doi = format!("Bearer {}", self.khoa_dung);
        let thuc_te = headers
            .get("authorization")
            .and_then(|v| v.to_str().ok())
            .unwrap_or("");
        if thuc_te != mong_doi {
            self.co_loi_auth.store(true, Ordering::SeqCst);
            return false;
        }
        true
    }
}

async fn chay_mock_may_dang_nhap(
    state: MockMayDangNhapState,
) -> (String, tokio::task::JoinHandle<()>) {
    let app = Router::new()
        .route(
            "/v1/gemini-web/onboard",
            post(
                |AxumState(st): AxumState<MockMayDangNhapState>,
                 headers: HeaderMap,
                 body: Bytes| async move {
                    if !st.kiem_auth(&headers) {
                        return Response::builder()
                            .status(StatusCode::UNAUTHORIZED)
                            .body(Body::from(r##"{"error":"unauthorized"}"##))
                            .expect("resp");
                    }
                    if let Ok(val) = serde_json::from_slice::<Value>(&body) {
                        let profile = val
                            .get("profile")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_string();
                        let email = val
                            .get("email")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_string();
                        st.onboard_da_nhan.lock().expect("lock").push((profile, email));
                    }
                    st.so_lan_onboard.fetch_add(1_usize, Ordering::SeqCst);
                    if let Some(ref notify) = st.cong_mo_onboard {
                        let cho = notify.notified();
                        tokio::pin!(cho);
                        cho.as_mut().enable();
                        if !st.da_mo_onboard.load(Ordering::SeqCst) {
                            let _ = tokio::time::timeout(Duration::from_secs(5_u64), cho).await;
                        }
                    }
                    let body = json!({ "state": st.trang_thai_onboard }).to_string();
                    Response::builder()
                        .status(StatusCode::OK)
                        .header("content-type", "application/json")
                        .body(Body::from(body))
                        .expect("resp")
                },
            ),
        )
        .route(
            "/v1/gemini-web/{profile}/onboard-status",
            get(
                |AxumState(st): AxumState<MockMayDangNhapState>,
                 AxumPath(profile): AxumPath<String>,
                 headers: HeaderMap| async move {
                    if !st.kiem_auth(&headers) {
                        return Response::builder()
                            .status(StatusCode::UNAUTHORIZED)
                            .body(Body::from(r##"{"error":"unauthorized"}"##))
                            .expect("resp");
                    }
                    let idx = st.so_lan_poll.fetch_add(1_usize, Ordering::SeqCst);
                    let state_str = {
                        let ds = st.cac_trang_thai_poll.lock().expect("lock");
                        ds.get(idx)
                            .or_else(|| ds.last())
                            .cloned()
                            .unwrap_or_else(|| "success".to_string())
                    };
                    let body = json!({ "profile": profile, "state": state_str }).to_string();
                    Response::builder()
                        .status(StatusCode::OK)
                        .header("content-type", "application/json")
                        .body(Body::from(body))
                        .expect("resp")
                },
            ),
        )
        .route(
            "/v1/gemini-web/{profile}/cookies",
            get(
                |AxumState(st): AxumState<MockMayDangNhapState>,
                 AxumPath(profile): AxumPath<String>,
                 headers: HeaderMap| async move {
                    if !st.kiem_auth(&headers) {
                        return Response::builder()
                            .status(StatusCode::UNAUTHORIZED)
                            .body(Body::from(r##"{"error":"unauthorized"}"##))
                            .expect("resp");
                    }
                    let lan_ck = st.so_lan_cookies.fetch_add(1_usize, Ordering::SeqCst);
                    if lan_ck == 0_usize && st.cookies_tra_429_dau.load(Ordering::SeqCst) {
                        return Response::builder()
                            .status(StatusCode::TOO_MANY_REQUESTS)
                            .header("content-type", "application/json")
                            .body(Body::from(r##"{"error":"account busy"}"##))
                            .expect("resp");
                    }
                    let body = json!({
                        "profile": profile,
                        "cookies": st.cookies_tra_ve,
                    })
                    .to_string();
                    Response::builder()
                        .status(StatusCode::OK)
                        .header("content-type", "application/json")
                        .body(Body::from(body))
                        .expect("resp")
                },
            ),
        )
        .with_state(state);

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind mock may-dang-nhap");
    let addr = listener.local_addr().expect("addr mock may-dang-nhap");
    let handle = tokio::spawn(async move {
        let _ = axum::serve(listener, chung_gemini::co_model(app)).await;
    });
    (format!("http://127.0.0.1:{}", addr.port()), handle)
}

async fn lay_suc_khoe(app: &Router) -> (StatusCode, HeaderMap, Value) {
    let req = tao_req_get_auth("/api/modules/gemini-web/suc-khoe", Some(KHOA_QT_GIA));
    doc_json(app.clone().oneshot(req).await.expect("resp suc-khoe")).await
}

#[tokio::test]
#[ignore = "chờ port tự đăng nhập lại (khoi_phuc.rs) lên nền BotGuard/luuquangvu; bản tham chiếu: nhánh w2a-tich-hop-3032-nen3032"]
async fn test_xoay_cookie_ghi_ben_va_doc_lai_sau_khoi_dong() {
    let tmp = ThuMucTam::tao("xoay_ben");
    let set_ts = Arc::new(Mutex::new(Some("ts-xoay-ben-002".to_string())));
    let ts_init_da_nhan = Arc::new(Mutex::new(Vec::new()));
    let ts_batch_da_nhan = Arc::new(Mutex::new(Vec::new()));
    let (base_url, mock_srv) = chay_mock_gemini(MockGeminiState {
        set_cookie_ts_khi_init: Arc::clone(&set_ts),
        ts_init_da_nhan: Arc::clone(&ts_init_da_nhan),
        ts_batch_da_nhan: Arc::clone(&ts_batch_da_nhan),
        ..Default::default()
    })
    .await;

    let cookie_goc = ghi_tep_cookie_0400(
        tmp.path(),
        "cookies_goc.json",
        br#"["__Secure-1PSID=psid-gia-ben-001; __Secure-1PSIDTS=ts-gia-cu-001"]"#,
    );
    let cookie_str = cookie_goc.to_string_lossy().to_string();

    let app_1 = app_voi_crypto(
        cau_hinh_tu_map(
            tmp.path(),
            &[
                ("W2A_GEMINI_COOKIES_FILE", &cookie_str),
                ("W2A_GEMINI_BASE_URL", &base_url),
            ],
        ),
        Arc::new(BoGiaiMaStub::rong()),
    );

    let req_1 = tao_req_chat(
        KHOA_QT_GIA,
        json!({
            "model": "gemini-web/gemini-3-flash",
            "messages": [{"role": "user", "content": "Chào lần 1"}]
        }),
    );
    let (st_1, _, body_1) = doc_json(app_1.oneshot(req_1).await.expect("resp 1")).await;
    assert_eq!(st_1, StatusCode::OK);
    assert_eq!(
        body_1["choices"][0]["message"]["content"],
        json!("tra-loi-cua-psid-gia-ben-001")
    );

    let ben_path = tmp.path().join(REL_TEP_COOKIE_BEN);
    assert!(ben_path.exists(), "phải tạo cookies_ben.json");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = fs::symlink_metadata(&ben_path)
            .expect("metadata cookies_ben.json")
            .permissions()
            .mode()
            & 0o777_u32;
        assert_eq!(mode, 0o600_u32);
    }
    let noi_dung_ben = fs::read_to_string(&ben_path).expect("đọc cookies_ben.json");
    assert!(noi_dung_ben.contains("ts-xoay-ben-002"));
    assert!(
        fs::read_to_string(&cookie_goc)
            .expect("đọc tệp gốc")
            .contains("ts-gia-cu-001"),
        "tệp cookie gốc không được bị ghi đè"
    );

    // Tắt Set-Cookie xoay trên mock để chứng minh bản khởi động lại đọc TS mới từ cookies_ben.json.
    *set_ts.lock().expect("lock") = None;
    ts_init_da_nhan.lock().expect("lock").clear();
    ts_batch_da_nhan.lock().expect("lock").clear();

    let app_2 = app_voi_crypto(
        cau_hinh_tu_map(
            tmp.path(),
            &[
                ("W2A_GEMINI_COOKIES_FILE", &cookie_str),
                ("W2A_GEMINI_BASE_URL", &base_url),
            ],
        ),
        Arc::new(BoGiaiMaStub::rong()),
    );
    let req_2 = tao_req_chat(
        KHOA_QT_GIA,
        json!({
            "model": "gemini-web/gemini-3-flash",
            "messages": [{"role": "user", "content": "Chào sau khởi động lại"}]
        }),
    );
    let (st_2, _, _) = doc_json(app_2.oneshot(req_2).await.expect("resp 2")).await;
    assert_eq!(st_2, StatusCode::OK);

    let init_da_gui = ts_init_da_nhan.lock().expect("lock").clone();
    let batch_da_gui = ts_batch_da_nhan.lock().expect("lock").clone();
    assert_eq!(init_da_gui, vec!["ts-xoay-ben-002".to_string()]);
    assert_eq!(batch_da_gui, vec!["ts-xoay-ben-002".to_string()]);

    mock_srv.abort();
}

#[tokio::test]
#[ignore = "chờ port tự đăng nhập lại (khoi_phuc.rs) lên nền BotGuard/luuquangvu; bản tham chiếu: nhánh w2a-tich-hop-3032-nen3032"]
async fn test_vong_nen_dinh_ky_tang_0_tu_xoay_cookie() {
    let tmp = ThuMucTam::tao("tang_0");
    let (base_url, mock_srv) = chay_mock_gemini(MockGeminiState {
        set_cookie_ts_khi_init: Arc::new(Mutex::new(Some("ts-vong-nen-002".to_string()))),
        ..Default::default()
    })
    .await;

    let cookie_goc = ghi_tep_cookie_0600(
        tmp.path(),
        "cookies.json",
        br#"["__Secure-1PSID=psid-nen-001; __Secure-1PSIDTS=ts-nen-cu-001"]"#,
    );
    let cookie_str = cookie_goc.to_string_lossy().to_string();

    let app = app_voi_crypto(
        cau_hinh_tu_map(
            tmp.path(),
            &[
                ("W2A_GEMINI_COOKIES_FILE", &cookie_str),
                ("W2A_GEMINI_BASE_URL", &base_url),
                ("WEB2API_GEMINI_LAM_MOI_GIAY", "1"),
            ],
        ),
        Arc::new(BoGiaiMaStub::rong()),
    );

    let ben_path = tmp.path().join(REL_TEP_COOKIE_BEN);
    let mut thanh_cong = false;
    for _ in 0_usize..200_usize {
        let co_cookie = fs::read_to_string(&ben_path)
            .ok()
            .is_some_and(|s| s.contains("ts-vong-nen-002"));
        if co_cookie {
            let (st, _, body) = lay_suc_khoe(&app).await;
            if st == StatusCode::OK
                && !body["tai_khoan"][0]["lan_lam_moi_cuoi"].is_null()
                && body["tai_khoan"][0]["dang_lam_moi"] == json!(false)
            {
                thanh_cong = true;
                break;
            }
        }
        tokio::time::sleep(Duration::from_millis(25_u64)).await;
    }

    assert!(
        thanh_cong,
        "Tầng 0 phải tự xoay cookie sang ts-vong-nen-002 và cập nhật lan_lam_moi_cuoi"
    );
    mock_srv.abort();
}

#[tokio::test]
#[ignore = "chờ port tự đăng nhập lại (khoi_phuc.rs) lên nền BotGuard/luuquangvu; bản tham chiếu: nhánh w2a-tich-hop-3032-nen3032"]
async fn test_tang_a_loi_cookie_lam_moi_ngay_roi_thanh_cong() {
    // 1. Lượt non-stream
    {
        let tmp = ThuMucTam::tao("tang_a_json");
        let so_init = Arc::new(AtomicUsize::new(0_usize));
        let so_401 = Arc::new(AtomicUsize::new(0_usize));
        let so_200 = Arc::new(AtomicUsize::new(0_usize));
        let (base_url, mock_srv) = chay_mock_gemini(MockGeminiState {
            xoay_ts_tu_lan_init: Some((2_usize, "ts-moi-tang-a".to_string())),
            bat_buoc_ts_cho_batch: Some("ts-moi-tang-a".to_string()),
            so_lan_init: Arc::clone(&so_init),
            so_lan_batch_401: Arc::clone(&so_401),
            so_lan_batch_200: Arc::clone(&so_200),
            ..Default::default()
        })
        .await;

        let cookie_goc = ghi_tep_cookie_0600(
            tmp.path(),
            "cookies.json",
            br#"["__Secure-1PSID=psid-tang-a-001; __Secure-1PSIDTS=ts-gia-cu-001"]"#,
        );
        let cookie_str = cookie_goc.to_string_lossy().to_string();
        let app = app_voi_crypto(
            cau_hinh_tu_map(
                tmp.path(),
                &[
                    ("W2A_GEMINI_COOKIES_FILE", &cookie_str),
                    ("W2A_GEMINI_BASE_URL", &base_url),
                ],
            ),
            Arc::new(BoGiaiMaStub::rong()),
        );

        let req = tao_req_chat(
            KHOA_QT_GIA,
            json!({
                "model": "gemini-web/gemini-3-flash",
                "messages": [{"role": "user", "content": "Thử Tầng a"}]
            }),
        );
        let (st, _, body) = doc_json(app.oneshot(req).await.expect("resp")).await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(
            body["choices"][0]["message"]["content"],
            json!("tra-loi-cua-psid-tang-a-001")
        );
        assert_eq!(so_init.load(Ordering::SeqCst), 2_usize);
        assert_eq!(so_401.load(Ordering::SeqCst), 1_usize);
        assert_eq!(so_200.load(Ordering::SeqCst), 1_usize);
        mock_srv.abort();
    }

    // 2. Lượt stream SSE
    {
        let tmp = ThuMucTam::tao("tang_a_stream");
        let so_init = Arc::new(AtomicUsize::new(0_usize));
        let so_401 = Arc::new(AtomicUsize::new(0_usize));
        let so_200 = Arc::new(AtomicUsize::new(0_usize));
        let mut streams = HashMap::new();
        streams.insert(
            "psid-tang-a-sse".to_string(),
            vec!["Xin ".to_string(), "Xin chao tang-a".to_string()],
        );
        let (base_url, mock_srv) = chay_mock_gemini(MockGeminiState {
            xoay_ts_tu_lan_init: Some((2_usize, "ts-moi-tang-a".to_string())),
            bat_buoc_ts_cho_batch: Some("ts-moi-tang-a".to_string()),
            ma_loi_stale: Some(StatusCode::FORBIDDEN),
            so_lan_init: Arc::clone(&so_init),
            so_lan_batch_401: Arc::clone(&so_401),
            so_lan_batch_200: Arc::clone(&so_200),
            stream_cho_psid: streams,
            ..Default::default()
        })
        .await;

        let cookie_goc = ghi_tep_cookie_0600(
            tmp.path(),
            "cookies.json",
            br#"["__Secure-1PSID=psid-tang-a-sse; __Secure-1PSIDTS=ts-gia-cu-001"]"#,
        );
        let cookie_str = cookie_goc.to_string_lossy().to_string();
        let app = app_voi_crypto(
            cau_hinh_tu_map(
                tmp.path(),
                &[
                    ("W2A_GEMINI_COOKIES_FILE", &cookie_str),
                    ("W2A_GEMINI_BASE_URL", &base_url),
                ],
            ),
            Arc::new(BoGiaiMaStub::rong()),
        );

        let req = tao_req_chat(
            KHOA_QT_GIA,
            json!({
                "model": "gemini-web/gemini-3-flash",
                "stream": true,
                "messages": [{"role": "user", "content": "Thử Tầng a stream"}]
            }),
        );
        let resp = app.oneshot(req).await.expect("resp stream");
        assert_eq!(resp.status(), StatusCode::OK);
        let sse_bytes = to_bytes(resp.into_body(), 1024_usize * 1024_usize)
            .await
            .expect("đọc SSE");
        let su_kien = phan_tich_sse(&sse_bytes);
        assert_eq!(su_kien.last(), Some(&json!("[DONE]")));
        let mut gop = String::new();
        for ev in &su_kien {
            assert!(ev.get("error").is_none(), "SSE không được lẫn khung lỗi");
            if let Some(c) = ev["choices"][0]["delta"]["content"].as_str() {
                gop.push_str(c);
            }
        }
        assert_eq!(gop, "Xin chao tang-a");
        assert_eq!(so_init.load(Ordering::SeqCst), 2_usize);
        assert_eq!(so_401.load(Ordering::SeqCst), 1_usize);
        assert_eq!(so_200.load(Ordering::SeqCst), 1_usize);
        mock_srv.abort();
    }
}

#[tokio::test]
#[ignore = "chờ port tự đăng nhập lại (khoi_phuc.rs) lên nền BotGuard/luuquangvu; bản tham chiếu: nhánh w2a-tich-hop-3032-nen3032"]
async fn test_tang_b_lam_moi_hong_goi_may_dang_nhap_gia_lay_cookie_moi() {
    let tmp = ThuMucTam::tao("tang_b_ok");

    let mut che_do = HashMap::new();
    che_do.insert("psid-gia-chet-001".to_string(), "401_all".to_string());
    let (gemini_url, gemini_srv) = chay_mock_gemini(MockGeminiState {
        che_do_theo_psid: che_do,
        ..Default::default()
    })
    .await;

    let mut cookies_moi = HashMap::new();
    cookies_moi.insert("__Secure-1PSID".to_string(), "psid-gia-moi-002".to_string());
    cookies_moi.insert("__Secure-1PSIDTS".to_string(), "ts-gia-moi-002".to_string());
    let co_loi_auth = Arc::new(AtomicBool::new(false));
    let so_lan_poll = Arc::new(AtomicUsize::new(0_usize));
    let so_lan_cookies = Arc::new(AtomicUsize::new(0_usize));
    let (dn_url, dn_srv) = chay_mock_may_dang_nhap(MockMayDangNhapState {
        khoa_dung: KHOA_DN_GIA.to_string(),
        cong_mo_onboard: None,
        da_mo_onboard: Arc::new(AtomicBool::new(false)),
        trang_thai_onboard: "pending".to_string(),
        cac_trang_thai_poll: Arc::new(Mutex::new(vec![
            "running".to_string(),
            "success".to_string(),
        ])),
        cookies_tra_ve: cookies_moi,
        so_lan_onboard: Arc::new(AtomicUsize::new(0_usize)),
        so_lan_poll: Arc::clone(&so_lan_poll),
        so_lan_cookies: Arc::clone(&so_lan_cookies),
        co_loi_auth: Arc::clone(&co_loi_auth),
        cookies_tra_429_dau: Arc::new(AtomicBool::new(true)),
        onboard_da_nhan: Arc::new(Mutex::new(Vec::new())),
    })
    .await;

    ghi_bi_mat_w2a1(
        tmp.path(),
        "bi_mat/_tai_khoan_da_luu.json",
        &json!({
            "tk_test_1": {
                "nhom": "google",
                "dich_dung": "gemini",
                "ho_so_google": "google-nguoi-test",
                "email": "nguoi-test@example.invalid",
                "mat_khau": MAT_KHAU_GIA,
                "totp_secret": TOTP_GIA
            }
        }),
    );
    ghi_metadata_tai_khoan_w2a1(
        tmp.path(),
        &[(
            "psid-gia-chet-001",
            "nguoi-test@example.invalid",
            "google-nguoi-test",
        )],
    );
    ghi_bi_mat_w2a1(
        tmp.path(),
        "bi_mat/may-dang-nhap.json",
        &json!({
            "dich_vu_url": dn_url,
            "khoa_dich_vu": KHOA_DN_GIA
        }),
    );

    let cookie_goc = ghi_tep_cookie_0600(
        tmp.path(),
        "cookies.json",
        br#"["__Secure-1PSID=psid-gia-chet-001; __Secure-1PSIDTS=ts-gia-cu-001"]"#,
    );
    let cookie_str = cookie_goc.to_string_lossy().to_string();

    let ch = cau_hinh_tu_map(
        tmp.path(),
        &[
            ("WEB2API_KHOA_CHINH", KHOA_CHINH_HEX_GIA),
            ("W2A_GEMINI_COOKIES_FILE", &cookie_str),
            ("W2A_GEMINI_BASE_URL", &gemini_url),
            ("WEB2API_GEMINI_DANG_NHAP_POLL_MS", "10"),
            ("WEB2API_GEMINI_DANG_NHAP_CHO_GIAY", "5"),
        ],
    );
    let app = app_thuc(ch.clone());

    // Lần 1: cookie cũ 401 -> trả 401 cookie_rejected và kích hoạt Tầng b nền
    let req_1 = tao_req_chat(
        KHOA_QT_GIA,
        json!({
            "model": "gemini-web/gemini-3-flash",
            "messages": [{"role": "user", "content": "Lần 1"}]
        }),
    );
    let (st_1, _, body_1) = doc_json(app.clone().oneshot(req_1).await.expect("resp 1")).await;
    assert_eq!(st_1, StatusCode::UNAUTHORIZED);
    assert_eq!(body_1["error"]["code"], json!("cookie_rejected"));

    // Polling chờ Tầng b hoàn tất hoàn toàn (dang_lam_moi == false && khoe == true)
    let ben_path = tmp.path().join(REL_TEP_COOKIE_BEN);
    let mut san_sang = false;
    for _ in 0_usize..200_usize {
        let co_ben = fs::read(&ben_path).ok().is_some_and(|raw| {
            raw.starts_with(TIEN_TO_MA_HOA)
                && !String::from_utf8_lossy(&raw).contains("psid-gia-moi-002")
                && doc_cookies_ben_voi_crypto(&ch, &BoGiaiMaW2a1)
                    .ok()
                    .flatten()
                    .is_some_and(|(kho, _)| {
                        kho.tai_khoan
                            .iter()
                            .any(|t| t.cookie.contains("psid-gia-moi-002"))
                    })
        });
        if co_ben {
            let (st_sk, _, sk) = lay_suc_khoe(&app).await;
            let tk0 = &sk["tai_khoan"][0];
            if st_sk == StatusCode::OK
                && tk0["dang_lam_moi"] == json!(false)
                && tk0["khoe"] == json!(true)
            {
                san_sang = true;
                break;
            }
        }
        tokio::time::sleep(Duration::from_millis(25_u64)).await;
    }

    assert!(san_sang, "Tầng b phải mã hoá W2A1, cập nhật psid-gia-moi-002 và khoe=true");
    assert!(!co_loi_auth.load(Ordering::SeqCst));
    assert!(so_lan_poll.load(Ordering::SeqCst) >= 2_usize);
    assert_eq!(so_lan_cookies.load(Ordering::SeqCst), 2_usize);

    // Lần 2: dùng cookie mới -> 200 OK
    let req_2 = tao_req_chat(
        KHOA_QT_GIA,
        json!({
            "model": "gemini-web/gemini-3-flash",
            "messages": [{"role": "user", "content": "Lần 2"}]
        }),
    );
    let (st_2, _, body_2) = doc_json(app.clone().oneshot(req_2).await.expect("resp 2")).await;
    assert_eq!(st_2, StatusCode::OK);
    assert_eq!(
        body_2["choices"][0]["message"]["content"],
        json!("tra-loi-cua-psid-gia-moi-002")
    );

    // Nhật ký phải ghi thành công và không rò bất kỳ bí mật nào
    let raw_nk = doc_tat_ca_nhat_ky(tmp.path());
    let cac_dong = cac_dong_nhat_ky_json(tmp.path());
    assert!(cac_dong.iter().any(|rec| {
        rec["kenh"] == json!("gemini_web") && rec["them"]["ket_qua"] == json!("thanh_cong")
    }));
    for bi_mat in [
        "psid-gia-chet-001",
        "psid-gia-moi-002",
        "ts-gia-moi-002",
        MAT_KHAU_GIA,
        TOTP_GIA,
        KHOA_DN_GIA,
    ] {
        assert!(!raw_nk.contains(bi_mat), "nhật ký làm lộ bí mật: {bi_mat}");
    }

    dn_srv.abort();
    gemini_srv.abort();
}

#[tokio::test]
#[ignore = "chờ port tự đăng nhập lại (khoi_phuc.rs) lên nền BotGuard/luuquangvu; bản tham chiếu: nhánh w2a-tich-hop-3032-nen3032"]
async fn test_tang_b_khong_chay_chong_va_gioi_han_so_lan_gio() {
    // Phần A: 5 yêu cầu đồng thời chỉ kích hoạt POST /v1/gemini-web/onboard đúng 1 lần
    {
        let tmp = ThuMucTam::tao("tang_b_chong");
        let (gemini_url, gemini_srv) = chay_mock_gemini(MockGeminiState {
            cho_phep_tat_ca_401: Arc::new(AtomicBool::new(true)),
            ..Default::default()
        })
        .await;

        let so_onboard = Arc::new(AtomicUsize::new(0_usize));
        let cong_mo_onboard = Arc::new(tokio::sync::Notify::new());
        let da_mo_onboard = Arc::new(AtomicBool::new(false));
        let (dn_url, dn_srv) = chay_mock_may_dang_nhap(MockMayDangNhapState {
            khoa_dung: KHOA_DN_GIA.to_string(),
            cong_mo_onboard: Some(Arc::clone(&cong_mo_onboard)),
            da_mo_onboard: Arc::clone(&da_mo_onboard),
            trang_thai_onboard: "failed".to_string(),
            cac_trang_thai_poll: Arc::new(Mutex::new(Vec::new())),
            cookies_tra_ve: HashMap::new(),
            so_lan_onboard: Arc::clone(&so_onboard),
            so_lan_poll: Arc::new(AtomicUsize::new(0_usize)),
            so_lan_cookies: Arc::new(AtomicUsize::new(0_usize)),
            co_loi_auth: Arc::new(AtomicBool::new(false)),
            cookies_tra_429_dau: Arc::new(AtomicBool::new(false)),
            onboard_da_nhan: Arc::new(Mutex::new(Vec::new())),
        })
        .await;

        ghi_bi_mat_w2a1(
            tmp.path(),
            "bi_mat/_tai_khoan_da_luu.json",
            &json!({
                "tk_1": {
                    "module_id": "gemini-web",
                    "email": "nguoi-chong@example.invalid",
                    "mat_khau": MAT_KHAU_GIA,
                    "totp_secret": TOTP_GIA
                }
            }),
        );
        ghi_metadata_tai_khoan_w2a1(
            tmp.path(),
            &[("psid-chong-001", "nguoi-chong@example.invalid", "google-nguoi-chong")],
        );
        ghi_bi_mat_w2a1(
            tmp.path(),
            "bi_mat/may-dang-nhap.json",
            &json!({
                "dich_vu_url": dn_url,
                "khoa_dich_vu": KHOA_DN_GIA
            }),
        );

        let cookie_goc = ghi_tep_cookie_0600(
            tmp.path(),
            "cookies.json",
            br#"["__Secure-1PSID=psid-chong-001; __Secure-1PSIDTS=ts-chong-001"]"#,
        );
        let cookie_str = cookie_goc.to_string_lossy().to_string();
        let app = app_thuc(cau_hinh_tu_map(
            tmp.path(),
            &[
                ("WEB2API_KHOA_CHINH", KHOA_CHINH_HEX_GIA),
                ("W2A_GEMINI_COOKIES_FILE", &cookie_str),
                ("W2A_GEMINI_BASE_URL", &gemini_url),
            ],
        ));

        let mut handles = Vec::new();
        for i in 0_usize..5_usize {
            let app_c = app.clone();
            handles.push(tokio::spawn(async move {
                let req = tao_req_chat(
                    KHOA_QT_GIA,
                    json!({
                        "model": "gemini-web/gemini-3-flash",
                        "messages": [{"role": "user", "content": format!("Đồng thời {i}")}]
                    }),
                );
                let (st, _, _) = doc_json(app_c.oneshot(req).await.expect("resp")).await;
                st
            }));
        }
        for h in handles {
            let st = h.await.expect("join");
            assert_eq!(st, StatusCode::UNAUTHORIZED);
        }

        da_mo_onboard.store(true, Ordering::SeqCst);
        cong_mo_onboard.notify_waiters();

        let mut xong = false;
        for _ in 0_usize..160_usize {
            let (_, _, sk) = lay_suc_khoe(&app).await;
            if sk["tai_khoan"][0]["dang_lam_moi"] == json!(false) {
                xong = true;
                break;
            }
            tokio::time::sleep(Duration::from_millis(25_u64)).await;
        }
        assert!(xong, "tác vụ nền chống chạy chồng phải hoàn tất");
        assert_eq!(so_onboard.load(Ordering::SeqCst), 1_usize);

        dn_srv.abort();
        gemini_srv.abort();
    }

    // Phần B: giới hạn số lần đăng nhập lại mỗi giờ = 2
    {
        let tmp = ThuMucTam::tao("tang_b_gioi_han");
        let (gemini_url, gemini_srv) = chay_mock_gemini(MockGeminiState {
            cho_phep_tat_ca_401: Arc::new(AtomicBool::new(true)),
            ..Default::default()
        })
        .await;

        let so_onboard = Arc::new(AtomicUsize::new(0_usize));
        let (dn_url, dn_srv) = chay_mock_may_dang_nhap(MockMayDangNhapState {
            khoa_dung: KHOA_DN_GIA.to_string(),
            cong_mo_onboard: None,
            da_mo_onboard: Arc::new(AtomicBool::new(false)),
            trang_thai_onboard: "failed".to_string(),
            cac_trang_thai_poll: Arc::new(Mutex::new(Vec::new())),
            cookies_tra_ve: HashMap::new(),
            so_lan_onboard: Arc::clone(&so_onboard),
            so_lan_poll: Arc::new(AtomicUsize::new(0_usize)),
            so_lan_cookies: Arc::new(AtomicUsize::new(0_usize)),
            co_loi_auth: Arc::new(AtomicBool::new(false)),
            cookies_tra_429_dau: Arc::new(AtomicBool::new(false)),
            onboard_da_nhan: Arc::new(Mutex::new(Vec::new())),
        })
        .await;

        ghi_bi_mat_w2a1(
            tmp.path(),
            "bi_mat/_tai_khoan_da_luu.json",
            &json!({
                "tk_1": {
                    "module_id": "gemini-web",
                    "email": "nguoi-han@example.invalid",
                    "mat_khau": MAT_KHAU_GIA,
                    "totp_secret": TOTP_GIA
                }
            }),
        );
        ghi_metadata_tai_khoan_w2a1(
            tmp.path(),
            &[("psid-han-001", "nguoi-han@example.invalid", "google-nguoi-han")],
        );
        ghi_bi_mat_w2a1(
            tmp.path(),
            "bi_mat/may-dang-nhap.json",
            &json!({
                "dich_vu_url": dn_url,
                "khoa_dich_vu": KHOA_DN_GIA
            }),
        );

        let cookie_goc = ghi_tep_cookie_0600(
            tmp.path(),
            "cookies.json",
            br#"["__Secure-1PSID=psid-han-001; __Secure-1PSIDTS=ts-han-001"]"#,
        );
        let cookie_str = cookie_goc.to_string_lossy().to_string();
        let app = app_thuc(cau_hinh_tu_map(
            tmp.path(),
            &[
                ("WEB2API_KHOA_CHINH", KHOA_CHINH_HEX_GIA),
                ("W2A_GEMINI_COOKIES_FILE", &cookie_str),
                ("W2A_GEMINI_BASE_URL", &gemini_url),
                ("WEB2API_GEMINI_DANG_NHAP_TOI_DA_GIO", "2"),
            ],
        ));

        for lan in 1_usize..=3_usize {
            let req = tao_req_chat(
                KHOA_QT_GIA,
                json!({
                    "model": "gemini-web/gemini-3-flash",
                    "messages": [{"role": "user", "content": format!("Lần {lan}")}]
                }),
            );
            let (st, _, _) = doc_json(app.clone().oneshot(req).await.expect("resp")).await;
            assert_eq!(st, StatusCode::UNAUTHORIZED);

            let mut xong = false;
            for _ in 0_usize..100_usize {
                let (_, _, sk) = lay_suc_khoe(&app).await;
                if sk["tai_khoan"][0]["dang_lam_moi"] == json!(false) {
                    xong = true;
                    break;
                }
                tokio::time::sleep(Duration::from_millis(25_u64)).await;
            }
            assert!(xong, "lần {lan} phải hoàn tất tác vụ nền");
        }

        assert_eq!(so_onboard.load(Ordering::SeqCst), 2_usize);
        let (_, _, sk_cuoi) = lay_suc_khoe(&app).await;
        assert_eq!(
            sk_cuoi["tai_khoan"][0]["loi_gan_nhat"],
            json!("vuot_gioi_han_gio")
        );
        let cac_dong = cac_dong_nhat_ky_json(tmp.path());
        assert!(cac_dong.iter().any(|rec| {
            rec["kenh"] == json!("gemini_web")
                && rec["them"]["ly_do"] == json!("vuot_gioi_han_gio")
        }));

        dn_srv.abort();
        gemini_srv.abort();
    }
}

#[tokio::test]
#[ignore = "chờ port tự đăng nhập lại (khoi_phuc.rs) lên nền BotGuard/luuquangvu; bản tham chiếu: nhánh w2a-tich-hop-3032-nen3032"]
async fn test_tang_c_nhieu_tai_khoan_chuyen_truoc_byte_dau_stream_va_tat_ca_loi() {
    // 1. Tài khoản 1 401 -> chuyển mượt sang tài khoản 2 trước byte SSE đầu tiên
    {
        let tmp = ThuMucTam::tao("tang_c_chuyen");
        let mut che_do = HashMap::new();
        che_do.insert("psid-c-hong-001".to_string(), "401_all".to_string());
        let mut streams = HashMap::new();
        streams.insert(
            "psid-c-tot-002".to_string(),
            vec!["Xin ".to_string(), "Xin chao ok".to_string()],
        );
        let (base_url, mock_srv) = chay_mock_gemini(MockGeminiState {
            che_do_theo_psid: che_do,
            stream_cho_psid: streams,
            ..Default::default()
        })
        .await;

        let cookie_goc = ghi_tep_cookie_0600(
            tmp.path(),
            "cookies.json",
            serde_json::to_vec(&json!([
                "__Secure-1PSID=psid-c-hong-001; __Secure-1PSIDTS=ts-c-1",
                "__Secure-1PSID=psid-c-tot-002; __Secure-1PSIDTS=ts-c-2"
            ]))
            .expect("json")
            .as_slice(),
        );
        let cookie_str = cookie_goc.to_string_lossy().to_string();
        let app = app_voi_crypto(
            cau_hinh_tu_map(
                tmp.path(),
                &[
                    ("W2A_GEMINI_COOKIES_FILE", &cookie_str),
                    ("W2A_GEMINI_BASE_URL", &base_url),
                ],
            ),
            Arc::new(BoGiaiMaStub::rong()),
        );

        let req = tao_req_chat(
            KHOA_QT_GIA,
            json!({
                "model": "gemini-web/gemini-3-flash",
                "stream": true,
                "messages": [{"role": "user", "content": "Chuyển tài khoản SSE"}]
            }),
        );
        let resp = app.clone().oneshot(req).await.expect("resp stream");
        assert_eq!(resp.status(), StatusCode::OK);
        let sse_bytes = to_bytes(resp.into_body(), 1024_usize * 1024_usize)
            .await
            .expect("đọc SSE");
        let su_kien = phan_tich_sse(&sse_bytes);
        assert_eq!(su_kien.last(), Some(&json!("[DONE]")));
        let mut gop = String::new();
        for ev in &su_kien {
            assert!(ev.get("error").is_none(), "không được trộn lỗi vào SSE");
            if let Some(c) = ev["choices"][0]["delta"]["content"].as_str() {
                gop.push_str(c);
            }
        }
        assert_eq!(gop, "Xin chao ok");

        // Chờ tác vụ nền (thoát nhanh do chưa cấu hình may-dang-nhap) để trạng thái ổn định.
        let mut tk0_hong = false;
        for _ in 0_usize..100_usize {
            let (st_sk, _, sk) = lay_suc_khoe(&app).await;
            let tk0 = &sk["tai_khoan"][0];
            if st_sk == StatusCode::OK && tk0["dang_lam_moi"] == json!(false) {
                assert_eq!(tk0["trang_thai"], json!("hong"));
                assert_eq!(tk0["khoe"], json!(false));
                assert!(!tk0["hong_den"].is_null());
                tk0_hong = true;
                break;
            }
            tokio::time::sleep(Duration::from_millis(25_u64)).await;
        }
        assert!(tk0_hong, "tài khoản 1 phải chuyển sang trang_thai = hong");
        mock_srv.abort();
    }

    // 2. Cả 2 tài khoản cùng 401 -> 401 cookie_rejected, không bịa nội dung
    {
        let tmp = ThuMucTam::tao("tang_c_tat_ca_401");
        let (base_url, mock_srv) = chay_mock_gemini(MockGeminiState {
            cho_phep_tat_ca_401: Arc::new(AtomicBool::new(true)),
            ..Default::default()
        })
        .await;

        let cookie_goc = ghi_tep_cookie_0600(
            tmp.path(),
            "cookies.json",
            serde_json::to_vec(&json!([
                "__Secure-1PSID=psid-c-hong-001; __Secure-1PSIDTS=ts-c-1",
                "__Secure-1PSID=psid-c-hong-002; __Secure-1PSIDTS=ts-c-2"
            ]))
            .expect("json")
            .as_slice(),
        );
        let cookie_str = cookie_goc.to_string_lossy().to_string();
        let app = app_voi_crypto(
            cau_hinh_tu_map(
                tmp.path(),
                &[
                    ("W2A_GEMINI_COOKIES_FILE", &cookie_str),
                    ("W2A_GEMINI_BASE_URL", &base_url),
                ],
            ),
            Arc::new(BoGiaiMaStub::rong()),
        );

        let req = tao_req_chat(
            KHOA_QT_GIA,
            json!({
                "model": "gemini-web/gemini-3-flash",
                "stream": true,
                "messages": [{"role": "user", "content": "Hết tài khoản"}]
            }),
        );
        let (st, _, body) = doc_json(app.clone().oneshot(req).await.expect("resp")).await;
        assert_eq!(st, StatusCode::UNAUTHORIZED);
        assert_eq!(body["error"]["code"], json!("cookie_rejected"));
        assert!(body.get("choices").is_none());

        let mut xong_nen = false;
        for _ in 0_usize..100_usize {
            let (_, _, sk) = lay_suc_khoe(&app).await;
            if sk["tai_khoan"][0]["dang_lam_moi"] == json!(false)
                && sk["tai_khoan"][1]["dang_lam_moi"] == json!(false)
            {
                xong_nen = true;
                break;
            }
            tokio::time::sleep(Duration::from_millis(25_u64)).await;
        }
        assert!(xong_nen, "hai tác vụ nền Tầng b phải hoàn tất trước khi dọn thư mục tạm");
        mock_srv.abort();
    }
}

#[tokio::test]
#[ignore = "chờ port tự đăng nhập lại (khoi_phuc.rs) lên nền BotGuard/luuquangvu; bản tham chiếu: nhánh w2a-tich-hop-3032-nen3032"]
async fn test_bao_mat_trang_thai_leo_thang_quyen_idor_va_khong_lo_cookie() {
    let tmp = ThuMucTam::tao("bao_mat_sk");
    let (gemini_url, gemini_srv) = chay_mock_gemini(MockGeminiState {
        cho_phep_tat_ca_401: Arc::new(AtomicBool::new(true)),
        ..Default::default()
    })
    .await;
    let (dn_url, dn_srv) = chay_mock_may_dang_nhap(MockMayDangNhapState {
        khoa_dung: "khoa-dn-gia-bao-mat-01".to_string(),
        cong_mo_onboard: None,
        da_mo_onboard: Arc::new(AtomicBool::new(false)),
        trang_thai_onboard: "need_human".to_string(),
        cac_trang_thai_poll: Arc::new(Mutex::new(Vec::new())),
        cookies_tra_ve: HashMap::new(),
        so_lan_onboard: Arc::new(AtomicUsize::new(0_usize)),
        so_lan_poll: Arc::new(AtomicUsize::new(0_usize)),
        so_lan_cookies: Arc::new(AtomicUsize::new(0_usize)),
        co_loi_auth: Arc::new(AtomicBool::new(false)),
        cookies_tra_429_dau: Arc::new(AtomicBool::new(false)),
        onboard_da_nhan: Arc::new(Mutex::new(Vec::new())),
    })
    .await;

    ghi_khoa_khach(
        tmp.path(),
        &json!({
            "khoa": [
                {
                    "id": "kk_gemini",
                    "nhan": "Khách gemini-web",
                    "bat": true,
                    "pham_vi": ["chat@gemini-web"],
                    "bam": sha256_hex(KHOA_KHACH_GEMINI.as_bytes())
                },
                {
                    "id": "kk_sao",
                    "nhan": "Khách phạm vi sao",
                    "bat": true,
                    "pham_vi": ["*"],
                    "bam": sha256_hex(KHOA_KHACH_SAO.as_bytes())
                }
            ]
        }),
    );
    ghi_bi_mat_w2a1(
        tmp.path(),
        "bi_mat/_tai_khoan_da_luu.json",
        &json!({
            "tk_bao_mat": {
                "module_id": "gemini-web",
                "email": "nguoi-mat@example.invalid",
                "mat_khau": "mat-khau-gia-bao-mat-01",
                "totp_secret": TOTP_GIA
            }
        }),
    );
    ghi_metadata_tai_khoan_w2a1(
        tmp.path(),
        &[("psid-bao-mat-001", "nguoi-mat@example.invalid", "google-nguoi-mat")],
    );
    ghi_bi_mat_w2a1(
        tmp.path(),
        "bi_mat/may-dang-nhap.json",
        &json!({
            "dich_vu_url": dn_url,
            "khoa_dich_vu": "khoa-dn-gia-bao-mat-01"
        }),
    );

    let cookie_goc = ghi_tep_cookie_0600(
        tmp.path(),
        "cookies.json",
        br#"["__Secure-1PSID=psid-bao-mat-001; __Secure-1PSIDTS=ts-bao-mat-001"]"#,
    );
    let cookie_str = cookie_goc.to_string_lossy().to_string();

    let app = app_thuc(cau_hinh_tu_map(
        tmp.path(),
        &[
            ("WEB2API_KHOA_CHINH", KHOA_CHINH_HEX_GIA),
            ("W2A_GEMINI_COOKIES_FILE", &cookie_str),
            ("W2A_GEMINI_BASE_URL", &gemini_url),
        ],
    ));

    // 1. GET /health công khai: chỉ có ok và phien_ban
    let (st_pub, _, body_pub) =
        doc_json(app.clone().oneshot(tao_req_get_auth("/health", None)).await.expect("resp")).await;
    assert_eq!(st_pub, StatusCode::OK);
    let obj_pub = body_pub.as_object().expect("health JSON object");
    assert_eq!(obj_pub.len(), 2_usize);
    assert_eq!(obj_pub.get("ok"), Some(&json!(true)));
    assert!(obj_pub.contains_key("phien_ban"));
    assert!(!obj_pub.contains_key("nha_cung_cap"));

    // 2. GET /health?chi_tiet=1
    let (st_h_401, _, _) = doc_json(
        app.clone()
            .oneshot(tao_req_get_auth("/health?chi_tiet=1", None))
            .await
            .expect("resp"),
    )
    .await;
    assert_eq!(st_h_401, StatusCode::UNAUTHORIZED);

    let (st_h_403, _, _) = doc_json(
        app.clone()
            .oneshot(tao_req_get_auth(
                "/health?chi_tiet=1",
                Some(KHOA_KHACH_GEMINI),
            ))
            .await
            .expect("resp"),
    )
    .await;
    assert_eq!(st_h_403, StatusCode::FORBIDDEN);

    let (st_h_200, _, body_h_200) = doc_json(
        app.clone()
            .oneshot(tao_req_get_auth("/health?chi_tiet=1", Some(KHOA_QT_GIA)))
            .await
            .expect("resp"),
    )
    .await;
    assert_eq!(st_h_200, StatusCode::OK);
    assert!(body_h_200["nha_cung_cap"]["gemini-web"].is_object());

    // GET /health?chi_tiet=true và khoá khách phạm vi ["*"] cũng phải bị chặn
    let (st_ht_401, _, _) = doc_json(
        app.clone()
            .oneshot(tao_req_get_auth("/health?chi_tiet=true", None))
            .await
            .expect("resp"),
    )
    .await;
    assert_eq!(st_ht_401, StatusCode::UNAUTHORIZED);
    let (st_ht_403, _, _) = doc_json(
        app.clone()
            .oneshot(tao_req_get_auth(
                "/health?chi_tiet=true",
                Some(KHOA_KHACH_SAO),
            ))
            .await
            .expect("resp"),
    )
    .await;
    assert_eq!(st_ht_403, StatusCode::FORBIDDEN);
    let (st_hs_403, _, _) = doc_json(
        app.clone()
            .oneshot(tao_req_get_auth(
                "/health?chi_tiet=1",
                Some(KHOA_KHACH_SAO),
            ))
            .await
            .expect("resp"),
    )
    .await;
    assert_eq!(st_hs_403, StatusCode::FORBIDDEN);

    // 3. /api/modules/gemini-web/suc-khoe
    let (st_sk_401, _, _) = doc_json(
        app.clone()
            .oneshot(tao_req_get_auth("/api/modules/gemini-web/suc-khoe", None))
            .await
            .expect("resp"),
    )
    .await;
    assert_eq!(st_sk_401, StatusCode::UNAUTHORIZED);

    let (st_sk_403, _, _) = doc_json(
        app.clone()
            .oneshot(tao_req_get_auth(
                "/api/modules/gemini-web/suc-khoe",
                Some(KHOA_KHACH_GEMINI),
            ))
            .await
            .expect("resp"),
    )
    .await;
    assert_eq!(st_sk_403, StatusCode::FORBIDDEN);
    let (st_sk_sao_403, _, _) = doc_json(
        app.clone()
            .oneshot(tao_req_get_auth(
                "/api/modules/gemini-web/suc-khoe",
                Some(KHOA_KHACH_SAO),
            ))
            .await
            .expect("resp"),
    )
    .await;
    assert_eq!(st_sk_sao_403, StatusCode::FORBIDDEN);
    let (st_sk_la_403, _, _) = doc_json(
        app.clone()
            .oneshot(tao_req_get_auth(
                "/api/modules/module-la/suc-khoe",
                Some(KHOA_KHACH_SAO),
            ))
            .await
            .expect("resp"),
    )
    .await;
    assert_eq!(st_sk_la_403, StatusCode::FORBIDDEN);

    let (st_sk_200, _, body_sk_200) = lay_suc_khoe(&app).await;
    assert_eq!(st_sk_200, StatusCode::OK);

    let req_post = Request::builder()
        .method(Method::POST)
        .uri("/api/modules/gemini-web/suc-khoe")
        .header("Authorization", format!("Bearer {KHOA_QT_GIA}"))
        .body(Body::empty())
        .expect("req post");
    let (st_405, hdr_405, _) = doc_json(app.clone().oneshot(req_post).await.expect("resp")).await;
    assert_eq!(st_405, StatusCode::METHOD_NOT_ALLOWED);
    assert_eq!(
        hdr_405.get("allow").and_then(|v| v.to_str().ok()),
        Some("GET")
    );

    // 4. IDOR / path traversal
    let (st_la, _, _) = doc_json(
        app.clone()
            .oneshot(tao_req_get_auth(
                "/api/modules/module-la/suc-khoe",
                Some(KHOA_QT_GIA),
            ))
            .await
            .expect("resp"),
    )
    .await;
    assert_eq!(st_la, StatusCode::NOT_FOUND);

    let (st_trav, _, _) = doc_json(
        app.clone()
            .oneshot(tao_req_get_auth(
                "/api/modules/..%2Fbi_mat/suc-khoe",
                Some(KHOA_QT_GIA),
            ))
            .await
            .expect("resp"),
    )
    .await;
    assert_eq!(st_trav, StatusCode::BAD_REQUEST, "path traversal phải trả 400");

    // Kích hoạt một lượt lỗi để sinh nhật ký rồi quét toàn bộ đầu ra và tệp nhật ký
    let req_err = tao_req_chat(
        KHOA_QT_GIA,
        json!({
            "model": "gemini-web/gemini-3-flash",
            "messages": [{"role": "user", "content": "Tạo nhật ký"}]
        }),
    );
    let (st_err, _, body_err) =
        doc_json(app.clone().oneshot(req_err).await.expect("resp err")).await;
    assert_eq!(st_err, StatusCode::UNAUTHORIZED);
    let mut xong = false;
    for _ in 0_usize..100_usize {
        let (_, _, sk) = lay_suc_khoe(&app).await;
        if sk["tai_khoan"][0]["dang_lam_moi"] == json!(false) {
            xong = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(25_u64)).await;
    }
    assert!(xong, "tác vụ nền phải hoàn tất");

    let (st_h_sau, _, body_h_sau) = doc_json(
        app.clone()
            .oneshot(tao_req_get_auth("/health?chi_tiet=1", Some(KHOA_QT_GIA)))
            .await
            .expect("resp health sau loi"),
    )
    .await;
    assert_eq!(st_h_sau, StatusCode::OK);
    let (st_sk_sau, _, body_sk_sau) = lay_suc_khoe(&app).await;
    assert_eq!(st_sk_sau, StatusCode::OK);
    assert_eq!(body_sk_sau["tai_khoan"][0]["can_nguoi"], json!(true));
    assert_eq!(body_sk_sau["tai_khoan"][0]["khoe"], json!(false));

    let raw_h = body_h_200.to_string();
    let raw_sk = body_sk_200.to_string();
    let raw_h_sau = body_h_sau.to_string();
    let raw_sk_sau = body_sk_sau.to_string();
    let raw_err = body_err.to_string();
    let raw_nk = doc_tat_ca_nhat_ky(tmp.path());
    assert!(!raw_nk.trim().is_empty(), "phải có bản ghi nhật ký để kiểm rò rỉ");

    for bi_mat in [
        "psid-bao-mat-001",
        "ts-bao-mat-001",
        "nguoi-mat@example.invalid",
        "mat-khau-gia-bao-mat-01",
        TOTP_GIA,
        "khoa-dn-gia-bao-mat-01",
    ] {
        assert!(
            !raw_h.contains(bi_mat),
            "/health?chi_tiet=1 (trước lỗi) lộ {bi_mat}"
        );
        assert!(!raw_sk.contains(bi_mat), "suc-khoe (trước lỗi) lộ {bi_mat}");
        assert!(
            !raw_h_sau.contains(bi_mat),
            "/health?chi_tiet=1 (sau lỗi) lộ {bi_mat}"
        );
        assert!(
            !raw_sk_sau.contains(bi_mat),
            "suc-khoe (sau lỗi) lộ {bi_mat}"
        );
        assert!(!raw_err.contains(bi_mat), "phản hồi lỗi chat lộ {bi_mat}");
        assert!(!raw_nk.contains(bi_mat), "nhat_ky lộ {bi_mat}");
    }

    dn_srv.abort();
    gemini_srv.abort();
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

#[tokio::test]
#[ignore = "chờ port tự đăng nhập lại (khoi_phuc.rs) lên nền BotGuard/luuquangvu; bản tham chiếu: nhánh w2a-tich-hop-3032-nen3032"]
async fn test_tang_b_giai_ma_w2a1_thuc_qua_appstate_moi_voi_tep_python() {
    let tmp = ThuMucTam::tao("py_w2a1_appstate");
    let mut che_do = HashMap::new();
    che_do.insert("psid-py-w2a1-001".to_string(), "401_all".to_string());
    let (gemini_url, gemini_srv) = chay_mock_gemini(MockGeminiState {
        che_do_theo_psid: che_do,
        ..Default::default()
    })
    .await;

    let mut cookies_moi = HashMap::new();
    cookies_moi.insert("__Secure-1PSID".to_string(), "psid-py-w2a1-moi-002".to_string());
    cookies_moi.insert("__Secure-1PSIDTS".to_string(), "ts-py-w2a1-moi-002".to_string());
    let onboard_da_nhan = Arc::new(Mutex::new(Vec::new()));
    let (dn_url, dn_srv) = chay_mock_may_dang_nhap(MockMayDangNhapState {
        khoa_dung: KHOA_DN_GIA.to_string(),
        cong_mo_onboard: None,
        da_mo_onboard: Arc::new(AtomicBool::new(false)),
        trang_thai_onboard: "success".to_string(),
        cac_trang_thai_poll: Arc::new(Mutex::new(Vec::new())),
        cookies_tra_ve: cookies_moi,
        so_lan_onboard: Arc::new(AtomicUsize::new(0_usize)),
        so_lan_poll: Arc::new(AtomicUsize::new(0_usize)),
        so_lan_cookies: Arc::new(AtomicUsize::new(0_usize)),
        co_loi_auth: Arc::new(AtomicBool::new(false)),
        cookies_tra_429_dau: Arc::new(AtomicBool::new(false)),
        onboard_da_nhan: Arc::clone(&onboard_da_nhan),
    })
    .await;

    let ct_tk = STANDARD
        .decode(CT_TK_PY_B64)
        .expect("giải mã base64 CT_TK_PY_B64");
    let ct_meta = STANDARD
        .decode(CT_META_PY_B64)
        .expect("giải mã base64 CT_META_PY_B64");
    ghi_bi_mat_tho(tmp.path(), "bi_mat/_tai_khoan_da_luu.json", &ct_tk);
    ghi_bi_mat_tho(
        tmp.path(),
        "bi_mat/mo-dun/gemini-web/tai_khoan.json",
        &ct_meta,
    );
    ghi_bi_mat_w2a1(
        tmp.path(),
        "bi_mat/may-dang-nhap.json",
        &json!({
            "dich_vu_url": dn_url,
            "khoa_dich_vu": KHOA_DN_GIA
        }),
    );

    let cookie_goc = ghi_tep_cookie_0600(
        tmp.path(),
        "cookies.json",
        br#"["__Secure-1PSID=psid-py-w2a1-001; __Secure-1PSIDTS=ts-py-cu-001"]"#,
    );
    let cookie_str = cookie_goc.to_string_lossy().to_string();

    let app = app_thuc(cau_hinh_tu_map(
        tmp.path(),
        &[
            ("WEB2API_KHOA_CHINH", KHOA_CHINH_HEX_GIA),
            ("W2A_GEMINI_COOKIES_FILE", &cookie_str),
            ("W2A_GEMINI_BASE_URL", &gemini_url),
            ("WEB2API_GEMINI_DANG_NHAP_POLL_MS", "10"),
            ("WEB2API_GEMINI_DANG_NHAP_CHO_GIAY", "5"),
        ],
    ));

    let req_1 = tao_req_chat(
        KHOA_QT_GIA,
        json!({
            "model": "gemini-web/gemini-3-flash",
            "messages": [{"role": "user", "content": "Thử tệp Python W2A1"}]
        }),
    );
    let (st_1, _, _) = doc_json(app.clone().oneshot(req_1).await.expect("resp 1")).await;
    assert_eq!(st_1, StatusCode::UNAUTHORIZED);

    let mut xong = false;
    for _ in 0_usize..200_usize {
        let (_, _, sk) = lay_suc_khoe(&app).await;
        let tk0 = &sk["tai_khoan"][0];
        if tk0["dang_lam_moi"] == json!(false)
            && tk0["khoe"] == json!(true)
            && tk0["id"] == json!(id_mo_python("psid-py-w2a1-moi-002"))
        {
            xong = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(25_u64)).await;
    }
    assert!(xong, "AppState::moi phải giải mã W2A1 Python và đăng nhập lại thành công");
    assert_eq!(
        *onboard_da_nhan.lock().expect("lock"),
        vec![(
            "google-py-w2a1".to_string(),
            "py-w2a1@example.invalid".to_string(),
        )]
    );

    let req_2 = tao_req_chat(
        KHOA_QT_GIA,
        json!({
            "model": "gemini-web/gemini-3-flash",
            "messages": [{"role": "user", "content": "Chat lại sau đăng nhập"}]
        }),
    );
    let (st_2, _, body_2) = doc_json(app.oneshot(req_2).await.expect("resp 2")).await;
    assert_eq!(st_2, StatusCode::OK);
    assert_eq!(
        body_2["choices"][0]["message"]["content"],
        json!("tra-loi-cua-psid-py-w2a1-moi-002")
    );

    dn_srv.abort();
    gemini_srv.abort();
}

#[tokio::test]
#[ignore = "chờ port tự đăng nhập lại (khoi_phuc.rs) lên nền BotGuard/luuquangvu; bản tham chiếu: nhánh w2a-tich-hop-3032-nen3032"]
async fn test_tang_b_khop_dung_id_sha256_python_va_bo_ghep_theo_vi_tri() {
    // Phần A: có metadata đúng ID SHA-256 Python, thứ tự cookie ngược thứ tự ID tài khoản
    {
        let tmp = ThuMucTam::tao("sha256_khop_meta");
        let mut che_do = HashMap::new();
        che_do.insert("psid-nguoc-z-001".to_string(), "401_all".to_string());
        let (gemini_url, gemini_srv) = chay_mock_gemini(MockGeminiState {
            che_do_theo_psid: che_do,
            ..Default::default()
        })
        .await;

        let onboard_da_nhan = Arc::new(Mutex::new(Vec::new()));
        let (dn_url, dn_srv) = chay_mock_may_dang_nhap(MockMayDangNhapState {
            khoa_dung: KHOA_DN_GIA.to_string(),
            cong_mo_onboard: None,
            da_mo_onboard: Arc::new(AtomicBool::new(false)),
            trang_thai_onboard: "failed".to_string(),
            cac_trang_thai_poll: Arc::new(Mutex::new(Vec::new())),
            cookies_tra_ve: HashMap::new(),
            so_lan_onboard: Arc::new(AtomicUsize::new(0_usize)),
            so_lan_poll: Arc::new(AtomicUsize::new(0_usize)),
            so_lan_cookies: Arc::new(AtomicUsize::new(0_usize)),
            co_loi_auth: Arc::new(AtomicBool::new(false)),
            cookies_tra_429_dau: Arc::new(AtomicBool::new(false)),
            onboard_da_nhan: Arc::clone(&onboard_da_nhan),
        })
        .await;

        ghi_bi_mat_w2a1(
            tmp.path(),
            "bi_mat/_tai_khoan_da_luu.json",
            &json!({
                "id_a_dau": {
                    "module_id": "gemini-web",
                    "email": "a@example.invalid",
                    "ho_so_google": "google-a",
                    "mat_khau": MAT_KHAU_GIA
                },
                "id_z_sau": {
                    "module_id": "gemini-web",
                    "email": "z@example.invalid",
                    "ho_so_google": "google-z",
                    "mat_khau": MAT_KHAU_GIA
                }
            }),
        );
        ghi_metadata_tai_khoan_w2a1(
            tmp.path(),
            &[
                ("psid-nguoc-z-001", "z@example.invalid", "google-z"),
                ("psid-nguoc-a-002", "a@example.invalid", "google-a"),
            ],
        );
        ghi_bi_mat_w2a1(
            tmp.path(),
            "bi_mat/may-dang-nhap.json",
            &json!({
                "dich_vu_url": dn_url,
                "khoa_dich_vu": KHOA_DN_GIA
            }),
        );

        let cookie_goc = ghi_tep_cookie_0600(
            tmp.path(),
            "cookies.json",
            serde_json::to_vec(&json!([
                "__Secure-1PSID=psid-nguoc-z-001; __Secure-1PSIDTS=ts-z-1",
                "__Secure-1PSID=psid-nguoc-a-002; __Secure-1PSIDTS=ts-a-2"
            ]))
            .expect("json")
            .as_slice(),
        );
        let cookie_str = cookie_goc.to_string_lossy().to_string();
        let app = app_thuc(cau_hinh_tu_map(
            tmp.path(),
            &[
                ("WEB2API_KHOA_CHINH", KHOA_CHINH_HEX_GIA),
                ("W2A_GEMINI_COOKIES_FILE", &cookie_str),
                ("W2A_GEMINI_BASE_URL", &gemini_url),
            ],
        ));

        let (_, _, sk_dau) = lay_suc_khoe(&app).await;
        assert_eq!(sk_dau["tai_khoan"][0]["id"], json!("tk-241239e3112a"));
        assert_eq!(sk_dau["tai_khoan"][1]["id"], json!("tk-72308ef8af8f"));

        let req = tao_req_chat(
            KHOA_QT_GIA,
            json!({
                "model": "gemini-web/gemini-3-flash",
                "messages": [{"role": "user", "content": "Kích hoạt đăng nhập đúng tài khoản Z"}]
            }),
        );
        let (st, _, _) = doc_json(app.clone().oneshot(req).await.expect("resp")).await;
        assert_eq!(st, StatusCode::OK);

        let mut xong = false;
        for _ in 0_usize..100_usize {
            let (_, _, sk) = lay_suc_khoe(&app).await;
            if sk["tai_khoan"][0]["dang_lam_moi"] == json!(false)
                && !onboard_da_nhan.lock().expect("lock").is_empty()
            {
                xong = true;
                break;
            }
            tokio::time::sleep(Duration::from_millis(25_u64)).await;
        }
        assert!(xong, "phải gọi onboard cho tài khoản z");
        assert_eq!(
            *onboard_da_nhan.lock().expect("lock"),
            vec![("google-z".to_string(), "z@example.invalid".to_string())]
        );

        dn_srv.abort();
        gemini_srv.abort();
    }

    // Phần B: không có metadata tai_khoan.json -> không được ghép theo vị trí
    {
        let tmp = ThuMucTam::tao("sha256_khong_meta");
        let (gemini_url, gemini_srv) = chay_mock_gemini(MockGeminiState {
            cho_phep_tat_ca_401: Arc::new(AtomicBool::new(true)),
            ..Default::default()
        })
        .await;

        let so_onboard = Arc::new(AtomicUsize::new(0_usize));
        let (dn_url, dn_srv) = chay_mock_may_dang_nhap(MockMayDangNhapState {
            khoa_dung: KHOA_DN_GIA.to_string(),
            cong_mo_onboard: None,
            da_mo_onboard: Arc::new(AtomicBool::new(false)),
            trang_thai_onboard: "failed".to_string(),
            cac_trang_thai_poll: Arc::new(Mutex::new(Vec::new())),
            cookies_tra_ve: HashMap::new(),
            so_lan_onboard: Arc::clone(&so_onboard),
            so_lan_poll: Arc::new(AtomicUsize::new(0_usize)),
            so_lan_cookies: Arc::new(AtomicUsize::new(0_usize)),
            co_loi_auth: Arc::new(AtomicBool::new(false)),
            cookies_tra_429_dau: Arc::new(AtomicBool::new(false)),
            onboard_da_nhan: Arc::new(Mutex::new(Vec::new())),
        })
        .await;

        ghi_bi_mat_w2a1(
            tmp.path(),
            "bi_mat/_tai_khoan_da_luu.json",
            &json!({
                "id_a_dau": {
                    "module_id": "gemini-web",
                    "email": "a@example.invalid",
                    "ho_so_google": "google-a",
                    "mat_khau": MAT_KHAU_GIA
                }
            }),
        );
        ghi_bi_mat_w2a1(
            tmp.path(),
            "bi_mat/may-dang-nhap.json",
            &json!({
                "dich_vu_url": dn_url,
                "khoa_dich_vu": KHOA_DN_GIA
            }),
        );

        let cookie_goc = ghi_tep_cookie_0600(
            tmp.path(),
            "cookies.json",
            br#"["__Secure-1PSID=psid-nguoc-z-001; __Secure-1PSIDTS=ts-z-1"]"#,
        );
        let cookie_str = cookie_goc.to_string_lossy().to_string();
        let app = app_thuc(cau_hinh_tu_map(
            tmp.path(),
            &[
                ("WEB2API_KHOA_CHINH", KHOA_CHINH_HEX_GIA),
                ("W2A_GEMINI_COOKIES_FILE", &cookie_str),
                ("W2A_GEMINI_BASE_URL", &gemini_url),
            ],
        ));

        let req = tao_req_chat(
            KHOA_QT_GIA,
            json!({
                "model": "gemini-web/gemini-3-flash",
                "messages": [{"role": "user", "content": "Không có metadata"}]
            }),
        );
        let (st, _, _) = doc_json(app.clone().oneshot(req).await.expect("resp")).await;
        assert_eq!(st, StatusCode::UNAUTHORIZED);

        let mut xong = false;
        for _ in 0_usize..100_usize {
            let (_, _, sk) = lay_suc_khoe(&app).await;
            if sk["tai_khoan"][0]["dang_lam_moi"] == json!(false)
                && sk["tai_khoan"][0]["loi_gan_nhat"] == json!("khong_co_tai_khoan_luu")
            {
                xong = true;
                break;
            }
            tokio::time::sleep(Duration::from_millis(25_u64)).await;
        }
        assert!(xong, "trượt metadata phải ghi khong_co_tai_khoan_luu");
        assert_eq!(so_onboard.load(Ordering::SeqCst), 0_usize);
        let cac_dong = cac_dong_nhat_ky_json(tmp.path());
        assert!(cac_dong.iter().any(|rec| {
            rec["kenh"] == json!("gemini_web")
                && rec["them"]["ly_do"] == json!("khong_co_tai_khoan_luu")
        }));

        dn_srv.abort();
        gemini_srv.abort();
    }
}

#[tokio::test]
#[ignore = "chờ port tự đăng nhập lại (khoi_phuc.rs) lên nền BotGuard/luuquangvu; bản tham chiếu: nhánh w2a-tich-hop-3032-nen3032"]
async fn test_cookie_ben_tuan_thu_ma_hoa_w2a1_va_khoi_dong_lai_ca_hai_cau_hinh() {
    for (nhan, bat_buoc, ts_moi) in [
        ("bat_buoc_1", "1", "ts-ma-hoa-bb-002"),
        ("bat_buoc_0", "0", "ts-ma-hoa-ko-bb-002"),
    ] {
        let tmp = ThuMucTam::tao(nhan);
        let set_ts = Arc::new(Mutex::new(Some(ts_moi.to_string())));
        let ts_init_da_nhan = Arc::new(Mutex::new(Vec::new()));
        let ts_batch_da_nhan = Arc::new(Mutex::new(Vec::new()));
        let (base_url, mock_srv) = chay_mock_gemini(MockGeminiState {
            set_cookie_ts_khi_init: Arc::clone(&set_ts),
            ts_init_da_nhan: Arc::clone(&ts_init_da_nhan),
            ts_batch_da_nhan: Arc::clone(&ts_batch_da_nhan),
            ..Default::default()
        })
        .await;

        let cookie_goc = ghi_tep_cookie_0400(
            tmp.path(),
            "cookies_goc.json",
            br#"["__Secure-1PSID=psid-w2a1-ben-001; __Secure-1PSIDTS=ts-w2a1-cu-001"]"#,
        );
        let cookie_str = cookie_goc.to_string_lossy().to_string();

        let ch = cau_hinh_tu_map(
            tmp.path(),
            &[
                ("WEB2API_KHOA_CHINH", KHOA_CHINH_HEX_GIA),
                ("WEB2API_BAT_BUOC_MA_HOA", bat_buoc),
                ("W2A_GEMINI_COOKIES_FILE", &cookie_str),
                ("W2A_GEMINI_BASE_URL", &base_url),
            ],
        );

        let app_1 = app_thuc(ch.clone());
        let req_1 = tao_req_chat(
            KHOA_QT_GIA,
            json!({
                "model": "gemini-web/gemini-3-flash",
                "messages": [{"role": "user", "content": "Xoay cookie có khoá chính"}]
            }),
        );
        let (st_1, _, _) = doc_json(app_1.oneshot(req_1).await.expect("resp 1")).await;
        assert_eq!(st_1, StatusCode::OK);

        let ben_path = tmp.path().join(REL_TEP_COOKIE_BEN);
        let raw_ben = fs::read(&ben_path).expect("đọc cookies_ben.json");
        assert!(
            raw_ben.starts_with(TIEN_TO_MA_HOA),
            "{nhan}: cookies_ben.json phải mã hoá W2A1 khi có khoá chính"
        );
        assert!(
            !String::from_utf8_lossy(&raw_ben).contains(ts_moi),
            "{nhan}: cookies_ben.json không được chứa TS dạng rõ"
        );

        *set_ts.lock().expect("lock") = None;
        ts_init_da_nhan.lock().expect("lock").clear();
        ts_batch_da_nhan.lock().expect("lock").clear();

        let app_2 = app_thuc(ch.clone());
        let req_2 = tao_req_chat(
            KHOA_QT_GIA,
            json!({
                "model": "gemini-web/gemini-3-flash",
                "messages": [{"role": "user", "content": "Khởi động lại đọc W2A1"}]
            }),
        );
        let (st_2, _, _) = doc_json(app_2.oneshot(req_2).await.expect("resp 2")).await;
        assert_eq!(st_2, StatusCode::OK);
        assert_eq!(
            *ts_init_da_nhan.lock().expect("lock"),
            vec![ts_moi.to_string()]
        );
        assert_eq!(
            *ts_batch_da_nhan.lock().expect("lock"),
            vec![ts_moi.to_string()]
        );

        if bat_buoc == "0" {
            let ban_ro_gia = json!({
                "phien_ban": 1_u32,
                "cap_nhat_luc": 1_700_000_000_i64,
                "tai_khoan": []
            });
            fs::write(
                &ben_path,
                serde_json::to_vec(&ban_ro_gia).expect("serialize"),
            )
            .expect("ghi bản rõ");
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                fs::set_permissions(&ben_path, fs::Permissions::from_mode(0o600_u32))
                    .expect("chmod 0600");
            }
            assert!(
                doc_cookies_ben_voi_crypto(&ch, &BoGiaiMaW2a1).is_err(),
                "có khoá chính và tắt cho_doc_ro phải từ chối cookies_ben bản rõ dù bat_buoc_ma_hoa=0"
            );
        }

        mock_srv.abort();
    }
}

#[tokio::test]
#[ignore = "chờ port tự đăng nhập lại (khoi_phuc.rs) lên nền BotGuard/luuquangvu; bản tham chiếu: nhánh w2a-tich-hop-3032-nen3032"]
async fn test_chat_dang_chay_khong_ghi_de_cookie_vua_xoay_cua_vong_nen() {
    let tmp = ThuMucTam::tao("khong_ghi_de_xoay");
    let set_ts = Arc::new(Mutex::new(None));
    let ts_batch_da_nhan = Arc::new(Mutex::new(Vec::new()));
    let bat_chan_batch = Arc::new(AtomicBool::new(false));
    let da_mo_chan_batch = Arc::new(AtomicBool::new(false));
    let da_vao_batch = Arc::new(tokio::sync::Notify::new());
    let chan_batch = Arc::new(tokio::sync::Notify::new());

    let (base_url, mock_srv) = chay_mock_gemini(MockGeminiState {
        set_cookie_ts_khi_init: Arc::clone(&set_ts),
        ts_batch_da_nhan: Arc::clone(&ts_batch_da_nhan),
        bat_chan_batch: Arc::clone(&bat_chan_batch),
        da_mo_chan_batch: Arc::clone(&da_mo_chan_batch),
        da_vao_batch: Some(Arc::clone(&da_vao_batch)),
        chan_batch: Some(Arc::clone(&chan_batch)),
        ..Default::default()
    })
    .await;

    let cookie_goc = ghi_tep_cookie_0600(
        tmp.path(),
        "cookies.json",
        br#"["__Secure-1PSID=psid-race-001; __Secure-1PSIDTS=ts-ban-dau-001"]"#,
    );
    let cookie_str = cookie_goc.to_string_lossy().to_string();

    let app = app_thuc(cau_hinh_tu_map(
        tmp.path(),
        &[
            ("W2A_GEMINI_COOKIES_FILE", &cookie_str),
            ("W2A_GEMINI_BASE_URL", &base_url),
            ("WEB2API_GEMINI_LAM_MOI_GIAY", "1"),
        ],
    ));

    // Lượt 1: làm ấm snlm0e với ts-ban-dau-001
    let req_1 = tao_req_chat(
        KHOA_QT_GIA,
        json!({
            "model": "gemini-web/gemini-3-flash",
            "messages": [{"role": "user", "content": "Làm ấm"}]
        }),
    );
    let (st_1, _, _) = doc_json(app.clone().oneshot(req_1).await.expect("resp 1")).await;
    assert_eq!(st_1, StatusCode::OK);

    // Lượt 2: giữ chat đang chạy trong batchexecute khi vòng nền xoay sang ts-vong-nen-moi-999
    bat_chan_batch.store(true, Ordering::SeqCst);
    let cho_vao = da_vao_batch.notified();
    tokio::pin!(cho_vao);
    cho_vao.as_mut().enable();

    let app_chat_2 = app.clone();
    let task_chat_2 = tokio::spawn(async move {
        let req_2 = tao_req_chat(
            KHOA_QT_GIA,
            json!({
                "model": "gemini-web/gemini-3-flash",
                "messages": [{"role": "user", "content": "Chat chậm đang chạy"}]
            }),
        );
        let (st, _, _) = doc_json(app_chat_2.oneshot(req_2).await.expect("resp 2")).await;
        st
    });

    tokio::time::timeout(Duration::from_secs(5_u64), cho_vao)
        .await
        .expect("chat 2 phải vào tới batchexecute");
    *set_ts.lock().expect("lock") = Some("ts-vong-nen-moi-999".to_string());

    let ben_path = tmp.path().join(REL_TEP_COOKIE_BEN);
    let mut da_xoay = false;
    for _ in 0_usize..200_usize {
        let co_ts_moi = fs::read_to_string(&ben_path)
            .ok()
            .is_some_and(|s| s.contains("ts-vong-nen-moi-999"));
        if co_ts_moi {
            let (_, _, sk) = lay_suc_khoe(&app).await;
            if sk["tai_khoan"][0]["dang_lam_moi"] == json!(false) {
                da_xoay = true;
                break;
            }
        }
        tokio::time::sleep(Duration::from_millis(25_u64)).await;
    }
    assert!(da_xoay, "vòng nền phải xoay cookie trong khi chat 2 đang chạy");

    // Mở chốt cho chat 2 kết thúc (không có Set-Cookie trong phản hồi chat 2)
    *set_ts.lock().expect("lock") = None;
    da_mo_chan_batch.store(true, Ordering::SeqCst);
    chan_batch.notify_waiters();
    assert_eq!(task_chat_2.await.expect("join chat 2"), StatusCode::OK);

    let noi_dung_ben = fs::read_to_string(&ben_path).expect("đọc cookies_ben.json");
    assert!(noi_dung_ben.contains("ts-vong-nen-moi-999"));
    assert!(!noi_dung_ben.contains("ts-ban-dau-001"));

    bat_chan_batch.store(false, Ordering::SeqCst);
    ts_batch_da_nhan.lock().expect("lock").clear();
    let req_3 = tao_req_chat(
        KHOA_QT_GIA,
        json!({
            "model": "gemini-web/gemini-3-flash",
            "messages": [{"role": "user", "content": "Chat 3 sau vòng xoay"}]
        }),
    );
    let (st_3, _, _) = doc_json(app.oneshot(req_3).await.expect("resp 3")).await;
    assert_eq!(st_3, StatusCode::OK);
    assert_eq!(
        *ts_batch_da_nhan.lock().expect("lock"),
        vec!["ts-vong-nen-moi-999".to_string()]
    );

    mock_srv.abort();
}

#[tokio::test]
#[ignore = "chờ port tự đăng nhập lại (khoi_phuc.rs) lên nền BotGuard/luuquangvu; bản tham chiếu: nhánh w2a-tich-hop-3032-nen3032"]
async fn test_duong_truyen_moi_thu_set_cookie_tu_process_session_va_doc_lai_sau_khoi_dong() {
    let tmp = ThuMucTam::tao("moi_set_cookie_ps");

    let bg_app = Router::new().route(
        "/phien/{account_id}/snapshot",
        post(move |AxumPath(account_id): AxumPath<String>| async move {
            assert!(account_id.starts_with("tk-"));
            axum::Json(json!({"response": "!bg_sig_test", "salt": "salt_test"}))
        }),
    );
    let bg_listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind bg");
    let bg_addr = bg_listener.local_addr().expect("bg addr");
    let bg_srv = tokio::spawn(async move {
        let _ = axum::serve(bg_listener, bg_app).await;
    });
    let bg_url = format!("http://127.0.0.1:{}", bg_addr.port());

    let set_ts_ps = Arc::new(Mutex::new(Some("ts-process-session-002".to_string())));
    let app_ts_seen = Arc::new(Mutex::new(Vec::new()));
    let ps_ts_seen = Arc::new(Mutex::new(Vec::new()));

    let set_ts_ps_c = Arc::clone(&set_ts_ps);
    let app_ts_c = Arc::clone(&app_ts_seen);
    let ps_ts_c = Arc::clone(&ps_ts_seen);

    let ps_app = Router::new()
        .route(
            "/app",
            get(move |headers: HeaderMap| {
                let seen = Arc::clone(&app_ts_c);
                async move {
                    let ts = tach_cookie_theo_ten(&headers, "__Secure-1PSIDTS");
                    seen.lock().expect("lock").push(ts);
                    let html = r##"<script>WIZ_global_data={"SNlM0e":"snl-moi-1","cfb2h":"bl-1","FdrFJe":"123","TuX5cc":"vi","PI9WOb":"srv-1","d2zJAe":"api-1","W3Yyqf":"123456789012345678901"};</script>"##;
                    Response::builder()
                        .status(StatusCode::OK)
                        .body(Body::from(html))
                        .expect("resp")
                }
            }),
        )
        .route(
            "/v1/processSession",
            post(
                move |Query(params): Query<HashMap<String, String>>, headers: HeaderMap| {
                    let set_ts_ref = Arc::clone(&set_ts_ps_c);
                    let seen = Arc::clone(&ps_ts_c);
                    async move {
                        if params.contains_key("$httpHeaders") {
                            let ts = tach_cookie_theo_ten(&headers, "__Secure-1PSIDTS");
                            seen.lock().expect("lock").push(ts);
                            let bind_body = r##"[[0,["c","sid-moi-1"]]]"##;
                            let frame = format!("{}\n{bind_body}", bind_body.len());
                            let mut builder = Response::builder()
                                .status(StatusCode::OK)
                                .header("x-http-session-id", "gsess-moi-1");
                            if let Some(ts_moi) = set_ts_ref.lock().expect("lock").clone() {
                                builder = builder.header(
                                    "set-cookie",
                                    format!("__Secure-1PSIDTS={ts_moi}; Path=/"),
                                );
                            }
                            return builder.body(Body::from(frame)).expect("resp");
                        }
                        Response::builder()
                            .status(StatusCode::OK)
                            .body(Body::from("ok"))
                            .expect("resp")
                    }
                },
            )
            .get(|| async {
                let k1 =
                    json!([[1_i64, [tao_su_kien_protobuf_b64("Xin chào ", false)]]]).to_string();
                let k2 = json!([[
                    2_i64,
                    [tao_su_kien_protobuf_b64("Xin chào Từ processSession!", true)]
                ]])
                .to_string();
                let body = format!("{}\n{k1}\n{}\n{k2}\n", k1.len(), k2.len());
                Response::builder()
                    .status(StatusCode::OK)
                    .body(Body::from(body))
                    .expect("resp")
            }),
        );
    let ps_listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind ps");
    let ps_addr = ps_listener.local_addr().expect("ps addr");
    let ps_srv = tokio::spawn(async move {
        let _ = axum::serve(ps_listener, chung_gemini::co_model(ps_app)).await;
    });
    let ps_url = format!("http://127.0.0.1:{}", ps_addr.port());

    let cookie_goc = ghi_tep_cookie_0400(
        tmp.path(),
        "cookies_moi.json",
        br#"["__Secure-1PSID=psid-moi-ben-001; __Secure-1PSIDTS=ts-moi-cu-001; SAPISID=sapi-moi-001"]"#,
    );
    let cookie_str = cookie_goc.to_string_lossy().to_string();

    let ch = cau_hinh_tu_map(
        tmp.path(),
        &[
            ("W2A_GEMINI_COOKIES_FILE", &cookie_str),
            ("W2A_GEMINI_DUONG_TRUYEN", "moi"),
            ("W2A_GEMINI_BASE_URL", &ps_url),
            ("W2A_GEMINI_BOTGUARD_URL", &bg_url),
            ("W2A_GEMINI_BOTGUARD_KEY", BOTGUARD_KEY_GIA),
        ],
    );

    let app_1 = app_thuc(ch.clone());
    let req_1 = tao_req_chat(
        KHOA_QT_GIA,
        json!({
            "model": "gemini-web/gemini-3-flash",
            "messages": [{"role": "user", "content": "Xoay từ processSession"}]
        }),
    );
    let (st_1, _, body_1) = doc_json(app_1.oneshot(req_1).await.expect("resp 1")).await;
    assert_eq!(st_1, StatusCode::OK);
    assert_eq!(
        body_1["choices"][0]["message"]["content"],
        json!("Xin chào Từ processSession!")
    );

    let ben_path = tmp.path().join(REL_TEP_COOKIE_BEN);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = fs::symlink_metadata(&ben_path)
            .expect("metadata")
            .permissions()
            .mode()
            & 0o777_u32;
        assert_eq!(mode, 0o600_u32);
    }
    let noi_dung_ben = fs::read_to_string(&ben_path).expect("đọc cookies_ben.json");
    assert!(noi_dung_ben.contains("ts-process-session-002"));

    // Tắt xoay trên mock, khởi động lại bằng AppState::moi mới -> phải gửi TS vừa thu từ processSession
    *set_ts_ps.lock().expect("lock") = None;
    app_ts_seen.lock().expect("lock").clear();
    ps_ts_seen.lock().expect("lock").clear();

    let app_2 = app_thuc(ch);
    let req_2 = tao_req_chat(
        KHOA_QT_GIA,
        json!({
            "model": "gemini-web/gemini-3-flash",
            "messages": [{"role": "user", "content": "Sau khởi động lại"}]
        }),
    );
    let (st_2, _, _) = doc_json(app_2.oneshot(req_2).await.expect("resp 2")).await;
    assert_eq!(st_2, StatusCode::OK);
    assert_eq!(
        *app_ts_seen.lock().expect("lock"),
        vec!["ts-process-session-002".to_string()]
    );
    assert_eq!(
        *ps_ts_seen.lock().expect("lock"),
        vec!["ts-process-session-002".to_string()]
    );

    bg_srv.abort();
    ps_srv.abort();
}

#[tokio::test]
#[ignore = "chờ port tự đăng nhập lại (khoi_phuc.rs) lên nền BotGuard/luuquangvu; bản tham chiếu: nhánh w2a-tich-hop-3032-nen3032"]
async fn test_tang_c_giu_nguyen_ma_va_thong_tin_loi_goc_khi_tat_ca_400() {
    let tmp = ThuMucTam::tao("tang_c_400");
    let mut che_do = HashMap::new();
    che_do.insert("psid-400-1".to_string(), "400_all".to_string());
    che_do.insert("psid-400-2".to_string(), "400_all".to_string());
    let (base_url, mock_srv) = chay_mock_gemini(MockGeminiState {
        che_do_theo_psid: che_do,
        ..Default::default()
    })
    .await;

    let cookie_goc = ghi_tep_cookie_0600(
        tmp.path(),
        "cookies.json",
        serde_json::to_vec(&json!([
            "__Secure-1PSID=psid-400-1; __Secure-1PSIDTS=ts-400-1",
            "__Secure-1PSID=psid-400-2; __Secure-1PSIDTS=ts-400-2"
        ]))
        .expect("json")
        .as_slice(),
    );
    let cookie_str = cookie_goc.to_string_lossy().to_string();
    let app = app_thuc(cau_hinh_tu_map(
        tmp.path(),
        &[
            ("W2A_GEMINI_COOKIES_FILE", &cookie_str),
            ("W2A_GEMINI_BASE_URL", &base_url),
        ],
    ));

    for stream in [false, true] {
        let req = tao_req_chat(
            KHOA_QT_GIA,
            json!({
                "model": "gemini-web/gemini-3-flash",
                "stream": stream,
                "messages": [{"role": "user", "content": "Thử tất cả 400"}]
            }),
        );
        let (st, _, body) = doc_json(app.clone().oneshot(req).await.expect("resp")).await;
        assert_eq!(st, StatusCode::BAD_REQUEST, "stream={stream} phải giữ mã 400");
        assert_eq!(body["error"]["code"], json!("gemini_upstream_error"));
        let thong_diep = body["error"]["message"].as_str().unwrap_or("");
        assert!(thong_diep.contains("HTTP 400"), "phải giữ thông tin HTTP 400 gốc");
        let raw = body.to_string();
        assert!(!raw.contains("psid-400-1"));
        assert!(!raw.contains("psid-400-2"));
    }

    mock_srv.abort();
}

#[tokio::test]
#[ignore = "chờ port tự đăng nhập lại (khoi_phuc.rs) lên nền BotGuard/luuquangvu; bản tham chiếu: nhánh w2a-tich-hop-3032-nen3032"]
async fn test_suc_khoe_giu_moc_lam_moi_rieng_tung_tai_khoan_sau_khoi_dong() {
    let tmp = ThuMucTam::tao("moc_rieng_tk");
    let mut set_ts_rieng = HashMap::new();
    set_ts_rieng.insert("psid-moc-1".to_string(), "ts-moc-xoay-1".to_string());
    let (base_url, mock_srv) = chay_mock_gemini(MockGeminiState {
        set_cookie_ts_theo_psid: set_ts_rieng,
        ..Default::default()
    })
    .await;

    let cookie_goc = ghi_tep_cookie_0400(
        tmp.path(),
        "cookies.json",
        serde_json::to_vec(&json!([
            "__Secure-1PSID=psid-moc-1; __Secure-1PSIDTS=ts-moc-cu-1",
            "__Secure-1PSID=psid-moc-2; __Secure-1PSIDTS=ts-moc-cu-2"
        ]))
        .expect("json")
        .as_slice(),
    );
    let cookie_str = cookie_goc.to_string_lossy().to_string();
    let ch = cau_hinh_tu_map(
        tmp.path(),
        &[
            ("W2A_GEMINI_COOKIES_FILE", &cookie_str),
            ("W2A_GEMINI_BASE_URL", &base_url),
        ],
    );

    let app_1 = app_thuc(ch.clone());
    let req_1 = tao_req_chat(
        KHOA_QT_GIA,
        json!({
            "model": "gemini-web/gemini-3-flash",
            "messages": [{"role": "user", "content": "Chỉ xoay tài khoản 0"}]
        }),
    );
    let (st_1, _, body_1) = doc_json(app_1.clone().oneshot(req_1).await.expect("resp 1")).await;
    assert_eq!(st_1, StatusCode::OK);
    assert_eq!(
        body_1["choices"][0]["message"]["content"],
        json!("tra-loi-cua-psid-moc-1")
    );

    let (st_sk_1, _, sk_1) = lay_suc_khoe(&app_1).await;
    assert_eq!(st_sk_1, StatusCode::OK);
    let moc_0_truoc = sk_1["tai_khoan"][0]["lan_lam_moi_cuoi"].clone();
    assert!(moc_0_truoc.is_string(), "tài khoản 0 phải có mốc làm mới");
    assert_eq!(
        sk_1["tai_khoan"][1]["lan_lam_moi_cuoi"],
        Value::Null,
        "tài khoản 1 chưa từng làm mới phải trả null trước khởi động lại"
    );

    let app_2 = app_thuc(ch);
    let (st_h_2, _, h_2) = doc_json(
        app_2
            .clone()
            .oneshot(tao_req_get_auth("/health?chi_tiet=1", Some(KHOA_QT_GIA)))
            .await
            .expect("resp health"),
    )
    .await;
    assert_eq!(st_h_2, StatusCode::OK);
    let ds_h = &h_2["nha_cung_cap"]["gemini-web"]["tai_khoan"];
    assert_eq!(ds_h[0]["lan_lam_moi_cuoi"], moc_0_truoc);
    assert_eq!(
        ds_h[1]["lan_lam_moi_cuoi"],
        Value::Null,
        "tài khoản 1 chưa từng làm mới phải trả null sau khởi động lại"
    );

    let (st_sk_2, _, sk_2) = lay_suc_khoe(&app_2).await;
    assert_eq!(st_sk_2, StatusCode::OK);
    assert_eq!(sk_2["tai_khoan"][0]["lan_lam_moi_cuoi"], moc_0_truoc);
    assert_eq!(sk_2["tai_khoan"][1]["lan_lam_moi_cuoi"], Value::Null);

    mock_srv.abort();
}

#[tokio::test]
#[ignore = "chờ port tự đăng nhập lại (khoi_phuc.rs) lên nền BotGuard/luuquangvu; bản tham chiếu: nhánh w2a-tich-hop-3032-nen3032"]
async fn test_appstate_moi_chap_nhan_khoa_chinh_base64_tu_bien_va_tep() {
    // Phần A: WEB2API_KHOA_CHINH dạng base64 chuẩn giải mã W2A1 Python và ghi bền mã hoá.
    {
        let tmp = ThuMucTam::tao("khoa_b64_bien");
        let khoa_bytes = giai_ma_hex_32(KHOA_CHINH_HEX_GIA).expect("khoá mẫu hợp lệ");
        let khoa_b64 = STANDARD.encode(khoa_bytes);

        let mut che_do = HashMap::new();
        che_do.insert("psid-py-w2a1-001".to_string(), "401_all".to_string());
        let (gemini_url, gemini_srv) = chay_mock_gemini(MockGeminiState {
            che_do_theo_psid: che_do,
            ..Default::default()
        })
        .await;

        let mut cookies_moi = HashMap::new();
        cookies_moi.insert("__Secure-1PSID".to_string(), "psid-b64-bien-moi-002".to_string());
        cookies_moi.insert("__Secure-1PSIDTS".to_string(), "ts-b64-bien-moi-002".to_string());
        let onboard_da_nhan = Arc::new(Mutex::new(Vec::new()));
        let (dn_url, dn_srv) = chay_mock_may_dang_nhap(MockMayDangNhapState {
            khoa_dung: KHOA_DN_GIA.to_string(),
            cong_mo_onboard: None,
            da_mo_onboard: Arc::new(AtomicBool::new(false)),
            trang_thai_onboard: "success".to_string(),
            cac_trang_thai_poll: Arc::new(Mutex::new(Vec::new())),
            cookies_tra_ve: cookies_moi,
            so_lan_onboard: Arc::new(AtomicUsize::new(0_usize)),
            so_lan_poll: Arc::new(AtomicUsize::new(0_usize)),
            so_lan_cookies: Arc::new(AtomicUsize::new(0_usize)),
            co_loi_auth: Arc::new(AtomicBool::new(false)),
            cookies_tra_429_dau: Arc::new(AtomicBool::new(false)),
            onboard_da_nhan: Arc::clone(&onboard_da_nhan),
        })
        .await;

        let ct_tk = STANDARD
            .decode(CT_TK_PY_B64)
            .expect("giải mã base64 CT_TK_PY_B64");
        let ct_meta = STANDARD
            .decode(CT_META_PY_B64)
            .expect("giải mã base64 CT_META_PY_B64");
        ghi_bi_mat_tho(tmp.path(), "bi_mat/_tai_khoan_da_luu.json", &ct_tk);
        ghi_bi_mat_tho(
            tmp.path(),
            "bi_mat/mo-dun/gemini-web/tai_khoan.json",
            &ct_meta,
        );
        ghi_bi_mat_w2a1(
            tmp.path(),
            "bi_mat/may-dang-nhap.json",
            &json!({
                "dich_vu_url": dn_url,
                "khoa_dich_vu": KHOA_DN_GIA
            }),
        );

        let cookie_goc = ghi_tep_cookie_0600(
            tmp.path(),
            "cookies.json",
            br#"["__Secure-1PSID=psid-py-w2a1-001; __Secure-1PSIDTS=ts-py-cu-001"]"#,
        );
        let cookie_str = cookie_goc.to_string_lossy().to_string();

        let state = AppState::moi(cau_hinh_tu_map(
            tmp.path(),
            &[
                ("WEB2API_KHOA_CHINH", &khoa_b64),
                ("W2A_GEMINI_COOKIES_FILE", &cookie_str),
                ("W2A_GEMINI_BASE_URL", &gemini_url),
                ("WEB2API_GEMINI_DANG_NHAP_POLL_MS", "10"),
                ("WEB2API_GEMINI_DANG_NHAP_CHO_GIAY", "5"),
            ],
        ))
        .expect("AppState::moi chấp nhận khoá chính base64 từ biến môi trường");
        state
            .kiem_tra_khoi_dong()
            .expect("kiem_tra_khoi_dong với khoá base64 từ biến");
        let app = tao_router(state);

        let req_1 = tao_req_chat(
            KHOA_QT_GIA,
            json!({
                "model": "gemini-web/gemini-3-flash",
                "messages": [{"role": "user", "content": "Thử khoá base64 từ biến"}]
            }),
        );
        let (st_1, _, _) = doc_json(app.clone().oneshot(req_1).await.expect("resp 1")).await;
        assert_eq!(st_1, StatusCode::UNAUTHORIZED);

        let mut xong = false;
        for _ in 0_usize..200_usize {
            let (_, _, sk) = lay_suc_khoe(&app).await;
            let tk0 = &sk["tai_khoan"][0];
            if tk0["dang_lam_moi"] == json!(false)
                && tk0["khoe"] == json!(true)
                && tk0["id"] == json!(id_mo_python("psid-b64-bien-moi-002"))
            {
                xong = true;
                break;
            }
            tokio::time::sleep(Duration::from_millis(25_u64)).await;
        }
        assert!(xong, "Tầng b phải đăng nhập lại thành công với WEB2API_KHOA_CHINH base64");
        assert_eq!(
            *onboard_da_nhan.lock().expect("lock"),
            vec![(
                "google-py-w2a1".to_string(),
                "py-w2a1@example.invalid".to_string(),
            )]
        );

        let ben_path = tmp.path().join(REL_TEP_COOKIE_BEN);
        let raw_ben = fs::read(&ben_path).expect("đọc cookies_ben.json");
        assert!(
            raw_ben.starts_with(TIEN_TO_MA_HOA),
            "cookies_ben.json phải được mã hoá W2A1 khi dùng khoá base64"
        );

        dn_srv.abort();
        gemini_srv.abort();
    }

    // Phần B: WEB2API_KHOA_CHINH_TEP dạng base64 urlsafe không padding (0600, ngoài data_dir).
    {
        let tmp = ThuMucTam::tao("khoa_b64_tep");
        let data_dir = tmp.path().join("data");
        fs::create_dir_all(&data_dir).expect("tạo data_dir");

        let khoa_urlsafe: [u8; 32] = [
            0xfb, 0xff, 0xfe, 0x03, 0x04, 0x05, 0x06, 0x07,
            0x08, 0x09, 0x0a, 0x0b, 0x0c, 0x0d, 0x0e, 0x0f,
            0x10, 0x11, 0x12, 0x13, 0x14, 0x15, 0x16, 0x17,
            0x18, 0x19, 0x1a, 0x1b, 0x1c, 0x1d, 0x1e, 0x1f,
        ];
        let khoa_b64_urlsafe = format!("{}\n", URL_SAFE_NO_PAD.encode(khoa_urlsafe));
        let key_path = ghi_tep_voi_quyen(
            tmp.path(),
            "master_b64.key",
            khoa_b64_urlsafe.as_bytes(),
            0o600_u32,
        );
        let key_str = key_path.to_string_lossy().to_string();

        let set_ts = Arc::new(Mutex::new(Some("ts-b64-tep-002".to_string())));
        let ts_init_da_nhan = Arc::new(Mutex::new(Vec::new()));
        let ts_batch_da_nhan = Arc::new(Mutex::new(Vec::new()));
        let (base_url, mock_srv) = chay_mock_gemini(MockGeminiState {
            set_cookie_ts_khi_init: Arc::clone(&set_ts),
            ts_init_da_nhan: Arc::clone(&ts_init_da_nhan),
            ts_batch_da_nhan: Arc::clone(&ts_batch_da_nhan),
            ..Default::default()
        })
        .await;

        let cookie_goc = ghi_tep_cookie_0400(
            &data_dir,
            "cookies_goc.json",
            br#"["__Secure-1PSID=psid-b64-tep-001; __Secure-1PSIDTS=ts-b64-tep-cu-001"]"#,
        );
        let cookie_str = cookie_goc.to_string_lossy().to_string();
        let ch = cau_hinh_tu_map(
            &data_dir,
            &[
                ("WEB2API_KHOA_CHINH_TEP", &key_str),
                ("W2A_GEMINI_COOKIES_FILE", &cookie_str),
                ("W2A_GEMINI_BASE_URL", &base_url),
            ],
        );

        let state_1 = AppState::moi(ch.clone())
            .expect("AppState::moi chấp nhận WEB2API_KHOA_CHINH_TEP base64 urlsafe");
        state_1
            .kiem_tra_khoi_dong()
            .expect("kiem_tra_khoi_dong với tệp khoá base64 urlsafe");
        let app_1 = tao_router(state_1);

        let req_1 = tao_req_chat(
            KHOA_QT_GIA,
            json!({
                "model": "gemini-web/gemini-3-flash",
                "messages": [{"role": "user", "content": "Xoay với tệp khoá base64 urlsafe"}]
            }),
        );
        let (st_1, _, _) = doc_json(app_1.oneshot(req_1).await.expect("resp 1")).await;
        assert_eq!(st_1, StatusCode::OK);

        let ben_path = data_dir.join(REL_TEP_COOKIE_BEN);
        let raw_ben = fs::read(&ben_path).expect("đọc cookies_ben.json");
        assert!(
            raw_ben.starts_with(TIEN_TO_MA_HOA),
            "cookies_ben.json phải mã hoá W2A1 khi dùng tệp khoá base64"
        );

        *set_ts.lock().expect("lock") = None;
        ts_init_da_nhan.lock().expect("lock").clear();
        ts_batch_da_nhan.lock().expect("lock").clear();

        let state_2 = AppState::moi(ch)
            .expect("khởi động lại AppState::moi với tệp khoá base64 urlsafe");
        state_2
            .kiem_tra_khoi_dong()
            .expect("kiem_tra_khoi_dong sau khởi động lại");
        let app_2 = tao_router(state_2);

        let req_2 = tao_req_chat(
            KHOA_QT_GIA,
            json!({
                "model": "gemini-web/gemini-3-flash",
                "messages": [{"role": "user", "content": "Đọc lại TS sau khởi động"}]
            }),
        );
        let (st_2, _, _) = doc_json(app_2.oneshot(req_2).await.expect("resp 2")).await;
        assert_eq!(st_2, StatusCode::OK);
        assert_eq!(
            *ts_init_da_nhan.lock().expect("lock"),
            vec!["ts-b64-tep-002".to_string()]
        );
        assert_eq!(
            *ts_batch_da_nhan.lock().expect("lock"),
            vec!["ts-b64-tep-002".to_string()]
        );

        mock_srv.abort();
    }
}

#[tokio::test]
#[ignore = "chờ port tự đăng nhập lại (khoi_phuc.rs) lên nền BotGuard/luuquangvu; bản tham chiếu: nhánh w2a-tich-hop-3032-nen3032"]
async fn test_tang_b_so_id_ho_so_phan_biet_hoa_thuong() {
    // Phần A: có hai hồ sơ chỉ khác hoa/thường -> phải khớp đúng "Google-Work", không lấy "google-work".
    {
        let tmp = ThuMucTam::tao("ho_so_phan_biet_hoa");
        let mut che_do = HashMap::new();
        che_do.insert("psid-case-hoa-001".to_string(), "401_all".to_string());
        let (gemini_url, gemini_srv) = chay_mock_gemini(MockGeminiState {
            che_do_theo_psid: che_do,
            ..Default::default()
        })
        .await;

        let onboard_da_nhan = Arc::new(Mutex::new(Vec::new()));
        let (dn_url, dn_srv) = chay_mock_may_dang_nhap(MockMayDangNhapState {
            khoa_dung: KHOA_DN_GIA.to_string(),
            cong_mo_onboard: None,
            da_mo_onboard: Arc::new(AtomicBool::new(false)),
            trang_thai_onboard: "failed".to_string(),
            cac_trang_thai_poll: Arc::new(Mutex::new(Vec::new())),
            cookies_tra_ve: HashMap::new(),
            so_lan_onboard: Arc::new(AtomicUsize::new(0_usize)),
            so_lan_poll: Arc::new(AtomicUsize::new(0_usize)),
            so_lan_cookies: Arc::new(AtomicUsize::new(0_usize)),
            co_loi_auth: Arc::new(AtomicBool::new(false)),
            cookies_tra_429_dau: Arc::new(AtomicBool::new(false)),
            onboard_da_nhan: Arc::clone(&onboard_da_nhan),
        })
        .await;

        ghi_bi_mat_w2a1(
            tmp.path(),
            "bi_mat/_tai_khoan_da_luu.json",
            &json!({
                "id_thuong": {
                    "module_id": "gemini-web",
                    "email": "work-thuong@example.invalid",
                    "ho_so_google": "google-work",
                    "mat_khau": MAT_KHAU_GIA
                },
                "id_hoa": {
                    "module_id": "gemini-web",
                    "email": "work-hoa@example.invalid",
                    "ho_so_google": "Google-Work",
                    "mat_khau": MAT_KHAU_GIA
                }
            }),
        );
        let mut ban_ghi = serde_json::Map::new();
        ban_ghi.insert(
            id_mo_python("psid-case-hoa-001"),
            json!({
                "ho_so": "Google-Work"
            }),
        );
        ghi_bi_mat_w2a1(
            tmp.path(),
            "bi_mat/mo-dun/gemini-web/tai_khoan.json",
            &json!({ "ban_ghi": ban_ghi }),
        );
        ghi_bi_mat_w2a1(
            tmp.path(),
            "bi_mat/may-dang-nhap.json",
            &json!({
                "dich_vu_url": dn_url,
                "khoa_dich_vu": KHOA_DN_GIA
            }),
        );

        let cookie_goc = ghi_tep_cookie_0600(
            tmp.path(),
            "cookies.json",
            br#"["__Secure-1PSID=psid-case-hoa-001; __Secure-1PSIDTS=ts-case-1"]"#,
        );
        let cookie_str = cookie_goc.to_string_lossy().to_string();
        let app = app_thuc(cau_hinh_tu_map(
            tmp.path(),
            &[
                ("WEB2API_KHOA_CHINH", KHOA_CHINH_HEX_GIA),
                ("W2A_GEMINI_COOKIES_FILE", &cookie_str),
                ("W2A_GEMINI_BASE_URL", &gemini_url),
            ],
        ));

        let req = tao_req_chat(
            KHOA_QT_GIA,
            json!({
                "model": "gemini-web/gemini-3-flash",
                "messages": [{"role": "user", "content": "Khớp hồ sơ Google-Work"}]
            }),
        );
        let (st, _, _) = doc_json(app.clone().oneshot(req).await.expect("resp")).await;
        assert_eq!(st, StatusCode::UNAUTHORIZED);

        let mut xong = false;
        for _ in 0_usize..100_usize {
            let (_, _, sk) = lay_suc_khoe(&app).await;
            if sk["tai_khoan"][0]["dang_lam_moi"] == json!(false)
                && !onboard_da_nhan.lock().expect("lock").is_empty()
            {
                xong = true;
                break;
            }
            tokio::time::sleep(Duration::from_millis(25_u64)).await;
        }
        assert!(xong, "phải gọi onboard đúng hồ sơ Google-Work");
        assert_eq!(
            *onboard_da_nhan.lock().expect("lock"),
            vec![(
                "Google-Work".to_string(),
                "work-hoa@example.invalid".to_string(),
            )]
        );

        dn_srv.abort();
        gemini_srv.abort();
    }

    // Phần B: metadata có "GOOGLE-WORK" khác hoa/thường cả hai bản ghi -> không được đăng nhập nhầm.
    {
        let tmp = ThuMucTam::tao("ho_so_khong_khop_hoa");
        let (gemini_url, gemini_srv) = chay_mock_gemini(MockGeminiState {
            cho_phep_tat_ca_401: Arc::new(AtomicBool::new(true)),
            ..Default::default()
        })
        .await;

        let so_onboard = Arc::new(AtomicUsize::new(0_usize));
        let (dn_url, dn_srv) = chay_mock_may_dang_nhap(MockMayDangNhapState {
            khoa_dung: KHOA_DN_GIA.to_string(),
            cong_mo_onboard: None,
            da_mo_onboard: Arc::new(AtomicBool::new(false)),
            trang_thai_onboard: "failed".to_string(),
            cac_trang_thai_poll: Arc::new(Mutex::new(Vec::new())),
            cookies_tra_ve: HashMap::new(),
            so_lan_onboard: Arc::clone(&so_onboard),
            so_lan_poll: Arc::new(AtomicUsize::new(0_usize)),
            so_lan_cookies: Arc::new(AtomicUsize::new(0_usize)),
            co_loi_auth: Arc::new(AtomicBool::new(false)),
            cookies_tra_429_dau: Arc::new(AtomicBool::new(false)),
            onboard_da_nhan: Arc::new(Mutex::new(Vec::new())),
        })
        .await;

        ghi_bi_mat_w2a1(
            tmp.path(),
            "bi_mat/_tai_khoan_da_luu.json",
            &json!({
                "id_thuong": {
                    "module_id": "gemini-web",
                    "email": "work-thuong@example.invalid",
                    "ho_so_google": "google-work",
                    "mat_khau": MAT_KHAU_GIA
                },
                "id_hoa": {
                    "module_id": "gemini-web",
                    "email": "work-hoa@example.invalid",
                    "ho_so_google": "Google-Work",
                    "mat_khau": MAT_KHAU_GIA
                }
            }),
        );
        let mut ban_ghi = serde_json::Map::new();
        ban_ghi.insert(
            id_mo_python("psid-case-khac-001"),
            json!({
                "ho_so": "GOOGLE-WORK"
            }),
        );
        ghi_bi_mat_w2a1(
            tmp.path(),
            "bi_mat/mo-dun/gemini-web/tai_khoan.json",
            &json!({ "ban_ghi": ban_ghi }),
        );
        ghi_bi_mat_w2a1(
            tmp.path(),
            "bi_mat/may-dang-nhap.json",
            &json!({
                "dich_vu_url": dn_url,
                "khoa_dich_vu": KHOA_DN_GIA
            }),
        );

        let cookie_goc = ghi_tep_cookie_0600(
            tmp.path(),
            "cookies.json",
            br#"["__Secure-1PSID=psid-case-khac-001; __Secure-1PSIDTS=ts-case-2"]"#,
        );
        let cookie_str = cookie_goc.to_string_lossy().to_string();
        let app = app_thuc(cau_hinh_tu_map(
            tmp.path(),
            &[
                ("WEB2API_KHOA_CHINH", KHOA_CHINH_HEX_GIA),
                ("W2A_GEMINI_COOKIES_FILE", &cookie_str),
                ("W2A_GEMINI_BASE_URL", &gemini_url),
            ],
        ));

        let req = tao_req_chat(
            KHOA_QT_GIA,
            json!({
                "model": "gemini-web/gemini-3-flash",
                "messages": [{"role": "user", "content": "Không khớp GOOGLE-WORK"}]
            }),
        );
        let (st, _, _) = doc_json(app.clone().oneshot(req).await.expect("resp")).await;
        assert_eq!(st, StatusCode::UNAUTHORIZED);

        let mut xong = false;
        for _ in 0_usize..100_usize {
            let (_, _, sk) = lay_suc_khoe(&app).await;
            if sk["tai_khoan"][0]["dang_lam_moi"] == json!(false)
                && sk["tai_khoan"][0]["loi_gan_nhat"] == json!("khong_co_tai_khoan_luu")
            {
                xong = true;
                break;
            }
            tokio::time::sleep(Duration::from_millis(25_u64)).await;
        }
        assert!(xong, "hồ sơ khác hoa/thường phải báo khong_co_tai_khoan_luu");
        assert_eq!(so_onboard.load(Ordering::SeqCst), 0_usize);

        dn_srv.abort();
        gemini_srv.abort();
    }
}

#[tokio::test]
#[ignore = "chờ port tự đăng nhập lại (khoi_phuc.rs) lên nền BotGuard/luuquangvu; bản tham chiếu: nhánh w2a-tich-hop-3032-nen3032"]
async fn test_duong_truyen_moi_luu_cookie_khi_luot_process_session_loi_sau_bind() {
    let tmp = ThuMucTam::tao("moi_luu_cookie_khi_loi");

    let bg_app = Router::new().route(
        "/phien/{account_id}/snapshot",
        post(move |AxumPath(account_id): AxumPath<String>| async move {
            assert!(account_id.starts_with("tk-"));
            axum::Json(json!({"response": "!bg_sig_test", "salt": "salt_test"}))
        }),
    );
    let bg_listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind bg");
    let bg_addr = bg_listener.local_addr().expect("bg addr");
    let bg_srv = tokio::spawn(async move {
        let _ = axum::serve(bg_listener, bg_app).await;
    });
    let bg_url = format!("http://127.0.0.1:{}", bg_addr.port());

    let set_ts_ps = Arc::new(Mutex::new(Some("ts-bind-truoc-loi-002".to_string())));
    let loi_stream = Arc::new(AtomicBool::new(true));
    let app_ts_seen = Arc::new(Mutex::new(Vec::new()));
    let ps_ts_seen = Arc::new(Mutex::new(Vec::new()));

    let set_ts_ps_c = Arc::clone(&set_ts_ps);
    let loi_stream_c = Arc::clone(&loi_stream);
    let app_ts_c = Arc::clone(&app_ts_seen);
    let ps_ts_c = Arc::clone(&ps_ts_seen);

    let ps_app = Router::new()
        .route(
            "/app",
            get(move |headers: HeaderMap| {
                let seen = Arc::clone(&app_ts_c);
                async move {
                    let ts = tach_cookie_theo_ten(&headers, "__Secure-1PSIDTS");
                    seen.lock().expect("lock").push(ts);
                    let html = r##"<script>WIZ_global_data={"SNlM0e":"snl-moi-1","cfb2h":"bl-1","FdrFJe":"123","TuX5cc":"vi","PI9WOb":"srv-1","d2zJAe":"api-1","W3Yyqf":"12345678901234567890"};</script>"##;
                    Response::builder()
                        .status(StatusCode::OK)
                        .body(Body::from(html))
                        .expect("resp")
                }
            }),
        )
        .route(
            "/v1/processSession",
            post(
                move |Query(params): Query<HashMap<String, String>>, headers: HeaderMap| {
                    let set_ts_ref = Arc::clone(&set_ts_ps_c);
                    let seen = Arc::clone(&ps_ts_c);
                    async move {
                        if params.contains_key("$httpHeaders") {
                            let ts = tach_cookie_theo_ten(&headers, "__Secure-1PSIDTS");
                            seen.lock().expect("lock").push(ts);
                            let bind_body = r##"[[0,["c","sid-moi-loi-1"]]]"##;
                            let frame = format!("{}\n{bind_body}", bind_body.len());
                            let mut builder = Response::builder()
                                .status(StatusCode::OK)
                                .header("x-http-session-id", "gsess-moi-loi-1");
                            if let Some(ts_moi) = set_ts_ref.lock().expect("lock").clone() {
                                builder = builder.header(
                                    "set-cookie",
                                    format!("__Secure-1PSIDTS={ts_moi}; Path=/"),
                                );
                            }
                            return builder.body(Body::from(frame)).expect("resp");
                        }
                        Response::builder()
                            .status(StatusCode::OK)
                            .body(Body::from("ok"))
                            .expect("resp")
                    }
                },
            )
            .get(move || {
                let loi_ref = Arc::clone(&loi_stream_c);
                async move {
                    if loi_ref.load(Ordering::SeqCst) {
                        return Response::builder()
                            .status(StatusCode::INTERNAL_SERVER_ERROR)
                            .body(Body::from("stream error"))
                            .expect("resp");
                    }
                    let k1 =
                        json!([[1_i64, [tao_su_kien_protobuf_b64("Xin chào ", false)]]]).to_string();
                    let k2 = json!([[
                        2_i64,
                        [tao_su_kien_protobuf_b64("Xin chào Sau khi lỗi!", true)]
                    ]])
                    .to_string();
                    let body = format!("{}\n{k1}\n{}\n{k2}\n", k1.len(), k2.len());
                    Response::builder()
                        .status(StatusCode::OK)
                        .body(Body::from(body))
                        .expect("resp")
                }
            }),
        );
    let ps_listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind ps");
    let ps_addr = ps_listener.local_addr().expect("ps addr");
    let ps_srv = tokio::spawn(async move {
        let _ = axum::serve(ps_listener, chung_gemini::co_model(ps_app)).await;
    });
    let ps_url = format!("http://127.0.0.1:{}", ps_addr.port());

    let cookie_goc = ghi_tep_cookie_0400(
        tmp.path(),
        "cookies_moi_loi.json",
        br#"["__Secure-1PSID=psid-moi-loi-001; __Secure-1PSIDTS=ts-moi-loi-cu-001; SAPISID=sapi-moi-loi-001"]"#,
    );
    let cookie_str = cookie_goc.to_string_lossy().to_string();

    let ch = cau_hinh_tu_map(
        tmp.path(),
        &[
            ("W2A_GEMINI_COOKIES_FILE", &cookie_str),
            ("W2A_GEMINI_DUONG_TRUYEN", "moi"),
            ("W2A_GEMINI_BASE_URL", &ps_url),
            ("W2A_GEMINI_BOTGUARD_URL", &bg_url),
            ("W2A_GEMINI_BOTGUARD_KEY", BOTGUARD_KEY_GIA),
        ],
    );

    let app_1 = app_thuc(ch.clone());
    let req_1 = tao_req_chat(
        KHOA_QT_GIA,
        json!({
            "model": "gemini-web/gemini-3-flash",
            "messages": [{"role": "user", "content": "Bind trả TS rồi stream lỗi"}]
        }),
    );
    let (st_1, _, _) = doc_json(app_1.clone().oneshot(req_1).await.expect("resp 1")).await;
    assert_eq!(st_1, StatusCode::BAD_GATEWAY);

    let ben_path = tmp.path().join(REL_TEP_COOKIE_BEN);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = fs::symlink_metadata(&ben_path)
            .expect("metadata")
            .permissions()
            .mode()
            & 0o777_u32;
        assert_eq!(mode, 0o600_u32);
    }
    let noi_dung_ben = fs::read_to_string(&ben_path).expect("đọc cookies_ben.json");
    assert!(
        noi_dung_ben.contains("ts-bind-truoc-loi-002"),
        "TS nhận ở bind phải được lưu bền dù bước stream lỗi"
    );

    *set_ts_ps.lock().expect("lock") = None;
    loi_stream.store(false, Ordering::SeqCst);
    app_ts_seen.lock().expect("lock").clear();
    ps_ts_seen.lock().expect("lock").clear();

    // Khởi động lại bằng AppState::moi mới -> phải gửi TS vừa lưu khi lượt trước lỗi
    let app_2 = app_thuc(ch);
    let req_2 = tao_req_chat(
        KHOA_QT_GIA,
        json!({
            "model": "gemini-web/gemini-3-flash",
            "messages": [{"role": "user", "content": "Sau khởi động lại"}]
        }),
    );
    let (st_2, _, body_2) = doc_json(app_2.oneshot(req_2).await.expect("resp 2")).await;
    assert_eq!(st_2, StatusCode::OK);
    assert_eq!(
        body_2["choices"][0]["message"]["content"],
        json!("Xin chào Sau khi lỗi!")
    );
    assert_eq!(
        *app_ts_seen.lock().expect("lock"),
        vec!["ts-bind-truoc-loi-002".to_string()]
    );
    assert_eq!(
        *ps_ts_seen.lock().expect("lock"),
        vec!["ts-bind-truoc-loi-002".to_string()]
    );

    // Gọi lại trên app_1 cũ -> trong RAM cũng phải đã cập nhật TS từ bind
    app_ts_seen.lock().expect("lock").clear();
    ps_ts_seen.lock().expect("lock").clear();
    let req_3 = tao_req_chat(
        KHOA_QT_GIA,
        json!({
            "model": "gemini-web/gemini-3-flash",
            "messages": [{"role": "user", "content": "Gọi lại tiến trình cũ"}]
        }),
    );
    let (st_3, _, body_3) = doc_json(app_1.oneshot(req_3).await.expect("resp 3")).await;
    assert_eq!(st_3, StatusCode::OK);
    assert_eq!(
        body_3["choices"][0]["message"]["content"],
        json!("Xin chào Sau khi lỗi!")
    );
    assert_eq!(
        *app_ts_seen.lock().expect("lock"),
        vec!["ts-bind-truoc-loi-002".to_string()]
    );
    assert_eq!(
        *ps_ts_seen.lock().expect("lock"),
        vec!["ts-bind-truoc-loi-002".to_string()]
    );

    bg_srv.abort();
    ps_srv.abort();
}

#[tokio::test]
#[ignore = "chờ port tự đăng nhập lại (khoi_phuc.rs) lên nền BotGuard/luuquangvu; bản tham chiếu: nhánh w2a-tich-hop-3032-nen3032"]
async fn test_lam_moi_khong_doi_cookie_van_luu_moc_sau_khoi_dong() {
    let tmp = ThuMucTam::tao("moc_khong_doi_cookie");
    let (base_url, mock_srv) = chay_mock_gemini(MockGeminiState::default()).await;

    let cookie_goc = ghi_tep_cookie_0400(
        tmp.path(),
        "cookies.json",
        br#"["__Secure-1PSID=psid-moc-tinh-001; __Secure-1PSIDTS=ts-moc-tinh-001"]"#,
    );
    let cookie_str = cookie_goc.to_string_lossy().to_string();

    let ch_nen = cau_hinh_tu_map(
        tmp.path(),
        &[
            ("W2A_GEMINI_COOKIES_FILE", &cookie_str),
            ("W2A_GEMINI_BASE_URL", &base_url),
            ("WEB2API_GEMINI_LAM_MOI_GIAY", "1"),
        ],
    );
    let app_1 = app_thuc(ch_nen);

    let mut moc_truoc = Value::Null;
    for _ in 0_usize..200_usize {
        let (st, _, sk) = lay_suc_khoe(&app_1).await;
        if st == StatusCode::OK
            && sk["tai_khoan"][0]["lan_lam_moi_cuoi"].is_string()
            && sk["tai_khoan"][0]["dang_lam_moi"] == json!(false)
        {
            moc_truoc = sk["tai_khoan"][0]["lan_lam_moi_cuoi"].clone();
            break;
        }
        tokio::time::sleep(Duration::from_millis(25_u64)).await;
    }
    assert!(
        moc_truoc.is_string(),
        "làm mới thành công không trả Set-Cookie vẫn phải cập nhật mốc"
    );
    drop(app_1);

    let ben_path = tmp.path().join(REL_TEP_COOKIE_BEN);
    assert!(
        ben_path.exists(),
        "phải ghi cookies_ben.json kể cả khi làm mới không đổi cookie"
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = fs::symlink_metadata(&ben_path)
            .expect("metadata")
            .permissions()
            .mode()
            & 0o777_u32;
        assert_eq!(mode, 0o600_u32);
    }

    let ch_tinh = cau_hinh_tu_map(
        tmp.path(),
        &[
            ("W2A_GEMINI_COOKIES_FILE", &cookie_str),
            ("W2A_GEMINI_BASE_URL", &base_url),
            ("WEB2API_GEMINI_LAM_MOI_GIAY", "0"),
        ],
    );
    let app_2 = app_thuc(ch_tinh);

    let (st_h_2, _, h_2) = doc_json(
        app_2
            .clone()
            .oneshot(tao_req_get_auth("/health?chi_tiet=1", Some(KHOA_QT_GIA)))
            .await
            .expect("resp health"),
    )
    .await;
    assert_eq!(st_h_2, StatusCode::OK);
    assert_eq!(
        h_2["nha_cung_cap"]["gemini-web"]["tai_khoan"][0]["lan_lam_moi_cuoi"],
        moc_truoc,
        "/health?chi_tiet=1 phải giữ mốc làm mới sau khởi động lại"
    );

    let (st_sk_2, _, sk_2) = lay_suc_khoe(&app_2).await;
    assert_eq!(st_sk_2, StatusCode::OK);
    assert_eq!(
        sk_2["tai_khoan"][0]["lan_lam_moi_cuoi"],
        moc_truoc,
        "/api/modules/gemini-web/suc-khoe phải giữ mốc làm mới sau khởi động lại"
    );

    mock_srv.abort();
}
