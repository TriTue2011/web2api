//! Loa và tivi trong nhà, nhìn từ một module phát nhạc. Module nối tới trình điều khiển thật của loa (Home Assistant) cài trait này;
//! module phát nhạc chỉ biết bài nào, ra loa nào.
//!
//! Đường này không đi qua cổng hành động của lõi, nên nơi gọi phải khai `chi_quan_tri` và tự hỏi `CongNha::kiem_lenh` cho từng loa.

use serde_json::Value;

use super::BoxFuture;

/// Để trống là theo mặc định của trình điều khiển loa.
#[derive(Clone, Default)]
pub struct CachPhat {
    /// 0–1, đặt trước khi phát.
    pub am_luong: Option<f64>,
    /// Trên tivi: `true` mở hình, `false` chỉ lấy tiếng.
    pub co_hinh: Option<bool>,
}

pub enum LenhNhac {
    Phat {
        nguon: String,
        bai: String,
        loa: Vec<String>,
        phien: Option<String>,
        /// Thêm `loa` vào phiên đang phát, các loa cũ không bị ngắt.
        them_loa: bool,
        playlist: Option<String>,
        cach: CachPhat,
    },
    /// Phát trộn cả playlist, mỗi bài một lần.
    TronPlaylist { playlist: String, loa: Vec<String>, cach: CachPhat },
    /// Phát hàng đợi chung của nhà; `tron` để trống là giữ thứ tự đang đặt.
    HangDoiChung { loa: Vec<String>, tron: Option<bool>, cach: CachPhat },
    /// Loa này phát sớm (âm) hay muộn (dương) bao nhiêu mili giây khi phát cùng loa khác.
    ChinhLech { loa: String, mili_giay: i64 },
    ChuyenBai { phien: String, buoc: i64 },
    Dung { phien: String },
    BoLoa(Vec<String>),
}

/// Loa đang làm gì: trạng thái thật và giây đang phát (nếu loa có báo).
pub struct LoaDangPhat {
    pub trang_thai: String,
    pub vi_tri: Option<f64>,
    pub tua_duoc: bool,
    /// Nhận được bài gửi tới. Khác với có nút phát tiếp: nhiều loa chỉ có một trong hai.
    pub nhan_bai: bool,
}

pub trait Loa: Send + Sync {
    /// Mã thiết bị trong lõi của một loa.
    fn ma_thiet_bi(&self, loa: &str) -> String;
    fn xem<'a>(&'a self, loa: &'a str) -> BoxFuture<'a, Option<LoaDangPhat>>;
    fn phat_nhac(&self, lenh: LenhNhac) -> BoxFuture<'_, Result<(), String>>;
    /// Hàng đợi chung của nhà: `None` là đọc, có thân là đổi. Trả `{"queue": {…}, "item": bài vừa chọn}`.
    fn hang_doi(&self, doi: Option<Value>) -> BoxFuture<'_, Result<Value, String>>;
}
