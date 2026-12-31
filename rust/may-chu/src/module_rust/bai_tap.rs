//! Ngân hàng câu hỏi và cách so đáp án của module `tro-ly-giao-vien`: thuần tính toán, không hỏi AI, không đọc ghi đĩa.
//!
//! Chủ đề chỉ được lấy từ đây khi hiểu TRỌN lời người dùng ghi. «Cộng phân số» không phải «cộng»: chủ đề không hiểu hết thì trả rỗng để
//! nơi gọi nhờ AI soạn, không đưa bài lạc đề.

use std::collections::HashSet;
use std::sync::LazyLock;

use rand::Rng;
use rand::seq::SliceRandom;
use regex::Regex;
use serde::Deserialize;

#[derive(Deserialize)]
struct Nhom {
    id: String,
    ten: String,
    /// Lớp từ, lớp đến, đề, các đáp án chấp nhận.
    cau: Vec<(u8, u8, String, Vec<String>)>,
}

#[derive(Deserialize)]
struct Kho {
    anh: Vec<Nhom>,
    viet: Vec<Nhom>,
    ky_nang_anh: Vec<(u8, u8, Vec<String>)>,
    mach_toan: Vec<(u8, u8, Vec<String>)>,
}

static KHO: LazyLock<Kho> = LazyLock::new(|| serde_json::from_str(include_str!("bai_tap.json")).expect("bai_tap.json đi kèm mã, có bài thử"));

/// Một câu hỏi. Không có đáp án là câu tự luận.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Cau {
    pub de: String,
    pub dap: Vec<String>,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum DoKho {
    De,
    Vua,
    Kho,
}

/// Chữ thường, mỗi khoảng trắng một dấu cách, bỏ dấu câu hai đầu.
fn chuan(s: &str) -> String {
    s.to_lowercase().replace(['’', '‘'], "'").split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Kỹ năng tiếng Anh của một lớp: (mã, tên).
/// Chỉ kể kỹ năng ngân hàng có câu cho đúng lớp đó, nên không gợi ý thì quá khứ cho lớp 3.
pub(super) fn ky_nang_anh(lop: u8) -> Vec<(&'static str, &'static str)> {
    let kho = &*KHO;
    let ma = kho.ky_nang_anh.iter().find(|(a, b, _)| (*a..=*b).contains(&lop)).map_or(&[][..], |k| &k.2);
    let du = |n: &&Nhom| n.cau.iter().filter(|c| (c.0..=c.1).contains(&lop)).count() >= 2;
    ma.iter().filter_map(|m| kho.anh.iter().find(|n| n.id == *m)).filter(du).map(|n| (n.id.as_str(), n.ten.as_str())).collect()
}

/// Mạch kiến thức của môn ở lớp đó; môn chưa có bảng thì `None`.
pub(super) fn mach(mon: &str, lop: u8) -> Option<Vec<&'static str>> {
    let ten = |ds: &'static [Nhom]| ds.iter().map(|n| n.ten.as_str()).collect();
    match mon {
        "toan" => KHO.mach_toan.iter().find(|(a, b, _)| (*a..=*b).contains(&lop)).map(|k| k.2.iter().map(String::as_str).collect()),
        "anh" => Some(ky_nang_anh(lop).into_iter().map(|k| k.1).collect()),
        "tviet" => Some(ten(&KHO.viet)),
        _ => None,
    }
}

/// Nhiều nhất `so` câu khác nhau đúng môn, lớp, chủ đề. Rỗng khi ngân hàng không có hoặc không hiểu hết chủ đề.
pub(super) fn chon(mon: &str, lop: u8, chu_de: &str, so: usize, kho: DoKho) -> Vec<Cau> {
    let mut rng = rand::thread_rng();
    let chu_de = chuan(chu_de);
    let nhom: &[Nhom] = match mon {
        "toan" => return doc_chu_de_toan(&chu_de, lop).map_or_else(Vec::new, |b| toan(&b, lop, so, kho, &mut rng)),
        "anh" => &KHO.anh,
        "tviet" => &KHO.viet,
        _ => return Vec::new(),
    };
    let cua_lop = ky_nang_anh(lop);
    let hop = |n: &&Nhom| match chu_de.as_str() {
        "" => mon != "anh" || cua_lop.iter().any(|k| k.0 == n.id),
        c => c == n.id || c == n.ten.to_lowercase(),
    };
    let mut ds: Vec<Cau> = nhom.iter().filter(hop).flat_map(|n| &n.cau).filter(|c| (c.0..=c.1).contains(&lop)).map(|c| Cau { de: c.2.clone(), dap: c.3.clone() }).collect();
    ds.shuffle(&mut rng);
    // Ngân hàng có hai đề giống nhau thì vẫn chỉ lấy một, đúng lời hứa «câu khác nhau» ở trên.
    let mut da = HashSet::new();
    ds.retain(|c| da.insert(c.de.clone()));
    ds.truncate(so);
    ds
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Phep {
    Cong,
    Tru,
    Nhan,
    Chia,
    DongHo,
    DoDai,
}

#[derive(PartialEq, Debug)]
struct BaiToan {
    phep: Vec<Phep>,
    /// Số lớn nhất được xuất hiện, kể cả kết quả.
    pham_vi: Option<u64>,
    /// Phải có nhớ, có mượn (`true`) hay không được có (`false`).
    nho: Option<bool>,
    /// Bảng nhân, bảng chia của số này.
    bang: Option<u64>,
}

/// Chủ đề toán hiểu trọn vẹn. Trống thì lấy bốn phép tính của lớp 1–5; lớp lớn hơn không tự đoán.
fn doc_chu_de_toan(s: &str, lop: u8) -> Option<BaiToan> {
    use Phep::*;
    static MAU: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"^(?:phép |phép tính |bảng )?(cộng trừ nhân chia|cộng|trừ|nhân|chia|cửu chương|đồng hồ|xem đồng hồ|độ dài|đo độ dài)(?:(?: và |, | )(cộng|trừ|nhân|chia))?(?: (\d{1,2}))?( có nhớ| có mượn| không nhớ| không mượn)?(?: trong phạm vi (\d{1,6}))?$").expect("mẫu")
    });
    if s.is_empty() {
        let phep = match lop {
            1 | 2 => vec![Cong, Tru],
            3..=5 => vec![Cong, Tru, Nhan, Chia],
            _ => return None,
        };
        return Some(BaiToan { phep, pham_vi: None, nho: None, bang: None });
    }
    let c = MAU.captures(s)?;
    let mot = |t: &str| match t {
        "cộng" => vec![Cong],
        "trừ" => vec![Tru],
        "nhân" | "cửu chương" => vec![Nhan],
        "chia" => vec![Chia],
        "cộng trừ nhân chia" => vec![Cong, Tru, Nhan, Chia],
        "độ dài" | "đo độ dài" => vec![DoDai],
        _ => vec![DongHo],
    };
    let mut phep = mot(&c[1]);
    phep.extend(c.get(2).map(|t| mot(t.as_str())).unwrap_or_default());
    let so = |i: usize| c.get(i).and_then(|m| m.as_str().parse::<u64>().ok());
    let b = BaiToan { pham_vi: so(5), nho: c.get(4).map(|m| m.as_str().contains(" có ")), bang: so(3), phep };
    let chi = |ds: &[Phep]| b.phep.iter().all(|p| ds.contains(p));
    // «cộng 5», «nhân có nhớ»: ghép lạ thì coi như không hiểu.
    let hop = (b.bang.is_none() || (chi(&[Nhan, Chia]) && b.bang.is_some_and(|n| (2..=10).contains(&n))))
        && (b.nho.is_none() || chi(&[Cong, Tru]))
        && (b.pham_vi.is_none() || (chi(&[Cong, Tru]) && b.pham_vi.is_some_and(|n| n >= 10)));
    hop.then_some(b)
}

fn toan(b: &BaiToan, lop: u8, so: usize, kho: DoKho, rng: &mut impl Rng) -> Vec<Cau> {
    let (mut ra, mut da) = (Vec::new(), HashSet::new());
    for i in 0..so * 40 {
        if ra.len() == so {
            break;
        }
        if let Some(c) = mot_bai_toan(b, b.phep[i % b.phep.len()], lop, kho, rng).filter(|c| da.insert(c.de.clone())) {
            ra.push(c);
        }
    }
    ra
}

/// Cộng hai số có phát sinh nhớ ở bất kỳ hàng nào không.
fn co_nho_cong(x: u64, y: u64) -> bool {
    let (mut a, mut b, mut nho_sang, mut co) = (x, y, 0_u64, false);
    while a > 0 || b > 0 {
        let t = a % 10 + b % 10 + nho_sang;
        co |= t >= 10;
        nho_sang = u64::from(t >= 10);
        a /= 10;
        b /= 10;
    }
    co
}

/// Trừ hai số (`x > y`) có phát sinh mượn ở bất kỳ hàng nào không.
fn co_muon_tru(x: u64, y: u64) -> bool {
    let (mut a, mut b, mut muon, mut co) = (x, y, 0_u64, false);
    while a > 0 || b > 0 {
        let can = b % 10 + muon;
        co |= a % 10 < can;
        muon = u64::from(a % 10 < can);
        a /= 10;
        b /= 10;
    }
    co
}

/// Sinh thử một bài; không đúng điều kiện nhớ, mượn hay phạm vi thì `None` để thử lại.
fn mot_bai_toan(b: &BaiToan, phep: Phep, lop: u8, kho: DoKho, rng: &mut impl Rng) -> Option<Cau> {
    use Phep::*;
    let tran = b.pham_vi.unwrap_or(match lop {
        1 => 20,
        2 => 100,
        3 => 1000,
        _ => 100_000,
    });
    // Dễ thì số nhỏ và không nhớ, khó thì số lớn và có nhớ; người dùng nêu rõ thì theo người dùng.
    let nho = b.nho.or(match kho {
        DoKho::De => Some(false),
        DoKho::Vua => None,
        DoKho::Kho => Some(true),
    });
    let tran_dung = if kho == DoKho::De { (tran / 2).max(10) } else { tran };
    let day = if kho == DoKho::Kho { tran_dung / 3 } else { 1 };
    let cau = |de: String, dap: String| Some(Cau { de, dap: vec![dap] });
    match phep {
        Cong => {
            let tong = rng.gen_range(day.max(3)..=tran_dung);
            let x = rng.gen_range(1..tong);
            let y = tong - x;
            // «Có nhớ» lấy nhớ ngay hàng đơn vị (chặt hơn, vẫn là có nhớ); «không nhớ» cấm nhớ ở mọi hàng, vd 150 + 160.
            (nho.is_none_or(|n| if n { x % 10 + y % 10 >= 10 } else { !co_nho_cong(x, y) })).then_some(())?;
            cau(format!("Tính: {x} + {y} = ?"), tong.to_string())
        }
        Tru => {
            let x = rng.gen_range(day.max(3)..=tran_dung);
            let y = rng.gen_range(1..x);
            // Như phép cộng: «có mượn» mượn ngay hàng đơn vị; «không mượn» cấm mượn ở mọi hàng, vd 310 − 150.
            (nho.is_none_or(|n| if n { x % 10 < y % 10 } else { !co_muon_tru(x, y) })).then_some(())?;
            cau(format!("Tính: {x} − {y} = ?"), (x - y).to_string())
        }
        Nhan if b.bang.is_some() || lop <= 3 || kho == DoKho::De => {
            let (x, y) = (b.bang.unwrap_or_else(|| rng.gen_range(2..=9)), rng.gen_range(1..=10));
            cau(format!("Tính: {x} × {y} = ?"), (x * y).to_string())
        }
        Nhan => {
            let (x, y) = (rng.gen_range(12..=999), rng.gen_range(if kho == DoKho::Kho { 11..=99 } else { 2..=9 }));
            cau(format!("Tính: {x} × {y} = ?"), (x * y).to_string())
        }
        Chia => {
            let lon = b.bang.is_none() && lop > 3 && kho != DoKho::De;
            let chia = b.bang.unwrap_or_else(|| if lon && kho == DoKho::Kho { rng.gen_range(11..=49) } else { rng.gen_range(2..=9) });
            let thuong = if lon { rng.gen_range(12..=250) } else { rng.gen_range(1..=10) };
            cau(format!("Tính: {} : {chia} = ?", chia * thuong), thuong.to_string())
        }
        DongHo => {
            let gio = rng.gen_range(1..=11_u64);
            if kho == DoKho::De {
                return cau(format!("Kim ngắn chỉ số {gio}, kim dài chỉ số 12. Đồng hồ chỉ mấy giờ?"), format!("{gio} giờ"));
            }
            let phut = rng.gen_range(1..=11_u64) * 5;
            let them = rng.gen_range(2..=if kho == DoKho::Kho { 11 } else { 6_u64 }) * 5;
            let sau = gio * 60 + phut + them;
            (sau % 60 != 0).then_some(())?;
            cau(format!("Bây giờ là {gio} giờ {phut} phút. Sau {them} phút nữa là mấy giờ mấy phút?"), format!("{} giờ {} phút", sau / 60, sau % 60))
        }
        DoDai => {
            let doi: &[(&str, &str, u64)] = if lop <= 2 { &[("dm", "cm", 10), ("m", "dm", 10), ("m", "cm", 100)] } else { &[("m", "cm", 100), ("km", "m", 1000), ("dm", "mm", 100), ("m", "mm", 1000)] };
            let &(lon, be, lan) = doi.choose(rng)?;
            let n = rng.gen_range(1..=9_u64);
            match kho {
                DoKho::De => cau(format!("Điền số: {n} {lon} = … {be}"), (n * lan).to_string()),
                DoKho::Vua if rng.r#gen() => cau(format!("Điền số: {} {be} = … {lon}", n * lan), n.to_string()),
                _ => {
                    let le = rng.gen_range(1..lan);
                    cau(format!("Điền số: {n} {lon} {le} {be} = … {be}"), (n * lan + le).to_string())
                }
            }
        }
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum SoKhop {
    /// Trùng đáp án.
    Dung,
    /// Câu dài hơn, có chứa đáp án.
    Chua,
    /// Đáp án là số và bài làm ra số khác.
    Sai,
    /// Không so được chắc chắn: cần AI hoặc thầy cô xem.
    KhongChac,
}

/// Các giá trị một cụm số có thể mang: «1.000» là một nghìn hoặc một; «3,5» là ba phẩy năm.
fn gia_tri(s: &str) -> Vec<f64> {
    let (am, s) = s.strip_prefix(['-', '−']).map_or((1.0, s), |s| (-1.0, s));
    let mot = |t: &str| -> Vec<f64> {
        let tron: String = t.chars().filter(char::is_ascii_digit).collect();
        let nhom = |d: char| t.split(d).skip(1).all(|p| p.len() == 3);
        let mut ra = Vec::new();
        match t.rfind(['.', ',']) {
            None => ra.extend(t.parse::<f64>().ok()),
            Some(i) => {
                let phan: String = t[..i].chars().filter(char::is_ascii_digit).collect();
                let co_hai = t.contains('.') && t.contains(',');
                if co_hai || t.matches(['.', ',']).count() == 1 {
                    ra.extend(format!("{phan}.{}", &t[i + 1..]).parse::<f64>().ok());
                }
                if !co_hai && (nhom('.') && t.contains('.') || nhom(',') && t.contains(',')) {
                    ra.extend(tron.parse::<f64>().ok());
                }
            }
        }
        ra
    };
    match s.split_once('/') {
        Some((t, m)) => mot(t).iter().flat_map(|t| mot(m).into_iter().filter(|m| *m != 0.0).map(move |m| am * t / m)).collect(),
        None => mot(s).into_iter().map(|v| am * v).collect(),
    }
}

/// Các số trong câu theo thứ tự, kèm đơn vị viết ngay sau số (rỗng nếu không có). Dấu trừ đứng sau một số là phép trừ, không phải số âm.
fn so_kem_don_vi(s: &str) -> Vec<(Vec<f64>, String)> {
    static MAU: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[-−]?\d+(?:[.,]\d+)*(?:/\d+(?:[.,]\d+)*)?").expect("mẫu"));
    MAU.find_iter(s).map(|m| {
        let truoc = s[..m.start()].trim_end().chars().next_back();
        let tru = truoc.is_some_and(|c| c.is_ascii_digit() || c == ')');
        let sau = s[m.end()..].trim_start_matches(' ');
        let don_vi: String = sau.chars().take_while(|c| c.is_alphabetic()).collect();
        (gia_tri(if tru { m.as_str().trim_start_matches(['-', '−']) } else { m.as_str() }), don_vi)
    }).collect()
}

fn cac_so(s: &str) -> Vec<Vec<f64>> {
    so_kem_don_vi(s).into_iter().map(|(v, _)| v).collect()
}

/// Viết tắt đơn vị về một dạng: «7h45» là 7 giờ 45 phút.
fn chuan_don_vi(u: &str) -> &str {
    match u {
        "h" | "hr" | "hrs" | "gio" | "tiếng" => "giờ",
        "p" | "ph" | "min" | "mins" | "phut" => "phút",
        "s" | "sec" | "secs" | "giay" => "giây",
        "mét" | "met" => "m",
        "lít" | "lit" => "l",
        "gam" => "g",
        _ => u,
    }
}

/// Đơn vị đo lường: (nhóm, hệ số về đơn vị gốc của nhóm) để quy đổi khi so, vd 180 phút = 3 giờ. Đơn vị đếm (quả, cái) không có ở đây.
fn he_so_don_vi(u: &str) -> Option<(&'static str, f64)> {
    Some(match u {
        "giây" => ("thời gian", 1.0),
        "phút" => ("thời gian", 60.0),
        "giờ" => ("thời gian", 3_600.0),
        "ngày" => ("thời gian", 86_400.0),
        "tuần" => ("thời gian", 604_800.0),
        "mm" => ("độ dài", 1.0),
        "cm" => ("độ dài", 10.0),
        "dm" => ("độ dài", 100.0),
        "m" => ("độ dài", 1_000.0),
        "km" => ("độ dài", 1_000_000.0),
        "mg" => ("khối lượng", 0.001),
        "g" => ("khối lượng", 1.0),
        "kg" => ("khối lượng", 1_000.0),
        "yến" => ("khối lượng", 10_000.0),
        "tạ" => ("khối lượng", 100_000.0),
        "tấn" => ("khối lượng", 1_000_000.0),
        "ml" => ("thể tích", 1.0),
        "cl" => ("thể tích", 10.0),
        "dl" => ("thể tích", 100.0),
        "l" => ("thể tích", 1_000.0),
        _ => return None,
    })
}

/// Đáp án là một kết quả số: có số, và chữ kèm theo chỉ là đơn vị.
fn la_so(dap: &str) -> bool {
    let chu = dap.split(|c: char| !c.is_alphabetic()).filter(|t| !t.is_empty()).count();
    let so = cac_so(dap).len();
    so > 0 && chu <= so + 1
}

fn bo_dau_cuoi(s: &str) -> &str {
    s.trim_matches(|c: char| c.is_whitespace() || matches!(c, '.' | '!' | '?' | '"' | '«' | '»' | '“' | '”'))
}

/// So bài làm với các đáp án chấp nhận được.
pub(super) fn so_dap_an(dap: &[String], bai: &str) -> SoKhop {
    let bai = chuan(bai);
    let mut co_so = false;
    let mut chua = false;
    for d in dap.iter().map(|d| chuan(d)).filter(|d| !d.is_empty()) {
        let (a, b) = (bo_dau_cuoi(&bai), bo_dau_cuoi(&d));
        // Đáp án chỉ là một dấu câu thì so nguyên văn.
        if bai == d || (!b.is_empty() && a == b) {
            return SoKhop::Dung;
        }
        if la_so(&d) {
            co_so = true;
            let (cua_bai, dung) = (so_kem_don_vi(&bai), so_kem_don_vi(&d));
            // Kết quả đứng cuối bài làm: so đúng ngần ấy số cuối cùng. Hai bên đều là đơn vị đo nhận ra được thì phải
            // cùng nhóm và quy đổi (3 giờ khác 3 phút, bằng 180 phút); còn lại chỉ so số («3 ạ», «7:45», đơn vị đếm).
            if cua_bai.len() >= dung.len() && cua_bai[cua_bai.len() - dung.len()..].iter().zip(&dung).all(|((so_bai, dv_bai), (so_dung, dv_dung))| {
                let (dv_bai, dv_dung) = (chuan_don_vi(dv_bai), chuan_don_vi(dv_dung));
                let (he_bai, he_dung) = match (he_so_don_vi(dv_bai), he_so_don_vi(dv_dung)) {
                    (Some((nhom_bai, f_bai)), Some((nhom_dung, f_dung))) if nhom_bai == nhom_dung => (f_bai, f_dung),
                    (Some(_), Some(_)) => return false,
                    _ => (1.0, 1.0),
                };
                so_bai.iter().any(|x| so_dung.iter().any(|y| (x * he_bai - y * he_dung).abs() <= 1e-9 * (y * he_dung).abs().max(1.0)))
            }) {
                return SoKhop::Dung;
            }
        } else if b.chars().any(char::is_alphanumeric) {
            let bien = |c: Option<char>| c.is_none_or(|c| !c.is_alphanumeric());
            chua |= a.match_indices(b).any(|(i, _)| (bien(a[..i].chars().next_back()) || !b.starts_with(char::is_alphanumeric)) && bien(a[i + b.len()..].chars().next()));
        }
    }
    match (chua, co_so && !cac_so(&bai).is_empty()) {
        (true, _) => SoKhop::Chua,
        (_, true) => SoKhop::Sai,
        _ => SoKhop::KhongChac,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn so(dap: &str, bai: &str) -> SoKhop {
        so_dap_an(&[dap.to_string()], bai)
    }

    #[test]
    fn so_dap_an_bang_so() {
        use SoKhop::*;
        for (dap, bai, kq) in [
            ("12", "12", Dung), ("12", "7 + 5 = 12", Dung), ("12", "Đáp số: 12 quả", Dung), ("12", "18", Sai),
            // Bản Python thấy «5» trong «15» là chấm đúng.
            ("5", "15", Sai), ("5", "50", Sai), ("7", "10-3", Sai), ("7", "10 - 3 = 7", Dung), ("-3", "x = -3", Dung), ("-3", "3", Sai), ("3", "10 − 3", Dung),
            ("1000", "1.000", Dung), ("1.000", "1000", Dung), ("3,5", "3.5", Dung), ("1.234,5", "1234,5", Dung), ("0,5", "1/2", Dung), ("1/2", "2", Sai), ("1/2", "2/4", Dung),
            ("7 giờ 45 phút", "7h45", Dung), ("7 giờ 45 phút", "7:45", Dung), ("7 giờ 45 phút", "8 giờ 45", Sai), ("7 giờ 45 phút", "45", Sai),
            ("3 giờ", "3 phút", Sai), ("3 giờ", "180 phút", Dung), ("3 giờ", "3h", Dung), ("5 cm", "50 mm", Dung), ("5 cm", "5 m", Sai), ("12 quả", "12 cái", Dung),
            ("12", "mười hai", KhongChac), ("12", "", KhongChac),
            ("3 giờ", "3 ạ", Dung), ("3 giờ", "3 nhé", Dung), ("5 cm", "5 xăng-ti-mét", Dung), ("5 cm", "5 nhé", Dung),
            ("-5", "Kết quả là -5", Dung), ("-5", "Kết quả là 5", Sai),
        ] {
            assert_eq!(so(dap, bai), kq, "{dap} / {bai}");
        }
    }

    #[test]
    fn so_dap_an_bang_chu() {
        use SoKhop::*;
        for (dap, bai, kq) in [
            ("goes", "Goes.", Dung), ("goes", "She goes to school every day.", Chua), ("go", "goes", KhongChac), ("động từ", "Động  từ", Dung), ("động từ", "danh từ", KhongChac),
            ("?", "?", Dung), (".", "Hôm nay trời đẹp.", KhongChac), ("trưa", "buổi trưa", Chua), ("is", "this", KhongChac),
            ("'s reading", "She’s reading a book", Chua), ("I'm fine", "I’m fine, thank you", Chua), ("bay", "bày", KhongChac),
        ] {
            assert_eq!(so(dap, bai), kq, "{dap} / {bai}");
        }
        assert_eq!(so_dap_an(&["a".into(), "b".into()], "B"), Dung);
        assert_eq!(so_dap_an(&[], "gì đó"), KhongChac);
    }

    #[test]
    fn chu_de_toan_phai_hieu_tron() {
        use Phep::*;
        let d = |s: &str| doc_chu_de_toan(s, 3);
        assert_eq!(d("cộng trong phạm vi 100").map(|b| (b.phep, b.pham_vi)), Some((vec![Cong], Some(100))));
        assert_eq!(d("trừ có mượn").map(|b| b.nho), Some(Some(true)));
        assert_eq!(d("cộng và trừ không nhớ trong phạm vi 1000").map(|b| (b.phep, b.nho)), Some((vec![Cong, Tru], Some(false))));
        assert_eq!(d("bảng nhân 7").map(|b| (b.phep, b.bang)), Some((vec![Nhan], Some(7))));
        assert_eq!(d("").map(|b| b.phep.len()), Some(4));
        for la in ["cộng phân số", "nhân đa thức", "đạo hàm", "phép chia có dư", "cộng 5", "nhân có nhớ", "trừ số thập phân", "bảng nhân 99", "cộng trong phạm vi 1"] {
            assert_eq!(d(la), None, "{la}");
        }
        assert_eq!(doc_chu_de_toan("", 8), None, "lớp lớn không tự đoán");
    }

    #[test]
    fn bai_toan_sinh_ra_dung_dap_an_va_dung_dieu_kien() {
        let phep = Regex::new(r"^Tính: (\d+) (.) (\d+) = \?$").expect("mẫu");
        for lop in 1..=5 {
            for kho in [DoKho::De, DoKho::Vua, DoKho::Kho] {
                for cd in ["", "cộng", "trừ", "nhân", "chia", "đồng hồ", "độ dài", "bảng nhân 6", "bảng chia 7", "cộng có nhớ trong phạm vi 100", "trừ không mượn trong phạm vi 100"] {
                    let ds = chon("toan", lop, cd, 10, kho);
                    // Lớp 1 dễ chỉ có 11 mặt đồng hồ, bảng nhân có 10 bài: vẫn đủ mười câu khác nhau.
                    assert_eq!(ds.len(), 10, "lớp {lop} {kho:?} {cd}");
                    assert_eq!(ds.iter().map(|c| &c.de).collect::<HashSet<_>>().len(), 10);
                    for c in &ds {
                        assert_eq!(so_dap_an(&c.dap, &c.dap[0]), SoKhop::Dung);
                        let Some(m) = phep.captures(&c.de) else { continue };
                        let (x, y, r) = (m[1].parse::<u64>().expect("số"), m[3].parse::<u64>().expect("số"), c.dap[0].parse::<u64>().expect("số"));
                        let dung = match &m[2] {
                            "+" => x + y == r,
                            "−" => x == y + r,
                            "×" => x * y == r,
                            _ => x == y * r,
                        };
                        assert!(dung, "{c:?}");
                        if cd.ends_with("phạm vi 100") {
                            assert!(x.max(y).max(r) <= 100 && if cd.starts_with("cộng") { x % 10 + y % 10 >= 10 } else { x % 10 >= y % 10 }, "{c:?}");
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn khong_nho_khong_muon_o_moi_hang() {
        assert!(co_nho_cong(150, 160) && co_muon_tru(310, 150) && !co_nho_cong(150, 140) && !co_muon_tru(350, 150));
        let phep = Regex::new(r"^Tính: (\d+) (.) (\d+) = \?$").expect("mẫu");
        for cd in ["cộng không nhớ trong phạm vi 1000", "trừ không mượn trong phạm vi 1000"] {
            let ds = chon("toan", 3, cd, 10, DoKho::Vua);
            assert_eq!(ds.len(), 10, "{cd}");
            for c in &ds {
                let m = phep.captures(&c.de).expect("đề tính");
                let (x, y) = (m[1].parse::<u64>().expect("số"), m[3].parse::<u64>().expect("số"));
                assert!(if cd.starts_with("cộng") { !co_nho_cong(x, y) } else { !co_muon_tru(x, y) }, "{c:?}");
            }
        }
    }

    #[test]
    fn chon_anh_va_tieng_viet_khong_lap_de() {
        for (mon, lop) in [("anh", 8), ("tviet", 3)] {
            let ds = chon(mon, lop, "", 10, DoKho::Vua);
            assert_eq!(ds.iter().map(|c| &c.de).collect::<HashSet<_>>().len(), ds.len(), "{mon}");
        }
    }

    #[test]
    fn ngan_hang_du_va_dap_an_tu_khop() {
        for (ds, mon) in [(&KHO.anh, "anh"), (&KHO.viet, "tviet")] {
            for n in ds {
                for c in &n.cau {
                    assert!(1 <= c.0 && c.0 <= c.1 && c.1 <= 12 && !c.2.is_empty(), "{}", c.2);
                    assert!(c.3.iter().all(|d| so_dap_an(&c.3, d) == SoKhop::Dung), "{}", c.2);
                }
            }
            for lop in 1..=if mon == "anh" { 12 } else { 5 } {
                assert_eq!(chon(mon, lop, "", 10, DoKho::Vua).len(), 10, "{mon} lớp {lop}");
            }
        }
        for lop in 1..=12 {
            for (ma, ten) in ky_nang_anh(lop) {
                assert!(chon("anh", lop, ma, 3, DoKho::Vua).len() >= 2, "{ma} lớp {lop}");
                assert_eq!(chon("anh", lop, &ten.to_uppercase(), 3, DoKho::Vua).len(), chon("anh", lop, ma, 3, DoKho::Vua).len());
            }
            assert!(ky_nang_anh(lop).len() >= 5, "lớp {lop}");
            assert!(mach("toan", lop).is_some_and(|m| !m.is_empty()) && mach("ly", lop).is_none());
        }
        assert!(chon("anh", 8, "song ngữ lạ", 5, DoKho::Vua).is_empty() && chon("ly", 8, "", 5, DoKho::Vua).is_empty() && chon("toan", 8, "", 5, DoKho::Vua).is_empty());
    }
}
