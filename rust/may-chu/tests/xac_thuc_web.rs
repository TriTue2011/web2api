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
use base64::{Engine, engine::general_purpose::STANDARD};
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

fn tao_app(du_lieu: &Path, tuy_chon: &[(&str, &str)]) -> Router {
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
    let app = tao_app(&tam.0, &[("WEB2API_ADMIN_KEY", KHOA_QT_GIA)]);
    for &(pp, duong) in QUAN_TRI.iter().chain(CAN_PHIEN.iter()) {
        let (ma, _, _) = goi(&app, yeu_cau(pp, duong), json!({})).await;
        assert_eq!(ma, 401, "{pp} {duong}");
    }
}

#[tokio::test]
async fn thieu_ma_2fa_voi_ve_gia_van_bao_loi_ve() {
    let tam = ThuMucTam::tao();
    let app = tao_app(&tam.0, &[("WEB2API_ADMIN_KEY", KHOA_QT_GIA)]);
    for ve in ["ve-mau".to_owned(), may_chu::kho_web::sinh_token()] {
        let (ma, _, j) = goi(&app, yeu_cau("POST", "/api/dang-nhap/2fa"),
            json!({"ve": ve, "ma": ""})).await;
        assert_eq!(ma, 401);
        assert_eq!(j["error"]["code"], "ve_khong_hop_le");
    }
}

#[tokio::test]
async fn xoa_nguoi_dung_thu_lai_sau_loi_kho_khoa() {
    let tam = ThuMucTam::tao();
    let app = tao_app(&tam.0, &[("WEB2API_ADMIN_KEY", KHOA_QT_GIA)]);
    let quan_tri = |pp: &str, duong: &str| {
        yeu_cau(pp, duong).header(header::AUTHORIZATION, format!("Bearer {KHOA_QT_GIA}"))
    };
    let (ma, _, j) = goi(&app, quan_tri("POST", "/api/nguoi-dung"),
        json!({"ten_dang_nhap": "tai-khoan-mau"})).await;
    assert_eq!(ma, 200);
    let id = j["nguoi_dung"]["id"].as_str().unwrap();
    let duong = format!("/api/nguoi-dung/{id}");
    let (ma, dau, phien) = goi(&app, yeu_cau("POST", "/api/dang-nhap"),
        json!({"ten_dang_nhap": "tai-khoan-mau", "mat_khau": j["mat_khau"]})).await;
    assert_eq!(ma, 200);
    let cookie = dau[header::SET_COOKIE].to_str().unwrap().split(';').next().unwrap();
    let (ma, _, _) = goi(&app, yeu_cau("POST", "/api/toi/khoa")
        .header(header::COOKIE, cookie)
        .header("x-csrf-token", phien["csrf"].as_str().unwrap()), json!({})).await;
    assert_eq!(ma, 200);

    let tep = tam.0.join("khoa_khach.json");
    let cu = fs::read(&tep).unwrap();
    fs::write(&tep, b"{").unwrap();
    let (ma, _, _) = goi(&app, quan_tri("DELETE", &duong), Value::Null).await;
    assert!(ma.is_server_error());
    let (ma, _, ds) = goi(&app, quan_tri("GET", "/api/nguoi-dung"), Value::Null).await;
    assert_eq!(ma, 200);
    assert!(!ds["nguoi_dung"].as_array().unwrap().iter().any(|nd| nd["id"] == id));

    fs::write(&tep, cu).unwrap();
    let (ma, _, j) = goi(&app, quan_tri("DELETE", &duong), Value::Null).await;
    assert_eq!(ma, 200);
    assert_eq!(j["ok"], true);
    let kho: Value = serde_json::from_slice(&fs::read(&tep).unwrap()).unwrap();
    assert!(!kho["khoa"].as_array().unwrap().iter().any(|k| k["chu_id"] == id));
    let (ma, _, _) = goi(&app, yeu_cau("GET", "/api/toi")
        .header(header::COOKIE, cookie), Value::Null).await;
    assert_eq!(ma, 401);
    let (ma, _, j) = goi(&app, quan_tri("DELETE", &duong), Value::Null).await;
    assert_eq!(ma, 404);
    assert_eq!(j["error"]["code"], "user_not_found");
}

/// Giao diện web chỉ gửi cookie phiên. `/v1/models` từng chỉ nhận Bearer → 401 `invalid_api_key` → khung.js
/// chuyển về Đăng nhập → trang Đăng nhập thấy phiên còn sống nên quay lại: vòng lặp nháy (video 22/12).
#[tokio::test]
async fn v1_models_nhan_phien_quan_tri_khong_can_khoa_bearer() {
    let tam = ThuMucTam::tao();
    let app = tao_app(&tam.0, &[("WEB2API_ADMIN_KEY", KHOA_QT_GIA)]);
    let (ma, dau, _) = goi(&app, yeu_cau("POST", "/api/thiet-lap"),
        json!({"ma_thiet_lap": KHOA_QT_GIA, "ten_dang_nhap": "admin-mau", "mat_khau": MK_ADMIN})).await;
    assert_eq!(ma, 200);
    let cookie = dau[header::SET_COOKIE].to_str().unwrap().split(';').next().unwrap().to_owned();
    assert!(cookie.starts_with("w2a_phien="), "{cookie}");

    let (ma, _, j) = goi(&app, yeu_cau("GET", "/v1/models").header(header::COOKIE, &cookie), Value::Null).await;
    assert_eq!(ma, 200, "phiên quản trị hợp lệ phải đọc được danh sách model: {j}");
    assert_eq!(j["object"], "list");

    let (ma, _, j) = goi(&app, yeu_cau("GET", "/v1/models"), Value::Null).await;
    assert_eq!(ma, 401, "không phiên, không khoá vẫn phải bị chặn");
    assert_eq!(j["error"]["code"], "invalid_api_key");

    let (ma, _, _) = goi(&app, yeu_cau("GET", "/v1/models").header(header::COOKIE, "w2a_phien=gia-mao"), Value::Null).await;
    assert_eq!(ma, 401, "cookie phiên giả phải bị chặn");
}

#[tokio::test]
async fn thiet_lap_mot_lan_cookie_https_csrf_va_dang_xuat() {
    let tam = ThuMucTam::tao();
    let app = tao_app(&tam.0, &[("WEB2API_ADMIN_KEY", KHOA_QT_GIA), ("WEB2API_PUBLIC_URL", "https://testserver")]);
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

const MAU_PYTHON_ADMIN_KEY_W2A1_B64: &str =
    "VzJBMQHoaGJezLnowFZ+vBveYi5dRKwhHsz1nXn2m6el5+TEMOLBc6e59q1nVNCmwLMa27tH1KDBmFineoJ6BWFS8uNMSI1go9oo5g==";
const MAU_PYTHON_HAI_BUOC_REL: &str = "bi_mat/2fa/u_nd_b9c40f6f3459.json";
const MAU_PYTHON_HAI_BUOC_W2A1_B64: &str =
    "VzJBMQHMUvT0rT56K7tPc54iUD3W1Mz6/jmV6KVtVHljMv4Rk+Ty5dHkfa5yYN9h6hfzxXnVYrIOOxH97qcJl/3v5UkN8TH8HXwkeoRO4It9DFdCbL5IbqS3k6QzO/+q9pD8vCR5sRv1GKKmhG9uQx8Iu28JbrYbAEgFz+NNP1twDMXVrmKHTjrk6E1udejbv67m4YzoCEukRAF61SDrdyMdSaeALEW1b27F0caOJ/1DyhfTk9Q5oxcrNvIN6ZSOaWs2MQQK4zvbC2E3xc3W0QUsN03Uh381oa5C9Pt9o2+vFYVn29N8VQ8okRWjvn3wwQQq1jlfj58IEJwzYg8xBVDh31YpfAwIOu6N6VQWRdqSAlFI5FELP2GAmksedE9Tf1gKp8+3dIO1g5QS/Sb0DkXnw+olF6HkfPOANgZmcjhhD56I+KFhayVk8lFgy/lPHgxT+euHQIUat418i3/ZP/dN8sVn+6RreOooQ5mrMxLT6mmuNzv4Tc/R23Q/gnIJtRLYu05ukBIC43GItYlFWzvNiOlyOqdTGzyRSOwXb5ehDlp0feweUJMecXMiGeoJp3QAMZqNIZI+qLzseMg8s5T7lu7Jl9dKGi5MZFBJe3cw0wAZp1Q8Vzryqa88EBvncxE4mtxRZdmGLVCveUhmy57pp03XuFrjho/5Y6u7nzSZcpeKFD77NajYqp7YmyF2ehp5cXaW+eL3f+vA5Rbxzru0AvWGS9ENofXVchHTQFW7Njt2dGhQWANOz0/cyrO5Pv33pYoJHlkQWf6QFeREK8sm8B3r88JI9V40q0y2nKhafRTv6bJCvnuoXYej4GRpn4eStwigtoFk266dTnn+F3o7QweD0J3Ozynp3MhfG8cpuQvthexRuPYEUAi8iAMNlw2ilwmTiHqIzOrqSzYGhMz35jbIFvjgC/s3djfNziq60hnSkpLE8hKDYjSSSCvYrU1dLESP2Vj03WkEnWexYbiW3gtuZRgfG4xT2m1LUSYbIvPixbVR2tTVS+GOuxWwmwVuY5ExtElrmi+Zxgd40rjiReovNH1r68irJe+9n1fRCq6QcbBOGVb8fjuJQiksw3lhijBMjwCLzJ6wSweRMJnqbJrXCw6EMIe6Px0/LwIYW1f+CwHiq+I5dsk5mV2gtZRrqd6LXJ7JsT0/6q0XDCaHfthSHbDVEAtG4aB+oXmH1Y/XAlnfVJXdfVZVFar40805/qSMvvYZGJ0=";
const MAU_PYTHON_KHOA_VAN_TAY_B64: &str = "wKnzsrNAhuclAgYp3Nj8xGAMddOyyuzGh7D9cEyPzmo=";

/// Ghi bộ dữ liệu mẫu thật do mã Python (`app/{khoa_khach,kho,nguoi_dung,phien_web,xac_thuc,xac_thuc_2fa}`)
/// sinh ra, dùng dự phòng khi container dựng Rust không cài `pytest`/`fastapi`/`cryptography`.
fn ghi_mau_kho_python_tinh(du_lieu: &Path) {
    let admin_key = STANDARD
        .decode(MAU_PYTHON_ADMIN_KEY_W2A1_B64)
        .expect("giải mã base64 admin_key mẫu Python");
    let hai_buoc = STANDARD
        .decode(MAU_PYTHON_HAI_BUOC_W2A1_B64)
        .expect("giải mã base64 2fa mẫu Python");
    let khoa_van_tay = STANDARD
        .decode(MAU_PYTHON_KHOA_VAN_TAY_B64)
        .expect("giải mã base64 khoa_van_tay mẫu Python");
    may_chu::kho_web::ghi_nguyen_tu(&du_lieu.join("admin_key"), &admin_key).unwrap();
    may_chu::kho_web::ghi_nguyen_tu(&du_lieu.join(MAU_PYTHON_HAI_BUOC_REL), &hai_buoc).unwrap();
    may_chu::kho_web::ghi_nguyen_tu(&du_lieu.join("bi_mat/khoa_van_tay"), &khoa_van_tay).unwrap();

    let nguoi_dung = json!({
        "nguoi_dung": [
            {
                "id": "nd_b9c40f6f3459",
                "ten_dang_nhap": "admin-mau",
                "vai": "admin",
                "bam_mat_khau": "scrypt$14$8$1$doveVHiMk/jL6H93gDrtqw==$FP/1UeO/e6OTUT4/h2rwJg3YCrT97lOHD4D27dERUoI=",
                "bat": true,
                "pham_vi_toi_da": ["*"],
                "tao_luc": "2026-12-19T09:49:44+00:00",
            },
            {
                "id": "nd_348c4c7f0ba4",
                "ten_dang_nhap": "an-mau",
                "vai": "user",
                "bam_mat_khau": "scrypt$14$8$1$quVJT72jfBd1Oq6dby7j3A==$KcuDITzD8UNOhBhZjzo+th+Fyia8rzGOf1vhJe4zHeE=",
                "bat": true,
                "pham_vi_toi_da": ["chat"],
                "tao_luc": "2026-12-19T09:49:45+00:00",
            },
            {
                "id": "nd_a18f92f775d2",
                "ten_dang_nhap": "binh-mau",
                "vai": "user",
                "bam_mat_khau": "scrypt$14$8$1$TIEp7Y+QetdgvhdlJ4Ue9A==$gsXN1ysFcX662Yreej3nebT9TGZvsozBkOw3XflmJFg=",
                "bat": true,
                "pham_vi_toi_da": ["chat"],
                "tao_luc": "2026-12-19T09:49:45+00:00",
            },
        ]
    });
    may_chu::kho_web::ghi_nguyen_tu(
        &du_lieu.join("nguoi_dung.json"),
        nguoi_dung.to_string().as_bytes(),
    )
    .unwrap();

    let khoa_khach = json!({
        "khoa": [
            {
                "id": "kk_cb8c269d69d7",
                "nhan": "Khoá mẫu của Bình",
                "bat": true,
                "pham_vi": ["chat"],
                "chu_id": "nd_a18f92f775d2",
                "tao_luc": "2026-12-19T09:49:45+00:00",
                "dung_cuoi": Value::Null,
                "so_luot": 0,
                "bam": "3cdb9fa74705a00df06733510c781e25f81841566d7a4bd0d34156adba206642",
            },
            {
                "id": "kk_2948244e874e",
                "nhan": "Khoá mẫu hạn chỉ ghi ngày",
                "bat": true,
                "pham_vi": ["chat"],
                "chu_id": "nd_a18f92f775d2",
                "tao_luc": "2026-12-19T09:49:45+00:00",
                "dung_cuoi": Value::Null,
                "so_luot": 0,
                "bam": "e5b7d66639b82662981aeb1e75a0eef445c934d542f6846b7f1c573708e9289a",
                "het_han": "2030-01-01",
            },
        ]
    });
    may_chu::kho_web::ghi_nguyen_tu(
        &du_lieu.join("khoa_khach.json"),
        khoa_khach.to_string().as_bytes(),
    )
    .unwrap();

    let now = may_chu::thoi_gian::unix_now_secs();
    let luc_tao = may_chu::thoi_gian::ghi_iso_utc_secs(now);
    let het_han = may_chu::thoi_gian::ghi_iso_utc_secs(now.saturating_add(7_i64 * 86_400_i64));
    let phien_web = json!({
        "phien": [
            {
                "bam": "62b46e0f1cf3c9f1e1436b6baa158fe0255aa6e08144aa66a200ba3cf0a3610a",
                "nguoi_dung_id": "nd_348c4c7f0ba4",
                "tao_luc": luc_tao.as_str(),
                "dung_cuoi": luc_tao.as_str(),
                "het_han_tuyet_doi": het_han.as_str(),
                "csrf": "N6HFV7M6Cw-qHkOremjYJ5Fa4e3OQhGv-AVUOQrulVk",
            }
        ]
    });
    may_chu::kho_web::ghi_nguyen_tu(
        &du_lieu.join("phien_web.json"),
        phien_web.to_string().as_bytes(),
    )
    .unwrap();

    let nhat_ky = concat!(
        r#"{"luc": "2026-12-19T09:49:45.152231Z", "kenh": "quan_tri", "muc": "thong_tin", "tom_tat": "Tạo khoá khách «Khoá mẫu của Bình» (id: kk_cb8c269d69d7)", "ms": null, "them": {"id_khoa": "kk_cb8c269d69d7", "khoa_van_tay": "77f93b230663f721", "nhan": "Khoá mẫu của Bình", "pham_vi": ["chat"], "chu_id": "nd_a18f92f775d2", "nguoi_thuc_hien": "quan_tri"}, "truoc": "GOC", "bam": "7dc0a1a9afdb3a829058c6d0fe14006f0042d2ffa7ccd44d8861313f0ca6f34f"}"#,
        "\n",
        r#"{"luc": "2026-12-19T09:49:45.154525Z", "kenh": "quan_tri", "muc": "thong_tin", "tom_tat": "Tạo khoá khách «Khoá mẫu hạn chỉ ghi ngày» (id: kk_2948244e874e)", "ms": null, "them": {"id_khoa": "kk_2948244e874e", "khoa_van_tay": "e3f82a8701424c26", "nhan": "Khoá mẫu hạn chỉ ghi ngày", "pham_vi": ["chat"], "chu_id": "nd_a18f92f775d2", "nguoi_thuc_hien": "quan_tri", "het_han": "2030-01-01"}, "truoc": "7dc0a1a9afdb3a829058c6d0fe14006f0042d2ffa7ccd44d8861313f0ca6f34f", "bam": "0fdbd1acfbe189374d7f7528ce67f641c2f666d25991367df7b2b6c4b91f2569"}"#,
        "\n",
    );
    may_chu::kho_web::ghi_nguyen_tu(
        &du_lieu.join("nhat_ky/nhat_ky.jsonl"),
        nhat_ky.as_bytes(),
    )
    .unwrap();

    let mau = json!({
        "khoa_qt": "z3xUC5IGeM4M0Dd5Oo_zaZ2G-VTiOyn_lqIAnJ4OgHk",
        "khoa_khach": "w2a_iJnRF91aKgTFd0LTfiMDjOTlO5Qz1UWF0wHFe9ieMfs",
        "khoa_khach_id": "kk_cb8c269d69d7",
        "khoa_khach_ngay": "w2a__dOSgrjBmH1OmAJCXaS-bO5bdC3sb6kmtT3lJz0JUsw",
        "khoa_khach_ngay_id": "kk_2948244e874e",
        "an_id": "nd_348c4c7f0ba4",
        "binh_id": "nd_a18f92f775d2",
        "token_an": "phien-mau-cua-an-00000000000000000000000001",
        "csrf_an": "N6HFV7M6Cw-qHkOremjYJ5Fa4e3OQhGv-AVUOQrulVk",
        "ma_khoi_phuc": "dpuy-5yvm-4z6g-xr55",
    });
    may_chu::kho_web::ghi_nguyen_tu(
        &du_lieu.join("mau-test.json"),
        mau.to_string().as_bytes(),
    )
    .unwrap();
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
    let python = Command::new(&python_bin)
        .current_dir(goc_kho())
        .env("W2A_TEST_XUAT_MAU_RUST", &du_lieu)
        .env("PYTHONDONTWRITEBYTECODE", "1")
        .env("PYTEST_ADDOPTS", format!("--basetemp={}", pytest.display()))
        .args(["-m", "pytest", "test/test_web2api_mau_du_lieu_rust.py", "-q", "-p", "no:cacheprovider"])
        .output();
    match python {
        Ok(out) if out.status.success() => {}
        Ok(out) => {
            let stdout = String::from_utf8_lossy(&out.stdout);
            let stderr = String::from_utf8_lossy(&out.stderr);
            if stdout.contains("No module named") || stderr.contains("No module named") {
                ghi_mau_kho_python_tinh(&du_lieu);
            } else {
                panic!(
                    "tạo dữ liệu mẫu Python thất bại ({}):\nstdout:\n{}\nstderr:\n{}",
                    out.status, stdout, stderr
                );
            }
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            ghi_mau_kho_python_tinh(&du_lieu);
        }
        Err(e) => panic!("không gọi được Python kiểm thử ({}): {e}", python_bin.display()),
    }
    let mau: Value = serde_json::from_slice(&fs::read(du_lieu.join("mau-test.json")).unwrap()).unwrap();
    let gia_tri = |ten: &str| mau[ten].as_str().unwrap();
    let chinh = (0_u8..32).map(|b| format!("{b:02x}")).collect::<String>();
    let app = tao_app(&du_lieu, &[("WEB2API_KHOA_CHINH", &chinh)]);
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

    // Tương thích hạn khoá chỉ ghi ngày (YYYY-MM-DD, đầu ngày UTC).
    let (ma, _, _) = goi(&app, yeu_cau("GET", "/v1/models")
        .header(header::AUTHORIZATION, format!("Bearer {}", gia_tri("khoa_khach_ngay"))), Value::Null).await;
    assert_eq!(ma, 200, "khoá Python lưu het_han dạng chỉ ngày phải được chấp nhận");
    let (ma, _, j_ngay) = goi(&app, yeu_cau("POST", "/api/toi/khoa")
        .header(header::COOKIE, &cookie).header("x-csrf-token", gia_tri("csrf_an")),
        json!({"nhan": "Khoa han ngay", "pham_vi": ["chat"], "het_han": "2030-01-01"})).await;
    assert_eq!(ma, 200);
    assert_eq!(j_ngay["khoa"]["het_han"], "2030-01-01");
    let khoa_ngay_tho = j_ngay["khoa_tho"].as_str().unwrap().to_owned();
    let (ma, _, _) = goi(&app, yeu_cau("GET", "/v1/models")
        .header(header::AUTHORIZATION, format!("Bearer {khoa_ngay_tho}")), Value::Null).await;
    assert_eq!(ma, 200);
    let (ma, _, j_cu) = goi(&app, yeu_cau("POST", "/api/toi/khoa")
        .header(header::COOKIE, &cookie).header("x-csrf-token", gia_tri("csrf_an")),
        json!({"nhan": "Khoa han qua khu", "pham_vi": ["chat"], "het_han": "2020-01-01"})).await;
    assert_eq!(ma, 200);
    let khoa_cu_tho = j_cu["khoa_tho"].as_str().unwrap().to_owned();
    let (ma, _, _) = goi(&app, yeu_cau("GET", "/v1/models")
        .header(header::AUTHORIZATION, format!("Bearer {khoa_cu_tho}")), Value::Null).await;
    assert_eq!(ma, 401);
    let (ma, _, j_hong) = goi(&app, yeu_cau("POST", "/api/toi/khoa")
        .header(header::COOKIE, &cookie).header("x-csrf-token", gia_tri("csrf_an")),
        json!({"nhan": "Khoa ngay hong", "pham_vi": ["chat"], "het_han": "2030-02-29"})).await;
    assert_eq!(ma, 400);
    assert_eq!(j_hong["error"]["code"], "invalid_value");
    for nam_khong in ["0000-01-01", "0000-01-01T00:00:00Z"] {
        let (ma, _, j_nam_khong) = goi(&app, yeu_cau("POST", "/api/toi/khoa")
            .header(header::COOKIE, &cookie).header("x-csrf-token", gia_tri("csrf_an")),
            json!({"nhan": "Khoa nam khong", "pham_vi": ["chat"], "het_han": nam_khong})).await;
        assert_eq!(ma, 400, "{nam_khong}");
        assert_eq!(j_nam_khong["error"]["code"], "invalid_value", "{nam_khong}");
    }

    for duong in ["/api/nguoi-dung", "/api/modules", "/api/chua-chuyen-test"] {
        let (ma, _, j) = goi(&app, yeu_cau("GET", duong)
            .header(header::AUTHORIZATION, format!("Bearer {}", gia_tri("khoa_qt"))), Value::Null).await;
        if duong.ends_with("/modules") {
            assert_eq!(ma, 200);
            assert!(j["modules"].is_array());
        } else if duong.ends_with("/chua-chuyen-test") {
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
    let app = tao_app(&tam.0, &[("WEB2API_PUBLIC_URL", "https://may.example")]);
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

    let app_khong_public = tao_app(&tam.0, &[]);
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
    let app = tao_app(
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
async fn cau_hinh_nang_cap_tin_proxy_nhan_https_tu_proxy_khac_container() {
    let tam = ThuMucTam::tao();
    let peer_ngoai = SocketAddr::from((Ipv4Addr::new(198, 51, 100, 2), 44321));
    let yc_tu = |pp: &str, duong: &str, peer: SocketAddr| {
        Request::builder()
            .method(pp)
            .uri(duong)
            .header(header::HOST, "testserver")
            .extension(ConnectInfo(peer))
    };

    // Cấu hình nâng cấp Python cũ: chỉ bật WEB2API_TIN_PROXY=1, chưa đặt WEB2API_TRUST_PROXY hay URL công khai.
    let app_tin = tao_app(&tam.0, &[("WEB2API_ADMIN_KEY", KHOA_QT_GIA), ("WEB2API_TIN_PROXY", "1")]);
    let (ma, dau, _) = goi(
        &app_tin,
        yc_tu("POST", "/api/thiet-lap", peer_ngoai).header("x-forwarded-proto", "https"),
        json!({"ma_thiet_lap": KHOA_QT_GIA, "ten_dang_nhap": "admin-mau", "mat_khau": MK_ADMIN}),
    ).await;
    assert_eq!(ma, 200);
    let cookie = dau[header::SET_COOKIE].to_str().unwrap();
    let low = cookie.to_ascii_lowercase();
    assert!(cookie.starts_with("__Host-w2a_phien="), "{cookie}");
    assert!(low.contains("; secure") && low.contains("; httponly") && low.contains("; path=/") && low.contains("; samesite=strict"), "{cookie}");
    let cookie_pair = cookie.split(';').next().unwrap().to_owned();

    let (ma, _, _) = ket_qua(
        &app_tin,
        yc_tu("GET", "/api/toi", peer_ngoai)
            .header(header::COOKIE, &cookie_pair)
            .header("x-forwarded-proto", "https")
            .body(Body::empty()).unwrap(),
    ).await;
    assert_eq!(ma, 200);

    let (ma, _, _) = ket_qua(
        &app_tin,
        yc_tu("GET", "/api/toi", peer_ngoai)
            .header(header::COOKIE, &cookie_pair)
            .header("x-forwarded-proto", "http, https")
            .body(Body::empty()).unwrap(),
    ).await;
    assert_eq!(ma, 401, "X-Forwarded-Proto mơ hồ không được coi là HTTPS");

    // Khi tắt WEB2API_TIN_PROXY phải bỏ qua X-Forwarded-Proto.
    let app_tat = tao_app(&tam.0, &[("WEB2API_ADMIN_KEY", KHOA_QT_GIA)]);
    let (ma, dau_tat, _) = goi(
        &app_tat,
        yc_tu("POST", "/api/dang-nhap", peer_ngoai).header("x-forwarded-proto", "https"),
        json!({"ten_dang_nhap": "admin-mau", "mat_khau": MK_ADMIN}),
    ).await;
    assert_eq!(ma, 200);
    let cookie_tat = dau_tat[header::SET_COOKIE].to_str().unwrap();
    assert!(cookie_tat.starts_with("w2a_phien=") && !cookie_tat.to_ascii_lowercase().contains("; secure"));

    // Khi đã đặt WEB2API_TRUST_PROXY thì chỉ tin X-Forwarded-Proto từ loopback hoặc CIDR tin cậy.
    let app_cidr = tao_app(&tam.0, &[
        ("WEB2API_ADMIN_KEY", KHOA_QT_GIA),
        ("WEB2API_TIN_PROXY", "1"),
        ("WEB2API_TRUST_PROXY", "203.0.113.0/24"),
    ]);
    let (ma, dau_la, _) = goi(
        &app_cidr,
        yc_tu("POST", "/api/dang-nhap", peer_ngoai).header("x-forwarded-proto", "https"),
        json!({"ten_dang_nhap": "admin-mau", "mat_khau": MK_ADMIN}),
    ).await;
    assert_eq!(ma, 200);
    let cookie_la = dau_la[header::SET_COOKIE].to_str().unwrap();
    assert!(cookie_la.starts_with("w2a_phien=") && !cookie_la.to_ascii_lowercase().contains("; secure"));

    let peer_tin = SocketAddr::from((Ipv4Addr::new(203, 0, 113, 2), 44322));
    let (ma, dau_tin, _) = goi(
        &app_cidr,
        yc_tu("POST", "/api/dang-nhap", peer_tin).header("x-forwarded-proto", "https"),
        json!({"ten_dang_nhap": "admin-mau", "mat_khau": MK_ADMIN}),
    ).await;
    assert_eq!(ma, 200);
    let cookie_tin = dau_tin[header::SET_COOKIE].to_str().unwrap();
    assert!(cookie_tin.starts_with("__Host-w2a_phien=") && cookie_tin.to_ascii_lowercase().contains("; secure"));
}

#[tokio::test]
async fn sai_cung_mot_khoa_bearer_chi_khoa_cap_khong_chan_khoa_dung() {
    let tam = ThuMucTam::tao();
    let app = tao_app(&tam.0, &[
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
    let (ma, dau, j) = ket_qua(&app, tao_yc()
        .header(header::AUTHORIZATION, "Bearer khoa-sai-mau-0000")
        .body(Body::empty()).unwrap()).await;
    assert_eq!(ma, 429);
    assert_eq!(j["error"]["code"], "rate_limit_exceeded");
    assert!(dau.get(header::RETRY_AFTER).is_some());

    let (ma, _, _) = ket_qua(&app, tao_yc()
        .header(header::AUTHORIZATION, format!("Bearer {KHOA_QT_GIA}"))
        .body(Body::empty()).unwrap()).await;
    assert_eq!(ma, 200, "sai lặp một khoá không được khoá khoá quản trị đúng cùng IP");

    let (ma, _, _) = ket_qua(&app, tao_yc()
        .header(header::AUTHORIZATION, "Bearer khoa-sai-khac-0001")
        .body(Body::empty()).unwrap()).await;
    assert_eq!(ma, 401, "chưa vượt ngưỡng khoá sai riêng biệt thì chưa khoá cả IP");
}

#[tokio::test]
async fn ip_bi_khoa_khong_the_lach_bang_bearer_quan_tri() {
    let tam = ThuMucTam::tao();
    let app = tao_app(&tam.0, &[
        ("WEB2API_ADMIN_KEY", KHOA_QT_GIA),
        ("WEB2API_RL_LOI_XAC_THUC", "30"),
        ("WEB2API_RL_KHOA_GIAY", "60"),
    ]);
    let ip_do = SocketAddr::from((Ipv4Addr::new(203, 0, 113, 11), 23456));
    let ip_khac = SocketAddr::from((Ipv4Addr::new(203, 0, 113, 12), 23456));
    let ip_tin = SocketAddr::from((Ipv4Addr::new(203, 0, 113, 13), 23456));
    let tao_yc = |ip: SocketAddr| {
        Request::builder().method("GET").uri("/api/nguoi-dung")
            .header(header::HOST, "testserver")
            .extension(ConnectInfo(ip))
    };

    for i in 0..11_u32 {
        let (ma, _, _) = ket_qua(&app, tao_yc(ip_do)
            .header(header::AUTHORIZATION, format!("Bearer khoa-do-{i:02}"))
            .body(Body::empty()).unwrap()).await;
        assert_eq!(ma, 401, "khoá sai riêng biệt thứ {i}");
    }
    let (ma, dau, j) = ket_qua(&app, tao_yc(ip_do)
        .header(header::AUTHORIZATION, format!("Bearer {KHOA_QT_GIA}"))
        .body(Body::empty()).unwrap()).await;
    assert_eq!(ma, 429, "khoá quản trị chưa tin cậy từ IP đang bị khoá phải nhận 429");
    assert_eq!(j["error"]["code"], "rate_limit_exceeded");
    assert!(dau.get(header::RETRY_AFTER).is_some());

    let (ma, _, _) = ket_qua(&app, tao_yc(ip_khac)
        .header(header::AUTHORIZATION, format!("Bearer {KHOA_QT_GIA}"))
        .body(Body::empty()).unwrap()).await;
    assert_eq!(ma, 200, "IP khác không bị ảnh hưởng");

    // Khoá đã xác thực thành công từ IP này không bị khoá lây khi kẻ khác dò nhiều khoá sai.
    let (ma, _, _) = ket_qua(&app, tao_yc(ip_tin)
        .header(header::AUTHORIZATION, format!("Bearer {KHOA_QT_GIA}"))
        .body(Body::empty()).unwrap()).await;
    assert_eq!(ma, 200);
    for i in 0..11_u32 {
        let (ma, _, _) = ket_qua(&app, tao_yc(ip_tin)
            .header(header::AUTHORIZATION, format!("Bearer khoa-tin-do-{i:02}"))
            .body(Body::empty()).unwrap()).await;
        assert_eq!(ma, 401);
    }
    let (ma, _, _) = ket_qua(&app, tao_yc(ip_tin)
        .header(header::AUTHORIZATION, "Bearer khoa-tin-do-11")
        .body(Body::empty()).unwrap()).await;
    assert_eq!(ma, 429);
    let (ma, _, _) = ket_qua(&app, tao_yc(ip_tin)
        .header(header::AUTHORIZATION, format!("Bearer {KHOA_QT_GIA}"))
        .body(Body::empty()).unwrap()).await;
    assert_eq!(ma, 200, "khoá đã tin cậy từ IP này vẫn đi qua được");
}

#[tokio::test]
async fn canh_bao_dang_nhap_thiet_bi_moi_va_sau_nhieu_lan_sai() {
    let tam = ThuMucTam::tao();
    let app = tao_app(&tam.0, &[
        ("WEB2API_ADMIN_KEY", KHOA_QT_GIA),
        ("WEB2API_TRUST_PROXY", "127.0.0.1"),
    ]);
    let (ma, _, _) = goi(
        &app,
        yeu_cau("POST", "/api/thiet-lap"),
        json!({"ma_thiet_lap": KHOA_QT_GIA, "ten_dang_nhap": "admin-mau", "mat_khau": MK_ADMIN}),
    ).await;
    assert_eq!(ma, 200);

    let doc_canh_bao = || -> Vec<Value> {
        let raw = fs::read_to_string(tam.0.join("nhat_ky").join("nhat_ky.jsonl")).unwrap_or_default();
        raw.lines()
            .filter(|dong| !dong.trim().is_empty())
            .map(|dong| serde_json::from_str::<Value>(dong).unwrap())
            .filter(|rec| rec["kenh"] == "quan_tri" && rec["muc"] == "canh_bao")
            .collect()
    };

    let (ma, _, _) = goi(
        &app,
        yeu_cau("POST", "/api/dang-nhap")
            .header("x-forwarded-for", "198.51.100.10")
            .header(header::USER_AGENT, "TrinhDuyetMoi-Nv57/1.0"),
        json!({"ten_dang_nhap": "admin-mau", "mat_khau": MK_ADMIN}),
    ).await;
    assert_eq!(ma, 200);
    let cb1 = doc_canh_bao();
    assert!(!cb1.is_empty(), "đăng nhập từ thiết bị/IP mới phải ghi cảnh báo");
    let moi1 = cb1.last().unwrap();
    let tom_tat1 = moi1["tom_tat"].as_str().unwrap();
    assert!(tom_tat1.contains("thiết bị/IP chưa từng thấy") && tom_tat1.contains("admin-mau"), "{tom_tat1}");
    assert!(!moi1.to_string().contains(MK_ADMIN));
    assert_eq!(moi1["truoc"].as_str(), Some("GOC"));
    let bam1 = moi1["bam"].as_str().unwrap();
    assert_eq!(bam1.len(), 64);

    let so_sau_lan_1 = cb1.len();
    let (ma, _, _) = goi(
        &app,
        yeu_cau("POST", "/api/dang-nhap")
            .header("x-forwarded-for", "198.51.100.10")
            .header(header::USER_AGENT, "TrinhDuyetMoi-Nv57/1.0"),
        json!({"ten_dang_nhap": "admin-mau", "mat_khau": MK_ADMIN}),
    ).await;
    assert_eq!(ma, 200);
    assert_eq!(doc_canh_bao().len(), so_sau_lan_1, "thiết bị đã biết không cảnh báo lại");

    let mk_sai = "SaiMatKhauCanhBao-2026";
    for _ in 0..3 {
        let (ma, _, _) = goi(
            &app,
            yeu_cau("POST", "/api/dang-nhap")
                .header("x-forwarded-for", "198.51.100.10")
                .header(header::USER_AGENT, "TrinhDuyetMoi-Nv57/1.0"),
            json!({"ten_dang_nhap": "admin-mau", "mat_khau": mk_sai}),
        ).await;
        assert_eq!(ma, 401);
    }
    let truoc_dung = doc_canh_bao().len();
    let (ma, _, _) = goi(
        &app,
        yeu_cau("POST", "/api/dang-nhap")
            .header("x-forwarded-for", "198.51.100.10")
            .header(header::USER_AGENT, "TrinhDuyetMoi-Nv57/1.0"),
        json!({"ten_dang_nhap": "admin-mau", "mat_khau": MK_ADMIN}),
    ).await;
    assert_eq!(ma, 200);
    let cb2 = doc_canh_bao();
    assert!(cb2.len() > truoc_dung, "đăng nhập đúng sau 3 lần sai phải ghi cảnh báo");
    let moi2 = cb2.last().unwrap();
    let tom_tat2 = moi2["tom_tat"].as_str().unwrap();
    assert!(tom_tat2.contains("sau 3 lần đăng nhập thất bại") && tom_tat2.contains("admin-mau"), "{tom_tat2}");
    let chuoi_moi2 = moi2.to_string();
    assert!(!chuoi_moi2.contains(MK_ADMIN) && !chuoi_moi2.contains(mk_sai));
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
    let app = tao_app(&tam.0, &[("WEB2API_ADMIN_KEY", KHOA_QT_GIA)]);
    let (ma, _, _) = goi(&app, yeu_cau("POST", "/api/nguoi-dung")
        .header(header::AUTHORIZATION, format!("Bearer {KHOA_QT_GIA}")),
        json!({"vai": "user", "ten_dang_nhap": "user-moi", "mat_khau": "MatKhauUserMoi-2026"})).await;
    assert_eq!(ma, 200);
    let sau: Value = serde_json::from_slice(&fs::read(tam.0.join("nguoi_dung.json")).unwrap()).unwrap();
    let cu = sau["nguoi_dung"].as_array().unwrap().iter()
        .find(|m| m["id"] == "nd_cu0000000001").unwrap();
    assert!(cu.get("pham_vi_toi_da").is_none(), "{cu}");
}

#[tokio::test]
async fn proxy_tin_cay_xfp_mau_thuan_tu_choi_cap_phien() {
    let tam = ThuMucTam::tao();
    let peer_ngoai = SocketAddr::from((Ipv4Addr::new(198, 51, 100, 2), 44321));
    let yc_tu = |pp: &str, duong: &str, peer: SocketAddr| {
        Request::builder()
            .method(pp)
            .uri(duong)
            .header(header::HOST, "testserver")
            .extension(ConnectInfo(peer))
    };

    // Chưa đặt URL công khai, bật WEB2API_TIN_PROXY=1: X-Forwarded-Proto mơ hồ phải bị từ chối khi cấp phiên.
    let app_tin = tao_app(&tam.0, &[("WEB2API_ADMIN_KEY", KHOA_QT_GIA), ("WEB2API_TIN_PROXY", "1")]);
    let (ma, dau, j) = goi(
        &app_tin,
        yc_tu("POST", "/api/thiet-lap", peer_ngoai).header("x-forwarded-proto", "http, https"),
        json!({"ma_thiet_lap": KHOA_QT_GIA, "ten_dang_nhap": "admin-mau", "mat_khau": MK_ADMIN}),
    ).await;
    assert_eq!(ma, 400);
    assert!(dau.get(header::SET_COOKIE).is_none());
    assert_eq!(j["error"]["code"], "invalid_forwarded_proto");

    // Thiết lập hợp lệ rồi thử đăng nhập đúng với các dạng X-Forwarded-Proto mơ hồ/lạ.
    let (ma, _, _) = goi(
        &app_tin,
        yc_tu("POST", "/api/thiet-lap", peer_ngoai).header("x-forwarded-proto", "https"),
        json!({"ma_thiet_lap": KHOA_QT_GIA, "ten_dang_nhap": "admin-mau", "mat_khau": MK_ADMIN}),
    ).await;
    assert_eq!(ma, 200);

    for (mo_ta, yc) in [
        ("gop_mau_thuan", yc_tu("POST", "/api/dang-nhap", peer_ngoai).header("x-forwarded-proto", "http, https")),
        (
            "hai_header_mau_thuan",
            yc_tu("POST", "/api/dang-nhap", peer_ngoai)
                .header("x-forwarded-proto", "https")
                .header("x-forwarded-proto", "http"),
        ),
        ("giao_thuc_la", yc_tu("POST", "/api/dang-nhap", peer_ngoai).header("x-forwarded-proto", "ftp")),
        ("phan_tu_rong_cuoi", yc_tu("POST", "/api/dang-nhap", peer_ngoai).header("x-forwarded-proto", "http,")),
        ("phan_tu_rong_dau", yc_tu("POST", "/api/dang-nhap", peer_ngoai).header("x-forwarded-proto", ",http")),
        ("phan_tu_rong_giua", yc_tu("POST", "/api/dang-nhap", peer_ngoai).header("x-forwarded-proto", "https, , https")),
        ("header_rong", yc_tu("POST", "/api/dang-nhap", peer_ngoai).header("x-forwarded-proto", "")),
    ] {
        let (ma, dau, j) = goi(
            &app_tin,
            yc,
            json!({"ten_dang_nhap": "admin-mau", "mat_khau": MK_ADMIN}),
        ).await;
        assert_eq!(ma, 400, "{mo_ta}");
        assert!(dau.get(header::SET_COOKIE).is_none(), "{mo_ta}");
        assert_eq!(j["error"]["code"], "invalid_forwarded_proto", "{mo_ta}");
    }

    // Khi đã giới hạn WEB2API_TRUST_PROXY: chỉ từ chối peer tin cậy, bỏ qua header từ peer lạ.
    let app_cidr = tao_app(&tam.0, &[
        ("WEB2API_ADMIN_KEY", KHOA_QT_GIA),
        ("WEB2API_TIN_PROXY", "1"),
        ("WEB2API_TRUST_PROXY", "203.0.113.0/24"),
    ]);
    let peer_tin = SocketAddr::from((Ipv4Addr::new(203, 0, 113, 2), 44322));
    let (ma, dau, j) = goi(
        &app_cidr,
        yc_tu("POST", "/api/dang-nhap", peer_tin).header("x-forwarded-proto", "http, https"),
        json!({"ten_dang_nhap": "admin-mau", "mat_khau": MK_ADMIN}),
    ).await;
    assert_eq!(ma, 400);
    assert!(dau.get(header::SET_COOKIE).is_none());
    assert_eq!(j["error"]["code"], "invalid_forwarded_proto");

    let (ma, dau_la, _) = goi(
        &app_cidr,
        yc_tu("POST", "/api/dang-nhap", peer_ngoai).header("x-forwarded-proto", "http, https"),
        json!({"ten_dang_nhap": "admin-mau", "mat_khau": MK_ADMIN}),
    ).await;
    assert_eq!(ma, 200);
    let cookie_la = dau_la[header::SET_COOKIE].to_str().unwrap();
    assert!(cookie_la.starts_with("w2a_phien=") && !cookie_la.to_ascii_lowercase().contains("; secure"));

    // Khi đã đặt URL công khai HTTPS khớp Host thì vẫn cấp cookie Secure.
    let app_url = tao_app(&tam.0, &[
        ("WEB2API_ADMIN_KEY", KHOA_QT_GIA),
        ("WEB2API_TIN_PROXY", "1"),
        ("WEB2API_PUBLIC_URL", "https://testserver"),
    ]);
    let (ma, dau_url, _) = goi(
        &app_url,
        yc_tu("POST", "/api/dang-nhap", peer_ngoai).header("x-forwarded-proto", "http, https"),
        json!({"ten_dang_nhap": "admin-mau", "mat_khau": MK_ADMIN}),
    ).await;
    assert_eq!(ma, 200);
    let cookie_url = dau_url[header::SET_COOKIE].to_str().unwrap();
    assert!(cookie_url.starts_with("__Host-w2a_phien=") && cookie_url.to_ascii_lowercase().contains("; secure"));
}

#[tokio::test]
async fn dang_nhap_that_bai_che_bi_mat_trong_nhat_ky() {
    let tam = ThuMucTam::tao();
    let app = tao_app(&tam.0, &[
        ("WEB2API_ADMIN_KEY", KHOA_QT_GIA),
        ("WEB2API_RL_LOI_XAC_THUC", "0"),
        ("WEB2API_DANG_NHAP_SAI_TOI_DA", "100"),
        ("WEB2API_DANG_NHAP_TOAN_CUC_SAI_TOI_DA", "100"),
    ]);
    let khoa_sk = "sk-lan-0000000000000000000000000000xyzw";
    let khoa_ngan = "WEB2API_X";
    let khoa_giong_env = "WEB2API_NHAT_KY_TOI_DA_MB";
    for ten in [khoa_sk, KHOA_QT_GIA, khoa_ngan, khoa_giong_env] {
        let (ma, _, _) = goi(
            &app,
            yeu_cau("POST", "/api/dang-nhap"),
            json!({"ten_dang_nhap": ten, "mat_khau": "SaiMatKhauMau-2026"}),
        ).await;
        assert_eq!(ma, 401);
    }

    let tam_cach = ThuMucTam::tao();
    let khoa_co_cach = "khoa qt gia co cach 4321";
    let app_cach = tao_app(&tam_cach.0, &[
        ("WEB2API_ADMIN_KEY", khoa_co_cach),
        ("WEB2API_RL_LOI_XAC_THUC", "0"),
    ]);
    let (ma, _, _) = goi(
        &app_cach,
        yeu_cau("POST", "/api/dang-nhap"),
        json!({"ten_dang_nhap": khoa_co_cach, "mat_khau": "SaiMatKhauMau-2026"}),
    ).await;
    assert_eq!(ma, 401);

    let doc_nhat_ky = |dir: &Path| -> Vec<Value> {
        fs::read_to_string(dir.join("nhat_ky").join("nhat_ky.jsonl"))
            .unwrap()
            .lines()
            .filter(|d| !d.trim().is_empty())
            .map(|d| serde_json::from_str::<Value>(d).unwrap())
            .collect()
    };

    let ds = doc_nhat_ky(&tam.0);
    assert_eq!(ds.len(), 4);
    for (rec, khoa, tien_to, duoi) in [
        (&ds[0], khoa_sk, "sk-lan-", "xyzw"),
        (&ds[1], KHOA_QT_GIA, "AIzaSyKIEMNGHIEM", "0009"),
        (&ds[2], khoa_ngan, "WEB2API_", "_X"),
        (&ds[3], khoa_giong_env, "WEB2API_NHAT_KY", "DA_MB"),
    ] {
        let tom_tat = rec["tom_tat"].as_str().unwrap();
        let ten_log = rec["them"]["ten_dang_nhap"].as_str().unwrap();
        assert!(!tom_tat.contains(khoa) && !tom_tat.contains(tien_to) && !tom_tat.contains(duoi), "{tom_tat}");
        assert!(!ten_log.contains(khoa) && !ten_log.contains(tien_to) && !ten_log.contains(duoi), "{ten_log}");
        assert!(tom_tat.contains("«…»"), "{tom_tat}");
        assert_eq!(ten_log, "…");
    }

    let ds_cach = doc_nhat_ky(&tam_cach.0);
    assert_eq!(ds_cach.len(), 1);
    let tom_tat = ds_cach[0]["tom_tat"].as_str().unwrap();
    let ten_log = ds_cach[0]["them"]["ten_dang_nhap"].as_str().unwrap();
    assert!(!tom_tat.contains(khoa_co_cach) && !tom_tat.contains("khoa qt gia") && !tom_tat.contains("4321"), "{tom_tat}");
    assert!(!ten_log.contains(khoa_co_cach) && !ten_log.contains("khoa qt gia") && !ten_log.contains("4321"), "{ten_log}");
    assert!(tom_tat.contains("«…»"), "{tom_tat}");
    assert_eq!(ten_log, "…");

    // Tài khoản thật đã tra được trong kho vẫn ghi định danh chuẩn của tài khoản khi sai mật khẩu.
    let (ma, _, _) = goi(
        &app,
        yeu_cau("POST", "/api/thiet-lap"),
        json!({"ma_thiet_lap": KHOA_QT_GIA, "ten_dang_nhap": "admin-mau", "mat_khau": MK_ADMIN}),
    ).await;
    assert_eq!(ma, 200);
    let (ma, _, _) = goi(
        &app,
        yeu_cau("POST", "/api/dang-nhap"),
        json!({"ten_dang_nhap": "admin-mau", "mat_khau": "SaiMatKhauMau-2026"}),
    ).await;
    assert_eq!(ma, 401);
    let ds_sau = doc_nhat_ky(&tam.0);
    let rec_that = ds_sau.last().unwrap();
    let tom_tat_that = rec_that["tom_tat"].as_str().unwrap();
    let ten_log_that = rec_that["them"]["ten_dang_nhap"].as_str().unwrap();
    assert_eq!(ten_log_that, "admin-mau");
    assert!(tom_tat_that.contains("Đăng nhập thất bại") && tom_tat_that.contains("«admin-mau»"), "{tom_tat_that}");
    assert!(!tom_tat_that.contains("SaiMatKhauMau-2026"), "{tom_tat_that}");
}

#[tokio::test]
async fn nhat_ky_xoay_vong_theo_tran_mb_va_giu_chuoi_bam() {
    use std::collections::BTreeMap;

    let tam = ThuMucTam::tao();
    let app = tao_app(&tam.0, &[
        ("WEB2API_ADMIN_KEY", KHOA_QT_GIA),
        ("WEB2API_NHAT_KY_TOI_DA_MB", "0.001"),
        ("WEB2API_RL_LOI_XAC_THUC", "0"),
        ("WEB2API_DANG_NHAP_SAI_TOI_DA", "100"),
        ("WEB2API_DANG_NHAP_TOAN_CUC_SAI_TOI_DA", "100"),
    ]);
    for i in 0..6_u32 {
        let (ma, _, _) = goi(
            &app,
            yeu_cau("POST", "/api/dang-nhap"),
            json!({"ten_dang_nhap": format!("ten-sai-{i}"), "mat_khau": "SaiMatKhauMau-2026"}),
        ).await;
        assert_eq!(ma, 401);
    }

    let dir = tam.0.join("nhat_ky");
    let tep_cu_1 = dir.join("nhat_ky.1.jsonl");
    let tep_cu_2 = dir.join("nhat_ky.2.jsonl");
    let tep_hien_tai = dir.join("nhat_ky.jsonl");
    assert!(tep_cu_1.is_file(), "phải xoay sang nhat_ky.1.jsonl");
    assert!(!tep_cu_2.exists(), "tệp quá cũ nhat_ky.2.jsonl phải bị dọn theo trần tổng");
    assert!(tep_hien_tai.is_file(), "tệp hiện tại phải tồn tại");

    let mut tong_byte: u64 = 0;
    let mut bam_truoc: Option<String> = None;
    for tep in [&tep_cu_1, &tep_hien_tai] {
        let co = fs::metadata(tep).unwrap().len();
        assert!(co <= 512, "{} vượt trần 512 byte: {co}", tep.display());
        tong_byte += co;
        let raw = fs::read_to_string(tep).unwrap();
        let cac_dong: Vec<&str> = raw.lines().filter(|d| !d.trim().is_empty()).collect();
        assert!(!cac_dong.is_empty(), "{} không được rỗng", tep.display());
        for dong in cac_dong {
            let mut rec: BTreeMap<String, Value> = serde_json::from_str(dong).unwrap();
            let bam = rec.remove("bam").unwrap().as_str().unwrap().to_owned();
            let truoc = rec.get("truoc").unwrap().as_str().unwrap().to_owned();
            let chuan = serde_json::to_string(&rec).unwrap();
            let tinh_lai = may_chu::kho_web::bam_sha256(format!("{truoc}{chuan}").as_bytes());
            assert_eq!(bam, tinh_lai, "băm bản ghi không khớp");
            if let Some(ref mong_doi) = bam_truoc {
                assert_eq!(&truoc, mong_doi, "chuỗi băm bị đứt qua ranh giới tệp");
            }
            bam_truoc = Some(bam);
        }
    }
    assert!(tong_byte <= 1048, "tổng dung lượng nhật ký vượt trần 1048 byte: {tong_byte}");
}

#[cfg(unix)]
#[tokio::test]
async fn nhat_ky_tu_choi_lien_ket_tuong_trung() {
    let tam = ThuMucTam::tao();
    let dir = tam.0.join("nhat_ky");
    fs::create_dir_all(&dir).unwrap();
    let muc_tieu = tam.0.join("muc_tieu_ngoai.txt");
    fs::write(&muc_tieu, "giu-nguyen").unwrap();
    let lien_ket = dir.join("nhat_ky.jsonl");
    std::os::unix::fs::symlink(&muc_tieu, &lien_ket).unwrap();

    let app = tao_app(&tam.0, &[("WEB2API_ADMIN_KEY", KHOA_QT_GIA)]);
    let (ma, _, _) = goi(
        &app,
        yeu_cau("POST", "/api/dang-nhap"),
        json!({"ten_dang_nhap": "admin-mau", "mat_khau": "SaiMatKhauMau-2026"}),
    ).await;
    assert_eq!(ma, 401);
    assert_eq!(fs::read_to_string(&muc_tieu).unwrap(), "giu-nguyen");
}

#[tokio::test]
async fn loi_kho_nguoi_dung_khong_bao_sai_mat_khau_va_thieu_ma_2fa_bao_dung() {
    let tam = ThuMucTam::tao();
    let app = tao_app(&tam.0, &[("WEB2API_ADMIN_KEY", KHOA_QT_GIA)]);
    let (ma, _, _) = goi(&app, yeu_cau("POST", "/api/thiet-lap"),
        json!({"ma_thiet_lap": KHOA_QT_GIA, "ten_dang_nhap": "admin-mau", "mat_khau": MK_ADMIN})).await;
    assert_eq!(ma, 200);

    let dang_nhap = json!({"ten_dang_nhap": "admin-mau", "mat_khau": MK_ADMIN});
    let (ma, dau, phien) = goi(&app, yeu_cau("POST", "/api/dang-nhap"), dang_nhap.clone()).await;
    assert_eq!(ma, 200);
    let cookie = dau[header::SET_COOKIE].to_str().unwrap().split(';').next().unwrap();
    let voi_phien = |duong: &str| yeu_cau("POST", duong)
        .header(header::COOKIE, cookie)
        .header("x-csrf-token", phien["csrf"].as_str().unwrap());
    let (ma, _, j) = goi(&app, voi_phien("/api/toi/2fa/bat-dau"),
        json!({"mat_khau": MK_ADMIN})).await;
    assert_eq!(ma, 200);

    // Sinh mã TOTP từ bí mật Base32 vừa nhận.
    use hmac::{Hmac, Mac};
    use sha1::Sha1;
    let mut khoa = Vec::new();
    let mut bit = 0_u16;
    let mut dem = 0;
    for c in j["bi_mat"].as_str().unwrap().bytes() {
        let so = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ234567".iter().position(|&b| b == c).unwrap();
        bit = (bit << 5) | so as u16;
        dem += 5;
        if dem >= 8 {
            dem -= 8;
            khoa.push((bit >> dem) as u8);
        }
    }
    let buoc = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs() / 30;
    let mut hmac = Hmac::<Sha1>::new_from_slice(&khoa).unwrap();
    hmac.update(&buoc.to_be_bytes());
    let tag = hmac.finalize().into_bytes();
    let i = usize::from(tag[19] & 15);
    let so = u32::from_be_bytes(tag[i..i + 4].try_into().unwrap()) & 0x7fff_ffff;
    let (ma, _, _) = goi(&app, voi_phien("/api/toi/2fa/xac-nhan"),
        json!({"ma": format!("{:06}", so % 1_000_000)})).await;
    assert_eq!(ma, 200);

    let (ma, _, j) = goi(&app, yeu_cau("POST", "/api/dang-nhap"), dang_nhap).await;
    assert_eq!(ma, 401);
    assert_eq!(j["error"]["code"], "can_ma_2fa");
    let ve = j["ve"].as_str().unwrap();

    // Thiếu mã phải báo cần nhập mã và không tiêu vé.
    for _ in 0..2 {
        let (ma, _, j) = goi(&app, yeu_cau("POST", "/api/dang-nhap/2fa"),
            json!({"ve": ve, "ma": ""})).await;
        assert_eq!(ma, 401);
        assert_eq!(j["error"]["code"], "can_ma_2fa");
    }
    let (ma, _, j) = goi(&app, yeu_cau("POST", "/api/dang-nhap/2fa"),
        json!({"ve": "", "ma": "123456"})).await;
    assert_eq!(ma, 401);
    assert_eq!(j["error"]["code"], "ve_khong_hop_le");

    // Kho người dùng hỏng: lỗi máy chủ, không phải sai mật khẩu.
    fs::write(tam.0.join("nguoi_dung.json"), "hong").unwrap();
    let (ma, _, j) = goi(&app, yeu_cau("POST", "/api/dang-nhap"),
        json!({"ten_dang_nhap": "admin-mau", "mat_khau": MK_ADMIN})).await;
    assert_eq!(ma, 503, "{j}");
    assert_eq!(j["error"]["code"], "user_store_unreadable");
}

#[tokio::test]
async fn ngoai_cong_ip_quan_tri_mat_khau_dung_cung_loi_chung_nhu_sai() {
    let tam = ThuMucTam::tao();
    let app = tao_app(&tam.0, &[
        ("WEB2API_ADMIN_KEY", KHOA_QT_GIA),
        ("WEB2API_QT_IP_CHO_PHEP", "127.0.0.1"),
    ]);
    let (ma, _, _) = goi(&app, yeu_cau("POST", "/api/thiet-lap"),
        json!({"ma_thiet_lap": KHOA_QT_GIA, "ten_dang_nhap": "admin-mau", "mat_khau": MK_ADMIN})).await;
    assert_eq!(ma, 200);

    let peer_ngoai = SocketAddr::from((Ipv4Addr::new(198, 51, 100, 30), 44321));
    let yc_ngoai = || Request::builder().method("POST").uri("/api/dang-nhap")
        .header(header::HOST, "testserver")
        .extension(ConnectInfo(peer_ngoai));
    let (ma_sai, _, j_sai) = goi(&app, yc_ngoai(),
        json!({"ten_dang_nhap": "admin-mau", "mat_khau": "SaiMatKhauMau-2026"})).await;
    let (ma_dung, _, j_dung) = goi(&app, yc_ngoai(),
        json!({"ten_dang_nhap": "admin-mau", "mat_khau": MK_ADMIN})).await;
    assert_eq!(ma_sai, 401);
    assert_eq!(ma_dung, 401, "mật khẩu đúng ngoài cổng IP không được lộ qua lỗi riêng: {j_dung}");
    assert_eq!(j_dung, j_sai);
    assert_eq!(j_dung["error"]["code"], "invalid_credentials");
}

#[tokio::test]
async fn loi_doc_trang_thai_2fa_khong_bao_da_bat() {
    let tam = ThuMucTam::tao();
    let app = tao_app(&tam.0, &[("WEB2API_ADMIN_KEY", KHOA_QT_GIA)]);
    let (ma, dau, j) = goi(&app, yeu_cau("POST", "/api/thiet-lap"),
        json!({"ma_thiet_lap": KHOA_QT_GIA, "ten_dang_nhap": "admin-mau", "mat_khau": MK_ADMIN})).await;
    assert_eq!(ma, 200);
    let cookie = dau[header::SET_COOKIE].to_str().unwrap().split(';').next().unwrap().to_owned();
    let id = j["nguoi_dung"]["id"].as_str().unwrap().to_owned();

    let (ma, _, j) = goi(&app, yeu_cau("GET", "/api/toi").header(header::COOKIE, &cookie), Value::Null).await;
    assert_eq!(ma, 200);
    assert_eq!(j["bat_2fa"], false);

    let dir = tam.0.join("bi_mat").join("2fa");
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join(format!("u_{id}.json")), "hong").unwrap();
    for duong in ["/api/toi", "/api/nguoi-dung"] {
        let (ma, _, j) = goi(&app, yeu_cau("GET", duong).header(header::COOKIE, &cookie), Value::Null).await;
        assert_eq!(ma, 503, "{duong}: {j}");
        assert_eq!(j["error"]["code"], "totp_store_unreadable", "{duong}");
    }
}
