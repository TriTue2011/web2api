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
        "/api/streams" => return json!({"cong": {}, "tot": {}, "hong": {}, "cham": {}}).to_string().into_response(),
        "/api/frame.jpeg" => {
            let src = u.query().unwrap_or("").split('&').find_map(|p| p.strip_prefix("src=")).unwrap_or("");
            if matches!(src, "tot" | "hong" | "cham") {
                so.lock().expect("khoá").push(("chup".into(), json!(src)));
            }
            // Giữ đúng một lượt chụp tới khi được phép trả ảnh.
            let cho = {
                let mut ds = so.lock().expect("khoá");
                if let Some(m) = ds.iter_mut().find(|m| m.0 == "giu_chup" && m.1 == src) {
                    m.0 = "dang_cho".into();
                    true
                } else {
                    false
                }
            };
            if cho {
                while so.lock().expect("khoá").iter().any(|m| m.0 == "dang_cho") {
                    tokio::time::sleep(std::time::Duration::from_millis(10)).await;
                }
            }
            match src {
                "hong" => return StatusCode::BAD_GATEWAY.into_response(),
                "cham" => tokio::time::sleep(std::time::Duration::from_secs(90)).await,
                _ => {}
            }
            return JPEG.into_response();
        }
        _ => {}
    }
    if h.get("authorization").is_none_or(|v| *v != format!("Bearer {KHOA}")) {
        return (StatusCode::UNAUTHORIZED, json!({"loi": "sai khoa"}).to_string()).into_response();
    }
    so.lock().expect("khoá").push((format!("{pt} {u}"), v.clone()));
    // Dịch vụ thật chỉ nhận GET ở /suc-khoe.
    let ra = match (format!("{pt} {}", u.path()).as_str(), v["ma"].as_str().unwrap_or("")) {
        ("GET /suc-khoe", _) => json!({"ok": true, "yolo": {"model": "yolo26n", "da_tai": false}, "khuon_mat": {"bo": "buffalo_s", "da_tai": false}}),
        ("POST /bo_dam/mo", _) => json!({"ok": true, "phien": "phien-gia-1"}),
        ("POST /dang-ky" | "POST /bo_dam/them" | "POST /bo_dam/dong", _) => json!({"ok": true}),
        ("POST /quet", _) if v["nhan_mat"] == true => {
            json!({"vat_the": [], "mat": [{"hop": [0, 0, 90, 90], "diem_do": 0.9, "vector_b64": vec_to(), "net": 40.0}]})
        }
        ("POST /quet", _) => json!({"mat": [], "vat_the": [{"ten": "người", "diem": 0.9}, {"ten": "chó", "diem": 0.8}, {"ten": "người", "diem": 0.7}]}),
        ("POST /kiem-tinh", _) if so.lock().expect("khoá").iter().any(|m| m.0 == "hong_kiem_tinh") => {
            return StatusCode::BAD_GATEWAY.into_response();
        }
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
async fn camera_go_sai_luong_phu_cho_ai_thi_khong_luu() {
    let (_so, goc) = may().await;
    let tam = Tam::tao(&["cameranha"]);
    let st = tam.trang_thai();
    let cam = json!([{"name": "Cổng", "base": goc, "src": "cong", "src_ai": "sai-ten"}]).to_string();
    let (ma, v) = qt(&st, "POST", "/api/modules/cameranha/cai", json!({"cau_hinh": {"danh_sach_camera": cam, "cho_ai_xem": "1"}})).await;
    assert!(ma == 400 && v.to_string().contains("sai-ten"), "{ma} {v}");
}

#[tokio::test]
async fn phien_bo_dam_chi_dung_duoc_qua_camera_da_mo() {
    let (so, goc) = may().await;
    let tam = Tam::tao(&["cameranha"]);
    let st = tam.trang_thai();
    let cam = json!([{"name": "A", "base": goc, "src": "cong"}, {"name": "B", "base": goc, "src": "tot"}]).to_string();
    let ch = json!({"cau_hinh": {"danh_sach_camera": cam, "loa_bat": "1", "dich_vu_url": goc, "dich_vu_khoa": KHOA}});
    let (ma, v) = qt(&st, "POST", "/api/modules/cameranha/cai", ch).await;
    assert_eq!(ma, 200, "{v}");
    for id in ["cam.phat_a", "cam.phat_b"] {
        xac_nhan(&st, id).await;
    }
    let (ma, v) = lam(&st, None, "cam.phat_a", "bo_dam_mo", json!({}), true).await;
    assert_eq!((ma, &v["phien"]), (200, &json!("phien-gia-1")), "{v}");
    so.lock().expect("khoá").clear();

    let tieng = json!({"phien": "phien-gia-1", "alaw_b64": "AAAA"});
    let dong = json!({"phien": "phien-gia-1"});
    for (viec, ts) in [("bo_dam_them", tieng.clone()), ("bo_dam_dong", dong.clone())] {
        let (ma, v) = lam(&st, None, "cam.phat_b", viec, ts, true).await;
        assert!(ma == 502 && v.to_string().contains("không thuộc camera này"), "{viec}: {ma} {v}");
    }
    assert!(so.lock().expect("khoá").is_empty(), "không lệnh nào tới dịch vụ");

    assert_eq!(lam(&st, None, "cam.phat_a", "bo_dam_them", tieng.clone(), true).await.0, 200);
    assert_eq!(lam(&st, None, "cam.phat_a", "bo_dam_dong", dong.clone(), true).await.0, 200);
    assert_eq!(*so.lock().expect("khoá"), [("POST /bo_dam/them".to_string(), tieng), ("POST /bo_dam/dong".to_string(), dong)]);
}

#[tokio::test]
async fn tim_nguoi_xem_moi_camera_mot_lan_va_khong_ghi_so() {
    let (so, goc) = may().await;
    let tam = Tam::tao(&["nhin-nha", "cameranha"]);
    let khach = khoa_khach(&tam, "nhin-nha");
    let st = tam.trang_thai();
    let cam = json!([
        {"name": "Cham", "base": goc, "src": "cham"},
        {"name": "Hong", "base": goc, "src": "hong"},
        {"name": "Tot", "base": goc, "src": "tot"}
    ]).to_string();
    let (ma, v) = qt(&st, "POST", "/api/modules/cameranha/cai", json!({"cau_hinh": {"danh_sach_camera": cam, "cho_ai_xem": "1"}})).await;
    assert_eq!(ma, 200, "{v}");
    let ch = json!({"cau_hinh": {"dich_vu_url": goc, "khoa_dich_vu": KHOA, "nhan_mat_bat": "1"}});
    assert_eq!(qt(&st, "POST", "/api/modules/nhin-nha/cai", ch).await.0, 200);
    let id = "nhin_nha.nhan_dien";
    let (_, v) = qt(&st, "GET", "/api/thiet-bi?module=nhin-nha", Value::Null).await;
    let tb = v["thuc_the"].as_array().expect("thiết bị").iter().find(|m| m["id"] == id).expect("nhận diện");
    let tn = tb["tinh_nang"].as_array().expect("tính năng");
    let muc = |viec: &str| {
        let hd = tn.iter().find(|m| m["hanh_dong"] == viec).expect("hành động");
        hd.get("rui_ro").unwrap_or(&tb["rui_ro_mac_dinh"]).clone()
    };
    assert_eq!(muc("tim_nguoi"), "doc");
    assert_eq!(muc("nhan_mat"), "ghi");
    for ma in [id, "nhin_nha.so_mat", "cam.tot", "cam.hong", "cam.cham"] {
        xac_nhan(&st, ma).await;
    }
    let day = json!({"ten": "Mẫu thử", "anh_base64": STANDARD.encode(JPEG)});
    let (ma, v) = lam(&st, None, "nhin_nha.so_mat", "day_mat", day, false).await;
    assert_eq!(ma, 200, "{v}");
    let tep = "bi_mat/mo-dun/nhin-nha/so.json";
    let truoc = tam.doc(tep);
    so.lock().expect("khoá").clear();

    let duong = format!("/api/thiet-bi/{id}/hanh-dong");
    let than = json!({"hanh_dong": "tim_nguoi", "tham_so": {}, "xac_nhan": true});
    assert_eq!(goi(&st, "POST", &duong, None, than).await.0, 401);
    assert_eq!(lam(&st, Some(&khach), id, "tim_nguoi", json!({}), true).await.0, 403);
    let (ma, v) = lam(&st, None, id, "tim_nguoi", json!({"ten": "Mẫu chưa dạy"}), false).await;
    assert!(ma == 502 && v.to_string().contains("không có trong sổ"), "{ma} {v}");
    assert!(!v.to_string().contains("Mẫu chưa dạy"));
    assert!(so.lock().expect("khoá").is_empty());

    let tim = lam(&st, None, id, "tim_nguoi", json!({}), false);
    tokio::pin!(tim);
    // Camera chậm chưa trả lời thì hai camera khác đã phải được chụp.
    let cung_luc = async {
        loop {
            if so.lock().expect("khoá").iter().filter(|m| m.0 == "chup").count() == 3 {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    };
    tokio::select! {
        _ = cung_luc => {}
        _ = tokio::time::sleep(std::time::Duration::from_secs(3)) => panic!("không chụp song song"),
        kq = &mut tim => panic!("chưa chờ camera chậm: {kq:?}"),
    }
    let (ma, v) = tokio::time::timeout(std::time::Duration::from_secs(65), tim).await.expect("hạn riêng từng camera");
    assert_eq!(ma, 200, "{v}");
    assert_eq!(v["rieng_tu"], true);
    assert_eq!(v["nguon_ngoai"], true);
    let ds = v["camera"].as_array().expect("kết quả từng camera");
    assert_eq!(ds.len(), 3, "{v}");
    let tot = ds.iter().find(|m| m["camera"] == "cam.tot").expect("camera tốt");
    assert_eq!(tot["ok"], true);
    assert_eq!(tot["mat"][0]["ten"], "Mẫu thử");
    assert_eq!(tot["mat"][0]["loai"], "quen");
    assert!(tot["luc_chup"].as_str().is_some_and(|luc| !luc.is_empty()));
    for cam in ["cam.hong", "cam.cham"] {
        let m = ds.iter().find(|m| m["camera"] == cam).expect("camera lỗi");
        assert_eq!(m["ok"], false, "{m}");
        assert_eq!(m["loi"], "không xem được", "{m}");
        assert!(m.get("mat").is_none() && m.get("luc_chup").is_none(), "{m}");
    }
    {
        let goi = so.lock().expect("khoá");
        for src in ["tot", "hong", "cham"] {
            assert_eq!(goi.iter().filter(|m| m.0 == "chup" && m.1 == src).count(), 1, "{src}");
        }
        let quet: Vec<_> = goi.iter().filter(|m| m.0 == "POST /quet").collect();
        assert_eq!(quet.len(), 1);
        assert_eq!(quet[0].1, json!({"anh_b64": STANDARD.encode(JPEG), "nhan_mat": true}));
    }
    assert_eq!(tam.doc(tep), truoc, "tìm người không sửa sổ");
    assert!(!v.to_string().contains(&STANDARD.encode(JPEG)) && !v.to_string().contains(&vec_to()[..40]));

    // Chỉ giữ camera tốt để kiểm tra tìm theo tên mà không phải chờ hết hạn lần nữa.
    let cam = json!([{"name": "Tot", "base": goc, "src": "tot"}]).to_string();
    assert_eq!(qt(&st, "POST", "/api/modules/cameranha/cai", json!({"cau_hinh": {"danh_sach_camera": cam, "cho_ai_xem": "1"}})).await.0, 200);
    xac_nhan(&st, "cam.tot").await;
    let (ma, v) = lam(&st, None, id, "tim_nguoi", json!({"ten": "Mẫu thử"}), false).await;
    assert_eq!(ma, 200, "{v}");
    assert_eq!(v["camera"][0]["mat"][0]["ten"], "Mẫu thử");
    let (ma, v) = lam(&st, None, id, "tim_nguoi", json!({"ten": "mau thu"}), false).await;
    assert_eq!(ma, 200, "{v}");
    assert_eq!(v["camera"][0]["mat"][0]["ten"], "Mẫu thử");
    assert_eq!(tam.doc(tep), truoc);

    // Camera nhận yêu cầu trước khi xoá nhưng chỉ chụp sau khi xoá.
    xac_nhan(&st, "nhin_nha.xoa_mat").await;
    so.lock().expect("khoá").push(("giu_chup".into(), json!("tot")));
    let tim = lam(&st, None, id, "tim_nguoi", json!({}), false);
    tokio::pin!(tim);
    let cho_chup = async {
        while !so.lock().expect("khoá").iter().any(|m| m.0 == "dang_cho") {
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    };
    tokio::select! {
        _ = cho_chup => {}
        _ = tokio::time::sleep(std::time::Duration::from_secs(3)) => panic!("camera chưa nhận yêu cầu"),
        kq = &mut tim => panic!("camera chưa trả ảnh: {kq:?}"),
    }
    // Lượt chụp thứ hai trả ảnh trước, làm mốc so thời gian tới giây.
    let (ma, som) = lam(&st, None, id, "tim_nguoi", json!({}), false).await;
    assert_eq!(ma, 200, "{som}");
    assert_eq!(som["camera"][0]["mat"][0]["ten"], "Mẫu thử");
    let luc_som = som["camera"][0]["luc_chup"].as_str().expect("lúc chụp trước");
    assert_eq!(lam(&st, None, "nhin_nha.xoa_mat", "xoa_nguoi", json!({"nguoi": "Mẫu thử"}), true).await.0, 200);
    let truoc = tam.doc(tep);
    tokio::time::sleep(std::time::Duration::from_millis(1100)).await;
    so.lock().expect("khoá").retain(|m| m.0 != "dang_cho");
    let (ma, v) = tim.await;
    assert_eq!(ma, 200, "{v}");
    assert!(v["camera"][0]["luc_chup"].as_str().is_some_and(|luc| luc > luc_som), "{v}");
    assert!(!v.to_string().contains("Mẫu thử"), "{v}");
    // Mặt mới chỉ được thấy trên bản sao, không có mã để đặt tên.
    let mat = &v["camera"][0]["mat"][0];
    assert_eq!(mat["loai"], "la", "{v}");
    assert!(mat.get("mat_la_id").is_none(), "{mat}");
    assert_eq!(tam.doc(tep), truoc);
    let (_, nk) = qt(&st, "GET", "/api/nhat-ky", Value::Null).await;
    assert!(!nk.to_string().contains("Mẫu chưa dạy"));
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

#[tokio::test]
async fn chay_ma_xem_trang_thai_chi_doc_dem_suc_khoe() {
    let (so, goc) = may().await;
    let tam = Tam::tao(&["chay-ma"]);
    let st = tam.trang_thai();
    let ch = json!({"cau_hinh": {"dich_vu_url": goc, "khoa_dich_vu": KHOA, "chay_bat": "0"}});
    assert_eq!(qt(&st, "POST", "/api/modules/chay-ma/cai", ch).await.0, 200);
    so.lock().expect("khoá").clear();

    let xem = async || {
        let (ma, v) = qt(&st, "GET", "/api/thiet-bi?module=chay-ma", Value::Null).await;
        assert_eq!(ma, 200, "{v}");
        let tb = v["thuc_the"].as_array().expect("thiết bị").iter().find(|t| t["id"] == "chay_ma.kiem").expect("soi mã");
        tb["trang_thai"].clone()
    };
    let _ = xem().await;
    assert!(so.lock().expect("khoá").is_empty(), "xem trạng thái không được gọi dịch vụ");

    so.lock().expect("khoá").push(("hong_kiem_tinh".into(), Value::Null));
    let (_, sk) = qt(&st, "GET", "/api/modules/chay-ma/suc-khoe", Value::Null).await;
    assert_eq!(sk["ok"], false, "{sk}");
    assert!(sk["loi"].is_string());
    assert_eq!(so.lock().expect("khoá").iter().filter(|m| m.0 == "POST /kiem-tinh").count(), 1);
    so.lock().expect("khoá").clear();

    let tt = xem().await;
    assert_eq!(tt["gia_tri"], "mat_ket_noi", "{tt}");
    assert_eq!(tt["hop_le"], false);
    assert_eq!(tt["loi"], sk["loi"]);
    assert!(tt["luc"].is_string());
    assert!(so.lock().expect("khoá").is_empty(), "phải đọc lỗi đã lưu, không hỏi lại dịch vụ");
}

#[tokio::test]
async fn chay_ma_luot_goi_that_cap_nhat_trang_thai() {
    let (so, goc) = may().await;
    let tam = Tam::tao(&["chay-ma"]);
    let st = tam.trang_thai();
    let ch = json!({"cau_hinh": {"dich_vu_url": goc, "khoa_dich_vu": KHOA, "chay_bat": "0"}});
    assert_eq!(qt(&st, "POST", "/api/modules/chay-ma/cai", ch).await.0, 200);
    xac_nhan(&st, "chay_ma.kiem").await;
    so.lock().expect("khoá").push(("hong_kiem_tinh".into(), Value::Null));
    assert_eq!(qt(&st, "GET", "/api/modules/chay-ma/suc-khoe", Value::Null).await.1["ok"], false);
    so.lock().expect("khoá").clear();

    assert_eq!(lam(&st, None, "chay_ma.kiem", "kiem_tinh", json!({"ma": "print(1)"}), false).await.0, 200);
    let (_, v) = qt(&st, "GET", "/api/thiet-bi?module=chay-ma", Value::Null).await;
    assert_eq!(v["thuc_the"][0]["trang_thai"]["gia_tri"], "san_sang", "{v}");
}
