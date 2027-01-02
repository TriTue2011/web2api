//! Module tien-ich-doi-song qua API thật của lõi, với máy chủ bản đồ giả trên loopback.

mod chung_module;

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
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
    /// Trần số tin gửi được, 0 là không giới hạn: để thử hỏng giữa chừng.
    tran_gui: AtomicUsize,
    /// Kênh đang chờ: lượt gửi đứng yên cho tới khi test thả ra.
    chan: AtomicBool,
    /// Số lượt gửi đã bắt đầu, kể cả lượt đang chờ.
    dang_gui: AtomicUsize,
    /// Kênh không xác minh được kết quả gửi.
    khong_ro: AtomicBool,
    /// Mã lô đã nhận: nơi nhận khử trùng theo mã lô đi kèm tin.
    lo_da_nhan: Mutex<Vec<String>>,
    tin: Mutex<Vec<String>>,
}

impl KenhRaProvider for Kenh {
    fn id(&self) -> &str {
        "kenh-gia"
    }
    fn kenh_ra(&self) -> Result<Vec<KenhDich>, String> {
        Ok(vec![serde_json::from_value(json!({"kenh_id": "chu"})).expect("kênh")])
    }
    fn da_nhan_lo<'a>(&'a self, _: &'a str, ma_lo: &'a str) -> BoxFuture<'a, Option<bool>> {
        Box::pin(async move {
            if self.khong_ro.load(Ordering::SeqCst) {
                return None;
            }
            Some(self.lo_da_nhan.lock().expect("khoá").iter().any(|ma| ma == ma_lo))
        })
    }
    fn gui_tin(&self, _: KenhDich, noi_dung: Value) -> BoxFuture<'_, Result<Value, String>> {
        Box::pin(async move {
            self.dang_gui.fetch_add(1, Ordering::SeqCst);
            while self.chan.load(Ordering::SeqCst) {
                tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            }
            let tran = self.tran_gui.load(Ordering::SeqCst);
            if self.hong.load(Ordering::SeqCst) || (tran > 0 && self.tin.lock().expect("khoá").len() >= tran) {
                return Err("mất mạng".into());
            }
            let van_ban = noi_dung["van_ban"].as_str().unwrap_or("").to_string();
            // Khử trùng theo trường mã lô đi kèm, không theo chữ người nhận thấy.
            if let Some(ma_lo) = noi_dung["ma_lo"].as_str() {
                let mut da_nhan = self.lo_da_nhan.lock().expect("khoá");
                if da_nhan.iter().any(|m| m == ma_lo) {
                    return Ok(json!({"ok": true, "trung": true}));
                }
                da_nhan.push(ma_lo.to_string());
            }
            self.tin.lock().expect("khoá").push(van_ban);
            Ok(json!({"ok": true}))
        })
    }
}

/// Chờ tới khi điều kiện đúng, tối đa khoảng 30 giây.
async fn cho_den(mut dieu_kien: impl FnMut() -> bool, mo_ta: &str) {
    for _ in 0..3000 {
        if dieu_kien() {
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    panic!("chờ quá lâu: {mo_ta}");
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
async fn gui_lai_khong_gui_muc_da_bi_cat_khoi_hang() {
    let tam = Tam::tao(&["tien-ich-doi-song"]);
    let cho: Vec<Value> = (0..60).map(|i| json!({
        "luc": 1, "noi_dung": format!("mục {i}."), "id_muc": format!("m{i}")
    })).collect();
    tam.ghi("du_lieu/tien-ich-doi-song/ban_tin.json", &json!({"Sáng": {"cho": cho}}));
    let (st, _) = chuan_bi(&tam).await;
    let kenh = Arc::new(Kenh::default());
    st.quan_tri.gui_ra.dang_ky(kenh.clone());
    assert_eq!(qt(&st, "PUT", "/api/so-thiet-bi/bao", json!({"bat": false, "dich": [{"module": "kenh-gia"}]})).await.0, 200);
    kenh.hong.store(true, Ordering::SeqCst);
    assert_eq!(lam(&st, "tin_tuc", "gui_ngay", json!({"ban_tin": "Sáng"})).await.0, 502);
    let (ma, v) = lam(&st, "tin_tuc", "them_muc", json!({"ban_tin": "Sáng", "noi_dung": "mục mới"})).await;
    assert_eq!((ma, v["da_bo_muc_cu"].as_u64()), (200, Some(1)), "{v}");
    kenh.hong.store(false, Ordering::SeqCst);
    let (ma, v) = lam(&st, "tin_tuc", "gui_ngay", json!({"ban_tin": "Sáng"})).await;
    assert_eq!((ma, v["da_gui"].as_u64()), (200, Some(60)), "{v}");
    let tin = kenh.tin.lock().expect("khoá").join("\n");
    assert!(!tin.contains("mục 0.") && tin.contains("mục mới"));
    for i in 1..60 {
        assert_eq!(tin.matches(&format!("mục {i}.")).count(), 1);
    }
}

#[tokio::test]
async fn lo_chua_ro_ket_qua_gui_lai_toi_da_ba_lan_roi_bo() {
    let tam = Tam::tao(&["tien-ich-doi-song"]);
    let tep = "du_lieu/tien-ich-doi-song/ban_tin.json";
    let lo = json!({
        "ma_lo": "lo-thu", "id_muc": ["muc-thu"], "dang_gui": true, "cuoi": true, "moc": "",
        "tin": "Tin thử\n(mã lô lo-thu)", "dich": [{"module": "kenh-gia", "kenh_id": "chu"}]
    });
    tam.ghi(tep, &json!({"Sáng": {
        "cho": [{"luc": 1, "noi_dung": "Tin thử", "id_muc": "muc-thu"}], "lo": lo
    }}));
    let (st, _) = chuan_bi(&tam).await;
    let kenh = Arc::new(Kenh::default());
    kenh.khong_ro.store(true, Ordering::SeqCst);
    // Kênh trả lỗi không chắc kết quả: mỗi lượt gửi lại vẫn không rõ đã tới chưa.
    kenh.hong.store(true, Ordering::SeqCst);
    st.quan_tri.gui_ra.dang_ky(kenh.clone());
    assert_eq!(qt(&st, "PUT", "/api/so-thiet-bi/bao", json!({"bat": false, "dich": [{"module": "kenh-gia"}]})).await.0, 200);
    let ts = json!({"ban_tin": "Sáng"});
    // Không đối soát được thì gửi lại đúng lô, tối đa 3 lần, đếm bền trong kho.
    for lan in 1..=3 {
        let (ma, v) = lam(&st, "tin_tuc", "gui_ngay", ts.clone()).await;
        assert_eq!(ma, 502, "{v}");
        assert_eq!(kenh.dang_gui.load(Ordering::SeqCst), lan);
        let kho: Value = serde_json::from_str(&tam.doc(tep)).expect("kho");
        assert_eq!(kho["Sáng"]["lo"]["lan"], lan, "{kho}");
        assert_eq!(kho["Sáng"]["lo"]["dang_gui"], true, "{kho}");
        assert_eq!(kho["Sáng"]["cho"][0]["id_muc"], "muc-thu");
    }
    // Đủ 3 lần mà vẫn không rõ: bỏ lô cùng mục của nó, không chặn nguồn này nữa.
    let (ma, v) = lam(&st, "tin_tuc", "gui_ngay", ts.clone()).await;
    assert_eq!((ma, v["da_gui"].as_u64()), (200, Some(0)), "{v}");
    assert_eq!(kenh.dang_gui.load(Ordering::SeqCst), 3);
    let kho: Value = serde_json::from_str(&tam.doc(tep)).expect("kho");
    assert!(kho["Sáng"]["lo"].is_null() && kho["Sáng"]["cho"] == json!([]), "{kho}");
    // Mục mới thêm vào sau đó vẫn gửi được, và tin không còn dòng mã lô.
    let (ma, v) = lam(&st, "tin_tuc", "them_muc", json!({"ban_tin": "Sáng", "noi_dung": "mục mới"})).await;
    assert_eq!(ma, 200, "{v}");
    kenh.hong.store(false, Ordering::SeqCst);
    let (ma, v) = lam(&st, "tin_tuc", "gui_ngay", ts.clone()).await;
    assert_eq!((ma, v["da_gui"].as_u64()), (200, Some(1)), "{v}");
    assert_eq!(kenh.dang_gui.load(Ordering::SeqCst), 4);
    let tin = kenh.tin.lock().expect("khoá").clone();
    assert!(tin.len() == 1 && tin[0].contains("mục mới") && !tin[0].contains("(mã lô "), "{tin:?}");
    // Kênh xác nhận chưa nhận: khôi phục lô cũ đã bị bỏ ở trên rồi gửi lại đúng lô đó một lần.
    tam.ghi(tep, &json!({"Sáng": {
        "cho": [{"luc": 1, "noi_dung": "Tin thử", "id_muc": "muc-thu"}], "lo": lo
    }}));
    kenh.khong_ro.store(false, Ordering::SeqCst);
    let (ma, v) = lam(&st, "tin_tuc", "gui_ngay", ts.clone()).await;
    assert_eq!((ma, v["da_gui"].as_u64()), (200, Some(1)), "{v}");
    assert_eq!(kenh.dang_gui.load(Ordering::SeqCst), 5);
    // Lô cũ còn dòng mã lô trong chữ đã lưu: gửi lại thì bỏ dòng đó.
    assert_eq!(kenh.tin.lock().expect("khoá").last().map(String::as_str), Some("Tin thử"));
    // Khôi phục bản trước khi dọn: kênh đã nhận thì chỉ dọn hàng.
    tam.ghi(tep, &json!({"Sáng": {
        "cho": [{"luc": 1, "noi_dung": "Tin thử", "id_muc": "muc-thu"}], "lo": lo
    }}));
    assert_eq!(lam(&st, "tin_tuc", "gui_ngay", ts).await.0, 200);
    assert_eq!(kenh.dang_gui.load(Ordering::SeqCst), 5);
    let (_, v) = lam(&st, "tin_tuc", "danh_sach", json!({})).await;
    assert_eq!(v["ban_tin"][0]["dang_cho"], json!([]));
}

#[tokio::test]
async fn dich_da_nhan_lo_thi_khong_gui_lai() {
    let tam = Tam::tao(&["tien-ich-doi-song"]);
    let tep = "du_lieu/tien-ich-doi-song/ban_tin.json";
    tam.ghi(tep, &json!({"Sáng": {
        "cho": [{"luc": 1, "noi_dung": "Tin thử", "id_muc": "muc-thu"}],
        "lo": {
            "ma_lo": "lo-thu", "id_muc": ["muc-thu"], "dang_gui": true, "cuoi": true, "moc": "",
            "tin": "Tin thử\n(mã lô lo-thu)",
            "dich": [{"module": "kenh-cu", "kenh_id": "chu"}, {"module": "kenh-gia", "kenh_id": "chu"}]
        }
    }}));
    let (st, _) = chuan_bi(&tam).await;
    let kenh = Arc::new(Kenh::default());
    st.quan_tri.gui_ra.dang_ky(kenh.clone());
    assert_eq!(qt(&st, "PUT", "/api/so-thiet-bi/bao", json!({"bat": false, "dich": [{"module": "kenh-gia"}]})).await.0, 200);
    let ts = json!({"ban_tin": "Sáng"});
    kenh.lo_da_nhan.lock().expect("khoá").push("lo-thu".into());
    assert_eq!(lam(&st, "tin_tuc", "gui_ngay", ts).await.0, 200);
    assert_eq!(kenh.dang_gui.load(Ordering::SeqCst), 0);
    let (_, v) = lam(&st, "tin_tuc", "danh_sach", json!({})).await;
    assert_eq!(v["ban_tin"][0]["dang_cho"], json!([]));
}

#[tokio::test]
async fn lo_da_nhan_ghi_don_hong_roi_cat_dau_hang_khong_gui_trung() {
    let tam = Tam::tao(&["tien-ich-doi-song"]);
    let tep = "du_lieu/tien-ich-doi-song/ban_tin.json";
    let cho: Vec<Value> = (0..60).map(|i| json!({
        "luc": 1, "noi_dung": format!("mục {i}."), "id_muc": format!("m{i}")
    })).collect();
    tam.ghi(tep, &json!({"Sáng": {"cho": cho}}));
    let (st, _) = chuan_bi(&tam).await;
    let kenh = Arc::new(Kenh::default());
    kenh.chan.store(true, Ordering::SeqCst);
    st.quan_tri.gui_ra.dang_ky(kenh.clone());
    assert_eq!(qt(&st, "PUT", "/api/so-thiet-bi/bao", json!({"bat": false, "dich": [{"module": "kenh-gia"}]})).await.0, 200);
    let st_gui = st.clone();
    let gui = tokio::spawn(async move { lam(&st_gui, "tin_tuc", "gui_ngay", json!({"ban_tin": "Sáng"})).await });
    cho_den(|| kenh.dang_gui.load(Ordering::SeqCst) == 1, "đã ghi lô trước khi gửi").await;

    // Chặn riêng kho hàng trong lúc kênh trả xác nhận, giữ nguyên bản đã ghi trước khi gửi.
    let duong = st.cau_hinh.data_dir.join(tep);
    let cu = duong.with_extension("cu");
    std::fs::rename(&duong, &cu).expect("giữ kho");
    std::fs::create_dir(&duong).expect("chặn kho");
    kenh.chan.store(false, Ordering::SeqCst);
    let (ma, v) = gui.await.expect("lượt gửi");
    assert_eq!(ma, 502, "{v}");
    assert!(v["error"]["message"].as_str().is_some_and(|s| s.contains("Đã gửi 60 mục")), "{v}");
    assert_eq!(kenh.tin.lock().expect("khoá").len(), 1);
    std::fs::remove_dir(&duong).expect("mở kho");
    std::fs::rename(&cu, &duong).expect("trả kho");

    let (ma, v) = lam(&st, "tin_tuc", "them_muc", json!({"ban_tin": "Sáng", "noi_dung": "mục mới"})).await;
    assert_eq!((ma, v["da_bo_muc_cu"].as_u64()), (200, Some(1)), "{v}");
    // Nạp lại module để mất xác nhận trong RAM.
    assert_eq!(qt(&st, "POST", "/api/modules/tien-ich-doi-song/cai", json!({"cau_hinh": {"bat_tim_duong": "0"}})).await.0, 200);
    let (ma, v) = lam(&st, "tin_tuc", "gui_ngay", json!({"ban_tin": "Sáng"})).await;
    assert_eq!((ma, v["da_gui"].as_u64()), (200, Some(1)), "{v}");
    assert_eq!(kenh.dang_gui.load(Ordering::SeqCst), 2, "không gọi lại kênh cho lô đã nhận");
    let tin = kenh.tin.lock().expect("khoá").clone();
    assert_eq!(tin.len(), 2);
    assert!(tin[1].contains("mục mới"));
    for i in 0..60 {
        assert_eq!(tin.join("\n").matches(&format!("mục {i}.")).count(), 1);
    }
}

#[tokio::test]
async fn ghi_don_hong_bao_so_con_cho_dung_voi_danh_sach() {
    let tam = Tam::tao(&["tien-ich-doi-song"]);
    let tep = "du_lieu/tien-ich-doi-song/ban_tin.json";
    let cho: Vec<Value> = (0..60).map(|i| json!({
        "luc": 1, "noi_dung": format!("mục {i}"), "id_muc": format!("m{i}")
    })).collect();
    tam.ghi(tep, &json!({"Sáng": {"cho": cho}}));
    let (st, _) = chuan_bi(&tam).await;
    let kenh = Arc::new(Kenh::default());
    kenh.chan.store(true, Ordering::SeqCst);
    st.quan_tri.gui_ra.dang_ky(kenh.clone());
    assert_eq!(qt(&st, "PUT", "/api/so-thiet-bi/bao", json!({"bat": false, "dich": [{"module": "kenh-gia"}]})).await.0, 200);
    let st_gui = st.clone();
    let gui = tokio::spawn(async move { lam(&st_gui, "tin_tuc", "gui_ngay", json!({"ban_tin": "Sáng"})).await });
    cho_den(|| kenh.dang_gui.load(Ordering::SeqCst) == 1, "lô đang gửi").await;
    let kho: Value = serde_json::from_str(&tam.doc(tep)).expect("kho");
    assert_eq!(kho["Sáng"]["lo"]["dich"], json!([{"module": "kenh-gia", "kenh_id": "chu"}]));
    let duong = st.cau_hinh.data_dir.join(tep);
    let cu = duong.with_extension("cu");
    std::fs::rename(&duong, &cu).expect("giữ kho");
    std::fs::create_dir(&duong).expect("chặn kho");
    kenh.chan.store(false, Ordering::SeqCst);
    let (ma, v) = gui.await.expect("lượt gửi");
    std::fs::remove_dir(&duong).expect("mở kho");
    std::fs::rename(&cu, &duong).expect("trả kho");
    assert_eq!(ma, 502, "{v}");
    let (ma, ds) = lam(&st, "tin_tuc", "danh_sach", json!({})).await;
    assert_eq!(ma, 200, "{ds}");
    let con = ds["ban_tin"][0]["dang_cho"].as_array().expect("hàng chờ").len();
    assert_eq!(con, 60);
    let dau = format!("Đã gửi 60 mục, còn {con} mục trong hàng chờ. Lỗi:");
    assert!(v["error"]["message"].as_str().is_some_and(|s| s.starts_with(&dau)), "{v}");
    assert_eq!(kenh.dang_gui.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn chia_tin_khong_co_dong_ma_lo() {
    let tam = Tam::tao(&["tien-ich-doi-song"]);
    let (st, _) = chuan_bi(&tam).await;
    let kenh = Arc::new(Kenh::default());
    st.quan_tri.gui_ra.dang_ky(kenh.clone());
    assert_eq!(qt(&st, "PUT", "/api/so-thiet-bi/bao", json!({"bat": false, "dich": [{"module": "kenh-gia"}]})).await.0, 200);
    // Tiêu đề và hai dòng vừa đúng 3.500 ký tự khi không còn dòng mã lô.
    let dai = 3500 - "📬 Sáng\n• 00:00 \n• 00:00 ".chars().count();
    let a = "á".repeat(2000);
    let b = "b".repeat(dai - 2000);
    for nd in [&a, &b] {
        let (ma, v) = lam(&st, "tin_tuc", "them_muc", json!({"ban_tin": "Sáng", "noi_dung": nd})).await;
        assert_eq!(ma, 200, "{v}");
    }
    let (ma, v) = lam(&st, "tin_tuc", "gui_ngay", json!({"ban_tin": "Sáng"})).await;
    assert_eq!((ma, v["da_gui"].as_u64()), (200, Some(2)), "{v}");
    let tin = kenh.tin.lock().expect("khoá");
    assert_eq!(tin.len(), 1);
    assert!(tin[0].chars().count() <= 3500 && !tin[0].contains("(mã lô "));
    assert!(tin[0].contains(&a) && tin[0].contains(&b));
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

#[tokio::test]
async fn may_tinh_qua_api_va_khong_phu_thuoc_tim_duong() {
    let tam = Tam::tao(&["tien-ich-doi-song"]);
    let st = tam.trang_thai();
    let (ma, v) = qt(&st, "POST", "/api/modules/tien-ich-doi-song/cai", json!({"cau_hinh": {"bat_tim_duong": "0"}})).await;
    assert_eq!(ma, 200, "{v}");
    // Xác nhận được tức mục có trong danh sách dù phần chỉ đường đang tắt.
    assert_eq!(qt(&st, "POST", "/api/thiet-bi/tienich.may_tinh/xac-nhan", json!({})).await.0, 200);
    let (ma, v) = lam(&st, "may_tinh", "tra_no", json!({"so_no": 20000000, "lai_phan_tram_nam": 30, "tra_moi_thang": 2000000})).await;
    assert_eq!(ma, 200, "{v}");
    assert_eq!(v["so_thang"].as_i64(), Some(12), "{v}");
}

#[tokio::test]
async fn gui_mot_phan_bao_dung_so_da_gui_va_con_cho() {
    let tam = Tam::tao(&["tien-ich-doi-song"]);
    let (st, _) = chuan_bi(&tam).await;
    let kenh = Arc::new(Kenh::default());
    st.quan_tri.gui_ra.dang_ky(kenh.clone());
    assert_eq!(qt(&st, "PUT", "/api/so-thiet-bi/bao", json!({"bat": false, "dich": [{"module": "kenh-gia"}]})).await.0, 200);
    // Hai mục giống hệt, mỗi mục một tin riêng vì dài: tin đầu gửi xong, tin sau mất mạng.
    for ma_muc in ["a", "b"] {
        let (ma, v) = lam(&st, "tin_tuc", "them_muc", json!({"ban_tin": "Sáng", "noi_dung": "x".repeat(2000), "ma_muc": ma_muc})).await;
        assert_eq!(ma, 200, "{v}");
    }
    kenh.tran_gui.store(1, Ordering::SeqCst);
    let (ma, v) = lam(&st, "tin_tuc", "gui_ngay", json!({"ban_tin": "Sáng"})).await;
    assert_eq!(ma, 502, "{v}");
    assert_eq!(v["error"]["code"], "upstream_error", "{v}");
    assert_eq!(v["error"]["message"], "Đã gửi 1 mục, còn 1 mục trong hàng chờ. Lỗi: kenh-gia: Gửi thất bại.", "{v}");
    assert_eq!(kenh.tin.lock().expect("khoá").len(), 1);
    let (_, v) = lam(&st, "tin_tuc", "danh_sach", json!({})).await;
    assert_eq!(v["ban_tin"][0]["dang_cho"].as_array().map(Vec::len), Some(1), "{v}");
    // Gửi tiếp chỉ gửi mục còn lại, không lặp mục đầu và không mất mục giống hệt.
    kenh.tran_gui.store(0, Ordering::SeqCst);
    let (ma, v) = lam(&st, "tin_tuc", "gui_ngay", json!({"ban_tin": "Sáng"})).await;
    assert_eq!(ma, 200, "{v}");
    assert_eq!(v["da_gui"], 1, "{v}");
    assert!(v.get("con_cho").is_none(), "{v}");
    assert_eq!(kenh.tin.lock().expect("khoá").len(), 2);
    let (_, v) = lam(&st, "tin_tuc", "danh_sach", json!({})).await;
    assert_eq!(v["ban_tin"][0]["dang_cho"].as_array().map(Vec::len), Some(0), "{v}");
}

#[tokio::test]
async fn huy_lich_b_trong_luc_a_dang_gui_thi_b_khong_duoc_gui() {
    let tam = Tam::tao(&["tien-ich-doi-song"]);
    // Hai bản tin cùng đến giờ từ trước khi cài module; vòng canh gửi A trước, B sau.
    let muc = |nd: &str| json!({"luc": 0, "noi_dung": nd, "id_muc": nd});
    tam.ghi("du_lieu/tien-ich-doi-song/ban_tin.json", &json!({
        "A-sang": {"gio": ["00:00"], "xong": "", "cho": [muc("tin A")], "da_xem": []},
        "B-sang": {"gio": ["00:00"], "xong": "", "cho": [muc("tin B")], "da_xem": []},
        "C-cuoi": {"gio": ["00:00"], "xong": "", "cho": [], "da_xem": []},
    }));
    let (st, _) = chuan_bi(&tam).await;
    let kenh = Arc::new(Kenh::default());
    kenh.chan.store(true, Ordering::SeqCst);
    st.quan_tri.gui_ra.dang_ky(kenh.clone());
    assert_eq!(qt(&st, "PUT", "/api/so-thiet-bi/bao", json!({"bat": false, "dich": [{"module": "kenh-gia"}]})).await.0, 200);
    // A đang gửi và kênh đang chờ: quản trị huỷ lịch B ngay lúc này.
    cho_den(|| kenh.dang_gui.load(Ordering::SeqCst) >= 1, "A bắt đầu gửi").await;
    let (ma, v) = lam(&st, "tin_tuc", "dat_gio", json!({"ban_tin": "B-sang", "gio": ""})).await;
    assert_eq!((ma, v["gio_gui"].clone()), (200, json!([])), "{v}");
    kenh.chan.store(false, Ordering::SeqCst);
    cho_den(|| kenh.tin.lock().expect("khoá").len() == 1, "A gửi xong").await;
    // C đứng sau B trong cùng lượt canh, không có mục nên chỉ ghi mốc.
    cho_den(|| {
        let kho: Value = serde_json::from_str(&tam.doc("du_lieu/tien-ich-doi-song/ban_tin.json")).expect("đọc kho");
        kho["C-cuoi"]["xong"].as_str().is_some_and(|m| !m.is_empty())
    }, "canh xong nguồn cuối").await;
    let tin = kenh.tin.lock().expect("khoá").clone();
    assert!(tin.len() == 1 && tin[0].contains("tin A"), "B đã huỷ lịch mà vẫn gửi: {tin:?}");
    // Mục của B còn nguyên trong hàng chờ, không bị ghi nhận là đã xử lý.
    let (_, v) = lam(&st, "tin_tuc", "danh_sach", json!({})).await;
    let b = v["ban_tin"].as_array().expect("danh sách").iter().find(|n| n["ban_tin"] == "B-sang").expect("B");
    assert_eq!(b["dang_cho"].as_array().map(Vec::len), Some(1), "{v}");
}

#[tokio::test]
async fn huy_lich_cung_nguon_cho_lo_dang_gui_va_chan_lo_ke_tiep() {
    let tam = Tam::tao(&["tien-ich-doi-song"]);
    let muc = |id: &str| json!({"luc": 1, "noi_dung": id.repeat(2000), "id_muc": id});
    tam.ghi("du_lieu/tien-ich-doi-song/ban_tin.json", &json!({
        "Sáng": {"gio": ["00:00"], "xong": "", "cho": [muc("a"), muc("b")]}
    }));
    let (st, _) = chuan_bi(&tam).await;
    let kenh = Arc::new(Kenh::default());
    kenh.chan.store(true, Ordering::SeqCst);
    st.quan_tri.gui_ra.dang_ky(kenh.clone());
    assert_eq!(qt(&st, "PUT", "/api/so-thiet-bi/bao", json!({"bat": false, "dich": [{"module": "kenh-gia"}]})).await.0, 200);
    cho_den(|| kenh.dang_gui.load(Ordering::SeqCst) == 1, "lô đầu đang gửi").await;
    let huy = lam(&st, "tin_tuc", "dat_gio", json!({"ban_tin": "Sáng", "gio": ""}));
    tokio::pin!(huy);
    assert!(tokio::time::timeout(std::time::Duration::from_millis(100), &mut huy).await.is_err());
    kenh.chan.store(false, Ordering::SeqCst);
    let (ma, v) = huy.await;
    assert_eq!((ma, v["gio_gui"].clone()), (200, json!([])), "{v}");
    let (_, ds) = lam(&st, "tin_tuc", "danh_sach", json!({})).await;
    let cho = ds["ban_tin"][0]["dang_cho"].as_array().expect("hàng chờ");
    assert_eq!(cho.len(), 1);
    assert_eq!(cho[0]["noi_dung"], "b".repeat(2000));
    assert_eq!(kenh.dang_gui.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn canh_tiep_quan_lo_gui_ngay_ghi_don_hong_khong_gui_muc_moi_theo_moc_cu() {
    let tam = Tam::tao(&["tien-ich-doi-song"]);
    let tep = "du_lieu/tien-ich-doi-song/ban_tin.json";
    tam.ghi(tep, &json!({"Sáng": {
        "gio": ["00:00"], "xong": "",
        "cho": [{"luc": 1, "noi_dung": "mục đầu", "id_muc": "dau"}]
    }}));
    let (st, _) = chuan_bi(&tam).await;
    let kenh = Arc::new(Kenh::default());
    st.quan_tri.gui_ra.dang_ky(kenh.clone());
    assert_eq!(qt(&st, "PUT", "/api/so-thiet-bi/bao", json!({"bat": false, "dich": [{"module": "kenh-gia"}]})).await.0, 200);
    kenh.hong.store(true, Ordering::SeqCst);
    assert_eq!(lam(&st, "tin_tuc", "gui_ngay", json!({"ban_tin": "Sáng"})).await.0, 502);
    let kho: Value = serde_json::from_str(&tam.doc(tep)).expect("kho");
    assert_eq!(kho["Sáng"]["lo"]["moc"], "");

    kenh.chan.store(true, Ordering::SeqCst);
    kenh.hong.store(false, Ordering::SeqCst);
    cho_den(|| kenh.dang_gui.load(Ordering::SeqCst) == 2, "vòng canh tiếp quản lô").await;
    let duong = st.cau_hinh.data_dir.join(tep);
    let cu = duong.with_extension("cu");
    std::fs::rename(&duong, &cu).expect("giữ kho");
    std::fs::create_dir(&duong).expect("chặn kho");
    kenh.chan.store(false, Ordering::SeqCst);
    cho_den(|| kenh.tin.lock().expect("khoá").len() == 1, "kênh đã nhận").await;
    cho_den(|| {
        let ds = tam.doc("du_lieu/tien-ich-doi-song/ban_tin_da_nhan.json");
        serde_json::from_str::<Vec<String>>(&ds).is_ok_and(|ds| ds.len() == 1)
    }, "đã lưu xác nhận riêng").await;
    std::fs::remove_dir(&duong).expect("mở kho");
    std::fs::rename(&cu, &duong).expect("trả kho");

    let (ma, v) = lam(&st, "tin_tuc", "them_muc", json!({"ban_tin": "Sáng", "noi_dung": "mục mới"})).await;
    assert_eq!(ma, 200, "{v}");
    // Nạp lại để vòng canh thử hoàn tất ngay nhịp tới.
    assert_eq!(qt(&st, "POST", "/api/modules/tien-ich-doi-song/cai", json!({"cau_hinh": {"bat_tim_duong": "0"}})).await.0, 200);
    cho_den(|| {
        let kho: Value = serde_json::from_str(&tam.doc(tep)).expect("kho");
        kho["Sáng"]["xong"].as_str().is_some_and(|m| m.ends_with(" 00:00"))
    }, "ghi lại mốc đã phục vụ").await;
    assert_eq!(kenh.dang_gui.load(Ordering::SeqCst), 2);
    let (_, v) = lam(&st, "tin_tuc", "danh_sach", json!({})).await;
    let cho = v["ban_tin"][0]["dang_cho"].as_array().expect("hàng chờ");
    assert_eq!(cho.len(), 1);
    assert_eq!(cho[0]["noi_dung"], "mục mới");
}

#[tokio::test]
async fn cat_muc_dang_gui_khong_xoa_muc_cung_luc_cung_noi_dung_o_lo_sau() {
    let tam = Tam::tao(&["tien-ich-doi-song"]);
    let cho: Vec<Value> = (0..60).map(|i| json!({
        "luc": 1, "noi_dung": "x".repeat(2000), "id_muc": format!("m{i}")
    })).collect();
    tam.ghi("du_lieu/tien-ich-doi-song/ban_tin.json", &json!({"Sáng": {"cho": cho}}));
    let (st, _) = chuan_bi(&tam).await;
    let kenh = Arc::new(Kenh::default());
    kenh.chan.store(true, Ordering::SeqCst);
    kenh.tran_gui.store(1, Ordering::SeqCst);
    st.quan_tri.gui_ra.dang_ky(kenh.clone());
    assert_eq!(qt(&st, "PUT", "/api/so-thiet-bi/bao", json!({"bat": false, "dich": [{"module": "kenh-gia"}]})).await.0, 200);
    let st_gui = st.clone();
    let dang_gui = tokio::spawn(async move { lam(&st_gui, "tin_tuc", "gui_ngay", json!({"ban_tin": "Sáng"})).await });
    cho_den(|| kenh.dang_gui.load(Ordering::SeqCst) == 1, "lô đầu đang gửi").await;
    let (ma, v) = lam(&st, "tin_tuc", "them_muc", json!({"ban_tin": "Sáng", "noi_dung": "mục mới"})).await;
    assert_eq!((ma, v["da_bo_muc_cu"].as_u64()), (200, Some(1)), "{v}");
    kenh.chan.store(false, Ordering::SeqCst);
    let (ma, v) = dang_gui.await.expect("lượt gửi");
    assert_eq!(ma, 502, "{v}");
    assert_eq!(v["error"]["message"], "Đã gửi 1 mục, còn 60 mục trong hàng chờ. Lỗi: kenh-gia: Gửi thất bại.", "{v}");
    let (_, v) = lam(&st, "tin_tuc", "danh_sach", json!({})).await;
    let cho = v["ban_tin"][0]["dang_cho"].as_array().expect("hàng chờ");
    assert_eq!(cho.len(), 60);
    assert_eq!(cho[59]["noi_dung"], "mục mới");
    assert_eq!(kenh.tin.lock().expect("khoá").len(), 1);
}

#[tokio::test]
async fn cat_dau_hang_trong_luc_kenh_dang_cho_khong_xoa_oan_muc_giong_het() {
    let tam = Tam::tao(&["tien-ich-doi-song"]);
    let (st, _) = chuan_bi(&tam).await;
    let kenh = Arc::new(Kenh::default());
    st.quan_tri.gui_ra.dang_ky(kenh.clone());
    assert_eq!(qt(&st, "PUT", "/api/so-thiet-bi/bao", json!({"bat": false, "dich": [{"module": "kenh-gia"}]})).await.0, 200);
    // Đầy hàng chờ bằng các mục giống hệt nhau.
    for i in 0..60 {
        let (ma, v) = lam(&st, "tin_tuc", "them_muc", json!({"ban_tin": "Sáng", "noi_dung": "giống hệt", "ma_muc": format!("m{i}")})).await;
        assert_eq!(ma, 200, "{v}");
    }
    kenh.chan.store(true, Ordering::SeqCst);
    let st_gui = st.clone();
    let dang_gui = tokio::spawn(async move { lam(&st_gui, "tin_tuc", "gui_ngay", json!({"ban_tin": "Sáng"})).await });
    cho_den(|| kenh.dang_gui.load(Ordering::SeqCst) >= 1, "lô bắt đầu gửi").await;
    // Thêm một mục giống hệt nữa trong lúc kênh đang chờ: đầu hàng bị cắt để nhường chỗ.
    let (ma, v) = lam(&st, "tin_tuc", "them_muc", json!({"ban_tin": "Sáng", "noi_dung": "giống hệt", "ma_muc": "moi"})).await;
    assert_eq!((ma, v["da_bo_muc_cu"].as_u64()), (200, Some(1)), "{v}");
    kenh.chan.store(false, Ordering::SeqCst);
    let (_, v) = dang_gui.await.expect("lượt gửi");
    assert_eq!(v["da_gui"], 60, "{v}");
    // Mục mới thêm không bị xoá oan thay cho mục đầu đã bị cắt.
    let (_, v) = lam(&st, "tin_tuc", "danh_sach", json!({})).await;
    assert_eq!(v["ban_tin"][0]["dang_cho"].as_array().map(Vec::len), Some(1), "{v}");
    assert_eq!(kenh.tin.lock().expect("khoá").len(), 1);
}

#[tokio::test]
async fn doc_trang_xhtml_the_script_tu_dong_khong_nuot_than_bai() {
    let nghe = tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("mở cổng");
    let goc = format!("http://{}", nghe.local_addr().expect("cổng"));
    let bai = "Chữ thật của bài viết. ".repeat(20);
    let trang = format!(
        "<html xmlns=\"http://www.w3.org/1999/xhtml\"><head><title>Bài thử</title><script src=\"app.js\"/></head><body><article><p>{bai}</p></article></body></html>"
    );
    let app = Router::new().fallback(move || {
        let trang = trang.clone();
        async move { ([("content-type", "application/xhtml+xml; charset=utf-8")], trang) }
    });
    tokio::spawn(async move { axum::serve(nghe, app).await });
    let tam = Tam::tao(&["tra-cuu"]);
    let st = tam.trang_thai();
    let (ma, v) = qt(&st, "POST", "/api/modules/tra-cuu/cai", json!({"cau_hinh": {}})).await;
    assert_eq!(ma, 200, "{v}");
    assert_eq!(qt(&st, "POST", "/api/thiet-bi/tracuu.doc_trang/xac-nhan", json!({})).await.0, 200);
    let (ma, v) = qt(&st, "POST", "/api/thiet-bi/tracuu.doc_trang/hanh-dong",
        json!({"hanh_dong": "doc", "tham_so": {"dia_chi": format!("{goc}/bai")}})).await;
    assert_eq!(ma, 200, "{v}");
    assert!(v["noi_dung"].as_str().is_some_and(|c| c.contains("Chữ thật của bài viết")), "{v}");
}

#[tokio::test]
async fn so_cach_doc_hong_thi_suc_khoe_va_hanh_dong_quan_tri_deu_bao_loi() {
    let tam = Tam::tao(&["doc-viettat"]);
    let st = tam.trang_thai();
    let (ma, v) = qt(&st, "POST", "/api/modules/doc-viettat/cai", json!({"cau_hinh": {}})).await;
    assert_eq!(ma, 200, "{v}");
    assert_eq!(qt(&st, "POST", "/api/thiet-bi/doc_viettat.chuan_hoa/xac-nhan", json!({})).await.0, 200);
    let (_, v) = qt(&st, "GET", "/api/modules/doc-viettat/suc-khoe", Value::Null).await;
    assert_eq!(v["ok"], true, "{v}");
    // Sổ cách đọc hỏng: sức khoẻ và hành động quản trị đều phải báo lỗi, không báo sẵn sàng.
    tam.ghi("du_lieu/doc-viettat/doc-viet-tat/cach-doc.json", &json!("không phải sổ"));
    let (_, v) = qt(&st, "GET", "/api/modules/doc-viettat/suc-khoe", Value::Null).await;
    assert_eq!(v["ok"], false, "{v}");
    assert!(v["loi"].as_str().is_some_and(|l| !l.is_empty()), "{v}");
    let (ma, v) = qt(&st, "POST", "/api/thiet-bi/doc_viettat.chuan_hoa/hanh-dong",
        json!({"hanh_dong": "xem_cach_doc", "tham_so": {}})).await;
    assert!(ma != 200 || v["ok"] == false, "{ma} {v}");
    let (_, v) = qt(&st, "GET", "/api/thiet-bi", Value::Null).await;
    assert!(v.to_string().contains("doc_viettat.chuan_hoa"), "{v}");
}

#[tokio::test]
async fn bien_dong_so_luong_giu_dau_am_dau_dong() {
    let tam = Tam::tao(&["doc-viettat"]);
    let st = tam.trang_thai();
    assert_eq!(qt(&st, "POST", "/api/modules/doc-viettat/cai", json!({"cau_hinh": {}})).await.0, 200);
    assert_eq!(qt(&st, "POST", "/api/thiet-bi/doc_viettat.chuan_hoa/xac-nhan", json!({})).await.0, 200);
    let (ma, v) = qt(&st, "POST", "/api/thiet-bi/doc_viettat.chuan_hoa/hanh-dong",
        json!({"hanh_dong": "chuan_hoa_doc", "tham_so": {"van_ban": "Biến động tồn kho:\n-5 chai nước\n-2 chai sữa"}})).await;
    assert_eq!(ma, 200, "{v}");
    assert_eq!(v["ket_qua"]["van_ban_doc"], "Biến động tồn kho:\nâm 5 chai nước\nâm 2 chai sữa", "{v}");
}

#[tokio::test]
async fn he_so_truoc_bien_trong_cong_thuc_khong_phai_tien() {
    let tam = Tam::tao(&["doc-viettat"]);
    let st = tam.trang_thai();
    assert_eq!(qt(&st, "POST", "/api/modules/doc-viettat/cai", json!({"cau_hinh": {}})).await.0, 200);
    assert_eq!(qt(&st, "POST", "/api/thiet-bi/doc_viettat.chuan_hoa/xac-nhan", json!({})).await.0, 200);
    let (ma, v) = qt(&st, "POST", "/api/thiet-bi/doc_viettat.chuan_hoa/hanh-dong",
        json!({"hanh_dong": "chuan_hoa_doc", "tham_so": {"van_ban": "Công thức $2x + 3 = 5$"}})).await;
    assert_eq!(ma, 200, "{v}");
    assert_eq!(v["ket_qua"]["van_ban_doc"], "Công thức 2x + 3 = 5", "{v}");
}

#[tokio::test]
async fn tich_hai_bien_trong_cong_thuc_khong_phai_tien() {
    let tam = Tam::tao(&["doc-viettat"]);
    let st = tam.trang_thai();
    assert_eq!(qt(&st, "POST", "/api/modules/doc-viettat/cai", json!({"cau_hinh": {}})).await.0, 200);
    assert_eq!(qt(&st, "POST", "/api/thiet-bi/doc_viettat.chuan_hoa/xac-nhan", json!({})).await.0, 200);
    let (ma, v) = qt(&st, "POST", "/api/thiet-bi/doc_viettat.chuan_hoa/hanh-dong",
        json!({"hanh_dong": "chuan_hoa_doc", "tham_so": {"van_ban": "Công thức $2 + xy$"}})).await;
    assert_eq!(ma, 200, "{v}");
    assert_eq!(v["ket_qua"]["van_ban_doc"], "Công thức 2 + xy", "{v}");
}

#[tokio::test]
async fn he_so_truoc_ngoac_trong_cong_thuc_khong_phai_tien() {
    let tam = Tam::tao(&["doc-viettat"]);
    let st = tam.trang_thai();
    assert_eq!(qt(&st, "POST", "/api/modules/doc-viettat/cai", json!({"cau_hinh": {}})).await.0, 200);
    assert_eq!(qt(&st, "POST", "/api/thiet-bi/doc_viettat.chuan_hoa/xac-nhan", json!({})).await.0, 200);
    let (ma, v) = qt(&st, "POST", "/api/thiet-bi/doc_viettat.chuan_hoa/hanh-dong",
        json!({"hanh_dong": "chuan_hoa_doc", "tham_so": {"van_ban": "Công thức $2(x + 3) = 10$"}})).await;
    assert_eq!(ma, 200, "{v}");
    assert_eq!(v["ket_qua"]["van_ban_doc"], "Công thức 2(x + 3) = 10", "{v}");
}

#[tokio::test]
async fn dau_dong_cong_thuc_truoc_so_lan_khong_phai_tien() {
    let tam = Tam::tao(&["doc-viettat"]);
    let st = tam.trang_thai();
    assert_eq!(qt(&st, "POST", "/api/modules/doc-viettat/cai", json!({"cau_hinh": {}})).await.0, 200);
    assert_eq!(qt(&st, "POST", "/api/thiet-bi/doc_viettat.chuan_hoa/xac-nhan", json!({})).await.0, 200);
    for (vao, ra) in [("Tính $(x + 1)$ 2 lần", "Tính (x + 1) 2 lần"), ("Tính $2(x + 1)$ 3 lần", "Tính 2(x + 1) 3 lần")] {
        let (ma, v) = qt(&st, "POST", "/api/thiet-bi/doc_viettat.chuan_hoa/hanh-dong",
            json!({"hanh_dong": "chuan_hoa_doc", "tham_so": {"van_ban": vao}})).await;
        assert_eq!(ma, 200, "{v}");
        assert_eq!(v["ket_qua"]["van_ban_doc"], ra, "{v}");
    }
}

#[tokio::test]
async fn hai_khoan_tien_khong_lay_dau_mo_cong_thuc_ke_tiep() {
    let tam = Tam::tao(&["doc-viettat"]);
    let st = tam.trang_thai();
    assert_eq!(qt(&st, "POST", "/api/modules/doc-viettat/cai", json!({"cau_hinh": {}})).await.0, 200);
    assert_eq!(qt(&st, "POST", "/api/thiet-bi/doc_viettat.chuan_hoa/xac-nhan", json!({})).await.0, 200);
    let (ma, v) = qt(&st, "POST", "/api/thiet-bi/doc_viettat.chuan_hoa/hanh-dong",
        json!({"hanh_dong": "chuan_hoa_doc", "tham_so": {"van_ban": "Giá $50 và $60 + phí; công thức $x^2$"}})).await;
    assert_eq!(ma, 200, "{v}");
    assert_eq!(v["ket_qua"]["van_ban_doc"], "Giá 50 đô la Mỹ và 60 đô la Mỹ + phí; công thức x^2", "{v}");
}

#[tokio::test]
async fn giu_nguyen_so_phien_ban_bon_nhom() {
    let tam = Tam::tao(&["doc-viettat"]);
    let st = tam.trang_thai();
    assert_eq!(qt(&st, "POST", "/api/modules/doc-viettat/cai", json!({"cau_hinh": {}})).await.0, 200);
    assert_eq!(qt(&st, "POST", "/api/thiet-bi/doc_viettat.chuan_hoa/xac-nhan", json!({})).await.0, 200);
    let phien_ban = [1, 2, 3, 4].map(|n| n.to_string()).join(".");
    let chu = format!("phiên bản {phien_ban}");
    let (ma, v) = qt(&st, "POST", "/api/thiet-bi/doc_viettat.chuan_hoa/hanh-dong",
        json!({"hanh_dong": "chuan_hoa_doc", "tham_so": {"van_ban": chu}})).await;
    assert_eq!(ma, 200, "{v}");
    assert_eq!(v["ket_qua"]["van_ban_doc"], chu, "{v}");
}

#[tokio::test]
async fn giu_nguyen_so_phien_ban_trong_ngoac() {
    let tam = Tam::tao(&["doc-viettat"]);
    let st = tam.trang_thai();
    assert_eq!(qt(&st, "POST", "/api/modules/doc-viettat/cai", json!({"cau_hinh": {}})).await.0, 200);
    assert_eq!(qt(&st, "POST", "/api/thiet-bi/doc_viettat.chuan_hoa/xac-nhan", json!({})).await.0, 200);
    let phien_ban = [1, 2, 3, 4].map(|n| n.to_string()).join(".");
    let chu = format!("phiên bản ({phien_ban})");
    let (ma, v) = qt(&st, "POST", "/api/thiet-bi/doc_viettat.chuan_hoa/hanh-dong",
        json!({"hanh_dong": "chuan_hoa_doc", "tham_so": {"van_ban": chu}})).await;
    assert_eq!(ma, 200, "{v}");
    assert_eq!(v["ket_qua"]["van_ban_doc"], chu, "{v}");
}

#[tokio::test]
async fn giu_phien_ban_co_tu_bo_nghia_truoc_so() {
    let tam = Tam::tao(&["doc-viettat"]);
    let st = tam.trang_thai();
    assert_eq!(qt(&st, "POST", "/api/modules/doc-viettat/cai", json!({"cau_hinh": {}})).await.0, 200);
    assert_eq!(qt(&st, "POST", "/api/thiet-bi/doc_viettat.chuan_hoa/xac-nhan", json!({})).await.0, 200);
    for nhom in [[1, 2, 3, 4], [1, 100, 100, 100]] {
        let phien_ban = nhom.map(|n| n.to_string()).join(".");
        let chu = format!("Phiên bản mới: {phien_ban}");
        let (ma, v) = qt(&st, "POST", "/api/thiet-bi/doc_viettat.chuan_hoa/hanh-dong",
            json!({"hanh_dong": "chuan_hoa_doc", "tham_so": {"van_ban": chu}})).await;
        assert_eq!(ma, 200, "{v}");
        assert_eq!(v["ket_qua"]["van_ban_doc"], chu, "{v}");
    }
}

#[tokio::test]
async fn giu_phien_ban_co_chu_so_trong_loi_dan() {
    let tam = Tam::tao(&["doc-viettat"]);
    let st = tam.trang_thai();
    assert_eq!(qt(&st, "POST", "/api/modules/doc-viettat/cai", json!({"cau_hinh": {}})).await.0, 200);
    assert_eq!(qt(&st, "POST", "/api/thiet-bi/doc_viettat.chuan_hoa/xac-nhan", json!({})).await.0, 200);
    for nhom in [[1, 2, 3, 4], [1, 100, 100, 100]] {
        let phien_ban = nhom.map(|n| n.to_string()).join(".");
        let chu = format!("Phiên bản Windows 11: {phien_ban}");
        let (ma, v) = qt(&st, "POST", "/api/thiet-bi/doc_viettat.chuan_hoa/hanh-dong",
            json!({"hanh_dong": "chuan_hoa_doc", "tham_so": {"van_ban": chu}})).await;
        assert_eq!(ma, 200, "{v}");
        assert_eq!(v["ket_qua"]["van_ban_doc"], chu, "{v}");
    }
}

#[tokio::test]
async fn giu_phien_ban_co_dau_cham_lien_chu_trong_loi_dan() {
    let tam = Tam::tao(&["doc-viettat"]);
    let st = tam.trang_thai();
    assert_eq!(qt(&st, "POST", "/api/modules/doc-viettat/cai", json!({"cau_hinh": {}})).await.0, 200);
    assert_eq!(qt(&st, "POST", "/api/thiet-bi/doc_viettat.chuan_hoa/xac-nhan", json!({})).await.0, 200);
    let phien_ban = [1, 2, 3, 4].map(|n| n.to_string()).join(".");
    let chu = format!("Phiên bản .NET: {phien_ban}");
    let (ma, v) = qt(&st, "POST", "/api/thiet-bi/doc_viettat.chuan_hoa/hanh-dong",
        json!({"hanh_dong": "chuan_hoa_doc", "tham_so": {"van_ban": chu}})).await;
    assert_eq!(ma, 200, "{v}");
    let doc = v["ket_qua"]["van_ban_doc"].as_str().expect("chữ đọc");
    assert!(doc.contains(&phien_ban) && !doc.contains("chấm"), "{doc}");
}

#[tokio::test]
async fn tong_doanh_thu_khong_co_don_vi_van_doc_la_so() {
    let tam = Tam::tao(&["doc-viettat"]);
    let st = tam.trang_thai();
    assert_eq!(qt(&st, "POST", "/api/modules/doc-viettat/cai", json!({"cau_hinh": {}})).await.0, 200);
    assert_eq!(qt(&st, "POST", "/api/thiet-bi/doc_viettat.chuan_hoa/xac-nhan", json!({})).await.0, 200);
    let tong = ["100"; 4].join(".");
    let chu = format!("Tổng doanh thu: {tong}");
    let (ma, v) = qt(&st, "POST", "/api/thiet-bi/doc_viettat.chuan_hoa/hanh-dong",
        json!({"hanh_dong": "chuan_hoa_doc", "tham_so": {"van_ban": chu}})).await;
    assert_eq!(ma, 200, "{v}");
    assert_eq!(v["ket_qua"]["van_ban_doc"], "Tổng doanh thu: một trăm tỷ một trăm triệu một trăm nghìn một trăm", "{v}");
}

#[tokio::test]
async fn gia_ban_co_phan_thap_phan_khong_bi_tach_thanh_dia_chi_mang() {
    let tam = Tam::tao(&["doc-viettat"]);
    let st = tam.trang_thai();
    assert_eq!(qt(&st, "POST", "/api/modules/doc-viettat/cai", json!({"cau_hinh": {}})).await.0, 200);
    assert_eq!(qt(&st, "POST", "/api/thiet-bi/doc_viettat.chuan_hoa/xac-nhan", json!({})).await.0, 200);
    let tong = ["120"; 4].join(".");
    let chu = format!("Giá bán: {tong},50 đồng");
    let (ma, v) = qt(&st, "POST", "/api/thiet-bi/doc_viettat.chuan_hoa/hanh-dong",
        json!({"hanh_dong": "chuan_hoa_doc", "tham_so": {"van_ban": chu}})).await;
    assert_eq!(ma, 200, "{v}");
    let doc = v["ket_qua"]["van_ban_doc"].as_str().expect("chữ đọc");
    assert!(doc.starts_with("Giá bán: một trăm hai mươi tỷ một trăm hai mươi triệu một trăm hai mươi nghìn một trăm hai mươi phẩy "), "{doc}");
    assert!(doc.ends_with(" đồng") && !doc.contains("chấm") && !doc.contains(','), "{doc}");
}

#[tokio::test]
async fn gia_ban_co_don_vi_tien_trong_ngoac_doc_la_so_tien() {
    let tam = Tam::tao(&["doc-viettat"]);
    let st = tam.trang_thai();
    assert_eq!(qt(&st, "POST", "/api/modules/doc-viettat/cai", json!({"cau_hinh": {}})).await.0, 200);
    assert_eq!(qt(&st, "POST", "/api/thiet-bi/doc_viettat.chuan_hoa/xac-nhan", json!({})).await.0, 200);
    let tong = ["120"; 4].join(".");
    let chu = format!("Giá bán (VNĐ): {tong}");
    let (ma, v) = qt(&st, "POST", "/api/thiet-bi/doc_viettat.chuan_hoa/hanh-dong",
        json!({"hanh_dong": "chuan_hoa_doc", "tham_so": {"van_ban": chu}})).await;
    assert_eq!(ma, 200, "{v}");
    let doc = v["ket_qua"]["van_ban_doc"].as_str().expect("chữ đọc");
    assert!(doc.contains("một trăm hai mươi tỷ một trăm hai mươi triệu một trăm hai mươi nghìn một trăm hai mươi") && !doc.contains("chấm"), "{doc}");
}

#[tokio::test]
async fn doanh_thu_co_tu_bo_nghia_van_doc_theo_hang_nghin() {
    let tam = Tam::tao(&["doc-viettat"]);
    let st = tam.trang_thai();
    assert_eq!(qt(&st, "POST", "/api/modules/doc-viettat/cai", json!({"cau_hinh": {}})).await.0, 200);
    assert_eq!(qt(&st, "POST", "/api/thiet-bi/doc_viettat.chuan_hoa/xac-nhan", json!({})).await.0, 200);
    let tong = ["100"; 4].join(".");
    let chu = format!("Doanh thu tháng này: {tong}");
    let (ma, v) = qt(&st, "POST", "/api/thiet-bi/doc_viettat.chuan_hoa/hanh-dong",
        json!({"hanh_dong": "chuan_hoa_doc", "tham_so": {"van_ban": chu}})).await;
    assert_eq!(ma, 200, "{v}");
    assert_eq!(v["ket_qua"]["van_ban_doc"], "Doanh thu tháng này: một trăm tỷ một trăm triệu một trăm nghìn một trăm", "{v}");
}
