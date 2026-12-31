//! Kho cookie bền, đọc kho tài khoản/cấu hình `may-dang-nhap`, gọi HTTP đăng nhập lại
//! và ghi nhật ký có bảo toàn chuỗi băm cho nhà cung cấp `gemini_web`.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::fs::{self, File, OpenOptions};
use std::io::{ErrorKind, Read, Seek, SeekFrom, Write};
use std::net::{IpAddr, SocketAddr};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use reqwest::StatusCode;
use reqwest::header::AUTHORIZATION;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::cau_hinh::CauHinh;
use crate::crypto::{BoBamSha256, BoGiaiMaKhoa, TIEN_TO_MA_HOA};
use crate::kho::{self, duong_an_toan_trong_goc};
use crate::ssrf::kiem_va_phan_giai_url;
use crate::thoi_gian::{format_iso_utc, unix_now_secs};

// ---------------------------------------------------------------------------
// Hằng số
// ---------------------------------------------------------------------------

pub const REL_THU_MUC_BI_MAT: &str = "bi_mat";
pub const REL_THU_MUC_COOKIE_BEN: &str = "bi_mat/gemini-web";
pub const REL_TEP_COOKIE_BEN: &str = "bi_mat/gemini-web/cookies_ben.json";

const TOI_DA_TEP_BEN: u64 = 1024_u64 * 1024_u64;
const TOI_DA_PHAN_HOI_DV: usize = 1024_usize * 1024_usize;
const TOI_DA_DUOI_NHAT_KY: u64 = 64_u64 * 1024_u64;
const TOI_DA_DUOI_NHAT_KY_I64: i64 = 64_i64 * 1024_i64;
const MAC_DINH_MAY_DANG_NHAP_URL: &str = "http://web2api-may-dang-nhap:8010";
const PHIEN_BAN_KHO_BEN: u32 = 1_u32;

const REL_TU_DANG_NHAP_LAI: &str = "bi_mat/_tu_dang_nhap_lai.json";
const REL_TAI_KHOAN_DA_LUU: &str = "bi_mat/_tai_khoan_da_luu.json";
const REL_METADATA_MODULE_GEMINI: &str = "bi_mat/mo-dun/gemini-web/tai_khoan.json";
const REL_BI_MAT_MAY_DANG_NHAP: &str = "bi_mat/may-dang-nhap.json";

static DEM_TAM: AtomicU64 = AtomicU64::new(0_u64);

// Nhớ trạng thái đã kiểm của hai tệp nhật ký chính và bản xoay vòng:
// cờ đúng là không có chuỗi băm, cờ sai là không xác định được chuỗi.
static KHOA_NHAT_KY: Mutex<[Option<(DauTepNhatKy, bool)>; 2]> = Mutex::new([None, None]);

#[derive(PartialEq)]
struct DauTepNhatKy {
    duong: PathBuf,
    co: u64,
    sua: SystemTime,
    #[cfg(unix)]
    dinh_danh: (u64, u64, i64, i64),
}

fn dau_tep_nhat_ky(p: &Path, meta: &fs::Metadata) -> Option<DauTepNhatKy> {
    if !meta.is_file() {
        return None;
    }
    #[cfg(unix)]
    use std::os::unix::fs::MetadataExt;
    Some(DauTepNhatKy {
        duong: p.to_path_buf(),
        co: meta.len(),
        sua: meta.modified().ok()?,
        #[cfg(unix)]
        dinh_danh: (meta.dev(), meta.ino(), meta.ctime(), meta.ctime_nsec()),
    })
}

// ---------------------------------------------------------------------------
// 1. Kho cookie bền (`bi_mat/gemini-web/cookies_ben.json`)
// ---------------------------------------------------------------------------

/// Một bản ghi cookie bền gắn với tài khoản `gemini_web`.
#[derive(Clone, Serialize, Deserialize)]
pub struct BanGhiCookieBen {
    pub chi_so_goc: usize,
    pub id_mo: String,
    pub email: Option<String>,
    pub ho_so: Option<String>,
    pub cookie: String,
    pub cap_nhat_luc: i64,
}

impl fmt::Debug for BanGhiCookieBen {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("BanGhiCookieBen")
            .field("chi_so_goc", &self.chi_so_goc)
            .field("id_mo", &self.id_mo)
            .field("email", &self.email.as_deref().map(che_email))
            .field("ho_so", &self.ho_so)
            .field("cookie", &"***")
            .field("cap_nhat_luc", &self.cap_nhat_luc)
            .finish()
    }
}

/// Nội dung tệp `bi_mat/gemini-web/cookies_ben.json`.
#[derive(Clone, Serialize, Deserialize)]
pub struct KhoCookieBen {
    pub phien_ban: u32,
    pub cap_nhat_luc: i64,
    pub tai_khoan: Vec<BanGhiCookieBen>,
}

impl fmt::Debug for KhoCookieBen {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("KhoCookieBen")
            .field("phien_ban", &self.phien_ban)
            .field("cap_nhat_luc", &self.cap_nhat_luc)
            .field("tai_khoan", &self.tai_khoan)
            .finish()
    }
}

fn doc_raw_cookies_ben(data_dir: &Path) -> Result<Option<(PathBuf, Vec<u8>, SystemTime)>, String> {
    let p = duong_an_toan_trong_goc(data_dir, REL_TEP_COOKIE_BEN)?;
    let link_meta = match fs::symlink_metadata(&p) {
        Ok(m) => m,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(format!("Không đọc được metadata kho cookie bền: {e}")),
    };
    if link_meta.file_type().is_symlink() {
        return Err("Kho cookie bền không được là liên kết tượng trưng".to_string());
    }
    if !link_meta.is_file() {
        return Err("Kho cookie bền không phải tệp thường".to_string());
    }

    let f = match File::open(&p) {
        Ok(f) => f,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(format!("Không mở được kho cookie bền: {e}")),
    };
    let meta = f
        .metadata()
        .map_err(|e| format!("Không đọc được metadata kho cookie bền: {e}"))?;
    if !meta.is_file() {
        return Err("Kho cookie bền không phải tệp thường".to_string());
    }
    if meta.len() > TOI_DA_TEP_BEN {
        return Err("Kho cookie bền vượt quá giới hạn 1 MiB".to_string());
    }

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let quyen = meta.permissions().mode() & 0o777_u32;
        if (quyen & 0o077_u32) != 0_u32 {
            return Err(format!(
                "Kho cookie bền có quyền quá rộng (0o{quyen:o}); bắt buộc chỉ chủ sở hữu đọc (0600)"
            ));
        }
    }

    let mtime = meta
        .modified()
        .map_err(|e| format!("Không đọc được thời gian sửa kho cookie bền: {e}"))?;
    let mut raw = Vec::new();
    f.take(TOI_DA_TEP_BEN + 1_u64)
        .read_to_end(&mut raw)
        .map_err(|e| format!("Không đọc được kho cookie bền: {e}"))?;
    let co_raw = u64::try_from(raw.len()).unwrap_or(u64::MAX);
    if co_raw > TOI_DA_TEP_BEN {
        return Err("Kho cookie bền vượt quá giới hạn 1 MiB".to_string());
    }
    Ok(Some((p, raw, mtime)))
}

fn giai_json_cookies_ben(pt: &[u8]) -> Result<KhoCookieBen, String> {
    let kho: KhoCookieBen = serde_json::from_slice(pt)
        .map_err(|_| "Kho cookie bền hỏng định dạng JSON".to_string())?;
    if kho.phien_ban != PHIEN_BAN_KHO_BEN {
        return Err("Phiên bản kho cookie bền không được hỗ trợ".to_string());
    }
    Ok(kho)
}

/// Đọc kho cookie bền (`bi_mat/gemini-web/cookies_ben.json`), kiểm symlink, kích thước và quyền Unix `0600`.
pub fn doc_cookies_ben(data_dir: &Path) -> Result<Option<(KhoCookieBen, SystemTime)>, String> {
    let Some((_p, raw, mtime)) = doc_raw_cookies_ben(data_dir)? else {
        return Ok(None);
    };
    if raw.starts_with(TIEN_TO_MA_HOA) {
        return Err("Kho cookie bền đã mã hoá W2A1; cần giải mã với khoá chính".to_string());
    }
    let kho = giai_json_cookies_ben(&raw)?;
    Ok(Some((kho, mtime)))
}

/// Đọc kho cookie bền có hỗ trợ giải mã W2A1 và tuân thủ chính sách mã hoá của kho.
pub fn doc_cookies_ben_voi_crypto(
    cau_hinh: &CauHinh,
    bo_giai_ma: &dyn BoGiaiMaKhoa,
) -> Result<Option<(KhoCookieBen, SystemTime)>, String> {
    let Some((p, raw, mtime)) = doc_raw_cookies_ben(&cau_hinh.data_dir)? else {
        return Ok(None);
    };
    let pt = kho::giai_ma_tep_bi_mat(&p, &raw, cau_hinh, bo_giai_ma)?;
    let kho = giai_json_cookies_ben(&pt)?;
    Ok(Some((kho, mtime)))
}

#[cfg(unix)]
fn dat_quyen_thu_muc_rieng(p: &Path) -> Result<(), String> {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(p, fs::Permissions::from_mode(0o700_u32))
        .map_err(|e| format!("Không đặt được quyền 0700 cho thư mục {}: {e}", p.display()))
}

fn tao_thu_muc_rieng_0700(p: &Path) -> Result<(), String> {
    let mut builder = fs::DirBuilder::new();
    builder.recursive(false);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700_u32);
    }
    match builder.create(p) {
        Ok(()) => {
            #[cfg(unix)]
            dat_quyen_thu_muc_rieng(p)?;
            Ok(())
        }
        Err(e) if e.kind() == ErrorKind::AlreadyExists => {
            let meta = fs::symlink_metadata(p).map_err(|err| {
                format!("Không đọc được metadata thư mục {}: {err}", p.display())
            })?;
            if meta.file_type().is_symlink() || !meta.is_dir() {
                return Err(format!("Đường dẫn {} không phải thư mục hợp lệ", p.display()));
            }
            #[cfg(unix)]
            dat_quyen_thu_muc_rieng(p)?;
            Ok(())
        }
        Err(e) => Err(format!("Không tạo được thư mục {}: {e}", p.display())),
    }
}

fn ghi_raw_cookies_ben_nguyen_tu(data_dir: &Path, noi_dung: &[u8]) -> Result<(), String> {
    let co_noi_dung = u64::try_from(noi_dung.len()).unwrap_or(u64::MAX);
    if co_noi_dung > TOI_DA_TEP_BEN {
        return Err("Nội dung kho cookie bền vượt quá giới hạn 1 MiB".to_string());
    }

    let tm_bi_mat = duong_an_toan_trong_goc(data_dir, REL_THU_MUC_BI_MAT)?;
    let tm_cookie = duong_an_toan_trong_goc(data_dir, REL_THU_MUC_COOKIE_BEN)?;
    let _ = duong_an_toan_trong_goc(data_dir, REL_TEP_COOKIE_BEN)?;

    tao_thu_muc_rieng_0700(&tm_bi_mat)?;
    tao_thu_muc_rieng_0700(&tm_cookie)?;

    let dich = duong_an_toan_trong_goc(data_dir, REL_TEP_COOKIE_BEN)?;
    let dem = DEM_TAM.fetch_add(1_u64, Ordering::Relaxed);
    let ten_tam = format!(".cookies_ben.{}.{dem}.tam", std::process::id());
    let duong_tam = tm_cookie.join(ten_tam);

    let mut opts = OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600_u32);
    }

    let mut tep = opts
        .open(&duong_tam)
        .map_err(|e| format!("Không tạo được tệp tạm kho cookie bền: {e}"))?;

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if let Err(e) = tep.set_permissions(fs::Permissions::from_mode(0o600_u32)) {
            drop(tep);
            let _ = fs::remove_file(&duong_tam);
            return Err(format!("Không đặt được quyền 0600 cho tệp tạm kho cookie bền: {e}"));
        }
    }

    let ket_qua_ghi = (|| -> Result<(), String> {
        tep.write_all(noi_dung)
            .map_err(|e| format!("Không ghi được tệp tạm kho cookie bền: {e}"))?;
        tep.sync_all()
            .map_err(|e| format!("Không đồng bộ được tệp tạm kho cookie bền: {e}"))?;
        Ok(())
    })();
    drop(tep);

    if let Err(e) = ket_qua_ghi {
        let _ = fs::remove_file(&duong_tam);
        return Err(e);
    }

    if let Err(e) = fs::rename(&duong_tam, &dich) {
        let _ = fs::remove_file(&duong_tam);
        return Err(format!("Không đổi tên nguyên tử kho cookie bền: {e}"));
    }
    #[cfg(unix)]
    File::open(&tm_cookie)
        .and_then(|tm| tm.sync_all())
        .map_err(|e| format!("Không đồng bộ được thư mục kho cookie bền: {e}"))?;
    Ok(())
}

/// Ghi nguyên tử kho cookie bền vào `bi_mat/gemini-web/cookies_ben.json` với quyền `0600` (thư mục `0700`).
pub fn ghi_cookies_ben_nguyen_tu(data_dir: &Path, ds: &[BanGhiCookieBen]) -> Result<(), String> {
    let kho = KhoCookieBen {
        phien_ban: PHIEN_BAN_KHO_BEN,
        cap_nhat_luc: unix_now_secs(),
        tai_khoan: ds.to_vec(),
    };
    let noi_dung = serde_json::to_vec(&kho)
        .map_err(|_| "Không tuần tự hoá được kho cookie bền".to_string())?;
    ghi_raw_cookies_ben_nguyen_tu(data_dir, &noi_dung)
}

/// Ghi nguyên tử kho cookie bền tuân thủ chính sách mã hoá W2A1 của kho.
pub fn ghi_cookies_ben_voi_crypto(
    cau_hinh: &CauHinh,
    ds: &[BanGhiCookieBen],
) -> Result<(), String> {
    let dich = duong_an_toan_trong_goc(&cau_hinh.data_dir, REL_TEP_COOKIE_BEN)?;
    let kho = KhoCookieBen {
        phien_ban: PHIEN_BAN_KHO_BEN,
        cap_nhat_luc: unix_now_secs(),
        tai_khoan: ds.to_vec(),
    };
    let ban_ro = serde_json::to_vec(&kho)
        .map_err(|_| "Không tuần tự hoá được kho cookie bền".to_string())?;
    let noi_dung = kho::ma_hoa_tep_bi_mat(&dich, &ban_ro, cau_hinh)?;
    ghi_raw_cookies_ben_nguyen_tu(&cau_hinh.data_dir, &noi_dung)
}

/// Kiểm tra có nên ưu tiên bản cookie bền hơn nguồn gốc dựa theo `mtime`.
pub fn nen_uu_tien_ban_ben(mtime_ben: SystemTime, mtime_goc: Option<SystemTime>) -> bool {
    mtime_goc.is_none_or(|g| mtime_ben >= g)
}

// ---------------------------------------------------------------------------
// 2. Đọc kho tài khoản & cấu hình `may-dang-nhap`
// ---------------------------------------------------------------------------

/// Che email giống `app/kho_tai_khoan.py::che_email` (`…***@{domain}` hoặc `…`).
pub fn che_email(email: &str) -> String {
    match email.split_once('@') {
        Some((_dau, mien)) if !mien.is_empty() => format!("…***@{mien}"),
        _ => "…".to_string(),
    }
}

/// Thông tin tài khoản đã lưu dùng để tự đăng nhập lại `gemini_web`.
#[derive(Clone)]
pub struct TaiKhoanLuuGemini {
    pub id: String,
    pub email: String,
    pub mat_khau: String,
    pub totp_secret: String,
    pub ho_so: Option<String>,
    pub cach_dang_nhap: String,
}

impl fmt::Debug for TaiKhoanLuuGemini {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TaiKhoanLuuGemini")
            .field("id", &self.id)
            .field("email", &che_email(&self.email))
            .field("mat_khau", &"***")
            .field("totp_secret", &"***")
            .field("ho_so", &self.ho_so)
            .field("cach_dang_nhap", &self.cach_dang_nhap)
            .finish()
    }
}

/// Kiểm tra cờ tự đăng nhập lại (`bi_mat/_tu_dang_nhap_lai.json`); chưa có tệp thì mặc định bật, lỗi đọc/giải mã thì tạm tắt.
pub fn tu_dang_nhap_lai_bat(cau_hinh: &CauHinh, bo_giai_ma: &dyn BoGiaiMaKhoa) -> bool {
    match kho::doc_tep_bi_mat_rel_json(cau_hinh, REL_TU_DANG_NHAP_LAI, bo_giai_ma) {
        Ok(None) => true,
        Ok(Some(val)) => match val.get("bat") {
            None => true,
            Some(Value::Bool(bat)) => *bat,
            Some(_) => {
                tracing::warn!("gemini-web: cờ tự đăng nhập lại sai kiểu, tạm tắt");
                false
            }
        },
        Err(e) => {
            tracing::warn!(loi = %e, "gemini-web: không đọc được cờ tự đăng nhập lại, tạm tắt");
            false
        }
    }
}

fn chuoi_thuong_cat(obj: &Map<String, Value>, khoa: &str) -> String {
    obj.get(khoa)
        .and_then(Value::as_str)
        .map(|s| s.trim().to_ascii_lowercase())
        .unwrap_or_default()
}

fn ban_ghi_cho_gemini_web(obj: &Map<String, Value>) -> bool {
    let module_id = chuoi_thuong_cat(obj, "module_id");
    if module_id == "gemini-web" {
        return true;
    }
    let dich_dung = chuoi_thuong_cat(obj, "dich_dung");
    if !dich_dung.is_empty() {
        return matches!(dich_dung.as_str(), "gemini" | "gemini_web" | "gemini-web");
    }
    if let Some(arr) = obj.get("dung_cho").and_then(Value::as_array)
        && !arr.is_empty()
    {
        return arr.iter().filter_map(Value::as_str).any(|s| {
            let low = s.trim().to_ascii_lowercase();
            matches!(low.as_str(), "gemini" | "gemini_web" | "gemini-web")
        });
    }
    let nhom = chuoi_thuong_cat(obj, "nhom");
    matches!(nhom.as_str(), "google" | "gemini")
}

fn duong_gemini_bi_chan(obj: &Map<String, Value>) -> bool {
    let Some(tt_duong) = obj.get("trang_thai_duong").and_then(Value::as_object) else {
        return false;
    };
    for ten_duong in ["gemini", "gemini-web", "gemini_web"] {
        if let Some(muc) = tt_duong.get(ten_duong).and_then(Value::as_object) {
            let tt = chuoi_thuong_cat(muc, "trang_thai");
            if matches!(tt.as_str(), "can_xac_minh_dien_thoai" | "can_dang_nhap_lai") {
                return true;
            }
        }
    }
    false
}

/// Trả tên hồ sơ và cờ cho biết tên lấy từ trường chính.
fn ho_so_da_luu(obj: &Map<String, Value>) -> Option<(String, bool)> {
    ["ho_so_google", "ho_so"].into_iter().find_map(|k| {
        obj.get(k)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| (s.to_string(), k == "ho_so_google"))
    })
}

/// Đọc danh sách tài khoản phục vụ `gemini_web` từ `bi_mat/_tai_khoan_da_luu.json` (hỗ trợ W2A1).
pub fn doc_tai_khoan_da_luu_gemini(
    cau_hinh: &CauHinh,
    bo_giai_ma: &dyn BoGiaiMaKhoa,
) -> Result<Vec<TaiKhoanLuuGemini>, String> {
    let Some(root) = kho::doc_tep_bi_mat_rel_json(cau_hinh, REL_TAI_KHOAN_DA_LUU, bo_giai_ma)?
    else {
        return Ok(Vec::new());
    };
    let obj_root = root
        .as_object()
        .ok_or_else(|| "Kho tài khoản đã lưu phải là đối tượng JSON".to_string())?;

    // Ghi nhận mọi hồ sơ từng dùng trước khi chọn một hồ sơ theo email.
    let mut ho_so_theo_email = BTreeMap::new();
    let mut chu: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for (email, ho_so) in doc_metadata_tai_khoan_module(cau_hinh, bo_giai_ma).into_values() {
        if let (Some(email), Some(ten)) = (email, ho_so) {
            let email = email.trim().to_ascii_lowercase();
            chu.entry(ten.clone()).or_default().insert(email.clone());
            ho_so_theo_email.insert(email, ten);
        }
    }
    for obj in obj_root.values().filter_map(Value::as_object) {
        if !ban_ghi_cho_gemini_web(obj) {
            continue;
        }
        let email = chuoi_thuong_cat(obj, "email");
        for k in ["ho_so_google", "ho_so"] {
            if let Some(ten) = obj.get(k).and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()) {
                chu.entry(ten.to_string()).or_default().insert(email.clone());
            }
        }
    }

    let mut ket_qua = Vec::new();
    for (id, val) in obj_root {
        let Some(obj) = val.as_object() else {
            continue;
        };
        let loai = chuoi_thuong_cat(obj, "loai");
        let loai_tai_khoan = chuoi_thuong_cat(obj, "loai_tai_khoan");
        let trang_thai = chuoi_thuong_cat(obj, "trang_thai");
        let kieu_bi_mat = chuoi_thuong_cat(obj, "kieu_bi_mat");
        if loai == "nhap"
            || trang_thai == "tam_dung"
            || loai_tai_khoan == "api"
            || (!kieu_bi_mat.is_empty() && kieu_bi_mat != "mat_khau")
            || duong_gemini_bi_chan(obj)
        {
            continue;
        }
        if !ban_ghi_cho_gemini_web(obj) {
            continue;
        }

        let Some(email) = obj
            .get("email")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
        else {
            continue;
        };

        let mat_khau = obj
            .get("mat_khau")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .or_else(|| {
                if kieu_bi_mat.is_empty() || kieu_bi_mat == "mat_khau" {
                    obj.get("bi_mat")
                        .and_then(Value::as_str)
                        .filter(|s| !s.is_empty())
                        .map(str::to_string)
                } else {
                    None
                }
            })
            .unwrap_or_default();

        let totp_secret = obj
            .get("totp_secret")
            .and_then(Value::as_str)
            .map(|s| s.trim().to_string())
            .unwrap_or_default();

        let ho_so = ho_so_da_luu(obj);

        let cach_dang_nhap = chuoi_thuong_cat(obj, "cach_dang_nhap");
        if mat_khau.is_empty() && cach_dang_nhap != "google" && ho_so.is_none() {
            continue;
        }
        // Ưu tiên hồ sơ chính, hồ sơ cấu hình riêng, ánh xạ đúng email rồi tên dự phòng.
        let email_thuong = email.trim().to_ascii_lowercase();
        let cua_rieng = |ten: &String| !chu.get(ten).is_some_and(|ds| ds.iter().any(|e| e != &email_thuong));
        let mut ho_so = match ho_so {
            Some((ten, true)) => Some(ten),
            Some((ten, false))
                if cua_rieng(&ten)
                    && suy_ho_so_tu_email(&email).ok().as_ref() != Some(&ten)
                    && suy_ho_so_dang_nhap_lai(&email).ok().as_ref() != Some(&ten) =>
            {
                Some(ten)
            }
            khac => ho_so_theo_email
                .get(&email_thuong)
                .cloned()
                .filter(cua_rieng)
                .or_else(|| khac.map(|(ten, _)| ten).filter(cua_rieng)),
        };

        // Tên tự suy cũng có thể đã được cấu hình cho email khác.
        if ho_so.is_none() && let Ok(mut ten) = suy_ho_so_dang_nhap_lai(&email) {
            if !cua_rieng(&ten) {
                let bam = crate::crypto::sha256_hex(email_thuong.as_bytes());
                ten = format!("google-{}", &bam[..56]);
                if !cua_rieng(&ten) {
                    continue;
                }
                ho_so = Some(ten.clone());
            }
            chu.entry(ten).or_default().insert(email_thuong);
        }

        ket_qua.push(TaiKhoanLuuGemini {
            id: id.clone(),
            email,
            mat_khau,
            totp_secret,
            ho_so,
            cach_dang_nhap,
        });
    }

    ket_qua.sort_by(|a, b| a.id.cmp(&b.id));
    Ok(ket_qua)
}

/// Đọc ánh xạ `id_mo -> (email, ho_so)` từ `bi_mat/mo-dun/gemini-web/tai_khoan.json`.
pub fn doc_metadata_tai_khoan_module(
    cau_hinh: &CauHinh,
    bo_giai_ma: &dyn BoGiaiMaKhoa,
) -> BTreeMap<String, (Option<String>, Option<String>)> {
    let mut kq = BTreeMap::new();
    let Ok(Some(val)) =
        kho::doc_tep_bi_mat_rel_json(cau_hinh, REL_METADATA_MODULE_GEMINI, bo_giai_ma)
    else {
        return kq;
    };
    let Some(ban_ghi) = val.get("ban_ghi").and_then(Value::as_object) else {
        return kq;
    };
    for (id_mo, muc) in ban_ghi {
        let Some(obj) = muc.as_object() else {
            continue;
        };
        let email = obj
            .get("email")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        let ho_so = obj
            .get("ho_so")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        kq.insert(id_mo.clone(), (email, ho_so));
    }
    kq
}

/// Cấu hình kết nối tới dịch vụ phụ `dich-vu/may-dang-nhap`.
#[derive(Clone)]
pub struct CauHinhMayDangNhap {
    pub base_url: String,
    pub khoa_dich_vu: String,
}

impl fmt::Debug for CauHinhMayDangNhap {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CauHinhMayDangNhap")
            .field("base_url", &self.base_url)
            .field("khoa_dich_vu", &"***")
            .finish()
    }
}

/// Đọc khoá dịch vụ từ tệp chung. Không có tệp → `Ok(None)` (đi tiếp nguồn khác). Có tệp mà hỏng/lạ → lỗi, KHÔNG im lặng
/// bỏ qua (khoá sai khiến mọi lời gọi 401 khó truy). Chỉ nhận tệp thường (không theo liên kết), cỡ nhỏ, đúng luật khoá
/// của dịch vụ (≥ 24 ký tự, ≥ 10 ký tự khác nhau). Không bao giờ ghi giá trị khoá vào lỗi hay log.
pub(crate) fn doc_khoa_dich_vu_tu_tep(duong: &Path) -> Result<Option<String>, String> {
    let meta = match fs::symlink_metadata(duong) {
        Ok(m) => m,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err("Không đọc được tệp khoá dịch vụ máy đăng nhập.".to_string()),
    };
    if !meta.is_file() || meta.len() > 4096_u64 {
        return Err("Tệp khoá dịch vụ máy đăng nhập không phải tệp thường cỡ nhỏ.".to_string());
    }
    let nd = fs::read_to_string(duong)
        .map_err(|_| "Không đọc được tệp khoá dịch vụ máy đăng nhập.".to_string())?;
    let khoa = nd.trim();
    let khac_nhau = khoa.chars().collect::<std::collections::BTreeSet<_>>().len();
    if khoa.chars().count() < 24_usize || khac_nhau < 10_usize || khoa.chars().any(char::is_whitespace) {
        return Err("Tệp khoá dịch vụ máy đăng nhập không đúng khuôn khoá.".to_string());
    }
    Ok(Some(khoa.to_string()))
}

/// Đọc cấu hình dịch vụ `may-dang-nhap`; tuyệt đối không fallback sang `admin_key`.
pub fn doc_cau_hinh_may_dang_nhap(
    cau_hinh: &CauHinh,
    bo_giai_ma: &dyn BoGiaiMaKhoa,
) -> Result<Option<CauHinhMayDangNhap>, String> {
    // Thứ tự: khoá ở biến môi trường, rồi khoá ở tệp chung do chính dịch vụ sinh (tự nối, theo kịp khi đổi khoá),
    // rồi khoá lưu ở trang Module. Đọc tệp ở mỗi lần gọi để dịch vụ đổi khoá thì w2a tự theo.
    let khoa_tu_env = match cau_hinh
        .may_dang_nhap_key
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
    {
        Some(k) => Some(k),
        None => doc_khoa_dich_vu_tu_tep(&cau_hinh.may_dang_nhap_khoa_tep)?,
    };

    let url_tu_env = cau_hinh
        .may_dang_nhap_url
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);

    let url_cong_khai = kho::doc_cau_hinh_cong_khai_module(&cau_hinh.data_dir, "may-dang-nhap")
        .and_then(|v| {
            v.get("dich_vu_url")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
        });

    let (khoa_dich_vu, url_bi_mat) = if let Some(khoa_env) = khoa_tu_env {
        let url_bm = if url_tu_env.is_none() && url_cong_khai.is_none() {
            kho::doc_tep_bi_mat_rel_json(cau_hinh, REL_BI_MAT_MAY_DANG_NHAP, bo_giai_ma)?
                .and_then(|v| {
                    v.get("dich_vu_url")
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_string)
                })
        } else {
            None
        };
        (khoa_env, url_bm)
    } else {
        let bi_mat_opt =
            kho::doc_tep_bi_mat_rel_json(cau_hinh, REL_BI_MAT_MAY_DANG_NHAP, bo_giai_ma)?;
        let Some(bi_mat_obj) = bi_mat_opt.as_ref().and_then(Value::as_object) else {
            return Ok(None);
        };
        let Some(khoa_bm) = bi_mat_obj
            .get("khoa_dich_vu")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
        else {
            return Ok(None);
        };
        let url_bm = bi_mat_obj
            .get("dich_vu_url")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        (khoa_bm, url_bm)
    };

    let raw_url = url_tu_env
        .or(url_cong_khai)
        .or(url_bi_mat)
        .unwrap_or_else(|| MAC_DINH_MAY_DANG_NHAP_URL.to_string());

    let base_url = raw_url.trim_end_matches('/').to_string();
    Ok(Some(CauHinhMayDangNhap {
        base_url,
        khoa_dich_vu,
    }))
}

// ---------------------------------------------------------------------------
// 3. Gọi HTTP `dich-vu/may-dang-nhap`
// ---------------------------------------------------------------------------

/// Kiểm tra tên hồ sơ an toàn khớp `_PROFILE_SLUG` (`[A-Za-z0-9_-]{1,64}`) của `may-dang-nhap`.
pub fn kiem_ho_so_hop_le(ho_so: &str) -> Result<String, String> {
    let s = ho_so.trim();
    if s.is_empty() || s.len() > 64_usize {
        return Err("Tên hồ sơ phải dài từ 1 đến 64 ký tự".to_string());
    }
    if s.contains("..")
        || s.contains('/')
        || s.contains('\\')
        || s.contains('%')
        || s.contains('?')
        || s.contains('#')
    {
        return Err("Tên hồ sơ chứa ký tự đường dẫn không hợp lệ".to_string());
    }
    let bytes = s.as_bytes();
    if !bytes
        .iter()
        .all(|b| b.is_ascii_alphanumeric() || matches!(*b, b'_' | b'-'))
    {
        return Err("Tên hồ sơ chứa ký tự ngoài tập [A-Za-z0-9_-]".to_string());
    }
    Ok(s.to_string())
}

/// Suy mã hồ sơ an toàn từ email Google theo quy ước cũ.
pub fn suy_ho_so_tu_email(email: &str) -> Result<String, String> {
    let s = email.trim().to_ascii_lowercase();
    let Some((local, _mien)) = s.split_once('@') else {
        return kiem_ho_so_hop_le(&s);
    };
    let mut slug = String::with_capacity(local.len().min(56_usize));
    for c in local.chars() {
        if slug.len() >= 56_usize {
            break;
        }
        if c.is_ascii_lowercase() || c.is_ascii_digit() {
            slug.push(c);
        } else {
            slug.push('-');
        }
    }
    if slug.is_empty() || slug.bytes().all(|b| b == b'-') {
        return Err("Không suy được mã hồ sơ hợp lệ từ email".to_string());
    }
    kiem_ho_so_hop_le(&format!("google-{slug}"))
}

/// Hồ sơ tự suy khi đăng nhập lại phải phân biệt cả dấu câu và tên miền.
fn suy_ho_so_dang_nhap_lai(email: &str) -> Result<String, String> {
    let mut ho_so = suy_ho_so_tu_email(email)?;
    let s = email.trim().to_ascii_lowercase();
    if !s.contains('@') {
        return Ok(ho_so);
    }
    ho_so.truncate(39_usize);
    let bam = crate::crypto::sha256_hex(s.as_bytes());
    kiem_ho_so_hop_le(&format!("{ho_so}_{}", &bam[..24_usize]))
}

/// Kết quả gọi quy trình đăng nhập lại qua `dich-vu/may-dang-nhap`.
pub enum KetQuaDangNhapLai {
    ThanhCong {
        psid: String,
        psidts: Option<String>,
        cookies: BTreeMap<String, String>,
        ho_so: String,
    },
    CanNguoi {
        ma_loi: String,
    },
    ThatBai {
        ma_loi: String,
    },
}

impl fmt::Debug for KetQuaDangNhapLai {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::ThanhCong {
                psidts,
                cookies,
                ho_so,
                ..
            } => f
                .debug_struct("ThanhCong")
                .field("psid", &"***")
                .field("psidts", &psidts.as_ref().map(|_| "***"))
                .field("so_cookie", &cookies.len())
                .field("ho_so", ho_so)
                .finish(),
            Self::CanNguoi { ma_loi } => f.debug_struct("CanNguoi").field("ma_loi", ma_loi).finish(),
            Self::ThatBai { ma_loi } => f.debug_struct("ThatBai").field("ma_loi", ma_loi).finish(),
        }
    }
}

/// Tham số gọi [`goi_dang_nhap_lai_may_dang_nhap`].
pub struct ThamSoDangNhapLai<'a> {
    pub cau_hinh_dv: &'a CauHinhMayDangNhap,
    pub tai_khoan: &'a TaiKhoanLuuGemini,
    pub cho_phep_loopback: bool,
    pub cho_toi_da: Duration,
    pub poll_ms: u64,
}

impl fmt::Debug for ThamSoDangNhapLai<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ThamSoDangNhapLai")
            .field("cau_hinh_dv", self.cau_hinh_dv)
            .field("tai_khoan", self.tai_khoan)
            .field("cho_phep_loopback", &self.cho_phep_loopback)
            .field("cho_toi_da", &self.cho_toi_da)
            .field("poll_ms", &self.poll_ms)
            .finish()
    }
}

pub(crate) async fn doc_json_co_tran(mut resp: reqwest::Response, tran_bytes: usize) -> Result<Value, String> {
    let tran_u64 = u64::try_from(tran_bytes).unwrap_or(u64::MAX);
    if let Some(len) = resp.content_length()
        && len > tran_u64
    {
        return Err("Phản hồi dịch vụ vượt quá giới hạn kích thước".to_string());
    }
    let mut buf = Vec::new();
    while let Some(manh) = resp
        .chunk()
        .await
        .map_err(|_| "Lỗi đọc phản hồi dịch vụ".to_string())?
    {
        let tong = buf
            .len()
            .checked_add(manh.len())
            .ok_or_else(|| "Phản hồi dịch vụ tràn kích thước".to_string())?;
        if tong > tran_bytes {
            return Err("Phản hồi dịch vụ vượt quá giới hạn kích thước".to_string());
        }
        buf.extend_from_slice(&manh);
    }
    serde_json::from_slice(&buf).map_err(|_| "Phản hồi dịch vụ không phải JSON hợp lệ".to_string())
}

async fn tao_client_dv_an_toan(
    ts: &ThamSoDangNhapLai<'_>,
) -> Result<(reqwest::Client, String), String> {
    tao_client_dich_vu(ts.cau_hinh_dv, ts.cho_phep_loopback).await
}

/// Client HTTP tới `may-dang-nhap`: qua bộ chặn SSRF chung, ghim IP đã phân giải, không theo chuyển hướng.
pub(crate) async fn tao_client_dich_vu(
    cau_hinh_dv: &CauHinhMayDangNhap,
    cho_phep_loopback: bool,
) -> Result<(reqwest::Client, String), String> {
    let (parsed_url, host, port, resolved_ip) =
        kiem_va_phan_giai_url(&cau_hinh_dv.base_url, cho_phep_loopback).await?;
    if parsed_url.query().is_some() || parsed_url.fragment().is_some() {
        return Err("URL dịch vụ máy đăng nhập không được chứa query hoặc fragment".to_string());
    }
    if !matches!(parsed_url.path(), "" | "/") {
        return Err("URL dịch vụ máy đăng nhập không được chứa đường dẫn phụ".to_string());
    }
    let base = parsed_url.as_str().trim_end_matches('/').to_string();

    let mut builder = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(10_u64))
        .timeout(Duration::from_secs(30_u64));
    if host.parse::<IpAddr>().is_err() {
        builder = builder.resolve(&host, SocketAddr::new(resolved_ip, port));
    }

    let client = builder
        .build()
        .map_err(|_| "Không khởi tạo được kết nối tới may-dang-nhap".to_string())?;
    Ok((client, base))
}

pub(crate) fn phan_loai_ma_http_dv(status: StatusCode, json_opt: Option<&Value>) -> String {
    match status.as_u16() {
        401_u16 => "sai_khoa_dich_vu".to_string(),
        403_u16 => {
            if json_opt
                .and_then(|v| v.get("ma_loi"))
                .and_then(Value::as_str)
                == Some("tinh_nang_tat")
            {
                "tinh_nang_tat".to_string()
            } else {
                "sai_khoa_dich_vu".to_string()
            }
        }
        409_u16 => "ho_so_dang_ban".to_string(),
        429_u16 => "dich_vu_ban".to_string(),
        404_u16 => "khong_thay".to_string(),
        500_u16..=599_u16 => "dich_vu_loi".to_string(),
        ma => format!("loi_http_{ma}"),
    }
}

fn la_ten_cookie_hop_le(ten: &str) -> bool {
    !ten.is_empty()
        && ten.bytes().all(|b| {
            b.is_ascii()
                && !b.is_ascii_control()
                && !b.is_ascii_whitespace()
                && !matches!(
                    b,
                    b';' | b'='
                        | b','
                        | b'"'
                        | b'\\'
                        | b'('
                        | b')'
                        | b'<'
                        | b'>'
                        | b'@'
                        | b':'
                        | b'/'
                        | b'['
                        | b']'
                        | b'?'
                        | b'{'
                        | b'}'
                )
        })
}

fn la_gia_tri_cookie_hop_le(gia_tri: &str) -> bool {
    !gia_tri.is_empty() && gia_tri.chars().all(|c| c != ';' && !c.is_control())
}

pub(crate) fn trich_cookies_tu_json(val: &Value) -> Option<(String, Option<String>, BTreeMap<String, String>)> {
    let obj = val.get("cookies").and_then(Value::as_object)?;
    let mut cookies = BTreeMap::new();
    for (k, v) in obj {
        let Some(raw_v) = v.as_str() else {
            continue;
        };
        if la_ten_cookie_hop_le(k) && la_gia_tri_cookie_hop_le(raw_v) {
            cookies.insert(k.to_string(), raw_v.to_string());
        }
    }
    let psid = cookies.get("__Secure-1PSID")?.clone();
    let psidts = cookies.get("__Secure-1PSIDTS").cloned();
    Some((psid, psidts, cookies))
}

pub(crate) fn ma_loi_gui_http(err: &reqwest::Error) -> String {
    if err.is_timeout() {
        "het_gio_ket_noi_dv".to_string()
    } else {
        "khong_ket_noi_dv".to_string()
    }
}

pub(crate) fn doc_state_tu_json(val: &Value) -> String {
    val.get("state")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase()
}

pub(crate) fn lam_sach_ma_loi_ngan(raw: &str, mac_dinh: &str) -> String {
    let s = raw.trim().to_ascii_lowercase();
    if !s.is_empty()
        && s.len() <= 48_usize
        && s.bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
    {
        s
    } else {
        mac_dinh.to_string()
    }
}

fn ma_loi_can_nguoi(val: &Value, state: &str) -> String {
    if state == "need_human"
        && let Some(err) = val.get("error").and_then(Value::as_str)
    {
        return lam_sach_ma_loi_ngan(err, "need_human");
    }
    state.to_string()
}

fn thoi_gian_con_lai(deadline: Instant) -> Result<Duration, KetQuaDangNhapLai> {
    let con_lai = deadline.saturating_duration_since(Instant::now());
    if con_lai.is_zero() {
        Err(KetQuaDangNhapLai::ThatBai {
            ma_loi: "het_gio_dang_nhap".to_string(),
        })
    } else {
        Ok(con_lai)
    }
}

async fn gui_co_han(
    req: reqwest::RequestBuilder,
    deadline: Instant,
) -> Result<reqwest::Response, KetQuaDangNhapLai> {
    let con_lai = thoi_gian_con_lai(deadline)?;
    match tokio::time::timeout(con_lai, req.send()).await {
        Ok(Ok(r)) => Ok(r),
        Ok(Err(e)) => Err(KetQuaDangNhapLai::ThatBai {
            ma_loi: ma_loi_gui_http(&e),
        }),
        Err(_) => Err(KetQuaDangNhapLai::ThatBai {
            ma_loi: "het_gio_dang_nhap".to_string(),
        }),
    }
}

async fn doc_json_co_han(
    resp: reqwest::Response,
    deadline: Instant,
) -> Result<Value, KetQuaDangNhapLai> {
    let st = resp.status();
    if st.is_redirection() {
        return Err(KetQuaDangNhapLai::ThatBai {
            ma_loi: "chuyen_huong_khong_cho_phep".to_string(),
        });
    }
    if st.as_u16() >= 400_u16 {
        let con_lai = thoi_gian_con_lai(deadline)?;
        let json_opt =
            match tokio::time::timeout(con_lai, doc_json_co_tran(resp, TOI_DA_PHAN_HOI_DV)).await {
                Ok(Ok(v)) => Some(v),
                Ok(Err(_)) => None,
                Err(_) => {
                    return Err(KetQuaDangNhapLai::ThatBai {
                        ma_loi: "het_gio_dang_nhap".to_string(),
                    });
                }
            };
        return Err(KetQuaDangNhapLai::ThatBai {
            ma_loi: phan_loai_ma_http_dv(st, json_opt.as_ref()),
        });
    }

    let con_lai = thoi_gian_con_lai(deadline)?;
    match tokio::time::timeout(con_lai, doc_json_co_tran(resp, TOI_DA_PHAN_HOI_DV)).await {
        Ok(Ok(v)) => Ok(v),
        Ok(Err(_)) => Err(KetQuaDangNhapLai::ThatBai {
            ma_loi: "phan_hoi_dv_khong_hop_le".to_string(),
        }),
        Err(_) => Err(KetQuaDangNhapLai::ThatBai {
            ma_loi: "het_gio_dang_nhap".to_string(),
        }),
    }
}

/// Gọi 3 bước `onboard` -> `onboard-status` -> `cookies` trên `dich-vu/may-dang-nhap`.
pub async fn goi_dang_nhap_lai_may_dang_nhap(ts: &ThamSoDangNhapLai<'_>) -> KetQuaDangNhapLai {
    let cho_an_toan = ts.cho_toi_da.min(Duration::from_secs(3600_u64));
    let deadline = Instant::now()
        .checked_add(cho_an_toan)
        .unwrap_or_else(|| Instant::now() + Duration::from_secs(180_u64));
    let ho_so = match ts.tai_khoan.ho_so.as_deref() {
        Some(hs) => match kiem_ho_so_hop_le(hs) {
            Ok(h) => h,
            Err(_) => {
                return KetQuaDangNhapLai::ThatBai {
                    ma_loi: "ho_so_khong_hop_le".to_string(),
                };
            }
        },
        None => match suy_ho_so_dang_nhap_lai(&ts.tai_khoan.email) {
            Ok(h) => h,
            Err(_) => {
                return KetQuaDangNhapLai::ThatBai {
                    ma_loi: "ho_so_khong_hop_le".to_string(),
                };
            }
        },
    };

    let khoa_sach = ts.cau_hinh_dv.khoa_dich_vu.trim();
    if khoa_sach.is_empty() || !khoa_sach.bytes().all(|b| matches!(b, 0x21_u8..=0x7e_u8)) {
        return KetQuaDangNhapLai::ThatBai {
            ma_loi: "sai_khoa_dich_vu".to_string(),
        };
    }
    let auth_str = format!("Bearer {khoa_sach}");
    let Ok(auth_header) = reqwest::header::HeaderValue::from_str(&auth_str) else {
        return KetQuaDangNhapLai::ThatBai {
            ma_loi: "sai_khoa_dich_vu".to_string(),
        };
    };

    let (client, base) = match tokio::time::timeout_at(
        deadline.into(), tao_client_dv_an_toan(ts),
    ).await {
        Ok(Ok(cap)) => cap,
        Ok(Err(_)) => {
            return KetQuaDangNhapLai::ThatBai {
                ma_loi: "url_dich_vu_bi_chan".to_string(),
            };
        }
        Err(_) => return KetQuaDangNhapLai::ThatBai {
            ma_loi: "het_gio_dang_nhap".to_string(),
        },
    };

    // Bước 1: POST /v1/gemini-web/onboard
    let url_onboard = format!("{base}/v1/gemini-web/onboard");
    let than = serde_json::json!({
        "profile": ho_so,
        "email": ts.tai_khoan.email,
        "password": ts.tai_khoan.mat_khau,
        "totp_secret": ts.tai_khoan.totp_secret,
    });
    let resp_onboard = match gui_co_han(
        client
            .post(&url_onboard)
            .header(AUTHORIZATION, &auth_header)
            .json(&than),
        deadline,
    )
    .await
    {
        Ok(r) => r,
        Err(kq) => return kq,
    };

    let val_onboard = match doc_json_co_han(resp_onboard, deadline).await {
        Ok(v) => v,
        Err(kq) => return kq,
    };

    let state_dau = doc_state_tu_json(&val_onboard);
    let mut can_poll = true;
    match state_dau.as_str() {
        "pending" | "starting" | "running" => {}
        "success" => can_poll = false,
        "need_captcha" | "need_code" | "need_tap" | "need_human" | "need_manual" => {
            return KetQuaDangNhapLai::CanNguoi {
                ma_loi: ma_loi_can_nguoi(&val_onboard, &state_dau),
            };
        }
        "failed" | "error" => {
            return KetQuaDangNhapLai::ThatBai {
                ma_loi: "dang_nhap_that_bai".to_string(),
            };
        }
        _ => {
            return KetQuaDangNhapLai::ThatBai {
                ma_loi: "trang_thai_khong_hop_le".to_string(),
            };
        }
    }

    // Bước 2: Poll GET /v1/gemini-web/{ho_so}/onboard-status
    if can_poll {
        let buoc_poll = Duration::from_millis(ts.poll_ms.max(10_u64));
        let url_status = format!("{base}/v1/gemini-web/{ho_so}/onboard-status");

        loop {
            let con_lai = match thoi_gian_con_lai(deadline) {
                Ok(d) => d,
                Err(kq) => return kq,
            };
            tokio::time::sleep(buoc_poll.min(con_lai)).await;

            let resp_status = match gui_co_han(
                client.get(&url_status).header(AUTHORIZATION, &auth_header),
                deadline,
            )
            .await
            {
                Ok(r) => r,
                Err(kq) => return kq,
            };

            let val_status = match doc_json_co_han(resp_status, deadline).await {
                Ok(v) => v,
                Err(kq) => return kq,
            };

            let state = doc_state_tu_json(&val_status);
            match state.as_str() {
                "pending" | "starting" | "running" => {}
                "success" => break,
                "need_captcha" | "need_code" | "need_tap" | "need_human" | "need_manual" => {
                    return KetQuaDangNhapLai::CanNguoi {
                        ma_loi: ma_loi_can_nguoi(&val_status, &state),
                    };
                }
                "failed" | "error" => {
                    return KetQuaDangNhapLai::ThatBai {
                        ma_loi: "dang_nhap_that_bai".to_string(),
                    };
                }
                _ => {
                    return KetQuaDangNhapLai::ThatBai {
                        ma_loi: "trang_thai_khong_hop_le".to_string(),
                    };
                }
            }
        }
    }

    // Bước 3: GET /v1/gemini-web/{ho_so}/cookies (thử lại ngắn khi dịch vụ vừa đóng trình duyệt trả 429)
    let url_cookies = format!("{base}/v1/gemini-web/{ho_so}/cookies");
    let buoc_thu_lai = Duration::from_millis(ts.poll_ms.clamp(10_u64, 1500_u64));
    let mut val_cookies = None;
    for lan in 0_usize..3_usize {
        let resp_cookies = match gui_co_han(
            client.get(&url_cookies).header(AUTHORIZATION, &auth_header),
            deadline,
        )
        .await
        {
            Ok(r) => r,
            Err(kq) => return kq,
        };

        match doc_json_co_han(resp_cookies, deadline).await {
            Ok(v) => {
                val_cookies = Some(v);
                break;
            }
            Err(KetQuaDangNhapLai::ThatBai { ma_loi })
                if ma_loi == "dich_vu_ban" && lan < 2_usize =>
            {
                let con_lai = match thoi_gian_con_lai(deadline) {
                    Ok(d) => d,
                    Err(kq) => return kq,
                };
                tokio::time::sleep(buoc_thu_lai.min(con_lai)).await;
            }
            Err(kq) => return kq,
        }
    }
    let Some(val_cookies) = val_cookies else {
        return KetQuaDangNhapLai::ThatBai {
            ma_loi: "dich_vu_ban".to_string(),
        };
    };

    match trich_cookies_tu_json(&val_cookies) {
        Some((psid, psidts, cookies)) => KetQuaDangNhapLai::ThanhCong {
            psid,
            psidts,
            cookies,
            ho_so,
        },
        None => KetQuaDangNhapLai::ThatBai {
            ma_loi: "thieu_cookie_psid".to_string(),
        },
    }
}

// ---------------------------------------------------------------------------
// 4. Ghi nhật ký kênh `gemini_web`
// ---------------------------------------------------------------------------

enum TrangThaiChuoiNhatKy {
    ChuaCoChuoi,
    CoBam(String),
    KhongXacDinh,
}

fn doc_bam_co_nho(
    p: &Path,
    nho: &mut Option<(DauTepNhatKy, bool)>,
) -> TrangThaiChuoiNhatKy {
    let dau = fs::symlink_metadata(p).ok().and_then(|m| dau_tep_nhat_ky(p, &m));
    if let (Some(dau), Some((dau_nho, chua_co_chuoi))) = (&dau, nho.as_ref())
        && dau == dau_nho
    {
        // Tệp không đổi kể từ lần kiểm trước thì không quét lại dưới khoá,
        // kể cả khi lần trước không xác định được chuỗi băm.
        return if *chua_co_chuoi {
            TrangThaiChuoiNhatKy::ChuaCoChuoi
        } else {
            TrangThaiChuoiNhatKy::KhongXacDinh
        };
    }
    let trang_thai = doc_bam_dong_cuoi(p);
    *nho = match &trang_thai {
        TrangThaiChuoiNhatKy::ChuaCoChuoi => dau.map(|d| (d, true)),
        TrangThaiChuoiNhatKy::KhongXacDinh => dau.map(|d| (d, false)),
        TrangThaiChuoiNhatKy::CoBam(_) => None,
    };
    trang_thai
}

fn doc_bam_dong_cuoi(p: &Path) -> TrangThaiChuoiNhatKy {
    match fs::symlink_metadata(p) {
        Ok(meta) if meta.file_type().is_symlink() || !meta.is_file() => {
            return TrangThaiChuoiNhatKy::KhongXacDinh;
        }
        Err(e) if e.kind() == ErrorKind::NotFound => {
            return TrangThaiChuoiNhatKy::ChuaCoChuoi;
        }
        Err(_) => return TrangThaiChuoiNhatKy::KhongXacDinh,
        Ok(_) => {}
    }

    let mut f = match File::open(p) {
        Ok(f) => f,
        Err(e) if e.kind() == ErrorKind::NotFound => {
            return TrangThaiChuoiNhatKy::ChuaCoChuoi;
        }
        Err(_) => return TrangThaiChuoiNhatKy::KhongXacDinh,
    };
    let Ok(meta) = f.metadata() else {
        return TrangThaiChuoiNhatKy::KhongXacDinh;
    };
    if !meta.is_file() {
        return TrangThaiChuoiNhatKy::KhongXacDinh;
    }
    let co_tep = meta.len();
    if co_tep == 0_u64 {
        return TrangThaiChuoiNhatKy::ChuaCoChuoi;
    }
    let bi_cat_dau = co_tep > TOI_DA_DUOI_NHAT_KY;
    if bi_cat_dau && f.seek(SeekFrom::End(-TOI_DA_DUOI_NHAT_KY_I64)).is_err() {
        return TrangThaiChuoiNhatKy::KhongXacDinh;
    }
    let mut buf = Vec::new();
    if (&mut f).take(TOI_DA_DUOI_NHAT_KY).read_to_end(&mut buf).is_err() {
        return TrangThaiChuoiNhatKy::KhongXacDinh;
    }
    let text = String::from_utf8_lossy(&buf);
    if text.trim().is_empty() {
        return if bi_cat_dau {
            TrangThaiChuoiNhatKy::KhongXacDinh
        } else {
            TrangThaiChuoiNhatKy::ChuaCoChuoi
        };
    }

    let mut cac_dong: Vec<&str> = text.lines().collect();
    if bi_cat_dau && !cac_dong.is_empty() {
        cac_dong.remove(0_usize);
    }

    let mut thay_dong_co_du_lieu = false;
    let mut co_dong_khong_hop_le = false;
    for dong in cac_dong.into_iter().rev().map(str::trim) {
        if dong.is_empty() {
            continue;
        }
        thay_dong_co_du_lieu = true;
        let Ok(val) = serde_json::from_str::<Value>(dong) else {
            co_dong_khong_hop_le = true;
            continue;
        };
        let Some(obj) = val.as_object() else {
            co_dong_khong_hop_le = true;
            continue;
        };
        if let Some(bam) = obj
            .get("bam")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            return TrangThaiChuoiNhatKy::CoBam(bam.to_string());
        }
    }

    if co_dong_khong_hop_le || !thay_dong_co_du_lieu {
        return TrangThaiChuoiNhatKy::KhongXacDinh;
    }
    if bi_cat_dau {
        use std::io::{BufRead, BufReader};
        if f.rewind().is_err() {
            return TrangThaiChuoiNhatKy::KhongXacDinh;
        }
        // Kiểm cả dòng vắt qua ranh giới phần đuôi đã đọc.
        let mut dau = BufReader::new(f);
        let mut con = co_tep - TOI_DA_DUOI_NHAT_KY + 1;
        let mut dong = String::new();
        while con > 0 {
            dong.clear();
            let Ok(n) = (&mut dau).take(TOI_DA_DUOI_NHAT_KY).read_line(&mut dong) else {
                return TrangThaiChuoiNhatKy::KhongXacDinh;
            };
            if !dong.ends_with('\n') {
                return TrangThaiChuoiNhatKy::KhongXacDinh;
            }
            con = con.saturating_sub(n as u64);
            if !dong.trim().is_empty()
                && !serde_json::from_str::<Value>(&dong)
                    .is_ok_and(|v| v.is_object() && v.get("bam").is_none())
            {
                return TrangThaiChuoiNhatKy::KhongXacDinh;
            }
        }
    }
    TrangThaiChuoiNhatKy::ChuaCoChuoi
}

fn tao_thu_muc_nhat_ky(data_dir: &Path) -> Result<PathBuf, String> {
    let tm = duong_an_toan_trong_goc(data_dir, "nhat_ky")?;
    tao_thu_muc_rieng_0700(&tm)?;
    duong_an_toan_trong_goc(data_dir, "nhat_ky")
}

fn ghi_noi_dong(p: &Path, dong: &str) -> Result<(), String> {
    ghi_noi_dong_co_nho(p, dong, &mut None)
}

fn ghi_noi_dong_co_nho(
    p: &Path,
    dong: &str,
    nho: &mut Option<(DauTepNhatKy, bool)>,
) -> Result<(), String> {
    match fs::symlink_metadata(p) {
        Ok(meta) => {
            if meta.file_type().is_symlink() || !meta.is_file() {
                return Err("Tệp nhật ký không phải tệp thường hợp lệ".to_string());
            }
        }
        Err(e) if e.kind() == ErrorKind::NotFound => {}
        Err(e) => return Err(format!("Không kiểm tra được tệp nhật ký: {e}")),
    }

    let mut opts = OpenOptions::new();
    opts.create(true).append(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600_u32);
    }

    let mut f = opts
        .open(p)
        .map_err(|e| format!("Không mở được tệp nhật ký: {e}"))?;
    let meta = f.metadata().map_err(|e| format!("Không kiểm tra được tệp nhật ký: {e}"))?;
    let da_kiem = nho
        .as_ref()
        .is_some_and(|(dau, chua_co_chuoi)| {
            *chua_co_chuoi && Some(dau) == dau_tep_nhat_ky(p, &meta).as_ref()
        });
    *nho = None;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = f.set_permissions(fs::Permissions::from_mode(0o600_u32));
    }
    let mut cuoi = [0_u8; 1];
    let mut co_moi = meta.len() + dong.len() as u64 + 1;
    if meta.len() > 0 {
        let mut doc = File::open(p)
            .map_err(|e| format!("Không mở được tệp nhật ký: {e}"))?;
        doc.seek(SeekFrom::End(-1)).and_then(|_| doc.read_exact(&mut cuoi))
            .map_err(|e| format!("Không đọc được cuối tệp nhật ký: {e}"))?;
        if cuoi[0] != b'\n' {
            f.write_all(b"\n").map_err(|e| format!("Không ghi được dòng nhật ký: {e}"))?;
            co_moi += 1;
        }
    }
    f.write_all(dong.as_bytes())
        .and_then(|()| f.write_all(b"\n"))
        .map_err(|e| format!("Không ghi được dòng nhật ký: {e}"))?;
    if da_kiem {
        *nho = f.metadata().ok()
            .filter(|m| m.len() == co_moi)
            .and_then(|m| dau_tep_nhat_ky(p, &m))
            .map(|dau| (dau, true));
    }
    Ok(())
}

fn lam_sach_chuoi_nhat_ky(raw: &str, tran_ky_tu: usize) -> String {
    raw.chars()
        .filter(|c| !c.is_control())
        .take(tran_ky_tu)
        .collect()
}

fn lam_sach_them_nhat_ky(them: Map<String, Value>) -> Map<String, Value> {
    // Làm sạch đệ quy mọi cấp, bỏ khoá nhạy cảm, giới hạn số mục,
    // độ sâu và cỡ toàn bộ để bí mật/dữ liệu lớn không vào nhật ký.
    fn nhay_cam(k: &str) -> bool {
        let k = k.to_ascii_lowercase();
        ["khoa", "token", "mat_khau", "password", "cookie", "secret", "bi_mat"]
            .iter().any(|m| k.contains(m))
    }
    fn sach(v: Value, sau: usize) -> Value {
        match v {
            Value::String(s) => Value::String(lam_sach_chuoi_nhat_ky(&s, 300_usize)),
            Value::Array(ds) if sau < 3 => Value::Array(
                ds.into_iter().take(20_usize).map(|x| sach(x, sau + 1)).collect()),
            Value::Object(obj) if sau < 3 => Value::Object(obj.into_iter()
                .take(20_usize)
                .filter(|(k, _)| !nhay_cam(k))
                .map(|(k, x)| (lam_sach_chuoi_nhat_ky(&k, 64_usize), sach(x, sau + 1)))
                .filter(|(k, _)| !k.is_empty())
                .collect()),
            Value::Array(_) | Value::Object(_) => Value::Null,
            khac => khac,
        }
    }
    let mut out = Map::new();
    for (k, v) in them.into_iter().take(20_usize) {
        if nhay_cam(&k) {
            continue;
        }
        let k_sach = lam_sach_chuoi_nhat_ky(&k, 64_usize);
        if k_sach.is_empty() {
            continue;
        }
        out.insert(k_sach.clone(), sach(v, 0));
        if serde_json::to_string(&out).is_ok_and(|s| s.len() > 4096) {
            out.remove(&k_sach);
            break;
        }
    }
    out
}

fn format_iso_utc_micros() -> String {
    match SystemTime::now().duration_since(UNIX_EPOCH) {
        Ok(d) => {
            let secs = i64::try_from(d.as_secs()).unwrap_or(i64::MAX);
            let base = format_iso_utc(secs);
            let micros = d.subsec_micros();
            let khong_z = base.strip_suffix('Z').unwrap_or(&base);
            format!("{khong_z}.{micros:06}Z")
        }
        Err(_) => {
            let base = format_iso_utc(unix_now_secs());
            let khong_z = base.strip_suffix('Z').unwrap_or(&base);
            format!("{khong_z}.000000Z")
        }
    }
}

/// Ghi nhật ký kênh `gemini_web`, bảo toàn chuỗi băm Python trong `nhat_ky/nhat_ky.jsonl`.
///
/// Nếu `nhat_ky/nhat_ky.jsonl` (hoặc bản xoay vòng `nhat_ky/nhat_ky.1.jsonl`) đã có `"bam"`
/// trên dòng cuối nhưng `bo_bam` trả `Err`, bản ghi sẽ được ghi sang `nhat_ky/gemini_web.jsonl`
/// để không làm đứt chuỗi băm.
pub fn ghi_nhat_ky_gemini(
    data_dir: &Path,
    bo_bam: &dyn BoBamSha256,
    muc: &str,
    tom_tat: &str,
    them: Map<String, Value>,
) {
    let muc_sach = match muc {
        "thong_tin" | "canh_bao" | "loi" => muc,
        _ => "thong_tin",
    };
    let tom_tat_sach = lam_sach_chuoi_nhat_ky(tom_tat, 300_usize);
    let them_sach = lam_sach_them_nhat_ky(them);

    if matches!(muc_sach, "canh_bao" | "loi") {
        tracing::warn!(muc = muc_sach, tom_tat = %tom_tat_sach, "gemini-web");
    } else {
        tracing::info!(muc = muc_sach, tom_tat = %tom_tat_sach, "gemini-web");
    }

    let mut nho = KHOA_NHAT_KY.lock().unwrap_or_else(|e| e.into_inner());
    if let Err(e) = tao_thu_muc_nhat_ky(data_dir) {
        tracing::warn!(loi = %e, "gemini-web: bỏ qua ghi nhật ký");
        return;
    }

    let Ok(duong_chinh) = duong_an_toan_trong_goc(data_dir, "nhat_ky/nhat_ky.jsonl") else {
        tracing::warn!("gemini-web: đường dẫn nhat_ky/nhat_ky.jsonl không an toàn");
        return;
    };
    let Ok(duong_xoay_1) = duong_an_toan_trong_goc(data_dir, "nhat_ky/nhat_ky.1.jsonl") else {
        tracing::warn!("gemini-web: đường dẫn nhat_ky/nhat_ky.1.jsonl không an toàn");
        return;
    };
    let Ok(duong_phu) = duong_an_toan_trong_goc(data_dir, "nhat_ky/gemini_web.jsonl") else {
        tracing::warn!("gemini-web: đường dẫn nhat_ky/gemini_web.jsonl không an toàn");
        return;
    };

    let mut ban_ghi = Map::new();
    ban_ghi.insert("luc".to_string(), Value::String(format_iso_utc_micros()));
    ban_ghi.insert("kenh".to_string(), Value::String("gemini_web".to_string()));
    ban_ghi.insert("muc".to_string(), Value::String(muc_sach.to_string()));
    ban_ghi.insert("tom_tat".to_string(), Value::String(tom_tat_sach));
    ban_ghi.insert("ms".to_string(), Value::Null);
    ban_ghi.insert("them".to_string(), Value::Object(them_sach));

    let trang_thai_chuoi = match doc_bam_co_nho(&duong_chinh, &mut nho[0]) {
        TrangThaiChuoiNhatKy::ChuaCoChuoi => doc_bam_co_nho(&duong_xoay_1, &mut nho[1]),
        khac => khac,
    };

    let ket_qua = match trang_thai_chuoi {
        TrangThaiChuoiNhatKy::ChuaCoChuoi => serde_json::to_string(&Value::Object(ban_ghi))
            .map_err(|_| "Không tuần tự hoá được bản ghi nhật ký".to_string())
            .and_then(|dong| ghi_noi_dong_co_nho(&duong_chinh, &dong, &mut nho[0])),
        TrangThaiChuoiNhatKy::KhongXacDinh => serde_json::to_string(&Value::Object(ban_ghi))
            .map_err(|_| "Không tuần tự hoá được bản ghi nhật ký".to_string())
            .and_then(|dong| ghi_noi_dong(&duong_phu, &dong)),
        TrangThaiChuoiNhatKy::CoBam(truoc) => {
            ban_ghi.insert("truoc".to_string(), Value::String(truoc.clone()));
            let chuan = match serde_json::to_string(&Value::Object(ban_ghi.clone())) {
                Ok(s) => s,
                Err(_) => {
                    tracing::warn!("gemini-web: không tuần tự hoá được bản ghi nhật ký");
                    return;
                }
            };
            let dau_vao = format!("{truoc}{chuan}");
            match bo_bam.bam_hex(dau_vao.as_bytes()) {
                Ok(bam) => {
                    ban_ghi.insert("bam".to_string(), Value::String(bam));
                    serde_json::to_string(&Value::Object(ban_ghi))
                        .map_err(|_| "Không tuần tự hoá được bản ghi nhật ký".to_string())
                        .and_then(|dong| ghi_noi_dong(&duong_chinh, &dong))
                }
                Err(_) => {
                    ban_ghi.remove("truoc");
                    serde_json::to_string(&Value::Object(ban_ghi))
                        .map_err(|_| "Không tuần tự hoá được bản ghi nhật ký".to_string())
                        .and_then(|dong| ghi_noi_dong(&duong_phu, &dong))
                }
            }
        }
    };

    if let Err(e) = ket_qua {
        tracing::warn!(loi = %e, "gemini-web: ghi nhật ký thất bại");
    }
}

// ---------------------------------------------------------------------------
// 5. Unit tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    use crate::crypto::{BoBamChuaDuyet, PHIEN_BAN_MA_HOA};

    static DEM_THU_MUC_TEST: AtomicU64 = AtomicU64::new(0_u64);

    struct ThuMucTam {
        duong: PathBuf,
    }

    impl ThuMucTam {
        fn tao(nhan: &str) -> Self {
            let dem = DEM_THU_MUC_TEST.fetch_add(1_u64, Ordering::Relaxed);
            let ten = format!("w2a-khoi-phuc-{nhan}-{}-{dem}", std::process::id());
            let duong = std::env::temp_dir().join(ten);
            let _ = fs::remove_dir_all(&duong);
            fs::create_dir_all(&duong).expect("tao thu muc tam");
            Self { duong }
        }
    }

    impl Drop for ThuMucTam {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.duong);
        }
    }

    struct BoGiaiMaStub {
        aad_mong_doi: &'static [u8],
    }

    impl BoGiaiMaKhoa for BoGiaiMaStub {
        fn giai_ma(
            &self,
            _khoa: &[u8; 32],
            _nonce: &[u8; 12],
            ban_ma_va_tag: &[u8],
            aad: &[u8],
        ) -> Result<Vec<u8>, String> {
            assert_eq!(aad, self.aad_mong_doi, "AAD khong khop");
            if ban_ma_va_tag.len() < 16_usize {
                return Err("ban ma qua ngan".to_string());
            }
            Ok(ban_ma_va_tag[..ban_ma_va_tag.len() - 16_usize].to_vec())
        }
    }

    struct BoBamGia;

    impl BoBamSha256 for BoBamGia {
        fn bam_hex(&self, du_lieu: &[u8]) -> Result<String, String> {
            let s = std::str::from_utf8(du_lieu).expect("utf8");
            assert!(s.starts_with("abc123{"), "dau vao bam phai bat dau bang truoc+json");
            Ok("deadbeef".to_string())
        }
    }

    #[test]
    fn test_ghi_doc_cookies_ben_nguyen_tu_va_quyen_0600() {
        let tm = ThuMucTam::tao("cookies-ben");
        assert!(doc_cookies_ben(&tm.duong).expect("doc rong").is_none());

        let ds = vec![BanGhiCookieBen {
            chi_so_goc: 0_usize,
            id_mo: "tk-001".to_string(),
            email: Some("nguoidung@example.com".to_string()),
            ho_so: Some("google-nguoidung".to_string()),
            cookie: "__Secure-1PSID=psid-gia-cu-001; __Secure-1PSIDTS=ts-gia-moi-002".to_string(),
            cap_nhat_luc: 1_700_000_000_i64,
        }];
        ghi_cookies_ben_nguyen_tu(&tm.duong, &ds).expect("ghi lan 1");

        let (kho, _mtime) = doc_cookies_ben(&tm.duong)
            .expect("doc ok")
            .expect("phai co kho");
        assert_eq!(kho.phien_ban, 1_u32);
        assert_eq!(kho.tai_khoan.len(), 1_usize);
        assert_eq!(kho.tai_khoan[0].id_mo, "tk-001");
        assert_eq!(
            kho.tai_khoan[0].cookie,
            "__Secure-1PSID=psid-gia-cu-001; __Secure-1PSIDTS=ts-gia-moi-002"
        );

        let dbg = format!("{kho:?}");
        assert!(!dbg.contains("psid-gia-cu-001"));
        assert!(!dbg.contains("ts-gia-moi-002"));
        assert!(!dbg.contains("nguoidung@example.com"));

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let p_tep = tm.duong.join(REL_TEP_COOKIE_BEN);
            let mode_tep = fs::symlink_metadata(&p_tep)
                .expect("meta tep")
                .permissions()
                .mode()
                & 0o777_u32;
            assert_eq!(mode_tep & 0o077_u32, 0_u32);

            let p_tm = tm.duong.join(REL_THU_MUC_COOKIE_BEN);
            let mode_tm = fs::symlink_metadata(&p_tm)
                .expect("meta thu muc")
                .permissions()
                .mode()
                & 0o777_u32;
            assert_eq!(mode_tm, 0o700_u32);
        }

        let con_tam = fs::read_dir(tm.duong.join(REL_THU_MUC_COOKIE_BEN))
            .expect("doc thu muc")
            .filter_map(Result::ok)
            .any(|e| {
                e.file_name()
                    .to_str()
                    .is_some_and(|n| n.ends_with(".tam"))
            });
        assert!(!con_tam, "khong duoc con tep tam");
    }

    #[cfg(unix)]
    #[test]
    fn test_tu_choi_symlink_cookies_ben() {
        let tm = ThuMucTam::tao("symlink");
        let tm_cookie = tm.duong.join(REL_THU_MUC_COOKIE_BEN);
        fs::create_dir_all(&tm_cookie).expect("tao tm");

        let muc_tieu = tm.duong.join("dich_gia.json");
        fs::write(&muc_tieu, b"{}").expect("ghi dich gia");
        let link = tm.duong.join(REL_TEP_COOKIE_BEN);
        std::os::unix::fs::symlink(&muc_tieu, &link).expect("tao symlink");

        assert!(doc_cookies_ben(&tm.duong).is_err());
        assert!(ghi_cookies_ben_nguyen_tu(&tm.duong, &[]).is_err());
    }

    #[test]
    fn test_nen_uu_tien_ban_ben() {
        let t0 = UNIX_EPOCH + Duration::from_secs(1_000_u64);
        let t1 = UNIX_EPOCH + Duration::from_secs(2_000_u64);
        assert!(nen_uu_tien_ban_ben(t0, None));
        assert!(nen_uu_tien_ban_ben(t1, Some(t0)));
        assert!(nen_uu_tien_ban_ben(t0, Some(t0)));
        assert!(!nen_uu_tien_ban_ben(t0, Some(t1)));
    }

    #[test]
    fn test_doc_tai_khoan_da_luu_ban_ro_va_w2a1() {
        let tm = ThuMucTam::tao("tai-khoan-luu");
        let tm_bi_mat = tm.duong.join(REL_THU_MUC_BI_MAT);
        fs::create_dir_all(&tm_bi_mat).expect("tao bi_mat");

        let json_goc = serde_json::json!({
            "b_google": {
                "nhom": "google",
                "email": "userb@example.com",
                "kieu_bi_mat": "mat_khau",
                "bi_mat": "mat-khau-gia-test-01",
                "totp_secret": "AAAAAAAAAAAAAAAA",
                "ho_so_google": "google-userb"
            },
            "a_gemini": {
                "module_id": "gemini-web",
                "email": "usera@example.com",
                "cach_dang_nhap": "google",
                "ho_so_google": "Google-UserA"
            },
            "c_nhap": {
                "module_id": "gemini-web",
                "loai": "nhap",
                "email": "nhap@example.com",
                "mat_khau": "mat-khau-gia-test-02"
            },
            "d_tam_dung": {
                "module_id": "gemini-web",
                "trang_thai": "tam_dung",
                "email": "dung@example.com",
                "mat_khau": "mat-khau-gia-test-03"
            },
            "e_khac": {
                "module_id": "openai",
                "email": "khac@example.com",
                "mat_khau": "mat-khau-gia-test-04"
            },
            "f_dung_cho": {
                "dung_cho": ["gemini"],
                "email": "userf@example.com",
                "mat_khau": "mat-khau-gia-test-05"
            },
            "g_dich_dung_gemini": {
                "nhom": "google",
                "dich_dung": "gemini",
                "email": "userg@example.com",
                "mat_khau": "mat-khau-gia-test-06"
            },
            "h_chi_antigravity": {
                "nhom": "google",
                "dich_dung": "antigravity",
                "email": "userh@example.com",
                "mat_khau": "mat-khau-gia-test-07"
            },
            "i_khoa_api": {
                "nhom": "google",
                "kieu_bi_mat": "khoa_api",
                "email": "useri@example.com",
                "mat_khau": "mat-khau-gia-test-08"
            },
            "j_can_xac_minh_dt": {
                "nhom": "google",
                "dich_dung": "gemini",
                "email": "userj@example.com",
                "mat_khau": "mat-khau-gia-test-09",
                "trang_thai_duong": {
                    "gemini": {
                        "trang_thai": "can_xac_minh_dien_thoai"
                    }
                }
            }
        });
        let raw_json = serde_json::to_vec(&json_goc).expect("serialize");
        let duong_tep = tm.duong.join(REL_TAI_KHOAN_DA_LUU);
        fs::write(&duong_tep, &raw_json).expect("ghi ban ro");

        // 1. Bản rõ
        let mut ch_ro = CauHinh::tu_tra_cuu(|_| None);
        ch_ro.data_dir = tm.duong.clone();
        let ds_ro =
            doc_tai_khoan_da_luu_gemini(&ch_ro, &BoGiaiMaStub { aad_mong_doi: b"" })
                .expect("doc ban ro");
        assert_eq!(ds_ro.len(), 4_usize);
        assert_eq!(ds_ro[0].id, "a_gemini");
        assert_eq!(ds_ro[0].ho_so.as_deref(), Some("Google-UserA"));
        assert_eq!(ds_ro[1].id, "b_google");
        assert_eq!(ds_ro[1].ho_so.as_deref(), Some("google-userb"));
        assert_eq!(ds_ro[1].mat_khau, "mat-khau-gia-test-01");
        assert_eq!(ds_ro[2].id, "f_dung_cho");
        assert_eq!(ds_ro[3].id, "g_dich_dung_gemini");

        let dbg = format!("{:?}", ds_ro[1]);
        assert!(!dbg.contains("mat-khau-gia-test-01"));
        assert!(!dbg.contains("AAAAAAAAAAAAAAAA"));
        assert!(!dbg.contains("userb@example.com"));
        assert!(dbg.contains("…***@example.com"));

        // 2. Bản mã hoá W2A1 kiểm AAD
        let mut goi = Vec::new();
        goi.extend_from_slice(TIEN_TO_MA_HOA);
        goi.push(PHIEN_BAN_MA_HOA);
        goi.extend_from_slice(&[1_u8; 12]);
        goi.extend_from_slice(&raw_json);
        goi.extend_from_slice(&[2_u8; 16]);
        fs::write(&duong_tep, &goi).expect("ghi w2a1");

        let mut ch_ma = CauHinh::tu_tra_cuu(|_| None);
        ch_ma.data_dir = tm.duong.clone();
        ch_ma.khoa_chinh =
            Some("00112233445566778899aabbccddeeff0102030405060708090a0b0c0d0e0f10".to_string());
        let bo_gm = BoGiaiMaStub {
            aad_mong_doi: b"bi_mat/_tai_khoan_da_luu.json",
        };
        let ds_ma = doc_tai_khoan_da_luu_gemini(&ch_ma, &bo_gm).expect("doc w2a1");
        assert_eq!(ds_ma.len(), 4_usize);
        assert_eq!(ds_ma[1].id, "b_google");
    }

    #[test]
    fn test_tai_khoan_da_luu_chi_giu_ho_so_co_bang_chung() {
        let tm = ThuMucTam::tao("ho-so-cu");
        fs::create_dir_all(tm.duong.join(REL_THU_MUC_BI_MAT)).expect("tao bi_mat");
        let tk = |email: &str| {
            serde_json::json!({"nhom": "google", "email": email, "cach_dang_nhap": "google"})
        };
        let kho = serde_json::json!({
            "a": tk("rieng.le@example.com"),
            "b": tk("a.b@example.com"),
            "c": tk("a-b@example.com"),
            "d": {"nhom": "google", "email": "d@example.com", "cach_dang_nhap": "google",
                  "ho_so_google": null, "ho_so": "google-rieng-d"},
            "e": {"nhom": "google", "email": "e@example.com", "cach_dang_nhap": "google",
                  "ho_so_google": null, "ho_so": "google-chinh-f"},
            "f": {"nhom": "google", "email": "f@example.com", "cach_dang_nhap": "google",
                  "ho_so_google": "google-chinh-f"},
            "g": {"nhom": "google", "email": "g@example.com", "cach_dang_nhap": "google",
                  "ho_so_google": null, "ho_so": "google-chung"},
            "h": {"nhom": "google", "email": "h@example.com", "cach_dang_nhap": "google",
                  "ho_so_google": null, "ho_so": "google-chung"},
            "i": tk("i@example.com")
        });
        fs::write(tm.duong.join(REL_TAI_KHOAN_DA_LUU), kho.to_string()).expect("ghi kho");
        // Chỉ b có ánh xạ đã lưu chứng minh hồ sơ cũ là của b; thêm c trùng
        // tên tự suy kiểu cũ không làm b mất hồ sơ, còn a và c không tự nhận
        // tên cũ chỉ vì hiện không trùng ai.
        let tm_metadata = tm.duong.join("bi_mat/mo-dun/gemini-web");
        fs::create_dir_all(&tm_metadata).expect("tao metadata");
        fs::write(
            tm_metadata.join("tai_khoan.json"),
            serde_json::json!({"ban_ghi": {
                "id-b": {"email": "a.b@example.com", "ho_so": "google-a-b"},
                "id-i": {"email": "i@example.com", "ho_so": "google-chinh-f"}}})
            .to_string(),
        )
        .expect("ghi metadata");
        let mut ch = CauHinh::tu_tra_cuu(|_| None);
        ch.data_dir = tm.duong.clone();

        let ds = doc_tai_khoan_da_luu_gemini(&ch, &BoGiaiMaStub { aad_mong_doi: b"" })
            .expect("doc kho");
        assert!(ds[0].ho_so.is_none(), "ten tu suy khong phai bang chung");
        assert_eq!(ds[1].ho_so.as_deref(), Some("google-a-b"));
        assert!(ds[2].ho_so.is_none());
        assert_eq!(ds[3].ho_so.as_deref(), Some("google-rieng-d"));
        assert!(ds[4].ho_so.is_none(), "du phong trung ten chinh cua f");
        assert_eq!(ds[5].ho_so.as_deref(), Some("google-chinh-f"));
        assert!(ds[6].ho_so.is_none() && ds[7].ho_so.is_none(), "hai email cùng tên dự phòng thì không ai giữ");
        assert!(ds[8].ho_so.is_none(), "ánh xạ cũ trỏ vào hồ sơ chính của f");
    }

    #[test]
    fn test_uu_tien_ho_so_cau_hinh_rieng_hon_metadata_cu() {
        let tm = ThuMucTam::tao("ho-so-hien-tai");
        let tm_metadata = tm.duong.join("bi_mat/mo-dun/gemini-web");
        fs::create_dir_all(&tm_metadata).expect("tạo thư mục metadata");
        let email = "tai-khoan-gia@example.invalid";
        let kho = serde_json::json!({"gia": {
            "nhom": "google",
            "email": email,
            "cach_dang_nhap": "google",
            "ho_so": "google-hien-tai"
        }});
        fs::write(tm.duong.join(REL_TAI_KHOAN_DA_LUU), kho.to_string()).expect("ghi kho");
        let metadata = serde_json::json!({"ban_ghi": {
            "id-gia": {"email": email, "ho_so": "google-cu"}
        }});
        fs::write(tm_metadata.join("tai_khoan.json"), metadata.to_string())
            .expect("ghi metadata");
        let mut ch = CauHinh::tu_tra_cuu(|_| None);
        ch.data_dir = tm.duong.clone();

        let ds = doc_tai_khoan_da_luu_gemini(&ch, &BoGiaiMaStub { aad_mong_doi: b"" })
            .expect("đọc kho");
        assert_eq!(ds.len(), 1);
        assert_eq!(ds[0].ho_so.as_deref(), Some("google-hien-tai"));
    }

    #[test]
    fn test_kiem_ho_so_va_suy_tu_email() {
        assert_eq!(
            kiem_ho_so_hop_le("google-test").expect("ok"),
            "google-test"
        );
        assert_eq!(kiem_ho_so_hop_le("Google-Work").expect("ok"), "Google-Work");
        assert_eq!(kiem_ho_so_hop_le("_hs_1-2").expect("ok"), "_hs_1-2");
        assert_eq!(kiem_ho_so_hop_le("a").expect("ok"), "a");

        for sai in [
            "",
            "../x",
            "a/b",
            "a\\b",
            "a..b",
            "acc_1.2-3",
            "a%20b",
            "a?x=1",
            "a#frag",
            "a b",
            "a\nb",
        ] {
            assert!(kiem_ho_so_hop_le(sai).is_err(), "phai chan: {sai}");
        }
        let qua_dai = "a".repeat(65_usize);
        assert!(kiem_ho_so_hop_le(&qua_dai).is_err());

        assert_eq!(
            suy_ho_so_tu_email("User.Name+tag@example.com").expect("suy"),
            "google-user-name-tag"
        );
        assert_eq!(
            suy_ho_so_tu_email("simple-profile").expect("khong co @"),
            "simple-profile"
        );
        assert!(suy_ho_so_tu_email("---@example.com").is_err());
        assert!(suy_ho_so_tu_email("@example.com").is_err());
        let email_dai = format!("{}@example.com", "a".repeat(100_usize));
        let ho_so_dai = suy_ho_so_tu_email(&email_dai).expect("cat ngan");
        assert!(ho_so_dai.len() <= 64_usize);
    }

    #[test]
    fn test_ghi_nhat_ky_bao_toan_chuoi_bam_python() {
        let tm = ThuMucTam::tao("nhat-ky");
        let tm_nk = tm.duong.join("nhat_ky");
        fs::create_dir_all(&tm_nk).expect("tao nhat_ky");

        let p_chinh = tm_nk.join("nhat_ky.jsonl");
        let dong_goc = r#"{"luc":"2026-01-01T00:00:00Z","kenh":"he_thong","muc":"thong_tin","tom_tat":"khoi tao","bam":"abc123"}"#;
        fs::write(&p_chinh, format!("{dong_goc}\n")).expect("ghi dong goc");

        let mut them = Map::new();
        them.insert("ho_so".to_string(), Value::String("google-test".to_string()));
        ghi_nhat_ky_gemini(
            &tm.duong,
            &BoBamChuaDuyet,
            "canh_bao",
            "can dang nhap lai",
            them,
        );

        let noi_dung_chinh = fs::read_to_string(&p_chinh).expect("doc chinh");
        let cac_dong_chinh: Vec<&str> = noi_dung_chinh.lines().collect();
        assert_eq!(cac_dong_chinh.len(), 1_usize, "khong duoc chen dong hong");
        assert_eq!(cac_dong_chinh[0], dong_goc);

        let p_phu = tm_nk.join("gemini_web.jsonl");
        let noi_dung_phu = fs::read_to_string(&p_phu).expect("doc phu");
        let cac_dong_phu: Vec<&str> = noi_dung_phu.lines().collect();
        assert_eq!(cac_dong_phu.len(), 1_usize);
        let rec_phu: Value = serde_json::from_str(cac_dong_phu[0]).expect("json phu");
        assert_eq!(rec_phu.get("kenh").and_then(Value::as_str), Some("gemini_web"));
        assert_eq!(rec_phu.get("muc").and_then(Value::as_str), Some("canh_bao"));
        assert!(rec_phu.get("truoc").is_none());
        assert!(rec_phu.get("bam").is_none());

        // Khi co bo bam hop le -> noi chuoi vao nhat_ky.jsonl
        ghi_nhat_ky_gemini(
            &tm.duong,
            &BoBamGia,
            "thong_tin",
            "lam moi thanh cong",
            Map::new(),
        );
        let noi_dung_sau = fs::read_to_string(&p_chinh).expect("doc sau");
        let cac_dong_sau: Vec<&str> = noi_dung_sau.lines().collect();
        assert_eq!(cac_dong_sau.len(), 2_usize);
        let rec_moi: Value = serde_json::from_str(cac_dong_sau[1]).expect("json moi");
        assert_eq!(rec_moi.get("truoc").and_then(Value::as_str), Some("abc123"));
        assert_eq!(rec_moi.get("bam").and_then(Value::as_str), Some("deadbeef"));

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode_phu = fs::symlink_metadata(&p_phu)
                .expect("meta phu")
                .permissions()
                .mode()
                & 0o777_u32;
            assert_eq!(mode_phu & 0o077_u32, 0_u32);
        }
    }

    #[cfg(unix)]
    #[test]
    fn test_ghi_nhat_ky_phu_chi_co_quyen_ghi_va_thieu_xuong_dong() {
        use std::os::unix::fs::PermissionsExt;

        let tm = ThuMucTam::tao("nhat-ky-chi-ghi");
        let tm_nk = tm.duong.join("nhat_ky");
        fs::create_dir_all(&tm_nk).expect("tạo thư mục nhật ký");
        fs::write(tm_nk.join("nhat_ky.jsonl"), r#"{"bam":"abc123"}"#)
            .expect("ghi nhật ký có băm");
        let phu = tm_nk.join("gemini_web.jsonl");
        fs::write(&phu, r#"{"tom_tat":"cũ"}"#).expect("ghi dòng cũ");
        fs::set_permissions(&phu, fs::Permissions::from_mode(0o200)).expect("đặt quyền 0200");

        ghi_nhat_ky_gemini(&tm.duong, &BoBamChuaDuyet, "thong_tin", "mới", Map::new());

        let quyen = fs::metadata(&phu).expect("thông tin tệp").permissions().mode();
        assert_eq!(quyen & 0o777, 0o600);
        let noi_dung = fs::read_to_string(&phu).expect("đọc nhật ký phụ");
        let ds: Vec<Value> = noi_dung.lines()
            .map(|dong| serde_json::from_str(dong).expect("dòng JSON độc lập"))
            .collect();
        assert_eq!(ds.len(), 2);
        assert_eq!(ds[0]["tom_tat"], "cũ");
        assert_eq!(ds[1]["tom_tat"], "mới");
        assert!(noi_dung.ends_with('\n'));
    }

    #[test]
    fn test_doc_bam_dong_cuoi_bo_qua_dong_cuoi_hong_json_va_khong_xac_dinh() {
        let tm = ThuMucTam::tao("bam-dong-cuoi");
        let tm_nk = tm.duong.join("nhat_ky");
        fs::create_dir_all(&tm_nk).expect("tao nhat_ky");

        let p_chinh = tm_nk.join("nhat_ky.jsonl");
        let dong_bam = r#"{"luc":"2026-01-01T00:00:00Z","bam":"abc123"}"#;

        // Dòng cuối hỏng JSON nhưng dòng áp chót có "bam" -> vẫn tìm thấy "abc123"
        fs::write(&p_chinh, format!("{dong_bam}\n{{dong hong\n")).expect("ghi");
        assert!(matches!(
            doc_bam_dong_cuoi(&p_chinh),
            TrangThaiChuoiNhatKy::CoBam(ref b) if b == "abc123"
        ));

        // Khi chỉ có dữ liệu hỏng JSON -> KhongXacDinh -> ghi sang gemini_web.jsonl
        let tm_hong = ThuMucTam::tao("bam-khong-xac-dinh");
        let tm_nk_hong = tm_hong.duong.join("nhat_ky");
        fs::create_dir_all(&tm_nk_hong).expect("tao nhat_ky hong");
        let p_chinh_hong = tm_nk_hong.join("nhat_ky.jsonl");
        fs::write(&p_chinh_hong, "{khong phai json}\n").expect("ghi hong");
        assert!(matches!(
            doc_bam_dong_cuoi(&p_chinh_hong),
            TrangThaiChuoiNhatKy::KhongXacDinh
        ));
        ghi_nhat_ky_gemini(
            &tm_hong.duong,
            &BoBamGia,
            "thong_tin",
            "ghi phu khi khong xac dinh",
            Map::new(),
        );
        assert_eq!(
            fs::read_to_string(&p_chinh_hong).expect("doc chinh hong"),
            "{khong phai json}\n"
        );
        let p_phu_hong = tm_nk_hong.join("gemini_web.jsonl");
        assert!(p_phu_hong.exists(), "phai ghi sang gemini_web.jsonl");

        // Đuôi > 64 KiB bị cắt cụt không có "bam" -> KhongXacDinh
        let mut dai = "x".repeat(70_000_usize);
        dai.push('\n');
        fs::write(&p_chinh_hong, dai).expect("ghi dai");
        assert!(matches!(
            doc_bam_dong_cuoi(&p_chinh_hong),
            TrangThaiChuoiNhatKy::KhongXacDinh
        ));

        // Đuôi > 64 KiB: dòng đầu bị cắt cụt, dòng cuối có "bam" -> CoBam
        let mut dai_co_bam = "y".repeat(70_000_usize);
        dai_co_bam.push('\n');
        dai_co_bam.push_str(dong_bam);
        dai_co_bam.push('\n');
        fs::write(&p_chinh_hong, dai_co_bam).expect("ghi dai co bam");
        assert!(matches!(
            doc_bam_dong_cuoi(&p_chinh_hong),
            TrangThaiChuoiNhatKy::CoBam(ref b) if b == "abc123"
        ));
    }

    #[test]
    fn test_ghi_nhat_ky_dau_co_bam_duoi_dai_khong_bam_van_ghi_phu() {
        let tm = ThuMucTam::tao("nhat-ky-dau-bam");
        let tm_nk = tm.duong.join("nhat_ky");
        fs::create_dir_all(&tm_nk).expect("tao nhat_ky");
        let p_chinh = tm_nk.join("nhat_ky.jsonl");
        let mut noi_dung = String::from("{\"luc\":\"2026-01-01T00:00:00Z\",\"bam\":\"abc123\"}\n");
        while noi_dung.len() <= 70_000_usize {
            noi_dung.push_str("{\"tom_tat\":\"khong bam\"}\n");
        }
        fs::write(&p_chinh, &noi_dung).expect("ghi nhat ky chinh");

        // Hai lần ghi liên tiếp: nhật ký chính không đổi, cả hai bản ghi
        // sang tệp phụ và lần hai dùng trạng thái đã nhớ theo dấu tệp.
        ghi_nhat_ky_gemini(&tm.duong, &BoBamGia, "thong_tin", "mot", Map::new());
        ghi_nhat_ky_gemini(&tm.duong, &BoBamGia, "thong_tin", "hai", Map::new());

        assert_eq!(fs::read_to_string(&p_chinh).expect("doc chinh"), noi_dung);
        let phu = fs::read_to_string(tm_nk.join("gemini_web.jsonl")).expect("doc phu");
        assert_eq!(phu.lines().count(), 2_usize);
    }

    #[test]
    fn test_trich_cookies_chan_cookie_injection() {
        let val = serde_json::json!({
            "cookies": {
                "__Secure-1PSID": "psid-hop-le",
                "__Secure-1PSIDTS": "ts-hop-le",
                "bad;name": "v1",
                "bad=name": "v2",
                "bad name": "v3",
                "bad\r\nname": "v4",
                "good_semicolon_val": "a;b=evil",
                "good_ctrl_val": "a\rb",
                "good_empty_val": "",
                "ok_extra": "gia-tri-ok"
            }
        });
        let (psid, psidts, cookies) = trich_cookies_tu_json(&val).expect("hop le");
        assert_eq!(psid, "psid-hop-le");
        assert_eq!(psidts.as_deref(), Some("ts-hop-le"));
        assert_eq!(cookies.len(), 3_usize);
        assert!(cookies.contains_key("ok_extra"));

        let val_bad_psid = serde_json::json!({
            "cookies": {
                "__Secure-1PSID": "psid;injected=1"
            }
        });
        assert!(trich_cookies_tu_json(&val_bad_psid).is_none());
    }

    #[test]
    fn test_tu_dang_nhap_lai_bat_dong_khi_loi() {
        let tm = ThuMucTam::tao("co-tu-dn");
        let mut ch = CauHinh::tu_tra_cuu(|_| None);
        ch.data_dir = tm.duong.clone();
        let bo_gm = BoGiaiMaStub { aad_mong_doi: b"" };

        // Chưa có tệp -> mặc định bật
        assert!(tu_dang_nhap_lai_bat(&ch, &bo_gm));

        // Tệp hỏng JSON -> đóng (false)
        let tm_bi_mat = tm.duong.join(REL_THU_MUC_BI_MAT);
        fs::create_dir_all(&tm_bi_mat).expect("tao bi_mat");
        let p_co = tm.duong.join(REL_TU_DANG_NHAP_LAI);
        fs::write(&p_co, b"{json-hong").expect("ghi hong");
        assert!(!tu_dang_nhap_lai_bat(&ch, &bo_gm));

        // Tệp hợp lệ đặt false -> false
        fs::write(&p_co, br#"{"bat":false}"#).expect("ghi false");
        assert!(!tu_dang_nhap_lai_bat(&ch, &bo_gm));

        // Tệp hợp lệ đặt true -> true
        fs::write(&p_co, br#"{"bat":true}"#).expect("ghi true");
        assert!(tu_dang_nhap_lai_bat(&ch, &bo_gm));
    }

    #[test]
    fn test_doc_cookies_ben_tu_choi_vuot_gioi_han() {
        let tm = ThuMucTam::tao("qua-co");
        let tm_cookie = tm.duong.join(REL_THU_MUC_COOKIE_BEN);
        fs::create_dir_all(&tm_cookie).expect("tao tm");
        let p = tm.duong.join(REL_TEP_COOKIE_BEN);
        let qua_co = vec![b'a'; 1024_usize * 1024_usize + 1_usize];
        fs::write(&p, qua_co).expect("ghi qua co");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&p, fs::Permissions::from_mode(0o600_u32)).expect("chmod");
        }
        assert!(doc_cookies_ben(&tm.duong).is_err());
    }

    #[test]
    fn test_doc_cookies_ben_tu_choi_quyen_rong_phien_ban_sai_va_bat_buoc_ma_hoa() {
        let tm = ThuMucTam::tao("cookies-ben-kiem");
        let tm_cookie = tm.duong.join(REL_THU_MUC_COOKIE_BEN);
        fs::create_dir_all(&tm_cookie).expect("tao tm");
        let p = tm.duong.join(REL_TEP_COOKIE_BEN);

        // Sai phiên bản
        let sai_pb = serde_json::json!({
            "phien_ban": 2_u32,
            "cap_nhat_luc": 1_700_000_000_i64,
            "tai_khoan": []
        });
        fs::write(&p, serde_json::to_vec(&sai_pb).expect("ser")).expect("ghi");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&p, fs::Permissions::from_mode(0o600_u32)).expect("chmod 0600");
        }
        assert!(doc_cookies_ben(&tm.duong).is_err());

        // Đúng phiên bản nhưng quyền 0644 -> từ chối
        let dung_pb = serde_json::json!({
            "phien_ban": 1_u32,
            "cap_nhat_luc": 1_700_000_000_i64,
            "tai_khoan": []
        });
        let raw_dung = serde_json::to_vec(&dung_pb).expect("ser");
        fs::write(&p, &raw_dung).expect("ghi");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&p, fs::Permissions::from_mode(0o644_u32)).expect("chmod 0644");
            assert!(doc_cookies_ben(&tm.duong).is_err());
            fs::set_permissions(&p, fs::Permissions::from_mode(0o600_u32)).expect("chmod 0600");
        }

        // Bản rõ với bat_buoc_ma_hoa = true -> từ chối
        let mut ch = CauHinh::tu_tra_cuu(|_| None);
        ch.data_dir = tm.duong.clone();
        ch.bat_buoc_ma_hoa = true;
        let bo_gm = BoGiaiMaStub {
            aad_mong_doi: b"bi_mat/gemini-web/cookies_ben.json",
        };
        assert!(doc_cookies_ben_voi_crypto(&ch, &bo_gm).is_err());

        // Bản W2A1: doc_cookies_ben từ chối rõ; doc_cookies_ben_voi_crypto giải mã thành công
        let mut goi = Vec::new();
        goi.extend_from_slice(TIEN_TO_MA_HOA);
        goi.push(PHIEN_BAN_MA_HOA);
        goi.extend_from_slice(&[3_u8; 12]);
        goi.extend_from_slice(&raw_dung);
        goi.extend_from_slice(&[4_u8; 16]);
        fs::write(&p, &goi).expect("ghi w2a1");
        assert!(doc_cookies_ben(&tm.duong).is_err());

        ch.khoa_chinh =
            Some("00112233445566778899aabbccddeeff0102030405060708090a0b0c0d0e0f10".to_string());
        let (kho, _) = doc_cookies_ben_voi_crypto(&ch, &bo_gm)
            .expect("giai ma ok")
            .expect("co kho");
        assert_eq!(kho.phien_ban, 1_u32);
    }

    #[test]
    fn test_ghi_doc_cookies_ben_voi_crypto_chinh_sach_w2a1() {
        let tm = ThuMucTam::tao("cookies-ben-w2a1");
        let p = tm.duong.join(REL_TEP_COOKIE_BEN);
        let khoa_hex = "00112233445566778899aabbccddeeff0102030405060708090a0b0c0d0e0f10";
        let cookie_mau = "__Secure-1PSID=psid-gia-w2a1-001; __Secure-1PSIDTS=ts-gia-w2a1-002";
        let ds = vec![BanGhiCookieBen {
            chi_so_goc: 0_usize,
            id_mo: "tk-w2a1".to_string(),
            email: Some("w2a1@example.invalid".to_string()),
            ho_so: Some("google-w2a1".to_string()),
            cookie: cookie_mau.to_string(),
            cap_nhat_luc: 1_700_000_000_i64,
        }];

        // Ghi bản rõ để kiểm tra chính sách đọc khi đã cấu hình khoa_chinh
        ghi_cookies_ben_nguyen_tu(&tm.duong, &ds).expect("ghi ban ro");

        let mut ch = CauHinh::tu_tra_cuu(|_| None);
        ch.data_dir = tm.duong.clone();
        ch.khoa_chinh = Some(khoa_hex.to_string());
        ch.bat_buoc_ma_hoa = false;
        ch.cho_doc_ro = false;
        let bo_gm = crate::crypto::BoGiaiMaW2a1;

        assert!(doc_cookies_ben_voi_crypto(&ch, &bo_gm).is_err());

        ch.cho_doc_ro = true;
        let (kho_ro, _) = doc_cookies_ben_voi_crypto(&ch, &bo_gm)
            .expect("cho_doc_ro=true cho phep doc ban ro de di tru")
            .expect("co kho ro");
        assert_eq!(kho_ro.tai_khoan.len(), 1_usize);
        assert_eq!(kho_ro.tai_khoan[0].cookie, cookie_mau);

        // Ghi mã hoá W2A1 cho cả bat_buoc_ma_hoa = false và bat_buoc_ma_hoa = true
        ch.cho_doc_ro = false;
        for bat_buoc in [false, true] {
            ch.bat_buoc_ma_hoa = bat_buoc;
            ghi_cookies_ben_voi_crypto(&ch, &ds).expect("ghi ma hoa ok");

            let raw = fs::read(&p).expect("doc raw");
            assert!(
                raw.starts_with(b"W2A1\x01"),
                "bat_buoc={bat_buoc} phai bat dau bang W2A1\\x01"
            );
            assert!(
                !raw.windows(cookie_mau.len())
                    .any(|w| w == cookie_mau.as_bytes()),
                "bat_buoc={bat_buoc} khong duoc chua cookie ban ro"
            );

            let (kho_gm, _) = doc_cookies_ben_voi_crypto(&ch, &bo_gm)
                .expect("giai ma W2A1 ok")
                .expect("co kho");
            assert_eq!(kho_gm.phien_ban, PHIEN_BAN_KHO_BEN);
            assert_eq!(kho_gm.tai_khoan.len(), 1_usize);
            assert_eq!(kho_gm.tai_khoan[0].chi_so_goc, ds[0].chi_so_goc);
            assert_eq!(kho_gm.tai_khoan[0].id_mo, ds[0].id_mo);
            assert_eq!(kho_gm.tai_khoan[0].email, ds[0].email);
            assert_eq!(kho_gm.tai_khoan[0].ho_so, ds[0].ho_so);
            assert_eq!(kho_gm.tai_khoan[0].cookie, ds[0].cookie);
            assert_eq!(kho_gm.tai_khoan[0].cap_nhat_luc, ds[0].cap_nhat_luc);
        }

        // Không có khoá + bat_buoc_ma_hoa = true -> từ chối
        ch.khoa_chinh = None;
        ch.bat_buoc_ma_hoa = true;
        assert!(ghi_cookies_ben_voi_crypto(&ch, &ds).is_err());

        // Không có khoá + bat_buoc_ma_hoa = false khi tệp hiện có đã mã hoá W2A1 -> từ chối hạ cấp
        ch.bat_buoc_ma_hoa = false;
        assert!(fs::read(&p).expect("doc raw cu").starts_with(TIEN_TO_MA_HOA));
        assert!(ghi_cookies_ben_voi_crypto(&ch, &ds).is_err());
        assert!(fs::read(&p).expect("doc raw sau").starts_with(TIEN_TO_MA_HOA));
    }

    #[test]
    fn test_doc_cau_hinh_may_dang_nhap_env_va_khong_fallback_admin() {
        let tm = ThuMucTam::tao("dv-cfg");
        let tm_bi_mat = tm.duong.join(REL_THU_MUC_BI_MAT);
        fs::create_dir_all(&tm_bi_mat).expect("tao bi_mat");

        // Không có env và không có tệp -> None (tuyệt đối không fallback sang admin_key)
        let mut ch = CauHinh::tu_tra_cuu(|_| None);
        ch.data_dir = tm.duong.clone();
        ch.admin_key = Some("khoa-qt-gia-khong-duoc-dung".to_string());
        let bo_gm = BoGiaiMaStub { aad_mong_doi: b"" };
        assert!(
            doc_cau_hinh_may_dang_nhap(&ch, &bo_gm)
                .expect("doc ok")
                .is_none()
        );

        // Có tệp bi_mat mã hoá W2A1 chưa giải mã được nhưng env đã đặt -> vẫn thành công
        fs::write(tm.duong.join(REL_BI_MAT_MAY_DANG_NHAP), b"W2A1hong").expect("ghi w2a1 gia");
        ch.may_dang_nhap_key = Some("khoa-dv-gia-env-01".to_string());
        ch.may_dang_nhap_url = Some("http://127.0.0.1:8010/".to_string());
        let cfg = doc_cau_hinh_may_dang_nhap(&ch, &bo_gm)
            .expect("env ghi de")
            .expect("co cfg");
        assert_eq!(cfg.base_url, "http://127.0.0.1:8010");
        assert_eq!(cfg.khoa_dich_vu, "khoa-dv-gia-env-01");
    }

    #[test]
    fn test_khoa_dich_vu_tu_tep_chung_uu_tien_dung_thu_tu_va_tu_choi_tep_hong() {
        let tm = ThuMucTam::tao("dv-khoa-tep");
        let tep = tm.duong.join("khoa-dich-vu");
        let bo_gm = BoGiaiMaStub { aad_mong_doi: b"" };
        let mut ch = CauHinh::tu_tra_cuu(|_| None);
        ch.data_dir = tm.duong.clone();
        ch.may_dang_nhap_khoa_tep = tep.clone();

        // Chưa có tệp và chưa cấu hình → chưa nối.
        assert!(doc_cau_hinh_may_dang_nhap(&ch, &bo_gm).expect("ok").is_none());

        // Có tệp khoá hợp lệ → tự nối với địa chỉ mặc định, khoảng trắng đầu cuối bị bỏ.
        fs::write(&tep, "khoa-chung-do-dich-vu-sinh-0123456789\n").expect("ghi");
        let cfg = doc_cau_hinh_may_dang_nhap(&ch, &bo_gm).expect("ok").expect("co");
        assert_eq!(cfg.khoa_dich_vu, "khoa-chung-do-dich-vu-sinh-0123456789");
        assert_eq!(cfg.base_url, MAC_DINH_MAY_DANG_NHAP_URL);

        // Dịch vụ đổi khoá → lần gọi sau theo ngay, không cần khởi động lại.
        fs::write(&tep, "khoa-moi-sau-khi-doi-abcdefghij-9876\n").expect("ghi 2");
        let cfg = doc_cau_hinh_may_dang_nhap(&ch, &bo_gm).expect("ok").expect("co");
        assert_eq!(cfg.khoa_dich_vu, "khoa-moi-sau-khi-doi-abcdefghij-9876");

        // Biến môi trường vẫn thắng tệp.
        ch.may_dang_nhap_key = Some("khoa-env-thang-tep-0123456789ab".to_string());
        let cfg = doc_cau_hinh_may_dang_nhap(&ch, &bo_gm).expect("ok").expect("co");
        assert_eq!(cfg.khoa_dich_vu, "khoa-env-thang-tep-0123456789ab");
        ch.may_dang_nhap_key = None;

        // Tệp hỏng → lỗi rõ, không âm thầm bỏ qua, và lỗi không chứa giá trị khoá.
        for hong in ["", "ngan", "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa", "co khoang trang giua khoa dai du hai muoi"] {
            fs::write(&tep, hong).expect("ghi hong");
            let e = doc_cau_hinh_may_dang_nhap(&ch, &bo_gm).expect_err("phai loi");
            assert!(!hong.is_empty() && !e.contains(hong) || hong.is_empty(), "{e}");
        }

        // Tệp là thư mục hoặc liên kết thì từ chối (không theo liên kết).
        fs::remove_file(&tep).expect("xoa");
        fs::create_dir(&tep).expect("thu muc");
        assert!(doc_cau_hinh_may_dang_nhap(&ch, &bo_gm).is_err());
        fs::remove_dir(&tep).expect("xoa thu muc");
        let that = tm.duong.join("that");
        fs::write(&that, "khoa-that-khong-duoc-theo-lien-ket-1234").expect("ghi that");
        std::os::unix::fs::symlink(&that, &tep).expect("lien ket");
        assert!(doc_cau_hinh_may_dang_nhap(&ch, &bo_gm).is_err());
    }

    #[test]
    fn test_ghi_nhat_ky_giu_chuoi_sau_xoay_vong_va_lam_sach() {
        let tm = ThuMucTam::tao("nk-xoay");
        let tm_nk = tm.duong.join("nhat_ky");
        fs::create_dir_all(&tm_nk).expect("tao nhat_ky");

        let p_xoay_1 = tm_nk.join("nhat_ky.1.jsonl");
        fs::write(
            &p_xoay_1,
            "{\"luc\":\"2026-01-01T00:00:00.000000Z\",\"bam\":\"abc123\"}\n",
        )
        .expect("ghi xoay 1");

        let mut them = Map::new();
        them.insert(
            "ly_do".to_string(),
            Value::String("loi\r\nco_ctrl".to_string()),
        );
        ghi_nhat_ky_gemini(
            &tm.duong,
            &BoBamChuaDuyet,
            "canh_bao",
            "dong\nco\txuong_dong",
            them,
        );

        assert!(!tm_nk.join("nhat_ky.jsonl").exists());
        let phu = fs::read_to_string(tm_nk.join("gemini_web.jsonl")).expect("doc phu");
        let rec: Value = serde_json::from_str(phu.trim()).expect("json");
        assert_eq!(
            rec.get("tom_tat").and_then(Value::as_str),
            Some("dongcoxuong_dong")
        );
        assert_eq!(
            rec.get("them")
                .and_then(Value::as_object)
                .and_then(|m| m.get("ly_do"))
                .and_then(Value::as_str),
            Some("loico_ctrl")
        );
        let luc = rec.get("luc").and_then(Value::as_str).unwrap_or("");
        assert!(luc.contains('.') && luc.ends_with('Z'), "luc phai co microsecond: {luc}");
    }
}
