//! Máy khách HTTP cho giao diện web `gemini.google.com` (giao thức `batchexecute`).
//!
//! Giao thức web của Google không chính thức và có thể thay đổi bất cứ lúc nào.
//! Mọi lỗi đều được bọc thành [`LoiGeminiWeb`] có cấu trúc và tuyệt đối không
//! mang cookie hay nội dung đáp án thô ra ngoài.

use std::collections::BTreeMap;
use std::fmt;
use std::fs;
use std::io::Write;
use std::net::IpAddr;
use std::path::Path;
use std::time::Duration;

use reqwest::StatusCode;
use reqwest::header::{
    ACCEPT, ACCEPT_LANGUAGE, CONTENT_TYPE, COOKIE, HeaderMap, HeaderName, HeaderValue, LOCATION,
    ORIGIN, REFERER, SET_COOKIE,
};
use serde_json::{Value, json};
use tokio::sync::mpsc;

use super::luong_moi::{GhepChu, phat_not};
use crate::loi::LoiApi;

/// Địa chỉ máy chủ web Gemini mặc định.
pub const MAY_CHU_MAC_DINH: &str = "https://gemini.google.com";

/// Địa chỉ trang lấy ngữ cảnh xoay cookie mặc định.
pub const URL_ROTATE_COOKIES_PAGE: &str = "https://accounts.google.com/RotateCookiesPage";

/// Địa chỉ điểm cuối xoay cookie `__Secure-1PSIDTS` mặc định.
pub const URL_ROTATE_COOKIES: &str = "https://accounts.google.com/RotateCookies";

/// Chu kỳ xoay cookie mặc định (giây).
pub const KHOANG_XOAY_COOKIE_MAC_DINH_GIAY: u64 = 600;

/// Chu kỳ xoay cookie tối thiểu (giây).
pub const KHOANG_XOAY_COOKIE_TOI_THIEU_GIAY: u64 = 60;

/// Mã RPC tạo nội dung trong giao thức `batchexecute`.
pub const RPC_TAO_NOI_DUNG: &str = "hNvQH";

/// Mã RPC truy vấn trạng thái người dùng và danh sách model khả dụng.
pub const RPC_GET_USER_STATUS: &str = "otAQ7b";

/// Mã RPC trang `/usage` dùng để lấy gói và hạn mức.
pub const RPC_GET_USAGE_INFO: &str = "jSf9Qc";

/// Chuỗi `User-Agent` trình duyệt gửi kèm yêu cầu web Gemini.
/// User-Agent khi không có trình duyệt BotGuard. Được gắn vào máy khách HTTP ở `tao_http_client_an_toan`, không gắn ở từng lời gọi.
pub const USER_AGENT_WEB: &str = "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/126.0.0.0 Safari/537.36";

/// Phân loại lỗi có cấu trúc của máy khách `gemini-web`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LoaiLoiGemini {
    XacThuc,
    BiChanTruyCap,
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
    pub thu_lai_sau_giay: Option<u64>,
}

impl LoiGeminiWeb {
    /// Tạo lỗi xác thực (HTTP 401).
    pub fn xac_thuc(thong_diep: impl Into<String>) -> Self {
        Self {
            ma: 401_u16,
            loai: LoaiLoiGemini::XacThuc,
            code: "gemini_auth_error",
            thong_diep: thong_diep.into(),
            thu_lai_sau_giay: None,
        }
    }

    /// Tạo lỗi bị từ chối truy cập (HTTP 403 — có thể do chặn IP/vùng hoặc quyền tài khoản).
    pub fn bi_chan_truy_cap(thong_diep: impl Into<String>) -> Self {
        Self {
            ma: 403_u16,
            loai: LoaiLoiGemini::BiChanTruyCap,
            code: "gemini_forbidden",
            thong_diep: thong_diep.into(),
            thu_lai_sau_giay: None,
        }
    }

    /// Tạo lỗi giới hạn lượt gọi (HTTP 429).
    pub fn han_muc(thong_diep: impl Into<String>) -> Self {
        Self {
            ma: 429_u16,
            loai: LoaiLoiGemini::HanMuc,
            code: "gemini_rate_limit",
            thong_diep: thong_diep.into(),
            thu_lai_sau_giay: None,
        }
    }

    /// Tạo lỗi giới hạn lượt gọi (HTTP 429) kèm thời gian chờ `Retry-After` đã kẹp `1..=3600` giây.
    pub fn han_muc_voi_cho(thong_diep: impl Into<String>, giay: Option<u64>) -> Self {
        Self {
            ma: 429_u16,
            loai: LoaiLoiGemini::HanMuc,
            code: "gemini_rate_limit",
            thong_diep: thong_diep.into(),
            thu_lai_sau_giay: giay.map(|g| g.clamp(1_u64, 3600_u64)),
        }
    }

    /// Tạo lỗi phía máy chủ Google hoặc sai định dạng phản hồi (HTTP 502).
    pub fn may_chu(thong_diep: impl Into<String>) -> Self {
        Self {
            ma: 502_u16,
            loai: LoaiLoiGemini::MayChu,
            code: "gemini_upstream_error",
            thong_diep: thong_diep.into(),
            thu_lai_sau_giay: None,
        }
    }

    /// Tạo lỗi hết thời gian chờ kết nối hoặc đọc phản hồi (HTTP 504).
    pub fn het_gio(thong_diep: impl Into<String>) -> Self {
        Self {
            ma: 504_u16,
            loai: LoaiLoiGemini::HetGio,
            code: "gemini_timeout",
            thong_diep: thong_diep.into(),
            thu_lai_sau_giay: None,
        }
    }

    /// Tạo lỗi chưa cấu hình dịch vụ phụ BotGuard (HTTP 503).
    pub fn botguard_chua_cau_hinh(thong_diep: impl Into<String>) -> Self {
        Self {
            ma: 503_u16,
            loai: LoaiLoiGemini::BotGuardChuaCauHinh,
            code: "botguard_not_configured",
            thong_diep: thong_diep.into(),
            thu_lai_sau_giay: None,
        }
    }

    /// Tạo lỗi từ dịch vụ phụ BotGuard (HTTP 502).
    pub fn botguard_loi(thong_diep: impl Into<String>) -> Self {
        Self::botguard_loi_voi_ma("botguard_error", thong_diep)
    }

    /// Tạo lỗi từ dịch vụ phụ BotGuard kèm mã loại lỗi công khai (HTTP 502).
    pub fn botguard_loi_voi_ma(code: &'static str, thong_diep: impl Into<String>) -> Self {
        Self {
            ma: 502_u16,
            loai: LoaiLoiGemini::BotGuardLoi,
            code,
            thong_diep: thong_diep.into(),
            thu_lai_sau_giay: None,
        }
    }

    /// Trích số giây chờ dương từ header `Retry-After` và kẹp trong khoảng `1..=3600`.
    pub fn trich_retry_after_giay(headers: &HeaderMap) -> Option<u64> {
        headers
            .get("retry-after")
            .and_then(|v| v.to_str().ok())
            .map(str::trim)
            .and_then(|s| s.parse::<u64>().ok())
            .filter(|&n| n > 0_u64)
            .map(|n| n.clamp(1_u64, 3600_u64))
    }

    /// Kiểm tra mã trạng thái HTTP từ thượng nguồn và quy đổi sang [`LoiGeminiWeb`].
    pub fn kiem_ma_http(ma: u16, buoc: &str) -> Result<(), LoiGeminiWeb> {
        if ma == 401_u16 {
            return Err(Self::xac_thuc(format!(
                "Cookie Google không được gemini.google.com chấp nhận ở bước {buoc} (HTTP 401)"
            )));
        }
        if ma == 403_u16 {
            return Err(Self::bi_chan_truy_cap(format!(
                "Truy cập gemini.google.com bị từ chối ở bước {buoc} (HTTP 403)"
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
                thu_lai_sau_giay: None,
            });
        }
        Ok(())
    }

    /// Kiểm tra mã trạng thái HTTP kèm header phản hồi để bảo toàn `Retry-After` khi gặp HTTP 429.
    pub fn kiem_ma_http_voi_headers(
        ma: u16,
        headers: &HeaderMap,
        buoc: &str,
    ) -> Result<(), LoiGeminiWeb> {
        if ma == 429_u16 {
            return Err(Self::han_muc_voi_cho(
                format!("gemini.google.com giới hạn lượt gọi ở bước {buoc} (HTTP 429)"),
                Self::trich_retry_after_giay(headers),
            ));
        }
        Self::kiem_ma_http(ma, buoc)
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
            LoaiLoiGemini::BiChanTruyCap => "permission_error",
            LoaiLoiGemini::HanMuc => "rate_limit_error",
            LoaiLoiGemini::MayChu
            | LoaiLoiGemini::HetGio
            | LoaiLoiGemini::BotGuardChuaCauHinh
            | LoaiLoiGemini::BotGuardLoi => "api_error",
        };
        let mut api = Self::new(err.ma, err.thong_diep, Some(loai), Some(err.code));
        if err.loai == LoaiLoiGemini::HanMuc {
            api = api.voi_tieu_de(
                "Retry-After",
                err.thu_lai_sau_giay.unwrap_or(1_u64).to_string(),
            );
        }
        api
    }
}

/// Mã trạng thái tài khoản trả về từ RPC `GetUserStatus`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrangThaiTaiKhoan {
    SanSang = 1000,
    TamKhongKhaDung = 1014,
    ChuaXacThuc = 1016,
    BiTuChoi = 1021,
    KhongTinCay = 1033,
    ChoDieuKhoan = 1040,
    DieuKhoanCu = 1042,
    BiGiamHoChan = 1054,
    CanGiamHoDuyet = 1057,
    KhuVucBiChan = 1060,
}

impl TrangThaiTaiKhoan {
    /// Ánh xạ mã số từ RPC `GetUserStatus` sang [`TrangThaiTaiKhoan`].
    pub fn tu_ma_so(ma: Option<i64>) -> Self {
        match ma {
            None | Some(1000_i64) => Self::SanSang,
            Some(1014_i64) => Self::TamKhongKhaDung,
            Some(1016_i64) => Self::ChuaXacThuc,
            Some(1021_i64) => Self::BiTuChoi,
            Some(1033_i64) => Self::KhongTinCay,
            Some(1040_i64) => Self::ChoDieuKhoan,
            Some(1042_i64) => Self::DieuKhoanCu,
            Some(1054_i64) => Self::BiGiamHoChan,
            Some(1057_i64) => Self::CanGiamHoDuyet,
            Some(1060_i64) => Self::KhuVucBiChan,
            _ => Self::BiTuChoi,
        }
    }

    /// Trả về `true` khi tài khoản ở trạng thái sẵn sàng sử dụng.
    pub fn la_san_sang(self) -> bool {
        self == Self::SanSang
    }

    /// Trả về mô tả ngắn gọn cho trạng thái tài khoản.
    pub fn mo_ta(self) -> &'static str {
        match self {
            Self::SanSang => "Tài khoản đã được uỷ quyền và hoạt động bình thường.",
            Self::TamKhongKhaDung => "Quyền truy cập tạm thời không khả dụng.",
            Self::ChuaXacThuc => "Phiên chưa xác thực hoặc cookie đã hết hạn.",
            Self::BiTuChoi => "Quyền truy cập tài khoản bị từ chối.",
            Self::KhongTinCay => "Tài khoản không vượt qua kiểm tra an toàn hoặc tin cậy.",
            Self::ChoDieuKhoan => "Cần chấp nhận Điều khoản dịch vụ mới nhất để tiếp tục.",
            Self::DieuKhoanCu => "Điều khoản dịch vụ đã cũ; cần chấp nhận bản mới.",
            Self::BiGiamHoChan => "Quyền truy cập bị phụ huynh hoặc người giám hộ chặn.",
            Self::CanGiamHoDuyet => "Quyền truy cập cần phụ huynh hoặc người giám hộ phê duyệt.",
            Self::KhuVucBiChan => "Gemini hiện chưa được hỗ trợ tại quốc gia/khu vực này.",
        }
    }
}

/// Kiểm tra mã lỗi RPC ở phần tử thứ 6 (`index 5`) của khung `["wrb.fr", ...]`.
///
/// Đọc mã lỗi chi tiết ở `[5, 2, 0, 1, 0]` trước, và rơi về `[5, 0]`.
pub fn kiem_khung_wrb_loi_rpc(khung: &Value) -> Result<(), LoiGeminiWeb> {
    let Some(arr) = khung.as_array() else {
        return Ok(());
    };
    if arr.first().and_then(Value::as_str) != Some("wrb.fr") {
        return Ok(());
    }
    let Some(loi_val) = arr.get(5_usize) else {
        return Ok(());
    };
    let co_loi_non_empty = match loi_val {
        Value::Null => false,
        Value::Array(a) => !a.is_empty(),
        Value::Object(o) => !o.is_empty(),
        _ => true,
    };
    if !co_loi_non_empty {
        return Ok(());
    }
    let ma_chi_tiet = loi_val
        .get(2_usize)
        .and_then(|v| v.get(0_usize))
        .and_then(|v| v.get(1_usize))
        .and_then(|v| v.get(0_usize))
        .and_then(Value::as_i64);
    let ma_ngoai = loi_val
        .as_array()
        .and_then(|v| v.first())
        .and_then(Value::as_i64);
    for ma in [ma_chi_tiet, ma_ngoai].into_iter().flatten() {
        if ma == 1060_i64 {
            return Err(LoiGeminiWeb::bi_chan_truy_cap(
                "RPC batchexecute bị chặn IP/khu vực (mã 1060)",
            ));
        }
        if super::luong_moi::la_ma_han_muc(ma) {
            return Err(LoiGeminiWeb::han_muc(format!(
                "RPC batchexecute hết hạn mức (mã {ma})"
            )));
        }
        if ma == 7_i64 {
            return Err(LoiGeminiWeb::xac_thuc(
                "RPC batchexecute bị từ chối quyền (mã 7)",
            ));
        }
    }
    if let Some(ma) = ma_chi_tiet.or(ma_ngoai) {
        return Err(LoiGeminiWeb::may_chu(format!(
            "RPC batchexecute trả lỗi (mã {ma})"
        )));
    }
    Err(LoiGeminiWeb::may_chu(
        "RPC batchexecute trả lỗi không xác định",
    ))
}

/// Kết quả phân tích RPC `GetUserStatus` (`otAQ7b`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KetQuaTrangThaiNguoiDung {
    pub trang_thai: TrangThaiTaiKhoan,
    pub models: Vec<super::converter::ModelKhaDung>,
    pub capacity_mac_dinh: Option<(u64, u32)>,
    pub personal_context_disabled: Option<bool>,
}

/// Đọc trạng thái tắt Personal Context từ mục hồ sơ trong `GetUserStatus` (`part_body[21]`).
///
/// Phần tử thứ 5 (`index 4`) biểu thị `enabled`; hàm trả về `Some(!enabled)` nếu là bool.
pub fn phan_tich_personal_context_disabled(val: Option<&Value>) -> Option<bool> {
    let enabled = val?.as_array()?.get(4_usize)?.as_bool()?;
    Some(!enabled)
}

/// Nội dung JSON mà RPC `ma` trả trong thân `batchexecute`.
fn noi_dung_rpc(body: &str, ma: &str) -> Result<Value, LoiGeminiWeb> {
    let mut bo_dem = body.to_string();
    for val in &tach_khung_batchexecute(&mut bo_dem) {
        for wrb in trich_cac_khung_wrb(val) {
            let Some(arr) = wrb.as_array() else {
                continue;
            };
            if arr.get(1_usize).and_then(Value::as_str) != Some(ma) {
                continue;
            }
            kiem_khung_wrb_loi_rpc(wrb)?;
            let Some(json_str) = arr.get(2_usize).and_then(Value::as_str) else {
                continue;
            };
            return serde_json::from_str(json_str)
                .map_err(|_| LoiGeminiWeb::may_chu(format!("RPC {ma} có nội dung JSON không hợp lệ")));
        }
    }
    Err(LoiGeminiWeb::may_chu(format!("Phản hồi batchexecute thiếu khung {ma}")))
}

/// Phân tích thân phản hồi `batchexecute` của RPC `GetUserStatus` (`otAQ7b`).
pub fn phan_tich_ket_qua_get_user_status(body: &str) -> Result<KetQuaTrangThaiNguoiDung, LoiGeminiWeb> {
    let part_body = noi_dung_rpc(body, RPC_GET_USER_STATUS)?;
    let trang_thai =
        TrangThaiTaiKhoan::tu_ma_so(part_body.get(14_usize).and_then(Value::as_i64));
    let personal_context_disabled =
        phan_tich_personal_context_disabled(part_body.get(21_usize));
    let chua_xac_thuc = trang_thai == TrangThaiTaiKhoan::ChuaXacThuc;
    let models = super::converter::phan_tich_models_tu_rpc(&part_body, chua_xac_thuc);
    let tier_flags: Vec<i64> = part_body
        .get(16_usize)
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(Value::as_i64).collect())
        .unwrap_or_default();
    let capability_flags: Vec<i64> = part_body
        .get(17_usize)
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(Value::as_i64).collect())
        .unwrap_or_default();
    let capacity_mac_dinh = (!tier_flags.is_empty() || !capability_flags.is_empty())
        .then(|| super::converter::tinh_dung_luong_model(&tier_flags, &capability_flags));
    Ok(KetQuaTrangThaiNguoiDung {
        trang_thai,
        models,
        capacity_mac_dinh,
        personal_context_disabled,
    })
}

/// Một cửa sổ hạn mức của phiên web: `loai` 1 = 5 giờ, 2 = tuần.
#[derive(Clone, Debug, PartialEq)]
pub struct CuaSoHanMuc {
    pub loai: i64,
    /// Phần đã dùng, 0–1.
    pub da_dung: f64,
    pub hoi_luc: Option<i64>,
}

/// Hạn mức trang `gemini.google.com/usage` hiện.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct HanMucWeb {
    pub goi: Option<&'static str>,
    pub cua_so: Vec<CuaSoHanMuc>,
}

/// Mục loại này là số credit mua thêm, không phải một cửa sổ có phần đã dùng.
const LOAI_CREDIT: i64 = 3;

/// Phân tích thân phản hồi của RPC `GetUsageInfo` (`jSf9Qc`): `[mã gói, [[còn lại, phần đã dùng, loại, [[giây hồi]]], …], …]`.
pub fn phan_tich_han_muc(body: &str) -> Result<HanMucWeb, LoiGeminiWeb> {
    let v = noi_dung_rpc(body, RPC_GET_USAGE_INFO)?;
    let goi = match v[0].as_i64() {
        Some(1) => Some("free"),
        Some(2) => Some("pro"),
        Some(3 | 6) => Some("ultra"),
        Some(4) => Some("plus"),
        _ => None,
    };
    // Google đổi dạng trả thì báo hỏng để giữ số cũ, không coi là «không có hạn mức».
    let la = || LoiGeminiWeb::may_chu(format!("RPC {RPC_GET_USAGE_INFO} trả hạn mức ở dạng chưa biết"));
    let cua_so = v[1]
        .as_array()
        .ok_or_else(la)?
        .iter()
        .filter(|m| m[2].as_i64() != Some(LOAI_CREDIT))
        .map(|m| {
            let moc = &m[3][0];
            Some(CuaSoHanMuc { loai: m[2].as_i64()?, da_dung: m[1].as_f64()?, hoi_luc: moc.as_i64().or_else(|| moc[0].as_i64()) })
        })
        .collect::<Option<Vec<_>>>()
        .ok_or_else(la)?;
    Ok(HanMucWeb { goi, cua_so })
}

/// Gọi RPC `GetUserStatus` (`otAQ7b`) để lấy trạng thái tài khoản, danh sách model và capacity.
pub async fn lay_trang_thai_nguoi_dung(
    http_client: &reqwest::Client,
    base_url: &str,
    cookies: &mut BTreeMap<String, String>,
    snlm0e: &str,
    timeout_dur: Duration,
) -> Result<KetQuaTrangThaiNguoiDung, LoiGeminiWeb> {
    let body = goi_rpc_doc(http_client, base_url, cookies, snlm0e, timeout_dur, (RPC_GET_USER_STATUS, "[1]", "/app")).await?;
    phan_tich_ket_qua_get_user_status(&body)
}

/// Gọi RPC `GetUsageInfo` (`jSf9Qc`) để lấy gói và hạn mức của tài khoản.
pub async fn lay_han_muc(
    http_client: &reqwest::Client,
    base_url: &str,
    cookies: &mut BTreeMap<String, String>,
    snlm0e: &str,
    timeout_dur: Duration,
) -> Result<HanMucWeb, LoiGeminiWeb> {
    let body = goi_rpc_doc(http_client, base_url, cookies, snlm0e, timeout_dur, (RPC_GET_USAGE_INFO, "[]", "/usage")).await?;
    phan_tich_han_muc(&body)
}

/// Gọi một RPC chỉ đọc `(mã, tham số, trang nguồn)` qua `batchexecute`, trả thân phản hồi.
async fn goi_rpc_doc(
    http_client: &reqwest::Client,
    base_url: &str,
    cookies: &mut BTreeMap<String, String>,
    snlm0e: &str,
    timeout_dur: Duration,
    (ma, tham_so, trang): (&str, &str, &str),
) -> Result<String, LoiGeminiWeb> {
    let base = base_url.trim_end_matches('/');
    let url = format!("{base}/_/BardChatUi/data/batchexecute");
    let cookie_hdr = tao_header_cookie_cho_url(cookies, &url);
    let referer = format!("{MAY_CHU_MAC_DINH}{trang}");
    let query_params = [
        ("rpcids", ma),
        ("source-path", trang),
        ("hl", "vi"),
        ("rt", "c"),
    ];
    let yeu_cau = json!([[[ma, tham_so, null, "generic"]]]).to_string();
    let form_params = [("f.req", yeu_cau.as_str()), ("at", snlm0e)];

    let tac_vu = async {
        let resp = http_client
            .post(&url)
            .query(&query_params)
            .header(COOKIE, cookie_hdr)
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
                    LoiGeminiWeb::het_gio(format!("hết giờ gọi RPC {ma}"))
                } else {
                    LoiGeminiWeb::may_chu(format!("không kết nối được khi gọi RPC {ma}"))
                }
            })?;

        let status = resp.status();
        let ma_http = status.as_u16();
        let resp_headers = resp.headers().clone();

        if la_redirect_dang_nhap(status, &resp_headers, base_url) {
            return Err(LoiGeminiWeb::xac_thuc("trang chuyển về miền đăng nhập"));
        }
        if ma_http != 401_u16 && ma_http != 403_u16 {
            super::luong_moi::cap_nhat_cookies_tu_set_cookie(&resp_headers, cookies);
        }
        LoiGeminiWeb::kiem_ma_http_voi_headers(ma_http, &resp_headers, ma)?;
        if status != StatusCode::OK {
            return Err(LoiGeminiWeb::may_chu(format!(
                "RPC {ma} trả mã HTTP {ma_http}"
            )));
        }

        const TOI_DA: usize = 4 * 1024 * 1024;
        doc_than_gioi_han(resp, TOI_DA, ma).await
    };

    match tokio::time::timeout(timeout_dur, tac_vu).await {
        Ok(kq) => kq,
        Err(_) => Err(LoiGeminiWeb::het_gio(format!("hết giờ chờ phản hồi từ RPC {ma}"))),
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
    // Chỉ lấy ứng viên đầu tiên nhất quán; nối nhiều phương án sẽ dính hai câu trả lời vào nhau.
    ung_viens.first().map(van_ban_ung_vien).unwrap_or_default()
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

/// Trả về miền cookie mặc định tương ứng với tên cookie Google.
pub fn mien_mac_dinh_cookie(ten: &str) -> &'static str {
    if ten.starts_with("__Host-") {
        "accounts.google.com"
    } else if ten == "OSID" || ten == "__Secure-OSID" {
        "gemini.google.com"
    } else if ten == "COMPASS" {
        ".gemini.google.com"
    } else {
        ".google.com"
    }
}

fn la_host_loopback(host: &str) -> bool {
    let h = host.trim();
    if let Some(v6) = h.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
        return v6
            .parse::<std::net::Ipv6Addr>()
            .is_ok_and(|ip| ip.is_loopback());
    }
    h.eq_ignore_ascii_case("localhost") || h.parse::<IpAddr>().is_ok_and(|ip| ip.is_loopback())
}

fn la_url_google_https(url: &reqwest::Url) -> bool {
    url.scheme().eq_ignore_ascii_case("https")
        && url.username().is_empty()
        && url.password().is_none()
        && url.port().is_none_or(|p| p == 443_u16)
        && url.host_str().is_some_and(|h| {
            let l = h.to_ascii_lowercase();
            l == "accounts.google.com" || l == "google.com" || l.ends_with(".google.com")
        })
}

/// Kiểm tra cookie `ten` có khớp với `host` đích hay không.
///
/// Đóng an toàn (trả về `false`) khi `host` rỗng; chỉ miễn kiểm tra miền cho
/// địa chỉ loopback (`localhost`, `127.0.0.1`, `::1`, `[::1]`) phục vụ máy chủ mock nội bộ.
pub fn cookie_khop_host(ten: &str, host: &str) -> bool {
    let h = host.trim().to_ascii_lowercase();
    if h.is_empty() {
        return false;
    }
    if la_host_loopback(&h) {
        return true;
    }
    let domain = mien_mac_dinh_cookie(ten);
    if let Some(suffix) = domain.strip_prefix('.') {
        h == suffix || h.ends_with(domain)
    } else {
        h == domain
    }
}

/// Tạo chuỗi header `Cookie` đã lọc theo phạm vi host của `url` (đóng an toàn khi URL không hợp lệ).
pub fn tao_header_cookie_cho_url(cookies: &BTreeMap<String, String>, url: &str) -> String {
    let Ok(parsed) = reqwest::Url::parse(url) else {
        return String::new();
    };
    let Some(host) = parsed.host_str().filter(|h| !h.is_empty()) else {
        return String::new();
    };
    let mut phan = Vec::new();
    for (k, v) in cookies {
        let ten = lam_sach_gia_tri_cookie(k);
        let gia_tri = lam_sach_gia_tri_cookie(v);
        if !ten.is_empty() && !gia_tri.is_empty() && cookie_khop_host(&ten, host) {
            phan.push(format!("{ten}={gia_tri}"));
        }
    }
    phan.join("; ")
}

/// Kiểm tra bảng cookie có phải chỉ chứa `__Secure-1PSID` và/hoặc `__Secure-1PSIDTS` hay không.
pub fn chi_co_psid_va_psidts(cookies: &BTreeMap<String, String>) -> bool {
    !cookies.is_empty()
        && cookies
            .keys()
            .all(|k| k == "__Secure-1PSID" || k == "__Secure-1PSIDTS")
}

/// Kiểm tra điều kiện cookie đầy đủ:
/// - Thiếu hoặc rỗng `__Secure-1PSID` -> `Err(XacThuc)`.
/// - Chỉ có `__Secure-1PSID` / `__Secure-1PSIDTS` -> `Ok(false)`.
/// - Đã có thêm cookie Google khác -> `Ok(true)`.
pub fn kiem_tra_cookie_day_du(cookies: &BTreeMap<String, String>) -> Result<bool, LoiGeminiWeb> {
    let co_psid = cookies
        .get("__Secure-1PSID")
        .is_some_and(|v| !v.trim().is_empty());
    if !co_psid {
        return Err(LoiGeminiWeb::xac_thuc("Thiếu cookie __Secure-1PSID"));
    }
    if chi_co_psid_va_psidts(cookies) {
        return Ok(false);
    }
    Ok(true)
}

/// Tham số cấu hình xoay cookie trích từ đối tượng `gbar_ = { CONFIG: ... }` trong HTML trang chủ.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CauHinhXoayCookie {
    pub page_url: String,
    pub og_pid: i64,
    pub rot: i64,
    pub exp_id: i64,
}

impl Default for CauHinhXoayCookie {
    fn default() -> Self {
        Self {
            page_url: URL_ROTATE_COOKIES_PAGE.to_string(),
            og_pid: 0_i64,
            rot: 0_i64,
            exp_id: 0_i64,
        }
    }
}

/// Ngữ cảnh xoay cookie thu được sau bước 1 (`GET RotateCookiesPage`).
#[derive(Clone, PartialEq, Eq)]
pub struct NguCanhXoayCookie {
    pub page_url_day_du: String,
    pub og_pid: i64,
    pub token: String,
    pub khoang_giay: u64,
}

impl fmt::Debug for NguCanhXoayCookie {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("NguCanhXoayCookie")
            .field("page_url_day_du", &self.page_url_day_du)
            .field("og_pid", &self.og_pid)
            .field("token", &"***")
            .field("khoang_giay", &self.khoang_giay)
            .finish()
    }
}

/// Kết quả xoay cookie sau bước 2 (`POST RotateCookies`).
#[derive(Clone, PartialEq, Eq)]
pub struct KetQuaXoayCookie {
    pub psidts_moi: Option<String>,
    pub khoang_xoay_giay: Option<u64>,
    pub ma_http: u16,
    pub khoa_thay_doi: Vec<String>,
}

impl fmt::Debug for KetQuaXoayCookie {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("KetQuaXoayCookie")
            .field("psidts_moi", &self.psidts_moi.as_ref().map(|_| "***"))
            .field("khoang_xoay_giay", &self.khoang_xoay_giay)
            .field("ma_http", &self.ma_http)
            .field("khoa_thay_doi", &self.khoa_thay_doi)
            .finish()
    }
}

fn json_sang_i64(val: &Value) -> Option<i64> {
    match val {
        Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                Some(i)
            } else if let Some(u) = n.as_u64() {
                i64::try_from(u).ok()
            } else {
                let f = n.as_f64()?;
                if f.is_finite() { Some(f as i64) } else { None }
            }
        }
        Value::String(s) => {
            let trimmed = s.trim();
            trimmed.parse::<i64>().ok().or_else(|| {
                trimmed
                    .parse::<f64>()
                    .ok()
                    .filter(|f| f.is_finite())
                    .map(|f| f as i64)
            })
        }
        _ => None,
    }
}

/// Trích [`CauHinhXoayCookie`] từ khối `gbar_ = { CONFIG: ... }` trong HTML trang chủ.
pub fn phan_tich_cau_hinh_xoay_tu_html(html: &str) -> Option<CauHinhXoayCookie> {
    phan_tich_cau_hinh_xoay_tu_html_voi_tuy_chon(html, MAY_CHU_MAC_DINH, false)
}

/// Trích [`CauHinhXoayCookie`] từ khối `gbar_ = { CONFIG: ... }` với tuỳ chọn cho phép loopback
/// khi `origin` là địa chỉ loopback nội bộ.
pub fn phan_tich_cau_hinh_xoay_tu_html_voi_tuy_chon(
    html: &str,
    origin: &str,
    cho_phep_loopback: bool,
) -> Option<CauHinhXoayCookie> {
    let origin_sach = origin.trim().trim_end_matches('/');
    let mut vi_tri = 0_usize;
    while let Some(tim_thay) = html[vi_tri..].find("gbar_") {
        let sau_gbar = vi_tri + tim_thay + "gbar_".len();
        vi_tri = sau_gbar;
        let Some(rest) = html[sau_gbar..].trim_start().strip_prefix('=') else {
            continue;
        };
        let Some(rest) = rest.trim_start().strip_prefix('{') else {
            continue;
        };
        let Some(rest) = rest.trim_start().strip_prefix("CONFIG") else {
            continue;
        };
        let Some(rest) = rest.trim_start().strip_prefix(':') else {
            continue;
        };
        let json_start = rest.trim_start();
        let mut iter = serde_json::Deserializer::from_str(json_start).into_iter::<Value>();
        let Some(Ok(config)) = iter.next() else {
            continue;
        };
        let Some(cfg0) = config.get(0_usize) else {
            continue;
        };
        let Some(og_pid) = cfg0
            .get(0_usize)
            .and_then(|v| v.get(5_usize))
            .and_then(json_sang_i64)
        else {
            continue;
        };
        let Some(s23) = cfg0.get(23_usize) else {
            continue;
        };
        let Some(page_url) = s23
            .get(0_usize)
            .and_then(|v| v.get(3_usize))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        else {
            continue;
        };
        let Some(rot) = s23.get(1_usize).and_then(json_sang_i64) else {
            continue;
        };
        let Some(exp_id) = s23.get(5_usize).and_then(json_sang_i64) else {
            continue;
        };
        let Ok(parsed_url) = reqwest::Url::parse(page_url) else {
            return None;
        };
        let hop_le_google = la_url_google_https(&parsed_url);
        let hop_le_loopback = cho_phep_loopback
            && matches!(parsed_url.scheme(), "http" | "https")
            && parsed_url.username().is_empty()
            && parsed_url.password().is_none()
            && reqwest::Url::parse(origin_sach).is_ok_and(|orig| {
                orig.host_str().is_some_and(la_host_loopback)
                    && (
                        parsed_url.scheme(),
                        parsed_url.host_str(),
                        parsed_url.port_or_known_default(),
                    ) == (
                        orig.scheme(),
                        orig.host_str(),
                        orig.port_or_known_default(),
                    )
            });
        if !hop_le_google && !hop_le_loopback {
            return None;
        }
        return Some(CauHinhXoayCookie {
            page_url: page_url.to_string(),
            og_pid,
            rot,
            exp_id,
        });
    }
    None
}

fn doc_so_thuc_ascii(s: &str) -> Option<(f64, &str)> {
    let s = s.trim_start();
    let bytes = s.as_bytes();
    let mut i = 0_usize;
    if bytes.get(i) == Some(&b'-') {
        i += 1_usize;
    }
    let digit_start = i;
    while i < bytes.len() && bytes[i].is_ascii_digit() {
        i += 1_usize;
    }
    if i == digit_start {
        return None;
    }
    if bytes.get(i) == Some(&b'.') {
        i += 1_usize;
        let frac_start = i;
        while i < bytes.len() && bytes[i].is_ascii_digit() {
            i += 1_usize;
        }
        if i == frac_start {
            return None;
        }
    }
    let num = s[..i].parse::<f64>().ok()?;
    if !num.is_finite() {
        return None;
    }
    Some((num, &s[i..]))
}

/// Phân tích lời gọi `init('<token>', og_pid, arg3, arg4, interval)` trong HTML trang `RotateCookiesPage`.
pub fn phan_tich_khoi_tao_trang_xoay(html: &str) -> Option<(String, i64, u64)> {
    let mut vi_tri = 0_usize;
    while let Some(tim_thay) = html[vi_tri..].find("init(") {
        let pos = vi_tri + tim_thay;
        let sau_mo = pos + "init(".len();
        vi_tri = sau_mo;
        if pos > 0_usize {
            let truoc = html.as_bytes()[pos - 1_usize];
            if truoc.is_ascii_alphanumeric() || truoc == b'_' || truoc == b'$' {
                continue;
            }
        }
        let rest = html[sau_mo..].trim_start();
        let Some(quote) = rest.chars().next().filter(|&c| c == '\'' || c == '"') else {
            continue;
        };
        let after_quote = &rest[quote.len_utf8()..];
        let mut token = String::new();
        let mut chars = after_quote.char_indices();
        let mut end_idx = None;
        let mut escaped = false;
        for (idx, ch) in chars.by_ref() {
            if escaped {
                token.push(ch);
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == quote {
                end_idx = Some(idx + ch.len_utf8());
                break;
            } else {
                token.push(ch);
            }
        }
        let Some(after_tok_idx) = end_idx else {
            continue;
        };
        if token.is_empty() {
            continue;
        }
        let Some(rest) = after_quote[after_tok_idx..].trim_start().strip_prefix(',') else {
            continue;
        };
        let Some((og_pid_f, rest)) = doc_so_thuc_ascii(rest) else {
            continue;
        };
        let Some(rest) = rest.trim_start().strip_prefix(',') else {
            continue;
        };
        let Some((_, rest)) = doc_so_thuc_ascii(rest) else {
            continue;
        };
        let Some(rest) = rest.trim_start().strip_prefix(',') else {
            continue;
        };
        let Some((_, rest)) = doc_so_thuc_ascii(rest) else {
            continue;
        };
        let Some(rest) = rest.trim_start().strip_prefix(',') else {
            continue;
        };
        let Some((interval_f, rest)) = doc_so_thuc_ascii(rest) else {
            continue;
        };
        if rest.trim_start().strip_prefix(')').is_none() {
            continue;
        }
        let og_pid = og_pid_f as i64;
        let interval = (interval_f.max(0.0) as u64).max(KHOANG_XOAY_COOKIE_TOI_THIEU_GIAY);
        return Some((token, og_pid, interval));
    }
    None
}

fn tim_hfcr_trong_value(val: &Value, do_sau: u8) -> Option<u64> {
    let arr = val.as_array()?;
    if arr.len() >= 2_usize
        && arr.first().and_then(Value::as_str) == Some("identity.hfcr")
        && let Some(Value::Number(num)) = arr.get(1_usize)
        && let Some(f) = num.as_f64()
        && f.is_finite()
    {
        return Some((f.max(0.0) as u64).max(KHOANG_XOAY_COOKIE_TOI_THIEU_GIAY));
    }
    if do_sau >= 4_u8 {
        return None;
    }
    for muc in arr {
        if let Some(kq) = tim_hfcr_trong_value(muc, do_sau + 1_u8) {
            return Some(kq);
        }
    }
    None
}

/// Phân tích khoảng chờ xoay cookie tiếp theo từ phản hồi `["identity.hfcr", <giây>]`.
pub fn phan_tich_khoang_xoay_cookie(body: &str) -> Option<u64> {
    let mut s = body.trim_start();
    if let Some(sau_tien_to) = s.strip_prefix(")]}'") {
        s = sau_tien_to.trim_start();
    }
    if let Ok(val) = serde_json::from_str::<Value>(s) {
        return tim_hfcr_trong_value(&val, 0_u8);
    }
    let mut bo_dem = body.to_string();
    for khung in tach_khung_batchexecute(&mut bo_dem) {
        if let Some(kq) = tim_hfcr_trong_value(&khung, 0_u8) {
            return Some(kq);
        }
    }
    None
}

/// Tính chu kỳ xoay cookie tiếp theo sau một lượt gọi `xoay_1psidts`.
pub fn tinh_khoang_xoay_tiep(
    ket_qua: Result<&KetQuaXoayCookie, &LoiGeminiWeb>,
    khoang_hien_tai: u64,
) -> u64 {
    match ket_qua {
        Ok(kq) => kq
            .khoang_xoay_giay
            .unwrap_or(KHOANG_XOAY_COOKIE_MAC_DINH_GIAY)
            .max(KHOANG_XOAY_COOKIE_TOI_THIEU_GIAY),
        // Trần lùi một giờ: mạng có lại thì lượt xoay kế không bị đẩy quá xa.
        Err(_) => khoang_hien_tai
            .saturating_mul(2_u64)
            .clamp(KHOANG_XOAY_COOKIE_TOI_THIEU_GIAY, 3600_u64),
    }
}

/// Hợp nhất cookie hiện tại vào bản trên đĩa mà không ghi đè giá trị mới hơn trên đĩa bằng bản cũ.
pub fn hop_nhat_cookie_khong_ghi_de_cu(
    tren_dia: &BTreeMap<String, String>,
    hien_tai: &BTreeMap<String, String>,
    ban_chup_cu: Option<&BTreeMap<String, String>>,
) -> BTreeMap<String, String> {
    let mut kq = tren_dia.clone();
    for (k, v) in hien_tai {
        if v.is_empty() {
            continue;
        }
        let bi_cu = ban_chup_cu.is_some_and(|prev| tren_dia.get(k) != prev.get(k));
        if !bi_cu {
            kq.insert(k.clone(), v.clone());
        }
    }
    kq
}

fn doc_cookies_tu_json_tren_dia(raw: &[u8]) -> Result<BTreeMap<String, String>, String> {
    if std::str::from_utf8(raw).is_ok_and(|s| s.trim().is_empty()) {
        return Ok(BTreeMap::new());
    }
    let val: Value = serde_json::from_slice(raw)
        .map_err(|_| "Tệp cookie hiện có trên đĩa không phải JSON hợp lệ".to_string())?;
    let Some(root_obj) = val.as_object() else {
        return Err("Tệp cookie hiện có trên đĩa phải là đối tượng JSON".to_string());
    };
    let mut kq = BTreeMap::new();
    match root_obj.get("cookies") {
        Some(Value::Object(c)) => {
            for (k, v) in c {
                let Some(s) = v.as_str() else {
                    return Err(
                        "Giá trị cookie trong tệp JSON hiện có không phải chuỗi".to_string(),
                    );
                };
                kq.insert(k.clone(), s.to_string());
            }
        }
        Some(_) => {
            return Err("Trường 'cookies' trong tệp cookie không phải đối tượng JSON".to_string());
        }
        None => {
            for (k, v) in root_obj {
                if let Some(s) = v.as_str() {
                    kq.insert(k.clone(), s.to_string());
                }
            }
        }
    }
    Ok(kq)
}

fn ghi_tep_cookie_nguyen_tu(path: &Path, payload: &[u8]) -> Result<(), String> {
    let thu_muc = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let ten_tep = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("cookies.json");

    let mut tep_tam = None;
    for _ in 0_usize..8_usize {
        let ten_tam = format!(
            ".{ten_tep}.tmp-{}-{}",
            std::process::id(),
            super::converter::tao_zx()
        );
        let duong_dan_tam = thu_muc.join(ten_tam);
        let mut opts = fs::OpenOptions::new();
        opts.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        match opts.open(&duong_dan_tam) {
            Ok(f) => {
                tep_tam = Some((duong_dan_tam, f));
                break;
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(_) => {
                return Err("Không tạo được tệp tạm để đồng bộ cookie".to_string());
            }
        }
    }

    let Some((duong_dan_tam, mut file)) = tep_tam else {
        return Err("Không tạo được tên tệp tạm duy nhất để đồng bộ cookie".to_string());
    };

    if file.write_all(payload).is_err() || file.flush().is_err() || file.sync_all().is_err() {
        drop(file);
        let _ = fs::remove_file(&duong_dan_tam);
        return Err("Không ghi được nội dung tệp tạm cookie".to_string());
    }
    drop(file);

    if fs::rename(&duong_dan_tam, path).is_err() {
        let _ = fs::remove_file(&duong_dan_tam);
        return Err("Không đổi tên được tệp tạm thành tệp cookie".to_string());
    }

    Ok(())
}

/// Khoá liên tiến trình trên tệp cố định; hệ điều hành nhả khoá khi đóng tệp hoặc tiến trình chết.
fn khoa_tep_cookie(path: &Path) -> Result<fs::File, String> {
    let mut duong = path.as_os_str().to_owned();
    duong.push(".lock");
    let duong = Path::new(&duong);
    let loi = || "Không tạo được tệp khoá đồng bộ cookie".to_string();
    let mut opts = fs::OpenOptions::new();
    opts.read(true).write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let tep = match opts.open(duong) {
        Ok(tep) => tep,
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
            if !fs::symlink_metadata(duong).map_err(|_| loi())?.is_file() {
                return Err(loi());
            }
            fs::OpenOptions::new()
                .read(true)
                .write(true)
                .open(duong)
                .map_err(|_| loi())?
        }
        Err(_) => return Err(loi()),
    };
    for _ in 0..300 {
        match tep.try_lock() {
            Ok(()) => return Ok(tep),
            Err(fs::TryLockError::WouldBlock) => {
                std::thread::sleep(Duration::from_millis(100));
            }
            Err(fs::TryLockError::Error(_)) => return Err(loi()),
        }
    }
    Err("Tệp cookie đang bị tiến trình khác giữ quá lâu".to_string())
}

/// Đồng bộ thay đổi cookie xuống tệp JSON một cách nguyên tử với quyền `0o600` (trên Unix).
///
/// Đọc bản hiện có trên đĩa để không ghi đè giá trị mới hơn từ tiến trình khác.
/// Không chạm đĩa nếu không có khoá nào thay đổi. Từ chối ghi nếu đường dẫn là symlink.
pub fn dong_bo_tep_cookie_json(
    path: &Path,
    ban_goc: &BTreeMap<String, String>,
    hien_tai: &BTreeMap<String, String>,
) -> Result<Vec<String>, String> {
    let _khoa = khoa_tep_cookie(path)?;
    const TOI_DA_TEP_COOKIE: u64 = 1024_u64 * 1024_u64;

    let tep_ton_tai = match fs::symlink_metadata(path) {
        Ok(meta) if meta.file_type().is_symlink() => {
            return Err("Từ chối ghi đè tệp cookie dạng symlink".to_string());
        }
        Ok(meta) if !meta.is_file() => {
            return Err("Đường dẫn tệp cookie không phải tệp thường".to_string());
        }
        Ok(meta) if meta.len() > TOI_DA_TEP_COOKIE => {
            return Err("Tệp cookie vượt quá giới hạn 1 MiB".to_string());
        }
        Ok(_) => true,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => false,
        Err(_) => {
            return Err("Không thể kiểm tra siêu dữ liệu tệp cookie".to_string());
        }
    };

    let raw = if tep_ton_tai {
        match fs::read(path) {
            Ok(bytes) => {
                if (bytes.len() as u64) > TOI_DA_TEP_COOKIE {
                    return Err("Tệp cookie vượt quá giới hạn 1 MiB".to_string());
                }
                bytes
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Vec::new(),
            Err(_) => {
                return Err("Không đọc được tệp cookie hiện có trên đĩa".to_string());
            }
        }
    } else {
        Vec::new()
    };
    dong_bo_tep_cookie_json_trong(path, ban_goc, hien_tai, &raw)
}

fn dong_bo_tep_cookie_json_trong(
    path: &Path,
    ban_goc: &BTreeMap<String, String>,
    hien_tai: &BTreeMap<String, String>,
    raw: &[u8],
) -> Result<Vec<String>, String> {
    let mut goc_json = None;
    let tren_dia = if std::str::from_utf8(raw).is_ok_and(|s| s.trim().is_empty()) {
        ban_goc.clone()
    } else {
        let tren_dia = doc_cookies_tu_json_tren_dia(raw)?;
        goc_json = serde_json::from_slice::<Value>(raw).ok();
        tren_dia
    };

    let merged = hop_nhat_cookie_khong_ghi_de_cu(&tren_dia, hien_tai, Some(ban_goc));
    let changed: Vec<String> = merged
        .iter()
        .filter(|(k, v)| tren_dia.get(*k) != Some(*v))
        .map(|(k, _)| k.clone())
        .collect();
    if changed.is_empty() {
        return Ok(Vec::new());
    }

    // Giữ nguyên cấu trúc gốc: map phẳng vẫn phẳng và giữ trường phụ; dạng bọc chỉ cập nhật `cookies`.
    let ra = match goc_json {
        Some(Value::Object(mut o)) if o.get("cookies").is_some_and(Value::is_object) => {
            o.insert("updated_at".to_string(), json!(crate::thoi_gian::unix_now_secs()));
            o.insert("cookies".to_string(), json!(merged));
            Value::Object(o)
        }
        Some(Value::Object(mut o)) => {
            for (k, v) in &merged {
                o.insert(k.clone(), Value::String(v.clone()));
            }
            Value::Object(o)
        }
        _ => json!({
            "updated_at": crate::thoi_gian::unix_now_secs(),
            "cookies": merged,
        }),
    };
    let payload = serde_json::to_vec(&ra)
        .map_err(|_| "Không mã hoá được JSON tệp cookie".to_string())?;

    ghi_tep_cookie_nguyen_tu(path, &payload)?;
    Ok(changed)
}

#[cfg(test)]
mod thu_dong_bo_cookie {
    use super::*;

    fn tao_thu_muc_tam(nhan: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "w2a-cookie-{nhan}-{}-{}",
            std::process::id(),
            super::super::converter::tao_zx()
        ));
        fs::create_dir(&dir).expect("tạo thư mục tạm");
        dir
    }

    #[test]
    fn dong_bo_tep_rong_giu_psid_khi_xoay_psidts() {
        let dir = tao_thu_muc_tam("rong");
        let path = dir.join("kho.json");
        let ban_goc = BTreeMap::from([
            ("__Secure-1PSID".to_string(), "phien-gia".to_string()),
            ("__Secure-1PSIDTS".to_string(), "cu-gia".to_string()),
        ]);
        let mut hien_tai = ban_goc.clone();
        hien_tai.insert("__Secure-1PSIDTS".to_string(), "moi-gia".to_string());
        for noi_dung in ["", " \t\r\n"] {
            fs::write(&path, noi_dung).expect("tạo kho rỗng");
            dong_bo_kho_cookie_da_tai_khoan(&path, "phien-gia", &ban_goc, &hien_tai)
                .expect("đồng bộ kho rỗng");
            let val: Value = serde_json::from_slice(&fs::read(&path).expect("đọc kho"))
                .expect("đọc JSON");
            assert_eq!(val["cookies"]["__Secure-1PSID"], "phien-gia");
            assert_eq!(val["cookies"]["__Secure-1PSIDTS"], "moi-gia");
        }
        fs::remove_dir_all(dir).expect("dọn thư mục tạm");
    }

    #[test]
    fn dong_bo_kho_chi_co_khoang_trang_unicode() {
        let dir = tao_thu_muc_tam("rong-unicode");
        let path = dir.join("kho.json");
        let ban_goc = BTreeMap::from([
            ("__Secure-1PSID".to_string(), "phien-gia".to_string()),
            ("__Secure-1PSIDTS".to_string(), "cu-gia".to_string()),
        ]);
        let mut hien_tai = ban_goc.clone();
        hien_tai.insert("__Secure-1PSIDTS".to_string(), "moi-gia".to_string());
        fs::write(&path, "\u{2003}\n\u{00a0}").expect("tạo kho trắng");
        dong_bo_kho_cookie_da_tai_khoan(&path, "phien-gia", &ban_goc, &hien_tai)
            .expect("đồng bộ kho trắng");
        let val: Value = serde_json::from_slice(&fs::read(&path).expect("đọc kho"))
            .expect("đọc JSON");
        assert_eq!(val["cookies"], json!(hien_tai));
        fs::remove_dir_all(dir).expect("dọn thư mục tạm");
    }

    #[test]
    fn dong_bo_khong_khoi_phuc_cookie_da_xoa_tren_dia() {
        let dir = tao_thu_muc_tam("da-xoa");
        let path = dir.join("kho.json");
        let ban_goc = BTreeMap::from([
            ("__Secure-1PSID".to_string(), "phien-gia".to_string()),
            ("__Secure-1PSIDTS".to_string(), "cu-gia".to_string()),
            ("muc-da-xoa".to_string(), "gia".to_string()),
        ]);
        let mut hien_tai = ban_goc.clone();
        hien_tai.insert("__Secure-1PSIDTS".to_string(), "moi-gia".to_string());
        let tren_dia = json!({
            "__Secure-1PSID": "phien-gia",
            "__Secure-1PSIDTS": "cu-gia",
            "du_lieu_phu": {"muc": 1}
        });
        fs::write(&path, tren_dia.to_string()).expect("ghi kho phẳng");
        dong_bo_kho_cookie_da_tai_khoan(&path, "phien-gia", &ban_goc, &hien_tai)
            .expect("đồng bộ kho phẳng");
        let mut mong_doi = tren_dia;
        mong_doi["__Secure-1PSIDTS"] = json!("moi-gia");
        let val: Value = serde_json::from_slice(&fs::read(&path).expect("đọc kho"))
            .expect("đọc JSON");
        assert_eq!(val, mong_doi);
        fs::remove_dir_all(dir).expect("dọn thư mục tạm");
    }

    #[test]
    fn dong_bo_giu_cookie_tren_dia_khi_ca_hai_ban_deu_doi() {
        let dir = tao_thu_muc_tam("cung-doi");
        let path = dir.join("kho.json");
        let ban_goc = BTreeMap::from([
            ("__Secure-1PSID".to_string(), "phien-gia".to_string()),
            ("__Secure-1PSIDTS".to_string(), "a-gia".to_string()),
        ]);
        let mut hien_tai = ban_goc.clone();
        hien_tai.insert("__Secure-1PSIDTS".to_string(), "b-gia".to_string());
        let mut tren_dia = ban_goc.clone();
        tren_dia.insert("__Secure-1PSIDTS".to_string(), "c-gia".to_string());
        let raw = json!({"cookies": tren_dia}).to_string();
        fs::write(&path, &raw).expect("ghi bản mới hơn");
        let doi = dong_bo_kho_cookie_da_tai_khoan(&path, "phien-gia", &ban_goc, &hien_tai)
            .expect("đồng bộ bản đến sau");
        assert!(doi.is_empty());
        assert_eq!(fs::read_to_string(&path).expect("đọc kho"), raw);
        fs::remove_dir_all(dir).expect("dọn thư mục tạm");
    }

    #[test]
    fn dong_bo_khong_tron_cookie_khi_doi_tai_khoan() {
        let dir = tao_thu_muc_tam("doi-phien");
        let path = dir.join("kho.json");
        let ban_goc = BTreeMap::from([
            ("__Secure-1PSID".to_string(), "phien-a-gia".to_string()),
            ("__Secure-1PSIDTS".to_string(), "cu-a-gia".to_string()),
        ]);
        let mut hien_tai = ban_goc.clone();
        hien_tai.insert("__Secure-1PSIDTS".to_string(), "moi-a-gia".to_string());
        let khac = json!({
            "__Secure-1PSID": "phien-b-gia",
            "__Secure-1PSIDTS": "cu-b-gia"
        });
        for kho in [khac.clone(), json!({"cookies": khac, "phu": 1})] {
            let raw = kho.to_string();
            fs::write(&path, &raw).expect("đổi tài khoản");
            let doi = dong_bo_kho_cookie_da_tai_khoan(
                &path, "phien-a-gia", &ban_goc, &hien_tai,
            ).expect("đồng bộ phiên cũ");
            assert!(doi.is_empty());
            assert_eq!(fs::read_to_string(&path).expect("đọc kho"), raw);
        }
        fs::remove_dir_all(dir).expect("dọn thư mục tạm");
    }

    #[test]
    fn dong_bo_khong_ghi_cookie_khi_da_xoa_phien_tren_dia() {
        let dir = tao_thu_muc_tam("xoa-phien");
        let path = dir.join("kho.json");
        let ban_goc = BTreeMap::from([("__Secure-1PSID".to_string(), "phien-gia".to_string())]);
        let mut hien_tai = ban_goc.clone();
        hien_tai.insert("__Secure-1PSIDTS".to_string(), "moi-gia".to_string());
        for raw in [r#"{"cookies":{}}"#, "{}"] {
            fs::write(&path, raw).expect("ghi kho đã xoá phiên");
            let doi = dong_bo_kho_cookie_da_tai_khoan(&path, "phien-gia", &ban_goc, &hien_tai)
                .expect("đồng bộ phiên đã xoá");
            assert!(doi.is_empty());
            assert_eq!(fs::read_to_string(&path).expect("đọc kho"), raw);
        }
        fs::remove_dir_all(dir).expect("dọn thư mục tạm");
    }

    #[test]
    fn dong_bo_khong_cuop_khoa_dang_giu_du_tep_khoa_da_cu() {
        let dir = tao_thu_muc_tam("khoa-cu");
        let path = dir.join("kho.json");
        let duong_khoa = dir.join("kho.json.lock");
        let tep = fs::File::create(&duong_khoa).expect("tạo tệp khoá");
        tep.set_modified(std::time::SystemTime::now() - Duration::from_secs(60))
            .expect("đặt thời gian cũ");
        tep.lock().expect("giữ khoá");
        let (gui, nhan) = std::sync::mpsc::channel();
        let kho = path.clone();
        let luong = std::thread::spawn(move || {
            let hien_tai = BTreeMap::from([("muc".to_string(), "gia".to_string())]);
            let kq = dong_bo_tep_cookie_json(&kho, &BTreeMap::new(), &hien_tai);
            gui.send(kq).expect("gửi kết quả");
        });
        assert!(matches!(
            nhan.recv_timeout(Duration::from_millis(500)),
            Err(std::sync::mpsc::RecvTimeoutError::Timeout)
        ));
        assert!(!path.exists());
        drop(tep);
        nhan.recv_timeout(Duration::from_secs(5))
            .expect("chờ nhả khoá")
            .expect("đồng bộ sau khi nhả khoá");
        luong.join().expect("kết thúc đồng bộ");
        assert!(duong_khoa.is_file());
        assert!(path.is_file());
        fs::remove_dir_all(dir).expect("dọn thư mục tạm");
    }

    #[test]
    fn hai_tien_trinh_dong_bo_hai_tai_khoan() {
        const BIEN_KHO: &str = "W2A_THU_DONG_BO_KHO_GIA";
        const BIEN_PHIEN: &str = "W2A_THU_DONG_BO_PHIEN_GIA";
        if let Some(duong) = std::env::var_os(BIEN_KHO) {
            let path = Path::new(&duong);
            let psid = std::env::var(BIEN_PHIEN).expect("phiên giả");
            let ban_goc = BTreeMap::from([
                ("__Secure-1PSID".to_string(), psid.clone()),
                ("__Secure-1PSIDTS".to_string(), "cu-gia".to_string()),
            ]);
            let mut hien_tai = ban_goc.clone();
            hien_tai.insert("__Secure-1PSIDTS".to_string(), format!("moi-{psid}"));
            fs::write(path.with_extension(&psid), "").expect("báo sẵn sàng");
            let doi = dong_bo_kho_cookie_da_tai_khoan(path, &psid, &ban_goc, &hien_tai)
                .expect("đồng bộ tài khoản");
            assert_eq!(doi, ["__Secure-1PSIDTS"]);
            return;
        }

        let dir = tao_thu_muc_tam("hai-tien-trinh");
        let path = dir.join("kho.json");
        let cac_phien = ["phien-a-gia", "phien-b-gia"];
        let kho = cac_phien.map(|p| format!("__Secure-1PSID={p}; __Secure-1PSIDTS=cu-gia"));
        fs::write(&path, json!(kho).to_string()).expect("ghi kho chung");
        let khoa = khoa_tep_cookie(&path).expect("giữ khoá trước khi chạy");
        let ten = std::thread::current().name().expect("tên bài thử").to_string();
        let mut con = cac_phien.map(|psid| {
            std::process::Command::new(std::env::current_exe().expect("tệp chạy thử"))
                .arg("--exact")
                .arg(&ten)
                .env(BIEN_KHO, &path)
                .env(BIEN_PHIEN, psid)
                .spawn()
                .expect("chạy tiến trình đồng bộ")
        });
        let dau = std::time::Instant::now();
        while !cac_phien.iter().all(|p| path.with_extension(p).exists()) {
            assert!(dau.elapsed() < Duration::from_secs(10), "chờ hai tiến trình");
            std::thread::sleep(Duration::from_millis(10));
        }
        std::thread::sleep(Duration::from_millis(200));
        let dang_cho = con.iter_mut().all(|c| c.try_wait().expect("kiểm tra tiến trình").is_none());
        drop(khoa);
        for c in &mut con {
            assert!(c.wait().expect("chờ đồng bộ").success());
        }
        assert!(dang_cho, "không được ghi khi tiến trình khác giữ khoá");
        let da_ghi: Vec<String> = serde_json::from_slice(&fs::read(&path).expect("đọc kho"))
            .expect("đọc mảng tài khoản");
        assert_eq!(da_ghi.len(), 2);
        for (chuoi, psid) in da_ghi.iter().zip(cac_phien) {
            let muc = super::super::luong_moi::tach_tat_ca_cookie(chuoi);
            assert_eq!(muc["__Secure-1PSID"], psid);
            assert_eq!(muc["__Secure-1PSIDTS"], format!("moi-{psid}"));
        }
        fs::remove_dir_all(dir).expect("dọn thư mục tạm");
    }

    #[test]
    fn dong_bo_khong_xoa_tep_du_lieu_cung_ten_khac_duoi() {
        let dir = tao_thu_muc_tam("khac-duoi");
        let du_lieu = dir.join("kho.lock");
        fs::write(&du_lieu, "du-lieu-gia").expect("ghi dữ liệu");
        fs::OpenOptions::new()
            .write(true)
            .open(&du_lieu)
            .expect("mở dữ liệu")
            .set_modified(std::time::SystemTime::now() - Duration::from_secs(60))
            .expect("đặt thời gian cũ");
        let hien_tai = BTreeMap::from([("muc".to_string(), "gia".to_string())]);
        dong_bo_tep_cookie_json(&dir.join("kho.json"), &BTreeMap::new(), &hien_tai)
            .expect("đồng bộ kho JSON");
        assert_eq!(fs::read_to_string(du_lieu).expect("đọc dữ liệu"), "du-lieu-gia");
        fs::remove_dir_all(dir).expect("dọn thư mục tạm");
    }
}

fn cap_nhat_chuoi_cookie_cho_psid(
    chuoi: &str,
    psid: &str,
    ban_goc: &BTreeMap<String, String>,
    hien_tai: &BTreeMap<String, String>,
) -> Option<(String, Vec<String>)> {
    let tren_dia_tk = super::luong_moi::tach_tat_ca_cookie(chuoi);
    if tren_dia_tk.get("__Secure-1PSID").map(String::as_str) != Some(psid) {
        return None;
    }
    let merged = hop_nhat_cookie_khong_ghi_de_cu(&tren_dia_tk, hien_tai, Some(ban_goc));
    let changed: Vec<String> = merged
        .iter()
        .filter(|(k, v)| tren_dia_tk.get(*k) != Some(*v))
        .map(|(k, _)| k.clone())
        .collect();
    if changed.is_empty() {
        return Some((chuoi.to_string(), Vec::new()));
    }
    Some((tao_header_cookie_day_du(&merged), changed))
}

/// Đồng bộ cookie xoay mới vào kho nhiều tài khoản (mảng JSON `["..."]`, đối tượng
/// `{"cookies": ["..."]}`, đối tượng 1 tài khoản `{"cookies": {...}}`, map phẳng, hoặc
/// văn bản thuần từng dòng).
///
/// Giữ nguyên định dạng gốc và mọi tài khoản khác. Chặn symlink, tệp không thường,
/// tệp vượt 1 MiB và UTF-8 không hợp lệ. Không ghi đĩa nếu không có thay đổi.
pub fn dong_bo_kho_cookie_da_tai_khoan(
    path: &Path,
    psid: &str,
    ban_goc: &BTreeMap<String, String>,
    hien_tai: &BTreeMap<String, String>,
) -> Result<Vec<String>, String> {
    let _khoa = khoa_tep_cookie(path)?;
    dong_bo_kho_cookie_da_tai_khoan_trong(path, psid, ban_goc, hien_tai)
}

fn dong_bo_kho_cookie_da_tai_khoan_trong(
    path: &Path,
    psid: &str,
    ban_goc: &BTreeMap<String, String>,
    hien_tai: &BTreeMap<String, String>,
) -> Result<Vec<String>, String> {
    const TOI_DA_TEP_COOKIE: u64 = 1024_u64 * 1024_u64;

    let tep_ton_tai = match fs::symlink_metadata(path) {
        Ok(meta) if meta.file_type().is_symlink() => {
            return Err("Từ chối ghi đè tệp cookie dạng symlink".to_string());
        }
        Ok(meta) if !meta.is_file() => {
            return Err("Đường dẫn tệp cookie không phải tệp thường".to_string());
        }
        Ok(meta) if meta.len() > TOI_DA_TEP_COOKIE => {
            return Err("Tệp cookie vượt quá giới hạn 1 MiB".to_string());
        }
        Ok(_) => true,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => false,
        Err(_) => {
            return Err("Không thể kiểm tra siêu dữ liệu tệp cookie".to_string());
        }
    };

    if !tep_ton_tai {
        return dong_bo_tep_cookie_json_trong(path, ban_goc, hien_tai, &[]);
    }

    let raw = match fs::read(path) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return dong_bo_tep_cookie_json_trong(path, ban_goc, hien_tai, &[]);
        }
        Err(_) => {
            return Err("Không đọc được tệp cookie hiện có trên đĩa".to_string());
        }
    };
    if (raw.len() as u64) > TOI_DA_TEP_COOKIE {
        return Err("Tệp cookie vượt quá giới hạn 1 MiB".to_string());
    }
    let txt = std::str::from_utf8(&raw)
        .map_err(|_| "Tệp cookie không phải UTF-8 hợp lệ".to_string())?;
    let trimmed = txt.trim();
    if trimmed.is_empty() {
        return dong_bo_tep_cookie_json_trong(path, ban_goc, hien_tai, &raw);
    }
    if psid.trim().is_empty() {
        return Ok(Vec::new());
    }

    if trimmed.starts_with('[') {
        let mut val: Value = serde_json::from_str(trimmed)
            .map_err(|_| "Tệp cookie JSON mảng không hợp lệ".to_string())?;
        let arr = val
            .as_array_mut()
            .ok_or_else(|| "Tệp cookie phải là mảng chuỗi JSON".to_string())?;
        let mut changed = Vec::new();
        for muc in arr.iter_mut() {
            let s = muc
                .as_str()
                .ok_or_else(|| "Mỗi phần tử trong tệp cookie JSON phải là chuỗi".to_string())?;
            if let Some((chuoi_moi, da_doi)) =
                cap_nhat_chuoi_cookie_cho_psid(s, psid, ban_goc, hien_tai)
            {
                if !da_doi.is_empty() {
                    *muc = Value::String(chuoi_moi);
                    changed = da_doi;
                }
                break;
            }
        }
        if changed.is_empty() {
            return Ok(Vec::new());
        }
        let payload = serde_json::to_vec(&val)
            .map_err(|_| "Không mã hoá được JSON tệp cookie".to_string())?;
        ghi_tep_cookie_nguyen_tu(path, &payload)?;
        return Ok(changed);
    }

    if trimmed.starts_with('{') {
        let mut val: Value = serde_json::from_str(trimmed)
            .map_err(|_| "Tệp cookie JSON đối tượng không hợp lệ".to_string())?;
        let is_mang_cookies = val
            .as_object()
            .and_then(|o| o.get("cookies"))
            .is_some_and(Value::is_array);
        if !is_mang_cookies {
            // Chỉ cập nhật khi tệp một tài khoản còn đúng phiên.
            let tren_dia = doc_cookies_tu_json_tren_dia(trimmed.as_bytes())?;
            if tren_dia.get("__Secure-1PSID").map(String::as_str) != Some(psid) {
                return Ok(Vec::new());
            }
            return dong_bo_tep_cookie_json_trong(path, ban_goc, hien_tai, &raw);
        }
        let arr = val
            .as_object_mut()
            .and_then(|o| o.get_mut("cookies"))
            .and_then(Value::as_array_mut)
            .ok_or_else(|| "Trường 'cookies' trong tệp cookie không phải mảng".to_string())?;
        let mut changed = Vec::new();
        for muc in arr.iter_mut() {
            let s = muc
                .as_str()
                .ok_or_else(|| "Mỗi phần tử trong \"cookies\" phải là chuỗi".to_string())?;
            if let Some((chuoi_moi, da_doi)) =
                cap_nhat_chuoi_cookie_cho_psid(s, psid, ban_goc, hien_tai)
            {
                if !da_doi.is_empty() {
                    *muc = Value::String(chuoi_moi);
                    changed = da_doi;
                }
                break;
            }
        }
        if changed.is_empty() {
            return Ok(Vec::new());
        }
        let payload = serde_json::to_vec(&val)
            .map_err(|_| "Không mã hoá được JSON tệp cookie".to_string())?;
        ghi_tep_cookie_nguyen_tu(path, &payload)?;
        return Ok(changed);
    }

    // Định dạng văn bản thuần từng dòng
    let mut ket_qua = String::with_capacity(txt.len() + 64_usize);
    let mut changed = Vec::new();
    let mut da_tim_thay = false;
    for dong_day_du in txt.split_inclusive('\n') {
        let (noi_dung, ket_dong) = if let Some(s) = dong_day_du.strip_suffix("\r\n") {
            (s, "\r\n")
        } else if let Some(s) = dong_day_du.strip_suffix('\n') {
            (s, "\n")
        } else {
            (dong_day_du, "")
        };
        let s_trim = noi_dung.trim();
        if !da_tim_thay && !s_trim.is_empty() && !s_trim.starts_with('#')
            && let Some((chuoi_moi, da_doi)) =
                cap_nhat_chuoi_cookie_cho_psid(s_trim, psid, ban_goc, hien_tai)
        {
            da_tim_thay = true;
            if !da_doi.is_empty() {
                changed = da_doi;
                ket_qua.push_str(&chuoi_moi);
                ket_qua.push_str(ket_dong);
                continue;
            }
        }
        ket_qua.push_str(dong_day_du);
    }

    if changed.is_empty() {
        return Ok(Vec::new());
    }
    ghi_tep_cookie_nguyen_tu(path, ket_qua.as_bytes())?;
    Ok(changed)
}

async fn doc_than_gioi_han(
    mut resp: reqwest::Response,
    toi_da_bytes: usize,
    nhan_buoc: &str,
) -> Result<String, LoiGeminiWeb> {
    if let Some(len) = resp.content_length()
        && len > u64::try_from(toi_da_bytes).unwrap_or(u64::MAX)
    {
        return Err(LoiGeminiWeb::may_chu(format!(
            "phản hồi {nhan_buoc} vượt giới hạn kích thước"
        )));
    }
    let mut raw = Vec::new();
    while let Some(manh) = resp.chunk().await.map_err(|e| {
        if e.is_timeout() {
            LoiGeminiWeb::het_gio(format!("hết giờ đọc phản hồi {nhan_buoc}"))
        } else {
            LoiGeminiWeb::may_chu(format!("lỗi đọc nội dung phản hồi {nhan_buoc}"))
        }
    })? {
        let tong = raw
            .len()
            .checked_add(manh.len())
            .ok_or_else(|| LoiGeminiWeb::may_chu(format!("phản hồi {nhan_buoc} tràn kích thước")))?;
        if tong > toi_da_bytes {
            return Err(LoiGeminiWeb::may_chu(format!(
                "phản hồi {nhan_buoc} vượt giới hạn kích thước"
            )));
        }
        raw.extend_from_slice(&manh);
    }
    Ok(String::from_utf8_lossy(&raw).into_owned())
}

/// Bước 1 xoay cookie: tải `RotateCookiesPage` và trích token + chu kỳ xoay ban đầu.
pub async fn lay_ngu_canh_xoay_cookie(
    http_client: &reqwest::Client,
    cau_hinh: &CauHinhXoayCookie,
    cookies: &mut BTreeMap<String, String>,
    origin: &str,
    timeout_dur: Duration,
) -> Result<NguCanhXoayCookie, LoiGeminiWeb> {
    let origin_sach = origin.trim_end_matches('/');
    let mut url = reqwest::Url::parse(&cau_hinh.page_url)
        .map_err(|_| LoiGeminiWeb::may_chu("URL RotateCookiesPage không hợp lệ"))?;
    let hop_le_loopback = matches!(url.scheme(), "http" | "https")
        && url.username().is_empty()
        && url.password().is_none()
        && reqwest::Url::parse(origin_sach).is_ok_and(|orig| {
            orig.host_str().is_some_and(la_host_loopback)
                && (url.scheme(), url.host_str(), url.port_or_known_default())
                    == (orig.scheme(), orig.host_str(), orig.port_or_known_default())
        });
    if !la_url_google_https(&url) && !hop_le_loopback {
        return Err(LoiGeminiWeb::may_chu(
            "URL RotateCookiesPage bị từ chối vì không thuộc miền Google hợp lệ",
        ));
    }
    {
        let mut qp = url.query_pairs_mut();
        qp.clear();
        qp.append_pair("og_pid", &cau_hinh.og_pid.to_string());
        qp.append_pair("rot", &cau_hinh.rot.to_string());
        qp.append_pair("origin", origin_sach);
        qp.append_pair("exp_id", &cau_hinh.exp_id.to_string());
    }
    let page_url_day_du = url.to_string();
    let cookie_hdr = tao_header_cookie_cho_url(cookies, &page_url_day_du);
    let referer = format!("{origin_sach}/");

    let tac_vu = async {
        let resp = http_client
            .get(&page_url_day_du)
            .header(COOKIE, cookie_hdr)
            .header(
                ACCEPT,
                "text/html,application/xhtml+xml,application/xml;q=0.9,*/*;q=0.8",
            )
            .header(REFERER, referer)
            .header("sec-fetch-dest", "iframe")
            .header("sec-fetch-mode", "navigate")
            .header("sec-fetch-site", "same-site")
            .timeout(timeout_dur)
            .send()
            .await
            .map_err(|e| {
                if e.is_timeout() {
                    LoiGeminiWeb::het_gio("hết giờ kết nối tới RotateCookiesPage")
                } else {
                    LoiGeminiWeb::may_chu("không tải được RotateCookiesPage")
                }
            })?;

        let status = resp.status();
        let resp_headers = resp.headers().clone();

        let ma_http = status.as_u16();
        if ma_http == 401_u16 {
            return Err(LoiGeminiWeb::xac_thuc(
                "RotateCookiesPage từ chối xác thực (HTTP 401)",
            ));
        }
        if ma_http == 403_u16 {
            return Err(LoiGeminiWeb::bi_chan_truy_cap(
                "RotateCookiesPage bị từ chối truy cập (HTTP 403)",
            ));
        }
        if !la_redirect_dang_nhap(status, &resp_headers, origin_sach) {
            super::luong_moi::cap_nhat_cookies_tu_set_cookie(&resp_headers, cookies);
        }
        LoiGeminiWeb::kiem_ma_http_voi_headers(ma_http, &resp_headers, "rotate_cookies_page")?;
        if !status.is_success() {
            return Err(LoiGeminiWeb::may_chu(format!(
                "RotateCookiesPage trả mã HTTP {ma_http}"
            )));
        }

        const TOI_DA_BODY_XOAY: usize = 1024 * 1024;
        let body = doc_than_gioi_han(resp, TOI_DA_BODY_XOAY, "RotateCookiesPage").await?;
        let Some((token, og_pid, khoang_giay)) = phan_tich_khoi_tao_trang_xoay(&body) else {
            return Err(LoiGeminiWeb::may_chu(
                "RotateCookiesPage thiếu lời gọi khởi tạo xoay cookie",
            ));
        };

        Ok(NguCanhXoayCookie {
            page_url_day_du,
            og_pid,
            token,
            khoang_giay,
        })
    };

    match tokio::time::timeout(timeout_dur, tac_vu).await {
        Ok(kq) => kq,
        Err(_) => Err(LoiGeminiWeb::het_gio(
            "hết giờ chờ phản hồi từ RotateCookiesPage",
        )),
    }
}

/// Bước 2 xoay cookie: gọi `POST RotateCookies`, nhận `Set-Cookie` khi HTTP 2xx
/// hoặc HTTP 429 có `identity.hfcr`; HTTP 403 có `identity.hfcr` giữ nguyên cookie
/// và trả khoảng chờ máy chủ chỉ định.
pub async fn xoay_1psidts(
    http_client: &reqwest::Client,
    ngu_canh: &NguCanhXoayCookie,
    cookies: &mut BTreeMap<String, String>,
    timeout_dur: Duration,
) -> Result<KetQuaXoayCookie, LoiGeminiWeb> {
    let page_url = reqwest::Url::parse(&ngu_canh.page_url_day_du).map_err(|_| {
        LoiGeminiWeb::may_chu("URL RotateCookies bị từ chối vì không thuộc miền Google hợp lệ")
    })?;
    let la_google = la_url_google_https(&page_url);
    let la_loopback = matches!(page_url.scheme(), "http" | "https")
        && page_url.username().is_empty()
        && page_url.password().is_none()
        && page_url.host_str().is_some_and(la_host_loopback);
    if !la_google && !la_loopback {
        return Err(LoiGeminiWeb::may_chu(
            "URL RotateCookies bị từ chối vì không thuộc miền Google hợp lệ",
        ));
    }
    let mut r_url = page_url.clone();
    r_url.set_path("/RotateCookies");
    r_url.set_query(None);
    r_url.set_fragment(None);
    let rotate_url = r_url.to_string();
    let rotate_origin = page_url.origin().ascii_serialization();

    let cookie_hdr = tao_header_cookie_cho_url(cookies, &rotate_url);
    let body_gui = serde_json::to_string(&json!([ngu_canh.og_pid, ngu_canh.token]))
        .map_err(|_| LoiGeminiWeb::may_chu("không mã hoá được thân RotateCookies"))?;

    let tac_vu = async {
        let resp = http_client
            .post(&rotate_url)
            .header(COOKIE, cookie_hdr)
            .header(CONTENT_TYPE, "application/json")
            .header(ORIGIN, rotate_origin.clone())
            .header(REFERER, &ngu_canh.page_url_day_du)
            .header("cache-control", "no-cache")
            .header("pragma", "no-cache")
            .body(body_gui)
            .timeout(timeout_dur)
            .send()
            .await
            .map_err(|e| {
                if e.is_timeout() {
                    LoiGeminiWeb::het_gio("hết giờ gọi RotateCookies")
                } else {
                    LoiGeminiWeb::may_chu("không kết nối được tới RotateCookies")
                }
            })?;

        let status = resp.status();
        let ma_http = status.as_u16();
        let resp_headers = resp.headers().clone();

        if ma_http == 401_u16 {
            return Err(LoiGeminiWeb::xac_thuc(
                "RotateCookies thất bại (HTTP 401)",
            ));
        }
        if la_redirect_dang_nhap(status, &resp_headers, &rotate_origin) {
            return Err(LoiGeminiWeb::xac_thuc("RotateCookies chuyển về trang đăng nhập"));
        }

        const TOI_DA_BODY_XOAY: usize = 1024 * 1024;
        let body = match doc_than_gioi_han(resp, TOI_DA_BODY_XOAY, "RotateCookies").await {
            Ok(s) => s,
            Err(err) if status.is_success() => return Err(err),
            Err(_) => String::new(),
        };
        let khoang_xoay_giay = phan_tich_khoang_xoay_cookie(&body);

        if let Some(khoang) = khoang_xoay_giay.filter(|_| {
            status.is_success()
                || matches!(status, StatusCode::TOO_MANY_REQUESTS | StatusCode::FORBIDDEN)
        }) {
            if ma_http != 200_u16 {
                tracing::warn!(
                    ma_http,
                    khoang_giay = khoang,
                    "gemini-web: RotateCookies trả mã HTTP khác 200 nhưng có identity.hfcr; dùng khoảng chờ máy chủ"
                );
            }
        } else if !status.is_success() {
            LoiGeminiWeb::kiem_ma_http_voi_headers(ma_http, &resp_headers, "rotate_cookies")?;
            return Err(LoiGeminiWeb::may_chu(format!(
                "RotateCookies trả mã HTTP {ma_http} không kèm khoảng chờ"
            )));
        }

        // Chỉ nhận cookie sau khi đã kiểm tra kết quả xoay; riêng HTTP 403 giữ nguyên cookie.
        let khoa_thay_doi: Vec<String> = if status == StatusCode::FORBIDDEN {
            Vec::new()
        } else {
            let cookies_truoc = cookies.clone();
            super::luong_moi::cap_nhat_cookies_tu_set_cookie(&resp_headers, cookies);
            cookies
                .iter()
                .filter(|(k, v)| cookies_truoc.get(*k) != Some(*v))
                .map(|(k, _)| k.clone())
                .collect()
        };

        Ok(KetQuaXoayCookie {
            psidts_moi: cookies.get("__Secure-1PSIDTS").cloned(),
            khoang_xoay_giay,
            ma_http,
            khoa_thay_doi,
        })
    };

    match tokio::time::timeout(timeout_dur, tac_vu).await {
        Ok(kq) => kq,
        Err(_) => Err(LoiGeminiWeb::het_gio(
            "hết giờ chờ phản hồi từ RotateCookies",
        )),
    }
}

#[cfg(test)]
mod thu_xoay_cookie {
    use super::*;

    #[tokio::test]
    async fn xoay_chuyen_dang_nhap_kem_hfcr_van_loi_xac_thuc() {
        let lang_nghe = tokio::net::TcpListener::bind(("localhost", 0))
            .await.expect("mở máy chủ giả");
        let dia_chi = lang_nghe.local_addr().expect("địa chỉ máy chủ giả");
        let app = axum::Router::new().route(
            "/RotateCookies",
            axum::routing::post(|| async {
                (
                    StatusCode::FOUND,
                    [
                        ("location", "https://accounts.google.com/ServiceLogin"),
                        ("set-cookie", "__Secure-1PSIDTS=khong-nhan-gia; Path=/"),
                    ],
                    r#"["identity.hfcr",120]"#,
                )
            }),
        );
        let may_chu = tokio::spawn(async move {
            let _ = axum::serve(lang_nghe, app).await;
        });
        let http = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .no_proxy()
            .build().expect("tạo máy khách");
        let ngu_canh = NguCanhXoayCookie {
            page_url_day_du: format!("http://{dia_chi}/RotateCookiesPage"),
            og_pid: 1,
            token: "token-gia".to_string(),
            khoang_giay: 600,
        };
        let mut cookies = BTreeMap::from([
            ("__Secure-1PSIDTS".to_string(), "cu-gia".to_string()),
        ]);
        let kq = xoay_1psidts(&http, &ngu_canh, &mut cookies, Duration::from_secs(5)).await;
        may_chu.abort();
        let Err(loi) = kq else {
            panic!("chuyển đăng nhập phải báo lỗi");
        };
        assert_eq!(loi.loai, LoaiLoiGemini::XacThuc);
        assert_eq!(cookies["__Secure-1PSIDTS"], "cu-gia");
    }

    #[test]
    fn xoay_loi_co_tran_roi_thanh_cong_ve_mac_dinh() {
        let loi = LoiGeminiWeb::may_chu("lỗi giả");
        let mut khoang = KHOANG_XOAY_COOKIE_MAC_DINH_GIAY;
        for mong_doi in [1200, 2400, 3600, 3600] {
            khoang = tinh_khoang_xoay_tiep(Err(&loi), khoang);
            assert_eq!(khoang, mong_doi);
        }
        let kq = KetQuaXoayCookie {
            psidts_moi: Some("moi-gia".to_string()),
            khoang_xoay_giay: None,
            ma_http: 200,
            khoa_thay_doi: vec!["__Secure-1PSIDTS".to_string()],
        };
        assert_eq!(
            tinh_khoang_xoay_tiep(Ok(&kq), khoang),
            KHOANG_XOAY_COOKIE_MAC_DINH_GIAY,
        );
    }

    async fn xoay_voi_phan_hoi_gia(
        status: StatusCode,
        than: &'static str,
        cookies: &mut BTreeMap<String, String>,
    ) -> Result<KetQuaXoayCookie, LoiGeminiWeb> {
        let lang_nghe = tokio::net::TcpListener::bind(("localhost", 0))
            .await
            .expect("mở máy chủ giả");
        let cong = lang_nghe.local_addr().expect("đọc cổng").port();
        let app = axum::Router::new().route(
            "/RotateCookies",
            axum::routing::post(move || async move {
                (
                    status,
                    [
                        ("set-cookie", "__Secure-1PSIDTS=moi-gia; Path=/; Secure"),
                        ("location", "https://accounts.google.com/dang-nhap-gia"),
                    ],
                    than,
                )
            }),
        );
        let may_chu = tokio::spawn(async move {
            let _ = axum::serve(lang_nghe, app).await;
        });
        let http = reqwest::Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .expect("tạo máy khách");
        let ngu_canh = NguCanhXoayCookie {
            page_url_day_du: format!("http://localhost:{cong}/RotateCookiesPage"),
            og_pid: 1,
            token: "token-gia".to_string(),
            khoang_giay: KHOANG_XOAY_COOKIE_MAC_DINH_GIAY,
        };
        let kq = xoay_1psidts(&http, &ngu_canh, cookies, Duration::from_secs(5)).await;
        may_chu.abort();
        kq
    }

    #[tokio::test]
    async fn xoay_loi_khong_ghi_cookie_tu_phan_hoi() {
        let ban_goc = BTreeMap::from([
            ("__Secure-1PSID".to_string(), "phien-gia".to_string()),
            ("__Secure-1PSIDTS".to_string(), "cu-gia".to_string()),
        ]);
        for status in [StatusCode::FOUND, StatusCode::INTERNAL_SERVER_ERROR] {
            let mut cookies = ban_goc.clone();
            let kq = xoay_voi_phan_hoi_gia(status, "", &mut cookies).await;
            assert!(kq.is_err());
            assert_eq!(cookies, ban_goc);
        }
    }

    #[tokio::test]
    async fn xoay_500_co_hfcr_khong_ghi_cookie_tu_phan_hoi() {
        let ban_goc = BTreeMap::from([
            ("__Secure-1PSID".to_string(), "phien-gia".to_string()),
            ("__Secure-1PSIDTS".to_string(), "cu-gia".to_string()),
        ]);
        let mut cookies = ban_goc.clone();
        let loi = xoay_voi_phan_hoi_gia(
            StatusCode::INTERNAL_SERVER_ERROR,
            r#"["identity.hfcr",120]"#,
            &mut cookies,
        )
        .await
        .expect_err("HTTP 500 có hfcr vẫn phải báo lỗi");
        assert!(loi.thong_diep.contains("HTTP 500"));
        assert_eq!(cookies, ban_goc);
    }

    #[tokio::test]
    async fn xoay_403_co_hfcr_giu_cookie_va_tra_khoang_cho() {
        let ban_goc = BTreeMap::from([
            ("__Secure-1PSID".to_string(), "phien-gia".to_string()),
            ("__Secure-1PSIDTS".to_string(), "cu-gia".to_string()),
        ]);
        let mut cookies = ban_goc.clone();
        let kq = xoay_voi_phan_hoi_gia(
            StatusCode::FORBIDDEN,
            r#"["identity.hfcr",300]"#,
            &mut cookies,
        )
        .await
        .expect("HTTP 403 có hfcr phải trả khoảng chờ");
        assert_eq!(kq.ma_http, 403);
        assert_eq!(kq.khoang_xoay_giay, Some(300));
        assert_eq!(kq.psidts_moi.as_deref(), Some("cu-gia"));
        assert!(kq.khoa_thay_doi.is_empty());
        assert_eq!(cookies, ban_goc);
        assert_eq!(
            tinh_khoang_xoay_tiep(Ok(&kq), KHOANG_XOAY_COOKIE_MAC_DINH_GIAY),
            300
        );

        let mut cookies_rong = ban_goc.clone();
        let kq_rong = xoay_voi_phan_hoi_gia(StatusCode::FORBIDDEN, "", &mut cookies_rong).await;
        assert!(kq_rong.is_err());
        assert_eq!(cookies_rong, ban_goc);
    }

    #[tokio::test]
    async fn xoay_204_nhan_cookie_moi_khong_can_than_phan_hoi() {
        let mut cookies = BTreeMap::from([
            ("__Secure-1PSID".to_string(), "phien-gia".to_string()),
            ("__Secure-1PSIDTS".to_string(), "cu-gia".to_string()),
        ]);
        let kq = xoay_voi_phan_hoi_gia(StatusCode::NO_CONTENT, "", &mut cookies)
            .await
            .expect("xoay thành công với HTTP 204");
        assert_eq!(kq.ma_http, 204);
        assert_eq!(kq.psidts_moi.as_deref(), Some("moi-gia"));
        assert_eq!(kq.khoang_xoay_giay, None);
        assert_eq!(kq.khoa_thay_doi, ["__Secure-1PSIDTS"]);
        assert_eq!(cookies["__Secure-1PSIDTS"], "moi-gia");
    }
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
    let url = format!("{base}/app");
    let cookie_hdr = tao_header_cookie_cu(psid, psidts);
    let referer = format!("{MAY_CHU_MAC_DINH}/");

    let tac_vu = async {
        let resp = http_client
            .get(&url)
            .header(COOKIE, cookie_hdr)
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
        LoiGeminiWeb::kiem_ma_http_voi_headers(status.as_u16(), resp.headers(), "trang_chu")?;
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
            // Trang mở được mà không kèm mã phiên là trang dành cho khách: cookie không còn đăng nhập.
            return Err(LoiGeminiWeb::xac_thuc("trang chủ thiếu mã phiên"));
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
    ghep: &mut GhepChu,
    dem_khung: &mut usize,
    tx: &mpsc::Sender<String>,
) -> Result<bool, LoiGeminiWeb> {
    let khung_moi = tach_khung_batchexecute(bo_dem);
    for val in &khung_moi {
        for wrb in trich_cac_khung_wrb(val) {
            kiem_khung_wrb_loi_rpc(wrb)?;
            *dem_khung = dem_khung.saturating_add(1_usize);
            let hien_tai = trich_van_ban_khung(wrb);
            if hien_tai.is_empty() {
                continue;
            }
            let delta = ghep.nap(&hien_tai, false);
            ghep.kiem_phan_da_phat()?;
            if !delta.is_empty() && tx.send(delta).await.is_err() {
                return Ok(false);
            }
        }
    }
    Ok(true)
}

/// Khởi tạo phiên luồng cũ với đầy đủ cookie (lọc theo host), cập nhật toàn bộ `Set-Cookie`
/// và trích cấu hình xoay cookie nếu có trong HTML trang chủ.
pub async fn init_cu_voi_cookies(
    http_client: &reqwest::Client,
    base_url: &str,
    cookies: &mut BTreeMap<String, String>,
    timeout_dur: Duration,
) -> Result<(String, Option<CauHinhXoayCookie>), LoiGeminiWeb> {
    let base = base_url.trim_end_matches('/');
    let url = format!("{base}/app");
    let cookie_hdr = tao_header_cookie_cho_url(cookies, &url);
    let referer = format!("{MAY_CHU_MAC_DINH}/");

    let tac_vu = async {
        let resp = http_client
            .get(&url)
            .header(COOKIE, cookie_hdr)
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
        let ma_http = status.as_u16();
        let resp_headers = resp.headers().clone();

        if la_redirect_dang_nhap(status, &resp_headers, base_url) {
            return Err(LoiGeminiWeb::xac_thuc("trang chuyển về miền đăng nhập"));
        }
        if ma_http != 401_u16 && ma_http != 403_u16 {
            super::luong_moi::cap_nhat_cookies_tu_set_cookie(&resp_headers, cookies);
        }
        LoiGeminiWeb::kiem_ma_http_voi_headers(ma_http, &resp_headers, "trang_chu")?;
        if status != StatusCode::OK {
            return Err(LoiGeminiWeb::may_chu(format!(
                "trang chủ trả mã HTTP {ma_http}"
            )));
        }

        const TOI_DA_HTML_TRANG_CHU: usize = 16 * 1024 * 1024;
        let html =
            doc_than_gioi_han(resp, TOI_DA_HTML_TRANG_CHU, "trang chủ gemini.google.com").await?;

        let Some(snlm0e) = trich_snlm0e(&html) else {
            // Trang mở được mà không kèm mã phiên là trang dành cho khách: cookie không còn đăng nhập.
            return Err(LoiGeminiWeb::xac_thuc("trang chủ thiếu mã phiên"));
        };
        let la_loopback =
            reqwest::Url::parse(base).is_ok_and(|u| u.host_str().is_some_and(la_host_loopback));
        let cau_hinh_xoay = phan_tich_cau_hinh_xoay_tu_html_voi_tuy_chon(&html, base, la_loopback);

        Ok((snlm0e, cau_hinh_xoay))
    };

    match tokio::time::timeout(timeout_dur, tac_vu).await {
        Ok(kq) => kq,
        Err(_) => Err(LoiGeminiWeb::het_gio(
            "hết giờ chờ phản hồi trang chủ gemini.google.com",
        )),
    }
}

/// Gọi `batchexecute` ở luồng cũ với đầy đủ cookie (lọc theo host), cập nhật `Set-Cookie`,
/// gửi kèm `header_them` đã lọc ký tự điều khiển và kiểm lỗi RPC `wrb.fr`. `chi_ban_cuoi`: chỉ phát bản toàn văn cuối (đường không stream).
#[allow(clippy::too_many_arguments)]
pub async fn generate_stream_cu_voi_cookies(
    http_client: &reqwest::Client,
    base_url: &str,
    cookies: &mut BTreeMap<String, String>,
    snlm0e: &str,
    prompt: &str,
    ten_model: &str,
    header_them: Option<&BTreeMap<String, String>>,
    max_resp_bytes: usize,
    timeout_dur: Duration,
    chi_ban_cuoi: bool,
    tx: mpsc::Sender<String>,
) -> Result<(), LoiGeminiWeb> {
    let req_arr = json!([[prompt], Value::Null, [ten_model]]);
    let req_arr_str = serde_json::to_string(&req_arr)
        .map_err(|_| LoiGeminiWeb::may_chu("không mã hoá được tham số yêu cầu"))?;
    let f_req = serde_json::to_string(&json!([Value::Null, req_arr_str]))
        .map_err(|_| LoiGeminiWeb::may_chu("không mã hoá được khung batchexecute"))?;

    let base = base_url.trim_end_matches('/');
    let url = format!("{base}/_/BardChatUi/data/batchexecute");
    let cookie_hdr = tao_header_cookie_cho_url(cookies, &url);
    let referer = format!("{MAY_CHU_MAC_DINH}/");
    let query_params = [
        ("rpcids", RPC_TAO_NOI_DUNG),
        ("source-path", "/"),
        ("hl", "vi"),
        ("rt", "c"),
    ];
    let form_params = [("f.req", f_req.as_str()), ("at", snlm0e)];

    let tac_vu = async {
        let mut req = http_client
            .post(&url)
            .query(&query_params)
            .header(COOKIE, cookie_hdr)
            .header(ACCEPT_LANGUAGE, "vi-VN,vi;q=0.9,en;q=0.8")
            .header("x-same-domain", "1")
            .header(ORIGIN, MAY_CHU_MAC_DINH)
            .header(REFERER, referer)
            .header(
                CONTENT_TYPE,
                "application/x-www-form-urlencoded;charset=UTF-8",
            );

        if let Some(them) = header_them {
            for (k_raw, v_raw) in them {
                let k = k_raw.trim();
                let v = v_raw.trim();
                if k.is_empty()
                    || v.is_empty()
                    || k.chars().any(char::is_control)
                    || v.chars().any(char::is_control)
                    || matches!(
                        k.to_ascii_lowercase().as_str(),
                        "cookie"
                            | "origin"
                            | "referer"
                            | "host"
                            | "content-type"
                            | "content-length"
                            | "authorization"
                            | "transfer-encoding"
                    )
                {
                    continue;
                }
                if let (Ok(h_name), Ok(h_val)) = (
                    HeaderName::from_bytes(k.as_bytes()),
                    HeaderValue::from_str(v),
                ) {
                    req = req.header(h_name, h_val);
                }
            }
        }

        let mut resp = req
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
        let ma_http = status.as_u16();
        let resp_headers = resp.headers().clone();

        if la_redirect_dang_nhap(status, &resp_headers, base_url) {
            return Err(LoiGeminiWeb::xac_thuc("trang chuyển về miền đăng nhập"));
        }
        if ma_http != 401_u16 && ma_http != 403_u16 {
            super::luong_moi::cap_nhat_cookies_tu_set_cookie(&resp_headers, cookies);
        }
        LoiGeminiWeb::kiem_ma_http_voi_headers(ma_http, &resp_headers, "chat")?;
        if status != StatusCode::OK {
            return Err(LoiGeminiWeb::may_chu(format!(
                "chat trả mã HTTP {ma_http}"
            )));
        }

        let mut pending_utf8 = Vec::new();
        let mut bo_dem = String::new();
        let mut ghep = GhepChu::moi(chi_ban_cuoi);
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
            if !xu_ly_khung_tu_bo_dem(&mut bo_dem, &mut ghep, &mut dem_khung, &tx).await? {
                return Ok(());
            }
        }

        if !pending_utf8.is_empty() {
            bo_dem.push_str(&String::from_utf8_lossy(&pending_utf8));
            pending_utf8.clear();
            if !xu_ly_khung_tu_bo_dem(&mut bo_dem, &mut ghep, &mut dem_khung, &tx).await? {
                return Ok(());
            }
        }

        if dem_khung == 0_usize {
            return Err(LoiGeminiWeb::may_chu(
                "đáp án không đúng cấu trúc batchexecute",
            ));
        }

        phat_not(&mut ghep, &tx).await?;
        Ok(())
    };

    match tokio::time::timeout(timeout_dur, tac_vu).await {
        Ok(kq) => kq,
        Err(_) => Err(LoiGeminiWeb::het_gio(
            "hết giờ chờ luồng đáp án từ gemini.google.com",
        )),
    }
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
    let req_arr = json!([[prompt], Value::Null, [ten_model]]);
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
        let mut ghep = GhepChu::default();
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
            if !xu_ly_khung_tu_bo_dem(&mut bo_dem, &mut ghep, &mut dem_khung, &tx).await? {
                return Ok(psidts_moi);
            }
        }

        if !pending_utf8.is_empty() {
            bo_dem.push_str(&String::from_utf8_lossy(&pending_utf8));
            pending_utf8.clear();
            if !xu_ly_khung_tu_bo_dem(&mut bo_dem, &mut ghep, &mut dem_khung, &tx).await? {
                return Ok(psidts_moi);
            }
        }

        if dem_khung == 0_usize {
            return Err(LoiGeminiWeb::may_chu(
                "đáp án không đúng cấu trúc batchexecute",
            ));
        }

        phat_not(&mut ghep, &tx).await?;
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

    #[tokio::test]
    async fn test_luong_cu_bao_loi_khi_sua_phan_da_phat() {
        let khung = |chu: &str| {
            let noi_dung = json!([null, null, null, null, [["rc_gia", [chu]]]]).to_string();
            let dong = json!([["wrb.fr", RPC_TAO_NOI_DUNG, noi_dung, null, null, null, "generic"]])
                .to_string();
            format!("{}\n{dong}\n", dong.len())
        };
        let http_client = reqwest::Client::new();
        for ban_cuoi in ["Giá 12 đồng", "Giá 1"] {
            let than = format!(")]}}'\n\n{}{}", khung("Giá 10"), khung(ban_cuoi));
            let app = Router::new().route(
                "/_/BardChatUi/data/batchexecute",
                post(move || {
                    let than = than.clone();
                    async move { than }
                }),
            );
            let listener = tokio::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0))
                .await
                .expect("mở máy giả");
            let base_url = format!("http://{}", listener.local_addr().expect("địa chỉ"));
            let may = tokio::spawn(async move {
                let _ = axum::serve(listener, app).await;
            });
            let (tx, mut rx) = mpsc::channel(4);
            let ket_qua = generate_stream_cu(
                &http_client,
                &base_url,
                "psid-gia",
                None,
                "phien-gia",
                "Giá bao nhiêu?",
                "model-gia",
                4096_usize,
                Duration::from_secs(5),
                tx,
            )
            .await;
            let loi = ket_qua.expect_err("phải báo lỗi khi sửa chữ đã phát");
            assert_eq!(loi.loai, LoaiLoiGemini::MayChu);
            assert_eq!(loi.thong_diep, "Gemini sửa đoạn chữ đã phát");
            assert_eq!(rx.recv().await.as_deref(), Some("Giá 10"));
            assert_eq!(rx.recv().await, None);

            // Đường còn lại dùng cookie đầy đủ cũng phải báo cùng lỗi,
            // không phát đoạn nối sai và không trả thành công.
            let (tx2, mut rx2) = mpsc::channel(4);
            let mut cookies = BTreeMap::from([(
                "__Secure-1PSID".to_string(),
                "psid-gia".to_string(),
            )]);
            let ket_qua2 = generate_stream_cu_voi_cookies(
                &http_client,
                &base_url,
                &mut cookies,
                "phien-gia",
                "Giá bao nhiêu?",
                "model-gia",
                None,
                4096_usize,
                Duration::from_secs(5),
                false,
                tx2,
            )
            .await;
            may.abort();
            let loi2 = ket_qua2.expect_err("đường cookie phải báo lỗi khi sửa chữ đã phát");
            assert_eq!(loi2.loai, LoaiLoiGemini::MayChu);
            assert_eq!(loi2.thong_diep, "Gemini sửa đoạn chữ đã phát");
            assert_eq!(rx2.recv().await.as_deref(), Some("Giá 10"));
            assert_eq!(rx2.recv().await, None);
        }
    }

    #[tokio::test]
    async fn test_luong_cu_chi_ban_cuoi_chi_phat_ban_cuoi() {
        // Đường không stream giữ nguyên: Gemini sửa chữ vẫn thành
        // công và chỉ phát bản toàn văn cuối, không phát bản trước.
        let khung = |chu: &str| {
            let noi_dung = json!([null, null, null, null, [["rc_gia", [chu]]]]).to_string();
            let dong = json!([["wrb.fr", RPC_TAO_NOI_DUNG, noi_dung, null, null, null, "generic"]])
                .to_string();
            format!("{}\n{dong}\n", dong.len())
        };
        let than = format!(")]}}'\n\n{}{}", khung("Xin chào Lan"), khung("Xin chào Mai!"));
        let app = Router::new().route(
            "/_/BardChatUi/data/batchexecute",
            post(move || {
                let than = than.clone();
                async move { than }
            }),
        );
        let listener = tokio::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0))
            .await
            .expect("mở máy giả");
        let base_url = format!("http://{}", listener.local_addr().expect("địa chỉ"));
        let may = tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });
        let (tx, mut rx) = mpsc::channel(4);
        let mut cookies = BTreeMap::from([(
            "__Secure-1PSID".to_string(),
            "psid-gia".to_string(),
        )]);
        generate_stream_cu_voi_cookies(
            &reqwest::Client::new(),
            &base_url,
            &mut cookies,
            "phien-gia",
            "Chào ai?",
            "model-gia",
            None,
            4096_usize,
            Duration::from_secs(5),
            true,
            tx,
        )
        .await
        .expect("đường chỉ bản cuối phải thành công khi Gemini sửa chữ");
        may.abort();
        assert_eq!(rx.recv().await.as_deref(), Some("Xin chào Mai!"));
        assert_eq!(rx.recv().await, None);
    }

    #[test]
    fn test_loi_gemini_web_va_kiem_ma_http() {
        assert!(LoiGeminiWeb::kiem_ma_http(200_u16, "init").is_ok());
        assert!(LoiGeminiWeb::kiem_ma_http(302_u16, "init").is_ok());

        let loi_401 = LoiGeminiWeb::kiem_ma_http(401_u16, "init").expect_err("phải báo 401");
        assert_eq!(loi_401.ma, 401_u16);
        assert_eq!(loi_401.loai, LoaiLoiGemini::XacThuc);

        let loi_403 = LoiGeminiWeb::kiem_ma_http(403_u16, "chat").expect_err("phải báo 403");
        assert_eq!(loi_403.ma, 403_u16);
        assert_eq!(loi_403.loai, LoaiLoiGemini::BiChanTruyCap);
        assert_eq!(loi_403.code, "gemini_forbidden");
        let api_403: LoiApi = loi_403.into();
        assert_eq!(api_403.ma, 403_u16);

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
                "/app",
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

    #[test]
    fn test_retry_after_va_trang_thai_tai_khoan_va_loi_rpc() {
        let mut hdrs = HeaderMap::new();
        hdrs.insert("retry-after", "120".parse().expect("ra"));
        assert_eq!(LoiGeminiWeb::trich_retry_after_giay(&hdrs), Some(120_u64));
        hdrs.insert("retry-after", "99999".parse().expect("ra"));
        assert_eq!(LoiGeminiWeb::trich_retry_after_giay(&hdrs), Some(3600_u64));
        hdrs.insert("retry-after", "0".parse().expect("ra"));
        assert_eq!(LoiGeminiWeb::trich_retry_after_giay(&hdrs), None);

        hdrs.insert("retry-after", "45".parse().expect("ra"));
        let err_429 = LoiGeminiWeb::kiem_ma_http_voi_headers(429_u16, &hdrs, "chat")
            .expect_err("phải trả 429");
        assert_eq!(err_429.thu_lai_sau_giay, Some(45_u64));
        let api_429: LoiApi = err_429.into();
        assert!(
            api_429
                .tieu_de
                .iter()
                .any(|(k, v)| k == "Retry-After" && v == "45")
        );

        assert_eq!(TrangThaiTaiKhoan::tu_ma_so(None), TrangThaiTaiKhoan::SanSang);
        assert!(TrangThaiTaiKhoan::tu_ma_so(Some(1000_i64)).la_san_sang());
        assert_eq!(
            TrangThaiTaiKhoan::tu_ma_so(Some(1016_i64)),
            TrangThaiTaiKhoan::ChuaXacThuc
        );
        assert_eq!(
            TrangThaiTaiKhoan::tu_ma_so(Some(1060_i64)),
            TrangThaiTaiKhoan::KhuVucBiChan
        );
        assert_eq!(
            TrangThaiTaiKhoan::tu_ma_so(Some(9999_i64)),
            TrangThaiTaiKhoan::BiTuChoi
        );
        assert!(!TrangThaiTaiKhoan::BiTuChoi.mo_ta().is_empty());

        let khung_ok = json!(["wrb.fr", "hNvQH", "[]"]);
        assert!(kiem_khung_wrb_loi_rpc(&khung_ok).is_ok());

        let khung_7 = json!(["wrb.fr", "hNvQH", null, null, null, [7]]);
        let loi_7 = kiem_khung_wrb_loi_rpc(&khung_7).expect_err("mã 7 phải báo xác thực");
        assert_eq!(loi_7.loai, LoaiLoiGemini::XacThuc);

        let khung_1037 = json!(["wrb.fr", "hNvQH", null, null, null, [1037]]);
        let loi_1037 = kiem_khung_wrb_loi_rpc(&khung_1037).expect_err("mã 1037 phải báo hạn mức");
        assert_eq!(loi_1037.loai, LoaiLoiGemini::HanMuc);

        let khung_1037_long =
            json!(["wrb.fr", "hNvQH", null, null, null, [8, null, [[null, [1037]]]]]);
        let loi_1037_long = kiem_khung_wrb_loi_rpc(&khung_1037_long)
            .expect_err("mã 1037 tại [5,2,0,1,0] phải báo hạn mức");
        assert_eq!(loi_1037_long.loai, LoaiLoiGemini::HanMuc);

        let khung_1060 = json!(["wrb.fr", "hNvQH", null, null, null, [1060]]);
        let loi_1060 =
            kiem_khung_wrb_loi_rpc(&khung_1060).expect_err("mã 1060 phải báo chặn IP/khu vực");
        assert_eq!(loi_1060.loai, LoaiLoiGemini::BiChanTruyCap);

        let khung_1060_long =
            json!(["wrb.fr", "hNvQH", null, null, null, [8, null, [[null, [1060]]]]]);
        let loi_1060_long = kiem_khung_wrb_loi_rpc(&khung_1060_long)
            .expect_err("mã 1060 tại [5,2,0,1,0] phải báo chặn IP/khu vực");
        assert_eq!(loi_1060_long.loai, LoaiLoiGemini::BiChanTruyCap);

        let khung_la = json!(["wrb.fr", "hNvQH", null, null, null, [8, null, [[null, [9999, null, "noi-dung-raw"]]]]]);
        let loi_la = kiem_khung_wrb_loi_rpc(&khung_la).expect_err("mã lỗi lạ phải báo lỗi máy chủ");
        assert_eq!(loi_la.loai, LoaiLoiGemini::MayChu);
        assert!(loi_la.thong_diep.contains("9999"));
        assert!(!loi_la.thong_diep.contains("noi-dung-raw"));

        let khung_obj_la = json!(["wrb.fr", "hNvQH", null, null, null, {"error": "raw"}]);
        let loi_obj_la =
            kiem_khung_wrb_loi_rpc(&khung_obj_la).expect_err("đối tượng lỗi non-empty phải báo lỗi");
        assert_eq!(loi_obj_la.loai, LoaiLoiGemini::MayChu);
        assert!(!loi_obj_la.thong_diep.contains("raw"));

        let khung_rong = json!(["wrb.fr", "hNvQH", "[]", null, null, []]);
        assert!(kiem_khung_wrb_loi_rpc(&khung_rong).is_ok());
    }

    #[test]
    fn test_cookie_pham_vi_host_va_kiem_tra_day_du() {
        assert_eq!(mien_mac_dinh_cookie("__Host-GAPS"), "accounts.google.com");
        assert_eq!(mien_mac_dinh_cookie("OSID"), "gemini.google.com");
        assert_eq!(mien_mac_dinh_cookie("__Secure-OSID"), "gemini.google.com");
        assert_eq!(mien_mac_dinh_cookie("COMPASS"), ".gemini.google.com");
        assert_eq!(mien_mac_dinh_cookie("__Secure-1PSID"), ".google.com");

        assert!(cookie_khop_host("__Host-GAPS", "accounts.google.com"));
        assert!(!cookie_khop_host("__Host-GAPS", "gemini.google.com"));
        assert!(cookie_khop_host("OSID", "gemini.google.com"));
        assert!(!cookie_khop_host("OSID", "accounts.google.com"));
        assert!(cookie_khop_host("COMPASS", "sub.gemini.google.com"));
        assert!(cookie_khop_host("OSID", "127.0.0.1"));
        assert!(cookie_khop_host("OSID", "[::1]"));
        assert!(cookie_khop_host("__Host-GAPS", "localhost"));
        assert!(!cookie_khop_host("OSID", "169.254.169.254"));
        assert!(!cookie_khop_host("OSID", ""));

        let mut cookies = BTreeMap::new();
        cookies.insert("__Secure-1PSID".to_string(), "p1".to_string());
        cookies.insert("__Secure-1PSIDTS".to_string(), "t1".to_string());
        assert!(chi_co_psid_va_psidts(&cookies));
        assert!(!kiem_tra_cookie_day_du(&cookies).expect("ok"));

        cookies.insert("__Host-GAPS".to_string(), "g1".to_string());
        cookies.insert("OSID".to_string(), "o1".to_string());
        assert!(!chi_co_psid_va_psidts(&cookies));
        assert!(kiem_tra_cookie_day_du(&cookies).expect("ok"));

        let hdr_gemini = tao_header_cookie_cho_url(&cookies, "https://gemini.google.com/app");
        assert!(hdr_gemini.contains("OSID=o1"));
        assert!(hdr_gemini.contains("__Secure-1PSID=p1"));
        assert!(!hdr_gemini.contains("__Host-GAPS=g1"));

        let hdr_acc = tao_header_cookie_cho_url(&cookies, "https://accounts.google.com/RotateCookies");
        assert!(hdr_acc.contains("__Host-GAPS=g1"));
        assert!(!hdr_acc.contains("OSID=o1"));

        let hdr_local = tao_header_cookie_cho_url(&cookies, "http://127.0.0.1:8080/app");
        assert!(hdr_local.contains("__Host-GAPS=g1"));
        assert!(hdr_local.contains("OSID=o1"));

        assert_eq!(tao_header_cookie_cho_url(&cookies, "not-a-url"), "");

        let thieu_psid = BTreeMap::new();
        assert_eq!(
            kiem_tra_cookie_day_du(&thieu_psid)
                .expect_err("thiếu psid")
                .loai,
            LoaiLoiGemini::XacThuc
        );
    }

    #[test]
    fn test_phan_tich_xoay_cookie_va_debug_masking() {
        let mut s23_arr = vec![Value::Null; 6_usize];
        s23_arr[0_usize] = json!([
            null,
            null,
            null,
            "https://accounts.google.com/RotateCookiesPage"
        ]);
        s23_arr[1_usize] = json!(1);
        s23_arr[5_usize] = json!(252);
        let mut cfg0 = vec![Value::Null; 24_usize];
        cfg0[0_usize] = json!([null, null, null, null, null, 658]);
        cfg0[23_usize] = Value::Array(s23_arr);
        let html = format!(
            "<script>var gbar_ = {{ CONFIG: {} }};</script>",
            Value::Array(vec![Value::Array(cfg0)])
        );
        let cfg = phan_tich_cau_hinh_xoay_tu_html(&html).expect("phải trích được cấu hình xoay");
        assert_eq!(cfg.page_url, "https://accounts.google.com/RotateCookiesPage");
        assert_eq!(cfg.og_pid, 658_i64);
        assert_eq!(cfg.rot, 1_i64);
        assert_eq!(cfg.exp_id, 252_i64);

        let page_html = r##"<script>reinit('sai', 1, 2, 3, 4); init('tok_bi_mat_123', 658, 0, 0, 30);</script>"##;
        let (tok, pid, iv) =
            phan_tich_khoi_tao_trang_xoay(page_html).expect("phải trích được init(...)");
        assert_eq!(tok, "tok_bi_mat_123");
        assert_eq!(pid, 658_i64);
        assert_eq!(iv, 60_u64);

        let mut s23_evil = vec![Value::Null; 6_usize];
        s23_evil[0_usize] = json!([null, null, null, "https://evil.example/RotateCookiesPage"]);
        s23_evil[1_usize] = json!(1);
        s23_evil[5_usize] = json!(252);
        let mut cfg0_evil = vec![Value::Null; 24_usize];
        cfg0_evil[0_usize] = json!([null, null, null, null, null, 658]);
        cfg0_evil[23_usize] = Value::Array(s23_evil);
        let html_evil = format!(
            "<script>var gbar_ = {{ CONFIG: {} }};</script>",
            Value::Array(vec![Value::Array(cfg0_evil)])
        );
        assert!(phan_tich_cau_hinh_xoay_tu_html(&html_evil).is_none());

        let nc = NguCanhXoayCookie {
            page_url_day_du: "https://accounts.google.com/RotateCookiesPage?og_pid=658".to_string(),
            og_pid: 658_i64,
            token: "bi_mat".to_string(),
            khoang_giay: 600_u64,
        };
        assert!(!format!("{nc:?}").contains("bi_mat"));

        let kq_dbg = KetQuaXoayCookie {
            psidts_moi: Some("ts_bi_mat".to_string()),
            khoang_xoay_giay: Some(900_u64),
            ma_http: 200_u16,
            khoa_thay_doi: vec!["__Secure-1PSIDTS".to_string()],
        };
        assert!(!format!("{kq_dbg:?}").contains("ts_bi_mat"));

        assert_eq!(
            phan_tich_khoang_xoay_cookie(")]}'\n[[\"identity.hfcr\", 30]]"),
            Some(60_u64)
        );
        assert_eq!(
            phan_tich_khoang_xoay_cookie("[\"identity.hfcr\", 900]"),
            Some(900_u64)
        );
        assert_eq!(
            phan_tich_khoang_xoay_cookie("[[\"identity.hfcr\", true]]"),
            None
        );
        assert_eq!(
            phan_tich_khoang_xoay_cookie(")]}'\n25\n[[\"identity.hfcr\", 480]]\n"),
            Some(480_u64)
        );
    }

    #[tokio::test]
    async fn test_xoay_1psidts_mock_200_429_va_401() {
        let app = Router::new()
            .route(
                "/RotateCookiesPage",
                get(|| async {
                    Response::builder()
                        .status(StatusCode::OK)
                        .body(Body::from("<script>init('tok_mock', 658, 0, 0, 600);</script>"))
                        .expect("resp")
                }),
            )
            .route(
                "/RotateCookies",
                post(|req: axum::http::Request<Body>| async move {
                    let mode = req
                        .headers()
                        .get(COOKIE)
                        .and_then(|v| v.to_str().ok())
                        .unwrap_or("");
                    if mode.contains("mode=429_hfcr") {
                        return Response::builder()
                            .status(StatusCode::TOO_MANY_REQUESTS)
                            .header(SET_COOKIE, "__Secure-1PSIDTS=ts_429_moi; Path=/")
                            .body(Body::from(")]}'\n[[\"identity.hfcr\", 720]]"))
                            .expect("resp");
                    }
                    if mode.contains("mode=429_rong") {
                        return Response::builder()
                            .status(StatusCode::TOO_MANY_REQUESTS)
                            .body(Body::from("rate limited"))
                            .expect("resp");
                    }
                    if mode.contains("mode=401") {
                        return Response::builder()
                            .status(StatusCode::UNAUTHORIZED)
                            .body(Body::from(")]}'\n[[\"identity.hfcr\", 900]]"))
                            .expect("resp");
                    }
                    Response::builder()
                        .status(StatusCode::OK)
                        .header(SET_COOKIE, "__Secure-1PSIDTS=ts_200_moi; Path=/")
                        .body(Body::from(")]}'\n[[\"identity.hfcr\", 600]]"))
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

        let client = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .expect("client");

        let cau_hinh = CauHinhXoayCookie {
            page_url: format!("http://{addr}/RotateCookiesPage"),
            og_pid: 658_i64,
            rot: 1_i64,
            exp_id: 252_i64,
        };
        let mut cookies = BTreeMap::new();
        cookies.insert("__Secure-1PSID".to_string(), "p1".to_string());
        cookies.insert("mode".to_string(), "429_hfcr".to_string());

        let nc = lay_ngu_canh_xoay_cookie(
            &client,
            &cau_hinh,
            &mut cookies,
            &format!("http://{addr}"),
            Duration::from_secs(5_u64),
        )
        .await
        .expect("lay_ngu_canh_xoay_cookie");
        assert_eq!(nc.token, "tok_mock");

        let kq_429 = xoay_1psidts(&client, &nc, &mut cookies, Duration::from_secs(5_u64))
            .await
            .expect("429 có hfcr phải trả Ok");
        assert_eq!(kq_429.ma_http, 429_u16);
        assert_eq!(kq_429.khoang_xoay_giay, Some(720_u64));
        assert_eq!(kq_429.psidts_moi.as_deref(), Some("ts_429_moi"));
        assert_eq!(tinh_khoang_xoay_tiep(Ok(&kq_429), 600_u64), 720_u64);

        cookies.insert("mode".to_string(), "429_rong".to_string());
        let loi_429 = xoay_1psidts(&client, &nc, &mut cookies, Duration::from_secs(5_u64))
            .await
            .expect_err("429 không hfcr phải trả Err");
        assert_eq!(loi_429.loai, LoaiLoiGemini::HanMuc);
        assert_eq!(tinh_khoang_xoay_tiep(Err(&loi_429), 600_u64), 1200_u64);

        cookies.insert("mode".to_string(), "401".to_string());
        let loi_401 = xoay_1psidts(&client, &nc, &mut cookies, Duration::from_secs(5_u64))
            .await
            .expect_err("401 phải trả XacThuc");
        assert_eq!(loi_401.loai, LoaiLoiGemini::XacThuc);

        server.abort();
    }

    #[test]
    fn test_hop_nhat_va_dong_bo_tep_cookie_json() {
        let mut tren_dia = BTreeMap::new();
        tren_dia.insert("__Secure-1PSID".to_string(), "psid_1".to_string());
        tren_dia.insert("__Secure-1PSIDTS".to_string(), "ts_dia_moi".to_string());

        let mut ban_chup_cu = BTreeMap::new();
        ban_chup_cu.insert("__Secure-1PSID".to_string(), "psid_1".to_string());
        ban_chup_cu.insert("__Secure-1PSIDTS".to_string(), "ts_cu".to_string());

        let mut hien_tai = ban_chup_cu.clone();
        hien_tai.insert("NID".to_string(), "nid_moi".to_string());

        let merged = hop_nhat_cookie_khong_ghi_de_cu(&tren_dia, &hien_tai, Some(&ban_chup_cu));
        assert_eq!(
            merged.get("__Secure-1PSIDTS").map(String::as_str),
            Some("ts_dia_moi")
        );
        assert_eq!(merged.get("NID").map(String::as_str), Some("nid_moi"));

        let thu_muc = std::env::temp_dir().join(format!(
            "w2a-cookie-sync-test-{}-{}",
            std::process::id(),
            super::super::converter::tao_zx()
        ));
        fs::create_dir_all(&thu_muc).expect("mkdir");
        let tep = thu_muc.join("cookies.json");

        let khong_doi = dong_bo_tep_cookie_json(&tep, &ban_chup_cu, &ban_chup_cu).expect("no-op");
        assert!(khong_doi.is_empty());
        assert!(!tep.exists());

        let da_doi = dong_bo_tep_cookie_json(&tep, &ban_chup_cu, &hien_tai).expect("ghi mới");
        assert_eq!(da_doi, vec!["NID".to_string()]);
        assert!(tep.exists());

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(&tep).expect("meta").permissions().mode() & 0o777;
            assert_eq!(mode, 0o600);
        }

        // Giả lập tiến trình khác ghi giá trị mới hơn lên đĩa trước khi ta đồng bộ lại.
        fs::write(
            &tep,
            serde_json::to_vec(&json!({ "cookies": tren_dia })).expect("json dia"),
        )
        .expect("ghi dia");
        let da_doi_lan_2 = dong_bo_tep_cookie_json(&tep, &ban_chup_cu, &hien_tai).expect("merge");
        assert_eq!(da_doi_lan_2, vec!["NID".to_string()]);
        let doc_lai = doc_cookies_tu_json_tren_dia(&fs::read(&tep).expect("doc lai"))
            .expect("parse lai");
        assert_eq!(
            doc_lai.get("__Secure-1PSIDTS").map(String::as_str),
            Some("ts_dia_moi")
        );
        assert_eq!(doc_lai.get("NID").map(String::as_str), Some("nid_moi"));

        let khong_doi_lan_3 =
            dong_bo_tep_cookie_json(&tep, &ban_chup_cu, &hien_tai).expect("no-op sau merge");
        assert!(khong_doi_lan_3.is_empty());

        let _ = fs::remove_dir_all(&thu_muc);
    }
}
