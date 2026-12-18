//! Tầng kho CHỈ-ĐỌC trên `<WEB2API_DATA>`: kiểm tra đường dẫn an toàn, giải mã W2A1 và nạp cấu hình/snapshot.
//!
//! Tuyệt đối không tạo, sửa hay ghi bất kỳ tệp nào xuống đĩa.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::ErrorKind;
use std::path::{Component, Path, PathBuf};

use chon_model_rs::thuan::{MucModule, SnapshotSoModule, id_hop_le};
use serde_json::Value;

use crate::cau_hinh::CauHinh;
use crate::crypto::{
    BoGiaiMaKhoa, DO_DAI_KHOA, TIEN_TO_MA_HOA, co_the_la_base64_khoa, giai_ma_hex_32,
    kiem_tra_khoa_hop_le, tach_goi_w2a1,
};
use crate::thoi_gian::parse_iso_utc_secs;

const TOI_DA_PHAN_TU_PHAM_VI: usize = 64;
const ID_DANH_RIENG: &[&str] = &["catalog", "thong-bao", "nap-lai", "tu-xa"];

/// Kết quả nạp tệp khoá chính hợp lệ.
#[derive(Debug, Clone)]
pub struct KhoaChinhTai {
    pub khoa: [u8; 32],
    pub nguon: String,
}

/// Bản ghi khoá khách đọc từ `khoa_khach.json` (đã qua kiểm cấu trúc `kiem_tep`).
#[derive(Debug, Clone)]
pub struct BanGhiKhoaKhach {
    pub id: String,
    pub nhan: String,
    pub bat: bool,
    pub pham_vi: Vec<String>,
    pub bam: String,
    pub bam_cu: Option<String>,
    pub cu_het_han: Option<String>,
    pub het_han: Option<String>,
    pub chu_id: Option<String>,
    pub tao_luc: Option<String>,
    pub dung_cuoi: Option<String>,
    pub so_luot: u64,
}

/// Bản ghi người dùng đọc từ `nguoi_dung.json`.
#[derive(Debug, Clone)]
pub struct BanGhiNguoiDung {
    pub id: String,
    pub vai: String,
    pub bat: bool,
    pub pham_vi_toi_da: Vec<String>,
}

impl BanGhiNguoiDung {
    /// Trần phạm vi hiệu lực của người dùng (khớp `app.nguoi_dung.tran_pham_vi`).
    pub fn tran_pham_vi(&self) -> Vec<String> {
        if self.vai == "admin" {
            vec!["*".to_string()]
        } else {
            self.pham_vi_toi_da.clone()
        }
    }
}

/// Bản ghi module từ xa trong `tu_xa.json`.
#[derive(Debug, Clone)]
pub struct MucTuXa {
    pub id: String,
    pub ten: String,
    pub tien_to: String,
    pub base_url: String,
    pub bat: bool,
    pub la_nut_gpu: bool,
    pub kha_nang: Option<Vec<String>>,
    pub kha_nang_bat: Option<Vec<String>>,
}

/// Thông tin manifest tối thiểu của một module cục bộ trong `modules/*/manifest.json`.
#[derive(Debug, Clone)]
pub struct MucCatalog {
    pub id: String,
    pub ten: String,
    pub tien_to: String,
    pub cung_cap: Vec<String>,
    pub nguy_hiem: Vec<String>,
}

/// Cài đặt bật/tắt và mặc định model cho một module trong `model.json`.
#[derive(Debug, Clone, Default)]
pub struct CaiDatModelModule {
    pub tat: Vec<String>,
    pub mac_dinh: BTreeMap<String, String>,
}

/// Một mục model đọc từ `model_so.json`.
#[derive(Debug, Clone)]
pub struct MucModelSo {
    pub id: String,
    pub nhan: Option<String>,
    pub kha_nang: Option<Vec<String>>,
    pub con: bool,
}

/// Một bước trong combo từ `combo.json`.
#[derive(Debug, Clone)]
pub struct BuocCombo {
    pub model: String,
    pub bat: bool,
}

/// Định nghĩa một combo trong `combo.json`.
#[derive(Debug, Clone)]
pub struct MucCombo {
    pub ten: String,
    pub kha_nang: Vec<String>,
    pub buoc: Vec<BuocCombo>,
}

/// Bí mật giải mã từ `bi_mat/<id>.json` cho module từ xa.
#[derive(Clone, Default)]
pub struct BiMatTuXa {
    pub api_key: Option<String>,
    pub header_them: BTreeMap<String, String>,
}

impl std::fmt::Debug for BiMatTuXa {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("BiMatTuXa")
            .field("api_key", &self.api_key.as_ref().map(|_| "***"))
            .field(
                "header_them",
                &self.header_them.keys().collect::<Vec<&String>>(),
            )
            .finish()
    }
}

/// Toàn bộ trạng thái module/model/combo đọc chỉ-đọc từ thư mục dữ liệu.
#[derive(Debug, Clone, Default)]
pub struct ThongTinSnapshot {
    pub catalog: BTreeMap<String, MucCatalog>,
    pub tu_xa: BTreeMap<String, MucTuXa>,
    pub dang_chay: BTreeSet<String>,
    pub model_cai_dat: BTreeMap<String, CaiDatModelModule>,
    pub model_so: BTreeMap<String, Vec<MucModelSo>>,
    pub combos: BTreeMap<String, MucCombo>,
}

impl ThongTinSnapshot {
    /// Kiểm tra module có tồn tại trên máy (catalog hoặc từ xa).
    pub fn module_ton_tai(&self, mod_id: &str) -> bool {
        self.catalog.contains_key(mod_id) || self.tu_xa.contains_key(mod_id)
    }

    /// Tìm `id` module theo tiền tố model (`<tien_to>/...`).
    pub fn tim_theo_tien_to(&self, tien_to: &str) -> Option<&str> {
        for (id, m) in &self.catalog {
            if m.tien_to == tien_to {
                return Some(id.as_str());
            }
        }
        for (id, m) in &self.tu_xa {
            if m.tien_to == tien_to {
                return Some(id.as_str());
            }
        }
        None
    }

    /// Lấy danh sách khả năng và danh sách nguy hiểm của một module (nếu biết).
    pub fn kha_nang_module(&self, mod_id: &str) -> Option<(Vec<String>, Vec<String>)> {
        if let Some(cat) = self.catalog.get(mod_id) {
            return Some((cat.cung_cap.clone(), cat.nguy_hiem.clone()));
        }
        if let Some(tx) = self.tu_xa.get(mod_id) {
            let cung_cap = if tx.la_nut_gpu {
                match (&tx.kha_nang, &tx.kha_nang_bat) {
                    (None, None) => vec!["chat".to_string()],
                    (khai, bat) => {
                        let nguon = khai.as_ref().or(bat.as_ref());
                        let mut ds = Vec::new();
                        if let Some(items) = nguon {
                            for k in items {
                                let cho_bat = bat.as_ref().is_none_or(|b| b.contains(k));
                                let co_khai = khai.as_ref().is_none_or(|c| c.contains(k));
                                if cho_bat && co_khai && !ds.contains(k) {
                                    ds.push(k.clone());
                                }
                            }
                        }
                        if ds.is_empty() {
                            vec!["chat".to_string()]
                        } else {
                            ds
                        }
                    }
                }
            } else {
                vec!["chat".to_string()]
            };
            return Some((cung_cap, Vec::new()));
        }
        None
    }

    /// Chuyển thành `SnapshotSoModule` thuần cho `chon-model-rs`.
    pub fn thanh_snapshot_chon_model(&self) -> SnapshotSoModule {
        let catalog = self
            .catalog
            .values()
            .map(|c| MucModule {
                id: c.id.clone(),
                ten: c.ten.clone(),
                tien_to: c.tien_to.clone(),
            })
            .collect();
        let tu_xa = self
            .tu_xa
            .values()
            .map(|t| MucModule {
                id: t.id.clone(),
                ten: t.ten.clone(),
                tien_to: t.tien_to.clone(),
            })
            .collect();
        let dang_chay = self.dang_chay.iter().cloned().collect();
        SnapshotSoModule {
            catalog,
            tu_xa,
            dang_chay,
        }
    }
}

/// Chuẩn hoá đường dẫn tương đối để so sánh bao hàm kể cả khi phần đuôi chưa tồn tại trên đĩa.
fn chuan_hoa_bao_ham(p: &Path) -> PathBuf {
    let mut hien_tai = p;
    let mut duoi = Vec::new();
    loop {
        if let Ok(canon) = fs::canonicalize(hien_tai) {
            let mut out = canon;
            for seg in duoi.into_iter().rev() {
                out.push(seg);
            }
            return out;
        }
        let Some(ten) = hien_tai.file_name() else {
            break;
        };
        duoi.push(ten.to_os_string());
        match hien_tai.parent() {
            Some(cha) if !cha.as_os_str().is_empty() => hien_tai = cha,
            _ => break,
        }
    }
    p.to_path_buf()
}

/// Kiểm tra và ghép đường dẫn tương đối an toàn nằm dưới `goc` (chống traversal và symlink).
pub fn duong_an_toan_trong_goc(goc: &Path, rel: &str) -> Result<PathBuf, String> {
    if rel.is_empty() || rel.contains('\0') || rel.contains('\\') {
        return Err("Đường dẫn kho phải là đường dẫn tương đối hợp lệ".to_string());
    }
    let rel_path = Path::new(rel);
    if rel_path.is_absolute() {
        return Err("Đường dẫn kho không được là đường dẫn tuyệt đối".to_string());
    }

    let mut thanh_phan = Vec::new();
    for comp in rel_path.components() {
        match comp {
            Component::Normal(seg) => thanh_phan.push(seg),
            _ => {
                return Err(
                    "Đường dẫn kho chứa thành phần không hợp lệ (.., ., hoặc gốc)".to_string(),
                );
            }
        }
    }
    if thanh_phan.is_empty() {
        return Err("Đường dẫn kho không được rỗng".to_string());
    }

    // Kiểm tra gốc không phải symlink nếu đã tồn tại.
    if let Ok(meta) = fs::symlink_metadata(goc)
        && meta.file_type().is_symlink()
    {
        return Err("Thư mục gốc dữ liệu không được là liên kết tượng trưng".to_string());
    }

    let mut dang_kiem = goc.to_path_buf();
    for seg in &thanh_phan {
        dang_kiem.push(seg);
        match fs::symlink_metadata(&dang_kiem) {
            Ok(meta) => {
                if meta.file_type().is_symlink() {
                    return Err(format!(
                        "Phát hiện liên kết tượng trưng không an toàn: {}",
                        dang_kiem.display()
                    ));
                }
            }
            Err(e) if e.kind() == ErrorKind::NotFound => {}
            Err(e) => {
                return Err(format!(
                    "Không kiểm tra được đường dẫn {}: {e}",
                    dang_kiem.display()
                ));
            }
        }
    }

    if goc.exists() {
        let goc_canon =
            fs::canonicalize(goc).map_err(|e| format!("Không chuẩn hoá được thư mục gốc: {e}"))?;
        let dich_norm = chuan_hoa_bao_ham(&dang_kiem);
        if !dich_norm.starts_with(&goc_canon) {
            return Err("Đường dẫn kho vượt ngoài thư mục gốc".to_string());
        }
    }

    Ok(dang_kiem)
}

/// Tính AAD từ đường dẫn tương đối của tệp so với `goc` theo chuẩn dấu `/` (chống tráo tệp W2A1).
pub fn tinh_aad(p: &Path, goc: &Path) -> Result<String, String> {
    if let Ok(meta) = fs::symlink_metadata(p)
        && meta.file_type().is_symlink()
    {
        return Err("Tệp tính AAD không được là liên kết tượng trưng".to_string());
    }

    let rel = if let Ok(r) = p.strip_prefix(goc) {
        r.to_path_buf()
    } else {
        let p_norm = chuan_hoa_bao_ham(p);
        let goc_norm = chuan_hoa_bao_ham(goc);
        p_norm
            .strip_prefix(&goc_norm)
            .map_err(|_| {
                format!(
                    "Đường dẫn {} không nằm dưới thư mục dữ liệu {}",
                    p.display(),
                    goc.display()
                )
            })?
            .to_path_buf()
    };

    let mut phan = Vec::new();
    for comp in rel.components() {
        match comp {
            Component::Normal(s) => {
                let chuoi = s
                    .to_str()
                    .ok_or_else(|| "Đường dẫn AAD không phải UTF-8 hợp lệ".to_string())?;
                phan.push(chuoi);
            }
            _ => {
                return Err("Đường dẫn AAD chứa thành phần không an toàn".to_string());
            }
        }
    }
    if phan.is_empty() {
        return Err("Đường dẫn AAD không được rỗng".to_string());
    }
    Ok(phan.join("/"))
}

/// Kiểm tra tệp khoá chính: ngoài `goc_data`, không symlink, là tệp thường, quyền 0600, đúng 32 byte hoặc hex 64 ký tự.
pub fn kiem_tra_tep_khoa_chinh(p: &Path, goc_data: &Path) -> Result<KhoaChinhTai, String> {
    let meta = fs::symlink_metadata(p)
        .map_err(|e| format!("Tệp khoá chính {} không tồn tại hoặc không đọc được: {e}", p.display()))?;
    if meta.file_type().is_symlink() {
        return Err(format!(
            "Tệp khoá chính {} không được là liên kết tượng trưng",
            p.display()
        ));
    }
    if !meta.is_file() {
        return Err(format!(
            "Tệp khoá chính {} không phải là tệp thường",
            p.display()
        ));
    }

    let p_canon = fs::canonicalize(p)
        .map_err(|e| format!("Không chuẩn hoá được tệp khoá chính {}: {e}", p.display()))?;
    let goc_norm = chuan_hoa_bao_ham(goc_data);
    if p_canon.starts_with(&goc_norm) || p.starts_with(goc_data) {
        return Err(format!(
            "Tệp khoá chính {} không được nằm trong thư mục dữ liệu {}",
            p.display(),
            goc_data.display()
        ));
    }

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let quyen = meta.permissions().mode() & 0o777;
        if (quyen & 0o077) != 0 {
            return Err(format!(
                "Tệp khoá chính {} có quyền quá rộng (0o{:o}); bắt buộc 0600",
                p.display(),
                quyen
            ));
        }
    }

    let raw = fs::read(p)
        .map_err(|e| format!("Không đọc được nội dung tệp khoá chính {}: {e}", p.display()))?;
    let khoa = if raw.len() == DO_DAI_KHOA {
        kiem_tra_khoa_hop_le(&raw)?
    } else {
        let txt = std::str::from_utf8(&raw)
            .map_err(|_| format!("Nội dung tệp khoá chính {} không phải UTF-8 hợp lệ", p.display()))?
            .trim();
        if txt.len() == 64 {
            giai_ma_hex_32(txt)?
        } else if co_the_la_base64_khoa(txt) {
            return Err(
                "Tệp khoá chính ở dạng base64 cần phê duyệt crate `base64` để giải mã".to_string(),
            );
        } else {
            return Err(format!(
                "Nội dung tệp khoá chính {} không hợp lệ (cần 32 byte thô hoặc 64 ký tự hex)",
                p.display()
            ));
        }
    };

    Ok(KhoaChinhTai {
        khoa,
        nguon: p.display().to_string(),
    })
}

/// Lấy khoá chính 32 byte theo thứ tự ưu tiên: `WEB2API_KHOA_CHINH`, `WEB2API_KHOA_CHINH_TEP`, hoặc `None`.
pub fn lay_khoa_chinh(cau_hinh: &CauHinh) -> Result<Option<[u8; 32]>, String> {
    if let Some(ref tu_bien) = cau_hinh.khoa_chinh {
        let s = tu_bien.trim();
        if s.len() == 64 {
            return giai_ma_hex_32(s).map(Some);
        }
        if co_the_la_base64_khoa(s) {
            return Err(
                "Khoá chính WEB2API_KHOA_CHINH dạng base64 cần phê duyệt crate `base64`".to_string(),
            );
        }
        return Err("Khoá chính từ WEB2API_KHOA_CHINH không hợp lệ (cần 64 ký tự hex)".to_string());
    }

    if let Some(ref tep) = cau_hinh.khoa_chinh_tep {
        let tai = kiem_tra_tep_khoa_chinh(tep, &cau_hinh.data_dir)?;
        return Ok(Some(tai.khoa));
    }

    if cau_hinh.bat_buoc_ma_hoa {
        return Err(
            "Bắt buộc mã hoá (WEB2API_BAT_BUOC_MA_HOA=1) nhưng không tìm thấy khoá chính hợp lệ"
                .to_string(),
        );
    }

    Ok(None)
}

fn giai_ma_tep_bi_mat(
    p: &Path,
    raw: &[u8],
    cau_hinh: &CauHinh,
    bo_giai_ma: &dyn BoGiaiMaKhoa,
) -> Result<Vec<u8>, String> {
    let khoa_chinh = lay_khoa_chinh(cau_hinh)?;
    if !raw.starts_with(TIEN_TO_MA_HOA) {
        if khoa_chinh.is_some() && !cau_hinh.cho_doc_ro {
            return Err(format!(
                "Tệp {} không có tiêu đề mã hoá W2A1 (từ chối bản rõ khi đã cấu hình khoá chính)",
                p.display()
            ));
        }
        return Ok(raw.to_vec());
    }
    let Some(k) = khoa_chinh else {
        return Err(format!(
            "Tệp {} đã mã hoá W2A1 nhưng chưa cấu hình khoá chính (WEB2API_KHOA_CHINH)",
            p.display()
        ));
    };
    let (nonce, ban_ma) = tach_goi_w2a1(raw)?;
    let aad = tinh_aad(p, &cau_hinh.data_dir)?;
    bo_giai_ma.giai_ma(&k, nonce, ban_ma, aad.as_bytes())
}

/// Đọc khoá quản trị ở chế độ CHỈ-ĐỌC (không bao giờ sinh hoặc ghi tệp `admin_key`).
pub fn doc_admin_key_chi_doc(
    cau_hinh: &CauHinh,
    bo_giai_ma: &dyn BoGiaiMaKhoa,
) -> Result<Option<String>, String> {
    if let Some(ref tu_bien) = cau_hinh.admin_key {
        return Ok(Some(tu_bien.clone()));
    }

    let p = duong_an_toan_trong_goc(&cau_hinh.data_dir, "admin_key")?;
    match fs::symlink_metadata(&p) {
        Ok(meta) => {
            if meta.file_type().is_symlink() || !meta.is_file() {
                return Err(format!("{} không phải tệp thường hợp lệ", p.display()));
            }
        }
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(format!("Không đọc được {}: {e}", p.display())),
    }

    let raw = fs::read(&p).map_err(|e| format!("Không đọc được {}: {e}", p.display()))?;
    let pt = giai_ma_tep_bi_mat(&p, &raw, cau_hinh, bo_giai_ma)?;
    let chuoi = String::from_utf8(pt)
        .map_err(|_| format!("Nội dung {} không phải chuỗi UTF-8 hợp lệ", p.display()))?;
    let sach = chuoi.trim().to_string();
    if sach.is_empty() {
        return Err(format!("{} rỗng", p.display()));
    }
    Ok(Some(sach))
}

fn la_id_khoa_hop_le(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 64
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

fn la_bam_sha256_hex(s: &str) -> bool {
    s.len() == 64
        && s.bytes()
            .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

fn la_ma_kha_nang(s: &str) -> bool {
    let b = s.as_bytes();
    !b.is_empty()
        && b.len() <= 31
        && b[0].is_ascii_lowercase()
        && b[1..]
            .iter()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == b'_')
}

/// Kiểm tra một phần tử phạm vi hợp lệ (`*`, mã khả năng, hoặc `<kha_nang>@<module>`).
pub fn la_ma_pham_vi(x: &str) -> bool {
    if x.is_empty() {
        return false;
    }
    if x == "*" {
        return true;
    }
    if let Some((phan_kn, phan_mod)) = x.split_once('@') {
        if phan_kn.is_empty() || phan_mod.is_empty() || phan_mod.contains('@') {
            return false;
        }
        if !id_hop_le(phan_mod) || ID_DANH_RIENG.contains(&phan_mod) {
            return false;
        }
        if phan_kn == "*" {
            return true;
        }
        let mut phan = phan_kn.split(':');
        let Some(p1) = phan.next() else {
            return false;
        };
        let p2 = phan.next();
        if phan.next().is_some() {
            return false;
        }
        return la_ma_kha_nang(p1) && p2.is_none_or(la_ma_kha_nang);
    }
    let mut phan = x.split(':');
    let Some(p1) = phan.next() else {
        return false;
    };
    let p2 = phan.next();
    if phan.next().is_some() {
        return false;
    }
    la_ma_kha_nang(p1) && p2.is_none_or(la_ma_kha_nang)
}

fn chuan_hoa_pham_vi_tu_json(val: &Value) -> Result<Vec<String>, String> {
    let Some(arr) = val.as_array() else {
        return Err("«pham_vi» phải là danh sách chuỗi".to_string());
    };
    if arr.len() > TOI_DA_PHAN_TU_PHAM_VI {
        return Err(format!(
            "«pham_vi» vượt quá {TOI_DA_PHAN_TU_PHAM_VI} phần tử"
        ));
    }
    let mut kq = Vec::with_capacity(arr.len());
    for muc in arr {
        let Some(s) = muc.as_str() else {
            return Err("Phần tử «pham_vi» phải là chuỗi".to_string());
        };
        if !la_ma_pham_vi(s) {
            return Err(format!("Mã phạm vi không hợp lệ: {s}"));
        }
        if !kq.iter().any(|da| da == s) {
            kq.push(s.to_string());
        }
    }
    if kq.is_empty() {
        return Err("«pham_vi» không được rỗng".to_string());
    }
    Ok(kq)
}

fn doc_chuoi_tuy_chon(obj: &serde_json::Map<String, Value>, key: &str, idx: usize) -> Result<Option<String>, String> {
    match obj.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) => Ok(Some(s.clone())),
        Some(_) => Err(format!("khoa[{idx}]: «{key}» phải là chuỗi hoặc null")),
    }
}

/// Đọc và kiểm chặt `khoa_khach.json` (khớp `app.khoa_khach.kiem_tep`); tệp chưa có → rỗng; hỏng → `Err`.
pub fn doc_khoa_khach_chi_doc(data_dir: &Path) -> Result<Vec<BanGhiKhoaKhach>, String> {
    let p = duong_an_toan_trong_goc(data_dir, "khoa_khach.json")?;
    let raw = match fs::read(&p) {
        Ok(b) => b,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(format!("Không đọc được {}: {e}", p.display())),
    };
    let root: Value = serde_json::from_slice(&raw)
        .map_err(|e| format!("{} hỏng định dạng JSON: {e}", p.display()))?;
    let ds = root
        .as_object()
        .and_then(|o| o.get("khoa"))
        .and_then(|v| v.as_array())
        .ok_or_else(|| "cần dạng {\"khoa\": [...]}".to_string())?;

    let mut ra = Vec::with_capacity(ds.len());
    let mut id_da_thay = BTreeSet::new();
    let mut bam_da_thay = BTreeSet::new();

    for (i, muc) in ds.iter().enumerate() {
        let obj = muc
            .as_object()
            .ok_or_else(|| format!("khoa[{i}]: phải là đối tượng"))?;

        let id = obj
            .get("id")
            .and_then(|v| v.as_str())
            .filter(|s| la_id_khoa_hop_le(s))
            .ok_or_else(|| format!("khoa[{i}]: «id» phải gồm chữ, số, «_», «-» (1–64 ký tự)"))?
            .to_string();

        let bam = obj
            .get("bam")
            .and_then(|v| v.as_str())
            .filter(|s| la_bam_sha256_hex(s))
            .ok_or_else(|| format!("khoa[{i}]: «bam» phải là SHA-256 dạng 64 ký tự hex thường"))?
            .to_string();

        let bam_cu_val = obj.get("bam_cu").filter(|v| !v.is_null());
        let cu_het_han_val = obj.get("cu_het_han").filter(|v| !v.is_null());
        let (bam_cu, cu_het_han) = match (bam_cu_val, cu_het_han_val) {
            (None, None) => (None, None),
            (Some(bc_v), Some(chh_v)) => {
                let bc = bc_v
                    .as_str()
                    .filter(|s| la_bam_sha256_hex(s))
                    .ok_or_else(|| {
                        format!("khoa[{i}]: «bam_cu» phải là SHA-256 dạng 64 ký tự hex thường")
                    })?
                    .to_string();
                let chh = chh_v
                    .as_str()
                    .filter(|s| parse_iso_utc_secs(s).is_some())
                    .ok_or_else(|| {
                        format!("khoa[{i}]: «cu_het_han» phải là chuỗi thời gian ISO hợp lệ")
                    })?
                    .to_string();
                if bc == bam {
                    return Err(format!(
                        "khoa[{i}]: «bam_cu» không được trùng «bam» của chính khoá này"
                    ));
                }
                if bam_da_thay.contains(&bc) {
                    return Err(format!("khoa[{i}]: «bam_cu» trùng băm mục trước"));
                }
                (Some(bc), Some(chh))
            }
            _ => {
                return Err(format!(
                    "khoa[{i}]: phải có đủ cả «bam_cu» và «cu_het_han» (hoặc không có cả hai)"
                ));
            }
        };

        if id_da_thay.contains(&id) || bam_da_thay.contains(&bam) {
            return Err(format!("khoa[{i}]: «id» hoặc «bam» trùng mục trước"));
        }

        let bat = obj
            .get("bat")
            .and_then(|v| v.as_bool())
            .ok_or_else(|| format!("khoa[{i}]: «bat» phải là true/false"))?;

        let pv_val = obj
            .get("pham_vi")
            .ok_or_else(|| format!("khoa[{i}]: thiếu «pham_vi»"))?;
        let pham_vi = chuan_hoa_pham_vi_tu_json(pv_val)
            .map_err(|e| format!("khoa[{i}]: {e}"))?;

        let nhan = match obj.get("nhan") {
            None => "Khoá khách".to_string(),
            Some(Value::String(s)) => s.clone(),
            Some(_) => return Err(format!("khoa[{i}]: «nhan» phải là chuỗi")),
        };

        let so_luot = match obj.get("so_luot") {
            None => 0,
            Some(v) => v
                .as_u64()
                .ok_or_else(|| format!("khoa[{i}]: «so_luot» phải là số nguyên >= 0"))?,
        };

        let tao_luc = doc_chuoi_tuy_chon(obj, "tao_luc", i)?;
        let dung_cuoi = doc_chuoi_tuy_chon(obj, "dung_cuoi", i)?;
        let het_han = doc_chuoi_tuy_chon(obj, "het_han", i)?;
        let chu_id = match obj.get("chu_id") {
            None | Some(Value::Null) => None,
            Some(Value::String(s)) if la_id_khoa_hop_le(s) => Some(s.clone()),
            Some(_) => {
                return Err(format!(
                    "khoa[{i}]: «chu_id» phải là null hoặc mã người dùng hợp lệ"
                ));
            }
        };

        id_da_thay.insert(id.clone());
        bam_da_thay.insert(bam.clone());
        if let Some(ref bc) = bam_cu {
            bam_da_thay.insert(bc.clone());
        }

        ra.push(BanGhiKhoaKhach {
            id,
            nhan,
            bat,
            pham_vi,
            bam,
            bam_cu,
            cu_het_han,
            het_han,
            chu_id,
            tao_luc,
            dung_cuoi,
            so_luot,
        });
    }

    Ok(ra)
}

/// Đọc `nguoi_dung.json` ở chế độ CHỈ-ĐỌC; tệp chưa có → rỗng; hỏng/sai cấu trúc → `Err`.
pub fn doc_nguoi_dung_chi_doc(data_dir: &Path) -> Result<Vec<BanGhiNguoiDung>, String> {
    let p = duong_an_toan_trong_goc(data_dir, "nguoi_dung.json")?;
    let raw = match fs::read(&p) {
        Ok(b) => b,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(format!("Không đọc được {}: {e}", p.display())),
    };
    let root: Value = serde_json::from_slice(&raw)
        .map_err(|e| format!("{} hỏng định dạng JSON: {e}", p.display()))?;
    let ds = root
        .as_object()
        .and_then(|o| o.get("nguoi_dung"))
        .and_then(|v| v.as_array())
        .ok_or_else(|| "cần dạng {\"nguoi_dung\": [...]}".to_string())?;

    let mut ra = Vec::with_capacity(ds.len());
    for (i, muc) in ds.iter().enumerate() {
        let obj = muc
            .as_object()
            .ok_or_else(|| format!("nguoi_dung[{i}]: phải là đối tượng"))?;
        let id = obj
            .get("id")
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
            .ok_or_else(|| format!("nguoi_dung[{i}]: thiếu «id» hợp lệ"))?
            .to_string();
        let vai = match obj.get("vai") {
            None | Some(Value::Null) => "user".to_string(),
            Some(Value::String(s)) => s.clone(),
            Some(_) => return Err(format!("nguoi_dung[{i}]: «vai» phải là chuỗi")),
        };
        let bat = match obj.get("bat") {
            None => true,
            Some(v) => v
                .as_bool()
                .ok_or_else(|| format!("nguoi_dung[{i}]: «bat» phải là true/false"))?,
        };
        let pham_vi_toi_da = match obj.get("pham_vi_toi_da") {
            None | Some(Value::Null) => Vec::new(),
            Some(Value::Array(arr)) => arr
                .iter()
                .filter_map(|v| v.as_str().map(str::to_string))
                .collect(),
            Some(_) => {
                return Err(format!(
                    "nguoi_dung[{i}]: «pham_vi_toi_da» phải là danh sách chuỗi"
                ));
            }
        };
        ra.push(BanGhiNguoiDung {
            id,
            vai,
            bat,
            pham_vi_toi_da,
        });
    }
    Ok(ra)
}

fn doc_json_tuy_chon(data_dir: &Path, rel: &str) -> Option<Value> {
    let p = duong_an_toan_trong_goc(data_dir, rel).ok()?;
    let raw = fs::read(&p).ok()?;
    serde_json::from_slice(&raw).ok()
}

fn mang_chuoi(val: Option<&Value>) -> Vec<String> {
    val.and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|x| x.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default()
}

/// Nạp snapshot sổ module, cài đặt model, sổ model và combo (CHỈ-ĐỌC; thiếu tệp → rỗng).
pub fn nap_snapshot_va_model(data_dir: &Path) -> ThongTinSnapshot {
    let mut snap = ThongTinSnapshot::default();

    // 1. Quét `modules/*/manifest.json`
    if let Ok(tm_modules) = duong_an_toan_trong_goc(data_dir, "modules")
        && let Ok(entries) = fs::read_dir(&tm_modules)
    {
        for entry in entries.flatten() {
            let Ok(ft) = entry.file_type() else {
                continue;
            };
            if !ft.is_dir() || ft.is_symlink() {
                continue;
            }
            let Some(dir_name) = entry.file_name().to_str().map(str::to_string) else {
                continue;
            };
            if !id_hop_le(&dir_name) {
                continue;
            }
            let rel_mf = format!("modules/{dir_name}/manifest.json");
            let Some(val) = doc_json_tuy_chon(data_dir, &rel_mf) else {
                continue;
            };
            let Some(obj) = val.as_object() else {
                continue;
            };
            let Some(id) = obj.get("id").and_then(|v| v.as_str()).filter(|s| id_hop_le(s)) else {
                continue;
            };
            let Some(tien_to) = obj.get("tien_to").and_then(|v| v.as_str()).filter(|s| !s.is_empty()) else {
                continue;
            };
            let ten = obj
                .get("ten")
                .and_then(|v| v.as_str())
                .unwrap_or(id)
                .to_string();
            let cung_cap = mang_chuoi(obj.get("cung_cap"));
            let nguy_hiem = mang_chuoi(obj.get("nguy_hiem"));
            snap.catalog.insert(
                id.to_string(),
                MucCatalog {
                    id: id.to_string(),
                    ten,
                    tien_to: tien_to.to_string(),
                    cung_cap,
                    nguy_hiem,
                },
            );
        }
    }

    // 2. Đọc `modules.json` -> đánh dấu module cục bộ đã liên kết vào `dang_chay`
    if let Some(val) = doc_json_tuy_chon(data_dir, "modules.json")
        && let Some(arr) = val
            .as_object()
            .and_then(|o| o.get("modules"))
            .and_then(|v| v.as_array())
    {
        for muc in arr {
            if let Some(id) = muc.as_object().and_then(|o| o.get("id")).and_then(|v| v.as_str())
                && snap.catalog.contains_key(id)
            {
                snap.dang_chay.insert(id.to_string());
            }
        }
    }

    // 3. Đọc `tu_xa.json`
    if let Some(val) = doc_json_tuy_chon(data_dir, "tu_xa.json")
        && let Some(arr) = val
            .as_object()
            .and_then(|o| o.get("modules"))
            .and_then(|v| v.as_array())
    {
        for muc in arr {
            let Some(obj) = muc.as_object() else {
                continue;
            };
            let Some(id) = obj.get("id").and_then(|v| v.as_str()).filter(|s| id_hop_le(s)) else {
                continue;
            };
            let Some(tien_to) = obj
                .get("tien_to")
                .and_then(|v| v.as_str())
                .filter(|s| !s.is_empty())
            else {
                continue;
            };
            let Some(base_url) = obj
                .get("base_url")
                .and_then(|v| v.as_str())
                .filter(|s| !s.is_empty())
            else {
                continue;
            };
            let ten = obj
                .get("ten")
                .and_then(|v| v.as_str())
                .unwrap_or(id)
                .to_string();
            let bat = obj.get("bat").and_then(|v| v.as_bool()).unwrap_or(true);
            let la_nut_gpu = obj
                .get("la_nut_gpu")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let kha_nang = obj.get("kha_nang").and_then(|v| v.as_array()).map(|a| {
                a.iter()
                    .filter_map(|x| x.as_str().map(str::to_string))
                    .collect()
            });
            let kha_nang_bat = obj.get("kha_nang_bat").and_then(|v| v.as_array()).map(|a| {
                a.iter()
                    .filter_map(|x| x.as_str().map(str::to_string))
                    .collect()
            });
            snap.tu_xa.insert(
                id.to_string(),
                MucTuXa {
                    id: id.to_string(),
                    ten,
                    tien_to: tien_to.to_string(),
                    base_url: base_url.to_string(),
                    bat,
                    la_nut_gpu,
                    kha_nang,
                    kha_nang_bat,
                },
            );
            if bat {
                snap.dang_chay.insert(id.to_string());
            }
        }
    }

    // 4. Đọc `model.json`
    if let Some(val) = doc_json_tuy_chon(data_dir, "model.json")
        && let Some(obj) = val.as_object()
    {
        for (mod_id, muc_v) in obj {
            let Some(muc) = muc_v.as_object() else {
                continue;
            };
            let tat = mang_chuoi(muc.get("tat"));
            let mut mac_dinh = BTreeMap::new();
            if let Some(md) = muc.get("mac_dinh").and_then(|v| v.as_object()) {
                for (nhom, model_id) in md {
                    if let Some(m_str) = model_id.as_str() {
                        mac_dinh.insert(nhom.clone(), m_str.to_string());
                    }
                }
            }
            snap.model_cai_dat
                .insert(mod_id.clone(), CaiDatModelModule { tat, mac_dinh });
        }
    }

    // 5. Đọc `model_so.json`
    if let Some(val) = doc_json_tuy_chon(data_dir, "model_so.json")
        && let Some(mods) = val
            .as_object()
            .and_then(|o| o.get("modules"))
            .and_then(|v| v.as_object())
    {
        for (mod_id, ds_val) in mods {
            let mut list = Vec::new();
            if let Some(map) = ds_val.as_object() {
                for (mid, info_v) in map {
                    let info = info_v.as_object();
                    let con = info
                        .and_then(|o| o.get("con"))
                        .and_then(|v| v.as_bool())
                        .unwrap_or(true);
                    let nhan = info
                        .and_then(|o| o.get("nhan"))
                        .and_then(|v| v.as_str())
                        .map(str::to_string);
                    let kha_nang = info.and_then(|o| o.get("kha_nang")).and_then(|v| {
                        v.as_array().map(|a| {
                            a.iter()
                                .filter_map(|x| x.as_str().map(str::to_string))
                                .collect()
                        })
                    });
                    list.push(MucModelSo {
                        id: mid.clone(),
                        nhan,
                        kha_nang,
                        con,
                    });
                }
            } else if let Some(arr) = ds_val.as_array() {
                for item in arr {
                    if let Some(obj) = item.as_object()
                        && let Some(mid) = obj.get("id").and_then(|v| v.as_str())
                    {
                        let con = obj.get("con").and_then(|v| v.as_bool()).unwrap_or(true);
                        let nhan = obj
                            .get("nhan")
                            .and_then(|v| v.as_str())
                            .map(str::to_string);
                        let kha_nang = obj.get("kha_nang").and_then(|v| {
                            v.as_array().map(|a| {
                                a.iter()
                                    .filter_map(|x| x.as_str().map(str::to_string))
                                    .collect()
                            })
                        });
                        list.push(MucModelSo {
                            id: mid.to_string(),
                            nhan,
                            kha_nang,
                            con,
                        });
                    }
                }
            }
            if !list.is_empty() {
                snap.model_so.insert(mod_id.clone(), list);
            }
        }
    }

    // 6. Đọc `combo.json`
    if let Some(val) = doc_json_tuy_chon(data_dir, "combo.json")
        && let Some(obj) = val.as_object()
    {
        for (ten, muc_v) in obj {
            if !id_hop_le(ten) {
                continue;
            }
            let Some(muc) = muc_v.as_object() else {
                continue;
            };
            let Some(buoc_arr) = muc.get("buoc").and_then(|v| v.as_array()) else {
                continue;
            };
            let mut buoc = Vec::new();
            for b in buoc_arr {
                if let Some(b_obj) = b.as_object()
                    && let Some(model) = b_obj.get("model").and_then(|v| v.as_str())
                {
                    let bat = b_obj.get("bat").and_then(|v| v.as_bool()).unwrap_or(true);
                    buoc.push(BuocCombo {
                        model: model.to_string(),
                        bat,
                    });
                }
            }
            if buoc.is_empty() {
                continue;
            }
            let kha_nang = {
                let ds = mang_chuoi(muc.get("kha_nang"));
                if ds.is_empty() {
                    vec!["chat".to_string()]
                } else {
                    ds
                }
            };
            snap.combos.insert(
                ten.clone(),
                MucCombo {
                    ten: ten.clone(),
                    kha_nang,
                    buoc,
                },
            );
        }
    }

    snap
}

/// Đọc bí mật của một module từ xa từ `bi_mat/<id>.json` (hỗ trợ W2A1 và chống hạ cấp bản rõ).
pub fn doc_bi_mat_tu_xa(
    cau_hinh: &CauHinh,
    id: &str,
    bo_giai_ma: &dyn BoGiaiMaKhoa,
) -> Result<BiMatTuXa, String> {
    if !id_hop_le(id) {
        return Err("ID module bí mật không hợp lệ".to_string());
    }
    let rel = format!("bi_mat/{id}.json");
    let p = duong_an_toan_trong_goc(&cau_hinh.data_dir, &rel)?;
    let raw = match fs::read(&p) {
        Ok(b) => b,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(BiMatTuXa::default()),
        Err(e) => return Err(format!("Không đọc được {}: {e}", p.display())),
    };

    let pt = giai_ma_tep_bi_mat(&p, &raw, cau_hinh, bo_giai_ma)?;
    let val: Value = serde_json::from_slice(&pt)
        .map_err(|e| format!("{} hỏng định dạng JSON: {e}", p.display()))?;
    let obj = val
        .as_object()
        .ok_or_else(|| format!("Nội dung {} không phải đối tượng JSON", p.display()))?;

    let api_key = obj
        .get("api_key")
        .and_then(|v| v.as_str())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());

    let mut header_them = BTreeMap::new();
    if let Some(ht) = obj.get("header_them").and_then(|v| v.as_object()) {
        for (k, v) in ht {
            if let Some(vs) = v.as_str() {
                header_them.insert(k.clone(), vs.to_string());
            }
        }
    }

    Ok(BiMatTuXa {
        api_key,
        header_them,
    })
}

/// Đọc JSON bí mật của một module từ `bi_mat/<id>.json` (hỗ trợ W2A1 và chống hạ cấp bản rõ).
pub fn doc_bi_mat_module_json(
    cau_hinh: &CauHinh,
    id: &str,
    bo_giai_ma: &dyn BoGiaiMaKhoa,
) -> Result<Option<Value>, String> {
    if !id_hop_le(id) {
        return Err("ID module bí mật không hợp lệ".to_string());
    }
    let rel = format!("bi_mat/{id}.json");
    let p = duong_an_toan_trong_goc(&cau_hinh.data_dir, &rel)?;
    let raw = match fs::read(&p) {
        Ok(b) => b,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(format!("Không đọc được tệp bí mật module: {e}")),
    };

    let pt = giai_ma_tep_bi_mat(&p, &raw, cau_hinh, bo_giai_ma)?;
    let val: Value = serde_json::from_slice(&pt)
        .map_err(|_| "Tệp bí mật module hỏng định dạng JSON".to_string())?;
    Ok(Some(val))
}

/// Kiểm tra nhanh module có cấu hình bí mật hoặc đã liên kết trong `modules.json` hay không.
pub fn co_cau_hinh_module(data_dir: &Path, id: &str) -> bool {
    if !id_hop_le(id) {
        return false;
    }
    let rel = format!("bi_mat/{id}.json");
    if let Ok(p) = duong_an_toan_trong_goc(data_dir, &rel)
        && fs::symlink_metadata(&p).is_ok()
    {
        return true;
    }
    if let Some(val) = doc_json_tuy_chon(data_dir, "modules.json")
        && let Some(arr) = val
            .as_object()
            .and_then(|o| o.get("modules"))
            .and_then(|v| v.as_array())
    {
        return arr.iter().any(|m| {
            m.as_object()
                .and_then(|o| o.get("id"))
                .and_then(|v| v.as_str())
                == Some(id)
        });
    }
    false
}

/// Đọc tệp cookie chỉ dành cho quản trị (`!symlink`, tệp thường, quyền Unix `0600`/`0400`, tối đa 1 MiB).
///
/// Hỗ trợ 3 định dạng: mảng JSON `["..."]`, đối tượng JSON `{"cookies": ["..."]}`,
/// hoặc văn bản thuần mỗi dòng một chuỗi cookie (bỏ dòng trống và dòng bắt đầu bằng `#`).
/// Thông báo lỗi tuyệt đối không bao giờ chứa nội dung cookie.
pub fn doc_tep_cookies_quan_tri(p: &Path) -> Result<Vec<String>, String> {
    const TOI_DA_TEP_COOKIE: u64 = 1024_u64 * 1024_u64;

    let meta = fs::symlink_metadata(p)
        .map_err(|e| format!("Không đọc được tệp cookie {}: {e}", p.display()))?;
    if meta.file_type().is_symlink() {
        return Err(format!(
            "Tệp cookie {} không được là liên kết tượng trưng",
            p.display()
        ));
    }
    if !meta.is_file() {
        return Err(format!("Tệp cookie {} không phải tệp thường", p.display()));
    }
    if meta.len() > TOI_DA_TEP_COOKIE {
        return Err(format!(
            "Tệp cookie {} vượt quá giới hạn 1 MiB",
            p.display()
        ));
    }

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let quyen = meta.permissions().mode() & 0o777;
        if (quyen & 0o077) != 0 {
            return Err(format!(
                "Tệp cookie {} có quyền quá rộng (0o{:o}); bắt buộc chỉ chủ sở hữu đọc (0600/0400)",
                p.display(),
                quyen
            ));
        }
    }

    let raw = fs::read(p).map_err(|e| format!("Không đọc được tệp cookie {}: {e}", p.display()))?;
    let txt = std::str::from_utf8(&raw)
        .map_err(|_| format!("Tệp cookie {} không phải UTF-8 hợp lệ", p.display()))?;
    let trimmed = txt.trim();
    if trimmed.is_empty() {
        return Ok(Vec::new());
    }

    if trimmed.starts_with('[') {
        let val: Value = serde_json::from_str(trimmed)
            .map_err(|_| "Tệp cookie JSON mảng không hợp lệ".to_string())?;
        let arr = val
            .as_array()
            .ok_or_else(|| "Tệp cookie phải là mảng chuỗi JSON".to_string())?;
        let mut ds = Vec::with_capacity(arr.len());
        for muc in arr {
            let s = muc
                .as_str()
                .ok_or_else(|| "Mỗi phần tử trong tệp cookie JSON phải là chuỗi".to_string())?
                .trim();
            if !s.is_empty() {
                ds.push(s.to_string());
            }
        }
        return Ok(ds);
    }

    if trimmed.starts_with('{') {
        let val: Value = serde_json::from_str(trimmed)
            .map_err(|_| "Tệp cookie JSON đối tượng không hợp lệ".to_string())?;
        let arr = val
            .as_object()
            .and_then(|o| o.get("cookies"))
            .and_then(Value::as_array)
            .ok_or_else(|| "Tệp cookie JSON cần trường \"cookies\" là mảng chuỗi".to_string())?;
        let mut ds = Vec::with_capacity(arr.len());
        for muc in arr {
            let s = muc
                .as_str()
                .ok_or_else(|| "Mỗi phần tử trong \"cookies\" phải là chuỗi".to_string())?
                .trim();
            if !s.is_empty() {
                ds.push(s.to_string());
            }
        }
        return Ok(ds);
    }

    let mut ds = Vec::new();
    for dong in trimmed.lines() {
        let s = dong.trim();
        if s.is_empty() || s.starts_with('#') {
            continue;
        }
        ds.push(s.to_string());
    }
    Ok(ds)
}
