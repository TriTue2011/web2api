//! Giới hạn số lượt chạy cùng lúc của từng module từ xa (`gioi_han_dong_thoi` trong `tu_xa.json`), như `HangDoiDongThoi`
//! của bản Python: quá giới hạn thì xếp hàng theo thứ tự đến; hàng đã đủ chỗ hoặc chờ quá lâu thì trả 429 kèm
//! `Retry-After`. Máy GPU trong nhà chạy một mô hình cho một lượt: gửi dồn chỉ làm mọi lượt cùng chậm hoặc làm tràn bộ nhớ.
//!
//! Hàng có HẠNG: lượt có người đang chờ (mặc định — mọi yêu cầu /v1, trợ lý trả lời người) đi trước lượt máy tự sinh
//! (tóm tắt hội thoại, rút hồ sơ lúc đêm). Hạng chỉ do mã máy chủ đặt bằng [`nen`], không đọc từ thân hay header yêu cầu;
//! cùng hạng thì theo thứ tự đến. Lượt nền đang chạy thì chạy nốt, không bị ngắt.

use std::collections::{BTreeMap, HashMap};
use std::future::Future;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tokio::sync::oneshot;

use crate::loi::LoiApi;

/// Trần số lượt cùng lúc một module từ xa được khai (bản Python: `TRAN_DONG_THOI_GPU`).
pub const TRAN_DONG_THOI: usize = 8;
const TRAN_HANG_CHO: usize = 64;
const THOI_GIAN_CHO: Duration = Duration::from_secs(30);

/// Hạng ưu tiên của một lượt; nhỏ hơn đi trước.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum HangUuTien {
    Gap,
    Nen,
}

tokio::task_local! {
    static HANG_LUOT: HangUuTien;
}

/// Chạy `viec` với hạng nền: mọi lượt gọi module từ xa trong đó nhường lượt có người chờ.
pub async fn nen<F: Future>(viec: F) -> F::Output {
    HANG_LUOT.scope(HangUuTien::Nen, viec).await
}

/// Hạng của lượt đang chạy; ngoài [`nen`] là gấp.
pub fn hang_hien_tai() -> HangUuTien {
    HANG_LUOT.try_with(|h| *h).unwrap_or(HangUuTien::Gap)
}

struct Hang {
    trong: Mutex<TrongHang>,
}

/// `con_cho` âm khi giới hạn vừa hạ xuống dưới số lượt đang chạy: lượt cũ chạy nốt, chưa cấp vé mới.
/// Bất biến: `con_cho > 0` thì không ai đang chờ (chỗ trả ra luôn trao thẳng cho người chờ trước).
struct TrongHang {
    gioi_han: usize,
    con_cho: i64,
    so_thu_tu: u64,
    cho: BTreeMap<(HangUuTien, u64), oneshot::Sender<VeChay>>,
}

pub struct HangDoiTuXa {
    /// Trần TỔNG số lượt đang chờ trên mọi module. Lượt chờ vẫn giữ thân yêu cầu trong bộ nhớ nhưng đã trả tạm chỗ chung của
    /// /v1 (xem `goi_tu_xa`), nên trần này là thứ chặn bộ nhớ: đặt theo từng module thì N module chậm cùng lúc nhân lên N lần.
    tran_hang_cho: usize,
    dang_cho: Arc<AtomicUsize>,
    thoi_gian_cho: Duration,
    theo_module: Mutex<HashMap<String, Arc<Hang>>>,
}

/// Vé chạy một lượt; huỷ vé thì chỗ trao cho người chờ hạng cao nhất, không ai chờ thì trả về hàng.
pub struct VeChay(Arc<Hang>);

impl Drop for VeChay {
    fn drop(&mut self) {
        Hang::tra_cho(&self.0);
    }
}

/// Chỗ trong hàng chờ của một lượt; lượt bị huỷ (khách ngắt, quá giờ) thì tự rời hàng.
struct ViTriCho(Arc<Hang>, (HangUuTien, u64));

impl Drop for ViTriCho {
    fn drop(&mut self) {
        self.0.khoa().cho.remove(&self.1);
    }
}

/// Đếm một lượt đang chờ, kể cả khi lượt bị huỷ giữa lúc chờ (khách ngắt).
struct DangCho(Arc<AtomicUsize>);

impl Drop for DangCho {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

impl HangDoiTuXa {
    pub fn moi() -> Arc<Self> {
        Self::voi_tran(TRAN_HANG_CHO, THOI_GIAN_CHO)
    }

    pub fn voi_tran(tran_hang_cho: usize, thoi_gian_cho: Duration) -> Arc<Self> {
        Arc::new(Self { tran_hang_cho, dang_cho: Arc::new(AtomicUsize::new(0)), thoi_gian_cho, theo_module: Mutex::new(HashMap::new()) })
    }

    /// Lấy chỗ chạy ngay nếu còn; hết chỗ thì `None` (không xếp hàng).
    pub fn thu_vao(&self, id: &str, gioi_han: usize) -> Option<VeChay> {
        Hang::lay_ngay(&self.hang(id, gioi_han))
    }

    fn hang(&self, id: &str, gioi_han: usize) -> Arc<Hang> {
        let gioi_han = gioi_han.clamp(1, TRAN_DONG_THOI);
        let mut bang = self.theo_module.lock().unwrap_or_else(|e| e.into_inner());
        let hang = Arc::clone(bang.entry(id.to_string()).or_insert_with(|| Arc::new(Hang::moi(gioi_han))));
        // Giữ khoá bảng tới khi áp xong giới hạn để lượt trước không ghi đè lượt sau.
        // Một hàng duy nhất cho mỗi module: đổi giới hạn trên chính hàng đó, người đang chờ không bị vượt mặt.
        let mut gui = Vec::new();
        {
            let mut t = hang.khoa();
            if t.gioi_han != gioi_han {
                t.con_cho += gioi_han as i64 - t.gioi_han as i64;
                t.gioi_han = gioi_han;
                while t.con_cho > 0 {
                    let Some((_, g)) = t.cho.pop_first() else { break };
                    t.con_cho -= 1;
                    gui.push(g);
                }
            }
        }
        drop(bang);
        for g in gui {
            if let Err(ve) = g.send(VeChay(Arc::clone(&hang))) {
                drop(ve);
            }
        }
        hang
    }

    /// Lấy chỗ chạy cho module `id` với hạng `uu_tien`. Giới hạn đổi (khai lại module) thì lượt mới theo giới hạn mới;
    /// lượt cũ chạy nốt.
    pub async fn vao(&self, id: &str, gioi_han: usize, uu_tien: HangUuTien) -> Result<VeChay, LoiApi> {
        let hang = self.hang(id, gioi_han);
        if let Some(ve) = Hang::lay_ngay(&hang) {
            return Ok(ve);
        }
        let qua_tai = |thong_diep: &str| {
            LoiApi::new(429, thong_diep, Some("rate_limit_error"), Some("rate_limit_exceeded"))
                .voi_tieu_de("Retry-After", self.thoi_gian_cho.as_secs().max(1).to_string())
        };
        if self.dang_cho.fetch_add(1, Ordering::SeqCst) >= self.tran_hang_cho {
            self.dang_cho.fetch_sub(1, Ordering::SeqCst);
            return Err(qua_tai("Hàng đợi của module từ xa đã đầy, thử lại sau."));
        }
        let _dem = DangCho(Arc::clone(&self.dang_cho));
        let nhan = {
            let mut t = hang.khoa();
            // Chỗ vừa trả giữa lần thử trên và lúc khoá: lấy luôn, không xếp hàng.
            if t.con_cho > 0 {
                t.con_cho -= 1;
                drop(t);
                return Ok(VeChay(hang));
            }
            t.so_thu_tu += 1;
            let khoa = (uu_tien, t.so_thu_tu);
            let (gui, nhan) = oneshot::channel();
            t.cho.insert(khoa, gui);
            (nhan, ViTriCho(Arc::clone(&hang), khoa))
        };
        let (nhan, _vi_tri) = nhan;
        match tokio::time::timeout(self.thoi_gian_cho, nhan).await {
            Ok(Ok(ve)) => Ok(ve),
            Ok(Err(_)) => Err(LoiApi::new(500, "Lỗi nội bộ hàng đợi.", Some("server_error"), Some("internal_error"))),
            Err(_) => Err(qua_tai("Chờ quá lâu trong hàng đợi của module từ xa, thử lại sau.")),
        }
    }
}

impl Hang {
    fn moi(gioi_han: usize) -> Self {
        Self { trong: Mutex::new(TrongHang { gioi_han, con_cho: gioi_han as i64, so_thu_tu: 0, cho: BTreeMap::new() }) }
    }

    fn khoa(&self) -> std::sync::MutexGuard<'_, TrongHang> {
        self.trong.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn lay_ngay(hang: &Arc<Self>) -> Option<VeChay> {
        let mut t = hang.khoa();
        (t.con_cho > 0).then(|| {
            t.con_cho -= 1;
            VeChay(Arc::clone(hang))
        })
    }

    /// Trao chỗ cho người chờ hạng cao nhất. Gửi vé NGOÀI khoá: người chờ vừa bỏ đi thì vé quay về, huỷ vé đó gọi lại
    /// hàm này cho người kế (khoá không lồng nhau).
    fn tra_cho(hang: &Arc<Self>) {
        let mut t = hang.khoa();
        t.con_cho += 1;
        // Giới hạn vừa hạ: chỗ này chỉ bù phần vượt, chưa cấp cho người chờ.
        if t.con_cho <= 0 {
            return;
        }
        let Some((_, gui)) = t.cho.pop_first() else { return };
        t.con_cho -= 1;
        drop(t);
        if let Err(ve) = gui.send(VeChay(Arc::clone(hang))) {
            drop(ve);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NGAN: Duration = Duration::from_millis(50);

    #[tokio::test]
    async fn qua_gioi_han_thi_cho_toi_khi_luot_truoc_tra_cho() {
        let hd = HangDoiTuXa::voi_tran(4, Duration::from_secs(5));
        let mot = hd.vao("a", 1, HangUuTien::Gap).await.expect("lượt đầu");
        let hd2 = Arc::clone(&hd);
        let hai = tokio::spawn(async move { hd2.vao("a", 1, HangUuTien::Gap).await.map(|_| ()) });
        tokio::time::sleep(NGAN).await;
        assert!(!hai.is_finished(), "lượt hai phải chờ");
        // Module khác không chung hàng.
        let _khac = tokio::time::timeout(NGAN, hd.vao("b", 1, HangUuTien::Gap)).await.expect("module khác chạy ngay").expect("vé");
        drop(mot);
        tokio::time::timeout(Duration::from_secs(1), hai).await.expect("lượt hai được chạy").expect("join").expect("vé");
    }

    #[tokio::test]
    async fn hang_day_hoac_cho_qua_lau_thi_429_kem_retry_after() {
        let hd = HangDoiTuXa::voi_tran(1, NGAN);
        let _mot = hd.vao("a", 1, HangUuTien::Gap).await.expect("lượt đầu");
        let hd2 = Arc::clone(&hd);
        let cho = tokio::spawn(async move { hd2.vao("a", 1, HangUuTien::Gap).await.map(|_| ()) });
        tokio::time::sleep(NGAN / 5).await;
        let day = hd.vao("a", 1, HangUuTien::Gap).await.err().expect("hàng đã đủ chỗ");
        assert_eq!(day.ma, 429);
        let qua_gio = cho.await.expect("join").expect_err("chờ quá lâu");
        assert_eq!(qua_gio.ma, 429);
        let resp = axum::response::IntoResponse::into_response(qua_gio);
        assert_eq!(resp.headers()["retry-after"], "1");
        // Lượt quá giờ đã rời hàng: còn chỗ chờ cho lượt sau.
        let hd3 = Arc::clone(&hd);
        let sau = tokio::spawn(async move { hd3.vao("a", 1, HangUuTien::Gap).await.map(|_| ()) });
        tokio::time::sleep(NGAN / 5).await;
        assert!(!sau.is_finished(), "đang chờ, không bị báo đầy");
    }

    /// Trần chờ là TỔNG mọi module: hai module cùng chậm không được giữ gấp đôi số thân yêu cầu trong bộ nhớ.
    #[tokio::test]
    async fn tran_cho_tinh_chung_moi_module() {
        let hd = HangDoiTuXa::voi_tran(1, Duration::from_secs(5));
        let _a = hd.vao("a", 1, HangUuTien::Gap).await.expect("a chạy");
        let _b = hd.vao("b", 1, HangUuTien::Gap).await.expect("b chạy");
        let hd2 = Arc::clone(&hd);
        let cho_a = tokio::spawn(async move { hd2.vao("a", 1, HangUuTien::Gap).await.map(|_| ()) });
        tokio::time::sleep(NGAN).await;
        assert!(!cho_a.is_finished(), "a xếp hàng");
        // Phải bị từ chối NGAY vì hàng chung đầy, không phải 429 «chờ quá lâu» sau thời gian chờ.
        let day = tokio::time::timeout(NGAN, hd.vao("b", 1, HangUuTien::Gap)).await.expect("trả ngay").err().expect("hàng chung đã đủ chỗ");
        assert_eq!(day.ma, 429);
        cho_a.abort();
    }

    #[tokio::test]
    async fn khach_bo_di_luc_dang_cho_thi_tra_cho_trong_hang() {
        let hd = HangDoiTuXa::voi_tran(1, Duration::from_secs(5));
        let mot = hd.vao("a", 1, HangUuTien::Gap).await.expect("lượt đầu");
        let hd2 = Arc::clone(&hd);
        let bo_di = tokio::spawn(async move { hd2.vao("a", 1, HangUuTien::Gap).await.map(|_| ()) });
        tokio::time::sleep(NGAN).await;
        bo_di.abort();
        let _ = bo_di.await;
        let hd3 = Arc::clone(&hd);
        let sau = tokio::spawn(async move { hd3.vao("a", 1, HangUuTien::Gap).await.map(|_| ()) });
        tokio::time::sleep(NGAN).await;
        assert!(!sau.is_finished(), "chỗ chờ của lượt bỏ đi đã trả lại: lượt sau được xếp hàng, không bị báo đầy");
        drop(mot);
        tokio::time::timeout(Duration::from_secs(1), sau).await.expect("chạy").expect("join").expect("vé");
    }

    #[tokio::test]
    async fn gioi_han_hai_cho_hai_luot_cung_chay_va_ep_ve_tran() {
        let hd = HangDoiTuXa::voi_tran(4, NGAN);
        let _a = hd.vao("a", 2, HangUuTien::Gap).await.expect("một");
        let _b = tokio::time::timeout(NGAN, hd.vao("a", 2, HangUuTien::Gap)).await.expect("hai chạy ngay").expect("vé");
        assert_eq!(hd.vao("a", 2, HangUuTien::Gap).await.err().map(|e| e.ma), Some(429));
        let mut ve = Vec::new();
        for _ in 0..TRAN_DONG_THOI {
            ve.push(hd.vao("lon", 1000, HangUuTien::Gap).await.expect("dưới trần"));
        }
        assert_eq!(hd.vao("lon", 1000, HangUuTien::Gap).await.err().map(|e| e.ma), Some(429));
    }

    /// Hạ giới hạn lúc đang bận: người chờ trong hàng cũ không được cấp vé vượt giới hạn mới.
    #[tokio::test]
    async fn ha_gioi_han_luc_dang_ban_khong_cap_ve_vuot() {
        let hd = HangDoiTuXa::voi_tran(4, Duration::from_secs(5));
        let a = hd.vao("a", 2, HangUuTien::Gap).await.expect("A");
        let b = hd.vao("a", 2, HangUuTien::Gap).await.expect("B");
        let hd2 = Arc::clone(&hd);
        let c = tokio::spawn(async move { hd2.vao("a", 2, HangUuTien::Gap).await });
        doi_so_cho(&hd, "a", 1).await;
        assert!(hd.thu_vao("a", 1).is_none(), "D không nhận vé từ hàng mới");
        drop(a);
        tokio::time::sleep(NGAN).await;
        assert!(!c.is_finished(), "B còn chạy nên C vẫn chờ theo giới hạn 1");
        drop(b);
        let _ve = tokio::time::timeout(Duration::from_secs(1), c).await.expect("C được chạy").expect("join").expect("vé");
    }

    #[test]
    fn doi_gioi_han_khong_de_luot_sau_vuot_luot_truoc() {
        let hd = HangDoiTuXa::moi();
        let a = hd.thu_vao("a", 2).expect("A");
        let b = hd.thu_vao("a", 2).expect("B");
        let hang = Arc::clone(&a.0);
        let khoa = hang.khoa();
        let so = Arc::strong_count(&hang);
        let hd2 = Arc::clone(&hd);
        let truoc = std::thread::spawn(move || hd2.thu_vao("a", 2));
        // Lượt trước đã lấy hàng nhưng chưa thể áp giới hạn.
        while Arc::strong_count(&hang) == so {
            std::thread::yield_now();
        }
        let dau = std::time::Instant::now();
        let mut vuot = false;
        while dau.elapsed() < NGAN {
            if hd.theo_module.try_lock().is_ok() {
                vuot = true;
                break;
            }
            std::thread::yield_now();
        }
        drop(khoa);
        assert!(truoc.join().expect("lượt trước").is_none());
        assert!(!vuot, "lượt sau không được lấy bảng trước khi lượt trước áp giới hạn");
        assert!(hd.thu_vao("a", 1).is_none());
        drop(a);
        assert!(hd.thu_vao("a", 1).is_none(), "B vẫn chiếm chỗ duy nhất");
        drop(b);
        assert!(hd.thu_vao("a", 1).is_some());
    }

    fn so_cho(hd: &HangDoiTuXa, id: &str) -> usize {
        hd.theo_module.lock().unwrap()[id].khoa().cho.len()
    }

    async fn doi_so_cho(hd: &HangDoiTuXa, id: &str, n: usize) {
        while so_cho(hd, id) != n {
            tokio::task::yield_now().await;
        }
    }

    /// Lượt có người chờ đi trước lượt nền dù đến sau; cùng hạng theo thứ tự đến. Không dùng sleep: đợi tới khi đủ người
    /// trong hàng rồi mới trả chỗ.
    #[tokio::test]
    async fn luot_gap_di_truoc_luot_nen_cung_hang_theo_thu_tu_den() {
        let hd = HangDoiTuXa::voi_tran(8, Duration::from_secs(30));
        let dang_chay = hd.vao("gpu", 1, HangUuTien::Gap).await.expect("lượt đầu");
        let xep = |h: HangUuTien| {
            let hd = Arc::clone(&hd);
            tokio::spawn(async move { hd.vao("gpu", 1, h).await })
        };
        let nen1 = xep(HangUuTien::Nen);
        doi_so_cho(&hd, "gpu", 1).await;
        let nen2 = xep(HangUuTien::Nen);
        doi_so_cho(&hd, "gpu", 2).await;
        let gap1 = xep(HangUuTien::Gap);
        doi_so_cho(&hd, "gpu", 3).await;
        let gap2 = xep(HangUuTien::Gap);
        doi_so_cho(&hd, "gpu", 4).await;

        let mut thu_tu = Vec::new();
        let mut ve = dang_chay;
        for (ten, viec) in [("gap1", gap1), ("gap2", gap2), ("nen1", nen1), ("nen2", nen2)] {
            drop(ve);
            ve = viec.await.expect("join").expect("vé");
            thu_tu.push(ten);
        }
        assert_eq!(thu_tu, ["gap1", "gap2", "nen1", "nen2"]);
        assert_eq!(so_cho(&hd, "gpu"), 0);
        drop(ve);
        assert!(hd.thu_vao("gpu", 1).is_some(), "hết người chờ thì chỗ về hàng");
    }

    /// Người chờ bỏ đi (bị huỷ) không giữ chỗ: chỗ trao tiếp cho người kế, kể cả khi bỏ đi đúng lúc được trao.
    #[tokio::test]
    async fn nguoi_cho_bo_di_thi_cho_trao_nguoi_ke() {
        let hd = HangDoiTuXa::voi_tran(8, Duration::from_secs(30));
        let ve = hd.vao("gpu", 1, HangUuTien::Gap).await.expect("lượt đầu");
        let hd2 = Arc::clone(&hd);
        let bo_di = tokio::spawn(async move { hd2.vao("gpu", 1, HangUuTien::Gap).await.map(|_| ()) });
        doi_so_cho(&hd, "gpu", 1).await;
        let hd3 = Arc::clone(&hd);
        let ke = tokio::spawn(async move { hd3.vao("gpu", 1, HangUuTien::Nen).await });
        doi_so_cho(&hd, "gpu", 2).await;
        bo_di.abort();
        let _ = bo_di.await;
        assert_eq!(so_cho(&hd, "gpu"), 1, "lượt bỏ đi đã rời hàng");
        drop(ve);
        let _ve = ke.await.expect("join").expect("người kế được chạy");

        // Trao vé cho người chờ đã bỏ đi (đầu nhận bị huỷ): vé quay về và đi tiếp, không mất chỗ.
        let hang = hd.hang("x", 1);
        let (gui, nhan) = oneshot::channel();
        hang.khoa().con_cho = 0;
        hang.khoa().cho.insert((HangUuTien::Gap, 1), gui);
        drop(nhan);
        Hang::tra_cho(&hang);
        assert_eq!(hang.khoa().con_cho, 1);
    }

    /// Hạng chỉ đặt được bằng mã máy chủ: ngoài `nen` là gấp, trong `nen` là nền, kể cả qua nhiều tầng await.
    #[tokio::test]
    async fn hang_mac_dinh_gap_chi_nen_khi_ma_may_chu_dat() {
        assert_eq!(hang_hien_tai(), HangUuTien::Gap);
        let trong = nen(async {
            tokio::task::yield_now().await;
            hang_hien_tai()
        })
        .await;
        assert_eq!(trong, HangUuTien::Nen);
        assert_eq!(hang_hien_tai(), HangUuTien::Gap);
    }

    #[test]
    fn tra_tam_cho_chung_roi_lay_lai_khi_huy() {
        let bo = crate::xac_thuc::BoDemDongThoi::moi(Some(1), None);
        let giu = bo.giu_cho(None).expect("chỗ đầu");
        assert!(bo.giu_cho(None).is_err(), "đầy trần");
        let tra = bo.tam_tra_cho_chung();
        let khac = bo.giu_cho(None).expect("lượt khác dùng được chỗ vừa trả");
        drop(khac);
        drop(tra);
        assert_eq!(bo.dang_chay().0, 1, "huỷ tay cầm trả tạm thì lấy lại đúng một chỗ");
        drop(giu);
        assert_eq!(bo.dang_chay().0, 0);
    }
}
