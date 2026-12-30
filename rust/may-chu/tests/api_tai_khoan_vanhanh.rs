#![forbid(unsafe_code)]

use std::fs;
use std::net::{Ipv4Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use axum::Router;
use axum::body::{Body, to_bytes};
use axum::extract::ConnectInfo;
use axum::http::{HeaderMap, Request, StatusCode, header};
use may_chu::cau_hinh::CauHinh;
use may_chu::kho_web::bam_sha256;
use may_chu::{AppState, tao_router};
use serde_json::{Value, json};
use tower::ServiceExt;

const KHOA_QT_GIA: &str = "AIzaSyKIEMNGHIEM-000000000000000000009";
const KHOA_KHACH_GIA: &str = "khoa-khach-gia-tai-khoan-001";
const MK_ADMIN: &str = "MatKhauAdminMau-2026";
const MK_THU: &str = "mat-khau-thu-2026";
const HO_SO_MAU: &str = "0123456789abcdef0123456789abcdef";
const TOTP_MAU: &str = "GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ";
const MOD_ID: &str = "mod-thu";
const MOD_SO_HUU: &str = "mod-chu";

fn khoa_chinh_hex_gia() -> String {
    (0_u8..32_u8).map(|b| format!("{b:02x}")).collect()
}

fn ma_tk_tu_email(email: &str) -> String {
    let chuan = email.trim().to_lowercase();
    let bam = bam_sha256(chuan.as_bytes());
    format!("tk-{}", &bam[..16_usize])
}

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
        static DEM: AtomicU64 = AtomicU64::new(0_u64);
        let _g = KHOA_TM.lock().unwrap_or_else(|e| e.into_inner());
        let so = DEM.fetch_add(1_u64, Ordering::Relaxed);
        let p = goc_kho()
            .join(".pytest-tmp-rust-tk-vanhanh")
            .join(format!("{}-{so}", std::process::id()));
        fs::create_dir_all(&p).unwrap();
        Self(p)
    }
}

impl Drop for ThuMucTam {
    fn drop(&mut self) {
        let _g = KHOA_TM.lock().unwrap_or_else(|e| e.into_inner());
        let _ = fs::remove_dir_all(&self.0);
        let _ = fs::remove_dir(goc_kho().join(".pytest-tmp-rust-tk-vanhanh"));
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

fn cai_module(data_dir: &Path, mod_id: &str, tien_to: &str, dang_chay: bool) {
    let mf = json!({
        "id": mod_id,
        "ten": format!("Module {mod_id}"),
        "tien_to": tien_to,
        "cung_cap": ["chat"],
    });
    ghi_tep(
        &data_dir.join(format!("modules/{mod_id}/manifest.json")),
        serde_json::to_vec(&mf).unwrap().as_slice(),
    );
    if dang_chay {
        let p = data_dir.join("modules.json");
        let mut ds = if let Ok(raw) = fs::read(&p) {
            serde_json::from_slice::<Value>(&raw)
                .ok()
                .and_then(|v| v.get("modules").and_then(Value::as_array).cloned())
                .unwrap_or_default()
        } else {
            Vec::new()
        };
        if !ds
            .iter()
            .any(|m| m.get("id").and_then(Value::as_str) == Some(mod_id))
        {
            ds.push(json!({ "id": mod_id }));
        }
        ghi_tep(
            &p,
            serde_json::to_vec(&json!({ "modules": ds }))
                .unwrap()
                .as_slice(),
        );
    }
}

fn cai_khoa_khach(data_dir: &Path) {
    let bam = bam_sha256(KHOA_KHACH_GIA.as_bytes());
    let noi_dung = json!({
        "khoa": [{
            "id": "kk_thu_01",
            "nhan": "Khoá khách thử",
            "bat": true,
            "pham_vi": ["chat"],
            "bam": bam,
        }]
    });
    ghi_tep(
        &data_dir.join("khoa_khach.json"),
        serde_json::to_vec(&noi_dung).unwrap().as_slice(),
    );
}

fn ghi_tai_khoan_da_luu(data_dir: &Path, ban_ghi: Value) {
    ghi_tep(
        &data_dir.join("bi_mat/_tai_khoan_da_luu.json"),
        serde_json::to_vec(&ban_ghi).unwrap().as_slice(),
    );
}

fn ghi_danh_tinh(data_dir: &Path, ho_so: &str) {
    let noi_dung = json!({
        "danh_tinh": [{
            "id": "dt_thu_01",
            "email": "nguoi@example.com",
            "ho_so_trinh_duyet": ho_so,
            "gan": [],
        }]
    });
    ghi_tep(
        &data_dir.join("bi_mat/danh_tinh.json"),
        serde_json::to_vec(&noi_dung).unwrap().as_slice(),
    );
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

fn yc_khach(phuong_thuc: &str, duong: &str) -> axum::http::request::Builder {
    yc(phuong_thuc, duong).header(header::AUTHORIZATION, format!("Bearer {KHOA_KHACH_GIA}"))
}

async fn goi(
    app: &Router,
    builder: axum::http::request::Builder,
    than: Option<Value>,
) -> (StatusCode, HeaderMap, Value) {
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
    let json = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    (parts.status, parts.headers, json)
}

fn lay_cookie_phien(headers: &HeaderMap) -> String {
    let sc = headers
        .get(header::SET_COOKIE)
        .and_then(|v| v.to_str().ok())
        .unwrap();
    sc.split(';').next().unwrap().to_owned()
}

fn kiem_no_store(headers: &HeaderMap, ngu_canh: &str) {
    assert_eq!(
        headers
            .get(header::CACHE_CONTROL)
            .and_then(|v| v.to_str().ok()),
        Some("no-store"),
        "thiếu Cache-Control: no-store ở {ngu_canh}"
    );
}

#[tokio::test]
async fn hang_loat_chi_go_chot_khi_mat_khau_doi() {
    for (mat_khau_dan, doi) in [(MK_THU, false), ("mat-khau-moi-gia", true)] {
        let tam = ThuMucTam::tao();
        let module = "gemini-web";
        cai_module(&tam.0, module, "gemini", true);
        let khoa = khoa_chinh_hex_gia();
        let app = tao_app(&tam.0, &[
            ("WEB2API_ADMIN_KEY", KHOA_QT_GIA),
            ("WEB2API_KHOA_CHINH", &khoa),
        ]);
        let email = "mau@example.invalid";
        let (ma, _, than) = goi(
            &app,
            yc_admin("POST", "/api/tai-khoan/da-luu"),
            Some(json!({"module_id": module, "email": email, "mat_khau": MK_THU})),
        ).await;
        assert_eq!(ma, StatusCode::OK);
        let id = than["tai_khoan"]["id"].as_str().unwrap().to_owned();
        // Tạo chốt qua tuyến khôi phục rồi kiểm tra kho đọc được trước khi chạy hàng loạt.
        let (ma, _, _) = goi(
            &app,
            yc_admin("POST", "/api/tai-khoan/khoi-phuc"),
            Some(json!({"module_id": module, "khoa": id})),
        ).await;
        assert_eq!(ma, StatusCode::OK);
        let duong = format!("/api/tai-khoan/khoi-phuc/trang-thai?module_id={module}&khoa={id}");
        let (ma, _, truoc) = goi(&app, yc_admin("GET", &duong), None).await;
        assert_eq!(ma, StatusCode::OK);
        assert_eq!(truoc["can_nguoi"], true);
        assert_eq!(truoc["hong_d_lien_tiep"], 1);

        let (ma, _, _) = goi(
            &app,
            yc_admin("POST", "/api/tai-khoan/dang-nhap-hang-loat/bat-dau"),
            Some(json!({"module_id": module, "van_ban": format!("{email}|{mat_khau_dan}")})),
        ).await;
        assert_eq!(ma, StatusCode::OK);
        let (ma, _, tt) = goi(&app, yc_admin("GET", &duong), None).await;
        assert_eq!(ma, StatusCode::OK);
        assert_eq!(tt["can_nguoi"], !doi);
        let (ma, _, bm) = goi(
            &app,
            yc_admin("POST", "/api/tai-khoan/bi-mat"),
            Some(json!({"id": id, "hanh_dong": "bi_mat"})),
        ).await;
        assert_eq!(ma, StatusCode::OK);
        assert_eq!(bm["bi_mat"], mat_khau_dan);
        if !doi {
            // Chờ có hạn tới khi lượt nền kết thúc.
            let mut luot = Value::Null;
            for _ in 0..200 {
                (_, _, luot) = goi(
                    &app,
                    yc_admin("GET", "/api/tai-khoan/dang-nhap-hang-loat/trang-thai"),
                    None,
                ).await;
                if luot["trang_thai_luot"] == "hoan_thanh" {
                    break;
                }
                tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            }
            assert_eq!(luot["trang_thai_luot"], "hoan_thanh");
            assert_eq!(luot["ket_qua"][0]["trang_thai"], "bo_qua");
            assert_eq!(luot["ket_qua"][0]["ma_loi"], "can_nguoi");
        }
    }
}

#[tokio::test]
async fn hai_tuyen_bat_dau_giu_dong_dung_va_bao_dong_loi() {
    for duong in [
        "/api/tai-khoan/dang-nhap-hang-loat/bat-dau",
        "/api/tai-khoan/dang-nhap-tu-dong/bat-dau",
    ] {
        let tam = ThuMucTam::tao();
        let module = "gemini-web";
        cai_module(&tam.0, module, "gemini", true);
        let app = tao_app(&tam.0, &[("WEB2API_ADMIN_KEY", KHOA_QT_GIA)]);
        let (ma, _, body) = goi(
            &app,
            yc_admin("POST", duong),
            Some(json!({
                "module_id": module,
                "van_ban": "mau@example.invalid\ndong-sai-dinh-dang"
            })),
        ).await;
        assert_eq!(ma, StatusCode::OK, "{duong}");
        assert_eq!(body["tong"], 1, "{duong}");
        let ds_loi = body["loi"].as_array().unwrap();
        assert_eq!(ds_loi.len(), 1);
        assert_eq!(ds_loi[0]["dong"], 2);
        assert!(ds_loi[0]["loi"].as_str().is_some_and(|s| !s.is_empty()));
    }
}

#[tokio::test]
async fn xoa_lai_theo_id_khi_chi_con_tac_vu_go_phien() {
    let tam = ThuMucTam::tao();
    let id = "tk-0000000000000000";
    ghi_tai_khoan_da_luu(&tam.0, json!({}));
    ghi_tep(
        &tam.0.join("bi_mat/_cho_xoa_phien.json"),
        serde_json::to_vec(&json!({
            (id): {
                "id": id,
                "email": "mau",
                "module_id": "gemini-web",
                "nha_lien_ket": "nha-chua-cai"
            }
        })).unwrap().as_slice(),
    );
    let app = tao_app(&tam.0, &[("WEB2API_ADMIN_KEY", KHOA_QT_GIA)]);
    // Tệp phiên hỏng nên không gỡ được phiên: lỗi thật.
    let tep_phien = tam.0.join("bi_mat/gemini-web.json");
    ghi_tep(&tep_phien, b"{");
    let duong = format!("/api/tai-khoan/da-luu/{id}");
    let (ma, _, body) = goi(&app, yc_admin("DELETE", &duong), None).await;
    assert_eq!(ma, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(body["error"]["code"], "khong_xoa_duoc_phien");
    assert_ne!(body["da_xoa"], true);
    // Bỏ lỗi rồi xoá lại cùng ID phải thành công.
    fs::remove_file(&tep_phien).unwrap();
    let (ma, _, body) = goi(&app, yc_admin("DELETE", &duong), None).await;
    assert_eq!(ma, StatusCode::OK);
    assert_eq!(body["da_xoa"], true);
    let (ma, _, _) = goi(
        &app,
        yc_admin("GET", &format!("{duong}/chi-tiet")),
        None,
    ).await;
    assert_eq!(ma, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn xoa_tai_khoan_that_loi_go_phien_van_xoa_lai_duoc() {
    let tam = ThuMucTam::tao();
    cai_module(&tam.0, "gemini-web", "gemini", true);
    let khoa = khoa_chinh_hex_gia();
    let app = tao_app(&tam.0, &[
        ("WEB2API_ADMIN_KEY", KHOA_QT_GIA),
        ("WEB2API_KHOA_CHINH", &khoa),
    ]);
    let (ma, _, than) = goi(
        &app,
        yc_admin("POST", "/api/tai-khoan/da-luu"),
        Some(json!({"module_id": "gemini-web", "email": "tk-gia@example.com", "mat_khau": MK_THU})),
    )
    .await;
    assert_eq!(ma, StatusCode::OK);
    let duong = format!("/api/tai-khoan/da-luu/{}", than["tai_khoan"]["id"].as_str().unwrap());
    let tep_phien = tam.0.join("bi_mat/gemini-web.json");
    ghi_tep(&tep_phien, b"{");
    // Lần đầu tạo tác vụ gỡ phiên; lần hai còn tác vụ nên không được trả 404.
    for _ in 0..2 {
        let (ma, _, than) = goi(&app, yc_admin("DELETE", &duong), None).await;
        assert_eq!(ma, StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(than["error"]["code"], "khong_xoa_duoc_phien");
    }
    fs::remove_file(&tep_phien).unwrap();
    let (ma, _, than) = goi(&app, yc_admin("DELETE", &duong), None).await;
    assert_eq!(ma, StatusCode::OK);
    assert_eq!(than["da_xoa"], true);
}

#[tokio::test]
async fn giu_tac_vu_go_phien_khi_xoa_lai_van_loi() {
    let tam = ThuMucTam::tao();
    let id = "tk-0000000000000000";
    ghi_tai_khoan_da_luu(&tam.0, json!({}));
    let tep = tam.0.join("bi_mat/_cho_xoa_phien.json");
    let so = json!({
        (id): {
            "id": id,
            "email": "mau",
            "module_id": "gemini-web",
            "nha_lien_ket": "nha-chua-cai"
        }
    });
    ghi_tep(&tep, &serde_json::to_vec(&so).unwrap());
    let app = tao_app(&tam.0, &[("WEB2API_ADMIN_KEY", KHOA_QT_GIA)]);
    ghi_tep(&tam.0.join("bi_mat/gemini-web.json"), b"{");
    let duong = format!("/api/tai-khoan/da-luu/{id}");
    for _ in 0..2 {
        let (ma, dau, than) = goi(&app, yc_admin("DELETE", &duong), None).await;
        assert_eq!(ma, StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(than["error"]["code"], "khong_xoa_duoc_phien");
        assert_ne!(than["da_xoa"], true);
        kiem_no_store(&dau, "xoá lại khi chưa gỡ được phiên");
        let con_cho: Value = serde_json::from_slice(&fs::read(&tep).unwrap()).unwrap();
        assert_eq!(con_cho, so);
    }
}

#[tokio::test]
async fn module_da_go_cai_khong_lam_ket_tac_vu_go_phien() {
    let tam = ThuMucTam::tao();
    let id = "tk-0000000000000000";
    ghi_tai_khoan_da_luu(&tam.0, json!({}));
    ghi_tep(
        &tam.0.join("bi_mat/_cho_xoa_phien.json"),
        serde_json::to_vec(&json!({
            (id): {"id": id, "email": "mau", "module_id": "mod-chua-cai", "nha_lien_ket": null}
        })).unwrap().as_slice(),
    );
    let app = tao_app(&tam.0, &[("WEB2API_ADMIN_KEY", KHOA_QT_GIA)]);
    let duong = format!("/api/tai-khoan/da-luu/{id}");
    let (ma, _, body) = goi(&app, yc_admin("DELETE", &duong), None).await;
    assert_eq!(ma, StatusCode::OK);
    assert_eq!(body["da_xoa"], true);
}

#[tokio::test]
async fn kho_module_hong_khong_bao_nham_tai_khoan_khong_co() {
    let tam = ThuMucTam::tao();
    cai_module(&tam.0, MOD_ID, "thu", true);
    let app = tao_app(&tam.0, &[("WEB2API_ADMIN_KEY", KHOA_QT_GIA)]);
    let duong = "/api/tai-khoan/khoi-phuc";
    let than = json!({"module_id": MOD_ID, "khoa": "tk-0000000000000000"});
    let (ma, _, body) = goi(&app, yc_admin("POST", duong), Some(than.clone())).await;
    assert_eq!(ma, StatusCode::NOT_FOUND);
    assert_eq!(body["error"]["code"], "tai_khoan_khong_co");

    ghi_tep(
        &tam.0.join(format!("bi_mat/mo-dun/{MOD_ID}/tai_khoan.json")),
        b"{",
    );
    let (ma, dau, body) = goi(&app, yc_admin("POST", duong), Some(than)).await;
    assert_eq!(ma, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(body["error"]["code"], "khong_doc_duoc");
    kiem_no_store(&dau, "kho module hỏng");
}

#[tokio::test]
async fn kho_module_hong_van_tra_duoc_tai_khoan_da_luu() {
    let tam = ThuMucTam::tao();
    cai_module(&tam.0, MOD_ID, "thu", true);
    let email = "ok@example.com";
    let id = ma_tk_tu_email(email);
    ghi_tai_khoan_da_luu(&tam.0, json!({
        (id.clone()): {"id": id, "module_id": MOD_ID, "email": email, "mat_khau": ""}
    }));
    let app = tao_app(&tam.0, &[("WEB2API_ADMIN_KEY", KHOA_QT_GIA)]);
    let duong = format!(
        "/api/tai-khoan/khoi-phuc/trang-thai?module_id={MOD_ID}&khoa={id}"
    );
    let tep = tam.0.join(format!("bi_mat/mo-dun/{MOD_ID}/tai_khoan.json"));
    for noi_dung in ["{", "{}", r#"{"ban_ghi":false}"#] {
        ghi_tep(&tep, noi_dung.as_bytes());
        let (ma, _, than) = goi(&app, yc_admin("GET", &duong), None).await;
        assert_eq!(ma, StatusCode::OK);
        assert_eq!(than["khoa"], id);
    }
}

#[tokio::test]
async fn hang_loat_chay_dong_dung_va_bao_dong_loi() {
    let tam = ThuMucTam::tao();
    cai_module(&tam.0, MOD_ID, "thu", true);
    let app = tao_app(&tam.0, &[("WEB2API_ADMIN_KEY", KHOA_QT_GIA)]);
    let (ma, _, than) = goi(
        &app,
        yc_admin("POST", "/api/tai-khoan/dang-nhap-hang-loat/bat-dau"),
        Some(json!({
            "module_id": MOD_ID,
            "van_ban": format!("tk@thu.invalid|{MK_THU}\ndong-sai"),
        })),
    )
    .await;
    assert_eq!(ma, StatusCode::OK);
    assert_eq!(than["tong"], 1);
    assert_eq!(than["loi"].as_array().unwrap().len(), 1);
    assert_eq!(than["loi"][0]["dong"], 2);
    assert!(!than["loi"][0]["loi"].as_str().unwrap().is_empty());
    assert!(!than.to_string().contains(MK_THU));
}

#[tokio::test]
async fn tu_dong_khong_chan_dong_dung_khi_co_dong_loi() {
    let tam = ThuMucTam::tao();
    cai_module(&tam.0, MOD_ID, "thu", true);
    let app = tao_app(&tam.0, &[("WEB2API_ADMIN_KEY", KHOA_QT_GIA)]);
    let (ma, _, than) = goi(
        &app,
        yc_admin("POST", "/api/tai-khoan/dang-nhap-tu-dong/bat-dau"),
        Some(json!({
            "module_id": MOD_ID,
            "van_ban": format!("tk@thu.invalid|{MK_THU}\ndong-sai"),
        })),
    )
    .await;
    assert_eq!(ma, StatusCode::BAD_REQUEST);
    assert_eq!(than["error"]["code"], "module_chua_ho_tro");
}

#[tokio::test]
async fn kho_module_hong_khong_bao_nham_thieu_tai_khoan() {
    let tam = ThuMucTam::tao();
    cai_module(&tam.0, MOD_ID, "thu", true);
    let app = tao_app(&tam.0, &[("WEB2API_ADMIN_KEY", KHOA_QT_GIA)]);
    let duong = format!(
        "/api/tai-khoan/khoi-phuc/trang-thai?module_id={MOD_ID}&khoa=tk-0000000000000000"
    );
    let (ma, _, than) = goi(&app, yc_admin("GET", &duong), None).await;
    assert_eq!(ma, StatusCode::NOT_FOUND);
    assert_eq!(than["error"]["code"], "tai_khoan_khong_co");

    let tep = tam.0.join(format!("bi_mat/mo-dun/{MOD_ID}/tai_khoan.json"));
    for noi_dung in ["{", "[]", r#"{"ban_ghi":false}"#] {
        ghi_tep(&tep, noi_dung.as_bytes());
        let (ma, dau, than) = goi(&app, yc_admin("GET", &duong), None).await;
        assert_eq!(ma, StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(than["error"]["code"], "khong_doc_duoc");
        kiem_no_store(&dau, "kho module hỏng");
    }
}

#[tokio::test]
async fn bat_dau_luot_kem_loi_dong_sai_o_ca_hai_tuyen() {
    // Mỗi tuyến một app/thư mục riêng: lượt nền của tuyến đầu còn mở
    // không được làm tuyến thứ hai nhận 409.
    for duong in [
        "/api/tai-khoan/dang-nhap-hang-loat/bat-dau",
        "/api/tai-khoan/dang-nhap-tu-dong/bat-dau",
    ] {
        let tam = ThuMucTam::tao();
        cai_module(&tam.0, "gemini-web", "gemini", true);
        // Dòng đúng có mật khẩu nên kho phải mã hoá được, thiếu khoá chính là 503.
        let khoa = khoa_chinh_hex_gia();
        let app = tao_app(&tam.0, &[
            ("WEB2API_ADMIN_KEY", KHOA_QT_GIA),
            ("WEB2API_KHOA_CHINH", &khoa),
        ]);
        let (ma, _, than) = goi(
            &app,
            yc_admin("POST", duong),
            Some(json!({
                "module_id": "gemini-web",
                "van_ban": format!("a@example.com|{MK_THU}\ndong-sai-dinh-dang"),
            })),
        )
        .await;
        assert_eq!(ma, StatusCode::OK, "{duong}");
        assert_eq!(than["tong"], 1, "{duong}");
        assert_eq!(than["loi"].as_array().map(Vec::len), Some(1), "{duong}");
        assert_eq!(than["loi"][0]["dong"], 2, "{duong}");
    }
}

const TAT_CA_15_TUYEN: &[(&str, &str)] = &[
    ("POST", "/api/tai-khoan/da-luu/tk-0000000000000000/dang-nhap"),
    ("POST", "/api/tai-khoan/da-luu/tk-0000000000000000/ma-2fa"),
    (
        "GET",
        "/api/tai-khoan/da-luu/tk-0000000000000000/dang-nhap-trang-thai?module_id=mod-thu",
    ),
    ("GET", "/api/tai-khoan/tu-dang-nhap-lai"),
    ("PUT", "/api/tai-khoan/tu-dang-nhap-lai"),
    ("POST", "/api/tai-khoan/dan-hang-loat"),
    ("POST", "/api/tai-khoan/dang-nhap-hang-loat/bat-dau"),
    ("GET", "/api/tai-khoan/dang-nhap-hang-loat/trang-thai"),
    ("POST", "/api/tai-khoan/dang-nhap-hang-loat/dung"),
    ("POST", "/api/tai-khoan/da-luu/dang-nhap-theo-module"),
    ("POST", "/api/tai-khoan/dang-nhap-tu-dong/bat-dau"),
    ("POST", "/api/tai-khoan/khoi-phuc"),
    (
        "GET",
        "/api/tai-khoan/khoi-phuc/trang-thai?module_id=mod-thu&khoa=tk_01",
    ),
    ("POST", "/api/tai-khoan/khoi-phuc/xoa-can-nguoi"),
    ("POST", "/api/tai-khoan/tai-dung"),
];

#[tokio::test]
async fn ca_15_tuyen_tra_401_thieu_xac_thuc_va_403_voi_khoa_khach() {
    let tam = ThuMucTam::tao();
    cai_khoa_khach(&tam.0);
    let app = tao_app(&tam.0, &[("WEB2API_ADMIN_KEY", KHOA_QT_GIA)]);

    for &(pp, duong) in TAT_CA_15_TUYEN {
        let than = if pp == "GET" { None } else { Some(json!({})) };
        let (ma, headers, _) = goi(&app, yc(pp, duong), than.clone()).await;
        assert_eq!(ma, StatusCode::UNAUTHORIZED, "{pp} {duong}");
        kiem_no_store(&headers, &format!("401 {pp} {duong}"));

        let (ma, headers, _) = goi(&app, yc_khach(pp, duong), than).await;
        assert_eq!(ma, StatusCode::FORBIDDEN, "{pp} {duong}");
        kiem_no_store(&headers, &format!("403 {pp} {duong}"));
    }
}

#[tokio::test]
async fn step_up_bat_buoc_tren_4_tuyen_nhay_cam_voi_phien_web() {
    let tam = ThuMucTam::tao();
    cai_module(&tam.0, MOD_ID, "mt", true);
    let app = tao_app(
        &tam.0,
        &[
            ("WEB2API_ADMIN_KEY", KHOA_QT_GIA),
            ("WEB2API_STEPUP_GIAY", "0"),
        ],
    );

    let (ma, headers, body) = goi(
        &app,
        yc("POST", "/api/thiet-lap"),
        Some(json!({
            "ma_thiet_lap": KHOA_QT_GIA,
            "ten_dang_nhap": "admin-thu",
            "mat_khau": MK_ADMIN,
        })),
    )
    .await;
    assert_eq!(ma, StatusCode::OK);
    let cookie = lay_cookie_phien(&headers);
    let csrf = body["csrf"].as_str().unwrap().to_owned();

    // Không cần step-up vẫn đọc được công tắc tự đăng nhập lại.
    let (ma, headers, body) = goi(
        &app,
        yc("GET", "/api/tai-khoan/tu-dang-nhap-lai").header(header::COOKIE, &cookie),
        None,
    )
    .await;
    assert_eq!(ma, StatusCode::OK);
    kiem_no_store(&headers, "GET tu-dang-nhap-lai cookie");
    assert_eq!(body, json!({ "bat": true }));

    for duong in [
        "/api/tai-khoan/da-luu/tk-0000000000000000/dang-nhap",
        "/api/tai-khoan/da-luu/tk-0000000000000000/ma-2fa",
        "/api/tai-khoan/da-luu/dang-nhap-theo-module",
        "/api/tai-khoan/khoi-phuc",
    ] {
        let (ma, headers, body) = goi(
            &app,
            yc("POST", duong)
                .header(header::COOKIE, &cookie)
                .header("x-csrf-token", &csrf),
            Some(json!({ "module_id": MOD_ID })),
        )
        .await;
        assert_eq!(ma, StatusCode::FORBIDDEN, "{duong}");
        assert_eq!(body["error"]["code"], "step_up_required", "{duong}");
        kiem_no_store(&headers, duong);
    }
}

#[tokio::test]
async fn cong_tac_tu_dang_nhap_lai_round_trip_va_ma_hoa_w2a1() {
    let tam = ThuMucTam::tao();
    let app = tao_app(&tam.0, &[("WEB2API_ADMIN_KEY", KHOA_QT_GIA)]);

    // Chưa có tệp → mặc định true.
    let (ma, headers, body) =
        goi(&app, yc_admin("GET", "/api/tai-khoan/tu-dang-nhap-lai"), None).await;
    assert_eq!(ma, StatusCode::OK);
    kiem_no_store(&headers, "GET tu-dang-nhap-lai");
    assert_eq!(body, json!({ "bat": true }));

    // Sai kiểu bool → 400.
    for sai in [json!("true"), json!(1_i64), json!(null)] {
        let (ma, headers, body) = goi(
            &app,
            yc_admin("PUT", "/api/tai-khoan/tu-dang-nhap-lai"),
            Some(json!({ "bat": sai })),
        )
        .await;
        assert_eq!(ma, StatusCode::BAD_REQUEST);
        assert_eq!(body["error"]["code"], "invalid_value");
        kiem_no_store(&headers, "PUT tu-dang-nhap-lai sai");
    }

    // Đặt false → đọc lại false.
    let (ma, _, body) = goi(
        &app,
        yc_admin("PUT", "/api/tai-khoan/tu-dang-nhap-lai"),
        Some(json!({ "bat": false })),
    )
    .await;
    assert_eq!(ma, StatusCode::OK);
    assert_eq!(body, json!({ "bat": false }));

    let (ma, _, body) =
        goi(&app, yc_admin("GET", "/api/tai-khoan/tu-dang-nhap-lai"), None).await;
    assert_eq!(ma, StatusCode::OK);
    assert_eq!(body, json!({ "bat": false }));

    // Tệp chứa "bat": null → false; không phải object / thiếu khoá → true.
    ghi_tep(
        &tam.0.join("bi_mat/_tu_dang_nhap_lai.json"),
        br#"{"bat": null}"#,
    );
    let (_, _, body) =
        goi(&app, yc_admin("GET", "/api/tai-khoan/tu-dang-nhap-lai"), None).await;
    assert_eq!(body, json!({ "bat": false }));

    ghi_tep(&tam.0.join("bi_mat/_tu_dang_nhap_lai.json"), b"[1,2,3]");
    let (ma, _, body) =
        goi(&app, yc_admin("GET", "/api/tai-khoan/tu-dang-nhap-lai"), None).await;
    assert_eq!(ma, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(body["error"]["code"], "khong_doc_duoc");

    // Khi có khoá chính → tệp được mã hoá W2A1 và đọc lại chính xác.
    let tam_mk = ThuMucTam::tao();
    let khoa_chinh = khoa_chinh_hex_gia();
    let app_mk = tao_app(
        &tam_mk.0,
        &[
            ("WEB2API_ADMIN_KEY", KHOA_QT_GIA),
            ("WEB2API_KHOA_CHINH", &khoa_chinh),
        ],
    );
    let (ma, _, body) = goi(
        &app_mk,
        yc_admin("PUT", "/api/tai-khoan/tu-dang-nhap-lai"),
        Some(json!({ "bat": false })),
    )
    .await;
    assert_eq!(ma, StatusCode::OK);
    assert_eq!(body, json!({ "bat": false }));
    let raw = fs::read(tam_mk.0.join("bi_mat/_tu_dang_nhap_lai.json")).unwrap();
    assert!(raw.starts_with(b"W2A1"));
    let (ma, _, body) =
        goi(&app_mk, yc_admin("GET", "/api/tai-khoan/tu-dang-nhap-lai"), None).await;
    assert_eq!(ma, StatusCode::OK);
    assert_eq!(body, json!({ "bat": false }));
}

#[tokio::test]
async fn dan_hang_loat_tach_khuon_bo_trung_va_khong_lo_bi_mat() {
    let tam = ThuMucTam::tao();
    cai_module(&tam.0, MOD_ID, "mt", false);
    let app = tao_app(&tam.0, &[("WEB2API_ADMIN_KEY", KHOA_QT_GIA)]);

    // Module chưa cài → 404.
    let (ma, _, body) = goi(
        &app,
        yc_admin("POST", "/api/tai-khoan/dan-hang-loat"),
        Some(json!({ "module_id": "khong-ton-tai", "van_ban": "a@example.com" })),
    )
    .await;
    assert_eq!(ma, StatusCode::NOT_FOUND);
    assert_eq!(body["error"]["code"], "module_chua_cai");

    let van_ban = [
        "# ghi chu dong 1",
        "",
        "one@example.com",
        &format!("two@example.com|{MK_THU}"),
        "three@example.com|COOKIE=gia-tri-cookie-thu",
        &format!("four@example.com|{MK_THU}|{TOTP_MAU}|true"),
        &format!("five@example.com|{MK_THU}||box@example.com"),
        "ONE@example.com|sai|thua|qua|nhieu",
        "email-khong-hop-le|abc",
        "empty-pw@example.com|",
        "empty-ck@example.com|cookie=   ",
        "ck3@example.com|cookie=abc|extra",
        &format!("badbox@example.com|{MK_THU}||khong-phai-email"),
        "many@example.com|a|b|c|d",
    ]
    .join("\n");

    let (ma, headers, body) = goi(
        &app,
        yc_admin("POST", "/api/tai-khoan/dan-hang-loat"),
        Some(json!({ "module_id": MOD_ID, "van_ban": van_ban })),
    )
    .await;
    assert_eq!(ma, StatusCode::OK);
    kiem_no_store(&headers, "POST dan-hang-loat");

    assert_eq!(
        body["tai_khoan"],
        json!([
            { "dong": 3, "email": "one@example.com", "loai": "dang_nhap_lai" },
            { "dong": 4, "email": "two@example.com", "loai": "mat_khau" },
            { "dong": 5, "email": "three@example.com", "loai": "cookie" },
            { "dong": 6, "email": "four@example.com", "loai": "mat_khau" },
            { "dong": 7, "email": "five@example.com", "loai": "mat_khau" },
        ])
    );
    // Kiểm trùng (không phân biệt hoa/thường) chạy TRƯỚC kiểm cột.
    assert_eq!(
        body["bo_trung"],
        json!([{ "dong": 8, "email": "ONE@example.com" }])
    );
    assert_eq!(
        body["loi"],
        json!([
            { "dong": 9, "loi": "thiếu email hợp lệ" },
            { "dong": 10, "loi": "thiếu mật khẩu" },
            { "dong": 11, "loi": "cookie trống sau 'cookie='" },
            { "dong": 12, "loi": "sai khuôn: 'cookie=' chỉ đi với email" },
            { "dong": 13, "loi": "hop_thu sai khuôn" },
            { "dong": 14, "loi": "sai khuôn: quá nhiều dấu '|'" },
        ])
    );

    let text = body.to_string();
    assert!(!text.contains(MK_THU));
    assert!(!text.contains(TOTP_MAU));
    assert!(!text.contains("gia-tri-cookie-thu"));
    assert!(!tam.0.join("bi_mat/_tai_khoan_da_luu.json").exists());
}

#[tokio::test]
async fn dang_nhap_hang_loat_bat_dau_trang_thai_va_dung() {
    let tam = ThuMucTam::tao();
    cai_module(&tam.0, MOD_ID, "mt", false);
    let app = tao_app(&tam.0, &[("WEB2API_ADMIN_KEY", KHOA_QT_GIA)]);

    let (ma, headers, body) = goi(
        &app,
        yc_admin("GET", "/api/tai-khoan/dang-nhap-hang-loat/trang-thai"),
        None,
    )
    .await;
    assert_eq!(ma, StatusCode::NOT_FOUND);
    assert_eq!(body["error"]["code"], "luot_khong_co");
    kiem_no_store(&headers, "trang-thai hang loat rong");

    let (ma, _, body) = goi(
        &app,
        yc_admin("POST", "/api/tai-khoan/dang-nhap-hang-loat/dung"),
        None,
    )
    .await;
    assert_eq!(ma, StatusCode::NOT_FOUND);
    assert_eq!(body["error"]["code"], "luot_khong_chay");

    // Sai bo_qua_email → 400.
    let (ma, _, body) = goi(
        &app,
        yc_admin("POST", "/api/tai-khoan/dang-nhap-hang-loat/bat-dau"),
        Some(json!({
            "module_id": MOD_ID,
            "van_ban": "a@example.com",
            "bo_qua_email": [123_i64],
        })),
    )
    .await;
    assert_eq!(ma, StatusCode::BAD_REQUEST);
    assert_eq!(body["error"]["code"], "invalid_value");

    // Lọc hết email → 400 khong_co_tai_khoan.
    let (ma, _, body) = goi(
        &app,
        yc_admin("POST", "/api/tai-khoan/dang-nhap-hang-loat/bat-dau"),
        Some(json!({
            "module_id": MOD_ID,
            "van_ban": "a@example.com",
            "bo_qua_email": ["A@example.com"],
        })),
    )
    .await;
    assert_eq!(ma, StatusCode::BAD_REQUEST);
    assert_eq!(body["error"]["code"], "khong_co_tai_khoan");

    // Bắt đầu hợp lệ → hoàn thành ngay với từng dòng bo_qua.
    let (ma, headers, body) = goi(
        &app,
        yc_admin("POST", "/api/tai-khoan/dang-nhap-hang-loat/bat-dau"),
        Some(json!({
            "module_id": MOD_ID,
            "van_ban": format!("a@example.com\nb@example.com|{MK_THU}"),
            "bo_qua_email": ["a@example.com"],
        })),
    )
    .await;
    assert_eq!(ma, StatusCode::OK);
    kiem_no_store(&headers, "bat-dau hang loat");
    assert_eq!(body["luot_id"], "luot-1");
    assert_eq!(body["module_id"], MOD_ID);
    assert_eq!(body["tong"], 1);

    let (ma, headers, tt) = goi(
        &app,
        yc_admin("GET", "/api/tai-khoan/dang-nhap-hang-loat/trang-thai"),
        None,
    )
    .await;
    assert_eq!(ma, StatusCode::OK);
    kiem_no_store(&headers, "trang-thai hang loat");
    assert_eq!(tt["luot_id"], "luot-1");
    assert_eq!(tt["module_id"], MOD_ID);
    assert_eq!(tt["trang_thai_luot"], "hoan_thanh");
    assert!(tt["bat_dau_luc"].is_number());
    assert!(tt["ket_thuc_luc"].is_number());
    assert_eq!(
        tt["ket_qua"],
        json!([{
            "dong": 2,
            "email": "b@example.com",
            "trang_thai": "bo_qua",
            "ma_loi": "module_chua_ho_tro_dang_nhap_tu_dong",
            "ma_trang_thai": null,
        }])
    );
    assert_eq!(
        tt["tom_tat"],
        json!({ "tong": 1, "xong": 0, "loi": 0, "bo_qua": 1 })
    );

    let (ma, _, body) = goi(
        &app,
        yc_admin("POST", "/api/tai-khoan/dang-nhap-hang-loat/dung"),
        None,
    )
    .await;
    assert_eq!(ma, StatusCode::NOT_FOUND);
    assert_eq!(body["error"]["code"], "luot_khong_chay");
}

#[tokio::test]
async fn khoi_phuc_trang_thai_va_xoa_can_nguoi_round_trip() {
    let tam = ThuMucTam::tao();
    cai_module(&tam.0, MOD_ID, "mt", false);
    let app = tao_app(&tam.0, &[("WEB2API_ADMIN_KEY", KHOA_QT_GIA)]);

    // Thiếu query params → 400.
    let (ma, _, body) = goi(
        &app,
        yc_admin("GET", "/api/tai-khoan/khoi-phuc/trang-thai"),
        None,
    )
    .await;
    assert_eq!(ma, StatusCode::BAD_REQUEST);
    assert_eq!(body["error"]["code"], "invalid_value");

    // Module chưa chạy → 404 module_chua_chay.
    let (ma, _, body) = goi(
        &app,
        yc_admin("POST", "/api/tai-khoan/khoi-phuc"),
        Some(json!({ "module_id": MOD_ID, "khoa": "tk_01" })),
    )
    .await;
    assert_eq!(ma, StatusCode::NOT_FOUND);
    assert_eq!(body["error"]["code"], "module_chua_chay");

    // Bật module chạy nhưng khoá sai khuôn / không tồn tại.
    cai_module(&tam.0, MOD_ID, "mt", true);
    let (ma, _, body) = goi(
        &app,
        yc_admin("POST", "/api/tai-khoan/khoi-phuc"),
        Some(json!({ "module_id": MOD_ID, "khoa": "../bad" })),
    )
    .await;
    assert_eq!(ma, StatusCode::BAD_REQUEST);
    assert_eq!(body["error"]["code"], "khoa_khong_hop_le");

    let (ma, _, body) = goi(
        &app,
        yc_admin("POST", "/api/tai-khoan/khoi-phuc"),
        Some(json!({ "module_id": MOD_ID, "khoa": "tk_khong_co" })),
    )
    .await;
    assert_eq!(ma, StatusCode::NOT_FOUND);
    assert_eq!(body["error"]["code"], "tai_khoan_khong_co");

    // Thêm bản ghi trong kho module.
    ghi_tep(
        &tam.0.join(format!("bi_mat/mo-dun/{MOD_ID}/tai_khoan.json")),
        serde_json::to_vec(&json!({
            "ban_ghi": [{ "id": "tk_01", "email": "kp@example.com" }]
        }))
        .unwrap()
        .as_slice(),
    );

    // Email sai → 400.
    let (ma, _, body) = goi(
        &app,
        yc_admin("POST", "/api/tai-khoan/khoi-phuc"),
        Some(json!({ "module_id": MOD_ID, "khoa": "tk_01", "email": "khac@example.com" })),
    )
    .await;
    assert_eq!(ma, StatusCode::BAD_REQUEST);
    assert_eq!(body["error"]["code"], "invalid_value");

    // GET trạng thái mặc định: đúng 14 trường.
    let (ma, headers, tt) = goi(
        &app,
        yc_admin(
            "GET",
            &format!("/api/tai-khoan/khoi-phuc/trang-thai?module_id={MOD_ID}&khoa=tk_01"),
        ),
        None,
    )
    .await;
    assert_eq!(ma, StatusCode::OK);
    kiem_no_store(&headers, "GET khoi-phuc/trang-thai");
    assert_eq!(tt.as_object().unwrap().len(), 14_usize);
    assert_eq!(tt["module_id"], MOD_ID);
    assert_eq!(tt["khoa"], "tk_01");
    assert_eq!(tt["can_nguoi"], false);
    assert_eq!(tt["hong_d_lien_tiep"], 0);

    // POST khoi-phuc → đúng 16 trường, ghi tầng (d).
    let (ma, headers, kq) = goi(
        &app,
        yc_admin("POST", "/api/tai-khoan/khoi-phuc"),
        Some(json!({ "module_id": MOD_ID, "khoa": "tk_01", "email": "KP@example.com" })),
    )
    .await;
    assert_eq!(ma, StatusCode::OK);
    kiem_no_store(&headers, "POST khoi-phuc");
    assert_eq!(kq.as_object().unwrap().len(), 16_usize);
    assert_eq!(kq["thanh_cong"], false);
    assert_eq!(kq["tang"], "d");
    assert_eq!(kq["can_nguoi"], true);
    assert_eq!(kq["ma_loi"], "can_nguoi");
    assert_eq!(kq["nguon_loi"], "dieu_phoi");
    assert_eq!(kq["nguyen_nhan"], "het_duong");
    assert_eq!(kq["tang_chi_tiet"].as_array().unwrap().len(), 3_usize);

    // Trạng thái phản ánh can_nguoi=true, hong_d_lien_tiep=1.
    let (ma, _, tt) = goi(
        &app,
        yc_admin(
            "GET",
            &format!("/api/tai-khoan/khoi-phuc/trang-thai?module_id={MOD_ID}&khoa=tk_01"),
        ),
        None,
    )
    .await;
    assert_eq!(ma, StatusCode::OK);
    assert_eq!(tt["can_nguoi"], true);
    assert_eq!(tt["hong_d_lien_tiep"], 1);

    // Xoá cần người → reset về sạch.
    let (ma, headers, body) = goi(
        &app,
        yc_admin("POST", "/api/tai-khoan/khoi-phuc/xoa-can-nguoi"),
        Some(json!({ "module_id": MOD_ID, "khoa": "tk_01" })),
    )
    .await;
    assert_eq!(ma, StatusCode::OK);
    kiem_no_store(&headers, "POST xoa-can-nguoi");
    assert_eq!(body, json!({ "ok": true }));

    let (ma, _, tt) = goi(
        &app,
        yc_admin(
            "GET",
            &format!("/api/tai-khoan/khoi-phuc/trang-thai?module_id={MOD_ID}&khoa=tk_01"),
        ),
        None,
    )
    .await;
    assert_eq!(ma, StatusCode::OK);
    assert_eq!(tt["can_nguoi"], false);
    assert_eq!(tt["hong_d_lien_tiep"], 0);
}

#[tokio::test]
async fn kho_luu_hong_khong_bi_bo_qua_khi_module_co_ban_ghi() {
    let tam = ThuMucTam::tao();
    cai_module(&tam.0, MOD_ID, "mt", true);
    let app = tao_app(&tam.0, &[("WEB2API_ADMIN_KEY", KHOA_QT_GIA)]);
    ghi_tep(
        &tam.0.join(format!("bi_mat/mo-dun/{MOD_ID}/tai_khoan.json")),
        br#"{"ban_ghi":{"tk_01":{}}}"#,
    );
    let duong = format!("/api/tai-khoan/khoi-phuc/trang-thai?module_id={MOD_ID}&khoa=tk_01");
    let (ma, _, tt) = goi(&app, yc_admin("GET", &duong), None).await;
    assert_eq!(ma, StatusCode::OK);
    assert_eq!(tt["khoa"], "tk_01");

    ghi_tep(&tam.0.join("bi_mat/_tai_khoan_da_luu.json"), b"{");
    let (ma, _, than) = goi(&app, yc_admin("GET", &duong), None).await;
    assert!(ma.is_server_error());
    assert!(than["error"]["code"].is_string());
}

#[tokio::test]
async fn kho_module_hong_van_nhan_tai_khoan_luu_qua_api() {
    let tam = ThuMucTam::tao();
    cai_module(&tam.0, MOD_ID, "mt", true);
    let khoa = khoa_chinh_hex_gia();
    let app = tao_app(&tam.0, &[
        ("WEB2API_ADMIN_KEY", KHOA_QT_GIA),
        ("WEB2API_KHOA_CHINH", &khoa),
    ]);
    let (ma, _, than) = goi(
        &app,
        yc_admin("POST", "/api/tai-khoan/da-luu"),
        Some(json!({
            "module_id": MOD_ID,
            "email": "ok@example.com",
            "mat_khau": MK_THU,
        })),
    )
    .await;
    assert_eq!(ma, StatusCode::OK, "mã lỗi: {}", than["error"]["code"]);
    let id = than["tai_khoan"]["id"].as_str().unwrap();
    ghi_tep(
        &tam.0.join(format!("bi_mat/mo-dun/{MOD_ID}/tai_khoan.json")),
        b"{",
    );

    let (ma, _, tt) = goi(
        &app,
        yc_admin("GET", &format!(
            "/api/tai-khoan/khoi-phuc/trang-thai?module_id={MOD_ID}&khoa={id}"
        )),
        None,
    )
    .await;
    assert_eq!(ma, StatusCode::OK, "mã lỗi: {}", tt["error"]["code"]);
    assert_eq!(tt["khoa"], id);
    assert_eq!(tt["module_id"], MOD_ID);

    let (ma, _, than) = goi(
        &app,
        yc_admin("GET", &format!(
            "/api/tai-khoan/khoi-phuc/trang-thai?module_id={MOD_ID}&khoa=tk-0000000000000000"
        )),
        None,
    )
    .await;
    assert_eq!(ma, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(than["error"]["code"], "khong_doc_duoc");
}

#[tokio::test]
async fn kiem_tra_loi_sach_tren_cac_tuyen_phu_thuoc_runtime() {
    let tam = ThuMucTam::tao();
    cai_module(&tam.0, MOD_ID, "mt", false);
    cai_module(&tam.0, MOD_SO_HUU, "mc", true);

    let email_ok = "ok@example.com";
    let id_ok = ma_tk_tu_email(email_ok);
    let email_tam_dung = "pause@example.com";
    let id_tam_dung = ma_tk_tu_email(email_tam_dung);
    let email_rong_mk = "nopw@example.com";
    let id_rong_mk = ma_tk_tu_email(email_rong_mk);
    let email_chot = "latch@example.com";
    let id_chot = ma_tk_tu_email(email_chot);

    let mut kho_tk = serde_json::Map::new();
    kho_tk.insert(
        id_ok.clone(),
        json!({
            "id": id_ok,
            "email": email_ok,
            "mat_khau": MK_THU,
            "bi_mat": MK_THU,
            "module_id": MOD_SO_HUU,
            "trang_thai": "",
        }),
    );
    kho_tk.insert(
        id_tam_dung.clone(),
        json!({
            "id": id_tam_dung,
            "email": email_tam_dung,
            "mat_khau": MK_THU,
            "bi_mat": MK_THU,
            "module_id": MOD_SO_HUU,
            "trang_thai": "tam_dung",
        }),
    );
    kho_tk.insert(
        id_rong_mk.clone(),
        json!({
            "id": id_rong_mk,
            "email": email_rong_mk,
            "mat_khau": "",
            "module_id": MOD_SO_HUU,
            "trang_thai": "",
        }),
    );
    kho_tk.insert(
        id_chot.clone(),
        json!({
            "id": id_chot,
            "email": email_chot,
            "mat_khau": MK_THU,
            "bi_mat": MK_THU,
            "module_id": MOD_SO_HUU,
            "trang_thai": "",
        }),
    );
    ghi_tai_khoan_da_luu(&tam.0, Value::Object(kho_tk));

    // Chốt can_nguoi cho id_chot.
    let key_chot = format!("{MOD_SO_HUU}\0{id_chot}");
    let mut kp_map = serde_json::Map::new();
    kp_map.insert("phien_ban".to_owned(), json!(1_i64));
    kp_map.insert(
        key_chot,
        json!({
            "can_nguoi": true,
            "ma_ly_do": "can_nguoi",
            "hong_b_lien_tiep": 0_i64,
            "hong_d_lien_tiep": 0_i64,
            "ngung_tu_dang_nhap": false,
        }),
    );
    ghi_tep(
        &tam.0.join("bi_mat/khoi_phuc_phien.json"),
        serde_json::to_vec(&Value::Object(kp_map))
            .unwrap()
            .as_slice(),
    );

    let app = tao_app(&tam.0, &[("WEB2API_ADMIN_KEY", KHOA_QT_GIA)]);

    // 1. da-luu/{id}/dang-nhap
    let (ma, _, body) = goi(
        &app,
        yc_admin("POST", &format!("/api/tai-khoan/da-luu/{id_tam_dung}/dang-nhap")),
        Some(json!({ "module_id": MOD_ID })),
    )
    .await;
    assert_eq!(ma, StatusCode::FORBIDDEN);
    assert_eq!(body["error"]["code"], "tam_dung");

    let (ma, _, body) = goi(
        &app,
        yc_admin("POST", &format!("/api/tai-khoan/da-luu/{id_chot}/dang-nhap")),
        Some(json!({ "module_id": MOD_ID })),
    )
    .await;
    assert_eq!(ma, StatusCode::OK);
    assert_eq!(body["thanh_cong"], false);
    assert_eq!(body["can_nguoi"], true);
    assert_eq!(body["ma_loi"], "can_nguoi");

    let (ma, _, body) = goi(
        &app,
        yc_admin("POST", &format!("/api/tai-khoan/da-luu/{id_rong_mk}/dang-nhap")),
        Some(json!({ "module_id": MOD_ID })),
    )
    .await;
    assert_eq!(ma, StatusCode::NOT_FOUND);
    assert_eq!(body["error"]["code"], "khong_tim_thay");

    let (ma, _, body) = goi(
        &app,
        yc_admin("POST", &format!("/api/tai-khoan/da-luu/{id_ok}/dang-nhap")),
        Some(json!({ "module_id": MOD_ID })),
    )
    .await;
    assert_eq!(ma, StatusCode::BAD_GATEWAY);
    assert_eq!(body["error"]["code"], "chua_ho_tro");

    // 2. da-luu/{id}/ma-2fa
    let (ma, _, body) = goi(
        &app,
        yc_admin("POST", &format!("/api/tai-khoan/da-luu/{id_ok}/ma-2fa")),
        Some(json!({ "module_id": MOD_ID, "ma": "" })),
    )
    .await;
    assert_eq!(ma, StatusCode::BAD_REQUEST);
    assert_eq!(body["error"]["code"], "invalid_value");

    let (ma, _, body) = goi(
        &app,
        yc_admin("POST", &format!("/api/tai-khoan/da-luu/{id_ok}/ma-2fa")),
        Some(json!({ "module_id": MOD_ID, "ma": "123456" })),
    )
    .await;
    assert_eq!(ma, StatusCode::BAD_GATEWAY);
    assert_eq!(body["error"]["code"], "chua_ho_tro");

    // 3. da-luu/{id}/dang-nhap-trang-thai
    let (ma, _, body) = goi(
        &app,
        yc_admin(
            "GET",
            &format!("/api/tai-khoan/da-luu/{id_ok}/dang-nhap-trang-thai?module_id={MOD_ID}"),
        ),
        None,
    )
    .await;
    assert_eq!(ma, StatusCode::BAD_GATEWAY);
    assert_eq!(body["error"]["code"], "chua_ho_tro");

    // 4. da-luu/dang-nhap-theo-module
    let (ma, _, body) = goi(
        &app,
        yc_admin("POST", "/api/tai-khoan/da-luu/dang-nhap-theo-module"),
        Some(json!({ "module_id": MOD_ID, "module_so_huu": MOD_SO_HUU })),
    )
    .await;
    assert_eq!(ma, StatusCode::BAD_GATEWAY);
    assert_eq!(body["error"]["code"], "chua_ho_tro");

    // 5. dang-nhap-tu-dong/bat-dau
    let (ma, _, body) = goi(
        &app,
        yc_admin("POST", "/api/tai-khoan/dang-nhap-tu-dong/bat-dau"),
        Some(json!({
            "module_id": MOD_ID,
            "kieu": "khong_hop_le",
            "van_ban": "a@example.com",
        })),
    )
    .await;
    assert_eq!(ma, StatusCode::BAD_REQUEST);
    assert_eq!(body["error"]["code"], "invalid_value");

    let (ma, _, body) = goi(
        &app,
        yc_admin("POST", "/api/tai-khoan/dang-nhap-tu-dong/bat-dau"),
        Some(json!({
            "module_id": MOD_ID,
            "van_ban": "a@example.com",
            "tai_khoan": [],
        })),
    )
    .await;
    assert_eq!(ma, StatusCode::BAD_REQUEST);
    assert_eq!(body["error"]["code"], "invalid_value");

    let qua_20: Vec<Value> = (0_usize..21_usize)
        .map(|i| json!({ "email": format!("u{i}@example.com"), "mat_khau": MK_THU }))
        .collect();
    let (ma, _, body) = goi(
        &app,
        yc_admin("POST", "/api/tai-khoan/dang-nhap-tu-dong/bat-dau"),
        Some(json!({ "module_id": MOD_ID, "tai_khoan": qua_20 })),
    )
    .await;
    assert_eq!(ma, StatusCode::BAD_REQUEST);
    assert_eq!(body["error"]["code"], "invalid_value");

    let (ma, _, body) = goi(
        &app,
        yc_admin("POST", "/api/tai-khoan/dang-nhap-tu-dong/bat-dau"),
        Some(json!({
            "module_id": MOD_ID,
            "tai_khoan": [{ "email": "a@example.com", "mat_khau": MK_THU, "otp": "sai" }],
        })),
    )
    .await;
    assert_eq!(ma, StatusCode::BAD_REQUEST);
    assert_eq!(body["error"]["code"], "invalid_value");

    // Module chưa chạy → 404 module_chua_chay.
    let (ma, _, body) = goi(
        &app,
        yc_admin("POST", "/api/tai-khoan/dang-nhap-tu-dong/bat-dau"),
        Some(json!({
            "module_id": MOD_ID,
            "van_ban": format!("a@example.com|{MK_THU}|{TOTP_MAU}"),
        })),
    )
    .await;
    assert_eq!(ma, StatusCode::NOT_FOUND);
    assert_eq!(body["error"]["code"], "module_chua_chay");

    // Module đang chạy → 400 module_chua_ho_tro / thieu_module_dang_nhap_danh_tinh.
    let (ma, _, body) = goi(
        &app,
        yc_admin("POST", "/api/tai-khoan/dang-nhap-tu-dong/bat-dau"),
        Some(json!({
            "module_id": MOD_SO_HUU,
            "kieu": "truc_tiep",
            "van_ban": format!("a@example.com|{MK_THU}"),
        })),
    )
    .await;
    assert_eq!(ma, StatusCode::BAD_REQUEST);
    assert_eq!(body["error"]["code"], "module_chua_ho_tro");

    let (ma, _, body) = goi(
        &app,
        yc_admin("POST", "/api/tai-khoan/dang-nhap-tu-dong/bat-dau"),
        Some(json!({
            "module_id": MOD_SO_HUU,
            "kieu": "danh_tinh",
            "van_ban": format!("a@example.com|{MK_THU}"),
        })),
    )
    .await;
    assert_eq!(ma, StatusCode::BAD_REQUEST);
    assert_eq!(body["error"]["code"], "thieu_module_dang_nhap_danh_tinh");

    // 6. tai-dung
    let (ma, _, body) = goi(
        &app,
        yc_admin("POST", "/api/tai-khoan/tai-dung"),
        Some(json!({ "module_id": MOD_ID, "ho_so": HO_SO_MAU })),
    )
    .await;
    assert_eq!(ma, StatusCode::NOT_FOUND);
    assert_eq!(body["error"]["code"], "module_chua_chay");

    let (ma, _, body) = goi(
        &app,
        yc_admin("POST", "/api/tai-khoan/tai-dung"),
        Some(json!({ "module_id": MOD_SO_HUU, "ho_so": "khong-phai-hex" })),
    )
    .await;
    assert_eq!(ma, StatusCode::BAD_REQUEST);
    assert_eq!(body["error"]["code"], "invalid_value");

    let (ma, _, body) = goi(
        &app,
        yc_admin("POST", "/api/tai-khoan/tai-dung"),
        Some(json!({ "module_id": MOD_SO_HUU, "ho_so": HO_SO_MAU })),
    )
    .await;
    assert_eq!(ma, StatusCode::NOT_FOUND);
    assert_eq!(body["error"]["code"], "ho_so_khong_co");

    ghi_danh_tinh(&tam.0, HO_SO_MAU);
    let (ma, _, body) = goi(
        &app,
        yc_admin("POST", "/api/tai-khoan/tai-dung"),
        Some(json!({ "module_id": MOD_SO_HUU, "ho_so": HO_SO_MAU })),
    )
    .await;
    assert_eq!(ma, StatusCode::NOT_IMPLEMENTED);
    assert_eq!(body["error"]["code"], "module_chua_ho_tro");
}
