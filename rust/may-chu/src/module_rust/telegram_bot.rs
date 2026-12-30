//! telegram-bot — kênh hai chiều qua Bot API của Telegram (bản Rust của `modules/telegram-bot`, bản Python chỉ gửi ra).
//!
//! Nhận tin mặc định TẮT; quản trị chọn một trong hai cách ở trường «nhan_tin»:
//! - `hoi_vong`: module tự hỏi `getUpdates`. Cài lúc bot đang có webhook thì từ chối, không tự gỡ: webhook đó có thể là của máy khác.
//! - `webhook`: Telegram gọi vào `POST /api/webhook/telegram-bot/<bí mật>`; lõi kiểm bí mật trước, module chỉ dịch thành tin chuẩn.
//!
//! Danh tính người gửi là `from.id` do Telegram ghi, không phải tên hiển thị hay mã nhóm. Module không tự phân quyền: mọi tin qua
//! cổng kênh vào, nơi người lạ bị chặn trước khi tới AI và lệnh trong nhóm bị từ chối.
//!
//! Đích luôn tra theo `kenh_id` đã khai, không có «bot mặc định» và không đoán. Địa chỉ gọi cố định `api.telegram.org`.
//! Token nằm trong URL nên không câu lỗi hay dòng log nào được chứa URL (xem [`LoiGoi`]).
//!
//! Khác bản Python, có chủ ý:
//! - chỉ gửi lại khi CHƯA nối được tới Telegram; hết giờ chờ trả lời thì tin có thể đã tới, gửi lại là người nhận đọc hai lần;
//! - bị giới hạn nhịp mà Telegram bảo chờ ngắn thì chờ đúng chừng ấy rồi gửi tiếp (tin dài tách nhiều phần hay gặp);
//! - chia tin theo đơn vị UTF-16, riêng giới hạn chú thích tính theo số ký tự.

use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use base64::{Engine, engine::general_purpose::STANDARD};
use reqwest::Method;
use serde_json::{Map, Value, json};

use super::{BoiCanh, BoxFuture, CachGoi, LoiGoi, ModuleRust, PhamVi, doc_mang, goi_http, kieu_chu, sach};
use crate::quan_tri::gui_ra::{BotRa, KenhDich, KenhRaProvider};
use crate::quan_tri::tien_ich::{ghi_nguyen_tu_quyen, tao_thu_muc_rieng};
use crate::quan_tri::webhook::{CauHinhWebhook, WebhookProvider};
use crate::thoi_gian::{ghi_iso_utc_secs, unix_now_secs};

const GOC: &str = "https://api.telegram.org";
const GIOI_HAN_TIN: usize = 4096;
const TIN_TOI_DA: usize = 5;
const GIOI_HAN_CHU_THICH: usize = 1024;
const TRAN_ANH: usize = 10 * 1024 * 1024;
const TRAN_TEP: usize = 50 * 1024 * 1024;
/// Telegram bảo chờ lâu hơn mức này thì báo thất bại thay vì treo người gọi.
const CHO_NHIP_TOI_DA_GIAY: u64 = 10;
/// Trần văn bản của cổng kênh vào; dài hơn thì cổng bỏ cả tin.
const VAN_BAN_VAO_TOI_DA: usize = 4000;
/// Tin cũ hơn mức này thì bỏ: máy tắt nửa ngày rồi bật lại mà chạy lệnh từ sáng là sai ý người gửi.
const TIN_CU_GIAY: i64 = 600;
const LO_TIN: usize = 10;
const NGHI_HOI: Duration = Duration::from_secs(2);
/// Telegram chỉ giữ tin chưa nhận 24 giờ, và sau một tuần im ắng thì đánh số lại từ một số ngẫu nhiên: mốc cũ hơn thế không còn
/// xác nhận gì, giữ lại còn có thể nuốt tin mới mang số nhỏ hơn.
const HAN_MOC_GIAY: i64 = 24 * 3600;
const BI_MAT_NGAN_NHAT: usize = 16;
/// `noi_gui` của người nhắn riêng từ cuộc chat chưa khai đích: chỉ để hiện người đó ở danh sách chờ duyệt, không trả lời được.
const CHUA_KHAI: &str = "(chua-khai)";

#[derive(Clone, Copy, PartialEq, Eq)]
enum CachNhan {
    Tat,
    HoiVong,
    Webhook,
}

#[derive(Default)]
struct TrangThaiNhan {
    /// `update_id` cuối đã giao mà chưa báo Telegram là đã nhận.
    moc: Option<i64>,
    /// Rỗng là đang nhận bình thường.
    loi: String,
    bo_qua: u64,
    ly_do_bo_cuoi: &'static str,
}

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
    cach_nhan: CachNhan,
    /// Mốc tin đã nhận, ghi xuống đĩa TRƯỚC khi giao lệnh.
    tep_moc: PathBuf,
    nhan: Mutex<TrangThaiNhan>,
}

/// Mã số của bot: phần trước dấu hai chấm của token, không phải bí mật.
pub(super) fn ma_bot(token: &str) -> &str {
    token.split_once(':').map_or("", |(ma, _)| ma)
}

/// Mốc đã lưu của đúng bot này, nếu còn hạn.
fn doc_moc(tep: &std::path::Path, bot: &str) -> Option<i64> {
    let v: Value = serde_json::from_slice(&std::fs::read(tep).ok()?).ok()?;
    (v["bot"] == json!(bot) && unix_now_secs() - v["luc"].as_i64()? < HAN_MOC_GIAY).then(|| v["moc"].as_i64())?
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
    let cach_nhan = match bc.chu("nhan_tin") {
        "" | "tat" => CachNhan::Tat,
        "hoi_vong" => CachNhan::HoiVong,
        "webhook" => CachNhan::Webhook,
        _ => return Err("Trường «nhan_tin» phải là «tat», «hoi_vong» hoặc «webhook».".into()),
    };
    let bi_mat = bc.chu("bi_mat_webhook");
    let hop_le = bi_mat.len() >= BI_MAT_NGAN_NHAT && bi_mat.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'));
    if cach_nhan == CachNhan::Webhook && !hop_le {
        return Err(format!("Nhận tin qua webhook cần «bi_mat_webhook» từ {BI_MAT_NGAN_NHAT} ký tự, chỉ gồm chữ không dấu, số, «_» và «-»."));
    }
    // Đang bật nhận thì cho cài khi chưa có đích: phải nhắn cho bot một câu mới biết mã của mình để khai.
    if dich.is_empty() && cach_nhan == CachNhan::Tat {
        return Err("Chưa khai đích nào (trường «dich»).".into());
    }
    let tep_moc = bc.thu_muc.join("da_nhan.json");
    let moc = doc_moc(&tep_moc, ma_bot(token));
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
            // Một lô tin vào có thể kèm nguyên các tin được trích lại.
            tran_byte: 2 * 1024 * 1024,
        },
        cach_nhan,
        tep_moc,
        nhan: Mutex::new(TrangThaiNhan { moc, ..TrangThaiNhan::default() }),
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

struct Tep {
    ten: String,
    kieu: String,
    du_lieu: Vec<u8>,
}

impl Tep {
    fn doc(v: &Value) -> Result<Option<Self>, &'static str> {
        if v.is_null() {
            return Ok(None);
        }
        let ds = v.as_array().ok_or("tep_sai")?;
        let t = match ds.as_slice() {
            [] => return Ok(None),
            [t] => t,
            _ => return Err("chi_gui_mot_tep"),
        };
        let ma = t["du_lieu"].as_str().filter(|s| !s.is_empty()).ok_or("tep_sai")?;
        // Chặn trước khi cấp bộ nhớ giải mã, rồi kiểm lại số byte thật.
        if ma.len() > TRAN_TEP.div_ceil(3) * 4 {
            return Err("tep_qua_lon");
        }
        let du_lieu = STANDARD.decode(ma).map_err(|_| "tep_sai")?;
        if du_lieu.len() > TRAN_TEP {
            return Err("tep_qua_lon");
        }
        // Chỉ lấy tên cuối đường dẫn, không cho tên tệp chèn tiêu đề multipart.
        let ten = t["ten"].as_str().unwrap_or("").rsplit(['/', '\\']).next().unwrap_or("");
        let ten: String = ten
            .chars()
            .filter(|c| c.is_alphanumeric() || matches!(c, '.' | '-' | '_' | ' ' | '\u{0300}'..='\u{036f}'))
            .collect();
        let ten = ten.trim_matches(['.', ' ']);
        // Chừa chỗ cho đuôi tệp khi phải cắt tên.
        let ten = if ten.is_empty() {
            "tep".to_string()
        } else if ten.chars().nth(120).is_some() {
            let duoi = ten.rfind('.').map_or("", |i| &ten[i..]);
            let duoi = if duoi.chars().count() < 120 { duoi } else { "" };
            let mut ngan: String = ten.chars().take(120 - duoi.chars().count()).collect();
            ngan.push_str(duoi);
            ngan
        } else {
            ten.to_string()
        };
        let kieu = t["kieu"].as_str().unwrap_or("").trim().to_ascii_lowercase();
        let hop_le = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_alphanumeric() || b"!#$&^_.+-".contains(&b));
        let kieu = if kieu.len() <= 127 && kieu.split_once('/').is_some_and(|(a, b)| hop_le(a) && hop_le(b)) {
            kieu
        } else {
            "application/octet-stream".into()
        };
        // Kiểu chung thì nhận ảnh theo dấu đầu tệp, không đoán theo tên.
        let kieu = if kieu == "application/octet-stream" {
            match du_lieu.as_slice() {
                [0xff, 0xd8, 0xff, ..] => "image/jpeg".into(),
                [0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a, ..] => "image/png".into(),
                [b'R', b'I', b'F', b'F', _, _, _, _, b'W', b'E', b'B', b'P', ..] => "image/webp".into(),
                _ => kieu,
            }
        } else {
            kieu
        };
        Ok(Some(Self { ten, kieu, du_lieu }))
    }

    fn la_anh(&self) -> bool {
        self.du_lieu.len() < TRAN_ANH && matches!(self.kieu.as_str(), "image/jpeg" | "image/jpg" | "image/png" | "image/webp")
    }

    fn multipart(
        &self,
        dich: &Dich,
        chu_thich: Option<&kieu_chu::ChuKieu>,
        anh: bool,
        co_kieu: bool,
    ) -> (&'static str, String, axum::body::Bytes) {
        use std::hash::{BuildHasher, RandomState};

        let (lenh, truong) = if anh { ("sendPhoto", "photo") } else { ("sendDocument", "document") };
        let bien = format!("w2a-{:016x}{:016x}", RandomState::new().hash_one(0_u8), RandomState::new().hash_one(1_u8));
        let mut dau = String::new();
        let mut them = |ten: &str, gia_tri: &str| {
            dau.push_str(&format!("--{bien}\r\nContent-Disposition: form-data; name=\"{ten}\"\r\n\r\n{gia_tri}\r\n"));
        };
        match &dich.chat_id {
            Value::String(s) => them("chat_id", s),
            v => them("chat_id", &v.to_string()),
        }
        if let Some(c) = dich.chu_de {
            them("message_thread_id", &c.to_string());
        }
        if let Some(p) = chu_thich {
            them("caption", &p.chu);
            if co_kieu {
                them("caption_entities", &p.telegram().to_string());
            }
        }
        dau.push_str(&format!(
            "--{bien}\r\nContent-Disposition: form-data; name=\"{truong}\"; filename=\"{}\"\r\nContent-Type: {}\r\n\r\n",
            self.ten, self.kieu
        ));
        let cuoi = format!("\r\n--{bien}--\r\n");
        let mut than = Vec::with_capacity(dau.len() + self.du_lieu.len() + cuoi.len());
        than.extend_from_slice(dau.as_bytes());
        than.extend_from_slice(&self.du_lieu);
        than.extend_from_slice(cuoi.as_bytes());
        (lenh, format!("multipart/form-data; boundary={bien}"), than.into())
    }
}

/// Một lượt gửi hỏng của kênh bot.
pub(super) struct HongGui {
    pub ma: &'static str,
    /// Biết chắc tin chưa tới nơi nhận và gửi lại có ích.
    pub chac_chua_gui: bool,
}

impl HongGui {
    pub fn mang(e: LoiGoi) -> Self {
        // Hai loại này hỏng trước khi yêu cầu rời máy; mọi loại khác thì máy chủ có thể đã nhận tin.
        let chac_chua_gui = matches!(e, LoiGoi::DiaChi | LoiGoi::KhongNoiDuoc);
        Self { ma: if e == LoiGoi::HetGio { "het_gio" } else { "mang_loi" }, chac_chua_gui }
    }

    /// Câu trả cho cổng gửi ra. Tin dài đã đi `da_gui` phần thì gửi lại cả tin là lặp các phần ấy, nên không còn là «chắc chưa gửi».
    pub fn tra(&self, da_gui: usize) -> Value {
        json!({"ok": false, "ma": self.ma, "chac_chua_gui": self.chac_chua_gui && da_gui == 0})
    }
}

/// API bot (Telegram, Zalo Bot cùng khuôn) từ chối nhưng gửi lại có ích: quá nhịp, hoặc máy chủ lỗi mà vẫn trả thân lỗi đọc được.
pub(super) fn tu_choi_tam_thoi(ma: u16, than: &Value) -> bool {
    ma == 429 || (than["ok"] == json!(false) && than["error_code"].as_i64().is_some_and(|c| c == 429 || c >= 500))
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

    async fn gui_mot_phan(&self, dich: &Dich, phan: &kieu_chu::ChuKieu) -> Result<(), HongGui> {
        // Không gửi `parse_mode`: chữ thuần kèm vị trí đoạn đậm, nên chữ từ ngoài không thành thẻ hay liên kết giả.
        let mut than = json!({"chat_id": dich.chat_id, "text": phan.chu, "link_preview_options": {"is_disabled": true}});
        if phan.co_kieu() {
            than["entities"] = phan.telegram();
        }
        if let Some(c) = dich.chu_de {
            than["message_thread_id"] = json!(c);
        }
        self.gui_phan(than, None).await
    }

    async fn gui_phan(&self, mut than: Value, tep: Option<(&Tep, &Dich, Option<&kieu_chu::ChuKieu>)>) -> Result<(), HongGui> {
        let mut da_thu_lai = false;
        let mut anh = tep.is_some_and(|(t, _, _)| t.la_anh());
        let mut co_kieu = tep.is_some_and(|(_, _, p)| p.is_some_and(|p| p.co_kieu()));
        loop {
            let ket_qua = match tep {
                Some((t, dich, chu_thich)) => {
                    let (lenh, kieu, du_lieu) = t.multipart(dich, chu_thich, anh, co_kieu);
                    let url = format!("{}/bot{}/{lenh}", self.goc, self.token);
                    // Chừa thêm thời gian tải lên theo dung lượng, giữ nguyên trần phản hồi.
                    let mut cach = self.cach;
                    cach.het_gio += Duration::from_secs(t.du_lieu.len().div_ceil(256 * 1024) as u64);
                    goi_http(cach, Method::POST, &url, |yc| {
                        yc.header(reqwest::header::CONTENT_TYPE, kieu.as_str()).body(du_lieu.clone())
                    })
                    .await
                    .map(|t| (t.ma, t.json()))
                }
                None => self.goi("sendMessage", Some(&than)).await,
            };
            let (ma, tra) = match ket_qua {
                Ok(r) => r,
                Err(LoiGoi::KhongNoiDuoc) if !da_thu_lai => {
                    da_thu_lai = true;
                    continue;
                }
                Err(e) => return Err(HongGui::mang(e)),
            };
            if ma == 429 {
                let cho = tra["parameters"]["retry_after"].as_u64().unwrap_or(u64::MAX);
                if da_thu_lai || cho > CHO_NHIP_TOI_DA_GIAY {
                    return Err(HongGui { ma: "bi_gioi_han", chac_chua_gui: true });
                }
                da_thu_lai = true;
                tokio::time::sleep(Duration::from_secs(cho)).await;
                continue;
            }
            // Chỉ đổi cách gửi khi Telegram đã từ chối rõ ràng.
            if ma == 400 {
                if than.as_object_mut().is_some_and(|t| t.remove("entities").is_some()) || co_kieu {
                    co_kieu = false;
                    continue;
                }
                // Ảnh có thể vượt giới hạn kích thước hoặc tỉ lệ hai cạnh.
                if anh {
                    anh = false;
                    continue;
                }
            }
            if ma == 200 && tra["ok"] == json!(true) {
                return Ok(());
            }
            let ly_do = if ma == 403 { "nguoi_nhan_tu_choi" } else { "telegram_tu_choi" };
            return Err(HongGui { ma: ly_do, chac_chua_gui: tu_choi_tam_thoi(ma, &tra) });
        }
    }

    fn khoa(&self) -> MutexGuard<'_, TrangThaiNhan> {
        self.nhan.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Dịch một `Update` thành tin chuẩn của cổng kênh vào; `Err` là lý do bỏ.
    fn chuan_hoa(&self, tin_moi: &Value) -> Result<Value, &'static str> {
        // Chỉ nhận tin mới: tin sửa lại hay bài trong kênh mà chạy như lệnh thì một câu chạy hai lần, hoặc chạy không rõ của ai.
        let tin = &tin_moi["message"];
        let (Some(ma), Some(luc), Some(chat)) = (tin_moi["update_id"].as_i64(), tin["date"].as_i64(), tin["chat"]["id"].as_i64()) else {
            return Err("khong_phai_tin_moi");
        };
        // Nhắn thay cho nhóm hay kênh thì `from` là một tài khoản giả dùng chung, không phải người thật.
        if !tin["sender_chat"].is_null() || tin["from"]["is_bot"] == json!(true) {
            return Err("khong_ro_nguoi_gui");
        }
        // Người gửi là `from.id`, không phải `chat.id`: trong nhóm hai mã khác nhau, lẫn là cấp nhầm quyền cho cả nhóm.
        let Some(nguoi) = tin["from"]["id"].as_i64().filter(|n| *n > 0) else {
            return Err("khong_ro_nguoi_gui");
        };
        if unix_now_secs() - luc > TIN_CU_GIAY {
            return Err("tin_cu");
        }
        let van_ban: String =
            tin["text"].as_str().unwrap_or("").chars().filter(|c| !c.is_control() || matches!(c, '\n' | '\t')).collect();
        let van_ban = van_ban.trim();
        if van_ban.is_empty() {
            return Err("khong_phai_van_ban");
        }
        let rieng = tin["chat"]["type"] == json!("private");
        let chu_de = tin["message_thread_id"].as_i64();
        let cung_chat = |d: &&Dich| d.chat_id.as_i64().or_else(|| d.chat_id.as_str()?.parse().ok()) == Some(chat);
        let dich = self.dich.iter().filter(cung_chat).filter(|d| d.chu_de.is_none() || d.chu_de == chu_de).max_by_key(|d| d.chu_de == chu_de);
        let (noi_gui, van_ban) = match dich {
            Some(d) => (d.id.as_str(), van_ban),
            // Chat riêng chưa khai: cho quản trị thấy mã người gửi ở danh sách người lạ, còn nội dung bỏ hẳn nên không gì chạy được.
            None if rieng => (CHUA_KHAI, ""),
            None => return Err("chat_la"),
        };
        if van_ban.chars().nth(VAN_BAN_VAO_TOI_DA).is_some() {
            let url = format!("{}/bot{}/sendMessage", self.goc, self.token);
            let cach = self.cach;
            let mut than = json!({"chat_id": chat, "text": format!("Tin nhắn vượt {VAN_BAN_VAO_TOI_DA} ký tự. Hãy chia nhỏ rồi gửi lại.")});
            if let Some(c) = chu_de {
                than["message_thread_id"] = json!(c);
            }
            tokio::spawn(async move {
                // Bị bảo chờ ngắn thì chờ rồi gửi lại một lần, như `gui_phan`.
                for _ in 0..2 {
                    let Ok(tra) = goi_http(cach, Method::POST, &url, |yc| yc.json(&than)).await else { break };
                    let cho = tra.json()["parameters"]["retry_after"].as_u64().unwrap_or(u64::MAX);
                    if tra.ma != 429 || cho > CHO_NHIP_TOI_DA_GIAY {
                        break;
                    }
                    tokio::time::sleep(Duration::from_secs(cho)).await;
                }
            });
            return Err("van_ban_qua_dai");
        }
        let ten = ["first_name", "last_name"].iter().filter_map(|k| tin["from"][*k].as_str()).collect::<Vec<_>>().join(" ");
        Ok(json!({
            // `message_id` chỉ duy nhất trong từng cuộc chat; `update_id` duy nhất trong cả bot.
            "id_tin": format!("{}:{ma}", ma_bot(&self.token)),
            "nguoi_gui": nguoi.to_string(),
            "noi_gui": noi_gui,
            "la_nhom": !rieng,
            "ten_tu_khai": sach(&ten, 60),
            "van_ban": van_ban,
            "luc": ghi_iso_utc_secs(luc),
        }))
    }

    /// Như [`Self::chuan_hoa`], và đếm tin bị bỏ để `suc_khoe` nói được vì sao bot im.
    fn nhan_hoac_bo(&self, tin_moi: &Value) -> Option<Value> {
        self.chuan_hoa(tin_moi)
            .inspect_err(|ly_do| {
                let mut n = self.khoa();
                (n.bo_qua, n.ly_do_bo_cuoi) = (n.bo_qua.saturating_add(1), *ly_do);
            })
            .ok()
    }

    /// Một lượt hỏi tin. `Err` là câu lỗi và số giây nghỉ; tin còn nằm ở Telegram nên không mất.
    async fn hoi(&self) -> Result<(Vec<Value>, Duration), (String, u64)> {
        // Hỏi ngắn, không treo: bản vừa bị thay không còn lượt hỏi nào đang mở để giành tin với bản mới.
        let mut than = json!({"timeout": 0, "limit": LO_TIN, "allowed_updates": ["message"]});
        let moc = self.khoa().moc;
        if let Some(m) = moc {
            than["offset"] = json!(m.saturating_add(1));
        }
        let (ma, tra) =
            self.goi("getUpdates", Some(&than)).await.map_err(|e| (format!("Không gọi được Telegram: {}.", e.cau()), 10_u64))?;
        let Some(lo) = tra["result"].as_array().filter(|_| ma == 200 && tra["ok"] == json!(true)) else {
            return Err(match ma {
                401 | 404 => ("Token bot không đúng hoặc đã bị thu hồi.".into(), 300),
                409 => ("Bot này đang được nhận tin ở nơi khác (webhook hoặc một máy khác cùng hỏi tin); chỉ một nơi nhận được.".into(), 10),
                429 => ("Telegram bảo hỏi chậm lại.".into(), tra["parameters"]["retry_after"].as_u64().unwrap_or(30).clamp(1, 300)),
                _ => (format!("Telegram trả HTTP {ma} khi hỏi tin."), 30),
            });
        };
        let Some(cuoi) = lo.iter().filter_map(|t| t["update_id"].as_i64()).max() else {
            // Telegram đã ghi nhận mốc và không còn tin nào; hỏi tiếp không cần mốc, khỏi vướng lúc nó đánh số lại.
            self.khoa().moc = None;
            return Ok((Vec::new(), NGHI_HOI));
        };
        // Ghi mốc TRƯỚC khi giao lệnh: sập giữa chừng thì mất một lệnh còn hơn chạy lệnh hai lần.
        let so = json!({"bot": ma_bot(&self.token), "moc": cuoi, "luc": unix_now_secs()});
        let ghi = || {
            tao_thu_muc_rieng(self.tep_moc.parent().unwrap_or(&self.tep_moc))?;
            ghi_nguyen_tu_quyen(&self.tep_moc, so.to_string().as_bytes(), 0o600)
        };
        ghi().map_err(|_| ("Không ghi được mốc tin đã nhận xuống đĩa nên chưa nhận lệnh.".to_string(), 30_u64))?;
        self.khoa().moc = Some(cuoi);
        let tin = lo.iter().filter_map(|t| self.nhan_hoac_bo(t)).collect();
        Ok((tin, if lo.len() < LO_TIN { NGHI_HOI } else { Duration::ZERO }))
    }

    async fn mot_luot_hoi(&self) -> (Vec<Value>, Duration) {
        let (tin, nghi, loi) = match self.hoi().await {
            Ok((tin, nghi)) => (tin, nghi, String::new()),
            Err((loi, giay)) => (Vec::new(), Duration::from_secs(giay), loi),
        };
        let mut n = self.khoa();
        if n.loi != loi && !loi.is_empty() {
            tracing::warn!(%loi, "telegram-bot: chưa nhận được tin");
        }
        n.loi = loi;
        (tin, nghi)
    }
}

impl ModuleRust for TelegramBot {
    fn kiem(&self) -> BoxFuture<'_, Result<Map<String, Value>, String>> {
        Box::pin(async move {
            match self.goi("getMe", None).await {
                Ok((200, v)) if v["ok"] == json!(true) => {}
                // Telegram trả 401 cho token sai, 404 cho token sai khuôn.
                Ok((401 | 404, _)) => return Err("Token bot không đúng hoặc đã bị thu hồi.".into()),
                Ok((ma, _)) => return Err(format!("Telegram trả HTTP {ma} khi kiểm token.")),
                Err(e) => return Err(format!("Không gọi được Telegram: {}.", e.cau())),
            }
            if self.cach_nhan == CachNhan::HoiVong {
                // Không in địa chỉ webhook: phần đuôi của nó thường là bí mật.
                match self.goi("getWebhookInfo", None).await {
                    Ok((200, v)) if v["result"]["url"] == json!("") => {}
                    Ok((200, v)) if v["result"]["url"].is_string() => {
                        return Err("Bot này đang đặt webhook ở nơi khác nên không hỏi tin được. Dùng một bot riêng, hoặc tự gỡ webhook \
                                    (deleteWebhook) nếu chắc không máy nào còn dùng."
                            .into());
                    }
                    Ok((ma, _)) => return Err(format!("Telegram trả HTTP {ma} khi kiểm webhook.")),
                    Err(e) => return Err(format!("Không gọi được Telegram: {}.", e.cau())),
                }
            }
            Ok(Map::new())
        })
    }

    /// Không gọi mạng: sức khoẻ được hỏi thường xuyên.
    fn suc_khoe(&self) -> BoxFuture<'_, Value> {
        Box::pin(async move {
            let mut ra = json!({"ok": true, "so_dich": self.dich.len()});
            let ten = match self.cach_nhan {
                CachNhan::Tat => return ra,
                CachNhan::HoiVong => "hoi_vong",
                CachNhan::Webhook => "webhook",
            };
            let n = self.khoa();
            (ra["ok"], ra["che_do_nhan"]) = (json!(n.loi.is_empty()), json!(ten));
            (ra["bo_qua"], ra["ly_do_bo_cuoi"]) = (json!(n.bo_qua), json!(n.ly_do_bo_cuoi));
            if !n.loi.is_empty() {
                ra["loi"] = json!(n.loi);
            }
            ra
        })
    }

    fn kenh_ra(self: Arc<Self>) -> Option<Arc<dyn KenhRaProvider>> {
        Some(self)
    }

    fn webhook(self: Arc<Self>) -> Option<Arc<dyn WebhookProvider>> {
        (self.cach_nhan == CachNhan::Webhook).then_some(self as Arc<dyn WebhookProvider>)
    }

    fn hoi_vong(&self) -> Option<BoxFuture<'_, (Vec<Value>, Duration)>> {
        (self.cach_nhan == CachNhan::HoiVong).then(|| Box::pin(self.mot_luot_hoi()) as BoxFuture<'_, _>)
    }
}

impl WebhookProvider for TelegramBot {
    fn id(&self) -> &str {
        &self.id
    }

    fn cau_hinh(&self) -> CauHinhWebhook {
        CauHinhWebhook { bi_mat: Some("bi_mat_webhook".into()), ..CauHinhWebhook::default() }
    }

    fn id_su_kien(&self, body: &Value) -> Option<String> {
        Some(format!("telegram-{}-{}", ma_bot(&self.token), body["update_id"].as_i64()?))
    }

    /// Luôn nhận: trả lỗi thì Telegram gửi lại mãi một nội dung mà module không hiểu.
    fn xu_ly(&self, payload: Value) -> BoxFuture<'_, Result<Value, String>> {
        Box::pin(async move { Ok(json!({"ok": true, "tin_vao": self.nhan_hoac_bo(&payload).into_iter().collect::<Vec<_>>()})) })
    }
}

impl KenhRaProvider for TelegramBot {
    fn id(&self) -> &str {
        &self.id
    }

    fn kenh_ra(&self) -> Result<Vec<KenhDich>, String> {
        Ok(self.dich.iter().map(|d| KenhDich { kenh_id: d.id.clone(), ten: Some(d.ten.clone()) }).collect())
    }

    fn cac_bot(&self) -> Vec<BotRa> {
        let ma = ma_bot(&self.token).to_string();
        vec![BotRa { ten: ma.clone(), ma }]
    }

    fn bot_cua(&self, _: &str) -> Option<usize> {
        Some(0)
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
            // Kiểm tệp trước khi gửi bất kỳ phần chữ nào.
            let tep = match Tep::doc(&noi_dung["_tep"]) {
                Ok(t) => t,
                Err(ma) => return that_bai(ma),
            };
            let phan = kieu_chu::tach(noi_dung["van_ban"].as_str().unwrap_or(""), GIOI_HAN_TIN, TIN_TOI_DA);
            if phan.is_empty() && tep.is_none() {
                return that_bai("noi_dung_thieu");
            }
            let chu_thich = match phan.as_slice() {
                [p] if tep.is_some() && p.chu.chars().count() <= GIOI_HAN_CHU_THICH => Some(p),
                _ => None,
            };
            let gui_truoc = if chu_thich.is_some() { &phan[..0] } else { &phan[..] };
            for (i, p) in gui_truoc.iter().enumerate() {
                if let Err(h) = self.gui_mot_phan(d, p).await {
                    tracing::warn!(ma = h.ma, "telegram-bot: gửi không thành công");
                    return Ok(h.tra(i));
                }
            }
            if let Some(t) = tep {
                if let Err(h) = self.gui_phan(Value::Null, Some((&t, d, chu_thich))).await {
                    tracing::warn!(ma = h.ma, "telegram-bot: gửi tệp không thành công");
                    return Ok(h.tra(gui_truoc.len()));
                }
            }
            Ok(json!({"ok": true}))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bot_thu(nghe: &tokio::net::TcpListener) -> TelegramBot {
        TelegramBot {
            id: "telegram-bot".into(),
            goc: format!("http://{}", nghe.local_addr().expect("cổng")),
            token: "123:gia".into(),
            dich: vec![Dich { id: "thu".into(), ten: "Thử".into(), chat_id: json!("-500"), chu_de: Some(7) }],
            cach: CachGoi {
                cho_phep_loopback: true,
                pham_vi: PhamVi::Internet,
                kiem_tls: true,
                het_gio: Duration::from_secs(3),
                tran_byte: 4096,
            },
            cach_nhan: CachNhan::Tat,
            tep_moc: PathBuf::new(),
            nhan: Mutex::new(TrangThaiNhan::default()),
        }
    }

    async fn gui_thu(bot: &TelegramBot, noi_dung: Value) -> Value {
        bot.gui_tin(KenhDich { kenh_id: "thu".into(), ten: None }, noi_dung).await.expect("gửi")
    }

    #[tokio::test]
    async fn gui_tep_dung_khuon_va_khong_chen_tieu_de() {
        use axum::body::Bytes;
        use axum::http::{HeaderMap, Uri};
        use axum::{Json, Router};

        let nghe = tokio::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0)).await.expect("mở cổng");
        let bot = bot_thu(&nghe);
        let (gui, mut nhan) = tokio::sync::mpsc::unbounded_channel();
        let app = Router::new().fallback(axum::routing::post(move |uri: Uri, dau: HeaderMap, than: Bytes| {
            let gui = gui.clone();
            async move {
                let lenh = uri.path().strip_prefix("/bot123:gia/").expect("đường dẫn").to_string();
                let kieu = dau["content-type"].to_str().expect("kiểu").to_string();
                gui.send((lenh, kieu, than)).expect("ghi yêu cầu");
                Json(json!({"ok": true}))
            }
        }));
        let may = tokio::spawn(async move { axum::serve(nghe, app).await.expect("máy giả") });

        for (kieu, lenh, truong) in [
            ("application/pdf", "sendDocument", "document"),
            ("image/jpeg", "sendPhoto", "photo"),
            ("image/png", "sendPhoto", "photo"),
            ("image/webp", "sendPhoto", "photo"),
        ] {
            let tep = json!({"ten": "../thu\\a\"\r\nX-Gia:1.bin", "kieu": kieu, "du_lieu": "AP9h"});
            let chu = "🙂".repeat(512);
            assert_eq!(gui_thu(&bot, json!({"van_ban": chu, "_tep": [tep]})).await, json!({"ok": true}));
            let (goi, loai, than) = nhan.try_recv().expect("đã gọi");
            assert_eq!(goi, lenh);
            let bien = loai.strip_prefix("multipart/form-data; boundary=").expect("biên");
            assert!(!bien.is_empty());
            let mut dung = format!(
                "--{bien}\r\nContent-Disposition: form-data; name=\"chat_id\"\r\n\r\n-500\r\n\
                 --{bien}\r\nContent-Disposition: form-data; name=\"message_thread_id\"\r\n\r\n7\r\n\
                 --{bien}\r\nContent-Disposition: form-data; name=\"caption\"\r\n\r\n{chu}\r\n\
                 --{bien}\r\nContent-Disposition: form-data; name=\"{truong}\"; filename=\"aX-Gia1.bin\"\r\n\
                 Content-Type: {kieu}\r\n\r\n"
            )
            .into_bytes();
            dung.extend_from_slice(&[0, 255, b'a']);
            dung.extend_from_slice(format!("\r\n--{bien}--\r\n").as_bytes());
            assert_eq!(than.as_ref(), dung.as_slice());
            assert!(nhan.try_recv().is_err());
        }

        let png = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=";
        let tep = json!({"ten": "thu.bin", "kieu": "application/octet-stream", "du_lieu": png});
        assert_eq!(gui_thu(&bot, json!({"_tep": [tep]})).await, json!({"ok": true}));
        let (lenh, _, than) = nhan.try_recv().expect("ảnh");
        assert_eq!(lenh, "sendPhoto");
        assert!(String::from_utf8_lossy(&than).contains("name=\"photo\"; filename=\"thu.bin\"\r\nContent-Type: image/png\r\n\r\n"));
        let anh = STANDARD.decode(png).expect("ảnh PNG");
        assert!(than.windows(anh.len()).any(|p| p == anh.as_slice()));
        assert!(nhan.try_recv().is_err());

        let tep = json!({"ten": "a.txt", "kieu": "text/plain", "du_lieu": "YWJj"});
        for chu in [format!("{}a", "🙂".repeat(512)), "🙂".repeat(513), "🙂".repeat(1024)] {
            assert_eq!(gui_thu(&bot, json!({"van_ban": chu, "_tep": [tep]})).await, json!({"ok": true}));
            let (lenh, _, than) = nhan.try_recv().expect("tệp kèm chú thích");
            assert_eq!(lenh, "sendDocument");
            assert!(String::from_utf8_lossy(&than).contains(&format!("name=\"caption\"\r\n\r\n{chu}\r\n")));
            assert!(nhan.try_recv().is_err());
        }
        let chu = format!("{}a", "🙂".repeat(1024));
        assert_eq!(gui_thu(&bot, json!({"van_ban": chu, "_tep": [tep]})).await, json!({"ok": true}));
        let (lenh, _, than) = nhan.try_recv().expect("chữ trước");
        assert_eq!(lenh, "sendMessage");
        let v: Value = serde_json::from_slice(&than).expect("chữ");
        assert_eq!(v["text"], chu);
        assert_eq!(v["message_thread_id"], 7);
        let (lenh, _, than) = nhan.try_recv().expect("tệp sau");
        assert_eq!(lenh, "sendDocument");
        assert!(!String::from_utf8_lossy(&than).contains("name=\"caption\""));

        assert_eq!(gui_thu(&bot, json!({"_tep": [tep]})).await, json!({"ok": true}));
        let (lenh, _, than) = nhan.try_recv().expect("chỉ tệp");
        assert_eq!(lenh, "sendDocument");
        assert!(!String::from_utf8_lossy(&than).contains("name=\"caption\""));
        assert!(nhan.try_recv().is_err());
        may.abort();
    }

    #[tokio::test]
    async fn ten_tep_dai_giu_duoi_va_dau_to_hop() {
        use axum::body::Bytes;
        use axum::{Json, Router};

        let nghe = tokio::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0)).await.expect("mở cổng");
        let bot = bot_thu(&nghe);
        let (gui, mut nhan) = tokio::sync::mpsc::unbounded_channel();
        let app = Router::new().route(
            "/bot123:gia/sendDocument",
            axum::routing::post(move |than: Bytes| {
                let gui = gui.clone();
                async move {
                    gui.send(than).expect("ghi yêu cầu");
                    Json(json!({"ok": true}))
                }
            }),
        );
        let may = tokio::spawn(async move { axum::serve(nghe, app).await.expect("máy giả") });

        let dau = "ta\u{0300}i lie\u{0323}\u{0302}u-";
        for duoi in [".pdf", ".docx"] {
            let ten = format!("{dau}{}{duoi}", "đ".repeat(130));
            let tep = json!({"ten": ten, "kieu": "application/octet-stream", "du_lieu": "YWJj"});
            assert_eq!(gui_thu(&bot, json!({"_tep": [tep]})).await, json!({"ok": true}));
            let than = nhan.try_recv().expect("đã gọi");
            let dung = format!("{dau}{}{duoi}", "đ".repeat(120 - dau.chars().count() - duoi.chars().count()));
            assert!(String::from_utf8_lossy(&than).contains(&format!("filename=\"{dung}\"\r\n")));
        }
        may.abort();
    }

    #[tokio::test]
    async fn tu_choi_kieu_chu_thich_thi_gui_lai_tep_kem_chu_thuan() {
        use axum::body::Bytes;
        use axum::http::{StatusCode, Uri};
        use axum::{Json, Router};

        let nghe = tokio::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0)).await.expect("mở cổng");
        let bot = bot_thu(&nghe);
        let (gui, mut nhan) = tokio::sync::mpsc::unbounded_channel();
        let app = Router::new().fallback(axum::routing::post(move |uri: Uri, than: Bytes| {
            let gui = gui.clone();
            async move {
                let lenh = uri.path().strip_prefix("/bot123:gia/").expect("đường dẫn").to_string();
                let co_kieu = String::from_utf8_lossy(&than).contains("name=\"caption_entities\"");
                gui.send((lenh, than)).expect("ghi yêu cầu");
                if co_kieu {
                    (StatusCode::BAD_REQUEST, Json(json!({"ok": false, "error_code": 400})))
                } else {
                    (StatusCode::OK, Json(json!({"ok": true})))
                }
            }
        }));
        let may = tokio::spawn(async move { axum::serve(nghe, app).await.expect("máy giả") });

        for (kieu, lenh) in [("application/pdf", "sendDocument"), ("image/png", "sendPhoto")] {
            let tep = json!({"ten": "thu.bin", "kieu": kieu, "du_lieu": "YWJj"});
            assert_eq!(gui_thu(&bot, json!({"van_ban": "**Thử**", "_tep": [tep]})).await, json!({"ok": true}));
            for co_kieu in [true, false] {
                let (goi, than) = nhan.try_recv().expect("đã gọi");
                let than = String::from_utf8_lossy(&than);
                assert_eq!(goi, lenh);
                assert_eq!(than.contains("name=\"caption_entities\""), co_kieu);
                assert!(than.contains("name=\"caption\"\r\n\r\nThử\r\n"));
                assert!(than.contains("filename=\"thu.bin\""));
                assert!(than.contains("\r\n\r\nabc\r\n"));
            }
            assert!(nhan.try_recv().is_err());
        }
        may.abort();
    }

    #[tokio::test]
    async fn anh_bi_tu_choi_thi_gui_tai_lieu_khong_lap_chu() {
        use axum::body::Bytes;
        use axum::http::{StatusCode, Uri};
        use axum::{Json, Router};

        let nghe = tokio::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0)).await.expect("mở cổng");
        let bot = bot_thu(&nghe);
        let (gui, mut nhan) = tokio::sync::mpsc::unbounded_channel();
        let app = Router::new().fallback(axum::routing::post(move |uri: Uri, than: Bytes| {
            let gui = gui.clone();
            async move {
                let lenh = uri.path().strip_prefix("/bot123:gia/").expect("đường dẫn").to_string();
                let anh = lenh == "sendPhoto";
                gui.send((lenh, than)).expect("ghi yêu cầu");
                if anh {
                    (StatusCode::BAD_REQUEST, Json(json!({"ok": false, "error_code": 400, "description": "PHOTO_INVALID_DIMENSIONS"})))
                } else {
                    (StatusCode::OK, Json(json!({"ok": true})))
                }
            }
        }));
        let may = tokio::spawn(async move { axum::serve(nghe, app).await.expect("máy giả") });

        for dai in [false, true] {
            let chu = if dai { "a".repeat(1025) } else { "Ảnh thử".to_string() };
            let tep = json!({"ten": "thu.png", "kieu": "image/png", "du_lieu": "YWJj"});
            assert_eq!(gui_thu(&bot, json!({"van_ban": chu, "_tep": [tep]})).await, json!({"ok": true}));
            if dai {
                let (lenh, than) = nhan.try_recv().expect("chữ trước");
                assert_eq!(lenh, "sendMessage");
                let v: Value = serde_json::from_slice(&than).expect("chữ");
                assert_eq!(v["text"], chu);
            }
            for (lenh, truong) in [("sendPhoto", "photo"), ("sendDocument", "document")] {
                let (goi, than) = nhan.try_recv().expect("đã gọi");
                let than = String::from_utf8_lossy(&than);
                assert_eq!(goi, lenh);
                assert!(than.contains(&format!("name=\"{truong}\"; filename=\"thu.png\"")));
                assert!(than.contains("Content-Type: image/png\r\n\r\nabc\r\n"));
                assert_eq!(than.contains("name=\"caption\""), !dai);
                if !dai {
                    assert!(than.contains("name=\"caption\"\r\n\r\nẢnh thử\r\n"));
                }
            }
            assert!(nhan.try_recv().is_err());
        }
        may.abort();
    }

    #[tokio::test]
    async fn gui_tep_co_them_thoi_gian_tai_len() {
        use axum::{Json, Router};

        let nghe = tokio::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0)).await.expect("mở cổng");
        let mut bot = bot_thu(&nghe);
        bot.cach.het_gio = Duration::from_millis(100);
        let app = Router::new().route(
            "/bot123:gia/sendDocument",
            axum::routing::post(|_: axum::body::Bytes| async {
                tokio::time::sleep(Duration::from_millis(300)).await;
                Json(json!({"ok": true}))
            }),
        );
        let may = tokio::spawn(async move { axum::serve(nghe, app).await.expect("máy giả") });
        let tep = json!({"ten": "thu.bin", "kieu": "application/octet-stream", "du_lieu": STANDARD.encode(vec![0; 256 * 1024])});
        assert_eq!(gui_thu(&bot, json!({"_tep": [tep]})).await, json!({"ok": true}));
        may.abort();
    }

    #[tokio::test]
    async fn tep_sai_khong_gui_ca_phan_chu() {
        let nghe = tokio::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0)).await.expect("mở cổng");
        let bot = bot_thu(&nghe);
        let tep = json!({"ten": "a.txt", "kieu": "text/plain", "du_lieu": "YWJj"});
        for (ds, ma) in [
            (json!([tep, tep]), "chi_gui_mot_tep"),
            (json!([{"ten": "a.txt", "kieu": "text/plain", "du_lieu": "%%%"}]), "tep_sai"),
            (json!([{"ten": "a.txt", "kieu": "text/plain", "du_lieu": "AAAA".repeat(TRAN_TEP / 3 + 1)}]), "tep_qua_lon"),
        ] {
            let mut noi_dung = json!({"van_ban": "a".repeat(1025)});
            noi_dung["_tep"] = ds;
            tokio::select! {
                _ = nghe.accept() => panic!("không được gọi API khi tệp sai"),
                kq = gui_thu(&bot, noi_dung) => {
                    assert_eq!(kq, json!({"ok": false, "ma": ma}));
                }
            }
        }
    }

    #[tokio::test]
    async fn gui_tep_dut_giua_chung_khong_gui_lai() {
        let nghe = tokio::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0)).await.expect("mở cổng");
        let bot = bot_thu(&nghe);
        let noi_dung = json!({"_tep": [{"ten": "a.txt", "kieu": "text/plain", "du_lieu": "YWJj"}]});
        let so = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let dem = so.clone();
        let may = tokio::spawn(async move {
            while let Ok((s, _)) = nghe.accept().await {
                let mut than = Vec::new();
                loop {
                    s.readable().await.expect("chờ đọc");
                    let mut buf = [0; 4096];
                    match s.try_read(&mut buf) {
                        Ok(0) => break,
                        Ok(n) => than.extend_from_slice(&buf[..n]),
                        Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => continue,
                        Err(_) => break,
                    }
                    if than.windows(7).any(|p| p == b"\r\nabc\r\n") {
                        dem.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                        break;
                    }
                }
            }
        });
        let kq = gui_thu(&bot, noi_dung.clone()).await;
        assert_eq!(kq["ok"], false);
        assert_eq!(kq["chac_chua_gui"], false);
        assert!(!kq.to_string().contains(&bot.token));
        assert_eq!(so.load(std::sync::atomic::Ordering::SeqCst), 1);
        may.abort();
        let _ = may.await;

        let kq = gui_thu(&bot, noi_dung).await;
        assert_eq!(kq["ok"], false);
        assert_eq!(kq["chac_chua_gui"], true);
        assert!(!kq.to_string().contains(&bot.token));
    }

    #[tokio::test]
    async fn tep_bi_tu_choi_sau_khi_chu_da_di() {
        use axum::http::StatusCode;
        use axum::{Json, Router};

        let nghe = tokio::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0)).await.expect("mở cổng");
        let bot = bot_thu(&nghe);
        let app = Router::new()
            .route("/bot123:gia/sendMessage", axum::routing::post(|| async { Json(json!({"ok": true})) }))
            .route(
                "/bot123:gia/sendDocument",
                axum::routing::post(|| async {
                    (StatusCode::TOO_MANY_REQUESTS, Json(json!({"ok": false, "error_code": 429, "parameters": {"retry_after": 99}})))
                }),
            );
        let may = tokio::spawn(async move { axum::serve(nghe, app).await.expect("máy giả") });
        for (chu, chac) in [("a".repeat(1024), true), ("a".repeat(1025), false)] {
            let noi_dung = json!({"van_ban": chu, "_tep": [{"ten": "a.txt", "kieu": "text/plain", "du_lieu": "YWJj"}]});
            let kq = gui_thu(&bot, noi_dung).await;
            assert_eq!(kq, json!({"ok": false, "ma": "bi_gioi_han", "chac_chua_gui": chac}));
        }
        may.abort();
    }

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
