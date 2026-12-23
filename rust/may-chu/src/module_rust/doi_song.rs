//! tien-ich-doi-song — chỉ đường, tìm địa điểm, và bản tin gom gửi theo giờ.
//!
//! Bản Python chỉ trả bản tin về cho người gọi vì không có kênh gửi, và phải có ai gọi đúng phút thì mốc giờ mới chạy. Ở đây máy chủ
//! tự canh giờ và gửi tới nơi nhận báo tin; lỡ giờ vì khởi động lại thì gửi bù trong ngày, gửi hỏng thì giữ lại gửi sau.
//! Ba công cụ học vùng radar, kiểm dấu câu, chia lô văn bản không chuyển sang: trong kho không có nơi nào gọi tới.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use super::chi_duong::{ChiDuong, PHUONG_TIEN};
use super::cong_nha::CongNha;
use super::kho_tep::KhoTep;
use super::{BoiCanh, BoxFuture, ModuleRust, sach};
use crate::quan_tri::thiet_bi::NguonThucThe;
use crate::thoi_gian::{ghi_iso_utc_secs, unix_now_secs};

const NHA: chrono_tz::Tz = chrono_tz::Asia::Ho_Chi_Minh;
const NHIP: Duration = Duration::from_secs(15);
const GUI_LAI: Duration = Duration::from_secs(60);
const NGUON_TOI_DA: usize = 50;
const MUC_TOI_DA: usize = 60;
const DA_XEM_TOI_DA: usize = 400;
/// Một tin nhắn dài hơn mức này thì tách sang tin sau.
const TIN_TOI_DA: usize = 3500;

#[derive(Serialize, Deserialize, Clone, PartialEq)]
struct Muc {
    luc: i64,
    noi_dung: String,
}

#[derive(Serialize, Deserialize, Default, Clone, PartialEq)]
#[serde(default)]
struct Nguon {
    gio: Vec<String>,
    /// Mốc «ngày giờ» gần nhất đã xử lý.
    xong: String,
    cho: Vec<Muc>,
    da_xem: Vec<String>,
}

type Kho = BTreeMap<String, Nguon>;

struct Than {
    id: String,
    tien_to: String,
    nha: CongNha,
    kho: KhoTep<Kho>,
    /// `None` khi quản trị tắt phần gọi mạng ngoài.
    duong: Option<ChiDuong>,
    dang_gui: tokio::sync::Mutex<()>,
}

struct DoiSong(Arc<Than>);

pub(super) fn dung(bc: &BoiCanh<'_>) -> Result<Arc<dyn ModuleRust>, String> {
    let than = Than {
        id: bc.id.into(),
        tien_to: bc.tien_to.into(),
        nha: bc.nha.clone().ok_or("Module này phải chạy trong máy chủ.")?,
        kho: KhoTep::moi(bc.thu_muc.join("ban_tin.json")),
        duong: bc.dung("bat_tim_duong", true)?.then(|| ChiDuong::moi(bc)),
        dang_gui: tokio::sync::Mutex::new(()),
    };
    Ok(Arc::new(DoiSong(Arc::new(than))))
}

/// «7:5», «07:05», «7h», «7h30» thành «07:05», «07:00», «07:30».
fn gio_phut(s: &str) -> Option<String> {
    let s = s.trim().to_lowercase();
    let (h, p) = s.split_once([':', 'h', 'g'])?;
    let (h, p) = (h.trim().parse::<u32>().ok()?, if p.trim().is_empty() { 0 } else { p.trim().parse::<u32>().ok()? });
    (h < 24 && p < 60).then(|| format!("{h:02}:{p:02}"))
}

fn luc_nha(ts: i64, mau: &str) -> String {
    chrono::DateTime::from_timestamp(ts, 0).map(|t| t.with_timezone(&NHA).format(mau).to_string()).unwrap_or_default()
}

impl Nguon {
    /// Mốc gửi gần nhất trong ngày đã tới mà chưa xử lý.
    fn toi_gio(&self, ts: i64) -> Option<String> {
        let (ngay, nay) = (luc_nha(ts, "%Y-%m-%d"), luc_nha(ts, "%Y-%m-%d %H:%M"));
        self.gio.iter().map(|g| format!("{ngay} {g}")).filter(|m| *m <= nay && *m > self.xong).max()
    }

    /// Các mục đầu vừa một tin nhắn.
    fn mot_tin(&self, ten: &str) -> (String, Vec<Muc>) {
        let (mut chu, mut ds) = (format!("📬 {ten}"), Vec::new());
        for m in &self.cho {
            let dong = format!("\n• {} {}", luc_nha(m.luc, "%H:%M"), m.noi_dung);
            if !ds.is_empty() && chu.chars().count() + dong.chars().count() > TIN_TOI_DA {
                break;
            }
            chu += &dong;
            ds.push(m.clone());
        }
        (chu, ds)
    }
}

impl Than {
    /// Gửi hết các mục đang chờ của một nguồn. Mỗi tin gửi xong mới bỏ khỏi hàng, nên hỏng giữa chừng không mất và không lặp.
    async fn gui(&self, ten: &str) -> Result<usize, String> {
        let _giu = self.dang_gui.lock().await;
        let mut so = 0;
        loop {
            let Some(n) = self.kho.doc()?.remove(ten).filter(|n| !n.cho.is_empty()) else { return Ok(so) };
            let (tin, ds) = n.mot_tin(ten);
            self.nha.bao(&self.id, &tin).await?;
            so += ds.len();
            self.kho.sua(|k| {
                if let Some(n) = k.get_mut(ten) {
                    for m in &ds {
                        if let Some(i) = n.cho.iter().position(|x| x == m) {
                            n.cho.remove(i);
                        }
                    }
                }
            })?;
        }
    }

    async fn canh(&self) {
        let mut hong: Option<Instant> = None;
        loop {
            tokio::time::sleep(NHIP).await;
            if hong.is_some_and(|t| t.elapsed() < GUI_LAI) {
                continue;
            }
            hong = None;
            let ts = unix_now_secs();
            for (ten, n) in self.kho.doc().unwrap_or_default() {
                let Some(moc) = n.toi_gio(ts) else { continue };
                if let Err(e) = self.gui(&ten).await {
                    tracing::warn!(module = %self.id, loi = %e, "chưa gửi được bản tin, sẽ thử lại");
                    hong = Some(Instant::now());
                    continue;
                }
                let _ = self.kho.sua(|k| {
                    if let Some(n) = k.get_mut(&ten) {
                        n.xong = moc;
                    }
                });
            }
        }
    }

    fn them(&self, ten: &str, noi_dung: &str, ma: &str) -> Result<Value, String> {
        let (ten, noi_dung, ma) = (sach(ten, 60), sach(noi_dung, 2000), sach(ma, 200));
        if ten.is_empty() || noi_dung.is_empty() {
            return Err("Cần tên bản tin và nội dung.".into());
        }
        self.kho.sua(|k| {
            if !k.contains_key(&ten) && k.len() >= NGUON_TOI_DA {
                return Err(format!("Đã có {NGUON_TOI_DA} bản tin, hãy xoá bớt."));
            }
            let n = k.entry(ten).or_default();
            if !ma.is_empty() {
                if n.da_xem.contains(&ma) {
                    return Ok(json!({"ok": true, "trung": true, "dang_cho": n.cho.len()}));
                }
                n.da_xem.push(ma);
                let thua = n.da_xem.len().saturating_sub(DA_XEM_TOI_DA);
                n.da_xem.drain(..thua);
            }
            n.cho.push(Muc { luc: unix_now_secs(), noi_dung });
            let bo = n.cho.len().saturating_sub(MUC_TOI_DA);
            n.cho.drain(..bo);
            let mut v = json!({"ok": true, "trung": false, "dang_cho": n.cho.len(), "gio_gui": n.gio});
            if bo > 0 {
                v["da_bo_muc_cu"] = json!(bo);
            }
            if n.gio.is_empty() {
                v["ghi_chu"] = json!("Bản tin này chưa đặt giờ gửi nên chỉ gửi khi được bảo.");
            }
            Ok(v)
        })?
    }

    fn dat_gio(&self, ten: &str, gio: &str) -> Result<Value, String> {
        let ten = sach(ten, 60);
        let mut ds = Vec::new();
        for g in gio.split([',', ';']).filter(|g| !g.trim().is_empty()) {
            ds.push(gio_phut(g).ok_or_else(|| format!("«{}» không phải giờ. Ví dụ đúng: 07:00, 18:30.", sach(g, 20)))?);
        }
        ds.sort();
        ds.dedup();
        if ten.is_empty() || ds.len() > 10 {
            return Err("Cần tên bản tin và nhiều nhất 10 giờ gửi.".into());
        }
        self.kho.sua(|k| {
            if !k.contains_key(&ten) && k.len() >= NGUON_TOI_DA {
                return Err(format!("Đã có {NGUON_TOI_DA} bản tin, hãy xoá bớt."));
            }
            let n = k.entry(ten).or_default();
            // Giờ đã qua trong hôm nay thì để mai, không gửi ngay lúc vừa đặt.
            (n.xong, n.gio) = (luc_nha(unix_now_secs(), "%Y-%m-%d %H:%M"), ds.clone());
            Ok(json!({"ok": true, "gio_gui": ds}))
        })?
    }

    async fn thuc_hien(&self, muc: &str, viec: &str, ts: &Map<String, Value>) -> Result<Value, String> {
        let chu = |k: &str| ts.get(k).and_then(Value::as_str).unwrap_or("");
        let duong = || self.duong.as_ref().ok_or("Phần chỉ đường đang tắt trong cấu hình module.");
        match (muc, viec) {
            ("chi_duong", "tim_duong") => duong()?.tim_duong(chu("diem_di"), chu("diem_den"), chu("phuong_tien")).await,
            ("chi_duong", "tim_dia_diem") => duong()?.tim_dia_diem(chu("noi")).await,
            ("tin_tuc", "them_muc") => self.them(chu("ban_tin"), chu("noi_dung"), chu("ma_muc")),
            ("tin_tuc", "dat_gio") => self.dat_gio(chu("ban_tin"), chu("gio")),
            ("tin_tuc", "gui_ngay") => {
                let so = self.gui(&sach(chu("ban_tin"), 60)).await.map_err(|e| format!("Chưa gửi được, tin vẫn giữ lại: {}.", e.trim_end_matches('.')))?;
                Ok(json!({"ok": true, "da_gui": so}))
            }
            ("tin_tuc", "danh_sach") => {
                let mot = |(ten, n): (String, Nguon)| {
                    let cho: Vec<Value> = n.cho.iter().map(|m| json!({"luc": luc_nha(m.luc, "%H:%M %d/%m"), "noi_dung": m.noi_dung})).collect();
                    json!({"ban_tin": ten, "gio_gui": n.gio, "dang_cho": cho})
                };
                Ok(json!({"ok": true, "ban_tin": self.kho.doc()?.into_iter().map(mot).collect::<Vec<_>>()}))
            }
            ("tin_tuc", "xoa") => {
                let co = self.kho.sua(|k| k.remove(&sach(chu("ban_tin"), 60)).is_some())?;
                if co { Ok(json!({"ok": true})) } else { Err("Không có bản tin tên này.".into()) }
            }
            _ => Err("Không có hành động này.".into()),
        }
    }

    fn khai(&self) -> Vec<Value> {
        let hd = |ten: &str, mo_ta: &str, chi_quan_tri: bool, thuoc: Value, can: &[&str]| {
            json!({"hanh_dong": ten, "mo_ta": mo_ta, "chi_quan_tri": chi_quan_tri,
                "tham_so": {"type": "object", "required": can, "additionalProperties": false, "properties": thuoc}})
        };
        let chu = |mo_ta: &str, dai: u32| json!({"type": "string", "minLength": 1, "maxLength": dai, "description": mo_ta});
        // Nơi người dùng đi lại không vào nhật ký.
        let noi = |mo_ta: &str| json!({"type": "string", "minLength": 1, "maxLength": 1000, "bi_mat": true, "description": mo_ta});
        let xe: Vec<&str> = PHUONG_TIEN.iter().map(|(m, ..)| *m).collect();
        let ten = chu("Tên bản tin", 60);
        let muc = |ma: &str, ten: &str, rui_ro: &str, tn: Value| {
            json!({"id": format!("{}.{ma}", self.tien_to), "ten": ten, "loai": "cong_cu", "tinh_nang": tn, "rui_ro_mac_dinh": rui_ro})
        };
        let mut ra = vec![muc("tin_tuc", "Bản tin theo giờ", "ghi", json!([
            hd("them_muc", "Thêm một mục, chờ tới giờ gửi", false, json!({"ban_tin": ten, "noi_dung": chu("Nội dung", 2000),
                "ma_muc": chu("Mã để không thêm trùng", 200)}), &["ban_tin", "noi_dung"]),
            hd("dat_gio", "Đặt giờ gửi hằng ngày; để trống là thôi gửi theo giờ", true, json!({"ban_tin": ten,
                "gio": {"type": "string", "maxLength": 100, "description": "Ví dụ 07:00, 18:30"}}), &["ban_tin"]),
            hd("gui_ngay", "Gửi ngay các mục đang chờ", true, json!({"ban_tin": ten}), &["ban_tin"]),
            hd("danh_sach", "Các bản tin và mục đang chờ", true, json!({}), &[]),
            hd("xoa", "Xoá bản tin cùng các mục đang chờ", true, json!({"ban_tin": ten}), &["ban_tin"]),
        ]))];
        if self.duong.is_some() {
            ra.push(muc("chi_duong", "Chỉ đường và tìm địa điểm", "doc", json!([
                hd("tim_duong", "Đường đi giữa hai nơi: quãng đường, thời gian, từng bước, link Google Maps", false, json!({
                    "diem_di": noi("Điểm đi: địa chỉ, toạ độ hoặc link Google Maps"), "diem_den": noi("Điểm đến"),
                    "phuong_tien": {"type": "string", "enum": xe, "description": "Mặc định xe_may"}}), &["diem_di", "diem_den"]),
                hd("tim_dia_diem", "Tìm nơi theo tên, địa chỉ, toạ độ hoặc link Google Maps", false, json!({"noi": noi("Nơi cần tìm")}), &["noi"]),
            ])));
        }
        ra
    }
}

impl ModuleRust for DoiSong {
    fn kiem(&self) -> BoxFuture<'_, Result<Map<String, Value>, String>> {
        Box::pin(async move { self.0.kho.doc().map(|_| Map::new()) })
    }

    fn suc_khoe(&self) -> BoxFuture<'_, Value> {
        Box::pin(async move { self.0.kho.doc().map_or_else(|e| json!({"ok": false, "loi": e}), |_| json!({"ok": true})) })
    }

    fn thiet_bi(self: Arc<Self>) -> Option<Arc<dyn NguonThucThe>> {
        Some(self)
    }

    fn chay_nen(&self) -> Option<BoxFuture<'_, ()>> {
        Some(Box::pin(self.0.canh()))
    }
}

impl NguonThucThe for DoiSong {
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
                let gia_tri = match id.strip_prefix(&self.0.tien_to)? {
                    ".chi_duong" => "san_sang".to_string(),
                    ".tin_tuc" => format!("{} mục đang chờ", self.0.kho.doc().ok()?.values().map(|n| n.cho.len()).sum::<usize>()),
                    _ => return None,
                };
                Some((id, json!({"gia_tri": gia_tri, "don_vi": null, "luc": ghi_iso_utc_secs(unix_now_secs()), "hop_le": true})))
            };
            Ok(ids.into_iter().filter_map(mot).collect())
        })
    }

    fn thuc_hien(&self, id: String, viec: String, ts: Map<String, Value>) -> BoxFuture<'_, Result<Value, String>> {
        Box::pin(async move {
            let muc = id.strip_prefix(&self.0.tien_to).and_then(|m| m.strip_prefix('.')).unwrap_or("");
            Ok(self.0.thuc_hien(muc, &viec, &ts).await.unwrap_or_else(|e| json!({"ok": false, "loi": e})))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gio_gui() {
        for (s, can) in [("7:5", Some("07:05")), ("07:00", Some("07:00")), ("7h", Some("07:00")), ("18h30", Some("18:30")), ("24:00", None), ("7", None), ("x:1", None)] {
            assert_eq!(gio_phut(s).as_deref(), can, "{s}");
        }
        // 12:00 ngày 01/01/2026 giờ Việt Nam.
        let trua = 1_767_225_600 + 5 * 3600;
        let mut n = Nguon { gio: vec!["07:00".into(), "11:30".into(), "20:00".into()], ..Nguon::default() };
        assert_eq!(n.toi_gio(trua).as_deref(), Some("2026-01-01 11:30"), "lỡ hai mốc thì gửi bù một lần");
        n.xong = "2026-01-01 11:30".into();
        assert_eq!(n.toi_gio(trua), None);
        assert_eq!(n.toi_gio(trua + 8 * 3600).as_deref(), Some("2026-01-01 20:00"));
        assert_eq!(n.toi_gio(trua + 20 * 3600).as_deref(), Some("2026-01-02 07:00"));
    }

    #[test]
    fn tach_tin_dai() {
        let m = |i: i64| Muc { luc: i, noi_dung: "x".repeat(1500) };
        let n = Nguon { cho: vec![m(1), m(2), m(3)], ..Nguon::default() };
        let (tin, ds) = n.mot_tin("Sáng");
        assert!(ds.len() == 2 && tin.chars().count() <= TIN_TOI_DA);
    }
}
