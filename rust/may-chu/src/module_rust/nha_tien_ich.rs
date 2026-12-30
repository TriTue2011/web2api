//! nha-tien-ich — kịch bản nhiều thiết bị, cảnh báo không dội, canh mất điện, hỏi có người ở nhà, tìm thiết bị mất kết nối.
//!
//! Bản Python không nối vào lõi nên không đọc được thiết bị nào và không gửi được tin nào. Bản này đi qua [`CongNha`]:
//! - kịch bản kiểm từng bước lúc định nghĩa và lúc chạy, theo đúng mức rủi ro của lõi thay vì bảng miền thiết bị riêng; bước nào
//!   cần người xác nhận thì không bao giờ tự chạy, và kịch bản không gọi được kịch bản;
//! - cảnh báo và tin mất điện gửi thật tới các nơi nhận báo tin; gửi hỏng (mất điện kéo theo mất mạng) thì giữ lại gửi sau;
//! - «vắng nhà» chỉ khi cảm biến hiện diện nói vậy; cảm biến chuyển động im thì là không rõ, vì người ngồi yên cũng im.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::net::SocketAddr;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use super::cong_nha::CongNha;
use super::kho_tep::KhoTep;
use super::{BoiCanh, BoxFuture, ModuleRust, dia_chi_ip_nha, nut, sach};
use crate::quan_tri::thiet_bi::NguonThucThe;
use crate::quan_tri::tien_ich::bo_dau;
use crate::thoi_gian::{ghi_iso_utc_secs, unix_now_secs};

const NHA: chrono_tz::Tz = chrono_tz::Asia::Ho_Chi_Minh;
const NHIP_UPS: Duration = Duration::from_secs(5);
const KICH_BAN_TOI_DA: usize = 100;
const BUOC_TOI_DA: usize = 30;
const CANH_BAO_TOI_DA: usize = 300;
const LICH_SU_TOI_DA: usize = 200;
const HANG_DOI_TOI_DA: usize = 50;
/// Tin chưa gửi được thì thử lại sau chừng này, quá hạn giữ thì bỏ.
const GUI_LAI: Duration = Duration::from_secs(60);
const GIU_TIN: i64 = 24 * 3600;
/// Vấn đề còn đó thì nhắc lại thưa dần.
const NHIP_NHAC: [i64; 5] = [5 * 60, 30 * 60, 3600, 6 * 3600, 24 * 3600];
const MUC_DO: [(&str, &str); 4] = [("thap", "ℹ️"), ("trung_binh", "🔔"), ("cao", "⚠️"), ("khan_cap", "🚨")];

#[derive(Serialize, Deserialize, Clone, PartialEq)]
struct Buoc {
    thiet_bi: String,
    viec: String,
    #[serde(default)]
    tham_so: Map<String, Value>,
}

#[derive(Serialize, Deserialize, Clone, PartialEq)]
struct KichBan {
    ten: String,
    buoc: Vec<Buoc>,
    #[serde(default)]
    lan_cuoi: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, PartialEq)]
struct CanhBao {
    thiet_bi: String,
    loai: String,
    muc: usize,
    noi_dung: String,
    tu: i64,
    luc_bao: i64,
    lan_nhac: usize,
    so_lan: u32,
}

#[derive(Serialize, Deserialize, Clone, PartialEq)]
struct Tin {
    luc: i64,
    van_ban: String,
    #[serde(default)]
    muc: usize,
    #[serde(default = "khoa_tin_cu")]
    khoa: Option<String>,
}

/// Tin trước khi có khoá không xác định được sự cố; tin UPS mới ghi rõ `null`.
fn khoa_tin_cu() -> Option<String> {
    Some(String::new())
}

impl Tin {
    fn noi_dung_gui(&self, luc: i64) -> String {
        let mut chu = self.van_ban.clone();
        if self.khoa.as_deref() == Some("") {
            chu.push_str(" (tin cũ, sự cố có thể đã kết thúc)");
        }
        if luc - self.luc >= 120 {
            chu.push_str(&format!(" (tin lúc {}, gửi trễ)", gio(self.luc)));
        }
        chu
    }
}

#[derive(Serialize, Deserialize, Default, Clone, PartialEq)]
#[serde(default)]
struct Kho {
    kich_ban: BTreeMap<String, KichBan>,
    canh_bao: BTreeMap<String, CanhBao>,
    lich_su: Vec<Tin>,
    hang_doi: Vec<Tin>,
    dien: nut::So,
}

#[cfg(test)]
#[test]
fn tin_cu_khong_co_khoa_phai_noi_ro_su_co_co_the_da_het() {
    let cu = json!({"luc": 100, "van_ban": "Sàn ướt"});
    let mut kho: Kho = serde_json::from_value(json!({"hang_doi": [cu], "lich_su": [cu]})).unwrap();
    let khoa = "Bếp\u{1f}rò nước";
    kho.hang_doi.retain(|t| t.khoa.as_deref() != Some(khoa));
    let kho: Kho = serde_json::from_value(serde_json::to_value(kho).unwrap()).unwrap();
    assert_eq!(kho.hang_doi.len(), 1);
    assert!(kho.hang_doi.contains(&kho.lich_su[0]));
    assert_eq!(kho.hang_doi[0].noi_dung_gui(110), "Sàn ướt (tin cũ, sự cố có thể đã kết thúc)");
    let ups = Tin { luc: 100, van_ban: "Mất điện".into(), khoa: None, muc: 3 };
    let ups: Tin = serde_json::from_value(serde_json::to_value(ups).unwrap()).unwrap();
    assert_eq!(ups.noi_dung_gui(110), "Mất điện");
}

/// Mã gọn của một tên: «Đi ngủ» thành «di-ngu».
fn ma(ten: &str) -> String {
    let chu: String = bo_dau(ten).chars().map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_lowercase() } else { '-' }).collect();
    chu.split('-').filter(|s| !s.is_empty()).collect::<Vec<_>>().join("-")
}

/// Mỗi dòng (hoặc mỗi đoạn ngăn bằng «|») một bước: `mã_thiết_bị hành_động tên=giá trị; tên=giá trị`.
fn tach_buoc(s: &str) -> Result<Vec<Buoc>, String> {
    let mut ra = Vec::new();
    for (i, d) in s.split(['\n', '|']).map(str::trim).filter(|d| !d.is_empty()).enumerate() {
        let sai = |v: &str| format!("Bước {}: {v}.", i + 1);
        let (thiet_bi, con) = d.split_once(char::is_whitespace).ok_or_else(|| sai("cần cả mã thiết bị và hành động"))?;
        let (viec, con) = con.trim_start().split_once(char::is_whitespace).unwrap_or((con.trim_start(), ""));
        let mut tham_so = Map::new();
        for c in con.split(';').map(str::trim).filter(|c| !c.is_empty()) {
            let (k, v) = c.split_once('=').ok_or_else(|| sai("tham số phải dạng tên=giá trị, ngăn nhau bằng dấu chấm phẩy"))?;
            // Số, đúng/sai và chữ trong ngoặc kép hiểu theo JSON; còn lại là chữ.
            let v = v.trim();
            let v = serde_json::from_str::<Value>(v).ok().filter(|v| v.is_number() || v.is_boolean() || v.is_string()).unwrap_or_else(|| json!(v));
            tham_so.insert(k.trim().to_string(), v);
        }
        ra.push(Buoc { thiet_bi: thiet_bi.into(), viec: viec.into(), tham_so });
    }
    match ra.len() {
        0 => Err("Kịch bản cần ít nhất một bước.".into()),
        n if n > BUOC_TOI_DA => Err(format!("Kịch bản dài quá {BUOC_TOI_DA} bước.")),
        _ => Ok(ra),
    }
}

/// Quyết định của một lần báo.
enum Bao {
    Gui,
    /// Đã báo rồi: im, còn chừng này giây nữa mới nhắc.
    Gom(i64),
}

impl Kho {
    fn bao(&mut self, thiet_bi: &str, loai: &str, muc: usize, noi_dung: &str, luc: i64) -> Bao {
        let khoa = format!("{thiet_bi}\u{1f}{loai}");
        if let Some(c) = self.canh_bao.get_mut(&khoa) {
            let nghi = NHIP_NHAC[c.lan_nhac.min(NHIP_NHAC.len() - 1)];
            let con = c.luc_bao + nghi - luc;
            c.so_lan = c.so_lan.saturating_add(1);
            c.noi_dung = noi_dung.into();
            // Nặng lên thì báo ngay, không chờ nhịp.
            if con > 0 && muc <= c.muc {
                return Bao::Gom(con);
            }
            c.lan_nhac = if muc > c.muc { 0 } else { c.lan_nhac + 1 };
            (c.muc, c.luc_bao) = (muc, luc);
        } else {
            if self.canh_bao.len() >= CANH_BAO_TOI_DA
                && let Some(cu) = self.canh_bao.iter().min_by_key(|(_, c)| c.luc_bao).map(|(k, _)| k.clone())
            {
                self.canh_bao.remove(&cu);
            }
            let moi = CanhBao {
                thiet_bi: thiet_bi.into(),
                loai: loai.into(),
                muc,
                noi_dung: noi_dung.into(),
                tu: luc,
                luc_bao: luc,
                lan_nhac: 0,
                so_lan: 1,
            };
            self.canh_bao.insert(khoa, moi);
        }
        Bao::Gui
    }

    /// Phải đủ chỗ cho cả lượt, không bỏ tin đã hẹn gửi.
    fn du_cho(&self, so_tin: usize) -> Result<(), String> {
        if self.hang_doi.len() + so_tin > HANG_DOI_TOI_DA {
            return Err("Hàng đợi tin báo đã đầy.".into());
        }
        Ok(())
    }

    fn xep(&mut self, van_ban: String, luc: i64, khoa: Option<String>, muc: usize) {
        let tin = Tin { luc, van_ban, khoa, muc };
        self.lich_su.push(tin.clone());
        self.hang_doi.push(tin);
        let thua = self.lich_su.len().saturating_sub(LICH_SU_TOI_DA);
        self.lich_su.drain(..thua);
    }
}

struct Than {
    id: String,
    tien_to: String,
    nha: CongNha,
    nut: Option<(String, SocketAddr)>,
    kho: KhoTep<Kho>,
    /// Mẫu đọc gần nhất và kết quả kiểm sức khoẻ sau khi lưu.
    ups: Mutex<Option<((i64, Result<nut::Bien, String>), Result<(), String>)>>,
    dang_chay: Mutex<BTreeSet<String>>,
    dang_gui: tokio::sync::Mutex<()>,
}

struct NhaTienIch(Arc<Than>);

pub(super) fn dung(bc: &BoiCanh<'_>) -> Result<Arc<dyn ModuleRust>, String> {
    if !bc.dung("hang_rao_bat", true)? {
        return Err("Bản này luôn bật hàng rào an toàn. Hãy để «Bật hàng rào an toàn» là 1.".into());
    }
    let nut = match bc.chu("nut") {
        "" => None,
        s => {
            let (ups, may) = s.split_once('@').ok_or("Địa chỉ NUT phải dạng ups@192.168.1.10 hoặc ups@192.168.1.10:3493.")?;
            if !nut::ten_ups_hop_le(ups) {
                return Err("Tên bộ lưu điện chỉ gồm chữ, số, dấu chấm, gạch.".into());
            }
            Some((ups.to_string(), dia_chi_ip_nha(may, 3493, bc.cho_phep_loopback)?))
        }
    };
    let than = Than {
        id: bc.id.into(),
        tien_to: bc.tien_to.into(),
        nha: bc.nha.clone().ok_or("Module này phải chạy trong máy chủ.")?,
        nut,
        kho: KhoTep::moi(bc.thu_muc.join("du_lieu.json")),
        ups: Mutex::new(None),
        dang_chay: Mutex::new(BTreeSet::new()),
        dang_gui: tokio::sync::Mutex::new(()),
    };
    Ok(Arc::new(NhaTienIch(Arc::new(than))))
}

fn khoa<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Bỏ dấu «đang chạy» kể cả khi kịch bản hỏng giữa chừng.
struct DangChay<'a>(&'a Than, String);

impl Drop for DangChay<'_> {
    fn drop(&mut self) {
        khoa(&self.0.dang_chay).remove(&self.1);
    }
}

fn ten_cua(m: &Map<String, Value>) -> String {
    let chu = |k: &str| m.get(k).and_then(Value::as_str).unwrap_or("");
    format!("{} ({})", sach(chu("ten"), 80), chu("id"))
}

fn mat_ket_noi(m: &Map<String, Value>) -> bool {
    m.get("trang_thai").is_some_and(|t| t["mat_ket_noi"] == true)
}

/// `Some(true)` có người, `Some(false)` vắng, `None` không rõ; kèm tên các cảm biến đang báo có người.
fn co_nguoi(ds: &[Map<String, Value>]) -> (Option<bool>, Vec<String>) {
    let (mut co, mut vang, mut ho) = (Vec::new(), 0, 0);
    for m in ds {
        let tt = &m["trang_thai"];
        let lop = m["thuoc_tinh"]["device_class"].as_str().unwrap_or("");
        let (bat, tat, chac) = match (m["loai"].as_str().unwrap_or(""), lop) {
            ("person", _) => ("home", "not_home", true),
            ("binary_sensor", "presence" | "occupancy") => ("on", "off", true),
            ("binary_sensor", "motion") => ("on", "off", false),
            _ => continue,
        };
        match tt["gia_tri"].as_str().filter(|_| tt["hop_le"] == true) {
            Some(g) if g == bat => co.push(ten_cua(m)),
            // Người ở một vùng khác (nơi làm việc) cũng là không ở nhà.
            Some(g) if chac && (g == tat || bat == "home") => vang += 1,
            _ if chac => ho += 1,
            _ => {}
        }
    }
    let kq = if !co.is_empty() {
        Some(true)
    } else if vang > 0 && ho == 0 {
        Some(false)
    } else {
        None
    };
    (kq, co)
}

impl Than {
    /// Gửi các tin đang chờ, cũ trước. Dừng ở tin đầu tiên gửi hỏng.
    async fn day_hang_doi(&self) -> Result<(), String> {
        let _giu = self.dang_gui.lock().await;
        loop {
            let luc = unix_now_secs();
            let dau = self.kho.sua(|k| {
                k.hang_doi.retain(|t| luc - t.luc < GIU_TIN);
                k.hang_doi.first().cloned()
            })?;
            let Some(tin) = dau else { return Ok(()) };
            self.nha.bao(&self.id, &tin.noi_dung_gui(luc)).await?;
            self.kho.sua(|k| {
                if let Some(i) = k.hang_doi.iter().position(|t| *t == tin) {
                    k.hang_doi.remove(i);
                }
            })?;
        }
    }

    async fn canh(&self) {
        let mut thu_luc: Option<Instant> = None;
        // Còn việc phải thử nhanh: chỉ tắt khi gửi hết hàng và không còn lô chưa lưu.
        let mut thu_nhanh = false;
        let mut theo_doi = None;
        let mut cho_ghi = VecDeque::new();
        loop {
            let mut co_tin = false;
            let mut vet_khong_tien = false;
            if let Some((ups, may)) = &self.nut {
                let kq = nut::doc(ups, *may).await;
                let luc = unix_now_secs();
                if theo_doi.is_none() {
                    theo_doi = self.kho.doc().ok().map(|k| k.dien);
                }
                if let Some(dien) = &mut theo_doi {
                    let tin = nut::buoc(dien, kq.as_ref().ok(), luc, NHA);
                    // Chỉ cần giữ trạng thái mới nhất giữa hai lô có tin.
                    if cho_ghi.back().is_some_and(|(_, cu, _): &(nut::So, Vec<String>, i64)| cu.is_empty()) {
                        cho_ghi.pop_back();
                    }
                    cho_ghi.push_back((dien.clone(), tin, luc));
                }
                let mut da_vet = false;
                loop {
                    let moi = self.kho.sua(|k| {
                        let Some((dien, tin, khi)) = cho_ghi.front() else { return Ok(false) };
                        k.du_cho(tin.len())?;
                        k.dien = dien.clone();
                        for t in tin {
                            k.xep(t.clone(), *khi, None, 3);
                        }
                        Ok::<_, String>(!tin.is_empty())
                    });
                    match moi {
                        Ok(Ok(co)) => {
                            cho_ghi.pop_front();
                            co_tin |= co;
                            if !cho_ghi.is_empty() {
                                continue;
                            }
                        }
                        Ok(Err(_))
                            if !da_vet
                                && (thu_nhanh
                                    || !cho_ghi.is_empty()
                                    || thu_luc.is_none_or(|t| t.elapsed() >= GUI_LAI)) =>
                        {
                            da_vet = true;
                            // Lô đầu chưa lưu được là còn việc phải thử nhanh ở các vòng sau.
                            thu_nhanh = true;
                            let truoc = self.kho.doc().map(|k| k.hang_doi.len()).unwrap_or(0);
                            if let Err(e) = self.day_hang_doi().await {
                                tracing::warn!(module = %self.id, loi = %e, "chưa gửi được tin báo, sẽ thử lại");
                            }
                            // Gửi được một phần thì hàng đã có chỗ: thử lưu lô đầu ngay.
                            // Gửi hỏng không tiến triển thì giữ nguyên trạng thái thử nhanh
                            // và mốc hẹn, vòng sau thử lại sau NHIP_UPS thay vì chờ GUI_LAI.
                            let sau = self.kho.doc().map(|k| k.hang_doi.len()).unwrap_or(0);
                            if sau < truoc {
                                thu_luc = None;
                            } else {
                                vet_khong_tien = true;
                            }
                            continue;
                        }
                        Ok(Err(_)) | Err(_) => {}
                    }
                    let suc_khoe = if theo_doi.is_none() || !cho_ghi.is_empty() {
                        Err("chưa lưu được trạng thái và tin báo vào kho".into())
                    } else {
                        kq.as_ref().map(|_| ()).map_err(Clone::clone)
                    };
                    *khoa(&self.ups) = Some(((luc, kq), suc_khoe));
                    break;
                }
            }
            let mut gui_duoc = false;
            let mut tien = false;
            thu_nhanh |= co_tin || !cho_ghi.is_empty();
            // Vừa vét hỏng không tiến triển trong vòng này thì không gửi lại ngay;
            // nghỉ NHIP_UPS ở cuối vòng rồi vòng sau thử tiếp khi còn thử nhanh.
            if !vet_khong_tien
                && (thu_nhanh || thu_luc.is_none_or(|t| t.elapsed() >= GUI_LAI))
            {
                let truoc = self.kho.doc().map(|k| k.hang_doi.len()).unwrap_or(0);
                match self.day_hang_doi().await {
                    Ok(()) => gui_duoc = true,
                    Err(e) => tracing::warn!(module = %self.id, loi = %e, "chưa gửi được tin báo, sẽ thử lại"),
                }
                let sau = self.kho.doc().map(|k| k.hang_doi.len()).unwrap_or(0);
                tien = sau < truoc;
                thu_nhanh |= tien;
                if gui_duoc && sau == 0 && cho_ghi.is_empty() {
                    // Thật sự rảnh mới tắt thử nhanh và hẹn GUI_LAI cho lượt sau.
                    thu_nhanh = false;
                    thu_luc = Some(Instant::now());
                } else if tien {
                    thu_luc = None;
                } else if !thu_nhanh {
                    thu_luc = Some(Instant::now());
                }
                // Gửi hỏng khi còn thử nhanh: giữ nguyên thu_luc, mẫu UPS rỗng
                // ở vòng sau không đóng được cổng thử lại.
            }
            // Vừa gửi được (kể cả một phần) mà còn lô chưa lưu thì lưu tiếp ngay.
            if !((gui_duoc || tien) && !cho_ghi.is_empty()) {
                tokio::time::sleep(NHIP_UPS).await;
            }
        }
    }

    async fn dinh_nghia(&self, ten: &str, cac_buoc: &str) -> Result<Value, String> {
        let (ten, buoc) = (sach(ten, 60), tach_buoc(cac_buoc)?);
        let m = ma(&ten);
        if m.is_empty() {
            return Err("Tên kịch bản cần có chữ hoặc số.".into());
        }
        let mut loi = Vec::new();
        for (i, b) in buoc.iter().enumerate() {
            if let Err(e) = self.kiem_buoc(b).await {
                loi.push(format!("bước {} ({}): {e}", i + 1, sach(&b.thiet_bi, 80)));
            }
        }
        if !loi.is_empty() {
            return Err(format!("Chưa lưu kịch bản. {}.", loi.join("; ")));
        }
        let so = buoc.len();
        self.kho.sua(|k| {
            if !k.kich_ban.contains_key(&m) && k.kich_ban.len() >= KICH_BAN_TOI_DA {
                return Err(format!("Đã có {KICH_BAN_TOI_DA} kịch bản, hãy xoá bớt."));
            }
            let thay = k.kich_ban.insert(m, KichBan { ten: ten.clone(), buoc, lan_cuoi: None }).is_some();
            Ok(json!({"ok": true, "ten": ten, "so_buoc": so, "thay_ban_cu": thay}))
        })?
    }

    async fn kiem_buoc(&self, b: &Buoc) -> Result<String, String> {
        if b.thiet_bi.split('.').next() == Some(self.tien_to.as_str()) {
            return Err("kịch bản không gọi được chính module này".into());
        }
        self.nha.kiem_lenh(&b.thiet_bi, &b.viec, &b.tham_so).await
    }

    fn tim(&self, ten: &str) -> Result<(String, KichBan), String> {
        let m = ma(ten);
        let kb = self.kho.sua(|k| k.kich_ban.get(&m).cloned())?;
        kb.map(|k| (m, k)).ok_or_else(|| "Không có kịch bản tên này.".into())
    }

    async fn xem_truoc(&self, ten: &str) -> Result<Value, String> {
        let (_, kb) = self.tim(ten)?;
        let mut ds = Vec::new();
        for b in &kb.buoc {
            let mut m = json!({"thiet_bi": b.thiet_bi, "viec": b.viec, "tham_so": b.tham_so});
            match self.kiem_buoc(b).await {
                Ok(t) => (m["ten"], m["chay_duoc"]) = (json!(t), json!(true)),
                Err(e) => (m["chay_duoc"], m["vi_sao"]) = (json!(false), json!(e)),
            }
            ds.push(m);
        }
        Ok(json!({"ok": true, "ten": kb.ten, "se_lam": ds, "lan_cuoi": kb.lan_cuoi}))
    }

    async fn chay(&self, nguoi: &str, ten: &str) -> Result<Value, String> {
        let (m, kb) = self.tim(ten)?;
        if !khoa(&self.dang_chay).insert(m.clone()) {
            return Err("Kịch bản này đang chạy.".into());
        }
        let _giu = DangChay(self, m.clone());
        let (mut ket_qua, mut hong) = (Vec::new(), Vec::new());
        for (i, b) in kb.buoc.iter().enumerate() {
            // Một thiết bị hỏng không làm bỏ các bước sau.
            let kq = match self.kiem_buoc(b).await {
                Ok(_) => self.nha.lam(nguoi, &b.thiet_bi, &b.viec, &b.tham_so).await.map(drop),
                Err(e) => Err(e),
            };
            let mut dong = json!({"thiet_bi": b.thiet_bi, "viec": b.viec, "ok": kq.is_ok()});
            if let Err(e) = kq {
                hong.push(format!("bước {} ({}): {}", i + 1, b.thiet_bi, e.trim_end_matches('.')));
                dong["loi"] = json!(e);
            }
            ket_qua.push(dong);
        }
        let duoc = kb.buoc.len() - hong.len();
        let tom = if hong.is_empty() { format!("Chạy đủ {duoc} bước") } else { format!("Chạy được {duoc}/{} bước; hỏng {}", kb.buoc.len(), hong.join("; ")) };
        let ghi = format!("{}: {tom}", gio(unix_now_secs()));
        self.kho.sua(|k| {
            if let Some(k) = k.kich_ban.get_mut(&m) {
                k.lan_cuoi = Some(sach(&ghi, 500));
            }
        })?;
        if duoc == 0 {
            return Err(format!("{tom}."));
        }
        Ok(json!({"ok": true, "thong_bao": tom, "that_bai": hong.len(), "ket_qua": ket_qua}))
    }

    async fn gui_canh_bao(&self, ts: &Map<String, Value>) -> Result<Value, String> {
        let chu = |k: &str, dai| sach(ts.get(k).and_then(Value::as_str).unwrap_or(""), dai);
        let (thiet_bi, loai, noi_dung) = (chu("thiet_bi", 120), chu("loai", 60), chu("noi_dung", 1000));
        let muc = MUC_DO.iter().position(|(m, _)| *m == chu("muc_do", 20)).ok_or("Mức độ không hợp lệ.")?;
        if thiet_bi.is_empty() || loai.is_empty() || noi_dung.is_empty() {
            return Err("Cần đủ thiết bị, loại và nội dung.".into());
        }
        let luc = unix_now_secs();
        let kq = self.kho.sua(|k| {
            // Khi đầy, thử trên bản sao để tin bị từ chối không đổi cảnh báo.
            if k.hang_doi.len() >= HANG_DOI_TOI_DA
                && matches!(k.clone().bao(&thiet_bi, &loai, muc, &noi_dung, luc), Bao::Gui)
            {
                k.du_cho(1)?;
            }
            let kq = k.bao(&thiet_bi, &loai, muc, &noi_dung, luc);
            if matches!(kq, Bao::Gui) {
                let khoa = format!("{thiet_bi}\u{1f}{loai}");
                k.xep(format!("{} {thiet_bi}: {noi_dung}", MUC_DO[muc].1), luc, Some(khoa), muc);
            }
            Ok::<_, String>(kq)
        })??;
        match kq {
            Bao::Gom(con) => Ok(json!({"ok": true, "trang_thai": "da_gom", "nhac_lai_sau_giay": con})),
            Bao::Gui => Ok(match self.day_hang_doi().await {
                Ok(()) => json!({"ok": true, "trang_thai": "da_gui"}),
                Err(e) => json!({"ok": true, "trang_thai": "cho_gui", "vi_sao": e, "ghi_chu": "Tin được giữ lại và gửi sau."}),
            }),
        }
    }

    async fn mat_ket_noi(&self) -> Result<Value, String> {
        let (ds, loi) = self.nha.thiet_bi().await?;
        let mut nhom: BTreeMap<&str, (usize, Vec<String>)> = BTreeMap::new();
        for m in &ds {
            let muc = nhom.entry(m["module"].as_str().unwrap_or("")).or_default();
            muc.0 += 1;
            if mat_ket_noi(m) {
                muc.1.push(ten_cua(m));
            }
        }
        let tong: usize = nhom.values().map(|(_, x)| x.len()).sum();
        let ra: Vec<Value> = nhom
            .into_iter()
            .filter(|(_, (_, mat))| !mat.is_empty())
            .map(|(module, (co, mat))| json!({"module": module, "mat": mat.len(), "tong": co, "thiet_bi": mat.into_iter().take(100).collect::<Vec<_>>()}))
            .collect();
        Ok(json!({"ok": true, "so_thiet_bi_mat": tong, "theo_module": ra, "module_khong_tra_loi": loi}))
    }

    async fn chan_doan(&self, id: &str) -> Result<Value, String> {
        let (ds, loi) = self.nha.thiet_bi().await?;
        let ra = |nguyen_nhan: &str, chi_tiet: String| Ok(json!({"ok": true, "nguyen_nhan": nguyen_nhan, "chi_tiet": chi_tiet}));
        let Some(m) = ds.iter().find(|m| m["id"] == id) else {
            if loi.is_empty() {
                return ra("khong_con", "Không có thiết bị mã này: đã bị xoá, đổi mã, hoặc module của nó chưa cài.".into());
            }
            return ra("module_khong_tra_loi", format!("Module {} không trả lời nên có thể thiết bị thuộc module đó.", loi.join(", ")));
        };
        if !mat_ket_noi(m) {
            let tt = &m["trang_thai"];
            let gt = tt["gia_tri"].as_str().map_or_else(|| tt["gia_tri"].to_string(), str::to_string);
            let cau = tt["loi"].as_str().map_or_else(|| format!("Thiết bị vẫn kết nối, đang báo «{}».", sach(&gt, 80)), |l| sach(l, 200));
            return ra(if tt["loi"].is_string() { "chua_co_so_lieu" } else { "van_ket_noi" }, cau);
        }
        let cung: Vec<_> = ds.iter().filter(|x| x["module"] == m["module"]).collect();
        let mat = cung.iter().filter(|x| mat_ket_noi(x)).count();
        let module = m["module"].as_str().unwrap_or("");
        // Gần như cả module cùng mất thì hỏng ở cầu nối, không phải ở thiết bị.
        if cung.len() >= 3 && mat * 5 >= cung.len() * 4 {
            return ra("ca_module_mat", format!("{mat}/{} thiết bị của {module} cùng mất: kiểm máy chủ hoặc cầu nối của {module} trước.", cung.len()));
        }
        ra("thiet_bi_mat", format!("Riêng thiết bị này mất kết nối ({mat}/{} thiết bị của {module} đang mất): kiểm nguồn điện, pin và sóng của nó.", cung.len()))
    }

    async fn thuc_hien(&self, nguoi: &str, muc: &str, viec: &str, ts: &Map<String, Value>) -> Result<Value, String> {
        let chu = |k: &str| ts.get(k).and_then(Value::as_str).unwrap_or("");
        match (muc, viec) {
            ("kich_ban", "dinh_nghia") => self.dinh_nghia(chu("ten"), chu("cac_buoc")).await,
            ("kich_ban", "xem_truoc") => self.xem_truoc(chu("ten")).await,
            ("kich_ban", "chay") => self.chay(nguoi, chu("ten")).await,
            ("kich_ban", "xoa") => {
                let (m, _) = self.tim(chu("ten"))?;
                self.kho.sua(|k| k.kich_ban.remove(&m))?;
                Ok(json!({"ok": true}))
            }
            ("kich_ban", "danh_sach") => self.kho.sua(|k| {
                let ds: Vec<Value> = k.kich_ban.values().map(|b| json!({"ten": b.ten, "so_buoc": b.buoc.len(), "lan_cuoi": b.lan_cuoi})).collect();
                json!({"ok": true, "kich_ban": ds})
            }),
            ("canh_bao", "gui") => self.gui_canh_bao(ts).await,
            ("canh_bao", "het") => {
                let khoa = format!("{}\u{1f}{}", sach(chu("thiet_bi"), 120), sach(chu("loai"), 60));
                let co = self.kho.sua(|k| {
                    k.hang_doi.retain(|t| t.khoa.as_ref() != Some(&khoa));
                    k.canh_bao.remove(&khoa).is_some()
                })?;
                Ok(json!({"ok": true, "dang_bao_truoc_do": co}))
            }
            ("canh_bao", "dang_bao") => self.kho.sua(|k| {
                let mot = |c: &CanhBao| json!({"thiet_bi": c.thiet_bi, "loai": c.loai, "muc_do": MUC_DO[c.muc.min(3)].0, "noi_dung": c.noi_dung,
                    "tu": gio(c.tu), "bao_lan_cuoi": gio(c.luc_bao), "so_lan": c.so_lan});
                json!({"ok": true, "dang_bao": k.canh_bao.values().map(mot).collect::<Vec<_>>()})
            }),
            ("canh_bao", "lich_su") => self.kho.sua(|k| {
                let mot = |t: &Tin| json!({"luc": gio(t.luc), "noi_dung": t.van_ban, "cho_gui": k.hang_doi.contains(t)});
                json!({"ok": true, "lich_su": k.lich_su.iter().rev().take(50).map(mot).collect::<Vec<_>>()})
            }),
            ("canh_bao", "xem_noi_nhan") => Ok(self.nha.xem_noi_nhan()),
            ("canh_bao", "dat_noi_nhan") => self.nha.dat_noi_nhan(chu("noi_nhan")),
            ("canh_bao", "gui_thu") => match self.nha.bao(&self.id, "🔔 Tin thử: nơi này sẽ nhận cảnh báo của nhà.").await {
                Ok(()) => Ok(json!({"ok": true})),
                Err(e) => Err(format!("Chưa gửi được: {}. Đặt nơi nhận bằng «dat_noi_nhan».", e.trim_end_matches('.'))),
            },
            ("ngoi_nha", "co_nguoi") => {
                let (ds, loi) = self.nha.thiet_bi().await?;
                let (kq, ai) = co_nguoi(&ds);
                let kq = kq.filter(|co| *co || loi.is_empty());
                let (ma, cau) = match kq {
                    Some(true) => ("co", "Có người ở nhà."),
                    Some(false) => ("vang", "Mọi cảm biến hiện diện đều báo không có người."),
                    None => ("khong_ro", "Không đủ căn cứ: không có cảm biến hiện diện nào, hoặc có cảm biến đang mất kết nối."),
                };
                Ok(json!({"ok": true, "ket_qua": ma, "thong_bao": cau, "dang_bao_co_nguoi": ai}))
            }
            ("ngoi_nha", "mat_ket_noi") => self.mat_ket_noi().await,
            ("ngoi_nha", "chan_doan") => self.chan_doan(chu("thiet_bi")).await,
            _ => Err("Không có hành động này.".into()),
        }
    }

    fn trang_thai_mot(&self, muc: &str) -> Option<Value> {
        let ok = |g: String| json!({"gia_tri": g, "don_vi": null, "luc": ghi_iso_utc_secs(unix_now_secs()), "hop_le": true});
        let hong = |l: String| json!({"gia_tri": null, "don_vi": null, "luc": null, "hop_le": false, "loi": l});
        Some(match muc {
            "kich_ban" => self.kho.sua(|k| k.kich_ban.len()).map_or_else(hong, |n| ok(format!("{n} kịch bản"))),
            "canh_bao" => match self.kho.sua(|k| (k.canh_bao.len(), k.hang_doi.len())) {
                Err(e) => hong(e),
                Ok((n, 0)) => ok(format!("{n} đang báo")),
                Ok((n, c)) => ok(format!("{n} đang báo, {c} tin chưa gửi được")),
            },
            "dien" => match &khoa(&self.ups).as_ref()?.0 {
                (luc, Ok(d)) => json!({"gia_tri": nut::tom_tat(d), "don_vi": null, "luc": ghi_iso_utc_secs(*luc), "hop_le": true}),
                (_, Err(e)) => {
                    let mut v = hong(format!("Không đọc được bộ lưu điện: {e}."));
                    v["mat_ket_noi"] = json!(true);
                    v
                }
            },
            // Không nói gì về ngôi nhà ở đây: trạng thái thì khoá khách nào có quyền đọc cũng thấy.
            "ngoi_nha" => ok("Bấm để xem".into()),
            _ => return None,
        })
    }

    fn khai(&self) -> Vec<Value> {
        let hd = |ten: &str, mo_ta: &str, chi_quan_tri: bool, thuoc: Value, can: &[&str]| {
            json!({"hanh_dong": ten, "mo_ta": mo_ta, "chi_quan_tri": chi_quan_tri,
                "tham_so": {"type": "object", "required": can, "additionalProperties": false, "properties": thuoc}})
        };
        let chu = |mo_ta: &str, dai: u32| json!({"type": "string", "minLength": 1, "maxLength": dai, "description": mo_ta});
        // Đổi người nhận tin của nhà thì lần nào cũng phải xác nhận.
        let nguy = |mut h: Value| {
            h["rui_ro"] = json!("nguy_hiem");
            h
        };
        let ten = json!({"ten": chu("Tên kịch bản", 60)});
        let van_de = |them: Value| {
            let mut v = json!({"thiet_bi": chu("Thiết bị hoặc nơi có chuyện", 120), "loai": chu("Loại chuyện, ví dụ «hết pin»; cùng thiết bị và cùng loại thì gom", 60)});
            if let (Some(v), Some(t)) = (v.as_object_mut(), them.as_object()) {
                v.extend(t.clone());
            }
            v
        };
        let muc_do: Vec<&str> = MUC_DO.iter().map(|(m, _)| *m).collect();
        let muc = |ma: &str, ten: &str, rui_ro: &str, tn: Value| {
            json!({"id": format!("{}.{ma}", self.tien_to), "ten": ten, "loai": "cong_cu", "tinh_nang": tn, "rui_ro_mac_dinh": rui_ro})
        };
        let mut ra = vec![
            muc("kich_ban", "Kịch bản nhà", "ghi", json!([
                hd("chay", "Chạy kịch bản", true, ten.clone(), &["ten"]),
                hd("xem_truoc", "Xem kịch bản sẽ làm gì, không chạm thiết bị", true, ten.clone(), &["ten"]),
                hd("danh_sach", "Các kịch bản đã có", true, json!({}), &[]),
                hd("dinh_nghia", "Tạo hoặc thay kịch bản", true, json!({"ten": chu("Tên kịch bản", 60), "cac_buoc": chu(
                    "Mỗi bước: mã_thiết_bị hành_động tên=giá trị; tên=giá trị. Các bước ngăn nhau bằng dấu | hoặc xuống dòng", 4000)}), &["ten", "cac_buoc"]),
                hd("xoa", "Xoá kịch bản", true, ten, &["ten"]),
            ])),
            muc("canh_bao", "Cảnh báo nhà", "ghi", json!([
                hd("gui", "Báo một chuyện cho chủ nhà; báo trùng thì gom, chuyện kéo dài thì nhắc thưa dần", false, van_de(json!({
                    "muc_do": {"type": "string", "enum": muc_do, "description": "Mức độ"}, "noi_dung": chu("Nội dung", 1000)})),
                    &["thiet_bi", "loai", "muc_do", "noi_dung"]),
                hd("het", "Chuyện đã xong, lần sau báo lại từ đầu", false, van_de(json!({})), &["thiet_bi", "loai"]),
                hd("dang_bao", "Các chuyện đang báo", true, json!({}), &[]),
                hd("lich_su", "50 tin gần nhất", true, json!({}), &[]),
                nguy(hd("dat_noi_nhan", "Đặt nơi nhận báo tin của cả nhà", true,
                    json!({"noi_nhan": chu("Chép từ «xem_noi_nhan»; nhiều nơi thì ngăn bằng dấu phẩy", 500)}), &["noi_nhan"])),
                hd("xem_noi_nhan", "Các nơi có thể nhận báo tin", true, json!({}), &[]),
                hd("gui_thu", "Gửi tin thử tới nơi nhận báo tin", true, json!({}), &[]),
            ])),
            // Trả lời về thiết bị của module khác nên chỉ dành cho quản trị.
            muc("ngoi_nha", "Tình trạng ngôi nhà", "doc", json!([
                hd("co_nguoi", "Có người ở nhà không", true, json!({}), &[]),
                hd("mat_ket_noi", "Các thiết bị đang mất kết nối", true, json!({}), &[]),
                hd("chan_doan", "Vì sao một thiết bị không hoạt động", true, json!({"thiet_bi": chu("Mã thiết bị", 200)}), &["thiet_bi"]),
            ])),
        ];
        if self.nut.is_some() {
            ra.push(muc("dien", "Bộ lưu điện", "doc", json!([])));
        }
        ra
    }
}

fn gio(ts: i64) -> String {
    chrono::DateTime::from_timestamp(ts, 0).map(|t| t.with_timezone(&NHA).format("%H:%M %d/%m").to_string()).unwrap_or_default()
}

impl ModuleRust for NhaTienIch {
    fn kiem(&self) -> BoxFuture<'_, Result<Map<String, Value>, String>> {
        Box::pin(async move {
            self.0.kho.doc()?;
            if let Some((ups, may)) = &self.0.nut {
                nut::doc(ups, *may).await.map_err(|e| format!("Không đọc được bộ lưu điện: {e}."))?;
            }
            Ok(Map::new())
        })
    }

    fn suc_khoe(&self) -> BoxFuture<'_, Value> {
        Box::pin(async move {
            let loi = self.0.kho.doc().err().or_else(|| khoa(&self.0.ups).as_ref()?.1.as_ref().err().map(|e| format!("Bộ lưu điện: {e}.")));
            loi.map_or_else(|| json!({"ok": true}), |l| json!({"ok": false, "loi": l}))
        })
    }

    fn thiet_bi(self: Arc<Self>) -> Option<Arc<dyn NguonThucThe>> {
        Some(self)
    }

    fn chay_nen(&self) -> Option<BoxFuture<'_, ()>> {
        Some(Box::pin(self.0.canh()))
    }
}

impl NguonThucThe for NhaTienIch {
    fn id(&self) -> &str {
        &self.0.id
    }

    fn tien_to(&self) -> &str {
        &self.0.tien_to
    }

    fn thuc_the(&self) -> BoxFuture<'_, Result<Vec<Value>, String>> {
        Box::pin(async move { Ok(self.0.khai()) })
    }

    fn trang_thai(&self, ids: Vec<String>) -> BoxFuture<'_, Result<BTreeMap<String, Value>, String>> {
        Box::pin(async move {
            let mot = |id: String| {
                let v = self.0.trang_thai_mot(id.strip_prefix(&self.0.tien_to)?.strip_prefix('.')?)?;
                Some((id, v))
            };
            Ok(ids.into_iter().filter_map(mot).collect())
        })
    }

    fn thuc_hien(&self, id: String, viec: String, ts: Map<String, Value>) -> BoxFuture<'_, Result<Value, String>> {
        self.thuc_hien_cho(String::new(), id, viec, ts)
    }

    fn thuc_hien_cho(&self, nguoi: String, id: String, viec: String, ts: Map<String, Value>) -> BoxFuture<'_, Result<Value, String>> {
        let than = self.0.clone();
        Box::pin(async move {
            // Chạy ở tác vụ riêng: trình duyệt đóng giữa chừng thì kịch bản vẫn chạy nốt, không bỏ nhà ở trạng thái dở dang.
            let kq = tokio::spawn(async move {
                let muc = id.strip_prefix(&than.tien_to).and_then(|m| m.strip_prefix('.')).unwrap_or("").to_string();
                than.thuc_hien(&nguoi, &muc, &viec, &ts).await
            });
            Ok(kq.await.unwrap_or_else(|_| Err("Module gặp lỗi khi thực hiện.".into())).unwrap_or_else(|e| json!({"ok": false, "loi": e})))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tach_buoc_va_ma_ten() {
        let b = tach_buoc("ha.light_a bat do_sang=50; mau=đỏ | tuya.x  dat gia_tri=\"5\"\n\n ha.b tat").expect("bước");
        assert_eq!((b.len(), &b[0].tham_so["do_sang"], &b[0].tham_so["mau"]), (3, &json!(50), &json!("đỏ")));
        assert_eq!((b[1].viec.as_str(), &b[1].tham_so["gia_tri"], b[2].viec.as_str()), ("dat", &json!("5"), "tat"));
        for sai in ["", "ha.a", "ha.a bat xyz", " | "] {
            assert!(tach_buoc(sai).is_err(), "{sai}");
        }
        assert!(tach_buoc(&"a.b bat|".repeat(BUOC_TOI_DA + 1)).is_err());
        assert_eq!((ma("Đi  ngủ!"), ma("…")), ("di-ngu".to_string(), String::new()));
    }

    #[test]
    fn canh_bao_gom_nhac_thua_dan_va_nang_len_thi_bao_ngay() {
        let mut k = Kho::default();
        let gui = |k: &mut Kho, muc, luc| matches!(k.bao("tủ lạnh", "nóng", muc, "x", luc), Bao::Gui);
        assert!(gui(&mut k, 1, 0) && !gui(&mut k, 1, 299));
        assert!(gui(&mut k, 1, 300) && !gui(&mut k, 1, 300 + 1799) && gui(&mut k, 1, 300 + 1800));
        assert!(gui(&mut k, 3, 2101) && !gui(&mut k, 1, 2102));
        assert!(matches!(k.bao("tủ lạnh", "hở cửa", 0, "x", 0), Bao::Gui));
        for i in 0..CANH_BAO_TOI_DA + 5 {
            gui(&mut k, 0, 0);
            let _ = k.bao(&format!("t{i}"), "x", 0, "x", 10_000);
        }
        assert_eq!(k.canh_bao.len(), CANH_BAO_TOI_DA);
    }

    #[test]
    fn vang_nha_chi_khi_cam_bien_hien_dien_noi_vay() {
        let m = |loai: &str, lop: &str, g: &str| {
            json!({"id": "a", "ten": "A", "loai": loai, "thuoc_tinh": {"device_class": lop},
                "trang_thai": {"gia_tri": g, "hop_le": g != "unavailable"}}).as_object().expect("mục").clone()
        };
        let xet = |ds: &[Map<String, Value>]| co_nguoi(ds).0;
        assert_eq!(xet(&[]), None);
        assert_eq!(xet(&[m("binary_sensor", "motion", "off"), m("light", "", "on")]), None, "ngồi yên cũng im");
        assert_eq!(xet(&[m("binary_sensor", "motion", "on")]), Some(true));
        assert_eq!(xet(&[m("binary_sensor", "occupancy", "off"), m("person", "", "Công ty")]), Some(false));
        assert_eq!(xet(&[m("binary_sensor", "occupancy", "off"), m("person", "", "unavailable")]), None, "mất kết nối không phải là vắng");
        assert_eq!(xet(&[m("person", "", "home"), m("binary_sensor", "presence", "unavailable")]), Some(true));
    }
}
