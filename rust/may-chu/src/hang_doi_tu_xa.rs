//! Giới hạn số lượt chạy cùng lúc của từng module từ xa (`gioi_han_dong_thoi` trong `tu_xa.json`), như `HangDoiDongThoi`
//! của bản Python: quá giới hạn thì xếp hàng theo thứ tự đến; hàng đã đủ chỗ hoặc chờ quá lâu thì trả 429 kèm
//! `Retry-After`. Máy GPU trong nhà chạy một mô hình cho một lượt: gửi dồn chỉ làm mọi lượt cùng chậm hoặc làm tràn bộ nhớ.

use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tokio::sync::{OwnedSemaphorePermit, Semaphore};

use crate::loi::LoiApi;

/// Trần số lượt cùng lúc một module từ xa được khai (bản Python: `TRAN_DONG_THOI_GPU`).
pub const TRAN_DONG_THOI: usize = 8;
const TRAN_HANG_CHO: usize = 64;
const THOI_GIAN_CHO: Duration = Duration::from_secs(30);

struct Hang {
    gioi_han: usize,
    cho_chay: Arc<Semaphore>,
}

pub struct HangDoiTuXa {
    /// Trần TỔNG số lượt đang chờ trên mọi module. Lượt chờ vẫn giữ thân yêu cầu trong bộ nhớ nhưng đã trả tạm chỗ chung của
    /// /v1 (xem `goi_tu_xa`), nên trần này là thứ chặn bộ nhớ: đặt theo từng module thì N module chậm cùng lúc nhân lên N lần.
    tran_hang_cho: usize,
    dang_cho: Arc<AtomicUsize>,
    thoi_gian_cho: Duration,
    theo_module: Mutex<HashMap<String, Arc<Hang>>>,
}

/// Vé chạy một lượt; trả chỗ khi bị huỷ.
pub struct VeChay(#[allow(dead_code)] OwnedSemaphorePermit);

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
        Arc::clone(&self.hang(id, gioi_han).cho_chay).try_acquire_owned().ok().map(VeChay)
    }

    fn hang(&self, id: &str, gioi_han: usize) -> Arc<Hang> {
        let gioi_han = gioi_han.clamp(1, TRAN_DONG_THOI);
        let mut bang = self.theo_module.lock().unwrap_or_else(|e| e.into_inner());
        let hang = bang.entry(id.to_string()).or_insert_with(|| Arc::new(Hang::moi(gioi_han)));
        if hang.gioi_han != gioi_han {
            *hang = Arc::new(Hang::moi(gioi_han));
        }
        Arc::clone(hang)
    }

    /// Lấy chỗ chạy cho module `id`. Giới hạn đổi (khai lại module) thì lượt mới theo giới hạn mới; lượt cũ chạy nốt.
    pub async fn vao(&self, id: &str, gioi_han: usize) -> Result<VeChay, LoiApi> {
        let hang = self.hang(id, gioi_han);
        if let Ok(ve) = Arc::clone(&hang.cho_chay).try_acquire_owned() {
            return Ok(VeChay(ve));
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
        match tokio::time::timeout(self.thoi_gian_cho, Arc::clone(&hang.cho_chay).acquire_owned()).await {
            Ok(Ok(ve)) => Ok(VeChay(ve)),
            Ok(Err(_)) => Err(LoiApi::new(500, "Lỗi nội bộ hàng đợi.", Some("server_error"), Some("internal_error"))),
            Err(_) => Err(qua_tai("Chờ quá lâu trong hàng đợi của module từ xa, thử lại sau.")),
        }
    }
}

impl Hang {
    fn moi(gioi_han: usize) -> Self {
        Self { gioi_han, cho_chay: Arc::new(Semaphore::new(gioi_han)) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NGAN: Duration = Duration::from_millis(50);

    #[tokio::test]
    async fn qua_gioi_han_thi_cho_toi_khi_luot_truoc_tra_cho() {
        let hd = HangDoiTuXa::voi_tran(4, Duration::from_secs(5));
        let mot = hd.vao("a", 1).await.expect("lượt đầu");
        let hd2 = Arc::clone(&hd);
        let hai = tokio::spawn(async move { hd2.vao("a", 1).await.map(|_| ()) });
        tokio::time::sleep(NGAN).await;
        assert!(!hai.is_finished(), "lượt hai phải chờ");
        // Module khác không chung hàng.
        let _khac = tokio::time::timeout(NGAN, hd.vao("b", 1)).await.expect("module khác chạy ngay").expect("vé");
        drop(mot);
        tokio::time::timeout(Duration::from_secs(1), hai).await.expect("lượt hai được chạy").expect("join").expect("vé");
    }

    #[tokio::test]
    async fn hang_day_hoac_cho_qua_lau_thi_429_kem_retry_after() {
        let hd = HangDoiTuXa::voi_tran(1, NGAN);
        let _mot = hd.vao("a", 1).await.expect("lượt đầu");
        let hd2 = Arc::clone(&hd);
        let cho = tokio::spawn(async move { hd2.vao("a", 1).await.map(|_| ()) });
        tokio::time::sleep(NGAN / 5).await;
        let day = hd.vao("a", 1).await.err().expect("hàng đã đủ chỗ");
        assert_eq!(day.ma, 429);
        let qua_gio = cho.await.expect("join").expect_err("chờ quá lâu");
        assert_eq!(qua_gio.ma, 429);
        let resp = axum::response::IntoResponse::into_response(qua_gio);
        assert_eq!(resp.headers()["retry-after"], "1");
        // Lượt quá giờ đã rời hàng: còn chỗ chờ cho lượt sau.
        let hd3 = Arc::clone(&hd);
        let sau = tokio::spawn(async move { hd3.vao("a", 1).await.map(|_| ()) });
        tokio::time::sleep(NGAN / 5).await;
        assert!(!sau.is_finished(), "đang chờ, không bị báo đầy");
    }

    /// Trần chờ là TỔNG mọi module: hai module cùng chậm không được giữ gấp đôi số thân yêu cầu trong bộ nhớ.
    #[tokio::test]
    async fn tran_cho_tinh_chung_moi_module() {
        let hd = HangDoiTuXa::voi_tran(1, Duration::from_secs(5));
        let _a = hd.vao("a", 1).await.expect("a chạy");
        let _b = hd.vao("b", 1).await.expect("b chạy");
        let hd2 = Arc::clone(&hd);
        let cho_a = tokio::spawn(async move { hd2.vao("a", 1).await.map(|_| ()) });
        tokio::time::sleep(NGAN).await;
        assert!(!cho_a.is_finished(), "a xếp hàng");
        // Phải bị từ chối NGAY vì hàng chung đầy, không phải 429 «chờ quá lâu» sau thời gian chờ.
        let day = tokio::time::timeout(NGAN, hd.vao("b", 1)).await.expect("trả ngay").err().expect("hàng chung đã đủ chỗ");
        assert_eq!(day.ma, 429);
        cho_a.abort();
    }

    #[tokio::test]
    async fn khach_bo_di_luc_dang_cho_thi_tra_cho_trong_hang() {
        let hd = HangDoiTuXa::voi_tran(1, Duration::from_secs(5));
        let mot = hd.vao("a", 1).await.expect("lượt đầu");
        let hd2 = Arc::clone(&hd);
        let bo_di = tokio::spawn(async move { hd2.vao("a", 1).await.map(|_| ()) });
        tokio::time::sleep(NGAN).await;
        bo_di.abort();
        let _ = bo_di.await;
        let hd3 = Arc::clone(&hd);
        let sau = tokio::spawn(async move { hd3.vao("a", 1).await.map(|_| ()) });
        tokio::time::sleep(NGAN).await;
        assert!(!sau.is_finished(), "chỗ chờ của lượt bỏ đi đã trả lại: lượt sau được xếp hàng, không bị báo đầy");
        drop(mot);
        tokio::time::timeout(Duration::from_secs(1), sau).await.expect("chạy").expect("join").expect("vé");
    }

    #[tokio::test]
    async fn gioi_han_hai_cho_hai_luot_cung_chay_va_ep_ve_tran() {
        let hd = HangDoiTuXa::voi_tran(4, NGAN);
        let _a = hd.vao("a", 2).await.expect("một");
        let _b = tokio::time::timeout(NGAN, hd.vao("a", 2)).await.expect("hai chạy ngay").expect("vé");
        assert_eq!(hd.vao("a", 2).await.err().map(|e| e.ma), Some(429));
        let mut ve = Vec::new();
        for _ in 0..TRAN_DONG_THOI {
            ve.push(hd.vao("lon", 1000).await.expect("dưới trần"));
        }
        assert_eq!(hd.vao("lon", 1000).await.err().map(|e| e.ma), Some(429));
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
