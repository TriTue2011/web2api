#![forbid(unsafe_code)]
//! nhin-nha và chay-ma chạy bằng Rust với dịch vụ phụ và camera GIẢ trên 127.0.0.1.

mod chung_module;

use std::sync::{Arc, Mutex};

use axum::Router;
use axum::body::Bytes;
use axum::extract::State;
use axum::http::{HeaderMap, Method, StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use base64::{Engine, engine::general_purpose::STANDARD};
use chung_module::{Tam, goi, qt};
use serde_json::{Value, json};

const KHOA: &str = "khoa-dich-vu-gia-0123456789";
const JPEG: [u8; 19] = [0xFF, 0xD8, 0xFF, 0xE0, 0, 4, 1, 2, 0xFF, 0xC0, 0, 11, 8, 1, 0x68, 2, 0x80, 3, 0xD9];

type SoGoi = Arc<Mutex<Vec<(String, Value)>>>;

fn vec_to() -> String {
    let mut v = vec![0f32; 512];
    v[0] = 1.0;
    STANDARD.encode(v.iter().flat_map(|x| x.to_le_bytes()).collect::<Vec<u8>>())
}

async fn tra_loi(State(so): State<SoGoi>, pt: Method, u: Uri, h: HeaderMap, than: Bytes) -> Response {
    let v: Value = serde_json::from_slice(&than).unwrap_or(Value::Null);
    match u.path() {
        "/api/streams" => return json!({"cong": {}}).to_string().into_response(),
        "/api/frame.jpeg" => return JPEG.into_response(),
        _ => {}
    }
    if h.get("authorization").is_none_or(|v| *v != format!("Bearer {KHOA}")) {
        return (StatusCode::UNAUTHORIZED, json!({"loi": "sai khoa"}).to_string()).into_response();
    }
    so.lock().expect("khoá").push((format!("{pt} {u}"), v.clone()));
    // Dịch vụ thật chỉ nhận GET ở /suc-khoe.
    let ra = match (format!("{pt} {}", u.path()).as_str(), v["ma"].as_str().unwrap_or("")) {
        ("GET /suc-khoe", _) => json!({"ok": true, "yolo": {"model": "yolo26n", "da_tai": false}, "khuon_mat": {"bo": "buffalo_s", "da_tai": false}}),
        ("POST /quet", _) if v["nhan_mat"] == true => {
            json!({"vat_the": [], "mat": [{"hop": [0, 0, 90, 90], "diem_do": 0.9, "vector_b64": vec_to(), "net": 40.0}]})
        }
        ("POST /quet", _) => json!({"mat": [], "vat_the": [{"ten": "người", "diem": 0.9}, {"ten": "chó", "diem": 0.8}, {"ten": "người", "diem": 0.7}]}),
        ("POST /kiem-tinh", _) => json!({"ok": true, "goi_y": true, "ly_do": "", "kiem_tinh": "không thấy lỗi"}),
        ("POST /chay", "input()") => json!({"ok": false, "da_chay": false, "ly_do_bo_qua": "mã chờ người nhập"}),
        ("POST /chay", _) => json!({"ok": false, "da_chay": true, "ma_thoat": 1, "stdout": "a\nb", "stderr": "x".repeat(30_000), "chan_doan": "chia cho 0",
            "het_gio": false, "bi_cat": false, "tep_ra": [{"ten": "a\n.txt", "co_byte": 2, "noi_dung": "hi"}]}),
        _ => return (StatusCode::NOT_FOUND, json!({"loi": "khong thay"}).to_string()).into_response(),
    };
    ra.to_string().into_response()
}

/// Khoá khách được phép ra lệnh ghi cho module này.
fn khoa_khach(tam: &Tam, module: &str) -> String {
    let khoa = chung_module::khoa_khach(tam);
    let mut kho: Value = serde_json::from_str(&tam.doc("khoa_khach.json")).expect("JSON");
    kho["khoa"][0]["pham_vi"] = json!([format!("thiet_bi:ghi@{module}")]);
    tam.ghi("khoa_khach.json", &kho);
    khoa
}

async fn may() -> (SoGoi, String) {
    let nghe = tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("mở cổng");
    let goc = format!("http://{}", nghe.local_addr().expect("cổng"));
    let so = SoGoi::default();
    let app = Router::new().fallback(tra_loi).with_state(so.clone());
    tokio::spawn(async move { axum::serve(nghe, app).await });
    (so, goc)
}

async fn lam(st: &may_chu::AppState, khoa: Option<&str>, id: &str, viec: &str, ts: Value, xn: bool) -> (u16, Value) {
    let than = json!({"hanh_dong": viec, "tham_so": ts, "xac_nhan": xn});
    let duong = format!("/api/thiet-bi/{id}/hanh-dong");
    match khoa {
        Some(k) => goi(st, "POST", &duong, Some(k), than).await,
        None => qt(st, "POST", &duong, than).await,
    }
}

async fn xac_nhan(st: &may_chu::AppState, id: &str) {
    assert_eq!(qt(st, "POST", &format!("/api/thiet-bi/{id}/xac-nhan"), json!({"rui_ro": "doc"})).await.0, 200, "{id}");
}

#[tokio::test]
async fn nhin_nha_lay_anh_tu_camera_nho_mat_va_chi_quan_tri_dung_duoc() {
    let (so, goc) = may().await;
    let tam = Tam::tao(&["nhin-nha", "cameranha"]);
    let khach = khoa_khach(&tam, "nhin-nha");
    let st = tam.trang_thai();
    let cai = "/api/modules/nhin-nha/cai";
    let ch = |url: &str, khoa: &str, mat: &str| json!({"cau_hinh": {"dich_vu_url": url, "khoa_dich_vu": khoa, "nhan_mat_bat": mat, "nguong_co_the": "40.0"}});
    assert_eq!(goi(&st, "POST", cai, None, ch(&goc, KHOA, "0")).await.0, 401);
    assert_eq!(goi(&st, "POST", cai, Some(&khach), ch(&goc, KHOA, "0")).await.0, 403);
    for (c, mong) in [
        (ch("http://8.8.8.8", KHOA, "0"), "bị chặn"),
        (ch("http://169.254.169.254", KHOA, "0"), "bị chặn"),
        (ch(&goc, "sai-khoa-0123456789-0123456789", "0"), "không nhận khoá"),
        (ch(&goc, KHOA, "chac"), "nhan_mat_bat"),
    ] {
        let (ma, v) = qt(&st, "POST", cai, c).await;
        assert!(ma == 400 && v["loi"].as_str().is_some_and(|l| l.contains(mong)), "{mong}: {ma} {v}");
    }
    assert_eq!(qt(&st, "POST", cai, ch(&goc, KHOA, "0")).await.0, 200);
    let ma_thiet_bi = async || {
        let (_, v) = qt(&st, "GET", "/api/thiet-bi?module=nhin-nha", Value::Null).await;
        v["thuc_the"].as_array().expect("mảng").iter().map(|t| t["id"].as_str().expect("mã").to_string()).collect::<Vec<_>>()
    };
    // Tắt nhận người: chỉ còn nhìn vật và xoá dữ liệu.
    assert_eq!(ma_thiet_bi().await, ["nhin_nha.mat", "nhin_nha.xoa_mat"]);
    xac_nhan(&st, "nhin_nha.mat").await;
    let (ma, v) = lam(&st, None, "nhin_nha.mat", "quet", json!({}), false).await;
    assert!(ma == 502 && v.to_string().contains("Chưa có camera"), "{v}");
    assert_eq!(lam(&st, None, "nhin_nha.mat", "mo_hinh", json!({}), false).await.1["yolo"]["model"], "yolo26n");
    let (ma, v) = lam(&st, None, "nhin_nha.mat", "quet", json!({"anh_base64": STANDARD.encode([7u8; 20_000])}), false).await;
    assert_eq!((ma, &v["tom_tat"]), (200, &json!("2 người, 1 chó")), "{v}");
    assert_eq!(lam(&st, Some(&khach), "nhin_nha.mat", "quet", json!({"camera": "cam.cong"}), true).await.0, 403);

    let cam = json!([{"name": "Cổng", "base": goc, "src": "cong"}]).to_string();
    let (ma, v) = qt(&st, "POST", "/api/modules/cameranha/cai", json!({"cau_hinh": {"danh_sach_camera": cam, "cho_ai_xem": "1"}})).await;
    assert_eq!(ma, 200, "{v}");
    assert_eq!(qt(&st, "POST", cai, ch(&goc, KHOA, "1")).await.0, 200);
    let ds = ma_thiet_bi().await;
    assert_eq!(ds.len(), 4, "{ds:?}");
    for id in &ds {
        xac_nhan(&st, id).await;
    }
    let camera = json!({"camera": "cam.cong"});
    // Camera chưa được quản trị xác nhận thì module này cũng không chụp được.
    let (ma, v) = lam(&st, None, "nhin_nha.nhan_dien", "nhan_mat", camera.clone(), false).await;
    assert!(ma == 502 && v.to_string().contains("xác nhận") && v.to_string().contains("cam.cong (Camera Cổng)"), "{v}");
    xac_nhan(&st, "cam.cong").await;
    so.lock().expect("khoá").clear();
    let (ma, v) = lam(&st, None, "nhin_nha.nhan_dien", "nhan_mat", camera.clone(), false).await;
    assert_eq!((ma, &v["tom_tat"]), (200, &json!("một người lạ")), "{v}");
    assert_eq!(so.lock().expect("khoá")[0].1, json!({"anh_b64": STANDARD.encode(JPEG), "nhan_mat": true}));
    let la = v["mat"][0]["mat_la_id"].clone();
    assert_eq!(lam(&st, None, "nhin_nha.so_mat", "dat_ten_mat_la", json!({"mat_la_id": la, "ten": "Bà Nội"}), false).await.0, 200);
    let (_, v) = lam(&st, None, "nhin_nha.nhan_dien", "nhan_mat", camera.clone(), false).await;
    assert_eq!(v["tom_tat"], "Bà Nội", "{v}");
    let (_, sk) = lam(&st, None, "nhin_nha.so_mat", "su_kien", json!({}), false).await;
    assert!(sk["su_kien"].as_array().is_some_and(|d| d.len() == 2 && d[0]["camera"] == "cam.cong"), "{sk}");
    assert!(!v.to_string().contains(&vec_to()[..40]) && !sk.to_string().contains(&vec_to()[..40]), "véc-tơ khuôn mặt không ra ngoài");
    let (ma, v) = lam(&st, None, "nhin_nha.so_mat", "day_mat", json!({"ten": "Ông", "camera": "cam.cong"}), false).await;
    assert!(ma == 502 && v.to_string().contains("«Bà Nội»"), "{v}");
    for (id, viec) in [("nhan_dien", "nhan_mat"), ("so_mat", "danh_sach_nguoi"), ("so_mat", "su_kien"), ("xoa_mat", "xoa_tat_ca")] {
        assert_eq!(lam(&st, Some(&khach), &format!("nhin_nha.{id}"), viec, json!({}), true).await.0, 403, "{viec}");
    }

    // Tắt nhận người rồi vẫn xoá được, nhưng phải đồng ý từng lần.
    assert!(tam.doc("bi_mat/mo-dun/nhin-nha/so.json").contains("Bà Nội"));
    assert_eq!(qt(&st, "POST", cai, ch(&goc, KHOA, "0")).await.0, 200);
    assert_ne!(lam(&st, None, "nhin_nha.so_mat", "danh_sach_nguoi", json!({}), false).await.0, 200);
    let xoa = json!({"nguoi": "ba noi"});
    assert_eq!(lam(&st, None, "nhin_nha.xoa_mat", "xoa_nguoi", xoa.clone(), false).await.0, 409);
    assert_eq!(lam(&st, None, "nhin_nha.xoa_mat", "xoa_nguoi", xoa, true).await.0, 200);
    let tep = tam.doc("bi_mat/mo-dun/nhin-nha/so.json");
    assert!(!tep.contains("Bà Nội") && !tep.contains(&vec_to()[..40]), "{tep}");
    let (_, nk) = qt(&st, "GET", "/api/nhat-ky", Value::Null).await;
    assert!(nk.to_string().contains("bật nhận diện khuôn mặt") && !nk.to_string().contains(&STANDARD.encode(JPEG)));
}

#[tokio::test]
async fn chay_ma_mac_dinh_tat_va_luon_phai_dong_y() {
    let (so, goc) = may().await;
    let tam = Tam::tao(&["chay-ma"]);
    let khach = khoa_khach(&tam, "chay-ma");
    let st = tam.trang_thai();
    let cai = "/api/modules/chay-ma/cai";
    let ch = |url: &str, khoa: &str, bat: &str| json!({"cau_hinh": {"dich_vu_url": url, "khoa_dich_vu": khoa, "chay_bat": bat}});
    assert_eq!(goi(&st, "POST", cai, Some(&khach), ch(&goc, KHOA, "1")).await.0, 403);
    for (c, mong) in [
        (ch("http://1.1.1.1", KHOA, "1"), "bị chặn"),
        (ch(&goc, "sai-khoa-0123456789-0123456789", "1"), "không nhận khoá"),
        (ch(&goc, "", "1"), "Chưa nhập khoá"),
    ] {
        let (ma, v) = qt(&st, "POST", cai, c).await;
        assert!(ma == 400 && v["loi"].as_str().is_some_and(|l| l.contains(mong)), "{mong}: {ma} {v}");
    }
    assert_eq!(qt(&st, "POST", cai, ch(&goc, KHOA, "")).await.0, 200);
    let (_, v) = qt(&st, "GET", "/api/thiet-bi?module=chay-ma", Value::Null).await;
    assert_eq!(v["thuc_the"].as_array().map(Vec::len), Some(1), "chưa bật thì không có thiết bị chạy mã: {v}");
    xac_nhan(&st, "chay_ma.kiem").await;
    assert_eq!(lam(&st, None, "chay_ma.kiem", "kiem_tinh", json!({"ma": "print(1)"}), false).await.1["nen_chay_thu"], true);

    assert_eq!(qt(&st, "POST", cai, ch(&goc, KHOA, "1")).await.0, 200);
    // Hạ mức thiết bị cũng không bỏ được bước đồng ý từng lần.
    xac_nhan(&st, "chay_ma.chay").await;
    so.lock().expect("khoá").clear();
    let ma_py = json!({"ma": "print(1/0)", "han_giay": 5});
    assert_eq!(lam(&st, None, "chay_ma.chay", "chay_python", ma_py.clone(), false).await.0, 409);
    assert_eq!(lam(&st, Some(&khach), "chay_ma.chay", "chay_python", ma_py.clone(), true).await.0, 202);
    assert!(so.lock().expect("khoá").is_empty(), "chưa đồng ý thì chưa dòng mã nào tới dịch vụ");
    let (_, hang) = qt(&st, "GET", "/api/phe-duyet", Value::Null).await;
    assert!(hang.to_string().contains("print(1/0)"), "người duyệt phải đọc được mã: {hang}");

    let (ma, v) = lam(&st, None, "chay_ma.chay", "chay_python", ma_py.clone(), true).await;
    assert_eq!((ma, &v["chay_dat"], &v["ma_thoat"], &v["stdout"]), (200, &json!(false), &json!(1), &json!("a\nb")), "{v}");
    assert!(v["stderr"].as_str().is_some_and(|s| s.ends_with("[đã cắt]") && s.chars().count() < 20_020));
    assert_eq!(v["tep_ra"][0], json!({"ten": "a.txt", "co_byte": 2, "noi_dung": "hi"}));
    assert_eq!(so.lock().expect("khoá").last().expect("có").1, ma_py);
    let (ma, v) = lam(&st, None, "chay_ma.chay", "chay_python", json!({"ma": "input()"}), true).await;
    assert!(ma == 502 && v.to_string().contains("chờ người nhập"), "{v}");
}
