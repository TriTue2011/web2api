//! doc-viettat — đổi số, đơn vị, viết tắt, công thức thành chữ để máy đọc thành tiếng đúng. Chỉ tính toán, không gọi mạng, không lưu gì.
//!
//! Khác bản Python ở chỗ đọc sai nghĩa hoặc bỏ sót:
//! - Đọc giờ, ngày tháng, số điện thoại có dấu cách, diện tích, giá theo đơn vị (30.000đ/kg).
//! - Số lớn đọc đủ hàng: 1.000.000.005 không thành «một tỷ năm».
//! - Dấu trừ là số âm hay gạch đầu dòng xét theo vị trí, không theo danh sách đơn vị đứng sau.
//! - Chữ hoa đọc được thành tiếng Việt (SIM) thì đọc thành tiếng, không đánh vần.
//! - Viết tắt tra một lượt với cụm dài trước (KH&CN không bị tách) và `vi_tri` tính trên chính `van_ban_doc` trả về.

use std::borrow::Cow;
use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, LazyLock};

use regex::{Captures, Regex};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use super::chu_viet_tat::{DON_VI, MO_HO, MOT_NGHIA, NGUYEN_TO, TEN_CHU, TIEN_TE, VAN_BAN, XUNG_HO};
use super::kho_tep::KhoTep;
use super::{BoiCanh, BoxFuture, ModuleRust};
use crate::quan_tri::thiet_bi::NguonThucThe;
use crate::thoi_gian::{ghi_iso_utc_secs, unix_now_secs};

const TRAN_KY_TU: usize = 20_000;
/// Danh từ đếm: số đứng trước là số lượng, không phải số mục hay ngày tháng.
const DEM_DUOC: &str = "giây|phút|giờ|tiếng|ngày|tuần|tháng|năm|tuổi|lần|người|học sinh|doanh nghiệp|triệu|tỷ|nghìn|đồng|độ|con|cái|quả|chiếc|bạn|em|nhà|hộ|bộ|căn|tầng|phòng|điểm|bước|trang|câu|bài|viên|ly|cốc|chai|gói|suất|mét|cân|ký|lít";

struct DocVietTat {
    id: String,
    tien_to: String,
    goc: Arc<std::path::PathBuf>,
}

const TRAN_CAP: usize = 500;
const TRAN_VE: usize = 80;
static SO_DAY: LazyLock<std::sync::Mutex<Vec<std::sync::Weak<std::path::PathBuf>>>> =
    LazyLock::new(|| std::sync::Mutex::new(Vec::new()));

fn tep_so(goc: &std::path::Path) -> std::path::PathBuf {
    goc.join("cach-doc.json")
}

#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
struct SoDay {
    cap: Vec<(String, String)>,
}

fn nfc(s: &str) -> String {
    icu_normalizer::ComposingNormalizerBorrowed::new_nfc().normalize(s).into_owned()
}

/// Tệp sổ hỏng thì báo lỗi, không coi là sổ trống kẻo lần ghi sau xoá sạch sổ cũ.
fn doc_so_day(goc: &std::path::Path) -> Result<BTreeMap<String, String>, String> {
    let so = KhoTep::<SoDay>::moi(tep_so(goc)).doc()?;
    Ok(so.cap.into_iter().map(|(k, v)| (nfc(&k), nfc(&v))).collect())
}

fn so_dang_dung(nha: Option<&std::path::Path>) -> Result<BTreeMap<String, String>, String> {
    let goc = SO_DAY.lock().ok().and_then(|ds| {
        let mut cac_goc = ds.iter().filter_map(std::sync::Weak::upgrade)
            .filter(|goc| nha.is_none_or(|nha| {
                // Không lấy sổ của nhà khác nằm trong thư mục con.
                goc.ancestors().find(|p| p.join("modules.json").is_file()) == Some(nha)
            }));
        let goc = cac_goc.next()?;
        cac_goc.all(|khac| khac == goc).then_some(goc)
    });
    goc.map_or_else(|| Ok(BTreeMap::new()), |goc| doc_so_day(&goc))
}

pub(super) fn dung(bc: &BoiCanh<'_>) -> Result<Arc<dyn ModuleRust>, String> {
    let goc = Arc::new(bc.thu_muc.join("doc-viet-tat"));
    if let Ok(mut ds) = SO_DAY.lock() {
        ds.retain(|g| g.strong_count() > 0);
        ds.push(Arc::downgrade(&goc));
    }
    Ok(Arc::new(DocVietTat { id: bc.id.into(), tien_to: bc.tien_to.into(), goc }))
}

/// Duyệt chữ gốc một lượt, chỉ áp luật có sẵn cho phần chưa được dạy.
fn ap_so_day(chu: &str, so: &BTreeMap<String, String>, tieng_viet: bool) -> (String, Vec<Value>, usize) {
    if so.is_empty() && !tieng_viet {
        return (chu.to_string(), Vec::new(), 0);
    }
    // Dọn trình bày và xét đầu dòng trên cả văn bản, trước khi chia đoạn.
    let mut d = Dich { t: chu.to_string(), doi: 0 };
    d.trinh_bay();
    if tieng_viet {
        d.gach_dau_dong();
    }
    if so.is_empty() {
        return chuan_hoa_doan(d);
    }
    let goc = chu;
    let chu = d.t.as_str();
    // Không cắt giữa một cụm viết tắt có sẵn khi chỉ dạy một phần của cụm.
    static CUM: LazyLock<Regex> = LazyLock::new(|| re(&format!(
        r"\b(?:{})\b",
        chon(MO_HO.iter().map(|m| m.0).chain(MOT_NGHIA.iter().map(|m| m.0))
            .filter(|k| k.contains(|c: char| !c.is_alphanumeric() && c != '_')))
    )));
    let mut cum = CUM.find_iter(chu).peekable();
    // Khoá dạy ở dạng dấu tách rời vẫn khớp văn bản đã chuẩn hoá NFC.
    let so: BTreeMap<String, String> = so.iter().map(|(k, v)| (nfc(k), nfc(v))).collect();
    let mut khoa: Vec<&String> = so.keys().filter(|k| !k.is_empty()).collect();
    khoa.sort_by_key(|k| std::cmp::Reverse(k.chars().count()));
    // Dấu tổ hợp vẫn thuộc chữ đứng trước, nên «HN» kèm dấu hỏi tổ hợp không phải trọn từ.
    let la_chu = |c: Option<char>| c.is_some_and(|c| {
        c.is_alphanumeric() || c == '_'
            || matches!(c, '\u{300}'..='\u{36f}' | '\u{1ab0}'..='\u{1aff}' | '\u{1dc0}'..='\u{1dff}' | '\u{20d0}'..='\u{20ff}' | '\u{fe20}'..='\u{fe2f}')
    });
    let mut ra = String::with_capacity(chu.len());
    let mut mo_ho = Vec::new();
    let (mut doi, mut vi_tri) = (0, 0usize);
    let (mut dau, mut i) = (0, 0);
    while i <= chu.len() {
        while cum.peek().is_some_and(|m| m.end() <= i) {
            cum.next();
        }
        let truoc = chu[..i].chars().next_back();
        let mut khop = None;
        if !la_chu(truoc) && !cum.peek().is_some_and(|m| m.start() < i) {
            for k in &khoa {
                // Khớp trước rồi mới cắt sau khoá, kẻo vị trí cắt rơi giữa một ký tự nhiều byte khi không khớp.
                if !chu[i..].starts_with(k.as_str()) {
                    continue;
                }
                // Chỉ xét trọn từ ở mép là chữ: khoá kết thúc bằng dấu («HN:») thì số ngay sau dấu vẫn là từ khác.
                let sau = chu[i + k.len()..].chars().next();
                let tron_tu = !k.chars().next_back().is_some_and(|c| la_chu(Some(c))) || !la_chu(sau);
                if tron_tu
                    && !cum.peek().is_some_and(|m| m.start() < i + k.len() && i + k.len() < m.end())
                {
                    khop = Some(*k);
                    break;
                }
            }
        }
        if khop.is_none() && let Some(c) = chu[i..].chars().next() {
            i += c.len_utf8();
            continue;
        }
        let doan = &chu[dau..i];
        // Luật có sẵn cắt trắng hai đầu; giữ khoảng ngăn cách với phần đã dạy.
        let cach = |s: &str| if s.contains('\n') { "\n" } else { " " };
        let loi = doan.trim();
        if !tieng_viet {
            // Không tự đổi số, đơn vị hay viết tắt ngoài sổ khi chưa rõ ngôn ngữ.
            ra.push_str(doan);
        } else if loi.is_empty() {
            if dau > 0 && i < chu.len() && !doan.is_empty() {
                ra.push_str(cach(doan));
                vi_tri += 1;
            }
        } else {
            if dau > 0 && doan.starts_with(char::is_whitespace) {
                ra.push_str(cach(&doan[..doan.len() - doan.trim_start().len()]));
                vi_tri += 1;
            }
            let (doc, mut ds, so_doi) = chuan_hoa_doan(Dich { t: doan.to_string(), doi: 0 });
            for m in &mut ds {
                if let Some(vt) = m["vi_tri"].as_array_mut() {
                    for v in vt {
                        if let Some(n) = v.as_u64() {
                            *v = json!(n + vi_tri as u64);
                        }
                    }
                }
            }
            mo_ho.extend(ds);
            ra.push_str(&doc);
            vi_tri += doc.chars().count();
            doi += so_doi;
            if i < chu.len() && doan.ends_with(char::is_whitespace) {
                ra.push_str(cach(&doan[doan.trim_end().len()..]));
                vi_tri += 1;
            }
        }
        let Some(k) = khop else { break };
        let doc = &so[k];
        ra.push_str(doc);
        vi_tri += doc.chars().count();
        doi += 1;
        i += k.len();
        dau = i;
    }
    if !tieng_viet && doi == 0 {
        return (goc.to_string(), Vec::new(), 0);
    }
    (ra, mo_ho, doi + d.doi)
}

// ── Số thành chữ ──

const SO: [&str; 10] = ["không", "một", "hai", "ba", "bốn", "năm", "sáu", "bảy", "tám", "chín"];

/// `du_hang`: đứng sau một hàng lớn hơn nên phải đọc cả «không trăm».
fn doc_ba_so(n: u64, du_hang: bool) -> String {
    let s = |i: u64| SO[(i % 10) as usize];
    let (tram, chuc, dv) = (n / 100, n / 10 % 10, n % 10);
    let mut ra = Vec::new();
    if tram > 0 || du_hang {
        ra.extend([s(tram), "trăm"]);
    }
    match (chuc, dv) {
        (0, 0) => {}
        (0, _) if ra.is_empty() => ra.push(s(dv)),
        (0, _) => ra.extend(["linh", s(dv)]),
        _ => {
            if chuc == 1 {
                ra.push("mười");
            } else {
                ra.extend([s(chuc), "mươi"]);
            }
            match dv {
                0 => {}
                1 if chuc > 1 => ra.push("mốt"),
                4 if chuc > 1 => ra.push("tư"),
                5 => ra.push("lăm"),
                _ => ra.push(s(dv)),
            }
        }
    }
    ra.join(" ")
}

fn doc_so(n: u64) -> String {
    if n == 0 {
        return SO[0].into();
    }
    let ty = n / 1_000_000_000;
    let mut ra = Vec::new();
    if ty > 0 {
        ra.push(format!("{} tỷ", doc_so(ty)));
    }
    for (chia, ten) in [(1_000_000, " triệu"), (1000, " nghìn"), (1, "")] {
        let nhom = n / chia % 1000;
        if nhom > 0 {
            ra.push(doc_ba_so(nhom, !ra.is_empty()) + ten);
        }
    }
    ra.join(" ")
}

fn tung_so(s: &str) -> String {
    s.chars().filter_map(|c| c.to_digit(10)).map(|c| SO[c as usize]).collect::<Vec<_>>().join(" ")
}

/// Số viết kiểu Việt: chấm chia hàng nghìn, phẩy (hoặc một dấu chấm không chia được hàng nghìn) là thập phân. `None` = để nguyên.
fn doc_so_viet(s: &str) -> Option<String> {
    let hang_nghin = |dau: char| {
        let p: Vec<&str> = s.split(dau).collect();
        (p.len() > 1 && (1..=3).contains(&p[0].len()) && p[0] != "0" && p[1..].iter().all(|x| x.len() == 3 && x.bytes().all(|b| b.is_ascii_digit())))
            .then(|| p.concat().parse().ok().map(doc_so))
            .flatten()
    };
    if s.contains('.') && let Some(x) = hang_nghin('.') {
        return Some(x);
    }
    if s.matches(',').count() > 1 {
        return hang_nghin(',');
    }
    let (nguyen, le) = s.rsplit_once([',', '.'])?;
    let nguyen = match nguyen.parse::<u64>() {
        Ok(n) => doc_so(n),
        Err(_) => doc_so_viet(nguyen)?,
    };
    if le.is_empty() || !le.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let le = match le {
        "25" => "hai lăm".into(),
        _ if le.starts_with('0') || le.len() > 2 => tung_so(le),
        _ => doc_so(le.parse().ok()?),
    };
    Some(format!("{nguyen} phẩy {le}"))
}

fn so_hoac_nguyen(s: &str) -> String {
    doc_so_viet(s).unwrap_or_else(|| s.into())
}

/// Số La Mã 1–39 viết đúng cách.
fn la_ma(s: &str) -> Option<u64> {
    let x = s.len() - s.trim_start_matches('X').len();
    let dv = ["", "I", "II", "III", "IV", "V", "VI", "VII", "VIII", "IX"].iter().position(|d| *d == &s[x..])?;
    (x <= 3 && !s.is_empty()).then_some((x * 10 + dv) as u64)
}

// ── Chữ ──

type Bang = HashMap<&'static str, &'static str>;
static M_DON_VI: LazyLock<Bang> = LazyLock::new(|| DON_VI.iter().copied().collect());
static M_TIEN: LazyLock<Bang> = LazyLock::new(|| TIEN_TE.iter().copied().collect());
static M_MOT_NGHIA: LazyLock<Bang> = LazyLock::new(|| MOT_NGHIA.iter().copied().collect());
static M_VAN_BAN: LazyLock<Bang> = LazyLock::new(|| VAN_BAN.iter().copied().collect());

fn cac_nghia(s: &str) -> Option<&'static [&'static str]> {
    MO_HO.iter().find(|(k, _)| *k == s).map(|(_, v)| *v)
}

fn danh_van(s: &str) -> String {
    let mot = |c: char| {
        let hoa = c.to_uppercase().next().unwrap_or(c);
        match TEN_CHU.iter().find(|(k, _)| *k == hoa) {
            Some((_, t)) => Some((*t).to_string()),
            None => c.is_alphanumeric().then(|| c.to_string()),
        }
    };
    s.chars().filter_map(mot).collect::<Vec<_>>().join(" ")
}

/// Âm đầu + vần không dấu hợp âm tiết tiếng Việt, từ ba chữ cái: đọc được thành tiếng (SIM, NAM) nên không đánh vần.
fn doc_thanh_tieng(s: &str) -> bool {
    static RE: LazyLock<Regex> = LazyLock::new(|| {
        re(r"^(?:NGH|NG|NH|CH|GH|GI|KH|PH|QU|TH|TR|[BCDĐGHKLMNRSTVX])(?:[AEIOUY]|AI|AO|AU|AY|EO|IA|IE|IU|OA|OE|OI|UA|UE|UI|UO|UY|IEU|OAI|UOI|UYE)(?:CH|NG|NH|[CMNPT])?$")
    });
    s.chars().count() >= 3 && RE.is_match(s)
}

fn re(s: &str) -> Regex {
    Regex::new(s).expect("mẫu cố định")
}

/// Các khoá của một bảng thành phép chọn, khoá dài đứng trước.
fn chon<'a>(khoa: impl Iterator<Item = &'a str>) -> String {
    let mut ds: Vec<&str> = khoa.collect();
    ds.sort_by_key(|k| std::cmp::Reverse(k.len()));
    ds.iter().map(|k| regex::escape(k)).collect::<Vec<_>>().join("|")
}

/// Khai mẫu dùng chung một lần dựng.
macro_rules! mau {
    ($s:expr) => {{
        static RE: LazyLock<Regex> = LazyLock::new(|| re(&$s));
        &*RE
    }};
}

/// Số tiền đứng sau ký hiệu tiền tệ, dùng chung khi phân loại dấu `$` mở khoản tiền và khi đọc tiền kèm đơn vị.
const MAU_SO_TIEN: &str = r"\d+(?:[.,]\d+)*";

fn mau_tien_truoc() -> &'static Regex {
    mau!(format!(r"(?:\A|[^\w$€£¥])([$€£¥]\s?({MAU_SO_TIEN}))"))
}

fn so_tien(t: &str, i: usize) -> Option<&str> {
    let dau = t[..i].char_indices().next_back().map_or(0, |(k, _)| k);
    // Neo ở đầu lát cắt: chỉ xét khoản tiền tại chỗ, không quét tới cuối chuỗi ở mỗi dấu `$`.
    let m = mau!(format!(r"^(?:[^\w$€£¥])?([$€£¥]\s?(?:{MAU_SO_TIEN}))")).captures(&t[dau..])?.get(1)?;
    (m.start() == i - dau).then(|| &t[i + 1..dau + m.end()])
}

/// Chỉ xét lời dẫn trong cùng câu, không lấy nhãn của số trước. Dấu chấm liền trước chữ
/// («.NET») không phải hết câu nên không cắt lời dẫn ở đó.
fn loi_dan(truoc: &str) -> &str {
    let mut dau = 0;
    for (i, c) in truoc.char_indices() {
        let sau = truoc[i + c.len_utf8()..].chars().next();
        if matches!(c, ',' | ';' | '!' | '?' | '\n')
            || c == '.' && sau.is_none_or(|s| s.is_whitespace())
        {
            dau = i + c.len_utf8();
        }
    }
    truoc[dau..]
        .trim_end_matches(|c: char| c.is_whitespace() || matches!(c, ':' | '(' | '[' | '{' | '"' | '“' | '«'))
}

fn la_phien_ban(truoc: &str) -> bool {
    mau!(r"(?i)\bphiên\s+bản\s*:?(?:\s+\.?[\p{L}\p{M}\d]+)*\z").is_match(truoc)
}

/// Sau hệ số phải là các thành phần của biểu thức, không phải lời văn giữa hai khoản tiền.
/// Tích hai biến liền nhau («xy») trong biểu thức có phép toán vẫn là công thức.
fn cong_thuc_so(nd: &str) -> bool {
    if !mau!(r"^(?:\d+(?:[.,]\d+)*|\\[a-zA-Z]+|[a-zA-Z]|[ \t()+*/=^_{}<>×÷·−-])+$").is_match(nd)
        || nd.ends_with(['+', '-', '*', '/', '=', '<', '>', '^', '_', '(', '{', '×', '÷', '·', '−'])
    {
        return false;
    }
    let sach = mau!(r"\\[a-zA-Z]+").replace_all(nd, "");
    let co_phep_toan = nd.contains(['+', '-', '*', '/', '=', '<', '>', '^', '×', '÷', '·', '−']);
    mau!(r"[a-zA-Z]+").find_iter(&sach).all(|m| m.as_str().len() < 2 || m.as_str().len() == 2 && co_phep_toan)
}

struct Dich {
    t: String,
    doi: usize,
}

impl Dich {
    /// Thay nhóm 1 của mẫu; phần khớp ngoài nhóm 1 chỉ là ngữ cảnh. Ký tự cuối của lần khớp trước được dùng lại làm ngữ cảnh cho lần
    /// sau. `f` nhận cả chuỗi gốc; trả `None` thì giữ nguyên.
    fn thay(&mut self, re: &Regex, mut f: impl FnMut(&str, &Captures<'_>) -> Option<String>) {
        let t = &self.t;
        let (mut ra, mut da_chep, mut tu) = (String::new(), 0, 0);
        while let Some(c) = re.captures_at(t, tu) {
            let m = c.get(1).expect("nhóm 1");
            if m.is_empty() {
                break;
            }
            if m.start() < da_chep {
                tu = da_chep;
                continue;
            }
            ra.push_str(&t[da_chep..m.start()]);
            match f(t, &c) {
                Some(moi) => {
                    ra.push_str(&moi);
                    self.doi += 1;
                }
                None => ra.push_str(m.as_str()),
            }
            da_chep = m.end();
            let cuoi = m.as_str().chars().next_back().map_or(0, char::len_utf8);
            tu = if da_chep - cuoi > tu { da_chep - cuoi } else { da_chep }; // luôn tiến
        }
        if da_chep > 0 {
            ra.push_str(&t[da_chep..]);
            self.t = ra;
        }
    }

    /// Thay nhóm 1 bằng nhóm 2 (bỏ dấu trình bày), hoặc bỏ hẳn khi mẫu không có nhóm 2.
    fn bo(&mut self, re: &Regex) {
        self.thay(re, |_, c| Some(c.get(2).map_or("", |m| m.as_str()).into()));
    }

    /// Dấu trình bày của câu trả lời AI: biểu tượng, Markdown, LaTeX.
    fn trinh_bay(&mut self) {
        self.bo(mau!(r"([\x{10000}-\x{10ffff}\x{2600}-\x{27bf}\x{2300}-\x{23ff}\x{2b50}-\x{2b55}\x{fe00}-\x{fe0f}\x{200d}]+)"));
        self.thay(mau!(r"(?s)(\$\$(.+?)\$\$)"), |_, c| Some(latex(&c[2])));
        // Phân loại dấu `$` mở khoản tiền trước khi ghép cặp LaTeX, bằng đúng nhận diện số tiền của `tien_don_vi`:
        // «$50 + $20» là hai khoản tiền, không ghép thành một công thức; «$E = mc^2$» vẫn là công thức thật.
        {
            let t = std::mem::take(&mut self.t);
            let b = t.as_bytes();
            let mut ra = String::with_capacity(t.len());
            let mut i = 0;
            while i < t.len() {
                if b[i] == b'$' {
                    let sau = &t[i + 1..];
                    let dong = sau.find(['$', '\n']).filter(|&j| sau.as_bytes()[j] == b'$' && j > 0);
                    if let Some(j) = dong {
                        let nd = sau[..j].trim();
                        // Xét trọn biểu thức trước khi dùng dấu mở khoản tiền làm dấu mở LaTeX.
                        if let Some(so) = so_tien(&t, i)
                            && (!cong_thuc_so(nd)
                                || sau[..j].ends_with([' ', '\t', '(']) && so_tien(&t, i + 1 + j).is_some())
                        {
                            ra.push('$');
                            ra.push_str(so);
                            i += 1 + so.len();
                            continue;
                        }
                        if nd.contains(['\\', '=', '^', '_', '+', '<', '>', '*', '{'])
                            || !nd.contains(|c: char| c.is_ascii_digit() || c == ' ')
                            || so_tien(&t, i).is_some() && cong_thuc_so(nd)
                        {
                            ra.push_str(&latex(nd));
                            self.doi += 1;
                            i += j + 2;
                            continue;
                        }
                    }
                }
                let Some(c) = t[i..].chars().next() else { break };
                ra.push(c);
                i += c.len_utf8();
            }
            self.t = ra;
        }
        self.bo(mau!(r"(?m)^([ \t]*```[^\n]*(?:\n|\z))"));
        self.thay(mau!(r"(?m)((?:^[ \t]*\|[^\n]+\|[ \t]*(?:\n|\z))+)"), |_, c| {
            let vach = mau!(r"^\|\s*:?-[-| :]*\|$");
            let dong = c[1].lines().map(str::trim).filter(|d| !vach.is_match(d));
            let o = |d: &str| d.trim_matches('|').split('|').map(str::trim).filter(|o| !o.is_empty()).collect::<Vec<_>>().join(", ");
            Some(dong.map(|d| o(d) + "\n").collect())
        });
        self.bo(mau!(r"(!?\[([^\]]+)\]\([^)]+\))"));
        self.bo(mau!(r"(\*\*([^*]+)\*\*)"));
        self.bo(mau!(r"(__([^_\n]+)__)"));
        self.bo(mau!(r"(?:\A|[^\w*])(\*([^*\s](?:[^*\n]*[^*\s])?)\*)(?:[^\w*]|\z)"));
        self.bo(mau!(r"(`([^`]+)`)"));
        self.bo(mau!(r"(?m)^(#{1,6}[ \t]+)"));
        self.bo(mau!(r"(?m)^([ \t]*>[ \t]*)"));
        self.bo(mau!(r"(?m)^([ \t]*(?:-{3,}|\*{3,}|_{3,})[ \t]*)$"));
        self.thay(mau!(r"([₀-₉]+)"), |_, c| Some(c[1].chars().filter_map(|c| char::from_digit(c as u32 - '₀' as u32, 10)).collect()));
        self.thay(mau!(r"([⁰¹²³⁴-⁹]*[⁺⁻])"), |_, c| {
            Some(c[1].chars().map(|c| match c { '⁺' => '+', '⁻' => '-', c => so_mu(c) }).collect())
        });
    }

    /// Giữ dấu âm trước số, trừ danh sách số lượng có từ chỉ loại.
    fn gach_dau_dong(&mut self) {
        self.bo(mau!(r"(?m)^([ \t]*[-–—•*+][ \t]+)"));
        if mau!(r"(?m)^[ \t]*[-–—]\S").find_iter(&self.t).count() > 1 {
            self.bo(mau!(r"(?m)^([ \t]*[-–—])[^\s\-0-9]"));
            let so_luong = mau!(r"(?m)^([ \t]*[-–—])\d+[ \t]+(?:quả|con|cái|chiếc|viên|chai|gói|suất)\b");
            // Đã chắc là danh sách (nhiều dòng gạch đầu dòng) thì một dòng số lượng cũng là mục, không phải số âm.
            if so_luong.is_match(&self.t) {
                let mut bien_dong = false;
                let mut cuoi = 0;
                self.thay(so_luong, |t, c| {
                    let dau = c.get(1)?.start();
                    if let Some(dan) = t[cuoi..dau].lines().rev().find(|d| !d.trim().is_empty()) {
                        bien_dong = mau!(r"(?i)\bbiến\s+động\b").is_match(dan);
                    }
                    cuoi = t[dau..].find('\n').map_or(t.len(), |i| dau + i);
                    (!bien_dong).then(String::new)
                });
            }
        }
        // Đứng trước số là dấu trừ khi phía trước không phải số hay chữ («trừ 5 -3» và «0-100» không phải số âm).
        self.thay(mau!(r"(?:\A|[\s(:,])([-−])\d"), |t, c| {
            let truoc = t[..c.get(1)?.start()].trim_end_matches([' ', '\t']);
            (!truoc.ends_with(|c: char| c.is_ascii_digit())).then(|| "âm ".into())
        });
    }

    fn dia_chi_mang(&mut self) {
        self.thay(mau!(r"\b([A-Za-z0-9._%+-]{1,64}@[A-Za-z0-9.-]{1,255}\.[A-Za-z]{2,10})\b"), |_, c| {
            let (ten, mien) = c[1].split_once('@')?;
            Some(format!("{} a còng {}", ten.split('.').collect::<Vec<_>>().join(" chấm "), mien.replace('.', " chấm ")))
        });
        self.thay(mau!(r#"(?i)((?:https?://|www\.)[^\s<>"'()]*[^\s<>"'().,;:!?])"#), |_, c| {
            let u = mau!(r"(?i)^(?:https?://)?(?:www\.)?").replace(&c[1], "");
            let u = u.split(['?', '#']).next()?;
            let mut p = u.split('/').filter(|p| !p.is_empty());
            let may = p.next()?.split('.').filter(|p| !p.is_empty()).collect::<Vec<_>>().join(" chấm ");
            Some(p.fold(may, |r, p| format!("{r} gạch chéo {}", p.replace(['-', '_', '.'], " "))))
        });
        // Địa chỉ IPv4 đứng riêng đọc từng nhóm, không ghép thành một số hàng trăm tỷ. Xét cả cụm bằng `Ipv4Addr`
        // nên nhóm có số 0 dẫn đầu («1.000.000.005») không phải địa chỉ mà là số hàng nghìn. Cụm vừa là IPv4 vừa là
        // số hàng nghìn thì xét cả lời dẫn phía trước và đơn vị phía sau.
        self.thay(mau!(r"(?:\A|[^\w.])(\d{1,3}(?:\.\d{1,3}){3}(?:,\d+)?)(?:[^\w.]|\.(?:[^\w]|\z)|\z)"), |t, c| {
            let s = &c[1];
            if s.contains(',') {
                return None;
            }
            s.parse::<std::net::Ipv4Addr>().ok()?;
            let m = c.get(1)?;
            let truoc = loi_dan(&t[..m.start()]);
            if la_phien_ban(truoc) {
                return None;
            }
            if s.split('.').skip(1).all(|p| p.len() == 3) {
                let sau = t[m.end()..].trim_start_matches(|c: char| c.is_whitespace() || matches!(c, ')' | ']' | '}' | '"' | '”' | '»'));
                let don_vi = mau!(format!(r"(?i)^(?:{DEM_DUOC}|{}|{})(?:\W|\z)",
                    chon(TIEN_TE.iter().map(|d| d.0)), chon(DON_VI.iter().map(|d| d.0))));
                let tong = mau!(r"(?i)\b(?:tổng|số\s+lượng|doanh\s+thu|chi\s+phí|số\s+tiền)(?:\s+[\p{L}\p{M}\d]+)*\z");
                // Đơn vị tiền trong ngoặc của nhãn ngay trước dấu hai chấm («Giá bán (VNĐ): …») cũng là lời dẫn tiền.
                let tien_trong_ngoac = mau!(format!(r"(?i)\(\s*(?:{})\s*\)\z", chon(TIEN_TE.iter().map(|d| d.0))));
                if truoc.ends_with(['$', '€', '£', '¥']) || tong.is_match(truoc) || tien_trong_ngoac.is_match(truoc) || don_vi.is_match(sau) {
                    return None;
                }
            }
            Some(s.replace('.', " chấm "))
        });
    }

    /// Dòng tiêu đề viết hoa hết: hạ về chữ thường, trừ viết tắt và số La Mã.
    fn tieu_de_hoa(&mut self) {
        let hoa = |w: &str| w.chars().any(char::is_uppercase) && !w.chars().any(char::is_lowercase);
        let mut doi = 0;
        let dong = |d: &str| {
            let tu: Vec<&str> = d.split_whitespace().collect();
            let so_hoa = tu.iter().filter(|w| hoa(w) && w.chars().count() >= 2).count();
            let co_dau = d.chars().any(|c| c.is_uppercase() && !c.is_ascii());
            if so_hoa < 2 || so_hoa * 2 < tu.len() || !(co_dau || so_hoa + 1 >= tu.len()) {
                return d.to_string();
            }
            let mot = |w: &str| {
                let loi = w.trim_matches(|c: char| !c.is_alphanumeric());
                let viet_tat = M_MOT_NGHIA.contains_key(w) || M_MOT_NGHIA.contains_key(loi) || cac_nghia(loi).is_some();
                // «HÀNH VI», «XI MĂNG»: VI và XI là tiếng Việt.
                let so = la_ma(loi).is_some() && loi.len() > 1 && !matches!(loi, "VI" | "XI");
                let la = mau!(r"^[A-ZĐ]{3,5}$").is_match(loi) && !doc_thanh_tieng(loi) && !mau!(r"[AEIOUY]").is_match(loi)
                    || mau!(r"^[A-Z]{3,5}$").is_match(loi) && !doc_thanh_tieng(loi) && co_dau;
                (hoa(w) && !(viet_tat || so || la)).then(|| w.to_lowercase())
            };
            let moi: Vec<Cow<'_, str>> = tu.iter().map(|w| mot(w).map_or(Cow::Borrowed(*w), |x| { doi += 1; Cow::Owned(x) })).collect();
            moi.join(" ")
        };
        self.t = self.t.lines().map(dong).collect::<Vec<_>>().join("\n");
        self.doi += doi;
        // Chữ hoa để nhấn mạnh trong câu thường («KHÔNG»): viết tắt không mang dấu thanh.
        self.thay(mau!(r"\b(\p{Lu}{2,})\b"), |_, c| {
            let w = &c[1];
            (w.chars().any(|c| !c.is_ascii() && c != 'Đ') && !M_MOT_NGHIA.contains_key(w) && cac_nghia(w).is_none()).then(|| w.to_lowercase())
        });
        self.thay(mau!(r"(?:\A|[^\w.])((?:[A-ZĐ]\.)+[A-ZĐ])(?:\W|\z)"), |_, c| {
            (!M_MOT_NGHIA.contains_key(&c[1])).then(|| danh_van(&c[1]))
        });
    }

    fn dien_thoai(&mut self) {
        self.thay(mau!(r"(?:\A|[^\w.,])((?:0|\+84[ .-]?)\d{2,3}(?:[ .-]?\d{3}[ .-]?\d{3,4}|(?:[ .-]\d{2}){3,4}))(?:[^\w.,]|[.,]*(?:\s|\z))"), |_, c| {
            Some(if let Some(s) = c[1].strip_prefix("+84") { format!("không {}", tung_so(s)) } else { tung_so(&c[1]) })
        });
    }

    fn ngay_gio(&mut self) {
        self.thay(mau!(r"(?:\A|[^\w/])(\d{1,5}/(?:(?:19|20)\d{2}/)?[A-ZĐ][A-Za-zĐ0-9]*(?:-[A-ZĐ][A-Za-zĐ0-9]*)*)(?:[^\w/]|\z)"), |_, c| {
            let mut p = c[1].split('/');
            let (so, giua, cuoi) = (p.next()?, p.next()?, p.next());
            let ky_hieu = cuoi.unwrap_or(giua);
            // Không có năm thì phải là ký hiệu ghép («123/TB-UBND»), để «5/A» không thành số hiệu văn bản.
            if cuoi.is_none() && !ky_hieu.contains('-') {
                return None;
            }
            let nam = cuoi.map(|_| format!(" năm {giua}")).unwrap_or_default();
            let mot = |k: &str| M_VAN_BAN.get(k).or_else(|| M_MOT_NGHIA.get(k)).map_or_else(|| k.to_string(), |v| v.to_string());
            Some(format!("{so}{nam} {}", ky_hieu.split('-').map(mot).collect::<Vec<_>>().join(" ")))
        });
        let hop = |n: &str, t: &str| n.parse::<u8>().ok().zip(t.parse::<u8>().ok()).filter(|(n, t)| (1..=31).contains(n) && (1..=12).contains(t));
        self.thay(mau!(r"(?:\A|[^\w/.-])((?:ngày\s+)?(\d{1,2})[-–](\d{1,2})/(\d{1,2})(?:/((?:19|20)\d{2}))?)(?:[^\w/-]|\z)"), |_, c| {
            let (n1, (n2, th)) = (c[2].parse::<u8>().ok()?, hop(&c[3], &c[4])?);
            let nam = c.get(5).map(|n| format!(" năm {}", n.as_str())).unwrap_or_default();
            (n1 < n2).then(|| format!("{n1} đến ngày {n2} tháng {th}{nam}"))
        });
        self.thay(mau!(r"(?i)(?:\A|[^\w/.-])((ngày\s+|hôm\s+|mùng\s+|mồng\s+)?(\d{1,2})([-/.])(\d{1,2})([-/.])((?:19|20)\d{2}))(?:[^\w/-]|\z)"), |_, c| {
            let (n, th) = hop(&c[3], &c[5]).filter(|_| c[4] == c[6])?;
            Some(format!("{}{n} tháng {th} năm {}", c.get(2).map_or("ngày ", |m| m.as_str()), &c[7]))
        });
        self.thay(mau!(r"(?:\A|[^\w/.-])((?:ngày\s+)?((?:19|20)\d{2})-(\d{2})-(\d{2}))(?:[^\w/-]|\z)"), |_, c| {
            hop(&c[4], &c[3]).map(|(n, th)| format!("ngày {n} tháng {th} năm {}", &c[2]))
        });
        self.thay(mau!(r"(?i)\bngày\s+(\d{1,2}[-/]\d{1,2})(?:[^\w/-]|\z)"), |_, c| {
            let (n, th) = c[1].split_once(['-', '/']).and_then(|(n, t)| hop(n, t))?;
            Some(format!("{n} tháng {th}"))
        });
        self.thay(mau!(r"(?i)\btháng\s+(\d{1,2}[-/](?:19|20)\d{2})(?:[^\w/-]|\z)"), |_, c| Some(c[1].replace(['-', '/'], " năm ")));
        // Giờ. «tỉ lệ 1:20» và «tỉ số 2:10» không phải giờ.
        let gio = |s: &str| {
            let mut p = s.split(['h', ':']).filter(|p| !p.is_empty());
            let g = p.next()?.parse::<u8>().ok().filter(|g| *g <= 24)?;
            let mut ra = format!("{g} giờ");
            for (p, ten) in p.zip(["phút", "giây"]) {
                match p.parse::<u8>().ok().filter(|p| *p < 60)? {
                    0 => {}
                    p => ra += &format!(" {p} {ten}"),
                }
            }
            Some(ra)
        };
        self.thay(mau!(r"(?:\A|[^\w.,:/-])((\d{1,2}(?:h(?:\d{2})?|(?::\d{2}){1,2}))(?:\s*[-–]\s*(\d{1,2}(?:h(?:\d{2})?|(?::\d{2}){1,2})))?)(?:[^\w:/-]|\z)"), |t, c| {
            let truoc = t[..c.get(1)?.start()].trim_end().to_lowercase();
            if c[2].contains(':') && (truoc.ends_with(" lệ") || truoc.ends_with(" số")) {
                return None;
            }
            let a = gio(&c[2])?;
            Some(match c.get(3) {
                Some(b) => format!("{a} đến {}", gio(b.as_str())?),
                None => a,
            })
        });
    }

    fn khoang(&mut self) {
        self.thay(mau!(r"(?i)\b(?:trận\s+đấu|kết\s+quả|tỉ\s+số|tỷ\s+số|hòa|hoà|thắng|thua)\s+(\d{1,2}\s?[-–:]\s?\d{1,2})\b"), |_, c| {
            let (a, b) = c[1].split_once(['-', '–', ':'])?;
            Some(format!("{} {}", a.trim(), b.trim()))
        });
        // Phải có đơn vị hoặc danh từ đếm phía sau: «2-9 là Quốc khánh» là ngày tháng, không phải khoảng.
        let khoang = mau!(format!(
            r"(?:\A|[^\w/.,:-])((\d{{1,4}}(?:,\d+)?)\s?[-–]\s?(\d{{1,4}}(?:,\d+)?))\s*(?:{}|{DEM_DUOC})(?:[^\w]|\z)",
            chon(DON_VI.iter().map(|d| d.0).filter(|d| *d != "A" && *d != "N"))
        ));
        self.thay(khoang, |t, c| {
            let so = |s: &str| s.replace(',', ".").parse::<f64>().unwrap_or(0.0);
            if so(&c[2]) >= so(&c[3]) {
                return None;
            }
            let co_tu = t[..c.get(1)?.start()].trim_end().to_lowercase();
            let tu = if &c[2] == "0" && !co_tu.ends_with("từ") { "từ " } else { "" };
            Some(format!("{tu}{} đến {}", so_hoac_nguyen(&c[2]), &c[3]))
        });
    }

    fn so_la_ma(&mut self) {
        self.thay(mau!(r"\b([IVX]{1,6}/[IVX]{1,6})\b"), |_, c| {
            let (a, b) = c[1].split_once('/')?;
            Some(format!("{} phần {}", doc_so(la_ma(a)?), doc_so(la_ma(b)?)))
        });
        self.thay(mau!(r"(?i)\bquý\s+((?-i:[IV]{1,3}|[1-4])/(?:19|20)\d{2})\b"), |_, c| {
            let (q, nam) = c[1].split_once('/')?;
            Some(format!("{} năm {nam}", doc_so(la_ma(q).or_else(|| q.parse().ok())?)))
        });
        // Một chữ I, V, X đứng riêng còn là chữ cái, nên chỉ là số khi đứng sau từ đánh số thứ tự.
        self.thay(mau!(r"(?i)\b(?:quý|kỷ|chương|phần|mục|khoá|khóa|kỳ|tập|hồi|loại|hạng|cấp|độ|giai\s+đoạn)\s+((?-i:[IVX]))\b"), |_, c| la_ma(&c[1]).map(doc_so));
        self.thay(mau!(r"[\dA-Za-z](-[IVX]+)\b"), |_, c| la_ma(&c[1][1..]).map(|n| format!(" {n}")));
        self.thay(mau!(r"(?:\A|[^\w/.&-])([IVX]{2,6})(?:[^\w/&-]|\z)"), |_, c| la_ma(&c[1]).map(doc_so));
    }

    /// Tiền và đơn vị đứng sau số, kể cả dạng «trên mỗi» (đ/kg, km/ngày).
    fn tien_don_vi(&mut self) {
        self.thay(mau_tien_truoc(), |_, c| {
            let ten = M_TIEN.get(&*c[1].chars().next()?.to_string())?;
            Some(format!("{} {ten}", so_hoac_nguyen(&c[2])))
        });
        let mau_so = mau!(format!(
            r"(?:\A|[^\w.,])((\d+(?:[.,]\d+)*)(\s*)({}|{})(?:/({}|\p{{Ll}}+))?)(?:[^\w/-]|\z)",
            chon(TIEN_TE.iter().map(|d| d.0)), chon(DON_VI.iter().map(|d| d.0)), chon(DON_VI.iter().map(|d| d.0))
        ));
        self.thay(mau_so, |_, c| {
            let (so, cach, dv) = (&c[2], &c[3], &c[4]);
            if dv == "K" && cach.is_empty() {
                return None; // «4K» là độ phân giải
            }
            let tien = M_TIEN.get(dv);
            let mut ra = format!("{} {}", so_hoac_nguyen(so), tien.or_else(|| M_DON_VI.get(dv))?);
            if let Some(m) = c.get(5) {
                let duoi = M_DON_VI.get(m.as_str()).copied().unwrap_or(m.as_str());
                ra += &format!(" {} {duoi}", if tien.is_some() { "một" } else { "trên" });
            }
            Some(ra)
        });
        self.thay(mau!(r"(?:\A|[^\w.,])(\d{1,3}tr\d{1,3})(?:\W|\z)"), |_, c| Some(c[1].replace("tr", " triệu ")));
        self.thay(mau!(format!(r"(?:triệu|tỷ|nghìn|trăm)\s+({})(?:[^\w/-]|\z)", chon(TIEN_TE.iter().map(|d| d.0)))), |_, c| {
            M_TIEN.get(&c[1]).map(|s| s.to_string())
        });
        // Số còn lại: hàng nghìn và thập phân dấu phẩy. Dấu chấm kiểu «8.5» còn là số mục, số phiên bản nên chỉ đổi khi đếm được.
        self.thay(mau!(format!(r"(?:\A|[^\w.,])(\d+\.\d{{1,2}})\s+(?:{DEM_DUOC})(?:\W|\z)")), |_, c| doc_so_viet(&c[1]));
        self.thay(mau!(r"(?:\A|[^\w.,])(\d+(?:[.,]\d+)+)(?:[.,]*(?:[^\w.,]|\z))"), |t, c| {
            let s = &c[1];
            if s.matches('.').count() == 3 && la_phien_ban(loi_dan(&t[..c.get(1)?.start()])) {
                return None;
            }
            (s.contains(',') || s.split('.').skip(1).all(|p| p.len() == 3)).then(|| doc_so_viet(s)).flatten()
        });
        self.thay(mau!(r"\w([²³])"), |_, c| Some(if &c[1] == "²" { " bình phương" } else { " lập phương" }.into()));
    }

    fn hoa_hoc(&mut self) {
        let ung_vien = mau!(r"(?:\A|[^\w°])(\d{0,4}[A-Z(][A-Za-z0-9()^+\-]{0,40}[A-Za-z0-9()+\-–])(?:\.[^A-Za-z]|\.\z|[^\w.]|\z)");
        let mut ra = String::with_capacity(self.t.len());
        let mut dau = 0;
        let het = self.t.len();
        let moc: Vec<usize> = mau!(r"[!?;\n]+|[^\d\s]\.\s+").find_iter(&self.t).map(|m| m.end()).chain([het]).collect();
        for cuoi in moc {
            let mut cau = Dich { t: self.t[dau..cuoi].to_string(), doi: 0 };
            dau = cuoi;
            let mut mui_ten = false;
            for (k, v) in [('→', "tạo thành"), ('⟶', "tạo thành"), ('⇌', "thuận nghịch"), ('↑', "bay lên"), ('↓', "kết tủa")] {
                // Mũi tên trong câu thường («Cài đặt → Mạng») không phải phản ứng.
                if cau.t.contains(k) && ung_vien.captures_iter(&cau.t).any(|c| CongThuc::doc(&c[1]).is_some()) {
                    cau.t = cau.t.replace(k, &format!(" {v} "));
                    cau.doi += 1;
                    mui_ten = true;
                }
            }
            let co_hop_chat = ung_vien.captures_iter(&cau.t).any(|c| CongThuc::doc(&c[1]).is_some_and(|c| c.hop_chat));
            if mui_ten || co_hop_chat && cau.t.to_lowercase().contains("phản ứng") {
                cau.thay(mau!(r"[A-Za-z0-9)](\s+\+\s+)[A-Za-z0-9(]"), |_, _| Some(" cộng ".into()));
            }
            cau.thay(ung_vien, |_, c| CongThuc::doc(&c[1]).map(|c| c.doc));
            cau.thay(mau!(r"(?i)\b(?:nguyên\s+tử|nguyên\s+tố|kim\s+loại|ion|hàm\s+lượng|nồng\s+độ)\s+((?-i:[A-Z][a-z]?))\b"), |_, c| {
                NGUYEN_TO.iter().find(|n| n.0 == &c[1]).map(|n| n.1.into())
            });
            if co_hop_chat || mui_ten {
                cau.thay(mau!(r"\b([A-Z][a-z]?)\b"), |t, c| {
                    let m = c.get(1)?;
                    let duoc = la_nguyen_to(&c[1]) && (mui_ten || &c[1] == "Ba" || !doc_thanh_tieng_ngan(&c[1])) && !la_ten_nguoi(t, m.start(), m.end());
                    duoc.then(|| if &c[1] == "Ba" { "ba ri".into() } else { danh_van(&c[1]) })
                });
            }
            ra.push_str(&cau.t);
            self.doi += cau.doi;
        }
        self.t = ra;
    }

    /// Viết tắt, tra một lượt trên bản đã dọn khoảng trắng nên vị trí trả về đúng với văn bản cuối.
    fn viet_tat(&mut self) -> Vec<Value> {
        // «P.5», «Q. Bình Thạnh», «xã X. Y»: chỉ là đơn vị hành chính khi có số hoặc tên riêng theo sau và đứng đầu một phần địa chỉ.
        self.thay(mau!(r"(?:\A|[,;:(\n]\s*|\bở\s+|\btại\s+)([PQHTX]\.\s*)(?:\d|\p{Lu}\p{Ll})"), |_, c| {
            Some(match c[1].chars().next()? { 'P' => "phường ", 'Q' => "quận ", 'H' => "huyện ", 'T' => "tỉnh ", _ => "xã " }.into())
        });
        self.t = mau!(r"\s*\n\s*").replace_all(&mau!(r"[ \t\u{a0}]+").replace_all(&self.t, " "), "\n").trim().to_string();
        let mau_vt = mau!(format!(
            r"(?:\A|\W)((?:{})|[A-ZĐ]{{2,5}})(?:\W|\z)",
            chon(MO_HO.iter().map(|m| m.0).chain(MOT_NGHIA.iter().map(|m| m.0)))
        ));
        let (mut mo_ho, mut lech) = (Vec::new(), 0isize);
        // Đếm ký tự dồn theo chiều đi để không quét lại từ đầu ở mỗi lần khớp.
        let (mut byte, mut ky_tu) = (0, 0isize);
        self.thay(mau_vt, |t, c| {
            let m = c.get(1)?;
            let w = m.as_str();
            let dai = |s: &str| s.chars().count() as isize;
            ky_tu += dai(&t[byte..m.start()]);
            byte = m.start();
            let nghia = cac_nghia(w);
            let moi = if nghia.is_some() {
                danh_van(w)
            } else if let Some(v) = M_MOT_NGHIA.get(w) {
                // Khoá có dấu chấm cuối nuốt luôn khoảng cách («TP.HCM» đã là khoá riêng).
                v.to_string()
            } else if la_ma(w).is_some() {
                return None;
            } else if doc_thanh_tieng(w) {
                w.to_lowercase()
            } else {
                danh_van(w)
            };
            if let Some(n) = nghia {
                let tu = ky_tu + lech;
                mo_ho.push(json!({"vi_tri": [tu, tu + dai(&moi)], "chuoi": w, "cac_nghia": n}));
            }
            lech += dai(&moi) - dai(w);
            Some(moi)
        });
        mo_ho
    }
}

fn so_mu(c: char) -> char {
    match c {
        '¹' => '1',
        '²' => '2',
        '³' => '3',
        c => char::from_digit((c as u32).wrapping_sub('⁰' as u32), 10).unwrap_or(c),
    }
}

fn latex(s: &str) -> String {
    let t = mau!(r"\\d?frac\{([^{}]+)\}\{([^{}]+)\}").replace_all(s.trim(), "$1 phần $2");
    let t = mau!(r"\\sqrt\{([^{}]+)\}").replace_all(&t, "căn bậc hai của $1");
    let t = t.replace("\\times", " nhân ").replace("\\cdot", " nhân ").replace("\\div", " chia ");
    mau!(r"\\([A-Za-z]+)").replace_all(&t, "$1").into_owned()
}

fn la_nguyen_to(s: &str) -> bool {
    NGUYEN_TO.iter().any(|n| n.0 == s)
}

/// Ký hiệu trùng chữ thường gặp trong câu tiếng Việt hoặc chỉ một chữ cái («In», «No», «Na», «C»).
fn doc_thanh_tieng_ngan(s: &str) -> bool {
    s.len() == 1 || s.ends_with(['a', 'e', 'i', 'o', 'u', 'y']) || s.starts_with(['A', 'E', 'I', 'O', 'U'])
}

fn la_ten_nguoi(t: &str, dau: usize, cuoi: usize) -> bool {
    let xung = |w: Option<&str>| {
        let w = w.unwrap_or("").to_lowercase();
        let w = w.trim_matches(|c: char| !c.is_alphanumeric());
        !w.is_empty() && XUNG_HO.split(' ').any(|x| x == w)
    };
    // Chỉ xét một từ mỗi bên, cắt cửa sổ để câu dài không bị quét lại.
    let truoc = t[..dau].trim_end().rsplit(char::is_whitespace).next();
    xung(truoc) || xung(t[cuoi..].split_whitespace().next())
}

struct CongThuc {
    doc: String,
    /// Từ hai nguyên tố khác nhau và không có chỉ số 1: chắc chắn là hoá học (H1N1 thì không phải).
    hop_chat: bool,
}

impl CongThuc {
    /// Nhận công thức theo cấu trúc: mọi phần đều là ký hiệu nguyên tố, chỉ số hoặc ngoặc.
    fn doc(raw: &str) -> Option<Self> {
        let dt = mau!(r"\^?\d*[+-]$").find(raw);
        let than = &raw[..dt.map_or(raw.len(), |m| m.start())];
        if M_MOT_NGHIA.contains_key(than) || cac_nghia(than).is_some() {
            return None;
        }
        let phan: Vec<&str> = mau!(r"[A-Z][a-z]?|\(|\)|\d+").find_iter(than).map(|m| m.as_str()).collect();
        let nt: Vec<&str> = phan.iter().copied().filter(|p| p.starts_with(|c: char| c.is_ascii_uppercase())).collect();
        if nt.is_empty() || phan.concat() != than || !nt.iter().all(|n| la_nguyen_to(n)) {
            return None;
        }
        let (mo, dong) = (than.matches('(').count(), than.matches(')').count());
        let co_so = phan.iter().any(|p| p.starts_with(|c: char| c.is_ascii_digit()));
        if mo != dong || !(co_so || mo > 0 || dt.is_some() || nt.len() > 1 && nt.iter().any(|n| n.len() == 2)) {
            return None;
        }
        let mut doc = Vec::new();
        for (i, p) in phan.iter().enumerate() {
            match *p {
                "(" | ")" => {}
                "Ba" => doc.push("ba ri".into()),
                p if p.starts_with(|c: char| c.is_ascii_digit()) => {
                    let so = p.parse().map_or_else(|_| tung_so(p), doc_so);
                    doc.push(if i > 0 && phan[i - 1] == ")" { so + " lần" } else { so });
                }
                p => doc.push(danh_van(p)),
            }
        }
        if let Some(d) = dt {
            let d = d.as_str().trim_start_matches('^');
            let (so, dau) = d.split_at(d.len() - 1);
            if let Ok(n) = so.parse() {
                doc.push(doc_so(n));
            }
            doc.push(if dau == "+" { "cộng" } else { "trừ" }.into());
        }
        let hop_chat = nt.iter().any(|n| *n != nt[0]) && !phan.contains(&"1");
        Some(Self { doc: doc.join(" "), hop_chat })
    }
}

/// Văn bản để đọc, các viết tắt nhiều nghĩa kèm vị trí (theo ký tự, trên văn bản trả về), số chỗ đã đổi.
pub(super) fn chuan_hoa(van_ban: &str) -> (String, Vec<Value>, usize) {
    chuan_hoa_voi_so(van_ban, &so_dang_dung(None).unwrap_or_default())
}

fn chuan_hoa_voi_so(van_ban: &str, so: &BTreeMap<String, String>) -> (String, Vec<Value>, usize) {
    let nfc = icu_normalizer::ComposingNormalizerBorrowed::new_nfc();
    ap_so_day(&nfc.normalize(van_ban).replace("\r\n", "\n"), so, true)
}

fn chuan_hoa_doan(mut d: Dich) -> (String, Vec<Value>, usize) {
    d.dia_chi_mang();
    d.tieu_de_hoa();
    d.dien_thoai();
    d.ngay_gio();
    d.khoang();
    d.so_la_ma();
    d.tien_don_vi();
    d.hoa_hoc();
    let mo_ho = d.viet_tat();
    (d.t, mo_ho, d.doi)
}

/// Khi thiếu mã ngôn ngữ, chỉ cần một chữ mang dấu tiếng Việt.
fn co_ve_tieng_viet(chu: &str) -> bool {
    let nfc = icu_normalizer::ComposingNormalizerBorrowed::new_nfc();
    mau!(r"(?i)[ăâđêôơưàáãèéìíĩòóõùúũýạ-ỹ]").is_match(&nfc.normalize(chu))
}

impl crate::AppState {
    pub(crate) fn chuan_hoa_loi_noi(&self, chu: &str, ngon_ngu: Option<&str>) -> Result<String, &'static str> {
        let tieng_viet = match ngon_ngu.map(str::trim) {
            Some(ma) => ma.eq_ignore_ascii_case("vi")
                || ma.split_once('-').is_some_and(|(dau, duoi)| dau.eq_ignore_ascii_case("vi") && !duoi.is_empty()),
            None => co_ve_tieng_viet(chu),
        };
        let doc = if tieng_viet || ngon_ngu.is_none() {
            let so = so_dang_dung(Some(&self.cau_hinh.data_dir)).unwrap_or_else(|_| {
                eprintln!("Cảnh báo: không đọc được sổ cách đọc, dùng luật có sẵn cho lượt nói này.");
                BTreeMap::new()
            });
            if tieng_viet {
                chuan_hoa_voi_so(chu, &so).0
            } else if so.is_empty() {
                chu.to_string()
            } else {
                let (doc, _, doi) = ap_so_day(&nfc(chu), &so, false);
                if doi == 0 { chu.to_string() } else { doc }
            }
        } else {
            chu.to_string()
        };
        if doc.chars().count() > TRAN_KY_TU {
            return Err("Văn bản sau khi chuẩn hoá dài quá 20.000 ký tự, hãy chia nhỏ.");
        }
        Ok(doc)
    }
}

impl ModuleRust for DocVietTat {
    fn kiem(&self) -> BoxFuture<'_, Result<Map<String, Value>, String>> {
        let goc = self.goc.clone();
        Box::pin(async move { doc_so_day(&goc).map(|_| Map::new()) })
    }

    fn suc_khoe(&self) -> BoxFuture<'_, Value> {
        let goc = self.goc.clone();
        Box::pin(async move { doc_so_day(&goc).map_or_else(|e| json!({"ok": false, "loi": e}), |_| json!({"ok": true})) })
    }

    fn thiet_bi(self: Arc<Self>) -> Option<Arc<dyn NguonThucThe>> {
        Some(self)
    }
}

impl NguonThucThe for DocVietTat {
    fn id(&self) -> &str {
        &self.id
    }

    fn tien_to(&self) -> &str {
        &self.tien_to
    }

    fn thuc_the(&self) -> BoxFuture<'_, Result<Vec<Value>, String>> {
        let ds = vec![json!({"id": format!("{}.chuan_hoa", self.tien_to), "ten": "Chuẩn hoá chữ đọc tiếng Việt", "loai": "cong_cu", "rui_ro_mac_dinh": "doc", "dung_ngay": true,
            "tinh_nang": [{
                "hanh_dong": "chuan_hoa_doc",
                "mo_ta": "Đổi số, ngày giờ, tiền, đơn vị, viết tắt, công thức hoá học thành chữ để máy đọc thành tiếng đúng",
                "tham_so": {"type": "object", "required": ["van_ban"], "additionalProperties": false, "properties": {
                    "van_ban": {"type": "string", "maxLength": TRAN_KY_TU, "bi_mat": true, "description": "Văn bản tiếng Việt, tối đa 20.000 ký tự"}}}
            }, {
                "hanh_dong": "xem_cach_doc", "rui_ro": "doc",
                "mo_ta": "Xem sổ cách đọc do chủ nhà dạy",
                "tham_so": {"type": "object", "additionalProperties": false, "properties": {}}
            }, {
                "hanh_dong": "them_sua_cach_doc", "rui_ro": "ghi",
                "mo_ta": "Thêm hoặc sửa một cặp chữ viết và cách đọc, tối đa 500 cặp, mỗi vế tối đa 80 ký tự",
                "tham_so": {"type": "object", "required": ["chu_viet", "cach_doc"], "additionalProperties": false, "properties": {
                    "chu_viet": {"type": "string", "maxLength": TRAN_VE, "bi_mat": true},
                    "cach_doc": {"type": "string", "maxLength": TRAN_VE, "bi_mat": true}}}
            }, {
                "hanh_dong": "xoa_cach_doc", "rui_ro": "ghi",
                "mo_ta": "Xoá một cặp trong sổ cách đọc do chủ nhà dạy",
                "tham_so": {"type": "object", "required": ["chu_viet"], "additionalProperties": false, "properties": {
                    "chu_viet": {"type": "string", "maxLength": TRAN_VE, "bi_mat": true}}}
            }]})];
        Box::pin(async move { Ok(ds) })
    }

    fn trang_thai(&self, ids: Vec<String>) -> BoxFuture<'_, Result<BTreeMap<String, Value>, String>> {
        let co = format!("{}.chuan_hoa", self.tien_to);
        let goc = self.goc.clone();
        Box::pin(async move {
            let tt = match doc_so_day(&goc) {
                Ok(_) => json!({"gia_tri": "san_sang", "don_vi": null, "luc": ghi_iso_utc_secs(unix_now_secs()), "hop_le": true}),
                Err(e) => json!({"gia_tri": null, "don_vi": null, "luc": null, "hop_le": false, "loi": e}),
            };
            Ok(ids.into_iter().filter(|i| *i == co).map(|i| (i, tt.clone())).collect())
        })
    }

    fn thuc_hien(&self, _: String, hanh_dong: String, ts: Map<String, Value>) -> BoxFuture<'_, Result<Value, String>> {
        let goc = self.goc.clone();
        Box::pin(async move {
            if hanh_dong != "chuan_hoa_doc" {
                // KhoTep giữ khoá quanh cả đọc lẫn ghi và báo lỗi khi tệp sổ hỏng, không ghi đè.
                let kho = KhoTep::<SoDay>::moi(tep_so(&goc));
                let loi = |c: &str| Ok(json!({"ok": false, "loi": c}));
                match hanh_dong.as_str() {
                    "xem_cach_doc" => {
                        let so = doc_so_day(&goc)?;
                        let cap: Vec<Value> = so.iter().map(|(k, v)| json!({"chu_viet": k, "cach_doc": v})).collect();
                        return Ok(json!({"ok": true, "cap": cap, "so_cap": cap.len(), "toi_da": TRAN_CAP}));
                    }
                    "them_sua_cach_doc" => {
                        let chu_viet = nfc(ts.get("chu_viet").and_then(Value::as_str).unwrap_or_default().trim());
                        let cach_doc = nfc(ts.get("cach_doc").and_then(Value::as_str).unwrap_or_default().trim());
                        if chu_viet.is_empty() || cach_doc.is_empty() {
                            return loi("Chữ viết và cách đọc không được để trống.");
                        }
                        if chu_viet.chars().count() > TRAN_VE || cach_doc.chars().count() > TRAN_VE {
                            return loi("Mỗi vế tối đa 80 ký tự.");
                        }
                        let ket_qua = kho.sua(|so| {
                            let mut cap: BTreeMap<String, String> =
                                so.cap.iter().map(|(k, v)| (nfc(k), nfc(v))).collect();
                            if !cap.contains_key(&chu_viet) && cap.len() >= TRAN_CAP {
                                return Err("Sổ cách đọc đã đủ 500 cặp, hãy xoá một cặp trước khi thêm.".to_string());
                            }
                            cap.insert(chu_viet.clone(), cach_doc.clone());
                            so.cap = cap.into_iter().collect();
                            Ok(so.cap.len())
                        });
                        return match ket_qua {
                            Ok(Ok(so_cap)) => Ok(json!({"ok": true, "chu_viet": chu_viet, "cach_doc": cach_doc, "so_cap": so_cap})),
                            // Quá trần là lỗi của người dùng, trả rõ trong kết quả như các lỗi đầu vào khác.
                            Ok(Err(c)) => loi(&c),
                            Err(e) => Err(e),
                        };
                    }
                    "xoa_cach_doc" => {
                        let chu_viet = nfc(ts.get("chu_viet").and_then(Value::as_str).unwrap_or_default().trim());
                        let so_cap = kho.sua(|so| {
                            let mut cap: BTreeMap<String, String> =
                                so.cap.iter().map(|(k, v)| (nfc(k), nfc(v))).collect();
                            if cap.remove(&chu_viet).is_none() {
                                return Err("Không có cặp này trong sổ cách đọc.".to_string());
                            }
                            so.cap = cap.into_iter().collect();
                            Ok(so.cap.len())
                        });
                        return match so_cap {
                            Ok(Ok(so_cap)) => Ok(json!({"ok": true, "chu_viet": chu_viet, "so_cap": so_cap})),
                            Ok(Err(c)) => loi(&c),
                            Err(e) => Err(e),
                        };
                    }
                    _ => return loi("Hành động không có."),
                }
            }
            let chu = ts.get("van_ban").and_then(Value::as_str).unwrap_or_default().to_string();
            if chu.chars().count() > TRAN_KY_TU {
                return Ok(json!({"ok": false, "loi": "Văn bản dài quá 20.000 ký tự, hãy chia nhỏ."}));
            }
            let so = doc_so_day(&goc)?;
            let (doc, mo_ho, doi) = tokio::task::spawn_blocking(move || chuan_hoa_voi_so(&chu, &so)).await.map_err(|_| "Không xử lý được văn bản này.")?;
            Ok(json!({"ok": true, "ket_qua": {"van_ban_doc": doc, "mo_ho": mo_ho, "da_doi": doi}}))
        })
    }
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use super::*;

    fn doc(s: &str) -> String {
        chuan_hoa(s).0
    }

    /// Bộ câu của bản Python (`test/test_web2api_nv129_doc_viet_tat.py`), gồm cả ca bản đó chưa đạt.
    #[test]
    fn bo_cau_cua_ban_python() {
        let sai: Vec<String> = include_str!("../../tests/du-lieu/doc-viet-tat.tsv")
            .lines()
            .filter_map(|d| d.split_once('\t'))
            .map(|(a, b)| (a.replace("\\n", "\n"), b.replace("\\n", "\n")))
            .filter_map(|(a, b)| Some(doc(&a)).filter(|c| *c != b).map(|c| format!("{a:?}\n  cần {b:?}\n  ra  {c:?}")))
            .collect();
        assert!(sai.is_empty(), "{} câu sai:\n{}", sai.len(), sai.join("\n"));
    }

    #[test]
    fn cho_ban_python_doc_sai() {
        for (a, b) in [
            ("Bộ KH&CN họp lúc 14h30 ngày 21/11/2025", "Bộ Khoa học và Công nghệ họp lúc 14 giờ 30 phút ngày 21 tháng 11 năm 2025"),
            ("Đường dài 1.500 km, giá 30.000đ/kg", "Đường dài một nghìn năm trăm ki lô mét, giá ba mươi nghìn đồng một ki lô gam"),
            ("Tổng 1.500.000.", "Tổng một triệu năm trăm nghìn."),
            ("Tổng 1.000.000.005 đồng", "Tổng một tỷ không trăm linh năm đồng"),
            ("Ba cầu thủ U23 nhiễm H1N1", "Ba cầu thủ u hai mươi ba nhiễm hát một nờ một"),
            ("Giá $50 và $60 một vé", "Giá 50 đô la Mỹ và 60 đô la Mỹ một vé"),
            ("Nhà ở Q.1, P.5, TP.HCM rộng 50m2", "Nhà ở quận 1, phường 5, Thành phố Hồ Chí Minh rộng 50 mét vuông"),
            ("Lạnh -3,5°C, lỗ -10 tỷ đồng", "Lạnh âm ba phẩy năm độ C, lỗ âm 10 tỷ đồng"),
            ("XEM ngay mã QR và thẻ SIM", "xem ngay mã qui rờ và thẻ sim"),
            ("CHƯƠNG IV: HÀNH VI, HƯỚNG DẪN CÀI SDK", "chương bốn: hành vi, hướng dẫn cài ét đê ca"),
            ("Mua 2-3kg thịt, 100k một phần, 5*3*2", "Mua 2 đến 3 ki lô gam thịt, 100 nghìn một phần, 5*3*2"),
            ("Gọi 0912.345.678 hoặc +84 912 345 678.", "Gọi không chín một hai ba bốn năm sáu bảy tám hoặc không chín một hai ba bốn năm sáu bảy tám."),
            ("Đây là thế hệ X. Họ khác", "Đây là thế hệ X. Họ khác"),
            ("Thứ 7 và CN nghỉ", "Thứ 7 và xê nờ nghỉ"),
            ("Nước H₂O và ion Ca²⁺", "Nước hát hai ô và ion xê a hai cộng"),
            ("Họp 8h-10h, 7:05 tháng 11/2025, chạy 36h", "Họp 8 giờ đến 10 giờ, 7 giờ 5 phút tháng 11 năm 2025, chạy 36 giờ"),
            ("-5 quả trứng\n-3 quả cam", "5 quả trứng\n3 quả cam"),
            ("-5 quả trứng\n-rau", "5 quả trứng\nrau"),
            ("-5 độ C vào sáng sớm\n-2 độ C vào buổi trưa", "âm 5 độ C vào sáng sớm\nâm 2 độ C vào buổi trưa"),
            ("Tổng chi phí: $50 + $20", "Tổng chi phí: 50 đô la Mỹ + 20 đô la Mỹ"),
            ("Công thức $2 + 3 = 5$", "Công thức 2 + 3 = 5"),
            ("Công thức $2 × 3 = 6$", "Công thức 2 × 3 = 6"),
            ("Tổng $50 + $20 + $30", "Tổng 50 đô la Mỹ + 20 đô la Mỹ + 30 đô la Mỹ"),
            ("Giá $50 + $x^2$", "Giá 50 đô la Mỹ + x^2"),
            ("Giá $50 và công thức $E = mc^2$", "Giá 50 đô la Mỹ và công thức E = mc^2"),
            ("Công thức $E = mc^2$ và giá $50", "Công thức E = mc^2 và giá 50 đô la Mỹ"),
            ("Địa chỉ router là 240.168.100.100", "Địa chỉ router là 240 chấm 168 chấm 100 chấm 100"),
            ("Tổng 100.100.100.100 đồng", "Tổng một trăm tỷ một trăm triệu một trăm nghìn một trăm đồng"),
            ("Tổng 100.100.100.100 kg", "Tổng một trăm tỷ một trăm triệu một trăm nghìn một trăm ki lô gam"),
            ("Ngày lễ 2-9 là Quốc khánh, tỉ lệ 1:20", "Ngày lễ 2-9 là Quốc khánh, tỉ lệ 1:20"),
            ("Cài đặt → Mạng, phiên bản 1.2.3, mục 8.5", "Cài đặt → Mạng, phiên bản 1.2.3, mục 8.5"),
            ("Mua 2tr5, còn 1.200.500 đ", "Mua 2 triệu 5, còn một triệu hai trăm nghìn năm trăm đồng"),
            ("Vua Louis XIV, Đại hội XIII, vitamin C", "Vua Louis mười bốn, Đại hội mười ba, vitamin C"),
            ("Bạn KHÔNG được mở, gặp NSƯT nhé", "Bạn không được mở, gặp nghệ sĩ ưu tú nhé"),
            ("Lãi quý III/2026 và quý 4/2026, mục III/a", "Lãi quý ba năm 2026 và quý bốn năm 2026, mục III/a"),
            ("Phải 45/60, 45/13/2025 và 24/7", "Phải 45/60, 45/13/2025 và 24/7"),
        ] {
            assert_eq!(doc(a), b, "{a}");
        }
    }

    #[test]
    fn dau_mo_khoan_tien_sau_khong_dong_cong_thuc() {
        assert_eq!(doc("Giá $50 + 5 và $20"), "Giá 50 đô la Mỹ + 5 và 20 đô la Mỹ");
        assert_eq!(doc("Giá $50 + 5 và $ 20"), "Giá 50 đô la Mỹ + 5 và 20 đô la Mỹ");
        assert_eq!(doc("Công thức $2 + 3 = 5$ và giá $20"), "Công thức 2 + 3 = 5 và giá 20 đô la Mỹ");
    }

    #[test]
    fn dia_chi_ba_nhom_cuoi_dai_ba_chu_so_khong_doc_thanh_hang_ty() {
        let dia_chi = std::net::Ipv4Addr::new(240, 123, 145, 167);
        assert_eq!(doc(&format!("Địa chỉ router là {dia_chi}.")), "Địa chỉ router là 240 chấm 123 chấm 145 chấm 167.");
        let phien_ban = doc("Phiên bản: .NET 1.2.3.4");
        assert!(phien_ban.contains("1.2.3.4") && !phien_ban.contains("chấm"), "{phien_ban}");
    }

    #[test]
    fn doc_so_du_hang() {
        for (n, c) in [
            (0, "không"), (15, "mười lăm"), (21, "hai mươi mốt"), (104, "một trăm linh bốn"), (1_000, "một nghìn"), (2_005, "hai nghìn không trăm linh năm"),
            (10_014, "mười nghìn không trăm mười bốn"), (1_000_000_000_000, "một nghìn tỷ"), (5_000_020_000, "năm tỷ không trăm hai mươi nghìn"),
        ] {
            assert_eq!(doc_so(n), c);
        }
        assert!(doc_so(u64::MAX).ends_with("sáu trăm mười lăm"));
        assert_eq!(doc_so_viet("99999999999999999999.5"), None, "số quá lớn thì để nguyên");
    }

    #[test]
    fn vi_tri_mo_ho_tinh_tren_ban_tra_ve() {
        let (doc, mo_ho, _) = chuan_hoa("**Gặp**   KH tại UBND, rồi KH&CN và BTC 😊 KH KH");
        let cat = |m: &Value| doc.chars().skip(m["vi_tri"][0].as_u64().unwrap() as usize).take((m["vi_tri"][1].as_u64().unwrap() - m["vi_tri"][0].as_u64().unwrap()) as usize).collect::<String>();
        let ds: Vec<_> = mo_ho.iter().map(|m| (m["chuoi"].as_str().unwrap(), cat(m))).collect();
        let kh = ("KH", "ca hát".to_string());
        assert_eq!(ds, [kh.clone(), ("BTC", "bê tê xê".into()), kh.clone(), kh], "{doc}");
    }

    #[test]
    fn so_day_nfd_moc_co_san_va_vi_tri_mo_ho() {
        let so: BTreeMap<String, String> =
            [("HN".into(), "hồ nước".into()), ("cafe\u{301}".into(), "cà phê".into())].into_iter().collect();
        let (doc, mo_ho, _) = chuan_hoa_voi_so("HN rồi KH, uống café, giữ \u{e000}0\u{e001} nguyên", &so);
        assert!(doc.starts_with("hồ nước rồi ca hát"), "{doc}");
        assert!(doc.contains("uống cà phê"), "{doc}");
        assert!(doc.contains("\u{e000}0\u{e001}"), "{doc}");
        let m = &mo_ho[0];
        let (dau, cuoi) = (m["vi_tri"][0].as_u64().unwrap() as usize, m["vi_tri"][1].as_u64().unwrap() as usize);
        assert_eq!(doc.chars().skip(dau).take(cuoi - dau).collect::<String>(), "ca hát", "{doc}");
        // Dấu tổ hợp sau «HN» vẫn là một phần của chữ, không thay trọn từ.
        assert!(!chuan_hoa_voi_so("HN\u{309} nhé", &so).0.contains("hồ nước"));
        // Cách đọc chứa đúng chữ của mốc kế tiếp không bị thay chồng.
        let so2: BTreeMap<String, String> =
            [("HN".into(), "\u{e000}1\u{e001}".into()), ("AB".into(), "x".into())].into_iter().collect();
        assert_eq!(chuan_hoa_voi_so("HN AB", &so2).0, "\u{e000}1\u{e001} x");
    }

    #[test]
    fn so_day_giu_nguyen_cum_viet_tat_va_uu_tien_ca_cum() {
        let mut so = BTreeMap::from([
            ("KH".to_string(), "khách hàng".to_string()),
            ("CN".to_string(), "chủ nhật".to_string()),
        ]);
        let chu = "Bộ KH&CN gặp KH vào CN";
        assert_eq!(chuan_hoa_voi_so(chu, &so).0, "Bộ Khoa học và Công nghệ gặp khách hàng vào chủ nhật");
        so.insert("KH&CN".into(), "cụm đã dạy".into());
        assert_eq!(chuan_hoa_voi_so(chu, &so).0, "Bộ cụm đã dạy gặp khách hàng vào chủ nhật");
    }

    #[test]
    fn so_day_giu_ngu_canh_trinh_bay_va_dau_am() {
        let so = BTreeMap::from([
            ("HN".to_string(), "hồ nước".to_string()),
            ("HN:".to_string(), "hồ nước:".to_string()),
        ]);
        for (chu, can) in [
            ("**HN** và [HN](https://vi-du.example/x)", "hồ nước và hồ nước"),
            ("HN -5°C", "hồ nước âm 5 độ C"),
            ("Kho HN:-5 quả trứng", "Kho hồ nước:âm 5 quả trứng"),
            ("Kho HN:-5 quả trứng\n-3 quả cam", "Kho hồ nước:âm 5 quả trứng\nâm 3 quả cam"),
            ("HN -5°C\n-3°C", "hồ nước âm 5 độ C\nâm 3 độ C"),
        ] {
            assert_eq!(chuan_hoa_voi_so(chu, &so).0, can, "{chu}");
        }
    }

    #[test]
    fn so_day_khong_nham_ky_tu_goc_va_khong_thay_chong() {
        let so = BTreeMap::from([
            ("HN".to_string(), "AB 2kg".to_string()),
            ("AB".to_string(), "đã dạy".to_string()),
        ]);
        // Phủ hết vùng ký tự mà cách cũ dùng để chọn mốc.
        let rieng: String = (0xe000..=0xf8ff).filter_map(char::from_u32).collect();
        let chu = format!("{rieng} \u{e000}0\u{e001} HN AB, 2kg");
        let (doc, _, _) = chuan_hoa_voi_so(&chu, &so);
        assert_eq!(doc, format!("{rieng} \u{e000}0\u{e001} AB 2kg đã dạy, 2 ki lô gam"));
    }

    #[test]
    fn so_hong_thi_kiem_suc_khoe_trang_thai_deu_bao_loi() {
        let goc = std::env::temp_dir().join(format!("doc-viet-tat-so-hong-{}", std::process::id()));
        std::fs::create_dir_all(&goc).expect("tạo thư mục tạm");
        std::fs::write(tep_so(&goc), "không phải JSON").expect("ghi sổ hỏng");
        let m = DocVietTat { id: "thu".into(), tien_to: "thu".into(), goc: Arc::new(goc.clone()) };
        let may = tokio::runtime::Builder::new_current_thread().build().expect("tạo máy chạy");
        let (kiem, suc_khoe, trang_thai) = may.block_on(async {
            let kiem = m.kiem().await;
            let suc_khoe = m.suc_khoe().await;
            let trang_thai = m.trang_thai(vec!["thu.chuan_hoa".into()]).await.expect("trạng thái");
            (kiem, suc_khoe, trang_thai)
        });
        let _ = std::fs::remove_dir_all(&goc);
        assert!(kiem.is_err());
        assert_eq!(suc_khoe["ok"], false, "{suc_khoe}");
        assert_eq!(trang_thai["thu.chuan_hoa"]["hop_le"], false, "{trang_thai:?}");
        assert_eq!(trang_thai["thu.chuan_hoa"]["gia_tri"], Value::Null, "{trang_thai:?}");
        assert!(trang_thai["thu.chuan_hoa"]["loi"].as_str().is_some_and(|l| !l.is_empty()));
    }

    #[test]
    fn chuoi_xau_khong_treo() {
        let hat = ["a", "9", ",.", " ", "-", "(", "A", "1.", "H2", "- ", "a1", "$", "$1", "|a|\n", "*", "`", "#", "[a](", "https://a.vn/ ", "a@b.vn ", "KH ", "UBND.", "IX/", "9:", "9h", "9/", "Ba ", "→", "²", "\u{301}", "😊", "P.", "0", "đ", "1đ/", "CỘNG HOÀ\n", "((---***###[[[1.4...a-b", "\\frac{1}{"];
        for h in hat {
            let s: String = h.chars().cycle().take(TRAN_KY_TU).collect();
            let dau = Instant::now();
            chuan_hoa(&s);
            assert!(dau.elapsed().as_millis() < 1500, "{h:?} mất {:?}", dau.elapsed());
        }
    }
}
