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
const PHAN_THEM_BAM_BYTES: usize = "\"bam\":\"\",".len() + 64;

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
pub(crate) struct KhoNhatKy {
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

pub(crate) fn che_chuoi_cong_khai(state: &AppState, van_ban: &str) -> String {
    che_chuoi(state, van_ban)
}

impl KhoNhatKy {
    pub(crate) fn dat_lai_cache(&mut self) {
        self.bam_cuoi = None;
        self.dem_dong = None;
    }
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

    pub(crate) fn ghi(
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
            let k_che = che_ten_truong(&k, khoa_qt.as_deref());
            let ten = ten_truong_duy_nhat(&k_che, khoa_qt.as_deref(), |t| them_sach.contains_key(t));
            let v = che_ten_long_nhau(v, khoa_qt.as_deref());
            them_sach.insert(ten, lam_sach_gia_tri(v, khoa_qt.as_deref(), 300));
        }

        let mut dong: BTreeMap<&'static str, Value> = BTreeMap::new();
        dong.insert("kenh", Value::String(kenh_sach));
        dong.insert("luc", Value::String(self.sinh_luc()));
        dong.insert("ms", Value::Null);
        dong.insert("muc", Value::String(muc_sach.to_owned()));
        dong.insert("them", Value::Object(them_sach));
        dong.insert("tom_tat", Value::String(tom_tat_sach));

        let (tran_tong, tran_tep, tran_dong) =
            cac_tran(state.cau_hinh.xac_thuc_web.nhat_ky_toi_da_mb);
        let bat_chuoi = state.cau_hinh.xac_thuc_web.nhat_ky_chuoi_bam;
        let truoc = if bat_chuoi {
            let t = self.lay_bam_truoc(&state.cau_hinh.data_dir, &duong);
            dong.insert("truoc", Value::String(t.clone()));
            Some(t)
        } else {
            None
        };
        if !gioi_han_co_ban_ghi(&mut dong, bat_chuoi, tran_tep) {
            tracing::warn!(
                tran_tep,
                "Bỏ qua bản ghi nhật ký vì vượt quá trần dung lượng mỗi tệp"
            );
            return;
        }
        let mut bam_moi = None;
        if let Some(truoc) = truoc {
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

        let co_dong_moi = u64::try_from(raw.len()).unwrap_or(u64::MAX);
        if co_dong_moi > tran_tep {
            tracing::warn!(
                co_dong_moi,
                tran_tep,
                "Bỏ qua bản ghi nhật ký sau khi băm vì vẫn vượt trần mỗi tệp"
            );
            return;
        }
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
        // Đuôi tệp dở sẽ cần thêm một xuống dòng trước bản ghi mới: tính cả
        // byte/dòng đó vào phép kiểm xoay vòng, kẻo tệp vượt trần một đơn vị.
        let them_dong_du_kien = if meta.len() > 0 {
            let mut byte_cuoi = [0_u8; 1];
            let thieu = tep.seek(SeekFrom::End(-1)).is_ok()
                && tep.read_exact(&mut byte_cuoi).is_ok()
                && byte_cuoi[0] != b'\n';
            let _ = tep.seek(SeekFrom::End(0));
            u64::from(thieu)
        } else {
            0
        };
        if meta.len() > 0
            && (meta.len().saturating_add(them_dong_du_kien).saturating_add(co_dong_moi) > tran_tep
                || dong_hien_tai.saturating_add(them_dong_du_kien).saturating_add(1) > tran_dong)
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
        let co_truoc = match tep.metadata() {
            Ok(m) => m.len(),
            Err(e) => {
                tracing::warn!(loi = %e, "Không đọc được độ dài tệp nhật ký trước khi ghi");
                return;
            }
        };
        let mut them_dong = false;
        let ket_qua_ghi = match dam_bao_xuong_dong_cuoi(&mut tep) {
            Ok(them) => {
                them_dong = them;
                tep.write_all(&raw)
            }
            Err(e) => Err(e),
        };
        if let Err(e) = ket_qua_ghi {
            // Ghi dở (đĩa đầy) thì cắt về độ dài cũ, không để JSON dở dang
            // dính vào bản ghi sau; bỏ cache băm/đếm vì tệp vừa bị cắt.
            let _ = tep.set_len(co_truoc);
            self.dem_dong = None;
            self.bam_cuoi = None;
            tracing::warn!(loi = %e, "Không ghi được bản ghi nhật ký");
            return;
        }
        if them_dong {
            dong_hien_tai = dong_hien_tai.saturating_add(1);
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

fn che_ten_truong(ten: &str, khoa_qt: Option<&str>) -> String {
    if khoa_qt.is_some_and(|k| !k.is_empty() && ten.contains(k)) {
        return che_chuoi_voi_khoa(ten, khoa_qt);
    }
    match ten {
        "so_yeu_cau_thanh_cong" | "so_yeu_cau_khong_thanh_cong" => ten.to_owned(),
        _ => che_chuoi_voi_khoa(ten, khoa_qt),
    }
}

fn che_ten_long_nhau(v: Value, khoa_qt: Option<&str>) -> Value {
    match v {
        Value::Object(ds) => {
            let mut sach = Map::new();
            for (k, v) in ds {
                let k_che = che_ten_truong(&k, khoa_qt);
                let ten = ten_truong_duy_nhat(&k_che, khoa_qt, |t| sach.contains_key(t));
                sach.insert(ten, che_ten_long_nhau(v, khoa_qt));
            }
            Value::Object(sach)
        }
        Value::Array(ds) => Value::Array(ds.into_iter()
            .map(|v| che_ten_long_nhau(v, khoa_qt)).collect()),
        _ => v,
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

#[cfg(test)]
mod kiem_thu_ten_truong {
    use super::*;
    use serde_json::json;

    #[tokio::test]
    async fn nhat_ky_che_ten_bi_mat_va_giu_hai_so_lieu_o_hai_cap() {
        let dir = std::env::temp_dir().join(crate::kho_web::sinh_id("w2a_nhat_ky_"));
        fs::create_dir(&dir).unwrap();
        let cfg = crate::cau_hinh::CauHinh::tu_tra_cuu(|ten| match ten {
            "WEB2API_DATA" => Some(dir.to_string_lossy().into_owned()),
            "WEB2API_ADMIN_KEY" => Some("khoa_quan_tri_gia_de_thu".to_owned()),
            _ => None,
        });
        let state = AppState::moi(cfg).unwrap();
        let a = "bi_mat_gia_dinh_danh_0001";
        let b = "bi_mat_gia_dinh_danh_khac_0001";
        let dung = "so_yeu_cau_thanh_cong";
        let sai = "so_yeu_cau_khong_thanh_cong";
        let mut them = BTreeMap::from([
            (a.to_owned(), json!(11)),
            (b.to_owned(), json!(12)),
            (dung.to_owned(), json!(21)),
            (sai.to_owned(), json!(22)),
        ]);
        them.insert("chi_tiet".to_owned(), json!(them));
        let mut kho = KhoNhatKy::default();
        kho.ghi(&state, "quan_tri", "thong_tin", "Số liệu mẫu", them);
        let raw = fs::read_to_string(dir.join("nhat_ky/nhat_ky.jsonl")).unwrap();
        let dong: Value = serde_json::from_str(raw.lines().last().unwrap()).unwrap();
        assert!(!raw.contains(a));
        assert!(!raw.contains(b));
        for muc in [&dong["them"], &dong["them"]["chi_tiet"]] {
            assert_eq!(muc[dung], 21);
            assert_eq!(muc[sai], 22);
            let ds = muc.as_object().unwrap();
            assert!(ds.values().any(|v| v == 11));
            assert!(ds.values().any(|v| v == 12));
        }
        drop(state);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn khoa_quan_tri_duoc_che_truoc_ngoai_le_ten_so_lieu() {
        let ten = "so_yeu_cau_thanh_cong";
        assert_ne!(che_ten_truong(ten, Some(ten)), ten);
        assert!(!che_ten_truong(ten, Some("yeu_cau")).contains("yeu_cau"));
    }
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

fn co_du_kien(dong: &BTreeMap<&'static str, Value>, bat_chuoi: bool) -> Option<usize> {
    let them_byte = if bat_chuoi { PHAN_THEM_BAM_BYTES + 1 } else { 1 };
    Some(
        serde_json::to_vec(dong)
            .ok()?
            .len()
            .saturating_add(them_byte),
    )
}

fn cat_theo_ky_tu(s: &str, so_ky_tu: usize, them_ba_cham: bool) -> String {
    let mut out: String = s.chars().take(so_ky_tu).collect();
    if them_ba_cham {
        out.push('…');
    }
    out
}

fn gioi_han_co_ban_ghi(
    dong: &mut BTreeMap<&'static str, Value>,
    bat_chuoi: bool,
    tran_tep: u64,
) -> bool {
    let tran = usize::try_from(tran_tep).unwrap_or(usize::MAX);
    if co_du_kien(dong, bat_chuoi).is_some_and(|c| c <= tran) {
        return true;
    }
    loop {
        if co_du_kien(dong, bat_chuoi).is_some_and(|c| c <= tran) {
            return true;
        }
        let khoa_lon_nhat = dong.get("them").and_then(Value::as_object).and_then(|map| {
            map.iter()
                .max_by_key(|(k, v)| {
                    serde_json::to_vec(v)
                        .map_or(0, |b| b.len())
                        .saturating_add(k.len())
                })
                .map(|(k, _)| k.clone())
        });
        let Some(khoa) = khoa_lon_nhat else {
            break;
        };
        if let Some(Value::Object(map)) = dong.get_mut("them") {
            map.remove(&khoa);
        }
    }
    if co_du_kien(dong, bat_chuoi).is_some_and(|c| c <= tran) {
        return true;
    }
    let Some(goc) = dong.get("tom_tat").and_then(Value::as_str).map(str::to_owned) else {
        return false;
    };
    let tong_ky_tu = goc.chars().count();
    if tong_ky_tu == 0 {
        return false;
    }
    dong.insert("tom_tat", Value::String(String::new()));
    if !co_du_kien(dong, bat_chuoi).is_some_and(|c| c <= tran) {
        return false;
    }
    dong.insert("tom_tat", Value::String("…".to_owned()));
    if !co_du_kien(dong, bat_chuoi).is_some_and(|c| c <= tran) {
        dong.insert("tom_tat", Value::String(String::new()));
        return co_du_kien(dong, bat_chuoi).is_some_and(|c| c <= tran);
    }
    let mut lo: usize = 0;
    let mut hi: usize = tong_ky_tu;
    while lo < hi {
        let mid = lo + (hi - lo).div_ceil(2);
        dong.insert("tom_tat", Value::String(cat_theo_ky_tu(&goc, mid, true)));
        if co_du_kien(dong, bat_chuoi).is_some_and(|c| c <= tran) {
            lo = mid;
        } else {
            hi = mid - 1;
        }
    }
    dong.insert("tom_tat", Value::String(cat_theo_ky_tu(&goc, lo, true)));
    co_du_kien(dong, bat_chuoi).is_some_and(|c| c <= tran)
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

/// Tên trường kiểu định danh (chữ thường/số/gạch dưới) giữ nguyên, kể cả dài:
/// che như chuỗi thường sẽ rút nhiều tên khác nhau thành cùng một đuôi.
/// Tên khác vẫn che như cũ; khoá quản trị nằm trong tên vẫn bị che.
fn ten_truong_sach(k: &str, khoa_qt: Option<&str>) -> String {
    let la_dinh_danh = !k.is_empty()
        && k.len() <= 50
        && k.bytes().next().is_some_and(|b| b.is_ascii_lowercase())
        && k.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_');
    if la_dinh_danh && !khoa_qt.is_some_and(|kh| !kh.is_empty() && k.contains(kh)) {
        k.to_owned()
    } else {
        lam_sach_chuoi(&che_chuoi_voi_khoa(k, khoa_qt), 50)
    }
}

/// Tên trường sau làm sạch không được trùng tên đã có (tránh ghi đè mất số liệu).
fn ten_truong_duy_nhat(k: &str, khoa_qt: Option<&str>, da_co: impl Fn(&str) -> bool) -> String {
    let goc = ten_truong_sach(k, khoa_qt);
    if !da_co(&goc) {
        return goc;
    }
    let mut i = 2_u32;
    loop {
        let hau = format!("_{i}");
        let cat: String = goc.chars().take(50_usize.saturating_sub(hau.len())).collect();
        let ung = format!("{cat}{hau}");
        if !da_co(&ung) {
            return ung;
        }
        i = i.saturating_add(1);
    }
}

/// Đuôi tệp chưa xuống dòng (bản ghi trước ghi dở) thì thêm xuống dòng để
/// bản ghi mới không dính vào phần dở dang.
fn dam_bao_xuong_dong_cuoi(tep: &mut File) -> std::io::Result<bool> {
    let co = tep.metadata()?.len();
    if co == 0 {
        return Ok(false);
    }
    tep.seek(SeekFrom::Start(co - 1))?;
    let mut b = [0_u8; 1];
    tep.read_exact(&mut b)?;
    if b[0] != b'\n' {
        tep.write_all(b"\n")?;
        return Ok(true);
    }
    Ok(false)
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
            let mut sach: BTreeMap<String, Value> = BTreeMap::new();
            for (k, val) in map.into_iter().take(20) {
                let ten = ten_truong_duy_nhat(&k, khoa_qt, |t| sach.contains_key(t));
                sach.insert(ten, lam_sach_gia_tri(val, khoa_qt, 300));
            }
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

    #[test]
    fn ten_truong_dai_khong_bi_che_trung_duoi_va_khong_ghi_de() {
        let mut map = Map::new();
        map.insert("so_yeu_cau_thanh_cong".to_owned(), Value::from(3));
        map.insert("so_yeu_cau_khong_thanh_cong".to_owned(), Value::from(1));
        let sach = lam_sach_gia_tri(Value::Object(map), None, 300);
        assert_eq!(sach["so_yeu_cau_thanh_cong"], Value::from(3));
        assert_eq!(sach["so_yeu_cau_khong_thanh_cong"], Value::from(1));

        // Hai tên khác nhau cùng bị che thành một đuôi thì tên sau được đánh số.
        let mut trung = Map::new();
        trung.insert("khoa-gia-dai-0000000000000000000000abcd".to_owned(), Value::from(1));
        trung.insert("khoa-khac-dai-1111111111111111111111abcd".to_owned(), Value::from(2));
        let sach = lam_sach_gia_tri(Value::Object(trung), None, 300);
        let obj = sach.as_object().unwrap();
        assert_eq!(obj.len(), 2, "{obj:?}");
        assert!(obj.values().any(|v| *v == Value::from(1)));
        assert!(obj.values().any(|v| *v == Value::from(2)));
    }

    #[test]
    fn duoi_tep_do_dang_duoc_tach_dong_truoc_ban_ghi_moi() {
        let p = std::env::temp_dir()
            .join(format!("w2a-nhat-ky-{}-duoi-do.jsonl", std::process::id()));
        fs::write(&p, b"{\"a\":1").unwrap();
        let mut tep = mo_tep_noi(&p).unwrap();
        assert!(dam_bao_xuong_dong_cuoi(&mut tep).unwrap());
        tep.write_all(b"{\"b\":2}\n").unwrap();
        drop(tep);
        let raw = fs::read_to_string(&p).unwrap();
        let _ = fs::remove_file(&p);
        let dong: Vec<&str> = raw.lines().collect();
        assert_eq!(dong.len(), 2, "{raw:?}");
        let rec: Value = serde_json::from_str(dong[1]).unwrap();
        assert_eq!(rec["b"], Value::from(2));
    }

    #[test]
    fn gioi_han_co_ban_ghi_giu_nguyen_ban_ghi_nho_va_cat_khi_khong_bam() {
        let mut nho: BTreeMap<&'static str, Value> = BTreeMap::new();
        let mut them_nho = Map::new();
        them_nho.insert("ten_dang_nhap".to_owned(), Value::String("admin-mau".to_owned()));
        nho.insert("kenh", Value::String("quan_tri".to_owned()));
        nho.insert("luc", Value::String("2026-12-19T00:00:00.000000Z".to_owned()));
        nho.insert("ms", Value::Null);
        nho.insert("muc", Value::String("thong_tin".to_owned()));
        nho.insert("them", Value::Object(them_nho));
        nho.insert("tom_tat", Value::String("Bản ghi nhỏ".to_owned()));
        assert!(gioi_han_co_ban_ghi(&mut nho, true, 4_194_304));
        assert_eq!(nho["tom_tat"], Value::String("Bản ghi nhỏ".to_owned()));
        assert_eq!(nho["them"]["ten_dang_nhap"], Value::String("admin-mau".to_owned()));

        let mut lon: BTreeMap<&'static str, Value> = BTreeMap::new();
        let mut them_lon = Map::new();
        them_lon.insert("ten_dang_nhap".to_owned(), Value::String("ộ".repeat(250)));
        them_lon.insert("chi_tiet".to_owned(), Value::String("ắ".repeat(250)));
        lon.insert("kenh", Value::String("quan_tri".to_owned()));
        lon.insert("luc", Value::String("2026-12-19T00:00:00.000000Z".to_owned()));
        lon.insert("ms", Value::Null);
        lon.insert("muc", Value::String("canh_bao".to_owned()));
        lon.insert("them", Value::Object(them_lon));
        lon.insert("tom_tat", Value::String("ệ".repeat(280)));
        assert!(gioi_han_co_ban_ghi(&mut lon, false, 512));
        let co_khong_bam = serde_json::to_vec(&lon).unwrap().len() + 1;
        assert!(co_khong_bam <= 512, "bản ghi không băm vượt trần 512 byte: {co_khong_bam}");
        assert!(lon["tom_tat"].as_str().unwrap().ends_with('…'));
    }

    #[tokio::test]
    async fn ban_ghi_vuot_tran_duoc_cat_truoc_khi_bam_va_giu_tran_byte() {
        use std::sync::atomic::{AtomicU64, Ordering};

        struct ThuMucTam(PathBuf);
        impl ThuMucTam {
            fn tao() -> Self {
                static DEM: AtomicU64 = AtomicU64::new(0);
                let so = DEM.fetch_add(1, Ordering::Relaxed);
                let goc = Path::new(env!("CARGO_MANIFEST_DIR"))
                    .join("../..")
                    .canonicalize()
                    .unwrap();
                let p = goc
                    .join(".pytest-tmp-rust-nhat-ky")
                    .join(format!("{}-{so}", std::process::id()));
                fs::create_dir_all(p.parent().unwrap()).unwrap();
                fs::create_dir(&p).unwrap();
                Self(p)
            }
        }
        impl Drop for ThuMucTam {
            fn drop(&mut self) {
                let _ = fs::remove_dir_all(&self.0);
                if let Ok(goc) = Path::new(env!("CARGO_MANIFEST_DIR"))
                    .join("../..")
                    .canonicalize()
                {
                    let _ = fs::remove_dir(goc.join(".pytest-tmp-rust-nhat-ky"));
                }
            }
        }

        let tam = ThuMucTam::tao();
        let cau_hinh = crate::cau_hinh::CauHinh::tu_tra_cuu(|ten| match ten {
            "WEB2API_DATA" => Some(tam.0.to_string_lossy().into_owned()),
            "WEB2API_NHAT_KY_TOI_DA_MB" => Some("0.001".to_owned()),
            _ => None,
        });
        let state = AppState::moi(cau_hinh).unwrap();
        let mut kho = KhoNhatKy::default();
        let mut them = BTreeMap::new();
        them.insert("chi_tiet_1".to_owned(), Value::String("ộ".repeat(250)));
        them.insert("chi_tiet_2".to_owned(), Value::String("ắ".repeat(250)));
        let tom_tat = format!("Nhật ký dài vượt trần: {}", "ệ".repeat(280));

        // Lần 1 ghi vào tệp rỗng; lần 2 kích hoạt xoay vòng rồi ghi vào tệp mới rỗng.
        kho.ghi(&state, "quan_tri", "canh_bao", &tom_tat, them.clone());
        kho.ghi(&state, "quan_tri", "canh_bao", &tom_tat, them);

        let dir = tam.0.join("nhat_ky");
        let tep_cu_1 = dir.join("nhat_ky.1.jsonl");
        let tep_hien_tai = dir.join("nhat_ky.jsonl");
        assert!(tep_cu_1.is_file(), "phải xoay sang nhat_ky.1.jsonl");
        assert!(tep_hien_tai.is_file(), "tệp hiện tại phải tồn tại");

        let mut tong_byte: u64 = 0;
        let mut bam_truoc: Option<String> = None;
        let mut so_dong: usize = 0;
        for tep in [&tep_cu_1, &tep_hien_tai] {
            let co = fs::metadata(tep).unwrap().len();
            assert!(co > 0 && co <= 512, "{} vượt trần 512 byte: {co}", tep.display());
            tong_byte += co;
            let raw = fs::read_to_string(tep).unwrap();
            let cac_dong: Vec<&str> = raw.lines().filter(|d| !d.trim().is_empty()).collect();
            assert!(!cac_dong.is_empty(), "{} không được rỗng", tep.display());
            for dong in cac_dong {
                let mut rec: BTreeMap<String, Value> = serde_json::from_str(dong).unwrap();
                let bam = rec.remove("bam").unwrap().as_str().unwrap().to_owned();
                let truoc = rec.get("truoc").unwrap().as_str().unwrap().to_owned();
                let tom_tat_ghi = rec.get("tom_tat").unwrap().as_str().unwrap();
                assert!(tom_tat_ghi.ends_with('…'), "{tom_tat_ghi}");
                let chuan = serde_json::to_string(&rec).unwrap();
                let tinh_lai = crate::kho_web::bam_sha256(format!("{truoc}{chuan}").as_bytes());
                assert_eq!(bam, tinh_lai, "băm bản ghi sau khi cắt không khớp");
                if let Some(ref mong_doi) = bam_truoc {
                    assert_eq!(&truoc, mong_doi, "chuỗi băm bị đứt qua ranh giới tệp");
                } else {
                    assert_eq!(truoc, "GOC");
                }
                bam_truoc = Some(bam);
                so_dong += 1;
            }
        }
        assert_eq!(so_dong, 2);
        assert!(tong_byte <= 1048, "tổng dung lượng vượt trần 1048 byte: {tong_byte}");
    }
}
