//! mikrotik-routeros — máy trong mạng, cổng, tài nguyên, WireGuard và Kid Control đọc từ router MikroTik (bản Rust của
//! `modules/mikrotik-routeros`), kèm chẩn đoán cài đặt làm điện thoại rớt mạng ([`chan_doan`]).
//!
//! Mặc định CHỈ ĐỌC: xem [`super::routeros`]. Nhập thêm tài khoản điều khiển thì mới có duyệt máy lạ, chặn, giới hạn tốc độ
//! ([`dieu_khien`]); tài khoản đọc không bao giờ dùng để ghi và ngược lại.
//!
//! Bảo mật: chỉ nối địa chỉ IP trong mạng nhà (không phân giải tên miền); chứng chỉ được ghi nhớ ở lượt CÀI đầu tiên do quản
//! trị làm, từ đó vân tay phải khớp trước khi mật khẩu đi ra. Lượt đọc nền không bao giờ tự tin chứng chỉ mới.
//!
//! Khác bản Python, có chủ ý:
//! - một máy có trạng thái «đang nối / mất kết nối» và lần cuối thấy; tên ưu tiên ghi chú quản trị đặt trên router;
//! - nhiệt độ đọc ở `/system/health` (RouterOS 7 không còn để trong `/system/resource`);
//! - bỏ địa chỉ MAC của chính router khỏi danh sách máy; bảng hơn 500 dòng vẫn đọc được;
//! - bộ đếm giảm thì coi là router vừa đặt lại, không đoán tràn số;
//! - nối không mã hoá mà không nêu cổng thì dùng 8728; sổ máy vắng chỉ ghi đĩa khi có máy mới hoặc sau mỗi giờ.

mod chan_doan;
mod dieu_khien;
mod duong_ra;
mod nhom;

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::future::Future;
use std::net::{IpAddr, SocketAddr};
use std::sync::atomic::Ordering;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use serde_json::{Map, Value, json};
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::net::TcpStream;
use tokio::time::{timeout, timeout_at};

use self::dieu_khien::{Cong, TaiKhoan, Viec};
use self::duong_ra::EpDns;
use self::nhom::{CaiDat, NHOM, Nhom};
use super::cong_nha::CongNha;
use super::kho_tep::KhoTep;
use super::routeros::{Hang, Lenh, LoiRos, Phien};
use super::tls_ghim::{self, LoiNoi, VanTay};
use super::{BoiCanh, BoxFuture, DeNghiTin, ModuleRust, dia_chi_ip_nha, sach};
use crate::kho::ghi_nguyen_tu_quyen;
use crate::kho_web::bam_sha256;
use crate::quan_tri::thiet_bi::NguonThucThe;
use crate::thoi_gian::{ghi_iso_utc_secs, unix_now_secs};

const HET_GIO_NOI: Duration = Duration::from_secs(6);
const HET_GIO_LUOT: Duration = Duration::from_secs(25);
/// Lõi chờ mỗi nguồn thiết bị 5 giây; quá mức này thì trả số đang có, lượt đọc vẫn chạy nốt ở nền.
const CHO_LUOT_DOC: Duration = Duration::from_secs(4);
const NGHI_KHI_LOI: Duration = Duration::from_secs(10);
const TRAN_CONG: usize = 64;
const TRAN_PEER: usize = 64;
const TRAN_MAY: usize = 2000;
const TRAN_SO: usize = 5000;
const NGAY: i64 = 86_400;
/// WireGuard bắt tay lại mỗi 120 giây khi có dữ liệu; quá 180 giây là đường hầm không còn dùng được.
const WG_CON_NOI: u64 = 180;

const NHOM_NHANH: [Lenh; 4] = [Lenh::Cong, Lenh::Tuyen, Lenh::WireGuard, Lenh::KidControl];
const NHOM_CHAM: [Lenh; 14] = [
    Lenh::TaiNguyen, Lenh::SucKhoe, Lenh::GiaoDienWg, Lenh::DanhDau, Lenh::Lease, Lenh::Host, Lenh::MayChuDhcp, Lenh::MangDhcp, Lenh::Cau,
    Lenh::HangDoi, Lenh::Ipv6, Lenh::Luat, Lenh::Nat, Lenh::DnsRouter,
];
/// Số danh sách chặn được đọc, và số mục mỗi danh sách được giữ.
const TRAN_DANH_SACH: usize = 12;
const TRAN_MUC: usize = 2000;
const CHO_CANH: Duration = Duration::from_secs(45);
const NHIP_CANH: Duration = Duration::from_secs(60);
const TRAN_CHO_BAO: usize = 5;

trait Kenh: AsyncRead + AsyncWrite + Unpin + Send {}
impl<T: AsyncRead + AsyncWrite + Unpin + Send> Kenh for T {}
type PhienRouter = Phien<Box<dyn Kenh>>;

#[derive(Clone, Copy, PartialEq, Eq)]
enum MaHoa {
    /// Bắt buộc khớp vân tay; `None` là chưa cài xong lượt đầu.
    Ghim(Option<VanTay>),
    /// Quản trị tắt kiểm chứng chỉ.
    KhongKiem,
    ChuTron,
}

#[derive(Default)]
struct Nguon {
    /// Lần đọc được gần nhất và dữ liệu của nó.
    luc: Option<i64>,
    hang: Vec<Hang>,
    khong_co: bool,
    loi: Option<String>,
}

#[derive(Clone, Copy)]
struct MauCong {
    rx: u64,
    tx: u64,
    luc: Instant,
}

#[derive(Default)]
struct DuLieu {
    nguon: BTreeMap<Lenh, Nguon>,
    han_nhanh: Option<Instant>,
    han_cham: Option<Instant>,
    mau: HashMap<String, MauCong>,
    /// Mbit/s (nhận, gửi) của từng cổng.
    toc_do: HashMap<String, (f64, f64)>,
    /// Mục của những danh sách đang bị luật nào đó chặn đường ra.
    danh_sach: BTreeMap<String, Vec<Hang>>,
    dang_noi: BTreeSet<String>,
    thay_cuoi: BTreeMap<String, i64>,
    ghi_so: Option<Instant>,
    /// Số byte (nhận, gửi) của từng đường VPN ở lượt đọc trước, và những đường đang gửi mà không nhận về.
    mau_vpn: HashMap<String, (u64, u64)>,
    vpn_chet: BTreeSet<String>,
}

struct Ruot {
    dia_chi: SocketAddr,
    tai_khoan: String,
    mat_khau: String,
    ma_hoa: MaHoa,
    nhanh: Duration,
    cham: Duration,
    giu_giay: i64,
    kid_control: bool,
    tep_so: PathBuf,
    du_lieu: Mutex<DuLieu>,
    /// Lấy khóa trước khi sinh tác vụ; tác vụ giữ khóa tới khi đọc xong.
    luot: Arc<tokio::sync::Mutex<()>>,
    /// Vân tay lạ vừa thấy lúc kiểm.
    la: Mutex<Option<VanTay>>,
    dieu_khien: Option<TaiKhoan>,
    cai_dat: KhoTep<CaiDat>,
    /// Phiên đọc giữ lại cho lượt sau: mỗi lần đăng nhập là hai dòng nhật ký trên router, đọc đều đặn sẽ đẩy trôi nhật ký thật.
    phien: Mutex<Option<PhienRouter>>,
    /// Mỗi lúc chỉ một việc ghi lên router.
    luot_ghi: tokio::sync::Mutex<()>,
}

struct MikroTik {
    id: String,
    tien_to: String,
    nha: Option<CongNha>,
    r: Arc<Ruot>,
}

pub(super) fn dung(bc: &BoiCanh<'_>) -> Result<Arc<dyn ModuleRust>, String> {
    for (truong, ten) in [("dia_chi", "địa chỉ router"), ("tai_khoan", "tài khoản"), ("mat_khau", "mật khẩu")] {
        if bc.chu(truong).is_empty() {
            return Err(format!("Chưa nhập {ten} ({truong})."));
        }
    }
    let ghim = match bc.chu("van_tay_tls") {
        "" => None,
        s => Some(VanTay::doc(s).ok_or("Mã nhận dạng chứng chỉ phải là 64 ký tự hex (SHA-256).")?),
    };
    let ma_hoa = if bc.dung("cho_phep_khong_ma_hoa", false)? {
        MaHoa::ChuTron
    } else if ghim.is_some() || bc.dung("kiem_chung_chi_tls", true)? {
        MaHoa::Ghim(ghim)
    } else {
        MaHoa::KhongKiem
    };
    // Không cắt khoảng trắng: có thể là một phần của mật khẩu.
    let mat_khau = |k: &str| bc.cau_hinh.get(k).and_then(Value::as_str).unwrap_or("").to_string();
    let dieu_khien = match (bc.chu("tai_khoan_dieu_khien"), mat_khau("mat_khau_dieu_khien")) {
        ("", _) => None,
        (_, m) if m.is_empty() => return Err("Đã nhập tài khoản điều khiển thì phải nhập mật khẩu của nó.".into()),
        (ten, mat_khau) => {
            let may_chu = match bc.chu("dia_chi_web2api") {
                "" => None,
                s => match dia_chi_ip_nha(s, 3031, bc.cho_phep_loopback)? {
                    SocketAddr::V4(a) => Some((*a.ip(), a.port())),
                    SocketAddr::V6(_) => return Err("Địa chỉ web2api nhìn từ router phải là IPv4.".into()),
                },
            };
            Some(TaiKhoan { ten: ten.into(), mat_khau, may_chu })
        }
    };
    let cong = if ma_hoa == MaHoa::ChuTron { 8728 } else { 8729 };
    let nhanh = bc.so("chu_ky_nhanh_giay", 15, 10..=3600)?;
    let tep_so = bc.thu_muc.join("thay_lan_cuoi.json");
    let thay_cuoi = doc_so(&tep_so);
    Ok(Arc::new(MikroTik {
        id: bc.id.into(),
        tien_to: bc.tien_to.into(),
        nha: bc.nha.clone(),
        r: Arc::new(Ruot {
            dia_chi: dia_chi_ip_nha(bc.chu("dia_chi"), cong, bc.cho_phep_loopback)?,
            tai_khoan: bc.chu("tai_khoan").into(),
            mat_khau: mat_khau("mat_khau"),
            ma_hoa,
            nhanh: Duration::from_secs(nhanh),
            cham: Duration::from_secs(bc.so("chu_ky_cham_giay", 120, 30..=3600)?.max(nhanh)),
            giu_giay: i64::try_from(bc.so("ngay_giu_may_vang", 14, 1..=365)?).unwrap_or(14) * NGAY,
            kid_control: bc.dung("bat_kid_control", true)?,
            tep_so,
            du_lieu: Mutex::new(DuLieu { thay_cuoi, ..DuLieu::default() }),
            luot: Arc::default(),
            la: Mutex::default(),
            dieu_khien,
            cai_dat: KhoTep::moi(bc.thu_muc.join("cai_dat.json")),
            phien: Mutex::default(),
            luot_ghi: tokio::sync::Mutex::default(),
        }),
    }))
}

/// Sổ hỏng hay chưa có thì bắt đầu rỗng: chỉ mất mốc «vắng từ bao giờ», không mất dữ liệu nào khác. Bản Python ghi số thực.
fn doc_so(p: &std::path::Path) -> BTreeMap<String, i64> {
    let v: Value = std::fs::read(p).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or(Value::Null);
    v.as_object().into_iter().flatten().filter_map(|(k, t)| Some((mac_chuan(k)?, t.as_f64()? as i64))).take(TRAN_SO).collect()
}

pub(super) fn mac_chuan(s: &str) -> Option<String> {
    let m = s.trim().to_ascii_lowercase();
    let dung = m.len() == 17
        && m.bytes().enumerate().all(|(i, b)| if i % 3 == 2 { b == b':' } else { b.is_ascii_hexdigit() })
        && m != "00:00:00:00:00:00"
        && m != "ff:ff:ff:ff:ff:ff";
    dung.then_some(m)
}

/// Thời lượng của RouterOS: `1w2d3h4m5s`, `350ms`, `1d02:03:04`, `02:03:04`. `never` hay khuôn lạ thì `None`.
fn giay(s: &str) -> Option<u64> {
    let s = s.trim();
    let (mut tong, mut so, mut con) = (0_u64, String::new(), s);
    if let Some((truoc, _)) = s.split_once(':') {
        // Phần đồng hồ bắt đầu từ sau chữ đơn vị cuối cùng đứng trước dấu hai chấm đầu tiên.
        let dau = truoc.trim_end_matches(|c: char| c.is_ascii_digit()).len();
        let mut dong_ho = 0_u64;
        for p in s[dau..].split('.').next()?.split(':') {
            dong_ho = dong_ho.checked_mul(60)?.checked_add(p.parse().ok()?)?;
        }
        (tong, con) = (dong_ho, s[..dau].trim());
        if con.is_empty() {
            return Some(tong);
        }
    }
    let mut co = false;
    let mut c = con.chars().peekable();
    while let Some(x) = c.next() {
        if x.is_ascii_digit() {
            so.push(x);
            continue;
        }
        let n: u64 = so.parse().ok()?;
        so.clear();
        co = true;
        let don_vi = match x {
            'w' => 7 * 86_400,
            'd' => 86_400,
            'h' => 3600,
            'm' if c.next_if_eq(&'s').is_some() => 0,
            'm' => 60,
            's' => 1,
            _ => return None,
        };
        tong = tong.checked_add(n.checked_mul(don_vi)?)?;
    }
    (co && so.is_empty()).then_some(tong)
}

fn chu<'a>(h: &'a Hang, k: &str) -> &'a str {
    h.get(k).map_or("", String::as_str)
}

fn dung_sai(h: &Hang, k: &str) -> bool {
    matches!(chu(h, k), "true" | "yes")
}

/// Câu ngắn hiện cạnh địa chỉ IP: máy đang bị chờ, chặn hay giới hạn. Máy bình thường thì không có.
fn ghi_chu_may(nhom: Option<String>, quyen: Option<(&str, Option<u64>)>, toc_do: Option<(f64, f64)>) -> Option<String> {
    let chan = match quyen {
        Some(("cho_duyet", _)) => Some("chờ duyệt, chưa ra Internet".to_string()),
        Some(("chan", None)) => Some("đang chặn".into()),
        Some(("chan", Some(g))) => Some(format!("đang chặn, còn {} phút", g.div_ceil(60))),
        Some(("tu_choi_dia_chi", _)) => Some("router từ chối cấp địa chỉ".into()),
        _ => None,
    };
    let ds: Vec<String> = nhom.into_iter().chain(chan).chain(toc_do.and_then(cau_toc_do)).collect();
    (!ds.is_empty()).then(|| ds.join(" · "))
}

/// (tải lên, tải xuống) Mbit/s thành câu; không giới hạn chiều nào thì không có câu.
fn cau_toc_do((len, xuong): (f64, f64)) -> Option<String> {
    let mot = |ten: &str, v: f64| if v > 0.0 { format!("{ten} {} Mbit/s", v.to_string().replace('.', ",")) } else { format!("{ten} không giới hạn") };
    (len > 0.0 || xuong > 0.0).then(|| format!("{}, {}", mot("tải xuống", xuong), mot("tải lên", len)))
}

/// «Dùng nhờ, còn 5 giờ».
fn cau_nhom(h: &Hang, nay: i64) -> Option<String> {
    let n = Nhom::cua(h)?;
    let con = nhom::het_han_luc(h).map(|t| match (t - nay).max(0) {
        g if g < 3600 => format!(", còn {} phút", (g + 59) / 60),
        g => format!(", còn {} giờ", (g + 1800) / 3600),
    });
    Some(format!("{}{}", n.ten, con.unwrap_or_default()))
}

/// Tên hiện cho người dùng: ghi chú quản trị đặt trên router, rồi tới tên máy tự khai, cuối cùng là MAC.
fn ten_lease(h: &Hang) -> String {
    [sach(chu(h, "comment"), 40), super::ten_may_tu_khai(chu(h, "host-name"), 40), sach(chu(h, "mac-address"), 40)]
        .into_iter()
        .find(|s| !s.is_empty())
        .unwrap_or_else(|| "máy chưa có tên".into())
}

/// `512k/20M` hoặc số bit mỗi giây → (tải lên, tải xuống) Mbit/s; 0 là không giới hạn.
fn doc_toc_do(s: &str) -> Option<(f64, f64)> {
    let mot = |p: &str| {
        let p = p.trim();
        let (so, he) = match p.char_indices().last()? {
            (i, 'k') => (&p[..i], 1e3),
            (i, 'M') => (&p[..i], 1e6),
            (i, 'G') => (&p[..i], 1e9),
            _ => (p, 1.0),
        };
        so.parse::<u32>().ok().map(|n| lam_tron(f64::from(n) * he / 1e6, 3))
    };
    let dau = s.split_whitespace().next()?;
    match dau.split_once('/') {
        Some((len, xuong)) => Some((mot(len)?, mot(xuong)?)),
        None => mot(dau).map(|v| (v, v)),
    }
}

fn lam_tron(v: f64, so_le: i32) -> f64 {
    let m = 10_f64.powi(so_le);
    (v * m).round() / m
}

impl Ruot {
    /// Tệp hỏng thì về mặc định: không tự xoá máy nào, không tự đổi đường VPN.
    fn cai_dat(&self) -> CaiDat {
        self.cai_dat.doc().unwrap_or_default()
    }

    fn khoa(&self) -> MutexGuard<'_, DuLieu> {
        self.du_lieu.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Nối, kiểm chứng chỉ rồi mới đăng nhập. `cai` là lượt cài do quản trị làm: chỉ lúc đó mới được tin chứng chỉ chưa ghim.
    async fn mo(&self, cai: bool) -> Result<(PhienRouter, Option<VanTay>), String> {
        self.mo_voi(cai, &self.tai_khoan, &self.mat_khau).await
    }

    async fn mo_voi(&self, cai: bool, tai_khoan: &str, mat_khau: &str) -> Result<(PhienRouter, Option<VanTay>), String> {
        let noi = async {
            let ghim = match self.ma_hoa {
                MaHoa::ChuTron => {
                    let s = TcpStream::connect(self.dia_chi).await.map_err(|_| LoiNoi::KhongNoiDuoc)?;
                    return Ok((Box::new(s) as Box<dyn Kenh>, None));
                }
                MaHoa::KhongKiem => None,
                MaHoa::Ghim(g) => g,
            };
            tls_ghim::noi(self.dia_chi, ghim).await.map(|(s, vt)| (Box::new(s) as Box<dyn Kenh>, Some(vt)))
        };
        if !cai && self.ma_hoa == MaHoa::Ghim(None) {
            return Err("Chưa ghi nhớ chứng chỉ của router: mở Cài đặt của module rồi bấm Lưu.".into());
        }
        let (kenh, vt) = timeout(HET_GIO_NOI, noi).await.unwrap_or(Err(LoiNoi::KhongNoiDuoc)).map_err(|e| match e {
            LoiNoi::KhongNoiDuoc => format!(
                "Không nối được {}. Trên router, mở IP → Services và bật {}.",
                self.dia_chi,
                if self.ma_hoa == MaHoa::ChuTron { "api" } else { "api-ssl" }
            ),
            LoiNoi::BatTay => "Không bắt tay TLS được. Dịch vụ api-ssl phải được gán chứng chỉ ở IP → Services trên router.".into(),
            LoiNoi::ChungChiDoi(vt) => {
                *self.la.lock().unwrap_or_else(PoisonError::into_inner) = Some(vt);
                "Chứng chỉ của router đã đổi so với bản đã ghi nhớ nên chưa gửi mật khẩu.".to_string()
            }
        })?;
        let mut p = Phien::moi(kenh);
        timeout(HET_GIO_NOI, p.dang_nhap(tai_khoan, mat_khau)).await.unwrap_or(Err(LoiRos::Dut)).map_err(|e| match e {
            LoiRos::TuChoi(_) => "Router từ chối đăng nhập: kiểm lại tài khoản, mật khẩu và quyền «api» của nhóm người dùng.".to_string(),
            LoiRos::QuaCu => "RouterOS quá cũ (trước 6.43), cần nâng cấp.".into(),
            LoiRos::Dut | LoiRos::QuaLon => "Router ngắt kết nối khi đăng nhập.".into(),
        })?;
        Ok((p, vt))
    }

    /// Phiên đọc của lượt trước nếu router còn trả lời trên đó, không thì mở phiên mới.
    async fn phien_doc(&self) -> Result<PhienRouter, String> {
        let cu = self.phien.lock().unwrap_or_else(PoisonError::into_inner).take();
        if let Some(mut p) = cu
            && matches!(timeout(HET_GIO_NOI, p.doc(Lenh::TaiNguyen)).await, Ok(Ok(_)))
        {
            return Ok(p);
        }
        self.mo(false).await.map(|(p, _)| p)
    }

    fn cat_phien(&self, p: PhienRouter) {
        *self.phien.lock().unwrap_or_else(PoisonError::into_inner) = Some(p);
    }

    /// Đọc các nhóm tới hạn trong một phiên. Lỗi giữa chừng thì bỏ phiên, phần đã đọc vẫn giữ.
    async fn doc(&self) {
        let (nhanh, cham) = {
            let (d, nay) = (self.khoa(), Instant::now());
            let toi = |h: Option<Instant>| h.is_none_or(|h| nay >= h);
            (toi(d.han_nhanh), toi(d.han_cham))
        };
        let mut can: Vec<Lenh> = Vec::new();
        if nhanh {
            can.extend(NHOM_NHANH.iter().filter(|l| self.kid_control || **l != Lenh::KidControl));
        }
        if cham {
            can.extend(NHOM_CHAM);
        }
        // Đọc sau cùng: xét VPN còn sống không cần đủ các bảng kia.
        can.sort_by_key(|l| *l == Lenh::WireGuard);
        if can.is_empty() {
            return;
        }
        let han = tokio::time::Instant::now() + HET_GIO_LUOT;
        let hong = match self.phien_doc().await {
            Err(e) => Some(e),
            Ok(mut p) => {
                let (hong, giu) = self.doc_tren(&mut p, &mut can, cham, han).await;
                if giu {
                    self.cat_phien(p);
                }
                hong
            }
        };
        let mut d = self.khoa();
        if let Some(e) = &hong {
            for l in &can {
                d.nguon.entry(*l).or_default().loi = Some(e.clone());
            }
        }
        let nay = Instant::now();
        let sau = |binh_thuong| Some(nay + if hong.is_some() { NGHI_KHI_LOI } else { binh_thuong });
        if nhanh {
            d.han_nhanh = sau(self.nhanh);
        }
        if cham {
            d.han_cham = sau(self.cham);
        }
    }

    /// Đọc các bảng rồi các danh sách chặn trên một phiên đã mở. Trả (lỗi làm đứt lượt, phiên còn dùng tiếp được).
    /// Danh sách chặn chỉ thay bản cũ khi đọc hết; đọc dở thì giữ nguyên bản cũ.
    async fn doc_tren(&self, p: &mut impl PhienDoc, can: &mut Vec<Lenh>, cham: bool, han: tokio::time::Instant) -> (Option<String>, bool) {
        let mut hong = None;
        let mut bang_may = 0;
        while let Some(l) = can.first().copied() {
            let kq = timeout_at(han, p.doc_lenh(l)).await.unwrap_or(Err(LoiRos::Dut));
            let mut d = self.khoa();
            let n = d.nguon.entry(l).or_default();
            match kq {
                Ok(hang) => {
                    *n = Nguon { luc: Some(unix_now_secs()), hang, khong_co: false, loi: None };
                    if l == Lenh::Cong {
                        d.tinh_toc_do(Instant::now());
                    }
                    if l == Lenh::WireGuard {
                        d.xet_vpn();
                    }
                    if matches!(l, Lenh::Lease | Lenh::Host) {
                        bang_may += 1;
                        if bang_may == 2 {
                            let ghi = d.cap_nhat_so(unix_now_secs(), Instant::now());
                            drop(d);
                            if let Some(tho) = ghi {
                                self.luu_so(&tho);
                            }
                        }
                    }
                }
                Err(LoiRos::TuChoi(_)) if l.tuy_chon() => *n = Nguon { khong_co: true, ..Nguon::default() },
                Err(LoiRos::TuChoi(m)) => n.loi = Some(format!("Router từ chối đọc: {m}")),
                Err(LoiRos::QuaLon) => hong = Some("Router trả dữ liệu lớn hơn mức cho phép.".to_string()),
                Err(_) => hong = Some("Mất kết nối với router giữa chừng.".to_string()),
            }
            if hong.is_some() {
                break;
            }
            can.remove(0);
        }
        let mut giu = hong.is_none();
        if cham && giu {
            let ten = chan_doan::danh_sach_bi_chan(self.khoa().hang(Lenh::Luat));
            let mut moi = BTreeMap::new();
            for t in ten.into_iter().take(TRAN_DANH_SACH) {
                // Danh sách không đọc được thì chỉ mất phần chẩn đoán của nó.
                match timeout_at(han, p.doc_danh_sach(&t)).await {
                    Ok(Ok(mut muc)) => {
                        muc.truncate(TRAN_MUC);
                        moi.insert(t, muc);
                    }
                    Ok(Err(LoiRos::TuChoi(_))) => {}
                    // Bỏ dở giữa câu trả lời: phiên này lệch câu, không dùng tiếp được.
                    _ => {
                        giu = false;
                        break;
                    }
                }
            }
            // Đọc dở vì hết giờ/đứt kết nối thì giữ bản cũ, không thay bằng phần đọc được.
            self.khoa().thay_danh_sach(moi, giu);
        }
        (hong, giu)
    }

    fn luu_so(&self, tho: &[u8]) {
        let kq = self.tep_so.parent().map_or(Ok(()), std::fs::create_dir_all);
        if let Err(e) = kq.and_then(|()| ghi_nguyen_tu_quyen(&self.tep_so, tho, 0o600)) {
            tracing::warn!(loi = %e.kind(), "mikrotik: không ghi được sổ máy vắng");
        }
    }

    /// Làm mới nếu tới hạn. Lượt đọc chạy ở tác vụ riêng nên người xem bỏ đi giữa chừng cũng không cắt ngang phiên với router.
    async fn lam_moi(self: &Arc<Self>) {
        let r = self.clone();
        mot_luot_doc(self.luot.clone(), CHO_LUOT_DOC, move || async move {
            // Tính lại cả hai hạn sau khi lượt trước đã nhả khóa.
            r.doc().await;
        })
        .await;
    }

    fn tinh_trang_nguon(&self) -> Value {
        let d = self.khoa();
        let mot = |l: Lenh| {
            let n = d.nguon.get(&l);
            json!({
                "trang_thai": match n {
                    None => "chua_doc",
                    Some(n) if n.loi.is_some() => "loi",
                    Some(n) if n.khong_co => "khong_co",
                    Some(_) => "ok",
                },
                "loi": n.and_then(|n| n.loi.as_ref()),
                "luc": n.and_then(|n| n.luc).map(ghi_iso_utc_secs),
            })
        };
        json!({
            "dhcp": mot(Lenh::MayChuDhcp), "firewall": mot(Lenh::Luat),
            "interface": mot(Lenh::Cong), "kid_control": mot(Lenh::KidControl), "resource": mot(Lenh::TaiNguyen),
            "health": mot(Lenh::SucKhoe), "wireguard": mot(Lenh::WireGuard), "lease": mot(Lenh::Lease), "host": mot(Lenh::Host),
        })
    }
}

/// Phiên đọc router, tách ra để thử đường đọc bằng phiên giả mà không cần router thật.
/// Trả `BoxFuture` với vòng đời gắn vào lần mượn phiên (và tên danh sách) để lượt đọc
/// chạy trong tác vụ nền không đòi cài đặt riêng cho từng vòng đời của kênh.
trait PhienDoc {
    fn doc_lenh<'a>(&'a mut self, l: Lenh) -> BoxFuture<'a, Result<Vec<Hang>, LoiRos>>;
    fn doc_danh_sach<'a>(&'a mut self, ten: &'a str) -> BoxFuture<'a, Result<Vec<Hang>, LoiRos>>;
}

impl<'a> PhienDoc for Phien<Box<dyn Kenh + 'a>> {
    fn doc_lenh<'b>(&'b mut self, l: Lenh) -> BoxFuture<'b, Result<Vec<Hang>, LoiRos>> {
        Box::pin(async move { self.doc(l).await })
    }

    fn doc_danh_sach<'b>(&'b mut self, ten: &'b str) -> BoxFuture<'b, Result<Vec<Hang>, LoiRos>> {
        Box::pin(async move { self.doc_theo(Lenh::DanhSach, ten).await })
    }
}

/// Chờ khóa và chờ đọc dùng chung một hạn. Hết hạn khi chờ khóa thì không sinh tác vụ;
/// hết hạn khi đang đọc thì tác vụ vẫn giữ khóa và đọc nốt.
async fn mot_luot_doc<F, Fut>(luot: Arc<tokio::sync::Mutex<()>>, cho: Duration, viec: F)
where
    F: FnOnce() -> Fut + Send + 'static,
    Fut: Future<Output = ()> + Send + 'static,
{
    let han = tokio::time::Instant::now() + cho;
    let Ok(guard) = timeout_at(han, luot.lock_owned()).await else { return };
    let tac_vu = tokio::spawn(async move {
        let _guard = guard;
        viec().await;
    });
    let _ = timeout_at(han, tac_vu).await;
}

impl DuLieu {
    /// Chỉ thay danh sách chặn khi lượt đọc đi hết; đọc dở thì giữ bản cũ.
    fn thay_danh_sach(&mut self, moi: BTreeMap<String, Vec<Hang>>, day_du: bool) {
        if day_du {
            self.danh_sach = moi;
        }
    }

    fn hang(&self, l: Lenh) -> &[Hang] {
        self.nguon.get(&l).map_or(&[], |n| n.hang.as_slice())
    }

    fn tinh_toc_do(&mut self, luc: Instant) {
        let (mut mau, mut toc_do) = (HashMap::new(), HashMap::new());
        for h in self.hang(Lenh::Cong) {
            let (Ok(rx), Ok(tx)) = (chu(h, "rx-byte").parse(), chu(h, "tx-byte").parse()) else { continue };
            let ten = sach(chu(h, "name"), 40);
            if let Some(cu) = self.mau.get(&ten) {
                let dt = luc.duration_since(cu.luc).as_secs_f64();
                // Bộ đếm giảm nghĩa là router vừa khởi động lại hoặc vừa đặt lại số: chờ lượt sau.
                if let (Some(a), Some(b)) = (u64::checked_sub(rx, cu.rx), u64::checked_sub(tx, cu.tx))
                    && dt >= 1.0
                {
                    let mbit = |byte: u64| lam_tron(byte as f64 * 8.0 / dt / 1e6, 3);
                    toc_do.insert(ten.clone(), (mbit(a), mbit(b)));
                }
            }
            mau.insert(ten, MauCong { rx, tx, luc });
        }
        (self.mau, self.toc_do) = (mau, toc_do);
    }

    /// Ghi nhận máy nào đang nối, máy vắng thì thấy lần cuối bao giờ. Trả nội dung sổ khi tới lúc ghi đĩa.
    fn cap_nhat_so(&mut self, nay: i64, luc: Instant) -> Option<Vec<u8>> {
        let mut dang_noi = BTreeSet::new();
        let mut vang = Vec::new();
        for h in self.hang(Lenh::Host).iter().filter(|h| !dung_sai(h, "local")) {
            dang_noi.extend(mac_chuan(chu(h, "mac-address")));
        }
        for h in self.hang(Lenh::Lease) {
            let Some(mac) = mac_chuan(chu(h, "mac-address")) else { continue };
            if chu(h, "status") == "bound" {
                dang_noi.insert(mac);
            } else {
                let thay = giay(chu(h, "last-seen")).and_then(|g| i64::try_from(g).ok()).map(|g| nay.saturating_sub(g));
                vang.push((mac, thay));
            }
        }
        let so_cu = self.thay_cuoi.len();
        for (mac, thay) in vang {
            // Vắng không rõ từ bao giờ thì giữ mốc phát hiện.
            let cu = self.thay_cuoi.entry(mac).or_insert(thay.unwrap_or(nay));
            if let Some(t) = thay {
                *cu = (*cu).max(t);
            }
        }
        for mac in &dang_noi {
            self.thay_cuoi.insert(mac.clone(), nay);
        }
        self.dang_noi = dang_noi;
        let co_moi = self.thay_cuoi.len() != so_cu;
        self.thay_cuoi.retain(|_, t| nay - *t <= 365 * NGAY);
        if self.thay_cuoi.len() > TRAN_SO {
            let mut ds: Vec<_> = std::mem::take(&mut self.thay_cuoi).into_iter().collect();
            ds.sort_by_key(|(_, t)| std::cmp::Reverse(*t));
            ds.truncate(TRAN_SO);
            self.thay_cuoi = ds.into_iter().collect();
        }
        let toi_gio = self.ghi_so.is_none_or(|t| luc.duration_since(t) >= Duration::from_secs(3600));
        if !co_moi && !toi_gio {
            return None;
        }
        self.ghi_so = Some(luc);
        serde_json::to_vec(&self.thay_cuoi).ok()
    }
}

/// Gom thực thể cùng trạng thái của nó.
struct Gom<'a> {
    tien_to: &'a str,
    nay: i64,
    ra: Vec<(Value, Value)>,
    da_co: BTreeSet<String>,
}

struct Muc<'a> {
    ma: String,
    ten: String,
    loai: &'a str,
    nhom: &'a str,
    thuoc_tinh: Value,
    gia_tri: Value,
    don_vi: Option<&'a str>,
    /// Hành động của thực thể; rỗng là chỉ xem.
    tinh_nang: Value,
}

impl Default for Muc<'_> {
    fn default() -> Self {
        Self {
            ma: String::new(),
            ten: String::new(),
            loai: "cam_bien",
            nhom: "router",
            thuoc_tinh: json!({}),
            gia_tri: Value::Null,
            don_vi: None,
            tinh_nang: json!([]),
        }
    }
}

impl Gom<'_> {
    /// `chu_ky` là nhịp đọc của nguồn: số cũ hơn ba nhịp thì không coi là hợp lệ nữa.
    fn them(&mut self, n: &Nguon, chu_ky: Duration, m: Muc<'_>) {
        if !self.da_co.insert(m.ma.clone()) {
            return;
        }
        let id = format!("{}.{}", self.tien_to, m.ma);
        let han = i64::try_from(chu_ky.as_secs() * 3).unwrap_or(i64::MAX);
        let hop_le = n.loi.is_none() && !m.gia_tri.is_null() && n.luc.is_some_and(|l| self.nay - l <= han);
        let mut tt = json!({"gia_tri": if hop_le { m.gia_tri } else { Value::Null }, "don_vi": m.don_vi,
            "luc": n.luc.map(ghi_iso_utc_secs), "hop_le": hop_le});
        if let Some(e) = &n.loi {
            tt["loi"] = json!(e);
            tt["mat_ket_noi"] = json!(true);
        }
        let tb = json!({"id": id, "ten": m.ten, "loai": m.loai, "nhom": m.nhom, "thuoc_tinh": m.thuoc_tinh,
            "tinh_nang": m.tinh_nang, "rui_ro_mac_dinh": "doc"});
        self.ra.push((tb, tt));
    }
}

/// Phần tên trong mã thực thể, cùng cách với bản Python để mã cũ còn dùng được.
fn ma_tu_ten(ten: &str) -> String {
    let s: String = ten.trim().to_lowercase().chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '_' }).collect();
    match s.trim_matches('_') {
        "" => "khong_ten".into(),
        s => s.into(),
    }
}

fn ma_vpn(cong: &str, da_co: &mut BTreeSet<String>) -> String {
    let mut ma = format!("vpn_{}", ma_tu_ten(cong));
    if !da_co.insert(ma.clone()) {
        ma = format!("{ma}_{}", &bam_sha256(cong.as_bytes())[..6]);
        da_co.insert(ma.clone());
    }
    ma
}

/// Mã của từng cổng VPN, xét theo thứ tự tên nên router đổi thứ tự trả hàng cũng không đổi mã.
fn ma_cac_vpn<'a>(cong: impl Iterator<Item = &'a str>) -> BTreeMap<&'a str, String> {
    let mut da_co = BTreeSet::new();
    cong.collect::<BTreeSet<_>>().into_iter().map(|c| (c, ma_vpn(c, &mut da_co))).collect()
}

#[test]
fn router_doi_thu_tu_cong_vpn_thi_ma_khong_doi() {
    assert_eq!(ma_cac_vpn(["wg-1", "wg_1"].into_iter()), ma_cac_vpn(["wg_1", "wg-1"].into_iter()));
}

#[test]
fn hai_cong_vpn_trung_ma_van_chon_duoc_dung_cong() {
    let cong = ["wg-1", "wg_1"];
    let mut da_co = BTreeSet::new();
    let ma = cong.map(|t| ma_vpn(t, &mut da_co));
    assert_eq!(ma[0], "vpn_wg_1");
    assert_eq!(ma[1], format!("vpn_wg_1_{}", &bam_sha256(b"wg_1")[..6]));
    for (i, m) in ma.iter().enumerate() {
        let mut da_co = BTreeSet::new();
        assert_eq!(cong.into_iter().find(|t| ma_vpn(t, &mut da_co) == *m), Some(cong[i]));
    }
}

fn hd(ten: &str, mo_ta: &str, nguy_hiem: bool, can: &[&str], thuoc: Value) -> Value {
    json!({"hanh_dong": ten, "mo_ta": mo_ta, "chi_quan_tri": true, "rui_ro": if nguy_hiem { "nguy_hiem" } else { "ghi" },
        "tham_so": {"type": "object", "required": can, "additionalProperties": false, "properties": thuoc}})
}

fn hd_toc_do(ten: &str, mo_ta: &str) -> Value {
    let mbit = |chieu: &str| json!({"type": "number", "minimum": 0, "maximum": 10_000, "description": format!("Mbit/s {chieu}, 0 là không giới hạn")});
    hd(ten, mo_ta, false, &["tai_xuong", "tai_len"], json!({"tai_xuong": mbit("tải xuống"), "tai_len": mbit("tải lên")}))
}

fn hd_so(ten: &str, mo_ta: &str, nguy_hiem: bool, khoa: &str, lon_nhat: u32, y_nghia: &str) -> Value {
    hd(ten, mo_ta, nguy_hiem, &[khoa], json!({khoa: {"type": "integer", "minimum": 0, "maximum": lon_nhat, "description": y_nghia}}))
}

fn hanh_dong_may(co_nhom: bool) -> Value {
    let nhom = json!({"nhom": {"type": "string", "enum": NHOM.iter().map(|n| n.ten).collect::<Vec<_>>(), "description": "Nhóm"}});
    let mut ds = json!([
        hd("cho_phep", "Cho ra Internet", false, &[], nhom.clone()),
        hd("xep_nhom", "Xếp vào nhóm", false, &["nhom"], nhom),
        hd("chan", "Chặn ra Internet", true, &["phut"],
            json!({"phut": {"type": "integer", "minimum": 0, "maximum": 43_200, "description": "Số phút, 0 là tới khi cho phép lại"}})),
        hd_toc_do("gioi_han_toc_do", "Giới hạn tốc độ"),
        hd("dat_ten", "Đặt tên", false, &["ten"], json!({"ten": {"type": "string", "minLength": 1, "maxLength": 60, "description": "Tên máy"}})),
        hd("xoa_khoi_router", "Xoá khỏi router", true, &[], json!({})),
    ]);
    if let (true, Some(ds)) = (co_nhom, ds.as_array_mut()) {
        ds.retain(|h| h["hanh_dong"] != "gioi_han_toc_do");
    }
    ds
}

fn hanh_dong_cong() -> Value {
    json!([
        hd("bat", "Bật", true, &[], json!({})),
        hd("tat", "Tắt", true, &[], json!({})),
    ])
}

fn gom_wireguard(g: &mut Gom<'_>, n: &Nguon, nhanh: Duration) {
    for (i, h) in n.hang.iter().take(TRAN_PEER).enumerate() {
        let khoa = chu(h, "public-key");
        if khoa.is_empty() {
            continue;
        }
        let ma = &bam_sha256(khoa.as_bytes())[..12];
        let ten = [chu(h, "comment"), chu(h, "name")].iter().map(|s| sach(s, 40)).find(|s| !s.is_empty());
        let ten = ten.unwrap_or_else(|| format!("peer {}", i + 1));
        let bat_tay = giay(chu(h, "last-handshake"));
        let noi = !dung_sai(h, "disabled") && bat_tay.is_some_and(|s| s <= WG_CON_NOI);
        for (duoi, nhan, gia_tri, don_vi) in [
            ("ket_noi", "kết nối", json!(if noi { "len" } else { "xuong" }), None),
            ("bat_tay_giay", "bắt tay gần nhất", json!(bat_tay), Some("s")),
        ] {
            g.them(n, nhanh, Muc {
                ma: format!("wg_{ma}_{duoi}"),
                ten: format!("WireGuard {ten} ({nhan})"),
                loai: "cam_bien",
                nhom: "vpn",
                thuoc_tinh: json!({"ten_peer": ten}),
                gia_tri,
                don_vi,
                ..Muc::default()
            });
        }
    }
}

#[test]
fn wireguard_qua_ba_nhip_nhanh_thi_ca_hai_chi_so_het_han() {
    let mut g = Gom { tien_to: "gia", nay: 1_000, ra: Vec::new(), da_co: BTreeSet::new() };
    let h = Hang::from([("public-key".into(), "khoa-gia".into()), ("last-handshake".into(), "5s".into())]);
    let n = Nguon { luc: Some(760), hang: vec![h], ..Nguon::default() };
    gom_wireguard(&mut g, &n, Duration::from_secs(15));
    assert_eq!(g.ra.len(), 2);
    assert!(g.ra.iter().all(|(_, tt)| tt["hop_le"] == false && tt["gia_tri"].is_null()));
}

fn hanh_dong_chan_doan(co_quyen: bool) -> Value {
    let mut ra = vec![hd("xem", "Xem từng chỗ", false, &[], json!({}))];
    if co_quyen {
        ra.push(hd("sua_arp", "Sửa kiểu ARP của cổng LAN", true, &[], json!({})));
    }
    json!(ra)
}

impl MikroTik {
    fn gom(&self) -> Vec<(Value, Value)> {
        let (r, d) = (&*self.r, self.r.khoa());
        let mut g = Gom { tien_to: &self.tien_to, nay: unix_now_secs(), ra: Vec::new(), da_co: BTreeSet::new() };
        let trong = Nguon::default();
        let nguon = |l: Lenh| d.nguon.get(&l).unwrap_or(&trong);

        let n = nguon(Lenh::Cong);
        let mut ma_cong = BTreeSet::new();
        for h in n.hang.iter().take(TRAN_CONG) {
            let ten = sach(chu(h, "name"), 40);
            if ten.is_empty() {
                continue;
            }
            let mut ma = ma_tu_ten(&ten);
            if !ma_cong.insert(ma.clone()) {
                ma = format!("{ma}_{}", &bam_sha256(ten.as_bytes())[..6]);
            }
            let tt = if dung_sai(h, "disabled") { "tat" } else if dung_sai(h, "running") { "len" } else { "xuong" };
            let toc_do = d.toc_do.get(&ten);
            for (duoi, nhan, gia_tri, don_vi) in [
                ("trang_thai", "trạng thái", json!(tt), None),
                ("nhan_mbit", "tốc độ nhận", json!(toc_do.map(|t| t.0)), Some("Mbit/s")),
                ("gui_mbit", "tốc độ gửi", json!(toc_do.map(|t| t.1)), Some("Mbit/s")),
            ] {
                g.them(n, r.nhanh, Muc {
                    ma: format!("cong_{ma}_{duoi}"),
                    ten: format!("Cổng {ten} ({nhan})"),
                    loai: "cong_mang",
                    nhom: "cong",
                    thuoc_tinh: json!({"ten_cong": ten}),
                    gia_tri,
                    don_vi,
                    ..Muc::default()
                });
            }
        }

        let n = nguon(Lenh::TaiNguyen);
        if let Some(h) = n.hang.first() {
            let so = |k| chu(h, k).parse::<u64>().ok();
            let ram = match (so("free-memory"), so("total-memory")) {
                (Some(trong), Some(tong)) if tong > 0 && trong <= tong => Some(lam_tron(100.0 * (tong - trong) as f64 / tong as f64, 1)),
                _ => None,
            };
            for (ma, ten, gia_tri, don_vi) in [
                ("router_cpu_phan_tram", "Router CPU", json!(so("cpu-load")), "%"),
                ("router_ram_phan_tram", "Router RAM", json!(ram), "%"),
                ("router_thoi_gian_chay_giay", "Router thời gian chạy", json!(giay(chu(h, "uptime"))), "s"),
            ] {
                g.them(n, r.cham, Muc { ma: ma.into(), ten: ten.into(), loai: "cam_bien", nhom: "router", thuoc_tinh: json!({}), gia_tri, don_vi: Some(don_vi), ..Muc::default() });
            }
        }

        let n = nguon(Lenh::SucKhoe);
        let nhiet = n.hang.iter().find_map(|h| {
            let v = ["cpu-temperature", "temperature"].iter().find_map(|k| h.get(k)).or_else(|| {
                matches!(chu(h, "name"), "cpu-temperature" | "temperature").then(|| h.get("value")).flatten()
            });
            v?.trim().parse::<f64>().ok().filter(|v| v.is_finite())
        });
        if let Some(v) = nhiet {
            g.them(n, r.cham, Muc {
                ma: "router_nhiet_do_c".into(),
                ten: "Router nhiệt độ".into(),
                loai: "cam_bien",
                nhom: "router",
                thuoc_tinh: json!({}),
                gia_tri: json!(v),
                don_vi: Some("°C"),
                ..Muc::default()
            });
        }

        gom_wireguard(&mut g, nguon(Lenh::WireGuard), r.nhanh);

        let n = nguon(Lenh::KidControl);
        for h in n.hang.iter().take(TRAN_MAY) {
            let Some(mac) = mac_chuan(chu(h, "mac-address")) else { continue };
            let ten = Some(sach(chu(h, "name"), 40)).filter(|s| !s.is_empty()).unwrap_or_else(|| mac.clone());
            for (duoi, nhan, k) in [("nhan_mbit", "nhận", "rate-down"), ("gui_mbit", "gửi", "rate-up")] {
                g.them(n, r.nhanh, Muc {
                    ma: format!("kc_{}_{duoi}", mac.replace(':', "")),
                    ten: format!("Kid Control {ten} ({nhan})"),
                    loai: "cam_bien",
                    nhom: "may",
                    thuoc_tinh: json!({"mac_may": mac, "ten_may": ten}),
                    gia_tri: json!(lam_tron(chu(h, k).parse::<u64>().unwrap_or(0) as f64 / 1e6, 3)),
                    don_vi: Some("Mbit/s"),
                    ..Muc::default()
                });
            }
        }

        let n = nguon(Lenh::MayChuDhcp);
        if n.luc.is_some() {
            let co_quyen = r.dieu_khien.is_some();
            let so = chan_doan::soi(&d).len();
            g.them(n, r.cham, Muc {
                ma: "de_rot_mang".into(),
                ten: "Cài đặt dễ làm điện thoại rớt mạng".into(),
                gia_tri: json!(if so == 0 { "Không thấy".to_string() } else { format!("{so} chỗ") }),
                tinh_nang: hanh_dong_chan_doan(co_quyen),
                ..Muc::default()
            });
            if co_quyen {
                let gia_tri = match d.cong() {
                    Cong::Tat => "Đang tắt",
                    Cong::Bat => "Đang bật",
                    Cong::TamMo => "Tạm mở vì router từng mất liên lạc với web2api",
                };
                g.them(n, r.cham, Muc {
                    ma: "cho_duyet".into(),
                    nhom: "cho_duyet",
                    ten: "Máy lạ phải chờ duyệt".into(),
                    gia_tri: json!(gia_tri),
                    tinh_nang: hanh_dong_cong(),
                    ..Muc::default()
                });
            }
        }

        self.gom_duong_ra(&mut g, &d);
        if r.dieu_khien.is_some() {
            self.gom_nhom(&mut g, &d);
        }

        // Máy trong mạng: gộp bảng DHCP (tên, IP) với bảng bridge (đang cắm cổng nào).
        let (nl, nh) = (nguon(Lenh::Lease), nguon(Lenh::Host));
        let mut may: BTreeMap<String, (Option<&Hang>, Option<&Hang>)> = BTreeMap::new();
        for h in &nl.hang {
            if let Some(m) = mac_chuan(chu(h, "mac-address")) {
                may.entry(m).or_default().0 = Some(h);
            }
        }
        for h in nh.hang.iter().filter(|h| !dung_sai(h, "local")) {
            if let Some(m) = mac_chuan(chu(h, "mac-address")) {
                may.entry(m).or_default().1 = Some(h);
            }
        }
        let hanh_dong = [hanh_dong_may(false), hanh_dong_may(true)];
        let nay = g.nay;
        let con = may.into_iter().filter(|(m, _)| d.thay_cuoi.get(m).is_none_or(|t| nay - t <= r.giu_giay));
        for (mac, (lease, host)) in con.take(TRAN_MAY) {
            let lay = |h: Option<&Hang>, k| h.map(|h| sach(chu(h, k), 40)).filter(|s| !s.is_empty());
            let tu_khai = lease.map(|h| super::ten_may_tu_khai(chu(h, "host-name"), 40)).filter(|s| !s.is_empty());
            let noi = d.dang_noi.contains(&mac);
            let quyen = lease.map(|l| d.quyen_ra_mang(l));
            let toc_do = lease.and_then(|l| doc_toc_do(chu(l, "rate-limit")));
            g.them(if lease.is_some() { nl } else { nh }, r.cham, Muc {
                ma: mac.replace(':', ""),
                ten: lay(lease, "comment").or_else(|| tu_khai.clone()).unwrap_or_default(),
                loai: "may_mang",
                nhom: "may",
                thuoc_tinh: json!({
                    "mac": mac,
                    "ip": lease.and_then(|h| chu(h, "address").trim().parse::<IpAddr>().ok()),
                    "ten_may_tu_khai": tu_khai.unwrap_or_default(),
                    "cong": lay(host, "on-interface"),
                    "nguon": if lease.is_some() { "dhcp" } else { "host" },
                    "lan_cuoi_thay": d.thay_cuoi.get(&mac).copied().map(ghi_iso_utc_secs),
                    "quyen_ra_mang": quyen.map(|q| q.0),
                    "nhom_may": lease.and_then(Nhom::cua).map(|n| n.ten),
                    "ghi_chu": ghi_chu_may(lease.and_then(|l| cau_nhom(l, nay)), quyen, toc_do),
                    "chan_con_lai_giay": quyen.and_then(|q| q.1),
                    "gioi_han_mbit": toc_do.map(|(len, xuong)| json!({"tai_len": len, "tai_xuong": xuong})),
                }),
                gia_tri: json!(if noi { "len" } else { "xuong" }),
                don_vi: None,
                tinh_nang: match lease {
                    Some(l) if r.dieu_khien.is_some() => hanh_dong[usize::from(Nhom::cua(l).is_some())].clone(),
                    _ => json!([]),
                },
            });
        }
        g.ra
    }

    fn gom_duong_ra(&self, g: &mut Gom<'_>, d: &DuLieu) {
        let (r, trong) = (&*self.r, Nguon::default());
        let nguon = |l: Lenh| d.nguon.get(&l).unwrap_or(&trong);
        if let Some(duong) = d.duong_chinh() {
            g.them(nguon(Lenh::Tuyen), r.nhanh, Muc {
                ma: "internet".into(),
                ten: "Đường ra Internet".into(),
                gia_tri: json!(duong.map_or("Không còn đường nào".into(), |t| format!("Có, qua {t}"))),
                ..Muc::default()
            });
        }
        let (vpn, n) = (d.vpn(), nguon(Lenh::GiaoDienWg));
        let co_quyen = r.dieu_khien.is_some();
        let bat_tat = |co: bool| if co { hanh_dong_cong() } else { json!([]) };
        let ma = ma_cac_vpn(vpn.iter().map(|v| v.cong.as_str()));
        for v in &vpn {
            let gia_tri = match (v.bat, v.dan) {
                _ if d.vpn_chet.contains(&v.cong) => "Mất kết nối, máy đi qua đây không có mạng",
                (true, true) => "Đang bật",
                (true, false) => "Bật nhưng chưa đưa máy nào đi qua",
                (false, _) => "Đang tắt",
            };
            g.them(n, r.cham, Muc { ma: ma[v.cong.as_str()].clone(), ten: v.ten.clone(), nhom: "vpn", gia_tri: json!(gia_tri), tinh_nang: bat_tat(co_quyen), ..Muc::default() });
        }
        if co_quyen {
            let cd = r.cai_dat();
            let chu = |bat: bool| json!(if bat { "Đang bật" } else { "Đang tắt" });
            if !vpn.is_empty() {
                for (ma, ten, bat) in [("vpn_song_song", "Cho nhiều VPN chạy song song", cd.vpn_song_song), ("vpn_tu_ve", "VPN chết thì tự về đường mạng chính", cd.vpn_tu_ve)] {
                    g.them(n, r.cham, Muc { ma: ma.into(), ten: ten.into(), nhom: "vpn", gia_tri: chu(bat), tinh_nang: bat_tat(true), ..Muc::default() });
                }
            }
            if duong_ra::may_dns(d.hang(Lenh::MangDhcp)).is_some() {
                let gia_tri = match d.ep_dns() {
                    EpDns::Tat => "Đang tắt",
                    EpDns::Bat => "Đang bật",
                    EpDns::TamBo => "Tạm bỏ vì máy DNS không trả lời",
                };
                g.them(nguon(Lenh::Nat), r.cham, Muc {
                    ma: "ep_dns".into(),
                    ten: "Mọi máy phải dùng máy DNS của nhà".into(),
                    gia_tri: json!(gia_tri),
                    tinh_nang: bat_tat(true),
                    ..Muc::default()
                });
            }
        }
    }

    fn gom_nhom(&self, g: &mut Gom<'_>, d: &DuLieu) {
        let (r, trong) = (&*self.r, Nguon::default());
        let n = d.nguon.get(&Lenh::Lease).unwrap_or(&trong);
        let cd = r.cai_dat();
        let mut them = |ma: String, ten: &str, gia_tri: String, tinh_nang: Value| {
            g.them(n, r.cham, Muc { ma, ten: ten.into(), nhom: "cho_duyet", gia_tri: json!(gia_tri), tinh_nang, ..Muc::default() });
        };
        for x in &NHOM {
            let so = n.hang.iter().filter(|h| Nhom::cua(h) == Some(x)).count();
            let (len, xuong) = cd.toc_do(x);
            let mbit = |k: u32| lam_tron(f64::from(k) / 1000.0, 3);
            let mut cau = vec![format!("{so} máy"), cau_toc_do((mbit(len), mbit(xuong))).unwrap_or_else(|| "không giới hạn tốc độ".into())];
            let mut hd = vec![hd_toc_do("dat_toc_do", "Đổi tốc độ")];
            if x.ma == "nho" {
                cau.push(if cd.nho_gio == 0 { "không hết hạn".into() } else { format!("tự ngắt sau {} giờ", cd.nho_gio) });
                hd.push(hd_so("dat_gio", "Đổi hạn dùng", false, "gio", 8760, "Số giờ được dùng, 0 là không hết hạn"));
            }
            them(format!("nhom_{}", x.ma), x.ten, cau.join(" · "), json!(hd));
        }
        let sau = |so: u32, don_vi: &str| if so == 0 { "Không tự xoá".to_string() } else { format!("Tự xoá sau {so} {don_vi}") };
        them("don_may_vang".into(), "Máy lâu không dùng", sau(cd.vang_ngay, "ngày"),
            json!([hd_so("dat_ngay", "Đổi số ngày", true, "ngay", 300, "Số ngày vắng, 0 là không tự xoá")]));
        them("don_may_cho".into(), "Máy chờ duyệt đã rời mạng", sau(cd.cho_gio, "giờ"),
            json!([hd_so("dat_gio", "Đổi số giờ", true, "gio", 8760, "Số giờ đã rời mạng, 0 là không tự xoá")]));
    }
}

/// `aabbcc001122` (phần tên của thực thể) → `aa:bb:cc:00:11:22`.
fn mac_tu_ma(ma: &str) -> Option<String> {
    let dung = ma.len() == 12 && ma.bytes().all(|b| b.is_ascii_hexdigit());
    dung.then(|| mac_chuan(&ma.as_bytes().chunks(2).map(|c| String::from_utf8_lossy(c)).collect::<Vec<_>>().join(":"))).flatten()
}

impl MikroTik {
    async fn chay(&self, id: &str, hanh_dong: &str, ts: &Map<String, Value>) -> Result<Value, String> {
        let ma = id.strip_prefix(&self.tien_to).and_then(|s| s.strip_prefix('.')).unwrap_or("");
        let kbit = |k: &str| ts.get(k).and_then(Value::as_f64).map_or(0, |v| (v.clamp(0.0, 10_000.0) * 1000.0).round() as u32);
        let so = |k: &str| ts.get(k).and_then(Value::as_u64).and_then(|n| u32::try_from(n).ok()).ok_or("Thiếu con số cần đặt.");
        let nhom = || Nhom::tim(ts.get("nhom").and_then(Value::as_str).unwrap_or(""));
        let viec = match (ma, hanh_dong) {
            ("vpn_song_song", "bat" | "tat") => {
                let bat = hanh_dong == "bat";
                let cau = if bat { "Đã bật. Bật thêm VPN này không còn tắt VPN kia." } else { "Đã tắt. Bật VPN này thì VPN kia tự tắt." };
                return self.doi_cai_dat(|c| c.vpn_song_song = bat, cau);
            }
            ("vpn_tu_ve", "bat" | "tat") => {
                let bat = hanh_dong == "bat";
                let cau = if bat { "Đã bật. VPN mất kết nối thì cả nhà tự về đường mạng chính và bạn nhận tin báo." } else { "Đã tắt. VPN mất kết nối thì chỉ báo tin." };
                return self.doi_cai_dat(|c| c.vpn_tu_ve = bat, cau);
            }
            ("don_may_vang", "dat_ngay") => {
                let n = so("ngay")?;
                return self.doi_cai_dat(|c| c.vang_ngay = n, "Đã lưu. Máy bị xoá mà vào lại thì tính là máy mới.");
            }
            ("don_may_cho", "dat_gio") => {
                let n = so("gio")?;
                return self.doi_cai_dat(|c| c.cho_gio = n, "Đã lưu.");
            }
            ("nhom_nho", "dat_gio") => {
                let n = so("gio")?;
                return self.doi_cai_dat(|c| c.nho_gio = n, "Đã lưu. Áp cho máy được xếp vào nhóm từ bây giờ; máy đang có giữ hạn cũ.");
            }
            (m, "dat_toc_do") => {
                let n = m.strip_prefix("nhom_").and_then(Nhom::tim).ok_or("Không có nhóm này.")?;
                let moi = (kbit("tai_len"), kbit("tai_xuong"));
                self.doi_cai_dat(|c| c.dat_toc_do(n, moi), "")?;
                Viec::TocDoNhom(n)
            }
            ("ep_dns", "bat" | "tat") => Viec::EpDns(hanh_dong == "bat"),
            (m, "bat" | "tat") if m.starts_with("vpn_") => {
                let ds = self.r.khoa().vpn();
                let cong = ma_cac_vpn(ds.iter().map(|v| v.cong.as_str())).into_iter().find(|(_, x)| x == m).map(|(c, _)| c.to_string());
                Viec::Vpn(cong.ok_or("Router không có đường VPN này.")?, hanh_dong == "bat")
            }
            ("de_rot_mang", "xem") => {
                self.r.lam_moi().await;
                let ds = chan_doan::xem(&self.r.khoa(), self.r.cham, unix_now_secs())?;
                return Ok(json!({"ok": true, "muc": ds.iter().map(|c| json!({"ma": c.ma, "chu": c.chu, "lenh": c.lenh})).collect::<Vec<_>>()}));
            }
            ("de_rot_mang", "sua_arp") => Viec::SuaArp,
            ("cho_duyet", "bat") => Viec::BatChoDuyet,
            ("cho_duyet", "tat") => Viec::TatChoDuyet,
            _ => {
                let mac = mac_tu_ma(ma).ok_or("Không có hành động này.")?;
                match hanh_dong {
                    "cho_phep" => Viec::ChoPhep(mac, nhom()),
                    "xep_nhom" => Viec::XepNhom(mac, nhom().ok_or("Không có nhóm này.")?),
                    "chan" => Viec::Chan(mac, ts.get("phut").and_then(Value::as_u64).and_then(|p| u32::try_from(p).ok()).ok_or("Thiếu số phút.")?),
                    "gioi_han_toc_do" => Viec::TocDo(mac, kbit("tai_xuong"), kbit("tai_len")),
                    "dat_ten" => {
                        let ten = sach(ts.get("ten").and_then(Value::as_str).unwrap_or(""), 60);
                        if ten.is_empty() {
                            return Err("Chưa nhập tên.".into());
                        }
                        Viec::DatTen(mac, ten)
                    }
                    "xoa_khoi_router" => Viec::Xoa(mac),
                    _ => return Err("Không có hành động này.".into()),
                }
            }
        };
        self.r.lam(viec).await
    }

    fn doi_cai_dat(&self, f: impl FnOnce(&mut CaiDat), cau: &str) -> Result<Value, String> {
        if self.r.dieu_khien.is_none() {
            return Err("Chưa nhập tài khoản điều khiển ở Cài đặt nên module chỉ xem.".into());
        }
        self.r.cai_dat.sua(f)?;
        Ok(json!({"ok": true, "thong_bao": cau}))
    }

    async fn bao(&self, tin: &str) -> bool {
        let Some(nha) = &self.nha else { return false };
        nha.bao(&self.id, tin).await.inspect_err(|e| tracing::warn!(ly_do = %e, "mikrotik: có chuyện cần báo mà chưa báo được")).is_ok()
    }

    async fn canh(&self, c: &mut Canh) {
        self.r.lam_moi().await;
        let (mo, duong, chet, don, tu_ve) = {
            let (d, cd) = (self.r.khoa(), self.r.cai_dat());
            let tuoi = [Lenh::Lease, Lenh::Host].iter().all(|l| d.nguon.get(l).is_some_and(|n| n.luc.is_some() && n.loi.is_none()));
            let don = if tuoi && self.r.dieu_khien.is_some() { nhom::toi_han(&d, &cd, unix_now_secs()) } else { Default::default() };
            let chet: Vec<_> = d.vpn().into_iter().filter(|v| d.vpn_chet.contains(&v.cong)).map(|v| (v.cong, v.ten)).collect();
            (d.cong() == Cong::TamMo, d.duong_chinh(), chet, don, cd.vpn_tu_ve && self.r.dieu_khien.is_some())
        };

        if (!don.0.is_empty() || !don.1.is_empty())
            && let Err(e) = self.r.lam(Viec::Don(don.0, don.1)).await
        {
            tracing::warn!(ly_do = %e, "mikrotik: chưa dọn được máy tới hạn");
        }

        // Không tự đóng lại cổng chờ duyệt: đóng hay không là việc của chủ nhà.
        if !mo {
            c.bao_mo = false;
        } else if !c.bao_mo && self.r.dieu_khien.is_some() {
            c.bao_mo = self
                .bao(
                    "⚠️ Router từng mất liên lạc với web2api nên đã tạm mở cổng chờ duyệt: máy lạ đang ra được Internet. Mở Nhà → Mạng, bấm \
                     «Bật» ở «Máy lạ phải chờ duyệt» để đóng lại.",
                )
                .await;
        }

        c.canh_vpn(chet, tu_ve, |cong| self.r.lam(Viec::Vpn(cong, false))).await;

        // Đang mất mạng thì tin cũng không đi được: ghi lại rồi báo lúc có lại.
        c.ghi_duong(duong);
        c.gui_cho_bao(|tin| {
            let m = self;
            async move { m.bao(&tin).await }
        })
        .await;
    }
}

/// Điều vòng canh nền nhớ giữa hai lượt.
#[derive(Default)]
struct Canh {
    bao_mo: bool,
    tung_co_mang: bool,
    mat_tu: Option<Instant>,
    vpn_da_bao: BTreeSet<String>,
    vpn_da_tat: BTreeSet<String>,
    /// Tin chưa gửi được.
    cho_bao: Vec<String>,
}

impl Canh {
    /// Thêm tin vào hàng chờ, đầy thì bỏ tin cũ nhất để tin mới nhất không bị cắt.
    fn them_bao(&mut self, tin: String) {
        self.cho_bao.push(tin);
        if self.cho_bao.len() > TRAN_CHO_BAO {
            let thua = self.cho_bao.len() - TRAN_CHO_BAO;
            self.cho_bao.drain(..thua);
        }
    }

    /// Ghi nhận đường ra Internet: mất thì giữ mốc, có lại thì xếp tin phục hồi vào hàng chờ.
    fn ghi_duong(&mut self, duong: Option<Option<String>>) {
        match duong {
            Some(None) if self.tung_co_mang => drop(self.mat_tu.get_or_insert_with(Instant::now)),
            Some(Some(qua)) => {
                self.tung_co_mang = true;
                if let Some(t) = self.mat_tu.take() {
                    let phut = t.elapsed().as_secs().div_ceil(60).max(1);
                    self.them_bao(format!("Internet nhà vừa có lại sau khi mất khoảng {phut} phút, đang ra qua {qua}."));
                }
            }
            _ => {}
        }
    }

    /// Gửi lần lượt tin đang chờ khi còn mạng; gửi hỏng thì giữ nguyên hàng chờ cho lượt sau.
    async fn gui_cho_bao<F>(&mut self, mut bao: impl FnMut(String) -> F)
    where
        F: Future<Output = bool>,
    {
        while self.mat_tu.is_none() && !self.cho_bao.is_empty() && bao(self.cho_bao[0].clone()).await {
            self.cho_bao.remove(0);
        }
    }

    async fn canh_vpn<F>(&mut self, chet: Vec<(String, String)>, tu_ve: bool, mut tat: impl FnMut(String) -> F)
    where
        F: std::future::Future<Output = Result<Value, String>>,
    {
        self.vpn_da_bao.retain(|v| chet.iter().any(|(g, _)| g == v));
        self.vpn_da_tat.retain(|v| chet.iter().any(|(g, _)| g == v));
        for (cong, ten) in chet {
            let ve = if tu_ve && !self.vpn_da_tat.contains(&cong) { Some(tat(cong.clone()).await) } else { None };
            if matches!(ve, Some(Ok(_))) {
                self.vpn_da_tat.insert(cong.clone());
            }
            if !self.vpn_da_bao.insert(cong) {
                continue;
            }
            let sau = match ve {
                Some(Ok(_)) => "Đã tắt VPN đó để cả nhà về đường mạng chính.".to_string(),
                Some(Err(e)) => format!("Chưa tắt được VPN đó: {e}"),
                None => "Mở Nhà → Mạng → VPN, bấm «Tắt» để về đường mạng chính.".into(),
            };
            self.them_bao(format!("⚠️ VPN «{ten}» mất kết nối nên máy đi qua đó không có mạng. {sau}"));
        }
    }
}

#[test]
fn hang_cho_bao_day_thi_bo_tin_cu_nhat_giu_tin_moi() {
    let mut c = Canh::default();
    for i in 0..7 {
        c.them_bao(format!("tin {i}"));
    }
    assert_eq!(c.cho_bao, ["tin 2", "tin 3", "tin 4", "tin 5", "tin 6"]);
}

#[tokio::test]
async fn canh_hang_day_tin_phuc_hoi_van_duoc_gui() {
    let mut c = Canh::default();
    for i in 0..TRAN_CHO_BAO {
        c.them_bao(format!("tin {i}"));
    }
    c.tung_co_mang = true;
    c.ghi_duong(Some(None));
    let da_gui = Arc::new(Mutex::new(Vec::new()));
    let ghi = da_gui.clone();
    c.gui_cho_bao(move |tin| {
        let ghi = ghi.clone();
        async move {
            ghi.lock().expect("khoá").push(tin);
            true
        }
    })
    .await;
    assert!(da_gui.lock().expect("khoá").is_empty(), "đang mất mạng thì chưa gửi");
    c.ghi_duong(Some(Some("ether1".into())));
    assert_eq!(c.cho_bao.len(), TRAN_CHO_BAO);
    assert!(c.cho_bao.last().is_some_and(|t| t.contains("Internet nhà vừa có lại")), "tin phục hồi không bị cắt: {:?}", c.cho_bao);
    let ghi = da_gui.clone();
    c.gui_cho_bao(move |tin| {
        let ghi = ghi.clone();
        async move {
            ghi.lock().expect("khoá").push(tin);
            true
        }
    })
    .await;
    let da_gui = da_gui.lock().expect("khoá");
    assert_eq!(da_gui.len(), TRAN_CHO_BAO);
    assert_eq!(da_gui[0], "tin 1", "tin cũ nhất bị bỏ khi hàng đầy");
    assert!(da_gui.last().is_some_and(|t| t.contains("Internet nhà vừa có lại")), "tin phục hồi được gửi: {da_gui:?}");
    assert!(c.cho_bao.is_empty());
}

#[tokio::test]
async fn vpn_tat_loi_thi_thu_lai_nhung_khong_bao_lap() {
    let mut c = Canh::default();
    let chet = vec![("wg-gia".to_string(), "VPN giả".to_string())];
    let mut lan = 0;
    let mut tat = |cong: String| {
        assert_eq!(cong, "wg-gia");
        lan += 1;
        std::future::ready(if lan == 1 { Err("Lỗi giả".into()) } else { Ok(json!({"ok": true})) })
    };
    for _ in 0..3 {
        c.canh_vpn(chet.clone(), true, &mut tat).await;
    }
    assert_eq!(c.cho_bao.len(), 1);
    assert!(c.cho_bao[0].contains("Chưa tắt được"));
    c.canh_vpn(Vec::new(), true, &mut tat).await;
    c.canh_vpn(chet, true, &mut tat).await;
    assert_eq!(lan, 3);
    assert_eq!(c.cho_bao.len(), 2);
    assert!(c.cho_bao[1].contains("Đã tắt"));
}

impl ModuleRust for MikroTik {
    fn kiem(&self) -> BoxFuture<'_, Result<Map<String, Value>, String>> {
        Box::pin(async move {
            let (mut p, vt) = self.r.mo(true).await?;
            timeout(HET_GIO_NOI, p.doc(Lenh::TaiNguyen)).await.unwrap_or(Err(LoiRos::Dut)).map_err(|e| match e {
                LoiRos::TuChoi(m) => format!("Đăng nhập được nhưng router không cho đọc: {m}. Tài khoản cần quyền «read» và «api»."),
                _ => "Đăng nhập được nhưng router không trả lời lệnh đọc.".to_string(),
            })?;
            if let Some(tk) = &self.r.dieu_khien {
                self.r.mo_voi(true, &tk.ten, &tk.mat_khau).await.map_err(|e| format!("Tài khoản điều khiển: {e}"))?;
            }
            let mut luu = Map::new();
            if let (MaHoa::Ghim(None), Some(vt)) = (self.r.ma_hoa, vt) {
                luu.insert("van_tay_tls".into(), json!(vt.hex()));
            }
            Ok(luu)
        })
    }

    fn de_nghi_tin(&self) -> Option<DeNghiTin> {
        let vt = (*self.r.la.lock().unwrap_or_else(PoisonError::into_inner))?;
        Some(DeNghiTin {
            truong: "van_tay_tls",
            gia_tri: vt.hex(),
            ma_hien_thi: vt.mat_na(),
            thong_bao: format!(
                "Chứng chỉ của router đã đổi. Có thể do bạn vừa cấp lại, cũng có thể có thiết bị giả mạo router. Mã nhận dạng mới: \
                 {}. Đối chiếu với router rồi mới bấm «Tin chứng chỉ này».",
                vt.mat_na()
            ),
        })
    }

    fn suc_khoe(&self) -> BoxFuture<'_, Value> {
        Box::pin(async move {
            match self.r.phien_doc().await {
                Ok(p) => {
                    self.r.cat_phien(p);
                    json!({"ok": true, "nguon": self.r.tinh_trang_nguon()})
                }
                Err(e) => json!({"ok": false, "loi": e, "nguon": self.r.tinh_trang_nguon()}),
            }
        })
    }

    fn thiet_bi(self: Arc<Self>) -> Option<Arc<dyn NguonThucThe>> {
        Some(self)
    }

    /// Báo cổng chờ duyệt bị mở, VPN chết, Internet mất rồi có lại; ngắt máy dùng nhờ hết giờ, xoá máy lâu không dùng.
    fn chay_nen(&self) -> Option<BoxFuture<'_, ()>> {
        if self.nha.is_none() && self.r.dieu_khien.is_none() {
            return None;
        }
        Some(Box::pin(async move {
            tokio::time::sleep(CHO_CANH).await;
            let mut c = Canh::default();
            loop {
                self.canh(&mut c).await;
                tokio::time::sleep(NHIP_CANH).await;
            }
        }))
    }
}

impl NguonThucThe for MikroTik {
    fn id(&self) -> &str {
        &self.id
    }

    fn tien_to(&self) -> &str {
        &self.tien_to
    }

    fn thuc_the(&self) -> BoxFuture<'_, Result<Vec<Value>, String>> {
        Box::pin(async move {
            self.r.lam_moi().await;
            let ds: Vec<Value> = self.gom().into_iter().map(|(tb, _)| tb).collect();
            if ds.is_empty() {
                // Chưa từng đọc được gì: nói lý do, đừng để hiểu nhầm là mạng không có máy nào.
                let d = self.r.khoa();
                let loi = d.nguon.values().find_map(|n| n.loi.clone());
                return Err(loi.unwrap_or_else(|| "Đang đọc router lần đầu, thử lại sau vài giây.".into()));
            }
            Ok(ds)
        })
    }

    fn trang_thai(&self, ids: Vec<String>) -> BoxFuture<'_, Result<BTreeMap<String, Value>, String>> {
        Box::pin(async move {
            self.r.lam_moi().await;
            let can: BTreeSet<&str> = ids.iter().map(String::as_str).collect();
            let co = |tb: &Value| tb["id"].as_str().filter(|i| can.contains(i)).map(str::to_string);
            Ok(self.gom().into_iter().filter_map(|(tb, tt)| Some((co(&tb)?, tt))).collect())
        })
    }

    fn thuc_hien(&self, id: String, hanh_dong: String, ts: Map<String, Value>) -> BoxFuture<'_, Result<Value, String>> {
        Box::pin(async move { Ok(self.chay(&id, &hanh_dong, &ts).await.unwrap_or_else(|e| json!({"ok": false, "loi": e}))) })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn thoi_luong_cua_router() {
        for (s, ra) in [
            ("1w2d3h4m5s", Some(788_645)), ("4m5s", Some(245)), ("350ms", Some(0)), ("1s350ms", Some(1)), ("02:03:04", Some(7384)),
            ("1d02:03:04", Some(93_784)), ("1d 02:03:04", Some(93_784)), ("00:00:01.5", Some(1)), ("never", None), ("", None),
            ("5", None), ("5x", None), ("s", None), ("99999999999999999999w", None), ("9999999999999999999w", None), ("é:1", None),
        ] {
            assert_eq!(giay(s), ra, "{s}");
        }
    }

    #[test]
    fn danh_sach_doc_do_khong_thay_ban_cu() {
        let mut d = DuLieu::default();
        d.danh_sach.insert("cu".into(), vec![Hang::from([("list", "cu".into())])]);
        let moi = BTreeMap::from([("moi".into(), vec![Hang::from([("list", "moi".into())])])]);
        d.thay_danh_sach(moi.clone(), false);
        assert!(d.danh_sach.contains_key("cu") && !d.danh_sach.contains_key("moi"), "đọc dở phải giữ bản cũ");
        d.thay_danh_sach(moi, true);
        assert!(d.danh_sach.contains_key("moi") && !d.danh_sach.contains_key("cu"));
    }

    #[tokio::test]
    async fn doc_danh_sach_dut_giua_chung_giu_ban_cu() {
        struct PhienGia {
            so_danh_sach: usize,
        }
        impl PhienDoc for PhienGia {
            fn doc_lenh<'a>(&'a mut self, l: Lenh) -> BoxFuture<'a, Result<Vec<Hang>, LoiRos>> {
                Box::pin(async move {
                    if l != Lenh::Luat {
                        return Ok(Vec::new());
                    }
                    let luat = |ten: &str| {
                        Hang::from([
                            ("chain", "forward".into()),
                            ("action", "drop".into()),
                            ("src-address-list", ten.into()),
                            ("dst-address-list", ten.into()),
                            ("address-list", ten.into()),
                            ("list", ten.into()),
                            ("disabled", "false".into()),
                            ("invalid", "false".into()),
                            ("dynamic", "false".into()),
                        ])
                    };
                    Ok(vec![luat("chan-mot"), luat("chan-hai")])
                })
            }

            fn doc_danh_sach<'a>(&'a mut self, _ten: &'a str) -> BoxFuture<'a, Result<Vec<Hang>, LoiRos>> {
                self.so_danh_sach += 1;
                let lan = self.so_danh_sach;
                Box::pin(async move {
                    if lan == 1 {
                        Ok(vec![Hang::from([("list", "chan-mot".into())])])
                    } else {
                        Err(LoiRos::Dut)
                    }
                })
            }
        }
        let thu_muc = std::env::temp_dir().join("mikrotik-thu-doc-do");
        let r = Ruot {
            dia_chi: "127.0.0.1:8728".parse().expect("địa chỉ"),
            tai_khoan: String::new(),
            mat_khau: String::new(),
            ma_hoa: MaHoa::ChuTron,
            nhanh: Duration::from_secs(60),
            cham: Duration::from_secs(60),
            giu_giay: 0,
            kid_control: false,
            tep_so: thu_muc.join("so.json"),
            du_lieu: Mutex::new(DuLieu {
                danh_sach: BTreeMap::from([("cu".into(), vec![Hang::from([("list", "cu".into())])])]),
                ..DuLieu::default()
            }),
            luot: Arc::default(),
            la: Mutex::default(),
            dieu_khien: None,
            cai_dat: KhoTep::moi(thu_muc.join("cai_dat.json")),
            phien: Mutex::default(),
            luot_ghi: tokio::sync::Mutex::default(),
        };
        let mut gia = PhienGia { so_danh_sach: 0 };
        let mut can = NHOM_CHAM.to_vec();
        let (hong, giu) = r.doc_tren(&mut gia, &mut can, true, tokio::time::Instant::now() + Duration::from_secs(5)).await;
        assert!(hong.is_none(), "đứt ở danh sách không phải lỗi cả lượt: {hong:?}");
        assert!(!giu, "phiên đứt giữa danh sách không dùng tiếp được");
        assert_eq!(gia.so_danh_sach, 2, "đã lấy được một danh sách rồi mới đứt");
        let d = r.khoa();
        assert!(d.danh_sach.contains_key("cu") && d.danh_sach.len() == 1, "bản cũ vẫn nguyên: {:?}", d.danh_sach.keys().collect::<Vec<_>>());
    }

    #[tokio::test]
    async fn lam_moi_dong_thoi_khong_sinh_them_tac_vu_doc() {
        use std::sync::atomic::AtomicUsize;
        let chia = Arc::<tokio::sync::Mutex<()>>::default();
        let so_luot = Arc::new(AtomicUsize::new(0));
        let bat_dau = Arc::new(tokio::sync::Notify::new());
        let tha = Arc::new(tokio::sync::Semaphore::new(0));
        // Lượt đầu bị giữ bằng chốt: người gọi đầu hết hạn chờ nhưng tác vụ đọc vẫn chạy.
        let (dem, bao, cho_tha) = (so_luot.clone(), bat_dau.clone(), tha.clone());
        let dau = tokio::spawn(mot_luot_doc(chia.clone(), Duration::from_millis(50), move || async move {
            dem.fetch_add(1, Ordering::SeqCst);
            bao.notify_one();
            let _ = cho_tha.acquire().await;
        }));
        tokio::time::timeout(Duration::from_secs(2), bat_dau.notified()).await.expect("lượt đầu phải bắt đầu");
        // Người gọi sau chưa được sinh tác vụ đọc khi lượt đầu vẫn giữ khóa.
        let dem = so_luot.clone();
        let sau = tokio::spawn(mot_luot_doc(chia.clone(), Duration::from_secs(2), move || async move {
            dem.fetch_add(1, Ordering::SeqCst);
        }));
        tokio::task::yield_now().await;
        assert!(!sau.is_finished(), "người gọi sau đang chờ lượt hiện tại");
        // Những người hết hạn không để lại tác vụ giữ bản sao bộ đếm.
        let cho = (0..16).map(|_| {
            let dem = so_luot.clone();
            mot_luot_doc(chia.clone(), Duration::from_millis(50), move || async move {
                dem.fetch_add(1, Ordering::SeqCst);
            })
        });
        futures_util::future::join_all(cho).await;
        dau.await.expect("người gọi đầu");
        assert_eq!(so_luot.load(Ordering::SeqCst), 1, "chỉ một lượt đọc đang chạy");
        assert_eq!(Arc::strong_count(&so_luot), 3, "chỉ còn bộ đếm gốc, lượt đầu và người còn hạn chờ");
        assert!(chia.try_lock().is_err(), "lượt đầu vẫn giữ khóa sau khi người gọi hết hạn");
        tha.add_permits(1);
        sau.await.expect("người gọi sau");
        assert_eq!(so_luot.load(Ordering::SeqCst), 2, "chỉ người còn hạn được kiểm tra lại sau lượt đầu");
        let dem = so_luot.clone();
        mot_luot_doc(chia.clone(), Duration::from_secs(2), move || async move {
            dem.fetch_add(1, Ordering::SeqCst);
        })
        .await;
        assert_eq!(so_luot.load(Ordering::SeqCst), 3, "không còn việc đọc tồn đọng của người hết hạn");
        assert!(chia.try_lock().is_ok());
    }

    #[tokio::test]
    async fn lam_moi_kiem_lai_han_cham_den_giua_luot_nhanh() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        let thu_muc = std::env::temp_dir().join("mikrotik-thu-han-cham");
        let r = Arc::new(Ruot {
            dia_chi: "127.0.0.1:8728".parse().expect("địa chỉ"),
            tai_khoan: String::new(),
            mat_khau: String::new(),
            ma_hoa: MaHoa::Ghim(None),
            nhanh: Duration::from_secs(60),
            cham: Duration::from_secs(120),
            giu_giay: 0,
            kid_control: false,
            tep_so: thu_muc.join("so.json"),
            du_lieu: Mutex::new(DuLieu {
                han_cham: Some(Instant::now() + Duration::from_secs(120)),
                ghi_so: Some(Instant::now()),
                ..DuLieu::default()
            }),
            luot: Arc::default(),
            la: Mutex::default(),
            dieu_khien: None,
            cai_dat: KhoTep::moi(thu_muc.join("cai_dat.json")),
            phien: Mutex::default(),
            luot_ghi: tokio::sync::Mutex::default(),
        });
        let (khach, mut router) = tokio::io::duplex(65536);
        r.cat_phien(Phien::moi(Box::new(khach) as Box<dyn Kenh>));
        let dau = r.clone();
        let nhanh = tokio::spawn(async move { dau.lam_moi().await });

        // Lệnh kiểm phiên đã đi: doc đã chọn nhóm nhanh, chưa chọn nhóm chậm.
        let mut byte = [0_u8; 1];
        timeout(Duration::from_secs(2), router.read_exact(&mut byte)).await.expect("bắt đầu đọc").expect("lệnh kiểm phiên");
        r.khoa().han_cham = Some(Instant::now());
        let xem = r.lam_moi();
        tokio::pin!(xem);
        let dang_cho = std::future::poll_fn(|cx| std::task::Poll::Ready(xem.as_mut().poll(cx).is_pending())).await;
        assert!(dang_cho, "lượt xem phải chờ lượt nhanh");

        // Mỗi lệnh nhận một câu !done rỗng, kể cả lệnh kiểm phiên của mỗi lượt.
        let so_lenh = 2 + NHOM_NHANH.len() - 1 + NHOM_CHAM.len();
        router.write_all(&b"\x05!done\x00".repeat(so_lenh)).await.expect("trả lời router giả");
        nhanh.await.expect("lượt nhanh");
        xem.await;

        let d = r.khoa();
        assert!(d.nguon.get(&Lenh::Cong).is_some_and(|n| n.luc.is_some() && n.loi.is_none()));
        for l in NHOM_CHAM {
            assert!(d.nguon.get(&l).is_some_and(|n| n.luc.is_some() && n.loi.is_none()), "phải đọc đủ nhóm chậm vừa tới hạn");
        }
        assert!(d.han_cham.is_some_and(|h| h > Instant::now()), "đã đặt hạn mới cho nhóm chậm");
    }

    #[tokio::test]
    async fn luot_doc_panic_thi_luot_sau_van_doc_duoc() {
        use std::sync::atomic::AtomicUsize;
        let chia = Arc::<tokio::sync::Mutex<()>>::default();
        mot_luot_doc(chia.clone(), Duration::from_secs(2), move || async move {
            panic!("lỗi giả để thử nhả khóa");
        })
        .await;
        assert!(chia.try_lock().is_ok(), "panic cũng phải nhả khóa");
        let so_luot = Arc::new(AtomicUsize::new(0));
        let dem = so_luot.clone();
        mot_luot_doc(chia.clone(), Duration::from_secs(2), move || async move {
            dem.fetch_add(1, Ordering::SeqCst);
        })
        .await;
        assert_eq!(so_luot.load(Ordering::SeqCst), 1, "lượt sau vẫn đọc được");
        assert!(chia.try_lock().is_ok());
    }

    #[test]
    fn mac_va_ma_thuc_the() {
        assert_eq!(mac_chuan(" AA:bb:CC:00:11:22 ").as_deref(), Some("aa:bb:cc:00:11:22"));
        for s in ["", "aa:bb:cc:00:11", "aa-bb-cc-00-11-22", "ff:ff:ff:ff:ff:ff", "00:00:00:00:00:00", "aa:bb:cc:00:11:é"] {
            assert_eq!(mac_chuan(s), None, "{s}");
        }
        assert_eq!((ma_tu_ten("ether1-WAN"), ma_tu_ten("<l2tp>"), ma_tu_ten("--")), ("ether1_wan".into(), "l2tp".into(), "khong_ten".into()));
    }

    #[test]
    fn may_vang_giu_moc_cu_va_so_khong_ghi_lien_tuc() {
        let may = |m: &str, tt: &str, ls: &str| Hang::from([("mac-address", m.into()), ("status", tt.into()), ("last-seen", ls.into())]);
        let mut d = DuLieu::default();
        d.nguon.insert(Lenh::Lease, Nguon {
            hang: vec![may("aa:00:00:00:00:01", "bound", "1s"), may("aa:00:00:00:00:02", "waiting", "never"), may("aa:00:00:00:00:03", "waiting", "2d")],
            ..Nguon::default()
        });
        let (nay, luc) = (1_700_000_000, Instant::now());
        assert!(d.cap_nhat_so(nay, luc).is_some());
        assert!(d.cap_nhat_so(nay + 120, luc + Duration::from_secs(120)).is_none(), "không có máy mới thì chưa ghi");
        assert_eq!(d.thay_cuoi["aa:00:00:00:00:01"], nay + 120);
        assert_eq!(d.thay_cuoi["aa:00:00:00:00:02"], nay, "vắng không rõ từ bao giờ thì giữ mốc phát hiện");
        assert_eq!(d.thay_cuoi["aa:00:00:00:00:03"], nay + 120 - 2 * NGAY);
        assert!(d.cap_nhat_so(nay + 4000, luc + Duration::from_secs(4000)).is_some());
        assert_eq!(d.dang_noi.len(), 1);
    }

    #[test]
    fn chi_don_may_toi_han_va_khong_dung_may_bi_chan() {
        let nay = 1_700_000_000;
        let may = |i: u8, dong: &str, ds: &str| Hang::from([("mac-address", format!("aa:00:00:00:00:{i:02}")), ("dynamic", dong.into()), ("address-lists", ds.into()), ("status", "waiting".into())]);
        let mac = |i: u8| format!("aa:00:00:00:00:{i:02}");
        let han = |giay: i64| format!("w2a-quen,w2a-n-nho,w2a-han-{}", (nay + giay) / 60);
        let mut d = DuLieu::default();
        d.nguon.insert(Lenh::Lease, Nguon {
            hang: vec![may(1, "false", &han(-60)), may(2, "false", &han(600)), may(3, "false", &format!("w2a-chan,{}", han(-60))), may(4, "false", "w2a-quen"),
                may(5, "false", "w2a-chan"), may(6, "false", ""), may(7, "true", "w2a-quen"), may(8, "false", "w2a-quen"), may(9, "false", "w2a-cho")],
            ..Nguon::default()
        });
        for i in 1..=9 {
            d.thay_cuoi.insert(mac(i), nay - 40 * NGAY);
        }
        d.thay_cuoi.insert(mac(9), nay - 7200);
        d.dang_noi.insert(mac(8));
        let mut cd = CaiDat::default();
        assert_eq!(nhom::toi_han(&d, &cd, nay), (vec![mac(1)], vec![]), "chưa ai bật tự xoá thì không xoá máy nào");
        (cd.vang_ngay, cd.cho_gio) = (30, 1);
        assert_eq!(nhom::toi_han(&d, &cd, nay), (vec![mac(1)], vec![mac(2), mac(4), mac(9)]), "máy đang nối, bị chặn, không do web2api duyệt thì để yên");
    }

    #[test]
    fn vpn_chet_la_gui_ma_khong_nhan() {
        let mut d = DuLieu::default();
        let mut doc = |rx: &str, tx: &str, bat_tay: &str| {
            let mut dat = |l, h| drop(d.nguon.insert(l, Nguon { hang: vec![h], ..Nguon::default() }));
            dat(Lenh::GiaoDienWg, Hang::from([("name", "hk".into()), ("disabled", "false".into())]));
            dat(Lenh::Tuyen, Hang::from([("gateway", "10.0.0.1%hk".into()), ("routing-table", "ra-hk".into())]));
            dat(Lenh::DanhDau, Hang::from([("action", "mark-routing".into()), ("new-routing-mark", "ra-hk".into())]));
            dat(Lenh::WireGuard, Hang::from([("interface", "hk".into()), ("endpoint-address", "vpn.example".into()), ("rx", rx.into()), ("tx", tx.into()), ("last-handshake", bat_tay.into())]));
            d.xet_vpn();
            d.vpn_chet.contains("hk")
        };
        assert!(!doc("10", "10", "5m"), "lượt đầu chưa có gì để so");
        assert!(!doc("10", "10", "6m"), "không ai dùng thì không phải chết");
        assert!(doc("10", "900", "7m"));
        assert!(!doc("80", "990", "2s"));
        assert!(!doc("80", "1990", "1m"), "vừa bắt tay xong");
    }

    #[test]
    fn toc_do_tu_hai_mau_va_bo_dem_dat_lai() {
        let mut d = DuLieu::default();
        let t = Instant::now();
        let mut do_ = |rx: u64, sau: u64| {
            let h = Hang::from([("name", "e1".into()), ("rx-byte", rx.to_string()), ("tx-byte", "0".into())]);
            d.nguon.insert(Lenh::Cong, Nguon { hang: vec![h], ..Nguon::default() });
            d.tinh_toc_do(t + Duration::from_secs(sau));
            d.toc_do.get("e1").copied()
        };
        assert_eq!(do_(1_000_000, 0), None);
        assert_eq!(do_(2_250_000, 10), Some((1.0, 0.0)));
        assert_eq!(do_(5, 20), None);
        assert_eq!(do_(1_250_005, 30), Some((1.0, 0.0)));
    }
}
