#![forbid(unsafe_code)]

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime};

use axum::Router;
use axum::body::{Body, to_bytes};
use axum::http::{Method, Request, StatusCode, header};
use base64::{Engine, engine::general_purpose::STANDARD};
use may_chu::{AppState, cau_hinh::CauHinh, tao_router};
use sha2::{Digest, Sha256};
use tower::ServiceExt;

fn router(thu_muc_web: &Path) -> (Router, ThuMucTam) {
    let du_lieu = ThuMucTam::moi();
    let cau_hinh = CauHinh::tu_tra_cuu(|ten| match ten {
        "WEB2API_WEB_DIR" => Some(thu_muc_web.to_str().expect("đường thư mục web").to_string()),
        "WEB2API_DATA" => Some(du_lieu.goc.join("data").to_string_lossy().into_owned()),
        _ => None,
    });
    (tao_router(AppState::moi(cau_hinh).expect("khởi tạo máy chủ")), du_lieu)
}

async fn lay(app: &Router, duong: &str) -> axum::response::Response {
    let req = Request::builder().uri(duong).body(Body::empty()).unwrap();
    app.clone().oneshot(req).await.expect("phản hồi")
}

#[tokio::test]
async fn test_trang_goc_tra_index_cong_khai_co_csp_va_header_bao_mat() {
    let web = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../web");
    let (app, _du_lieu) = router(&web);
    let resp = lay(&app, "/").await;
    assert_eq!(resp.status(), StatusCode::OK);
    let headers = resp.headers();
    assert_eq!(headers[header::CONTENT_TYPE], "text/html; charset=utf-8");
    assert_eq!(headers[header::CACHE_CONTROL], "no-cache");
    assert_eq!(headers[header::X_CONTENT_TYPE_OPTIONS], "nosniff");
    assert_eq!(headers[header::X_FRAME_OPTIONS], "DENY");
    assert_eq!(headers[header::REFERRER_POLICY], "no-referrer");
    assert!(
        headers[header::CONTENT_SECURITY_POLICY]
            .to_str()
            .unwrap()
            .contains("'sha256-")
    );
    let lan_sua_cuoi = headers[header::LAST_MODIFIED].clone();
    let than = to_bytes(resp.into_body(), 1024 * 1024).await.unwrap();
    assert_eq!(than.as_ref(), include_bytes!("../../../web/index.html"));

    let req = Request::builder()
        .method(Method::GET)
        .uri("/")
        .header(header::IF_MODIFIED_SINCE, lan_sua_cuoi)
        .body(Body::empty())
        .unwrap();
    let da_luu = app.clone().oneshot(req).await.unwrap();
    assert_eq!(da_luu.status(), StatusCode::NOT_MODIFIED);
    assert_eq!(da_luu.headers()[header::CACHE_CONTROL], "no-cache");

    let index = lay(&app, "/index.html").await;
    assert_eq!(index.status(), StatusCode::OK);
    assert!(index.headers().contains_key(header::CONTENT_SECURITY_POLICY));

    let query = lay(&app, "/?foo=bar").await;
    assert_eq!(query.status(), StatusCode::OK);

    let head = app
        .clone()
        .oneshot(Request::builder().method(Method::HEAD).uri("/").body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(head.status(), StatusCode::OK);

    let post = app
        .clone()
        .oneshot(Request::builder().method(Method::POST).uri("/").body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(post.status(), StatusCode::METHOD_NOT_ALLOWED);

    for duong in [
        "/Dang-nhap.dc.html",
        "/Thiet-lap.dc.html",
        "/He-thong.dc.html",
    ] {
        let resp = lay(&app, duong).await;
        assert_eq!(resp.status(), StatusCode::OK, "{duong}");
        let csp = resp.headers()[header::CONTENT_SECURITY_POLICY].to_str().unwrap();
        if duong == "/He-thong.dc.html" {
            assert!(
                csp.contains("style-src 'self' 'unsafe-inline' https://fonts.googleapis.com"),
                "{csp}"
            );
        }
    }
    for duong in ["/khung.js", "/khung.css"] {
        let resp = lay(&app, duong).await;
        assert_eq!(resp.status(), StatusCode::OK, "{duong}");
        assert_eq!(resp.headers()[header::CACHE_CONTROL], "no-cache");
        assert!(!resp.headers().contains_key(header::CONTENT_SECURITY_POLICY));
    }
    let api = lay(&app, "/health").await;
    assert_eq!(api.status(), StatusCode::OK);
    assert!(!api.headers().contains_key(header::CONTENT_SECURITY_POLICY));
    assert!(!api.headers().contains_key(header::CACHE_CONTROL));
}

struct ThuMucTam {
    goc: PathBuf,
    web: PathBuf,
}

impl ThuMucTam {
    fn moi() -> Self {
        static DEM: AtomicU64 = AtomicU64::new(0);
        let goc = std::env::temp_dir().join(format!(
            "w2a-test-giao-dien-{}-{}",
            std::process::id(),
            DEM.fetch_add(1, Ordering::Relaxed),
        ));
        let web = goc.join("web");
        fs::create_dir_all(&web).unwrap();
        Self { goc, web }
    }
}

impl Drop for ThuMucTam {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.goc);
    }
}

#[tokio::test]
async fn test_csp_bam_script_noi_tuyen_va_tinh_lai_khi_tep_doi() {
    let tam = ThuMucTam::moi();
    let index = tam.web.join("index.html");
    fs::write(
        &index,
        concat!(
            "<LINK REL='stylesheet' HREF='https://example.org:8443/ao.css'>",
            "<link rel='stylesheet' href='https://example.org:8443/khac.css'>",
            "<link rel='stylesheet' href='http://example.net/ao.css'>",
            "<script src='./khung.js'>không băm nội dung ngoài</script>",
            "<SCRIPT>\r\nconst a = 1;\r\n</SCRIPT>",
        ),
    )
    .unwrap();
    let (app, _du_lieu) = router(&tam.web);
    let cu = lay(&app, "/").await;
    assert_eq!(cu.status(), StatusCode::OK);
    let csp = cu.headers()[header::CONTENT_SECURITY_POLICY].to_str().unwrap();
    let bam = STANDARD.encode(Sha256::digest(b"\nconst a = 1;\n"));
    let doan = format!("script-src 'self' 'unsafe-eval' 'sha256-{bam}'; style-src 'self' 'unsafe-inline' https://example.org:8443;");
    assert!(csp.contains(&doan), "{csp}");
    assert!(!csp.contains("example.net"), "{csp}");
    assert!(csp.contains("connect-src 'self' blob:"), "{csp}");

    fs::write(&index, "<script>const a = 2;</script>").unwrap();
    fs::File::options()
        .write(true)
        .open(&index)
        .unwrap()
        .set_modified(SystemTime::now() + Duration::from_secs(5))
        .unwrap();
    let moi = lay(&app, "/").await;
    assert_eq!(moi.status(), StatusCode::OK);
    let csp_moi = moi.headers()[header::CONTENT_SECURITY_POLICY].to_str().unwrap();
    let bam_moi = STANDARD.encode(Sha256::digest(b"const a = 2;"));
    assert!(csp_moi.contains(&format!("'sha256-{bam_moi}'")), "{csp_moi}");
    assert!(!csp_moi.contains(&bam), "{csp_moi}");
}

#[tokio::test]
async fn test_web_chan_thoat_thu_muc_tra_404() {
    let tam = ThuMucTam::moi();
    let ngoai_web = tam.goc.join("ngoai-web.html");
    fs::write(&ngoai_web, "<html>nằm ngoài thư mục web</html>").unwrap();
    let (app, _du_lieu) = router(&tam.web);
    for duong in ["/..%2f", "/%2e%2E/ngoai-web.html", "/..%5cngoai-web.html"] {
        let resp = lay(&app, duong).await;
        assert_eq!(resp.status(), StatusCode::NOT_FOUND, "{duong}");
        assert_eq!(resp.headers()[header::X_CONTENT_TYPE_OPTIONS], "nosniff");
    }
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(&ngoai_web, tam.web.join("lien-ket.html")).unwrap();
        let resp = lay(&app, "/lien-ket.html").await;
        assert_eq!(resp.status(), StatusCode::NOT_FOUND);
    }
}
