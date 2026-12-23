#![forbid(unsafe_code)]
//! AdGuard, Zalo Bot, Facebook chạy bằng Rust. Cả ba đều là máy chủ GIẢ trên 127.0.0.1.

mod chung_module;

use std::sync::{Arc, Mutex};

use axum::body::Bytes;
use axum::extract::State;
use axum::http::{HeaderMap, Method, StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use axum::{Json, Router};
use chung_module::{Tam, goi, khoa_khach, qt};
use serde_json::{Value, json};

const MAT_KHAU: &str = "mat-khau-gia-khong-that";
const ZL_A: &str = "111:ZALO-GIA-aaaa";
const ZL_B: &str = "222:ZALO-GIA-bbbb";
const CUA: &str = "cua-webhook-gia-khong-that-0123456789";
const FB_NGAN: &str = "fb-token-ngan-gia";
const FB_TRANG: &str = "fb-token-trang-gia";

#[derive(Clone, Default)]
struct Gia {
    goi: Arc<Mutex<Vec<(String, String)>>>,
    bao_ve: Arc<Mutex<bool>>,
    /// AdGuard tắt hẳn / nhận lệnh mà không đổi gì.
    ag_hong: Arc<Mutex<&'static str>>,
    /// Câu trả lời đặc biệt cho lượt `/feed` kế tiếp.
    feed: Arc<Mutex<Option<(u16, Value)>>>,
}

impl Gia {
    fn lan(&self, chua: &str) -> Vec<String> {
        self.goi.lock().expect("khoá").iter().filter(|g| g.0.contains(chua)).map(|g| g.1.clone()).collect()
    }
}

const PNG: &[u8] = &[0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a, 1, 2, 3];

async fn tra_loi(State(g): State<Gia>, m: Method, uri: Uri, h: HeaderMap, b: Bytes) -> Response {
    let day_du = uri.to_string();
    g.goi.lock().expect("khoá").push((format!("{m} {day_du}"), String::from_utf8_lossy(&b).into_owned()));
    let than: Value = serde_json::from_slice(&b).unwrap_or(Value::Null);
    let duong = uri.path();
    if let Some(d) = duong.strip_prefix("/control/") {
        let hong = *g.ag_hong.lock().expect("khoá");
        // «chu:mat-khau-gia-khong-that» mã hoá base64.
        if h.get("authorization").and_then(|a| a.to_str().ok()) != Some("Basic Y2h1Om1hdC1raGF1LWdpYS1raG9uZy10aGF0") {
            return StatusCode::UNAUTHORIZED.into_response();
        }
        if hong == "tat" {
            return StatusCode::BAD_GATEWAY.into_response();
        }
        let bat = *g.bao_ve.lock().expect("khoá");
        return match d {
            "status" => Json(json!({"protection_enabled": bat, "protection_disabled_duration": if bat { 0 } else { 299_100 }})).into_response(),
            "stats" => Json(json!({"num_dns_queries": 1000, "num_blocked_filtering": 125, "avg_processing_time": 0.012,
                "top_blocked_domains": [{"it.example": 3}, {"nhieu.example\u{7}": 90}, {"a": 1, "b": 2}],
                "top_clients": [{"192.0.2.5": 700}, {"192.0.2.6": 50}]})).into_response(),
            "filtering/status" => Json(json!({"filters": [{"enabled": true}, {"enabled": false}, {"enabled": true}]})).into_response(),
            "clients" => Json(json!({"clients": [{"name": "Máy bàn", "ids": ["192.0.2.5"]}], "auto_clients": []})).into_response(),
            "protection" => {
                if hong != "tro" {
                    *g.bao_ve.lock().expect("khoá") = than["enabled"] == json!(true);
                }
                StatusCode::OK.into_response()
            }
            _ => StatusCode::NOT_FOUND.into_response(),
        };
    }
    if let Some(r) = duong.strip_prefix("/bot") {
        let (token, _) = r.split_once('/').unwrap_or((r, ""));
        // Zalo trả HTTP 200 kèm ok=false khi token sai.
        return Json(if [ZL_A, ZL_B].contains(&token) { json!({"ok": true, "result": {}}) } else { json!({"ok": false, "error_code": 401}) })
            .into_response();
    }
    match duong {
        "/anh.png" => PNG.into_response(),
        "/chuyen" => (StatusCode::FOUND, [("location", "/anh.png")]).into_response(),
        "/chuyen-noi-bo" => (StatusCode::FOUND, [("location", "http://192.168.1.1/anh.png")]).into_response(),
        "/trang.html" => "<html>".into_response(),
        "/oauth/access_token" if day_du.contains(FB_NGAN) => Json(json!({"access_token": "fb-token-dai-gia"})).into_response(),
        "/me/accounts" if !day_du.contains("after=") => Json(json!({"data": [{"id": "123", "name": "Quán\u{7} thử", "access_token": FB_TRANG}],
            "paging": {"cursors": {"after": "x"}, "next": "http://bo-qua.example/"}})).into_response(),
        "/me/accounts" => Json(json!({"data": [{"id": "../456", "name": "Mã lạ", "access_token": "t"}]})).into_response(),
        "/123/photos" => Json(json!({"id": "anh-1"})).into_response(),
        "/123/feed" => {
            let (ma, v) = g.feed.lock().expect("khoá").take().unwrap_or((200, json!({"id": "123_9", "permalink_url": "/123/posts/9"})));
            (StatusCode::from_u16(ma).expect("mã"), Json(v)).into_response()
        }
        _ => (StatusCode::BAD_REQUEST, Json(json!({"error": {"code": 190, "message": "LOI-THO"}}))).into_response(),
    }
}

async fn may_gia() -> (String, Gia) {
    let g = Gia { bao_ve: Arc::new(Mutex::new(true)), ..Gia::default() };
    let nghe = tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("mở cổng");
    let dia_chi = format!("http://{}", nghe.local_addr().expect("cổng"));
    let app = Router::new().fallback(tra_loi).with_state(g.clone());
    tokio::spawn(async move { axum::serve(nghe, app).await });
    (dia_chi, g)
}

#[tokio::test]
async fn adguard_doc_so_lieu_va_tat_bat_that() {
    let (goc, gia) = may_gia().await;
    let tam = Tam::tao(&["adguard"]);
    let st = tam.trang_thai();
    let cai = |dia_chi: &str, mk: &str| json!({"cau_hinh": {"dia_chi": dia_chi, "tai_khoan": "chu", "mat_khau": mk, "chu_ky_giay": "10"}});
    let duong = "/api/modules/adguard/cai";
    let dia_chi = goc.trim_start_matches("http://");

    let (ma, v) = qt(&st, "POST", duong, cai(dia_chi, "sai-mat-khau-zzzz")).await;
    assert!(ma == 400 && v["loi"].as_str().is_some_and(|l| l.contains("mật khẩu") && !l.contains("zzzz")), "{v}");
    // Mật khẩu không được đi ra ngoài mạng nhà vì gõ nhầm địa chỉ.
    let (ma, _) = qt(&st, "POST", duong, cai("8.8.8.8:3000", MAT_KHAU)).await;
    assert_eq!(ma, 400);
    assert!(tam.doc("modules.json").is_empty());

    assert_eq!(qt(&st, "POST", duong, cai(dia_chi, MAT_KHAU)).await.0, 200);
    assert!(!tam.doc("modules.json").contains(MAT_KHAU));
    let (_, v) = qt(&st, "GET", "/api/thiet-bi/adguard.ti_le_chan", Value::Null).await;
    assert!(v.to_string().contains("\"gia_tri\":12.5"), "{v}");
    let (_, v) = qt(&st, "GET", "/api/thiet-bi/adguard.bao_ve", Value::Null).await;
    let chu = v.to_string();
    assert!(chu.contains("Máy bàn") && chu.contains("192.0.2.6") && chu.contains("nhieu.example\""), "{v}");

    let lam = "/api/thiet-bi/adguard.bao_ve/hanh-dong";
    let tat = json!({"hanh_dong": "bao_ve", "tham_so": {"bat": false}, "xac_nhan": true});
    let thieu = json!({"hanh_dong": "bao_ve", "tham_so": {"bat": false}});
    assert_eq!(qt(&st, "POST", lam, thieu).await.0, 409, "phải xác nhận trước");
    assert_eq!(qt(&st, "POST", "/api/thiet-bi/adguard.bao_ve/xac-nhan", json!({})).await.0, 200);
    let (ma, v) = qt(&st, "POST", lam, tat).await;
    assert_eq!(ma, 200, "{v}");
    assert_eq!(gia.lan("/control/protection"), [json!({"enabled": false, "duration": 300_000}).to_string()]);
    let (_, v) = qt(&st, "GET", "/api/thiet-bi/adguard.bao_ve", Value::Null).await;
    assert!(v.to_string().contains("\"tu_bat_lai_sau_giay\":300") && v.to_string().contains("\"gia_tri\":\"tat\""), "{v}");

    // Nhận lệnh mà không làm thì không được báo thành công.
    *gia.ag_hong.lock().expect("khoá") = "tro";
    let bat = json!({"hanh_dong": "bao_ve", "tham_so": {"bat": true}, "xac_nhan": true});
    assert_eq!(qt(&st, "POST", lam, bat).await.0, 502);
    // AdGuard tắt: số liệu phải báo không hợp lệ chứ không giữ số cũ.
    *gia.ag_hong.lock().expect("khoá") = "tat";
    let (_, v) = qt(&st, "GET", "/api/thiet-bi/adguard.ti_le_chan", Value::Null).await;
    assert!(v.to_string().contains("\"hop_le\":false") && !v.to_string().contains("12.5"), "{v}");
}

fn cau_hinh_zalo(goc: &str) -> Value {
    json!({"cau_hinh": {"bot_token": [ZL_A, ZL_B], "ten_bot": "nha, viec", "goc_thu": goc, "bi_mat_webhook": CUA,
        "danh_sach_dich": r#"[{"id":"nha","chat_id":"c1","bot":"nha"},{"id":"viec","chat_id":"c2","bot":1}]"#}})
}

fn tin_zalo(chat: &str, ma: &str, chu: &str) -> Value {
    json!({"ok": true, "result": {"event_name": "message.text.received", "message": {
        "message_id": ma, "date": 1_750_316_131_602_i64, "text": chu,
        "from": {"id": "nguoi1", "display_name": "Người\u{7} thử"}, "chat": {"id": chat, "chat_type": "PRIVATE"}}}})
}

#[tokio::test]
async fn zalo_gui_dung_bot_va_nhan_qua_webhook() {
    let (goc, gia) = may_gia().await;
    let tam = Tam::tao(&["zalo-bot"]);
    let st = tam.trang_thai();
    let duong = "/api/modules/zalo-bot/cai";

    let mut sai = cau_hinh_zalo(&goc);
    sai["cau_hinh"]["bot_token"] = json!([ZL_A, "333:SAI-zzzz"]);
    let (ma, v) = qt(&st, "POST", duong, sai).await;
    assert!(ma == 400 && v["loi"].as_str().is_some_and(|l| l.contains("«viec»") && !l.contains("zzzz")), "{v}");
    for dich in [r#"[{"id":"a","chat_id":"1"}]"#, r#"[{"id":"a","chat_id":"1","bot":0},{"id":"b","chat_id":"1","bot":1}]"#] {
        let mut sai = cau_hinh_zalo(&goc);
        sai["cau_hinh"]["danh_sach_dich"] = json!(dich);
        assert_eq!(qt(&st, "POST", duong, sai).await.0, 400, "{dich}");
    }
    assert!(tam.doc("modules.json").is_empty());

    // Chưa cài thì cửa webhook không tồn tại.
    let cua = format!("/api/webhook/zalo-bot/{CUA}");
    assert_eq!(goi(&st, "POST", &cua, None, tin_zalo("c1", "m0", "chào")).await.0, 404);
    assert_eq!(qt(&st, "POST", duong, cau_hinh_zalo(&goc)).await.0, 200);
    assert!(!tam.doc("modules.json").contains("ZALO-GIA") && !tam.doc("modules.json").contains(CUA));

    let gui = json!({"kenh_id": "viec", "noi_dung": {"van_ban": "xin chào"}});
    assert_eq!(qt(&st, "POST", "/api/gui/zalo-bot", gui).await.0, 200);
    assert_eq!(gia.lan(&format!("/bot{ZL_B}/sendMessage")), [json!({"chat_id": "c2", "text": "xin chào"}).to_string()]);
    assert!(gia.lan(&format!("/bot{ZL_A}/sendMessage")).is_empty(), "không được gửi nhầm bot");

    // Sai bí mật thì không vào được; chat lạ bị bỏ; tin hợp lệ tới cổng kênh vào đúng một lần.
    assert_eq!(goi(&st, "POST", "/api/webhook/zalo-bot/sai", None, tin_zalo("c1", "m1", "chào")).await.0, 404);
    let (ma, v) = goi(&st, "POST", &cua, None, tin_zalo("la", "m2", "chào")).await;
    assert_eq!((ma, v), (200, json!({"ok": true})));
    for than in [json!({"result": 5}), json!({}), tin_zalo("c1", "m3", " \u{1} ")] {
        assert_eq!(goi(&st, "POST", &cua, None, than).await.0, 200);
    }
    let (_, v) = qt(&st, "GET", "/api/modules/zalo-bot/suc-khoe", Value::Null).await;
    assert_eq!((&v["bo_qua_chat_la"], &v["loi_cuoi"]), (&json!(1), &json!("khong_phai_van_ban")), "{v}");
    let nhan = || async { qt(&st, "GET", "/api/kenh-vao/la", Value::Null).await.1.to_string() };
    assert!(!nhan().await.contains("nguoi1"));
    for _ in 0..2 {
        assert_eq!(goi(&st, "POST", &cua, None, tin_zalo("c1", "m4", "chào")).await.0, 200);
    }
    let v = nhan().await;
    assert!(v.contains("nguoi1") && v.contains("Người thử"), "người lạ phải nằm trong danh sách chờ duyệt: {v}");

    // Quản trị gõ lệnh: chat riêng thì trả lời, trong nhóm (hoặc không rõ loại chat) thì không nói chuyện trong nhà.
    let vai = json!({"module": "zalo-bot", "nguoi_id": "nguoi1", "vai": "quan_tri"});
    let (ma, v) = qt(&st, "PUT", "/api/kenh-vao/nguoi", vai).await;
    assert_eq!(ma, 200, "{v}");
    let tra_loi = || gia.lan(&format!("/bot{ZL_A}/sendMessage")).last().cloned().unwrap_or_default();
    assert_eq!(goi(&st, "POST", &cua, None, tin_zalo("c1", "m6", "may-la")).await.0, 200);
    let rieng = tra_loi();
    assert!(rieng.contains("máy") || rieng.contains("thiết bị"), "{rieng}");
    for (ma_tin, loai) in [("m7", json!("GROUP")), ("m8", Value::Null)] {
        let mut tin = tin_zalo("c1", ma_tin, "may-la");
        tin["result"]["message"]["chat"]["chat_type"] = loai;
        assert_eq!(goi(&st, "POST", &cua, None, tin).await.0, 200);
        assert!(tra_loi().contains("chỉ dùng trong tin nhắn riêng"), "{}", tra_loi());
    }

    // Gỡ là cửa webhook và kênh gửi đóng ngay.
    assert_eq!(qt(&st, "DELETE", "/api/modules/zalo-bot/khoa", Value::Null).await.0, 200);
    assert_eq!(goi(&st, "POST", &cua, None, tin_zalo("c1", "m5", "chào")).await.0, 404);
}

fn cau_hinh_fb(goc: &str, token: &str) -> Value {
    json!({"cau_hinh": {"app_id": "99", "app_secret": "bi-mat-app-gia", "user_token": token, "goc_thu": goc}})
}

#[tokio::test]
async fn facebook_doi_token_va_dang_khong_trung() {
    let (goc, gia) = may_gia().await;
    let tam = Tam::tao(&["facebook"]);
    let st = tam.trang_thai();
    let duong = "/api/modules/facebook/cai";
    let (ma, v) = qt(&st, "POST", duong, cau_hinh_fb(&goc, "fb-sai-zzzz")).await;
    assert!(ma == 400 && !v.to_string().contains("zzzz") && !v.to_string().contains("LOI-THO"), "{v}");
    assert!(tam.doc("modules.json").is_empty());

    let (ma, v) = qt(&st, "POST", duong, cau_hinh_fb(&goc, FB_NGAN)).await;
    assert_eq!(ma, 200, "{v}");
    let bm = tam.doc("bi_mat/facebook.json");
    assert!(bm.contains("fb-token-dai-gia") && bm.contains(FB_TRANG) && !bm.contains(FB_NGAN), "token ngắn hạn phải bị xoá");
    assert!(!tam.doc("modules.json").contains("fb-token"));

    // Khởi động lại vẫn còn Trang; mã Trang lạ (đi vào đường dẫn) bị bỏ.
    let st = tam.trang_thai();
    let (_, v) = qt(&st, "GET", "/api/thiet-bi", Value::Null).await;
    let chu = v.to_string();
    assert!(chu.contains("facebook.trang_123") && chu.contains("Quán thử") && !chu.contains("456") && !chu.contains("fb-token"), "{v}");

    let lam = "/api/thiet-bi/facebook.trang_123/hanh-dong";
    let bai = json!({"hanh_dong": "dang_bai", "tham_so": {"noi_dung": "xin chào"}, "xac_nhan": true});
    let thieu = json!({"hanh_dong": "dang_bai", "tham_so": {"noi_dung": "xin chào"}});
    assert_eq!(qt(&st, "POST", lam, thieu).await.0, 409, "đăng ra công chúng phải xác nhận trước");
    assert_eq!(qt(&st, "POST", "/api/thiet-bi/facebook.trang_123/xac-nhan", json!({})).await.0, 200);

    // Ảnh hỏng, ảnh trỏ vào mạng nhà: không đưa gì lên Trang.
    let anh = |u: Vec<String>| json!({"hanh_dong": "dang_anh", "tham_so": {"media_urls": u, "caption": "hai ảnh"}, "xac_nhan": true});
    for u in ["/trang.html", "/chuyen-noi-bo", "/mat"] {
        assert_eq!(qt(&st, "POST", lam, anh(vec![format!("{goc}/anh.png"), format!("{goc}{u}")])).await.0, 502, "{u}");
    }
    assert!(gia.lan("/123/").is_empty());

    // Bị từ chối dứt khoát: báo lý do, thử lại được ngay, và chỉ gửi đúng một lần.
    *gia.feed.lock().expect("khoá") = Some((400, json!({"error": {"code": 200, "message": "LOI-THO"}})));
    let (ma, v) = qt(&st, "POST", lam, bai.clone()).await;
    assert!(ma == 502 && v.to_string().contains("quyền") && !v.to_string().contains("LOI-THO"), "{v}");
    assert_eq!(gia.lan("/123/feed").len(), 1);

    let (ma, v) = qt(&st, "POST", lam, anh(vec![format!("{goc}/anh.png"), format!("{goc}/chuyen")])).await;
    assert_eq!(ma, 200, "{v}");
    assert!(v.to_string().contains("https://www.facebook.com/123/posts/9"), "{v}");
    let feed: Value = serde_json::from_str(&gia.lan("/123/feed")[1]).expect("JSON");
    assert_eq!(feed["attached_media"].as_array().map(Vec::len), Some(2));
    assert_eq!(feed["appsecret_proof"].as_str().map(str::len), Some(64));
    // Token chỉ đi trong thân khi đăng, không nằm trong URL.
    assert!(gia.goi.lock().expect("khoá").iter().all(|g| !g.0.contains(FB_TRANG)));

    let (ma, v) = qt(&st, "POST", lam, bai).await;
    assert!(ma == 502 && v.to_string().contains("chờ"), "vừa đăng xong phải nghỉ: {v}");
}

#[tokio::test]
async fn facebook_khong_ro_ket_qua_thi_khong_tu_gui_lai() {
    let (goc, gia) = may_gia().await;
    let tam = Tam::tao(&["facebook"]);
    let st = tam.trang_thai();
    assert_eq!(qt(&st, "POST", "/api/modules/facebook/cai", cau_hinh_fb(&goc, FB_NGAN)).await.0, 200);
    assert_eq!(qt(&st, "POST", "/api/thiet-bi/facebook.trang_123/xac-nhan", json!({})).await.0, 200);
    let lam = "/api/thiet-bi/facebook.trang_123/hanh-dong";
    let bai = json!({"hanh_dong": "dang_bai", "tham_so": {"noi_dung": "xin chào"}, "xac_nhan": true});
    *gia.feed.lock().expect("khoá") = Some((500, json!({})));
    let (ma, v) = qt(&st, "POST", lam, bai.clone()).await;
    assert!(ma == 502 && v.to_string().contains("KHÔNG rõ"), "{v}");
    let (_, v) = qt(&st, "POST", lam, bai).await;
    assert!(v.to_string().contains("chờ"), "{v}");
    assert_eq!(gia.lan("/123/feed").len(), 1);
}

/// Leo thang quyền: khoá khách không cài, không gỡ, không đăng bài, không tắt bảo vệ được.
#[tokio::test]
async fn khoa_khach_khong_dung_toi_module_kenh() {
    let (goc, gia) = may_gia().await;
    let tam = Tam::tao(&["adguard", "facebook", "zalo-bot"]);
    let khoa = khoa_khach(&tam);
    let st = tam.trang_thai();
    for id in ["adguard", "facebook", "zalo-bot"] {
        for (pt, d) in [("POST", "cai"), ("DELETE", "khoa"), ("GET", "suc-khoe")] {
            let duong = format!("/api/modules/{id}/{d}");
            assert_eq!(goi(&st, pt, &duong, None, json!({"cau_hinh": {}})).await.0, 401, "{duong}");
            assert_eq!(goi(&st, pt, &duong, Some(&khoa), json!({"cau_hinh": {}})).await.0, 403, "{duong}");
        }
    }
    assert_eq!(qt(&st, "POST", "/api/modules/facebook/cai", cau_hinh_fb(&goc, FB_NGAN)).await.0, 200);
    let lam = "/api/thiet-bi/facebook.trang_123/hanh-dong";
    let bai = json!({"hanh_dong": "dang_bai", "tham_so": {"noi_dung": "xin chào"}, "xac_nhan": true});
    assert_eq!(goi(&st, "POST", lam, None, bai.clone()).await.0, 401);
    let ma = goi(&st, "POST", lam, Some(&khoa), bai).await.0;
    assert_ne!(ma, 200, "khách không được đăng thẳng");
    assert!(gia.lan("/123/feed").is_empty());
}

const ZCN: &str = "khoa-zalo-ca-nhan-gia-khong-that";

/// Dịch vụ `dich-vu/zalo-ca-nhan` giả: nhãn lần chạy, các tin đang giữ, các tin đã gửi.
#[derive(Clone, Default)]
struct ZcnGia {
    phien: Arc<Mutex<(String, Vec<Value>)>>,
    gui: Arc<Mutex<Vec<Value>>>,
    thoat: Arc<Mutex<bool>>,
}

async fn zcn_tra_loi(State(g): State<ZcnGia>, uri: Uri, h: HeaderMap, b: Bytes) -> Response {
    if h.get("authorization").and_then(|a| a.to_str().ok()) != Some(&format!("Bearer {ZCN}")) {
        return (StatusCode::UNAUTHORIZED, Json(json!({"ok": false, "ma": "sai_khoa"}))).into_response();
    }
    match uri.path() {
        "/suc-khoe" => Json(json!({"ok": true})).into_response(),
        "/hop-thoai" => Json(json!({"ok": true, "hop_thoai": [{"thread_id": "500", "ten": "Người\u{7} thử", "loai": 0}, {"thread_id": "900", "ten": "", "loai": 1}, {"ten": "thiếu mã"}]})).into_response(),
        "/tin-moi" => {
            let tu: usize = uri.query().and_then(|q| q.strip_prefix("tu=")).and_then(|t| t.parse().ok()).expect("tu");
            let p = g.phien.lock().expect("khoá");
            let tin: Vec<Value> = p.1.iter().enumerate().skip(tu).map(|(i, t)| {
                let mut t = t.clone();
                t["seq"] = json!(i + 1);
                t
            }).collect();
            Json(json!({"ok": true, "phien": p.0, "tu_moi": p.1.len(), "tin": tin})).into_response()
        }
        "/gui-tin" if *g.thoat.lock().expect("khoá") => (StatusCode::CONFLICT, Json(json!({"ok": false, "ma": "chua_dang_nhap"}))).into_response(),
        "/gui-tin" => {
            g.gui.lock().expect("khoá").push(serde_json::from_slice(&b).expect("JSON"));
            Json(json!({"ok": true})).into_response()
        }
        _ => StatusCode::NOT_FOUND.into_response(),
    }
}

#[tokio::test]
async fn zalo_ca_nhan_gui_nhan_va_khong_lam_lai_lenh_cu() {
    let g = ZcnGia::default();
    let tin = |nguoi: &str, chu: &str| json!({"nguoi_gui": nguoi, "thread_id": "500", "van_ban": chu, "loai": 0, "luc": "2026-12-24T00:00:00Z"});
    *g.phien.lock().expect("khoá") = ("lan-1".into(), vec![tin("70001", "tin cũ trước khi máy chủ chạy")]);
    let nghe = tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("mở cổng");
    let goc = format!("http://{}", nghe.local_addr().expect("cổng"));
    let app = Router::new().fallback(zcn_tra_loi).with_state(g.clone());
    tokio::spawn(async move { axum::serve(nghe, app).await });

    let tam = Tam::tao(&["zalo-ca-nhan"]);
    let khach = khoa_khach(&tam);
    let st = tam.trang_thai();
    let duong = "/api/modules/zalo-ca-nhan/cai";
    let cai = |url: &str, khoa: &str| json!({"cau_hinh": {"bat": "1", "dich_vu_url": url, "khoa_dich_vu": khoa, "danh_sach_cho_phep": "[\"70001\", \"70002\"]"}});
    for (url, khoa) in [(goc.as_str(), ""), (goc.as_str(), "ngan"), (goc.as_str(), "khoa-sai-nhung-du-dai-000000"), ("http://8.8.8.8:8703", ZCN)] {
        let (ma, v) = qt(&st, "POST", duong, cai(url, khoa)).await;
        assert!(ma == 400 && !v.to_string().contains("khoa-sai-nhung"), "{url} {khoa}: {ma} {v}");
    }
    assert_eq!(qt(&st, "POST", duong, cai(&goc, ZCN)).await.0, 200);

    // Gửi: đúng cuộc chat, đúng loại; đích lạ và người không có quyền thì không tới Zalo.
    let gui = |dich: &str| json!({"kenh_id": dich, "noi_dung": {"van_ban": "xin chào"}});
    for _ in 0..50 {
        if qt(&st, "POST", "/api/gui/zalo-ca-nhan", gui("900")).await.0 == 200 {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    assert_eq!(*g.gui.lock().expect("khoá"), [json!({"thread_id": "900", "loai": 1, "van_ban": "xin chào"})]);
    assert_eq!(qt(&st, "POST", "/api/gui/zalo-ca-nhan", gui("la")).await.0, 404);
    assert_eq!(goi(&st, "POST", "/api/gui/zalo-ca-nhan", None, gui("900")).await.0, 401);
    assert_eq!(goi(&st, "POST", "/api/gui/zalo-ca-nhan", Some(&khach), gui("900")).await.0, 403);
    *g.thoat.lock().expect("khoá") = true;
    let (ma, v) = qt(&st, "POST", "/api/gui/zalo-ca-nhan", gui("500")).await;
    assert_eq!(ma, 502, "Zalo đã đăng xuất thì không được báo gửi xong: {v}");
    assert_eq!(g.gui.lock().expect("khoá").len(), 1);

    // Nhận: tin có sẵn từ trước không chạy lại; tin mới của người được phép thì tới, của người lạ thì bỏ.
    let da_nhan = async |so: u64| {
        for _ in 0..200 {
            if qt(&st, "GET", "/api/kenh-vao/trang-thai", Value::Null).await.1["nhan"] == so {
                return true;
            }
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        }
        false
    };
    g.phien.lock().expect("khoá").1.extend([tin("66666", "người lạ"), tin("70001", "tin mới")]);
    assert!(da_nhan(1).await);
    // Dịch vụ khởi động lại, đánh số từ đầu: tin sau đó không bị coi là tin cũ.
    *g.phien.lock().expect("khoá") = ("lan-2".into(), vec![tin("70002", "sau khi dịch vụ chạy lại")]);
    assert!(da_nhan(2).await);
    let (_, v) = qt(&st, "GET", "/api/kenh-vao/la", Value::Null).await;
    assert!(v.to_string().contains("70001") && v.to_string().contains("70002") && !v.to_string().contains("66666"), "{v}");
    assert!(!tam.doc("modules.json").contains(ZCN), "khoá nằm ở kho bí mật");
}
