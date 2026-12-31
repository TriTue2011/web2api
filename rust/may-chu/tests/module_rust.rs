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
use may_chu::AppState;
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
    de_ai: Arc<Mutex<Option<Value>>>,
    khong_khu: Arc<std::sync::atomic::AtomicBool>,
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
            _ => {
                let chu = g.de_ai.lock().expect("khoá").as_ref().map_or_else(|| "chào".to_string(), Value::to_string);
                Json(json!({"choices": [{"message": {"role": "assistant", "content": chu}}]})).into_response()
            }
        };
    }
    if h.get("authorization").and_then(|a| a.to_str().ok()) != Some(&format!("Bearer {TOKEN_HA}")) {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    match duong.as_str() {
        "/api/" => Json(json!({"message": "API running."})).into_response(),
        // Home Assistant thật trả văn bản thuần, không phải {"result": …}.
        // `switch.cam_ghi_hinh` nằm chung máy với một camera.
        "/api/template" if g.khong_khu.load(std::sync::atomic::Ordering::SeqCst) => StatusCode::UNAUTHORIZED.into_response(),
        "/api/template" => "[\"Phòng khách\", [\"light.tran\", \"lock.cua\"]]\n[null, []]\n[\"camera.san\", \"switch.cam_ghi_hinh\"]\ntrue\n".into_response(),
        d if d == "/api/states" || d.starts_with("/api/states/") => mot_hoac_ca(d, json!([
            {"entity_id": "light.tran", "state": *g.den.lock().expect("khoá"), "last_updated": "2026-12-23T01:00:00+00:00",
             "attributes": {"friendly_name": "Đèn\u{7} trần", "supported_color_modes": ["brightness"]}},
            {"entity_id": "light.san", "state": "off", "attributes": {"supported_color_modes": ["onoff"]}},
            {"entity_id": "climate.ngu", "state": "cool", "attributes": {"min_temp": 16, "max_temp": 30}},
            {"entity_id": "switch.hong", "state": "unavailable", "attributes": {}},
            {"entity_id": "switch.cam_ghi_hinh", "state": "on", "attributes": {}},
            {"entity_id": "script.xoa_het", "state": "off", "attributes": {}},
            {"entity_id": "lock.cua", "state": "locked", "attributes": {}},
            {"entity_id": "sensor.nhiet", "state": "27.5", "attributes": {"unit_of_measurement": "°C", "device_class": "temperature"}}
        ])),
        d if d.starts_with("/api/services/") => {
            *g.den.lock().expect("khoá") = "on";
            Json(json!([])).into_response()
        }
        _ => StatusCode::NOT_FOUND.into_response(),
    }
}

/// `/api/states` trả cả danh sách, `/api/states/<mã>` trả đúng một thiết bị hoặc 404, như Home Assistant thật.
fn mot_hoac_ca(duong: &str, ds: Value) -> Response {
    let Some(ma) = duong.strip_prefix("/api/states/") else { return Json(ds).into_response() };
    match ds.as_array().and_then(|a| a.iter().find(|s| s["entity_id"] == ma)) {
        Some(s) => Json(s.clone()).into_response(),
        None => StatusCode::NOT_FOUND.into_response(),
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
async fn go_module_khong_liet_ke_duoc_nguon_thi_bao_loi_kho() {
    let tam = Tam::tao(&[]);
    let st = tam.trang_thai();
    // Tệp thường chắn chỗ thư mục nguồn: catalog quét không đầy đủ.
    std::fs::write(st.cau_hinh.data_dir.join("modules"), "không phải thư mục").expect("tạo tệp chặn");
    let (ma, v) = qt(&st, "DELETE", "/api/modules/xa-gia", Value::Null).await;
    assert_eq!(ma, 500, "{v}");
}

#[tokio::test]
async fn go_module_co_that_thieu_nguon_thi_giu_nguyen_cau_hinh() {
    let tam = Tam::tao(&[]);
    let mut st = tam.trang_thai();
    // Tam không cấp nguồn ảnh: tự dựng nguồn ảnh tạm chứa facebook còn
    // đọc được, rồi chặn nguồn dữ liệu bằng tệp thường.
    let anh = st.cau_hinh.data_dir.join("anh-gia");
    let dich = anh.join("facebook");
    std::fs::create_dir_all(&dich).expect("thư mục module ở nguồn ảnh");
    let nguon = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../modules/facebook/manifest.json");
    std::fs::copy(nguon, dich.join("manifest.json")).expect("manifest ở nguồn ảnh");
    st.cau_hinh.modules_anh_dir = Some(anh);
    let ch = &st.cau_hinh;
    tam.ghi("modules.json", &json!({"modules": [{"id": "facebook", "cau_hinh_cong_khai": {}}]}));
    let cu = tam.doc("modules.json");
    std::fs::write(ch.data_dir.join("modules"), "không phải thư mục").expect("tạo tệp chặn");
    let (catalog, loi) = may_chu::kho_module::quet_catalog(ch);
    assert!(catalog.contains_key("facebook"));
    assert!(may_chu::kho_module::catalog_khong_day_du(&loi));

    let (ma, v) = qt(&st, "DELETE", "/api/modules/facebook", Value::Null).await;
    assert_eq!(ma, 500, "{v}");
    assert_eq!(v["error"]["code"], "store_unreadable", "{v}");
    assert_eq!(tam.doc("modules.json"), cu);
}

#[tokio::test]
async fn go_module_da_tai_khong_bi_chan_boi_manifest_khac_hong() {
    use std::fs;

    let tam = Tam::tao(&[]);
    let st = tam.trang_thai();
    let cha = st.cau_hinh.data_dir.join("modules");
    let thu_muc = cha.join("facebook");
    fs::create_dir_all(&thu_muc).expect("thư mục module");
    let nguon = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../modules/facebook/manifest.json");
    fs::copy(nguon, thu_muc.join("manifest.json")).expect("manifest");
    fs::create_dir_all(cha.join("hong-gia")).expect("thư mục module hỏng");
    fs::write(cha.join("hong-gia/manifest.json"), "{").expect("manifest hỏng");
    let (catalog, loi) = may_chu::kho_module::quet_catalog(&st.cau_hinh);
    assert!(catalog.contains_key("facebook"));
    assert!(!loi.is_empty());

    let (ma, v) = qt(&st, "DELETE", "/api/modules/facebook", Value::Null).await;
    assert_eq!(ma, 200, "{v}");
    assert!(!thu_muc.exists());
    assert!(cha.join("hong-gia/manifest.json").exists());
}

#[tokio::test]
async fn go_module_tu_xa_con_dau_cho_xoa_thi_don_sach() {
    use may_chu::kho_module::{doc_tu_xa_json, luu_tu_xa};

    let tam = Tam::tao(&[]);
    let st = tam.trang_thai();
    let ch = &st.cau_hinh;
    std::fs::create_dir_all(ch.data_dir.join("bi_mat")).expect("thư mục bí mật");
    std::fs::write(ch.data_dir.join("bi_mat/xa-gia.xoa-cho.json"), "").expect("dấu chờ xoá");
    std::fs::write(ch.data_dir.join("bi_mat/xa-gia.json"), "{}").expect("bí mật sót");
    std::fs::write(ch.data_dir.join("model.json"), "{\"xa-gia\":{\"tat\":[]}}").expect("model cài đặt");
    let (ma, v) = qt(&st, "DELETE", "/api/modules/xa-gia", Value::Null).await;
    assert_eq!(ma, 200, "{v}");
    assert!(!ch.data_dir.join("bi_mat/xa-gia.xoa-cho.json").exists());
    assert!(!ch.data_dir.join("bi_mat/xa-gia.json").exists());
    assert!(!tam.doc("model.json").contains("xa-gia"));
    // Tạo lại cùng mã sau khi gỡ xong thì bản ghi mới còn nguyên.
    let ban_ghi = json!({"id": "xa-gia"}).as_object().expect("đối tượng").clone();
    luu_tu_xa(ch, ban_ghi, Some("khoa-gia"), None).expect("tạo lại");
    assert!(doc_tu_xa_json(&ch.data_dir).expect("đọc lại").iter().any(|m| m["id"] == "xa-gia"));
}

#[tokio::test]
async fn go_module_tu_xa_xoa_model_hong_thi_go_lai_duoc() {
    use may_chu::kho_module::{doc_tu_xa_json, luu_tu_xa};

    let tam = Tam::tao(&[]);
    let st = tam.trang_thai();
    let ch = &st.cau_hinh;
    let ban_ghi = json!({"id": "xa-gia"}).as_object().expect("đối tượng").clone();
    luu_tu_xa(ch, ban_ghi, Some("khoa-gia"), None).expect("lưu module từ xa");
    std::fs::write(ch.data_dir.join("model.json"), "{hong").expect("model hỏng");
    let (ma, v) = qt(&st, "DELETE", "/api/modules/xa-gia", Value::Null).await;
    assert_eq!(ma, 500, "{v}");
    // Bản ghi còn nguyên để gỡ lại sau khi kho model hết hỏng.
    assert!(doc_tu_xa_json(&ch.data_dir).expect("đọc lại").iter().any(|m| m["id"] == "xa-gia"));
    std::fs::write(ch.data_dir.join("model.json"), "{\"xa-gia\":{\"tat\":[]}}").expect("model lành");
    let (ma, v) = qt(&st, "DELETE", "/api/modules/xa-gia", Value::Null).await;
    assert_eq!(ma, 200, "{v}");
    assert!(!doc_tu_xa_json(&ch.data_dir).expect("đọc lại").iter().any(|m| m["id"] == "xa-gia"));
    assert!(!tam.doc("model.json").contains("xa-gia"));
}

#[tokio::test]
async fn go_module_da_tai_xoa_model_hong_thi_tra_lai_thu_muc() {
    use std::fs;

    let tam = Tam::tao(&[]);
    let st = tam.trang_thai();
    let goc = &st.cau_hinh.data_dir;
    let thu_muc = goc.join("modules/facebook");
    fs::create_dir_all(&thu_muc).expect("thư mục module");
    let nguon = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../modules/facebook/manifest.json");
    let manifest = thu_muc.join("manifest.json");
    fs::copy(nguon, &manifest).expect("manifest");
    let mf_cu = fs::read(&manifest).expect("đọc manifest");
    tam.ghi("modules.json", &json!({"modules": [{"id": "facebook", "cau_hinh_cong_khai": {}}]}));
    let cu = tam.doc("modules.json");
    fs::write(goc.join("model.json"), "{hong").expect("model hỏng");

    let (ma, v) = qt(&st, "DELETE", "/api/modules/facebook", Value::Null).await;
    assert_eq!(ma, 500, "{v}");
    assert_eq!(v["error"]["code"], "store_unreadable", "{v}");
    assert_eq!(fs::read(&manifest).expect("manifest đã trả lại"), mf_cu);
    assert_eq!(tam.doc("modules.json"), cu);
    assert_eq!(tam.doc("model.json"), "{hong");

    tam.ghi("model.json", &json!({"facebook": {"tat": ["facebook/nho"], "mac_dinh": {}}}));
    let (ma, v) = qt(&st, "DELETE", "/api/modules/facebook", Value::Null).await;
    assert_eq!(ma, 200, "{v}");
    assert!(!thu_muc.exists());
    assert!(!tam.doc("model.json").contains("facebook"));
    assert!(!tam.doc("modules.json").contains("facebook"));
}

#[cfg(unix)]
#[tokio::test]
async fn go_module_da_tai_doi_ten_hong_thi_giu_nguyen_model() {
    use std::fs;
    use std::os::unix::fs::PermissionsExt;

    let tam = Tam::tao(&[]);
    let st = tam.trang_thai();
    let goc = &st.cau_hinh.data_dir;
    let cha = goc.join("modules");
    let thu_muc = cha.join("facebook");
    fs::create_dir_all(&thu_muc).expect("thư mục module");
    let nguon = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../modules/facebook/manifest.json");
    fs::copy(nguon, thu_muc.join("manifest.json")).expect("manifest");
    tam.ghi("model.json", &json!({"facebook": {"tat": ["facebook/nho"], "mac_dinh": {}}}));
    let model_cu = fs::read(goc.join("model.json")).expect("đọc model cũ");

    let quyen_cu = fs::metadata(&cha).expect("thư mục cha").permissions();
    fs::set_permissions(&cha, fs::Permissions::from_mode(0o555)).expect("chặn đổi tên");
    // Người dùng đặc quyền vẫn ghi được nên không tái hiện được lỗi.
    if fs::create_dir(cha.join(".thu-ghi")).is_ok() {
        fs::set_permissions(&cha, quyen_cu).expect("khôi phục quyền");
        return;
    }
    let (ma, v) = qt(&st, "DELETE", "/api/modules/facebook", Value::Null).await;
    fs::set_permissions(&cha, quyen_cu).expect("khôi phục quyền");
    assert_eq!(ma, 500, "{v}");
    assert!(thu_muc.join("manifest.json").is_file());
    assert_eq!(fs::read(goc.join("model.json")).expect("đọc lại model"), model_cu);

    let (ma, v) = qt(&st, "DELETE", "/api/modules/facebook", Value::Null).await;
    assert_eq!(ma, 200, "{v}");
    assert!(!thu_muc.exists());
    assert!(!tam.doc("model.json").contains("facebook"));
}

#[tokio::test]
async fn go_module_da_tai_xoa_model_hong_thi_thu_muc_con_nguyen() {
    let tam = Tam::tao(&[]);
    let st = tam.trang_thai();
    let ch = &st.cau_hinh;
    let thu_muc = ch.data_dir.join("modules/facebook");
    std::fs::create_dir_all(&thu_muc).expect("thư mục module");
    let nguon = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../modules/facebook/manifest.json");
    std::fs::copy(nguon, thu_muc.join("manifest.json")).expect("manifest");
    std::fs::write(ch.data_dir.join("model.json"), "{hong").expect("model hỏng");
    let (ma, v) = qt(&st, "DELETE", "/api/modules/facebook", Value::Null).await;
    assert_eq!(ma, 500, "{v}");
    assert!(thu_muc.join("manifest.json").is_file(), "chưa gỡ gì để gỡ lại được");
    std::fs::write(ch.data_dir.join("model.json"), "{\"facebook\":{\"tat\":[]}}").expect("model lành");
    let (ma, v) = qt(&st, "DELETE", "/api/modules/facebook", Value::Null).await;
    assert_eq!(ma, 200, "{v}");
    assert!(!thu_muc.exists());
    assert!(!tam.doc("model.json").contains("facebook"));
}

/// Xoá cấu hình module hỏng: thư mục, cấu hình module và cấu hình model đều còn nguyên, gỡ lại được.
#[tokio::test]
async fn go_module_xoa_cau_hinh_hong_thi_cau_hinh_model_con_nguyen() {
    let tam = Tam::tao(&[]);
    let st = tam.trang_thai();
    let ch = &st.cau_hinh;
    let thu_muc = ch.data_dir.join("modules/facebook");
    std::fs::create_dir_all(&thu_muc).expect("thư mục module");
    let nguon = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../modules/facebook/manifest.json");
    std::fs::copy(nguon, thu_muc.join("manifest.json")).expect("manifest");
    tam.ghi("model.json", &json!({"facebook": {"tat": ["facebook/nho"], "mac_dinh": {}}}));
    let cu = tam.doc("model.json");
    std::fs::write(ch.data_dir.join("modules.json"), "{hong").expect("cấu hình module hỏng");
    let (ma, v) = qt(&st, "DELETE", "/api/modules/facebook", Value::Null).await;
    assert_eq!(ma, 500, "{v}");
    assert!(thu_muc.join("manifest.json").is_file());
    let doc = |chu: &str| serde_json::from_str::<Value>(chu).expect("JSON");
    assert_eq!(doc(&tam.doc("model.json")), doc(&cu));
}

#[tokio::test]
async fn luu_tu_xa_tep_bi_mat_khong_bien_mat_khi_luu_lai() {
    use may_chu::kho_module::luu_tu_xa;
    use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

    let tam = Tam::tao(&[]);
    let st = tam.trang_thai();
    let ch = &st.cau_hinh;
    let ban_ghi = || json!({"id": "xa-gia"}).as_object().expect("đối tượng").clone();
    luu_tu_xa(ch, ban_ghi(), Some("khoa-gia-1"), None).expect("lưu lần đầu");
    let tep = ch.data_dir.join("bi_mat/xa-gia.json");
    assert!(tep.is_file());

    // Luồng kiểm liên tục: tệp bí mật không được biến mất trong lúc
    // lưu lại, người đọc không giữ khoá ghi vẫn phải thấy tệp.
    let dung = Arc::new(AtomicBool::new(false));
    let mat = Arc::new(AtomicU64::new(0));
    let (dung2, mat2, tep2) = (dung.clone(), mat.clone(), tep.clone());
    let kiem = std::thread::spawn(move || {
        while !dung2.load(Ordering::Relaxed) {
            if !tep2.is_file() {
                mat2.fetch_add(1, Ordering::Relaxed);
            }
            std::thread::yield_now();
        }
    });
    for i in 0..300 {
        let khoa = if i % 2 == 0 { "khoa-gia-2" } else { "khoa-gia-1" };
        luu_tu_xa(ch, ban_ghi(), Some(khoa), None).expect("lưu lại");
    }
    dung.store(true, Ordering::Relaxed);
    kiem.join().expect("luồng kiểm");
    assert_eq!(mat.load(Ordering::Relaxed), 0, "tệp bí mật từng biến mất khi lưu lại");
    assert!(tep.is_file());
}

#[tokio::test]
async fn luu_tu_xa_khong_bi_mat_don_ca_ban_du_phong_sot() {
    use may_chu::kho_module::luu_tu_xa;

    let tam = Tam::tao(&[]);
    let st = tam.trang_thai();
    let ch = &st.cau_hinh;
    let ban_ghi = || json!({"id": "xa-gia"}).as_object().expect("đối tượng").clone();
    luu_tu_xa(ch, ban_ghi(), Some("khoa-gia"), None).expect("lưu có khoá");
    // Lượt trước đã xoá .json nhưng hỏng khi dọn .cu, nay thử lại.
    std::fs::remove_file(ch.data_dir.join("bi_mat/xa-gia.json")).expect("xoá tệp chính");
    std::fs::write(ch.data_dir.join("bi_mat/xa-gia.cu"), "cu-gia").expect("bản dự phòng sót");
    luu_tu_xa(ch, ban_ghi(), None, None).expect("lưu không bí mật");
    assert!(!ch.data_dir.join("bi_mat/xa-gia.json").exists());
    assert!(!ch.data_dir.join("bi_mat/xa-gia.cu").exists());
}

#[tokio::test]
async fn truong_bi_mat_cu_doi_sang_chuoi_khong_con_ghi_de() {
    use may_chu::kho_module::{CauHinhGhep, doc_modules_json_chat};

    let tam = Tam::tao(&[]);
    let st = tam.trang_thai();
    let ch = &st.cau_hinh;
    let mut ghep = CauHinhGhep::default();
    ghep.ghep(json!({"muc": "bi-mat-gia-cu"}).as_object().expect("đối tượng"), |_| "bi_mat")
        .expect("ghép bí mật");
    ghep.luu(ch, "thu-gia").expect("lưu lần đầu");
    assert!(!tam.doc("bi_mat/thu-gia.json").is_empty());

    ghep.ghep(json!({"muc": "chuỗi mới"}).as_object().expect("đối tượng"), |_| "chuoi")
        .expect("đổi kiểu");
    ghep.luu(ch, "thu-gia").expect("lưu lần sau");
    let ds = doc_modules_json_chat(&ch.data_dir).expect("đọc lại");
    let muc = ds.iter().find(|m| m["id"] == "thu-gia").expect("module");
    assert_eq!(muc["cau_hinh_cong_khai"]["muc"], "chuỗi mới");
    assert!(!ch.data_dir.join("bi_mat/thu-gia.json").exists());
}

#[cfg(unix)]
#[tokio::test]
async fn doi_kieu_bi_mat_ghi_modules_hong_thi_giu_bi_mat_cu() {
    use may_chu::kho_module::CauHinhGhep;
    use std::os::unix::fs::PermissionsExt;

    let tam = Tam::tao(&[]);
    let st = tam.trang_thai();
    let ch = &st.cau_hinh;
    let mut ghep = CauHinhGhep::default();
    ghep.ghep(
        json!({"a": "bi-mat-gia-a", "b": "bi-mat-gia-b"}).as_object().expect("đối tượng"),
        |_| "bi_mat",
    )
    .expect("ghép hai bí mật");
    ghep.luu(ch, "thu-gia").expect("lưu lần đầu");
    let cu = tam.doc("bi_mat/thu-gia.json");
    assert!(!cu.is_empty());
    // Chuyển a thành chuỗi công khai, b vẫn là bí mật.
    ghep.ghep(json!({"a": "chuỗi mới"}).as_object().expect("đối tượng"), |k| {
        if k == "a" { "chuoi" } else { "bi_mat" }
    })
    .expect("đổi kiểu");
    // Thư mục gốc chỉ đọc: bi_mat/ vẫn ghi được, modules.json thì không.
    std::fs::set_permissions(&ch.data_dir, std::fs::Permissions::from_mode(0o555)).expect("chặn ghi");
    if std::fs::write(ch.data_dir.join("thu-ghi"), "").is_ok() {
        // Chạy bằng root thì quyền thư mục không chặn được, bỏ qua bài.
        let _ = std::fs::remove_file(ch.data_dir.join("thu-ghi"));
        std::fs::set_permissions(&ch.data_dir, std::fs::Permissions::from_mode(0o755)).expect("mở ghi");
        return;
    }
    let kq = ghep.luu(ch, "thu-gia");
    std::fs::set_permissions(&ch.data_dir, std::fs::Permissions::from_mode(0o755)).expect("mở ghi");
    assert!(kq.is_err(), "ghi modules.json phải hỏng");
    assert_eq!(tam.doc("bi_mat/thu-gia.json"), cu, "bí mật cũ phải còn nguyên");
}

#[tokio::test]
async fn model_bo_sung_sai_cau_truc_phan_tu_thi_khong_ghi_de() {
    use may_chu::kho_module::{doc_model_bo_sung, kiem_va_luu_model_bo_sung};

    let tam = Tam::tao(&[]);
    let st = tam.trang_thai();
    let ch = &st.cau_hinh;
    std::fs::create_dir_all(ch.data_dir.join("model_bo_sung")).expect("thư mục model bổ sung");
    let hong = "{\"models\":[null,{\"id\":42}]}";
    std::fs::write(ch.data_dir.join("model_bo_sung/xa-gia.json"), hong).expect("tệp hỏng cấu trúc");
    assert!(doc_model_bo_sung(&ch.data_dir, "xa-gia").is_err());
    assert!(kiem_va_luu_model_bo_sung(&ch.data_dir, "xa-gia", &json!({"models": []})).is_err());
    assert_eq!(tam.doc("model_bo_sung/xa-gia.json"), hong, "không được ghi đè tệp hỏng");
}

#[cfg(unix)]
#[tokio::test]
async fn model_bo_sung_phan_biet_yeu_cau_sai_va_loi_ghi_kho() {
    use may_chu::kho_module::{LoiModelBoSung, kiem_va_luu_model_bo_sung};
    use std::os::unix::fs::PermissionsExt;

    let tam = Tam::tao(&[]);
    let st = tam.trang_thai();
    let ch = &st.cau_hinh;
    let sai = kiem_va_luu_model_bo_sung(&ch.data_dir, "xa-gia", &json!({"models": [null]}));
    assert!(matches!(sai, Err(LoiModelBoSung::YeuCau(_))), "{sai:?}");
    let thu_muc = ch.data_dir.join("model_bo_sung");
    std::fs::create_dir_all(&thu_muc).expect("thư mục model bổ sung");
    std::fs::write(thu_muc.join("xa-gia.json"), "{\"models\":[]}").expect("tệp cũ lành");
    std::fs::set_permissions(&thu_muc, std::fs::Permissions::from_mode(0o555)).expect("chặn ghi");
    if std::fs::write(thu_muc.join("thu-ghi"), "").is_ok() {
        let _ = std::fs::remove_file(thu_muc.join("thu-ghi"));
        std::fs::set_permissions(&thu_muc, std::fs::Permissions::from_mode(0o755)).expect("mở ghi");
        return;
    }
    let kq = kiem_va_luu_model_bo_sung(&ch.data_dir, "xa-gia", &json!({"models": [{"id": "m1"}]}));
    std::fs::set_permissions(&thu_muc, std::fs::Permissions::from_mode(0o755)).expect("mở ghi");
    assert!(matches!(kq, Err(LoiModelBoSung::Kho(_))), "{kq:?}");
}

#[tokio::test]
async fn doi_sang_chuoi_nap_lai_dung_gia_tri_moi() {
    use may_chu::kho_module::CauHinhGhep;

    let tam = Tam::tao(&[]);
    let st = tam.trang_thai();
    let ch = &st.cau_hinh;
    let mut ghep = CauHinhGhep::default();
    ghep.ghep(json!({"muc": "bí mật giả"}).as_object().expect("đối tượng"), |_| "bi_mat")
        .expect("ghép bí mật");
    ghep.luu(ch, "thu-gia").expect("lưu bí mật");

    let mut ghep = CauHinhGhep::doc(ch, st.bo_giai_ma.as_ref(), "thu-gia").expect("nạp cấu hình");
    assert_eq!(ghep.day_du()["muc"], "bí mật giả");
    ghep.ghep(json!({"muc": "chuỗi mới"}).as_object().expect("đối tượng"), |_| "chuoi")
        .expect("đổi kiểu");
    ghep.luu(ch, "thu-gia").expect("lưu chuỗi");

    let nap_lai = CauHinhGhep::doc(ch, st.bo_giai_ma.as_ref(), "thu-gia").expect("nạp lại");
    assert_eq!(nap_lai.day_du()["muc"], "chuỗi mới");
}

#[cfg(unix)]
#[tokio::test]
async fn doi_sang_chuoi_loi_ghi_cong_khai_van_giu_bi_mat() {
    use may_chu::kho_module::CauHinhGhep;
    use std::os::unix::fs::PermissionsExt;

    let tam = Tam::tao(&[]);
    let st = tam.trang_thai();
    let ch = &st.cau_hinh;
    let mut ghep = CauHinhGhep::default();
    ghep.ghep(json!({"muc": "bí mật giả"}).as_object().expect("đối tượng"), |_| "bi_mat")
        .expect("ghép bí mật");
    ghep.luu(ch, "thu-gia").expect("lưu lần đầu");
    let tep = ch.data_dir.join("bi_mat/thu-gia.json");
    let cu = std::fs::read(&tep).expect("đọc bí mật");
    ghep.ghep(json!({"muc": "chuỗi mới"}).as_object().expect("đối tượng"), |_| "chuoi")
        .expect("đổi kiểu");

    let quyen = std::fs::metadata(&ch.data_dir).expect("metadata").permissions();
    std::fs::set_permissions(&ch.data_dir, std::fs::Permissions::from_mode(0o500))
        .expect("đặt chỉ đọc");
    let thu = ch.data_dir.join(".kiem_ghi_module");
    let bi_chan = std::fs::write(&thu, b"").is_err();
    let kq = bi_chan.then(|| ghep.luu(ch, "thu-gia"));
    std::fs::set_permissions(&ch.data_dir, quyen).expect("khôi phục quyền");
    if let Some(kq) = kq {
        assert!(kq.is_err());
        assert_eq!(std::fs::read(&tep).expect("bí mật còn nguyên"), cu);
    } else {
        std::fs::remove_file(thu).expect("dọn tệp thử");
    }
}

#[tokio::test]
async fn xoa_lai_tu_xa_don_bi_mat_con_sot_khong_dung_bi_mat_cuc_bo() {
    use may_chu::kho_module::{doc_tu_xa_json, luu_tu_xa, xoa_tu_xa};

    let tam = Tam::tao(&[]);
    let st = tam.trang_thai();
    let ch = &st.cau_hinh;
    let ban_ghi = json!({
        "id": "xa-gia", "ten": "Nguồn giả", "tien_to": "gia",
        "base_url": "https://gia.invalid/v1"
    });
    luu_tu_xa(ch, ban_ghi.as_object().expect("đối tượng").clone(), Some("khoa-gia"), None)
        .expect("lưu module từ xa");
    let thu_muc = ch.data_dir.join("bi_mat");
    let tep = thu_muc.join("xa-gia.json");
    let chan = thu_muc.join("xa-gia.cu");
    let cuc_bo = thu_muc.join("cuc-bo-gia.json");
    std::fs::write(&cuc_bo, b"bi-mat-cuc-bo-gia").expect("tạo bí mật cục bộ");
    std::fs::create_dir(&chan).expect("chặn dọn bản cũ");

    assert!(xoa_tu_xa(&ch.data_dir, "xa-gia").is_err());
    assert!(doc_tu_xa_json(&ch.data_dir).expect("đọc danh sách").is_empty());
    assert!(tep.is_file());
    std::fs::remove_dir(&chan).expect("bỏ chặn");
    assert!(xoa_tu_xa(&ch.data_dir, "xa-gia").expect("xoá lại"));
    assert!(!tep.exists());
    assert!(!xoa_tu_xa(&ch.data_dir, "cuc-bo-gia").expect("không phải module từ xa"));
    assert_eq!(std::fs::read(cuc_bo).expect("bí mật còn nguyên"), b"bi-mat-cuc-bo-gia");
}

#[tokio::test]
async fn luu_tu_xa_loi_xoa_bi_mat_khong_doi_dia_chi() {
    use may_chu::kho_module::{doc_tu_xa_json, luu_tu_xa};

    let tam = Tam::tao(&[]);
    let st = tam.trang_thai();
    let ch = &st.cau_hinh;
    let mut ban_ghi = json!({
        "id": "xa-gia", "ten": "Nguồn giả", "tien_to": "gia",
        "base_url": "https://cu.invalid/v1"
    }).as_object().expect("đối tượng").clone();
    luu_tu_xa(ch, ban_ghi.clone(), Some("khoa-gia-cu"), None).expect("lưu lần đầu");
    let cu = doc_tu_xa_json(&ch.data_dir).expect("đọc lần đầu");
    let tep = ch.data_dir.join("bi_mat/xa-gia.json");
    let bm_cu = std::fs::read(&tep).expect("đọc bí mật cũ");

    // Khi ghi tu_xa.json thất bại (thư mục dữ liệu chỉ đọc), bí mật cũ phải được khôi phục.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let quyen_cu = std::fs::metadata(&ch.data_dir).expect("metadata").permissions();
        std::fs::set_permissions(&ch.data_dir, std::fs::Permissions::from_mode(0o500))
            .expect("đặt chỉ đọc");
        let kiem_tep = ch.data_dir.join(".kiem_ghi_tu_xa");
        let bi_chan = std::fs::write(&kiem_tep, b"").is_err();
        if !bi_chan {
            let _ = std::fs::remove_file(&kiem_tep);
        }
        let mut doi = ban_ghi.clone();
        doi.insert("base_url".to_string(), json!("https://moi.invalid/v1"));
        let kq = if bi_chan {
            Some(luu_tu_xa(ch, doi, Some("khoa-gia-moi"), None))
        } else {
            None
        };
        std::fs::set_permissions(&ch.data_dir, quyen_cu).expect("khôi phục quyền");
        if let Some(kq) = kq {
            assert!(kq.is_err(), "ghi tu_xa.json phải lỗi khi thư mục chỉ đọc");
            assert_eq!(doc_tu_xa_json(&ch.data_dir).expect("đọc lại"), cu);
            assert_eq!(std::fs::read(&tep).expect("đọc bí mật sau hoàn tác"), bm_cu);
        }
    }

    std::fs::remove_file(&tep).expect("bỏ tệp giả");
    std::fs::create_dir(&tep).expect("dựng lỗi tệp bí mật");
    ban_ghi.insert("base_url".to_string(), json!("https://moi.invalid/v1"));
    assert!(luu_tu_xa(ch, ban_ghi, None, None).is_err());
    assert_eq!(doc_tu_xa_json(&ch.data_dir).expect("đọc lại"), cu);
}

#[cfg(unix)]
#[tokio::test]
async fn doi_kieu_con_bi_mat_ghi_modules_hong_thi_khoi_phuc_ca_hai_truong() {
    use may_chu::kho_module::{CauHinhGhep, doc_modules_json_chat};
    use std::fs;
    use std::os::unix::fs::{MetadataExt, PermissionsExt};

    let tam = Tam::tao(&[]);
    let st = tam.trang_thai();
    let ch = &st.cau_hinh;
    let goc = &ch.data_dir;
    let mut ghep = CauHinhGhep::default();
    let dau = json!({"doi": "gia-cu", "giu": "gia-con"});
    ghep.ghep(dau.as_object().expect("cấu hình"), |_| "bi_mat").expect("ghép bí mật");
    ghep.luu(ch, "thu-gia").expect("lưu lần đầu");
    let tep = goc.join("bi_mat/thu-gia.json");
    let bm_cu = fs::read(&tep).expect("đọc bí mật cũ");
    let tep_cu = fs::File::open(&tep).expect("giữ tệp cũ");
    let cong_khai_cu = fs::read(goc.join("modules.json")).expect("đọc cấu hình cũ");
    let moi = json!({"doi": "công khai"});
    ghep.ghep(moi.as_object().expect("cấu hình"), |_| "chuoi").expect("đổi kiểu");

    let quyen_cu = fs::metadata(goc).expect("quyền cũ").permissions();
    fs::set_permissions(goc, fs::Permissions::from_mode(0o555)).expect("chặn ghi công khai");
    let thu = goc.join("thu-ghi");
    if fs::write(&thu, "").is_ok() {
        fs::set_permissions(goc, quyen_cu).expect("khôi phục quyền");
        fs::remove_file(thu).expect("dọn tệp thử");
        return;
    }
    let doc = doc_modules_json_chat(goc);
    let kq = ghep.luu(ch, "thu-gia");
    fs::set_permissions(goc, quyen_cu).expect("khôi phục quyền");

    doc.expect("modules.json vẫn đọc được");
    kq.expect_err("ghi modules.json phải hỏng");
    // Tệp cũ vẫn mở nên số inode khác chứng tỏ đã thay tệp bí mật.
    assert_ne!(
        fs::metadata(&tep).expect("tệp sau hoàn tác").ino(),
        tep_cu.metadata().expect("tệp trước khi lưu").ino()
    );
    assert_eq!(fs::read(&tep).expect("đọc lại bí mật"), bm_cu);
    assert_eq!(fs::read(goc.join("modules.json")).expect("đọc lại cấu hình"), cong_khai_cu);
}

#[tokio::test]
async fn luu_tu_xa_khong_con_tep_chinh_van_don_ban_du_phong() {
    use may_chu::kho_module::luu_tu_xa;

    let tam = Tam::tao(&[]);
    let st = tam.trang_thai();
    let ch = &st.cau_hinh;
    let ban_ghi = json!({"id": "xa-gia"}).as_object().expect("đối tượng").clone();
    luu_tu_xa(ch, ban_ghi.clone(), Some("khoa-gia"), None).expect("lưu lần đầu");
    let tep = ch.data_dir.join("bi_mat/xa-gia.json");
    let cu = ch.data_dir.join("bi_mat/xa-gia.cu");
    std::fs::rename(&tep, &cu).expect("dựng bản dự phòng sót");
    assert!(!tep.exists() && cu.is_file());

    luu_tu_xa(ch, ban_ghi, None, None).expect("lưu lại không có bí mật");
    assert!(!tep.exists());
    assert!(!cu.exists());
}

#[tokio::test]
async fn xoa_tu_xa_don_ca_ban_du_phong_con_sot() {
    use may_chu::kho_module::{luu_tu_xa, xoa_tu_xa};

    let tam = Tam::tao(&[]);
    let st = tam.trang_thai();
    let ch = &st.cau_hinh;
    let ban_ghi = json!({
        "id": "xa-gia", "ten": "Nguồn giả", "tien_to": "gia",
        "base_url": "https://gia.invalid/v1"
    }).as_object().expect("đối tượng").clone();
    luu_tu_xa(ch, ban_ghi, Some("khoa-gia"), None).expect("lưu");
    let tep = ch.data_dir.join("bi_mat/xa-gia.json");
    let cu = ch.data_dir.join("bi_mat/xa-gia.cu");
    std::fs::rename(&tep, &cu).expect("dựng lần lưu bị ngắt");
    assert!(xoa_tu_xa(&ch.data_dir, "xa-gia").expect("xoá"));
    assert!(!cu.exists());
    assert!(!xoa_tu_xa(&ch.data_dir, "xa-gia").expect("xoá lại"));
}

#[tokio::test]
async fn doc_model_bo_sung_bao_loi_tep_hong() {
    use may_chu::kho_module::doc_model_bo_sung;

    let tam = Tam::tao(&[]);
    let st = tam.trang_thai();
    let goc = &st.cau_hinh.data_dir;
    assert!(doc_model_bo_sung(goc, "thu-gia").expect("chưa có tệp").is_empty());
    let dir = goc.join("model_bo_sung");
    std::fs::create_dir_all(&dir).expect("tạo thư mục");
    let tep = dir.join("thu-gia.json");
    std::fs::write(&tep, b"{").expect("ghi JSON hỏng");
    assert!(doc_model_bo_sung(goc, "thu-gia").is_err());
    std::fs::write(&tep, br#"{"models":{}}"#).expect("ghi sai kiểu");
    assert!(doc_model_bo_sung(goc, "thu-gia").is_err());
    std::fs::write(&tep, br#"{"models":[{"id":"gia"}]}"#).expect("ghi danh sách");
    assert_eq!(doc_model_bo_sung(goc, "thu-gia").expect("đọc lại"), vec![json!({"id":"gia"})]);
}

#[cfg(unix)]
#[tokio::test]
async fn tim_tab_web_khong_duyet_tep_ben_trong_module() {
    use may_chu::kho_module::{dung_luong_dia, thu_muc_web};
    use std::fs::{self, File, FileTimes};
    use std::time::SystemTime;

    let tam = Tam::tao(&["telegram-bot"]);
    let st = tam.trang_thai();
    let ch = &st.cau_hinh;
    // Lấy manifest mẫu từ thư mục catalog thật của mục được chọn, không
    // giả định Tam::tao đặt modules_anh_dir.
    let (catalog, _) = may_chu::kho_module::quet_catalog(ch);
    let nguon = catalog.get("telegram-bot").expect("mục telegram-bot").thu_muc.clone();
    let dir = ch.data_dir.join("modules/thu-gia");
    let con = dir.join("du-lieu");
    fs::create_dir_all(&con).expect("tạo thư mục con");
    fs::copy(nguon.join("manifest.json"), dir.join("manifest.json"))
        .expect("chép manifest hợp lệ");
    let dat_moc = || {
        File::open(&con).expect("mở thư mục")
            .set_times(FileTimes::new().set_accessed(SystemTime::UNIX_EPOCH))
            .expect("đặt mốc đọc");
    };
    let lan_doc = || fs::metadata(&con).expect("metadata").accessed().expect("lần đọc");
    dat_moc();
    dung_luong_dia(&dir).expect("đo thử");
    if lan_doc() == SystemTime::UNIX_EPOCH {
        return;
    }
    dat_moc();
    assert!(thu_muc_web(ch, "khong-co-gia").is_none());
    assert_eq!(lan_doc(), SystemTime::UNIX_EPOCH);
}

#[test]
fn tu_xa_tu_choi_truy_van_chua_khoa() {
    use may_chu::kho_module::kiem_ban_ghi_tu_xa;

    let mut than = json!({
        "id": "xa-gia", "ten": "Nguồn giả", "tien_to": "gia",
        "base_url": "https://nguon.invalid/v1"
    });
    assert!(kiem_ban_ghi_tu_xa(than.as_object().expect("đối tượng"), None).is_ok());
    than["base_url"] = json!("https://nguon.invalid/v1?api_key=khoa-gia-rieng");
    let loi = kiem_ban_ghi_tu_xa(than.as_object().expect("đối tượng"), None)
        .expect_err("không nhận truy vấn");
    assert!(loi.contains("base_url") && !loi.contains("khoa-gia-rieng"));
}

#[tokio::test]
async fn xoa_lai_tu_xa_don_bi_mat_sot_nhung_giu_bi_mat_cuc_bo() {
    use may_chu::kho_module::{luu_tu_xa, xoa_tu_xa};

    let tam = Tam::tao(&[]);
    let st = tam.trang_thai();
    let ch = &st.cau_hinh;
    let goc = &ch.data_dir;
    tam.ghi("modules.json", &json!({"modules": [{"id": "cuc-bo-gia"}]}));
    tam.ghi("bi_mat/cuc-bo-gia.json", &json!({"token": "token-gia-cuc-bo"}));
    let cu = tam.doc("bi_mat/cuc-bo-gia.json");
    assert!(!cu.is_empty());
    // Dựng qua đúng luồng lưu để lượt xoá đầu tạo dấu sở hữu.
    luu_tu_xa(ch, json!({"id": "xa-gia"}).as_object().expect("đối tượng").clone(),
        Some("khoa-gia-xa"), None).expect("lưu module từ xa");
    // Chặn bước dọn tệp bí mật thật: thay tệp bằng thư mục không rỗng.
    let tep = goc.join("bi_mat/xa-gia.json");
    std::fs::remove_file(&tep).expect("gỡ tệp bí mật");
    std::fs::create_dir_all(tep.join("con")).expect("chặn xoá bí mật");
    assert!(xoa_tu_xa(goc, "xa-gia").is_err(), "lượt đầu phải hỏng ở bước dọn bí mật");
    assert!(!tam.doc("tu_xa.json").contains("xa-gia"), "bản ghi công khai đã mất");
    // Bỏ chặn, khôi phục phần bí mật còn sót rồi xoá lại cùng đường.
    std::fs::remove_dir_all(&tep).expect("bỏ chặn");
    tam.ghi("bi_mat/xa-gia.json", &json!({"api_key": "khoa-gia-xa"}));
    assert!(xoa_tu_xa(goc, "xa-gia").expect("dọn phần còn sót"));
    assert!(!tep.exists());
    assert!(!xoa_tu_xa(goc, "xa-gia").expect("xoá lần ba"));
    assert!(!xoa_tu_xa(goc, "cuc-bo-gia").expect("không xoá nhầm"));
    assert_eq!(tam.doc("bi_mat/cuc-bo-gia.json"), cu);
}

#[tokio::test]
async fn tab_web_theo_thu_muc_da_chon_trong_danh_muc() {
    use may_chu::kho_module::{quet_catalog, thu_muc_web};

    let tam = Tam::tao(&["telegram-bot"]);
    let st = tam.trang_thai();
    let ch = &st.cau_hinh;
    let (catalog, _) = quet_catalog(ch);
    let muc = catalog.get("telegram-bot").expect("module mẫu");
    let mut mf: Value = serde_json::from_slice(
        &std::fs::read(muc.thu_muc.join("manifest.json")).expect("đọc manifest"),
    ).expect("JSON");
    mf["tab_web"] = json!({"nhan": "Tab giả", "trang": "web/index.html"});
    let dir = ch.data_dir.join("modules/telegram-bot-main");
    std::fs::create_dir_all(dir.join("web")).expect("tạo thư mục web");
    std::fs::write(dir.join("manifest.json"), mf.to_string()).expect("ghi manifest");
    std::fs::write(dir.join("web/index.html"), "bản mới").expect("ghi trang");
    let (catalog, _) = quet_catalog(ch);
    assert_eq!(catalog["telegram-bot"].thu_muc, dir);
    let web = thu_muc_web(ch, "telegram-bot").expect("thư mục tab");
    assert_eq!(std::fs::read_to_string(web.join("index.html")).expect("mở tab"), "bản mới");
}

#[tokio::test]
async fn quet_module_bao_loi_nguon_khong_liet_ke_duoc() {
    use may_chu::kho_module::quet_catalog;

    let tam = Tam::tao(&[]);
    let st = tam.trang_thai();
    let ch = &st.cau_hinh;
    let dir = ch.data_dir.join("modules");
    if dir.is_dir() {
        std::fs::remove_dir(&dir).expect("bỏ thư mục rỗng");
    }
    let (_, truoc) = quet_catalog(ch);
    assert!(!truoc.iter().any(|e| e.thu_muc == "du_lieu"));
    std::fs::write(&dir, b"").expect("dựng nguồn không phải thư mục");
    let (_, sau) = quet_catalog(ch);
    assert!(sau.iter().any(|e| e.thu_muc == "du_lieu" && !e.ly_do.is_empty()));
}

#[tokio::test]
async fn model_bo_sung_hong_phai_bao_loi_va_khong_ghi_de() {
    use may_chu::kho_module::{doc_model_bo_sung_chat, kiem_va_luu_model_bo_sung};

    let tam = Tam::tao(&[]);
    let st = tam.trang_thai();
    let goc = &st.cau_hinh.data_dir;
    assert!(doc_model_bo_sung_chat(goc, "xa-gia").expect("chưa có tệp").is_empty());
    let than = json!({"models": [{"id": "model-gia"}]});
    kiem_va_luu_model_bo_sung(goc, "xa-gia", &than).expect("lưu model");
    assert_eq!(doc_model_bo_sung_chat(goc, "xa-gia").expect("đọc model")[0]["id"], "model-gia");
    let tep = goc.join("model_bo_sung/xa-gia.json");
    for hong in [r#"{"models":[{"id":"model-gia"}"#, r#"{"models":false}"#] {
        std::fs::write(&tep, hong).expect("dựng tệp hỏng");
        assert!(doc_model_bo_sung_chat(goc, "xa-gia").is_err());
        assert!(kiem_va_luu_model_bo_sung(goc, "xa-gia", &json!({"models": []})).is_err());
        assert_eq!(std::fs::read_to_string(&tep).expect("đọc lại"), hong);
    }
}

#[test]
fn tu_xa_chi_nhan_bat_dung_kieu_boolean() {
    use may_chu::kho_module::kiem_ban_ghi_tu_xa;

    let mut than = json!({
        "id": "xa-gia", "ten": "Nguồn giả", "tien_to": "gia",
        "base_url": "https://nguon.invalid/v1"
    });
    for bat in [json!(true), json!(false)] {
        than["bat"] = bat.clone();
        let (muc, _) = kiem_ban_ghi_tu_xa(than.as_object().expect("đối tượng"), None)
            .expect("nhận boolean");
        assert_eq!(muc["bat"], bat);
    }
    for sai in [json!("false"), json!(0), Value::Null] {
        than["bat"] = sai;
        assert!(kiem_ban_ghi_tu_xa(than.as_object().expect("đối tượng"), None).is_err());
    }
}

#[tokio::test]
async fn office_treo_khong_lam_mat_cong_cu_tai_lieu() {
    use std::sync::atomic::{AtomicUsize, Ordering};

    let so = Arc::new(AtomicUsize::new(0));
    let dem = so.clone();
    let app = Router::new()
        .route("/lenh", axum::routing::post(|| async { Json(json!({"ok": true, "dau_ra": ""})) }))
        .route("/suc-khoe", axum::routing::get(move || {
            let dem = dem.clone();
            async move {
                dem.fetch_add(1, Ordering::SeqCst);
                std::future::pending::<StatusCode>().await
            }
        }));
    let nghe = tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("cổng");
    let url = format!("http://{}", nghe.local_addr().expect("địa chỉ"));
    tokio::spawn(async move { axum::serve(nghe, app).await });
    let tam = Tam::tao(&["van-phong"]);
    let st = tam.trang_thai();
    let cai = json!({"cau_hinh": {"office_bat": "bat", "dich_vu_url": url, "khoa_dich_vu": "khoa-van-phong-gia-00000000000001"}});
    assert_eq!(qt(&st, "POST", "/api/modules/van-phong/cai", cai).await.0, 200);
    let truoc = so.load(Ordering::SeqCst);
    let (_, v) = qt(&st, "GET", "/api/thiet-bi/van_phong.tai_lieu", Value::Null).await;
    assert!(v.to_string().contains("\"gia_tri\":\"san_sang\""), "{v}");
    assert_eq!(so.load(Ordering::SeqCst), truoc);
    let (_, v) = tokio::time::timeout(std::time::Duration::from_millis(2900),
        qt(&st, "GET", "/api/thiet-bi", Value::Null)).await.expect("trong hạn của lõi");
    let ds = v["thuc_the"].as_array().or_else(|| v["thiet_bi"].as_array()).expect("danh sách");
    let trang = |ma: &str| ds.iter().find(|t| t["id"] == format!("van_phong.{ma}")).expect("công cụ")["trang_thai"].clone();
    assert_eq!(trang("tai_lieu")["hop_le"], true);
    for ma in ["office_doc", "office_ghi"] {
        let tt = trang(ma);
        assert_eq!(tt["hop_le"], false);
        assert_eq!(tt["mat_ket_noi"], true);
        assert_eq!(tt["gia_tri"], Value::Null);
    }
    assert_eq!(so.load(Ordering::SeqCst), truoc + 1);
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
    // Hai mục đọc và ghi automation không phải thiết bị của nhà, đi kèm 8 thiết bị thật.
    let rieng: Vec<&str> = ds.iter().filter_map(|x| x["id"].as_str()).filter(|id| id.contains("automation")).collect();
    assert_eq!((ds.len() - rieng.len(), rieng.len()), (8, 2), "{v}");
    let tb = |id: &str| ds.iter().find(|x| x["id"] == json!(format!("home_assistant.{id}"))).cloned().expect("có thiết bị");
    let cac_hd = |x: &Value| x["tinh_nang"].as_array().expect("mảng").iter().map(|t| t["hanh_dong"].as_str().unwrap_or("").to_string()).collect::<Vec<_>>();

    let tran = tb("light.tran");
    assert_eq!((&tran["ten"], &tran["khu"], &tran["trang_thai"]["gia_tri"]), (&json!("Đèn trần"), &json!("Phòng khách"), &json!("off")));
    assert_eq!(cac_hd(&tran), ["bat", "tat", "chinh_sang"]);
    assert_eq!(cac_hd(&tb("light.san")), ["bat", "tat"], "đèn chỉ bật/tắt không khai chỉnh sáng");
    assert_eq!(tb("climate.ngu")["tinh_nang"][0]["tham_so"]["properties"]["muc"]["maximum"], json!(30.0));
    assert!(cac_hd(&tb("lock.cua")).is_empty() && tb("lock.cua")["rui_ro_mac_dinh"] == "nguy_hiem");
    assert!(cac_hd(&tb("sensor.nhiet")).is_empty() && tb("sensor.nhiet")["rui_ro_mac_dinh"] == "doc");
    // Không biết sau công tắc là đèn hay bếp, nên công tắc nào cũng phải duyệt cho tới khi quản trị tự hạ.
    for id in ["switch.hong", "switch.cam_ghi_hinh"] {
        assert_eq!(tb(id)["rui_ro_mac_dinh"], "nguy_hiem", "{id}");
    }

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
    // Công tắc chờ duyệt cho tới khi quản trị hạ mức của riêng nó.
    assert_eq!(qt(&st, "POST", &lam("switch.hong"), json!({"hanh_dong": "bat"})).await.0, 409);
    assert_eq!(qt(&st, "PUT", "/api/thiet-bi/home_assistant.switch.hong/rui-ro", json!({"rui_ro": "ghi"})).await.0, 200);
    let (ma, v) = qt(&st, "POST", &lam("switch.hong"), json!({"hanh_dong": "bat"})).await;
    assert_eq!(ma, 502);
    assert!(v.to_string().contains("mất kết nối"), "{v}");
    assert!(gia.lan("/switch/turn_on").is_empty());
}

#[derive(Clone, Default)]
struct NhacPhienGia {
    goi: Arc<Mutex<Vec<(String, Value)>>>,
    vi_tri: Arc<Mutex<usize>>,
    phien: Arc<Mutex<Vec<Value>>>,
    hang: Arc<Mutex<Option<Vec<Value>>>>,
}

impl NhacPhienGia {
    fn phien(loa: &str, bai: &str) -> Value {
        let muc = json!({"source": "youtube", "id": bai, "title": "Bài thử"});
        // Dịch vụ thật: phát một bài lẻ hay phát hàng đợi chung đều để đúng một bài trong hàng của phiên.
        let hang = json!({"index": 0, "items": [muc.clone()]});
        json!({
            "session_id": loa, "state": "playing", "item": muc,
            "output_entity_ids": [format!("media_player.{loa}")],
            "queue": hang
        })
    }

    fn hang_doi(&self) -> Value {
        self.doi_hang(&Value::Null)
    }

    fn doi_hang(&self, than: &Value) -> Value {
        let mut i = self.vi_tri.lock().expect("khoá");
        let mut hang = self.hang.lock().expect("khoá");
        let ds = hang.get_or_insert_with(|| vec![
            json!({"uid": "mot", "source": "youtube", "id": "aaaaaaaaaaa", "title": "Bài một"}),
            json!({"uid": "hai", "source": "youtube", "id": "bbbbbbbbbbb", "title": "Bài hai"}),
        ]);
        let mut co_bai = true;
        match than["action"].as_str() {
            Some("next") if *i + 1 < ds.len() => *i += 1,
            Some("prev") if *i > 0 => *i -= 1,
            Some("next" | "prev") => co_bai = false,
            Some("add") => {
                for mut bai in than["items"].as_array().expect("các bài thêm").iter().cloned() {
                    bai["uid"] = json!(format!("them-{}", ds.len()));
                    ds.push(bai);
                }
            }
            Some("clear") => {
                ds.clear();
                *i = 0;
            }
            None => {}
            Some(viec) => panic!("Lệnh hàng đợi chưa dựng: {viec}"),
        }
        let bai = ds.get(*i);
        json!({"queue": {"current": bai.map(|b| &b["uid"]), "items": ds},
            "item": bai.filter(|_| co_bai)})
    }
}

async fn cai_nhac_thu(tam: &Tam, app: Router) -> AppState {
    let nghe = tokio::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0)).await.expect("mở cổng");
    let goc = format!("http://{}", nghe.local_addr().expect("cổng"));
    tokio::spawn(async move { axum::serve(nghe, app).await });
    let st = tam.trang_thai();
    let (ma, v) = qt(&st, "POST", "/api/modules/home-assistant/cai", cau_hinh_ha(&goc)).await;
    assert_eq!(ma, 200, "{v}");
    let ch = json!({"cau_hinh": {"dia_chi": goc, "khoa_dich_vu": "khoa-gia-chi-de-thu-aaaaaaaaaaaaaa"}});
    let (ma, v) = qt(&st, "POST", "/api/modules/youtube/cai", ch).await;
    assert_eq!(ma, 200, "{v}");
    assert_eq!(qt(&st, "GET", "/api/thiet-bi", Value::Null).await.0, 200);
    for id in ["home_assistant.media_player.ngu", "home_assistant.media_player.khach", "youtube.dieu_khien"] {
        let duong = format!("/api/thiet-bi/{id}/xac-nhan");
        assert_eq!(qt(&st, "POST", &duong, json!({})).await.0, 200, "{id}");
    }
    st
}

async fn lenh_nhac_thu(st: &AppState, viec: &str, ts: Value) -> (u16, Value) {
    qt(st, "POST", "/api/thiet-bi/youtube.dieu_khien/hanh-dong", json!({"hanh_dong": viec, "tham_so": ts})).await
}

#[tokio::test]
async fn phat_tiep_xet_dung_loa_tam_dung_trong_phien_nhieu_loa() {
    use axum::routing::{get, post};

    let g = NhacPhienGia::default();
    let mut p = NhacPhienGia::phien("chung", "aaaaaaaaaaa");
    p["output_entity_ids"] = json!(["media_player.khach", "media_player.ngu"]);
    g.phien.lock().expect("khoá").push(p);
    let loa = |ma: &str, tt: &str| json!({"entity_id": format!("media_player.{ma}"), "state": tt,
        "attributes": {"friendly_name": ma, "supported_features": 65535}});
    let khach = loa("khach", "playing");
    let ngu = loa("ngu", "paused");
    let ds = json!([khach, ngu]);
    let app = Router::new()
        .route("/api/states", get(move || {
            let ds = ds.clone();
            async move { Json(ds) }
        }))
        .route("/api/states/media_player.ngu", get(move || {
            let ngu = ngu.clone();
            async move { Json(ngu) }
        }))
        .route("/api/states/media_player.khach", get(move || {
            let khach = khach.clone();
            async move { Json(khach) }
        }))
        .route("/api/services/media_player/media_play", post(|State(g): State<NhacPhienGia>, Json(t): Json<Value>| async move {
            g.goi.lock().expect("khoá").push(("/api/services/media_player/media_play".into(), t));
            Json(json!([]))
        }))
        .fallback(nhac_hang_doi_tra_loi)
        .with_state(g.clone());
    let tam = Tam::tao(&["home-assistant", "youtube"]);
    let st = cai_nhac_thu(&tam, app).await;
    let phat = || g.goi.lock().expect("khoá").iter()
        .filter(|(d, _)| d.ends_with("/media_play")).map(|(_, t)| t["entity_id"].clone()).collect::<Vec<_>>();

    let (ma, v) = lenh_nhac_thu(&st, "phat", json!({"phien": "khac", "thiet_bi": ["media_player.ngu"]})).await;
    assert_eq!(ma, 502, "{v}");
    let (ma, v) = lenh_nhac_thu(&st, "phat", json!({"thiet_bi": ["media_player.khach"]})).await;
    assert_eq!(ma, 502, "{v}");
    assert!(phat().is_empty());

    let (ma, v) = lenh_nhac_thu(&st, "phat", json!({"phien": "chung",
        "thiet_bi": ["media_player.khach", "media_player.ngu"]})).await;
    assert_eq!(ma, 200, "{v}");
    assert_eq!(phat(), vec![json!("media_player.ngu")]);
}

#[tokio::test]
async fn dung_duoc_truoc_khi_tra_ten_bai_xong() {
    use axum::routing::{get, post};
    use std::time::Duration;
    use tokio::sync::Notify;
    use tokio::time::timeout;

    let g = NhacPhienGia::default();
    g.phien.lock().expect("khoá").push(NhacPhienGia::phien("ngu", "aaaaaaaaaaa"));
    let dang_tim = Arc::new(Notify::new());
    let nha = Arc::new(Notify::new());
    let bao = dang_tim.clone();
    let cho = nha.clone();
    let app = Router::new()
        .route("/api/integration/search", get(move || {
            let bao = bao.clone();
            let cho = cho.clone();
            async move {
                bao.notify_one();
                cho.notified().await;
                Json(json!({"success": true, "items": [{"id": "ccccccccccc", "title": "Bài thử"}]}))
            }
        }))
        .route("/api/services/tritue_youtube_player/stop_session", post(|State(g): State<NhacPhienGia>, Json(t): Json<Value>| async move {
            g.goi.lock().expect("khoá").push(("/api/services/tritue_youtube_player/stop_session".into(), t));
            Json(json!([]))
        }))
        .fallback(nhac_hang_doi_tra_loi)
        .with_state(g.clone());
    let tam = Tam::tao(&["home-assistant", "youtube"]);
    let st = cai_nhac_thu(&tam, app).await;
    let them = lenh_nhac_thu(&st, "them_vao_hang_doi", json!({"muc_tieu": "ccccccccccc"}));
    let dung = async {
        timeout(Duration::from_secs(5), dang_tim.notified()).await.expect("đã bắt đầu tra tên");
        let (ma, v) = timeout(Duration::from_secs(5), lenh_nhac_thu(&st, "dung", json!({"phien": "ngu"})))
            .await.expect("dừng không phải chờ tra tên");
        assert_eq!(ma, 200, "{v}");
        {
            let ds = g.goi.lock().expect("khoá");
            let lenh: Vec<_> = ds.iter().filter(|(d, _)| d.ends_with("/stop_session")).collect();
            assert_eq!(lenh.len(), 1);
            assert_eq!(lenh[0].1["session_id"], "ngu");
            assert!(!ds.iter().any(|(d, t)| d.ends_with("/queue") && t["action"] == "add"));
        }
        nha.notify_one();
    };
    let ((ma, v), ()) = tokio::join!(them, dung);
    assert_eq!(ma, 200, "{v}");
    let ds = g.goi.lock().expect("khoá");
    assert_eq!(ds.iter().filter(|(d, t)| d == "/api/tritue_youtube_player/queue" && t["action"] == "add").count(), 1);
}

async fn nhac_hang_doi_tra_loi(State(g): State<NhacPhienGia>, u: Uri, b: Bytes) -> Response {
    let duong = u.path();
    let than: Value = serde_json::from_slice(&b).unwrap_or(Value::Null);
    g.goi.lock().expect("khoá").push((duong.into(), than.clone()));
    if duong == "/api/tritue_youtube_player/queue" {
        return Json(g.doi_hang(&than)).into_response();
    }
    if duong == "/api/template" && than["template"].as_str().is_some_and(|s| s.contains("tritue_youtube_player")) {
        return Json(json!(["gia"])).into_response();
    }
    let loa = |ma: &str| json!({"entity_id": format!("media_player.{ma}"), "state": "playing",
        "attributes": {"friendly_name": ma, "supported_features": 16383}});
    match duong {
        "/api/" => Json(json!({"message": "API running."})).into_response(),
        "/api/template" => "[null, []]\n[null, []]\n[]\ntrue\n".into_response(),
        "/api/states" => Json(json!([loa("ngu"), loa("khach")])).into_response(),
        "/api/states/media_player.ngu" => Json(loa("ngu")).into_response(),
        "/api/states/media_player.khach" => Json(loa("khach")).into_response(),
        "/api/integration/health" => Json(json!({"success": true})).into_response(),
        "/api/integration/status" => {
            let ds = g.phien.lock().expect("khoá").clone();
            Json(json!({"success": true, "sessions": ds})).into_response()
        }
        d if d.starts_with("/api/services/") && d.ends_with("/queue") => {
            if than["action"] == "next" {
                *g.vi_tri.lock().expect("khoá") = 1;
            }
            Json(json!({"changed_states": [], "service_response": g.hang_doi()})).into_response()
        }
        d if d.starts_with("/api/services/") && d.ends_with("/skip") => {
            let mut ds = g.phien.lock().expect("khoá");
            if let Some(p) = ds.iter_mut().find(|p| p["session_id"] == than["session_id"]) {
                p["queue"]["index"] = json!(1);
                p["item"] = p["queue"]["items"][1].clone();
            }
            Json(json!([])).into_response()
        }
        d if d.starts_with("/api/services/") => Json(json!([])).into_response(),
        _ => StatusCode::NOT_FOUND.into_response(),
    }
}

#[tokio::test]
async fn playlist_rieng_phat_de_cung_phien_cung_bai_dau_khong_dich_hang_chung() {
    let g = NhacPhienGia::default();
    let p = NhacPhienGia::phien("ngu", "aaaaaaaaaaa");
    *g.phien.lock().expect("khoá") = vec![p.clone()];
    let tam = Tam::tao(&["home-assistant", "youtube"]);
    let app = Router::new().fallback(nhac_hang_doi_tra_loi).with_state(g.clone());
    let st = cai_nhac_thu(&tam, app).await;
    let (ma, v) = lenh_nhac_thu(&st, "phat_hang_doi", json!({"thiet_bi": ["media_player.ngu"]})).await;
    assert_eq!(ma, 200, "{v}");
    assert_eq!(*g.vi_tri.lock().expect("khoá"), 0);

    // Thẻ điện thoại phát playlist riêng, giữ mã phiên và bài đầu.
    let mut rieng = p;
    rieng["queue"]["items"].as_array_mut().expect("hàng riêng").push(
        json!({"source": "youtube", "id": "ccccccccccc", "title": "Bài riêng"}),
    );
    *g.phien.lock().expect("khoá") = vec![rieng];
    g.goi.lock().expect("khoá").clear();
    let (ma, v) = lenh_nhac_thu(&st, "bai_ke", json!({"phien": "ngu"})).await;
    assert_eq!(ma, 200, "{v}");
    assert_eq!(*g.vi_tri.lock().expect("khoá"), 0);
    let goi = g.goi.lock().expect("khoá");
    assert_eq!(goi.iter().filter(|(d, _)| d.ends_with("skip")).count(), 1, "{goi:?}");
    assert!(!goi.iter().any(|(d, t)| d.ends_with("play_queue") || t["action"] == "next"), "{goi:?}");
}

#[tokio::test]
async fn xoa_het_doi_luot_them_dang_tra_ten_bai() {
    use axum::routing::get;
    use std::time::Duration;
    use tokio::sync::Notify;

    let g = NhacPhienGia::default();
    let dang_tra = Arc::new(Notify::new());
    let tra_xong = Arc::new(Notify::new());
    let app = Router::new()
        .route("/api/integration/search", get({
            let dang_tra = dang_tra.clone();
            let tra_xong = tra_xong.clone();
            move || {
                let dang_tra = dang_tra.clone();
                let tra_xong = tra_xong.clone();
                async move {
                    dang_tra.notify_one();
                    tra_xong.notified().await;
                    Json(json!({"success": true, "items": [{"id": "aaaaaaaaaaa", "title": "Bài thử"}]}))
                }
            }
        }))
        .fallback(nhac_hang_doi_tra_loi)
        .with_state(g.clone());
    let tam = Tam::tao(&["home-assistant", "youtube"]);
    let st = cai_nhac_thu(&tam, app).await;
    let them = lenh_nhac_thu(&st, "them_vao_hang_doi", json!({"muc_tieu": "aaaaaaaaaaa"}));
    tokio::pin!(them);
    tokio::select! {
        _ = dang_tra.notified() => (),
        kq = &mut them => panic!("chưa tra tên bài: {kq:?}"),
    }
    let xoa = lenh_nhac_thu(&st, "xoa_het_hang_doi", json!({}));
    tokio::pin!(xoa);
    assert!(tokio::time::timeout(Duration::from_millis(300), &mut xoa).await.is_err(), "xoá vượt lượt thêm");
    tra_xong.notify_one();
    let (them, xoa) = tokio::join!(them, xoa);
    assert_eq!(them.0, 200, "{them:?}");
    assert_eq!(xoa.0, 200, "{xoa:?}");
    let goi = g.goi.lock().expect("khoá");
    let sua: Vec<_> = goi.iter().filter_map(|(_, t)| t["action"].as_str()).filter(|a| matches!(*a, "add" | "clear")).collect();
    assert_eq!(sua, ["add", "clear"]);
}

#[tokio::test]
async fn phat_tiep_chi_gui_lenh_den_loa_da_chon_trong_phien_hai_loa() {
    use axum::routing::{get, post};

    let g = NhacPhienGia::default();
    let mut p = NhacPhienGia::phien("khach", "aaaaaaaaaaa");
    p["output_entity_ids"] = json!(["media_player.khach", "media_player.ngu"]);
    *g.phien.lock().expect("khoá") = vec![p];
    let loa = |ma: &str| json!({"entity_id": ma, "state": "paused",
        "attributes": {"friendly_name": ma, "supported_features": 65535}});
    let khach = loa("media_player.khach");
    let ngu = loa("media_player.ngu");
    let ds = json!([khach, ngu]);
    let lenh = Arc::new(Mutex::new(Vec::new()));
    let nhan = lenh.clone();
    let app = Router::new()
        .route("/api/states", get(move || async move { Json(ds) }))
        .route("/api/states/media_player.khach", get(move || async move { Json(khach) }))
        .route("/api/states/media_player.ngu", get(move || async move { Json(ngu) }))
        .route("/api/services/media_player/media_play", post(move |Json(than): Json<Value>| {
            let nhan = nhan.clone();
            async move {
                nhan.lock().expect("khoá").push(than["entity_id"].clone());
                Json(json!([]))
            }
        }))
        .fallback(tra_nhac)
        .with_state(g);
    let tam = Tam::tao(&["home-assistant", "youtube"]);
    let st = cai_nhac_thu(&tam, app).await;
    let (ma, v) = lenh_nhac_thu(&st, "phat", json!({"thiet_bi": ["media_player.ngu"]})).await;
    assert_eq!(ma, 200, "{v}");
    assert_eq!(*lenh.lock().expect("khoá"), vec![json!("media_player.ngu")]);
}

#[tokio::test]
async fn phat_de_len_cung_loa_thi_bai_ke_theo_lenh_moi_nhat() {
    let g = NhacPhienGia::default();
    let phien = |bai: &str| *g.phien.lock().expect("khoá") = vec![NhacPhienGia::phien("ngu", bai)];
    let tam = Tam::tao(&["home-assistant", "youtube"]);
    let st = cai_nhac_thu(&tam, Router::new().fallback(tra_nhac).with_state(g.clone())).await;
    let ke = async || {
        *g.vi_tri.lock().expect("khoá") = 0;
        assert_eq!(lenh_nhac_thu(&st, "bai_ke", json!({"phien": "ngu"})).await.0, 200);
        *g.vi_tri.lock().expect("khoá") == 1
    };
    let loa = json!({"thiet_bi": ["media_player.ngu"]});
    // Cùng loa thì dịch vụ giữ nguyên mã phiên; bài phát riêng trùng bài hiện tại của hàng đợi chung.
    phien("aaaaaaaaaaa");
    let rieng = json!({"thiet_bi": ["media_player.ngu"], "muc_tieu": "aaaaaaaaaaa"});
    assert_eq!(lenh_nhac_thu(&st, "phat", rieng.clone()).await.0, 200);
    assert!(!ke().await, "phát riêng không được đẩy hàng đợi chung");
    assert_eq!(lenh_nhac_thu(&st, "phat_hang_doi", loa).await.0, 200);
    assert!(ke().await, "lệnh mới nhất là hàng đợi chung");
    // Thẻ trên điện thoại phát bài khác đè lên: bài không còn là bài hiện tại của hàng đợi chung.
    phien("ccccccccccc");
    assert!(!ke().await);
}

#[tokio::test]
async fn phat_tiep_khong_chon_phien_dang_phat_tren_loa_da_neu() {
    use axum::routing::get;

    let g = NhacPhienGia::default();
    *g.phien.lock().expect("khoá") = vec![
        NhacPhienGia::phien("khach", "aaaaaaaaaaa"),
        NhacPhienGia::phien("ngu", "bbbbbbbbbbb"),
    ];
    let app = Router::new()
        .route("/api/states", get(|| async {
            Json(json!([
                {"entity_id": "media_player.khach", "state": "playing",
                    "attributes": {"friendly_name": "khach", "supported_features": 65535}},
                {"entity_id": "media_player.ngu", "state": "paused",
                    "attributes": {"friendly_name": "ngu", "supported_features": 65535}}
            ]))
        }))
        .route("/api/states/media_player.khach", get(|| async {
            Json(json!({"entity_id": "media_player.khach", "state": "playing",
                "attributes": {"friendly_name": "khach", "supported_features": 65535}}))
        }))
        .fallback(tra_nhac)
        .with_state(g.clone());
    let tam = Tam::tao(&["home-assistant", "youtube"]);
    let st = cai_nhac_thu(&tam, app).await;
    g.goi.lock().expect("khoá").clear();
    let (ma, _) = lenh_nhac_thu(&st, "phat", json!({"thiet_bi": ["media_player.khach"]})).await;
    assert_ne!(ma, 200);
    assert!(!g.goi.lock().expect("khoá").iter().any(|(d, _)| d.ends_with("/media_play")));
    let ca_hai = json!({"thiet_bi": ["media_player.khach", "media_player.ngu"]});
    assert_eq!(lenh_nhac_thu(&st, "phat", ca_hai).await.0, 200);
    let goi = g.goi.lock().expect("khoá");
    let phat: Vec<_> = goi.iter().filter(|(d, _)| d.ends_with("/media_play")).collect();
    assert_eq!(phat.len(), 1);
    assert_eq!(phat[0].1["entity_id"], "media_player.ngu");
}

#[tokio::test]
async fn dang_tra_ten_bai_van_dung_duoc_phien() {
    use axum::routing::get;
    use tokio::sync::Notify;
    use tokio::time::{Duration, timeout};

    let g = NhacPhienGia::default();
    *g.phien.lock().expect("khoá") = vec![NhacPhienGia::phien("ngu", "aaaaaaaaaaa")];
    let da_tim = Arc::new(Notify::new());
    let nha = Arc::new(Notify::new());
    let (bao, cho) = (da_tim.clone(), nha.clone());
    let app = Router::new()
        .route("/api/integration/search", get(move || {
            let (bao, cho) = (bao.clone(), cho.clone());
            async move {
                bao.notify_one();
                cho.notified().await;
                Json(json!({"success": true, "items": [{"id": "bbbbbbbbbbb", "title": "Bài thử"}]}))
            }
        }))
        .fallback(tra_nhac)
        .with_state(g.clone());
    let tam = Tam::tao(&["home-assistant", "youtube"]);
    let st = cai_nhac_thu(&tam, app).await;
    let them = lenh_nhac_thu(&st, "them_vao_hang_doi", json!({"muc_tieu": "bbbbbbbbbbb"}));
    let dung = async {
        timeout(Duration::from_secs(5), da_tim.notified()).await.expect("đã hỏi tên bài");
        let kq = timeout(Duration::from_secs(3), lenh_nhac_thu(&st, "dung", json!({"phien": "ngu"}))).await;
        nha.notify_one();
        assert_eq!(kq.expect("dừng trước khi nhả tìm kiếm").0, 200);
        assert!(g.goi.lock().expect("khoá").iter().any(|(d, t)| d.ends_with("/stop_session") && t["session_id"] == "ngu"));
    };
    let (kq, ()) = tokio::join!(them, dung);
    assert_eq!(kq.0, 200);
    assert!(g.goi.lock().expect("khoá").iter().any(|(_, t)| t["action"] == "add" && t["items"][0]["title"] == "Bài thử"));
}

async fn tra_nhac(State(g): State<NhacPhienGia>, u: Uri, b: Bytes) -> Response {
    let d = u.path();
    let than: Value = serde_json::from_slice(&b).unwrap_or(Value::Null);
    g.goi.lock().expect("khoá").push((d.into(), than.clone()));
    let loa = |ten: &str| json!({
        "entity_id": format!("media_player.{ten}"), "state": "paused",
        "attributes": {"friendly_name": ten, "supported_features": 65535}
    });
    match d {
        "/api/integration/health" => Json(json!({"success": true})).into_response(),
        "/api/integration/status" => {
            Json(json!({"success": true, "sessions": *g.phien.lock().expect("khoá")})).into_response()
        }
        "/api/integration/playlists" => Json(json!({"success": true, "playlists": []})).into_response(),
        "/api/" => Json(json!({"message": "API running."})).into_response(),
        // Mẫu hỏi mã cấu hình của tích hợp «TriTue YouTube Player»: trả một mục đã cài.
        "/api/template" if than["template"].as_str().is_some_and(|t| t.contains("integration_entities('tritue_youtube_player')")) => {
            "[\"muc-gia\"]".into_response()
        }
        "/api/template" => "[\"Phòng ngủ\", [\"media_player.ngu\"]]\n[\"Phòng khách\", [\"media_player.khach\"]]\ntrue\n".into_response(),
        "/api/states" => Json(json!([loa("khach"), loa("ngu")])).into_response(),
        "/api/states/media_player.khach" => Json(loa("khach")).into_response(),
        "/api/states/media_player.ngu" => Json(loa("ngu")).into_response(),
        _ if d.contains("queue") || d.contains("hang_doi") => {
            if than["action"] == "next" {
                *g.vi_tri.lock().expect("khoá") = 1;
            }
            let mut v = g.hang_doi();
            v["success"] = json!(true);
            v["service_response"] = v.clone();
            Json(v).into_response()
        }
        _ if d.starts_with("/api/services/") => Json(json!([])).into_response(),
        _ => StatusCode::NOT_FOUND.into_response(),
    }
}

async fn nha_nhac(tam: &Tam) -> (AppState, NhacPhienGia) {
    let g = NhacPhienGia::default();
    let nghe = tokio::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0)).await.expect("mở cổng");
    let goc = format!("http://{}", nghe.local_addr().expect("cổng"));
    let app = Router::new().fallback(tra_nhac).with_state(g.clone());
    tokio::spawn(async move { axum::serve(nghe, app).await });
    let st = tam.trang_thai();
    let ch = json!({"cau_hinh": {"dia_chi": goc, "khoa_dich_vu": "khoa-gia-chi-de-thu-aaaaaaaaaaaaaa"}});
    for (ma, cau_hinh) in [("home-assistant", cau_hinh_ha(&goc)), ("youtube", ch)] {
        let (ma, v) = qt(&st, "POST", &format!("/api/modules/{ma}/cai"), cau_hinh).await;
        assert_eq!(ma, 200, "{v}");
    }
    assert_eq!(qt(&st, "GET", "/api/thiet-bi", Value::Null).await.0, 200);
    for id in ["home_assistant.media_player.ngu", "home_assistant.media_player.khach", "youtube.dieu_khien"] {
        let (ma, v) = qt(&st, "POST", &format!("/api/thiet-bi/{id}/xac-nhan"), json!({})).await;
        assert_eq!(ma, 200, "{v}");
    }
    (st, g)
}

const LENH_NHAC: &str = "/api/thiet-bi/youtube.dieu_khien/hanh-dong";

#[tokio::test]
async fn hang_doi_chung_sang_bai_ke_khi_phien_khong_co_uid() {
    let tam = Tam::tao(&["home-assistant", "youtube"]);
    let (st, g) = nha_nhac(&tam).await;
    *g.phien.lock().expect("khoá") = vec![NhacPhienGia::phien("khach", "aaaaaaaaaaa")];
    let phat = json!({"hanh_dong": "phat_hang_doi", "tham_so": {"thiet_bi": ["media_player.khach"]}});
    let (ma, v) = qt(&st, "POST", LENH_NHAC, phat).await;
    assert_eq!(ma, 200, "{v}");
    let ke = json!({"hanh_dong": "bai_ke", "tham_so": {"phien": "khach"}});
    let (ma, v) = qt(&st, "POST", LENH_NHAC, ke).await;
    assert_eq!(ma, 200, "{v}");
    assert_eq!(g.hang_doi()["queue"]["current"], "hai");
}

#[tokio::test]
async fn phat_rieng_trung_bai_khong_chuyen_hang_doi_chung() {
    let tam = Tam::tao(&["home-assistant", "youtube"]);
    let (st, g) = nha_nhac(&tam).await;
    *g.phien.lock().expect("khoá") = vec![
        NhacPhienGia::phien("ngu", "aaaaaaaaaaa"), NhacPhienGia::phien("khach", "aaaaaaaaaaa")
    ];
    let phat = json!({"hanh_dong": "phat", "tham_so": {
        "thiet_bi": ["media_player.ngu"], "muc_tieu": "aaaaaaaaaaa"
    }});
    let (ma, v) = qt(&st, "POST", LENH_NHAC, phat).await;
    assert_eq!(ma, 200, "{v}");
    g.goi.lock().expect("khoá").clear();
    let ke = json!({"hanh_dong": "bai_ke", "tham_so": {"phien": "ngu"}});
    let (ma, v) = qt(&st, "POST", LENH_NHAC, ke).await;
    assert_eq!(ma, 200, "{v}");
    assert_eq!(g.hang_doi()["queue"]["current"], "mot");
    assert!(g.goi.lock().expect("khoá").iter().any(|(d, t)| {
        d.starts_with("/api/services/") && t["session_id"] == "ngu"
    }), "phải chuyển bài trong phiên riêng");
}

#[tokio::test]
async fn phat_tiep_dung_loa_da_chon_du_phien_cu_hon() {
    let tam = Tam::tao(&["home-assistant", "youtube"]);
    let (st, g) = nha_nhac(&tam).await;
    *g.phien.lock().expect("khoá") = vec![
        NhacPhienGia::phien("khach", "aaaaaaaaaaa"), NhacPhienGia::phien("ngu", "bbbbbbbbbbb")
    ];
    let phat = json!({"hanh_dong": "phat", "tham_so": {"thiet_bi": ["media_player.ngu"]}});
    let (ma, v) = qt(&st, "POST", LENH_NHAC, phat).await;
    assert_eq!(ma, 200, "{v}");
    let goi = g.goi.lock().expect("khoá");
    let loa: Vec<_> = goi.iter().filter(|(d, _)| d.ends_with("/media_play")).map(|(_, t)| t["entity_id"].clone()).collect();
    assert_eq!(loa, vec![json!("media_player.ngu")]);
}

/// Chưa hỏi được công tắc nào thuộc camera thì công tắc nào cũng phải duyệt; đèn vẫn như thường.
#[tokio::test]
async fn home_assistant_chua_biet_may_an_ninh_thi_cong_tac_phai_duyet() {
    let (goc, gia) = may_gia().await;
    gia.khong_khu.store(true, std::sync::atomic::Ordering::SeqCst);
    let tam = Tam::tao(&["home-assistant"]);
    let st = tam.trang_thai();
    assert_eq!(qt(&st, "POST", "/api/modules/home-assistant/cai", cau_hinh_ha(&goc)).await.0, 200);
    for (id, muc) in [("switch.hong", "nguy_hiem"), ("switch.cam_ghi_hinh", "nguy_hiem"), ("light.tran", "ghi")] {
        let (_, v) = qt(&st, "GET", &format!("/api/thiet-bi/home_assistant.{id}"), Value::Null).await;
        assert!(v.to_string().contains(&format!("\"rui_ro_mac_dinh\":\"{muc}\"")), "{id}: {v}");
    }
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

#[tokio::test]
async fn khoa_khach_khong_xoa_duoc_playlist_chung() {
    let tam = Tam::tao(&["home-assistant", "youtube"]);
    let khoa = khoa_khach(&tam);
    let (st, g) = nha_nhac(&tam).await;
    let xoa = json!({"hanh_dong": "xoa_playlist", "tham_so": {"playlist_id": "thu"}});
    let da_xoa = || g.goi.lock().expect("khoá").iter()
        .filter(|(d, t)| d == "/api/integration/playlists" && t["action"] == "delete").count();
    let (ma, v) = goi(&st, "POST", LENH_NHAC, Some(&khoa), xoa.clone()).await;
    assert_eq!(ma, 403, "{v}");
    assert_eq!(da_xoa(), 0);
    let (ma, v) = qt(&st, "POST", LENH_NHAC, xoa).await;
    assert_eq!(ma, 200, "{v}");
    assert_eq!(da_xoa(), 1);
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

async fn cai_giao_vien(st: &AppState, cau_hinh: Value) -> (String, String) {
    let (ma, v) = qt(st, "POST", "/api/modules/tro-ly-giao-vien/cai", json!({"cau_hinh": cau_hinh})).await;
    assert_eq!(ma, 200, "{v}");
    let (_, v) = qt(st, "GET", "/api/thiet-bi", Value::Null).await;
    let ds = v["thuc_the"].as_array().or_else(|| v["thiet_bi"].as_array()).expect("thiết bị");
    let id = |duoi: &str| ds.iter().filter_map(|t| t["id"].as_str()).find(|id| id.ends_with(duoi)).expect("công cụ").to_string();
    let (kho, thu_vien) = (id(".kho_de"), id(".thu_vien"));
    for id in [&kho, &thu_vien] {
        assert_eq!(qt(st, "POST", &format!("/api/thiet-bi/{id}/xac-nhan"), json!({})).await.0, 200);
    }
    (format!("/api/thiet-bi/{kho}/hanh-dong"), format!("/api/thiet-bi/{thu_vien}/hanh-dong"))
}

#[tokio::test]
async fn giao_vien_tu_choi_ma_trung_khi_luu_va_cham() {
    fn tim_de(goc: &std::path::Path) -> Option<std::path::PathBuf> {
        for muc in std::fs::read_dir(goc).ok()?.flatten() {
            let tep = muc.path();
            if tep.ends_with("de/de-gia.json") {
                return Some(tep);
            }
            if tep.is_dir() && let Some(t) = tim_de(&tep) {
                return Some(t);
            }
        }
        None
    }

    let tam = Tam::tao(&["tro-ly-giao-vien"]);
    let st = tam.trang_thai();
    let (kho, thu_vien) = cai_giao_vien(&st, json!({})).await;
    let lam = async |duong: &str, viec: &str, ts: Value| qt(&st, "POST", duong, json!({"hanh_dong": viec, "tham_so": ts})).await;
    let mut de = json!({"cau_hoi": [
        {"id": "ma-rieng", "de_bai": "It ___ blue.", "dap_an": ["is"]},
        {"id": "q2", "de_bai": "They ___ blue.", "dap_an": ["are"]}
    ]});
    let luu = |de: &Value| json!({"quiz_id": "de-gia", "de": de});
    assert_eq!(lam(&kho, "luu_de", luu(&de)).await.0, 200);
    let tep = tim_de(&st.cau_hinh.data_dir).expect("đề đã lưu");
    de["cau_hoi"][1]["id"] = json!("MA-RIENG");
    let (ma, v) = lam(&kho, "luu_de", luu(&de)).await;
    assert!(ma >= 400 && v.to_string().contains("trùng"), "{v}");
    assert!(!v.to_string().to_ascii_lowercase().contains("ma-rieng"));
    // Dựng đề cũ có mã trùng, kể cả dạng bản Python.
    for cu in [de.clone(), json!({"questions": de["cau_hoi"]})] {
        std::fs::write(&tep, cu.to_string()).expect("ghi đề cũ");
        // Vẫn mở xem được để sửa mã, chỉ không chấm nhầm.
        assert_eq!(lam(&kho, "doc_de", json!({"quiz_id": "de-gia"})).await.0, 200);
        let (ma, v) = lam(&thu_vien, "cham_de", json!({"quiz_id": "de-gia", "answers": {"ma-rieng": "is", "q2": "are"}})).await;
        assert!(ma >= 400 && v.to_string().contains("trùng"), "{v}");
        assert!(!v.to_string().to_ascii_lowercase().contains("ma-rieng"));
    }
}

#[tokio::test]
async fn giao_vien_ra_de_ai_giu_dap_an_so_va_bo_mang_chi_co_khoang_trang() {
    let (goc, gia) = may_gia().await;
    let tam = Tam::tao(&["tro-ly-giao-vien", "grok-api"]);
    let st = tam.trang_thai();
    *gia.khoa_tot.lock().expect("khoá") = vec!["khoa-gia-1111"];
    let cai = json!({"cau_hinh": {"api_keys": ["khoa-gia-1111"], "base_url": goc}});
    assert_eq!(qt(&st, "POST", "/api/modules/grok-api/cai", cai).await.0, 200);
    let (_, thu_vien) = cai_giao_vien(&st, json!({"model_cham": "grok-api/grok-gia"})).await;
    *gia.de_ai.lock().expect("khoá") = Some(json!({"cau": [
        {"de": "2 + 2 bằng bao nhiêu?", "dap_an": [4]},
        {"de": "Câu thiếu đáp án", "dap_an": [" "]},
        {"de": "Giải thích cách cộng.", "dap_an": []}
    ]}));
    let yc = json!({"hanh_dong": "ra_de", "tham_so": {"lop": 3, "mon": "Môn thử", "so_cau": 3}});
    let (ma, v) = qt(&st, "POST", &thu_vien, yc).await;
    assert_eq!(ma, 200, "{v}");
    assert_eq!(v["de"]["nguon"], "ai", "{v}");
    let ds = v["de"]["cau_hoi"].as_array().expect("câu hỏi");
    assert_eq!(ds.len(), 2, "{v}");
    assert_eq!(ds[0]["dap_an"], json!(["4"]));
    assert_eq!(ds[0]["goi_y_dap_an"], "4");
    assert_eq!(ds[0]["tu_luan"], false);
    assert_eq!(ds[1]["de_bai"], "Giải thích cách cộng.");
    assert_eq!(ds[1]["tu_luan"], true);
}

#[tokio::test]
async fn danh_sach_model_bao_loi_kho_bo_sung_hong() {
    let (goc, gia) = may_gia().await;
    let tam = Tam::tao(&["grok-api"]);
    let st = tam.trang_thai();
    *gia.khoa_tot.lock().expect("khoá") = vec!["khoa-gia-1111"];
    let cai = json!({"cau_hinh": {"api_keys": ["khoa-gia-1111"], "base_url": goc}});
    assert_eq!(qt(&st, "POST", "/api/modules/grok-api/cai", cai).await.0, 200);

    let duong = "/api/modules/grok-api/model-bo-sung";
    let ds = json!({"models": [{"id": "model-gia"}]});
    assert_eq!(qt(&st, "PUT", duong, ds.clone()).await.0, 200);
    let (ma, v) = qt(&st, "GET", duong, Value::Null).await;
    assert_eq!(ma, 200, "{v}");
    assert_eq!(v["models"], ds["models"]);

    let tep = st.cau_hinh.data_dir.join("model_bo_sung/grok-api.json");
    let hong = br#"{"models":[{"id":"model-rieng-gia"}"#;
    std::fs::write(&tep, hong).expect("tạo tệp hỏng");
    for (pt, d, than) in [
        ("GET", "/api/modules/grok-api/model", Value::Null),
        ("GET", duong, Value::Null),
        ("PUT", duong, json!({"models": []})),
    ] {
        let (ma, v) = qt(&st, pt, d, than).await;
        assert_eq!(ma, 500, "{pt} {d}: {v}");
        assert!(v.to_string().contains("store_unreadable"), "{v}");
        assert!(!v.to_string().contains("model-rieng-gia"));
        assert_eq!(std::fs::read(&tep).expect("đọc lại tệp hỏng"), hong);
    }
}

#[tokio::test]
async fn model_bo_sung_hong_bao_loi_doc_va_khong_ghi_de() {
    let tam = Tam::tao(&["grok-api"]);
    let st = tam.trang_thai();
    let duong = "/api/modules/grok-api/model-bo-sung";
    let (ma, v) = qt(&st, "GET", duong, Value::Null).await;
    assert_eq!(ma, 200, "{v}");
    assert_eq!(v["models"], json!([]));

    let thu_muc = st.cau_hinh.data_dir.join("model_bo_sung");
    std::fs::create_dir_all(&thu_muc).expect("tạo thư mục model");
    let tep = thu_muc.join("grok-api.json");
    let hong = br#"{"models":[{"id":"model-gia"}"#;
    std::fs::write(&tep, hong).expect("tạo tệp hỏng");

    let (ma, v) = qt(&st, "GET", duong, Value::Null).await;
    assert!(ma >= 400, "{v}");
    assert!(!v.to_string().contains("model-gia"));
    let (ma, v) = qt(&st, "PUT", duong, json!({"models": []})).await;
    assert!(ma >= 400, "{v}");
    assert_eq!(std::fs::read(tep).expect("đọc lại tệp hỏng"), hong);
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

const KHOA_YT: &str = "khoa-youtube-phat-gia-khong-that";

/// Vừa là dịch vụ `youtube-phat` vừa là Home Assistant có tích hợp phát nhạc.
#[derive(Clone, Default)]
struct NhacGia {
    phien: Arc<Mutex<Vec<Value>>>,
    loa: Arc<Mutex<&'static str>>,
    hong: Arc<Mutex<bool>>,
    goi: Arc<Mutex<Vec<(String, Value)>>>,
    /// Hàng đợi chung, `null` là tích hợp bản cũ chưa có.
    hang_doi: Arc<Mutex<Value>>,
    dang_tron: Arc<Mutex<bool>>,
}

impl NhacGia {
    /// Các lệnh đã tới Home Assistant từ lần hỏi trước.
    fn lenh(&self) -> Vec<(String, Value)> {
        self.goi.lock().expect("khoá").drain(..).collect()
    }
}

fn phien_gia(loa: &Value, chi_so: usize) -> Value {
    let bai = |id: &str| json!({"source": "youtube", "id": id, "url": format!("https://www.youtube.com/watch?v={id}"), "title": format!("Bài {id}"), "duration": 200});
    json!({"session_id": "s1", "state": "playing", "position": 0, "duration": 200, "output_entity_ids": loa,
        "item": bai(["aaaaaaaaaaa", "bbbbbbbbbbb"][chi_so]), "queue": {"index": chi_so, "items": [bai("aaaaaaaaaaa"), bai("bbbbbbbbbbb")]}})
}

async fn nhac_tra_loi(State(g): State<NhacGia>, m: Method, uri: Uri, h: HeaderMap, b: Bytes) -> Response {
    let than: Value = serde_json::from_slice(&b).unwrap_or(Value::Null);
    let khoa = h.get("authorization").and_then(|a| a.to_str().ok()).unwrap_or("").to_string();
    if let Some(d) = uri.path().strip_prefix("/api/integration/") {
        if khoa != format!("Bearer {KHOA_YT}") {
            return (StatusCode::UNAUTHORIZED, Json(json!({"error": "unauthorized"}))).into_response();
        }
        let kho = json!([{"id": "p1", "name": "Ru ngủ", "items": [phien_gia(&json!([]), 1)["item"]]}]);
        return match (m.as_str(), d) {
            ("GET", "health") => Json(json!({"success": true, "status": "ok"})).into_response(),
            ("GET", "status") => Json(json!({"success": true, "sessions": *g.phien.lock().expect("khoá")})).into_response(),
            ("GET", "search") => Json(json!({"success": true, "items": [{"id": uri.query(), "title": "Bài"}], "total": 1})).into_response(),
            ("GET", "playlists") => Json(json!({"success": true, "playlists": kho})).into_response(),
            ("POST", "playlists") if than["action"] == "import" => (StatusCode::BAD_GATEWAY, Json(json!({"success": false, "error": "playlist_unavailable"}))).into_response(),
            ("POST", "playlists") => Json(json!({"success": true, "playlist": than, "added": than["items"].as_array().map_or(0, Vec::len)})).into_response(),
            _ => StatusCode::NOT_FOUND.into_response(),
        };
    }
    if khoa != format!("Bearer {TOKEN_HA}") {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    // Loa bếp khai như loa Cast lúc rảnh: nhận bài và chỉnh âm lượng. Chỉ loa phòng ngủ tạm dừng, phát tiếp, tua được.
    let loa = |ten: &str| json!({"entity_id": ten, "state": *g.loa.lock().expect("khoá"), "attributes": {
        "friendly_name": "Loa", "media_position": 42, "supported_features": if ten.ends_with("ngu") { 16384 | 512 | 4 | 2 | 1 } else { 512 | 4 }}});
    match uri.path() {
        "/api/" => Json(json!({"message": "API running."})).into_response(),
        "/api/template" if than.to_string().contains("tritue_youtube_player") => "[\"muc-1\"]".into_response(),
        "/api/template" => "".into_response(),
        "/api/tritue_youtube_player/queue" => {
            let mut q = g.hang_doi.lock().expect("khoá");
            if q.is_null() {
                return StatusCode::NOT_FOUND.into_response();
            }
            if m == Method::GET {
                return Json(json!({"queue": *q, "code": "abcdef012345"})).into_response();
            }
            g.goi.lock().expect("khoá").push(("hang_doi".into(), than.clone()));
            let bai = q["items"].as_array().expect("danh sách").clone();
            let o = |uid: &Value| bai.iter().position(|b| b["uid"] == *uid);
            let mut item = Value::Null;
            match than["action"].as_str().unwrap_or("") {
                "add" => {
                    let mut b = than["items"][0].clone();
                    b["uid"] = json!(format!("{:08x}", bai.len() + 1));
                    q["items"].as_array_mut().expect("danh sách").push(b);
                }
                "clear" => *q = json!({"items": [], "current": null}),
                viec @ ("select" | "remove") => match o(&than["uid"]) {
                    None => return (StatusCode::BAD_REQUEST, Json(json!({"error": "item_not_found"}))).into_response(),
                    Some(i) if viec == "remove" => drop(q["items"].as_array_mut().expect("danh sách").remove(i)),
                    Some(_) => q["current"] = than["uid"].clone(),
                },
                viec => {
                    let ke = o(&q["current"]).map_or(Some(0), |i| if viec == "next" { Some(i + 1) } else { i.checked_sub(1) });
                    if let Some(b) = ke.and_then(|i| bai.get(i)) {
                        q["current"] = b["uid"].clone();
                        item = b.clone();
                    }
                }
            }
            Json(json!({"queue": *q, "item": item, "code": "abcdef012345"})).into_response()
        }
        d if d == "/api/states" || d.starts_with("/api/states/") => {
            mot_hoac_ca(d, json!([loa("media_player.bep"), loa("media_player.ngu"), loa("light.tran")]))
        }
        d => {
            let Some(viec) = d.strip_prefix("/api/services/") else { return StatusCode::NOT_FOUND.into_response() };
            g.goi.lock().expect("khoá").push((viec.to_string(), than.clone()));
            if *g.hong.lock().expect("khoá") {
                return StatusCode::INTERNAL_SERVER_ERROR.into_response();
            }
            let mut ds = g.phien.lock().expect("khoá");
            match viec.rsplit('/').next().unwrap_or("") {
                "play_on_players" => *ds = vec![phien_gia(&than["entity_id"], 0)],
                "play_playlist" => {
                    *g.dang_tron.lock().expect("khoá") = than["shuffle"] == true;
                    *ds = vec![phien_gia(&than["entity_id"], 1)];
                }
                "play_queue" => {
                    let q = g.hang_doi.lock().expect("khoá");
                    let b = q["items"].as_array().and_then(|a| a.iter().find(|b| b["uid"] == q["current"]).or(a.first())).cloned();
                    let mut p = phien_gia(&than["entity_id"], 0);
                    let b = b.expect("hàng đợi có bài");
                    (p["item"], p["queue"]) = (b.clone(), json!({"index": 0, "items": [b]}));
                    *ds = vec![p];
                }
                // Thật: hết bài thì tích hợp báo lỗi, trừ khi đang trộn (thứ tự nằm ở tích hợp).
                "skip" if ds[0]["queue"]["index"] == 1 && !*g.dang_tron.lock().expect("khoá") => return StatusCode::INTERNAL_SERVER_ERROR.into_response(),
                "skip" => *ds = vec![phien_gia(&ds[0]["output_entity_ids"], 1)],
                "stop_session" => ds.clear(),
                "media_pause" => *g.loa.lock().expect("khoá") = "paused",
                _ => {}
            }
            Json(json!([])).into_response()
        }
    }
}

#[tokio::test]
async fn youtube_phat_ra_loa_that_va_khong_bao_xong_khi_loa_chua_keu() {
    let g = NhacGia { loa: Arc::new(Mutex::new("playing")), ..NhacGia::default() };
    let nghe = tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("mở cổng");
    let goc = format!("http://{}", nghe.local_addr().expect("cổng"));
    let app = Router::new().fallback(nhac_tra_loi).with_state(g.clone());
    tokio::spawn(async move { axum::serve(nghe, app).await });

    let tam = Tam::tao(&["youtube", "home-assistant"]);
    let khach = khoa_khach(&tam);
    let mut kho: Value = serde_json::from_str(&tam.doc("khoa_khach.json")).expect("JSON");
    kho["khoa"][0]["pham_vi"] = json!(["*", "thiet_bi:ghi"]);
    tam.ghi("khoa_khach.json", &kho);
    let st = tam.trang_thai();
    let cai = |url: &str, khoa: &str| json!({"cau_hinh": {"dia_chi": url, "khoa_dich_vu": khoa}});
    for (url, khoa) in [(goc.as_str(), ""), (goc.as_str(), "khoa-sai-nhung-du-dai-000000"), ("http://8.8.8.8:8713", KHOA_YT)] {
        let (ma, v) = qt(&st, "POST", "/api/modules/youtube/cai", cai(url, khoa)).await;
        assert!(ma == 400 && !v.to_string().contains("khoa-sai-nhung"), "{url} {khoa}: {ma} {v}");
    }
    assert_eq!(qt(&st, "POST", "/api/modules/youtube/cai", cai(&goc, KHOA_YT)).await.0, 200);
    assert!(!tam.doc("modules.json").contains(KHOA_YT), "khoá nằm ở kho bí mật");
    for id in ["youtube.xem", "youtube.dieu_khien"] {
        assert_eq!(qt(&st, "POST", &format!("/api/thiet-bi/{id}/xac-nhan"), json!({})).await.0, 200);
    }
    let duong = |muc: &str| format!("/api/thiet-bi/youtube.{muc}/hanh-dong");
    let lam = async |muc: &str, viec: &str, ts: Value| qt(&st, "POST", &duong(muc), json!({"hanh_dong": viec, "tham_so": ts})).await;
    let hai_loa = json!(["media_player.bep", "media_player.ngu"]);
    let bai = |loa: Value| json!({"muc_tieu": "aaaaaaaaaaa", "nguon": "youtube", "thiet_bi": loa, "tieu_de": "x", "thoi_luong": 3});

    // Chưa có Home Assistant thì tìm được, phát thì nói rõ thiếu gì.
    let (ma, v) = lam("xem", "tim", json!({"tu_khoa": "ru con & sáo", "nguon": "zing"})).await;
    assert_eq!((ma, &v["ket_qua"][0]["source"]), (200, &json!("zing")), "{v}");
    assert!(v["ket_qua"][0]["id"].as_str().is_some_and(|q| q.contains("%26") && q.contains("limit=10")), "{v}");
    let (ma, v) = lam("dieu_khien", "phat", bai(hai_loa.clone())).await;
    assert!(ma == 502 && v.to_string().contains("Home Assistant"), "{ma} {v}");

    assert_eq!(qt(&st, "POST", "/api/modules/home-assistant/cai", cau_hinh_ha(&goc)).await.0, 200);
    // Loa mới chưa được quản trị xác nhận, thứ không phải loa, loa không có thật, không chọn loa: không lệnh nào ra tới nhà.
    for loa in [hai_loa.clone(), json!(["light.tran"]), json!(["media_player.la"]), json!(["media_player.bep/../x"])] {
        assert_eq!(lam("dieu_khien", "phat", bai(loa.clone())).await.0, 502, "{loa}");
    }
    assert_eq!(lam("dieu_khien", "phat", json!({"muc_tieu": "aaaaaaaaaaa"})).await.0, 502);
    assert!(g.lenh().is_empty());
    for l in ["bep", "ngu"] {
        assert_eq!(qt(&st, "POST", &format!("/api/thiet-bi/home_assistant.media_player.{l}/xac-nhan"), json!({})).await.0, 200);
    }

    // Home Assistant hỏng thì không được báo đã phát.
    *g.hong.lock().expect("khoá") = true;
    assert_eq!(lam("dieu_khien", "phat", bai(hai_loa.clone())).await.0, 502);
    *g.hong.lock().expect("khoá") = false;
    g.lenh();
    let (ma, v) = lam("dieu_khien", "phat", bai(hai_loa.clone())).await;
    assert_eq!((ma, &v["phien"]["session_id"], &v["phien"]["position"]), (200, &json!("s1"), &json!(42.0)), "{v}");
    let play = "tritue_youtube_player/play_on_players";
    let than = json!({"entry_id": "muc-1", "source": "youtube", "target": "aaaaaaaaaaa", "entity_id": hai_loa, "join": false});
    assert_eq!(g.lenh(), [(play.to_string(), than)]);

    // Khoá khách có quyền ra lệnh thiết bị vẫn không sờ được tới loa, chỉ tìm bài.
    let nho = async |muc: &str, viec: &str, ts: Value, khoa: Option<&str>| goi(&st, "POST", &duong(muc), khoa, json!({"hanh_dong": viec, "tham_so": ts})).await.0;
    for (muc, viec, ts) in [("dieu_khien", "phat", bai(hai_loa.clone())), ("dieu_khien", "dung", json!({})), ("xem", "cac_phien", json!({}))] {
        assert_eq!(nho(muc, viec, ts.clone(), Some(&khach)).await, 403, "{viec}");
        assert_eq!(nho(muc, viec, ts, None).await, 401, "{viec}");
    }
    assert_eq!(nho("xem", "tim", json!({"tu_khoa": "x"}), Some(&khach)).await, 200);
    assert!(g.lenh().is_empty());

    // Bài kế có thì sang, hết hàng đợi thì nói hết chứ không gửi lệnh.
    let (ma, v) = lam("dieu_khien", "bai_ke", json!({"phien": "s1"})).await;
    assert_eq!((ma, &v["bai"]["id"]), (200, &json!("bbbbbbbbbbb")), "{v}");
    assert_eq!(g.lenh(), [("tritue_youtube_player/skip".to_string(), json!({"entry_id": "muc-1", "session_id": "s1", "step": 1}))]);
    let (ma, v) = lam("dieu_khien", "bai_ke", json!({})).await;
    assert!(ma == 502 && v.to_string().contains("hết hàng đợi"), "{v}");
    g.lenh();
    assert_eq!(lam("dieu_khien", "bai_ke", json!({"phien": "khac"})).await.0, 502);
    assert!(g.lenh().is_empty());

    // Đổi loa: loa mới vào phiên trước, loa cũ rời sau.
    g.phien.lock().expect("khoá")[0]["output_entity_ids"] = json!(["media_player.bep"]);
    assert_eq!(lam("dieu_khien", "doi_loa", json!({"thiet_bi": ["media_player.ngu"]})).await.0, 200);
    let l = g.lenh();
    assert_eq!((l[0].1["join"].clone(), l[0].1["session_id"].clone(), l[0].1["entity_id"].clone()), (json!(true), json!("s1"), json!(["media_player.ngu"])));
    assert_eq!(l[1], ("tritue_youtube_player/remove_players".to_string(), json!({"entry_id": "muc-1", "entity_id": ["media_player.bep"]})));

    // Tạm dừng là loa dừng thật, trang thấy đúng.
    assert_eq!(lam("dieu_khien", "tam_dung", json!({})).await.0, 200);
    assert_eq!(g.lenh(), [("media_player/media_pause".to_string(), json!({"entity_id": "media_player.ngu"}))]);
    let (_, v) = lam("xem", "trang_thai", json!({})).await;
    assert_eq!((&v["trang_thai"], &v["phien"]["state"]), (&json!("tam_dung"), &json!("paused")), "{v}");
    assert_eq!(lam("dieu_khien", "phat", json!({"phien": "s1"})).await.0, 200);
    assert_eq!(g.lenh()[0].0, "media_player/media_play");

    // Playlist: không chọn loa thì dùng loa đang phát.
    assert_eq!(lam("dieu_khien", "phat_playlist", json!({"playlist_id": "p1"})).await.0, 200);
    let l = g.lenh();
    assert_eq!((&l[0].1["playlist_id"], &l[0].1["entity_id"]), (&json!("p1"), &json!(["media_player.ngu"])));
    assert_eq!(lam("dieu_khien", "phat_playlist", json!({"playlist_id": "p1", "chi_so": 9})).await.0, 502);
    let (ma, v) = lam("dieu_khien", "them_vao_playlist", json!({"playlist_id": "p1", "muc_tieu": "https://youtu.be/bbbbbbbbbbb"})).await;
    assert_eq!((ma, &v["playlist"]["items"][0]["id"]), (200, &json!("bbbbbbbbbbb")), "{v}");
    let (ma, v) = lam("dieu_khien", "nhap_playlist", json!({"text": format!("TTPL1.{}", "a".repeat(20_000))})).await;
    assert!(ma == 502 && v.to_string().contains("riêng tư"), "{ma} {v}");

    assert_eq!(lam("dieu_khien", "dung", json!({})).await.0, 200);
    assert_eq!(g.lenh()[0], ("tritue_youtube_player/stop_session".to_string(), json!({"entry_id": "muc-1", "session_id": "s1"})));
    let (_, v) = lam("xem", "trang_thai", json!({})).await;
    assert_eq!((&v["trang_thai"], &v["phien"]), (&json!("dung"), &Value::Null));
}

/// Module YouTube nối vào nhà giả, hai loa đã được quản trị xác nhận.
async fn dung_nhac(g: &NhacGia, tam: &Tam) -> AppState {
    let nghe = tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("mở cổng");
    let goc = format!("http://{}", nghe.local_addr().expect("cổng"));
    let app = Router::new().fallback(nhac_tra_loi).with_state(g.clone());
    tokio::spawn(async move { axum::serve(nghe, app).await });
    let st = tam.trang_thai();
    let cai = json!({"cau_hinh": {"dia_chi": goc, "khoa_dich_vu": KHOA_YT}});
    assert_eq!(qt(&st, "POST", "/api/modules/youtube/cai", cai).await.0, 200);
    assert_eq!(qt(&st, "POST", "/api/modules/home-assistant/cai", cau_hinh_ha(&goc)).await.0, 200);
    for id in ["youtube.xem", "youtube.dieu_khien", "home_assistant.media_player.bep", "home_assistant.media_player.ngu"] {
        assert_eq!(qt(&st, "POST", &format!("/api/thiet-bi/{id}/xac-nhan"), json!({})).await.0, 200, "{id}");
    }
    st
}

#[tokio::test]
async fn youtube_tron_tua_am_luong_va_hang_doi_chung() {
    let g = NhacGia { loa: Arc::new(Mutex::new("playing")), ..NhacGia::default() };
    let tam = Tam::tao(&["youtube", "home-assistant"]);
    let khach = khoa_khach(&tam);
    let mut kho: Value = serde_json::from_str(&tam.doc("khoa_khach.json")).expect("JSON");
    kho["khoa"][0]["pham_vi"] = json!(["*", "thiet_bi:ghi"]);
    tam.ghi("khoa_khach.json", &kho);
    let st = dung_nhac(&g, &tam).await;
    let duong = |muc: &str| format!("/api/thiet-bi/youtube.{muc}/hanh-dong");
    let lam = async |muc: &str, viec: &str, ts: Value| qt(&st, "POST", &duong(muc), json!({"hanh_dong": viec, "tham_so": ts})).await;
    let dk = async |viec: &str, ts: Value| lam("dieu_khien", viec, ts).await;
    let (bep, ngu) = ("media_player.bep", "media_player.ngu");

    // Âm lượng và tiếng/hình đi kèm lệnh phát.
    let ts = json!({"muc_tieu": "aaaaaaaaaaa", "thiet_bi": [bep, ngu], "am_luong": 35, "che_do": "hinh"});
    assert_eq!(dk("phat", ts).await.0, 200);
    let l = g.lenh();
    assert_eq!((&l[0].1["volume_level"], &l[0].1["mode"]), (&json!(0.35), &json!("video")));
    for sai in [json!({"muc_tieu": "aaaaaaaaaaa", "am_luong": 101}), json!({"muc_tieu": "aaaaaaaaaaa", "che_do": "video"})] {
        assert_eq!(dk("phat", sai).await.0, 400);
    }

    // Chỉ loa tua được mới nhận lệnh tua; không loa nào tua được thì nói thẳng.
    assert_eq!(dk("tua", json!({"giay": 90})).await.0, 200);
    assert_eq!(g.lenh(), [("media_player/media_seek".to_string(), json!({"entity_id": ngu, "seek_position": 90}))]);
    assert_eq!(dk("am_luong", json!({"muc": 20})).await.0, 200);
    assert_eq!(g.lenh().iter().map(|(v, t)| (v.as_str(), t["volume_level"].clone())).collect::<Vec<_>>(), vec![("media_player/volume_set", json!(0.2)); 2]);
    g.phien.lock().expect("khoá")[0]["output_entity_ids"] = json!([bep]);
    let (ma, v) = dk("tua", json!({"giay": 5})).await;
    assert!(ma == 502 && v.to_string().contains("không nhận lệnh tua"), "{v}");
    assert!(g.lenh().is_empty());

    // Trộn: bài đang phát đứng cuối playlist nhưng vẫn còn bài kế.
    assert_eq!(dk("phat_playlist", json!({"playlist_id": "p1", "tron": true, "am_luong": 10})).await.0, 200);
    let than = json!({"entry_id": "muc-1", "playlist_code": "p1", "entity_id": [bep], "shuffle": true, "volume_level": 0.1});
    assert_eq!(g.lenh(), [("tritue_youtube_player/play_playlist".to_string(), than)]);
    assert_eq!(dk("bai_ke", json!({})).await.0, 200);
    *g.dang_tron.lock().expect("khoá") = false;

    assert_eq!(dk("chinh_lech_loa", json!({"loa": ngu, "mili_giay": -250})).await.0, 200);
    let than = json!({"entry_id": "muc-1", "entity_id": ngu, "adjust_ms": -250});
    assert_eq!(g.lenh().last(), Some(&("tritue_youtube_player/set_sync_adjust".to_string(), than)));
    assert_eq!(dk("chinh_lech_loa", json!({"loa": "light.tran", "mili_giay": 5})).await.0, 502);

    // Tích hợp bản cũ chưa có hàng đợi chung.
    let (ma, v) = lam("xem", "hang_doi_chung", json!({})).await;
    assert!(ma == 502 && v.to_string().contains("bản cũ"), "{v}");
    *g.hang_doi.lock().expect("khoá") = json!({"items": [], "current": null});
    assert!(dk("phat_hang_doi", json!({"thiet_bi": [bep]})).await.1.to_string().contains("trống"));
    let bai = json!({"muc_tieu": "https://youtu.be/ccccccccccc", "tieu_de": "Bài C", "thoi_luong": 61});
    let (ma, v) = dk("them_vao_hang_doi", bai).await;
    assert_eq!((ma, &v["hang_doi"]["items"][0]["id"], &v["hang_doi"]["items"][0]["duration"]), (200, &json!("ccccccccccc"), &json!(61)), "{v}");
    let zing = "https://zingmp3.vn/bai-hat/Ru-Con/ZW6ABCDE.html";
    assert_eq!(dk("them_vao_hang_doi", json!({"muc_tieu": zing, "nguon": "zing"})).await.0, 502, "Zing thiếu tên bài");
    let (ma, v) = dk("them_vao_hang_doi", json!({"muc_tieu": zing, "nguon": "zing", "tieu_de": "Ru con"})).await;
    assert_eq!((ma, &v["hang_doi"]["items"][1]["id"]), (200, &json!("ZW6ABCDE")), "{v}");
    // Không kèm tên thì tên do dịch vụ tra.
    let (ma, v) = dk("them_vao_hang_doi", json!({"muc_tieu": "ddddddddddd"})).await;
    assert_eq!((ma, &v["hang_doi"]["items"][2]["title"], &v["hang_doi"]["items"][2]["source"]), (200, &json!("Bài"), &json!("youtube")), "{v}");
    g.lenh();

    // Phát từ bài chọn, rồi bài kế / bài trước đi theo hàng đợi chung chứ không theo phiên.
    let (ma, v) = dk("phat_hang_doi", json!({"ma_bai": "00000002", "thiet_bi": [bep], "tron": false})).await;
    assert_eq!((ma, &v["bai"]["title"]), (200, &json!("Ru con")), "{v}");
    let l = g.lenh();
    assert_eq!(l[0].1, json!({"action": "select", "uid": "00000002", "order": "sequential", "reset_played": true}));
    assert_eq!(l[1], ("tritue_youtube_player/play_queue".to_string(), json!({"entry_id": "muc-1", "entity_id": [bep]})));
    assert_eq!(dk("bai_ke", json!({})).await.1["bai"]["uid"], "00000003");
    let (ma, v) = dk("bai_ke", json!({})).await;
    assert!(ma == 502 && v.to_string().contains("hết hàng đợi"), "{v}");
    assert_eq!(dk("bai_truoc", json!({})).await.1["bai"]["uid"], "00000002");
    assert!(g.lenh().iter().all(|(v, _)| !v.ends_with("/skip")));

    assert_eq!(dk("bo_khoi_hang_doi", json!({"ma_bai": "00000009"})).await.0, 502);
    let (ma, v) = dk("bo_khoi_hang_doi", json!({"ma_bai": "00000001"})).await;
    assert_eq!((ma, v["hang_doi"]["items"].as_array().map(Vec::len)), (200, Some(2)), "{v}");

    // Khoá khách không xem, không sửa được hàng đợi của nhà.
    g.lenh();
    for (muc, viec, ts) in [("xem", "hang_doi_chung", json!({})), ("dieu_khien", "xoa_het_hang_doi", json!({})),
        ("dieu_khien", "them_vao_hang_doi", json!({"muc_tieu": "ccccccccccc"})), ("dieu_khien", "phat_hang_doi", json!({})),
        ("dieu_khien", "tua", json!({"giay": 1})), ("dieu_khien", "am_luong", json!({"muc": 100})),
        ("dieu_khien", "chinh_lech_loa", json!({"loa": ngu, "mili_giay": 1}))] {
        for (khoa, mong) in [(Some(khach.as_str()), 403), (None, 401)] {
            let ma = goi(&st, "POST", &duong(muc), khoa, json!({"hanh_dong": viec, "tham_so": ts})).await.0;
            assert_eq!(ma, mong, "{viec}");
        }
    }
    assert!(g.lenh().is_empty());
    assert_eq!(dk("xoa_het_hang_doi", json!({})).await.1["hang_doi"]["items"], json!([]));
}
