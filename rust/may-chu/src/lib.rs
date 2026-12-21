//! Khung máy chủ Rust thuần cho web2api.

#![forbid(unsafe_code)]

pub mod bao_mat;
pub mod cau_hinh;
pub mod crypto;
pub mod gemini_web;
pub mod kho;
pub mod kho_web;
pub mod loi;
pub mod nha_cung_cap;
pub mod ssrf;
pub mod thoi_gian;
pub mod tuyen;
pub mod web;
pub mod xac_thuc;
pub mod xac_thuc_web;

mod host;

use std::sync::Arc;
use std::time::Duration;

use axum::Router;
use axum::body::Body;
use axum::http::Request;
use axum::middleware::{from_fn, from_fn_with_state};
use axum::routing::{any, get};
use loi_openai_thuan_rs::thuan::{TRAN_TOKEN, nhac_lai};
use tower_http::trace::TraceLayer;

use crate::cau_hinh::CauHinh;
use crate::crypto::{BoBamSha256, BoBamSha256That, BoGiaiMaKhoa, BoGiaiMaKhoaThat};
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
    pub kho_web: Arc<kho_web::KhoWeb>,
    pub xac_thuc_web: Arc<xac_thuc_web::TrangThaiWeb>,
    pub web: web::Web,
    pub bo_dem_dong_thoi: Arc<BoDemDongThoi>,
    pub http_client: reqwest::Client,
    pub bo_giai_ma: Arc<dyn BoGiaiMaKhoa>,
    pub bo_bam: Arc<dyn BoBamSha256>,
    pub nha_cung_cap: Arc<SoNhaCungCap>,
}

impl AppState {
    /// Dùng SHA-256 và AES-256-GCM tương thích với kho Python.
    pub fn moi(cau_hinh: CauHinh) -> anyhow::Result<Self> {
        Self::voi_crypto(
            cau_hinh,
            Arc::new(BoGiaiMaKhoaThat),
            Arc::new(BoBamSha256That),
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
        let kho_web = Arc::new(kho_web::KhoWeb::moi(Arc::new(cau_hinh.clone())));
        let web = web::Web::moi(cau_hinh.web_dir.clone());
        Ok(Self {
            cau_hinh,
            kho_xac_thuc: KhoXacThuc::moi(),
            kho_web,
            xac_thuc_web: Arc::new(xac_thuc_web::TrangThaiWeb::default()),
            web,
            bo_dem_dong_thoi,
            http_client,
            bo_giai_ma,
            bo_bam,
            nha_cung_cap: Arc::new(nha_cung_cap),
        })
    }

    /// Kiểm tra khoá chính và chuẩn bị khoá quản trị, mã thiết lập trước khi mở cổng.
    pub fn kiem_tra_khoi_dong(&self) -> anyhow::Result<()> {
        kho::lay_khoa_chinh(&self.cau_hinh).map_err(|e| anyhow::anyhow!(e))?;
        self.kho_web.khoi_tao_admin_key(&self.kho_xac_thuc)?;
        if let Err(loi) = self.kho_web.khoi_tao_thiet_lap() {
            tracing::warn!(ma = loi.code.as_deref().unwrap_or("setup_unavailable"),
                "Không chuẩn bị được mã thiết lập. Tuyến thiết lập kiểm tra lại kho khi có yêu cầu.");
        }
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
        .merge(xac_thuc_web::tao_router())
        .route("/api", any(tuyen::api_quan_tri))
        .route("/api/{*duong}", any(tuyen::api_quan_tri))
        .fallback(web::phuc_vu)
        .layer(from_fn_with_state(state.clone(), host::kiem_tra))
        .with_state(state)
        .layer(from_fn(bao_mat::middleware_tieu_de_bao_mat))
        .layer(TraceLayer::new_for_http().make_span_with(tao_span_http))
}
