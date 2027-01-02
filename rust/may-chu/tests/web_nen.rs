use std::fs;
use std::io::Read;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use axum::body::{Body, Bytes, to_bytes};
use axum::extract::{Request, State};
use axum::http::{Method, StatusCode, header};
use axum::response::Response;
use flate2::read::GzDecoder;

// Dùng trực tiếp hàm phục vụ thật, thay các phụ thuộc ngoài phạm vi phục vụ tệp.
#[allow(dead_code)]
#[path = "../src/web.rs"]
mod web;

#[derive(Clone)]
pub struct AppState {
    web: web::Web,
    cau_hinh: (),
}

mod loi {
    use axum::http::StatusCode;
    use axum::response::{IntoResponse, Response};

    pub struct LoiApi(StatusCode);

    impl LoiApi {
        pub fn new(ma: u16, _: &str, _: Option<&str>, _: Option<&str>) -> Self {
            Self(StatusCode::from_u16(ma).unwrap())
        }
    }

    impl IntoResponse for LoiApi {
        fn into_response(self) -> Response {
            self.0.into_response()
        }
    }
}

mod kho_module {
    use std::path::PathBuf;

    pub fn id_module_hop_le(_: &str) -> bool {
        false
    }

    pub fn thu_muc_web(_: &(), _: &str) -> Option<PathBuf> {
        None
    }
}

mod xac_thuc_web {
    use axum::extract::Request;

    use crate::{AppState, loi::LoiApi};

    // Mô phỏng quyết định từ chối khách để kiểm tra thứ tự gọi trước kho gzip.
    pub fn chan_khach(_: &AppState, req: &Request) -> Result<(), LoiApi> {
        if req.headers().contains_key("authorization") {
            Ok(())
        } else {
            Err(LoiApi::new(403, "Khách bị chặn.", None, None))
        }
    }
}

struct Trang {
    goc: PathBuf,
    state: AppState,
}

impl Trang {
    fn moi() -> Self {
        static SO: AtomicU64 = AtomicU64::new(0);
        let goc = std::env::temp_dir().join(format!(
            "va-102-{}-{}",
            std::process::id(),
            SO.fetch_add(1, Ordering::Relaxed),
        ));
        fs::create_dir(&goc).unwrap();
        let state = AppState {
            web: web::Web::moi(goc.clone()),
            cau_hinh: (),
        };
        Self { goc, state }
    }

    fn ghi(&self, ten: &str, noi_dung: &[u8]) {
        fs::write(self.goc.join(ten), noi_dung).unwrap();
    }

    async fn gui(&self, phuong_thuc: Method, ten: &str, dau: &[(&str, &str)]) -> Response {
        let mut req = Request::builder()
            .method(phuong_thuc)
            .uri(format!("/{ten}"));
        for &(khoa, gia_tri) in dau {
            req = req.header(khoa, gia_tri);
        }
        web::phuc_vu(State(self.state.clone()), req.body(Body::empty()).unwrap()).await
    }

    async fn lay(&self, ten: &str, dau: &[(&str, &str)]) -> Response {
        self.gui(Method::GET, ten, dau).await
    }
}

impl Drop for Trang {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.goc);
    }
}

const GZIP: &[(&str, &str)] = &[("accept-encoding", "gzip")];

async fn than(tra: Response) -> Bytes {
    to_bytes(tra.into_body(), 5 * 1024 * 1024).await.unwrap()
}

async fn giai_nen(tra: Response) -> Vec<u8> {
    assert_eq!(tra.status(), StatusCode::OK);
    assert_eq!(tra.headers()[header::CONTENT_ENCODING], "gzip");
    assert_eq!(tra.headers()[header::VARY], "Accept-Encoding");
    assert!(!tra.headers().contains_key(header::ACCEPT_RANGES));
    let co: usize = tra.headers()[header::CONTENT_LENGTH]
        .to_str().unwrap().parse().unwrap();
    let nen = than(tra).await;
    assert_eq!(nen.len(), co);
    let mut goc = Vec::new();
    GzDecoder::new(&nen[..]).read_to_end(&mut goc).unwrap();
    goc
}

#[tokio::test]
async fn gzip_giai_nen_dung_tep_goc_va_giu_tieu_de() {
    let trang = Trang::moi();
    let goc = b"<script>console.log(123);</script>\n".repeat(128);
    for ten in ["index.html", "a.css", "a.js", "a.json", "a.svg"] {
        trang.ghi(ten, &goc);
        let thuong = trang.lay(ten, &[]).await;
        let nen = trang.lay(ten, GZIP).await;
        for khoa in [
            header::LAST_MODIFIED,
            header::CACHE_CONTROL,
            header::CONTENT_SECURITY_POLICY,
            header::CONTENT_TYPE,
        ] {
            assert_eq!(nen.headers().get(&khoa), thuong.headers().get(&khoa));
        }
        assert!(nen.headers().contains_key(header::LAST_MODIFIED));
        if ten == "index.html" {
            assert!(nen.headers().contains_key(header::CONTENT_SECURITY_POLICY));
        }
        assert_eq!(giai_nen(nen).await, goc);
    }
}

#[tokio::test]
async fn khong_gui_accept_encoding_thi_tra_ban_goc() {
    let trang = Trang::moi();
    let goc = b"const a = 123;\n".repeat(128);
    trang.ghi("a.js", &goc);
    let tra = trang.lay("a.js", &[]).await;
    assert_eq!(tra.status(), StatusCode::OK);
    assert!(!tra.headers().contains_key(header::CONTENT_ENCODING));
    assert_eq!(tra.headers()[header::VARY], "Accept-Encoding");
    assert_eq!(than(tra).await.as_ref(), goc.as_slice());
}

#[tokio::test]
async fn gzip_q_khong_duoc_uu_tien_hon_dau_sao() {
    let trang = Trang::moi();
    let goc = vec![b'a'; 2048];
    trang.ghi("a.js", &goc);
    for gia_tri in ["gzip;q=0", "*;q=0", "gzip;q=0, *", "*, GZip; q=0.000", "br"] {
        let tra = trang.lay("a.js", &[("accept-encoding", gia_tri)]).await;
        assert!(!tra.headers().contains_key(header::CONTENT_ENCODING));
        assert_eq!(tra.headers()[header::VARY], "Accept-Encoding");
        assert_eq!(than(tra).await.as_ref(), goc.as_slice());
    }
    for gia_tri in ["*", "br, *;q=0.5", "*;q=0, gzip;q=0.8", "GZip"] {
        let tra = trang.lay("a.js", &[("accept-encoding", gia_tri)]).await;
        assert_eq!(giai_nen(tra).await, goc);
    }
}

#[tokio::test]
async fn chi_nen_get_va_dung_gioi_han_co_tep() {
    let trang = Trang::moi();
    for co in [1023, 1024, 4 * 1024 * 1024, 4 * 1024 * 1024 + 1] {
        let goc = vec![b'x'; co];
        trang.ghi("a.css", &goc);
        let tra = trang.lay("a.css", GZIP).await;
        assert_eq!(tra.headers()[header::VARY], "Accept-Encoding");
        if (1024..=4 * 1024 * 1024).contains(&co) {
            assert_eq!(giai_nen(tra).await, goc);
        } else {
            assert!(!tra.headers().contains_key(header::CONTENT_ENCODING));
            assert_eq!(than(tra).await.as_ref(), goc.as_slice());
        }
    }
    trang.ghi("a.css", &vec![b'x'; 2048]);
    let tra = trang.gui(Method::HEAD, "a.css", GZIP).await;
    assert_eq!(tra.status(), StatusCode::OK);
    assert!(!tra.headers().contains_key(header::CONTENT_ENCODING));
    assert_eq!(tra.headers()[header::CONTENT_LENGTH], "2048");
    assert_eq!(tra.headers()[header::VARY], "Accept-Encoding");
    assert!(than(tra).await.is_empty());
}

#[tokio::test]
async fn range_js_tra_206_khong_nen() {
    let trang = Trang::moi();
    let goc = b"const a = 123;\n".repeat(128);
    trang.ghi("a.js", &goc);
    assert_eq!(giai_nen(trang.lay("a.js", GZIP).await).await, goc);
    let tra = trang.lay(
        "a.js",
        &[("accept-encoding", "gzip"), ("range", "bytes=3-15")],
    ).await;
    assert_eq!(tra.status(), StatusCode::PARTIAL_CONTENT);
    assert!(!tra.headers().contains_key(header::CONTENT_ENCODING));
    assert_eq!(tra.headers()[header::VARY], "Accept-Encoding");
    assert_eq!(than(tra).await.as_ref(), &goc[3..16]);
}

#[tokio::test]
async fn phim_anh_va_tieng_khong_nen() {
    let trang = Trang::moi();
    let goc = vec![42; 4096];
    for ten in ["a.mp4", "a.png", "a.jpg", "a.mp3"] {
        trang.ghi(ten, &goc);
        let tra = trang.lay(ten, GZIP).await;
        assert_eq!(tra.status(), StatusCode::OK);
        assert!(!tra.headers().contains_key(header::CONTENT_ENCODING));
        assert_eq!(than(tra).await.as_ref(), goc.as_slice());
    }
}

#[tokio::test]
async fn if_modified_since_tra_304_du_da_nho_gzip() {
    let trang = Trang::moi();
    trang.ghi("a.js", &vec![b'x'; 2048]);
    let dau = trang.lay("a.js", GZIP).await;
    let sua_luc = dau.headers()[header::LAST_MODIFIED].to_str().unwrap().to_owned();
    assert_eq!(giai_nen(dau).await, vec![b'x'; 2048]);
    let tra = trang.lay(
        "a.js",
        &[("accept-encoding", "gzip"), ("if-modified-since", &sua_luc)],
    ).await;
    assert_eq!(tra.status(), StatusCode::NOT_MODIFIED);
    assert_eq!(tra.headers()[header::VARY], "Accept-Encoding");
    assert!(!tra.headers().contains_key(header::CONTENT_ENCODING));
    assert!(than(tra).await.is_empty());
}

#[tokio::test]
async fn sua_tep_cung_co_thi_dung_noi_dung_moi() {
    let trang = Trang::moi();
    let cu = vec![b'a'; 2048];
    let moi = vec![b'b'; 2048];
    trang.ghi("a.js", &cu);
    let duong = trang.goc.join("a.js");
    let sua_luc = fs::metadata(&duong).unwrap().modified().unwrap();
    assert_eq!(giai_nen(trang.lay("a.js", GZIP).await).await, cu);
    trang.ghi("a.js", &moi);
    // Đặt giờ sửa khác hẳn, không phụ thuộc độ phân giải đồng hồ của hệ tệp.
    fs::File::options().write(true).open(&duong).unwrap()
        .set_modified(sua_luc + std::time::Duration::from_secs(2)).unwrap();
    assert_eq!(giai_nen(trang.lay("a.js", GZIP).await).await, moi);
}

#[tokio::test]
async fn khach_chua_dang_nhap_bi_chan_truoc_khi_lay_ban_nen() {
    let trang = Trang::moi();
    let goc = b"<p>Trang quan tri</p>\n".repeat(128);
    trang.ghi("Web-moi.dc.html", &goc);
    let hop_le = trang.lay(
        "Web-moi.dc.html",
        &[("accept-encoding", "gzip"), ("authorization", "Bearer thu-nghiem")],
    ).await;
    assert_eq!(giai_nen(hop_le).await, goc);
    let khach = trang.lay("Web-moi.dc.html", GZIP).await;
    assert_eq!(khach.status(), StatusCode::FORBIDDEN);
    assert!(!khach.headers().contains_key(header::CONTENT_ENCODING));
}
