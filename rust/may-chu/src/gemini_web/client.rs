//! Máy khách HTTP cho giao diện web `gemini.google.com` (giao thức `batchexecute`).
//!
//! Giao thức web của Google không chính thức và có thể thay đổi bất cứ lúc nào.
//! Mọi lỗi đều được bọc thành [`LoiGeminiWeb`] có cấu trúc và tuyệt đối không
//! mang cookie hay nội dung đáp án thô ra ngoài.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::time::Duration;

use reqwest::StatusCode;
use reqwest::header::{
    ACCEPT, ACCEPT_LANGUAGE, CONTENT_TYPE, COOKIE, HeaderMap, LOCATION, ORIGIN, REFERER,
    SET_COOKIE, USER_AGENT,
};
use serde_json::{Value, json};
use tokio::sync::mpsc;

use crate::loi::LoiApi;

/// Địa chỉ máy chủ web Gemini mặc định.
pub const MAY_CHU_MAC_DINH: &str = "https://gemini.google.com";

/// Mã RPC tạo nội dung trong giao thức `batchexecute`.
pub const RPC_TAO_NOI_DUNG: &str = "hNvQH";

/// Chuỗi `User-Agent` trình duyệt gửi kèm yêu cầu web Gemini.
pub const USER_AGENT_WEB: &str = "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/126.0.0.0 Safari/537.36";

/// Phân loại lỗi có cấu trúc của máy khách `gemini-web`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LoaiLoiGemini {
    XacThuc,
    HanMuc,
    MayChu,
    HetGio,
    BotGuardChuaCauHinh,
    BotGuardLoi,
}

/// Lỗi có cấu trúc từ máy khách `gemini-web` (không bao giờ chứa cookie hay đáp án thô).
#[derive(Debug, Clone)]
pub struct LoiGeminiWeb {
    pub ma: u16,
    pub loai: LoaiLoiGemini,
    pub code: &'static str,
    pub thong_diep: String,
}

impl LoiGeminiWeb {
    /// Tạo lỗi xác thực (HTTP 401).
    pub fn xac_thuc(thong_diep: impl Into<String>) -> Self {
        Self {
            ma: 401_u16,
            loai: LoaiLoiGemini::XacThuc,
            code: "gemini_auth_error",
            thong_diep: thong_diep.into(),
        }
    }

    /// Tạo lỗi giới hạn lượt gọi (HTTP 429).
    pub fn han_muc(thong_diep: impl Into<String>) -> Self {
        Self {
            ma: 429_u16,
            loai: LoaiLoiGemini::HanMuc,
            code: "gemini_rate_limit",
            thong_diep: thong_diep.into(),
        }
    }

    /// Tạo lỗi phía máy chủ Google hoặc sai định dạng phản hồi (HTTP 502).
    pub fn may_chu(thong_diep: impl Into<String>) -> Self {
        Self {
            ma: 502_u16,
            loai: LoaiLoiGemini::MayChu,
            code: "gemini_upstream_error",
            thong_diep: thong_diep.into(),
        }
    }

    /// Tạo lỗi hết thời gian chờ kết nối hoặc đọc phản hồi (HTTP 504).
    pub fn het_gio(thong_diep: impl Into<String>) -> Self {
        Self {
            ma: 504_u16,
            loai: LoaiLoiGemini::HetGio,
            code: "gemini_timeout",
            thong_diep: thong_diep.into(),
        }
    }

    /// Tạo lỗi chưa cấu hình dịch vụ phụ BotGuard (HTTP 503).
    pub fn botguard_chua_cau_hinh(thong_diep: impl Into<String>) -> Self {
        Self {
            ma: 503_u16,
            loai: LoaiLoiGemini::BotGuardChuaCauHinh,
            code: "botguard_not_configured",
            thong_diep: thong_diep.into(),
        }
    }

    /// Tạo lỗi từ dịch vụ phụ BotGuard (HTTP 502).
    pub fn botguard_loi(thong_diep: impl Into<String>) -> Self {
        Self {
            ma: 502_u16,
            loai: LoaiLoiGemini::BotGuardLoi,
            code: "botguard_error",
            thong_diep: thong_diep.into(),
        }
    }

    /// Kiểm tra mã trạng thái HTTP từ thượng nguồn và quy đổi sang [`LoiGeminiWeb`].
    pub fn kiem_ma_http(ma: u16, buoc: &str) -> Result<(), LoiGeminiWeb> {
        if ma == 401_u16 || ma == 403_u16 {
            return Err(Self::xac_thuc(format!(
                "Cookie Google không được gemini.google.com chấp nhận ở bước {buoc} (HTTP {ma})"
            )));
        }
        if ma == 429_u16 {
            return Err(Self::han_muc(format!(
                "gemini.google.com giới hạn lượt gọi ở bước {buoc} (HTTP 429)"
            )));
        }
        if ma >= 400_u16 {
            let ma_ra = if ma >= 500_u16 { 502_u16 } else { ma };
            return Err(Self {
                ma: ma_ra,
                loai: LoaiLoiGemini::MayChu,
                code: "gemini_upstream_error",
                thong_diep: format!("gemini.google.com trả lỗi ở bước {buoc} (HTTP {ma})"),
            });
        }
        Ok(())
    }
}

impl fmt::Display for LoiGeminiWeb {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.thong_diep)
    }
}

impl std::error::Error for LoiGeminiWeb {}

impl From<LoiGeminiWeb> for LoiApi {
    fn from(err: LoiGeminiWeb) -> Self {
        let loai = match err.loai {
            LoaiLoiGemini::XacThuc => "authentication_error",
            LoaiLoiGemini::HanMuc => "rate_limit_error",
            LoaiLoiGemini::MayChu
            | LoaiLoiGemini::HetGio
            | LoaiLoiGemini::BotGuardChuaCauHinh
            | LoaiLoiGemini::BotGuardLoi => "api_error",
        };
        let mut api = Self::new(err.ma, err.thong_diep, Some(loai), Some(err.code));
        if err.loai == LoaiLoiGemini::HanMuc {
            api = api.voi_tieu_de("Retry-After", "1");
        }
        api
    }
}

/// Trích mã phiên `SNlM0e` từ HTML trang chủ bằng cách tìm `"SNlM0e"` và đọc chuỗi JSON sau `:`.
pub fn trich_snlm0e(html: &str) -> Option<String> {
    const KHOA: &str = "\"SNlM0e\"";
    let mut vi_tri = 0_usize;
    while let Some(tim_thay) = html[vi_tri..].find(KHOA) {
        let sau_khoa = vi_tri + tim_thay + KHOA.len();
        vi_tri = sau_khoa;
        let Some(sau_hai_cham) = html[sau_khoa..].trim_start().strip_prefix(':') else {
            continue;
        };
        let sau_khoang = sau_hai_cham.trim_start();
        if !sau_khoang.starts_with('"') {
            continue;
        }
        let mut iter = serde_json::Deserializer::from_str(sau_khoang).into_iter::<String>();
        if let Some(Ok(gia_tri)) = iter.next()
            && !gia_tri.is_empty()
        {
            return Some(gia_tri);
        }
    }
    None
}

fn la_slug_model_hop_le(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 128_usize
        && s.bytes().all(|b| {
            b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'.' | b'_' | b'-')
        })
}

/// Trích danh sách mã model từ thẻ `<script id="model-list">` trong HTML trang chủ.
///
/// Mỗi tên model được chuẩn hoá qua [`super::converter::giai_quyet_model`], hoặc giữ nguyên
/// nếu khớp slug hợp lệ `^[a-z0-9._-]+$`, loại bỏ trùng lặp và giới hạn tối đa 64 mục.
pub fn trich_model_tu_html(html: &str) -> Vec<String> {
    let lower = html.to_ascii_lowercase();
    let tag_start = lower
        .find("<script id=\"model-list\"")
        .or_else(|| lower.find("<script id='model-list'"));
    let Some(start) = tag_start else {
        return Vec::new();
    };
    let Some(gt_rel) = lower[start..].find('>') else {
        return Vec::new();
    };
    let content_start = start + gt_rel + 1_usize;
    let Some(end_rel) = lower[content_start..].find("</script") else {
        return Vec::new();
    };
    let noi_dung = html[content_start..content_start + end_rel].trim();
    let Ok(val) = serde_json::from_str::<Value>(noi_dung) else {
        return Vec::new();
    };
    let Some(ds) = val.get("models").and_then(Value::as_array) else {
        return Vec::new();
    };

    let mut ket_qua = Vec::new();
    let mut da_thay = BTreeSet::new();
    for muc in ds {
        let Some(raw) = muc.as_str() else {
            continue;
        };
        let trimmed = raw.trim();
        if trimmed.is_empty() || trimmed.len() > 128_usize {
            continue;
        }
        let ma = match super::converter::giai_quyet_model(Some(trimmed), &[]) {
            Ok(on_dinh) => on_dinh,
            Err(_) if la_slug_model_hop_le(trimmed) => trimmed.to_string(),
            Err(_) => continue,
        };
        if da_thay.insert(ma.clone()) {
            ket_qua.push(ma);
            if ket_qua.len() >= 64_usize {
                break;
            }
        }
    }
    ket_qua
}

/// Tách các khung JSON hoàn chỉnh từ bộ đệm phản hồi `batchexecute`.
///
/// Chỉ bóc tiền tố `)]}'` khi toàn bộ 4 ký tự xuất hiện ở đầu chuỗi sau `trim_start`;
/// nếu mới nhận được tiền tố dở dang (`)`, `)]`, `)]'`) thì giữ nguyên bộ đệm chờ mảnh sau.
pub fn tach_khung_batchexecute(bo_dem: &mut String) -> Vec<Value> {
    let mut s = bo_dem.trim_start();
    if s.is_empty() {
        bo_dem.clear();
        return Vec::new();
    }
    if s.len() < 4_usize && ")]}'".starts_with(s) {
        return Vec::new();
    }
    if let Some(sau_tien_to) = s.strip_prefix(")]}'") {
        s = sau_tien_to.trim_start();
    }

    let mut khung = Vec::new();
    while !s.is_empty() {
        let mut de = serde_json::Deserializer::from_str(s).into_iter::<Value>();
        match de.next() {
            Some(Ok(val)) => {
                let da_doc = de.byte_offset();
                if da_doc == 0_usize {
                    break;
                }
                // Dòng số giữa các khung là ĐỘ DÀI khung kế tiếp (định dạng batchexecute), không phải khung ⇒ bỏ qua.
                if val.is_array() {
                    khung.push(val);
                }
                s = s[da_doc..].trim_start();
            }
            Some(Err(err)) => {
                if err.is_eof() {
                    break;
                }
                if let Some(nl) = s.find('\n') {
                    s = s[nl + 1_usize..].trim_start();
                    continue;
                }
                if s.len() > 65_536_usize {
                    s = "";
                }
                break;
            }
            None => break,
        }
    }

    *bo_dem = s.to_string();
    khung
}

fn thu_gom_khung_wrb<'a>(val: &'a Value, do_sau: u8, ket_qua: &mut Vec<&'a Value>) {
    let Some(arr) = val.as_array() else {
        return;
    };
    if arr.len() >= 3_usize && arr.first().and_then(Value::as_str) == Some("wrb.fr") {
        ket_qua.push(val);
        return;
    }
    if do_sau >= 4_u8 {
        return;
    }
    for phan_tu in arr {
        if phan_tu.is_array() {
            thu_gom_khung_wrb(phan_tu, do_sau + 1_u8, ket_qua);
        }
    }
}

/// Gom tất cả khung `["wrb.fr", ...]` từ một giá trị JSON (trực tiếp hoặc mảng lồng).
pub fn trich_cac_khung_wrb(val: &Value) -> Vec<&Value> {
    let mut ket_qua = Vec::new();
    thu_gom_khung_wrb(val, 0_u8, &mut ket_qua);
    ket_qua
}

fn van_ban_ung_vien(ung_vien: &Value) -> String {
    let Some(arr) = ung_vien.as_array() else {
        return String::new();
    };
    let Some(noi_dung) = arr.get(1) else {
        return String::new();
    };
    if let Some(s) = noi_dung.as_str() {
        return s.to_string();
    }
    if let Some(parts) = noi_dung.as_array() {
        let mut out = String::new();
        for p in parts {
            if let Some(s) = p.as_str() {
                out.push_str(s);
            } else if let Some(sub) = p.as_array()
                && let Some(s) = sub.first().and_then(Value::as_str)
            {
                out.push_str(s);
            }
        }
        return out;
    }
    String::new()
}

/// Trích toàn bộ văn bản ứng viên từ một khung `["wrb.fr", rpcid, "<json>", ...]`.
pub fn trich_van_ban_khung(khung: &Value) -> String {
    let Some(arr) = khung.as_array() else {
        return String::new();
    };
    if arr.len() < 3_usize || arr.first().and_then(Value::as_str) != Some("wrb.fr") {
        return String::new();
    }
    let Some(json_str) = arr.get(2).and_then(Value::as_str) else {
        return String::new();
    };
    let Ok(du_lieu) = serde_json::from_str::<Value>(json_str) else {
        return String::new();
    };
    let Some(ung_viens) = du_lieu
        .as_array()
        .and_then(|dl| dl.get(4))
        .and_then(Value::as_array)
    else {
        return String::new();
    };
    let mut out = String::new();
    for uv in ung_viens {
        out.push_str(&van_ban_ung_vien(uv));
    }
    out
}

fn lam_sach_gia_tri_cookie(s: &str) -> String {
    s.trim()
        .chars()
        .filter(|&c| !c.is_control())
        .collect()
}

/// Đọc giá trị cookie `__Secure-1PSIDTS` mới từ các header `Set-Cookie`.
pub fn trich_set_cookie_psidts(headers: &HeaderMap) -> Option<String> {
    let mut psidts = None;
    for val in headers.get_all(SET_COOKIE) {
        let Ok(raw) = val.to_str() else {
            continue;
        };
        let cap = raw.split(';').next().unwrap_or("").trim();
        let Some((ten, gia_tri)) = cap.split_once('=') else {
            continue;
        };
        if ten.trim() == "__Secure-1PSIDTS" {
            let v = lam_sach_gia_tri_cookie(gia_tri);
            if !v.is_empty() {
                psidts = Some(v);
            }
        }
    }
    psidts
}

/// Tạo chuỗi header `Cookie` cho luồng cũ từ `__Secure-1PSID` và `__Secure-1PSIDTS` (tuỳ chọn).
pub fn tao_header_cookie_cu(psid: &str, psidts: Option<&str>) -> String {
    let psid_sach = lam_sach_gia_tri_cookie(psid);
    let mut out = format!("__Secure-1PSID={psid_sach}");
    if let Some(ts) = psidts.map(lam_sach_gia_tri_cookie).filter(|s| !s.is_empty()) {
        out.push_str("; __Secure-1PSIDTS=");
        out.push_str(&ts);
    }
    out
}

/// Tạo chuỗi header `Cookie` đầy đủ từ bảng tên-giá trị đã sắp xếp.
pub fn tao_header_cookie_day_du(cookies: &BTreeMap<String, String>) -> String {
    let mut phan = Vec::new();
    for (k, v) in cookies {
        let ten = lam_sach_gia_tri_cookie(k);
        let gia_tri = lam_sach_gia_tri_cookie(v);
        if !ten.is_empty() && !gia_tri.is_empty() {
            phan.push(format!("{ten}={gia_tri}"));
        }
    }
    phan.join("; ")
}

/// Kiểm tra phản hồi 3xx có chuyển hướng tới trang đăng nhập `https://accounts.google.com` hay không.
pub fn la_redirect_dang_nhap(status: StatusCode, headers: &HeaderMap, base_url: &str) -> bool {
    if !status.is_redirection() {
        return false;
    }
    let Some(loc) = headers
        .get(LOCATION)
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
    else {
        return false;
    };
    let parsed = reqwest::Url::parse(base_url)
        .ok()
        .and_then(|base| base.join(loc).ok())
        .or_else(|| reqwest::Url::parse(loc).ok());
    let Some(dich) = parsed else {
        return false;
    };
    dich.scheme().eq_ignore_ascii_case("https")
        && dich
            .host_str()
            .is_some_and(|h| h.eq_ignore_ascii_case("accounts.google.com"))
}

/// Khởi tạo phiên luồng cũ: tải trang chủ, trích mã phiên `SNlM0e` và ghi nhận `__Secure-1PSIDTS` mới (nếu có).
pub async fn init_cu(
    http_client: &reqwest::Client,
    base_url: &str,
    psid: &str,
    psidts: Option<&str>,
    timeout_dur: Duration,
) -> Result<(String, Option<String>), LoiGeminiWeb> {
    let base = base_url.trim_end_matches('/');
    let url = format!("{base}/");
    let cookie_hdr = tao_header_cookie_cu(psid, psidts);
    let referer = format!("{MAY_CHU_MAC_DINH}/");

    let tac_vu = async {
        let resp = http_client
            .get(&url)
            .header(COOKIE, cookie_hdr)
            .header(USER_AGENT, USER_AGENT_WEB)
            .header(
                ACCEPT,
                "text/html,application/xhtml+xml,application/xml;q=0.9,*/*;q=0.8",
            )
            .header(ACCEPT_LANGUAGE, "vi-VN,vi;q=0.9,en;q=0.8")
            .header("x-same-domain", "1")
            .header(ORIGIN, MAY_CHU_MAC_DINH)
            .header(REFERER, referer)
            .timeout(timeout_dur)
            .send()
            .await
            .map_err(|e| {
                if e.is_timeout() {
                    LoiGeminiWeb::het_gio("hết giờ kết nối tới trang chủ gemini.google.com")
                } else {
                    LoiGeminiWeb::may_chu("không tải được trang chủ gemini.google.com")
                }
            })?;

        let status = resp.status();
        let psidts_moi = trich_set_cookie_psidts(resp.headers());

        if la_redirect_dang_nhap(status, resp.headers(), base_url) {
            return Err(LoiGeminiWeb::xac_thuc("trang chuyển về miền đăng nhập"));
        }
        LoiGeminiWeb::kiem_ma_http(status.as_u16(), "trang_chu")?;
        if status != StatusCode::OK {
            return Err(LoiGeminiWeb::may_chu(format!(
                "trang chủ trả mã HTTP {}",
                status.as_u16()
            )));
        }

        const TOI_DA_HTML_TRANG_CHU: usize = 16 * 1024 * 1024;
        if let Some(len) = resp.content_length()
            && len > u64::try_from(TOI_DA_HTML_TRANG_CHU).unwrap_or(u64::MAX)
        {
            return Err(LoiGeminiWeb::may_chu(
                "trang chủ gemini.google.com vượt giới hạn kích thước",
            ));
        }
        let mut resp = resp;
        let mut raw_html = Vec::new();
        while let Some(manh) = resp.chunk().await.map_err(|e| {
            if e.is_timeout() {
                LoiGeminiWeb::het_gio("hết giờ đọc trang chủ gemini.google.com")
            } else {
                LoiGeminiWeb::may_chu("lỗi đọc nội dung trang chủ gemini.google.com")
            }
        })? {
            let tong = raw_html
                .len()
                .checked_add(manh.len())
                .ok_or_else(|| LoiGeminiWeb::may_chu("trang chủ gemini.google.com tràn kích thước"))?;
            if tong > TOI_DA_HTML_TRANG_CHU {
                return Err(LoiGeminiWeb::may_chu(
                    "trang chủ gemini.google.com vượt giới hạn kích thước",
                ));
            }
            raw_html.extend_from_slice(&manh);
        }
        let html = String::from_utf8_lossy(&raw_html);

        let Some(snlm0e) = trich_snlm0e(&html) else {
            return Err(LoiGeminiWeb::may_chu("trang chủ thiếu mã phiên"));
        };

        Ok((snlm0e, psidts_moi))
    };

    match tokio::time::timeout(timeout_dur, tac_vu).await {
        Ok(kq) => kq,
        Err(_) => Err(LoiGeminiWeb::het_gio(
            "hết giờ chờ phản hồi trang chủ gemini.google.com",
        )),
    }
}

fn day_chunk_utf8(pending_utf8: &mut Vec<u8>, chunk: &[u8], bo_dem: &mut String) {
    pending_utf8.extend_from_slice(chunk);
    loop {
        match std::str::from_utf8(pending_utf8) {
            Ok(s) => {
                bo_dem.push_str(s);
                pending_utf8.clear();
                break;
            }
            Err(err) => {
                let valid_up_to = err.valid_up_to();
                if valid_up_to > 0_usize {
                    if let Ok(hop_le) = std::str::from_utf8(&pending_utf8[..valid_up_to]) {
                        bo_dem.push_str(hop_le);
                    }
                    pending_utf8.drain(..valid_up_to);
                }
                match err.error_len() {
                    None => break,
                    Some(invalid_len) => {
                        bo_dem.push('\u{FFFD}');
                        let bo_qua = invalid_len.min(pending_utf8.len());
                        pending_utf8.drain(..bo_qua);
                    }
                }
            }
        }
    }
}

async fn xu_ly_khung_tu_bo_dem(
    bo_dem: &mut String,
    truoc: &mut String,
    dem_khung: &mut usize,
    tx: &mpsc::Sender<String>,
) -> bool {
    let khung_moi = tach_khung_batchexecute(bo_dem);
    for val in &khung_moi {
        for wrb in trich_cac_khung_wrb(val) {
            *dem_khung = dem_khung.saturating_add(1_usize);
            let hien_tai = trich_van_ban_khung(wrb);
            if hien_tai.is_empty() {
                continue;
            }
            let delta = if let Some(phan_moi) = hien_tai.strip_prefix(truoc.as_str()) {
                phan_moi.to_string()
            } else {
                hien_tai.clone()
            };
            *truoc = hien_tai;
            if !delta.is_empty() && tx.send(delta).await.is_err() {
                return false;
            }
        }
    }
    true
}

/// Gọi `batchexecute` ở luồng cũ và phát dần từng phần chênh văn bản qua kênh `tx`.
#[allow(clippy::too_many_arguments)]
pub async fn generate_stream_cu(
    http_client: &reqwest::Client,
    base_url: &str,
    psid: &str,
    psidts: Option<&str>,
    snlm0e: &str,
    prompt: &str,
    ten_model: &str,
    max_resp_bytes: usize,
    timeout_dur: Duration,
    tx: mpsc::Sender<String>,
) -> Result<Option<String>, LoiGeminiWeb> {
    let model_chuan = super::converter::ten_chuan_cua_model(ten_model);
    let req_arr = json!([[prompt], Value::Null, [model_chuan]]);
    let req_arr_str = serde_json::to_string(&req_arr)
        .map_err(|_| LoiGeminiWeb::may_chu("không mã hoá được tham số yêu cầu"))?;
    let f_req = serde_json::to_string(&json!([Value::Null, req_arr_str]))
        .map_err(|_| LoiGeminiWeb::may_chu("không mã hoá được khung batchexecute"))?;

    let base = base_url.trim_end_matches('/');
    let url = format!("{base}/_/BardChatUi/data/batchexecute");
    let cookie_hdr = tao_header_cookie_cu(psid, psidts);
    let referer = format!("{MAY_CHU_MAC_DINH}/");
    let query_params = [
        ("rpcids", RPC_TAO_NOI_DUNG),
        ("source-path", "/"),
        ("hl", "vi"),
        ("rt", "c"),
    ];
    let form_params = [("f.req", f_req.as_str()), ("at", snlm0e)];

    let tac_vu = async {
        let mut resp = http_client
            .post(&url)
            .query(&query_params)
            .header(COOKIE, cookie_hdr)
            .header(USER_AGENT, USER_AGENT_WEB)
            .header(ACCEPT_LANGUAGE, "vi-VN,vi;q=0.9,en;q=0.8")
            .header("x-same-domain", "1")
            .header(ORIGIN, MAY_CHU_MAC_DINH)
            .header(REFERER, referer)
            .header(
                CONTENT_TYPE,
                "application/x-www-form-urlencoded;charset=UTF-8",
            )
            .form(&form_params)
            .timeout(timeout_dur)
            .send()
            .await
            .map_err(|e| {
                if e.is_timeout() {
                    LoiGeminiWeb::het_gio("hết giờ chờ phản hồi chat từ gemini.google.com")
                } else {
                    LoiGeminiWeb::may_chu("không kết nối được tới gemini.google.com khi đang chat")
                }
            })?;

        let status = resp.status();
        let psidts_moi = trich_set_cookie_psidts(resp.headers());

        if la_redirect_dang_nhap(status, resp.headers(), base_url) {
            return Err(LoiGeminiWeb::xac_thuc("trang chuyển về miền đăng nhập"));
        }
        LoiGeminiWeb::kiem_ma_http(status.as_u16(), "chat")?;
        if status != StatusCode::OK {
            return Err(LoiGeminiWeb::may_chu(format!(
                "chat trả mã HTTP {}",
                status.as_u16()
            )));
        }

        let mut pending_utf8 = Vec::new();
        let mut bo_dem = String::new();
        let mut truoc = String::new();
        let mut dem_khung = 0_usize;
        let mut tong_bytes = 0_usize;

        while let Some(chunk) = resp.chunk().await.map_err(|e| {
            if e.is_timeout() {
                LoiGeminiWeb::het_gio("hết giờ chờ luồng đáp án từ gemini.google.com")
            } else {
                LoiGeminiWeb::may_chu("mất kết nối khi đang đọc luồng chat gemini.google.com")
            }
        })? {
            tong_bytes = tong_bytes.saturating_add(chunk.len());
            if tong_bytes > max_resp_bytes {
                return Err(LoiGeminiWeb::may_chu(format!(
                    "phản hồi gemini.google.com vượt giới hạn {max_resp_bytes} byte"
                )));
            }
            day_chunk_utf8(&mut pending_utf8, &chunk, &mut bo_dem);
            if !xu_ly_khung_tu_bo_dem(&mut bo_dem, &mut truoc, &mut dem_khung, &tx).await {
                return Ok(psidts_moi);
            }
        }

        if !pending_utf8.is_empty() {
            bo_dem.push_str(&String::from_utf8_lossy(&pending_utf8));
            pending_utf8.clear();
            if !xu_ly_khung_tu_bo_dem(&mut bo_dem, &mut truoc, &mut dem_khung, &tx).await {
                return Ok(psidts_moi);
            }
        }

        if dem_khung == 0_usize {
            return Err(LoiGeminiWeb::may_chu(
                "đáp án không đúng cấu trúc batchexecute",
            ));
        }

        Ok(psidts_moi)
    };

    match tokio::time::timeout(timeout_dur, tac_vu).await {
        Ok(kq) => kq,
        Err(_) => Err(LoiGeminiWeb::het_gio(
            "hết giờ chờ luồng đáp án từ gemini.google.com",
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::Router;
    use axum::body::Body;
    use axum::http::Response;
    use axum::routing::{get, post};

    #[test]
    fn test_loi_gemini_web_va_kiem_ma_http() {
        assert!(LoiGeminiWeb::kiem_ma_http(200_u16, "init").is_ok());
        assert!(LoiGeminiWeb::kiem_ma_http(302_u16, "init").is_ok());

        let loi_401 = LoiGeminiWeb::kiem_ma_http(401_u16, "init").expect_err("phải báo 401");
        assert_eq!(loi_401.ma, 401_u16);
        assert_eq!(loi_401.loai, LoaiLoiGemini::XacThuc);

        let loi_403 = LoiGeminiWeb::kiem_ma_http(403_u16, "chat").expect_err("phải báo 401");
        assert_eq!(loi_403.ma, 401_u16);
        assert_eq!(loi_403.loai, LoaiLoiGemini::XacThuc);

        let loi_429 = LoiGeminiWeb::kiem_ma_http(429_u16, "chat").expect_err("phải báo 429");
        assert_eq!(loi_429.ma, 429_u16);
        assert_eq!(loi_429.loai, LoaiLoiGemini::HanMuc);
        let api_429: LoiApi = loi_429.into();
        assert_eq!(api_429.ma, 429_u16);
        assert!(
            api_429
                .tieu_de
                .iter()
                .any(|(k, v)| k == "Retry-After" && v == "1")
        );

        let loi_400 = LoiGeminiWeb::kiem_ma_http(400_u16, "chat").expect_err("phải giữ 400");
        assert_eq!(loi_400.ma, 400_u16);
        assert_eq!(loi_400.loai, LoaiLoiGemini::MayChu);

        let loi_503 = LoiGeminiWeb::kiem_ma_http(503_u16, "chat").expect_err("phải đổi 502");
        assert_eq!(loi_503.ma, 502_u16);
        assert_eq!(loi_503.loai, LoaiLoiGemini::MayChu);

        let bg_chua = LoiGeminiWeb::botguard_chua_cau_hinh("chưa cấu hình");
        assert_eq!(bg_chua.ma, 503_u16);
        assert_eq!(bg_chua.loai, LoaiLoiGemini::BotGuardChuaCauHinh);

        let bg_loi = LoiGeminiWeb::botguard_loi("lỗi botguard");
        assert_eq!(bg_loi.ma, 502_u16);
        assert_eq!(bg_loi.loai, LoaiLoiGemini::BotGuardLoi);
    }

    #[test]
    fn test_trich_snlm0e() {
        let html = r##"<script>window.WIZ_global_data = {"foo":"SNlM0e","SNlM0e" : "AJv123:456\u003d","bar":1};</script>"##;
        assert_eq!(trich_snlm0e(html).as_deref(), Some("AJv123:456="));

        let html_rong = r##"{"SNlM0e":""}"##;
        assert_eq!(trich_snlm0e(html_rong), None);

        let html_thieu = r##"<html><body>không có mã</body></html>"##;
        assert_eq!(trich_snlm0e(html_thieu), None);
    }

    #[test]
    fn test_trich_model_tu_html() {
        let html = r##"
            <html>
            <SCRIPT ID="model-list" type="application/json">
                {"models": ["gemini-3-flash", "gemini-2.5-pro", "gemini-3-flash", "bad model!", "", 123]}
            </SCRIPT>
            </html>
        "##;
        let ds = trich_model_tu_html(html);
        assert_eq!(
            ds,
            vec![
                "gemini-3-flash".to_string(),
                "gemini-2.5-pro".to_string()
            ]
        );

        let mut nhieu_model = Vec::new();
        for i in 0_usize..80_usize {
            nhieu_model.push(format!("model-slug-{i}"));
        }
        let html_nhieu = format!(
            r##"<script id="model-list">{}</script>"##,
            json!({"models": nhieu_model})
        );
        assert_eq!(trich_model_tu_html(&html_nhieu).len(), 64_usize);
        assert!(trich_model_tu_html("<html></html>").is_empty());
    }

    #[test]
    fn test_tach_khung_batchexecute_va_trich_van_ban() {
        let mut bo_dem = String::from(")]");
        assert!(tach_khung_batchexecute(&mut bo_dem).is_empty());
        assert_eq!(bo_dem, ")]");

        bo_dem.push_str("}'\n123\n[[\"wrb.fr\",");
        assert!(tach_khung_batchexecute(&mut bo_dem).is_empty());

        let noi_dung_1 = json!([null, null, null, null, [["c_1", "Xin chào"]]]);
        let noi_dung_2 = json!([
            null,
            null,
            null,
            null,
            [["c_1", ["Xin chào ", ["thế giới"]]]]
        ]);
        let phan_tiep = format!(
            "\"hNvQH\",{}]]\nrac khong phai json\n[[\"wrb.fr\",\"hNvQH\",{}]]\n",
            serde_json::to_string(&noi_dung_1.to_string()).expect("json1"),
            serde_json::to_string(&noi_dung_2.to_string()).expect("json2"),
        );
        bo_dem.push_str(&phan_tiep);

        let khung = tach_khung_batchexecute(&mut bo_dem);
        assert!(bo_dem.is_empty());

        let mut wrb_list = Vec::new();
        for v in &khung {
            wrb_list.extend(trich_cac_khung_wrb(v));
        }
        assert_eq!(wrb_list.len(), 2_usize);
        assert_eq!(trich_van_ban_khung(wrb_list[0]), "Xin chào");
        assert_eq!(trich_van_ban_khung(wrb_list[1]), "Xin chào thế giới");
        assert_eq!(trich_van_ban_khung(&json!(["di", 1])), "");
    }

    #[test]
    fn test_day_chunk_utf8_cat_giua_ky_tu() {
        let goc = "Xin chào thế giới 🚀!";
        let bytes = goc.as_bytes();
        let mut pending = Vec::new();
        let mut bo_dem = String::new();
        for &b in bytes {
            day_chunk_utf8(&mut pending, &[b], &mut bo_dem);
        }
        assert!(pending.is_empty());
        assert_eq!(bo_dem, goc);
    }

    #[test]
    fn test_cookie_va_redirect_helpers() {
        let mut headers = HeaderMap::new();
        headers.append(
            SET_COOKIE,
            "__Secure-1PSIDTS=ts_cu; Path=/; Secure".parse().expect("hdr"),
        );
        headers.append(
            SET_COOKIE,
            "__Secure-1PSIDTS=ts_moi; Path=/; HttpOnly".parse().expect("hdr"),
        );
        assert_eq!(
            trich_set_cookie_psidts(&headers).as_deref(),
            Some("ts_moi")
        );

        assert_eq!(
            tao_header_cookie_cu("psid_1\r\n", Some("ts_1")),
            "__Secure-1PSID=psid_1; __Secure-1PSIDTS=ts_1"
        );
        assert_eq!(tao_header_cookie_cu("psid_1", None), "__Secure-1PSID=psid_1");

        let mut map = BTreeMap::new();
        map.insert("b".to_string(), "2".to_string());
        map.insert("a".to_string(), "1".to_string());
        assert_eq!(tao_header_cookie_day_du(&map), "a=1; b=2");

        let mut redir_hdr = HeaderMap::new();
        redir_hdr.insert(
            LOCATION,
            "https://accounts.google.com/ServiceLogin"
                .parse()
                .expect("loc"),
        );
        assert!(la_redirect_dang_nhap(
            StatusCode::FOUND,
            &redir_hdr,
            MAY_CHU_MAC_DINH
        ));
        assert!(!la_redirect_dang_nhap(
            StatusCode::OK,
            &redir_hdr,
            MAY_CHU_MAC_DINH
        ));

        let mut local_hdr = HeaderMap::new();
        local_hdr.insert(LOCATION, "/app".parse().expect("loc"));
        assert!(!la_redirect_dang_nhap(
            StatusCode::FOUND,
            &local_hdr,
            MAY_CHU_MAC_DINH
        ));
    }

    #[tokio::test]
    async fn test_init_cu_va_generate_stream_cu_mock() {
        let app = Router::new()
            .route(
                "/",
                get(|| async {
                    let html = r##"<html><script>"SNlM0e":"snlm_test_123"</script></html>"##;
                    Response::builder()
                        .status(StatusCode::OK)
                        .header(SET_COOKIE, "__Secure-1PSIDTS=ts_xoay_1; Path=/")
                        .body(Body::from(html))
                        .expect("resp")
                }),
            )
            .route(
                "/_/BardChatUi/data/batchexecute",
                post(|| async {
                    let k1 = json!([null, null, null, null, [["c1", "Xin "]]]).to_string();
                    let k2 = json!([null, null, null, null, [["c1", "Xin chào!"]]]).to_string();
                    let body = format!(
                        ")]}}'\n50\n[[\"wrb.fr\",\"hNvQH\",{}]]\n60\n[[\"wrb.fr\",\"hNvQH\",{}]]\n",
                        serde_json::to_string(&k1).expect("k1"),
                        serde_json::to_string(&k2).expect("k2"),
                    );
                    Response::builder()
                        .status(StatusCode::OK)
                        .header(SET_COOKIE, "__Secure-1PSIDTS=ts_xoay_2; Path=/")
                        .body(Body::from(body))
                        .expect("resp")
                }),
            );

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind");
        let addr = listener.local_addr().expect("addr");
        let server = tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });

        let base_url = format!("http://{addr}");
        let client = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .expect("client");

        let (snlm0e, psidts_init) = init_cu(
            &client,
            &base_url,
            "psid_gia",
            None,
            Duration::from_secs(5_u64),
        )
        .await
        .expect("init_cu");
        assert_eq!(snlm0e, "snlm_test_123");
        assert_eq!(psidts_init.as_deref(), Some("ts_xoay_1"));

        let (tx, mut rx) = mpsc::channel(8_usize);
        let psidts_chat = generate_stream_cu(
            &client,
            &base_url,
            "psid_gia",
            psidts_init.as_deref(),
            &snlm0e,
            "Chào",
            "gemini-3-flash",
            1024_usize * 1024_usize,
            Duration::from_secs(5_u64),
            tx,
        )
        .await
        .expect("generate_stream_cu");
        assert_eq!(psidts_chat.as_deref(), Some("ts_xoay_2"));

        let mut deltas = Vec::new();
        while let Some(d) = rx.recv().await {
            deltas.push(d);
        }
        assert_eq!(deltas, vec!["Xin ".to_string(), "chào!".to_string()]);

        server.abort();
    }
}
