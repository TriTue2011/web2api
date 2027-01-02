//! Dấu riêng tư dùng chung của một lượt: đã đọc dữ liệu hạn chế thì chỉ gọi AI trong mạng nhà.
//!
//! Dấu nằm trong `task_local` với trạng thái chia sẻ theo lượt, chỉ bật lên chứ không hạ xuống được.
//! Phạm vi lồng nhau dùng chung một trạng thái nên thoát phạm vi trong không làm mất dấu của lượt ngoài.

use std::future::Future;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use crate::loi::LoiApi;

tokio::task_local! {
    static DAU: Arc<AtomicBool>;
}

/// Mở phạm vi một lượt. Đang ở trong phạm vi thì dùng chung dấu hiện có, không tạo dấu mới.
pub async fn trong_pham_vi_luot<F: Future>(f: F) -> F::Output {
    if DAU.try_with(|_| ()).is_ok() {
        f.await
    } else {
        DAU.scope(Arc::new(AtomicBool::new(false)), f).await
    }
}

/// Bật dấu «chỉ trong nhà» cho lượt hiện tại. Không có đường hạ dấu trong cùng lượt.
/// Trả `false` khi chưa mở phạm vi lượt: nơi gọi phải mở phạm vi ở đầu lượt rồi bật lại,
/// không được coi như đã khoá.
pub fn bat_chi_trong_nha() -> bool {
    DAU.try_with(|d| d.store(true, Ordering::SeqCst)).is_ok()
}

/// Lượt hiện tại đã bị khoá chỉ gọi AI trong nhà chưa.
pub fn chi_trong_nha() -> bool {
    DAU.try_with(|d| d.load(Ordering::SeqCst)).unwrap_or(false)
}

/// Chạy tác vụ nền mang theo dấu của lượt hiện tại, kể cả khi dấu bật sau lúc tách task
/// (trạng thái chia sẻ nên tác vụ con thấy lần bật đó).
pub fn chay_nen<F>(f: F) -> tokio::task::JoinHandle<F::Output>
where
    F: Future + Send + 'static,
    F::Output: Send + 'static,
{
    let dau = DAU.try_with(Clone::clone).unwrap_or_else(|_| Arc::new(AtomicBool::new(false)));
    tokio::spawn(DAU.scope(dau, f))
}

/// Lỗi chung khi lượt đã khoá mà đích không chứng minh được là trong nhà.
pub(crate) fn loi_chi_trong_nha() -> LoiApi {
    LoiApi::new(403, "Dữ liệu này chỉ dùng AI trong nhà.", Some("permission_error"), Some("chi_trong_nha"))
}

/// Chốt tại biên gửi: có dấu thì đích phải chứng minh được là trong nhà mới qua.
pub(crate) fn kiem_dich(trong_nha: bool) -> Result<(), LoiApi> {
    if chi_trong_nha() && !trong_nha {
        return Err(loi_chi_trong_nha());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn dau_tang_mot_chieu_va_long_nhau_khong_mat() {
        trong_pham_vi_luot(async {
            assert!(!chi_trong_nha());
            bat_chi_trong_nha();
            assert!(chi_trong_nha());
            trong_pham_vi_luot(async {
                assert!(chi_trong_nha());
            })
            .await;
            assert!(chi_trong_nha(), "thoát phạm vi trong không hạ dấu");
        })
        .await;
        assert!(!chi_trong_nha(), "ngoài phạm vi lượt không còn dấu");
    }

    #[tokio::test]
    async fn hai_luot_dong_thoi_doc_lap() {
        let a = chay_nen(trong_pham_vi_luot(async {
            bat_chi_trong_nha();
            tokio::task::yield_now().await;
            chi_trong_nha()
        }));
        let b = chay_nen(trong_pham_vi_luot(async {
            tokio::task::yield_now().await;
            chi_trong_nha()
        }));
        assert!(a.await.expect("lượt a"));
        assert!(!b.await.expect("lượt b"));
    }

    #[tokio::test]
    async fn tac_vu_con_thay_dau_ke_ca_bat_sau() {
        trong_pham_vi_luot(async {
            let con = chay_nen(async {
                tokio::task::yield_now().await;
                chi_trong_nha()
            });
            bat_chi_trong_nha();
            assert!(con.await.expect("tác vụ con"));
        })
        .await;
    }

    #[tokio::test]
    async fn cong_lay_truoc_khi_bat_dau_van_bi_chan() {
        // Cổng lấy trước, dấu bật sau: chốt kiểm lúc gửi nên vẫn chặn đích ngoài nhà.
        trong_pham_vi_luot(async {
            assert!(kiem_dich(false).is_ok());
            bat_chi_trong_nha();
            assert_eq!(kiem_dich(false).expect_err("phải chặn").code.as_deref(), Some("chi_trong_nha"));
            assert!(kiem_dich(true).is_ok());
        })
        .await;
    }

    #[tokio::test]
    async fn bat_ngoai_pham_vi_khong_bi_bo_qua_im_lang() {
        assert!(!bat_chi_trong_nha(), "chưa mở phạm vi thì phải báo chưa bật được");
        assert!(!chi_trong_nha());
        trong_pham_vi_luot(async {
            assert!(bat_chi_trong_nha());
            assert!(chi_trong_nha());
        })
        .await;
    }
}
