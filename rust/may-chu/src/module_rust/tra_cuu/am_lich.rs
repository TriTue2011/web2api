//! Âm lịch Việt Nam tính tại chỗ, múi giờ 7: sóc và trung khí theo kinh độ mặt trời (thuật toán Hồ Ngọc Đức).

use serde_json::{Value, json};

use super::khuon;

const CAN: [&str; 10] = ["Giáp", "Ất", "Bính", "Đinh", "Mậu", "Kỷ", "Canh", "Tân", "Nhâm", "Quý"];
const CHI: [&str; 12] = ["Tý", "Sửu", "Dần", "Mão", "Thìn", "Tỵ", "Ngọ", "Mùi", "Thân", "Dậu", "Tuất", "Hợi"];

fn jd(d: i64, m: i64, y: i64) -> i64 {
    let a = (14 - m) / 12;
    let y = y + 4800 - a;
    let m = m + 12 * a - 3;
    d + (153 * m + 2) / 5 + 365 * y + y / 4 - y / 100 + y / 400 - 32045
}

fn tu_jd(j: i64) -> (i64, i64, i64) {
    let mut a = j + 32044;
    let b = (4 * a + 3) / 146097;
    a -= 146097 * b / 4;
    let c = (4 * a + 3) / 1461;
    a -= 1461 * c / 4;
    let d = (5 * a + 2) / 153;
    let ngay = a - (153 * d + 2) / 5 + 1;
    let thang = d + 3 - 12 * (d / 10);
    (ngay, thang, 100 * b + c - 4800 + d / 10)
}

/// Ngày sóc thứ k (k=0 là sóc 6/1/2000), theo giờ Việt Nam.
fn soc(k: i64) -> i64 {
    let t = k as f64 / 1236.85;
    let t2 = t * t;
    let jd = 2415020.75933 + 29.53058868 * k as f64 + 0.0001178 * t2 - 0.000000155 * t2 * t
        + 0.00033 * (166.56 + 132.87 * t - 0.009173 * t2).to_radians().sin();
    let m = (359.2242 + 29.10535608 * k as f64 - 0.0000333 * t2 - 0.00000347 * t2 * t).to_radians();
    let mp = (306.0253 + 385.81691806 * k as f64 + 0.0107306 * t2 + 0.00001236 * t2 * t).to_radians();
    let f = (21.2964 + 390.67050646 * k as f64 - 0.0016528 * t2 - 0.00000239 * t2 * t).to_radians();
    let c = (0.1734 - 0.000393 * t) * m.sin() + 0.0021 * (2.0 * m).sin() - 0.4068 * mp.sin()
        + 0.0161 * (2.0 * mp).sin() - 0.0004 * (3.0 * mp).sin() + 0.0104 * (2.0 * f).sin()
        - 0.0051 * (m + mp).sin() - 0.0074 * (m - mp).sin() + 0.0004 * (2.0 * f + m).sin()
        - 0.0004 * (2.0 * f - m).sin() - 0.0006 * (2.0 * f + mp).sin() + 0.0010 * (2.0 * f - mp).sin()
        + 0.0005 * (2.0 * mp + m).sin();
    let dt = if t < -11.0 {
        0.001 + 0.000839 * t + 0.0002261 * t2 - 0.00000845 * t2 * t - 0.000000081 * t2 * t2
    } else {
        -0.000278 + 0.000265 * t + 0.000262 * t2
    };
    (jd + c - dt + 0.5 + 7.0 / 24.0).floor() as i64
}

/// Kinh độ mặt trời tại đầu ngày Julian, chia 30 độ (0..11).
fn trung_khi(j: i64) -> i64 {
    let t = (j as f64 - 2451545.5 - 7.0 / 24.0) / 36525.0;
    let t2 = t * t;
    let m = (357.52910 + 35999.05030 * t - 0.0001559 * t2 - 0.00000048 * t2 * t).to_radians();
    let l = 280.46645 + 36000.76983 * t + 0.0003032 * t2
        + (1.914600 - 0.004817 * t - 0.000014 * t2) * m.sin()
        + (0.019993 - 0.000101 * t) * (2.0 * m).sin() + 0.000290 * (3.0 * m).sin();
    ((l.rem_euclid(360.0)) / 30.0).floor() as i64
}

fn thang_11(nam: i64) -> i64 {
    let off = jd(31, 12, nam) - 2415021;
    let k = (off as f64 / 29.530588853).floor() as i64;
    let mut nm = soc(k);
    if trung_khi(nm) >= 9 {
        nm = soc(k - 1);
    }
    nm
}

fn lech_nhuan(a11: i64) -> i64 {
    let k = ((a11 - 2415021) as f64 / 29.530588853 + 0.5).floor() as i64;
    let mut i = 1;
    let mut arc = trung_khi(soc(k + i));
    loop {
        let truoc = arc;
        i += 1;
        arc = trung_khi(soc(k + i));
        if arc == truoc || i >= 14 {
            return i - 1;
        }
    }
}

/// (ngày, tháng, năm âm, nhuận)
pub(in crate::module_rust) fn duong_sang_am(d: i64, m: i64, y: i64) -> (i64, i64, i64, bool) {
    let ngay = jd(d, m, y);
    let mut k = ((ngay - 2415021) as f64 / 29.530588853).floor() as i64;
    let mut dau = soc(k + 1);
    // Ước lượng k có thể lệch hơn một tuần trăng: lùi tới sóc gần nhất không sau ngày đang xét.
    while dau > ngay {
        k -= 1;
        dau = soc(k + 1);
    }
    // Tháng 11 của năm âm chứa ngày này bắt đầu cuối năm dương trước; năm âm chỉ trừ ở bước cuối cho tháng 11/12.
    let (mut a11, mut b11) = (thang_11(y - 1), thang_11(y));
    let mut nam_am = y;
    if b11 <= dau {
        a11 = b11;
        b11 = thang_11(y + 1);
        nam_am = y + 1;
    } else if a11 > dau {
        a11 = thang_11(y - 2);
        b11 = thang_11(y - 1);
    }
    let ngay_am = ngay - dau + 1;
    let diff = (dau - a11) / 29;
    let mut thang_am = diff + 11;
    let mut nhuan = false;
    if b11 - a11 > 365 {
        let lech = lech_nhuan(a11);
        if diff >= lech {
            thang_am = diff + 10;
            nhuan = diff == lech;
        }
    }
    if thang_am > 12 {
        thang_am -= 12;
    }
    if thang_am >= 11 && diff < 4 {
        nam_am -= 1;
    }
    (ngay_am, thang_am, nam_am, nhuan)
}

pub(in crate::module_rust) fn am_sang_duong(d: i64, m: i64, y: i64, nhuan: bool) -> Option<(i64, i64, i64)> {
    let (a11, b11) = if m < 11 { (thang_11(y - 1), thang_11(y)) } else { (thang_11(y), thang_11(y + 1)) };
    let k = ((a11 - 2415021) as f64 / 29.530588853 + 0.5).floor() as i64;
    let mut off = m - 11;
    if off < 0 {
        off += 12;
    }
    if b11 - a11 > 365 {
        let lech = lech_nhuan(a11);
        // Âm khi tháng nhuận là 11 hoặc 12 của năm trước.
        let thang_nhuan = lech - 2;
        if nhuan && m != ((thang_nhuan + 11) % 12) + 1 && !(thang_nhuan < 0 && m == thang_nhuan + 12) {
            return None;
        }
        if off >= lech || nhuan && off == lech - 1 {
            off += 1;
        }
    } else if nhuan {
        return None;
    }
    let dau = soc(k + off);
    if d < 1 || d > soc(k + off + 1) - dau {
        return None;
    }
    Some(tu_jd(dau + d - 1))
}

fn can_chi(can: i64, chi: i64) -> String {
    format!("{} {}", CAN[can.rem_euclid(10) as usize], CHI[chi.rem_euclid(12) as usize])
}

fn ket_qua(d: i64, m: i64, y: i64) -> Value {
    let (na, ta, ya, nhuan) = duong_sang_am(d, m, y);
    let j = jd(d, m, y);
    let can_nam = (ya + 6).rem_euclid(10);
    let (cc_ngay, cc_thang, cc_nam) = (
        can_chi(j + 9, j + 1),
        can_chi(can_nam * 2 + ta + 1, ta + 1),
        can_chi(ya + 6, ya + 8),
    );
    let ta_am = |na: i64, ta: i64, ya: i64, nhuan: bool| format!("{na:02}/{ta:02}/{ya}{}", if nhuan { " (tháng nhuận)" } else { "" });
    let dong = ta_am(na, ta, ya, nhuan);
    // Mùng 1 và rằm gần nhất kể từ chính ngày này, dò từng ngày nên tự đúng với tháng nhuận và lúc qua năm.
    let ke = |ngay_am: i64| {
        (j..j + 31).map(tu_jd).find_map(|(d, m, y)| {
            let (na, ta, ya, nhuan) = duong_sang_am(d, m, y);
            (na == ngay_am).then(|| (format!("{d:02}/{m:02}/{y}"), ta_am(na, ta, ya, nhuan)))
        }).unwrap_or_default()
    };
    let (ram, mung_1) = (ke(15), ke(1));
    json!({"ok": true, "ngay_duong": format!("{d:02}/{m:02}/{y}"), "ngay_am": na, "thang_am": ta, "nam_am": ya,
        "nhuan": nhuan, "can_chi_ngay": cc_ngay, "can_chi_thang": cc_thang, "can_chi_nam": cc_nam, "nguon_ngoai": false,
        "ram_toi": ram.0, "mung_1_toi": mung_1.0,
        "trinh_bay": khuon("🌙 ÂM LỊCH", &[(format!("{d:02}/{m:02}/{y} là {dong} âm lịch"), format!("Ngày {cc_ngay}, tháng {cc_thang}, năm {cc_nam}")),
            (format!("Rằm tới là {} dương lịch", ram.0), format!("{} âm lịch", ram.1)), (format!("Mùng 1 tới là {} dương lịch", mung_1.0), format!("{} âm lịch", mung_1.1))], "")})
}

pub(super) fn xem(ngay: &str) -> Result<Value, String> {
    let (d, m, y) = if ngay.is_empty() {
        let nay = chrono::Utc::now() + chrono::Duration::hours(7);
        use chrono::Datelike;
        (nay.day() as i64, nay.month() as i64, nay.year() as i64)
    } else {
        // Đúng khuôn YYYY-MM-DD, không nhận dạng rút gọn như 2026-2-17.
        let b = ngay.as_bytes();
        if ngay.len() != 10 || b[4] != b'-' || b[7] != b'-'
            || !b.iter().enumerate().all(|(i, c)| i == 4 || i == 7 || c.is_ascii_digit())
        {
            return Err("Ngày phải dạng YYYY-MM-DD và có thật.".into());
        }
        let p: Vec<i64> = ngay.split('-').map(|s| s.parse().unwrap_or(0)).collect();
        if chrono::NaiveDate::from_ymd_opt(p[0] as i32, p[1] as u32, p[2] as u32).is_none() {
            return Err("Ngày phải dạng YYYY-MM-DD và có thật.".into());
        }
        (p[2], p[1], p[0])
    };
    if !(1900..=2100).contains(&y) {
        return Err("Chỉ tính âm lịch trong khoảng 1900–2100.".into());
    }
    Ok(ket_qua(d, m, y))
}

pub(super) fn doi_ra_duong(ngay: i64, thang: i64, nam: i64, nhuan: bool) -> Result<Value, String> {
    // Năm âm 1899 có phần rơi vào đầu năm dương 1900 mà «xem» trả được, nên nhận cả năm đó;
    // khoảng chốt là ngày dương kết quả phải nằm trong 1900–2100.
    if !(1899..=2100).contains(&nam) || !(1..=12).contains(&thang) || !(1..=30).contains(&ngay) {
        return Err("Ngày âm phải cho ngày dương trong khoảng 1900–2100, tháng 1–12, ngày 1–30.".into());
    }
    let (d, m, y) = am_sang_duong(ngay, thang, nam, nhuan)
        .ok_or("Không có ngày âm này (tháng không nhuận như đã chọn, hoặc ngày vượt số ngày của tháng).")?;
    if !(1900..=2100).contains(&y) {
        return Err("Chỉ tính âm lịch trong khoảng 1900–2100.".into());
    }
    let mut v = ket_qua(d, m, y);
    if v["ngay_am"] != ngay || v["thang_am"] != thang || v["nam_am"] != nam || v["nhuan"] != nhuan {
        return Err("Không có ngày âm này.".into());
    }
    v["ngay_duong_iso"] = json!(format!("{y:04}-{m:02}-{d:02}"));
    Ok(v)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ram_va_mung_mot_toi() {
        for (ngay, ram, mung) in [("2027-01-01", "22/01/2027", "08/01/2027"), ("2027-01-22", "22/01/2027", "06/02/2027"), ("2025-07-26", "08/08/2025", "23/08/2025")] {
            let v = xem(ngay).expect("xem");
            assert_eq!((v["ram_toi"].as_str(), v["mung_1_toi"].as_str()), (Some(ram), Some(mung)), "{ngay}");
            assert!(v["trinh_bay"].as_str().is_some_and(|t| t.contains(&format!("Rằm tới là {ram}"))), "{v}");
        }
    }

    #[test]
    fn tet_va_thang_nhuan() {
        for (d, m, y, ya) in [(17, 2, 2026, 2026), (6, 2, 2027, 2027), (29, 1, 2025, 2025), (22, 1, 2023, 2023)] {
            assert_eq!(duong_sang_am(d, m, y), (1, 1, ya, false), "{d}/{m}/{y}");
        }
        assert_eq!(duong_sang_am(25, 7, 2025), (1, 6, 2025, true));
    }

    #[test]
    fn ngay_soc_uoc_lech_va_bien_khoang() {
        // Các ngày ước lượng k lệch khiến ngày âm ra 0 trước đây: phải là ngày 30 tháng trước.
        for (d, m, y) in [(14, 2, 1991), (4, 4, 2000), (7, 3, 2008), (18, 3, 2045)] {
            let (na, ta, ya, nhuan) = duong_sang_am(d, m, y);
            assert_eq!(na, 30, "{d}/{m}/{y} -> {na}/{ta}/{ya}");
            assert_eq!(am_sang_duong(na, ta, ya, nhuan), Some((d, m, y)));
        }
        assert_eq!(doi_ra_duong(30, 12, 1990, false).expect("30 Tết")["ngay_duong_iso"], "1991-02-14");
        // Đầu khoảng: xem 1900-01-01 ra năm âm 1899 thì đổi ngược lại được; cuối năm âm 2100 ra 2101 thì từ chối.
        let v = xem("1900-01-01").expect("xem");
        let nguoc = doi_ra_duong(v["ngay_am"].as_i64().expect("ngày"), v["thang_am"].as_i64().expect("tháng"),
            v["nam_am"].as_i64().expect("năm"), v["nhuan"].as_bool().expect("nhuận")).expect("đổi ngược");
        assert_eq!(nguoc["ngay_duong_iso"], "1900-01-01");
        assert!(doi_ra_duong(30, 12, 2100, false).is_err());
    }

    #[test]
    fn xuoi_nguoc_2020_2030() {
        let mut j = jd(1, 1, 2020);
        while j <= jd(31, 12, 2030) {
            let (d, m, y) = tu_jd(j);
            let (na, ta, ya, nhuan) = duong_sang_am(d, m, y);
            assert_eq!(am_sang_duong(na, ta, ya, nhuan), Some((d, m, y)), "{d}/{m}/{y} -> {na}/{ta}/{ya} nhuan={nhuan}");
            j += 1;
        }
    }
}
