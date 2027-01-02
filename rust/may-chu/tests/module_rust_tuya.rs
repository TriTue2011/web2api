#![forbid(unsafe_code)]
//! tuya và khoa-cua chạy bằng Rust. Đám mây và thiết bị trong mạng nhà đều là đồ GIẢ trên 127.0.0.1; đám mây giả tự tính lại
//! chữ ký, thiết bị giả tự đóng mở khung, cả hai viết riêng ở đây chứ không gọi mã của module.

mod chung_module;

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use aes_gcm::aes::Aes128;
use aes_gcm::aes::cipher::{Block, BlockDecrypt, BlockEncrypt, KeyInit};
use axum::body::Bytes;
use axum::extract::State;
use axum::http::{HeaderMap, Method, StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use axum::{Json, Router};
use chung_module::{Tam, goi, khoa_khach, qt};
use hmac::{Hmac, Mac};
use may_chu::kho_web::bam_sha256;
use serde_json::{Value, json};
use sha2::Sha256;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

const ID: &str = "access-id-gia";
const BI_MAT: &str = "access-secret-gia-khong-that";
const KHOA_LAN: &str = "khoa-lan-gia-016";

#[derive(Clone, Default)]
struct May {
    goi: Arc<Mutex<Vec<(String, String)>>>,
    tat: Arc<AtomicBool>,
    khoa_mo: Arc<AtomicBool>,
    /// Thu token đang dùng: lượt kế tiếp trả 1010.
    thu_token: Arc<AtomicBool>,
    loi_dac_ta: Arc<AtomicBool>,
    qua_trang: Arc<AtomicBool>,
    treo_danh_sach: Arc<AtomicBool>,
    giu_danh_sach: Arc<AtomicBool>,
    da_hoi_danh_sach: Arc<tokio::sync::Notify>,
    tra_danh_sach: Arc<tokio::sync::Notify>,
    tat1_len_mang: Arc<AtomicBool>,
    den1_ngoai_tuyen: Arc<AtomicBool>,
    den1_diem_dau_thieu_dp: Arc<AtomicBool>,
    nhiet1_tra_cham: Arc<AtomicBool>,
    loi_dac_ta_den1: Arc<AtomicBool>,
    giu_dac_ta_tat1: Arc<AtomicBool>,
    da_hoi_dac_ta: Arc<tokio::sync::Notify>,
    tra_dac_ta: Arc<tokio::sync::Notify>,
    giu_doc: Arc<AtomicBool>,
    da_doc: Arc<tokio::sync::Notify>,
    tra_doc: Arc<tokio::sync::Notify>,
}

impl May {
    fn lan(&self, chua: &str) -> Vec<String> {
        self.goi.lock().expect("khoá").iter().filter(|g| g.0.contains(chua)).map(|g| g.1.clone()).collect()
    }
}

fn chu(h: &HeaderMap, k: &str) -> String {
    h.get(k).and_then(|v| v.to_str().ok()).unwrap_or("").to_string()
}

async fn dam_may(State(g): State<May>, m: Method, uri: Uri, h: HeaderMap, b: Bytes) -> Response {
    let duong = uri.to_string();
    g.goi.lock().expect("khoá").push((format!("{m} {duong}"), String::from_utf8_lossy(&b).into_owned()));
    if g.tat.load(Ordering::SeqCst) {
        return StatusCode::BAD_GATEWAY.into_response();
    }
    let token = chu(&h, "access_token");
    let mut mac = <Hmac<Sha256> as Mac>::new_from_slice(BI_MAT.as_bytes()).expect("khoá");
    mac.update(format!("{ID}{token}{}{m}\n{}\n\n{duong}", chu(&h, "t"), bam_sha256(&b)).as_bytes());
    let dung: String = mac.finalize().into_bytes().iter().map(|b| format!("{b:02X}")).collect();
    if chu(&h, "sign") != dung || chu(&h, "client_id") != ID {
        return Json(json!({"success": false, "code": 1004, "msg": "sign invalid"})).into_response();
    }
    let kq = |v: Value| Json(json!({"success": true, "result": v})).into_response();
    if uri.path() == "/v1.0/token" {
        g.thu_token.store(false, Ordering::SeqCst);
        return kq(json!({"access_token": "token-gia", "expire_time": u64::MAX}));
    }
    if token != "token-gia" || g.thu_token.load(Ordering::SeqCst) {
        return Json(json!({"success": false, "code": 1010, "msg": "token invalid"})).into_response();
    }
    let tb = |id: &str, ten: &str, nganh: &str, bat: bool| json!({"id": id, "name": ten, "category": nganh, "is_online": bat});
    if uri.path() == "/v2.0/cloud/thing/device" && g.giu_danh_sach.swap(false, Ordering::SeqCst) {
        g.da_hoi_danh_sach.notify_one();
        g.tra_danh_sach.notified().await;
    }
    if uri.path() == "/v1.0/devices/tat1/specifications" && g.giu_dac_ta_tat1.swap(false, Ordering::SeqCst) {
        g.da_hoi_dac_ta.notify_one();
        g.tra_dac_ta.notified().await;
    }
    match uri.path() {
        "/v2.0/cloud/thing/device" if g.treo_danh_sach.load(Ordering::SeqCst) => std::future::pending().await,
        "/v2.0/cloud/thing/device" if g.qua_trang.load(Ordering::SeqCst) => {
            let trang = g.lan("/cloud/thing/device?").len();
            kq(json!({"last_row_key": format!("trang{trang}"), "list": [tb(&format!("den{trang}"), "Đèn", "dj", true)]}))
        }
        "/v2.0/cloud/thing/device" if !duong.contains("last_row_key") => kq(json!({"last_row_key": "trang2", "list": [
            tb("den1", "Đèn\u{7} bàn", "dj", !g.den1_ngoai_tuyen.load(Ordering::SeqCst)), tb("khoa1", "Khoá", "jtmspro", true), tb("nong1", "Bình", "rs", true),
            tb("../x", "Mã lạ", "dj", true)]})),
        "/v2.0/cloud/thing/device" => kq(json!({"list": [tb("nhiet1", "Nhiệt", "wsdcg", true), tb("la1", "Lạ", "xyz", true),
            tb("tat1", "Đèn tắt", "dj", g.tat1_len_mang.load(Ordering::SeqCst))]})),
        "/v1.0/devices/den1/specifications" if g.loi_dac_ta_den1.load(Ordering::SeqCst) => StatusCode::BAD_GATEWAY.into_response(),
        "/v1.0/devices/nhiet1/specifications" if g.loi_dac_ta.load(Ordering::SeqCst) => StatusCode::BAD_GATEWAY.into_response(),
        p if p.ends_with("/specifications") => {
            let cong_tac = json!({"code": "switch_led", "type": "Boolean", "values": "{}", "dp_id": 20});
            let sang = json!({"code": "bright", "type": "Integer", "dp_id": 22,
                "values": "{\"min\":0,\"max\":1000,\"scale\":1,\"unit\":\"%\"}"});
            let che_do = json!({"code": "mode", "type": "Enum", "values": "{\"range\":[\"white\",\"colour\"]}"});
            let nhiet = json!({"code": "va_temperature", "type": "Integer", "values": "{\"min\":-200,\"max\":600,\"scale\":1,\"unit\":\"℃\"}"});
            kq(if p.contains("nhiet1") {
                json!({"functions": [], "status": [nhiet]})
            } else if p.contains("den1/") && g.den1_diem_dau_thieu_dp.load(Ordering::SeqCst) {
                json!({"functions": [cong_tac.clone(), sang, che_do.clone()], "status": [che_do, cong_tac]})
            } else {
                json!({"functions": [cong_tac.clone(), sang, che_do], "status": [cong_tac]})
            })
        }
        "/v2.0/cloud/thing/nhiet1/shadow/properties" => {
            if g.nhiet1_tra_cham.load(Ordering::SeqCst) {
                tokio::time::sleep(std::time::Duration::from_millis(2300)).await;
            }
            kq(json!({"properties": [{"code": "va_temperature", "value": 253}]}))
        }
        "/v2.0/cloud/thing/khoa1/shadow/properties" => {
            kq(json!({"properties": [{"code": "lock_motor_state", "value": g.khoa_mo.load(Ordering::SeqCst)}]}))
        }
        "/v2.0/cloud/thing/den1/shadow/properties" if g.giu_doc.swap(false, Ordering::SeqCst) => {
            g.da_doc.notify_one();
            g.tra_doc.notified().await;
            kq(json!({"properties": [{"code": "switch_led", "value": false}]}))
        }
        p if p.ends_with("/shadow/properties") => kq(json!({"properties": [{"code": "switch_led", "value": true}]})),
        "/v1.0/devices/den1" => kq(json!({"id": "den1", "local_key": KHOA_LAN})),
        "/v1.0/devices/khoa1/door-lock/open-logs" => kq(json!({"logs": [
            {"time": 1_700_000_000_000_i64, "status": {"code": "unlock_fingerprint", "value": 11}},
            {"time": 1_700_000_003_000_i64, "status": {"code": "unlock_fingerprint", "value": "11"}},
            {"time": 1_700_000_900_000_i64, "status": {"code": "unlock_card", "value": "2"}, "nick_name": "Bà"}]})),
        "/v1.0/devices/khoa1/door-lock/password-ticket" => kq(json!({"ticket_id": "ve-gia"})),
        "/v1.0/devices/khoa1/door-lock/password-free/open-door" => {
            g.khoa_mo.store(true, Ordering::SeqCst);
            kq(json!(true))
        }
        p if p.ends_with("/commands") => kq(json!(true)),
        _ => Json(json!({"success": false, "code": 1106, "msg": "permission deny"})).into_response(),
    }
}

async fn may_gia() -> (String, May) {
    let g = May::default();
    let nghe = tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("mở cổng");
    let goc = format!("http://{}", nghe.local_addr().expect("cổng"));
    let app = Router::new().fallback(dam_may).with_state(g.clone());
    tokio::spawn(async move { axum::serve(nghe, app).await });
    (goc, g)
}

/// Thiết bị giả bản 3.3: công tắc ở điểm 20. Trả cổng và các lệnh đặt đã nhận.
async fn thiet_bi_gia(khoa: &'static str) -> (u16, Arc<Mutex<Vec<Value>>>) {
    thiet_bi_tra(khoa, 0).await
}

async fn thiet_bi_tra(khoa: &'static str, ma_tra: u32) -> (u16, Arc<Mutex<Vec<Value>>>) {
    fn crc(b: &[u8]) -> u32 {
        let mut c = u32::MAX;
        for x in b {
            c ^= u32::from(*x);
            for _ in 0..8 {
                c = if c & 1 == 1 { c >> 1 ^ 0xEDB8_8320 } else { c >> 1 };
            }
        }
        !c
    }
    let nghe = tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("mở cổng");
    let cong = nghe.local_addr().expect("cổng").port();
    let nhan = Arc::new(Mutex::new(Vec::new()));
    let (ghi, bat) = (nhan.clone(), Arc::new(AtomicBool::new(false)));
    tokio::spawn(async move {
        while let Ok((mut s, _)) = nghe.accept().await {
            let mut b = vec![0_u8; 16];
            if s.read_exact(&mut b).await.is_err() {
                continue;
            }
            let n = 16 + u32::from_be_bytes(b[12..16].try_into().expect("độ dài")) as usize;
            b.resize(n, 0);
            s.read_exact(&mut b[16..]).await.expect("đủ khung");
            let c = Aes128::new_from_slice(khoa.as_bytes()).expect("khoá");
            let lenh = b[11];
            let dau = if lenh == 7 {
                assert_eq!(&b[16..19], b"3.3");
                assert_eq!(&b[19..31], &[0; 12]);
                31
            } else {
                assert_eq!(lenh, 10);
                assert_ne!(&b[16..19], b"3.3", "DP_QUERY không có đầu phiên bản");
                16
            };
            let mut than = b[dau..n - 8].to_vec();
            assert!(!than.is_empty() && than.len().is_multiple_of(16), "thân phải gồm các khối AES");
            than.chunks_exact_mut(16).for_each(|k| c.decrypt_block(Block::<Aes128>::from_mut_slice(k)));
            than.truncate(than.len() - usize::from(than[than.len() - 1]).min(16));
            let mut tra = vec![0_u8; 4];
            // Khoá lệch thì thiết bị thật không hiểu; ở đây trả thân mã hoá bằng khoá của nó.
            if lenh == 7 {
                if let Ok(v) = serde_json::from_slice::<Value>(&than) {
                    if ma_tra == 0 {
                        bat.store(v["dps"]["20"] == json!(true), Ordering::SeqCst);
                    } else {
                        tra = ma_tra.to_be_bytes().to_vec();
                        tra.extend_from_slice(b"{\"error\":\"tu-choi\"}");
                    }
                    ghi.lock().expect("khoá").push(v["dps"].clone());
                }
            } else {
                let mut ro = json!({"dps": {"22": 500, "20": bat.load(Ordering::SeqCst)}}).to_string().into_bytes();
                let dem = 16 - ro.len() % 16;
                ro.extend(std::iter::repeat_n(dem as u8, dem));
                ro.chunks_exact_mut(16).for_each(|k| c.encrypt_block(Block::<Aes128>::from_mut_slice(k)));
                tra.extend(ro);
            }
            let mut k = Vec::new();
            for n in [0x55AA, 1, u32::from(lenh), tra.len() as u32 + 8] {
                k.extend(n.to_be_bytes());
            }
            k.extend(tra);
            k.extend(crc(&k).to_be_bytes());
            k.extend(0xAA55_u32.to_be_bytes());
            // Cắt đôi khung để chắc bên nhận biết gom.
            let _ = s.write_all(&k[..10]).await;
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            let _ = s.write_all(&k[10..]).await;
        }
    });
    (cong, nhan)
}

fn cau_hinh_tuya(goc: &str, them: Value) -> Value {
    let mut c = json!({"access_id": ID, "access_secret": BI_MAT, "goc_thu": goc, "cho_phep_dieu_khien": "bat"});
    for (k, v) in them.as_object().expect("đối tượng") {
        c[k] = v.clone();
    }
    json!({"cau_hinh": c})
}

async fn lam(st: &may_chu::AppState, id: &str, hd: &str, ts: Value) -> (u16, Value) {
    let than = json!({"hanh_dong": hd, "tham_so": ts, "xac_nhan": true});
    qt(st, "POST", &format!("/api/thiet-bi/{id}/hanh-dong"), than).await
}

async fn xem(st: &may_chu::AppState, id: &str) -> Value {
    qt(st, "GET", &format!("/api/thiet-bi/{id}"), Value::Null).await.1
}

#[tokio::test]
async fn tuya_qua_dam_may_dung_chu_ky_dung_so_va_khong_dong_toi_khoa_cua() {
    let (goc, may) = may_gia().await;
    let tam = Tam::tao(&["tuya"]);
    let st = tam.trang_thai();
    let cai = "/api/modules/tuya/cai";
    let (ma, v) = qt(&st, "POST", cai, cau_hinh_tuya(&goc, json!({"access_secret": "sai-khoa-zzzz"}))).await;
    assert!(ma == 400 && v["loi"].as_str().is_some_and(|l| l.contains("chữ ký") && !l.contains("zzzz")), "{v}");
    assert_eq!(qt(&st, "POST", cai, cau_hinh_tuya(&goc, json!({"vung": "sao-hoa"}))).await.0, 400);
    assert_eq!(qt(&st, "POST", cai, cau_hinh_tuya(&goc, json!({}))).await.0, 200);
    assert!(!tam.doc("modules.json").contains(BI_MAT));

    let (_, v) = qt(&st, "GET", "/api/thiet-bi", Value::Null).await;
    let s = v.to_string();
    assert!(s.contains("tuya.den1") && s.contains("tuya.nhiet1") && s.contains("Đèn bàn"), "hai trang, tên sạch: {v}");
    assert!(!s.contains("../x"));
    for id in ["khoa1", "nong1", "la1", "nhiet1"] {
        let v = xem(&st, &format!("tuya.{id}")).await;
        assert!(v.to_string().contains("\"tinh_nang\":[]"), "{id} không được có hành động: {v}");
        assert_ne!(lam(&st, &format!("tuya.{id}"), "bat_switch_led", json!({})).await.0, 200);
    }
    assert!(xem(&st, "tuya.nhiet1").await.to_string().contains("\"gia_tri\":25.3"));
    // Đặc tả khoá ghi switch_led nhưng thuộc tính trả lock_motor_state: vẫn đọc được trạng thái.
    let v_khoa = xem(&st, "tuya.khoa1").await.to_string();
    assert!(v_khoa.contains("\"gia_tri\":\"off\"") && v_khoa.contains("\"hop_le\":true"), "{v_khoa}");
    assert!(xem(&st, "tuya.tat1").await.to_string().contains("ngoại tuyến"));

    assert_eq!(qt(&st, "POST", "/api/thiet-bi/tuya.den1/xac-nhan", json!({})).await.0, 200);
    may.thu_token.store(true, Ordering::SeqCst);
    let (ma, v) = lam(&st, "tuya.den1", "dat_bright", json!({"gia_tri": 25.5})).await;
    assert_eq!(ma, 200, "token bị thu thì xin lại: {v}");
    assert_eq!(may.lan("/commands").last().expect("lệnh"), &json!({"commands": [{"code": "bright", "value": 255}]}).to_string());
    let so = may.lan("/commands").len();
    for (hd, gt) in [("dat_bright", json!(100.1)), ("dat_bright", json!(-1)), ("dat_bright", json!(1.23)), ("dat_mode", json!("la"))] {
        assert_ne!(lam(&st, "tuya.den1", hd, json!({"gia_tri": gt})).await.0, 200, "{hd} {gt}");
    }
    assert_eq!(may.lan("/commands").len(), so);

    // Tắt điều khiển: không còn hành động nào.
    assert_eq!(qt(&st, "POST", cai, cau_hinh_tuya(&goc, json!({"cho_phep_dieu_khien": "tat"}))).await.0, 200);
    assert_ne!(lam(&st, "tuya.den1", "bat_switch_led", json!({})).await.0, 200);
}

#[tokio::test]
async fn tuya_loi_dac_ta_khong_cong_bo_so_tho_va_hoi_lai_duoc() {
    let (goc, may) = may_gia().await;
    may.loi_dac_ta.store(true, Ordering::SeqCst);
    let tam = Tam::tao(&["tuya"]);
    let st = tam.trang_thai();
    assert_eq!(qt(&st, "POST", "/api/modules/tuya/cai", cau_hinh_tuya(&goc, json!({}))).await.0, 200);
    let v = xem(&st, "tuya.nhiet1").await.to_string();
    assert!(v.contains("\"hop_le\":false") && !v.contains("\"gia_tri\":253"), "{v}");
    assert!(!may.lan("/nhiet1/specifications").is_empty());
    may.loi_dac_ta.store(false, Ordering::SeqCst);
    let v = xem(&st, "tuya.nhiet1").await.to_string();
    assert!(v.contains("\"gia_tri\":25.3") && v.contains("\"hop_le\":true"), "{v}");
}

#[tokio::test]
async fn tuya_con_con_tro_o_trang_cuoi_van_cai_duoc_phan_da_tai() {
    let (goc, may) = may_gia().await;
    may.qua_trang.store(true, Ordering::SeqCst);
    let tam = Tam::tao(&["tuya"]);
    let st = tam.trang_thai();
    let (ma, v) = qt(&st, "POST", "/api/modules/tuya/cai", cau_hinh_tuya(&goc, json!({}))).await;
    assert_eq!(may.lan("/cloud/thing/device?").len(), 25);
    assert_eq!(ma, 200, "danh sách bị cắt vẫn cài được phần đã tải: {v}");
    assert!(tam.doc("modules.json").contains(ID));
    let (_, v) = qt(&st, "GET", "/api/thiet-bi", Value::Null).await;
    assert!(v.to_string().contains("tuya.den1"), "thiết bị đã tải vẫn dùng được: {v}");
}

#[tokio::test]
async fn tuya_cham_tran_trang_phai_canh_bao_danh_sach_bi_cat() {
    struct CanhBao(Arc<AtomicBool>);

    impl tracing::Subscriber for CanhBao {
        fn enabled(&self, m: &tracing::Metadata<'_>) -> bool {
            *m.level() == tracing::Level::WARN
        }

        fn new_span(&self, _: &tracing::span::Attributes<'_>) -> tracing::span::Id {
            tracing::span::Id::from_u64(1)
        }

        fn record(&self, _: &tracing::span::Id, _: &tracing::span::Record<'_>) {}
        fn record_follows_from(&self, _: &tracing::span::Id, _: &tracing::span::Id) {}
        fn enter(&self, _: &tracing::span::Id) {}
        fn exit(&self, _: &tracing::span::Id) {}

        fn event(&self, e: &tracing::Event<'_>) {
            e.record(&mut |truong: &tracing::field::Field, v: &dyn std::fmt::Debug| {
                if truong.name() == "message" && format!("{v:?}").contains("tuya: danh sách thiết bị bị cắt") {
                    self.0.store(true, Ordering::SeqCst);
                }
            });
        }
    }

    let (goc, may) = may_gia().await;
    let tam = Tam::tao(&["tuya"]);
    let st = tam.trang_thai();
    let bao = Arc::new(AtomicBool::new(false));
    let _giu = tracing::subscriber::set_default(CanhBao(bao.clone()));
    let cai = "/api/modules/tuya/cai";
    assert_eq!(qt(&st, "POST", cai, cau_hinh_tuya(&goc, json!({}))).await.0, 200);
    assert!(!bao.load(Ordering::SeqCst), "đã tải hết thì không cảnh báo");
    may.qua_trang.store(true, Ordering::SeqCst);
    assert_eq!(qt(&st, "POST", cai, cau_hinh_tuya(&goc, json!({}))).await.0, 200);
    assert!(bao.load(Ordering::SeqCst), "còn con trỏ ở trần trang phải cảnh báo");
}

#[tokio::test]
async fn tuya_doc_cu_ve_sau_lenh_khong_ghi_lai_dem() {
    let (goc, may) = may_gia().await;
    let tam = Tam::tao(&["tuya"]);
    let st = tam.trang_thai();
    assert_eq!(qt(&st, "POST", "/api/modules/tuya/cai", cau_hinh_tuya(&goc, json!({}))).await.0, 200);
    assert_eq!(qt(&st, "POST", "/api/thiet-bi/tuya.den1/xac-nhan", json!({})).await.0, 200);
    assert_eq!(lam(&st, "tuya.den1", "tat_switch_led", json!({})).await.0, 200);
    may.giu_doc.store(true, Ordering::SeqCst);
    let bat = async {
        tokio::time::timeout(std::time::Duration::from_secs(2), may.da_doc.notified()).await.expect("đã lấy trạng thái cũ");
        let kq = lam(&st, "tuya.den1", "bat_switch_led", json!({})).await;
        may.tra_doc.notify_one();
        assert_eq!(kq.0, 200);
    };
    let (cu, ()) = tokio::join!(xem(&st, "tuya.den1"), bat);
    assert!(cu.to_string().contains("\"gia_tri\":\"off\""), "{cu}");
    let so = may.lan("/den1/shadow/properties").len();
    let moi = xem(&st, "tuya.den1").await;
    assert!(moi.to_string().contains("\"gia_tri\":\"on\""), "{moi}");
    assert!(may.lan("/den1/shadow/properties").len() > so);
}

#[tokio::test]
async fn tuya_trong_mang_nha_di_truoc_va_nganh_tu_khai_khong_mo_duoc_khoa() {
    let (goc, may) = may_gia().await;
    let (cong, nhan) = thiet_bi_gia(KHOA_LAN).await;
    let tam = Tam::tao(&["tuya"]);
    let st = tam.trang_thai();
    let cai = "/api/modules/tuya/cai";
    let tb = |id: &str| json!({"id": id, "ip": "127.0.0.1", "cong": cong, "nganh": "dj", "ten": "Tại nhà"});
    let lan = |ds: Value| json!({"thiet_bi_lan": ds.to_string()});

    for (ip, ghi_chu) in [("8.8.8.8", "ngoài nhà"), ("den.example", "không phải IP")] {
        let ds = json!([{"id": "den1", "ip": ip}]);
        assert_eq!(qt(&st, "POST", cai, cau_hinh_tuya(&goc, lan(ds))).await.0, 400, "{ghi_chu}");
    }
    // khoa1 tự khai là đèn, nhưng đám mây nói là khoá cửa.
    assert_eq!(qt(&st, "POST", cai, cau_hinh_tuya(&goc, lan(json!([tb("den1"), tb("khoa1")])))).await.0, 200);
    let v = xem(&st, "tuya.khoa1").await;
    assert!(v.to_string().contains("\"tinh_nang\":[]") && v.to_string().contains("nguy_hiem"), "{v}");

    assert_eq!(qt(&st, "POST", "/api/thiet-bi/tuya.den1/xac-nhan", json!({})).await.0, 200);
    assert!(xem(&st, "tuya.den1").await.to_string().contains("\"gia_tri\":\"off\""));
    let (ma, v) = lam(&st, "tuya.den1", "bat_switch_led", json!({})).await;
    assert_eq!(ma, 200, "{v}");
    assert_eq!(*nhan.lock().expect("khoá"), [json!({"20": true})]);
    assert!(may.lan("/commands").is_empty(), "đi trong nhà thì không gọi đám mây");
    assert!(xem(&st, "tuya.den1").await.to_string().contains("\"gia_tri\":\"on\""), "đọc lại sau khi ra lệnh");
    // Lệnh không có số điểm thì đi đám mây.
    assert_eq!(lam(&st, "tuya.den1", "dat_mode", json!({"gia_tri": "white"})).await.0, 200);
    assert_eq!(may.lan("/commands").len(), 1);

    // Khởi động lại đúng lúc mất đám mây: ngành tự khai chưa được xác nhận, không điều khiển được gì.
    may.tat.store(true, Ordering::SeqCst);
    let st = tam.trang_thai();
    for id in ["tuya.den1", "tuya.khoa1"] {
        assert!(xem(&st, id).await.to_string().contains("\"tinh_nang\":[]"), "{id}");
    }

    // Chỉ dùng mạng nhà, khoá sai rồi khoá đúng.
    let tam = Tam::tao(&["tuya"]);
    let st = tam.trang_thai();
    let mut den9 = tb("den9");
    den9["diem"] = json!([{"code": "1", "dp_id": 1, "type": "Boolean"}]);
    let rieng = |k: &str| json!({"cau_hinh": {"thiet_bi_lan": json!([den9]).to_string(), "local_key_lan": [k], "cho_phep_dieu_khien": "bat"}});
    let (ma, v) = qt(&st, "POST", cai, rieng("khoa-lan-SAI-016")).await;
    assert!(ma == 400 && v["loi"].as_str().is_some_and(|l| l.contains("local key") && !l.contains("SAI")), "{v}");
    let (ma, v) = qt(&st, "POST", cai, rieng(KHOA_LAN)).await;
    assert_eq!(ma, 200, "{v}");
    assert!(!tam.doc("modules.json").contains(KHOA_LAN));
    assert!(xem(&st, "tuya.den9").await.to_string().contains("bat_1"));
}

#[tokio::test]
async fn tuya_lan_khai_diem_20_de_doc_va_dieu_khien() {
    let (cong, nhan) = thiet_bi_gia(KHOA_LAN).await;
    let tam = Tam::tao(&["tuya"]);
    let st = tam.trang_thai();
    let ds = json!([{"id": "den20", "ip": "127.0.0.1", "cong": cong, "nganh": "dj",
        "diem": [{"code": "den", "dp_id": 20, "type": "Boolean"},
                 {"code": "sang", "dp_id": 22, "type": "Integer", "values": "{\"min\":0,\"max\":1000,\"scale\":1}"}]}]);
    let cai = |bat: &str| json!({"cau_hinh": {"thiet_bi_lan": ds.to_string(), "local_key_lan": [KHOA_LAN], "cho_phep_dieu_khien": bat}});
    let duong = "/api/modules/tuya/cai";
    assert_eq!(qt(&st, "POST", duong, cai("bat")).await.0, 200);
    let v = xem(&st, "tuya.den20").await.to_string();
    assert!(v.contains("bat_den") && v.contains("dat_sang") && !v.contains("bat_1"), "{v}");
    assert!(v.contains("\"gia_tri\":\"off\""), "{v}");
    assert_eq!(qt(&st, "POST", "/api/thiet-bi/tuya.den20/xac-nhan", json!({})).await.0, 200);
    assert_ne!(lam(&st, "tuya.den20", "bat_1", json!({})).await.0, 200);
    assert_eq!(lam(&st, "tuya.den20", "bat_den", json!({})).await.0, 200);
    assert!(xem(&st, "tuya.den20").await.to_string().contains("\"gia_tri\":\"on\""));
    assert_eq!(lam(&st, "tuya.den20", "dat_sang", json!({"gia_tri": 25.5})).await.0, 200);
    assert_eq!(*nhan.lock().expect("khoá"), [json!({"20": true}), json!({"22": 255})]);
    assert_eq!(qt(&st, "POST", duong, cai("tat")).await.0, 200);
    assert!(xem(&st, "tuya.den20").await.to_string().contains("\"tinh_nang\":[]"));
    assert_ne!(lam(&st, "tuya.den20", "bat_den", json!({})).await.0, 200);
    assert_eq!(nhan.lock().expect("khoá").len(), 2);
}

#[tokio::test]
async fn tuya_lan_chua_khai_diem_khong_tu_tao_cong_tac_1() {
    let (cong, nhan) = thiet_bi_gia(KHOA_LAN).await;
    let tam = Tam::tao(&["tuya"]);
    let st = tam.trang_thai();
    let ds = json!([{"id": "denchua", "ip": std::net::Ipv4Addr::LOCALHOST.to_string(), "cong": cong, "nganh": "dj"}]);
    let cai = json!({"cau_hinh": {"thiet_bi_lan": ds.to_string(), "local_key_lan": [KHOA_LAN], "cho_phep_dieu_khien": "bat"}});
    assert_eq!(qt(&st, "POST", "/api/modules/tuya/cai", cai).await.0, 200);
    let v = xem(&st, "tuya.denchua").await.to_string();
    assert!(v.contains("\"tinh_nang\":[]") && !v.contains("bat_1"), "{v}");
    assert_eq!(qt(&st, "POST", "/api/thiet-bi/tuya.denchua/xac-nhan", json!({})).await.0, 200);
    assert_ne!(lam(&st, "tuya.denchua", "bat_1", json!({})).await.0, 200);
    assert!(nhan.lock().expect("khoá").is_empty());
}

#[tokio::test]
async fn tuya_lan_chi_co_diem_phu_thi_chua_ro_trang_thai() {
    let (cong, _) = thiet_bi_gia(KHOA_LAN).await;
    let tam = Tam::tao(&["tuya"]);
    let st = tam.trang_thai();
    let ds = json!([{"id": "denphu", "ip": "127.0.0.1", "cong": cong, "nganh": "dj",
        "diem": [{"code": "chinh", "dp_id": 21, "type": "Boolean"}, {"code": "phu", "dp_id": 22, "type": "Integer"}]}]);
    let cai = json!({"cau_hinh": {"thiet_bi_lan": ds.to_string(), "local_key_lan": [KHOA_LAN]}});
    assert_eq!(qt(&st, "POST", "/api/modules/tuya/cai", cai).await.0, 200);
    let v = xem(&st, "tuya.denphu").await.to_string();
    assert!(v.contains("\"hop_le\":false") && v.contains("chưa rõ điểm trạng thái chính"), "{v}");
    assert!(!v.contains("\"gia_tri\":500"), "{v}");
}

#[tokio::test]
async fn tuya_lan_diem_dau_thieu_dp_thi_doc_diem_20_khop_dac_ta() {
    let (goc, may) = may_gia().await;
    let tam = Tam::tao(&["tuya"]);
    let st = tam.trang_thai();
    may.den1_diem_dau_thieu_dp.store(true, Ordering::SeqCst);
    cai_hai_duong(&st, &goc, "den1").await;
    let v = xem(&st, "tuya.den1").await.to_string();
    assert!(v.contains("\"gia_tri\":\"off\"") && v.contains("\"hop_le\":true"), "{v}");
    assert!(may.lan("/den1/shadow/properties").is_empty(), "đã đọc được DP 20 trong nhà");
}

#[tokio::test]
async fn tuya_lan_tu_choi_kem_json_khong_bao_thanh_cong_hay_gui_lai() {
    let (goc, may) = may_gia().await;
    let (cong, nhan) = thiet_bi_tra(KHOA_LAN, 1).await;
    let tam = Tam::tao(&["tuya"]);
    let st = tam.trang_thai();
    let ds = json!([{"id": "den1", "ip": "127.0.0.1", "cong": cong}]);
    let cai = cau_hinh_tuya(&goc, json!({"thiet_bi_lan": ds.to_string()}));
    assert_eq!(qt(&st, "POST", "/api/modules/tuya/cai", cai).await.0, 200);
    assert_eq!(qt(&st, "POST", "/api/thiet-bi/tuya.den1/xac-nhan", json!({})).await.0, 200);
    let (ma, v) = lam(&st, "tuya.den1", "bat_switch_led", json!({})).await;
    assert!(ma != 200 && v.to_string().contains("thiết bị từ chối lệnh"), "{v}");
    assert_eq!(*nhan.lock().expect("khoá"), [json!({"20": true})]);
    assert!(may.lan("/commands").is_empty());
}

#[tokio::test]
async fn tuya_lan_dem_het_han_khong_cho_dam_may_treo() {
    let (goc, may) = may_gia().await;
    let (cong, nhan) = thiet_bi_gia(KHOA_LAN).await;
    let tam = Tam::tao(&["tuya"]);
    let st = tam.trang_thai();
    let ds = json!([{"id": "den1", "ip": "127.0.0.1", "cong": cong}]);
    let cai = cau_hinh_tuya(&goc, json!({"thiet_bi_lan": ds.to_string()}));
    assert_eq!(qt(&st, "POST", "/api/modules/tuya/cai", cai).await.0, 200);
    assert_eq!(qt(&st, "POST", "/api/thiet-bi/tuya.den1/xac-nhan", json!({})).await.0, 200);
    assert!(xem(&st, "tuya.den1").await.to_string().contains("\"gia_tri\":\"off\""));
    let so = may.lan("/cloud/thing/device?").len();
    may.treo_danh_sach.store(true, Ordering::SeqCst);
    tokio::time::sleep(std::time::Duration::from_secs(61)).await;
    tokio::time::timeout(std::time::Duration::from_millis(1500), async {
        let (a, b) = tokio::join!(xem(&st, "tuya.den1"), xem(&st, "tuya.den1"));
        for v in [a, b] {
            assert!(v.to_string().contains("\"gia_tri\":\"off\""), "{v}");
        }
        assert_eq!(lam(&st, "tuya.den1", "bat_switch_led", json!({})).await.0, 200);
        assert!(xem(&st, "tuya.den1").await.to_string().contains("\"gia_tri\":\"on\""));
    }).await.expect("không chờ đám mây");
    assert_eq!(may.lan("/cloud/thing/device?").len(), so + 1);
    assert_eq!(*nhan.lock().expect("khoá"), [json!({"20": true})]);
    assert!(may.lan("/commands").is_empty());
}

async fn cai_hai_duong(st: &may_chu::AppState, goc: &str, id: &str) {
    let (cong, _) = thiet_bi_gia(KHOA_LAN).await;
    let ds = json!([{"id": id, "ip": std::net::Ipv4Addr::LOCALHOST.to_string(), "cong": cong, "nganh": "dj"}]);
    let cai = cau_hinh_tuya(goc, json!({"thiet_bi_lan": ds.to_string(), "local_key_lan": [KHOA_LAN]}));
    assert_eq!(qt(st, "POST", "/api/modules/tuya/cai", cai).await.0, 200);
}

#[tokio::test]
async fn tuya_lan_hoi_dac_ta_khi_danh_sach_dang_lam_moi() {
    let (goc, may) = may_gia().await;
    let tam = Tam::tao(&["tuya"]);
    let st = tam.trang_thai();
    may.loi_dac_ta_den1.store(true, Ordering::SeqCst);
    cai_hai_duong(&st, &goc, "den1").await;
    let _ = xem(&st, "tuya.nhiet1").await;
    let so = may.lan("/den1/specifications").len();
    tokio::time::sleep(std::time::Duration::from_secs(61)).await;
    may.loi_dac_ta_den1.store(false, Ordering::SeqCst);
    may.giu_danh_sach.store(true, Ordering::SeqCst);
    let doc = async {
        let v = xem(&st, "tuya.den1").await;
        assert!(v.to_string().contains("\"gia_tri\":\"off\""), "{v}");
        assert!(may.lan("/den1/specifications").len() > so);
        assert!(may.lan("/den1/shadow/properties").is_empty());
    };
    tokio::time::timeout(std::time::Duration::from_secs(2), async {
        tokio::join!(doc, may.da_hoi_danh_sach.notified());
    }).await.expect("đọc DP 20 trước khi danh sách về");
    may.tra_danh_sach.notify_one();
}

#[tokio::test]
async fn tuya_doc_chung_du_hai_duong_khi_dam_may_tra_sau_hai_giay() {
    let (goc, may) = may_gia().await;
    let tam = Tam::tao(&["tuya"]);
    let st = tam.trang_thai();
    may.nhiet1_tra_cham.store(true, Ordering::SeqCst);
    cai_hai_duong(&st, &goc, "den1").await;
    let (ma, v) = qt(&st, "GET", "/api/thiet-bi", Value::Null).await;
    assert_eq!(ma, 200, "{v}");
    let ds = v["thuc_the"].as_array().or_else(|| v["thiet_bi"].as_array()).expect("danh sách");
    for (id, gt) in [("tuya.den1", json!("off")), ("tuya.nhiet1", json!(25.3))] {
        let tb = ds.iter().find(|t| t["id"] == id).expect("có thiết bị");
        assert_eq!(tb["trang_thai"]["hop_le"], true, "{tb}");
        assert_eq!(tb["trang_thai"]["gia_tri"], gt, "{tb}");
    }
    assert!(may.lan("/den1/shadow/properties").is_empty());
    assert!(!may.lan("/nhiet1/shadow/properties").is_empty());
}

#[tokio::test]
async fn tuya_hai_duong_lan_hong_cho_danh_sach_moi_khi_ban_cu_ghi_ngoai_tuyen() {
    let (goc, may) = may_gia().await;
    let nghe = tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("mở cổng");
    let cong = nghe.local_addr().expect("cổng").port();
    drop(nghe);
    let tam = Tam::tao(&["tuya"]);
    let st = tam.trang_thai();
    may.den1_ngoai_tuyen.store(true, Ordering::SeqCst);
    let ds = json!([{"id": "den1", "ip": "127.0.0.1", "cong": cong, "nganh": "dj"}]);
    let cai = cau_hinh_tuya(&goc, json!({"thiet_bi_lan": ds.to_string(), "local_key_lan": [KHOA_LAN]}));
    assert_eq!(qt(&st, "POST", "/api/modules/tuya/cai", cai).await.0, 200);
    assert!(xem(&st, "tuya.den1").await.to_string().contains("ngoại tuyến"));
    tokio::time::sleep(std::time::Duration::from_secs(61)).await;
    may.den1_ngoai_tuyen.store(false, Ordering::SeqCst);
    may.giu_danh_sach.store(true, Ordering::SeqCst);
    let doc = xem(&st, "tuya.den1");
    tokio::pin!(doc);
    tokio::time::timeout(std::time::Duration::from_secs(2), async {
        tokio::select! {
            v = &mut doc => panic!("chưa có danh sách mới đã trả: {v}"),
            _ = may.da_hoi_danh_sach.notified() => {}
        }
    }).await.expect("đã hỏi lại danh sách");
    may.tra_danh_sach.notify_one();
    let v = doc.await;
    assert!(v.to_string().contains("\"gia_tri\":\"on\""), "{v}");
    assert!(!may.lan("/den1/shadow/properties").is_empty());
}

#[tokio::test]
async fn tuya_lan_hong_dung_co_truc_tuyen_vua_lam_moi_trong_luc_doc() {
    let (goc, may) = may_gia().await;
    let nghe = tokio::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0)).await.expect("mở cổng");
    let dc = nghe.local_addr().expect("địa chỉ");
    let tam = Tam::tao(&["tuya"]);
    let st = tam.trang_thai();
    may.den1_ngoai_tuyen.store(true, Ordering::SeqCst);
    let ds = json!([{"id": "den1", "ip": dc.ip().to_string(), "cong": dc.port()}]);
    let cai = cau_hinh_tuya(&goc, json!({"thiet_bi_lan": ds.to_string(), "local_key_lan": [KHOA_LAN]}));
    assert_eq!(qt(&st, "POST", "/api/modules/tuya/cai", cai).await.0, 200);
    assert!(xem(&st, "tuya.nhiet1").await.to_string().contains("\"gia_tri\":25.3"));
    tokio::time::sleep(std::time::Duration::from_secs(61)).await;
    may.den1_ngoai_tuyen.store(false, Ordering::SeqCst);
    may.giu_danh_sach.store(true, Ordering::SeqCst);
    let lam_moi = async {
        let (mut s, _) = nghe.accept().await.expect("đã nối mạng nhà");
        s.read_exact(&mut [0; 16]).await.expect("đã gửi lệnh hỏi");
        may.da_hoi_danh_sach.notified().await;
        may.tra_danh_sach.notify_one();
        // Thiết bị chỉ có đám mây phải chờ danh sách mới vào đệm.
        let v = xem(&st, "tuya.nhiet1").await;
        assert!(v.to_string().contains("\"gia_tri\":25.3"), "{v}");
        drop(s);
    };
    let (v, ()) = tokio::time::timeout(std::time::Duration::from_secs(2), async {
        tokio::join!(xem(&st, "tuya.den1"), lam_moi)
    }).await.expect("danh sách mới về trước khi đường mạng nhà hỏng");
    assert!(v.to_string().contains("\"gia_tri\":\"on\""), "{v}");
    assert!(!may.lan("/den1/shadow/properties").is_empty());
}

#[tokio::test]
async fn tuya_doc_chung_danh_sach_treo_van_tra_lan_trong_han() {
    let (goc, may) = may_gia().await;
    let tam = Tam::tao(&["tuya"]);
    let st = tam.trang_thai();
    cai_hai_duong(&st, &goc, "den1").await;
    assert!(xem(&st, "tuya.den1").await.to_string().contains("\"gia_tri\":\"off\""));
    tokio::time::sleep(std::time::Duration::from_secs(61)).await;
    may.treo_danh_sach.store(true, Ordering::SeqCst);
    let (ma, v) = tokio::time::timeout(std::time::Duration::from_millis(2900), qt(&st, "GET", "/api/thiet-bi", Value::Null))
        .await
        .expect("trả trong hạn của lõi");
    assert_eq!(ma, 200, "{v}");
    let ds = v["thuc_the"].as_array().or_else(|| v["thiet_bi"].as_array()).expect("danh sách");
    let den = ds.iter().find(|t| t["id"] == "tuya.den1").expect("có đèn");
    assert_eq!(den["trang_thai"]["hop_le"], true, "{den}");
    assert_eq!(den["trang_thai"]["gia_tri"], json!("off"), "{den}");
    let nhiet = ds.iter().find(|t| t["id"] == "tuya.nhiet1").expect("có nhiệt");
    assert_eq!(nhiet["trang_thai"]["hop_le"], false, "{nhiet}");
    assert_eq!(nhiet["trang_thai"]["mat_ket_noi"], true, "{nhiet}");
    assert!(nhiet["trang_thai"]["loi"].as_str().expect("lỗi").contains("Đám mây Tuya chưa trả lời"), "{nhiet}");
}

#[tokio::test]
async fn tuya_doc_chung_lan_hong_chuyen_sang_dam_may_treo_van_giu_ket_qua_da_doc() {
    let (goc, may) = may_gia().await;
    let (cong, _) = thiet_bi_gia(KHOA_LAN).await;
    let nghe = tokio::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0)).await.expect("mở cổng");
    let dc = nghe.local_addr().expect("địa chỉ");
    let tam = Tam::tao(&["tuya"]);
    let st = tam.trang_thai();
    let ds = json!([
        {"id": "den1", "ip": dc.ip().to_string(), "cong": dc.port()},
        {"id": "tat1", "ip": dc.ip().to_string(), "cong": cong}
    ]);
    let cai = cau_hinh_tuya(&goc, json!({"thiet_bi_lan": ds.to_string(), "local_key_lan": [KHOA_LAN, KHOA_LAN]}));
    assert_eq!(qt(&st, "POST", "/api/modules/tuya/cai", cai).await.0, 200);
    may.giu_doc.store(true, Ordering::SeqCst);
    let lan_hong = async {
        let (s, _) = nghe.accept().await.expect("đã nối mạng nhà");
        drop(s);
        may.da_doc.notified().await;
    };
    let ((ma, v), ()) = tokio::time::timeout(std::time::Duration::from_millis(2900), async {
        tokio::join!(qt(&st, "GET", "/api/thiet-bi", Value::Null), lan_hong)
    }).await.expect("cả lượt kết thúc trước hạn của lõi");
    may.tra_doc.notify_one();
    assert_eq!(ma, 200, "{v}");
    let ds = v["thuc_the"].as_array().or_else(|| v["thiet_bi"].as_array()).expect("danh sách");
    let trang = |id: &str| ds.iter().find(|t| t["id"] == id).expect("có thiết bị")["trang_thai"].clone();
    let tat = trang("tuya.tat1");
    assert_eq!(tat["hop_le"], true, "{tat}");
    assert_eq!(tat["gia_tri"], "off", "{tat}");
    assert!(may.lan("/tat1/shadow/properties").is_empty());
    let nhiet = trang("tuya.nhiet1");
    assert_eq!(nhiet["gia_tri"], json!(25.3), "{nhiet}");
    let den = trang("tuya.den1");
    assert_eq!(den["hop_le"], false, "{den}");
    assert_eq!(den["mat_ket_noi"], true, "{den}");
    assert_eq!(den["gia_tri"], Value::Null, "{den}");
    assert_eq!(den["loi"], "Đám mây Tuya chưa trả lời", "{den}");
    drop(nghe);
    assert!(xem(&st, "tuya.den1").await.to_string().contains("\"gia_tri\":\"on\""), "không đệm kết quả hết hạn");
}

#[tokio::test]
async fn tuya_chi_co_dam_may_vua_len_mang_khong_dem_ngoai_tuyen() {
    let (goc, may) = may_gia().await;
    let tam = Tam::tao(&["tuya"]);
    let st = tam.trang_thai();
    cai_hai_duong(&st, &goc, "den1").await;
    assert!(xem(&st, "tuya.tat1").await.to_string().contains("ngoại tuyến"));
    tokio::time::sleep(std::time::Duration::from_secs(61)).await;
    may.tat1_len_mang.store(true, Ordering::SeqCst);
    may.giu_danh_sach.store(true, Ordering::SeqCst);
    let doc = xem(&st, "tuya.tat1");
    tokio::pin!(doc);
    tokio::time::timeout(std::time::Duration::from_secs(2), async {
        tokio::select! {
            v = &mut doc => panic!("chưa có danh sách mới đã trả: {v}"),
            _ = may.da_hoi_danh_sach.notified() => {}
        }
    }).await.expect("đã hỏi lại danh sách");
    may.tra_danh_sach.notify_one();
    let v = doc.await;
    assert!(v.to_string().contains("\"gia_tri\":\"on\""), "{v}");
    assert!(!may.lan("/tat1/shadow/properties").is_empty());
    let v = xem(&st, "tuya.tat1").await;
    assert!(v.to_string().contains("\"gia_tri\":\"on\""), "{v}");
}

#[tokio::test]
async fn tuya_lenh_dam_may_dung_danh_sach_moi_khi_dac_ta_ve_sau() {
    let (goc, may) = may_gia().await;
    let tam = Tam::tao(&["tuya"]);
    let st = tam.trang_thai();
    cai_hai_duong(&st, &goc, "den1").await;
    may.giu_dac_ta_tat1.store(true, Ordering::SeqCst);
    // Huỷ lượt đang hỏi đặc tả để danh sách có sẵn nhưng đặc tả chưa vào đệm.
    tokio::time::timeout(std::time::Duration::from_secs(2), async {
        tokio::select! {
            v = xem(&st, "tuya.tat1") => panic!("đặc tả chưa trả: {v}"),
            _ = may.da_hoi_dac_ta.notified() => {}
        }
    }).await.expect("đã hỏi đặc tả");
    may.tra_dac_ta.notify_one();
    tokio::time::sleep(std::time::Duration::from_secs(61)).await;
    may.tat1_len_mang.store(true, Ordering::SeqCst);
    may.giu_danh_sach.store(true, Ordering::SeqCst);
    may.giu_dac_ta_tat1.store(true, Ordering::SeqCst);
    let duyet_va_bat = async {
        assert_eq!(qt(&st, "POST", "/api/thiet-bi/tuya.tat1/xac-nhan", json!({})).await.0, 200);
        let (ma, v) = lam(&st, "tuya.tat1", "bat_switch_led", json!({})).await;
        assert_eq!(ma, 200, "{v}");
    };
    let tra = async {
        may.da_hoi_danh_sach.notified().await;
        may.tra_danh_sach.notify_one();
        may.da_hoi_dac_ta.notified().await;
        let v = xem(&st, "tuya.nhiet1").await;
        assert!(v.to_string().contains("\"gia_tri\":25.3"), "{v}");
        may.tra_dac_ta.notify_one();
    };
    tokio::time::timeout(std::time::Duration::from_secs(5), async {
        tokio::join!(duyet_va_bat, tra);
    }).await.expect("danh sách về trước đặc tả");
    assert_eq!(may.lan("/tat1/commands"), [json!({"commands": [{"code": "switch_led", "value": true}]}).to_string()]);
}

#[tokio::test]
async fn tuya_lenh_chi_co_dam_may_khong_dung_co_truc_tuyen_cu() {
    let (goc, may) = may_gia().await;
    let tam = Tam::tao(&["tuya"]);
    let st = tam.trang_thai();
    cai_hai_duong(&st, &goc, "denkhac").await;
    assert_eq!(qt(&st, "POST", "/api/thiet-bi/tuya.den1/xac-nhan", json!({})).await.0, 200);
    tokio::time::sleep(std::time::Duration::from_secs(61)).await;
    may.den1_ngoai_tuyen.store(true, Ordering::SeqCst);
    may.giu_danh_sach.store(true, Ordering::SeqCst);
    let lenh = lam(&st, "tuya.den1", "bat_switch_led", json!({}));
    tokio::pin!(lenh);
    tokio::time::timeout(std::time::Duration::from_secs(2), async {
        tokio::select! {
            v = &mut lenh => panic!("chưa có danh sách mới đã trả: {v:?}"),
            _ = may.da_hoi_danh_sach.notified() => {}
        }
    }).await.expect("đã hỏi lại danh sách");
    may.tra_danh_sach.notify_one();
    let (ma, v) = lenh.await;
    assert!(ma != 200 && v.to_string().contains("ngoại tuyến"), "{v}");
    assert!(may.lan("/den1/commands").is_empty());
}

#[tokio::test]
async fn tuya_hai_duong_vua_len_mang_dat_mode_cho_danh_sach_moi() {
    let (goc, may) = may_gia().await;
    let tam = Tam::tao(&["tuya"]);
    let st = tam.trang_thai();
    may.den1_ngoai_tuyen.store(true, Ordering::SeqCst);
    cai_hai_duong(&st, &goc, "den1").await;
    assert_eq!(qt(&st, "POST", "/api/thiet-bi/tuya.den1/xac-nhan", json!({})).await.0, 200);
    assert!(xem(&st, "tuya.den1").await.to_string().contains("\"gia_tri\":\"off\""));
    tokio::time::sleep(std::time::Duration::from_secs(61)).await;
    may.den1_ngoai_tuyen.store(false, Ordering::SeqCst);
    may.giu_danh_sach.store(true, Ordering::SeqCst);
    let lenh = lam(&st, "tuya.den1", "dat_mode", json!({"gia_tri": "white"}));
    tokio::pin!(lenh);
    tokio::time::timeout(std::time::Duration::from_secs(2), async {
        tokio::select! {
            v = &mut lenh => panic!("chưa có danh sách mới đã trả: {v:?}"),
            _ = may.da_hoi_danh_sach.notified() => {}
        }
    }).await.expect("đã hỏi lại danh sách");
    // Giữ danh sách tới khi lệnh không có DP phải chờ đường đám mây.
    assert!(tokio::time::timeout(std::time::Duration::from_millis(300), &mut lenh).await.is_err());
    assert!(may.lan("/commands").is_empty());
    may.tra_danh_sach.notify_one();
    let (ma, v) = lenh.await;
    assert_eq!(ma, 200, "{v}");
    assert_eq!(may.lan("/den1/commands"), [json!({"commands": [{"code": "mode", "value": "white"}]}).to_string()]);
}

fn cau_hinh_khoa(goc: &str, dieu_khien: &str) -> Value {
    json!({"cau_hinh": {"access_id": ID, "access_secret": BI_MAT, "goc_thu": goc, "ma_thiet_bi": "khoa1",
        "cho_phep_dieu_khien": dieu_khien, "lenh_mo": "ve"}})
}

const CHINH: &str = "khoa_cua.khoa_chinh";
const SO: &str = "khoa_cua.nhat_ky";

#[tokio::test]
async fn khoa_cua_mo_bang_ma_mot_lan_va_ghi_nhat_ky() {
    let (goc, may) = may_gia().await;
    let tam = Tam::tao(&["khoa-cua"]);
    let st = tam.trang_thai();
    let cai = "/api/modules/khoa-cua/cai";
    let mut xau = cau_hinh_khoa(&goc, "tat");
    xau["cau_hinh"]["ma_thiet_bi"] = json!("khoa1/../../x?y");
    assert_eq!(qt(&st, "POST", cai, xau).await.0, 400);
    assert_eq!(qt(&st, "POST", cai, cau_hinh_khoa(&goc, "tat")).await.0, 200);
    assert!(xem(&st, CHINH).await.to_string().contains("\"gia_tri\":\"khoa\""));
    assert_ne!(lam(&st, CHINH, "chuan_bi_mo", json!({})).await.0, 200, "mặc định không điều khiển");

    assert_eq!(qt(&st, "POST", cai, cau_hinh_khoa(&goc, "bat")).await.0, 200);
    let khong_xn = json!({"hanh_dong": "chuan_bi_mo", "tham_so": {}});
    assert_eq!(qt(&st, "POST", &format!("/api/thiet-bi/{CHINH}/hanh-dong"), khong_xn).await.0, 409);
    let lay_ma = async || {
        let (ma, v) = lam(&st, CHINH, "chuan_bi_mo", json!({})).await;
        assert_eq!(ma, 200, "{v}");
        let s = v.to_string();
        s.split("\"ma_xac_nhan\":\"").nth(1).and_then(|d| d.split('"').next()).expect("mã").to_string()
    };
    // Quản trị hạ mức cả ổ khoá xuống «doc»: mở và đóng vẫn đòi xác nhận từng lần, kèm mã đúng cũng vậy.
    let muc = async |m: &str| qt(&st, "PUT", &format!("/api/thiet-bi/{CHINH}/rui-ro"), json!({"rui_ro": m})).await.0;
    assert_eq!(muc("doc").await, 200);
    for (hd, ts) in [("mo_khoa", json!({"ma_xac_nhan": lay_ma().await})), ("dong_khoa", json!({}))] {
        let than = json!({"hanh_dong": hd, "tham_so": ts});
        assert_eq!(qt(&st, "POST", &format!("/api/thiet-bi/{CHINH}/hanh-dong"), than).await.0, 409, "{hd}");
    }
    assert!(may.lan("open-door").is_empty());
    assert_eq!(muc("nguy_hiem").await, 200);

    // Thử sai một lần là mã đúng cũng mất.
    let ma_1 = lay_ma().await;
    assert_ne!(lam(&st, CHINH, "mo_khoa", json!({"ma_xac_nhan": "x".repeat(43)})).await.0, 200);
    assert_ne!(lam(&st, CHINH, "mo_khoa", json!({"ma_xac_nhan": ma_1})).await.0, 200);
    assert!(may.lan("open-door").is_empty());

    let ma_2 = lay_ma().await;
    let (hai, ba) = tokio::join!(
        lam(&st, CHINH, "mo_khoa", json!({"ma_xac_nhan": ma_2.clone()})),
        lam(&st, CHINH, "mo_khoa", json!({"ma_xac_nhan": ma_2.clone()}))
    );
    assert_eq!([hai.0, ba.0].iter().filter(|m| **m == 200).count(), 1, "hai lệnh cùng mã: đúng một lệnh chạy");
    assert_eq!(may.lan("open-door"), [json!({"ticket_id": "ve-gia"}).to_string()]);
    assert!(xem(&st, CHINH).await.to_string().contains("\"gia_tri\":\"mo\""), "true của Tuya là đang mở");
    let (ma, v) = lam(&st, CHINH, "dong_khoa", json!({})).await;
    assert!(ma != 200 && v.to_string().contains("lenh_dong"), "{v}");

    let (_, nk) = qt(&st, "GET", "/api/nhat-ky?kenh=thiet_bi", Value::Null).await;
    let nk = nk.to_string();
    assert!(nk.contains("ra lệnh nguy hiểm «mo_khoa»"), "{nk}");
    assert!(!nk.contains(&ma_2), "mã xác nhận không được vào nhật ký");

    assert_eq!(lam(&st, SO, "dat_ten_ma", json!({"ma": "fingerprint#11", "ten": "Con trai"})).await.0, 200);
    let (ma, v) = lam(&st, SO, "xem_nhat_ky", json!({"so_ngay": 3})).await;
    let s = v.to_string();
    assert!(ma == 200 && s.contains("Con trai") && s.contains("Bà") && s.contains("vân tay số 11"), "{v}");
    assert_eq!(s.matches("fingerprint#11").count(), 1, "gộp hai dòng cách nhau 3 giây: {v}");
    assert_eq!(lam(&st, SO, "xoa_ten_ma", json!({"ma": "fingerprint#11"})).await.0, 200);
    assert!(!tam.doc("du_lieu/khoa-cua/so-ten.json").contains("Con trai"));
    may.tat.store(true, Ordering::SeqCst);
    assert_ne!(lam(&st, SO, "xem_nhat_ky", json!({})).await.0, 200, "hỏi hỏng không được trả sổ rỗng");
}

#[tokio::test]
async fn khoa_khach_khong_dung_toi_tuya_va_khoa_cua() {
    let (goc, may) = may_gia().await;
    let tam = Tam::tao(&["tuya", "khoa-cua"]);
    let khoa = khoa_khach(&tam);
    let st = tam.trang_thai();
    for id in ["tuya", "khoa-cua"] {
        for (pt, d) in [("POST", "cai"), ("DELETE", "khoa"), ("GET", "suc-khoe")] {
            let duong = format!("/api/modules/{id}/{d}");
            assert_eq!(goi(&st, pt, &duong, None, json!({"cau_hinh": {}})).await.0, 401, "{duong}");
            assert_eq!(goi(&st, pt, &duong, Some(&khoa), json!({"cau_hinh": {}})).await.0, 403, "{duong}");
        }
    }
    assert_eq!(qt(&st, "POST", "/api/modules/khoa-cua/cai", cau_hinh_khoa(&goc, "bat")).await.0, 200);
    let hd = [
        (CHINH, "chuan_bi_mo", json!({})),
        (CHINH, "mo_khoa", json!({"ma_xac_nhan": "x".repeat(43)})),
        (CHINH, "dong_khoa", json!({})),
        (SO, "xem_nhat_ky", json!({})),
        (SO, "dat_ten_ma", json!({"ma": "a#1", "ten": "b"})),
        (SO, "xoa_ten_ma", json!({"ma": "a#1"})),
    ];
    for (id, h, ts) in hd {
        let duong = format!("/api/thiet-bi/{id}/hanh-dong");
        let than = json!({"hanh_dong": h, "tham_so": ts, "xac_nhan": true});
        assert_eq!(goi(&st, "POST", &duong, None, than.clone()).await.0, 401, "{h}");
        let (ma, v) = goi(&st, "POST", &duong, Some(&khoa), than).await;
        assert_eq!(ma, 403, "{h}: {v}");
    }
    let (_, v) = qt(&st, "GET", "/api/phe-duyet", Value::Null).await;
    assert!(!v.to_string().contains("mo_khoa"), "không lọt vào hàng chờ: {v}");
    assert!(may.lan("open-door").is_empty() && may.lan("open-logs").is_empty());
}
