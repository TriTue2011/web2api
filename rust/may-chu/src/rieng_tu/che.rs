//! Thay thông tin riêng trong câu hỏi bằng nhãn `[[LOẠI_1]]` rồi điền lại vào câu trả lời, để AI bên ngoài không thấy giá trị thật.
//!
//! Thay những thứ nhận ra được bằng cấu trúc, cụm chủ nhà tự khai và tên lấy từ dữ liệu trong nhà của lượt trợ lý.
//! Không đoán tên từ câu hỏi. Tên chưa có trong dữ liệu, biệt danh chưa khai và tên một từ không phải tên người
//! không được tự che. Cụm chủ nhà khai vẫn được che theo cách cũ.

use std::collections::BTreeMap;
use std::sync::{Arc, LazyLock};

use regex::{Captures, Regex, RegexBuilder};
use serde_json::{Value, json};

const LOAI: &[&str] = &["KHOA_RIENG", "MAT_KHAU", "EMAIL", "MAC", "IP", "VI_TRI", "THE", "CCCD", "SDT", "KHOA"];

/// Mỗi nhánh một nhóm đặt tên theo [`LOAI`]; nhánh trước thắng.
static MAU: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        r"(?P<KHOA_RIENG>-----BEGIN [A-Z ]*PRIVATE KEY-----[\s\S]*?-----END [A-Z ]*PRIVATE KEY-----)",
        // Chỉ phần giá trị bị thay; giữa hai bên có thể có vài từ («mật khẩu wifi nhà em là …»). Đây là danh sách từ, vì chữ «mật khẩu» không có cấu trúc nào khác để nhận ra.
        r#"|(?i:(?:mật\s*khẩu|mat[_ ]?khau)(?:\s+[\p{L}\d]{1,15}){0,3}?|password|passwd|passcode|otp|pin)["']?\s*(?:là|:|=)\s*["']?(?P<MAT_KHAU>[^\s"',;]{4,128})"#,
        r"|(?P<EMAIL>[A-Za-z0-9._%+-]+@[A-Za-z0-9-]+(?:\.[A-Za-z0-9-]+)*\.[A-Za-z]{2,})",
        r"|(?P<MAC>[0-9A-Fa-f]{2}(?::[0-9A-Fa-f]{2}){5}|[0-9A-Fa-f]{2}(?:-[0-9A-Fa-f]{2}){5})",
        r"|(?P<IP>(?:10|127|192\.168|172\.(?:1[6-9]|2\d|3[01]))(?:\.\d{1,3}){2,3})",
        r"|(?P<VI_TRI>-?\d{1,2}\.\d{4,}\s*,\s*-?\d{1,3}\.\d{4,})",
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

/// Loại của một chỗ khớp, sau khi kiểm bằng phép kiểm riêng của loại đó.
fn xac_nhan(loai: &'static str, s: &str) -> Option<&'static str> {
    let so: Vec<u8> = s.bytes().filter(u8::is_ascii_digit).collect();
    let dung = match loai {
        // `password: string` trong mã nguồn không phải mật khẩu.
        "MAT_KHAU" => !s.starts_with("[[") && !s.starts_with("http") && s.bytes().any(|b| b.is_ascii_digit() || b.is_ascii_punctuation()),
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

/// Bỏ dấu tiếng Việt khi khớp, không sửa chữ dùng để điền lại.
fn bo_dau(c: char) -> char {
    match c {
        'à' | 'á' | 'ả' | 'ã' | 'ạ' | 'ă' | 'ằ' | 'ắ' | 'ẳ' | 'ẵ' | 'ặ' | 'â' | 'ầ' | 'ấ' | 'ẩ' | 'ẫ' | 'ậ' => 'a',
        'đ' => 'd',
        'è' | 'é' | 'ẻ' | 'ẽ' | 'ẹ' | 'ê' | 'ề' | 'ế' | 'ể' | 'ễ' | 'ệ' => 'e',
        'ì' | 'í' | 'ỉ' | 'ĩ' | 'ị' => 'i',
        'ò' | 'ó' | 'ỏ' | 'õ' | 'ọ' | 'ô' | 'ồ' | 'ố' | 'ổ' | 'ỗ' | 'ộ' | 'ơ' | 'ờ' | 'ớ' | 'ở' | 'ỡ' | 'ợ' => 'o',
        'ù' | 'ú' | 'ủ' | 'ũ' | 'ụ' | 'ư' | 'ừ' | 'ứ' | 'ử' | 'ữ' | 'ự' => 'u',
        'ỳ' | 'ý' | 'ỷ' | 'ỹ' | 'ỵ' => 'y',
        _ => c,
    }
}

fn dau_roi(c: char) -> bool {
    matches!(c, '\u{0300}' | '\u{0301}' | '\u{0302}' | '\u{0303}' | '\u{0306}' | '\u{0309}' | '\u{031b}' | '\u{0323}')
}

fn ky_tu_tu(c: char) -> bool {
    c.is_alphanumeric() || c == '_' || dau_roi(c)
}

#[derive(Default)]
struct Nut {
    nhanh: BTreeMap<char, usize>,
    /// Cuối tên; giá trị cho biết tên đã thoát ký tự JSON.
    cuoi: Option<bool>,
}

/// Một cây tiền tố dùng chung cho mọi tên, không giữ nhãn của lượt hỏi.
#[derive(Default)]
pub struct TenNha {
    nut: Vec<Nut>,
}

impl TenNha {
    /// Chỉ nhận tên từ các trường dữ liệu, không nhận câu hỏi hay lời của AI.
    pub fn gom<'a>(
        thuc_the: impl IntoIterator<Item = &'a serde_json::Map<String, Value>>,
        nguoi_gui: impl IntoIterator<Item = &'a str>,
        ho_so: impl IntoIterator<Item = &'a str>,
        danh_ba: impl IntoIterator<Item = &'a str>,
        nha_va_dia_chi: impl IntoIterator<Item = &'a str>,
    ) -> Self {
        let mut ds = Self { nut: vec![Nut::default()] };
        for m in thuc_the {
            for k in ["ten", "khu"] {
                if let Some(s) = m.get(k).and_then(Value::as_str) {
                    ds.them(s, false);
                }
            }
        }
        for s in nguoi_gui.into_iter().chain(ho_so).chain(danh_ba) {
            ds.them(s, true);
        }
        for s in nha_va_dia_chi {
            ds.them(s, false);
        }
        ds
    }

    fn them(&mut self, s: &str, nguoi: bool) {
        let s = s.trim();
        let mut tu = s.split_whitespace().filter(|t| t.chars().any(char::is_alphanumeric));
        if tu.next().is_none() || (!nguoi && tu.next().is_none()) {
            return;
        }
        self.chen(s, false);
        let json = json!(s).to_string();
        let thoat = &json[1..json.len() - 1];
        if thoat != s {
            self.chen(thoat, true);
        }
    }

    fn chen(&mut self, s: &str, thoat: bool) {
        let mut i = 0;
        for c in s.chars().flat_map(char::to_lowercase).filter(|&c| !dau_roi(c)).map(bo_dau) {
            i = match self.nut[i].nhanh.get(&c).copied() {
                Some(j) => j,
                None => {
                    let j = self.nut.len();
                    self.nut.push(Nut::default());
                    self.nut[i].nhanh.insert(c, j);
                    j
                }
            };
        }
        self.nut[i].cuoi = Some(thoat);
    }

    /// Đi hết nhánh rồi lấy điểm kết thúc hợp lệ xa nhất.
    fn khop(&self, s: &str) -> Option<(usize, bool)> {
        let mut i = 0;
        let mut dai_nhat = None;
        for (vi_tri, c) in s.char_indices() {
            for chu in c.to_lowercase().filter(|&x| !dau_roi(x)).map(bo_dau) {
                let Some(&j) = self.nut.get(i)?.nhanh.get(&chu) else {
                    return dai_nhat;
                };
                i = j;
            }
            let het = vi_tri + c.len_utf8();
            if let Some(thoat) = self.nut.get(i)?.cuoi
                && !s[het..].chars().next().is_some_and(ky_tu_tu)
            {
                dai_nhat = Some((het, thoat));
            }
        }
        dai_nhat
    }

    fn che(&self, bang: &mut Bang, s: &str) -> String {
        let mut ra = String::with_capacity(s.len());
        let mut da_che = 0;
        for (i, _) in s.char_indices() {
            if i < da_che {
                continue;
            }
            let mut truoc = s[..i].chars().rev();
            let dinh = truoc.next().is_some_and(ky_tu_tu);
            if dinh && !(truoc.next() == Some('\\') && s[..i].ends_with(['n', 'r', 't', 'f', 'b'])) {
                continue;
            }
            let Some((dai, thoat)) = self.khop(&s[i..]) else { continue };
            let khop = &s[i..i + dai];
            let goc;
            let that = if thoat {
                let Ok(chu) = serde_json::from_str::<String>(&format!("\"{khop}\"")) else { continue };
                goc = chu;
                goc.as_str()
            } else {
                khop
            };
            ra.push_str(&s[da_che..i]);
            ra.push_str(&bang.nhan("TEN_NHA", that));
            da_che = i + dai;
        }
        ra.push_str(&s[da_che..]);
        ra
    }
}

/// Đệm riêng của một nhà. Phiên bản phải đổi khi bất kỳ nguồn tên nào đổi.
#[derive(Default)]
pub struct DemTen {
    ds: Option<(u64, Arc<TenNha>)>,
}

impl DemTen {
    pub fn lay<E>(&mut self, phien_ban: u64, doc: impl FnOnce() -> Result<TenNha, E>) -> Result<Arc<TenNha>, E> {
        if let Some((ban, ds)) = &self.ds
            && *ban == phien_ban
        {
            return Ok(Arc::clone(ds));
        }
        let ds = Arc::new(doc()?);
        self.ds = Some((phien_ban, Arc::clone(&ds)));
        Ok(ds)
    }
}

tokio::task_local! {
    static TEN_LUOT: Arc<TenNha>;
}

/// Chỉ nơi tạo lượt trợ lý đặt danh sách này, không đọc dấu hiệu từ thân yêu cầu.
pub async fn luot_tro_ly<F: std::future::Future>(ten: Arc<TenNha>, goi: F) -> F::Output {
    TEN_LUOT.scope(ten, goi).await
}

pub(super) fn ten_luot() -> Option<Arc<TenNha>> {
    TEN_LUOT.try_with(Arc::clone).ok()
}

/// Bảng nhãn của một lượt hỏi. Sống đúng một lượt, không ghi ra đâu.
#[derive(Default, Clone)]
pub struct Bang {
    /// Bộ khớp dùng chung, còn nhãn và giá trị thật chỉ thuộc lượt này.
    ten_nha: Option<Arc<TenNha>>,
    /// Mẫu khớp và cờ cho biết giá trị khớp đang ở dạng đã thoát ký tự JSON.
    rieng: Vec<(Regex, bool)>,
    /// nhãn → giá trị thật.
    that: BTreeMap<String, String>,
    dem: BTreeMap<&'static str, usize>,
}

impl Bang {
    /// `rieng`: các cụm chủ nhà khai, khớp không phân biệt hoa thường.
    pub fn moi(rieng: &[String]) -> Self {
        let mut ds = Vec::new();
        for s in rieng.iter().map(|s| s.trim()).filter(|s| !s.is_empty()) {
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
            RegexBuilder::new(&regex::escape(&s)).case_insensitive(true).build().ok().map(|r| (r, thoat))
        }).collect();
        Self { rieng, ..Self::default() }
    }

    pub(super) fn voi_ten(mut self, ten: Option<Arc<TenNha>>) -> Self {
        self.ten_nha = ten;
        self
    }

    pub fn trong(&self) -> bool {
        self.that.is_empty()
    }

    /// Số chỗ đã che theo loại, để báo cho người dùng mà không lộ giá trị.
    pub fn dem(&self) -> Value {
        json!(self.dem)
    }

    fn nhan(&mut self, loai: &'static str, that: &str) -> String {
        if let Some((n, _)) = self.that.iter().find(|(n, v)| *v == that && n.starts_with(loai)) {
            return format!("[[{n}]]");
        }
        let so = self.dem.entry(loai).or_default();
        *so += 1;
        let n = format!("{loai}_{so}");
        self.that.insert(n.clone(), that.to_string());
        format!("[[{n}]]")
    }

    pub fn che(&mut self, s: &str) -> String {
        let mut ra = match self.ten_nha.clone() {
            Some(ten) => ten.che(self, s),
            None => s.to_string(),
        };
        for (r, thoat) in self.rieng.clone() {
            ra = thay(&r, &ra, |c| {
                let khop = c.get(0)?.as_str();
                if thoat {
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
            |c| {
                let (loai, m) = LOAI.iter().chain(&["SO"]).find_map(|l| Some((*l, c.name(l)?)))?;
                let loai = xac_nhan(loai, m.as_str())?;
                let that = m.as_str();
                let ca = c.get(0)?;
                let truoc = &ca.as_str()[..m.start() - ca.start()];
                Some(format!("{truoc}{}", self.nhan(loai, that)))
            },
            1,
        )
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

    /// Điền lại mọi chuỗi trong một câu trả lời trọn. Chuỗi nào tự nó là JSON (đối số công cụ, câu trả lời khi khách xin
    /// `response_format`) thì giá trị điền vào phải thoát ký tự, không thì dấu nháy hay xuống dòng trong giá trị làm hỏng JSON.
    pub fn dien_gia_tri(&self, v: &mut Value) {
        match v {
            Value::String(s) => *s = self.dien(s, la_json_trong_chuoi(s)),
            Value::Array(a) => a.iter_mut().for_each(|x| self.dien_gia_tri(x)),
            Value::Object(o) => {
                for (k, x) in o {
                    match x {
                        // Đối số công cụ luôn là JSON viết trong chuỗi, kể cả khi mô hình viết hỏng.
                        Value::String(s) if k == "arguments" => *s = self.dien(s, true),
                        _ => self.dien_gia_tri(x),
                    }
                }
            }
            _ => {}
        }
    }
}

/// Chuỗi là JSON (đối tượng hoặc mảng) khi còn nhãn: nhãn chỉ nằm trong chuỗi JSON nên parse được trước khi điền.
fn la_json_trong_chuoi(s: &str) -> bool {
    s.trim_start().starts_with(['{', '[']) && serde_json::from_str::<Value>(s).is_ok_and(|v| v.is_object() || v.is_array())
}

/// Xoá hẳn khoá, mật khẩu, số thẻ, số căn cước khỏi chữ sắp cất lâu dài. Email, số điện thoại để nguyên: người ta hay nhờ nhớ hộ.
pub(crate) fn an_bi_mat(s: &str) -> String {
    let che = |c: &Captures<'_>| {
        let (loai, m) = LOAI.iter().chain(&["SO"]).find_map(|l| Some((*l, c.name(l)?)))?;
        matches!(xac_nhan(loai, m.as_str())?, "KHOA_RIENG" | "MAT_KHAU" | "THE" | "CCCD" | "KHOA").then_some(())?;
        let ca = c.get(0)?;
        Some(format!("{}[đã ẩn]", &ca.as_str()[..m.start() - ca.start()]))
    };
    thay(&MAU, s, che, 1)
}

/// Như `replace_all`, nhưng `f` trả `None` thì giữ nguyên; `bien` = 1 thì chỗ khớp phải đứng riêng (không dính chữ hay số hai bên).
fn thay(r: &Regex, s: &str, mut f: impl FnMut(&Captures<'_>) -> Option<String>, bien: usize) -> String {
    let mut ra = String::with_capacity(s.len());
    let mut i = 0;
    for c in r.captures_iter(s) {
        let Some(m) = c.get(0) else { continue };
        let dinh = |x: Option<char>| x.is_some_and(char::is_alphanumeric);
        // Chữ nằm trong một chuỗi JSON («…\n0912…»): chữ cái ngay trước là nửa sau của dấu xuống dòng, không phải chữ dính vào.
        let mut truoc = s[..m.start()].chars().rev();
        let dinh_truoc = dinh(truoc.next()) && !(truoc.next() == Some('\\') && s[..m.start()].ends_with(['n', 'r', 't', 'f', 'b']));
        let dung_rieng = !dinh_truoc && !dinh(s[m.end()..].chars().next());
        if (bien == 0 || dung_rieng) && let Some(moi) = f(&c) {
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
        Self { bang, giu: BTreeMap::new(), khuon: Value::Null, noi_dung_json }
    }

    fn mot_chuoi(&mut self, khoa: (u64, String), s: &mut String, het: bool) {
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

    /// Đuôi còn giữ mà câu đã hết: đuôi đó không phải nhãn, trả nguyên văn.
    fn xa(&mut self) -> String {
        let mut ra = String::new();
        for ((chon, duong), du) in std::mem::take(&mut self.giu) {
            let mut v = Value::String(du);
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

    /// Một hay nhiều sự kiện SSE trọn vẹn.
    pub fn khuc(&mut self, b: &[u8]) -> Vec<u8> {
        let mut ra = String::new();
        for dong in String::from_utf8_lossy(b).split_inclusive('\n') {
            let Some(than) = dong.strip_prefix("data:").map(str::trim) else {
                ra.push_str(dong);
                continue;
            };
            let Ok(mut v) = serde_json::from_str::<Value>(than) else {
                ra.push_str(&self.xa());
                ra.push_str(dong);
                continue;
            };
            let mut het = v.get("error").is_some();
            for c in v.get_mut("choices").and_then(Value::as_array_mut).into_iter().flatten() {
                let i = c["index"].as_u64().unwrap_or(0);
                het |= !c["finish_reason"].is_null();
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
            if het {
                ra.push_str(&self.xa());
            }
            ra.push_str(&format!("data: {v}\n"));
        }
        ra.into_bytes()
    }

    /// Nguồn đóng luồng mà không báo hết.
    pub fn ket(&mut self) -> Vec<u8> {
        self.xa().into_bytes()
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
    fn ten_nha_lay_tu_du_lieu_khop_dai_truoc_va_dien_nguyen_van() {
        let thiet_bi = json!([
            {"ten": "Đèn Qzạ", "khu": "Vùng Xqớ"},
            {"ten": "Đèn Qzạ Tím", "khu": "Bếp"},
            {"ten": "Đèn", "khu": "Trống"},
            {"ten": "Q", "khu": "Z"}
        ]);
        let ten = TenNha::gom(
            thiet_bi.as_array().expect("danh sách").iter().filter_map(Value::as_object),
            ["Zqễ"],
            ["Hồ Xqạ"],
            ["Vqư"],
            ["Nhà Kqẫ", "Ngõ Tqố"],
        );
        let mut b = Bang::moi(&[]).voi_ten(Some(Arc::new(ten)));
        let cau = "ĐÈN QZẠ TÍM, den qza, vung xqo, Zqễ, ho xqa, VQU, nha kqa, Ngõ Tqố";
        let da = b.che(cau);
        assert_eq!(da, "[[TEN_NHA_1]], [[TEN_NHA_2]], [[TEN_NHA_3]], [[TEN_NHA_4]], [[TEN_NHA_5]], [[TEN_NHA_6]], [[TEN_NHA_7]], [[TEN_NHA_8]]");
        assert_eq!(b.dien(&da, false), cau);
        assert_eq!(b.dem(), json!({"TEN_NHA": 8}));
        for s in ["Trống Đèn Bếp Q Z", "azqễ zqễa _zqễ zqễ_ zqễ9", "đèn qzạx", "Xqạ"] {
            assert_eq!(b.che(s), s);
        }
        let roi = "Zqe\u{0302}\u{0303}";
        let da = b.che(roi);
        assert_eq!(da, "[[TEN_NHA_9]]");
        assert_eq!(b.dien(&da, false), roi);
        assert_eq!(Bang::moi(&[]).che(cau), cau);
    }

    #[test]
    fn dem_ten_doi_theo_phien_ban_va_khong_dung_ban_cu_khi_doc_hong() {
        let mut dem = DemTen::default();
        let a = dem.lay(1, || Ok::<_, ()>(TenNha::gom([], ["Zqễ"], [], [], []))).expect("lần đầu");
        let b = dem.lay(1, || Err(())).expect("dùng lại");
        assert!(Arc::ptr_eq(&a, &b));
        assert!(dem.lay(2, || Err(())).is_err());
        let c = dem.lay(2, || Ok::<_, ()>(TenNha::gom([], ["Vqư"], [], [], []))).expect("bản mới");
        assert!(!Arc::ptr_eq(&a, &c));
        let mut bang = Bang::moi(&[]).voi_ten(Some(c));
        assert_eq!(bang.che("Zqễ Vqư"), "Zqễ [[TEN_NHA_1]]");
    }

    #[test]
    fn khop_ba_nghin_ten_duoi_nam_muoi_mili_giay() {
        let ds: Vec<String> = (0..3000).map(|i| format!("Vùng Qzạ{i}")).collect();
        let mut dem = DemTen::default();
        let ten = dem.lay(1, || Ok::<_, ()>(TenNha::gom([], [], [], [], ds.iter().map(String::as_str)))).expect("gom tên");
        let mut b = Bang::moi(&[]).voi_ten(Some(ten));
        let _ = b.che("khởi động mẫu cấu trúc");
        let cau = "Vùng Qzạ0, vung qza1500, VÙNG QZẠ2999";
        let luc = std::time::Instant::now();
        let da = b.che(cau);
        let mat = luc.elapsed();
        assert_eq!(da, "[[TEN_NHA_1]], [[TEN_NHA_2]], [[TEN_NHA_3]]");
        assert_eq!(b.dien(&da, false), cau);
        assert!(mat < std::time::Duration::from_millis(50), "{mat:?}");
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
    fn ten_nha_trong_doi_so_va_luong_bi_cat_van_dien_dung() {
        let ten = "Vùng \"Qzạ\"";
        let ds = TenNha::gom([], [], [], [], [ten]);
        let mut b = Bang::moi(&[]).voi_ten(Some(Arc::new(ds)));
        let vao = json!({"noi": ten}).to_string();
        let da = b.che(&vao);
        assert_eq!(da, json!({"noi": "[[TEN_NHA_1]]"}).to_string());
        let mut v = json!({"function": {"arguments": da}});
        b.dien_gia_tri(&mut v);
        assert_eq!(v["function"]["arguments"], vao);
        let mut l = DienLuong::moi(b);
        let mut ra = Vec::new();
        for c in da.chars() {
            let v = json!({"choices": [{"index": 0, "delta": {"tool_calls": [
                {"index": 0, "function": {"arguments": c.to_string()}}
            ]}}]});
            ra.extend(l.khuc(format!("data: {v}\n\n").as_bytes()));
        }
        ra.extend(l.ket());
        assert_eq!(chu(&ra, "/choices/0/delta/tool_calls/0/function/arguments"), vao);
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
