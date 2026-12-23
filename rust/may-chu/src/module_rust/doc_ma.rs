//! doc-ma-hop-thu — đọc mã xác minh nhà cung cấp gửi về Gmail, để lượt đăng nhập tự điền thay vì dừng chờ người nhập.
//!
//! Chỉ xem: mở hộp thư bằng EXAMINE, đọc bằng BODY.PEEK. Chỉ nhận mã khi cả ba điều đúng: thư tới SAU lúc bắt đầu đăng nhập, thư gửi
//! cho đúng tài khoản đang đăng nhập, và Gmail xác nhận người gửi là tên miền của nhà cung cấp (dòng «Từ» ai cũng ghi bừa được).
//! Mã không vào nhật ký, không ra API.

use std::collections::BTreeSet;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex, PoisonError};

use mail_parser::decoders::html::html_to_text;
use mail_parser::{Message, MessageParser};
use serde_json::{Map, Value, json};

use super::email::{doc_ds, ds_mat_khau, nguoi_gui};
use super::email_day::{Imap, LoiThu, NoiToi, Tin};
use super::{BoiCanh, BoxFuture, ModuleRust};
use crate::api_tai_khoan::kho_tk::che_email;
use crate::ssrf::kiem_va_phan_giai_url;

const GMAIL: &str = "https://imap.gmail.com:993";
const THU_TOI_DA: usize = 512 * 1024;
const THU_MOI_LUOT: usize = 20;
const HOP_TOI_DA: usize = 20;

struct DocMa {
    goc: String,
    thu_loopback: bool,
    /// (địa chỉ Gmail, mật khẩu ứng dụng)
    hop: Vec<(String, String)>,
    loi: Mutex<Option<String>>,
}

pub(super) fn dung(bc: &BoiCanh<'_>) -> Result<Arc<dyn ModuleRust>, String> {
    let email = doc_ds(bc.cau_hinh.get("email"));
    // Google hiện mật khẩu ứng dụng thành bốn cụm cách nhau; dấu cách không thuộc mật khẩu.
    let mk: Vec<String> = ds_mat_khau(bc.cau_hinh.get("mat_khau_ung_dung")).iter().map(|m| m.split_whitespace().collect()).collect();
    if email.is_empty() {
        return Err("Chưa nhập địa chỉ Gmail.".into());
    }
    if email.len() != mk.len() || email.len() > HOP_TOI_DA {
        return Err(format!("Có {} địa chỉ Gmail nhưng {} mật khẩu ứng dụng; phải cùng số lượng, cùng thứ tự, nhiều nhất {HOP_TOI_DA}.", email.len(), mk.len()));
    }
    if let Some(i) = email.iter().position(|e| super::email::dia_chi(e).is_none()) {
        return Err(format!("Địa chỉ Gmail thứ {} không đúng.", i + 1));
    }
    let goc = bc.goc(GMAIL);
    Ok(Arc::new(DocMa { thu_loopback: goc != GMAIL, goc, hop: email.into_iter().zip(mk).collect(), loi: Mutex::default() }))
}

/// Hai cách viết của cùng một hộp Gmail: dấu chấm và phần sau dấu cộng không tính.
pub(crate) fn chuan_gmail(email: &str) -> String {
    let e = email.trim().to_ascii_lowercase();
    match e.split_once('@') {
        Some((ten, "gmail.com" | "googlemail.com")) => format!("{}@gmail.com", ten.split('+').next().unwrap_or(ten).replace('.', "")),
        _ => e,
    }
}

impl DocMa {
    async fn mo(&self, (email, mk): &(String, String)) -> Result<Imap, String> {
        let url = reqwest::Url::parse(&self.goc).map_err(|_| "Địa chỉ máy chủ thư sai.")?;
        let (_, _, _, ip) = kiem_va_phan_giai_url(&self.goc, self.thu_loopback).await.map_err(|_| "Không phân giải được imap.gmail.com.")?;
        let n = NoiToi {
            ten: url.host_str().unwrap_or("").into(),
            dia_chi: SocketAddr::new(ip, url.port_or_known_default().unwrap_or(993)),
            tin: if self.thu_loopback { Tin::Ghim(None) } else { Tin::NhaCap },
        };
        let kq = Imap::mo(&n, email, mk).await.map(|(i, _)| i).map_err(|e| match e {
            LoiThu::DangNhap(_) => format!("Gmail không nhận mật khẩu ứng dụng của {}. Tạo mật khẩu ứng dụng mới rồi nhập lại.", che_email(email)),
            LoiThu::Mang(c) => format!("Hộp thư {}: {c}.", che_email(email)),
        });
        *self.loi.lock().unwrap_or_else(PoisonError::into_inner) = kq.as_ref().err().cloned();
        kq
    }
}

impl ModuleRust for DocMa {
    fn kiem(&self) -> BoxFuture<'_, Result<Map<String, Value>, String>> {
        Box::pin(async {
            for h in &self.hop {
                self.mo(h).await?.dong().await;
            }
            Ok(Map::new())
        })
    }

    fn suc_khoe(&self) -> BoxFuture<'_, Value> {
        // Không đăng nhập thử: hỏi dày là Google khoá. Lỗi của lượt dùng thật gần nhất đã đủ nói lên tình trạng.
        let loi = self.loi.lock().unwrap_or_else(PoisonError::into_inner).clone();
        let v = loi.map_or_else(|| json!({"ok": true, "so_hop_thu": self.hop.len()}), |e| json!({"ok": false, "loi": e}));
        Box::pin(async move { v })
    }

    fn hop_thu_ma(&self) -> Vec<String> {
        self.hop.iter().map(|h| h.0.clone()).collect()
    }

    fn canh_ma<'a>(&'a self, email: &'a str) -> Option<BoxFuture<'a, Result<CanhMa, String>>> {
        let h = self.hop.iter().find(|h| chuan_gmail(&h.0) == chuan_gmail(email))?;
        Some(Box::pin(async move {
            let mut imap = self.mo(h).await?;
            let moc = imap.mo_hop_thu(false).await.map_err(|e| e.cau().to_string())?.uid_toi;
            Ok(CanhMa { imap, moc, email: email.trim().to_ascii_lowercase() })
        }))
    }
}

/// Hộp thư đang mở, chờ thư tới sau lúc mở.
pub struct CanhMa {
    imap: Imap,
    /// UID nhỏ nhất chưa xem.
    moc: u32,
    email: String,
}

impl CanhMa {
    /// Mã trong thư mới nhất do một trong các tên miền `mien` gửi; `None` là chưa có.
    pub(crate) async fn hoi(&mut self, mien: &[&str]) -> Result<Option<String>, String> {
        self.quet(mien).await.map_err(|e| e.cau().to_string())
    }

    async fn quet(&mut self, mien: &[&str]) -> Result<Option<String>, LoiThu> {
        // Mở lại hộp thư để máy chủ báo thư mới tới.
        self.imap.mo_hop_thu(false).await?;
        // `n:*` luôn trả thư cuối cùng, kể cả khi nó cũ hơn n.
        let mut moi: Vec<u32> = self.imap.tim(&format!("UID {}:*", self.moc)).await?.into_iter().filter(|u| *u >= self.moc).collect();
        moi.drain(..moi.len().saturating_sub(THU_MOI_LUOT));
        let mut ma = None;
        for uid in moi {
            let tho = self.imap.doc_thu(uid, THU_TOI_DA).await?;
            self.moc = uid.saturating_add(1);
            match tho.and_then(|t| doc_ma(&t, &self.email, mien)) {
                Some(Ok(m)) => ma = Some(m),
                // Nhà cung cấp đổi tên miền gửi thư thì dòng này cho biết cần khai thêm tên miền nào.
                Some(Err(la)) => tracing::warn!(ten_mien = %la, "có thư mang mã nhưng tên miền gửi không thuộc nhà cung cấp đang đăng nhập, bỏ qua"),
                None => {}
            }
        }
        Ok(ma)
    }

    pub(crate) async fn dong(self) {
        self.imap.dong().await;
    }
}

/// Mã trong thư đã xác nhận người gửi, gửi đúng tài khoản; `Err` là tên miền gửi khi nó không thuộc `mien`.
fn doc_ma(tho: &[u8], email: &str, mien: &[&str]) -> Option<Result<String, String>> {
    let thu = MessageParser::default().parse(tho)?;
    let (tu, that) = nguoi_gui(&thu).ok()?;
    let mien_tu = tu.rsplit('@').next()?;
    let dung_nha = mien.iter().any(|m| mien_tu.strip_suffix(m).is_some_and(|d| d.is_empty() || d.ends_with('.')));
    // Nhiều tài khoản chung một hộp Gmail: mã của tài khoản khác không được điền vào lượt này.
    let dung_nguoi = thu.to().is_some_and(|ds| ds.iter().filter_map(|a| a.address()).any(|a| a.eq_ignore_ascii_case(email)));
    if !(that && dung_nguoi) {
        return None;
    }
    tim_ma(&thu).map(|m| if dung_nha { Ok(m) } else { Err(mien_tu.to_string()) })
}

/// Mã sáu chữ số. Tiêu đề trước, rồi dòng chỉ có mã, rồi cả thư; chỗ nào có hai mã khác nhau thì thôi, không đoán.
fn tim_ma(thu: &Message<'_>) -> Option<String> {
    let la_ma = |t: &str| {
        let t = t.trim_matches(|c: char| matches!(c, '.' | ',' | ':' | ';' | '!' | '"' | '\'' | '(' | ')' | '[' | ']' | '*' | '«' | '»'));
        (t.len() == 6 && t.bytes().all(|b| b.is_ascii_digit())).then(|| t.to_string())
    };
    let trong = |s: &str| s.split_whitespace().filter_map(la_ma).collect::<BTreeSet<_>>();
    let than = thu.body_text(0).unwrap_or_default();
    // Đổi HTML thành chữ dán liền các ô cạnh nhau («mã445566Bản quyền»): xuống dòng ở mỗi thẻ đóng thì mã đứng riêng.
    let html = html_to_text(&thu.body_html(0).unwrap_or_default().replace("</", "<br></"));
    let rieng = |s: &str| s.lines().filter_map(|d| la_ma(d.trim())).collect::<BTreeSet<_>>();
    [trong(thu.subject().unwrap_or("")), rieng(&than), rieng(&html), trong(&than), trong(&html)]
        .into_iter()
        .find(|ds| !ds.is_empty())
        .filter(|ds| ds.len() == 1)
        .and_then(|ds| ds.into_iter().next())
}

#[cfg(test)]
mod tests {
    use super::*;

    const DAU: &str = "Authentication-Results: mx.google.com;\r\n dkim=pass header.i=@tm.nha-ai.example;\r\n dmarc=pass (p=REJECT) header.from=tm.nha-ai.example\r\n";
    const CHUNG: &str = "From: AI <otp@tm.nha-ai.example>\r\nTo: an+ai@gmail.com\r\n";

    fn thu(dau: &str, tieu_de: &str, kieu: &str, than: &str) -> Vec<u8> {
        format!("{dau}Subject: {tieu_de}\r\nContent-Type: {kieu}; charset=utf-8\r\n\r\n{than}\r\n").into_bytes()
    }

    #[test]
    fn chi_nhan_ma_cua_dung_nha_dung_nguoi() {
        let doc = |t: &[u8]| doc_ma(t, "an+ai@gmail.com", &["khac.example", "nha-ai.example"]).and_then(Result::ok);
        let dau = format!("{DAU}{CHUNG}");
        let dung = thu(&dau, "Mã của bạn là 123456", "text/plain", "x");
        assert_eq!(doc(&dung).as_deref(), Some("123456"));
        assert_eq!(doc_ma(&dung, "binh@gmail.com", &["nha-ai.example"]), None, "mã của tài khoản khác");
        assert_eq!(doc_ma(&dung, "an+ai@gmail.com", &["ai.example"]), Some(Err("tm.nha-ai.example".into())), "phải khớp theo ranh giới tên miền");
        assert_eq!(doc(&thu(CHUNG, "123456", "text/plain", "x")), None, "Gmail chưa xác nhận người gửi");
        assert_eq!(doc(&thu(&dau.replace("dmarc=pass", "dmarc=fail"), "123456", "text/plain", "x")), None);
        assert_eq!(doc(&thu(&format!("{dau}From: x@la.example\r\n"), "123456", "text/plain", "x")), None, "hai dòng «Từ»");
    }

    #[test]
    fn tim_dung_ma_va_khong_doan() {
        let tim = |td: &str, kieu: &str, than: &str| tim_ma(&MessageParser::default().parse(&thu("", td, kieu, than)).expect("thư"));
        assert_eq!(tim("Đăng nhập", "text/plain", "Đơn 654321 đã huỷ. Nhập mã:\r\n\r\n012345\r\n\r\nHết hạn sau 10 phút.").as_deref(), Some("012345"));
        assert_eq!(tim("Đăng nhập", "text/plain", "Mã là 111111 hoặc 222222.").as_deref(), None);
        assert_eq!(tim("Đăng nhập", "text/plain", "Số 1234567, màu #333333, 123-456").as_deref(), None);
        let html = "<html><head><style>p { color: 999999 }</style></head><body><p style=\"color:#333333\">Mã của bạn</p><div><b>445566</b></div><p>Bản quyền 2026</p></body></html>";
        assert_eq!(tim("Đăng nhập", "text/html", html).as_deref(), Some("445566"));
    }

    #[test]
    fn cau_hinh_va_ten_hop_thu() {
        let thu = |email: &str, mk: &str| {
            let ch = json!({"email": email, "mat_khau_ung_dung": mk});
            let bc = BoiCanh { id: "doc-ma-hop-thu", tien_to: "ma_xac_minh", cau_hinh: ch.as_object().expect("đối tượng"), cho_phep_loopback: false, thu_muc: std::path::PathBuf::new(), nha: None };
            dung(&bc)
        };
        let m = thu("An.Binh@gmail.com, b@gmail.com", "aaaa bbbb cccc dddd\nx").ok().expect("dựng");
        assert_eq!(m.hop_thu_ma(), ["an.binh@gmail.com", "b@gmail.com"]);
        assert!(m.canh_ma("anbinh+claude@gmail.com").is_some() && m.canh_ma("anbinh@example.com").is_none());
        assert!(thu("a@gmail.com", "x\ny").is_err() && thu("", "x").is_err() && thu("a", "x").is_err());
    }
}
