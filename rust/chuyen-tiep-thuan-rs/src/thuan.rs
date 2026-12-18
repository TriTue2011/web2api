//! Thuần Rust của `chuyen_tiep_thuan.py`, chỉ dùng `std`.

/// Che giá trị khoá: đủ `>= 12` ký tự thì giữ 4 ký tự cuối sau `…`, ngắn hơn trả `…`.
pub fn che(gia_tri: &str) -> String {
    let count = gia_tri.chars().count();
    if count < 12 {
        return "…".to_owned();
    }
    let mut out = String::from("…");
    out.extend(gia_tri.chars().skip(count - 4));
    out
}

/// Thay tuần tự từng chuỗi nhạy cảm khác rỗng trong `van_ban` bằng dạng che tương ứng.
pub fn che_khoa(van_ban: &str, chuoi_nhay_cam: &[&str]) -> String {
    let mut out = van_ban.to_owned();
    for &chuoi in chuoi_nhay_cam {
        if chuoi.is_empty() {
            continue;
        }
        let da_che = che(chuoi);
        out = out.replace(chuoi, &da_che);
    }
    out
}

/// Nhãn hiển thị đã che của khoá, hoặc `(không khoá)` nếu rỗng.
pub fn nhan_khoa(khoa: &str) -> String {
    if khoa.is_empty() {
        "(không khoá)".to_owned()
    } else {
        che(khoa)
    }
}

/// Phân loại lỗi mặc định theo mã trạng thái HTTP chuẩn khi không tự phân loại.
pub fn phan_loai_loi_mac_dinh(ma: u16) -> &'static str {
    match ma {
        429 => "het_han_muc",
        401 | 403 => "khoa_hong",
        500..=599 => "may_chu_loi",
        _ => "khong_ro",
    }
}

/// Phân loại mã HTTP của một bước theo mã trạng thái (không dò chữ).
pub fn phan_loai(ma: u16) -> &'static str {
    if (200..300).contains(&ma) {
        "thanh_cong"
    } else if ma == 400 {
        "phan_xu"
    } else if matches!(ma, 404 | 413 | 501) {
        "bo_qua"
    } else {
        let loai = phan_loai_loi_mac_dinh(ma);
        if loai == "khong_ro" {
            "yeu_cau_sai"
        } else {
            loai
        }
    }
}

fn hop_le_content_type(s: &str) -> bool {
    let ok = |p: &str| {
        !p.is_empty()
            && p.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"!#$&^_.+-".contains(&b))
    };
    s.split_once('/').is_some_and(|(a, b)| ok(a) && ok(b))
}

/// Chỉ nhận dạng `type/subtype` hợp lệ, không thì `application/octet-stream`.
pub fn lam_sach_content_type(ct: &str) -> String {
    let s = ct.trim();
    if hop_le_content_type(s) {
        s.to_owned()
    } else {
        "application/octet-stream".to_owned()
    }
}

/// Nối các chặng thành tiêu đề; quá `tran` ký tự thì giữ các chặng mới nhất.
pub fn cat_duong(duong: &[&str], noi_duong: &str, tran: usize) -> String {
    let ra = duong.join(noi_duong);
    if ra.chars().count() <= tran {
        return ra;
    }
    let noi_len = noi_duong.chars().count();
    let mut giu: Vec<&str> = Vec::new();
    let mut do_dai: usize = 0;
    for &chang in duong.iter().rev() {
        let sep = if giu.is_empty() { 0 } else { noi_len };
        let Some(next) = do_dai
            .checked_add(chang.chars().count())
            .and_then(|n| n.checked_add(sep))
        else {
            break;
        };
        if next > tran {
            break;
        }
        giu.push(chang);
        do_dai = next;
    }
    giu.reverse();
    giu.join(noi_duong)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_che_va_nhan_khoa() {
        assert_eq!(che(""), "…");
        assert_eq!(che("ngan"), "…");
        assert_eq!(che("12345678901"), "…");
        assert_eq!(che("123456789012"), "…9012");
        assert_eq!(che("khoa-gia-000090ab"), "…90ab");
        assert_eq!(che("áàảãạăắằẳẵặâ"), "…ẳẵặâ");
    }

    #[test]
    fn test_che_khoa_va_nhan() {
        assert_eq!(
            che_khoa(
                "key=khoa-gia-000090ab, short=abc",
                &["khoa-gia-000090ab", "abc", ""]
            ),
            "key=…90ab, short=…"
        );
        assert_eq!(nhan_khoa(""), "(không khoá)");
        assert_eq!(nhan_khoa("ngan"), "…");
        assert_eq!(nhan_khoa("khoa-gia-000090ab"), "…90ab");
    }

    #[test]
    fn test_phan_loai() {
        assert_eq!(phan_loai_loi_mac_dinh(429), "het_han_muc");
        assert_eq!(phan_loai_loi_mac_dinh(401), "khoa_hong");
        assert_eq!(phan_loai_loi_mac_dinh(403), "khoa_hong");
        assert_eq!(phan_loai_loi_mac_dinh(500), "may_chu_loi");
        assert_eq!(phan_loai_loi_mac_dinh(599), "may_chu_loi");
        assert_eq!(phan_loai_loi_mac_dinh(600), "khong_ro");
        assert_eq!(phan_loai_loi_mac_dinh(400), "khong_ro");

        assert_eq!(phan_loai(200), "thanh_cong");
        assert_eq!(phan_loai(299), "thanh_cong");
        assert_eq!(phan_loai(300), "yeu_cau_sai");
        assert_eq!(phan_loai(400), "phan_xu");
        assert_eq!(phan_loai(404), "bo_qua");
        assert_eq!(phan_loai(413), "bo_qua");
        assert_eq!(phan_loai(501), "bo_qua");
        assert_eq!(phan_loai(429), "het_han_muc");
        assert_eq!(phan_loai(401), "khoa_hong");
        assert_eq!(phan_loai(502), "may_chu_loi");
        assert_eq!(phan_loai(418), "yeu_cau_sai");
    }

    #[test]
    fn test_lam_sach_content_type_va_cat_duong() {
        assert_eq!(lam_sach_content_type("  text/plain \n"), "text/plain");
        assert_eq!(
            lam_sach_content_type("application/vnd.api+json"),
            "application/vnd.api+json"
        );
        assert_eq!(
            lam_sach_content_type("text/plain; charset=utf-8"),
            "application/octet-stream"
        );
        assert_eq!(lam_sach_content_type("a/b/c"), "application/octet-stream");
        assert_eq!(lam_sach_content_type(""), "application/octet-stream");

        assert_eq!(cat_duong(&["a", "b", "c"], " > ", 2048), "a > b > c");
        assert_eq!(cat_duong(&["a", "b", "c"], " | ", 5), "b | c");
        assert_eq!(cat_duong(&["a", "b", "c"], "/", 3), "b/c");
        assert_eq!(cat_duong(&["abcde"], " > ", 4), "");
        assert_eq!(cat_duong(&["đầu", "cuối"], " > ", 6), "cuối");
    }
}
