//! Thay thông tin riêng trong câu hỏi bằng nhãn `[[LOẠI_1]]` rồi điền lại vào câu trả lời, để AI bên ngoài không thấy giá trị thật.
//!
//! Chỉ thay những thứ nhận ra được bằng CẤU TRÚC (số có kiểm tra, dạng địa chỉ, chuỗi ngẫu nhiên) và cụm chủ nhà tự khai. Tên người,
//! địa chỉ viết bằng lời thì máy không tự nhận ra được: phải khai.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::LazyLock;

use regex::{Captures, Regex, RegexBuilder};
use serde_json::{Value, json};

const LOAI: &[&str] = &["KHOA_RIENG", "MAT_KHAU", "EMAIL", "MAC", "IP", "VI_TRI", "THE", "CCCD", "SDT", "KHOA"];

macro_rules! mau_vi_tri {
    // Vĩ độ trước như cũ; kinh độ ba chữ số đứng trước (GeoJSON) hoặc sau thì hai số thập phân đã đủ dấu hiệu.
    () => { r"(?:-?\d{1,2}\.\d{4,}\s*,\s*-?\d{1,3}\.\d{4,}|-?\d{3}\.\d{2,}\s*,\s*-?\d{1,2}\.\d{2,}|-?\d{1,2}\.\d{2,}\s*,\s*-?\d{3}\.\d{2,})" };
}

static VI_TRI: LazyLock<Regex> = LazyLock::new(|| Regex::new(mau_vi_tri!()).expect("mẫu cố định"));

/// Mỗi nhánh một nhóm đặt tên theo [`LOAI`]; nhánh trước thắng.
static MAU: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        r"(?P<KHOA_RIENG>-----BEGIN [A-Z ]*PRIVATE KEY-----[\s\S]*?-----END [A-Z ]*PRIVATE KEY-----)",
        // Chỉ phần giá trị bị thay; giữa hai bên có thể có vài từ («mật khẩu wifi nhà em là …»). Đây là danh sách từ, vì chữ «mật khẩu» không có cấu trúc nào khác để nhận ra.
        // Nhánh phần trăm đứng sau để «12%Meo» vẫn khớp trọn như cũ; nó chỉ nhận thêm dạng dấu phẩy thập phân «99,99%» mà nhánh thường cắt ở dấu phẩy nên không khớp được, còn ngoại lệ mức pin vẫn do `xac_nhan` xét theo ngữ cảnh trước «pin».
        r#"|(?i:(?:mật\s*khẩu|mat[_ ]?khau)(?:\s+[\p{L}\d]{1,15}){0,3}?|password|passwd|passcode|otp|(?:mã|ma)[_ ]?pin|pin[_ ]?code|pin)["']?\s*(?:là|:|=)\s*["']?(?P<MAT_KHAU>[^\s"',;]{4,128}|\d+(?:[.,]\d+)?%[^\s"',;]*)"#,
        r"|(?P<EMAIL>[A-Za-z0-9._%+-]+@[A-Za-z0-9-]+(?:\.[A-Za-z0-9-]+)*\.[A-Za-z]{2,})",
        r"|(?P<MAC>[0-9A-Fa-f]{2}(?::[0-9A-Fa-f]{2}){5}|[0-9A-Fa-f]{2}(?:-[0-9A-Fa-f]{2}){5})",
        // 127.x máy nào cũng giống nhau, không cho biết gì về nhà; che nó chỉ làm AI viết mã sai.
        r"|(?P<IP>(?:10|192\.168|172\.(?:1[6-9]|2\d|3[01]))(?:\.\d{1,3}){2,3})",
        r"|(?P<VI_TRI>", mau_vi_tri!(), ")",
        r"|(?P<SDT>\+\d(?:[ .-]?\d){8,14}|0[235789](?:[ .-]?\d){8,9})",
        r"|(?P<SO>\d(?:[ -]?\d){11,18})",
        r"|(?P<KHOA>[A-Za-z0-9_-]{24,})",
    ))
    .expect("mẫu cố định")
});
static NHAN: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\[\[([A-Z_]+_\d+)\]\]").expect("mẫu cố định"));
/// Đuôi có thể là một nhãn mới tới một nửa.
static DO_DANG: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\[(?:\[(?:[A-Z][A-Z_0-9]{0,30}\]?)?)?$").expect("mẫu cố định"));

fn luhn(so: &[u8]) -> bool {
    let tong: u32 = so.iter().rev().enumerate().map(|(i, c)| match (u32::from(c - b'0'), i % 2) {
        (d, 0) => d,
        (d, _) if d > 4 => d * 2 - 9,
        (d, _) => d * 2,
    }).sum();
    tong % 10 == 0
}

/// Chuỗi trông như khoá sinh ngẫu nhiên: đủ chữ hoa, chữ thường và số. Tên hàm, mã băm viết thường, tên model không dính.
fn ngau_nhien(s: &str) -> bool {
    let dem = |f: fn(&u8) -> bool| s.as_bytes().iter().filter(|b| f(b)).count();
    dem(u8::is_ascii_digit) >= 3 && dem(u8::is_ascii_uppercase) >= 3 && dem(u8::is_ascii_lowercase) >= 3
}

/// «Pin: 4%» là mức pin, không phải mã PIN: tỷ lệ phần trăm trong miền 0–100 rồi hết, hoặc tới dấu câu hay `\n` của JSON.
fn la_phan_tram(s: &str) -> bool {
    s.split_once('%').is_some_and(|(so, sau)| {
        so.len() <= 6
            && so.replace(',', ".").parse::<f64>().is_ok_and(|x| (0.0..=100.0).contains(&x))
            && !sau.trim_start_matches("\\n").contains(char::is_alphanumeric)
    })
}

/// Ngoại lệ phần trăm chỉ khi «pin» chỉ mức pin: chữ ngay trước «pin» là «mã», «password»… thì đó là mã PIN.
fn la_pin(truoc: &str) -> bool {
    let t = truoc.to_lowercase();
    fn cat(s: &str) -> &str { s.trim_end_matches(|c: char| c.is_whitespace() || matches!(c, '"' | '\'' | ':' | '=')) }
    let t = cat(&t);
    let t = t.strip_suffix("là").map_or(t, cat);
    let Some(dau) = t.strip_suffix("pin") else { return false };
    if dau.chars().next_back().is_some_and(char::is_alphanumeric) {
        return false;
    }
    let truoc_pin = dau.trim_end_matches(|c: char| c.is_whitespace() || matches!(c, '_' | '-' | '"' | '\'' | ':' | '='));
    let tu = truoc_pin.rsplit(|c: char| !c.is_alphanumeric()).next().unwrap_or("");
    !matches!(tu, "mã" | "ma" | "code" | "mật" | "khẩu" | "password" | "passwd" | "passcode" | "otp" | "secret" | "khóa" | "khoá" | "key")
}

/// Loại của một chỗ khớp, sau khi kiểm bằng phép kiểm riêng của loại đó. `truoc`: chữ ngay trước chỗ khớp (tên trường khi xét theo tên).
fn xac_nhan(loai: &'static str, s: &str, truoc: &str) -> Option<&'static str> {
    let so: Vec<u8> = s.bytes().filter(u8::is_ascii_digit).collect();
    let dung = match loai {
        // `password: string` trong mã nguồn không phải mật khẩu.
        "MAT_KHAU" => !(la_phan_tram(s) && la_pin(truoc)) && !s.starts_with("[[") && !s.starts_with("http") && s.bytes().any(|b| b.is_ascii_digit() || b.is_ascii_punctuation()),
        "VI_TRI" => s.split_once(',').is_some_and(|(x, y)| {
            let (Ok(x), Ok(y)) = (x.trim().parse::<f64>(), y.trim().parse::<f64>()) else { return false };
            (x.abs() <= 90.0 && y.abs() <= 180.0) || (x.abs() <= 180.0 && y.abs() <= 90.0)
        }),
        "IP" => s.split('.').count() == 4 && s.split('.').all(|p| p.parse::<u8>().is_ok()),
        "KHOA" => ngau_nhien(s),
        "SO" => {
            // Căn cước: 12 số, ba số đầu là mã tỉnh 001–096.
            let tinh = so.get(..3).and_then(|t| std::str::from_utf8(t).ok()?.parse::<u16>().ok());
            return if so.len() == 12 && tinh.is_some_and(|t| (1..=96).contains(&t)) {
                Some("CCCD")
            } else {
                (so.len() >= 13 && so[0] != b'0' && luhn(&so)).then_some("THE")
            };
        }
        _ => true,
    };
    dung.then_some(loai)
}

/// Giữ nguyên số nguyên lớn, chỉ bỏ phần thập phân bằng không.
fn khoa_so(n: &serde_json::Number) -> String {
    if n.is_f64() && let Some(x) = n.as_f64() && x.fract() == 0.0 {
        return if x == 0.0 { "0".into() } else { format!("{x:.0}") };
    }
    n.to_string()
}

#[derive(Clone)]
struct GioiHan {
    duoi: f64,
    tren: f64,
    nguyen: bool,
    boi: Vec<f64>,
}

impl Default for GioiHan {
    fn default() -> Self {
        Self { duoi: -9_007_199_254_740_991.0, tren: 9_007_199_254_740_991.0, nguyen: false, boi: Vec::new() }
    }
}

impl GioiHan {
    fn gop(&mut self, khuon: &Value) {
        self.nguyen |= khuon["type"] == "integer";
        if let Some(x) = khuon["minimum"].as_f64() {
            self.duoi = self.duoi.max(if khuon["exclusiveMinimum"] == true { x.next_up() } else { x });
        }
        if let Some(x) = khuon["maximum"].as_f64() {
            self.tren = self.tren.min(if khuon["exclusiveMaximum"] == true { x.next_down() } else { x });
        }
        if let Some(x) = khuon["exclusiveMinimum"].as_f64() {
            self.duoi = self.duoi.max(x.next_up());
        }
        if let Some(x) = khuon["exclusiveMaximum"].as_f64() {
            self.tren = self.tren.min(x.next_down());
        }
        if let Some(x) = khuon["multipleOf"].as_f64().filter(|x| *x > 0.0)
            && !self.boi.contains(&x)
        {
            self.boi.push(x);
        }
    }

    fn cap(&self, mut trong: impl FnMut(&serde_json::Number) -> bool, so_da_co: usize) -> Option<serde_json::Number> {
        if self.duoi > self.tren {
            return None;
        }
        let buoc = self.boi.iter().copied().reduce(f64::max).unwrap_or(1.0);
        let dau = (self.duoi / buoc).ceil();
        let cuoi = (self.tren / buoc).floor();
        let moc = (100_000.0 / buoc).ceil().max(dau).min(cuoi);
        let hop_le = |x: f64| {
            x >= self.duoi && x <= self.tren && (!self.nguyen || x.fract() == 0.0)
                && self.boi.iter().all(|b| {
                    let q = x / b;
                    (q - q.round()).abs() <= f64::EPSILON * q.abs().max(1.0)
                })
        };
        for i in 0..=so_da_co + 1 {
            for j in [moc + i as f64, moc - i as f64] {
                let x = j * buoc;
                if !hop_le(x) {
                    continue;
                }
                let n = if x.fract() == 0.0 { (x as i64).into() } else { serde_json::Number::from_f64(x)? };
                if trong(&n) {
                    return Some(n);
                }
            }
        }
        if !self.nguyen && self.boi.is_empty() {
            let mut x = self.duoi + (self.tren - self.duoi) / 2.0;
            for _ in 0..=so_da_co + 1 {
                if !hop_le(x) {
                    break;
                }
                let n = serde_json::Number::from_f64(x)?;
                if trong(&n) {
                    return Some(n);
                }
                x = x.next_up();
            }
        }
        None
    }
}

/// Đường trong dữ liệu, không tính các từ khoá của khuôn JSON.
#[derive(Clone, Default, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct Duong {
    ham: Option<String>,
    phan: Vec<String>,
}

impl Duong {
    pub(super) fn ham(ten: &str) -> Self {
        Self { ham: Some(ten.to_owned()), phan: Vec::new() }
    }

    pub(super) fn con(&self, ten: &str) -> Self {
        let mut d = self.clone();
        d.phan.push(format!(".{ten}"));
        d
    }

    pub(super) fn muc(&self, i: Option<usize>) -> Self {
        let mut d = self.clone();
        d.phan.push(i.map_or_else(|| "*".into(), |i| i.to_string()));
        d
    }

    fn khop(&self, d: &Self) -> bool {
        (self.ham == d.ham || (d.ham.as_deref() == Some("") && self.ham.is_some()))
            && self.phan.len() == d.phan.len()
            && self.phan.iter().zip(&d.phan).all(|(a, b)| a == b || (a == "*" && !b.starts_with('.')))
    }
}

/// Bảng nhãn của một lượt hỏi. Sống đúng một lượt, không ghi ra đâu.
#[derive(Default, Clone)]
pub struct Bang {
    /// Mẫu khớp và cờ cho biết giá trị khớp đang ở dạng đã thoát ký tự JSON.
    rieng: Vec<(Regex, bool, String)>,
    /// nhãn → giá trị thật.
    that: BTreeMap<String, String>,
    /// Cặp số trung tính đã gửi đi → cặp toạ độ gốc.
    toa_do: Vec<([f64; 2], [Value; 2])>,
    /// Cặp nhận ra trước khi JSON bỏ số 0 cuối.
    cap_san: BTreeSet<[u64; 2]>,
    /// Số riêng đã chuẩn hoá và giới hạn dùng chung giữa các lần xuất hiện.
    so_khai: BTreeSet<String>,
    gioi_han: BTreeMap<String, GioiHan>,
    /// Giới hạn riêng của từng thành phần trong cặp toạ độ.
    gioi_han_cap: BTreeMap<[u64; 2], [GioiHan; 2]>,
    /// Chỉ điền số tại đường đã gặp trong đối số hoặc khuôn trả lời; cờ kèm theo là trường ấy viết dạng thập phân.
    duong_so: BTreeMap<String, BTreeSet<(Duong, bool)>>,
    duong_cap: BTreeMap<[u64; 2], BTreeSet<Duong>>,
    pub(super) da_gom: bool,
    /// Số trung tính đã gửi đi → số JSON gốc.
    so_rieng: BTreeMap<String, Value>,
    /// Số đã có trong dữ liệu, không dùng làm số trung tính.
    so_san: BTreeSet<String>,
    pub(super) thieu_so: bool,
    dem: BTreeMap<&'static str, usize>,
    /// Số thứ tự nhãn đã cấp theo loại, tách khỏi số chỗ đã che để chỗ lặp không làm nhảy số nhãn.
    so_nhan: BTreeMap<&'static str, usize>,
    /// Nhãn đã nằm sẵn trong chữ của khách: không cấp trùng, không thì lúc điền lại chữ của khách bị đổi thành giá trị khác.
    san: BTreeSet<String>,
    /// Giữ yêu cầu JSON tới lúc điền luồng của module từ xa.
    pub(super) noi_dung_json: bool,
}

impl Bang {
    /// `rieng`: các cụm chủ nhà khai, khớp không phân biệt hoa thường.
    pub fn moi(rieng: &[String]) -> Self {
        let mut ds = Vec::new();
        let mut so_khai = BTreeSet::new();
        for s in rieng.iter().map(|s| s.trim()).filter(|s| !s.is_empty()) {
            if let Ok(n) = serde_json::from_str::<serde_json::Number>(s) {
                so_khai.insert(khoa_so(&n));
            }
            let json = json!(s).to_string();
            let thoat = &json[1..json.len() - 1];
            if thoat != s {
                ds.push((thoat.to_owned(), true));
            }
            ds.push((s.to_owned(), false));
        }
        // Cụm dài trước, kể cả dạng đã thoát trong chuỗi JSON.
        ds.sort_by_key(|(s, _)| std::cmp::Reverse(s.len()));
        let rieng = ds.into_iter().filter_map(|(s, thoat)| {
            let r = RegexBuilder::new(&regex::escape(&s)).case_insensitive(true).build().ok()?;
            Some((r, thoat, s))
        }).collect();
        Self { rieng, so_khai, ..Self::default() }
    }

    pub fn trong(&self) -> bool {
        self.that.is_empty()
    }

    /// Số chỗ đã che theo loại, để báo cho người dùng mà không lộ giá trị.
    pub fn dem(&self) -> Value {
        json!(self.dem)
    }

    fn nhan(&mut self, loai: &'static str, that: &str) -> String {
        // Đếm mọi chỗ đã che, kể cả chỗ lặp lại cùng một giá trị dùng chung nhãn.
        *self.dem.entry(loai).or_default() += 1;
        if let Some((n, _)) = self.that.iter().find(|(n, v)| *v == that && n.starts_with(loai)) {
            return format!("[[{n}]]");
        }
        let mut so = self.so_nhan.get(loai).copied().unwrap_or(0) + 1;
        let mut n = format!("{loai}_{so}");
        while self.san.contains(&n) || self.that.contains_key(&n) {
            so += 1;
            n = format!("{loai}_{so}");
        }
        self.so_nhan.insert(loai, so);
        self.that.insert(n.clone(), that.to_string());
        format!("[[{n}]]")
    }

    pub(super) fn ghi_nhan_san(&mut self, s: &str) {
        self.san.extend(NHAN.captures_iter(s).map(|c| c[1].to_string()));
    }

    pub(super) fn ghi_so_san(&mut self, n: &serde_json::Number) {
        self.so_san.insert(khoa_so(n));
    }

    fn loai_so(&self, khoa: &str, s: &str) -> Option<&'static str> {
        if self.so_khai.contains(s) {
            return Some("SO_RIENG");
        }
        if mat_khau_theo_ten(khoa, s).is_some() {
            return Some("MAT_KHAU");
        }
        let m = MAU.captures(s)?.name("SO")?;
        (m.as_str() == s).then(|| xac_nhan("SO", s, "")).flatten()
    }

    /// Gom giới hạn trước khi cấp số, không phụ thuộc thứ tự công cụ và lịch sử.
    pub(super) fn ghi_gioi_han(&mut self, v: &Value, khuon: &Value, duong: &Duong) {
        match v {
            Value::Number(n) => {
                let k = khoa_so(n);
                let ten = duong.phan.last().and_then(|p| p.strip_prefix('.')).unwrap_or("");
                if self.loai_so(ten, &k).is_some() {
                    self.duong_so.entry(k.clone()).or_default().insert((duong.clone(), n.is_f64()));
                    let gh = self.gioi_han.entry(k).or_default();
                    gh.nguyen |= !n.is_f64();
                    gh.gop(khuon);
                }
            }
            Value::Object(o) => {
                for (k, x) in o {
                    let con = khuon["properties"].get(k).unwrap_or(&khuon["additionalProperties"]);
                    self.ghi_gioi_han(x, con, &duong.con(k));
                }
            }
            Value::Array(a) => {
                let con = |i| khuon["prefixItems"].get(i).or_else(|| khuon["items"].get(i)).unwrap_or(&khuon["items"]);
                let mut i = 0;
                while i < a.len() {
                    if let Some(cap) = a.get(i..i + 2).and_then(|a| self.cap_toa_do(a)) {
                        self.duong_cap.entry(cap).or_default().insert(duong.muc(Some(i)));
                        let gh = self.gioi_han_cap.entry(cap).or_default();
                        for (j, g) in gh.iter_mut().enumerate() {
                            let muc = con(i + j);
                            g.gop(muc);
                            for phan in muc["allOf"].as_array().into_iter().flatten() {
                                g.gop(phan);
                            }
                        }
                        i += 2;
                    } else {
                        self.ghi_gioi_han(&a[i], con(i), &duong.muc(Some(i)));
                        i += 1;
                    }
                }
            }
            _ => {}
        }
        for con in khuon["allOf"].as_array().into_iter().flatten() {
            self.ghi_gioi_han(v, con, duong);
        }
    }

    pub fn che(&mut self, s: &str) -> String {
        self.che_theo(s, true, true)
    }

    /// Giá trị đã giải mã JSON: dạng thoát vẫn che nhưng cấp nhãn riêng cho đúng chuỗi ấy, không quy về giá trị gốc.
    pub(super) fn che_giai_ma(&mut self, s: &str) -> String {
        self.che_theo(s, false, true)
    }

    fn che_theo(&mut self, s: &str, tho_json: bool, che_thoat: bool) -> String {
        self.ghi_nhan_san(s);
        let mut ra = s.to_string();
        for (r, thoat, _) in self.rieng.clone() {
            if thoat && !che_thoat {
                continue;
            }
            ra = thay(&r, &ra, |c, _| {
                let khop = c.get(0)?.as_str();
                if thoat && tho_json {
                    // Giữ nguyên hoa thường của chữ khớp, chỉ bỏ một lớp thoát JSON.
                    let goc = serde_json::from_str::<String>(&format!("\"{khop}\"")).ok()?;
                    Some(self.nhan("RIENG", &goc))
                } else {
                    Some(self.nhan("RIENG", khop))
                }
            }, 0);
        }
        thay(
            &MAU,
            &ra.clone(),
            |c, truoc_khop| {
                let (loai, m) = LOAI.iter().chain(&["SO"]).find_map(|l| Some((*l, c.name(l)?)))?;
                let ca = c.get(0)?;
                let truoc = &ca.as_str()[..m.start() - ca.start()];
                // Xét cả chữ trước chỗ khớp («mã pin», «password pin») chứ không chỉ phần trong mẫu.
                let day_du = format!("{truoc_khop}{truoc}");
                let loai = xac_nhan(loai, m.as_str(), &day_du)?;
                let that = m.as_str();
                Some(format!("{truoc}{}", self.nhan(loai, that)))
            },
            1,
        )
    }

    /// Dò trên chữ nguyên văn, nhưng chép phần không khớp từ mẫu gốc.
    fn che_chu_mau(&mut self, goc: &str, chu: &str, moc: &[usize]) -> String {
        let da = self.che_theo(chu, false, false);
        let mut ra = String::new();
        let (mut i, mut j) = (0, 0);
        for c in NHAN.captures_iter(&da) {
            let Some(m) = c.get(0) else { continue };
            let Some(that) = self.that.get(&c[1]) else { continue };
            let dau = i + m.start() - j;
            let cuoi = dau + that.len();
            if chu.get(dau..cuoi) != Some(that.as_str()) {
                continue;
            }
            ra.push_str(&goc[moc[i]..moc[dau]]);
            ra.push_str(&regex::escape(m.as_str()));
            i = cuoi;
            j = m.end();
        }
        ra.push_str(&goc[moc[i]..]);
        ra
    }

    /// Chỉ bỏ dấu thoát của ký tự nguyên văn, không giải thoát toán tử như `\d`.
    pub(super) fn che_mau(&mut self, s: &str) -> String {
        let mut ra = String::new();
        let mut chu = String::new();
        let mut moc = vec![0];
        let mut dau = 0;
        let mut ds = s.char_indices().peekable();
        while let Some((i, mut ch)) = ds.next() {
            if ch == '\\' && ds.peek().is_some_and(|(_, c)| c.is_ascii_punctuation()) {
                if let Some((_, sau)) = ds.next() {
                    ch = sau;
                }
            } else if "\\^$*+?()[]{}|".contains(ch) {
                ra.push_str(&self.che_chu_mau(&s[dau..i], &chu, &moc));
                let mut het = i + ch.len_utf8();
                if ch == '\\' && let Some((j, sau)) = ds.next() {
                    het = j + sau.len_utf8();
                }
                ra.push_str(&s[i..het]);
                dau = het;
                chu.clear();
                moc.truncate(1);
                continue;
            }
            chu.push(ch);
            let het = ds.peek().map_or(s.len(), |(j, _)| *j);
            moc.resize(chu.len(), i - dau);
            moc.push(het - dau);
        }
        ra.push_str(&self.che_chu_mau(&s[dau..], &chu, &moc));
        ra
    }

    /// Nhận trước khi đọc JSON để không mất số 0 cuối phần thập phân.
    fn nhan_toa_do(s: &str) -> Vec<[f64; 2]> {
        VI_TRI.find_iter(s).filter_map(|m| {
            let (x, y) = m.as_str().split_once(',')?;
            let cap: [f64; 2] = [serde_json::from_str(x.trim()).ok()?, serde_json::from_str(y.trim()).ok()?];
            // Vĩ độ trước hoặc kinh độ trước (GeoJSON), miễn một số trong miền ±90 và số kia trong miền ±180.
            ((cap[0].abs() <= 90.0 && cap[1].abs() <= 180.0) || (cap[0].abs() <= 180.0 && cap[1].abs() <= 90.0)).then_some(cap)
        }).collect()
    }

    pub(super) fn ghi_toa_do(&mut self, s: &str) {
        self.cap_san.extend(Self::nhan_toa_do(s).into_iter().map(|cap| cap.map(f64::to_bits)));
    }

    pub(super) fn che_chuoi_doi_so(&mut self, s: &str) -> String {
        let Ok(mut v) = serde_json::from_str::<Value>(s) else {
            return self.che(s);
        };
        self.ghi_toa_do(s);
        self.che_doi_so(&mut v, "");
        v.to_string()
    }

    /// Che mọi cặp toạ độ liền nhau trong mảng, kể cả khi còn độ cao hay số khác theo sau; phần tử còn lại đưa cho `con`.
    pub(super) fn che_mang(&mut self, a: &mut [Value], mut con: impl FnMut(&mut Self, &mut Value)) {
        let mut i = 0;
        while i < a.len() {
            if a.get_mut(i..i + 2).is_some_and(|cap| self.che_cap_toa_do(cap)) {
                i += 2;
            } else {
                con(self, &mut a[i]);
                i += 1;
            }
        }
    }

    fn cap_toa_do(&self, a: &[Value]) -> Option<[u64; 2]> {
        let [Value::Number(x), Value::Number(y)] = a else { return None };
        let (x, y) = (x.as_f64()?, y.as_f64()?);
        let cap = [x.to_bits(), y.to_bits()];
        (self.cap_san.contains(&cap) || Self::nhan_toa_do(&format!("{x},{y}")).contains(&[x, y])).then_some(cap)
    }

    fn che_cap_toa_do(&mut self, a: &mut [Value]) -> bool {
        let Some(cap) = self.cap_toa_do(a) else { return false };
        let [x, y] = cap.map(f64::from_bits);
        let khoa = match self.toa_do.iter().find(|(_, goc)| {
            goc[0].as_f64() == Some(x) && goc[1].as_f64() == Some(y)
        }) {
            Some((k, _)) => *k,
            None => {
                let mut gh = self.gioi_han_cap.get(&cap).cloned().unwrap_or_default();
                let mut k = [0.0; 2];
                // Kinh độ trước khi số đầu vượt miền vĩ độ; còn lại giữ thứ tự vĩ độ trước như cũ.
                let mien = if x.abs() > 90.0 { [180.0, 90.0] } else { [90.0, 180.0] };
                for (i, bien) in mien.into_iter().enumerate() {
                    gh[i].duoi = gh[i].duoi.max(-bien);
                    gh[i].tren = gh[i].tren.min(bien);
                    let trong = |n: &serde_json::Number| {
                        let s = khoa_so(n);
                        !self.so_san.contains(&s) && !self.so_khai.contains(&s)
                            && n.as_f64() != a[i].as_f64()
                            && (i == 0 || !self.toa_do.iter().any(|(cu, _)| cu[0] == k[0] && Some(cu[1]) == n.as_f64()))
                    };
                    let da_co = self.so_san.len() + self.so_khai.len() + self.toa_do.len() + 1;
                    let Some(so) = gh[i].cap(trong, da_co).and_then(|n| n.as_f64()) else {
                        self.thieu_so = true;
                        return true;
                    };
                    k[i] = so;
                }
                self.nhan("VI_TRI", &format!("{x}, {y}"));
                self.toa_do.push((k, [a[0].clone(), a[1].clone()]));
                k
            }
        };
        a[0] = json!(khoa[0]);
        a[1] = json!(khoa[1]);
        true
    }

    /// Dữ liệu đã đọc thành JSON, như ví dụ trong khuôn công cụ.
    pub(super) fn che_doi_so(&mut self, v: &mut Value, khoa: &str) {
        if !self.da_gom {
            self.ghi_gioi_han(v, &Value::Null, &Duong::default());
            self.ghi_gioi_han(v, &Value::Null, &Duong::ham(""));
        }
        self.che_du_lieu(v, khoa);
    }

    /// Che cả khoá và giá trị; số riêng dùng nhãn riêng để điền lại đúng kiểu.
    fn che_du_lieu(&mut self, v: &mut Value, khoa: &str) {
        match v {
            Value::Number(n) => {
                let s = khoa_so(n);
                let Some(loai) = self.loai_so(khoa, &s) else { return };
                let cu = self.so_rieng.iter().find_map(|(k, goc)| {
                    let Value::Number(x) = goc else { return None };
                    (khoa_so(x) == s).then(|| k.parse::<serde_json::Number>().ok()).flatten()
                });
                let so = if let Some(so) = cu {
                    so
                } else {
                    let mut gh = self.gioi_han.get(&s).cloned().unwrap_or_default();
                    gh.nguyen |= !n.is_f64();
                    let con_trong = |x: &serde_json::Number| {
                        let k = khoa_so(x);
                        !self.so_san.contains(&k) && !self.so_khai.contains(&k) && !self.so_rieng.contains_key(&k)
                    };
                    let Some(so) = gh.cap(con_trong, self.so_san.len() + self.so_khai.len() + self.so_rieng.len()) else {
                        self.thieu_so = true;
                        return;
                    };
                    self.nhan(loai, &s);
                    self.so_rieng.insert(khoa_so(&so), Value::Number(n.clone()));
                    so
                };
                *n = so;
            }
            Value::String(s) => {
                if let Some(dai) = mat_khau_theo_ten(khoa, s) {
                    let nhan = self.nhan("MAT_KHAU", &s[..dai]);
                    s.replace_range(..dai, &nhan);
                }
                *s = self.che_giai_ma(s);
            }
            Value::Array(a) => self.che_mang(a, |b, x| b.che_du_lieu(x, "")),
            Value::Object(o) => {
                for (k, mut x) in std::mem::take(o) {
                    let moi = self.che_giai_ma(&k);
                    self.che_du_lieu(&mut x, &k);
                    o.insert(moi, x);
                }
            }
            _ => {}
        }
    }

    /// Điền giá trị thật vào chỗ nhãn. `trong_json`: chuỗi đích là JSON viết trong chuỗi (đối số công cụ) nên giá trị phải thoát ký tự.
    fn dien(&self, s: &str, trong_json: bool) -> String {
        NHAN.replace_all(s, |c: &Captures<'_>| match self.that.get(&c[1]) {
            Some(v) if trong_json => {
                let s = json!(v).to_string();
                s[1..s.len() - 1].to_string()
            }
            Some(v) => v.clone(),
            None => c[0].to_string(),
        })
        .into_owned()
    }

    /// Cặp số này có phải cặp trung tính đã cấp cho một toạ độ không.
    fn goc_toa_do(&self, a: &[Value], duong: &Duong) -> Option<[Value; 2]> {
        let [Value::Number(x), Value::Number(y)] = a else { return None };
        let khoa = [x.as_f64()?, y.as_f64()?];
        let (_, goc) = self.toa_do.iter().find(|(k, _)| *k == khoa)?;
        let cap = [goc[0].as_f64()?.to_bits(), goc[1].as_f64()?.to_bits()];
        self.duong_cap.get(&cap)?.iter().any(|d| d.khop(duong)).then(|| goc.clone())
    }

    /// Điền lại mọi cặp trung tính liền nhau, ngược với [`Self::che_mang`].
    fn dien_mang(&self, a: &mut [Value], duong: &Duong) {
        let mut i = 0;
        while i < a.len() {
            let muc = duong.muc(Some(i));
            if let Some(goc) = a.get(i..i + 2).and_then(|cap| self.goc_toa_do(cap, &muc)) {
                a[i..i + 2].clone_from_slice(&goc);
                i += 2;
            } else {
                self.dien_du_lieu(&mut a[i], &muc);
                i += 1;
            }
        }
    }

    fn co_so_da_che(&self) -> bool {
        !self.toa_do.is_empty() || !self.so_rieng.is_empty()
    }

    /// Điền cả khoá và giá trị trong đối số đã đọc thành JSON.
    fn dien_du_lieu(&self, v: &mut Value, duong: &Duong) {
        match v {
            Value::Number(n) => {
                if let Some(Value::Number(goc)) = self.so_rieng.get(&khoa_so(n))
                    && let Some((_, thap_phan)) = self.duong_so.get(&khoa_so(goc))
                        .and_then(|ds| ds.iter().filter(|(d, _)| d.khop(duong))
                            .min_by_key(|(d, _)| d.phan.iter().filter(|p| *p == "*").count()))
                {
                    let mut goc = goc.clone();
                    if *thap_phan != goc.is_f64() {
                        // Cùng mã riêng ở trường nguyên và trường thập phân: trả đúng kiểu của trường này.
                        let s = khoa_so(&goc);
                        let s = if *thap_phan { format!("{s}.0") } else { s };
                        if let Ok(moi) = s.parse() {
                            goc = moi;
                        }
                    }
                    *n = goc;
                }
            }
            Value::String(s) => *s = self.dien(s, false),
            Value::Array(a) => self.dien_mang(a, duong),
            Value::Object(o) => {
                for (k, mut x) in std::mem::take(o) {
                    let ten = self.dien(&k, false);
                    self.dien_du_lieu(&mut x, &duong.con(&ten));
                    o.insert(ten, x);
                }
            }
            _ => {}
        }
    }

    /// Số đã che cần đọc cả JSON để điền lại đúng kiểu.
    fn dien_chuoi(&self, s: &str, trong_json: bool, duong: &Duong) -> String {
        if trong_json && self.co_so_da_che()
            && let Ok(mut v) = serde_json::from_str::<Value>(s)
        {
            self.dien_du_lieu(&mut v, duong);
            return v.to_string();
        }
        self.dien(s, trong_json)
    }

    /// Điền lại mọi chuỗi trong một câu trả lời trọn. Chuỗi nào tự nó là JSON (đối số công cụ, câu trả lời khi khách xin
    /// `response_format`) thì giá trị điền vào phải thoát ký tự, không thì dấu nháy hay xuống dòng trong giá trị làm hỏng JSON.
    pub fn dien_gia_tri(&self, v: &mut Value) {
        if self.co_so_da_che() && !self.da_gom && !v.is_string() && v.get("choices").is_none() && v.get("arguments").is_none() {
            self.dien_du_lieu(v, &Duong::default());
            return;
        }
        match v {
            Value::String(s) => *s = self.dien_chuoi(s, la_json_trong_chuoi(s), &Duong::default()),
            Value::Array(a) => a.iter_mut().for_each(|x| self.dien_gia_tri(x)),
            Value::Object(o) => {
                let ham = Duong::ham(o.get("name").and_then(Value::as_str).unwrap_or(""));
                for (k, mut x) in std::mem::take(o) {
                    match &mut x {
                        // Đối số công cụ luôn là JSON viết trong chuỗi, kể cả khi mô hình viết hỏng.
                        Value::String(s) if k == "arguments" => *s = self.dien_chuoi(s, true, &ham),
                        Value::String(s) if k == "content" => {
                            *s = self.dien_chuoi(s, self.noi_dung_json || la_json_trong_chuoi(s), &Duong::default());
                        }
                        _ if k == "arguments" => self.dien_du_lieu(&mut x, &ham),
                        _ => self.dien_gia_tri(&mut x),
                    }
                    o.insert(self.dien(&k, false), x);
                }
            }
            _ => {}
        }
    }
}

/// Tên trường có thể là dấu nhận biết mật khẩu: trả số byte đầu của giá trị là mật khẩu.
fn mat_khau_theo_ten(khoa: &str, s: &str) -> Option<usize> {
    let dau = format!("{khoa}: \"");
    let ca = format!("{dau}{s}\"");
    let m = MAU.captures(&ca)?.name("MAT_KHAU")?;
    (m.start() == dau.len() && xac_nhan("MAT_KHAU", m.as_str(), khoa).is_some()).then(|| m.as_str().len())
}

/// Chuỗi là JSON (đối tượng hoặc mảng) khi còn nhãn: nhãn chỉ nằm trong chuỗi JSON nên parse được trước khi điền.
fn la_json_trong_chuoi(s: &str) -> bool {
    s.trim_start().starts_with(['{', '[']) && serde_json::from_str::<Value>(s).is_ok_and(|v| v.is_object() || v.is_array())
}

/// Xoá hẳn khoá, mật khẩu, số thẻ, số căn cước khỏi chữ sắp cất lâu dài. Email, số điện thoại để nguyên: người ta hay nhờ nhớ hộ.
pub(crate) fn an_bi_mat(s: &str) -> String {
    let che = |c: &Captures<'_>, truoc_khop: &str| {
        let (loai, m) = LOAI.iter().chain(&["SO"]).find_map(|l| Some((*l, c.name(l)?)))?;
        let ca = c.get(0)?;
        let truoc = &ca.as_str()[..m.start() - ca.start()];
        let day_du = format!("{truoc_khop}{truoc}");
        matches!(xac_nhan(loai, m.as_str(), &day_du)?, "KHOA_RIENG" | "MAT_KHAU" | "THE" | "CCCD" | "KHOA").then_some(())?;
        Some(format!("{truoc}[đã ẩn]"))
    };
    thay(&MAU, s, che, 1)
}

/// Như `replace_all`, nhưng `f` trả `None` thì giữ nguyên; `bien` = 1 thì chỗ khớp phải đứng riêng (không dính chữ hay số hai bên).
fn thay(r: &Regex, s: &str, mut f: impl FnMut(&Captures<'_>, &str) -> Option<String>, bien: usize) -> String {
    let mut ra = String::with_capacity(s.len());
    let mut i = 0;
    // Ngữ cảnh chỉ cần vài chữ liền trước, không chép cả đoạn đầu cho từng chỗ khớp.
    let dau_gan = |m: usize| (m.saturating_sub(64)..=m).find(|&d| s.is_char_boundary(d)).unwrap_or(m);
    for c in r.captures_iter(s) {
        let Some(m) = c.get(0) else { continue };
        let dinh = |x: Option<char>| x.is_some_and(char::is_alphanumeric);
        // Chữ nằm trong một chuỗi JSON («…\n0912…»): chữ cái ngay trước là nửa sau của dấu xuống dòng, không phải chữ dính vào.
        let mut truoc = s[..m.start()].chars().rev();
        let dinh_truoc = dinh(truoc.next()) && !(truoc.next() == Some('\\') && s[..m.start()].ends_with(['n', 'r', 't', 'f', 'b']));
        let dung_rieng = !dinh_truoc && !dinh(s[m.end()..].chars().next());
        if (bien == 0 || dung_rieng) && let Some(moi) = f(&c, &s[dau_gan(m.start())..m.start()]) {
            ra.push_str(&s[i..m.start()]);
            ra.push_str(&moi);
            i = m.end();
        }
    }
    ra.push_str(&s[i..]);
    ra
}

/// Điền lại câu trả lời đang chảy. Nhãn hay bị cắt giữa hai khúc nên phần đuôi còn dở được giữ tới khúc sau.
pub struct DienLuong {
    bang: Bang,
    /// (lựa chọn, đường tới chuỗi) → đuôi đang giữ.
    giu: BTreeMap<(u64, String), String>,
    /// Tên công cụ có thể đến trước đối số nhiều khúc.
    ten_ham: BTreeMap<(u64, String), String>,
    /// Dòng SSE chưa đủ byte, có thể bị cắt giữa một ký tự.
    do_dang: Vec<u8>,
    /// Khúc gần nhất, làm khuôn cho khúc xả đuôi.
    khuon: Value,
    /// Khách xin `response_format`: nội dung câu trả lời là JSON nên giá trị điền vào phải thoát ký tự như đối số công cụ.
    noi_dung_json: bool,
}

impl DienLuong {
    pub fn moi(bang: Bang) -> Self {
        Self::moi_json(bang, false)
    }

    pub fn moi_json(bang: Bang, noi_dung_json: bool) -> Self {
        Self { bang, giu: BTreeMap::new(), ten_ham: BTreeMap::new(), do_dang: Vec::new(), khuon: Value::Null, noi_dung_json }
    }

    /// Chuỗi là JSON mà có số đã che thì phải đủ cả chuỗi mới điền lại đúng số.
    fn giu_tron(&self, duong: &str) -> bool {
        self.bang.co_so_da_che() && (duong.ends_with("/arguments") || (self.noi_dung_json && duong.ends_with("/content")))
    }

    fn mot_chuoi(&mut self, khoa: (u64, String), s: &mut String, het: bool) {
        if self.giu_tron(&khoa.1) {
            self.giu.entry(khoa).or_default().push_str(s);
            s.clear();
            return;
        }
        let du = self.giu.remove(&khoa).unwrap_or_default() + s;
        let cat = if het { du.len() } else { DO_DANG.find(&du).map_or(du.len(), |m| m.start()) };
        let trong_json = khoa.1.ends_with("arguments") || (self.noi_dung_json && khoa.1.ends_with("/content"));
        *s = self.bang.dien(&du[..cat], trong_json);
        if cat < du.len() {
            self.giu.insert(khoa, du[cat..].to_string());
        }
    }

    fn di(&mut self, chon: u64, duong: &str, v: &mut Value) {
        match v {
            Value::String(s) if self.bang.co_so_da_che() && (duong.ends_with("/function/name") || duong == "/function_call/name") => {
                if let Some(goc) = duong.strip_suffix("/name") {
                    self.ten_ham.entry((chon, format!("{goc}/arguments"))).or_default().push_str(s);
                }
            }
            Value::String(s) if !matches!(duong.rsplit('/').next(), Some("role" | "id" | "type" | "name")) => self.mot_chuoi((chon, duong.into()), s, false),
            Value::Array(a) => {
                for (i, x) in a.iter_mut().enumerate() {
                    // Nhiều lời gọi công cụ chảy xen kẽ, phân biệt bằng `index`.
                    let so = x["index"].as_u64().unwrap_or(i as u64);
                    self.di(chon, &format!("{duong}/{so}"), x);
                }
            }
            Value::Object(o) => o.iter_mut().for_each(|(k, x)| self.di(chon, &format!("{duong}/{k}"), x)),
            _ => {}
        }
    }

    /// Điền đối số giữ trọn; đuôi nhãn còn dở thì trả nguyên văn.
    fn xa(&mut self, het: Option<&BTreeSet<u64>>) -> String {
        let mut ra = String::new();
        for ((chon, duong), du) in std::mem::take(&mut self.giu) {
            if het.is_some_and(|ds| !ds.contains(&chon)) {
                self.giu.insert((chon, duong), du);
                continue;
            }
            let mut v = Value::String(if self.giu_tron(&duong) {
                let goc = if duong.ends_with("/arguments") {
                    let ten = self.ten_ham.remove(&(chon, duong.clone())).unwrap_or_default();
                    Duong::ham(&ten)
                } else {
                    Duong::default()
                };
                self.bang.dien_chuoi(&du, true, &goc)
            } else {
                du
            });
            let phan: Vec<&str> = duong.split('/').filter(|p| !p.is_empty()).collect();
            for p in phan.iter().rev() {
                v = match p.parse::<u64>() {
                    Ok(i) => {
                        if let Some(o) = v.as_object_mut() {
                            o.insert("index".into(), json!(i));
                        }
                        json!([v])
                    }
                    Err(_) => json!({*p: v}),
                };
            }
            let mut k = self.khuon.clone();
            k["choices"] = json!([{"index": chon, "delta": v, "finish_reason": null}]);
            ra.push_str(&format!("data: {k}\n\n"));
        }
        ra
    }

    /// Chỉ giải mã khi đã nhận đủ dòng SSE.
    pub fn khuc(&mut self, b: &[u8]) -> Vec<u8> {
        let Some(i) = b.iter().rposition(|c| matches!(c, b'\r' | b'\n')) else {
            self.do_dang.extend_from_slice(b);
            return Vec::new();
        };
        let mut vao = std::mem::take(&mut self.do_dang);
        vao.extend_from_slice(&b[..=i]);
        self.do_dang.extend_from_slice(&b[i + 1..]);
        self.dien_dong(&vao)
    }

    /// Điền phần đang giữ vào chính khúc kết thúc, để `id`/tên lời gọi không tới sau đối số.
    fn xa_vao(&mut self, v: &mut Value, het: &BTreeSet<u64>) {
        for ((chon, duong), du) in std::mem::take(&mut self.giu) {
            if !het.contains(&chon) {
                self.giu.insert((chon, duong), du);
                continue;
            }
            let chu = if self.giu_tron(&duong) {
                let goc = if duong.ends_with("/arguments") {
                    let ten = self.ten_ham.remove(&(chon, duong.clone())).unwrap_or_default();
                    Duong::ham(&ten)
                } else {
                    Duong::default()
                };
                self.bang.dien_chuoi(&du, true, &goc)
            } else {
                du
            };
            let Some(c) = v.get_mut("choices").and_then(Value::as_array_mut)
                .and_then(|ds| ds.iter_mut().find(|c| c["index"].as_u64().unwrap_or(0) == chon))
            else { continue };
            if !c["delta"].is_object() {
                c["delta"] = json!({});
            }
            let mut cur = &mut c["delta"];
            let phan: Vec<&str> = duong.split('/').filter(|p| !p.is_empty()).collect();
            for p in &phan[..phan.len().saturating_sub(1)] {
                cur = match p.parse::<u64>() {
                    Ok(i) => {
                        if !cur.is_array() {
                            *cur = json!([]);
                        }
                        // Khúc cuối có thể thiếu `index`: phần tử ở đúng vị trí ấy là lời gọi này, đừng tách đối số sang phần tử mới.
                        let vi = cur.as_array()
                            .and_then(|a| {
                                a.iter().position(|x| x["index"].as_u64() == Some(i))
                                    .or_else(|| a.get(i as usize).filter(|x| (**x)["index"].as_u64().is_none()).map(|_| i as usize))
                            })
                            .unwrap_or_else(|| {
                                if let Some(a) = cur.as_array_mut() {
                                    a.push(json!({"index": i}));
                                }
                                cur.as_array().map_or(0, |a| a.len() - 1)
                            });
                        &mut cur[vi]
                    }
                    Err(_) => {
                        if !cur.is_object() {
                            *cur = json!({});
                        }
                        &mut cur[*p]
                    }
                };
            }
            if let Some(p) = phan.last() {
                match p.parse::<u64>() {
                    Ok(i) => {
                        if !cur.is_array() {
                            *cur = json!([]);
                        }
                        if let Some(a) = cur.as_array_mut() && a.len() <= i as usize {
                            a.resize(i as usize + 1, Value::Null);
                        }
                        match &mut cur[i as usize] {
                            Value::String(s) => s.push_str(&chu),
                            o => *o = Value::String(chu),
                        }
                    }
                    Err(_) => {
                        if !cur.is_object() {
                            *cur = json!({});
                        }
                        match &mut cur[*p] {
                            Value::String(s) => s.push_str(&chu),
                            o => *o = Value::String(chu),
                        }
                    }
                }
            }
        }
    }

    fn dien_dong(&mut self, b: &[u8]) -> Vec<u8> {
        let mut ra = String::new();
        for dong in String::from_utf8_lossy(b).split_inclusive(['\r', '\n']) {
            let Some(than) = dong.strip_prefix("data:").map(str::trim) else {
                ra.push_str(dong);
                continue;
            };
            let Ok(mut v) = serde_json::from_str::<Value>(than) else {
                ra.push_str(&self.xa(None));
                ra.push_str(dong);
                continue;
            };
            let mut het = BTreeSet::new();
            for c in v.get_mut("choices").and_then(Value::as_array_mut).into_iter().flatten() {
                let i = c["index"].as_u64().unwrap_or(0);
                if !c["finish_reason"].is_null() {
                    het.insert(i);
                }
                if let Some(d) = c.get_mut("delta") {
                    self.di(i, "", d);
                }
            }
            if v["choices"].is_array() {
                self.khuon = v.clone();
                if let Some(o) = self.khuon.as_object_mut() {
                    o.remove("usage");
                }
            }
            if v.get("error").is_some() {
                ra.push_str(&self.xa(None));
            } else if !het.is_empty() {
                self.xa_vao(&mut v, &het);
            }
            ra.push_str(&format!("data: {v}"));
            ra.push(if dong.ends_with('\r') { '\r' } else { '\n' });
        }
        ra.into_bytes()
    }

    /// Nguồn đóng luồng mà không báo hết.
    pub fn ket(&mut self) -> Vec<u8> {
        let du = std::mem::take(&mut self.do_dang);
        let mut ra = self.dien_dong(&du);
        ra.extend_from_slice(self.xa(None).as_bytes());
        ra
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn che(s: &str) -> (Bang, String) {
        let mut b = Bang::moi(&["Ngõ Cây Đa".into(), "bé Bông".into()]);
        let ra = b.che(s);
        (b, ra)
    }

    #[test]
    fn an_bi_mat_giu_so_dien_thoai() {
        let r = an_bi_mat("mật khẩu wifi: Abc@12345, thợ nước 0901234567, thẻ 4111 1111 1111 1111");
        assert!(!r.contains("Abc@12345") && !r.contains("4111") && r.contains("0901234567") && r.contains("mật khẩu wifi: [đã ẩn]"), "{r}");
    }

    #[test]
    fn hoi_ve_mat_khau_thi_khong_che() {
        for cau in ["mật khẩu wifi nhà em là gì", "quên mật khẩu wifi rồi", "đổi mật khẩu xong là được", "mật khẩu đăng nhập trang này là: https://vi-du.vn/dang-nhap", "password hint: abcd", "mật khẩu wifi phòng khách là đâu"] {
            assert_eq!(che(cau).1, cau);
        }
        assert_eq!(che("mật khẩu wifi nhà em là Conmeo@123 nhé").1, "mật khẩu wifi nhà em là [[MAT_KHAU_1]] nhé");
    }

    #[test]
    fn nhan_co_san_trong_cau_hoi_khong_bi_cap_trung() {
        let vao = "chữ [[IP_1]] trong mã là sai, máy thật là 10.0.0.1 và 10.0.0.2, nghe ở 127.0.0.1:80";
        let (b, da) = che(vao);
        assert_eq!(da, "chữ [[IP_1]] trong mã là sai, máy thật là [[IP_2]] và [[IP_3]], nghe ở 127.0.0.1:80");
        assert_eq!(b.dien(&da, false), vao);
        assert_eq!(b.dem(), json!({"IP": 2}));
    }

    #[test]
    fn dem_moi_cho_che_ke_ca_gia_tri_lap_lai() {
        let (b, da) = che("a@example.com a@example.com b@example.com a@example.com");
        assert_eq!(da, "[[EMAIL_1]] [[EMAIL_1]] [[EMAIL_2]] [[EMAIL_1]]");
        assert_eq!(b.dem(), json!({"EMAIL": 4}));
    }

    #[test]
    fn che_dung_thu_va_dien_lai_nguyen_van() {
        for (vao, ra) in [
            ("gọi 0912 345 678 hoặc +84912345678", "gọi [[SDT_1]] hoặc [[SDT_2]]"),
            ("thư tới an.binh@example.com, rồi An.binh@example.com, rồi an.binh@example.com", "thư tới [[EMAIL_1]], rồi [[EMAIL_2]], rồi [[EMAIL_1]]"),
            ("router 192.168.1.1 MAC aa:bb:cc:dd:ee:ff", "router [[IP_1]] MAC [[MAC_1]]"),
            ("thẻ 4111 1111 1111 1111, căn cước 001099012345", "thẻ [[THE_1]], căn cước [[CCCD_1]]"),
            ("nhà ở 21.028511, 105.804817", "nhà ở [[VI_TRI_1]]"),
            ("mật khẩu là Conmeo@123 nhé", "mật khẩu là [[MAT_KHAU_1]] nhé"),
            ("khoá sk-Abc123Def456Ghi789Jkl012", "khoá [[KHOA_1]]"),
            ("đón BÉ BÔNG ở ngõ cây đa", "đón [[RIENG_2]] ở [[RIENG_1]]"),
        ] {
            let (b, da) = che(vao);
            assert_eq!(da, ra);
            assert_eq!(b.dien(&da, false), vao);
        }
    }

    #[test]
    fn chu_trong_chuoi_json_van_duoc_che() {
        let goi = serde_json::json!({"content": "gọi thợ\n0912345678\n0987654321\tnhé"}).to_string();
        let (_, da) = che(&goi);
        assert!(!da.contains("0912345678") && !da.contains("0987654321"), "{da}");
        assert_eq!(che("ban0912345678").1, "ban0912345678", "dính chữ thật thì vẫn như cũ");
    }

    #[test]
    fn khong_dung_vao_chu_thuong_va_ma_nguon() {
        for s in [
            "password: string, pin = null",
            "getUserByIdFromDatabaseV2 trả về 200000000000",
            "bản 1.2.3.4 ngày 2026-12-23 12:30:45, giá 1.250.000.000 đồng",
            "commit 3f2a9c1be0d4a7f6581290aabbccddeeff001122",
            "8.8.8.8 và 172.67.1.1, https://example.com/a/b",
            "số đơn 1234567890123456, dãy 000000000000",
            "ma trận [[1,2],[3,4]]",
            "anh Bông và cây đa",
        ] {
            assert_eq!(che(s).1, s);
        }
    }

    fn chu(b: &[u8], duong: &str) -> String {
        String::from_utf8_lossy(b)
            .lines()
            .filter_map(|d| serde_json::from_str::<Value>(d.strip_prefix("data: ")?).ok())
            .filter_map(|v| v.pointer(duong).and_then(Value::as_str).map(str::to_string))
            .collect()
    }

    #[test]
    fn nhan_bi_cat_o_moi_cho_van_dien_dung() {
        let (b, da) = che("a@example.com");
        assert_eq!(da, "[[EMAIL_1]]");
        let cau = "Gửi [[EMAIL_1]] nhé, bảng [[1,2],[3]] và [[KHAC_9]] [";
        let ds: Vec<char> = cau.chars().collect();
        for n in 1..=ds.len() {
            let mut l = DienLuong::moi(b.clone());
            let mut ra = Vec::new();
            for k in ds.chunks(n) {
                let v = json!({"id": "x", "choices": [{"index": 0, "delta": {"content": k.iter().collect::<String>()}, "finish_reason": null}]});
                ra.extend(l.khuc(format!("data: {v}\n\n").as_bytes()));
            }
            let v = json!({"id": "x", "choices": [{"index": 0, "delta": {}, "finish_reason": "stop"}]});
            ra.extend(l.khuc(format!("data: {v}\n\ndata: [DONE]\n\n").as_bytes()));
            ra.extend(l.ket());
            assert_eq!(chu(&ra, "/choices/0/delta/content"), "Gửi a@example.com nhé, bảng [[1,2],[3]] và [[KHAC_9]] [", "cắt mỗi {n} ký tự");
            assert!(ra.ends_with(b"data: [DONE]\n\n"));
        }
    }

    #[test]
    fn het_mot_lua_chon_khong_xa_nhan_cua_lua_chon_khac() {
        let mut b = Bang::moi(&["cụm giả".into()]);
        assert_eq!(b.che("cụm giả"), "[[RIENG_1]]");
        let mut l = DienLuong::moi(b);
        let mut ra = Vec::new();
        for v in [
            json!({"choices": [{"index": 1, "delta": {"content": "[[RIE"}}]}),
            json!({"choices": [{"index": 0, "delta": {}, "finish_reason": "stop"}]}),
            json!({"choices": [{"index": 1, "delta": {"content": "NG_1]]"}}]}),
        ] {
            ra.extend(l.khuc(format!("data: {v}\n\n").as_bytes()));
        }
        ra.extend(l.khuc(b"data: [DONE]\n\n"));
        assert_eq!(chu(&ra, "/choices/0/delta/content"), "cụm giả");
    }

    #[test]
    fn ghep_nhan_theo_chi_so_khi_hai_lua_chon_doi_cho() {
        let mut b = Bang::moi(&["cụm giả".into()]);
        let nhan = b.che("cụm giả");
        let mut l = DienLuong::moi(b);
        let mut ra = Vec::new();
        for v in [
            json!({"choices": [
                {"index": 1, "delta": {"content": &nhan[..5]}},
                {"index": 0, "delta": {"content": "khác ["}}
            ]}),
            json!({"choices": [{"index": 0, "delta": {}, "finish_reason": "stop"}]}),
            json!({"choices": [{"index": 1, "delta": {"content": &nhan[5..]}}]}),
        ] {
            ra.extend(l.khuc(format!("data: {v}\n\n").as_bytes()));
        }
        ra.extend(l.khuc(b"data: [DONE]\n\n"));
        let mut gop = BTreeMap::<u64, String>::new();
        for dong in std::str::from_utf8(&ra).expect("UTF-8").lines() {
            let Some(than) = dong.strip_prefix("data: ").filter(|s| *s != "[DONE]") else { continue };
            let v: Value = serde_json::from_str(than).expect("sự kiện");
            for c in v["choices"].as_array().expect("lựa chọn") {
                let i = c["index"].as_u64().expect("chỉ số");
                if let Some(s) = c["delta"]["content"].as_str() {
                    *gop.entry(i).or_default() += s;
                }
            }
        }
        assert_eq!(gop[&0], "khác [");
        assert_eq!(gop[&1], "cụm giả");
    }

    /// Câu trả lời là JSON (khách xin `response_format`): điền giá trị có dấu nháy, xuống dòng mà JSON vẫn đúng; văn xuôi
    /// điền nguyên như cũ.
    #[test]
    fn cau_tra_loi_json_van_dung_sau_khi_dien() {
        let mut b = Bang::moi(&["Quán \"Cây Đa\"\nngõ 3".into()]);
        assert_eq!(b.che("tới Quán \"Cây Đa\"\nngõ 3"), "tới [[RIENG_1]]");
        let mut v = json!({"choices": [{"message": {"content": "{\"noi\": \"[[RIENG_1]]\"}"}}, {"message": {"content": "Tới [[RIENG_1]]."}}]});
        b.dien_gia_tri(&mut v);
        let j: Value = serde_json::from_str(v["choices"][0]["message"]["content"].as_str().expect("chuỗi")).expect("vẫn là JSON");
        assert_eq!(j["noi"], "Quán \"Cây Đa\"\nngõ 3");
        assert_eq!(v["choices"][1]["message"]["content"], "Tới Quán \"Cây Đa\"\nngõ 3.");
    }

    #[test]
    fn che_cum_da_thoat_json_roi_dien_dung_tung_byte() {
        let goc = "Quán \"Cây Đa\"\\ngõ\nsố 3";
        let mut b = Bang::moi(&["Cây Đa".into(), goc.into()]);
        let vao = json!({"noi": goc, "khac": "giữ nguyên"}).to_string();
        let da = b.che(&vao);
        assert!(!da.contains("Cây Đa"));
        assert_eq!(da, json!({"noi": "[[RIENG_1]]", "khac": "giữ nguyên"}).to_string());
        assert_eq!(b.dien(&da, true).as_bytes(), vao.as_bytes());
        assert_eq!(b.dien("[[RIENG_1]]", false), goc);
        assert_eq!(b.che(goc), "[[RIENG_1]]");

        let mut l = DienLuong::moi(b);
        let v = json!({"choices": [{"index": 0, "delta": {"tool_calls": [
            {"index": 0, "function": {"arguments": da}}
        ]}}]});
        let ra = l.khuc(format!("data: {v}\n\n").as_bytes());
        assert_eq!(chu(&ra, "/choices/0/delta/tool_calls/0/function/arguments").as_bytes(), vao.as_bytes());
    }

    #[test]
    fn cap_toa_do_so_che_bang_cap_trung_tinh_va_dien_lai_nguyen_van() {
        let goc = json!({"coords": [12.3125, 123.6875], "khac": [21.0285, 105.8542],
            "that": [0.0, 0.0], "ds": [{"name": "cụm giả"}, true, null]});
        let mut b = Bang::moi(&["cụm giả".into()]);
        let mut v = goc.clone();
        b.che_doi_so(&mut v, "");
        // Cặp gửi đi vẫn là hai số, khác toạ độ gốc, hai cặp khác nhau
        // có cặp trung tính khác nhau, [0.0, 0.0] thật không bị đổi.
        assert!(v["coords"].as_array().is_some_and(|a| a.iter().all(Value::is_number)));
        assert_ne!(v["coords"].to_string(), goc["coords"].to_string());
        assert_ne!(v["coords"].to_string(), v["khac"].to_string());
        assert_eq!(v["that"], json!([0.0, 0.0]));
        assert_eq!(v["ds"][0]["name"], "[[RIENG_1]]");
        assert_eq!(b.dem(), json!({"RIENG": 1, "VI_TRI": 2}));
        // Cùng một cặp gốc che lại thì dùng lại cặp trung tính cũ.
        let mut lai = json!([12.3125, 123.6875]);
        b.che_doi_so(&mut lai, "");
        assert_eq!(lai.to_string(), v["coords"].to_string());
        assert_eq!(b.dem(), json!({"RIENG": 1, "VI_TRI": 2}));
        // Điền lại ra nguyên văn, kể cả khi đối số là chuỗi JSON.
        let mut ra = v.clone();
        b.dien_gia_tri(&mut ra);
        assert_eq!(ra, goc);
        let mut goi = json!({"arguments": v.to_string()});
        b.dien_gia_tri(&mut goi);
        let doi_so: Value = serde_json::from_str(goi["arguments"].as_str().expect("chuỗi")).expect("JSON");
        assert_eq!(doi_so, goc);
    }

    fn loc_doi_so(goc: &str, rieng: &[&str]) -> (Bang, Value) {
        let cd = super::super::CaiDat {
            che_chu: true,
            tep_ra_ngoai: true,
            tu_rieng: rieng.iter().map(|s| s.to_string()).collect(),
        };
        let mut than = json!({"messages": [{"role": "assistant", "tool_calls": [
            {"id": "gia", "type": "function", "function": {"name": "thu", "arguments": goc}}
        ]}]});
        let b = super::super::loc_chat(&mut than, &cd).expect("lọc");
        let m = than["messages"].as_array().expect("tin").last().expect("lời gọi");
        let s = m["tool_calls"][0]["function"]["arguments"].as_str().expect("đối số");
        (b, serde_json::from_str(s).expect("JSON"))
    }

    fn dien_doi_so(b: &Bang, da: &Value) -> Value {
        let mut goi = json!({"arguments": da.to_string()});
        b.dien_gia_tri(&mut goi);
        serde_json::from_str(goi["arguments"].as_str().expect("đối số")).expect("JSON")
    }

    fn loc_co_khuon(goc: &str, khuon: Value, rieng: &[&str]) -> (Bang, Value, Value) {
        let cd = super::super::CaiDat {
            che_chu: true,
            tep_ra_ngoai: true,
            tu_rieng: rieng.iter().map(|s| s.to_string()).collect(),
        };
        let mut than = json!({
            "tools": [{"type": "function", "function": {"name": "thu", "parameters": khuon}}],
            "messages": [{"role": "assistant", "tool_calls": [
                {"id": "gia", "type": "function", "function": {"name": "thu", "arguments": goc}}
            ]}]
        });
        let b = super::super::loc_chat(&mut than, &cd).expect("lọc");
        let m = than["messages"].as_array().expect("tin").last().expect("lời gọi");
        let s = m["tool_calls"][0]["function"]["arguments"].as_str().expect("đối số");
        (b, serde_json::from_str(s).expect("JSON"), than["tools"][0]["function"]["parameters"].clone())
    }

    #[test]
    fn muc_pin_phan_tram_khong_phai_ma_pin() {
        for c in ["Cảm biến cửa sau Pin: 4%\\n- Cảm biến rò nước Pin: 13%", "Pin: 100%.", "pin = 7,5%"] {
            assert_eq!(che(c).1, c);
        }
        assert_eq!(che("pin: 2468").1, "pin: [[MAT_KHAU_1]]");
        assert_eq!(che("mật khẩu là 12%Meo").1, "mật khẩu là [[MAT_KHAU_1]]");
    }

    #[test]
    fn mat_khau_dang_phan_tram_van_duoc_che() {
        assert_eq!(che("password: 4821%").1, "password: [[MAT_KHAU_1]]");
        assert_eq!(che("Pin: 100%.").1, "Pin: 100%.");
        let goc = r#"{"password":"4821%","pin":"100%"}"#;
        let (b, da) = loc_doi_so(goc, &[]);
        assert!(!da.to_string().contains("4821"), "{da}");
        assert_eq!(da["pin"], "100%");
        assert_eq!(dien_doi_so(&b, &da), serde_json::from_str::<Value>(goc).expect("gốc"));
        for cau in ["mã pin: 99,99%", "pin code: 1234%", "password pin: 99,99%", "pin: 4821%"] {
            assert!(che(cau).1.contains("[[MAT_KHAU_1]]"), "{cau}");
        }
        let goc = r#"{"ma_pin":"99,99%","pin_code":"1234%","muc_pin":"100%"}"#;
        let (b, da) = loc_doi_so(goc, &[]);
        assert!(!da.to_string().contains("99,99") && !da.to_string().contains("1234"), "{da}");
        assert_eq!(da["muc_pin"], "100%");
        assert_eq!(dien_doi_so(&b, &da), serde_json::from_str::<Value>(goc).expect("gốc"));
    }

    #[test]
    fn ma_pin_dang_so_theo_ten_truong_duoc_che_va_dien_lai() {
        let goc = r#"{"pin":246813,"phong":"bếp","muc_pin":{"pin":87}}"#;
        let (b, da) = loc_doi_so(goc, &[]);
        assert!(da["pin"].is_number());
        assert!(!da.to_string().contains("246813"), "{da}");
        assert_eq!(da["muc_pin"]["pin"], 87);
        assert_eq!(dien_doi_so(&b, &da), serde_json::from_str::<Value>(goc).expect("gốc"));
    }

    #[test]
    fn so_the_dang_so_duoc_che_va_dien_lai() {
        let the = 1_000_000_000_009_u64;
        let goc = json!({"ma": the, "don": the + 1});
        let (b, da) = loc_doi_so(&goc.to_string(), &[]);
        assert!(da["ma"].is_number());
        assert_ne!(da["ma"], the);
        assert_eq!(da["don"], the + 1);
        assert_eq!(b.dem()["THE"], 1);
        assert_eq!(dien_doi_so(&b, &da), goc);
    }

    #[test]
    fn toa_do_kem_do_cao_va_nhieu_cap_lien_nhau_deu_duoc_che() {
        let goc = r#"{"diem":[12.3456,123.4567,18.5],"duong":[1,12.3456,123.4567,21.4321,105.1234]}"#;
        let (b, da) = loc_doi_so(goc, &[]);
        for so in ["12.3456", "123.4567", "21.4321", "105.1234"] {
            assert!(!da.to_string().contains(so), "{so}: {da}");
        }
        assert_eq!((&da["diem"][2], &da["duong"][0]), (&json!(18.5), &json!(1)));
        assert_eq!(dien_doi_so(&b, &da), serde_json::from_str::<Value>(goc).expect("gốc"));
    }

    #[test]
    fn toa_do_kinh_do_truoc_va_chuoi_hai_so_thap_phan_duoc_che() {
        let goc = r#"{"diem":[105.8342,21.0278,12],"lap":[105.8342,21.0278]}"#;
        let (b, da) = loc_doi_so(goc, &[]);
        for so in ["105.8342", "21.0278"] {
            assert!(!da.to_string().contains(so), "{so}: {da}");
        }
        assert_eq!(da["diem"][2], 12);
        assert_eq!(da["diem"][0], da["lap"][0]);
        assert!(da["diem"][0].as_f64().expect("kinh độ").abs() <= 180.0);
        assert!(da["diem"][1].as_f64().expect("vĩ độ").abs() <= 90.0);
        assert_eq!(dien_doi_so(&b, &da), serde_json::from_str::<Value>(goc).expect("gốc"));
        let (b, da) = che("nhà ở 105.83, 21.02");
        assert_eq!(da, "nhà ở [[VI_TRI_1]]");
        assert_eq!(b.dien(&da, false), "nhà ở 105.83, 21.02");
        assert_eq!(che("cặp 123.4567, 234.5678").1, "cặp 123.4567, 234.5678");
    }

    #[test]
    fn luong_json_co_so_da_che_thi_dien_lai_so_goc() {
        let mut b = Bang::moi(&["246813".into()]);
        let mut v = json!({"ma": 246813, "ten": "a"});
        b.che_doi_so(&mut v, "");
        let da = v.to_string();
        assert!(!da.contains("246813"));
        let mut l = DienLuong::moi_json(b, true);
        let (dau, sau) = da.split_at(8);
        let mut ra = String::new();
        for (chu, het) in [(dau, Value::Null), (sau, Value::Null), ("", json!("stop"))] {
            let k = json!({"choices": [{"index": 0, "delta": {"content": chu}, "finish_reason": het}]});
            ra += &String::from_utf8(l.khuc(format!("data: {k}\n\n").as_bytes())).expect("chữ");
        }
        let noi: String = ra.lines().filter_map(|d| d.strip_prefix("data: "))
            .map(|d| serde_json::from_str::<Value>(d).expect("JSON"))
            .filter_map(|k| k["choices"][0]["delta"]["content"].as_str().map(str::to_string)).collect();
        assert_eq!(serde_json::from_str::<Value>(&noi).expect("JSON trọn"), json!({"ma": 246813, "ten": "a"}));
    }

    #[test]
    fn hang_so_va_enum_sau_khi_che_van_thoa_khuon() {
        let thu = concat!("hop-gia", "@", "thu.invalid");
        let khuon = json!({"type": "object", "properties": {
            "ten": {"type": "string", "const": "mục giả", "minLength": 3, "maxLength": 7},
            "thu": {"type": "string", "const": thu, "pattern": "^.+@.+$"},
            "chon": {"type": "string", "enum": [thu, "khác"], "pattern": "^(.*@.*|khác)$"},
            "giu": {"type": "string", "const": "mục giả", "pattern": "^.+$", "maxLength": 30},
            "khac": {"type": "string", "const": "abc", "maxLength": 7}
        }});
        let (_, _, gui) = loc_co_khuon("{}", khuon, &["mục giả"]);
        assert!(!gui.to_string().contains(thu));
        assert!(!gui.to_string().contains("mục giả"));
        for ten in ["ten", "thu", "chon", "giu"] {
            let muc = &gui["properties"][ten];
            for x in muc.get("const").into_iter().chain(muc["enum"].as_array().into_iter().flatten()) {
                let s = x.as_str().expect("chuỗi");
                let n = s.chars().count() as u64;
                assert!(muc["minLength"].as_u64().is_none_or(|m| n >= m));
                assert!(muc["maxLength"].as_u64().is_none_or(|m| n <= m));
                assert!(muc["pattern"].as_str().is_none_or(|p| Regex::new(p).expect("mẫu").is_match(s)));
            }
        }
        assert_eq!(gui["properties"]["ten"]["minLength"], 3);
        assert_eq!(gui["properties"]["giu"]["pattern"], "^.+$");
        assert_eq!(gui["properties"]["giu"]["maxLength"], 30);
        assert_eq!(gui["properties"]["khac"]["maxLength"], 7);
    }

    #[test]
    fn rang_buoc_trong_nhanh_to_hop_khong_chan_nhan_thay_the() {
        let thu = concat!("hop-gia", "@", "thu.invalid");
        let chat = json!({"pattern": "^.+@.+$", "format": "email", "minLength": 100, "maxLength": 3});
        let khuon = json!({"type": "object", "properties": {
            "thu": {"type": "string", "const": thu, "format": "email",
                "allOf": [chat.clone(), {"pattern": "^.+$", "maxLength": 30}],
                "anyOf": [chat.clone()], "oneOf": [chat]},
            "chon": {"type": "string", "enum": [thu], "format": "email",
                "allOf": [{"pattern": "^.+@.+$", "format": "email", "minLength": 100}]}
        }});
        let (_, _, gui) = loc_co_khuon("{}", khuon, &[]);
        assert!(!gui.to_string().contains(thu));
        for ten in ["thu", "chon"] {
            let muc = &gui["properties"][ten];
            assert!(muc.get("format").is_none(), "{ten}: {muc}");
            for k in ["allOf", "anyOf", "oneOf"] {
                for nhanh in muc[k].as_array().into_iter().flatten() {
                    for rang in ["pattern", "format", "minLength", "maxLength"] {
                        if nhanh.get(rang).is_some() {
                            // Nhánh còn giữ ràng buộc phải là nhánh nhãn vẫn thoả.
                            assert_eq!(nhanh["pattern"], "^.+$", "{ten}/{k}: {nhanh}");
                            assert_eq!(nhanh["maxLength"], 30, "{ten}/{k}: {nhanh}");
                        }
                    }
                }
            }
        }
        assert_eq!(gui["properties"]["thu"]["allOf"][1]["pattern"], "^.+$");
        assert_eq!(gui["properties"]["thu"]["allOf"][1]["maxLength"], 30);
    }

    #[test]
    fn hang_so_trong_defs_ghi_duong_o_noi_dung_va_vong_tham_chieu_dung() {
        let khuon = json!({"type": "object",
            "$defs": {
                "ma_goc": {"type": "integer", "const": 246813},
                "vong": {"$ref": "#/$defs/vong2"},
                "vong2": {"$ref": "#/$defs/vong"},
                "tu": {"$ref": "#/$defs/tu"}
            },
            "definitions": {"ma_lap": {"$ref": "#/$defs/ma_goc"}},
            "properties": {
                "ma": {"$ref": "#/$defs/ma_goc"},
                "lap": {"$ref": "#/definitions/ma_lap"},
                "gia": {"type": "integer"},
                "vong": {"$ref": "#/$defs/vong"},
                "tu": {"$ref": "#/$defs/tu"}
            }});
        let (b, _, gui) = loc_co_khuon("{}", khuon, &["246813"]);
        assert!(!gui.to_string().contains("246813"));
        let so = gui["$defs"]["ma_goc"]["const"].clone();
        assert!(so.is_number());
        assert_ne!(so, 246813);
        let tra = json!({"ma": so, "lap": so, "gia": so});
        assert_eq!(dien_doi_so(&b, &tra), json!({"ma": 246813, "lap": 246813, "gia": so}));
    }

    #[test]
    fn so_rieng_trong_gia_tri_mac_dinh_va_vi_du_duoc_che() {
        let khuon = json!({"type": "object", "properties": {
            "ma": {"type": "integer", "default": 246813, "example": 246813}
        }});
        let (_, _, gui) = loc_co_khuon("{}", khuon, &["246813"]);
        let ma = &gui["properties"]["ma"];
        assert!(ma["default"].is_number());
        assert_ne!(ma["default"], 246813);
        assert_eq!(ma["default"], ma["example"]);
    }

    #[test]
    fn toa_do_co_so_khong_cuoi_van_duoc_che() {
        let goc = r#"{"diem":[1.2340, 2.3450],"lap":[1.234,2.345],"khac":[3.456,4.567]}"#;
        let (b, da) = loc_doi_so(goc, &[]);
        assert_ne!(da["diem"], json!([1.234, 2.345]));
        assert_eq!(da["diem"], da["lap"]);
        assert_eq!(da["khac"], json!([3.456, 4.567]));
        assert_eq!(dien_doi_so(&b, &da), serde_json::from_str::<Value>(goc).expect("gốc"));
    }

    #[test]
    fn toa_do_mat_so_khong_cuoi_trong_const_van_khop_doi_so() {
        let goc = r#"{"diem":[1.2340,2.3450]}"#;
        let khuon = json!({"type": "object", "properties": {
            "diem": {"type": "array", "const": [1.234, 2.345]}
        }});
        let (b, da, gui) = loc_co_khuon(goc, khuon, &[]);
        let cap = &gui["properties"]["diem"]["const"];
        assert_eq!(cap, &da["diem"]);
        assert_ne!(cap, &json!([1.234, 2.345]));
        assert!(cap.as_array().expect("cặp").iter().all(Value::is_number));
        assert_eq!(dien_doi_so(&b, &da), serde_json::from_str::<Value>(goc).expect("gốc"));
    }

    #[test]
    fn cap_trung_tinh_phan_biet_sau_khi_ghi_lai_json() {
        let goc = r#"{"a":[1.2345,2.3456],"b":[3.4567,4.5678],"c":[1.2345,2.3456]}"#;
        let (b, mut da) = loc_doi_so(goc, &[]);
        for k in ["a", "b", "c"] {
            for x in da[k].as_array_mut().expect("cặp") {
                let so = x.as_f64().expect("số");
                *x = serde_json::from_str(&so.to_string()).expect("ghi lại số");
                assert_eq!(x.as_f64(), Some(so));
            }
        }
        assert_ne!(da["a"], da["b"]);
        assert_eq!(da["a"], da["c"]);
        assert_eq!(dien_doi_so(&b, &da), serde_json::from_str::<Value>(goc).expect("gốc"));
    }

    #[test]
    fn toa_do_am_trong_hang_so_van_dung_mien_tung_phan_tu() {
        let goc = json!({"diem": [-12.3456, 123.4567]});
        let khuon = json!({"type": "object", "properties": {
            "diem": {"type": "array", "const": goc["diem"], "prefixItems": [
                {"type": "number", "minimum": -20, "maximum": -10},
                {"type": "number", "minimum": 120, "maximum": 130}
            ]}
        }});
        let (b, da, gui) = loc_co_khuon(&goc.to_string(), khuon, &[]);
        let cap = &gui["properties"]["diem"]["const"];
        assert_eq!(cap, &da["diem"]);
        assert_ne!(cap[0], goc["diem"][0]);
        assert_ne!(cap[1], goc["diem"][1]);
        assert!((-20.0..=-10.0).contains(&cap[0].as_f64().expect("vĩ độ")));
        assert!((120.0..=130.0).contains(&cap[1].as_f64().expect("kinh độ")));
        let tra = json!({"diem": cap, "khac": cap});
        assert_eq!(dien_doi_so(&b, &tra), json!({"diem": goc["diem"], "khac": cap}));
    }

    #[test]
    fn so_rieng_giu_kieu_so_va_dien_lai_dung_kieu() {
        let goc = r#"{"ma":246813,"chu":"246813","khac":246814}"#;
        let (b, mut da) = loc_doi_so(goc, &["246813"]);
        assert!(da["ma"].is_number());
        assert_ne!(da["ma"], 246813);
        let nhan = da["chu"].as_str().expect("nhãn chữ").to_owned();
        assert!(!da.to_string().contains("246813"));
        assert_eq!(da["khac"], 246814);
        assert_eq!(dien_doi_so(&b, &da), serde_json::from_str::<Value>(goc).expect("gốc"));
        da["ma"] = json!(format!("mã {nhan}"));
        assert_eq!(dien_doi_so(&b, &da)["ma"], "mã 246813");
    }

    #[test]
    fn gia_trung_so_thay_the_khong_bi_dien_thanh_ma_rieng() {
        let cd = super::super::CaiDat {
            che_chu: true, tep_ra_ngoai: true, tu_rieng: vec!["246813".into()],
        };
        let mut than = json!({
            "messages": [{"role": "user", "content": "thử"}],
            "response_format": {"type": "json_schema", "json_schema": {
                "name": "thu", "schema": {"type": "object", "properties": {
                    "ma": {"type": "integer", "const": 246813},
                    "gia": {"type": "integer"}
                }}
            }}
        });
        let b = super::super::loc_chat(&mut than, &cd).expect("lọc");
        let so = &than["response_format"]["json_schema"]["schema"]["properties"]["ma"]["const"];
        assert!(so.is_number());
        assert_ne!(so, 246813);
        let da = json!({"ma": so, "gia": so, "khac": {"ma": so}});
        let dung = json!({"ma": 246813, "gia": so, "khac": {"ma": so}});
        let mut tra = json!({"choices": [{"message": {"content": da.to_string()}}], "usage": {"total_tokens": so}});
        b.dien_gia_tri(&mut tra);
        let noi = tra["choices"][0]["message"]["content"].as_str().expect("nội dung");
        assert_eq!(serde_json::from_str::<Value>(noi).expect("JSON"), dung);
        assert_eq!(tra["usage"]["total_tokens"], *so);

        let mut l = DienLuong::moi_json(b, true);
        let s = da.to_string();
        let mut ra = Vec::new();
        for phan in [&s[..7], &s[7..]] {
            let v = json!({"choices": [{"index": 0, "delta": {"content": phan}}]});
            ra.extend(l.khuc(format!("data: {v}\n\n").as_bytes()));
        }
        ra.extend(l.khuc(b"data: [DONE]\n\n"));
        let noi = chu(&ra, "/choices/0/delta/content");
        assert_eq!(serde_json::from_str::<Value>(&noi).expect("JSON luồng"), dung);
    }

    #[test]
    fn chi_dien_so_cho_dung_cong_cu_ca_ban_tron_va_luong() {
        let (b, da) = loc_doi_so(r#"{"ma":246813}"#, &["246813"]);
        let mut tra = json!({"choices": [{"message": {"tool_calls": [
            {"function": {"name": "thu", "arguments": da.to_string()}},
            {"function": {"name": "khac", "arguments": da.to_string()}}
        ]}}]});
        b.dien_gia_tri(&mut tra);
        let goi = &tra["choices"][0]["message"]["tool_calls"];
        for (i, dung) in [(0, json!({"ma": 246813})), (1, da.clone())] {
            let s = goi[i]["function"]["arguments"].as_str().expect("đối số");
            assert_eq!(serde_json::from_str::<Value>(s).expect("JSON"), dung);
        }

        let mut l = DienLuong::moi(b);
        let mut ra = Vec::new();
        for ham in [json!({"name": "khac"}), json!({"arguments": da.to_string()})] {
            let v = json!({"choices": [{"index": 0, "delta": {"tool_calls": [
                {"index": 0, "function": ham}
            ]}}]});
            ra.extend(l.khuc(format!("data: {v}\n\n").as_bytes()));
        }
        ra.extend(l.khuc(b"data: [DONE]\n\n"));
        let s = chu(&ra, "/choices/0/delta/tool_calls/0/function/arguments");
        assert_eq!(serde_json::from_str::<Value>(&s).expect("JSON luồng"), da);
    }

    #[test]
    fn so_rieng_viet_dang_thap_phan_van_duoc_che() {
        let goc = r#"{"ma":246813.0,"khac":246814.0}"#;
        let (b, da) = loc_doi_so(goc, &["246813"]);
        assert!(da["ma"].is_number());
        assert!(!da.to_string().contains("246813"));
        assert_eq!(da["khac"], 246814.0);
        assert_eq!(dien_doi_so(&b, &da), serde_json::from_str::<Value>(goc).expect("gốc"));
    }

    #[test]
    fn cung_ma_rieng_nguyen_va_thap_phan_dien_dung_kieu_tung_truong() {
        for goc in [r#"{"thap":246813.0,"nguyen":246813}"#, r#"{"nguyen":246813,"thap":246813.0}"#] {
            let (b, da) = loc_doi_so(goc, &["246813"]);
            assert_eq!(da["thap"], da["nguyen"], "{da}");
            assert!(!da.to_string().contains("246813"), "{da}");
            assert_eq!(dien_doi_so(&b, &da), serde_json::from_str::<Value>(goc).expect("gốc"));
        }
    }

    #[test]
    fn so_nguyen_lon_lien_ke_khong_bi_dong_nhat() {
        let goc = r#"{"ma":9007199254740993,"khac":9007199254740992}"#;
        let (b, da) = loc_doi_so(goc, &["9007199254740993"]);
        assert_ne!(da["ma"], 9007199254740993_u64);
        assert_eq!(da["khac"], 9007199254740992_u64);
        assert_eq!(dien_doi_so(&b, &da), serde_json::from_str::<Value>(goc).expect("gốc"));
    }

    #[test]
    fn so_thay_the_nam_trong_gioi_han_cua_khuon() {
        let goc = r#"{"ma":246813,"lap":246813}"#;
        let khuon = json!({"type": "object", "properties": {
            "ma": {"type": "integer", "minimum": 100000, "maximum": 999999, "const": 246813},
            "lap": {"type": "integer", "minimum": 200000, "maximum": 300000}
        }});
        let (b, da, gui) = loc_co_khuon(goc, khuon, &["246813"]);
        let so = da["ma"].as_u64().expect("số nguyên");
        assert!((200000..=300000).contains(&so));
        assert_ne!(so, 246813);
        assert_eq!(da["ma"], da["lap"]);
        assert_eq!(gui["properties"]["ma"]["const"], so);
        assert_eq!(gui["properties"]["ma"]["maximum"], 999999);
        assert!(!gui.to_string().contains("246813"));
        assert_eq!(dien_doi_so(&b, &da), serde_json::from_str::<Value>(goc).expect("gốc"));
    }

    #[test]
    fn khong_gui_khi_khuon_chi_cho_phep_so_rieng() {
        let cd = super::super::CaiDat {
            che_chu: true, tep_ra_ngoai: true, tu_rieng: vec!["246813".into()],
        };
        let mut than = json!({
            "tools": [{"type": "function", "function": {"name": "thu", "parameters": {
                "type": "object", "properties": {
                    "ma": {"type": "integer", "minimum": 246813, "maximum": 246813}
                }
            }}}],
            "messages": [{"role": "assistant", "tool_calls": [
                {"type": "function", "function": {"name": "thu", "arguments": r#"{"ma":246813}"#}}
            ]}]
        });
        assert!(super::super::loc_chat(&mut than, &cd).is_err());
    }

    #[test]
    fn so_trung_tinh_khong_trung_so_that_trong_doi_so() {
        let (_, mau) = loc_doi_so(r#"{"ma":246813}"#, &["246813"]);
        let goc = json!({"ma": 246813, "lap": 246813, "khac": 135792, "that": mau["ma"]});
        let (b, da) = loc_doi_so(&goc.to_string(), &["246813", "135792"]);
        assert!(da["ma"].is_number() && da["khac"].is_number());
        assert_ne!(da["ma"], goc["ma"]);
        assert_ne!(da["khac"], goc["khac"]);
        assert_eq!(da["ma"], da["lap"]);
        assert_ne!(da["ma"], da["khac"]);
        assert_ne!(da["ma"], da["that"]);
        assert_ne!(da["khac"], da["that"]);
        assert_eq!(da["that"], goc["that"]);
        assert_eq!(dien_doi_so(&b, &da), goc);
    }

    #[test]
    fn doi_so_co_toa_do_dien_lai_ca_khoa_va_gia_tri() {
        let goc = r#"{"diem":[1.2345,2.3456],"tra":{"mục giả":"mục giả"}}"#;
        let (b, da) = loc_doi_so(goc, &["mục giả"]);
        assert!(!da.to_string().contains("mục giả"));
        assert_eq!(dien_doi_so(&b, &da), serde_json::from_str::<Value>(goc).expect("gốc"));
    }

    #[test]
    fn ten_thuoc_tinh_trong_dependent_required_khong_phai_kieu() {
        let khuon = json!({
            "type": "object",
            "properties": {"type": {"type": "string"}, "object": {"type": "string"}},
            "dependentRequired": {"type": ["object"]}
        });
        let goc = r#"{"type":"a","object":"b"}"#;
        let (b, da, gui) = loc_co_khuon(goc, khuon, &["object"]);
        let ten = gui["dependentRequired"]["type"][0].as_str().expect("tên");
        assert!(ten.starts_with("[[RIENG_"));
        assert_eq!(gui["type"], "object");
        assert_eq!(gui["properties"][ten]["type"], "string");
        assert_eq!(da[ten], "b");
        assert_eq!(dien_doi_so(&b, &da), serde_json::from_str::<Value>(goc).expect("gốc"));
    }

    #[test]
    fn metadata_che_ca_khoa_va_gia_tri() {
        let thu = concat!("hop-gia", "@", "thu.invalid");
        let cd = super::super::CaiDat {
            che_chu: true, tep_ra_ngoai: true, tu_rieng: Vec::new(),
        };
        let mut than = json!({"messages": [{"role": "user", "content": "thử"}], "metadata": {(thu): thu}});
        let b = super::super::loc_chat(&mut than, &cd).expect("lọc");
        assert!(!than.to_string().contains(thu));
        let mut gui = than["metadata"].clone();
        assert_eq!(gui, json!({"[[EMAIL_1]]": "[[EMAIL_1]]"}));
        b.dien_gia_tri(&mut gui);
        assert_eq!(gui, json!({(thu): thu}));
    }

    #[test]
    fn tham_chieu_giai_phan_tram_truoc_json_pointer() {
        let khuon = json!({
            "type": "object",
            "properties": {
                "muc/gia": {"type": "string"},
                "lap": {"$ref": "#/properties/muc%7E1gia"}
            }
        });
        let goc = r#"{"muc/gia":"a","lap":"a"}"#;
        let (b, da, gui) = loc_co_khuon(goc, khuon, &["muc/gia"]);
        let tham = gui["properties"]["lap"]["$ref"].as_str().expect("tham chiếu");
        assert!(!tham.contains("muc"));
        let dich = gui.pointer(tham.strip_prefix('#').expect("nội bộ")).expect("đích");
        assert_eq!(dich["type"], "string");
        assert_eq!(da["[[RIENG_1]]"], "a");
        assert_eq!(dien_doi_so(&b, &da), serde_json::from_str::<Value>(goc).expect("gốc"));
    }

    #[test]
    fn mau_thu_da_thoat_van_dung_nhan_tu_dong() {
        let thu = concat!("hop-gia", "@", "thu.invalid");
        let mau = format!("^{}$", thu.replace('.', r"\."));
        let khuon = json!({"type": "object", "properties": {
            "thu": {"type": "string", "pattern": mau},
            "so": {"type": "string", "pattern": r"^\d{2}\.\d+$"}
        }});
        let goc = json!({"thu": thu});
        let (b, da, gui) = loc_co_khuon(&goc.to_string(), khuon, &[]);
        let mau = gui["properties"]["thu"]["pattern"].as_str().expect("mẫu");
        assert!(!mau.contains("hop-gia"));
        assert_eq!(gui["properties"]["so"]["pattern"], r"^\d{2}\.\d+$");
        let r = Regex::new(mau).expect("mẫu hợp lệ");
        assert!(r.is_match(da["thu"].as_str().expect("nhãn")));
        assert!(!r.is_match(thu));
        assert_eq!(dien_doi_so(&b, &da), goc);
    }

    fn thu_luong_doi_so(goc: &str, rieng: &[&str]) {
        let (b, da) = loc_doi_so(goc, rieng);
        let mut l = DienLuong::moi(b);
        let duong = "/choices/0/delta/tool_calls/0/function/arguments";
        for k in da.to_string().as_bytes().chunks(3) {
            let s = std::str::from_utf8(k).expect("chữ ASCII");
            let v = json!({"choices": [{"index": 0, "delta": {"tool_calls": [
                {"index": 0, "function": {"arguments": s}}
            ]}}]});
            let ra = l.khuc(format!("data: {v}\n\n").as_bytes());
            assert_eq!(chu(&ra, duong), "", "chưa hết lượt");
        }
        let v = json!({"choices": [{"index": 0, "delta": {}, "finish_reason": "tool_calls"}]});
        let ra = l.khuc(format!("data: {v}\n\n").as_bytes());
        assert_eq!(serde_json::from_str::<Value>(&chu(&ra, duong)).expect("đối số"),
            serde_json::from_str::<Value>(goc).expect("gốc"));
        assert_eq!(chu(&l.khuc(b"data: [DONE]\n\n"), duong), "");
    }

    #[test]
    fn luong_dien_toa_do_khi_het_loi_goi() {
        thu_luong_doi_so(r#"{"diem":[1.2345,2.3456]}"#, &[]);
    }

    #[test]
    fn luong_dien_so_rieng_khi_het_loi_goi() {
        thu_luong_doi_so(r#"{"ma":246813}"#, &["246813"]);
    }

    #[test]
    fn khuc_ket_thuc_mang_id_ten_va_doi_so_thi_phat_cung_luc() {
        let (b, da) = loc_doi_so(r#"{"ma":246813}"#, &["246813"]);
        let mut l = DienLuong::moi(b);
        let v = json!({"choices": [{"index": 0, "delta": {"tool_calls": [
            {"index": 0, "id": "call_gia", "type": "function",
             "function": {"name": "thu", "arguments": da.to_string()}}
        ]}, "finish_reason": "tool_calls"}]});
        let ra = l.khuc(format!("data: {v}\n\n").as_bytes());
        let ds: Vec<Value> = String::from_utf8_lossy(&ra).lines()
            .filter_map(|d| serde_json::from_str(d.strip_prefix("data: ")?).ok()).collect();
        let goi = ds.iter().find_map(|v| {
            let t = &v["choices"][0]["delta"]["tool_calls"][0];
            t["function"]["arguments"].as_str().filter(|s| !s.is_empty()).map(|_| t.clone())
        }).expect("khúc có đối số");
        assert_eq!(goi["id"], "call_gia");
        assert_eq!(goi["function"]["name"], "thu");
        assert_eq!(serde_json::from_str::<Value>(goi["function"]["arguments"].as_str().expect("đối số")).expect("JSON"),
            json!({"ma": 246813}));
    }

    #[test]
    fn khuc_ket_thuc_thieu_index_van_ghep_doi_so_vao_dung_loi_goi() {
        let (b, da) = loc_doi_so(r#"{"ma":246813}"#, &["246813"]);
        let mut l = DienLuong::moi(b);
        let v = json!({"choices": [{"index": 0, "delta": {"tool_calls": [
            {"id": "call_gia", "type": "function",
             "function": {"name": "thu", "arguments": da.to_string()}}
        ]}, "finish_reason": "tool_calls"}]});
        let ra = l.khuc(format!("data: {v}\n\n").as_bytes());
        let ds: Vec<Value> = String::from_utf8_lossy(&ra).lines()
            .filter_map(|d| serde_json::from_str(d.strip_prefix("data: ")?).ok()).collect();
        let goi = &ds[0]["choices"][0]["delta"]["tool_calls"];
        assert_eq!(goi.as_array().expect("lời gọi").len(), 1, "{goi}");
        assert_eq!(goi[0]["id"], "call_gia");
        assert_eq!(goi[0]["function"]["name"], "thu");
        assert_eq!(serde_json::from_str::<Value>(goi[0]["function"]["arguments"].as_str().expect("đối số")).expect("JSON"),
            json!({"ma": 246813}));
    }

    #[test]
    fn doi_so_cong_cu_van_la_json_dung() {
        let mut b = Bang::moi(&["Quán \"Cây Đa\"".into()]);
        assert_eq!(b.che("tới Quán \"Cây Đa\""), "tới [[RIENG_1]]");
        let mut v = json!({"choices": [{"message": {"content": "[[RIENG_1]]", "tool_calls": [{"function": {"name": "di", "arguments": "{\"noi\":\"[[RIENG_1]]\"}"}}]}}]});
        b.dien_gia_tri(&mut v);
        let m = &v["choices"][0]["message"];
        assert_eq!(m["content"], "Quán \"Cây Đa\"");
        let ds: Value = serde_json::from_str(m["tool_calls"][0]["function"]["arguments"].as_str().expect("chuỗi")).expect("đối số vẫn là JSON");
        assert_eq!(ds["noi"], "Quán \"Cây Đa\"");

        let mut l = DienLuong::moi(b);
        let mut ra = Vec::new();
        for (i, k) in [(0, "{\"noi\":\"[[RI"), (1, "{\"x\":\"["), (0, "ENG_1]]\"}"), (1, "\"}")] {
            let v = json!({"choices": [{"index": 0, "delta": {"tool_calls": [{"index": i, "function": {"arguments": k}}]}}]});
            ra.extend(l.khuc(format!("data: {v}\n\n").as_bytes()));
        }
        let mut gop: BTreeMap<u64, String> = BTreeMap::new();
        for d in String::from_utf8_lossy(&ra).lines().filter_map(|d| serde_json::from_str::<Value>(d.strip_prefix("data: ")?).ok()) {
            let t = &d["choices"][0]["delta"]["tool_calls"][0];
            *gop.entry(t["index"].as_u64().expect("số")).or_default() += t["function"]["arguments"].as_str().expect("chuỗi");
        }
        assert_eq!(serde_json::from_str::<Value>(&gop[&0]).expect("JSON")["noi"], "Quán \"Cây Đa\"");
        assert_eq!(gop[&1], "{\"x\":\"[\"}");
    }
}
