//! Các tuyến quản trị `/api/*` còn lại trên máy chủ Rust thuần.

pub mod combo;
pub(crate) mod combo_code;
pub mod cong_cu;
pub mod dia_chi;
pub mod gui_ra;
pub mod kenh_vao;
pub mod nhat_ky_api;
pub mod phe_duyet;
pub mod sao_luu;
pub mod so_thiet_bi;
pub mod suc_khoe;
pub mod thiet_bi;
pub mod thong_bao;
pub mod tien_ich;
pub mod tim_kiem;
pub mod webhook;

use axum::Router;

use crate::AppState;

/// Trạng thái dùng chung cho toàn bộ các tuyến quản trị `/api/*`.
pub struct TrangThaiQuanTri {
    pub combo: combo::TrangThaiCombo,
    pub sao_luu: sao_luu::TrangThaiSaoLuu,
    pub thiet_bi: thiet_bi::TrangThaiThietBi,
    pub phe_duyet: phe_duyet::TrangThaiPheDuyet,
    pub gui_ra: gui_ra::TrangThaiGuiRa,
    pub webhook: webhook::TrangThaiWebhook,
    pub so_thiet_bi: so_thiet_bi::TrangThaiSoThietBi,
    pub kenh_vao: kenh_vao::TrangThaiKenhVao,
    pub thong_bao: thong_bao::TrangThaiThongBao,
}

impl Default for TrangThaiQuanTri {
    fn default() -> Self {
        Self::moi()
    }
}

impl TrangThaiQuanTri {
    /// Khởi tạo trạng thái mặc định cho tất cả nhóm API quản trị.
    pub fn moi() -> Self {
        Self {
            combo: combo::TrangThaiCombo::moi(),
            sao_luu: sao_luu::TrangThaiSaoLuu::default(),
            thiet_bi: thiet_bi::TrangThaiThietBi::moi(),
            phe_duyet: phe_duyet::TrangThaiPheDuyet::default(),
            gui_ra: gui_ra::TrangThaiGuiRa::moi(),
            webhook: webhook::TrangThaiWebhook::moi(),
            so_thiet_bi: so_thiet_bi::TrangThaiSoThietBi::moi(),
            kenh_vao: kenh_vao::TrangThaiKenhVao::moi(),
            thong_bao: thong_bao::TrangThaiThongBao::default(),
        }
    }
}

/// Dựng `Router` gộp toàn bộ các tuyến quản trị đã chuyển sang Rust.
pub fn tao_router() -> Router<AppState> {
    Router::new()
        .merge(dia_chi::tao_router())
        .merge(nhat_ky_api::tao_router())
        .merge(combo::tao_router())
        .merge(sao_luu::tao_router())
        .merge(thiet_bi::tao_router())
        .merge(phe_duyet::tao_router())
        .merge(tim_kiem::tao_router())
        .merge(cong_cu::tao_router())
        .merge(gui_ra::tao_router())
        .merge(webhook::tao_router())
        .merge(so_thiet_bi::tao_router())
        .merge(kenh_vao::tao_router())
        .merge(thong_bao::tao_router())
        .merge(crate::ky_nang::tao_router())
}
