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
    BoxFutureChat, BoxFutureLuong, KetQuaLuong, NhaCungCapChat, PhanHoiChat, ThongTinModel, chi_nhan_chu,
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
}

impl CauHinhClaude {
    pub fn tu_moi_truong() -> Option<Self> {
        let bin = std::env::var("CLAUDE_CLI_BIN").ok()?.trim().to_string();
        let homes: Vec<String> = std::env::var("CLAUDE_CLI_HOMES")
            .ok()?
            .split(':')
            .map(str::trim)
            .filter(|h| !h.is_empty())
            .map(str::to_string)
            .collect();
        if bin.is_empty() || homes.is_empty() {
            return None;
        }
        Some(Self { bin, homes, toi_da_dong_thoi: 4 })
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

#[derive(Default)]
struct CuaSo {
    da_dung: Option<f64>,
    hoi_luc: Option<u64>,
    het: bool,
}

impl CuaSo {
    fn doc(v: &Value) -> Self {
        Self {
            da_dung: v["utilization"].as_f64().map(|n| n.clamp(0.0, 1.0)),
            hoi_luc: v["resetsAt"].as_u64(),
            het: v["status"] == "rejected",
        }
    }

    fn con_hieu_luc(&self, luc: u64) -> bool {
        self.hoi_luc.is_none_or(|m| m > luc)
    }
}

struct TaiKhoan {
    home: String,
    ban: bool,
    cua_so: HashMap<String, CuaSo>,
    nghi_den: u64,
    vua_loi: bool,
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

struct TrangThai {
    tk: Vec<TaiKhoan>,
    vi_tri: usize,
}

pub struct ClaudeCli {
    bin: String,
    tt: Mutex<TrangThai>,
    tran: Arc<Semaphore>,
    giai_phong: Notify,
    tu_than: std::sync::Weak<Self>,
}

struct GiuTaiKhoan {
    ncc: Arc<ClaudeCli>,
    chi_so: usize,
    home: String,
}

impl Drop for GiuTaiKhoan {
    fn drop(&mut self) {
        self.ncc.khoa().tk[self.chi_so].ban = false;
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
    LoiTaiKhoan,
}

type Nhan = mpsc::Receiver<Result<Su, LoiApi>>;
type Gui = mpsc::Sender<Result<Su, LoiApi>>;

struct Luot {
    dau: Su,
    nhan: Nhan,
}

impl ClaudeCli {
    pub fn khoi_tao(cfg: CauHinhClaude) -> Arc<Self> {
        let mut da_co = HashSet::new();
        let tk = cfg.homes.into_iter()
            .filter(|h| !h.trim().is_empty())
            .filter_map(|h| std::path::absolute(h).ok()?.into_os_string().into_string().ok())
            .filter(|h| da_co.insert(h.clone()))
            .map(|home| TaiKhoan { home, ban: false, cua_so: HashMap::new(), nghi_den: 0, vua_loi: false })
            .collect();
        // Đường tương đối tính từ máy chủ, tên lệnh đơn vẫn tìm qua PATH.
        let bin = if cfg.bin.contains('/') {
            std::path::absolute(&cfg.bin).ok().and_then(|p| p.into_os_string().into_string().ok()).unwrap_or_default()
        } else {
            cfg.bin
        };
        Arc::new_cyclic(|w| Self {
            bin,
            tt: Mutex::new(TrangThai { tk, vi_tri: 0 }),
            tran: Arc::new(Semaphore::new(cfg.toi_da_dong_thoi.max(1))),
            giai_phong: Notify::new(),
            tu_than: w.clone(),
        })
    }

    fn khoa(&self) -> std::sync::MutexGuard<'_, TrangThai> {
        self.tt.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn chon(self: &Arc<Self>, da_thu: &HashSet<usize>, co_loi_tai_khoan: bool, danh_thuc: &mut Instant) -> Result<Option<GiuTaiKhoan>, LoiApi> {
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
            return Ok(Some(GiuTaiKhoan { ncc: self.clone(), chi_so: i, home: tt.tk[i].home.clone() }));
        }
        if co_ban {
            if let Some(moc) = som_nhat {
                let luc = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
                let con = Duration::from_secs(moc).saturating_sub(luc);
                *danh_thuc = (*danh_thuc).min(Instant::now() + con.min(CHO_TAI_KHOAN));
            }
            return Ok(None);
        }
        if n == 0 {
            return Err(loi(503, "Chưa có tài khoản.", "no_accounts"));
        }
        if co_loi_tai_khoan {
            return Err(hong());
        }
        let mut e = loi(429, "Các tài khoản đã hết hạn mức.", "rate_limit_exceeded");
        if let Some(moc) = som_nhat {
            e = loi(429, format!("Các tài khoản đã hết hạn mức. Mốc hồi sớm nhất: {moc}."), "rate_limit_exceeded")
                .voi_tieu_de("Retry-After", moc.saturating_sub(luc).max(1).to_string());
        }
        Err(e)
    }

    async fn muon(self: &Arc<Self>, da_thu: &HashSet<usize>, co_loi_tai_khoan: bool) -> Result<GiuTaiKhoan, LoiApi> {
        let han = Instant::now() + CHO_TAI_KHOAN;
        loop {
            let cho = self.giai_phong.notified();
            tokio::pin!(cho);
            cho.as_mut().enable();
            let mut danh_thuc = han;
            if let Some(giu) = self.chon(da_thu, co_loi_tai_khoan, &mut danh_thuc)? {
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
                Some("result") => {
                    // Chỉ bỏ qua lỗi khi chính kết quả xác nhận dừng vì trần chữ.
                    dung_vi_dai = ket.dai && v["is_error"] == true && v["stop_reason"] == "max_tokens";
                    if v["is_error"] == true && !dung_vi_dai {
                        if !da_gui && !ket.dai {
                            return Ok(KetQuaChay::LoiTaiKhoan);
                        }
                        return Err(hong());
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
        loop {
            let giu = self.muon(&da_thu, co_loi_tai_khoan).await?;
            let i = giu.chi_so;
            match self.chay(yc, &giu, gui, truc_tiep).await? {
                KetQuaChay::Xong(k) => {
                    self.khoa().tk[i].vua_loi = false;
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
                KetQuaChay::LoiTaiKhoan => {
                    co_loi_tai_khoan = true;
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

impl NhaCungCapChat for ClaudeCli {
    fn id(&self) -> &str {
        "claude-cli"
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
        }).collect()
    }

    fn dang_dung(&self) -> bool {
        !self.khoa().tk.is_empty()
    }

    fn con_tra_loi(&self) -> bool {
        let luc = bay_gio();
        self.khoa().tk.iter().any(|t| t.nghi_den <= luc)
    }

    fn trang_thai_suc_khoe(&self) -> Option<Value> {
        let tt = self.khoa();
        let luc = bay_gio();
        let ds: Vec<Value> = tt.tk.iter().enumerate().map(|(i, t)| {
            let cua_so: HashMap<&String, Value> = t.cua_so.iter().filter(|(_, c)| c.con_hieu_luc(luc)).map(|(ten, c)| {
                (ten, json!({"da_dung": c.da_dung, "hoi_luc": c.hoi_luc, "het": c.het}))
            }).collect();
            json!({
                "thu_tu": i, "dang_ban": t.ban, "han_muc": cua_so,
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
