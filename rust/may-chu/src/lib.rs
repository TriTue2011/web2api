//! Khung máy chủ Rust thuần cho web2api.

#![forbid(unsafe_code)]

pub mod agy_cli;
pub mod claude_cli;
pub mod api_danh_tinh;
pub mod api_khoa_phien;
pub mod api_tai_khoan;
pub mod api_trinh_duyet;
pub mod api_he_thong;
pub mod api_modules;
pub mod api_nguon_git;
pub mod bao_mat;
pub mod be_tai_khoan;
pub mod model_theo_tk;
pub mod che_log;
pub mod chatgpt_web;
pub mod chuyen_tiep_openai;
pub mod claude_web;
pub mod codex;
mod doc_sse;
pub mod cau_hinh;
pub mod cong_mcp;
pub mod crypto;
pub mod gemini_veo;
pub mod gemini_web;
pub mod google_flow;
pub mod kho;
pub mod kho_module;
pub mod kho_web;
pub mod ky_nang;
pub mod loi;
pub mod luong_dung;
pub mod module_dung_san;
pub mod anh_ai;
pub mod module_rust;
pub mod grok_cli;
pub mod grok_web;
pub mod hang_doi_tu_xa;
pub mod khoi_phuc_quan_tri;
mod hoi_ai;
mod cong_cu_gia_lap;
mod hop_dong_json;
pub mod meta_ai;
mod tep_dinh_kem;
pub mod tao_tep;
pub mod tao_video;
pub mod muse_web;
pub mod nen_tar_gz;
pub mod nha_cung_cap;
pub mod quan_tri;
pub mod rieng_tu;
mod sach_dau_ra;
pub mod ssrf;
mod so_chu;
pub mod thoi_gian;
mod tin_chat;
pub mod tuyen;
pub mod yeu_cau_tep;
pub mod v1_khac;
mod v1_model_module;
mod ollama;
pub mod v1_messages;
pub mod v1_search;
pub mod v1_responses;
pub mod v1_tep;
pub mod viettel_ai;
pub mod web;
pub mod xac_thuc;
pub mod xac_thuc_web;

mod host;

use std::sync::Arc;
use std::time::Duration;

use axum::Router;
use axum::body::Body;
use axum::extract::DefaultBodyLimit;
use axum::http::Request;
use axum::middleware::{from_fn, from_fn_with_state};
use axum::routing::{any, delete, get};
use tower_http::trace::TraceLayer;

use crate::cau_hinh::CauHinh;
use crate::crypto::{BoBamSha256, BoBamSha256Thuc, BoGiaiMaKhoa, BoGiaiMaW2a1};
use crate::gemini_web::GeminiWebProvider;
use crate::nha_cung_cap::SoNhaCungCap;
use crate::xac_thuc::{BoDemDongThoi, KhoXacThuc};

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
    pub api_tai_khoan: Arc<api_tai_khoan::TrangThaiTaiKhoan>,
    pub api_trinh_duyet: Arc<api_trinh_duyet::TrangThaiTrinhDuyet>,
    pub quan_tri: Arc<quan_tri::TrangThaiQuanTri>,
    pub web: web::Web,
    pub bo_dem_dong_thoi: Arc<BoDemDongThoi>,
    /// Hàng chờ theo từng module từ xa (`gioi_han_dong_thoi`).
    pub hang_doi_tu_xa: Arc<hang_doi_tu_xa::HangDoiTuXa>,
    pub http_client: reqwest::Client,
    pub bo_giai_ma: Arc<dyn BoGiaiMaKhoa>,
    pub bo_bam: Arc<dyn BoBamSha256>,
    pub nha_cung_cap: Arc<SoNhaCungCap>,
    pub he_thong: Arc<api_he_thong::TrangThaiDoTaiNguyen>,
    pub modules: Arc<kho_module::TrangThaiModule>,
    pub module_rust: Arc<module_rust::TrangThaiModuleRust>,
    pub nguon_git: Arc<api_nguon_git::TrangThaiNguonGit>,
    pub cong_mcp: Arc<cong_mcp::TrangThaiMcp>,
}

impl AppState {
    /// Khởi tạo `AppState` với bộ băm SHA-256 và giải mã AES-256-GCM (W2A1) tương thích với kho Python.
    pub fn moi(cau_hinh: CauHinh) -> anyhow::Result<Self> {
        Self::voi_crypto(
            cau_hinh,
            Arc::new(BoGiaiMaW2a1),
            Arc::new(BoBamSha256Thuc),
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
        let nha_cung_cap = SoNhaCungCap::moi();
        nha_cung_cap.dang_ky(Arc::new(GeminiWebProvider::khoi_tao(
            &cau_hinh,
            bo_giai_ma.as_ref(),
        )));
        module_dung_san::dang_ky_tat_ca(&cau_hinh, bo_giai_ma.as_ref(), &nha_cung_cap);
        codex::dang_ky(&cau_hinh, bo_giai_ma.as_ref(), &nha_cung_cap);
        claude_web::dang_ky(&cau_hinh, bo_giai_ma.as_ref(), &nha_cung_cap);
        grok_cli::dang_ky(&cau_hinh, bo_giai_ma.as_ref(), &nha_cung_cap);
        grok_web::dang_ky(&cau_hinh, bo_giai_ma.as_ref(), &nha_cung_cap);
        chatgpt_web::dang_ky(&cau_hinh, bo_giai_ma.as_ref(), &nha_cung_cap);
        meta_ai::dang_ky(&cau_hinh, bo_giai_ma.as_ref(), &nha_cung_cap);
        muse_web::dang_ky(&cau_hinh, bo_giai_ma.as_ref(), &nha_cung_cap);
        // Antigravity chạy thẳng lệnh `agy` trên máy này; máy không có lệnh đó và không khai AGY_HOMES thì không đăng ký.
        if let Some(mut cfg_agy) = agy_cli::CauHinhAgy::tu_moi_truong() {
            cfg_agy.cho_phep_loopback = cau_hinh.cho_phep_loopback;
            // Địa chỉ và khoá dịch vụ đăng nhập tự động: dùng cấu hình chung của máy đăng nhập (trang Module),
            // biến AGY_MAY_DANG_NHAP_* chỉ còn là ghi đè.
            if (cfg_agy.may_dang_nhap_url.is_none() || cfg_agy.may_dang_nhap_khoa.is_none())
                && let Ok(Some(dv)) = gemini_web::khoi_phuc::doc_cau_hinh_may_dang_nhap(
                    &cau_hinh,
                    bo_giai_ma.as_ref(),
                )
            {
                cfg_agy.may_dang_nhap_url.get_or_insert(dv.base_url);
                cfg_agy.may_dang_nhap_khoa.get_or_insert(dv.khoa_dich_vu);
            }
            agy_cli::dang_ky(cfg_agy, &cau_hinh, bo_giai_ma.as_ref(), &nha_cung_cap);
        }
        if let Some(cfg) = claude_cli::CauHinhClaude::tu_moi_truong(&cau_hinh.data_dir) {
            nha_cung_cap.dang_ky(claude_cli::ClaudeCli::khoi_tao(cfg));
        }
        let kho_web = Arc::new(kho_web::KhoWeb::moi(Arc::new(cau_hinh.clone())));
        let web = web::Web::moi(cau_hinh.web_dir.clone());
        let he_thong = Arc::new(api_he_thong::TrangThaiDoTaiNguyen::default());
        let modules = Arc::new(kho_module::TrangThaiModule::moi());
        let nguon_git = Arc::new(api_nguon_git::TrangThaiNguonGit::moi(&cau_hinh));
        let state = Self {
            cau_hinh,
            kho_xac_thuc: KhoXacThuc::moi(),
            kho_web,
            xac_thuc_web: Arc::new(xac_thuc_web::TrangThaiWeb::default()),
            api_tai_khoan: Arc::new(api_tai_khoan::TrangThaiTaiKhoan::default()),
            api_trinh_duyet: Arc::new(api_trinh_duyet::TrangThaiTrinhDuyet::default()),
            quan_tri: Arc::new(quan_tri::TrangThaiQuanTri::moi()),
            web,
            bo_dem_dong_thoi,
            hang_doi_tu_xa: hang_doi_tu_xa::HangDoiTuXa::moi(),
            http_client,
            bo_giai_ma,
            bo_bam,
            nha_cung_cap: Arc::new(nha_cung_cap),
            he_thong,
            modules,
            nguon_git,
            module_rust: Arc::default(),
            cong_mcp: Arc::new(cong_mcp::TrangThaiMcp::default()),
        };
        api_tai_khoan::tuyen_luu::dong_bo_tam_dung(&state);
        module_rust::nap_tu_dia(&state);
        Ok(state)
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
    // Ghi MẪU tuyến chứ không ghi đường thật: có tuyến mang bí mật ngay trong đường (webhook, vé), và đường gõ sai cũng có thể
    // chứa bí mật nên không khớp tuyến nào thì không chép lại.
    let mau = req.extensions().get::<axum::extract::MatchedPath>().map_or("(không khớp tuyến)", |m| m.as_str());
    tracing::info_span!("http", method = %req.method(), path = mau)
}

/// Dựng `Router` Axum hoàn chỉnh cùng middleware bảo mật và trace an toàn.
pub fn tao_router(state: AppState) -> Router {
    Router::new()
        .route("/healthz", get(tuyen::health))
        .route("/health", get(tuyen::health))
        .route("/v1/models", any(tuyen::v1_models_dispatch))
        .route("/v1/chat/completions", any(tuyen::v1_chat_dispatch))
        .route("/v1/responses", any(v1_responses::v1_responses))
        .route("/v1/messages", any(v1_messages::v1_messages))
        .route("/api/tags", get(ollama::tags))
        .route("/api/show", axum::routing::post(ollama::show))
        .route("/api/chat", axum::routing::post(ollama::chat))
        .route("/api/version", get(ollama::version))
        .route("/v1/search", any(v1_search::v1_search))
        .route("/v1/ppt/generations", any(tao_tep::v1_ppt))
        .route("/v1/psd/generations", any(tao_tep::v1_psd))
        .route("/v1/editable-file-tasks", any(tao_tep::v1_tac_vu))
        .route("/v1/editable-file-tasks/{id}", delete(tao_tep::v1_xoa))
        .route("/files/{loai}/{ma}/{ten}", get(tao_tep::tai))
        .route("/v1/embeddings", any(v1_khac::v1_embeddings))
        .route("/v1/rerank", any(v1_khac::v1_rerank))
        .route("/v1/images/generations", any(v1_khac::v1_anh))
        .route("/v1/audio/speech", any(v1_khac::v1_noi))
        .route("/v1/audio/music", any(v1_khac::v1_nhac))
        // Multipart: trần thân do chính handler đếm (WEB2API_THAN_TOI_DA_MB); tắt trần mặc định 2 MB của axum.
        .route("/v1/videos", any(tao_video::v1_tao).layer(DefaultBodyLimit::disable()))
        .route("/v1/videos/{ma}", any(tao_video::v1_trang_thai))
        .route("/v1/videos/{ma}/content", any(tao_video::v1_noi_dung))
        .route("/v1/audio/transcriptions", any(v1_tep::v1_nghe).layer(DefaultBodyLimit::disable()))
        .route("/v1/images/edits", any(v1_tep::v1_anh_sua).layer(DefaultBodyLimit::disable()))
        .route("/v1", any(tuyen::v1_khong_co))
        .route("/v1/{*duong}", any(tuyen::v1_khong_co))
        .merge(xac_thuc_web::tao_router())
        .merge(api_khoa_phien::tao_router())
        .merge(api_danh_tinh::tao_router())
        .merge(api_tai_khoan::tao_router())
        .merge(api_trinh_duyet::tao_router())
        .merge(api_he_thong::tao_router())
        .merge(api_modules::tao_router())
        .merge(api_nguon_git::tao_router())
        .merge(quan_tri::tao_router())
        .merge(rieng_tu::tao_router())
        .merge(cong_mcp::tao_router())
        .route("/api", any(tuyen::api_quan_tri))
        .route("/api/{*duong}", any(tuyen::api_quan_tri))
        .route("/m/{id}/{*duong}", get(web::phuc_vu_module))
        .fallback(web::phuc_vu)
        .layer(from_fn_with_state(state.clone(), host::kiem_tra))
        .with_state(state)
        .layer(from_fn(bao_mat::middleware_tieu_de_bao_mat))
        .layer(TraceLayer::new_for_http().make_span_with(tao_span_http))
}

#[cfg(test)]
mod tests {
    use std::io::Write;
    use std::sync::{Arc, Mutex};

    use tower::ServiceExt as _;

    use super::*;

    #[derive(Clone, Default)]
    struct So(Arc<Mutex<Vec<u8>>>);

    impl Write for So {
        fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
            self.0.lock().expect("khoá").extend_from_slice(b);
            Ok(b.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    #[tokio::test]
    async fn nhat_ky_http_khong_chep_bi_mat_nam_trong_duong() {
        let so = So::default();
        let ghi = so.clone();
        let sub = tracing_subscriber::fmt().with_max_level(tracing::Level::TRACE).with_writer(move || ghi.clone()).finish();
        let _giu = tracing::subscriber::set_default(sub);
        let app = Router::new()
            .route("/api/webhook/{module}/{ma}", get(|| async { tracing::warn!("trong tuyến") }))
            .layer(TraceLayer::new_for_http().make_span_with(tao_span_http));
        for duong in ["/api/webhook/zalo-bot/BI-MAT-GIA", "/api/webhok/zalo-bot/BI-MAT-GIA"] {
            app.clone().oneshot(Request::get(duong).body(Body::empty()).expect("yêu cầu")).await.expect("trả lời");
        }
        let chu = String::from_utf8(so.0.lock().expect("khoá").clone()).expect("utf-8");
        assert!(chu.contains("/api/webhook/{module}/{ma}") && chu.contains("không khớp tuyến"), "{chu}");
        assert!(!chu.contains("BI-MAT-GIA"), "{chu}");
    }
}
