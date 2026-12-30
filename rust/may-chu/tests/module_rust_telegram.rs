#![forbid(unsafe_code)]
//! Telegram hai chiều, kiểu chữ của các kênh, sổ thông báo và nêu đích danh bot. Máy chủ Telegram/Zalo là GIẢ trên 127.0.0.1.

mod chung_module;

use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::body::Bytes;
use axum::extract::State;
use axum::http::{StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use axum::{Json, Router};
use chung_module::{Tam, goi, khoa_khach, qt};
use may_chu::AppState;
use may_chu::module_rust::cong_nha::CongNha;
use may_chu::module_rust::kieu_chu;
use may_chu::quan_tri::gui_ra::{BotRa, BoxFuture, KenhDich, KenhRaProvider};
use may_chu::quan_tri::thong_bao;
use may_chu::thoi_gian::unix_now_secs;
use serde_json::{Value, json};

const TOKEN: &str = "100200:TOKEN-GIA-khong-that-aaaa";
const CUA: &str = "cua-webhook-gia-khong-that-0123456789";
const CAI: &str = "/api/modules/telegram-bot/cai";

#[derive(Clone, Default)]
struct Gia {
    goi: Arc<Mutex<Vec<(String, Value)>>>,
    /// Hàng đợi tin của bot, như Telegram giữ: chỉ mất khi được xác nhận bằng `offset`.
    hang: Arc<Mutex<Vec<Value>>>,
    webhook: Arc<Mutex<&'static str>>,
    /// Câu trả lời cho các lượt gửi kế tiếp; hết thì gửi thành công.
    gui: Arc<Mutex<Vec<(u16, Value)>>>,
    bi_409: Arc<Mutex<bool>>,
}

impl Gia {
    fn lan(&self, lenh: &str) -> Vec<Value> {
        self.goi.lock().expect("khoá").iter().filter(|g| g.0 == lenh).map(|g| g.1.clone()).collect()
    }
    fn them(&self, t: Value) {
        self.hang.lock().expect("khoá").push(t);
    }
}

async fn tra_loi(State(g): State<Gia>, uri: Uri, b: Bytes) -> Response {
    let than: Value = serde_json::from_slice(&b).unwrap_or(Value::Null);
    let Some(lenh) = uri.path().strip_prefix(&format!("/bot{TOKEN}/")) else {
        return (StatusCode::UNAUTHORIZED, Json(json!({"ok": false}))).into_response();
    };
    g.goi.lock().expect("khoá").push((lenh.to_string(), than.clone()));
    let (ma, v) = match lenh {
        "getMe" => (200, json!({"ok": true, "result": {}})),
        "getWebhookInfo" => (200, json!({"ok": true, "result": {"url": *g.webhook.lock().expect("khoá")}})),
        "getUpdates" if *g.bi_409.lock().expect("khoá") => (409, json!({"ok": false, "description": "Conflict LOI-THO"})),
        "getUpdates" => {
            let mut h = g.hang.lock().expect("khoá");
            if let Some(o) = than["offset"].as_i64() {
                h.retain(|t| t["update_id"].as_i64() >= Some(o));
            }
            let lo: Vec<Value> = h.iter().take(than["limit"].as_u64().unwrap_or(100) as usize).cloned().collect();
            (200, json!({"ok": true, "result": lo}))
        }
        "sendMessage" => {
            let mut ds = g.gui.lock().expect("khoá");
            if ds.is_empty() { (200, json!({"ok": true, "result": {"message_id": 1}})) } else { ds.remove(0) }
        }
        _ => (404, json!({"ok": false})),
    };
    (StatusCode::from_u16(ma).expect("mã"), Json(v)).into_response()
}

async fn may_gia() -> (String, Gia) {
    let (dia_chi, g, _) = may_gia_tat_duoc().await;
    (dia_chi, g)
}

async fn may_gia_tat_duoc() -> (String, Gia, tokio::task::JoinHandle<()>) {
    let g = Gia::default();
    let nghe = tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("mở cổng");
    let dia_chi = format!("http://{}", nghe.local_addr().expect("cổng"));
    let app = Router::new().fallback(tra_loi).with_state(g.clone());
    let viec = tokio::spawn(async move { axum::serve(nghe, app).await.expect("máy giả") });
    (dia_chi, g, viec)
}

fn cau_hinh(goc: &str, nhan: &str) -> Value {
    json!({"cau_hinh": {"bot_token": TOKEN, "goc_thu": goc, "nhan_tin": nhan, "bi_mat_webhook": CUA,
        "dich": r#"[{"id":"chu","chat_id":11},{"id":"nhom","chat_id":"-500"}]"#}})
}

/// Tin chữ của người 11 trong chat riêng, gửi `tuoi` giây trước.
fn tin(so: i64, chu: &str, tuoi: i64) -> Value {
    json!({"update_id": so, "message": {"message_id": 5, "date": unix_now_secs() - tuoi, "text": chu,
        "from": {"id": 11, "is_bot": false, "first_name": "Người\u{7}", "last_name": "thử"}, "chat": {"id": 11, "type": "private"}}})
}

async fn cho(f: impl Fn() -> bool) {
    for _ in 0..200 {
        if f() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("chờ quá lâu");
}

async fn cap_vai(st: &AppState) {
    let (ma, v) = qt(st, "PUT", "/api/kenh-vao/nguoi", json!({"module": "telegram-bot", "nguoi_id": "11", "vai": "quan_tri"})).await;
    assert_eq!(ma, 200, "{v}");
}

async fn la(st: &AppState) -> String {
    qt(st, "GET", "/api/kenh-vao/la", Value::Null).await.1.to_string()
}

#[tokio::test]
async fn webhook_nhan_theo_ma_nguoi_gui_va_chan_nguoi_la() {
    let (goc, gia) = may_gia().await;
    let tam = Tam::tao(&["telegram-bot"]);
    let khach = khoa_khach(&tam);
    let st = tam.trang_thai();
    let cua = format!("/api/webhook/telegram-bot/{CUA}");

    // Mặc định không nhận: không cửa webhook, không hỏi tin.
    let mut tat = cau_hinh(&goc, "");
    tat["cau_hinh"]["nhan_tin"] = Value::Null;
    assert_eq!(qt(&st, "POST", CAI, tat).await.0, 200);
    assert_eq!(goi(&st, "POST", &cua, None, tin(1, "may-la", 0)).await.0, 404);
    assert!(gia.lan("getUpdates").is_empty());
    // Bí mật yếu, cách nhận lạ: từ chối lúc cài.
    for (khoa, gia_tri) in [("bi_mat_webhook", "ngan"), ("bi_mat_webhook", "co/gach-cheo-0123456789"), ("nhan_tin", "ca-hai")] {
        let mut sai = cau_hinh(&goc, "webhook");
        sai["cau_hinh"][khoa] = json!(gia_tri);
        assert_eq!(qt(&st, "POST", CAI, sai).await.0, 400, "{khoa}={gia_tri}");
    }

    let (ma, v) = qt(&st, "POST", CAI, cau_hinh(&goc, "webhook")).await;
    assert_eq!(ma, 200, "{v}");
    assert!(!tam.doc("modules.json").contains(CUA));
    // Khoá quản trị không thay được bí mật của cửa; khoá khách bị lõi chặn trước cả khi xét bí mật.
    for (khoa, ma) in [(None, 404), (Some(chung_module::KHOA_QT), 404), (Some(khach.as_str()), 403)] {
        assert_eq!(goi(&st, "POST", "/api/webhook/telegram-bot/sai-bi-mat-000000", khoa, tin(2, "may-la", 0)).await.0, ma);
    }
    assert!(!la(&st).await.contains("\"11\""));

    // Người lạ chỉ vào danh sách chờ duyệt, không được trả lời.
    assert_eq!(goi(&st, "POST", &cua, None, tin(3, "may-la", 0)).await.0, 200);
    let v = la(&st).await;
    assert!(v.contains("\"11\"") && v.contains("Người thử"), "{v}");
    assert!(gia.lan("sendMessage").is_empty());

    // Có vai: chạy đúng một lần dù Telegram gửi lại.
    cap_vai(&st).await;
    for _ in 0..2 {
        assert_eq!(goi(&st, "POST", &cua, None, tin(4, "may-la", 0)).await.0, 200);
    }
    let gui = gia.lan("sendMessage");
    assert_eq!((gui.len(), &gui[0]["chat_id"]), (1, &json!(11)), "{gui:?}");

    // Trong nhóm: từ chối, không nói chuyện trong nhà.
    let mut nhom = tin(5, "may-la", 0);
    nhom["message"]["chat"] = json!({"id": -500, "type": "supergroup"});
    assert_eq!(goi(&st, "POST", &cua, None, nhom.clone()).await.0, 200);
    let gui = gia.lan("sendMessage");
    assert!(gui.len() == 2 && gui[1].to_string().contains("chỉ dùng trong tin nhắn riêng"), "{gui:?}");

    // Tin không rõ ai gửi, tin sửa lại, tin cũ, ảnh, nhóm chưa khai: bỏ hết, và nói được vì sao.
    let mut thay_nhom = nhom.clone();
    (thay_nhom["update_id"], thay_nhom["message"]["sender_chat"]) = (json!(6), json!({"id": -500, "type": "supergroup"}));
    let mut bot_khac = tin(7, "may-la", 0);
    bot_khac["message"]["from"]["is_bot"] = json!(true);
    let mut nhom_la = nhom;
    (nhom_la["update_id"], nhom_la["message"]["chat"]["id"]) = (json!(8), json!(-900));
    let mut sua = tin(9, "may-la", 0);
    sua["edited_message"] = sua["message"].take();
    let mut anh = tin(10, "", 0);
    anh["message"]["photo"] = json!([]);
    for (t, ly_do) in [
        (thay_nhom, "khong_ro_nguoi_gui"),
        (bot_khac, "khong_ro_nguoi_gui"),
        (nhom_la, "chat_la"),
        (sua, "khong_phai_tin_moi"),
        (anh, "khong_phai_van_ban"),
        (tin(11, "may-la", 3600), "tin_cu"),
        (json!({"update_id": 12}), "khong_phai_tin_moi"),
    ] {
        assert_eq!(goi(&st, "POST", &cua, None, t).await.0, 200);
        let (_, v) = qt(&st, "GET", "/api/modules/telegram-bot/suc-khoe", Value::Null).await;
        assert_eq!((&v["ok"], &v["ly_do_bo_cuoi"]), (&json!(true), &json!(ly_do)), "{v}");
    }
    assert_eq!(gia.lan("sendMessage").len(), 2);

    // Người có vai nhắn từ cuộc chat chưa khai đích: chưa có đường trả lời nên không lệnh nào được chạy.
    let mut chua_khai = cau_hinh(&goc, "webhook");
    chua_khai["cau_hinh"]["dich"] = Value::Null;
    assert_eq!(qt(&st, "POST", CAI, chua_khai).await.0, 200, "đang nhận tin thì cài được khi chưa có đích");
    let truoc = qt(&st, "GET", "/api/kenh-vao/trang-thai", Value::Null).await.1["lenh_chay"].clone();
    assert_eq!(goi(&st, "POST", &cua, None, tin(13, "may-la", 0)).await.0, 200);
    assert_eq!(qt(&st, "GET", "/api/kenh-vao/trang-thai", Value::Null).await.1["lenh_chay"], truoc);
}

#[tokio::test]
async fn webhook_tu_choi_tin_qua_dai_va_bao_chia_nho() {
    let (goc, gia) = may_gia().await;
    let tam = Tam::tao(&["telegram-bot"]);
    let st = tam.trang_thai();
    let cua = format!("/api/webhook/telegram-bot/{CUA}");
    assert_eq!(qt(&st, "POST", CAI, cau_hinh(&goc, "webhook")).await.0, 200);
    cap_vai(&st).await;
    let truoc = qt(&st, "GET", "/api/kenh-vao/trang-thai", Value::Null).await.1["lenh_chay"].clone();
    let chu = "x".repeat(4080);
    assert_eq!(goi(&st, "POST", &cua, None, tin(21, &chu, 0)).await.0, 200);
    let (_, v) = qt(&st, "GET", "/api/modules/telegram-bot/suc-khoe", Value::Null).await;
    assert_eq!(v["ly_do_bo_cuoi"], "van_ban_qua_dai");
    assert_eq!(qt(&st, "GET", "/api/kenh-vao/trang-thai", Value::Null).await.1["lenh_chay"], truoc);
    cho(|| !gia.lan("sendMessage").is_empty()).await;
    let gui = gia.lan("sendMessage");
    assert_eq!(gui.len(), 1);
    assert_eq!(gui[0]["chat_id"], 11);
    assert!(gui[0]["text"].as_str().is_some_and(|s| s.contains("chia nhỏ") && !s.contains("xxxx")));
}

#[tokio::test]
async fn webhook_bao_chia_nho_bi_gioi_han_nhip_thi_gui_lai() {
    let (goc, gia) = may_gia().await;
    let tam = Tam::tao(&["telegram-bot"]);
    let st = tam.trang_thai();
    let cua = format!("/api/webhook/telegram-bot/{CUA}");
    assert_eq!(qt(&st, "POST", CAI, cau_hinh(&goc, "webhook")).await.0, 200);
    gia.gui.lock().expect("khoá").push((429, json!({"ok": false, "parameters": {"retry_after": 1}})));
    assert_eq!(goi(&st, "POST", &cua, None, tin(22, &"x".repeat(4080), 0)).await.0, 200);
    cho(|| gia.lan("sendMessage").len() == 2).await;
    let gui = gia.lan("sendMessage");
    assert_eq!(gui[0], gui[1]);
}

#[tokio::test]
async fn webhook_chi_nhan_dung_chu_de_da_khai() {
    let (goc, gia) = may_gia().await;
    let tam = Tam::tao(&["telegram-bot"]);
    let st = tam.trang_thai();
    let cua = format!("/api/webhook/telegram-bot/{CUA}");
    let mut ch = cau_hinh(&goc, "webhook");
    ch["cau_hinh"]["dich"] = json!(r#"[{"id":"nhom","chat_id":"-500","chu_de":7}]"#);
    assert_eq!(qt(&st, "POST", CAI, ch).await.0, 200);
    cap_vai(&st).await;
    for (so, chu_de) in [(31, Some(8)), (32, None), (33, Some(7))] {
        let mut t = tin(so, "may-la", 0);
        t["message"]["chat"] = json!({"id": -500, "type": "supergroup"});
        if let Some(c) = chu_de {
            t["message"]["message_thread_id"] = json!(c);
        }
        assert_eq!(goi(&st, "POST", &cua, None, t).await.0, 200);
        if chu_de != Some(7) {
            let (_, v) = qt(&st, "GET", "/api/modules/telegram-bot/suc-khoe", Value::Null).await;
            assert_eq!(v["ly_do_bo_cuoi"], "chat_la");
            assert!(gia.lan("sendMessage").is_empty());
        }
    }
    let gui = gia.lan("sendMessage");
    assert_eq!(gui.len(), 1);
    assert_eq!(gui[0]["message_thread_id"], 7);
}

#[tokio::test]
async fn hoi_vong_khong_mat_khong_lap_va_khong_gianh_webhook() {
    let (goc, gia) = may_gia().await;
    let tam = Tam::tao(&["telegram-bot"]);
    let st = tam.trang_thai();

    // Bot đang có webhook (có thể của máy khác): không tự gỡ, không lộ địa chỉ.
    *gia.webhook.lock().expect("khoá") = "https://may-khac.example/bi-mat-cua-ho";
    let (ma, v) = qt(&st, "POST", CAI, cau_hinh(&goc, "hoi_vong")).await;
    assert!(ma == 400 && v["loi"].as_str().is_some_and(|l| l.contains("webhook")) && !v.to_string().contains("may-khac"), "{v}");
    assert!(gia.lan("deleteWebhook").is_empty() && gia.lan("getUpdates").is_empty());
    *gia.webhook.lock().expect("khoá") = "";

    // Tin tồn từ lâu thì bỏ, tin vừa gửi thì chạy; đông hơn một lô vẫn đủ.
    cap_vai(&st).await;
    for i in 0..12 {
        gia.them(tin(100 + i, "may-la", 7200));
    }
    gia.them(tin(112, "may-la", 0));
    assert_eq!(qt(&st, "POST", CAI, cau_hinh(&goc, "hoi_vong")).await.0, 200);
    cho(|| !gia.lan("sendMessage").is_empty()).await;
    cho(|| gia.hang.lock().expect("khoá").is_empty()).await;
    assert_eq!(gia.lan("sendMessage").len(), 1);
    assert_eq!(gia.lan("getUpdates")[0], json!({"timeout": 0, "limit": 10, "allowed_updates": ["message"]}));

    // Mốc nằm trên đĩa và không kèm token: khởi động lại không chạy lại lệnh đã giao.
    let moc = tam.doc("du_lieu/telegram-bot/da_nhan.json");
    assert!(moc.contains("\"moc\":112") && !moc.contains("TOKEN"), "{moc}");
    assert_eq!(qt(&st, "DELETE", "/api/modules/telegram-bot/khoa", Value::Null).await.0, 200);
    gia.them(tin(112, "may-la", 0));
    gia.them(tin(113, "may-la", 0));
    let st = tam.trang_thai();
    assert_eq!(qt(&st, "POST", CAI, cau_hinh(&goc, "hoi_vong")).await.0, 200);
    cho(|| gia.hang.lock().expect("khoá").is_empty()).await;
    cho(|| gia.lan("sendMessage").len() >= 2).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(gia.lan("sendMessage").len(), 2, "tin 112 đã giao trước khi khởi động lại");

    // Sau khi Telegram đã ghi nhận mốc thì thôi gửi mốc: nó đánh số lại từ số nhỏ hơn vẫn không mất tin.
    cho(|| gia.lan("getUpdates").last().is_some_and(|t| t["offset"].is_null())).await;
    gia.them(tin(7, "may-la", 0));
    cho(|| gia.lan("sendMessage").len() == 3).await;

    // Máy khác cùng hỏi tin: nói ra ở sức khoẻ, không chép lời thô của Telegram.
    *gia.bi_409.lock().expect("khoá") = true;
    let suc_khoe = || async { qt(&st, "GET", "/api/modules/telegram-bot/suc-khoe", Value::Null).await.1 };
    for _ in 0..100 {
        if suc_khoe().await["ok"] == json!(false) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    let v = suc_khoe().await;
    assert!(v["loi"].as_str().is_some_and(|l| l.contains("nơi khác")) && !v.to_string().contains("LOI-THO"), "{v}");
}

#[tokio::test]
async fn moc_cu_hoac_cua_bot_khac_thi_bo() {
    let (goc, gia) = may_gia().await;
    for (moc, con) in [
        (json!({"bot": "100200", "moc": 900, "luc": unix_now_secs() - 60}), true),
        (json!({"bot": "100200", "moc": 900, "luc": unix_now_secs() - 90_000}), false),
        (json!({"bot": "777", "moc": 900, "luc": unix_now_secs()}), false),
        (json!([]), false),
    ] {
        let tam = Tam::tao(&["telegram-bot"]);
        tam.ghi("du_lieu/telegram-bot/da_nhan.json", &moc);
        let st = tam.trang_thai();
        gia.goi.lock().expect("khoá").clear();
        assert_eq!(qt(&st, "POST", CAI, cau_hinh(&goc, "hoi_vong")).await.0, 200);
        cho(|| !gia.lan("getUpdates").is_empty()).await;
        assert_eq!(gia.lan("getUpdates")[0]["offset"], if con { json!(901) } else { Value::Null }, "{moc}");
        assert_eq!(qt(&st, "DELETE", "/api/modules/telegram-bot/khoa", Value::Null).await.0, 200);
    }
}

#[test]
fn kieu_chu_bo_dau_va_tinh_vi_tri_theo_utf16() {
    // «📝» dài 2 đơn vị UTF-16; «Ổ» và «Ớ» dài 1.
    let k = kieu_chu::doc("# 📝 SỔ GHI NHỚ\n---\n1. **bà** nội\n↳ dòng phụ\n💡 Xoá thì nhắn: quên số 1");
    assert_eq!(k.chu, "📝 SỔ GHI NHỚ\n━━━━━━━━━━━━━━━\n1. bà nội\n↳ dòng phụ\n💡 Xoá thì nhắn: quên số 1");
    let doan = json!([{"start": 0, "len": 13, "st": ["c_db342e", "b", "f_18"]}, {"start": 30, "len": 2, "st": ["c_db342e", "b"]},
        {"start": 33, "len": 2, "st": ["b"]}]);
    assert_eq!(k.zalo_bot(), doan);
    assert_eq!(k.zalo_ca_nhan()[0], json!({"start": 0, "len": 13, "st": "c_db342e,b,f_18"}));
    assert_eq!(k.telegram()[1], json!({"type": "bold", "offset": 30, "length": 2}));

    // Dấu lẻ, dấu không ôm sát chữ, thẻ từ hashtag và số không phải số thứ tự: để nguyên, không kéo lệch dòng sau.
    for giu in ["2 ** 3 ** 4", "**lẻ\nđậm**", "#nha", "3.5 độ", "2026. Hết", "--", "<b>x</b> [a](https://vi-du.example)", "****"] {
        let k = kieu_chu::doc(giu);
        assert!(k.chu == giu && !k.co_kieu(), "{giu}: {k:?}");
    }
}

#[test]
fn cat_tin_dai_khong_vo_kieu_chu() {
    let dai = format!("mở đầu\n1. a\n**{}** hết", "đ🙂".repeat(40));
    let phan = kieu_chu::tach(&dai, 50, 9);
    assert!(phan.len() > 2, "{phan:?}");
    let mut dam = 0;
    for p in &phan {
        let u: Vec<u16> = p.chu.encode_utf16().collect();
        assert!(u.len() <= 50 && !p.chu.contains('*'), "{p:?}");
        for d in p.telegram().as_array().expect("mảng") {
            let (a, n) = (d["offset"].as_u64().expect("số") as usize, d["length"].as_u64().expect("số") as usize);
            let doan = String::from_utf16(&u[a..a + n]).expect("không cắt giữa một ký tự");
            assert!(doan == "1." || doan.chars().all(|c| "đ🙂".contains(c)), "{doan}");
            dam += if doan == "1." { 0 } else { n };
        }
    }
    assert_eq!(dam, 120, "cả đoạn đậm vẫn đậm dù bị cắt qua nhiều tin");
    let cut = kieu_chu::tach(&"a\n".repeat(100), 50, 2);
    assert!(cut.len() == 2 && cut[1].chu.ends_with('…'));
}

#[tokio::test]
async fn kenh_gui_dung_kieu_va_bi_tu_choi_thi_con_chu_thuan() {
    let (goc, gia) = may_gia().await;
    let tam = Tam::tao(&["telegram-bot", "zalo-bot"]);
    let st = tam.trang_thai();
    assert_eq!(qt(&st, "POST", CAI, cau_hinh(&goc, "")).await.0, 200);
    let zalo = json!({"cau_hinh": {"bot_token": [TOKEN], "goc_thu": goc, "danh_sach_dich": r#"[{"id":"chu","chat_id":"c1","bot":0}]"#}});
    assert_eq!(qt(&st, "POST", "/api/modules/zalo-bot/cai", zalo).await.0, 200);
    let than = |chu: &str| json!({"kenh_id": "chu", "noi_dung": {"van_ban": chu}});
    for (module, khoa, tu_choi) in [
        ("telegram-bot", "entities", (400, json!({"ok": false}))),
        ("zalo-bot", "text_styles", (200, json!({"ok": false, "error_code": 400}))),
    ] {
        let duong = format!("/api/gui/{module}");
        gia.goi.lock().expect("khoá").clear();
        assert_eq!(qt(&st, "POST", &duong, than("# A\n<b>x</b>")).await.0, 200);
        let gui = gia.lan("sendMessage");
        assert_eq!((gui.len(), &gui[0]["text"]), (1, &json!("A\n<b>x</b>")), "{gui:?}");
        assert!(gui[0][khoa].as_array().is_some_and(|d| d.len() == 1) && gui[0]["parse_mode"].is_null(), "{gui:?}");

        // Từ chối rõ ràng: gửi lại chữ thuần đúng một lần. Chữ không có kiểu thì không có gì để thử lại.
        gia.gui.lock().expect("khoá").push(tu_choi.clone());
        assert_eq!(qt(&st, "POST", &duong, than("# B")).await.0, 200);
        let gui = gia.lan("sendMessage");
        assert!(gui.len() == 3 && gui[2][khoa].is_null() && gui[2]["text"] == json!("B"), "{gui:?}");
        gia.gui.lock().expect("khoá").push(tu_choi);
        assert_eq!(qt(&st, "POST", &duong, than("C")).await.0, 502);
        assert_eq!(gia.lan("sendMessage").len(), 4);
        // Máy chủ hỏng giữa chừng: tin có thể đã đi, không gửi lại.
        gia.gui.lock().expect("khoá").push((500, json!({})));
        assert_eq!(qt(&st, "POST", &duong, than("# D")).await.0, 502);
        assert_eq!(gia.lan("sendMessage").len(), 5);
    }
}

/// Kênh giả: đích `<bot>-<số>`, mỗi tin mất 300 ms để giữ chỗ gửi đồng thời.
#[derive(Default)]
struct Kenh {
    bot: Vec<&'static str>,
    dich: Vec<&'static str>,
    tin: Mutex<Vec<(String, String)>>,
}

impl KenhRaProvider for Kenh {
    fn id(&self) -> &str {
        "kenh-gia"
    }
    fn kenh_ra(&self) -> Result<Vec<KenhDich>, String> {
        Ok(self.dich.iter().map(|d| KenhDich { kenh_id: (*d).into(), ten: None }).collect())
    }
    fn gui_tin(&self, dich: KenhDich, noi_dung: Value) -> BoxFuture<'_, Result<Value, String>> {
        Box::pin(async move {
            tokio::time::sleep(Duration::from_millis(300)).await;
            self.tin.lock().expect("khoá").push((dich.kenh_id, noi_dung["van_ban"].as_str().unwrap_or("").to_string()));
            Ok(json!({"ok": true}))
        })
    }
    fn cac_bot(&self) -> Vec<BotRa> {
        self.bot.iter().enumerate().map(|(i, t)| BotRa { ma: format!("10{i}"), ten: (*t).into() }).collect()
    }
    fn bot_cua(&self, kenh_id: &str) -> Option<usize> {
        let bot = kenh_id.split('-').next()?;
        self.bot.iter().position(|b| *b == bot)
    }
}

fn gan_kenh(tam: &Tam, bot: &[&'static str], dich: &[&'static str]) -> (AppState, Arc<Kenh>) {
    tam.ghi("modules/kenh-gia/manifest.json", &json!({"id": "kenh-gia", "ten": "Kênh giả", "tien_to": "kenhgia", "truong_cau_hinh": []}));
    let st = tam.trang_thai();
    let k = Arc::new(Kenh { bot: bot.to_vec(), dich: dich.to_vec(), tin: Mutex::default() });
    st.quan_tri.gui_ra.dang_ky(k.clone());
    (st, k)
}

#[tokio::test]
async fn neu_dich_danh_bot_khong_doan() {
    let tam = Tam::tao(&[]);
    let (st, k) = gan_kenh(&tam, &["nha", "viec", "moi", "trung", "trung"], &["nha-1", "viec-1", "viec-2"]);
    let gui = async |than: Value| {
        let mut than = than;
        than["noi_dung"] = json!({"van_ban": "a"});
        let (ma, v) = qt(&st, "POST", "/api/gui/kenh-gia", than).await;
        (ma, v["error"]["code"].as_str().unwrap_or("").to_string(), v)
    };
    for (than, ma, code) in [
        (json!({}), 400, "bot_required"),
        (json!({"bot": "la"}), 404, "bot_khong_co"),
        (json!({"bot": "moi"}), 400, "bot_chua_co_nguoi_nhan"),
        (json!({"bot": "moi", "kenh_id": "nha-1"}), 400, "bot_chua_co_nguoi_nhan"),
        (json!({"bot": "nha", "kenh_id": "viec-1"}), 400, "bot_khong_khop"),
        (json!({"bot": "viec"}), 400, "kenh_required"),
        (json!({"bot": "viec", "kenh_id": "khong-co"}), 404, "kenh_khong_co"),
        (json!({"bot": "trung"}), 400, "bot_trung_ten"),
        (json!({"bot": 1}), 400, "invalid_request"),
    ] {
        let (m, c, v) = gui(than.clone()).await;
        assert_eq!((m, c.as_str()), (ma, code), "{than}: {v}");
    }
    assert!(k.tin.lock().expect("khoá").is_empty(), "từ chối thì không tin nào được đi");

    // Nêu bằng tên hay bằng mã đều được, câu trả lời nói bot nào đã gửi; nêu đích thì bot suy từ đích.
    for (than, dich, bot) in [
        (json!({"bot": "nha"}), "nha-1", "nha"),
        (json!({"bot": "101", "kenh_id": "viec-2"}), "viec-2", "viec"),
        (json!({"kenh_id": "viec-1"}), "viec-1", "viec"),
    ] {
        let (ma, _, v) = gui(than).await;
        assert_eq!((ma, v), (200, json!({"ok": true, "kenh": dich, "bot": bot})));
    }
}

#[tokio::test]
async fn zalo_hai_bot_trung_ten_khong_lang_le_lay_bot_dau() {
    let (goc, gia) = may_gia().await;
    let tam = Tam::tao(&["zalo-bot"]);
    let st = tam.trang_thai();
    let cai = |bot: Value| json!({"cau_hinh": {"bot_token": [TOKEN, TOKEN.replace("100200", "300400")], "ten_bot": "nha, nha", "goc_thu": goc,
        "danh_sach_dich": json!([{"id": "chu", "chat_id": "c1", "bot": bot}]).to_string()}});
    let (ma, v) = qt(&st, "POST", "/api/modules/zalo-bot/cai", cai(json!("nha"))).await;
    assert!(ma == 400 && v["loi"].as_str().is_some_and(|l| l.contains("cùng tên")), "{v}");
    // Nêu số thứ tự thì rõ ràng: qua được bước đọc cấu hình, tới bước kiểm token (máy giả chỉ biết bot đầu).
    let (_, v) = qt(&st, "POST", "/api/modules/zalo-bot/cai", cai(json!(1))).await;
    assert!(!v["loi"].as_str().unwrap_or("").contains("cùng tên") && !gia.lan("getMe").is_empty(), "{v}");
}

#[tokio::test]
async fn so_thong_bao_bat_tat_rieng_va_giu_cau_hinh_cu() {
    let tam = Tam::tao(&["mikrotik-routeros", "tuvanhanh"]);
    let khach = khoa_khach(&tam);
    let (st, k) = gan_kenh(&tam, &[], &["chu", "vo"]);
    let rut = || std::mem::take(&mut *k.tin.lock().expect("khoá"));
    let mot = |kenh: &str, chu: &str| (kenh.to_string(), chu.to_string());

    for (pt, duong) in [("GET", "/api/thong-bao"), ("PUT", "/api/thong-bao/nguoi_la"), ("DELETE", "/api/thong-bao/nguoi_la")] {
        assert_eq!(goi(&st, pt, duong, None, json!({})).await.0, 401, "{pt} {duong}");
        assert_eq!(goi(&st, pt, duong, Some(&khach), json!({})).await.0, 403, "{pt} {duong}");
    }

    // Chưa chọn gì: không gửi đi đâu và nói rõ vì sao.
    let su_kien = async |ma: &str| {
        let (m, v) = qt(&st, "GET", "/api/thong-bao", Value::Null).await;
        assert_eq!(m, 200, "{v}");
        v["su_kien"].as_array().expect("mảng").iter().find(|s| s["ma"] == json!(ma)).cloned().unwrap_or(Value::Null)
    };
    let e = thong_bao::gui(&st, "tuvanhanh", "a").await.expect_err("chưa có nơi nhận");
    assert!(e.contains("chưa khai nơi nhận"), "{e}");
    let v = su_kien("tuvanhanh").await;
    assert_eq!((&v["lan_cuoi"]["ok"], &v["khong_gui_vi"]), (&json!(false), &json!("chưa khai nơi nhận báo tin")), "{v}");
    assert!(rut().is_empty());

    // Cấu hình cũ của cả nhà vẫn chạy như trước: tin module không xét công tắc, tin của lõi thì có.
    let chung = |bat: bool| json!({"bat": bat, "dich": [{"module": "kenh-gia", "kenh_id": "chu"}]});
    assert_eq!(qt(&st, "PUT", "/api/so-thiet-bi/bao", chung(false)).await.0, 200);
    thong_bao::gui(&st, "tuvanhanh", "b").await.expect("gửi");
    thong_bao::bao_loi(&st, "nguoi_la", "b2").await;
    assert_eq!(rut(), [mot("chu", "b")]);
    assert_eq!(qt(&st, "PUT", "/api/so-thiet-bi/bao", chung(true)).await.0, 200);
    thong_bao::bao_loi(&st, "nguoi_la", "c").await;
    assert_eq!(rut(), [mot("chu", "c")]);
    assert_eq!(su_kien("nguoi_la").await["nguon"], "dung_chung");

    // Sai thì không lưu gì.
    for (duong, than, ma) in [
        ("/api/thong-bao/khong-co", json!({"bat": false, "dich": []}), 404),
        ("/api/thong-bao/tuvanhanh", json!({"bat": true, "dich": []}), 400),
        ("/api/thong-bao/tuvanhanh", json!({"dich": []}), 400),
        ("/api/thong-bao/tuvanhanh", json!({"bat": true, "dich": [{"module": "kenh-gia"}]}), 400),
        ("/api/thong-bao/tuvanhanh", json!({"bat": true, "dich": [{"module": "kenh-gia", "kenh_id": "la"}]}), 404),
        ("/api/thong-bao/tuvanhanh", json!({"bat": true, "dich": [{"module": "kenh-gia", "kenh_id": "chu", "bot": "x"}]}), 404),
    ] {
        assert_eq!(qt(&st, "PUT", duong, than.clone()).await.0, ma, "{duong} {than}");
    }
    assert!(tam.doc("thong_bao.json").is_empty());

    // Mục riêng chỉ đổi đúng sự kiện đó; tắt là tắt hẳn, không rơi về nơi nhận chung.
    let rieng = |bat: bool| json!({"bat": bat, "dich": [{"module": "kenh-gia", "kenh_id": "vo"}, {"module": "kenh-gia", "kenh_id": "vo"}]});
    let (ma, v) = qt(&st, "PUT", "/api/thong-bao/tuvanhanh", rieng(true)).await;
    assert_eq!((ma, &v["dich"]), (200, &json!([{"module": "kenh-gia", "kenh_id": "vo"}])), "{v}");
    thong_bao::gui(&st, "tuvanhanh", "d").await.expect("gửi");
    thong_bao::gui(&st, "mikrotik-routeros", "e").await.expect("gửi");
    assert_eq!(rut(), [mot("vo", "d"), mot("chu", "e")]);
    assert_eq!(qt(&st, "PUT", "/api/thong-bao/tuvanhanh", rieng(false)).await.0, 200);
    assert!(thong_bao::gui(&st, "tuvanhanh", "f").await.expect_err("đang tắt").contains("đang tắt"));
    assert!(rut().is_empty());
    use std::os::unix::fs::PermissionsExt;
    assert_eq!(std::fs::metadata(tam.duong("thong_bao.json")).expect("tệp").permissions().mode() & 0o777, 0o600);

    // Bỏ mục riêng thì theo nhà lại; sổ hỏng thì không gửi bừa và không ghi đè.
    assert_eq!(qt(&st, "DELETE", "/api/thong-bao/tuvanhanh", Value::Null).await.0, 200);
    assert_eq!(qt(&st, "DELETE", "/api/thong-bao/tuvanhanh", Value::Null).await.0, 404);
    thong_bao::gui(&st, "tuvanhanh", "g").await.expect("gửi");
    assert_eq!(rut(), [mot("chu", "g")]);
    std::fs::write(tam.duong("thong_bao.json"), "{hong").expect("ghi");
    assert!(thong_bao::gui(&st, "tuvanhanh", "h").await.is_err());
    assert_eq!(qt(&st, "PUT", "/api/thong-bao/tuvanhanh", rieng(true)).await.0, 503);
    assert!(rut().is_empty() && tam.doc("thong_bao.json") == "{hong");
}

#[tokio::test]
async fn cham_tran_gui_ra_thi_cho_luot_khong_bo_tin() {
    let tam = Tam::tao(&["tuvanhanh"]);
    let (st, k) = gan_kenh(&tam, &[], &["chu"]);
    let than = json!({"bat": true, "dich": [{"module": "kenh-gia", "kenh_id": "chu"}]});
    assert_eq!(qt(&st, "PUT", "/api/so-thiet-bi/bao", than).await.0, 200);
    // Cổng cho 8 lượt đồng thời: tám tin đầu giữ hết chỗ, các tin sau bị 429.
    let mut viec = tokio::task::JoinSet::new();
    for i in 0..10 {
        let st = st.clone();
        viec.spawn(async move { thong_bao::gui(&st, "tuvanhanh", &format!("t{i}")).await });
    }
    tokio::time::sleep(Duration::from_millis(100)).await;
    // Tin của lõi phát từ webhook: trả về ngay, phần chờ lượt nằm ở nền.
    let luc = std::time::Instant::now();
    thong_bao::bao_loi(&st, "nguoi_la", "la").await;
    assert!(luc.elapsed() < Duration::from_millis(250), "không được giữ webhook: {:?}", luc.elapsed());
    while let Some(kq) = viec.join_next().await {
        kq.expect("việc").expect("mọi tin đều phải tới");
    }
    cho(|| k.tin.lock().expect("khoá").len() == 11).await;
}

#[tokio::test]
async fn loi_gui_noi_ro_co_chac_chua_di() {
    let (goc, gia, may) = may_gia_tat_duoc().await;
    let tam = Tam::tao(&["telegram-bot", "zalo-bot"]);
    let st = tam.trang_thai();
    assert_eq!(qt(&st, "POST", CAI, cau_hinh(&goc, "")).await.0, 200);
    let zalo = json!({"cau_hinh": {"bot_token": [TOKEN], "goc_thu": goc, "danh_sach_dich": r#"[{"id":"chu","chat_id":"c1","bot":0}]"#}});
    assert_eq!(qt(&st, "POST", "/api/modules/zalo-bot/cai", zalo).await.0, 200);
    let nha = CongNha::moi(&st);
    let hai = ["telegram-bot", "zalo-bot"];
    let loi = |ma: i64| json!({"ok": false, "error_code": ma, "parameters": {"retry_after": 99}});
    let dai = format!("{0}\n{0}", "x".repeat(3000));
    for module in hai {
        // Từ chối tạm thời có thân lỗi: chắc. Thân không đọc được, từ chối hẳn, hay tin dài đã đi một phần: không.
        for (tra, chu, chac) in [
            (vec![(429, loi(429))], "a", true),
            (vec![(503, loi(503))], "a", true),
            (vec![(503, Value::Null)], "a", false),
            (vec![(403, loi(403))], "a", false),
            (vec![(200, json!({"ok": true})), (429, loi(429))], dai.as_str(), false),
        ] {
            *gia.gui.lock().expect("khoá") = tra.clone();
            let e = nha.gui_nguoi(module, "chu", "11", chu).await.expect_err("phải hỏng");
            assert_eq!(e.chac_chua_gui, chac, "{module} {tra:?}: {e:?}");
            assert_eq!(e.thong_diep.contains("nguoi_nhan_tu_choi"), tra[0].0 == 403, "{e:?}");
        }
        // Khách gọi HTTP vẫn nhận đúng mã và câu cũ.
        *gia.gui.lock().expect("khoá") = vec![(503, loi(503))];
        let (ma, v) = qt(&st, "POST", &format!("/api/gui/{module}"), json!({"kenh_id": "chu", "noi_dung": {"van_ban": "a"}})).await;
        assert_eq!((ma, &v["error"]["message"], &v["error"]["code"]), (502, &json!("Gửi thất bại."), &json!("gui_that_bai")), "{v}");
        assert!(!v.to_string().contains("chac_chua_gui"));
    }

    // Máy chủ tắt hẳn, hay module kênh không chạy: chưa có gì rời máy.
    may.abort();
    let _ = may.await;
    for module in hai.into_iter().chain(["khong-chay"]) {
        assert!(nha.gui_nguoi(module, "chu", "11", "a").await.expect_err("tắt").chac_chua_gui, "{module}");
    }
    // Nối được, nhận yêu cầu rồi đứt: có thể đã tới, và không được tự gửi lần hai.
    let nghe = tokio::net::TcpListener::bind(goc.trim_start_matches("http://")).await.expect("mở lại cổng");
    let so = Arc::new(Mutex::new(0));
    let dem = so.clone();
    tokio::spawn(async move {
        while let Ok((s, _)) = nghe.accept().await {
            let _ = s.readable().await;
            let _ = s.try_read(&mut [0; 4096]);
            *dem.lock().expect("khoá") += 1;
        }
    });
    for module in hai {
        assert!(!nha.gui_nguoi(module, "chu", "11", "a").await.expect_err("đứt").chac_chua_gui, "{module}");
    }
    assert_eq!(*so.lock().expect("khoá"), 2);
}
