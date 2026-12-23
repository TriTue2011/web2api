//! Xử lý thời gian UTC thuần (không phụ thuộc `chrono`).

use std::time::{SystemTime, UNIX_EPOCH};

/// Số giây Unix hiện tại (UTC).
pub fn unix_now_secs() -> i64 {
    match SystemTime::now().duration_since(UNIX_EPOCH) {
        Ok(d) => d.as_secs() as i64,
        Err(e) => -(e.duration().as_secs() as i64),
    }
}

fn nam_nhuan(y: i64) -> bool {
    y % 4 == 0 && (y % 100 != 0 || y % 400 == 0)
}

fn so_ngay_trong_thang(y: i64, m: i64) -> i64 {
    match m {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => {
            if nam_nhuan(y) {
                29
            } else {
                28
            }
        }
        _ => 0,
    }
}

/// Chuyển ngày dương lịch (y, m, d) sang số ngày kể từ 1970-01-01.
fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// Chuyển số ngày kể từ 1970-01-01 sang ngày dương lịch `(y, m, d)` (nghịch đảo Hinnant).
fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    (
        y,
        u32::try_from(m).unwrap_or(1),
        u32::try_from(d).unwrap_or(1),
    )
}

fn format_iso_utc_voi_hau_to(secs: i64, hau_to: &str) -> String {
    let days = secs.div_euclid(86_400);
    let sod = secs.rem_euclid(86_400);
    let (y, m, d) = civil_from_days(days);
    let hh = sod / 3_600;
    let mm = (sod % 3_600) / 60;
    let ss = sod % 60;
    format!("{y:04}-{m:02}-{d:02}T{hh:02}:{mm:02}:{ss:02}{hau_to}")
}

/// Ghi mốc giây Unix dưới dạng thời gian UTC có hậu tố `+00:00` như kho Python.
pub fn ghi_iso_utc_secs(moc: i64) -> String {
    format_iso_utc_voi_hau_to(moc, "+00:00")
}

/// Định dạng số giây Unix (UTC) thành chuỗi ISO-8601 `YYYY-MM-DDTHH:MM:SSZ`.
pub fn format_iso_utc(secs: i64) -> String {
    format_iso_utc_voi_hau_to(secs, "Z")
}

fn doc_so_ascii(bytes: &[u8], so_chu_so: usize) -> Option<(i64, &[u8])> {
    if bytes.len() < so_chu_so {
        return None;
    }
    let (dau, duoi) = bytes.split_at(so_chu_so);
    if !dau.iter().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let s = std::str::from_utf8(dau).ok()?;
    let val = s.parse::<i64>().ok()?;
    Some((val, duoi))
}

/// Phân tích chuỗi ISO-8601 (`YYYY-MM-DD` hoặc `YYYY-MM-DDTHH:MM[:SS[.fff]][Z|+HH:MM|-HH:MM]`)
/// thành giây Unix UTC.
/// Chuỗi chỉ có ngày được hiểu là `00:00:00` UTC; chuỗi không có múi giờ được hiểu là UTC
/// (khớp hành vi Python `khoa_khach._la_tuong_lai`).
pub fn parse_iso_utc_secs(s: &str) -> Option<i64> {
    let b = s.trim().as_bytes();
    let (y, rest) = doc_so_ascii(b, 4)?;
    if !(1..=9999).contains(&y) || rest.first().copied() != Some(b'-') {
        return None;
    }
    let (m, rest) = doc_so_ascii(&rest[1..], 2)?;
    if !(1..=12).contains(&m) || rest.first().copied() != Some(b'-') {
        return None;
    }
    let (d, rest) = doc_so_ascii(&rest[1..], 2)?;
    let max_d = so_ngay_trong_thang(y, m);
    if d < 1 || d > max_d {
        return None;
    }
    if rest.is_empty() {
        return days_from_civil(y, m, d).checked_mul(86_400);
    }

    let sep = rest.first().copied()?;
    if !matches!(sep, b'T' | b't' | b' ') {
        return None;
    }
    let (hh, rest) = doc_so_ascii(&rest[1..], 2)?;
    if !(0..=23).contains(&hh) || rest.first().copied() != Some(b':') {
        return None;
    }
    let (mm, rest) = doc_so_ascii(&rest[1..], 2)?;
    if !(0..=59).contains(&mm) {
        return None;
    }
    let (ss, rest) = if rest.first().copied() == Some(b':') {
        let (ss, mut r) = doc_so_ascii(&rest[1..], 2)?;
        if !(0..=59).contains(&ss) {
            return None;
        }
        // Phần thập phân giây tuỳ chọn (.123456)
        if r.first().copied() == Some(b'.') {
            r = &r[1..];
            let mut dem: usize = 0;
            while r.first().is_some_and(|c| c.is_ascii_digit()) {
                r = &r[1..];
                dem += 1;
            }
            if dem == 0 {
                return None;
            }
        }
        (ss, r)
    } else {
        (0_i64, rest)
    };

    let offset_secs: i64 = match rest {
        [] => 0,
        [b'Z'] | [b'z'] => 0,
        [dau @ (b'+' | b'-'), tz @ ..] => {
            let sign: i64 = if *dau == b'+' { 1 } else { -1 };
            let (tz_h, tz_rest) = doc_so_ascii(tz, 2)?;
            if !(0..=23).contains(&tz_h) {
                return None;
            }
            let tz_m = if tz_rest.first().copied() == Some(b':') {
                let (m_val, rem) = doc_so_ascii(&tz_rest[1..], 2)?;
                if !rem.is_empty() {
                    return None;
                }
                m_val
            } else {
                let (m_val, rem) = doc_so_ascii(tz_rest, 2)?;
                if !rem.is_empty() {
                    return None;
                }
                m_val
            };
            if !(0..=59).contains(&tz_m) {
                return None;
            }
            sign * (tz_h * 3600 + tz_m * 60)
        }
        _ => return None,
    };

    let days = days_from_civil(y, m, d);
    let local_secs = days
        .checked_mul(86_400)?
        .checked_add(hh * 3600 + mm * 60 + ss)?;
    local_secs.checked_sub(offset_secs)
}

/// Kiểm tra chuỗi thời điểm ISO còn ở tương lai so với `now` (giây Unix). Thiếu/hỏng/quá khứ → `false`.
pub fn la_tuong_lai(s: &str, now: i64) -> bool {
    parse_iso_utc_secs(s).is_some_and(|t| t > now)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ghi_iso_utc_khop_ngay_nhuan_va_moc_truoc_unix() {
        for s in [
            "1969-12-31T23:59:59+00:00",
            "1970-01-01T00:00:00+00:00",
            "2000-02-29T12:34:56+00:00",
            "2100-03-01T00:00:00+00:00",
        ] {
            assert_eq!(
                ghi_iso_utc_secs(parse_iso_utc_secs(s).expect("mốc UTC hợp lệ")),
                s
            );
        }
    }

    #[test]
    fn parse_iso_ngay_va_phut_khong_giay() {
        assert_eq!(
            parse_iso_utc_secs("2030-01-01"),
            parse_iso_utc_secs("2030-01-01T00:00:00Z")
        );
        assert_eq!(
            parse_iso_utc_secs("2030-01-01T12:30"),
            parse_iso_utc_secs("2030-01-01T12:30:00Z")
        );
        assert!(la_tuong_lai("2030-01-01", 1_700_000_000));
        assert!(!la_tuong_lai("2020-01-01", 1_700_000_000));
        for sai in [
            "0000-01-01",
            "0000-01-01T00:00:00Z",
            "2030-02-29",
            "2030-13-01",
            "2030-01-01X",
            "2030-01-01T25:00",
        ] {
            assert_eq!(parse_iso_utc_secs(sai), None, "{sai}");
        }
        assert!(parse_iso_utc_secs("0001-01-01").is_some());
        assert!(parse_iso_utc_secs("9999-12-31").is_some());
    }

    #[test]
    fn format_va_round_trip_iso_utc() {
        let mau = [
            (0_i64, "1970-01-01T00:00:00Z"),
            (-1_i64, "1969-12-31T23:59:59Z"),
            (951_782_400_i64, "2000-02-29T00:00:00Z"),
            (1_709_209_845_i64, "2024-02-29T12:30:45Z"),
            (1_797_644_103_i64, "2026-12-19T01:35:03Z"),
        ];
        for (secs, mong_doi) in mau {
            let formatted = format_iso_utc(secs);
            assert_eq!(formatted, mong_doi);
            assert_eq!(parse_iso_utc_secs(&formatted), Some(secs));
        }
    }
}
