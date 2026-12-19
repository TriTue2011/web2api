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
    pub cho_phep_loopback: bool,
    pub gemini_cookies_file: Option<PathBuf>,
    pub gemini_duong_truyen: String,
    pub gemini_base_url: Option<String>,
    pub gemini_botguard_url: Option<String>,
    pub gemini_botguard_key: Option<String>,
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
            .field("cho_phep_loopback", &self.cho_phep_loopback)
            .field("gemini_cookies_file", &self.gemini_cookies_file)
            .field("gemini_duong_truyen", &self.gemini_duong_truyen)
            .field("gemini_base_url", &self.gemini_base_url)
            .field("gemini_botguard_url", &self.gemini_botguard_url)
            .field(
                "gemini_botguard_key",
                &self.gemini_botguard_key.as_ref().map(|_| "***"),
            )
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

        let cho_phep_loopback =
            chuoi_khac_rong(tra("WEB2API_TEST_CHO_PHEP_LOOPBACK")).is_some_and(|s| s == "1");

        let gemini_cookies_file = chuoi_khac_rong(tra("W2A_GEMINI_COOKIES_FILE")).map(PathBuf::from);
        let gemini_duong_truyen = match chuoi_khac_rong(tra("W2A_GEMINI_DUONG_TRUYEN"))
            .map(|s| s.to_ascii_lowercase())
            .as_deref()
        {
            Some("moi") => "moi".to_string(),
            _ => "cu".to_string(),
        };
        let gemini_base_url = chuoi_khac_rong(tra("W2A_GEMINI_BASE_URL"));
        let gemini_botguard_url = chuoi_khac_rong(tra("W2A_GEMINI_BOTGUARD_URL"));
        let gemini_botguard_key = chuoi_khac_rong(tra("W2A_GEMINI_BOTGUARD_KEY"));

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
            cho_phep_loopback,
            gemini_cookies_file,
            gemini_duong_truyen,
            gemini_base_url,
            gemini_botguard_url,
            gemini_botguard_key,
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
