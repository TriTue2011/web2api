#![forbid(unsafe_code)]
//! cameranha chạy bằng Rust với dịch vụ phụ và go2rtc GIẢ trên 127.0.0.1, cùng tuyến `/m/<id>/…` phục vụ trang của module.

mod chung_module;

use std::sync::{Arc, Mutex};

use axum::Router;
use axum::body::{Body, Bytes, to_bytes};
use axum::extract::State;
use axum::http::{HeaderMap, Method, Request, StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use base64::{Engine, engine::general_purpose::STANDARD};
use chung_module::{Tam, goi, khoa_khach, qt};
use may_chu::tao_router;
use serde_json::{Value, json};
use tower::ServiceExt;

const CAI: &str = "/api/modules/cameranha/cai";
const KHOA_DV: &str = "khoa-dich-vu-gia-0123456789";
const MA: &str = "ma-webhook-gia-khong-that-0123456789";
const JPEG: [u8; 19] = [0xFF, 0xD8, 0xFF, 0xE0, 0, 4, 1, 2, 0xFF, 0xC0, 0, 11, 8, 1, 0x68, 2, 0x80, 3, 0xD9];

#[derive(Clone, Default)]
struct May {
    nhan: Arc<Mutex<Vec<(String, Value)>>>,
    da_dang_ky: Arc<Mutex<bool>>,
}

impl May {
    fn duong(&self) -> Vec<String> {
        self.nhan.lock().expect("khoá").iter().map(|(d, _)| d.clone()).collect()
    }
    fn cuoi(&self) -> Value {
        self.nhan.lock().expect("khoá").last().expect("có lời gọi").1.clone()
    }
}

async fn tra_loi(State(m): State<May>, pt: Method, u: Uri, h: HeaderMap, than: Bytes) -> Response {
    let than: Value = serde_json::from_slice(&than).unwrap_or(Value::Null);
    m.nhan.lock().expect("khoá").push((format!("{pt} {u}"), than));
    let quyen = h.get("authorization").and_then(|v| v.to_str().ok()).unwrap_or("");
    if u.path().starts_with("/api/") {
        if quyen != format!("Basic {}", STANDARD.encode("xem:mk-gia")) {
            return StatusCode::UNAUTHORIZED.into_response();
        }
        return match u.path() {
            "/api/streams" => json!({"sân sau&x": {"producers": [{"url": "rtsp://a:lo-mat-khau@192.0.2.1/"}]}}).to_string().into_response(),
            _ => JPEG.into_response(),
        };
    }
    if quyen != format!("Bearer {KHOA_DV}") {
        return (StatusCode::UNAUTHORIZED, json!({"loi": "sai_khoa"}).to_string()).into_response();
    }
    if u.path() == "/dang-ky" {
        *m.da_dang_ky.lock().expect("khoá") = true;
        return json!({"ok": true}).to_string().into_response();
    }
    if !*m.da_dang_ky.lock().expect("khoá") {
        return (StatusCode::BAD_REQUEST, json!({"loi": "camera chưa đăng ký"}).to_string()).into_response();
    }
    match u.path() {
        "/chup" => json!({"ok": true, "anh_b64": STANDARD.encode(JPEG)}).to_string().into_response(),
        "/bo_dam/mo" => json!({"ok": true, "phien": "p1"}).to_string().into_response(),
        _ => json!({"ok": true}).to_string().into_response(),
    }
}

async fn may() -> (May, String) {
    let nghe = tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("mở cổng");
    let goc = format!("http://{}", nghe.local_addr().expect("cổng"));
    let m = May::default();
    let app = Router::new().fallback(tra_loi).with_state(m.clone());
    tokio::spawn(async move { axum::serve(nghe, app).await });
    (m, goc)
}

fn cam_rtsp() -> Value {
    json!([{"name": "Cửa trước", "kind": "rtsp", "url": "rtsp://admin:lo-mat-khau@192.0.2.9/s", "cho_loa": true}])
}

async fn xac_nhan(st: &may_chu::AppState, id: &str) {
    assert_eq!(qt(st, "POST", &format!("/api/thiet-bi/{id}/xac-nhan"), json!({})).await.0, 200, "{id}");
}

fn lenh(ten: &str, tham_so: Value, xn: bool) -> Value {
    json!({"hanh_dong": ten, "tham_so": tham_so, "xac_nhan": xn})
}

#[tokio::test]
async fn cau_hinh_sai_thi_khong_luu_va_khong_lo_mat_khau() {
    let (m, goc) = may().await;
    let tam = Tam::tao(&["cameranha"]);
    let khach = khoa_khach(&tam);
    let st = tam.trang_thai();
    let g = |sua: Value| {
        let mut c = json!({"name": "Sân", "base": goc, "src": "sân sau&x", "username": "xem", "password": "mk-gia"});
        for (k, v) in sua.as_object().expect("đối tượng") {
            c[k] = v.clone();
        }
        json!([c])
    };
    let tot = json!({"cau_hinh": {"danh_sach_camera": g(json!({})).to_string()}});
    assert_eq!(goi(&st, "POST", CAI, None, tot.clone()).await.0, 401);
    assert_eq!(goi(&st, "POST", CAI, Some(&khach), tot.clone()).await.0, 403);
    let trung = json!([g(json!({}))[0], g(json!({"name": "SAN"}))[0]]);
    for (ch, mong) in [
        (json!({"danh_sach_camera": "[]"}), "Chưa có camera"),
        (json!({"danh_sach_camera": "{hỏng"}), "JSON"),
        (json!({"danh_sach_camera": trung.to_string()}), "cùng tên"),
        (json!({"danh_sach_camera": cam_rtsp().to_string()}), "dịch vụ phụ"),
        (json!({"danh_sach_camera": cam_rtsp().to_string(), "dich_vu_khoa": "ngan"}), "24"),
        (json!({"danh_sach_camera": cam_rtsp().to_string(), "dich_vu_khoa": "x".repeat(24), "dich_vu_url": goc}), "không nhận khoá"),
        (json!({"danh_sach_camera": cam_rtsp().to_string(), "dich_vu_khoa": KHOA_DV, "dich_vu_url": "http://8.8.8.8"}), "dải bị chặn"),
        (json!({"danh_sach_camera": g(json!({})).to_string(), "loa_bat": "true"}), "loa"),
        (json!({"danh_sach_camera": g(json!({"base": "http://8.8.8.8"})).to_string()}), "mạng nhà"),
        (json!({"danh_sach_camera": g(json!({"base": "http://169.254.169.254"})).to_string()}), "mạng nhà"),
        (json!({"danh_sach_camera": g(json!({"base": "http://a:lo-mat-khau@192.168.1.2"})).to_string()}), "mật khẩu"),
        (json!({"danh_sach_camera": g(json!({"src": "la"})).to_string()}), "không có luồng"),
        (json!({"danh_sach_camera": g(json!({"password": "lo-mat-khau"})).to_string()}), "không nhận tài khoản"),
    ] {
        let (ma, v) = qt(&st, "POST", CAI, json!({"cau_hinh": ch})).await;
        let loi = v["loi"].as_str().unwrap_or("").to_string();
        assert!(ma == 400 && loi.contains(mong) && !v.to_string().contains("lo-mat-khau"), "{mong}: {ma} {v}");
    }
    assert!(tam.doc("modules.json").is_empty());

    let (ma, v) = qt(&st, "POST", CAI, tot).await;
    assert_eq!(ma, 200, "{v}");
    assert!(!tam.doc("modules.json").contains("mk-gia"));
    // Chưa cho lấy ảnh: hành động chụp không tồn tại, máy giả không nhận lời gọi nào.
    m.nhan.lock().expect("khoá").clear();
    xac_nhan(&st, "cam.san").await;
    for hd in ["chup", "chup_cho_ai"] {
        assert_eq!(qt(&st, "POST", "/api/thiet-bi/cam.san/hanh-dong", lenh(hd, json!({}), true)).await.0, 400);
    }
    assert!(m.duong().is_empty());
}

#[tokio::test]
async fn go2rtc_chup_thang_dung_luong_va_co_anh() {
    let (m, goc) = may().await;
    let tam = Tam::tao(&["cameranha"]);
    let st = tam.trang_thai();
    let ds = json!([{"name": "Sân", "base": goc, "src": "sân sau&x", "username": "xem", "password": "mk-gia"}]);
    let c = json!({"cau_hinh": {"danh_sach_camera": ds.to_string(), "cho_ai_xem": "true"}});
    let (ma, v) = qt(&st, "POST", CAI, c).await;
    assert_eq!(ma, 200, "{v}");
    // Chưa xác nhận thiết bị thì mỗi lần chụp phải nói rõ là đồng ý.
    assert_eq!(qt(&st, "POST", "/api/thiet-bi/cam.san/hanh-dong", lenh("chup", json!({}), false)).await.0, 409);
    xac_nhan(&st, "cam.san").await;
    let (ma, v) = qt(&st, "POST", "/api/thiet-bi/cam.san/hanh-dong", lenh("chup_cho_ai", json!({}), false)).await;
    assert_eq!((ma, &v["trang_thai_moi"]["kich_thuoc"]), (200, &json!([640, 360])), "{v}");
    assert_eq!(v["trang_thai_moi"]["anh_base64"], STANDARD.encode(JPEG));
    assert_eq!(m.duong().last().map(String::as_str), Some("GET /api/frame.jpeg?src=s%C3%A2n+sau%26x&w=768"));
}

#[tokio::test]
async fn dich_vu_phu_quen_bang_van_chup_duoc_va_loa_phai_xac_nhan_tung_lan() {
    let (m, goc) = may().await;
    let tam = Tam::tao(&["cameranha"]);
    let (khach, khach_ghi) = (khoa_khach(&tam), format!("w2a_{}", "g".repeat(43)));
    let mut so: Value = serde_json::from_str(&tam.doc("khoa_khach.json")).expect("JSON");
    let mut muc = so["khoa"][0].clone();
    muc["id"] = json!("kh_2");
    muc["pham_vi"] = json!(["thiet_bi:ghi@cameranha"]);
    muc["bam"] = json!(may_chu::kho_web::bam_sha256(khach_ghi.as_bytes()));
    so["khoa"].as_array_mut().expect("mảng").push(muc);
    tam.ghi("khoa_khach.json", &so);
    let st = tam.trang_thai();
    let c = json!({"cau_hinh": {"danh_sach_camera": cam_rtsp().to_string(), "dich_vu_url": goc, "dich_vu_khoa": KHOA_DV,
        "cho_ai_xem": "true", "loa_bat": "true", "ma_webhook": MA}});
    let (ma, v) = qt(&st, "POST", CAI, c).await;
    assert_eq!(ma, 200, "{v}");
    let (_, v) = qt(&st, "GET", "/api/thiet-bi?module=cameranha", Value::Null).await;
    assert_eq!(v["thuc_the"].as_array().map(Vec::len), Some(2), "{v}");
    assert!(!v.to_string().contains("rtsp") && !v.to_string().contains("lo-mat-khau"), "{v}");

    xac_nhan(&st, "cam.cua-truoc").await;
    *m.da_dang_ky.lock().expect("khoá") = false; // dịch vụ phụ khởi động lại
    assert_eq!(qt(&st, "POST", "/api/thiet-bi/cam.cua-truoc/hanh-dong", lenh("chup", json!({}), false)).await.0, 200);
    assert_eq!(m.cuoi(), json!({"cam_id": "cua-truoc", "cho_ai": false}));

    // Loa: hạ mức thực thể xuống «doc» vẫn phải đồng ý từng lần, khách thì vào hàng chờ.
    let loa = "/api/thiet-bi/cam.phat_cua-truoc";
    assert_eq!(qt(&st, "POST", &format!("{loa}/xac-nhan"), json!({"rui_ro": "doc"})).await.0, 200);
    let truoc = m.duong().len();
    let phat = |xn| lenh("phat", json!({"am_thanh_b64": "UklGRg==", "toi_da_giay": 30}), xn);
    assert_eq!(qt(&st, "POST", &format!("{loa}/hanh-dong"), phat(false)).await.0, 409);
    assert_eq!(goi(&st, "POST", &format!("{loa}/hanh-dong"), None, phat(true)).await.0, 401);
    assert_eq!(goi(&st, "POST", &format!("{loa}/hanh-dong"), Some(&khach), phat(true)).await.0, 403);
    assert_eq!(goi(&st, "POST", &format!("{loa}/hanh-dong"), Some(&khach_ghi), phat(true)).await.0, 202);
    assert_eq!(m.duong().len(), truoc, "chưa đồng ý thì không chạm camera");
    assert_eq!(qt(&st, "POST", &format!("{loa}/hanh-dong"), phat(true)).await.0, 200);
    assert_eq!(m.cuoi(), json!({"cam_id": "cua-truoc", "am_thanh_b64": "UklGRg==", "toi_da_giay": 10}));
    // Tiếng dài hơn trần tham số chung (8 KB) vẫn tới camera; tham số không khai độ dài riêng thì vẫn bị chặn.
    let dai = lenh("phat", json!({"am_thanh_b64": "A".repeat(200_000)}), true);
    assert_eq!(qt(&st, "POST", &format!("{loa}/hanh-dong"), dai).await.0, 200);
    let thua = lenh("bo_dam_mo", json!({"la": "A".repeat(9_000)}), true);
    assert_eq!(qt(&st, "POST", &format!("{loa}/hanh-dong"), thua).await.0, 400);
    let (_, v) = qt(&st, "POST", &format!("{loa}/hanh-dong"), lenh("bo_dam_mo", json!({}), true)).await;
    assert_eq!(v["phien"], "p1", "{v}");
    assert_eq!(qt(&st, "POST", &format!("{loa}/hanh-dong"), lenh("bo_dam_them", json!({"phien": "p1"}), true)).await.0, 400);

    // Frigate báo chuyển động: sai mã 404, gửi lại cùng sự kiện chỉ tính một lần.
    let tin = |id: &str| json!({"type": "new", "after": {"id": id, "camera": "cua_truoc", "label": "person\u{7}", "snapshot": "lo-anh"}});
    assert_eq!(goi(&st, "POST", "/api/webhook/cameranha/sai", None, tin("a")).await.0, 404);
    for i in 0..23 {
        for _ in 0..2 {
            assert_eq!(goi(&st, "POST", &format!("/api/webhook/cameranha/{MA}"), None, tin(&format!("e{i}"))).await.0, 200);
        }
    }
    let (_, v) = qt(&st, "POST", "/api/thiet-bi/cam.cua-truoc/hanh-dong", lenh("canh_bao_moi_nhat", json!({}), false)).await;
    let ds = v["canh_bao"].as_array().expect("mảng");
    assert_eq!((ds.len(), &ds[0]["id"], &ds[0]["loai"]), (20, &json!("e22"), &json!("person")), "{v}");
    assert!(!v.to_string().contains("lo-anh"));
    let (_, v) = qt(&st, "GET", "/api/thiet-bi?module=cameranha", Value::Null).await;
    assert!(v.to_string().contains("Cảnh báo: person"), "{v}");
    assert_eq!(qt(&st, "DELETE", "/api/modules/cameranha", Value::Null).await.0, 200);
    assert_eq!(goi(&st, "POST", &format!("/api/webhook/cameranha/{MA}"), None, tin("z")).await.0, 404);
}

#[tokio::test]
async fn trang_cua_module_phuc_vu_an_toan() {
    let tam = Tam::tao(&["cameranha", "adguard"]);
    tam.ghi("modules/cameranha/web/index.html", &json!("trang"));
    tam.ghi("modules/cameranha/web/con/a b.js", &json!("ma"));
    tam.ghi("modules/adguard/web/index.html", &json!("không khai tab"));
    tam.ghi("modules/cameranha/rieng.json", &json!("ngoài web"));
    let dir = std::path::PathBuf::from(tam.trang_thai().cau_hinh.data_dir.clone());
    std::os::unix::fs::symlink(dir.join("modules/cameranha/rieng.json"), dir.join("modules/cameranha/web/lien.json")).expect("liên kết");
    let st = tam.trang_thai();
    let lay = |duong: &str| {
        let yc = Request::builder().uri(duong).header("host", "127.0.0.1").body(Body::empty()).expect("yêu cầu");
        let app = tao_router(st.clone());
        async move { app.oneshot(yc).await.expect("gọi") }
    };
    for (duong, mong) in [("/m/cameranha/index.html?nhung=1", "\"trang\""), ("/m/cameranha/con/a%20b.js", "\"ma\"")] {
        let r = lay(duong).await;
        assert_eq!(r.status(), 200, "{duong}");
        let csp = r.headers()["content-security-policy"].to_str().expect("chữ").to_string();
        assert!(csp.contains("script-src 'self';") && csp.contains("frame-ancestors 'self'") && !csp.contains("unsafe"), "{csp}");
        assert_eq!(r.headers()["x-frame-options"], "SAMEORIGIN");
        assert_eq!(r.headers()["x-content-type-options"], "nosniff");
        assert_eq!(to_bytes(r.into_body(), 99).await.expect("thân"), mong);
    }
    for duong in [
        "/m/cameranha/", "/m/cameranha/con", "/m/cameranha/../rieng.json", "/m/cameranha/%2e%2e/rieng.json", "/m/cameranha/..%2frieng.json",
        "/m/cameranha/lien.json", "/m/cameranha%2Fcon/a%20b.js", "/m/cameranha//index.html", "/m/adguard/index.html", "/m/la/index.html",
        "/m/cameranha/api/integration/health", "/m/..%2f..%2fbi_mat/x",
    ] {
        assert_eq!(lay(duong).await.status(), 404, "{duong}");
    }
}
