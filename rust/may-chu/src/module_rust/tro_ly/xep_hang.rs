//! Chọn thiết bị và hành động gần với câu người dùng nhất để đưa cho AI. Người ta gõ không dấu, gõ sai, gọi tắt, nên không so khớp
//! chuỗi mà chấm điểm; từ đệm («giúp anh», «nhé») không cần danh sách riêng: từ không có trong tên thiết bị nào thì tự không có điểm.
//!
//! Đây chỉ là bước rút gọn. AI thấy thiếu thì tự tìm tiếp, nên bỏ sót không làm hỏng lượt.

pub(super) use crate::so_chu::{cham, khop, khop_chac, tach_tu, tach_tu_dau};

/// Vị trí `k` mục điểm cao nhất, bỏ mục không có điểm; bằng điểm thì giữ thứ tự cũ. Từ của mục lấy bằng [`tach_tu_dau`].
#[cfg(test)]
pub(super) fn chon(cau: &str, muc: &[Vec<String>], k: usize) -> Vec<usize> {
    let diem = cham(&tach_tu_dau(cau), muc);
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
            .map(|t| tach_tu_dau(t))
            .collect()
    }

    fn dau(cau: &str) -> Option<usize> {
        chon(cau, &nha(), 3).first().copied()
    }

    #[test]
    fn khong_dau_go_sai_sai_dau_va_tu_dem_van_ra_dung_thiet_bi() {
        for (cau, muc) in [
            ("bat den bep giup anh nhe", 0),
            ("Tắt quạt phòng ngủ đi em", 2),
            ("quat phong ngu", 2),
            ("dieu hoa phong khach nong qua", 3),
            ("điều hòa phòng khách", 3),
            ("dieu hoaf phong khach", 3),
            ("bật đèn tầng 3", 5),
            ("may bown san thuong", 6),
            ("bật đèn bêp", 0),
        ] {
            assert_eq!(dau(cau), Some(muc), "{cau}");
        }
    }

    #[test]
    fn cau_ngoai_le_khong_ra_gi() {
        assert_eq!(dau("hello world"), None);
        assert!(chon("", &nha(), 3).is_empty() && chon("đèn", &[], 3).is_empty());
        let _ = tach_tu("giữ cho khoá lưu trữ");
    }
}
