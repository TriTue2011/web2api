//! email — gửi thư qua SMTP, nhận lệnh qua thư đến bằng IMAP (bản Rust của `modules/email`).
//!
//! Khác bản Python, có chủ ý:
//! - địa chỉ «Từ» của thư ai cũng ghi bừa được, nên chỉ nhận thư mà máy chủ thư xác nhận đúng người gửi (DMARC, DKIM hoặc SPF khớp
//!   tên miền). Máy chủ không có dấu xác nhận thì không nhận lệnh, trừ khi hộp thư khai `nhan_khong_xac_thuc`;
//! - chỉ xử lý thư tới SAU khi cài, thư cũ chưa đọc không bị chạy như lệnh;
//! - lệnh là dòng chữ đầu tiên của thư (bản cũ ghép cả tiêu đề vào nên không lệnh nào chạy được), trả lời về đúng người gửi;
//! - không nêu người nhận thì gửi cho chính hộp thư đó, nhờ vậy dùng làm nơi báo tin được; gửi được tệp đính kèm;
//! - mất mạng lâu vẫn tự nối lại; chỉ dừng hẳn khi máy chủ từ chối mật khẩu ba lần;
//! - chứng chỉ tự ký được nhớ vân tay lúc cài thay vì nhận chứng chỉ nào cũng được.

use std::collections::BTreeMap;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use mail_builder::MessageBuilder;
use mail_builder::headers::raw::Raw;
use mail_parser::{Message, MessageParser};
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};

use super::email_day::{Imap, LoiThu, NoiToi, Smtp, Tin};
use super::tls_ghim::VanTay;
use super::{BoiCanh, BoxFuture, ModuleRust, doc_mang, sach};
use crate::quan_tri::gui_ra::{KenhDich, KenhRaProvider};
use crate::quan_tri::tien_ich::{ghi_nguyen_tu_quyen, tao_thu_muc_rieng};
use crate::ssrf::kiem_va_phan_giai_url;

const THU_TOI_DA: usize = 2 * 1024 * 1024;
const THU_MOI_LUOT: usize = 10;
const TEP_GUI_TOI_DA: usize = 20 * 1024 * 1024;
/// Mặc định của `poll_toi_thieu_giay`: sàn bảo vệ máy chủ thư thật khỏi bị hỏi dồn (và tài khoản khỏi bị khoá vì hỏi quá dày).
const SAN_POLL_GIAY: u64 = 20;
const SAI_MAT_KHAU_TOI_DA: u32 = 3;

struct Hop {
    id: String,
    ten: String,
    bat: bool,
    user: String,
    mat_khau: String,
    imap: (String, u16),
    smtp: (String, u16),
    kiem_tls: bool,
    van_tay_imap: Option<VanTay>,
    van_tay_smtp: Option<VanTay>,
    nguoi_gui: Vec<String>,
    danh_dau: bool,
    moi: Duration,
    /// Máy chủ có ghi kết quả xác thực người gửi vào thư đến không; đo lúc cài.
    dong_dau: bool,
    nhan_khong_xac_thuc: bool,
    /// Khai báo gốc, để lưu lại kèm những gì đo được lúc cài.
    goc: Value,
    /// Lịch hỏi dùng chung giữa các bản module của cùng hộp thư: vòng lập lịch bên ngoài có thể còn
    /// cầm bản cũ sau khi lưu cấu hình, nên bản mới ghi lịch vào đây thì vòng cũ cũng thấy ngay.
    tt: Arc<Mutex<TinhHinh>>,
}

#[derive(Default)]
struct TinhHinh {
    /// Lần hỏi kế tiếp; `None` là hỏi ngay.
    toi: Option<Instant>,
    /// Nhịp hỏi của bản cấu hình mới nhất đã qua `kiem`; `None` là dùng nhịp khai trong hộp thư.
    moi: Option<Duration>,
    loi: Option<String>,
    so_loi: u32,
    sai_mat_khau: u32,
    /// Số thư bỏ qua theo lý do.
    bo: BTreeMap<&'static str, u64>,
}

struct Email {
    id: String,
    ds: Vec<Hop>,
    nguoi_nhan: Vec<String>,
    cho_phep_loopback: bool,
    tep: PathBuf,
}

fn khoa<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Địa chỉ thư đã chuẩn hoá. Chỉ nhận ký tự thường gặp: địa chỉ đi vào lệnh SMTP và đầu thư.
pub(super) fn dia_chi(s: &str) -> Option<String> {
    let s = s.trim().to_ascii_lowercase();
    let (ten, mien) = s.split_once('@')?;
    let duoc = |c: char| c.is_ascii_alphanumeric() || "!#$%&'*+/=?^_`{|}~.-".contains(c);
    let mien_dung = mien.split('.').all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-'));
    ((1..=64).contains(&ten.len()) && ten.chars().all(duoc) && mien.len() <= 253 && mien_dung).then_some(s)
}

/// Khớp nguyên địa chỉ, `@tên-miền`, hoặc `*`.
fn khop(ds: &[String], dc: &str) -> bool {
    ds.iter().any(|m| m == "*" || m == dc || (m.starts_with('@') && dc.ends_with(m.as_str())))
}

pub(super) fn doc_ds(v: Option<&Value>) -> Vec<String> {
    let ds: Vec<String> = match v {
        Some(Value::String(s)) => s.split([',', '\n']).map(String::from).collect(),
        Some(Value::Array(a)) => a.iter().filter_map(Value::as_str).map(String::from).collect(),
        _ => Vec::new(),
    };
    ds.into_iter().map(|s| s.trim().to_ascii_lowercase()).filter(|s| !s.is_empty()).collect()
}

/// Mỗi dòng một mật khẩu, giữ nguyên khoảng trắng, dấu phẩy và các mật khẩu giống nhau. Khác `ds_khoa` của khoá API: mật khẩu ứng
/// dụng của Google hiện ra có dấu cách ở giữa.
pub(super) fn ds_mat_khau(v: Option<&Value>) -> Vec<String> {
    let tho = match v {
        Some(Value::Array(a)) => a.iter().filter_map(Value::as_str).collect(),
        Some(Value::String(s)) => vec![s.as_str()],
        _ => Vec::new(),
    };
    tho.into_iter().flat_map(str::lines).map(str::trim).filter(|d| !d.is_empty()).map(String::from).collect()
}

pub(super) fn dung(bc: &BoiCanh<'_>) -> Result<Arc<dyn ModuleRust>, String> {
    let khai = doc_mang(bc.cau_hinh.get("tai_khoan"), "tai_khoan")?;
    let mat_khau = ds_mat_khau(bc.cau_hinh.get("mat_khau"));
    if khai.is_empty() {
        return Err("Chưa khai hộp thư nào (tai_khoan).".into());
    }
    if khai.len() != mat_khau.len() {
        return Err(format!("Có {} hộp thư nhưng {} mật khẩu; hai danh sách phải cùng số lượng và cùng thứ tự.", khai.len(), mat_khau.len()));
    }
    let san_poll = bc.so("poll_toi_thieu_giay", SAN_POLL_GIAY, 1..=3600)?;
    // Lịch hỏi theo thư mục dữ liệu và mã hộp: bản module dựng lại khi lưu cấu hình dùng chung
    // một lịch với bản đang chạy, thay vì mỗi bản giữ mốc `toi` riêng.
    static LICH: OnceLock<Mutex<BTreeMap<(PathBuf, String), Arc<Mutex<TinhHinh>>>>> = OnceLock::new();
    let mut ds: Vec<Hop> = Vec::new();
    for (i, (h, mk)) in khai.into_iter().zip(mat_khau).enumerate() {
        let mut hop = dung_hop(h, mk, bc.cho_phep_loopback, san_poll).map_err(|e| format!("Hộp thư thứ {}: {e}", i + 1))?;
        if ds.iter().any(|d| d.id == hop.id) {
            return Err(format!("Hộp thư thứ {}: trùng mã «{}» với hộp khác.", i + 1, sach(&hop.id, 40)));
        }
        hop.tt = khoa(LICH.get_or_init(Mutex::default))
            .entry((bc.thu_muc.clone(), hop.id.clone()))
            .or_default()
            .clone();
        ds.push(hop);
    }
    Ok(Arc::new(Email {
        id: bc.id.into(),
        ds,
        nguoi_nhan: doc_ds(bc.cau_hinh.get("nguoi_nhan_cho_phep")),
        cho_phep_loopback: bc.cho_phep_loopback,
        tep: bc.thu_muc.join("da_doc.json"),
    }))
}

/// `san_poll`: số giây nhỏ nhất giữa hai lần hỏi thư (thiết lập module `poll_toi_thieu_giay`, mặc định 20).
fn dung_hop(h: Value, mat_khau: String, thu: bool, san_poll: u64) -> Result<Hop, String> {
    let chu = |k: &str| h.get(k).and_then(Value::as_str).map_or("", str::trim);
    let co = |k: &str, md: bool| h.get(k).and_then(Value::as_bool).unwrap_or(md);
    let user = dia_chi(chu("user")).ok_or("«user» phải là địa chỉ thư.")?;
    let may = |k: &str| -> Result<String, String> {
        let m = chu(k).trim_end_matches('.').to_ascii_lowercase();
        let dung = !m.is_empty() && m.len() <= 253 && m.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-'));
        if dung { Ok(m) } else { Err(format!("«{k}» phải là tên máy chủ, ví dụ imap.gmail.com.")) }
    };
    let imap = may("imap_host")?;
    let smtp = if chu("smtp_host").is_empty() {
        imap.strip_prefix("imap.").map_or_else(|| imap.clone(), |d| format!("smtp.{d}"))
    } else {
        may("smtp_host")?
    };
    let cong = |k: &str, md: u16, duoc: &[u16], may: &str| -> Result<u16, String> {
        let n = match h.get(k) {
            None | Some(Value::Null) => Some(md),
            Some(v) => v.as_u64().or_else(|| v.as_str()?.trim().parse().ok()).and_then(|n| u16::try_from(n).ok()),
        };
        // Cổng khác chỉ dành cho test với máy giả.
        n.filter(|n| duoc.contains(n) || (thu && may == "127.0.0.1")).ok_or_else(|| format!("«{k}» chỉ nhận {duoc:?}: các cổng khác không bắt buộc mã hoá."))
    };
    let moi = h.get("poll_seconds").and_then(Value::as_u64).unwrap_or(60).clamp(san_poll, 3600);
    let van_tay = |k: &str| match chu(k) {
        "" => Ok(None),
        s => VanTay::doc(s).map(Some).ok_or_else(|| format!("«{k}» không phải vân tay SHA-256.")),
    };
    let id = match chu("id") {
        "" => Sha256::digest(user.as_bytes())[..4].iter().map(|b| format!("{b:02x}")).collect(),
        s => sach(s, 64),
    };
    Ok(Hop {
        id,
        ten: Some(sach(chu("label"), 80)).filter(|t| !t.is_empty()).unwrap_or_else(|| user.clone()),
        bat: co("enabled", true),
        imap: (imap.clone(), cong("imap_port", 993, &[993], &imap)?),
        smtp: (smtp.clone(), cong("smtp_port", 465, &[465, 587], &smtp)?),
        kiem_tls: co("verify_ssl", true),
        van_tay_imap: van_tay("van_tay_imap")?,
        van_tay_smtp: van_tay("van_tay_smtp")?,
        nguoi_gui: doc_ds(h.get("allowed_senders")),
        danh_dau: co("mark_seen", true),
        moi: Duration::from_secs(moi),
        dong_dau: co("dong_dau", false),
        nhan_khong_xac_thuc: co("nhan_khong_xac_thuc", false),
        user,
        mat_khau,
        goc: h,
        tt: Arc::default(),
    })
}

/// Bỏ chú thích trong ngoặc tròn và mọi thứ trong ngoặc kép: hai chỗ đó chép lại chữ của người gửi, có thể chứa sẵn «; dkim=pass».
fn bo_chu_thich(s: &str) -> String {
    let (mut ra, mut sau, mut kep) = (String::new(), 0_usize, false);
    let mut it = s.chars();
    while let Some(c) = it.next() {
        match c {
            '\\' => drop(it.next()),
            '"' if sau == 0 => kep = !kep,
            '(' if !kep => sau += 1,
            ')' if !kep => sau = sau.saturating_sub(1),
            c if !kep && sau == 0 => ra.push(c),
            _ => {}
        }
    }
    ra
}

/// Dấu `Authentication-Results` do máy chủ của mình ghi có xác nhận thư đúng là của tên miền `mien` không.
fn da_xac_thuc(dau: &str, mien: &str) -> bool {
    // Chỉ khớp đúng tên miền người gửi: tên miền con đã xác thực không đứng thay được tên miền cha (và ngược lại), trừ khi
    // DMARC đạt với đúng `header.from` — lúc đó máy chủ nhận đã tự kiểm quan hệ tên miền con theo căn chỉnh DMARC.
    let thuoc = |a: &str| a.trim_matches(['"', '<', '>', ';']).rsplit('@').next().unwrap_or("").eq_ignore_ascii_case(mien);
    let mut dat = false;
    for p in bo_chu_thich(dau).split(';') {
        let mut tu = p.split_ascii_whitespace();
        let Some((cach, kq)) = tu.next().and_then(|t| t.split_once('=')) else { continue };
        let thuoc_tinh: Vec<(&str, &str)> = tu.filter_map(|t| t.split_once('=')).collect();
        let lay = |k: &str| thuoc_tinh.iter().find(|(a, _)| a.eq_ignore_ascii_case(k)).map(|(_, v)| *v);
        let qua = kq.eq_ignore_ascii_case("pass");
        match cach.to_ascii_lowercase().as_str() {
            "dmarc" if kq.eq_ignore_ascii_case("fail") => return false,
            "dmarc" => dat |= qua && lay("header.from").is_some_and(thuoc),
            "dkim" => dat |= qua && lay("header.d").or_else(|| lay("header.i")).is_some_and(thuoc),
            "spf" => dat |= qua && lay("smtp.mailfrom").is_some_and(thuoc),
            _ => {}
        }
    }
    dat
}

fn dau_thu<'a>(thu: &'a Message<'_>, ten: &str) -> Vec<&'a str> {
    thu.headers_raw().filter(|(k, _)| k.eq_ignore_ascii_case(ten)).map(|(_, v)| v).collect()
}

/// Địa chỉ người gửi, và máy chủ nhận thư có xác nhận đúng là tên miền đó gửi không.
pub(super) fn nguoi_gui(thu: &Message<'_>) -> Result<(String, bool), &'static str> {
    // Hai dòng «Từ» là mẹo giả người gửi: mỗi chương trình đọc một dòng.
    if dau_thu(thu, "From").len() != 1 {
        return Err("gia_nguoi_gui");
    }
    let tu = thu.from().map(|a| a.iter().collect::<Vec<_>>()).unwrap_or_default();
    let [tu] = tu.as_slice() else { return Err("gia_nguoi_gui") };
    let dc = tu.address().and_then(dia_chi).ok_or("gia_nguoi_gui")?;
    // Máy chủ nhận luôn ghi dấu của mình lên trên cùng; các dấu bên dưới là do người gửi mang theo, không đáng tin.
    let that = dau_thu(thu, "Authentication-Results").first().is_some_and(|d| da_xac_thuc(d, dc.rsplit('@').next().unwrap_or("")));
    Ok((dc, that))
}

/// Lệnh trong một bức thư: (người gửi, tên tự khai, dòng chữ đầu tiên), hoặc lý do bỏ qua.
fn doc_lenh(hop: &Hop, tho: &[u8]) -> Result<(String, String, String), &'static str> {
    let thu = MessageParser::default().parse(tho).ok_or("thu_hong")?;
    let (dc, that) = nguoi_gui(&thu)?;
    if !khop(&hop.nguoi_gui, &dc) {
        return Err("nguoi_la");
    }
    // Thư do máy gửi (kể cả thư trả lời của chính mình) thì không trả lời, tránh hai máy nhắn nhau mãi.
    if dau_thu(&thu, "Auto-Submitted").iter().any(|v| !v.trim().eq_ignore_ascii_case("no")) {
        return Err("thu_tu_dong");
    }
    if !(hop.dong_dau && that) && !hop.nhan_khong_xac_thuc {
        return Err("chua_xac_thuc");
    }
    let than = thu.body_text(0).unwrap_or_default();
    let dong = than.lines().map(str::trim).find(|d| !d.is_empty() && !d.starts_with('>')).map(String::from);
    let lenh = dong.or_else(|| thu.subject().map(String::from)).map(|d| sach(&d, 1000)).filter(|d| !d.is_empty()).ok_or("thu_trong")?;
    let ten = thu.from().and_then(|a| a.first()).and_then(|a| a.name()).unwrap_or("");
    Ok((dc, sach(ten, 60), lenh))
}

impl Hop {
    async fn noi_toi(&self, (may, cong): &(String, u16), van_tay: Option<VanTay>, cai: bool, thu: bool) -> Result<NoiToi, LoiThu> {
        let tin = match (self.kiem_tls, van_tay) {
            (true, _) => Tin::NhaCap,
            (false, None) if !cai => return Err(LoiThu::Mang("chưa ghi nhớ chứng chỉ của máy chủ thư: mở Cài đặt của module rồi bấm Lưu".into())),
            (false, g) => Tin::Ghim(g),
        };
        let kiem = kiem_va_phan_giai_url(&format!("https://{may}:{cong}"), thu).await;
        let (_, _, _, ip) = kiem.map_err(|_| LoiThu::Mang(format!("không phân giải được máy chủ «{may}», hoặc địa chỉ bị chặn")))?;
        Ok(NoiToi { ten: may.clone(), dia_chi: SocketAddr::new(ip, *cong), tin })
    }

    async fn mo_imap(&self, cai: bool, thu: bool) -> Result<(Imap, Option<VanTay>), LoiThu> {
        Imap::mo(&self.noi_toi(&self.imap, self.van_tay_imap, cai, thu).await?, &self.user, &self.mat_khau).await
    }

    async fn mo_smtp(&self, cai: bool, thu: bool) -> Result<(Smtp, Option<VanTay>), LoiThu> {
        let n = self.noi_toi(&self.smtp, self.van_tay_smtp, cai, thu).await?;
        // Máy giả trong test nói TLS ngay trừ cổng lẻ.
        let starttls = self.smtp.1 == 587 || (thu && self.smtp.0 == "127.0.0.1" && self.smtp.1 % 2 == 1);
        Smtp::mo(&n, starttls, &self.user, &self.mat_khau).await
    }

    /// Đăng nhập thật cả hai chiều; trả khai báo kèm vân tay, việc máy chủ có xác nhận người gửi hay không,
    /// và mốc (UIDVALIDITY, UID cuối) lúc cài để nơi gọi ghi sổ — mốc không đi vào khai báo lưu lại.
    async fn kiem(&self, thu: bool) -> Result<(Value, (u32, u32)), String> {
        let nhan = async {
            let (mut i, vt) = self.mo_imap(true, thu).await?;
            let h = i.mo_hop_thu(false).await?;
            let dau = i.dem_dong_dau(h.so_thu).await?;
            i.dong().await;
            Ok::<_, LoiThu>((dau, vt, h.validity, h.uid_toi))
        };
        let (nhan, gui) = tokio::join!(nhan, self.mo_smtp(true, thu));
        let loi = |e: LoiThu| {
            let them = if matches!(e, LoiThu::DangNhap(_)) { ". Gmail, Yahoo và Outlook cần «mật khẩu ứng dụng», không dùng mật khẩu đăng nhập" } else { "" };
            format!("Hộp thư «{}»: {}{them}.", self.ten, e.cau())
        };
        let ((co, tong), vt_imap, validity, uid_toi) = nhan.map_err(loi)?;
        let (_, vt_smtp) = gui.map_err(loi)?;
        let mut g = self.goc.clone();
        // Cần vài thư để kết luận: hộp mới tinh thì coi như chưa rõ.
        g["dong_dau"] = json!(tong >= 3 && co * 2 > tong);
        for (k, vt) in [("van_tay_imap", vt_imap), ("van_tay_smtp", vt_smtp)] {
            if let Some(vt) = vt {
                g[k] = json!(vt.hex());
            }
        }
        // Mốc thư lúc cài trả riêng cho nơi gọi ghi xuống sổ đã đọc ngay, để thư tới sau khi cài
        // không bị lượt hỏi đầu tiên bỏ qua; không thêm trường mốc vào `tai_khoan` lưu lại.
        Ok((g, (validity, uid_toi.saturating_sub(1))))
    }
}

impl Email {
    /// Sổ hỏng hoặc không đọc được là lỗi, không phải sổ rỗng: coi là rỗng rồi ghi đè sẽ mất mốc và bỏ qua thư chưa xử lý.
    fn so_da_doc(&self) -> Result<Map<String, Value>, LoiThu> {
        let tho = match std::fs::read(&self.tep) {
            Ok(b) => b,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Map::new()),
            Err(_) => return Err(LoiThu::Mang("không đọc được dấu thư đã đọc xuống đĩa nên chưa nhận lệnh".into())),
        };
        serde_json::from_slice::<Value>(&tho)
            .ok()
            .and_then(|v| v.as_object().cloned())
            .ok_or_else(|| LoiThu::Mang("dấu thư đã đọc bị hỏng nên chưa nhận lệnh; kiểm tra tệp da_doc.json".into()))
    }

    /// Ghi thư cuối đã xử lý TRƯỚC khi giao lệnh: máy chủ sập giữa chừng thì mất một lệnh còn hơn chạy lệnh hai lần.
    fn ghi_da_doc(&self, hop: &Hop, validity: u32, uid: u32) -> Result<(), LoiThu> {
        let mut so = self.so_da_doc()?;
        so.insert(hop.id.clone(), json!({"validity": validity, "uid": uid}));
        let ghi = || {
            tao_thu_muc_rieng(self.tep.parent().unwrap_or(&self.tep))?;
            ghi_nguyen_tu_quyen(&self.tep, Value::Object(so).to_string().as_bytes(), 0o600)
        };
        ghi().map_err(|_| LoiThu::Mang("không ghi được dấu thư đã đọc xuống đĩa nên chưa nhận lệnh".into()))
    }

    /// Lệnh thu được kèm lỗi phát sinh giữa lượt (nếu có): thư đã ghi dấu xuống đĩa thì lệnh của nó phải được giao,
    /// dù thư sau hỏng mạng — không thì lần hỏi sau bỏ qua thư đó và lệnh mất vĩnh viễn.
    async fn hoi(&self, hop: &Hop) -> (Vec<Value>, Option<LoiThu>) {
        let so = match self.so_da_doc() {
            Ok(so) => so,
            Err(e) => return (Vec::new(), Some(e)),
        };
        let mo = async {
            let (mut i, _) = hop.mo_imap(false, self.cho_phep_loopback).await?;
            let h = i.mo_hop_thu(hop.danh_dau).await?;
            Ok::<_, LoiThu>((i, h))
        };
        let (mut i, h) = match mo.await {
            Ok(v) => v,
            Err(e) => return (Vec::new(), Some(e)),
        };
        let cu = &so.get(&hop.id).cloned().unwrap_or_default();
        let so_cu = |k: &str| cu[k].as_u64().and_then(|n| u32::try_from(n).ok());
        // Lần đầu, hoặc hộp thư bị dựng lại: bắt đầu từ thư kế tiếp, không đụng tới thư cũ.
        let cuoi = match (so_cu("validity"), so_cu("uid")) {
            (Some(v), Some(u)) if v == h.validity => u,
            _ => {
                let loi = self.ghi_da_doc(hop, h.validity, h.uid_toi.saturating_sub(1)).err();
                i.dong().await;
                return (Vec::new(), loi);
            }
        };
        let mut ra = Vec::new();
        // `n:*` luôn trả ít nhất thư cuối cùng, kể cả khi nó cũ hơn n.
        let moi = match i.tim(&format!("UID {}:* UNSEEN", cuoi.saturating_add(1))).await {
            Ok(moi) => moi,
            Err(e) => return (ra, Some(e)),
        };
        let mut loi = None;
        for uid in moi.into_iter().filter(|u| *u > cuoi).take(THU_MOI_LUOT) {
            let tho = match i.doc_thu(uid, THU_TOI_DA).await {
                Ok(tho) => tho,
                Err(e) => {
                    loi = Some(e);
                    break;
                }
            };
            if let Err(e) = self.ghi_da_doc(hop, h.validity, uid) {
                loi = Some(e);
                break;
            }
            match tho.as_deref().map_or(Err("qua_lon"), |t| doc_lenh(hop, t)) {
                Ok((tu, ten, lenh)) => {
                    ra.push(json!({"id_tin": format!("email:{}:{}:{uid}", hop.id, h.validity), "nguoi_gui": tu, "noi_gui": hop.id,
                        "la_nhom": false, "ten_tu_khai": ten, "van_ban": lenh}));
                    // Đánh dấu đã đọc hỏng không được làm mất lệnh đã ghi dấu ở trên, nhưng phải có log để biết thư còn chưa đọc.
                    if hop.danh_dau
                        && let Err(e) = i.danh_dau_da_doc(uid).await
                    {
                        tracing::warn!(hop = %hop.id, uid, loi = %e.cau(), "email: không đánh dấu được thư đã đọc");
                    }
                }
                Err(ly_do) => *khoa(&hop.tt).bo.entry(ly_do).or_default() += 1,
            }
        }
        if loi.is_none() {
            i.dong().await;
        }
        (ra, loi)
    }

    async fn gui(&self, kenh: &str, nd: &Value) -> Result<(), String> {
        let hop = self.ds.iter().find(|h| h.id == kenh && h.bat).ok_or("Không có hộp thư này.")?;
        let chu = |k: &str| nd.get(k).and_then(Value::as_str).unwrap_or("");
        let kieu = super::kieu_chu::doc(chu("van_ban"));
        let than = kieu.chu.as_str();
        let tep = nd.get("_tep").and_then(Value::as_array).map_or(&[][..], Vec::as_slice);
        if than.trim().is_empty() && tep.is_empty() {
            return Err("Chưa có nội dung thư.".into());
        }
        let toi = match chu("nguoi_nhan").trim() {
            "" => hop.user.clone(),
            s => dia_chi(s).ok_or("Địa chỉ người nhận không hợp lệ.")?,
        };
        if toi != hop.user && !self.nguoi_nhan.is_empty() && !khop(&self.nguoi_nhan, &toi) {
            return Err("Người nhận không nằm trong danh sách được phép.".into());
        }
        // Bỏ ký tự xuống dòng nên tiêu đề không chèn thêm được đầu thư khác.
        let tieu_de = [chu("tieu_de"), than.lines().find(|d| !d.trim().is_empty()).unwrap_or(""), "Tệp gửi kèm"];
        let tieu_de = tieu_de.iter().map(|t| sach(t, 200)).find(|t| !t.is_empty()).unwrap_or_default();
        let mien = hop.user.rsplit('@').next().unwrap_or("localhost");
        let mut thu = MessageBuilder::new()
            .from(hop.user.as_str())
            .to(toi.as_str())
            .subject(tieu_de)
            .message_id(format!("{}@{mien}", crate::kho_web::sinh_token()))
            .header("Auto-Submitted", Raw::new("auto-generated"))
            .text_body(than);
        let mut tong = 0;
        for t in tep {
            let du_lieu = STANDARD.decode(t["du_lieu"].as_str().unwrap_or("")).map_err(|_| "Tệp gửi kèm bị hỏng.")?;
            tong += du_lieu.len();
            if tong > TEP_GUI_TOI_DA {
                return Err("Tệp gửi kèm quá 20 MB.".into());
            }
            let kieu = t["kieu"].as_str().filter(|k| k.contains('/') && k.bytes().all(|b| b.is_ascii_alphanumeric() || b"/.+-".contains(&b)));
            let ten: String = sach(t["ten"].as_str().unwrap_or(""), 120).replace(['"', '\\', '/'], "_");
            thu = thu.attachment(kieu.unwrap_or("application/octet-stream").to_string(), if ten.is_empty() { "tep".into() } else { ten }, du_lieu);
        }
        let tho = thu.write_to_vec().map_err(|_| "Không dựng được thư.")?;
        let gui = async { hop.mo_smtp(false, self.cho_phep_loopback).await?.0.gui(&hop.user, &toi, &tho).await };
        gui.await.map_err(|e| e.cau().to_string())
    }
}

impl ModuleRust for Email {
    fn kiem(&self) -> BoxFuture<'_, Result<Map<String, Value>, String>> {
        Box::pin(async move {
            let kiem = self.ds.iter().map(|h| async move {
                if h.bat { h.kiem(self.cho_phep_loopback).await.map(|(g, moc)| (g, Some(moc))) } else { Ok((h.goc.clone(), None)) }
            });
            let ds: Vec<(Value, Option<(u32, u32)>)> = futures_util::future::join_all(kiem).await.into_iter().collect::<Result<_, _>>()?;
            // Lưu thành công mới khởi tạo mốc cho hộp chưa có trong sổ; hộp đã có mốc (đang xử lý dở)
            // thì giữ nguyên khi lưu lại, không bỏ qua thư chưa xử lý.
            let so = self.so_da_doc().map_err(|e| e.cau().to_string())?;
            for (h, (_, moc)) in self.ds.iter().zip(&ds) {
                if h.bat && !so.contains_key(&h.id) {
                    if let Some((validity, uid)) = moc {
                        self.ghi_da_doc(h, *validity, *uid).map_err(|e| e.cau().to_string())?;
                    }
                }
            }
            // Cấu hình mới đã qua kiểm tra: ghi nhịp mới vào lịch dùng chung và đặt lại mốc hỏi
            // thành hỏi ngay, xoá trạng thái lỗi/tạm dừng của bản cũ. Vòng lập lịch còn cầm bản cũ
            // cũng đọc lịch này nên thấy cấu hình mới ở lượt thức dậy kế, không chờ hết nhịp cũ;
            // lần lưu kế tiếp cũng ghi đè lịch như vậy, không bị gộp mất.
            for h in self.ds.iter().filter(|h| h.bat) {
                let mut t = khoa(&h.tt);
                t.toi = None;
                t.moi = Some(h.moi);
                (t.loi, t.so_loi, t.sai_mat_khau) = (None, 0, 0);
            }
            let ds: Vec<Value> = ds.into_iter().map(|(g, _)| g).collect();
            Ok(Map::from_iter([("tai_khoan".to_string(), json!(Value::Array(ds).to_string()))]))
        })
    }

    /// Không gọi mạng: vòng hỏi thư đã biết hộp nào hỏng.
    fn suc_khoe(&self) -> BoxFuture<'_, Value> {
        Box::pin(async move {
            let mut loi = Vec::new();
            let hop: Vec<Value> = self
                .ds
                .iter()
                .map(|h| {
                    let t = khoa(&h.tt);
                    loi.extend(t.loi.as_ref().map(|e| format!("Hộp thư «{}»: {e}.", h.ten)));
                    let nhan = h.bat && !h.nguoi_gui.is_empty();
                    let mut v = json!({"id": h.id, "bat": h.bat, "nhan_lenh": nhan, "bo_qua": t.bo});
                    if nhan && !h.dong_dau && !h.nhan_khong_xac_thuc {
                        v["ghi_chu"] = json!("Máy chủ thư chưa cho thấy nó kiểm người gửi, nên mọi thư đến đều bị bỏ qua. Hộp mới thì chờ có vài thư rồi bấm Lưu lại.");
                    }
                    v
                })
                .collect();
            let mut ra = json!({"ok": loi.is_empty(), "hop_thu": hop});
            if !loi.is_empty() {
                ra["loi"] = json!(loi.join(" "));
            }
            ra
        })
    }

    fn kenh_ra(self: Arc<Self>) -> Option<Arc<dyn KenhRaProvider>> {
        Some(self)
    }

    fn hoi_vong(&self) -> Option<BoxFuture<'_, (Vec<Value>, Duration)>> {
        // Hộp không cho phép ai gửi lệnh thì chỉ dùng để gửi, khỏi hỏi.
        if !self.ds.iter().any(|h| h.bat && !h.nguoi_gui.is_empty()) {
            return None;
        }
        Some(Box::pin(async move {
            let (mut tin, mut nghi) = (Vec::new(), Duration::from_secs(3600));
            for h in self.ds.iter().filter(|h| h.bat && !h.nguoi_gui.is_empty()) {
                // Nhịp và mốc lấy từ lịch dùng chung: bản cấu hình mới nhất đã ghi vào đó lúc `kiem`.
                let (den_han, moi) = {
                    let t = khoa(&h.tt);
                    (t.toi.is_none_or(|t| t <= Instant::now()), t.moi.unwrap_or(h.moi))
                };
                if den_han {
                    let (ds, loi) = self.hoi(h).await;
                    tin.extend(ds);
                    let mut t = khoa(&h.tt);
                    let mut cho = moi;
                    match loi {
                        None => {
                            (t.loi, t.so_loi, t.sai_mat_khau) = (None, 0, 0);
                        }
                        Some(e) => {
                            tracing::warn!(hop = %h.id, loi = %e.cau(), "email: hỏi thư hỏng");
                            t.so_loi += 1;
                            t.sai_mat_khau = if matches!(e, LoiThu::DangNhap(_)) { t.sai_mat_khau + 1 } else { 0 };
                            cho = (moi * 2_u32.pow(t.so_loi.min(4))).min(Duration::from_secs(300)).max(moi);
                            let mut cau = e.cau().to_string();
                            if t.sai_mat_khau >= SAI_MAT_KHAU_TOI_DA {
                                // Thử tiếp chỉ khiến nhà cung cấp khoá tài khoản. Lưu lại cấu hình là chạy lại.
                                cho = Duration::from_secs(86_400);
                                cau += "; đã tạm dừng, sửa mật khẩu rồi bấm Lưu";
                            }
                            t.loi = Some(cau);
                        }
                    }
                    t.toi = Some(Instant::now() + cho);
                }
                if let Some(t) = khoa(&h.tt).toi {
                    nghi = nghi.min(t.saturating_duration_since(Instant::now()));
                }
            }
            // Vòng lập lịch bên ngoài ngủ theo thời gian trả về này và có thể còn cầm bản module cũ
            // sau khi lưu cấu hình, nên không ngủ quá 2 giây: thức dậy là đọc lại lịch dùng chung,
            // thấy mốc hỏi ngay và nhịp mới mà bản mới đã ghi lúc `kiem`. Hỏi IMAP thật vẫn theo
            // `toi` của từng hộp, nên thức dậy sớm không hỏi dồn máy chủ thư.
            (tin, nghi.max(Duration::from_millis(200)).min(Duration::from_secs(2)))
        }))
    }
}

impl KenhRaProvider for Email {
    fn id(&self) -> &str {
        &self.id
    }

    fn kenh_ra(&self) -> Result<Vec<KenhDich>, String> {
        Ok(self.ds.iter().filter(|h| h.bat).map(|h| KenhDich { kenh_id: h.id.clone(), ten: Some(h.ten.clone()) }).collect())
    }

    fn gui_tin(&self, dich: KenhDich, noi_dung: Value) -> BoxFuture<'_, Result<Value, String>> {
        Box::pin(async move {
            Ok(self.gui(&dich.kenh_id, &noi_dung).await.map_or_else(
                |e| {
                    tracing::warn!(hop = %dich.kenh_id, loi = %e, "email: gửi thư hỏng");
                    json!({"ok": false, "loi": e})
                },
                |()| json!({"ok": true}),
            ))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hop() -> Hop {
        let h = json!({"user": "nha@vi-du.vn", "imap_host": "imap.vi-du.vn", "allowed_senders": ["sep@cong-ty.vn"], "dong_dau": true});
        dung_hop(h, "x".into(), false, SAN_POLL_GIAY).expect("hộp")
    }

    fn thu(dau: &str, than: &str) -> Vec<u8> {
        format!("{}\r\nSubject: =?utf-8?B?VGnDqnUgxJHhu4E=?=\r\n\r\n{than}", dau.replace('\n', "\r\n")).into_bytes()
    }

    const THAT: &str = "Authentication-Results: mx.vi-du.vn;\n dkim=pass (2048-bit) header.i=@cong-ty.vn; spf=pass smtp.mailfrom=sep@cong-ty.vn; dmarc=pass (p=REJECT) header.from=cong-ty.vn";

    #[test]
    fn chi_nhan_thu_da_xac_thuc_dung_nguoi() {
        let doc = |dau: &str| doc_lenh(&hop(), &thu(dau, "\n> trích\n  Tích-hợp danh-sách \nchữ ký"));
        let (tu, ten, lenh) = doc(&format!("{THAT}\nFrom: \"Sếp\" <Sep@Cong-Ty.vn>")).expect("thư thật");
        assert_eq!((tu.as_str(), ten.as_str(), lenh.as_str()), ("sep@cong-ty.vn", "Sếp", "Tích-hợp danh-sách"));
        for (dau, mong) in [
            ("From: sep@cong-ty.vn".to_string(), "chua_xac_thuc"),
            ("Authentication-Results: mx.vi-du.vn; dkim=pass header.d=ke-gian.com; spf=pass smtp.mailfrom=a@ke-gian.com\nFrom: sep@cong-ty.vn".into(), "chua_xac_thuc"),
            // Kẻ gian mang sẵn dấu «đạt» trong thư; dấu thật của máy chủ nằm trên nói là hỏng.
            (format!("Authentication-Results: mx.vi-du.vn; dmarc=fail header.from=cong-ty.vn; dkim=pass header.d=cong-ty.vn\n{THAT}\nFrom: sep@cong-ty.vn"), "chua_xac_thuc"),
            (format!("Authentication-Results: mx.vi-du.vn; spf=none (dkim=pass header.d=cong-ty.vn; )\n{THAT}\nFrom: sep@cong-ty.vn"), "chua_xac_thuc"),
            (format!("{THAT}\nFrom: sep@cong-ty.vn\nFrom: ke@gian.com"), "gia_nguoi_gui"),
            (format!("{THAT}\nFrom: sep@cong-ty.vn, ke@gian.com"), "gia_nguoi_gui"),
            (format!("{THAT}\nFrom: \"sep@cong-ty.vn\" <ke@gian.com>"), "nguoi_la"),
            (format!("{THAT}\nFrom: sep@cong-ty.vn.gian.com"), "nguoi_la"),
            (format!("{THAT}\nAuto-Submitted: auto-replied\nFrom: sep@cong-ty.vn"), "thu_tu_dong"),
        ] {
            assert_eq!(doc(&dau).err(), Some(mong), "{dau}");
        }
        // Tên miền con đã xác thực không đứng thay tên miền cha, trừ khi DMARC đạt với đúng header.from.
        assert!(!da_xac_thuc("spf=pass smtp.mailfrom=thu.cong-ty.vn; dkim=none", "cong-ty.vn"));
        assert!(!da_xac_thuc("dkim=pass header.d=thu.cong-ty.vn", "cong-ty.vn"));
        assert!(!da_xac_thuc("dkim=pass header.d=cong-ty.vn", "thu.cong-ty.vn"));
        assert!(da_xac_thuc("spf=pass smtp.mailfrom=thu.cong-ty.vn; dmarc=pass header.from=cong-ty.vn", "cong-ty.vn"));
        assert!(!da_xac_thuc("dmarc=pass header.from=thu.cong-ty.vn", "cong-ty.vn"));
        assert!(!da_xac_thuc("dkim=pass header.d=xcong-ty.vn", "cong-ty.vn"));
        assert!(!da_xac_thuc("dkim=pass header.d=vn", "cong-ty.vn"));
        assert!(!da_xac_thuc(r#"spf=pass smtp.mailfrom="a; dkim=pass header.d=cong-ty.vn; "@gian.com"#, "cong-ty.vn"));
        assert!(!da_xac_thuc(r"spf=pass (x\) ; dkim=pass header.d=cong-ty.vn ;) smtp.mailfrom=gian.com", "cong-ty.vn"));
        let mut h = hop();
        h.dong_dau = false;
        assert_eq!(doc_lenh(&h, &thu(&format!("{THAT}\nFrom: sep@cong-ty.vn"), "a")).err(), Some("chua_xac_thuc"));
    }

    #[test]
    fn dia_chi_va_cau_hinh() {
        assert_eq!(dia_chi(" A.b+c@Vi-Du.VN ").as_deref(), Some("a.b+c@vi-du.vn"));
        for sai in ["", "a", "a@", "@b.vn", "a b@c.vn", "a@b.vn>\r\nRCPT", "a@b@c", "a@b..vn", "<a@b.vn"] {
            assert_eq!(dia_chi(sai), None, "{sai}");
        }
        assert_eq!(ds_mat_khau(Some(&json!(["abcd efgh", "a,b\nabcd efgh", " "]))), ["abcd efgh", "a,b", "abcd efgh"]);
        let dung = |v: Value| dung_hop(v, "x".into(), false, SAN_POLL_GIAY);
        assert_eq!(hop().smtp, ("smtp.vi-du.vn".into(), 465));
        assert!(dung(json!({"user": "a@b.vn", "imap_host": "i.b.vn", "imap_port": 143})).is_err());
        assert!(dung(json!({"user": "a@b.vn", "imap_host": "i.b.vn", "smtp_port": 25})).is_err());
        assert!(dung(json!({"user": "a@b.vn", "imap_host": "i.b.vn/x"})).is_err());
        assert!(!khop(&["@b.vn".into()], "a@xb.vn") && khop(&["@b.vn".into()], "a@b.vn") && !khop(&[], "a@b.vn"));
    }

    #[test]
    fn so_da_doc_hong_khong_bi_coi_la_rong_va_khong_bi_ghi_de() {
        let tep = std::env::temp_dir().join(format!("w2a-email-da-doc-{}", std::process::id()));
        let _ = std::fs::remove_file(&tep);
        let em = Email { id: "email".into(), ds: Vec::new(), nguoi_nhan: Vec::new(), cho_phep_loopback: false, tep: tep.clone() };
        assert!(em.so_da_doc().expect("chưa có tệp thì sổ rỗng").is_empty());
        std::fs::write(&tep, b"{hong").expect("ghi sổ hỏng");
        assert!(em.so_da_doc().is_err(), "sổ hỏng không được coi là sổ rỗng");
        assert!(em.ghi_da_doc(&hop(), 7, 3).is_err(), "không được ghi đè sổ hỏng");
        assert_eq!(std::fs::read(&tep).expect("đọc lại"), b"{hong");
        let _ = std::fs::remove_file(&tep);
    }
}
