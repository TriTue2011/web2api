//! Loa và tivi trong nhà, nhìn từ một module phát nhạc. Module nối tới trình điều khiển thật của loa (Home Assistant) cài trait này;
//! module phát nhạc chỉ biết bài nào, ra loa nào.
//!
//! Đường này không đi qua cổng hành động của lõi, nên nơi gọi phải khai `chi_quan_tri` và tự hỏi `CongNha::kiem_lenh` cho từng loa.

use super::BoxFuture;

pub enum LenhNhac {
    Phat {
        nguon: String,
        bai: String,
        loa: Vec<String>,
        phien: Option<String>,
        /// Thêm `loa` vào phiên đang phát, các loa cũ không bị ngắt.
        them_loa: bool,
        playlist: Option<String>,
    },
    ChuyenBai { phien: String, buoc: i64 },
    Dung { phien: String },
    BoLoa(Vec<String>),
}

/// Loa đang làm gì: trạng thái thật và giây đang phát (nếu loa có báo).
pub struct LoaDangPhat {
    pub trang_thai: String,
    pub vi_tri: Option<f64>,
}

pub trait Loa: Send + Sync {
    /// Mã thiết bị trong lõi của một loa.
    fn ma_thiet_bi(&self, loa: &str) -> String;
    fn xem<'a>(&'a self, loa: &'a str) -> BoxFuture<'a, Option<LoaDangPhat>>;
    fn phat_nhac(&self, lenh: LenhNhac) -> BoxFuture<'_, Result<(), String>>;
}
