//! Cổng tin vào chung của lõi, sổ phân quyền `<DATA>/kenh_vao.json` và lệnh điều khiển tích hợp.
//!
//! Tuyến quản trị `/api/kenh-vao/*` yêu cầu quyền quản trị (`can_quan_tri`) và gắn
//! `Cache-Control: no-store`. Nhật ký kênh `kenh_vao` băm `nguoi_gui` thành 12 ký tự hex
//! SHA-256, không bao giờ ghi nội dung tin, đối số, tên tự khai hay ID thô.

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::fs;
use std::io::ErrorKind;
use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

use axum::Router;
use axum::extract::{Path, Request, State};
use axum::response::Response;
use axum::routing::{delete, get};
use serde_json::{Map, Value, json};

use crate::AppState;
use crate::crypto::sha256_hex;
use crate::kho::{duong_an_toan_trong_goc, nap_snapshot_va_model};
use crate::loi::LoiApi;
use crate::module_rust::{CauTraLoi, TinRieng};
use crate::quyen::{self, Quyen};
use crate::quan_tri::gui_ra;
use crate::quan_tri::so_thiet_bi;
use crate::quan_tri::thong_bao;
use crate::quan_tri::tien_ich::{
    bo_dau, doc_than_json_mac_dinh, env_usize, ghi_nguyen_tu_quyen, json_no_store, loi_no_store,
    percent_decode_path,
};
use crate::thoi_gian::{ghi_iso_utc_secs, unix_now_secs};
use crate::xac_thuc_web::can_quan_tri;

const TEN_TEP_SO: &str = "kenh_vao.json";
const TTL_PHAT_LAI: Duration = Duration::from_secs(600);
const TRAN_PHAT_LAI: usize = 10_000;
const TRAN_NGUOI_LA: usize = 200;
const TRAN_VAN_BAN: usize = 4_000;
const TRAN_TRA_LOI: usize = 1_000;
/// Câu trả lời của trợ lý; kênh tự tách thành nhiều tin.
const TRAN_TRO_LY: usize = 9_000;
/// Lâu hơn mức này mà chưa có câu trả lời thì báo cho người nhắn biết là đang làm.
const BAO_DANG_LAM: Duration = Duration::from_secs(12);
/// Cổng gửi ra đang đầy thì câu trả lời chờ tới lượt tối đa chừng này: trả lời lệnh còn giữ webhook hay vòng hỏi tin nên chờ ngắn; câu
/// của trợ lý chạy ở nền nên chờ được lâu.
const CHO_TRA_LOI: Duration = Duration::from_secs(5);
const CHO_TRA_LOI_NEN: Duration = Duration::from_secs(180);
const TRAN_BAO_NGUOI_LA: usize = 5;
const CUA_SO_BAO_NGUOI_LA: Duration = Duration::from_secs(600);
const CUA_SO_HAN_DONG: Duration = Duration::from_secs(60);

#[derive(Debug, Clone)]
struct ThongTinLenh {
    ten: String,
    mo_ta: String,
    vai_toi_thieu: String,
}

#[derive(Debug, Clone)]
struct BanGhiNguoiLa {
    module: String,
    nguoi_id: String,
    ten_tu_khai: Option<String>,
    so_lan: u64,
    lan_cuoi: String,
    lan_cuoi_moc: Instant,
}

#[derive(Default)]
struct BoDemKenhVao {
    nhan: u64,
    trung: u64,
    vuot_han: u64,
    tu_choi: u64,
    lenh_chay: u64,
}

#[derive(Default)]
struct BoNhoKenhVao {
    da_thay: HashMap<(String, String), Instant>,
    thu_tu_thay: VecDeque<(String, String)>,
    han_dong_nguoi: HashMap<(String, String), VecDeque<Instant>>,
    han_dong_module: HashMap<String, VecDeque<Instant>>,
    han_dong_la_module: HashMap<String, VecDeque<Instant>>,
    nguoi_la: HashMap<(String, String), BanGhiNguoiLa>,
    da_bao_nguoi_la: HashSet<(String, String)>,
    lan_bao_nguoi_la: VecDeque<Instant>,
    dem: BoDemKenhVao,
}

/// Trạng thái cổng kênh vào (khoá ghi tệp, bộ nhớ chống trùng/hạn dòng/người lạ, bảng lệnh).
pub struct TrangThaiKenhVao {
    khoa_ghi: Mutex<()>,
    bo_nho: Mutex<BoNhoKenhVao>,
    lenh: Mutex<BTreeMap<String, ThongTinLenh>>,
}

impl Default for TrangThaiKenhVao {
    fn default() -> Self {
        Self::moi()
    }
}

impl TrangThaiKenhVao {
    /// Khởi tạo trạng thái cổng kênh vào kèm 3 lệnh tích hợp (`may-la`, `quen`, `bo-qua`).
    pub fn moi() -> Self {
        let mut bang = BTreeMap::new();
        bang.insert(
            "may-la".to_string(),
            ThongTinLenh {
                ten: "may-la".to_string(),
                mo_ta: "Liệt kê tối đa 10 máy lạ đang chờ".to_string(),
                vai_toi_thieu: "nguoi_dung".to_string(),
            },
        );
        bang.insert(
            "quen".to_string(),
            ThongTinLenh {
                ten: "quen".to_string(),
                mo_ta: "Đánh dấu máy quen: quen <mac>".to_string(),
                vai_toi_thieu: "quan_tri".to_string(),
            },
        );
        bang.insert(
            "bo-qua".to_string(),
            ThongTinLenh {
                ten: "bo-qua".to_string(),
                mo_ta: "Đánh dấu bỏ qua máy: bo-qua <mac>".to_string(),
                vai_toi_thieu: "quan_tri".to_string(),
            },
        );
        Self {
            khoa_ghi: Mutex::new(()),
            bo_nho: Mutex::new(BoNhoKenhVao::default()),
            lenh: Mutex::new(bang),
        }
    }

    /// Xoá bộ nhớ runtime (chống trùng, hạn dòng, người lạ, bộ đếm) — dùng cho kiểm thử.
    pub fn dat_lai_trang_thai(&self) {
        let mut b = giu(&self.bo_nho);
        *b = BoNhoKenhVao::default();
    }
}

fn giu<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

fn cap_bac_vai(vai: &str) -> u8 {
    match vai {
        "quan_tri" => 3,
        "nguoi_dung" => 2,
        "chi_xem" => 1,
        _ => 0,
    }
}

pub(super) fn mau_id_hop_le(s: &str) -> bool {
    let bytes = s.as_bytes();
    if !(2..=41).contains(&bytes.len()) {
        return false;
    }
    let dau = bytes[0];
    if !(dau.is_ascii_lowercase() || dau.is_ascii_digit()) {
        return false;
    }
    bytes[1..]
        .iter()
        .all(|&b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-')
}

pub(super) fn mau_nguoi_gui(s: &str) -> bool {
    let bytes = s.as_bytes();
    if bytes.is_empty() || bytes.len() > 64 {
        return false;
    }
    bytes.iter().all(|&b| {
        b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b':' | b'@' | b'-')
    })
}

fn mau_vai(s: &str) -> bool {
    let bytes = s.as_bytes();
    if bytes.is_empty() || bytes.len() > 32 {
        return false;
    }
    bytes
        .iter()
        .all(|&b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
}

fn lam_sach_van_ban(s: &str) -> String {
    s.chars()
        .filter(|&c| !c.is_control() || matches!(c, '\n' | '\t' | '\r'))
        .collect()
}

fn lam_sach_ten(s: &str) -> Option<String> {
    let loc: String = s.chars().filter(|c| !c.is_control()).collect();
    let t = loc.trim();
    if t.is_empty() {
        return None;
    }
    let cat: String = t.chars().take(60).collect();
    let cuoi = cat.trim();
    if cuoi.is_empty() {
        None
    } else {
        Some(cuoi.to_string())
    }
}

fn han_dong_nguoi_phut() -> usize {
    env_usize("WEB2API_KENH_VAO_NGUOI_PHUT", 20).max(1)
}

fn han_dong_module_phut() -> usize {
    env_usize("WEB2API_KENH_VAO_MODULE_PHUT", 200).max(1)
}

fn han_dong_la_phut() -> usize {
    env_usize("WEB2API_KENH_VAO_LA_PHUT", 60).clamp(1, 10_000)
}

fn bat_bao_nguoi_la() -> bool {
    match std::env::var("WEB2API_KENH_VAO_BAO_NGUOI_LA") {
        Ok(v) => !matches!(
            v.trim().to_ascii_lowercase().as_str(),
            "0" | "false" | "off"
        ),
        Err(_) => true,
    }
}

fn loi_kho_hong() -> LoiApi {
    LoiApi::new(
        503_u16,
        "Kho dữ liệu phân quyền bị hỏng.",
        Some("server_error"),
        Some("kho_loi"),
    )
}

fn duong_dan_so(state: &AppState) -> Result<PathBuf, LoiApi> {
    duong_an_toan_trong_goc(&state.cau_hinh.data_dir, TEN_TEP_SO).map_err(|_| loi_kho_hong())
}

pub(super) fn doc_so_raw(state: &AppState) -> Result<Value, LoiApi> {
    let p = duong_dan_so(state)?;
    let raw = match fs::read(&p) {
        Ok(b) => b,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(json!({ "nguoi": [] })),
        Err(_) => return Err(loi_kho_hong()),
    };
    let val: Value = serde_json::from_slice(&raw).map_err(|_| loi_kho_hong())?;
    if !val
        .as_object()
        .and_then(|o| o.get("nguoi"))
        .is_some_and(Value::is_array)
    {
        return Err(loi_kho_hong());
    }
    Ok(val)
}

fn ghi_so_raw(state: &AppState, so: &Value) -> Result<(), LoiApi> {
    let p = duong_dan_so(state)?;
    let bytes = serde_json::to_vec_pretty(so).map_err(|_| loi_kho_hong())?;
    ghi_nguyen_tu_quyen(&p, &bytes, 0o600).map_err(|_| loi_kho_hong())
}

fn doc_so(state: &AppState) -> Result<Value, LoiApi> {
    let _g = giu(&state.quan_tri.kenh_vao.khoa_ghi);
    doc_so_raw(state)
}

/// Hạn ghi sai kiểu thì coi như đã hết: sổ hỏng không được thành quyền vô hạn.
fn da_het_han(x: &Value) -> bool {
    x.get("het_han").is_some_and(|h| h.as_i64().is_none_or(|h| h <= unix_now_secs()))
}

fn go_quyen(obj: &mut Map<String, Value>) {
    for k in ["quyen", "goi", "het_han"] {
        obj.remove(k);
    }
}

fn tim_nguoi<'a>(so: &'a Value, module: &str, nguoi_id: &str) -> Option<&'a Value> {
    so.get("nguoi")?.as_array()?.iter().find(|x| {
        x.get("module").and_then(Value::as_str) == Some(module)
            && x.get("nguoi_id").and_then(Value::as_str) == Some(nguoi_id)
    })
}

pub(crate) fn tra_vai(state: &AppState, module: &str, nguoi_id: &str) -> Result<String, LoiApi> {
    let so = doc_so(state)?;
    if so.get("nguoi").and_then(Value::as_array).is_none() {
        return Err(loi_kho_hong());
    }
    match tim_nguoi(&so, module, nguoi_id) {
        // Quá hạn thì là người lạ ngay lúc đọc, không đợi việc nền dọn.
        Some(x) if !da_het_han(x) => Ok(x.get("vai").and_then(Value::as_str).unwrap_or("la").to_string()),
        _ => Ok("la".to_string()),
    }
}

/// Quyền theo tab của một người: `None` khi bản ghi không có `quyen` (chạy như cũ),
/// hết hạn, bị chặn, là người lạ hoặc không có bản ghi thì `Some` rỗng.
#[allow(dead_code)] // gói nối quyền vào trợ lý sẽ gọi
pub(crate) fn tra_quyen(state: &AppState, module: &str, nguoi_id: &str) -> Result<Option<Quyen>, LoiApi> {
    let so = doc_so(state)?;
    if so.get("nguoi").and_then(Value::as_array).is_none() {
        return Err(loi_kho_hong());
    }
    let Some(x) = tim_nguoi(&so, module, nguoi_id) else {
        return Ok(Some(Quyen::new()));
    };
    if da_het_han(x) || cap_bac_vai(x.get("vai").and_then(Value::as_str).unwrap_or("la")) == 0 {
        return Ok(Some(Quyen::new()));
    }
    match x.get("quyen") {
        None => Ok(None),
        Some(v) => quyen::doc(v).map(Some).map_err(|_| loi_kho_hong()),
    }
}

fn ghi_nhat_ky(
    state: &AppState,
    module: &str,
    nguoi_gui: &str,
    ten_lenh: &str,
    vai: &str,
    ket_qua: &str,
) {
    let bam_day_du = sha256_hex(nguoi_gui.as_bytes());
    let nguoi_bam = &bam_day_du[..12];
    let muc = if ket_qua == "ok" {
        "thong_tin"
    } else {
        "canh_bao"
    };
    let mut them = BTreeMap::new();
    them.insert("module".to_string(), Value::String(module.to_string()));
    them.insert("nguoi_gui".to_string(), Value::String(nguoi_bam.to_string()));
    them.insert("lenh".to_string(), Value::String(ten_lenh.to_string()));
    them.insert("vai".to_string(), Value::String(vai.to_string()));
    them.insert("ket_qua".to_string(), Value::String(ket_qua.to_string()));
    let tom_tat = format!("Kênh vào {module}: lệnh {ten_lenh} từ {nguoi_bam} ({vai}) -> {ket_qua}");
    state
        .xac_thuc_web
        .ghi_nhat_ky(state, "kenh_vao", muc, &tom_tat, them);
}

fn kiem_chong_trung(state: &AppState, module: &str, id_tin: &str) -> bool {
    let bay_gio = Instant::now();
    let khoa = (module.to_string(), id_tin.to_string());
    let mut b = giu(&state.quan_tri.kenh_vao.bo_nho);
    loop {
        let nen_xoa = match b.thu_tu_thay.front() {
            None => false,
            Some(cu) => match b.da_thay.get(cu) {
                Some(&moc) => bay_gio.saturating_duration_since(moc) >= TTL_PHAT_LAI,
                None => true,
            },
        };
        if !nen_xoa {
            break;
        }
        if let Some(key) = b.thu_tu_thay.pop_front() {
            b.da_thay.remove(&key);
        }
    }
    if b.da_thay.contains_key(&khoa) {
        return true;
    }
    while b.da_thay.len() >= TRAN_PHAT_LAI {
        let Some(cu) = b.thu_tu_thay.pop_front() else {
            break;
        };
        b.da_thay.remove(&cu);
    }
    b.thu_tu_thay.push_back(khoa.clone());
    b.da_thay.insert(khoa, bay_gio);
    false
}

fn cho_phep_nguoi_la(state: &AppState, module: &str) -> bool {
    let bay_gio = Instant::now();
    let gioi_han = han_dong_la_phut();
    let mut b = giu(&state.quan_tri.kenh_vao.bo_nho);
    let q = b
        .han_dong_la_module
        .entry(module.to_string())
        .or_default();
    while let Some(&dau) = q.front() {
        if bay_gio.saturating_duration_since(dau) > CUA_SO_HAN_DONG {
            q.pop_front();
        } else {
            break;
        }
    }
    if q.len() >= gioi_han {
        return false;
    }
    q.push_back(bay_gio);
    true
}

fn kiem_han_dong(state: &AppState, module: &str, nguoi_gui: &str) -> bool {
    let bay_gio = Instant::now();
    let tran_nguoi = han_dong_nguoi_phut();
    let tran_mod = han_dong_module_phut();
    let mut b = giu(&state.quan_tri.kenh_vao.bo_nho);

    let k_nguoi = (module.to_string(), nguoi_gui.to_string());
    let len_nguoi = {
        let q_nguoi = b.han_dong_nguoi.entry(k_nguoi.clone()).or_default();
        while let Some(&dau) = q_nguoi.front() {
            if bay_gio.saturating_duration_since(dau) > CUA_SO_HAN_DONG {
                q_nguoi.pop_front();
            } else {
                break;
            }
        }
        q_nguoi.len()
    };
    if len_nguoi >= tran_nguoi {
        return false;
    }

    let len_mod = {
        let q_mod = b.han_dong_module.entry(module.to_string()).or_default();
        while let Some(&dau) = q_mod.front() {
            if bay_gio.saturating_duration_since(dau) > CUA_SO_HAN_DONG {
                q_mod.pop_front();
            } else {
                break;
            }
        }
        q_mod.len()
    };
    if len_mod >= tran_mod {
        return false;
    }

    if let Some(q_nguoi) = b.han_dong_nguoi.get_mut(&k_nguoi) {
        q_nguoi.push_back(bay_gio);
    }
    if let Some(q_mod) = b.han_dong_module.get_mut(module) {
        q_mod.push_back(bay_gio);
    }
    true
}

/// `nguoi_nhan` chỉ có ở chat riêng: kênh mà một nơi gửi phục vụ nhiều người (hộp thư) cần biết trả lời ai.
async fn gui_tra_loi(state: &AppState, module: &str, noi_gui: &str, nguoi_nhan: Option<&str>, van_ban: &str, cho: Duration) {
    let mut noi_dung = json!({ "van_ban": van_ban });
    if let Some(n) = nguoi_nhan {
        noi_dung["nguoi_nhan"] = json!(n);
    }
    if let Err(e) = gui_ra::gui_cho_luot(state, module, Some(noi_gui), noi_dung, "kenh_vao", cho).await {
        tracing::warn!(
            module = %module,
            ma_loi = e.api.code.as_deref().unwrap_or("loi"),
            "Kênh vào không thể gửi trả lời"
        );
    }
}

async fn ghi_nhan_va_bao_nguoi_la(
    state: &AppState,
    module: &str,
    nguoi_gui: &str,
    ten_tu_khai: Option<&str>,
) {
    let bay_gio_moc = Instant::now();
    let bay_gio_iso = ghi_iso_utc_secs(unix_now_secs());
    let khoa = (module.to_string(), nguoi_gui.to_string());

    let can_bao = {
        let mut b = giu(&state.quan_tri.kenh_vao.bo_nho);
        if let Some(rec) = b.nguoi_la.get_mut(&khoa) {
            rec.so_lan = rec.so_lan.saturating_add(1);
            rec.lan_cuoi = bay_gio_iso;
            rec.lan_cuoi_moc = bay_gio_moc;
            if let Some(ten) = ten_tu_khai {
                rec.ten_tu_khai = Some(ten.to_string());
            }
        } else {
            if b.nguoi_la.len() >= TRAN_NGUOI_LA {
                let mut ds_khoa: Vec<((String, String), Instant)> = b
                    .nguoi_la
                    .iter()
                    .map(|(k, v)| (k.clone(), v.lan_cuoi_moc))
                    .collect();
                ds_khoa.sort_by_key(|(_, moc)| *moc);
                for (cu_k, _) in ds_khoa.into_iter().take(10) {
                    b.nguoi_la.remove(&cu_k);
                    b.da_bao_nguoi_la.remove(&cu_k);
                }
            }
            b.nguoi_la.insert(
                khoa.clone(),
                BanGhiNguoiLa {
                    module: module.to_string(),
                    nguoi_id: nguoi_gui.to_string(),
                    ten_tu_khai: ten_tu_khai.map(str::to_string),
                    so_lan: 1,
                    lan_cuoi: bay_gio_iso,
                    lan_cuoi_moc: bay_gio_moc,
                },
            );
        }

        while let Some(&dau) = b.lan_bao_nguoi_la.front() {
            if bay_gio_moc.saturating_duration_since(dau) > CUA_SO_BAO_NGUOI_LA {
                b.lan_bao_nguoi_la.pop_front();
            } else {
                break;
            }
        }
        if !b.da_bao_nguoi_la.contains(&khoa) && b.lan_bao_nguoi_la.len() < TRAN_BAO_NGUOI_LA {
            b.da_bao_nguoi_la.insert(khoa);
            b.lan_bao_nguoi_la.push_back(bay_gio_moc);
            true
        } else {
            false
        }
    };

    if can_bao && bat_bao_nguoi_la() {
        let ten_hien = ten_tu_khai.unwrap_or("không tên");
        let cau = format!("Người lạ ({ten_hien}) id {nguoi_gui} vừa nhắn tin qua {module}. Muốn cho dùng, mở Kênh › Quyền trên web.");
        thong_bao::bao_loi(state, thong_bao::NGUOI_LA, &cau).await;
    }
}

fn thuc_thi_lenh_tich_hop(state: &AppState, ten_lenh: &str, doi_so: &str) -> Result<String, String> {
    match ten_lenh {
        "may-la" => Ok(so_thiet_bi::danh_sach_may_la_cho_lenh(state)),
        "quen" => {
            let Some((mac_chuan, _)) = so_thiet_bi::chuan_hoa_mac(doi_so) else {
                return Err("MAC không hợp lệ.".to_string());
            };
            match so_thiet_bi::cap_nhat_trang_thai_thiet_bi(state, &mac_chuan, Some("quen"), None) {
                Ok(Some(_)) => Ok(format!("Đã chuyển {mac_chuan} sang quen.")),
                Ok(None) => Err("Không thấy máy này.".to_string()),
                Err(_) => Err("Kho dữ liệu sổ thiết bị bị hỏng.".to_string()),
            }
        }
        "bo-qua" => {
            let Some((mac_chuan, _)) = so_thiet_bi::chuan_hoa_mac(doi_so) else {
                return Err("MAC không hợp lệ.".to_string());
            };
            match so_thiet_bi::cap_nhat_trang_thai_thiet_bi(state, &mac_chuan, Some("bo_qua"), None) {
                Ok(Some(_)) => Ok(format!("Đã chuyển {mac_chuan} sang bo_qua.")),
                Ok(None) => Err("Không thấy máy này.".to_string()),
                Err(_) => Err("Kho dữ liệu sổ thiết bị bị hỏng.".to_string()),
            }
        }
        _ => Err("Lệnh lỗi.".to_string()),
    }
}

async fn gui_ket_qua_lenh(
    state: &AppState,
    module: &str,
    noi_gui: &str,
    nguoi_gui: &str,
    ket_qua: Result<String, String>,
) -> &'static str {
    let lenh_ok = ket_qua.is_ok();
    let (Ok(chu) | Err(chu)) = ket_qua;
    let tra_loi: String = chu.chars().take(TRAN_TRA_LOI).collect();
    let noi_dung = json!({"van_ban": tra_loi, "nguoi_nhan": nguoi_gui});
    let gui = gui_ra::gui_cho_luot(state, module, Some(noi_gui), noi_dung, "kenh_vao", CHO_TRA_LOI).await;
    if let Err(e) = &gui {
        tracing::warn!(
            module = %module,
            ma_loi = e.api.code.as_deref().unwrap_or("loi"),
            "Kênh vào không thể gửi trả lời"
        );
    }
    match (lenh_ok, gui.is_ok()) {
        (true, true) => "ok",
        (true, false) => "gui_khong_tron",
        (false, true) => "lenh_loi",
        (false, false) => "lenh_loi_va_gui_khong_tron",
    }
}

#[cfg(test)]
fn tao_state_thu_kenh_vao() -> (AppState, PathBuf) {
    use std::sync::atomic::{AtomicU64, Ordering};

    static DEM: AtomicU64 = AtomicU64::new(0);
    let so = DEM.fetch_add(1, Ordering::Relaxed);
    let thu_muc = std::env::temp_dir().join(format!("w2a-kenh-vao-{}-{so}", std::process::id()));
    let _ = fs::remove_dir_all(&thu_muc);
    fs::create_dir_all(&thu_muc).unwrap();
    let cau_hinh = crate::cau_hinh::CauHinh::tu_tra_cuu(|ten| {
        (ten == "WEB2API_DATA").then(|| thu_muc.to_string_lossy().into_owned())
    });
    (AppState::moi(cau_hinh).unwrap(), thu_muc)
}

#[cfg(test)]
#[tokio::test]
async fn lenh_sai_mac_va_gui_loi_khong_ghi_thanh_cong() {
    let (state, thu_muc) = tao_state_thu_kenh_vao();
    let ket_qua = thuc_thi_lenh_tich_hop(&state, "quen", "abc");
    assert_eq!(ket_qua, Err("MAC không hợp lệ.".to_string()));
    assert_eq!(
        gui_ket_qua_lenh(&state, "kenh-gia", "dich_gia", "nguoi_gia", ket_qua).await,
        "lenh_loi_va_gui_khong_tron"
    );
    let ket_qua = thuc_thi_lenh_tich_hop(&state, "may-la", "");
    assert_eq!(
        gui_ket_qua_lenh(&state, "kenh-gia", "dich_gia", "nguoi_gia", ket_qua).await,
        "gui_khong_tron"
    );
    drop(state);
    fs::remove_dir_all(thu_muc).unwrap();
}

/// Tin gõ đúng dạng của lệnh hay chỉ là câu nói bắt đầu bằng chữ giống tên lệnh («quên mật khẩu wifi rồi»).
fn dung_dang_lenh(ten_lenh: &str, doi_so: &str) -> bool {
    if ten_lenh == "may-la" { doi_so.is_empty() } else { so_thiet_bi::chuan_hoa_mac(doi_so).is_some() }
}

/// Chỉ dùng đích của tin đến, không nhận đích từ trợ lý.
pub(crate) async fn gui_cau_tra_loi(state: &AppState, module: &str, noi_gui: &str, nguoi_gui: &str, ra: CauTraLoi) -> bool {
    // Kênh chỉ gửi chữ có thể bỏ qua `_tep` mà vẫn báo thành công.
    let nhan_tep = !ra.tep.is_empty()
        && (module == "zalo-ca-nhan" || state.module_rust.tim(module).is_some_and(|m| m.nhan_tep()));
    gui_tung_phan(&ra.chu, ra.tep.into_iter().map(|tep| json!([tep])), nhan_tep, nguoi_gui, |noi_dung| async move {
        gui_ra::gui_cho_luot(state, module, Some(noi_gui), noi_dung, "kenh_vao", CHO_TRA_LOI_NEN)
            .await
            .map(|_| ())
            .map_err(|e| loi_no_store(e.api).status().as_u16())
    }).await
}

async fn gui_tung_phan<F, T>(
    van_ban: &str,
    ds_tep: impl Iterator<Item = Value>,
    nhan_tep: bool,
    nguoi_gui: &str,
    mut gui: F,
) -> bool
where
    F: FnMut(Value) -> T,
    T: std::future::Future<Output = Result<(), u16>>,
{
    let mut ky_tu = van_ban.chars();
    let mut chu: String = ky_tu.by_ref().take(TRAN_TRO_LY).collect();
    let cat_ngan = ky_tu.next().is_some();
    if cat_ngan {
        chu.push_str("\n[Nội dung đã bị cắt ngắn.]");
    }
    let mut thieu = false;
    let mut chua_ro = false;
    let mut da_gui = false;
    for tep in ds_tep {
        if !nhan_tep {
            thieu = true;
            break;
        }
        let noi_dung = json!({"van_ban": chu, "nguoi_nhan": nguoi_gui, "_tep": tep});
        match gui(noi_dung).await {
            Ok(()) => da_gui = true,
            // Quá hạn: có thể kênh đã chuyển tin, không gửi lại chữ hay báo mất tệp.
            Err(504) => chua_ro = true,
            Err(_) => {
                thieu = true;
                continue;
            }
        }
        chu.clear();
    }
    if thieu {
        if !chu.trim().is_empty() {
            chu.push('\n');
        }
        chu.push_str("Có tệp không gửi được qua kênh này.");
    }
    if !chu.trim().is_empty() {
        let noi_dung = json!({"van_ban": chu, "nguoi_nhan": nguoi_gui});
        if gui(noi_dung).await.is_err() {
            return false;
        }
        da_gui = true;
    }
    da_gui && !thieu && !chua_ro && !cat_ngan
}

#[cfg(test)]
#[tokio::test]
async fn gui_tep_qua_han_khong_lap_chu_hay_bao_mat_tep() {
    let mut da_gui = Vec::new();
    let tep = std::iter::once(json!([{"ten": "tep-gia.txt"}]));
    let ok = gui_tung_phan("Lời giải thích", tep, true, "nguoi_gia", |noi_dung| {
        da_gui.push(noi_dung);
        std::future::ready(if da_gui.len() == 1 { Err(504) } else { Ok(()) })
    }).await;
    assert!(!ok);
    assert_eq!(da_gui.len(), 1);
    assert_eq!(da_gui[0]["van_ban"], "Lời giải thích");
    assert!(da_gui[0]["_tep"].is_array());
}

#[cfg(test)]
#[tokio::test]
async fn tra_loi_dai_bao_cat_ngan_va_khong_ghi_thanh_cong() {
    let mut da_gui = Vec::new();
    let chu = "ấ".repeat(TRAN_TRO_LY + 1);
    let ok = gui_tung_phan(&chu, std::iter::empty(), false, "nguoi_gia", |noi_dung| {
        da_gui.push(noi_dung);
        std::future::ready(Ok(()))
    }).await;
    assert!(!ok);
    assert_eq!(da_gui.len(), 1);
    assert_eq!(
        da_gui[0]["van_ban"],
        format!("{}\n[Nội dung đã bị cắt ngắn.]", "ấ".repeat(TRAN_TRO_LY))
    );
}

#[cfg(test)]
#[tokio::test]
async fn tra_loi_rong_khong_gui_va_khong_ghi_thanh_cong() {
    for chu in ["", " \n\t "] {
        let mut so_lan = 0;
        let ok = gui_tung_phan(chu, std::iter::empty(), false, "nguoi_gia", |_| {
            so_lan += 1;
            std::future::ready(Ok(()))
        }).await;
        assert!(!ok);
        assert_eq!(so_lan, 0);
    }
}

/// Đưa tin cho module trả lời được bằng lời, làm ở nền để không giữ webhook hay vòng hỏi tin. `false` là chưa cài module nào như vậy.
fn chuyen_tro_ly(state: &AppState, tin: TinRieng, noi_gui: &str) -> bool {
    let Some(tro_ly) = state.module_rust.tra_loi_tin() else { return false };
    let (state, noi_gui) = (state.clone(), noi_gui.to_string());
    tokio::spawn(async move {
        let (module, nguoi_gui, vai) = (tin.module.clone(), tin.nguoi_gui.clone(), tin.vai.clone());
        let viec = tro_ly.tra_loi(tin);
        tokio::pin!(viec);
        let ra = tokio::select! {
            c = &mut viec => c,
            () = tokio::time::sleep(BAO_DANG_LAM) => {
                // Chạy cùng lúc: tin báo phải chờ lượt gửi thì việc chính vẫn tiến, không giữ khoá của người này lâu thêm. Có hạn vì
                // kênh chậm không được giữ câu trả lời đã xong; bỏ dở tin báo không hại gì.
                let bao = gui_tra_loi(&state, &module, &noi_gui, Some(&nguoi_gui), "Em đang xem, chờ em một chút nhé.", CHO_TRA_LOI);
                tokio::join!(viec, tokio::time::timeout(CHO_TRA_LOI, bao)).0
            }
        };
        let ok = gui_cau_tra_loi(&state, &module, &noi_gui, &nguoi_gui, ra).await;
        ghi_nhat_ky(&state, &module, &nguoi_gui, "(tro_ly)", &vai, if ok { "ok" } else { "gui_khong_tron" });
    });
    true
}

/// Cổng nhận tin chuẩn hoá từ module kênh vào (webhook hoặc hỏi vòng).
pub(crate) async fn nhan_tin(state: &AppState, module: &str, tin: Value) {
    let Some(obj) = tin.as_object() else {
        return;
    };
    let Some(id_tin) = obj.get("id_tin").and_then(Value::as_str).filter(|s| !s.trim().is_empty()) else {
        return;
    };
    let Some(nguoi_gui) = obj.get("nguoi_gui").and_then(Value::as_str).filter(|s| mau_nguoi_gui(s)) else {
        return;
    };
    let Some(noi_gui) = obj.get("noi_gui").and_then(Value::as_str).filter(|s| !s.trim().is_empty()) else {
        return;
    };
    let Some(van_ban_tho) = obj
        .get("van_ban")
        .and_then(Value::as_str)
        .filter(|s| s.chars().count() <= TRAN_VAN_BAN)
    else {
        return;
    };
    let ten_tu_khai = obj
        .get("ten_tu_khai")
        .and_then(Value::as_str)
        .and_then(lam_sach_ten);

    {
        let mut b = giu(&state.quan_tri.kenh_vao.bo_nho);
        b.dem.nhan = b.dem.nhan.saturating_add(1);
    }

    // Đọc sổ trước khi giữ mã tin để kênh có thể chuyển lại nếu kho lỗi.
    let vai = match tra_vai(state, module, nguoi_gui) {
        Ok(v) => v,
        Err(_) => {
            tracing::error!("Kho dữ liệu kenh_vao.json bị hỏng -> dừng xử lý tin");
            return;
        }
    };

    if kiem_chong_trung(state, module, id_tin) {
        let mut b = giu(&state.quan_tri.kenh_vao.bo_nho);
        b.dem.trung = b.dem.trung.saturating_add(1);
        return;
    }

    let van_ban_sach = lam_sach_van_ban(van_ban_tho);
    let van_ban = van_ban_sach.trim();

    // Vai chặn: bot im hẳn, không báo người lạ, không vào danh sách người lạ.
    if vai == "chan" {
        {
            let mut b = giu(&state.quan_tri.kenh_vao.bo_nho);
            b.dem.tu_choi = b.dem.tu_choi.saturating_add(1);
        }
        ghi_nhat_ky(state, module, nguoi_gui, "(khong)", "chan", "tu_choi_chan");
        return;
    }

    // Phân quyền trước hạn dòng để người lạ không rút cạn ngân sách chủ máy.
    let cap_bac = cap_bac_vai(&vai);

    if cap_bac == 0 {
        {
            let mut b = giu(&state.quan_tri.kenh_vao.bo_nho);
            b.dem.tu_choi = b.dem.tu_choi.saturating_add(1);
        }
        if !cho_phep_nguoi_la(state, module) {
            return;
        }
        ghi_nhat_ky(state, module, nguoi_gui, "(khong)", "la", "tu_choi_nguoi_la");
        ghi_nhan_va_bao_nguoi_la(state, module, nguoi_gui, ten_tu_khai.as_deref()).await;
        return;
    }

    if !kiem_han_dong(state, module, nguoi_gui) {
        let mut b = giu(&state.quan_tri.kenh_vao.bo_nho);
        b.dem.vuot_han = b.dem.vuot_han.saturating_add(1);
        return;
    }

    if van_ban.is_empty() {
        return;
    }

    // Câu trả lời của lệnh là chuyện trong nhà, mà ai trong nhóm cũng đọc được. Module không nói rõ là chat riêng thì coi là nhóm.
    if obj.get("la_nhom") != Some(&Value::Bool(false)) {
        gui_tra_loi(state, module, noi_gui, None, "Lệnh chỉ dùng trong tin nhắn riêng với bot.", CHO_TRA_LOI).await;
        ghi_nhat_ky(state, module, nguoi_gui, "(trong_nhom)", &vai, "tu_choi_nhom");
        return;
    }

    let (tok0_raw, doi_so) = match van_ban.split_once(char::is_whitespace) {
        Some((a, b)) => (a, b.trim()),
        None => (van_ban, ""),
    };
    let tok0 = tok0_raw.strip_prefix('/').unwrap_or(tok0_raw);
    let tok0 = tok0.split_once('@').map_or(tok0, |(a, _)| a);
    let ten_lenh = bo_dau(tok0).trim().to_string();

    let (lenh_opt, ds_lenh_kha_dung) = {
        let bang = giu(&state.quan_tri.kenh_vao.lenh);
        let lenh_opt = bang.get(&ten_lenh).cloned();
        let kha_dung: Vec<ThongTinLenh> = bang
            .values()
            .filter(|l| cap_bac >= cap_bac_vai(&l.vai_toi_thieu))
            .cloned()
            .collect();
        (lenh_opt, kha_dung)
    };

    let la_lenh = lenh_opt.is_some() && (tok0_raw.starts_with('/') || dung_dang_lenh(&ten_lenh, doi_so));
    let tin = || TinRieng { module: module.into(), nguoi_gui: nguoi_gui.into(), vai: vai.clone(), van_ban: van_ban.into(), noi_gui: noi_gui.into() };
    if !la_lenh && chuyen_tro_ly(state, tin(), noi_gui) {
        return;
    }

    let Some(lenh_info) = lenh_opt else {
        let tra_loi = if ds_lenh_kha_dung.is_empty() {
            "Lệnh không hợp lệ. Bạn chưa có lệnh khả dụng nào.".to_string()
        } else {
            let mut dong = vec!["Lệnh không hợp lệ. Các lệnh bạn có thể dùng:".to_string()];
            for l in ds_lenh_kha_dung {
                dong.push(format!("• {}: {}", l.ten, l.mo_ta));
            }
            dong.join("\n")
        };
        gui_tra_loi(state, module, noi_gui, Some(nguoi_gui), &tra_loi, CHO_TRA_LOI).await;
        ghi_nhat_ky(state, module, nguoi_gui, "(lenh_la)", &vai, "lenh_la");
        return;
    };

    if cap_bac < cap_bac_vai(&lenh_info.vai_toi_thieu) {
        {
            let mut b = giu(&state.quan_tri.kenh_vao.bo_nho);
            b.dem.tu_choi = b.dem.tu_choi.saturating_add(1);
        }
        gui_tra_loi(state, module, noi_gui, Some(nguoi_gui), "Bạn không có quyền dùng lệnh này.", CHO_TRA_LOI).await;
        ghi_nhat_ky(state, module, nguoi_gui, &ten_lenh, &vai, "khong_du_quyen");
        return;
    }

    let kq_tho = thuc_thi_lenh_tich_hop(state, &ten_lenh, doi_so);
    {
        let mut b = giu(&state.quan_tri.kenh_vao.bo_nho);
        b.dem.lenh_chay = b.dem.lenh_chay.saturating_add(1);
    }
    let ket_qua = gui_ket_qua_lenh(state, module, noi_gui, nguoi_gui, kq_tho).await;
    ghi_nhat_ky(state, module, nguoi_gui, &ten_lenh, &vai, ket_qua);
}

#[cfg(test)]
#[tokio::test]
async fn kho_loi_cho_nhan_lai_cung_ma_tin_dung_mot_lan() {
    let (state, thu_muc) = tao_state_thu_kenh_vao();
    let tep = thu_muc.join(TEN_TEP_SO);
    let tin = json!({
        "id_tin": "tin_thu_1",
        "nguoi_gui": "nguoi_gia",
        "noi_gui": "dich_gia",
        "van_ban": "/quen abc",
        "la_nhom": false,
    });
    fs::write(&tep, "{json-hong").unwrap();
    nhan_tin(&state, "kenh-gia", tin.clone()).await;
    fs::write(&tep, json!({"nguoi": []}).to_string()).unwrap();
    nhan_tin(&state, "kenh-gia", tin.clone()).await;
    nhan_tin(&state, "kenh-gia", tin).await;
    {
        let b = giu(&state.quan_tri.kenh_vao.bo_nho);
        assert_eq!(b.dem.nhan, 3);
        assert_eq!(b.dem.tu_choi, 1);
        assert_eq!(b.dem.trung, 1);
    }
    drop(state);
    fs::remove_dir_all(thu_muc).unwrap();
}

#[cfg(test)]
mod thu_quyen {
    use super::*;
    use crate::quan_tri::gui_ra::{BoxFuture, KenhDich, KenhRaProvider};
    use std::sync::Arc;

    struct KenhThu {
        tin: Mutex<Vec<Value>>,
    }

    impl KenhRaProvider for KenhThu {
        fn id(&self) -> &str {
            "kenh-gia"
        }
        fn kenh_ra(&self) -> Result<Vec<KenhDich>, String> {
            Ok(vec![KenhDich { kenh_id: "noi-thu".into(), ten: None }])
        }
        fn gui_tin(&self, _dich: KenhDich, noi_dung: Value) -> BoxFuture<'_, Result<Value, String>> {
            giu(&self.tin).push(noi_dung);
            Box::pin(async { Ok(json!({ "ok": true })) })
        }
    }

    fn dung(so: Value) -> (AppState, PathBuf, Arc<KenhThu>) {
        let (state, thu_muc) = tao_state_thu_kenh_vao();
        fs::write(thu_muc.join(TEN_TEP_SO), so.to_string()).unwrap();
        fs::write(
            thu_muc.join("thong_bao.json"),
            json!({ "su_kien": {
                "het_han_quyen": { "bat": true, "dich": [{ "module": "kenh-gia", "kenh_id": "noi-thu" }] },
                "nguoi_la": { "bat": true, "dich": [{ "module": "kenh-gia", "kenh_id": "noi-thu" }] },
            } })
            .to_string(),
        )
        .unwrap();
        let kenh = Arc::new(KenhThu { tin: Mutex::default() });
        state.quan_tri.gui_ra.dang_ky(kenh.clone());
        (state, thu_muc, kenh)
    }

    fn tin(id: &str, nguoi: &str) -> Value {
        json!({ "id_tin": id, "nguoi_gui": nguoi, "noi_gui": "noi-thu", "van_ban": "chào", "la_nhom": false })
    }

    #[tokio::test]
    async fn het_han_la_nguoi_la_ngay_va_don_chi_bao_mot_lan() {
        let qua = unix_now_secs() - 10;
        let (state, thu_muc, kenh) = dung(json!({ "nguoi": [{
            "module": "kenh-gia", "nguoi_id": "nguoi_1", "vai": "nguoi_dung", "ten": "Người Một",
            "goi": "khach", "quyen": { "tro_ly.anh": "lam" }, "het_han": qua,
        }] }));
        // Việc nền chưa chạy mà tin kế tiếp đã bị coi là người lạ.
        assert_eq!(tra_vai(&state, "kenh-gia", "nguoi_1").unwrap(), "la");
        assert_eq!(tra_quyen(&state, "kenh-gia", "nguoi_1").unwrap(), Some(Quyen::new()));
        assert_eq!(tra_quyen(&state, "kenh-gia", "khong_co").unwrap(), Some(Quyen::new()));

        don_het_han(&state).await;
        don_het_han(&state).await;
        let tin_gui = giu(&kenh.tin);
        assert_eq!(tin_gui.len(), 1, "{tin_gui:?}");
        assert_eq!(tin_gui[0]["van_ban"], "Đã hết hạn quyền của Người Một trên kenh-gia.");
        drop(tin_gui);
        let so: Value = serde_json::from_slice(&fs::read(thu_muc.join(TEN_TEP_SO)).unwrap()).unwrap();
        assert_eq!(so["nguoi"][0]["vai"], "la");
        assert!(so["nguoi"][0].get("quyen").is_none());
        assert!(so["nguoi"][0].get("goi").is_none());
        assert!(so["nguoi"][0].get("het_han").is_none());
        drop(state);
        fs::remove_dir_all(thu_muc).unwrap();
    }

    #[test]
    fn han_hong_la_het_va_nguoi_bi_chan_khong_con_quyen() {
        let nguoi = |id: &str, vai: &str, han: Value| {
            json!({ "module": "kenh-gia", "nguoi_id": id, "vai": vai, "ten": "", "quyen": { "tro_ly.anh": "lam" }, "het_han": han })
        };
        let sau = json!(unix_now_secs() + 3600);
        let (state, thu_muc, _kenh) = dung(json!({ "nguoi": [
            nguoi("hong", "nguoi_dung", json!("mai")), nguoi("chan", "chan", sau.clone()), nguoi("con", "nguoi_dung", sau),
        ] }));
        let co = |id: &str| tra_quyen(&state, "kenh-gia", id).unwrap().is_some_and(|q| !q.is_empty());
        assert_eq!(tra_vai(&state, "kenh-gia", "hong").unwrap(), "la");
        assert!(!co("hong") && !co("chan") && co("con"));
        drop(state);
        fs::remove_dir_all(thu_muc).unwrap();
    }

    #[tokio::test]
    async fn gia_han_xen_giua_thi_khong_bi_go() {
        let (state, thu_muc, kenh) = dung(json!({ "nguoi": [{
            "module": "kenh-gia", "nguoi_id": "nguoi_1", "vai": "nguoi_dung", "ten": "Người Một",
            "goi": "khach", "quyen": { "tro_ly.anh": "lam" }, "het_han": unix_now_secs() + 3600,
        }] }));
        don_het_han(&state).await;
        assert!(giu(&kenh.tin).is_empty());
        assert_eq!(tra_vai(&state, "kenh-gia", "nguoi_1").unwrap(), "nguoi_dung");
        assert!(tra_quyen(&state, "kenh-gia", "nguoi_1").unwrap().is_some_and(|q| q.len() == 1));
        drop(state);
        fs::remove_dir_all(thu_muc).unwrap();
    }

    #[tokio::test]
    async fn vai_chan_im_han_va_nguoi_la_duoc_bao_kem_cau_mo_quyen() {
        let (state, thu_muc, kenh) = dung(json!({ "nguoi": [{
            "module": "kenh-gia", "nguoi_id": "nguoi_chan", "vai": "chan", "ten": "Người Chặn",
        }] }));
        nhan_tin(&state, "kenh-gia", tin("t1", "nguoi_chan")).await;
        {
            let b = giu(&state.quan_tri.kenh_vao.bo_nho);
            assert_eq!(b.dem.tu_choi, 1);
            assert!(b.nguoi_la.is_empty());
        }
        assert!(giu(&kenh.tin).is_empty());

        nhan_tin(&state, "kenh-gia", tin("t2", "nguoi_la_1")).await;
        let tin_gui = giu(&kenh.tin);
        assert_eq!(tin_gui.len(), 1, "{tin_gui:?}");
        assert!(
            tin_gui[0]["van_ban"].as_str().unwrap().contains("Muốn cho dùng, mở Kênh › Quyền trên web."),
            "{tin_gui:?}"
        );
        drop(tin_gui);
        drop(state);
        fs::remove_dir_all(thu_muc).unwrap();
    }
}

async fn api_lay_danh_sach_nguoi(State(state): State<AppState>, req: Request) -> Response {
    if let Err(loi) = can_quan_tri(&state, &req) {
        return loi_no_store(loi);
    }
    match doc_so(&state) {
        Ok(so) => json_no_store(so.get("nguoi").cloned().unwrap_or_else(|| json!([]))),
        Err(loi) => loi_no_store(loi),
    }
}

async fn api_cap_nhat_nguoi(State(state): State<AppState>, req: Request) -> Response {
    match xu_ly_cap_nhat_nguoi(&state, req).await {
        Ok(resp) => resp,
        Err(loi) => loi_no_store(loi),
    }
}

async fn xu_ly_cap_nhat_nguoi(state: &AppState, req: Request) -> Result<Response, LoiApi> {
    can_quan_tri(state, &req)?;
    let body = doc_than_json_mac_dinh(state, req).await?;

    let mid = body
        .get("module")
        .and_then(Value::as_str)
        .filter(|s| mau_id_hop_le(s))
        .ok_or_else(|| {
            LoiApi::new(
                400_u16,
                "Trường «module» không hợp lệ.",
                Some("invalid_request_error"),
                Some("invalid_request"),
            )
        })?;
    let nid = body
        .get("nguoi_id")
        .and_then(Value::as_str)
        .filter(|s| mau_nguoi_gui(s))
        .ok_or_else(|| {
            LoiApi::new(
                400_u16,
                "Trường «nguoi_id» không hợp lệ.",
                Some("invalid_request_error"),
                Some("invalid_request"),
            )
        })?;
    let loi400 = |cau: &str| {
        LoiApi::new(
            400_u16,
            cau.to_string(),
            Some("invalid_request_error"),
            Some("invalid_request"),
        )
    };
    // Chỉ thay trường có trong yêu cầu; trường không gửi giữ nguyên của bản ghi cũ.
    let vai_gui: Option<String> = match body.get("vai") {
        None => None,
        Some(v) => Some(
            v.as_str()
                .filter(|s| mau_vai(s) && (cap_bac_vai(s) > 0 || *s == "chan"))
                .ok_or_else(|| loi400("Trường «vai» không hợp lệ (khuôn [a-z0-9_]{1,32})."))?
                .to_string(),
        ),
    };
    let ten_gui: Option<String> = body
        .get("ten")
        .map(|v| v.as_str().and_then(lam_sach_ten).unwrap_or_default());
    let goi_gui: Option<Option<String>> = match body.get("goi") {
        None => None,
        Some(Value::Null) => Some(None),
        Some(v) => Some(Some(
            v.as_str()
                .filter(|s| matches!(*s, "khach" | "nguoi_nha" | "tu_chon"))
                .ok_or_else(|| loi400("Trường «goi» phải là «khach», «nguoi_nha» hoặc «tu_chon»."))?
                .to_string(),
        )),
    };
    let quyen_gui: Option<Option<Quyen>> = match body.get("quyen") {
        None => None,
        Some(Value::Null) => Some(None),
        Some(v) => Some(Some(quyen::doc(v).map_err(|e| loi400(&e))?)),
    };
    if let (Some(Some(g)), Some(Some(q))) = (&goi_gui, &quyen_gui)
        && let Some(theo_goi) = quyen::goi(g)
        && *q != theo_goi
    {
        return Err(loi400("«quyen» gửi kèm khác quyền của «goi»."));
    }
    let het_gui: Option<Option<i64>> = match body.get("het_han_giay") {
        None => None,
        Some(Value::Null) => Some(None),
        Some(v) => Some(Some(
            v.as_i64()
                .filter(|g| (60..=31_536_000).contains(g))
                .ok_or_else(|| loi400("Trường «het_han_giay» phải từ 60 tới 31536000 giây, hoặc null để bỏ hạn."))?,
        )),
    };

    let snap = nap_snapshot_va_model(&state.cau_hinh.data_dir);
    let co_provider = state.quan_tri.gui_ra.lay_provider(mid).is_some();
    let co_cat = snap.catalog.contains_key(mid);
    let co_dang_chay = snap.dang_chay.contains(mid);
    if !co_provider && !co_cat && !co_dang_chay {
        return Err(LoiApi::new(
            404_u16,
            format!("Không tìm thấy module «{mid}»."),
            Some("invalid_request_error"),
            Some("module_khong_co"),
        ));
    }
    let co_kenh_ra = co_provider
        || snap
            .catalog
            .get(mid)
            .is_some_and(|c| c.cung_cap.iter().any(|k| k == "kenh_ra"));
    if !co_kenh_ra {
        return Err(LoiApi::new(
            400_u16,
            format!("Module «{mid}» không hỗ trợ gửi ra (kenh_ra)."),
            Some("invalid_request_error"),
            Some("khong_co_kenh_ra"),
        ));
    }

    let muc = {
        let _g = giu(&state.quan_tri.kenh_vao.khoa_ghi);
        let mut so = doc_so_raw(state)?;
        let Some(ds) = so.get_mut("nguoi").and_then(Value::as_array_mut) else {
            return Err(loi_kho_hong());
        };
        let vi_tri = ds.iter().position(|x| {
            x.get("module").and_then(Value::as_str) == Some(mid)
                && x.get("nguoi_id").and_then(Value::as_str) == Some(nid)
        });
        // Bắt đầu từ bản ghi cũ để giữ nguyên trường không gửi, kể cả trường lạ.
        let mut muc = match vi_tri.and_then(|i| ds.get(i)).filter(|x| x.is_object()) {
            Some(cu) => cu.clone(),
            None => json!({ "module": mid, "nguoi_id": nid }),
        };
        let da_het = da_het_han(&muc);
        if let Some(obj) = muc.as_object_mut() {
            // Hết hạn mà việc nền chưa dọn: coi như đã dọn, để lần cấp mới không dính hạn cũ. Riêng gửi hạn mới là gia hạn: giữ quyền cũ.
            if da_het && !matches!(het_gui, Some(Some(_))) {
                go_quyen(obj);
                obj.insert("vai".to_string(), json!("la"));
            }
            obj.insert("module".to_string(), json!(mid));
            obj.insert("nguoi_id".to_string(), json!(nid));
            if let Some(v) = &vai_gui {
                obj.insert("vai".to_string(), json!(v));
            } else if !obj.contains_key("vai") {
                return Err(loi400("Trường «vai» không hợp lệ (khuôn [a-z0-9_]{1,32})."));
            }
            if let Some(ten) = &ten_gui {
                obj.insert("ten".to_string(), json!(ten));
            } else if !obj.contains_key("ten") {
                obj.insert("ten".to_string(), json!(""));
            }
            match &goi_gui {
                Some(Some(g)) if g != "tu_chon" => {
                    obj.insert("goi".to_string(), json!(g));
                    obj.insert("quyen".to_string(), quyen::viet(&quyen::goi(g).unwrap_or_default()));
                }
                Some(Some(g)) => {
                    obj.insert("goi".to_string(), json!(g));
                    match &quyen_gui {
                        Some(Some(q)) => {
                            obj.insert("quyen".to_string(), quyen::viet(q));
                        }
                        Some(None) => {
                            obj.insert("quyen".to_string(), json!({}));
                        }
                        None => {
                            obj.entry("quyen").or_insert_with(|| json!({}));
                        }
                    }
                }
                Some(None) => {
                    obj.remove("goi");
                    match &quyen_gui {
                        Some(Some(q)) => {
                            obj.insert("quyen".to_string(), quyen::viet(q));
                        }
                        _ => {
                            obj.remove("quyen");
                        }
                    }
                }
                None => match &quyen_gui {
                    Some(Some(q)) => {
                        obj.insert("quyen".to_string(), quyen::viet(q));
                        obj.insert("goi".to_string(), json!("tu_chon"));
                    }
                    Some(None) => {
                        obj.remove("quyen");
                        obj.remove("goi");
                    }
                    None => {}
                },
            }
            match het_gui {
                Some(Some(giay)) => {
                    obj.insert("het_han".to_string(), json!(unix_now_secs() + giay));
                }
                Some(None) => {
                    obj.remove("het_han");
                }
                // Chặn mà không nói tới bao giờ là chặn hẳn: hạn của quyền cũ không được tự mở chặn.
                None if vai_gui.as_deref() == Some("chan") => {
                    obj.remove("het_han");
                }
                None => {}
            }
            if obj.get("vai").and_then(Value::as_str) == Some("chan") {
                if matches!(goi_gui, Some(Some(_))) || matches!(quyen_gui, Some(Some(_))) {
                    return Err(loi400("Người đang bị chặn không nhận quyền: đổi vai trước."));
                }
                obj.remove("quyen");
                obj.remove("goi");
            }
            // Việc nền đã gỡ quyền rồi thì không còn gì để gia hạn: báo ra, đừng trả «xong» mà người đó vẫn là người lạ.
            if obj.get("vai").and_then(Value::as_str) == Some("la") && matches!(het_gui, Some(Some(_))) {
                return Err(loi400("Quyền đã hết và đã gỡ, không gia hạn được: chọn lại gói hoặc quyền."));
            }
            // Quản trị không đi kèm quyền theo tab hay hạn.
            if obj.get("vai").and_then(Value::as_str) == Some("quan_tri")
                && (obj.contains_key("quyen") || obj.contains_key("het_han"))
            {
                return Err(loi400("Vai «quan_tri» không đi kèm «quyen» hoặc hạn."));
            }
        }
        match vi_tri {
            Some(i) => ds[i] = muc.clone(),
            None => ds.push(muc.clone()),
        }
        ghi_so_raw(state, &so)?;
        muc
    };
    Ok(json_no_store(muc))
}

async fn api_xoa_nguoi(
    State(state): State<AppState>,
    Path((module_tho, nguoi_id_tho)): Path<(String, String)>,
    req: Request,
) -> Response {
    if let Err(loi) = can_quan_tri(&state, &req) {
        return loi_no_store(loi);
    }
    let module = percent_decode_path(&module_tho);
    let nguoi_id = percent_decode_path(&nguoi_id_tho);
    if !mau_id_hop_le(&module)
        || !mau_nguoi_gui(&nguoi_id)
        || module.contains("..")
        || nguoi_id.contains("..")
        || nguoi_id.contains('/')
        || nguoi_id.contains('\\')
    {
        return loi_no_store(LoiApi::new(
            400_u16,
            "Định danh không hợp lệ.",
            Some("invalid_request_error"),
            Some("invalid_id"),
        ));
    }

    let kq = (|| -> Result<(), LoiApi> {
        let _g = giu(&state.quan_tri.kenh_vao.khoa_ghi);
        let mut so = doc_so_raw(&state)?;
        let Some(ds) = so.get_mut("nguoi").and_then(Value::as_array_mut) else {
            return Err(loi_kho_hong());
        };
        let truoc = ds.len();
        ds.retain(|x| {
            !(x.get("module").and_then(Value::as_str) == Some(module.as_str())
                && x.get("nguoi_id").and_then(Value::as_str) == Some(nguoi_id.as_str()))
        });
        if ds.len() == truoc {
            return Err(LoiApi::new(
                404_u16,
                "Không tìm thấy người này trong sổ.",
                Some("invalid_request_error"),
                Some("nguoi_khong_co"),
            ));
        }
        ghi_so_raw(&state, &so)
    })();

    match kq {
        Ok(()) => json_no_store(json!({ "ok": true })),
        Err(loi) => loi_no_store(loi),
    }
}

async fn api_lay_nguoi_la(State(state): State<AppState>, req: Request) -> Response {
    if let Err(loi) = can_quan_tri(&state, &req) {
        return loi_no_store(loi);
    }
    let ds = {
        let b = giu(&state.quan_tri.kenh_vao.bo_nho);
        let mut items: Vec<&BanGhiNguoiLa> = b.nguoi_la.values().collect();
        items.sort_by(|a, c| c.lan_cuoi.cmp(&a.lan_cuoi));
        items
            .into_iter()
            .map(|r| {
                json!({
                    "module": r.module,
                    "nguoi_id": r.nguoi_id,
                    "ten_tu_khai": r.ten_tu_khai,
                    "so_lan": r.so_lan,
                    "lan_cuoi": r.lan_cuoi,
                })
            })
            .collect::<Vec<Value>>()
    };
    json_no_store(Value::Array(ds))
}

async fn api_lay_danh_sach_lenh(State(state): State<AppState>, req: Request) -> Response {
    if let Err(loi) = can_quan_tri(&state, &req) {
        return loi_no_store(loi);
    }
    let ds: Vec<Value> = {
        let bang = giu(&state.quan_tri.kenh_vao.lenh);
        bang.values()
            .map(|l| {
                json!({
                    "ten": l.ten,
                    "mo_ta": l.mo_ta,
                    "vai_toi_thieu": l.vai_toi_thieu,
                })
            })
            .collect()
    };
    json_no_store(Value::Array(ds))
}

async fn api_lay_trang_thai(State(state): State<AppState>, req: Request) -> Response {
    if let Err(loi) = can_quan_tri(&state, &req) {
        return loi_no_store(loi);
    }
    let loi_kho = doc_so(&state).is_err();
    let (nhan, trung, vuot_han, tu_choi, lenh_chay) = {
        let b = giu(&state.quan_tri.kenh_vao.bo_nho);
        (
            b.dem.nhan,
            b.dem.trung,
            b.dem.vuot_han,
            b.dem.tu_choi,
            b.dem.lenh_chay,
        )
    };
    json_no_store(json!({
        "nhan": nhan,
        "trung": trung,
        "vuot_han": vuot_han,
        "tu_choi": tu_choi,
        "lenh_chay": lenh_chay,
        "loi_kho": loi_kho,
    }))
}

#[cfg(test)]
mod thu_tep {
    use super::*;
    use base64::Engine as _;
    use base64::engine::general_purpose::STANDARD;
    use crate::cau_hinh::CauHinh;
    use crate::module_rust::TepTin;
    use crate::quan_tri::gui_ra::{BoxFuture, KenhDich, KenhRaProvider};
    use std::sync::Arc;

    struct KenhThu {
        id: String,
        tin: Mutex<Vec<(String, Value)>>,
        tu_choi_tep: bool,
        tu_choi_dau: bool,
    }

    impl KenhRaProvider for KenhThu {
        fn id(&self) -> &str {
            &self.id
        }

        fn kenh_ra(&self) -> Result<Vec<KenhDich>, String> {
            Ok(["noi-thu", "noi-khac"].into_iter().map(|id| KenhDich { kenh_id: id.into(), ten: None }).collect())
        }

        fn gui_tin(&self, dich: KenhDich, noi_dung: Value) -> BoxFuture<'_, Result<Value, String>> {
            Box::pin(async move {
                if (self.tu_choi_tep && noi_dung.get("_tep").is_some())
                    || (self.tu_choi_dau && noi_dung["_tep"][0]["ten"] == "mẫu.docx")
                {
                    return Err("Không nhận tệp.".into());
                }
                giu(&self.tin).push((dich.kenh_id, noi_dung));
                Ok(json!({"ok": true}))
            })
        }
    }

    #[tokio::test]
    async fn gui_dung_tep_dung_noi_va_bao_khi_khong_gui_duoc() {
        let thu_muc = std::env::temp_dir().join(format!("w2a-thu-tep-{}", std::process::id()));
        let _ = fs::remove_dir_all(&thu_muc);
        fs::create_dir_all(&thu_muc).unwrap();
        let cau_hinh = CauHinh::tu_tra_cuu(|ten| (ten == "WEB2API_DATA").then(|| thu_muc.to_string_lossy().into_owned()));
        let state = AppState::moi(cau_hinh).unwrap();
        for (id, tu_choi, duoc) in [("zalo-ca-nhan", false, true), ("kenh-chu", false, false), ("zalo-ca-nhan", true, false)] {
            let kenh = Arc::new(KenhThu { id: id.into(), tin: Mutex::default(), tu_choi_tep: tu_choi, tu_choi_dau: false });
            state.quan_tri.gui_ra.dang_ky(kenh.clone());
            let tep = |ten: &str, byte: &[u8]| TepTin {
                ten: ten.into(),
                kieu: "application/octet-stream".into(),
                du_lieu: STANDARD.encode(byte),
            };
            let ra = CauTraLoi {
                chu: "Đã tạo tệp.".into(),
                tep: vec![tep("mẫu.docx", b"\x00\xffabc"), tep("bảng.xlsx", b"\x01\x02xyz")],
            };
            assert_eq!(gui_cau_tra_loi(&state, id, "noi-thu", "nguoi-thu", ra).await, duoc);
            let tin = giu(&kenh.tin);
            assert!(tin.iter().all(|(dich, t)| dich == "noi-thu" && t["nguoi_nhan"] == "nguoi-thu"));
            if duoc {
                assert_eq!(tin.len(), 2);
                assert_eq!(tin[0].1["van_ban"], "Đã tạo tệp.");
                assert_eq!(tin[1].1["van_ban"], "");
                for (i, ten, byte) in [(0, "mẫu.docx", b"\x00\xffabc"), (1, "bảng.xlsx", b"\x01\x02xyz")] {
                    let ds = tin[i].1["_tep"].as_array().unwrap();
                    assert_eq!(ds.len(), 1);
                    assert_eq!(ds[0]["ten"], ten);
                    assert_eq!(STANDARD.decode(ds[0]["du_lieu"].as_str().unwrap()).unwrap(), byte);
                }
            } else {
                assert_eq!(tin.len(), 1);
                assert!(tin[0].1.get("_tep").is_none());
                assert_eq!(tin[0].1["van_ban"], "Đã tạo tệp.\nCó tệp không gửi được qua kênh này.");
            }
        }
        drop(state);
        let _ = fs::remove_dir_all(thu_muc);
    }

    #[tokio::test]
    async fn tep_dau_bi_tu_choi_van_gui_tep_sau_va_bao_thieu() {
        let thu_muc = std::env::temp_dir().join(format!("w2a-thu-tep-sau-{}", std::process::id()));
        let _ = fs::remove_dir_all(&thu_muc);
        fs::create_dir_all(&thu_muc).unwrap();
        let cau_hinh = CauHinh::tu_tra_cuu(|ten| (ten == "WEB2API_DATA").then(|| thu_muc.to_string_lossy().into_owned()));
        let state = AppState::moi(cau_hinh).unwrap();
        let id = "zalo-ca-nhan";
        let kenh = Arc::new(KenhThu { id: id.into(), tin: Mutex::default(), tu_choi_tep: false, tu_choi_dau: true });
        state.quan_tri.gui_ra.dang_ky(kenh.clone());
        let tep = |ten: &str, byte: &[u8]| TepTin {
            ten: ten.into(),
            kieu: "application/octet-stream".into(),
            du_lieu: STANDARD.encode(byte),
        };
        let ra = CauTraLoi {
            chu: "Đã tạo tệp.".into(),
            tep: vec![tep("mẫu.docx", b"abc"), tep("bảng.xlsx", b"\x00\xffxyz")],
        };
        assert!(!gui_cau_tra_loi(&state, id, "noi-thu", "nguoi-thu", ra).await);
        let tin = giu(&kenh.tin);
        assert_eq!(tin.len(), 2);
        assert!(tin.iter().all(|(dich, t)| dich == "noi-thu" && t["nguoi_nhan"] == "nguoi-thu"));
        assert_eq!(tin[0].1["van_ban"], "Đã tạo tệp.");
        assert_eq!(tin[0].1["_tep"].as_array().unwrap().len(), 1);
        assert_eq!(tin[0].1["_tep"][0]["ten"], "bảng.xlsx");
        assert_eq!(STANDARD.decode(tin[0].1["_tep"][0]["du_lieu"].as_str().unwrap()).unwrap(), b"\x00\xffxyz");
        assert_eq!(tin[1].1["van_ban"], "Có tệp không gửi được qua kênh này.");
        assert!(tin[1].1.get("_tep").is_none());
        drop(tin);
        drop(state);
        let _ = fs::remove_dir_all(thu_muc);
    }
}

/// Bảng tab giao được kèm tên và các gói, để web vẽ ô tích. Chỉ quản trị.
async fn api_bang_quyen(State(state): State<AppState>, req: Request) -> Response {
    if let Err(loi) = can_quan_tri(&state, &req) {
        return loi_no_store(loi);
    }
    let mut tab: Vec<Value> = quyen::TAB
        .iter()
        .filter(|t| !t.chi_quan_tri)
        .map(|t| json!({ "ma": t.ma, "ten": t.ten, "chi_quan_tri": false }))
        .collect();
    // Module đang chạy có thiết bị hay công cụ, danh mục không khai `quyen_tab` và không có
    // trong bảng kèm bản phát hành thì có ô quyền riêng `module.<id>`, xếp theo id.
    // Tính lúc hỏi: cài xong là thấy, gỡ là mất.
    let catalog = nap_snapshot_va_model(&state.cau_hinh.data_dir).catalog;
    let mut ds = state.module_rust.tat_ca();
    ds.sort_by(|a, b| a.0.cmp(&b.0));
    for (id, module) in ds {
        if module.clone().thiet_bi().is_none()
            || quyen::co_trong_bang(&id)
            || catalog.get(&id).is_some_and(|muc| muc.quyen_tab.is_some())
        {
            continue;
        }
        let ten = catalog
            .get(&id)
            .map(|muc| muc.ten.trim())
            .filter(|ten| !ten.is_empty())
            .unwrap_or(&id);
        tab.push(json!({
            "ma": format!("module.{id}"),
            "ten": format!("Module › {ten}"),
            "chi_quan_tri": false
        }));
    }
    let mut goi: Vec<Value> = quyen::GOI
        .iter()
        .map(|(ma, ten, _)| json!({ "ma": ma, "ten": ten, "quyen": quyen::viet(&quyen::goi(ma).unwrap_or_default()) }))
        .collect();
    goi.push(json!({ "ma": "tu_chon", "ten": "Tuỳ chọn", "quyen": {} }));
    json_no_store(json!({ "tab": tab, "goi": goi }))
}

/// Một lượt dọn bản ghi quá hạn: xoá quyền/gói/hạn, đổi vai thành `la`, báo quản trị đúng một lần.
/// Đọc lại trong khoá ghi nên quản trị vừa gia hạn trong lúc đó thì để nguyên.
pub(crate) async fn don_het_han(state: &AppState) {
    let da_go: Vec<String> = {
        let _g = giu(&state.quan_tri.kenh_vao.khoa_ghi);
        let Ok(mut so) = doc_so_raw(state) else {
            return;
        };
        let Some(ds) = so.get_mut("nguoi").and_then(Value::as_array_mut) else {
            return;
        };
        let mut cau = Vec::new();
        for x in ds.iter_mut() {
            if !da_het_han(x) {
                continue;
            }
            let Some(obj) = x.as_object_mut() else {
                continue;
            };
            let ten = obj
                .get("ten")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .or_else(|| obj.get("nguoi_id").and_then(Value::as_str))
                .unwrap_or("không tên")
                .to_string();
            let kenh = obj.get("module").and_then(Value::as_str).unwrap_or("").to_string();
            go_quyen(obj);
            obj.insert("vai".to_string(), json!("la"));
            cau.push(format!("Đã hết hạn quyền của {ten} trên {kenh}."));
        }
        if cau.is_empty() {
            return;
        }
        if ghi_so_raw(state, &so).is_err() {
            // Chưa ghi được thì chưa báo; lượt sau thử lại, tránh báo hai lần.
            return;
        }
        cau
    };
    for cau in da_go {
        thong_bao::bao_loi(state, thong_bao::HET_HAN_QUYEN, &cau).await;
    }
}

/// Việc nền của kênh vào: một phút một lần dọn quyền quá hạn.
pub async fn chay_nen(state: AppState) {
    loop {
        don_het_han(&state).await;
        tokio::time::sleep(Duration::from_secs(60)).await;
    }
}

/// Dựng router con cho `/api/kenh-vao/*`.
pub fn tao_router() -> Router<AppState> {
    Router::new()
        .route(
            "/api/kenh-vao/nguoi",
            get(api_lay_danh_sach_nguoi).put(api_cap_nhat_nguoi),
        )
        .route("/api/kenh-vao/nguoi/{module}/{*nguoi_id}", delete(api_xoa_nguoi))
        .route("/api/kenh-vao/la", get(api_lay_nguoi_la))
        .route("/api/kenh-vao/lenh", get(api_lay_danh_sach_lenh))
        .route("/api/kenh-vao/trang-thai", get(api_lay_trang_thai))
        .route("/api/quyen/bang", get(api_bang_quyen))
}
