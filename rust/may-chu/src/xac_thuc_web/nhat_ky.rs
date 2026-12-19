//! Ghi nhật ký hệ thống (JSONL) tương thích định dạng và chuỗi băm của `app/nhat_ky.py`.

use std::collections::BTreeMap;
use std::fs::{self, DirBuilder, File, Metadata, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::{Map, Value};

use crate::AppState;

struct TrangThaiBam {
    duong: PathBuf,
    co: u64,
    bam: String,
    #[cfg(unix)]
    dev: u64,
    #[cfg(unix)]
    ino: u64,
}

#[derive(Default)]
pub(super) struct KhoNhatKy {
    last_luc_us: u128,
    bam_cuoi: Option<TrangThaiBam>,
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

    fn lay_bam_truoc(&self, duong: &Path) -> String {
        let Ok(meta) = fs::metadata(duong) else {
            return "GOC".to_owned();
        };
        if let Some(cu) = &self.bam_cuoi
            && khop_metadata(cu, duong, &meta)
        {
            return cu.bam.clone();
        }
        doc_bam_cuoi_tu_tep(duong)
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
        let duong = dir.join("nhat_ky.jsonl");

        let kenh_sach = lam_sach_kenh(kenh);
        let muc_sach = match muc.trim() {
            "thong_tin" | "canh_bao" | "loi" => muc.trim(),
            _ => "thong_tin",
        };
        let tom_tat_sach = lam_sach_chuoi(tom_tat, 300);

        let mut them_sach = Map::new();
        for (k, v) in them.into_iter().take(20) {
            if v.is_null() {
                continue;
            }
            them_sach.insert(lam_sach_chuoi(&k, 50), lam_sach_gia_tri(v));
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
            let truoc = self.lay_bam_truoc(&duong);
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

        let mut tep = match mo_tep_noi(&duong) {
            Ok(f) => f,
            Err(e) => {
                tracing::warn!(loi = %e, "Không mở được tệp nhật ký");
                return;
            }
        };
        if let Err(e) = tep.write_all(&raw) {
            tracing::warn!(loi = %e, "Không ghi được bản ghi nhật ký");
            return;
        }
        if bat_chuoi
            && let Some(bam) = bam_moi
            && let Ok(meta) = tep.metadata()
        {
            self.bam_cuoi = Some(tao_trang_thai_bam(duong, &meta, bam));
        }
    }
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

fn lam_sach_gia_tri(v: Value) -> Value {
    match v {
        Value::String(s) => Value::String(lam_sach_chuoi(&s, 300)),
        Value::Array(arr) => Value::Array(arr.into_iter().take(10).map(lam_sach_gia_tri).collect()),
        Value::Object(map) => {
            let sach: BTreeMap<String, Value> = map
                .into_iter()
                .take(20)
                .map(|(k, val)| (lam_sach_chuoi(&k, 50), lam_sach_gia_tri(val)))
                .collect();
            Value::Object(sach.into_iter().collect())
        }
        Value::Number(n) => Value::Number(n),
        Value::Bool(b) => Value::Bool(b),
        Value::Null => Value::Null,
    }
}

fn tao_thu_muc_an_toan(dir: &Path) -> std::io::Result<()> {
    let mut builder = DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder.create(dir)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(dir, fs::Permissions::from_mode(0o700));
    }
    Ok(())
}

fn mo_tep_noi(duong: &Path) -> std::io::Result<File> {
    let mut tuy_chon = OpenOptions::new();
    tuy_chon.create(true).append(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        tuy_chon.mode(0o600);
    }
    tuy_chon.open(duong)
}

fn khop_metadata(cu: &TrangThaiBam, duong: &Path, meta: &Metadata) -> bool {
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

fn doc_bam_cuoi_tu_tep(duong: &Path) -> String {
    let Ok(mut tep) = File::open(duong) else {
        return "GOC".to_owned();
    };
    let Ok(mut vi_tri) = tep.seek(SeekFrom::End(0)) else {
        return "GOC".to_owned();
    };
    let mut du = Vec::<u8>::new();
    while vi_tri > 0 {
        let doc_co_u64 = vi_tri.min(65_536);
        let doc_co = usize::try_from(doc_co_u64).unwrap_or(65_536);
        vi_tri -= doc_co_u64;
        if tep.seek(SeekFrom::Start(vi_tri)).is_err() {
            return "GOC".to_owned();
        }
        let mut buf = vec![0_u8; doc_co];
        if tep.read_exact(&mut buf).is_err() {
            return "GOC".to_owned();
        }
        buf.extend_from_slice(&du);
        let mut phan = buf.split(|&b| b == b'\n');
        let dau = phan.next().unwrap_or(&[]).to_vec();
        let cac_dong: Vec<&[u8]> = phan.collect();
        for raw in cac_dong.into_iter().rev() {
            if let Some(bam) = lay_bam_tu_dong(raw) {
                return bam;
            }
        }
        du = dau;
    }
    lay_bam_tu_dong(&du).unwrap_or_else(|| "GOC".to_owned())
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
