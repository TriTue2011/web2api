//! Các phép thuần của tuyến thiết bị.
#![forbid(unsafe_code)]

pub fn ma_bo_loc(mut ma: Vec<String>) -> Result<Vec<String>, String> {
    // Thứ tự byte UTF-8 của chuỗi hợp lệ trùng thứ tự điểm mã Unicode.
    ma.sort_unstable();
    ma.dedup();
    Ok(ma)
}

pub fn ma_su_kien_hop_le(ma: String) -> Result<bool, String> {
    Ok((1..=64).contains(&ma.len())
        && ma
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'.' | b':' | b'-')))
}

pub fn dong_sse(json_su_kien: String) -> Result<String, String> {
    Ok(format!("data: {json_su_kien}\n\n"))
}

pub fn rui_ro_hop_le(rui_ro: String, tap_hop: Vec<String>) -> Result<bool, String> {
    Ok(tap_hop.contains(&rui_ro))
}

pub fn ly_do_qua_dai(ly_do: String) -> Result<bool, String> {
    Ok(ly_do.chars().nth(500).is_some())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ma_mo_giu_thu_tu_unicode() {
        let ma = ["z", "Đ", "a", "😀", "z"].map(str::to_owned).to_vec();
        let mong_doi = ["a", "z", "Đ", "😀"].map(str::to_owned).to_vec();
        assert_eq!(ma_bo_loc(ma), Ok(mong_doi));
    }

    #[test]
    fn su_kien_kiem_tran_va_toan_chuoi() {
        assert_eq!(ma_su_kien_hop_le("moi:ma-ui_1.0".into()), Ok(true));
        assert_eq!(ma_su_kien_hop_le("a".repeat(64)), Ok(true));
        assert_eq!(ma_su_kien_hop_le("a".repeat(65)), Ok(false));
        assert_eq!(ma_su_kien_hop_le("ma\n".into()), Ok(false));
        assert_eq!(ma_su_kien_hop_le("mã".into()), Ok(false));
    }

    #[test]
    fn sse_giu_json_da_tuan_tu_hoa() {
        let json = r#"{"gia_tri": "đèn\n😀"}"#;
        assert_eq!(dong_sse(json.into()), Ok(format!("data: {json}\n\n")));
    }

    #[test]
    fn rui_ro_theo_tap_goc_va_ly_do_dem_diem_ma() {
        assert_eq!(rui_ro_hop_le("doc".into(), vec!["ghi".into()]), Ok(false));
        assert_eq!(rui_ro_hop_le("doc".into(), vec!["doc".into()]), Ok(true));
        assert_eq!(ly_do_qua_dai("😀".repeat(500)), Ok(false));
        assert_eq!(ly_do_qua_dai("😀".repeat(501)), Ok(true));
    }
}
