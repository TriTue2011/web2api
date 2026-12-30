//! Các tuyến `/api/nguon-git*`, đồng bộ GitHub API và cài/duyệt module từ tarball chốt theo commit.
//!
//! Tương thích định dạng tệp dữ liệu với `app/nguon_git.py`:
//! `nguon_git.json`, `nguon_git_trang_thai.json`, `nguon_git_nguon.json`,
//! `nguon_git_trang_thai_nguon.json`, `bi_mat/_nguon_git*.json`, `modules/<id>/.nguon.json`,
//! `cho_duyet_quyen.json`.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fs;
use std::net::{IpAddr, SocketAddr};
use std::path::{Component, Path, PathBuf};
use std::sync::Mutex;
use std::time::Duration;

use axum::Router;
use axum::body::to_bytes;
use axum::extract::{Path as AxumPath, Request, State};
use axum::http::{HeaderValue, Method, StatusCode, header};
use axum::response::{IntoResponse, Json, Response};
use axum::routing::any;
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as B64_STD;
use serde_json::{Map, Value, json};
use tokio::sync::{Mutex as AsyncMutex, Notify};

use crate::AppState;
use crate::cau_hinh::CauHinh;
use crate::crypto::{BoGiaiMaKhoa, sha256_hex, so_bang_thoi_gian_hang};
use crate::kho::{
    che_bi_mat, doc_tep_bi_mat_rel_json, duong_an_toan_trong_goc, ghi_nguyen_tu_quyen,
    ghi_tep_bi_mat_json, ghi_tep_cong_khai_json, xoa_tep_an_toan,
};
use crate::kho_module::{self, MucCatalogDayDu};
use crate::kho_web::sinh_token;
use crate::loi::LoiApi;
use crate::nen_tar_gz::{TRAN_BLOB, TRAN_TONG, giai_nen_gzip, tach_tar_module};
use crate::ssrf::kiem_va_phan_giai_url;
use crate::thoi_gian::{ghi_iso_utc_secs, unix_now_secs};
use crate::xac_thuc_web::can_quan_tri;

pub const THU_MUC_MAC_DINH: &str = "modules";
pub const ID_NGUON_CHINH: &str = "chinh";
const TEN_BI_MAT: &str = "_nguon_git";
const TEP_CAU_HINH: &str = "nguon_git.json";
const TEP_TRANG_THAI: &str = "nguon_git_trang_thai.json";
const TEP_NGUON_PHU: &str = "nguon_git_nguon.json";
/// Khoá ghi chung hai tệp trạng thái: chụp bản sao và ghi phải nguyên tử theo nhau.
static KHOA_GHI_TRANG_THAI: std::sync::Mutex<()> = std::sync::Mutex::new(());
const TEP_TT_NGUON: &str = "nguon_git_trang_thai_nguon.json";
const HAN_MUC_THAP: u64 = 10;
const TRAN_MA_XAC_NHAN: usize = 100;
const KY_HAN_DUYET_HANG_B_NGAY: i64 = 30;
const TRAN_LUI_GIAY: f64 = 1800.0;

/// Kết quả nội bộ của thao tác cài/duyệt module từ git.
#[derive(Debug, Clone)]
pub enum KetQuaCaiGit {
    ThanhCong(Value),
    CanXacNhanCaiMoi(Value),
    CanDuyetQuyen(Value),
}

#[derive(Debug, Clone)]
struct CauHinhNguon {
    id: String,
    repo: String,
    nhanh: String,
    thu_muc: String,
    chu_ky_giay: u64,
    tu_dong: bool,
    yeu_cau_chu_ky: bool,
    la_env: bool,
}

impl CauHinhNguon {
    fn thanh_json_luu(&self) -> Value {
        json!({
            "repo": self.repo,
            "nhanh": self.nhanh,
            "thu_muc": self.thu_muc,
            "chu_ky_giay": self.chu_ky_giay,
            "tu_dong": self.tu_dong,
            "yeu_cau_chu_ky": self.yeu_cau_chu_ky,
        })
    }

    fn thanh_json_phu(&self) -> Value {
        json!({
            "id": self.id,
            "repo": self.repo,
            "nhanh": self.nhanh,
            "thu_muc": self.thu_muc,
            "chu_ky_giay": self.chu_ky_giay,
            "tu_dong": self.tu_dong,
            "yeu_cau_chu_ky": self.yeu_cau_chu_ky,
        })
    }
}

#[derive(Debug, Clone)]
struct MucCay {
    path: String,
    loai: String,
    mode: String,
}

#[derive(Debug, Clone, Default)]
struct CayNguon {
    muc: Vec<MucCay>,
    blob: HashMap<String, String>,
}

#[derive(Debug, Clone)]
struct MaXacNhanCai {
    id: String,
    sha_commit: String,
    bam_ma: String,
    het_han: i64,
}

struct DuLieuNoiBo {
    trang_thai: Map<String, Value>,
    tt_nguon: HashMap<String, Map<String, Value>>,
    cay_nguon: HashMap<String, CayNguon>,
    lan_dau_chinh: bool,
    lan_dau_nguon: HashMap<String, bool>,
    /// Nguồn vừa đổi cấu hình: vòng nền bỏ hẹn cũ và đồng bộ ngay.
    vua_doi: BTreeSet<String>,
    ghi_chu: HashMap<(String, String), (String, String)>,
    tu_dong_hong: HashMap<(String, String), String>,
    ma_xac_nhan: Vec<MaXacNhanCai>,
    lan_loi: u32,
}

/// Trạng thái đồng bộ và cài module từ git dùng chung giữa các tuyến và vòng nền.
pub struct TrangThaiNguonGit {
    noi_bo: Mutex<DuLieuNoiBo>,
    khoa_async: AsyncMutex<()>,
    danh_thuc: Notify,
}

struct LoiGit {
    thong_diep: String,
    ma: u16,
    cho_den: Option<i64>,
}

impl LoiGit {
    fn moi(thong_diep: impl Into<String>, ma: u16) -> Self {
        Self {
            thong_diep: thong_diep.into(),
            ma,
            cho_den: None,
        }
    }

    fn voi_cho(thong_diep: impl Into<String>, ma: u16, cho_den: Option<i64>) -> Self {
        Self {
            thong_diep: thong_diep.into(),
            ma,
            cho_den,
        }
    }

    fn thanh_loi_api(self) -> LoiApi {
        let code = match self.ma {
            400 => "invalid_request",
            404 => "not_found",
            409 => "conflict",
            422 => "unprocessable_entity",
            429 => "rate_limit_exceeded",
            _ => "upstream_error",
        };
        LoiApi::new(self.ma, self.thong_diep, None, Some(code))
    }
}

// ──────────────────────── Kiểm tra định dạng & băm git ────────────────────────

/// Mã đối tượng git SHA-1 của một blob (`sha1("blob <len>\0" + data)`).
fn bam_blob_git(du_lieu: &[u8]) -> String {
    use sha1::{Digest as _, Sha1};

    let mut hasher = Sha1::new();
    let header = format!("blob {}\0", du_lieu.len());
    hasher.update(header.as_bytes());
    hasher.update(du_lieu);
    let digest = hasher.finalize();
    let mut hex = String::with_capacity(40);
    for b in digest {
        use std::fmt::Write as _;
        let _ = write!(hex, "{b:02x}");
    }
    hex
}

fn sha_hop_le(s: &str) -> bool {
    s.len() == 40
        && s.bytes()
            .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

fn kiem_phan_ten_git(s: &str) -> bool {
    !s.is_empty()
        && s != "."
        && s != ".."
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'-'))
}

fn kiem_repo(repo: &str) -> Result<String, String> {
    let Some((chu, kho)) = repo.split_once('/') else {
        return Err("repo phải dạng chủ/kho, ví dụ TriTue2011/web2api".to_string());
    };
    if kho.contains('/') || !kiem_phan_ten_git(chu) || !kiem_phan_ten_git(kho) {
        return Err("repo phải dạng chủ/kho, ví dụ TriTue2011/web2api".to_string());
    }
    Ok(repo.to_string())
}

fn duong_an_toan_git(ten: &str, ten_tham_so: &str) -> Result<String, String> {
    if ten.is_empty()
        || ten.len() > 200
        || ten.starts_with('/')
        || ten.ends_with('/')
        || !ten.split('/').all(kiem_phan_ten_git)
    {
        return Err(format!(
            "{ten_tham_so} chỉ gồm chữ, số, . _ - và «/» giữa các phần (không «..»)"
        ));
    }
    Ok(ten.to_string())
}

fn kiem_id_nguon(id: &str) -> Result<String, String> {
    let b = id.as_bytes();
    let hop_le = (1..=32).contains(&b.len())
        && (b[0].is_ascii_lowercase() || b[0].is_ascii_digit())
        && b[1..]
            .iter()
            .all(|&c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, b'-' | b'_'));
    if !hop_le {
        return Err(
            "id nguồn chỉ gồm chữ thường, số, «-», «_», dài 1..32, bắt đầu bằng chữ/số"
                .to_string(),
        );
    }
    if id == ID_NGUON_CHINH {
        return Err(format!(
            "id {ID_NGUON_CHINH:?} dành riêng cho nguồn cấu hình cũ một-repo"
        ));
    }
    Ok(id.to_string())
}

fn kiem_cau_hinh_map(
    id: &str,
    than: &Map<String, Value>,
    cu: Option<&CauHinhNguon>,
) -> Result<CauHinhNguon, String> {
    let repo_raw = match than.get("repo") {
        Some(Value::String(s)) => s.as_str(),
        Some(_) => return Err("repo phải dạng chủ/kho, ví dụ TriTue2011/web2api".to_string()),
        None => cu.map_or("", |c| c.repo.as_str()),
    };
    let repo = kiem_repo(repo_raw)?;

    let nhanh_raw = match than.get("nhanh") {
        Some(Value::String(s)) => s.as_str(),
        Some(_) => return Err("nhanh phải là chuỗi".to_string()),
        None => cu.map_or("main", |c| c.nhanh.as_str()),
    };
    let nhanh = duong_an_toan_git(nhanh_raw, "nhanh")?;

    let thu_muc_raw = match than.get("thu_muc") {
        Some(Value::String(s)) => s.as_str(),
        Some(_) => return Err("thu_muc phải là chuỗi".to_string()),
        None => cu.map_or(THU_MUC_MAC_DINH, |c| c.thu_muc.as_str()),
    };
    let thu_muc = duong_an_toan_git(thu_muc_raw, "thu_muc")?;

    let chu_ky_giay = match than.get("chu_ky_giay") {
        None => cu.map_or(300_u64, |c| c.chu_ky_giay),
        Some(v) => {
            if v.is_boolean() {
                return Err("chu_ky_giay phải là số nguyên 1..86400".to_string());
            }
            let Some(n) = v.as_u64() else {
                return Err("chu_ky_giay phải là số nguyên 1..86400".to_string());
            };
            if !(1..=86_400).contains(&n) {
                return Err("chu_ky_giay phải là số nguyên 1..86400".to_string());
            }
            n
        }
    };

    let tu_dong = match than.get("tu_dong") {
        None => cu.is_some_and(|c| c.tu_dong),
        Some(Value::Bool(b)) => *b,
        Some(_) => return Err("tu_dong phải là true/false".to_string()),
    };
    let yeu_cau_chu_ky = match than.get("yeu_cau_chu_ky") {
        None => cu.is_some_and(|c| c.yeu_cau_chu_ky),
        Some(Value::Bool(b)) => *b,
        Some(_) => return Err("yeu_cau_chu_ky phải là true/false".to_string()),
    };

    Ok(CauHinhNguon {
        id: id.to_string(),
        repo,
        nhanh,
        thu_muc,
        chu_ky_giay,
        tu_dong,
        yeu_cau_chu_ky,
        la_env: false,
    })
}

fn kiem_nguon_moi(than: &Map<String, Value>) -> Result<CauHinhNguon, String> {
    let id_raw = than
        .get("id")
        .and_then(Value::as_str)
        .ok_or_else(|| {
            "id nguồn chỉ gồm chữ thường, số, «-», «_», dài 1..32, bắt đầu bằng chữ/số"
                .to_string()
        })?;
    let id = kiem_id_nguon(id_raw)?;
    kiem_cau_hinh_map(&id, than, None)
}

// ──────────────────────── Đọc/ghi tệp cấu hình & trạng thái ────────────────────────

fn doc_json_trang_thai_co_sua_hong(data_dir: &Path, ten: &str) -> Map<String, Value> {
    let Ok(p) = duong_an_toan_trong_goc(data_dir, ten) else {
        return Map::new();
    };
    let raw = match fs::read(&p) {
        Ok(b) => b,
        Err(_) => return Map::new(),
    };
    match serde_json::from_slice::<Value>(&raw) {
        Ok(Value::Object(map)) => map,
        Ok(_) | Err(_) => {
            // Giữ tệp hỏng cú pháp sang `.hong` để không mất dấu vết.
            let mut hong = p.with_file_name(format!("{ten}.hong"));
            let mut dem = 0_u32;
            while hong.exists() {
                dem += 1;
                hong = p.with_file_name(format!("{ten}.hong.{dem}"));
            }
            if let Err(e) = fs::rename(&p, &hong) {
                tracing::warn!(tep = ten, loi = %e, "Không đổi tên được tệp trạng thái git hỏng");
            } else {
                tracing::warn!(
                    tep = ten,
                    ban_hong = %hong.display(),
                    "Tệp trạng thái git hỏng JSON, đã đổi tên sang .hong"
                );
            }
            Map::new()
        }
    }
}

fn doc_cau_hinh_chinh(cau_hinh: &CauHinh) -> Option<CauHinhNguon> {
    if let Ok(p) = duong_an_toan_trong_goc(&cau_hinh.data_dir, TEP_CAU_HINH) {
        match fs::read(&p) {
            Ok(raw) => {
                let Ok(Value::Object(map)) = serde_json::from_slice::<Value>(&raw) else {
                    tracing::warn!("nguon_git.json hỏng JSON — không dùng cấu hình môi trường thay thế");
                    return None;
                };
                if !map.get("repo").and_then(Value::as_str).is_some_and(|s| !s.is_empty()) {
                    tracing::warn!("nguon_git.json thiếu repo — không dùng cấu hình môi trường thay thế");
                    return None;
                }
                match kiem_cau_hinh_map(ID_NGUON_CHINH, &map, None) {
                    Ok(cfg) => return Some(cfg),
                    Err(e) => {
                        tracing::warn!(loi = %e, "nguon_git.json sai cấu hình — coi như chưa cấu hình");
                        return None;
                    }
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => {
                tracing::warn!(loi = %e, "Không đọc được nguon_git.json — không dùng cấu hình môi trường thay thế");
                return None;
            }
        }
    }

    let repo_env = cau_hinh.git_repo.as_deref()?;
    let repo = kiem_repo(repo_env).ok()?;
    let nhanh = duong_an_toan_git(&cau_hinh.git_nhanh, "WEB2API_GIT_NHANH").ok()?;
    let thu_muc = duong_an_toan_git(&cau_hinh.git_thu_muc, "WEB2API_GIT_THU_MUC").ok()?;
    Some(CauHinhNguon {
        id: ID_NGUON_CHINH.to_string(),
        repo,
        nhanh,
        thu_muc,
        chu_ky_giay: 300,
        tu_dong: false,
        yeu_cau_chu_ky: false,
        la_env: true,
    })
}

fn doc_nguon_phu(data_dir: &Path) -> Vec<CauHinhNguon> {
    let Ok(p) = duong_an_toan_trong_goc(data_dir, TEP_NGUON_PHU) else {
        return Vec::new();
    };
    let raw = match fs::read(&p) {
        Ok(b) => b,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Vec::new(),
        Err(e) => {
            tracing::warn!(loi = %e, "Không đọc được nguon_git_nguon.json");
            return Vec::new();
        }
    };
    let root = match serde_json::from_slice::<Value>(&raw) {
        Ok(Value::Object(root)) => root,
        // Chuyển sang `.hong`, nếu không lần lưu sau ghi đè mất danh sách cũ.
        Ok(_) | Err(_) => doc_json_trang_thai_co_sua_hong(data_dir, TEP_NGUON_PHU),
    };
    let Some(arr) = root.get("nguon").and_then(Value::as_array) else {
        tracing::warn!("nguon_git_nguon.json thiếu danh sách nguon");
        let _ = doc_json_trang_thai_co_sua_hong(data_dir, TEP_NGUON_PHU);
        return Vec::new();
    };
    let mut ra = Vec::new();
    let mut thay = BTreeSet::new();
    for item in arr {
        let Some(obj) = item.as_object() else {
            continue;
        };
        match kiem_nguon_moi(obj) {
            Ok(cfg) => {
                if thay.insert(cfg.id.clone()) {
                    ra.push(cfg);
                }
            }
            Err(e) => {
                tracing::warn!(loi = %e, "Bỏ qua nguồn git phụ không hợp lệ");
            }
        }
    }
    ra
}

fn ghi_nguon_phu(data_dir: &Path, ds: &[CauHinhNguon]) -> Result<(), String> {
    // Đường đọc-rồi-ghi: tệp cũ không đọc được (khác NotFound) hoặc sai cấu trúc thì từ chối ghi đè.
    if let Ok(p) = duong_an_toan_trong_goc(data_dir, TEP_NGUON_PHU) {
        match fs::read(&p) {
            Ok(raw) => {
                let hop_le = matches!(serde_json::from_slice::<Value>(&raw), Ok(Value::Object(ref r)) if r.get("nguon").is_some_and(Value::is_array));
                if !hop_le {
                    return Err("nguon_git_nguon.json hỏng cấu trúc, không ghi đè".to_string());
                }
            }
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
                return Err(format!("Không đọc được nguon_git_nguon.json: {e}"));
            }
            Err(_) => {}
        }
    }
    let items: Vec<Value> = ds.iter().map(CauHinhNguon::thanh_json_phu).collect();
    ghi_tep_cong_khai_json(data_dir, TEP_NGUON_PHU, &json!({ "nguon": items }))
}

fn doc_danh_sach_nguon(cau_hinh: &CauHinh) -> Vec<CauHinhNguon> {
    let mut ds = Vec::new();
    if let Some(chinh) = doc_cau_hinh_chinh(cau_hinh) {
        ds.push(chinh);
    }
    ds.extend(doc_nguon_phu(&cau_hinh.data_dir));
    ds
}

fn token_va_nguon_chinh(
    cau_hinh: &CauHinh,
    bo_giai_ma: &dyn BoGiaiMaKhoa,
) -> (Option<String>, Option<&'static str>) {
    if let Some(ref tk) = cau_hinh.git_token
        && !tk.trim().is_empty()
    {
        return (Some(tk.trim().to_string()), Some("bien_moi_truong"));
    }
    let rel = format!("bi_mat/{TEN_BI_MAT}.json");
    if let Ok(Some(val)) = doc_tep_bi_mat_rel_json(cau_hinh, &rel, bo_giai_ma)
        && let Some(tk) = val
            .as_object()
            .and_then(|o| o.get("token"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
    {
        return (Some(tk.to_string()), Some("da_luu"));
    }
    (None, None)
}

fn token_va_nguon(
    cau_hinh: &CauHinh,
    bo_giai_ma: &dyn BoGiaiMaKhoa,
    nid: &str,
) -> (Option<String>, Option<&'static str>) {
    if nid == ID_NGUON_CHINH {
        return token_va_nguon_chinh(cau_hinh, bo_giai_ma);
    }
    let upper = nid.to_ascii_uppercase();
    for var in [
        format!("WEB2API_GITHUB_TOKEN_{upper}"),
        format!("WEB2API_GIT_TOKEN_{upper}"),
    ] {
        if let Ok(val) = std::env::var(&var) {
            let trimmed = val.trim();
            if !trimmed.is_empty() {
                return (Some(trimmed.to_string()), Some("bien_moi_truong"));
            }
        }
    }
    let rel = format!("bi_mat/{TEN_BI_MAT}_{nid}.json");
    if let Ok(Some(val)) = doc_tep_bi_mat_rel_json(cau_hinh, &rel, bo_giai_ma)
        && let Some(tk) = val
            .as_object()
            .and_then(|o| o.get("token"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
    {
        return (Some(tk.to_string()), Some("da_luu"));
    }
    token_va_nguon_chinh(cau_hinh, bo_giai_ma)
}

fn che_token(van_ban: &str, token: Option<&str>) -> String {
    match token {
        Some(tk) if !tk.is_empty() => van_ban.replace(tk, &che_bi_mat(tk)),
        _ => van_ban.to_string(),
    }
}

fn doc_nguon_da_cai(catalog: &BTreeMap<String, MucCatalogDayDu>, id: &str) -> Option<Map<String, Value>> {
    let km = catalog.get(id)?;
    if km.nguon != "du_lieu" {
        return None;
    }
    let raw = fs::read(km.thu_muc.join(".nguon.json")).ok()?;
    let mut map = serde_json::from_slice::<Value>(&raw)
        .ok()
        .and_then(|v| v.as_object().cloned())?;
    map.entry("nguon_id".to_string())
        .or_insert_with(|| Value::String(ID_NGUON_CHINH.to_string()));
    Some(map)
}

fn danh_sach_tu_state(
    cau_hinh: &CauHinh,
    noi_bo: &DuLieuNoiBo,
    catalog: &BTreeMap<String, MucCatalogDayDu>,
) -> Vec<Value> {
    let ds_nguon = doc_danh_sach_nguon(cau_hinh);
    let mut ra = Vec::new();
    let mut co = BTreeSet::new();
    let rong = Map::new();

    for nguon in &ds_nguon {
        let tt = tt_ref(noi_bo, &nguon.id).unwrap_or(&rong);
        for item in danh_sach_mot(nguon, tt, catalog, &noi_bo.ghi_chu) {
            if let Some(id) = item.get("id").and_then(Value::as_str)
                && !co.insert((nguon.id.clone(), id.to_string()))
            {
                continue;
            }
            ra.push(item);
        }
    }

    let ids_hien: BTreeSet<String> = ds_nguon.into_iter().map(|n| n.id).collect();
    // Tệp danh sách nguồn phụ hỏng thì đã bị cất sang `.hong`: nói đúng lý do, đừng để tưởng quản trị đã gỡ nguồn.
    let nguon_phu_hong = !cau_hinh.data_dir.join(TEP_NGUON_PHU).exists()
        && cau_hinh.data_dir.join(format!("{TEP_NGUON_PHU}.hong")).exists();
    for (id_mod, km) in catalog {
        if km.nguon != "du_lieu" {
            continue;
        }
        let Some(nj) = doc_nguon_da_cai(catalog, id_mod) else {
            continue;
        };
        let Some(nid) = nj.get("nguon_id").and_then(Value::as_str) else {
            continue;
        };
        if ids_hien.contains(nid) || co.contains(&(nid.to_string(), id_mod.clone())) {
            continue;
        }
        ra.push(json!({
            "id": id_mod,
            "ten": km.manifest.get("ten"),
            "trang_thai": "nguon_da_go",
            "nguon_trang_thai": "nguồn đã gỡ",
            "nguon_id": nid,
            "phien_ban_cu": km.manifest.get("phien_ban"),
            "phien_ban_moi": Value::Null,
            "mo_ta": km.manifest.get("mo_ta"),
            "commit": { "sha": nj.get("sha_commit") },
            "ly_do": if nguon_phu_hong {
                json!(format!("Danh sách nguồn phụ bị hỏng, bản cũ còn ở {TEP_NGUON_PHU}.hong; thêm lại nguồn để nhận bản mới."))
            } else {
                Value::Null
            },
            "ghi_chu": Value::Null,
        }));
    }

    ra
}

fn danh_sach_mot(
    nguon: &CauHinhNguon,
    tt: &Map<String, Value>,
    catalog: &BTreeMap<String, MucCatalogDayDu>,
    ghi_chu_map: &HashMap<(String, String), (String, String)>,
) -> Vec<Value> {
    let commit = tt.get("commit").and_then(Value::as_object);
    let Some(modules) = tt.get("modules").and_then(Value::as_array) else {
        return Vec::new();
    };
    let mut ra = Vec::with_capacity(modules.len());
    for m_val in modules {
        let Some(m) = m_val.as_object() else {
            continue;
        };
        let Some(id) = m.get("id").and_then(Value::as_str) else {
            continue;
        };
        let tree_sha = m.get("tree_sha").and_then(Value::as_str).unwrap_or("");
        let km = catalog.get(id);
        let nguon_cai = doc_nguon_da_cai(catalog, id);
        if nguon_cai
            .as_ref()
            .and_then(|n| n.get("nguon_id"))
            .and_then(Value::as_str)
            .is_some_and(|nid| nid != nguon.id)
        {
            continue;
        }
        let mut ly_do = m.get("loi").and_then(Value::as_str).map(str::to_string);
        let trang_thai = if ly_do.is_some() {
            "loi_manifest"
        } else if km.is_some_and(|k| k.nguon == "anh") {
            ly_do = Some("trùng id với module đi kèm ảnh".to_string());
            "loi_manifest"
        } else if km.is_none() {
            "moi"
        } else if nguon_cai
            .as_ref()
            .and_then(|n| n.get("tree_sha"))
            .and_then(Value::as_str)
            == Some(tree_sha)
        {
            "da_cai_dung"
        } else {
            "co_ban_moi"
        };
        let ghi_chu = ghi_chu_map
            .get(&(nguon.id.clone(), id.to_string()))
            .filter(|(sha, _)| sha == tree_sha)
            .map(|(_, text)| text.clone());

        ra.push(json!({
            "id": id,
            "nguon_id": nguon.id,
            "ten": m.get("ten"),
            "trang_thai": trang_thai,
            "phien_ban_cu": km.and_then(|k| k.manifest.get("phien_ban")),
            "phien_ban_moi": m.get("phien_ban"),
            "mo_ta": m.get("mo_ta"),
            "loai": m.get("loai"),
            "loai_ten": m.get("loai_ten"),
            "loai_thu_tu": m.get("loai_thu_tu"),
            "nhom": m.get("nhom"),
            "nhom_con": m.get("nhom_con"),
            "cung_cap": m.get("cung_cap"),
            "tai_nguyen": m.get("tai_nguyen"),
            "yeu_cau_goi": m.get("yeu_cau_goi"),
            "dung_luong": m.get("dung_luong"),
            "quyen": m.get("quyen"),
            "commit": {
                "sha": commit.and_then(|c| c.get("sha")),
                "tac_gia": commit.and_then(|c| c.get("tac_gia")),
                "thong_diep": commit.and_then(|c| c.get("thong_diep")),
            },
            "ly_do": ly_do,
            "ghi_chu": ghi_chu,
        }));
    }
    ra
}

fn cong_khai_nguon(
    cau_hinh: &CauHinh,
    bo_giai_ma: &dyn BoGiaiMaKhoa,
    nguon: &CauHinhNguon,
    tt: &Map<String, Value>,
) -> Value {
    let (tk, tk_nguon) = token_va_nguon(cau_hinh, bo_giai_ma, &nguon.id);
    let commit = tt.get("commit").and_then(Value::as_object);
    let so_module = tt
        .get("modules")
        .and_then(Value::as_array)
        .map_or(0_usize, Vec::len);
    json!({
        "id": nguon.id,
        "repo": nguon.repo,
        "nhanh": nguon.nhanh,
        "thu_muc": nguon.thu_muc,
        "chu_ky_giay": nguon.chu_ky_giay,
        "tu_dong": nguon.tu_dong,
        "yeu_cau_chu_ky": nguon.yeu_cau_chu_ky,
        "token": tk.as_deref().map(che_bi_mat),
        "token_nguon": tk_nguon,
        "so_module": so_module,
        "commit": {
            "sha": commit.and_then(|c| c.get("sha")),
            "tac_gia": commit.and_then(|c| c.get("tac_gia")),
            "thong_diep": commit.and_then(|c| c.get("thong_diep")),
            "thoi_gian": commit.and_then(|c| c.get("thoi_gian")),
            "da_xac_minh": commit.and_then(|c| c.get("da_xac_minh")),
        },
        "loi": tt.get("loi"),
    })
}

// ──────────────────────── HTTP GitHub an toàn (SSRF pin + 1-step redirect) ────────────────────────

async fn gui_get_ghim_ip(
    cau_hinh: &CauHinh,
    url_str: &str,
    headers: &[(String, String)],
    timeout_secs: u64,
) -> Result<reqwest::Response, LoiGit> {
    let (url, host, port, ip) = kiem_va_phan_giai_url(url_str, cau_hinh.cho_phep_loopback)
        .await
        .map_err(|e| LoiGit::moi(format!("URL GitHub bị chặn: {e}"), 502))?;
    if !cau_hinh.cho_phep_loopback {
        if url.scheme() != "https" {
            return Err(LoiGit::moi(
                "URL GitHub bắt buộc dùng giao thức https",
                502,
            ));
        }
        let la_ip_rieng = match ip {
            IpAddr::V4(v4) => v4.is_private(),
            IpAddr::V6(v6) => {
                v6.to_ipv4_mapped().is_some_and(|v4| v4.is_private())
                    || (v6.octets()[0] & 0xfe) == 0xfc
            }
        };
        if la_ip_rieng {
            return Err(LoiGit::moi(
                format!("Địa chỉ IP riêng {ip} bị chặn cho nguồn Git"),
                502,
            ));
        }
    }
    let mut builder = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(timeout_secs));
    if host.parse::<IpAddr>().is_err() {
        builder = builder.resolve(&host, SocketAddr::new(ip, port));
    }
    let client = builder
        .build()
        .map_err(|e| LoiGit::moi(format!("Không tạo được HTTP client GitHub: {e}"), 502))?;
    let mut req = client.get(url);
    for (k, v) in headers {
        req = req.header(k.as_str(), v.as_str());
    }
    req.send()
        .await
        .map_err(|e| LoiGit::moi(format!("lỗi mạng tới GitHub: {e}"), 502))
}

fn doc_han_muc(headers: &axum::http::HeaderMap, tt: &mut Map<String, Value>) {
    if let Some(con) = headers
        .get("x-ratelimit-remaining")
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.parse::<u64>().ok())
    {
        tt.insert("han_muc_con".to_string(), json!(con));
    }
    if let Some(reset) = headers
        .get("x-ratelimit-reset")
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.parse::<i64>().ok())
    {
        tt.insert(
            "reset_luc".to_string(),
            Value::String(ghi_iso_utc_secs(reset)),
        );
        tt.insert("_reset_epoch".to_string(), json!(reset));
    }
}

fn kiem_han_muc_loi(
    status: StatusCode,
    headers: &axum::http::HeaderMap,
    co_token: bool,
    tt: &Map<String, Value>,
) -> Option<LoiGit> {
    let rem_zero = headers
        .get("x-ratelimit-remaining")
        .and_then(|v| v.to_str().ok())
        == Some("0");
    if status == StatusCode::TOO_MANY_REQUESTS || (status == StatusCode::FORBIDDEN && rem_zero) {
        let mut cho_den = tt.get("_reset_epoch").and_then(Value::as_i64);
        if let Some(ra) = headers
            .get("retry-after")
            .and_then(|v| v.to_str().ok())
            .and_then(|s| s.parse::<i64>().ok())
        {
            let moc = unix_now_secs().saturating_add(ra.clamp(0, 86_400));
            cho_den = Some(cho_den.map_or(moc, |c| c.max(moc)));
        }
        let reset_luc = tt
            .get("reset_luc")
            .and_then(Value::as_str)
            .unwrap_or("sau");
        let ghi_chu = if co_token {
            ""
        } else {
            ", ẩn danh 60 yêu cầu/giờ/IP — thêm token để nâng"
        };
        return Some(LoiGit::voi_cho(
            format!(
                "hết hạn mức API GitHub ({}{ghi_chu}); thử lại lúc {reset_luc}",
                status.as_u16()
            ),
            429,
            cho_den,
        ));
    }
    None
}

async fn doc_than_gioi_han(resp: &mut reqwest::Response, max_bytes: usize) -> Result<Vec<u8>, LoiGit> {
    if let Some(cl) = resp.content_length()
        && usize::try_from(cl).is_ok_and(|n| n > max_bytes)
    {
        return Err(LoiGit::moi(
            format!("Phản hồi GitHub lớn {cl} byte, vượt trần {max_bytes}"),
            422,
        ));
    }
    let mut buf = Vec::new();
    while let Some(chunk) = resp
        .chunk()
        .await
        .map_err(|e| LoiGit::moi(format!("Lỗi đọc dữ liệu từ GitHub: {e}"), 502))?
    {
        if buf.len().saturating_add(chunk.len()) > max_bytes {
            return Err(LoiGit::moi(
                format!("Phản hồi GitHub vượt trần {max_bytes} byte"),
                422,
            ));
        }
        buf.extend_from_slice(&chunk);
    }
    Ok(buf)
}

fn tao_loi_http_github(
    status: StatusCode,
    than: &[u8],
    viec: &str,
    token: Option<&str>,
) -> LoiGit {
    let tin: String = serde_json::from_slice::<Value>(than)
        .ok()
        .and_then(|v| v.as_object()?.get("message")?.as_str().map(str::to_string))
        .unwrap_or_default()
        .chars()
        .take(200)
        .collect();
    let goi_y = match status.as_u16() {
        404 if token.is_none() => {
            " — không thấy repo/nhánh (kho riêng tư cần token có quyền đọc (Contents: Read))"
        }
        404 => {
            " — không thấy repo/nhánh (kiểm tra lại tên repo/nhánh hoặc token có quyền đọc (Contents: Read))"
        }
        401 => " — token sai hoặc hết hạn",
        403 => " — bị từ chối truy cập (kho riêng tư cần token có quyền đọc (Contents: Read))",
        301 | 302 | 307 | 308 => " — repo đã đổi tên/chuyển chỗ; sửa «repo» trong cấu hình",
        _ => "",
    };
    let msg = format!(
        "GitHub trả HTTP {} khi {viec}: {tin}{goi_y}",
        status.as_u16()
    );
    LoiGit::moi(che_token(&msg, token), 502)
}

fn cung_nguon_api(api_base: &str, dich: &reqwest::Url) -> bool {
    let Ok(base) = reqwest::Url::parse(api_base) else {
        return false;
    };
    base.scheme() == dich.scheme()
        && base.host_str() == dich.host_str()
        && base.port_or_known_default() == dich.port_or_known_default()
}

fn tao_headers_github(token: Option<&str>, etag: Option<&str>) -> Vec<(String, String)> {
    let mut hd = vec![
        (
            "Accept".to_string(),
            "application/vnd.github+json".to_string(),
        ),
        ("X-GitHub-Api-Version".to_string(), "2022-11-28".to_string()),
        ("User-Agent".to_string(), "web2api".to_string()),
    ];
    if let Some(tk) = token
        && !tk.is_empty()
    {
        hd.push(("Authorization".to_string(), format!("Bearer {tk}")));
    }
    if let Some(et) = etag
        && !et.is_empty()
    {
        hd.push(("If-None-Match".to_string(), et.to_string()));
    }
    hd
}

// ──────────────────────── Cài đặt trên đĩa ────────────────────────

fn ghi_thu_muc_tam(tam: &Path, files: &[crate::nen_tar_gz::TepTar]) -> Result<(), LoiGit> {
    fs::create_dir_all(tam)
        .map_err(|e| LoiGit::moi(format!("Không tạo được thư mục tạm: {e}"), 500))?;
    for f in files {
        let rel = Path::new(&f.duong);
        if rel.is_absolute()
            || rel.components().any(|c| matches!(c, Component::ParentDir | Component::RootDir | Component::Prefix(_)))
        {
            return Err(LoiGit::moi(format!("Đường tệp trong tar không an toàn: {}", f.duong), 422));
        }
        let dest = tam.join(rel);
        if !dest.starts_with(tam) {
            return Err(LoiGit::moi(format!("Đường tệp trong tar thoát thư mục tạm: {}", f.duong), 422));
        }
        if let Some(cha) = dest.parent() {
            fs::create_dir_all(cha)
                .map_err(|e| LoiGit::moi(format!("Không tạo được thư mục con module: {e}"), 500))?;
        }
        ghi_nguyen_tu_quyen(&dest, &f.noi_dung, 0o644)
            .map_err(|e| LoiGit::moi(format!("Không ghi được tệp {}: {e}", f.duong), 500))?;
    }
    Ok(())
}

fn hoan_doi_thu_muc_module(
    data_dir: &Path,
    id: &str,
    nguon_tam: &Path,
) -> Result<(PathBuf, Option<PathBuf>), LoiGit> {
    let dich = duong_an_toan_trong_goc(data_dir, &format!("modules/{id}"))
        .map_err(|e| LoiGit::moi(e, 400))?;
    let cha = dich
        .parent()
        .ok_or_else(|| LoiGit::moi("Thiếu thư mục cha modules", 500))?;
    fs::create_dir_all(cha)
        .map_err(|e| LoiGit::moi(format!("Không tạo được thư mục modules: {e}"), 500))?;
    let sao_luu = if dich.exists() {
        let sl = cha.join(format!(".cu-{id}-{}", &sinh_token()[..8]));
        fs::rename(&dich, &sl)
            .map_err(|e| LoiGit::moi(format!("Không sao lưu được bản cũ: {e}"), 500))?;
        Some(sl)
    } else {
        None
    };
    if let Err(e) = fs::rename(nguon_tam, &dich) {
        if let Some(ref sl) = sao_luu
            && let Err(re) = fs::rename(sl, &dich)
        {
            return Err(LoiGit::moi(
                format!("Không kích hoạt được bản mới: {e}; không khôi phục được bản cũ: {re}"),
                500,
            ));
        }
        return Err(LoiGit::moi(format!("Không kích hoạt được bản mới: {e}"), 500));
    }
    Ok((dich, sao_luu))
}

fn hoan_ve_ban_cu(dich: &Path, sao_luu: Option<&Path>) -> Result<(), String> {
    if dich.exists() {
        fs::remove_dir_all(dich).map_err(|e| format!("không xoá được bản mới: {e}"))?;
    }
    if let Some(sl) = sao_luu {
        fs::rename(sl, dich).map_err(|e| format!("không khôi phục được bản sao lưu {}: {e}", sl.display()))?;
    }
    Ok(())
}

fn tinh_can_module_thieu(catalog: &BTreeMap<String, MucCatalogDayDu>, id: &str) -> Vec<String> {
    let Some(km) = catalog.get(id) else {
        return Vec::new();
    };
    km.manifest
        .get("can_module")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(Value::as_str)
                .filter(|dep| !catalog.contains_key(*dep))
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

fn kiem_va_dung_cho_duyet(
    data_dir: &Path,
    id: &str,
    tam: PathBuf,
    mf_moi: &Value,
    nguon_json: &Map<String, Value>,
    diff: &Value,
) -> Result<(), LoiGit> {
    let cho = kho_module::thu_muc_cho_duyet(data_dir, id).map_err(|e| LoiGit::moi(e, 400))?;
    let sao_luu = if cho.exists() {
        let sl = cho.with_file_name(format!(".cho-cu-{id}-{}", &sinh_token()[..8]));
        fs::rename(&cho, &sl)
            .map_err(|e| LoiGit::moi(format!("Không sao lưu được bản chờ duyệt cũ: {e}"), 500))?;
        Some(sl)
    } else {
        None
    };
    if let Err(e) = fs::rename(&tam, &cho) {
        if let Some(sl) = sao_luu
            && let Err(re) = fs::rename(&sl, &cho)
        {
            return Err(LoiGit::moi(
                format!("Không lưu được bản chờ duyệt: {e}; không khôi phục được bản cũ: {re}"),
                500,
            ));
        }
        return Err(LoiGit::moi(format!("Không lưu được bản chờ duyệt: {e}"), 500));
    }
    let sha_commit = nguon_json.get("sha_commit").cloned().unwrap_or(Value::Null);
    let tree_sha = nguon_json.get("tree_sha").cloned().unwrap_or(Value::Null);
    let muc = json!({
        "id": id,
        "sha_commit": sha_commit,
        "tree_sha": tree_sha,
        "diff": diff,
        "bam_diff": kho_module::bam_diff(diff),
        "thu_muc": cho.display().to_string(),
        "phien_ban": mf_moi.get("phien_ban").cloned().unwrap_or(Value::Null),
        "luc": ghi_iso_utc_secs(unix_now_secs()),
    });
    if let Err(e) = kho_module::luu_cho_duyet(data_dir, id, muc) {
        if let Err(re) = hoan_ve_ban_cu(&cho, sao_luu.as_deref()) {
            return Err(LoiGit::moi(
                format!("Không lưu được yêu cầu chờ duyệt quyền: {e}; không khôi phục được bản cũ: {re}"),
                500,
            ));
        }
        return Err(LoiGit::moi(
            format!("Không lưu được yêu cầu chờ duyệt quyền: {e}"),
            500,
        ));
    }
    if let Some(sl) = sao_luu {
        let _ = fs::remove_dir_all(&sl);
    }
    Ok(())
}

// ──────────────────────── Impl TrangThaiNguonGit ────────────────────────

impl TrangThaiNguonGit {
    /// Khởi tạo trạng thái nguồn git và nạp lại trạng thái đã lưu trên đĩa.
    pub fn moi(cau_hinh: &CauHinh) -> Self {
        let trang_thai = doc_json_trang_thai_co_sua_hong(&cau_hinh.data_dir, TEP_TRANG_THAI);
        let tt_raw = doc_json_trang_thai_co_sua_hong(&cau_hinh.data_dir, TEP_TT_NGUON);
        let mut tt_nguon = HashMap::new();
        if let Some(obj) = tt_raw.get("nguon").and_then(Value::as_object) {
            for (nid, st_val) in obj {
                if let Some(st) = st_val.as_object() {
                    tt_nguon.insert(nid.clone(), st.clone());
                }
            }
        }
        Self {
            noi_bo: Mutex::new(DuLieuNoiBo {
                trang_thai,
                tt_nguon,
                cay_nguon: HashMap::new(),
                lan_dau_chinh: false,
                lan_dau_nguon: HashMap::new(),
                vua_doi: BTreeSet::new(),
                ghi_chu: HashMap::new(),
                tu_dong_hong: HashMap::new(),
                ma_xac_nhan: Vec::new(),
                lan_loi: 0,
            }),
            khoa_async: AsyncMutex::new(()),
            danh_thuc: Notify::new(),
        }
    }

    fn luu_trang_thai_chinh(&self, state: &AppState) {
        let _khoa_ghi = KHOA_GHI_TRANG_THAI.lock().unwrap_or_else(|e| e.into_inner());
        let (catalog, _) = kho_module::quet_catalog(&state.cau_hinh);
        let mut obj = {
            let nb = self.noi_bo.lock().unwrap_or_else(|e| e.into_inner());
            let mut copy = nb.trang_thai.clone();
            let ds = danh_sach_tu_state(&state.cau_hinh, &nb, &catalog);
            copy.insert("danh_sach".to_string(), Value::Array(ds));
            copy
        };
        obj.retain(|k, _| !k.starts_with('_'));
        if let Err(e) =
            ghi_tep_cong_khai_json(&state.cau_hinh.data_dir, TEP_TRANG_THAI, &Value::Object(obj))
        {
            tracing::warn!(loi = %e, "Không ghi được nguon_git_trang_thai.json");
        }
    }

    fn luu_tt_nguon(&self, data_dir: &Path) -> Result<(), String> {
        let _khoa_ghi = KHOA_GHI_TRANG_THAI.lock().unwrap_or_else(|e| e.into_inner());
        let mut nguon_obj = Map::new();
        {
            let nb = self.noi_bo.lock().unwrap_or_else(|e| e.into_inner());
            for (nid, st) in &nb.tt_nguon {
                let mut clean = st.clone();
                clean.retain(|k, _| !k.starts_with('_'));
                nguon_obj.insert(nid.clone(), Value::Object(clean));
            }
        }
        ghi_tep_cong_khai_json(data_dir, TEP_TT_NGUON, &json!({ "nguon": nguon_obj }))
    }

    /// Trả thông báo cập nhật module từ nguồn git chính (dùng bởi `/api/modules/thong-bao`).
    pub fn thong_bao(&self, state: &AppState) -> Value {
        let (catalog, _) = kho_module::quet_catalog(&state.cau_hinh);
        let (tat_ca, dong_bo) = {
            let nb = self.noi_bo.lock().unwrap_or_else(|e| e.into_inner());
            let tat_ca = danh_sach_tu_state(&state.cau_hinh, &nb, &catalog);
            let tt = &nb.trang_thai;
            let dong_bo = json!({
                "kiem_luc": tt.get("kiem_luc"),
                "loi": tt.get("loi"),
                "canh_bao": tt.get("canh_bao"),
                "han_muc_con": tt.get("han_muc_con"),
                "reset_luc": tt.get("reset_luc"),
            });
            (tat_ca, dong_bo)
        };
        let mut ds = Vec::new();
        let mut moi_nhat = Vec::new();
        let mut so_moi = 0_usize;
        for item in tat_ca {
            let tt = item.get("trang_thai").and_then(Value::as_str).unwrap_or("");
            if tt == "da_cai_dung" {
                if let Some(id) = item.get("id").and_then(Value::as_str) {
                    moi_nhat.push(Value::String(id.to_string()));
                }
            } else {
                if tt == "moi" || tt == "co_ban_moi" {
                    so_moi += 1;
                }
                ds.push(item);
            }
        }
        json!({
            "so_moi": so_moi,
            "danh_sach": ds,
            "moi_nhat": moi_nhat,
            "dong_bo": dong_bo,
        })
    }

    /// Đếm số module mới hoặc có bản mới trên nguồn git chính.
    pub fn so_thong_bao(&self, state: &AppState) -> usize {
        let (catalog, _) = kho_module::quet_catalog(&state.cau_hinh);
        let nb = self.noi_bo.lock().unwrap_or_else(|e| e.into_inner());
        danh_sach_tu_state(&state.cau_hinh, &nb, &catalog)
            .into_iter()
            .filter(|x| {
                matches!(
                    x.get("trang_thai").and_then(Value::as_str),
                    Some("moi" | "co_ban_moi")
                )
            })
            .count()
    }

    /// Danh sách tóm tắt các module đã đồng bộ từ nguồn git chính (dùng cho đồ thị phụ thuộc).
    pub fn modules_tu_git(&self) -> Vec<Value> {
        let nb = self.noi_bo.lock().unwrap_or_else(|e| e.into_inner());
        nb.trang_thai
            .get("modules")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default()
    }

    /// Đánh dấu một module vừa bị quản trị gỡ để vòng tự cài không tự cài lại đúng bản đó.
    pub fn da_go(&self, cau_hinh: &CauHinh, id: &str) -> Result<(), String> {
        {
            let mut nb = self.noi_bo.lock().unwrap_or_else(|e| e.into_inner());
            danh_dau_da_go_trong_map(&mut nb.trang_thai, id);
            for st in nb.tt_nguon.values_mut() {
                danh_dau_da_go_trong_map(st, id);
            }
        }
        let chinh = {
            let _khoa_ghi = KHOA_GHI_TRANG_THAI.lock().unwrap_or_else(|e| e.into_inner());
            let mut obj = {
                let nb = self.noi_bo.lock().unwrap_or_else(|e| e.into_inner());
                nb.trang_thai.clone()
            };
            obj.retain(|k, _| !k.starts_with('_'));
            ghi_tep_cong_khai_json(&cau_hinh.data_dir, TEP_TRANG_THAI, &Value::Object(obj))
        };
        let phu = self.luu_tt_nguon(&cau_hinh.data_dir);
        if chinh.is_err() || phu.is_err() {
            tracing::warn!("Không lưu được đầy đủ dấu đã gỡ module từ nguồn git");
        }
        chinh.and(phu)
    }

    /// Trạng thái công khai của nguồn git chính cho `GET/PUT /api/nguon-git`.
    fn cong_khai_chinh(&self, state: &AppState) -> Value {
        let cfg = doc_cau_hinh_chinh(&state.cau_hinh);
        let (tk, tk_nguon) =
            token_va_nguon_chinh(&state.cau_hinh, state.bo_giai_ma.as_ref());
        let nb = self.noi_bo.lock().unwrap_or_else(|e| e.into_inner());
        let tt = &nb.trang_thai;
        let mut canh_bao = tt
            .get("canh_bao")
            .and_then(Value::as_str)
            .map(str::to_string);
        if tk.is_none()
            && let Some(ref c) = cfg
            && c.chu_ky_giay < 600
        {
            let cb = "chu kỳ dưới 10 phút khi chưa có token dễ hết hạn mức (60 yêu cầu/giờ)";
            canh_bao = Some(match canh_bao {
                Some(cu) if !cu.is_empty() => format!("{cu}; {cb}"),
                _ => cb.to_string(),
            });
        }
        let cau_hinh_res = cfg.map(|c| {
            let mut m = Map::new();
            m.insert("repo".to_string(), Value::String(c.repo));
            m.insert("nhanh".to_string(), Value::String(c.nhanh));
            m.insert("thu_muc".to_string(), Value::String(c.thu_muc));
            m.insert("chu_ky_giay".to_string(), json!(c.chu_ky_giay));
            m.insert("tu_dong".to_string(), Value::Bool(c.tu_dong));
            m.insert("yeu_cau_chu_ky".to_string(), Value::Bool(c.yeu_cau_chu_ky));
            m.insert(
                "token".to_string(),
                tk.as_deref()
                    .map_or(Value::Null, |s| Value::String(che_bi_mat(s))),
            );
            if c.la_env || tk_nguon == Some("bien_moi_truong") {
                m.insert(
                    "nguon".to_string(),
                    Value::String("bien_moi_truong".to_string()),
                );
            }
            if let Some(tn) = tk_nguon {
                m.insert("token_nguon".to_string(), Value::String(tn.to_string()));
                m.insert("nguon_token".to_string(), Value::String(tn.to_string()));
            }
            Value::Object(m)
        });
        let so_module = tt
            .get("modules")
            .and_then(Value::as_array)
            .map_or(0_usize, Vec::len);
        json!({
            "cau_hinh": cau_hinh_res,
            "trang_thai": {
                "kiem_luc": tt.get("kiem_luc"),
                "loi": tt.get("loi"),
                "canh_bao": canh_bao,
                "han_muc_con": tt.get("han_muc_con"),
                "reset_luc": tt.get("reset_luc"),
                "thu_lai_luc": tt.get("thu_lai_luc"),
                "commit": tt.get("commit"),
                "so_module": so_module,
            }
        })
    }

    fn sinh_ma_xac_nhan(&self, cau_hinh: &CauHinh, id: &str, sha_commit: &str) -> String {
        let now = unix_now_secs();
        let mut nb = self.noi_bo.lock().unwrap_or_else(|e| e.into_inner());
        nb.ma_xac_nhan.retain(|m| m.het_han > now);
        while nb.ma_xac_nhan.len() >= TRAN_MA_XAC_NHAN {
            nb.ma_xac_nhan.remove(0);
        }
        let ma = sinh_token();
        let bam_ma = sha256_hex(ma.as_bytes());
        let het_han = now.saturating_add(i64::try_from(cau_hinh.git_xac_nhan_cai_giay).unwrap_or(300));
        nb.ma_xac_nhan.push(MaXacNhanCai {
            id: id.to_string(),
            sha_commit: sha_commit.to_string(),
            bam_ma,
            het_han,
        });
        ma
    }

    fn kiem_tra_ma_xac_nhan(&self, id: &str, sha_commit: &str, ma_gui: Option<&str>) -> Result<(), LoiGit> {
        let Some(ma) = ma_gui.filter(|s| !s.is_empty()) else {
            return Err(LoiGit::moi("thiếu mã xác nhận", 409));
        };
        let bam_gui = sha256_hex(ma.as_bytes());
        let now = unix_now_secs();
        let mut nb = self.noi_bo.lock().unwrap_or_else(|e| e.into_inner());
        let idx_opt = nb
            .ma_xac_nhan
            .iter()
            .position(|m| so_bang_thoi_gian_hang(m.bam_ma.as_bytes(), bam_gui.as_bytes()));
        let Some(idx) = idx_opt else {
            return Err(LoiGit::moi("mã xác nhận không hợp lệ hoặc đã hết hạn", 409));
        };
        let muc = nb.ma_xac_nhan.remove(idx);
        if now > muc.het_han {
            return Err(LoiGit::moi("mã xác nhận đã hết hạn", 409));
        }
        if muc.id != id || muc.sha_commit != sha_commit {
            return Err(LoiGit::moi(
                "mã xác nhận không khớp commit hoặc module cần cài",
                409,
            ));
        }
        Ok(())
    }

    async fn goi_github(
        &self,
        state: &AppState,
        duong: &str,
        etag: Option<&str>,
        nid: &str,
    ) -> Result<(StatusCode, axum::http::HeaderMap, Vec<u8>), LoiGit> {
        let (tk, _) = token_va_nguon(&state.cau_hinh, state.bo_giai_ma.as_ref(), nid);
        let url_str = format!("{}{duong}", state.cau_hinh.git_api_url);
        let headers = tao_headers_github(tk.as_deref(), etag);
        let mut resp = gui_get_ghim_ip(&state.cau_hinh, &url_str, &headers, 30).await?;
        let status = resp.status();
        let resp_headers = resp.headers().clone();
        let loi_hm = {
            let mut nb = self.noi_bo.lock().unwrap_or_else(|e| e.into_inner());
            let tt = tt_mut(&mut nb, nid);
            doc_han_muc(&resp_headers, tt);
            kiem_han_muc_loi(status, &resp_headers, tk.is_some(), tt)
        };
        if let Some(e) = loi_hm {
            return Err(e);
        }
        let body = doc_than_gioi_han(&mut resp, TRAN_BLOB * 4).await?;
        Ok((status, resp_headers, body))
    }

    async fn doc_cay(&self, state: &AppState, repo: &str, cay_sha: &str, nid: &str) -> Result<CayNguon, LoiGit> {
        if !sha_hop_le(cay_sha) {
            return Err(LoiGit::moi(format!("sha cây không hợp lệ: {cay_sha:?}"), 502));
        }
        let (tk, _) = token_va_nguon(&state.cau_hinh, state.bo_giai_ma.as_ref(), nid);
        let (status, _, body) = self
            .goi_github(state, &format!("/repos/{repo}/git/trees/{cay_sha}?recursive=1"), None, nid)
            .await?;
        if status != StatusCode::OK {
            return Err(tao_loi_http_github(status, &body, "đọc cây thư mục", tk.as_deref()));
        }
        let val: Value = serde_json::from_slice(&body)
            .map_err(|_| LoiGit::moi("Phản hồi cây thư mục GitHub không phải JSON hợp lệ", 502))?;
        if val.get("truncated").and_then(Value::as_bool).unwrap_or(false) {
            return Err(LoiGit::moi(
                "cây thư mục quá lớn, GitHub cắt bớt (truncated) — không đọc được đầy đủ",
                502,
            ));
        }
        let mut muc = Vec::new();
        let mut blob = HashMap::new();
        if let Some(arr) = val.get("tree").and_then(Value::as_array) {
            for e in arr {
                let Some(o) = e.as_object() else {
                    continue;
                };
                let path = o.get("path").and_then(Value::as_str).unwrap_or("").to_string();
                let loai = o.get("type").and_then(Value::as_str).unwrap_or("").to_string();
                let mode = o.get("mode").and_then(Value::as_str).unwrap_or("").to_string();
                if loai == "blob" {
                    let sha = o.get("sha").and_then(Value::as_str).unwrap_or("").to_string();
                    blob.insert(path.clone(), sha);
                }
                muc.push(MucCay { path, loai, mode });
            }
        }
        Ok(CayNguon { muc, blob })
    }

    async fn doc_blob(&self, state: &AppState, repo: &str, sha: &str, nid: &str) -> Result<Vec<u8>, LoiGit> {
        if !sha_hop_le(sha) {
            return Err(LoiGit::moi(format!("sha tệp không hợp lệ: {sha:?}"), 502));
        }
        let (tk, _) = token_va_nguon(&state.cau_hinh, state.bo_giai_ma.as_ref(), nid);
        let (status, _, body) = self
            .goi_github(state, &format!("/repos/{repo}/git/blobs/{sha}"), None, nid)
            .await?;
        if status != StatusCode::OK {
            return Err(tao_loi_http_github(
                status,
                &body,
                &format!("tải tệp {}", &sha[..12]),
                tk.as_deref(),
            ));
        }
        let val: Value = serde_json::from_slice(&body)
            .map_err(|_| LoiGit::moi("Phản hồi blob GitHub không phải JSON hợp lệ", 502))?;
        if val.get("encoding").and_then(Value::as_str) != Some("base64") {
            return Err(LoiGit::moi(format!("tệp {} không ở dạng base64", &sha[..12]), 502));
        }
        let content_raw = val
            .get("content")
            .and_then(Value::as_str)
            .ok_or_else(|| LoiGit::moi(format!("tệp {} thiếu nội dung base64", &sha[..12]), 502))?;
        let cleaned: String = content_raw.chars().filter(|c| !c.is_ascii_whitespace()).collect();
        let data = B64_STD
            .decode(cleaned.as_bytes())
            .map_err(|_| LoiGit::moi(format!("tệp {} lỗi giải mã base64", &sha[..12]), 502))?;
        if data.len() > TRAN_BLOB {
            return Err(LoiGit::moi(
                format!("tệp {} lớn {} byte, vượt trần {TRAN_BLOB}", &sha[..12], data.len()),
                422,
            ));
        }
        if bam_blob_git(&data) != sha {
            return Err(LoiGit::moi(
                format!(
                    "tệp {} SAI BĂM — nội dung nhận được không khớp sha trong cây git; từ chối cả module",
                    &sha[..12]
                ),
                422,
            ));
        }
        Ok(data)
    }

    async fn tai_tarball(&self, state: &AppState, repo: &str, sha: &str, nid: &str) -> Result<Vec<u8>, LoiGit> {
        if !sha_hop_le(sha) {
            return Err(LoiGit::moi(format!("sha commit không hợp lệ: {sha:?}"), 400));
        }
        let (tk, _) = token_va_nguon(&state.cau_hinh, state.bo_giai_ma.as_ref(), nid);
        let url_goc = format!("{}/repos/{repo}/tarball/{sha}", state.cau_hinh.git_api_url);
        let hd_goc = tao_headers_github(tk.as_deref(), None);
        let mut resp = gui_get_ghim_ip(&state.cau_hinh, &url_goc, &hd_goc, 60).await?;
        let status = resp.status();
        let resp_headers = resp.headers().clone();
        let loi_hm = {
            let mut nb = self.noi_bo.lock().unwrap_or_else(|e| e.into_inner());
            let tt = tt_mut(&mut nb, nid);
            doc_han_muc(&resp_headers, tt);
            kiem_han_muc_loi(status, &resp_headers, tk.is_some(), tt)
        };
        if let Some(e) = loi_hm {
            return Err(e);
        }

        if matches!(status.as_u16(), 301 | 302 | 307 | 308) {
            let loc = resp_headers
                .get(header::LOCATION)
                .and_then(|v| v.to_str().ok())
                .ok_or_else(|| {
                    LoiGit::moi(
                        format!(
                            "GitHub trả HTTP {} khi tải tarball nhưng thiếu Location",
                            status.as_u16()
                        ),
                        502,
                    )
                })?;
            let url_base = reqwest::Url::parse(&url_goc)
                .map_err(|_| LoiGit::moi("URL tarball gốc không hợp lệ", 502))?;
            let url_tiep = url_base
                .join(loc)
                .map_err(|_| LoiGit::moi("Header Location chuyển hướng tarball không hợp lệ", 502))?;
            let mut hd_tiep = vec![("User-Agent".to_string(), "web2api".to_string())];
            if let Some(ref token) = tk
                && cung_nguon_api(&state.cau_hinh.git_api_url, &url_tiep)
            {
                hd_tiep.push(("Authorization".to_string(), format!("Bearer {token}")));
            }
            resp = gui_get_ghim_ip(&state.cau_hinh, url_tiep.as_str(), &hd_tiep, 60).await?;
            let tiep_status = resp.status();
            let tiep_headers = resp.headers().clone();
            if matches!(
                tiep_status,
                StatusCode::TOO_MANY_REQUESTS | StatusCode::FORBIDDEN
            ) {
                let loi_hm = {
                    let mut nb = self.noi_bo.lock().unwrap_or_else(|e| e.into_inner());
                    let tt = tt_mut(&mut nb, nid);
                    doc_han_muc(&tiep_headers, tt);
                    kiem_han_muc_loi(tiep_status, &tiep_headers, tk.is_some(), tt)
                };
                if let Some(e) = loi_hm {
                    return Err(e);
                }
            }
        }

        let final_status = resp.status();
        let data = doc_than_gioi_han(&mut resp, TRAN_TONG).await?;
        if final_status != StatusCode::OK {
            return Err(tao_loi_http_github(
                final_status,
                &data,
                &format!("tải tarball commit {}", &sha[..12]),
                tk.as_deref(),
            ));
        }
        Ok(data)
    }

    async fn doc_modules_tu_cay(
        &self,
        state: &AppState,
        nguon: &CauHinhNguon,
        cay_raw: &[Value],
        cu: &[Value],
    ) -> Result<Vec<Value>, LoiGit> {
        let tien = format!("{}/", nguon.thu_muc);
        let mut thu_muc_con: BTreeMap<String, String> = BTreeMap::new();
        let mut manifests: BTreeMap<String, String> = BTreeMap::new();
        let mut dung_luong: BTreeMap<String, u64> = BTreeMap::new();

        for e in cay_raw {
            let Some(o) = e.as_object() else {
                continue;
            };
            let loai = o.get("type").and_then(Value::as_str).unwrap_or("");
            let path = o.get("path").and_then(Value::as_str).unwrap_or("");
            let sha = o.get("sha").and_then(Value::as_str).unwrap_or("");
            let Some(rest) = path.strip_prefix(&tien) else {
                continue;
            };
            if loai == "tree" && !rest.contains('/') {
                thu_muc_con.insert(rest.to_string(), sha.to_string());
            } else if loai == "blob" {
                if let Some(ten_tm) = rest.strip_suffix("/manifest.json")
                    && !ten_tm.contains('/')
                {
                    manifests.insert(ten_tm.to_string(), sha.to_string());
                }
                if let Some((ten_tm, _)) = rest.split_once('/') {
                    let sz = o.get("size").and_then(Value::as_u64).unwrap_or(0);
                    let entry = dung_luong.entry(ten_tm.to_string()).or_insert(0);
                    *entry = entry.saturating_add(sz);
                }
            }
        }

        let cu_theo_id: HashMap<String, &Map<String, Value>> = cu
            .iter()
            .filter_map(Value::as_object)
            .filter_map(|m| Some((m.get("id")?.as_str()?.to_string(), m)))
            .collect();

        let mut ra = Vec::new();
        for (ten, sha_tm) in thu_muc_con {
            let Some(sha_mf) = manifests.get(&ten) else {
                continue;
            };
            let dl = dung_luong.get(&ten).copied().unwrap_or(0);
            if let Some(truoc) = cu_theo_id.get(&ten)
                && truoc.get("tree_sha").and_then(Value::as_str) == Some(sha_tm.as_str())
                && (truoc.get("loi").is_some_and(|v| !v.is_null())
                    || (truoc.contains_key("loai")
                        && truoc.contains_key("quyen")
                        && truoc.contains_key("nhom_con")
                        && truoc.contains_key("can_module")))
            {
                let mut m_cu = (*truoc).clone();
                m_cu.insert("dung_luong".to_string(), json!(dl));
                ra.push(Value::Object(m_cu));
                continue;
            }

            let blob_bytes = self.doc_blob(state, &nguon.repo, sha_mf, &nguon.id).await?;
            let mut muc = Map::new();
            muc.insert("id".to_string(), Value::String(ten.clone()));
            muc.insert("tree_sha".to_string(), Value::String(sha_tm));
            muc.insert("dung_luong".to_string(), json!(dl));

            match serde_json::from_slice::<Value>(&blob_bytes) {
                Ok(raw_mf) => match kho_module::kiem_manifest(&raw_mf) {
                    Ok(mf) => {
                        if mf.get("id").and_then(Value::as_str) != Some(ten.as_str()) {
                            let mid = mf.get("id").and_then(Value::as_str).unwrap_or("");
                            muc.insert(
                                "loi".to_string(),
                                Value::String(format!(
                                    "id trong manifest ({mid:?}) khác tên thư mục ({ten:?})"
                                )),
                            );
                        } else {
                            let diff = kho_module::diff_quyen(None, Some(&mf));
                            let quyen = diff.get("them").cloned().unwrap_or_else(|| json!([]));
                            muc.insert("loi".to_string(), Value::Null);
                            for k in [
                                "ten",
                                "mo_ta",
                                "phien_ban",
                                "loai",
                                "loai_ten",
                                "loai_thu_tu",
                                "nhom",
                                "nhom_con",
                                "tai_nguyen",
                            ] {
                                muc.insert(
                                    k.to_string(),
                                    mf.get(k).cloned().unwrap_or(Value::Null),
                                );
                            }
                            muc.insert(
                                "yeu_cau_goi".to_string(),
                                mf.get("yeu_cau_goi").cloned().unwrap_or_else(|| json!([])),
                            );
                            muc.insert(
                                "can_module".to_string(),
                                mf.get("can_module").cloned().unwrap_or_else(|| json!([])),
                            );
                            muc.insert(
                                "mang_ra".to_string(),
                                mf.get("tai_nguyen")
                                    .and_then(|t| t.get("mang_ra"))
                                    .cloned()
                                    .unwrap_or_else(|| json!([])),
                            );
                            muc.insert(
                                "cung_cap".to_string(),
                                mf.get("cung_cap").cloned().unwrap_or_else(|| json!([])),
                            );
                            muc.insert("quyen".to_string(), quyen);
                        }
                    }
                    Err(ly_do) => {
                        muc.insert("loi".to_string(), Value::String(ly_do));
                    }
                },
                Err(e) => {
                    muc.insert(
                        "loi".to_string(),
                        Value::String(format!("manifest.json không phải JSON: {e}")),
                    );
                }
            }
            ra.push(Value::Object(muc));
        }
        Ok(ra)
    }

    async fn dong_bo_mot(&self, state: &AppState, nguon: &CauHinhNguon) -> Result<(), LoiGit> {
        let dinh_danh = json!([nguon.repo, nguon.nhanh, nguon.thu_muc]);
        let (etag_cu, lan_dau, cu_modules) = {
            let mut nb = self.noi_bo.lock().unwrap_or_else(|e| e.into_inner());
            let tt = tt_mut(&mut nb, &nguon.id);
            if tt.get("dinh_danh") != Some(&dinh_danh) {
                tt.clear();
                tt.insert("dinh_danh".to_string(), dinh_danh);
            }
            let lan_dau = tt.get("commit").is_none_or(Value::is_null);
            let etag = tt.get("etag").and_then(Value::as_str).map(str::to_string);
            let cu_mods = tt
                .get("modules")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            (etag, lan_dau, cu_mods)
        };

        let (tk, _) = token_va_nguon(&state.cau_hinh, state.bo_giai_ma.as_ref(), &nguon.id);
        let duong = format!("/repos/{}/commits/{}", nguon.repo, nguon.nhanh);
        let (status, resp_headers, body) = self
            .goi_github(state, &duong, etag_cu.as_deref(), &nguon.id)
            .await?;
        let now_iso = ghi_iso_utc_secs(unix_now_secs());

        if status == StatusCode::NOT_MODIFIED {
            let mut nb = self.noi_bo.lock().unwrap_or_else(|e| e.into_inner());
            let tt = tt_mut(&mut nb, &nguon.id);
            tt.insert("kiem_luc".to_string(), Value::String(now_iso));
            tt.insert("loi".to_string(), Value::Null);
            return Ok(());
        }
        if status == StatusCode::CONFLICT {
            let mut nb = self.noi_bo.lock().unwrap_or_else(|e| e.into_inner());
            let tt = tt_mut(&mut nb, &nguon.id);
            tt.insert("kiem_luc".to_string(), Value::String(now_iso));
            tt.insert("etag".to_string(), Value::Null);
            tt.insert("commit".to_string(), Value::Null);
            tt.insert("modules".to_string(), json!([]));
            tt.insert("loi".to_string(), Value::Null);
            return Ok(());
        }
        if status != StatusCode::OK {
            return Err(tao_loi_http_github(
                status,
                &body,
                "đọc commit mới nhất",
                tk.as_deref(),
            ));
        }

        let j: Value = serde_json::from_slice(&body)
            .map_err(|_| LoiGit::moi("Phản hồi commit GitHub không phải JSON hợp lệ", 502))?;
        let c = j.get("commit").and_then(Value::as_object);
        let sha_commit = j
            .get("sha")
            .and_then(Value::as_str)
            .ok_or_else(|| LoiGit::moi("Phản hồi commit GitHub thiếu trường sha", 502))?;
        if !sha_hop_le(sha_commit) {
            return Err(LoiGit::moi(
                format!("sha commit GitHub không hợp lệ: {sha_commit:?}"),
                502,
            ));
        }
        let tac_gia = c
            .and_then(|o| o.get("author"))
            .and_then(Value::as_object)
            .and_then(|a| a.get("name"))
            .cloned()
            .unwrap_or(Value::Null);
        let thong_diep: String = c
            .and_then(|o| o.get("message"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .chars()
            .take(300)
            .collect();
        let da_xac_minh = c
            .and_then(|o| o.get("verification"))
            .and_then(Value::as_object)
            .and_then(|v| v.get("verified"))
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let cay_sha = c
            .and_then(|o| o.get("tree"))
            .and_then(Value::as_object)
            .and_then(|t| t.get("sha"))
            .and_then(Value::as_str)
            .ok_or_else(|| LoiGit::moi("Phản hồi commit GitHub thiếu tree.sha", 502))?;
        if !sha_hop_le(cay_sha) {
            return Err(LoiGit::moi(
                format!("sha cây thư mục GitHub không hợp lệ: {cay_sha:?}"),
                502,
            ));
        }

        let (cay_status, _, cay_body) = self
            .goi_github(
                state,
                &format!("/repos/{}/git/trees/{cay_sha}?recursive=1", nguon.repo),
                None,
                &nguon.id,
            )
            .await?;
        if cay_status != StatusCode::OK {
            return Err(tao_loi_http_github(
                cay_status,
                &cay_body,
                "đọc cây thư mục",
                tk.as_deref(),
            ));
        }
        let cay_json: Value = serde_json::from_slice(&cay_body)
            .map_err(|_| LoiGit::moi("Phản hồi cây thư mục GitHub không phải JSON hợp lệ", 502))?;
        if cay_json
            .get("truncated")
            .and_then(Value::as_bool)
            .unwrap_or(false)
        {
            return Err(LoiGit::moi(
                "cây thư mục quá lớn, GitHub cắt bớt (truncated) — không đọc được đầy đủ",
                502,
            ));
        }
        let cay_raw = cay_json
            .get("tree")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();

        let modules = self
            .doc_modules_tu_cay(state, nguon, &cay_raw, &cu_modules)
            .await?;

        let mut cay_struct = CayNguon::default();
        for e in &cay_raw {
            let Some(o) = e.as_object() else {
                continue;
            };
            let path = o.get("path").and_then(Value::as_str).unwrap_or("").to_string();
            let loai = o.get("type").and_then(Value::as_str).unwrap_or("").to_string();
            let mode = o.get("mode").and_then(Value::as_str).unwrap_or("").to_string();
            if loai == "blob" {
                let sha = o.get("sha").and_then(Value::as_str).unwrap_or("").to_string();
                cay_struct.blob.insert(path.clone(), sha);
            }
            cay_struct.muc.push(MucCay { path, loai, mode });
        }

        let etag_moi = resp_headers
            .get(header::ETAG)
            .and_then(|v| v.to_str().ok())
            .map(str::to_string);
        let commit_obj = json!({
            "sha": sha_commit,
            "tac_gia": tac_gia,
            "thong_diep": thong_diep,
            "da_xac_minh": da_xac_minh,
            "cay": cay_sha,
        });

        {
            let mut nb = self.noi_bo.lock().unwrap_or_else(|e| e.into_inner());
            nb.cay_nguon.insert(nguon.id.clone(), cay_struct);
            let tt = tt_mut(&mut nb, &nguon.id);
            tt.insert("kiem_luc".to_string(), Value::String(now_iso));
            tt.insert(
                "etag".to_string(),
                etag_moi.map(Value::String).unwrap_or(Value::Null),
            );
            tt.insert("commit".to_string(), commit_obj);
            tt.insert("modules".to_string(), Value::Array(modules));
            tt.insert("loi".to_string(), Value::Null);
            if nguon.id == ID_NGUON_CHINH {
                nb.lan_dau_chinh = lan_dau;
            } else {
                nb.lan_dau_nguon.insert(nguon.id.clone(), lan_dau);
            }
        }
        Ok(())
    }

    async fn tu_dong_mot(
        &self,
        state: &AppState,
        nguon: &CauHinhNguon,
        lan_dau: bool,
    ) -> Result<(), LoiGit> {
        let cho_moi = nguon.tu_dong;
        let cho_cap_nhat = nguon.tu_dong || lan_dau;
        let thu_lai = {
            let mut nb = self.noi_bo.lock().unwrap_or_else(|e| e.into_inner());
            tt_mut(&mut nb, &nguon.id)
                .remove("_thu_lai_lan_dau")
                .and_then(|v| v.as_object().cloned())
                .unwrap_or_default()
        };
        if !cho_cap_nhat && thu_lai.is_empty() {
            return Ok(());
        }
        let (catalog, _) = kho_module::quet_catalog(&state.cau_hinh);
        let ung_vien: Vec<(String, String, String)> = {
            let mut nb = self.noi_bo.lock().unwrap_or_else(|e| e.into_inner());
            let (commit_verified, ds_items, da_go_map) = {
                let tt = tt_ref(&nb, &nguon.id);
                let verified = tt
                    .and_then(|t| t.get("commit"))
                    .and_then(Value::as_object)
                    .and_then(|c| c.get("da_xac_minh"))
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                let ds = tt
                    .map(|t| danh_sach_mot(nguon, t, &catalog, &nb.ghi_chu))
                    .unwrap_or_default();
                let dg: HashMap<String, String> = tt
                    .and_then(|t| t.get("da_go"))
                    .and_then(Value::as_object)
                    .map(|o| {
                        o.iter()
                            .filter_map(|(k, v)| Some((k.clone(), v.as_str()?.to_string())))
                            .collect()
                    })
                    .unwrap_or_default();
                (verified, ds, dg)
            };
            let snap_sha: HashMap<String, String> = tt_ref(&nb, &nguon.id)
                .and_then(|t| t.get("modules"))
                .and_then(Value::as_array)
                .map(|arr| {
                    arr.iter()
                        .filter_map(Value::as_object)
                        .filter_map(|m| {
                            Some((
                                m.get("id")?.as_str()?.to_string(),
                                m.get("tree_sha")?.as_str()?.to_string(),
                            ))
                        })
                        .collect()
                })
                .unwrap_or_default();

            let mut out = Vec::new();
            for item in ds_items {
                let tt_item = item.get("trang_thai").and_then(Value::as_str).unwrap_or("");
                let Some(id) = item.get("id").and_then(Value::as_str) else {
                    continue;
                };
                let Some(tree_sha) = snap_sha.get(id) else {
                    continue;
                };
                let dung_ban = thu_lai.get(id).and_then(Value::as_str) == Some(tree_sha.as_str());
                let hop_le = (cho_moi && tt_item == "moi")
                    || ((cho_cap_nhat || dung_ban) && tt_item == "co_ban_moi");
                if !hop_le {
                    continue;
                }
                let khoa = (nguon.id.clone(), id.to_string());
                if nb.tu_dong_hong.get(&khoa) == Some(tree_sha) {
                    continue;
                }
                let viec = if catalog.contains_key(id) {
                    "cập nhật"
                } else {
                    "cài"
                };
                if da_go_map.get(id) == Some(tree_sha) {
                    nb.ghi_chu.insert(
                        khoa,
                        (
                            tree_sha.clone(),
                            format!(
                                "quản trị đã gỡ bản này — không tự {viec} lại; bản mới trên git hoặc {viec} tay thì {viec}"
                            ),
                        ),
                    );
                    continue;
                }
                if nguon.yeu_cau_chu_ky && !commit_verified {
                    nb.ghi_chu.insert(
                        khoa,
                        (
                            tree_sha.clone(),
                            format!(
                                "commit chưa được GitHub xác minh chữ ký (yeu_cau_chu_ky bật) — không tự {viec}, cần quản trị {viec} tay"
                            ),
                        ),
                    );
                    continue;
                }
                out.push((id.to_string(), tree_sha.clone(), viec.to_string()));
            }
            out
        };

        let mut loi_tam = None;
        let mut con_lai = Map::new();
        let mut ung_vien = ung_vien.into_iter();
        while let Some((id, tree_sha, viec)) = ung_vien.next() {
            let khoa = (nguon.id.clone(), id.clone());
            match self.cai_tu_nguon_noi_bo(state, nguon, &id, true, false, None).await {
                Ok(KetQuaCaiGit::ThanhCong(_)) => {}
                Ok(KetQuaCaiGit::CanDuyetQuyen(val)) => {
                    let so_them = val
                        .get("diff")
                        .and_then(|d| d.get("them"))
                        .and_then(Value::as_array)
                        .map_or(0_usize, Vec::len);
                    let sha = val.get("sha_commit").and_then(Value::as_str).unwrap_or("");
                    let ghi_chu = if so_them > 0 {
                        format!(
                            "bản mới XIN THÊM QUYỀN ({so_them} mục) — không tự {viec}, chờ quản trị duyệt (POST /api/nguon-git/cai/{id})"
                        )
                    } else {
                        format!(
                            "bản mới ĐỔI MÃ module đã cài (không xin thêm quyền) — không tự {viec}, chờ quản trị duyệt: bấm «Cập nhật» hoặc POST /api/nguon-git/cai/{id} với {{\"chap_nhan_quyen_them\": [], \"sha_commit\": \"{sha}\", \"xac_nhan_lan_2\": true}}"
                        )
                    };
                    let mut nb = self.noi_bo.lock().unwrap_or_else(|e| e.into_inner());
                    nb.tu_dong_hong.insert(khoa.clone(), tree_sha.clone());
                    nb.ghi_chu.insert(khoa, (tree_sha, ghi_chu));
                }
                Ok(KetQuaCaiGit::CanXacNhanCaiMoi(_)) => {}
                Err(e) => {
                    let (tk, _) =
                        token_va_nguon(&state.cau_hinh, state.bo_giai_ma.as_ref(), &nguon.id);
                    let msg = che_token(&e.thong_diep, tk.as_deref());
                    let tam_loi = e.ma >= 500 || e.ma == 429 || e.cho_den.is_some();
                    let mut nb = self.noi_bo.lock().unwrap_or_else(|e| e.into_inner());
                    nb.ghi_chu
                        .insert(khoa.clone(), (tree_sha.clone(), format!("tự {viec} hỏng: {msg}")));
                    if tam_loi {
                        if !nguon.tu_dong {
                            con_lai.insert(id, Value::String(tree_sha));
                        }
                        if e.ma == 429 {
                            if !nguon.tu_dong {
                                for (id, sha, _) in ung_vien {
                                    con_lai.insert(id, Value::String(sha));
                                }
                            }
                            loi_tam = Some(e);
                            break;
                        }
                        loi_tam.get_or_insert(e);
                        continue;
                    }
                    nb.tu_dong_hong.insert(khoa, tree_sha);
                }
            }
        }
        if !con_lai.is_empty() {
            let mut nb = self.noi_bo.lock().unwrap_or_else(|e| e.into_inner());
            tt_mut(&mut nb, &nguon.id)
                .insert("_thu_lai_lan_dau".to_string(), Value::Object(con_lai));
        }
        loi_tam.map_or(Ok(()), Err)
    }

    fn cho_den(&self, nid: &str) -> Option<i64> {
        let nb = self.noi_bo.lock().unwrap_or_else(|e| e.into_inner());
        tt_ref(&nb, nid)?
            .get("_cho_den")?
            .as_i64()
            .filter(|den| *den > unix_now_secs())
    }

    fn ghi_loi_dong_bo(&self, state: &AppState, nid: &str, e: &LoiGit) {
        let (tk, _) = token_va_nguon(&state.cau_hinh, state.bo_giai_ma.as_ref(), nid);
        let msg = che_token(&e.thong_diep, tk.as_deref());
        let mut nb = self.noi_bo.lock().unwrap_or_else(|e| e.into_inner());
        let tt = tt_mut(&mut nb, nid);
        tt.insert("loi".to_string(), Value::String(msg));
        if let Some(den) = e.cho_den {
            tt.insert("_cho_den".to_string(), json!(den));
        }
    }

    /// Đồng bộ tất cả nguồn đã cấu hình (an toàn gọi lặp lại hoặc từ vòng nền).
    pub async fn dong_bo_tat_ca(&self, state: &AppState) {
        let _guard = self.khoa_async.lock().await;
        let ds = doc_danh_sach_nguon(&state.cau_hinh);
        if ds.is_empty() {
            return;
        }
        let mut that_bai = BTreeSet::new();
        for nguon in &ds {
            if self.cho_den(&nguon.id).is_some() {
                that_bai.insert(nguon.id.clone());
                continue;
            }
            if let Err(e) = self.dong_bo_mot(state, nguon).await {
                self.ghi_loi_dong_bo(state, &nguon.id, &e);
                that_bai.insert(nguon.id.clone());
            }
        }
        for nguon in &ds {
            if that_bai.contains(&nguon.id) {
                continue;
            }
            let lan_dau = {
                let mut nb = self.noi_bo.lock().unwrap_or_else(|e| e.into_inner());
                if nguon.id == ID_NGUON_CHINH {
                    std::mem::replace(&mut nb.lan_dau_chinh, false)
                } else {
                    nb.lan_dau_nguon.remove(&nguon.id).unwrap_or(false)
                }
            };
            if let Err(e) = self.tu_dong_mot(state, nguon, lan_dau).await {
                self.ghi_loi_dong_bo(state, &nguon.id, &e);
            } else {
                let mut nb = self.noi_bo.lock().unwrap_or_else(|e| e.into_inner());
                let tt = tt_mut(&mut nb, &nguon.id);
                tt.remove("_cho_den");
                tt.insert("thu_lai_luc".to_string(), Value::Null);
            }
        }
        self.luu_trang_thai_chinh(state);
        if let Err(e) = self.luu_tt_nguon(&state.cau_hinh.data_dir) {
            tracing::warn!(loi = %e, "Không ghi được nguon_git_trang_thai_nguon.json");
        }
    }

    async fn cai_duyet_noi_bo(
        &self,
        state: &AppState,
        id: &str,
        chap_nhan: &[Value],
        sha_commit: &str,
        nguoi_duyet: &str,
    ) -> Result<KetQuaCaiGit, LoiGit> {
        let pending = kho_module::doc_cho_duyet(&state.cau_hinh.data_dir, id)
            .map_err(|e| LoiGit::moi(e, 500))?
            .ok_or_else(|| {
                LoiGit::moi(
                    format!("module {id:?} không có yêu cầu chờ duyệt quyền"),
                    409,
                )
            })?;
        if pending.get("sha_commit").and_then(Value::as_str) != Some(sha_commit) {
            return Err(LoiGit::moi(
                "SHA commit không khớp yêu cầu chờ duyệt — cài lại để xem diff mới",
                409,
            ));
        }
        let thu_muc = kho_module::thu_muc_cho_duyet(&state.cau_hinh.data_dir, id)
            .map_err(|e| LoiGit::moi(e, 400))?;
        if !thu_muc.is_dir() {
            let _ = kho_module::xoa_cho_duyet(&state.cau_hinh.data_dir, id);
            return Err(LoiGit::moi(
                format!("bản chờ duyệt của {id:?} không còn trên đĩa — cài lại để tạo yêu cầu mới"),
                409,
            ));
        }
        let (catalog_cu, _) = kho_module::quet_catalog(&state.cau_hinh);
        let Some(km_cu) = catalog_cu.get(id) else {
            let _ = kho_module::xoa_cho_duyet(&state.cau_hinh.data_dir, id);
            return Err(LoiGit::moi(
                format!("module {id:?} hiện không cài — cài mới thay vì duyệt"),
                409,
            ));
        };
        if km_cu.nguon == "anh" {
            return Err(LoiGit::moi(
                format!("Module {id:?} đã đi kèm ảnh — không cập nhật đè từ nguồn ngoài"),
                409,
            ));
        }
        let mf_moi =
            kho_module::doc_manifest(&thu_muc).map_err(|e| LoiGit::moi(format!("Bản mới nạp hỏng: {e}"), 422))?;
        let diff = kho_module::diff_quyen(Some(&km_cu.manifest), Some(&mf_moi));
        if pending.get("bam_diff").and_then(Value::as_str) != Some(kho_module::bam_diff(&diff).as_str())
        {
            return Err(LoiGit::moi(
                "Diff quyền đã đổi — yêu cầu duyệt cũ mất hiệu lực, cài lại để xem diff mới",
                409,
            ));
        }
        let pending_them = pending
            .get("diff")
            .and_then(|d| d.get("them"))
            .and_then(Value::as_array)
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        if kho_module::cac_muc_chuan(chap_nhan) != kho_module::cac_muc_chuan(pending_them) {
            return Err(LoiGit::moi(
                "Danh sách chấp nhận phải khớp chính xác phần «them» đã xem",
                409,
            ));
        }

        let (_, sao_luu) = hoan_doi_thu_muc_module(&state.cau_hinh.data_dir, id, &thu_muc)?;
        let (catalog_moi, _) = kho_module::quet_catalog(&state.cau_hinh);
        if !catalog_moi.contains_key(id) {
            let dich = duong_an_toan_trong_goc(&state.cau_hinh.data_dir, &format!("modules/{id}"))
                .map_err(|e| LoiGit::moi(e, 500))?;
            if let Err(e) = hoan_ve_ban_cu(&dich, sao_luu.as_deref()) {
                return Err(LoiGit::moi(format!("Bản mới nạp hỏng và không hoàn được về bản cũ: {e}"), 500));
            }
            let _ = kho_module::xoa_cho_duyet(&state.cau_hinh.data_dir, id);
            return Err(LoiGit::moi("Bản mới nạp hỏng, đã hoàn về bản cũ", 422));
        }
        if let Some(sl) = sao_luu {
            let _ = fs::remove_dir_all(&sl);
        }
        let _ = kho_module::xoa_cho_duyet(&state.cau_hinh.data_dir, id);
        let _ = fs::remove_dir_all(&thu_muc);
        state.modules.cap_nhat_snapshot(&catalog_moi);
        {
            let nid = doc_nguon_da_cai(&catalog_moi, id)
                .and_then(|m| {
                    m.get("nguon_id")
                        .and_then(Value::as_str)
                        .map(str::to_string)
                })
                .unwrap_or_else(|| ID_NGUON_CHINH.to_string());
            let mut nb = self.noi_bo.lock().unwrap_or_else(|e| e.into_inner());
            let khoa = (nid.clone(), id.to_string());
            nb.ghi_chu.remove(&khoa);
            nb.tu_dong_hong.remove(&khoa);
            if let Some(dg) = tt_mut(&mut nb, &nid)
                .get_mut("da_go")
                .and_then(Value::as_object_mut)
            {
                dg.remove(id);
            }
        }
        let het_han = ghi_iso_utc_secs(unix_now_secs().saturating_add(KY_HAN_DUYET_HANG_B_NGAY * 86_400));
        let can_thieu = tinh_can_module_thieu(&catalog_moi, id);
        Ok(KetQuaCaiGit::ThanhCong(json!({
            "ok": true,
            "id": id,
            "duyet_quyen": true,
            "duyet_hang_b": {
                "nguoi_duyet": nguoi_duyet,
                "het_han": het_han,
            },
            "diff_quyen": diff,
            "can_module_thieu": can_thieu,
        })))
    }

    async fn cai_tu_nguon_noi_bo(
        &self,
        state: &AppState,
        nguon: &CauHinhNguon,
        id: &str,
        tu_dong: bool,
        xac_nhan: bool,
        ma_xac_nhan: Option<&str>,
    ) -> Result<KetQuaCaiGit, LoiGit> {
        if !kho_module::id_module_hop_le(id) {
            return Err(LoiGit::moi(format!("id {id:?} không hợp lệ"), 400));
        }

        let (sha_commit, cay_sha, mod_meta) = {
            let nb = self.noi_bo.lock().unwrap_or_else(|e| e.into_inner());
            let tt = tt_ref(&nb, &nguon.id);
            let commit = tt.and_then(|t| t.get("commit")).and_then(Value::as_object);
            let sha = commit
                .and_then(|c| c.get("sha"))
                .and_then(Value::as_str)
                .map(str::to_string);
            let cay = commit
                .and_then(|c| c.get("cay"))
                .and_then(Value::as_str)
                .map(str::to_string);
            let m = tt
                .and_then(|t| t.get("modules"))
                .and_then(Value::as_array)
                .and_then(|arr| {
                    arr.iter()
                        .filter_map(Value::as_object)
                        .find(|x| x.get("id").and_then(Value::as_str) == Some(id))
                        .cloned()
                });
            (sha, cay, m)
        };
        let (Some(sha_commit), Some(mod_meta)) = (sha_commit, mod_meta) else {
            return Err(LoiGit::moi(
                format!(
                    "module {id:?} không có trong lần đồng bộ gần nhất của nguồn {:?} — chờ vòng thăm dò sau",
                    nguon.id
                ),
                404,
            ));
        };
        if let Some(ly_do) = mod_meta.get("loi").and_then(Value::as_str) {
            return Err(LoiGit::moi(format!("manifest của {id:?} lỗi: {ly_do}"), 422));
        }

        let (catalog_cu, _) = kho_module::quet_catalog(&state.cau_hinh);
        if let Some(da_cai) = doc_nguon_da_cai(&catalog_cu, id) {
            let nid_cu = da_cai
                .get("nguon_id")
                .and_then(Value::as_str)
                .unwrap_or(ID_NGUON_CHINH);
            if nid_cu != nguon.id {
                return Err(LoiGit::moi(
                    format!(
                        "module {id:?} đã cài từ nguồn {nid_cu:?} — không tự đè bằng nguồn {:?} (trùng id module từ hai nguồn)",
                        nguon.id
                    ),
                    409,
                ));
            }
        }
        let km_cu = catalog_cu.get(id);
        if km_cu.is_some_and(|k| k.nguon == "anh") {
            return Err(LoiGit::moi(
                format!("Module {id:?} đã đi kèm ảnh — không cập nhật đè từ nguồn ngoài"),
                409,
            ));
        }

        // Bước xác nhận cài mới (NV61) khi module chưa có trên máy.
        if km_cu.is_none() && !tu_dong {
            if !xac_nhan {
                let ma = self.sinh_ma_xac_nhan(&state.cau_hinh, id, &sha_commit);
                return Ok(KetQuaCaiGit::CanXacNhanCaiMoi(json!({
                    "ok": false,
                    "ma": "can_xac_nhan_cai_moi",
                    "id": id,
                    "repo": nguon.repo,
                    "sha_commit": sha_commit,
                    "phien_ban": mod_meta.get("phien_ban"),
                    "quyen": mod_meta.get("quyen").cloned().unwrap_or_else(|| json!([])),
                    "ma_xac_nhan": ma,
                })));
            }
            self.kiem_tra_ma_xac_nhan(id, &sha_commit, ma_xac_nhan)?;
        }

        let cay_opt = {
            let nb = self.noi_bo.lock().unwrap_or_else(|e| e.into_inner());
            nb.cay_nguon.get(&nguon.id).cloned()
        };
        let cay = match cay_opt {
            Some(c) => c,
            None => {
                let Some(ref c_sha) = cay_sha else {
                    return Err(LoiGit::moi(
                        "Thiếu SHA cây thư mục của commit đã đồng bộ — từ chối cài để không bỏ qua kiểm băm",
                        422,
                    ));
                };
                let c = self.doc_cay(state, &nguon.repo, c_sha, &nguon.id).await?;
                let mut nb = self.noi_bo.lock().unwrap_or_else(|e| e.into_inner());
                nb.cay_nguon.insert(nguon.id.clone(), c.clone());
                c
            }
        };

        let tien = format!("{}/{id}/", nguon.thu_muc);
        for e in &cay.muc {
            if let Some(rel) = e.path.strip_prefix(&tien)
                && (e.mode == "160000" || e.loai == "commit")
            {
                return Err(LoiGit::moi(
                    format!("module chứa submodule {rel:?} — từ chối"),
                    422,
                ));
            }
        }

        let tarball_gz = self.tai_tarball(state, &nguon.repo, &sha_commit, &nguon.id).await?;
        let tam = duong_an_toan_trong_goc(
            &state.cau_hinh.data_dir,
            &format!("modules/.tam-{id}-{}", &sinh_token()[..8]),
        )
        .map_err(|e| LoiGit::moi(e, 500))?;

        let blob_module: HashMap<String, String> = cay
            .blob
            .iter()
            .filter(|(k, _)| k.starts_with(&tien))
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        let sha_commit_dl = sha_commit.clone();
        let thu_muc_dl = nguon.thu_muc.clone();
        let id_dl = id.to_string();
        let tien_dl = tien.clone();
        let tam_dl = tam.clone();

        let tam_kq = tokio::task::spawn_blocking(move || -> Result<(), LoiGit> {
            let tar_bytes = giai_nen_gzip(&tarball_gz, TRAN_TONG).map_err(|e| {
                LoiGit::moi(
                    format!(
                        "tarball commit {} hỏng hoặc không đúng định dạng: {e}",
                        &sha_commit_dl[..12]
                    ),
                    422,
                )
            })?;
            let files = tach_tar_module(&tar_bytes, &thu_muc_dl, &id_dl).map_err(|e| {
                if e.starts_with("Không tìm thấy thư mục") {
                    LoiGit::moi(e, 404)
                } else {
                    LoiGit::moi(e, 422)
                }
            })?;

            // Kiểm băm Git SHA-1 và đối chiếu đầy đủ tập tệp với cây đã đồng bộ.
            let mut da_co_trong_tar: BTreeSet<String> = BTreeSet::new();
            for f in &files {
                let repo_path = format!("{tien_dl}{}", f.duong);
                let Some(expected_sha) = blob_module.get(&repo_path) else {
                    return Err(LoiGit::moi(
                        format!(
                            "tệp {:?} không có trong cây git đã đồng bộ — từ chối cả module",
                            f.duong
                        ),
                        422,
                    ));
                };
                if bam_blob_git(&f.noi_dung) != *expected_sha {
                    return Err(LoiGit::moi(
                        format!(
                            "tệp {:?} SAI BĂM — nội dung nhận được không khớp sha trong cây git; từ chối cả module",
                            f.duong
                        ),
                        422,
                    ));
                }
                da_co_trong_tar.insert(repo_path);
            }
            for repo_path in blob_module.keys() {
                if !da_co_trong_tar.contains(repo_path) {
                    let rel = repo_path.strip_prefix(&tien_dl).unwrap_or(repo_path);
                    return Err(LoiGit::moi(
                        format!(
                            "thiếu tệp {:?} trong tarball so với cây git đã đồng bộ — từ chối cả module",
                            rel
                        ),
                        422,
                    ));
                }
            }

            ghi_thu_muc_tam(&tam_dl, &files)?;
            Ok(())
        })
        .await
        .map_err(|e| LoiGit::moi(format!("Tác vụ giải nén/ghi module bị gián đoạn: {e}"), 500))?;
        if let Err(e) = tam_kq {
            if tam.exists() {
                let _ = fs::remove_dir_all(&tam);
            }
            return Err(e);
        }

        let kq = (|| -> Result<KetQuaCaiGit, LoiGit> {
            let mf_moi = kho_module::doc_manifest(&tam)
                .map_err(|e| LoiGit::moi(format!("manifest tải về không hợp lệ: {e}"), 422))?;
            if mf_moi.get("id").and_then(Value::as_str) != Some(id) {
                return Err(LoiGit::moi(
                    "manifest tải về không hợp lệ: id khác tên thư mục",
                    422,
                ));
            }
            let tree_sha = mod_meta
                .get("tree_sha")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let mut nguon_json = Map::new();
            nguon_json.insert("nguon_id".to_string(), Value::String(nguon.id.clone()));
            nguon_json.insert("repo".to_string(), Value::String(nguon.repo.clone()));
            nguon_json.insert("nhanh".to_string(), Value::String(nguon.nhanh.clone()));
            nguon_json.insert("sha_commit".to_string(), Value::String(sha_commit.clone()));
            nguon_json.insert("tree_sha".to_string(), Value::String(tree_sha.clone()));
            nguon_json.insert(
                "phien_ban".to_string(),
                mf_moi.get("phien_ban").cloned().unwrap_or(Value::Null),
            );
            nguon_json.insert(
                "cai_luc".to_string(),
                Value::String(ghi_iso_utc_secs(unix_now_secs())),
            );
            let nguon_raw = serde_json::to_vec_pretty(&Value::Object(nguon_json.clone()))
                .map_err(|e| LoiGit::moi(format!("Không ghi được .nguon.json: {e}"), 500))?;
            ghi_nguyen_tu_quyen(&tam.join(".nguon.json"), &nguon_raw, 0o644)
                .map_err(|e| LoiGit::moi(format!("Không ghi được .nguon.json: {e}"), 500))?;

            let diff = kho_module::diff_quyen(km_cu.map(|k| &k.manifest), Some(&mf_moi));
            let them_khac_rong = diff
                .get("them")
                .and_then(Value::as_array)
                .is_some_and(|a| !a.is_empty());
            if km_cu.is_some() && (them_khac_rong || tu_dong) {
                kiem_va_dung_cho_duyet(
                    &state.cau_hinh.data_dir,
                    id,
                    tam.clone(),
                    &mf_moi,
                    &nguon_json,
                    &diff,
                )?;
                return Ok(KetQuaCaiGit::CanDuyetQuyen(json!({
                    "ok": false,
                    "ma": "can_duyet_quyen",
                    "id": id,
                    "sha_commit": sha_commit,
                    "tree_sha": tree_sha,
                    "diff": diff,
                })));
            }

            let (_, sao_luu) = hoan_doi_thu_muc_module(&state.cau_hinh.data_dir, id, &tam)?;
            let (catalog_moi, _) = kho_module::quet_catalog(&state.cau_hinh);
            if !catalog_moi.contains_key(id) {
                let dich =
                    duong_an_toan_trong_goc(&state.cau_hinh.data_dir, &format!("modules/{id}"))
                        .map_err(|e| LoiGit::moi(e, 500))?;
                if let Err(e) = hoan_ve_ban_cu(&dich, sao_luu.as_deref()) {
                    return Err(LoiGit::moi(format!("Bản mới nạp hỏng và không hoàn được về bản cũ: {e}"), 500));
                }
                return Err(LoiGit::moi("Bản mới nạp hỏng, đã hoàn về bản cũ", 422));
            }
            if let Some(sl) = sao_luu {
                let _ = fs::remove_dir_all(&sl);
            }
            let _ = kho_module::xoa_cho_duyet(&state.cau_hinh.data_dir, id);
            if let Ok(cho) = kho_module::thu_muc_cho_duyet(&state.cau_hinh.data_dir, id) {
                let _ = fs::remove_dir_all(&cho);
            }
            state.modules.cap_nhat_snapshot(&catalog_moi);
            {
                let mut nb = self.noi_bo.lock().unwrap_or_else(|e| e.into_inner());
                let khoa = (nguon.id.clone(), id.to_string());
                nb.ghi_chu.remove(&khoa);
                nb.tu_dong_hong.remove(&khoa);
                if let Some(dg) = tt_mut(&mut nb, &nguon.id)
                    .get_mut("da_go")
                    .and_then(Value::as_object_mut)
                {
                    dg.remove(id);
                }
            }
            let can_thieu = tinh_can_module_thieu(&catalog_moi, id);
            Ok(KetQuaCaiGit::ThanhCong(json!({
                "ok": true,
                "id": id,
                "phien_ban": mf_moi.get("phien_ban"),
                "sha_commit": sha_commit,
                "diff_quyen": diff,
                "can_module_thieu": can_thieu,
            })))
        })();
        if kq.is_err() && tam.exists() {
            let _ = fs::remove_dir_all(&tam);
        }
        kq
    }

    /// Cài hoặc duyệt module từ nguồn git chính (dùng bởi tuyến HTTP và cài phụ thuộc nội bộ).
    pub async fn cai_noi_bo(
        &self,
        state: &AppState,
        id: &str,
        than: &Map<String, Value>,
        nguoi_duyet: &str,
    ) -> Result<KetQuaCaiGit, LoiApi> {
        let _guard = self.khoa_async.lock().await;
        let co_chap_nhan = than.get("chap_nhan_quyen_them").is_some_and(|v| !v.is_null());
        let co_sha = than.get("sha_commit").is_some_and(|v| !v.is_null());
        if co_chap_nhan || co_sha {
            if !than
                .get("xac_nhan_lan_2")
                .and_then(Value::as_bool)
                .unwrap_or(false)
            {
                return Err(LoiGit::moi(
                    "duyệt hạng B cần xác nhận lần 2: gửi lại với {\"xac_nhan_lan_2\": true} cùng chap_nhan_quyen_them và sha_commit",
                    409,
                )
                .thanh_loi_api());
            }
            let chap_nhan = than
                .get("chap_nhan_quyen_them")
                .and_then(Value::as_array)
                .ok_or_else(|| {
                    LoiGit::moi(
                        "duyệt cần thân {\"chap_nhan_quyen_them\": [...], \"sha_commit\": \"...\"}",
                        400,
                    )
                    .thanh_loi_api()
                })?;
            let sha_commit = than
                .get("sha_commit")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| {
                    LoiGit::moi(
                        "duyệt cần thân {\"chap_nhan_quyen_them\": [...], \"sha_commit\": \"...\"}",
                        400,
                    )
                    .thanh_loi_api()
                })?;
            return self
                .cai_duyet_noi_bo(state, id, chap_nhan, sha_commit, nguoi_duyet)
                .await
                .map_err(LoiGit::thanh_loi_api);
        }

        let ds_nguon = doc_danh_sach_nguon(&state.cau_hinh);
        let chi_dinh = than.get("nguon_id").and_then(Value::as_str);
        let da_cai = if chi_dinh.is_none() {
            let (catalog, _) = kho_module::quet_catalog(&state.cau_hinh);
            doc_nguon_da_cai(&catalog, id)
        } else {
            None
        };
        let nguon_cu = da_cai.as_ref().and_then(|m| m.get("nguon_id")?.as_str());
        if let Some(nid) = nguon_cu
            && !ds_nguon.iter().any(|n| n.id == nid)
        {
            return Err(LoiGit::moi(
                format!("module {id:?} đã cài từ nguồn {nid:?} đã gỡ"),
                409,
            )
            .thanh_loi_api());
        }
        if ds_nguon.is_empty() && chi_dinh.is_none() {
            return Err(LoiGit::moi(
                "chưa cấu hình nguồn git (PUT /api/nguon-git)",
                400,
            )
            .thanh_loi_api());
        }
        let nid = chi_dinh.or(nguon_cu);
        let nguon = if let Some(nid) = nid {
            ds_nguon.iter().find(|n| n.id == nid).ok_or_else(|| {
                LoiGit::moi(format!("không có nguồn git {nid:?}"), 404).thanh_loi_api()
            })?
        } else {
            let nb = self.noi_bo.lock().unwrap_or_else(|e| e.into_inner());
            let mut chua = ds_nguon.iter().filter(|n| {
                tt_ref(&nb, &n.id)
                    .and_then(|t| t.get("modules"))
                    .and_then(Value::as_array)
                    .is_some_and(|arr| {
                        arr.iter().any(|m| m.get("id").and_then(Value::as_str) == Some(id))
                    })
            });
            match chua.next() {
                Some(n) if chua.next().is_none() => n,
                Some(_) => {
                    return Err(LoiGit::moi(
                        format!("module {id:?} có ở nhiều nguồn — gửi thêm nguon_id để chọn nguồn"),
                        409,
                    )
                    .thanh_loi_api());
                }
                None => ds_nguon.iter().find(|n| n.id == ID_NGUON_CHINH).ok_or_else(|| {
                    LoiGit::moi(
                        format!("module {id:?} không có trong lần đồng bộ gần nhất của nguồn nào"),
                        404,
                    )
                    .thanh_loi_api()
                })?,
            }
        };
        let xac_nhan = than
            .get("xac_nhan")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let ma_xac_nhan = than.get("ma_xac_nhan").and_then(Value::as_str);
        self.cai_tu_nguon_noi_bo(state, nguon, id, false, xac_nhan, ma_xac_nhan)
            .await
            .map_err(LoiGit::thanh_loi_api)
    }

    fn nhip_ke_tiep(&self, nid: &str, chu_ky: f64) -> f64 {
        let now = unix_now_secs();
        let mut nb = self.noi_bo.lock().unwrap_or_else(|e| e.into_inner());
        let tt = tt_mut(&mut nb, nid);
        let con = tt.get("han_muc_con").and_then(Value::as_u64);
        let reset = tt.get("_reset_epoch").and_then(Value::as_i64);
        if let (Some(c), Some(r)) = (con, reset)
            && c < HAN_MUC_THAP
            && r > now
        {
            let reset_luc = tt
                .get("reset_luc")
                .and_then(Value::as_str)
                .unwrap_or("sau")
                .to_string();
            tt.insert(
                "canh_bao".to_string(),
                Value::String(format!(
                    "hạn mức API GitHub còn {c} yêu cầu — giãn nhịp thăm dò tới {reset_luc}"
                )),
            );
            return chu_ky.max(r.saturating_sub(now).saturating_add(1).clamp(0, 86_400) as f64);
        }
        tt.insert("canh_bao".to_string(), Value::Null);
        chu_ky
    }
}

fn tt_mut<'a>(nb: &'a mut DuLieuNoiBo, nid: &str) -> &'a mut Map<String, Value> {
    if nid == ID_NGUON_CHINH {
        &mut nb.trang_thai
    } else {
        nb.tt_nguon.entry(nid.to_string()).or_default()
    }
}

fn tt_ref<'a>(nb: &'a DuLieuNoiBo, nid: &str) -> Option<&'a Map<String, Value>> {
    if nid == ID_NGUON_CHINH {
        Some(&nb.trang_thai)
    } else {
        nb.tt_nguon.get(nid)
    }
}

fn danh_dau_da_go_trong_map(tt: &mut Map<String, Value>, id: &str) {
    let sha = tt
        .get("modules")
        .and_then(Value::as_array)
        .and_then(|arr| {
            arr.iter()
                .filter_map(Value::as_object)
                .find(|m| m.get("id").and_then(Value::as_str) == Some(id))
                .and_then(|m| m.get("tree_sha"))
                .and_then(Value::as_str)
                .map(str::to_string)
        });
    if let Some(tree_sha) = sha {
        let entry = tt
            .entry("da_go".to_string())
            .or_insert_with(|| Value::Object(Map::new()));
        if let Some(obj) = entry.as_object_mut() {
            obj.insert(id.to_string(), Value::String(tree_sha));
        }
    }
}

// ──────────────────────── Vòng nền đồng bộ ────────────────────────

/// Vòng nền đồng bộ nguồn git: chờ `Notify` khi chưa cấu hình, giãn nhịp theo hạn mức và lùi luỹ thừa tối đa 1800s.
pub async fn chay_nen(state: AppState) {
    let git = &state.nguon_git;
    let mut ke_tiep: HashMap<String, i64> = HashMap::new();
    let mut lan_loi: HashMap<String, i32> = HashMap::new();
    let mut danh_thuc = false;
    loop {
        let guard = git.khoa_async.lock().await;
        let ds = doc_danh_sach_nguon(&state.cau_hinh);
        ke_tiep.retain(|id, _| ds.iter().any(|n| n.id == *id));
        lan_loi.retain(|id, _| ds.iter().any(|n| n.id == *id));
        if ds.is_empty() {
            drop(guard);
            git.danh_thuc.notified().await;
            danh_thuc = true;
            continue;
        }
        for id in std::mem::take(&mut git.noi_bo.lock().unwrap_or_else(|e| e.into_inner()).vua_doi) {
            ke_tiep.remove(&id);
            lan_loi.remove(&id);
        }
        if danh_thuc {
            let nb = git.noi_bo.lock().unwrap_or_else(|e| e.into_inner());
            for nguon in &ds {
                let doi = if nguon.id == ID_NGUON_CHINH {
                    nb.lan_dau_chinh
                } else {
                    nb.lan_dau_nguon.get(&nguon.id) == Some(&true)
                };
                if doi {
                    ke_tiep.remove(&nguon.id);
                    lan_loi.remove(&nguon.id);
                }
            }
        }

        let bay_gio = unix_now_secs();
        let mut da_goi = false;
        for nguon in &ds {
            let nid = &nguon.id;
            if ke_tiep.get(nid).is_some_and(|t| *t > bay_gio) {
                continue;
            }
            if let Some(den) = git.cho_den(nid) {
                ke_tiep.insert(nid.clone(), den.saturating_add(1));
                continue;
            }
            da_goi = true;
            let kq = match git.dong_bo_mot(&state, nguon).await {
                Ok(()) => {
                    let lan_dau = {
                        let mut nb = git.noi_bo.lock().unwrap_or_else(|e| e.into_inner());
                        if nid == ID_NGUON_CHINH {
                            std::mem::replace(&mut nb.lan_dau_chinh, false)
                        } else {
                            nb.lan_dau_nguon.remove(nid).unwrap_or(false)
                        }
                    };
                    git.tu_dong_mot(&state, nguon, lan_dau).await
                }
                Err(e) => Err(e),
            };
            let chu_ky = nguon.chu_ky_giay as f64;
            let mut cho = git.nhip_ke_tiep(nid, chu_ky);
            let xong = unix_now_secs();
            match kq {
                Ok(()) => {
                    lan_loi.remove(nid);
                    let mut nb = git.noi_bo.lock().unwrap_or_else(|e| e.into_inner());
                    let tt = tt_mut(&mut nb, nid);
                    tt.remove("_cho_den");
                    tt.insert("thu_lai_luc".to_string(), Value::Null);
                }
                Err(e) => {
                    let so_lan = lan_loi.entry(nid.clone()).or_default();
                    *so_lan = (*so_lan + 1).min(16);
                    cho = cho.max((chu_ky * 2_f64.powi(*so_lan)).min(TRAN_LUI_GIAY));
                    if let Some(den) = e.cho_den {
                        cho = cho.max(den.saturating_sub(xong).saturating_add(1).clamp(0, 86_400) as f64);
                    }
                    git.ghi_loi_dong_bo(&state, nid, &e);
                    let mut nb = git.noi_bo.lock().unwrap_or_else(|e| e.into_inner());
                    let tt = tt_mut(&mut nb, nid);
                    tt.insert(
                        "thu_lai_luc".to_string(),
                        Value::String(ghi_iso_utc_secs(xong.saturating_add(cho as i64))),
                    );
                }
            }
            ke_tiep.insert(nid.clone(), xong.saturating_add(cho as i64));
        }

        if da_goi {
            git.luu_trang_thai_chinh(&state);
            if let Err(e) = git.luu_tt_nguon(&state.cau_hinh.data_dir) {
                tracing::warn!(loi = %e, "Không ghi được nguon_git_trang_thai_nguon.json");
            }
        }
        drop(guard);
        let cho = ke_tiep
            .values()
            .min()
            .map_or(1, |t| t.saturating_sub(unix_now_secs()).max(1));
        danh_thuc = tokio::time::timeout(
            Duration::from_secs(cho as u64),
            git.danh_thuc.notified(),
        )
        .await
        .is_ok();
    }
}

// ──────────────────────── Tuyến HTTP Axum ────────────────────────

/// Dựng router cho toàn bộ 7 tuyến `/api/nguon-git*`.
pub fn tao_router() -> Router<AppState> {
    Router::new()
        .route("/api/nguon-git", any(tuyen_nguon_git))
        .route("/api/nguon-git/cai/{id}", any(tuyen_cai_git))
        .route("/api/nguon-git/nguon", any(tuyen_danh_sach_nguon))
        .route("/api/nguon-git/nguon/{id}", any(tuyen_nguon_theo_id))
}

fn gan_no_store(mut resp: Response) -> Response {
    resp.headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    resp
}

fn loi_405(method: &Method, duong: &str, allow: &str) -> Response {
    gan_no_store(
        LoiApi::new(
            405,
            format!("{method} {duong}: đường này chỉ nhận {allow}"),
            None,
            Some("method_not_allowed"),
        )
        .voi_tieu_de("Allow", allow)
        .into_response(),
    )
}

async fn doc_than_json_object(state: &AppState, req: Request) -> Result<Map<String, Value>, LoiApi> {
    let gioi_han = state.cau_hinh.than_toi_da_bytes();
    let (_, body) = req.into_parts();
    let bytes = to_bytes(body, gioi_han).await.map_err(|_| {
        LoiApi::new(
            413,
            format!(
                "Thân yêu cầu vượt trần {} MB",
                state.cau_hinh.than_toi_da_mb
            ),
            None,
            Some("request_too_large"),
        )
    })?;
    let val: Value = serde_json::from_slice(&bytes)
        .map_err(|_| LoiApi::new(400, "Thân yêu cầu không phải JSON hợp lệ", None, Some("invalid_request")))?;
    match val {
        Value::Object(m) => Ok(m),
        _ => Err(LoiApi::new(
            400,
            "Thân yêu cầu phải là đối tượng JSON",
            None,
            Some("invalid_request"),
        )),
    }
}

async fn doc_than_cai_tuy_chon(state: &AppState, req: Request) -> Result<Map<String, Value>, LoiApi> {
    let la_json = req
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.split(';').next())
        .is_some_and(|s| s.trim().eq_ignore_ascii_case("application/json"));
    let gioi_han = state.cau_hinh.than_toi_da_bytes();
    let (_, body) = req.into_parts();
    let bytes = to_bytes(body, gioi_han).await.map_err(|_| {
        LoiApi::new(
            413,
            format!(
                "Thân yêu cầu vượt trần {} MB",
                state.cau_hinh.than_toi_da_mb
            ),
            None,
            Some("request_too_large"),
        )
    })?;
    if bytes.is_empty() {
        return Ok(Map::new());
    }
    if !la_json {
        return Err(LoiApi::new(
            415,
            "Thân yêu cầu phải là application/json",
            None,
            Some("unsupported_media_type"),
        ));
    }
    let val: Value = serde_json::from_slice(&bytes).map_err(|_| {
        LoiApi::new(
            400,
            "Thân yêu cầu không phải JSON hợp lệ",
            None,
            Some("invalid_request"),
        )
    })?;
    match val {
        Value::Object(m) => Ok(m),
        _ => Err(LoiApi::new(
            400,
            "Thân yêu cầu phải là đối tượng JSON",
            None,
            Some("invalid_request"),
        )),
    }
}

fn ap_dung_token_luu(
    cau_hinh: &CauHinh,
    rel: &str,
    co_truong: bool,
    val: Option<&Value>,
) -> Result<(), LoiApi> {
    if !co_truong {
        return Ok(());
    }
    match val {
        None | Some(Value::Null) => {
            xoa_tep_an_toan(&cau_hinh.data_dir, rel)
                .map(|_| ())
                .map_err(|e| LoiApi::new(500, e, None, Some("store_error")))
        }
        Some(Value::String(s)) if s.trim().is_empty() => {
            xoa_tep_an_toan(&cau_hinh.data_dir, rel)
                .map(|_| ())
                .map_err(|e| LoiApi::new(500, e, None, Some("store_error")))
        }
        Some(Value::String(s)) => {
            ghi_tep_bi_mat_json(cau_hinh, rel, &json!({ "token": s.trim() }))
                .map_err(|e| LoiApi::new(500, e, None, Some("store_error")))
        }
        Some(_) => Err(LoiApi::new(
            400,
            "token phải là chuỗi",
            None,
            Some("invalid_request"),
        )),
    }
}

async fn tuyen_nguon_git(State(state): State<AppState>, req: Request) -> Response {
    if let Err(e) = can_quan_tri(&state, &req) {
        return gan_no_store(e.into_response());
    }
    match *req.method() {
        Method::GET => gan_no_store(Json(state.nguon_git.cong_khai_chinh(&state)).into_response()),
        Method::PUT => {
            let than = match doc_than_json_object(&state, req).await {
                Ok(m) => m,
                Err(e) => return gan_no_store(e.into_response()),
            };
            let _guard = state.nguon_git.khoa_async.lock().await;
            let cu = doc_cau_hinh_chinh(&state.cau_hinh);
            let cfg = match kiem_cau_hinh_map(ID_NGUON_CHINH, &than, cu.as_ref()) {
                Ok(c) => c,
                Err(e) => {
                    return gan_no_store(
                        LoiApi::new(400, e, None, Some("invalid_request")).into_response(),
                    );
                }
            };
            let co_token = than.contains_key("token");
            let val_token = than.get("token");
            if co_token && !matches!(val_token, None | Some(Value::Null) | Some(Value::String(_))) {
                return gan_no_store(
                    LoiApi::new(400, "token phải là chuỗi", None, Some("invalid_request"))
                        .into_response(),
                );
            }
            let doi_nguon = cu.as_ref().is_some_and(|c| {
                c.repo != cfg.repo || c.nhanh != cfg.nhanh || c.thu_muc != cfg.thu_muc
            });
            let duong_cfg = duong_an_toan_trong_goc(&state.cau_hinh.data_dir, TEP_CAU_HINH).ok();
            let cfg_cu_raw = match duong_cfg.as_ref().map(fs::read) {
                Some(Ok(raw)) => Some(raw),
                Some(Err(e)) if e.kind() == std::io::ErrorKind::NotFound => None,
                Some(Err(e)) => {
                    return gan_no_store(LoiApi::new(500, format!("Không đọc được cấu hình cũ: {e}"), None, Some("store_error")).into_response());
                }
                None => None,
            };
            if let Err(e) = ghi_tep_cong_khai_json(
                &state.cau_hinh.data_dir,
                TEP_CAU_HINH,
                &cfg.thanh_json_luu(),
            ) {
                return gan_no_store(LoiApi::new(500, e, None, Some("store_error")).into_response());
            }
            if let Err(e) = ap_dung_token_luu(
                &state.cau_hinh,
                &format!("bi_mat/{TEN_BI_MAT}.json"),
                co_token,
                val_token,
            ) {
                if let Some(p) = duong_cfg {
                    let hoan = match cfg_cu_raw {
                        Some(raw) => ghi_nguyen_tu_quyen(&p, &raw, 0o644),
                        None => fs::remove_file(&p),
                    };
                    if let Err(e2) = hoan {
                        tracing::warn!(loi = %e2, "Không khôi phục được cấu hình nguồn git cũ sau khi ghi token hỏng");
                    }
                }
                return gan_no_store(e.into_response());
            }
            {
                let mut nb = state.nguon_git.noi_bo.lock().unwrap_or_else(|e| e.into_inner());
                nb.lan_loi = 0;
                nb.vua_doi.insert(ID_NGUON_CHINH.to_string());
                if co_token {
                    nb.trang_thai.remove("_cho_den");
                }
                if doi_nguon {
                    nb.cay_nguon.remove(ID_NGUON_CHINH);
                    nb.trang_thai.clear();
                    nb.trang_thai.insert(
                        "dinh_danh".to_string(),
                        json!([cfg.repo, cfg.nhanh, cfg.thu_muc]),
                    );
                }
            }
            if doi_nguon {
                state.nguon_git.luu_trang_thai_chinh(&state);
            }
            state.nguon_git.danh_thuc.notify_one();
            gan_no_store(Json(state.nguon_git.cong_khai_chinh(&state)).into_response())
        }
        ref m => loi_405(m, "/api/nguon-git", "GET, PUT"),
    }
}

async fn tuyen_cai_git(
    State(state): State<AppState>,
    AxumPath(id): AxumPath<String>,
    req: Request,
) -> Response {
    if let Err(e) = can_quan_tri(&state, &req) {
        return gan_no_store(e.into_response());
    }
    if *req.method() != Method::POST {
        return loi_405(req.method(), &format!("/api/nguon-git/cai/{id}"), "POST");
    }
    let than = match doc_than_cai_tuy_chon(&state, req).await {
        Ok(m) => m,
        Err(e) => return gan_no_store(e.into_response()),
    };
    match state.nguon_git.cai_noi_bo(&state, &id, &than, "admin").await {
        Ok(KetQuaCaiGit::ThanhCong(v)) => gan_no_store(Json(v).into_response()),
        Ok(KetQuaCaiGit::CanXacNhanCaiMoi(v)) | Ok(KetQuaCaiGit::CanDuyetQuyen(v)) => {
            gan_no_store((StatusCode::CONFLICT, Json(v)).into_response())
        }
        Err(e) => gan_no_store(e.into_response()),
    }
}

async fn tuyen_danh_sach_nguon(State(state): State<AppState>, req: Request) -> Response {
    if let Err(e) = can_quan_tri(&state, &req) {
        return gan_no_store(e.into_response());
    }
    match *req.method() {
        Method::GET => {
            let ds = doc_danh_sach_nguon(&state.cau_hinh);
            let nb = state.nguon_git.noi_bo.lock().unwrap_or_else(|e| e.into_inner());
            let items: Vec<Value> = ds
                .iter()
                .map(|n| {
                    let tt = tt_ref(&nb, &n.id);
                    let empty = Map::new();
                    cong_khai_nguon(
                        &state.cau_hinh,
                        state.bo_giai_ma.as_ref(),
                        n,
                        tt.unwrap_or(&empty),
                    )
                })
                .collect();
            gan_no_store(Json(json!({ "nguon": items })).into_response())
        }
        Method::POST => {
            let than = match doc_than_json_object(&state, req).await {
                Ok(m) => m,
                Err(e) => return gan_no_store(e.into_response()),
            };
            let cfg = match kiem_nguon_moi(&than) {
                Ok(c) => c,
                Err(e) => {
                    return gan_no_store(
                        LoiApi::new(400, e, None, Some("invalid_request")).into_response(),
                    );
                }
            };
            let _guard = state.nguon_git.khoa_async.lock().await;
            let mut ds = doc_nguon_phu(&state.cau_hinh.data_dir);
            if ds.iter().any(|n| n.id == cfg.id) {
                return gan_no_store(
                    LoiApi::new(
                        409,
                        format!("đã có nguồn git {:?}", cfg.id),
                        None,
                        Some("conflict"),
                    )
                    .into_response(),
                );
            }
            if let Err(e) = ap_dung_token_luu(
                &state.cau_hinh,
                &format!("bi_mat/{TEN_BI_MAT}_{}.json", cfg.id),
                true,
                than.get("token"),
            ) {
                return gan_no_store(e.into_response());
            }
            ds.push(cfg.clone());
            if let Err(e) = ghi_nguon_phu(&state.cau_hinh.data_dir, &ds) {
                return gan_no_store(LoiApi::new(500, e, None, Some("store_error")).into_response());
            }
            let res = {
                let mut nb = state.nguon_git.noi_bo.lock().unwrap_or_else(|e| e.into_inner());
                nb.lan_dau_nguon.insert(cfg.id.clone(), true);
                let empty = Map::new();
                cong_khai_nguon(
                    &state.cau_hinh,
                    state.bo_giai_ma.as_ref(),
                    &cfg,
                    tt_ref(&nb, &cfg.id).unwrap_or(&empty),
                )
            };
            state.nguon_git.danh_thuc.notify_one();
            gan_no_store(Json(res).into_response())
        }
        ref m => loi_405(m, "/api/nguon-git/nguon", "GET, POST"),
    }
}

async fn tuyen_nguon_theo_id(
    State(state): State<AppState>,
    AxumPath(id): AxumPath<String>,
    req: Request,
) -> Response {
    if let Err(e) = can_quan_tri(&state, &req) {
        return gan_no_store(e.into_response());
    }
    match *req.method() {
        Method::PUT => {
            let than = match doc_than_json_object(&state, req).await {
                Ok(m) => m,
                Err(e) => return gan_no_store(e.into_response()),
            };
            let _guard = state.nguon_git.khoa_async.lock().await;
            let mut ds = doc_nguon_phu(&state.cau_hinh.data_dir);
            let Some(pos) = ds.iter().position(|n| n.id == id) else {
                return gan_no_store(
                    LoiApi::new(404, format!("không có nguồn git {id:?}"), None, Some("not_found"))
                        .into_response(),
                );
            };
            let cfg = match kiem_cau_hinh_map(&id, &than, Some(&ds[pos])) {
                Ok(c) => c,
                Err(e) => {
                    return gan_no_store(
                        LoiApi::new(400, e, None, Some("invalid_request")).into_response(),
                    );
                }
            };
            let co_token = than.contains_key("token");
            let val_token = than.get("token");
            if co_token && !matches!(val_token, None | Some(Value::Null) | Some(Value::String(_))) {
                return gan_no_store(
                    LoiApi::new(400, "token phải là chuỗi", None, Some("invalid_request"))
                        .into_response(),
                );
            }
            let doi_nguon = ds[pos].repo != cfg.repo
                || ds[pos].nhanh != cfg.nhanh
                || ds[pos].thu_muc != cfg.thu_muc;
            let cfg_cu = ds[pos].clone();
            ds[pos] = cfg.clone();
            if let Err(e) = ghi_nguon_phu(&state.cau_hinh.data_dir, &ds) {
                return gan_no_store(LoiApi::new(500, e, None, Some("store_error")).into_response());
            }
            if let Err(e) = ap_dung_token_luu(
                &state.cau_hinh,
                &format!("bi_mat/{TEN_BI_MAT}_{id}.json"),
                co_token,
                val_token,
            ) {
                // Lưu token hỏng thì hoàn tác cấu hình; nếu ghi lại lỗi thì trả 500 để báo trạng thái không nhất quán.
                ds[pos] = cfg_cu;
                if let Err(e_hoan) = ghi_nguon_phu(&state.cau_hinh.data_dir, &ds) {
                    // Cấu hình mới đã nằm trên đĩa: bỏ đệm của nguồn cũ và hẹn
                    // đồng bộ lại, lần PUT sau không còn thấy doi_nguon nữa.
                    if doi_nguon {
                        let mut nb = state
                            .nguon_git
                            .noi_bo
                            .lock()
                            .unwrap_or_else(|loi| loi.into_inner());
                        nb.cay_nguon.remove(&id);
                        nb.tt_nguon.remove(&id);
                        nb.lan_dau_nguon.insert(id.clone(), true);
                        nb.vua_doi.insert(id.clone());
                        drop(nb);
                        state.nguon_git.danh_thuc.notify_one();
                    }
                    return gan_no_store(
                        LoiApi::new(
                            500,
                            format!("{e}; hoàn tác cấu hình lỗi: {e_hoan}"),
                            None,
                            Some("store_error"),
                        )
                        .into_response(),
                    );
                }
                return gan_no_store(e.into_response());
            }
            let res = {
                let mut nb = state.nguon_git.noi_bo.lock().unwrap_or_else(|e| e.into_inner());
                nb.lan_dau_nguon.insert(id.clone(), true);
                nb.vua_doi.insert(id.clone());
                // Hạn chờ thuộc về token cũ.
                if co_token && let Some(tt) = nb.tt_nguon.get_mut(&id) {
                    tt.remove("_cho_den");
                }
                if doi_nguon {
                    nb.cay_nguon.remove(&id);
                    nb.tt_nguon.remove(&id);
                }
                let empty = Map::new();
                cong_khai_nguon(
                    &state.cau_hinh,
                    state.bo_giai_ma.as_ref(),
                    &cfg,
                    tt_ref(&nb, &id).unwrap_or(&empty),
                )
            };
            if doi_nguon && let Err(e) = state.nguon_git.luu_tt_nguon(&state.cau_hinh.data_dir) {
                tracing::warn!(loi = %e, "Không lưu được trạng thái nguồn phụ sau khi đổi nguồn");
            }
            state.nguon_git.danh_thuc.notify_one();
            gan_no_store(Json(res).into_response())
        }
        Method::DELETE => {
            let _guard = state.nguon_git.khoa_async.lock().await;
            let ds_cu = doc_nguon_phu(&state.cau_hinh.data_dir);
            let mut ds = ds_cu.clone();
            let truoc = ds.len();
            ds.retain(|n| n.id != id);
            let co_nguon = ds.len() != truoc;
            // Ghi danh sách trước để token còn nguyên nếu ghi hỏng.
            if co_nguon && let Err(e) = ghi_nguon_phu(&state.cau_hinh.data_dir, &ds) {
                return gan_no_store(LoiApi::new(500, e, None, Some("store_error")).into_response());
            }
            // DELETE lại có thể chỉ còn token sau lần xoá bị gián đoạn.
            let loi_hoan = match xoa_tep_an_toan(
                &state.cau_hinh.data_dir,
                &format!("bi_mat/{TEN_BI_MAT}_{id}.json"),
            ) {
                Ok(false) if !co_nguon => {
                    return gan_no_store(
                        LoiApi::new(404, format!("không có nguồn git {id:?}"), None, Some("not_found"))
                            .into_response(),
                    );
                }
                Ok(_) => None,
                Err(e) => {
                    if co_nguon && let Err(e_hoan) = ghi_nguon_phu(&state.cau_hinh.data_dir, &ds_cu) {
                        // Nguồn đã bị loại trên đĩa: dọn trạng thái trước khi báo lỗi.
                        Some(format!("{e}; hoàn tác danh sách lỗi: {e_hoan}"))
                    } else {
                        return gan_no_store(LoiApi::new(500, e, None, Some("store_error")).into_response());
                    }
                }
            };
            {
                let mut nb = state.nguon_git.noi_bo.lock().unwrap_or_else(|e| e.into_inner());
                nb.tt_nguon.remove(&id);
                nb.lan_dau_nguon.remove(&id);
                nb.cay_nguon.remove(&id);
            }
            if let Err(e) = state.nguon_git.luu_tt_nguon(&state.cau_hinh.data_dir) {
                tracing::warn!(loi = %e, "Không ghi được nguon_git_trang_thai_nguon.json");
            }
            state.nguon_git.danh_thuc.notify_one();
            if let Some(e) = loi_hoan {
                return gan_no_store(LoiApi::new(500, e, None, Some("store_error")).into_response());
            }
            gan_no_store(Json(json!({ "ok": true, "id": id })).into_response())
        }
        ref m => loi_405(m, &format!("/api/nguon-git/nguon/{id}"), "PUT, DELETE"),
    }
}
