//! Bộ tính mốc nhắc hẹn thuần: AI chỉ tách chữ người dùng nói thành các trường, ở đây máy tính ngày giờ theo giờ nhà.
//! Chưa nối vào trợ lý; gói nối sẽ gọi `doc_tach` rồi `tinh`.

use chrono::{Datelike, Duration as Khoang, NaiveDate, NaiveDateTime, TimeZone};
use serde_json::Value;

use super::super::NHA;
use super::{Lap, ke_tiep, khop};
use crate::module_rust::tra_cuu::am_lich::{am_sang_duong, duong_sang_am};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Buoi {
    Sang,
    Trua,
    Chieu,
    Toi,
    Dem,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum KieuNgay {
    #[default]
    HomNay,
    Mai,
    Mot,
    Thu,
    Ngay,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KieuLap {
    Ngay,
    Tuan,
    Thang,
    Nam,
}

/// Ngày người dùng nói. `thu` theo ISO: thứ Hai = 1 … Chủ nhật = 7.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Ngay {
    pub kieu: KieuNgay,
    pub thu: Option<u32>,
    pub ngay: Option<u32>,
    pub thang: Option<u32>,
    pub nam: Option<i32>,
    pub am: Option<bool>,
    pub nhuan: bool,
    pub tuan_sau: bool,
    pub thang_sau: bool,
    pub nhu_truoc: bool,
    pub mung: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct LapNoi {
    pub chu: String,
    pub kieu: KieuLap,
    pub thu: Vec<u32>,
}

/// Các trường AI tách từ câu người dùng; điều không nói là None/false.
#[derive(Clone, Debug, Default, PartialEq)]
pub(in crate::module_rust::tro_ly) struct Tach {
    pub gio: Option<u32>,
    pub phut: Option<u32>,
    pub kem: bool,
    pub buoi: Option<Buoi>,
    pub sau_phut: Option<i64>,
    pub ngay: Option<Ngay>,
    pub lap: Option<LapNoi>,
    pub noi_dung: Option<String>,
    /// Giờ sau sớm hơn giờ trước trong cùng câu: phải hỏi sáng hay tối, không tự chốt buổi còn ở phía trước.
    pub hoi_buoi: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Moc {
    Du { luc: i64, lap: Lap, am: bool },
    Hoi(String),
}

/// Chuẩn hoá để so chữ: chữ thường, bỏ dấu, gộp khoảng trắng.
fn chuan(s: &str) -> String {
    crate::quan_tri::tien_ich::bo_dau(&s.to_lowercase()).split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Số từ JSON: thiếu/null là chưa nói, số viết dạng chuỗi cũng nhận. Ngoài ra là sai kiểu.
fn so(v: Option<&Value>) -> Option<Option<i64>> {
    match v {
        None | Some(Value::Null) => Some(None),
        Some(Value::Number(n)) => n
            .as_i64()
            .map(Some)
            .or_else(|| n.as_f64().filter(|x| x.fract() == 0.0 && x.abs() < 9.0e15).map(|x| Some(x as i64))),
        Some(Value::String(s)) => s.trim().parse::<i64>().ok().map(Some),
        _ => None,
    }
}

/// Chữ từ JSON: thiếu/null/rỗng là chưa nói.
fn chu(v: Option<&Value>) -> Option<Option<String>> {
    match v {
        None | Some(Value::Null) => Some(None),
        Some(Value::String(s)) => Some(Some(s.trim().to_string()).filter(|s| !s.is_empty())),
        _ => None,
    }
}

fn dung_sai(v: Option<&Value>) -> Option<Option<bool>> {
    match v {
        None | Some(Value::Null) => Some(None),
        Some(Value::Bool(b)) => Some(Some(*b)),
        _ => None,
    }
}

/// Một thứ theo cách nói Việt (thứ 2…7, chủ nhật là 8 hoặc 1 hoặc chữ) đổi sang ISO.
fn thu_mot(v: &Value) -> Option<u32> {
    if let Value::String(s) = v {
        let s = chuan(s);
        if s == "chu nhat" || s == "cn" {
            return Some(7);
        }
        let so_chu = s.strip_prefix("thu ").or_else(|| s.strip_prefix('t')).unwrap_or(&s);
        return match so_chu.trim().parse::<u32>().ok()? {
            n @ 2..=7 => Some(n - 1),
            1 | 8 => Some(7),
            _ => None,
        };
    }
    match so(Some(v))?? {
        n @ 2..=7 => Some(n as u32 - 1),
        1 | 8 => Some(7),
        _ => None,
    }
}

/// `thu` nhận một số hoặc danh sách.
fn thu_ds(v: Option<&Value>) -> Option<Vec<u32>> {
    let mut ds = match v {
        None | Some(Value::Null) => Vec::new(),
        Some(Value::Array(a)) => a.iter().map(thu_mot).collect::<Option<Vec<u32>>>()?,
        Some(v) => vec![thu_mot(v)?],
    };
    ds.sort_unstable();
    ds.dedup();
    Some(ds)
}

/// Đọc khối JSON của AI; sai kiểu thì None.
pub fn doc_tach(v: &Value) -> Option<Tach> {
    let o = v.as_object()?;
    let gio = so(o.get("gio"))?;
    let phut = so(o.get("phut"))?;
    if gio.is_some_and(|g| !(0..=24).contains(&g)) || phut.is_some_and(|p| !(0..=59).contains(&p)) {
        return None;
    }
    let buoi = match chu(o.get("buoi"))? {
        None => None,
        Some(s) => Some(match chuan(&s).as_str() {
            "sang" => Buoi::Sang,
            "trua" => Buoi::Trua,
            "chieu" => Buoi::Chieu,
            "toi" => Buoi::Toi,
            "dem" => Buoi::Dem,
            _ => return None,
        }),
    };
    let mut thu_cua_ngay = Vec::new();
    let ngay = match o.get("ngay") {
        None | Some(Value::Null) => None,
        Some(v) => {
            let n = v.as_object()?;
            let thu = thu_ds(n.get("thu"))?;
            let ngay_so = so(n.get("ngay"))?;
            let thang = so(n.get("thang"))?;
            let nam = so(n.get("nam"))?;
            if ngay_so.is_some_and(|d| !(1..=31).contains(&d))
                || thang.is_some_and(|m| !(1..=12).contains(&m))
                || nam.is_some_and(|y| !(-9999..=9999).contains(&y))
            {
                return None;
            }
            let kieu = match chu(n.get("kieu"))?.map(|s| chuan(&s)).as_deref() {
                Some("hom nay" | "nay") => KieuNgay::HomNay,
                Some("mai") => KieuNgay::Mai,
                Some("mot") => KieuNgay::Mot,
                Some("thu") => KieuNgay::Thu,
                Some("ngay") => KieuNgay::Ngay,
                None if !thu.is_empty() => KieuNgay::Thu,
                None if ngay_so.is_some() => KieuNgay::Ngay,
                _ => return None,
            };
            thu_cua_ngay.clone_from(&thu);
            Some(Ngay {
                kieu,
                thu: thu.first().copied(),
                ngay: ngay_so.map(|d| d as u32),
                thang: thang.map(|m| m as u32),
                nam: nam.map(|y| y as i32),
                am: dung_sai(n.get("am"))?,
                nhuan: dung_sai(n.get("nhuan"))?.unwrap_or(false),
                tuan_sau: dung_sai(n.get("tuansau"))?.unwrap_or(false),
                thang_sau: dung_sai(n.get("thangsau"))?.unwrap_or(false),
                nhu_truoc: dung_sai(n.get("nhutruoc"))?.unwrap_or(false),
                mung: dung_sai(n.get("mung"))?.unwrap_or(false),
            })
        }
    };
    let lap = match o.get("lap") {
        None | Some(Value::Null) => None,
        Some(v) => {
            let l = v.as_object()?;
            let thu = thu_ds(l.get("thu"))?;
            let kieu = match chu(l.get("kieu"))?.map(|s| chuan(&s)).as_deref() {
                Some("ngay") => KieuLap::Ngay,
                Some("tuan") => KieuLap::Tuan,
                Some("thang") => KieuLap::Thang,
                Some("nam") => KieuLap::Nam,
                None if !thu.is_empty() => KieuLap::Tuan,
                _ => return None,
            };
            // «Thứ 2 4 6 hằng tuần»: AI hay để danh sách thứ ở phần ngày, không lấy sang thì chỉ còn thứ đầu.
            let thu = if thu.is_empty() && kieu == KieuLap::Tuan { thu_cua_ngay } else { thu };
            Some(LapNoi { chu: chu(l.get("chu"))?.unwrap_or_default(), kieu, thu })
        }
    };
    Some(Tach {
        gio: gio.map(|g| g as u32),
        phut: phut.map(|p| p as u32),
        kem: dung_sai(o.get("kem"))?.unwrap_or(false),
        buoi,
        sau_phut: so(o.get("sauphut"))?,
        ngay,
        lap,
        noi_dung: chu(o.get("noidung"))?,
        hoi_buoi: false,
    })
}

fn ngay_cua(luc: i64) -> Option<NaiveDate> {
    NHA.timestamp_opt(luc, 0).single().map(|d| d.date_naive())
}

/// Mốc của một ngày dương với số phút tính từ 0 giờ ngày đó (âm hoặc quá 1440 thì lệch ngày).
fn luc_cua(ngay: NaiveDate, phut_ngay: i64) -> Option<i64> {
    let d = ngay + Khoang::days(phut_ngay.div_euclid(1440));
    let p = phut_ngay.rem_euclid(1440);
    NHA.from_local_datetime(&d.and_hms_opt((p / 60) as u32, (p % 60) as u32, 0)?).single().map(|x| x.timestamp())
}

fn thu_ten(d: NaiveDate) -> &'static str {
    match d.weekday().number_from_monday() {
        1 => "thứ Hai",
        2 => "thứ Ba",
        3 => "thứ Tư",
        4 => "thứ Năm",
        5 => "thứ Sáu",
        6 => "thứ Bảy",
        _ => "Chủ nhật",
    }
}

fn ngay_am(d: NaiveDate) -> (i64, i64, i64, bool) {
    duong_sang_am(i64::from(d.day()), i64::from(d.month()), i64::from(d.year()))
}

/// «rằm tháng Giêng», «mùng 1 tháng Giêng», «23 tháng Chạp», «10 tháng 3 âm».
fn ta_am(d: NaiveDate) -> String {
    let (na, ta, _, nhuan) = ngay_am(d);
    let nhuan = if nhuan { " nhuận" } else { "" };
    match ta {
        1 | 12 => {
            let thang = if ta == 1 { "Giêng" } else { "Chạp" };
            match na {
                15 => format!("rằm tháng {thang}{nhuan}"),
                1 => format!("mùng 1 tháng {thang}{nhuan}"),
                _ => format!("{na} tháng {thang}{nhuan}"),
            }
        }
        _ => match na {
            15 => format!("rằm tháng {ta}{nhuan} âm"),
            1 => format!("mùng 1 tháng {ta}{nhuan} âm"),
            _ => format!("{na} tháng {ta}{nhuan} âm"),
        },
    }
}

fn ta_ngay(d: NaiveDate, am: bool) -> String {
    let goc = format!("{} {:02}/{:02}/{}", thu_ten(d), d.day(), d.month(), d.year());
    if am { format!("{goc} ({})", ta_am(d)) } else { goc }
}

/// «07:00 thứ Bảy 20/02/2027 (rằm tháng Giêng)»
pub fn ta_moc(luc: i64, am: bool) -> String {
    match NHA.timestamp_opt(luc, 0).single() {
        Some(d) => format!("{} {}", d.format("%H:%M"), ta_ngay(d.date_naive(), am)),
        None => luc.to_string(),
    }
}

/// Cách tìm ngày tới: cố định một ngày, hay lần tới gần nhất khớp một khuôn.
#[derive(Clone, Copy, PartialEq)]
enum Tim {
    MoiNgay,
    Thu(u32),
    NgayDuong(u32),
    NgayThangDuong(u32, u32),
    NgayAm(u32, bool),
    NgayThangAm(u32, u32, bool),
}

fn khop_tim(tim: Tim, d: NaiveDate) -> bool {
    match tim {
        Tim::MoiNgay => true,
        Tim::Thu(thu) => d.weekday().number_from_monday() == thu,
        Tim::NgayDuong(ngay) => d.day() == ngay,
        Tim::NgayThangDuong(ngay, thang) => d.day() == ngay && d.month() == thang,
        Tim::NgayAm(ngay, nhuan) => {
            let (na, _, _, nh) = ngay_am(d);
            na == i64::from(ngay) && nh == nhuan
        }
        Tim::NgayThangAm(ngay, thang, nhuan) => {
            let (na, ta, _, nh) = ngay_am(d);
            na == i64::from(ngay) && ta == i64::from(thang) && nh == nhuan
        }
    }
}

/// Ngày đầu tiên từ `tu` khớp khuôn; không có trong tầm dò là ngày không tồn tại (31/2…).
fn quet(tim: Tim, tu: NaiveDate) -> Option<NaiveDate> {
    let tam = match tim {
        Tim::MoiNgay => 2,
        Tim::Thu(_) => 14,
        Tim::NgayDuong(_) | Tim::NgayAm(..) => 100,
        Tim::NgayThangDuong(..) => 3000,
        Tim::NgayThangAm(..) => 1500,
    };
    (0..tam).map(|i| tu + Khoang::days(i)).find(|d| khop_tim(tim, *d))
}

struct Dinh {
    tim: Option<Tim>,
    dau: NaiveDate,
    co_dinh: bool,
    am: bool,
    /// Nói ngày 30 âm mà tháng ấy chỉ có 29 ngày: `dau` là ngày 29.
    thieu_30: bool,
}

/// Định ngày đã nói: ngày ứng viên đầu tiên và khuôn để lăn tới lần sau khi giờ đã qua.
fn dinh_ngay(ngay: Option<&Ngay>, hom_nay: NaiveDate) -> Result<Dinh, String> {
    let Some(n) = ngay else {
        return Ok(Dinh { tim: Some(Tim::MoiNgay), dau: hom_nay, co_dinh: false, am: false, thieu_30: false });
    };
    let am = n.am == Some(true);
    let co_dinh = |dau| Dinh { tim: None, dau, co_dinh: true, am, thieu_30: false };
    let lan_toi = |tim: Tim| -> Result<Dinh, String> {
        quet(tim, hom_nay).map(|dau| Dinh { tim: Some(tim), dau, co_dinh: false, am, thieu_30: false }).ok_or_else(|| match tim {
            Tim::NgayThangDuong(d, m) => format!("Tháng {m} không có ngày {d} ạ, ngày nào ạ?"),
            Tim::NgayThangAm(d, m, _) => format!("Tháng {m} âm không có ngày {d} ạ, ngày nào ạ?"),
            _ => "Ngày đó không có ạ, ngày nào ạ?".into(),
        })
    };
    match n.kieu {
        KieuNgay::HomNay => Ok(co_dinh(hom_nay)),
        KieuNgay::Mai => Ok(co_dinh(hom_nay + Khoang::days(1))),
        KieuNgay::Mot => Ok(co_dinh(hom_nay + Khoang::days(2))),
        KieuNgay::Thu => {
            let thu = n.thu.ok_or("Thứ mấy ạ?")?;
            if n.tuan_sau {
                let thu_hai = hom_nay - Khoang::days(i64::from(hom_nay.weekday().number_from_monday() - 1));
                Ok(co_dinh(thu_hai + Khoang::days(7 + i64::from(thu - 1))))
            } else {
                lan_toi(Tim::Thu(thu))
            }
        }
        KieuNgay::Ngay => {
            let d = n.ngay.ok_or("Ngày nào ạ?")?;
            if am && d > 30 {
                return Err(format!("Ngày âm không có ngày {d} ạ, ngày nào ạ?"));
            }
            if let (Some(m), Some(y)) = (n.thang, n.nam) {
                let ngay_duong = if am {
                    am_sang_duong(i64::from(d), i64::from(m), i64::from(y), n.nhuan)
                        .and_then(|(dd, mm, yy)| NaiveDate::from_ymd_opt(yy as i32, mm as u32, dd as u32))
                        .ok_or_else(|| {
                            format!("Tháng {m}{} âm năm {y} không có ngày {d} ạ, ngày nào ạ?", if n.nhuan { " nhuận" } else { "" })
                        })?
                } else {
                    NaiveDate::from_ymd_opt(y, m, d)
                        .ok_or_else(|| format!("Tháng {m} năm {y} không có ngày {d} ạ, ngày nào ạ?"))?
                };
                Ok(co_dinh(ngay_duong))
            } else if let (true, 30, Some(m)) = (am, d, n.thang) {
                // Có những năm liền tháng Chạp không có ngày 30: tìm theo ngày 29 rồi xem hôm sau có phải ngày 30 không.
                let chin = Tim::NgayThangAm(29, m, n.nhuan);
                let co_30 = |x: NaiveDate| ngay_am(x + Khoang::days(1)).0 == 30;
                let Some(x) = quet(chin, hom_nay - Khoang::days(1)).filter(|x| *x >= hom_nay || co_30(*x)).or_else(|| quet(chin, hom_nay)) else {
                    return Err(format!("Tháng {m} âm không có ngày {d} ạ, ngày nào ạ?"));
                };
                Ok(if co_30(x) {
                    Dinh { tim: Some(Tim::NgayThangAm(30, m, n.nhuan)), dau: x + Khoang::days(1), co_dinh: false, am, thieu_30: false }
                } else {
                    Dinh { tim: Some(chin), dau: x, co_dinh: false, am, thieu_30: true }
                })
            } else if let Some(m) = n.thang {
                lan_toi(if am { Tim::NgayThangAm(d, m, n.nhuan) } else { Tim::NgayThangDuong(d, m) })
            } else if n.thang_sau {
                if am {
                    // Tháng sau là tháng âm kế tiếp thật: đang ở tháng thường mà năm có tháng nhuận cùng số thì tháng sau là tháng nhuận đó.
                    let (_, ta, _, nh) = ngay_am(hom_nay);
                    let (m, y, nhuan) = (1..=40)
                        .find_map(|i| {
                            let (_, ta2, ya2, nh2) = ngay_am(hom_nay + Khoang::days(i));
                            ((ta2, nh2) != (ta, nh)).then_some((ta2, ya2, nh2))
                        })
                        .unwrap_or((ta + 1, hom_nay.year() as i64, false));
                    let ngay_duong = am_sang_duong(i64::from(d), m, y, nhuan)
                        .and_then(|(dd, mm, yy)| NaiveDate::from_ymd_opt(yy as i32, mm as u32, dd as u32))
                        .ok_or_else(|| format!("Tháng sau âm không có ngày {d} ạ, ngày nào ạ?"))?;
                    Ok(co_dinh(ngay_duong))
                } else {
                    let (y, m) = if hom_nay.month() == 12 { (hom_nay.year() + 1, 1) } else { (hom_nay.year(), hom_nay.month() + 1) };
                    NaiveDate::from_ymd_opt(y, m, d)
                        .map(co_dinh)
                        .ok_or_else(|| format!("Tháng {m} không có ngày {d} ạ, ngày nào ạ?"))
                }
            } else {
                lan_toi(if am { Tim::NgayAm(d, n.nhuan) } else { Tim::NgayDuong(d) })
            }
        }
    }
}

/// Số phút từ 0 giờ của ngày đã nói, theo buổi; `kem` là trừ phút khỏi giờ.
fn phut_buoi(gio: u32, phut: i64, kem: bool, buoi: Buoi) -> i64 {
    let (mut h, mut lech) = match buoi {
        Buoi::Sang => (gio, 0),
        Buoi::Trua => (if (1..=2).contains(&gio) { gio + 12 } else { gio }, 0),
        Buoi::Chieu => (if (1..=6).contains(&gio) { gio + 12 } else { gio }, 0),
        Buoi::Toi => match gio {
            5..=11 => (gio + 12, 0),
            12 => (0, 1),
            _ => (gio, 0),
        },
        Buoi::Dem => match gio {
            8..=11 => (gio + 12, 0),
            12 | 0 => (0, 1),
            1..=4 => (gio, 1),
            _ => (gio, 0),
        },
    };
    if h == 24 {
        h = 0;
        lech += 1;
    }
    lech * 1440 + i64::from(h) * 60 + if kem { -phut } else { phut }
}

/// Hai ngày có tính ra cùng một ngày không: ô `am` không viết và `am: false` là một, `nhuan` chỉ có nghĩa khi âm.
fn cung_ngay(a: &Ngay, b: &Ngay) -> bool {
    let chuan = |n: &Ngay| {
        let mut n = n.clone();
        if n.am != Some(true) {
            n.am = None;
            n.nhuan = false;
        }
        n
    };
    chuan(a) == chuan(b)
}

/// «9h tối nay tắt đèn, 10h tắt quạt»: giờ sau không nói buổi mà không nói ngày hay lặp nào khác thì theo giờ ngay trước, chỉ khi như
/// vậy nó vẫn tới sau.
/// Không tới sau («9h tối nay …, 6h …») thì đánh dấu để `tinh` hỏi sáng hay tối, không tự chốt buổi còn ở phía trước.
pub fn noi_tiep(ds: &mut [Tach]) {
    for i in 1..ds.len() {
        let (truoc, sau) = ds.split_at_mut(i);
        let (tr, t) = (&truoc[i - 1], &mut sau[0]);
        let (Some(gio_tr), Some(buoi), Some(gio)) = (tr.gio, tr.buoi, t.gio) else { continue };
        let khac_ngay = t.ngay.as_ref().is_some_and(|n| match &tr.ngay {
            Some(tr_n) => !cung_ngay(n, tr_n),
            None => n.kieu != KieuNgay::HomNay,
        });
        if t.buoi.is_some() || khac_ngay || (t.lap.is_some() && t.lap != tr.lap) {
            continue;
        }
        let phut = |t: &Tach, gio: u32| phut_buoi(gio, i64::from(t.phut.unwrap_or(0)), t.kem, buoi);
        if gio <= 12 && phut(t, gio) > phut(tr, gio_tr) {
            (t.buoi, t.ngay, t.lap) = (Some(buoi), tr.ngay.clone().or(t.ngay.take()), tr.lap.clone());
        } else if (1..=11).contains(&gio) && phut_buoi(gio, i64::from(t.phut.unwrap_or(0)), t.kem, Buoi::Chieu) > phut(tr, gio_tr) {
            // «9h sáng mai họp, 3h đón con»: trong ngày ấy chỉ 3h chiều là tới sau.
            (t.buoi, t.ngay, t.lap) = (Some(Buoi::Chieu), tr.ngay.clone().or(t.ngay.take()), tr.lap.clone());
        } else if (1..=11).contains(&gio) {
            t.hoi_buoi = true;
            if t.ngay.is_none() {
                t.ngay = tr.ngay.clone();
            }
        }
    }
}

/// Tính mốc từ các trường đã tách. `truoc` là ngày của câu trước cho «như trước».
pub fn tinh(t: &Tach, cau: &str, truoc: Option<&Ngay>, bay_gio: i64) -> Moc {
    let thieu_viec = t.noi_dung.as_deref().is_none_or(|s| s.trim().is_empty());
    let hoi = |cau_hoi: String| Moc::Hoi(if thieu_viec { format!("{} {cau_hoi}", super::super::noi("{Em} nhắc việc gì ạ?")) } else { cau_hoi });
    let Some(hom_nay) = ngay_cua(bay_gio) else {
        return Moc::Hoi(super::super::noi("{Em} chưa tính được giờ ạ, nói lại giúp {em} ạ?"));
    };

    // «15 phút nữa»: mốc là bây giờ cộng số phút, bỏ qua giờ và ngày.
    if let Some(p) = t.sau_phut {
        if p <= 0 {
            return hoi("Mốc đó đã qua rồi ạ, bao lâu nữa ạ?".into());
        }
        return match p.checked_mul(60).and_then(|giay| bay_gio.checked_add(giay)) {
            // Có cả lặp («15 phút nữa nhắc uống thuốc, lặp hằng ngày»): lần đầu sau số phút ấy, rồi lặp theo `lap` đúng giờ ấy.
            Some(luc) if !thieu_viec => {
                let lap = t
                    .lap
                    .as_ref()
                    .filter(|l| !l.chu.trim().is_empty() && chuan(cau).contains(&chuan(&l.chu)))
                    .map_or(Lap::Mot, |l| {
                        let d = ngay_cua(luc).unwrap_or(hom_nay);
                        match l.kieu {
                            KieuLap::Ngay => Lap::Ngay,
                            KieuLap::Tuan => Lap::Tuan(if l.thu.is_empty() { vec![d.weekday().number_from_monday()] } else { l.thu.clone() }),
                            KieuLap::Thang => Lap::Thang(d.day()),
                            KieuLap::Nam => Lap::Nam(d.day(), d.month()),
                        }
                    });
                Moc::Du { luc, lap, am: false }
            }
            Some(_) => Moc::Hoi(super::super::noi("{Em} nhắc việc gì ạ?")),
            None => hoi("Mốc đó xa quá ạ, bao lâu nữa ạ?".into()),
        };
    }

    // «Như trước» lấy ngày, tháng, âm dương của câu trước.
    let mut ngay = t.ngay.clone();
    if ngay.as_ref().is_some_and(|n| n.nhu_truoc) {
        match truoc {
            None => return hoi("Như trước là ngày nào ạ?".into()),
            Some(tr) => {
                ngay = Some(Ngay {
                    kieu: KieuNgay::Ngay,
                    thu: None,
                    ngay: tr.ngay,
                    thang: tr.thang,
                    nam: None,
                    am: tr.am,
                    nhuan: tr.nhuan,
                    tuan_sau: false,
                    thang_sau: false,
                    nhu_truoc: false,
                    mung: false,
                });
            }
        }
    }
    // «Mùng» mà chưa rõ âm hay dương thì hỏi, không đoán.
    if let Some(n) = &ngay
        && n.mung
        && n.am.is_none()
    {
        let d = n.ngay.map_or_else(|| "đó".to_string(), |d| d.to_string());
        return hoi(format!("Mùng {d} này là âm lịch hay dương lịch ạ?"));
    }

    let dinh = match dinh_ngay(ngay.as_ref(), hom_nay) {
        Ok(d) => d,
        Err(cau_hoi) => return hoi(cau_hoi),
    };

    // Lặp chỉ nhận khi chữ lặp có nguyên trong câu người dùng nói; không thì là một lần.
    let lap_noi = t
        .lap
        .as_ref()
        .filter(|l| !l.chu.trim().is_empty() && chuan(cau).contains(&chuan(&l.chu)));
    let lap = match lap_noi {
        None => Lap::Mot,
        Some(l) => match l.kieu {
            KieuLap::Ngay => Lap::Ngay,
            KieuLap::Tuan => {
                let thu = if !l.thu.is_empty() {
                    l.thu.clone()
                } else if let Some(n) = &ngay {
                    vec![match n.kieu {
                        KieuNgay::Thu => n.thu.unwrap_or_else(|| dinh.dau.weekday().number_from_monday()),
                        _ => dinh.dau.weekday().number_from_monday(),
                    }]
                } else {
                    return hoi("Thứ mấy hằng tuần ạ?".into());
                };
                Lap::Tuan(thu)
            }
            KieuLap::Thang => {
                let d = ngay.as_ref().and_then(|n| n.ngay).or_else(|| {
                    ngay.as_ref().map(|_| {
                        if dinh.am {
                            ngay_am(dinh.dau).0 as u32
                        } else {
                            dinh.dau.day()
                        }
                    })
                });
                match d {
                    None => return hoi("Ngày nào hằng tháng ạ?".into()),
                    Some(d) if dinh.am && d > 30 => return hoi(format!("Ngày âm không có ngày {d} ạ, ngày nào ạ?")),
                    Some(d) if dinh.am => Lap::ThangAm(d),
                    Some(d) => Lap::Thang(d),
                }
            }
            KieuLap::Nam => {
                let cap = match &ngay {
                    None => None,
                    Some(n) => match (n.ngay, n.thang) {
                        (Some(d), Some(m)) => Some((d, m)),
                        _ if dinh.am => {
                            let (na, ta, _, _) =
                                ngay_am(dinh.dau);
                            Some((na as u32, ta as u32))
                        }
                        _ => Some((dinh.dau.day(), dinh.dau.month())),
                    },
                };
                match cap {
                    None => return hoi("Ngày nào hằng năm ạ?".into()),
                    Some((d, _)) if dinh.am && d > 30 => return hoi(format!("Ngày âm không có ngày {d} ạ, ngày nào ạ?")),
                    Some((d, m)) if dinh.am => Lap::NamAm(d, m),
                    Some((d, m)) => Lap::Nam(d, m),
                }
            }
        },
    };

    // «30 Tết» năm tháng Chạp thiếu: không lặng lẽ đổi sang 29 hay nhảy năm khác mà hỏi. Lặp hằng năm thì luật lặp đã lấy ngày cuối tháng.
    if lap == Lap::Mot && dinh.thieu_30 {
        // Gửi tối ngày 29 thay cho 30: mốc 29 đề nghị đã qua thì không đề nghị mốc đã qua nữa.
        let da_qua = dinh.dau < hom_nay
            || (dinh.dau == hom_nay
                && t.gio.is_some_and(|gio| {
                    let phut = i64::from(t.phut.unwrap_or(0));
                    let p = match t.buoi {
                        Some(b) => phut_buoi(gio, phut, t.kem, b),
                        None if (1..=11).contains(&gio) => i64::from(gio) * 60 + if t.kem { -phut } else { phut } + 720,
                        None => phut_buoi(gio, phut, t.kem, Buoi::Sang),
                    };
                    luc_cua(dinh.dau, p).is_some_and(|luc| luc <= bay_gio)
                }));
        if da_qua {
            return hoi("Tháng âm này chỉ có 29 ngày và mốc đó đã qua rồi ạ, ngày nào ạ?".into());
        }
        return hoi(format!("{} {} được không ạ?", super::super::noi("Tháng âm này chỉ có 29 ngày, {em} nhắc"), ta_ngay(dinh.dau, true)));
    }

    // Thiếu giờ thì hỏi giờ, không đoán; ngày âm đã rõ thì ghi luôn ngày dương đã đổi.
    let Some(gio) = t.gio else {
        if lap == Lap::Mot && dinh.co_dinh && dinh.dau < hom_nay {
            return hoi(format!("Ngày {} đã qua rồi ạ, ngày nào ạ?", ta_ngay(dinh.dau, dinh.am)));
        }
        let khi = if ngay.is_some() { format!("Ngày {} ", ta_ngay(dinh.dau, dinh.am)) } else { String::new() };
        return Moc::Hoi(if thieu_viec {
            format!("{} {khi}mấy giờ ạ?", super::super::noi("{Em} nhắc việc gì,"))
        } else {
            format!("{khi}mấy giờ ạ?")
        });
    };
    if t.kem && t.phut.is_none() {
        return hoi(format!("{gio} giờ kém mấy phút ạ?"));
    }
    let phut = i64::from(t.phut.unwrap_or(0));

    // Giờ 1–11 không nói buổi: chỉ một cách hiểu còn ở phía trước thì lấy cách đó, cả hai còn thì hỏi.
    let phut_ngay = if let Some(buoi) = t.buoi {
        phut_buoi(gio, phut, t.kem, buoi)
    } else if (1..=11).contains(&gio) {
        let sang = i64::from(gio) * 60 + if t.kem { -phut } else { phut };
        let toi = sang + 720;
        let chon = if t.hoi_buoi || lap != Lap::Mot || dinh.tim == Some(Tim::MoiNgay) {
            None
        } else {
            let con: Vec<i64> = [sang, toi]
                .into_iter()
                .filter(|p| luc_cua(dinh.dau, *p).is_some_and(|luc| luc > bay_gio))
                .collect();
            match con.len() {
                1 => Some(con[0]),
                0 if dinh.co_dinh => {
                    let luc = luc_cua(dinh.dau, toi).unwrap_or(bay_gio);
                    return hoi(format!("{} đã qua rồi ạ, ngày nào ạ?", ta_moc(luc, dinh.am)));
                }
                _ => None,
            }
        };
        match chon {
            Some(p) => p,
            None => {
                let kia = if gio < 6 { "chiều" } else { "tối" };
                return Moc::Hoi(if thieu_viec {
                    format!("{} {gio} giờ sáng hay {kia} ạ?", super::super::noi("{Em} nhắc việc gì,"))
                } else {
                    format!("{gio} giờ sáng hay {kia} ạ?")
                });
            }
        }
    } else {
        phut_buoi(gio, phut, t.kem, Buoi::Sang)
    };

    // Lần đầu còn ở phía trước. Lặp tuần/tháng/năm theo ngày đã nói thì dò từ hôm nay: nhiều thứ thì lấy thứ gần nhất, tháng thiếu thì lấy ngày cuối tháng.
    let luc = if lap == Lap::Mot {
        if dinh.co_dinh {
            let Some(luc) = luc_cua(dinh.dau, phut_ngay) else {
                return hoi(super::super::noi("{Em} chưa tính được giờ ạ, nói lại giúp {em} ạ?"));
            };
            if luc <= bay_gio {
                return hoi(format!("{} đã qua rồi ạ, ngày nào ạ?", ta_moc(luc, dinh.am)));
            }
            luc
        } else {
            let tim = dinh.tim.unwrap_or(Tim::MoiNgay);
            let mut d = dinh.dau;
            loop {
                let Some(luc) = luc_cua(d, phut_ngay) else {
                    return hoi(super::super::noi("{Em} chưa tính được giờ ạ, nói lại giúp {em} ạ?"));
                };
                if luc > bay_gio {
                    break luc;
                }
                let Some(ke) = quet(tim, d + Khoang::days(1)) else {
                    return hoi("Ngày đó không có ạ, ngày nào ạ?".into());
                };
                d = ke;
            }
        }
    } else {
        let bat_dau = if !dinh.co_dinh
            && ngay.is_some()
            && matches!(lap, Lap::Tuan(_) | Lap::Thang(_) | Lap::ThangAm(_) | Lap::Nam(..) | Lap::NamAm(..))
        {
            hom_nay
        } else {
            dinh.dau
        };
        // Giờ đêm lệch sang hôm sau: ngày khớp lịch là ngày đã nói, mốc thật cộng phần lệch.
        let lech = phut_ngay.div_euclid(1440);
        let dong_ho = phut_ngay.rem_euclid(1440);
        let Some(goc) = luc_cua(bat_dau, dong_ho) else {
            return hoi(super::super::noi("{Em} chưa tính được giờ ạ, nói lại giúp {em} ạ?"));
        };
        let nguong = bay_gio - lech * 86_400;
        let luc_goc = if goc > nguong && khop(&lap, bat_dau) {
            Some(goc)
        } else {
            ke_tiep(&lap, goc, nguong)
        };
        match luc_goc {
            Some(luc) => luc + lech * 86_400,
            None => return hoi(super::super::noi("{Em} chưa tính được lần nhắc đầu ạ, nói lại giúp {em} ạ?")),
        }
    };

    if thieu_viec {
        return Moc::Hoi(format!("{} {} ạ?", super::super::noi("{Em} nhắc việc gì lúc"), ta_moc(luc, dinh.am)));
    }
    Moc::Du { luc, lap, am: dinh.am }
}

#[cfg(test)]
mod tests {
    use super::super::{ma, tu_ma};
    use super::*;
    use serde_json::json;

    fn gio(s: &str) -> i64 {
        NHA.from_local_datetime(&NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M").expect("giờ"))
            .single()
            .expect("giờ nhà")
            .timestamp()
    }

    /// Bây giờ giả: thứ Sáu 01/01/2027 07:05.
    fn bay() -> i64 {
        gio("2027-01-01 07:05")
    }

    fn tinh_json(v: Value, cau: &str) -> Moc {
        tinh(&doc_tach(&v).expect("tách"), cau, None, bay())
    }

    fn du(v: Value, cau: &str) -> (i64, Lap, bool) {
        match tinh_json(v, cau) {
            Moc::Du { luc, lap, am } => (luc, lap, am),
            Moc::Hoi(h) => panic!("phải đủ mốc, lại hỏi: {h}"),
        }
    }

    fn hoi(v: Value, cau: &str) -> String {
        match tinh_json(v, cau) {
            Moc::Hoi(h) => h,
            Moc::Du { luc, .. } => panic!("phải hỏi, lại ra mốc {}", ta_moc(luc, false)),
        }
    }

    #[test]
    fn moc_thuong_gap() {
        let viec = "việc";
        assert_eq!(
            du(json!({"gio": "6", "buoi": "sáng", "ngay": {"kieu": "mai"}, "noidung": viec}), "6 giờ sáng mai").0,
            gio("2027-01-02 06:00")
        );
        assert_eq!(
            du(json!({"gio": 3, "buoi": "chiều", "ngay": {"kieu": "hôm nay"}, "noidung": viec}), "3 giờ chiều nay").0,
            gio("2027-01-01 15:00")
        );
        let (luc, lap, _) = du(
            json!({"gio": 8, "buoi": "sáng", "ngay": {"kieu": "thứ", "thu": 2, "tuansau": true}, "noidung": viec}),
            "thứ 2 tuần sau 8h sáng",
        );
        assert_eq!((luc, lap), (gio("2027-01-04 08:00"), Lap::Mot));
        assert_eq!(
            du(json!({"gio": 2, "buoi": "chiều", "ngay": {"kieu": "thứ", "thu": 6, "tuansau": true}, "noidung": viec}), "thứ 6 tuần sau 2h chiều").0,
            gio("2027-01-08 14:00")
        );
        assert_eq!(
            du(json!({"gio": 9, "buoi": "tối", "ngay": {"kieu": "ngày", "ngay": 15}, "noidung": viec}), "ngày 15 này 9h tối").0,
            gio("2027-01-15 21:00")
        );
        assert_eq!(
            du(json!({"gio": 7, "phut": 30, "buoi": "tối", "ngay": {"kieu": "thứ", "thu": 8}, "noidung": viec}), "chủ nhật 7 rưỡi tối").0,
            gio("2027-01-03 19:30")
        );
        assert_eq!(du(json!({"sauphut": 45, "noidung": viec}), "45 phút nữa").0, gio("2027-01-01 07:50"));
        assert_eq!(
            du(json!({"gio": 8, "buoi": "tối", "ngay": {"kieu": "mai"}, "noidung": viec}), "8h tối mai").0,
            gio("2027-01-02 20:00")
        );
        assert_eq!(
            du(json!({"gio": 10, "phut": 15, "kem": true, "buoi": "sáng", "ngay": {"kieu": "mai"}, "noidung": viec}), "10 giờ kém 15 sáng mai").0,
            gio("2027-01-02 09:45")
        );
        assert_eq!(
            du(json!({"gio": 12, "buoi": "đêm", "ngay": {"kieu": "hôm nay"}, "noidung": viec}), "12 giờ đêm nay").0,
            gio("2027-01-02 00:00")
        );
        assert_eq!(
            du(json!({"gio": 7, "buoi": "sáng", "ngay": {"kieu": "ngày", "ngay": 10, "thangsau": true, "am": false}, "noidung": viec}), "ngày 10 tháng sau 7h sáng").0,
            gio("2027-02-10 07:00")
        );
    }

    #[test]
    fn moc_am_lich() {
        let viec = "việc";
        let (luc, _, am) = du(
            json!({"gio": 8, "buoi": "sáng", "ngay": {"kieu": "ngày", "ngay": 1, "thang": 1, "am": true, "mung": true}, "noidung": viec}),
            "mùng 1 Tết 8h sáng",
        );
        assert_eq!((luc, am), (gio("2027-02-06 08:00"), true));
        assert_eq!(
            du(json!({"gio": 7, "buoi": "sáng", "ngay": {"kieu": "ngày", "ngay": 15, "thang": 1, "am": true}, "noidung": viec}), "rằm tháng Giêng 7h sáng").0,
            gio("2027-02-20 07:00")
        );
        assert_eq!(
            du(json!({"gio": 6, "buoi": "chiều", "ngay": {"kieu": "ngày", "ngay": 15, "am": true}, "noidung": viec}), "rằm này 6h chiều").0,
            gio("2027-01-22 18:00")
        );
        assert_eq!(
            du(json!({"gio": 6, "buoi": "tối", "ngay": {"kieu": "ngày", "ngay": 23, "thang": 12, "am": true}, "noidung": viec}), "23 tháng 12 âm 6h tối").0,
            gio("2027-01-30 18:00")
        );
        assert_eq!(ta_moc(gio("2027-02-20 07:00"), true), "07:00 thứ Bảy 20/02/2027 (rằm tháng Giêng)");
    }

    #[test]
    fn thang_sau_am_la_thang_nhuan_cung_so() {
        // 01/07/2025 đang ở tháng 6 âm thường, năm ấy nhuận tháng 6: mùng 10 tháng sau là mùng 10 tháng 6 nhuận, 03/08/2025.
        let t = doc_tach(&json!({"gio": 7, "buoi": "sáng", "ngay": {"kieu": "ngày", "ngay": 10, "thangsau": true, "am": true, "mung": true}, "noidung": "việc"})).expect("tách");
        assert_eq!(
            tinh(&t, "mùng 10 tháng sau âm 7h sáng", None, gio("2025-07-01 07:05")),
            Moc::Du { luc: gio("2025-08-03 07:00"), lap: Lap::Mot, am: true }
        );
    }

    #[test]
    fn sau_phut_kem_lap_hang_ngay() {
        let (luc, lap, _) = du(
            json!({"sauphut": 15, "lap": {"chu": "lặp hằng ngày", "kieu": "ngày"}, "noidung": "uống thuốc"}),
            "15 phút nữa nhắc uống thuốc, lặp hằng ngày",
        );
        assert_eq!((luc, lap.clone()), (gio("2027-01-01 07:20"), Lap::Ngay));
        assert_eq!(ke_tiep(&lap, luc, luc), Some(gio("2027-01-02 07:20")));
    }

    #[test]
    fn lap_theo_thang_am_va_nam() {
        let viec = "việc";
        let (luc, lap, am) = du(
            json!({"gio": 7, "buoi": "sáng", "ngay": {"kieu": "ngày", "ngay": 15, "am": true},
                   "lap": {"chu": "mỗi rằm", "kieu": "tháng"}, "noidung": viec}),
            "Nhắc em mỗi rằm 7 giờ sáng",
        );
        assert_eq!((luc, lap.clone(), am), (gio("2027-01-22 07:00"), Lap::ThangAm(15), true));
        assert_eq!(ke_tiep(&lap, luc, luc), Some(gio("2027-02-20 07:00")));

        let (luc, lap, _) = du(
            json!({"gio": 9, "buoi": "sáng", "ngay": {"kieu": "ngày", "ngay": 10, "thang": 3, "am": true},
                   "lap": {"chu": "hằng năm", "kieu": "năm"}, "noidung": viec}),
            "Giỗ 10 tháng 3 âm hằng năm 9h sáng",
        );
        assert_eq!(lap, Lap::NamAm(10, 3));
        let ke = ke_tiep(&lap, luc, luc).expect("lần kế");
        assert!(ke - luc > 350 * 86_400, "lần kế cách lần đầu hơn 350 ngày");
        let d = ngay_cua(ke).expect("ngày");
        assert_eq!(
            ngay_am(d),
            (10, 3, 2028, false)
        );

        let (luc, lap, _) = du(
            json!({"gio": 9, "buoi": "tối", "lap": {"chu": "mỗi ngày", "kieu": "ngày"}, "noidung": viec}),
            "mỗi ngày 9 giờ tối",
        );
        assert_eq!((luc, lap), (gio("2027-01-01 21:00"), Lap::Ngay));

        let (luc, lap, _) = du(
            json!({"gio": 5, "buoi": "chiều", "lap": {"chu": "hằng tuần", "kieu": "tuần", "thu": [2, 4, 6]}, "noidung": viec}),
            "thứ 2 4 6 hằng tuần 5h chiều",
        );
        assert_eq!((luc, lap), (gio("2027-01-01 17:00"), Lap::Tuan(vec![1, 3, 5])));

        // AI bịa lặp: chữ lặp không có trong câu thì là một lần.
        let (luc, lap, _) = du(
            json!({"gio": 9, "buoi": "tối", "ngay": {"kieu": "mai"},
                   "lap": {"chu": "mỗi ngày", "kieu": "ngày"}, "noidung": viec}),
            "Nhắc em 9 giờ tối mai",
        );
        assert_eq!((luc, lap), (gio("2027-01-02 21:00"), Lap::Mot));

        // 29/02 hằng năm: năm thường lấy 28/02, năm nhuận đúng 29/02.
        let (luc, lap, _) = du(
            json!({"gio": 9, "buoi": "sáng", "ngay": {"kieu": "ngày", "ngay": 29, "thang": 2, "am": false},
                   "lap": {"chu": "hằng năm", "kieu": "năm"}, "noidung": viec}),
            "29/02 hằng năm 9h sáng",
        );
        assert_eq!((luc, lap.clone()), (gio("2027-02-28 09:00"), Lap::Nam(29, 2)));
        assert_eq!(ke_tiep(&lap, luc, luc), Some(gio("2028-02-29 09:00")));
    }

    #[test]
    fn nhu_truoc_hang_nam_am() {
        let truoc = Ngay {
            kieu: KieuNgay::Ngay,
            ngay: Some(23),
            thang: Some(12),
            am: Some(true),
            ..Ngay::default()
        };
        let t = doc_tach(&json!({"gio": 6, "buoi": "tối", "ngay": {"kieu": "ngày", "nhutruoc": true},
                                 "lap": {"chu": "hằng năm", "kieu": "năm"}, "noidung": "việc"}))
        .expect("tách");
        match tinh(&t, "như trước hằng năm 6h tối", Some(&truoc), bay()) {
            Moc::Du { luc, lap, am } => {
                assert_eq!((luc, lap.clone(), am), (gio("2027-01-30 18:00"), Lap::NamAm(23, 12), true));
                assert_eq!(ke_tiep(&lap, luc, luc), Some(gio("2028-01-19 18:00")));
            }
            Moc::Hoi(h) => panic!("phải đủ mốc, lại hỏi: {h}"),
        }
    }

    #[test]
    fn thieu_thi_hoi_dung_dieu_do() {
        let viec = "việc";
        let h = hoi(
            json!({"gio": 7, "buoi": "sáng", "ngay": {"kieu": "ngày", "ngay": 10, "thangsau": true, "mung": true}, "noidung": viec}),
            "mùng 10 tháng sau 7h sáng",
        );
        assert!(h.contains("âm lịch hay dương lịch"), "{h}");
        let h = hoi(json!({"gio": 9, "buoi": "sáng", "ngay": {"kieu": "ngày", "ngay": 31, "thang": 2}, "noidung": viec}), "31 tháng 2 9h sáng");
        assert!(h.contains("Tháng 2 không có ngày 31"), "{h}");
        let h = hoi(json!({"ngay": {"kieu": "mai"}, "noidung": viec}), "mai nhắc em");
        assert!(h.contains("mấy giờ"), "{h}");
        let h = hoi(json!({"gio": 6}), "6h");
        assert!(h.contains("việc gì") && h.contains("sáng hay tối"), "{h}");
        let h = hoi(json!({"ngay": {"kieu": "ngày", "ngay": 23, "thang": 12, "am": true}, "noidung": viec}), "23 tháng 12 âm");
        assert!(h.contains("30/01/2027") && h.contains("mấy giờ"), "{h}");
        let h = hoi(
            json!({"gio": 9, "buoi": "sáng", "ngay": {"kieu": "ngày", "ngay": 21, "thang": 12, "nam": 2012}, "noidung": viec}),
            "21 tháng 12 năm 2012 9h sáng",
        );
        assert!(h.contains("đã qua"), "{h}");
        let (luc, _, _) = du(
            json!({"gio": 9, "buoi": "sáng", "ngay": {"kieu": "ngày", "ngay": 21, "thang": 12, "nam": 2028}, "noidung": viec}),
            "21 tháng 12 năm 2028 9h sáng",
        );
        assert_eq!(ta_moc(luc, false), "09:00 thứ Năm 21/12/2028");
    }

    #[test]
    fn ba_muoi_tet_thang_thieu_thi_hoi_con_lap_nam_thi_lay_29() {
        let ngay = json!({"kieu": "ngày", "ngay": 30, "thang": 12, "am": true});
        let h = hoi(json!({"gio": 8, "buoi": "tối", "ngay": ngay, "noidung": "cúng"}), "30 Tết 8h tối cúng");
        assert!(h.contains("29 ngày") && h.contains("05/02/2027"), "{h}");
        let (luc, lap, _) = du(
            json!({"gio": 8, "buoi": "tối", "ngay": ngay, "lap": {"chu": "hằng năm", "kieu": "năm"}, "noidung": "cúng"}),
            "30 Tết hằng năm 8h tối cúng",
        );
        assert_eq!((luc, lap), (gio("2027-02-05 20:00"), Lap::NamAm(30, 12)));
    }

    #[test]
    fn ba_muoi_tet_gui_toi_29_thi_khong_de_nghi_moc_da_qua() {
        // 05/02/2027 là 29 tháng Chạp thay cho 30; gửi lúc 21:00 hôm ấy cho 8h tối thì mốc 29 đã qua.
        let t = doc_tach(&json!({"gio": 8, "buoi": "tối", "ngay": {"kieu": "ngày", "ngay": 30, "thang": 12, "am": true}, "noidung": "cúng"})).expect("tách");
        match tinh(&t, "30 Tết 8h tối cúng", None, gio("2027-02-05 21:00")) {
            Moc::Hoi(h) => assert!(h.contains("đã qua") && !h.contains("05/02/2027"), "{h}"),
            Moc::Du { luc, .. } => panic!("phải hỏi, lại ra mốc {}", ta_moc(luc, true)),
        }
    }

    #[test]
    fn ba_muoi_am_thang_du_va_hom_nay_la_30() {
        let t = doc_tach(&json!({"gio": 8, "buoi": "tối", "ngay": {"kieu": "ngày", "ngay": 30, "thang": 11, "am": true}, "noidung": "cúng"})).expect("tách");
        // 30/11 âm năm Bính Ngọ là 07/01/2027: nhắn trước đó lẫn nhắn đúng sáng hôm ấy đều ra tối hôm ấy.
        for luc in [bay(), gio("2027-01-07 07:00")] {
            assert_eq!(tinh(&t, "30 tháng 11 âm 8h tối", None, luc), Moc::Du { luc: gio("2027-01-07 20:00"), lap: Lap::Mot, am: true });
        }
    }

    #[test]
    fn thu_hang_tuan_de_o_phan_ngay_van_du() {
        let (luc, lap, _) = du(
            json!({"gio": 5, "buoi": "chiều", "ngay": {"kieu": "thứ", "thu": [2, 4, 6]}, "lap": {"chu": "hằng tuần", "kieu": "tuần"}, "noidung": "đón con"}),
            "thứ 2 4 6 hằng tuần 5h chiều đón con",
        );
        assert_eq!((luc, lap), (gio("2027-01-01 17:00"), Lap::Tuan(vec![1, 3, 5])));
    }

    #[test]
    fn sinh_nhat_nam_cu_lap_hang_nam_khong_bi_coi_la_da_qua() {
        let v = |gio: Value| json!({"gio": gio, "buoi": "sáng", "ngay": {"kieu": "ngày", "ngay": 21, "thang": 12, "nam": 2012}, "lap": {"chu": "hằng năm", "kieu": "năm"}, "noidung": "sinh nhật"});
        let cau = "sinh nhật 21/12/2012 hằng năm";
        assert!(hoi(v(Value::Null), cau).contains("mấy giờ"));
        assert_eq!(du(v(json!(9)), cau).0, gio("2027-12-21 09:00"));
    }

    #[test]
    fn gio_dau_chieu_hoi_sang_hay_chieu() {
        let h = hoi(json!({"gio": 3, "ngay": {"kieu": "mai"}, "noidung": "họp"}), "mai 3h họp");
        assert!(h.contains("3 giờ sáng hay chiều"), "{h}");
    }

    #[test]
    fn gio_sau_theo_buoi_cua_gio_truoc() {
        let moc = |v: Value, cau: &str| -> Vec<Moc> {
            let mut ds: Vec<Tach> = v.as_array().expect("danh sách").iter().map(|x| doc_tach(x).expect("tách")).collect();
            noi_tiep(&mut ds);
            ds.iter().map(|t| tinh(t, cau, None, bay())).collect()
        };
        let toi = json!({"gio": 9, "buoi": "tối", "ngay": {"kieu": "hôm nay"}, "noidung": "tắt đèn trần"});
        let m = moc(json!([toi, {"gio": 10, "noidung": "tắt điều hòa"}]), "9h tối nay tắt đèn trần, 10h tắt điều hòa");
        assert_eq!(m[1], Moc::Du { luc: gio("2027-01-01 22:00"), lap: Lap::Mot, am: false });
        let m = moc(json!([toi, {"gio": 6, "noidung": "tắt quạt"}]), "9h tối nay tắt đèn trần, 6h tắt quạt");
        assert!(matches!(&m[1], Moc::Hoi(h) if h.contains("6 giờ sáng hay")), "{:?}", m[1]);
        // AI chép cả ngày sang giờ sau thì vẫn là một buổi; ngày khác thì phải hỏi.
        let mai = json!({"gio": 9, "buoi": "tối", "ngay": {"kieu": "mai"}, "noidung": "tắt đèn trần"});
        let m = moc(json!([mai, {"gio": 10, "ngay": {"kieu": "mai"}, "noidung": "tắt điều hòa"}]), "9h tối mai tắt đèn trần, 10h tắt điều hòa");
        assert_eq!(m[1], Moc::Du { luc: gio("2027-01-02 22:00"), lap: Lap::Mot, am: false });
        let m = moc(json!([mai, {"gio": 10, "ngay": {"kieu": "mốt"}, "noidung": "tắt điều hòa"}]), "9h tối mai tắt đèn trần, 10h ngày kia tắt điều hòa");
        assert!(matches!(&m[1], Moc::Hoi(_)), "{:?}", m[1]);
        // Đã tự nói buổi thì theo đúng buổi ấy.
        let m = moc(json!([toi, {"gio": 6, "buoi": "sáng", "ngay": {"kieu": "mai"}, "noidung": "bật đèn"}]), "9h tối nay tắt đèn trần, 6h sáng mai bật đèn");
        assert_eq!(m[1], Moc::Du { luc: gio("2027-01-02 06:00"), lap: Lap::Mot, am: false });
        let lap = json!({"gio": 9, "buoi": "tối", "lap": {"chu": "mỗi tối", "kieu": "ngày"}, "noidung": "tắt đèn"});
        let m = moc(json!([lap, {"gio": 10, "noidung": "tắt quạt"}]), "mỗi tối 9h tắt đèn, 10h tắt quạt");
        assert_eq!(m[1], Moc::Du { luc: gio("2027-01-01 22:00"), lap: Lap::Ngay, am: false });
    }

    #[test]
    fn gio_sau_ngay_chep_khac_o_am_van_theo_buoi_truoc() {
        let moc = |v: Value, cau: &str| -> Vec<Moc> {
            let mut ds: Vec<Tach> = v.as_array().expect("danh sách").iter().map(|x| doc_tach(x).expect("tách")).collect();
            noi_tiep(&mut ds);
            ds.iter().map(|t| tinh(t, cau, None, bay())).collect()
        };
        // Ngày mai chép sang giờ sau có ghi `am: false`, giờ trước không ghi ô `am`: vẫn cùng một ngày tính ra.
        let m = moc(
            json!([{"gio": 9, "buoi": "tối", "ngay": {"kieu": "mai"}, "noidung": "tắt đèn"},
                   {"gio": 10, "ngay": {"kieu": "mai", "am": false}, "noidung": "tắt quạt"}]),
            "9h tối mai tắt đèn, 10h tắt quạt",
        );
        assert_eq!(m[1], Moc::Du { luc: gio("2027-01-02 22:00"), lap: Lap::Mot, am: false });
        // Giờ sau sớm hơn giờ trước, ngày hôm nay chép sang: hỏi sáng hay tối, không tự chốt 18:00 vì 06:00 đã qua lúc 07:05.
        let m = moc(
            json!([{"gio": 9, "buoi": "tối", "ngay": {"kieu": "hôm nay"}, "noidung": "tắt đèn"},
                   {"gio": 6, "ngay": {"kieu": "hôm nay", "am": false}, "noidung": "tắt quạt"}]),
            "9h tối nay tắt đèn, 6h tắt quạt",
        );
        assert!(matches!(&m[1], Moc::Hoi(h) if h.contains("6 giờ sáng hay")), "{:?}", m[1]);
        // Giờ trước buổi sáng: chỉ 3 giờ chiều là tới sau, không hỏi thừa và vẫn là ngày mai.
        let m = moc(
            json!([{"gio": 9, "buoi": "sáng", "ngay": {"kieu": "mai"}, "noidung": "họp"}, {"gio": 3, "noidung": "đón con"}]),
            "9h sáng mai họp, 3h đón con",
        );
        assert_eq!(m[1], Moc::Du { luc: gio("2027-01-02 15:00"), lap: Lap::Mot, am: false });
        // Giờ trước không nói ngày, giờ sau nói «hôm nay»: không được đẩy sang ngày mai.
        let mut ds: Vec<Tach> = [json!({"gio": 9, "buoi": "tối", "noidung": "a"}), json!({"gio": 10, "ngay": {"kieu": "hôm nay"}, "noidung": "b"})].iter().map(|x| doc_tach(x).expect("tách")).collect();
        noi_tiep(&mut ds);
        assert!(matches!(tinh(&ds[1], "9h tối a, 10h hôm nay b", None, gio("2027-01-01 23:00")), Moc::Hoi(_)));
    }

    #[test]
    fn ma_lap_moi_di_vong_va_doc_tach_rac() {
        for (lap, ma_lap) in [(Lap::ThangAm(15), "thangam:15"), (Lap::Nam(21, 12), "nam:21-12"), (Lap::NamAm(10, 3), "namam:10-3")] {
            assert_eq!(ma(&lap), ma_lap);
            assert_eq!(tu_ma(ma_lap), lap);
        }
        assert!(doc_tach(&json!("rác")).is_none());
        assert!(doc_tach(&json!([1, 2])).is_none());
        assert!(doc_tach(&json!({"gio": 25})).is_none());
        assert!(doc_tach(&json!({"gio": "abc"})).is_none());
        assert!(doc_tach(&json!({})).is_some());
        assert_eq!(doc_tach(&json!({"gio": "6", "phut": "30"})).expect("tách").gio, Some(6));
    }
}
