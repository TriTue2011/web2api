//! Tệp trong thư mục web là tài nguyên công khai, kể cả trang đăng nhập và thiết lập.
//! Quyền đọc và ghi dữ liệu được kiểm tra ở các tuyến API. Khoá khách không được mở `*.dc.html`.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, RwLock};
use std::time::SystemTime;

use std::io::Write;

use axum::body::{Body, Bytes, to_bytes};
use axum::extract::{Request, State};
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode, Uri, header};
use axum::response::{IntoResponse, Response};
use base64::{Engine, engine::general_purpose::STANDARD};
use flate2::{Compression, write::GzEncoder};
use sha2::{Digest, Sha256};
use tower_http::services::ServeDir;

use crate::{AppState, kho_module};
use crate::loi::LoiApi;

#[derive(Clone)]
pub struct Web {
    thu_muc: PathBuf,
    csp: Arc<RwLock<HashMap<PathBuf, BanGhiCsp>>>,
    gzip: Arc<RwLock<KhoGzip>>,
}

const CO_NHO_NHAT: u64 = 1024;
const CO_LON_NHAT: u64 = 4 * 1024 * 1024;
const GIOI_HAN_GZIP: usize = 8 * 1024 * 1024;

type KhoaGzip = (PathBuf, SystemTime, u64);

#[derive(Default)]
struct KhoGzip {
    ban_nen: HashMap<KhoaGzip, Bytes>,
    tong: usize,
}

struct BanGhiCsp {
    sua_luc: SystemTime,
    tieu_de: HeaderValue,
}

pub fn thu_muc_mac_dinh() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(|cha| cha.join("web")))
        .filter(|duong| duong.is_dir())
        .unwrap_or_else(|| PathBuf::from("/app/web"))
}

impl Web {
    pub fn moi(thu_muc: PathBuf) -> Self {
        Self {
            thu_muc,
            csp: Arc::default(),
            gzip: Arc::default(),
        }
    }

    async fn csp_cho_tep(&self, tep: &Path) -> Option<HeaderValue> {
        let sua_luc = tokio::fs::metadata(tep).await.ok()?.modified().ok()?;
        if let Some(da_luu) = self.csp.read().ok()?.get(tep)
            && da_luu.sua_luc == sua_luc
        {
            return Some(da_luu.tieu_de.clone());
        }
        let noi_dung = tokio::fs::read_to_string(tep).await.ok()?;
        let tieu_de = tinh_csp(&noi_dung);
        self.csp.write().ok()?.insert(
            tep.to_path_buf(),
            BanGhiCsp {
                sua_luc,
                tieu_de: tieu_de.clone(),
            },
        );
        Some(tieu_de)
    }
}

pub(crate) fn giai_ma_duong_dan(duong: &str) -> Option<String> {
    let mut doc = duong.bytes();
    let mut ra = Vec::with_capacity(duong.len());
    while let Some(byte) = doc.next() {
        let byte = if byte == b'%' {
            let cao = char::from(doc.next()?).to_digit(16)?;
            let thap = char::from(doc.next()?).to_digit(16)?;
            (cao * 16 + thap) as u8
        } else {
            byte
        };
        ra.push(byte);
    }
    String::from_utf8(ra).ok()
}

fn duong_tep(duong: &str) -> Option<&str> {
    let tuong_doi = duong.strip_prefix('/')?;
    if tuong_doi.is_empty() {
        return Some("index.html");
    }
    if tuong_doi.contains(['\\', '\0'])
        || tuong_doi
            .split('/')
            .any(|phan| matches!(phan, "" | "." | ".."))
        || matches!(tuong_doi.split('/').next()?, "api" | "v1" | "m" | "novnc" | "mcp")
    {
        return None;
    }
    Some(tuong_doi)
}

fn la_html_goc(ten: &str) -> bool {
    ten.ends_with(".html")
        && ten.len() > ".html".len()
        && !ten.contains("..")
        && ten
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'))
}

fn khong_tim_thay() -> Response {
    LoiApi::new(
        404,
        "Không tìm thấy tệp giao diện.",
        Some("not_found_error"),
        Some("not_found"),
    )
    .into_response()
}

fn nhan_gzip(dau: &HeaderMap) -> bool {
    let mut sao = false;
    for dong in dau.get_all(header::ACCEPT_ENCODING) {
        let Ok(dong) = dong.to_str() else {
            continue;
        };
        for muc in dong.split(',') {
            let mut phan = muc.split(';');
            let ten = phan.next().unwrap_or_default().trim();
            if !ten.eq_ignore_ascii_case("gzip") && ten != "*" {
                continue;
            }
            let nhan = phan.all(|tham_so| {
                let Some((khoa, gia_tri)) = tham_so.trim().split_once('=') else {
                    return false;
                };
                khoa.trim().eq_ignore_ascii_case("q")
                    && gia_tri.trim().parse::<f64>().is_ok_and(|q| q > 0.0 && q <= 1.0)
            });
            // Khai báo gzip cụ thể được ưu tiên hơn dấu sao, kể cả khi q bằng 0.
            if ten.eq_ignore_ascii_case("gzip") {
                return nhan;
            }
            sao = nhan;
        }
    }
    sao
}

fn loai_nen_duoc(phan_hoi: &Response, ten: &str) -> bool {
    if let Some(loai) = phan_hoi.headers().get(header::CONTENT_TYPE) {
        return loai.to_str().is_ok_and(|loai| {
            matches!(
                loai.split(';').next().unwrap_or_default().trim(),
                "text/html"
                    | "text/css"
                    | "text/javascript"
                    | "application/javascript"
                    | "application/json"
                    | "image/svg+xml"
            )
        });
    }
    // ServeDir không gửi Content-Type trong phản hồi 304.
    phan_hoi.status() == StatusCode::NOT_MODIFIED
        && Path::new(ten)
            .extension()
            .and_then(|duoi| duoi.to_str())
            .is_some_and(|duoi| {
                matches!(
                    duoi.to_ascii_lowercase().as_str(),
                    "html" | "htm" | "css" | "js" | "mjs" | "json" | "svg" | "svgz"
                )
            })
}

fn nen_va_nho(kho: &RwLock<KhoGzip>, khoa: KhoaGzip, goc: &Bytes) -> Option<Bytes> {
    let mut kho = kho.write().ok()?;
    // Kiểm lại dưới khoá để các yêu cầu cùng lúc không nén một tệp nhiều lần.
    if let Some(da_nen) = kho.ban_nen.get(&khoa) {
        return Some(da_nen.clone());
    }
    let mut bo_nen = GzEncoder::new(Vec::new(), Compression::default());
    bo_nen.write_all(goc).ok()?;
    let ban_nen = Bytes::from(bo_nen.finish().ok()?.into_boxed_slice());
    if kho.tong + ban_nen.len() > GIOI_HAN_GZIP {
        kho.ban_nen.clear();
        kho.tong = 0;
    }
    if ban_nen.len() <= GIOI_HAN_GZIP {
        kho.tong += ban_nen.len();
        kho.ban_nen.insert(khoa, ban_nen.clone());
    }
    Some(ban_nen)
}

async fn nen_phan_hoi(web: &Web, khoa: KhoaGzip, mut phan_hoi: Response) -> Response {
    let da_nen = web.gzip.read().ok().and_then(|kho| kho.ban_nen.get(&khoa).cloned());
    let ban_nen = if let Some(da_nen) = da_nen {
        da_nen
    } else {
        // Dùng chính nội dung ServeDir đã mở, không mở lại đường dẫn sau khi kiểm tra.
        let than = std::mem::replace(phan_hoi.body_mut(), Body::empty());
        let Ok(goc) = to_bytes(than, CO_LON_NHAT as usize).await else {
            return StatusCode::INTERNAL_SERVER_ERROR.into_response();
        };
        if goc.len() as u64 != khoa.2 {
            phan_hoi.headers_mut().insert(header::CONTENT_LENGTH, HeaderValue::from(goc.len()));
            *phan_hoi.body_mut() = Body::from(goc);
            return phan_hoi;
        }
        let kho = Arc::clone(&web.gzip);
        let du_lieu = goc.clone();
        let ket_qua = tokio::task::spawn_blocking(move || nen_va_nho(&kho, khoa, &du_lieu)).await;
        let Ok(Some(ban_nen)) = ket_qua else {
            *phan_hoi.body_mut() = Body::from(goc);
            return phan_hoi;
        };
        ban_nen
    };
    let dau = phan_hoi.headers_mut();
    dau.insert(header::CONTENT_ENCODING, HeaderValue::from_static("gzip"));
    dau.insert(header::CONTENT_LENGTH, HeaderValue::from(ban_nen.len()));
    dau.remove(header::ACCEPT_RANGES);
    *phan_hoi.body_mut() = Body::from(ban_nen);
    phan_hoi
}

/// Tuyến dự phòng cuối cùng sau các tuyến API. Chỉ phục vụ tệp thật nằm trong thư mục web.
pub async fn phuc_vu(State(state): State<AppState>, mut req: Request) -> Response {
    let Some(duong) = giai_ma_duong_dan(req.uri().path()) else {
        return khong_tim_thay();
    };
    let Some(ten) = duong_tep(&duong) else {
        return khong_tim_thay();
    };
    if ten.to_ascii_lowercase().ends_with(".dc.html")
        && let Err(loi) = crate::xac_thuc_web::chan_khach(&state, &req)
    {
        return loi.into_response();
    }
    let Ok(goc) = tokio::fs::canonicalize(&state.web.thu_muc).await else {
        return khong_tim_thay();
    };
    let Ok(tep) = tokio::fs::canonicalize(goc.join(ten)).await else {
        return khong_tim_thay();
    };
    // ServeDir kiểm thành phần đường dẫn. Kiểm thêm đích thật để chặn liên kết trỏ ra ngoài.
    if !tep.starts_with(&goc) {
        return khong_tim_thay();
    }
    let Ok(thong_tin) = tokio::fs::metadata(&tep).await else {
        return khong_tim_thay();
    };
    if !thong_tin.is_file() {
        return khong_tim_thay();
    }
    // Kiểm lại sau canonicalize (không phân biệt hoa/thường) để chặn symlink trỏ tới *.dc.html.
    if tep
        .file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|n| n.to_ascii_lowercase().ends_with(".dc.html"))
        && let Err(loi) = crate::xac_thuc_web::chan_khach(&state, &req)
    {
        return loi.into_response();
    }
    if duong == "/" {
        *req.uri_mut() = Uri::from_static("/index.html");
    }

    let co_the_nen = req.method() == Method::GET
        && !req.headers().contains_key(header::RANGE)
        && nhan_gzip(req.headers())
        && (CO_NHO_NHAT..=CO_LON_NHAT).contains(&thong_tin.len());
    let mut phuc_vu = ServeDir::new(&goc).append_index_html_on_directories(false);
    let mut phan_hoi = match phuc_vu.try_call(req).await {
        Ok(resp) if resp.status() == StatusCode::NOT_FOUND => return khong_tim_thay(),
        Ok(resp) => resp.map(Body::new),
        Err(_) => return StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    };
    let headers = phan_hoi.headers_mut();
    if headers
        .get(axum::http::header::CONTENT_TYPE)
        .is_some_and(|loai| loai == "text/html")
    {
        headers.insert(
            axum::http::header::CONTENT_TYPE,
            HeaderValue::from_static("text/html; charset=utf-8"),
        );
    }
    if phan_hoi.status().is_success()
        && la_html_goc(ten)
        && tep.parent() == Some(goc.as_path())
        && let Some(csp) = state.web.csp_cho_tep(&tep).await
    {
        phan_hoi
            .headers_mut()
            .insert(axum::http::header::CONTENT_SECURITY_POLICY, csp);
    }
    if loai_nen_duoc(&phan_hoi, ten) {
        phan_hoi.headers_mut().append(
            header::VARY,
            HeaderValue::from_static("Accept-Encoding"),
        );
        if co_the_nen
            && phan_hoi.status() == StatusCode::OK
            && let Ok(sua_luc) = thong_tin.modified()
            && phan_hoi.headers().get(header::CONTENT_LENGTH)
                .and_then(|gia_tri| gia_tri.to_str().ok())
                .and_then(|gia_tri| gia_tri.parse::<u64>().ok()) == Some(thong_tin.len())
        {
            let khoa = (tep, sua_luc, thong_tin.len());
            return nen_phan_hoi(&state.web, khoa, phan_hoi).await;
        }
    }
    phan_hoi
}

/// Trang module chạy cùng gốc với trang quản trị nên CSP chặt hơn: chỉ mã và kiểu từ chính máy chủ, không eval, không inline.
const CSP_TRANG_MODULE: &str = "default-src 'self'; script-src 'self'; style-src 'self'; img-src 'self' data:; \
    connect-src 'self'; object-src 'none'; base-uri 'none'; form-action 'self'; frame-ancestors 'self'";

/// `GET /m/{id}/{đường}`: tệp trong `web/` của module có khai `tab_web`, kể cả khi module chưa cấu hình. Không cần khoá, như mọi
/// tệp giao diện: trang không chứa dữ liệu, dữ liệu nằm sau các tuyến API có xác thực.
pub async fn phuc_vu_module(State(state): State<AppState>, req: Request) -> Response {
    let mut tra = tep_module(&state, req).await.unwrap_or_else(khong_tim_thay);
    let dau = tra.headers_mut();
    dau.insert(axum::http::header::CONTENT_SECURITY_POLICY, HeaderValue::from_static(CSP_TRANG_MODULE));
    dau.insert(axum::http::header::X_FRAME_OPTIONS, HeaderValue::from_static("SAMEORIGIN"));
    dau.insert(axum::http::header::CACHE_CONTROL, HeaderValue::from_static("no-cache"));
    tra
}

async fn tep_module(state: &AppState, mut req: Request) -> Option<Response> {
    let duong = giai_ma_duong_dan(req.uri().path())?;
    let (id, ten) = duong.strip_prefix("/m/")?.split_once('/')?;
    // `duong_tep` chặn «..», «\\» và cả `api/…` (tuyến tích hợp, không phải tệp).
    if !kho_module::id_module_hop_le(id) || ten.is_empty() || duong_tep(&format!("/{ten}"))? != ten {
        return None;
    }
    let goc = kho_module::thu_muc_web(&state.cau_hinh, id)?;
    let goc = tokio::fs::canonicalize(goc).await.ok()?;
    let tep = tokio::fs::canonicalize(goc.join(ten)).await.ok()?;
    if !tep.starts_with(&goc) || !tokio::fs::metadata(&tep).await.is_ok_and(|st| st.is_file()) {
        return None;
    }
    // Giữ nguyên phần đường dẫn đã mã hoá, chỉ bỏ `/m/<id>`. «/» mã hoá trong mã module thì không khớp ở đây.
    let con = req.uri().path().strip_prefix("/m/")?.strip_prefix(id)?;
    *req.uri_mut() = Uri::builder().path_and_query(con.strip_prefix('/').map(|_| con)?).build().ok()?;
    let tra = ServeDir::new(&goc).append_index_html_on_directories(false).try_call(req).await.ok()?;
    (tra.status() != StatusCode::NOT_FOUND).then(|| tra.map(Body::new))
}

const DAU_CSP: &str = "default-src 'self'; script-src 'self' 'unsafe-eval'";
const DAU_STYLE: &str = "; style-src 'self' 'unsafe-inline'";
const DUOI_CSP: &str = concat!(
    "; font-src 'self' data: https:; img-src 'self' data: blob:; media-src 'self' blob: data:",
    "; connect-src 'self' blob:; object-src 'none'; base-uri 'none'; form-action 'self'",
    "; frame-ancestors 'none'",
);

pub(crate) fn csp_mac_dinh() -> HeaderValue {
    static TIEU_DE: LazyLock<HeaderValue> = LazyLock::new(|| {
        HeaderValue::from_str(&format!("{DAU_CSP}{DAU_STYLE}{DUOI_CSP}"))
            .expect("CSP cố định hợp lệ")
    });
    TIEU_DE.clone()
}

/// Đọc thuộc tính thẻ HTML tĩnh, giữ nguyên giá trị đã viết trong tệp.
fn thuoc_tinh<'a>(mut phan: &'a str, ten: &str) -> Option<&'a str> {
    loop {
        phan = phan.trim_start_matches(|c: char| c.is_ascii_whitespace());
        if phan.is_empty() {
            return None;
        }
        let cuoi_ten = phan
            .find(|c: char| c.is_ascii_whitespace() || matches!(c, '=' | '/'))
            .unwrap_or(phan.len());
        if cuoi_ten == 0 {
            phan = &phan[1..];
            continue;
        }
        let (thuoc_tinh, sau_ten) = phan.split_at(cuoi_ten);
        phan = sau_ten.trim_start_matches(|c: char| c.is_ascii_whitespace());
        let mut gia_tri = "";
        if let Some(sau_bang) = phan.strip_prefix('=') {
            phan = sau_bang.trim_start_matches(|c: char| c.is_ascii_whitespace());
            if let Some(dau) = phan.chars().next().filter(|&c| matches!(c, '"' | '\'')) {
                (gia_tri, phan) = phan[1..].split_once(dau)?;
            } else {
                let cuoi_gia_tri = phan
                    .find(|c: char| c.is_ascii_whitespace())
                    .unwrap_or(phan.len());
                (gia_tri, phan) = phan.split_at(cuoi_gia_tri);
            }
        }
        if thuoc_tinh.eq_ignore_ascii_case(ten) {
            return Some(gia_tri);
        }
    }
}

fn nguon_stylesheet(the: &str) -> Option<String> {
    if !thuoc_tinh(the, "rel")?.eq_ignore_ascii_case("stylesheet") {
        return None;
    }
    let url: Uri = thuoc_tinh(the, "href")?.parse().ok()?;
    let goc = url.authority()?;
    if !url.scheme_str()?.eq_ignore_ascii_case("https")
        || goc.host().is_empty()
        || !goc.as_str().bytes().all(|b| {
            b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b':' | b'[' | b']')
        })
    {
        return None;
    }
    Some(format!("https://{}", goc.as_str().to_ascii_lowercase()))
}

fn tinh_csp(noi_dung: &str) -> HeaderValue {
    // Python đọc tệp với newline phổ quát. Chuẩn hoá để băm cùng nội dung trình duyệt đọc.
    let html = noi_dung.replace("\r\n", "\n").replace('\r', "\n");
    let thuong = html.to_ascii_lowercase();
    let mut csp = DAU_CSP.to_string();
    let mut nguon_css = Vec::new();
    let mut vi_tri = 0;
    while let Some(bat_dau) = thuong[vi_tri..].find('<') {
        let dau = vi_tri + bat_dau + 1;
        let Some(cuoi) = thuong[dau..].find('>').map(|cuoi| dau + cuoi) else {
            break;
        };
        let the = &html[dau..cuoi];
        let (ten, attrs) = the.split_at(
            the.find(|c: char| c.is_ascii_whitespace() || c == '/')
                .unwrap_or(the.len()),
        );
        vi_tri = cuoi + 1;
        if ten.eq_ignore_ascii_case("script") {
            let Some(dong) = thuong[vi_tri..].find("</script>").map(|dong| vi_tri + dong) else {
                break;
            };
            if thuoc_tinh(attrs, "src").is_none() {
                let bam = Sha256::digest(&html.as_bytes()[vi_tri..dong]);
                csp.push_str(&format!(" 'sha256-{}'", STANDARD.encode(bam)));
            }
            vi_tri = dong + "</script>".len();
        } else if ten.eq_ignore_ascii_case("link")
            && let Some(nguon) = nguon_stylesheet(attrs)
            && !nguon_css.contains(&nguon)
        {
            nguon_css.push(nguon);
        }
    }
    csp.push_str(DAU_STYLE);
    for nguon in nguon_css {
        csp.push(' ');
        csp.push_str(&nguon);
    }
    csp.push_str(DUOI_CSP);
    HeaderValue::from_str(&csp).unwrap_or_else(|_| csp_mac_dinh())
}
