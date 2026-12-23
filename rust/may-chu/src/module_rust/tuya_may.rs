//! Gọi Tuya Open API (đám mây): ký HMAC-SHA256, giữ token, dịch lỗi. Dùng chung cho `tuya` và `khoa-cua`.
//!
//! Chuỗi ký: `access_id + [token] + t + METHOD \n sha256(thân) \n \n đường dẫn kèm truy vấn đã xếp thứ tự`. Truy vấn phải
//! được nơi gọi viết sẵn theo thứ tự chữ cái. Khoá chỉ gửi tới sáu máy chủ của Tuya.

use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use hmac::{Hmac, Mac};
use reqwest::Method;
use serde_json::Value;
use sha2::Sha256;
use tokio::sync::Mutex;

use super::{BoiCanh, CachGoi, PhamVi, goi_http, sach};
use crate::crypto::sha256_hex;

/// Vùng của TÀI KHOẢN lúc đăng ký, không phải nơi ở.
const MAY_CHU: [(&str, &str); 6] = [
    ("america", "https://openapi.tuyaus.com"),
    ("china", "https://openapi.tuyacn.com"),
    ("europe", "https://openapi.tuyaeu.com"),
    ("india", "https://openapi.tuyain.com"),
    ("west-america", "https://openapi-ueaz.tuyaus.com"),
    ("west-europe", "https://openapi-weaz.tuyaeu.com"),
];
/// Xin token mới trước khi token cũ hết hạn chừng này.
const XIN_TRUOC: Duration = Duration::from_secs(60);
const MA_TOKEN_HONG: i64 = 1010;

pub struct TuyaMay {
    goc: String,
    access_id: String,
    access_secret: String,
    cach: CachGoi,
    /// Token và lúc phải xin lại.
    token: Mutex<Option<(String, Instant)>>,
}

/// Mã thiết bị ghép thẳng vào đường dẫn: chỉ nhận chữ, số, «-», «_».
pub fn ma_hop_le(ma: &str) -> bool {
    (1..=64).contains(&ma.len()) && ma.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
}

struct LoiTuya {
    ma: i64,
    cau: String,
}

impl TuyaMay {
    /// `None` khi chưa khai khoá nào; khai thiếu một nửa hoặc sai vùng thì lỗi.
    pub fn tu_cau_hinh(bc: &BoiCanh<'_>) -> Result<Option<Self>, String> {
        let (id, secret) = (bc.chu("access_id"), bc.chu("access_secret"));
        if id.is_empty() && secret.is_empty() {
            return Ok(None);
        }
        if id.is_empty() || secret.is_empty() {
            return Err("Access ID và Access Secret phải đi cùng nhau.".into());
        }
        let vung = if bc.chu("vung").is_empty() { "america".to_string() } else { bc.chu("vung").to_lowercase() };
        let (_, goc) = MAY_CHU.iter().find(|(v, _)| *v == vung).ok_or_else(|| {
            format!("Vùng «{}» không có; chọn: {}.", sach(&vung, 30), MAY_CHU.map(|(v, _)| v).join(", "))
        })?;
        Ok(Some(Self {
            goc: bc.goc(goc),
            access_id: id.into(),
            access_secret: secret.into(),
            cach: CachGoi {
                cho_phep_loopback: bc.cho_phep_loopback,
                pham_vi: PhamVi::Internet,
                kiem_tls: true,
                het_gio: Duration::from_secs(15),
                tran_byte: 2 * 1024 * 1024,
            },
            token: Mutex::default(),
        }))
    }

    async fn gui(&self, pt: Method, duong: &str, than: Option<&Value>, token: &str) -> Result<Value, LoiTuya> {
        let loi = |cau: String| LoiTuya { ma: 0, cau };
        let than = than.map(Value::to_string).unwrap_or_default();
        let t = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis()).to_string();
        let ky = {
            let chuoi = format!("{}{token}{t}{pt}\n{}\n\n{duong}", self.access_id, sha256_hex(than.as_bytes()));
            let mut m = Hmac::<Sha256>::new_from_slice(self.access_secret.as_bytes()).expect("HMAC nhận khoá mọi độ dài");
            m.update(chuoi.as_bytes());
            m.finalize().into_bytes().iter().map(|b| format!("{b:02X}")).collect::<String>()
        };
        let tra = goi_http(self.cach, pt, &format!("{}{duong}", self.goc), |yc| {
            let mut yc = yc
                .header("client_id", &self.access_id)
                .header("sign", ky)
                .header("t", t)
                .header("sign_method", "HMAC-SHA256");
            if !token.is_empty() {
                yc = yc.header("access_token", token);
            }
            if than.is_empty() { yc } else { yc.header("content-type", "application/json").body(than) }
        })
        .await
        .map_err(|e| loi(format!("Không gọi được Tuya: {}.", e.cau())))?;
        let mut v = tra.json();
        if v["success"] == Value::Bool(true) {
            return Ok(v["result"].take());
        }
        if !v.is_object() {
            return Err(loi(format!("Tuya trả lời sai định dạng (HTTP {}).", tra.ma)));
        }
        let ma = v["code"].as_i64().unwrap_or(0);
        let msg = sach(v["msg"].as_str().unwrap_or(""), 200);
        // Tuya không công bố bảng mã đầy đủ cho ba lỗi này, chỉ câu chữ là ổn định.
        let thuong = msg.to_lowercase();
        let cau = if thuong.contains("cross") {
            "Sai vùng tài khoản: «vùng» phải đúng nơi chọn lúc đăng ký app Tuya.".into()
        } else if thuong.contains("sign invalid") {
            "Tuya không nhận chữ ký: Access Secret sai hoặc giờ máy chủ bị lệch.".into()
        } else if thuong.contains("subscription") || thuong.contains("permission") {
            "Dự án Tuya hết hạn hoặc chưa bật dịch vụ IoT Core; gia hạn ở iot.tuya.com, mục Service API.".into()
        } else {
            format!("Tuya báo lỗi mã {ma}: {msg}.")
        };
        Err(LoiTuya { ma, cau })
    }

    async fn lay_token(&self) -> Result<String, LoiTuya> {
        let mut o = self.token.lock().await;
        if let Some((t, den)) = &*o
            && Instant::now() < *den
        {
            return Ok(t.clone());
        }
        let v = self.gui(Method::GET, "/v1.0/token?grant_type=1", None, "").await?;
        let t = v["access_token"].as_str().filter(|t| !t.is_empty()).ok_or_else(|| LoiTuya {
            ma: 0,
            cau: "Tuya không cấp token; kiểm lại Access ID và Access Secret.".into(),
        })?;
        let song = Duration::from_secs(v["expire_time"].as_u64().unwrap_or(7200).min(86_400));
        *o = Some((t.to_string(), Instant::now() + song.saturating_sub(XIN_TRUOC)));
        Ok(t.to_string())
    }

    /// Gọi một API, trả phần `result`. Token bị Tuya thu sớm thì xin lại một lần: Tuya từ chối trước khi xử lý nên gọi lại là an toàn.
    pub async fn goi(&self, pt: Method, duong: &str, than: Option<&Value>) -> Result<Value, String> {
        let token = self.lay_token().await.map_err(|e| e.cau)?;
        match self.gui(pt.clone(), duong, than, &token).await {
            Err(e) if e.ma == MA_TOKEN_HONG => {
                {
                    let mut o = self.token.lock().await;
                    if o.as_ref().is_some_and(|(t, _)| *t == token) {
                        *o = None;
                    }
                }
                let token = self.lay_token().await.map_err(|e| e.cau)?;
                self.gui(pt, duong, than, &token).await.map_err(|e| e.cau)
            }
            kq => kq.map_err(|e| e.cau),
        }
    }

    pub async fn kiem(&self) -> Result<(), String> {
        self.lay_token().await.map(|_| ()).map_err(|e| e.cau)
    }
}
