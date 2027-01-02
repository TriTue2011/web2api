//! Tải một trang công khai rồi rút phần chữ chính.
//!
//! Mỗi chặng chuyển hướng là một lượt kiểm địa chỉ mới (phân giải lại, ghim IP), vì trang công khai chuyển được sang địa chỉ trong
//! nhà. Câu lỗi là câu cố định: không kèm địa chỉ hay chữ của trang, vì câu lỗi vào nhật ký và tới AI mà không có cờ «chữ từ ngoài».

use std::sync::LazyLock;
use std::time::Duration;

use mail_parser::decoders::charsets::map::charset_decoder;
use mail_parser::decoders::html::add_html_token;
use regex::Regex;
use reqwest::Url;
use reqwest::header::{ACCEPT, ACCEPT_LANGUAGE, CONTENT_ENCODING, CONTENT_TYPE, LOCATION, USER_AGENT};

use super::{CachGoi, LoiGoi, PhamVi, khach_http, phan_loai_loi};

const CHANG_TOI_DA: usize = 5;
pub(super) const TRAN_BYTE: usize = 3 << 20;
/// Tính cho cả lượt: phân giải tên miền, chuyển hướng, đọc thân và rút chữ.
const HET_GIO: Duration = Duration::from_secs(20);
/// Thẻ lồng sâu hơn thì không theo dõi nữa (trình duyệt cũng dừng ở 512).
const LONG_TOI_DA: usize = 512;
/// Phần thân bài ngắn hơn thì coi như chưa phải thân bài.
const CHINH_IT_NHAT: usize = 200;

pub(super) struct Trang {
    /// Địa chỉ sau khi theo chuyển hướng.
    pub url: String,
    pub tieu_de: String,
    pub chu: String,
}

pub(super) struct Tho {
    pub url: Url,
    /// HTML hoặc XML, tức còn thẻ.
    pub co_the: bool,
    /// XML/XHTML: thẻ viết `<x/>` là tự đóng thật, khác HTML thường.
    pub xml: bool,
    pub chu: String,
}

/// Bỏ ký tự điều khiển và ký tự vô hình (chỗ giấu lời ra lệnh mà người đọc không thấy), giữ xuống dòng.
pub(super) fn sach_chu(s: &str) -> String {
    static VO_HINH: LazyLock<Option<Regex>> =
        LazyLock::new(|| Regex::new(r"[\p{Cf}\p{Cc}\x{034F}\x{FE00}-\x{FE0F}\x{E0100}-\x{E01EF}&&[^\n]]").ok());
    VO_HINH.as_ref().map_or_else(String::new, |mau| mau.replace_all(&s.replace('\t', " "), "").trim().to_string())
}

fn cau(e: LoiGoi) -> String {
    format!("Không mở được trang: {}.", e.cau())
}

/// Tải `url` (thiếu `https://` thì tự thêm) thành chữ, theo chuyển hướng tối đa [`CHANG_TOI_DA`] chặng.
pub(super) async fn tai(url: &str, cho_phep_loopback: bool) -> Result<Tho, String> {
    tokio::time::timeout(HET_GIO, tai_het(url.trim(), cho_phep_loopback)).await.unwrap_or_else(|_| Err(cau(LoiGoi::HetGio)))
}

fn du_dia_chi(url: &str) -> String {
    let dau = url.split(['/', '?', '#']).next().unwrap_or("");
    if dau.ends_with(':') && url[dau.len()..].starts_with("//") {
        url.to_string()
    } else {
        format!("https://{url}")
    }
}

async fn tai_het(url: &str, cho_phep_loopback: bool) -> Result<Tho, String> {
    let cach = CachGoi { cho_phep_loopback, pham_vi: PhamVi::Internet, kiem_tls: true, het_gio: HET_GIO, tran_byte: TRAN_BYTE };
    let mut dich = du_dia_chi(url);
    for _ in 0..=CHANG_TOI_DA {
        if Url::parse(&dich).is_ok_and(|u| !u.username().is_empty() || u.password().is_some()) {
            return Err("Không mở địa chỉ có kèm tên đăng nhập hoặc mật khẩu.".into());
        }
        let (khach, u) = khach_http(cach, &dich).await.map_err(cau)?;
        let mut tra = khach
            .get(u.clone())
            .header(USER_AGENT, "Mozilla/5.0 (compatible; web2api)")
            .header(ACCEPT, "text/html,application/xhtml+xml,text/plain;q=0.9,*/*;q=0.5")
            .header(ACCEPT_LANGUAGE, "vi,en;q=0.7")
            .send()
            .await
            .map_err(|e| cau(phan_loai_loi(&e)))?;
        let ma = tra.status().as_u16();
        if matches!(ma, 301 | 302 | 303 | 307 | 308) {
            let toi = tra.headers().get(LOCATION).and_then(|v| std::str::from_utf8(v.as_bytes()).ok()).and_then(|l| u.join(l).ok());
            dich = toi.ok_or("Trang chuyển hướng tới địa chỉ không hợp lệ.")?.into();
            continue;
        }
        if !tra.status().is_success() {
            return Err(format!("Trang trả lời HTTP {ma}."));
        }
        let dau = |k| tra.headers().get(k).and_then(|v| v.to_str().ok()).unwrap_or("").to_ascii_lowercase();
        let (kieu, nen) = (dau(CONTENT_TYPE), dau(CONTENT_ENCODING));
        let loai = kieu.split(';').next().unwrap_or("").trim();
        let co_the = matches!(loai, "" | "text/html") || loai.ends_with("xml");
        if !(co_the || loai.starts_with("text/") || loai == "application/json") {
            return Err("Địa chỉ này là một tệp, không phải trang có chữ để đọc.".into());
        }
        if !matches!(nen.as_str(), "" | "identity") {
            return Err("Trang gửi dạng nén, chưa đọc được.".into());
        }
        if tra.content_length().is_some_and(|n| n > TRAN_BYTE as u64) {
            return Err(cau(LoiGoi::QuaLon));
        }
        let mut than = Vec::new();
        while let Some(khuc) = tra.chunk().await.map_err(|e| cau(phan_loai_loi(&e)))? {
            if than.len() + khuc.len() > TRAN_BYTE {
                return Err(cau(LoiGoi::QuaLon));
            }
            than.extend_from_slice(&khuc);
        }
        let chu = giai_bang_ma(&than, &kieu).ok_or("Địa chỉ này là một tệp, không phải trang có chữ để đọc.")?;
        return Ok(Tho { url: u, co_the, xml: loai.ends_with("xml"), chu });
    }
    Err("Trang chuyển hướng quá nhiều lần.".into())
}

/// Tải rồi rút chữ chính.
pub(super) async fn doc(url: &str, cho_phep_loopback: bool) -> Result<Trang, String> {
    let han = tokio::time::Instant::now() + HET_GIO;
    let t = tokio::time::timeout_at(han, tai_het(url.trim(), cho_phep_loopback)).await.map_err(|_| cau(LoiGoi::HetGio))??;
    rut_chu(t, han).await
}

async fn rut_chu(t: Tho, han: tokio::time::Instant) -> Result<Trang, String> {
    // Trang vài MB mất cả trăm mili giây: không giữ luồng của máy chủ.
    let mut viec = tokio::task::spawn_blocking(move || {
        let (tieu_de, chu) = if t.co_the { chu_chinh_dang(&t.chu, t.xml) } else { (String::new(), t.chu) };
        let chu = sach_chu(&chu);
        if chu.is_empty() {
            return Err("Mở được trang nhưng không có chữ để đọc: có thể trang toàn ảnh hoặc cần chạy JavaScript.".into());
        }
        Ok(Trang { url: t.url.into(), tieu_de: super::sach(&sach_chu(&tieu_de), 300), chu })
    });
    match tokio::time::timeout_at(han, &mut viec).await {
        Ok(kq) => kq.map_err(|_| "Không rút được chữ của trang.")?,
        Err(_) => {
            viec.abort();
            Err(cau(LoiGoi::HetGio))
        }
    }
}

/// Bảng mã theo BOM, đầu trả lời, rồi thẻ `<meta>`; không rõ thì coi là UTF-8.
fn giai_bang_ma(than: &[u8], kieu: &str) -> Option<String> {
    // Nhận chữ ký tệp trước khi giải mã, kể cả khi toàn bộ thân là ASCII.
    if than.starts_with(b"!<arch>\n") || than.starts_with(b"%!PS") {
        return None;
    }
    let nhan = |s: &str| {
        let sau = s.split_once("charset=")?.1.trim_start_matches(['"', '\'', ' ']);
        Some(sau.split(|c: char| !(c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))).next()?.to_ascii_lowercase()).filter(|m| !m.is_empty())
    };
    let (ma, than) = if let Some(con) = than.strip_prefix(b"\xFF\xFE") {
        (Some("utf-16le".to_string()), con)
    } else if let Some(con) = than.strip_prefix(b"\xFE\xFF") {
        (Some("utf-16be".to_string()), con)
    } else if than.starts_with(b"\xEF\xBB\xBF") {
        (None, than)
    } else {
        let ma = nhan(&kieu.to_ascii_lowercase()).or_else(|| {
            let loai = kieu.split(';').next()?.trim();
            if !loai.is_empty() && !loai.eq_ignore_ascii_case("text/html") && !loai.eq_ignore_ascii_case("application/xhtml+xml") {
                return None;
            }
            let dau = String::from_utf8_lossy(&than[..than.len().min(2048)]).to_ascii_lowercase();
            // HTML khai UTF-16 bằng thẻ meta viết bằng ASCII thì đọc theo UTF-8.
            dau.split("<meta").skip(1).find_map(|the| nhan(the.split('>').next()?))
                .filter(|m| !matches!(m.as_str(), "utf-16" | "utf-16le" | "utf-16be" | "utf16" | "utf16le" | "utf16be"))
        });
        (ma, than)
    };
    let utf8 = || {
        let chu = String::from_utf8_lossy(than);
        if matches!(&chu, std::borrow::Cow::Owned(_)) {
            // Cho qua lỗi lẻ, không biến thân nhị phân thành một trang chữ.
            let hong = than.utf8_chunks().filter(|k| !k.invalid().is_empty()).count();
            if hong > (than.len() / 100).max(1) || !chu.chars().any(char::is_alphanumeric) {
                return None;
            }
        }
        Some(chu.into_owned())
    };
    let chu = match ma.as_deref() {
        Some(m @ ("utf-16" | "utf-16le" | "utf-16be" | "utf16" | "utf16le" | "utf16be")) => {
            let mut cap = than.chunks_exact(2);
            let so = cap.by_ref().map(|b| {
                if m.ends_with("be") { u16::from_be_bytes([b[0], b[1]]) } else { u16::from_le_bytes([b[0], b[1]]) }
            });
            let chu = char::decode_utf16(so).collect::<Result<String, _>>().ok()?;
            if !cap.remainder().is_empty() {
                return None;
            }
            chu
        }
        None | Some("utf-8" | "utf8") => utf8()?,
        Some(m) => match charset_decoder(m.as_bytes()) {
            Some(giai) => giai(than),
            None => utf8()?,
        },
    };
    // Kiểm ký tự sau khi giải mã: byte 0 là bình thường trong UTF-16.
    if chu.chars().any(|c| c == '\0' || (kieu.is_empty() && c.is_control() && !c.is_whitespace())) {
        return None;
    }
    Some(chu)
}

struct The {
    ten: String,
    dong: bool,
    /// Viết `<x/>`.
    tu_dong: bool,
    /// Trang tự khai là không hiện cho người xem.
    an: bool,
    /// Vị trí ngay sau dấu `>`.
    het: usize,
}

/// Đọc thẻ bắt đầu ở `i` (chữ `<`). `None` khi hết trang mà thẻ chưa đóng.
fn doc_the(h: &str, i: usize) -> Option<The> {
    let b = h.as_bytes();
    let toi = |mut j: usize, dung: fn(u8) -> bool| {
        while j < b.len() && !dung(b[j]) {
            j += 1;
        }
        j
    };
    let dong = b.get(i + 1) == Some(&b'/');
    let dau = i + 1 + usize::from(dong);
    let mut j = toi(dau, |c| c.is_ascii_whitespace() || matches!(c, b'/' | b'>'));
    let ten = h[dau..j].to_ascii_lowercase();
    let mut an = false;
    loop {
        j = toi(j, |c| !(c.is_ascii_whitespace() || c == b'/'));
        if *b.get(j)? == b'>' {
            return Some(The { ten, dong, tu_dong: b[j - 1] == b'/', an, het: j + 1 });
        }
        // Tên thuộc tính có ít nhất một ký tự, kể cả khi trang viết hỏng thành `<a =x>`.
        let k = j;
        j = toi(j + 1, |c| c.is_ascii_whitespace() || matches!(c, b'/' | b'>' | b'='));
        let thuoc_tinh = &b[k..j];
        let bang = toi(j, |c| !c.is_ascii_whitespace());
        let mut gia_tri: &[u8] = b"";
        if b.get(bang) == Some(&b'=') {
            let v = toi(bang + 1, |c| !c.is_ascii_whitespace());
            let q = *b.get(v)?;
            if matches!(q, b'"' | b'\'') {
                let het = v + 1 + b[v + 1..].iter().position(|c| *c == q)?;
                (gia_tri, j) = (&b[v + 1..het], het + 1);
            } else {
                j = toi(v, |c| c.is_ascii_whitespace() || c == b'>');
                gia_tri = &b[v..j];
            }
        }
        an |= match thuoc_tinh.to_ascii_lowercase().as_slice() {
            b"hidden" => true,
            b"aria-hidden" => gia_tri.eq_ignore_ascii_case(b"true"),
            b"style" => {
                let s: String = gia_tri.iter().filter(|c| !c.is_ascii_whitespace()).map(|c| char::from(c.to_ascii_lowercase())).collect();
                s.contains("display:none") || s.contains("visibility:hidden")
            }
            _ => false,
        };
    }
}

/// Vị trí của `</ten` đầu tiên từ `i`.
fn tim_dong(h: &str, i: usize, ten: &str) -> Option<usize> {
    let b = h.as_bytes();
    let mut j = i;
    loop {
        j += h.get(j..)?.find("</")?;
        let het = j + 2 + ten.len();
        if b.get(j + 2..het).is_some_and(|x| x.eq_ignore_ascii_case(ten.as_bytes()))
            && b.get(het).is_some_and(|c| c.is_ascii_whitespace() || matches!(*c, b'/' | b'>'))
        {
            return Some(j);
        }
        j += 2;
    }
}

/// Giải `&amp;`, `&#7841;`… Chuỗi không phải ký hiệu thì giữ nguyên.
fn giai_ky_hieu(s: &str) -> String {
    let mut ra = String::with_capacity(s.len());
    let mut con = s;
    while let Some(i) = con.find('&') {
        ra.push_str(&con[..i]);
        con = &con[i..];
        let dai = con.bytes().skip(1).take(32).position(|c| !(c.is_ascii_alphanumeric() || c == b'#')).map_or(0, |p| p + 1);
        if dai > 1 && con.as_bytes()[dai] == b';' {
            add_html_token(&mut ra, &con.as_bytes()[..=dai], false);
            con = &con[dai + 1..];
        } else {
            ra.push('&');
            con = &con[1..];
        }
    }
    ra + con
}

/// Gom chữ: khoảng trắng liền nhau thành một, không có dòng trống.
#[derive(Default)]
struct Gom {
    chu: String,
    cach: bool,
}

impl Gom {
    fn them(&mut self, s: &str, giu_dong: bool) {
        for c in s.chars() {
            if giu_dong && c == '\n' {
                self.xuong_dong();
            } else if c.is_whitespace() {
                self.cach = true;
            } else {
                if self.cach && !self.chu.is_empty() && !self.chu.ends_with('\n') {
                    self.chu.push(' ');
                }
                self.cach = false;
                self.chu.push(c);
            }
        }
    }
    fn xuong_dong(&mut self) {
        self.cach = false;
        if !self.chu.is_empty() && !self.chu.ends_with('\n') {
            self.chu.push('\n');
        }
    }
}

const RONG: &[&str] = &["area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "source", "track", "wbr"];
/// Bên trong không phải thẻ mà là mã hoặc chữ thô.
const THO: &[&str] = &["script", "style", "title", "textarea", "iframe", "noembed", "noframes", "xmp"];
/// Không phải nội dung. KHÔNG có `form`: nhiều trang (cả trang khí tượng quốc gia) bọc toàn bộ thân trong một `<form>`.
const BO: &[&str] = &["nav", "aside", "footer", "button", "select", "svg", "noscript", "template", "dialog", "canvas", "object"];
const KHOI: &[&str] = &[
    "address", "article", "blockquote", "br", "dd", "div", "dl", "dt", "figcaption", "figure", "form", "h1", "h2", "h3", "h4", "h5", "h6", "header",
    "hr", "li", "main", "ol", "p", "pre", "section", "table", "tr", "ul", "label", "summary", "details", "fieldset", "body", "html", "head",
];
/// Thẻ được phép bỏ thẻ đóng: gặp thẻ cùng tên kế tiếp là thẻ trước tự đóng.
const TU_KET: &[&str] = &["p", "dt", "dd", "tr", "td", "th", "option"];

/// Tiêu đề và chữ chính của HTML thường: thân bài (`<article>` dài nhất) khi nó là phần đáng kể của trang, rồi `<main>`, rồi cả trang.
pub(super) fn chu_chinh(h: &str) -> (String, String) {
    chu_chinh_dang(h, false)
}

/// Như [`chu_chinh`], thêm cờ XML/XHTML để tôn trọng thẻ tự đóng `<x/>`.
fn chu_chinh_dang(h: &str, xml: bool) -> (String, String) {
    let (mut tieu_de, mut ca, mut khung, mut bai) = (String::new(), Gom::default(), Gom::default(), Gom::default());
    let mut bai_dai = Gom::default();
    // Tên thẻ đang mở, và nó có làm phần bên trong bị bỏ không.
    let mut mo: Vec<(String, bool)> = Vec::new();
    // Không quét lại ngăn thẻ khi gặp cùng thẻ đóng thừa mà chưa mở thêm thẻ.
    let mut dong_thua: Option<String> = None;
    let (mut bo, mut trong_bai, mut trong_khung, mut giu_dong) = (0usize, 0usize, 0usize, 0usize);
    let mut i = 0;
    while i < h.len() {
        let sau = &h[i..];
        let la_the = sau.starts_with('<') && sau[1..].trim_start_matches('/').starts_with(|c: char| c.is_ascii_alphabetic());
        if sau.starts_with("<!--") {
            i = sau.find("-->").map_or(h.len(), |k| i + k + 3);
            continue;
        }
        // `<![CDATA[` của XML là chữ thật.
        if let Some(cd) = sau.strip_prefix("<![CDATA[") {
            let k = cd.find("]]>").unwrap_or(cd.len());
            if bo == 0 {
                ca.them(&cd[..k], giu_dong > 0);
                if trong_khung > 0 {
                    khung.them(&cd[..k], giu_dong > 0);
                }
                if trong_bai > 0 {
                    bai.them(&cd[..k], giu_dong > 0);
                }
            }
            i = (i + 9 + k + 3).min(h.len());
            continue;
        }
        if sau.starts_with("<!") || sau.starts_with("<?") {
            i = sau.find('>').map_or(h.len(), |k| i + k + 1);
            continue;
        }
        if !la_the {
            // Dấu «<» đứng đầu mà không mở thẻ thì là chữ, nên tìm từ ký tự kế.
            let dau = sau.chars().next().map_or(1, char::len_utf8);
            let het = sau[dau..].find('<').map_or(h.len(), |k| i + dau + k);
            if bo == 0 {
                let chu = giai_ky_hieu(&h[i..het]);
                ca.them(&chu, giu_dong > 0);
                if trong_khung > 0 {
                    khung.them(&chu, giu_dong > 0);
                }
                if trong_bai > 0 {
                    bai.them(&chu, giu_dong > 0);
                }
            }
            i = het;
            continue;
        }
        let Some(t) = doc_the(h, i) else { break };
        i = t.het;
        let ten = t.ten.as_str();
        if !t.dong && THO.contains(&ten) {
            // XHTML: `<script src="app.js"/>` tự đóng thật, không nuốt phần thân phía sau.
            if t.tu_dong && (xml || ten == "title") {
                continue;
            }
            let het = tim_dong(h, i, ten).unwrap_or(h.len());
            if ten == "title" && bo == 0 && tieu_de.is_empty() {
                tieu_de = giai_ky_hieu(&h[i..het]);
            }
            i = het;
            continue;
        }
        if KHOI.contains(&ten) {
            for g in [&mut ca, &mut khung, &mut bai] {
                g.xuong_dong();
            }
        } else if matches!(ten, "td" | "th") {
            for g in [&mut ca, &mut khung, &mut bai] {
                g.cach = true;
            }
        }
        let dong_tu = if t.dong {
            if dong_thua.as_deref() == Some(ten) {
                continue;
            }
            let Some(k) = mo.iter().rposition(|m| m.0 == ten) else {
                dong_thua = Some(t.ten);
                continue;
            };
            Some(k)
        } else if ten == "li" {
            // Đóng mục trước cùng danh sách, kể cả khi còn thẻ chữ bên trong.
            mo.iter().rposition(|m| matches!(m.0.as_str(), "li" | "ul" | "ol" | "menu"))
                .filter(|&k| mo[k].0 == "li")
                .or_else(|| mo.iter().rposition(|m| KHOI.contains(&m.0.as_str()) || BO.contains(&m.0.as_str())).filter(|&k| mo[k].0 == "p"))
        } else if TU_KET.contains(&ten) && mo.last().is_some_and(|m| m.0 == ten) {
            Some(mo.len() - 1)
        } else if KHOI.contains(&ten) && !matches!(ten, "br" | "label" | "tr" | "body" | "html" | "head") {
            // Mở khối mới thì đoạn văn trước tự kết thúc, kể cả khi còn thẻ chữ bên trong.
            mo.iter().rposition(|m| m.0 == "p" || KHOI.contains(&m.0.as_str()) || BO.contains(&m.0.as_str()))
                .filter(|&k| mo[k].0 == "p")
        } else {
            None
        };
        if let Some(k) = dong_tu {
            for (ten, la_bo) in mo.drain(k..) {
                bo -= usize::from(la_bo);
                trong_khung -= usize::from(ten == "main");
                giu_dong -= usize::from(ten == "pre");
                if ten == "article" {
                    trong_bai -= 1;
                    if trong_bai == 0 {
                        let xong = std::mem::take(&mut bai);
                        if xong.chu.len() > bai_dai.chu.len() {
                            bai_dai = xong;
                        }
                    }
                }
            }
        }
        if !t.dong && !RONG.contains(&ten) && !(t.tu_dong && (xml || ten == "svg")) && mo.len() < LONG_TOI_DA {
            let la_bo = t.an || BO.contains(&ten) || (ten == "header" && trong_bai + trong_khung == 0);
            bo += usize::from(la_bo);
            trong_khung += usize::from(ten == "main");
            trong_bai += usize::from(ten == "article");
            giu_dong += usize::from(ten == "pre");
            dong_thua = None;
            mo.push((t.ten, la_bo));
        }
    }
    if bai.chu.len() > bai_dai.chu.len() {
        bai_dai = bai;
    }
    let dai = |g: &Gom| g.chu.chars().count();
    let nen = if dai(&khung) >= CHINH_IT_NHAT { khung } else { ca };
    // Trang danh sách có nhiều `<article>` ngắn: khi đó một bài không đại diện cho trang.
    let chon = if dai(&bai_dai) >= CHINH_IT_NHAT && dai(&bai_dai) * 3 >= dai(&nen) { bai_dai } else { nen };
    (tieu_de, chon.chu)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lay_chu_chinh_bo_ma_dieu_huong_va_phan_an() {
        let h = "<!DOCTYPE html><html><head><title>Giá &amp; tin</title><style>.a{}</style><script>var x='<p>mã</p>';</script></head><body>\
            <!-- ghi chú --><header>Đầu trang</header><nav><a href='/'>Trang chủ</a></nav><form id=f><h1>Tiêu&nbsp;đề</h1><p>Một   dòng\n chữ &#7841; & b<p>Đoạn hai<br>xuống\
            <div hidden>ẩn 1</div><div style=\"display : none\">ẩn 2<b>x</b></div><span aria-hidden=true>ẩn 3</span>\
            <table><tr><td>A<td>1<tr><td>B</td><td>2</td></table><pre>x = 1\ny = 2</pre><svg><text>hình</text></svg></form><footer>Chân trang</footer></body></html>";
        let (tieu_de, chu) = chu_chinh(h);
        assert_eq!(tieu_de, "Giá & tin");
        assert_eq!(chu.trim(), "Tiêu đề\nMột dòng chữ ạ & b\nĐoạn hai\nxuống\nA 1\nB 2\nx = 1\ny = 2");
    }

    #[test]
    fn het_gio_khi_cho_luong_rut_chu() {
        let may = tokio::runtime::Builder::new_current_thread().enable_time().max_blocking_threads(1).build().expect("tạo máy chạy");
        may.block_on(async {
            let (tha, cho) = std::sync::mpsc::channel::<()>();
            let (bao, san_sang) = tokio::sync::oneshot::channel();
            let giu = tokio::task::spawn_blocking(move || {
                bao.send(()).expect("báo đã giữ luồng");
                let _ = cho.recv_timeout(Duration::from_secs(5));
            });
            san_sang.await.expect("luồng đã bận");
            let t = Tho { url: Url::parse("https://a.example/").expect("địa chỉ"), co_the: true, xml: false, chu: "<p>Chữ thật</p>".into() };
            let han = tokio::time::Instant::now() + Duration::from_millis(50);
            let kq = tokio::time::timeout(Duration::from_secs(2), rut_chu(t, han)).await;
            drop(tha);
            giu.await.expect("nhả luồng");
            assert_eq!(kq.expect("phải trả lời đúng hạn").err(), Some(cau(LoiGoi::HetGio)));
        });
    }

    #[test]
    fn muc_moi_dong_muc_an_cung_danh_sach() {
        assert_eq!(chu_chinh("<ul><li hidden><span>Ẩn<li>Hiện</ul>").1.trim(), "Hiện");
        assert_eq!(chu_chinh("<ol><li hidden><b>Ẩn<ul><li>Vẫn ẩn</ul><li>Hiện</ol>").1.trim(), "Hiện");
    }

    #[test]
    fn mo_khoi_moi_tu_dong_doan_an() {
        assert_eq!(chu_chinh("<div><p hidden>Ẩn<div>Nội dung</div></div>").1.trim(), "Nội dung");
        assert_eq!(chu_chinh("<p hidden><span>Ẩn<section>Hiện</section>").1.trim(), "Hiện");
        assert_eq!(chu_chinh("<p hidden>Ẩn<br>Vẫn ẩn</p><div>Hiện</div>").1.trim(), "Hiện");
        assert_eq!(chu_chinh("<div hidden><p>Ẩn<div>Vẫn ẩn</div></div><p>Hiện").1.trim(), "Hiện");
    }

    #[test]
    fn uu_tien_than_bai_dai_nhat_roi_main() {
        let dai = "Nội dung thật. ".repeat(40);
        let the = "<article>Bài gợi ý</article>".repeat(5);
        let (_, chu) = chu_chinh(&format!("<body>Quảng cáo<main>Khung<article>{dai}</article></main>{the}</body>"));
        assert!(chu.starts_with("Nội dung thật.") && !chu.contains("Khung") && !chu.contains("gợi ý"), "{chu}");
        // Trang danh sách: mỗi thẻ một bài ngắn, không được lấy một bài làm cả trang.
        let muc: String = (0..9).map(|n| format!("<article>Tin số {n}: {}</article>", "chữ ".repeat(60))).collect();
        let (_, chu) = chu_chinh(&format!("<body>Bên<main>{muc}</main></body>"));
        assert!(chu.contains("Tin số 0") && chu.contains("Tin số 8") && !chu.contains("Bên"), "{chu}");
    }

    #[test]
    fn trang_hong_khong_treo_khong_vo() {
        for h in ["", "<", "a < b", "<a", "<a href=\"x", "<a =x>c", "</", "</>", "&", "&#xZZ;", "&amp", "<script>x", "é<é>", "<!--", "<![CDATA[x", "<p/", "<a b='", "ạ"] {
            chu_chinh(h);
        }
        assert_eq!(chu_chinh("a < b &khong; &#99999999999; ạ<b>c</b>").1, "a < b &khong; &#99999999999; ạc");
        let luc = std::time::Instant::now();
        for mau in ["<b><i></u>", "<div>", "<a \"", "&", "<!", "</script"] {
            chu_chinh(&mau.repeat(TRAN_BYTE / mau.len()));
        }
        assert!(luc.elapsed() < Duration::from_secs(20), "{:?}", luc.elapsed());
    }

    #[test]
    fn dia_chi_thieu_giao_thuc_co_lien_ket_long() {
        assert_eq!(du_dia_chi("a.example/a?u=https://b.example"), "https://a.example/a?u=https://b.example");
        assert_eq!(du_dia_chi("a.example:8443/x"), "https://a.example:8443/x");
        assert_eq!(du_dia_chi("http://a.example/x"), "http://a.example/x");
        assert_eq!(du_dia_chi("file:///x"), "file:///x");
    }

    #[test]
    fn the_dong_phai_dung_ten_va_giu_cdata_trong_than_bai() {
        assert_eq!(chu_chinh("<script>x</script-phu>mã còn lại</SCRIPT ><p>Chữ</p>").1.trim(), "Chữ");
        for ten in ["main", "article"] {
            let h = format!("Ngoài<{ten}>{}<![CDATA[Chữ & thật]]></{ten}>", "ạ".repeat(250));
            let chu = chu_chinh(&h).1;
            assert!(chu.contains("Chữ & thật") && !chu.contains("Ngoài"), "{chu}");
        }
    }

    #[test]
    fn utf16_va_than_nhi_phan() {
        for be in [false, true] {
            let than: Vec<u8> = "\u{feff}Chữ thật".encode_utf16().flat_map(|n| if be { n.to_be_bytes() } else { n.to_le_bytes() }).collect();
            assert_eq!(giai_bang_ma(&than, "").as_deref(), Some("Chữ thật"));
            let kieu = if be { "text/plain; charset=utf-16be" } else { "text/plain; charset=utf-16le" };
            assert_eq!(giai_bang_ma(&than[2..], kieu).as_deref(), Some("Chữ thật"));
            assert!(giai_bang_ma(&than[..than.len() - 1], kieu).is_none());
        }
        assert!(giai_bang_ma(b"\x89PNG\xff", "").is_none());
        assert!(giai_bang_ma(b"abc\x01\x02", "").is_none());
        assert!(giai_bang_ma(b"a\0b", "text/plain").is_none());
    }

    #[test]
    fn tieu_de_tu_dong_khong_nuot_than_xml() {
        let (ten, chu) = chu_chinh("<?xml version=\"1.0\"?><tin><title/><noi_dung>Chữ thật</noi_dung></tin>");
        assert!(ten.is_empty());
        assert_eq!(chu.trim(), "Chữ thật");
    }

    #[test]
    fn xhtml_the_tho_tu_dong_khong_nuot_than_bai() {
        let h = "<html><head><script src=\"app.js\"/><style src=\"x.css\"/></head><body><div hidden=\"true\"/><p>Chữ thật của bài viết</p></body></html>";
        assert_eq!(chu_chinh_dang(h, true).1.trim(), "Chữ thật của bài viết");
        // HTML thường thì `<script/>` vẫn là thẻ script mở, phần sau là mã cho tới `</script>`.
        assert!(chu_chinh("<script src=\"app.js\"/><p>Chữ thật</p>").1.trim().is_empty());
    }

    #[tokio::test]
    async fn doc_xhtml_co_the_tho_tu_dong() {
        let nghe = tokio::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0)).await.expect("mở cổng");
        let url = format!("http://{}/", nghe.local_addr().expect("cổng"));
        let app = axum::Router::new().fallback(|| async {
            (
                [(axum::http::header::CONTENT_TYPE, "application/xhtml+xml; charset=utf-8")],
                r#"<html><head><script src="app.js"/><style/></head><body><p>Chữ thật của bài viết</p></body></html>"#,
            )
        });
        let may = tokio::spawn(async move { axum::serve(nghe, app).await });
        let trang = doc(&url, true).await.expect("đọc XHTML");
        may.abort();
        assert_eq!(trang.chu, "Chữ thật của bài viết");
    }

    #[test]
    fn giu_chu_khi_hong_mot_byte_va_khong_doc_meta_trong_van_ban() {
        for kieu in ["", "text/plain", "text/html; charset=utf-8"] {
            assert_eq!(giai_bang_ma(b"abc\xffxyz", kieu).as_deref(), Some("abc�xyz"));
        }
        let chu = "Ví dụ <meta charset=\"iso-8859-1\"> trong văn bản tiếng Việt.";
        assert_eq!(giai_bang_ma(chu.as_bytes(), "text/plain").as_deref(), Some(chu));
        assert!(giai_bang_ma(b"\xff\x81\xff\x82", "text/plain").is_none());
    }

    #[test]
    fn khong_giai_utf16_chi_vi_the_meta() {
        for ma in ["utf-16", "UTF-16LE", "utf-16be", "utf16"] {
            for chu in ["ABC", "Chữ thật"] {
                let h = format!("<meta charset=\"{ma}\"><p>{chu}</p>");
                assert_eq!(giai_bang_ma(h.as_bytes(), "text/html").as_deref(), Some(h.as_str()));
            }
        }
    }

    #[test]
    fn bang_ma_va_ky_tu_vo_hinh() {
        assert_eq!(giai_bang_ma(b"caf\xe9", "text/html; charset=ISO-8859-1").as_deref(), Some("café"));
        assert_eq!(giai_bang_ma(b"<meta charset=\"iso-8859-1\">\xe9", "text/html").as_deref(), Some("<meta charset=\"iso-8859-1\">é"));
        assert_eq!(giai_bang_ma("\u{feff}ạ".as_bytes(), "text/html; charset=iso-8859-1").as_deref(), Some("\u{feff}ạ"));
        assert_eq!(giai_bang_ma("ạ".as_bytes(), "text/html; charset=la-hoac").as_deref(), Some("ạ"));
        assert_eq!(sach_chu("\u{feff}a\u{200b}b\u{202e}\tc\r\nd\u{e0041} "), "ab c\nd");
    }
}
