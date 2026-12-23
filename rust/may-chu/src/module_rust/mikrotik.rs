//! mikrotik-routeros — máy trong mạng, cổng, tài nguyên, WireGuard và Kid Control đọc từ router MikroTik (bản Rust của
//! `modules/mikrotik-routeros`). CHỈ ĐỌC: xem [`super::routeros`].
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

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::net::{IpAddr, SocketAddr};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use serde_json::{Map, Value, json};
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::net::TcpStream;
use tokio::time::{timeout, timeout_at};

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

const NHOM_NHANH: [Lenh; 2] = [Lenh::Cong, Lenh::KidControl];
const NHOM_CHAM: [Lenh; 5] = [Lenh::TaiNguyen, Lenh::SucKhoe, Lenh::WireGuard, Lenh::Lease, Lenh::Host];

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
    dang_noi: BTreeSet<String>,
    thay_cuoi: BTreeMap<String, i64>,
    ghi_so: Option<Instant>,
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
    /// Mỗi lúc chỉ một lượt đọc router.
    luot: tokio::sync::Mutex<()>,
    /// Vân tay lạ vừa thấy lúc kiểm.
    la: Mutex<Option<VanTay>>,
}

struct MikroTik {
    id: String,
    tien_to: String,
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
    let cong = if ma_hoa == MaHoa::ChuTron { 8728 } else { 8729 };
    let nhanh = bc.so("chu_ky_nhanh_giay", 15, 10..=3600)?;
    let tep_so = bc.thu_muc.join("thay_lan_cuoi.json");
    let thay_cuoi = doc_so(&tep_so);
    Ok(Arc::new(MikroTik {
        id: bc.id.into(),
        tien_to: bc.tien_to.into(),
        r: Arc::new(Ruot {
            dia_chi: dia_chi_ip_nha(bc.chu("dia_chi"), cong, bc.cho_phep_loopback)?,
            tai_khoan: bc.chu("tai_khoan").into(),
            // Không cắt khoảng trắng: có thể là một phần của mật khẩu.
            mat_khau: bc.cau_hinh.get("mat_khau").and_then(Value::as_str).unwrap_or("").into(),
            ma_hoa,
            nhanh: Duration::from_secs(nhanh),
            cham: Duration::from_secs(bc.so("chu_ky_cham_giay", 120, 30..=3600)?.max(nhanh)),
            giu_giay: i64::try_from(bc.so("ngay_giu_may_vang", 14, 1..=365)?).unwrap_or(14) * NGAY,
            kid_control: bc.dung("bat_kid_control", true)?,
            tep_so,
            du_lieu: Mutex::new(DuLieu { thay_cuoi, ..DuLieu::default() }),
            luot: tokio::sync::Mutex::default(),
            la: Mutex::default(),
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

fn lam_tron(v: f64, so_le: i32) -> f64 {
    let m = 10_f64.powi(so_le);
    (v * m).round() / m
}

impl Ruot {
    fn khoa(&self) -> MutexGuard<'_, DuLieu> {
        self.du_lieu.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Nối, kiểm chứng chỉ rồi mới đăng nhập. `cai` là lượt cài do quản trị làm: chỉ lúc đó mới được tin chứng chỉ chưa ghim.
    async fn mo(&self, cai: bool) -> Result<(PhienRouter, Option<VanTay>), String> {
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
        timeout(HET_GIO_NOI, p.dang_nhap(&self.tai_khoan, &self.mat_khau)).await.unwrap_or(Err(LoiRos::Dut)).map_err(|e| match e {
            LoiRos::TuChoi(_) => "Router từ chối đăng nhập: kiểm lại tài khoản, mật khẩu và quyền «api» của nhóm người dùng.".to_string(),
            LoiRos::QuaCu => "RouterOS quá cũ (trước 6.43), cần nâng cấp.".into(),
            LoiRos::Dut | LoiRos::QuaLon => "Router ngắt kết nối khi đăng nhập.".into(),
        })?;
        Ok((p, vt))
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
        if can.is_empty() {
            return;
        }
        let han = tokio::time::Instant::now() + HET_GIO_LUOT;
        let mut hong = None;
        match self.mo(false).await {
            Err(e) => hong = Some(e),
            Ok((mut p, _)) => {
                while let Some(l) = can.first().copied() {
                    let kq = timeout_at(han, p.doc(l)).await.unwrap_or(Err(LoiRos::Dut));
                    let mut d = self.khoa();
                    let n = d.nguon.entry(l).or_default();
                    match kq {
                        Ok(hang) => {
                            *n = Nguon { luc: Some(unix_now_secs()), hang, khong_co: false, loi: None };
                            if l == Lenh::Cong {
                                d.tinh_toc_do(Instant::now());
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
            }
        }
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
            if hong.is_none() {
                let ghi = d.cap_nhat_so(unix_now_secs(), nay);
                drop(d);
                if let Some(tho) = ghi {
                    self.luu_so(&tho);
                }
            }
        }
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
        let viec = tokio::spawn(async move {
            let _luot = r.luot.lock().await;
            r.doc().await;
        });
        let _ = timeout(CHO_LUOT_DOC, viec).await;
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
            "interface": mot(Lenh::Cong), "kid_control": mot(Lenh::KidControl), "resource": mot(Lenh::TaiNguyen),
            "health": mot(Lenh::SucKhoe), "wireguard": mot(Lenh::WireGuard), "lease": mot(Lenh::Lease), "host": mot(Lenh::Host),
        })
    }
}

impl DuLieu {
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
                vang.push((mac, giay(chu(h, "last-seen")).and_then(|g| i64::try_from(g).ok())));
            }
        }
        let so_cu = self.thay_cuoi.len();
        for (mac, truoc) in vang {
            match truoc {
                Some(g) => drop(self.thay_cuoi.insert(mac, nay.saturating_sub(g))),
                None => drop(self.thay_cuoi.entry(mac).or_insert(nay)),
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
        let tb = json!({"id": id, "ten": m.ten, "loai": m.loai, "nhom": m.nhom, "thuoc_tinh": m.thuoc_tinh, "tinh_nang": [],
            "rui_ro_mac_dinh": "doc"});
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
                g.them(n, r.cham, Muc { ma: ma.into(), ten: ten.into(), loai: "cam_bien", nhom: "router", thuoc_tinh: json!({}), gia_tri, don_vi: Some(don_vi) });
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
            });
        }

        let n = nguon(Lenh::WireGuard);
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
                g.them(n, r.cham, Muc {
                    ma: format!("wg_{ma}_{duoi}"),
                    ten: format!("WireGuard {ten} ({nhan})"),
                    loai: "cam_bien",
                    nhom: "vpn",
                    thuoc_tinh: json!({"ten_peer": ten}),
                    gia_tri,
                    don_vi,
                });
            }
        }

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
                });
            }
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
        let nay = g.nay;
        let con = may.into_iter().filter(|(m, _)| d.thay_cuoi.get(m).is_none_or(|t| nay - t <= r.giu_giay));
        for (mac, (lease, host)) in con.take(TRAN_MAY) {
            let lay = |h: Option<&Hang>, k| h.map(|h| sach(chu(h, k), 40)).filter(|s| !s.is_empty());
            let tu_khai = lay(lease, "host-name");
            let noi = d.dang_noi.contains(&mac);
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
                }),
                gia_tri: json!(if noi { "len" } else { "xuong" }),
                don_vi: None,
            });
        }
        g.ra
    }
}

impl ModuleRust for MikroTik {
    fn kiem(&self) -> BoxFuture<'_, Result<Map<String, Value>, String>> {
        Box::pin(async move {
            let (mut p, vt) = self.r.mo(true).await?;
            timeout(HET_GIO_NOI, p.doc(Lenh::TaiNguyen)).await.unwrap_or(Err(LoiRos::Dut)).map_err(|e| match e {
                LoiRos::TuChoi(m) => format!("Đăng nhập được nhưng router không cho đọc: {m}. Tài khoản cần quyền «read» và «api»."),
                _ => "Đăng nhập được nhưng router không trả lời lệnh đọc.".to_string(),
            })?;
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
            match self.r.mo(false).await {
                Ok(_) => json!({"ok": true, "nguon": self.r.tinh_trang_nguon()}),
                Err(e) => json!({"ok": false, "loi": e, "nguon": self.r.tinh_trang_nguon()}),
            }
        })
    }

    fn thiet_bi(self: Arc<Self>) -> Option<Arc<dyn NguonThucThe>> {
        Some(self)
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

    fn thuc_hien(&self, _: String, _: String, _: Map<String, Value>) -> BoxFuture<'_, Result<Value, String>> {
        Box::pin(async { Ok(json!({"ok": false, "loi": "Module MikroTik chỉ đọc, không có hành động nào."})) })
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
