#![forbid(unsafe_code)]
//! Module home-assistant với một Home Assistant GIẢ trên 127.0.0.1: đọc lại ngay sau lệnh, các miền và tham số lấy từ thuộc tính thật
//! của thực thể, và khớp câu nói với thiết bị.

mod chung_module;

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use axum::body::Bytes;
use axum::extract::State;
use axum::http::{Method, StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use chung_module::{Tam, goi, khoa_khach, qt};
use futures_util::{SinkExt, StreamExt};
use may_chu::AppState;
use may_chu::module_rust::khop_cau::khop_cau;
use serde_json::{Map, Value, json};
use tokio_tungstenite::WebSocketStream;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::handshake::derive_accept_key;
use tokio_tungstenite::tungstenite::protocol::Role;

#[derive(Default)]
struct Trong {
    thuc_the: Vec<Value>,
    /// Trạng thái sẽ đổi vào lúc này: (mã, trạng thái mới, lúc).
    se_doi: Option<(String, Value, Instant)>,
    /// Lệnh gửi tới, và đường GET đã hỏi.
    lenh: Vec<(String, Value)>,
    hoi: Vec<String>,
    lenh_loi: bool,
    /// Thực thể lộ diện; `None` là bản Home Assistant không cho hỏi.
    lo: Option<Vec<String>>,
    /// Sổ đăng ký thực thể; `None` là không trả lời lệnh thứ hai.
    so_dk: Option<Vec<Value>>,
    /// Không trả lời câu hỏi khu vực và máy an ninh.
    mat_khu: bool,
    /// Câu trả `/api/template` đặt riêng từng bài; `None` là mẫu mặc định.
    khu: Option<String>,
    tu_choi_automation: bool,
    mat_xac_nhan_automation: bool,
    ma_vua_ghi: Option<String>,
    automation: std::collections::BTreeMap<String, Value>,
}

/// Home Assistant giả: nhận lệnh thì trả lời ngay, thiết bị đổi trạng thái muộn hơn `tre`.
#[derive(Clone)]
struct Gia(Arc<Mutex<Trong>>, Duration);

impl Gia {
    fn so_lan(&self, duong: &str) -> usize {
        self.0.lock().expect("khoá").hoi.iter().filter(|d| *d == duong).count()
    }

    fn lenh(&self) -> Vec<(String, Value)> {
        std::mem::take(&mut self.0.lock().expect("khoá").lenh)
    }
}

async fn tra_loi(State(g): State<Gia>, m: Method, uri: Uri, b: Bytes) -> Response {
    let mut t = g.0.lock().expect("khoá");
    if let Some((id, moi, _)) = t.se_doi.take_if(|d| Instant::now() >= d.2) {
        let e = t.thuc_the.iter_mut().find(|e| e["entity_id"] == id.as_str()).expect("có thực thể");
        e["state"] = moi;
        e["last_updated"] = json!("2026-01-01T00:00:09+00:00");
    }
    let duong = uri.path().to_string();
    if m == Method::GET {
        t.hoi.push(duong.clone());
        if let Some(id) = duong.strip_prefix("/api/config/automation/config/") {
            return t.automation.get(id).map_or_else(|| StatusCode::NOT_FOUND.into_response(), |v| Json(v.clone()).into_response());
        }
        return match duong.strip_prefix("/api/states") {
            Some("") => Json(json!(t.thuc_the)).into_response(),
            Some(id) => match t.thuc_the.iter().find(|e| Some(id) == e["entity_id"].as_str().map(|i| format!("/{i}")).as_deref()) {
                Some(e) => Json(e.clone()).into_response(),
                None => StatusCode::NOT_FOUND.into_response(),
            },
            None => Json(json!({"message": "API running."})).into_response(),
        };
    }
    if duong == "/api/template" {
        if t.mat_khu {
            return StatusCode::BAD_GATEWAY.into_response();
        }
        if let Some(khu) = &t.khu {
            return khu.clone().into_response();
        }
        // Bình nóng lạnh, công tắc «eco» và ô số của nó nằm chung một máy.
        return "[\"Phòng khách\", [\"light.tran\", \"fan.quat\"]]\n[\"water_heater.binh\", \"switch.eco\", \"number.binh_tran\", \"light.binh\"]\n{\"an\": [\"switch.den_bi_boc\"]}\ntrue\n".into_response();
    }
    let mut than: Value = serde_json::from_slice(&b).unwrap_or(Value::Null);
    if let Some(id) = duong.strip_prefix("/api/config/automation/config/") {
        if m == Method::DELETE {
            t.automation.remove(id);
            return Json(json!({"result": "ok"})).into_response();
        }
        t.ma_vua_ghi = Some(id.into());
        if t.tu_choi_automation {
            return StatusCode::BAD_REQUEST.into_response();
        }
        than["id"] = json!(id);
        t.automation.insert(id.into(), than);
        if t.mat_xac_nhan_automation {
            return StatusCode::GATEWAY_TIMEOUT.into_response();
        }
        return Json(json!({"result": "ok"})).into_response();
    }
    if duong.ends_with("/turn_on") {
        let id = than["entity_id"].as_str().unwrap_or("").to_string();
        t.se_doi = Some((id, json!("on"), Instant::now() + g.1));
    }
    if duong == "/api/services/fan/oscillate" {
        let e = t.thuc_the.iter_mut().find(|e| e["entity_id"] == than["entity_id"]).expect("có quạt");
        e["attributes"]["oscillating"] = than["oscillating"].clone();
    }
    t.lenh.push((duong.trim_start_matches("/api/services/").to_string(), than));
    if t.lenh_loi { StatusCode::GATEWAY_TIMEOUT.into_response() } else { Json(json!([])).into_response() }
}

fn tb(id: &str, ten: &str, trang_thai: &str, thuoc_tinh: Value) -> Value {
    let mut a = json!({"friendly_name": ten});
    a.as_object_mut().expect("bảng").extend(thuoc_tinh.as_object().expect("bảng").clone());
    json!({"entity_id": id, "state": trang_thai, "last_updated": "2026-01-01T00:00:00+00:00", "attributes": a})
}

/// Kênh WebSocket của Home Assistant: hỏi token trước, rồi mới trả lời lệnh.
async fn ws_gia(State(g): State<Gia>, mut req: axum::extract::Request) -> Response {
    let (lo, so_dk) = {
        let t = g.0.lock().expect("khoá");
        let Some(lo) = t.lo.clone() else { return StatusCode::NOT_FOUND.into_response() };
        (lo, t.so_dk.clone())
    };
    let nhan = derive_accept_key(req.headers()["sec-websocket-key"].as_bytes());
    let len = hyper::upgrade::on(&mut req);
    tokio::spawn(async move {
        let day = hyper_util::rt::TokioIo::new(len.await.expect("nâng cấp"));
        let mut ws = WebSocketStream::from_raw_socket(day, Role::Server, None).await;
        let doc = |t: Option<Result<Message, _>>| serde_json::from_str::<Value>(t.expect("còn nối").expect("khung").to_text().expect("chữ")).expect("JSON");
        let gui = |v: Value| Message::text(v.to_string());
        ws.send(gui(json!({"type": "auth_required", "ha_version": "2026.12"}))).await.expect("gửi");
        let xt = doc(ws.next().await);
        assert_eq!(xt, json!({"type": "auth", "access_token": "token-ha-gia-khong-that"}));
        ws.send(gui(json!({"type": "auth_ok"}))).await.expect("gửi");
        let hoi = doc(ws.next().await);
        assert_eq!(hoi["type"], "homeassistant/expose_entity/list");
        let mut ds: serde_json::Map<String, Value> = lo.into_iter().map(|e| (e, json!({"conversation": true}))).collect();
        ds.insert("light.chi_alexa".into(), json!({"cloud.alexa": true, "conversation": false}));
        ws.send(gui(json!({"id": hoi["id"], "type": "result", "success": true, "result": {"exposed_entities": ds}}))).await.expect("gửi");
        if let Some(so_dk) = so_dk {
            let hoi2 = doc(ws.next().await);
            assert_eq!(hoi2["type"], "config/entity_registry/list");
            ws.send(gui(json!({"id": hoi2["id"], "type": "result", "success": true, "result": so_dk}))).await.expect("gửi sổ");
        }
    });
    let dau = [("connection", "Upgrade".to_string()), ("upgrade", "websocket".into()), ("sec-websocket-accept", nhan)];
    (StatusCode::SWITCHING_PROTOCOLS, dau).into_response()
}

async fn may_gia(thuc_the: Vec<Value>, tre: Duration) -> (String, Gia) {
    let g = Gia(Arc::new(Mutex::new(Trong { thuc_the, ..Trong::default() })), tre);
    let nghe = tokio::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0)).await.expect("mở cổng");
    let dia_chi = format!("http://{}", nghe.local_addr().expect("cổng"));
    let app = Router::new().route("/api/websocket", get(ws_gia)).fallback(tra_loi).with_state(g.clone());
    tokio::spawn(async move { axum::serve(nghe, app).await });
    (dia_chi, g)
}

const MOI_NHOM: &str = "light,switch,fan,climate,cover,button,number,select,text,water_heater";

async fn cai(tam: &Tam, goc: &str, nhom: &str) -> AppState {
    let st = tam.trang_thai();
    let ch = json!({"cau_hinh": {"dia_chi": goc, "token": "token-ha-gia-khong-that", "nhom_duoc_dieu_khien": nhom}});
    let (ma, v) = qt(&st, "POST", "/api/modules/home-assistant/cai", ch).await;
    assert_eq!(ma, 200, "{v}");
    st
}

fn duong(id: &str, duoi: &str) -> String {
    format!("/api/thiet-bi/home_assistant.{id}{duoi}")
}

async fn xac_nhan(st: &AppState, id: &str) {
    assert_eq!(qt(st, "POST", &duong(id, "/xac-nhan"), json!({})).await.0, 200, "{id}");
}

async fn lam(st: &AppState, id: &str, viec: &str, ts: Value) -> (u16, Value) {
    qt(st, "POST", &duong(id, "/hanh-dong"), json!({"hanh_dong": viec, "tham_so": ts, "xac_nhan": true})).await
}

async fn xem(st: &AppState, id: &str) -> Value {
    let (ma, v) = qt(st, "GET", &duong(id, ""), Value::Null).await;
    assert_eq!(ma, 200, "{v}");
    if v["thuc_the"].is_object() { v["thuc_the"].clone() } else { v }
}

async fn gia_tri(st: &AppState, id: &str) -> String {
    xem(st, id).await["trang_thai"]["gia_tri"].as_str().expect("giá trị").to_string()
}

/// Lỗi thật 28/12: Home Assistant bọc công tắc thành «đèn» rồi ẩn công tắc; w2a vẫn kê cả hai nên câu «bật đèn ban công» bị hỏi lại mãi.
#[tokio::test]
async fn muc_ha_danh_dau_an_thi_khong_ke_ra() {
    let (goc, _gia) = may_gia(
        vec![
            tb("light.den", "Đèn ban công", "off", json!({})),
            tb("switch.den_bi_boc", "Đèn ban công", "off", json!({})),
            tb("switch.quat_hut", "Quạt hút", "off", json!({})),
        ],
        Duration::ZERO,
    )
    .await;
    let tam = Tam::tao(&["home-assistant"]);
    let st = cai(&tam, &goc, MOI_NHOM).await;
    let (_, v) = qt(&st, "GET", "/api/thiet-bi", Value::Null).await;
    let ds: Vec<&str> = v["thuc_the"].as_array().expect("danh sách").iter().filter_map(|x| x["id"].as_str()).collect();
    assert!(ds.contains(&"home_assistant.light.den") && ds.contains(&"home_assistant.switch.quat_hut"), "{ds:?}");
    assert!(!ds.contains(&"home_assistant.switch.den_bi_boc"), "{ds:?}");
}

#[tokio::test]
async fn cung_may_nguoi_thang_camera_va_chua_ro_thi_dong() {
    let nha = || {
        vec![
            tb("sensor.pin", "Pin", "80", json!({})),
            tb("binary_sensor.cua", "Cửa", "off", json!({})),
            tb("switch.ghi", "Ghi hình", "off", json!({})),
            tb("light.den", "Đèn", "off", json!({})),
        ]
    };
    let (goc, gia) = may_gia(nha(), Duration::ZERO).await;
    gia.0.lock().expect("khoá").khu =
        Some("{\"nguoi\": [\"sensor.pin\"]}\n{\"cam\": [\"sensor.pin\", \"switch.ghi\"]}\ntrue\n".into());
    let tam = Tam::tao(&["home-assistant"]);
    let st = cai(&tam, &goc, "light,switch,sensor,binary_sensor").await;
    // Chung máy với cả điện thoại lẫn camera: người thắng.
    assert_eq!(xem(&st, "sensor.pin").await["cung_may"], "nguoi");
    assert_eq!(xem(&st, "switch.ghi").await["cung_may"], "camera");
    assert!(xem(&st, "binary_sensor.cua").await.get("cung_may").is_none());
    assert!(xem(&st, "light.den").await.get("cung_may").is_none());
    // `/api/template` lỗi, chưa đọc được lần nào: sensor/binary_sensor/switch đóng thành người, đèn không mang trường.
    let (goc, gia) = may_gia(nha(), Duration::ZERO).await;
    gia.0.lock().expect("khoá").mat_khu = true;
    let tam = Tam::tao(&["home-assistant"]);
    let st = cai(&tam, &goc, "light,switch,sensor,binary_sensor").await;
    assert_eq!(xem(&st, "sensor.pin").await["cung_may"], "nguoi");
    assert_eq!(xem(&st, "binary_sensor.cua").await["cung_may"], "nguoi");
    assert_eq!(xem(&st, "switch.ghi").await["cung_may"], "nguoi");
    assert!(xem(&st, "light.den").await.get("cung_may").is_none());
}

#[tokio::test]
async fn bang_quyen_module_trong_bang_khong_co_o_rieng_module_moi_thi_co() {
    let (goc, _gia) = may_gia(vec![tb("light.den", "Đèn", "off", json!({}))], Duration::ZERO).await;
    let tam = Tam::tao(&["home-assistant"]);
    let st = cai(&tam, &goc, MOI_NHOM).await;
    let ma_tab = |v: &Value| -> Vec<String> {
        v["tab"].as_array().expect("bảng tab").iter().filter_map(|t| t["ma"].as_str().map(str::to_string)).collect()
    };
    // Home Assistant đã có trong bảng kèm bản phát hành: không có ô riêng.
    let (ma, v) = qt(&st, "GET", "/api/quyen/bang", Value::Null).await;
    assert_eq!(ma, 200, "{v}");
    assert!(!ma_tab(&v).contains(&"module.home-assistant".to_string()), "{v}");
    // Đăng ký thêm một module có thiết bị, không khai `quyen_tab`, không có trong bảng: có ô riêng.
    let module = st.module_rust.tim("home-assistant").expect("module đang chạy");
    may_chu::module_rust::dat(&st, "may-moi", module);
    let (ma, v) = qt(&st, "GET", "/api/quyen/bang", Value::Null).await;
    assert_eq!(ma, 200, "{v}");
    assert!(ma_tab(&v).contains(&"module.may-moi".to_string()), "{v}");
    // Gỡ đi thì dòng mất.
    may_chu::module_rust::go(&st, "may-moi");
    let (ma, v) = qt(&st, "GET", "/api/quyen/bang", Value::Null).await;
    assert_eq!(ma, 200, "{v}");
    assert!(!ma_tab(&v).contains(&"module.may-moi".to_string()), "{v}");
}

#[tokio::test]
async fn ma_vat_ly_tu_so_dang_ky_mqtt() {
    let nha = || vec![
        tb("switch.quat_hut", "Quạt hút", "off", json!({})),
        tb("switch.khac", "Khác", "off", json!({})),
    ];
    let (goc, gia) = may_gia(nha(), Duration::ZERO).await;
    {
        let mut t = gia.0.lock().expect("khoá");
        t.lo = Some(vec!["switch.quat_hut".into(), "switch.khac".into()]);
        t.so_dk = Some(vec![
            json!({"entity_id": "switch.quat_hut", "platform": "mqtt", "unique_id": "abc"}),
            json!({"entity_id": "switch.khac", "platform": "template", "unique_id": "xyz"}),
        ]);
    }
    let tam = Tam::tao(&["home-assistant"]);
    let st = cai(&tam, &goc, MOI_NHOM).await;
    assert_eq!(xem(&st, "switch.quat_hut").await["ma_vat_ly"], "mqtt:switch:abc");
    assert!(xem(&st, "switch.khac").await.get("ma_vat_ly").is_none());
    // Không có sổ đăng ký thì lộ diện vẫn đúng.
    let (goc, gia) = may_gia(nha(), Duration::ZERO).await;
    gia.0.lock().expect("khoá").lo = Some(vec!["switch.quat_hut".into()]);
    let tam = Tam::tao(&["home-assistant"]);
    let st = cai(&tam, &goc, MOI_NHOM).await;
    let quat = xem(&st, "switch.quat_hut").await;
    assert_eq!(quat["lo_dien"], true);
    assert!(quat.get("ma_vat_ly").is_none());
    assert_eq!(xem(&st, "switch.khac").await["lo_dien"], false);
}

#[tokio::test]
async fn hoi_rieng_khong_thay_thi_khong_doc_lai_danh_sach() {
    let (goc, gia) = may_gia(vec![tb("fan.a", "Quạt thử", "on", json!({}))], Duration::ZERO).await;
    let tam = Tam::tao(&["home-assistant"]);
    let st = cai(&tam, &goc, "fan").await;
    xac_nhan(&st, "fan.a").await;
    gia.0.lock().expect("khoá").thuc_the.clear();
    let truoc = gia.so_lan("/api/states");
    let (ma, v) = lam(&st, "fan.a", "tat", json!({})).await;
    assert_eq!(ma, 502, "{v}");
    assert!(v.to_string().contains("Không thấy thiết bị này trong Home Assistant."), "{v}");
    assert_eq!(gia.so_lan("/api/states"), truoc);
    assert!(gia.lenh().is_empty());
}

#[tokio::test]
async fn mat_ket_noi_sau_khi_doc_danh_sach_thi_khong_gui_lenh() {
    let (goc, gia) = may_gia(vec![tb("light.thu", "Đèn thử", "off", json!({}))], Duration::ZERO).await;
    let tam = Tam::tao(&["home-assistant"]);
    let st = cai(&tam, &goc, "light").await;
    xac_nhan(&st, "light.thu").await;
    assert_eq!(gia_tri(&st, "light.thu").await, "off");
    gia.0.lock().expect("khoá").thuc_the[0]["state"] = json!("unavailable");
    let (ma, v) = lam(&st, "light.thu", "bat", json!({})).await;
    assert_eq!(ma, 502, "{v}");
    assert!(v.to_string().contains("mất kết nối"), "{v}");
    assert!(gia.lenh().is_empty());
}

#[tokio::test]
async fn loa_mat_ket_noi_va_mat_bit_thi_bao_mat_ket_noi() {
    let id = "media_player.thu";
    let may = vec![tb(id, "Loa thử", "playing", json!({"supported_features": 1}))];
    let (goc, gia) = may_gia(may, Duration::ZERO).await;
    let tam = Tam::tao(&["home-assistant"]);
    let st = cai(&tam, &goc, "media_player").await;
    xac_nhan(&st, id).await;
    assert_eq!(gia_tri(&st, id).await, "playing");
    {
        let mut t = gia.0.lock().expect("khoá");
        t.thuc_the[0]["state"] = json!("unavailable");
        t.thuc_the[0]["attributes"]["supported_features"] = json!(0);
    }
    let (ma, v) = lam(&st, id, "tam_dung", json!({})).await;
    assert_eq!(ma, 502, "{v}");
    assert!(v.to_string().contains("mất kết nối"), "{v}");
    assert!(gia.lenh().is_empty());
}

#[tokio::test]
async fn chi_giu_ban_lui_khi_chua_ro_ket_qua_tao_automation() {
    let (goc, gia) = may_gia(vec![tb("light.thu", "Đèn thử", "off", json!({}))], Duration::ZERO).await;
    let tam = Tam::tao(&["home-assistant"]);
    let st = cai(&tam, &goc, "light").await;
    xac_nhan(&st, "light.thu").await;
    xac_nhan(&st, "w2a.ghi_automation").await;
    let ban = json!({
        "alias": "Lịch thử", "mode": "single",
        "triggers": [{"trigger": "time", "at": "18:00"}],
        "conditions": [],
        "actions": [{"action": "light.turn_on", "target": {"entity_id": "light.thu"}, "data": {}}]
    });
    for tu_choi in [true, false] {
        {
            let mut t = gia.0.lock().expect("khoá");
            t.tu_choi_automation = tu_choi;
            t.mat_xac_nhan_automation = !tu_choi;
            t.ma_vua_ghi = None;
        }
        let (ma, v) = lam(&st, "w2a.ghi_automation", "luu_automation", json!({"cau_hinh": ban})).await;
        assert_eq!(ma, 502, "{v}");
        let id = gia.0.lock().expect("khoá").ma_vua_ghi.clone().expect("đã gửi yêu cầu ghi");
        assert_eq!(gia.0.lock().expect("khoá").automation.contains_key(&id), !tu_choi);
        let (ma, v) = lam(&st, "w2a.ghi_automation", "lui_automation", json!({"id": id})).await;
        if tu_choi {
            assert_eq!(ma, 502, "{v}");
            assert!(v.to_string().contains("Không có bản automation để lùi."), "{v}");
        } else {
            assert_eq!(ma, 200, "{v}");
            assert!(!gia.0.lock().expect("khoá").automation.contains_key(&id));
        }
    }
}

#[tokio::test]
async fn nha_rat_nhieu_thuc_the_khong_mat_automation_o_cuoi() {
    let (goc, gia) = may_gia(vec![tb("light.thu", "Đèn thử", "off", json!({}))], Duration::ZERO).await;
    let tam = Tam::tao(&["home-assistant"]);
    let st = cai(&tam, &goc, "light").await;
    xac_nhan(&st, "light.thu").await;
    xac_nhan(&st, "w2a.doc_automation").await;
    {
        let mut t = gia.0.lock().expect("khoá");
        t.thuc_the.extend((0..20_000).map(|i| json!({"entity_id": format!("sensor.thu_{i}"), "state": "on"})));
        t.thuc_the.push(tb("automation.thu", "Lịch thử", "on", json!({"id": "lich_thu"})));
    }
    // Lệnh làm hết hạn danh sách cũ.
    assert_eq!(lam(&st, "light.thu", "bat", json!({})).await.0, 200);
    let (ma, v) = lam(&st, "w2a.doc_automation", "xem_automation", json!({})).await;
    assert_eq!(ma, 200, "{v}");
    assert!(v.to_string().contains("lich_thu"), "{v}");
}

#[tokio::test]
async fn dieu_khien_rieng_thiet_bi_sau_moc_nam_nghin() {
    let mut ds: Vec<Value> = (0..5000)
        .map(|i| json!({"entity_id": format!("sensor.thu_{i}"), "state": "on"}))
        .collect();
    ds.push(tb("light.cuoi", "Đèn cuối", "off", json!({})));
    let (goc, gia) = may_gia(ds, Duration::ZERO).await;
    let tam = Tam::tao(&["home-assistant"]);
    let st = cai(&tam, &goc, "light").await;
    xac_nhan(&st, "light.cuoi").await;
    let (ma, v) = lam(&st, "light.cuoi", "bat", json!({})).await;
    assert_eq!(ma, 200, "{v}");
    assert!(gia.so_lan("/api/states/light.cuoi") > 0);
    assert_eq!(gia.lenh(), vec![("light/turn_on".to_string(), json!({"entity_id": "light.cuoi"}))]);
}

fn cau_hinh_lich_thu(gio: &str) -> Value {
    json!({
        "alias": "Lịch đèn thử", "mode": "single",
        "triggers": [{"trigger": "time", "at": gio}],
        "conditions": [],
        "actions": [{"action": "light.turn_on", "target": {"entity_id": "light.thu"}, "data": {}}]
    })
}

fn ket_qua_automation<'a>(v: &'a Value, khoa: &str) -> &'a Value {
    if v.get(khoa).is_some() {
        return v;
    }
    v.as_object().expect("kết quả").values()
        .find(|x| x.get(khoa).is_some()).unwrap_or_else(|| panic!("không có «{khoa}»: {v}"))
}

#[tokio::test]
async fn khong_luu_automation_cu_khi_thieu_phien_ban_goc() {
    let (goc, gia) = may_gia(vec![tb("light.thu", "Đèn thử", "off", json!({}))], Duration::ZERO).await;
    let tam = Tam::tao(&["home-assistant"]);
    let st = cai(&tam, &goc, "light").await;
    for id in ["light.thu", "w2a.ghi_automation"] {
        xac_nhan(&st, id).await;
    }
    let mut cu = cau_hinh_lich_thu("18:00");
    cu["id"] = json!("lich_thu");
    gia.0.lock().expect("khoá").automation.insert("lich_thu".into(), cu.clone());
    let ts = json!({"id": "lich_thu", "cau_hinh": cau_hinh_lich_thu("19:00")});
    let (ma, v) = lam(&st, "w2a.ghi_automation", "luu_automation", ts).await;
    assert_eq!(ma, 502, "{v}");
    assert!(v.to_string().contains("thiếu phiên bản gốc"), "{v}");
    let t = gia.0.lock().expect("khoá");
    assert!(t.ma_vua_ghi.is_none());
    assert_eq!(t.automation["lich_thu"], cu);
}

#[tokio::test]
async fn khong_ghi_de_automation_da_doi_tu_luc_soan() {
    let (goc, gia) = may_gia(vec![tb("light.thu", "Đèn thử", "off", json!({}))], Duration::ZERO).await;
    let tam = Tam::tao(&["home-assistant"]);
    let st = cai(&tam, &goc, "light").await;
    for id in ["light.thu", "w2a.doc_automation", "w2a.ghi_automation"] {
        xac_nhan(&st, id).await;
    }
    let mut cu = cau_hinh_lich_thu("18:00");
    cu["id"] = json!("lich_thu");
    gia.0.lock().expect("khoá").automation.insert("lich_thu".into(), cu.clone());
    let ts = json!({"id": "lich_thu", "cau_hinh": cau_hinh_lich_thu("19:00")});
    let (ma, v) = lam(&st, "w2a.doc_automation", "soan_automation", ts).await;
    assert_eq!(ma, 200, "{v}");
    let nhap = ket_qua_automation(&v, "ban_nhap");
    assert!(nhap["phien_ban_goc"].is_string(), "{v}");
    assert_eq!(nhap["ban_nhap"], cau_hinh_lich_thu("19:00"));
    cu["actions"][0]["data"] = json!({"brightness_pct": 50});
    gia.0.lock().expect("khoá").automation.insert("lich_thu".into(), cu.clone());
    let ts = json!({"id": "lich_thu", "cau_hinh": nhap["ban_nhap"], "phien_ban_goc": nhap["phien_ban_goc"]});
    let (ma, v) = lam(&st, "w2a.ghi_automation", "luu_automation", ts).await;
    assert_ne!(ma, 200, "{v}");
    assert!(v.to_string().contains("cần soạn lại"), "{v}");
    assert_eq!(gia.0.lock().expect("khoá").automation["lich_thu"], cu);
}

#[tokio::test]
async fn luu_automation_dung_phien_ban_da_soan() {
    let (goc, gia) = may_gia(vec![tb("light.thu", "Đèn thử", "off", json!({}))], Duration::ZERO).await;
    let tam = Tam::tao(&["home-assistant"]);
    let st = cai(&tam, &goc, "light").await;
    for id in ["light.thu", "w2a.doc_automation", "w2a.ghi_automation"] {
        xac_nhan(&st, id).await;
    }
    let mut cu = cau_hinh_lich_thu("18:00");
    cu["id"] = json!("lich_thu");
    gia.0.lock().expect("khoá").automation.insert("lich_thu".into(), cu);
    let mut moi = cau_hinh_lich_thu("19:00");
    let ts = json!({"id": "lich_thu", "cau_hinh": moi});
    let (ma, v) = lam(&st, "w2a.doc_automation", "soan_automation", ts).await;
    assert_eq!(ma, 200, "{v}");
    let nhap = ket_qua_automation(&v, "ban_nhap");
    assert_eq!(nhap["ban_nhap"], moi);
    let phien_ban = nhap["phien_ban_goc"].as_str().expect("phiên bản gốc");
    let ts = json!({"id": "lich_thu", "cau_hinh": nhap["ban_nhap"], "phien_ban_goc": phien_ban});
    let (ma, v) = lam(&st, "w2a.ghi_automation", "luu_automation", ts).await;
    assert_eq!(ma, 200, "{v}");
    assert_eq!(v["ok"], true, "{v}");
    moi["id"] = json!("lich_thu");
    assert_eq!(gia.0.lock().expect("khoá").automation["lich_thu"], moi);
}

/// Lỗi thật: đọc lại 3 lần cách 400 ms sau lệnh, nhưng lần đầu nạp lại bộ đệm 20 giây nên hai lần sau thấy trạng thái cũ.
#[tokio::test]
async fn doc_lai_sau_lenh_thay_thiet_bi_doi_cham_ma_khong_hoi_don() {
    let (goc, gia) = may_gia(vec![tb("light.tran", "Đèn trần", "off", json!({}))], Duration::from_millis(600)).await;
    let tam = Tam::tao(&["home-assistant"]);
    let st = cai(&tam, &goc, "light").await;
    xac_nhan(&st, "light.tran").await;
    let truoc = gia.so_lan("/api/states");
    assert_eq!(lam(&st, "light.tran", "bat", json!({})).await.0, 200);
    let mut thay = vec![gia_tri(&st, "light.tran").await];
    for _ in 0..2 {
        tokio::time::sleep(Duration::from_millis(400)).await;
        thay.push(gia_tri(&st, "light.tran").await);
    }
    assert_eq!((thay[0].as_str(), thay[2].as_str()), ("off", "on"), "{thay:?}");
    let ca_danh_sach = gia.so_lan("/api/states") - truoc;
    assert!(ca_danh_sach <= 2, "cả danh sách rất nặng, hỏi {ca_danh_sach} lần");

    // Hai mươi người cùng hỏi thì Home Assistant vẫn chỉ bị hỏi vài lượt.
    tokio::time::sleep(Duration::from_millis(350)).await;
    let truoc = gia.0.lock().expect("khoá").hoi.len();
    let cung_luc = (0..20).map(|_| gia_tri(&st, "light.tran"));
    assert!(futures_util::future::join_all(cung_luc).await.iter().all(|g| g == "on"));
    let them = gia.0.lock().expect("khoá").hoi.len() - truoc;
    assert!(them <= 4, "hỏi dồn {them} lượt");
}

#[tokio::test]
async fn khong_gui_lenh_khi_den_mat_ket_noi_trong_han_dem() {
    let (goc, gia) = may_gia(vec![tb("light.thu", "Đèn thử", "off", json!({}))], Duration::ZERO).await;
    let tam = Tam::tao(&["home-assistant"]);
    let st = cai(&tam, &goc, "light").await;
    xac_nhan(&st, "light.thu").await;
    assert_eq!(gia_tri(&st, "light.thu").await, "off");
    gia.0.lock().expect("khoá").thuc_the[0]["state"] = json!("unavailable");
    let truoc = gia.so_lan("/api/states/light.thu");
    let (ma, v) = lam(&st, "light.thu", "bat", json!({})).await;
    assert_eq!(ma, 502, "{v}");
    assert!(v.to_string().contains("mất kết nối"), "{v}");
    assert!(gia.so_lan("/api/states/light.thu") > truoc);
    assert!(gia.lenh().is_empty());
}

/// Hết giờ chờ hay báo lỗi không có nghĩa là Home Assistant chưa làm: vẫn phải đọc lại, không dùng bản trước lệnh.
#[tokio::test]
async fn lenh_bao_loi_van_bo_ban_doc_cu() {
    let (goc, gia) = may_gia(vec![tb("light.tran", "Đèn trần", "off", json!({}))], Duration::ZERO).await;
    let tam = Tam::tao(&["home-assistant"]);
    let st = cai(&tam, &goc, "light").await;
    xac_nhan(&st, "light.tran").await;
    assert_eq!(gia_tri(&st, "light.tran").await, "off");
    gia.0.lock().expect("khoá").lenh_loi = true;
    assert_eq!(lam(&st, "light.tran", "bat", json!({})).await.0, 502);
    assert_eq!(gia_tri(&st, "light.tran").await, "on");
}

#[tokio::test]
async fn doc_lai_quay_dao_khi_quat_van_bat_va_khong_doi_toc_do() {
    let may = vec![tb("fan.a", "Quạt thử", "on", json!({"supported_features": 3, "percentage": 50, "oscillating": false}))];
    let (goc, gia) = may_gia(may, Duration::ZERO).await;
    let tam = Tam::tao(&["home-assistant"]);
    let st = cai(&tam, &goc, "fan").await;
    xac_nhan(&st, "fan.a").await;
    let quat = xem(&st, "fan.a").await;
    assert_eq!(quat["trang_thai"]["quay"], "off");
    for (viec, quay, mong) in [("bat_quay", true, "on"), ("tat_quay", false, "off")] {
        let hd = quat["tinh_nang"].as_array().expect("các việc").iter().find(|h| h["hanh_dong"] == viec).expect("có việc");
        assert_eq!(hd["sau_khi_lam"], json!({"quay": [mong]}));
        assert_eq!(lam(&st, "fan.a", viec, json!({})).await.0, 200);
        assert_eq!(gia.lenh(), vec![("fan/oscillate".into(), json!({"entity_id": "fan.a", "oscillating": quay}))]);
        let tt = xem(&st, "fan.a").await;
        assert_eq!(tt["trang_thai"]["gia_tri"], "on");
        assert_eq!(tt["trang_thai"]["toc_do"], 50);
        assert_eq!(tt["trang_thai"]["quay"], mong);
    }
}

#[tokio::test]
async fn trinh_phat_chi_khai_viec_co_bit_ho_tro() {
    let viec = [(1, "tam_dung"), (4, "chinh_am_luong"), (128, "bat"), (256, "tat"), (4096, "dung"), (16384, "phat")];
    let may = viec.iter().map(|(bit, _)| {
        tb(&format!("media_player.thu_{bit}"), "Loa thử", "playing", json!({"supported_features": bit}))
    }).collect();
    let (goc, _) = may_gia(may, Duration::ZERO).await;
    let tam = Tam::tao(&["home-assistant"]);
    let st = cai(&tam, &goc, "media_player").await;
    for (bit, mong) in viec {
        let loa = xem(&st, &format!("media_player.thu_{bit}")).await;
        let ds = loa["tinh_nang"].as_array().expect("các việc");
        for (_, ma) in viec {
            assert_eq!(ds.iter().any(|h| h["hanh_dong"] == ma), ma == mong, "{bit}: {ma}");
        }
    }
}

#[tokio::test]
async fn trinh_phat_khong_khai_kha_nang_thi_van_cho_bam() {
    let may = vec![
        tb("media_player.thieu", "Loa thử", "playing", json!({})),
        tb("media_player.rong", "Loa thử", "playing", json!({"supported_features": null})),
        tb("media_player.khong", "Loa thử", "playing", json!({"supported_features": 0})),
    ];
    let (goc, _) = may_gia(may, Duration::ZERO).await;
    let tam = Tam::tao(&["home-assistant"]);
    let st = cai(&tam, &goc, "media_player").await;
    // Không khai khả năng thì chưa biết, giữ như máy lạnh: vẫn cho bấm. Khai 0 mới là không làm được gì.
    for (id, co) in [("media_player.thieu", true), ("media_player.rong", true), ("media_player.khong", false)] {
        let loa = xem(&st, id).await;
        let ds = loa["tinh_nang"].as_array().expect("các việc");
        for ma in ["bat", "tat", "phat", "tam_dung", "dung", "chinh_am_luong"] {
            assert_eq!(ds.iter().any(|h| h["hanh_dong"] == ma), co, "{id}: {ma}");
        }
    }
}

/// Mỗi miền khai đúng việc và giới hạn mà CHÍNH thiết bị đó nêu; thân gửi đi đúng dịch vụ của Home Assistant.
#[tokio::test]
async fn mien_moi_khai_tu_thuoc_tinh_that_va_gui_dung_dich_vu() {
    let may = vec![
        tb("light.tran", "Đèn trần", "on", json!({"supported_color_modes": ["color_temp", "hs"], "brightness": 102,
            "min_color_temp_kelvin": 2200, "max_color_temp_kelvin": 6500, "color_temp_kelvin": 3000})),
        tb("light.san", "Đèn sân", "on", json!({"supported_color_modes": ["onoff"]})),
        tb("fan.quat", "Quạt trần", "on", json!({"supported_features": 1, "percentage": 66, "percentage_step": 33.3})),
        tb("fan.hut", "Quạt hút", "off", json!({"supported_features": 48})),
        tb("climate.ngu", "Máy lạnh", "cool", json!({"min_temp": 16, "max_temp": 30, "target_temp_step": 0.5, "temperature": 25,
            "hvac_modes": ["off", "cool", "dry"], "supported_features": 393, "fan_modes": ["thấp", "cao"], "fan_mode": "thấp"})),
        tb("cover.rem", "Rèm", "open", json!({"supported_features": 15, "current_position": 80})),
        tb("cover.cua", "Cửa cuốn", "open", json!({"supported_features": 3, "device_class": "garage"})),
        tb("button.chuong", "Chuông", "unknown", json!({})),
        tb("number.ngung", "Ngưỡng", "20.5", json!({"min": 5, "max": 30, "step": 0.5})),
        tb("select.che_do", "Chế độ lọc", "êm", json!({"options": ["êm", "mạnh", "xấu\u{7}"]})),
        tb("text.loi_nhan", "Lời nhắn", "chào", json!({"min": 0, "max": 10, "mode": "text"})),
        tb("text.ma_wifi", "Mã", "bi-mat-gia-000", json!({"min": 0, "max": 100, "mode": "password"})),
    ];
    let (goc, gia) = may_gia(may, Duration::ZERO).await;
    let tam = Tam::tao(&["home-assistant"]);
    let st = cai(&tam, &goc, MOI_NHOM).await;
    let mut xem_duoc = std::collections::BTreeMap::new();
    for id in ["light.tran", "light.san", "fan.quat", "fan.hut", "climate.ngu", "cover.rem", "cover.cua", "button.chuong", "number.ngung",
        "select.che_do", "text.loi_nhan", "text.ma_wifi"]
    {
        xem_duoc.insert(id, xem(&st, id).await);
    }
    let viec = |id: &str| -> Vec<String> {
        xem_duoc[id]["tinh_nang"].as_array().expect("mảng").iter().map(|t| t["hanh_dong"].as_str().expect("tên").to_string()).collect()
    };
    let khai = |id: &str, hd: &str, ts: &str| -> Value {
        let tn = xem_duoc[id]["tinh_nang"].as_array().expect("mảng").iter().find(|t| t["hanh_dong"] == hd).expect("có việc");
        tn["tham_so"]["properties"][ts].clone()
    };
    assert_eq!(viec("light.tran"), ["bat", "tat", "chinh_sang", "dat_mau", "dat_nhiet_do_mau"]);
    assert_eq!(viec("light.san"), ["bat", "tat"]);
    assert_eq!(viec("fan.quat"), ["bat", "tat", "dat_toc_do"]);
    assert_eq!(khai("fan.quat", "dat_toc_do", "muc")["enum"], json!([0, 33, 66, 100]));
    assert_eq!(viec("fan.hut"), ["bat", "tat"]);
    assert_eq!(viec("climate.ngu"), ["dat_nhiet_do", "bat", "tat", "chon_che_do", "chon_quat"]);
    assert_eq!((viec("cover.rem").len(), viec("cover.cua").len()), (4, 3), "cửa cuốn không khai đặt vị trí");
    assert!(viec("text.ma_wifi").is_empty() && !xem_duoc["text.ma_wifi"].to_string().contains("bi-mat-gia"), "ô mật khẩu không ra ngoài");
    let k = khai("light.tran", "dat_nhiet_do_mau", "do_k");
    assert_eq!((&k["minimum"], &k["maximum"]), (&json!(2200), &json!(6500)));
    assert_eq!(khai("climate.ngu", "chon_che_do", "che_do")["enum"], json!(["off", "cool", "dry"]));
    assert_eq!(khai("climate.ngu", "dat_nhiet_do", "muc")["multipleOf"], json!(0.5));
    assert_eq!(khai("select.che_do", "chon", "lua_chon")["enum"], json!(["êm", "mạnh"]));
    let n = khai("number.ngung", "dat_so", "gia_tri");
    assert_eq!((&n["type"], &n["minimum"], &n["maximum"]), (&json!("number"), &json!(5.0), &json!(30.0)));
    assert_eq!(n["multipleOf"], json!(0.5));
    for id in ["button.chuong", "number.ngung", "select.che_do", "text.loi_nhan", "cover.cua"] {
        assert_eq!(xem_duoc[id]["rui_ro_mac_dinh"], "nguy_hiem", "{id}");
    }
    assert_eq!(xem_duoc["cover.rem"]["rui_ro_mac_dinh"], "ghi");

    // Khuôn `sau_khi_lam` mà trợ lý đọc, và trường tương ứng trong trạng thái.
    let sau = |id: &str, hd: &str| -> Value {
        let tn = xem_duoc[id]["tinh_nang"].as_array().expect("mảng").iter().find(|t| t["hanh_dong"] == hd).expect("có việc");
        tn["sau_khi_lam"].clone()
    };
    for (id, hd, mong) in [
        ("light.tran", "bat", json!({"gia_tri": ["on"]})),
        ("light.tran", "tat", json!({"gia_tri": ["off"]})),
        ("light.tran", "chinh_sang", json!({"do_sang": {"tham_so": "muc_sang", "sai": 1.0, "ten": "độ sáng"}})),
        ("light.tran", "dat_nhiet_do_mau", json!({"nhiet_do_mau": {"tham_so": "do_k", "sai": 43.0, "ten": "nhiệt độ màu"}})),
        ("light.tran", "dat_mau", Value::Null),
        ("fan.quat", "dat_toc_do", json!({"toc_do": {"tham_so": "muc", "sai": 0.0, "ten": "tốc độ"}})),
        ("climate.ngu", "dat_nhiet_do", json!({"nhiet_do_dat": {"tham_so": "muc", "sai": 0.25, "ten": "nhiệt độ"}})),
        ("climate.ngu", "chon_che_do", json!({"gia_tri": {"tham_so": "che_do", "ten": "chế độ"}})),
        ("climate.ngu", "chon_quat", json!({"muc_quat": {"tham_so": "muc_quat", "ten": "mức quạt"}})),
        ("cover.rem", "dat_vi_tri", json!({"vi_tri": {"tham_so": "muc", "sai": 5.0, "ten": "vị trí"}})),
        ("cover.rem", "dong", json!({"gia_tri": ["closed", "closing"]})),
        ("cover.rem", "mo", Value::Null),
        ("cover.cua", "mo", json!({"gia_tri": ["open", "opening"]})),
        ("number.ngung", "dat_so", json!({"gia_tri": {"tham_so": "gia_tri", "sai": 0.25, "ten": "giá trị"}})),
        ("select.che_do", "chon", json!({"gia_tri": {"tham_so": "lua_chon", "ten": "lựa chọn"}})),
        ("button.chuong", "nhan", Value::Null),
    ] {
        assert_eq!(sau(id, hd), mong, "{id} {hd}");
    }
    let tt = |id: &str| xem_duoc[id]["trang_thai"].clone();
    assert_eq!((&tt("light.tran")["do_sang"], &tt("light.tran")["nhiet_do_mau"]), (&json!(40), &json!(3000)));
    assert_eq!((&tt("climate.ngu")["nhiet_do_dat"], &tt("climate.ngu")["muc_quat"]), (&json!(25.0), &json!("thấp")));
    assert_eq!((&tt("cover.rem")["vi_tri"], &tt("fan.quat")["toc_do"], &tt("number.ngung")["gia_tri"]), (&json!(80), &json!(66), &json!("20.5")));

    for (id, hd, ts, dich_vu, than) in [
        ("light.tran", "dat_mau", json!({"mau": "#FF8000"}), "light/turn_on", json!({"rgb_color": [255, 128, 0]})),
        ("light.tran", "dat_nhiet_do_mau", json!({"do_k": 2700}), "light/turn_on", json!({"color_temp_kelvin": 2700})),
        ("fan.quat", "dat_toc_do", json!({"muc": 33}), "fan/set_percentage", json!({"percentage": 33})),
        ("climate.ngu", "chon_che_do", json!({"che_do": "dry"}), "climate/set_hvac_mode", json!({"hvac_mode": "dry"})),
        ("climate.ngu", "chon_quat", json!({"muc_quat": "cao"}), "climate/set_fan_mode", json!({"fan_mode": "cao"})),
        ("climate.ngu", "dat_nhiet_do", json!({"muc": 24.5}), "climate/set_temperature", json!({"temperature": 24.5})),
        ("cover.rem", "dat_vi_tri", json!({"muc": 50}), "cover/set_cover_position", json!({"position": 50})),
        ("button.chuong", "nhan", json!({}), "button/press", json!({})),
        ("number.ngung", "dat_so", json!({"gia_tri": 21.5}), "number/set_value", json!({"value": 21.5})),
        ("select.che_do", "chon", json!({"lua_chon": "mạnh"}), "select/select_option", json!({"option": "mạnh"})),
        ("text.loi_nhan", "dat_chu", json!({"chu": "tạm biệt"}), "text/set_value", json!({"value": "tạm biệt"})),
    ] {
        xac_nhan(&st, id).await;
        let (ma, v) = lam(&st, id, hd, ts).await;
        assert_eq!(ma, 200, "{id} {hd}: {v}");
        let mut mong = than;
        mong["entity_id"] = json!(id);
        assert_eq!(gia.lenh(), vec![(dich_vu.to_string(), mong)], "{id} {hd}");
    }
    // Ngoài giới hạn, ngoài danh sách, sai dạng, việc thiết bị không có: không gì tới Home Assistant.
    for (id, hd, ts) in [
        ("light.tran", "dat_mau", json!({"mau": "đỏ đậm"})),
        ("light.tran", "dat_nhiet_do_mau", json!({"do_k": 9000})),
        ("fan.quat", "dat_toc_do", json!({"muc": 130})),
        ("fan.quat", "dat_toc_do", json!({"muc": 30})),
        ("fan.quat", "dat_toc_do", json!({"muc": 40})),
        ("fan.hut", "dat_toc_do", json!({"muc": 30})),
        ("climate.ngu", "chon_che_do", json!({"che_do": "heat"})),
        ("climate.ngu", "dat_nhiet_do", json!({"muc": 24.3})),
        ("cover.cua", "dat_vi_tri", json!({"muc": 10})),
        ("number.ngung", "dat_so", json!({"gia_tri": 31})),
        ("number.ngung", "dat_so", json!({"gia_tri": 20.25})),
        ("select.che_do", "chon", json!({"lua_chon": "tắt hẳn"})),
        ("text.loi_nhan", "dat_chu", json!({"chu": "dài hơn mười ký tự"})),
        ("text.ma_wifi", "dat_chu", json!({"chu": "x"})),
        ("button.chuong", "nhan", json!({"entity_id": "lock.cua"})),
    ] {
        let (ma, v) = lam(&st, id, hd, ts).await;
        assert!((400..=502).contains(&ma), "{id} {hd}: {ma} {v}");
    }
    assert!(gia.lenh().is_empty());
}

#[tokio::test]
async fn o_mat_khau_luon_an_ke_ca_khi_trung_trang_thai_khong_hop_le() {
    let may = vec![
        tb("text.a", "Ô thử A", "none", json!({"mode": "password"})),
        tb("text.b", "Ô thử B", "unknown", json!({"mode": "password"})),
        tb("text.c", "Ô thử C", "unavailable", json!({"mode": "password"})),
        tb("text.d", "Ô thử D", "none", json!({"mode": "text"})),
    ];
    let (goc, _gia) = may_gia(may, Duration::ZERO).await;
    let tam = Tam::tao(&["home-assistant"]);
    let st = cai(&tam, &goc, "text").await;
    for id in ["text.a", "text.b", "text.c"] {
        let muc = xem(&st, id).await;
        let tt = &muc["trang_thai"];
        assert_eq!(tt["gia_tri"], "đã ẩn", "{id}");
        assert_eq!(tt["hop_le"], false, "{id}");
        assert_eq!(tt["mat_ket_noi"], id == "text.c", "{id}");
    }
    assert_eq!(gia_tri(&st, "text.d").await, "none");
}

#[tokio::test]
async fn nac_thap_phan_khong_mat_gia_tri_hop_le() {
    let may = vec![
        tb("number.a", "Mức A", "16", json!({"min": 16, "max": 30, "step": 0.1})),
        tb("number.b", "Mức B", "0.1", json!({"min": 0.1, "max": 0.3, "step": 0.2})),
        tb("number.c", "Mức C", "0.1", json!({"min": 0.1, "max": 0.7, "step": 0.2})),
        tb("number.d", "Mức D", "0.1", json!({"min": 0.1, "max": 0.69, "step": 0.2})),
    ];
    let (goc, gia) = may_gia(may, Duration::ZERO).await;
    let tam = Tam::tao(&["home-assistant"]);
    let st = cai(&tam, &goc, "number").await;
    for (id, so_nac, cuoi) in [("number.b", 2, 0.3), ("number.c", 4, 0.7), ("number.d", 3, 0.5)] {
        let muc = xem(&st, id).await;
        let ds = muc["tinh_nang"][0]["tham_so"]["properties"]["gia_tri"]["enum"].as_array().expect("các nấc");
        assert_eq!(ds.len(), so_nac, "{id}");
        assert_eq!(ds[1], json!(0.3), "{id}");
        assert_eq!(ds.last(), Some(&json!(cuoi)), "{id}");
    }
    for (id, dung, sai) in [("number.a", 16.3, 16.31), ("number.b", 0.3, 0.2), ("number.c", 0.7, 0.69)] {
        xac_nhan(&st, id).await;
        let (ma, v) = lam(&st, id, "dat_so", json!({"gia_tri": dung})).await;
        assert_eq!(ma, 200, "{id}: {v}");
        assert_eq!(gia.lenh(), vec![("number/set_value".to_string(), json!({"entity_id": id, "value": dung}))]);
        let (ma, v) = lam(&st, id, "dat_so", json!({"gia_tri": sai})).await;
        assert!((400..=502).contains(&ma), "{id}: {ma} {v}");
        assert!(gia.lenh().is_empty());
    }
}

#[tokio::test]
async fn nac_giua_va_lua_chon_thu_201_qua_duoc_cong() {
    let ds: Vec<String> = (1..=201).map(|i| format!("Mục {i}")).collect();
    let may = vec![
        tb("number.a", "Mức thử", "0.1", json!({"min": 0.1, "max": 0.7, "step": 0.2})),
        tb("select.b", "Ô thử", "Mục 1", json!({"options": ds})),
    ];
    let (goc, gia) = may_gia(may, Duration::ZERO).await;
    let tam = Tam::tao(&["home-assistant"]);
    let st = cai(&tam, &goc, "number,select").await;
    let so = xem(&st, "number.a").await;
    assert_eq!(so["tinh_nang"][0]["tham_so"]["properties"]["gia_tri"]["enum"], json!([0.1, 0.3, 0.5, 0.7]));
    let chon = xem(&st, "select.b").await;
    assert_eq!(chon["tinh_nang"][0]["tham_so"]["properties"]["lua_chon"]["enum"], json!(ds));
    xac_nhan(&st, "number.a").await;
    xac_nhan(&st, "select.b").await;
    assert_eq!(lam(&st, "number.a", "dat_so", json!({"gia_tri": 0.3})).await.0, 200);
    assert_eq!(lam(&st, "select.b", "chon", json!({"lua_chon": "Mục 201"})).await.0, 200);
    assert_eq!(
        gia.lenh(),
        vec![
            ("number/set_value".to_string(), json!({"entity_id": "number.a", "value": 0.3})),
            ("select/select_option".to_string(), json!({"entity_id": "select.b", "option": "Mục 201"})),
        ]
    );
    assert_ne!(lam(&st, "select.b", "chon", json!({"lua_chon": "Mục 202"})).await.0, 200);
    assert!(gia.lenh().is_empty());
}

#[tokio::test]
async fn trinh_phat_chi_khai_hanh_dong_theo_mat_na_da_khai() {
    let bit = [(1, "tam_dung"), (4, "chinh_am_luong"), (128, "bat"), (256, "tat"), (4096, "dung"), (16384, "phat")];
    let mut may = vec![tb("media_player.cu", "Tivi cũ", "playing", json!({}))];
    for muc in [0, 1, 4, 128, 256, 4096, 16384] {
        may.push(tb(&format!("media_player.thu_{muc}"), "Tivi thử", "playing", json!({"supported_features": muc})));
    }
    let (goc, _) = may_gia(may, Duration::ZERO).await;
    let tam = Tam::tao(&["home-assistant"]);
    let st = cai(&tam, &goc, "media_player").await;
    let co = |v: &Value, viec: &str| {
        v["tinh_nang"].as_array().expect("tính năng").iter().any(|h| h["hanh_dong"] == viec)
    };
    let cu = xem(&st, "media_player.cu").await;
    // Chưa khai supported_features là chưa biết khả năng, không phải mặt nạ bằng 0.
    for viec in ["bat", "tat", "phat", "tam_dung", "dung", "chinh_am_luong"] {
        assert!(co(&cu, viec), "{viec}: {cu}");
    }
    for muc in [0, 1, 4, 128, 256, 4096, 16384] {
        let v = xem(&st, &format!("media_player.thu_{muc}")).await;
        for (mat_na, viec) in bit {
            assert_eq!(co(&v, viec), muc & mat_na != 0, "{muc}: {viec}: {v}");
        }
    }
}

#[tokio::test]
async fn loa_mat_kha_nang_sau_khi_xem_thi_khong_gui_lenh() {
    let id = "media_player.thu";
    let bit = [(1, "tam_dung"), (4, "chinh_am_luong"), (128, "bat"), (256, "tat"), (4096, "dung"), (16384, "phat")];
    let may = vec![tb(id, "Loa thử", "on", json!({"supported_features": 1 | 4 | 128 | 256 | 4096 | 16384}))];
    let (goc, gia) = may_gia(may, Duration::ZERO).await;
    let tam = Tam::tao(&["home-assistant"]);
    let st = cai(&tam, &goc, "media_player").await;
    xac_nhan(&st, id).await;
    let loa = xem(&st, id).await;
    let ds = loa["tinh_nang"].as_array().expect("tính năng");
    for (mat_na, viec) in bit {
        assert!(ds.iter().any(|h| h["hanh_dong"] == viec), "{viec}: {loa}");
        gia.0.lock().expect("khoá").thuc_the[0]["attributes"]["supported_features"] = json!(if mat_na == 4 { 1 } else { 4 });
        let ts = if viec == "chinh_am_luong" { json!({"muc": 50}) } else { json!({}) };
        let truoc = gia.so_lan("/api/states/media_player.thu");
        let (ma, v) = lam(&st, id, viec, ts).await;
        assert_eq!(ma, 502, "{viec}: {v}");
        assert!(v.to_string().contains("không hỗ trợ hành động đó"), "{viec}: {v}");
        assert!(gia.so_lan("/api/states/media_player.thu") > truoc);
        assert!(gia.lenh().is_empty(), "{viec}");
    }
}

#[tokio::test]
async fn loa_chi_nhan_bai_khong_khai_phat_tiep() {
    let may = vec![tb("media_player.thu", "Loa thử", "idle", json!({"supported_features": 512}))];
    let (goc, _) = may_gia(may, Duration::ZERO).await;
    let tam = Tam::tao(&["home-assistant"]);
    let st = cai(&tam, &goc, "media_player").await;
    let loa = xem(&st, "media_player.thu").await;
    assert!(loa["tinh_nang"].as_array().expect("tính năng").is_empty(), "{loa}");
}

/// Loa Cast đang rảnh không khai phát, tạm dừng, dừng, âm lượng, còn lịch chạy lúc khác.
#[tokio::test]
async fn automation_loa_soan_va_luu_khong_xet_kha_nang_luc_soan() {
    let may = vec![tb("media_player.thu", "Loa thử", "playing", json!({"supported_features": 4}))];
    let (goc, gia) = may_gia(may, Duration::ZERO).await;
    let tam = Tam::tao(&["home-assistant"]);
    let st = cai(&tam, &goc, "media_player").await;
    for id in ["media_player.thu", "w2a.doc_automation", "w2a.ghi_automation"] {
        xac_nhan(&st, id).await;
    }
    let ban = |dich_vu: &str, data: Value| json!({"cau_hinh": {
        "alias": "Lịch loa thử", "mode": "single",
        "triggers": [{"trigger": "time", "at": "18:00"}],
        "conditions": [],
        "actions": [{"action": dich_vu, "target": {"entity_id": "media_player.thu"}, "data": data}]
    }});
    let viec = [("w2a.doc_automation", "soan_automation"), ("w2a.ghi_automation", "luu_automation")];
    for dich_vu in ["media_player.media_pause", "media_player.media_stop", "media_player.media_play"] {
        for (id, hd) in viec {
            let (ma, v) = lam(&st, id, hd, ban(dich_vu, json!({}))).await;
            assert_eq!(ma, 200, "{hd} {dich_vu}: {v}");
        }
    }
    for (id, hd) in viec {
        let (ma, v) = lam(&st, id, hd, ban("media_player.volume_set", json!({"volume_level": 0.5}))).await;
        assert_eq!(ma, 200, "{hd}: {v}");
    }
    let id = gia.0.lock().expect("khoá").ma_vua_ghi.clone().expect("đã lưu lịch chỉnh âm lượng");
    assert_eq!(lam(&st, "w2a.ghi_automation", "lui_automation", json!({"id": id})).await.0, 200);
}

#[tokio::test]
async fn automation_khong_cho_tua_khi_loa_chi_chinh_duoc_am_luong() {
    let may = vec![tb("media_player.thu", "Loa thử", "playing", json!({"supported_features": 4}))];
    let (goc, gia) = may_gia(may, Duration::ZERO).await;
    let tam = Tam::tao(&["home-assistant"]);
    let st = cai(&tam, &goc, "media_player").await;
    xac_nhan(&st, "media_player.thu").await;
    xac_nhan(&st, "w2a.ghi_automation").await;
    let ban = json!({
        "alias": "Lịch tua thử", "mode": "single",
        "triggers": [{"trigger": "time", "at": "18:00"}],
        "conditions": [],
        "actions": [{"action": "media_player.media_seek", "target": {"entity_id": "media_player.thu"}, "data": {"seek_position": 30}}]
    });
    let (ma, v) = lam(&st, "w2a.ghi_automation", "luu_automation", json!({"cau_hinh": ban})).await;
    assert_eq!(ma, 502, "{v}");
    assert!(v.to_string().contains("Dịch vụ hoặc tham số không được phép trên thực thể này."), "{v}");
    assert!(gia.0.lock().expect("khoá").ma_vua_ghi.is_none());
}

#[tokio::test]
async fn so_phai_dung_nac_tinh_tu_can_duoi() {
    let may = vec![
        tb("number.chan", "Mức chẵn", "2", json!({"min": 0, "max": 10, "step": 2})),
        tb("number.le", "Mức lẻ", "1", json!({"min": 1, "max": 9, "step": 2})),
        tb("number.sai", "Mức sai", "0", json!({"min": 0, "max": 10, "step": 0})),
    ];
    let (goc, gia) = may_gia(may, Duration::ZERO).await;
    let tam = Tam::tao(&["home-assistant"]);
    let st = cai(&tam, &goc, "number").await;
    let chan = xem(&st, "number.chan").await;
    assert_eq!(chan["tinh_nang"][0]["tham_so"]["properties"]["gia_tri"]["multipleOf"], json!(2));
    let le = xem(&st, "number.le").await;
    assert_eq!(le["tinh_nang"][0]["tham_so"]["properties"]["gia_tri"]["enum"], json!([1, 3, 5, 7, 9]));
    assert_eq!(xem(&st, "number.sai").await["tinh_nang"], json!([]));
    for (id, sai, dung) in [("number.chan", 3, 4), ("number.le", 4, 3)] {
        xac_nhan(&st, id).await;
        let (ma, v) = lam(&st, id, "dat_so", json!({"gia_tri": sai})).await;
        assert!((400..=502).contains(&ma), "{id}: {ma} {v}");
        assert!(gia.lenh().is_empty());
        assert_eq!(lam(&st, id, "dat_so", json!({"gia_tri": dung})).await.0, 200);
        assert_eq!(gia.lenh(), vec![("number/set_value".to_string(), json!({"entity_id": id, "value": dung}))]);
    }
}

/// Không tự ghi miền vào «nhóm được điều khiển» thì ô số, nút… chỉ là chỗ đọc; và không khoá, khoá khách không tự làm được.
#[tokio::test]
async fn mien_chung_phai_tu_bat_va_khach_khong_tu_lam_duoc() {
    let may = || {
        vec![
            tb("number.binh_tran", "Mức đun", "3", json!({"min": 0, "max": 9, "step": 1})),
            tb("switch.eco", "Chế độ eco", "off", json!({})),
            tb("switch.roi", "Ổ cắm rời", "off", json!({})),
            tb("light.tran", "Đèn trần", "off", json!({})),
        ]
    };
    let (goc, _gia) = may_gia(may(), Duration::ZERO).await;
    let tam = Tam::tao(&["home-assistant"]);
    let st = cai(&tam, &goc, "").await;
    let so = xem(&st, "number.binh_tran").await;
    assert!(so["tinh_nang"].as_array().is_some_and(Vec::is_empty) && so["rui_ro_mac_dinh"] == "doc", "{so}");
    assert_eq!(xem(&st, "switch.eco").await["rui_ro_mac_dinh"], "nguy_hiem", "chung máy với bình nóng lạnh");
    assert_eq!(xem(&st, "switch.roi").await["rui_ro_mac_dinh"], "nguy_hiem", "không biết tải nối vào ổ cắm");
    assert_eq!(xem(&st, "light.tran").await["rui_ro_mac_dinh"], "ghi");

    let (goc, gia) = may_gia(may(), Duration::ZERO).await;
    let tam = Tam::tao(&["home-assistant"]);
    let khach = khoa_khach(&tam);
    let dat_quyen = |quyen: &str| {
        let mut so_khoa: Value = serde_json::from_str(&tam.doc("khoa_khach.json")).expect("JSON");
        so_khoa["khoa"][0]["pham_vi"] = json!([quyen]);
        tam.ghi("khoa_khach.json", &so_khoa);
    };
    dat_quyen("thiet_bi:ghi");
    let st = cai(&tam, &goc, "number, light").await;
    for id in ["number.binh_tran", "light.tran"] {
        xac_nhan(&st, id).await;
    }
    let (d, than) = (duong("number.binh_tran", "/hanh-dong"), json!({"hanh_dong": "dat_so", "tham_so": {"gia_tri": 9}, "xac_nhan": true}));
    assert_eq!(goi(&st, "POST", &d, None, than.clone()).await.0, 401);
    let (ma, v) = goi(&st, "POST", &d, Some(&khach), than.clone()).await;
    assert_eq!(ma, 403, "khoá khách có quyền ghi vẫn không được gọi hành động này: {v}");
    dat_quyen("thiet_bi:doc");
    let st = tam.trang_thai();
    assert_eq!(goi(&st, "POST", &d, Some(&khach), than).await.0, 403, "khoá không có quyền điều khiển thiết bị");
    assert!(gia.lenh().is_empty(), "chưa ai duyệt thì không gì tới Home Assistant");
}

/// Chủ máy chốt 02/01: nhà có trăm món thì không thể bấm xác nhận từng cái. Đồ thường ngày dùng ngay, thứ không rõ tải vẫn khoá.
#[tokio::test]
async fn den_quat_loa_dieu_hoa_dung_ngay_con_lai_van_cho() {
    let may = || vec![
        tb("light.tran", "Đèn trần", "off", json!({})),
        tb("fan.quat", "Quạt", "off", json!({"supported_features": 1})),
        tb("media_player.khach", "Loa", "idle", json!({})),
        tb("climate.ngu", "Máy lạnh", "cool", json!({"min_temp": 16, "max_temp": 30, "supported_features": 385, "hvac_modes": ["off", "cool"]})),
        tb("switch.roi", "Ổ cắm", "off", json!({})),
        tb("input_boolean.a", "Công tắc ảo", "off", json!({})),
        tb("cover.rem", "Rèm", "open", json!({"supported_features": 15})),
        tb("light.binh", "Đèn của bình", "off", json!({})),
    ];
    let nhom = "light,switch,fan,climate,cover,media_player,input_boolean";
    let (goc, gia) = may_gia(may(), Duration::ZERO).await;
    let tam = Tam::tao(&["home-assistant"]);
    let khach = khoa_khach(&tam);
    let dat_quyen = |quyen: &str| {
        let mut so: Value = serde_json::from_str(&tam.doc("khoa_khach.json")).expect("JSON");
        so["khoa"][0]["pham_vi"] = json!([quyen]);
        tam.ghi("khoa_khach.json", &so);
    };
    dat_quyen("thiet_bi:doc");
    let st = cai(&tam, &goc, nhom).await;
    for id in ["light.tran", "fan.quat", "media_player.khach", "climate.ngu"] {
        let m = xem(&st, id).await;
        assert!(m["rui_ro"] == "ghi" && m["cho_xac_nhan"] == false, "{m}");
    }
    for id in ["switch.roi", "input_boolean.a", "cover.rem", "light.binh", "w2a.ghi_automation", "w2a.doc_automation"] {
        assert_eq!(xem(&st, id).await["rui_ro"], "nguy_hiem", "{id}");
    }
    let bat = json!({"hanh_dong": "bat"});
    let (d, oc) = (duong("light.tran", "/hanh-dong"), duong("switch.roi", "/hanh-dong"));
    assert_eq!(goi(&st, "POST", &d, None, bat.clone()).await.0, 401);
    assert_eq!(goi(&st, "POST", &d, Some(&khach), bat.clone()).await.0, 403, "khoá chỉ đọc không được bật đèn");
    assert_eq!(qt(&st, "POST", &oc, bat.clone()).await.0, 409, "ổ cắm vẫn phải duyệt từng lần");
    assert!(gia.lenh().is_empty());
    gia.0.lock().expect("khoá").se_doi = Some(("light.tran".into(), json!("on"), Instant::now()));
    let (ma, v) = qt(&st, "POST", &d, bat).await;
    assert!(ma == 200 && gia.lenh().len() == 1, "{v}");

    // Chưa biết máy nào là máy an ninh thì không mở sẵn thứ gì.
    let (goc, gia) = may_gia(may(), Duration::ZERO).await;
    gia.0.lock().expect("khoá").mat_khu = true;
    let tam = Tam::tao(&["home-assistant"]);
    let st = cai(&tam, &goc, nhom).await;
    let m = xem(&st, "light.tran").await;
    assert!(m["rui_ro"] == "nguy_hiem" && m["cho_xac_nhan"] == true, "{m}");
}

#[tokio::test]
async fn automation_tach_doc_ghi_va_chan_khoa_khach() {
    let (goc, gia) = may_gia(vec![tb("light.a", "Đèn thử", "on", json!({}))], Duration::ZERO).await;
    let tam = Tam::tao(&["home-assistant"]);
    let khach = khoa_khach(&tam);
    let mut so: Value = serde_json::from_str(&tam.doc("khoa_khach.json")).expect("JSON");
    so["khoa"][0]["pham_vi"] = json!(["thiet_bi:doc", "thiet_bi:ghi"]);
    tam.ghi("khoa_khach.json", &so);
    let st = cai(&tam, &goc, "light").await;
    let ban = json!({
        "alias": "Bản thử", "mode": "single",
        "triggers": [{"trigger": "state", "entity_id": "light.a", "to": "off"}],
        "conditions": [],
        "actions": [{"action": "light.turn_on", "target": {"entity_id": "light.a"}}],
    });
    for (id, nhom) in [("w2a.doc_automation", "doc"), ("w2a.ghi_automation", "ghi")] {
        xac_nhan(&st, id).await;
        assert_eq!(xem(&st, id).await["rui_ro_mac_dinh"], nhom);
    }
    for (id, viec, ts) in [
        ("w2a.doc_automation", "xem_automation", json!({})),
        ("w2a.doc_automation", "soan_automation", json!({"cau_hinh": ban})),
        ("w2a.ghi_automation", "luu_automation", json!({"cau_hinh": ban})),
        ("w2a.ghi_automation", "lui_automation", json!({"id": "a"})),
    ] {
        let d = duong(id, "/hanh-dong");
        let than = json!({"hanh_dong": viec, "tham_so": ts, "xac_nhan": true});
        assert_eq!(goi(&st, "POST", &d, None, than.clone()).await.0, 401, "{viec}");
        assert_eq!(goi(&st, "POST", &d, Some(&khach), than).await.0, 403, "{viec}");
    }
    assert_eq!(lam(&st, "w2a.doc_automation", "xem_automation", json!({})).await.0, 200);
    // Mức của từng thiết bị áp cho cả automation: đèn dùng ngay thì ghi được, quản trị nâng lên phải duyệt thì không.
    let soan = || lam(&st, "w2a.doc_automation", "soan_automation", json!({"cau_hinh": ban}));
    let bi_chan = |v: &Value| v.to_string().contains("nên automation không được điều khiển");
    let (ma, v) = soan().await;
    assert!(ma == 200 && !bi_chan(&v), "{v}");
    assert_eq!(qt(&st, "PUT", &duong("light.a", "/rui-ro"), json!({"rui_ro": "nguy_hiem"})).await.0, 200);
    let v = soan().await.1;
    assert!(bi_chan(&v), "{v}");
    let luu = || lam(&st, "w2a.ghi_automation", "luu_automation", json!({"cau_hinh": ban}));
    let v = luu().await.1;
    assert!(bi_chan(&v) && gia.0.lock().expect("khoá").automation.is_empty(), "{v}");
    assert_eq!(qt(&st, "PUT", &duong("light.a", "/rui-ro"), json!({"rui_ro": "ghi"})).await.0, 200);
    let v = luu().await.1;
    assert!(v["ok"] == true && gia.0.lock().expect("khoá").automation.len() == 1, "{v}");
    assert_ne!(lam(&st, "w2a.doc_automation", "luu_automation", json!({"cau_hinh": ban})).await.0, 200);
    assert!(gia.lenh().is_empty(), "không được ghi qua nhóm đọc hoặc khoá khách");
}

/// Danh sách theo đúng khuôn `/api/thiet-bi`, lấy qua API từ Home Assistant giả, mọi thiết bị thường đã được quản trị xác nhận.
async fn nha_gia() -> Vec<Map<String, Value>> {
    let sang = json!({"supported_color_modes": ["brightness"]});
    let may = vec![
        tb("light.tran", "Đèn trần", "off", sang.clone()),
        tb("light.bep", "Đèn bếp", "off", sang.clone()),
        tb("light.d1", "Đèn cầu thang 1", "off", json!({})),
        tb("light.d2", "Đèn cầu thang 2", "off", json!({})),
        tb("light.ngu", "Đèn ngủ", "off", sang),
        tb("fan.quat", "Quạt phòng khách", "off", json!({"supported_features": 1})),
        tb("climate.ngu", "Máy lạnh", "cool", json!({"min_temp": 16, "max_temp": 30, "supported_features": 385, "hvac_modes": ["off", "cool"]})),
        tb("cover.rem", "Rèm ban công", "open", json!({"supported_features": 15})),
        tb("cover.cua", "Cửa cuốn", "open", json!({"device_class": "garage"})),
        tb("media_player.khach", "Phòng khách", "idle", json!({})),
        tb("media_player.tivi", "Tivi", "on", json!({})),
        tb("switch.moi", "Ổ cắm mới", "off", json!({})),
        tb("switch.roi", "Ổ cắm rời", "off", json!({})),
        tb("sensor.bep", "Đèn bếp công suất", "5", json!({})),
    ];
    let (goc, _gia) = may_gia(may, Duration::ZERO).await;
    let tam = Tam::tao(&["home-assistant"]);
    let st = cai(&tam, &goc, "light,switch,fan,climate,cover,media_player").await;
    for id in ["light.tran", "light.bep", "light.d1", "light.d2", "light.ngu", "fan.quat", "climate.ngu", "cover.rem", "cover.cua",
        "media_player.khach", "media_player.tivi", "switch.roi"]
    {
        xac_nhan(&st, id).await;
    }
    let (ma, v) = qt(&st, "GET", "/api/thiet-bi", Value::Null).await;
    assert_eq!(ma, 200);
    let ds = v["thuc_the"].as_array().or_else(|| v["thiet_bi"].as_array()).expect("danh sách");
    ds.iter().map(|m| m.as_object().expect("mục").clone()).collect()
}

#[tokio::test]
async fn ha_rui_ro_van_khong_tu_mo_cua_van_hay_bat_cong_tac_ao() {
    let may = vec![
        tb("input_boolean.a", "Công tắc ảo", "off", json!({})),
        tb("valve.b", "Van thử", "closed", json!({})),
        tb("cover.c", "Cửa cuốn", "closed", json!({"device_class": "garage"})),
        tb("cover.d", "Cổng thử", "closed", json!({"device_class": "gate"})),
        tb("cover.e", "Cửa thử", "closed", json!({"device_class": "door"})),
        tb("cover.f", "Rèm thử", "closed", json!({"device_class": "curtain"})),
    ];
    let (goc, _gia) = may_gia(may, Duration::ZERO).await;
    let tam = Tam::tao(&["home-assistant"]);
    let st = cai(&tam, &goc, "input_boolean,valve,cover").await;
    for (id, cau) in [
        ("input_boolean.a", "bật công tắc ảo"),
        ("valve.b", "mở van thử"),
        ("cover.c", "mở cửa cuốn"),
        ("cover.d", "mở cổng thử"),
        ("cover.e", "mở cửa thử"),
        ("cover.f", "mở rèm thử"),
    ] {
        xac_nhan(&st, id).await;
        let mut muc = xem(&st, id).await.as_object().expect("thiết bị").clone();
        muc.insert("rui_ro_mac_dinh".into(), json!("ghi"));
        muc.insert("rui_ro".into(), json!("ghi"));
        assert_eq!(khop_cau(cau, &[muc]).is_some(), id == "cover.f", "{cau}");
    }
}

#[tokio::test]
async fn canh_va_bao_dong_phai_duyet_tung_lan_du_da_ha_rui_ro() {
    let may = vec![
        tb("scene.a", "Rời nhà", "unknown", json!({"entity_id": ["lock.c", "water_heater.d"]})),
        tb("alarm_control_panel.b", "Nhà", "armed_away", json!({})),
    ];
    let (goc, gia) = may_gia(may, Duration::ZERO).await;
    let tam = Tam::tao(&["home-assistant"]);
    let st = cai(&tam, &goc, "scene,alarm_control_panel").await;
    for (id, cau, viec) in [
        ("scene.a", "kích hoạt rời nhà", "kich_hoat"),
        ("alarm_control_panel.b", "tắt báo động nhà", "tat_che_do"),
        ("alarm_control_panel.b", "kích hoạt báo động nhà", "kich_hoat"),
    ] {
        xac_nhan(&st, id).await;
        let mut muc = xem(&st, id).await.as_object().expect("thiết bị").clone();
        assert_eq!(muc["rui_ro_mac_dinh"], "nguy_hiem", "{id}");
        muc.insert("rui_ro_mac_dinh".into(), json!("ghi"));
        muc.insert("rui_ro".into(), json!("ghi"));
        assert_eq!(khop_cau(cau, &[muc.clone()]), None, "{cau}");
        // Cùng câu và lời khai, chỉ bỏ miền bị chặn để kiểm câu thực sự khớp.
        muc.insert("loai".into(), json!("light"));
        assert_eq!(khop_cau(cau, &[muc]).map(|v| v.viec), Some(viec.to_string()), "{cau}");
    }
    assert!(gia.lenh().is_empty());
}

#[tokio::test]
async fn khop_cau_chi_chac_khi_moi_chu_deu_duoc_giai_thich() {
    let ds = nha_gia().await;
    let khop = |cau: &str| khop_cau(cau, &ds).map(|v| (v.thuc_the.trim_start_matches("home_assistant.").to_string(), v.viec, json!(v.tham_so)));
    for (cau, id, viec, ts) in [
        ("bật đèn bếp", "light.bep", "bat", json!({})),
        ("Tắt đèn bếp đi nhé!", "light.bep", "tat", json!({})),
        ("tat den bep", "light.bep", "tat", json!({})),
        ("Bắp ơi, bật giúp em cái đèn ngủ với", "light.ngu", "bat", json!({})),
        ("làm ơn tắt quạt", "fan.quat", "tat", json!({})),
        ("bật đèn trần phòng khách", "light.tran", "bat", json!({})),
        ("bật đèn trần ở phòng khách", "light.tran", "bat", json!({})),
        ("bật đèn cầu thang 2", "light.d2", "bat", json!({})),
        ("mở rèm ban công", "cover.rem", "mo", json!({})),
        ("đặt vị trí rèm ban công 30%", "cover.rem", "dat_vi_tri", json!({"muc": 30})),
        ("chỉnh sáng đèn bếp xuống 40 phần trăm", "light.bep", "chinh_sang", json!({"muc_sang": 40})),
        ("chỉnh độ sáng đèn bếp 40", "light.bep", "chinh_sang", json!({"muc_sang": 40})),
        ("đặt nhiệt độ máy lạnh 25 độ", "climate.ngu", "dat_nhiet_do", json!({"muc": 25})),
        ("đặt tốc độ quạt phòng khách lên 60", "fan.quat", "dat_toc_do", json!({"muc": 60})),
        ("đặt tốc độ quạt phòng khách 60%", "fan.quat", "dat_toc_do", json!({"muc": 60})),
        ("tạm dừng tivi", "media_player.tivi", "tam_dung", json!({})),
    ] {
        assert_eq!(khop(cau), Some((id.into(), viec.into(), ts)), "{cau}");
    }
    for cau in [
        // Phủ định, câu hỏi, điều kiện, hẹn giờ.
        "đừng tắt đèn bếp", "không bật đèn bếp", "không được không bật đèn bếp", "chưa bật đèn bếp", "bật đèn bếp chưa",
        "bật đèn bếp?", "bật đèn bếp được không", "đèn bếp bật à", "nếu tối thì bật đèn bếp", "bật đèn bếp khi có người",
        "bật đèn bếp 5 phút nữa", "bật đèn bếp lúc 7 giờ", "tắt đèn bếp sau 10 phút", "ai bật đèn bếp", "anh bật đèn bếp nhé",
        "đừng em ơi, tắt đèn bếp",
        "Bạn ơi, bật đèn bếp", "Khác ơi, tắt đèn bếp",
        "Khoan! Ơi, bật đèn bếp", "Khoan. Ơi, bật đèn bếp", "Khoan , ơi, bật đèn bếp",
        // Nhiều thiết bị, nhiều việc, không rõ thiết bị nào.
        "bật đèn", "tắt hết đèn", "bật đèn cầu thang", "bật đèn cầu thang 3", "bật đèn bếp và quạt", "bật đèn bếp tắt đèn ngủ",
        "tắt đèn phòng khách và tắt tiếng tivi", "bật đèn trần phòng ngủ", "tắt đèn đi ngủ", "tắt máy", "bật đèn nhà tắm",
        // Ca hỏng thật của bản cũ: loa tên «Phòng khách» bị gọi thay cho rèm; «mở tiếp», «tắt tiếng» bị hiểu thành bật, tắt.
        "mở rèm phòng khách", "mở tiếp tivi", "tắt tiếng tivi", "phát phòng khách nhạc trẻ", "bật chế độ ngủ cho máy lạnh",
        // Home Assistant từng bật máy điều hoà khi người ta nói bật đèn cùng tên phòng.
        "tắt đèn máy lạnh",
        // Số: thiếu, ngoài giới hạn, số lẻ, đơn vị khác, tăng giảm tương đối.
        "chỉnh sáng đèn bếp", "đặt nhiệt độ máy lạnh 45 độ", "đặt nhiệt độ máy lạnh 24.5 độ", "đặt nhiệt độ máy lạnh 25%",
        "đặt tốc độ quạt phòng khách mức 2", "chỉnh sáng đèn bếp 40 phút", "đặt nhiệt độ máy lạnh thêm 2 độ", "đặt nhiệt độ máy lạnh 25 độ lúc 7 giờ",
        "đặt tốc độ quạt phòng khách 60 độ", "đặt tốc độ quạt phòng khách 60 quạt", "chỉnh sáng đèn bếp 40 sáng",
        "đặt nhiệt độ máy lạnh 25 nhiệt", "đặt tốc độ quạt phòng khách %60", "đặt tốc độ quạt phòng khách 60%%",
        // Cần AI điền chữ; việc nguy hiểm; thiết bị chưa được xác nhận; câu trống.
        "chọn chế độ máy lạnh", "mở cửa cuốn", "bật ổ cắm mới", "bật ổ cắm rời", "", "bật", "đèn bếp",
    ] {
        assert_eq!(khop(cau), None, "{cau}");
    }
    // Hết thiết bị tranh thì «bật đèn» đủ rõ, miễn phần tên không nhắc tới chỉ là tên chỗ.
    let mot = |id: &str| ds.iter().filter(|m| m["id"].as_str().is_some_and(|i| i.ends_with(id))).cloned().collect::<Vec<_>>();
    assert!(khop_cau("bật quạt", &mot("fan.quat")).is_some() && khop_cau("bật đèn", &mot("light.bep")).is_none(), "«bếp» không có ở khu");
    // Cảm biến chỉ đọc trùng tên vẫn làm câu mơ hồ.
    let mut cam_bien = mot("sensor.bep");
    assert!(cam_bien[0]["tinh_nang"].as_array().is_some_and(Vec::is_empty));
    cam_bien[0].insert("ten".into(), json!("Đèn bếp"));
    let trung_ten = [mot("light.bep"), cam_bien].concat();
    assert_eq!(khop_cau("bật đèn bếp", &trung_ten), None);
    assert_eq!(khop_cau("tắt đèn bếp", &trung_ten), None);
    let mut den = mot("light.bep");
    den[0].insert("khu".into(), json!("Phòng khách"));
    assert_eq!(khop_cau("bật đèn ở bếp", &den), None);
    assert_eq!(khop_cau("bật đèn bếp ở khách", &den), None);
    assert!(khop_cau("bật đèn bếp ở phòng khách", &den).is_some());
    den[0].insert("khu".into(), json!("Bếp"));
    assert!(khop_cau("bật đèn ở bếp", &den).is_some());
    assert_eq!(khop_cau("bật đèn ở ở bếp", &den), None);
    den[0].insert("ten".into(), json!("Đèn phòng khách"));
    assert_eq!(khop_cau("bật đèn bếp phòng khách", &den), None);
    assert_eq!(khop_cau("bật đèn phòng bếp khách", &den), None);
    assert_eq!(khop_cau("bật đèn khách phòng ở bếp", &den), None);
    assert!(khop_cau("bật đèn phòng khách ở bếp", &den).is_some());
    assert!(khop_cau("bật đèn phòng khách bếp", &den).is_some());
    // Dù đã xác nhận và hạ mức rủi ro, không tự cấp điện cho tải chưa biết.
    let mut o_cam = mot("switch.roi");
    o_cam[0].insert("rui_ro_mac_dinh".into(), json!("ghi"));
    o_cam[0].insert("rui_ro".into(), json!("ghi"));
    assert_eq!(khop_cau("bật ổ cắm rời", &o_cam), None);
    // Thiết bị do máy chủ ngoài khai thì không bao giờ đi đường tắt, nhưng vẫn làm câu thành không chắc.
    let mut ngoai = mot("light.bep");
    ngoai[0].insert("thuoc_tinh".into(), json!({"nguon_ngoai": true}));
    assert_eq!(khop_cau("bật đèn bếp", &ngoai), None);
    ngoai[0].insert("id".into(), json!("ngoai.den"));
    assert_eq!(khop_cau("bật đèn bếp", &[ngoai, ds.clone()].concat()), None);
}

/// Quản trị đặt thắng lời Home Assistant; không hỏi được Home Assistant thì theo loại.
#[tokio::test]
async fn lo_dien_theo_quan_tri_roi_home_assistant_roi_loai() {
    let nha = || vec![
        tb("light.a", "Đèn A", "on", json!({})),
        tb("light.b", "Đèn B", "on", json!({})),
        tb("light.chi_alexa", "Đèn C", "on", json!({})),
        tb("sensor.pin", "Pin", "80", json!({"device_class": "battery"})),
        tb("sensor.nong", "Nhiệt độ", "20", json!({"device_class": "temperature"})),
    ];
    let lo = async |st: &AppState, id: &str| xem(st, id).await["lo_dien"].clone();
    let (goc, _gia) = may_gia(nha(), Duration::ZERO).await;
    let tam = Tam::tao(&["home-assistant"]);
    let st = cai(&tam, &goc, "light").await;
    for (id, co) in [("light.a", true), ("light.b", true), ("light.chi_alexa", true), ("sensor.pin", false), ("sensor.nong", true)] {
        assert_eq!(lo(&st, id).await, co, "không hỏi được: {id}");
    }

    let (goc, gia) = may_gia(nha(), Duration::ZERO).await;
    gia.0.lock().expect("khoá").lo = Some(vec!["light.a".into(), "sensor.pin".into()]);
    let tam = Tam::tao(&["home-assistant"]);
    let khach = khoa_khach(&tam);
    let mut so: Value = serde_json::from_str(&tam.doc("khoa_khach.json")).expect("JSON");
    so["khoa"][0]["pham_vi"] = json!(["thiet_bi:doc", "thiet_bi:ghi"]);
    tam.ghi("khoa_khach.json", &so);
    let st = cai(&tam, &goc, "light").await;
    for (id, co) in [("light.a", true), ("light.b", false), ("light.chi_alexa", false), ("sensor.pin", true), ("sensor.nong", false)] {
        assert_eq!(lo(&st, id).await, co, "theo Home Assistant: {id}");
    }

    let d = duong("light.b", "/lo-dien");
    assert_eq!(goi(&st, "PUT", &d, None, json!({"lo_dien": true})).await.0, 401);
    assert_eq!(goi(&st, "PUT", &d, Some(&khach), json!({"lo_dien": true})).await.0, 403);
    assert_eq!(qt(&st, "PUT", &d, json!({"lo_dien": "true"})).await.0, 400);
    assert_eq!(qt(&st, "PUT", &duong("light.khong_co", "/lo-dien"), json!({"lo_dien": true})).await.0, 404);
    assert_eq!(lo(&st, "light.b").await, false);
    let truoc = xem(&st, "light.b").await;
    assert_eq!(qt(&st, "PUT", &d, json!({"lo_dien": true})).await.0, 200);
    let sau = xem(&st, "light.b").await;
    assert_eq!(sau["lo_dien"], true);
    assert_eq!((&sau["rui_ro"], &sau["cho_xac_nhan"]), (&truoc["rui_ro"], &truoc["cho_xac_nhan"]), "lộ diện không đổi quyền");
    assert_eq!(qt(&st, "PUT", &d, json!({"lo_dien": null})).await.0, 200);
    assert_eq!(lo(&st, "light.b").await, false, "bỏ lựa chọn thì theo lại Home Assistant");
}
