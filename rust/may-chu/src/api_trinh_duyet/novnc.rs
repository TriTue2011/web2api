//! Màn hình trình duyệt từ xa: đổi vé lấy phiên và chuyển tiếp noVNC (tương thích phần `/novnc/*` của `app/novnc.py`).
//!
//! Các đường ở đây KHÔNG có khoá quản trị vì mở bằng tab mới, không gắn được tiêu đề. Bù lại: vé do quản trị xin, dùng một lần
//! trong 60 giây; phiên là 256 bit ngẫu nhiên nằm trong đường dẫn; màn hình còn đòi mật khẩu xem riêng.
//!
//! Trang noVNC đến từ dịch vụ trình duyệt nên không được tin: mọi phản hồi dưới `/novnc/s/` mang CSP `sandbox` không có
//! `allow-same-origin`, script của nó không đọc được cookie hay bộ nhớ của web2api. WebSocket chỉ bắt tay rồi chuyển nguyên
//! byte hai chiều; phiên bị thu hồi thì kết nối đứt ngay.

use std::collections::BTreeMap;
use std::net::{IpAddr, SocketAddr};
use std::time::Duration;

use axum::Router;
use axum::body::{Body, to_bytes};
use axum::extract::{Path, Request, State};
use axum::http::{HeaderMap, HeaderName, HeaderValue, Method, StatusCode, header};
use axum::middleware::{Next, from_fn};
use axum::response::{Html, IntoResponse, Response};
use axum::routing::{any, get};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};

use super::{HoSoGhim, KetQuaDoiVe, PhienMo};
use crate::AppState;
use crate::kho_web::bam_sha256;
use crate::loi::LoiApi;
use crate::thoi_gian::unix_now_secs;
use crate::xac_thuc_web::{ghi_nhat_ky, ghi_sai_ip_xac_thuc, kiem_gioi_han_ip_xac_thuc, xac_dinh_https};

/// Thân chỉ có `ve=<43 ký tự>`: trần nhỏ để đường không xác thực không tốn bộ nhớ.
const THAN_DOI_VE_TOI_DA: usize = 4096;
const CHO_NOI: Duration = Duration::from_secs(10);
const CHO_TEP: Duration = Duration::from_secs(30);

/// Tiêu đề của khách được chuyển tới dịch vụ; Cookie, Authorization, Origin… không nằm trong đây nên bị bỏ.
const YC_CHO_PHEP: [HeaderName; 6] = [
    header::ACCEPT,
    header::ACCEPT_LANGUAGE,
    header::IF_NONE_MATCH,
    header::IF_MODIFIED_SINCE,
    header::RANGE,
    header::USER_AGENT,
];
/// Tiêu đề của dịch vụ được chuyển về khách; Set-Cookie, Location, CSP của nó bị bỏ.
const PH_CHO_PHEP: [HeaderName; 5] =
    [header::CONTENT_TYPE, header::ETAG, header::LAST_MODIFIED, header::ACCEPT_RANGES, header::CONTENT_RANGE];

const CSP_TRANG_VE: &str =
    "default-src 'none'; style-src 'unsafe-inline'; form-action 'self'; frame-ancestors 'none'; base-uri 'none'";
const CSP_PROXY: &str = "sandbox allow-scripts allow-forms allow-pointer-lock";

pub fn tao_router() -> Router<AppState> {
    Router::new()
        .route("/novnc/dang-nhap", get(trang_ve).post(doi_ve))
        .route("/novnc/s/{phien}/websockify", get(websockify))
        .route("/novnc/s/{phien}/{*duong}", any(tep))
        .route("/novnc", any(khong_co))
        .route("/novnc/", any(khong_co))
        .route("/novnc/{*duong}", any(khong_co))
        .layer(from_fn(tieu_de_bao_ve))
}

/// Ghi đè tiêu đề bảo vệ trên MỌI phản hồi, kể cả lỗi và 405 tự sinh.
async fn tieu_de_bao_ve(req: Request, next: Next) -> Response {
    let trang_ve = req.uri().path() == "/novnc/dang-nhap";
    let mut r = next.run(req).await;
    let h = r.headers_mut();
    let mut dat = |ten: HeaderName, gia_tri: &'static str| h.insert(ten, HeaderValue::from_static(gia_tri));
    dat(header::X_CONTENT_TYPE_OPTIONS, "nosniff");
    dat(header::CACHE_CONTROL, "no-store");
    dat(header::X_FRAME_OPTIONS, "DENY");
    if trang_ve {
        dat(header::CONTENT_SECURITY_POLICY, CSP_TRANG_VE);
        // no-referrer làm trình duyệt gửi Origin «null» khi bấm nút.
        dat(header::REFERRER_POLICY, "same-origin");
    } else {
        dat(header::CONTENT_SECURITY_POLICY, CSP_PROXY);
        dat(header::REFERRER_POLICY, "no-referrer");
        // Trang trong sandbox có origin «null»: thiếu dòng này thì không tải được script của chính nó.
        dat(header::ACCESS_CONTROL_ALLOW_ORIGIN, "*");
    }
    r
}

fn loi(ma: u16, chu: &str) -> Response {
    LoiApi::new(ma, chu, None, None).into_response()
}

async fn khong_co() -> Response {
    loi(404, "Không có đường này.")
}

fn ghi(state: &AppState, chu: &str, hs: Option<(&str, &str)>, hanh_dong: &str, dat: bool) {
    let mut them: BTreeMap<String, Value> = BTreeMap::new();
    if let Some((module, ho_so)) = hs {
        them.insert("module".into(), json!(module));
        them.insert("ho_so".into(), json!(ho_so));
    }
    them.insert("hanh_dong".into(), json!(hanh_dong));
    them.insert("ket_qua".into(), json!(if dat { "thanh_cong" } else { "that_bai" }));
    ghi_nhat_ky(state, "trinh_duyet", if dat { "thong_tin" } else { "canh_bao" }, chu, them);
}

fn ve_hop_le(ve: &str) -> bool {
    (20..=128).contains(&ve.len()) && ve.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
}

/// Origin trong yêu cầu có đúng là chính máy chủ này không.
fn origin_dung(state: &AppState, req: &Request) -> Result<bool, LoiApi> {
    let mut ds = req.headers().get_all(header::ORIGIN).iter();
    let (Some(o), None) = (ds.next(), ds.next()) else { return Ok(false) };
    let Some(khach) = o.to_str().ok().and_then(|s| reqwest::Url::parse(s).ok()) else { return Ok(false) };
    if !matches!(khach.scheme(), "http" | "https") || khach.path() != "/" || khach.query().is_some() || khach.fragment().is_some() {
        return Ok(false);
    }
    let scheme = xac_dinh_https(state, req)?.then_some("https");
    let peer = req.extensions().get::<axum::extract::ConnectInfo<SocketAddr>>().map(|c| c.0);
    let goc = crate::quan_tri::dia_chi::suy_ra_dia_chi(state, scheme, req.headers(), peer);
    let Ok(mut minh) = reqwest::Url::parse(&goc) else { return Ok(false) };
    if scheme.is_some() && minh.scheme() != "https" && minh.set_scheme("https").is_err() {
        return Ok(false);
    }
    Ok(khach.origin() == minh.origin())
}

/// Trang chỉ có một nút, KHÔNG tiêu vé: ứng dụng nhắn tin xem trước liên kết bằng GET thì vé vẫn còn.
async fn trang_ve(State(state): State<AppState>, req: Request) -> Response {
    if req.headers().contains_key(header::ORIGIN) {
        match origin_dung(&state, &req) {
            Ok(true) => {}
            Ok(false) => return loi(403, "Truy cập bị từ chối."),
            Err(e) => return e.into_response(),
        }
    }
    let ve = reqwest::Url::parse(&format!("http://x/?{}", req.uri().query().unwrap_or("")))
        .ok()
        .and_then(|u| u.query_pairs().find(|(k, _)| k == "ve").map(|(_, v)| v.into_owned()))
        .filter(|v| ve_hop_le(v));
    let Some(ve) = ve else {
        return (StatusCode::BAD_REQUEST, Html("<!doctype html><meta charset=\"utf-8\"><p>Liên kết không hợp lệ.</p>")).into_response();
    };
    // `ve` chỉ gồm chữ, số, «_», «-» nên chèn thẳng được.
    Html(format!(
        r#"<!doctype html>
<html lang="vi"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width, initial-scale=1">
<title>Mở trình duyệt từ xa</title>
<style>body{{font:18px system-ui,sans-serif;margin:0;padding:16px;display:grid;place-items:center;min-height:90vh}}
form{{max-width:28rem;text-align:center}}button{{font:inherit;padding:.75em 1.5em;cursor:pointer}}</style></head>
<body><form method="post" action="/novnc/dang-nhap">
<p>Bấm nút để mở màn hình trình duyệt trên máy chủ. Liên kết chỉ dùng được một lần trong 60 giây.</p>
<p>Trang tiếp theo hỏi mật khẩu xem trình duyệt mà bạn đã đặt.</p>
<input type="hidden" name="ve" value="{ve}">
<button type="submit">Mở trình duyệt</button>
</form></body></html>"#
    ))
    .into_response()
}

async fn doi_ve(State(state): State<AppState>, req: Request) -> Response {
    xu_ly_doi_ve(&state, req).await.unwrap_or_else(IntoResponse::into_response)
}

async fn xu_ly_doi_ve(state: &AppState, req: Request) -> Result<Response, LoiApi> {
    kiem_gioi_han_ip_xac_thuc(state, &req)?;
    let loai = req.headers().get(header::CONTENT_TYPE).and_then(|v| v.to_str().ok()).unwrap_or("");
    if !loai.split(';').next().unwrap_or("").trim().eq_ignore_ascii_case("application/x-www-form-urlencoded") {
        return Ok(loi(415, "Chỉ nhận application/x-www-form-urlencoded."));
    }
    let dung = origin_dung(state, &req)?;
    let (dau, than) = req.into_parts();
    let Ok(than) = to_bytes(than, THAN_DOI_VE_TOI_DA).await else {
        return Ok(loi(413, "Thân yêu cầu quá lớn."));
    };
    if !dung {
        ghi(state, "Từ chối đổi vé: thiếu hoặc sai Origin", None, "doi_ve", false);
        return Ok(loi(403, "Truy cập bị từ chối."));
    }
    let ve = std::str::from_utf8(&than)
        .ok()
        .and_then(|s| reqwest::Url::parse(&format!("http://x/?{s}")).ok())
        .and_then(|u| {
            let mut ds = u.query_pairs().filter(|(k, _)| k == "ve").map(|(_, v)| v.into_owned());
            ds.next().filter(|v| ve_hop_le(v) && ds.next().is_none())
        });
    match ve.map_or(KetQuaDoiVe::Sai, |ve| state.api_trinh_duyet.doi_ve(&ve, state.cau_hinh.novnc_phien_toi_da)) {
        KetQuaDoiVe::Duoc { phien, module, ho_so } => {
            ghi(state, &format!("Đổi vé lấy phiên cho hồ sơ {ho_so} ({module})"), Some((&module, &ho_so)), "doi_ve", true);
            // noVNC tính đường WebSocket theo trang hiện tại: «websockify» → /novnc/s/<phien>/websockify.
            let toi = format!("/novnc/s/{phien}/vnc.html?autoconnect=1&resize=scale&path=websockify");
            Ok((StatusCode::SEE_OTHER, [(header::LOCATION, toi)]).into_response())
        }
        KetQuaDoiVe::DuPhien { module, ho_so } => {
            ghi(state, "Từ chối đổi vé: chạm trần số phiên", Some((&module, &ho_so)), "doi_ve", false);
            Ok(loi(429, "Đang mở quá nhiều màn hình; đóng bớt rồi thử lại trong hạn của vé."))
        }
        KetQuaDoiVe::Sai => {
            ghi_sai_ip_xac_thuc(state, &Request::from_parts(dau, Body::empty()));
            ghi(state, "Từ chối đổi vé: vé không hợp lệ hoặc đã hết hạn", None, "doi_ve", false);
            Ok(loi(401, "Vé không hợp lệ hoặc đã hết hạn."))
        }
    }
}

fn phien_mo(state: &AppState, phien: &str) -> Option<PhienMo> {
    state.api_trinh_duyet.phien_mo(&bam_sha256(phien.as_bytes()))
}

fn phien_sai() -> Response {
    loi(401, "Phiên không hợp lệ, đã hết hạn hoặc đã bị thu hồi.")
}

/// Client nối THẲNG tới IP đã kiểm lúc mở xem, không qua proxy môi trường, không theo chuyển hướng.
fn client(hs: &HoSoGhim) -> Option<reqwest::Client> {
    let mut b = reqwest::Client::builder().no_proxy().redirect(reqwest::redirect::Policy::none()).connect_timeout(CHO_NOI);
    if hs.host.parse::<IpAddr>().is_err() {
        b = b.resolve(&hs.host, SocketAddr::new(hs.ip, hs.port));
    }
    b.build().ok()
}

fn goc(hs: &HoSoGhim) -> Option<reqwest::Url> {
    let host = if hs.host.contains(':') { format!("[{}]", hs.host) } else { hs.host.clone() };
    reqwest::Url::parse(&format!("{}://{}:{}", hs.scheme, host, hs.port)).ok()
}

/// Từ chối đoạn rỗng, `.`, `..`, `\` và ký tự điều khiển; các đoạn còn lại được mã hoá lại khi ghép vào URL.
fn doan_hop_le(duong: &str) -> bool {
    !duong.chars().any(|c| c.is_control() || c == '\\')
        && duong.strip_suffix('/').unwrap_or(duong).split('/').all(|d| !matches!(d, "" | "." | ".."))
}

async fn tep(State(state): State<AppState>, Path((phien, duong)): Path<(String, String)>, req: Request) -> Response {
    if !matches!(*req.method(), Method::GET | Method::HEAD) {
        let mut r = loi(405, "Chỉ nhận GET và HEAD.");
        r.headers_mut().insert(header::ALLOW, HeaderValue::from_static("GET, HEAD"));
        return r;
    }
    let Some(mo) = phien_mo(&state, &phien) else { return phien_sai() };
    if !doan_hop_le(&duong) {
        return loi(400, "Đường dẫn chứa đoạn không hợp lệ.");
    }
    let hong = || loi(502, "Không kết nối được tới dịch vụ trình duyệt.");
    let (Some(mut url), Some(client)) = (goc(&mo.dich), client(&mo.dich)) else { return hong() };
    if let Ok(mut d) = url.path_segments_mut() {
        d.pop_if_empty().extend(duong.split('/'));
    }
    url.set_query(req.uri().query());
    let mut yc = client
        .request(req.method().clone(), url)
        .timeout(CHO_TEP)
        .header(header::HOST, &mo.dich.host_hdr)
        .header(header::ACCEPT_ENCODING, "identity");
    for ten in &YC_CHO_PHEP {
        if let Some(v) = req.headers().get(ten) {
            yc = yc.header(ten, v);
        }
    }
    if let Some(a) = &mo.dich.auth {
        yc = yc.header(header::AUTHORIZATION, a);
    }
    let Ok(r) = yc.send().await else { return hong() };
    let ma = r.status();
    // Chuyển hướng không được theo; 401/407 của dịch vụ không được làm trình duyệt hiện ô hỏi mật khẩu.
    if (ma.is_redirection() && ma != StatusCode::NOT_MODIFIED) || matches!(ma.as_u16(), 401 | 407) {
        tracing::warn!(ma = ma.as_u16(), "dịch vụ trình duyệt trả mã không chuyển tiếp được");
        return loi(502, "Dịch vụ trình duyệt từ chối yêu cầu.");
    }
    let mut dau = HeaderMap::new();
    for ten in &PH_CHO_PHEP {
        if let Some(v) = r.headers().get(ten) {
            dau.insert(ten.clone(), v.clone());
        }
    }
    let luong = futures_util::stream::unfold(r, |mut r| async move {
        match r.chunk().await {
            Ok(Some(b)) => Some((Ok(b), r)),
            Ok(None) => None,
            Err(e) => Some((Err(e), r)),
        }
    });
    (ma, dau, Body::from_stream(luong)).into_response()
}

async fn websockify(State(state): State<AppState>, Path(phien): Path<String>, mut req: Request) -> Response {
    let Some(mut mo) = phien_mo(&state, &phien) else { return phien_sai() };
    let la_ws = req.headers().get(header::UPGRADE).is_some_and(|v| v.as_bytes().eq_ignore_ascii_case(b"websocket"));
    if !la_ws || req.method() != Method::GET {
        return loi(400, "Đường này chỉ nhận WebSocket.");
    }
    let hong = || loi(502, "Không kết nối được tới màn hình trình duyệt.");
    let (Some(mut url), Some(client)) = (goc(&mo.dich), client(&mo.dich)) else { return hong() };
    url.set_path("/websockify");
    let mut yc = client
        .get(url)
        .header(header::HOST, &mo.dich.host_hdr)
        .header(header::CONNECTION, "Upgrade")
        .header(header::UPGRADE, "websocket");
    // Không chuyển Sec-WebSocket-Extensions: hai đầu nói thẳng với nhau, không nén.
    for ten in [header::SEC_WEBSOCKET_KEY, header::SEC_WEBSOCKET_VERSION, header::SEC_WEBSOCKET_PROTOCOL] {
        if let Some(v) = req.headers().get(&ten) {
            yc = yc.header(ten, v);
        }
    }
    if let Some(a) = &mo.dich.auth {
        yc = yc.header(header::AUTHORIZATION, a);
    }
    let Ok(Ok(r)) = tokio::time::timeout(CHO_NOI, yc.send()).await else { return hong() };
    if r.status() != StatusCode::SWITCHING_PROTOCOLS {
        tracing::warn!(ma = r.status().as_u16(), "màn hình trình duyệt không nhận WebSocket");
        return hong();
    }
    let mut dau = HeaderMap::new();
    dau.insert(header::CONNECTION, HeaderValue::from_static("Upgrade"));
    dau.insert(header::UPGRADE, HeaderValue::from_static("websocket"));
    for ten in [header::SEC_WEBSOCKET_ACCEPT, header::SEC_WEBSOCKET_PROTOCOL] {
        if let Some(v) = r.headers().get(&ten) {
            dau.insert(ten, v.clone());
        }
    }
    let phia_khach = hyper::upgrade::on(&mut req);
    tokio::spawn(async move {
        let noi = async {
            if let (Ok(khach), Ok(mut dich)) = tokio::join!(phia_khach, r.upgrade()) {
                let _ = tokio::io::copy_bidirectional(&mut TokioIo::new(khach), &mut dich).await;
            }
        };
        let con_lai = Duration::from_secs(u64::try_from(mo.het_han - unix_now_secs()).unwrap_or(0));
        // Đầu gửi nằm trong sổ phiên: gỡ phiên khỏi sổ vì bất cứ lý do gì là `changed` báo lỗi và kết nối đứt.
        tokio::select! {
            () = noi => {}
            _ = mo.con_song.changed() => {}
            () = tokio::time::sleep(con_lai) => {}
        }
    });
    (StatusCode::SWITCHING_PROTOCOLS, dau).into_response()
}
