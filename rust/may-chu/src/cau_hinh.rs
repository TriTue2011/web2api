//! Cấu hình khởi động của máy chủ web2api thuần Rust.

use std::fmt;
use std::path::PathBuf;

/// Cấu hình chạy của máy chủ; đọc một lần khi khởi động hoặc dựng trong kiểm thử qua `tu_tra_cuu`.
#[derive(Clone)]
pub struct CauHinh {
    pub data_dir: PathBuf,
    pub web_dir: PathBuf,
    pub xac_thuc_web: crate::xac_thuc_web::CauHinhWeb,
    pub bind: String,
    pub port: u16,
    pub admin_key: Option<String>,
    pub khoa_chinh: Option<String>,
    pub khoa_chinh_tep: Option<PathBuf>,
    pub bat_buoc_ma_hoa: bool,
    pub cho_doc_ro: bool,
    pub khach_dong_thoi: Option<usize>,
    pub v1_dong_thoi_toan_cuc: Option<usize>,
    pub khach_tu_tat_ngay: u64,
    pub than_toi_da_mb: f64,
    pub phan_hoi_toi_da_mb: f64,
    pub phan_hoi_toi_da_giay: u64,
    /// Số giây im lặng tối đa của stream chat trước khi chen `: keep-alive`.
    pub sse_giu_giay: f64,
    /// Máy đăng nhập báo bận giữa lượt dán nhiều tài khoản: chờ bấy nhiêu giây rồi thử lại chính tài khoản đó.
    pub cho_khi_may_ban_giay: f64,
    /// Trần số màn hình trình duyệt từ xa mở cùng lúc trên cả máy chủ.
    pub novnc_phien_toi_da: usize,
    pub cho_phep_loopback: bool,
    pub gemini_cookies_file: Option<PathBuf>,
    /// `cu` hoặc `moi`; `None` là không khai, module tự chọn.
    pub gemini_duong_truyen: Option<String>,
    pub gemini_base_url: Option<String>,
    pub gemini_botguard_url: Option<String>,
    pub gemini_botguard_key: Option<String>,
    pub gemini_lam_moi_giay: u64,
    pub may_dang_nhap_url: Option<String>,
    pub may_dang_nhap_key: Option<String>,
    /// Tệp chứa khoá dịch vụ `may-dang-nhap` (chỉ-đọc, gắn từ volume khoá chung). Có tệp thì tự nối, không cần dán khoá.
    pub may_dang_nhap_khoa_tep: PathBuf,
    pub gemini_dang_nhap_toi_da_gio: usize,
    pub gemini_dang_nhap_cho_giay: u64,
    pub gemini_dang_nhap_poll_ms: u64,
    pub may_ram_mb: Option<u64>,
    pub may_cpu: Option<u64>,
    pub tz: Option<String>,
    pub mcp_bat: bool,
    pub mcp: crate::cong_mcp::CauHinhMcp,
    pub chu_ky_model_gio: f64,
    pub thu_chat_gian_cach_giay: f64,
    pub do_tai_nguyen_cua_so_giay: f64,
    pub git_api_url: String,
    pub git_repo: Option<String>,
    pub git_nhanh: String,
    pub git_thu_muc: String,
    pub git_token: Option<String>,
    pub git_xac_nhan_cai_giay: u64,
    pub modules_anh_dir: Option<PathBuf>,
    pub gemini_idle_reinit_giay: u64,
    pub gemini_chat_tam: bool,
    pub gemini_bat_buoc_cookie_day_du: bool,
    /// Tệp chạy Grok CLI do quản trị tự đặt; trống thì w2a tự tải bản đã ghim.
    pub grok_cli_bin: Option<PathBuf>,
}

fn che_url_userinfo(raw: &str) -> String {
    // Thiếu «http://» thì phần đứng trước «@» vẫn là tài khoản và mật khẩu, và phần sau «?» vẫn có thể chứa khoá.
    if !raw.contains("://") && raw.contains('@') {
        return che_url_userinfo(&format!("http://{}", raw.trim())).replacen("http://", "", 1);
    }
    if let Ok(mut url) = reqwest::Url::parse(raw.trim()) {
        let mut da_che = false;
        if !url.username().is_empty() || url.password().is_some() {
            let _ = url.set_username("***");
            let _ = url.set_password(None);
            da_che = true;
        }
        if url.query().is_some() {
            url.set_query(Some("***"));
            da_che = true;
        }
        return if da_che {
            url.to_string()
        } else {
            raw.to_string()
        };
    }
    let mut out = raw.to_string();
    if let Some((scheme, rest)) = out.split_once("://") {
        let authority_end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
        let (authority, tail) = rest.split_at(authority_end);
        if let Some((_userinfo, host)) = authority.rsplit_once('@') {
            out = format!("{scheme}://***@{host}{tail}");
        }
    }
    if let Some((truoc_q, sau_q)) = out.split_once('?') {
        let frag = sau_q.find('#').map(|idx| &sau_q[idx..]).unwrap_or("");
        out = format!("{truoc_q}?***{frag}");
    }
    out
}

impl fmt::Debug for CauHinh {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CauHinh")
            .field("data_dir", &self.data_dir)
            .field("web_dir", &self.web_dir)
            .field("bind", &self.bind)
            .field("port", &self.port)
            .field("admin_key", &self.admin_key.as_ref().map(|_| "***"))
            .field("khoa_chinh", &self.khoa_chinh.as_ref().map(|_| "***"))
            .field("khoa_chinh_tep", &self.khoa_chinh_tep)
            .field("bat_buoc_ma_hoa", &self.bat_buoc_ma_hoa)
            .field("cho_doc_ro", &self.cho_doc_ro)
            .field("khach_dong_thoi", &self.khach_dong_thoi)
            .field("v1_dong_thoi_toan_cuc", &self.v1_dong_thoi_toan_cuc)
            .field("khach_tu_tat_ngay", &self.khach_tu_tat_ngay)
            .field("than_toi_da_mb", &self.than_toi_da_mb)
            .field("phan_hoi_toi_da_mb", &self.phan_hoi_toi_da_mb)
            .field("phan_hoi_toi_da_giay", &self.phan_hoi_toi_da_giay)
            .field("sse_giu_giay", &self.sse_giu_giay)
            .field("cho_khi_may_ban_giay", &self.cho_khi_may_ban_giay)
            .field("novnc_phien_toi_da", &self.novnc_phien_toi_da)
            .field("cho_phep_loopback", &self.cho_phep_loopback)
            .field("gemini_cookies_file", &self.gemini_cookies_file)
            .field("gemini_duong_truyen", &self.gemini_duong_truyen)
            .field("gemini_base_url", &self.gemini_base_url.as_deref().map(che_url_userinfo))
            .field("gemini_botguard_url", &self.gemini_botguard_url.as_deref().map(che_url_userinfo))
            .field(
                "gemini_botguard_key",
                &self.gemini_botguard_key.as_ref().map(|_| "***"),
            )
            .field("gemini_lam_moi_giay", &self.gemini_lam_moi_giay)
            .field("may_dang_nhap_url", &self.may_dang_nhap_url.as_deref().map(che_url_userinfo))
            .field(
                "may_dang_nhap_key",
                &self.may_dang_nhap_key.as_ref().map(|_| "***"),
            )
            .field(
                "gemini_dang_nhap_toi_da_gio",
                &self.gemini_dang_nhap_toi_da_gio,
            )
            .field("gemini_dang_nhap_cho_giay", &self.gemini_dang_nhap_cho_giay)
            .field("gemini_dang_nhap_poll_ms", &self.gemini_dang_nhap_poll_ms)
            .field("may_ram_mb", &self.may_ram_mb)
            .field("may_cpu", &self.may_cpu)
            .field("tz", &self.tz)
            .field("mcp_bat", &self.mcp_bat)
            .field("mcp", &self.mcp)
            .field("chu_ky_model_gio", &self.chu_ky_model_gio)
            .field("thu_chat_gian_cach_giay", &self.thu_chat_gian_cach_giay)
            .field("do_tai_nguyen_cua_so_giay", &self.do_tai_nguyen_cua_so_giay)
            .field("git_api_url", &che_url_userinfo(&self.git_api_url))
            .field("git_repo", &self.git_repo)
            .field("git_nhanh", &self.git_nhanh)
            .field("git_thu_muc", &self.git_thu_muc)
            .field("git_token", &self.git_token.as_ref().map(|_| "***"))
            .field("git_xac_nhan_cai_giay", &self.git_xac_nhan_cai_giay)
            .field("modules_anh_dir", &self.modules_anh_dir)
            .field("gemini_idle_reinit_giay", &self.gemini_idle_reinit_giay)
            .field("gemini_chat_tam", &self.gemini_chat_tam)
            .field(
                "gemini_bat_buoc_cookie_day_du",
                &self.gemini_bat_buoc_cookie_day_du,
            )
            .field("grok_cli_bin", &self.grok_cli_bin)
            .finish()
    }
}

fn chuoi_khac_rong(val: Option<String>) -> Option<String> {
    val.map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
}

fn doc_co_logic(val: Option<String>) -> bool {
    val.is_some_and(|s| {
        matches!(
            s.trim().to_ascii_lowercase().as_str(),
            "1" | "true" | "yes" | "on"
        )
    })
}

fn doc_tran_dong_thoi(val: Option<String>, mac_dinh: usize) -> Option<usize> {
    let Some(s) = chuoi_khac_rong(val) else {
        return Some(mac_dinh);
    };
    match s.parse::<usize>() {
        Ok(0) => None,
        Ok(n) => Some(n),
        Err(_) => Some(mac_dinh),
    }
}

fn doc_mb(val: Option<String>, mac_dinh: f64) -> f64 {
    let Some(s) = chuoi_khac_rong(val) else {
        return mac_dinh;
    };
    match s.parse::<f64>() {
        Ok(mb) if mb.is_finite() && mb > 0.0 && mb < 1024.0 * 1024.0 => mb,
        _ => mac_dinh,
    }
}

impl CauHinh {
    /// Tạo cấu hình từ hàm tra cứu biến bất kỳ (hữu ích cho kiểm thử không chạm biến môi trường tiến trình).
    pub fn tu_tra_cuu<F: Fn(&str) -> Option<String>>(tra: F) -> Self {
        let data_dir = chuoi_khac_rong(tra("WEB2API_DATA"))
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("/data"));
        let web_dir = chuoi_khac_rong(tra("WEB2API_WEB_DIR"))
            .map(PathBuf::from)
            .unwrap_or_else(crate::web::thu_muc_mac_dinh);
        let xac_thuc_web = crate::xac_thuc_web::CauHinhWeb::tu_tra_cuu(&tra);

        // Mặc định nghe ở loopback 127.0.0.1 — không công bố 0.0.0.0 khi chưa cấu hình tường minh.
        let bind = chuoi_khac_rong(tra("WEB2API_BIND")).unwrap_or_else(|| "127.0.0.1".to_string());
        let port = chuoi_khac_rong(tra("WEB2API_PORT"))
            .and_then(|s| s.parse::<u16>().ok())
            .filter(|&p| p > 0)
            .unwrap_or(8000);

        let admin_key = chuoi_khac_rong(tra("WEB2API_ADMIN_KEY"));
        let khoa_chinh = chuoi_khac_rong(tra("WEB2API_KHOA_CHINH"));
        let khoa_chinh_tep = chuoi_khac_rong(tra("WEB2API_KHOA_CHINH_TEP")).map(PathBuf::from);
        let bat_buoc_ma_hoa = doc_co_logic(tra("WEB2API_BAT_BUOC_MA_HOA"));
        let cho_doc_ro = if bat_buoc_ma_hoa {
            false
        } else {
            doc_co_logic(tra("WEB2API_CHO_DOC_RO"))
        };

        let khach_dong_thoi = doc_tran_dong_thoi(tra("WEB2API_KHACH_DONG_THOI"), 4);
        let v1_dong_thoi_toan_cuc = doc_tran_dong_thoi(tra("WEB2API_V1_DONG_THOI_TOAN_CUC"), 32);
        let khach_tu_tat_ngay = chuoi_khac_rong(tra("WEB2API_KHACH_TU_TAT_NGAY"))
            .and_then(|s| s.parse::<u64>().ok())
            .unwrap_or(0);

        let than_toi_da_mb = doc_mb(tra("WEB2API_THAN_TOI_DA_MB"), 25.0);
        let phan_hoi_toi_da_mb = doc_mb(tra("WEB2API_PHAN_HOI_TOI_DA_MB"), 25.0);
        let phan_hoi_toi_da_giay = chuoi_khac_rong(tra("WEB2API_PHAN_HOI_TOI_DA_GIAY"))
            .and_then(|s| s.parse::<u64>().ok())
            .filter(|&g| g > 0)
            .unwrap_or(120);

        // Cùng luật «số dương hữu hạn, sai thì về mặc định» với các trần MB: đặt sai không tắt được keep-alive.
        let sse_giu_giay = doc_mb(tra("WEB2API_SSE_GIU_GIAY"), 15.0);
        // Cùng luật «số dương hữu hạn, sai thì về mặc định»: đặt sai không làm lượt đăng nhập bỏ chờ.
        let cho_khi_may_ban_giay = doc_mb(tra("WEB2API_MAY_DANG_NHAP_CHO_BAN_GIAY"), 30.0);

        let novnc_phien_toi_da = chuoi_khac_rong(tra("WEB2API_NOVNC_PHIEN_TOI_DA"))
            .and_then(|s| s.parse::<usize>().ok())
            .filter(|n| *n > 0)
            .unwrap_or(16);

        let cho_phep_loopback =
            chuoi_khac_rong(tra("WEB2API_TEST_CHO_PHEP_LOOPBACK")).is_some_and(|s| s == "1");

        let gemini_cookies_file = chuoi_khac_rong(tra("W2A_GEMINI_COOKIES_FILE")).map(PathBuf::from);
        let gemini_duong_truyen = chuoi_khac_rong(tra("W2A_GEMINI_DUONG_TRUYEN"))
            .map(|s| s.to_ascii_lowercase())
            .filter(|s| s == "cu" || s == "moi");
        let gemini_base_url = chuoi_khac_rong(tra("W2A_GEMINI_BASE_URL"));
        let gemini_botguard_url = chuoi_khac_rong(tra("W2A_GEMINI_BOTGUARD_URL"));
        let gemini_botguard_key = chuoi_khac_rong(tra("W2A_GEMINI_BOTGUARD_KEY"));
        let gemini_lam_moi_giay = chuoi_khac_rong(tra("WEB2API_GEMINI_LAM_MOI_GIAY"))
            .and_then(|s| s.parse::<u64>().ok())
            .unwrap_or(600_u64);
        let may_dang_nhap_url = chuoi_khac_rong(tra("WEB2API_MAY_DANG_NHAP_URL"))
            .or_else(|| chuoi_khac_rong(tra("W2A_MAY_DANG_NHAP_URL")));
        let may_dang_nhap_khoa_tep = chuoi_khac_rong(tra("WEB2API_MAY_DANG_NHAP_KEY_FILE"))
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("/run/web2api/may-dang-nhap/khoa-dich-vu"));
        let may_dang_nhap_key = chuoi_khac_rong(tra("WEB2API_MAY_DANG_NHAP_KEY"))
            .or_else(|| chuoi_khac_rong(tra("W2A_MAY_DANG_NHAP_KEY")));
        let gemini_dang_nhap_toi_da_gio = chuoi_khac_rong(tra("WEB2API_GEMINI_DANG_NHAP_TOI_DA_GIO"))
            .and_then(|s| s.parse::<usize>().ok())
            .unwrap_or(3_usize);
        let gemini_dang_nhap_cho_giay = chuoi_khac_rong(tra("WEB2API_GEMINI_DANG_NHAP_CHO_GIAY"))
            .and_then(|s| s.parse::<u64>().ok())
            .map(|g| g.clamp(1_u64, 3600_u64))
            .unwrap_or(180_u64);
        let gemini_dang_nhap_poll_ms = chuoi_khac_rong(tra("WEB2API_GEMINI_DANG_NHAP_POLL_MS"))
            .and_then(|s| s.parse::<u64>().ok())
            .map(|ms| ms.clamp(10_u64, 30_000_u64))
            .unwrap_or(1000_u64);

        let may_ram_mb = chuoi_khac_rong(tra("WEB2API_MAY_RAM_MB"))
            .and_then(|s| s.parse::<u64>().ok())
            .filter(|&v| v > 0_u64);
        let may_cpu = chuoi_khac_rong(tra("WEB2API_MAY_CPU"))
            .and_then(|s| s.parse::<u64>().ok())
            .filter(|&v| v > 0_u64);
        let tz = chuoi_khac_rong(tra("TZ"))
            .map(|s| s.strip_prefix(':').unwrap_or(&s).trim().to_string())
            .filter(|s| !s.is_empty());
        let mcp_bat = chuoi_khac_rong(tra("WEB2API_MCP_BAT")).is_some_and(|s| s == "1");
        let mcp = crate::cong_mcp::CauHinhMcp::tu_tra_cuu(&tra);
        let chu_ky_model_gio = chuoi_khac_rong(tra("WEB2API_CHU_KY_MODEL_GIO"))
            .and_then(|s| s.parse::<f64>().ok())
            .filter(|&v| v.is_finite() && v > 0.0)
            .unwrap_or(3.0);
        let thu_chat_gian_cach_giay = chuoi_khac_rong(tra("WEB2API_THU_CHAT_GIAN_CACH_GIAY"))
            .and_then(|s| s.parse::<f64>().ok())
            .filter(|&v| v.is_finite() && v >= 0.0)
            .unwrap_or(5.0);
        let do_tai_nguyen_cua_so_giay = chuoi_khac_rong(tra("WEB2API_DO_CUA_SO_GIAY"))
            .and_then(|s| s.parse::<f64>().ok())
            .filter(|&v| v.is_finite() && (0.01..=10.0).contains(&v))
            .unwrap_or(2.0);
        let git_api_url = chuoi_khac_rong(tra("WEB2API_GITHUB_API"))
            .map(|s| s.trim_end_matches('/').to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "https://api.github.com".to_string());
        let git_repo = chuoi_khac_rong(tra("WEB2API_GIT_REPO"));
        let git_nhanh =
            chuoi_khac_rong(tra("WEB2API_GIT_NHANH")).unwrap_or_else(|| "main".to_string());
        let git_thu_muc =
            chuoi_khac_rong(tra("WEB2API_GIT_THU_MUC")).unwrap_or_else(|| "modules".to_string());
        let git_token = chuoi_khac_rong(tra("WEB2API_GITHUB_TOKEN"))
            .or_else(|| chuoi_khac_rong(tra("WEB2API_GIT_TOKEN")));
        let git_xac_nhan_cai_giay = chuoi_khac_rong(tra("WEB2API_XAC_NHAN_CAI_GIAY"))
            .and_then(|s| s.parse::<u64>().ok())
            .map(|g| g.clamp(30_u64, 3600_u64))
            .unwrap_or(300_u64);
        let modules_anh_dir = chuoi_khac_rong(tra("WEB2API_MODULES_ANH_DIR")).map(PathBuf::from);
        let gemini_idle_reinit_giay = chuoi_khac_rong(tra("W2A_GEMINI_IDLE_REINIT_GIAY"))
            .and_then(|s| s.parse::<u64>().ok())
            .unwrap_or(86_400_u64);
        let gemini_chat_tam = doc_co_logic(tra("W2A_GEMINI_CHAT_TAM"));
        let gemini_bat_buoc_cookie_day_du = doc_co_logic(tra("W2A_GEMINI_BAT_BUOC_COOKIE_DAY_DU"));
        let grok_cli_bin = chuoi_khac_rong(tra("GROK_CLI_BIN")).map(PathBuf::from);

        Self {
            data_dir,
            web_dir,
            xac_thuc_web,
            bind,
            port,
            admin_key,
            khoa_chinh,
            khoa_chinh_tep,
            bat_buoc_ma_hoa,
            cho_doc_ro,
            khach_dong_thoi,
            v1_dong_thoi_toan_cuc,
            khach_tu_tat_ngay,
            than_toi_da_mb,
            phan_hoi_toi_da_mb,
            phan_hoi_toi_da_giay,
            sse_giu_giay,
            cho_khi_may_ban_giay,
            novnc_phien_toi_da,
            cho_phep_loopback,
            gemini_cookies_file,
            gemini_duong_truyen,
            gemini_base_url,
            gemini_botguard_url,
            gemini_botguard_key,
            gemini_lam_moi_giay,
            may_dang_nhap_url,
            may_dang_nhap_key,
            may_dang_nhap_khoa_tep,
            gemini_dang_nhap_toi_da_gio,
            gemini_dang_nhap_cho_giay,
            gemini_dang_nhap_poll_ms,
            may_ram_mb,
            may_cpu,
            tz,
            mcp_bat,
            mcp,
            chu_ky_model_gio,
            thu_chat_gian_cach_giay,
            do_tai_nguyen_cua_so_giay,
            git_api_url,
            git_repo,
            git_nhanh,
            git_thu_muc,
            git_token,
            git_xac_nhan_cai_giay,
            modules_anh_dir,
            gemini_idle_reinit_giay,
            gemini_chat_tam,
            gemini_bat_buoc_cookie_day_du,
            grok_cli_bin,
        }
    }

    /// Đọc cấu hình từ biến môi trường của tiến trình.
    pub fn tu_moi_truong() -> Self {
        Self::tu_tra_cuu(|ten| std::env::var(ten).ok())
    }

    /// Trần kích thước thân yêu cầu JSON tính theo byte.
    pub fn than_toi_da_bytes(&self) -> usize {
        let bytes = (self.than_toi_da_mb * 1024.0 * 1024.0) as usize;
        bytes.max(1)
    }

    /// Trần kích thước thân phản hồi thượng nguồn tính theo byte.
    pub fn phan_hoi_toi_da_bytes(&self) -> usize {
        let bytes = (self.phan_hoi_toi_da_mb * 1024.0 * 1024.0) as usize;
        bytes.max(1)
    }

    /// Chuỗi địa chỉ `{bind}:{port}` để bind `TcpListener`.
    pub fn dia_chi_nghe(&self) -> String {
        if self.bind.contains(':') && !self.bind.starts_with('[') {
            format!("[{}]:{}", self.bind, self.port)
        } else {
            format!("{}:{}", self.bind, self.port)
        }
    }
}

#[cfg(test)]
mod kiem_che {
    use super::CauHinh;

    #[test]
    fn in_cau_hinh_khong_lo_mat_khau_trong_dia_chi() {
        let c = CauHinh::tu_tra_cuu(|k| match k {
            k if k.ends_with("_URL") => Some("http://nguoi:mat-khau-gia@may.example:80/a?khoa=mat-khau-gia".into()),
            _ => None,
        });
        assert!(c.may_dang_nhap_url.is_some());
        let chu = format!("{c:?}");
        assert!(!chu.contains("mat-khau-gia"), "{chu}");
        assert!(chu.contains("may.example"), "vẫn biết đang trỏ tới máy nào");
    }
}
