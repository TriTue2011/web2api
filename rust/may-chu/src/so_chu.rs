//! So chữ tiếng Việt dùng chung cho mọi chỗ MÁY TỰ CHỌN theo chữ: trợ lý chọn thiết bị và trí nhớ, cổng MCP tìm công cụ, dò tên
//! nơi chốn trong câu hỏi. Người ta gõ không dấu, gõ sai, gọi tắt, nên không so khớp chuỗi mà chấm điểm (BM25 + độ giống chữ).
//!
//! Dấu (đo 25/12/2026 trên tin người nhà gõ thật: Zalo 20/28, web 12/14 có dấu): mỗi từ tách thành CHỮ CÁI (giữ mũ, móc, «đ») và
//! THANH, qua dạng tách NFD. Nhờ vậy kiểu đặt dấu cũ/mới («hòa»/«hoà», «khỏe»/«khoẻ») tự là một, không cần luật đặt dấu. Dấu chỉ
//! được dùng khi CẢ HAI bên có dấu, và «có dấu» xét theo CẢ ĐOẠN chữ chứ không từng từ: trong «đi sang nhà bà», «sang» là thanh
//! ngang đã biết, không phải từ gõ thiếu dấu. Từ của đoạn không dấu nào (người gõ không dấu, mã thiết bị như `nha.den_bep`) mang
//! dấu [`CHUA_RO`] và được so sau khi bỏ dấu,
//! như cách tìm kiếm giữ cả dạng gốc lẫn dạng bỏ dấu (Elasticsearch `asciifolding` + `preserve_original`). Bỏ dấu cả hai bên làm
//! «bằng»/«sáng» thành «bang»/«sang» (giống 0,75) ⇒ máy tưởng là gõ sai của nhau; có dấu thì «băng»/«sang» chỉ giống 0,5.
//!
//! Không đổi: khoá lưu trữ và định danh (slug, khoá câu quen đã ghi trong kho, chữ cái mục lục) vẫn bỏ dấu, kẻo lệch dữ liệu đã lưu;
//! bộ lọc danh sách của giao diện vẫn bỏ dấu (chỉ cho ra NHIỀU hơn, người tự nhìn).

use std::collections::{HashMap, HashSet};

use unicode_normalization::UnicodeNormalization;

use crate::quan_tri::tien_ich::bo_dau;

const K1: f64 = 1.5;
const B: f64 = 0.75;
/// Từ gõ sai vẫn tính là từ kia khi giống nhau từ mức này; từ càng ngắn càng phải giống, kẻo «bật» thành «bạt».
const GIONG: [(usize, f64); 3] = [(2, 1.0), (4, 0.75), (7, 0.7)];
const GIONG_DAI: f64 = 0.65;
/// Hai từ có dấu cùng chữ cái, chỉ khác thanh («bêp»/«bếp»): vẫn là một từ gõ nhầm dấu, nhưng kém khớp đúng.
pub(crate) const SAI_DAU: f64 = 0.8;

/// Bỏ dấu, bỏ dấu câu, tách từ. Dùng cho khoá lưu trữ và so khớp đúng từng từ không cần dấu.
pub(crate) fn tach_tu(s: &str) -> Vec<String> {
    bo_dau(s).split(|c: char| !c.is_alphanumeric()).filter(|t| !t.is_empty()).map(str::to_string).collect()
}

/// Đuôi của từ thuộc đoạn chữ không gõ dấu chữ nào: chưa rõ thanh. Không phải chữ cái hay chữ số nên không lẫn với chữ thật.
pub(crate) const CHUA_RO: char = '~';

/// Tách từ GIỮ dấu (chữ thường, dạng dựng sẵn NFC) để chấm điểm. «Đoạn» là một vế giữa hai dấu câu: người ta đổi kiểu gõ ở chỗ ngắt
/// («Hồ Tây, ha noi»), ít khi giữa vế. Vế không có dấu nào thì mỗi từ mang đuôi [`CHUA_RO`].
pub(crate) fn tach_tu_dau(s: &str) -> Vec<String> {
    let s: String = s.nfc().collect::<String>().to_lowercase();
    s.split(|c: char| !c.is_alphanumeric() && !c.is_whitespace())
        .flat_map(|ve| {
            let ro = bo_dau(ve) != ve;
            ve.split_whitespace().filter(|t| !t.is_empty()).map(move |t| if ro { t.to_string() } else { format!("{t}{CHUA_RO}") })
        })
        .collect()
}

/// Chữ cái (giữ mũ, móc, «đ») và thanh của một từ: «hoà» và «hòa» đều ra («hoa», huyền).
fn chu_va_thanh(t: &str) -> (String, char) {
    let mut thanh = ' ';
    let chu: String = t
        .nfd()
        .filter(|c| match c {
            '\u{0300}' | '\u{0301}' | '\u{0303}' | '\u{0309}' | '\u{0323}' => {
                thanh = *c;
                false
            }
            _ => true,
        })
        .nfc()
        .collect();
    (chu, thanh)
}

/// Độ khớp của từ gõ `q` với từ `t` (đều từ [`tach_tu_dau`]), 0–1. Dùng để XẾP HẠNG: sai thanh vẫn được [`SAI_DAU`].
pub(crate) fn khop(q: &str, t: &str) -> f64 {
    khop_voi(q, t, SAI_DAU)
}

/// Như [`khop`] nhưng cho chỗ QUYẾT có/không: hai bên đều rõ dấu mà khác thanh thì là hai từ khác nhau («sang»/«sáng»).
pub(crate) fn khop_chac(q: &str, t: &str) -> f64 {
    khop_voi(q, t, 0.0)
}

fn khop_voi(q: &str, t: &str, sai_dau: f64) -> f64 {
    if q == t {
        return 1.0;
    }
    let (q0, t0) = (q.trim_end_matches(CHUA_RO), t.trim_end_matches(CHUA_RO));
    if q0.len() != q.len() || t0.len() != t.len() {
        let (qk, tk) = (bo_dau(q0), bo_dau(t0));
        return if qk == tk { 1.0 } else { la_go_sai(&qk, &tk) };
    }
    let ((qc, qt), (tc, tt)) = (chu_va_thanh(q), chu_va_thanh(t));
    if qc == tc {
        if qt == tt { 1.0 } else { sai_dau }
    } else if la_tu_tran(q) && bo_dau(q) == bo_dau(t) {
        // Từ trần trong vế có dấu («bật den bếp»): có thể quên dấu, có thể là từ thanh ngang thật — gần, không chắc.
        sai_dau
    } else {
        la_go_sai(&qc, &tc)
    }
}

/// Từ không mang dấu nào (kể cả mũ, móc, «đ»), đã bỏ đuôi [`CHUA_RO`].
pub(crate) fn la_tu_tran(t: &str) -> bool {
    let t = t.trim_end_matches(CHUA_RO);
    bo_dau(t) == t
}

/// Độ giống hai từ theo dãy con chung dài nhất: 2·chung / (dài a + dài b).
fn giong(a: &str, b: &str) -> f64 {
    if a == b {
        return 1.0;
    }
    let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    let mut h = vec![0_usize; b.len() + 1];
    for x in &a {
        let mut cheo = 0;
        for (j, y) in b.iter().enumerate() {
            let cu = h[j + 1];
            h[j + 1] = if x == y { cheo + 1 } else { cu.max(h[j]) };
            cheo = cu;
        }
    }
    2.0 * h[b.len()] as f64 / (a.len() + b.len()).max(1) as f64
}

/// Gõ sai hay không, và giống bao nhiêu (0 = không phải gõ sai).
fn la_go_sai(go: &str, that: &str) -> f64 {
    let dai = go.chars().count().max(that.chars().count());
    // Có chữ số là mã, là tên riêng («tầng 2», «cam 12»): sai một chữ số là thứ khác.
    if go != that && (go.chars().chain(that.chars()).any(|c| c.is_ascii_digit()) || go.chars().count().abs_diff(that.chars().count()) > 2) {
        return 0.0;
    }
    let can = GIONG.iter().find(|(d, _)| dai <= *d).map_or(GIONG_DAI, |g| g.1);
    Some(giong(go, that)).filter(|g| *g >= can).unwrap_or(0.0)
}

/// Điểm BM25 của câu trên từng mục (từ đều lấy bằng [`tach_tu_dau`]), đã đưa về 0–1 theo mục cao nhất. Từ hiếm nặng hơn từ hay gặp;
/// từ gõ sai hay sai dấu tính theo [`khop`]. Để xếp hạng.
pub(crate) fn cham(cau: &[String], muc: &[Vec<String>]) -> Vec<f64> {
    cham_voi(cau, muc, khop)
}

/// Như [`cham`] nhưng mỗi từ so bằng [`khop_chac`]: cho chỗ lọc «điểm > 0 là có liên quan».
#[cfg(test)]
pub(crate) fn cham_chac(cau: &[String], muc: &[Vec<String>]) -> Vec<f64> {
    cham_voi(cau, muc, khop_chac)
}

fn cham_voi(cau: &[String], muc: &[Vec<String>], khop: fn(&str, &str) -> f64) -> Vec<f64> {
    let mut diem = vec![0.0; muc.len()];
    let tong: usize = muc.iter().map(Vec::len).sum();
    if cau.is_empty() || tong == 0 {
        return diem;
    }
    let tb = tong as f64 / muc.len() as f64;
    let mut so_muc: HashMap<&str, usize> = HashMap::new();
    for m in muc {
        for t in m.iter().map(String::as_str).collect::<HashSet<_>>() {
            *so_muc.entry(t).or_default() += 1;
        }
    }
    for q in cau.iter().collect::<HashSet<_>>() {
        // Từ có thật trong nhà thì chỉ tính đúng từ đó: «bếp» đã có thì không kéo theo «bệp».
        let dung: HashMap<&str, f64> = so_muc.keys().filter(|t| khop(q, t) >= 1.0).map(|t| (*t, 1.0)).collect();
        let gan: HashMap<&str, f64> =
            if dung.is_empty() { so_muc.keys().map(|t| (*t, khop(q, t))).filter(|(_, g)| *g > 0.0).collect() } else { dung };
        if gan.is_empty() {
            continue;
        }
        let co = |m: &Vec<String>| m.iter().filter_map(|t| gan.get(t.as_str())).copied().fold((0.0, 0.0_f64), |(n, g), x| (n + 1.0, g.max(x)));
        let co_muc: Vec<(f64, f64)> = muc.iter().map(co).collect();
        let df = co_muc.iter().filter(|c| c.0 > 0.0).count() as f64;
        let idf = (1.0 + (muc.len() as f64 - df + 0.5) / (df + 0.5)).ln();
        for (i, (tf, g)) in co_muc.into_iter().enumerate().filter(|(_, c)| c.0 > 0.0) {
            diem[i] += g * idf * (K1 + 1.0) * tf / (tf + K1 * (1.0 - B + B * muc[i].len() as f64 / tb));
        }
    }
    let cao = diem.iter().copied().fold(0.0, f64::max);
    if cao > 0.0 {
        diem.iter_mut().for_each(|d| *d /= cao);
    }
    diem
}

/// Câu có nhắc cụm từ này không (cụm lấy bằng [`tach_tu_dau`]): các từ của cụm đứng liền nhau trong câu, mỗi từ khớp ĐÚNG theo
/// [`khop_chac`] (không đoán gõ sai: đây là quyết định có/không, không phải xếp hạng). So theo TỪ, không theo chuỗi con: «ha nam» không khớp giữa «thanh nam».
pub(crate) fn co_cum(cau: &str, cum: &[String]) -> bool {
    let tu = tach_tu_dau(cau);
    // Từ HAI từ liền nhau trở lên đều trần mà khớp sau khi bỏ dấu («Hồ Tây ha noi»): đó là kiểu gõ không dấu, không phải thanh ngang.
    // Một từ trần đứng riêng («đi sang nhà») thì không đủ để nói vậy.
    let tran = |w: &[String]| cum.len() >= 2 && w.iter().zip(cum).all(|(a, b)| la_tu_tran(a) && bo_dau(a.trim_end_matches(CHUA_RO)) == bo_dau(b.trim_end_matches(CHUA_RO)));
    !cum.is_empty() && tu.windows(cum.len()).any(|w| w.iter().zip(cum).all(|(a, b)| khop_chac(a, b) >= 1.0) || tran(w))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tu(s: &str) -> Vec<String> {
        tach_tu_dau(s)
    }

    #[test]
    fn co_dau_thi_so_co_dau_mot_ben_khong_dau_thi_so_bo_dau() {
        let k = |a: &str, b: &str| khop(&mot(a), &mot(b));
        assert_eq!(k("bằng", "sáng"), 0.0, "có dấu: «băng»/«sang» không phải gõ sai của nhau");
        assert!(k("bang", "sáng") > 0.0, "một bên không dấu thì so như cũ");
        assert_eq!(k("bêp", "bếp"), SAI_DAU);
        assert_eq!(k("hòa", "hoà"), 1.0, "kiểu đặt dấu cũ/mới là một");
        assert_eq!(k("khỏe", "khoẻ"), 1.0);
        assert_eq!(k("bếp", "bep"), 1.0, "mã thiết bị không dấu khớp đúng chữ có dấu");
        assert_eq!(k("ban", "bàn"), 1.0);
        assert!(k("phòngg", "phòng") > 0.0, "gõ thừa chữ vẫn ra");
    }

    fn mot(s: &str) -> String {
        tu(s).remove(0)
    }

    #[test]
    fn co_dau_xet_theo_ca_doan_khong_theo_tung_tu() {
        let sang_ngang = &tu("đi sang nhà bà nhé")[1];
        assert_eq!(khop_chac(sang_ngang, &mot("sáng")), 0.0, "«sang» trong câu có dấu là thanh ngang đã biết");
        assert_eq!(khop(sang_ngang, &mot("sáng")), SAI_DAU, "xếp hạng vẫn coi là gần");
        assert_eq!(khop_chac(&mot("sang"), &mot("sáng")), 1.0, "cả câu không dấu thì chưa rõ thanh");
        assert_eq!(khop_chac(&tu("Hồ Tây, ha noi")[2], &mot("hà")), 1.0, "vế sau dấu phẩy gõ không dấu");
        // Từ trần trong vế có dấu: xếp hạng coi là gần, quyết có/không thì không tự nhận.
        let den = &tu("bật den bếp")[1];
        assert_eq!((khop(den, &mot("đèn")), khop_chac(den, &mot("đèn"))), (SAI_DAU, 0.0));
        assert!(cham(&tu("bật den bếp"), &[tu("Đèn bếp"), tu("Quạt trần")])[0] > 0.0);
        assert_eq!(khop_chac(&mot("nha.den_bep"), &mot("bếp")), 0.0);
        assert_eq!(khop_chac(&tu("nha.den_bep")[2], &mot("bếp")), 1.0, "mã không dấu khớp chữ có dấu");
        let do_sang = vec![tu("Độ sáng")];
        assert_eq!(cham_chac(&tu("đi sang nhà bà nhé"), &do_sang), vec![0.0]);
        assert_eq!(cham_chac(&tu("do sang bao nhieu"), &do_sang), vec![1.0]);
    }

    #[test]
    fn dang_to_hop_va_dung_san_la_mot() {
        assert_eq!(tu("Đe\u{0300}n be\u{0302}\u{0301}p"), tu("Đèn bếp"));
    }

    #[test]
    fn cham_khong_keo_cau_ngoai_le_vao_thiet_bi() {
        let muc: Vec<Vec<String>> = ["Đèn bếp độ sáng", "Quạt trần"].iter().map(|t| tu(t)).collect();
        assert_eq!(cham(&tu("1 inch bằng bao nhiêu cm"), &muc), vec![0.0, 0.0]);
        assert!(cham(&tu("bêp"), &muc)[0] > 0.0);
        assert!(cham(&tu("bat den bep"), &muc)[0] > 0.0);
        assert!(cham(&tu("quạt trần"), &muc)[1] > 0.0);
    }

    #[test]
    fn chu_so_khong_duoc_doan() {
        assert_eq!(la_go_sai("2", "3"), 0.0);
        assert_eq!(la_go_sai("cam1", "cam2"), 0.0);
        assert_eq!(la_go_sai("bat", "tat"), 0.0);
        assert!(la_go_sai("thuongg", "thuong") > 0.0);
    }

    #[test]
    fn co_cum_theo_tu_khong_theo_chuoi_con() {
        assert!(co_cum("thời tiết hà nam mai", &tu("Hà Nam")));
        assert!(co_cum("thoi tiet ha nam", &tu("Hà Nam")));
        assert!(!co_cum("đi thanh nam", &tu("Hà Nam")), "chuỗi con «ha nam» trong «thanh nam» không tính");
        assert!(!co_cum("hà nội", &tu("Hà Nam")));
        assert!(co_cum("Hồ Tây ha noi", &tu("Hà Nội")), "cả cụm gõ trần trong câu có dấu");
        assert!(!co_cum("đi sang nhà", &tu("Sáng")) && co_cum("thoi tiet sang", &tu("Sáng")));
        assert!(!co_cum("bất cứ", &[]));
    }
}
