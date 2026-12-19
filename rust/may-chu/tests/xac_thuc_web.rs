#![forbid(unsafe_code)]

use std::fs;
use std::net::{Ipv4Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

use axum::Router;
use axum::body::{Body, to_bytes};
use axum::extract::ConnectInfo;
use axum::http::{HeaderMap, Request, StatusCode, header};
use may_chu::{AppState, cau_hinh::CauHinh, tao_router};
use serde_json::{Value, json};
use tower::ServiceExt;

const KHOA_QT_GIA: &str = "AIzaSyKIEMNGHIEM-000000000000000000009";
const MK_ADMIN: &str = "MatKhauAdminMau-2026";

fn goc_kho() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..").canonicalize().unwrap()
}

struct ThuMucTam(PathBuf);

impl ThuMucTam {
    fn tao() -> Self {
        static DEM: AtomicU64 = AtomicU64::new(0);
        let so = DEM.fetch_add(1, Ordering::Relaxed);
        let p = goc_kho().join(".pytest-tmp-rust-web").join(format!("{}-{so}", std::process::id()));
        let cha = p.parent().unwrap();
        fs::create_dir_all(cha).unwrap();
        fs::create_dir(&p).unwrap();
        Self(p)
    }
}

impl Drop for ThuMucTam {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
        let _ = fs::remove_dir(goc_kho().join(".pytest-tmp-rust-web"));
    }
}

fn app(du_lieu: &Path, tuy_chon: &[(&str, &str)]) -> Router {
    let cau_hinh = CauHinh::tu_tra_cuu(|ten| {
        if ten == "WEB2API_DATA" {
            return Some(du_lieu.to_string_lossy().into_owned());
        }
        tuy_chon.iter().find(|(bien, _)| *bien == ten).map(|(_, v)| (*v).to_owned())
    });
    tao_router(AppState::moi(cau_hinh).unwrap())
}

fn yeu_cau(phuong_thuc: &str, duong: &str) -> axum::http::request::Builder {
    Request::builder().method(phuong_thuc).uri(duong)
        .header(header::HOST, "testserver")
        .extension(ConnectInfo(SocketAddr::from((Ipv4Addr::LOCALHOST, 12345))))
}

async fn goi(app: &Router, yc: axum::http::request::Builder, than: Value) -> (StatusCode, HeaderMap, Value) {
    let request = yc.header(header::CONTENT_TYPE, "application/json").body(Body::from(than.to_string())).unwrap();
    ket_qua(app, request).await
}

async fn ket_qua(app: &Router, yc: Request<Body>) -> (StatusCode, HeaderMap, Value) {
    let r = app.clone().oneshot(yc).await.unwrap();
    let (dau, than) = r.into_parts();
    let bytes = to_bytes(than, 1024 * 1024).await.unwrap();
    let json = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    (dau.status, dau.headers, json)
}

const QUAN_TRI: &[(&str, &str)] = &[
    ("GET", "/api/nguoi-dung"),
    ("POST", "/api/nguoi-dung"),
    ("PATCH", "/api/nguoi-dung/nd_000000000000"),
    ("DELETE", "/api/nguoi-dung/nd_000000000000"),
    ("POST", "/api/nguoi-dung/nd_000000000000/tat-2fa"),
    ("POST", "/api/nguoi-dung/nd_000000000000/dat-lai-mat-khau"),
    ("GET", "/api/bao-mat/khoa-dang-nhap"),
    ("POST", "/api/bao-mat/khoa-dang-nhap/bo-chan"),
    ("GET", "/api/bao-mat/trang-thai"),
];

const CAN_PHIEN: &[(&str, &str)] = &[
    ("POST", "/api/dang-xuat"),
    ("GET", "/api/toi"),
    ("POST", "/api/toi/mat-khau"),
    ("GET", "/api/toi/khoa"),
    ("POST", "/api/toi/khoa"),
    ("DELETE", "/api/toi/khoa/kk_000000000000"),
    ("POST", "/api/toi/xac-nhan-lai"),
    ("GET", "/api/toi/2fa"),
    ("POST", "/api/toi/2fa/bat-dau"),
    ("POST", "/api/toi/2fa/xac-nhan"),
    ("POST", "/api/toi/2fa/tat"),
    ("POST", "/api/toi/2fa/tao-lai-ma-khoi-phuc"),
];

#[tokio::test]
async fn moi_phuong_thuc_can_phien_hoac_quan_tri_tra_401_khi_thieu_xac_thuc() {
    let tam = ThuMucTam::tao();
    let app = app(&tam.0, &[("WEB2API_ADMIN_KEY", KHOA_QT_GIA)]);
    for &(pp, duong) in QUAN_TRI.iter().chain(CAN_PHIEN.iter()) {
        let (ma, _, _) = goi(&app, yeu_cau(pp, duong), json!({})).await;
        assert_eq!(ma, 401, "{pp} {duong}");
    }
}

#[tokio::test]
async fn thiet_lap_mot_lan_cookie_https_csrf_va_dang_xuat() {
    let tam = ThuMucTam::tao();
    let app = app(&tam.0, &[("WEB2API_ADMIN_KEY", KHOA_QT_GIA), ("WEB2API_PUBLIC_URL", "https://testserver")]);
    let (ma, _, cai_dat) = goi(&app, yeu_cau("GET", "/api/thiet-lap"), Value::Null).await;
    assert_eq!(ma, 200);
    assert_eq!(cai_dat, json!({"can_thiet_lap": true}));

    let mut than = json!({"ten_dang_nhap": "admin-mau", "mat_khau": MK_ADMIN});
    let (ma, _, _) = goi(&app, yeu_cau("POST", "/api/thiet-lap"), than.clone()).await;
    assert_eq!(ma, 401);
    than["ma_thiet_lap"] = json!(KHOA_QT_GIA);
    let (ma, dau, j) = goi(&app, yeu_cau("POST", "/api/thiet-lap"), than.clone()).await;
    assert_eq!(ma, 200);
    assert_eq!(dau[header::CACHE_CONTROL], "no-store");
    let cookie = dau[header::SET_COOKIE].to_str().unwrap();
    let co = cookie.to_ascii_lowercase();
    assert!(cookie.starts_with("__Host-w2a_phien="));
    assert!(co.contains("; httponly") && co.contains("; samesite=strict"));
    assert!(co.contains("; secure") && co.contains("; path=/") && !co.contains("; domain="));
    let cookie = cookie.split(';').next().unwrap();
    let csrf = j["csrf"].as_str().unwrap();

    let (ma, _, _) = goi(&app, yeu_cau("POST", "/api/thiet-lap"), than).await;
    assert_eq!(ma, 409);
    let (ma, _, _) = goi(&app, yeu_cau("POST", "/api/dang-xuat").header(header::COOKIE, cookie), Value::Null).await;
    assert_eq!(ma, 403);
    let csrf_sai = "a".repeat(43);
    let (ma, _, j_csrf) = goi(&app, yeu_cau("POST", "/api/dang-xuat").header(header::COOKIE, cookie)
        .header("x-csrf-token", &csrf_sai), Value::Null).await;
    assert_eq!(ma, 403);
    assert_eq!(j_csrf["error"]["code"], "csrf_token_invalid");
    let (ma, dau, _) = goi(&app, yeu_cau("POST", "/api/dang-xuat").header(header::COOKIE, cookie)
        .header("x-csrf-token", csrf), Value::Null).await;
    assert_eq!(ma, 200);
    let cac_cookie: Vec<&str> = dau
        .get_all(header::SET_COOKIE)
        .iter()
        .map(|v| v.to_str().unwrap())
        .collect();
    assert_eq!(cac_cookie.len(), 2);
    for c in &cac_cookie {
        let low = c.to_ascii_lowercase();
        assert!(low.contains("max-age=0") && low.contains("httponly") && low.contains("samesite=strict") && low.contains("path=/"), "{c}");
        if c.starts_with("__Host-w2a_phien=") {
            assert!(low.contains("; secure"), "{c}");
        }
    }
    let (ma, _, _) = goi(&app, yeu_cau("GET", "/api/toi").header(header::COOKIE, cookie), Value::Null).await;
    assert_eq!(ma, 401);
}

#[tokio::test]
async fn kho_python_w2a1_scrypt_phien_hai_buoc_va_chong_leo_thang_idor() {
    let tam = ThuMucTam::tao();
    let du_lieu = tam.0.join("data");
    let pytest = tam.0.join("pytest");
    fs::create_dir(&du_lieu).unwrap();
    let python_bin = std::env::var_os("PYTHON")
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .or_else(|| {
            let venv = goc_kho().join(".venv/bin/python");
            venv.is_file().then_some(venv)
        })
        .unwrap_or_else(|| PathBuf::from("python3"));
    let python = Command::new(python_bin)
        .current_dir(goc_kho())
        .env("W2A_TEST_XUAT_MAU_RUST", &du_lieu)
        .env("PYTHONDONTWRITEBYTECODE", "1")
        .env("PYTEST_ADDOPTS", format!("--basetemp={}", pytest.display()))
        .args(["-m", "pytest", "test/test_web2api_mau_du_lieu_rust.py", "-q", "-p", "no:cacheprovider"])
        .output().expect("cần môi trường Python kiểm thử của kho");
    assert!(python.status.success(), "tạo dữ liệu mẫu Python thất bại: {}", python.status);
    let mau: Value = serde_json::from_slice(&fs::read(du_lieu.join("mau-test.json")).unwrap()).unwrap();
    let gia_tri = |ten: &str| mau[ten].as_str().unwrap();
    let chinh = (0_u8..32).map(|b| format!("{b:02x}")).collect::<String>();
    let app = app(&du_lieu, &[("WEB2API_KHOA_CHINH", &chinh)]);
    let cookie = format!("w2a_phien={}", gia_tri("token_an"));
    let (ma, _, j) = goi(&app, yeu_cau("GET", "/api/toi").header(header::COOKIE, &cookie), Value::Null).await;
    assert_eq!(ma, 200);
    assert_eq!(j["id"], gia_tri("an_id"));
    assert_eq!(j["vai"], "user");

    for &(pp, duong) in QUAN_TRI.iter().chain(CAN_PHIEN.iter()) {
        let (ma, _, _) = goi(&app, yeu_cau(pp, duong)
            .header(header::AUTHORIZATION, format!("Bearer {}", gia_tri("khoa_khach"))), json!({})).await;
        assert_eq!(ma, 403, "khoá khách {pp} {duong}");
    }
    for &(pp, duong) in QUAN_TRI {
        let (ma, _, _) = goi(&app, yeu_cau(pp, duong).header(header::COOKIE, &cookie)
            .header("x-csrf-token", gia_tri("csrf_an")), json!({})).await;
        assert_eq!(ma, 403, "vai user {pp} {duong}");
    }
    let (ma, _, j_khoa_an) = goi(&app, yeu_cau("GET", "/api/toi/khoa").header(header::COOKIE, &cookie), Value::Null).await;
    assert_eq!(ma, 200);
    assert_eq!(j_khoa_an["khoa"], json!([]));
    let (ma, _, _) = goi(&app, yeu_cau("POST", "/api/toi/xac-nhan-lai")
        .header(header::COOKIE, &cookie).header("x-csrf-token", gia_tri("csrf_an")),
        json!({"mat_khau": "MatKhauAnMau-2026"})).await;
    assert_eq!(ma, 403, "vai user không được xác nhận lại step-up");
    let (ma, _, _) = goi(&app, yeu_cau("DELETE", &format!("/api/toi/khoa/{}", gia_tri("khoa_khach_id")))
        .header(header::COOKIE, &cookie).header("x-csrf-token", gia_tri("csrf_an")), Value::Null).await;
    assert_eq!(ma, 404, "không được thu hồi khoá người khác");
    let (ma, _, _) = goi(&app, yeu_cau("POST", &format!("/api/nguoi-dung/{}/tat-2fa", gia_tri("binh_id")))
        .header(header::COOKIE, &cookie).header("x-csrf-token", gia_tri("csrf_an")), Value::Null).await;
    assert_eq!(ma, 403, "không được sửa hồ sơ người khác");

    // Tạo và thu hồi khoá khách theo đúng trần phạm vi của người dùng thường.
    for pv_vuot in [json!(["*"]), json!(["anh"])] {
        let (ma, _, j_vuot) = goi(&app, yeu_cau("POST", "/api/toi/khoa")
            .header(header::COOKIE, &cookie).header("x-csrf-token", gia_tri("csrf_an")),
            json!({"nhan": "Vuot tran", "pham_vi": pv_vuot})).await;
        assert_eq!(ma, 403);
        assert_eq!(j_vuot["error"]["code"], "insufficient_scope");
    }
    let (ma, dau_tao, j_tao) = goi(&app, yeu_cau("POST", "/api/toi/khoa")
        .header(header::COOKIE, &cookie).header("x-csrf-token", gia_tri("csrf_an")),
        json!({"nhan": "Khoa cua An", "pham_vi": ["chat"]})).await;
    assert_eq!(ma, 200);
    assert_eq!(dau_tao[header::CACHE_CONTROL], "no-store");
    assert!(j_tao["khoa"].get("bam").is_none());
    assert_ne!(j_tao["khoa"]["van_tay"], "?");
    let khoa_an_id = j_tao["khoa"]["id"].as_str().unwrap().to_owned();
    let khoa_an_tho = j_tao["khoa_tho"].as_str().unwrap().to_owned();
    assert!(khoa_an_tho.starts_with("w2a_"));
    let (ma, _, _) = goi(&app, yeu_cau("GET", "/v1/models")
        .header(header::AUTHORIZATION, format!("Bearer {khoa_an_tho}")), Value::Null).await;
    assert_eq!(ma, 200);
    let (ma, _, _) = goi(&app, yeu_cau("GET", "/api/nguoi-dung")
        .header(header::AUTHORIZATION, format!("Bearer {khoa_an_tho}")), Value::Null).await;
    assert_eq!(ma, 403);
    let (ma, _, _) = goi(&app, yeu_cau("DELETE", &format!("/api/toi/khoa/{khoa_an_id}"))
        .header(header::COOKIE, &cookie).header("x-csrf-token", gia_tri("csrf_an")), Value::Null).await;
    assert_eq!(ma, 200);
    let (ma, _, _) = goi(&app, yeu_cau("GET", "/v1/models")
        .header(header::AUTHORIZATION, format!("Bearer {khoa_an_tho}")), Value::Null).await;
    assert_eq!(ma, 401);

    for duong in ["/api/nguoi-dung", "/api/modules"] {
        let (ma, _, j) = goi(&app, yeu_cau("GET", duong)
            .header(header::AUTHORIZATION, format!("Bearer {}", gia_tri("khoa_qt"))), Value::Null).await;
        if duong.ends_with("/modules") {
            assert_eq!(ma, 501);
            assert_eq!(j["error"]["code"], "not_yet_ported");
        } else {
            assert_eq!(ma, 200);
            assert_eq!(j["nguoi_dung"].as_array().unwrap().len(), 3);
        }
    }

    let mut loi_dang_nhap = Vec::new();
    for ten in ["khong-ton-tai", "admin-mau"] {
        let (ma, dau, j) = goi(&app, yeu_cau("POST", "/api/dang-nhap"),
            json!({"ten_dang_nhap": ten, "mat_khau": "MatKhauSaiMau-2026"})).await;
        assert_eq!(ma, 401);
        assert!(dau.get(header::SET_COOKIE).is_none());
        loi_dang_nhap.push(j);
    }
    assert_eq!(loi_dang_nhap[0], loi_dang_nhap[1]);
    assert_eq!(loi_dang_nhap[0]["error"]["code"], "invalid_credentials");

    let (ma, dau, j) = goi(&app, yeu_cau("POST", "/api/dang-nhap"),
        json!({"ten_dang_nhap": "admin-mau", "mat_khau": MK_ADMIN})).await;
    assert_eq!(ma, 401);
    assert_eq!(j["error"]["code"], "can_ma_2fa");
    assert!(dau.get(header::SET_COOKIE).is_none());
    let than = json!({"ve": j["ve"], "ma": gia_tri("ma_khoi_phuc")});
    let (ma, dau, _) = goi(&app, yeu_cau("POST", "/api/dang-nhap/2fa"), than.clone()).await;
    assert_eq!(ma, 200);
    let cookie = dau[header::SET_COOKIE].to_str().unwrap();
    assert!(cookie.starts_with("w2a_phien=") && !cookie.to_ascii_lowercase().contains("; secure"));
    let (ma, _, j) = goi(&app, yeu_cau("POST", "/api/dang-nhap/2fa"), than).await;
    assert_eq!(ma, 401);
    assert_eq!(j["error"]["code"], "ve_khong_hop_le");
}

#[tokio::test]
async fn host_mang_thieu_trung_hong_va_lech_dia_chi_cong_khai_bi_chan() {
    let tam = ThuMucTam::tao();
    let app = app(&tam.0, &[("WEB2API_PUBLIC_URL", "https://may.example")]);
    for (hosts, ma) in [(&[][..], 400), (&["a.example", "a.example"][..], 400),
        (&["a.example:99999"][..], 400), (&["a.example"][..], 421), (&["may.example"][..], 200)]
    {
        let mut req = Request::get("/api/thiet-lap").extension(ConnectInfo(SocketAddr::from((Ipv4Addr::LOCALHOST, 12345))));
        for host in hosts {
            req = req.header(header::HOST, *host);
        }
        let (nhan, dau, _) = ket_qua(&app, req.body(Body::empty()).unwrap()).await;
        assert_eq!(nhan, ma);
        assert_eq!(dau[header::X_CONTENT_TYPE_OPTIONS], "nosniff");
    }

    let req_v6_loopback = Request::get("/health")
        .extension(ConnectInfo(SocketAddr::from((
            std::net::Ipv6Addr::new(0, 0, 0, 0, 0, 0xffff, 0x7f00, 1),
            12345,
        ))))
        .body(Body::empty())
        .unwrap();
    let (ma_v6, _, _) = ket_qua(&app, req_v6_loopback).await;
    assert_eq!(ma_v6, 200);

    let app_khong_public = app(&tam.0, &[]);
    let req_docker = Request::get("/api/thiet-lap")
        .header(header::HOST, "web2api_core:8000")
        .extension(ConnectInfo(SocketAddr::from((Ipv4Addr::LOCALHOST, 12345))))
        .body(Body::empty())
        .unwrap();
    let (ma_docker, _, _) = ket_qua(&app_khong_public, req_docker).await;
    assert_eq!(ma_docker, 200);
}

#[tokio::test]
async fn step_up_admin_bat_bien_admin_cuoi_doi_mat_khau_2fa_va_bo_chan_dang_nhap() {
    let tam = ThuMucTam::tao();
    let app = app(
        &tam.0,
        &[
            ("WEB2API_ADMIN_KEY", KHOA_QT_GIA),
            ("WEB2API_DANG_NHAP_SAI_TOI_DA", "2"),
            ("WEB2API_DANG_NHAP_KHOA_PHUT", "5"),
        ],
    );
    let (ma, dau, j_admin) = goi(
        &app,
        yeu_cau("POST", "/api/thiet-lap"),
        json!({
            "ma_thiet_lap": KHOA_QT_GIA,
            "ten_dang_nhap": "admin-mau",
            "mat_khau": MK_ADMIN,
        }),
    ).await;
    assert_eq!(ma, 200);
    let admin_id = j_admin["nguoi_dung"]["id"].as_str().unwrap().to_owned();
    let csrf_admin = j_admin["csrf"].as_str().unwrap().to_owned();
    let cookie_admin = dau[header::SET_COOKIE].to_str().unwrap().split(';').next().unwrap().to_owned();

    // Trước khi xác nhận lại, các thao tác quản trị nhạy cảm phải trả 403 step_up_required.
    for (pp, duong, than) in [
        ("POST", "/api/nguoi-dung".to_owned(), json!({"vai": "user", "ten_dang_nhap": "user-mau", "mat_khau": "MatKhauUserMau-2026"})),
        ("PATCH", format!("/api/nguoi-dung/{admin_id}"), json!({"bat": false})),
        ("POST", format!("/api/nguoi-dung/{admin_id}/dat-lai-mat-khau"), json!({})),
        ("DELETE", format!("/api/nguoi-dung/{admin_id}"), json!({})),
    ] {
        let (ma, _, j) = goi(&app, yeu_cau(pp, &duong).header(header::COOKIE, &cookie_admin)
            .header("x-csrf-token", &csrf_admin), than).await;
        assert_eq!(ma, 403, "{pp} {duong}");
        assert_eq!(j["error"]["code"], "step_up_required");
    }

    let (ma, _, _) = goi(&app, yeu_cau("POST", "/api/toi/xac-nhan-lai")
        .header(header::COOKIE, &cookie_admin).header("x-csrf-token", &csrf_admin),
        json!({"mat_khau": MK_ADMIN})).await;
    assert_eq!(ma, 200);

    // Bất biến admin cuối cùng.
    for (pp, duong, than) in [
        ("PATCH", format!("/api/nguoi-dung/{admin_id}"), json!({"bat": false})),
        ("PATCH", format!("/api/nguoi-dung/{admin_id}"), json!({"vai": "user"})),
        ("DELETE", format!("/api/nguoi-dung/{admin_id}"), json!({})),
    ] {
        let (ma, _, j) = goi(&app, yeu_cau(pp, &duong).header(header::COOKIE, &cookie_admin)
            .header("x-csrf-token", &csrf_admin), than).await;
        assert_eq!(ma, 409, "{pp} {duong}");
        assert_eq!(j["error"]["code"], "last_admin_invariant");
    }

    // Tạo user thường, đăng nhập 2 phiên, đổi mật khẩu thu hồi phiên khác.
    let (ma, _, _) = goi(&app, yeu_cau("POST", "/api/nguoi-dung")
        .header(header::COOKIE, &cookie_admin).header("x-csrf-token", &csrf_admin),
        json!({"vai": "user", "ten_dang_nhap": "user-mau", "mat_khau": "MatKhauUserMau-2026"})).await;
    assert_eq!(ma, 200);
    let (ma, dau_u1, j_u1) = goi(&app, yeu_cau("POST", "/api/dang-nhap"),
        json!({"ten_dang_nhap": "user-mau", "mat_khau": "MatKhauUserMau-2026"})).await;
    assert_eq!(ma, 200);
    let cookie_u1 = dau_u1[header::SET_COOKIE].to_str().unwrap().split(';').next().unwrap().to_owned();
    let csrf_u1 = j_u1["csrf"].as_str().unwrap().to_owned();
    let (ma, dau_u2, _) = goi(&app, yeu_cau("POST", "/api/dang-nhap"),
        json!({"ten_dang_nhap": "user-mau", "mat_khau": "MatKhauUserMau-2026"})).await;
    assert_eq!(ma, 200);
    let cookie_u2 = dau_u2[header::SET_COOKIE].to_str().unwrap().split(';').next().unwrap().to_owned();

    let (ma, _, _) = goi(&app, yeu_cau("POST", "/api/toi/mat-khau")
        .header(header::COOKIE, &cookie_u1).header("x-csrf-token", &csrf_u1),
        json!({"mat_khau_cu": "MatKhauUserMau-2026", "mat_khau_moi": "MatKhauUserMoi-2026"})).await;
    assert_eq!(ma, 200);
    let (ma, _, _) = goi(&app, yeu_cau("GET", "/api/toi").header(header::COOKIE, &cookie_u1), Value::Null).await;
    assert_eq!(ma, 200);
    let (ma, _, _) = goi(&app, yeu_cau("GET", "/api/toi").header(header::COOKIE, &cookie_u2), Value::Null).await;
    assert_eq!(ma, 401);

    // Luồng 2FA tự phục vụ: trạng thái, bắt đầu và từ chối mã sai.
    let (ma, _, j_2fa) = goi(&app, yeu_cau("GET", "/api/toi/2fa").header(header::COOKIE, &cookie_u1), Value::Null).await;
    assert_eq!(ma, 200);
    assert_eq!(j_2fa["bat"], false);
    let (ma, _, j_bd) = goi(&app, yeu_cau("POST", "/api/toi/2fa/bat-dau")
        .header(header::COOKIE, &cookie_u1).header("x-csrf-token", &csrf_u1),
        json!({"mat_khau": "MatKhauUserMoi-2026"})).await;
    assert_eq!(ma, 200);
    assert!(!j_bd["bi_mat"].as_str().unwrap().is_empty());
    assert!(j_bd["uri"].as_str().unwrap().starts_with("otpauth://totp/"));
    let (ma, _, _) = goi(&app, yeu_cau("POST", "/api/toi/2fa/xac-nhan")
        .header(header::COOKIE, &cookie_u1).header("x-csrf-token", &csrf_u1),
        json!({"ma": "00000a"})).await;
    assert_eq!(ma, 401);

    // Khoá đăng nhập sau 2 lần sai, không lộ trạng thái khoá, rồi bỏ chặn qua API bảo mật.
    for _ in 0..2 {
        let (ma, _, j) = goi(&app, yeu_cau("POST", "/api/dang-nhap"),
            json!({"ten_dang_nhap": "user-mau", "mat_khau": "SaiMatKhauMau-2026"})).await;
        assert_eq!(ma, 401);
        assert_eq!(j["error"]["code"], "invalid_credentials");
    }
    let (ma, _, j_bi_khoa) = goi(&app, yeu_cau("POST", "/api/dang-nhap"),
        json!({"ten_dang_nhap": "user-mau", "mat_khau": "MatKhauUserMoi-2026"})).await;
    assert_eq!(ma, 401);
    assert_eq!(j_bi_khoa["error"]["code"], "invalid_credentials");
    let (ma, _, j_ds_khoa) = goi(&app, yeu_cau("GET", "/api/bao-mat/khoa-dang-nhap")
        .header(header::COOKIE, &cookie_admin), Value::Null).await;
    assert_eq!(ma, 200);
    assert!(j_ds_khoa["khoa"].as_array().unwrap().iter().any(|m| m["ten"] == "user-mau"));
    let (ma, _, j_bo) = goi(&app, yeu_cau("POST", "/api/bao-mat/khoa-dang-nhap/bo-chan")
        .header(header::COOKIE, &cookie_admin).header("x-csrf-token", &csrf_admin),
        json!({"loai": "tai_khoan", "ten": "user-mau"})).await;
    assert_eq!(ma, 200);
    assert!(j_bo["da_bo"].as_u64().unwrap() >= 1);
    let (ma, _, _) = goi(&app, yeu_cau("POST", "/api/dang-nhap"),
        json!({"ten_dang_nhap": "user-mau", "mat_khau": "MatKhauUserMoi-2026"})).await;
    assert_eq!(ma, 200);

    let (ma, _, j_tt) = goi(&app, yeu_cau("GET", "/api/bao-mat/trang-thai")
        .header(header::COOKIE, &cookie_admin), Value::Null).await;
    assert_eq!(ma, 200);
    assert_eq!(j_tt["cong_ip_quan_tri_trong"], true);

    let (ma, _, j_thieu_ten) = goi(&app, yeu_cau("POST", "/api/bao-mat/khoa-dang-nhap/bo-chan")
        .header(header::COOKIE, &cookie_admin).header("x-csrf-token", &csrf_admin),
        json!({"loai": "tai_khoan"})).await;
    assert_eq!(ma, 400);
    assert_eq!(j_thieu_ten["error"]["code"], "invalid_input");

    let (ma, _, j_sai_kieu) = goi(&app, yeu_cau("POST", "/api/bao-mat/khoa-dang-nhap/bo-chan")
        .header(header::COOKIE, &cookie_admin).header("x-csrf-token", &csrf_admin),
        json!({"loai": 123})).await;
    assert_eq!(ma, 400);
    assert_eq!(j_sai_kieu["error"]["code"], "invalid_value");
}

#[tokio::test]
async fn ip_bi_khoa_khong_the_lach_bang_bearer_quan_tri() {
    let tam = ThuMucTam::tao();
    let app = app(&tam.0, &[
        ("WEB2API_ADMIN_KEY", KHOA_QT_GIA),
        ("WEB2API_RL_LOI_XAC_THUC", "1"),
        ("WEB2API_RL_KHOA_GIAY", "60"),
    ]);
    let ip_ngoai = SocketAddr::from((Ipv4Addr::new(203, 0, 113, 10), 23456));
    let tao_yc = || {
        Request::builder().method("GET").uri("/api/nguoi-dung")
            .header(header::HOST, "testserver")
            .extension(ConnectInfo(ip_ngoai))
    };
    for _ in 0..2 {
        let (ma, _, _) = ket_qua(&app, tao_yc()
            .header(header::AUTHORIZATION, "Bearer khoa-sai-mau-0000")
            .body(Body::empty()).unwrap()).await;
        assert_eq!(ma, 401);
    }
    let (ma, _, j) = ket_qua(&app, tao_yc()
        .header(header::AUTHORIZATION, format!("Bearer {KHOA_QT_GIA}"))
        .body(Body::empty()).unwrap()).await;
    assert_eq!(ma, 429);
    assert_eq!(j["error"]["code"], "rate_limit_exceeded");
}

#[tokio::test]
async fn nguoi_dung_cu_thieu_pham_vi_toi_da_khong_ghi_null() {
    let tam = ThuMucTam::tao();
    fs::write(
        tam.0.join("nguoi_dung.json"),
        json!({
            "nguoi_dung": [{
                "id": "nd_cu0000000001",
                "ten_dang_nhap": "admin-cu",
                "vai": "admin",
                "bam_mat_khau": "scrypt$14$8$1$AAAAAAAAAAAAAAAAAAAAAA==$BBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBB=",
                "tao_luc": "2026-01-01T00:00:00+00:00",
                "bat": true
            }]
        })
        .to_string(),
    )
    .unwrap();
    let app = app(&tam.0, &[("WEB2API_ADMIN_KEY", KHOA_QT_GIA)]);
    let (ma, _, _) = goi(&app, yeu_cau("POST", "/api/nguoi-dung")
        .header(header::AUTHORIZATION, format!("Bearer {KHOA_QT_GIA}")),
        json!({"vai": "user", "ten_dang_nhap": "user-moi", "mat_khau": "MatKhauUserMoi-2026"})).await;
    assert_eq!(ma, 200);
    let sau: Value = serde_json::from_slice(&fs::read(tam.0.join("nguoi_dung.json")).unwrap()).unwrap();
    let cu = sau["nguoi_dung"].as_array().unwrap().iter()
        .find(|m| m["id"] == "nd_cu0000000001").unwrap();
    assert!(cu.get("pham_vi_toi_da").is_none(), "{cu}");
}
