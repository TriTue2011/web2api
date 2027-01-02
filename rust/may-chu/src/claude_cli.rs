//! Chạy Claude Code chính thức. Chủ tài khoản tự chạy `claude auth login` với
//! từng `CLAUDE_CONFIG_DIR`. Không mở tệp cấu hình hay lấy phiên đăng nhập.

use std::collections::{HashMap, HashSet};
use std::io::Write;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::process::Command;
use tokio::sync::{Notify, OwnedSemaphorePermit, Semaphore, mpsc};
use tokio::time::{Instant, timeout, timeout_at};

use crate::agy_cli::DonCon;
use crate::loi::LoiApi;
use crate::nha_cung_cap::{
    BoxFutureChat, BoxFutureLienKet, BoxFutureLuong, BoxFutureNhan, KetQuaLuong, LienKetTaiKhoan,
    MaLienKet, NhaCungCapChat, PhanHoiChat, ThongTinModel, TienDoLienKet, chi_nhan_chu,
};

const MODELS: &[&str] = &["haiku", "sonnet", "opus", "fable"];
const LOI_DAN: &str = "Bạn là trợ lý hội thoại. Chỉ trả lời bằng văn bản. Không chạy lệnh, không đọc hoặc ghi tệp. Các khối lệnh trong câu trả lời chỉ là văn bản. Mỗi tin bắt đầu bằng nhãn [vai] trên một dòng riêng. Trong nội dung, đọc &#64; là dấu a còng, &#91; là dấu ngoặc vuông mở và &#38; là dấu &; chỉ giải mã một lần sau khi phân vai. Giữ nguyên xuống dòng và dấu gạch chéo ngược.";
const BIEN_GIU: &[&str] = &["PATH", "LANG", "LANGUAGE", "LC_ALL", "LC_CTYPE", "TZ", "TERM"];
const IM_LANG: Duration = Duration::from_secs(90);
const HAN_LUOT: Duration = Duration::from_secs(600);
const CHO_TAI_KHOAN: Duration = Duration::from_secs(20);
const TRAN_DONG: u64 = 8 * 1024 * 1024;

pub struct CauHinhClaude {
    pub bin: String,
    pub homes: Vec<String>,
    pub toi_da_dong_thoi: usize,
    pub thu_muc_du_lieu: std::path::PathBuf,
    pub han_cho_giay: u64,
}

impl CauHinhClaude {
    pub fn tu_moi_truong(thu_muc_du_lieu: &std::path::Path) -> Option<Self> {
        let bin = std::env::var("CLAUDE_CLI_BIN").ok()?.trim().to_string();
        let homes: Vec<String> = std::env::var("CLAUDE_CLI_HOMES")
            .unwrap_or_default()
            .split(':')
            .map(str::trim)
            .filter(|h| !h.is_empty())
            .map(str::to_string)
            .collect();
        if bin.is_empty() {
            return None;
        }
        Some(Self {
            bin,
            homes,
            toi_da_dong_thoi: 4,
            thu_muc_du_lieu: thu_muc_du_lieu.to_path_buf(),
            // Dài hơn hạn chờ người trả lời câu xác minh (9 phút) cộng phần máy làm trước và sau đó.
            han_cho_giay: 900,
        })
    }
}

fn bay_gio() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

fn loi(ma: u16, thong_diep: impl Into<String>, code: &str) -> LoiApi {
    let loai = match ma {
        400 | 404 => "invalid_request_error",
        429 => "rate_limit_error",
        _ => "api_error",
    };
    LoiApi::new(ma, thong_diep, Some(loai), Some(code))
}

fn hong() -> LoiApi {
    loi(502, "Chương trình trả lời không thành công.", "upstream_error")
}

fn het_gio() -> LoiApi {
    loi(504, "Quá thời gian chờ trả lời.", "timeout")
}

fn ban() -> LoiApi {
    loi(503, "Các tài khoản còn hạn mức đang bận.", "accounts_busy").voi_tieu_de("Retry-After", "5")
}

/// Đổi giờ ISO 8601 (`Z` hoặc `±HH:MM`) ra giây Unix.
fn giay_iso(s: &str) -> Option<u64> {
    let so = |a: usize, b: usize| s.get(a..b)?.parse::<i64>().ok();
    let (nam, thang, ngay) = (so(0, 4)?, so(5, 7)?, so(8, 10)?);
    let trong_ngay = so(11, 13)? * 3600 + so(14, 16)? * 60 + so(17, 19)?;
    let mut mui = s.get(19..)?;
    if let Some(le) = mui.strip_prefix('.') {
        mui = le.trim_start_matches(|c: char| c.is_ascii_digit());
    }
    let lech = if mui == "Z" {
        0
    } else {
        let dau = match mui.get(..1)? {
            "+" => 1,
            "-" => -1,
            _ => return None,
        };
        dau * (mui.get(1..3)?.parse::<i64>().ok()? * 3600 + mui.get(4..6)?.parse::<i64>().ok()? * 60)
    };
    // Số ngày từ 1970, tính theo năm bắt đầu từ tháng Ba.
    let y = if thang <= 2 { nam - 1 } else { nam };
    let trong_ky = y.rem_euclid(400);
    let trong_nam = (153 * ((thang + 9) % 12) + 2) / 5 + ngay - 1;
    let ngay_ky = trong_ky * 365 + trong_ky / 4 - trong_ky / 100 + trong_nam;
    let so_ngay = y.div_euclid(400) * 146_097 + ngay_ky - 719_468;
    u64::try_from(so_ngay * 86_400 + trong_ngay - lech).ok()
}

/// `limits` của `/usage`; thiếu, rỗng hay có mục không đọc được thì bỏ cả, để giữ số cũ.
fn doc_usage(v: &Value) -> Option<Vec<(String, f64, Option<u64>)>> {
    v.as_array()
        .filter(|ds| !ds.is_empty())?
        .iter()
        .map(|m| {
            // Cùng tên với `rate_limit_event` để một cửa sổ không thành hai dòng.
            let ten = match m["kind"].as_str()? {
                "session" => "five_hour",
                "weekly_all" => "seven_day",
                khac => khac,
            };
            let da_dung = (m["percent"].as_f64()? / 100.0).clamp(0.0, 1.0);
            Some((ten.to_string(), da_dung, m["resets_at"].as_str().and_then(giay_iso)))
        })
        .collect()
}

fn phan_tram(da_dung: f64) -> f64 {
    (da_dung * 10_000.0).round() / 100.0
}

#[derive(Default)]
struct CuaSo {
    da_dung: Option<f64>,
    hoi_luc: Option<u64>,
    luc_do: u64,
    het: bool,
}

impl CuaSo {
    fn doc(v: &Value) -> Self {
        Self {
            da_dung: v["utilization"].as_f64().map(|n| n.clamp(0.0, 1.0)),
            hoi_luc: v["resetsAt"].as_u64(),
            luc_do: bay_gio(),
            het: v["status"] == "rejected",
        }
    }

    fn con_hieu_luc(&self, luc: u64) -> bool {
        self.hoi_luc.is_none_or(|m| m > luc)
    }
}

struct TaiKhoan {
    home: String,
    email: Option<String>,
    da_go: bool,
    ban: bool,
    huy_chat: Arc<Notify>,
    cua_so: HashMap<String, CuaSo>,
    nghi_den: u64,
    vua_loi: bool,
    hong_phien: bool,
    /// Claude trả 403 ở lần gọi gần nhất: phiên còn nhưng gói không cho dùng (hết hạn, chưa thanh toán).
    het_goi: bool,
}

struct LuotCho {
    da_tao_thu_muc: bool,

    con: tokio::process::Child,
    vao: tokio::process::ChildStdin,
    _ra: BufReader<tokio::process::ChildStdout>,
    _don: DonCon,
    dia_chi: String,
    /// Đường dẫn dạng rút gọn (`?z-…`) không mang `state`: chương trình tự đối chiếu, và mã chỉ đổi được bằng khoá PKCE của chính lượt này.
    trang_thai: Option<String>,
    thu_muc: std::path::PathBuf,
    het_han: Instant,
}

impl TaiKhoan {
    fn cap_nhat(&mut self, v: &Value) -> bool {
        let luc = bay_gio();
        self.cua_so.retain(|_, c| c.con_hieu_luc(luc));
        let tu_choi = v["status"] == "rejected";
        if let Some(ds) = v["unifiedWindows"].as_object() {
            for (ten, muc) in ds {
                if muc.is_object() {
                    self.cua_so.insert(ten.clone(), CuaSo::doc(muc));
                }
            }
        }
        if let Some(ten) = v["rateLimitType"].as_str().filter(|s| !s.is_empty()) {
            let c = self.cua_so.entry(ten.to_string()).or_default();
            if let Some(moc) = v["resetsAt"].as_u64() {
                c.hoi_luc = Some(moc);
            }
            if let Some(n) = v["utilization"].as_f64() {
                c.da_dung = Some(n.clamp(0.0, 1.0));
                c.luc_do = luc;
            }
            if v["status"].is_string() {
                c.het = tu_choi;
            }
        }
        // Trạng thái chung quyết định lượt; cửa sổ riêng chỉ cho biết hạn mức của nó.
        if tu_choi {
            let moc = v["resetsAt"].as_u64().or_else(|| {
                v["rateLimitType"].as_str().and_then(|ten| self.cua_so.get(ten)).and_then(|c| c.hoi_luc)
            });
            if let Some(moc) = moc {
                self.nghi_den = moc;
            }
        } else if v["status"] == "allowed" {
            self.nghi_den = 0;
        }
        tu_choi
    }

    /// Chưa có số đo thì vẫn được chọn. Chỉ `rejected` mới cho nghỉ.
    fn da_dung(&self, luc: u64) -> f64 {
        self.cua_so.values().filter(|c| c.con_hieu_luc(luc)).filter_map(|c| c.da_dung).fold(0.0, f64::max)
    }
}

/// Ba việc khác nhau cùng giữ chỗ theo email, không dùng chung một cờ:
/// đang nối, đã huỷ nối, và đang đăng xuất sau khi gỡ.
#[derive(Clone, Copy, PartialEq)]
enum DangNoi {
    DangNoi,
    DaHuy,
    DangDangXuat,
}

struct TrangThai {
    tk: Vec<TaiKhoan>,
    vi_tri: usize,
    so: std::collections::BTreeMap<String, String>,
    cho: HashMap<String, LuotCho>,
    dang_noi: HashMap<String, DangNoi>,
}

impl TrangThai {
    fn hong_phien(&self, email: &str) -> bool {
        self.tk.iter().any(|t| !t.da_go && t.hong_phien && t.email.as_deref() == Some(email))
    }
}

struct GiuLuotNoi<'a> {
    ncc: &'a ClaudeCli,
    email: String,
    /// Đã tự bỏ dấu lúc ghi sổ. Từ đó dấu cùng tên là của lệnh đăng xuất, không phải của lượt này.
    xong: bool,
}

impl Drop for GiuLuotNoi<'_> {
    fn drop(&mut self) {
        if self.xong {
            return;
        }
        let mut tt = self.ncc.khoa();
        // Chỉ lượt nối bị huỷ mới tự xoá thư mục; dấu đăng xuất do
        // dang_xuat tự dọn, ở đây chỉ giải phóng dấu giữ chỗ.
        if tt.dang_noi.remove(&self.email) == Some(DangNoi::DaHuy) {
            self.ncc.xoa_thu_muc(&self.ncc.goc.join(ten_thu_muc(&self.email)));
        }
        self.ncc.giai_phong.notify_waiters();
    }
}

#[derive(PartialEq)]
enum TrangThaiSo {
    GhiDuoc,
    // Sổ hỏng toàn bộ hay một phần đều cấm ghi; mục hợp lệ vẫn nạp.
    CamGhi,
}

pub struct ClaudeCli {
    trang_thai_so: TrangThaiSo,
    bin: String,
    goc: std::path::PathBuf,
    han_cho: Duration,
    tt: Mutex<TrangThai>,
    tran: Arc<Semaphore>,
    giai_phong: Notify,
    tu_than: std::sync::Weak<Self>,
}

struct GiuTaiKhoan {
    ncc: Arc<ClaudeCli>,
    chi_so: usize,
    home: String,
    huy_chat: Arc<Notify>,
}

impl Drop for GiuTaiKhoan {
    fn drop(&mut self) {
        let dang_xuat = {
            let mut tt = self.ncc.khoa();
            let t = &mut tt.tk[self.chi_so];
            t.ban = false;
            if t.da_go { t.email.clone() } else { None }
        };
        // Dọn tiến trình chat trước khi đăng xuất.
        if let Some(email) = dang_xuat {
            self.ncc.dang_xuat(std::path::PathBuf::from(&self.home), email);
        }
        self.ncc.giai_phong.notify_waiters();
    }
}

struct YeuCau {
    model: String,
    he_thong: String,
    hoi_thoai: String,
}

fn doc_yeu_cau(than: &Value) -> Result<YeuCau, LoiApi> {
    let sai = || loi(400, "Hội thoại không hợp lệ.", "invalid_request");
    let ten = than["model"].as_str().filter(|s| !s.is_empty()).ok_or_else(sai)?;
    let model = ten.strip_prefix("clc/").unwrap_or(ten);
    if !MODELS.contains(&model) {
        return Err(loi(404, "Model không có trong danh mục.", "model_not_found"));
    }
    let tin = than["messages"].as_array().filter(|ds| !ds.is_empty()).ok_or_else(sai)?;
    chi_nhan_chu(than)?;
    let mut he_thong = LOI_DAN.to_string();
    let mut phan = Vec::new();
    for m in tin {
        let vai = m["role"].as_str().filter(|s| {
            !s.is_empty() && s.len() <= 32 && s.as_bytes()[0].is_ascii_lowercase()
                && s.bytes().all(|b| b.is_ascii_lowercase() || b == b'_')
        }).ok_or_else(sai)?;
        let chu = match &m["content"] {
            Value::String(s) => s.clone(),
            Value::Null => String::new(),
            Value::Array(ds) => ds.iter().filter_map(|k| {
                match k["type"].as_str() {
                    Some("text") => k["text"].as_str(),
                    Some("refusal") => k["refusal"].as_str(),
                    _ => None,
                }
            }).collect::<Vec<_>>().join("\n"),
            _ => return Err(sai()),
        };
        // Không để CLI nhận tham chiếu tệp hay nội dung giả nhãn vai.
        let mut noi_dung = String::with_capacity(chu.len());
        let mut dau_dong = true;
        for c in chu.chars() {
            match c {
                '&' => noi_dung.push_str("&#38;"),
                '@' => noi_dung.push_str("&#64;"),
                '[' if dau_dong => noi_dung.push_str("&#91;"),
                _ => noi_dung.push(c),
            }
            dau_dong = matches!(c, '\r' | '\n');
        }
        if phan.is_empty() && matches!(vai, "system" | "developer") {
            he_thong.push_str("\n\n");
            he_thong.push_str(&noi_dung);
        } else {
            phan.push(format!("[{vai}]\n{noi_dung}"));
        }
    }
    Ok(YeuCau { model: model.to_string(), he_thong, hoi_thoai: phan.join("\n\n") })
}

#[derive(Default)]
struct KetThuc {
    dai: bool,
    vao: u64,
    tao_dem: u64,
    doc_dem: u64,
    ra: u64,
}

impl KetThuc {
    fn cap_nhat(&mut self, usage: &Value) {
        if let Some(n) = usage["input_tokens"].as_u64() {
            self.vao = n;
        }
        if let Some(n) = usage["cache_creation_input_tokens"].as_u64() {
            self.tao_dem = n;
        }
        if let Some(n) = usage["cache_read_input_tokens"].as_u64() {
            self.doc_dem = n;
        }
        if let Some(n) = usage["output_tokens"].as_u64() {
            self.ra = n;
        }
    }

    fn ly_do(&self) -> &'static str {
        if self.dai { "length" } else { "stop" }
    }

    fn usage(&self) -> Value {
        let vao = self.vao.saturating_add(self.tao_dem).saturating_add(self.doc_dem);
        json!({"prompt_tokens": vao, "completion_tokens": self.ra, "total_tokens": vao.saturating_add(self.ra)})
    }
}

enum Su {
    Chu(String),
    Xong(KetThuc),
}

enum KetQuaChay {
    Xong(KetThuc),
    DoiTaiKhoan,
    /// Lỗi 403 không phải hết gói thì kèm nguyên lỗi của nguồn (mã, thông điệp, mã lỗi).
    LoiTaiKhoan(Option<(u16, String, String)>),
}

/// Chỉ lỗi thanh toán/gói theo cấu trúc của nguồn mới là hết gói; 403 trần thì chưa chắc.
fn loi_goi(v: &Value) -> bool {
    let ma = [v["error"].as_str(), v["error"]["type"].as_str(), v["error"]["code"].as_str()];
    ma.into_iter().flatten().any(|m| matches!(m, "billing_error" | "subscription_inactive"))
}

/// Nguyên lỗi 403 của nguồn để trả lại, không đổi thành lời gia hạn gói.
fn loi_nguon_403(v: &Value) -> (u16, String, String) {
    let tin = v["result"].as_str().filter(|s| !s.trim().is_empty())
        .or_else(|| v["error"]["message"].as_str().filter(|s| !s.trim().is_empty()))
        .or_else(|| v["errors"].get(0).and_then(Value::as_str).filter(|s| !s.trim().is_empty()))
        .unwrap_or("Claude từ chối yêu cầu (403).")
        .to_string();
    let ma_loi = v["error"]["code"].as_str().or_else(|| v["error"]["type"].as_str())
        .or_else(|| v["error"].as_str())
        .unwrap_or("permission_error")
        .to_string();
    (403, tin, ma_loi)
}

type Nhan = mpsc::Receiver<Result<Su, LoiApi>>;
type Gui = mpsc::Sender<Result<Su, LoiApi>>;

struct Luot {
    dau: Su,
    nhan: Nhan,
}

fn ten_thu_muc(email: &str) -> String {
    crate::crypto::sha256_hex(email.trim().to_ascii_lowercase().as_bytes())[..32].to_string()
}

fn tao_thu_muc_rieng(p: &std::path::Path) -> Result<(), LoiApi> {
    match std::fs::DirBuilder::new().recursive(true).mode(0o700).create(p) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists && p.is_dir() => Ok(()),
        Err(_) => Err(hong()),
    }
}

impl ClaudeCli {
    pub fn khoi_tao(cfg: CauHinhClaude) -> Arc<Self> {
        let goc = cfg.thu_muc_du_lieu.join("claude-cli");
        let goc = std::path::absolute(&goc).unwrap_or(goc);
        let mut so = std::collections::BTreeMap::new();
        let tep_so = goc.join("tai-khoan.json");
        let trang_thai_so = match std::fs::read(&tep_so) {
            Ok(chu) => {
                let v = serde_json::from_slice::<Value>(&chu).ok();
                let ds = v.as_ref().and_then(|v| v["tai_khoan"].as_array());
                let mut so_hong = ds.is_none();
                for muc in ds.into_iter().flatten() {
                    let (Some(email), Some(ten)) = (muc["email"].as_str(), muc["thu_muc"].as_str()) else {
                        so_hong = true;
                        continue;
                    };
                    let email = email.trim().to_ascii_lowercase();
                    if email.is_empty() || ten.len() != 32 || !ten.bytes().all(|b| b.is_ascii_hexdigit()) {
                        so_hong = true;
                        continue;
                    }
                    if goc.join(ten).is_dir() && so.insert(email, ten.to_string()).is_some() {
                        so_hong = true;
                    }
                }
                if !so_hong {
                    TrangThaiSo::GhiDuoc
                } else {
                    // Giữ nguyên tệp gốc và cấm ghi, không cất đi để nối
                    // tiếp như sổ mới; mục hợp lệ ở trên vẫn được nạp.
                    tracing::warn!("Claude Code: sổ tài khoản hỏng, đã chặn ghi sổ");
                    TrangThaiSo::CamGhi
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => TrangThaiSo::GhiDuoc,
            Err(e) => {
                tracing::warn!(loai = ?e.kind(), "Claude Code: không đọc được sổ tài khoản, đã chặn ghi sổ");
                TrangThaiSo::CamGhi
            }
        };
        let mut da_co = HashSet::new();
        let mut tk: Vec<TaiKhoan> = cfg.homes.into_iter()
            .filter(|h| !h.trim().is_empty())
            .filter_map(|h| std::path::absolute(h).ok()?.into_os_string().into_string().ok())
            .filter(|h| da_co.insert(h.clone()))
            .take(20)
            .map(|home| TaiKhoan { home, email: None, da_go: false, ban: false, huy_chat: Arc::new(Notify::new()), cua_so: HashMap::new(), nghi_den: 0, vua_loi: false, hong_phien: false, het_goi: false })
            .collect();
        // Tài khoản đã nối thì luôn nạp: trần 20 chỉ chặn lúc nối thêm. Bỏ ra ngoài thì nó còn trong sổ mà không dùng, không nối lại được.
        for (email, ten) in &so {
            let home = goc.join(ten).to_string_lossy().into_owned();
            if da_co.insert(home.clone()) {
                tk.push(TaiKhoan { home, email: Some(email.clone()), da_go: false, ban: false, huy_chat: Arc::new(Notify::new()), cua_so: HashMap::new(), nghi_den: 0, vua_loi: false, hong_phien: false, het_goi: false });
            } else if let Some(t) = tk.iter_mut().find(|t| t.home == home && t.email.is_none()) {
                // Thư mục trùng với CLAUDE_CLI_HOMES: gắn email để gỡ theo email cũng loại khỏi vòng dùng.
                t.email = Some(email.clone());
            }
        }
        // Đường tương đối tính từ máy chủ, tên lệnh đơn vẫn tìm qua PATH.
        let bin = if cfg.bin.contains('/') {
            std::path::absolute(&cfg.bin).ok().and_then(|p| p.into_os_string().into_string().ok()).unwrap_or_default()
        } else {
            cfg.bin
        };
        Arc::new_cyclic(|w| Self {
            bin,
            goc,
            trang_thai_so,
            han_cho: Duration::from_secs(cfg.han_cho_giay.max(1)),
            tt: Mutex::new(TrangThai { tk, vi_tri: 0, so, cho: HashMap::new(), dang_noi: HashMap::new() }),
            tran: Arc::new(Semaphore::new(cfg.toi_da_dong_thoi.max(1))),
            giai_phong: Notify::new(),
            tu_than: w.clone(),
        })
    }

    // Lỗi trước đổi tên trả Err; sau đổi tên trả kết quả đồng bộ thư mục.
    fn ghi_so(&self, so: &std::collections::BTreeMap<String, String>) -> Result<bool, LoiApi> {
        if self.trang_thai_so != TrangThaiSo::GhiDuoc {
            return Err(hong());
        }
        tao_thu_muc_rieng(&self.goc)?;
        let ds: Vec<Value> = so.iter().map(|(email, ten)| json!({"email": email, "thu_muc": ten})).collect();
        let tam = self.goc.join(format!(".tai-khoan-{:032x}.tmp", rand::random::<u128>()));
        let mut tep = std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600)
            .open(&tam).map_err(|_| hong())?;
        let kq = tep.write_all(json!({"tai_khoan": ds}).to_string().as_bytes())
            .and_then(|_| tep.sync_all())
            .and_then(|_| std::fs::rename(&tam, self.goc.join("tai-khoan.json")));
        if kq.is_err() {
            let _ = std::fs::remove_file(&tam);
            return Err(hong());
        }
        // Đã thay sổ trên đĩa, vẫn phải cập nhật bộ nhớ nếu đồng bộ thư mục lỗi.
        Ok(std::fs::File::open(&self.goc).and_then(|d| d.sync_all()).is_ok())
    }

    fn lenh_auth(&self, thu_muc: &std::path::Path, tham_so: &[&str]) -> Command {
        let mut lenh = Command::new(&self.bin);
        lenh.args(tham_so)
            .env_clear()
            .envs(BIEN_GIU.iter().filter_map(|&k| std::env::var_os(k).map(|v| (k, v))))
            .env("HOME", thu_muc)
            .env("CLAUDE_CONFIG_DIR", thu_muc)
            .env("BROWSER", "/bin/true")
            .current_dir(thu_muc)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .process_group(0)
            .kill_on_drop(true);
        lenh
    }

    /// Hỏi hạn mức thật bằng `/usage`, giữ chỗ tài khoản như một lượt chat.
    async fn do_han_muc(&self, email: &str) -> Result<(), String> {
        let email = email.trim().to_ascii_lowercase();
        let ncc = self.tu_than.upgrade().ok_or_else(|| hong().thong_diep)?;
        let giu = {
            let mut tt = self.khoa();
            let Some(chi_so) = tt.tk.iter().position(|t| !t.da_go && t.email.as_deref() == Some(email.as_str())) else {
                return Err("Tài khoản chưa liên kết với Claude CLI.".into());
            };
            let t = &mut tt.tk[chi_so];
            if t.ban {
                return Err("Tài khoản đang bận, thử lại sau.".into());
            }
            t.ban = true;
            GiuTaiKhoan { ncc, chi_so, home: t.home.clone(), huy_chat: t.huy_chat.clone() }
        };
        let bi_go = giu.huy_chat.notified();
        let ra = tokio::select! {
            _ = bi_go => return Err("Tài khoản vừa được gỡ.".into()),
            kq = self.chay_usage(std::path::Path::new(&giu.home)) => kq.map_err(|e| e.thong_diep)?,
        };
        let cac = ra
            .split(|&b| b == b'\n')
            .filter_map(|d| serde_json::from_slice::<Value>(d).ok())
            .find(|v| v["type"] == "assistant" && !v["usage_report"].is_null())
            .and_then(|v| doc_usage(&v["usage_report"]["rate_limits"]["limits"]))
            .ok_or_else(|| "Claude CLI chưa cho biết hạn mức".to_string())?;
        {
            let luc = bay_gio();
            let mut tt = self.khoa();
            let t = &mut tt.tk[giu.chi_so];
            t.cua_so.retain(|_, c| c.con_hieu_luc(luc));
            // Không đụng `nghi_den`: lệnh nghỉ còn hiệu lực vẫn giữ.
            for (ten, da_dung, hoi_luc) in cac {
                let c = t.cua_so.entry(ten).or_default();
                c.da_dung = Some(da_dung);
                c.hoi_luc = hoi_luc.or(c.hoi_luc);
                c.luc_do = luc;
            }
        }
        Ok(())
    }

    async fn chay_usage(&self, thu_muc: &std::path::Path) -> Result<Vec<u8>, LoiApi> {
        let con = self.lenh_auth(thu_muc, &["-p", "/usage", "--output-format", "stream-json", "--verbose"])
            .stdin(Stdio::null()).spawn().map_err(|_| hong())?;
        let _don = DonCon { pgid: con.id(), thu_muc: std::path::PathBuf::new() };
        let ra = timeout(self.han_cho.min(Duration::from_secs(30)), con.wait_with_output()).await
            .map_err(|_| het_gio())?.map_err(|_| hong())?;
        if !ra.status.success() {
            return Err(hong());
        }
        Ok(ra.stdout)
    }

    fn xoa_thu_muc(&self, thu_muc: &std::path::Path) {
        let (Ok(goc), Ok(dich)) = (self.goc.canonicalize(), thu_muc.canonicalize()) else {
            return;
        };
        if dich != goc && dich.starts_with(&goc) {
            let _ = std::fs::remove_dir_all(dich);
        }
    }

    fn don_luot_het_han(&self, tt: &mut TrangThai, email: &str) {
        let Some(cho) = tt.cho.remove(email) else {
            return;
        };
        let thu_muc = cho.thu_muc.clone();
        let da_tao_thu_muc = cho.da_tao_thu_muc;
        drop(cho);
        // Giữ khoá tới khi xoá xong để lượt mới không dùng lại thư mục đang dọn.
        if da_tao_thu_muc && !tt.so.contains_key(email) && !tt.dang_noi.contains_key(email)
            && let Ok(dich) = thu_muc.canonicalize()
            && !tt.tk.iter().any(|t| !t.da_go && std::fs::canonicalize(&t.home).as_ref().ok() == Some(&dich))
        {
            self.xoa_thu_muc(&thu_muc);
        }
    }

    async fn chay_auth(&self, thu_muc: &std::path::Path, tham_so: &[&str]) -> Result<Value, LoiApi> {
        let con = self.lenh_auth(thu_muc, tham_so).stdin(Stdio::null()).spawn().map_err(|_| hong())?;
        let _don = DonCon { pgid: con.id(), thu_muc: std::path::PathBuf::new() };
        let ra = timeout(Duration::from_secs(30), con.wait_with_output()).await
            .map_err(|_| het_gio())?.map_err(|_| hong())?;
        if !ra.status.success() {
            return Err(hong());
        }
        serde_json::from_slice(&ra.stdout).map_err(|_| hong())
    }

    fn dang_xuat(&self, thu_muc: std::path::PathBuf, email: String) {
        if self.khoa().dang_noi.get(&email) != Some(&DangNoi::DangDangXuat) {
            return;
        }
        let Some(me) = self.tu_than.upgrade() else {
            return;
        };
        let don = move || {
            let _giu = GiuLuotNoi { ncc: &me, email, xong: false };
            let mut lenh = me.lenh_auth(&thu_muc, &["auth", "logout"]).into_std();
            if let Ok(mut con) = lenh.stdin(Stdio::null()).stdout(Stdio::null()).spawn() {
                let _don = DonCon { pgid: Some(con.id()), thu_muc: std::path::PathBuf::new() };
                let han = std::time::Instant::now() + Duration::from_secs(30);
                loop {
                    match con.try_wait() {
                        Ok(Some(_)) => break,
                        Ok(None) if std::time::Instant::now() < han => {
                            std::thread::sleep(Duration::from_millis(20));
                        }
                        _ => {
                            let _ = con.kill();
                            let _ = con.wait();
                            break;
                        }
                    }
                }
            }
            me.xoa_thu_muc(&thu_muc);
        };
        if let Ok(rt) = tokio::runtime::Handle::try_current() {
            rt.spawn_blocking(don);
        } else {
            don();
        }
    }

    fn khoa(&self) -> std::sync::MutexGuard<'_, TrangThai> {
        self.tt.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn chon(self: &Arc<Self>, da_thu: &HashSet<usize>, co_loi_tai_khoan: bool, loi_nguon: &Option<(u16, String, String)>, danh_thuc: &mut Instant) -> Result<Option<GiuTaiKhoan>, LoiApi> {
        let mut tt = self.khoa();
        let luc = bay_gio();
        let n = tt.tk.len();
        let mut som_nhat: Option<u64> = None;
        let mut co_ban = false;
        let mut chon = None;
        let mut thap = f64::INFINITY;
        for buoc in 0..n {
            let i = (tt.vi_tri + buoc) % n;
            let t = &tt.tk[i];
            if t.da_go {
                continue;
            }
            if t.nghi_den > luc {
                som_nhat = Some(som_nhat.map_or(t.nghi_den, |m| m.min(t.nghi_den)));
                continue;
            }
            if da_thu.contains(&i) {
                continue;
            }
            if t.ban {
                co_ban = true;
                continue;
            }
            // Ưu tiên tài khoản vừa chạy được, không khoá tài khoản chưa có số đo.
            let dung = t.da_dung(luc) + if t.vua_loi { 2.0 } else { 0.0 };
            if dung < thap {
                thap = dung;
                chon = Some(i);
            }
        }
        if let Some(i) = chon {
            tt.vi_tri = (i + 1) % n;
            tt.tk[i].ban = true;
            return Ok(Some(GiuTaiKhoan {
                ncc: self.clone(),
                chi_so: i,
                home: tt.tk[i].home.clone(),
                huy_chat: tt.tk[i].huy_chat.clone(),
            }));
        }
        if co_ban {
            if let Some(moc) = som_nhat {
                let luc = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
                let con = Duration::from_secs(moc).saturating_sub(luc);
                *danh_thuc = (*danh_thuc).min(Instant::now() + con.min(CHO_TAI_KHOAN));
            }
            return Ok(None);
        }
        if tt.tk.iter().all(|t| t.da_go) {
            return Err(loi(503, "Chưa có tài khoản.", "no_accounts"));
        }
        if co_loi_tai_khoan {
            if da_thu.iter().all(|&i| tt.tk[i].het_goi) {
                return Err(loi(403, "Claude không cho tài khoản này dùng gói: gói đã hết hạn hoặc chưa thanh toán. Gia hạn ở claude.ai, mục Settings › Billing.", "subscription_inactive"));
            }
            if let Some((ma, tin, ma_loi)) = loi_nguon {
                return Err(loi(*ma, tin.clone(), ma_loi));
            }
            return Err(hong());
        }
        let mut e = loi(429, "Các tài khoản đã hết hạn mức.", "rate_limit_exceeded");
        if let Some(moc) = som_nhat {
            if let Some(gio) = i64::try_from(moc).ok().and_then(|s| chrono::DateTime::from_timestamp(s, 0)) {
                let gio = gio.with_timezone(&chrono_tz::Asia::Ho_Chi_Minh);
                e = loi(429, format!("Các tài khoản đã hết hạn mức. Mốc hồi sớm nhất: {}.", gio.format("%H:%M ngày %d/%m")), "rate_limit_exceeded");
            }
            e = e.voi_tieu_de("Retry-After", moc.saturating_sub(luc).max(1).to_string());
        }
        Err(e)
    }

    async fn muon(self: &Arc<Self>, da_thu: &HashSet<usize>, co_loi_tai_khoan: bool, loi_nguon: &Option<(u16, String, String)>) -> Result<GiuTaiKhoan, LoiApi> {
        let han = Instant::now() + CHO_TAI_KHOAN;
        loop {
            let cho = self.giai_phong.notified();
            tokio::pin!(cho);
            cho.as_mut().enable();
            let mut danh_thuc = han;
            if let Some(giu) = self.chon(da_thu, co_loi_tai_khoan, loi_nguon, &mut danh_thuc)? {
                return Ok(giu);
            }
            if Instant::now() >= han {
                return Err(ban());
            }
            // Hồi hạn mức không phát thông báo trả tài khoản.
            let _ = timeout_at(danh_thuc, cho).await;
        }
    }

    /// Chỉ chương trình con biết thư mục cấu hình. Không truyền môi trường máy chủ.
    async fn chay(&self, yc: &YeuCau, giu: &GiuTaiKhoan, gui: &Gui, truc_tiep: bool) -> Result<KetQuaChay, LoiApi> {
        let thu_muc = std::env::temp_dir().join(format!("clc_req_{}_{:032x}", std::process::id(), rand::random::<u128>()));
        std::fs::DirBuilder::new().mode(0o700).create(&thu_muc).map_err(|_| hong())?;
        let mut don = DonCon { pgid: None, thu_muc: thu_muc.clone() };
        let tep_he_thong = thu_muc.join("he_thong.txt");
        std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600)
            .open(&tep_he_thong).and_then(|mut tep| tep.write_all(yc.he_thong.as_bytes())).map_err(|_| hong())?;
        let mut lenh = Command::new(&self.bin);
        lenh.args([
            "-p", "--output-format", "stream-json", "--verbose", "--include-partial-messages",
            "--tools", "", "--strict-mcp-config", "--setting-sources", "",
            "--no-session-persistence", "--disable-slash-commands",
            "--system-prompt-file",
        ])
        .arg(&tep_he_thong)
        .args(["--model", &yc.model])
        .env_clear()
        .envs(BIEN_GIU.iter().filter_map(|&k| std::env::var_os(k).map(|v| (k, v))))
        .env("HOME", &thu_muc)
        .env("CLAUDE_CONFIG_DIR", &giu.home)
        .current_dir(&thu_muc)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .process_group(0)
        .kill_on_drop(true);
        let mut con = lenh.spawn().map_err(|_| hong())?;
        don.pgid = con.id();
        let mut vao = con.stdin.take().ok_or_else(hong)?;
        let ra = con.stdout.take().ok_or_else(hong)?;
        // Giới hạn từng dòng, không cắt ngang một lượt có nhiều khúc hợp lệ.
        let mut dong = BufReader::new(ra).take(TRAN_DONG + 1);
        let mut buf = Vec::new();
        let ghi = async move {
            vao.write_all(yc.hoi_thoai.as_bytes()).await.map_err(|_| hong())?;
            vao.shutdown().await.map_err(|_| hong())?;
            drop(vao);
            Ok::<(), LoiApi>(())
        };
        tokio::pin!(ghi);
        let mut da_ghi = false;
        let mut loi_ghi = false;
        let mut da_gui = false;
        let mut dem = Vec::new();
        let mut ket = KetThuc::default();
        let mut thanh_cong = false;
        let mut dung_vi_dai = false;
        let mut da_loi_goi = false;
        let mut han_im = Instant::now() + IM_LANG;
        loop {
            // Đọc đồng thời với ghi để hai ống không chờ nhau khi hội thoại dài.
            let n = tokio::select! {
                kq = &mut ghi, if !da_ghi => {
                    // Con có thể đóng stdin sớm nhưng đã báo hết hạn mức trên stdout.
                    loi_ghi = kq.is_err();
                    da_ghi = true;
                    continue;
                }
                kq = timeout_at(han_im, dong.read_until(b'\n', &mut buf)) => {
                    kq.map_err(|_| het_gio())?.map_err(|_| hong())?
                }
            };
            if n == 0 && buf.is_empty() {
                break;
            }
            if buf.len() as u64 > TRAN_DONG {
                return Err(hong());
            }
            dong.set_limit(TRAN_DONG + 1);
            han_im = Instant::now() + IM_LANG;
            if buf.iter().all(u8::is_ascii_whitespace) {
                buf.clear();
                continue;
            }
            let v: Value = serde_json::from_slice(&buf).map_err(|_| hong())?;
            buf.clear();
            match v["type"].as_str() {
                Some("rate_limit_event") => {
                    let tu_choi = self.khoa().tk[giu.chi_so].cap_nhat(&v["rate_limit_info"]);
                    if tu_choi {
                        if da_gui {
                            return Err(loi(429, "Tài khoản vừa hết hạn mức.", "rate_limit_exceeded"));
                        }
                        return Ok(KetQuaChay::DoiTaiKhoan);
                    }
                }
                Some("stream_event") => {
                    // Không nối lần gọi tiếp theo sau khi đã chạm trần chữ.
                    if ket.dai {
                        continue;
                    }
                    let e = &v["event"];
                    match e["type"].as_str() {
                        Some("content_block_delta") if e["delta"]["type"] == "text_delta" => {
                            if let Some(chu) = e["delta"]["text"].as_str().filter(|s| !s.is_empty()) {
                                if truc_tiep {
                                    timeout_at(han_im, gui.send(Ok(Su::Chu(chu.to_string()))))
                                        .await.map_err(|_| het_gio())?.map_err(|_| hong())?;
                                    da_gui = true;
                                } else {
                                    dem.push(chu.to_string());
                                }
                            }
                        }
                        Some("message_start") => ket.cap_nhat(&e["message"]["usage"]),
                        Some("message_delta") => {
                            let dung = e["delta"]["stop_reason"].as_str().or_else(|| e["stop_reason"].as_str());
                            if let Some(ly_do) = dung {
                                ket.dai = ly_do == "max_tokens";
                            }
                            ket.cap_nhat(&e["usage"]);
                        }
                        _ => {}
                    }
                }
                Some("assistant") if v["error"] == "authentication_failed" => {
                    self.khoa().tk[giu.chi_so].hong_phien = true;
                }
                Some("assistant") if v["error"] == "billing_error" => {
                    da_loi_goi = true;
                    self.khoa().tk[giu.chi_so].het_goi = true;
                }
                Some("result") => {
                    // Chỉ bỏ qua lỗi khi chính kết quả xác nhận dừng vì trần chữ.
                    dung_vi_dai = ket.dai && v["is_error"] == true && v["stop_reason"] == "max_tokens";
                    if v["is_error"] == true && !dung_vi_dai {
                        let ma = &v["api_error_status"];
                        let la_403 = ma.as_u64() == Some(403) || ma.as_str() == Some("403");
                        // 403 vì không có quyền dùng model không phải hết gói: chỉ tránh
                        // cặp (tài khoản, model) trong lượt này và trả nguyên lỗi nguồn.
                        let het_goi = da_loi_goi || (la_403 && loi_goi(&v));
                        self.khoa().tk[giu.chi_so].het_goi = het_goi;
                        let loi_nguon = (la_403 && !het_goi).then(|| loi_nguon_403(&v));
                        if !da_gui && !ket.dai {
                            return Ok(KetQuaChay::LoiTaiKhoan(loi_nguon));
                        }
                        return Err(match loi_nguon {
                            Some((ma, tin, ma_loi)) => loi(ma, tin, &ma_loi),
                            None => hong(),
                        });
                    }
                    if v["is_error"] != false && !dung_vi_dai {
                        return Err(hong());
                    }
                    thanh_cong = true;
                }
                _ => {}
            }
        }
        let tt = timeout_at(han_im, con.wait()).await.map_err(|_| het_gio())?.map_err(|_| hong())?;
        if (!tt.success() && !(dung_vi_dai && tt.code() == Some(1))) || !thanh_cong || !da_ghi || loi_ghi {
            return Err(hong());
        }
        // Chat gom chưa trả byte nào; chỉ chuyển chữ của tài khoản thành công.
        for chu in dem {
            gui.send(Ok(Su::Chu(chu))).await.map_err(|_| hong())?;
        }
        Ok(KetQuaChay::Xong(ket))
    }

    async fn xu_ly(self: &Arc<Self>, yc: &YeuCau, gui: &Gui, truc_tiep: bool) -> Result<Su, LoiApi> {
        let _cho: OwnedSemaphorePermit = timeout(CHO_TAI_KHOAN, self.tran.clone().acquire_owned())
            .await.map_err(|_| ban())?.map_err(|_| ban())?;
        let mut da_thu = HashSet::new();
        let mut co_loi_tai_khoan = false;
        let mut loi_nguon = None;
        loop {
            let giu = self.muon(&da_thu, co_loi_tai_khoan, &loi_nguon).await?;
            let i = giu.chi_so;
            let kq = tokio::select! {
                biased;
                _ = giu.huy_chat.notified() => return Err(hong()),
                kq = self.chay(yc, &giu, gui, truc_tiep) => kq?,
            };
            match kq {
                KetQuaChay::Xong(k) => {
                    let mut tt = self.khoa();
                    tt.tk[i].vua_loi = false;
                    tt.tk[i].hong_phien = false;
                    tt.tk[i].het_goi = false;
                    return Ok(Su::Xong(k));
                }
                KetQuaChay::DoiTaiKhoan => {
                    let mut tt = self.khoa();
                    tt.tk[i].vua_loi = false;
                    // Có mốc nghỉ thì chính mốc đó loại tài khoản tới lúc hồi.
                    if tt.tk[i].nghi_den <= bay_gio() {
                        da_thu.insert(i);
                    }
                }
                KetQuaChay::LoiTaiKhoan(nguon) => {
                    co_loi_tai_khoan = true;
                    if nguon.is_some() {
                        loi_nguon = nguon;
                    }
                    self.khoa().tk[i].vua_loi = true;
                    da_thu.insert(i);
                }
            }
        }
    }

    /// Chờ chữ đầu tiên trước khi trả luồng để còn đổi tài khoản hoặc trả lỗi HTTP.
    async fn mo(&self, yc: YeuCau, truc_tiep: bool) -> Result<Luot, LoiApi> {
        let me = self.tu_than.upgrade().ok_or_else(hong)?;
        let (gui, mut nhan) = mpsc::channel(16);
        tokio::spawn(async move {
            // Khách bỏ luồng thì huỷ cả lượt, kể cả lúc con im lặng hoặc đang ghi stdin.
            let kq = tokio::select! {
                biased;
                _ = gui.closed() => return,
                kq = timeout(HAN_LUOT, me.xu_ly(&yc, &gui, truc_tiep)) => kq.unwrap_or_else(|_| Err(het_gio())),
            };
            let _ = gui.send(kq).await;
        });
        let dau = nhan.recv().await.ok_or_else(hong)??;
        Ok(Luot { dau, nhan })
    }
}

struct VoTraLoi {
    ma: String,
    tao: u64,
    model: String,
}

impl VoTraLoi {
    fn moi(model: &str) -> Self {
        Self {
            ma: format!("chatcmpl-{:024x}", rand::random::<u128>() & ((1u128 << 96) - 1)),
            tao: bay_gio(),
            model: format!("clc/{model}"),
        }
    }

    fn tron(&self, chu: &str, k: &KetThuc) -> Value {
        json!({
            "id": self.ma, "object": "chat.completion", "created": self.tao, "model": self.model,
            "choices": [{"index": 0, "message": {"role": "assistant", "content": chu}, "finish_reason": k.ly_do()}],
            "usage": k.usage(),
        })
    }

    fn khuc(&self, delta: Value, dung: Option<&str>) -> String {
        let v = json!({
            "id": self.ma, "object": "chat.completion.chunk", "created": self.tao, "model": self.model,
            "choices": [{"index": 0, "delta": delta, "finish_reason": dung}],
        });
        format!("data: {v}\n\n")
    }

    fn chu(&self, chu: &str, dau: bool) -> String {
        let delta = if dau {
            json!({"role": "assistant", "content": chu})
        } else {
            json!({"content": chu})
        };
        self.khuc(delta, None)
    }

    fn cuoi(&self, k: &KetThuc, kem: bool) -> String {
        let mut ra = self.khuc(json!({}), Some(k.ly_do()));
        if kem {
            let v = json!({
                "id": self.ma, "object": "chat.completion.chunk", "created": self.tao, "model": self.model,
                "choices": [], "usage": k.usage(),
            });
            ra.push_str(&format!("data: {v}\n\n"));
        }
        ra.push_str("data: [DONE]\n\n");
        ra
    }
}

fn tham_so_truy_van(q: &str, ten: &str) -> Option<String> {
    q.split('&').find_map(|cap| {
        let (k, v) = cap.split_once('=')?;
        if k != ten {
            return None;
        }
        let b = v.as_bytes();
        let mut ra = Vec::new();
        let mut i = 0;
        while i < b.len() {
            if b[i] == b'%' {
                let cap = b.get(i + 1..i + 3)?;
                let cao = (cap[0] as char).to_digit(16)?;
                let thap = (cap[1] as char).to_digit(16)?;
                ra.push((cao * 16 + thap) as u8);
                i += 3;
            } else {
                ra.push(if b[i] == b'+' { b' ' } else { b[i] });
                i += 1;
            }
        }
        String::from_utf8(ra).ok()
    })
}

impl LienKetTaiKhoan for ClaudeCli {
    fn duong(&self) -> &'static str {
        "claude-cli"
    }

    fn ten_duong(&self) -> &'static str {
        "Claude CLI"
    }

    fn bang_ma(&self) -> bool {
        false
    }

    /// Cửa sổ đầy nhất còn hiệu lực; đang bị cho nghỉ thì giờ hồi là lúc hết nghỉ.
    fn han_muc(&self, email: &str) -> Option<Value> {
        let email = email.trim().to_ascii_lowercase();
        let luc = bay_gio();
        let tt = self.khoa();
        let t = tt.tk.iter().find(|t| !t.da_go && t.email.as_deref() == Some(email.as_str()))?;
        let het = t.nghi_den > luc;
        let day = t.cua_so.values()
            .filter(|c| c.con_hieu_luc(luc) && c.da_dung.is_some())
            .max_by(|a, b| a.da_dung.unwrap_or(0.0).total_cmp(&b.da_dung.unwrap_or(0.0)));
        let hoi_luc = if het { Some(t.nghi_den) } else { day.and_then(|c| c.hoi_luc) };
        Some(serde_json::json!({
            "goi": null, "da_dung_pct": day.and_then(|c| c.da_dung).map(phan_tram),
            "hoi_luc": hoi_luc, "het": het, "luot": null, "token": null, "luc_do": day.map(|c| c.luc_do)
        }))
    }

    fn cac_muc(&self, email: &str) -> Vec<Value> {
        let email = email.trim().to_ascii_lowercase();
        let luc = bay_gio();
        let tt = self.khoa();
        let Some(t) = tt.tk.iter().find(|t| !t.da_go && t.email.as_deref() == Some(email.as_str())) else {
            return Vec::new();
        };
        let mut ds: Vec<_> = t.cua_so.iter().filter(|(_, c)| c.con_hieu_luc(luc)).collect();
        ds.sort_by(|a, b| a.0.cmp(b.0));
        ds.into_iter()
            .filter_map(|(ten, c)| {
                let nhan = match ten.as_str() {
                    "five_hour" => "5 giờ",
                    "seven_day" => "7 ngày",
                    khac => khac,
                };
                Some(serde_json::json!({
                    "ten": ten, "nhan": nhan, "con_lai": null, "tong": null,
                    "da_dung_pct": phan_tram(c.da_dung?), "reset_luc": c.hoi_luc, "luc_do": c.luc_do
                }))
            })
            .collect()
    }

    fn do_lai<'a>(&'a self, email: &'a str) -> Option<BoxFutureNhan<'a>> {
        Some(Box::pin(self.do_han_muc(email)))
    }

    fn dung_duoc(&self, email: &str) -> Option<bool> {
        let email = email.trim().to_ascii_lowercase();
        let tt = self.khoa();
        if !tt.so.contains_key(&email) {
            return None;
        }
        tt.tk.iter()
            .find(|t| !t.da_go && t.email.as_deref() == Some(email.as_str()))
            .map(|t| !t.hong_phien)
    }

    fn go(&self, email: &str) -> Result<(), String> {
        let email = email.trim().to_ascii_lowercase();
        let (ten, loi) = 'khoi: {
            let mut tt = self.khoa();
            // Chỉ chuyển đang nối thành đã huỷ nối; đang đăng xuất thì
            // giữ nguyên trạng thái, gỡ lần nữa không được đổi dấu của
            // lệnh đăng xuất đang chờ lượt chat trả về.
            let dang_noi = match tt.dang_noi.get_mut(&email) {
                Some(d @ DangNoi::DangNoi) => {
                    *d = DangNoi::DaHuy;
                    true
                }
                Some(DangNoi::DaHuy) => true,
                Some(DangNoi::DangDangXuat) | None => false,
            };
            self.don_luot_het_han(&mut tt, &email);
            let mut so = tt.so.clone();
            let Some(ten) = so.remove(&email) else {
                break 'khoi (None, None);
            };
            // Ghi hỏng thì vẫn gỡ khỏi vòng dùng và đăng xuất, nhưng báo lỗi cho bên gọi.
            // Chỉ bỏ mục khỏi bộ nhớ khi sổ trên đĩa đã thay; ghi hỏng trước đổi tên thì
            // giữ mục để lần gỡ sau ghi lại, không trả thành công khi đĩa vẫn còn mục.
            let loi = match self.ghi_so(&so) {
                Ok(true) => {
                    tt.so = so;
                    None
                }
                Ok(false) => {
                    tt.so = so;
                    Some("không ghi được sổ tài khoản khi gỡ".to_string())
                }
                Err(_) => Some("không ghi được sổ tài khoản khi gỡ".to_string()),
            };
            if !dang_noi {
                // Không cho mở lại thư mục khi lệnh đăng xuất chưa xong.
                tt.dang_noi.insert(email.clone(), DangNoi::DangDangXuat);
            }
            if let Some(t) = tt.tk.iter_mut().find(|t| t.email.as_deref() == Some(email.as_str())) {
                t.da_go = true;
                if t.ban {
                    t.huy_chat.notify_one();
                    self.giai_phong.notify_waiters();
                    break 'khoi (None, loi);
                }
            }
            if dang_noi {
                // Lượt nối bị huỷ giữ quyền dọn thư mục.
                self.giai_phong.notify_waiters();
                break 'khoi (None, loi);
            }
            (Some(ten), loi)
        };
        self.giai_phong.notify_waiters();
        if let Some(ten) = ten {
            self.dang_xuat(self.goc.join(ten), email);
        }
        match loi {
            Some(loi) => Err(loi),
            None => Ok(()),
        }
    }

    fn tien_do(&self, email: &str) -> TienDoLienKet {
        let email = email.trim().to_ascii_lowercase();
        let tt = self.khoa();
        if tt.so.contains_key(&email) && !tt.hong_phien(&email) {
            TienDoLienKet::Xong
        } else {
            TienDoLienKet::ChuaBatDau
        }
    }

    fn bat_dau<'a>(&'a self, email: &'a str) -> BoxFutureLienKet<'a> {
        Box::pin(async move {
            let email = email.trim().to_ascii_lowercase();
            loop {
                let doi = self.giai_phong.notified();
                tokio::pin!(doi);
                doi.as_mut().enable();
                {
                    let mut tt = self.khoa();
                    // Phiên đã bị thu hồi thì mở lượt mới, không trả «đã nối».
                    if tt.so.contains_key(&email) && !tt.hong_phien(&email) {
                        return Ok(MaLienKet { url: String::new(), ma: String::new(), het_luc: 0 });
                    }
                    // Mọi trạng thái cấm ghi đều chặn mở lượt trước khi tạo
                    // thư mục hay chạy CLI; nhánh «đã nối» ở trên vẫn trả.
                    if self.trang_thai_so != TrangThaiSo::GhiDuoc {
                        return Err(hong());
                    }
                    if let Some(cho) = tt.cho.get(&email) {
                        if cho.het_han > Instant::now() {
                            let con = cho.het_han.duration_since(Instant::now()).as_secs();
                            return Ok(MaLienKet { url: cho.dia_chi.clone(), ma: String::new(), het_luc: bay_gio() + con });
                        }
                        self.don_luot_het_han(&mut tt, &email);
                    }
                    if !tt.dang_noi.contains_key(&email) {
                        if !tt.tk.iter().any(|t| !t.da_go && t.email.as_deref() == Some(email.as_str()))
                            && tt.tk.iter().filter(|t| !t.da_go).count() >= 20
                        {
                            return Err(loi(503, "Đã đủ số tài khoản.", "accounts_full"));
                        }
                        tt.dang_noi.insert(email.clone(), DangNoi::DangNoi);
                        break;
                    }
                }
                timeout(Duration::from_secs(20), doi).await.map_err(|_| het_gio())?;
            }
            let _giu = GiuLuotNoi { ncc: self, email: email.clone(), xong: false };
            tao_thu_muc_rieng(&self.goc)?;
            let thu_muc = self.goc.join(ten_thu_muc(&email));
            let da_tao_thu_muc = match std::fs::DirBuilder::new().mode(0o700).create(&thu_muc) {
                Ok(()) => true,
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists && thu_muc.is_dir() => false,
                Err(_) => return Err(hong()),
            };
            let mut con = self.lenh_auth(&thu_muc, &["auth", "login", "--claudeai", "--email", &email])
                .spawn()
                .map_err(|_| hong())?;
            let don = DonCon { pgid: con.id(), thu_muc: std::path::PathBuf::new() };
            let vao = con.stdin.take().ok_or_else(hong)?;
            let ra = con.stdout.take().ok_or_else(hong)?;
            let mut doc = BufReader::new(ra);
            let han = Instant::now() + Duration::from_secs(20);
            let dia_chi = loop {
                let mut dong = String::new();
                let n = timeout_at(han, doc.read_line(&mut dong)).await.map_err(|_| het_gio())?.map_err(|_| hong())?;
                if n == 0 {
                    return Err(hong());
                }
                if let Some(vi) = dong.find("https://claude.ai/oauth/authorize?") {
                    break dong[vi..].trim().to_string();
                }
            };
            let truy_van = dia_chi.split_once('?').map(|(_, q)| q).unwrap_or_default();
            let trang_thai = tham_so_truy_van(truy_van, "state");
            let het_han = Instant::now() + self.han_cho;
            {
                let mut tt = self.khoa();
                if tt.dang_noi.get(&email) != Some(&DangNoi::DangNoi) {
                    return Err(loi(409, "Lượt đăng nhập đã bị huỷ.", "login_cancelled"));
                }
                tt.cho.insert(email.clone(), LuotCho {
                    con,
                    vao,
                    _ra: doc,
                    _don: don,
                    dia_chi: dia_chi.clone(),
                    trang_thai,
                    thu_muc,
                    da_tao_thu_muc,
                    het_han,
                });
            }
            if let Some(me) = self.tu_than.upgrade() {
                let han_cho = self.han_cho;
                tokio::spawn(async move {
                    tokio::time::sleep(han_cho).await;
                    let mut tt = me.khoa();
                    if tt.cho.get(&email).is_some_and(|c| c.het_han <= Instant::now()) {
                        me.don_luot_het_han(&mut tt, &email);
                    }
                });
            }
            Ok(MaLienKet { url: dia_chi, ma: String::new(), het_luc: bay_gio() + self.han_cho.as_secs() })
        })
    }

    fn mo_dang_nhap<'a>(&'a self, email: &'a str) -> crate::nha_cung_cap::BoxFutureMo<'a> {
        Box::pin(async move {
            let ma = self.bat_dau(email).await?;
            Ok((!ma.url.is_empty()).then_some(ma.url))
        })
    }

    fn nhan_dang_nhap<'a>(&'a self, email: &'a str, url: &'a str) -> BoxFutureNhan<'a> {
        Box::pin(async move {
            let email = email.trim().to_ascii_lowercase();
            let sai = || loi(400, "Địa chỉ quay về không hợp lệ.", "invalid_value").thong_diep;
            let con_lai = url.strip_prefix("https://").ok_or_else(sai)?;
            let (may_chu, duong_q) = con_lai.split_once('/').ok_or_else(sai)?;
            if !matches!(may_chu, "platform.claude.com" | "console.anthropic.com") {
                return Err(sai());
            }
            let (duong, truy_van) = duong_q.split_once('?').ok_or_else(sai)?;
            if format!("/{duong}") != "/oauth/code/callback" {
                return Err(sai());
            }
            let ma = tham_so_truy_van(truy_van, "code").filter(|s| !s.is_empty()).ok_or_else(sai)?;
            let trang_thai = tham_so_truy_van(truy_van, "state").filter(|s| !s.is_empty()).ok_or_else(sai)?;
            let mut giu;
            let mut cho = {
                let mut tt = self.khoa();
                match tt.cho.get(&email) {
                    Some(c) if c.het_han > Instant::now() && c.trang_thai.as_ref().is_none_or(|t| *t == trang_thai) => {}
                    Some(c) if c.het_han > Instant::now() => return Err(sai()),
                    _ => return Err(loi(409, "Lượt đăng nhập đã hết hạn.", "login_expired").thong_diep),
                }
                if tt.dang_noi.contains_key(&email) {
                    return Err(loi(409, "Lượt đăng nhập đang được xử lý.", "login_busy").thong_diep);
                }
                let cho = tt.cho.remove(&email).ok_or_else(|| hong().thong_diep)?;
                tt.dang_noi.insert(email.clone(), DangNoi::DangNoi);
                giu = GiuLuotNoi { ncc: self, email: email.clone(), xong: false };
                cho
            };
            let thu_muc = cho.thu_muc.clone();
            cho.vao.write_all(format!("{ma}#{trang_thai}\n").as_bytes()).await.map_err(|_| hong().thong_diep)?;
            cho.vao.shutdown().await.map_err(|_| hong().thong_diep)?;
            let tt_con = timeout(Duration::from_secs(30), cho.con.wait()).await.map_err(|_| het_gio().thong_diep)?.map_err(|_| hong().thong_diep)?;
            drop(cho);
            if !tt_con.success() {
                self.xoa_thu_muc(&thu_muc);
                return Err(loi(400, "Mã đăng nhập không được chấp nhận.", "invalid_value").thong_diep);
            }
            let trang = self.chay_auth(&thu_muc, &["auth", "status"]).await;
            let email_that = trang.as_ref().ok().filter(|t| t["loggedIn"] == true)
                .and_then(|t| t["email"].as_str()).map(str::trim).filter(|e| !e.is_empty());
            let Some(email_that) = email_that else {
                // Phiên có thể đã nằm trên đĩa mà không có mục trong sổ: bỏ luôn, vì sau này không nút nào gỡ được nó.
                let _ = self.chay_auth(&thu_muc, &["auth", "logout"]).await;
                self.xoa_thu_muc(&thu_muc);
                return Err(trang.err().unwrap_or_else(hong).thong_diep);
            };
            if !email_that.eq_ignore_ascii_case(&email) {
                let _ = self.chay_auth(&thu_muc, &["auth", "logout"]).await;
                self.xoa_thu_muc(&thu_muc);
                return Err(loi(400, "Trang đang đăng nhập bằng tài khoản khác", "email_khong_khop").thong_diep);
            }
            let ket_qua_ghi = 'ghi: {
                let mut tt = self.khoa();
                if tt.dang_noi.get(&email) != Some(&DangNoi::DangNoi) {
                    return Err(loi(409, "Lượt đăng nhập đã bị huỷ.", "login_cancelled").thong_diep);
                }
                if !tt.tk.iter().any(|t| !t.da_go && t.email.as_deref() == Some(email.as_str()))
                    && tt.tk.iter().filter(|t| !t.da_go).count() >= 20
                {
                    self.xoa_thu_muc(&thu_muc);
                    return Err(loi(503, "Đã đủ số tài khoản.", "accounts_full").thong_diep);
                }
                // Ghi xong mới đưa vào vòng dùng, không nhả khoá giữa hai bước.
                let mut so = tt.so.clone();
                so.insert(email.clone(), ten_thu_muc(&email));
                let da_dong_bo = match self.ghi_so(&so) {
                    Ok(da_dong_bo) => da_dong_bo,
                    Err(e) if !tt.so.contains_key(&email) => break 'ghi Err(e.thong_diep),
                    Err(e) => return Err(e.thong_diep),
                };
                tt.so = so;
                let home = thu_muc.to_string_lossy().into_owned();
                if let Some(t) = tt.tk.iter_mut().find(|t| t.email.as_deref() == Some(email.as_str())) {
                    t.home = home;
                    t.da_go = false;
                    t.huy_chat = Arc::new(Notify::new());
                    t.vua_loi = false;
                    t.hong_phien = false;
                } else if let Some(t) = tt.tk.iter_mut().find(|t| t.home == home && t.email.is_none()) {
                    // Giữ nguyên lượt đang bận và hạn mức của tài khoản cấu hình.
                    t.email = Some(email.clone());
                    t.hong_phien = false;
                } else {
                    tt.tk.push(TaiKhoan { home, email: Some(email.clone()), da_go: false, ban: false, huy_chat: Arc::new(Notify::new()), cua_so: HashMap::new(), nghi_den: 0, vua_loi: false, hong_phien: false, het_goi: false });
                }
                tt.dang_noi.remove(&email);
                giu.xong = true;
                Ok(da_dong_bo)
            };
            let da_dong_bo = match ket_qua_ghi {
                Ok(da_dong_bo) => da_dong_bo,
                Err(e) => {
                    let _ = self.chay_auth(&thu_muc, &["auth", "logout"]).await;
                    self.xoa_thu_muc(&thu_muc);
                    return Err(e);
                }
            };
            self.giai_phong.notify_waiters();
            if !da_dong_bo {
                return Err(hong().thong_diep);
            }
            Ok(())
        })
    }
}

impl NhaCungCapChat for ClaudeCli {
    fn id(&self) -> &str {
        "claude-cli"
    }

    fn nhom(&self) -> Option<&str> {
        Some("claude")
    }

    fn lien_ket(&self) -> Option<&dyn LienKetTaiKhoan> {
        Some(self)
    }

    fn ten(&self) -> &str {
        "Claude Code"
    }

    fn tien_to(&self) -> &str {
        "clc"
    }

    fn cung_cap(&self) -> Vec<String> {
        vec!["chat".to_string()]
    }

    fn danh_sach_models(&self) -> Vec<ThongTinModel> {
        MODELS.iter().map(|&id| ThongTinModel {
            id: id.to_string(),
            nhan: id.to_string().into(),
            kha_nang: Default::default(),
            muc: vec![],
        }).collect()
    }

    fn dang_dung(&self) -> bool {
        self.khoa().tk.iter().any(|t| !t.da_go)
    }

    fn con_tra_loi(&self) -> bool {
        let luc = bay_gio();
        self.khoa().tk.iter().any(|t| !t.da_go && t.nghi_den <= luc)
    }

    fn trang_thai_suc_khoe(&self) -> Option<Value> {
        let tt = self.khoa();
        let luc = bay_gio();
        let ds: Vec<Value> = tt.tk.iter().filter(|t| !t.da_go).enumerate().map(|(i, t)| {
            let cua_so: HashMap<&String, Value> = t.cua_so.iter().filter(|(_, c)| c.con_hieu_luc(luc)).map(|(ten, c)| {
                (ten, json!({"da_dung": c.da_dung, "hoi_luc": c.hoi_luc, "het": c.het}))
            }).collect();
            json!({
                "thu_tu": i, "dang_ban": t.ban, "het_goi": t.het_goi, "han_muc": cua_so,
                "nghi_den": (t.nghi_den > luc).then_some(t.nghi_den),
            })
        }).collect();
        Some(json!({"tai_khoan": ds, "so_model": MODELS.len()}))
    }

    fn chat<'a>(&'a self, than: &'a Value, stream: bool) -> BoxFutureChat<'a> {
        Box::pin(async move {
            let yc = doc_yeu_cau(than)?;
            let vo = VoTraLoi::moi(&yc.model);
            let kem = than["stream_options"]["include_usage"] == true;
            let Luot { dau, mut nhan } = self.mo(yc, false).await?;
            let mut su = dau;
            let mut chu = String::new();
            let mut khung = Vec::new();
            loop {
                match su {
                    Su::Chu(c) => {
                        if stream {
                            khung.push(vo.chu(&c, khung.is_empty()).into_bytes());
                        } else {
                            chu.push_str(&c);
                        }
                    }
                    Su::Xong(k) => {
                        if stream {
                            if khung.is_empty() {
                                khung.push(vo.chu("", true).into_bytes());
                            }
                            khung.push(vo.cuoi(&k, kem).into_bytes());
                            return Ok(PhanHoiChat::Sse(khung));
                        }
                        return Ok(PhanHoiChat::Json(vo.tron(&chu, &k).to_string().into_bytes()));
                    }
                }
                su = nhan.recv().await.ok_or_else(hong)??;
            }
        })
    }

    fn chat_luong<'a>(&'a self, than: &'a Value) -> BoxFutureLuong<'a> {
        Box::pin(async move {
            let yc = doc_yeu_cau(than)?;
            let vo = VoTraLoi::moi(&yc.model);
            let kem = than["stream_options"]["include_usage"] == true;
            let Luot { dau, nhan } = self.mo(yc, true).await?;
            let tt = Some((vo, nhan, Some(dau)));
            Ok(KetQuaLuong::Luong(Box::pin(futures_util::stream::unfold(tt, move |tt| async move {
                let (vo, mut nhan, dau) = tt?;
                let la_dau = dau.is_some();
                let su = match dau {
                    Some(su) => Ok(su),
                    None => nhan.recv().await.unwrap_or_else(|| Err(hong())),
                };
                match su {
                    Ok(Su::Chu(c)) => {
                        let ra = vo.chu(&c, la_dau);
                        Some((Ok(ra.into()), Some((vo, nhan, None))))
                    }
                    Ok(Su::Xong(k)) => {
                        let mut ra = if la_dau { vo.chu("", true) } else { String::new() };
                        ra.push_str(&vo.cuoi(&k, kem));
                        Some((Ok(ra.into()), None))
                    }
                    Err(e) => {
                        let v = json!({"error": {"message": e.thong_diep, "type": "api_error", "code": e.code}});
                        Some((Ok(format!("data: {v}\n\n").into()), None))
                    }
                }
            }))))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chi_loi_goi_theo_cau_truc_moi_la_het_goi() {
        assert!(loi_goi(&json!({"error": "billing_error"})));
        assert!(loi_goi(&json!({"error": {"type": "billing_error"}})));
        assert!(!loi_goi(&json!({"error": {"type": "permission_error"}})));
        assert!(!loi_goi(&json!({"api_error_status": 403, "result": "model không được phép"})));
        let (ma, tin, ma_loi) = loi_nguon_403(&json!({
            "api_error_status": 403, "result": "model không được phép",
            "error": {"type": "permission_error"}
        }));
        assert_eq!((ma, tin.as_str(), ma_loi.as_str()), (403, "model không được phép", "permission_error"));
    }

    #[test]
    fn go_ghi_so_hong_giu_muc_de_go_lai() {
        let d = std::env::temp_dir().join(format!("w2a-claude-go-{}-{:032x}", std::process::id(), rand::random::<u128>()));
        std::fs::create_dir_all(d.join("claude-cli")).expect("tạo");
        std::fs::write(d.join("claude-cli/tai-khoan.json"), b"hong").expect("ghi sổ hỏng");
        let ncc = ClaudeCli::khoi_tao(CauHinhClaude {
            bin: "claude-gia-khong-co".into(), homes: vec![], toi_da_dong_thoi: 1,
            thu_muc_du_lieu: d.clone(), han_cho_giay: 1,
        });
        let ten = "0123456789abcdef0123456789abcdef";
        {
            let mut tt = ncc.khoa();
            tt.so.insert("a@vi-du.test".into(), ten.into());
            tt.tk.push(TaiKhoan {
                home: d.join("claude-cli").join(ten).to_string_lossy().into_owned(),
                email: Some("a@vi-du.test".into()), da_go: false, ban: false,
                huy_chat: Arc::new(Notify::new()), cua_so: HashMap::new(), nghi_den: 0,
                vua_loi: false, hong_phien: false, het_goi: false,
            });
        }
        assert!(ncc.go("a@vi-du.test").is_err());
        assert!(ncc.khoa().so.contains_key("a@vi-du.test"), "ghi hỏng không được xoá mục khỏi bộ nhớ");
        assert!(ncc.go("a@vi-du.test").is_err(), "sổ trên đĩa còn mục thì gỡ lại không được báo thành công");
        assert!(ncc.khoa().so.contains_key("a@vi-du.test"));
        let _ = std::fs::remove_dir_all(&d);
    }
}
