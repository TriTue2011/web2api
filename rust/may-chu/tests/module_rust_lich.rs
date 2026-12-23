#![forbid(unsafe_code)]
//! Lịch ICS chạy bằng Rust với máy chủ lịch GIẢ trên 127.0.0.1.

mod chung_module;

use std::sync::{Arc, Mutex};

use axum::Router;
use axum::extract::State;
use axum::http::{StatusCode, Uri, header};
use axum::response::{IntoResponse, Response};
use chung_module::{Tam, goi, khoa_khach, qt};
use may_chu::thoi_gian::{ghi_iso_utc_secs, unix_now_secs};
use serde_json::{Value, json};

const CAI: &str = "/api/modules/lich-ics/cai";
const MA: &str = "ma-bi-mat-gia-0001";

#[derive(Default)]
struct May {
    luot: Vec<String>,
    hong: bool,
}
type So = Arc<Mutex<May>>;

/// Giờ UTC kiểu ICS, cách bây giờ `giay`.
fn gio(giay: i64) -> String {
    ghi_iso_utc_secs(unix_now_secs() as i64 + giay)[..19].replace(['-', ':'], "") + "Z"
}

async fn tra_loi(State(so): State<So>, u: Uri) -> Response {
    let mut m = so.lock().expect("khoá");
    m.luot.push(u.path().to_string());
    if m.hong {
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    }
    let toi = |d: &str| (StatusCode::FOUND, [(header::LOCATION, d.to_string())]).into_response();
    match u.path() {
        "/nha.ics" => toi(&format!("/that.ics?k={MA}")),
        "/that.ics" => format!(
            "BEGIN:VCALENDAR\r\nBEGIN:VEVENT\r\nUID:1\r\nSUMMARY:<b>Họp</b>\\, nhóm\r\nLOCATION:Phòng 1\r\nDTSTART:{}\r\nDTEND:{}\r\nEND:VEVENT\r\n\
             BEGIN:VEVENT\r\nUID:2\r\nSUMMARY:Tập\r\nDTSTART:{}\r\nRRULE:FREQ=DAILY\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n",
            gio(3600), gio(7200), gio(-30 * 86_400 + 7200)
        )
        .into_response(),
        "/vong" => toi("/vong"),
        "/noi-bo" => toi("http://169.254.169.254/latest/meta-data"),
        "/tep" => toi("file:///etc/passwd"),
        "/dang-nhap" => "<html>đăng nhập</html>".into_response(),
        "/cam" => StatusCode::FORBIDDEN.into_response(),
        "/to" => vec![b'a'; 11 << 20].into_response(),
        _ => StatusCode::NOT_FOUND.into_response(),
    }
}

async fn may_gia() -> (String, So) {
    let nghe = tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("mở cổng");
    let goc = format!("http://{}", nghe.local_addr().expect("cổng"));
    let so = So::default();
    let app = Router::new().fallback(tra_loi).with_state(so.clone());
    tokio::spawn(async move { axum::serve(nghe, app).await });
    (goc, so)
}

#[tokio::test]
async fn cai_xem_su_kien_va_khong_lo_duong_dan() {
    let (goc, so) = may_gia().await;
    let tam = Tam::tao(&["lich-ics"]);
    let khach = khoa_khach(&tam);
    let st = tam.trang_thai();
    let ch = |ten: &str, url: &[&str]| {
        let url: Vec<String> = url.iter().map(|u| if u.contains(':') { u.to_string() } else { format!("{goc}{u}?ma={MA}") }).collect();
        json!({"cau_hinh": {"ten_lich": ten, "url_lich": url}})
    };
    assert_eq!(goi(&st, "POST", CAI, None, ch("Nhà", &["/nha.ics"])).await.0, 401);
    assert_eq!(goi(&st, "POST", CAI, Some(&khach), ch("Nhà", &["/nha.ics"])).await.0, 403);
    assert!(so.lock().expect("khoá").luot.is_empty());
    for (url, mong) in [
        ("/khong-co", "không còn tồn tại"),
        ("/cam", "từ chối"),
        ("/dang-nhap", "không phải lịch ICS"),
        ("/vong", "quá nhiều lần"),
        ("/noi-bo", "bị chặn"),
        ("/tep", "không hợp lệ"),
        ("/to", ""),
        ("http://169.254.169.254/a.ics", "bị chặn"),
        ("http://ai:mat-khau-gia@127.0.0.1/a.ics", "không kèm tài khoản"),
        ("file:///etc/passwd", "https://"),
    ] {
        let (ma, v) = qt(&st, "POST", CAI, ch("Nhà", &[url])).await;
        assert!(ma == 400 && v["loi"].as_str().is_some_and(|l| l.contains(mong)), "{url}: {ma} {v}");
        assert!(!v.to_string().contains(MA) && !v.to_string().contains("mat-khau-gia"), "{v}");
    }
    let (ma, v) = qt(&st, "POST", CAI, ch("Nhà, Cơ quan", &["/nha.ics"])).await;
    assert!(ma == 400 && v.to_string().contains("cùng số lượng"), "{v}");

    let (ma, v) = qt(&st, "POST", CAI, ch("Nhà, Cơ quan", &["/nha.ics", "/that.ics"])).await;
    assert_eq!(ma, 200, "{v}");
    let (_, v) = qt(&st, "GET", "/api/thiet-bi?module=lich-ics", Value::Null).await;
    // Mỗi lịch: 1 cuộc họp + 7 buổi tập hằng ngày.
    assert_eq!(v["thuc_the"][0]["trang_thai"]["gia_tri"], 16, "{v}");
    assert!(!v.to_string().contains(MA) && !v.to_string().contains("Họp"), "{v}");

    let duong = "/api/thiet-bi/lich_ics.lich";
    assert_eq!(qt(&st, "POST", &format!("{duong}/xac-nhan"), json!({"rui_ro": "doc"})).await.0, 200);
    let hd = format!("{duong}/hanh-dong");
    let lam = async |ten: &str, ts: Value| qt(&st, "POST", &hd, json!({"hanh_dong": ten, "tham_so": ts})).await;
    let truoc = so.lock().expect("khoá").luot.len();
    let (ma, v) = lam("su_kien_sap_toi", json!({"lich": "Nhà", "so_ngay": 2, "toi_da": 2})).await;
    assert_eq!(ma, 200, "{v}");
    let kq = &v["ket_qua"];
    assert_eq!((&kq["tong"], &kq["tong_trong_tep"], &kq["nguon_ngoai"]), (&json!(3), &json!(2), &json!(true)), "{v}");
    let dau = &kq["su_kien"][0];
    assert_eq!((&dau["tieu_de"], &dau["dia_diem"], &dau["lich"]), (&json!("<b>Họp</b>, nhóm"), &json!("Phòng 1"), &json!("Nhà")));
    assert!(dau["bat_dau"].as_str().is_some_and(|s| s.ends_with("+07:00")), "{dau}");
    assert_eq!(kq["su_kien"].as_array().map(Vec::len), Some(2));
    assert_eq!(so.lock().expect("khoá").luot.len(), truoc, "còn hạn thì không gọi lại máy chủ lịch");
    assert_eq!(lam("su_kien_sap_toi", json!({"lich": "Lạ"})).await.0, 400);
    assert_eq!(goi(&st, "POST", &hd, None, json!({"hanh_dong": "su_kien_sap_toi", "tham_so": {}})).await.0, 401);
    assert_eq!(goi(&st, "POST", &hd, Some(&khach), json!({"hanh_dong": "su_kien_sap_toi", "tham_so": {}})).await.0, 403);

    // Máy chủ lịch hỏng: vẫn trả bản cũ và nói rõ.
    so.lock().expect("khoá").hong = true;
    let (ma, v) = lam("kiem_tra_lich", json!({})).await;
    assert_eq!((ma, &v["ket_qua"]["tong"]), (200, &json!(16)), "{v}");
    assert!(v["ket_qua"]["ghi_chu"].as_str().is_some_and(|g| g.contains("đang dùng bản lúc")), "{v}");
    let (_, v) = qt(&st, "GET", "/api/nhat-ky", Value::Null).await;
    assert!(!v.to_string().contains(MA), "{v}");
}
