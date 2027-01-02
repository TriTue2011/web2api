//! zalo-bot — kênh hai chiều qua Zalo Bot Platform (bản Rust của `modules/zalo-bot`).
//!
//! Gửi: mỗi đích khai rõ bot nào gửi, không có «bot mặc định» — sai bot thì tin đi nhầm chỗ mà Zalo vẫn báo thành công.
//! Nhận: qua cửa webhook của lõi (`POST /api/webhook/zalo-bot/<bí mật>`); lõi xác thực, module chỉ dịch thành tin chuẩn.
//! Nhiều bot chung một URL và nội dung Zalo gửi không nói bot nào, nên tin từ chat không khớp đích đã khai thì bỏ.
//! Địa chỉ gọi cố định; token nằm trong URL nên không câu lỗi hay dòng log nào được chứa URL.
//!
//! Khác bản Python, có chủ ý: lúc cài gọi `getMe` cho từng bot để biết token nào hỏng; chưa nối được tới Zalo thì gửi lại một
//! lần; đích trùng `id` hoặc trùng cuộc chat bị từ chối lúc cài thay vì lặng lẽ dùng đích đầu.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use reqwest::Method;
use serde_json::{Map, Value, json};

use super::{BoiCanh, BoxFuture, CachGoi, LoiGoi, ModuleRust, PhamVi, doc_mang, goi_http, kieu_chu, sach};
use super::telegram_bot::{HongGui, ma_bot, tu_choi_tam_thoi};
use crate::chuyen_tiep_openai::ds_khoa;
use crate::quan_tri::gui_ra::{BotRa, KenhDich, KenhRaProvider};
use crate::quan_tri::webhook::{CauHinhWebhook, WebhookProvider};
use crate::thoi_gian::ghi_iso_utc_secs;

const GOC: &str = "https://bot-api.zaloplatforms.com";
/// Zalo nhận tối đa 2000 ký tự một tin.
const GIOI_HAN_TIN: usize = 1990;
const TIN_TOI_DA: usize = 5;
/// Trần văn bản của cổng kênh vào; dài hơn thì cổng bỏ cả tin.
const VAN_BAN_VAO_TOI_DA: usize = 4000;

struct Bot {
    ten: String,
    token: String,
}

struct Dich {
    id: String,
    ten: String,
    chat_id: String,
    bot: usize,
}

struct ZaloBot {
    id: String,
    goc: String,
    bots: Vec<Bot>,
    dich: Vec<Dich>,
    cach: CachGoi,
    bo_qua_chat_la: AtomicU64,
    ly_do_bo_cuoi: Mutex<&'static str>,
}

pub(super) fn dung(bc: &BoiCanh<'_>) -> Result<Arc<dyn ModuleRust>, String> {
    let token = ds_khoa(bc.cau_hinh.get("bot_token").unwrap_or(&Value::Null));
    if token.is_empty() {
        return Err("Chưa nhập token bot nào (trường bot_token).".into());
    }
    // Token đi vào ĐƯỜNG DẪN: ký tự lạ có thể đổi hẳn địa chỉ được gọi.
    if token.iter().any(|t| !t.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b':' | b'_' | b'-'))) {
        return Err("Có token bot chứa ký tự lạ; chép lại đúng token Zalo cấp.".into());
    }
    let ten: Vec<&str> = bc.chu("ten_bot").split([',', '\n']).map(str::trim).collect();
    let bots: Vec<Bot> = token
        .into_iter()
        .enumerate()
        .map(|(i, token)| Bot {
            ten: ten.get(i).filter(|t| !t.is_empty()).map_or_else(|| format!("bot-{}", i + 1), |t| (*t).to_string()),
            token,
        })
        .collect();
    let dich = doc_dich(bc.cau_hinh.get("danh_sach_dich"), &bots)?;
    Ok(Arc::new(ZaloBot {
        id: bc.id.into(),
        goc: bc.goc(GOC),
        bots,
        dich,
        cach: CachGoi {
            cho_phep_loopback: bc.cho_phep_loopback,
            pham_vi: PhamVi::Internet,
            kiem_tls: true,
            het_gio: Duration::from_secs(30),
            tran_byte: 256 * 1024,
        },
        bo_qua_chat_la: AtomicU64::new(0),
        ly_do_bo_cuoi: Mutex::new(""),
    }))
}

fn doc_dich(v: Option<&Value>, bots: &[Bot]) -> Result<Vec<Dich>, String> {
    let mut ra: Vec<Dich> = Vec::new();
    for (i, muc) in doc_mang(v, "danh_sach_dich")?.iter().enumerate() {
        // Mã chat và số thứ tự bot có thể gõ là chữ hoặc số.
        let chu = |k: &str| match &muc[k] {
            Value::String(s) => s.trim().to_string(),
            Value::Number(n) => n.to_string(),
            _ => String::new(),
        };
        let (id, chat_id, ten_bot) = (chu("id"), chu("chat_id"), chu("bot"));
        if id.is_empty() || chat_id.is_empty() {
            return Err(format!("Đích thứ {} thiếu «id» hoặc «chat_id».", i + 1));
        }
        // Số JSON luôn là số thứ tự 0, 1, 2… như bản cũ; chuỗi là tên bot, trùng cả
        // tên lẫn thứ tự thì tên thắng, không có tên ấy mới hiểu chuỗi là số thứ tự.
        let bot = if muc["bot"].is_number() {
            ten_bot.parse::<usize>().ok().filter(|n| *n < bots.len())
        } else {
            if bots.iter().filter(|b| b.ten == ten_bot).count() > 1 {
                return Err(format!("Đích «{id}» nêu bot «{ten_bot}» nhưng có nhiều bot cùng tên đó; hãy đặt tên khác nhau hoặc nêu số thứ tự."));
            }
            let theo_ten = bots.iter().position(|b| b.ten == ten_bot);
            let theo_so = ten_bot.parse::<usize>().ok().filter(|n| *n < bots.len());
            theo_ten.or(theo_so)
        }
        .ok_or_else(|| format!("Đích «{id}» phải nêu «bot» là tên bot hoặc số thứ tự 0, 1, 2…"))?;
        if ra.iter().any(|d| d.id == id || d.chat_id == chat_id) {
            return Err(format!("Đích «{id}» bị trùng «id» hoặc «chat_id» với đích khác."));
        }
        let ten = Some(chu("ten")).filter(|t| !t.is_empty()).unwrap_or_else(|| id.clone());
        ra.push(Dich { id, ten, chat_id, bot });
    }
    Ok(ra)
}

#[cfg(test)]
mod kiem_doc_dich {
    use super::*;

    #[test]
    fn so_la_thu_tu_chuoi_la_ten_bot() {
        let bots = vec![
            Bot { ten: "1".into(), token: "token-gia-1".into() },
            Bot { ten: "2".into(), token: "token-gia-2".into() },
        ];
        let dich = doc_dich(
            Some(&json!([
                {"id": "a", "chat_id": "chat-a", "bot": "1"},
                {"id": "b", "chat_id": "chat-b", "bot": 1},
            ])),
            &bots,
        )
        .expect("đích hợp lệ");
        assert_eq!(dich[0].bot, 0, "chuỗi «1» là tên bot đầu tiên, tên thắng thứ tự");
        assert_eq!(dich[1].bot, 1, "số 1 là số thứ tự như bản cũ");
    }
}

impl ZaloBot {
    async fn goi(&self, bot: usize, lenh: &str, than: Option<&Value>) -> Result<(u16, Value), LoiGoi> {
        let url = format!("{}/bot{}/{lenh}", self.goc, self.bots[bot].token);
        let pt = if than.is_some() { Method::POST } else { Method::GET };
        let gan = |yc: reqwest::RequestBuilder| match than {
            Some(t) => yc.json(t),
            None => yc,
        };
        let mut tra = goi_http(self.cach, pt.clone(), &url, gan).await;
        if matches!(tra, Err(LoiGoi::KhongNoiDuoc)) {
            tra = goi_http(self.cach, pt, &url, gan).await;
        }
        tra.map(|t| (t.ma, t.json()))
    }

    /// Lỗi kèm số phần của tin đã đi trước đó.
    async fn gui(&self, dich: &Dich, van_ban: &str) -> Result<(), (HongGui, usize)> {
        let phan = kieu_chu::tach(van_ban, GIOI_HAN_TIN, TIN_TOI_DA);
        if phan.is_empty() {
            return Err((HongGui { ma: "noi_dung_sai", chac_chua_gui: false }, 0));
        }
        for (i, p) in phan.iter().enumerate() {
            let mut than = json!({"chat_id": dich.chat_id, "text": p.chu});
            if p.co_kieu() {
                than["text_styles"] = p.zalo_bot();
            }
            let mang = |e| (HongGui::mang(e), i);
            let (mut ma, mut v) = self.goi(dich.bot, "sendMessage", Some(&than)).await.map_err(mang)?;
            // Zalo nói yêu cầu sai là chắc chắn chưa gửi: có thể do kiểu chữ, gửi lại chữ thuần một lần còn hơn mất tin.
            if (ma == 400 || v["error_code"] == json!(400)) && than.as_object_mut().is_some_and(|t| t.remove("text_styles").is_some()) {
                (ma, v) = self.goi(dich.bot, "sendMessage", Some(&than)).await.map_err(mang)?;
            }
            if ma == 200 && v["ok"] == json!(true) {
                continue;
            }
            // Zalo để mã lỗi trong thân, nhiều khi HTTP vẫn là 200.
            let ly_do = match (ma, v["error_code"].as_i64().unwrap_or(0)) {
                (429, _) | (_, 429) => "het_han_muc",
                (410, _) | (_, 410) => "chat_sai",
                (403, _) | (_, 403) => "nguoi_nhan_tu_choi",
                (500.., _) | (_, 500..) => "may_chu_loi",
                (400..=499, _) | (_, 400..=499) => "yeu_cau_sai",
                _ => "phan_hoi_sai",
            };
            return Err((HongGui { ma: ly_do, chac_chua_gui: tu_choi_tam_thoi(ma, &v) }, i));
        }
        Ok(())
    }

    fn chuan_hoa(&self, yc: &Value) -> Result<Value, &'static str> {
        let tin = &yc["result"]["message"];
        if !tin.is_object() {
            return Err("payload_sai");
        }
        // Ảnh, nhãn dán và sự kiện khác không có `text` nên tự rớt ở đây.
        let van_ban: String = tin["text"]
            .as_str()
            .unwrap_or("")
            .chars()
            .filter(|c| !c.is_control() || matches!(c, '\n' | '\t'))
            .collect();
        let van_ban: String = van_ban.trim().chars().take(VAN_BAN_VAO_TOI_DA).collect();
        if van_ban.is_empty() {
            return Err("khong_phai_van_ban");
        }
        let chu = |v: &Value| match v {
            Value::String(s) => s.trim().to_string(),
            Value::Number(n) => n.to_string(),
            _ => String::new(),
        };
        // Người gửi là `from.id`, không phải `chat.id`: trong nhóm hai mã khác nhau, lẫn là cấp nhầm quyền cho cả nhóm.
        let (nguoi_gui, chat_id, ma_tin) = (chu(&tin["from"]["id"]), chu(&tin["chat"]["id"]), chu(&tin["message_id"]));
        if nguoi_gui.is_empty() || ma_tin.is_empty() {
            return Err("payload_sai");
        }
        let Some(dich) = self.dich.iter().find(|d| d.chat_id == chat_id) else {
            self.bo_qua_chat_la.fetch_add(1, Ordering::Relaxed);
            return Err("chat_la");
        };
        let luc = tin["date"].as_i64().map(|d| ghi_iso_utc_secs(if d >= 1_000_000_000_000 { d / 1000 } else { d }));
        Ok(json!({
            // Mã tin của hai bot khác nhau có thể trùng.
            "id_tin": format!("{}:{ma_tin}", self.bots[dich.bot].ten),
            "nguoi_gui": nguoi_gui,
            "noi_gui": dich.id,
            // Không rõ loại chat thì coi là nhóm, tức chặt hơn.
            "la_nhom": !tin["chat"]["chat_type"].as_str().is_some_and(|t| t.eq_ignore_ascii_case("PRIVATE")),
            "ten_tu_khai": sach(tin["from"]["display_name"].as_str().unwrap_or(""), 60),
            "van_ban": van_ban,
            "luc": luc,
        }))
    }
}

impl ModuleRust for ZaloBot {
    fn kiem(&self) -> BoxFuture<'_, Result<Map<String, Value>, String>> {
        Box::pin(async move {
            for (i, b) in self.bots.iter().enumerate() {
                let (ma, v) = self
                    .goi(i, "getMe", None)
                    .await
                    .map_err(|e| format!("Không gọi được Zalo: {}.", e.cau()))?;
                if ma != 200 || v["ok"] != json!(true) {
                    // Giới hạn lượt và lỗi máy chủ là thoáng qua, không phải token hỏng.
                    let ma_loi = v["error_code"].as_i64().unwrap_or(i64::from(ma));
                    return Err(match ma_loi {
                        429 => format!("Zalo đang giới hạn số lượt hỏi bot «{}», thử lại sau; chưa kết luận được token.", b.ten),
                        500.. => format!("Zalo đang lỗi máy chủ (mã {ma_loi}) khi kiểm bot «{}», thử lại sau; chưa kết luận được token.", b.ten),
                        _ => format!("Zalo không nhận token của bot «{}».", b.ten),
                    });
                }
            }
            Ok(Map::new())
        })
    }

    /// Không gọi mạng: sức khoẻ được hỏi thường xuyên.
    fn suc_khoe(&self) -> BoxFuture<'_, Value> {
        Box::pin(async move {
            json!({
                "ok": true, "so_bot": self.bots.len(), "so_dich": self.dich.len(), "che_do_nhan": "webhook",
                "bo_qua_chat_la": self.bo_qua_chat_la.load(Ordering::Relaxed),
                "loi_cuoi": *self.ly_do_bo_cuoi.lock().unwrap_or_else(PoisonError::into_inner),
            })
        })
    }

    fn kenh_ra(self: Arc<Self>) -> Option<Arc<dyn KenhRaProvider>> {
        Some(self)
    }

    fn webhook(self: Arc<Self>) -> Option<Arc<dyn WebhookProvider>> {
        Some(self)
    }
}

impl KenhRaProvider for ZaloBot {
    fn id(&self) -> &str {
        &self.id
    }

    fn kenh_ra(&self) -> Result<Vec<KenhDich>, String> {
        Ok(self.dich.iter().map(|d| KenhDich { kenh_id: d.id.clone(), ten: Some(d.ten.clone()) }).collect())
    }

    fn cac_bot(&self) -> Vec<BotRa> {
        self.bots.iter().map(|b| BotRa { ma: ma_bot(&b.token).into(), ten: b.ten.clone() }).collect()
    }

    fn bot_cua(&self, kenh_id: &str) -> Option<usize> {
        self.dich.iter().find(|d| d.id == kenh_id).map(|d| d.bot)
    }

    fn gui_tin(&self, dich: KenhDich, noi_dung: Value) -> BoxFuture<'_, Result<Value, String>> {
        Box::pin(async move {
            let kq = match self.dich.iter().find(|d| d.id == dich.kenh_id) {
                None => Err((HongGui { ma: "dich_sai", chac_chua_gui: false }, 0)),
                // Zalo chỉ nhận ảnh qua URL công khai, không gửi riêng phần chữ.
                Some(_) if !noi_dung["_tep"].is_null() && !noi_dung["_tep"].as_array().is_some_and(Vec::is_empty) => {
                    Err((HongGui { ma: "kenh_khong_gui_duoc_tep", chac_chua_gui: false }, 0))
                }
                Some(d) => self.gui(d, noi_dung["van_ban"].as_str().unwrap_or("")).await,
            };
            Ok(match kq {
                Ok(()) => json!({"ok": true}),
                Err((h, da_gui)) => {
                    tracing::warn!(ma = h.ma, "zalo-bot: gửi không thành công");
                    h.tra(da_gui)
                }
            })
        })
    }
}

impl WebhookProvider for ZaloBot {
    fn id(&self) -> &str {
        &self.id
    }

    fn cau_hinh(&self) -> CauHinhWebhook {
        CauHinhWebhook { bi_mat: Some("bi_mat_webhook".into()), ..CauHinhWebhook::default() }
    }

    /// Kèm mã chat: mã tin của hai bot khác nhau có thể trùng, chỉ dùng mã tin thì tin của bot thứ hai bị coi là gửi lại.
    fn id_su_kien(&self, body: &Value) -> Option<String> {
        let tin = &body["result"]["message"];
        let ma = match &tin["message_id"] {
            Value::String(m) => m.trim().to_string(),
            Value::Number(n) => n.to_string(),
            _ => return None,
        };
        if ma.is_empty() {
            return None;
        }
        let chat = match &tin["chat"]["id"] {
            Value::String(c) => c.trim().to_string(),
            Value::Number(n) => n.to_string(),
            _ => String::new(),
        };
        Some(format!("zalo-{chat}-{ma}"))
    }

    /// Luôn nhận: trả lỗi thì Zalo gửi lại mãi một nội dung mà module không hiểu.
    fn xu_ly(&self, payload: Value) -> BoxFuture<'_, Result<Value, String>> {
        Box::pin(async move {
            let tin: Vec<Value> = match self.chuan_hoa(&payload) {
                Ok(t) => vec![t],
                Err(ly_do) => {
                    *self.ly_do_bo_cuoi.lock().unwrap_or_else(PoisonError::into_inner) = ly_do;
                    Vec::new()
                }
            };
            Ok(json!({"ok": true, "tin_vao": tin}))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn tu_choi_tep_khong_gui_rieng_phan_chu() {
        let nghe = tokio::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0)).await.expect("mở cổng");
        let bot = ZaloBot {
            id: "zalo-bot".into(),
            goc: format!("http://{}", nghe.local_addr().expect("cổng")),
            bots: vec![Bot { ten: "Thử".into(), token: "123:gia".into() }],
            dich: vec![Dich { id: "thu".into(), ten: "Thử".into(), chat_id: "c1".into(), bot: 0 }],
            cach: CachGoi {
                cho_phep_loopback: true,
                pham_vi: PhamVi::Internet,
                kiem_tls: true,
                het_gio: Duration::from_secs(3),
                tran_byte: 4096,
            },
            bo_qua_chat_la: AtomicU64::new(0),
            ly_do_bo_cuoi: Mutex::new(""),
        };
        let noi_dung = json!({"van_ban": "Thử", "_tep": [{"ten": "a.png", "kieu": "image/png", "du_lieu": "YWJj"}]});
        let dich = KenhDich { kenh_id: "thu".into(), ten: None };
        tokio::select! {
            _ = nghe.accept() => panic!("không được gọi API khi có tệp"),
            kq = bot.gui_tin(dich, noi_dung) => {
                assert_eq!(kq.expect("gửi"), json!({"ok": false, "ma": "kenh_khong_gui_duoc_tep", "chac_chua_gui": false}));
            }
        }
    }

    #[tokio::test]
    async fn kiem_gap_loi_may_chu_khong_noi_token_hong() {
        use axum::{Json, Router, http::StatusCode, routing::get};

        let nghe = tokio::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0)).await.expect("mở cổng");
        let goc = format!("http://{}", nghe.local_addr().expect("cổng"));
        let app = Router::new().route("/bot111:gia/getMe", get(|| async { (StatusCode::SERVICE_UNAVAILABLE, Json(json!({"ok": false}))) }));
        tokio::spawn(async move { axum::serve(nghe, app).await });
        let ch = json!({"bot_token": "111:gia", "goc_thu": goc, "danh_sach_dich": [{"id": "thu", "chat_id": "c1", "bot": 0}]});
        let bc = BoiCanh {
            id: "zalo-bot", tien_to: "zalo", cau_hinh: ch.as_object().expect("cấu hình"),
            cho_phep_loopback: true, thu_muc: "/x".into(), nha: None,
        };
        let loi = dung(&bc).expect("dựng").kiem().await.expect_err("phải báo lỗi máy chủ");
        assert!(loi.contains("503") && !loi.contains("không nhận token"), "{loi}");
    }

    #[test]
    fn so_chon_theo_chi_so_chuoi_hai_nghia_bi_tu_choi() {
        let bots = ["1", "2"].map(|ten| Bot { ten: ten.into(), token: "gia".into() });
        let dich = |bot: Value| json!([{"id": "thu", "chat_id": "c1", "bot": bot}]);
        let ds = doc_dich(Some(&dich(json!(1))), &bots).expect("chỉ số");
        assert_eq!(ds[0].bot, 1);
        assert_eq!(bots[ds[0].bot].ten, "2");
        assert!(doc_dich(Some(&dich(json!("1"))), &bots).is_err());
    }

    #[tokio::test]
    async fn gui_tin_bang_bot_thu_hai_khi_ten_bot_dau_la_mot() {
        use axum::{Json, Router, routing::post};

        let nghe = tokio::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0)).await.expect("mở cổng");
        let goc = format!("http://{}", nghe.local_addr().expect("cổng"));
        // Chỉ đầu nhận của bot thứ hai mới nhận được tin.
        let app = Router::new().route("/bot222:gia/sendMessage", post(|Json(tin): Json<Value>| async move {
            assert_eq!(tin["chat_id"], "c1");
            assert_eq!(tin["text"], "Thử");
            Json(json!({"ok": true}))
        }));
        tokio::spawn(async move { axum::serve(nghe, app).await });
        let ch = json!({"bot_token": "111:gia,222:gia", "ten_bot": "1,2", "goc_thu": goc,
            "danh_sach_dich": [{"id": "thu", "chat_id": "c1", "bot": 1}]});
        let bc = BoiCanh {
            id: "zalo-bot", tien_to: "zalo", cau_hinh: ch.as_object().expect("cấu hình"),
            cho_phep_loopback: true, thu_muc: "/x".into(), nha: None,
        };
        let kenh = dung(&bc).expect("dựng").kenh_ra().expect("kênh ra");
        let dich = KenhDich { kenh_id: "thu".into(), ten: None };
        let kq = kenh.gui_tin(dich, json!({"van_ban": "Thử"})).await.expect("gửi");
        assert_eq!(kq, json!({"ok": true}));
    }

    #[test]
    fn chi_so_khong_phu_thuoc_ten_bot_trung_nhau() {
        let ch = json!({"bot_token": "111:gia,222:gia", "ten_bot": "1,1",
            "danh_sach_dich": [{"id": "thu", "chat_id": "c1", "bot": 1}]});
        let bc = BoiCanh {
            id: "zalo-bot", tien_to: "zalo", cau_hinh: ch.as_object().expect("cấu hình"),
            cho_phep_loopback: true, thu_muc: "/x".into(), nha: None,
        };
        let kenh = dung(&bc).expect("dựng").kenh_ra().expect("kênh ra");
        assert_eq!(kenh.bot_cua("thu"), Some(1));
        let bots = ["1", "1"].map(|ten| Bot { ten: ten.into(), token: "gia".into() });
        assert!(doc_dich(Some(&json!([{"id": "thu", "chat_id": "c1", "bot": "1"}])), &bots).is_err());
    }

    #[test]
    fn webhook_ma_so_chong_trung_rieng_tung_chat() {
        let ch = json!({"bot_token": "123:gia", "danh_sach_dich": [
            {"id": "thu1", "chat_id": 11, "bot": 0},
            {"id": "thu2", "chat_id": 22, "bot": 0}
        ]});
        let bc = BoiCanh {
            id: "zalo-bot", tien_to: "zalo", cau_hinh: ch.as_object().expect("cấu hình"),
            cho_phep_loopback: true, thu_muc: "/x".into(), nha: None,
        };
        let bot = dung(&bc).expect("dựng").webhook().expect("webhook");
        let tin = |chat: Value, ma: Value| json!({"result": {"message": {
            "chat": {"id": chat}, "message_id": ma, "from": {"id": 33}, "text": "thử"
        }}});
        let mot = bot.id_su_kien(&tin(json!(11), json!(7))).expect("mã tin số");
        let hai = bot.id_su_kien(&tin(json!(22), json!(7))).expect("chat khác");
        assert_ne!(mot, hai);
        assert_eq!(bot.id_su_kien(&tin(json!("11"), json!("7"))), Some(mot));
        assert_eq!(bot.id_su_kien(&tin(json!(22), json!(7))), Some(hai));
    }
}
