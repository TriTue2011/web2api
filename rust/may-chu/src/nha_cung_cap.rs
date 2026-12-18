//! Giao diện trừu tượng Tầng 1 cho các nhà cung cấp chat dựng sẵn trong lõi Rust.
//!
//! Lõi định tuyến (`/v1/models`, `/v1/chat/completions`) chỉ làm việc qua trait
//! [`NhaCungCapChat`] và sổ [`SoNhaCungCap`], không gắn cứng tên nhà cung cấp cụ thể.

use std::collections::BTreeMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use serde_json::Value;

use crate::kho::{MucCatalog, MucModelSo, ThongTinSnapshot};
use crate::loi::LoiApi;

/// Thông tin một model do nhà cung cấp dựng sẵn công bố.
#[derive(Debug, Clone)]
pub struct ThongTinModel {
    pub id: String,
    pub nhan: Option<String>,
    pub kha_nang: Vec<String>,
}

/// Kết quả trả về của một lượt chat qua nhà cung cấp dựng sẵn.
#[derive(Debug, Clone)]
pub enum PhanHoiChat {
    Json(Vec<u8>),
    Sse(Vec<Vec<u8>>),
}

/// Kiểu tương lai đóng hộp cho phương thức bất đồng bộ của [`NhaCungCapChat`].
pub type BoxFutureChat<'a> = Pin<Box<dyn Future<Output = Result<PhanHoiChat, LoiApi>> + Send + 'a>>;

/// Hợp đồng cho một nhà cung cấp chat thuần Rust dựng sẵn ở Tầng 1.
pub trait NhaCungCapChat: Send + Sync {
    fn id(&self) -> &str;
    fn ten(&self) -> &str;
    fn tien_to(&self) -> &str;
    fn cung_cap(&self) -> Vec<String>;
    fn danh_sach_models(&self) -> Vec<ThongTinModel>;
    fn chat<'a>(&'a self, than: &'a Value, stream: bool) -> BoxFutureChat<'a>;
}

/// Sổ đăng ký các nhà cung cấp chat dựng sẵn theo mã `id`.
#[derive(Default)]
pub struct SoNhaCungCap {
    ds: BTreeMap<String, Arc<dyn NhaCungCapChat>>,
}

impl std::fmt::Debug for SoNhaCungCap {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SoNhaCungCap")
            .field("ids", &self.ds.keys().collect::<Vec<&String>>())
            .finish()
    }
}

impl SoNhaCungCap {
    /// Tạo sổ nhà cung cấp rỗng.
    pub fn moi() -> Self {
        Self::default()
    }

    /// Đăng ký một nhà cung cấp mới vào sổ.
    pub fn dang_ky(&mut self, ncc: Arc<dyn NhaCungCapChat>) {
        self.ds.insert(ncc.id().to_string(), ncc);
    }

    /// Tìm nhà cung cấp theo mã `id`.
    pub fn tim(&self, id: &str) -> Option<Arc<dyn NhaCungCapChat>> {
        self.ds.get(id).cloned()
    }

    /// Hợp nhất danh mục, trạng thái chạy và model của các nhà cung cấp dựng sẵn vào snapshot.
    pub fn gop_vao_snapshot(&self, snap: &mut ThongTinSnapshot) {
        for (id, ncc) in &self.ds {
            snap.catalog.entry(id.clone()).or_insert_with(|| MucCatalog {
                id: id.clone(),
                ten: ncc.ten().to_string(),
                tien_to: ncc.tien_to().to_string(),
                cung_cap: ncc.cung_cap(),
                nguy_hiem: Vec::new(),
            });
            snap.dang_chay.insert(id.clone());

            snap.model_so.entry(id.clone()).or_insert_with(|| {
                ncc.danh_sach_models()
                    .into_iter()
                    .map(|m| MucModelSo {
                        id: m.id,
                        nhan: m.nhan,
                        kha_nang: Some(m.kha_nang),
                        con: true,
                    })
                    .collect()
            });
        }
    }
}
