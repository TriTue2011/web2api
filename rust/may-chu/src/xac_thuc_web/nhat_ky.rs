//! Ghi nhật ký hệ thống (JSONL) tương thích định dạng và chuỗi băm của `app/nhat_ky.py`.

use std::collections::BTreeMap;
use std::fs::{self, DirBuilder, File, Metadata, OpenOptions};
use std::io::{ErrorKind, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::{Map, Value};

use crate::AppState;

const MAC_DINH_TOI_DA_MB: f64 = 20.0;
const SO_TEP_XOAY: usize = 5;
const SO_TEP_XOAY_U64: u64 = 5;

#[cfg(all(
    target_os = "linux",
    any(
        target_arch = "x86",
        target_arch = "x86_64",
        target_arch = "riscv64",
        target_arch = "s390x"
    )
))]
const O_NOFOLLOW_OS: Option<i32> = Some(0o400_000);

#[cfg(all(target_os = "linux", any(target_arch = "aarch64", target_arch = "arm")))]
const O_NOFOLLOW_OS: Option<i32> = Some(0o100_000);

#[cfg(any(
    target_os = "macos",
    target_os = "ios",
    target_os = "freebsd",
    target_os = "openbsd",
    target_os = "netbsd"
))]
const O_NOFOLLOW_OS: Option<i32> = Some(0x0100);

#[cfg(all(
    unix,
    not(any(
        all(
            target_os = "linux",
            any(
                target_arch = "x86",
                target_arch = "x86_64",
                target_arch = "riscv64",
                target_arch = "s390x",
                target_arch = "aarch64",
                target_arch = "arm"
            )
        ),
        target_os = "macos",
        target_os = "ios",
        target_os = "freebsd",
        target_os = "openbsd",
        target_os = "netbsd"
    ))
))]
const O_NOFOLLOW_OS: Option<i32> = None;

struct TrangThaiBam {
    duong: PathBuf,
    co: u64,
    bam: String,
    #[cfg(unix)]
    dev: u64,
    #[cfg(unix)]
    ino: u64,
}

struct TrangThaiDem {
    duong: PathBuf,
    co: u64,
    dong: u64,
    #[cfg(unix)]
    dev: u64,
    #[cfg(unix)]
    ino: u64,
}

#[derive(Default)]
pub(super) struct KhoNhatKy {
    last_luc_us: u128,
    bam_cuoi: Option<TrangThaiBam>,
    dem_dong: Option<TrangThaiDem>,
}

pub(super) fn che_chuoi(state: &AppState, van_ban: &str) -> String {
    let khoa_qt = state
        .kho_xac_thuc
        .lay_admin_key(&state.cau_hinh, state.bo_giai_ma.as_ref())
        .ok()
        .flatten();
    che_chuoi_voi_khoa(van_ban, khoa_qt.as_deref())
}

impl KhoNhatKy {
    fn sinh_luc(&mut self) -> String {
        let now_us = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_micros());
        let luc_us = if now_us <= self.last_luc_us {
            self.last_luc_us.saturating_add(1)
        } else {
            now_us
        };
        self.last_luc_us = luc_us;
        let secs = i64::try_from(luc_us / 1_000_000).unwrap_or(i64::MAX);
        let micros = luc_us % 1_000_000;
        let iso = crate::thoi_gian::ghi_iso_utc_secs(secs);
        let phan_dau = iso.strip_suffix("+00:00").unwrap_or(&iso);
        format!("{phan_dau}.{micros:06}Z")
    }

    fn lay_bam_truoc(&self, data_dir: &Path, duong: &Path) -> String {
        match fs::symlink_metadata(duong) {
            Ok(meta) => {
                if meta.file_type().is_symlink() || !meta.is_file() {
                    return "GOC".to_owned();
                }
                if meta.len() > 0 {
                    if let Some(cu) = &self.bam_cuoi
                        && khop_metadata_bam(cu, duong, &meta)
                    {
                        return cu.bam.clone();
                    }
                    return doc_bam_cuoi_tu_tep(duong).unwrap_or_else(|| "GOC".to_owned());
                }
            }
            Err(e) if e.kind() == ErrorKind::NotFound => {}
            Err(_) => return "GOC".to_owned(),
        }
        for i in 1..SO_TEP_XOAY {
            if let Ok(p) = duong_nhat_ky_an_toan(data_dir, Some(i))
                && let Some(bam) = doc_bam_cuoi_tu_tep(&p)
            {
                return bam;
            }
        }
        "GOC".to_owned()
    }

    fn so_dong_cua_tep(
        &mut self,
        duong: &Path,
        tep: &mut File,
        meta: &Metadata,
    ) -> std::io::Result<u64> {
        if let Some(cu) = &self.dem_dong
            && khop_metadata_dem(cu, duong, meta)
        {
            return Ok(cu.dong);
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = tep.set_permissions(fs::Permissions::from_mode(0o600));
        }
        tep.seek(SeekFrom::Start(0))?;
        let mut buf = [0_u8; 65_536];
        let mut dem = 0_u64;
        loop {
            let n = tep.read(&mut buf)?;
            if n == 0 {
                break;
            }
            let so_xuong_dong = buf[..n].iter().filter(|&&b| b == b'\n').count();
            dem = dem.saturating_add(u64::try_from(so_xuong_dong).unwrap_or(u64::MAX));
        }
        tep.seek(SeekFrom::End(0))?;
        self.dem_dong = Some(tao_trang_thai_dem(duong.to_path_buf(), meta, dem));
        Ok(dem)
    }

    fn xoay_vong(
        &mut self,
        data_dir: &Path,
        tran_tong: u64,
        tran_tep: u64,
    ) -> std::io::Result<()> {
        for i in (1..SO_TEP_XOAY).rev() {
            let nguon = duong_nhat_ky_an_toan(data_dir, (i > 1).then_some(i - 1))?;
            let dich = duong_nhat_ky_an_toan(data_dir, Some(i))?;
            match fs::symlink_metadata(&nguon) {
                Ok(meta) => {
                    if meta.file_type().is_symlink() || !meta.is_file() {
                        return Err(std::io::Error::new(
                            ErrorKind::InvalidInput,
                            "Tệp nguồn xoay vòng nhật ký không phải tệp thường hợp lệ",
                        ));
                    }
                }
                Err(e) if e.kind() == ErrorKind::NotFound => continue,
                Err(e) => return Err(e),
            }
            kiem_tep_thuong_hoac_chua_co(&dich)?;
            fs::rename(&nguon, &dich)?;
        }
        self.dem_dong = None;
        self.bam_cuoi = None;
        let muc_giu = tran_tong.saturating_sub(tran_tep);
        let mut cu: Vec<(PathBuf, u64)> = Vec::new();
        for i in 1..SO_TEP_XOAY {
            if let Ok(p) = duong_nhat_ky_an_toan(data_dir, Some(i))
                && let Ok(meta) = fs::symlink_metadata(&p)
                && !meta.file_type().is_symlink()
                && meta.is_file()
            {
                cu.push((p, meta.len()));
            }
        }
        let mut tong: u64 = cu
            .iter()
            .fold(0_u64, |acc, (_, co)| acc.saturating_add(*co));
        for (p, co) in cu.into_iter().rev() {
            if tong <= muc_giu {
                break;
            }
            if fs::remove_file(&p).is_ok() {
                tong = tong.saturating_sub(co);
            }
        }
        Ok(())
    }

    pub(super) fn ghi(
        &mut self,
        state: &AppState,
        kenh: &str,
        muc: &str,
        tom_tat: &str,
        them: BTreeMap<String, Value>,
    ) {
        let dir = match crate::kho::duong_an_toan_trong_goc(&state.cau_hinh.data_dir, "nhat_ky") {
            Ok(p) => p,
            Err(e) => {
                tracing::warn!(loi = %e, "Không xác định được thư mục nhật ký an toàn");
                return;
            }
        };
        if let Err(e) = tao_thu_muc_an_toan(&dir) {
            tracing::warn!(loi = %e, "Không tạo được thư mục nhật ký");
            return;
        }
        let duong = match duong_nhat_ky_an_toan(&state.cau_hinh.data_dir, None) {
            Ok(p) => p,
            Err(e) => {
                tracing::warn!(loi = %e, "Không xác định được tệp nhật ký an toàn");
                return;
            }
        };

        let khoa_qt = state
            .kho_xac_thuc
            .lay_admin_key(&state.cau_hinh, state.bo_giai_ma.as_ref())
            .ok()
            .flatten();

        let kenh_sach = lam_sach_kenh(kenh);
        let muc_sach = match muc.trim() {
            "thong_tin" | "canh_bao" | "loi" => muc.trim(),
            _ => "thong_tin",
        };
        let tom_tat_sach = loi_openai_thuan_rs::thuan::lam_sach_thong_diep(
            &che_chuoi_voi_khoa(tom_tat, khoa_qt.as_deref()),
            300,
        );

        let mut them_sach = Map::new();
        for (k, v) in them.into_iter().take(20) {
            if v.is_null() {
                continue;
            }
            them_sach.insert(
                lam_sach_chuoi(&che_chuoi_voi_khoa(&k, khoa_qt.as_deref()), 50),
                lam_sach_gia_tri(v, khoa_qt.as_deref(), 300),
            );
        }

        let mut dong: BTreeMap<&'static str, Value> = BTreeMap::new();
        dong.insert("kenh", Value::String(kenh_sach));
        dong.insert("luc", Value::String(self.sinh_luc()));
        dong.insert("ms", Value::Null);
        dong.insert("muc", Value::String(muc_sach.to_owned()));
        dong.insert("them", Value::Object(them_sach));
        dong.insert("tom_tat", Value::String(tom_tat_sach));

        let bat_chuoi = state.cau_hinh.xac_thuc_web.nhat_ky_chuoi_bam;
        let mut bam_moi = None;
        if bat_chuoi {
            let truoc = self.lay_bam_truoc(&state.cau_hinh.data_dir, &duong);
            dong.insert("truoc", Value::String(truoc.clone()));
            let chuan = match serde_json::to_string(&dong) {
                Ok(s) => s,
                Err(e) => {
                    tracing::warn!(loi = %e, "Không tuần tự hoá được bản ghi nhật ký để băm");
                    return;
                }
            };
            let bam = crate::kho_web::bam_sha256(format!("{truoc}{chuan}").as_bytes());
            dong.insert("bam", Value::String(bam.clone()));
            bam_moi = Some(bam);
        }

        let mut raw = match serde_json::to_vec(&dong) {
            Ok(b) => b,
            Err(e) => {
                tracing::warn!(loi = %e, "Không tuần tự hoá được bản ghi nhật ký");
                return;
            }
        };
        raw.push(b'\n');

        let (tran_tong, tran_tep, tran_dong) =
            cac_tran(state.cau_hinh.xac_thuc_web.nhat_ky_toi_da_mb);
        let mut tep = match mo_tep_noi(&duong) {
            Ok(f) => f,
            Err(e) => {
                tracing::warn!(loi = %e, "Không mở được tệp nhật ký");
                return;
            }
        };
        let meta = match tep.metadata() {
            Ok(m) => m,
            Err(e) => {
                tracing::warn!(loi = %e, "Không đọc được thông tin tệp nhật ký");
                return;
            }
        };
        let mut dong_hien_tai = match self.so_dong_cua_tep(&duong, &mut tep, &meta) {
            Ok(n) => n,
            Err(e) => {
                tracing::warn!(loi = %e, "Không đếm được số dòng tệp nhật ký");
                return;
            }
        };
        let co_dong_moi = u64::try_from(raw.len()).unwrap_or(u64::MAX);
        if meta.len() > 0
            && (meta.len().saturating_add(co_dong_moi) > tran_tep
                || dong_hien_tai.saturating_add(1) > tran_dong)
        {
            drop(tep);
            if let Err(e) = self.xoay_vong(&state.cau_hinh.data_dir, tran_tong, tran_tep) {
                tracing::warn!(loi = %e, "Không xoay vòng được tệp nhật ký");
                return;
            }
            tep = match mo_tep_noi(&duong) {
                Ok(f) => f,
                Err(e) => {
                    tracing::warn!(loi = %e, "Không mở lại được tệp nhật ký sau xoay vòng");
                    return;
                }
            };
            let meta_moi = match tep.metadata() {
                Ok(m) => m,
                Err(e) => {
                    tracing::warn!(loi = %e, "Không đọc được thông tin tệp nhật ký sau xoay vòng");
                    return;
                }
            };
            dong_hien_tai = match self.so_dong_cua_tep(&duong, &mut tep, &meta_moi) {
                Ok(n) => n,
                Err(e) => {
                    tracing::warn!(loi = %e, "Không đếm được số dòng tệp nhật ký sau xoay vòng");
                    return;
                }
            };
        }
        if let Err(e) = tep.write_all(&raw) {
            tracing::warn!(loi = %e, "Không ghi được bản ghi nhật ký");
            return;
        }
        if let Ok(meta_sau) = tep.metadata() {
            self.dem_dong = Some(tao_trang_thai_dem(
                duong.clone(),
                &meta_sau,
                dong_hien_tai.saturating_add(1),
            ));
            if bat_chuoi && let Some(bam) = bam_moi {
                self.bam_cuoi = Some(tao_trang_thai_bam(duong, &meta_sau, bam));
            }
        }
    }
}

fn che_gia_tri(gia_tri: &str) -> String {
    if gia_tri.chars().count() >= 12 {
        let duoi: String = gia_tri
            .chars()
            .rev()
            .take(4)
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect();
        format!("…{duoi}")
    } else {
        "…".to_owned()
    }
}

fn la_ky_tu_token(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_' || b == b'-'
}

fn la_ten_bien_moi_truong(tok: &str) -> bool {
    let Some(&dau) = tok.as_bytes().first() else {
        return false;
    };
    if !dau.is_ascii_uppercase() || !tok.contains('_') {
        return false;
    }
    tok.split('_').all(|phan| {
        !phan.is_empty()
            && phan
                .bytes()
                .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
    })
}

fn che_chuoi_voi_khoa(van_ban: &str, khoa_qt: Option<&str>) -> String {
    let sau_khoa = match khoa_qt {
        Some(k) if !k.is_empty() => van_ban.replace(k, &che_gia_tri(k)),
        _ => van_ban.to_owned(),
    };
    let bytes = sau_khoa.as_bytes();
    let mut out = String::with_capacity(sau_khoa.len());
    let mut i = 0;
    while i < bytes.len() {
        if la_ky_tu_token(bytes[i]) {
            let start = i;
            while i < bytes.len() && la_ky_tu_token(bytes[i]) {
                i += 1;
            }
            let tok = &sau_khoa[start..i];
            if tok.len() >= 20 && !la_ten_bien_moi_truong(tok) {
                out.push_str(&che_gia_tri(tok));
            } else {
                out.push_str(tok);
            }
        } else {
            let start = i;
            while i < bytes.len() && !la_ky_tu_token(bytes[i]) {
                i += 1;
            }
            out.push_str(&sau_khoa[start..i]);
        }
    }
    out
}

fn cac_tran(mb_tho: f64) -> (u64, u64, u64) {
    let mb = if mb_tho > 0.0 && mb_tho.is_finite() {
        mb_tho
    } else {
        MAC_DINH_TOI_DA_MB
    };
    let tong_f = mb * 1024.0 * 1024.0;
    let tran_tong = if tong_f >= u64::MAX as f64 {
        u64::MAX
    } else {
        (tong_f as u64).max(1024)
    };
    let tran_tep = (tran_tong / SO_TEP_XOAY_U64).max(512);
    let dong_f = mb * 1000.0;
    let tran_dong = if dong_f >= u64::MAX as f64 {
        u64::MAX
    } else {
        (dong_f as u64).max(50)
    };
    (tran_tong, tran_tep, tran_dong)
}

fn duong_nhat_ky_an_toan(data_dir: &Path, chi_so: Option<usize>) -> std::io::Result<PathBuf> {
    let rel = match chi_so {
        None => "nhat_ky/nhat_ky.jsonl".to_owned(),
        Some(i) => format!("nhat_ky/nhat_ky.{i}.jsonl"),
    };
    crate::kho::duong_an_toan_trong_goc(data_dir, &rel)
        .map_err(|e| std::io::Error::new(ErrorKind::InvalidInput, e))
}

fn lam_sach_kenh(kenh: &str) -> String {
    let k = kenh.trim();
    if !k.is_empty()
        && k.len() <= 64
        && k.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
    {
        k.to_owned()
    } else {
        "he_thong".to_owned()
    }
}

fn lam_sach_chuoi(s: &str, tran: usize) -> String {
    s.chars().filter(|c| !c.is_control()).take(tran).collect()
}

fn lam_sach_gia_tri(v: Value, khoa_qt: Option<&str>, tran: usize) -> Value {
    match v {
        Value::String(s) => Value::String(lam_sach_chuoi(&che_chuoi_voi_khoa(&s, khoa_qt), tran)),
        Value::Array(arr) => Value::Array(
            arr.into_iter()
                .take(10)
                .map(|x| lam_sach_gia_tri(x, khoa_qt, 100))
                .collect(),
        ),
        Value::Object(map) => {
            let sach: BTreeMap<String, Value> = map
                .into_iter()
                .take(20)
                .map(|(k, val)| {
                    (
                        lam_sach_chuoi(&che_chuoi_voi_khoa(&k, khoa_qt), 50),
                        lam_sach_gia_tri(val, khoa_qt, 300),
                    )
                })
                .collect();
            Value::Object(sach.into_iter().collect())
        }
        Value::Number(n) => Value::Number(n),
        Value::Bool(b) => Value::Bool(b),
        Value::Null => Value::Null,
    }
}

fn tao_thu_muc_an_toan(dir: &Path) -> std::io::Result<()> {
    match fs::symlink_metadata(dir) {
        Ok(meta) => {
            if meta.file_type().is_symlink() || !meta.is_dir() {
                return Err(std::io::Error::new(
                    ErrorKind::InvalidInput,
                    "Thư mục nhật ký không phải thư mục thường hợp lệ",
                ));
            }
        }
        Err(e) if e.kind() == ErrorKind::NotFound => {
            let mut builder = DirBuilder::new();
            builder.recursive(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::DirBuilderExt;
                builder.mode(0o700);
            }
            builder.create(dir)?;
        }
        Err(e) => return Err(e),
    }
    let meta_sau = fs::symlink_metadata(dir)?;
    if meta_sau.file_type().is_symlink() || !meta_sau.is_dir() {
        return Err(std::io::Error::new(
            ErrorKind::InvalidInput,
            "Thư mục nhật ký không phải thư mục thường hợp lệ",
        ));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(dir, fs::Permissions::from_mode(0o700));
    }
    Ok(())
}

fn kiem_tep_thuong_hoac_chua_co(duong: &Path) -> std::io::Result<()> {
    match fs::symlink_metadata(duong) {
        Ok(meta) if meta.file_type().is_symlink() || !meta.is_file() => Err(std::io::Error::new(
            ErrorKind::InvalidInput,
            "Đường dẫn nhật ký không phải tệp thường hợp lệ",
        )),
        Ok(_) => Ok(()),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e),
    }
}

fn mo_tep_noi(duong: &Path) -> std::io::Result<File> {
    kiem_tep_thuong_hoac_chua_co(duong)?;
    let mut tuy_chon = OpenOptions::new();
    tuy_chon.create(true).read(true).append(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        tuy_chon.mode(0o600);
        if let Some(co) = O_NOFOLLOW_OS {
            tuy_chon.custom_flags(co);
        }
    }
    let tep = tuy_chon.open(duong)?;
    if !tep.metadata()?.is_file() {
        return Err(std::io::Error::new(
            ErrorKind::InvalidInput,
            "Tệp nhật ký đã mở không phải tệp thường",
        ));
    }
    Ok(tep)
}

fn mo_tep_doc(duong: &Path) -> std::io::Result<File> {
    let meta = fs::symlink_metadata(duong)?;
    if meta.file_type().is_symlink() || !meta.is_file() {
        return Err(std::io::Error::new(
            ErrorKind::InvalidInput,
            "Tệp nhật ký đọc không phải tệp thường hợp lệ",
        ));
    }
    let mut tuy_chon = OpenOptions::new();
    tuy_chon.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        if let Some(co) = O_NOFOLLOW_OS {
            tuy_chon.custom_flags(co);
        }
    }
    let tep = tuy_chon.open(duong)?;
    if !tep.metadata()?.is_file() {
        return Err(std::io::Error::new(
            ErrorKind::InvalidInput,
            "Tệp nhật ký đã mở không phải tệp thường",
        ));
    }
    Ok(tep)
}

fn khop_metadata_bam(cu: &TrangThaiBam, duong: &Path, meta: &Metadata) -> bool {
    if cu.duong != duong || cu.co != meta.len() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if cu.dev != meta.dev() || cu.ino != meta.ino() {
            return false;
        }
    }
    true
}

fn khop_metadata_dem(cu: &TrangThaiDem, duong: &Path, meta: &Metadata) -> bool {
    if cu.duong != duong || cu.co != meta.len() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if cu.dev != meta.dev() || cu.ino != meta.ino() {
            return false;
        }
    }
    true
}

fn tao_trang_thai_bam(duong: PathBuf, meta: &Metadata, bam: String) -> TrangThaiBam {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        TrangThaiBam {
            duong,
            co: meta.len(),
            bam,
            dev: meta.dev(),
            ino: meta.ino(),
        }
    }
    #[cfg(not(unix))]
    {
        TrangThaiBam {
            duong,
            co: meta.len(),
            bam,
        }
    }
}

fn tao_trang_thai_dem(duong: PathBuf, meta: &Metadata, dong: u64) -> TrangThaiDem {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        TrangThaiDem {
            duong,
            co: meta.len(),
            dong,
            dev: meta.dev(),
            ino: meta.ino(),
        }
    }
    #[cfg(not(unix))]
    {
        TrangThaiDem {
            duong,
            co: meta.len(),
            dong,
        }
    }
}

fn doc_bam_cuoi_tu_tep(duong: &Path) -> Option<String> {
    let mut tep = mo_tep_doc(duong).ok()?;
    let mut vi_tri = tep.seek(SeekFrom::End(0)).ok()?;
    let mut du = Vec::<u8>::new();
    while vi_tri > 0 {
        let doc_co_u64 = vi_tri.min(65_536);
        let doc_co = usize::try_from(doc_co_u64).unwrap_or(65_536);
        vi_tri -= doc_co_u64;
        tep.seek(SeekFrom::Start(vi_tri)).ok()?;
        let mut buf = vec![0_u8; doc_co];
        tep.read_exact(&mut buf).ok()?;
        buf.extend_from_slice(&du);
        let mut phan = buf.split(|&b| b == b'\n');
        let dau = phan.next().unwrap_or(&[]).to_vec();
        let cac_dong: Vec<&[u8]> = phan.collect();
        for raw in cac_dong.into_iter().rev() {
            if let Some(bam) = lay_bam_tu_dong(raw) {
                return Some(bam);
            }
        }
        du = dau;
    }
    lay_bam_tu_dong(&du)
}

fn lay_bam_tu_dong(raw: &[u8]) -> Option<String> {
    let cat = raw.trim_ascii();
    if cat.is_empty() {
        return None;
    }
    let v: Value = serde_json::from_slice(cat).ok()?;
    let bam = v.get("bam")?.as_str()?;
    (!bam.is_empty()).then(|| bam.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn che_chuoi_che_khoa_gia_va_giu_ten_bien_moi_truong() {
        let dau_vao = concat!(
            "sk-lan-0000000000000000000000000000xyzw ",
            "AIzaSyUI-TOT-0000000000000000000000tot1 ",
            "ghp_TOKENRIENG1234567890 ",
            "WEB2API_NHAT_KY_TOI_DA_MB ",
            "admin-mau"
        );
        assert_eq!(
            che_chuoi_voi_khoa(dau_vao, None),
            "…xyzw …tot1 …7890 WEB2API_NHAT_KY_TOI_DA_MB admin-mau"
        );

        assert_eq!(
            che_chuoi_voi_khoa("sai khoa qt gia co cach 4321 ok", Some("khoa qt gia co cach 4321")),
            "sai …4321 ok"
        );
        assert_eq!(
            che_chuoi_voi_khoa("ngan=ngan1234 admin-mau", Some("ngan1234")),
            "ngan=… admin-mau"
        );
    }

    #[test]
    fn cac_tran_khop_python() {
        assert_eq!(cac_tran(20.0), (20_971_520, 4_194_304, 20_000));
        assert_eq!(cac_tran(0.001), (1048, 512, 50));
        assert_eq!(cac_tran(0.0), (20_971_520, 4_194_304, 20_000));
        assert_eq!(cac_tran(f64::NAN), (20_971_520, 4_194_304, 20_000));
    }

    #[test]
    fn kiem_la_ten_bien_moi_truong() {
        assert!(la_ten_bien_moi_truong("WEB2API_NHAT_KY_TOI_DA_MB"));
        assert!(!la_ten_bien_moi_truong("AIzaSyUI-TOT-0000000000000000000000tot1"));
        assert!(!la_ten_bien_moi_truong("ABC"));
    }
}
