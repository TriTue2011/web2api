//! Middleware gắn tiêu đề bảo mật HTTP cho mọi phản hồi khi tuyến chưa tự đặt.

use axum::extract::Request;
use axum::http::header::{
    CACHE_CONTROL, CONTENT_SECURITY_POLICY, CONTENT_TYPE, HeaderValue, REFERRER_POLICY,
    X_CONTENT_TYPE_OPTIONS, X_FRAME_OPTIONS,
};
use axum::middleware::Next;
use axum::response::Response;

use crate::web::{csp_mac_dinh, giai_ma_duong_dan};

fn la_tep_giao_dien(duong: &str) -> bool {
    duong == "/"
        || (!["/m/", "/api/", "/v1/"]
            .into_iter()
            .any(|tien_to| duong.starts_with(tien_to))
            && [".html", ".js", ".css"]
                .into_iter()
                .any(|duoi| duong.ends_with(duoi)))
}

/// Gắn tiêu đề bảo mật mặc định và yêu cầu kiểm lại bản tệp đã lưu trong trình duyệt.
pub async fn middleware_tieu_de_bao_mat(req: Request, next: Next) -> Response {
    let la_tinh = giai_ma_duong_dan(req.uri().path()).is_some_and(|duong| la_tep_giao_dien(&duong));
    let mut resp = next.run(req).await;
    let headers = resp.headers_mut();
    if !headers.contains_key(X_CONTENT_TYPE_OPTIONS) {
        headers.insert(X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
    }
    if !headers.contains_key(X_FRAME_OPTIONS) {
        headers.insert(X_FRAME_OPTIONS, HeaderValue::from_static("DENY"));
    }
    if !headers.contains_key(REFERRER_POLICY) {
        headers.insert(REFERRER_POLICY, HeaderValue::from_static("no-referrer"));
    }
    if la_tinh && !headers.contains_key(CACHE_CONTROL) {
        headers.insert(CACHE_CONTROL, HeaderValue::from_static("no-cache"));
    }
    if !headers.contains_key(CONTENT_SECURITY_POLICY)
        && headers
            .get(CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .is_some_and(|v| v.to_ascii_lowercase().contains("text/html"))
    {
        headers.insert(CONTENT_SECURITY_POLICY, csp_mac_dinh());
    }
    resp
}
