//! Ngày lễ Việt Nam tính tại chỗ: lễ dương lịch cố định và lễ âm lịch (Tết, Giỗ Tổ)
//! theo bộ tính âm lịch múi giờ 7 của module tra cứu, không gọi mạng.

use chrono::{Datelike, NaiveDate};

use crate::module_rust::tra_cuu::am_lich;

/// Danh sách ngày lễ đúng như [`la_ngay_le`] tính, để câu xác nhận và mã không lệch nhau.
pub(super) const MO_TA: &str = "Tết năm ngày (29–30 tháng Chạp và mùng 1–3, tháng Chạp chỉ có 29 ngày thì mùng 4 thay ngày còn thiếu; riêng Tết 2025 từ 28 tháng Chạp đến mùng 3), Giỗ Tổ Hùng Vương mùng 10 tháng 3 âm lịch, 1/1, 30/4, 1/5 và 2/9 dương lịch; lịch nghỉ Tết từng năm do nhà nước công bố có thể lệch";

/// Ngày lễ: 1/1, 30/4, 1/5, 2/9 dương lịch; Tết năm ngày và Giỗ Tổ Hùng Vương mùng 10 tháng 3 âm lịch.
/// Không gồm ngày nghỉ bù từng năm.
pub(super) fn la_ngay_le(d: NaiveDate) -> bool {
    if matches!((d.day(), d.month()), (1, 1) | (30, 4) | (1, 5) | (2, 9)) {
        return true;
    }
    let (ngay, thang, nhuan) = duong_sang_am(d);
    if nhuan {
        return false;
    }
    // Tết 2025 nghỉ chính thức hai ngày cuối tháng Chạp và ba ngày đầu tháng Giêng.
    let hai_ngay_truoc_tet = d.year() == 2025;
    match (ngay, thang) {
        (29, 12) | (30, 12) | (1, 1) | (2, 1) | (3, 1) | (10, 3) => true,
        (28, 12) if hai_ngay_truoc_tet => duong_sang_am(d + chrono::Duration::days(2)) == (1, 1, false),
        (4, 1) if !hai_ngay_truoc_tet => duong_sang_am(d - chrono::Duration::days(4)) == (29, 12, false),
        _ => false,
    }
}

/// (ngày, tháng, nhuận) âm lịch của một ngày dương lịch. Dùng chung một bộ tính với tra cứu âm lịch: hai bản viết riêng từng lệch
/// nhau ở các tháng nhuận.
fn duong_sang_am(d: NaiveDate) -> (i64, i64, bool) {
    let (ngay, thang, _, nhuan) = am_lich::duong_sang_am(i64::from(d.day()), i64::from(d.month()), i64::from(d.year()));
    (ngay, thang, nhuan)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(s: &str) -> NaiveDate {
        NaiveDate::parse_from_str(s, "%Y-%m-%d").expect("ngày")
    }

    #[test]
    fn tet_gio_to_va_le_duong() {
        // Tết 2026: mùng 1 là 17/02; 29 Tết 16/02, mùng 4 là 20/02 còn lễ, 21/02 không còn lễ.
        for s in ["2026-02-16", "2026-02-17", "2026-02-18", "2026-02-19", "2026-02-20"] {
            assert!(la_ngay_le(d(s)), "{s}");
        }
        assert!(!la_ngay_le(d("2026-02-15")) && !la_ngay_le(d("2026-02-21")));
        // Tết 2024 tháng Chạp đủ 30 ngày: năm ngày lễ là 08–12/02, mùng 4 (13/02) là nghỉ bù, không phải lễ.
        for s in ["2024-02-08", "2024-02-09", "2024-02-10", "2024-02-11", "2024-02-12"] {
            assert!(la_ngay_le(d(s)), "{s}");
        }
        assert!(!la_ngay_le(d("2024-02-13")));
        // Tết 2025 mùng 1 là 29/01, Tết 2027 mùng 1 là 06/02.
        assert!(la_ngay_le(d("2025-01-29")) && la_ngay_le(d("2027-02-06")));
        // Giỗ Tổ 10/3 âm: 2025 là 07/04, 2026 là 26/04.
        assert!(la_ngay_le(d("2025-04-07")) && la_ngay_le(d("2026-04-26")));
        for s in ["2026-01-01", "2026-04-30", "2026-05-01", "2026-09-02"] {
            assert!(la_ngay_le(d(s)), "{s}");
        }
        // 1985: Việt Nam ăn Tết 21/01, sớm hơn Trung Quốc một tháng, vì tính theo múi giờ 7.
        assert!(la_ngay_le(d("1985-01-21")) && !la_ngay_le(d("1985-02-20")));
        // 26/07/1930 là mùng 1 tháng 6 nhuận; quên trừ múi giờ khi tính trung khí thì ra mùng 1 tháng 7.
        assert_eq!(duong_sang_am(d("1930-07-26")), (1, 6, true));
        assert!(!la_ngay_le(d("2026-04-29")) && !la_ngay_le(d("2026-09-03")));
    }
}
