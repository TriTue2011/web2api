//! Nhà cung cấp Antigravity: chạy THẲNG lệnh `agy` (CLI chính thức) ở chế độ không tương tác, không qua cầu nối HTTP.
//!
//! Khuôn mẫu hợp đồng: `dich-vu/antigravity-cau-noi/cau_noi.py` (bản Python, đã soát an toàn 12/10); cờ dòng lệnh
//! (`--model`, `--mode accept-edits`, `--sandbox`, `--output-format json`, `--print-timeout`, `-p /usage`) là cờ
//! `agy-dieu-phoi/dieu_phoi.py` đang chạy thật hằng ngày.
//!
//! Bể tài khoản: mỗi thư mục HOME trong `AGY_HOMES` (ngăn bằng `:`) là một tài khoản `agy` đã đăng nhập. Hạn mức đọc
//! từ `agy -p /usage` theo CẤU TRÚC dòng «họ model ⇥ cửa sổ ⇥ N% ⇥ mốc ISO»; chọn tài khoản còn nhiều nhất cho họ
//! model của yêu cầu; cạn thì nghỉ tới mốc reset; mỗi tài khoản một lượt cùng lúc; có trần đồng thời chung.
//!
//! An toàn:
//! - tiến trình con chạy bằng `Command` (không shell); chuỗi khách chỉ vào đúng MỘT tham số (prompt, luôn mở đầu bằng
//!   `LOI_DAN` nên không bao giờ thành cờ) và `--model` (đã khớp danh mục `agy models`);
//! - môi trường của con là danh sách CHO PHÉP (không phải danh sách chặn): khoá và bí mật của máy chủ không lọt sang
//!   agent (agent có công cụ chạy lệnh);
//! - con ở nhóm tiến trình riêng; hết giờ, bị huỷ hay xong mà còn sót thì giết CẢ NHÓM; thư mục làm việc tạm trống
//!   dọn ở mọi đường ra;
//! - KHÔNG mở bất kỳ tệp nào dưới `$HOME/.gemini` (chứa token); KHÔNG log prompt, đường HOME hay email.
//!
//! - riêng tài khoản nối từ trang Tài khoản: HOME do w2a tạo dưới kho bí mật, w2a chỉ GHI tệp cài đặt hộp cát trước khi
//!   `agy login` chạy, không bao giờ đọc lại thư mục đó.
//!
//! Chưa làm (cố ý): stream từng khúc (đọc trọn rồi chia khúc).

use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, Weak};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncReadExt};
use tokio::process::{Child, ChildStdin, ChildStdout, Command};
use tokio::sync::Notify;

use crate::be_tai_khoan::{LyDo, NghiViec, TOI_DA_MOI_LOAI, VaiTro};
use crate::cau_hinh::CauHinh;
use crate::gemini_web::khoi_phuc::{CauHinhMayDangNhap, tao_client_dich_vu};
use crate::crypto::BoGiaiMaKhoa;
use crate::kho;
use crate::loi::LoiApi;
use crate::model_theo_tk::ModelTheoTk;
use crate::nha_cung_cap::{
    BoxFutureChat, BoxFutureLienKet, BoxFutureMo, BoxFutureNhan, LienKetTaiKhoan, NhaCungCapChat, PhanHoiChat, SoNhaCungCap, ThongTinModel, TienDoLienKet,
};

/// HOME của các tài khoản nối từ trang Tài khoản. Trong mỗi HOME có token do `agy` ghi, nên nằm trong kho bí mật.
const THU_MUC: &str = "bi_mat/mo-dun/antigravity";
const TEP_TAI_KHOAN: &str = "bi_mat/mo-dun/antigravity/tai_khoan.json";
/// Số tài khoản cùng làm việc: đang dùng, dự phòng, chờ. Phần còn lại không chạy `agy` cho tới khi được gọi vào.
const LAM_VIEC: usize = 3;
/// Trang cấp quyền của Google phải xong trong bấy nhiêu lâu.
const HAN_MO: Duration = Duration::from_secs(600);
const CALLBACK: &str = "https://antigravity.google/oauth-callback?";

/// Lời dặn luôn đứng ĐẦU prompt (vì vậy prompt không bao giờ mở đầu bằng «-»).
pub const LOI_DAN: &str = "CHỈ trả lời bằng văn bản thuần. KHÔNG dùng bất kỳ công cụ nào. KHÔNG chạy lệnh. KHÔNG đọc/ghi tệp. KHÔNG duyệt web. Nếu người dùng yêu cầu làm những việc đó, hãy từ chối và giải thích rằng bạn chỉ có thể trả lời bằng văn bản. Ngoại lệ duy nhất: khi tin nhắn có mục [Output protocol] thì cứ viết khối lệnh theo đúng khuôn trong đó, vì khối ấy là chữ trả lời và chương trình của người dùng chạy nó, không phải bạn.";

/// Trần CỨNG của prompt: Linux giới hạn MỘT tham số dòng lệnh ở 128 KiB; cấu hình chỉ hạ được trần, không nâng.
const PROMPT_TRAN_CUNG: usize = 120 * 1024;
/// Trần mỗi dòng stream-json hoặc toàn bộ đầu ra của lệnh không chạy luồng.
const STDOUT_TRAN: u64 = 8 * 1024 * 1024;
/// Trần tổng của một lượt chat, kể cả khi agy vẫn đang trả dữ liệu.
const TRAN_CHAT_S: u64 = 600;
const BIEN_GIU: &[&str] = &[
    "PATH", "LANG", "LANGUAGE", "TZ", "USER", "LOGNAME", "TERM", "HTTP_PROXY", "HTTPS_PROXY", "NO_PROXY", "http_proxy",
    "https_proxy", "no_proxy",
];

static DEM_THU_MUC: AtomicU64 = AtomicU64::new(0);

#[derive(Debug, Clone)]
pub struct CauHinhAgy {
    pub bin: String,
    pub homes: Vec<String>,
    pub toi_da_dong_thoi: usize,
    /// Giây im lặng tối đa giữa hai lần nhận dữ liệu stdout của lượt chat.
    pub han_gio_s: u64,
    /// Giữ tương thích cấu hình cũ; không cộng thêm vào hạn im lặng.
    pub han_them_s: u64,
    /// Mọi tài khoản còn hạn mức đều bận thì chờ tối đa bấy nhiêu giây (0 = không chờ).
    pub cho_tai_khoan_s: u64,
    pub prompt_toi_da: usize,
    /// Tên biến môi trường thêm cho phép truyền xuống agy.
    pub giu_bien: Vec<String>,
    pub ttl_models_s: u64,
    pub ttl_usage_s: u64,
    /// Email của từng HOME (cùng thứ tự `homes`; rỗng = chưa khai). Chỉ dùng để nhờ dịch vụ đăng nhập tự động.
    pub emails: Vec<String>,
    /// Dịch vụ đăng nhập tự động (`may-dang-nhap`) và khoá của nó; thiếu một trong hai thì không tự đăng nhập lại.
    pub may_dang_nhap_url: Option<String>,
    pub may_dang_nhap_khoa: Option<String>,
    /// Cho phép dịch vụ ở địa chỉ loopback (chỉ dùng thử); bình thường `false`, đi qua bộ chặn SSRF chung.
    pub cho_phep_loopback: bool,
    /// Giây tối đa cho một lần tự đăng nhập (đã gồm chờ 2FA do dịch vụ xử lý).
    pub han_dang_nhap_s: u64,
    /// Khoảng chờ giữa hai lần hỏi trạng thái dịch vụ (ms).
    pub nhip_dang_nhap_ms: u64,
    /// Sau một lần tự đăng nhập (kể cả thất bại) chờ bấy nhiêu giây mới thử lại tài khoản đó.
    pub nghi_dang_nhap_s: u64,
    /// Kho giữ tài khoản nối từ trang Tài khoản. `None` = chỉ dùng các HOME khai sẵn.
    pub kho: Option<CauHinh>,
}

impl CauHinhAgy {
    /// Đọc `AGY_*` từ môi trường. `None` khi máy không có lệnh `agy` và cũng không khai HOME nào.
    pub fn tu_moi_truong() -> Option<Self> {
        let so = |ten: &str, mac_dinh: u64| std::env::var(ten).ok().and_then(|v| v.trim().parse().ok()).unwrap_or(mac_dinh);
        // Mỗi mục: `đường/HOME` hoặc `đường/HOME=email@…` (email để tự đăng nhập lại).
        let muc: Vec<(String, String)> = std::env::var("AGY_HOMES")
            .unwrap_or_default()
            .split(':')
            .map(str::trim)
            .filter(|h| !h.is_empty())
            .map(|m| match m.split_once('=') {
                Some((h, e)) => (h.trim().to_string(), e.trim().to_string()),
                None => (m.to_string(), String::new()),
            })
            .collect();
        let bin = std::env::var("AGY_BIN").ok().filter(|b| !b.trim().is_empty()).unwrap_or_else(|| "agy".to_string());
        let co_lenh = if bin.contains('/') {
            Path::new(&bin).is_file()
        } else {
            std::env::var_os("PATH").is_some_and(|p| std::env::split_paths(&p).any(|d| d.join(&bin).is_file()))
        };
        if muc.is_empty() && !co_lenh {
            return None;
        }
        let (homes, emails): (Vec<String>, Vec<String>) = muc.into_iter().unzip();
        let chuoi = |ten: &str| std::env::var(ten).ok().map(|v| v.trim().to_string()).filter(|v| !v.is_empty());
        Some(Self {
            bin,
            homes,
            toi_da_dong_thoi: so("AGY_TOI_DA_DONG_THOI", 4).max(1) as usize,
            // Đo 28/12: model mức «high» nghĩ im quá 90 giây với đề trên 70 KB, hạn cũ giết oan lượt đang chạy.
            han_gio_s: so("AGY_HAN_GIO_S", 300).max(1),
            han_them_s: 5,
            cho_tai_khoan_s: so("AGY_CHO_TAI_KHOAN_S", 20),
            prompt_toi_da: (so("AGY_PROMPT_TOI_DA_KB", 120).max(1) as usize * 1024).min(PROMPT_TRAN_CUNG),
            giu_bien: std::env::var("AGY_GIU_BIEN")
                .unwrap_or_default()
                .split(',')
                .map(|x| x.trim().to_string())
                .filter(|x| !x.is_empty())
                .collect(),
            ttl_models_s: so("AGY_TTL_MODELS_S", 3600),
            ttl_usage_s: so("AGY_TTL_USAGE_S", 60),
            emails,
            may_dang_nhap_url: chuoi("AGY_MAY_DANG_NHAP_URL"),
            may_dang_nhap_khoa: chuoi("AGY_MAY_DANG_NHAP_KHOA"),
            cho_phep_loopback: false,
            han_dang_nhap_s: so("AGY_HAN_DANG_NHAP_S", 240),
            nhip_dang_nhap_ms: 2000,
            nghi_dang_nhap_s: so("AGY_NGHI_DANG_NHAP_S", 600),
            kho: None,
        })
    }
}

// ── hạn mức ──────────────────────────────────────────────────────────────

#[derive(Debug, Clone)]
struct CuaSo {
    ten: String,
    phan_tram: u32,
    moc_ts: Option<f64>,
}

type HanMuc = HashMap<String, Vec<CuaSo>>;

struct TaiKhoan {
    home: String,
    ban: bool,
    han_muc: Option<HanMuc>,
    han_muc_luc: f64,
    /// Mốc lần tự đăng nhập gần nhất (0 = chưa từng).
    dang_nhap_luc: f64,
    email: String,
    /// Nối từ trang Tài khoản: phiên hỏng thì báo để trang đó đăng nhập lại.
    quan_ly: bool,
    chet: bool,
    /// Đã gỡ. Giữ chỗ trong danh sách để lượt đang chạy không trỏ nhầm sang tài khoản khác.
    bo: bool,
}

fn bay_gio() -> f64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0.0, |d| d.as_secs_f64())
}

/// `YYYY-MM-DDTHH:MM:SS[.frac](Z|±HH:MM)` → epoch giây; sai cấu trúc → `None`.
fn doc_iso(s: &str) -> Option<f64> {
    let s = s.trim();
    let (ngay, gio) = s.split_once(['T', ' '])?;
    let mut n = ngay.split('-');
    let (y, m, d): (i64, i64, i64) = (n.next()?.parse().ok()?, n.next()?.parse().ok()?, n.next()?.parse().ok()?);
    if n.next().is_some() || !(1..=12).contains(&m) || !(1..=31).contains(&d) {
        return None;
    }
    let (gio, lech) = if let Some(g) = gio.strip_suffix('Z') {
        (g, 0i64)
    } else if let Some(vt) = gio.rfind(['+', '-']) {
        let (g, z) = gio.split_at(vt);
        let dau = if z.starts_with('-') { -1 } else { 1 };
        let (zh, zm) = z[1..].split_once(':')?;
        (g, dau * (zh.parse::<i64>().ok()? * 3600 + zm.parse::<i64>().ok()? * 60))
    } else {
        (gio, 0)
    };
    let gio = gio.split('.').next()?;
    let mut t = gio.split(':');
    let (h, mi, sc): (i64, i64, i64) = (t.next()?.parse().ok()?, t.next()?.parse().ok()?, t.next()?.parse().ok()?);
    if t.next().is_some() || h > 23 || mi > 59 || sc > 60 {
        return None;
    }
    // ngày dân sự → số ngày kể từ 1970-01-01 (Hinnant)
    let y2 = if m <= 2 { y - 1 } else { y };
    let era = y2.div_euclid(400);
    let yoe = y2 - era * 400;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let ngay_so = era * 146097 + doe - 719468;
    Some((ngay_so * 86400 + h * 3600 + mi * 60 + sc - lech) as f64)
}

/// Bảng `/usage` → {họ: [cửa sổ]} theo CẤU TRÚC dòng; dòng lạ bị bỏ, không ném.
fn phan_tich_usage(van_ban: &str) -> HanMuc {
    let mut ra: HanMuc = HashMap::new();
    for dong in van_ban.lines() {
        let cot: Vec<&str> = dong.split('\t').map(str::trim).collect();
        if cot.len() < 4 || cot[0].is_empty() || cot[1].is_empty() {
            continue;
        }
        let Some(so) = cot[2].strip_suffix('%') else { continue };
        if so.is_empty() || so.len() > 3 || !so.bytes().all(|b| b.is_ascii_digit()) {
            continue;
        }
        let Ok(phan_tram) = so.parse::<u32>() else { continue };
        ra.entry(cot[0].to_string()).or_default().push(CuaSo { ten: cot[1].to_string(), phan_tram, moc_ts: doc_iso(cot[3]) });
    }
    ra
}

/// Tên cửa sổ cho người xem: agy ghi tuần và 5 giờ bằng tiếng Anh, cửa sổ khác thì giữ nguyên chữ của họ.
fn ten_cua_so(ten: &str) -> &str {
    match tu_chu_so(ten).iter().map(String::as_str).collect::<Vec<_>>()[..] {
        ["weekly", ..] => "7 ngày",
        ["five" | "5", "hour", ..] => "5 giờ",
        _ => ten,
    }
}

fn tu_chu_so(s: &str) -> Vec<String> {
    s.to_lowercase().split(|c: char| !c.is_ascii_alphanumeric()).filter(|t| !t.is_empty()).map(str::to_string).collect()
}

/// Họ trong `/usage` của model: họ có một TỪ trùng từ đầu id (gemini-… ↔ «Gemini Models»). Không bảng tên họ nào.
fn ho_cua<'a>(han_muc: &'a HanMuc, model: &str) -> Option<&'a String> {
    let dau = tu_chu_so(model).into_iter().next()?;
    han_muc.keys().find(|ho| tu_chu_so(ho).contains(&dau))
}

impl TaiKhoan {
    fn moi(home: String, email: String, quan_ly: bool, chet: bool) -> Self {
        Self { home, ban: false, han_muc: None, han_muc_luc: 0.0, dang_nhap_luc: 0.0, email, quan_ly, chet, bo: false }
    }

    fn song(&self) -> bool {
        !self.bo && !self.chet
    }

    /// Dùng được cho model: còn hạn mức, hoặc đã tới mốc đặt lại nên đáng đọc lại.
    fn san_sang(&self, model: &str, now: f64) -> bool {
        self.song() && (self.con(model) > 0 || self.nghi_den(model) <= now)
    }

    /// Họ đã biết lấy cửa sổ thấp nhất; xét chung lấy họ còn nhiều nhất.
    fn con_da_do(&self, model: &str) -> Option<u32> {
        let hm = self.han_muc.as_ref()?;
        match ho_cua(hm, model) {
            Some(ho) => hm[ho].iter().map(|w| w.phan_tram).min(),
            None if model.is_empty() => hm.values().filter_map(|ds| ds.iter().map(|w| w.phan_tram).min()).max(),
            None => None,
        }
    }

    /// Chưa biết hạn mức thì vẫn cho thử.
    fn con(&self, model: &str) -> u32 {
        self.con_da_do(model).unwrap_or(100)
    }

    /// Epoch hết nghỉ cho model (0 = không nghỉ). Cạn mà thiếu mốc → nghỉ 1 giờ từ lúc đọc.
    fn nghi_den(&self, model: &str) -> f64 {
        if self.con(model) > 0 {
            return 0.0;
        }
        let Some(hm) = &self.han_muc else { return 0.0 };
        let mac_dinh = self.han_muc_luc + 3600.0;
        match ho_cua(hm, model) {
            Some(ho) => hm[ho].iter().filter(|w| w.phan_tram == 0).map(|w| w.moc_ts.unwrap_or(mac_dinh)).fold(0.0, f64::max),
            None => hm.values().map(|ds| {
                ds.iter().filter(|w| w.phan_tram == 0).map(|w| w.moc_ts.unwrap_or(mac_dinh)).fold(0.0, f64::max)
            }).fold(f64::INFINITY, f64::min),
        }
    }

    fn can_doc_lai(&self, now: f64, ttl: u64) -> bool {
        match &self.han_muc {
            None => true,
            Some(hm) => {
                now - self.han_muc_luc >= ttl as f64
                    || hm.values().flatten().any(|w| w.phan_tram == 0 && w.moc_ts.is_some_and(|t| t <= now))
            }
        }
    }
}

// ── danh mục model ───────────────────────────────────────────────────────

fn mau_id_model(s: &str) -> bool {
    let b = s.as_bytes();
    !b.is_empty()
        && b.len() <= 100
        && b[0].is_ascii_alphanumeric()
        && b.iter().all(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'-' | b'_'))
}

/// `agy models`: mỗi dòng `<id>⇥<nhãn>`; dòng sai cấu trúc (vd «Fetching…») bị bỏ.
fn phan_tich_models(van_ban: &str) -> Vec<ThongTinModel> {
    let mut thay = HashSet::new();
    let mut ds = Vec::new();
    for dong in van_ban.lines() {
        let cot: Vec<&str> = dong.trim().split('\t').collect();
        if cot.len() >= 2 {
            let id = cot[0].trim();
            if mau_id_model(id) && thay.insert(id.to_string()) {
                let nhan: String = cot[1].trim().chars().filter(|c| !c.is_control()).take(80).collect();
                ds.push(ThongTinModel { id: id.to_string(), nhan: Some(nhan), kha_nang: vec!["chat".to_string()], muc: vec![] });
                if ds.len() >= 500 {
                    break;
                }
            }
        }
    }
    ds
}

// ── chạy tiến trình con ──────────────────────────────────────────────────

struct KetQuaChay {
    /// `None`: không khởi động được, hết giờ hay bị tín hiệu giết.
    ma_thoat: Option<i32>,
    stdout: Vec<u8>,
    het_gio: bool,
    qua_tai: bool,
    giay: f64,
}

/// Đọc từng sự kiện; chỉ giữ kết quả cuối, không ghép chữ từ các bước trung gian.
#[derive(Default)]
struct LuongChat {
    so_loi: u8,
    da_tra_loi: bool,
    ket_qua: Vec<u8>,
}

impl LuongChat {
    /// `true` khi cần dừng ngay vì quá tải.
    fn nhan(&mut self, dong: &[u8]) -> bool {
        let Ok(j) = serde_json::from_slice::<Value>(dong) else { return false };
        match j.get("event").and_then(Value::as_str) {
            Some("step_update") => match j.get("step_type").and_then(Value::as_str) {
                Some("agent_response") => self.da_tra_loi = true,
                Some("error_message") if !self.da_tra_loi => {
                    self.so_loi += 1;
                    return self.so_loi == 2;
                }
                _ => {}
            },
            Some("result") => {
                self.ket_qua = j.get("result").and_then(|v| serde_json::to_vec(v).ok()).unwrap_or_default();
            }
            _ => {}
        }
        false
    }
}

/// Dọn ở MỌI đường ra (xong, hết giờ, bị huỷ vì khách ngắt): giết cả nhóm nếu con chưa xong, xoá thư mục tạm.
pub(crate) struct DonCon {
    pub(crate) pgid: Option<u32>,
    pub(crate) thu_muc: PathBuf,
}

impl Drop for DonCon {
    fn drop(&mut self) {
        if let Some(pgid) = self.pgid.take() {
            // `forbid(unsafe_code)` nên không gọi killpg trực tiếp; `kill -s KILL -- -PGID` dựng sẵn của sh (dash không hiểu `-KILL --`), pgid đi thành tham số riêng.
            let _ = std::process::Command::new("sh")
                .args(["-c", "kill -s KILL -- \"-$1\" 2>/dev/null; exit 0", "sh", &pgid.to_string()])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status();
        }
        let _ = std::fs::remove_dir_all(&self.thu_muc);
    }
}

impl AgyCli {
    fn moi_truong_con(&self, home: &str) -> Vec<(String, String)> {
        let mut ra: Vec<(String, String)> = std::env::vars()
            .filter(|(k, _)| {
                (BIEN_GIU.contains(&k.as_str()) || k.starts_with("LC_") || self.cfg.giu_bien.iter().any(|g| g == k))
                    && !k.starts_with("AGY_CAU_NOI_")
            })
            .collect();
        ra.retain(|(k, _)| k != "HOME");
        ra.push(("HOME".to_string(), home.to_string()));
        ra
    }

    /// Chạy `agy` với HOME riêng trong thư mục tạm trống riêng. stderr bỏ đi (có thể chứa đường dẫn/email tài khoản).
    async fn chay(&self, args: Vec<String>, home: &str, han_s: u64) -> KetQuaChay {
        let bat_dau = Instant::now();
        let thu_muc = std::env::temp_dir().join(format!(
            "agy_req_{}_{}_{:x}",
            std::process::id(),
            DEM_THU_MUC.fetch_add(1, Ordering::SeqCst),
            rand::random::<u32>()
        ));
        let khong = |het_gio: bool| KetQuaChay { ma_thoat: None, stdout: Vec::new(), het_gio, qua_tai: false, giay: bat_dau.elapsed().as_secs_f64() };
        let chat = args.windows(2).any(|cap| cap[0] == "--output-format" && cap[1] == "stream-json");
        {
            use std::os::unix::fs::DirBuilderExt;
            if std::fs::DirBuilder::new().mode(0o700).create(&thu_muc).is_err() {
                tracing::warn!("agy: không tạo được thư mục làm việc tạm");
                return khong(false);
            }
        }
        let mut don = DonCon { pgid: None, thu_muc: thu_muc.clone() };
        let mut lenh = Command::new(&self.cfg.bin);
        lenh.args(&args)
            .env_clear()
            .envs(self.moi_truong_con(home))
            .current_dir(&thu_muc)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .process_group(0)
            .kill_on_drop(true);
        let mut con = match lenh.spawn() {
            Ok(c) => c,
            Err(e) => {
                tracing::warn!(loi = ?e.kind(), "agy: không chạy được");
                return khong(false);
            }
        };
        don.pgid = con.id();
        let Some(ong) = con.stdout.take() else { return khong(false) };
        let doc = async {
            let mut buf = Vec::new();
            let mut gioi_han = ong.take(STDOUT_TRAN + 1);
            let im = Duration::from_secs(if chat { self.cfg.han_gio_s.min(TRAN_CHAT_S) } else { han_s });
            let mut han_im = tokio::time::Instant::now() + im;
            let mut luong = LuongChat::default();
            loop {
                let cu = buf.len();
                let n = tokio::time::timeout_at(han_im, gioi_han.read_buf(&mut buf))
                    .await
                    .map_err(|_| khong(true))?
                    .map_err(|_| khong(false))?;
                if n == 0 {
                    if chat && !buf.is_empty() && luong.nhan(&buf) {
                        return Err(KetQuaChay { qua_tai: true, ..khong(false) });
                    }
                    break;
                }
                if chat {
                    // Tính từ lần nhận byte cuối, kể cả khi chưa đủ một dòng JSON.
                    han_im = tokio::time::Instant::now() + im;
                    let mut dau = 0;
                    for i in cu..buf.len() {
                        if buf[i] == b'\n' {
                            if luong.nhan(&buf[dau..i]) {
                                return Err(KetQuaChay { qua_tai: true, ..khong(false) });
                            }
                            dau = i + 1;
                        }
                    }
                    // Chỉ giữ dòng đang đọc dở, không cộng dồn các bước đã xử lý.
                    if dau > 0 {
                        buf.drain(..dau);
                        gioi_han.set_limit(STDOUT_TRAN + 1 - buf.len() as u64);
                    }
                }
                if buf.len() as u64 > STDOUT_TRAN {
                    return Err(khong(false));
                }
            }
            let tt = tokio::time::timeout_at(han_im, con.wait())
                .await
                .map_err(|_| khong(true))?
                .map_err(|_| khong(false))?;
            Ok((if chat { luong.ket_qua } else { buf }, tt))
        };
        match tokio::time::timeout(Duration::from_secs(han_s), doc).await {
            Ok(Ok((stdout, tt))) => {
                don.pgid = None; // đã xong, không giết nhóm (tránh trúng pgid tái dùng)
                KetQuaChay { ma_thoat: tt.code(), stdout, het_gio: false, qua_tai: false, giay: bat_dau.elapsed().as_secs_f64() }
            }
            Ok(Err(loi)) => loi, // `don` giết cả nhóm khi đọc lỗi, im quá lâu hoặc quá tải
            Err(_) => khong(true), // quá trần tổng
        }
    }
}

// ── nhà cung cấp ─────────────────────────────────────────────────────────

struct TrangThai {
    tk: Vec<TaiKhoan>,
    tam_dung: BTreeSet<String>,
    /// Mỗi lượt nối giữ một mã riêng tới khi nhận xong hoặc bị huỷ.
    dang_noi: HashMap<String, Weak<()>>,
    vi_tri: usize,
    /// Theo HOME.
    models: ModelTheoTk,
}

impl TrangThai {
    fn dang_tam_dung(&self, t: &TaiKhoan) -> bool {
        self.tam_dung.contains(&t.email.to_lowercase())
    }

    fn tat_ca_tam_dung(&self) -> bool {
        let mut ds = self.tk.iter().filter(|t| !t.bo).peekable();
        ds.peek().is_some() && ds.all(|t| self.dang_tam_dung(t))
    }

    fn duoc_dung(&self, t: &TaiKhoan) -> bool {
        t.song() && !self.dang_tam_dung(t)
    }

    fn song(&self) -> Vec<String> {
        self.tk.iter().filter(|t| t.song()).map(|t| t.home.clone()).collect()
    }

    /// Danh sách gộp của các tài khoản đang dùng được. Đang tạm dừng hết thì vẫn cho xem danh sách đã biết.
    fn danh_muc(&self) -> Vec<ThongTinModel> {
        let dung_het = self.tat_ca_tam_dung();
        self.models.gop(self.tk.iter().filter(|t| self.duoc_dung(t) || (dung_het && !t.bo)).map(|t| t.home.as_str()))
    }

    /// Các tài khoản tới lúc phải hỏi lại danh sách model.
    fn can_hoi_model(&self) -> Vec<usize> {
        let now = bay_gio() as u64;
        self.tk.iter().enumerate().filter(|(_, t)| self.duoc_dung(t) && self.models.can_hoi(&t.home, now)).map(|(i, _)| i).collect()
    }

    /// Các tài khoản làm việc cho model, theo thứ tự thêm vào: tài khoản hỏng hay cạn thì tài khoản kế bước vào thay.
    fn lam_viec(&self, model: &str) -> Vec<usize> {
        self.chua_thu(model, &HashSet::new())
    }

    fn chua_thu(&self, model: &str, da_thu: &HashSet<usize>) -> Vec<usize> {
        let (now, song) = (bay_gio(), self.song());
        self.tk.iter().enumerate()
            .filter(|(i, t)| !da_thu.contains(i) && self.duoc_dung(t) && self.models.co(&song, &t.home, model) && t.san_sang(model, now))
            .map(|(i, _)| i).take(LAM_VIEC).collect()
    }

    fn cua(&self, email: &str) -> Option<usize> {
        self.tk.iter().position(|t| !t.bo && t.quan_ly && t.email.eq_ignore_ascii_case(email.trim()))
    }
}

/// `state` đã giải mã phần trăm: trang cấp quyền có thể viết lại `=` thành `%3D` mà vẫn là cùng một lượt.
fn lay_state(url: &str) -> Option<String> {
    let url = reqwest::Url::parse(url).ok()?;
    url.query_pairs().find(|(k, _)| k == "state").map(|(_, v)| v.into_owned()).filter(|v| !v.is_empty())
}

/// `agy login` đang chờ địa chỉ quay về. Bỏ đi là giết tiến trình và xoá thư mục tạm của nó.
struct LuotMo {
    con: Child,
    vao: ChildStdin,
    /// Giữ mở để `agy` còn in tiếp được.
    _ra: tokio::io::BufReader<ChildStdout>,
    don: DonCon,
    home: String,
    het: Instant,
    /// `state` của URL cấp quyền lượt này, để callback lượt cũ không xoá lượt mới.
    state: Option<String>,
}

/// HOME vừa tạo cho một lượt nối: chưa nhận vào bể thì xoá khi rời phạm vi.
struct HomeMoi(Option<PathBuf>, Arc<()>);

impl Drop for HomeMoi {
    fn drop(&mut self) {
        if let Some(p) = self.0.take() {
            let _ = std::fs::remove_dir_all(p);
        }
    }
}

pub struct AgyCli {
    cfg: CauHinhAgy,
    tt: Mutex<TrangThai>,
    tran: tokio::sync::Semaphore,
    giai_phong: Notify,
    dang_lam_moi: AtomicBool,
    /// Mỗi lúc một lượt hỏi danh sách model: lượt tới sau chờ rồi dùng kết quả vừa có.
    hoi_model: tokio::sync::Mutex<()>,
    /// Giữ trong lúc đọc hạn mức nền: lượt chat tới giữa chừng chờ đọc xong, như khi chính nó phải đọc, chứ không nhận 503.
    doc_nen: tokio::sync::Mutex<()>,
    tu_than: Weak<Self>,
    /// Lượt nối đang chờ trang cấp quyền, theo email.
    dang_mo: Mutex<HashMap<String, (LuotMo, HomeMoi)>>,
}

/// Trả tài khoản lại cho bể (kể cả khi lượt bị huỷ giữa chừng).
struct GiuTaiKhoan<'a> {
    ncc: &'a AgyCli,
    chi_so: usize,
}

impl Drop for GiuTaiKhoan<'_> {
    fn drop(&mut self) {
        // Lấy đường HOME dưới khoá, thả khoá rồi mới xoá thư mục.
        let xoa = {
            let mut tt = self.ncc.khoa();
            let tk = &mut tt.tk[self.chi_so];
            tk.ban = false;
            tk.bo.then(|| tk.home.clone())
        };
        if let Some(home) = xoa {
            let _ = std::fs::remove_dir_all(home);
        }
        self.ncc.giai_phong.notify_waiters();
    }
}

fn loi_openai(ma: u16, thong_diep: impl Into<String>, code: &str) -> LoiApi {
    let loai = match ma {
        400 | 404 | 413 => "invalid_request_error",
        401 => "authentication_error",
        429 => "rate_limit_error",
        _ => "api_error",
    };
    LoiApi::new(ma, thong_diep, Some(loai), Some(code))
}

impl AgyCli {
    pub fn khoi_tao(cfg: CauHinhAgy) -> Arc<Self> {
        Self::khoi_tao_voi(cfg, Vec::new())
    }

    fn khoi_tao_voi(cfg: CauHinhAgy, quan_ly: Vec<TaiKhoan>) -> Arc<Self> {
        let email = |i: usize| cfg.emails.get(i).map(|e| e.trim().to_string()).unwrap_or_default();
        let mut tk: Vec<TaiKhoan> = cfg.homes.iter().enumerate().map(|(i, h)| TaiKhoan::moi(h.clone(), email(i), false, false)).collect();
        tk.extend(quan_ly);
        let tran = tokio::sync::Semaphore::new(cfg.toi_da_dong_thoi.max(1));
        Arc::new_cyclic(|w| Self {
            cfg,
            tt: Mutex::new(TrangThai { tk, tam_dung: BTreeSet::new(), dang_noi: HashMap::new(), vi_tri: 0, models: ModelTheoTk::default() }),
            tran,
            giai_phong: Notify::new(),
            dang_lam_moi: AtomicBool::new(false),
            hoi_model: tokio::sync::Mutex::new(()),
            doc_nen: tokio::sync::Mutex::new(()),
            tu_than: w.clone(),
            dang_mo: Mutex::default(),
        })
    }

    fn so_song(&self) -> usize {
        let tt = self.khoa();
        tt.tk.iter().filter(|t| tt.duoc_dung(t)).count()
    }

    fn kiem_home(&self, home: &str) -> Result<(), &'static str> {
        let tt = self.khoa();
        if tt.tk.iter().any(|t| !t.bo && t.home == home && tt.dang_tam_dung(t)) {
            return Err("tam_dung");
        }
        Ok(())
    }

    fn kiem_tat_ca_tam_dung(&self) -> Result<(), LoiApi> {
        if self.khoa().tat_ca_tam_dung() {
            return Err(loi_openai(503, "Mọi tài khoản Antigravity đang tạm dừng.", "accounts_paused"));
        }
        Ok(())
    }

    /// Ghi danh sách tài khoản nối từ trang Tài khoản (không có token: token nằm trong HOME của từng tài khoản).
    fn luu(&self, tt: &TrangThai) -> Result<(), String> {
        let Some(cau_hinh) = &self.cfg.kho else { return Ok(()) };
        let ds: Vec<Value> = tt
            .tk
            .iter()
            .filter(|t| t.quan_ly && !t.bo)
            .map(|t| json!({"email": t.email, "ho_so": Path::new(&t.home).file_name().and_then(|n| n.to_str()), "chet": t.chet}))
            .collect();
        kho::ghi_tep_bi_mat_rel_json(cau_hinh, TEP_TAI_KHOAN, &json!({"tai_khoan": ds}), false).map_err(|e| {
            tracing::error!(loi = %e, "agy: không ghi được kho tài khoản");
            e.to_string()
        })
    }

    fn khoa(&self) -> std::sync::MutexGuard<'_, TrangThai> {
        self.tt.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Hỏi `agy models` ở MỌI tài khoản có danh sách đã cũ rồi trả danh sách gộp. Tài khoản đang bận thì để lượt sau.
    pub async fn lam_moi_models(&self) -> Result<Vec<ThongTinModel>, LoiApi> {
        use futures_util::StreamExt as _;
        let _giu = self.hoi_model.lock().await;
        let can = self.khoa().can_hoi_model();
        futures_util::stream::iter(can).for_each_concurrent(LAM_VIEC, |i| self.hoi_model_tk(i)).await;
        let ds = self.khoa().danh_muc();
        if ds.is_empty() {
            self.kiem_tat_ca_tam_dung()?;
            return Err(loi_openai(502, "Không lấy được danh mục model từ agy.", "upstream_error"));
        }
        Ok(ds)
    }

    async fn hoi_model_tk(&self, i: usize) {
        let home = {
            let mut tt = self.khoa();
            if tt.tk[i].ban || !tt.duoc_dung(&tt.tk[i]) {
                return;
            }
            tt.tk[i].ban = true;
            tt.tk[i].home.clone()
        };
        let _giu = GiuTaiKhoan { ncc: self, chi_so: i };
        let ds = if self.kiem_home(&home).is_ok() {
            let r = self.chay(vec!["models".to_string()], &home, 30).await;
            if r.ma_thoat == Some(0) { phan_tich_models(&String::from_utf8_lossy(&r.stdout)) } else { Vec::new() }
        } else {
            Vec::new()
        };
        // Hỏi hỏng thì 60 giây sau mới hỏi lại.
        let sau = if ds.is_empty() { self.cfg.ttl_models_s.min(60) } else { self.cfg.ttl_models_s };
        self.khoa().models.nhan(&home, bay_gio() as u64 + sau, ds);
    }

    fn lam_moi_models_nen(&self) {
        if self.dang_lam_moi.swap(true, Ordering::SeqCst) {
            return;
        }
        let (Some(me), Ok(h)) = (self.tu_than.upgrade(), tokio::runtime::Handle::try_current()) else {
            self.dang_lam_moi.store(false, Ordering::SeqCst);
            return;
        };
        h.spawn(async move {
            let _ = me.lam_moi_models().await;
            me.dang_lam_moi.store(false, Ordering::SeqCst);
        });
    }

    /// Đọc hạn mức ngay khi khởi động và khi vừa nối tài khoản: chưa đọc thì tài khoản cạn vẫn bị coi là còn, nên trang Provider báo xanh sai.
    fn doc_han_muc_nen(&self) {
        let (Some(me), Ok(h)) = (self.tu_than.upgrade(), tokio::runtime::Handle::try_current()) else { return };
        h.spawn(async move {
            loop {
                let cho = me.giai_phong.notified();
                tokio::pin!(cho);
                cho.as_mut().enable();
                {
                    let _giu = me.doc_nen.lock().await;
                    me.cap_nhat_han_muc("", &HashSet::new()).await;
                }
                // Tài khoản đang bận (thường là đang lấy danh mục model) thì vừa rồi bị bỏ qua: đợi nó rảnh rồi đọc.
                let con = {
                    let tt = me.khoa();
                    tt.lam_viec("").into_iter().any(|i| tt.tk[i].ban && tt.tk[i].han_muc.is_none())
                };
                if !con {
                    return;
                }
                cho.await;
            }
        });
    }

    /// Chỉ xác nhận mất phiên khi CLI nói rõ; mã thoát lỗi riêng lẻ không đủ.
    async fn da_dang_nhap(&self, home: &str) -> Result<bool, &'static str> {
        let (mut con, mut don) = self.chay_login(home, "--status")?;
        let loi = "khong_chay_duoc_agy";
        let mut ra = con.stdout.take().ok_or(loi)?.take(STDOUT_TRAN + 1);
        let mut bao = con.stderr.take().ok_or(loi)?.take(STDOUT_TRAN + 1);
        let (mut stdout, mut stderr) = (Vec::new(), Vec::new());
        let doc = async {
            tokio::try_join!(ra.read_to_end(&mut stdout), bao.read_to_end(&mut stderr), con.wait())
        };
        let (n, m, tt) = tokio::time::timeout(Duration::from_secs(20), doc).await.map_err(|_| "het_gio")?.map_err(|_| loi)?;
        don.pgid = None;
        if n as u64 > STDOUT_TRAN || m as u64 > STDOUT_TRAN {
            return Err(loi);
        }
        let mat_phien = |b: &[u8]| {
            // agy thật in cả câu: «Error: not signed in; run 'agy login' to sign in».
            let s = String::from_utf8_lossy(b).to_ascii_lowercase();
            s.contains("not signed in") || s.contains("not logged in")
        };
        match tt.code() {
            Some(0) => Ok(true),
            Some(1) if mat_phien(&stdout) || mat_phien(&stderr) => Ok(false),
            _ => Err(loi),
        }
    }

    /// Tự đăng nhập lại MỘT tài khoản, không dán mã tay: `agy login --no-browser` in URL OAuth → dịch vụ đăng nhập tự động
    /// mở URL đó với tài khoản đã lưu, bấm đồng ý và trả URL callback → đưa cho `agy` → kiểm lại bằng `login --status`.
    /// Người gọi đã đánh dấu tài khoản bận. `Err(mã)`: `chua_cau_hinh`, `thieu_email`, `vua_thu`, `khong_chay_duoc_agy`,
    /// `khong_thay_url`, `dich_vu_loi`, `can_nguoi:<state>`, `het_gio`, `agy_tu_choi_ma`, `chua_dang_nhap`.
    async fn dang_nhap_noi_bo(&self, i: usize) -> Result<(), String> {
        {
            let tt = self.khoa();
            if tt.dang_tam_dung(&tt.tk[i]) {
                return Err("tam_dung".into());
            }
        }
        let (Some(dv), Some(khoa)) = (self.cfg.may_dang_nhap_url.as_deref(), self.cfg.may_dang_nhap_khoa.as_deref()) else {
            return Err("chua_cau_hinh".into());
        };
        let email = Some(self.khoa().tk[i].email.clone()).filter(|e| !e.is_empty()).ok_or("thieu_email")?;
        let home = {
            let mut tt = self.khoa();
            if tt.dang_tam_dung(&tt.tk[i]) {
                return Err("tam_dung".into());
            }
            let now = bay_gio();
            if now - tt.tk[i].dang_nhap_luc < self.cfg.nghi_dang_nhap_s as f64 {
                return Err("vua_thu".into());
            }
            tt.tk[i].dang_nhap_luc = now;
            tt.tk[i].home.clone()
        };
        let han = Instant::now() + Duration::from_secs(self.cfg.han_dang_nhap_s);
        // 1) URL OAuth do agy in ra
        let (luot, auth_url) = self.mo_login(&home).await?;

        // 2) nhờ dịch vụ đăng nhập tự động; chỉ gửi email + URL (mật khẩu/2FA do dịch vụ tự tra từ kho của nó).
        let ho_so: String = format!("agy-{}", email.to_lowercase().chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect::<String>());
        // Cùng client với đăng nhập web: qua bộ chặn SSRF chung, ghim IP đã phân giải, không theo chuyển hướng.
        let cau_hinh_dv = CauHinhMayDangNhap { base_url: dv.trim_end_matches('/').to_string(), khoa_dich_vu: khoa.to_string() };
        let (client, goc) = tao_client_dich_vu(&cau_hinh_dv, self.cfg.cho_phep_loopback).await.map_err(|_| "url_dich_vu_bi_chan")?;
        let goc = goc.as_str();
        self.kiem_home(&home)?;
        let r = client
            .post(format!("{goc}/v1/agy/onboard"))
            .bearer_auth(khoa)
            .json(&json!({"profile": ho_so, "email": email, "password": "", "totp_secret": "", "auth_url": auth_url}))
            .send()
            .await
            .map_err(|_| "dich_vu_loi")?;
        if !r.status().is_success() {
            return Err("dich_vu_loi".into());
        }
        let callback = loop {
            if Instant::now() >= han {
                return Err("het_gio".into());
            }
            tokio::time::sleep(Duration::from_millis(self.cfg.nhip_dang_nhap_ms)).await;
            self.kiem_home(&home)?;
            let r = client.get(format!("{goc}/v1/agy/{ho_so}/onboard-status")).bearer_auth(khoa).send().await.map_err(|_| "dich_vu_loi")?;
            if !r.status().is_success() {
                return Err("dich_vu_loi".into());
            }
            let j: Value = r.json().await.map_err(|_| "dich_vu_loi")?;
            match j.get("state").and_then(Value::as_str).unwrap_or("") {
                "success" => match j.get("callback_url").and_then(Value::as_str).filter(|u| u.starts_with(CALLBACK) && !u.chars().any(char::is_control)) {
                    Some(u) => break u.to_string(),
                    None => return Err("dich_vu_loi".into()),
                },
                // Cần người (mã 2FA, thử thách…): không đoán, báo đúng trạng thái.
                s @ ("failed" | "need_human" | "need_captcha" | "need_code" | "need_tap" | "none") => return Err(format!("can_nguoi:{s}")),
                _ => {}
            }
        };

        // 3) đưa URL callback cho agy
        self.xong_login(luot, &callback).await.map_err(str::to_string)
    }

    fn chay_login(&self, home: &str, co: &str) -> Result<(Child, DonCon), &'static str> {
        let thu_muc = std::env::temp_dir().join(format!("agy_login_{}_{}_{:x}", std::process::id(), DEM_THU_MUC.fetch_add(1, Ordering::SeqCst), rand::random::<u32>()));
        {
            use std::os::unix::fs::DirBuilderExt;
            std::fs::DirBuilder::new().mode(0o700).create(&thu_muc).map_err(|_| "khong_chay_duoc_agy")?;
        }
        let mut don = DonCon { pgid: None, thu_muc: thu_muc.clone() };
        self.kiem_home(home)?;
        let con = Command::new(&self.cfg.bin)
            .args(["login", co])
            .env_clear()
            .envs(self.moi_truong_con(home))
            .current_dir(&thu_muc)
            .stdin(if co == "--status" { Stdio::null() } else { Stdio::piped() })
            .stdout(Stdio::piped())
            .stderr(if co == "--status" { Stdio::piped() } else { Stdio::null() })
            .process_group(0)
            .kill_on_drop(true)
            .spawn()
            .map_err(|_| "khong_chay_duoc_agy")?;
        don.pgid = con.id();
        Ok((con, don))
    }

    /// Chạy `agy login --no-browser` trong HOME đã cho, trả tiến trình đang chờ kèm URL cấp quyền nó in ra.
    async fn mo_login(&self, home: &str) -> Result<(LuotMo, String), &'static str> {
        let (mut con, don) = self.chay_login(home, "--no-browser")?;
        let (Some(vao), Some(ra)) = (con.stdin.take(), con.stdout.take()) else { return Err("khong_chay_duoc_agy") };

        // Dòng đầu tiên bắt đầu bằng https://accounts.google.com/ là URL OAuth.
        let mut doc = tokio::io::BufReader::new(ra);
        let auth_url = tokio::time::timeout(Duration::from_secs(30), async {
            let mut dong = String::new();
            loop {
                dong.clear();
                if doc.read_line(&mut dong).await.ok()? == 0 {
                    return None;
                }
                let d = dong.trim();
                if d.starts_with("https://accounts.google.com/") {
                    return Some(d.to_string());
                }
            }
        })
        .await
        .ok()
        .flatten()
        .ok_or("khong_thay_url")?;
        let state = lay_state(&auth_url);
        Ok((LuotMo { con, vao, _ra: doc, don, home: home.to_string(), het: Instant::now() + HAN_MO, state }, auth_url))
    }

    /// Đưa URL quay về cho `agy` đang chờ (không bao giờ ghi nó vào log), chờ nó thoát, rồi kiểm lại bằng `login --status`.
    async fn xong_login(&self, mut l: LuotMo, callback: &str) -> Result<(), &'static str> {
        use tokio::io::AsyncWriteExt;
        self.kiem_home(&l.home)?;
        l.vao.write_all(format!("{callback}\n").as_bytes()).await.map_err(|_| "agy_tu_choi_ma")?;
        drop(l.vao);
        let thoat = tokio::time::timeout(Duration::from_secs(60), l.con.wait()).await.map_err(|_| "het_gio")?.map_err(|_| "agy_tu_choi_ma")?;
        l.don.pgid = None;
        if !thoat.success() {
            return Err("agy_tu_choi_ma");
        }
        if self.da_dang_nhap(&l.home).await? { Ok(()) } else { Err("chua_dang_nhap") }
    }

    /// Tự đăng nhập lại tài khoản thứ `i` (khi đang rảnh). Dùng cho nút «đăng nhập lại» và kiểm thử.
    pub async fn dang_nhap_tu_dong(&self, i: usize) -> Result<(), String> {
        {
            let mut tt = self.khoa();
            if i >= tt.tk.len() {
                return Err("khong_co_tai_khoan".into());
            }
            if tt.dang_tam_dung(&tt.tk[i]) {
                return Err("tam_dung".into());
            }
            if tt.tk[i].ban {
                return Err("dang_ban".into());
            }
            tt.tk[i].ban = true;
        }
        let _giu = GiuTaiKhoan { ncc: self, chi_so: i };
        self.dang_nhap_noi_bo(i).await
    }

    /// Đọc `/usage` của MỘT tài khoản bỏ qua đệm. Người gọi đã đánh dấu tài khoản bận (không chạy hai agy cùng HOME).
    async fn doc_han_muc_tk(&self, i: usize) -> bool {
        let home = {
            let tt = self.khoa();
            if !tt.duoc_dung(&tt.tk[i]) {
                return false;
            }
            tt.tk[i].home.clone()
        };
        if self.kiem_home(&home).is_err() {
            return false;
        }
        let r = self
            .chay(["-p", "/usage", "--output-format", "json", "--print-timeout", "30s", "--sandbox"].map(String::from).to_vec(), &home, 45)
            .await;
        if r.ma_thoat != Some(0) {
            tracing::warn!(tk = i, ma = ?r.ma_thoat, het_gio = r.het_gio, "agy: không đọc được /usage");
            return false;
        }
        let van_ban = match serde_json::from_slice::<Value>(&r.stdout) {
            Ok(j) => j.get("response").and_then(Value::as_str).unwrap_or("").to_string(),
            Err(_) => String::from_utf8_lossy(&r.stdout).into_owned(),
        };
        let hm = phan_tich_usage(&van_ban);
        if hm.is_empty() {
            tracing::warn!(tk = i, "agy: /usage không có dòng hạn mức nào đúng cấu trúc");
            return false;
        }
        let mut tt = self.khoa();
        if !tt.duoc_dung(&tt.tk[i]) || tt.tk[i].home != home {
            return false;
        }
        tt.tk[i].han_muc = Some(hm);
        tt.tk[i].han_muc_luc = bay_gio();
        true
    }

    /// Đọc `/usage` các tài khoản làm việc có đệm cũ và đang rảnh (không chạy hai agy cùng HOME). Đọc xong thấy cạn thì tài khoản
    /// kế bước vào, nên đọc thêm vài vòng; bể rất lớn mà cạn gần hết thì lượt gọi sau đọc tiếp.
    async fn cap_nhat_han_muc(&self, model: &str, da_thu: &HashSet<usize>) {
        let mut da_doc = HashSet::new();
        for _ in 0..4 {
            if !self.doc_vong(model, da_thu, &mut da_doc).await {
                return;
            }
        }
    }

    async fn doc_vong(&self, model: &str, da_thu: &HashSet<usize>, da_doc: &mut HashSet<usize>) -> bool {
        let can_doc: Vec<usize> = {
            let mut tt = self.khoa();
            let now = bay_gio();
            let mut v = Vec::new();
            for i in tt.chua_thu(model, da_thu) {
                let t = &mut tt.tk[i];
                if !t.ban && t.can_doc_lai(now, self.cfg.ttl_usage_s) && da_doc.insert(i) {
                    t.ban = true;
                    v.push(i);
                }
            }
            v
        };
        let co = !can_doc.is_empty();
        let doc = can_doc.into_iter().map(|i| async move {
            let _giu = GiuTaiKhoan { ncc: self, chi_so: i };
            self.doc_han_muc_tk(i).await;
        });
        futures_util::future::join_all(doc).await;
        co
    }

    /// (chỉ số tài khoản, "") hoặc (None, "ban" | "can"). Chọn tài khoản còn nhiều nhất, xoay vòng giữa các tài khoản ngang nhau.
    fn chon(&self, model: &str, da_thu: &HashSet<usize>) -> Result<usize, &'static str> {
        let mut tt = self.khoa();
        let n = tt.tk.len();
        let mut ung_vien: Vec<(u32, usize)> = Vec::new();
        let mut co_ban = false;
        for i in tt.chua_thu(model, da_thu) {
            let t = &tt.tk[i];
            let pt = t.con(model);
            if pt == 0 {
                continue;
            }
            if t.ban {
                co_ban = true;
                continue;
            }
            ung_vien.push((pt, i));
        }
        let Some(cao) = ung_vien.iter().map(|x| x.0).max() else {
            return Err(if co_ban { "ban" } else { "can" });
        };
        let vi_tri = tt.vi_tri;
        let chon = ung_vien.iter().filter(|x| x.0 == cao).map(|x| x.1).min_by_key(|i| (i + n - vi_tri) % n).unwrap_or(0);
        tt.vi_tri = (chon + 1) % n;
        tt.tk[chon].ban = true;
        Ok(chon)
    }

    /// Chọn và ĐÁNH DẤU BẬN trong cùng một đoạn giữ khoá. Còn hạn mức mà bận hết → chờ (có hạn) tới khi một cái rảnh.
    async fn muon(&self, model: &str, da_thu: &HashSet<usize>) -> Result<GiuTaiKhoan<'_>, &'static str> {
        let han = Instant::now() + Duration::from_secs(self.cfg.cho_tai_khoan_s);
        loop {
            let cho = self.giai_phong.notified();
            tokio::pin!(cho);
            cho.as_mut().enable();
            match self.chon(model, da_thu) {
                Ok(i) => return Ok(GiuTaiKhoan { ncc: self, chi_so: i }),
                Err("can") => return Err("can"),
                Err(ly_do) => {
                    let con = han.saturating_duration_since(Instant::now());
                    if con.is_zero() || tokio::time::timeout(con, cho).await.is_err() {
                        return Err(ly_do);
                    }
                }
            }
        }
    }

    fn thu_lai_sau(&self, model: &str) -> u64 {
        let now = bay_gio();
        let tt = self.khoa();
        let song = tt.song();
        let moc = tt.tk.iter().filter(|t| tt.duoc_dung(t) && tt.models.co(&song, &t.home, model)).map(|t| t.nghi_den(model)).filter(|m| *m > 0.0).fold(f64::INFINITY, f64::min);
        if moc.is_finite() { ((moc - now + 0.999) as u64).max(1) } else { 3600 }
    }

    async fn chat_noi_bo(&self, than: &Value, stream: bool) -> Result<PhanHoiChat, LoiApi> {
        // Dùng chung một trần cho cả việc đo hạn mức, đổi tài khoản và đăng nhập lại.
        tokio::time::timeout(Duration::from_secs(TRAN_CHAT_S), self.chay_chat(than, stream))
            .await
            .map_err(|_| loi_openai(504, "agy vượt trần thời gian — tiến trình đã bị dừng.", "timeout"))?
    }

    async fn chay_chat(&self, than: &Value, stream: bool) -> Result<PhanHoiChat, LoiApi> {
        let tien_to = format!("{}/", self.tien_to());
        let model_tho = than.get("model").and_then(Value::as_str).filter(|m| !m.is_empty()).ok_or_else(|| loi_openai(400, "Thiếu trường «model».", "invalid_request"))?;
        let model = model_tho.strip_prefix(&tien_to).unwrap_or(model_tho).to_string();
        let messages = than
            .get("messages")
            .and_then(Value::as_array)
            .filter(|m| !m.is_empty())
            .ok_or_else(|| loi_openai(400, "Thiếu trường «messages» (danh sách khác rỗng).", "invalid_request"))?;
        crate::nha_cung_cap::chi_nhan_chu(than)?;
        let noi_dung = ghep_messages(messages)?;
        let prompt = format!("{LOI_DAN}\n\n{noi_dung}");
        kiem_prompt(&prompt, self.cfg.prompt_toi_da)?;
        self.kiem_tat_ca_tam_dung()?;
        if self.so_song() == 0 {
            return Err(self.loi_can_dang_nhap());
        }
        // Id model chỉ dùng khi KHỚP danh mục của agy: chuỗi lạ không bao giờ tới dòng lệnh.
        let co = |ds: Vec<ThongTinModel>| ds.iter().any(|m| m.id == model);
        let da_biet = co(self.khoa().danh_muc());
        if !da_biet {
            self.khoa().models.hoi_lai_neu_trong();
        }
        if !da_biet && !co(self.lam_moi_models().await?) {
            // Còn tài khoản đang bận nên chưa hỏi được danh sách của nó: chưa thể nói là không có.
            let chua_hoi = { let tt = self.khoa(); tt.tk.iter().any(|t| tt.duoc_dung(t) && !tt.models.da_hoi(&t.home)) };
            if chua_hoi {
                let tin = "Còn tài khoản đang bận, chưa đọc được danh sách model của nó — thử lại sau ít giây.";
                return Err(loi_openai(503, tin, "accounts_busy").voi_tieu_de("Retry-After", "5"));
            }
            return Err(loi_openai(404, format!("Model {model:?} không có trong danh mục của agy."), "model_not_found"));
        }
        let kem_usage = stream && than.pointer("/stream_options/include_usage") == Some(&Value::Bool(true));

        let busy = || loi_openai(503, "Mọi tài khoản còn hạn mức đang bận một yêu cầu khác — thử lại sau ít giây.", "accounts_busy").voi_tieu_de("Retry-After", "5");
        // Chỗ trong trần chung cũng chờ CÓ HẠN: khách xếp hàng vô hạn rồi bỏ đi vẫn bị chạy một lượt tốn hạn mức cho không ai.
        let _cho = match self.tran.try_acquire() {
            Ok(p) => p,
            Err(_) => match tokio::time::timeout(Duration::from_secs(self.cfg.cho_tai_khoan_s), self.tran.acquire()).await {
                Ok(Ok(p)) => p,
                _ => {
                    self.kiem_tat_ca_tam_dung()?;
                    return Err(busy());
                }
            },
        };
        let han = TRAN_CHAT_S;
        let mut da_thu = HashSet::new();
        let mut da_dang_nhap_lai: HashSet<usize> = HashSet::new();
        let mut loi_truoc = None;
        let (phan_hoi, usage) = loop {
            drop(self.doc_nen.lock().await);
            self.cap_nhat_han_muc(&model, &da_thu).await;
            let giu = match self.muon(&model, &da_thu).await {
                Ok(g) => g,
                Err("ban") => {
                    self.kiem_tat_ca_tam_dung()?;
                    return Err(busy());
                }
                Err(_) => {
                    self.kiem_tat_ca_tam_dung()?;
                    if let Some(loi) = loi_truoc {
                        return Err(loi);
                    }
                    let giay = self.thu_lai_sau(&model);
                    return Err(loi_openai(429, format!("Không tài khoản nào còn hạn mức cho model {model:?}. Thử lại sau {giay} giây."), "rate_limit_exceeded")
                        .voi_tieu_de("Retry-After", giay.to_string()));
                }
            };
            // Ghi đã thử ngay khi mượn: tạm dừng bật/tắt cũng không chọn lại cùng tài khoản.
            da_thu.insert(giu.chi_so);
            let home = self.khoa().tk[giu.chi_so].home.clone();
            if self.kiem_home(&home).is_err() {
                continue;
            }
            let r = self
                .chay(
                    vec![
                        "-p".into(),
                        prompt.clone(),
                        "--model".into(),
                        model.clone(),
                        "--mode".into(),
                        "accept-edits".into(),
                        "--sandbox".into(),
                        "--output-format".into(),
                        "stream-json".into(),
                        "--print-timeout".into(),
                        format!("{han}s"),
                    ],
                    &home,
                    han,
                )
                .await;
            tracing::info!(tk = giu.chi_so, model = %model, ma = ?r.ma_thoat, "agy: xong một lượt");
            let loi = match phan_loai(&r, han) {
                Ok(kq) => {
                    crate::luong_dung::bao_phuc_vu(&self.khoa().tk[giu.chi_so].email);
                    crate::luong_dung::nhan_usage()(&kq.1);
                    break kq;
                }
                Err(l) => l,
            };
            // Lượt hỏng KHÔNG nói lý do. Muốn biết có phải tài khoản vừa cạn hạn mức giữa hai lần đọc đệm không thì
            // hỏi lại `/usage` (cấu trúc, không dò chữ trong lỗi): cạn thật thì đổi sang tài khoản kế, chưa có byte nào gửi cho khách.
            if loi.code.as_deref() != Some("upstream_error") {
                return Err(loi);
            }
            if self.kiem_home(&home).is_err() {
                continue;
            }
            let truoc = self.khoa().tk[giu.chi_so].con(&model);
            self.doc_han_muc_tk(giu.chi_so).await;
            if self.kiem_home(&home).is_err() {
                continue;
            }
            let sau = self.khoa().tk[giu.chi_so].con_da_do(&model);
            // Tài khoản vừa tới mốc hồi sẽ được đọc lại ở vòng kế.
            let con_tk = || !self.khoa().chua_thu(&model, &da_thu).is_empty();
            if truoc > 0 && sau == Some(0) && con_tk() {
                tracing::warn!(tk = giu.chi_so, model = %model, "agy: tài khoản vừa cạn hạn mức, đổi tài khoản khác");
                loi_truoc.get_or_insert(loi);
                continue;
            }
            // Không phải hết hạn mức: có thể phiên đăng nhập hết hạn. `login --status` trả lời bằng mã thoát; nếu mất phiên
            // thì tự đăng nhập lại (không dán mã) rồi chạy lại lượt, mỗi tài khoản tối đa một lần cho mỗi yêu cầu.
            let can_dang_nhap = if da_dang_nhap_lai.contains(&giu.chi_so) {
                false
            } else {
                match self.da_dang_nhap(&home).await {
                    Ok(da_dang_nhap) => !da_dang_nhap,
                    Err("tam_dung") => continue,
                    // Lỗi thực thi hoặc hết giờ: thử tài khoản kế thay vì trả 502 ngay.
                    Err(_) => {
                        if con_tk() {
                            loi_truoc.get_or_insert(loi);
                            continue;
                        }
                        return Err(loi);
                    }
                }
            };
            if self.kiem_home(&home).is_err() {
                continue;
            }
            if can_dang_nhap {
                da_dang_nhap_lai.insert(giu.chi_so);
                // Tài khoản nối từ trang Tài khoản: báo hỏng để trang đó đăng nhập lại, lượt này chuyển sang tài khoản kế.
                if self.bao_chet(giu.chi_so) {
                    if self.so_song() == 0 {
                        return Err(self.loi_can_dang_nhap());
                    }
                    loi_truoc.get_or_insert(loi);
                    continue;
                }
                match self.dang_nhap_noi_bo(giu.chi_so).await {
                    Ok(()) => {
                        tracing::info!(tk = giu.chi_so, "agy: đã tự đăng nhập lại, chạy lại lượt");
                        da_thu.remove(&giu.chi_so); // Cho phép thử lại sau khi đăng nhập.
                        continue;
                    }
                    Err(ma) if ma == "tam_dung" => continue,
                    Err(ma) => {
                        tracing::warn!(tk = giu.chi_so, ma = %ma, "agy: tự đăng nhập lại không thành");
                        if con_tk() {
                            loi_truoc.get_or_insert(loi);
                            continue;
                        }
                    }
                }
            } else if sau.is_none() && con_tk() {
                loi_truoc.get_or_insert(loi);
                continue;
            }
            return Err(loi_truoc.unwrap_or(loi));
        };
        let ten_hien = format!("{tien_to}{model}");
        Ok(dung_phan_hoi(&ten_hien, &phan_hoi, &usage, stream, kem_usage))
    }
}

#[cfg(test)]
mod thu_doi_tai_khoan {
    use super::*;
    include!("../tests/chung_module/chuong_trinh_gia.rs");

    #[test]
    fn state_viet_khac_kieu_van_la_mot_luot() {
        let a = lay_state("https://accounts.google.com/o/oauth2/auth?client_id=x&state=ab%2Bc%3D%3D");
        assert_eq!(a.as_deref(), Some("ab+c=="));
        assert_eq!(a, lay_state("https://antigravity.google/oauth-callback?state=ab%2Bc==&code=y#z"));
        assert_eq!(lay_state("https://antigravity.google/oauth-callback?code=y&state="), None);
    }

    /// CLI giả: tài khoản đầu mất phiên, tài khoản kế cạn sau lượt chat, tài khoản cuối trả lời.
    fn be(so: usize, trang_thai: &str) -> (HomeMoi, Arc<AgyCli>) {
        let goc = std::env::temp_dir().join(format!("agy-thu-{}-{:x}", std::process::id(), rand::random::<u64>()));
        std::fs::create_dir(&goc).expect("tạo thư mục thử");
        let don = HomeMoi(Some(goc.clone()), Arc::new(()));
        let bin = goc.join("agy");
        let ma = r#"#!/bin/sh
case "$1" in
    models) printf 'gemini-gia\tGemini giả\n'; exit 0 ;;
    login)
        case "$HOME" in
            */0) __TRANG_THAI__ ;;
            *) exit 0 ;;
        esac ;;
esac
if [ "$2" = /usage ]; then
    case "$HOME" in
        */0) con=90 ;;
        */1) con=80; if [ -f "$HOME/da_chat" ]; then con=0; fi ;;
        *) con=50 ;;
    esac
    printf 'Gemini Models\tWeekly\t%s%%\t2099-01-01T00:00:00Z\n' "$con"
    exit 0
fi
echo 1 >> "$HOME/da_chat"
case "$HOME" in
    */0|*/1) exit 7 ;;
esac
printf '%s\n' '{"event":"result","result":{"status":"SUCCESS","response":"đã trả lời"}}'
"#;
        ghi_chuong_trinh(&bin, ma.replace("__TRANG_THAI__", trang_thai));
        let tk = (0..so).map(|i| {
            let home = goc.join(i.to_string());
            std::fs::create_dir(&home).expect("tạo HOME");
            TaiKhoan::moi(home.to_string_lossy().into_owned(), format!("tk-gia-{i}"), true, false)
        }).collect();
        let cfg = CauHinhAgy {
            bin: bin.to_string_lossy().into_owned(),
            homes: vec![],
            toi_da_dong_thoi: 1,
            han_gio_s: 20,
            han_them_s: 5,
            cho_tai_khoan_s: 0,
            prompt_toi_da: 120 * 1024,
            giu_bien: vec![],
            ttl_models_s: 600,
            ttl_usage_s: 60,
            emails: vec![],
            may_dang_nhap_url: None,
            may_dang_nhap_khoa: None,
            cho_phep_loopback: false,
            han_dang_nhap_s: 10,
            nhip_dang_nhap_ms: 50,
            nghi_dang_nhap_s: 600,
            kho: None,
        };
        (don, AgyCli::khoi_tao_voi(cfg, tk))
    }

    fn yeu_cau() -> Value {
        json!({"model": "antigravity/gemini-gia", "messages": [{"role": "user", "content": "thử"}]})
    }

    #[tokio::test]
    async fn test_kiem_phien_bi_giet_hoac_loi_khong_bao_chet() {
        for trang_thai in ["kill -TERM $$", "exit 2"] {
            let (_don, a) = be(1, trang_thai);
            let loi = a.chat(&yeu_cau(), false).await.expect_err("lượt chat hỏng");
            assert_eq!(loi.code.as_deref(), Some("upstream_error"));
            assert!(a.phien_hong().is_empty());
            assert_eq!(a.dung_duoc("tk-gia-0"), Some(true));
        }
    }

    #[tokio::test]
    async fn test_kiem_phien_bao_mat_phien_tren_stderr() {
        let (_don, a) = be(1, "echo \"Error: not signed in; run 'agy login' to sign in\" >&2; exit 1");
        let loi = a.chat(&yeu_cau(), false).await.expect_err("mất phiên");
        assert_eq!(loi.code.as_deref(), Some("no_account_available"));
        assert_eq!(a.phien_hong(), ["tk-gia-0"]);
        assert_eq!(a.dung_duoc("tk-gia-0"), Some(false));
    }

    #[tokio::test]
    async fn test_kiem_phien_loi_mang_tren_stderr_khong_bao_chet() {
        let (_don, a) = be(1, "echo 'network error' >&2; exit 1");
        let loi = a.chat(&yeu_cau(), false).await.expect_err("lượt chat hỏng");
        assert_eq!(loi.code.as_deref(), Some("upstream_error"));
        assert!(a.phien_hong().is_empty());
        assert_eq!(a.dung_duoc("tk-gia-0"), Some(true));
    }

    #[tokio::test]
    async fn test_kiem_phien_ma_mot_khong_xac_nhan_mat_phien() {
        for trang_thai in ["exit 1", "echo 'network error'; exit 1", "echo 'cannot determine whether logged out'; exit 1"] {
            let (_don, a) = be(1, trang_thai);
            let loi = a.chat(&yeu_cau(), false).await.expect_err("lượt chat hỏng");
            assert_eq!(loi.code.as_deref(), Some("upstream_error"));
            assert!(a.phien_hong().is_empty());
            assert_eq!(a.dung_duoc("tk-gia-0"), Some(true));
        }
    }

    #[tokio::test]
    async fn test_het_han_khong_can_yeu_cau_moi_van_don_login_va_home() {
        let (don, a) = be(1, "echo 'https://accounts.google.com/thu'; exec sleep 30");
        let duong = don.0.as_ref().expect("thư mục thử").join("0");
        let home = HomeMoi(Some(duong.clone()), Arc::new(()));
        let email = "tk-gia-cho".to_string();
        a.khoa().dang_noi.insert(email.clone(), Arc::downgrade(&home.1));
        let (mut luot, url) = a.mo_login(duong.to_str().expect("HOME")).await.expect("mở đăng nhập");
        let pid = luot.con.id().expect("mã tiến trình");
        let thu_muc = luot.don.thu_muc.clone();
        let tien_trinh = PathBuf::from(format!("/proc/{pid}"));
        assert!(tien_trinh.exists() && duong.is_dir() && thu_muc.is_dir());
        luot.het = Instant::now() + Duration::from_millis(100);
        assert!(a.cho_nhan_url(email.clone(), luot, home, url).expect("giữ lượt").is_some());
        tokio::time::timeout(Duration::from_secs(5), async {
            while duong.exists() || thu_muc.exists() || tien_trinh.exists() {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        }).await.expect("hết hạn phải dọn tiến trình và cả hai thư mục");
        assert!(!a.khoa_mo().contains_key(&email));
    }

    #[tokio::test]
    async fn test_hen_gio_luot_cu_khong_don_luot_moi() {
        let (don, a) = be(1, "echo 'https://accounts.google.com/thu'; exec sleep 30");
        let goc = don.0.as_ref().expect("thư mục thử");
        let duong = goc.join("0");
        let email = "tk-gia-hen".to_string();
        let mut het_cu = Instant::now();
        for i in 0..2 {
            let thu_muc = goc.join(format!("cho-{i}"));
            std::fs::create_dir(&thu_muc).expect("tạo HOME");
            let home = HomeMoi(Some(thu_muc), Arc::new(()));
            a.khoa().dang_noi.insert(email.clone(), Arc::downgrade(&home.1));
            let (mut luot, url) = a.mo_login(duong.to_str().expect("HOME")).await.expect("mở đăng nhập");
            if i == 0 {
                het_cu = Instant::now() + Duration::from_millis(200);
                luot.het = het_cu;
            }
            assert!(a.cho_nhan_url(email.clone(), luot, home, url).expect("giữ lượt").is_some());
        }
        tokio::time::sleep_until((het_cu + Duration::from_millis(100)).into()).await;
        assert!(!goc.join("cho-0").exists());
        assert!(goc.join("cho-1").is_dir());
        assert!(a.khoa_mo().contains_key(&email));
    }

    #[tokio::test]
    async fn test_mat_phien_roi_can_han_muc_van_thu_tai_khoan_thu_ba() {
        let (don, a) = be(3, "echo 'not signed in'; exit 1");
        let ph = a.chat(&yeu_cau(), false).await.expect("tài khoản thứ ba trả lời");
        let PhanHoiChat::Json(b) = ph else { panic!("cần JSON") };
        let j: Value = serde_json::from_slice(&b).expect("JSON");
        assert_eq!(j["choices"][0]["message"]["content"], "đã trả lời");
        assert_eq!(a.phien_hong(), ["tk-gia-0"]);
        for i in 0..3 {
            let tep = don.0.as_ref().expect("thư mục thử").join(i.to_string()).join("da_chat");
            assert_eq!(std::fs::read_to_string(tep).expect("đã chat"), "1\n");
        }
    }

    #[tokio::test]
    async fn test_ho_la_thu_tiep_qua_nhom_lam_viec() {
        let (don, a) = be(4, "exit 0");
        let goc = don.0.as_ref().expect("thư mục thử");
        let bin = goc.join("agy");
        let ma = std::fs::read_to_string(&bin).expect("đọc CLI giả");
        let ma = ma.replace("Gemini Models", "Họ khác").replace("*/0|*/1) exit 7", "*/0|*/1|*/2) exit 7");
        ghi_chuong_trinh(&bin, ma);
        a.chat(&yeu_cau(), false).await.expect("tài khoản thứ tư trả lời");
        for i in 0..4 {
            let tep = goc.join(i.to_string()).join("da_chat");
            assert_eq!(std::fs::read_to_string(tep).expect("đã chat"), "1\n");
        }
        assert!(a.phien_hong().is_empty());
    }

    #[tokio::test]
    async fn test_ho_la_het_tai_khoan_chua_thu_giu_loi_thuong_nguon() {
        let (don, a) = be(2, "exit 0");
        let goc = don.0.as_ref().expect("thư mục thử");
        let bin = goc.join("agy");
        let ma = std::fs::read_to_string(&bin).expect("đọc CLI giả");
        ghi_chuong_trinh(&bin, ma.replace("Gemini Models", "Họ khác"));
        let loi = a.chat(&yeu_cau(), false).await.expect_err("cả hai lượt đều hỏng");
        assert_eq!((loi.ma, loi.code.as_deref()), (502, Some("upstream_error")));
        for i in 0..2 {
            let tep = goc.join(i.to_string()).join("da_chat");
            assert_eq!(std::fs::read_to_string(tep).expect("đã chat"), "1\n");
        }
    }

    #[tokio::test]
    async fn test_han_muc_hoi_giua_luot_chat() {
        let (don, a) = be(3, "exit 0");
        let goc = don.0.as_ref().expect("thư mục thử");
        let bin = goc.join("agy");
        let ma = std::fs::read_to_string(&bin).expect("đọc CLI giả");
        let ma = ma.replace("echo 1 >>", r#"if [ "$HOME" = "${HOME%/*}/1" ]; then
    : > "$HOME/dang_chat"
    while [ ! -f "$HOME/tiep" ]; do sleep 0.01; done
fi
echo 1 >>"#);
        ghi_chuong_trinh(&bin, ma);
        {
            let mut tt = a.khoa();
            tt.tam_dung.insert("tk-gia-0".into());
            tt.tk[2].han_muc = Some(phan_tich_usage("Gemini Models\tWeekly\t0%\t2099-01-01T00:00:00Z"));
            tt.tk[2].han_muc_luc = bay_gio();
        }
        let b = a.clone();
        let chat = tokio::spawn(async move { b.chat(&yeu_cau(), false).await });
        tokio::time::timeout(Duration::from_secs(5), async {
            while !goc.join("1/dang_chat").exists() {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        }).await.expect("tài khoản đầu đang chat");
        // Mốc hồi của tài khoản kế vừa qua, đệm vẫn còn 0%.
        {
            let mut tt = a.khoa();
            let hm = tt.tk[2].han_muc.as_mut().expect("đệm hạn mức");
            hm.get_mut("Gemini Models").expect("họ Gemini")[0].moc_ts = Some(bay_gio() - 1.0);
        }
        std::fs::write(goc.join("1/tiep"), "").expect("cho chat chạy tiếp");
        chat.await.expect("chờ chat").expect("tài khoản vừa hồi trả lời");
        assert_eq!(std::fs::read_to_string(goc.join("2/da_chat")).expect("đã chat"), "1\n");
        assert_eq!(a.khoa().tk[2].con("gemini-gia"), 50);
    }
}

impl AgyCli {
    fn loi_can_dang_nhap(&self) -> LoiApi {
        if let Err(loi) = self.kiem_tat_ca_tam_dung() {
            return loi;
        }
        loi_openai(503, "Mọi tài khoản Antigravity đều cần đăng nhập lại.", "no_account_available")
    }

    /// Đánh dấu phiên hỏng nếu là tài khoản do trang Tài khoản quản lý. `false` = HOME khai sẵn, giữ cách xử lý cũ.
    fn bao_chet(&self, i: usize) -> bool {
        let mut tt = self.khoa();
        if tt.dang_tam_dung(&tt.tk[i]) {
            return false;
        }
        if !tt.tk[i].quan_ly {
            return false;
        }
        tt.tk[i].chet = true;
        tracing::warn!(tk = i, "agy: phiên của một tài khoản không còn dùng được, chuyển sang tài khoản kế");
        let _ = self.luu(&tt);
        true
    }

    fn khoa_mo(&self) -> std::sync::MutexGuard<'_, HashMap<String, (LuotMo, HomeMoi)>> {
        self.dang_mo.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Tạo HOME trống cho một lượt nối, kèm cài đặt hộp cát của `agy` như README cầu nối.
    fn tao_home(&self, email: &str) -> Result<HomeMoi, String> {
        use sha2::{Digest as _, Sha256};
        use std::os::unix::fs::DirBuilderExt as _;
        let kho = self.cfg.kho.as_ref().ok_or("chưa có kho tài khoản")?;
        let bam: String = Sha256::digest(email.as_bytes()).iter().take(12).map(|b| format!("{b:02x}")).collect();
        let home = kho::duong_an_toan_trong_goc(&kho.data_dir, THU_MUC)?.join(format!("{bam}-{:08x}", rand::random::<u32>()));
        let ra = HomeMoi(Some(home.clone()), Arc::new(()));
        let cai_dat = home.join(".gemini/antigravity-cli");
        std::fs::DirBuilder::new().recursive(true).mode(0o700).create(&cai_dat).map_err(|e| e.to_string())?;
        let noi_dung = json!({"toolPermission": "proceed-in-sandbox", "enableTerminalSandbox": true}).to_string();
        std::fs::write(cai_dat.join("settings.json"), noi_dung).map_err(|e| e.to_string())?;
        Ok(ra)
    }

    async fn xin_url(&self, email: &str) -> Result<Option<String>, LoiApi> {
        let email = email.trim().to_lowercase();
        let loi = |ma: &str| loi_openai(503, format!("Chưa mở được đăng nhập Antigravity ({ma})."), "cli_unavailable");
        let home = {
            let mut tt = self.khoa();
            if tt.tam_dung.contains(&email) {
                return Err(loi_openai(503, "Tài khoản Antigravity đang tạm dừng.", "account_paused"));
            }
            tt.dang_noi.retain(|_, ma| ma.strong_count() > 0);
            let cua = tt.cua(&email);
            let cho = tt.dang_noi.keys().filter(|e| *e != &email && tt.cua(e).is_none()).count();
            let du = tt.tk.iter().filter(|t| !t.bo).count() + cho >= TOI_DA_MOI_LOAI;
            if cua.is_some_and(|i| tt.tk[i].song()) || (cua.is_none() && du) {
                return Ok(None);
            }
            let home = self.tao_home(&email).map_err(|e| loi(&e))?;
            tt.dang_noi.insert(email.clone(), Arc::downgrade(&home.1));
            self.khoa_mo().remove(&email);
            home
        };
        let duong = home.0.as_ref().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
        let (luot, url) = self.mo_login(&duong).await.map_err(loi)?;
        self.cho_nhan_url(email, luot, home, url)
    }

    fn cho_nhan_url(&self, email: String, mut luot: LuotMo, home: HomeMoi, url: String) -> Result<Option<String>, LoiApi> {
        luot.state = lay_state(&url);
        let het = luot.het;
        let ma = Arc::downgrade(&home.1);
        {
            // Giữ khoá bể tới khi chèn xong để lượt bị huỷ không đè lượt mới.
            let tt = self.khoa();
            if tt.tam_dung.contains(&email) {
                return Err(loi_openai(503, "Tài khoản Antigravity đang tạm dừng.", "account_paused"));
            }
            if !tt.dang_noi.get(&email).is_some_and(|m| m.ptr_eq(&ma)) {
                return Ok(None);
            }
            self.khoa_mo().insert(email.clone(), (luot, home));
        }
        let me = self.tu_than.clone();
        tokio::spawn(async move {
            tokio::time::sleep_until(het.into()).await;
            if let Some(me) = me.upgrade() {
                let mut mo = me.khoa_mo();
                if mo.get(&email).is_some_and(|(_, h)| ma.ptr_eq(&Arc::downgrade(&h.1))) {
                    mo.remove(&email);
                }
            }
        });
        Ok(Some(url))
    }

    async fn nhan_url(&self, email: &str, url: &str) -> Result<(), String> {
        let email = email.trim().to_lowercase();
        let (luot, mut home) = {
            let tt = self.khoa();
            let mut mo = self.khoa_mo();
            // Callback của lượt cũ (state khác, hoặc thiếu state khi lượt chờ có state) bị từ chối
            // ngay trong cùng khoá, không lấy lượt đang chờ ra khỏi danh sách.
            if let Some((l, _)) = mo.get(&email)
                && let Some(cho) = &l.state
                && lay_state(url).as_ref() != Some(cho)
            {
                return Err("lượt cấp quyền đã hết hạn".into());
            }
            mo.remove(&email).filter(|(l, h)| {
                l.het > Instant::now() && tt.dang_noi.get(&email).is_some_and(|ma| ma.ptr_eq(&Arc::downgrade(&h.1)))
            }).ok_or("lượt cấp quyền đã hết hạn")?
        };
        if !url.starts_with(CALLBACK) || url.chars().any(char::is_control) {
            return Err("trang cấp quyền trả về địa chỉ lạ".into());
        }
        self.xong_login(luot, url).await.map_err(|ma| match ma {
            "agy_tu_choi_ma" => "Antigravity không nhận quyền vừa cấp".to_string(),
            "chua_dang_nhap" => "Antigravity chưa ghi nhận phiên đăng nhập".to_string(),
            _ => "Antigravity trả lời quá lâu".to_string(),
        })?;
        let mut tt = self.khoa();
        if tt.tam_dung.contains(&email) {
            return Err("tài khoản đang tạm dừng".into());
        }
        if !tt.dang_noi.get(&email).is_some_and(|ma| ma.ptr_eq(&Arc::downgrade(&home.1))) {
            return Err("lượt cấp quyền đã hết hạn".into());
        }
        let moi = home.0.as_ref().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
        // Giữ khoá tới khi ghi xong; ghi hỏng thì trả nguyên tài khoản cũ.
        let cu = tt.cua(&email);
        let mut tk = TaiKhoan::moi(moi, email, true, false);
        if let Some(i) = cu {
            tk.ban = tt.tk[i].ban;
            let bo = std::mem::replace(&mut tt.tk[i], tk);
            if let Err(loi) = self.luu(&tt) {
                tt.tk[i] = bo;
                return Err(loi);
            }
            let _ = std::fs::remove_dir_all(bo.home);
        } else {
            tt.tk.push(tk);
            if let Err(loi) = self.luu(&tt) {
                tt.tk.pop();
                return Err(loi);
            }
        }
        home.0 = None;
        drop(tt);
        self.lam_moi_models_nen();
        self.doc_han_muc_nen();
        Ok(())
    }
}

/// Đăng ký Antigravity: các HOME khai trong `AGY_HOMES` cùng tài khoản nối từ trang Tài khoản. Kho hỏng thì KHÔNG chạy phần
/// tài khoản đã nối, để không ghi đè.
pub fn dang_ky(mut cfg: CauHinhAgy, cau_hinh: &CauHinh, bo_giai_ma: &dyn BoGiaiMaKhoa, so: &SoNhaCungCap) {
    let doc = kho::doc_tep_bi_mat_rel_json(cau_hinh, TEP_TAI_KHOAN, bo_giai_ma)
        .and_then(|k| Ok((k.unwrap_or(Value::Null), kho::duong_an_toan_trong_goc(&cau_hinh.data_dir, THU_MUC)?)));
    let mut quan_ly = Vec::new();
    match doc {
        Ok((luu, goc)) => {
            for d in luu["tai_khoan"].as_array().into_iter().flatten() {
                let (Some(email), Some(ho_so)) = (d["email"].as_str(), d["ho_so"].as_str()) else { continue };
                if ho_so.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-') && !ho_so.is_empty() {
                    quan_ly.push(TaiKhoan::moi(goc.join(ho_so).to_string_lossy().into_owned(), email.to_string(), true, d["chet"] == true));
                }
            }
            cfg.kho = Some(cau_hinh.clone());
        }
        Err(e) => tracing::warn!(loi = %e, "agy: không đọc được kho tài khoản đã nối"),
    }
    let a = AgyCli::khoi_tao_voi(cfg, quan_ly);
    a.lam_moi_models_nen();
    a.doc_han_muc_nen();
    so.dang_ky(a);
}

impl LienKetTaiKhoan for AgyCli {
    fn duong(&self) -> &'static str {
        "antigravity"
    }

    fn ten_duong(&self) -> &'static str {
        "Antigravity"
    }

    fn bang_ma(&self) -> bool {
        false
    }

    fn bat_dau<'a>(&'a self, _email: &'a str) -> BoxFutureLienKet<'a> {
        Box::pin(async { Err(loi_openai(409, "Antigravity không dùng mã: bấm «Đăng nhập tự động» ở tài khoản Google này là tự nối.", "khong_dung_ma")) })
    }

    fn tien_do(&self, email: &str) -> TienDoLienKet {
        if self.dung_duoc(email) == Some(true) { TienDoLienKet::Xong } else { TienDoLienKet::ChuaBatDau }
    }

    fn dung_duoc(&self, email: &str) -> Option<bool> {
        let tt = self.khoa();
        tt.cua(email).map(|i| tt.tk[i].song())
    }

    /// Cửa sổ còn ít nhất trong mọi họ model; chưa đọc `/usage` lần nào thì chưa có số.
    fn han_muc(&self, email: &str) -> Option<Value> {
        let tt = self.khoa();
        let t = &tt.tk[tt.cua(email)?];
        let hm = t.han_muc.as_ref()?;
        let it = hm.values().flatten().min_by_key(|w| w.phan_tram)?;
        let het = hm.values().all(|ds| ds.iter().any(|w| w.phan_tram == 0));
        Some(json!({"goi": null, "da_dung_pct": 100_u32.saturating_sub(it.phan_tram), "hoi_luc": it.moc_ts.map(|m| m as u64), "het": het,
            "luot": null, "token": null, "luc_do": t.han_muc_luc as u64}))
    }

    fn cac_muc(&self, email: &str) -> Vec<Value> {
        let tt = self.khoa();
        let Some(i) = tt.cua(email) else { return Vec::new() };
        let t = &tt.tk[i];
        let Some(hm) = &t.han_muc else { return Vec::new() };
        let mut ds = Vec::new();
        for (ho, cua_so) in hm {
            for w in cua_so {
                ds.push(json!({
                    "ten": format!("{ho}, {}", w.ten),
                    "nhan": format!("{ho}, {}", ten_cua_so(&w.ten)),
                    "da_dung_pct": 100_u32.saturating_sub(w.phan_tram),
                    "reset_luc": w.moc_ts.map(|m| m as u64),
                    "het": w.phan_tram == 0,
                    "luc_do": t.han_muc_luc as u64,
                }));
            }
        }
        ds.sort_by(|a, b| a["nhan"].as_str().cmp(&b["nhan"].as_str()));
        ds
    }

    fn do_lai<'a>(&'a self, email: &'a str) -> Option<BoxFutureNhan<'a>> {
        Some(Box::pin(async move {
            let i = {
                let mut tt = self.khoa();
                let i = tt.cua(email).ok_or("không có tài khoản")?;
                if tt.tk[i].ban {
                    return Err("tài khoản đang trả lời, thử lại sau".into());
                }
                if tt.dang_tam_dung(&tt.tk[i]) {
                    return Err("tài khoản đang tạm dừng".into());
                }
                if !tt.tk[i].song() {
                    return Err("tài khoản cần đăng nhập lại".into());
                }
                tt.tk[i].ban = true;
                i
            };
            let giu = GiuTaiKhoan { ncc: self, chi_so: i };
            if !self.doc_han_muc_tk(i).await {
                return Err("không đọc được hạn mức".into());
            }
            // Người dùng bấm kiểm tra lại thường vì vừa đổi gói: hỏi lại luôn model của tài khoản này.
            drop(giu);
            {
                let mut tt = self.khoa();
                let home = tt.tk[i].home.clone();
                tt.models.hoi_lai_ngay(&home);
            }
            self.lam_moi_models_nen();
            Ok(())
        }))
    }

    fn go(&self, email: &str) -> Result<(), String> {
        let email = email.trim().to_lowercase();
        let mut tt = self.khoa();
        tt.dang_noi.remove(&email);
        self.khoa_mo().remove(&email);
        // Lần gỡ trước hỏng giữa chừng thì tài khoản đã thôi dùng nhưng còn trên đĩa: xoá lại phải làm nốt.
        let da_bo = |t: &TaiKhoan| t.quan_ly && t.email.eq_ignore_ascii_case(&email);
        let Some(i) = tt.cua(&email).or_else(|| tt.tk.iter().rposition(da_bo)) else { return Ok(()) };
        tt.tk[i].bo = true;
        // Lưu danh sách và xoá phiên độc lập: một việc hỏng vẫn làm việc kia, vẫn thôi dùng trong bộ nhớ.
        let luu = self.luu(&tt).map_err(|_| "không lưu được danh sách khi gỡ tài khoản".to_string());
        let xoa = if tt.tk[i].ban {
            Ok(())
        } else {
            match std::fs::remove_dir_all(&tt.tk[i].home) {
                Ok(()) => Ok(()),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
                Err(_) => Err("không xoá được phiên của tài khoản đã gỡ".to_string()),
            }
        };
        luu?;
        xoa
    }

    fn mo_dang_nhap<'a>(&'a self, email: &'a str) -> BoxFutureMo<'a> {
        Box::pin(self.xin_url(email))
    }

    fn nhan_dang_nhap<'a>(&'a self, email: &'a str, url: &'a str) -> BoxFutureNhan<'a> {
        Box::pin(self.nhan_url(email, url))
    }
}

/// messages OpenAI → văn bản có nhãn vai. Kiểm hình dạng; khối không phải chữ đã bị từ chối ở `chi_nhan_chu`.
fn ghep_messages(messages: &[Value]) -> Result<String, LoiApi> {
    let sai = |m: &str| loi_openai(400, m, "invalid_request");
    let mut phan = Vec::new();
    for msg in messages {
        let obj = msg.as_object().ok_or_else(|| sai("Mỗi phần tử của «messages» phải là một đối tượng."))?;
        let vai = obj.get("role").and_then(Value::as_str).filter(|v| {
            let b = v.as_bytes();
            !b.is_empty() && b.len() <= 32 && b[0].is_ascii_lowercase() && b.iter().all(|c| c.is_ascii_lowercase() || *c == b'_')
        });
        let vai = vai.ok_or_else(|| sai("«role» phải là mã chữ thường (system, user, assistant…)."))?;
        let noi_dung = match obj.get("content") {
            Some(Value::String(s)) => s.clone(),
            Some(Value::Null) | None => String::new(),
            Some(Value::Array(khoi)) => khoi
                .iter()
                .filter(|k| k.get("type").and_then(Value::as_str) == Some("text"))
                .filter_map(|k| k.get("text").and_then(Value::as_str))
                .collect::<Vec<_>>()
                .join("\n"),
            Some(_) => return Err(sai("«content» phải là chuỗi hoặc danh sách khối.")),
        };
        phan.push(format!("[{vai}]\n{noi_dung}"));
    }
    Ok(phan.join("\n\n"))
}

fn kiem_prompt(prompt: &str, tran: usize) -> Result<(), LoiApi> {
    if prompt.as_bytes().contains(&0) {
        return Err(loi_openai(400, "Nội dung chứa ký tự NUL — không truyền được cho agy.", "invalid_request"));
    }
    if prompt.len() > tran {
        return Err(loi_openai(
            400,
            format!("Hội thoại dài {} byte, vượt trần {tran} byte của một lượt agy.", prompt.len()),
            "context_length_exceeded",
        ));
    }
    Ok(())
}

/// Kết quả tiến trình → (câu trả lời, usage OpenAI) hoặc lỗi — theo CẤU TRÚC (cờ hết giờ, mã thoát, `status`,
/// `denied_actions`), không dò chữ. Lỗi không lộ đường HOME, email hay stderr.
fn phan_loai(kq: &KetQuaChay, han_s: u64) -> Result<(String, Value), LoiApi> {
    if kq.qua_tai {
        return Err(loi_openai(503, "Máy chủ Google đang quá tải model này", "upstream_overloaded").voi_tieu_de("Retry-After", "30"));
    }
    if kq.het_gio {
        return Err(loi_openai(504, "agy im lặng quá lâu hoặc vượt trần thời gian — tiến trình đã bị dừng.", "timeout"));
    }
    let j = (kq.ma_thoat == Some(0)).then(|| serde_json::from_slice::<Value>(&kq.stdout).ok()).flatten().filter(Value::is_object);
    let trang_thai = j.as_ref().and_then(|j| j.get("status")).and_then(Value::as_str).map(str::to_string);
    let Some(j) = j.filter(|_| trang_thai.as_deref() == Some("SUCCESS")) else {
        if kq.ma_thoat.is_some() && kq.giay >= han_s as f64 {
            return Err(loi_openai(504, format!("agy chạy quá {han_s} s."), "timeout"));
        }
        let tt = trang_thai
            .as_deref()
            .filter(|s| !s.is_empty() && s.len() <= 40 && s.bytes().all(|c| c.is_ascii_uppercase() || c == b'_'))
            .map(|s| format!(", trạng thái {s}"))
            .unwrap_or_default();
        let ma = kq.ma_thoat.map_or_else(|| "không có".to_string(), |m| m.to_string());
        return Err(loi_openai(502, format!("agy lỗi (mã thoát {ma}{tt})."), "upstream_error"));
    };
    let phan_hoi = match j.get("response") {
        None | Some(Value::Null) => String::new(),
        Some(Value::String(s)) => s.clone(),
        Some(_) => return Err(loi_openai(502, "agy trả `response` không phải chuỗi.", "upstream_error")),
    };
    if let Some(tu_choi) = j.get("denied_actions").and_then(Value::as_array)
        && !tu_choi.is_empty()
        && phan_hoi.trim().is_empty()
    {
        return Err(loi_openai(502, format!("agy dừng lượt vì muốn dùng công cụ bị từ chối ({} hành động).", tu_choi.len()), "agent_wanted_tool"));
    }
    let so = |k: &str| j.pointer(&format!("/usage/{k}")).and_then(Value::as_u64).unwrap_or(0);
    Ok((phan_hoi, json!({"prompt_tokens": so("input_tokens"), "completion_tokens": so("output_tokens"), "total_tokens": so("total_tokens")})))
}

fn dung_phan_hoi(model: &str, phan_hoi: &str, usage: &Value, stream: bool, kem_usage: bool) -> PhanHoiChat {
    let ma = format!("chatcmpl-{:024x}", rand::random::<u128>() & ((1u128 << 96) - 1));
    let tao = bay_gio() as u64;
    if !stream {
        return PhanHoiChat::Json(
            json!({
                "id": ma, "object": "chat.completion", "created": tao, "model": model,
                "choices": [{"index": 0, "message": {"role": "assistant", "content": phan_hoi}, "finish_reason": "stop"}],
                "usage": usage,
            })
            .to_string()
            .into_bytes(),
        );
    }
    let chunk = |delta: Value, kt: Option<&str>| {
        json!({"id": ma, "object": "chat.completion.chunk", "created": tao, "model": model, "choices": [{"index": 0, "delta": delta, "finish_reason": kt}]})
    };
    let dong = |v: Value| format!("data: {v}\n\n").into_bytes();
    let mut khung = vec![dong(chunk(json!({"role": "assistant", "content": ""}), None))];
    let ky_tu: Vec<char> = phan_hoi.chars().collect();
    for doan in ky_tu.chunks(20) {
        khung.push(dong(chunk(json!({"content": doan.iter().collect::<String>()}), None)));
    }
    khung.push(dong(chunk(json!({}), Some("stop"))));
    if kem_usage {
        khung.push(dong(json!({"id": ma, "object": "chat.completion.chunk", "created": tao, "model": model, "choices": [], "usage": usage})));
    }
    khung.push(b"data: [DONE]\n\n".to_vec());
    PhanHoiChat::Sse(khung)
}

impl NhaCungCapChat for AgyCli {
    fn dat_tam_dung(&self, email: &BTreeSet<String>) {
        self.khoa().tam_dung.clone_from(email);
        // Bỏ lượt là giết tiến trình `agy login` đang chờ và xoá HOME tạm của nó.
        self.khoa_mo().retain(|e, _| !email.contains(e));
        self.giai_phong.notify_waiters();
    }

    fn id(&self) -> &str {
        "antigravity"
    }

    fn ten(&self) -> &str {
        "Antigravity"
    }

    fn tien_to(&self) -> &str {
        "antigravity"
    }

    fn cung_cap(&self) -> Vec<String> {
        vec!["chat".to_string()]
    }

    fn danh_sach_models(&self) -> Vec<ThongTinModel> {
        let (ds, cu) = {
            let tt = self.khoa();
            (tt.danh_muc(), !tt.can_hoi_model().is_empty())
        };
        if cu {
            self.lam_moi_models_nen();
        }
        ds
    }

    fn chat<'a>(&'a self, than: &'a Value, stream: bool) -> BoxFutureChat<'a> {
        Box::pin(async move { self.chat_noi_bo(than, stream).await })
    }

    fn nhom(&self) -> Option<&str> {
        self.cfg.kho.as_ref().map(|_| "google")
    }

    fn dang_dung(&self) -> bool {
        self.khoa().tk.iter().any(|t| !t.bo)
    }

    fn lien_ket(&self) -> Option<&dyn LienKetTaiKhoan> {
        self.cfg.kho.as_ref().map(|_| self as &dyn LienKetTaiKhoan)
    }

    fn phien_hong(&self) -> Vec<String> {
        self.khoa().tk.iter().filter(|t| t.quan_ly && t.chet && !t.bo).map(|t| t.email.clone()).collect()
    }

    fn con_tra_loi(&self) -> bool {
        let now = bay_gio();
        let tt = self.khoa();
        tt.tk.iter().any(|t| !tt.dang_tam_dung(t) && t.san_sang("", now))
    }

    fn vai_tro(&self, email: &str) -> Option<&'static str> {
        let tt = self.khoa();
        let i = tt.cua(email)?;
        let vai = match tt.lam_viec("").iter().position(|x| *x == i) {
            Some(0) => VaiTro::DangDung,
            Some(1) => VaiTro::DuPhong,
            Some(_) => VaiTro::Cho,
            None if tt.dang_tam_dung(&tt.tk[i]) => return None,
            None if tt.tk[i].san_sang("", bay_gio()) => VaiTro::DuTru,
            None => VaiTro::Loi,
        };
        Some(vai.ma())
    }

    fn nghi(&self, email: &str) -> Vec<NghiViec> {
        let tt = self.khoa();
        let Some(t) = tt.cua(email).map(|i| &tt.tk[i]) else { return Vec::new() };
        if t.chet {
            return vec![NghiViec { viec: String::new(), ly_do: LyDo::CanDangNhapLai.thong_diep(), hoi_luc: None }];
        }
        let den = t.nghi_den("");
        if den <= bay_gio() {
            return Vec::new();
        }
        vec![NghiViec { viec: "chat".into(), ly_do: LyDo::HetHanMuc.thong_diep(), hoi_luc: Some(den as u64) }]
    }

    /// Chỉ số liệu đã che: không đường HOME, không email, không token.
    fn trang_thai_suc_khoe(&self) -> Option<Value> {
        let tt = self.khoa();
        let tk: Vec<Value> = tt
            .tk
            .iter()
            .enumerate()
            .filter(|(_, t)| !t.bo)
            .map(|(i, t)| {
                let han_muc: Option<HashMap<&String, Vec<Value>>> = t.han_muc.as_ref().map(|h| {
                    h.iter().map(|(ho, ds)| (ho, ds.iter().map(|w| json!({"phan_tram": w.phan_tram, "moc_ts": w.moc_ts})).collect())).collect()
                });
                json!({"thu_tu": i, "nhan": format!("acc{i}"), "dang_ban": t.ban, "can_dang_nhap_lai": t.chet, "han_muc": han_muc})
            })
            .collect();
        Some(json!({"tai_khoan": tk, "so_model": Some(tt.danh_muc().len()).filter(|n| *n > 0)}))
    }
}
