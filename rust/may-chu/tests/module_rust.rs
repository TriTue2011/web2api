#![forbid(unsafe_code)]
//! Module Rust (không phải AI): cài là kiểm thật rồi dùng ngay, đổi là thay ngay, gỡ là hết ngay.
//! Telegram và Home Assistant đều là máy chủ GIẢ trên 127.0.0.1.

mod chung_module;

use std::sync::{Arc, Mutex};

use axum::body::Bytes;
use axum::extract::State;
use axum::http::{HeaderMap, Method, StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use axum::{Json, Router};
use chung_module::{Tam, goi, khoa_khach, qt};
use serde_json::{Value, json};

const TOKEN_TG: &str = "100200:TOKEN-GIA-khong-that-aaaa";
const TOKEN_HA: &str = "token-ha-gia-khong-that-bbbb";

/// Vừa là Telegram (`/bot<token>/…`) vừa là Home Assistant (`/api/…`).
#[derive(Clone, Default)]
struct Gia {
    goi: Arc<Mutex<Vec<(String, Value)>>>,
    /// Các câu trả lời đặc biệt cho lượt `sendMessage` kế tiếp.
    tele: Arc<Mutex<Vec<(u16, Value)>>>,
    den: Arc<Mutex<&'static str>>,
    khoa_tot: Arc<Mutex<Vec<&'static str>>>,
}

impl Gia {
    fn lan(&self, duoi: &str) -> Vec<Value> {
        self.goi.lock().expect("khoá").iter().filter(|g| g.0.ends_with(duoi)).map(|g| g.1.clone()).collect()
    }
}

async fn tra_loi(State(g): State<Gia>, _m: Method, uri: Uri, h: HeaderMap, b: Bytes) -> Response {
    let duong = uri.path().to_string();
    let than: Value = serde_json::from_slice(&b).unwrap_or(Value::Null);
    g.goi.lock().expect("khoá").push((duong.clone(), than));
    if let Some(r) = duong.strip_prefix("/bot") {
        let (token, lenh) = r.split_once('/').unwrap_or((r, ""));
        if token != TOKEN_TG {
            return (StatusCode::UNAUTHORIZED, Json(json!({"ok": false, "description": "Unauthorized"}))).into_response();
        }
        let dac_biet = if lenh == "sendMessage" { g.tele.lock().expect("khoá").pop() } else { None };
        let (ma, v) = dac_biet.unwrap_or((200, json!({"ok": true, "result": {}})));
        return (StatusCode::from_u16(ma).expect("mã"), Json(v)).into_response();
    }
    if let Some(d) = duong.strip_prefix("/v1/") {
        let khoa = h.get("authorization").and_then(|a| a.to_str().ok()).unwrap_or("").to_string();
        if !g.khoa_tot.lock().expect("khoá").iter().any(|k| khoa == format!("Bearer {k}")) {
            return (StatusCode::UNAUTHORIZED, Json(json!({"error": {"message": "khoá sai"}}))).into_response();
        }
        return match d {
            "models" => Json(json!({"data": [{"id": "grok-gia"}]})).into_response(),
            _ => Json(json!({"choices": [{"message": {"role": "assistant", "content": "chào"}}]})).into_response(),
        };
    }
    if h.get("authorization").and_then(|a| a.to_str().ok()) != Some(&format!("Bearer {TOKEN_HA}")) {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    match duong.as_str() {
        "/api/" => Json(json!({"message": "API running."})).into_response(),
        // Home Assistant thật trả văn bản thuần, không phải {"result": …}.
        "/api/template" => "[\"Phòng khách\", [\"light.tran\", \"lock.cua\"]]\n[null, []]\n".into_response(),
        "/api/states" => Json(json!([
            {"entity_id": "light.tran", "state": *g.den.lock().expect("khoá"), "last_updated": "2026-12-23T01:00:00+00:00",
             "attributes": {"friendly_name": "Đèn\u{7} trần", "supported_color_modes": ["brightness"]}},
            {"entity_id": "light.san", "state": "off", "attributes": {"supported_color_modes": ["onoff"]}},
            {"entity_id": "climate.ngu", "state": "cool", "attributes": {"min_temp": 16, "max_temp": 30}},
            {"entity_id": "switch.hong", "state": "unavailable", "attributes": {}},
            {"entity_id": "script.xoa_het", "state": "off", "attributes": {}},
            {"entity_id": "lock.cua", "state": "locked", "attributes": {}},
            {"entity_id": "sensor.nhiet", "state": "27.5", "attributes": {"unit_of_measurement": "°C", "device_class": "temperature"}}
        ])).into_response(),
        d if d.starts_with("/api/services/") => {
            *g.den.lock().expect("khoá") = "on";
            Json(json!([])).into_response()
        }
        _ => StatusCode::NOT_FOUND.into_response(),
    }
}

async fn may_gia() -> (String, Gia) {
    let g = Gia { den: Arc::new(Mutex::new("off")), ..Gia::default() };
    let nghe = tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("mở cổng");
    let dia_chi = format!("http://{}", nghe.local_addr().expect("cổng"));
    let app = Router::new().fallback(tra_loi).with_state(g.clone());
    tokio::spawn(async move { axum::serve(nghe, app).await });
    (dia_chi, g)
}

fn cau_hinh_tg(goc: &str) -> Value {
    json!({"cau_hinh": {"bot_token": TOKEN_TG, "goc_thu": goc,
        "dich": r#"[{"id":"nha","ten":"Nhà","chat_id":11},{"id":"viec","chat_id":"@kenh","chu_de":7}]"#}})
}

fn cau_hinh_ha(goc: &str) -> Value {
    json!({"cau_hinh": {"dia_chi": format!("{goc}/"), "token": TOKEN_HA}})
}

#[tokio::test]
async fn telegram_cai_gui_doi_go_deu_co_hieu_luc_ngay() {
    let (goc, gia) = may_gia().await;
    let tam = Tam::tao(&["home-assistant", "telegram-bot", "grok-api"]);
    let st = tam.trang_thai();
    let gui = |kenh: Value, chu: &str| json!({"kenh_id": kenh, "noi_dung": {"van_ban": chu}});

    assert_eq!(qt(&st, "POST", "/api/gui/telegram-bot", gui(json!("nha"), "a")).await.0, 404);

    // Token sai: không lưu gì, không có gì chạy.
    let mut sai = cau_hinh_tg(&goc);
    sai["cau_hinh"]["bot_token"] = json!("999:sai-token-cccc");
    let (ma, v) = qt(&st, "POST", "/api/modules/telegram-bot/cai", sai).await;
    assert_eq!((ma, &v["ok"]), (400, &json!(false)), "{v}");
    assert!(!v.to_string().contains("sai-token"), "{v}");
    assert!(tam.doc("modules.json").is_empty() && tam.doc("bi_mat/telegram-bot.json").is_empty());

    let (ma, v) = qt(&st, "POST", "/api/modules/telegram-bot/cai", cau_hinh_tg(&goc)).await;
    assert_eq!((ma, &v["ok"]), (200, &json!(true)), "{v}");
    assert!(!tam.doc("modules.json").contains(TOKEN_TG), "token chỉ được nằm trong bi_mat/");
    assert!(tam.doc("modules.json").contains("…aaaa"));

    // Hai đích thì phải nói rõ gửi đâu; gửi đúng đích, đúng chủ đề.
    assert_eq!(qt(&st, "POST", "/api/gui/telegram-bot", gui(Value::Null, "a")).await.0, 400);
    assert_eq!(qt(&st, "POST", "/api/gui/telegram-bot", gui(json!("viec"), "xin chào")).await.0, 200);
    let da_gui = gia.lan("/sendMessage");
    assert_eq!(da_gui.len(), 1);
    assert_eq!((&da_gui[0]["chat_id"], &da_gui[0]["message_thread_id"], &da_gui[0]["text"]), (&json!("@kenh"), &json!(7), &json!("xin chào")));

    // Bị bảo chờ ngắn thì chờ rồi gửi; bị từ chối thì báo hỏng, không lộ lời Telegram hay token.
    gia.tele.lock().expect("khoá").push((429, json!({"ok": false, "parameters": {"retry_after": 1}})));
    assert_eq!(qt(&st, "POST", "/api/gui/telegram-bot", gui(json!("nha"), "b")).await.0, 200);
    gia.tele.lock().expect("khoá").push((403, json!({"ok": false, "description": "bot bị chặn LOI-RIENG"})));
    let (ma, v) = qt(&st, "POST", "/api/gui/telegram-bot", gui(json!("nha"), "c")).await;
    assert_eq!(ma, 502);
    assert!(!v.to_string().contains("LOI-RIENG") && !v.to_string().contains(TOKEN_TG), "{v}");

    // Đổi đích mà không gửi lại token: giữ token cũ, thay ngay.
    let doi = json!({"cau_hinh": {"bot_token": "…aaaa", "dich": r#"[{"id":"moi","chat_id":22}]"#}});
    assert_eq!(qt(&st, "POST", "/api/modules/telegram-bot/cai", doi).await.0, 200);
    assert_eq!(qt(&st, "POST", "/api/gui/telegram-bot", gui(json!("nha"), "d")).await.0, 404);
    assert_eq!(qt(&st, "POST", "/api/gui/telegram-bot", gui(Value::Null, "d")).await.0, 200);

    // Khởi động lại vẫn chạy; gỡ là hết ngay.
    let st = tam.trang_thai();
    assert_eq!(qt(&st, "GET", "/api/modules/telegram-bot/suc-khoe", Value::Null).await, (200, json!({"ok": true, "so_dich": 1})));
    assert_eq!(qt(&st, "DELETE", "/api/modules/telegram-bot/khoa", Value::Null).await.0, 200);
    assert_eq!(qt(&st, "POST", "/api/gui/telegram-bot", gui(json!("moi"), "e")).await.0, 404);
}

#[tokio::test]
async fn home_assistant_liet_ke_va_dieu_khien_that() {
    let (goc, gia) = may_gia().await;
    let tam = Tam::tao(&["home-assistant", "telegram-bot", "grok-api"]);
    let st = tam.trang_thai();
    let (ma, v) = qt(&st, "POST", "/api/modules/home-assistant/cai", cau_hinh_ha(&goc)).await;
    assert_eq!(ma, 200, "{v}");
    // Cài hai lần không được sinh hai nguồn trùng thiết bị.
    assert_eq!(qt(&st, "POST", "/api/modules/home-assistant/cai", cau_hinh_ha(&goc)).await.0, 200);

    let (ma, v) = qt(&st, "GET", "/api/thiet-bi", Value::Null).await;
    assert_eq!(ma, 200);
    let ds = v["thuc_the"].as_array().or_else(|| v["thiet_bi"].as_array()).unwrap_or_else(|| panic!("{v}")).clone();
    assert_eq!(ds.len(), 7, "{v}");
    let tb = |id: &str| ds.iter().find(|x| x["id"] == json!(format!("home_assistant.{id}"))).cloned().expect("có thiết bị");
    let cac_hd = |x: &Value| x["tinh_nang"].as_array().expect("mảng").iter().map(|t| t["hanh_dong"].as_str().unwrap_or("").to_string()).collect::<Vec<_>>();

    let tran = tb("light.tran");
    assert_eq!((&tran["ten"], &tran["khu"], &tran["trang_thai"]["gia_tri"]), (&json!("Đèn trần"), &json!("Phòng khách"), &json!("off")));
    assert_eq!(cac_hd(&tran), ["bat", "tat", "chinh_sang"]);
    assert_eq!(cac_hd(&tb("light.san")), ["bat", "tat"], "đèn chỉ bật/tắt không khai chỉnh sáng");
    assert_eq!(tb("climate.ngu")["tinh_nang"][0]["tham_so"]["properties"]["muc"]["maximum"], json!(30.0));
    assert!(cac_hd(&tb("lock.cua")).is_empty() && tb("lock.cua")["rui_ro_mac_dinh"] == "nguy_hiem");
    assert!(cac_hd(&tb("sensor.nhiet")).is_empty() && tb("sensor.nhiet")["rui_ro_mac_dinh"] == "doc");

    let lam = |id: &str| format!("/api/thiet-bi/home_assistant.{id}/hanh-dong");
    // Thiết bị mới phải được quản trị xác nhận một lần rồi mới điều khiển được.
    let sang = json!({"hanh_dong": "chinh_sang", "tham_so": {"muc_sang": 40}});
    assert_eq!(qt(&st, "POST", &lam("light.tran"), sang.clone()).await.0, 409);
    for id in ["light.tran", "climate.ngu", "switch.hong"] {
        let duong = format!("/api/thiet-bi/home_assistant.{id}/xac-nhan");
        assert_eq!(qt(&st, "POST", &duong, json!({})).await.0, 200);
    }
    let (ma, v) = qt(&st, "POST", &lam("light.tran"), sang).await;
    assert_eq!(ma, 200, "{v}");
    assert_eq!(gia.lan("/api/services/light/turn_on"), vec![json!({"entity_id": "light.tran", "brightness_pct": 40})]);
    let (_, v) = qt(&st, "GET", "/api/thiet-bi/home_assistant.light.tran", Value::Null).await;
    assert!(v.to_string().contains("\"gia_tri\":\"on\""), "vừa bật xong phải thấy trạng thái mới: {v}");

    let (ma, _) = qt(&st, "POST", &lam("climate.ngu"), json!({"hanh_dong": "dat_nhiet_do", "tham_so": {"muc": 45}})).await;
    assert_eq!(ma, 400, "ngoài biên của máy lạnh");
    let (ma, v) = qt(&st, "POST", &lam("switch.hong"), json!({"hanh_dong": "bat"})).await;
    assert_eq!(ma, 502);
    assert!(v.to_string().contains("mất kết nối"), "{v}");
    assert!(gia.lan("/switch/turn_on").is_empty());
}

#[tokio::test]
async fn home_assistant_mien_chay_ma_khong_bao_gio_mo_va_khoa_cua_phai_xac_nhan() {
    let (goc, gia) = may_gia().await;
    let tam = Tam::tao(&["home-assistant", "telegram-bot", "grok-api"]);
    let st = tam.trang_thai();
    let mut c = cau_hinh_ha(&goc);
    c["cau_hinh"]["nhom_duoc_dieu_khien"] = json!("script, lock");
    assert_eq!(qt(&st, "POST", "/api/modules/home-assistant/cai", c).await.0, 200);
    let lam = |id: &str| format!("/api/thiet-bi/home_assistant.{id}/hanh-dong");
    for hd in ["bat", "turn_on", "kich_hoat"] {
        assert_eq!(qt(&st, "POST", &lam("script.xoa_het"), json!({"hanh_dong": hd})).await.0, 400);
    }
    assert_eq!(qt(&st, "POST", &lam("light.tran"), json!({"hanh_dong": "bat"})).await.0, 400, "ngoài nhóm đã chọn");
    assert_eq!(qt(&st, "POST", &lam("lock.cua"), json!({"hanh_dong": "mo_khoa"})).await.0, 409);
    assert!(gia.lan("/lock/unlock").is_empty() && gia.lan("/script/turn_on").is_empty());
}

#[tokio::test]
async fn token_ha_sai_va_dia_chi_bi_chan_khong_duoc_luu() {
    let (goc, _gia) = may_gia().await;
    let tam = Tam::tao(&["home-assistant", "telegram-bot", "grok-api"]);
    let st = tam.trang_thai();
    let mut c = cau_hinh_ha(&goc);
    c["cau_hinh"]["token"] = json!("token-sai-dddd");
    let (ma, v) = qt(&st, "POST", "/api/modules/home-assistant/cai", c).await;
    assert!(ma == 400 && v["loi"].as_str().is_some_and(|l| l.contains("token") && !l.contains("dddd")), "{v}");
    for xau in ["http://169.254.169.254", "file:///etc/passwd", "http://a:b@127.0.0.1", ""] {
        let (ma, v) = qt(&st, "POST", "/api/modules/home-assistant/cai", cau_hinh_ha(xau)).await;
        assert_eq!(ma, 400, "{xau}: {v}");
    }
    assert!(tam.doc("modules.json").is_empty());
}

/// Leo thang quyền: cài, đọc sức khoẻ, gỡ là việc của quản trị.
#[tokio::test]
async fn khoa_khach_khong_cai_khong_go_duoc_module() {
    let (goc, gia) = may_gia().await;
    let tam = Tam::tao(&["home-assistant", "telegram-bot", "grok-api"]);
    let khoa = khoa_khach(&tam);
    let st = tam.trang_thai();
    for (pt, d) in [("POST", "cai"), ("DELETE", "khoa"), ("GET", "suc-khoe")] {
        let duong = format!("/api/modules/home-assistant/{d}");
        assert_eq!(goi(&st, pt, &duong, None, cau_hinh_ha(&goc)).await.0, 401, "{duong}");
        assert_eq!(goi(&st, pt, &duong, Some(&khoa), cau_hinh_ha(&goc)).await.0, 403, "{duong}");
    }
    assert!(gia.goi.lock().expect("khoá").is_empty() && tam.doc("modules.json").is_empty());
}

/// Máy mới chưa có khoá nào: nhập khoá là chat được ngay, thêm bớt khoá có hiệu lực ngay, gỡ là hết.
#[tokio::test]
async fn api_dung_khoa_nhap_khoa_la_chat_duoc_ngay() {
    let (goc, gia) = may_gia().await;
    let tam = Tam::tao(&["home-assistant", "telegram-bot", "grok-api"]);
    let st = tam.trang_thai();
    *gia.khoa_tot.lock().expect("khoá") = vec!["xai-gia-tot-1111", "xai-gia-tot-3333"];
    let cai = |khoa: Value| json!({"cau_hinh": {"api_keys": khoa, "base_url": goc}});
    let chat = json!({"model": "grok-api/grok-gia", "messages": [{"role": "user", "content": "chào"}]});
    let duong = "/api/modules/grok-api/cai";

    let (ma, v) = qt(&st, "POST", duong, cai(json!(["xai-gia-hong-2222"]))).await;
    assert_eq!((ma, &v["ket_qua_tung_khoa"][0]["ok"]), (400, &json!(false)), "{v}");
    assert!(tam.doc("modules.json").is_empty());

    let (ma, v) = qt(&st, "POST", duong, cai(json!(["xai-gia-tot-1111", "xai-gia-hong-2222"]))).await;
    assert_eq!((ma, v["ket_qua_tung_khoa"].as_array().map(Vec::len)), (200, Some(2)), "{v}");
    assert_eq!(qt(&st, "POST", "/v1/chat/completions", chat.clone()).await.0, 200);
    assert!(!tam.doc("bi_mat/grok-api.json").contains("2222"), "khoá mới bị từ chối thì không lưu");

    // Khoá đã lưu đang trục trặc không bị mất khi thêm khoá khác.
    *gia.khoa_tot.lock().expect("khoá") = vec!["xai-gia-tot-3333"];
    let (ma, v) = qt(&st, "POST", duong, json!({"cau_hinh": {"api_keys": {"them": ["xai-gia-tot-3333"]}}})).await;
    assert_eq!(ma, 200, "{v}");
    assert!(tam.doc("bi_mat/grok-api.json").contains("1111") && tam.doc("bi_mat/grok-api.json").contains("3333"));
    assert_eq!(qt(&st, "POST", "/v1/chat/completions", chat.clone()).await.0, 200);

    assert_eq!(qt(&st, "DELETE", "/api/modules/grok-api/khoa", Value::Null).await.0, 200);
    assert_ne!(qt(&st, "POST", "/v1/chat/completions", chat).await.0, 200);
}

/// Giao diện thêm/bớt từng khoá bằng `{"giu", "them"}`; trước đây dạng này bị lưu nguyên và làm mất hết khoá.
#[test]
fn ghep_cau_hinh_them_bot_tung_khoa_ma_khong_mat_khoa_cu() {
    let kieu = |k: &str| match k {
        "api_keys" => "danh_sach_bi_mat",
        "proxy_token" => "bi_mat",
        _ => "chuoi",
    };
    let mut c = may_chu::kho_module::CauHinhGhep::default();
    let mut ghep = |v: Value| c.ghep(v.as_object().expect("đối tượng"), kieu).map(|()| Value::Object(c.day_du()));
    let v = ghep(json!({"api_keys": ["khoa-gia-1111", "khoa-gia-2222"], "base_url": "http://x"})).expect("đạt");
    assert_eq!(v["api_keys"], json!(["khoa-gia-1111", "khoa-gia-2222"]));
    let v = ghep(json!({"api_keys": {"them": ["khoa-gia-3333", "khoa-gia-1111"]}})).expect("đạt");
    assert_eq!(v["api_keys"], json!(["khoa-gia-1111", "khoa-gia-2222", "khoa-gia-3333"]));
    let v = ghep(json!({"api_keys": {"giu": [2]}, "proxy_token": "bi-mat-gia-9999"})).expect("đạt");
    assert_eq!((&v["api_keys"], &v["base_url"]), (&json!(["khoa-gia-3333"]), &json!("http://x")));
    let v = ghep(json!({"proxy_token": "…9999", "api_keys": {}})).expect("đạt");
    assert_eq!((&v["proxy_token"], &v["api_keys"]), (&json!("bi-mat-gia-9999"), &json!(["khoa-gia-3333"])));
    for sai in [json!({"giu": [5]}), json!({"giu": "x"}), json!({"them": ["…3333"]}), json!({"la": 1}), json!(["…3333"])] {
        let e = ghep(json!({"api_keys": sai})).expect_err("phải lỗi");
        assert!(!e.contains("3333"), "{e}");
    }
}
