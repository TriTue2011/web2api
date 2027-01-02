#![forbid(unsafe_code)]

use std::fs;
use std::net::{Ipv4Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use axum::Router;
use axum::body::{Body, to_bytes};
use axum::extract::ConnectInfo;
use axum::http::{HeaderMap, Request, StatusCode, header};
use may_chu::{AppState, cau_hinh::CauHinh, crypto::sha256_hex, tao_router};
use serde_json::{Value, json};
use tower::ServiceExt;

const KHOA_QT_GIA: &str = "AIzaSyKIEMNGHIEM-000000000000000000009";
const KHOA_API_GIA: &str = "AIzaSyTOT-mot-000000000000000000000001";
const KHOA_KHACH_GIA: &str = "AIzaSyTOT-hai-000000000000000000000002";
const KHOA_CHINH_HEX: &str = "000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f";
const MK_ADMIN: &str = "MatKhauAdminMau-2026";
const MK_TK_TEST: &str = "mat-khau-tk-test-123";
const TOTP_RFC_MAU: &str = "GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ";

fn goc_kho() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap()
}

static KHOA_TM: std::sync::Mutex<()> = std::sync::Mutex::new(());

struct ThuMucTam(PathBuf);

impl ThuMucTam {
    fn tao() -> Self {
        static DEM: AtomicU64 = AtomicU64::new(0);
        let _g = KHOA_TM.lock().unwrap_or_else(|e| e.into_inner());
        let so = DEM.fetch_add(1, Ordering::Relaxed);
        let p = goc_kho()
            .join(".pytest-tmp-rust-tk-luu")
            .join(format!("{}-{so}", std::process::id()));
        fs::create_dir_all(&p).unwrap();
        Self(p)
    }
}

impl Drop for ThuMucTam {
    fn drop(&mut self) {
        let _g = KHOA_TM.lock().unwrap_or_else(|e| e.into_inner());
        let _ = fs::remove_dir_all(&self.0);
        let _ = fs::remove_dir(goc_kho().join(".pytest-tmp-rust-tk-luu"));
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

fn ghi_khoa_khach(du_lieu: &Path) {
    let bam = sha256_hex(KHOA_KHACH_GIA.as_bytes());
    let noi_dung = json!({
        "khoa": [{
            "id": "kk_test_01",
            "nhan": "Khach test",
            "bat": true,
            "pham_vi": ["chat"],
            "bam": bam,
            "so_luot": 0
        }]
    });
    fs::write(
        du_lieu.join("khoa_khach.json"),
        serde_json::to_vec_pretty(&noi_dung).unwrap(),
    )
    .unwrap();
}

fn ghi_manifest_module(du_lieu: &Path, id: &str, nhom_id: &str, nhom_ten: &str) {
    let dir = du_lieu.join("modules").join(id);
    fs::create_dir_all(&dir).unwrap();
    let mf = json!({
        "id": id,
        "ten": format!("Module {id}"),
        "tien_to": id,
        "cung_cap": ["chat"],
        "nhom": {"id": nhom_id, "ten": nhom_ten},
        "loai_tai_khoan_ten": "Web Test"
    });
    fs::write(dir.join("manifest.json"), serde_json::to_vec_pretty(&mf).unwrap()).unwrap();
}

fn yeu_cau(phuong_thuc: &str, duong: &str) -> axum::http::request::Builder {
    Request::builder()
        .method(phuong_thuc)
        .uri(duong)
        .header(header::HOST, "testserver")
        .extension(ConnectInfo(SocketAddr::from((Ipv4Addr::LOCALHOST, 12345))))
}

fn yeu_cau_qt(phuong_thuc: &str, duong: &str) -> axum::http::request::Builder {
    yeu_cau(phuong_thuc, duong)
        .header(header::AUTHORIZATION, format!("Bearer {KHOA_QT_GIA}"))
}

async fn goi(
    app: &Router,
    yc: axum::http::request::Builder,
    than: Option<Value>,
) -> (StatusCode, HeaderMap, Value) {
    let request = match than {
        Some(v) => yc
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(v.to_string()))
            .unwrap(),
        None => yc.body(Body::empty()).unwrap(),
    };
    let r = app.clone().oneshot(request).await.unwrap();
    let (dau, than_resp) = r.into_parts();
    let bytes = to_bytes(than_resp, 1024 * 1024).await.unwrap();
    let json = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    (dau.status, dau.headers, json)
}

fn co_no_store(headers: &HeaderMap) -> bool {
    headers
        .get(header::CACHE_CONTROL)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|s| s.contains("no-store"))
}

const TAT_CA_16_TUYEN: &[(&str, &str)] = &[
    ("GET", "/api/tai-khoan/da-luu"),
    ("GET", "/api/tai-khoan/da-luu/tk-0000000000000000/chi-tiet"),
    ("POST", "/api/tai-khoan/da-luu/tk-0000000000000000/chi-tiet/lam-moi"),
    ("GET", "/api/tai-khoan/tong-quan"),
    ("GET", "/api/tai-khoan/nhom-loai"),
    ("GET", "/api/tai-khoan/bang-phan-loai"),
    ("GET", "/api/tai-khoan/duong-dung"),
    ("POST", "/api/tai-khoan/da-luu/tk-0000000000000000/lien-ket-codex"),
    ("POST", "/api/tai-khoan/da-luu/tk-0000000000000000/lien-ket-codex/hoan-tat"),
    ("POST", "/api/tai-khoan/da-luu/tk-0000000000000000/thu-lai-codex"),
    ("GET", "/api/tai-khoan/han-muc"),
    ("GET", "/api/tai-khoan/luong-dung"),
    ("POST", "/api/tai-khoan/da-luu"),
    ("DELETE", "/api/tai-khoan/da-luu/tk-0000000000000000"),
    ("POST", "/api/tai-khoan/da-luu/tk-0000000000000000/tam-dung"),
    ("POST", "/api/tai-khoan/bi-mat"),
];

const TUYEN_STEP_UP: &[(&str, &str)] = &[
    ("POST", "/api/tai-khoan/da-luu/tk-0000000000000000/chi-tiet/lam-moi"),
    ("POST", "/api/tai-khoan/da-luu/tk-0000000000000000/lien-ket-codex"),
    ("POST", "/api/tai-khoan/da-luu/tk-0000000000000000/lien-ket-codex/hoan-tat"),
    ("POST", "/api/tai-khoan/da-luu/tk-0000000000000000/thu-lai-codex"),
    ("POST", "/api/tai-khoan/da-luu"),
    ("DELETE", "/api/tai-khoan/da-luu/tk-0000000000000000"),
    ("POST", "/api/tai-khoan/da-luu/tk-0000000000000000/tam-dung"),
    ("POST", "/api/tai-khoan/bi-mat"),
];

#[tokio::test]
async fn tat_ca_16_tuyen_chan_chua_xac_thuc_va_khoa_khach() {
    let tam = ThuMucTam::tao();
    ghi_khoa_khach(&tam.0);
    let app = tao_app(&tam.0, &[("WEB2API_ADMIN_KEY", KHOA_QT_GIA)]);

    for &(pp, duong) in TAT_CA_16_TUYEN {
        let than = if pp == "POST" { Some(json!({})) } else { None };
        let (ma, dau, _) = goi(&app, yeu_cau(pp, duong), than.clone()).await;
        assert_eq!(ma, StatusCode::UNAUTHORIZED, "401 mong doi: {pp} {duong}");
        assert!(co_no_store(&dau), "no-store mong doi: {pp} {duong}");

        let yc_khach = yeu_cau(pp, duong)
            .header(header::AUTHORIZATION, format!("Bearer {KHOA_KHACH_GIA}"));
        let (ma_k, dau_k, _) = goi(&app, yc_khach, than).await;
        assert_eq!(ma_k, StatusCode::FORBIDDEN, "403 khach mong doi: {pp} {duong}");
        assert!(co_no_store(&dau_k), "no-store khach mong doi: {pp} {duong}");
    }
}

async fn luu_va_doc_lai(app: &Router, muc: Value) -> Vec<Value> {
    let duong = "/api/tai-khoan/da-luu";
    let buoc = if muc.get("id").is_some() {
        "cập nhật theo ID"
    } else if muc.get("bi_mat").is_some() || muc.get("mat_khau").is_some() {
        "lưu có bí mật"
    } else {
        "lưu không gửi bí mật"
    };
    let (ma_luu, _, phan_hoi) = goi(app, yeu_cau_qt("POST", duong), Some(muc)).await;
    assert_eq!(ma_luu, StatusCode::OK, "POST {buoc}: error.code={}", phan_hoi["error"]["code"].as_str().unwrap_or(""));
    let (ma_doc, _, than) = goi(app, yeu_cau_qt("GET", duong), None).await;
    assert_eq!(ma_doc, StatusCode::OK);
    than["tai_khoan"].as_array().unwrap().clone()
}

#[tokio::test]
async fn doi_khoa_khong_email_van_doc_duoc_ca_kho() {
    let tam = ThuMucTam::tao();
    let app = tao_app(&tam.0, &[("WEB2API_ADMIN_KEY", KHOA_QT_GIA)]);
    let ds = luu_va_doc_lai(&app, json!({
        "kieu_bi_mat": "khoa_api", "bi_mat": "khoa-gia-ban-dau", "nhan": "Đổi khoá"
    })).await;
    let id_cu = ds[0]["id"].as_str().unwrap();
    luu_va_doc_lai(&app, json!({
        "kieu_bi_mat": "khoa_api", "bi_mat": "khoa-gia-khac", "nhan": "Giữ nguyên"
    })).await;
    let sau = luu_va_doc_lai(&app, json!({
        "id": id_cu, "kieu_bi_mat": "khoa_api", "bi_mat": "khoa-gia-thay-the"
    })).await;
    assert_eq!(sau.len(), 2);
    assert!(sau.iter().all(|m| m["id"] != id_cu));
    assert!(sau.iter().any(|m| m["nhan"] == "Giữ nguyên"));
    let doi = sau.iter().find(|m| m["nhan"] == "Đổi khoá").unwrap();
    assert_eq!(doi["kieu_bi_mat"], "khoa_api");
    assert_eq!(doi["co_bi_mat"], true);
}

#[tokio::test]
async fn tu_choi_doi_khoa_khong_email_sang_mat_khau_va_giu_nguyen_kho() {
    let tam = ThuMucTam::tao();
    let app = tao_app(
        &tam.0,
        &[
            ("WEB2API_ADMIN_KEY", KHOA_QT_GIA),
            ("WEB2API_KHOA_CHINH", KHOA_CHINH_HEX),
        ],
    );
    let duong = "/api/tai-khoan/da-luu";
    let ds = luu_va_doc_lai(&app, json!({
        "kieu_bi_mat": "khoa_api", "bi_mat": "khoa-gia-ban-dau", "nhan": "Đổi khoá"
    })).await;
    let id = ds[0]["id"].as_str().unwrap();
    let truoc = luu_va_doc_lai(&app, json!({
        "kieu_bi_mat": "khoa_api", "bi_mat": "khoa-gia-khac", "nhan": "Giữ nguyên"
    })).await;
    assert_eq!(truoc.len(), 2);
    let tep = tam.0.join("bi_mat/_tai_khoan_da_luu.json");
    let kho_cu = fs::read(&tep).unwrap();
    let (ma, _, loi) = goi(
        &app,
        yeu_cau_qt("POST", duong),
        Some(json!({
            "id": id, "kieu_bi_mat": "mat_khau", "bi_mat": "mat-khau-mau"
        })),
    ).await;
    assert_eq!(ma, StatusCode::BAD_REQUEST);
    assert_eq!(loi["error"]["code"], "invalid_value");
    let (ma_doc, _, sau) = goi(&app, yeu_cau_qt("GET", duong), None).await;
    assert_eq!(ma_doc, StatusCode::OK);
    assert_eq!(sau["tai_khoan"].as_array().unwrap(), &truoc);
    assert_eq!(fs::read(&tep).unwrap(), kho_cu);
}

#[tokio::test]
async fn doi_nhom_phan_vung_roi_them_lai_nhom_cu_khong_mat_tai_khoan() {
    let tam = ThuMucTam::tao();
    ghi_manifest_module(&tam.0, "cua-a", "nhom-a", "Nhóm A");
    ghi_manifest_module(&tam.0, "cua-b", "nhom-b", "Nhóm B");
    ghi_manifest_module(&tam.0, "cua-c", "nhom-c", "Nhóm C");
    let app = tao_app(&tam.0, &[("WEB2API_ADMIN_KEY", KHOA_QT_GIA)]);
    let email = "phan-vung@example.invalid";
    luu_va_doc_lai(&app, json!({
        "email": email, "module_id": "cua-a", "nhan": "Bản A",
        "kieu_bi_mat": "khoa_api", "bi_mat": "khoa-gia-a"
    })).await;
    let ds = luu_va_doc_lai(&app, json!({
        "email": email, "module_id": "cua-b", "nhan": "Bản B",
        "kieu_bi_mat": "khoa_api", "bi_mat": "khoa-gia-b"
    })).await;
    assert_eq!(ds.len(), 2);
    let id_b = ds.iter().find(|m| m["nhom"] == "nhom-b").unwrap()["id"].as_str().unwrap();
    let bam_b = sha256_hex(format!("{email}\0nhom-b").as_bytes());
    assert_eq!(id_b, format!("tk-{}", &bam_b[..16]));
    let doi = luu_va_doc_lai(&app, json!({
        "id": id_b, "module_id": "cua-c", "nhan": "Bản C"
    })).await;
    assert_eq!(doi.len(), 2);
    let id_c = doi.iter().find(|m| m["nhom"] == "nhom-c").unwrap()["id"].as_str().unwrap();
    let bam_c = sha256_hex(format!("{email}\0nhom-c").as_bytes());
    assert_eq!(id_c, format!("tk-{}", &bam_c[..16]));
    assert_ne!(id_b, id_c);
    let sau = luu_va_doc_lai(&app, json!({
        "email": email, "module_id": "cua-b", "nhan": "Bản B mới",
        "kieu_bi_mat": "khoa_api", "bi_mat": "khoa-gia-b-moi"
    })).await;
    assert_eq!(sau.len(), 3);
    assert!(sau.iter().any(|m| m["nhom"] == "nhom-a" && m["nhan"] == "Bản A"));
    assert!(sau.iter().any(|m| m["id"] == id_b && m["nhom"] == "nhom-b" && m["nhan"] == "Bản B mới"));
    assert!(sau.iter().any(|m| m["id"] == id_c && m["nhom"] == "nhom-c" && m["nhan"] == "Bản C"));
}

#[tokio::test]
async fn phan_vung_lich_su_da_co_nha_cung_cap_khac_khong_bi_ghi_de() {
    let tam = ThuMucTam::tao();
    ghi_manifest_module(&tam.0, "cua-a", "nhom-a", "Nhóm A");
    ghi_manifest_module(&tam.0, "cua-b", "nhom-b", "Nhóm B");
    ghi_manifest_module(&tam.0, "cua-c", "nhom-c", "Nhóm C");
    let app = tao_app(&tam.0, &[("WEB2API_ADMIN_KEY", KHOA_QT_GIA)]);
    let email = "lich-su@example.invalid";
    for (module, khoa) in [("cua-a", "khoa-gia-a"), ("cua-b", "khoa-gia-b")] {
        luu_va_doc_lai(&app, json!({
            "email": email, "module_id": module, "kieu_bi_mat": "khoa_api", "bi_mat": khoa
        })).await;
    }
    let tep = tam.0.join("bi_mat/_tai_khoan_da_luu.json");
    let mut kho: Value = serde_json::from_slice(&fs::read(&tep).unwrap()).unwrap();
    let bam_b = sha256_hex(format!("{email}\0nhom-b").as_bytes());
    let id_b = format!("tk-{}", &bam_b[..16]);
    let cu = &mut kho[&id_b];
    assert_eq!(cu["id"], id_b);
    assert_eq!(cu["phan_vung"], "nhom-b");
    // Mã cũ đổi nhà cung cấp nhưng giữ nguyên ID và phân vùng.
    cu["nhom"] = json!("nhom-c");
    cu["module_id"] = json!("cua-c");
    let truoc = serde_json::to_vec(&kho).unwrap();
    fs::write(&tep, &truoc).unwrap();
    let duong = "/api/tai-khoan/da-luu";
    let (ma_doc, _, ds) = goi(&app, yeu_cau_qt("GET", duong), None).await;
    assert_eq!(ma_doc, StatusCode::OK);
    assert!(ds["tai_khoan"].as_array().unwrap().iter().any(|m| m["id"] == id_b && m["nhom"] == "nhom-c"));
    let (ma, _, loi) = goi(
        &app,
        yeu_cau_qt("POST", duong),
        Some(json!({
            "email": email, "module_id": "cua-b",
            "kieu_bi_mat": "khoa_api", "bi_mat": "khoa-gia-b-moi"
        })),
    ).await;
    assert_eq!(ma, StatusCode::BAD_REQUEST);
    assert_eq!(loi["error"]["code"], "invalid_value");
    assert_eq!(fs::read(&tep).unwrap(), truoc);
}

#[tokio::test]
async fn doi_nhan_nhom_cu_giu_loai_dich_va_trang_thai_duong() {
    let tam = ThuMucTam::tao();
    let bang: Value = serde_json::from_slice(
        &fs::read(goc_kho().join("du_lieu/phan_loai_ai.json")).unwrap(),
    ).unwrap();
    let (nhom_cu, nhom, loai, dich) = bang["nhom_cu_sang_nhom_ai"]
        .as_object().unwrap().iter()
        .find_map(|(cu, moi)| {
            let nhom = moi.as_str()?;
            bang["loai_theo_nhom"][nhom].as_array()?.iter().find_map(|l| {
                let loai = l.as_str()?;
                if bang["loai_theo_nhom"][cu.as_str()].as_array()
                    .is_some_and(|ds| ds.contains(l))
                {
                    return None;
                }
                let dich = bang["dich_dung"][nhom][loai].as_array()?.first()?.as_str()?;
                Some((cu.as_str(), nhom, loai, dich))
            })
        }).expect("Có nhóm cũ được ánh xạ sang nhóm có loại và đích");
    ghi_manifest_module(&tam.0, "cua-gia", nhom, "Nhóm giả");
    let app = tao_app(&tam.0, &[("WEB2API_ADMIN_KEY", KHOA_QT_GIA)]);
    let ds = luu_va_doc_lai(&app, json!({
        "module_id": "cua-gia", "kieu_bi_mat": "khoa_api", "bi_mat": "khoa-gia-nhom-cu",
        "loai_tai_khoan": loai, "dich_dung": dich, "dung_cho": [dich], "nhan": "Nhãn cũ"
    })).await;
    let id = ds[0]["id"].as_str().unwrap();
    let tep = tam.0.join("bi_mat/_tai_khoan_da_luu.json");
    let mut kho: Value = serde_json::from_slice(&fs::read(&tep).unwrap()).unwrap();
    kho[id]["nhom"] = json!(nhom_cu);
    kho[id]["trang_thai_duong"] = json!({
        (dich): {"trang_thai": "can_dang_nhap_lai", "moc_hoi_lai": 0}
    });
    fs::write(&tep, serde_json::to_vec(&kho).unwrap()).unwrap();
    let (ma, _, truoc) = goi(&app, yeu_cau_qt("GET", "/api/tai-khoan/da-luu"), None).await;
    assert_eq!(ma, StatusCode::OK);
    let cu = &truoc["tai_khoan"][0];
    assert_eq!(cu["loai_tai_khoan"], loai);
    assert_eq!(cu["dich_dung"], dich);
    assert_eq!(cu["dung_cho"], json!([dich]));
    assert_eq!(cu["trang_thai_duong"][dich]["trang_thai"], "can_dang_nhap_lai");
    let sau = luu_va_doc_lai(&app, json!({"id": id, "nhan": "Nhãn mới"})).await;
    assert_eq!(sau.len(), 1);
    assert_eq!(sau[0]["id"], id);
    assert_eq!(sau[0]["nhan"], "Nhãn mới");
    for truong in ["loai_tai_khoan", "dich_dung", "dung_cho", "trang_thai_duong"] {
        assert_eq!(sau[0][truong], cu[truong], "{truong}");
    }
}

#[tokio::test]
async fn ket_qua_hong_muc_khac_khong_bao_loi_tai_khoan_dang_co() {
    let tam = ThuMucTam::tao();
    let app = tao_app(&tam.0, &[("WEB2API_ADMIN_KEY", KHOA_QT_GIA)]);
    let ds = luu_va_doc_lai(&app, json!({
        "kieu_bi_mat": "khoa_api", "bi_mat": "khoa-gia-ket-qua", "nhan": "Kết quả"
    })).await;
    let id = ds[0]["id"].as_str().unwrap().to_owned();
    let tep = tam.0.join("bi_mat/_tai_khoan_da_luu_ket_qua_dang_nhap.json");
    // Mục sai kiểu của tài khoản khác không làm tài khoản này báo lỗi.
    let noi_dung = r#"{"tk-gia":false}"#;
    fs::write(&tep, noi_dung).unwrap();
    let (ma, _, than) = goi(&app, yeu_cau_qt("GET", "/api/tai-khoan/da-luu"), None).await;
    assert_eq!(ma, StatusCode::OK);
    assert_eq!(than["tai_khoan"][0]["dang_nhap"]["trang_thai"], "chua");
    assert_eq!(fs::read_to_string(&tep).unwrap(), noi_dung);
    // Mục sai kiểu của đúng tài khoản này thì báo lỗi, tệp không bị ghi đè.
    let noi_dung = json!({ id.clone(): false }).to_string();
    fs::write(&tep, &noi_dung).unwrap();
    let (ma, _, than) = goi(&app, yeu_cau_qt("GET", "/api/tai-khoan/da-luu"), None).await;
    assert_eq!(ma, StatusCode::OK);
    assert_eq!(than["tai_khoan"][0]["dang_nhap"]["trang_thai"], "loi");
    assert_eq!(than["tai_khoan"][0]["dang_nhap"]["ma_loi"], "khong_doc_duoc_ket_qua");
    assert_eq!(fs::read_to_string(&tep).unwrap(), noi_dung);
}

#[tokio::test]
async fn ket_qua_hong_theo_id_that_chi_bao_loi_muc_do() {
    let tam = ThuMucTam::tao();
    let app = tao_app(&tam.0, &[("WEB2API_ADMIN_KEY", KHOA_QT_GIA)]);
    // ID thật sinh từ bí mật, lấy từ POST rồi GET như người dùng đi.
    let ds = luu_va_doc_lai(&app, json!({
        "kieu_bi_mat": "khoa_api", "bi_mat": "khoa-gia-muc-hong", "nhan": "Mục hỏng"
    })).await;
    let id_hong = ds[0]["id"].as_str().unwrap().to_owned();
    // Tài khoản chỉ có khoá API, không email: không suy ra đăng nhập email.
    assert_ne!(ds[0]["cach_dang_nhap"], "email", "ca khoa-api-khong-email: {}", ds[0]);
    let ds = luu_va_doc_lai(&app, json!({
        "kieu_bi_mat": "khoa_api", "bi_mat": "khoa-gia-muc-tot", "nhan": "Mục tốt"
    })).await;
    let id_tot = ds.iter().find(|m| m["nhan"] == "Mục tốt").unwrap()["id"]
        .as_str().unwrap().to_owned();

    // Một mục hỏng (false) theo đúng ID thật, một mục hợp lệ trong cùng sổ.
    let tep = tam.0.join("bi_mat/_tai_khoan_da_luu_ket_qua_dang_nhap.json");
    fs::create_dir_all(tep.parent().unwrap()).unwrap();
    let noi_dung = json!({
        id_hong.clone(): false,
        id_tot.clone(): {"ket_qua": "thanh_cong", "luc": 1, "ma_loi": "", "co_phien": true}
    }).to_string();
    fs::write(&tep, &noi_dung).unwrap();

    let (ma, _, than) = goi(&app, yeu_cau_qt("GET", "/api/tai-khoan/da-luu"), None).await;
    assert_eq!(ma, StatusCode::OK, "ca muc-hong-theo-id-that");
    let ds = than["tai_khoan"].as_array().unwrap();
    let hong = ds.iter().find(|m| m["id"] == id_hong).unwrap();
    assert_eq!(hong["dang_nhap"]["trang_thai"], "loi", "ca muc-hong-theo-id-that: {hong}");
    assert_eq!(
        hong["dang_nhap"]["ma_loi"], "khong_doc_duoc_ket_qua",
        "ca muc-hong-theo-id-that: {hong}"
    );
    // Mục hợp lệ trong cùng sổ không bị biến thành lỗi theo mục hỏng.
    let tot = ds.iter().find(|m| m["id"] == id_tot).unwrap();
    assert_eq!(tot["dang_nhap"]["trang_thai"], "ok", "ca muc-tot-cung-so: {tot}");
    // Đọc sổ hỏng không ghi lại tệp.
    assert_eq!(fs::read_to_string(&tep).unwrap(), noi_dung, "ca tep-khong-bi-ghi-lai");
}

#[tokio::test]
async fn doi_khoa_trung_id_khong_ghi_de_tai_khoan_khac() {
    let tam = ThuMucTam::tao();
    let app = tao_app(&tam.0, &[("WEB2API_ADMIN_KEY", KHOA_QT_GIA)]);
    let ds = luu_va_doc_lai(&app, json!({
        "kieu_bi_mat": "khoa_api", "bi_mat": "khoa-gia-nguon", "nhan": "Nguồn"
    })).await;
    let id = ds[0]["id"].as_str().unwrap();
    let truoc = luu_va_doc_lai(&app, json!({
        "kieu_bi_mat": "khoa_api", "bi_mat": "khoa-gia-dich", "nhan": "Đích"
    })).await;
    let duong = "/api/tai-khoan/da-luu";
    let (ma, _, _) = goi(&app, yeu_cau_qt("POST", duong), Some(json!({
        "id": id, "kieu_bi_mat": "khoa_api", "bi_mat": "khoa-gia-dich"
    }))).await;
    assert!(ma.is_client_error());
    let (ma_doc, _, than) = goi(&app, yeu_cau_qt("GET", duong), None).await;
    assert_eq!(ma_doc, StatusCode::OK);
    let sau = than["tai_khoan"].as_array().unwrap();
    assert_eq!(sau.len(), 2);
    for cu in &truoc {
        assert!(sau.iter().any(|m| m["id"] == cu["id"] && m["nhan"] == cu["nhan"]));
    }
}

#[tokio::test]
async fn luu_theo_email_chi_doi_nhan_giu_kieu_khoa_api() {
    let tam = ThuMucTam::tao();
    ghi_manifest_module(&tam.0, "chatgpt-web", "chatgpt", "ChatGPT");
    let app = tao_app(&tam.0, &[
        ("WEB2API_ADMIN_KEY", KHOA_QT_GIA),
        ("WEB2API_KHOA_CHINH", KHOA_CHINH_HEX),
    ]);
    let truoc = luu_va_doc_lai(&app, json!({
        "email": "phan-vung@example.invalid", "module_id": "chatgpt-web",
        "kieu_bi_mat": "khoa_api", "bi_mat": "khoa-gia-doi-nhan", "nhan": "Nhãn cũ"
    })).await;
    // Lưu đơn lẻ không mật khẩu bị chặn từ trước; lưu nhiều dòng mới tới được chỗ kế thừa kiểu bí mật.
    let duong = "/api/tai-khoan/da-luu";
    let (ma, _, kq) = goi(&app, yeu_cau_qt("POST", duong), Some(json!({"tai_khoan": [{
        "email": "phan-vung@example.invalid", "module_id": "chatgpt-web", "nhan": "Nhãn mới"
    }]}))).await;
    assert_eq!((ma, &kq["loi"]), (StatusCode::OK, &json!([])));
    let (_, _, than) = goi(&app, yeu_cau_qt("GET", duong), None).await;
    let sau = than["tai_khoan"].as_array().unwrap();
    assert_eq!(sau.len(), 1);
    assert_eq!(sau[0]["id"], truoc[0]["id"]);
    assert_eq!(sau[0]["nhan"], "Nhãn mới");
    assert_eq!(sau[0]["kieu_bi_mat"], "khoa_api");
    assert_eq!(sau[0]["co_bi_mat"], true);
}

#[tokio::test]
async fn bo_nhan_thi_giu_gui_nhan_rong_thi_xoa() {
    let tam = ThuMucTam::tao();
    let app = tao_app(&tam.0, &[("WEB2API_ADMIN_KEY", KHOA_QT_GIA)]);
    let ds = luu_va_doc_lai(&app, json!({
        "kieu_bi_mat": "khoa_api", "bi_mat": "khoa-gia-giu-nhan", "nhan": "Nhãn thử"
    })).await;
    let id = ds[0]["id"].as_str().unwrap();
    let giu = luu_va_doc_lai(&app, json!({
        "id": id, "trang_thai": "tam_dung"
    })).await;
    assert_eq!(giu[0]["nhan"], "Nhãn thử");
    let xoa = luu_va_doc_lai(&app, json!({"id": id, "nhan": ""})).await;
    assert_eq!(xoa[0]["nhan"], "");
}

#[tokio::test]
async fn them_lai_cung_email_khong_id_tich_luy_dung_cho() {
    let tam = ThuMucTam::tao();
    ghi_manifest_module(&tam.0, "chatgpt-web", "chatgpt", "ChatGPT");
    let app = tao_app(
        &tam.0,
        &[
            ("WEB2API_ADMIN_KEY", KHOA_QT_GIA),
            ("WEB2API_KHOA_CHINH", KHOA_CHINH_HEX),
        ],
    );
    let truoc = luu_va_doc_lai(&app, json!({
        "email": "Alice@Example.COM",
        "mat_khau": MK_TK_TEST,
        "module_id": "chatgpt-web",
        "loai_tai_khoan": "web",
        "dich_dung": "codex",
        "dung_cho": ["codex"]
    })).await;
    assert_eq!(truoc.len(), 1);
    assert_eq!(truoc[0]["dung_cho"], json!(["codex"]));

    let sau = luu_va_doc_lai(&app, json!({
        "email": "Alice@Example.COM",
        "mat_khau": MK_TK_TEST,
        "module_id": "chatgpt-web",
        "loai_tai_khoan": "web",
        "dich_dung": "web",
        "dung_cho": ["web"]
    })).await;
    assert_eq!(sau.len(), 1);
    assert_eq!(sau[0]["id"], truoc[0]["id"]);
    assert_eq!(sau[0]["dich_dung"], "web");
    let ds = sau[0]["dung_cho"].as_array().unwrap();
    assert_eq!(ds.len(), 2);
    assert!(ds.contains(&json!("codex")));
    assert!(ds.contains(&json!("web")));
}

#[tokio::test]
async fn thay_dung_cho_bo_dich_phu_va_giu_dich_chinh() {
    let tam = ThuMucTam::tao();
    ghi_manifest_module(&tam.0, "chatgpt-web", "chatgpt", "ChatGPT");
    let app = tao_app(&tam.0, &[
        ("WEB2API_ADMIN_KEY", KHOA_QT_GIA),
        ("WEB2API_KHOA_CHINH", KHOA_CHINH_HEX),
    ]);
    let truoc = luu_va_doc_lai(&app, json!({
        "email": "one@example.com", "mat_khau": MK_TK_TEST,
        "module_id": "chatgpt-web", "loai_tai_khoan": "web",
        "dich_dung": "web", "dung_cho": ["web", "codex"]
    })).await;
    let id = truoc[0]["id"].as_str().unwrap();
    let dich = truoc[0]["dung_cho"].as_array().unwrap();
    assert_eq!(dich.len(), 2);
    assert!(dich.iter().any(|d| d == "codex"));
    let sau = luu_va_doc_lai(&app, json!({
        "id": id, "dung_cho": ["web"]
    })).await;
    assert_eq!(sau[0]["dung_cho"], json!(["web"]));
    let rong = luu_va_doc_lai(&app, json!({
        "id": id, "dung_cho": []
    })).await;
    assert_eq!(rong[0]["dich_dung"], "web");
    assert_eq!(rong[0]["dung_cho"], json!(["web"]));
}

#[tokio::test]
async fn doi_phan_vung_roi_them_lai_khong_ghi_de() {
    let tam = ThuMucTam::tao();
    for (ma, nhom) in [("mo-dun-a", "nhom-a"), ("mo-dun-b", "nhom-b"), ("mo-dun-c", "nhom-c")] {
        ghi_manifest_module(&tam.0, ma, nhom, nhom);
    }
    let app = tao_app(&tam.0, &[
        ("WEB2API_ADMIN_KEY", KHOA_QT_GIA),
        ("WEB2API_KHOA_CHINH", KHOA_CHINH_HEX),
    ]);
    let tao = |module: &str, nhan: &str| json!({
        "email": "phan-vung@example.invalid",
        "module_id": module,
        "nhan": nhan,
        "mat_khau": MK_TK_TEST
    });
    luu_va_doc_lai(&app, tao("mo-dun-a", "Nhóm A")).await;
    let ds = luu_va_doc_lai(&app, tao("mo-dun-b", "Nhóm B")).await;
    let b = ds.iter().find(|m| m["nhan"] == "Nhóm B").unwrap();
    let id_b = b["id"].as_str().unwrap();
    let doi = luu_va_doc_lai(&app, json!({
        "id": id_b, "module_id": "mo-dun-c", "nhan": "Nhóm C"
    })).await;
    let c = doi.iter().find(|m| m["nhan"] == "Nhóm C").unwrap();
    assert_ne!(c["id"], id_b);
    let sau = luu_va_doc_lai(&app, tao("mo-dun-b", "Nhóm B mới")).await;
    assert_eq!(sau.len(), 3);
    assert!(sau.iter().any(|m| m["id"] == c["id"] && m["nhan"] == "Nhóm C"));
    assert!(sau.iter().any(|m| m["id"] == id_b && m["nhan"] == "Nhóm B mới"));
}

#[tokio::test]
async fn khong_gui_nhan_thi_giu_gui_rong_thi_xoa() {
    let tam = ThuMucTam::tao();
    let app = tao_app(&tam.0, &[("WEB2API_ADMIN_KEY", KHOA_QT_GIA)]);
    let ds = luu_va_doc_lai(&app, json!({
        "kieu_bi_mat": "khoa_api", "bi_mat": "khoa-gia-giu-nhan", "nhan": "Nhãn cũ"
    })).await;
    let id = ds[0]["id"].as_str().unwrap();
    let giu = luu_va_doc_lai(&app, json!({"id": id, "trang_thai": "tam_dung"})).await;
    assert_eq!(giu[0]["nhan"], "Nhãn cũ");
    let xoa = luu_va_doc_lai(&app, json!({"id": id, "nhan": ""})).await;
    assert_eq!(xoa[0]["nhan"], "");
}

#[tokio::test]
async fn ket_qua_dang_nhap_hong_khac_chua_co_tep() {
    let tam = ThuMucTam::tao();
    let app = tao_app(&tam.0, &[("WEB2API_ADMIN_KEY", KHOA_QT_GIA)]);
    let ds = luu_va_doc_lai(&app, json!({
        "kieu_bi_mat": "khoa_api", "bi_mat": "khoa-gia-so-dang-nhap"
    })).await;
    assert_eq!(ds[0]["dang_nhap"]["trang_thai"], "chua");
    let tep = tam.0.join("bi_mat/_tai_khoan_da_luu_ket_qua_dang_nhap.json");
    for noi_dung in ["{", "[]"] {
        fs::write(&tep, noi_dung).unwrap();
        let (ma, _, than) = goi(
            &app,
            yeu_cau_qt("GET", "/api/tai-khoan/da-luu"),
            None,
        ).await;
        assert_eq!(ma, StatusCode::OK);
        let kq = &than["tai_khoan"][0]["dang_nhap"];
        assert_eq!(kq["trang_thai"], "loi");
        assert_eq!(kq["ma_loi"], "khong_doc_duoc_ket_qua");
        assert_eq!(fs::read_to_string(&tep).unwrap(), noi_dung);
    }

    let noi_dung = r#"{"tk-gia":false}"#;
    fs::write(&tep, noi_dung).unwrap();
    let (ma, _, than) = goi(&app, yeu_cau_qt("GET", "/api/tai-khoan/da-luu"), None).await;
    assert_eq!(ma, StatusCode::OK);
    assert_eq!(than["tai_khoan"][0]["dang_nhap"]["trang_thai"], "chua");
    assert_eq!(fs::read_to_string(&tep).unwrap(), noi_dung);

    let id = ds[0]["id"].as_str().unwrap();
    let noi_dung = json!({(id): false}).to_string();
    fs::write(&tep, &noi_dung).unwrap();
    let (ma, _, than) = goi(&app, yeu_cau_qt("GET", "/api/tai-khoan/da-luu"), None).await;
    assert_eq!(ma, StatusCode::OK);
    let kq = &than["tai_khoan"][0]["dang_nhap"];
    assert_eq!(kq["trang_thai"], "loi");
    assert_eq!(kq["ma_loi"], "khong_doc_duoc_ket_qua");
    assert_eq!(fs::read_to_string(&tep).unwrap(), noi_dung);
}

#[tokio::test]
async fn tam_tuyen_nhay_cam_yeu_cau_step_up_cho_phien_web() {
    let tam = ThuMucTam::tao();
    let app = tao_app(
        &tam.0,
        &[
            ("WEB2API_ADMIN_KEY", KHOA_QT_GIA),
            ("WEB2API_KHOA_CHINH", KHOA_CHINH_HEX),
        ],
    );

    let (ma_tl, dau_tl, than_tl) = goi(
        &app,
        yeu_cau("POST", "/api/thiet-lap"),
        Some(json!({
            "ma_thiet_lap": KHOA_QT_GIA,
            "ten_dang_nhap": "admin-mau",
            "mat_khau": MK_ADMIN
        })),
    )
    .await;
    assert_eq!(ma_tl, StatusCode::OK);
    let cookie = dau_tl
        .get(header::SET_COOKIE)
        .unwrap()
        .to_str()
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_owned();
    let csrf = than_tl["csrf"].as_str().unwrap().to_owned();

    for &(pp, duong) in TUYEN_STEP_UP {
        let than = if pp == "POST" { Some(json!({})) } else { None };
        let yc = yeu_cau(pp, duong)
            .header(header::COOKIE, &cookie)
            .header("x-csrf-token", &csrf);
        let (ma, dau, body) = goi(&app, yc, than).await;
        assert_eq!(ma, StatusCode::FORBIDDEN, "step-up mong doi: {pp} {duong}");
        assert_eq!(body["error"]["code"], "step_up_required", "{pp} {duong}");
        assert!(co_no_store(&dau));
    }
}

#[tokio::test]
async fn ma_hoa_bat_buoc_w2a1_va_ngoai_le_khoa_api() {
    let tam = ThuMucTam::tao();
    let app_khong_khoa = tao_app(&tam.0, &[("WEB2API_ADMIN_KEY", KHOA_QT_GIA)]);

    // Mật khẩu không có khoá chính → 503 thieu_khoa_chinh.
    let (ma, dau, body) = goi(
        &app_khong_khoa,
        yeu_cau_qt("POST", "/api/tai-khoan/da-luu"),
        Some(json!({
            "email": "user1@example.com",
            "mat_khau": MK_TK_TEST
        })),
    )
    .await;
    assert_eq!(ma, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(body["error"]["code"], "thieu_khoa_chinh");
    assert!(co_no_store(&dau));

    // Khoá API đơn lẻ không có khoá chính → vẫn lưu được bản rõ.
    let (ma_api, _, body_api) = goi(
        &app_khong_khoa,
        yeu_cau_qt("POST", "/api/tai-khoan/da-luu"),
        Some(json!({
            "kieu_bi_mat": "khoa_api",
            "bi_mat": KHOA_API_GIA,
            "nhan": "Khoa API mau"
        })),
    )
    .await;
    assert_eq!(ma_api, StatusCode::OK);
    assert_eq!(body_api["tai_khoan"]["kieu_bi_mat"], "khoa_api");
    assert_eq!(body_api["tai_khoan"]["co_bi_mat"], true);
    assert_eq!(body_api["tai_khoan"]["co_mat_khau"], false);

    // Có khoá chính → lưu mật khẩu và xác minh tệp trên đĩa mang tiền tố W2A1.
    let tam_ma = ThuMucTam::tao();
    let app_co_khoa = tao_app(
        &tam_ma.0,
        &[
            ("WEB2API_ADMIN_KEY", KHOA_QT_GIA),
            ("WEB2API_KHOA_CHINH", KHOA_CHINH_HEX),
        ],
    );
    let (ma_ok, _, body_ok) = goi(
        &app_co_khoa,
        yeu_cau_qt("POST", "/api/tai-khoan/da-luu"),
        Some(json!({
            "email": "user2@example.com",
            "mat_khau": MK_TK_TEST,
            "totp_secret": TOTP_RFC_MAU
        })),
    )
    .await;
    assert_eq!(ma_ok, StatusCode::OK);
    assert_eq!(body_ok["tai_khoan"]["co_mat_khau"], true);
    assert_eq!(body_ok["tai_khoan"]["co_totp"], true);
    let raw = fs::read(tam_ma.0.join("bi_mat/_tai_khoan_da_luu.json")).unwrap();
    assert!(raw.starts_with(b"W2A1"), "tep phai ma hoa W2A1");
}

#[tokio::test]
async fn crud_luu_don_va_hang_loat_escape_html_email_che_bi_mat_otp_va_xoa() {
    let tam = ThuMucTam::tao();
    ghi_khoa_khach(&tam.0);
    ghi_manifest_module(&tam.0, "chatgpt-web", "chatgpt", "ChatGPT");
    let app = tao_app(
        &tam.0,
        &[
            ("WEB2API_ADMIN_KEY", KHOA_QT_GIA),
            ("WEB2API_KHOA_CHINH", KHOA_CHINH_HEX),
        ],
    );

    // Lưu đơn kèm XSS trong nhãn + TOTP hợp lệ + phân loại.
    let (ma, dau, body) = goi(
        &app,
        yeu_cau_qt("POST", "/api/tai-khoan/da-luu"),
        Some(json!({
            "email": "Alice@Example.COM",
            "mat_khau": MK_TK_TEST,
            "totp_secret": TOTP_RFC_MAU,
            "nhan": "<script>x&y</script>",
            "module_id": "chatgpt-web",
            "loai_tai_khoan": "web",
            "dich_dung": "web",
            "bac_goi": "plus"
        })),
    )
    .await;
    assert_eq!(ma, StatusCode::OK);
    assert!(co_no_store(&dau));
    let id = body["tai_khoan"]["id"].as_str().unwrap().to_owned();
    assert_eq!(body["tai_khoan"]["email_che"], "…***@example.com");
    assert_eq!(body["tai_khoan"]["nhan"], "&lt;script&gt;x&amp;y&lt;/script&gt;");
    assert!(body["tai_khoan"].get("email").is_none());
    assert!(body["tai_khoan"].get("mat_khau").is_none());
    assert!(body["tai_khoan"].get("totp_secret").is_none());

    // Liệt kê mặc định (che email) và ?hien_email=true.
    let (_, _, ds_che) = goi(&app, yeu_cau_qt("GET", "/api/tai-khoan/da-luu"), None).await;
    assert_eq!(ds_che["tai_khoan"].as_array().unwrap().len(), 1);
    assert!(ds_che["tai_khoan"][0].get("email").is_none());

    let (_, _, ds_ro) = goi(
        &app,
        yeu_cau_qt("GET", "/api/tai-khoan/da-luu?hien_email=true&nhom=chatgpt"),
        None,
    )
    .await;
    assert_eq!(ds_ro["tai_khoan"][0]["email"], "alice@example.com");
    assert_eq!(ds_ro["can_xu_ly"], 0);

    // Module chưa cài → 404 module_chua_cai.
    let (ma_mod, _, body_mod) = goi(
        &app,
        yeu_cau_qt("POST", "/api/tai-khoan/da-luu"),
        Some(json!({
            "email": "bob@example.com",
            "mat_khau": MK_TK_TEST,
            "module_id": "khong-ton-tai"
        })),
    )
    .await;
    assert_eq!(ma_mod, StatusCode::NOT_FOUND);
    assert_eq!(body_mod["error"]["code"], "module_chua_cai");

    // Lưu hàng loạt (1 lỗi email, 1 lỗi OTP 6 số, 1 thành công).
    let (ma_lo, _, body_lo) = goi(
        &app,
        yeu_cau_qt("POST", "/api/tai-khoan/da-luu"),
        Some(json!({
            "tai_khoan": [
                {"email": "email-sai", "mat_khau": MK_TK_TEST},
                {"email": "otp@example.com", "mat_khau": MK_TK_TEST, "totp_secret": "123456"},
                {"email": "good@example.com", "mat_khau": MK_TK_TEST, "nhan": "Tot"}
            ]
        })),
    )
    .await;
    assert_eq!(ma_lo, StatusCode::OK);
    assert_eq!(body_lo["luu"].as_array().unwrap().len(), 1);
    assert_eq!(body_lo["loi"].as_array().unwrap().len(), 2);
    assert_eq!(body_lo["loi"][0]["dong"], 1);
    assert_eq!(body_lo["loi"][0]["ma"], "invalid_email");
    assert_eq!(body_lo["loi"][1]["dong"], 2);
    assert_eq!(body_lo["loi"][1]["ma"], "invalid_value");

    // Lấy bí mật và mã OTP.
    let (ma_bm, dau_bm, body_bm) = goi(
        &app,
        yeu_cau_qt("POST", "/api/tai-khoan/bi-mat"),
        Some(json!({"id": id, "hanh_dong": "bi_mat"})),
    )
    .await;
    assert_eq!(ma_bm, StatusCode::OK);
    assert!(co_no_store(&dau_bm));
    assert_eq!(body_bm["kieu"], "mat_khau");
    assert_eq!(body_bm["bi_mat"], MK_TK_TEST);

    let (ma_otp, dau_otp, body_otp) = goi(
        &app,
        yeu_cau_qt("POST", "/api/tai-khoan/bi-mat"),
        Some(json!({"id": id, "hanh_dong": "otp"})),
    )
    .await;
    assert_eq!(ma_otp, StatusCode::OK);
    assert!(co_no_store(&dau_otp));
    let ma_6 = body_otp["ma"].as_str().unwrap();
    assert_eq!(ma_6.len(), 6);
    assert!(ma_6.bytes().all(|b| b.is_ascii_digit()));
    let con_lai = body_otp["con_lai_giay"].as_i64().unwrap();
    assert!((1..=30).contains(&con_lai));
    assert!(body_otp.get("totp_secret").is_none());

    // Tài khoản không có TOTP → 400 khong_co_totp.
    let id_good = body_lo["luu"][0]["id"].as_str().unwrap();
    let (ma_no_totp, _, body_no_totp) = goi(
        &app,
        yeu_cau_qt("POST", "/api/tai-khoan/bi-mat"),
        Some(json!({"id": id_good, "hanh_dong": "otp"})),
    )
    .await;
    assert_eq!(ma_no_totp, StatusCode::BAD_REQUEST);
    assert_eq!(body_no_totp["error"]["code"], "khong_co_totp");

    // Tạm dừng: sai kiểu → 400; true/false → 200.
    let (ma_td_sai, _, _) = goi(
        &app,
        yeu_cau_qt("POST", &format!("/api/tai-khoan/da-luu/{id}/tam-dung")),
        Some(json!({"tam_dung": "true"})),
    )
    .await;
    assert_eq!(ma_td_sai, StatusCode::BAD_REQUEST);

    let (ma_td, _, body_td) = goi(
        &app,
        yeu_cau_qt("POST", &format!("/api/tai-khoan/da-luu/{id}/tam-dung")),
        Some(json!({"tam_dung": true})),
    )
    .await;
    assert_eq!(ma_td, StatusCode::OK);
    assert_eq!(body_td["tai_khoan"]["trang_thai"], "tam_dung");

    let duong_td = format!("/api/tai-khoan/da-luu/{id}/tam-dung");
    let yc_khach = yeu_cau("POST", &duong_td)
        .header(header::AUTHORIZATION, format!("Bearer {KHOA_KHACH_GIA}"));
    let tep_kho = tam.0.join("bi_mat/_tai_khoan_da_luu.json");
    let truoc = fs::read(&tep_kho).unwrap();
    let (ma_khach, _, _) = goi(&app, yc_khach, Some(json!({"tam_dung": false}))).await;
    assert_eq!(ma_khach, StatusCode::FORBIDDEN);
    assert_eq!(fs::read(&tep_kho).unwrap(), truoc);

    let app = tao_app(
        &tam.0,
        &[
            ("WEB2API_ADMIN_KEY", KHOA_QT_GIA),
            ("WEB2API_KHOA_CHINH", KHOA_CHINH_HEX),
        ],
    );
    assert_eq!(fs::read(&tep_kho).unwrap(), truoc);
    let (ma_bat, _, body_bat) = goi(
        &app,
        yeu_cau_qt("POST", &duong_td),
        Some(json!({"tam_dung": false})),
    )
    .await;
    assert_eq!(ma_bat, StatusCode::OK);
    assert_ne!(body_bat["tai_khoan"]["trang_thai"], "tam_dung");
    let (ma_dung, _, body_dung) = goi(
        &app,
        yeu_cau_qt("POST", &duong_td),
        Some(json!({"tam_dung": true})),
    )
    .await;
    assert_eq!(ma_dung, StatusCode::OK);
    assert_eq!(body_dung["tai_khoan"]["trang_thai"], "tam_dung");

    // Xoá → da_xoa: true; xoá lại → 404.
    let (ma_xoa, _, body_xoa) = goi(
        &app,
        yeu_cau_qt("DELETE", &format!("/api/tai-khoan/da-luu/{id}")),
        None,
    )
    .await;
    assert_eq!(ma_xoa, StatusCode::OK);
    assert_eq!(body_xoa["da_xoa"], true);

    let (ma_xoa2, _, body_xoa2) = goi(
        &app,
        yeu_cau_qt("DELETE", &format!("/api/tai-khoan/da-luu/{id}")),
        None,
    )
    .await;
    assert_eq!(ma_xoa2, StatusCode::NOT_FOUND);
    assert_eq!(body_xoa2["error"]["code"], "khong_tim_thay");
}

#[tokio::test]
async fn chi_tiet_doc_dung_manifest_va_chan_hoi_khi_tam_dung() {
    let tam = ThuMucTam::tao();
    ghi_manifest_module(&tam.0, "cua-a", "nhom-gia", "Nhóm giả");
    ghi_manifest_module(&tam.0, "cua-b", "nhom-gia", "Nhóm giả");
    let tep = tam.0.join("modules/cua-a/manifest.json");
    let mut mf: Value = serde_json::from_slice(&fs::read(&tep).unwrap()).unwrap();
    mf["han_muc_chung"] = json!([{
        "voi": "cua-b",
        "khi": "goi_tra_phi",
        "ghi_chu": "Gói trả phí: dùng chung một quỹ tuần với cửa B.",
        "nguon": "https://example.invalid/han-muc"
    }]);
    fs::write(&tep, serde_json::to_vec(&mf).unwrap()).unwrap();
    let app = tao_app(
        &tam.0,
        &[
            ("WEB2API_ADMIN_KEY", KHOA_QT_GIA),
            ("WEB2API_KHOA_CHINH", KHOA_CHINH_HEX),
        ],
    );
    let (ma, _, luu) = goi(
        &app,
        yeu_cau_qt("POST", "/api/tai-khoan/da-luu"),
        Some(json!({
            "module_id": "cua-a",
            "kieu_bi_mat": "khoa_api",
            "bi_mat": KHOA_API_GIA,
            "bac_goi": "plus",
            "trang_thai": "tam_dung"
        })),
    ).await;
    assert_eq!(ma, StatusCode::OK);
    let id = luu["tai_khoan"]["id"].as_str().unwrap();
    let duong = format!("/api/tai-khoan/da-luu/{id}/chi-tiet");
    let (ma_ct, _, ct) = goi(&app, yeu_cau_qt("GET", &duong), None).await;
    assert_eq!(ma_ct, StatusCode::OK);
    assert_eq!(ct["dung_chung"], json!([{
        "voi": "cua-b",
        "khi": "goi_tra_phi",
        "ghi_chu": "Gói trả phí: dùng chung một quỹ tuần với cửa B.",
        "nguon": "https://example.invalid/han-muc",
        "ap_dung": true
    }]));
    assert_eq!(ct["han_muc"]["nguon"], "khong_biet");
    assert_eq!(ct["han_muc"]["muc"], json!([]));
    let (ma_lm, _, lm) = goi(
        &app,
        yeu_cau_qt("POST", &format!("{duong}/lam-moi")),
        Some(json!({})),
    ).await;
    assert_eq!(ma_lm, StatusCode::FORBIDDEN);
    assert_eq!(lm["error"]["code"], "tam_dung");
}

#[tokio::test]
async fn phan_loai_nhom_loai_duong_dung_tong_quan_han_muc_luong_dung_va_codex() {
    let tam = ThuMucTam::tao();
    ghi_manifest_module(&tam.0, "chatgpt-web", "chatgpt", "ChatGPT");
    ghi_manifest_module(&tam.0, "nhom-moi-mod", "nha-moi", "Nhà Mới");
    let app = tao_app(
        &tam.0,
        &[
            ("WEB2API_ADMIN_KEY", KHOA_QT_GIA),
            ("WEB2API_KHOA_CHINH", KHOA_CHINH_HEX),
        ],
    );

    // bang-phan-loai đủ 10 khoá và gộp nhóm từ manifest.
    let (ma_bpl, dau_bpl, bpl) = goi(
        &app,
        yeu_cau_qt("GET", "/api/tai-khoan/bang-phan-loai"),
        None,
    )
    .await;
    assert_eq!(ma_bpl, StatusCode::OK);
    assert!(co_no_store(&dau_bpl));
    for k in [
        "nhom",
        "loai_theo_nhom",
        "dich_dung_theo_nhom_loai",
        "ten_nhom",
        "ten_loai",
        "ten_dich_dung",
        "dang_nhap_bang",
        "kieu_bi_mat",
        "ten_kieu_bi_mat",
        "ten_trang_thai_duong",
    ] {
        assert!(bpl.get(k).is_some(), "thieu khoa {k}");
    }
    assert!(bpl["dich_dung_theo_nhom_loai"].get("chatgpt|web").is_some());
    assert!(
        bpl["nhom"]
            .as_array()
            .unwrap()
            .iter()
            .any(|x| x == "nha-moi")
    );

    // Tạo 1 tài khoản web và 1 tài khoản codex.
    let (_, _, r1) = goi(
        &app,
        yeu_cau_qt("POST", "/api/tai-khoan/da-luu"),
        Some(json!({
            "email": "one@example.com",
            "mat_khau": MK_TK_TEST,
            "module_id": "chatgpt-web",
            "loai_tai_khoan": "web",
            "dich_dung": "web"
        })),
    )
    .await;
    let id1 = r1["tai_khoan"]["id"].as_str().unwrap().to_owned();

    // Ghi sổ lượng dùng thụ động.
    let hom_nay = may_chu::thoi_gian::format_iso_utc(may_chu::thoi_gian::unix_now_secs())
        [..10]
        .to_owned();
    let mut ngay_map = serde_json::Map::new();
    ngay_map.insert(
        hom_nay.clone(),
        json!({
            "luot": 5,
            "token_vao": 100,
            "token_ra": 50,
            "loi_han_muc": 0,
            "loi_het_phien": 0,
            "loi_khac": 1
        }),
    );
    let mut tk_map = serde_json::Map::new();
    tk_map.insert(
        id1.clone(),
        json!({
            "ngay": serde_json::Value::Object(ngay_map),
            "thay_lan_cuoi": 1_700_000_000,
            "het_han_muc_den": 0,
            "han_muc": {"con_lai": 95, "luc_doc": 1_700_000_000}
        }),
    );
    let so = json!({ "tai_khoan": serde_json::Value::Object(tk_map) });
    fs::write(
        tam.0.join("luong_dung_tai_khoan.json"),
        serde_json::to_vec_pretty(&so).unwrap(),
    )
    .unwrap();

    // nhom-loai, duong-dung, tong-quan, han-muc.
    let (ma_nl, _, nl) = goi(&app, yeu_cau_qt("GET", "/api/tai-khoan/nhom-loai"), None).await;
    assert_eq!(ma_nl, StatusCode::OK);
    assert_eq!(nl["nhom_loai"]["chatgpt"]["web"]["dang_dung"], id1);

    let (ma_dd, _, dd) = goi(&app, yeu_cau_qt("GET", "/api/tai-khoan/duong-dung"), None).await;
    assert_eq!(ma_dd, StatusCode::OK);
    assert_eq!(dd["tai_khoan"][0]["dang_dung_duong"], "web");

    let (ma_tq, _, tq) = goi(
        &app,
        yeu_cau_qt("GET", "/api/tai-khoan/tong-quan?nha=chatgpt&duong=web"),
        None,
    )
    .await;
    assert_eq!(ma_tq, StatusCode::OK);
    assert_eq!(tq["tong"], 1);
    assert_eq!(tq["chua_biet"], 1);
    assert_eq!(tq["co_so_lieu_han_muc"], false);

    let (ma_hm, _, hm) = goi(&app, yeu_cau_qt("GET", "/api/tai-khoan/han-muc"), None).await;
    assert_eq!(ma_hm, StatusCode::OK);
    assert_eq!(hm["tai_khoan"][0]["han_muc"]["con_lai"], 95);

    // luong-dung chế độ A và chế độ B + kiểm lỗi.
    let (ma_ld_a, _, ld_a) = goi(&app, yeu_cau_qt("GET", "/api/tai-khoan/luong-dung"), None).await;
    assert_eq!(ma_ld_a, StatusCode::OK);
    assert_eq!(ld_a["tong_hang"], 1);
    assert_eq!(ld_a["tai_khoan"][0]["hom_nay"], 5);

    let (ma_ld_b, _, ld_b) = goi(
        &app,
        yeu_cau_qt(
            "GET",
            &format!("/api/tai-khoan/luong-dung?tai_khoan_id={id1}&tu_ngay={hom_nay}&den_ngay={hom_nay}"),
        ),
        None,
    )
    .await;
    assert_eq!(ma_ld_b, StatusCode::OK);
    assert_eq!(ld_b["tong"]["luot"], 5);

    let (ma_ld_bad, _, _) = goi(
        &app,
        yeu_cau_qt("GET", "/api/tai-khoan/luong-dung?trang=0"),
        None,
    )
    .await;
    assert_eq!(ma_ld_bad, StatusCode::BAD_REQUEST);

    let (ma_ld_404, _, _) = goi(
        &app,
        yeu_cau_qt("GET", "/api/tai-khoan/luong-dung?tai_khoan_id=tk-khong-co"),
        None,
    )
    .await;
    assert_eq!(ma_ld_404, StatusCode::NOT_FOUND);

    // Nhà không hỗ trợ hỏi lại không giữ mốc giãn cách.
    let (ma_ct, _, ct) = goi(
        &app,
        yeu_cau_qt("GET", &format!("/api/tai-khoan/da-luu/{id1}/chi-tiet")),
        None,
    )
    .await;
    assert_eq!(ma_ct, StatusCode::OK);
    assert_eq!(ct["han_muc"]["nguon"], "tieu_de");
    assert_eq!(ct["dung"]["hom_nay"], 5);

    let (ma_lm1, _, lm1) = goi(
        &app,
        yeu_cau_qt("POST", &format!("/api/tai-khoan/da-luu/{id1}/chi-tiet/lam-moi")),
        Some(json!({})),
    )
    .await;
    assert_eq!(ma_lm1, StatusCode::CONFLICT);
    assert_eq!(lm1["error"]["code"], "khong_ho_tro_hoi");
    assert_eq!(ct["han_muc"]["hoi_duoc"], false);
    assert_eq!(ct["han_muc"].get("lien_ket"), Some(&Value::Null));
    assert_eq!(ct["han_muc"]["muc"], json!([]));
    assert_eq!(ct["dung_chung"], json!([]));

    let (ma_lm2, _, lm2) = goi(
        &app,
        yeu_cau_qt("POST", &format!("/api/tai-khoan/da-luu/{id1}/chi-tiet/lam-moi")),
        Some(json!({})),
    )
    .await;
    assert_eq!(ma_lm2, StatusCode::CONFLICT);
    assert_eq!(lm2["error"]["code"], "khong_ho_tro_hoi");
    assert!(lm2.get("cho_lai_sau_giay").is_none());

    // Codex routes.
    let (ma_cx1, _, cx1) = goi(
        &app,
        yeu_cau_qt("POST", &format!("/api/tai-khoan/da-luu/{id1}/lien-ket-codex")),
        Some(json!({})),
    )
    .await;
    assert_eq!(ma_cx1, StatusCode::CONFLICT);
    assert_eq!(cx1["error"]["code"], "thieu_module");

    let (ma_cx_bad, _, _) = goi(
        &app,
        yeu_cau_qt("POST", &format!("/api/tai-khoan/da-luu/{id1}/lien-ket-codex/hoan-tat")),
        Some(json!({"url_callback": 123})),
    )
    .await;
    assert_eq!(ma_cx_bad, StatusCode::BAD_REQUEST);

    let (ma_cx2, _, cx2) = goi(
        &app,
        yeu_cau_qt("POST", &format!("/api/tai-khoan/da-luu/{id1}/lien-ket-codex/hoan-tat")),
        Some(json!({"url_callback": "https://example.com/cb"})),
    )
    .await;
    assert_eq!(ma_cx2, StatusCode::CONFLICT);
    assert_eq!(cx2["error"]["code"], "thieu_module");

    let (ma_cx3, _, cx3) = goi(
        &app,
        yeu_cau_qt("POST", &format!("/api/tai-khoan/da-luu/{id1}/thu-lai-codex")),
        Some(json!({})),
    )
    .await;
    assert_eq!(ma_cx3, StatusCode::CONFLICT);
    assert_eq!(cx3["error"]["code"], "thieu_module");
}

#[tokio::test]
async fn luong_dung_loc_tai_khoan_da_xoa_truoc_phan_trang() {
    let tam = ThuMucTam::tao();
    let app = tao_app(&tam.0, &[("WEB2API_ADMIN_KEY", KHOA_QT_GIA)]);
    luu_va_doc_lai(&app, json!({
        "kieu_bi_mat": "khoa_api", "bi_mat": "khoa-gia-luong-dung-a"
    })).await;
    let ds = luu_va_doc_lai(&app, json!({
        "kieu_bi_mat": "khoa_api", "bi_mat": "khoa-gia-luong-dung-b"
    })).await;
    assert_eq!(ds.len(), 2);
    let mut ids = [ds[0]["id"].as_str().unwrap(), ds[1]["id"].as_str().unwrap()];
    ids.sort();
    let [xoa, giu] = ids;
    let ngay = may_chu::thoi_gian::format_iso_utc(may_chu::thoi_gian::unix_now_secs());
    let muc = json!({"ngay": {(&ngay[..10]): {"luot": 3}}});
    let so = json!({"tai_khoan": {(xoa): muc, (giu): muc}});
    let tep = tam.0.join("luong_dung_tai_khoan.json");
    fs::write(&tep, serde_json::to_vec(&so).unwrap()).unwrap();

    let duong = "/api/tai-khoan/luong-dung?trang=1&moi_trang=1";
    let (ma, _, truoc) = goi(&app, yeu_cau_qt("GET", duong), None).await;
    assert_eq!(ma, StatusCode::OK);
    assert_eq!(truoc["tong_hang"], 2);
    assert_eq!(truoc["tai_khoan"][0]["tai_khoan_id"], xoa);

    let (ma, _, than) = goi(
        &app,
        yeu_cau_qt("DELETE", &format!("/api/tai-khoan/da-luu/{xoa}")),
        None,
    ).await;
    assert_eq!(ma, StatusCode::OK);
    assert_eq!(than["da_xoa"], true);

    let (ma, _, sau) = goi(&app, yeu_cau_qt("GET", duong), None).await;
    assert_eq!(ma, StatusCode::OK);
    assert_eq!(sau["tong_hang"], 1);
    assert_eq!(sau["tai_khoan"].as_array().unwrap().len(), 1);
    assert_eq!(sau["tai_khoan"][0]["tai_khoan_id"], giu);
    let (ma, _, _) = goi(
        &app,
        yeu_cau_qt("GET", &format!("/api/tai-khoan/luong-dung?tai_khoan_id={xoa}")),
        None,
    ).await;
    assert_eq!(ma, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn danh_sach_phan_biet_thieu_va_hong_tep_ket_qua_dang_nhap() {
    let tam = ThuMucTam::tao();
    let app = tao_app(
        &tam.0,
        &[
            ("WEB2API_ADMIN_KEY", KHOA_QT_GIA),
            ("WEB2API_KHOA_CHINH", KHOA_CHINH_HEX),
        ],
    );
    let duong = "/api/tai-khoan/da-luu";
    for bi_mat in ["khoa-gia-thu-nhat", "khoa-gia-thu-hai"] {
        let (ma, _, _) = goi(
            &app,
            yeu_cau_qt("POST", duong),
            Some(json!({"kieu_bi_mat": "khoa_api", "bi_mat": bi_mat})),
        )
        .await;
        assert_eq!(ma, StatusCode::OK);
    }

    let (ma, _, ds) = goi(&app, yeu_cau_qt("GET", duong), None).await;
    assert_eq!(ma, StatusCode::OK);
    let cac_tk = ds["tai_khoan"].as_array().unwrap();
    assert_eq!(cac_tk.len(), 2);
    for tk in cac_tk {
        assert_eq!(tk["dang_nhap"]["trang_thai"], "chua");
    }

    let tep = tam.0.join("bi_mat/_tai_khoan_da_luu_ket_qua_dang_nhap.json");
    for noi_dung in ["{", "[]"] {
        fs::write(&tep, noi_dung).unwrap();
        let (ma, _, ds) = goi(&app, yeu_cau_qt("GET", duong), None).await;
        assert_eq!(ma, StatusCode::OK);
        let cac_tk = ds["tai_khoan"].as_array().unwrap();
        assert_eq!(cac_tk.len(), 2);
        for tk in cac_tk {
            assert_eq!(tk["dang_nhap"]["trang_thai"], "loi");
            assert_eq!(tk["dang_nhap"]["ma_loi"], "khong_doc_duoc_ket_qua");
        }
    }
}
