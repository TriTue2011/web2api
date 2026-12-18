//! Thuần Rust của `loi_openai_thuan.py`, không phụ thuộc PyO3.

pub const TRAN_THONG_DIEP: usize = 400;
pub const TRAN_TOKEN: usize = 120;

/// Làm sạch thông báo lỗi trước khi trả về khách hoặc ghi nhật ký:
/// - Bỏ mã thoát ANSI `\x1b[0-9;]*[A-Za-z]`.
/// - Đổi `\r`, `\n`, `\t`, space thành một space đơn, lọc ký tự theo `unicode::printable`, trim cuối.
/// - Cắt mỗi token liền mạch `> TRAN_TOKEN` ký tự kèm `…`.
/// - Cắt toàn bộ thông báo `> tran` ký tự kèm `…`.
pub fn lam_sach_thong_diep(thong_diep: &str, tran: usize) -> String {
    if thong_diep.is_empty() {
        return String::new();
    }
    let chars: Vec<char> = thong_diep.chars().collect();
    let mut clean = String::new();
    let mut i = 0;
    let mut space = true;
    while let Some(&c) = chars.get(i) {
        if c == '\x1b' && chars.get(i + 1) == Some(&'[') {
            let mut j = i + 2;
            while chars
                .get(j)
                .is_some_and(|&ch| ch == ';' || ch.is_ascii_digit())
            {
                j += 1;
            }
            if chars.get(j).is_some_and(char::is_ascii_alphabetic) {
                i = j + 1;
                continue;
            }
        }
        i += 1;
        if matches!(c, '\t' | '\n' | '\r' | ' ') {
            if !space {
                clean.push(' ');
                space = true;
            }
        } else if crate::unicode::printable(u32::from(c)) {
            clean.push(c);
            space = false;
        }
    }
    let trimmed = clean.trim_end();
    if trimmed.is_empty() {
        return String::new();
    }
    let mut result = String::new();
    for (index, token) in trimmed.split(' ').enumerate() {
        if index != 0 {
            result.push(' ');
        }
        result.extend(token.chars().take(TRAN_TOKEN));
        if token.chars().count() > TRAN_TOKEN {
            result.push('…');
        }
    }
    if result.chars().count() > tran {
        let mut truncated: String = result.chars().take(tran).collect();
        truncated.push('…');
        return truncated;
    }
    result
}

/// Làm sạch chuỗi khách điều khiển để nêu lại trong thông báo lỗi hoặc log.
pub fn nhac_lai(chuoi: &str, tran: usize) -> String {
    lam_sach_thong_diep(chuoi, tran)
}

/// Ánh xạ mã HTTP sang tên loại lỗi chuẩn OpenAI.
pub fn loai_theo_ma(ma: u16) -> &'static str {
    match ma {
        400 | 409 | 413 | 422 => "invalid_request_error",
        401 => "authentication_error",
        403 => "permission_error",
        404 => "not_found_error",
        429 => "rate_limit_error",
        500.. => "api_error",
        _ => "invalid_request_error",
    }
}

/// Mã lỗi trong thân lỗi OpenAI: chuỗi tuỳ chỉnh hoặc mã số HTTP.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MaLoi {
    Chuoi(String),
    So(u16),
}

/// Thân lỗi chuẩn OpenAI (phần bên trong trường `"error"`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ThanLoi {
    pub message: String,
    pub kind: String,
    pub code: MaLoi,
}

/// Tạo `ThanLoi` với thông điệp đã làm sạch và loại lỗi suy ra từ mã HTTP nếu thiếu.
pub fn than_loi(ma: u16, thong_diep: &str, loai: Option<&str>, code: Option<&str>) -> ThanLoi {
    let message = lam_sach_thong_diep(thong_diep, TRAN_THONG_DIEP);
    let kind = match loai {
        Some(s) if !s.is_empty() => s.to_owned(),
        _ => loai_theo_ma(ma).to_owned(),
    };
    let code = match code {
        Some(c) => MaLoi::Chuoi(c.to_owned()),
        None => MaLoi::So(ma),
    };
    ThanLoi {
        message,
        kind,
        code,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ansi_va_khoang_trang() {
        assert_eq!(lam_sach_thong_diep("", TRAN_THONG_DIEP), "");
        assert_eq!(lam_sach_thong_diep("   \r\n\t  ", TRAN_THONG_DIEP), "");
        assert_eq!(
            lam_sach_thong_diep("\x1b[31mĐỏ\x1b[0m\r\n\t  xanh  \x00", TRAN_THONG_DIEP),
            "Đỏ xanh"
        );
        assert_eq!(
            lam_sach_thong_diep("\x1b[31:1mX", TRAN_THONG_DIEP),
            "[31:1mX"
        );
    }

    #[test]
    fn loc_unicode() {
        assert_eq!(
            lam_sach_thong_diep("a\u{a0}b\u{200d}c🦀\x07", TRAN_THONG_DIEP),
            "abc🦀"
        );
        assert_eq!(
            lam_sach_thong_diep("Ký tự \u{2FFC}\u{31EF}\u{2EBF0}", TRAN_THONG_DIEP),
            "Ký tự \u{2FFC}\u{31EF}\u{2EBF0}"
        );
    }

    #[test]
    fn cat_token_va_tong_tran() {
        let token_121 = "🦀".repeat(121);
        assert_eq!(
            lam_sach_thong_diep(&token_121, TRAN_THONG_DIEP),
            format!("{}…", "🦀".repeat(120))
        );

        let token_120 = "a".repeat(120);
        assert_eq!(lam_sach_thong_diep(&token_120, TRAN_THONG_DIEP), token_120);

        let dai_500 = vec!["a".repeat(80); 6].join(" ");
        let cat = lam_sach_thong_diep(&dai_500, TRAN_THONG_DIEP);
        assert_eq!(cat.chars().count(), TRAN_THONG_DIEP + 1);
        assert!(cat.ends_with('…'));

        assert_eq!(nhac_lai("  abc\ndef  ", 4), "abc …");
    }

    #[test]
    fn test_loai_theo_ma() {
        assert_eq!(loai_theo_ma(400), "invalid_request_error");
        assert_eq!(loai_theo_ma(409), "invalid_request_error");
        assert_eq!(loai_theo_ma(413), "invalid_request_error");
        assert_eq!(loai_theo_ma(422), "invalid_request_error");
        assert_eq!(loai_theo_ma(401), "authentication_error");
        assert_eq!(loai_theo_ma(403), "permission_error");
        assert_eq!(loai_theo_ma(404), "not_found_error");
        assert_eq!(loai_theo_ma(429), "rate_limit_error");
        assert_eq!(loai_theo_ma(500), "api_error");
        assert_eq!(loai_theo_ma(503), "api_error");
        assert_eq!(loai_theo_ma(418), "invalid_request_error");
    }

    #[test]
    fn test_than_loi() {
        let dai = "x ".repeat(250);
        let t1 = than_loi(429, &dai, None, None);
        assert_eq!(t1.kind, "rate_limit_error");
        assert_eq!(t1.code, MaLoi::So(429));
        assert_eq!(t1.message.chars().count(), TRAN_THONG_DIEP + 1);
        assert!(t1.message.ends_with('…'));

        let t2 = than_loi(502, "  Lỗi\n\x1b[31mngầm\x1b[0m  ", Some(""), Some("ma_rieng"));
        assert_eq!(t2.message, "Lỗi ngầm");
        assert_eq!(t2.kind, "api_error");
        assert_eq!(t2.code, MaLoi::Chuoi("ma_rieng".to_owned()));

        let t3 = than_loi(400, "Sai", Some("custom_type"), None);
        assert_eq!(t3.kind, "custom_type");
        assert_eq!(t3.code, MaLoi::So(400));
    }
}
