//! tien-ich-doi-song — chỉ đường, tìm địa điểm, và bản tin gom gửi theo giờ.
//!
//! Bản Python chỉ trả bản tin về cho người gọi vì không có kênh gửi, và phải có ai gọi đúng phút thì mốc giờ mới chạy. Ở đây máy chủ
//! tự canh giờ và gửi tới nơi nhận báo tin; lỡ giờ vì khởi động lại thì gửi bù trong ngày, gửi hỏng thì giữ lại gửi sau.
//! Ba công cụ học vùng radar, kiểm dấu câu, chia lô văn bản không chuyển sang: trong kho không có nơi nào gọi tới.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, LazyLock, Mutex, Weak};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use super::chi_duong::{ChiDuong, PHUONG_TIEN};
use super::may_tinh;
use super::cong_nha::CongNha;
use super::kho_tep::KhoTep;
use super::{BoiCanh, BoxFuture, ModuleRust, sach};
use crate::quan_tri::thiet_bi::NguonThucThe;
use crate::quan_tri::thong_bao::Noi;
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
    /// Mã riêng từng mục để xoá đúng mục đã gửi, kể cả khi nhiều mục giống hệt nhau. Mục cũ chưa có mã thì để trống.
    #[serde(default)]
    id_muc: String,
}

/// Lô đang gửi, ghi bền trước khi gửi: mã lô đi kèm tin để nơi nhận khử trùng, ID mục để xoá đúng mục sau xác nhận.
#[derive(Serialize, Deserialize, Clone, PartialEq)]
struct LoGui {
    ma_lo: String,
    id_muc: Vec<String>,
    /// Nguyên văn tin của lô, chỉ gửi lại khi biết chắc chưa tới nơi nhận.
    tin: String,
    /// Các đích thực tế của lần gửi cần đối soát.
    #[serde(default)]
    dich: Vec<Noi>,
    /// Mốc giờ của lượt tiếp quản lô; rỗng là gửi ngay theo lệnh quản trị.
    moc: String,
    /// Đã bắt đầu gọi kênh nhưng chưa ghi được kết quả.
    #[serde(default)]
    dang_gui: bool,
    /// Số lần đã gửi lại lô vì không đối soát được kết quả lần gửi trước.
    #[serde(default)]
    lan: u32,
    /// Lô cuối của lượt, không tính các mục thêm trong lúc gửi.
    #[serde(default)]
    cuoi: bool,
}

#[derive(Serialize, Deserialize, Default, Clone, PartialEq)]
#[serde(default)]
struct Nguon {
    gio: Vec<String>,
    /// Mốc «ngày giờ» gần nhất đã xử lý.
    xong: String,
    /// Mốc đã xử lý của kho cũ.
    moc_da_xu_ly: String,
    cho: Vec<Muc>,
    da_xem: Vec<String>,
    lo: Option<LoGui>,
}

type Kho = BTreeMap<String, Nguon>;

/// Hai bản module lúc cài lại cũng phải dùng chung khoá của từng nguồn.
type KhoaNguon = tokio::sync::Mutex<()>;
static KHOA_NGUON: LazyLock<Mutex<BTreeMap<(std::path::PathBuf, String), Weak<KhoaNguon>>>> =
    LazyLock::new(|| Mutex::new(BTreeMap::new()));

struct Than {
    id: String,
    tien_to: String,
    nha: CongNha,
    goc: std::path::PathBuf,
    kho: KhoTep<Kho>,
    /// `None` khi quản trị tắt phần gọi mạng ngoài.
    duong: Option<ChiDuong>,
    /// Giữ xác nhận chưa ghi được xuống đĩa dưới cùng khoá gửi.
    dang_gui: tokio::sync::Mutex<Vec<String>>,
    xac_nhan: KhoTep<Vec<String>>,
    dem_muc: AtomicU64,
}

struct DoiSong(Arc<Than>);

pub(super) fn dung(bc: &BoiCanh<'_>) -> Result<Arc<dyn ModuleRust>, String> {
    let than = Than {
        id: bc.id.into(),
        tien_to: bc.tien_to.into(),
        nha: bc.nha.clone().ok_or("Module này phải chạy trong máy chủ.")?,
        goc: bc.thu_muc.to_path_buf(),
        kho: KhoTep::moi(bc.thu_muc.join("ban_tin.json")),
        duong: bc.dung("bat_tim_duong", true)?.then(|| ChiDuong::moi(bc)),
        dang_gui: tokio::sync::Mutex::new(Vec::new()),
        xac_nhan: KhoTep::moi(bc.thu_muc.join("ban_tin_da_nhan.json")),
        dem_muc: AtomicU64::new(0),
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

    /// Mốc «ngày giờ» này còn là lịch đang đặt và chưa xử lý không. Đặt lại giờ (kể cả huỷ) làm mốc cũ hết hiệu lực.
    fn con_hieu_luc(&self, moc: &str) -> bool {
        self.xong.as_str() < moc && self.gio.iter().any(|g| moc.ends_with(g.as_str()))
    }

    /// Các mục đầu vừa một tin nhắn. Mã lô đi riêng trong nội dung gửi, không in vào chữ người nhận thấy.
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

/// Bỏ đúng các mục đã gửi khỏi hàng theo mã riêng từng mục; mục đã bị cắt khỏi hàng thì không xoá oan mục giống hệt còn lại.
fn bo_khoi_hang(cho: &mut Vec<Muc>, id_muc: &[String]) {
    cho.retain(|m| !id_muc.contains(&m.id_muc));
}

/// Kết quả một lượt gửi: số mục đã gửi, số mục còn trong hàng chờ, lỗi nếu hỏng giữa chừng,
/// và mốc giờ tự động đã hết hiệu lực (lịch bị huỷ/đặt lại) để nơi canh không ghi nhận nhầm là đã xử lý.
struct KetQuaGui {
    da_gui: usize,
    con_cho: usize,
    loi: Option<String>,
    het_hieu_luc: bool,
    /// Số mục vừa bỏ vì gửi lại đủ số lần mà vẫn không xác minh được kết quả.
    da_bo_khong_xac_minh: usize,
}

/// Kết quả «gửi ngay» nói rõ cả số mục vừa bỏ, kẻo trông như hàng trống.
fn ket_qua_gui_ngay(kq: KetQuaGui) -> Result<Value, String> {
    let bo = kq.da_bo_khong_xac_minh;
    match (kq.da_gui, kq.loi) {
        (so, None) => Ok(json!({"ok": true, "da_gui": so, "da_bo_khong_xac_minh": bo})),
        (so, Some(e)) if bo > 0 => Err(format!(
            "Đã gửi {so} mục, đã bỏ {bo} mục vì không xác minh được, còn {} mục trong hàng chờ. Lỗi: {}.",
            kq.con_cho,
            e.trim_end_matches('.')
        )),
        (0, Some(e)) => Err(format!("Chưa gửi được, tin vẫn giữ lại: {}.", e.trim_end_matches('.'))),
        (so, Some(e)) => Err(format!("Đã gửi {so} mục, còn {} mục trong hàng chờ. Lỗi: {}.", kq.con_cho, e.trim_end_matches('.'))),
    }
}

impl Than {
    fn khoa_nguon(&self, ten: &str) -> Arc<KhoaNguon> {
        let mut ds = KHOA_NGUON.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        ds.retain(|_, k| k.strong_count() > 0);
        let khoa = ds.entry((self.goc.clone(), ten.to_string())).or_default();
        if let Some(k) = khoa.upgrade() {
            return k;
        }
        let k = Arc::new(KhoaNguon::new(()));
        *khoa = Arc::downgrade(&k);
        k
    }

    fn ma_moi(&self) -> String {
        let nano = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
        format!("{nano}-{}", self.dem_muc.fetch_add(1, Ordering::Relaxed))
    }

    /// Dọn đúng lô đã nhận và ghi mốc của lượt gửi trong cùng một lần ghi.
    fn hoan_tat(&self, ten: &str, lo: &LoGui, con: &mut usize) -> Result<(), String> {
        *con = self.kho.sua(|k| {
            let Some(n) = k.get_mut(ten) else { return 0 };
            if n.lo.as_ref().is_some_and(|l| l.ma_lo == lo.ma_lo) {
                bo_khoi_hang(&mut n.cho, &lo.id_muc);
                n.lo = None;
                if lo.cuoi && !lo.moc.is_empty() && n.con_hieu_luc(&lo.moc) {
                    n.xong = lo.moc.clone();
                }
            }
            n.cho.len()
        })?;
        Ok(())
    }

    /// Ghi lô trước khi gọi kênh. Lô đã xác nhận chỉ thử hoàn tất, không gửi lại.
    async fn gui(&self, ten: &str, moc: Option<&str>) -> KetQuaGui {
        let mut da_nhan = self.dang_gui.lock().await;
        let khoa = self.khoa_nguon(ten);
        let giu = khoa.lock().await;
        let (mut so, mut con) = (0, 0);
        let bo = std::sync::atomic::AtomicUsize::new(0);
        let ket = |da_gui, mut con_cho, loi: Option<String>, het_hieu_luc| {
            if loi.is_some() && let Ok(k) = self.kho.doc() {
                con_cho = k.get(ten).map_or(0, |n| n.cho.len());
            }
            KetQuaGui { da_gui, con_cho, loi, het_hieu_luc, da_bo_khong_xac_minh: bo.load(Ordering::Relaxed) }
        };
        // Đối soát lô cũ trước khi xét lịch hay chia lại hàng đã bị cắt.
        let cu = match self.kho.doc() {
            Ok(mut k) => k.remove(ten),
            Err(e) => return ket(0, 0, Some(e), false),
        };
        if let Some(n) = cu && let Some(lo) = n.lo.filter(|l| l.dang_gui) {
            con = n.cho.len();
            let ben = match self.xac_nhan.doc() {
                Ok(ds) => ds.contains(&lo.ma_lo),
                Err(e) => return ket(0, con, Some(e), false),
            };
            if !ben && !da_nhan.contains(&lo.ma_lo) {
                match self.nha.da_nhan_lo(&self.id, &lo.dich, &lo.ma_lo).await {
                    Ok(Some(true)) => da_nhan.push(lo.ma_lo.clone()),
                    // Kênh không đối soát được: gửi lại đúng lô, cùng mã lô để nơi nhận khử trùng,
                    // tối đa 3 lần; quá nữa thì bỏ lô, kẻo một lần hết giờ chờ chặn nguồn này mãi.
                    Ok(None) if lo.lan < 3 => {
                        if let Err(e) = self.kho.sua(|k| {
                            if let Some(l) = k.get_mut(ten).and_then(|n| n.lo.as_mut()).filter(|l| l.ma_lo == lo.ma_lo) {
                                l.dang_gui = false;
                                l.lan += 1;
                            }
                        }) {
                            return ket(0, con, Some(e), false);
                        }
                    }
                    Ok(None) => {
                        tracing::warn!(module = %self.id, ma_lo = %lo.ma_lo, "bỏ lô bản tin sau 3 lần gửi lại không xác minh được kết quả");
                        if let Err(e) = self.hoan_tat(ten, &lo, &mut con) {
                            return ket(0, con, Some(e), false);
                        }
                        bo.fetch_add(lo.id_muc.len(), Ordering::Relaxed);
                    }
                    Ok(Some(false)) => {
                        if let Err(e) = self.kho.sua(|k| {
                            if let Some(l) = k.get_mut(ten).and_then(|n| n.lo.as_mut()).filter(|l| l.ma_lo == lo.ma_lo) {
                                l.dang_gui = false;
                            }
                        }) {
                            return ket(0, con, Some(e), false);
                        }
                    }
                    Err(e) => return ket(0, con, Some(e), false),
                }
            }
            if ben || da_nhan.contains(&lo.ma_lo) {
                if let Err(e) = self.hoan_tat(ten, &lo, &mut con) {
                    return ket(lo.id_muc.len(), con, Some(e), false);
                }
                da_nhan.retain(|ma| ma != &lo.ma_lo);
                if ben && let Err(e) = self.xac_nhan.sua(|ds| ds.retain(|ma| ma != &lo.ma_lo)) {
                    return ket(lo.id_muc.len(), con, Some(e), false);
                }
                if lo.cuoi && moc.is_some_and(|m| m == lo.moc) {
                    return ket(0, con, None, false);
                }
            }
        }
        // Chốt các mục của lượt này dưới khoá kho; mục thêm trong lúc gửi để lượt sau.
        let ds = match self.kho.sua(|k| {
            let n = k.get_mut(ten)?;
            con = n.cho.len();
            if moc.is_some_and(|m| !n.con_hieu_luc(m)) {
                return None;
            }
            for m in &mut n.cho {
                if m.id_muc.is_empty() {
                    m.id_muc = self.ma_moi();
                }
            }
            Some(n.cho.iter().map(|m| m.id_muc.clone()).collect::<Vec<_>>())
        }) {
            Ok(Some(ds)) => ds,
            Ok(None) => return ket(0, con, None, moc.is_some()),
            Err(e) => return ket(0, con, Some(e), false),
        };
        drop(giu);
        loop {
            // Cho phép huỷ giữa hai lô, nhưng không xen giữa lúc chốt lịch và gọi kênh.
            let _giu = khoa.lock().await;
            let n = match self.kho.doc() {
                Ok(mut k) => k.remove(ten),
                Err(e) => return ket(so, con, Some(e), false),
            };
            let Some(mut n) = n else { return ket(so, 0, None, moc.is_some()) };
            con = n.cho.len();
            if moc.is_some_and(|m| !n.con_hieu_luc(m)) {
                return ket(so, con, None, true);
            }
            n.cho.retain(|m| ds.contains(&m.id_muc));
            // Chỉ chia lại lô biết chắc chưa gửi.
            if let Some(lo) = &n.lo {
                if lo.dang_gui {
                    // Lô do lượt khác để lại giữa hai vòng: không đối soát được thì cũng gửi lại
                    // tối đa 3 lần rồi bỏ, như lúc đối soát đầu lượt; còn lại để lượt sau đối soát.
                    match self.nha.da_nhan_lo(&self.id, &lo.dich, &lo.ma_lo).await {
                        Ok(None) if lo.lan < 3 => {
                            if let Err(e) = self.kho.sua(|k| {
                                if let Some(l) = k.get_mut(ten).and_then(|n| n.lo.as_mut()).filter(|l| l.ma_lo == lo.ma_lo) {
                                    l.dang_gui = false;
                                    l.lan += 1;
                                }
                            }) {
                                return ket(so, con, Some(e), false);
                            }
                            continue;
                        }
                        Ok(None) => {
                            tracing::warn!(module = %self.id, ma_lo = %lo.ma_lo, "bỏ lô bản tin sau 3 lần gửi lại không xác minh được kết quả");
                            if let Err(e) = self.hoan_tat(ten, lo, &mut con) {
                                return ket(so, con, Some(e), false);
                            }
                            bo.fetch_add(lo.id_muc.len(), Ordering::Relaxed);
                            continue;
                        }
                        _ => return ket(so, con, Some("Chưa xác minh được kết quả gửi lô trước.".into()), false),
                    }
                }
                if lo.id_muc.iter().any(|id| !n.cho.iter().any(|m| &m.id_muc == id)) || lo.tin.chars().count() > TIN_TOI_DA {
                    if let Err(e) = self.kho.sua(|k| {
                        if let Some(n) = k.get_mut(ten) && n.lo.as_ref().is_some_and(|l| l.ma_lo == lo.ma_lo && !l.dang_gui) {
                            n.lo = None;
                        }
                    }) {
                        return ket(so, con, Some(e), false);
                    }
                    continue;
                }
            } else {
                if moc.is_some_and(|moc| !n.con_hieu_luc(moc)) {
                    return ket(so, con, None, true);
                }
                if n.cho.is_empty() {
                    // Không có gì để gửi nhưng mốc vẫn phải ghi bền, kẻo mục mới thêm vào lại gửi theo mốc cũ.
                    if let Some(moc) = moc {
                        let ghi = self.kho.sua(|k| {
                            if let Some(n) = k.get_mut(ten) && n.con_hieu_luc(moc) {
                                n.xong = moc.to_string();
                            }
                        });
                        if let Err(e) = ghi {
                            return ket(so, con, Some(e), false);
                        }
                    }
                    return ket(so, con, None, false);
                }
                // Chọn và ghi lô trên cùng một bản hàng chờ.
                let ghi = self.kho.sua(|k| {
                    let Some(n) = k.get_mut(ten) else { return };
                    if n.lo.is_some() || moc.is_some_and(|m| !n.con_hieu_luc(m)) {
                        return;
                    }
                    let mut luot = n.clone();
                    luot.cho.retain(|m| ds.contains(&m.id_muc));
                    if luot.cho.is_empty() {
                        return;
                    }
                    let ma_lo = self.ma_moi();
                    let (tin, muc) = luot.mot_tin(ten);
                    let id_muc = muc.into_iter().map(|m| m.id_muc).collect();
                    n.lo = Some(LoGui { ma_lo, id_muc, tin, dich: Vec::new(), moc: moc.unwrap_or_default().to_string(), dang_gui: false, lan: 0, cuoi: false });
                });
                if let Err(e) = ghi {
                    return ket(so, con, Some(e), false);
                }
                continue;
            }
            let Some(lo) = n.lo else { continue };
            let dich = match self.nha.dich_lo(&self.id) {
                Ok(dich) => dich,
                Err(e) => return ket(so, con, Some(e), false),
            };
            // Chốt mốc của lượt hiện tại, kể cả khi tiếp quản lô gửi ngay bị lỗi.
            let lo = match self.kho.sua(|k| {
                let n = k.get_mut(ten)?;
                if moc.is_some_and(|m| !n.con_hieu_luc(m)) {
                    return None;
                }
                let l = n.lo.as_mut().filter(|l| l.ma_lo == lo.ma_lo && !l.dang_gui)?;
                if l.id_muc.iter().any(|id| !n.cho.iter().any(|m| &m.id_muc == id)) {
                    return None;
                }
                l.moc = moc.unwrap_or_default().to_string();
                l.cuoi = !n.cho.iter().any(|m| ds.contains(&m.id_muc) && !l.id_muc.contains(&m.id_muc));
                l.dich = dich;
                // Lô ghi từ bản cũ còn dòng mã lô trong chữ; mã lô đã đi riêng nên bỏ khi gửi lại.
                let duoi = format!("\n(mã lô {})", l.ma_lo);
                if l.tin.ends_with(&duoi) {
                    let dai = l.tin.len() - duoi.len();
                    l.tin.truncate(dai);
                }
                l.dang_gui = true;
                Some(l.clone())
            }) {
                Ok(Some(lo)) => lo,
                Ok(None) => continue,
                Err(e) => return ket(so, con, Some(e), false),
            };
            if let Err((e, chac)) = self.nha.gui_lo(&self.id, &lo.dich, &lo.ma_lo, &lo.tin).await {
                // Lỗi không rõ tin đã đi chưa: giữ lô để đối soát trước khi thử lại.
                if !chac {
                    return ket(so, con, Some(e), false);
                }
                return match self.kho.sua(|k| {
                    let Some(n) = k.get_mut(ten) else { return 0 };
                    if let Some(l) = n.lo.as_mut().filter(|l| l.ma_lo == lo.ma_lo) {
                        l.dang_gui = false;
                    }
                    n.cho.len()
                }) {
                    Ok(con) => ket(so, con, Some(e), false),
                    Err(loi) => ket(so, con, Some(format!("{e} {loi}")), false),
                };
            }
            so += lo.id_muc.len();
            da_nhan.push(lo.ma_lo.clone());
            // Sổ xác nhận độc lập với lần ghi dọn hàng và mốc.
            let xac_nhan = self.xac_nhan.sua(|ds| ds.push(lo.ma_lo.clone()));
            if let Err(e) = self.hoan_tat(ten, &lo, &mut con) {
                let loi = match xac_nhan {
                    Ok(()) => e,
                    Err(loi) => format!("{e} {loi}"),
                };
                return ket(so, con, Some(loi), false);
            }
            da_nhan.retain(|ma| ma != &lo.ma_lo);
            if xac_nhan.is_ok() && let Err(e) = self.xac_nhan.sua(|ds| ds.retain(|ma| ma != &lo.ma_lo)) {
                return ket(so, con, Some(e), false);
            }
            if lo.cuoi {
                return ket(so, con, None, false);
            }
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
                // Kho cũ có thể còn mốc đã xử lý nhưng chưa ghi `xong`.
                if n.moc_da_xu_ly >= moc {
                    if let Err(e) = self.kho.sua(|k| {
                        if let Some(n) = k.get_mut(&ten) && n.con_hieu_luc(&moc) {
                            n.xong = moc.clone();
                        }
                    }) {
                        tracing::warn!(module = %self.id, loi = %e, "chưa ghi được mốc bản tin đã xử lý, sẽ thử lại");
                        hong = Some(Instant::now());
                    }
                    continue;
                }
                let kq = self.gui(&ten, Some(&moc)).await;
                if kq.het_hieu_luc {
                    continue;
                }
                if let Some(e) = kq.loi {
                    tracing::warn!(module = %self.id, loi = %e, "chưa gửi được bản tin, sẽ thử lại");
                    hong = Some(Instant::now());
                }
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
            let id_muc = self.ma_moi();
            n.cho.push(Muc { luc: unix_now_secs(), noi_dung, id_muc });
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

    async fn dat_gio(&self, ten: &str, gio: &str) -> Result<Value, String> {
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
        let khoa = self.khoa_nguon(&ten);
        let _giu = khoa.lock().await;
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
            ("tin_tuc", "dat_gio") => self.dat_gio(chu("ban_tin"), chu("gio")).await,
            ("tin_tuc", "gui_ngay") => {
                let ten = sach(chu("ban_tin"), 60);
                ket_qua_gui_ngay(self.gui(&ten, None).await)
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
            ("may_tinh", v) => may_tinh::lam(v, ts).unwrap_or_else(|| Err("Không có hành động này.".into())),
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
            json!({"id": format!("{}.{ma}", self.tien_to), "ten": ten, "loai": "cong_cu", "tinh_nang": tn, "rui_ro_mac_dinh": rui_ro, "dung_ngay": rui_ro == "doc"})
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
        let tien = |mo_ta: &str| json!({"type": "number", "minimum": 0, "maximum": 1000000000000000i64, "description": mo_ta});
        let lai = json!({"type": "number", "minimum": 0, "maximum": 1000, "description": "Lãi phần trăm mỗi năm, ví dụ 30 là 30%/năm"});
        let thang = json!({"type": "integer", "minimum": 1, "maximum": 600, "description": "Số tháng"});
        ra.push(muc("may_tinh", "Máy tính", "doc", json!([
            hd("tinh", "Tính một biểu thức số", false, json!({"bieu_thuc": {"type": "string", "minLength": 1, "maxLength": 300,
                "description": "Ví dụ (1500000+250000)*3, 15% * 200, 2^10. Dấu chấm là phần thập phân, không viết dấu ngăn nghìn"}}), &["bieu_thuc"]),
            hd("tra_no", "Trả nợ góp đều hằng tháng, lãi tính trên dư nợ còn lại", false, json!({
                "so_no": tien("Số nợ ban đầu"), "lai_phan_tram_nam": lai.clone(),
                "tra_moi_thang": tien("Khoản trả mỗi tháng, chọn một trong hai cách này"),
                "so_thang": thang.clone()}), &["so_no", "lai_phan_tram_nam"]),
            hd("tich_luy", "Tiền gửi hay góp hằng tháng lãi kép thành bao nhiêu, hoặc bao lâu đủ số cần", false, json!({
                "von_dau": tien("Vốn ban đầu, mặc định 0"), "gop_moi_thang": tien("Khoản góp cuối mỗi tháng, mặc định 0"),
                "lai_phan_tram_nam": lai, "so_thang": thang,
                "muc_tieu": tien("Số tiền cần đạt, chọn một trong hai cách này")}), &["lai_phan_tram_nam"]),
        ])));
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
                    ".may_tinh" => "san_sang".to_string(),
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
        let m = |i: i64| Muc { luc: i, noi_dung: "x".repeat(1500), id_muc: i.to_string() };
        let n = Nguon { cho: vec![m(1), m(2), m(3)], ..Nguon::default() };
        let (tin, ds) = n.mot_tin("Sáng");
        assert!(ds.len() == 2 && tin.chars().count() <= TIN_TOI_DA);
    }

    #[test]
    fn lich_huy_hay_dat_lai_thi_moc_cu_het_hieu_luc() {
        let moc = "2026-01-01 07:00";
        let mut n = Nguon { gio: vec!["07:00".into()], ..Nguon::default() };
        assert!(n.con_hieu_luc(moc));
        // Huỷ lịch lúc 07:05 như `dat_gio` ghi: mốc cũ không còn được gửi, cũng không ghi đè `xong`.
        (n.xong, n.gio) = ("2026-01-01 07:05".into(), Vec::new());
        assert!(!n.con_hieu_luc(moc));
        // Đặt lại giờ khác cũng vậy; giờ mới hôm nay không chạy ngay.
        n.gio = vec!["08:00".into()];
        // 07:05 ngày 01/01/2026 giờ Việt Nam: giờ mới 08:00 chưa tới.
        assert!(!n.con_hieu_luc(moc) && n.toi_gio(1_767_225_600 + 5 * 3600 - 295 * 60).is_none());
    }

    #[test]
    fn bo_dung_muc_da_gui_khi_trung_noi_dung() {
        let m = |id: &str| Muc { luc: 1, noi_dung: "giống hệt".into(), id_muc: id.into() };
        let mut cho = vec![m("a"), m("b"), m("c")];
        bo_khoi_hang(&mut cho, &["b".to_string()]);
        assert_eq!(cho.iter().map(|x| x.id_muc.as_str()).collect::<Vec<_>>(), ["a", "c"]);
        // Mục đã bị dọn khỏi hàng từ trước thì không xoá oan mục giống hệt còn lại.
        bo_khoi_hang(&mut cho, &["b".to_string()]);
        assert_eq!(cho.len(), 2);
    }

    #[test]
    fn gui_ngay_noi_ro_so_muc_bo_vi_khong_xac_minh_duoc() {
        let kq = KetQuaGui { da_gui: 0, con_cho: 0, loi: None, het_hieu_luc: false, da_bo_khong_xac_minh: 2 };
        assert_eq!(ket_qua_gui_ngay(kq).unwrap(), json!({"ok": true, "da_gui": 0, "da_bo_khong_xac_minh": 2}));
    }
}
