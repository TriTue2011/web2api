//! Dữ liệu nhỏ của một module trong một tệp JSON 0600: đọc, sửa rồi ghi lại trong một lượt khoá, ghi nguyên tử.

use std::marker::PhantomData;
use std::path::PathBuf;
use std::sync::{Mutex, PoisonError};

use serde::Serialize;
use serde::de::DeserializeOwned;

use crate::quan_tri::tien_ich::ghi_nguyen_tu_quyen;

pub(super) struct KhoTep<T> {
    tep: PathBuf,
    kieu: PhantomData<fn() -> T>,
}

impl<T: Serialize + DeserializeOwned + Default + Clone + PartialEq> KhoTep<T> {
    pub fn moi(tep: PathBuf) -> Self {
        Self { tep, kieu: PhantomData }
    }

    /// Tệp chưa có thì là giá trị mặc định; tệp hỏng thì báo lỗi, không coi là trống kẻo lần ghi sau xoá mất dữ liệu.
    pub fn doc(&self) -> Result<T, String> {
        match std::fs::read(&self.tep) {
            Ok(tho) => serde_json::from_slice(&tho).map_err(|_| "Tệp dữ liệu của module bị hỏng; giữ nguyên tệp, chưa ghi gì.".into()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(T::default()),
            Err(_) => Err("Không đọc được tệp dữ liệu của module.".into()),
        }
    }

    /// Lúc cài lại có hai bản của module cùng sống nên khoá dùng chung cả tiến trình.
    pub fn sua<R>(&self, f: impl FnOnce(&mut T) -> R) -> Result<R, String> {
        static KHOA: Mutex<()> = Mutex::new(());
        let _giu = KHOA.lock().unwrap_or_else(PoisonError::into_inner);
        let cu = self.doc()?;
        let mut moi = cu.clone();
        let ra = f(&mut moi);
        if moi != cu {
            let tho = serde_json::to_vec(&moi).map_err(|_| "Không ghi được dữ liệu của module.")?;
            ghi_nguyen_tu_quyen(&self.tep, &tho, 0o600).map_err(|_| "Không ghi được dữ liệu của module.")?;
        }
        Ok(ra)
    }
}
