//! Đăng nhập web tự động qua dịch vụ phụ `may-dang-nhap` cho Gemini (Google), Grok, Claude, ChatGPT, Muse.
//!
//! Rust KHÔNG chứa logic trình duyệt: nó gọi dịch vụ `may-dang-nhap` (Bearer, khoá khai ở trang Module)
//! theo luồng chung `onboard → onboard-status → onboard-2fa-code → kết quả`. Phần khác nhau giữa các trang
//! nằm trọn trong bảng dữ liệu [`BANG_DUONG`] (đường, tiền tố hồ sơ, kiểu kết quả), không nằm trong mã luồng.
//!
//! Hợp đồng phản hồi giữ nguyên bản Python (`app/tuyen.py`): `{thanh_cong, can_nguoi, cho_2fa, huong_dan, ma_loi}`.
//! Bí mật tài khoản chỉ đi tới đúng dịch vụ đã cấu hình; không vào log, không vào phản hồi.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use reqwest::header::AUTHORIZATION;
use serde_json::{Map, Value, json};
use zeroize::Zeroizing;

use crate::AppState;
use crate::codex::claims;
use crate::gemini_web::khoi_phuc::{
    CauHinhMayDangNhap, doc_cau_hinh_may_dang_nhap, doc_json_co_tran, doc_state_tu_json,
    lam_sach_ma_loi_ngan, phan_loai_ma_http_dv, tao_client_dich_vu, trich_cookies_tu_json,
};
use crate::gemini_web::client::{chi_co_psid_va_psidts, hop_nhat_cookie_khong_ghi_de_cu};
use crate::kho;
use crate::module_rust::doc_ma::chuan_gmail;
use crate::thoi_gian::unix_now_secs;

use super::hang_loat::{dat_can_nguoi_khoi_phuc, xoa_can_nguoi_theo_khoa};
use super::tuyen_luu::nha_lien_ket;
use super::kho_tk::{
    BangPhanLoaiAi, REL_KET_QUA_DANG_NHAP, cach_dang_nhap_cua, lay_tai_khoan_dnh_id, str_cua,
    doc_kho_tai_khoan, tim_theo_id,
};

/// Module thực thi đăng nhập: giao diện gửi `module_id` này khi bấm «đăng nhập tự động».
pub(crate) const MODULE_THUC_THI: &str = "may-dang-nhap";

const TRAN_PHAN_HOI: usize = 1024_usize * 1024_usize;
const TRAN_COOKIE_BYTE: usize = 16_384_usize;
const TRAN_DU_LIEU_PHIEN_BYTE: usize = 64_usize * 1024_usize;
const TOI_DA_COOKIE_GEMINI: usize = 32_usize;
/// Dịch vụ luôn tự kết thúc lượt của nó; trần này chỉ để không treo mãi. Đo 27/12/2026: OpenAI hay cần hơn 150 giây, hết hạn
/// sớm hơn dịch vụ thì kết quả cuối (kể cả «bị khoá») không bao giờ vào sổ.
const HAN_CHO_GIAY: u64 = 600_u64;
const NHIP_DAU_MS: u64 = 2_000_u64;
const NHIP_TOI_DA_MS: u64 = 10_000_u64;
const CUA_SO_THU_GIAY: u64 = 3_600_u64;
const TRAN_THU_MOI_GIO: usize = 3_usize;
const TOI_DA_LOI_LIEN_TIEP: u8 = 5_u8;

// ── Bảng đích theo trang ─────────────────────────────────────────────────────

#[derive(Clone, Copy, PartialEq, Eq)]
enum KieuKetQua {
    /// Cookie Google đầy đủ của Gemini web → `bi_mat/gemini-web.json`.
    CookieGoogle,
    /// Phiên web (Grok, Claude) → `bi_mat/<module>.json`, khoá `phien_dang_nhap_tu_dong`. Kèm tên trường mà dịch vụ
    /// đăng nhập trả phiên trong đó; thiếu hoặc rỗng là chưa có phiên.
    PhienWeb(&'static str),
    /// Token truy cập (ChatGPT) có kiểm hạn `exp` → như trên.
    TokenJwt,
}

struct Duong {
    /// Module sở hữu tài khoản.
    module_chu: &'static str,
    /// «Đăng nhập bằng» hiệu lực: `""` = mọi cách, `google` hoặc `truc_tiep`.
    cach: &'static str,
    /// Tiền tố tên hồ sơ ở dịch vụ: `<tien_to>-<slug email>`.
    tien_to: &'static str,
    bat_dau: &'static str,
    trang_thai: &'static str,
    ma_2fa: &'static str,
    ket_qua: &'static str,
    kieu: KieuKetQua,
    /// Gửi email+mật khẩu+TOTP trong thân onboard (đường email thẳng của Claude chỉ gửi email).
    gui_bi_mat: bool,
    /// Trường thêm vào thân onboard (cách đăng nhập của Grok).
    them_than: &'static [(&'static str, &'static str)],
    /// Trang nhận mã gửi về email thay cho mật khẩu (Claude thẳng, Muse): tài khoản không cần lưu mật khẩu.
    ma_gui_ve_email: bool,
    /// Tên miền gửi thư mã xác minh của nhà cung cấp. Có module đọc được hộp thư của tài khoản thì mã được điền tự động.
    mien_gui_ma: &'static [&'static str],
    /// Đăng nhập qua Google: chỉ một lượt Google tại một thời điểm trên toàn hệ thống.
    qua_google: bool,
    /// Đăng nhập xong, dịch vụ mở luôn trang cấp quyền để nối tài khoản với nhà cung cấp AI cùng nhóm.
    noi_ai: bool,
    /// Chỉ cần nối nhà cung cấp AI, không cần phiên web: có nhà cung cấp cùng nhóm thì dịch vụ mở thẳng trang cấp quyền của họ.
    chi_noi_ai: bool,
}

impl Duong {
    /// Đăng nhập nhờ một tài khoản Google đã lưu, khác với chính tài khoản Google.
    fn nho_google(&self) -> bool {
        self.qua_google && self.tien_to != HO_SO_GOOGLE
    }

    /// Đăng nhập và nối là hai việc riêng (ChatGPT và Codex, Claude Web và Claude CLI): chỉ nối khi người dùng bấm hay tích chọn, vì
    /// trang cho phép có thể hỏi người thật; nối hỏng thì vẫn là đăng nhập xong.
    fn noi_tu_chon(&self) -> bool {
        matches!(self.module_chu, "chatgpt-web" | "claude-web")
    }
}

const HO_SO_GOOGLE: &str = "google";
/// Mã máy đăng nhập báo khi mật khẩu hoặc khoá 2FA đã lưu bị nhà cung cấp từ chối.
pub(super) const MA_SAI_THONG_TIN: [&str; 2] = ["sai_mat_khau", "sai_khoa_2fa"];
/// Hồ sơ trình duyệt mà chính người dùng đã đăng nhập một lần ([`super::dang_nhap_tay`]).
pub(super) const HO_SO_TAY: &str = "grok-tay";
const BANG_DUONG: &[Duong] = &[
    Duong {
        module_chu: "gemini-web",
        cach: "",
        tien_to: HO_SO_GOOGLE,
        bat_dau: "/v1/gemini-web/onboard",
        trang_thai: "/v1/gemini-web/{ho_so}/onboard-status",
        ma_2fa: "/v1/gemini-web/{ho_so}/onboard-2fa-code",
        ket_qua: "/v1/gemini-web/{ho_so}/cookies",
        kieu: KieuKetQua::CookieGoogle,
        gui_bi_mat: true,
        them_than: &[],
        ma_gui_ve_email: false,
        mien_gui_ma: &[],
        qua_google: true,
        noi_ai: true,
        chi_noi_ai: false,
    },
    Duong {
        module_chu: "chatgpt-web",
        cach: "truc_tiep",
        tien_to: "openai",
        bat_dau: "/v1/openai-native/onboard",
        trang_thai: "/v1/openai-native/{ho_so}/onboard-status",
        ma_2fa: "/v1/openai-native/{ho_so}/onboard-2fa-code",
        ket_qua: "/v1/openai-native/{ho_so}/token",
        kieu: KieuKetQua::TokenJwt,
        gui_bi_mat: true,
        them_than: &[],
        ma_gui_ve_email: false,
        mien_gui_ma: &["openai.com"],
        qua_google: false,
        noi_ai: true,
        chi_noi_ai: false,
    },
    Duong {
        module_chu: "chatgpt-web",
        cach: "google",
        tien_to: "chatgpt",
        bat_dau: "/v1/chatgpt/onboard",
        trang_thai: "/v1/chatgpt/{ho_so}/onboard-status",
        ma_2fa: "/v1/chatgpt/{ho_so}/onboard-2fa-code",
        ket_qua: "/v1/chatgpt/{ho_so}/token",
        kieu: KieuKetQua::TokenJwt,
        gui_bi_mat: true,
        them_than: &[("reuse_session", "true")],
        ma_gui_ve_email: false,
        mien_gui_ma: &["openai.com"],
        qua_google: true,
        noi_ai: true,
        chi_noi_ai: false,
    },
    Duong {
        module_chu: "claude-web",
        cach: "google",
        tien_to: "claude",
        bat_dau: "/v1/claude-web/onboard",
        trang_thai: "/v1/claude-web/{ho_so}/onboard-status",
        ma_2fa: "/v1/claude-web/{ho_so}/onboard-2fa-code",
        ket_qua: "/v1/claude-web/{ho_so}/session",
        kieu: KieuKetQua::PhienWeb("session_key"),
        gui_bi_mat: true,
        them_than: &[],
        ma_gui_ve_email: false,
        mien_gui_ma: &[],
        qua_google: true,
        noi_ai: true,
        chi_noi_ai: false,
    },
    Duong {
        module_chu: "claude-web",
        cach: "truc_tiep",
        tien_to: "claude",
        bat_dau: "/v1/claude-web/onboard-email",
        trang_thai: "/v1/claude-web/{ho_so}/onboard-status",
        ma_2fa: "/v1/claude-web/{ho_so}/onboard-2fa-code",
        ket_qua: "/v1/claude-web/{ho_so}/session",
        kieu: KieuKetQua::PhienWeb("session_key"),
        gui_bi_mat: false,
        them_than: &[],
        ma_gui_ve_email: true,
        mien_gui_ma: &["anthropic.com", "claude.com", "claude.ai"],
        qua_google: false,
        noi_ai: true,
        chi_noi_ai: false,
    },
    Duong {
        module_chu: "grok-web",
        cach: "google",
        tien_to: "grok",
        bat_dau: "/v1/grok-web/onboard",
        trang_thai: "/v1/grok-web/{ho_so}/onboard-status",
        ma_2fa: "/v1/grok-web/{ho_so}/onboard-2fa-code",
        ket_qua: "/v1/grok-web/{ho_so}/session",
        kieu: KieuKetQua::PhienWeb("cookies"),
        gui_bi_mat: true,
        them_than: &[("method", "google")],
        ma_gui_ve_email: false,
        mien_gui_ma: &[],
        qua_google: true,
        noi_ai: true,
        chi_noi_ai: true,
    },
    Duong {
        module_chu: "grok-web",
        cach: "truc_tiep",
        tien_to: "grok",
        bat_dau: "/v1/grok-web/onboard",
        trang_thai: "/v1/grok-web/{ho_so}/onboard-status",
        ma_2fa: "/v1/grok-web/{ho_so}/onboard-2fa-code",
        ket_qua: "/v1/grok-web/{ho_so}/session",
        kieu: KieuKetQua::PhienWeb("cookies"),
        gui_bi_mat: true,
        them_than: &[("method", "email")],
        ma_gui_ve_email: false,
        mien_gui_ma: &["x.ai"],
        qua_google: false,
        noi_ai: true,
        chi_noi_ai: true,
    },
    Duong {
        module_chu: "muse2api",
        cach: "truc_tiep",
        tien_to: "muse",
        bat_dau: "/v1/muse-web/onboard",
        trang_thai: "/v1/muse-web/{ho_so}/onboard-status",
        ma_2fa: "/v1/muse-web/{ho_so}/onboard-2fa-code",
        ket_qua: "/v1/muse-web/{ho_so}/session",
        kieu: KieuKetQua::PhienWeb("cookies"),
        gui_bi_mat: true,
        them_than: &[],
        ma_gui_ve_email: true,
        // Không có muse.ai: ai dùng Muse cũng được cấp một địa chỉ @muse.ai để gửi thư.
        mien_gui_ma: &["meta.com", "facebookmail.com"],
        qua_google: false,
        noi_ai: false,
        chi_noi_ai: false,
    },
    Duong {
        module_chu: "meta-ai",
        cach: "truc_tiep",
        // Cùng tài khoản Meta với Muse nên dùng chung hồ sơ trình duyệt.
        tien_to: "muse",
        bat_dau: "/v1/meta-ai/onboard",
        trang_thai: "/v1/meta-ai/{ho_so}/onboard-status",
        ma_2fa: "/v1/meta-ai/{ho_so}/onboard-2fa-code",
        ket_qua: "/v1/meta-ai/{ho_so}/session",
        kieu: KieuKetQua::PhienWeb("cookies"),
        gui_bi_mat: true,
        them_than: &[],
        ma_gui_ve_email: true,
        mien_gui_ma: &["meta.com", "facebookmail.com"],
        qua_google: false,
        noi_ai: false,
        chi_noi_ai: false,
    },
];

/// Cách đăng nhập mặc định theo module sở hữu khi tài khoản chưa khai «đăng nhập bằng».
/// ChatGPT và Grok đi đường thẳng (email + mật khẩu); Gemini và Claude đi qua Google.
fn cach_mac_dinh(module_chu: &str) -> &'static str {
    match module_chu {
        "chatgpt-web" | "grok-web" | "muse2api" | "meta-ai" => "truc_tiep",
        _ => "google",
    }
}

/// Module sở hữu tài khoản có dòng trong bảng đường, tức là đăng nhập tự động được bằng email + mật khẩu.
/// Giao diện dựa vào đây để hiện cách thêm «Đăng nhập» (suy từ CẤU TRÚC bảng, không từ tên trang).
pub(crate) fn module_dang_nhap_tu_dong_duoc(module_id: &str) -> bool {
    BANG_DUONG.iter().any(|d| d.module_chu == module_id)
}

/// Đăng nhập tài khoản này có thể nối luôn nếu người dùng tích chọn.
pub(crate) fn noi_kem_duoc(bang: &BangPhanLoaiAi, ban_ghi: &Map<String, Value>) -> bool {
    chon_duong(bang, ban_ghi).is_some_and(Duong::noi_tu_chon)
}

/// Module có cách đăng nhập bằng email mà không cần mật khẩu, vì trang gửi mã về email.
pub(crate) fn module_khong_can_mat_khau(module_id: &str) -> bool {
    BANG_DUONG.iter().any(|d| d.module_chu == module_id && d.ma_gui_ve_email)
}

/// Có dùng đường `may-dang-nhap` cho yêu cầu này không: giao diện gửi module thực thi `may-dang-nhap`, hoặc module do
/// người dùng chọn chính là module sở hữu tài khoản — miễn module sở hữu có dòng trong bảng. Theo cấu trúc, không so tên trang.
pub(crate) fn dung_duong_moi(state: &AppState, module_id: &str, ban_ghi: &Map<String, Value>) -> bool {
    if module_id == MODULE_THUC_THI {
        return true;
    }
    let chu = str_cua(ban_ghi, "module_id").trim();
    if chu.is_empty() || chu != module_id {
        return false;
    }
    let bang = BangPhanLoaiAi::tai(&state.cau_hinh.data_dir);
    chon_duong(&bang, ban_ghi).is_some()
}

/// Module này đăng nhập được nhờ một tài khoản Google đã lưu.
pub(crate) fn module_nho_google_duoc(module_id: &str) -> bool {
    BANG_DUONG.iter().any(|d| d.module_chu == module_id && d.nho_google())
}

/// Tài khoản lưu ở module này chính là tài khoản Google mà các dịch vụ khác đăng nhập nhờ được.
pub(crate) fn module_giu_tai_khoan_google(module_id: &str) -> bool {
    BANG_DUONG.iter().any(|d| d.module_chu == module_id && d.tien_to == HO_SO_GOOGLE)
}

/// Tài khoản chọn cách «tái dùng hồ sơ đã đăng nhập» thay vì email và mật khẩu riêng.
fn nho_ho_so(bang: &BangPhanLoaiAi, ban_ghi: &Map<String, Value>) -> bool {
    let ho_so = &bang.cach_dang_nhap.ho_so;
    !ho_so.is_empty() && cach_dang_nhap_cua(bang, ban_ghi) == ho_so
}

/// Chọn dòng bảng cho tài khoản: theo module sở hữu và cách đăng nhập hiệu lực. Không đoán theo chuỗi email.
fn chon_duong(bang: &BangPhanLoaiAi, ban_ghi: &Map<String, Value>) -> Option<&'static Duong> {
    let chu = str_cua(ban_ghi, "module_id").trim();
    let khai = str_cua(ban_ghi, "dang_nhap_bang").trim().to_ascii_lowercase();
    let cach = if khai == "truc_tiep" || khai == "google" {
        khai
    } else if nho_ho_so(bang, ban_ghi) {
        "google".to_owned()
    } else if cach_dang_nhap_cua(bang, ban_ghi) == bang.cach_dang_nhap.email
        && !bang.cach_dang_nhap.email.is_empty()
        && BANG_DUONG
            .iter()
            .any(|d| d.module_chu == chu && d.cach == "truc_tiep")
    {
        "truc_tiep".to_owned()
    } else {
        cach_mac_dinh(chu).to_owned()
    };
    BANG_DUONG
        .iter()
        .find(|d| d.module_chu == chu && (d.cach.is_empty() || d.cach == cach))
}

// ── Kết quả theo hợp đồng giao diện ──────────────────────────────────────────

#[derive(Debug, Clone, Default)]
pub(crate) struct KetQuaDn {
    pub(crate) thanh_cong: bool,
    pub(crate) can_nguoi: bool,
    pub(crate) cho_2fa: bool,
    pub(crate) huong_dan: String,
    pub(crate) ma_loi: String,
    /// Kết quả từ nhà cung cấp cần người xử lý: đặt chốt để không bắn thêm lượt tự động (khác lỗi cấu hình của ta).
    pub(crate) chot: bool,
    /// Chưa gửi gì tới nhà cung cấp (hết lượt thử, dịch vụ của ta hỏng): không nói lên điều gì về tài khoản.
    pub(crate) chua_thu: bool,
}

impl KetQuaDn {
    fn thanh_cong() -> Self {
        Self {
            thanh_cong: true,
            ..Self::default()
        }
    }

    /// Mã riêng: chính tài khoản được đăng nhập không bị dừng nên không được báo là «tam_dung».
    fn google_tam_dung() -> Self {
        Self {
            ma_loi: "google_tam_dung".to_owned(),
            huong_dan: "Tài khoản Google dùng để đăng nhập đang tạm dừng — bật lại nó trước.".to_owned(),
            chua_thu: true,
            ..Self::default()
        }
    }

    fn tam_dung() -> Self {
        Self {
            ma_loi: "tam_dung".to_owned(),
            huong_dan: "Đã tạm dừng tài khoản nên huỷ lượt đăng nhập.".to_owned(),
            chua_thu: true,
            ..Self::default()
        }
    }

    fn loi(ma: &str) -> Self {
        Self {
            ma_loi: ma.to_owned(),
            ..Self::default()
        }
    }

    fn can_nguoi(ma: &str, huong_dan: &str) -> Self {
        Self {
            can_nguoi: true,
            ma_loi: ma.to_owned(),
            huong_dan: huong_dan.to_owned(),
            ..Self::default()
        }
    }

    fn chot(mut self) -> Self {
        self.chot = true;
        self
    }

    pub(crate) fn json(&self) -> Value {
        json!({
            "thanh_cong": self.thanh_cong,
            "can_nguoi": self.can_nguoi,
            "cho_2fa": self.cho_2fa,
            "huong_dan": self.huong_dan,
            "ma_loi": self.ma_loi,
        })
    }
}

const HUONG_DAN_CHUNG: &str = "Cần người xử lý bước xác minh — mở tài khoản trên điện thoại hoặc máy tính của chủ tài khoản, hoàn tất một lần, rồi bấm đăng nhập lại.";

/// Hướng dẫn tiếng Việt theo mã «cần người» của dịch vụ; mã lạ vẫn đi qua với hướng dẫn chung.
fn huong_dan_ma_can_nguoi(ma: &str) -> &'static str {
    match ma {
        "xac_minh_selfie" => {
            "Google đòi xác minh bằng ảnh selfie — mở tài khoản trên điện thoại của chủ tài khoản, hoàn tất một lần, rồi bấm đăng nhập lại."
        }
        "xac_minh_dien_thoai" => {
            "Google đòi xác minh qua điện thoại (gọi hoặc SMS) — hoàn tất trên điện thoại của chủ tài khoản một lần, rồi bấm đăng nhập lại."
        }
        "tai_khoan_bi_khoa" => {
            "Tài khoản đã bị khoá hoặc vô hiệu hoá — kiểm tra thủ công, xử lý xong rồi lưu lại tài khoản để thử tiếp."
        }
        "dang_nhap_bi_tu_choi" => {
            "Nhà cung cấp từ chối lượt đăng nhập — kiểm tra thủ công, xử lý xong rồi lưu lại tài khoản để thử tiếp."
        }
        _ => HUONG_DAN_CHUNG,
    }
}

/// Lý do dịch vụ đăng nhập nêu, để người dùng biết hỏng ở bước nào. Chỉ giữ dòng đầu, bỏ địa chỉ web và email.
fn ly_do_hong(loi: &str) -> String {
    let tu = loi.lines().next().unwrap_or("").split_whitespace();
    let sach: Vec<&str> = tu.map(|t| if t.contains("://") || t.contains('@') { "…" } else { t }).collect();
    sach.join(" ").chars().filter(|c| !c.is_control()).take(200).collect()
}

/// Nói đúng loại mã trang đang đòi (dịch vụ đọc từ trang): ứng dụng 2FA, thư hay tin nhắn.
fn huong_dan_nhap_ma(duong: &Duong, phien: &Value) -> String {
    let trang = ly_do_hong(phien.get("message").and_then(Value::as_str).unwrap_or(""));
    let dau = match trang.trim_end_matches('.') {
        "" if duong.ma_gui_ve_email => "Trang đang chờ mã xác nhận, thường gửi về email của tài khoản",
        "" => "Trang đang chờ mã xác minh",
        t => t,
    };
    let tu_doc = if duong.mien_gui_ma.is_empty() {
        ""
    } else {
        " Mã gửi về Gmail thì thêm địa chỉ đó làm tài khoản Google, lần sau máy tự đọc."
    };
    format!("{dau}. Nhập mã vào ô «Mã xác minh» rồi bấm gửi.{tu_doc}")
}

fn may_ban(ma: Option<&str>) -> bool {
    matches!(ma, Some(MA_MAY_BAN) | Some("ho_so_dang_ban"))
}

/// HTTP 409 khi gửi mã: trang không còn chờ mã, hỏi tiếp kết quả.
fn cho_ket_qua_sau_gui_ma(gui: &Result<Value, String>) -> bool {
    gui.is_ok() || matches!(gui, Err(ma) if ma == "ho_so_dang_ban")
}

/// Ánh xạ trạng thái phiên của dịch vụ sang kết quả giao diện. `None` = còn đang chạy (hỏi tiếp).
fn anh_xa_phien(duong: &Duong, phien: &Value) -> Option<KetQuaDn> {
    let state = doc_state_tu_json(phien);
    // Mã có cấu trúc lấy từ trang lỗi của chính nhà cung cấp (OpenAI: payload `errorCode`/`kind`), không dò chữ. Xét trước trạng
    // thái: dịch vụ báo nó là «failed» hay «need_human» tuỳ đường, nhưng tài khoản bị cấm thì đường nào cũng là kết quả cuối.
    if !matches!(state.as_str(), "" | "none" | "starting" | "running" | "pending")
        && phien.get("error_code").and_then(Value::as_str) == Some("account_deactivated")
    {
        return Some(KetQuaDn {
            huong_dan: "Nhà cung cấp báo tài khoản này đã bị cấm (vô hiệu hoá). Đăng nhập lại không giúp được.".to_owned(),
            ..KetQuaDn::loi(TAI_KHOAN_BI_CAM)
        });
    }
    // Máy đăng nhập bận (đủ trình duyệt mở cùng lúc, hồ sơ đang làm việc khác) — tình trạng tạm của máy ta, chưa chạm tới
    // nhà cung cấp: không nói gì về tài khoản, không ghi «thất bại», vòng tự đăng nhập thử lại sau. Xét theo mã có cấu trúc.
    if state == "failed" && may_ban(phien.get("error_code").and_then(Value::as_str)) {
        return Some(KetQuaDn {
            huong_dan: "Máy đăng nhập đang bận (đã đủ trình duyệt mở cùng lúc) — thử lại sau ít phút; w2a cũng tự thử lại.".to_owned(),
            chua_thu: true,
            ..KetQuaDn::loi(MA_MAY_BAN)
        });
    }
    match state.as_str() {
        "success" => Some(KetQuaDn::thanh_cong()),
        "need_code" => Some(KetQuaDn {
            cho_2fa: true,
            ma_loi: "cho_2fa".to_owned(),
            huong_dan: huong_dan_nhap_ma(duong, phien),
            ..KetQuaDn::default()
        }),
        "need_captcha" => Some(
            KetQuaDn::can_nguoi(
                "gap_captcha",
                "Trang đăng nhập hiện câu hỏi xác minh người thật, máy không tự trả lời. Bấm «Theo dõi trực tiếp», trả lời trong màn hình đó rồi để yên khoảng một phút; nếu máy không tự làm tiếp thì bấm «Đăng nhập tự động» lại.",
            )
            .chot(),
        ),
        "need_tap" => Some(
            KetQuaDn::can_nguoi(
                "can_nguoi",
                "Đang chờ bạn xác nhận trên điện thoại — bấm xác nhận rồi bấm «Kiểm tra lại».",
            )
            .chot(),
        ),
        "need_manual" => Some(
            KetQuaDn::can_nguoi(
                "can_nguoi",
                "Trang đòi xác minh là người thật, máy không tự làm được. Bấm «Theo dõi trực tiếp», xử lý trong màn hình đó rồi để yên khoảng một phút; nếu máy không tự làm tiếp thì bấm «Đăng nhập tự động» lại.",
            )
            .chot(),
        ),
        "need_human" => {
            let ma = lam_sach_ma_loi_ngan(
                phien.get("error").and_then(Value::as_str).unwrap_or(""),
                "can_nguoi",
            );
            Some(KetQuaDn::can_nguoi(&ma, huong_dan_ma_can_nguoi(&ma)).chot())
        }
        "failed" | "error" => {
            let ly_do = ly_do_hong(phien.get("error").and_then(Value::as_str).unwrap_or(""));
            // Trang nói rõ thông tin đã lưu sai: đăng nhập lại y như cũ chỉ đốt lượt thử, phải sửa tài khoản trước.
            Some(match phien.get("error_code").and_then(Value::as_str).and_then(|m| MA_SAI_THONG_TIN.iter().find(|s| **s == m)) {
                Some(ma) => KetQuaDn { huong_dan: format!("{ly_do}. Sửa lại thông tin của tài khoản này rồi đăng nhập; máy không tự thử nữa."), ..KetQuaDn::loi(ma) },
                None => KetQuaDn { huong_dan: ly_do, ..KetQuaDn::loi("dang_nhap_that_bai") },
            })
        }
        "" | "none" | "starting" | "running" | "pending" => None,
        _ => Some(KetQuaDn::loi("trang_thai_khong_hop_le")),
    }
}

// ── Dịch vụ và HTTP ──────────────────────────────────────────────────────────

pub(super) struct KetNoi {
    client: reqwest::Client,
    base: String,
    khoa: Zeroizing<String>,
}

/// Đọc cấu hình và dựng client qua bộ chặn SSRF chung. Lỗi trả về dạng kết quả giao diện (không ném).
pub(super) async fn ket_noi(state: &AppState) -> Result<KetNoi, KetQuaDn> {
    let cau_hinh: CauHinhMayDangNhap =
        match doc_cau_hinh_may_dang_nhap(&state.cau_hinh, state.bo_giai_ma.as_ref()) {
            Ok(Some(c)) => c,
            Ok(None) => {
                return Err(KetQuaDn::can_nguoi(
                    "chua_cau_hinh",
                    "Chưa khai địa chỉ và khoá dịch vụ máy đăng nhập — vào trang Module, mục may-dang-nhap, điền rồi lưu.",
                ));
            }
            Err(_) => return Err(KetQuaDn::loi("dich_vu_loi")),
        };
    let khoa = cau_hinh.khoa_dich_vu.trim().to_owned();
    if khoa.is_empty() || !khoa.bytes().all(|b| matches!(b, 0x21_u8..=0x7e_u8)) {
        return Err(KetQuaDn::loi("sai_khoa_dich_vu"));
    }
    let (client, base) = tao_client_dich_vu(&cau_hinh, state.cau_hinh.cho_phep_loopback)
        .await
        .map_err(|_| KetQuaDn::loi("url_dich_vu_bi_chan"))?;
    Ok(KetNoi {
        client,
        base,
        khoa: Zeroizing::new(khoa),
    })
}

/// Gọi một đường của dịch vụ, trả JSON hoặc mã lỗi đã phân loại (không lộ nội dung phản hồi lỗi).
pub(super) async fn goi(
    kn: &KetNoi,
    method: reqwest::Method,
    duong: &str,
    than: Option<&Value>,
) -> Result<Value, String> {
    let auth = Zeroizing::new(format!("Bearer {}", kn.khoa.as_str()));
    let mut yc = kn
        .client
        .request(method, format!("{}{duong}", kn.base))
        .header(AUTHORIZATION, auth.as_str());
    if let Some(t) = than {
        yc = yc.json(t);
    }
    let resp = yc.send().await.map_err(|e| {
        if e.is_connect() {
            "khong_ket_noi_dv".to_owned()
        } else if e.is_timeout() {
            "het_gio_ket_noi_dv".to_owned()
        } else {
            // Có thể dịch vụ đã nhận yêu cầu trước khi mất kết nối.
            "mat_ket_noi_dv".to_owned()
        }
    })?;
    let st = resp.status();
    if st.is_redirection() {
        return Err("chuyen_huong_khong_cho_phep".to_owned());
    }
    let val = doc_json_co_tran(resp, TRAN_PHAN_HOI).await;
    if st.as_u16() >= 400_u16 {
        return Err(phan_loai_ma_http_dv(st, val.as_ref().ok()));
    }
    val.map_err(|_| "phan_hoi_dv_khong_hop_le".to_owned())
}

fn ket_qua_tu_ma_http(ma: &str) -> KetQuaDn {
    match ma {
        "sai_khoa_dich_vu" => KetQuaDn {
            ma_loi: ma.to_owned(),
            huong_dan: "Khoá dịch vụ máy đăng nhập không đúng — kiểm tra lại ở trang Module.".to_owned(),
            ..KetQuaDn::default()
        },
        "khong_ket_noi_dv" | "het_gio_ket_noi_dv" | "mat_ket_noi_dv" => KetQuaDn {
            ma_loi: "dich_vu_sap".to_owned(),
            huong_dan: "Không nối được dịch vụ máy đăng nhập — kiểm tra container dịch vụ có đang chạy không.".to_owned(),
            ..KetQuaDn::default()
        },
        _ => KetQuaDn::loi("dich_vu_loi"),
    }
}

fn duong_voi_ho_so(mau: &str, ho_so: &str) -> String {
    mau.replace("{ho_so}", ho_so)
}

#[cfg(test)]
pub(super) fn duong_claude_thu(cach: &str) -> (&'static str, &'static str, &'static str) {
    let d = BANG_DUONG.iter().find(|d| d.module_chu == "claude-web" && d.cach == cach).unwrap();
    (d.bat_dau, d.ket_qua, d.tien_to)
}

/// Đọc bản ghi hiện tại, không dùng trạng thái cũ giữ từ đầu lượt.
pub(super) fn da_tam_dung(state: &AppState, id: &str) -> bool {
    !id.is_empty()
        && matches!(
            tim_theo_id(&state.cau_hinh, state.bo_giai_ma.as_ref(), id),
            Ok(Some(bg)) if str_cua(&bg, "trang_thai") == super::kho_tk::TRANG_THAI_TAM_DUNG
        )
}

type ChuLuot = std::sync::Arc<str>;
type KhoaHoSo = std::sync::Arc<tokio::sync::Mutex<Option<ChuLuot>>>;

/// Tuần tự hoá việc mở và đóng trên từng hồ sơ, kể cả đường Google trực tiếp.
fn chu_luot(state: &AppState, ho_so: &str) -> KhoaHoSo {
    static SO: OnceLock<Mutex<HashMap<(std::path::PathBuf, String), KhoaHoSo>>> = OnceLock::new();
    SO.get_or_init(Mutex::default)
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .entry((state.cau_hinh.data_dir.to_path_buf(), ho_so.to_owned()))
        .or_default()
        .clone()
}

fn dung_chu_luot(chu: &Option<ChuLuot>, id: &str) -> bool {
    chu.as_deref() == Some(id)
}

/// Chỉ giao hồ sơ sau khi dịch vụ nhận lượt, không giành chủ khi máy báo bận.
async fn mo_luot_co_khoa(
    khoa: &KhoaHoSo,
    luot: &ChuLuot,
    da_dung: impl Fn() -> bool,
    mo: impl std::future::Future<Output = Result<Value, String>>,
    dong: impl std::future::Future<Output = bool>,
) -> Result<Value, KetQuaDn> {
    let mut chu = khoa.lock().await;
    if da_dung() {
        return Err(KetQuaDn::tam_dung());
    }
    let phien = mo.await;
    let dung = da_dung();
    let phien = match phien {
        Ok(v) => v,
        Err(_) if dung => return Err(KetQuaDn::tam_dung()),
        Err(ma) => return Err(KetQuaDn {
            chua_thu: matches!(ma.as_str(), "sai_khoa_dich_vu" | "khong_ket_noi_dv" | "dich_vu_ban")
                || may_ban(Some(&ma)),
            ..ket_qua_tu_ma_http(&ma)
        }),
    };
    let ma = phien.get("error_code").and_then(Value::as_str);
    if may_ban(ma) {
        return if dung { Err(KetQuaDn::tam_dung()) } else { Ok(phien) };
    }
    *chu = Some(luot.clone());
    if dung {
        if dong.await {
            *chu = None;
        }
        if ma != Some("account_deactivated") {
            return Err(KetQuaDn::tam_dung());
        }
    }
    Ok(phien)
}

async fn dong_ho_so(kn: &KetNoi, ho_so: &str, duong: &Duong) -> bool {
    let url = duong_voi_ho_so("/v1/session/{ho_so}/close", ho_so);
    if let Err(ma) = goi(kn, reqwest::Method::POST, &url, None).await {
        tracing::warn!(module = duong.module_chu, %ma, "không đóng được lượt đăng nhập khi tạm dừng");
        return false;
    }
    true
}

/// Phân biệt cả hai lượt liên tiếp của cùng tài khoản để tác vụ cũ không đóng lượt mới.
async fn tu_dong_luot(state: &AppState, kn: &KetNoi, duong: &Duong, ho_so: &str, luot: &ChuLuot) {
    let khoa = chu_luot(state, ho_so);
    let mut chu = khoa.lock().await;
    if chu.as_ref().is_some_and(|c| std::sync::Arc::ptr_eq(c, luot))
        && dong_ho_so(kn, ho_so, duong).await
    {
        *chu = None;
    }
}

/// Chỉ đóng lượt đang chờ của chính đường đăng nhập; hộp thư tự đóng ở nơi giữ nó.
pub(crate) async fn huy_luot(state: &AppState, ban_ghi: &Map<String, Value>) {
    if da_tam_dung(state, str_cua(ban_ghi, "id")) {
        dong_luot(state, ban_ghi, true).await;
    }
}

/// Đóng trình duyệt của lượt đang chờ mà không còn ai theo dõi. `chi_khi_tam_dung`: người dùng bật lại tài khoản trong lúc
/// đang hỏi máy đăng nhập thì thôi, để lượt đó chạy tiếp.
pub(crate) async fn dong_luot(state: &AppState, ban_ghi: &Map<String, Value>, chi_khi_tam_dung: bool) {
    let id = str_cua(ban_ghi, "id");
    let bang = BangPhanLoaiAi::tai(&state.cau_hinh.data_dir);
    let Some(duong) = chon_duong(&bang, ban_ghi) else { return };
    let Some(ho_so) = ho_so_cua(state, &bang, duong, ban_ghi) else { return };
    let khoa = chu_luot(state, &ho_so);
    let luot = {
        let chu = khoa.lock().await;
        if !dung_chu_luot(&chu, id) {
            return;
        }
        chu.clone()
    };
    let dang_chay = DangChay::co(id);
    if !dang_chay {
        match tien_do(state, id, ban_ghi).await {
            Ok(v) if v["ok"] == true
                && matches!(v["giai_doan"].as_str(), Some("dang_chay" | "cho_2fa" | "can_nguoi")) => {}
            Ok(v) if v["ok"] == false => {
                tracing::warn!(module = duong.module_chu, "không hỏi được tiến độ để huỷ lượt đăng nhập");
                return;
            }
            Err(kq) => {
                tracing::warn!(module = duong.module_chu, ma = %kq.ma_loi, "không hỏi được tiến độ để huỷ lượt đăng nhập");
                return;
            }
            _ => return,
        }
    }
    let kn = match ket_noi(state).await {
        Ok(kn) => kn,
        Err(kq) => {
            tracing::warn!(module = duong.module_chu, ma = %kq.ma_loi, "không kết nối được để huỷ lượt đăng nhập");
            return;
        }
    };
    let mut chu = khoa.lock().await;
    if (chi_khi_tam_dung && !da_tam_dung(state, id))
        || !dung_chu_luot(&chu, id)
        || !chu.as_ref().zip(luot.as_ref()).is_some_and(|(a, b)| std::sync::Arc::ptr_eq(a, b))
    {
        return;
    }
    if dong_ho_so(&kn, &ho_so, duong).await {
        *chu = None;
    }
}

/// Tài khoản Google mà tài khoản này đăng nhập nhờ: chọn ở «Đăng nhập bằng», hoặc hồ sơ của cách tái dùng hồ sơ.
fn tai_khoan_google(state: &AppState, bang: &BangPhanLoaiAi, ban_ghi: &Map<String, Value>) -> Option<Map<String, Value>> {
    let ho_so = if nho_ho_so(bang, ban_ghi) { super::kho_tk::ho_so_cua(bang, ban_ghi) } else { "" };
    let id = [lay_tai_khoan_dnh_id(bang, ban_ghi), ho_so].into_iter().find(|id| !id.is_empty())?;
    tim_theo_id(&state.cau_hinh, state.bo_giai_ma.as_ref(), id).ok().flatten()
}

/// Hồ sơ trình duyệt của tài khoản. Mọi dịch vụ đăng nhập nhờ một tài khoản Google dùng chung hồ sơ của tài khoản Google đó:
/// Google chỉ phải đăng nhập một lần, các dịch vụ sau chỉ chọn tài khoản.
fn ho_so_cua(state: &AppState, bang: &BangPhanLoaiAi, duong: &Duong, ban_ghi: &Map<String, Value>) -> Option<String> {
    if duong.nho_google() {
        return ten_ho_so(HO_SO_GOOGLE, str_cua(&tai_khoan_google(state, bang, ban_ghi)?, "email"));
    }
    ten_ho_so(duong.tien_to, str_cua(ban_ghi, "email"))
}

/// Hồ sơ trình duyệt của một tài khoản Google ở dịch vụ đăng nhập.
pub(crate) fn ho_so_google(email: &str) -> Option<String> {
    ten_ho_so(HO_SO_GOOGLE, email)
}

/// Tên hồ sơ ở dịch vụ: `<tien_to>-<phần trước @, chữ thường, ký tự lạ thành «-», tối đa 36>--<băm của cả email>`.
///
/// Băm để hai email khác nhau không bao giờ chung hồ sơ: dịch vụ thấy hồ sơ có sẵn phiên thì trả luôn phiên đó. Riêng Gmail chỉ
/// gồm chữ, số, dấu chấm thì bỏ băm, vì phần trước @ đã đủ phân biệt (Gmail cấm hai dấu chấm liền nên không trùng dạng có «--»)
/// và để hồ sơ Google đã đăng nhập trước đây còn dùng được.
pub(super) fn ten_ho_so(tien_to: &str, email: &str) -> Option<String> {
    let thuong = email.trim().to_ascii_lowercase();
    let (local, mien) = thuong.split_once('@')?;
    let gmail = mien == "gmail.com" && local.len() <= 36 && local.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'.');
    let slug: String = local
        .chars()
        .take(36_usize)
        .map(|c| {
            if c.is_ascii_lowercase() || c.is_ascii_digit() {
                c
            } else {
                '-'
            }
        })
        .collect();
    if slug.bytes().all(|b| b == b'-') {
        return None;
    }
    let bam = if gmail { String::new() } else { format!("--{}", &crate::kho_web::bam_sha256(thuong.as_bytes())[..12]) };
    Some(format!("{tien_to}-{slug}{bam}"))
}

fn email_hop_le(email: &str) -> bool {
    let e = email.trim();
    e.len() <= 254_usize
        && e.split_once('@')
            .is_some_and(|(l, m)| !l.is_empty() && m.contains('.') && !m.ends_with('.'))
        && e.bytes()
            .all(|b| b.is_ascii_graphic() && !matches!(b, b'/' | b'\\' | b'%' | b'?' | b'#'))
}

// ── Chống dồn dập ────────────────────────────────────────────────────────────

fn so_thu() -> &'static Mutex<HashMap<String, Vec<Instant>>> {
    static SO: OnceLock<Mutex<HashMap<String, Vec<Instant>>>> = OnceLock::new();
    SO.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Ghi một lượt thử; trả `false` nếu đã quá trần trong cửa sổ giờ (tránh bị nhà cung cấp khoá tài khoản).
fn ghi_luot_thu(khoa: &str) -> bool {
    let mut so = so_thu().lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let cua_so = Duration::from_secs(CUA_SO_THU_GIAY);
    let ds = so.entry(khoa.to_owned()).or_default();
    ds.retain(|t| t.elapsed() < cua_so);
    if ds.len() >= TRAN_THU_MOI_GIO {
        return false;
    }
    ds.push(Instant::now());
    true
}

/// Trả lại lượt vừa ghi: dùng khi lượt đó không chạm tới nhà cung cấp (máy ta bận), để không cạn trần oan.
pub(super) fn hoan_luot_thu(khoa: &str) {
    let mut so = so_thu().lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some(ds) = so.get_mut(khoa) {
        ds.pop();
    }
}

fn khoa_google() -> &'static tokio::sync::Mutex<()> {
    static K: OnceLock<tokio::sync::Mutex<()>> = OnceLock::new();
    K.get_or_init(|| tokio::sync::Mutex::new(()))
}

/// Các tài khoản đang có một lượt [`dang_nhap`] chạy trong máy chủ: lượt đó tự lưu và tự ghi sổ.
fn so_dang_chay() -> &'static Mutex<HashSet<String>> {
    static SO: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
    SO.get_or_init(|| Mutex::new(HashSet::new()))
}

/// Giữ chỗ cho một lượt đăng nhập; bỏ chỗ khi rời phạm vi, kể cả khi khách ngắt kết nối.
pub(crate) struct DangChay(String);

impl DangChay {
    /// `None` khi tài khoản đang có lượt khác: hai lượt chồng nhau thì lượt xong trước sẽ xoá mất chỗ của lượt sau.
    pub(crate) fn giu(id: &str) -> Option<Self> {
        let moi = so_dang_chay().lock().unwrap_or_else(std::sync::PoisonError::into_inner).insert(id.to_owned());
        moi.then(|| Self(id.to_owned()))
    }

    pub(super) fn co(id: &str) -> bool {
        so_dang_chay().lock().unwrap_or_else(std::sync::PoisonError::into_inner).contains(id)
    }
}

impl Drop for DangChay {
    fn drop(&mut self) {
        so_dang_chay().lock().unwrap_or_else(std::sync::PoisonError::into_inner).remove(&self.0);
    }
}

// ── Bí mật tài khoản ────────────────────────────────────────────────────────

/// Lần hỏi tiến độ chờ việc lưu phiên tối đa bấy nhiêu rồi trả «đang chạy»: nối với CLI có thể mất gần một phút.
const CHO_LUU_NEN: Duration = Duration::from_secs(3);

/// Chờ Google cho vào hộp thư nhận mã, gồm cả lúc người dùng bấm xác nhận trên điện thoại.
const HAN_MO_HOP_THU: Duration = Duration::from_secs(100);

/// Chờ người dùng tích ô xác minh của Google rồi chờ thư mã: bằng thời gian dịch vụ giữ cửa sổ Gmail, cộng lúc thư tới.
const HAN_CHO_NGUOI: Duration = Duration::from_secs(9 * 60);
const NHIP_CHO_NGUOI: Duration = Duration::from_secs(2);

/// Tài khoản bị xoá trong lúc đang đăng nhập: bỏ kết quả, không ghi gì mang tên nó nữa.
pub(super) const TAI_KHOAN_DA_XOA: &str = "tai_khoan_da_xoa";
/// Phiên vừa nhận thuộc về một tài khoản khác đã lưu: người dùng đăng nhập nhầm, không gắn bừa.
pub(super) const PHIEN_CUA_TAI_KHOAN_KHAC: &str = "phien_cua_tai_khoan_khac";
/// Nhà cung cấp báo tài khoản bị cấm: lỗi vĩnh viễn, khác hẳn phiên hết hạn hay lỗi mạng (chủ máy 24/12/2026: «bị cấm acc chứ
/// không phải lỗi» thì mới xoá).
pub(crate) const TAI_KHOAN_BI_CAM: &str = "tai_khoan_bi_cam";
/// Mã máy đăng nhập trả khi trình duyệt đang bận (xem `browser_pool.ma_loi_ban` của dịch vụ).
pub(crate) const MA_MAY_BAN: &str = "dang_ban";

const SO_BI_CAM: &str = "bi_mat/_tai_khoan_bi_cam.json";
/// Trang AI báo tài khoản bị xoá vì bị cấm trong chừng này giây.
const GIU_SO_BI_CAM: i64 = 7 * 24 * 3600;
const SO_BI_CAM_TOI_DA: usize = 50;

fn doc_so_bi_cam_tho(state: &AppState) -> Result<Vec<Value>, ()> {
    match kho::doc_tep_bi_mat_rel_json(&state.cau_hinh, SO_BI_CAM, state.bo_giai_ma.as_ref()) {
        Ok(None) => Ok(Vec::new()),
        Ok(Some(v)) => Ok(v.get("ds").and_then(Value::as_array).cloned().unwrap_or_default()),
        Err(_) => Err(()),
    }
}

/// Ghi lại tài khoản vừa xoá vì bị cấm, để trang AI báo cho người dùng (nhật ký dễ trôi mất).
fn ghi_so_bi_cam(state: &AppState, email: &str, module: &str) {
    static KHOA: Mutex<()> = Mutex::new(());
    let _k = KHOA.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let now = unix_now_secs();
    let Ok(so_cu) = doc_so_bi_cam_tho(state) else {
        tracing::warn!("không đọc được sổ tài khoản bị cấm, không ghi đè lịch sử cũ");
        return;
    };
    let mut ds: Vec<Value> = so_cu
        .into_iter()
        .filter(|v| v["luc"].as_i64().is_some_and(|l| now - l < GIU_SO_BI_CAM))
        .collect();
    ds.push(json!({"email": email, "module_id": module, "luc": now}));
    let thua = ds.len().saturating_sub(SO_BI_CAM_TOI_DA);
    ds.drain(..thua);
    if let Err(e) = kho::ghi_tep_bi_mat_json(&state.cau_hinh, SO_BI_CAM, &json!({"ds": ds})) {
        tracing::warn!(loi = %e, "không ghi được sổ tài khoản bị cấm");
    }
}

/// Tài khoản bị cấm trong 7 ngày qua, mới nhất trước, mỗi tài khoản một dòng: `{email_che, module_id, luc, con_giu}` (+ `email` khi
/// quản trị xin xem). `con_giu` đọc từ kho hiện tại: hộp thư Gmail được giữ lại, chỉ khoá đăng nhập, nên không được báo là đã xoá.
pub(crate) fn so_bi_cam_gan_day(state: &AppState, hien_email: bool) -> Vec<Value> {
    let now = unix_now_secs();
    let so = doc_so_bi_cam_tho(state).unwrap_or_default();
    if so.is_empty() {
        return so;
    }
    let kho = doc_kho_tai_khoan(&state.cau_hinh, state.bo_giai_ma.as_ref()).ok();
    let mut da_co = HashSet::new();
    so.into_iter()
        .rev()
        .filter_map(|v| {
            let luc = v["luc"].as_i64().filter(|l| now - l < GIU_SO_BI_CAM)?;
            let (email, module) = (v["email"].as_str().unwrap_or(""), v["module_id"].as_str().unwrap_or(""));
            if !da_co.insert((email.to_lowercase(), module.to_owned())) {
                return None;
            }
            let con_giu = match &kho {
                Some(kho) => json!(kho.values().filter_map(Value::as_object).any(|b| str_cua(b, "module_id") == module && str_cua(b, "email").eq_ignore_ascii_case(email))),
                None => Value::Null,
            };
            let mut ra = json!({"email_che": super::kho_tk::che_email(email), "module_id": module, "luc": luc, "con_giu": con_giu});
            if hien_email {
                ra["email"] = json!(email);
            }
            Some(ra)
        })
        .collect()
}

/// Tài khoản bị cấm: xoá khỏi danh sách (lượt chat đang chạy đã tự chuyển tài khoản khác) và báo người dùng — nhật ký mức cảnh báo
/// trên web, kèm tin tới các nơi nhận báo đã cấu hình.
async fn xu_ly_bi_cam(state: &AppState, id: &str, ban_ghi: &Map<String, Value>) {
    let module = str_cua(ban_ghi, "module_id").trim().to_owned();
    let email = str_cua(ban_ghi, "email").trim().to_owned();
    // Chỉ giữ bản ghi gắn với chính hộp thư Gmail (đăng nhập qua Google, hoặc mật khẩu đang lưu là của hộp thư): nó còn phục vụ đường
    // khác. Đăng nhập bằng email và mật khẩu riêng của nhà cung cấp thì bị cấm là hết dùng, địa chỉ có là Gmail cũng xoá.
    let bang = BangPhanLoaiAi::tai(&state.cau_hinh.data_dir);
    let giu = chuan_gmail(&email).ends_with("@gmail.com")
        && chon_duong(&bang, ban_ghi).is_none_or(|d| d.qua_google || d.ma_gui_ve_email);
    let kq = if giu {
        super::tuyen_luu::tam_dung_vi_bi_cam(state, id)
    } else {
        super::tuyen_luu::xoa_tai_khoan_luu(state, id)
    };
    match kq {
        Ok(Some(_)) => {}
        Ok(None) => return,
        Err(e) => {
            tracing::warn!(%module, loi = %e.thong_diep, "tài khoản bị cấm nhưng chưa xử lý được");
            return;
        }
    }
    let lam = if giu { "đã khoá hẳn đường đăng nhập này" } else { "đã tự xoá" };
    tracing::warn!(%module, email = %crate::gemini_web::khoi_phuc::che_email(&email), "tài khoản bị nhà cung cấp cấm — {lam}");
    ghi_so_bi_cam(state, &email, &module);
    let van_ban = if giu {
        format!(
            "Tài khoản {email} của {module} đã bị nhà cung cấp cấm. Đây là hộp thư Gmail còn dùng cho đường khác nên w2a giữ lại, nhưng khoá hẳn việc đăng nhập nó ở {module}; các lượt đang chạy chuyển sang tài khoản khác. Muốn bỏ hẳn thì xoá tay."
        )
    } else {
        format!(
            "Tài khoản {email} của {module} đã bị nhà cung cấp cấm. w2a đã tự xoá tài khoản này; các lượt đang chạy chuyển sang tài khoản khác."
        )
    };
    let mut them = BTreeMap::new();
    them.insert("module".to_owned(), Value::String(module));
    them.insert("ma".to_owned(), Value::String(TAI_KHOAN_BI_CAM.to_owned()));
    crate::xac_thuc_web::ghi_nhat_ky(state, "quan_tri", "canh_bao", &van_ban, them);
    crate::quan_tri::gui_ra::bao_noi_nhan_bao(state, &van_ban, "tai_khoan").await;
}

struct BiMatDn {
    email: String,
    mat_khau: Zeroizing<String>,
    totp: Zeroizing<String>,
}

fn doc_bi_mat(ban_ghi: &Map<String, Value>) -> BiMatDn {
    let mk = {
        let a = str_cua(ban_ghi, "mat_khau");
        if a.is_empty() { str_cua(ban_ghi, "bi_mat") } else { a }
    };
    BiMatDn {
        email: str_cua(ban_ghi, "email").trim().to_owned(),
        mat_khau: Zeroizing::new(mk.to_owned()),
        totp: Zeroizing::new(str_cua(ban_ghi, "totp_secret").trim().to_owned()),
    }
}

/// muse.ai và meta.ai dùng chung tài khoản Meta: nơi này chưa lưu mật khẩu thì lấy của nơi kia, cùng email.
fn muon_tai_khoan_meta(state: &AppState, duong: &Duong, email: &str) -> Option<BiMatDn> {
    let noi_kia = match duong.module_chu {
        "meta-ai" => "muse2api",
        "muse2api" => "meta-ai",
        _ => return None,
    };
    let kho = doc_kho_tai_khoan(&state.cau_hinh, state.bo_giai_ma.as_ref()).ok()?;
    kho.values()
        .filter_map(Value::as_object)
        .filter(|b| str_cua(b, "module_id") == noi_kia && str_cua(b, "email").trim().eq_ignore_ascii_case(email))
        .map(doc_bi_mat)
        .find(|b| !b.mat_khau.is_empty())
}

/// Kết quả cuối của lượt gần nhất từng tài khoản: hỏi tiến độ thì đọc ở đây, không làm lại bước lưu phiên và nối AI.
fn so_vua_xong() -> std::sync::MutexGuard<'static, HashMap<String, KetQuaDn>> {
    static SO: OnceLock<Mutex<HashMap<String, KetQuaDn>>> = OnceLock::new();
    SO.get_or_init(Mutex::default).lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Tài khoản → hồ sơ trình duyệt đang cần người, khi đó không phải cửa sổ của chính tài khoản (hộp thư Gmail chờ tích ô).
pub(super) fn so_cua_so() -> std::sync::MutexGuard<'static, HashMap<String, String>> {
    static SO: OnceLock<Mutex<HashMap<String, String>>> = OnceLock::new();
    SO.get_or_init(Mutex::default).lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Đưa cửa sổ đang cần người của tài khoản lên trước màn hình dùng chung. Không có cửa sổ nào đang mở thì thôi.
pub(crate) async fn dua_len_tren(state: &AppState, ban_ghi: &Map<String, Value>) {
    let bang = BangPhanLoaiAi::tai(&state.cau_hinh.data_dir);
    let cua_so = so_cua_so().get(str_cua(ban_ghi, "id")).cloned();
    let Some(ho_so) = cua_so.or_else(|| ho_so_cua(state, &bang, chon_duong(&bang, ban_ghi)?, ban_ghi)) else { return };
    let Ok(kn) = ket_noi(state).await else { return };
    if let Err(ma) = goi(&kn, reqwest::Method::POST, &duong_voi_ho_so("/v1/session/{ho_so}/len-tren", &ho_so), None).await {
        tracing::info!(%ma, "không đưa được cửa sổ đăng nhập lên trước");
    }
}

/// Người dùng đang ngồi trước màn hình thì thường làm xong trong lúc này, khỏi báo.
const CHO_TRUOC_KHI_BAO: Duration = Duration::from_secs(20);
/// Hai tin «cần người» cách nhau ít nhất chừng này: đăng nhập hàng loạt gom vào một tin.
const GOM_TIN_CAN_NGUOI: Duration = Duration::from_secs(600);
const DONG_MOI_TIN: usize = 5;

/// Tài khoản đang đợi người, theo thư mục dữ liệu. Có mặt = đang có tác vụ lo gửi.
type SoChoBao = HashMap<std::path::PathBuf, BTreeMap<String, String>>;

fn so_cho_bao() -> std::sync::MutexGuard<'static, SoChoBao> {
    static SO: OnceLock<Mutex<SoChoBao>> = OnceLock::new();
    SO.get_or_init(Mutex::default).lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

#[cfg(test)]
pub(super) fn lay_tin_cho_bao(state: &AppState, id: &str) -> Option<String> {
    so_cho_bao().get_mut(&state.cau_hinh.data_dir)?.remove(id)
}

/// Báo quản trị rằng một lượt đăng nhập đang đợi người.
fn bao_can_nguoi(state: &AppState, id: &str, ban_ghi: &Map<String, Value>, kq: &KetQuaDn) {
    let dong = format!(
        "• {} {}: {}",
        str_cua(ban_ghi, "module_id"),
        super::kho_tk::che_email(str_cua(ban_ghi, "email")),
        kq.huong_dan.chars().take(200).collect::<String>()
    );
    let goc = state.cau_hinh.data_dir.clone();
    {
        let mut so = so_cho_bao();
        if let Some(cho) = so.get_mut(&goc) {
            cho.insert(id.to_owned(), dong);
            return;
        }
        so.insert(goc.clone(), BTreeMap::from([(id.to_owned(), dong)]));
    }
    let state = state.clone();
    tokio::spawn(async move {
        let mut cho = CHO_TRUOC_KHI_BAO;
        loop {
            tokio::time::sleep(cho).await;
            cho = GOM_TIN_CAN_NGUOI;
            let cac = {
                let mut so = so_cho_bao();
                match so.get_mut(&goc) {
                    Some(c) if !c.is_empty() => std::mem::take(c),
                    _ => {
                        so.remove(&goc);
                        return;
                    }
                }
            };
            let xong = super::kho_tk::doc_ket_qua_dang_nhap(&state.cau_hinh, state.bo_giai_ma.as_ref());
            let con: Vec<_> = cac.into_iter().filter(|(id, _)| xong.get(id).is_none_or(|k| k["trang_thai"] != "ok")).map(|(_, d)| d).collect();
            if !con.is_empty() {
                crate::quan_tri::gui_ra::bao_noi_nhan_bao(&state, &tin_can_nguoi(&con), "can_nguoi").await;
            }
        }
    });
}

fn tin_can_nguoi(cac: &[String]) -> String {
    let them = cac.len().saturating_sub(DONG_MOI_TIN);
    let them = if them > 0 { format!("\n… và {them} tài khoản khác") } else { String::new() };
    format!(
        "Có {} tài khoản cần người làm nốt bước đăng nhập:\n{}{them}\nMở w2a, chọn tài khoản rồi bấm «Xác minh trong trình duyệt»: đúng cửa sổ của tài khoản đó hiện lên trước. Lâu không thao tác thì trình duyệt tự đóng, bấm lại là mở lại.",
        cac.len(),
        cac[..cac.len().min(DONG_MOI_TIN)].join("\n")
    )
}

/// Một lượt đăng nhập trọn vẹn: giữ chỗ, đăng nhập, ghi sổ, đặt chốt «cần người» khi trang đòi người xử lý.
pub(crate) async fn chay_mot_luot(state: &AppState, id: &str, module_chot: &str, ban_ghi: &Map<String, Value>, noi: bool) -> KetQuaDn {
    let Some(_dang_chay) = DangChay::giu(id) else {
        return KetQuaDn {
            huong_dan: "Tài khoản này đang đăng nhập dở — đợi lượt đó xong.".to_owned(),
            ..KetQuaDn::loi("dang_chay")
        };
    };
    so_vua_xong().remove(id);
    so_cua_so().remove(id);
    if da_tam_dung(state, id) {
        return KetQuaDn::tam_dung();
    }
    let kq = dang_nhap(state, ban_ghi, noi).await;
    if kq.ma_loi == TAI_KHOAN_DA_XOA || kq.ma_loi == "tam_dung" {
        return kq;
    }
    if kq.ma_loi == TAI_KHOAN_BI_CAM {
        xu_ly_bi_cam(state, id, ban_ghi).await;
        return kq;
    }
    // Lượt chưa hề chạm tới nhà cung cấp thì giữ nguyên kết quả đã biết: lý do hỏng thật, hoặc phiên đang dùng tốt.
    // Máy ta bận thì càng không nói gì về tài khoản: không ghi «thất bại» kể cả khi sổ chưa có dòng nào.
    if kq.ma_loi != MA_MAY_BAN && !(kq.chua_thu && co_trong_so(state, id)) {
        ghi_so_ket_qua(state, id, &kq);
    }
    // «Chưa xong» và «chờ mã» còn đi tiếp trong dịch vụ, nên chưa phải kết quả cuối của lượt.
    if kq.ma_loi != "dang_chay" && !kq.cho_2fa && !kq.can_nguoi {
        so_vua_xong().insert(id.to_owned(), kq.clone());
    }
    if kq.chot {
        let ma = if kq.ma_loi == "gap_captcha" { "thu_thach_truy_cap" } else { "can_nguoi" };
        let _ = dat_can_nguoi_khoi_phuc(state, module_chot, id, ma);
    }
    if (kq.can_nguoi || kq.cho_2fa) && !kq.chua_thu && !matches!(kq.ma_loi.as_str(), "chua_cau_hinh" | "khong_ho_tro" | "thieu_tai_khoan_nho") {
        dua_len_tren(state, ban_ghi).await;
        bao_can_nguoi(state, id, ban_ghi, &kq);
    }
    kq
}

// ── Đăng nhập ────────────────────────────────────────────────────────────────

/// Đăng nhập một tài khoản đã lưu. Không ném lỗi: mọi hỏng hóc thành `KetQuaDn` có mã.
/// `noi` = người dùng tích chọn nối luôn, chỉ có nghĩa ở nơi nối là việc riêng ([`Duong::noi_tu_chon`]).
pub(crate) async fn dang_nhap(state: &AppState, ban_ghi: &Map<String, Value>, noi: bool) -> KetQuaDn {
    let bang = BangPhanLoaiAi::tai(&state.cau_hinh.data_dir);
    let Some(duong) = chon_duong(&bang, ban_ghi) else {
        return KetQuaDn::can_nguoi(
            "khong_ho_tro",
            "Cách đăng nhập này chưa được hỗ trợ cho tài khoản thuộc module này — chọn cách khác hoặc đăng nhập thủ công.",
        );
    };
    let email_dich = str_cua(ban_ghi, "email").trim().to_owned();
    if !email_hop_le(&email_dich) {
        return KetQuaDn::loi("tham_so_khong_hop_le");
    }
    // Bí mật dùng để đăng nhập: của chính tài khoản, hoặc của tài khoản Google được chọn «đăng nhập bằng».
    let mut id_google = None;
    let bi_mat = if duong.nho_google() {
        let Some(dnh) = tai_khoan_google(state, &bang, ban_ghi) else {
            return KetQuaDn::can_nguoi(
                "thieu_tai_khoan_nho",
                "Tài khoản khai đăng nhập qua Google nhưng chưa gắn được tài khoản Google đã lưu — kiểm tra lại trường «Đăng nhập bằng».",
            );
        };
        id_google = Some(str_cua(&dnh, "id").to_owned());
        doc_bi_mat(&dnh)
    } else {
        let rieng = doc_bi_mat(ban_ghi);
        if rieng.mat_khau.is_empty() { muon_tai_khoan_meta(state, duong, &email_dich).unwrap_or(rieng) } else { rieng }
    };
    // Lượt này dùng cả tài khoản được đăng nhập lẫn tài khoản Google nhờ: một trong hai bị tạm dừng lúc nào thì dừng lúc đó.
    let id = str_cua(ban_ghi, "id");
    let dung = || da_tam_dung(state, id) || id_google.as_deref().is_some_and(|g| da_tam_dung(state, g));
    let kq_dung = || if da_tam_dung(state, id) { KetQuaDn::tam_dung() } else { KetQuaDn::google_tam_dung() };
    if dung() {
        return kq_dung();
    }
    // Dùng chính tài khoản đã chọn để mở hồ sơ, không đọc lại liên kết giữa lượt.
    let ho_so = if duong.nho_google() {
        ho_so_google(&bi_mat.email)
    } else {
        ho_so_cua(state, &bang, duong, ban_ghi)
    };
    let Some(ho_so) = ho_so else {
        return KetQuaDn::loi("tham_so_khong_hop_le");
    };
    let google_da_mo = duong.nho_google().then_some(GoogleDaMo { email: &bi_mat.email, ho_so: &ho_so });
    if duong.gui_bi_mat && (!email_hop_le(&bi_mat.email) || (bi_mat.mat_khau.is_empty() && !duong.ma_gui_ve_email)) {
        return KetQuaDn::loi("tham_so_khong_hop_le");
    }

    let ncc_ai = (duong.noi_ai && (noi || !duong.noi_tu_chon())).then(|| nha_lien_ket(state, &bang, ban_ghi)).flatten();
    if duong.chi_noi_ai && ncc_ai.as_ref().is_some_and(|n| n.lien_ket().is_some_and(|lk| lk.dung_duoc(&email_dich) == Some(true))) {
        return KetQuaDn::thanh_cong();
    }

    // Kết nối trước: lỗi cấu hình/SSRF của ta chưa chạm tới nhà cung cấp nên không được tính vào trần thử.
    let kn = match ket_noi(state).await {
        Ok(k) => k,
        Err(kq) => return KetQuaDn { chua_thu: true, ..kq },
    };

    let _luot_google = if duong.qua_google {
        Some(khoa_google().lock().await)
    } else {
        None
    };

    if dung() {
        return kq_dung();
    }
    let khoa_thu = format!("{}|{}|{}", duong.module_chu, duong.cach, email_dich.to_ascii_lowercase());
    if !ghi_luot_thu(&khoa_thu) {
        return KetQuaDn {
            ma_loi: "qua_tran_thu".to_owned(),
            chua_thu: true,
            huong_dan: "Đã thử quá trần cho phép trong một giờ cho tài khoản này — đợi hết giờ rồi thử lại, tránh bị khoá."
                .to_owned(),
            ..KetQuaDn::default()
        };
    }

    if duong.qua_google {
        dua_cookie_google(state, &kn, &bi_mat.email, &ho_so).await;
    }

    // Chỉ nhận thư tới sau lúc này, dù hộp thư mở bây giờ hay mở sau.
    let tu = unix_now_secs();
    let mut hop_thu = mo_hop_thu_ma(state, &kn, duong, &email_dich, &bi_mat, tu).await;
    let mut luot_nen = None;
    // Mọi lối ra đều đóng hộp thư hoặc giao nó cho tác vụ nền.
    let kq = async {
        // Trang hỏi mật khẩu thì mã qua thư là ngoại lệ: vào thẳng trang đó, tới lúc nó đòi mã trong thư mới mở Gmail.
        let mut mo_sau = hop_thu.is_none() && !duong.ma_gui_ve_email && !duong.mien_gui_ma.is_empty() && tai_khoan_gmail_da_luu(state, &email_dich).is_some();
        let (mut da_dien_ma, mut cho_ma): (Option<Instant>, Option<KetQuaDn>) = (None, None);
        // Trang nhận mã qua email và w2a tự đọc được hộp thư: đi thẳng đường mã. Mật khẩu đã lưu khi đó thường là của hộp thư, không phải của trang.
        let bo_mat_khau = duong.ma_gui_ve_email && hop_thu.as_ref().is_some_and(|h| !h.cho_nguoi());

        let mut than = Map::new();
        than.insert("profile".to_owned(), json!(ho_so));
        than.insert("email".to_owned(), json!(bi_mat.email));
        if duong.gui_bi_mat {
            than.insert("password".to_owned(), json!(if bo_mat_khau { "" } else { bi_mat.mat_khau.as_str() }));
            than.insert("totp_secret".to_owned(), json!(bi_mat.totp.as_str()));
        }
        if let Some(lk) = ncc_ai.as_ref().and_then(|n| n.lien_ket()) {
            match lk.mo_dang_nhap(&email_dich).await {
                Ok(Some(url)) => {
                    than.insert("lien_ket_url".to_owned(), json!(url));
                }
                // Người dùng bấm liên kết mà nơi nhận không còn chỗ: nói ngay, đừng đăng nhập xong rồi báo thành công.
                Ok(None) if duong.noi_tu_chon() && lk.dung_duoc(&email_dich) != Some(true) => {
                    let huong_dan = format!("{} không nhận thêm tài khoản: đã đủ số lượng. Bỏ bớt một tài khoản rồi liên kết lại.", lk.ten_duong());
                    return KetQuaDn { huong_dan, chua_thu: true, ..KetQuaDn::loi("chua_noi_ai") };
                }
                Ok(None) => {}
                Err(e) if duong.chi_noi_ai || duong.noi_tu_chon() => {
                    return KetQuaDn { huong_dan: e.thong_diep, chua_thu: duong.noi_tu_chon(), ..KetQuaDn::loi("chua_noi_ai") };
                }
                Err(e) => tracing::warn!(module = duong.module_chu, loi = %e.thong_diep, "chưa xin được địa chỉ cấp quyền"),
            }
        }
        for (k, v) in duong.them_than {
            than.insert((*k).to_owned(), if *v == "true" { json!(true) } else { json!(v) });
        }
        let than = Value::Object(than);
        if dung() {
            return kq_dung();
        }
        let khoa = chu_luot(state, &ho_so);
        let luot = ChuLuot::from(id);
        let bat_dau = mo_luot_co_khoa(
            &khoa,
            &luot,
            dung,
            goi(&kn, reqwest::Method::POST, duong.bat_dau, Some(&than)),
            dong_ho_so(&kn, &ho_so, duong),
        ).await;
        drop(than);
        let bat_dau = match bat_dau {
            Ok(v) => v,
            Err(kq) => return if kq.ma_loi == "tam_dung" { kq_dung() } else { kq },
        };
        if let Some(kq) = anh_xa_phien(duong, &bat_dau)
            && !(kq.cho_2fa && (hop_thu.is_some() || mo_sau))
        {
            return hoan_tat_da_mo(state, &kn, duong, ban_ghi, &ho_so, google_da_mo, kq).await;
        }

        let han = Instant::now() + Duration::from_secs(HAN_CHO_GIAY);
        let mut nhip = Duration::from_millis(NHIP_DAU_MS);
        let url_tt = duong_voi_ho_so(duong.trang_thai, &ho_so);
        let mut loi_lien_tiep = 0_u8;
        loop {
            if dung() {
                tu_dong_luot(state, &kn, duong, &ho_so, &luot).await;
                return kq_dung();
            }
            let tt = goi(&kn, reqwest::Method::GET, &url_tt, None).await;
            if dung() {
                tu_dong_luot(state, &kn, duong, &ho_so, &luot).await;
                if let Some(kq) = tt.as_ref().ok().and_then(|v| anh_xa_phien(duong, v))
                    && kq.ma_loi == TAI_KHOAN_BI_CAM
                {
                    return kq;
                }
                return kq_dung();
            }
            match tt {
                Ok(tt) => {
                    loi_lien_tiep = 0_u8;
                    let kq = anh_xa_phien(duong, &tt);
                    cho_ma = None;
                    if let Some(kq) = kq.as_ref().filter(|k| !k.cho_2fa) {
                        return hoan_tat_da_mo(state, &kn, duong, ban_ghi, &ho_so, google_da_mo, kq.clone()).await;
                    }
                    // Chỉ mời nhập lại khi dịch vụ vẫn báo chờ mã sau một phút.
                    if let Some(kq) = kq.filter(|_| da_dien_ma.is_none_or(|t| t.elapsed() > Duration::from_secs(60))) {
                        if da_dien_ma.is_some() {
                            return kq;
                        }
                        if std::mem::take(&mut mo_sau) && tt["ma_qua_email"] != false {
                            hop_thu = mo_gmail_da_luu(state, &kn, duong, &email_dich, tu).await;
                        }
                        let Some(h) = hop_thu.as_mut() else { return kq };
                        let ma_thu = h.hoi(&kn, duong.mien_gui_ma).await;
                        if dung() {
                            tu_dong_luot(state, &kn, duong, &ho_so, &luot).await;
                            return kq_dung();
                        }
                        match ma_thu {
                            Ok(None) if h.cho_nguoi() => {
                                let huong_dan = format!("{HUONG_DAN_TICH_GMAIL} {}", kq.huong_dan);
                                if let HopThu::Google { ho_so, .. } = h {
                                    so_cua_so().insert(id.to_owned(), ho_so.clone());
                                }
                                luot_nen = Some(luot);
                                return KetQuaDn { huong_dan, ..kq };
                            }
                            Ok(None) => cho_ma = Some(kq),
                            Ok(Some(ma)) => {
                                let gui = goi(&kn, reqwest::Method::POST, &duong_voi_ho_so(duong.ma_2fa, &ho_so), Some(&json!({ "code": ma }))).await;
                                if dung() {
                                    tu_dong_luot(state, &kn, duong, &ho_so, &luot).await;
                                    if let Some(kq) = gui.as_ref().ok().and_then(|v| anh_xa_phien(duong, v))
                                        && kq.ma_loi == TAI_KHOAN_BI_CAM
                                    {
                                        return kq;
                                    }
                                    return kq_dung();
                                }
                                da_dien_ma = cho_ket_qua_sau_gui_ma(&gui).then(Instant::now);
                                tracing::info!(module = duong.module_chu, da_dien_ma = da_dien_ma.is_some(), "đã đọc mã xác minh từ hộp thư");
                                if da_dien_ma.is_none() {
                                    return kq;
                                }
                            }
                            Err(loi) => {
                                tracing::warn!(module = duong.module_chu, %loi, "không đọc được mã xác minh từ hộp thư");
                                return kq;
                            }
                        }
                    }
                }
                Err(ma) if ma == "sai_khoa_dich_vu" => return ket_qua_tu_ma_http(&ma),
                Err(ma) => {
                    // Dịch vụ lỗi liên tiếp (404 hồ sơ, 5xx, mất kết nối): dừng sớm, đừng treo cả hạn chờ.
                    loi_lien_tiep = loi_lien_tiep.saturating_add(1);
                    if loi_lien_tiep >= TOI_DA_LOI_LIEN_TIEP {
                        return ket_qua_tu_ma_http(&ma);
                    }
                }
            }
            let con_lai = han.saturating_duration_since(Instant::now());
            if con_lai.is_zero() {
                // Chỉ trả yêu cầu nhập mã nếu lần hỏi gần nhất vẫn chờ thư.
                if let Some(kq) = cho_ma {
                    return kq;
                }
                return KetQuaDn {
                    ma_loi: "dang_chay".to_owned(),
                    huong_dan: "Lượt đăng nhập vẫn đang chạy — bấm «Kiểm tra trạng thái» để hỏi tiếp, không bấm đăng nhập lại."
                        .to_owned(),
                    ..KetQuaDn::default()
                };
            }
            tokio::time::sleep(nhip.min(con_lai)).await;
            nhip = nhip
                .saturating_mul(3)
                .checked_div(2)
                .unwrap_or(nhip)
                .min(Duration::from_millis(NHIP_TOI_DA_MS));
        }
    }
    .await;
    if let Some(h) = hop_thu {
        if let Some(luot) = luot_nen {
            tokio::spawn(canh_ma_nen(state.clone(), kn, duong, ban_ghi.clone(), ho_so, luot, h));
        } else {
            h.dong(state, &kn).await;
        }
    }
    let kq = if !kq.thanh_cong
        && kq.ma_loi != TAI_KHOAN_DA_XOA
        && kq.ma_loi != TAI_KHOAN_BI_CAM
        && dung()
    {
        kq_dung()
    } else {
        kq
    };
    if kq.chua_thu || kq.ma_loi == MA_MAY_BAN || ["tam_dung", "google_tam_dung"].contains(&kq.ma_loi.as_str()) {
        hoan_luot_thu(&khoa_thu);
    }
    kq
}

const HUONG_DAN_TICH_GMAIL: &str = "Google muốn người thật tích ô xác minh ở cửa sổ Gmail: mở «Theo dõi trực tiếp», tích ô rồi bấm «Tiếp theo»; phần còn lại máy tự làm.";

/// Người dùng đang mở khoá Gmail trên màn hình: chờ ở nền, có mã thì điền giúp rồi lưu phiên, dù trang quản trị đã đóng.
async fn canh_ma_nen(state: AppState, kn: KetNoi, duong: &'static Duong, ban_ghi: Map<String, Value>, ho_so: String, luot: ChuLuot, mut hop: HopThu) {
    let id = str_cua(&ban_ghi, "id").to_owned();
    let han = Instant::now() + HAN_CHO_NGUOI;
    let mut tu_dien = true;
    let mut bi_cam = false;
    let mut dung = da_tam_dung(&state, &id);
    while !dung && Instant::now() < han {
        tokio::time::sleep(NHIP_CHO_NGUOI).await;
        dung = da_tam_dung(&state, &id);
        if dung {
            break;
        }
        if tu_dien {
            let ma_thu = hop.hoi(&kn, duong.mien_gui_ma).await;
            dung = da_tam_dung(&state, &id);
            if dung {
                break;
            }
            match ma_thu {
                Ok(None) => {}
                Ok(Some(ma)) => {
                    // Hồ sơ đã sang lượt khác thì mã này không phải của lượt đó.
                    // Giữ khoá tới khi điền xong để lượt khác không chiếm hồ sơ giữa chừng.
                    let khoa = chu_luot(&state, &ho_so);
                    let chu = khoa.lock().await;
                    if !chu.as_ref().is_some_and(|c| std::sync::Arc::ptr_eq(c, &luot)) {
                        break;
                    }
                    let gui = goi(&kn, reqwest::Method::POST, &duong_voi_ho_so(duong.ma_2fa, &ho_so), Some(&json!({ "code": ma }))).await;
                    drop(chu);
                    dung = da_tam_dung(&state, &id);
                    bi_cam = gui.as_ref().ok().and_then(|v| anh_xa_phien(duong, v))
                        .is_some_and(|k| k.ma_loi == TAI_KHOAN_BI_CAM);
                    if dung || bi_cam {
                        break;
                    }
                    tracing::info!(module = duong.module_chu, nhan = gui.is_ok(), "đã đọc mã xác minh sau khi người dùng mở khoá Gmail");
                    if !cho_ket_qua_sau_gui_ma(&gui) {
                        // Gửi hỏng: trả cửa sổ xác minh cho người dùng nhập tay.
                        so_cua_so().remove(&id);
                        let kq = KetQuaDn { cho_2fa: true, huong_dan: huong_dan_nhap_ma(duong, &Value::Null), ..KetQuaDn::loi("cho_2fa") };
                        bao_can_nguoi(&state, &id, &ban_ghi, &kq);
                        // Mất phản hồi giữa chừng: dịch vụ có thể đã nhận mã, vẫn hỏi tiếp để lưu phiên khi trang vào được.
                        if !matches!(&gui, Err(ma) if matches!(ma.as_str(), "mat_ket_noi_dv" | "het_gio_ket_noi_dv" | "phan_hoi_dv_khong_hop_le")) {
                            break;
                        }
                    }
                    tu_dien = false;
                    // Đợi trang nhận mã rồi mới hỏi, không thì còn thấy trạng thái chờ mã cũ.
                    continue;
                }
                Err(loi) => {
                    tracing::warn!(module = duong.module_chu, %loi, "người dùng chưa mở khoá được Gmail");
                    break;
                }
            }
        }
        // `tien_do` lưu phiên và nối AI khi dịch vụ báo xong; người dùng tự nhập mã cũng đi qua đây.
        let khoa = chu_luot(&state, &ho_so);
        if !khoa.lock().await.as_ref().is_some_and(|c| std::sync::Arc::ptr_eq(c, &luot)) {
            break;
        }
        let tt = tien_do(&state, &id, &ban_ghi).await;
        dung = da_tam_dung(&state, &id);
        match tt {
            Ok(v) if v["ma_loi"] == TAI_KHOAN_BI_CAM => {
                bi_cam = true;
                break;
            }
            Ok(v) if v["giai_doan"] == "dang_chay" || v["giai_doan"] == "cho_2fa" || v["ok"] == false => {}
            _ => break,
        }
    }
    if dung {
        tu_dong_luot(&state, &kn, duong, &ho_so, &luot).await;
        if !bi_cam {
            let email = str_cua(&ban_ghi, "email").trim().to_ascii_lowercase();
            hoan_luot_thu(&format!("{}|{}|{}", duong.module_chu, duong.cach, email));
            so_vua_xong().insert(id.clone(), KetQuaDn::tam_dung());
        }
    }
    if bi_cam {
        xu_ly_bi_cam(&state, &id, &ban_ghi).await;
    }
    let _ = hop.dong(&state, &kn).await;
}

/// Hộp thư nhận mã xác minh của tài khoản, khi có module đọc được nó. Không mở được thì đăng nhập như thường, người dùng tự nhập mã.
async fn mo_hop_thu_ma(state: &AppState, kn: &KetNoi, duong: &Duong, email: &str, bi_mat: &BiMatDn, tu: i64) -> Option<HopThu> {
    if duong.mien_gui_ma.is_empty() {
        return None;
    }
    let ds = state.module_rust.tat_ca();
    if let Some(mo) = ds.iter().find_map(|(_, m)| m.canh_ma(email)) {
        match mo.await {
            Ok(c) => return Some(HopThu::Imap(c)),
            Err(loi) => tracing::warn!(module = duong.module_chu, %loi, "không mở được hộp thư nhận mã"),
        }
    }
    // Địa chỉ Gmail không nói lên cách đăng nhập: trang có mật khẩu riêng thì chưa đụng tới Google.
    if !duong.ma_gui_ve_email {
        return None;
    }
    if tai_khoan_gmail_da_luu(state, email).is_some() {
        return mo_gmail_da_luu(state, kn, duong, email, tu).await;
    }
    mo_gmail_bang_mat_khau(kn, duong, email, bi_mat, tu).await
}

/// Tài khoản Google đã lưu trong w2a có đúng địa chỉ này: (địa chỉ, hồ sơ trình duyệt, đang tạm dừng). Có bản đang dùng thì lấy bản đó.
fn tai_khoan_gmail_da_luu(state: &AppState, email: &str) -> Option<(String, String, bool)> {
    let bang = BangPhanLoaiAi::tai(&state.cau_hinh.data_dir);
    let kho = doc_kho_tai_khoan(&state.cau_hinh, state.bo_giai_ma.as_ref()).ok()?;
    let cac = kho.values().filter_map(Value::as_object).filter_map(|b| {
        let cua_google = chon_duong(&bang, b).is_some_and(|d| d.tien_to == HO_SO_GOOGLE);
        let dia_chi = str_cua(b, "email");
        let dung = str_cua(b, "trang_thai") == super::kho_tk::TRANG_THAI_TAM_DUNG;
        (cua_google && chuan_gmail(dia_chi) == chuan_gmail(email)).then(|| Some((dia_chi.to_owned(), ten_ho_so(HO_SO_GOOGLE, dia_chi)?, dung))).flatten()
    });
    cac.min_by_key(|x| x.2)
}

/// Đọc hộp thư bằng phiên Google có sẵn; không đăng nhập gì vào Google.
async fn mo_gmail_da_luu(state: &AppState, kn: &KetNoi, duong: &Duong, email: &str, tu: i64) -> Option<HopThu> {
    let (dia_chi, ho_so, tam_dung) = tai_khoan_gmail_da_luu(state, email)?;
    // Tạm dừng là không dùng tới phiên đó nữa, kể cả để đọc hộ một mã: người dùng tự nhập mã.
    if tam_dung {
        return None;
    }
    dua_cookie_google(state, kn, &dia_chi, &ho_so).await;
    let mut hop = HopThu::Google { email: dia_chi, ho_so, tu, da_luu: true, cho: None };
    // Đọc thử: hộp thư chưa mở được thì đăng nhập bằng mật khẩu như thường, đừng chờ một mã không ai đọc.
    match hop.hoi(kn, duong.mien_gui_ma).await {
        Ok(_) => Some(hop),
        Err(ma) => {
            tracing::warn!(module = duong.module_chu, %ma, "phiên Google của tài khoản chưa mở được Gmail");
            None
        }
    }
}

/// Trang chỉ nhận mã qua thư, đăng ký bằng Gmail mà w2a chưa có tài khoản Google cùng địa chỉ: mở hộp thư bằng chính email và mật khẩu
/// đang lưu. Trang có mật khẩu riêng thì không bao giờ tới đây: gửi mật khẩu đó cho Google vừa sai vừa làm Google nghi ngờ.
/// Mật khẩu của trang và của hộp thư có thể khác nhau, nên cặp nào Google đã từ chối thì không thử lại, tránh làm khoá hộp thư.
async fn mo_gmail_bang_mat_khau(kn: &KetNoi, duong: &Duong, email: &str, bi_mat: &BiMatDn, tu: i64) -> Option<HopThu> {
    let google = BANG_DUONG.iter().find(|d| d.tien_to == HO_SO_GOOGLE)?;
    if bi_mat.mat_khau.is_empty() || !chuan_gmail(email).ends_with("@gmail.com") {
        return None;
    }
    let ho_so = ten_ho_so(HO_SO_GOOGLE, email)?;
    let _luot_google = khoa_google().lock().await;
    let mut hop = HopThu::Google { email: email.to_owned(), ho_so: ho_so.clone(), tu, da_luu: false, cho: None };
    // Phiên Gmail còn sống thì dùng lại, không gửi mật khẩu lần nữa.
    if hop.hoi(kn, duong.mien_gui_ma).await.is_ok() {
        return Some(hop);
    }
    let dau = crate::kho_web::bam_sha256(format!("{email}\n{}", bi_mat.mat_khau.as_str()).as_bytes());
    if so_mat_khau_hong().contains(&dau) {
        tracing::warn!(module = duong.module_chu, "Google đã từ chối mật khẩu này cho hộp thư, không thử lại");
        return None;
    }
    let than = json!({ "profile": ho_so, "email": email, "password": bi_mat.mat_khau.as_str() });
    let mut tt = goi(kn, reqwest::Method::POST, google.bat_dau, Some(&than)).await;
    drop(than);
    let han = Instant::now() + HAN_MO_HOP_THU;
    let ma_loi = loop {
        match tt.as_ref().map(|v| anh_xa_gmail(google, v, &dau)) {
            Ok(Some(kq)) if kq.thanh_cong => break String::new(),
            // Google đòi tích ô trước khi nhận mật khẩu: trả hộp thư còn khoá, bên gọi mời người dùng tích rồi chờ tiếp.
            Ok(Some(kq)) if kq.ma_loi == "gap_captcha" => {
                if let HopThu::Google { cho, .. } = &mut hop {
                    *cho = Some(dau);
                }
                return Some(hop);
            }
            // Chờ người bấm xác nhận trên điện thoại: còn hạn thì cứ chờ.
            Ok(Some(kq)) if doc_state_tu_json(tt.as_ref().unwrap_or(&Value::Null)) != "need_tap" => break kq.ma_loi,
            Err(ma) => break ma.clone(),
            Ok(_) if Instant::now() >= han => break "het_han".to_owned(),
            Ok(_) => {}
        }
        tokio::time::sleep(Duration::from_secs(2)).await;
        tt = goi(kn, reqwest::Method::GET, &duong_voi_ho_so(google.trang_thai, &ho_so), None).await;
    };
    if ma_loi.is_empty() && hop.hoi(kn, duong.mien_gui_ma).await.is_ok() {
        return Some(hop);
    }
    tracing::warn!(module = duong.module_chu, %ma_loi, "không mở được Gmail bằng mật khẩu đang lưu");
    None
}

/// Dấu của các cặp email và mật khẩu Google đã từ chối.
fn so_mat_khau_hong() -> std::sync::MutexGuard<'static, std::collections::BTreeSet<String>> {
    static SO: Mutex<std::collections::BTreeSet<String>> = Mutex::new(std::collections::BTreeSet::new());
    SO.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Chỉ ghi dấu khi Google xác nhận sai mật khẩu, kể cả sau khi người dùng tích ô.
fn anh_xa_gmail(google: &Duong, phien: &Value, dau: &str) -> Option<KetQuaDn> {
    let kq = anh_xa_phien(google, phien)?;
    if kq.ma_loi == "sai_mat_khau"
        || (doc_state_tu_json(phien) == "failed" && phien["error_code"].is_null() && phien["error"] == "wrong_password")
    {
        so_mat_khau_hong().insert(dau.to_owned());
    }
    Some(kq)
}

/// Nơi đọc mã xác minh gửi về email của tài khoản. Chỉ nhận thư tới sau lúc bắt đầu đăng nhập.
enum HopThu {
    /// Mật khẩu ứng dụng khai ở module đọc mã.
    Imap(crate::module_rust::doc_ma::CanhMa),
    /// Phiên Google ở dịch vụ đăng nhập. `da_luu`: của một tài khoản Google đã lưu, đọc xong thì giữ lại phiên mới cho nó.
    /// `cho`: Google đang đợi người dùng tích ô xác minh, kèm dấu của mật khẩu đang dùng.
    Google { email: String, ho_so: String, tu: i64, da_luu: bool, cho: Option<String> },
}

impl HopThu {
    fn cho_nguoi(&self) -> bool {
        matches!(self, Self::Google { cho: Some(_), .. })
    }

    /// `Ok(true)`: đã vào được Gmail. `Ok(false)`: người dùng chưa làm xong.
    async fn da_mo_khoa(kn: &KetNoi, ho_so: &str, dau: &str) -> Result<bool, String> {
        let Some(google) = BANG_DUONG.iter().find(|d| d.tien_to == HO_SO_GOOGLE) else { return Err("khong_ho_tro".to_owned()) };
        let tt = goi(kn, reqwest::Method::GET, &duong_voi_ho_so(google.trang_thai, ho_so), None).await?;
        match anh_xa_gmail(google, &tt, dau) {
            None => Ok(false),
            Some(kq) if kq.thanh_cong => Ok(true),
            Some(kq) if kq.can_nguoi || kq.cho_2fa => Ok(false),
            Some(kq) => Err(kq.ma_loi),
        }
    }

    async fn hoi(&mut self, kn: &KetNoi, mien: &[&str]) -> Result<Option<String>, String> {
        match self {
            Self::Imap(c) => c.hoi(mien).await,
            Self::Google { ho_so, tu, cho, .. } => {
                if let Some(dau) = cho {
                    if !Self::da_mo_khoa(kn, ho_so, dau).await? {
                        return Ok(None);
                    }
                    *cho = None;
                }
                let duong = format!("/v1/google/{ho_so}/ma-xac-minh");
                match goi(kn, reqwest::Method::POST, &duong, Some(&json!({ "mien": mien, "tu": tu }))).await {
                    Ok(v) => Ok(v["ma"].as_str().filter(|m| !m.is_empty() && m.len() <= 8 && m.bytes().all(|b| b.is_ascii_digit())).map(str::to_owned)),
                    // Trình duyệt đang bận việc khác: nhịp sau hỏi lại.
                    Err(ma) if ma == "dich_vu_ban" || ma == "ho_so_dang_ban" => Ok(None),
                    Err(ma) => Err(ma),
                }
            }
        }
    }

    /// Giữ lại phiên Gmail là việc phụ: hỏng thì chỉ ghi nhật ký, lượt đăng nhập trang đích không vì thế mà thành thất bại.
    async fn dong(self, state: &AppState, kn: &KetNoi) {
        match self {
            Self::Imap(c) => c.dong().await,
            Self::Google { da_luu: false, .. } => {}
            Self::Google { email, ho_so, .. } => {
                let _ = keo_cookie_google(state, kn, GoogleDaMo { email: &email, ho_so: &ho_so }).await;
            }
        }
    }
}

/// Đưa cookie Google mới nhất vào hồ sơ trình duyệt trước khi mở lại. w2a chat bằng chính phiên đó nên cookie đã được Google đổi;
/// hồ sơ còn giữ bản cũ thì Google coi là đã đăng xuất. Không đưa được thì đăng nhập như thường.
async fn dua_cookie_google(state: &AppState, kn: &KetNoi, email: &str, ho_so: &str) {
    luu_phien_doi(state);
    let email = email.trim().to_ascii_lowercase();
    let Some(chuoi) = BANG_DUONG
        .iter()
        .filter(|d| d.kieu == KieuKetQua::CookieGoogle)
        .find_map(|d| doc_tep_module(state, d.module_chu).ok()?.get(COOKIE_TU_DONG)?.get(&email)?.as_str().map(str::to_owned))
    else {
        return;
    };
    let cookies: Map<String, Value> = tach_cookie(&chuoi).into_iter().map(|(k, v)| (k, json!(v))).collect();
    match goi(kn, reqwest::Method::POST, &format!("/v1/google/{ho_so}/cookie-moi"), Some(&json!({ "cookies": cookies }))).await {
        Ok(_) => {
            let ban_dua = cookies.into_iter().filter_map(|(k, v)| Some((k, v.as_str()?.to_owned()))).collect();
            so_cookie_da_dua().insert(ho_so.to_owned(), ban_dua);
        }
        Err(ma) => tracing::warn!(%ma, "chưa đồng bộ được phiên Google vào hồ sơ trình duyệt"),
    }
}

/// Tài khoản Google và hồ sơ đã chọn cùng lúc khi mở trình duyệt.
#[derive(Clone, Copy)]
struct GoogleDaMo<'a> {
    email: &'a str,
    ho_so: &'a str,
}

/// Dịch vụ vừa đóng trình duyệt có thể trả 429 «bận» trong chốc lát: thử lại ngắn.
async fn lay_ket_qua(kn: &KetNoi, duong: &Duong, ho_so: &str) -> Result<Value, String> {
    let url = duong_voi_ho_so(duong.ket_qua, ho_so);
    for _ in 0..2 {
        match goi(kn, reqwest::Method::GET, &url, None).await {
            Err(ma) if ma == "dich_vu_ban" => tokio::time::sleep(Duration::from_secs(1)).await,
            kq => return kq,
        }
    }
    goi(kn, reqwest::Method::GET, &url, None).await
}

/// Lấy cookie Google về sau khi trình duyệt dùng hồ sơ: trình duyệt cũng có thể vừa được đổi cookie.
async fn keo_cookie_google(state: &AppState, kn: &KetNoi, da_mo: GoogleDaMo<'_>) -> Result<(), String> {
    let duong = BANG_DUONG.iter().find(|d| d.kieu == KieuKetQua::CookieGoogle).ok_or("khong_ho_tro")?;
    let email = da_mo.email.trim().to_ascii_lowercase();
    let kq = match lay_ket_qua(kn, duong, da_mo.ho_so).await {
        Ok(v) => luu_ket_qua_kiem_phien(state, duong, duong.module_chu, &email, da_mo.ho_so, &v, Some(da_mo))
            .map_err(str::to_owned),
        Err(ma) => Err(ma),
    };
    // Đồng bộ phụ: hồ sơ không có cookie để kéo, hay tài khoản Google vừa bị xoá, thì vẫn lấy phiên của trang đích.
    if kq.as_ref().is_err_and(|ma| ma == "khong_thay" || ma == TAI_KHOAN_DA_XOA) {
        return Ok(());
    }
    if let Err(ma) = &kq {
        tracing::warn!(%ma, "chưa lấy lại được phiên Google từ hồ sơ trình duyệt");
    }
    kq
}

/// Bản cookie đã đưa vào từng hồ sơ: mốc để biết cookie nào do chính trình duyệt đổi.
fn so_cookie_da_dua() -> std::sync::MutexGuard<'static, HashMap<String, BTreeMap<String, String>>> {
    static S: OnceLock<Mutex<HashMap<String, BTreeMap<String, String>>>> = OnceLock::new();
    S.get_or_init(Mutex::default).lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn tach_cookie(chuoi: &str) -> BTreeMap<String, String> {
    chuoi.split("; ").filter_map(|c| c.split_once('=')).map(|(k, v)| (k.to_owned(), v.to_owned())).collect()
}

/// Cookie sau khi hoà bản trình duyệt vào bản w2a đang dùng. Cùng một phiên thì cookie nào trình duyệt không đổi giữ theo w2a, vì w2a có
/// thể đã được Google đổi trong lúc trình duyệt mở; bản cũ đè lên bản mới là Google coi như đăng xuất.
fn hoa_cookie_google(hien_co: &BTreeMap<String, String>, trinh_duyet: BTreeMap<String, String>, da_dua: Option<&BTreeMap<String, String>>) -> BTreeMap<String, String> {
    let psid = "__Secure-1PSID";
    match da_dua {
        Some(goc) if hien_co.get(psid).is_some_and(|p| trinh_duyet.get(psid) == Some(p) && goc.get(psid) == Some(p)) => {
            hop_nhat_cookie_khong_ghi_de_cu(hien_co, &trinh_duyet, Some(goc))
        }
        _ => trinh_duyet,
    }
}

/// Khi dịch vụ báo thành công: lấy kết quả (cookie/phiên/token), lưu, rồi báo. Báo xong mà không lưu được = thất bại.
async fn hoan_tat(
    state: &AppState,
    kn: &KetNoi,
    duong: &Duong,
    ban_ghi: &Map<String, Value>,
    ho_so: &str,
    kq: KetQuaDn,
) -> KetQuaDn {
    if !kq.thanh_cong {
        return kq;
    }
    // Đường hỏi tiến độ không giữ bí mật của lượt mở: kiểm lại liên kết trước khi nhận phiên.
    let dnh = if duong.nho_google() {
        let Some(dnh) = tai_khoan_google(state, &BangPhanLoaiAi::tai(&state.cau_hinh.data_dir), ban_ghi) else {
            return KetQuaDn::loi("thieu_tai_khoan_nho");
        };
        if ho_so_google(str_cua(&dnh, "email")).as_deref() != Some(ho_so) {
            return KetQuaDn::loi(PHIEN_CUA_TAI_KHOAN_KHAC);
        }
        Some(dnh)
    } else {
        None
    };
    let google = dnh.as_ref().map(|b| GoogleDaMo { email: str_cua(b, "email"), ho_so });
    hoan_tat_da_mo(state, kn, duong, ban_ghi, ho_so, google, kq).await
}

async fn hoan_tat_da_mo(
    state: &AppState,
    kn: &KetNoi,
    duong: &Duong,
    ban_ghi: &Map<String, Value>,
    ho_so: &str,
    google: Option<GoogleDaMo<'_>>,
    kq: KetQuaDn,
) -> KetQuaDn {
    if !kq.thanh_cong {
        return kq;
    }
    if let Some(da_mo) = google {
        if da_mo.ho_so != ho_so {
            return KetQuaDn::loi(PHIEN_CUA_TAI_KHOAN_KHAC);
        }
        if let Err(ma) = keo_cookie_google(state, kn, da_mo).await {
            return KetQuaDn::loi(&ma);
        }
    }
    if duong.chi_noi_ai && nha_lien_ket(state, &BangPhanLoaiAi::tai(&state.cau_hinh.data_dir), ban_ghi).is_some() {
        let email = str_cua(ban_ghi, "email").trim().to_ascii_lowercase();
        return noi_ai(state, ban_ghi, &email, Some(String::new()), None).await;
    }
    let mut du_lieu = match lay_ket_qua(kn, duong, ho_so).await {
        Ok(v) => v,
        Err(ma) => return ket_qua_tu_ma_http(&ma),
    };
    let email = str_cua(ban_ghi, "email").trim().to_ascii_lowercase();
    let chu = str_cua(ban_ghi, "module_id").trim();
    // Địa chỉ quay về chứa mã dùng một lần: tách ra trước khi lưu phiên.
    let mut lay = |k: &str| match du_lieu.as_object_mut().and_then(|m| m.remove(k)) {
        Some(Value::String(s)) if !s.is_empty() => Some(s),
        _ => None,
    };
    let (ve, loi_noi) = (lay("lien_ket_callback"), lay("lien_ket_loi"));
    match luu_ket_qua(state, duong, chu, &email, ho_so, &du_lieu) {
        // Dịch vụ không trả gì về việc nối nghĩa là lượt này không được nhờ nối.
        Ok(()) if duong.noi_ai && !(duong.noi_tu_chon() && ve.is_none() && loi_noi.is_none()) => {
            let kq = noi_ai(state, ban_ghi, &email, ve, loi_noi).await;
            // Phiên Google tự nó đã dùng để chat được, ChatGPT thì nối là việc riêng: nối hỏng vẫn là đăng nhập xong, kèm lý do.
            if (duong.kieu == KieuKetQua::CookieGoogle || duong.noi_tu_chon()) && !kq.thanh_cong {
                return KetQuaDn { huong_dan: kq.huong_dan, ..KetQuaDn::thanh_cong() };
            }
            kq
        }
        Ok(()) => KetQuaDn::thanh_cong(),
        Err(ma) => KetQuaDn {
            ma_loi: ma.to_owned(),
            huong_dan: if ma == TAI_KHOAN_DA_XOA {
                "Tài khoản đã bị xoá trong lúc đăng nhập nên không lưu phiên."
            } else if ma == "cookie_chua_du" {
                "Dịch vụ máy đăng nhập mới xuất được cookie PSID/PSIDTS, chưa đủ bộ cookie Google — cần cập nhật dịch vụ máy đăng nhập lên bản xuất đủ cookie."
            } else {
                "Đăng nhập xong nhưng chưa lưu được phiên hoặc phiên không dùng được — bấm đăng nhập lại; nếu vẫn lỗi, cần người kiểm tra."
            }
            .to_owned(),
            can_nguoi: ma == "phien_chet",
            chot: ma == "phien_chet",
            ..KetQuaDn::default()
        },
    }
}

/// Mã dịch vụ đăng nhập báo khi nhà cung cấp đòi số điện thoại.
const CAN_SO_DIEN_THOAI: &str = "can_so_dien_thoai";

/// Nối tài khoản vừa đăng nhập với nhà cung cấp AI cùng nhóm. Có phiên web mà chưa gọi được AI thì chưa phải là xong.
async fn noi_ai(state: &AppState, ban_ghi: &Map<String, Value>, email: &str, ve: Option<String>, loi: Option<String>) -> KetQuaDn {
    let bang = BangPhanLoaiAi::tai(&state.cau_hinh.data_dir);
    let ncc = nha_lien_ket(state, &bang, ban_ghi);
    let Some(lk) = ncc.as_ref().and_then(|n| n.lien_ket()) else {
        return KetQuaDn::thanh_cong();
    };
    if lk.dung_duoc(email) == Some(true) {
        return KetQuaDn::thanh_cong();
    }
    let kq = match ve {
        Some(url) => lk.nhan_dang_nhap(email, &url).await,
        None => Err(loi.unwrap_or_else(|| "đã đủ số tài khoản, hoặc dịch vụ đăng nhập là bản cũ".to_owned())),
    };
    match kq {
        Ok(()) => KetQuaDn::thanh_cong(),
        Err(ma) if ma == CAN_SO_DIEN_THOAI => KetQuaDn::can_nguoi(
            CAN_SO_DIEN_THOAI,
            &format!("Đăng nhập được, nhưng nhà cung cấp đòi gắn số điện thoại vào tài khoản trước khi cho {} dùng.", ncc.as_ref().map_or("AI", |n| n.ten())),
        )
        .chot(),
        Err(ly_do) => {
            tracing::warn!(%ly_do, "đăng nhập được nhưng chưa nối được với nhà cung cấp AI");
            let tin = format!("Đã đăng nhập nhưng chưa dùng được để gọi AI: {ly_do}. Có thể thử lại bằng «Đăng nhập tự động» hoặc dùng nút liên kết.");
            KetQuaDn::can_nguoi("chua_noi_ai", &tin).chot()
        }
    }
}

// ── Lưu kết quả ──────────────────────────────────────────────────────────────

/// Đường đọc lại phiên ChatGPT đang mở sẵn trong hồ sơ; không nhập gì, không phải một lượt đăng nhập.
const DOC_LAI_JWT: &str = "/v1/chatgpt/{ho_so}/refresh-jwt?ngan_sach=28";

/// Lấy khoá phiên mới từ hồ sơ trình duyệt mà lượt đăng nhập trước đã để lại. Chỉ nhận khoá của đúng người dùng cũ và có hạn xa hơn.
pub(super) async fn doc_lai_phien(state: &AppState, id: &str, ban_ghi: &Map<String, Value>) -> Result<(), String> {
    let bang = BangPhanLoaiAi::tai(&state.cau_hinh.data_dir);
    let duong = chon_duong(&bang, ban_ghi).filter(|d| d.kieu == KieuKetQua::TokenJwt).ok_or("khong_co_duong")?;
    let chu = str_cua(ban_ghi, "module_id").trim();
    let email = str_cua(ban_ghi, "email").trim().to_ascii_lowercase();
    let _giu = DangChay::giu(id).ok_or("dang_chay")?;
    let _google = duong.qua_google.then(|| khoa_google().try_lock()).transpose().map_err(|_| "dang_chay")?;
    let cu = Value::Object(doc_tep_module(state, chu)?)["phien_dang_nhap_tu_dong"][email.as_str()].clone();
    // Phiên dán tay, hoặc tài khoản vừa đổi cách đăng nhập: hồ sơ hiện tại không phải nơi phiên này được tạo ra.
    let ho_so = ho_so_cua(state, &bang, duong, ban_ghi).filter(|h| cu["ho_so"] == h.as_str()).ok_or("khong_co_ho_so")?;
    let kn = ket_noi(state).await.map_err(|k| k.ma_loi)?;
    let v = goi(&kn, reqwest::Method::GET, &duong_voi_ho_so(DOC_LAI_JWT, &ho_so), None).await?;
    let Some(moi) = v["access_token"].as_str().filter(|_| v["ok"] == true) else {
        return Err(lam_sach_ma_loi_ngan(v["ma_loi"].as_str().unwrap_or(""), "phan_hoi_dv_khong_hop_le"));
    };
    let (truoc, sau) = (claims(cu["du_lieu"]["access_token"].as_str().unwrap_or("")), claims(moi));
    if !sau["sub"].is_string() || sau["sub"] != truoc["sub"] {
        return Err("phien_cua_nguoi_khac".into());
    }
    if sau["exp"].as_i64() <= truoc["exp"].as_i64() {
        return Err("phien_chua_doi".into());
    }
    let mut du_lieu = cu["du_lieu"].clone();
    du_lieu["access_token"] = json!(moi);
    Ok(luu_ket_qua(state, duong, chu, &email, &ho_so, &du_lieu)?)
}

/// Phiên đã gỡ khỏi nhà cung cấp nhưng chưa ghi được xuống đĩa.
type SoChoXoa = HashMap<(std::path::PathBuf, String), HashSet<String>>;

fn so_cho_xoa() -> std::sync::MutexGuard<'static, SoChoXoa> {
    static SO: OnceLock<Mutex<SoChoXoa>> = OnceLock::new();
    SO.get_or_init(Mutex::default).lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

pub(super) fn doc_tep_module(state: &AppState, id: &str) -> Result<Map<String, Value>, &'static str> {
    let mut m = match kho::doc_bi_mat_module_json(&state.cau_hinh, id, state.bo_giai_ma.as_ref()) {
        Ok(Some(Value::Object(m))) => m,
        Ok(None) => Map::new(),
        Ok(Some(_)) | Err(_) => return Err("kho_bi_mat_hong"),
    };
    if let Some(ds) = so_cho_xoa().get(&(state.cau_hinh.data_dir.clone(), id.to_owned())) {
        for email in ds {
            if m.get(COOKIE_TU_DONG).is_some_and(|t| t.get(email).is_some()) {
                thay_cookie_google(&mut m, email, None)?;
            }
            if let Some(t) = m.get_mut("phien_dang_nhap_tu_dong").and_then(Value::as_object_mut) {
                t.remove(email);
            }
        }
    }
    Ok(m)
}

#[cfg(test)]
std::thread_local! {
    pub(super) static GHI_PHIEN_HONG: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

fn ghi_tep_module(state: &AppState, id: &str, m: Map<String, Value>) -> Result<(), &'static str> {
    #[cfg(test)]
    if GHI_PHIEN_HONG.with(|hong| hong.replace(false)) {
        return Err("khong_luu_duoc");
    }
    kho::ghi_tep_bi_mat_json(&state.cau_hinh, &format!("bi_mat/{id}.json"), &Value::Object(m))
        .map_err(|_| "khong_luu_duoc")?;
    so_cho_xoa().remove(&(state.cau_hinh.data_dir.clone(), id.to_owned()));
    Ok(())
}

/// Cookie Google của đăng nhập tự động, email → chuỗi cookie. Mỗi chuỗi cũng nằm trong `cookies` cho bản Python đọc.
const COOKIE_TU_DONG: &str = "cookie_dang_nhap_tu_dong";

/// Thay (hoặc bỏ, khi `None`) cookie của đúng tài khoản này; không đụng cookie dán tay.
fn thay_cookie_google(m: &mut Map<String, Value>, email: &str, moi: Option<&str>) -> Result<(), &'static str> {
    let mut theo_email = m.get(COOKIE_TU_DONG).and_then(Value::as_object).cloned().unwrap_or_default();
    let mut ds = m.get("cookies").and_then(Value::as_array).cloned().unwrap_or_default();
    if let Some(cu) = theo_email.remove(email) {
        ds.retain(|x| *x != cu);
    }
    if let Some(moi) = moi {
        if ds.len() >= TOI_DA_COOKIE_GEMINI {
            tracing::warn!("Cookie Google đã đủ trần, không lưu thêm phiên tự động");
            return Err("khong_luu_duoc");
        }
        ds.push(json!(moi));
        theo_email.insert(email.to_owned(), json!(moi));
    }
    m.insert("cookies".to_owned(), Value::Array(ds));
    m.insert(COOKIE_TU_DONG.to_owned(), Value::Object(theo_email));
    Ok(())
}

/// Một lượt đọc-sửa-ghi-nạp phiên tại một thời điểm: hai lượt chồng nhau thì lượt sau xoá mất phiên của lượt trước.
fn khoa_kho_phien() -> std::sync::MutexGuard<'static, ()> {
    static K: Mutex<()> = Mutex::new(());
    K.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Ghi cookie đã xoay vòng của các tài khoản đang chạy xuống đĩa, để khởi động lại vẫn còn phiên sống.
pub(super) fn luu_phien_doi(state: &AppState) {
    for ncc in state.nha_cung_cap.tat_ca() {
        let _giu = khoa_kho_phien();
        let doi = ncc.phien_doi();
        if doi.is_empty() {
            continue;
        }
        let kq = doc_tep_module(state, ncc.id()).and_then(|mut m| {
            for (email, chuoi) in &doi {
                // Tài khoản vừa bị xoá khỏi đĩa thì không ghi lại.
                if let Some(c) = chuoi.as_str().filter(|c| c.len() <= TRAN_COOKIE_BYTE)
                    && m.get(COOKIE_TU_DONG).is_some_and(|t| t.get(email).is_some())
                {
                    thay_cookie_google(&mut m, email, Some(c))?;
                }
            }
            let theo_email = m.get(COOKIE_TU_DONG).and_then(Value::as_object).cloned().unwrap_or_default();
            ghi_tep_module(state, ncc.id(), m)?;
            ncc.nap_phien(&theo_email);
            Ok(())
        });
        if let Err(ma) = kq {
            tracing::warn!(module = ncc.id(), %ma, "không lưu được cookie đã xoay vòng");
        }
    }
}

/// Người dùng tự đăng nhập hay tự dán thì có thể nhầm tài khoản: cùng mã người dùng hoặc cùng phiên với tài khoản khác là nhầm.
fn cung_nguoi_voi_tai_khoan_khac(tat_ca: &Map<String, Value>, email: &str, phien: &Map<String, Value>) -> bool {
    let trung = |cu: &Value, ten: &str| {
        phien.get("cookies").and_then(|c| c[ten].as_str()).is_some_and(|m| !m.is_empty() && cu["du_lieu"]["cookies"][ten] == m)
    };
    tat_ca.iter().any(|(e, cu)| e != email && (trung(cu, "x-userid") || trung(cu, "sso")))
}

fn ma_nguoi_da_biet(state: &AppState, email: &str) -> Option<String> {
    state.nha_cung_cap.tat_ca().iter().find_map(|n| n.ma_nguoi(email))
}

/// Phiên thiếu mã người dùng thì điền mã mà cửa khác của cùng email đang giữ. Nhà cung cấp đối chiếu mã với phiên lúc thử,
/// nên phiên của người khác bị từ chối chứ không được nhận nhầm.
pub(super) fn ma_nguoi_con_thieu(state: &AppState, chu: &str, email: &str, da_co: bool) -> Option<String> {
    if da_co || !co_cua_web_rieng(chu) { None } else { ma_nguoi_da_biet(state, email) }
}

/// Phiên có mã người dùng thì so với mã mà cửa khác của các tài khoản đã lưu đang giữ: khác mã của `email`, hoặc trùng mã của email khác.
fn khac_nguoi_o_cua_khac(state: &AppState, kho: &Map<String, Value>, email: &str, phien: &Map<String, Value>) -> bool {
    let Some(ma) = phien.get("cookies").and_then(|c| c["x-userid"].as_str()).filter(|m| !m.is_empty()) else { return false };
    if let Some(cua_minh) = ma_nguoi_da_biet(state, email) {
        return cua_minh != ma;
    }
    let khac: std::collections::BTreeSet<String> = kho.values().filter_map(|b| b["email"].as_str()).map(|e| e.trim().to_ascii_lowercase()).filter(|e| e != email).collect();
    khac.iter().any(|e| ma_nguoi_da_biet(state, e).as_deref() == Some(ma))
}

/// Phiên vừa nhận đã đối chiếu được với danh tính đã biết của `email`. `false`: người dùng phải tự chắc mình vào đúng tài khoản.
pub(super) fn da_doi_chieu_nguoi(state: &AppState, email: &str, du_lieu: &Value) -> bool {
    du_lieu["cookies"]["x-userid"].as_str().is_some_and(|ma| ma_nguoi_da_biet(state, email).as_deref() == Some(ma))
}

/// Lưu kết quả đăng nhập đúng nơi nhà cung cấp/ module đọc. Không bao giờ ghi bí mật vào log.
fn luu_ket_qua(
    state: &AppState,
    duong: &Duong,
    chu: &str,
    email: &str,
    ho_so: &str,
    du_lieu: &Value,
) -> Result<(), &'static str> {
    luu_ket_qua_kiem_phien(state, duong, chu, email, ho_so, du_lieu, None)
}

fn luu_ket_qua_kiem_phien(
    state: &AppState,
    duong: &Duong,
    chu: &str,
    email: &str,
    ho_so: &str,
    du_lieu: &Value,
    google_da_mo: Option<GoogleDaMo<'_>>,
) -> Result<(), &'static str> {
    if !chon_model_rs::thuan::id_hop_le(chu) {
        return Err("khong_luu_duoc");
    }
    if duong.kieu == KieuKetQua::CookieGoogle {
        luu_phien_doi(state);
    }
    let _giu = khoa_kho_phien();
    // Đọc lại TRONG khoá: bên xoá gỡ bản ghi trước rồi mới lấy khoá này để xoá phiên, nên không lọt kẽ nào.
    let kho = doc_kho_tai_khoan(&state.cau_hinh, state.bo_giai_ma.as_ref()).map_err(|_| "kho_tai_khoan_hong")?;
    let con = kho.values().filter_map(Value::as_object).any(|b| {
        str_cua(b, "module_id").trim() == chu && str_cua(b, "email").trim().eq_ignore_ascii_case(email)
    });
    if !con {
        return Err(TAI_KHOAN_DA_XOA);
    }
    match duong.kieu {
        KieuKetQua::CookieGoogle => {
            let mut m = doc_tep_module(state, chu)?;
            let (_psid, _ts, cookies) = trich_cookies_tu_json(du_lieu).ok_or("thieu_cookie_psid")?;
            // Google đòi đủ header Cookie; chỉ PSID/PSIDTS thì nhà cung cấp Gemini không dùng được: đừng báo thành công giả.
            if chi_co_psid_va_psidts(&cookies) {
                return Err("cookie_chua_du");
            }
            let hien_co = m.get(COOKIE_TU_DONG).and_then(|t| t.get(email)).and_then(Value::as_str).map(tach_cookie).unwrap_or_default();
            let gmail = chuan_gmail(email);
            let cung_hop_thu = |e: &str| e.trim().eq_ignore_ascii_case(email)
                || (gmail.ends_with("@gmail.com") && chuan_gmail(e) == gmail);
            let email_phien = du_lieu["email"].as_str().map(str::trim).filter(|e| !e.is_empty());
            if email_phien.is_some_and(|e| !cung_hop_thu(e)) {
                return Err(PHIEN_CUA_TAI_KHOAN_KHAC);
            }
            // PSID đang nằm ở hộp thư khác là phiên của người đó, kể cả khi hồ sơ do chính lượt này mở.
            if let Some(psid_moi) = cookies.get("__Secure-1PSID")
                && m.get(COOKIE_TU_DONG).and_then(Value::as_object).is_some_and(|theo_email| {
                    theo_email.iter().any(|(e, chuoi)| {
                        !cung_hop_thu(e)
                            && chuoi.as_str().is_some_and(|c| tach_cookie(c).get("__Secure-1PSID") == Some(psid_moi))
                    })
                })
            {
                return Err(PHIEN_CUA_TAI_KHOAN_KHAC);
            }
            // Google có thể đổi PSID mà không trả email: giữ đúng cặp đã chọn lúc mở.
            if let Some(da_mo) = google_da_mo
                && (da_mo.ho_so != ho_so || !da_mo.email.trim().eq_ignore_ascii_case(email))
            {
                return Err(PHIEN_CUA_TAI_KHOAN_KHAC);
            }
            let da_dua = so_cookie_da_dua().remove(ho_so);
            let cookies = hoa_cookie_google(&hien_co, cookies, da_dua.as_ref());
            let chuoi = cookies
                .iter()
                .map(|(k, v)| format!("{k}={v}"))
                .collect::<Vec<_>>()
                .join("; ");
            if chuoi.is_empty() || chuoi.len() > TRAN_COOKIE_BYTE {
                return Err("cookie_khong_hop_le");
            }
            thay_cookie_google(&mut m, email, Some(&chuoi))?;
            let theo_email = m[COOKIE_TU_DONG].as_object().cloned().unwrap_or_default();
            ghi_tep_module(state, chu, m)?;
            // Nạp nóng để dùng được ngay, kể cả khi nhà cung cấp đang ẩn vì chưa có tài khoản nào.
            state.nha_cung_cap.nap_phien(chu, &theo_email);
            Ok(())
        }
        KieuKetQua::PhienWeb(_) | KieuKetQua::TokenJwt => {
            let mut phien = match du_lieu {
                Value::Object(o) => o.clone(),
                _ => return Err("phien_rong"),
            };
            phien.remove("ok");
            if duong.kieu == KieuKetQua::TokenJwt {
                let token = phien
                    .get("access_token")
                    .and_then(Value::as_str)
                    .filter(|t| !t.is_empty())
                    .ok_or("khong_lay_duoc_jwt")?;
                // Token hết hạn thì phiên đã chết: không báo thành công giả.
                if claims(token)["exp"].as_i64().is_some_and(|h| h <= unix_now_secs()) {
                    return Err("phien_chet");
                }
            } else if let KieuKetQua::PhienWeb(truong) = duong.kieu
                && !phien.get(truong).is_some_and(|v| match v {
                    Value::String(s) => !s.is_empty(),
                    Value::Object(o) => !o.is_empty(),
                    _ => false,
                })
            {
                return Err("phien_rong");
            }
            let tho = serde_json::to_vec(&phien).map_err(|_| "khong_luu_duoc")?;
            if tho.len() > TRAN_DU_LIEU_PHIEN_BYTE {
                return Err("phien_qua_lon");
            }
            let mut m = doc_tep_module(state, chu)?;
            let mut tat_ca = m
                .get("phien_dang_nhap_tu_dong")
                .and_then(Value::as_object)
                .cloned()
                .unwrap_or_default();
            if duong.chi_noi_ai && (cung_nguoi_voi_tai_khoan_khac(&tat_ca, email, &phien) || khac_nguoi_o_cua_khac(state, &kho, email, &phien)) {
                return Err(PHIEN_CUA_TAI_KHOAN_KHAC);
            }
            let luc = unix_now_secs();
            // Lần đăng nhập ĐẦU giữ thứ tự tài khoản: đăng nhập lại không đẩy tài khoản xuống cuối bể.
            let luc_dau = tat_ca.get(email).and_then(|p| p["luc_dau"].as_i64().or_else(|| p["luc"].as_i64())).unwrap_or(luc);
            tat_ca.insert(
                email.to_owned(),
                json!({ "ho_so": ho_so, "luc": luc, "luc_dau": luc_dau, "du_lieu": Value::Object(phien) }),
            );
            m.insert("phien_dang_nhap_tu_dong".to_owned(), Value::Object(tat_ca.clone()));
            ghi_tep_module(state, chu, m)?;
            state.nha_cung_cap.nap_phien(chu, &tat_ca);
            Ok(())
        }
    }
}

/// Đường đăng nhập của module mà phiên là bộ cookie, nên người dùng dán cookie của mình vào cũng dùng được.
fn duong_cookie(chu: &str) -> Option<&'static Duong> {
    BANG_DUONG.iter().find(|d| d.module_chu == chu && d.kieu == KieuKetQua::PhienWeb("cookies"))
}

pub(crate) fn nhan_phien_web(chu: &str) -> bool {
    duong_cookie(chu).is_some()
}

/// Cửa web riêng của module chỉ nối AI khi đăng nhập.
pub(super) fn co_cua_web_rieng(chu: &str) -> bool {
    BANG_DUONG.iter().any(|d| d.module_chu == chu && d.chi_noi_ai && d.kieu == KieuKetQua::PhienWeb("cookies"))
}

/// Chỉ lấy email có phiên, không giữ nội dung phiên trong danh sách.
pub(super) fn email_co_phien_web(state: &AppState, chu: &str) -> Result<HashSet<String>, &'static str> {
    let m = doc_tep_module(state, chu)?;
    Ok(m.get("phien_dang_nhap_tu_dong")
        .and_then(Value::as_object)
        .into_iter()
        .flat_map(|ds| ds.iter())
        .filter(|(_, p)| p["du_lieu"]["cookies"].as_object().is_some_and(|c| !c.is_empty()))
        .map(|(email, _)| email.trim().to_ascii_lowercase())
        .collect())
}

/// Lưu phiên người dùng dán cho `email`, cùng chỗ và cùng dạng với phiên do máy đăng nhập lấy về.
pub(crate) fn luu_phien_web(state: &AppState, chu: &str, email: &str, cookie: &str) -> Result<(), &'static str> {
    let duong = duong_cookie(chu).ok_or("khong_luu_duoc")?;
    luu_ket_qua(state, duong, chu, email, "", &json!({"cookies": crate::gemini_web::luong_moi::tach_tat_ca_cookie(cookie)}))
}

/// Phiên người dùng tự đăng nhập ở hồ sơ `ho_so`; tên hồ sơ lưu kèm là dấu để lần sau máy tự làm mới.
pub(super) fn luu_phien_tay(state: &AppState, chu: &str, email: &str, ho_so: &str, du_lieu: &Value) -> Result<(), &'static str> {
    let duong = duong_cookie(chu).ok_or("khong_luu_duoc")?;
    luu_ket_qua(state, duong, chu, email, ho_so, du_lieu)
}

fn la_ho_so_tay(phien: &Value) -> bool {
    phien["ho_so"].as_str().and_then(|h| h.strip_prefix(HO_SO_TAY)).is_some_and(|c| c.starts_with('-'))
}

/// Phiên của tài khoản này do người dùng tự đăng nhập ở máy đăng nhập, nên làm mới được không cần người.
pub(super) fn da_dang_nhap_tay(state: &AppState, chu: &str, email: &str) -> bool {
    let email = email.trim().to_ascii_lowercase();
    doc_tep_module(state, chu).is_ok_and(|m| m.get("phien_dang_nhap_tu_dong").is_some_and(|t| la_ho_so_tay(&t[&email])))
}

/// Hồ sơ không còn tự làm mới được: bỏ dấu để thôi thử tới khi người dùng đăng nhập lại.
pub(super) fn bo_dau_ho_so_tay(state: &AppState, chu: &str, email: &str) -> Result<(), &'static str> {
    let _giu = khoa_kho_phien();
    let mut m = doc_tep_module(state, chu)?;
    let email = email.trim().to_ascii_lowercase();
    let Some(p) = m.get_mut("phien_dang_nhap_tu_dong").and_then(|t| t.get_mut(&email)) else { return Ok(()) };
    p["ho_so"] = json!("");
    ghi_tep_module(state, chu, m)
}

/// Xoá phiên đăng nhập tự động của tài khoản khỏi đĩa và khỏi nhà cung cấp đang chạy.
pub(crate) fn xoa_phien(state: &AppState, chu: &str, email: &str) -> Result<(), &'static str> {
    let email = email.trim().to_ascii_lowercase();
    if !module_dang_nhap_tu_dong_duoc(chu) {
        return Ok(());
    }
    let _giu = khoa_kho_phien();
    let mut m = doc_tep_module(state, chu)?;
    // Lần trước ghi hỏng: bản vừa đọc đã lọc phiên chờ xoá, phải ghi lại xuống đĩa.
    if so_cho_xoa().get(&(state.cau_hinh.data_dir.clone(), chu.to_owned())).is_some_and(|ds| ds.contains(&email)) {
        return ghi_tep_module(state, chu, m);
    }
    if m.get(COOKIE_TU_DONG).is_some_and(|t| t.get(&email).is_some()) {
        thay_cookie_google(&mut m, &email, None)?;
        state.nha_cung_cap.nap_phien(chu, m[COOKIE_TU_DONG].as_object().unwrap_or(&Map::new()));
    } else {
        let Some(tat_ca) = m.get_mut("phien_dang_nhap_tu_dong").and_then(Value::as_object_mut) else { return Ok(()) };
        if tat_ca.remove(&email).is_none() {
            return Ok(());
        }
        // Gỡ khỏi nhà cung cấp trước: ghi đĩa hỏng thì phiên của tài khoản đã xoá cũng thôi được dùng ngay.
        state.nha_cung_cap.nap_phien(chu, tat_ca);
    }
    ghi_tep_module(state, chu, m).inspect_err(|_| {
        so_cho_xoa().entry((state.cau_hinh.data_dir.clone(), chu.to_owned())).or_default().insert(email);
    })
}

#[cfg(test)]
std::thread_local! {
    pub(super) static SAU_DOC_SO: std::cell::RefCell<Option<Box<dyn FnOnce()>>> = const { std::cell::RefCell::new(None) };
    pub(super) static CHO_KHOA_SO: std::cell::RefCell<Option<Box<dyn FnOnce()>>> = const { std::cell::RefCell::new(None) };
}

pub(super) fn khoa_so_ket_qua() -> std::sync::MutexGuard<'static, ()> {
    static KHOA_SO: Mutex<()> = Mutex::new(());
    #[cfg(test)]
    CHO_KHOA_SO.with(|moc| {
        if let Some(bao) = moc.borrow_mut().take()
            && matches!(KHOA_SO.try_lock(), Err(std::sync::TryLockError::WouldBlock))
        {
            bao();
        }
    });
    KHOA_SO.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Ghi kết quả vào sổ để giao diện hiện «đã đăng nhập/lỗi/cần xử lý». Lỗi ghi sổ không làm hỏng kết quả.
pub(crate) fn ghi_so_ket_qua(state: &AppState, id: &str, kq: &KetQuaDn) {
    // Đọc-sửa-ghi cả sổ dưới một khoá: hai tài khoản xong cùng lúc không ghi đè kết quả của nhau.
    let _khoa_so = khoa_so_ket_qua();
    let (loai, ma, co_phien) = if kq.thanh_cong {
        ("thanh_cong", String::new(), json!(true))
    } else if kq.can_nguoi || kq.cho_2fa {
        (
            "can_nguoi",
            lam_sach_ma_loi_ngan(&kq.ma_loi, "can_nguoi"),
            Value::Null,
        )
    } else {
        (
            "that_bai",
            lam_sach_ma_loi_ngan(&kq.ma_loi, "dang_nhap_that_bai"),
            json!(false),
        )
    };
    let mut map = match kho::doc_tep_bi_mat_rel_json(
        &state.cau_hinh,
        REL_KET_QUA_DANG_NHAP,
        state.bo_giai_ma.as_ref(),
    ) {
        Ok(Some(Value::Object(m))) => m,
        Ok(None) => Map::new(),
        Ok(Some(_)) | Err(_) => {
            tracing::warn!("Không đọc được sổ kết quả đăng nhập");
            return;
        }
    };
    #[cfg(test)]
    SAU_DOC_SO.with(|cho| {
        if let Some(cho) = cho.borrow_mut().take() {
            cho();
        }
    });
    map.insert(
        id.to_owned(),
        json!({
            "ket_qua": loai,
            "ma_loi": ma,
            "luc": unix_now_secs(),
            "co_phien": co_phien,
            "phien_het_han": false,
        }),
    );
    if kho::ghi_tep_bi_mat_rel_json(
        &state.cau_hinh,
        REL_KET_QUA_DANG_NHAP,
        &Value::Object(map),
        false,
    )
    .is_err()
    {
        tracing::warn!("Không ghi được sổ kết quả đăng nhập");
    }
}

// ── Mã 2FA và tiến độ ────────────────────────────────────────────────────────

/// Gửi mã 2FA (6–8 chữ số) cho lượt đang chờ mã.
pub(crate) async fn gui_ma_2fa(
    state: &AppState,
    ban_ghi: &Map<String, Value>,
    ma: &str,
) -> Result<Value, KetQuaDn> {
    let bang = BangPhanLoaiAi::tai(&state.cau_hinh.data_dir);
    let Some(duong) = chon_duong(&bang, ban_ghi) else {
        return Err(KetQuaDn::loi("khong_ho_tro"));
    };
    let ma = ma.trim();
    if !(6_usize..=8_usize).contains(&ma.len()) || !ma.bytes().all(|b| b.is_ascii_digit()) {
        return Ok(json!({"thanh_cong": false, "ma_loi": "ma_2fa_sai_dinh_dang", "huong_dan": ""}));
    }
    let Some(ho_so) = ho_so_cua(state, &bang, duong, ban_ghi) else {
        return Err(KetQuaDn::loi("tham_so_khong_hop_le"));
    };
    let kn = ket_noi(state).await?;
    let than = json!({ "code": ma });
    let kq = goi(&kn, reqwest::Method::POST, &duong_voi_ho_so(duong.ma_2fa, &ho_so), Some(&than)).await;
    drop(than);
    match kq {
        Ok(_) => Ok(json!({"thanh_cong": true, "ma_loi": "", "huong_dan": ""})),
        // 409 của dịch vụ = phiên không còn ở trạng thái cần mã.
        Err(ma_http) if ma_http == "ho_so_dang_ban" => Ok(json!({
            "thanh_cong": false,
            "ma_loi": "khong_cho_2fa",
            "huong_dan": "Phiên không còn chờ mã 2FA — đăng nhập lại.",
        })),
        Err(ma_http) => Err(ket_qua_tu_ma_http(&ma_http)),
    }
}

fn co_trong_so(state: &AppState, id: &str) -> bool {
    matches!(
        kho::doc_tep_bi_mat_rel_json(&state.cau_hinh, REL_KET_QUA_DANG_NHAP, state.bo_giai_ma.as_ref()),
        Ok(Some(v)) if v[id].is_object()
    )
}

pub(super) fn da_ghi_thanh_cong(state: &AppState, id: &str) -> bool {
    matches!(
        kho::doc_tep_bi_mat_rel_json(&state.cau_hinh, REL_KET_QUA_DANG_NHAP, state.bo_giai_ma.as_ref()),
        Ok(Some(v)) if v[id]["ket_qua"] == "thanh_cong"
    )
}

/// Người dùng tự liên kết xong. Nơi mà nối AI chính là đăng nhập thì ghi sổ và gỡ chốt «cần người» như một lượt đăng nhập
/// thành công; nơi hai việc tách nhau (ChatGPT, Google) thì giữ nguyên trạng thái đăng nhập.
pub(super) fn ghi_lien_ket_xong(state: &AppState, bang: &BangPhanLoaiAi, id: &str, ban_ghi: &Map<String, Value>) {
    if chon_duong(bang, ban_ghi).is_some_and(|d| d.chi_noi_ai) && !da_ghi_thanh_cong(state, id) {
        ghi_so_ket_qua(state, id, &KetQuaDn::thanh_cong());
        xoa_can_nguoi_theo_khoa(state, id);
    }
}

/// Dịch vụ báo xong ở một lượt không còn ai chờ (vừa nhập mã 2FA, hoặc quá hạn chờ): lấy và lưu phiên ở nền, mỗi lượt một
/// lần dù hỏi nhiều lần hay mở hai tab. `None` = chưa xong, lần hỏi sau sẽ có.
async fn luu_luot_nen(state: &AppState, kn: KetNoi, duong: &'static Duong, ban_ghi: &Map<String, Value>, id: &str, ho_so: &str) -> Option<KetQuaDn> {
    if let Some(kq) = so_vua_xong().get(id).filter(|k| k.ma_loi != "tam_dung").cloned() {
        return Some(kq);
    }
    if da_ghi_thanh_cong(state, id) {
        return Some(KetQuaDn::thanh_cong());
    }
    let giu = DangChay::giu(id)?;
    let (state, ban_ghi, id, ho_so) = (state.clone(), ban_ghi.clone(), id.to_owned(), ho_so.to_owned());
    let viec = tokio::spawn(async move {
        let _giu = giu;
        let kq = hoan_tat(&state, &kn, duong, &ban_ghi, &ho_so, KetQuaDn::thanh_cong()).await;
        if kq.ma_loi != TAI_KHOAN_DA_XOA {
            ghi_so_ket_qua(&state, &id, &kq);
        }
        if kq.thanh_cong {
            // Người vừa xử lý xong trong màn hình xem: gỡ chốt, không thì lần sau máy không tự đăng nhập lại.
            xoa_can_nguoi_theo_khoa(&state, &id);
        }
        so_vua_xong().insert(id, kq.clone());
        kq
    });
    tokio::time::timeout(CHO_LUU_NEN, viec).await.ok()?.ok()
}

/// Hỏi tiến độ lượt đăng nhập nền. Trả `{ok, giai_doan, buoc, cho_2fa, can_nguoi, ma_loi, huong_dan}`.
pub(crate) async fn tien_do(state: &AppState, id: &str, ban_ghi: &Map<String, Value>) -> Result<Value, KetQuaDn> {
    let bang = BangPhanLoaiAi::tai(&state.cau_hinh.data_dir);
    let Some(duong) = chon_duong(&bang, ban_ghi) else {
        return Err(KetQuaDn::loi("khong_ho_tro"));
    };
    let Some(ho_so) = ho_so_cua(state, &bang, duong, ban_ghi) else {
        return Err(KetQuaDn::loi("tham_so_khong_hop_le"));
    };
    let kn = ket_noi(state).await?;
    let tt = match goi(&kn, reqwest::Method::GET, &duong_voi_ho_so(duong.trang_thai, &ho_so), None).await {
        Ok(v) => v,
        Err(_) => return Ok(json!({"ok": false, "ma_loi": "dich_vu_loi"})),
    };
    // Hồ sơ dùng chung (nhiều tài khoản nhờ một Google) đang ở lượt của tài khoản khác: trạng thái vừa đọc là của tài khoản đó, nhận
    // vào là lưu phiên của họ cho tài khoản này, hoặc khoá, xoá nhầm tài khoản này. Hỏi SAU khi đọc: lượt mới giữ khoá suốt lúc mở.
    // Chưa ai làm chủ (máy chủ vừa khởi động lại) thì vẫn nhận như thường.
    let cua_nguoi_khac = chu_luot(state, &ho_so).lock().await.as_deref().is_some_and(|c| c != str_cua(ban_ghi, "id"));
    let buoc = if cua_nguoi_khac { "" } else { tt["message"].as_str().unwrap_or("") }.to_owned();
    let kq = match anh_xa_phien(duong, &tt) {
        // Lượt của chính tài khoản này đã xong trước đó thì vẫn báo xong.
        _ if cua_nguoi_khac => so_vua_xong().get(id).filter(|k| k.thanh_cong).cloned(),
        // Lượt đang chờ trong máy chủ sẽ tự lưu và trả kết quả; ở đây chưa được báo xong.
        Some(k) if k.thanh_cong && DangChay::co(id) => None,
        Some(k) if k.thanh_cong => luu_luot_nen(state, kn, duong, ban_ghi, id, &ho_so).await,
        k => k,
    };
    // Dịch vụ vừa khởi động lại hoặc chưa chạy lượt nào: đừng báo «đang chạy» mãi.
    let khong_co_luot = (cua_nguoi_khac || doc_state_tu_json(&tt) == "none") && !DangChay::co(id);
    let da_huy = so_vua_xong().get(id).is_some_and(|k| k.ma_loi == "tam_dung");
    let kq = if da_huy && da_tam_dung(state, id)
        && !kq.as_ref().is_some_and(|k| k.thanh_cong || k.ma_loi == TAI_KHOAN_BI_CAM)
    {
        Some(KetQuaDn::tam_dung())
    } else {
        kq
    };
    let (giai_doan, cho_2fa, can_nguoi, ma_loi, huong_dan) = match kq {
        Some(k) if k.ma_loi == "tam_dung" => ("tam_dung", false, false, k.ma_loi, k.huong_dan),
        None if khong_co_luot => {
            ("khong_co_luot", false, false, "khong_co_luot".to_owned(), "Chưa có lượt đăng nhập nào đang chạy.".to_owned())
        }
        None => ("dang_chay", false, false, "dang_chay".to_owned(), String::new()),
        // Đăng nhập xong mà phần nối kèm hỏng thì lý do nằm ở `huong_dan`.
        Some(k) if k.thanh_cong => ("thanh_cong", false, false, String::new(), k.huong_dan),
        Some(k) if k.cho_2fa => ("cho_2fa", true, false, "cho_2fa".to_owned(), k.huong_dan),
        Some(k) if k.can_nguoi => ("can_nguoi", false, true, k.ma_loi, k.huong_dan),
        // Lỗi thường không phải «cần người»: nhánh trên đã bắt mọi kết quả thật sự cần người.
        Some(k) => (
            "loi",
            false,
            false,
            k.ma_loi,
            if k.huong_dan.is_empty() { "Lượt đăng nhập hỏng — kiểm tra rồi thử lại.".to_owned() } else { k.huong_dan },
        ),
    };
    Ok(json!({
        "ok": true,
        "giai_doan": giai_doan,
        "buoc": buoc,
        "dang_co_luot": giai_doan == "dang_chay",
        "cho_2fa": cho_2fa,
        "can_nguoi": can_nguoi,
        "ma_loi": ma_loi,
        "huong_dan": huong_dan,
    }))
}

#[cfg(test)]
mod tests {
    use super::{BANG_DUONG, Duong, hoa_cookie_google, tach_cookie, ten_ho_so};

    #[tokio::test]
    async fn tam_dung_khi_post_dang_bay_thi_tu_dong_phien() {
        use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

        let khoa = super::KhoaHoSo::default();
        let luot = super::ChuLuot::from("A");
        let dung = AtomicBool::new(false);
        let so_lan_dong = AtomicUsize::new(0);
        let (da_gui, cho_gui) = tokio::sync::oneshot::channel();
        let (tra_ve, cho_tra) = tokio::sync::oneshot::channel();
        let mo = super::mo_luot_co_khoa(
            &khoa,
            &luot,
            || dung.load(Ordering::SeqCst),
            async {
                da_gui.send(()).unwrap();
                cho_tra.await.unwrap();
                Ok(serde_json::json!({"state": "running"}))
            },
            async {
                so_lan_dong.fetch_add(1, Ordering::SeqCst);
                true
            },
        );
        let tam_dung = async {
            cho_gui.await.unwrap();
            dung.store(true, Ordering::SeqCst);
            tra_ve.send(()).unwrap();
        };
        let (kq, ()) = tokio::join!(mo, tam_dung);
        assert_eq!(kq.unwrap_err().ma_loi, "tam_dung");
        assert_eq!(so_lan_dong.load(Ordering::SeqCst), 1);
        assert!(khoa.lock().await.is_none());
    }

    #[tokio::test]
    async fn dung_b_khong_dong_luot_a_chung_ho_so_google() {
        use std::sync::atomic::{AtomicBool, Ordering};

        let khoa = super::KhoaHoSo::default();
        let a = super::ChuLuot::from("A");
        let b = super::ChuLuot::from("B");
        let da_dong = AtomicBool::new(false);
        super::mo_luot_co_khoa(
            &khoa,
            &a,
            || false,
            async { Ok(serde_json::json!({"state": "running"})) },
            async { false },
        ).await.unwrap();

        // B đi đường Google trực tiếp nhưng dịch vụ chưa giao hồ sơ của A.
        let dung_b = AtomicBool::new(false);
        let kq = super::mo_luot_co_khoa(
            &khoa,
            &b,
            || dung_b.load(Ordering::SeqCst),
            async {
                dung_b.store(true, Ordering::SeqCst);
                Err("ho_so_dang_ban".to_owned())
            },
            async {
                da_dong.store(true, Ordering::SeqCst);
                true
            },
        ).await;
        assert_eq!(kq.unwrap_err().ma_loi, "tam_dung");
        let chu = khoa.lock().await;
        assert!(super::dung_chu_luot(&chu, "A"));
        assert!(!super::dung_chu_luot(&chu, "B"));
        assert!(!da_dong.load(Ordering::SeqCst));
    }

    /// Nối là việc riêng thì mọi cách đăng nhập của module đều phải nối được khi người dùng bấm, kẻo nút «Liên kết» chạy xong mà không nối gì.
    #[test]
    fn noi_rieng_thi_moi_cach_dang_nhap_deu_noi_duoc() {
        let ds: Vec<&Duong> = BANG_DUONG.iter().filter(|d| d.noi_tu_chon()).collect();
        assert!(ds.iter().any(|d| d.module_chu == "claude-web") && ds.iter().any(|d| d.module_chu == "chatgpt-web"));
        assert!(ds.iter().all(|d| d.noi_ai));
    }

    #[test]
    fn hoa_cookie_khong_de_ban_cu_cua_trinh_duyet_len_ban_moi_cua_w2a() {
        let c = |v: &str| tach_cookie(v);
        let goc = c("__Secure-1PSID=p; __Secure-1PSIDTS=ts1; SIDCC=c1");
        // Trong lúc trình duyệt mở, w2a được đổi PSIDTS còn trình duyệt được đổi SIDCC.
        let kq = hoa_cookie_google(&c("__Secure-1PSID=p; __Secure-1PSIDTS=ts2; SIDCC=c1"), c("__Secure-1PSID=p; __Secure-1PSIDTS=ts1; SIDCC=c2; OSID=o"), Some(&goc));
        assert_eq!(kq, c("__Secure-1PSID=p; __Secure-1PSIDTS=ts2; SIDCC=c2; OSID=o"));
        // Trình duyệt vừa đăng nhập phiên mới thì lấy nguyên bản của trình duyệt.
        let moi = c("__Secure-1PSID=q; __Secure-1PSIDTS=ts9");
        assert_eq!(hoa_cookie_google(&goc, moi.clone(), Some(&goc)), moi);
        assert_eq!(hoa_cookie_google(&goc, moi.clone(), None), moi);
    }

    #[test]
    fn hai_email_khac_nhau_khong_bao_gio_chung_ho_so() {
        let ds = ["an@gmail.com", "an@example.com", "an@example.org", "a.n@gmail.com", "a-n@example.com", "a_n@example.com", "a+n@gmail.com"];
        let ten: std::collections::HashSet<_> = ds.iter().map(|e| ten_ho_so("chatgpt", e).expect("tên")).collect();
        assert_eq!(ten.len(), ds.len(), "{ten:?}");
        assert_eq!(ten_ho_so("google", "An.Nguyen@Gmail.com").as_deref(), Some("google-an-nguyen"), "hồ sơ Google cũ còn dùng được");
        let dai = ten_ho_so("chatgpt", &format!("{}@example.com", "x".repeat(200))).expect("tên");
        assert!(dai.len() <= 64, "dịch vụ chỉ nhận tên hồ sơ tới 64 ký tự: {}", dai.len());
    }
}
