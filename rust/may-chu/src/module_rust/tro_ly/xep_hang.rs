//! Chọn thiết bị và hành động gần với câu người dùng nhất để đưa cho AI. Người ta gõ không dấu, gõ sai, gọi tắt, nên không so khớp
//! chuỗi mà chấm điểm; từ đệm («giúp anh», «nhé») không cần danh sách riêng: từ không có trong tên thiết bị nào thì tự không có điểm.
//!
//! Đây chỉ là bước rút gọn. AI thấy thiếu thì tự tìm tiếp, nên bỏ sót không làm hỏng lượt.

use std::collections::{HashMap, HashSet};

use crate::quan_tri::tien_ich::bo_dau;

const K1: f64 = 1.5;
const B: f64 = 0.75;
/// Từ gõ sai vẫn tính là từ kia khi giống nhau từ mức này; từ càng ngắn càng phải giống, kẻo «bật» thành «bạt».
const GIONG: [(usize, f64); 3] = [(2, 1.0), (4, 0.75), (7, 0.7)];
const GIONG_DAI: f64 = 0.65;

/// Bỏ dấu, bỏ dấu câu, tách từ.
pub(super) fn tach_tu(s: &str) -> Vec<String> {
    bo_dau(s).split(|c: char| !c.is_alphanumeric()).filter(|t| !t.is_empty()).map(str::to_string).collect()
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

/// Từ `go` có thể là `that` gõ sai không; trả độ giống, 0 là không.
fn la_go_sai(go: &str, that: &str) -> f64 {
    let dai = go.chars().count().max(that.chars().count());
    // Có chữ số là mã, là tên riêng («tầng 2», «cam 12»): sai một chữ số là thứ khác.
    if go != that && (go.chars().chain(that.chars()).any(|c| c.is_ascii_digit()) || go.chars().count().abs_diff(that.chars().count()) > 2) {
        return 0.0;
    }
    let can = GIONG.iter().find(|(d, _)| dai <= *d).map_or(GIONG_DAI, |g| g.1);
    Some(giong(go, that)).filter(|g| *g >= can).unwrap_or(0.0)
}

/// Điểm BM25 của câu trên từng mục, đã đưa về 0–1 theo mục cao nhất. Từ hiếm nặng hơn từ hay gặp; từ gõ sai tính theo độ giống.
pub(super) fn cham(cau: &[String], muc: &[Vec<String>]) -> Vec<f64> {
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
        let gan: HashMap<&str, f64> = if so_muc.contains_key(q.as_str()) {
            HashMap::from([(q.as_str(), 1.0)])
        } else {
            so_muc.keys().map(|t| (*t, la_go_sai(q, t))).filter(|(_, g)| *g > 0.0).collect()
        };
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

/// Vị trí `k` mục điểm cao nhất, bỏ mục không có điểm; bằng điểm thì giữ thứ tự cũ.
pub(super) fn chon(cau: &str, muc: &[Vec<String>], k: usize) -> Vec<usize> {
    let diem = cham(&tach_tu(cau), muc);
    let mut vt: Vec<usize> = (0..muc.len()).filter(|i| diem[*i] > 0.0).collect();
    vt.sort_by(|a, b| diem[*b].total_cmp(&diem[*a]));
    vt.truncate(k);
    vt
}

#[cfg(test)]
mod tests {
    use super::*;

    fn nha() -> Vec<Vec<String>> {
        ["Đèn bếp bật tắt", "Đèn phòng ngủ bật tắt", "Quạt phòng ngủ bật tắt", "Điều hoà phòng khách bật tắt nhiệt độ", "Đèn tầng 2 bật tắt", "Đèn tầng 3 bật tắt", "Máy bơm sân thượng"]
            .iter()
            .map(|t| tach_tu(t))
            .collect()
    }

    fn dau(cau: &str) -> Option<usize> {
        chon(cau, &nha(), 3).first().copied()
    }

    #[test]
    fn khong_dau_go_sai_va_tu_dem_van_ra_dung_thiet_bi() {
        for (cau, muc) in [
            ("bat den bep giup anh nhe", 0),
            ("Tắt quạt phòng ngủ đi em", 2),
            ("quat phong ngu", 2),
            ("dieu hoa phong khach nong qua", 3),
            ("dieu hoaf phong khach", 3),
            ("bật đèn tầng 3", 5),
            ("may bown san thuong", 6),
        ] {
            assert_eq!(dau(cau), Some(muc), "{cau}");
        }
    }

    #[test]
    fn chu_so_khong_duoc_doan_va_cau_ngoai_le_khong_ra_gi() {
        assert_eq!(la_go_sai("2", "3"), 0.0);
        assert_eq!(la_go_sai("cam1", "cam2"), 0.0);
        assert_eq!(la_go_sai("bat", "tat"), 0.0);
        assert!(la_go_sai("thuongg", "thuong") > 0.0);
        assert_eq!(dau("hello world"), None);
        assert!(chon("", &nha(), 3).is_empty() && chon("đèn", &[], 3).is_empty());
    }
}
