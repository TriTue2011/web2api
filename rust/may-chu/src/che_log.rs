//! Che bí mật trong log hệ thống (thứ hiện ở `docker logs`), ngay tại đầu ghi nên mọi dòng của `tracing` đều đi qua.
//!
//! Nhận biết theo hình dạng chứ không theo tên biến: token ngẫu nhiên, băm hex, `Bearer …`, `password=…`, mã OTP,
//! khoá TOTP, email. Tên model, đường dẫn, tên biến môi trường giữ nguyên để còn đọc được log.

use std::borrow::Cow;
use std::io::{self, Write};
use std::sync::LazyLock;

use regex::{Captures, Regex};
use tracing_subscriber::fmt::MakeWriter;

#[allow(clippy::expect_used)] // mẫu là hằng số, bài thử `che_dung_thu` chạy qua đủ
fn mau(m: &str) -> Regex {
    Regex::new(m).expect("mẫu hợp lệ")
}

/// Mỗi mẫu giữ nhóm 1 (tên trường), bỏ giá trị theo sau.
static TRUONG: LazyLock<[Regex; 5]> = LazyLock::new(|| {
    [
        mau(r"((?:/|\b)bot\d+:)[A-Za-z0-9_\-]+"),
        mau(r"(?i)\b(authorization['\x22]?\s*[:=]\s*['\x22]?(?:(?:bearer|basic)\s+)?)[A-Za-z0-9_\-./+=]+"),
        mau(r"(?i)\b(bearer\s+)[A-Za-z0-9_\-./+=]+"),

        mau(r"(?i)\b((?:[A-Za-z0-9]+[_-])*(?:api_?key|(?:access_?|refresh_?|id_?)?token|key|password|passwd|mat_?khau|totp_?secret|secret|session_?key|passcode|otp|totp|pin)\\*['\x22]?[ \t]*[:=][ \t]*(?:\\*['\x22])?)(?:[^\x22\r\n]*(\x22)|[^'\r\n]*(')|[^,'\x22;}\]&\r\n]+)"),
        mau(r"(?i)\b((?:otp|totp|2fa|mfa|ma_xac_minh|passcode|verification_?code|code)\b[^\n\r]{0,16}?)\b\d{6}\b"),
    ]
});
static EMAIL: LazyLock<Regex> = LazyLock::new(|| mau(r"\b[A-Za-z0-9._%+-]+@([A-Za-z0-9.-]+\.[A-Za-z]{2,})\b"));
static DOAN: LazyLock<Regex> = LazyLock::new(|| mau(r"[A-Za-z0-9_\-]{16,}"));

fn la_bi_mat(s: &str) -> bool {
    let co = |f: fn(&u8) -> bool| s.bytes().any(|b| f(&b));
    let (hoa, so) = (co(u8::is_ascii_uppercase), co(u8::is_ascii_digit));
    let ten_bien = s.contains('_') && s.split('_').all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_uppercase() || b.is_ascii_digit()));
    if ten_bien {
        return false;
    }
    let hex = s.len() >= 32 && s.bytes().all(|b| b.is_ascii_hexdigit());
    let base32 = s.len() <= 64 && hoa && so && s.bytes().all(|b| matches!(b, b'A'..=b'Z' | b'2'..=b'7'));
    let ngau_nhien = s.len() >= 20 && hoa && so && (co(u8::is_ascii_lowercase) || s.contains(['-', '_']));
    hex || base32 || ngau_nhien
}

/// Che Cookie/Set-Cookie trước các mẫu trường: giá trị có nháy che tới
/// dấu nháy đóng cùng loại, tiêu đề thô che tới cuối dòng (ranh giới
/// «khoảng trắng rồi tên trường=» nhận nhầm cặp cookie sau dấu «;»).
/// Giữ nguyên tên trường và dấu phân cách.
fn che_cookie(s: &str) -> Cow<'_, str> {
    let thap = s.to_ascii_lowercase();
    let mut ra = String::new();
    let mut tu = 0_usize;
    let mut co = false;
    while let Some(vt) = thap[tu..].find("cookie") {
        let dau = tu + vt;
        // Tên trường đứng riêng hoặc sau «set-», không dính chữ phía trước.
        let truoc_ok = dau == 0 || {
            let c = s.as_bytes()[dau - 1];
            !(c.is_ascii_alphanumeric() || c == b'_')
        };
        let mut i = dau + "cookie".len();
        let bytes = s.as_bytes();
        while i < bytes.len() && bytes[i] == b'\\' {
            i += 1;
        }
        if i < bytes.len() && (bytes[i] == b'\'' || bytes[i] == b'"') {
            i += 1;
        }
        while i < bytes.len() && (bytes[i] == b' ' || bytes[i] == b'\t') {
            i += 1;
        }
        if !truoc_ok || i >= bytes.len() || (bytes[i] != b':' && bytes[i] != b'=') {
            ra.push_str(&s[tu..dau + "cookie".len()]);
            tu = dau + "cookie".len();
            continue;
        }
        i += 1;
        while i < bytes.len() && (bytes[i] == b' ' || bytes[i] == b'\t') {
            i += 1;
        }
        // Giá trị: có nháy (kể cả nháy thoát trong log JSON) thì tới dấu
        // nháy đóng; không nháy thì tới cuối dòng.
        let (dau_gt, cuoi_gt) = if i < bytes.len() && (bytes[i] == b'"' || bytes[i] == b'\'') {
            let nhay = bytes[i];
            let mut j = i + 1;
            while j < bytes.len() && bytes[j] != nhay && bytes[j] != b'\n' {
                j += 1;
            }
            (i + 1, j)
        } else if i + 1 < bytes.len() && bytes[i] == b'\\' && (bytes[i + 1] == b'"' || bytes[i + 1] == b'\'') {
            let nhay = bytes[i + 1];
            let mut j = i + 2;
            while j + 1 < bytes.len() && !(bytes[j] == b'\\' && bytes[j + 1] == nhay) && bytes[j] != b'\n' {
                j += 1;
            }
            (i + 2, j)
        } else {
            let mut j = i;
            while j < bytes.len() && bytes[j] != b'\n' && bytes[j] != b'\r' {
                j += 1;
            }
            (i, j)
        };
        ra.push_str(&s[tu..dau_gt]);
        ra.push('…');
        tu = cuoi_gt;
        co = true;
    }
    if !co {
        return Cow::Borrowed(s);
    }
    ra.push_str(&s[tu..]);
    Cow::Owned(ra)
}

pub fn che(s: &str) -> Cow<'_, str> {
    let mut s = che_cookie(s);
    let mut thay = |r: &Regex, f: &dyn Fn(&Captures<'_>) -> String| {
        if let Cow::Owned(moi) = r.replace_all(&s, |c: &Captures<'_>| f(c)) {
            s = Cow::Owned(moi);
        }
    };
    for r in TRUONG.iter() {
        // Nhóm 2/3 là dấu nháy đóng của giá trị có nháy, giữ lại sau dấu che.
        thay(r, &|c| format!("{}…{}", &c[1], c.get(2).or_else(|| c.get(3)).map_or("", |m| m.as_str())));
    }
    thay(&EMAIL, &|c| format!("…@{}", &c[1]));
    thay(&DOAN, &|c| if la_bi_mat(&c[0]) { format!("…{}", &c[0][c[0].len() - 4..]) } else { c[0].to_string() });
    s
}

/// Đầu ghi của `tracing`: mỗi dòng log là một lượt ghi trọn vẹn, được che rồi mới ra ngoài.
#[derive(Clone, Copy)]
pub struct DauRa<F>(pub F);

pub struct Ghi<W: Write> {
    ra: W,
    dem: Vec<u8>,
}

impl<'a, W: Write, F: Fn() -> W> MakeWriter<'a> for DauRa<F> {
    type Writer = Ghi<W>;
    fn make_writer(&'a self) -> Ghi<W> {
        Ghi { ra: (self.0)(), dem: Vec::new() }
    }
}

impl<W: Write> Write for Ghi<W> {
    fn write(&mut self, b: &[u8]) -> io::Result<usize> {
        self.dem.extend_from_slice(b);
        Ok(b.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        let du = std::mem::take(&mut self.dem);
        self.ra.write_all(che(&String::from_utf8_lossy(&du)).as_bytes())?;
        self.ra.flush()
    }
}

impl<W: Write> Drop for Ghi<W> {
    fn drop(&mut self) {
        let _ = self.flush();
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::expect_used)]
    use super::*;
    use std::sync::{Arc, Mutex};

    #[test]
    fn che_dung_thu() {
        for (vao, bi_mat) in [
            ("gọi /bot123456:AbC-gia_1/getMe", "AbC-gia_1"),
            ("Authorization: Bearer khoa.gia", "khoa.gia"),
            ("password=ngan1 xong", "ngan1"),
            (r#"{"mat_khau": "a b", "x": 1}"#, " b"),
            (r#"thân {\"token\":\"gia 1\"}"#, "gia 1"),
            ("/cb?access_token=gia123&x=1", "gia123"),
            ("mã OTP là 123456", "123456"),
            ("thử an.binh@example.com", "an.binh"),
            ("totp GEZDGNBVGY3TQOJQ", "GEZDGNBVGY3TQOJQ"),
            ("sk-Gia0000aaaaBBBB1111cccc", "aaaaBBBB"),
            ("băm 0123456789abcdef0123456789abcdef", "89abcdef0123"),
            ("new_password=ngan1, x=1", "ngan1"),
            (r#""client_secret":"abc123xyz""#, "abc123xyz"),
            ("WEB2API_ADMIN_KEY=nha-toi-2026 xong", "nha-toi-2026"),
            ("Cookie: theme=dark; session=k3j9x0q7m2p5w8z1a4b6", "k3j9x0q7m2p5w8z1a4b6"),
            ("Set-Cookie: sid=gia123; Path=/; HttpOnly", "Path=/"),
            ("Set-Cookie: sid=gia123; Expires=Wed, 21 Oct 2015 07:28:00 GMT; Path=/; HttpOnly", "HttpOnly"),
        ] {
            assert!(!che(vao).contains(bi_mat), "{vao} → {}", che(vao));
        }
        for giu in ["model gemini-3.1-pro-preview-customtools", "W2A_GEMINI_BOTGUARD_KEY thiếu", "/api/tai-khoan/bang-phan-loai 200", "id tk-c3a79248be2b88cc", "nạp 2 module trong 35 ms"] {
            assert_eq!(che(giu), giu);
        }
        assert_eq!(che("x token=abc&y=1"), "x token=…&y=1");
        // B1: tiền tố nối bằng «_»/«-» vẫn che giá trị, giữ phần log còn lại.
        assert_eq!(che("new_password=ngan1, x=1"), "new_password=…, x=1");
        assert_eq!(che(r#""client_secret":"abc123xyz", "x": 1"#), r#""client_secret":"…", "x": 1"#);
        assert_eq!(che("WEB2API_ADMIN_KEY=nha-toi-2026 xong"), "WEB2API_ADMIN_KEY=…");
        // B2: mọi cặp cookie sau dấu «;» đều bị che, kể cả thuộc tính.
        assert_eq!(che("Cookie: theme=dark; session=k3j9x0q7"), "Cookie: …");
        assert_eq!(che("Set-Cookie: sid=gia123; Path=/; HttpOnly"), "Set-Cookie: …");
        assert_eq!(che(r#"{"cookie": "a=1; b=2", "x": 1}"#), r#"{"cookie": "…", "x": 1}"#);
    }

    #[derive(Clone, Default)]
    struct So(Arc<Mutex<Vec<u8>>>);
    impl Write for So {
        fn write(&mut self, b: &[u8]) -> io::Result<usize> {
            self.0.lock().expect("khoá").extend_from_slice(b);
            Ok(b.len())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn dong_log_that_da_che() {
        let so = So::default();
        let ghi = so.clone();
        let sub = tracing_subscriber::fmt().with_ansi(false).with_writer(DauRa(move || ghi.clone())).finish();
        tracing::subscriber::with_default(sub, || tracing::warn!(token = "gia-ngan", loi = %"hỏng ở https://x.test/?key=abc", "gọi cho an@example.com"));
        let chu = String::from_utf8(so.0.lock().expect("khoá").clone()).expect("utf-8");
        assert!(chu.contains("gọi cho …@example.com") && chu.ends_with('\n'), "{chu}");
        assert!(!["gia-ngan", "abc", "an@"].iter().any(|x| chu.contains(x)), "{chu}");
    }
}
