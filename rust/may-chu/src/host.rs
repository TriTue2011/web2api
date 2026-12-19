//! Kiểm tra Host ở đầu vào HTTP, trước các tuyến và tệp tĩnh.

use std::net::{IpAddr, Ipv6Addr, SocketAddr};
use std::sync::atomic::{AtomicBool, Ordering};

use axum::extract::{ConnectInfo, Request, State};
use axum::http::{header::HOST, uri::Authority};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};

use crate::{AppState, kho, loi::LoiApi};

fn ten_may(gia_tri: &str) -> Option<String> {
    let authority: Authority = gia_tri.parse().ok()?;
    let host = authority.host();
    let hau_to = gia_tri.strip_prefix(host)?;
    if !hau_to.is_empty() && !hau_to.strip_prefix(':')
        .and_then(|p| p.parse::<u16>().ok()).is_some_and(|p| p != 0)
    {
        return None;
    }
    if let Some(ip) = host.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
        return ip.parse::<Ipv6Addr>().ok().map(|ip| ip.to_string());
    }
    let host = host.strip_suffix('.').unwrap_or(host);
    if host.is_empty() || host.len() > 253 || !host.split('.').all(|nhan| {
        !nhan.is_empty() && nhan.len() <= 63 && !nhan.starts_with('-') && !nhan.ends_with('-')
            && nhan.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
    }) {
        return None;
    }
    Some(host.to_ascii_lowercase())
}

fn url_cong_khai_hop_le(raw: &str) -> Option<reqwest::Url> {
    let raw = raw.trim();
    if raw.len() > 2048 || raw.bytes().any(|b| b <= 0x20 || b == 0x7f) {
        return None;
    }
    let url = reqwest::Url::parse(raw).ok()?;
    if !matches!(url.scheme(), "http" | "https") || !url.has_host()
        || !url.username().is_empty() || url.password().is_some() || url.port() == Some(0)
        || url.query().is_some() || url.fragment().is_some()
        || raw.split_once("://")?.1.split('/').next()?.contains('@')
    {
        return None;
    }
    Some(url)
}

pub(crate) fn dia_chi_cong_khai(state: &AppState) -> Option<reqwest::Url> {
    let cau_hinh = &state.cau_hinh;
    kho::duong_an_toan_trong_goc(&cau_hinh.data_dir, "dia_chi.json").ok()
        .and_then(|p| std::fs::read(p).ok())
        .and_then(|raw| serde_json::from_slice::<serde_json::Value>(&raw).ok())
        .and_then(|j| url_cong_khai_hop_le(j.get("url")?.as_str()?))
        .or_else(|| cau_hinh.xac_thuc_web.public_url.as_deref().and_then(url_cong_khai_hop_le))
}

pub async fn kiem_tra(State(state): State<AppState>, req: Request, next: Next) -> Response {
    // Router nhúng trong tiến trình có thể không có kết nối HTTP. Máy chủ luôn gắn ConnectInfo.
    let Some(ConnectInfo(peer)) = req.extensions().get::<ConnectInfo<SocketAddr>>() else {
        return next.run(req).await;
    };
    if req.uri().path() == "/health" && peer.ip().to_canonical().is_loopback() {
        return next.run(req).await;
    }

    let mut gia_tri = req.headers().get_all(HOST).iter();
    let host = gia_tri.next().and_then(|h| h.to_str().ok()).map(str::trim).and_then(ten_may);
    let Some(host) = host.filter(|_| gia_tri.next().is_none()) else {
        return LoiApi::new(400, "Tiêu đề Host thiếu hoặc không hợp lệ", None, Some("invalid_host"))
            .into_response();
    };
    if host.parse::<IpAddr>().is_ok() || matches!(host.as_str(), "localhost" | "testserver")
        || host.ends_with(".localhost")
    {
        return next.run(req).await;
    }

    if let Some(url) = dia_chi_cong_khai(&state) {
        if url.host_str().map(|h| h.trim_end_matches('.')) != Some(host.as_str()) {
            return LoiApi::new(421, "Tên máy chủ không hợp lệ (Host không khớp địa chỉ công khai đã cấu hình)",
                None, Some("misdirected_request")).into_response();
        }
    } else {
        static DA_CANH_BAO: AtomicBool = AtomicBool::new(false);
        if !DA_CANH_BAO.swap(true, Ordering::Relaxed) {
            tracing::warn!("Chưa cấu hình địa chỉ công khai; đã nhận yêu cầu với Host là tên miền.");
        }
    }
    next.run(req).await
}
