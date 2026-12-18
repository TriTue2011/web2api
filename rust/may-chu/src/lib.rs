//! Khung máy chủ Rust thuần cho web2api.

#![forbid(unsafe_code)]

pub mod bao_mat;
pub mod cau_hinh;
pub mod crypto;
pub mod gemini_web;
pub mod kho;
pub mod loi;
pub mod nha_cung_cap;
pub mod ssrf;
pub mod thoi_gian;
pub mod tuyen;
pub mod xac_thuc;

use std::sync::Arc;
use std::time::Duration;

use axum::Router;
use axum::body::Body;
use axum::http::Request;
use axum::middleware::from_fn;
use axum::routing::{any, get};
use loi_openai_thuan_rs::thuan::{TRAN_TOKEN, nhac_lai};
use tower_http::trace::TraceLayer;

use crate::cau_hinh::CauHinh;
use crate::crypto::{BoBamChuaDuyet, BoBamSha256, BoGiaiMaChuaDuyet, BoGiaiMaKhoa};
use crate::gemini_web::GeminiWebProvider;
use crate::nha_cung_cap::SoNhaCungCap;
use crate::xac_thuc::{BoDemDongThoi, KhoXacThuc};

/// Phiên bản lõi đọc trực tiếp từ tệp `VERSION` ở gốc kho.
/// Phiên bản đọc từ tệp `VERSION` ở gốc kho (bỏ khoảng trắng/xuống dòng).
pub fn phien_ban() -> &'static str {
    include_str!("../../../VERSION").trim()
}

/// Trạng thái dùng chung cho toàn bộ router Axum.
#[derive(Clone)]
pub struct AppState {
    pub cau_hinh: CauHinh,
    pub kho_xac_thuc: Arc<KhoXacThuc>,
    pub bo_dem_dong_thoi: Arc<BoDemDongThoi>,
    pub http_client: reqwest::Client,
    pub bo_giai_ma: Arc<dyn BoGiaiMaKhoa>,
    pub bo_bam: Arc<dyn BoBamSha256>,
    pub nha_cung_cap: Arc<SoNhaCungCap>,
}

impl AppState {
    /// Khởi tạo `AppState` với cài đặt mặc định đóng-khi-lỗi cho phần băm/giải mã.
    pub fn moi(cau_hinh: CauHinh) -> anyhow::Result<Self> {
        Self::voi_crypto(
            cau_hinh,
            Arc::new(BoGiaiMaChuaDuyet),
            Arc::new(BoBamChuaDuyet),
        )
    }

    /// Khởi tạo `AppState` kèm bộ giải mã/băm tuỳ chọn (dùng trong kiểm thử hoặc khi tích hợp crate đã duyệt).
    pub fn voi_crypto(
        cau_hinh: CauHinh,
        bo_giai_ma: Arc<dyn BoGiaiMaKhoa>,
        bo_bam: Arc<dyn BoBamSha256>,
    ) -> anyhow::Result<Self> {
        let http_client = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(Duration::from_secs(10))
            .timeout(Duration::from_secs(cau_hinh.phan_hoi_toi_da_giay))
            .build()?;
        let bo_dem_dong_thoi = BoDemDongThoi::moi(
            cau_hinh.v1_dong_thoi_toan_cuc,
            cau_hinh.khach_dong_thoi,
        );
        let mut nha_cung_cap = SoNhaCungCap::moi();
        if let Some(gemini_web) =
            GeminiWebProvider::khoi_tao_neu_co(&cau_hinh, bo_giai_ma.as_ref(), http_client.clone())
        {
            nha_cung_cap.dang_ky(Arc::new(gemini_web));
        }
        Ok(Self {
            cau_hinh,
            kho_xac_thuc: KhoXacThuc::moi(),
            bo_dem_dong_thoi,
            http_client,
            bo_giai_ma,
            bo_bam,
            nha_cung_cap: Arc::new(nha_cung_cap),
        })
    }

    /// Kiểm tra cấu hình khoá chính và khoá quản trị khi khởi động (chỉ-đọc, đóng-khi-lỗi).
    pub fn kiem_tra_khoi_dong(&self) -> anyhow::Result<()> {
        kho::lay_khoa_chinh(&self.cau_hinh).map_err(|e| anyhow::anyhow!(e))?;
        self.kho_xac_thuc
            .lay_admin_key(&self.cau_hinh, self.bo_giai_ma.as_ref())
            .map_err(|e| anyhow::anyhow!(e))?;
        Ok(())
    }
}

fn tao_span_http(req: &Request<Body>) -> tracing::Span {
    // Chỉ log method và path đã làm sạch; tuyệt đối không log query string hay Authorization header.
    let path_sach = nhac_lai(req.uri().path(), TRAN_TOKEN);
    tracing::info_span!("http", method = %req.method(), path = %path_sach)
}

/// Dựng `Router` Axum hoàn chỉnh cùng middleware bảo mật và trace an toàn.
pub fn tao_router(state: AppState) -> Router {
    Router::new()
        .route("/healthz", get(tuyen::health))
        .route("/health", get(tuyen::health))
        .route("/v1/models", any(tuyen::v1_models_dispatch))
        .route("/v1/chat/completions", any(tuyen::v1_chat_dispatch))
        .route("/v1", any(tuyen::v1_khong_co))
        .route("/v1/{*duong}", any(tuyen::v1_khong_co))
        .route("/api", any(tuyen::api_quan_tri))
        .route("/api/{*duong}", any(tuyen::api_quan_tri))
        .fallback(tuyen::duong_ngoai_v1)
        .with_state(state)
        .layer(from_fn(bao_mat::middleware_tieu_de_bao_mat))
        .layer(TraceLayer::new_for_http().make_span_with(tao_span_http))
}
