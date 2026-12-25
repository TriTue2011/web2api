//! Bản công khai của phần gửi qua chatgpt2api: không có dịch vụ nào, mọi lượt gọi thẳng chatgpt.com.
//!
//! Phần nối chatgpt2api thật chỉ chạy ở máy của chủ kho (cùng lý do với BotGuard: kho công khai không kèm công cụ vượt chống bot).
//! Tệp này giữ đúng giao diện của nó để `mod.rs` dịch được như nhau ở cả hai nơi; `DichVu` không có giá trị nào, nên mọi nhánh
//! «có dịch vụ» trong `mod.rs` không bao giờ chạy.

use std::time::Duration;

use serde_json::Value;

use super::TaiKhoan;
use super::goi::Hong;
use crate::anh_ai::yeu_cau::{AnhVao, YeuCau};
use crate::cau_hinh::CauHinh;
use crate::tin_chat::Tin;

pub(super) enum DichVu {}

pub(super) enum LuongDv {}

impl LuongDv {
    pub(super) async fn ke(&mut self) -> Result<Option<String>, Hong> {
        match *self {}
    }
}

impl DichVu {
    pub(super) fn tu_cau_hinh(_: &CauHinh) -> Option<Self> {
        None
    }

    pub(super) async fn song(&self) -> bool {
        match *self {}
    }

    pub(super) async fn chat(&self, _: &TaiKhoan, _: &Value, _: Duration, _: usize) -> Result<LuongDv, Hong> {
        match *self {}
    }

    pub(super) async fn ve(&self, _: &TaiKhoan, _: &YeuCau) -> Result<Vec<Vec<u8>>, Hong> {
        match *self {}
    }

    pub(super) async fn go(&self, _: &TaiKhoan) {
        match *self {}
    }
}

pub(super) fn than_chat(_: &[Tin], _: &[AnhVao], _: &str, _: Option<&str>, _: bool) -> Value {
    Value::Null
}
