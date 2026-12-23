//! Module tien-ich-doi-song qua API thật của lõi, với máy chủ bản đồ giả trên loopback.

mod chung_module;

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use axum::Router;
use axum::extract::{Request, State};
use axum::response::{IntoResponse, Response};
use chung_module::{Tam, goi, khoa_khach, qt};
use may_chu::AppState;
use may_chu::quan_tri::gui_ra::{KenhDich, KenhRaProvider};
use may_chu::quan_tri::thiet_bi::BoxFuture;
use serde_json::{Value, json};

#[derive(Default, Clone)]
struct BanDo {
    goi: Arc<Mutex<Vec<String>>>,
    hong_duong: Arc<AtomicBool>,
}

async fn tra_loi(State(g): State<BanDo>, yc: Request) -> Response {
    let u = reqwest::Url::parse(&format!("http://x{}", yc.uri())).expect("url");
    let q = |k: &str| u.query_pairs().find(|(a, _)| a == k).map(|(_, v)| v.into_owned()).unwrap_or_default();
    let than = axum::body::to_bytes(yc.into_body(), 10_000).await.expect("thân");
    let than: Value = serde_json::from_slice(&than).unwrap_or(Value::Null);
    let ghi = format!("{} {}{}", u.path(), q("q"), than["costing"].as_str().unwrap_or(""));
    g.goi.lock().expect("khoá").push(ghi.trim().to_string());
    let cho = |vi: &str, ten: &str, tinh: &str| {
        json!({"lat": vi, "lon": "105.8", "display_name": format!("{ten}, {tinh}, 10000, Việt Nam"),
            "address": {"city": tinh, "country": "Việt Nam", "postcode": "10000"}})
    };
    let v = match (u.path(), q("q").as_str()) {
        ("/search", "Ga A") => json!([cho("21.0", "Ga A", "Hà Nội"), cho("21.5", "Ga A cũ", "Hà Nội")]),
        ("/search", "Chợ B") => json!([cho("10.7", "Chợ B", "Hồ Chí Minh")]),
        ("/search", "Chợ B, Hồ Chí Minh") => json!([cho("10.7", "Chợ B", "Hồ Chí Minh")]),
        ("/search", _) => json!([]),
        ("/api/", "Cho Bp") => json!({"features": [{"geometry": {"coordinates": [106.6, 10.7]}, "properties": {"name": "Chợ B", "city": "Hồ Chí Minh"}}]}),
        ("/api/", _) => json!({"features": []}),
        ("/reverse", _) => cho("0", "Số 1 phố C", "Hà Nội"),
        ("/route", _) if g.hong_duong.load(Ordering::SeqCst) => return (axum::http::StatusCode::TOO_MANY_REQUESTS, "").into_response(),
        ("/route", _) => json!({"trip": {"summary": {"length": 2.446, "time": 426.0}, "legs": [{"maneuvers": [
            {"instruction": "Rẽ phải vào Phố C.", "length": 0.4}, {"instruction": "Bạn đã tới nơi.", "length": 0}]}]}}),
        _ => Value::Null,
    };
    axum::Json(v).into_response()
}

#[derive(Default)]
struct Kenh {
    hong: AtomicBool,
    tin: Mutex<Vec<String>>,
}

impl KenhRaProvider for Kenh {
    fn id(&self) -> &str {
        "kenh-gia"
    }
    fn kenh_ra(&self) -> Result<Vec<KenhDich>, String> {
        Ok(vec![serde_json::from_value(json!({"kenh_id": "chu"})).expect("kênh")])
    }
    fn gui_tin(&self, _: KenhDich, noi_dung: Value) -> BoxFuture<'_, Result<Value, String>> {
        Box::pin(async move {
            if self.hong.load(Ordering::SeqCst) {
                return Err("mất mạng".into());
            }
            self.tin.lock().expect("khoá").push(noi_dung["van_ban"].as_str().unwrap_or("").to_string());
            Ok(json!({"ok": true}))
        })
    }
}

async fn lam(st: &AppState, muc: &str, viec: &str, ts: Value) -> (u16, Value) {
    qt(st, "POST", &format!("/api/thiet-bi/tienich.{muc}/hanh-dong"), json!({"hanh_dong": viec, "tham_so": ts})).await
}

async fn chuan_bi(tam: &Tam) -> (AppState, BanDo) {
    let g = BanDo::default();
    let nghe = tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("mở cổng");
    let goc = format!("http://{}", nghe.local_addr().expect("cổng"));
    let app = Router::new().fallback(tra_loi).with_state(g.clone());
    tokio::spawn(async move { axum::serve(nghe, app).await });
    let st = tam.trang_thai();
    let (ma, v) = qt(&st, "POST", "/api/modules/tien-ich-doi-song/cai", json!({"cau_hinh": {"goc_thu": goc}})).await;
    assert_eq!(ma, 200, "{v}");
    for id in ["tin_tuc", "chi_duong"] {
        assert_eq!(qt(&st, "POST", &format!("/api/thiet-bi/tienich.{id}/xac-nhan"), json!({})).await.0, 200);
    }
    (st, g)
}

#[tokio::test]
async fn chi_duong_dung_kieu_xe_va_noi_khi_hieu_ngo() {
    let tam = Tam::tao(&["tien-ich-doi-song"]);
    let (st, g) = chuan_bi(&tam).await;
    let (ma, v) = lam(&st, "chi_duong", "tim_duong", json!({"diem_di": "Ga A", "diem_den": "21.1, 105.9"})).await;
    assert_eq!(ma, 200, "{v}");
    assert_eq!((v["quang_duong"].as_str(), v["phut"].as_f64(), v["phuong_tien"].as_str()), (Some("2.4 km"), Some(8.0), Some("xe máy")), "{v}");
    assert_eq!(v["cac_buoc"], json!(["Rẽ phải vào Phố C (400 m)", "Bạn đã tới nơi."]));
    assert_eq!((v["di_tu"]["ten"].as_str(), v["den"]["ten"].as_str()), (Some("Ga A, Hà Nội"), Some("Số 1 phố C, Hà Nội")));
    assert!(v["link"].as_str().is_some_and(|l| l.contains("origin=21%2C105.8") && l.contains("two-wheeler")) && v["can_xac_nhan"].is_null(), "{v}");
    assert_eq!(*g.goi.lock().expect("khoá"), ["/search Ga A", "/reverse", "/route motor_scooter"]);

    // Hỏi lại nơi cũ thì không gọi ra ngoài nữa; hai đầu hai tỉnh mà câu hỏi không nói thì phải hỏi lại.
    let (_, v) = lam(&st, "chi_duong", "tim_duong", json!({"diem_di": "Ga A", "diem_den": "Chợ B", "phuong_tien": "di_bo"})).await;
    assert!(v["can_xac_nhan"].as_str().is_some_and(|c| c.contains("điểm đến đang hiểu là ở Hồ Chí Minh")), "{v}");
    assert_eq!(g.goi.lock().expect("khoá")[3..], ["/search Chợ B", "/route pedestrian"]);
    let (_, v) = lam(&st, "chi_duong", "tim_duong", json!({"diem_di": "Ga A", "diem_den": "Chợ B, Hồ Chí Minh"})).await;
    assert!(!v["can_xac_nhan"].as_str().unwrap_or("").contains("điểm đến"), "{v}");

    // Dịch vụ tìm đường hỏng thì vẫn có link; gõ sai tên thì tìm gần đúng.
    g.hong_duong.store(true, Ordering::SeqCst);
    let (ma, v) = lam(&st, "chi_duong", "tim_duong", json!({"diem_di": "Ga A", "diem_den": "Cho Bp"})).await;
    assert!(ma == 200 && v["den"]["gan_dung"] == true && v["vi_sao_khong_co_tuyen"].as_str().is_some_and(|c| c.contains("giới hạn")), "{v}");
    let (_, v) = lam(&st, "chi_duong", "tim_dia_diem", json!({"noi": "Ga A"})).await;
    assert_eq!(v["ket_qua"].as_array().map(Vec::len), Some(2), "{v}");
    let (ma, v) = lam(&st, "chi_duong", "tim_duong", json!({"diem_di": "Ga A", "diem_den": "không có thật"})).await;
    assert!(ma == 502 && v.to_string().contains("Không tìm thấy điểm đến"), "{v}");
    let (ma, v) = lam(&st, "chi_duong", "tim_dia_diem", json!({"noi": "https://vi-du.example/maps"})).await;
    assert!(ma == 502 && v.to_string().contains("Google Maps"), "{v}");

    // Nơi đi, nơi đến không nằm trong nhật ký.
    let (_, v) = qt(&st, "GET", "/api/nhat-ky", Value::Null).await;
    assert!(v.to_string().contains("tim_duong") && !v.to_string().contains("Ga A"), "{v}");
}

#[tokio::test]
async fn ban_tin_gom_gui_mot_lan_va_giu_lai_khi_hong() {
    let tam = Tam::tao(&["tien-ich-doi-song"]);
    let (st, _) = chuan_bi(&tam).await;
    let kenh = Arc::new(Kenh::default());
    st.quan_tri.gui_ra.dang_ky(kenh.clone());
    assert_eq!(qt(&st, "PUT", "/api/so-thiet-bi/bao", json!({"bat": false, "dich": [{"module": "kenh-gia"}]})).await.0, 200);
    for (nd, ma_muc) in [("Họp 9 giờ", "a"), ("Họp 9 giờ", "a"), ("Đón con", "b")] {
        let (ma, v) = lam(&st, "tin_tuc", "them_muc", json!({"ban_tin": "Sáng", "noi_dung": nd, "ma_muc": ma_muc})).await;
        assert_eq!(ma, 200, "{v}");
    }
    kenh.hong.store(true, Ordering::SeqCst);
    assert_eq!(lam(&st, "tin_tuc", "gui_ngay", json!({"ban_tin": "Sáng"})).await.0, 502);
    kenh.hong.store(false, Ordering::SeqCst);
    let (_, v) = lam(&st, "tin_tuc", "gui_ngay", json!({"ban_tin": "Sáng"})).await;
    assert_eq!(v["da_gui"], 2, "{v}");
    assert_eq!(lam(&st, "tin_tuc", "gui_ngay", json!({"ban_tin": "Sáng"})).await.1["da_gui"], 0);
    let tin = kenh.tin.lock().expect("khoá").clone();
    assert!(tin.len() == 1 && tin[0].starts_with("📬 Sáng\n• ") && tin[0].contains("Đón con"), "{tin:?}");

    let (_, v) = lam(&st, "tin_tuc", "dat_gio", json!({"ban_tin": "Sáng", "gio": "18h30, 7:0"})).await;
    assert_eq!(v["gio_gui"], json!(["07:00", "18:30"]), "{v}");
    assert_eq!(lam(&st, "tin_tuc", "dat_gio", json!({"ban_tin": "Sáng", "gio": "sáng sớm"})).await.0, 502);
    let (_, v) = lam(&st, "tin_tuc", "danh_sach", json!({})).await;
    assert_eq!((v["ban_tin"][0]["gio_gui"][1].as_str(), v["ban_tin"][0]["dang_cho"].as_array().map(Vec::len)), (Some("18:30"), Some(0)), "{v}");
}

#[tokio::test]
async fn khoa_khach_va_tat_goi_mang() {
    let tam = Tam::tao(&["tien-ich-doi-song"]);
    let khach = khoa_khach(&tam);
    tam.ghi("khoa_khach.json", &{
        let mut k: Value = serde_json::from_str(&tam.doc("khoa_khach.json")).expect("JSON");
        k["khoa"][0]["pham_vi"] = json!(["thiet_bi:ghi"]);
        k
    });
    let (st, g) = chuan_bi(&tam).await;
    for (viec, ts) in [("dat_gio", json!({"ban_tin": "a", "gio": "07:00"})), ("gui_ngay", json!({"ban_tin": "a"})), ("danh_sach", json!({})), ("xoa", json!({"ban_tin": "a"}))] {
        let than = json!({"hanh_dong": viec, "tham_so": ts, "xac_nhan": true});
        assert_eq!(goi(&st, "POST", "/api/thiet-bi/tienich.tin_tuc/hanh-dong", None, than.clone()).await.0, 401, "{viec}");
        assert_eq!(goi(&st, "POST", "/api/thiet-bi/tienich.tin_tuc/hanh-dong", Some(&khach), than).await.0, 403, "{viec}");
    }
    let (ma, v) = qt(&st, "POST", "/api/modules/tien-ich-doi-song/cai", json!({"cau_hinh": {"bat_tim_duong": "0"}})).await;
    assert_eq!(ma, 200, "{v}");
    assert_eq!(lam(&st, "chi_duong", "tim_dia_diem", json!({"noi": "Ga A"})).await.0, 404);
    assert!(g.goi.lock().expect("khoá").is_empty());
}
