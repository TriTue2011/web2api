//! Nhắc hẹn. AI chỉ đưa giờ, nội dung và cách lặp; code tính giờ theo giờ nhà, giữ đích là đúng người và đúng nơi đã nhắn tin tạo
//! nhắc, và đến giờ gửi nguyên nội dung đã lưu, không hỏi lại AI — chữ cài từ trước không được thành việc làm lúc không ai xem.

use std::collections::BTreeMap;

use chrono::{Datelike, Duration as Khoang, NaiveDate, NaiveDateTime, TimeZone};
use serde_json::{Map, Value};

use super::giao_thuc::ta_trang_thai;
use super::kho::{Hen, Kho};
use super::{Kq, NHA, TroLy, ViecRo, ket_qua_ngoai, loi_ngoai};
use crate::module_rust::cong_nha::CongNha;
use crate::module_rust::sach;
use crate::rieng_tu::che::an_bi_mat;
use crate::thoi_gian::unix_now_secs;

/// Đặt sớm nhất ngần này giây sau bây giờ, xa nhất ngần này ngày.
const SOM_NHAT: i64 = 60;
const XA_NHAT_NGAY: i64 = 366;
/// Tới hạn mà trễ quá ngần này (máy tắt, mất kết nối) thì bỏ lần đó; trễ quá mức nhỏ thì báo trễ bao lâu. Việc hẹn giờ (bật bình
/// nóng lạnh 6:00…) trễ lâu thì làm cũng vô ích hoặc có hại: ngưỡng riêng, ngắn hơn, và bỏ thì báo người đặt.
const TRE_BO: i64 = 6 * 3600;
const TRE_BO_VIEC: i64 = 15 * 60;
const TRE_BAO: i64 = 300;
const NOI_DUNG_DAI: usize = 300;
/// Khuôn đóng của thứ trong tuần; vị trí + 1 là số thứ ISO (thứ Hai = 1).
const THU: [&str; 7] = ["T2", "T3", "T4", "T5", "T6", "T7", "CN"];
const MAU_LAP: &str = "\"lap\" phải là \"ngay\", danh sách thứ như [\"T2\",\"T6\",\"CN\"], hoặc {\"ngay_thang\": 1–31}; bỏ trống là một lần";

/// Cách lặp. Chu kỳ ngắn nhất là một ngày.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Lap {
    Mot,
    Ngay,
    Tuan(Vec<u32>),
    Thang(u32),
}

fn doc_lap(v: Option<&Value>) -> Result<Lap, String> {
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

/// Dạng lưu trong kho.
pub(super) fn ma(lap: &Lap) -> String {
    match lap {
        Lap::Mot => String::new(),
        Lap::Ngay => "ngay".into(),
        Lap::Tuan(t) => format!("tuan:{}", t.iter().map(u32::to_string).collect::<Vec<_>>().join(",")),
        Lap::Thang(n) => format!("thang:{n}"),
    }
}

pub(super) fn tu_ma(s: &str) -> Lap {
    match s.split_once(':') {
        _ if s == "ngay" => Lap::Ngay,
        Some(("tuan", t)) => Lap::Tuan(t.split(',').filter_map(|x| x.parse().ok()).filter(|x| (1..=7).contains(x)).collect()),
        Some(("thang", n)) => n.parse().ok().filter(|n| (1..=31).contains(n)).map_or(Lap::Mot, Lap::Thang),
        _ => Lap::Mot,
    }
}

pub(super) fn ta_lap(lap: &Lap) -> String {
    match lap {
        Lap::Mot => "một lần".into(),
        Lap::Ngay => "mỗi ngày".into(),
        Lap::Tuan(t) => format!("{} hằng tuần", t.iter().filter_map(|x| THU.get(*x as usize - 1)).copied().collect::<Vec<_>>().join(", ")),
        Lap::Thang(n) => format!("ngày {n} hằng tháng"),
    }
}

pub(super) fn ta_gio(t: i64) -> String {
    NHA.timestamp_opt(t, 0).single().map_or_else(|| t.to_string(), |d| d.format("%H:%M %d/%m/%Y").to_string())
}

fn ngay_cuoi_thang(d: NaiveDate) -> u32 {
    let (n, t) = if d.month() == 12 { (d.year() + 1, 1) } else { (d.year(), d.month() + 1) };
    NaiveDate::from_ymd_opt(n, t, 1).and_then(|x| x.pred_opt()).map_or(28, |x| x.day())
}

fn khop(lap: &Lap, d: NaiveDate) -> bool {
    match lap {
        Lap::Mot | Lap::Ngay => true,
        Lap::Tuan(t) => t.contains(&d.weekday().number_from_monday()),
        Lap::Thang(n) => d.day() == (*n).min(ngay_cuoi_thang(d)),
    }
}

/// Lần kế tiếp sau cả `moc` (lần vừa tới) lẫn `sau`, cùng giờ phút với `moc` theo giờ nhà. `None`: nhắc một lần.
pub(super) fn ke_tiep(lap: &Lap, moc: i64, sau: i64) -> Option<i64> {
    if *lap == Lap::Mot {
        return None;
    }
    let goc = NHA.timestamp_opt(moc, 0).single()?.naive_local();
    (1..=400).find_map(|i| {
        let ngay = goc.date() + Khoang::days(i);
        let t = NHA.from_local_datetime(&ngay.and_time(goc.time())).single()?.timestamp();
        (t > sau && khop(lap, ngay)).then_some(t)
    })
}

/// Đọc một nhắc AI đưa: (lúc tới lần đầu, cách lặp, nội dung). Trường nào khác (nơi gửi, người nhận…) đều bỏ qua: đích không lấy từ
/// chữ của AI.
pub(super) fn doc_hen(o: &Map<String, Value>, bay_gio: i64) -> Result<(i64, Lap, String), String> {
    let noi_dung = o.get("noi_dung").and_then(Value::as_str).map(|s| sach(&an_bi_mat(s).replace(['\n', '\r'], " "), NOI_DUNG_DAI)).unwrap_or_default();
    if noi_dung.trim().is_empty() {
        return Err("thiếu \"noi_dung\"".into());
    }
    let lap = doc_lap(o.get("lap"))?;
    let luc = if let Some(p) = o.get("sau_phut").and_then(|v| v.as_i64().or_else(|| v.as_str()?.trim().parse().ok())) {
        bay_gio + p.max(0) * 60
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

/// Dòng hệ thống báo cho người dùng — viết từ giờ code đã tính, để AI hiểu sai giờ thì người dùng thấy ngay.
pub(super) fn dong_hen(id: i64, luc: i64, lap: &Lap, noi_dung: &str, tu_lam: bool) -> String {
    format!("⏰ Đã hẹn ({}{id}) lúc {}, {}{}: {noi_dung}", super::giao_thuc::MA_HEN, ta_gio(luc), ta_lap(lap), if tu_lam { ", tới giờ tự làm" } else { "" })
}

/// Một lần tới hạn phải làm gì.
#[derive(Debug, PartialEq)]
pub(super) enum Toi {
    /// Gửi câu này.
    Bao(String),
    /// Làm việc đã lưu; chuỗi là ghi chú trễ (rỗng khi đúng giờ).
    Lam(String),
}

/// Các nhắc tới hạn kèm việc phải làm. Lần kế đã ghi (hoặc dòng đã xoá) TRƯỚC khi trả: hỏng giữa chừng thì mất một lần nhắc, không
/// bao giờ nhắc hai lần. `con_quyen`: `Some(false)` (bị gỡ khỏi sổ, vai không còn khớp) thì xoá nhắc; `None` (chưa đọc được sổ) thì
/// để nguyên, phút sau xét lại — một lần đọc lỗi không được xoá mất nhắc lặp.
pub(super) fn den_han(kho: &Kho, bay_gio: i64, con_quyen: impl Fn(&Hen) -> Option<bool>) -> Vec<(Hen, Toi)> {
    let mut ra = Vec::new();
    for h in kho.hen_den(bay_gio).unwrap_or_default() {
        match con_quyen(&h) {
            None => continue,
            Some(false) => {
                let _ = kho.doi_hen(h.id, h.luc_toi, None);
                continue;
            }
            Some(true) => {}
        }
        if !kho.doi_hen(h.id, h.luc_toi, ke_tiep(&tu_ma(&h.lap), h.luc_toi, bay_gio)).unwrap_or(false) {
            continue;
        }
        let tre = bay_gio - h.luc_toi;
        let ghi_tre = if tre > TRE_BAO { format!(" (trễ {} phút)", tre / 60) } else { String::new() };
        let toi = match (h.viec.is_empty(), tre) {
            (true, t) if t > TRE_BO => {
                tracing::warn!(tre_phut = t / 60, "tro-ly: bỏ một lần nhắc vì quá trễ");
                continue;
            }
            (true, _) => Toi::Bao(format!("⏰ Nhắc: {}{ghi_tre}", h.noi_dung)),
            (false, t) if t > TRE_BO_VIEC => Toi::Bao(format!("⏰ Bỏ việc hẹn «{}» vì đã trễ {} phút, không làm nữa.", h.noi_dung, t / 60)),
            (false, _) => Toi::Lam(ghi_tre),
        };
        ra.push((h, toi));
    }
    ra
}

impl TroLy {
    /// Gửi các nhắc tới hạn. Vai tra lại từ sổ kênh vào ngay lúc gửi, không dùng vai lúc tạo.
    pub(super) async fn chay_hen(&self, nha: &CongNha) {
        let viec = den_han(&self.kho, unix_now_secs(), |h| {
            let vai = nha.vai(&h.module, &h.ma_nguoi).map_err(|e| tracing::warn!(loi = %e, "tro-ly: chưa đọc được sổ kênh vào, nhắc để phút sau")).ok()?;
            Some(self.nguoi(&h.module, &h.ma_nguoi, &vai).is_some_and(|ng| ng.khoa == h.nguoi))
        });
        // Một đích treo (máy ngoài, module chậm) không được làm trễ việc của đích khác tới mức bị bỏ: mỗi đích một hàng riêng, cùng
        // một đích thì giữ thứ tự.
        let mut hang: BTreeMap<String, Vec<(Hen, Toi)>> = BTreeMap::new();
        for (h, toi) in viec {
            let dich = doc_viec(&h).map_or_else(|| h.nguoi.clone(), |v| v.0);
            hang.entry(dich).or_default().push((h, toi));
        }
        let chay: Vec<_> = hang
            .into_values()
            .map(|ds| async move {
                for (h, toi) in ds {
                    let chu = match toi {
                        Toi::Bao(c) => c,
                        Toi::Lam(tre) => self.lam_hen(nha, &h).await + &tre,
                    };
                    if let Err(e) = nha.gui_nguoi(&h.module, &h.noi_gui, &h.ma_nguoi, &chu).await {
                        tracing::warn!(loi = %e, "tro-ly: chưa gửi được nhắc hẹn");
                    }
                }
            })
            .collect();
        futures_util::future::join_all(chay).await;
    }
}

fn doc_viec(h: &Hen) -> Option<ViecRo> {
    serde_json::from_str::<(String, String, Map<String, Value>)>(&h.viec).ok()
}

impl TroLy {
    /// Việc hẹn giờ: làm qua `lam()` như một lượt nhắn — vai dựng lại từ sổ ngay lúc này, việc nguy hiểm vẫn vào hàng duyệt.
    async fn lam_hen(&self, nha: &CongNha, h: &Hen) -> String {
        let ro = doc_viec(h);
        let ng = nha.vai(&h.module, &h.ma_nguoi).ok().and_then(|v| self.nguoi(&h.module, &h.ma_nguoi, &v));
        let (Some(ro), Some(ng)) = (ro, ng) else { return format!("⏰ Chưa làm được việc hẹn «{}»: việc đã lưu không đọc được", h.noi_dung) };
        let (_, ngoai) = self.nhan(nha, &ro).await;
        match self.lam(nha, &ng, &ro, &format!("(việc hẹn giờ) {}", h.noi_dung)).await {
            Kq::Xong(kq, None) => format!("⏰ Đã làm theo hẹn: {}{}", h.noi_dung, ket_qua_ngoai(&kq, ngoai)),
            Kq::Xong(_, Some(cu)) => format!("⏰ Đã gửi lệnh theo hẹn «{}» nhưng đọc lại thì vẫn là «{}»", h.noi_dung, ta_trang_thai(&cu, 80)),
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

    fn tam(ten: &str) -> Kho {
        let p = std::env::temp_dir().join(format!("w2a-tro-ly-hen-{ten}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&p);
        Kho::moi(&p)
    }

    fn hen(nguoi: &str, ma: &str, luc_toi: i64, lap: &str) -> Hen {
        Hen { id: 0, nguoi: nguoi.into(), module: "kenh".into(), ma_nguoi: ma.into(), noi_gui: ma.into(), noi_dung: format!("việc của {ma}"), luc_toi, lap: lap.into(), viec: String::new() }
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
            json!({"luc": "2028-12-25 18:00", "noi_dung": "quá xa"}),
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
        // Ngày 31 trong tháng hai: ngày cuối tháng.
        assert_eq!(ke_tiep(&Lap::Thang(31), gio("2027-01-31 08:00"), gio("2027-01-31 08:00")), Some(gio("2027-02-28 08:00")));
        for l in [Lap::Mot, Lap::Ngay, Lap::Tuan(vec![2, 7]), Lap::Thang(15)] {
            assert_eq!(tu_ma(&ma(&l)), l);
        }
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
        assert!(den_han(&k, t + 30, |_| None).is_empty());
        assert_eq!(k.cac_hen("B").expect("đọc")[0].2, t, "một lần đọc lỗi không làm mất hay dời nhắc");
        let ra = den_han(&k, t + 30, |h| Some(h.nguoi != "C"));
        let gui: Vec<(String, String, Toi)> = ra.into_iter().map(|(h, c)| (h.nguoi, h.noi_gui, c)).collect();
        assert_eq!(gui, vec![("A".into(), "a".into(), Toi::Bao("⏰ Nhắc: việc của a".into())), ("B".into(), "b".into(), Toi::Bao("⏰ Nhắc: việc của b".into()))]);
        assert!(den_han(&k, t + 90, |_| Some(true)).is_empty(), "không nhắc hai lần");
        // Hai vòng nền cùng đọc thấy một lần nhắc: chỉ vòng dời được mốc mới được làm.
        let b = k.cac_hen("B").expect("đọc")[0].clone();
        assert!(!k.doi_hen(b.0, t, Some(t + 172_800)).expect("ghi"), "mốc cũ đã có vòng khác nhận");
        assert!(!k.doi_hen(b.0, t, None).expect("ghi"));
        assert_eq!(k.cac_hen("A").expect("đọc").len(), 1, "nhắc một lần đã gửi thì xoá, còn nhắc sau");
        assert_eq!(k.cac_hen("B").expect("đọc")[0].2, t + 86_400, "nhắc lặp dời sang ngày sau");
        assert!(k.cac_hen("C").expect("đọc").is_empty(), "mất quyền thì xoá");
        let ra = den_han(&k, t + 3600 + 600, |_| Some(true));
        assert!(ra.len() == 1 && matches!(&ra[0].1, Toi::Bao(c) if c.ends_with("(trễ 10 phút)")), "{ra:?}");
        // Trễ quá lâu: bỏ lần đó, nhắc lặp vẫn còn.
        assert!(den_han(&k, t + 86_400 + TRE_BO + 60, |_| Some(true)).is_empty());
        assert_eq!(k.cac_hen("B").expect("đọc").len(), 1);
        // Việc hẹn: đúng giờ thì làm (kèm ghi chú trễ nhỏ); trễ quá ngưỡng việc thì không làm, báo người đặt.
        let viec = |luc: i64| Hen { viec: r#"["nha.den","tat",{}]"#.into(), ..hen("E", "e", luc, "") };
        for h in [viec(t), viec(t + 1)] {
            k.them_hen(&h, t).expect("ghi");
        }
        let ra = den_han(&k, t + 6 * 60, |_| Some(true));
        assert_eq!(ra.iter().map(|x| &x.1).collect::<Vec<_>>(), vec![&Toi::Lam(" (trễ 6 phút)".into()), &Toi::Lam(" (trễ 5 phút)".into())]);
        k.them_hen(&viec(t), t).expect("ghi");
        let ra = den_han(&k, t + TRE_BO_VIEC + 60, |_| Some(true));
        assert!(ra.len() == 1 && matches!(&ra[0].1, Toi::Bao(c) if c.contains("Bỏ việc hẹn")), "{ra:?}");
        // Trần mỗi người; xoá hết là xoá cả nhắc.
        for i in 0..super::super::kho::HEN_MOI_NGUOI {
            assert!(k.them_hen(&hen("D", "d", t + i, ""), t).expect("ghi").is_some());
        }
        assert_eq!(k.them_hen(&hen("D", "d", t, ""), t).expect("ghi"), None);
        k.xoa_het("D").expect("xoá");
        assert!(k.cac_hen("D").expect("đọc").is_empty());
    }
}
