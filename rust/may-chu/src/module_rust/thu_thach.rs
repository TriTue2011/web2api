//! thuthach — nhận ra trang đang đòi xác minh (CAPTCHA, mã OTP, mã hai lớp) rồi báo cần người. Chỉ đọc cấu trúc trang do người gọi đưa
//! vào: không tải trang, không gọi mạng, không giải, không tích ô, không trả lại sitekey, token hay đoạn trang nào.
//!
//! Dấu hiệu chỉ lấy từ THẺ và THUỘC TÍNH thật cộng mã trong thẻ `<script>`; chữ trong bài viết, chú thích và mã trích dẫn không tính.
//! Mọi thuộc tính của một dấu hiệu phải nằm trên cùng một thẻ.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use reqwest::Url;
use serde_json::{Map, Value, json};

use super::{BoiCanh, BoxFuture, ModuleRust};
use crate::quan_tri::thiet_bi::NguonThucThe;
use crate::thoi_gian::{ghi_iso_utc_secs, unix_now_secs};

const TRAN_HTML: usize = 1_048_576;
const TRAN_URL: usize = 2048;
const TRAN_HUONG_DAN: usize = 300;
/// Thẻ thật không có nhiều thuộc tính như vậy; quá số này thì bỏ, kẻo trang cố ý viết dài làm máy tính mãi.
const THUOC_TINH_TOI_DA: usize = 100;

/// Mã loại và tên, xếp theo thứ tự ưu tiên: thử thách nhìn thấy được trước, ô nhập mã trước CAPTCHA chữ. Hai loại cuối chỉ nhận qua URL.
const LOAI: &[(&str, &str)] = &[
    ("turnstile", "Cloudflare Turnstile / trang kiểm tra Cloudflare"),
    ("chon_hinh", "Thử thách chọn hình (khung chọn ảnh, người dùng tự chọn)"),
    ("recaptcha_v2", "reCAPTCHA v2 (ô «Tôi không phải người máy»)"),
    ("recaptcha_v3", "reCAPTCHA v3 (vô hình, chấm điểm phía máy chủ)"),
    ("xac_thuc_hai_lop", "Mã xác thực hai lớp TOTP (người dùng tự nhập mã)"),
    ("ma_otp", "Mã OTP một lần từ SMS, email hoặc ứng dụng xác thực (người dùng tự nhập)"),
    ("captcha_chu", "CAPTCHA chữ hoặc hình cổ điển (ảnh mã và ô nhập)"),
    ("botguard", "Google BotGuard / thử thách JavaScript phía Google"),
    ("thu_thach_khac", "Thử thách đăng nhập khác (nhận qua đường dẫn)"),
];

/// Tên trường tự khai là mã một lần. Đây là tên do trang tự đặt, HTML chỉ có một thuộc tính chuẩn (`one-time-code`) mà nhiều trang bỏ qua.
const TEN_OTP: &[&str] = &["otp", "otp_code", "otp-code", "ma_otp", "sms_code", "email_code", "verification_code", "verification-code"];
/// Ô số của địa chỉ thư, cùng khuôn với ô OTP nhưng không phải mã xác minh.
const TEN_THU_TIN: &[&str] = &["zip", "postal", "buu_dien", "buudien", "post_code", "postcode"];

// ── Đọc cấu trúc trang ──

#[derive(Default)]
struct The {
    ten: String,
    tt: Vec<(String, String)>,
}

impl The {
    fn goc(&self, k: &str) -> &str {
        self.tt.iter().find(|(a, _)| a == k).map_or("", |(_, v)| v)
    }

    fn thuong(&self, k: &str) -> String {
        self.goc(k).to_lowercase()
    }

    fn co(&self, k: &str, v: &str) -> bool {
        self.thuong(k).contains(v)
    }
}

/// Các thẻ mở và mã trong từng `<script>`. Trang hỏng thì lấy phần đọc được.
fn doc_trang(s: &str) -> (Vec<The>, String) {
    let (mut the, mut ma) = (Vec::new(), String::new());
    let mut con = s;
    while let Some(i) = con.find('<') {
        con = &con[i + 1..];
        if let Some(sau) = con.strip_prefix("!--") {
            con = sau.find("-->").map_or("", |k| &sau[k + 3..]);
            continue;
        }
        if !con.starts_with(|c: char| c.is_ascii_alphabetic()) {
            continue;
        }
        let (t, sau) = doc_the(con);
        con = sau;
        // Bên trong script và style không có thẻ nào khác.
        if t.ten == "script" || t.ten == "style" {
            let dong = format!("</{}", t.ten);
            let het = con.as_bytes().windows(dong.len()).position(|w| w.eq_ignore_ascii_case(dong.as_bytes())).unwrap_or(con.len());
            if t.ten == "script" {
                ma.push_str(&con[..het]);
                ma.push('\n');
            }
            con = &con[het..];
        }
        the.push(t);
    }
    (the, ma)
}

/// `s` bắt đầu ngay sau dấu `<`. Trả thẻ và phần còn lại sau dấu `>`.
fn doc_the(s: &str) -> (The, &str) {
    let het_ten = |s: &str, dung: &[char]| s.find(|c: char| c.is_whitespace() || dung.contains(&c)).unwrap_or(s.len());
    let k = het_ten(s, &['>', '/']);
    let mut the = The { ten: s[..k].to_ascii_lowercase(), tt: Vec::new() };
    let mut con = &s[k..];
    loop {
        con = con.trim_start_matches(|c: char| c.is_whitespace() || c == '/');
        if con.is_empty() {
            return (the, con);
        }
        if let Some(sau) = con.strip_prefix('>') {
            return (the, sau);
        }
        // Dấu «=» đứng đầu thuộc về tên thuộc tính, nên luôn tiến ít nhất một ký tự.
        let dau = con.chars().next().map_or(1, char::len_utf8);
        let k = dau + het_ten(&con[dau..], &['>', '/', '=']);
        let ten = con[..k].to_lowercase();
        con = con[k..].trim_start();
        let mut gia_tri = "";
        if let Some(sau) = con.strip_prefix('=') {
            con = sau.trim_start();
            if let Some(nhay) = con.chars().next().filter(|c| matches!(c, '"' | '\'')) {
                let than = &con[1..];
                let het = than.find(nhay).unwrap_or(than.len());
                gia_tri = &than[..het];
                con = than.get(het + 1..).unwrap_or("");
            } else {
                let het = het_ten(con, &['>']);
                gia_tri = &con[..het];
                con = &con[het..];
            }
        }
        if the.tt.len() < THUOC_TINH_TOI_DA && !the.tt.iter().any(|(a, _)| *a == ten) {
            the.tt.push((ten, gia_tri.replace("&amp;", "&")));
        }
    }
}

/// Máy chủ, đường dẫn, và `render` có mang khoá v3 không (`explicit`, `onload` là cách vẽ ô v2). Địa chỉ không ghi `https:` hoặc là đường tương đối cũng nhận.
fn dia_chi(src: &str) -> Option<(String, String, bool)> {
    let u = Url::parse("https://trang.invalid/").ok()?.join(src.trim()).ok()?;
    let render = u.query_pairs().any(|(k, v)| k.eq_ignore_ascii_case("render") && !matches!(v.as_ref(), "" | "explicit" | "onload"));
    Some((u.host_str().unwrap_or_default().to_lowercase(), u.path().to_lowercase(), render))
}

/// (dấu hiệu chắc, dấu hiệu mơ hồ).
fn tu_trang(html: &str) -> (BTreeSet<&'static str>, BTreeSet<&'static str>) {
    let (the, ma) = doc_trang(html);
    let (mut chac, mut mo_ho) = (BTreeSet::new(), BTreeSet::new());
    let (mut co_anh, mut co_o, mut anh_ma, mut o_ma) = (false, false, false, false);
    for t in &the {
        for lop in t.thuong("class").split_whitespace() {
            match lop {
                "cf-turnstile" => { chac.insert("turnstile"); }
                "g-recaptcha" => { chac.insert("recaptcha_v2"); }
                l if l.starts_with("rc-imageselect") => { chac.insert("chon_hinh"); }
                _ => {}
            }
        }
        if t.thuong("id") == "recaptcha-anchor" {
            chac.insert("recaptcha_v2");
        }
        if matches!(t.ten.as_str(), "iframe" | "script") && let Some((may, duong, render)) = dia_chi(t.goc("src")) {
            if may == "challenges.cloudflare.com" {
                chac.insert("turnstile");
            }
            let khung = |k: &str| t.ten == "iframe" && ["api2", "enterprise"].iter().any(|b| duong.contains(&format!("/recaptcha/{b}/{k}")));
            if khung("bframe") {
                chac.insert("chon_hinh");
            }
            if khung("anchor") {
                chac.insert("recaptcha_v2");
            }
            if t.ten == "script" && render && (duong.ends_with("/recaptcha/api.js") || duong.ends_with("/recaptcha/enterprise.js")) {
                chac.insert("recaptcha_v3");
            }
        }
        match t.ten.as_str() {
            "img" => {
                co_anh = true;
                anh_ma |= ["src", "alt", "id", "class"].iter().any(|k| t.co(k, "captcha"));
            }
            "input" | "textarea" => {
                co_o = true;
                o_ma |= ["name", "id"].iter().any(|k| t.co(k, "captcha"));
            }
            _ => {}
        }
        if t.ten != "input" {
            continue;
        }
        let ten = [t.thuong("name"), t.thuong("id")];
        let tu_dien = t.thuong("autocomplete");
        let tu_dien = |v: &str| tu_dien.split_whitespace().any(|x| x == v);
        if ten.iter().any(|x| x == "totppin" || x == "totp_pin") {
            chac.insert("xac_thuc_hai_lop");
        }
        if tu_dien("one-time-code") || ten.iter().any(|x| TEN_OTP.contains(&x.as_str())) {
            chac.insert("ma_otp");
        }
        // Ô chỉ nhận 4 đến 8 chữ số mà không nói là gì: có thể là OTP.
        let vua = t.goc("maxlength").trim().parse::<u32>().is_ok_and(|n| (4..=8).contains(&n));
        if vua && t.thuong("inputmode") == "numeric" && !tu_dien("postal-code") && !ten.iter().any(|x| TEN_THU_TIN.iter().any(|m| x.contains(m))) {
            mo_ho.insert("ma_otp");
        }
    }
    if ["grecaptcha.execute", "grecaptcha.enterprise.execute"].iter().any(|k| ma.contains(k)) {
        chac.insert("recaptcha_v3");
    }
    if (anh_ma && co_o) || (o_ma && co_anh) {
        chac.insert("captcha_chu");
    }
    (chac, mo_ho)
}

/// Chỉ xét máy chủ và từng đoạn đường dẫn; phần sau dấu `?` hay chứa token nên không đụng tới.
fn tu_url(url: &str) -> Option<&'static str> {
    let u = Url::parse(url.trim()).ok()?;
    if u.host_str().is_some_and(|m| m.eq_ignore_ascii_case("challenges.cloudflare.com")) {
        return Some("turnstile");
    }
    let duong = u.path().to_lowercase();
    let doan: Vec<&str> = duong.split('/').filter(|d| !d.is_empty()).collect();
    let cap = |a: &str, b: &str| doan.windows(2).any(|w| w == [a, b]);
    if cap("challenge", "recaptcha") {
        Some("recaptcha_v2")
    } else if cap("challenge", "botguard") {
        Some("botguard")
    } else if doan.starts_with(&["cdn-cgi", "challenge-platform"]) {
        Some("turnstile")
    } else {
        doan.contains(&"challenge").then_some("thu_thach_khac")
    }
}

/// (loại, mức tin cậy, dấu hiệu).
fn phan_loai(html: &str, url: &str) -> Option<(&'static str, &'static str, String)> {
    let (chac, mo_ho) = tu_trang(html);
    for (ma, _) in LOAI {
        if chac.contains(ma) {
            return Some((ma, "cao", format!("html:{ma}")));
        }
        if mo_ho.contains(ma) {
            return Some((ma, "thap", format!("html:{ma}")));
        }
    }
    tu_url(url).map(|ma| (ma, "trung_binh", format!("url:{ma}")))
}

// ── Module ──

struct ThuThach {
    id: String,
    tien_to: String,
    noi_mo: String,
}

pub(super) fn dung(bc: &BoiCanh<'_>) -> Result<Arc<dyn ModuleRust>, String> {
    let noi_mo = match bc.cau_hinh.get("kenh_no_vnc") {
        None | Some(Value::Null) => String::new(),
        Some(Value::String(s)) if s.trim().chars().count() <= TRAN_HUONG_DAN => s.trim().to_string(),
        Some(Value::String(_)) => return Err("«Hướng dẫn mở noVNC» dài quá 300 ký tự.".into()),
        Some(_) => return Err("«Hướng dẫn mở noVNC» phải là chữ.".into()),
    };
    Ok(Arc::new(ThuThach { id: bc.id.into(), tien_to: bc.tien_to.into(), noi_mo }))
}

impl ThuThach {
    fn kiem_tra(&self, ts: &Map<String, Value>) -> Value {
        let doc = |k: &str| match ts.get(k) {
            None | Some(Value::Null) => Ok(None),
            Some(Value::String(s)) => Ok(Some(s.clone())),
            Some(_) => Err(json!({"ok": false, "loi": format!("«{k}» phải là chữ.")})),
        };
        let (html, url) = match (doc("html"), doc("url")) {
            (Ok(h), Ok(u)) => (h, u),
            (Err(e), _) | (_, Err(e)) => return e,
        };
        if html.is_none() && url.is_none() {
            return json!({"ok": false, "loi": "Cần nội dung trang («html») hoặc địa chỉ trang («url»)."});
        }
        let (html, url) = (html.unwrap_or_default(), url.unwrap_or_default());
        if html.chars().count() > TRAN_HTML {
            return json!({"ok": false, "loi": "Trang quá lớn, tối đa 1.048.576 ký tự."});
        }
        if url.chars().count() > TRAN_URL {
            return json!({"ok": false, "loi": "Địa chỉ trang quá dài, tối đa 2.048 ký tự."});
        }
        let kq = match phan_loai(&html, &url) {
            Some((loai, tin_cay, dau_hieu)) => json!({"co_thu_thach": true, "loai": loai, "can_nguoi": true, "tin_cay": tin_cay, "dau_hieu": [dau_hieu],
                "trang_thai": "can_nguoi", "huong_dan": self.huong_dan()}),
            None => json!({"co_thu_thach": false, "loai": null, "can_nguoi": false, "tin_cay": null, "dau_hieu": [], "trang_thai": "khong_thu_thach", "huong_dan": []}),
        };
        json!({"ok": true, "ket_qua": kq})
    }

    fn huong_dan(&self) -> [String; 3] {
        [
            if self.noi_mo.is_empty() { "Mở màn hình trình duyệt từ xa ở trang Tài khoản.".into() } else { format!("Mở màn hình trình duyệt từ xa: {}", self.noi_mo) },
            "Tự hoàn thành bước xác minh trên màn hình đó.".into(),
            "Đóng màn hình; lần sau dùng lại phiên đã qua xác minh.".into(),
        ]
    }
}

impl ModuleRust for ThuThach {
    fn kiem(&self) -> BoxFuture<'_, Result<Map<String, Value>, String>> {
        Box::pin(async { Ok(Map::new()) })
    }

    fn suc_khoe(&self) -> BoxFuture<'_, Value> {
        Box::pin(async { json!({"ok": true, "che_do": "chi_nhan_dien", "so_loai_ho_tro": LOAI.len()}) })
    }

    fn thiet_bi(self: Arc<Self>) -> Option<Arc<dyn NguonThucThe>> {
        Some(self)
    }
}

impl NguonThucThe for ThuThach {
    fn id(&self) -> &str {
        &self.id
    }

    fn tien_to(&self) -> &str {
        &self.tien_to
    }

    fn thuc_the(&self) -> BoxFuture<'_, Result<Vec<Value>, String>> {
        let ds = vec![json!({"id": format!("{}.thu_thach", self.tien_to), "ten": "Nhận ra trang đòi xác minh, báo cần người", "loai": "cong_cu", "rui_ro_mac_dinh": "doc",
            "tinh_nang": [
                {"hanh_dong": "kiem_tra", "mo_ta": "Xem trang có đang đòi CAPTCHA, mã OTP hay mã hai lớp không. Chỉ đọc nội dung đưa vào, không tải trang và không giải",
                 "tham_so": {"type": "object", "required": [], "additionalProperties": false, "properties": {
                    "html": {"type": "string", "maxLength": TRAN_HTML, "bi_mat": true, "description": "Mã nguồn trang"},
                    "url": {"type": "string", "maxLength": TRAN_URL, "bi_mat": true, "description": "Địa chỉ trang; phần sau dấu ? bị bỏ qua"}}}},
                {"hanh_dong": "loai_ho_tro", "mo_ta": "Liệt kê các loại xác minh nhận ra được",
                 "tham_so": {"type": "object", "required": [], "additionalProperties": false, "properties": {}}}]})];
        Box::pin(async move { Ok(ds) })
    }

    fn trang_thai(&self, ids: Vec<String>) -> BoxFuture<'_, Result<BTreeMap<String, Value>, String>> {
        let co = format!("{}.thu_thach", self.tien_to);
        Box::pin(async move {
            Ok(ids.into_iter().filter(|i| *i == co).map(|i| (i, json!({"gia_tri": "san_sang", "don_vi": null, "luc": ghi_iso_utc_secs(unix_now_secs()), "hop_le": true}))).collect())
        })
    }

    fn thuc_hien(&self, _: String, hanh_dong: String, ts: Map<String, Value>) -> BoxFuture<'_, Result<Value, String>> {
        Box::pin(async move {
            Ok(match hanh_dong.as_str() {
                "kiem_tra" => self.kiem_tra(&ts),
                "loai_ho_tro" => {
                    let ds: Vec<Value> = LOAI.iter().map(|(ma, ten)| json!({"loai": ma, "ten": ten, "cach_xu_ly": "can_nguoi"})).collect();
                    json!({"ok": true, "ket_qua": {"loai_ho_tro": ds}})
                }
                _ => json!({"ok": false, "loi": "Module chỉ nhận ra và báo cần người, không giải."}),
            })
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Trang mẫu và kết quả lấy từ bản Python (`test/test_web2api_nv175_thuthach.py`).
    #[test]
    fn giong_ban_python() {
        let ds: Vec<Value> = serde_json::from_str(include_str!("../../tests/du-lieu/thu-thach.json")).expect("dữ liệu");
        assert!(ds.len() > 20);
        for c in &ds {
            let ra = phan_loai(c["html"].as_str().expect("html"), c["url"].as_str().expect("url"));
            assert_eq!(json!([ra.as_ref().map(|r| r.0), ra.as_ref().map(|r| r.1)]), json!([c["loai"], c["tin_cay"]]), "{}", c["ten"]);
        }
    }

    #[test]
    fn trang_hong_va_cach_viet_khac() {
        let loai = |h: &str| phan_loai(h, "").map(|r| r.0);
        assert_eq!(loai("<IFRAME SRC='//www.google.com/recaptcha/enterprise/anchor?k=x&amp;a=1'>"), Some("recaptcha_v2"));
        assert_eq!(loai("<div class=cf-turnstile>"), Some("turnstile"));
        assert_eq!(loai("<script>var a = '<div class=\"g-recaptcha\">'</script>"), None, "chuỗi trong mã không phải thẻ");
        assert_eq!(loai("<script src=\"https://www.google.com/recaptcha/api.js?render=explicit\"></script>"), None, "vẽ ô v2 theo lệnh, chưa có ô nào");
        assert_eq!(loai("<!-- <div class=g-recaptcha> --><p title='a > b' class=x>"), None);
        for h in ["<", "<a", "<a =", "<a b", "<a b=", "<a b='", "<!--", "<script", "<script>", "<ế =\"", "<a =\u{a0}=>"] {
            assert_eq!(loai(h), None, "{h}");
        }
        // Trang lớn toàn dấu mở thẻ vẫn xong ngay.
        let luc = std::time::Instant::now();
        let _ = loai(&"<script ".repeat(TRAN_HTML / 8));
        let _ = loai(&"<a b=".repeat(TRAN_HTML / 5));
        let _ = loai(&format!("<a {}", (0..TRAN_HTML / 8).map(|i| format!("b{i} ")).collect::<String>()));
        assert!(luc.elapsed() < std::time::Duration::from_secs(3), "{:?}", luc.elapsed());
    }
}
