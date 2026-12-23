//! telegram-bot — kênh GỬI RA văn bản qua Bot API của Telegram (bản Rust của `modules/telegram-bot`).
//!
//! Đích luôn tra theo `kenh_id` đã khai, không có «bot mặc định» và không đoán. Địa chỉ gọi cố định `api.telegram.org`.
//! Token nằm trong URL nên không câu lỗi hay dòng log nào được chứa URL (xem [`LoiGoi`]).
//!
//! Khác bản Python, có chủ ý:
//! - chỉ gửi lại khi CHƯA nối được tới Telegram; hết giờ chờ trả lời thì tin có thể đã tới, gửi lại là người nhận đọc hai lần;
//! - bị giới hạn nhịp mà Telegram bảo chờ ngắn thì chờ đúng chừng ấy rồi gửi tiếp (tin dài tách nhiều phần hay gặp);
//! - đếm độ dài theo đơn vị UTF-16 như Telegram, nên tin nhiều biểu tượng cảm xúc không bị từ chối.

use std::sync::Arc;
use std::time::Duration;

use reqwest::Method;
use serde_json::{Map, Value, json};

use super::{BoiCanh, BoxFuture, CachGoi, LoiGoi, ModuleRust, PhamVi, doc_mang, goi_http, tach_tin};
use crate::quan_tri::gui_ra::{KenhDich, KenhRaProvider};

const GOC: &str = "https://api.telegram.org";
const GIOI_HAN_TIN: usize = 4096;
const TIN_TOI_DA: usize = 5;
/// Telegram bảo chờ lâu hơn mức này thì báo thất bại thay vì treo người gọi.
const CHO_NHIP_TOI_DA_GIAY: u64 = 10;

struct Dich {
    id: String,
    ten: String,
    chat_id: Value,
    chu_de: Option<i64>,
}

struct TelegramBot {
    id: String,
    goc: String,
    token: String,
    dich: Vec<Dich>,
    cach: CachGoi,
}

pub(super) fn dung(bc: &BoiCanh<'_>) -> Result<Arc<dyn ModuleRust>, String> {
    let token = bc.chu("bot_token");
    if token.is_empty() {
        return Err("Chưa nhập token bot (trường bot_token).".into());
    }
    // Token đi vào ĐƯỜNG DẪN: ký tự lạ có thể đổi hẳn địa chỉ được gọi.
    if !token.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b':' | b'_' | b'-')) {
        return Err("Token bot có ký tự lạ; chép lại đúng dòng @BotFather đưa.".into());
    }
    let dich = doc_dich(bc.cau_hinh.get("dich"))?;
    if dich.is_empty() {
        return Err("Chưa khai đích nào (trường «dich»).".into());
    }
    Ok(Arc::new(TelegramBot {
        id: bc.id.to_string(),
        goc: bc.goc(GOC),
        token: token.to_string(),
        dich,
        cach: CachGoi {
            cho_phep_loopback: bc.cho_phep_loopback,
            pham_vi: PhamVi::Internet,
            kiem_tls: true,
            het_gio: Duration::from_secs(30),
            tran_byte: 256 * 1024,
        },
    }))
}

fn doc_dich(v: Option<&Value>) -> Result<Vec<Dich>, String> {
    let ds = doc_mang(v, "dich")?;
    let mut ra: Vec<Dich> = Vec::new();
    for (i, muc) in ds.iter().enumerate() {
        let chu = |k: &str| muc.get(k).and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty());
        let id = chu("id").ok_or_else(|| format!("Đích thứ {} thiếu «id» (chữ, do anh/chị tự đặt).", i + 1))?;
        if ra.iter().any(|d| d.id == id) {
            return Err(format!("Đích «{id}» bị trùng «id»."));
        }
        let chat_id = match muc.get("chat_id") {
            Some(v) if v.is_i64() => v.clone(),
            Some(Value::String(s)) if !s.trim().is_empty() => json!(s.trim()),
            _ => return Err(format!("Đích «{id}» thiếu «chat_id» hợp lệ.")),
        };
        let chu_de = match muc.get("chu_de") {
            None | Some(Value::Null) => None,
            Some(v) => Some(
                v.as_i64()
                    .or_else(|| v.as_str().and_then(|s| s.trim().parse().ok()))
                    .ok_or_else(|| format!("Đích «{id}»: «chu_de» phải là số nguyên."))?,
            ),
        };
        ra.push(Dich { id: id.into(), ten: chu("ten").unwrap_or(id).into(), chat_id, chu_de });
    }
    Ok(ra)
}

impl TelegramBot {
    async fn goi(&self, lenh: &str, than: Option<&Value>) -> Result<(u16, Value), LoiGoi> {
        let url = format!("{}/bot{}/{lenh}", self.goc, self.token);
        let pt = if than.is_some() { Method::POST } else { Method::GET };
        let tra = goi_http(self.cach, pt, &url, |yc| match than {
            Some(t) => yc.json(t),
            None => yc,
        })
        .await?;
        Ok((tra.ma, tra.json()))
    }

    async fn gui_mot_phan(&self, dich: &Dich, van_ban: &str) -> Result<(), &'static str> {
        // Không gửi `parse_mode`: văn bản thuần, không lỗi định dạng và không bị chèn liên kết giả.
        let mut than = json!({"chat_id": dich.chat_id, "text": van_ban, "link_preview_options": {"is_disabled": true}});
        if let Some(c) = dich.chu_de {
            than["message_thread_id"] = json!(c);
        }
        let mut da_thu_lai = false;
        loop {
            let (ma, tra) = match self.goi("sendMessage", Some(&than)).await {
                Ok(r) => r,
                Err(LoiGoi::KhongNoiDuoc) if !da_thu_lai => {
                    da_thu_lai = true;
                    continue;
                }
                Err(LoiGoi::HetGio) => return Err("het_gio"),
                Err(_) => return Err("mang_loi"),
            };
            if ma == 429 {
                let cho = tra["parameters"]["retry_after"].as_u64().unwrap_or(u64::MAX);
                if da_thu_lai || cho > CHO_NHIP_TOI_DA_GIAY {
                    return Err("bi_gioi_han");
                }
                da_thu_lai = true;
                tokio::time::sleep(Duration::from_secs(cho)).await;
                continue;
            }
            return if ma == 200 && tra["ok"] == json!(true) { Ok(()) } else { Err("telegram_tu_choi") };
        }
    }
}

impl ModuleRust for TelegramBot {
    fn kiem(&self) -> BoxFuture<'_, Result<Map<String, Value>, String>> {
        Box::pin(async move {
            match self.goi("getMe", None).await {
                Ok((200, v)) if v["ok"] == json!(true) => Ok(Map::new()),
                // Telegram trả 401 cho token sai, 404 cho token sai khuôn.
                Ok((401 | 404, _)) => Err("Token bot không đúng hoặc đã bị thu hồi.".into()),
                Ok((ma, _)) => Err(format!("Telegram trả HTTP {ma} khi kiểm token.")),
                Err(e) => Err(format!("Không gọi được Telegram: {}.", e.cau())),
            }
        })
    }

    /// Không gọi mạng: sức khoẻ được hỏi thường xuyên.
    fn suc_khoe(&self) -> BoxFuture<'_, Value> {
        Box::pin(async move { json!({"ok": true, "so_dich": self.dich.len()}) })
    }

    fn kenh_ra(self: Arc<Self>) -> Option<Arc<dyn KenhRaProvider>> {
        Some(self)
    }
}

impl KenhRaProvider for TelegramBot {
    fn id(&self) -> &str {
        &self.id
    }

    fn kenh_ra(&self) -> Result<Vec<KenhDich>, String> {
        Ok(self.dich.iter().map(|d| KenhDich { kenh_id: d.id.clone(), ten: Some(d.ten.clone()) }).collect())
    }

    fn gui_tin(&self, dich: KenhDich, noi_dung: Value) -> crate::quan_tri::gui_ra::BoxFuture<'_, Result<Value, String>> {
        Box::pin(async move {
            let that_bai = |ma: &str| {
                tracing::warn!(ma, "telegram-bot: gửi không thành công");
                Ok(json!({"ok": false, "ma": ma}))
            };
            let Some(d) = self.dich.iter().find(|d| d.id == dich.kenh_id) else {
                return that_bai("dich_khong_co");
            };
            // Chưa gửi được tệp: báo hỏng, đừng gửi mỗi phần chữ rồi báo thành công.
            if !noi_dung["_tep"].is_null() {
                return that_bai("chua_ho_tro_tep");
            }
            let phan = tach_tin(noi_dung["van_ban"].as_str().unwrap_or(""), GIOI_HAN_TIN, TIN_TOI_DA);
            if phan.is_empty() {
                return that_bai("noi_dung_thieu");
            }
            for p in phan {
                if let Err(ma) = self.gui_mot_phan(d, &p).await {
                    return that_bai(ma);
                }
            }
            Ok(json!({"ok": true}))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dich_sai_cau_truc_noi_ro_cho_sai() {
        for (v, can) in [
            (json!("[{"), "JSON"),
            (json!({"id": "a"}), "danh sách"),
            (json!([{"chat_id": 1}]), "«id»"),
            (json!([{"id": "a", "chat_id": true}]), "«chat_id»"),
            (json!([{"id": "a", "chat_id": 1}, {"id": "a", "chat_id": 2}]), "trùng"),
            (json!([{"id": "a", "chat_id": 1, "chu_de": "x"}]), "«chu_de»"),
        ] {
            let e = doc_dich(Some(&v)).err().expect("phải lỗi");
            assert!(e.contains(can), "{e}");
        }
        let ds = doc_dich(Some(&json!(r#"[{"id":" nha ","chat_id":-100,"chu_de":"7"}]"#))).ok().expect("đạt");
        assert_eq!((ds[0].id.as_str(), ds[0].ten.as_str(), ds[0].chu_de), ("nha", "nha", Some(7)));
    }
}
