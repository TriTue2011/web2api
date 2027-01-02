//! Tầng manifest, phân quyền, kho đĩa và đồ thị phụ thuộc cho `/api/modules/*`, `/api/nguon-git/*`, `/api/tinh-nang`.
//!
//! Dùng chung định dạng tệp với Python (`modules.json`, `tu_xa.json`, `model.json`,
//! `model_so.json`, `model_bo_sung/<id>.json`, `cho_duyet_quyen.json`, `bi_mat/<id>.json`).

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Instant;

use chon_model_rs::thuan::id_hop_le;
use serde_json::{Map, Value, json};

use crate::cau_hinh::CauHinh;
use crate::crypto::{BoGiaiMaKhoa, sha256_hex};
use crate::kho::{
    che_bi_mat, doc_tep_bi_mat_rel_json, duong_an_toan_trong_goc, ghi_tep_bi_mat_json,
    ghi_tep_cong_khai_json, xoa_tep_an_toan,
};
use crate::loi::LoiApi;
use crate::thoi_gian::{ghi_iso_utc_secs, parse_iso_utc_secs, unix_now_secs};

/// Các ID module trùng tên tuyến API nên bị cấm đặt làm ID module.
pub const ID_DANH_RIENG: &[&str] = &["catalog", "thong-bao", "nap-lai", "tu-xa"];

const TRUONG_CHUOI_BAT_BUOC: &[&str] = &["id", "ten", "mo_ta", "loai", "giao_thuc", "tien_to"];
const KIEU_TRUONG_HOP_LE: &[&str] = &["chuoi", "bi_mat", "danh_sach_bi_mat"];
const KHU_GIAO_DIEN: &[&str] = &["nha", "doi_song", "tac_pham"];
const NHOM_CON_KENH: &[&str] = &["nhan-tin-va-kenh"];
const KHA_NANG_TAC_PHAM: &[&str] = &["anh", "anh_sua", "video"];

const TRUONG_KHONG_QUYEN: &[&str] = &[
    "id",
    "ten",
    "mo_ta",
    "loai",
    "giao_thuc",
    "tien_to",
    "loai_ten",
    "loai_thu_tu",
    "nhom",
    "muc",
    "truong_cau_hinh",
    "tai_nguyen",
    "phien_ban",
    "yeu_cau_goi",
    "cung_cap",
    "can_module",
    "dich_vu_phu",
    "nhom_con",
    "thay_the",
    "giao_dien",
    "loai_tai_khoan_ten",
];

const TRUONG_CAU_HINH_KHONG_QUYEN: &[&str] =
    &["khoa", "nhan", "kieu", "bat_buoc", "mo_ta", "mac_dinh"];

const TRAN_SO_TAI_NGUYEN: f64 = 1_000_000_000_000.0;
pub const TOI_DA_MODEL_BO_SUNG: usize = 100;
pub const TOI_DA_THAN_MODEL_BO_SUNG: usize = 64 * 1024;
const HEADER_CAM_THEM: &[&str] = &[
    "connection",
    "keep-alive",
    "proxy-authenticate",
    "proxy-authorization",
    "te",
    "trailer",
    "transfer-encoding",
    "upgrade",
    "host",
    "content-length",
];

/// Một mục module đã khám phá từ đĩa (`modules_anh_dir` hoặc `<data_dir>/modules`).
#[derive(Debug, Clone)]
pub struct MucCatalogDayDu {
    pub id: String,
    pub nguon: String, // "anh" | "du_lieu"
    pub thu_muc: PathBuf,
    pub manifest: Value,
    pub dung_luong_dia: Option<u64>,
}

/// Lỗi nạp/đọc manifest của một thư mục module.
#[derive(Debug, Clone)]
pub struct LoiKhamPha {
    pub thu_muc: String,
    pub ly_do: String,
    /// Không liệt kê hết được nguồn nên catalog có thể thiếu module, khác với một module hỏng manifest.
    pub mat_nguon: bool,
}

impl LoiKhamPha {
    pub fn thanh_json(&self) -> Value {
        json!({
            "thu_muc": self.thu_muc,
            "ly_do": self.ly_do,
        })
    }
}

/// Trạng thái cooldown/chống chạy chồng cho `POST /api/modules/{id}/thu-chat`.
#[derive(Debug, Clone)]
pub struct TrangThaiThuChat {
    pub dang_chay: bool,
    pub lan_cuoi: Option<Instant>,
}

/// Trạng thái đồng bộ dùng chung giữa các handler module.
#[derive(Default)]
pub struct TrangThaiModule {
    pub khoa_ghi: Mutex<()>,
    pub snapshot_nap: Mutex<Option<BTreeMap<String, String>>>,
    pub thu_chat: Mutex<HashMap<String, TrangThaiThuChat>>,
}

impl TrangThaiModule {
    /// Tạo trạng thái module mới.
    pub fn moi() -> Self {
        Self::default()
    }

    /// Cập nhật snapshot vân tay manifest phục vụ `POST /api/modules/nap-lai`.
    /// Trả `(them, doi, go)`.
    pub fn cap_nhat_snapshot(
        &self,
        catalog: &BTreeMap<String, MucCatalogDayDu>,
    ) -> (Vec<String>, Vec<String>, Vec<String>) {
        let moi: BTreeMap<String, String> = catalog
            .iter()
            .map(|(id, muc)| (id.clone(), van_tay_muc(muc)))
            .collect();
        let mut guard = self.snapshot_nap.lock().unwrap_or_else(|e| e.into_inner());
        let cu = guard.take().unwrap_or_default();
        let mut them = Vec::new();
        let mut doi = Vec::new();
        let mut go = Vec::new();
        for (id, vt_moi) in &moi {
            match cu.get(id) {
                None => them.push(id.clone()),
                Some(vt_cu) if vt_cu != vt_moi => doi.push(id.clone()),
                Some(_) => {}
            }
        }
        for id in cu.keys() {
            if !moi.contains_key(id) {
                go.push(id.clone());
            }
        }
        *guard = Some(moi);
        (them, doi, go)
    }

    /// Khởi tạo snapshot lần đầu nếu chưa có.
    pub fn dam_bao_snapshot(&self, catalog: &BTreeMap<String, MucCatalogDayDu>) {
        let mut guard = self.snapshot_nap.lock().unwrap_or_else(|e| e.into_inner());
        if guard.is_none() {
            let moi: BTreeMap<String, String> = catalog
                .iter()
                .map(|(id, muc)| (id.clone(), van_tay_muc(muc)))
                .collect();
            *guard = Some(moi);
        }
    }
}

fn van_tay_muc(muc: &MucCatalogDayDu) -> String {
    let chuoi = serde_json::to_string(&muc.manifest).unwrap_or_default();
    sha256_hex(format!("{}|{}|{chuoi}", muc.nguon, muc.thu_muc.display()).as_bytes())
}

// ──────────────────────── Kiểm tra định danh ────────────────────────

/// ID module hợp lệ (`^[a-z0-9][a-z0-9_-]{1,40}$`, không thuộc `ID_DANH_RIENG`).
pub fn id_module_hop_le(s: &str) -> bool {
    id_hop_le(s) && !ID_DANH_RIENG.contains(&s)
}

/// Tiền tố model hợp lệ (`^[A-Za-z0-9][A-Za-z0-9._-]{0,40}$`).
pub fn tien_to_hop_le(s: &str) -> bool {
    let b = s.as_bytes();
    (1..=41).contains(&b.len())
        && b[0].is_ascii_alphanumeric()
        && b[1..]
            .iter()
            .all(|&c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'_' | b'-'))
}

/// Mã khả năng/loại hợp lệ (`^[a-z][a-z0-9_]{0,30}$`).
pub fn ma_kha_nang_hop_le(s: &str) -> bool {
    let b = s.as_bytes();
    (1..=31).contains(&b.len())
        && b[0].is_ascii_lowercase()
        && b[1..]
            .iter()
            .all(|&c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'_')
}

/// ID mục tab con hợp lệ (`^[a-z0-9][a-z0-9_-]{0,40}$`).
pub fn id_muc_hop_le(s: &str) -> bool {
    let b = s.as_bytes();
    (1..=41).contains(&b.len())
        && (b[0].is_ascii_lowercase() || b[0].is_ascii_digit())
        && b[1..]
            .iter()
            .all(|&c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, b'_' | b'-'))
}

fn mau_nhom_id(s: &str) -> bool {
    let b = s.as_bytes();
    (1..=32).contains(&b.len())
        && b.iter()
            .all(|&c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-')
}

fn mau_ma_chip(s: &str) -> bool {
    let b = s.as_bytes();
    (1..=32).contains(&b.len())
        && b.iter()
            .all(|&c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, b'-' | b'_'))
}

fn ten_goi_python_hop_le(s: &str) -> bool {
    let b = s.as_bytes();
    !b.is_empty()
        && (b[0].is_ascii_alphabetic() || b[0] == b'_')
        && b[1..].iter().all(|&c| c.is_ascii_alphanumeric() || c == b'_')
}

fn ten_container_hop_le(s: &str) -> bool {
    let b = s.as_bytes();
    (1..=64).contains(&b.len())
        && b[0].is_ascii_alphanumeric()
        && b[1..]
            .iter()
            .all(|&c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'.' | b'-'))
}

/// Tên miền chặt (chữ thường, ít nhất 2 nhãn, mỗi nhãn 1..=63, tổng 1..=253).
pub fn ten_mien_hop_le(s: &str) -> bool {
    if s.is_empty() || s.len() > 253 {
        return false;
    }
    let nhan: Vec<&str> = s.split('.').collect();
    if nhan.len() < 2 {
        return false;
    }
    nhan.iter().all(|p| {
        let b = p.as_bytes();
        (1..=63).contains(&b.len())
            && b[0] != b'-'
            && b[b.len() - 1] != b'-'
            && b.iter()
                .all(|&c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-')
    })
}

fn la_so_tai_nguyen(v: &Value) -> Option<f64> {
    if v.is_boolean() {
        return None;
    }
    let n = v.as_f64()?;
    if n.is_finite() && (0.0..=TRAN_SO_TAI_NGUYEN).contains(&n) {
        Some(n)
    } else {
        None
    }
}

fn so_nguyen_dung(v: &Value) -> Option<i64> {
    if v.is_boolean() || v.is_f64() && v.as_i64().is_none() {
        return None;
    }
    v.as_i64()
}

// ──────────────────────── Kiểm & đọc manifest ────────────────────────

fn chuan_hoa_nhom(m: &mut Map<String, Value>) {
    let Some(nhom) = m.get("nhom").and_then(Value::as_object) else {
        m.remove("nhom");
        return;
    };
    let (Some(id), Some(ten)) = (
        nhom.get("id").and_then(Value::as_str),
        nhom.get("ten").and_then(Value::as_str).map(str::trim),
    ) else {
        m.remove("nhom");
        return;
    };
    if !mau_nhom_id(id) || ten.is_empty() || ten.chars().count() > 40 {
        m.remove("nhom");
        return;
    }
    m.insert("nhom".to_string(), json!({ "id": id, "ten": ten }));
}

fn chuan_hoa_nhom_con(m: &mut Map<String, Value>) {
    let Some(nc) = m.get("nhom_con").and_then(Value::as_object) else {
        m.remove("nhom_con");
        return;
    };
    let (Some(id), Some(ten)) = (
        nc.get("id").and_then(Value::as_str),
        nc.get("ten").and_then(Value::as_str).map(str::trim),
    ) else {
        m.remove("nhom_con");
        return;
    };
    if !mau_nhom_id(id) || ten.is_empty() || ten.chars().count() > 40 {
        m.remove("nhom_con");
        return;
    }
    let thu_tu = match nc.get("thu_tu") {
        None | Some(Value::Null) => Value::Null,
        Some(v) => match so_nguyen_dung(v) {
            Some(n) => json!(n),
            None => {
                m.remove("nhom_con");
                return;
            }
        },
    };
    m.insert(
        "nhom_con".to_string(),
        json!({ "id": id, "ten": ten, "thu_tu": thu_tu }),
    );
}

fn chuan_hoa_giao_dien(m: &mut Map<String, Value>) {
    let Some(g_val) = m.get("giao_dien") else {
        return;
    };
    if g_val == &Value::Bool(false) {
        return;
    }
    let Some(g) = g_val.as_object() else {
        m.remove("giao_dien");
        return;
    };
    let Some(khu) = g.get("khu").and_then(Value::as_str) else {
        m.remove("giao_dien");
        return;
    };
    if !KHU_GIAO_DIEN.contains(&khu) {
        m.remove("giao_dien");
        return;
    }
    let Some(muc) = g.get("muc").and_then(Value::as_str) else {
        m.remove("giao_dien");
        return;
    };
    let Some(nhan) = g.get("nhan").and_then(Value::as_str).map(str::trim) else {
        m.remove("giao_dien");
        return;
    };
    if !mau_nhom_id(muc) || nhan.is_empty() || nhan.chars().count() > 30 {
        m.remove("giao_dien");
        return;
    }
    let mut chip_ra = Vec::new();
    if let Some(chip_val) = g.get("chip") {
        let Some(chip_arr) = chip_val.as_array() else {
            m.remove("giao_dien");
            return;
        };
        if chip_arr.len() > 12 {
            m.remove("giao_dien");
            return;
        }
        for c in chip_arr {
            let Some(co) = c.as_object() else {
                m.remove("giao_dien");
                return;
            };
            let (Some(cid), Some(cnhan)) = (
                co.get("id").and_then(Value::as_str),
                co.get("nhan").and_then(Value::as_str).map(str::trim),
            ) else {
                m.remove("giao_dien");
                return;
            };
            if !mau_ma_chip(cid) || cnhan.is_empty() || cnhan.chars().count() > 30 {
                m.remove("giao_dien");
                return;
            }
            let nhom_arr = match co.get("nhom") {
                None => Vec::new(),
                Some(Value::Array(arr)) => {
                    let mut out = Vec::with_capacity(arr.len());
                    for x in arr {
                        let Some(xs) = x.as_str() else {
                            m.remove("giao_dien");
                            return;
                        };
                        if !mau_ma_chip(xs) {
                            m.remove("giao_dien");
                            return;
                        }
                        out.push(xs.to_string());
                    }
                    out
                }
                Some(_) => {
                    m.remove("giao_dien");
                    return;
                }
            };
            let thu_tu = match co.get("thu_tu") {
                None | Some(Value::Null) => Value::Null,
                Some(v) => match so_nguyen_dung(v) {
                    Some(n) => json!(n),
                    None => {
                        m.remove("giao_dien");
                        return;
                    }
                },
            };
            chip_ra.push(json!({
                "id": cid,
                "nhan": cnhan,
                "nhom": nhom_arr,
                "thu_tu": thu_tu,
            }));
        }
    }
    let nhung_tab = match g.get("nhung_tab") {
        None => false,
        Some(Value::Bool(b)) => *b,
        Some(_) => {
            m.remove("giao_dien");
            return;
        }
    };
    let mut gd = json!({
        "khu": khu,
        "muc": muc,
        "nhan": nhan,
        "chip": chip_ra,
    });
    if nhung_tab && let Some(obj) = gd.as_object_mut() {
        obj.insert("nhung_tab".to_string(), Value::Bool(true));
    }
    m.insert("giao_dien".to_string(), gd);
}

fn chuan_hoa_thay_the(m: &mut Map<String, Value>) {
    let Some(t_val) = m.get("thay_the") else {
        return;
    };
    let mod_id = m
        .get("id")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let Some(arr) = t_val.as_array() else {
        m.remove("thay_the");
        return;
    };
    if arr.len() > 8 {
        m.remove("thay_the");
        return;
    }
    let mut sach: Vec<String> = Vec::new();
    for x in arr {
        let Some(xs) = x.as_str() else {
            m.remove("thay_the");
            return;
        };
        if !id_hop_le(xs) || xs == mod_id {
            m.remove("thay_the");
            return;
        }
        if !sach.iter().any(|da| da == xs) {
            sach.push(xs.to_string());
        }
    }
    m.insert("thay_the".to_string(), json!(sach));
}

/// Kiểm tra và chuẩn hoá một `manifest.json` (khớp `app/kham_pha.py:kiem_manifest`).
pub fn kiem_manifest(val: &Value) -> Result<Value, String> {
    let Some(orig) = val.as_object() else {
        return Err("manifest phải là đối tượng JSON".to_string());
    };
    let mut m = orig.clone();
    chuan_hoa_nhom(&mut m);
    chuan_hoa_nhom_con(&mut m);
    chuan_hoa_giao_dien(&mut m);
    chuan_hoa_thay_the(&mut m);

    for &k in TRUONG_CHUOI_BAT_BUOC {
        let ok = m
            .get(k)
            .and_then(Value::as_str)
            .is_some_and(|s| !s.trim().is_empty());
        if !ok {
            return Err(format!("thiếu hoặc sai trường «{k}» (cần chuỗi khác rỗng)"));
        }
    }
    let id = m.get("id").and_then(Value::as_str).unwrap_or("");
    let loai = m.get("loai").and_then(Value::as_str).unwrap_or("");
    let tien_to = m.get("tien_to").and_then(Value::as_str).unwrap_or("");

    let Some(hang) = m.get("hang").and_then(Value::as_str) else {
        return Err("thiếu «hang» (chỉ nhận \"A\" hoặc \"B\")".to_string());
    };
    if hang != "A" && hang != "B" {
        return Err(format!(
            "hang {hang:?} không hợp lệ (chỉ nhận \"A\" hoặc \"B\")"
        ));
    }
    if !id_module_hop_le(id) {
        return Err(format!(
            "id {id:?} không hợp lệ (cần ^[a-z0-9][a-z0-9_-]{{1,40}}$, không trùng tên tuyến)"
        ));
    }
    if !ma_kha_nang_hop_le(loai) {
        return Err(format!("loai {loai:?} không hợp lệ"));
    }
    if let Some(lt) = m.get("loai_ten")
        && !lt.as_str().is_some_and(|s| !s.trim().is_empty())
    {
        return Err("loai_ten phải là chuỗi khác rỗng (tên hiển thị của loại)".to_string());
    }
    if let Some(ltt) = m.get("loai_thu_tu")
        && so_nguyen_dung(ltt).is_none()
    {
        return Err("loai_thu_tu phải là số nguyên (nhỏ đứng trước)".to_string());
    }
    if !tien_to_hop_le(tien_to) {
        return Err(format!(
            "tien_to {tien_to:?} không hợp lệ (chữ, số, . _ -; không có «/»)"
        ));
    }

    let Some(truong) = m.get("truong_cau_hinh").and_then(Value::as_array) else {
        return Err("thiếu «truong_cau_hinh» (danh sách, có thể rỗng)".to_string());
    };
    let mut khoa_da_co = BTreeSet::new();
    let mut truong_bi_mat = BTreeSet::new();
    for (i, t_val) in truong.iter().enumerate() {
        let Some(t) = t_val.as_object() else {
            return Err(format!(
                "truong_cau_hinh[{i}] cần có «khoa» và «nhan» là chuỗi"
            ));
        };
        let Some(khoa) = t.get("khoa").and_then(Value::as_str) else {
            return Err(format!(
                "truong_cau_hinh[{i}] cần có «khoa» và «nhan» là chuỗi"
            ));
        };
        if t.get("nhan").and_then(Value::as_str).is_none() {
            return Err(format!(
                "truong_cau_hinh[{i}] cần có «khoa» và «nhan» là chuỗi"
            ));
        }
        let kieu = t.get("kieu").and_then(Value::as_str).unwrap_or("");
        if !KIEU_TRUONG_HOP_LE.contains(&kieu) {
            return Err(format!(
                "truong_cau_hinh[{i}] kiểu {kieu:?} không hợp lệ"
            ));
        }
        if !khoa_da_co.insert(khoa.to_string()) {
            return Err(format!("truong_cau_hinh trùng khoá {khoa:?}"));
        }
        if kieu == "bi_mat" {
            truong_bi_mat.insert(khoa.to_string());
        }
        if let Some(nc) = t.get("nhan_cookie") {
            if kieu != "bi_mat" && kieu != "danh_sach_bi_mat" {
                return Err(format!(
                    "truong_cau_hinh[{i}] khai nhan_cookie phải là trường bí mật"
                ));
            }
            let hop_le = nc
                .as_object()
                .filter(|o| o.len() == 1)
                .and_then(|o| o.get("mien"))
                .and_then(Value::as_str)
                .is_some_and(ten_mien_hop_le);
            if !hop_le {
                return Err(format!(
                    "truong_cau_hinh[{i}].nhan_cookie cần {{\"mien\": tên miền chữ thường, ít nhất hai nhãn}}"
                ));
            }
        }
    }

    let Some(tn) = m.get("tai_nguyen").and_then(Value::as_object) else {
        return Err("thiếu «tai_nguyen» (đối tượng)".to_string());
    };
    if let Some(mang) = tn.get("mang_ra")
        && !mang
            .as_array()
            .is_some_and(|a| a.iter().all(Value::is_string))
    {
        return Err("tai_nguyen.mang_ra phải là danh sách chuỗi".to_string());
    }
    if let Some(pb) = m.get("phien_ban")
        && !pb.is_string()
    {
        return Err("phien_ban phải là chuỗi".to_string());
    }
    if let Some(goi) = m.get("yeu_cau_goi")
        && !goi.as_array().is_some_and(|a| {
            a.iter()
                .all(|x| x.as_str().is_some_and(ten_goi_python_hop_le))
        })
    {
        return Err("yeu_cau_goi phải là danh sách tên gói Python (chữ, số, _; không chấm)".to_string());
    }
    if let Some(cc) = m.get("cung_cap") {
        let Some(arr) = cc.as_array() else {
            return Err("cung_cap phải là danh sách mã khả năng không trùng".to_string());
        };
        let mut da = BTreeSet::new();
        for x in arr {
            let Some(xs) = x.as_str().filter(|s| ma_kha_nang_hop_le(s)) else {
                return Err("cung_cap phải là danh sách mã khả năng không trùng".to_string());
            };
            if !da.insert(xs) {
                return Err("cung_cap phải là danh sách mã khả năng không trùng".to_string());
            }
        }
    }
    if let Some(nh) = m.get("nguy_hiem")
        && !nh.is_null()
    {
        let Some(arr) = nh.as_array() else {
            return Err("nguy_hiem phải là danh sách mã khả năng không trùng".to_string());
        };
        let mut da = BTreeSet::new();
        for x in arr {
            let Some(xs) = x.as_str() else {
                return Err("nguy_hiem phải là danh sách mã khả năng không trùng".to_string());
            };
            let hop_le = xs.split(':').count() <= 2 && xs.split(':').all(ma_kha_nang_hop_le);
            if !hop_le || !da.insert(xs) {
                return Err("nguy_hiem phải là danh sách mã khả năng không trùng".to_string());
            }
        }
    }
    if let Some(cm) = m.get("can_module") {
        let Some(arr) = cm.as_array() else {
            return Err("can_module phải là danh sách id module không trùng".to_string());
        };
        let mut da = BTreeSet::new();
        for x in arr {
            let Some(xs) = x.as_str().filter(|s| id_hop_le(s)) else {
                return Err("can_module phải là danh sách id module không trùng".to_string());
            };
            if xs == id {
                return Err("can_module không được chứa chính id của module".to_string());
            }
            if !da.insert(xs) {
                return Err("can_module phải là danh sách id module không trùng".to_string());
            }
        }
    }
    if let Some(dvp) = m.get("dich_vu_phu") {
        let Some(arr) = dvp.as_array() else {
            return Err("dich_vu_phu phải là danh sách tên container không trùng".to_string());
        };
        let mut da = BTreeSet::new();
        for x in arr {
            let Some(xs) = x.as_str().filter(|s| ten_container_hop_le(s)) else {
                return Err("dich_vu_phu phải là danh sách tên container không trùng".to_string());
            };
            if !da.insert(xs) {
                return Err("dich_vu_phu phải là danh sách tên container không trùng".to_string());
            }
        }
    }
    if let Some(muc_val) = m.get("muc") {
        let Some(arr) = muc_val.as_array() else {
            return Err("muc phải là danh sách [{\"id\", \"nhan\", \"can\": [mã…]}]".to_string());
        };
        let mut da = BTreeSet::new();
        for (i, x) in arr.iter().enumerate() {
            let Some(xo) = x.as_object() else {
                return Err(format!("muc[{i}] không hợp lệ"));
            };
            let Some(mid) = xo.get("id").and_then(Value::as_str).filter(|s| id_muc_hop_le(s))
            else {
                return Err(format!("muc[{i}] thiếu id hợp lệ"));
            };
            let nhan_ok = xo
                .get("nhan")
                .and_then(Value::as_str)
                .is_some_and(|s| !s.trim().is_empty());
            let can_ok = xo.get("can").and_then(Value::as_array).is_some_and(|a| {
                a.iter()
                    .all(|c| c.as_str().is_some_and(ma_kha_nang_hop_le))
            });
            if !nhan_ok || !can_ok {
                return Err(format!("muc[{i}] cần nhan và can hợp lệ"));
            }
            if !da.insert(mid) {
                return Err(format!("muc trùng id {mid:?}"));
            }
        }
    }
    if let Some(tab) = m.get("tab_web")
        && !tab.is_null()
    {
        let Some(to) = tab.as_object() else {
            return Err(
                "tab_web cần {\"nhan\": chuỗi, \"trang\": \"web/<tệp>\"} (không «..»)".to_string(),
            );
        };
        let nhan_ok = to.get("nhan").is_some_and(Value::is_string);
        let trang = to.get("trang").and_then(Value::as_str).unwrap_or("");
        let trang_ok = trang.starts_with("web/")
            && !trang.split('/').any(|p| p == "..")
            && !trang.contains('\\');
        if !nhan_ok || !trang_ok {
            return Err(
                "tab_web cần {\"nhan\": chuỗi, \"trang\": \"web/<tệp>\"} (không «..»)".to_string(),
            );
        }
        if let Some(ak) = to.get("an_khoi_thanh")
            && !ak.is_boolean()
        {
            return Err("tab_web.an_khoi_thanh (nếu khai) phải là true/false".to_string());
        }
    }
    if let Some(wh) = m.get("webhook")
        && !wh.is_null()
    {
        let Some(wo) = wh.as_object() else {
            return Err("webhook phải là đối tượng".to_string());
        };
        let Some(bm) = wo
            .get("bi_mat")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
        else {
            return Err("webhook.bi_mat phải là tên khoá cấu hình (chuỗi khác rỗng)".to_string());
        };
        if !truong_bi_mat.contains(bm) {
            return Err(format!(
                "webhook.bi_mat {bm:?} phải là khoá trong truong_cau_hinh có kieu «bi_mat»"
            ));
        }
        if let Some(tb) = wo.get("tran_byte")
            && so_nguyen_dung(tb).is_none_or(|n| n <= 0)
        {
            return Err("webhook.tran_byte phải là số nguyên dương (byte)".to_string());
        }
        if let Some(isk) = wo.get("id_su_kien")
            && !isk.as_str().is_some_and(|s| !s.is_empty())
        {
            return Err(
                "webhook.id_su_kien phải là tên phương thức trích id sự kiện (chuỗi khác rỗng)"
                    .to_string(),
            );
        }
        if let Some(ck) = wo.get("chu_ky")
            && !ck.is_null()
        {
            let ck_ok = ck
                .as_str()
                .and_then(|s| s.strip_prefix("header:"))
                .is_some_and(|t| !t.trim().is_empty());
            if !ck_ok {
                return Err("webhook.chu_ky phải có dạng «header:TÊN»".to_string());
            }
        }
        if let Some(tt) = wo.get("thuat_toan")
            && tt.as_str() != Some("hmac-sha256")
        {
            return Err("webhook.thuat_toan chỉ hỗ trợ «hmac-sha256»".to_string());
        }
    }
    if let Some(hv) = m.get("hoi_vong")
        && !hv.is_null()
    {
        let hop_le = hv
            .as_object()
            .and_then(|o| o.get("chu_ky_giay"))
            .filter(|v| !v.is_boolean())
            .and_then(Value::as_f64)
            .is_some_and(|ck| ck.is_finite() && (2.0..=300.0).contains(&ck));
        if !hop_le {
            m.remove("hoi_vong");
        }
    }
    if let Some(xm) = m.get("xac_minh_email")
        && !xm.is_null()
    {
        let hop_le = xm.as_object().filter(|o| o.len() == 2).is_some_and(|o| {
            let mien_ok = o.get("tu_mien").and_then(Value::as_array).is_some_and(|a| {
                if a.is_empty() {
                    return false;
                }
                let mut da = BTreeSet::new();
                a.iter()
                    .all(|x| x.as_str().is_some_and(|s| ten_mien_hop_le(s) && da.insert(s)))
            });
            let dai_ok = o.get("do_dai").and_then(Value::as_array).is_some_and(|a| {
                a.len() == 2
                    && match (so_nguyen_dung(&a[0]), so_nguyen_dung(&a[1])) {
                        (Some(lo), Some(hi)) => (1..=32).contains(&lo) && lo <= hi && hi <= 32,
                        _ => false,
                    }
            });
            mien_ok && dai_ok
        });
        if !hop_le {
            m.remove("xac_minh_email");
        }
    }

    Ok(Value::Object(m))
}

/// Đọc và kiểm `manifest.json` trong một thư mục module.
pub fn doc_manifest(dir: &Path) -> Result<Value, String> {
    const TOI_DA_MANIFEST: u64 = 1_048_576_u64;
    let p = dir.join("manifest.json");
    let meta = match fs::symlink_metadata(&p) {
        Ok(m) => m,
        Err(e) if e.kind() == ErrorKind::NotFound => {
            return Err("thiếu manifest.json".to_string());
        }
        Err(e) => return Err(format!("manifest.json không đọc được: {e}")),
    };
    if meta.file_type().is_symlink() || !meta.file_type().is_file() {
        return Err("manifest.json phải là tệp thường (không phải symlink)".to_string());
    }
    if meta.len() > TOI_DA_MANIFEST {
        return Err("manifest.json vượt quá 1 MiB".to_string());
    }
    let raw = match fs::read(&p) {
        Ok(b) => b,
        Err(e) if e.kind() == ErrorKind::NotFound => {
            return Err("thiếu manifest.json".to_string());
        }
        Err(e) => return Err(format!("manifest.json không đọc được: {e}")),
    };
    if raw.len() as u64 > TOI_DA_MANIFEST {
        return Err("manifest.json vượt quá 1 MiB".to_string());
    }
    let val: Value =
        serde_json::from_slice(&raw).map_err(|e| format!("manifest.json không đọc được: {e}"))?;
    kiem_manifest(&val)
}

/// Tính tổng dung lượng đĩa của thư mục module (bỏ `__pycache__` và symlink).
pub fn dung_luong_dia(dir: &Path) -> Option<u64> {
    let mut tong = 0_u64;
    let mut ngan_xep = vec![dir.to_path_buf()];
    while let Some(d) = ngan_xep.pop() {
        let entries = fs::read_dir(&d).ok()?;
        for entry in entries.flatten() {
            let ten = entry.file_name();
            if ten == "__pycache__" {
                continue;
            }
            let Ok(ft) = entry.file_type() else {
                continue;
            };
            if ft.is_symlink() {
                continue;
            }
            if ft.is_dir() {
                ngan_xep.push(entry.path());
            } else if ft.is_file()
                && let Ok(meta) = entry.metadata()
            {
                tong = tong.saturating_add(meta.len());
            }
        }
    }
    Some(tong)
}

/// Thư mục `web/` của bản module được chọn trong danh mục.
pub fn thu_muc_web(cau_hinh: &CauHinh, id: &str) -> Option<PathBuf> {
    if !id_module_hop_le(id) {
        return None;
    }
    let du_lieu = duong_an_toan_trong_goc(&cau_hinh.data_dir, "modules").ok();
    // Tìm ngược thứ tự ghi đè của catalog, không tính dung lượng đĩa.
    for goc in [du_lieu.as_deref(), cau_hinh.modules_anh_dir.as_deref()].into_iter().flatten() {
        for (_, path) in cac_thu_muc_nguon(goc, "", &mut Vec::new()).into_iter().rev() {
            let Ok(mf) = doc_manifest(&path) else { continue };
            if mf.get("id").and_then(Value::as_str) == Some(id) {
                return mf["tab_web"].is_object().then(|| path.join("web"));
            }
        }
    }
    None
}

/// Đường dẫn tab web của module (khớp `ModuleKhamPha.duong_tab`).
pub fn duong_tab(manifest: &Value) -> Value {
    let id = manifest.get("id").and_then(Value::as_str).unwrap_or("");
    let ten = manifest.get("ten").and_then(Value::as_str).unwrap_or(id);
    if let Some(tab) = manifest.get("tab_web").and_then(Value::as_object) {
        let nhan = tab.get("nhan").and_then(Value::as_str).unwrap_or(ten);
        let trang = tab.get("trang").and_then(Value::as_str).unwrap_or("");
        let duoi = trang.strip_prefix("web/").unwrap_or(trang);
        json!({
            "nhan": nhan,
            "duong": format!("/m/{id}/{duoi}"),
        })
    } else {
        json!({
            "nhan": ten,
            "duong": format!("He-thong.dc.html#module-{id}"),
        })
    }
}

/// Tab và mục của module trên thanh chính (khớp `app/kham_pha.py:giao_dien_cua`).
pub fn giao_dien_cua(manifest: &Value) -> Value {
    if let Some(g) = manifest.get("giao_dien") {
        if g == &Value::Bool(false) {
            return Value::Null;
        }
        if g.is_object() {
            return g.clone();
        }
    }
    let loai = manifest.get("loai").and_then(Value::as_str).unwrap_or("");
    let nc_id = manifest
        .get("nhom_con")
        .and_then(Value::as_object)
        .and_then(|o| o.get("id"))
        .and_then(Value::as_str)
        .unwrap_or("");
    let co_tac_pham = manifest
        .get("cung_cap")
        .and_then(Value::as_array)
        .is_some_and(|a| {
            a.iter()
                .filter_map(Value::as_str)
                .any(|s| KHA_NANG_TAC_PHAM.contains(&s))
        });

    let khu = if loai == "nha" || loai == "thiet_bi" {
        Some("nha")
    } else if loai == "tien_ich" && !NHOM_CON_KENH.contains(&nc_id) {
        Some("doi_song")
    } else if co_tac_pham {
        Some("tac_pham")
    } else {
        None
    };
    let Some(khu) = khu else {
        return Value::Null;
    };
    let id = manifest.get("id").and_then(Value::as_str).unwrap_or("");
    let ten = manifest.get("ten").and_then(Value::as_str).unwrap_or(id);
    let nhan: String = ten
        .split(" (")
        .next()
        .unwrap_or(ten)
        .chars()
        .take(30)
        .collect();
    json!({
        "khu": khu,
        "muc": id,
        "nhan": nhan,
        "chip": [],
    })
}

/// Lỗi quét khiến catalog thiếu module vì không liệt kê được nguồn;
/// một module hỏng manifest không tính vào đây.
pub fn catalog_khong_day_du(loi: &[LoiKhamPha]) -> bool {
    loi.iter().any(|l| l.mat_nguon)
}

fn cac_thu_muc_nguon(
    goc: &Path,
    nguon: &str,
    loi: &mut Vec<LoiKhamPha>,
) -> Vec<(String, PathBuf)> {
    let entries = match fs::read_dir(goc) {
        Ok(entries) => entries,
        Err(e) if e.kind() == ErrorKind::NotFound => return Vec::new(),
        Err(e) => {
            loi.push(LoiKhamPha {
                thu_muc: nguon.to_string(),
                ly_do: format!("Không liệt kê được thư mục module: {e}"),
                mat_nguon: true,
            });
            return Vec::new();
        }
    };
    let mut dirs: Vec<(String, PathBuf)> = entries
        .filter_map(|entry| {
            let e = match entry {
                Ok(e) => e,
                Err(e) => {
                    loi.push(LoiKhamPha {
                        thu_muc: nguon.to_string(),
                        ly_do: format!("Không đọc được mục thư mục: {e}"),
                        mat_nguon: true,
                    });
                    return None;
                }
            };
            let name = e.file_name().to_str()?.to_string();
            if name.starts_with('.') || name.starts_with('_') {
                return None;
            }
            let ft = match e.file_type() {
                Ok(ft) => ft,
                Err(e) => {
                    loi.push(LoiKhamPha {
                        thu_muc: name,
                        ly_do: format!("Không đọc được loại mục: {e}"),
                        mat_nguon: true,
                    });
                    return None;
                }
            };
            if !ft.is_dir() || ft.is_symlink() {
                return None;
            }
            Some((name, e.path()))
        })
        .collect();
    dirs.sort_by(|a, b| a.0.cmp(&b.0));
    dirs
}

fn quet_thu_muc_nguon(
    goc: &Path,
    nguon: &str,
    catalog: &mut BTreeMap<String, MucCatalogDayDu>,
    loi: &mut Vec<LoiKhamPha>,
) {
    for (ten_tm, path) in cac_thu_muc_nguon(goc, nguon, loi) {
        match doc_manifest(&path) {
            Ok(mf) => {
                let id = mf
                    .get("id")
                    .and_then(Value::as_str)
                    .unwrap_or(&ten_tm)
                    .to_string();
                let dl = dung_luong_dia(&path);
                catalog.insert(
                    id.clone(),
                    MucCatalogDayDu {
                        id,
                        nguon: nguon.to_string(),
                        thu_muc: path,
                        manifest: mf,
                        dung_luong_dia: dl,
                    },
                );
            }
            Err(ly_do) => {
                loi.push(LoiKhamPha {
                    thu_muc: ten_tm,
                    ly_do,
                    mat_nguon: false,
                });
            }
        }
    }
}

/// Quét catalog module từ `modules_anh_dir` (`"anh"`) và `<data_dir>/modules` (`"du_lieu"`).
pub fn quet_catalog(cau_hinh: &CauHinh) -> (BTreeMap<String, MucCatalogDayDu>, Vec<LoiKhamPha>) {
    let mut catalog = BTreeMap::new();
    let mut loi = Vec::new();
    if let Some(ref anh_dir) = cau_hinh.modules_anh_dir {
        quet_thu_muc_nguon(anh_dir, "anh", &mut catalog, &mut loi);
    }
    match duong_an_toan_trong_goc(&cau_hinh.data_dir, "modules") {
        Ok(dl_dir) => quet_thu_muc_nguon(&dl_dir, "du_lieu", &mut catalog, &mut loi),
        Err(e) => loi.push(LoiKhamPha {
            thu_muc: "du_lieu".to_string(),
            ly_do: format!("Không truy cập được thư mục module: {e}"),
            mat_nguon: true,
        }),
    }
    (catalog, loi)
}

// ──────────────────────── So sánh quyền (chống rug-pull) ────────────────────────

fn json_chuan_py(v: &Value) -> String {
    match v {
        Value::Array(arr) => {
            let mut ra = String::from("[");
            for (i, item) in arr.iter().enumerate() {
                if i > 0 {
                    ra.push_str(", ");
                }
                ra.push_str(&json_chuan_py(item));
            }
            ra.push(']');
            ra
        }
        Value::Object(map) => {
            let mut khoa: Vec<(&str, &Value)> =
                map.iter().map(|(k, val)| (k.as_str(), val)).collect();
            khoa.sort_by(|a, b| a.0.cmp(b.0));
            let mut ra = String::from("{");
            for (i, (k, val)) in khoa.into_iter().enumerate() {
                if i > 0 {
                    ra.push_str(", ");
                }
                let k_json = serde_json::to_string(k).unwrap_or_else(|_| "\"\"".to_string());
                ra.push_str(&k_json);
                ra.push_str(": ");
                ra.push_str(&json_chuan_py(val));
            }
            ra.push('}');
            ra
        }
        _ => serde_json::to_string(v).unwrap_or_else(|_| "null".to_string()),
    }
}

fn bam_gia_tri(v: &Value) -> String {
    let chuan = json_chuan_py(v);
    sha256_hex(chuan.as_bytes())
}

fn loai_tai_nguyen(khoa: &str, v: &Value) -> &'static str {
    if khoa == "ghi_chu" {
        if v.is_string() { "ghi_chu" } else { "la" }
    } else if v.is_boolean() {
        "bool"
    } else if la_so_tai_nguyen(v).is_some() {
        "so"
    } else {
        "la"
    }
}

fn tap_quyen_bo(manifest: Option<&Value>) -> BTreeSet<(String, String, Option<String>)> {
    let mut q = BTreeSet::new();
    let Some(m) = manifest.and_then(Value::as_object) else {
        return q;
    };
    if let Some(arr) = m.get("cung_cap").and_then(Value::as_array) {
        for ma in arr {
            q.insert(("cung_cap".to_string(), value_str_py(ma), None));
        }
    }
    if let Some(arr) = m.get("can_module").and_then(Value::as_array) {
        for dep in arr {
            q.insert(("can_module".to_string(), value_str_py(dep), None));
        }
    }
    if let Some(arr) = m.get("yeu_cau_goi").and_then(Value::as_array) {
        for goi in arr {
            q.insert(("yeu_cau_goi".to_string(), value_str_py(goi), None));
        }
    }
    if let Some(tn) = m.get("tai_nguyen").and_then(Value::as_object) {
        if let Some(arr) = tn.get("mang_ra").and_then(Value::as_array) {
            for muc in arr {
                q.insert(("mang_ra".to_string(), value_str_py(muc), None));
            }
        }
        for (khoa, gia_tri) in tn {
            if khoa == "mang_ra" {
                continue;
            }
            if loai_tai_nguyen(khoa, gia_tri) == "la" {
                q.insert((
                    "tai_nguyen".to_string(),
                    khoa.clone(),
                    Some(bam_gia_tri(gia_tri)),
                ));
            }
        }
    }
    if let Some(arr) = m.get("truong_cau_hinh").and_then(Value::as_array) {
        for tr_val in arr {
            let Some(tr) = tr_val.as_object() else {
                continue;
            };
            if let Some(mien) = tr
                .get("nhan_cookie")
                .and_then(Value::as_object)
                .and_then(|o| o.get("mien"))
                .filter(|v| !v.is_null() && v.as_str() != Some(""))
            {
                q.insert(("nhan_cookie".to_string(), value_str_py(mien), None));
            }
            let khoa = tr
                .get("khoa")
                .filter(|v| !v.is_null() && v.as_str() != Some(""))
                .map(value_str_py)
                .unwrap_or_else(|| "?".to_string());
            for (k, gia_tri) in tr {
                if !TRUONG_CAU_HINH_KHONG_QUYEN.contains(&k.as_str()) && k != "nhan_cookie" {
                    q.insert((
                        "truong_cau_hinh".to_string(),
                        format!("{khoa}.{k}"),
                        Some(bam_gia_tri(gia_tri)),
                    ));
                }
            }
        }
    }
    for (khoa, gia_tri) in m {
        if !TRUONG_KHONG_QUYEN.contains(&khoa.as_str()) && khoa != "tab_web" {
            q.insert((
                "truong_la".to_string(),
                khoa.clone(),
                Some(bam_gia_tri(gia_tri)),
            ));
        }
    }
    q
}

fn value_str_py(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        other => other.to_string(),
    }
}

fn sap_xep_muc_quyen(mut ds: Vec<Value>) -> Vec<Value> {
    ds.sort_by_key(|v| serde_json::to_string(v).unwrap_or_default());
    ds
}

/// Tập quyền công khai của một manifest (mỗi mục `{"loai", "ten", ...}`).
pub fn tap_quyen(manifest: Option<&Value>) -> Vec<Value> {
    let ds = tap_quyen_bo(manifest)
        .into_iter()
        .map(|(loai, ten, bam)| {
            let mut obj = Map::new();
            obj.insert("loai".to_string(), Value::String(loai));
            obj.insert("ten".to_string(), Value::String(ten));
            if let Some(b) = bam {
                obj.insert("bam_gia_tri".to_string(), Value::String(b));
            }
            Value::Object(obj)
        })
        .collect();
    sap_xep_muc_quyen(ds)
}

fn so_tai_nguyen_map(manifest: Option<&Value>) -> BTreeMap<String, Value> {
    let mut out = BTreeMap::new();
    let Some(tn) = manifest
        .and_then(Value::as_object)
        .and_then(|o| o.get("tai_nguyen"))
        .and_then(Value::as_object)
    else {
        return out;
    };
    for (k, v) in tn {
        if k != "mang_ra" && loai_tai_nguyen(k, v) == "so" {
            out.insert(k.clone(), v.clone());
        }
    }
    out
}

fn bool_tai_nguyen_map(manifest: Option<&Value>) -> BTreeMap<String, bool> {
    let mut out = BTreeMap::new();
    let Some(tn) = manifest
        .and_then(Value::as_object)
        .and_then(|o| o.get("tai_nguyen"))
        .and_then(Value::as_object)
    else {
        return out;
    };
    for (k, v) in tn {
        if k != "mang_ra"
            && let Some(b) = v.as_bool()
        {
            out.insert(k.clone(), b);
        }
    }
    out
}

fn co_truong_bat(manifest: Option<&Value>, khoa: &str) -> bool {
    let Some(v) = manifest.and_then(Value::as_object).and_then(|o| o.get(khoa)) else {
        return false;
    };
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::String(s) => !s.is_empty(),
        Value::Array(a) => !a.is_empty(),
        Value::Object(o) => !o.is_empty(),
        Value::Number(n) => n.as_f64().is_some_and(|x| x != 0.0),
    }
}

/// So sánh quyền giữa hai manifest (khớp `app/quyen_module.py:diff_quyen`).
pub fn diff_quyen(cu: Option<&Value>, moi: Option<&Value>) -> Value {
    let tap_cu = tap_quyen_bo(cu);
    let tap_moi = tap_quyen_bo(moi);
    let mut them: Vec<Value> = tap_moi
        .difference(&tap_cu)
        .map(|(loai, ten, bam)| {
            let mut obj = Map::new();
            obj.insert("loai".to_string(), Value::String(loai.clone()));
            obj.insert("ten".to_string(), Value::String(ten.clone()));
            if let Some(b) = bam {
                obj.insert("bam_gia_tri".to_string(), Value::String(b.clone()));
            }
            Value::Object(obj)
        })
        .collect();
    let bot: Vec<Value> = tap_cu
        .difference(&tap_moi)
        .map(|(loai, ten, bam)| {
            let mut obj = Map::new();
            obj.insert("loai".to_string(), Value::String(loai.clone()));
            obj.insert("ten".to_string(), Value::String(ten.clone()));
            if let Some(b) = bam {
                obj.insert("bam_gia_tri".to_string(), Value::String(b.clone()));
            }
            Value::Object(obj)
        })
        .collect();

    let so_cu = so_tai_nguyen_map(cu);
    let so_moi = so_tai_nguyen_map(moi);
    for (ten, v_moi) in &so_moi {
        let f_moi = v_moi.as_f64().unwrap_or(0.0);
        let v_cu = so_cu.get(ten).cloned().unwrap_or_else(|| json!(0));
        let f_cu = v_cu.as_f64().unwrap_or(0.0);
        if f_moi > f_cu {
            them.push(json!({
                "loai": "tai_nguyen",
                "ten": ten,
                "tang_tu": v_cu,
                "tang_len": v_moi,
            }));
        }
    }

    let b_cu = bool_tai_nguyen_map(cu);
    let b_moi = bool_tai_nguyen_map(moi);
    for (ten, &bat_moi) in &b_moi {
        if bat_moi && !b_cu.get(ten).copied().unwrap_or(false) {
            them.push(json!({
                "loai": "tai_nguyen",
                "ten": ten,
            }));
        }
    }

    if co_truong_bat(moi, "tab_web") && !co_truong_bat(cu, "tab_web") {
        them.push(json!({ "loai": "tab_web", "ten": "tab_web" }));
    }
    if co_truong_bat(moi, "webhook") && !co_truong_bat(cu, "webhook") {
        them.push(json!({ "loai": "webhook", "ten": "webhook" }));
    }

    json!({
        "them": sap_xep_muc_quyen(them),
        "bot": sap_xep_muc_quyen(bot),
    })
}

/// Băm SHA-256 chuẩn của `diff_quyen` để gắn duyệt quyền (chống TOCTOU).
pub fn bam_diff(diff: &Value) -> String {
    let them = diff.get("them").cloned().unwrap_or_else(|| json!([]));
    let bot = diff.get("bot").cloned().unwrap_or_else(|| json!([]));
    let chuan = json!({ "bot": bot, "them": them });
    let s = json_chuan_py(&chuan);
    sha256_hex(s.as_bytes())
}

/// Chuẩn hoá danh sách mục quyền từ thân duyệt của quản trị để so khớp chính xác.
pub fn cac_muc_chuan(cac_muc: &[Value]) -> Vec<Value> {
    let mut ra = Vec::new();
    for muc in cac_muc {
        let Some(o) = muc.as_object() else {
            continue;
        };
        let (Some(loai_v), Some(ten_v)) = (o.get("loai"), o.get("ten")) else {
            continue;
        };
        let mut d = Map::new();
        d.insert("loai".to_string(), Value::String(value_str_py(loai_v)));
        d.insert("ten".to_string(), Value::String(value_str_py(ten_v)));
        if let Some(bg) = o.get("bam_gia_tri")
            && !bg.is_null()
            && bg.as_str() != Some("")
        {
            d.insert("bam_gia_tri".to_string(), Value::String(value_str_py(bg)));
        }
        if let (Some(tu), Some(ln)) = (o.get("tang_tu"), o.get("tang_len")) {
            if tu.is_boolean() || ln.is_boolean() || tu.as_f64().is_none() || ln.as_f64().is_none()
            {
                continue;
            }
            d.insert("tang_tu".to_string(), tu.clone());
            d.insert("tang_len".to_string(), ln.clone());
        }
        ra.push(Value::Object(d));
    }
    sap_xep_muc_quyen(ra)
}

// ──────────────────────── Kho đĩa: modules.json ────────────────────────

/// Đọc danh sách module đã cấu hình từ `modules.json`.
/// Tệp hỏng KHÔNG làm sập API mà trả `(Vec::new(), Some(canh_bao))`.
pub fn doc_modules_json(data_dir: &Path) -> (Vec<Value>, Option<String>) {
    let p = match duong_an_toan_trong_goc(data_dir, "modules.json") {
        Ok(p) => p,
        Err(e) => return (Vec::new(), Some(format!("modules.json không an toàn: {e}"))),
    };
    let raw = match fs::read(&p) {
        Ok(b) => b,
        Err(e) if e.kind() == ErrorKind::NotFound => return (Vec::new(), None),
        Err(e) => return (Vec::new(), Some(format!("Không đọc được modules.json: {e}"))),
    };
    let val: Value = match serde_json::from_slice(&raw) {
        Ok(v) => v,
        Err(e) => return (Vec::new(), Some(format!("modules.json hỏng định dạng JSON: {e}"))),
    };
    let Some(arr) = val
        .as_object()
        .and_then(|o| o.get("modules"))
        .and_then(Value::as_array)
    else {
        return (
            Vec::new(),
            Some("modules.json cần dạng {\"modules\": [...]}".to_string()),
        );
    };
    (arr.clone(), None)
}

/// Đọc chặt `modules.json` để ghi (từ chối ghi đè nếu tệp hỏng).
pub fn doc_modules_json_chat(data_dir: &Path) -> Result<Vec<Value>, String> {
    let p = duong_an_toan_trong_goc(data_dir, "modules.json")?;
    let raw = match fs::read(&p) {
        Ok(b) => b,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(format!("Không đọc được modules.json: {e}")),
    };
    let val: Value =
        serde_json::from_slice(&raw).map_err(|e| format!("modules.json hỏng định dạng: {e}"))?;
    let arr = val
        .as_object()
        .and_then(|o| o.get("modules"))
        .and_then(Value::as_array)
        .ok_or_else(|| "modules.json cần dạng {\"modules\": [...]}".to_string())?;
    Ok(arr.clone())
}

/// Lưu bản ghi công khai + bí mật của một module cục bộ (`modules.json` + `bi_mat/<id>.json`).
pub fn luu_cau_hinh_module(
    cau_hinh: &CauHinh,
    id: &str,
    cong_khai: Map<String, Value>,
    bi_mat: Option<&Map<String, Value>>,
) -> Result<(), String> {
    if !id_module_hop_le(id) {
        return Err("Mã module không hợp lệ".to_string());
    }
    let mut ds = doc_modules_json_chat(&cau_hinh.data_dir)?;
    let now_iso = ghi_iso_utc_secs(unix_now_secs());
    let cai_luc = ds
        .iter()
        .find(|m| m.get("id").and_then(Value::as_str) == Some(id))
        .and_then(|m| m.get("cai_luc").and_then(Value::as_str))
        .map(str::to_string)
        .unwrap_or(now_iso);
    ds.retain(|m| m.get("id").and_then(Value::as_str) != Some(id));
    ds.push(json!({
        "id": id,
        "cai_luc": cai_luc,
        "cau_hinh_cong_khai": Value::Object(cong_khai),
    }));
    let rel = format!("bi_mat/{id}.json");
    // Giữ nội dung bí mật cũ trong bộ nhớ: ghi modules.json hỏng thì
    // ghi lại nguyên văn, trước đó chưa có tệp thì xoá tệp vừa ghi.
    let bm_cu = if bi_mat.is_some_and(|bm| !bm.is_empty()) {
        let tep = duong_an_toan_trong_goc(&cau_hinh.data_dir, &rel)?;
        match fs::read(&tep) {
            Ok(raw) => Some(Some(raw)),
            Err(e) if e.kind() == ErrorKind::NotFound => Some(None),
            Err(e) => return Err(format!("Không đọc được tệp bí mật cũ: {e}")),
        }
    } else {
        None
    };
    if let Some(bm) = bi_mat
        && !bm.is_empty()
    {
        ghi_tep_bi_mat_json(cau_hinh, &rel, &Value::Object(bm.clone()))?;
    }
    if let Err(e) = ghi_tep_cong_khai_json(&cau_hinh.data_dir, "modules.json", &json!({ "modules": ds })) {
        if let Some(cu) = bm_cu {
            let khoi_phuc = match cu {
                Some(raw) => duong_an_toan_trong_goc(&cau_hinh.data_dir, &rel).and_then(|tep| {
                    crate::kho::ghi_nguyen_tu_quyen(&tep, &raw, 0o600)
                        .map_err(|loi| loi.to_string())
                }),
                None => xoa_tep_an_toan(&cau_hinh.data_dir, &rel).map(|_| ()),
            };
            if let Err(loi) = khoi_phuc {
                return Err(format!("{e}; không khôi phục được tệp bí mật cũ: {loi}"));
            }
        }
        return Err(e);
    }
    if bi_mat.is_some_and(Map::is_empty) {
        xoa_tep_an_toan(&cau_hinh.data_dir, &rel)?;
    }
    // Lưu thành công thì dấu chờ xoá cũ cùng id không còn hiệu lực.
    xoa_tep_an_toan(&cau_hinh.data_dir, &format!("bi_mat/{id}.xoa-cho.json"))?;
    Ok(())
}

/// Giá trị ở dạng che (`…abcd`, `…`) mà API trả cho giao diện, không phải bí mật thật.
fn la_dang_che(v: &Value) -> bool {
    v.as_str().is_some_and(|s| s.starts_with('…') && matches!(s.chars().count(), 1 | 5))
}

fn che_gia_tri(v: &Value) -> Value {
    match v {
        Value::Array(a) => Value::Array(a.iter().map(che_gia_tri).collect()),
        Value::String(s) => json!(che_bi_mat(s)),
        _ => json!("…"),
    }
}

/// Cấu hình đã lưu của một module, tách phần công khai (bí mật ở dạng che) và phần bí mật thật.
#[derive(Default)]
pub struct CauHinhGhep {
    cong_khai: Map<String, Value>,
    bi_mat: Map<String, Value>,
}

impl CauHinhGhep {
    /// Đọc từ đĩa. Chưa cài thì rỗng; kho hỏng thì lỗi (không coi như rỗng, kẻo lượt lưu kế tiếp ghi đè mất).
    pub fn doc(cau_hinh: &CauHinh, bo_giai_ma: &dyn BoGiaiMaKhoa, id: &str) -> Result<Self, String> {
        let cong_khai = doc_modules_json_chat(&cau_hinh.data_dir)?
            .iter()
            .find(|m| m.get("id").and_then(Value::as_str) == Some(id))
            .and_then(|m| m.get("cau_hinh_cong_khai").and_then(Value::as_object).cloned())
            .unwrap_or_default();
        let bi_mat = match crate::kho::doc_bi_mat_module_json(cau_hinh, id, bo_giai_ma)? {
            Some(Value::Object(m)) => m,
            Some(_) => return Err("Tệp bí mật của module sai định dạng".to_string()),
            None => Map::new(),
        };
        Ok(Self { cong_khai, bi_mat })
    }

    /// Ghép cấu hình gửi lên vào cấu hình đã lưu, như `app.kho.ghep_cau_hinh`:
    /// - trường vắng mặt giữ giá trị cũ; bí mật gửi lại ở dạng che cũng giữ giá trị cũ;
    /// - `danh_sach_bi_mat` nhận thêm dạng sửa `{"giu": [chỉ số], "them": [khoá mới]}` để thêm/bớt từng khoá.
    ///
    /// `kieu` trả kiểu khai trong manifest của một trường. Câu lỗi không chứa giá trị bí mật.
    pub fn ghep(&mut self, moi: &Map<String, Value>, kieu: impl Fn(&str) -> &'static str) -> Result<(), String> {
        for (k, v) in moi {
            let kieu = kieu(k);
            if kieu == "chuoi" {
                // Trường từng là bí mật (manifest cũ): giao diện gửi lại dạng che thì giữ giá trị thật.
                if la_dang_che(v) && self.bi_mat.contains_key(k) {
                    continue;
                }
                self.cong_khai.insert(k.clone(), v.clone());
                self.bi_mat.remove(k);
                continue;
            }
            let cu = self.bi_mat.get(k).cloned();
            let gia_tri = match v {
                v if la_dang_che(v) => {
                    let Some(cu) = cu else { continue };
                    cu
                }
                Value::Object(o) if kieu == "danh_sach_bi_mat" => sua_danh_sach(k, cu.as_ref(), o)?,
                Value::Array(a) if a.iter().any(la_dang_che) => {
                    return Err(format!("«{k}» chứa dạng che thay vì giá trị bí mật"));
                }
                v => v.clone(),
            };
            self.cong_khai.insert(k.clone(), che_gia_tri(&gia_tri));
            self.bi_mat.insert(k.clone(), gia_tri);
        }
        Ok(())
    }

    /// Cấu hình để module dùng: phần công khai, bí mật thay bằng giá trị thật.
    pub fn day_du(&self) -> Map<String, Value> {
        let mut ra = self.cong_khai.clone();
        ra.retain(|_, v| !la_dang_che(v));
        ra.extend(self.bi_mat.clone());
        ra
    }

    pub fn luu(&self, cau_hinh: &CauHinh, id: &str) -> Result<(), String> {
        luu_cau_hinh_module(cau_hinh, id, self.cong_khai.clone(), Some(&self.bi_mat))
    }
}

fn sua_danh_sach(k: &str, cu: Option<&Value>, sua: &Map<String, Value>) -> Result<Value, String> {
    if sua.keys().any(|x| x != "giu" && x != "them") {
        return Err(format!("«{k}» dạng sửa chỉ nhận «giu» và «them»"));
    }
    let cu = cu.and_then(Value::as_array).cloned().unwrap_or_default();
    let mut ra: Vec<Value> = match sua.get("giu") {
        None => cu,
        Some(v) => v
            .as_array()
            .and_then(|a| a.iter().map(|i| cu.get(usize::try_from(i.as_u64()?).ok()?).cloned()).collect())
            .ok_or_else(|| format!("«{k}.giu» phải là danh sách chỉ số của khoá đã lưu"))?,
    };
    if let Some(v) = sua.get("them") {
        let them = v
            .as_array()
            .filter(|a| a.iter().all(|x| x.is_string() && !la_dang_che(x)))
            .ok_or_else(|| format!("«{k}.them» phải là danh sách khoá thật, không phải dạng che"))?;
        ra.extend(them.iter().cloned());
    }
    let mut da_co = BTreeSet::new();
    ra.retain(|x| da_co.insert(x.to_string()));
    Ok(Value::Array(ra))
}

/// Xoá cấu hình module khỏi `modules.json` và `bi_mat/<id>.json`. Trả `true` nếu có xoá.
pub fn xoa_cau_hinh_module(data_dir: &Path, id: &str) -> Result<bool, String> {
    if !id_module_hop_le(id) {
        return Err("Mã module không hợp lệ".to_string());
    }
    let mut ds = doc_modules_json_chat(data_dir)?;
    let truoc = ds.len();
    ds.retain(|m| m.get("id").and_then(Value::as_str) != Some(id));
    let xoa_ban_ghi = ds.len() != truoc;
    if xoa_ban_ghi {
        ghi_tep_cong_khai_json(data_dir, "modules.json", &json!({ "modules": ds }))?;
    }
    let xoa_bm = xoa_tep_an_toan(data_dir, &format!("bi_mat/{id}.json"))?;
    Ok(xoa_ban_ghi || xoa_bm)
}

// ──────────────────────── Kho đĩa: tu_xa.json ────────────────────────

/// Kiểm tra header bổ sung (RFC 7230, cấm header nguy hiểm và CTL).
pub fn kiem_header_them(
    val: &Value,
    co_khoa: bool,
) -> Result<(Vec<String>, BTreeMap<String, String>), String> {
    let mut names = BTreeSet::new();
    let mut values = BTreeMap::new();
    match val {
        Value::Null => Ok((Vec::new(), BTreeMap::new())),
        Value::Array(arr) => {
            for item in arr {
                let s = item
                    .as_str()
                    .ok_or_else(|| "Tên header_them phải là chuỗi".to_string())?
                    .trim();
                kiem_ten_header(s, co_khoa)?;
                names.insert(s.to_string());
            }
            Ok((names.into_iter().collect(), values))
        }
        Value::Object(obj) => {
            if obj.len() > 20 {
                return Err("header_them tối đa 20 header".to_string());
            }
            for (k, v) in obj {
                let ten = k.trim();
                kiem_ten_header(ten, co_khoa)?;
                let gia_tri = v
                    .as_str()
                    .ok_or_else(|| format!("Giá trị header «{ten}» phải là chuỗi"))?;
                if gia_tri.len() > 8192 || gia_tri.bytes().any(|b| b < 0x20 || b == 0x7f) {
                    return Err(format!("Giá trị header «{ten}» không hợp lệ"));
                }
                names.insert(ten.to_string());
                values.insert(ten.to_string(), gia_tri.to_string());
            }
            Ok((names.into_iter().collect(), values))
        }
        _ => Err("header_them phải là đối tượng hoặc danh sách tên header".to_string()),
    }
}

fn kiem_ten_header(ten: &str, co_khoa: bool) -> Result<(), String> {
    if ten.is_empty() || ten.len() > 128 {
        return Err("Tên header không hợp lệ".to_string());
    }
    let ok = ten.bytes().all(|b| {
        b.is_ascii_alphanumeric()
            || matches!(
                b,
                b'!' | b'#' | b'$' | b'%' | b'&' | b'\'' | b'*' | b'+' | b'-' | b'.' | b'^'
                    | b'_' | b'`' | b'|' | b'~'
            )
    });
    if !ok {
        return Err(format!("Tên header «{ten}» sai chuẩn RFC 7230"));
    }
    let lower = ten.to_ascii_lowercase();
    if HEADER_CAM_THEM.contains(&lower.as_str()) {
        return Err(format!("Không được đặt header «{ten}»"));
    }
    if lower == "authorization" && co_khoa {
        return Err("Đã khai api_key thì không được đặt thêm header Authorization".to_string());
    }
    Ok(())
}

/// Kiểm tra và chuẩn hoá một bản ghi module từ xa (khớp `app/so_module.py:kiem_ban_ghi_tu_xa`).
pub fn kiem_ban_ghi_tu_xa(
    than: &Map<String, Value>,
    api_key: Option<&str>,
) -> Result<(Map<String, Value>, Option<BTreeMap<String, String>>), String> {
    let id = than
        .get("id")
        .and_then(Value::as_str)
        .filter(|s| id_module_hop_le(s))
        .ok_or_else(|| {
            "id không hợp lệ (cần ^[a-z0-9][a-z0-9_-]{1,40}$, không trùng tên tuyến)".to_string()
        })?;
    let ten = than
        .get("ten")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| "thiếu «ten»".to_string())?;
    let tien_to = than
        .get("tien_to")
        .and_then(Value::as_str)
        .filter(|s| tien_to_hop_le(s))
        .ok_or_else(|| "tien_to không hợp lệ (chữ, số, . _ -; không có «/»)".to_string())?;
    let base_raw = than
        .get("base_url")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| "base_url phải dạng http(s)://<máy>[:cổng]/<đường>".to_string())?;
    let base = base_raw.trim_end_matches('/');
    let url = reqwest::Url::parse(base)
        .map_err(|_| "base_url phải dạng http(s)://<máy>[:cổng]/<đường>".to_string())?;
    if !matches!(url.scheme(), "http" | "https") || url.host_str().is_none() {
        return Err("base_url phải dạng http(s)://<máy>[:cổng]/<đường>".to_string());
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err("base_url không được chứa tài khoản/mật khẩu; dùng trường api_key".to_string());
    }
    if url.query().is_some() {
        return Err("base_url không được chứa tham số truy vấn; dùng trường api_key".to_string());
    }

    let mut kq = Map::new();
    kq.insert("id".to_string(), Value::String(id.to_string()));
    kq.insert("ten".to_string(), Value::String(ten.to_string()));
    kq.insert("tien_to".to_string(), Value::String(tien_to.to_string()));
    kq.insert("base_url".to_string(), Value::String(base.to_string()));

    let mut header_values = None;
    if let Some(ht_val) = than.get("header_them") {
        let (names, vals) = kiem_header_them(ht_val, api_key.is_some_and(|k| !k.is_empty()))?;
        kq.insert("header_them".to_string(), json!(names));
        if ht_val.is_object() {
            header_values = Some(vals);
        }
    }
    if let Some(v) = than.get("la_nut_gpu") {
        kq.insert(
            "la_nut_gpu".to_string(),
            Value::Bool(v.as_bool().unwrap_or(false)),
        );
    }
    if let Some(v) = than.get("bat") {
        let bat = v.as_bool().ok_or_else(|| "«bat» phải là true hoặc false".to_string())?;
        kq.insert("bat".to_string(), Value::Bool(bat));
    }
    if let Some(v) = than.get("gioi_han_dong_thoi") {
        let gh = v
            .as_i64()
            .or_else(|| v.as_str().and_then(|s| s.parse::<i64>().ok()))
            .unwrap_or(1)
            .clamp(1, 8);
        kq.insert("gioi_han_dong_thoi".to_string(), json!(gh));
    }
    for truong in ["kha_nang", "kha_nang_bat"] {
        if let Some(arr) = than.get(truong).and_then(Value::as_array) {
            let loc: Vec<String> = arr
                .iter()
                .filter_map(Value::as_str)
                .map(str::trim)
                .filter(|s| ma_kha_nang_hop_le(s))
                .take(16)
                .map(str::to_string)
                .collect();
            kq.insert(truong.to_string(), json!(loc));
        }
    }
    if let Some(tk) = than
        .get("tai_khoan_id")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        kq.insert("tai_khoan_id".to_string(), Value::String(tk.to_string()));
    }

    Ok((kq, header_values))
}

/// Đọc chặt `tu_xa.json` (thiếu tệp -> rỗng; tệp hỏng -> `Err`).
pub fn doc_tu_xa_json(data_dir: &Path) -> Result<Vec<Value>, String> {
    let p = duong_an_toan_trong_goc(data_dir, "tu_xa.json")?;
    let raw = match fs::read(&p) {
        Ok(b) => b,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(format!("Không đọc được tu_xa.json: {e}")),
    };
    let val: Value =
        serde_json::from_slice(&raw).map_err(|e| format!("tu_xa.json hỏng định dạng JSON: {e}"))?;
    let arr = val
        .as_object()
        .and_then(|o| o.get("modules"))
        .and_then(Value::as_array)
        .ok_or_else(|| "tu_xa.json cần dạng {\"modules\": [...]}".to_string())?;
    Ok(arr.clone())
}

/// Dựng đối tượng công khai của một module từ xa (che `api_key`, chỉ giữ tên `header_them`).
pub fn cong_khai_tu_xa(
    ban_ghi: &Map<String, Value>,
    cau_hinh: &CauHinh,
    bo_giai_ma: &dyn BoGiaiMaKhoa,
) -> Value {
    let id = ban_ghi.get("id").and_then(Value::as_str).unwrap_or("");
    let (bm, bi_mat_loi) = match crate::kho::doc_bi_mat_tu_xa(cau_hinh, id, bo_giai_ma) {
        Ok(b) => (b, false),
        Err(_) => (Default::default(), true),
    };
    let api_key_che = bm.api_key.as_deref().map(che_bi_mat);
    let base_url = ban_ghi.get("base_url").and_then(Value::as_str).unwrap_or("");
    let base_url = match reqwest::Url::parse(base_url) {
        Ok(mut url) if url.query().is_some() => {
            url.set_query(None);
            url.to_string()
        }
        Ok(_) => base_url.to_string(),
        Err(_) => String::new(),
    };
    let mut header_names: Vec<String> = bm.header_them.keys().cloned().collect();
    if header_names.is_empty()
        && let Some(arr) = ban_ghi.get("header_them").and_then(Value::as_array)
    {
        header_names = arr
            .iter()
            .filter_map(Value::as_str)
            .map(str::to_string)
            .collect();
        header_names.sort();
    }

    let mut res = Map::new();
    res.insert("id".to_string(), json!(id));
    res.insert(
        "ten".to_string(),
        ban_ghi.get("ten").cloned().unwrap_or_else(|| json!(id)),
    );
    res.insert("loai".to_string(), json!("tu_xa"));
    res.insert(
        "tien_to".to_string(),
        ban_ghi.get("tien_to").cloned().unwrap_or_else(|| json!("")),
    );
    res.insert(
        "cai_luc".to_string(),
        ban_ghi.get("cai_luc").cloned().unwrap_or(Value::Null),
    );
    res.insert(
        "cau_hinh_cong_khai".to_string(),
        json!({
            "base_url": base_url,
            "api_key": api_key_che,
            "header_them": header_names,
        }),
    );
    res.insert("da_cau_hinh".to_string(), Value::Bool(true));
    for truong in [
        "la_nut_gpu",
        "bat",
        "gioi_han_dong_thoi",
        "kha_nang",
        "kha_nang_bat",
    ] {
        if let Some(v) = ban_ghi.get(truong) {
            res.insert(truong.to_string(), v.clone());
        }
    }
    if bi_mat_loi {
        res.insert("bi_mat_loi".to_string(), Value::Bool(true));
    }
    Value::Object(res)
}

static KHOA_GHI_TU_XA: Mutex<()> = Mutex::new(());

/// Lưu một module từ xa vào `tu_xa.json` và bí mật tương ứng vào `bi_mat/<id>.json`.
pub fn luu_tu_xa(
    cau_hinh: &CauHinh,
    mut ban_ghi: Map<String, Value>,
    api_key: Option<&str>,
    header_them: Option<&BTreeMap<String, String>>,
) -> Result<Map<String, Value>, String> {
    let id = ban_ghi
        .get("id")
        .and_then(Value::as_str)
        .filter(|s| id_module_hop_le(s))
        .ok_or_else(|| "Mã module từ xa không hợp lệ".to_string())?
        .to_string();
    let _khoa = KHOA_GHI_TU_XA.lock().map_err(|_| "Lỗi khoá ghi module từ xa".to_string())?;
    let mut ds = doc_tu_xa_json(&cau_hinh.data_dir)?;
    let cai_luc = ban_ghi
        .get("cai_luc")
        .and_then(Value::as_str)
        .map(str::to_string)
        .or_else(|| {
            ds.iter()
                .find(|m| m.get("id").and_then(Value::as_str) == Some(id.as_str()))
                .and_then(|m| m.get("cai_luc").and_then(Value::as_str))
                .map(str::to_string)
        })
        .unwrap_or_else(|| ghi_iso_utc_secs(unix_now_secs()));
    ban_ghi.insert("cai_luc".to_string(), Value::String(cai_luc));
    ds.retain(|m| m.get("id").and_then(Value::as_str) != Some(id.as_str()));
    ds.push(Value::Object(ban_ghi.clone()));

    let mut bm = Map::new();
    if let Some(k) = api_key.map(str::trim).filter(|s| !s.is_empty()) {
        bm.insert("api_key".to_string(), Value::String(k.to_string()));
    }
    if let Some(ht) = header_them
        && !ht.is_empty()
    {
        let mut h_obj = Map::new();
        for (k, v) in ht {
            h_obj.insert(k.clone(), Value::String(v.clone()));
        }
        bm.insert("header_them".to_string(), Value::Object(h_obj));
    }
    let goc = &cau_hinh.data_dir;
    let rel = format!("bi_mat/{id}.json");
    let tep = duong_an_toan_trong_goc(goc, &rel)?;
    let du_phong = duong_an_toan_trong_goc(goc, &format!("bi_mat/{id}.cu"))?;
    // Giữ bản cũ bằng cách chép sang .cu: tệp chính còn nguyên cho
    // người đọc không giữ khoá ghi, tới khi tệp mới thay nó nguyên tử.
    // Lỗi dọn bản dự phòng sót không bị bỏ qua.
    let co_cu = match fs::symlink_metadata(&tep) {
        Ok(m) if m.is_file() => {
            if let Err(e) = fs::remove_file(&du_phong)
                && e.kind() != ErrorKind::NotFound
            {
                return Err(format!("Không dọn được bản dự phòng bí mật cũ: {e}"));
            }
            if let Err(e) = fs::copy(&tep, &du_phong) {
                let _ = fs::remove_file(&du_phong);
                return Err(format!("Không giữ được tệp bí mật cũ: {e}"));
            }
            true
        }
        Ok(_) => return Err("Tệp bí mật của module phải là tệp thường".to_string()),
        Err(e) if e.kind() == ErrorKind::NotFound => false,
        Err(e) => return Err(format!("Không kiểm tra được tệp bí mật: {e}")),
    };
    let co_bm = !bm.is_empty();
    // Hoàn tác: có bản cũ thì đổi tên .cu đè lên tệp chính; chưa có
    // bản cũ thì xoá tệp vừa ghi.
    let hoan_tac = |goc: &Path| -> Result<(), String> {
        if co_cu {
            fs::rename(&du_phong, &tep)
                .map_err(|loi| format!("Không khôi phục được tệp bí mật: {loi}"))
        } else {
            xoa_tep_an_toan(goc, &rel).map(|_| ())
        }
    };
    // Luôn ghi tệp bí mật, kể cả đối tượng rỗng, rồi mới ghi công khai.
    if let Err(e) = ghi_tep_bi_mat_json(cau_hinh, &rel, &Value::Object(bm)) {
        hoan_tac(goc)?;
        return Err(e);
    }
    if let Err(e) = ghi_tep_cong_khai_json(goc, "tu_xa.json", &json!({ "modules": ds })) {
        hoan_tac(goc)?;
        return Err(e);
    }
    // Bí mật rỗng: xoá tệp sau khi phần công khai đã lưu xong.
    if !co_bm {
        xoa_tep_an_toan(goc, &rel)?;
    }
    // Đã lưu xong cả hai phần: dọn bản dự phòng chứa khoá cũ, lỗi dọn
    // phải báo ra để lượt lưu sau dọn lại, không báo thành công giả.
    // Dọn .cu bất kể co_cu: lượt trước có thể đã xoá .json rồi hỏng
    // ở bước dọn, lượt thử lại vẫn phải dọn nốt bản dự phòng sót.
    match fs::remove_file(&du_phong) {
        Ok(()) => {}
        Err(e) if e.kind() == ErrorKind::NotFound => {}
        Err(e) => {
            return Err(format!(
                "Đã lưu cấu hình nhưng chưa dọn được bản dự phòng bí mật cũ: {e}"
            ));
        }
    }
    // Lưu thành công thì dấu chờ xoá cũ cùng id không còn hiệu lực.
    xoa_tep_an_toan(goc, &format!("bi_mat/{id}.xoa-cho.json"))?;
    Ok(ban_ghi)
}

/// Còn dấu chờ xoá của module từ xa hay không (chỉ xem, không dọn),
/// để gỡ model cài đặt trước rồi mới gọi `xoa_tu_xa` đúng một lần.
pub fn co_dau_cho_xoa_tu_xa(data_dir: &Path, id: &str) -> Result<bool, String> {
    if !id_module_hop_le(id) {
        return Err("Mã module không hợp lệ".to_string());
    }
    let tep = duong_an_toan_trong_goc(data_dir, &format!("bi_mat/{id}.xoa-cho.json"))?;
    match fs::symlink_metadata(&tep) {
        Ok(_) => Ok(true),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(false),
        Err(e) => Err(format!("Không kiểm tra được dấu chờ xoá: {e}")),
    }
}

/// Xoá một module từ xa khỏi `tu_xa.json` và `bi_mat/<id>.json`.
pub fn xoa_tu_xa(data_dir: &Path, id: &str) -> Result<bool, String> {
    if !id_module_hop_le(id) {
        return Err("Mã module không hợp lệ".to_string());
    }
    let _khoa = KHOA_GHI_TU_XA.lock().map_err(|_| "Lỗi khoá ghi module từ xa".to_string())?;
    let mut ds = doc_tu_xa_json(data_dir)?;
    let truoc = ds.len();
    ds.retain(|m| m.get("id").and_then(Value::as_str) != Some(id));
    let xoa_ban_ghi = ds.len() != truoc;
    // Dấu rỗng riêng chứng minh bí mật sót thuộc lượt xoá module từ xa;
    // không dùng chính tệp bí mật làm dấu, kẻo tệp hỏng chặn cả việc chốt
    // xoá công khai. Không dấu thì không đụng bí mật cục bộ cùng dạng tên.
    let cho_xoa = format!("bi_mat/{id}.xoa-cho.json");
    let tep_cho = duong_an_toan_trong_goc(data_dir, &cho_xoa)?;
    // Dọn đúng thứ tự, lỗi ở bước nào giữ dấu để xoá lại thử tiếp.
    let don = || -> Result<(), String> {
        xoa_tep_an_toan(data_dir, &format!("bi_mat/{id}.cu"))?;
        xoa_tep_an_toan(data_dir, &format!("bi_mat/{id}.json"))?;
        xoa_tep_an_toan(data_dir, &cho_xoa)?;
        Ok(())
    };
    if !xoa_ban_ghi {
        return match fs::symlink_metadata(&tep_cho) {
            Ok(_) => {
                don()?;
                Ok(true)
            }
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(false),
            Err(e) => Err(format!("Không kiểm tra được dấu chờ xoá: {e}")),
        };
    }
    if let Some(cha) = tep_cho.parent() {
        fs::create_dir_all(cha)
            .map_err(|e| format!("Không tạo được thư mục bí mật: {e}"))?;
    }
    let vua_tao_dau = match fs::OpenOptions::new().write(true).create_new(true).open(&tep_cho) {
        Ok(_) => true,
        Err(e) if e.kind() == ErrorKind::AlreadyExists => false,
        Err(e) => return Err(format!("Không tạo được dấu chờ xoá: {e}")),
    };
    if let Err(e) = ghi_tep_cong_khai_json(data_dir, "tu_xa.json", &json!({ "modules": ds })) {
        if vua_tao_dau {
            let _ = fs::remove_file(&tep_cho);
        }
        return Err(e);
    }
    don()?;
    Ok(true)
}

/// Bật/tắt một module từ xa trong `tu_xa.json`.
pub fn dat_bat_tu_xa(
    cau_hinh: &CauHinh,
    id: &str,
    bat: bool,
    _bo_giai_ma: &dyn BoGiaiMaKhoa,
) -> Result<Option<()>, String> {
    if !id_module_hop_le(id) {
        return Err("Mã module không hợp lệ".to_string());
    }
    let _khoa = KHOA_GHI_TU_XA.lock().map_err(|_| "Lỗi khoá ghi module từ xa".to_string())?;
    let mut ds = doc_tu_xa_json(&cau_hinh.data_dir)?;
    let Some(muc) = ds
        .iter_mut()
        .find(|m| m.get("id").and_then(Value::as_str) == Some(id))
        .and_then(Value::as_object_mut)
    else {
        return Ok(None);
    };
    muc.insert("bat".to_string(), Value::Bool(bat));
    ghi_tep_cong_khai_json(&cau_hinh.data_dir, "tu_xa.json", &json!({ "modules": ds }))?;
    Ok(Some(()))
}

// ──────────────────────── model.json / model_so.json / model_bo_sung ────────────────────────

pub fn doc_model_json(data_dir: &Path) -> Result<Map<String, Value>, String> {
    let p = duong_an_toan_trong_goc(data_dir, "model.json")?;
    let raw = match fs::read(&p) {
        Ok(b) => b,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Map::new()),
        Err(e) => return Err(format!("Không đọc được model.json: {e}")),
    };
    let val: Value =
        serde_json::from_slice(&raw).map_err(|e| format!("model.json hỏng định dạng JSON: {e}"))?;
    val.as_object()
        .cloned()
        .ok_or_else(|| "model.json phải là đối tượng JSON".to_string())
}

pub fn luu_model_cai_dat(
    data_dir: &Path,
    mod_id: &str,
    tat: &[String],
    mac_dinh: &BTreeMap<String, String>,
    muc_model: &BTreeMap<String, String>,
    ghi_phien_ban_id: bool,
) -> Result<(), String> {
    let mut root = doc_model_json(data_dir)?;
    // Giữ các khoá khác đã có trong mục của module.
    let mut muc = root.get(mod_id).and_then(Value::as_object).cloned().unwrap_or_default();
    // Không bỏ dấu đã có khi model tạm vắng.
    if ghi_phien_ban_id {
        muc.insert("phien_ban_id".to_string(), json!(2));
    }
    muc.insert("tat".to_string(), json!(tat));
    muc.insert("mac_dinh".to_string(), json!(mac_dinh));
    if !muc_model.is_empty() {
        muc.insert("muc".to_string(), json!(muc_model));
    }
    root.insert(mod_id.to_string(), Value::Object(muc));
    ghi_tep_cong_khai_json(data_dir, "model.json", &Value::Object(root))
}

pub fn xoa_model_cai_dat(data_dir: &Path, mod_id: &str) -> Result<(), String> {
    let mut root = doc_model_json(data_dir)?;
    if root.remove(mod_id).is_some() {
        ghi_tep_cong_khai_json(data_dir, "model.json", &Value::Object(root))?;
    }
    Ok(())
}

/// Gỡ model cài đặt rồi cấu hình module. Bước sau hỏng thì trả `model.json` về như cũ, để lần gỡ hỏng không làm mất gì.
pub fn xoa_cau_hinh_va_model(data_dir: &Path, id: &str) -> Result<(), String> {
    let loi_model = |e| format!("Không xoá được cấu hình model: {e}");
    let cu = doc_model_json(data_dir).map_err(loi_model)?;
    xoa_model_cai_dat(data_dir, id).map_err(loi_model)?;
    if let Err(e) = xoa_cau_hinh_module(data_dir, id) {
        if cu.contains_key(id)
            && let Err(loi) = ghi_tep_cong_khai_json(data_dir, "model.json", &Value::Object(cu))
        {
            tracing::error!(module = %id, %loi, "gỡ module hỏng và không trả lại được cấu hình model");
        }
        return Err(e);
    }
    Ok(())
}

pub fn doc_model_so_json_chat(data_dir: &Path) -> Result<Value, String> {
    let p = duong_an_toan_trong_goc(data_dir, "model_so.json")?;
    let raw = match fs::read(&p) {
        Ok(b) => b,
        Err(e) if e.kind() == ErrorKind::NotFound => {
            return Ok(json!({ "phien": 1, "chay_cuoi": Value::Null, "modules": {} }));
        }
        Err(e) => return Err(format!("Không đọc được model_so.json: {e}")),
    };
    let val: Value = serde_json::from_slice(&raw)
        .map_err(|e| format!("model_so.json hỏng định dạng JSON: {e}"))?;
    if !val.is_object() {
        return Err("model_so.json phải là đối tượng JSON".to_string());
    }
    Ok(val)
}

pub fn doc_model_so_json(data_dir: &Path) -> Value {
    doc_model_so_json_chat(data_dir)
        .unwrap_or_else(|_| json!({ "phien": 1, "chay_cuoi": Value::Null, "modules": {} }))
}

/// Cập nhật `model_so.json` (0600) cho một module sau khi làm mới danh sách model.
/// Trả `(moi, khong_con)`.
pub fn cap_nhat_model_so_module(
    data_dir: &Path,
    mod_id: &str,
    ds_model: &[(String, Option<String>)],
) -> Result<(Vec<String>, Vec<String>), String> {
    let mut root = doc_model_so_json_chat(data_dir)?
        .as_object()
        .cloned()
        .unwrap_or_default();
    let now_iso = ghi_iso_utc_secs(unix_now_secs());
    let mut mods = root
        .get("modules")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    let cu = mods
        .get(mod_id)
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    let mut moi_map = Map::new();
    let mut thay = BTreeSet::new();
    let mut them_moi = Vec::new();
    let mut khong_con = Vec::new();

    for (mid, nhan) in ds_model {
        if !thay.insert(mid.clone()) {
            continue;
        }
        if let Some(muc_cu) = cu.get(mid).and_then(Value::as_object) {
            let mut m = muc_cu.clone();
            if let Some(n) = nhan {
                m.insert("nhan".to_string(), Value::String(n.clone()));
            }
            m.insert("thay_cuoi".to_string(), Value::String(now_iso.clone()));
            m.insert("vang".to_string(), json!(0_u64));
            m.insert("con".to_string(), Value::Bool(true));
            moi_map.insert(mid.clone(), Value::Object(m));
        } else {
            if them_moi.len() < 50 {
                them_moi.push(mid.clone());
            }
            moi_map.insert(
                mid.clone(),
                json!({
                    "nhan": nhan,
                    "thay_dau": now_iso,
                    "thay_cuoi": now_iso,
                    "vang": 0_u64,
                    "con": true,
                }),
            );
        }
    }

    for (mid, info_v) in &cu {
        if thay.contains(mid) {
            continue;
        }
        let mut m = info_v.as_object().cloned().unwrap_or_default();
        let vang_cu = m.get("vang").and_then(Value::as_u64).unwrap_or(0_u64);
        let con_cu = m.get("con").and_then(Value::as_bool).unwrap_or(true);
        let vang_moi = vang_cu.saturating_add(1_u64);
        let con_moi = vang_moi < 2_u64;
        if con_cu && !con_moi && khong_con.len() < 50 {
            khong_con.push(mid.clone());
        }
        m.insert("vang".to_string(), json!(vang_moi));
        m.insert("con".to_string(), Value::Bool(con_moi));
        moi_map.insert(mid.clone(), Value::Object(m));
    }

    mods.insert(mod_id.to_string(), Value::Object(moi_map));
    root.insert("phien".to_string(), json!(1_u64));
    root.insert("chay_cuoi".to_string(), Value::String(now_iso));
    root.insert("modules".to_string(), Value::Object(mods));

    let p = duong_an_toan_trong_goc(data_dir, "model_so.json")?;
    let raw = serde_json::to_vec(&Value::Object(root))
        .map_err(|e| format!("Không tuần tự hoá được model_so.json: {e}"))?;
    crate::kho::ghi_nguyen_tu_quyen(&p, &raw, 0o600)
        .map_err(|e| format!("Không ghi được model_so.json: {e}"))?;
    Ok((them_moi, khong_con))
}

/// Lỗi lưu model bổ sung: yêu cầu sai (400) tách khỏi lỗi kho (500).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LoiModelBoSung {
    YeuCau(String),
    Kho(String),
}

impl std::fmt::Display for LoiModelBoSung {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::YeuCau(m) | Self::Kho(m) => f.write_str(m),
        }
    }
}

// Lỗi còn lại từ tầng kho (đọc/ghi tệp) đều là lỗi kho.
impl From<String> for LoiModelBoSung {
    fn from(m: String) -> Self {
        Self::Kho(m)
    }
}

/// Đọc chặt `model_bo_sung/<id>.json` (chỉ thiếu tệp mới trả rỗng; hỏng định dạng hoặc lỗi đọc trả `Err`).
pub fn doc_model_bo_sung(data_dir: &Path, id: &str) -> Result<Vec<Value>, String> {
    if !id_module_hop_le(id) {
        return Err("Mã module không hợp lệ".to_string());
    }
    let rel = format!("model_bo_sung/{id}.json");
    let p = duong_an_toan_trong_goc(data_dir, &rel)?;
    let raw = match fs::read(&p) {
        Ok(b) => b,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(format!("Không đọc được {rel}: {e}")),
    };
    let val: Value = serde_json::from_slice(&raw)
        .map_err(|_| format!("{rel} hỏng định dạng JSON"))?;
    let arr = val
        .as_object()
        .and_then(|o| o.get("models"))
        .and_then(Value::as_array)
        .cloned()
        .ok_or_else(|| format!("{rel} cần dạng {{\"models\": [...]}}"))?;
    // Kiểm từng phần tử cùng luật với lúc ghi: tệp đã lưu sai cấu trúc
    // thì báo lỗi kho, không âm thầm bỏ phần tử và không cho ghi đè.
    if arr.len() > TOI_DA_MODEL_BO_SUNG {
        return Err(format!("{rel} có quá {TOI_DA_MODEL_BO_SUNG} model bổ sung"));
    }
    let mut da_thay = BTreeSet::new();
    for (i, muc) in arr.iter().enumerate() {
        let Some(mo) = muc.as_object() else {
            return Err(format!("{rel}: models[{i}] phải là đối tượng"));
        };
        if !mo.keys().all(|k| k == "id" || k == "nhan") {
            return Err(format!("{rel}: models[{i}] chỉ được chứa «id» và «nhan»"));
        }
        let Some(mid) = mo.get("id").and_then(Value::as_str).map(str::trim) else {
            return Err(format!("{rel}: models[{i}].id phải là chuỗi"));
        };
        if mid.is_empty() || mid.chars().count() > 128 || mid.chars().any(char::is_control) {
            return Err(format!("{rel}: models[{i}].id không hợp lệ (1..128 ký tự in được)"));
        }
        if !da_thay.insert(mid.to_string()) {
            return Err(format!("{rel}: models[{i}].id bị trùng: {mid}"));
        }
        if let Some(nhan_v) = mo.get("nhan")
            && !nhan_v.is_null()
        {
            let Some(nhan) = nhan_v.as_str().map(str::trim) else {
                return Err(format!("{rel}: models[{i}].nhan phải là chuỗi"));
            };
            if nhan.chars().count() > 80 || nhan.chars().any(char::is_control) {
                return Err(format!("{rel}: models[{i}].nhan không hợp lệ (tối đa 80 ký tự)"));
            }
        }
    }
    Ok(arr)
}

pub use self::doc_model_bo_sung as doc_model_bo_sung_chat;

pub fn kiem_va_luu_model_bo_sung(
    data_dir: &Path,
    id: &str,
    than: &Value,
) -> Result<Vec<Value>, LoiModelBoSung> {
    if !id_module_hop_le(id) {
        return Err(LoiModelBoSung::YeuCau("Mã module không hợp lệ".to_string()));
    }
    let Some(obj) = than.as_object() else {
        return Err(LoiModelBoSung::YeuCau("Thân yêu cầu phải là đối tượng JSON".to_string()));
    };
    if obj.len() != 1 || !obj.contains_key("models") {
        return Err(LoiModelBoSung::YeuCau("Thân yêu cầu chỉ được chứa trường «models»".to_string()));
    }
    let Some(arr) = obj.get("models").and_then(Value::as_array) else {
        return Err(LoiModelBoSung::YeuCau("«models» phải là danh sách".to_string()));
    };
    if arr.len() > TOI_DA_MODEL_BO_SUNG {
        return Err(LoiModelBoSung::YeuCau(format!("Tối đa {TOI_DA_MODEL_BO_SUNG} model bổ sung")));
    }
    let mut da_thay = BTreeSet::new();
    let mut ra = Vec::with_capacity(arr.len());
    for (i, muc) in arr.iter().enumerate() {
        let Some(mo) = muc.as_object() else {
            return Err(LoiModelBoSung::YeuCau(format!("models[{i}] phải là đối tượng")));
        };
        if !mo.keys().all(|k| k == "id" || k == "nhan") {
            return Err(LoiModelBoSung::YeuCau(format!("models[{i}] chỉ được chứa «id» và «nhan»")));
        }
        let Some(mid) = mo.get("id").and_then(Value::as_str).map(str::trim) else {
            return Err(LoiModelBoSung::YeuCau(format!("models[{i}].id phải là chuỗi")));
        };
        let dai = mid.chars().count();
        if dai == 0 || dai > 128 || mid.chars().any(char::is_control) {
            return Err(LoiModelBoSung::YeuCau(format!("models[{i}].id không hợp lệ (1..128 ký tự in được)")));
        }
        if !da_thay.insert(mid.to_string()) {
            return Err(LoiModelBoSung::YeuCau(format!("models[{i}].id bị trùng: {mid}")));
        }
        let mut sach = Map::new();
        sach.insert("id".to_string(), Value::String(mid.to_string()));
        if let Some(nhan_v) = mo.get("nhan")
            && !nhan_v.is_null()
        {
            let Some(nhan) = nhan_v.as_str().map(str::trim) else {
                return Err(LoiModelBoSung::YeuCau(format!("models[{i}].nhan phải là chuỗi")));
            };
            if nhan.chars().count() > 80 || nhan.chars().any(char::is_control) {
                return Err(LoiModelBoSung::YeuCau(format!("models[{i}].nhan không hợp lệ (tối đa 80 ký tự)")));
            }
            if !nhan.is_empty() {
                sach.insert("nhan".to_string(), Value::String(nhan.to_string()));
            }
        }
        ra.push(Value::Object(sach));
    }

    doc_model_bo_sung_chat(data_dir, id)?;
    let rel = format!("model_bo_sung/{id}.json");
    let p = duong_an_toan_trong_goc(data_dir, &rel)?;
    let raw = serde_json::to_vec(&json!({ "models": ra }))
        .map_err(|e| format!("Không tuần tự hoá được model bổ sung: {e}"))?;
    crate::kho::ghi_nguyen_tu_quyen(&p, &raw, 0o600)
        .map_err(|e| format!("Không ghi được {rel}: {e}"))?;
    Ok(ra)
}

// ──────────────────────── cho_duyet_quyen.json ────────────────────────

pub fn doc_tat_ca_cho_duyet(data_dir: &Path) -> Result<Map<String, Value>, String> {
    let p = duong_an_toan_trong_goc(data_dir, "cho_duyet_quyen.json")?;
    let raw = match fs::read(&p) {
        Ok(b) => b,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Map::new()),
        Err(e) => return Err(format!("Không đọc được cho_duyet_quyen.json: {e}")),
    };
    let val: Value = serde_json::from_slice(&raw)
        .map_err(|e| format!("cho_duyet_quyen.json hỏng định dạng JSON: {e}"))?;
    val.as_object()
        .cloned()
        .ok_or_else(|| "cho_duyet_quyen.json phải là đối tượng JSON".to_string())
}

pub fn doc_cho_duyet(data_dir: &Path, id: &str) -> Result<Option<Value>, String> {
    let map = doc_tat_ca_cho_duyet(data_dir)?;
    Ok(map.get(id).cloned())
}

pub fn luu_cho_duyet(data_dir: &Path, id: &str, muc: Value) -> Result<(), String> {
    let mut map = doc_tat_ca_cho_duyet(data_dir)?;
    map.insert(id.to_string(), muc);
    let p = duong_an_toan_trong_goc(data_dir, "cho_duyet_quyen.json")?;
    let raw = serde_json::to_vec(&Value::Object(map))
        .map_err(|e| format!("Không tuần tự hoá được cho_duyet_quyen.json: {e}"))?;
    crate::kho::ghi_nguyen_tu_quyen(&p, &raw, 0o600)
        .map_err(|e| format!("Không ghi được cho_duyet_quyen.json: {e}"))
}

pub fn xoa_cho_duyet(data_dir: &Path, id: &str) -> Result<(), String> {
    let mut map = doc_tat_ca_cho_duyet(data_dir)?;
    if map.remove(id).is_some() {
        let p = duong_an_toan_trong_goc(data_dir, "cho_duyet_quyen.json")?;
        let raw = serde_json::to_vec(&Value::Object(map))
            .map_err(|e| format!("Không tuần tự hoá được cho_duyet_quyen.json: {e}"))?;
        crate::kho::ghi_nguyen_tu_quyen(&p, &raw, 0o600)
            .map_err(|e| format!("Không ghi được cho_duyet_quyen.json: {e}"))?;
    }
    Ok(())
}

pub fn thu_muc_cho_duyet(data_dir: &Path, id: &str) -> Result<PathBuf, String> {
    if !id_module_hop_le(id) {
        return Err("Mã module không hợp lệ".to_string());
    }
    duong_an_toan_trong_goc(data_dir, &format!("modules/.cho-duyet-{id}"))
}

// ──────────────────────── Thống kê phiên (chỉ-đọc) ────────────────────────

pub fn thong_ke_phien(cau_hinh: &CauHinh, bo_giai_ma: &dyn BoGiaiMaKhoa) -> Value {
    // Chỉ thư mục chưa có mới là «chưa có phiên nào»; lỗi truy cập phải báo ra,
    // không giả lập tổng bằng 0.
    let loi_kho = |loi: &str| {
        json!({
            "tong": 0_u64,
            "can_dang_nhap": 0_u64,
            "loi": loi,
            "chi_tiet": "Không đọc được kho phiên.",
        })
    };
    let goc_phien = match duong_an_toan_trong_goc(&cau_hinh.data_dir, "bi_mat/phien") {
        Ok(p) => p,
        Err(_) => return loi_kho("khong_doc_duoc"),
    };
    let mods = match fs::read_dir(&goc_phien) {
        Ok(m) => m,
        Err(e) if e.kind() == ErrorKind::NotFound => {
            return json!({ "tong": 0_u64, "can_dang_nhap": 0_u64 });
        }
        Err(_) => return loi_kho("khong_doc_duoc"),
    };
    let now = unix_now_secs();
    let mut tong = 0_u64;
    let mut can_dang_nhap = 0_u64;
    // Đếm riêng hai loại lỗi, không phụ thuộc thứ tự duyệt thư mục.
    let mut loi: Option<(&str, String)> = None;
    let mut loi_duyet = 0_u64;
    let mut loi_tep = 0_u64;
    let mut ghi_loi = |loi: &mut Option<(&str, String)>, ma: &'static str, _: String| {
        if ma == "khong_doc_duoc" {
            loi_duyet += 1;
        } else {
            loi_tep += 1;
        }
        let ma = if loi_duyet != 0 { "khong_doc_duoc" } else { "khoa_hong" };
        *loi = Some((ma, format!("Lỗi duyệt kho phiên: {loi_duyet}. Tệp phiên không đọc được: {loi_tep}.")));
    };

    for mod_entry in mods {
        let mod_entry = match mod_entry {
            Ok(e) => e,
            Err(_) => {
                ghi_loi(&mut loi, "khong_doc_duoc", "Không đọc được kho phiên.".into());
                continue;
            }
        };
        let ft = match mod_entry.file_type() {
            Ok(ft) => ft,
            Err(_) => {
                ghi_loi(&mut loi, "khong_doc_duoc", "Không đọc được kho phiên.".into());
                continue;
            }
        };
        if !ft.is_dir() || ft.is_symlink() {
            continue;
        }
        let Some(mod_name) = mod_entry.file_name().to_str().map(str::to_string) else {
            ghi_loi(&mut loi, "khong_doc_duoc", "Không đọc được kho phiên.".into());
            continue;
        };
        let files = match fs::read_dir(mod_entry.path()) {
            Ok(f) => f,
            Err(_) => {
                ghi_loi(&mut loi, "khong_doc_duoc", "Không đọc được kho phiên.".into());
                continue;
            }
        };
        for f_entry in files {
            let f_entry = match f_entry {
                Ok(e) => e,
                Err(_) => {
                    ghi_loi(&mut loi, "khong_doc_duoc", "Không đọc được kho phiên.".into());
                    continue;
                }
            };
            let fft = match f_entry.file_type() {
                Ok(ft) => ft,
                Err(_) => {
                    ghi_loi(&mut loi, "khong_doc_duoc", "Không đọc được kho phiên.".into());
                    continue;
                }
            };
            if !fft.is_file() || fft.is_symlink() {
                continue;
            }
            let Some(fname) = f_entry.file_name().to_str().map(str::to_string) else {
                ghi_loi(&mut loi, "khong_doc_duoc", "Không đọc được kho phiên.".into());
                continue;
            };
            if !fname.ends_with(".json") {
                continue;
            }
            let rel = format!("bi_mat/phien/{mod_name}/{fname}");
            let data = match doc_tep_bi_mat_rel_json(cau_hinh, &rel, bo_giai_ma) {
                Ok(Some(v)) => v,
                Ok(None) => continue,
                Err(e) => {
                    ghi_loi(&mut loi, "khoa_hong", e);
                    continue;
                }
            };
            tong = tong.saturating_add(1_u64);
            let trang_thai = data
                .get("trang_thai")
                .and_then(Value::as_str)
                .unwrap_or("");
            let het_han = data
                .get("het_han")
                .and_then(Value::as_str)
                .is_some_and(|s| parse_iso_utc_secs(s).is_some_and(|t| t <= now));
            if trang_thai == "can_dang_nhap" || het_han {
                can_dang_nhap = can_dang_nhap.saturating_add(1_u64);
            }
        }
    }

    let mut kq = json!({ "tong": tong, "can_dang_nhap": can_dang_nhap });
    if let Some((ma, chi_tiet)) = loi {
        kq["loi"] = json!(ma);
        kq["chi_tiet"] = json!(chi_tiet);
    }
    kq
}

// ──────────────────────── Đồ thị & kế hoạch phụ thuộc ────────────────────────

fn bang_phu_thuoc(
    catalog: &BTreeMap<String, MucCatalogDayDu>,
    git_modules: &[Value],
) -> BTreeMap<String, (String, Vec<String>, bool, String)> {
    // id -> (ten, can_module, da_cai, loai)
    let mut map: BTreeMap<String, (String, Vec<String>, bool, String)> = BTreeMap::new();
    for m in git_modules {
        let Some(o) = m.as_object() else {
            continue;
        };
        let Some(id) = o.get("id").and_then(Value::as_str) else {
            continue;
        };
        let ten = o
            .get("ten")
            .and_then(Value::as_str)
            .unwrap_or(id)
            .to_string();
        let can = o
            .get("can_module")
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(Value::as_str)
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default();
        let loai = o
            .get("loai")
            .and_then(Value::as_str)
            .unwrap_or("khac")
            .to_string();
        map.insert(id.to_string(), (ten, can, false, loai));
    }
    for (id, muc) in catalog {
        let ten = muc
            .manifest
            .get("ten")
            .and_then(Value::as_str)
            .unwrap_or(id)
            .to_string();
        let can = muc
            .manifest
            .get("can_module")
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(Value::as_str)
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default();
        let loai = muc
            .manifest
            .get("loai")
            .and_then(Value::as_str)
            .unwrap_or("khac")
            .to_string();
        map.insert(id.clone(), (ten, can, true, loai));
    }
    map
}

fn topo_dfs(
    nut: &str,
    map: &BTreeMap<String, (String, Vec<String>, bool, String)>,
    trang_thai: &mut BTreeMap<String, u8>,
    thu_tu: &mut Vec<String>,
    do_sau: usize,
) -> Result<(), String> {
    if do_sau > 128 {
        return Err(format!("Chuỗi phụ thuộc quá sâu tại module «{nut}»"));
    }
    if let Some(&st) = trang_thai.get(nut) {
        if st == 1 {
            return Err(format!("Phát hiện vòng phụ thuộc tại module «{nut}»"));
        }
        return Ok(());
    }
    trang_thai.insert(nut.to_string(), 1);
    if let Some((_, can, _, _)) = map.get(nut) {
        for dep in can {
            topo_dfs(dep, map, trang_thai, thu_tu, do_sau + 1)?;
        }
    }
    trang_thai.insert(nut.to_string(), 2);
    thu_tu.push(nut.to_string());
    Ok(())
}

/// Dựng đồ thị phụ thuộc (khớp `GET /api/modules/do-thi-phu-thuoc`).
pub fn do_thi_phu_thuoc(
    catalog: &BTreeMap<String, MucCatalogDayDu>,
    git_modules: &[Value],
) -> Result<Value, LoiApi> {
    let map = bang_phu_thuoc(catalog, git_modules);
    let mut nut = Vec::new();
    let mut canh = Vec::new();
    for (id, (ten, can, da_cai, loai)) in &map {
        nut.push(json!({
            "id": id,
            "ten": ten,
            "da_cai": da_cai,
            "loai": loai,
        }));
        for dep in can {
            canh.push(json!({ "tu": id, "den": dep }));
        }
    }
    let mut trang_thai = BTreeMap::new();
    let mut thu_tu = Vec::new();
    for id in map.keys() {
        if let Err(msg) = topo_dfs(id, &map, &mut trang_thai, &mut thu_tu, 0) {
            return Err(LoiApi::new(
                409_u16,
                msg,
                Some("invalid_request_error"),
                Some("vong_phu_thuoc"),
            ));
        }
    }
    Ok(json!({
        "nut": nut,
        "canh": canh,
        "thu_tu_goi_y": thu_tu,
    }))
}

/// Tính kế hoạch cài phụ thuộc còn thiếu cho `id` (khớp `GET /api/modules/{id}/ke-hoach-cai`).
pub fn ke_hoach_cai(
    id: &str,
    catalog: &BTreeMap<String, MucCatalogDayDu>,
    git_modules: &[Value],
) -> Result<Value, LoiApi> {
    let map = bang_phu_thuoc(catalog, git_modules);
    if !map.contains_key(id) {
        return Err(LoiApi::new(
            404_u16,
            format!("Không tìm thấy module «{id}»"),
            Some("not_found_error"),
            Some("not_found"),
        ));
    }
    let mut trang_thai = BTreeMap::new();
    let mut thu_tu = Vec::new();
    if let Err(msg) = topo_dfs(id, &map, &mut trang_thai, &mut thu_tu, 0) {
        return Err(LoiApi::new(
            409_u16,
            msg,
            Some("invalid_request_error"),
            Some("vong_phu_thuoc"),
        ));
    }
    let ke_hoach: Vec<String> = thu_tu
        .into_iter()
        .filter(|dep| {
            dep != id && !catalog.contains_key(dep)
        })
        .collect();
    // Đồ thị vẫn vẽ được cạnh tới module lạ, nhưng kế hoạch cài thì không thể gồm thứ không nguồn nào có.
    if let Some(thieu) = ke_hoach.iter().find(|dep| !map.contains_key(*dep)) {
        return Err(LoiApi::new(
            409_u16,
            format!("Module «{id}» cần module «{thieu}» nhưng không nguồn nào có module này."),
            Some("invalid_request_error"),
            Some("thieu_phu_thuoc"),
        ));
    }
    let da_du = ke_hoach.is_empty();
    Ok(json!({
        "id": id,
        "ke_hoach": ke_hoach,
        "da_du": da_du,
    }))
}

#[cfg(test)]
mod kiem_ke_hoach_cai {
    use super::*;

    #[test]
    fn phu_thuoc_khong_nguon_nao_co_thi_bao_ro_thieu_gi() {
        let git = [
            json!({"id": "mod-a", "can_module": ["mod-b"]}),
            json!({"id": "mod-b", "can_module": []}),
            json!({"id": "mod-c", "can_module": ["mod-la"]}),
        ];
        let kq = ke_hoach_cai("mod-a", &BTreeMap::new(), &git).expect("đủ nguồn");
        assert_eq!(kq["ke_hoach"], json!(["mod-b"]));
        let loi = ke_hoach_cai("mod-c", &BTreeMap::new(), &git).expect_err("mod-la không có ở đâu");
        assert_eq!((loi.ma, loi.code.as_deref()), (409, Some("thieu_phu_thuoc")));
        assert!(loi.thong_diep.contains("mod-la"));
    }
}
