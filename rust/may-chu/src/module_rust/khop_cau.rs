//! Câu nói rõ ràng thành việc nhà, không cần AI: [`khop_cau`] trả đúng MỘT việc trên đúng MỘT thiết bị, hoặc `None` là «không chắc,
//! để AI lo». Hàm thuần: không gọi mạng, không ra lệnh. Quyền của người hỏi vẫn do bên gọi kiểm như mọi lệnh khác.
//!
//! Nguyên tắc: MỌI chữ trong câu phải được giải thích, bằng tên việc, tên thiết bị (và khu của nó), một con số hoặc lời đệm. Còn dư một
//! chữ («đừng», «nếu», «5 phút nữa», «chưa», «tiếng», «và quạt»…) là không chắc. Vì vậy không cần danh sách từ phủ định, từ chỉ giờ hay
//! từ để hỏi như bản Python (`khop_nhanh.py`), và không có ngưỡng điểm: thiếu một từ đệm thì câu chỉ đi đường AI (chậm hơn), không
//! bao giờ thành bấm nhầm.
//!
//! Tên việc lấy từ chính lời khai của thiết bị nên module nào cũng dùng được. So chữ theo `so_chu` ở mức chắc: không đoán gõ sai.

use serde_json::{Map, Value, json};
use unicode_normalization::UnicodeNormalization;

use crate::quan_tri::thiet_bi::{hanh_dong_chi_quan_tri, hanh_dong_nguy_hiem, kiem_tra_tham_so, lay_luoc_do_tham_so, viec_chi_doc};
use crate::quan_tri::tien_ich::bo_dau;
use crate::so_chu::{khop_chac, tach_tu_dau};

/// Câu dài hơn thì chắc chắn còn ý khác.
const TU_TOI_DA: usize = 20;
/// Lời đệm, tập đóng của hư từ. So NGUYÊN dấu: câu gõ không dấu thì «nha» có thể là «nhà», «di» có thể là gì khác, nên không bỏ.
const DEM: &[&str] =
    &["giúp", "giùm", "hộ", "cho", "anh", "chị", "em", "mình", "tôi", "với", "đi", "nhé", "nha", "luôn", "lên", "cái"];
/// Lời mở đầu lịch sự (theo `skip_words` tiếng Việt của Home Assistant).
const MO_DAU: &[&[&str]] = &[&["hãy"], &["làm", "ơn"], &["vui", "lòng"], &["xin"], &["giúp", "tôi"], &["giúp", "anh"], &["giúp", "em"]];
/// Chữ nối tới con số: «đặt … lên 25», «chỉnh … về 40».
const NOI_SO: &[&str] = &["lên", "xuống", "về", "thành", "là", "đến", "tới"];

#[derive(Debug, PartialEq)]
pub struct ViecChac {
    pub thuc_the: String,
    pub viec: String,
    pub tham_so: Map<String, Value>,
}

/// `ds`: MỌI thiết bị người hỏi được thấy, theo khuôn `/api/thiet-bi`. Đưa thiếu thì hàm không biết còn thiết bị khác cũng hợp câu.
pub fn khop_cau(cau: &str, ds: &[Map<String, Value>]) -> Option<ViecChac> {
    let cau: String = cau.nfc().collect();
    let chu: Vec<char> = cau.trim().chars().collect();
    // Dấu câu khác (dấu hỏi, ngoặc, hai chấm…) mang nghĩa mà hàm này không hiểu; «24.5» và «7,30» sẽ bị tách thành hai số.
    if !chu.iter().all(|c| c.is_alphanumeric() || matches!(c, ' ' | ',' | '.' | '!' | '%'))
        || chu.windows(3).any(|w| w[0].is_ascii_digit() && matches!(w[1], '.' | ',') && w[2].is_ascii_digit())
    {
        return None;
    }
    // Dấu % phải đứng ngay sau số; đưa về cùng dạng với đơn vị viết bằng chữ.
    if chu.iter().enumerate().any(|(i, c)| *c == '%' && (i == 0 || !chu[i - 1].is_ascii_digit())) {
        return None;
    }
    let tu = tach_tu_dau(&cau.replace('%', " phần trăm "));
    if tu.len() > TU_TOI_DA {
        return None;
    }
    let tu = bo_mo_dau(&tu, &cau);
    let tb: Vec<ThietBi<'_>> = ds.iter().filter_map(ThietBi::doc).collect();

    let mut cach_hieu: Option<ViecChac> = None;
    for t in &tb {
        for v in &t.viec {
            for ten_viec in &v.ten {
                let Some(con) = bo_ten_viec(tu, ten_viec) else { continue };
                for (cum, duoi) in cac_cach_tach(con) {
                    if !t.dung_la(cum) {
                        continue;
                    }
                    let Some(so) = doc_duoi(duoi, v) else { continue };
                    // Từ đây câu ĐÃ hiểu được theo một cách. Cách đó không làm được, hoặc có hai cách, đều là không chắc.
                    if tb.iter().filter(|k| k.co_the_la(cum)).count() != 1 {
                        return None;
                    }
                    let moi = t.chot(v, so)?;
                    if cach_hieu.as_ref().is_some_and(|c| *c != moi) {
                        return None;
                    }
                    cach_hieu = Some(moi);
                }
            }
        }
    }
    cach_hieu
}

struct ThietBi<'a> {
    muc: &'a Map<String, Value>,
    id: &'a str,
    ten: Vec<String>,
    khu: Vec<String>,
    viec: Vec<Viec<'a>>,
}

struct Viec<'a> {
    ma: &'a str,
    /// Các cách gọi việc này, mỗi cách là một dãy từ.
    ten: Vec<Vec<String>>,
    can: Can<'a>,
}

enum Can<'a> {
    KhongGi,
    /// Đúng một tham số số; `true` khi thang là 0–100.
    So(&'a str, bool),
    /// Chữ, danh sách chọn hay nhiều tham số: để AI điền.
    Khac,
}

impl<'a> ThietBi<'a> {
    /// Chỗ chỉ đọc vẫn có thể trùng tên với thiết bị điều khiển được.
    fn doc(muc: &'a Map<String, Value>) -> Option<Self> {
        let chu = |k: &str| muc.get(k).and_then(Value::as_str).unwrap_or("");
        let khai = muc.get("tinh_nang").unwrap_or(&Value::Null);
        let viec: Vec<Viec<'a>> = khai
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|t| {
                let ma = t["hanh_dong"].as_str()?;
                let mo_ta = t["mo_ta"].as_str().unwrap_or("");
                // «Chỉnh độ sáng 0–100»: phần từ chữ số trở đi là giới hạn, không phải tên việc.
                let mo_ta = tach_tu_dau(mo_ta.split(|c: char| c.is_ascii_digit()).next().unwrap_or(""));
                Some(Viec { ma, ten: ten_viec(ma, &mo_ta), can: can_gi(lay_luoc_do_tham_so(khai, ma)) })
            })
            .collect();
        (!chu("ten").is_empty()).then(|| Self { muc, id: chu("id"), ten: tach_tu_dau(chu("ten")), khu: tach_tu_dau(chu("khu")), viec })
    }

    /// Mọi từ của cụm đều có ở tên hoặc khu. Rộng tay: để đếm xem còn ai khác cũng có thể là thiết bị được nhắc.
    fn co_the_la(&self, cum: &[String]) -> bool {
        // Chỗ chỉ đọc phải khớp tên, không tính cảm biến có tên dài hơn như «Đèn bếp công suất».
        if self.viec.is_empty() {
            return self.dung_la(cum);
        }
        cum.iter().filter(|t| *t != "ở").all(|c| self.ten.iter().chain(&self.khu).any(|t| khop_chac(c, t) >= 1.0))
    }

    /// Cụm gọi đúng thiết bị này: mở đầu bằng từ đầu của tên («Phòng khách» không phải «rèm phòng khách»), mỗi từ ứng với một từ riêng,
    /// và phần tên không được nhắc chỉ là chữ chỉ chỗ («đèn» đủ gọi «Đèn bếp» ở khu Bếp; «máy» không đủ gọi «Máy lạnh»).
    fn dung_la(&self, cum: &[String]) -> bool {
        let khop = |a: &String, b: &String| khop_chac(a, b) >= 1.0;
        if !cum.first().zip(self.ten.first()).is_some_and(|(a, b)| khop(a, b)) {
            return false;
        }
        let dung_cum = |a: &[String], b: &[String]| a.len() == b.len() && a.iter().zip(b).all(|(a, b)| khop(a, b));
        // Chỉ lược phần cuối tên khi đó là cả tên khu.
        let dung_ten = |ten: &[String]| {
            dung_cum(ten, &self.ten)
                || (ten.len() < self.ten.len()
                    && dung_cum(ten, &self.ten[..ten.len()])
                    && dung_cum(&self.ten[ten.len()..], &self.khu))
        };
        // Khu phải đứng sau tên, không xen chữ của khu vào giữa tên.
        if let Some(i) = cum.iter().position(|t| t == "ở") {
            return !self.khu.is_empty() && dung_cum(&cum[i + 1..], &self.khu) && dung_ten(&cum[..i]);
        }
        dung_ten(cum)
            || (!self.khu.is_empty() && cum.len() > self.khu.len() && {
                let (ten, khu) = cum.split_at(cum.len() - self.khu.len());
                dung_ten(ten) && dung_cum(khu, &self.khu)
            })
    }

    /// Việc cần người duyệt, chỉ đọc, chỉ dành cho quản trị, hay của bên thứ ba thì không đi đường tắt.
    fn chot(&self, v: &Viec<'_>, so: Option<i64>) -> Option<ViecChac> {
        let khai = self.muc.get("tinh_nang")?;
        let tham_so = match (&v.can, so) {
            (Can::KhongGi, None) => Map::new(),
            (Can::So(ten, _), Some(so)) => Map::from_iter([((*ten).to_string(), json!(so))]),
            _ => return None,
        };
        let loai = self.muc.get("loai").and_then(Value::as_str);
        let chan = self.muc.get("cho_xac_nhan") == Some(&json!(true))
            // Xác nhận hay hạ mức rủi ro không thay cho duyệt từng lần; công tắc ảo cũng có thể cấp điện cho tải chưa biết.
            || matches!(loai, Some("scene" | "alarm_control_panel" | "lock" | "water_heater" | "switch" | "input_boolean" | "valve"))
            || (loai == Some("cover")
                && self.muc.get("thuoc_tinh").and_then(|t| t["device_class"].as_str()).is_some_and(super::home_assistant::la_cua_ra_vao))
            || self.muc.get("thuoc_tinh").is_some_and(|t| t["nguon_ngoai"] == true)
            || hanh_dong_nguy_hiem(self.muc, v.ma)
            || viec_chi_doc(self.muc, v.ma)
            || hanh_dong_chi_quan_tri(khai, v.ma)
            || kiem_tra_tham_so(khai, v.ma, &tham_so).is_err();
        (!chan).then(|| ViecChac { thuc_the: self.id.into(), viec: v.ma.into(), tham_so })
    }
}

/// Hai cách gọi: từ của mã việc viết lại có dấu theo mô tả (`chinh_sang` + «Chỉnh độ sáng» = «chỉnh sáng»), và cả mô tả.
fn ten_viec(ma: &str, mo_ta: &[String]) -> Vec<Vec<String>> {
    let mut con = mo_ta.iter();
    let gon: Option<Vec<String>> = ma.split('_').map(|m| con.find(|t| bo_dau(t.trim_end_matches('~')) == m).cloned()).collect();
    let mut ra: Vec<Vec<String>> = gon.into_iter().chain([mo_ta.to_vec()]).filter(|t| !t.is_empty()).collect();
    ra.dedup();
    ra
}

fn can_gi(luoc_do: Option<&Value>) -> Can<'_> {
    let Some(l) = luoc_do else { return Can::KhongGi };
    let can: Vec<&str> = l["required"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
    match can.as_slice() {
        [] => Can::KhongGi,
        [ten] => {
            let p = &l["properties"][*ten];
            if p["enum"].is_null() && matches!(p["type"].as_str(), Some("integer" | "number")) {
                Can::So(*ten, p["minimum"].as_f64() == Some(0.0) && p["maximum"].as_f64() == Some(100.0))
            } else {
                Can::Khac
            }
        }
        _ => Can::Khac,
    }
}

/// Chỉ bỏ lời gọi đúng tên trợ lý, không đoán tên người được gọi.
fn bo_mo_dau<'a>(tu: &'a [String], cau: &str) -> &'a [String] {
    let mut dau = cau.split_whitespace();
    let goi_tro_ly = dau.next().is_some_and(|t| t.to_lowercase() == "bắp")
        && dau.next().is_some_and(|t| t.starts_with(char::is_alphabetic));
    let mut con = match tu {
        [_, oi, con @ ..] if goi_tro_ly && oi == "ơi" => con,
        _ => tu,
    };
    while let Some(m) = MO_DAU.iter().find(|m| con.len() >= m.len() && con.iter().zip(**m).all(|(a, b)| a == b)) {
        con = &con[m.len()..];
    }
    con
}

fn bo_ten_viec<'a>(tu: &'a [String], dau: &[String]) -> Option<&'a [String]> {
    (tu.len() > dau.len() && tu.iter().zip(dau).all(|(a, b)| khop_chac(a, b) >= 1.0)).then(|| &tu[dau.len()..])
}

/// Mọi cách chia phần sau tên việc thành [lời đệm] + cụm gọi thiết bị + đuôi.
fn cac_cach_tach(con: &[String]) -> impl Iterator<Item = (&[String], &[String])> {
    let dem = con.iter().take_while(|t| DEM.contains(&t.as_str())).count();
    (0..=dem).flat_map(move |d| (d + 1..=con.len()).map(move |h| (&con[d..h], &con[h..])))
}

/// Đuôi câu: `[chữ nối] số [đơn vị]` rồi lời đệm. `None`: còn chữ không hiểu. `Some(None)`: không có số.
fn doc_duoi(duoi: &[String], v: &Viec<'_>) -> Option<Option<i64>> {
    let mut con = duoi;
    let mut so = None;
    if let Can::So(_, thang_tram) = v.can {
        let sau_noi = con.split_first().filter(|(t, _)| NOI_SO.contains(&t.as_str())).map_or(con, |(_, c)| c);
        if let Some((n, c)) = sau_noi.split_first().and_then(|(t, c)| Some((so_nguyen(t)?, c))) {
            so = Some(n);
            // Đơn vị thuộc đại lượng đặt, không phải một chữ bất kỳ trong mô tả.
            con = match c {
                [a, b, c @ ..] if thang_tram && v.ma != "dat_nhiet_do" && a == "phần" && b == "trăm" => c,
                [a, c @ ..] if v.ma == "dat_nhiet_do" && a == "độ" => c,
                _ => c,
            };
        }
    }
    con.iter().all(|t| DEM.contains(&t.as_str())).then_some(so)
}

fn so_nguyen(t: &str) -> Option<i64> {
    let t = t.trim_end_matches('~');
    (t.len() <= 6 && t.bytes().all(|b| b.is_ascii_digit())).then(|| t.parse().ok()).flatten()
}
