//! Nhắc hẹn. AI chỉ đưa giờ, nội dung và cách lặp; code tính giờ theo giờ nhà, giữ đích là đúng người và đúng nơi đã nhắn tin tạo
//! nhắc, và đến giờ gửi nguyên nội dung đã lưu, không hỏi lại AI — chữ cài từ trước không được thành việc làm lúc không ai xem.

use std::collections::HashSet;
use std::sync::atomic::Ordering;

use chrono::{Datelike, Duration as Khoang, NaiveDate, NaiveDateTime, TimeZone};
use futures_util::stream::{FuturesUnordered, StreamExt};
use serde_json::{Map, Value};

use super::giao_thuc::ta_trang_thai;
use super::kho::{CHUA_GUI, Giao, Hen, KHONG_CHAC, Kho, Tin};
use super::doc_lai::DocLai;
use super::{Kq, ModuleDuoc, NHA, TroLy, ViecRo, ket_qua_ngoai, loi_ngoai};
use crate::module_rust::cong_nha::CongNha;
use crate::module_rust::sach;
use crate::quan_tri::gui_ra::LoiGui;
use crate::rieng_tu::che::an_bi_mat;
use crate::thoi_gian::unix_now_secs;

/// Module của người hỏi trên web: nhắc về bảng `nhac_web`.
pub(super) const WEB: &str = "web";
/// Đặt sớm nhất ngần này giây sau bây giờ, xa nhất ngần này ngày.
const SOM_NHAT: i64 = 60;
const XA_NHAT_NGAY: i64 = 3660;
/// Tới hạn mà trễ quá ngần này (máy tắt, mất kết nối) thì bỏ lần đó; trễ quá mức nhỏ thì báo trễ bao lâu. Việc hẹn giờ (bật bình
/// nóng lạnh 6:00…) trễ lâu thì làm cũng vô ích hoặc có hại: ngưỡng riêng, ngắn hơn, và bỏ thì báo người đặt.
const TRE_BO: i64 = 6 * 3600;
const TRE_BO_VIEC: i64 = 15 * 60;
const TRE_BAO: i64 = 300;
/// Chắc chắn chưa gửi được thì thử lại sau ngần này giây, lần cuối lặp lại tới hạn (`TRE_BO`). Một tin gộp nhiều nhất ngần này nhắc.
const LUI_GUI: [i64; 5] = [60, 120, 300, 600, 1800];
const GOP_NHIEU: usize = 10;
/// Trần độ dài một tin gộp, tính bằng đơn vị UTF-16: Zalo cá nhân chỉ nhận 4000, quá là phần sau bị cắt.
const TRAN_TIN_UTF16: usize = 4000;
/// Tin không chắc đã tới còn hiện trong danh sách nhắc ngần này giây.
pub(super) const GIU_GIAO: i64 = 3 * 86_400;
/// Mốc nhắc trước: xa nhất ngần này phút (một tuần), nhiều nhất ngần này mốc, và mốc dùng khi thiết lập để trống.
const TRUOC_XA: i64 = 10_080;
const TRUOC_NHIEU: usize = 6;
pub(super) const TRUOC_MAC_DINH: &str = "60,30,15,0";
/// Máy tắt lâu hơn ngần này thì khỏi dò từng lần lặp đã qua: chu kỳ dài nhất là một tháng nên trong đoạn này luôn có một lần.
const LUI_DO: i64 = 40 * 86_400;
const NOI_DUNG_DAI: usize = 300;
/// Khuôn đóng của thứ trong tuần; vị trí + 1 là số thứ ISO (thứ Hai = 1).
#[path = "ngay_le.rs"]
mod ngay_le;
#[path = "tinh_gio.rs"]
pub(super) mod tinh_gio;

const THU: [&str; 7] = ["T2", "T3", "T4", "T5", "T6", "T7", "CN"];
const MAU_LAP: &str = "\"lap\" phải là \"ngay\", danh sách thứ như [\"T2\",\"T6\",\"CN\"], hoặc {\"ngay_thang\": 1–31}; bỏ trống là một lần";

/// Cách lặp. Chu kỳ ngắn nhất là một ngày.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Lap {
    Mot,
    Ngay,
    Tuan(Vec<u32>),
    Thang(u32),
    /// Như `Ngay`/`Tuan` nhưng lần rơi vào ngày lễ bị bỏ hẳn.
    NgayLe,
    TuanLe(Vec<u32>),
    /// Ngày âm hằng tháng; tháng thiếu ngày đó thì lấy ngày cuối tháng, tháng nhuận không tính thêm.
    ThangAm(u32),
    /// Ngày/tháng dương hằng năm; thiếu ngày đó thì lấy ngày cuối tháng (29/02 thành 28/02 ở năm thường).
    Nam(u32, u32),
    /// Ngày/tháng âm hằng năm, cùng luật ngày cuối tháng và tháng nhuận như `ThangAm`.
    NamAm(u32, u32),
}

impl Lap {
    fn bo_qua_le(&self) -> bool {
        matches!(self, Lap::NgayLe | Lap::TuanLe(_))
    }
}

pub(super) fn doc_lap(v: Option<&Value>) -> Result<Lap, String> {
    match v {
        None | Some(Value::Null) => Ok(Lap::Mot),
        Some(Value::String(s)) if s.trim().is_empty() => Ok(Lap::Mot),
        Some(Value::String(s)) if s.trim() == "ngay" => Ok(Lap::Ngay),
        Some(Value::Array(a)) if !a.is_empty() => {
            let mut thu = a
                .iter()
                .map(|t| t.as_str().and_then(|t| THU.iter().position(|x| x.eq_ignore_ascii_case(t.trim()))).map(|i| i as u32 + 1))
                .collect::<Option<Vec<u32>>>()
                .ok_or(MAU_LAP)?;
            thu.sort_unstable();
            thu.dedup();
            Ok(Lap::Tuan(thu))
        }
        Some(Value::Object(o)) => match o.get("ngay_thang").and_then(Value::as_u64) {
            Some(n @ 1..=31) => Ok(Lap::Thang(n as u32)),
            _ => Err(MAU_LAP.into()),
        },
        _ => Err(MAU_LAP.into()),
    }
}

/// Dạng lưu trong kho giữ nguyên mã cũ, thêm hậu tố `:le` khi bỏ qua ngày lễ: kho cũ vẫn đọc như cũ.
pub(super) fn ma(lap: &Lap) -> String {
    match lap {
        Lap::Mot => String::new(),
        Lap::Ngay => "ngay".into(),
        Lap::NgayLe => "ngay:le".into(),
        Lap::Tuan(t) => format!("tuan:{}", t.iter().map(u32::to_string).collect::<Vec<_>>().join(",")),
        Lap::TuanLe(t) => format!("tuan:{}:le", t.iter().map(u32::to_string).collect::<Vec<_>>().join(",")),
        Lap::Thang(n) => format!("thang:{n}"),
        Lap::ThangAm(n) => format!("thangam:{n}"),
        Lap::Nam(ngay, thang) => format!("nam:{ngay}-{thang}"),
        Lap::NamAm(ngay, thang) => format!("namam:{ngay}-{thang}"),
    }
}

pub(super) fn tu_ma(s: &str) -> Lap {
    let (s, le) = match s.strip_suffix(":le") {
        Some(goc) => (goc, true),
        None => (s, false),
    };
    // Cặp ngày-tháng của lặp năm, ngày không quá `tran`, tháng 1–12.
    let cap = |s: &str, tran: u32| -> Option<(u32, u32)> {
        let (ngay, thang) = s.split_once('-')?;
        let (ngay, thang) = (ngay.parse().ok()?, thang.parse().ok()?);
        ((1..=tran).contains(&ngay) && (1..=12).contains(&thang)).then_some((ngay, thang))
    };
    match s.split_once(':') {
        _ if s == "ngay" => if le { Lap::NgayLe } else { Lap::Ngay },
        Some(("tuan", t)) => {
            let thu: Vec<u32> = t.split(',').filter_map(|x| x.parse().ok()).filter(|x| (1..=7).contains(x)).collect();
            if le { Lap::TuanLe(thu) } else { Lap::Tuan(thu) }
        }
        Some(("thang", n)) => n.parse().ok().filter(|n| (1..=31).contains(n)).map_or(Lap::Mot, Lap::Thang),
        Some(("thangam", n)) => n.parse().ok().filter(|n| (1..=30).contains(n)).map_or(Lap::Mot, Lap::ThangAm),
        Some(("nam", s)) => cap(s, 31).map_or(Lap::Mot, |(ngay, thang)| Lap::Nam(ngay, thang)),
        Some(("namam", s)) => cap(s, 30).map_or(Lap::Mot, |(ngay, thang)| Lap::NamAm(ngay, thang)),
        _ => Lap::Mot,
    }
}

pub(super) fn ta_lap(lap: &Lap) -> String {
    let goc = match lap {
        Lap::Mot => "một lần".into(),
        Lap::Ngay | Lap::NgayLe => "mỗi ngày".into(),
        Lap::Tuan(t) | Lap::TuanLe(t) => format!("{} hằng tuần", t.iter().filter_map(|x| THU.get(*x as usize - 1)).copied().collect::<Vec<_>>().join(", ")),
        Lap::Thang(n) => format!("ngày {n} hằng tháng"),
        Lap::ThangAm(n) => format!("ngày {n} âm hằng tháng"),
        Lap::Nam(ngay, thang) => format!("ngày {ngay}/{thang} hằng năm"),
        Lap::NamAm(ngay, thang) => format!("ngày {ngay}/{thang} âm hằng năm"),
    };
    if lap.bo_qua_le() { format!("{goc}, bỏ qua ngày lễ ({})", ngay_le::MO_TA) } else { goc }
}

pub(super) fn ta_gio(t: i64) -> String {
    NHA.timestamp_opt(t, 0).single().map_or_else(|| t.to_string(), |d| d.format("%H:%M %d/%m/%Y").to_string())
}

fn ngay_cuoi_thang(d: NaiveDate) -> u32 {
    let (n, t) = if d.month() == 12 { (d.year() + 1, 1) } else { (d.year(), d.month() + 1) };
    NaiveDate::from_ymd_opt(n, t, 1).and_then(|x| x.pred_opt()).map_or(28, |x| x.day())
}

fn khop(lap: &Lap, d: NaiveDate) -> bool {
    if lap.bo_qua_le() && ngay_le::la_ngay_le(d) {
        return false;
    }
    // Ngày âm của một ngày dương; tháng âm thiếu ngày 30 thì ngày 29 cuối tháng tính là lần của ngày 30.
    let am_cua = |d: NaiveDate| {
        crate::module_rust::tra_cuu::am_lich::duong_sang_am(i64::from(d.day()), i64::from(d.month()), i64::from(d.year()))
    };
    let khop_ngay_am = |d: NaiveDate, n: u32| {
        let (na, _, _, nhuan) = am_cua(d);
        !nhuan && (na == i64::from(n) || (n == 30 && na == 29 && am_cua(d + Khoang::days(1)).0 == 1))
    };
    match lap {
        Lap::Mot | Lap::Ngay | Lap::NgayLe => true,
        Lap::Tuan(t) | Lap::TuanLe(t) => t.contains(&d.weekday().number_from_monday()),
        Lap::Thang(n) => d.day() == (*n).min(ngay_cuoi_thang(d)),
        Lap::ThangAm(n) => khop_ngay_am(d, *n),
        Lap::Nam(ngay, thang) => d.month() == *thang && d.day() == (*ngay).min(ngay_cuoi_thang(d)),
        Lap::NamAm(ngay, thang) => am_cua(d).1 == i64::from(*thang) && khop_ngay_am(d, *ngay),
    }
}

/// Lần kế tiếp sau cả `moc` (lần vừa tới) lẫn `sau`, cùng giờ phút với `moc` theo giờ nhà. `None`: nhắc một lần.
pub(super) fn ke_tiep(lap: &Lap, moc: i64, sau: i64) -> Option<i64> {
    if *lap == Lap::Mot {
        return None;
    }
    let goc = NHA.timestamp_opt(moc, 0).single()?.naive_local();
    // Dò từ ngày muộn hơn trong hai mốc: máy tắt bao lâu thì lần kế vẫn nằm trong vài chục ngày sau đó, lịch không bị coi là hết.
    let tu = goc.date().max(NHA.timestamp_opt(sau, 0).single()?.date_naive());
    // Lặp năm phải dò đủ hơn một năm âm nhuận; lặp khác chu kỳ dài nhất một tháng nên 62 ngày là đủ.
    let tam_do = if matches!(lap, Lap::Nam(..) | Lap::NamAm(..)) { 400 } else { 62 };
    (0..=tam_do).find_map(|i| {
        let ngay = tu + Khoang::days(i);
        let t = NHA.from_local_datetime(&ngay.and_time(goc.time())).single()?.timestamp();
        (t > moc.max(sau) && khop(lap, ngay)).then_some(t)
    })
}

/// Đọc một nhắc AI đưa: (lúc tới lần đầu, cách lặp, nội dung). Trường nào khác (nơi gửi, người nhận…) đều bỏ qua: đích không lấy từ
/// chữ của AI.
pub(super) fn doc_hen(o: &Map<String, Value>, bay_gio: i64) -> Result<(i64, Lap, String), String> {
    let noi_dung = o.get("noi_dung").and_then(Value::as_str).map(|s| sach(&an_bi_mat(s).replace(['\n', '\r'], " "), NOI_DUNG_DAI)).unwrap_or_default();
    if noi_dung.trim().is_empty() {
        return Err("thiếu \"noi_dung\"".into());
    }
    // Nhắc mới do máy tính mốc (`_luc_tinh`/`_lap_ma` do mã trong nhà ghi, AI không ghi được vì khối của AI bị thay hẳn):
    // bỏ qua giờ và lặp AI tự điền, giữ nguyên mọi kiểm còn lại ở dưới.
    let lap = match o.get("_lap_ma") {
        Some(Value::String(s)) => tu_ma(s),
        _ => doc_lap(o.get("lap"))?,
    };
    // Có mặt trường này là đặt tuỳ chọn: sai loại lặp thì báo lỗi kể cả khi false, và null không phải bool.
    let lap = match o.get("bo_qua_le") {
        None => lap,
        Some(Value::Bool(bat)) => match (lap, bat) {
            (Lap::Ngay, true) => Lap::NgayLe,
            (Lap::Tuan(t), true) => Lap::TuanLe(t),
            (lap @ (Lap::Ngay | Lap::Tuan(_)), false) => lap,
            _ => return Err("\"bo_qua_le\" chỉ dùng cho nhắc lặp hằng ngày hoặc theo thứ".into()),
        },
        _ => return Err("\"bo_qua_le\" phải là true hoặc false".into()),
    };
    let luc = if let Some(luc) = o.get("_luc_tinh").and_then(Value::as_i64) {
        luc
    } else if let Some(p) = o.get("sau_phut").and_then(|v| v.as_i64().or_else(|| v.as_str()?.trim().parse().ok())) {
        if p <= 0 {
            return Err(format!("mốc {} đã qua hoặc quá gần; bây giờ là {}", ta_gio(bay_gio), ta_gio(bay_gio)));
        }
        p.checked_mul(60)
            .filter(|giay| *giay <= XA_NHAT_NGAY * 86_400)
            .and_then(|giay| bay_gio.checked_add(giay))
            .ok_or_else(|| format!("mốc quá xa, chỉ đặt trong vòng {XA_NHAT_NGAY} ngày"))?
    } else {
        let chu = o.get("luc").and_then(Value::as_str).map(str::trim).unwrap_or("");
        let ngay_gio = ["%Y-%m-%d %H:%M", "%Y-%m-%dT%H:%M", "%Y-%m-%d %H:%M:%S", "%Y-%m-%dT%H:%M:%S"]
            .iter()
            .find_map(|m| NaiveDateTime::parse_from_str(chu, m).ok())
            .ok_or("\"luc\" phải dạng \"YYYY-MM-DD HH:MM\" theo giờ nhà, hoặc dùng \"sau_phut\"")?;
        NHA.from_local_datetime(&ngay_gio).single().ok_or("giờ không có thật")?.timestamp()
    };
    // Lặp theo thứ hay theo ngày trong tháng mà mốc đầu không khớp thì lấy lần khớp đầu tiên sau mốc.
    let dau = match NHA.timestamp_opt(luc, 0).single() {
        Some(d) if khop(&lap, d.date_naive()) => luc,
        _ => ke_tiep(&lap, luc, luc).ok_or("không tính được lần nhắc đầu")?,
    };
    if dau < bay_gio + SOM_NHAT {
        return Err(format!("mốc {} đã qua hoặc quá gần; bây giờ là {}", ta_gio(dau), ta_gio(bay_gio)));
    }
    if dau > bay_gio + XA_NHAT_NGAY * 86_400 {
        return Err(format!("mốc quá xa, chỉ đặt trong vòng {XA_NHAT_NGAY} ngày"));
    }
    Ok((dau, lap, noi_dung))
}

/// Đọc các mốc nhắc trước (phút; 0 là đúng giờ) từ thiết lập, từ khối của AI hay từ kho. Xa đứng trước, bỏ trùng. Sai khuôn là lỗi,
/// không âm thầm dùng mặc định.
/// Mốc nhắc trước AI có nói; null, chữ trống, danh sách trống đều là không nói.
pub(super) fn co_truoc(o: &Map<String, Value>) -> Option<&Value> {
    o.get("nhac_truoc").filter(|v| match v {
        Value::Null => false,
        Value::String(s) => !s.trim().is_empty(),
        Value::Array(a) => !a.is_empty(),
        _ => true,
    })
}

pub(super) fn doc_truoc(v: &Value) -> Result<Vec<i64>, String> {
    let sai = || format!("mốc nhắc trước phải là số phút nguyên từ 0 (đúng giờ) tới {TRUOC_XA}, nhiều nhất {TRUOC_NHIEU} mốc, ví dụ {TRUOC_MAC_DINH}");
    let trong = |n: &i64| (0..=TRUOC_XA).contains(n);
    let chu = |s: &str| s.trim().parse::<i64>().ok().filter(trong);
    let mot = |v: &Value| v.as_i64().filter(trong).or_else(|| chu(v.as_str()?));
    let ds: Option<Vec<i64>> = match v {
        Value::Array(a) => a.iter().map(mot).collect(),
        Value::String(s) => s.split(',').map(chu).collect(),
        v => mot(v).map(|n| vec![n]),
    };
    let mut ds = ds.filter(|d| !d.is_empty()).ok_or_else(sai)?;
    ds.sort_unstable_by(|a, b| b.cmp(a));
    ds.dedup();
    if ds.len() > TRUOC_NHIEU { Err(sai()) } else { Ok(ds) }
}

/// Dạng lưu của các mốc.
pub(super) fn ma_truoc(truoc: &[i64]) -> String {
    truoc.iter().map(i64::to_string).collect::<Vec<_>>().join(",")
}

fn tu_ma_truoc(s: &str) -> Vec<i64> {
    doc_truoc(&Value::from(s)).unwrap_or_else(|_| vec![0])
}

/// «1 ngày 2 giờ», «1 giờ 30 phút», «15 phút».
fn ta_phut(phut: i64) -> String {
    let phan = [(phut / 1440, "ngày"), (phut % 1440 / 60, "giờ"), (phut % 60, "phút")];
    phan.iter().filter(|x| x.0 > 0).map(|(n, ten)| format!("{n} {ten}")).collect::<Vec<_>>().join(" ")
}

/// «nhắc trước 1 giờ, 30 phút và đúng giờ»: các mốc sẽ thật sự nhắc. Nhắc một lần thì mốc đã qua lúc này không còn kể.
fn ta_truoc(h: &Hen, bay_gio: i64) -> String {
    let con = |m: &&i64| !h.lap.is_empty() || h.gio_hen() - **m * 60 > bay_gio;
    let truoc = tu_ma_truoc(&h.truoc);
    let xa: Vec<String> = truoc.iter().filter(con).filter(|m| **m > 0).map(|m| ta_phut(*m)).collect();
    match (xa.is_empty(), truoc.contains(&0)) {
        (true, _) => "nhắc đúng giờ".into(),
        (false, true) => format!("nhắc trước {} và đúng giờ", xa.join(", ")),
        (false, false) => format!("nhắc trước {}", xa.join(", ")),
    }
}

/// Kết quả xét một nhắc: lần hẹn vừa qua gần nhất và mọi lần sắp tới cần báo, rồi (lúc nhắc, giờ hẹn) kế tiếp.
#[derive(Debug, Default, PartialEq)]
struct Xet {
    qua: Option<i64>,
    sap: Vec<i64>,
    ke: Option<(i64, i64)>,
}

/// Xét các mốc rơi vào khoảng `tu..=bay_gio`. Các lần lặp gối lên nhau được (nhắc trước hai ngày cho việc hằng ngày), nên mỗi lần hẹn
/// tính mốc của riêng nó: hai lần tương lai cùng tới mốc thì cả hai đều báo, mỗi lần một tin. Máy tắt qua nhiều mốc thì các lần đã qua
/// chỉ còn lần gần nhất: báo theo tình trạng lúc này, không dồn, và một lần hẹn không bao giờ có hai tin trong một lượt quét. `gio` là
/// lần hẹn sớm nhất có thể còn mốc; lần kế luôn mang giờ của lần hẹn sớm nhất còn ở phía trước.
fn xet_moc(lap: &Lap, gio: i64, truoc: &[i64], tu: i64, bay_gio: i64) -> Xet {
    let xa = truoc.iter().max().copied().unwrap_or(0) * 60;
    let (mut x, mut dau) = (Xet::default(), None);
    // Lặp năm chu kỳ hơn một năm âm nhuận nên đoạn lùi dò cũng dài tương ứng, lặp khác giữ `LUI_DO`.
    let lui = if matches!(lap, Lap::Nam(..) | Lap::NamAm(..)) { 400 * 86_400 } else { LUI_DO };
    let mut lan = if *lap != Lap::Mot && bay_gio - gio > lui { ke_tiep(lap, gio, bay_gio - lui) } else { Some(gio) };
    while let Some(g) = lan {
        if x.ke.is_some_and(|(t, _)| g - xa > t) {
            break;
        }
        // Lần rơi vào ngày lễ bị bỏ hẳn, kể cả các mốc nhắc trước của lần đó.
        if lap.bo_qua_le() && NHA.timestamp_opt(g, 0).single().is_some_and(|d| ngay_le::la_ngay_le(d.date_naive())) {
            lan = ke_tiep(lap, g, g);
            continue;
        }
        // Nhắc một lần mà mọi mốc đã qua lúc đặt thì `tu` là chính giờ hẹn: chờ đúng giờ dù không có mốc 0. Lịch lặp không có
        // chuyển đổi ấy, giờ hẹn của lần này chỉ là mốc nhắc trước của lần sau khi nó khớp một mốc.
        if (*lap == Lap::Mot && g == tu) || truoc.iter().any(|m| (tu..=bay_gio).contains(&(g - m * 60))) {
            if g <= bay_gio {
                x.qua = Some(g);
            } else {
                x.sap.push(g);
            }
        }
        if g > bay_gio {
            let dau = *dau.get_or_insert(g);
            if let Some(t) = truoc.iter().map(|m| g - m * 60).filter(|t| *t > bay_gio).min()
                && x.ke.is_none_or(|(k, _)| t < k)
            {
                x.ke = Some((t, dau));
            }
        }
        lan = ke_tiep(lap, g, g);
    }
    x
}

/// Lần nhắc đầu khi đặt hay khi đổi mốc: (lúc nhắc, giờ hẹn, mọi mốc đã qua nên chuyển sang nhắc đúng giờ). Chuyển sang nhắc đúng giờ
/// chỉ áp cho nhắc một lần; lịch lặp mà mọi mốc của lần gần nhất đã qua thì lấy mốc sớm nhất còn ở phía trước của bất kỳ lần nào.
/// `None`: nhắc một lần mà giờ hẹn đã qua.
pub(super) fn moc_dau(lap: &Lap, gio: i64, truoc: &[i64], bay_gio: i64) -> Option<(i64, i64, bool)> {
    let g = if gio > bay_gio { gio } else { ke_tiep(lap, gio, bay_gio)? };
    if *lap == Lap::Mot && truoc.iter().all(|m| g - m * 60 <= bay_gio) {
        return Some((g, g, true));
    }
    xet_moc(lap, g, truoc, i64::MAX, bay_gio).ke.map(|(t, g)| (t, g, false))
}

/// Nhắc AI gửi có cùng giờ trong ngày với mốc máy tính không.
pub(super) fn cung_gio(o: &Map<String, Value>, luc: i64, bay_gio: i64) -> bool {
    let mut o = o.clone();
    o.insert("noi_dung".into(), Value::from("x"));
    // AI viết giờ tới phút, máy tính tới giây.
    doc_hen(&o, bay_gio).is_ok_and(|(l, ..)| (l - luc + 90).rem_euclid(86400) <= 180)
}

/// Dòng hệ thống báo cho người dùng — viết từ giờ code đã tính, để AI hiểu sai giờ thì người dùng thấy ngay.
pub(super) fn dong_hen(dau: &str, h: &Hen, qua_het: bool, bay_gio: i64, am: bool) -> String {
    let khi = format!("{dau} ({}{}) lúc {}, {}", super::giao_thuc::MA_HEN, h.id, tinh_gio::ta_moc(h.gio_hen(), am), ta_lap(&tu_ma(&h.lap)));
    if !h.hoi.is_empty() {
        return format!("⏰ {khi}, tới giờ tự tra: {}", h.hoi);
    }
    if !h.viec.is_empty() {
        return format!("⏰ {khi}, tới giờ tự làm: {}", h.noi_dung);
    }
    let moc = if qua_het { super::noi("Các mốc nhắc trước đã qua rồi nên {em} nhắc đúng giờ") } else { sach(&hoa_dau(&ta_truoc(h, bay_gio)), 200) };
    format!("⏰ {khi}: {}\n↳ {moc}", h.noi_dung)
}

pub(super) fn hoa_dau(s: &str) -> String {
    let mut k = s.chars();
    k.next().map_or_else(String::new, |c| c.to_uppercase().collect::<String>() + k.as_str())
}

/// Dòng phụ của một nhắc trong danh sách.
pub(super) fn dong_phu(h: &Hen, bay_gio: i64) -> String {
    let lam = if !h.hoi.is_empty() {
        "tới giờ tự tra".into()
    } else if h.viec.is_empty() {
        ta_truoc(h, bay_gio)
    } else {
        "tới giờ tự làm".into()
    };
    format!("{}, {}, {lam}", ta_gio(h.gio_hen()), ta_lap(&tu_ma(&h.lap)))
}

/// Các tin phải giao cho một nhắc tới lúc. Rỗng khi lần đã qua trễ tới mức vô ích và nhắc còn lần sau.
fn tin_nhac(h: &Hen, x: &Xet, bay_gio: i64) -> Vec<Tin> {
    let mut ra = Vec::new();
    // Nhắc một lần mà lỡ hẳn thì không còn lần nào nữa: phải nói ra, không bỏ trong im lặng.
    if x.qua.is_some_and(|g| bay_gio - g > TRE_BO && !h.lap.is_empty()) {
        tracing::warn!("tro-ly: bỏ một lần nhắc vì quá trễ");
    } else {
        ra.extend(x.qua);
    }
    ra.extend(x.sap.iter().copied());
    ra.into_iter().map(|gio| Tin { chu: h.noi_dung.clone(), gio, han: gio.max(bay_gio) + TRE_BO, lam: false }).collect()
}

/// Câu của một tin, dựng ngay lúc gửi: gửi lại muộn hơn thì vẫn nói đúng còn bao lâu hay đã trễ bao lâu.
fn cau_giao(g: &Giao, bay_gio: i64) -> String {
    let (gio, chu, tre) = (g.gio, &g.chu, bay_gio - g.gio);
    if gio == 0 {
        return chu.clone();
    }
    if tre < 0 {
        let ngay = |t: i64| NHA.timestamp_opt(t, 0).single().map(|d| d.date_naive());
        let khi = NHA.timestamp_opt(gio, 0).single().map(|d| d.format(if ngay(gio) == ngay(bay_gio) { "%H:%M" } else { "%H:%M %d/%m" }).to_string()).unwrap_or_default();
        // Làm tròn lên: vòng nền trễ vài giây vẫn là «còn 30 phút».
        return format!("⏰ Còn {}: {chu} ({khi})", ta_phut((59 - tre) / 60));
    }
    if tre > TRE_BO && g.mot {
        return super::noi("⏰ {Em} lỡ một nhắc hẹn lúc ") + &ta_gio(gio) + " vì lúc đó không chạy: " + chu;
    }
    format!("⏰ Đến giờ: {chu}{}", if tre > TRE_BAO { format!(" (trễ {})", ta_phut(tre / 60)) } else { String::new() })
}

/// Dòng cho danh sách nhắc: tin chưa giao trọn.
pub(super) fn dong_giao(g: &Giao) -> String {
    let dau = match g.tt.as_str() {
        KHONG_CHAC => "⚠️ Không chắc đã tới",
        CHUA_GUI => "⚠️ Chưa gửi được",
        _ => "⏳ Đang chờ gửi lại",
    };
    let chu = sach(&g.chu.replace(['\n', '\r'], " "), 160);
    if g.gio == 0 { format!("{dau}: {chu}") } else { format!("{dau}: {chu} ({})", ta_gio(g.gio)) }
}

/// Nhận các nhắc tới hạn. Tin phải báo vào thẳng sổ giao; trả về các VIỆC phải làm: (nhắc, mã tin kết quả, ghi chú trễ). Lần kế đã ghi
/// (hoặc dòng đã xoá) cùng lúc với tin: hỏng giữa chừng thì không mất tin, và việc không bao giờ làm hai lần. `con_quyen`:
/// `Some(false)` (bị gỡ khỏi sổ, vai không còn khớp) thì xoá nhắc; `None` (chưa đọc được sổ) thì để nguyên, phút sau xét lại — một lần
/// đọc lỗi không được xoá mất nhắc lặp.
///
/// `ban`: các đích đang bận. Nhắc của đích bận nằm yên trong kho, rảnh mới nhận, nên độ trễ luôn tính đúng lúc bắt đầu làm. Mỗi thiết
/// bị một lần một việc, đúng thứ tự.
pub(super) fn den_han(kho: &Kho, bay_gio: i64, ban: &mut HashSet<String>, con_quyen: impl Fn(&Hen) -> Option<bool>) -> Vec<(Hen, i64, String)> {
    let mut ra = Vec::new();
    for h in kho.hen_den(bay_gio).unwrap_or_default() {
        if ban.contains(&dich(&h)) {
            continue;
        }
        match con_quyen(&h) {
            None => continue,
            Some(false) => {
                let _ = kho.doi_hen(&h, None);
                continue;
            }
            Some(true) => {}
        }
        let x = xet_moc(&tu_ma(&h.lap), h.gio_hen(), &tu_ma_truoc(&h.truoc), h.luc_toi, bay_gio);
        let mut lam = None;
        let tin = if h.viec.is_empty() && h.hoi.is_empty() {
            tin_nhac(&h, &x, bay_gio)
        } else {
            let tre = bay_gio - x.qua.unwrap_or(h.luc_toi);
            let chu = if tre > TRE_BO_VIEC {
                format!("⏰ Bỏ việc hẹn «{}» vì đã trễ {}, không làm nữa.", h.noi_dung, ta_phut(tre / 60))
            } else {
                lam = Some(if tre > TRE_BAO { format!(" (trễ {})", ta_phut(tre / 60)) } else { String::new() });
                format!("Việc hẹn «{}» bị ngắt giữa chừng, không chắc đã làm", h.noi_dung)
            };
            vec![Tin { chu, gio: 0, han: bay_gio + TRE_BO, lam: lam.is_some() }]
        };
        match kho.nhan_hen(&h, x.ke, &tin, bay_gio) {
            Ok(Some(id)) => {
                if let Some(tre) = lam {
                    ban.insert(dich(&h));
                    ra.push((h, id, tre));
                }
            }
            Ok(None) => {}
            Err(e) => tracing::warn!(loi = %e, "tro-ly: chưa nhận được nhắc tới hạn, để phút sau"),
        }
    }
    ra
}

/// Các lượt gửi tới lúc này, đã giữ trong sổ và ghi người nhận vào `ban`. Mỗi người một lượt; nhắc của cùng người gộp một tin (kênh có
/// hạn mức tính theo tin). Tin kết quả việc hẹn đi riêng: có thể mang chữ của bên thứ ba, không được đứng lẫn với nhắc của mình.
fn luot_giao(kho: &Kho, bay_gio: i64, ban: &mut HashSet<String>, con_quyen: impl Fn(&Giao) -> Option<bool>) -> Vec<Vec<Giao>> {
    let mut ra: Vec<Vec<Giao>> = Vec::new();
    for g in kho.can_giao(bay_gio).unwrap_or_default() {
        if ban.contains(&g.nguoi) {
            continue;
        }
        match con_quyen(&g) {
            None => continue,
            Some(false) => {
                let _ = kho.xong_giao(g.id);
                continue;
            }
            Some(true) => {}
        }
        // Trần tổng độ dài tính bằng UTF-16 trên cả câu sẽ gửi, chừa thêm chỗ cho chữ code thêm quanh mỗi nhắc khi gửi lại muộn;
        // nhắc không vừa để lượt sau, không để kênh cắt mất phần sau.
        let dai = |x: &Giao| cau_giao(x, bay_gio).encode_utf16().count() + 64;
        match ra.iter_mut().find(|n| n[0].nguoi == g.nguoi) {
            Some(n)
                if n.len() < GOP_NHIEU
                    && n[0].noi_gui == g.noi_gui
                    && n[0].gio > 0
                    && g.gio > 0
                    && n.iter().map(dai).sum::<usize>() + dai(&g) < TRAN_TIN_UTF16 =>
            {
                n.push(g)
            }
            Some(_) => {}
            None => ra.push(vec![g]),
        }
    }
    // Không ghi được sổ thì không gửi: thà chậm một nhịp còn hơn gửi hai lần.
    ra.retain(|n| kho.giu_giao(&n.iter().map(|g| g.id).collect::<Vec<_>>(), bay_gio).unwrap_or(false));
    ban.extend(ra.iter().map(|n| n[0].nguoi.clone()));
    ra
}

fn cau_luot(luot: &[Giao], bay_gio: i64) -> String {
    luot.iter().map(|g| cau_giao(g, bay_gio)).collect::<Vec<_>>().join("\n")
}

/// Ghi kết quả một lượt gửi. Chỉ gửi lại khi chắc chắn tin chưa đi, giãn dần tới hạn; không chắc thì để người đặt thấy trong danh sách.
fn ghi_giao(kho: &Kho, luot: &[Giao], kq: &Result<(), LoiGui>, bay_gio: i64) {
    for g in luot {
        let toi = bay_gio + LUI_GUI[usize::try_from(g.lan).unwrap_or(0).min(LUI_GUI.len() - 1)];
        let ghi = match kq {
            Ok(()) => kho.xong_giao(g.id),
            Err(e) if !e.chac_chua_gui => kho.thoi_giao(g.id, KHONG_CHAC),
            Err(_) if toi <= g.han => kho.giao_lai(g.id, toi),
            Err(_) => kho.thoi_giao(g.id, CHUA_GUI),
        };
        if let Err(e) = ghi {
            tracing::warn!(loi = %e, "tro-ly: không ghi được kết quả gửi nhắc");
        }
    }
}

/// Một việc của vòng nền.
enum Chay {
    Lam(Hen, i64, String),
    Gui(Vec<Giao>),
}

/// Đích của một nhắc: thiết bị phải làm, hoặc người nhận tin. Một đích một lần một việc.
fn dich(h: &Hen) -> String {
    doc_viec(h).map_or_else(|| h.nguoi.clone(), |v| v.0)
}

/// Đã ngừng thì chỉ chờ những việc vừa nhận, không nhận thêm việc mới.
async fn cho_viec_do<F: std::future::Future<Output = String>>(dang: &mut FuturesUnordered<F>, bao: impl Fn(usize)) {
    bao(dang.len());
    while dang.next().await.is_some() {
        bao(dang.len());
    }
}

/// Vai lúc tới giờ: người đặt trên web thì tra sổ tài khoản web, người đặt qua kênh thì tra sổ kênh.
pub(super) fn vai_hen(nha: &CongNha, module: &str, ma_nguoi: &str) -> Result<String, String> {
    if module == WEB { nha.vai_web(ma_nguoi) } else { nha.vai(module, ma_nguoi) }
}

/// Chỉ thử lại lúc chưa đọc được vai, trước khi gửi bất kỳ lệnh nào.
async fn doc_vai_lai<T, E>(han: i64, nhip: std::time::Duration, mut doc: impl FnMut() -> Result<T, E>) -> Option<T> {
    loop {
        match doc() {
            Ok(vai) => return Some(vai),
            Err(_) => tracing::warn!("tro-ly: chưa đọc được sổ kênh vào cho việc hẹn"),
        }
        let con = han - unix_now_secs();
        if con <= 0 || nhip > std::time::Duration::from_secs(con as u64) {
            return None;
        }
        tokio::time::sleep(nhip).await;
        if unix_now_secs() > han {
            return None;
        }
    }
}

impl TroLy {
    /// Vòng nền của nhắc hẹn. Đích treo (máy ngoài, module chậm) chỉ giữ việc của chính nó: cứ mỗi nhịp, và mỗi khi một đích rảnh, lại
    /// xét các đích đang rảnh, không chờ đích bận.
    pub(super) async fn vong_hen(&self, nha: &CongNha) {
        let mut nhip = tokio::time::interval(self.nhip_hen);
        nhip.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        nhip.tick().await;
        if let Err(e) = self.kho.mo_lai_giao() {
            tracing::warn!(loi = %e, "tro-ly: không xét lại được tin nhắc đang dở");
        }
        let mut ban = HashSet::new();
        let mut dang = FuturesUnordered::new();
        loop {
            tokio::select! {
                _ = nhip.tick() => {}
                Some(d) = dang.next() => { ban.remove(&d); }
            }
            // Báo «còn việc» TRƯỚC khi xem đã bị thay chưa: `ngung_nen` làm ngược lại, nên không có việc nào vừa nhận mà khung không thấy.
            self.hen_do.store(dang.len() + 1, Ordering::SeqCst);
            if self.ngung.load(Ordering::SeqCst) {
                cho_viec_do(&mut dang, |so| self.hen_do.store(so, Ordering::SeqCst)).await;
                return;
            }
            // Vai tra lại từ sổ kênh vào ngay lúc này, không dùng vai lúc tạo.
            let quyen = |module: &str, ma_nguoi: &str, nguoi: &str| {
                let vai = vai_hen(nha, module, ma_nguoi).map_err(|e| tracing::warn!(loi = %e, "tro-ly: chưa đọc được sổ kênh vào, nhắc để phút sau")).ok()?;
                Some(self.nguoi(module, ma_nguoi, &vai).is_some_and(|ng| ng.khoa == nguoi))
            };
            // Việc hẹn vẫn tới `lam_hen` khi đọc được sổ, để nơi đó dựng lại người và hồ sơ,
            // không chạy khi mất quyền và báo người đặt một câu. Lời nhắc thuần chữ vẫn theo
            // `quyen` ở trên: còn trong sổ mới gửi.
            let doc_duoc_so = |module: &str, ma_nguoi: &str| {
                vai_hen(nha, module, ma_nguoi).map_err(|e| tracing::warn!(loi = %e, "tro-ly: chưa đọc được sổ kênh vào, nhắc để phút sau")).ok().map(|_| true)
            };
            let bay_gio = unix_now_secs();
            let mut viec: Vec<Chay> = den_han(&self.kho, bay_gio, &mut ban, |h| doc_duoc_so(&h.module, &h.ma_nguoi)).into_iter().map(|(h, id, tre)| Chay::Lam(h, id, tre)).collect();
            viec.extend(luot_giao(&self.kho, bay_gio, &mut ban, |g| quyen(&g.module, &g.ma_nguoi, &g.nguoi)).into_iter().map(Chay::Gui));
            for v in viec {
                dang.push(self.chay_hen(nha, v));
            }
            self.hen_do.store(dang.len(), Ordering::SeqCst);
        }
    }

    /// Làm một việc hẹn hoặc gửi một lượt tin; trả đích vừa rảnh.
    async fn chay_hen(&self, nha: &CongNha, v: Chay) -> String {
        match v {
            Chay::Lam(h, id, tre) => {
                let chu = self.lam_hen(nha, &h).await + &tre;
                let luc = unix_now_secs();
                if let Err(e) = self.kho.giao_ket_qua(id, &chu, luc, luc + TRE_BO) {
                    tracing::warn!(loi = %e, "tro-ly: không ghi được kết quả việc hẹn");
                }
                dich(&h)
            }
            Chay::Gui(luot) => {
                let g = &luot[0];
                // Câu lúc tới giờ nói theo vai của người đặt, đọc lúc gửi: dựng hồ sơ lượt
                // từ sổ hiện tại rồi mới dựng câu; không đọc được thì giữ «em» như cũ.
                let ho_so = vai_hen(nha, &g.module, &g.ma_nguoi)
                    .ok()
                    .and_then(|vai| self.nguoi(&g.module, &g.ma_nguoi, &vai))
                    .map(|ng| self.ho_so_luot(&ng))
                    .unwrap_or_else(|| super::HoSoLuot {
                        chu_nha: false,
                        model: String::new(),
                        module: super::ModuleDuoc::Chi(std::collections::HashSet::new()),
                        tinh_cach: String::new(),
                        co_vai: false,
                        xung_ho: ("em".into(), "anh/chị".into()),
                        quyen_tab: std::collections::BTreeMap::new(),
                    });
                let chu = super::HO_SO_LUOT.scope(ho_so, async { cau_luot(&luot, unix_now_secs()) }).await;
                let kq = if g.module == WEB {
                    // Ghi được vào bảng web là đã giao; báo thêm qua kênh thông báo, hỏng cũng không gửi lại.
                    match self.kho.ghi_nhac_web(&g.nguoi, &chu, unix_now_secs()) {
                        Ok(()) => {
                            if let Err(e) = nha.bao(&self.id, &chu).await {
                                tracing::debug!(loi = %e, "tro-ly: không báo thêm được nhắc web qua kênh thông báo");
                            }
                            Ok(())
                        }
                        Err(e) => Err(LoiGui { chac_chua_gui: true, thong_diep: e }),
                    }
                } else {
                    nha.gui_nguoi(&g.module, &g.noi_gui, &g.ma_nguoi, &chu).await
                };
                if let Err(e) = &kq {
                    tracing::warn!(loi = %e.thong_diep, gui_lai = e.chac_chua_gui, "tro-ly: chưa gửi được nhắc hẹn");
                }
                ghi_giao(&self.kho, &luot, &kq, unix_now_secs());
                g.nguoi.clone()
            }
        }
    }
}

fn doc_viec(h: &Hen) -> Option<ViecRo> {
    serde_json::from_str::<(String, String, Map<String, Value>)>(&h.viec).ok()
}

impl TroLy {
    /// Hẹn tra tới giờ: một lượt trả lời bình thường với câu đã lưu, chỉ đọc, không ghi vào trí nhớ như lời người dùng.
    async fn tra_hen(&self, nha: &CongNha, h: &Hen) -> String {
        let Some(vai) = doc_vai_lai(h.gio_hen() + TRE_BO_VIEC, self.nhip_hen, || vai_hen(nha, &h.module, &h.ma_nguoi)).await else {
            return format!("⏰ Chưa tra được «{}»: không đọc được sổ kênh vào", h.hoi);
        };
        let Some(ng) = self.nguoi(&h.module, &h.ma_nguoi, &vai).filter(|ng| ng.khoa == h.nguoi) else {
            return format!("⏰ Chưa tra được «{}»: người đặt không còn quyền", h.hoi);
        };
        if ng.vai == super::Vai::ChiXem {
            return format!("⏰ Chưa tra được «{}»: người chỉ được xem không tra theo hẹn", h.hoi);
        }
        // Tới giờ dựng lại hồ sơ từ sổ lúc này, không dùng hồ sơ của lượt đặt hẹn. Mất quyền
        // trò chuyện thì không gửi kết quả tra cứu, chỉ báo một câu và ghi nhật ký.
        let ho_so = self.ho_so_luot(&ng);
        if matches!(&ho_so.module, ModuleDuoc::TheoTab(q) if !q.contains_key("tro_ly.tro_chuyen")) {
            tracing::warn!(nguoi = %h.nguoi, "tro-ly: việc hẹn tra không chạy vì quyền đã hết");
            return format!("⏰ Việc hẹn «{}» không chạy vì quyền đã hết.", h.hoi);
        }
        let (chu, ghi) = super::HO_SO_LUOT.scope(ho_so, async {
            let muc = self.cac_muc(nha, &ng).await;
            let mut ghi = serde_json::json!({});
            let mut tep = Vec::new();
            let (chu, _) = self.hoi_ai(nha, &ng, &h.hoi, muc, &mut ghi, false, None, None, &mut tep, true).await;
            (chu, ghi)
        }).await;
        let chu = chu.trim();
        if chu.is_empty() || !ghi["loi"].is_null() || ghi["loai_tin"] == "hong" {
            return format!("⏰ Chưa tra được «{}»: {}", h.hoi, if chu.is_empty() { "không có câu trả lời" } else { chu });
        }
        format!("⏰ {}\n{chu}", h.hoi)
    }

    /// Việc hẹn giờ: làm qua `lam()` như một lượt nhắn — vai dựng lại từ sổ ngay lúc này, việc nguy hiểm vẫn vào hàng duyệt.
    async fn lam_hen(&self, nha: &CongNha, h: &Hen) -> String {
        if !h.hoi.is_empty() {
            return self.tra_hen(nha, h).await;
        }
        let Some(ro) = doc_viec(h) else { return format!("⏰ Chưa làm được việc hẹn «{}»: việc đã lưu không đọc được", h.noi_dung) };
        let Some(vai) = doc_vai_lai(h.gio_hen() + TRE_BO_VIEC, self.nhip_hen, || vai_hen(nha, &h.module, &h.ma_nguoi)).await else {
            return format!("⏰ Chưa làm được việc hẹn «{}»: không đọc được sổ kênh vào", h.noi_dung);
        };
        let Some(ng) = self.nguoi(&h.module, &h.ma_nguoi, &vai).filter(|ng| ng.khoa == h.nguoi) else {
            return format!("⏰ Chưa làm được việc hẹn «{}»: người đặt không còn quyền", h.noi_dung);
        };
        // Dựng lại hồ sơ từ sổ lúc tới giờ: mất quyền của đúng việc này thì không chạy,
        // báo người đặt một câu và ghi nhật ký.
        let ho_so = self.ho_so_luot(&ng);
        if matches!(ho_so.module, ModuleDuoc::TheoTab(_))
            && let Ok(Some(m)) = crate::quan_tri::thiet_bi::lay_mot_thuc_the(&nha.0, &ro.0).await
            && !self.duoc_voi(&ho_so, &ng, &m, Some(&ro.1))
        {
            tracing::warn!(nguoi = %h.nguoi, viec = %ro.1, "tro-ly: việc hẹn không chạy vì quyền đã hết");
            return format!("⏰ Việc hẹn «{}» không chạy vì quyền đã hết.", h.noi_dung);
        }
        let (_, ngoai) = self.nhan(nha, &ro).await;
        match super::HO_SO_LUOT.scope(ho_so, self.lam(nha, &ng, &ro, &format!("(việc hẹn giờ) {}", h.noi_dung))).await {
            Kq::Xong(kq, None) => format!("⏰ Đã làm theo hẹn: {}{}", h.noi_dung, ket_qua_ngoai(&kq, ngoai)),
            Kq::Xong(_, Some(DocLai::VonThe)) => format!("⏰ Đã làm theo hẹn: {} (vốn đã như vậy)", h.noi_dung),
            Kq::Xong(_, Some(DocLai::NhuCu(cu))) => format!("⏰ Đã gửi lệnh theo hẹn «{}» nhưng đọc lại thì vẫn là «{}»", h.noi_dung, ta_trang_thai(&cu, 80)),
            Kq::Xong(_, Some(DocLai::ChuaToi(s))) => format!("⏰ Đã gửi lệnh theo hẹn «{}» nhưng chưa xác nhận được: {s}", h.noi_dung),
            Kq::ChoDuyet(s) => format!("⏰ Việc hẹn «{}» {s}", h.noi_dung),
            Kq::Hong(e, _) => format!("⏰ Chưa làm được việc hẹn «{}»: {}", h.noi_dung, loi_ngoai(&e, ngoai)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn gio(s: &str) -> i64 {
        NHA.from_local_datetime(&NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M").expect("giờ")).single().expect("giờ").timestamp()
    }

    #[test]
    fn sau_phut_qua_lon_khong_tran_thanh_moc_hop_le() {
        let t = gio("2026-10-15 12:00");
        let doc = |p: Value| doc_hen(json!({"sau_phut": p, "noi_dung": "Tắt đèn"}).as_object().unwrap(), t);
        let tran = XA_NHAT_NGAY * 1440;
        assert_eq!(doc(json!(tran)).unwrap().0, t + tran * 60);
        for p in [json!(tran + 1), json!(i64::MAX), json!((1_i64 << 62) + 1), json!(((1_i64 << 62) + 1).to_string())] {
            assert_eq!(doc(p).unwrap_err(), format!("mốc quá xa, chỉ đặt trong vòng {XA_NHAT_NGAY} ngày"));
        }
    }

    fn tam(ten: &str) -> Kho {
        let p = std::env::temp_dir().join(format!("w2a-tro-ly-hen-{ten}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&p);
        Kho::moi(&p)
    }

    fn hen(nguoi: &str, ma: &str, luc_toi: i64, lap: &str) -> Hen {
        Hen { id: 0, nguoi: nguoi.into(), module: "kenh".into(), ma_nguoi: ma.into(), noi_gui: ma.into(), noi_dung: format!("việc của {ma}"), luc_toi, gio: luc_toi, truoc: "0".into(), lap: lap.into(), viec: String::new(), am: false, hoi: String::new() }
    }

    #[derive(Debug, PartialEq)]
    enum Toi {
        Bao(String),
        Lam(String),
    }

    fn duoc(_: &Giao) -> Option<bool> {
        Some(true)
    }

    /// Một nhịp khi mọi đích đều rảnh và kênh gửi được: việc phải làm rồi tin đã gửi.
    fn den_han_moi(k: &Kho, bay_gio: i64, con_quyen: impl Fn(&Hen) -> Option<bool>) -> Vec<(Hen, Toi)> {
        let mut ra: Vec<(Hen, Toi)> = den_han(k, bay_gio, &mut HashSet::new(), con_quyen).into_iter().map(|(h, _, tre)| (h, Toi::Lam(tre))).collect();
        for l in luot_giao(k, bay_gio, &mut HashSet::new(), duoc) {
            ghi_giao(k, &l, &Ok(()), bay_gio);
            ra.push((hen(&l[0].nguoi, &l[0].noi_gui, 0, ""), Toi::Bao(cau_luot(&l, bay_gio))));
        }
        ra
    }

    /// Một nhịp mà lần gửi có kết quả `kq`; trả các tin đã thử gửi.
    fn gui_thu(k: &Kho, bay_gio: i64, kq: &Result<(), LoiGui>) -> Vec<String> {
        den_han(k, bay_gio, &mut HashSet::new(), |_| Some(true));
        let luot = luot_giao(k, bay_gio, &mut HashSet::new(), duoc);
        luot.iter().for_each(|l| ghi_giao(k, l, kq, bay_gio));
        luot.iter().map(|l| cau_luot(l, bay_gio)).collect()
    }

    fn loi(chac_chua_gui: bool) -> Result<(), LoiGui> {
        Err(LoiGui { chac_chua_gui, thong_diep: "thử".into() })
    }

    #[tokio::test]
    async fn ngung_hen_cho_viec_do_roi_thoat_ke_ca_khi_rong() {
        let mut dang = FuturesUnordered::new();
        let so = std::cell::RefCell::new(Vec::new());
        dang.push(async {
            tokio::task::yield_now().await;
            "đèn".to_string()
        });
        tokio::time::timeout(std::time::Duration::from_secs(1), async {
            cho_viec_do(&mut dang, |n| so.borrow_mut().push(n)).await;
            cho_viec_do(&mut dang, |n| so.borrow_mut().push(n)).await;
        }).await.expect("vòng hẹn phải thoát");
        assert_eq!(so.into_inner(), [1, 0, 0]);
    }

    #[tokio::test]
    async fn viec_hen_doc_vai_loi_tam_thoi_thi_thu_lai_truoc_khi_lam() {
        let nhip = std::time::Duration::from_millis(1);
        let mut lan = 0;
        let vai = doc_vai_lai(unix_now_secs() + TRE_BO_VIEC, nhip, || {
            lan += 1;
            if lan == 1 { Err(()) } else { Ok("nguoi_dung") }
        }).await;
        assert_eq!(vai, Some("nguoi_dung"));
        assert_eq!(lan, 2);
        let mut lan = 0;
        let vai = doc_vai_lai(unix_now_secs(), nhip, || {
            lan += 1;
            Err::<&str, _>(())
        }).await;
        assert_eq!(vai, None);
        assert_eq!(lan, 1, "hết hạn thì không thử lại");
    }

    /// Kênh hỏng đúng giờ nhắc rồi thông: đúng một tin, nói đúng độ trễ lúc gửi được. Tới mốc kế thì tin mốc kế thay chỗ.
    #[test]
    fn gui_loi_chac_chan_thi_gui_lai_dung_mot_tin() {
        let k = tam("gui-lai");
        let t = gio("2026-12-25 16:00");
        dat(&k, t, &[30, 0], Lap::Mot, t - 7200);
        assert_eq!(gui_thu(&k, t - 1800, &loi(true)), ["⏰ Còn 30 phút: họp (16:00)"]);
        assert!(gui_thu(&k, t - 1790, &Ok(())).is_empty(), "chưa tới lượt thử lại");
        assert_eq!(k.giao_do("A", 0).expect("đọc").iter().map(dong_giao).collect::<Vec<_>>(), ["⏳ Đang chờ gửi lại: họp (16:00 25/12/2026)"]);
        assert_eq!(gui_thu(&k, t - 1740, &loi(true)), ["⏰ Còn 29 phút: họp (16:00)"], "tin gửi lại nói theo lúc gửi");
        for i in 2..6 {
            gui_thu(&k, t - 1740 + i * 120, &loi(true));
        }
        assert_eq!(gui_thu(&k, t, &loi(true)), ["⏰ Đến giờ: họp"], "mốc kế thay tin cũ, không dồn hai tin");
        assert_eq!(gui_thu(&k, t + 600, &Ok(())), ["⏰ Đến giờ: họp (trễ 10 phút)"]);
        assert!((1..500).all(|i| gui_thu(&k, t + 600 + i * 60, &Ok(())).is_empty()), "đã tới thì thôi");
        assert!(k.giao_do("A", 0).expect("đọc").is_empty());

        // Hỏng mãi: thưa dần, tới ngưỡng trễ thì thôi và để lại dấu cho người đặt.
        dat(&k, t, &[0], Lap::Mot, t - 7200);
        let lan = (0..600).filter(|i| !gui_thu(&k, t + i * 60, &loi(true)).is_empty()).count();
        assert!((10..25).contains(&lan), "{lan}");
        assert_eq!(k.giao_do("A", 0).expect("đọc").iter().map(dong_giao).collect::<Vec<_>>(), ["⚠️ Chưa gửi được: họp (16:00 25/12/2026)"]);
        assert!(k.giao_do("B", 0).expect("đọc").is_empty(), "người khác không thấy");
    }

    /// Hết giờ chờ, hoặc máy tắt giữa lúc gửi: không bao giờ có tin thứ hai, nhưng người đặt thấy là không chắc.
    #[test]
    fn khong_chac_da_toi_thi_khong_gui_lai() {
        let k = tam("khong-chac");
        let t = gio("2026-12-25 16:00");
        dat(&k, t, &[0], Lap::Mot, t - 7200);
        assert_eq!(gui_thu(&k, t, &loi(false)).len(), 1);
        dat(&k, t + 60, &[0], Lap::Mot, t);
        den_han(&k, t + 60, &mut HashSet::new(), |_| Some(true));
        assert_eq!(luot_giao(&k, t + 60, &mut HashSet::new(), duoc).len(), 1, "đang gửi thì máy tắt");
        k.mo_lai_giao().expect("mở lại");
        assert!((0..500).all(|i| gui_thu(&k, t + 60 + i * 60, &Ok(())).is_empty()));
        let con: Vec<String> = k.giao_do("A", 0).expect("đọc").iter().map(dong_giao).collect();
        assert_eq!(con, ["⚠️ Không chắc đã tới: họp (16:00 25/12/2026)", "⚠️ Không chắc đã tới: họp (16:01 25/12/2026)"]);
        assert!(k.giao_do("A", t + GIU_GIAO).expect("đọc").is_empty(), "quá hạn hiện thì dọn");

        // Máy tắt lúc còn đang chờ gửi lại: mở lại vẫn gửi, một tin.
        dat(&k, t, &[0], Lap::Mot, t - 7200);
        gui_thu(&k, t, &loi(true));
        k.mo_lai_giao().expect("mở lại");
        assert_eq!((1..100).flat_map(|i| gui_thu(&k, t + i * 60, &Ok(()))).collect::<Vec<_>>(), ["⏰ Đến giờ: họp"]);
    }

    /// Việc hẹn làm đúng một lần dù tin kết quả phải gửi lại hay máy tắt giữa lúc làm.
    #[test]
    fn viec_hen_khong_lam_lai_chi_gui_lai_ket_qua() {
        let k = tam("viec-giao");
        let t = gio("2026-12-25 16:00");
        let viec = Hen { viec: r#"["nha.den","tat",{}]"#.into(), ..hen("A", "a", t, "") };
        k.them_hen(&viec, t - 100).expect("ghi");
        let ds = den_han(&k, t, &mut HashSet::new(), |_| Some(true));
        assert_eq!(ds.len(), 1);
        k.giao_ket_qua(ds[0].1, "⏰ Đã làm theo hẹn: tắt đèn", t + 5, t + 5 + TRE_BO).expect("ghi");
        assert_eq!(gui_thu(&k, t + 5, &loi(true)), ["⏰ Đã làm theo hẹn: tắt đèn"]);
        assert_eq!((1..100).flat_map(|i| den_han_moi(&k, t + 5 + i * 60, |_| Some(true))).map(|x| x.1).collect::<Vec<_>>(), [Toi::Bao("⏰ Đã làm theo hẹn: tắt đèn".into())]);
        // Máy tắt giữa lúc làm.
        k.them_hen(&viec, t - 100).expect("ghi");
        assert_eq!(den_han(&k, t, &mut HashSet::new(), |_| Some(true)).len(), 1);
        k.mo_lai_giao().expect("mở lại");
        assert!(den_han_moi(&k, t + 60, |_| Some(true)).is_empty());
        let con = k.giao_do("A", 0).expect("đọc");
        assert!(con.len() == 1 && dong_giao(&con[0]).contains("bị ngắt giữa chừng, không chắc đã làm"), "{con:?}");
    }

    /// Nhiều nhắc cùng phút của một người là một tin; mỗi người một tin riêng; bỏ nhắc hay mất quyền thì tin đang chờ cũng thôi.
    #[test]
    fn gop_tin_cung_phut_cung_nguoi() {
        let k = tam("gop");
        let t = gio("2026-12-25 16:00");
        let ids: Vec<i64> = [("A", "a"), ("A", "a"), ("B", "b")].iter().map(|(n, m)| k.them_hen(&hen(n, m, t, "ngay"), t - 100).expect("ghi").expect("chỗ")).collect();
        assert_eq!(gui_thu(&k, t, &loi(true)), ["⏰ Đến giờ: việc của a\n⏰ Đến giờ: việc của a", "⏰ Đến giờ: việc của b"]);
        k.huy_hen("A", ids[0]).expect("bỏ");
        let luot = luot_giao(&k, t + 60, &mut HashSet::new(), |g| Some(g.nguoi != "B"));
        assert_eq!(luot.iter().map(|l| cau_luot(l, t + 60)).collect::<Vec<_>>(), ["⏰ Đến giờ: việc của a"]);
        assert!(luot_giao(&k, t + 60, &mut HashSet::new(), duoc).is_empty(), "đang giữ để gửi thì nhịp khác không lấy");
    }

    /// Tin của lần hẹn ngày mai đang chờ gửi lại không bị tin đúng giờ hôm nay xoá mất.
    #[test]
    fn tin_lan_hen_khac_khong_bi_tin_moi_xoa() {
        let k = tam("giao-lan-khac");
        let t = gio("2026-12-24 16:00");
        // Đặt sau 15:30 để mốc sớm của lần hẹn 25/12 đã qua trước khi đặt.
        dat(&k, t, &[1470, 0], Lap::Ngay, gio("2026-12-24 15:45"));
        assert_eq!(gui_thu(&k, t, &Ok(())), ["⏰ Đến giờ: họp"]);
        assert_eq!(gui_thu(&k, t + 86_400 - 1800, &loi(true)), ["⏰ Còn 1 ngày 30 phút: họp (16:00 26/12)"]);
        assert_eq!(gui_thu(&k, t + 86_400, &Ok(())), ["⏰ Còn 1 ngày: họp (16:00 26/12)\n⏰ Đến giờ: họp"]);
    }

    /// Tin chờ gửi lại mà máy tắt qua cả `han`: bật lại thì không gửi nữa, người đặt thấy «chưa gửi được» trong danh sách.
    #[test]
    fn tin_qua_han_thi_thoi_gui_va_hien_chua_gui() {
        let k = tam("giao-qua-han");
        let t = gio("2026-12-25 16:00");
        dat(&k, t, &[0], Lap::Mot, t - 7200);
        assert_eq!(gui_thu(&k, t, &loi(true)), ["⏰ Đến giờ: họp"]);
        assert!(gui_thu(&k, t + TRE_BO + 3600, &Ok(())).is_empty(), "quá han thì không gửi nữa");
        assert_eq!(k.giao_do("A", 0).expect("đọc").iter().map(dong_giao).collect::<Vec<_>>(), ["⚠️ Chưa gửi được: họp (16:00 25/12/2026)"]);
    }

    /// Bỏ nhắc lúc tin đang gửi, lần gửi đó lỗi chắc chắn chưa gửi: không gửi lại nữa.
    #[test]
    fn bo_nhac_luc_dang_gui_thi_khong_gui_lai() {
        let k = tam("giao-bo-dang-gui");
        let t = gio("2026-12-25 16:00");
        dat(&k, t, &[0], Lap::Ngay, t - 7200);
        let id = k.cac_hen("A").expect("đọc")[0].id;
        den_han(&k, t, &mut HashSet::new(), |_| Some(true));
        let luot = luot_giao(&k, t, &mut HashSet::new(), duoc);
        assert_eq!(luot.len(), 1, "tin đang gửi");
        assert!(k.huy_hen("A", id).expect("bỏ").is_some());
        ghi_giao(&k, &luot[0], &loi(true), t);
        assert!(gui_thu(&k, t + 60, &Ok(())).is_empty(), "đã bỏ nhắc thì không gửi lại");
        assert!(k.giao_do("A", 0).expect("đọc").is_empty());
    }

    /// Đổi mốc ngày mai không làm mất tin hôm nay đang chờ hoặc đang gửi.
    #[test]
    fn doi_moc_giu_tin_cua_lan_da_den_gio() {
        let t = gio("2026-12-25 08:00");
        for dang_gui in [false, true] {
            let k = tam(if dang_gui { "doi-moc-giu-dang" } else { "doi-moc-giu-cho" });
            dat(&k, t, &[0], Lap::Ngay, t - 7200);
            den_han(&k, t, &mut HashSet::new(), |_| Some(true));
            let luot = luot_giao(&k, t, &mut HashSet::new(), duoc);
            assert_eq!(luot.len(), 1);
            if !dang_gui {
                ghi_giao(&k, &luot[0], &loi(true), t);
            }
            let h = k.cac_hen("A").expect("đọc")[0].clone();
            assert_eq!(h.gio, t + 86_400);
            assert!(k.doi_moc(&h, "15,0", h.gio - 900, h.gio).expect("ghi"));
            if dang_gui {
                ghi_giao(&k, &luot[0], &loi(true), t);
            }
            assert_eq!(gui_thu(&k, t + 60, &Ok(())), ["⏰ Đến giờ: họp"]);
        }
    }

    /// Đổi mốc thì tin chờ và tin đang gửi theo mốc cũ đều thôi; đổi không thành thì không xoá gì.
    #[test]
    fn doi_moc_xoa_tin_theo_moc_cu() {
        let k = tam("giao-doi-moc");
        let t = gio("2026-12-25 16:00");
        dat(&k, t, &[60, 0], Lap::Ngay, t - 5 * 3600);
        assert_eq!(gui_thu(&k, t - 3600, &loi(true)), ["⏰ Còn 1 giờ: họp (16:00)"]);
        let h = k.cac_hen("A").expect("đọc")[0].clone();
        let mut h_cu = h.clone();
        h_cu.luc_toi += 60;
        assert!(!k.doi_moc(&h_cu, "15,0", t - 900, t).expect("ghi"), "dòng đã khác lúc đọc");
        assert_eq!(k.giao_do("A", 0).expect("đọc").len(), 1, "đổi không thành thì tin chờ còn nguyên");
        assert!(k.doi_moc(&h, "15,0", t - 900, t).expect("ghi"));
        assert!(gui_thu(&k, t - 3540, &Ok(())).is_empty(), "tin mốc cũ không gửi lại nữa");
        // Tin mốc mới đang gửi mà lại đổi mốc: gửi lỗi cũng không gửi lại.
        den_han(&k, t - 900, &mut HashSet::new(), |_| Some(true));
        let luot = luot_giao(&k, t - 900, &mut HashSet::new(), duoc);
        assert_eq!(luot.len(), 1, "tin mốc mới đang gửi");
        let h = k.cac_hen("A").expect("đọc")[0].clone();
        assert!(k.doi_moc(&h, "0", t, t).expect("ghi"));
        ghi_giao(&k, &luot[0], &loi(true), t - 900);
        assert!(gui_thu(&k, t - 840, &Ok(())).is_empty(), "đã đổi mốc thì không gửi lại tin cũ");
        assert_eq!(gui_thu(&k, t, &Ok(())), ["⏰ Đến giờ: họp"]);
    }

    /// 25/12/2026 là thứ Sáu.
    #[test]
    fn doc_gio_va_cach_lap() {
        let bay_gio = gio("2026-12-25 10:00");
        let d = |v: Value| doc_hen(v.as_object().expect("đối tượng"), bay_gio);
        assert_eq!(d(json!({"luc": "2026-12-25 18:30", "noi_dung": "nấu cơm"})), Ok((gio("2026-12-25 18:30"), Lap::Mot, "nấu cơm".into())));
        assert_eq!(d(json!({"sau_phut": 10, "noi_dung": "tắt bếp"})).map(|x| x.0), Ok(bay_gio + 600));
        // Mốc đầu không khớp thứ: lấy thứ Hai kế tiếp.
        assert_eq!(d(json!({"luc": "2026-12-25 07:45", "lap": ["T2", "T3", "T4", "T5"], "noi_dung": "đi làm"})).map(|x| x.0), Ok(gio("2026-12-28 07:45")));
        assert_eq!(d(json!({"luc": "2026-12-26 20:10", "lap": {"ngay_thang": 1}, "noi_dung": "đóng tiền"})).map(|x| x.0), Ok(gio("2027-01-01 20:10")));
        for sai in [
            json!({"luc": "2026-12-25 09:00", "noi_dung": "đã qua"}),
            json!({"luc": "18h tối nay", "noi_dung": "khuôn lạ"}),
            json!({"luc": "2026-12-25 18:00"}),
            json!({"luc": "2026-12-25 18:00", "noi_dung": "x", "lap": "moi_phut"}),
            json!({"luc": "2026-12-25 18:00", "noi_dung": "x", "lap": ["T9"]}),
            json!({"luc": "2040-12-25 18:00", "noi_dung": "quá xa"}),
        ] {
            assert!(d(sai.clone()).is_err(), "{sai}");
        }
    }

    #[test]
    fn lan_ke_tiep_theo_lich() {
        let t = gio("2026-12-25 07:45");
        assert_eq!(ke_tiep(&Lap::Mot, t, t), None);
        assert_eq!(ke_tiep(&Lap::Ngay, t, t), Some(gio("2026-12-26 07:45")));
        // Máy tắt ba ngày: không gửi dồn, nhảy thẳng tới lần sau bây giờ.
        assert_eq!(ke_tiep(&Lap::Ngay, t, gio("2026-12-28 09:00")), Some(gio("2026-12-29 07:45")));
        assert_eq!(ke_tiep(&Lap::Tuan(vec![1, 5]), t, t), Some(gio("2026-12-28 07:45")));
        // Máy tắt ba năm: lịch lặp vẫn còn, nhảy tới lần kế trong tương lai.
        let lau = gio("2029-12-25 09:00");
        assert_eq!(ke_tiep(&Lap::Ngay, t, lau), Some(gio("2029-12-26 07:45")));
        assert_eq!(ke_tiep(&Lap::Tuan(vec![1]), t, lau), Some(gio("2029-12-31 07:45")));
        assert_eq!(ke_tiep(&Lap::Thang(25), t, lau), Some(gio("2030-01-25 07:45")));
        assert_eq!(ke_tiep(&Lap::Ngay, t, gio("2029-12-25 06:00")), Some(gio("2029-12-25 07:45")), "hôm nay chưa tới giờ thì là hôm nay");
        // Ngày 31 trong tháng hai: ngày cuối tháng.
        assert_eq!(ke_tiep(&Lap::Thang(31), gio("2027-01-31 08:00"), gio("2027-01-31 08:00")), Some(gio("2027-02-28 08:00")));
        for l in [Lap::Mot, Lap::Ngay, Lap::Tuan(vec![2, 7]), Lap::Thang(15), Lap::NgayLe, Lap::TuanLe(vec![2, 7])] {
            assert_eq!(tu_ma(&ma(&l)), l);
        }
        // Mã lap của kho cũ đọc như cũ, không tự bật bỏ qua lễ.
        assert_eq!(tu_ma("ngay"), Lap::Ngay);
        assert_eq!(tu_ma("tuan:1,5"), Lap::Tuan(vec![1, 5]));
        assert_eq!(tu_ma("thang:15"), Lap::Thang(15));
        assert_eq!(tu_ma(""), Lap::Mot);
    }

    #[test]
    fn bo_qua_tet_2025_tu_28_thang_chap_den_mung_3() {
        let k = tam("bo-qua-tet-2025");
        let truoc = gio("2025-01-26 07:00");
        let sau = gio("2025-02-01 07:00");
        dat(&k, truoc, &[30, 0], Lap::NgayLe, truoc - 3600);
        assert_eq!(gui_thu(&k, truoc - 1800, &Ok(())), ["⏰ Còn 30 phút: họp (07:00)"]);
        assert_eq!(gui_thu(&k, truoc, &Ok(())), ["⏰ Đến giờ: họp"]);
        assert_eq!(k.cac_hen("A").expect("đọc")[0].gio_hen(), sau);
        for i in 1..=5 {
            let t = truoc + i * 86_400;
            assert!(gui_thu(&k, t - 1800, &Ok(())).is_empty(), "mốc trước ngày {}", ta_gio(t));
            assert!(gui_thu(&k, t, &Ok(())).is_empty(), "đúng giờ ngày {}", ta_gio(t));
        }
        assert_eq!(gui_thu(&k, sau - 1800, &Ok(())), ["⏰ Còn 30 phút: họp (07:00)"]);
        assert_eq!(gui_thu(&k, sau, &Ok(())), ["⏰ Đến giờ: họp"]);
    }

    #[test]
    fn bo_qua_le_hang_ngay_qua_tet_va_theo_thu_roi_30_4() {
        // Hằng ngày 07:00 bỏ qua lễ: kêu 15/02, im các ngày Tết 16–20/02/2026, kêu lại 21/02.
        let k = tam("bo-qua-tet");
        let xn = dat(&k, gio("2026-02-15 07:00"), &[0], Lap::NgayLe, gio("2026-02-14 12:00"));
        assert!(xn.contains("mỗi ngày, bỏ qua ngày lễ"), "{xn}");
        for can in ["29–30 tháng Chạp", "mùng 1–3", "mùng 4 thay ngày còn thiếu", "Giỗ Tổ Hùng Vương mùng 10 tháng 3 âm lịch", "1/1, 30/4, 1/5 và 2/9 dương lịch", "lịch nghỉ Tết từng năm do nhà nước công bố có thể lệch"] {
            assert!(xn.contains(can), "thiếu «{can}»: {xn}");
        }
        let ra = quet(&k, gio("2026-02-14 12:00"), gio("2026-02-21 12:00"));
        assert_eq!(ra.len(), 2, "{ra:?}");
        assert!(ra.iter().all(|(_, c)| c == "⏰ Đến giờ: họp"), "{ra:?}");
        assert_eq!(k.cac_hen("A").expect("đọc")[0].gio_hen(), gio("2026-02-22 07:00"));
        // Không bật tuỳ chọn vẫn kêu ngày Tết.
        assert_eq!(ke_tiep(&Lap::Ngay, gio("2026-02-16 07:00"), gio("2026-02-16 07:00")), Some(gio("2026-02-17 07:00")));
        assert_eq!(ke_tiep(&Lap::NgayLe, gio("2026-02-15 07:00"), gio("2026-02-15 07:00")), Some(gio("2026-02-21 07:00")));
        // Theo thứ: 30/04/2026 là thứ Năm, lần đó bị bỏ, lần kế là thứ Năm tuần sau.
        assert_eq!(ke_tiep(&Lap::Tuan(vec![4]), gio("2026-04-23 07:00"), gio("2026-04-23 07:00")), Some(gio("2026-04-30 07:00")));
        assert_eq!(ke_tiep(&Lap::TuanLe(vec![4]), gio("2026-04-23 07:00"), gio("2026-04-23 07:00")), Some(gio("2026-05-07 07:00")));
        // Mốc nhắc trước của lần rơi vào lễ cũng không kêu: 23/04 đến giờ (mốc trước một ngày đã qua
        // lúc đặt), 29–30/04 im hẳn, 06/05 nhắc trước cho lần 07/05 rồi 07/05 đến giờ.
        let k = tam("bo-qua-moc");
        dat(&k, gio("2026-04-23 07:00"), &[1440, 0], Lap::TuanLe(vec![4]), gio("2026-04-22 12:00"));
        let ra = quet(&k, gio("2026-04-22 12:00"), gio("2026-05-07 12:00"));
        assert_eq!(ra, cap(&[
            ("07:00", "⏰ Đến giờ: họp"),
            ("07:00", "⏰ Còn 1 ngày: họp (07:00 07/05)"),
            ("07:00", "⏰ Đến giờ: họp"),
        ]));
        // bo_qua_le sai loại lặp bị từ chối rõ.
        let bay_gio = gio("2026-12-25 10:00");
        let d = |v: Value| doc_hen(v.as_object().expect("đối tượng"), bay_gio);
        for sai in [
            json!({"luc": "2026-12-26 07:00", "noi_dung": "x", "bo_qua_le": true}),
            json!({"luc": "2026-12-26 07:00", "noi_dung": "x", "bo_qua_le": false}),
            json!({"luc": "2026-12-26 07:00", "noi_dung": "x", "lap": {"ngay_thang": 1}, "bo_qua_le": true}),
            json!({"luc": "2026-12-26 07:00", "noi_dung": "x", "lap": {"ngay_thang": 1}, "bo_qua_le": false}),
            json!({"luc": "2026-12-26 07:00", "noi_dung": "x", "lap": "ngay", "bo_qua_le": null}),
            json!({"luc": "2026-12-26 07:00", "noi_dung": "x", "lap": "ngay", "bo_qua_le": "co"}),
        ] {
            assert!(d(sai.clone()).is_err(), "{sai}");
        }
        assert_eq!(d(json!({"luc": "2026-12-26 07:00", "noi_dung": "x", "lap": "ngay", "bo_qua_le": true})).map(|x| x.1), Ok(Lap::NgayLe));
        assert_eq!(d(json!({"luc": "2026-12-28 07:00", "noi_dung": "x", "lap": ["T2"], "bo_qua_le": true})).map(|x| x.1), Ok(Lap::TuanLe(vec![1])));
    }

    /// Mỗi nhắc tới đúng người đã đặt, một lần; người mất quyền thì nhắc bị xoá; nhắc lặp dời sang lần sau.
    #[test]
    fn den_han_dung_nguoi_mot_lan_va_bo_khi_mat_quyen() {
        let k = tam("den-han");
        let t = gio("2026-12-25 18:00");
        for h in [hen("A", "a", t, ""), hen("B", "b", t, "ngay"), hen("C", "c", t, ""), hen("A", "a", t + 3600, "")] {
            assert!(k.them_hen(&h, t - 100).expect("ghi").is_some());
        }
        // Chưa đọc được sổ: không gửi, không xoá, không dời.
        assert!(den_han_moi(&k, t + 30, |_| None).is_empty());
        assert_eq!(k.cac_hen("B").expect("đọc")[0].luc_toi, t, "một lần đọc lỗi không làm mất hay dời nhắc");
        let ra = den_han_moi(&k, t + 30, |h| Some(h.nguoi != "C"));
        let gui: Vec<(String, String, Toi)> = ra.into_iter().map(|(h, c)| (h.nguoi, h.noi_gui, c)).collect();
        assert_eq!(gui, vec![("A".into(), "a".into(), Toi::Bao("⏰ Đến giờ: việc của a".into())), ("B".into(), "b".into(), Toi::Bao("⏰ Đến giờ: việc của b".into()))]);
        assert!(den_han_moi(&k, t + 90, |_| Some(true)).is_empty(), "không nhắc hai lần");
        // Hai vòng nền cùng đọc thấy một lần nhắc: chỉ vòng dời được mốc mới được làm.
        let cu = Hen { luc_toi: t, ..k.cac_hen("B").expect("đọc")[0].clone() };
        assert!(!k.doi_hen(&cu, Some((t + 172_800, t + 172_800))).expect("ghi"), "mốc cũ đã có vòng khác nhận");
        assert!(!k.doi_hen(&cu, None).expect("ghi"));
        assert_eq!(k.cac_hen("A").expect("đọc").len(), 1, "nhắc một lần đã gửi thì xoá, còn nhắc sau");
        assert_eq!(k.cac_hen("B").expect("đọc")[0].luc_toi, t + 86_400, "nhắc lặp dời sang ngày sau");
        assert!(k.cac_hen("C").expect("đọc").is_empty(), "mất quyền thì xoá");
        let ra = den_han_moi(&k, t + 3600 + 600, |_| Some(true));
        assert!(ra.len() == 1 && matches!(&ra[0].1, Toi::Bao(c) if c.ends_with("(trễ 10 phút)")), "{ra:?}");
        // Trễ quá lâu: bỏ lần đó, nhắc lặp vẫn còn.
        assert!(den_han_moi(&k, t + 86_400 + TRE_BO + 60, |_| Some(true)).is_empty());
        assert_eq!(k.cac_hen("B").expect("đọc").len(), 1);
        // Nhắc một lần thì báo là đã lỡ, kèm giờ hẹn.
        k.them_hen(&hen("F", "f", t, ""), t).expect("ghi");
        let ra = den_han_moi(&k, t + TRE_BO + 60, |_| Some(true));
        assert!(ra.len() == 1 && matches!(&ra[0].1, Toi::Bao(c) if c.contains("lỡ một nhắc hẹn lúc 18:00 25/12/2026") && c.contains("việc của f")), "{ra:?}");
        // Việc hẹn: đúng giờ thì làm (kèm ghi chú trễ nhỏ); trễ quá ngưỡng việc thì không làm, báo người đặt.
        let viec = |luc: i64| Hen { viec: r#"["nha.den","tat",{}]"#.into(), ..hen("E", "e", luc, "") };
        for h in [viec(t), viec(t + 1)] {
            k.them_hen(&h, t).expect("ghi");
        }
        // Hai việc cùng một đích: làm xong việc trước mới nhận việc sau, đúng thứ tự; đích bận không mất việc.
        let mut ban = HashSet::new();
        let xet = |ban: &mut HashSet<String>| den_han(&k, t + 6 * 60, ban, |_| Some(true)).into_iter().map(|x| Toi::Lam(x.2)).collect::<Vec<_>>();
        assert_eq!(xet(&mut ban), vec![Toi::Lam(" (trễ 6 phút)".into())]);
        assert!(xet(&mut ban).is_empty() && k.cac_hen("E").expect("đọc").len() == 1);
        assert!(ban.remove("nha.den"));
        assert_eq!(xet(&mut ban), vec![Toi::Lam(" (trễ 5 phút)".into())]);
        k.them_hen(&viec(t), t).expect("ghi");
        let ra = den_han_moi(&k, t + TRE_BO_VIEC + 60, |_| Some(true));
        assert!(ra.len() == 1 && matches!(&ra[0].1, Toi::Bao(c) if c.contains("Bỏ việc hẹn")), "{ra:?}");
        // Trần mỗi người; xoá hết là xoá cả nhắc.
        for i in 0..super::super::kho::HEN_MOI_NGUOI {
            assert!(k.them_hen(&hen("D", "d", t + i, ""), t).expect("ghi").is_some());
        }
        assert_eq!(k.them_hen(&hen("D", "d", t, ""), t).expect("ghi"), None);
        k.xoa_het("D").expect("xoá");
        assert!(k.cac_hen("D").expect("đọc").is_empty());
    }

    #[test]
    fn doc_moc_nhac_truoc() {
        for (v, ra) in [
            (json!("60,30,15,0"), vec![60, 30, 15, 0]),
            (json!(" 0, 15 ,60,15"), vec![60, 15, 0]),
            (json!([120, "0"]), vec![120, 0]),
            (json!(0), vec![0]),
            (json!("10080"), vec![10_080]),
        ] {
            assert_eq!(doc_truoc(&v), Ok(ra), "{v}");
        }
        for sai in [json!(""), json!([]), json!("60;30"), json!("-5"), json!("30.5"), json!(10_081), json!([15, null]), json!("1,2,3,4,5,6,7"), json!({"phut": 5})] {
            assert!(doc_truoc(&sai).is_err(), "{sai}");
        }
        assert_eq!(doc_truoc(&json!("1,1,2,3,4,5,6")).map(|x| x.len()), Ok(6), "đếm sau khi bỏ trùng");
        assert_eq!((ta_phut(1440 + 90), ta_phut(60), ta_phut(45)), ("1 ngày 1 giờ 30 phút".into(), "1 giờ".into(), "45 phút".into()));
    }

    /// Đặt nhắc có mốc như lúc người dùng nhờ; trả dòng xác nhận.
    fn dat(k: &Kho, gio_hen: i64, truoc: &[i64], lap: Lap, bay_gio: i64) -> String {
        let (luc_toi, gio, qua) = moc_dau(&lap, gio_hen, truoc, bay_gio).expect("còn ở phía trước");
        let mut h = Hen { gio, truoc: ma_truoc(truoc), noi_dung: "họp".into(), ..hen("A", "a", luc_toi, &ma(&lap)) };
        h.id = k.them_hen(&h, bay_gio).expect("ghi").expect("còn chỗ");
        dong_hen("Đã hẹn", &h, qua, bay_gio, matches!(tu_ma(&h.lap), Lap::ThangAm(_) | Lap::NamAm(..)))
    }

    /// Vòng nền quét mỗi phút từ `tu` tới `den`, tay đồng hồ: (giờ, tin) của mọi tin đã gửi.
    fn quet(k: &Kho, tu: i64, den: i64) -> Vec<(String, String)> {
        let mut ra = Vec::new();
        for t in (tu..=den).step_by(60) {
            for (_, toi) in den_han_moi(k, t, |_| Some(true)) {
                let Toi::Bao(c) = toi else { panic!("nhắc tin không phải việc") };
                ra.push((ta_gio(t)[..5].to_string(), c));
            }
        }
        ra
    }

    fn cap(ds: &[(&str, &str)]) -> Vec<(String, String)> {
        ds.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect()
    }

    #[test]
    fn nhac_du_cac_moc_moi_moc_mot_lan() {
        let k = tam("moc");
        let t = gio("2026-12-25 16:00");
        let xn = dat(&k, t, &[60, 30, 15, 0], Lap::Mot, gio("2026-12-25 10:00"));
        assert!(xn.contains("lúc 16:00 thứ Sáu 25/12/2026, một lần: họp\n↳ Nhắc trước 1 giờ, 30 phút, 15 phút và đúng giờ"), "{xn}");
        let du = cap(&[("15:00", "⏰ Còn 1 giờ: họp (16:00)"), ("15:30", "⏰ Còn 30 phút: họp (16:00)"), ("15:45", "⏰ Còn 15 phút: họp (16:00)"), ("16:00", "⏰ Đến giờ: họp")]);
        assert_eq!(quet(&k, gio("2026-12-25 10:00"), t + 3600), du);
        assert!(k.cac_hen("A").expect("đọc").is_empty(), "hết mốc thì hết nhắc");

        // Mốc đã qua lúc đặt thì bỏ; quét trễ vài chục giây vẫn nói đúng số phút.
        let xn = dat(&k, t, &[60, 30, 15, 0], Lap::Mot, t - 20 * 60);
        assert!(xn.ends_with("↳ Nhắc trước 15 phút và đúng giờ"), "{xn}");
        assert_eq!(quet(&k, t - 20 * 60 + 40, t + 120), cap(&[("15:45", "⏰ Còn 15 phút: họp (16:00)"), ("16:00", "⏰ Đến giờ: họp")]));
        let xn = dat(&k, t, &[60, 30, 15, 0], Lap::Mot, t - 600);
        assert!(xn.ends_with("↳ Nhắc đúng giờ"), "{xn}");
        assert_eq!(quet(&k, t - 600, t + 600), cap(&[("16:00", "⏰ Đến giờ: họp")]));

        // Mọi mốc người dùng chọn đã qua mà giờ hẹn còn phía trước: nói rõ, và nhắc đúng giờ.
        let xn = dat(&k, t, &[120], Lap::Mot, t - 600);
        assert!(xn.ends_with("Các mốc nhắc trước đã qua rồi nên em nhắc đúng giờ"), "{xn}");
        assert_eq!(quet(&k, t - 600, t + 600), cap(&[("16:00", "⏰ Đến giờ: họp")]));
        // Chỉ nhắc trước thì đúng giờ im lặng.
        dat(&k, t, &[120], Lap::Mot, t - 3 * 3600);
        assert_eq!(quet(&k, t - 3 * 3600, t + 600), cap(&[("14:00", "⏰ Còn 2 giờ: họp (16:00)")]));
    }

    #[test]
    fn nhac_lap_moi_lan_du_moc_ke_ca_moc_roi_sang_hom_truoc() {
        // 00:20 mỗi ngày: mốc 60 và 30 phút rơi vào đêm hôm trước.
        let k = tam("moc-lap");
        let dau = gio("2026-12-26 00:20");
        dat(&k, dau, &[60, 30, 0], Lap::Ngay, gio("2026-12-25 12:00"));
        let mot_dem = [("23:20", "⏰ Còn 1 giờ: họp (00:20 26/12)"), ("23:50", "⏰ Còn 30 phút: họp (00:20 26/12)"), ("00:20", "⏰ Đến giờ: họp")];
        let ra = quet(&k, gio("2026-12-25 12:00"), gio("2026-12-27 12:00"));
        assert_eq!(ra[..3], cap(&mot_dem)[..]);
        assert_eq!(ra[3..].iter().map(|x| x.0.as_str()).collect::<Vec<_>>(), ["23:20", "23:50", "00:20"], "đêm sau đủ mốc: {ra:?}");
        k.xoa_het("A").expect("xoá");

        // Nhắc trước đúng một chu kỳ: hai lần hẹn gối nhau, không lần nào mất mốc, không lần nào nhắc đôi.
        dat(&k, gio("2026-12-27 08:00"), &[1440, 0], Lap::Ngay, gio("2026-12-25 12:00"));
        let ra = quet(&k, gio("2026-12-25 12:00"), gio("2026-12-28 12:00"));
        assert_eq!(ra, cap(&[
            ("08:00", "⏰ Còn 1 ngày: họp (08:00 27/12)"),
            ("08:00", "⏰ Đến giờ: họp\n⏰ Còn 1 ngày: họp (08:00 28/12)"),
            ("08:00", "⏰ Đến giờ: họp\n⏰ Còn 1 ngày: họp (08:00 29/12)"),
        ]));
        k.xoa_het("A").expect("xoá");
        // Chỉ nhắc trước một ngày cho việc hằng ngày: mốc của mai trùng giờ hẹn hôm nay, không được thành «đến giờ».
        dat(&k, gio("2026-12-27 08:00"), &[1440], Lap::Ngay, gio("2026-12-25 12:00"));
        let ra = quet(&k, gio("2026-12-25 12:00"), gio("2026-12-28 12:00"));
        assert!(ra.len() == 3 && ra.iter().all(|x| x.1.starts_with("⏰ Còn 1 ngày: họp") && !x.1.contains("Đến giờ")), "{ra:?}");
        k.xoa_het("A").expect("xoá");
        // Hằng tuần, nhắc trước một ngày: đúng thứ Hai, mốc rơi vào Chủ nhật.
        dat(&k, gio("2026-12-28 07:00"), &[1440], Lap::Tuan(vec![1]), gio("2026-12-25 12:00"));
        let ra = quet(&k, gio("2026-12-25 12:00"), gio("2027-01-04 12:00"));
        assert_eq!(ra, cap(&[("07:00", "⏰ Còn 1 ngày: họp (07:00 28/12)"), ("07:00", "⏰ Còn 1 ngày: họp (07:00 04/01)")]));
    }

    /// Nhắc trước hai ngày cho việc hằng ngày: hai lần tương lai cùng tới mốc lúc 08:00, cả hai đều báo; mỗi lần hẹn đủ ba tin.
    #[test]
    fn hai_lan_tuong_lai_cung_toi_moc_deu_bao() {
        let k = tam("moc-goi-hai");
        dat(&k, gio("2026-12-27 08:00"), &[2880, 1440, 0], Lap::Ngay, gio("2026-12-24 12:00"));
        let ra = quet(&k, gio("2026-12-24 12:00"), gio("2026-12-28 12:00"));
        assert_eq!(ra, cap(&[
            ("08:00", "⏰ Còn 2 ngày: họp (08:00 27/12)"),
            ("08:00", "⏰ Còn 1 ngày: họp (08:00 27/12)\n⏰ Còn 2 ngày: họp (08:00 28/12)"),
            ("08:00", "⏰ Đến giờ: họp\n⏰ Còn 1 ngày: họp (08:00 28/12)\n⏰ Còn 2 ngày: họp (08:00 29/12)"),
            ("08:00", "⏰ Đến giờ: họp\n⏰ Còn 1 ngày: họp (08:00 29/12)\n⏰ Còn 2 ngày: họp (08:00 30/12)"),
        ]));
    }

    /// Đặt lúc 15:45 cho việc hằng ngày 16:00: mốc của lần ngày mai rơi vào hôm nay thì phải nhắc hôm nay, không chuyển đúng giờ.
    #[test]
    fn moc_cua_lan_lap_sau_roi_vao_hom_nay() {
        let k = tam("moc-lan-sau");
        let t = gio("2026-12-25 16:00");
        dat(&k, t, &[1450], Lap::Ngay, gio("2026-12-25 15:45"));
        assert_eq!(quet(&k, gio("2026-12-25 15:45"), gio("2026-12-26 15:50")), cap(&[
            ("15:50", "⏰ Còn 1 ngày 10 phút: họp (16:00 26/12)"),
            ("15:50", "⏰ Còn 1 ngày 10 phút: họp (16:00 27/12)"),
        ]));
        k.xoa_het("A").expect("xoá");
        let xn = dat(&k, t, &[1440], Lap::Ngay, gio("2026-12-25 15:45"));
        assert!(xn.ends_with("↳ Nhắc trước 1 ngày"), "{xn}");
        assert_eq!(quet(&k, gio("2026-12-25 15:45"), gio("2026-12-26 16:00")), cap(&[
            ("16:00", "⏰ Còn 1 ngày: họp (16:00 26/12)"),
            ("16:00", "⏰ Còn 1 ngày: họp (16:00 27/12)"),
        ]));
    }

    /// Mười nhắc cùng phút, mỗi nhắc 300 biểu tượng cảm xúc: tin gộp không vượt trần UTF-16, nhắc thừa sang lượt sau, đủ cả mười.
    #[test]
    fn gop_tin_khong_vuot_tran_utf16() {
        let k = tam("gop-dai");
        let t = gio("2026-12-25 16:00");
        for _ in 0..10 {
            k.them_hen(&Hen { noi_dung: "😀".repeat(300), ..hen("A", "a", t, "") }, t - 100).expect("ghi");
        }
        let (mut tong, mut luot) = (0, 0);
        for _ in 0..5 {
            let tin = gui_thu(&k, t, &Ok(()));
            if tin.is_empty() {
                break;
            }
            luot += 1;
            for c in &tin {
                assert!(c.encode_utf16().count() < 4000, "tin dài {} đơn vị UTF-16", c.encode_utf16().count());
                tong += c.lines().count();
            }
        }
        assert_eq!(tong, 10, "đủ cả mười nhắc sau vài lượt");
        assert!(luot >= 2, "phải chia ít nhất hai lượt: {luot}");
    }

    #[test]
    fn may_tat_qua_nhieu_moc_chi_mot_tin_theo_luc_bat_lai() {
        let t = gio("2026-12-25 16:00");
        for (ten, bat_lai, tin) in [
            ("truoc", t - 20 * 60, "⏰ Còn 20 phút: họp (16:00)"),
            ("sau", t + 10 * 60, "⏰ Đến giờ: họp (trễ 10 phút)"),
            ("lau", t + 7 * 3600, "⏰ Em lỡ một nhắc hẹn lúc 16:00 25/12/2026 vì lúc đó không chạy: họp"),
        ] {
            let k = tam(&format!("tat-{ten}"));
            dat(&k, t, &[60, 30, 15, 0], Lap::Mot, t - 5 * 3600);
            // Kho mở lại từ đĩa mỗi lần gọi: mốc đã gửi sống qua khởi động lại.
            let ra = den_han_moi(&k, bat_lai, |_| Some(true));
            assert_eq!(ra.into_iter().map(|x| x.1).collect::<Vec<_>>(), [Toi::Bao(tin.into())], "{ten}");
            assert!(den_han_moi(&k, bat_lai, |_| Some(true)).is_empty(), "không gửi lại");
            let con = quet(&k, bat_lai + 60, t + 8 * 3600).len();
            assert_eq!(con, if ten == "truoc" { 2 } else { 0 }, "{ten}: chỉ còn mốc chưa tới");
        }
        // Lặp mỗi ngày, tắt ba ngày rồi bật lại giữa hai mốc của hôm nay: một tin về hôm nay.
        let k = tam("tat-lap");
        dat(&k, t, &[60, 30, 15, 0], Lap::Ngay, t - 5 * 3600);
        let ra = den_han_moi(&k, t + 3 * 86_400 - 40 * 60, |_| Some(true));
        assert_eq!(ra.into_iter().map(|x| x.1).collect::<Vec<_>>(), [Toi::Bao("⏰ Còn 40 phút: họp (16:00)".into())]);
        assert_eq!(k.cac_hen("A").expect("đọc")[0].luc_toi, t + 3 * 86_400 - 30 * 60);
        // Việc hẹn lặp: hôm qua lỡ, hôm nay vẫn đúng giờ thì vẫn làm.
        k.them_hen(&Hen { viec: r#"["nha.den","tat",{}]"#.into(), ..hen("E", "e", t, "ngay") }, t).expect("ghi");
        let ra = den_han_moi(&k, t + 86_400 + 60, |h| Some(h.nguoi == "E"));
        assert_eq!(ra.into_iter().map(|x| x.1).collect::<Vec<_>>(), [Toi::Lam(String::new())]);
    }

    /// Đổi mốc cho nhắc đã đặt: tính lại lần kế từ giờ hẹn thật, kể cả khi mốc cũ của hôm nay đã qua.
    #[test]
    fn doi_moc_nhac_da_dat() {
        let k = tam("doi-moc");
        let t = gio("2026-12-25 16:00");
        dat(&k, t, &[60], Lap::Ngay, t - 5 * 3600);
        assert_eq!(quet(&k, t - 3600, t - 3000).len(), 1);
        let h = k.cac_hen("A").expect("đọc")[0].clone();
        assert_eq!((h.gio_hen(), h.luc_toi), (t, t + 86_400 - 3600), "giờ hẹn hôm nay còn phía trước dù mốc của nó đã nhắc");
        let (luc_toi, gio_hen, qua) = moc_dau(&Lap::Ngay, h.gio_hen(), &[15, 0], t - 3000).expect("còn");
        assert_eq!((luc_toi, gio_hen, qua), (t - 900, t, false));
        assert!(k.doi_moc(&h, "15,0", luc_toi, gio_hen).expect("ghi"));
        assert!(!k.doi_moc(&h, "0", t, t).expect("ghi"), "dòng đã khác lúc đọc");
        assert!(!k.doi_hen(&h, None).expect("ghi"), "vòng nền cầm bản cũ không được xoá nhắc vừa đổi");
        assert_eq!(quet(&k, t - 2940, t + 60).iter().map(|x| x.0.as_str()).collect::<Vec<_>>(), ["15:45", "16:00"]);
    }

    /// Kho của bản cũ, bảng `hen` chưa có hai cột mới: nâng cấp tại chỗ, nhắc cũ vẫn đúng giờ, một tin.
    #[test]
    fn nang_cap_kho_cu_giu_nhac_dung_gio() {
        let k = tam("kho-cu");
        let t = gio("2026-12-25 16:00");
        k.kiem().expect("tạo thư mục");
        let p = std::env::temp_dir().join(format!("w2a-tro-ly-hen-kho-cu-{}", std::process::id())).join("tro_ly.sqlite");
        let c = rusqlite::Connection::open(p).expect("mở");
        c.execute_batch(&format!(
            "DROP TABLE hen; CREATE TABLE hen (id INTEGER PRIMARY KEY AUTOINCREMENT, nguoi TEXT NOT NULL, module TEXT NOT NULL, ma_nguoi TEXT NOT NULL, noi_gui TEXT NOT NULL, noi_dung TEXT NOT NULL, luc_toi INTEGER NOT NULL, lap TEXT NOT NULL, luc INTEGER NOT NULL, viec TEXT NOT NULL DEFAULT '');
             INSERT INTO hen (nguoi, module, ma_nguoi, noi_gui, noi_dung, luc_toi, lap, luc) VALUES ('A', 'kenh', 'a', 'a', 'họp', {t}, '', 1), ('A', 'kenh', 'a', 'a', 'tập', {t} + 60, 'ngay', 1);"
        ))
        .expect("kho cũ");
        let ds = k.cac_hen("A").expect("nâng cấp");
        assert_eq!(ds.iter().map(|h| (h.gio_hen(), h.truoc.as_str())).collect::<Vec<_>>(), [(t, "0"), (t + 60, "0")]);
        assert_eq!(quet(&k, t - 2 * 3600, t + 600), cap(&[("16:00", "⏰ Đến giờ: họp"), ("16:01", "⏰ Đến giờ: tập")]));
        let ds = k.cac_hen("A").expect("đọc");
        assert_eq!((ds.len(), ds[0].luc_toi, ds[0].gio_hen()), (1, t + 60 + 86_400, t + 60 + 86_400));
    }
}
