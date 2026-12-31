//! Kho tài khoản và phiên web dùng chung định dạng trên đĩa với máy chủ Python.

use std::fs::{self, DirBuilder, OpenOptions};
use std::io::{self, ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};

use base64::{Engine as _, engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD}};
use hmac::{Hmac, Mac};
use rand::{Rng, RngCore, rngs::OsRng};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use sha1::Sha1;
use tokio::sync::Semaphore;
use zeroize::Zeroizing;

use crate::cau_hinh::CauHinh;
use crate::crypto::{BoGiaiMaKhoaThat, TIEN_TO_MA_HOA, dong_goi_w2a1, so_bang_thoi_gian_hang};
use crate::kho::{duong_an_toan_trong_goc, giai_ma_tep_bi_mat, lay_khoa_chinh};
use crate::loi::LoiApi;
use crate::thoi_gian::{ghi_iso_utc_secs, parse_iso_utc_secs, unix_now_secs};
use crate::xac_thuc::KhoXacThuc;

pub use crate::crypto::bam_sha256;

const KHO_NGUOI_DUNG: &str = "nguoi_dung.json";
const KHO_PHIEN: &str = "phien_web.json";
const KHO_MA_THIET_LAP: &str = "ma_thiet_lap";
const KHO_ADMIN_KEY: &str = "admin_key";
const TOI_DA_PHIEN_MOI_NGUOI: usize = 5;
const BANG_MAT_KHAU: &[u8] = b"23456789abcdefghijkmnopqrstuvwxyzABCDEFGHJKLMNPQRSTUVWXYZ";
const BANG_BASE32: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";
const BANG_KHOI_PHUC: &[u8] = b"23456789abcdefghijkmnopqrstuvwxyz";
const BAM_GIA: &[u8] = b"mat_khau_gia_cho_thoi_gian_dong_nhat";

fn loi_kho_nguoi_dung() -> LoiApi {
    LoiApi::new(
        503,
        "Kho tài khoản người dùng không đọc được. Khôi phục tệp nguoi_dung.json từ bản sao lưu rồi thử lại; thiết lập lần đầu bị khoá để không ghi đè tài khoản hiện có.",
        Some("server_error"),
        Some("user_store_unreadable"),
    )
}

fn loi_kho_phien() -> LoiApi {
    LoiApi::new(
        503,
        "Kho phiên đăng nhập không đọc được. Khôi phục tệp phien_web.json hoặc xoá nó để đăng nhập lại.",
        Some("server_error"),
        Some("session_store_unreadable"),
    )
}

fn loi_kho_2fa() -> LoiApi {
    LoiApi::new(
        503,
        "Kho xác thực 2FA không đọc được. Khôi phục dữ liệu từ bản sao lưu.",
        Some("server_error"),
        Some("totp_store_unreadable"),
    )
}

fn loi_kho_admin() -> LoiApi {
    LoiApi::new(
        503,
        "Không đọc hoặc ghi được khoá quản trị.",
        Some("server_error"),
        Some("admin_key_unreadable"),
    )
}

fn loi_da_thiet_lap() -> LoiApi {
    LoiApi::new(
        409,
        "Hệ thống đã có tài khoản quản trị viên. Không thể thiết lập lại.",
        Some("invalid_request_error"),
        Some("already_setup"),
    )
}

fn loi_khong_co_nguoi_dung(id: &str) -> LoiApi {
    LoiApi::new(404, format!("Không tìm thấy người dùng có id {id:?}"), None, Some("user_not_found"))
}

fn loi_admin_cuoi(thong_diep: &str) -> LoiApi {
    LoiApi::new(409, thong_diep, Some("invalid_request_error"), Some("last_admin_invariant"))
}

fn loi_scrypt() -> LoiApi {
    LoiApi::new(500, "Không xử lý được mật khẩu.", Some("server_error"), Some("password_hash_error"))
}

pub fn la_dang_token(s: &str) -> bool {
    s.len() == 43 && s.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
}

fn ngau_nhien<const N: usize>() -> [u8; N] {
    let mut kq = [0; N];
    OsRng.fill_bytes(&mut kq);
    kq
}

pub fn sinh_token() -> String {
    URL_SAFE_NO_PAD.encode(&*Zeroizing::new(ngau_nhien::<32>()))
}

fn chon_ky_tu(bang: &[u8], so: usize) -> String {
    let mut rng = OsRng;
    (0..so).map(|_| char::from(bang[rng.gen_range(0..bang.len())])).collect()
}

pub fn sinh_mat_khau() -> String {
    chon_ky_tu(BANG_MAT_KHAU, 20)
}

pub fn sinh_id(tien_to: &str) -> String {
    let mut id = tien_to.to_string();
    for byte in ngau_nhien::<6>() {
        use std::fmt::Write as _;
        let _ = write!(id, "{byte:02x}");
    }
    id
}

pub fn sinh_ten_dang_nhap() -> String {
    format!("nd-{}", chon_ky_tu(BANG_BASE32, 6).to_ascii_lowercase())
}

pub fn kiem_ten_dang_nhap(s: &str) -> Result<String, LoiApi> {
    if s.len() > 64 {
        return Err(LoiApi::new(
            400,
            "Tên đăng nhập phải từ 3 đến 32 ký tự, chỉ gồm chữ thường, số, dấu chấm, gạch dưới hoặc gạch ngang [a-z0-9._-].",
            Some("invalid_request_error"),
            Some("invalid_username"),
        ));
    }
    let ten = s.trim().to_lowercase();
    if (3..=32).contains(&ten.len())
        && ten.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'.' | b'_' | b'-'))
    {
        return Ok(ten);
    }
    Err(LoiApi::new(
        400,
        "Tên đăng nhập phải từ 3 đến 32 ký tự, chỉ gồm chữ thường, số, dấu chấm, gạch dưới hoặc gạch ngang [a-z0-9._-].",
        Some("invalid_request_error"),
        Some("invalid_username"),
    ))
}

pub fn kiem_mat_khau_moi(mk: &str, ten: &str) -> Result<(), LoiApi> {
    if !(12..=128).contains(&mk.chars().count()) {
        return Err(LoiApi::new(
            400,
            "Mật khẩu phải từ 12 đến 128 ký tự.",
            Some("invalid_request_error"),
            Some("invalid_password"),
        ));
    }
    if !ten.is_empty() && mk.trim().to_lowercase() == ten.trim().to_lowercase() {
        return Err(LoiApi::new(
            400,
            "Mật khẩu không được trùng với tên đăng nhập.",
            Some("invalid_request_error"),
            Some("password_same_as_username"),
        ));
    }
    Ok(())
}

fn ghi_tep_moi(p: &Path, raw: &[u8]) -> io::Result<()> {
    let mut tuy_chon = OpenOptions::new();
    tuy_chon.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        tuy_chon.mode(0o600);
    }
    let mut tep = tuy_chon.open(p)?;
    let kq = tep.write_all(raw).and_then(|()| tep.sync_all());
    if kq.is_err() {
        drop(tep);
        let _ = fs::remove_file(p);
    }
    kq
}

pub(crate) fn tao_thu_muc_rieng(p: &Path) -> io::Result<()> {
    let mut tao = DirBuilder::new();
    tao.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        tao.mode(0o700);
    }
    tao.create(p)
}

pub fn ghi_nguyen_tu(p: &Path, raw: &[u8]) -> io::Result<()> {
    let cha = p.parent().ok_or_else(|| io::Error::new(ErrorKind::InvalidInput, "Thiếu thư mục cha"))?;
    tao_thu_muc_rieng(cha)?;
    let tam = cha.join(format!(".w2a-{}", sinh_token()));
    ghi_tep_moi(&tam, raw)?;
    if let Err(e) = fs::rename(&tam, p) {
        let _ = fs::remove_file(tam);
        return Err(e);
    }
    // Đồng bộ thư mục cha để giữ lần đổi tên sau mất điện.
    #[cfg(unix)]
    fs::File::open(cha)?.sync_all()?;
    Ok(())
}

pub(crate) fn doc_tep(p: &Path) -> io::Result<Option<Vec<u8>>> {
    match fs::symlink_metadata(p) {
        Ok(m) if m.is_file() => fs::read(p).map(Some),
        Ok(_) => Err(io::Error::new(ErrorKind::InvalidData, "Tệp kho không phải tệp thường")),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

pub(crate) fn xoa_tep(p: &Path) -> io::Result<()> {
    match fs::remove_file(p) {
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(()),
        kq => kq,
    }
}

fn bat_mac_dinh() -> bool {
    true
}

#[derive(Clone, Deserialize, Serialize)]
pub struct NguoiDung {
    pub id: String,
    #[serde(default)]
    pub ten_dang_nhap: String,
    #[serde(default)]
    pub vai: String,
    #[serde(default)]
    pub bam_mat_khau: String,
    #[serde(default)]
    pub tao_luc: String,
    #[serde(default = "bat_mac_dinh")]
    pub bat: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pham_vi_toi_da: Option<Vec<String>>,
    #[serde(flatten)]
    them: Map<String, Value>,
}

impl NguoiDung {
    pub fn moi(ten_dang_nhap: String, vai: String, bam_mat_khau: String, pham_vi_toi_da: Vec<String>) -> Self {
        Self {
            id: sinh_id("nd_"),
            ten_dang_nhap,
            vai,
            bam_mat_khau,
            tao_luc: ghi_iso_utc_secs(unix_now_secs()),
            bat: true,
            pham_vi_toi_da: Some(pham_vi_toi_da),
            them: Map::new(),
        }
    }

    pub fn pham_vi_toi_da_hien_thi(&self) -> Vec<String> {
        // Cùng một hàm tính trần cho hiển thị và xét quyền: admin luôn là ["*"],
        // kể cả khi trường đã lưu còn giữ trần cũ từ trước lúc nâng quyền.
        self.tran_pham_vi()
    }

    pub fn sach(&self) -> Value {
        json!({
            "id": self.id,
            "ten_dang_nhap": self.ten_dang_nhap,
            "vai": self.vai,
            "bat": self.bat,
            "pham_vi_toi_da": self.pham_vi_toi_da_hien_thi(),
            "tao_luc": self.tao_luc,
        })
    }

    pub fn tran_pham_vi(&self) -> Vec<String> {
        if self.vai == "admin" {
            vec!["*".into()]
        } else {
            self.pham_vi_toi_da.clone().unwrap_or_default()
        }
    }

    fn admin_bat(&self) -> bool {
        self.vai == "admin" && self.bat
    }
}

#[derive(Default, Deserialize, Serialize)]
struct TepNguoiDung {
    nguoi_dung: Vec<NguoiDung>,
    #[serde(flatten)]
    them: Map<String, Value>,
}

#[derive(Clone, Deserialize, Serialize)]
pub struct PhienWeb {
    pub bam: String,
    #[serde(default)]
    pub nguoi_dung_id: String,
    #[serde(default)]
    pub csrf: String,
    #[serde(default)]
    tao_luc: String,
    #[serde(default)]
    dung_cuoi: String,
    #[serde(default)]
    het_han_tuyet_doi: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    xac_nhan_lai_luc: Option<String>,
    #[serde(flatten)]
    them: Map<String, Value>,
}

impl PhienWeb {
    pub fn da_xac_nhan_lai(&self, cua_so_giay: i64) -> bool {
        let now = unix_now_secs();
        self.xac_nhan_lai_luc.as_deref().and_then(parse_iso_utc_secs)
            .is_some_and(|moc| moc <= now.saturating_add(60) && now.saturating_sub(moc) <= cua_so_giay)
    }

    fn con_han(&self, now: i64, ranh_gio: i64) -> bool {
        let ranh_giay = ranh_gio.saturating_mul(3600);
        parse_iso_utc_secs(&self.het_han_tuyet_doi).is_some_and(|moc| now <= moc)
            && parse_iso_utc_secs(&self.dung_cuoi).is_some_and(|moc| now.saturating_sub(moc) <= ranh_giay)
            && la_dang_token(&self.csrf)
            && !self.nguoi_dung_id.is_empty()
    }
}

#[derive(Default, Deserialize, Serialize)]
struct TepPhien {
    phien: Vec<PhienWeb>,
    #[serde(flatten)]
    them: Map<String, Value>,
}

#[cfg(test)]
std::thread_local! {
    pub(crate) static THU_KHOA_PHIEN: std::cell::Cell<Option<Box<dyn FnOnce(&Path)>>> =
        const { std::cell::Cell::new(None) };
}

/// Bí mật 2FA chờ xác nhận chỉ sống mười phút kể từ lúc bắt đầu thiết lập.
pub(crate) fn cho_2fa_con_han(tao_luc: f64, now: i64) -> bool {
    tao_luc.is_finite() && tao_luc <= now as f64 + 60.0 && now as f64 - tao_luc <= 600.0
}

/// Khoá ghi của kho web: khoá trong tiến trình kèm khoá tệp liên tiến trình, để
/// máy chủ và công cụ khôi phục không đọc–sửa–ghi đè nhau (phiên vừa đăng xuất
/// không sống lại vì bản kho cũ bị ghi đè sau).
struct KhoaGhi {
    trong: Mutex<()>,
    duong_khoa: PathBuf,
}

struct GiuKhoaGhi<'a> {
    _trong: MutexGuard<'a, ()>,
    _tep: fs::File,
}

impl KhoaGhi {
    fn lock(&self) -> io::Result<GiuKhoaGhi<'_>> {
        let trong = self
            .trong
            .lock()
            .map_err(|_| io::Error::other("Khoá ghi kho web đã hỏng"))?;
        if let Some(cha) = self.duong_khoa.parent() {
            tao_thu_muc_rieng(cha)?;
        }
        let mut tuy_chon = OpenOptions::new();
        tuy_chon.read(true).write(true).create(true).truncate(false);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            tuy_chon.mode(0o600);
        }
        let tep = tuy_chon.open(&self.duong_khoa)?;
        tep.lock()?;
        Ok(GiuKhoaGhi { _trong: trong, _tep: tep })
    }
}

pub struct KhoWeb {
    cau_hinh: Arc<CauHinh>,
    khoa_ghi: KhoaGhi,
    slot_scrypt: Arc<Semaphore>,
    hang_cho_scrypt: Arc<Semaphore>,
}

impl KhoWeb {
    pub fn moi(cau_hinh: Arc<CauHinh>) -> Self {
        let cho = cau_hinh.xac_thuc_web.hang_cho_scrypt.min(Semaphore::MAX_PERMITS);
        let duong_khoa = cau_hinh.data_dir.join(".khoa-kho-web.lock");
        Self {
            cau_hinh,
            khoa_ghi: KhoaGhi { trong: Mutex::new(()), duong_khoa },
            slot_scrypt: Arc::new(Semaphore::new(2)),
            hang_cho_scrypt: Arc::new(Semaphore::new(cho)),
        }
    }

    pub fn stepup_cua_so_giay(&self) -> i64 {
        self.cau_hinh.xac_thuc_web.stepup_giay
    }

    pub(crate) fn lay_hoac_tao_khoa_van_tay(&self) -> Option<Zeroizing<[u8; 32]>> {
        let p = duong_an_toan_trong_goc(&self.cau_hinh.data_dir, "bi_mat/khoa_van_tay").ok()?;
        if let Ok(Some(raw)) = doc_tep(&p)
            && raw.len() == 32
        {
            let mut key = Zeroizing::new([0_u8; 32]);
            key.copy_from_slice(&raw);
            return Some(key);
        }
        let cha = p.parent()?;
        tao_thu_muc_rieng(cha).ok()?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(cha, fs::Permissions::from_mode(0o700));
        }
        let moi = Zeroizing::new(ngau_nhien::<32>());
        match ghi_tep_moi(&p, &*moi) {
            Ok(()) => Some(moi),
            Err(e) if e.kind() == ErrorKind::AlreadyExists => {
                let raw = doc_tep(&p).ok()??;
                if raw.len() != 32 {
                    return None;
                }
                let mut key = Zeroizing::new([0_u8; 32]);
                key.copy_from_slice(&raw);
                Some(key)
            }
            Err(_) => {
                tracing::warn!("Không tạo được khoá vân tay nội bộ trong bi_mat/khoa_van_tay.");
                None
            }
        }
    }

    fn duong(&self, ten: &str, loi: fn() -> LoiApi) -> Result<PathBuf, LoiApi> {
        duong_an_toan_trong_goc(&self.cau_hinh.data_dir, ten).map_err(|_| loi())
    }

    fn doc_json<T: for<'a> Deserialize<'a> + Default>(&self, ten: &str, loi: fn() -> LoiApi) -> Result<T, LoiApi> {
        let p = self.duong(ten, loi)?;
        match doc_tep(&p).map_err(|_| loi())?.map(Zeroizing::new) {
            Some(raw) => serde_json::from_slice(&raw).map_err(|_| loi()),
            None => Ok(T::default()),
        }
    }

    fn ghi_json<T: Serialize>(&self, ten: &str, dl: &T, loi: fn() -> LoiApi) -> Result<(), LoiApi> {
        let p = self.duong(ten, loi)?;
        let raw = Zeroizing::new(serde_json::to_vec_pretty(dl).map_err(|_| loi())?);
        ghi_nguyen_tu(&p, &raw).map_err(|_| loi())
    }

    pub fn nguoi_dung(&self) -> Result<Vec<NguoiDung>, LoiApi> {
        let kho: TepNguoiDung = self.doc_json(KHO_NGUOI_DUNG, loi_kho_nguoi_dung)?;
        Ok(kho.nguoi_dung)
    }

    pub fn tim_ten(&self, ten: &str) -> Result<Option<NguoiDung>, LoiApi> {
        let ten = ten.trim().to_lowercase();
        if ten.is_empty() {
            return Ok(None);
        }
        Ok(self.nguoi_dung()?.into_iter().find(|u| u.ten_dang_nhap.to_lowercase() == ten))
    }

    pub fn tim_id(&self, id: &str) -> Result<Option<NguoiDung>, LoiApi> {
        if id.is_empty() {
            return Ok(None);
        }
        Ok(self.nguoi_dung()?.into_iter().find(|u| u.id == id))
    }

    pub fn co_admin(&self) -> bool {
        self.nguoi_dung().map_or(true, |ds| ds.iter().any(NguoiDung::admin_bat))
    }

    pub fn tao_nguoi_dung(&self, u: NguoiDung, chi_khi_chua_co_admin: bool) -> Result<(), LoiApi> {
        let _giu = self.khoa_ghi.lock().map_err(|_| loi_kho_nguoi_dung())?;
        let mut kho: TepNguoiDung = self.doc_json(KHO_NGUOI_DUNG, loi_kho_nguoi_dung)?;
        if chi_khi_chua_co_admin && kho.nguoi_dung.iter().any(NguoiDung::admin_bat) {
            return Err(loi_da_thiet_lap());
        }
        if kho.nguoi_dung.iter().any(|cu| cu.ten_dang_nhap.to_lowercase() == u.ten_dang_nhap) {
            return Err(LoiApi::new(
                400, format!("Tên đăng nhập «{}» đã tồn tại.", u.ten_dang_nhap), None, Some("username_taken"),
            ));
        }
        if kho.nguoi_dung.iter().any(|cu| cu.id == u.id) {
            return Err(loi_kho_nguoi_dung());
        }
        kho.nguoi_dung.push(u);
        self.ghi_json(KHO_NGUOI_DUNG, &kho, loi_kho_nguoi_dung)
    }

    pub fn sua_nguoi_dung(&self, id: &str, vai: Option<&str>, bat: Option<bool>, tran: Option<Vec<String>>) -> Result<NguoiDung, LoiApi> {
        let _giu = self.khoa_ghi.lock().map_err(|_| loi_kho_nguoi_dung())?;
        let mut kho: TepNguoiDung = self.doc_json(KHO_NGUOI_DUNG, loi_kho_nguoi_dung)?;
        let so_admin = kho.nguoi_dung.iter().filter(|u| u.admin_bat()).count();
        let u = kho.nguoi_dung.iter_mut().find(|u| u.id == id).ok_or_else(|| loi_khong_co_nguoi_dung(id))?;
        if u.admin_bat() && so_admin <= 1 && (bat == Some(false) || vai.is_some_and(|v| v != "admin")) {
            return Err(loi_admin_cuoi("Không thể tắt hoặc hạ quyền của tài khoản admin cuối cùng."));
        }
        if let Some(v) = vai {
            if u.vai == "admin" && v == "user" && tran.is_none() {
                u.pham_vi_toi_da = Some(vec!["chat".into()]);
            }
            u.vai = v.into();
        }
        if let Some(b) = bat {
            u.bat = b;
        }
        if let Some(pv) = tran {
            u.pham_vi_toi_da = Some(pv);
        }
        let u = u.clone();
        self.ghi_json(KHO_NGUOI_DUNG, &kho, loi_kho_nguoi_dung)?;
        Ok(u)
    }

    pub fn dat_bam_mat_khau(&self, id: &str, bam_moi: String, bam_cu: Option<&str>) -> Result<NguoiDung, LoiApi> {
        let _giu = self.khoa_ghi.lock().map_err(|_| loi_kho_nguoi_dung())?;
        let mut kho: TepNguoiDung = self.doc_json(KHO_NGUOI_DUNG, loi_kho_nguoi_dung)?;
        let u = kho.nguoi_dung.iter_mut().find(|u| u.id == id).ok_or_else(|| loi_khong_co_nguoi_dung(id))?;
        if bam_cu.is_some_and(|cu| !so_bang_thoi_gian_hang(cu.as_bytes(), u.bam_mat_khau.as_bytes())) {
            return Err(LoiApi::new(
                409, "Mật khẩu vừa được thay đổi ở nơi khác. Tải lại trang rồi thử lại.",
                Some("invalid_request_error"), Some("password_changed_concurrently"),
            ));
        }
        u.bam_mat_khau = bam_moi;
        let u = u.clone();
        self.ghi_json(KHO_NGUOI_DUNG, &kho, loi_kho_nguoi_dung)?;
        Ok(u)
    }

    pub fn xoa_nguoi_dung(&self, id: &str) -> Result<(), LoiApi> {
        let _giu = self.khoa_ghi.lock().map_err(|_| loi_kho_nguoi_dung())?;
        let mut kho: TepNguoiDung = self.doc_json(KHO_NGUOI_DUNG, loi_kho_nguoi_dung)?;
        let idx = kho.nguoi_dung.iter().position(|u| u.id == id).ok_or_else(|| loi_khong_co_nguoi_dung(id))?;
        if kho.nguoi_dung[idx].admin_bat() && kho.nguoi_dung.iter().filter(|u| u.admin_bat()).count() <= 1 {
            return Err(loi_admin_cuoi("Không thể xoá tài khoản admin cuối cùng."));
        }
        kho.nguoi_dung.remove(idx);
        self.ghi_json(KHO_NGUOI_DUNG, &kho, loi_kho_nguoi_dung)
    }

    pub fn doc_ma_thiet_lap(&self) -> Result<Option<String>, LoiApi> {
        let p = self.duong(KHO_MA_THIET_LAP, loi_kho_nguoi_dung)?;
        doc_tep(&p).map_err(|_| loi_kho_nguoi_dung())?
            .map(|raw| String::from_utf8(raw).map(|s| s.trim().to_string()).map_err(|_| loi_kho_nguoi_dung()))
            .transpose()
            .map(|ma| ma.filter(|s| !s.is_empty()))
    }

    pub fn xoa_ma_thiet_lap(&self) -> Result<(), LoiApi> {
        let p = self.duong(KHO_MA_THIET_LAP, loi_kho_nguoi_dung)?;
        xoa_tep(&p).map_err(|_| loi_kho_nguoi_dung())
    }

    pub fn khoi_tao_thiet_lap(&self) -> Result<(), LoiApi> {
        let _giu = self.khoa_ghi.lock().map_err(|_| loi_kho_nguoi_dung())?;
        if self.nguoi_dung()?.iter().any(NguoiDung::admin_bat) {
            return self.xoa_ma_thiet_lap();
        }
        let p = self.duong(KHO_MA_THIET_LAP, loi_kho_nguoi_dung)?;
        let da_co = doc_tep(&p).map_err(|_| loi_kho_nguoi_dung())?;
        // Chỉ coi là đã có mã khi đọc được nội dung hợp lệ; tệp rỗng/hỏng còn lại
        // sau một lần ngắt giữa chừng phải được tạo lại, không báo thành công suông.
        if da_co
            .as_deref()
            .is_some_and(|raw| std::str::from_utf8(raw).is_ok_and(|s| !s.trim().is_empty()))
        {
            return Ok(());
        }
        tao_thu_muc_rieng(&self.cau_hinh.data_dir).map_err(|_| loi_kho_nguoi_dung())?;
        let ma = Zeroizing::new(format!("{}\n", sinh_mat_khau()));
        let kq = if da_co.is_some() {
            ghi_nguyen_tu(&p, ma.as_bytes())
        } else {
            ghi_tep_moi(&p, ma.as_bytes())
        };
        match kq {
            Ok(()) => {
                tracing::warn!(tep = %KHO_MA_THIET_LAP, "Cần thiết lập tài khoản quản trị lần đầu. Mã nằm trong thư mục dữ liệu.");
                Ok(())
            }
            Err(e) if e.kind() == ErrorKind::AlreadyExists && da_co.is_none() => Ok(()),
            Err(_) => Err(loi_kho_nguoi_dung()),
        }
    }

    pub fn khoi_tao_admin_key(&self, kho_xac_thuc: &KhoXacThuc) -> Result<(), LoiApi> {
        let khoa_chinh = lay_khoa_chinh(&self.cau_hinh).map_err(|_| loi_kho_admin())?.map(Zeroizing::new);
        if self.cau_hinh.admin_key.is_some() {
            return Ok(());
        }
        let _giu = self.khoa_ghi.lock().map_err(|_| loi_kho_admin())?;
        let p = self.duong(KHO_ADMIN_KEY, loi_kho_admin)?;
        let raw = doc_tep(&p).map_err(|_| loi_kho_admin())?.map(Zeroizing::new);
        if let Some(raw) = raw {
            if raw.starts_with(TIEN_TO_MA_HOA) {
                let ro = Zeroizing::new(giai_ma_tep_bi_mat(&p, &raw, &self.cau_hinh, &BoGiaiMaKhoaThat)
                    .map_err(|_| loi_kho_admin())?);
                kiem_admin_key(&ro)?;
            } else {
                let ro = kiem_admin_key(&raw)?;
                if let Some(khoa_chinh) = khoa_chinh {
                    let ban_ma = dong_goi_w2a1(ro.as_bytes(), KHO_ADMIN_KEY.as_bytes(), &khoa_chinh)
                        .map_err(|_| loi_kho_admin())?;
                    if ghi_nguyen_tu(&p, &ban_ma).is_err() {
                        tracing::warn!("Không di trú được tệp admin_key sang dạng mã hoá.");
                        kho_xac_thuc.chap_nhan_admin_ro_khi_di_tru_loi(&p, &raw)
                            .map_err(|_| loi_kho_admin())?;
                    }
                }
            }
            return Ok(());
        }
        tao_thu_muc_rieng(&self.cau_hinh.data_dir).map_err(|_| loi_kho_admin())?;
        let token = Zeroizing::new(sinh_token());
        let raw = Zeroizing::new(match khoa_chinh {
            Some(khoa_chinh) => dong_goi_w2a1(token.as_bytes(), KHO_ADMIN_KEY.as_bytes(), &khoa_chinh)
                .map_err(|_| loi_kho_admin())?,
            None => format!("{token_ref}\n", token_ref = token.as_str()).into_bytes(),
        });
        match ghi_tep_moi(&p, &raw) {
            Ok(()) => {
                tracing::warn!(tep = %KHO_ADMIN_KEY, "Đã sinh khoá quản trị lần đầu trong thư mục dữ liệu.");
                Ok(())
            }
            Err(e) if e.kind() == ErrorKind::AlreadyExists => Ok(()),
            Err(_) => Err(loi_kho_admin()),
        }
    }

    pub fn kiem_tra_kho_phien(&self) -> Result<(), LoiApi> {
        let _: TepPhien = self.doc_json(KHO_PHIEN, loi_kho_phien)?;
        Ok(())
    }

    pub fn tao_phien(&self, id: &str) -> Result<(PhienWeb, String), LoiApi> {
        let _giu = self.khoa_ghi.lock().map_err(|_| loi_kho_phien())?;
        self.tao_phien_da_khoa(id)
    }

    /// Kiểm lại mật khẩu và vai sau bước băm chậm, trong cùng khoá với lúc cấp phiên.
    pub fn tao_phien_cho_nguoi_dung(&self, u: &NguoiDung) -> Result<Option<(PhienWeb, String)>, LoiApi> {
        let _giu = self.khoa_ghi.lock().map_err(|_| loi_kho_phien())?;
        if !self.tim_id(&u.id)?.is_some_and(|cu| {
            cu.bat && cu.vai == u.vai
                && so_bang_thoi_gian_hang(cu.bam_mat_khau.as_bytes(), u.bam_mat_khau.as_bytes())
        }) {
            return Ok(None);
        }
        self.tao_phien_da_khoa(&u.id).map(Some)
    }

    fn tao_phien_da_khoa(&self, id: &str) -> Result<(PhienWeb, String), LoiApi> {
        let mut kho: TepPhien = self.doc_json(KHO_PHIEN, loi_kho_phien)?;
        let now = unix_now_secs();
        let toi_da_ngay = self.cau_hinh.xac_thuc_web.phien_toi_da_ngay;
        let het_han = now.saturating_add(toi_da_ngay.saturating_mul(86_400));
        let token = sinh_token();
        let phien = PhienWeb {
            bam: bam_sha256(token.as_bytes()),
            nguoi_dung_id: id.to_string(),
            csrf: sinh_token(),
            tao_luc: ghi_iso_utc_secs(now),
            dung_cuoi: ghi_iso_utc_secs(now),
            het_han_tuyet_doi: ghi_iso_utc_secs(het_han),
            xac_nhan_lai_luc: None,
            them: Map::new(),
        };
        let mut cac_phien: Vec<_> = kho.phien.iter().enumerate().filter(|(_, p)| p.nguoi_dung_id == id).collect();
        if cac_phien.len() >= TOI_DA_PHIEN_MOI_NGUOI {
            cac_phien.sort_by(|(_, a), (_, b)| a.dung_cuoi.cmp(&b.dung_cuoi));
            let so_bo = cac_phien.len() - TOI_DA_PHIEN_MOI_NGUOI + 1;
            let mut chi_so: Vec<usize> = cac_phien.into_iter().take(so_bo).map(|(i, _)| i).collect();
            chi_so.sort_unstable_by(|a, b| b.cmp(a));
            for i in chi_so {
                kho.phien.remove(i);
            }
        }
        kho.phien.push(phien.clone());
        self.ghi_json(KHO_PHIEN, &kho, loi_kho_phien)?;
        Ok((phien, token))
    }

    pub fn xac_thuc_phien(&self, token: &str) -> Result<Option<PhienWeb>, LoiApi> {
        if !la_dang_token(token) {
            return Ok(None);
        }
        let bam = bam_sha256(token.as_bytes());
        let _giu = self.khoa_ghi.lock().map_err(|_| loi_kho_phien())?;
        // Kho phiên hỏng là sự cố kho, không phải phiên không hợp lệ: truyền lỗi ra.
        let mut kho: TepPhien = self.doc_json(KHO_PHIEN, loi_kho_phien)?;
        let Some(i) = kho.phien.iter().position(|p| so_bang_thoi_gian_hang(p.bam.as_bytes(), bam.as_bytes())) else {
            return Ok(None);
        };
        let now = unix_now_secs();
        // Tài khoản đã tắt hoặc đã xoá thì phiên cũ không còn hiệu lực và bị thu hồi ngay.
        let nguoi_dung_id = kho.phien[i].nguoi_dung_id.clone();
        if !self.tim_id(&nguoi_dung_id)?.is_some_and(|u| u.bat) {
            kho.phien.remove(i);
            self.ghi_json(KHO_PHIEN, &kho, loi_kho_phien)?;
            return Ok(None);
        }
        let p = &mut kho.phien[i];
        if !p.con_han(now, self.cau_hinh.xac_thuc_web.phien_ranh_gio) {
            kho.phien.remove(i);
            self.ghi_json(KHO_PHIEN, &kho, loi_kho_phien)?;
            return Ok(None);
        }
        if parse_iso_utc_secs(&p.dung_cuoi).is_some_and(|moc| now.saturating_sub(moc) >= 60) {
            p.dung_cuoi = ghi_iso_utc_secs(now);
            let p = p.clone();
            self.ghi_json(KHO_PHIEN, &kho, loi_kho_phien)?;
            return Ok(Some(p));
        }
        Ok(Some(p.clone()))
    }

    pub fn thu_hoi_phien(&self, bam: &str) -> Result<bool, LoiApi> {
        self.loc_phien(|p| !so_bang_thoi_gian_hang(p.bam.as_bytes(), bam.as_bytes())).map(|n| n != 0)
    }

    pub fn thu_hoi_phien_nguoi_dung(&self, id: &str, tru_bam: Option<&str>) -> Result<usize, LoiApi> {
        self.loc_phien(|p| p.nguoi_dung_id != id || tru_bam.is_some_and(|bam| {
            so_bang_thoi_gian_hang(p.bam.as_bytes(), bam.as_bytes())
        }))
    }

    fn loc_phien(&self, giu: impl Fn(&PhienWeb) -> bool) -> Result<usize, LoiApi> {
        let _giu = self.khoa_ghi.lock().map_err(|_| loi_kho_phien())?;
        let mut kho: TepPhien = self.doc_json(KHO_PHIEN, loi_kho_phien)?;
        let truoc = kho.phien.len();
        kho.phien.retain(giu);
        let da_xoa = truoc - kho.phien.len();
        if da_xoa != 0 {
            // Thử khoá liên tiến trình sau khi lọc, trước khi ghi.
            #[cfg(test)]
            if let Some(thu) = THU_KHOA_PHIEN.take() {
                thu(&self.khoa_ghi.duong_khoa);
            }
            self.ghi_json(KHO_PHIEN, &kho, loi_kho_phien)?;
        }
        Ok(da_xoa)
    }

    pub fn xac_nhan_lai_phien(&self, bam: &str) -> Result<bool, LoiApi> {
        let _giu = self.khoa_ghi.lock().map_err(|_| loi_kho_phien())?;
        let mut kho: TepPhien = self.doc_json(KHO_PHIEN, loi_kho_phien)?;
        let Some(p) = kho.phien.iter_mut().find(|p| so_bang_thoi_gian_hang(p.bam.as_bytes(), bam.as_bytes())) else {
            return Ok(false);
        };
        let now = unix_now_secs();
        if !p.con_han(now, self.cau_hinh.xac_thuc_web.phien_ranh_gio) {
            return Ok(false);
        }
        p.xac_nhan_lai_luc = Some(ghi_iso_utc_secs(now));
        self.ghi_json(KHO_PHIEN, &kho, || LoiApi::new(
            503, "Kho phiên đăng nhập gặp sự cố khi lưu dữ liệu xác nhận lại.",
            Some("server_error"), Some("session_store_write_error"),
        ))?;
        Ok(true)
    }

    async fn chay_scrypt<T, F>(&self, f: F) -> Result<T, LoiApi>
    where
        T: Send + 'static,
        F: FnOnce() -> Result<T, LoiApi> + Send + 'static,
    {
        let hang_cho = self.hang_cho_scrypt.clone().try_acquire_owned().map_err(|_| {
            LoiApi::new(
                429, "Hàng chờ xác thực quá tải. Vui lòng thử lại sau.",
                Some("rate_limit_error"), Some("rate_limit_exceeded"),
            ).voi_tieu_de("Retry-After", "1")
        })?;
        let slot = self.slot_scrypt.clone().acquire_owned().await.map_err(|_| loi_scrypt())?;
        tokio::task::spawn_blocking(move || {
            let (_hang_cho, _slot) = (hang_cho, slot);
            f()
        }).await.map_err(|_| loi_scrypt())?
    }

    pub async fn bam_mat_khau(&self, mat_khau: String) -> Result<String, LoiApi> {
        let mk = Zeroizing::new(mat_khau);
        self.chay_scrypt(move || {
            let muoi = ngau_nhien::<16>();
            let bam = tinh_scrypt(mk.as_bytes(), &muoi)?;
            Ok(format!("scrypt$14$8$1${}${}", STANDARD.encode(muoi), STANDARD.encode(&*bam)))
        }).await
    }

    pub async fn kiem_mat_khau(&self, mat_khau: String, bam: Option<String>) -> Result<bool, LoiApi> {
        let mk = Zeroizing::new(mat_khau);
        self.chay_scrypt(move || {
            if mk.chars().count() <= 128
                && let Some(bam) = bam.as_deref()
                && let Some((dau, cuoi)) = bam.strip_prefix("scrypt$14$8$1$").and_then(|s| s.split_once('$'))
                && let (Ok(muoi), Ok(mong_doi)) = (STANDARD.decode(dau), STANDARD.decode(cuoi))
                && muoi.len() == 16 && mong_doi.len() == 32
            {
                let kq = tinh_scrypt(mk.as_bytes(), &muoi)?;
                return Ok(so_bang_thoi_gian_hang(&*kq, &mong_doi));
            }
            tinh_scrypt(BAM_GIA, &[0u8; 16])?;
            Ok(false)
        }).await
    }

    fn duong_2fa(&self, id: &str) -> Result<PathBuf, LoiApi> {
        if id.is_empty() || id.len() > 64 || !id.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_')) {
            return Err(loi_kho_2fa());
        }
        self.duong(&format!("bi_mat/2fa/u_{id}.json"), loi_kho_2fa)
    }

    fn doc_2fa(&self, id: &str) -> Result<Tep2Fa, LoiApi> {
        let p = self.duong_2fa(id)?;
        let Some(raw) = doc_tep(&p).map_err(|_| loi_kho_2fa())? else {
            return Ok(Tep2Fa::default());
        };
        let raw = Zeroizing::new(raw);
        let ro = Zeroizing::new(
            giai_ma_tep_bi_mat(&p, &raw, &self.cau_hinh, &BoGiaiMaKhoaThat).map_err(|_| loi_kho_2fa())?,
        );
        let kq: Tep2Fa = serde_json::from_slice(&ro).map_err(|_| loi_kho_2fa())?;
        if kq.bat && (kq.bi_mat.as_deref().and_then(giai_base32).is_none()
            || !kq.moc_buoc_cuoi.is_some_and(|moc| moc >= -1)
            || !kq.ma_khoi_phuc_bam.as_ref().is_some_and(|cac_bam| cac_bam.iter().all(|bam| {
                bam.len() == 64 && bam.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
            })))
        {
            return Err(loi_kho_2fa());
        }
        Ok(kq)
    }

    fn ghi_2fa(&self, id: &str, dl: &Tep2Fa) -> Result<(), LoiApi> {
        let p = self.duong_2fa(id)?;
        let cha = p.parent().ok_or_else(loi_kho_2fa)?;
        let raw = Zeroizing::new(serde_json::to_vec_pretty(dl).map_err(|_| loi_kho_2fa())?);
        tao_thu_muc_rieng(cha).map_err(|_| loi_kho_2fa())?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let bi_mat = cha.parent().ok_or_else(loi_kho_2fa)?;
            for duong in [bi_mat, cha] {
                fs::set_permissions(duong, fs::Permissions::from_mode(0o700)).map_err(|_| loi_kho_2fa())?;
            }
        }
        if let Some(khoa) = lay_khoa_chinh(&self.cau_hinh).map_err(|_| loi_kho_2fa())?.map(Zeroizing::new) {
            let aad = crate::kho::tinh_aad(&p, &self.cau_hinh.data_dir).map_err(|_| loi_kho_2fa())?;
            let ma_hoa = dong_goi_w2a1(&raw, aad.as_bytes(), &khoa).map_err(|_| loi_kho_2fa())?;
            return ghi_nguyen_tu(&p, &ma_hoa).map_err(|_| loi_kho_2fa());
        }
        ghi_nguyen_tu(&p, &raw).map_err(|_| loi_kho_2fa())
    }

    pub fn trang_thai_2fa(&self, id: &str) -> Result<(bool, usize), LoiApi> {
        let dl = self.doc_2fa(id)?;
        Ok((dl.bat, dl.ma_khoi_phuc_bam.as_ref().map_or(0, Vec::len)))
    }

    pub fn bat_dau_2fa(&self, id: &str, ten: &str) -> Result<(String, String), LoiApi> {
        let _giu = self.khoa_ghi.lock().map_err(|_| loi_kho_2fa())?;
        let mut dl = self.doc_2fa(id)?;
        if dl.bat {
            return Err(LoiApi::new(409, "Tài khoản đã kích hoạt 2FA.", None, Some("totp_already_active")));
        }
        let bi_mat = ma_base32(&*Zeroizing::new(ngau_nhien::<20>()));
        dl.cho_xac_nhan = Some(ChoXacNhan2Fa { bi_mat: bi_mat.clone(), tao_luc: unix_now_secs() as f64 });
        self.ghi_2fa(id, &dl)?;
        let ten = ma_hoa_nhan_uri(ten);
        let uri = format!("otpauth://totp/web2api:{ten}?secret={bi_mat}&issuer=web2api&algorithm=SHA1&digits=6&period=30");
        Ok((bi_mat, uri))
    }

    pub fn xac_nhan_2fa(&self, id: &str, ma: &str) -> Result<Option<Vec<String>>, LoiApi> {
        let _giu = self.khoa_ghi.lock().map_err(|_| loi_kho_2fa())?;
        let mut dl = self.doc_2fa(id)?;
        if dl.bat {
            return Ok(None);
        }
        let Some(cho) = dl.cho_xac_nhan.take() else {
            return Ok(None);
        };
        let now = unix_now_secs();
        if !cho_2fa_con_han(cho.tao_luc, now) {
            // Hết hạn thiết lập: xoá hẳn bản ghi chờ (đã lấy ra khỏi `dl`) rồi mới từ chối.
            self.ghi_2fa(id, &dl)?;
            return Ok(None);
        }
        let Some(moc) = kiem_totp(&cho.bi_mat, ma, -1, now) else {
            return Ok(None);
        };
        let (ma_tho, ma_bam) = sinh_ma_khoi_phuc();
        dl.bat = true;
        dl.bi_mat = Some(cho.bi_mat.clone());
        dl.moc_buoc_cuoi = Some(moc);
        dl.ma_khoi_phuc_bam = Some(ma_bam);
        dl.kich_hoat_luc = Some(ghi_iso_utc_secs(unix_now_secs()));
        self.ghi_2fa(id, &dl)?;
        Ok(Some(ma_tho))
    }

    /// Đường khôi phục của quản trị có thể xoá bản ghi hỏng mà không cần giải mã.
    pub fn tat_2fa(&self, id: &str) -> Result<(), LoiApi> {
        let _giu = self.khoa_ghi.lock().map_err(|_| loi_kho_2fa())?;
        xoa_tep(&self.duong_2fa(id)?).map_err(|_| loi_kho_2fa())
    }

    pub fn tao_lai_ma_khoi_phuc(&self, id: &str) -> Result<Vec<String>, LoiApi> {
        let _giu = self.khoa_ghi.lock().map_err(|_| loi_kho_2fa())?;
        let mut dl = self.doc_2fa(id)?;
        if !dl.bat {
            return Err(LoiApi::new(400, "Tài khoản chưa kích hoạt 2FA.", None, Some("totp_not_active")));
        }
        let (ma_tho, ma_bam) = sinh_ma_khoi_phuc();
        dl.ma_khoi_phuc_bam = Some(ma_bam);
        self.ghi_2fa(id, &dl)?;
        Ok(ma_tho)
    }

    pub fn xac_thuc_ma_2fa(&self, id: &str, ma: &str) -> Result<bool, LoiApi> {
        if ma.trim().is_empty() {
            return Ok(false);
        }
        let _giu = self.khoa_ghi.lock().map_err(|_| loi_kho_2fa())?;
        let mut dl = self.doc_2fa(id)?;
        if !dl.bat {
            return Ok(false);
        }
        let bi_mat = dl.bi_mat.as_deref().ok_or_else(loi_kho_2fa)?;
        if let Some(moc) = kiem_totp(bi_mat, ma, dl.moc_buoc_cuoi.unwrap_or(-1), unix_now_secs()) {
            dl.moc_buoc_cuoi = Some(moc);
        } else {
            let chuan = chuan_hoa_ma_khoi_phuc(ma);
            if chuan.len() != 16 || !chuan.is_ascii() {
                return Ok(false);
            }
            let bam = bam_sha256(chuan.as_bytes());
            let cac_bam = dl.ma_khoi_phuc_bam.as_mut().ok_or_else(loi_kho_2fa)?;
            let Some(i) = cac_bam.iter().position(|h| so_bang_thoi_gian_hang(h.as_bytes(), bam.as_bytes())) else {
                return Ok(false);
            };
            cac_bam.remove(i);
        }
        self.ghi_2fa(id, &dl)?;
        Ok(true)
    }
}

fn kiem_admin_key(raw: &[u8]) -> Result<&str, LoiApi> {
    let ro = std::str::from_utf8(raw).map_err(|_| loi_kho_admin())?.trim();
    if ro.is_empty() {
        return Err(loi_kho_admin());
    }
    Ok(ro)
}

fn tinh_scrypt(mk: &[u8], muoi: &[u8]) -> Result<Zeroizing<[u8; 32]>, LoiApi> {
    let params = scrypt::Params::new(14, 8, 1, 32).map_err(|_| loi_scrypt())?;
    let mut bam = Zeroizing::new([0u8; 32]);
    scrypt::scrypt(mk, muoi, &params, &mut *bam).map_err(|_| loi_scrypt())?;
    Ok(bam)
}

#[derive(Default, Deserialize, Serialize)]
struct Tep2Fa {
    #[serde(default)]
    bat: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    bi_mat: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    moc_buoc_cuoi: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    ma_khoi_phuc_bam: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    kich_hoat_luc: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    cho_xac_nhan: Option<ChoXacNhan2Fa>,
    #[serde(flatten)]
    them: Map<String, Value>,
}

impl Drop for Tep2Fa {
    fn drop(&mut self) {
        use zeroize::Zeroize;
        self.bi_mat.zeroize();
    }
}

#[derive(Deserialize, Serialize)]
struct ChoXacNhan2Fa {
    bi_mat: String,
    tao_luc: f64,
}

impl Drop for ChoXacNhan2Fa {
    fn drop(&mut self) {
        use zeroize::Zeroize;
        self.bi_mat.zeroize();
    }
}

fn ma_base32(raw: &[u8]) -> String {
    let mut dem: u32 = 0;
    let mut bit: u16 = 0;
    let mut kq = String::new();
    for &b in raw {
        bit = (bit << 8) | u16::from(b);
        dem += 8;
        while dem >= 5 {
            dem -= 5;
            kq.push(char::from(BANG_BASE32[usize::from((bit >> dem) & 31)]));
        }
    }
    if dem != 0 {
        kq.push(char::from(BANG_BASE32[usize::from((bit << (5 - dem)) & 31)]));
    }
    kq
}

pub(crate) fn giai_base32(s: &str) -> Option<Zeroizing<Vec<u8>>> {
    let mut dem: u32 = 0;
    let mut ky_tu: usize = 0;
    let mut bit: u16 = 0;
    let mut kq = Zeroizing::new(Vec::new());
    for c in s.chars().filter(|c| !c.is_whitespace() && !matches!(c, '-' | '=')) {
        let so = match c.to_ascii_uppercase() {
            c @ 'A'..='Z' => c as u16 - u16::from(b'A'),
            c @ '2'..='7' => c as u16 - u16::from(b'2') + 26,
            _ => return None,
        };
        ky_tu += 1;
        bit = (bit << 5) | so;
        dem += 5;
        if dem >= 8 {
            dem -= 8;
            kq.push((bit >> dem) as u8);
        }
    }
    if kq.is_empty() || !matches!(ky_tu % 8, 0 | 2 | 4 | 5 | 7) {
        return None;
    }
    Some(kq)
}

pub(crate) fn kiem_totp(bi_mat: &str, ma: &str, moc_cuoi: i64, thoi_gian: i64) -> Option<i64> {
    let ma = ma.trim();
    if ma.len() != 6 || !ma.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let khoa = giai_base32(bi_mat)?;
    let muc = thoi_gian.div_euclid(30);
    for buoc in [muc, muc + 1, muc - 1] {
        if buoc <= moc_cuoi || buoc < 0 {
            continue;
        }
        let mut hmac = Hmac::<Sha1>::new_from_slice(&khoa).ok()?;
        hmac.update(&(buoc as u64).to_be_bytes());
        let tag = hmac.finalize().into_bytes();
        let offset = usize::from(tag[19] & 0x0f);
        let gia_tri = u32::from_be_bytes(tag.get(offset..offset + 4)?.try_into().ok()?) & 0x7fff_ffff;
        let ma_mong_doi = format!("{:06}", gia_tri % 1_000_000);
        if so_bang_thoi_gian_hang(ma.as_bytes(), ma_mong_doi.as_bytes()) {
            return Some(buoc);
        }
    }
    None
}

/// Sinh mã TOTP RFC 6238 hiện tại (6 chữ số, chu kỳ 30 giây, HMAC-SHA1) từ khoá Base32.
pub(crate) fn sinh_totp_hien_tai(bi_mat: &str, thoi_gian: i64) -> Option<String> {
    let khoa = giai_base32(bi_mat)?;
    let buoc = thoi_gian.div_euclid(30_i64);
    if buoc < 0_i64 {
        return None;
    }
    let mut hmac = Hmac::<Sha1>::new_from_slice(&khoa).ok()?;
    hmac.update(&(buoc as u64).to_be_bytes());
    let tag = hmac.finalize().into_bytes();
    let offset = usize::from(tag[19] & 0x0f_u8);
    let gia_tri =
        u32::from_be_bytes(tag.get(offset..offset + 4)?.try_into().ok()?) & 0x7fff_ffff_u32;
    Some(format!("{:06}", gia_tri % 1_000_000_u32))
}

fn chuan_hoa_ma_khoi_phuc(ma: &str) -> Zeroizing<String> {
    Zeroizing::new(ma.chars().filter(|c| !c.is_whitespace() && *c != '-').flat_map(char::to_lowercase).collect())
}

fn sinh_ma_khoi_phuc() -> (Vec<String>, Vec<String>) {
    let mut cac_ma = Vec::with_capacity(10);
    let mut cac_bam = Vec::with_capacity(10);
    while cac_ma.len() < 10 {
        let ma = Zeroizing::new(chon_ky_tu(BANG_KHOI_PHUC, 16));
        let bam = bam_sha256(ma.as_bytes());
        if cac_bam.contains(&bam) {
            continue;
        }
        cac_ma.push(format!("{}-{}-{}-{}", &ma[0..4], &ma[4..8], &ma[8..12], &ma[12..16]));
        cac_bam.push(bam);
    }
    (cac_ma, cac_bam)
}

fn ma_hoa_nhan_uri(ten: &str) -> String {
    use std::fmt::Write as _;
    let mut kq = String::new();
    for b in ten.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-' | b'~' | b'/') {
            kq.push(char::from(b));
        } else {
            let _ = write!(kq, "%{b:02X}");
        }
    }
    kq
}

#[cfg(test)]
mod tests {
    use super::{giai_base32, kiem_totp, ma_base32};

    #[test]
    fn totp_khop_vector_rfc_va_tu_choi_phat_lai() {
        let khoa = b"12345678901234567890";
        let ma_hoa = ma_base32(khoa);
        assert_eq!(ma_hoa, "GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ");
        assert!(giai_base32(&ma_hoa).is_some_and(|b| b.as_slice() == khoa));
        assert_eq!(kiem_totp(&ma_hoa, "287082", -1, 59), Some(1));
        assert_eq!(kiem_totp(&ma_hoa, "287082", 1, 59), None);
    }
}
