//! Đọc tệp ICS (RFC 5545) và liệt kê các buổi trong một khoảng thời gian. Không gọi mạng. Nội dung tệp là dữ liệu không tin:
//! mọi vòng lặp đều có trần, một sự kiện hỏng chỉ mất đúng sự kiện đó.

use std::collections::{HashMap, HashSet};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;
use std::time::{Duration, Instant};

use chrono::{DateTime, Datelike, NaiveDate, NaiveDateTime, Offset, TimeDelta, TimeZone, Utc};
use rrule::{RRule, RRuleSet, Tz, Unvalidated};

use super::sach;

const SU_KIEN_TOI_DA: usize = 20_000;
/// Số buổi duyệt qua cho mỗi sự kiện, tính từ buổi đầu: đủ cho lịch hằng ngày hơn 50 năm.
const BUOI_DUYET_TOI_DA: usize = 20_000;
/// Chuẩn chỉ cho một luật lặp mỗi sự kiện.
const LUAT_TOI_DA: usize = 4;
/// Cả tệp chỉ được tính trong chừng này.
const HAN_TINH: Duration = Duration::from_secs(3);

type Luc = DateTime<Tz>;

pub(super) struct SuKien {
    pub tieu_de: String,
    pub dia_diem: String,
    pub mo_ta: String,
    pub ca_ngay: bool,
    bat_dau: Luc,
    dai: TimeDelta,
    /// Luật lặp đã đổi `UNTIL` sang UTC.
    luat: Vec<String>,
    them: Vec<Luc>,
    bo: Vec<Luc>,
    /// Buổi bị dời hay huỷ bằng bản ghi riêng; dùng chung cho mọi bản ghi cùng UID, kẻo tệp nhỏ cũng phình bộ nhớ theo tích.
    doi: Option<Arc<Vec<Luc>>>,
}

#[derive(Default)]
pub(super) struct Lich {
    pub su_kien: Vec<SuKien>,
    /// Số sự kiện khai múi giờ không nhận ra, đành coi là giờ nhà.
    pub mui_gio_la: usize,
}

pub(super) struct Buoi<'a> {
    pub sk: &'a SuKien,
    pub bat_dau: DateTime<Utc>,
    pub ket_thuc: DateTime<Utc>,
}

#[derive(Default)]
pub(super) struct KetQua<'a> {
    pub buoi: Vec<Buoi<'a>>,
    pub luat_hong: usize,
    pub bi_cat: bool,
}

/// Một dòng `TÊN;KHOÁ=giá trị:nội dung`.
struct Dong {
    ten: String,
    tham_so: HashMap<String, String>,
    gia_tri: String,
}

/// Dấu «:» và «;» nằm trong ngoặc kép (`TZID="(UTC+07:00) Bangkok"`) không phải dấu ngăn.
fn tach_dong(d: &str) -> Option<Dong> {
    let (mut trong_ngoac, mut dau, mut phan) = (false, 0, Vec::new());
    let mut het = None;
    for (i, c) in d.char_indices() {
        match c {
            '"' => trong_ngoac = !trong_ngoac,
            ';' if !trong_ngoac => {
                phan.push(&d[dau..i]);
                dau = i + 1;
            }
            ':' if !trong_ngoac => {
                phan.push(&d[dau..i]);
                het = Some(i + 1);
                break;
            }
            _ => {}
        }
    }
    let gia_tri = d[het?..].trim().to_string();
    let mut phan = phan.into_iter();
    let ten = phan.next()?.trim().to_ascii_uppercase();
    let tham_so = phan
        .filter_map(|p| p.split_once('='))
        .map(|(k, v)| (k.trim().to_ascii_uppercase(), v.trim().trim_matches('"').to_string()))
        .collect();
    Some(Dong { ten, tham_so, gia_tri })
}

fn chu(s: &str, dai: usize) -> String {
    let mut ra = String::with_capacity(s.len());
    let mut it = s.chars();
    while let Some(c) = it.next() {
        match c {
            '\\' => match it.next() {
                Some('n' | 'N') => ra.push(' '),
                Some(c) => ra.push(c),
                None => {}
            },
            c => ra.push(c),
        }
    }
    sach(&ra, dai)
}

/// `[+-]HHMM[SS]` thành số giây.
fn do_lech(s: &str) -> Option<i32> {
    let (dau, so) = if let Some(s) = s.strip_prefix('-') { (-1, s) } else { (1, s.strip_prefix('+').unwrap_or(s)) };
    if so.len() < 4 || !so.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    Some(dau * (so[..2].parse::<i32>().ok()? * 3600 + so[2..4].parse::<i32>().ok()? * 60))
}

/// Khối `VTIMEZONE`: tháng bắt đầu và độ lệch của giờ thường, giờ hè.
#[derive(Default, Clone, Copy)]
struct KhaiMuiGio {
    thuong: Option<(u32, i32)>,
    he: Option<(u32, i32)>,
}

impl KhaiMuiGio {
    /// Tên múi giờ riêng của phần mềm (Outlook: «SE Asia Standard Time») không có trong bảng IANA, nhưng tệp luôn kèm luật giờ.
    /// Tìm múi giờ IANA có cùng độ lệch trong năm nay, ưu tiên múi giờ nhà.
    fn tim(&self, nha: chrono_tz::Tz) -> Option<chrono_tz::Tz> {
        let nam = Utc::now().year();
        let thuong = self.thuong.or(self.he)?;
        // Giữa tháng kế tiếp thì chắc chắn đã đổi giờ.
        let moc = |(thang, lech): (u32, i32)| (thang % 12 + 1, lech);
        let can = match self.he {
            Some(he) => [moc(thuong), moc(he)],
            None => [(1, thuong.1), (7, thuong.1)],
        };
        std::iter::once(nha).chain(chrono_tz::TZ_VARIANTS).find(|tz| {
            can.iter().all(|(thang, lech)| {
                let ngay = NaiveDate::from_ymd_opt(nam, *thang, 15).and_then(|d| d.and_hms_opt(12, 0, 0));
                ngay.is_some_and(|n| tz.offset_from_utc_datetime(&n).fix().local_minus_utc() == *lech)
            })
        })
    }
}

struct BangMuiGio {
    nha: chrono_tz::Tz,
    khai: HashMap<String, KhaiMuiGio>,
    da_tim: HashMap<String, Option<chrono_tz::Tz>>,
}

impl BangMuiGio {
    fn tim(&mut self, ten: &str) -> Option<chrono_tz::Tz> {
        let (nha, khai) = (self.nha, &self.khai);
        *self.da_tim.entry(ten.to_string()).or_insert_with(|| {
            // Có phần mềm ghi «/nơi-phát-hành/Asia/Bangkok»: thử dần các đoạn cuối.
            let doan = ten.match_indices('/').map(|(i, _)| &ten[i + 1..]);
            std::iter::once(ten)
                .chain(doan)
                .find_map(|t| t.parse().ok())
                .or_else(|| khai.get(ten).and_then(|k| k.tim(nha)))
        })
    }
}

fn tai_gio(tz: chrono_tz::Tz, n: NaiveDateTime) -> Option<Luc> {
    let tz = Tz::Tz(tz);
    // Giờ rơi vào lúc vặn đồng hồ tới thì lùi về sau một giờ.
    tz.from_local_datetime(&n).earliest().or_else(|| tz.from_local_datetime(&n.checked_add_signed(TimeDelta::hours(1))?).earliest())
}

enum Gio {
    Ngay(NaiveDate),
    DiaPhuong(NaiveDateTime),
    Utc(NaiveDateTime),
}

fn doc_gio(s: &str) -> Option<Gio> {
    let s = s.trim();
    if s.len() == 8 {
        return NaiveDate::parse_from_str(s, "%Y%m%d").ok().map(Gio::Ngay);
    }
    let (than, utc) = s.strip_suffix(['Z', 'z']).map_or((s, false), |t| (t, true));
    let n = NaiveDateTime::parse_from_str(than, "%Y%m%dT%H%M%S").or_else(|_| NaiveDateTime::parse_from_str(than, "%Y%m%dT%H%M")).ok()?;
    Some(if utc { Gio::Utc(n) } else { Gio::DiaPhuong(n) })
}

/// Thời điểm của một giá trị và nó có phải nguyên ngày không. Giờ không nêu múi thì theo `tz`.
fn thanh_luc(s: &str, tz: chrono_tz::Tz) -> Option<(Luc, bool)> {
    Some(match doc_gio(s)? {
        Gio::Ngay(d) => (tai_gio(tz, d.and_hms_opt(0, 0, 0)?)?, true),
        Gio::DiaPhuong(n) => (tai_gio(tz, n)?, false),
        Gio::Utc(n) => (Tz::UTC.from_utc_datetime(&n), false),
    })
}

/// `P1DT2H30M`, `PT45M`, `P2W`. Có dấu trừ thì bỏ: sự kiện không kết thúc trước khi bắt đầu.
fn doc_do_dai(s: &str) -> Option<TimeDelta> {
    let (mut giay, mut so) = (0_i64, String::new());
    for c in s.trim().strip_prefix('+').unwrap_or(s.trim()).strip_prefix('P')?.chars() {
        let nhan = match c {
            '0'..='9' => {
                so.push(c);
                continue;
            }
            'T' => continue,
            'W' => 604_800,
            'D' => 86_400,
            'H' => 3600,
            'M' => 60,
            'S' => 1,
            _ => return None,
        };
        giay = giay.checked_add(so.parse::<i64>().ok()?.checked_mul(nhan)?)?;
        so.clear();
    }
    TimeDelta::try_seconds(giay)
}

/// Chuẩn bắt `UNTIL` là UTC khi sự kiện có múi giờ; nhiều phần mềm ghi ngày trần hoặc giờ địa phương. Đổi hết sang UTC, ngày
/// trần thì tính tới hết ngày đó.
fn sua_until(luat: &str, tz: chrono_tz::Tz) -> Option<String> {
    let mut ra = Vec::new();
    for p in luat.split(';').filter(|p| !p.trim().is_empty()) {
        let (k, v) = p.split_once('=')?;
        if k.trim().eq_ignore_ascii_case("UNTIL") {
            let (mut den, ca_ngay) = thanh_luc(v, tz)?;
            if ca_ngay {
                den = den.checked_add_signed(TimeDelta::seconds(86_399))?;
            }
            ra.push(format!("UNTIL={}", den.with_timezone(&Utc).format("%Y%m%dT%H%M%SZ")));
        } else {
            ra.push(p.trim().to_ascii_uppercase());
        }
    }
    // Thư viện cắt chuỗi theo byte.
    Some(ra.join(";")).filter(|s| s.is_ascii())
}

struct Khoi {
    uid: String,
    buoi_rieng: Option<Luc>,
    huy: bool,
    sk: SuKien,
}

fn doc_su_kien(ds: &[Dong], bang: &mut BangMuiGio, mui_gio_la: &mut usize) -> Option<Khoi> {
    let tim = |ten: &str| ds.iter().find(|d| d.ten == ten);
    let (nha, mut la) = (bang.nha, false);
    let mut mui = |d: &Dong| match d.tham_so.get("TZID") {
        None => nha,
        Some(t) => bang.tim(t).unwrap_or_else(|| {
            la = true;
            nha
        }),
    };
    let dau = tim("DTSTART")?;
    let tz = mui(dau);
    let (bat_dau, ca_ngay) = thanh_luc(&dau.gia_tri, tz)?;
    let het = tim("DTEND").and_then(|d| thanh_luc(&d.gia_tri, mui(d))).map(|(h, _)| h.signed_duration_since(bat_dau));
    let dai = het
        .or_else(|| doc_do_dai(&tim("DURATION")?.gia_tri))
        .unwrap_or(if ca_ngay { TimeDelta::days(1) } else { TimeDelta::zero() })
        .max(TimeDelta::zero());
    let mut nhieu = |ten: &str| -> Vec<Luc> {
        let mut ra = Vec::new();
        for d in ds.iter().filter(|d| d.ten == ten) {
            let tz = if d.tham_so.contains_key("TZID") { mui(d) } else { tz };
            ra.extend(d.gia_tri.split(',').filter_map(|g| thanh_luc(g, tz)).map(|(l, _)| l));
        }
        ra
    };
    let (them, bo) = (nhieu("RDATE"), nhieu("EXDATE"));
    let buoi_rieng = nhieu("RECURRENCE-ID").first().copied();
    let noi = |ten: &str, dai: usize| tim(ten).map(|d| chu(&d.gia_tri, dai)).unwrap_or_default();
    let khoi = Khoi {
        uid: noi("UID", 300),
        buoi_rieng,
        huy: tim("STATUS").is_some_and(|d| d.gia_tri.eq_ignore_ascii_case("CANCELLED")),
        sk: SuKien {
            tieu_de: Some(noi("SUMMARY", 200)).filter(|s| !s.is_empty()).unwrap_or_else(|| "(không tiêu đề)".into()),
            dia_diem: noi("LOCATION", 120),
            mo_ta: noi("DESCRIPTION", 500),
            ca_ngay,
            bat_dau,
            dai,
            // Luật không đọc được vẫn giữ nguyên để lúc tính báo là hỏng.
            luat: ds.iter().filter(|d| d.ten == "RRULE").map(|d| sua_until(&d.gia_tri, tz).unwrap_or_default()).collect(),
            them,
            bo,
            doi: None,
        },
    };
    *mui_gio_la += usize::from(la);
    Some(khoi)
}

pub(super) fn doc(than: &str, nha: chrono_tz::Tz) -> Result<Lich, &'static str> {
    let than = than.trim_start_matches('\u{feff}').trim_start();
    if !than.get(..15).is_some_and(|d| d.eq_ignore_ascii_case("BEGIN:VCALENDAR")) {
        return Err("nội dung tải về không phải lịch ICS; có thể là trang đăng nhập, hãy lấy lại đường dẫn bí mật");
    }
    // Dòng dài được gấp: dòng sau bắt đầu bằng khoảng trắng là phần tiếp của dòng trước.
    let than = than.replace("\r\n", "\n").replace("\n ", "").replace("\n\t", "");
    let mut bang = BangMuiGio { nha, khai: HashMap::new(), da_tim: HashMap::new() };
    let mut khoi: Vec<Vec<Dong>> = Vec::new();
    // Tên các khối đang mở. Chỉ lấy dòng nằm thẳng trong VEVENT, không lấy của VALARM bên trong.
    let mut mo: Vec<String> = Vec::new();
    let (mut ten_mui, mut khai, mut giai) = (String::new(), KhaiMuiGio::default(), (1_u32, 0_i32));
    for d in than.lines().filter_map(tach_dong) {
        match (d.ten.as_str(), mo.last().map_or("", String::as_str)) {
            ("BEGIN", _) => {
                let ten = d.gia_tri.to_ascii_uppercase();
                match ten.as_str() {
                    "VEVENT" if khoi.len() >= SU_KIEN_TOI_DA => return Err("lịch có quá nhiều sự kiện"),
                    "VEVENT" => khoi.push(Vec::new()),
                    "VTIMEZONE" => (ten_mui, khai) = (String::new(), KhaiMuiGio::default()),
                    "STANDARD" | "DAYLIGHT" => giai = (1, 0),
                    _ => {}
                }
                if mo.len() < 16 {
                    mo.push(ten);
                }
            }
            ("END", ten) => {
                match ten {
                    // Nhiều đoạn lịch sử thì đoạn cuối là luật đang dùng.
                    "STANDARD" => khai.thuong = Some(giai),
                    "DAYLIGHT" => khai.he = Some(giai),
                    "VTIMEZONE" => {
                        bang.khai.insert(std::mem::take(&mut ten_mui), khai);
                    }
                    _ => {}
                }
                mo.pop();
            }
            ("TZID", "VTIMEZONE") => ten_mui = d.gia_tri,
            ("TZOFFSETTO", "STANDARD" | "DAYLIGHT") => giai.1 = do_lech(&d.gia_tri).unwrap_or(0),
            ("DTSTART", "STANDARD" | "DAYLIGHT") => {
                giai.0 = d.gia_tri.get(4..6).and_then(|t| t.parse().ok()).filter(|t| (1..=12).contains(t)).unwrap_or(1);
            }
            (_, "VEVENT") => {
                if let Some(k) = khoi.last_mut() {
                    k.push(d);
                }
            }
            _ => {}
        }
    }
    let mut lich = Lich::default();
    let mut ds: Vec<Khoi> = khoi.iter().filter_map(|k| doc_su_kien(k, &mut bang, &mut lich.mui_gio_la)).collect();
    // Buổi bị dời hay huỷ có bản ghi riêng cùng UID: bỏ buổi gốc khỏi chuỗi lặp.
    let mut doi: HashMap<String, Vec<Luc>> = HashMap::new();
    for k in &ds {
        if let Some(l) = k.buoi_rieng {
            doi.entry(k.uid.clone()).or_default().push(l);
        }
    }
    let doi: HashMap<String, Arc<Vec<Luc>>> = doi.into_iter().map(|(u, d)| (u, Arc::new(d))).collect();
    for k in ds.iter_mut().filter(|k| k.buoi_rieng.is_none()) {
        k.sk.doi = doi.get(&k.uid).cloned();
    }
    lich.su_kien = ds.into_iter().filter(|k| !k.huy).map(|k| k.sk).collect();
    Ok(lich)
}

impl SuKien {
    /// Lúc bắt đầu của các buổi chưa kết thúc tính tới `tu` và bắt đầu không muộn hơn `den`.
    fn cac_buoi(&self, tu: DateTime<Utc>, den: DateTime<Utc>, han: Instant, bi_cat: &mut bool) -> Option<Vec<DateTime<Utc>>> {
        let con = |l: &DateTime<Utc>| *l <= den && l.checked_add_signed(self.dai).is_none_or(|h| h > tu || (h == *l && h >= tu));
        let dau = self.bat_dau.with_timezone(&Utc);
        let bo: HashSet<i64> = self.bo.iter().chain(self.doi.iter().flat_map(|d| d.iter())).map(DateTime::timestamp).collect();
        // Buổi đầu luôn thuộc chuỗi, kể cả khi nó không khớp luật lặp (Google Calendar cũng hiện như vậy).
        let mut ra: Vec<DateTime<Utc>> = std::iter::once(dau).filter(|l| con(l) && !bo.contains(&l.timestamp())).collect();
        if self.luat.is_empty() && self.them.is_empty() {
            return Some(ra);
        }
        let mut bo_luat = RRuleSet::new(self.bat_dau).set_rdates(self.them.clone());
        let mut hong = false;
        for l in self.luat.iter().take(LUAT_TOI_DA) {
            match l.parse::<RRule<Unvalidated>>().and_then(|r| r.validate(self.bat_dau)) {
                Ok(r) => bo_luat = bo_luat.rrule(r),
                Err(_) => hong = true,
            }
        }
        for (i, l) in bo_luat.limit().into_iter().enumerate() {
            let l = l.with_timezone(&Utc);
            if l > den {
                break;
            }
            if i >= BUOI_DUYET_TOI_DA || Instant::now() > han {
                *bi_cat = true;
                break;
            }
            // Tự bỏ ở đây thay vì giao cho thư viện: nó tìm buổi kế tiếp chưa bị bỏ trong một lượt gọi, không xét được hạn giờ.
            if con(&l) && !bo.contains(&l.timestamp()) && !ra.contains(&l) {
                ra.push(l);
            }
        }
        (!hong || !ra.is_empty()).then_some(ra)
    }
}

/// Các buổi của mọi lịch trong khoảng, sắp theo giờ bắt đầu. Nặng CPU: gọi trong `spawn_blocking`.
pub(super) fn liet_ke<'a>(ds: impl Iterator<Item = &'a SuKien>, tu: DateTime<Utc>, den: DateTime<Utc>) -> KetQua<'a> {
    let han = Instant::now() + HAN_TINH;
    let mut kq = KetQua::default();
    for sk in ds {
        // Luật không bao giờ ra buổi nào thì trong `cac_buoi` không có lượt nào để xét giờ. Sự kiện đơn thì rẻ, cứ tính.
        if !sk.luat.is_empty() && Instant::now() > han {
            kq.bi_cat = true;
            continue;
        }
        let mut bi_cat = false;
        // Thư viện lặp có vài chỗ `expect`; tệp lịch cố tình sai không được làm mất các sự kiện khác.
        let buoi = catch_unwind(AssertUnwindSafe(|| sk.cac_buoi(tu, den, han, &mut bi_cat))).ok().flatten();
        kq.bi_cat |= bi_cat;
        match buoi {
            None => kq.luat_hong += 1,
            Some(ds) => kq.buoi.extend(ds.into_iter().map(|l| Buoi { sk, bat_dau: l, ket_thuc: l.checked_add_signed(sk.dai).unwrap_or(l) })),
        }
    }
    kq.buoi.sort_by_key(|b| b.bat_dau);
    kq
}

#[cfg(test)]
mod tests {
    use super::*;

    const NHA: chrono_tz::Tz = chrono_tz::Asia::Ho_Chi_Minh;

    fn lich(than: &str) -> Lich {
        doc(&format!("BEGIN:VCALENDAR\r\n{}\r\nEND:VCALENDAR", than.trim().replace('\n', "\r\n")), NHA).expect("lịch")
    }

    fn su_kien(than: &str) -> Lich {
        lich(&format!("BEGIN:VEVENT\nUID:a\n{than}\nEND:VEVENT"))
    }

    fn buoi(l: &Lich, tu: &str, den: &str) -> Vec<String> {
        let g = |s: &str| NaiveDateTime::parse_from_str(s, "%Y%m%dT%H%M").expect("giờ").and_utc();
        let kq = liet_ke(l.su_kien.iter(), g(tu), g(den));
        assert!(!kq.bi_cat && kq.luat_hong == 0, "cắt={} hỏng={}", kq.bi_cat, kq.luat_hong);
        kq.buoi.iter().map(|b| b.bat_dau.format("%m%dT%H%M").to_string()).collect()
    }

    #[test]
    fn mui_gio_va_gio_he() {
        // 9 giờ sáng New York: 14:00 UTC mùa đông, 13:00 UTC từ 08/03/2026.
        let l = su_kien("DTSTART;TZID=America/New_York:20260306T090000\nRRULE:FREQ=DAILY;COUNT=4");
        assert_eq!(buoi(&l, "20260301T0000", "20260401T0000"), ["0306T1400", "0307T1400", "0308T1300", "0309T1300"]);
        assert_eq!(buoi(&su_kien("DTSTART:20260306T090000Z"), "20260301T0000", "20260401T0000"), ["0306T0900"]);
        assert_eq!(buoi(&su_kien("DTSTART:20260306T090000"), "20260301T0000", "20260401T0000"), ["0306T0200"]);
    }

    #[test]
    fn mui_gio_kieu_outlook_lay_theo_luat_gio_trong_tep() {
        let vtz = |ten: &str, he: &str| {
            format!("BEGIN:VTIMEZONE\nTZID:{ten}\nBEGIN:STANDARD\nDTSTART:16011101T020000\nTZOFFSETTO:-0500\nEND:STANDARD\n{he}END:VTIMEZONE")
        };
        let he = "BEGIN:DAYLIGHT\nDTSTART:16010308T020000\nTZOFFSETTO:-0400\nEND:DAYLIGHT\n";
        let sk = "BEGIN:VEVENT\nDTSTART;TZID=\"(UTC-05:00) Eastern; Time\":20260706T090000\nEND:VEVENT";
        let l = lich(&format!("{}\n{sk}", vtz("(UTC-05:00) Eastern; Time", he)));
        assert_eq!((buoi(&l, "20260701T0000", "20260801T0000"), l.mui_gio_la), (vec!["0706T1300".to_string()], 0));
        let l = lich(&format!("{}\n{sk}", vtz("(UTC-05:00) Eastern; Time", "")));
        assert_eq!(buoi(&l, "20260701T0000", "20260801T0000"), ["0706T1400"]);
        let l = su_kien("DTSTART;TZID=/noi.phat/Asia/Tokyo:20260706T090000");
        assert_eq!((buoi(&l, "20260701T0000", "20260801T0000"), l.mui_gio_la), (vec!["0706T0000".to_string()], 0));
        assert_eq!(su_kien("DTSTART;TZID=Lạ:20260706T090000").mui_gio_la, 1);
    }

    #[test]
    fn ca_ngay_hom_nay_va_su_kien_dang_dien_ra_van_con() {
        // 10 giờ sáng 06/07 giờ Việt Nam là 03:00 UTC.
        let tu = ("20260706T0300", "20260713T0300");
        assert_eq!(buoi(&su_kien("DTSTART;VALUE=DATE:20260706"), tu.0, tu.1), ["0705T1700"]);
        assert!(buoi(&su_kien("DTSTART;VALUE=DATE:20260705"), tu.0, tu.1).is_empty());
        assert_eq!(buoi(&su_kien("DTSTART:20260701T000000Z\nDURATION:P1W"), tu.0, tu.1), ["0701T0000"]);
        assert!(buoi(&su_kien("DTSTART:20260706T010000Z\nDTEND:20260706T020000Z"), tu.0, tu.1).is_empty());
        assert_eq!(buoi(&su_kien("DTSTART:20260706T030000Z"), tu.0, tu.1), ["0706T0300"]);
    }

    #[test]
    fn lap_co_ngoai_le_doi_buoi_huy_va_until_ngay_tran() {
        let l = lich(
            "BEGIN:VEVENT\nUID:x\nDTSTART;TZID=Asia/Ho_Chi_Minh:20260601T080000\nDURATION:PT1H\nRRULE:FREQ=WEEKLY;BYDAY=MO,WE;UNTIL=20260617\n\
             EXDATE;TZID=Asia/Ho_Chi_Minh:20260603T080000\nRDATE;TZID=Asia/Ho_Chi_Minh:20260605T080000\n\
             BEGIN:VALARM\nTRIGGER:-PT15M\nDURATION:PT15M\nSUMMARY:báo\nEND:VALARM\nSUMMARY:Họp\\, nhóm\n  A\nEND:VEVENT\n\
             BEGIN:VEVENT\nUID:x\nRECURRENCE-ID;TZID=Asia/Ho_Chi_Minh:20260608T080000\nDTSTART;TZID=Asia/Ho_Chi_Minh:20260609T100000\nEND:VEVENT\n\
             BEGIN:VEVENT\nUID:x\nRECURRENCE-ID;TZID=Asia/Ho_Chi_Minh:20260610T080000\nSTATUS:CANCELLED\n\
             DTSTART;TZID=Asia/Ho_Chi_Minh:20260610T080000\nEND:VEVENT",
        );
        assert_eq!(buoi(&l, "20260501T0000", "20260801T0000"), ["0601T0100", "0605T0100", "0609T0300", "0615T0100", "0617T0100"]);
        assert_eq!((l.su_kien[0].tieu_de.as_str(), l.su_kien[0].dai), ("Họp, nhóm A", TimeDelta::hours(1)));
    }

    #[test]
    fn luat_lap_kho() {
        let l = su_kien("DTSTART:20260130T010000Z\nRRULE:FREQ=MONTHLY;BYDAY=MO,TU,WE,TH,FR;BYSETPOS=-1");
        assert_eq!(buoi(&l, "20260201T0000", "20260501T0000"), ["0227T0100", "0331T0100", "0430T0100"]);
        let l = su_kien("DTSTART:20200131T010000Z\nRRULE:FREQ=MONTHLY");
        assert_eq!(buoi(&l, "20260201T0000", "20260601T0000"), ["0331T0100", "0531T0100"]);
    }

    #[test]
    fn tep_nho_khong_an_thoi_gian_va_bo_nho_theo_tich() {
        let tu = NaiveDate::from_ymd_opt(2026, 7, 1).and_then(|d| d.and_hms_opt(0, 0, 0)).expect("ngày").and_utc();
        // Mỗi luật chạy hết trần vòng lặp của thư viện mà không ra buổi nào; sự kiện đơn đứng sau vẫn phải hiện.
        let than = "BEGIN:VEVENT\nDTSTART:20260101T000000Z\nRRULE:FREQ=YEARLY;BYMONTH=2;BYMONTHDAY=30\nEND:VEVENT\n".repeat(2000)
            + "BEGIN:VEVENT\nDTSTART:20260702T000000Z\nEND:VEVENT";
        let l = lich(&than);
        let dau = Instant::now();
        let kq = liet_ke(l.su_kien.iter(), tu, tu + TimeDelta::days(31));
        assert!(dau.elapsed() < Duration::from_secs(10), "{:?}", dau.elapsed());
        assert!(kq.bi_cat && kq.buoi.len() == 1);

        // 5.000 bản gốc và 5.000 ngoại lệ cùng UID: danh sách ngoại lệ chỉ có một bản.
        let goc = "BEGIN:VEVENT\nUID:x\nDTSTART:20260702T000000Z\nEND:VEVENT\n".repeat(5000);
        let rieng = "BEGIN:VEVENT\nUID:x\nRECURRENCE-ID:20260702T000000Z\nSTATUS:CANCELLED\nDTSTART:20260702T000000Z\nEND:VEVENT\n".repeat(5000);
        let l = lich(&(goc + &rieng));
        let doi = l.su_kien[0].doi.as_ref().expect("ngoại lệ");
        assert_eq!((l.su_kien.len(), doi.len(), Arc::strong_count(doi)), (5000, 5000, 5000));
        assert!(l.su_kien.iter().all(|s| s.bo.is_empty()));
    }

    #[test]
    fn tep_ac_y_khong_treo() {
        let mut than = String::new();
        for luat in [
            "FREQ=SECONDLY", "FREQ=YEARLY;BYMONTH=2;BYMONTHDAY=30", "FREQ=DAILY;INTERVAL=0", "FREQ=DAILY;INTERVAL=99999999999", "FREQ=LẠ",
            "FREQ=DAILY;BYDAY=é", "FREQ=DAILY;UNTIL=hỏng", "", "FREQ=WEEKLY;BYDAY=-99MO", "FREQ=DAILY;COUNT=0", "FREQ=YEARLY;INTERVAL=65535",
            "FREQ=MINUTELY;BYMONTH=2;BYMONTHDAY=30",
        ] {
            than += &format!("BEGIN:VEVENT\nDTSTART:19000101T000000Z\nRRULE:{luat}\nEND:VEVENT\n").repeat(20);
        }
        than += "BEGIN:VEVENT\nDTSTART:99999999T999999Z\nEND:VEVENT\nBEGIN:VEVENT\nDTSTART:20260706T000000Z\nDURATION:P99999999999W\nEND:VEVENT\nEND:X\nEND\n:\n;\n\"";
        let l = lich(&than);
        let dau = Instant::now();
        let tu = NaiveDate::from_ymd_opt(2026, 7, 1).and_then(|d| d.and_hms_opt(0, 0, 0)).expect("ngày").and_utc();
        let kq = liet_ke(l.su_kien.iter(), tu, tu + TimeDelta::days(31));
        assert!(dau.elapsed() < Duration::from_secs(8), "{:?}", dau.elapsed());
        assert!(kq.bi_cat && kq.luat_hong > 0);
        assert!(doc("<html>", NHA).is_err() && doc("", NHA).is_err() && doc("é", NHA).is_err());
    }
}
