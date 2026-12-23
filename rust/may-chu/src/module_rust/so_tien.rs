//! Số tiền và số lượng tính bằng số nguyên (phần triệu), không qua số thực nên 3 × 100000,55 ra đúng 300001,65.

use std::fmt::Write;

const DON_VI: i128 = 1_000_000;
/// Lớn hơn mức này thì coi là không phải số tiền; nhờ đó mọi phép tính bên dưới không tràn.
const TRAN: i128 = 1_000_000_000_000_000 * DON_VI;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Default)]
pub(super) struct So(i128);

impl So {
    pub const fn nguyen(n: i64) -> Self {
        Self(n as i128 * DON_VI)
    }

    /// Phần triệu.
    pub const fn trieu(n: i64) -> Self {
        Self(n as i128)
    }

    pub fn cong(self, b: Self) -> Self {
        Self(self.0.saturating_add(b.0).clamp(-TRAN, TRAN))
    }

    pub fn tru(self, b: Self) -> Self {
        self.cong(Self(-b.0))
    }

    pub fn nhan(self, b: Self) -> Self {
        Self((self.0 / DON_VI * b.0 + self.0 % DON_VI * b.0 / DON_VI).clamp(-TRAN, TRAN))
    }

    pub fn lon(self) -> Self {
        Self(self.0.abs())
    }

    /// Nửa đơn vị cuối cùng ghi ra: số ghi tới hàng phần trăm thì có thể lệch 0,005 so với số trước khi làm tròn. Số nguyên thì 0.
    pub fn nua_so_cuoi(self) -> Self {
        let mut buoc = 1;
        while buoc < DON_VI && self.0 % (buoc * 10) == 0 {
            buoc *= 10;
        }
        if buoc == DON_VI { Self(0) } else { Self(buoc / 2 + buoc % 2) }
    }

    /// Số do máy ghi (XML, ô số của Excel): dấu chấm luôn là thập phân, có thể có số mũ.
    pub fn may(s: &str) -> Option<Self> {
        let s = s.trim();
        let (dinh, mu) = s.split_once(['e', 'E']).map_or(Some((s, 0)), |(d, m)| Some((d, m.parse::<i32>().ok()?)))?;
        let am = dinh.starts_with('-');
        let dinh = dinh.strip_prefix(['-', '+']).unwrap_or(dinh);
        let (nguyen, le) = dinh.split_once('.').unwrap_or((dinh, ""));
        let chu: String = [nguyen, le].concat();
        if chu.is_empty() || chu.len() > 38 || !chu.bytes().all(|b| b.is_ascii_digit()) || mu.abs() > 40 {
            return None;
        }
        let n: i128 = chu.parse().ok()?;
        let dich = mu + 6 - i32::try_from(le.len()).ok()?;
        let nac = 10_i128.checked_pow(dich.unsigned_abs());
        let gt = match nac {
            _ if n == 0 => 0,
            Some(t) if dich >= 0 => n.checked_mul(t)?,
            Some(c) => n / c + i128::from(n % c >= c - c / 2),
            None if dich < 0 => 0,
            None => return None,
        };
        (gt <= TRAN).then_some(Self(if am { -gt } else { gt }))
    }

    /// Số do người gõ, theo cả lối Việt (1.200.000,5) lẫn lối Anh (1,200,000.5). Một dấu với đúng ba số theo sau là ngăn hàng nghìn.
    pub fn nguoi(s: &str) -> Option<Self> {
        let mut s: String = s.to_lowercase().chars().filter(|c| !c.is_whitespace()).collect();
        for duoi in ["vnđ", "vnd", "đ", "₫", "%"] {
            if let Some(b) = s.strip_suffix(duoi) {
                s.truncate(b.len());
                break;
            }
        }
        let trong_ngoac = s.strip_prefix('(').and_then(|t| t.strip_suffix(')'));
        let am = trong_ngoac.is_some() || s.starts_with('-');
        let than = trong_ngoac.unwrap_or(&s);
        let than = than.strip_prefix(['-', '+']).unwrap_or(than);
        let cuoi = than.rfind(['.', ',']);
        let (nguyen, le) = match cuoi {
            None => (than, ""),
            Some(i) => {
                let (truoc, sau, dau) = (&than[..i], &than[i + 1..], &than[i..=i]);
                let nghin = truoc.contains(dau) || (sau.len() == 3 && (1..=3).contains(&truoc.len()) && !truoc.starts_with('0'));
                if nghin { (than, "") } else { (truoc, sau) }
            }
        };
        if cuoi.is_some_and(|i| i + 1 == than.len()) {
            return None;
        }
        let nhom: Vec<&str> = nguyen.split(['.', ',']).collect();
        let hai_dau = nguyen.contains('.') && nguyen.contains(',');
        if hai_dau || (nhom.len() > 1 && (!(1..=3).contains(&nhom[0].len()) || nhom[1..].iter().any(|n| n.len() != 3))) {
            return None;
        }
        Self::may(&format!("{}{}.{le}", if am { "-" } else { "" }, nhom.concat()))
    }

    /// Dạng máy đọc: «1200000.5».
    pub fn chu(self) -> String {
        let a = self.0.unsigned_abs();
        let mut s = format!("{}{}.{:06}", if self.0 < 0 { "-" } else { "" }, a / 1_000_000, a % 1_000_000);
        s.truncate(s.trim_end_matches('0').trim_end_matches('.').len());
        s
    }

    /// Dạng người Việt đọc: «1.200.000,5».
    pub fn dep(self) -> String {
        let s = self.chu();
        let (nguyen, le) = s.split_once('.').unwrap_or((&s, ""));
        let (dau, so) = nguyen.strip_prefix('-').map_or(("", nguyen), |n| ("-", n));
        let mut ra = dau.to_string();
        for (i, c) in so.chars().enumerate() {
            if i > 0 && (so.len() - i).is_multiple_of(3) {
                ra.push('.');
            }
            ra.push(c);
        }
        if !le.is_empty() {
            let _ = write!(ra, ",{le}");
        }
        ra
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn doc_so() {
        let may = |s: &str| So::may(s).map(So::chu);
        for (s, can) in [
            ("1.234", Some("1.234")), ("-0.5", Some("-0.5")), ("1.2E+7", Some("12000000")), ("0.30000000000000004", Some("0.3")),
            ("1.9999995", Some("2")), ("5e-9", Some("0")), ("0101234567", Some("101234567")), ("", None), ("1,5", None), ("NaN", None), ("1e30", None),
            ("0e40", Some("0")), (".5", Some("0.5")), (".", None),
        ] {
            assert_eq!(may(s).as_deref(), can, "máy {s}");
        }
        let nguoi = |s: &str| So::nguoi(s).map(So::chu);
        for (s, can) in [
            ("1.200", Some("1200")), ("1,200", Some("1200")), ("1.200.000,5", Some("1200000.5")), ("1,200,000.5", Some("1200000.5")),
            ("0.125", Some("0.125")), ("0,125", Some("0.125")), ("1,5", Some("1.5")), ("12.5", Some("12.5")), ("1 200 000 đ", Some("1200000")),
            ("(1.000)", Some("-1000")), ("-2,5", Some("-2.5")), ("8%", Some("8")), ("1234.567", Some("1234.567")),
            ("1.20.300", None), ("4 = 2x3", None), ("12/2026", None), ("1.", None), ("", None), ("abc", None), ("1.200,300,5", None),
        ] {
            assert_eq!(nguoi(s).as_deref(), can, "người {s}");
        }
    }

    #[test]
    fn tinh_va_hien() {
        let s = |x: &str| So::may(x).expect("số");
        assert_eq!(s("3").nhan(s("100000.55")), s("300001.65"));
        assert_eq!(s("-1.5").nhan(s("2.5")), s("-3.75"));
        let _ = s("999999999999999").nhan(s("-999999999999999"));
        assert_eq!((s("1234567.5").dep(), s("-1000").dep(), s("12").dep()), ("1.234.567,5".into(), "-1.000".into(), "12".into()));
        assert_eq!((s("80000").nua_so_cuoi(), s("1.25").nua_so_cuoi(), s("0.5").nua_so_cuoi()), (So(0), s("0.005"), s("0.05")));
    }
}
