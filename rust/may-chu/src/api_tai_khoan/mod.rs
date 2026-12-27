//! Các tuyến quản trị tài khoản `/api/tai-khoan/*` (31 tuyến).

mod dang_nhap_tay;
pub mod hang_loat;
pub mod kho_tk;
pub mod may_dang_nhap;
pub mod tu_dang_nhap_lai;
pub mod tuyen_luu;
pub mod tuyen_vanhanh;

use axum::Router;
use axum::routing::{delete, get, post, put};

use crate::AppState;

pub use self::hang_loat::TrangThaiTaiKhoan;

/// Dựng router cho toàn bộ 31 tuyến `/api/tai-khoan/*`.
pub fn tao_router() -> Router<AppState> {
    Router::new()
        .route(
            "/api/tai-khoan/da-luu",
            get(tuyen_luu::liet_ke_da_luu).post(tuyen_luu::luu_da_luu),
        )
        .route(
            "/api/tai-khoan/da-luu/dang-nhap-theo-module",
            post(tuyen_vanhanh::dang_nhap_theo_module),
        )
        .route(
            "/api/tai-khoan/da-luu/{id}",
            delete(tuyen_luu::xoa_da_luu),
        )
        .route(
            "/api/tai-khoan/da-luu/{id}/chi-tiet",
            get(tuyen_luu::chi_tiet_da_luu),
        )
        .route(
            "/api/tai-khoan/da-luu/{id}/chi-tiet/lam-moi",
            post(tuyen_luu::lam_moi_chi_tiet),
        )
        .route(
            "/api/tai-khoan/da-luu/{id}/lien-ket-codex",
            post(tuyen_luu::lien_ket_codex),
        )
        .route(
            "/api/tai-khoan/da-luu/{id}/lien-ket-codex/hoan-tat",
            post(tuyen_luu::hoan_tat_codex),
        )
        .route(
            "/api/tai-khoan/da-luu/{id}/thu-lai-codex",
            post(tuyen_luu::thu_lai_codex),
        )
        .route(
            "/api/tai-khoan/da-luu/{id}/phien-web",
            put(tuyen_luu::phien_web).delete(tuyen_luu::phien_web),
        )
        .route(
            "/api/tai-khoan/da-luu/{id}/phien-web/mo",
            post(dang_nhap_tay::mo).get(dang_nhap_tay::mo),
        )
        .route(
            "/api/tai-khoan/da-luu/{id}/tam-dung",
            post(tuyen_luu::tam_dung_da_luu),
        )
        .route(
            "/api/tai-khoan/da-luu/{id}/dang-nhap",
            post(tuyen_vanhanh::dang_nhap_da_luu),
        )
        .route(
            "/api/tai-khoan/da-luu/{id}/ma-2fa",
            post(tuyen_vanhanh::gui_ma_2fa),
        )
        .route(
            "/api/tai-khoan/da-luu/{id}/dang-nhap-trang-thai",
            get(tuyen_vanhanh::trang_thai_dang_nhap),
        )
        .route("/api/tai-khoan/tong-quan", get(tuyen_luu::tong_quan))
        .route("/api/tai-khoan/nhom-loai", get(tuyen_luu::nhom_loai))
        .route(
            "/api/tai-khoan/bang-phan-loai",
            get(tuyen_luu::bang_phan_loai),
        )
        .route("/api/tai-khoan/duong-dung", get(tuyen_luu::duong_dung))
        .route("/api/tai-khoan/han-muc", get(tuyen_luu::han_muc))
        .route("/api/tai-khoan/luong-dung", get(tuyen_luu::luong_dung))
        .route("/api/tai-khoan/bi-mat", post(tuyen_luu::lay_bi_mat))
        .route(
            "/api/tai-khoan/tu-dang-nhap-lai",
            get(tuyen_vanhanh::lay_tu_dang_nhap_lai).put(tuyen_vanhanh::dat_tu_dang_nhap_lai),
        )
        .route(
            "/api/tai-khoan/dan-hang-loat",
            post(tuyen_vanhanh::dan_hang_loat),
        )
        .route(
            "/api/tai-khoan/dang-nhap-hang-loat/bat-dau",
            post(tuyen_vanhanh::bat_dau_hang_loat),
        )
        .route(
            "/api/tai-khoan/dang-nhap-hang-loat/trang-thai",
            get(tuyen_vanhanh::trang_thai_hang_loat),
        )
        .route(
            "/api/tai-khoan/dang-nhap-hang-loat/dung",
            post(tuyen_vanhanh::dung_hang_loat),
        )
        .route(
            "/api/tai-khoan/dang-nhap-tu-dong/bat-dau",
            post(tuyen_vanhanh::bat_dau_tu_dong),
        )
        .route("/api/tai-khoan/khoi-phuc", post(tuyen_vanhanh::khoi_phuc))
        .route(
            "/api/tai-khoan/khoi-phuc/trang-thai",
            get(tuyen_vanhanh::trang_thai_khoi_phuc),
        )
        .route(
            "/api/tai-khoan/khoi-phuc/xoa-can-nguoi",
            post(tuyen_vanhanh::xoa_can_nguoi),
        )
        .route("/api/tai-khoan/tai-dung", post(tuyen_vanhanh::tai_dung))
}
