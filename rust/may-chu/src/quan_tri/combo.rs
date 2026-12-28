//! Quản trị combo (`/api/combo/*`) và định tuyến `/v1/chat/completions` qua combo.

use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::io::ErrorKind;
use std::path::Path;
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

use axum::Router;
use axum::extract::{Request, State};
use axum::http::{HeaderMap, HeaderName, HeaderValue, Method, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::any;
use chon_model_rs::thuan::{
    KetQuaChonModule, SnapshotSoModule, chon_module_cho_model, id_hop_le, kiem_kha_nang,
};
use chuan_hoa_chat_rs::thuan::chuan_hoa_chat_thuong;
use chuyen_tiep_thuan_rs::thuan::{cat_duong, lam_sach_content_type, phan_loai};
use loi_openai_thuan_rs::thuan::{MaLoi, than_loi};
use serde_json::{Map, Value, json};

use crate::AppState;
use crate::crypto::sha256_hex;
use crate::kho::{self, BuocCombo, MucCombo, NhomCode, ThongTinSnapshot};
use crate::loi::LoiApi;
use crate::nha_cung_cap::PhanHoiChat;
use crate::quan_tri::tien_ich::{
    doc_than_json_mac_dinh, ghi_nguyen_tu_quyen, json_no_store, loi_no_store, percent_decode_path,
};
use crate::xac_thuc::{DanhTinh, kiem_tra_pham_vi};
use crate::xac_thuc_web::can_quan_tri;

const TRAN_SO_BUOC: usize = 20;
const TRAN_KHA_NANG: usize = 20;
const TRAN_MO_TA: usize = 500;
const TRAN_PHIEN_DINH: usize = 2000;
const TRAN_USER_BAM: usize = 256;
const TRAN_TIN_BAM: usize = 2000;
const TRAN_THAN_LOI: usize = 65536;
const TRAN_DUONG_TIEU_DE: usize = 2048;
const NGHI_429_MAC_DINH: f64 = 60.0;
const NGHI_429_TRAN: f64 = 600.0;
const TRAN_NGHI_CAU_CHI: f64 = 7680.0;
const TRAN_NGHI_TU_XA: f64 = 600.0;
const TRAN_GIAY_AN_TOAN: f64 = 86_400.0;
const NOI_DUONG: &str = " > ";
const TEN_DANH_RIENG: &[&str] = &["combo", "trang-thai", "vi-tri"];
const HEADER_BO_COMBO: &[&str] = &[
    "content-length",
    "content-type",
    "transfer-encoding",
    "connection",
    "keep-alive",
    "proxy-authenticate",
    "proxy-authorization",
    "te",
    "trailer",
    "upgrade",
    "set-cookie",
];

pub(super) fn so_env(ten: &str, mac_dinh: f64, toi_thieu: f64, toi_da: f64) -> f64 {
    std::env::var(ten)
        .ok()
        .and_then(|s| s.trim().parse::<f64>().ok())
        .filter(|v| v.is_finite())
        .map_or(mac_dinh, |v| v.clamp(toi_thieu, toi_da))
}

fn thoi_luong_an_toan(giay: f64) -> Duration {
    if !giay.is_finite() || giay <= 0.0 {
        return Duration::ZERO;
    }
    Duration::try_from_secs_f64(giay.min(TRAN_GIAY_AN_TOAN))
        .unwrap_or_else(|_| Duration::from_secs(TRAN_GIAY_AN_TOAN as u64))
}

pub(super) fn cong_giay(now: Instant, giay: f64) -> Instant {
    let dur = thoi_luong_an_toan(giay);
    now.checked_add(dur).unwrap_or(now)
}

fn nguong_cau_chi() -> u64 {
    so_env("WEB2API_COMBO_NGUONG", 3.0, 1.0, 1_000.0) as u64
}

pub(super) fn thoi_gian_nghi_cau_chi() -> f64 {
    so_env("WEB2API_COMBO_NGHI_GIAY", 60.0, 1.0, 86_400.0)
}

fn thoi_gian_dinh_phien() -> f64 {
    so_env("WEB2API_COMBO_DINH_GIAY", 900.0, 0.0, 86_400.0)
}

fn toi_da_giay() -> f64 {
    so_env("WEB2API_COMBO_TOI_DA_GIAY", 300.0, 0.1, 3_600.0)
}

fn thu_lai_nhanh_giay() -> f64 {
    so_env("WEB2API_COMBO_THU_LAI_NHANH_GIAY", 10.0, 0.0, 300.0)
}

fn giu<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

fn lam_tron_1(v: f64) -> f64 {
    (v * 10.0).round() / 10.0
}

fn doc_retry_after(gia_tri: Option<&str>) -> f64 {
    let Some(s) = gia_tri.map(str::trim).filter(|s| !s.is_empty()) else {
        return NGHI_429_MAC_DINH;
    };
    match s.parse::<f64>() {
        Ok(v) if v.is_finite() => v.clamp(1.0, NGHI_429_TRAN),
        _ => NGHI_429_MAC_DINH,
    }
}

pub(super) fn ghi_log_combo(state: &AppState, muc: &str, tom_tat: &str, truong: &[(&str, Value)]) {
    let mut them = BTreeMap::new();
    for (k, v) in truong {
        them.insert((*k).to_string(), v.clone());
    }
    state
        .xac_thuc_web
        .ghi_nhat_ky(state, "combo", muc, tom_tat, them);
}

// ───────────── trạng thái trong bộ nhớ (khởi động lại là sạch) ─────────────

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TrangThaiMo {
    Dong,
    Mo,
    NuaMo,
}

#[derive(Debug, Clone)]
struct MucCauChi {
    trang_thai: TrangThaiMo,
    consecutive_failures: u64,
    opened_at: Option<Instant>,
    muc_nghi: u32,
    tran_nghi: Option<f64>,
    // Quyền thăm dò từ xa tách khỏi trần nghỉ: guard giữ tới khi có kết quả hoặc bị hủy.
    tham_do_tu_xa: bool,
    probe_in_progress: bool,
    probe_started_at: Option<Instant>,
    loi_cuoi: String,
    ma_loi_cuoi: Option<u16>,
    so_thanh_cong: u64,
    so_that_bai: u64,
    so_lan_mo: u64,
}

impl Default for MucCauChi {
    fn default() -> Self {
        Self {
            trang_thai: TrangThaiMo::Dong,
            consecutive_failures: 0_u64,
            opened_at: None,
            muc_nghi: 0,
            tran_nghi: None,
            tham_do_tu_xa: false,
            probe_in_progress: false,
            probe_started_at: None,
            loi_cuoi: String::new(),
            ma_loi_cuoi: None,
            so_thanh_cong: 0_u64,
            so_that_bai: 0_u64,
            so_lan_mo: 0_u64,
        }
    }
}

/// Cầu chì theo `(module, nhóm việc)`. Dùng đồng hồ đơn điệu `Instant`.
#[derive(Debug, Default)]
pub(crate) struct BoCauChi {
    states: HashMap<(String, String), MucCauChi>,
}

impl BoCauChi {
    fn con_lai(st: &MucCauChi, now: Instant, nghi_giay: f64) -> f64 {
        if st.trang_thai != TrangThaiMo::Mo {
            return 0.0;
        }
        // Chính sách rõ theo nơi ghi: từ xa chốt trần mười phút trong ghi_loi_tu_xa; cục bộ/ghi chung
        // không chốt trần riêng nên dùng trần an toàn, nghỉ nhân đôi sau thăm dò thất bại không bị cắt ở 600.
        let tran = st.tran_nghi.unwrap_or(TRAN_GIAY_AN_TOAN).max(nghi_giay);
        let nghi = (nghi_giay * 2_f64.powi(st.muc_nghi as i32)).min(tran);
        st.opened_at
            .map(|t| cong_giay(t, nghi).saturating_duration_since(now).as_secs_f64())
            .unwrap_or(0.0)
    }

    fn tinh(st: &MucCauChi, now: Instant, nghi_giay: f64) -> &'static str {
        if st.trang_thai == TrangThaiMo::Dong {
            return "dong";
        }
        if Self::con_lai(st, now, nghi_giay) > 0.0 {
            return "mo";
        }
        // Lượt từ xa giữ quyền thăm dò cùng lượt gọi; lượt cục bộ hết hạn sau 30 giây như trước.
        if st.probe_in_progress
            && (st.tham_do_tu_xa
                || st.probe_started_at.is_some_and(|t| now.saturating_duration_since(t) < Duration::from_secs(30)))
        {
            return "dang_tham_do";
        }
        "cho_tham_do"
    }

    fn loi_dang_nghi(&self, module: &str, viec: &str, now: Instant, nghi_giay: f64) -> LoiApi {
        let giay = self.states.get(&(module.to_string(), viec.to_string()))
            .map(|st| Self::con_lai(st, now, nghi_giay).ceil() as u64)
            .unwrap_or(0)
            .max(1);
        LoiApi::new(
            503,
            "Module từ xa đang nghỉ hoặc đang được thăm dò.",
            Some("server_error"),
            Some("circuit_open"),
        )
        .voi_tieu_de("Retry-After", giay.to_string())
    }

    pub(crate) fn trang_thai(
        &self,
        module: &str,
        viec: &str,
        now: Instant,
        nghi_giay: f64,
    ) -> &'static str {
        match self.states.get(&(module.to_string(), viec.to_string())) {
            None => "dong",
            Some(st) => Self::tinh(st, now, nghi_giay),
        }
    }

    /// Trả `Some(("dong", false))`, `Some(("tham_do", vua_chuyen_nua_mo))`, hoặc `None`.
    pub(crate) fn chiem(
        &mut self,
        module: &str,
        viec: &str,
        now: Instant,
        nghi_giay: f64,
    ) -> Option<(&'static str, bool)> {
        let key = (module.to_string(), viec.to_string());
        let Some(st) = self.states.get_mut(&key) else {
            return Some(("dong", false));
        };
        let tt = Self::tinh(st, now, nghi_giay);
        if tt == "dong" {
            return Some(("dong", false));
        }
        if tt != "cho_tham_do" {
            return None;
        }
        let vua_nua_mo = st.trang_thai == TrangThaiMo::Mo;
        st.trang_thai = TrangThaiMo::NuaMo;
        st.tham_do_tu_xa = false;
        st.probe_in_progress = true;
        st.probe_started_at = Some(now);
        Some(("tham_do", vua_nua_mo))
    }

    /// Chiếm quyền thăm dò từ xa nguyên tử dưới cùng khoá cầu chì; quyền này không hết hạn theo đồng hồ.
    pub(crate) fn chiem_tu_xa(
        &mut self,
        module: &str,
        viec: &str,
        now: Instant,
        nghi_giay: f64,
    ) -> Option<(&'static str, bool)> {
        let kq = self.chiem(module, viec, now, nghi_giay)?;
        if kq.0 == "tham_do"
            && let Some(st) = self.states.get_mut(&(module.to_string(), viec.to_string()))
        {
            st.tham_do_tu_xa = true;
        }
        Some(kq)
    }

    /// Nhả quyền thăm dò trung tính hoặc khi hủy; không sửa mốc mở mạch hay bộ đếm.
    pub(crate) fn tha(&mut self, module: &str, viec: &str) {
        if let Some(st) = self
            .states
            .get_mut(&(module.to_string(), viec.to_string()))
        {
            st.probe_in_progress = false;
            st.tham_do_tu_xa = false;
        }
    }

    /// Trả `true` nếu cầu chì vừa chuyển về trạng thái đóng.
    pub(crate) fn record_success(&mut self, module: &str, viec: &str) -> bool {
        let st = self
            .states
            .entry((module.to_string(), viec.to_string()))
            .or_default();
        st.so_thanh_cong += 1_u64;
        Self::dong(st)
    }

    fn dong(st: &mut MucCauChi) -> bool {
        st.probe_in_progress = false;
        st.tham_do_tu_xa = false;
        st.muc_nghi = 0;
        let vua_dong = st.trang_thai != TrangThaiMo::Dong;
        st.trang_thai = TrangThaiMo::Dong;
        st.consecutive_failures = 0_u64;
        st.opened_at = None;
        st.loi_cuoi.clear();
        st.ma_loi_cuoi = None;
        vua_dong
    }

    /// Trả `Some((so_loi_lien_tiep, ma))` nếu cầu chì vừa mở trong lần ghi này.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn ghi_loi(
        &mut self,
        module: &str,
        viec: &str,
        ma: u16,
        loi_da_che: &str,
        mo_ngay: bool,
        nguong: u64,
        now: Instant,
    ) -> Option<(u64, u16)> {
        let st = self
            .states
            .entry((module.to_string(), viec.to_string()))
            .or_default();
        st.consecutive_failures += 1_u64;
        st.so_that_bai += 1_u64;
        st.loi_cuoi = loi_da_che.chars().take(200_usize).collect();
        st.ma_loi_cuoi = Some(ma);
        st.probe_in_progress = false;
        st.tham_do_tu_xa = false;
        let tham_do = st.trang_thai == TrangThaiMo::NuaMo;
        if tham_do {
            // Nghỉ cơ sở ít nhất một giây.
            st.muc_nghi = (st.muc_nghi + 1).min(TRAN_NGHI_CAU_CHI.log2().ceil() as u32);
        }
        let can_mo = mo_ngay || tham_do || st.consecutive_failures >= nguong;
        if can_mo {
            let vua_mo = st.trang_thai != TrangThaiMo::Mo;
            if vua_mo {
                st.so_lan_mo += 1_u64;
            }
            st.trang_thai = TrangThaiMo::Mo;
            st.opened_at = Some(now);
            if vua_mo {
                return Some((st.consecutive_failures, ma));
            }
        }
        None
    }

    /// Module từ xa nghỉ tăng dần nhưng tối đa mười phút.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn ghi_loi_tu_xa(
        &mut self,
        module: &str,
        viec: &str,
        ma: u16,
        loi_da_che: &str,
        mo_ngay: bool,
        nguong: u64,
        now: Instant,
    ) -> Option<(u64, u16)> {
        self.states.entry((module.to_string(), viec.to_string())).or_default().tran_nghi = Some(TRAN_NGHI_TU_XA);
        self.ghi_loi(module, viec, ma, loi_da_che, mo_ngay, nguong, now)
    }

    /// Bước cục bộ luôn nghỉ theo thời gian cơ sở của combo.
    #[allow(clippy::too_many_arguments)]
    fn ghi_loi_cuc_bo(
        &mut self,
        module: &str,
        viec: &str,
        ma: u16,
        loi_da_che: &str,
        mo_ngay: bool,
        nguong: u64,
        now: Instant,
    ) -> Option<(u64, u16)> {
        let kq = self.ghi_loi(module, viec, ma, loi_da_che, mo_ngay, nguong, now);
        if let Some(st) = self.states.get_mut(&(module.to_string(), viec.to_string())) {
            st.muc_nghi = 0;
        }
        kq
    }

    pub(crate) fn cua_module(
        &self,
        module: &str,
        now: Instant,
        nghi_giay: f64,
    ) -> BTreeMap<String, Value> {
        let mut viec_ds: Vec<&str> = self
            .states
            .keys()
            .filter(|(m, _)| m == module)
            .map(|(_, v)| v.as_str())
            .collect();
        viec_ds.sort_unstable();
        let mut out = BTreeMap::new();
        for v in viec_ds {
            if let Some(st) = self.states.get(&(module.to_string(), v.to_string())) {
                let tt_raw = Self::tinh(st, now, nghi_giay);
                let tt = match tt_raw {
                    "dong" => "dong",
                    "mo" => "mo",
                    _ => "nua_mo",
                };
                let con_lai = Self::con_lai(st, now, nghi_giay);
                out.insert(
                    v.to_string(),
                    json!({
                        "trang_thai": tt,
                        "consecutive_failures": st.consecutive_failures,
                        "mo_con_lai_giay": con_lai,
                        "probe_in_progress": st.probe_in_progress,
                        "loi_cuoi": st.loi_cuoi,
                        "ma_loi_cuoi": st.ma_loi_cuoi,
                        "so_thanh_cong": st.so_thanh_cong,
                        "so_that_bai": st.so_that_bai,
                        "so_lan_mo": st.so_lan_mo,
                    }),
                );
            }
        }
        out
    }
}

/// Bước bị hạ bậc có hạn theo `(module, model, việc)` bằng đồng hồ `Instant`.
#[derive(Debug, Default)]
pub(crate) struct BoHanMuc {
    nghi: HashMap<(String, String, String), (Instant, u16)>,
}

impl BoHanMuc {
    pub(crate) fn con_lai_giay(
        &mut self,
        module: &str,
        model: &str,
        viec: &str,
        now: Instant,
    ) -> f64 {
        let key = (module.to_string(), model.to_string(), viec.to_string());
        let Some(&(het_han, _)) = self.nghi.get(&key) else {
            return 0.0;
        };
        if now >= het_han {
            self.nghi.remove(&key);
            return 0.0;
        }
        het_han.saturating_duration_since(now).as_secs_f64()
    }

    pub(crate) fn dang_ha(&mut self, module: &str, model: &str, viec: &str, now: Instant) -> bool {
        self.con_lai_giay(module, model, viec, now) > 0.0
    }

    pub(crate) fn ha(
        &mut self,
        module: &str,
        model: &str,
        viec: &str,
        giay: f64,
        ma: u16,
        now: Instant,
    ) {
        let secs = if giay.is_finite() && giay > 0.0 {
            giay
        } else {
            0.0
        };
        let key = (module.to_string(), model.to_string(), viec.to_string());
        self.nghi.insert(key, (cong_giay(now, secs), ma));
    }

    pub(crate) fn cua_buoc(
        &mut self,
        module: &str,
        model: &str,
        now: Instant,
    ) -> BTreeMap<String, Value> {
        let mut viec_ds: Vec<String> = self
            .nghi
            .keys()
            .filter(|(m, mdl, _)| m == module && mdl == model)
            .map(|(_, _, v)| v.clone())
            .collect();
        viec_ds.sort();
        let mut out = BTreeMap::new();
        for v in viec_ds {
            let key = (module.to_string(), model.to_string(), v.clone());
            let ma_opt = self.nghi.get(&key).map(|&(_, ma)| ma);
            let con = self.con_lai_giay(module, model, &v, now);
            if con > 0.0 {
                out.insert(
                    v,
                    json!({
                        "con_lai_giay": lam_tron_1(con),
                        "ma": ma_opt,
                    }),
                );
            }
        }
        out
    }
}

/// Dính phiên theo băm SHA-256 `(combo, việc, băm) -> route`, LRU có trần `TRAN_PHIEN_DINH`.
#[derive(Debug, Default)]
pub(crate) struct BoDinhPhien {
    map: HashMap<String, (String, Instant, u64)>,
    seq: u64,
}

impl BoDinhPhien {
    pub(crate) fn lay_khoa_phien(than: &Value, x_user: Option<&str>) -> Option<String> {
        let user_raw = than
            .get("user")
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())
            .or_else(|| x_user.filter(|s| !s.trim().is_empty()));
        if let Some(u) = user_raw {
            let sach: String = u.trim().chars().take(TRAN_USER_BAM).collect();
            if !sach.is_empty() {
                return Some(format!("u:{}", sha256_hex(sach.as_bytes())));
            }
        }
        let messages = than.get("messages").and_then(Value::as_array)?;
        for m in messages {
            let Some(obj) = m.as_object() else {
                continue;
            };
            if obj.get("role").and_then(Value::as_str) != Some("user") {
                continue;
            }
            let tin = match obj.get("content") {
                Some(Value::String(s)) => s.chars().take(TRAN_TIN_BAM).collect::<String>(),
                Some(Value::Array(arr)) => {
                    let mut phan = Vec::new();
                    let mut dai: usize = 0;
                    for p in arr {
                        if dai >= TRAN_TIN_BAM {
                            break;
                        }
                        if let Some(t) = p
                            .as_object()
                            .and_then(|po| po.get("text"))
                            .and_then(Value::as_str)
                        {
                            let cat: String = t.chars().take(TRAN_TIN_BAM).collect();
                            dai += cat.chars().count() + 1_usize;
                            phan.push(cat);
                        }
                    }
                    phan.join(" ").chars().take(TRAN_TIN_BAM).collect::<String>()
                }
                _ => String::new(),
            };
            if !tin.is_empty() {
                return Some(format!("h:{}", sha256_hex(tin.as_bytes())));
            }
            return None;
        }
        None
    }

    pub(crate) fn get(
        &mut self,
        combo: &str,
        viec: &str,
        khoa: Option<&str>,
        ttl: f64,
        now: Instant,
    ) -> Option<String> {
        if ttl <= 0.0 {
            return None;
        }
        let k = khoa?;
        let mk = format!("{combo}|{viec}|{k}");
        let het_han = self.map.get(&mk)?.1;
        if now > het_han {
            self.map.remove(&mk);
            return None;
        }
        self.seq = self.seq.wrapping_add(1_u64);
        let next_seq = self.seq;
        let muc = self.map.get_mut(&mk)?;
        muc.2 = next_seq;
        Some(muc.0.clone())
    }

    pub(crate) fn bind(
        &mut self,
        combo: &str,
        viec: &str,
        khoa: Option<&str>,
        route: &str,
        ttl: f64,
        now: Instant,
    ) {
        if ttl <= 0.0 || !ttl.is_finite() {
            return;
        }
        let Some(k) = khoa else {
            return;
        };
        let mk = format!("{combo}|{viec}|{k}");
        self.seq = self.seq.wrapping_add(1_u64);
        let het_han = cong_giay(now, ttl);
        self.map.insert(mk, (route.to_string(), het_han, self.seq));
        if self.map.len() > TRAN_PHIEN_DINH {
            self.map.retain(|_, &mut (_, exp, _)| exp > now);
        }
        while self.map.len() > TRAN_PHIEN_DINH {
            let cu_nhat = self
                .map
                .iter()
                .min_by_key(|(_, (_, _, s))| *s)
                .map(|(k_cu, _)| k_cu.clone());
            match cu_nhat {
                Some(k_cu) => {
                    self.map.remove(&k_cu);
                }
                None => break,
            }
        }
    }

    pub(crate) fn evict(&mut self, combo: &str, viec: &str, khoa: Option<&str>) {
        if let Some(k) = khoa {
            self.map.remove(&format!("{combo}|{viec}|{k}"));
        }
    }

    pub(crate) fn count_for_combo(&self, combo: &str, now: Instant) -> usize {
        let dau = format!("{combo}|");
        self.map
            .iter()
            .filter(|(k, (_, exp, _))| k.starts_with(&dau) && *exp > now)
            .count()
    }
}

#[cfg(test)]
mod kiem_thu_nghi_cau_chi {
    use super::*;

    #[test]
    fn tu_xa_nghi_toi_muoi_phut_cuc_bo_giu_muc_co_so() {
        let mut cc = BoCauChi::default();
        let mut now = Instant::now();
        for _ in 0..3 {
            cc.ghi_loi_tu_xa("xa", "chat", 502, "Lỗi giả", false, 3, now);
            cc.ghi_loi_cuc_bo("gan", "chat", 502, "Lỗi giả", false, 3, now);
        }

        for giay in [60.0, 120.0, 240.0, 480.0, 600.0, 600.0, 600.0] {
            let xa = cc.cua_module("xa", now, 60.0);
            let gan = cc.cua_module("gan", now, 60.0);
            assert_eq!(xa["chat"]["mo_con_lai_giay"], json!(giay));
            assert_eq!(gan["chat"]["mo_con_lai_giay"], json!(60.0));
            assert_eq!(cc.trang_thai("xa", "chat", cong_giay(now, giay - 1.0), 60.0), "mo");
            now = cong_giay(now, giay);
            assert_eq!(cc.chiem("xa", "chat", now, 60.0), Some(("tham_do", true)));
            assert_eq!(cc.chiem("gan", "chat", now, 60.0), Some(("tham_do", true)));
            cc.ghi_loi_tu_xa("xa", "chat", 502, "Lỗi giả", false, 3, now);
            cc.ghi_loi_cuc_bo("gan", "chat", 502, "Lỗi giả", false, 3, now);
        }

        assert_eq!(cc.cua_module("xa", now, 900.0)["chat"]["mo_con_lai_giay"], json!(900.0));
        now = cong_giay(now, 600.0);
        assert_eq!(cc.chiem("xa", "chat", now, 60.0), Some(("tham_do", true)));
        assert!(cc.record_success("xa", "chat"));
        for _ in 0..3 {
            cc.ghi_loi_tu_xa("xa", "chat", 502, "Lỗi giả", false, 3, now);
        }
        assert_eq!(cc.cua_module("xa", now, 60.0)["chat"]["mo_con_lai_giay"], json!(60.0));
    }

    #[test]
    fn tham_do_nhan_4xx_chi_nha_quyen_mach_cho_luot_ke() {
        let state = AppState::moi(crate::cau_hinh::CauHinh::tu_tra_cuu(|_| None)).unwrap();
        let nghi = thoi_gian_nghi_cau_chi();
        let truoc = Instant::now().checked_sub(Duration::from_secs_f64(nghi + 1.0)).unwrap();

        for ma in [400, 401, 403, 429] {
            let module = format!("xa-{ma}");
            {
                let mut cc = giu(&state.quan_tri.combo.cau_chi);
                for _ in 0..3 {
                    cc.ghi_loi_tu_xa(&module, "chat", 502, "Lỗi giả", false, 3, truoc);
                }
            }
            let mut g = GiuThamDo::chiem_tu_xa(&state, &module, "chat").unwrap();
            assert!(g.active);
            assert!(GiuThamDo::chiem_tu_xa(&state, &module, "chat").is_err());
            g.ghi_ket_qua(ma);
            // 4xx không nói máy đích đã khoẻ: không đóng mạch, lượt kế được thăm dò ngay và vẫn chỉ một lượt.
            let ke = GiuThamDo::chiem_tu_xa(&state, &module, "chat").unwrap();
            assert!(ke.active);
            assert!(GiuThamDo::chiem_tu_xa(&state, &module, "chat").is_err());
            drop(ke);
            let cc = giu(&state.quan_tri.combo.cau_chi);
            let ds = cc.cua_module(&module, Instant::now(), nghi);
            assert_eq!(ds["chat"]["trang_thai"], "nua_mo");
            assert_eq!(ds["chat"]["consecutive_failures"], 3);
            assert_eq!(ds["chat"]["so_that_bai"], 3);
            assert_eq!(ds["chat"]["so_thanh_cong"], 0);
            assert_eq!(ds["chat"]["probe_in_progress"], false);
        }
    }
}

/// Trạng thái quản trị và runtime của hệ thống combo.
pub struct TrangThaiCombo {
    pub(crate) cau_chi: Mutex<BoCauChi>,
    pub(crate) han_muc: Mutex<BoHanMuc>,
    pub(crate) dinh_phien: Mutex<BoDinhPhien>,
    pub(crate) khoa_tep: Mutex<()>,
}

impl TrangThaiCombo {
    pub fn moi() -> Self {
        Self {
            cau_chi: Mutex::new(BoCauChi::default()),
            han_muc: Mutex::new(BoHanMuc::default()),
            dinh_phien: Mutex::new(BoDinhPhien::default()),
            khoa_tep: Mutex::new(()),
        }
    }
}

impl Default for TrangThaiCombo {
    fn default() -> Self {
        Self::moi()
    }
}

// ───────────── kiểm hình dạng combo & đọc/ghi combo.json ─────────────

fn loi_400(thong_diep: impl Into<String>, code: &str) -> LoiApi {
    LoiApi::new(400_u16, thong_diep, Some("invalid_request_error"), Some(code))
}

fn ma_kha_nang_hop_le(s: &str) -> bool {
    let b = s.as_bytes();
    !b.is_empty()
        && b.len() <= 31_usize
        && b[0].is_ascii_lowercase()
        && b[1..]
            .iter()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == b'_')
}

fn mau_model_buoc_hop_le(s: &str) -> bool {
    let Some((tien_to, ten)) = s.split_once('/') else {
        return false;
    };
    let tb = tien_to.as_bytes();
    if tb.is_empty() || tb.len() > 41_usize || !tb[0].is_ascii_alphanumeric() {
        return false;
    }
    if !tb[1..]
        .iter()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
    {
        return false;
    }
    let mb = ten.as_bytes();
    !mb.is_empty() && mb.len() <= 200_usize && mb.iter().all(|b| (0x21..=0x7e).contains(b))
}

fn kiem_ten(ten: &str) -> Result<String, LoiApi> {
    if !id_hop_le(ten) || TEN_DANH_RIENG.contains(&ten) {
        return Err(loi_400(
            "Tên combo không hợp lệ: chữ thường, số, «_», «-», dài 2–41 ký tự; không được là «combo» hay «trang-thai»",
            "invalid_name",
        ));
    }
    Ok(ten.to_string())
}

fn kiem_hinh_dang(ten: &str, du_lieu: &Value) -> Result<MucCombo, LoiApi> {
    let ten = kiem_ten(ten)?;
    let Some(obj) = du_lieu.as_object() else {
        return Err(loi_400("Combo phải là đối tượng JSON", "invalid_request"));
    };
    let Some(buoc_arr) = obj.get("buoc").and_then(Value::as_array) else {
        return Err(loi_400(
            format!("«buoc» phải là danh sách 1–{TRAN_SO_BUOC} bước"),
            "invalid_request",
        ));
    };
    if buoc_arr.is_empty() || buoc_arr.len() > TRAN_SO_BUOC {
        return Err(loi_400(
            format!("«buoc» phải là danh sách 1–{TRAN_SO_BUOC} bước"),
            "invalid_request",
        ));
    }
    let mut buoc_chuan = Vec::with_capacity(buoc_arr.len());
    for (idx, b) in buoc_arr.iter().enumerate() {
        let i = idx + 1_usize;
        let Some(b_obj) = b.as_object() else {
            return Err(loi_400(
                format!("Bước {i}: phải là đối tượng {{\"model\", \"bat\"}}"),
                "invalid_request",
            ));
        };
        let Some(model) = b_obj
            .get("model")
            .and_then(Value::as_str)
            .filter(|s| mau_model_buoc_hop_le(s))
        else {
            return Err(loi_400(
                format!("Bước {i}: «model» phải có dạng <tiền tố>/<tên> (ASCII in được, không khoảng trắng)"),
                "invalid_request",
            ));
        };
        if model.starts_with("combo/") {
            return Err(loi_400(
                format!("Bước {i}: không lồng combo trong combo"),
                "invalid_request",
            ));
        }
        let bat = match b_obj.get("bat") {
            None => true,
            Some(Value::Bool(v)) => *v,
            Some(_) => {
                return Err(loi_400(
                    format!("Bước {i}: «bat» phải là true/false"),
                    "invalid_request",
                ));
            }
        };
        buoc_chuan.push(BuocCombo {
            model: model.to_string(),
            bat,
        });
    }

    let kha_nang = match obj.get("kha_nang") {
        None => vec!["chat".to_string()],
        Some(Value::Array(arr)) => {
            if arr.len() > TRAN_KHA_NANG {
                return Err(loi_400(
                    format!(
                        "«kha_nang» phải là danh sách (≤ {TRAN_KHA_NANG}) mã khả năng dạng chữ thường/số/«_»"
                    ),
                    "invalid_request",
                ));
            }
            let mut ds = Vec::with_capacity(arr.len());
            for x in arr {
                let Some(s) = x.as_str().filter(|s| ma_kha_nang_hop_le(s)) else {
                    return Err(loi_400(
                        format!(
                            "«kha_nang» phải là danh sách (≤ {TRAN_KHA_NANG}) mã khả năng dạng chữ thường/số/«_»"
                        ),
                        "invalid_request",
                    ));
                };
                if !ds.iter().any(|da| da == s) {
                    ds.push(s.to_string());
                }
            }
            ds
        }
        Some(_) => {
            return Err(loi_400(
                format!(
                    "«kha_nang» phải là danh sách (≤ {TRAN_KHA_NANG}) mã khả năng dạng chữ thường/số/«_»"
                ),
                "invalid_request",
            ));
        }
    };

    let mo_ta = match obj.get("mo_ta") {
        None => String::new(),
        Some(Value::String(s)) if s.chars().count() <= TRAN_MO_TA => s.trim().to_string(),
        Some(_) => {
            return Err(loi_400(
                format!("«mo_ta» phải là chuỗi ≤ {TRAN_MO_TA} ký tự"),
                "invalid_request",
            ));
        }
    };

    let nhom = match obj.get("nhom") {
        None | Some(Value::Null) => None,
        Some(v) => Some(kiem_nhom(v)?),
    };
    Ok(MucCombo {
        ten,
        mo_ta,
        kha_nang,
        buoc: buoc_chuan,
        nhom,
    })
}

/// Các vị trí của combo code. Vị trí không nêu là để trống.
fn kiem_nhom(v: &Value) -> Result<NhomCode, LoiApi> {
    let sai = |t: String| loi_400(t, "invalid_request");
    let o = v.as_object().ok_or_else(|| sai("«nhom» phải là đối tượng JSON".into()))?;
    if let Some(la) = o.keys().find(|k| *k != "so_vong" && *k != "ky_nang" && !NhomCode::VI_TRI.contains(&k.as_str())) {
        return Err(sai(format!("«nhom» không có vị trí «{la}» (xem GET /api/combo/vi-tri)")));
    }
    let mut ky_nang = BTreeMap::new();
    if let Some(v) = o.get("ky_nang") {
        let muc = v.as_object().ok_or_else(|| sai("«nhom.ky_nang» phải là đối tượng JSON".into()))?;
        for (vi_tri, v) in muc {
            if vi_tri != "viet" && !NhomCode::VI_TRI.contains(&vi_tri.as_str()) {
                return Err(sai(format!("«nhom.ky_nang» không có vị trí «{vi_tri}»")));
            }
            let ten = v.as_array().and_then(|a| {
                a.iter().map(|t| t.as_str().filter(|s| !s.trim().is_empty()).map(str::to_string))
                    .collect::<Option<Vec<_>>>()
            }).ok_or_else(|| sai(format!("«nhom.ky_nang.{vi_tri}» phải là danh sách tên kỹ năng không trống")))?;
            ky_nang.insert(vi_tri.clone(), ten);
        }
    }
    let ds = |vi_tri: &str| -> Result<Vec<String>, LoiApi> {
        let Some(v) = o.get(vi_tri) else { return Ok(Vec::new()) };
        let hop = v.as_array().filter(|a| a.len() <= TRAN_SO_BUOC).and_then(|a| {
            a.iter().map(|m| m.as_str().filter(|s| mau_model_buoc_hop_le(s) && !s.starts_with("combo/")).map(str::to_string)).collect::<Option<Vec<_>>>()
        });
        hop.ok_or_else(|| sai(format!("Vị trí «{vi_tri}» phải là danh sách tối đa {TRAN_SO_BUOC} model dạng <tiền tố>/<tên>, không lồng combo")))
    };
    let so_vong = match o.get("so_vong") {
        None => NhomCode::SO_VONG,
        Some(n) => n.as_u64().and_then(|n| u8::try_from(n).ok()).filter(|n| *n <= 3).ok_or_else(|| sai("«so_vong» phải là số từ 0 tới 3".into()))?,
    };
    Ok(NhomCode { ke_hoach: ds("ke_hoach")?, kiem: ds("kiem")?, soat: ds("soat")?, ky_nang, so_vong })
}

fn combo_to_json(cb: &MucCombo) -> Value {
    let buoc: Vec<Value> = cb
        .buoc
        .iter()
        .map(|b| json!({ "model": b.model, "bat": b.bat }))
        .collect();
    let mut ra = json!({
        "ten": cb.ten,
        "mo_ta": cb.mo_ta,
        "kha_nang": cb.kha_nang,
        "buoc": buoc,
    });
    if let Some(n) = &cb.nhom {
        ra["nhom"] = json!({"ke_hoach": n.ke_hoach, "kiem": n.kiem, "soat": n.soat, "ky_nang": n.ky_nang, "so_vong": n.so_vong});
    }
    ra
}

fn doc_combo_tho(data_dir: &Path) -> Result<Map<String, Value>, String> {
    let p = kho::duong_an_toan_trong_goc(data_dir, "combo.json")?;
    let raw = match fs::read(&p) {
        Ok(b) => b,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Map::new()),
        Err(e) => return Err(format!("Không đọc được combo.json: {e}")),
    };
    let val: Value =
        serde_json::from_slice(&raw).map_err(|_| "combo.json hỏng định dạng JSON".to_string())?;
    match val {
        Value::Object(map) => Ok(map),
        _ => Err("combo.json hỏng: cần dạng đối tượng JSON".to_string()),
    }
}

fn doc_tat_ca_hop_le(data_dir: &Path) -> (BTreeMap<String, MucCombo>, usize) {
    let raw = match doc_combo_tho(data_dir) {
        Ok(m) => m,
        Err(e) => {
            tracing::warn!(loi = %e, "combo.json không đọc được, coi như chưa có combo");
            return (BTreeMap::new(), 1_usize);
        }
    };
    let mut ra = BTreeMap::new();
    let mut hong: usize = 0;
    for (ten, muc) in raw {
        match kiem_hinh_dang(&ten, &muc) {
            Ok(cb) => {
                ra.insert(ten, cb);
            }
            Err(_) => {
                hong += 1_usize;
            }
        }
    }
    (ra, hong)
}

fn nap_snapshot_day_du(state: &AppState) -> ThongTinSnapshot {
    let mut snap = kho::nap_snapshot_va_model(&state.cau_hinh.data_dir);
    state.nha_cung_cap.gop_vao_snapshot(&mut snap);
    snap
}

fn phan_giai_buoc(
    snap: &ThongTinSnapshot,
    snap_rs: &SnapshotSoModule,
    model: &str,
) -> Result<(String, Option<String>), &'static str> {
    let mut kq = chon_module_cho_model(snap_rs, model, &[]);
    if let KetQuaChonModule::Ok { ref id, .. } = kq
        && let Some(cd) = snap.model_cai_dat.get(id)
        && !cd.tat.is_empty()
    {
        kq = chon_module_cho_model(snap_rs, model, &cd.tat);
    }
    match kq {
        KetQuaChonModule::Ok { id, tien_to } => Ok((id, tien_to)),
        KetQuaChonModule::Loi { code, .. } => Err(code),
    }
}

fn ten_model_day_du(tien_to: &str, id_model: &str) -> String {
    let prefix = format!("{tien_to}/");
    if id_model.starts_with(&prefix) {
        id_model.to_string()
    } else {
        format!("{prefix}{id_model}")
    }
}

fn model_co_trong_so(snap: &ThongTinSnapshot, mod_id: &str, tien_to: Option<&str>, model: &str) -> Option<bool> {
    let ds = snap.model_so.get(mod_id)?;
    let tt = tien_to
        .or_else(|| snap.catalog.get(mod_id).map(|c| c.tien_to.as_str()))
        .or_else(|| snap.tu_xa.get(mod_id).map(|t| t.tien_to.as_str()))?;
    let tim_thay = ds.iter().any(|m| m.con && ten_model_day_du(tt, &m.id) == model);
    Some(tim_thay)
}

// ───────────── router quản trị /api/combo ─────────────

/// Dựng router cho nhóm `/api/combo` (toàn bộ bắt buộc quyền quản trị).
pub fn tao_router() -> Router<AppState> {
    Router::new()
        .route("/api/combo", any(dispatch_goc))
        .route("/api/combo/{*duong}", any(dispatch_con))
}

fn loi_405(duong: &str, phuong_thuc: &Method, allow: &str) -> Response {
    loi_no_store(
        LoiApi::new(
            405_u16,
            format!("{phuong_thuc} {duong}: phương thức không được hỗ trợ"),
            None,
            Some("method_not_allowed"),
        )
        .voi_tieu_de("Allow", allow),
    )
}

async fn dispatch_goc(State(state): State<AppState>, req: Request) -> Response {
    if let Err(e) = can_quan_tri(&state, &req) {
        return loi_no_store(e);
    }
    if *req.method() != Method::GET {
        return loi_405("/api/combo", req.method(), "GET");
    }
    let (tat_ca, hong) = doc_tat_ca_hop_le(&state.cau_hinh.data_dir);
    let combos: Vec<Value> = tat_ca.values().map(combo_to_json).collect();
    json_no_store(json!({
        "combos": combos,
        "so_muc_hong": hong,
    }))
}

async fn dispatch_con(State(state): State<AppState>, req: Request) -> Response {
    if let Err(e) = can_quan_tri(&state, &req) {
        return loi_no_store(e);
    }
    let raw_duong = req
        .uri()
        .path()
        .strip_prefix("/api/combo/")
        .unwrap_or("");
    let duong = percent_decode_path(raw_duong);
    let method = req.method().clone();

    if duong == "trang-thai" && method == Method::GET {
        return xu_ly_trang_thai(&state);
    }
    if duong == "goi-y" && method == Method::GET {
        return xu_ly_goi_y(&state);
    }
    if duong == "vi-tri" && method == Method::GET {
        return json_no_store(super::combo_code::gioi_thieu());
    }

    match method {
        Method::GET => xu_ly_lay_mot(&state, &duong),
        Method::PUT => xu_ly_cap_nhat(&state, &duong, req).await,
        Method::DELETE => xu_ly_xoa(&state, &duong),
        _ => loi_405(req.uri().path(), &method, "GET, PUT, DELETE"),
    }
}

fn xu_ly_trang_thai(state: &AppState) -> Response {
    let snap = nap_snapshot_day_du(state);
    let snap_rs = snap.thanh_snapshot_chon_model();
    let (tat_ca, _) = doc_tat_ca_hop_le(&state.cau_hinh.data_dir);
    let now = Instant::now();
    let nghi_giay = thoi_gian_nghi_cau_chi();
    let cb_state = &state.quan_tri.combo;

    let mut trang_thai = Vec::with_capacity(tat_ca.len());
    for (ten, cb) in tat_ca {
        let mut buoc_ra = Vec::with_capacity(cb.buoc.len());
        for b in &cb.buoc {
            match phan_giai_buoc(&snap, &snap_rs, &b.model) {
                Err(code) => {
                    buoc_ra.push(json!({
                        "model": b.model,
                        "bat": b.bat,
                        "module": Value::Null,
                        "dung_duoc": false,
                        "ly_do": code,
                    }));
                }
                Ok((mod_id, _)) => {
                    let cau_chi = giu(&cb_state.cau_chi).cua_module(&mod_id, now, nghi_giay);
                    let ha_bac = giu(&cb_state.han_muc).cua_buoc(&mod_id, &b.model, now);
                    let ly_do = if b.bat {
                        Value::Null
                    } else {
                        Value::String("buoc_tat".to_string())
                    };
                    buoc_ra.push(json!({
                        "model": b.model,
                        "bat": b.bat,
                        "module": mod_id,
                        "dung_duoc": b.bat,
                        "ly_do": ly_do,
                        "cau_chi": cau_chi,
                        "ha_bac": ha_bac,
                    }));
                }
            }
        }
        let so_phien_dinh = giu(&cb_state.dinh_phien).count_for_combo(&ten, now);
        trang_thai.push(json!({
            "ten": ten,
            "mo_ta": cb.mo_ta,
            "kha_nang": cb.kha_nang,
            "buoc": buoc_ra,
            "so_phien_dinh": so_phien_dinh,
        }));
    }

    json_no_store(json!({ "trang_thai": trang_thai }))
}

fn xu_ly_goi_y(state: &AppState) -> Response {
    let snap = nap_snapshot_day_du(state);
    let mut ung_vien: Vec<Value> = Vec::new();
    let mut bo_qua: Vec<Value> = Vec::new();

    for mod_id in &snap.dang_chay {
        let la_dung_san = state.nha_cung_cap.tim(mod_id).is_some();
        let cat = snap.catalog.get(mod_id);
        let la_ai = la_dung_san || cat.is_some_and(|c| c.loai.as_deref() == Some("ai"));
        if !la_ai {
            continue;
        }
        let (ten_module, tien_to, cung_cap) = if let Some(c) = cat {
            (c.ten.clone(), c.tien_to.clone(), c.cung_cap.clone())
        } else if let Some(ncc) = state.nha_cung_cap.tim(mod_id) {
            (ncc.ten().to_string(), ncc.tien_to().to_string(), ncc.cung_cap())
        } else {
            continue;
        };
        if !cung_cap.iter().any(|k| k == "chat") {
            bo_qua.push(json!({
                "module_id": mod_id,
                "ly_do": "không có khả năng chat",
            }));
            continue;
        }
        let tat: &[String] = snap
            .model_cai_dat
            .get(mod_id)
            .map(|c| c.tat.as_slice())
            .unwrap_or(&[]);
        let model_dau = snap.model_so.get(mod_id).and_then(|ds| {
            ds.iter().filter(|m| m.con).find_map(|m| {
                let full = ten_model_day_du(&tien_to, &m.id);
                if tat.iter().any(|t| t == &full || t == &m.id) {
                    None
                } else {
                    Some(full)
                }
            })
        });
        let Some(model) = model_dau else {
            bo_qua.push(json!({
                "module_id": mod_id,
                "ly_do": "không có model nào trong /v1/models",
            }));
            continue;
        };
        ung_vien.push(json!({
            "model": model,
            "module_id": mod_id,
            "ten_module": ten_module,
            "nhom": "",
            "ten_nhom": "",
            "la_codex": state.nha_cung_cap.tim(mod_id).is_some_and(|n| n.lien_ket().is_some_and(|l| l.duong() == "codex")),
        }));
    }

    ung_vien.sort_by_cached_key(|v| {
        let id = v["module_id"].as_str().unwrap_or("");
        let het = state.nha_cung_cap.tim(id).is_some_and(|n| !n.con_tra_loi());
        (het, v["la_codex"] != json!(true), v["ten_module"].as_str().unwrap_or("").to_string())
    });

    json_no_store(json!({
        "goi_y": ung_vien,
        "bo_qua": bo_qua,
        "nguyen_tac": "Nơi còn lượt trước, nơi hết lượt sau; trong mỗi phần thì Codex trước, web sau.",
    }))
}

fn xu_ly_lay_mot(state: &AppState, ten: &str) -> Response {
    let ten = match kiem_ten(ten) {
        Ok(t) => t,
        Err(e) => return loi_no_store(e),
    };
    let (tat_ca, _) = doc_tat_ca_hop_le(&state.cau_hinh.data_dir);
    match tat_ca.get(&ten) {
        Some(cb) => json_no_store(combo_to_json(cb)),
        None => loi_no_store(LoiApi::new(
            404_u16,
            "Không tìm thấy combo",
            Some("not_found_error"),
            Some("not_found"),
        )),
    }
}

async fn xu_ly_cap_nhat(state: &AppState, ten: &str, req: Request) -> Response {
    let map = match doc_than_json_mac_dinh(state, req).await {
        Ok(m) => m,
        Err(e) => return loi_no_store(e),
    };
    let body_val = Value::Object(map);
    let cb = match kiem_hinh_dang(ten, &body_val) {
        Ok(c) => c,
        Err(e) => return loi_no_store(e),
    };

    let snap = nap_snapshot_day_du(state);
    if snap.tim_theo_tien_to(&cb.ten).is_some() {
        return loi_no_store(loi_400(
            "Tên combo trùng tiền tố của một module đang có",
            "invalid_name",
        ));
    }

    let snap_rs = snap.thanh_snapshot_chon_model();
    let mut bo_qua: Vec<Value> = Vec::new();
    for (idx, b) in cb.buoc.iter().enumerate() {
        let i = idx + 1_usize;
        match phan_giai_buoc(&snap, &snap_rs, &b.model) {
            Err(code) => {
                bo_qua.push(json!({ "buoc": i, "ly_do": code }));
            }
            Ok((mod_id, tien_to)) => {
                if model_co_trong_so(&snap, &mod_id, tien_to.as_deref(), &b.model) == Some(false) {
                    bo_qua.push(json!({ "buoc": i, "ly_do": "model_khong_co" }));
                }
            }
        }
    }

    if let Some(nhom) = &cb.nhom {
        for (vi_tri, ds) in &nhom.ky_nang {
            for (i, ten) in ds.iter().enumerate() {
                if !crate::ky_nang::ton_tai_trong_kho(&state.cau_hinh.data_dir, ten) {
                    return loi_no_store(loi_400(
                        format!("«nhom.ky_nang.{vi_tri}»: kỹ năng thứ {} không có trong kho hoặc bị hỏng.", i + 1),
                        "unknown_skill",
                    ));
                }
            }
        }
    }

    let combo_val = combo_to_json(&cb);
    let ghi_kq = {
        let _khoa = giu(&state.quan_tri.combo.khoa_tep);
        match doc_combo_tho(&state.cau_hinh.data_dir) {
            Err(e) => Err(LoiApi::new(
                500_u16,
                format!("Không lưu được combo: {e} — khôi phục hoặc xoá tệp combo.json hỏng"),
                Some("server_error"),
                Some("store_unreadable"),
            )),
            // Nơi sửa combo mà không biết phần nhóm (form cũ, script) thì từ chối, đừng lẳng lặng biến combo code thành combo thường.
            Ok(tat_ca) if body_val.get("nhom").is_none() && tat_ca.get(&cb.ten).is_some_and(|c| c["nhom"].is_object()) => Err(loi_400(
                "Combo này là combo code: gửi kèm «nhom», hoặc «nhom»: null nếu muốn đổi thành combo thường",
                "group_required",
            )),
            Ok(mut tat_ca) => {
                tat_ca.insert(cb.ten.clone(), combo_val.clone());
                let duong_tep =
                    kho::duong_an_toan_trong_goc(&state.cau_hinh.data_dir, "combo.json")
                        .map_err(|e| {
                            LoiApi::new(
                                500_u16,
                                format!("Không lưu được combo: {e}"),
                                Some("server_error"),
                                Some("store_unreadable"),
                            )
                        });
                match duong_tep {
                    Err(e) => Err(e),
                    Ok(p) => match serde_json::to_vec_pretty(&Value::Object(tat_ca)) {
                        Err(e) => Err(LoiApi::new(
                            500_u16,
                            format!("Không lưu được combo: {e}"),
                            Some("server_error"),
                            Some("internal_error"),
                        )),
                        Ok(raw) => ghi_nguyen_tu_quyen(&p, &raw, 0o600).map_err(|e| {
                            LoiApi::new(
                                500_u16,
                                format!("Không lưu được combo: {e}"),
                                Some("server_error"),
                                Some("internal_error"),
                            )
                        }),
                    },
                }
            }
        }
    };

    if let Err(e) = ghi_kq {
        return loi_no_store(e);
    }

    ghi_log_combo(
        state,
        "thong_tin",
        &format!("Lưu combo «{}» với {} bước", cb.ten, cb.buoc.len()),
        &[
            ("ten", Value::String(cb.ten.clone())),
            ("so_buoc", Value::Number((cb.buoc.len() as u64).into())),
            ("so_bo_qua", Value::Number((bo_qua.len() as u64).into())),
        ],
    );

    json_no_store(json!({
        "ok": true,
        "combo": combo_val,
        "bo_qua": bo_qua,
    }))
}

fn xu_ly_xoa(state: &AppState, ten: &str) -> Response {
    let ten = match kiem_ten(ten) {
        Ok(t) => t,
        Err(e) => return loi_no_store(e),
    };

    let xoa_kq = {
        let _khoa = giu(&state.quan_tri.combo.khoa_tep);
        match doc_combo_tho(&state.cau_hinh.data_dir) {
            Err(e) => Err(LoiApi::new(
                500_u16,
                format!("Không xoá được combo: {e} — khôi phục hoặc xoá tệp combo.json hỏng"),
                Some("server_error"),
                Some("store_unreadable"),
            )),
            Ok(mut tat_ca) => {
                if tat_ca.remove(&ten).is_none() {
                    Err(LoiApi::new(
                        404_u16,
                        "Không tìm thấy combo",
                        Some("not_found_error"),
                        Some("not_found"),
                    ))
                } else {
                    match kho::duong_an_toan_trong_goc(&state.cau_hinh.data_dir, "combo.json") {
                        Err(e) => Err(LoiApi::new(
                            500_u16,
                            format!("Không xoá được combo: {e}"),
                            Some("server_error"),
                            Some("store_unreadable"),
                        )),
                        Ok(p) => match serde_json::to_vec_pretty(&Value::Object(tat_ca)) {
                            Err(e) => Err(LoiApi::new(
                                500_u16,
                                format!("Không xoá được combo: {e}"),
                                Some("server_error"),
                                Some("internal_error"),
                            )),
                            Ok(raw) => ghi_nguyen_tu_quyen(&p, &raw, 0o600).map_err(|e| {
                                LoiApi::new(
                                    500_u16,
                                    format!("Không xoá được combo: {e}"),
                                    Some("server_error"),
                                    Some("internal_error"),
                                )
                            }),
                        },
                    }
                }
            }
        }
    };

    if let Err(e) = xoa_kq {
        return loi_no_store(e);
    }

    ghi_log_combo(
        state,
        "thong_tin",
        &format!("Xoá combo «{ten}»"),
        &[("ten", Value::String(ten))],
    );

    json_no_store(json!({ "ok": true }))
}

// ───────────── chạy combo /v1/chat/completions ─────────────

#[derive(Debug, Clone)]
struct BuocUngVien {
    module: String,
    tien_to: Option<String>,
    model: String,
    cuoi: bool,
}

enum ThanBuoc {
    Bytes(Vec<u8>),
    Sse(Vec<Vec<u8>>),
}

enum KetQuaThu {
    HetGio,
    PhanHoi {
        ma: u16,
        headers: HeaderMap,
        than: ThanBuoc,
    },
}

struct LoiBuoc {
    ma: u16,
    headers: HeaderMap,
    body: Vec<u8>,
    module: String,
    model: String,
}

fn che_than_loi(state: &AppState, raw: &[u8]) -> Vec<u8> {
    let slice = if raw.len() > TRAN_THAN_LOI {
        &raw[..TRAN_THAN_LOI]
    } else {
        raw
    };
    if let Ok(mut j) = serde_json::from_slice::<Value>(slice)
        && let Some(tin) = j
            .as_object()
            .and_then(|o| o.get("error"))
            .and_then(Value::as_object)
            .and_then(|e| e.get("message"))
            .and_then(Value::as_str)
            .map(str::to_string)
    {
        let da_che = state.xac_thuc_web.che_chuoi_nhat_ky(state, &tin);
        if da_che != tin
            && let Some(err_obj) = j.get_mut("error").and_then(Value::as_object_mut)
        {
            err_obj.insert("message".to_string(), Value::String(da_che));
            if let Ok(out) = serde_json::to_vec(&j) {
                return out;
            }
        }
        return slice.to_vec();
    }
    let text = String::from_utf8_lossy(slice);
    state
        .xac_thuc_web
        .che_chuoi_nhat_ky(state, &text)
        .into_bytes()
}

fn loi_api_sang_phan_hoi(loi: &LoiApi) -> (u16, HeaderMap, Vec<u8>) {
    let tl = than_loi(
        loi.ma,
        &loi.thong_diep,
        loi.loai.as_deref(),
        loi.code.as_deref(),
    );
    let code_json = match tl.code {
        MaLoi::Chuoi(s) => Value::String(s),
        MaLoi::So(n) => Value::Number(n.into()),
    };
    let val = json!({
        "error": {
            "message": tl.message,
            "type": tl.kind,
            "code": code_json,
        }
    });
    let mut hdrs = HeaderMap::new();
    hdrs.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/json"),
    );
    for (ten, gia_tri) in &loi.tieu_de {
        if let (Ok(name), Ok(hv)) = (
            HeaderName::from_bytes(ten.as_bytes()),
            HeaderValue::from_str(gia_tri),
        ) {
            hdrs.insert(name, hv);
        }
    }
    let body = serde_json::to_vec(&val).unwrap_or_else(|_| {
        b"{\"error\":{\"message\":\"Upstream error\",\"type\":\"api_error\",\"code\":\"upstream_error\"}}"
            .to_vec()
    });
    (loi.ma, hdrs, body)
}

fn gan_tieu_de_combo(
    dst: &mut HeaderMap,
    src: &HeaderMap,
    ten_combo: &str,
    route: &str,
    duong: &[String],
) {
    let mut hop_dong: Vec<String> = Vec::new();
    for val in src.get_all(header::CONNECTION) {
        if let Ok(s) = val.to_str() {
            for tok in s.split(',') {
                let t = tok.trim();
                if !t.is_empty() {
                    hop_dong.push(t.to_ascii_lowercase());
                }
            }
        }
    }
    for (k, v) in src {
        let lower = k.as_str();
        if HEADER_BO_COMBO
            .iter()
            .any(|b| lower.eq_ignore_ascii_case(b))
            || hop_dong.iter().any(|b| lower.eq_ignore_ascii_case(b))
        {
            continue;
        }
        dst.append(k.clone(), v.clone());
    }
    if let Ok(hv) = HeaderValue::from_str(route) {
        dst.insert("x-web2api-route", hv);
    }
    if let Ok(hv) = HeaderValue::from_str(ten_combo) {
        dst.insert("x-web2api-combo", hv);
    }
    let refs: Vec<&str> = duong.iter().map(String::as_str).collect();
    let duong_hdr = cat_duong(&refs, NOI_DUONG, TRAN_DUONG_TIEU_DE);
    if let Ok(hv) = HeaderValue::from_str(&duong_hdr) {
        dst.insert("x-web2api-duong", hv);
    }
}

/// Việc của đường `/v1` đang gọi: mã khả năng, tên hiện trong lỗi, và phần cuối của đường gửi tới module từ xa.
#[derive(Clone, Copy)]
pub struct ViecCombo {
    pub ma: &'static str,
    pub ten: &'static str,
    pub duong_cuoi: &'static str,
}

pub const CHAT: ViecCombo = ViecCombo { ma: "chat", ten: "trò chuyện", duong_cuoi: "chat/completions" };

fn tra_loi_thanh_cong(
    state: &AppState,
    ten: &str,
    b: &BuocUngVien,
    ma: u16,
    src_headers: &HeaderMap,
    than: ThanBuoc,
    duong: &[String],
    viec: ViecCombo,
) -> Response {
    let status = StatusCode::from_u16(ma).unwrap_or(StatusCode::OK);
    let mut resp = match than {
        ThanBuoc::Sse(khucs) => {
            let mut body = Vec::new();
            for k in khucs {
                body.extend_from_slice(&k);
            }
            let mut r = (status, body).into_response();
            let hdrs = r.headers_mut();
            hdrs.insert(
                header::CONTENT_TYPE,
                HeaderValue::from_static("text/event-stream; charset=utf-8"),
            );
            hdrs.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-cache"));
            hdrs.insert("x-accel-buffering", HeaderValue::from_static("no"));
            r
        }
        ThanBuoc::Bytes(raw) => {
            let final_body = if ma == 200_u16 && viec.ma == CHAT.ma {
                chuan_hoa_chat_thuong(&raw)
            } else {
                raw
            };
            let ct_goc = src_headers
                .get(header::CONTENT_TYPE)
                .and_then(|v| v.to_str().ok())
                .unwrap_or("application/json")
                .split(';')
                .next()
                .unwrap_or("application/json")
                .trim();
            let ct_sach = lam_sach_content_type(ct_goc);
            let mut r = (status, final_body).into_response();
            if let Ok(hv) = HeaderValue::from_str(&ct_sach) {
                r.headers_mut().insert(header::CONTENT_TYPE, hv);
            }
            r
        }
    };

    gan_tieu_de_combo(resp.headers_mut(), src_headers, ten, &b.model, duong);

    let tom_tat_duong = if duong.is_empty() {
        "—".to_string()
    } else {
        duong.join(NOI_DUONG)
    };
    ghi_log_combo(
        state,
        "thong_tin",
        &format!("Combo {ten}: đường đi: {tom_tat_duong}"),
        &[
            ("combo", Value::String(ten.to_string())),
            ("route", Value::String(b.model.clone())),
            ("viec", Value::String(viec.ma.to_string())),
        ],
    );
    resp
}

fn tra_loi_buoc(state: &AppState, ten: &str, ket: LoiBuoc, duong: &[String], viec: ViecCombo) -> Response {
    let status = StatusCode::from_u16(ket.ma).unwrap_or(StatusCode::BAD_GATEWAY);
    let mut resp = (status, ket.body).into_response();
    let ct_goc = ket
        .headers
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("application/json")
        .split(';')
        .next()
        .unwrap_or("application/json")
        .trim();
    let ct_sach = lam_sach_content_type(ct_goc);
    if let Ok(hv) = HeaderValue::from_str(&ct_sach) {
        resp.headers_mut().insert(header::CONTENT_TYPE, hv);
    } else {
        resp.headers_mut().insert(
            header::CONTENT_TYPE,
            HeaderValue::from_static("application/json"),
        );
    }
    gan_tieu_de_combo(resp.headers_mut(), &ket.headers, ten, &ket.model, duong);
    let tom_tat_duong = if duong.is_empty() {
        "—".to_string()
    } else {
        duong.join(NOI_DUONG)
    };
    ghi_log_combo(
        state,
        "thong_tin",
        &format!("Combo {ten}: đường đi: {tom_tat_duong}"),
        &[
            ("combo", Value::String(ten.to_string())),
            ("route", Value::String(ket.model)),
            ("viec", Value::String(viec.ma.to_string())),
        ],
    );
    resp
}

fn loi_het_gio(ten: &str, toi_da: f64) -> Response {
    LoiApi::new(
        504_u16,
        format!(
            "Combo «{ten}» vượt trần thời gian tổng {toi_da} giây (WEB2API_COMBO_TOI_DA_GIAY)"
        ),
        Some("api_error"),
        Some("combo_timeout"),
    )
    .voi_tieu_de("x-web2api-combo", ten)
    .into_response()
}

fn loi_khong_con_buoc(ten: &str, ly_do: &[String], viec: ViecCombo) -> Response {
    LoiApi::new(
        503_u16,
        format!(
            "Combo «{ten}» không còn bước nào dùng được cho «{}» ({}). Xem GET /api/combo/trang-thai.",
            viec.ma,
            ly_do.join("; ")
        ),
        Some("server_error"),
        Some("no_available_routes"),
    )
    .voi_tieu_de("x-web2api-combo", ten)
    .into_response()
}

#[allow(clippy::too_many_arguments)]
async fn thu_mot_buoc(
    state: &AppState,
    snap: &ThongTinSnapshot,
    ten: &str,
    b: &BuocUngVien,
    than_goc: &Value,
    stream: bool,
    han: Instant,
    thu_lai_nhanh: f64,
    viec: ViecCombo,
) -> Option<KetQuaThu> {
    let mut than_buoc = than_goc.clone();
    if let Some(obj) = than_buoc.as_object_mut() {
        obj.insert("model".to_string(), Value::String(b.model.clone()));
    }
    let han_tokio = tokio::time::Instant::from_std(han);

    if let Some(ncc) = crate::rieng_tu::cong_ra(state, &b.module) {
        if viec.ma != CHAT.ma {
            return Some(match tokio::time::timeout_at(han_tokio, ncc.goi_kha_nang(viec.ma, &than_buoc)).await {
                Err(_) => KetQuaThu::HetGio,
                Ok(Ok(ph)) => {
                    let mut hdrs = HeaderMap::new();
                    for (ten_td, gt) in [(header::CONTENT_TYPE, Some(ph.kieu.as_str())), (header::RETRY_AFTER, ph.retry_after.as_deref())] {
                        if let Some(hv) = gt.and_then(|g| HeaderValue::from_str(g).ok()) {
                            hdrs.insert(ten_td, hv);
                        }
                    }
                    KetQuaThu::PhanHoi { ma: ph.ma, headers: hdrs, than: ThanBuoc::Bytes(ph.than) }
                }
                Ok(Err(loi)) => {
                    let (ma, headers, body) = loi_api_sang_phan_hoi(&loi);
                    KetQuaThu::PhanHoi { ma, headers, than: ThanBuoc::Bytes(body) }
                }
            });
        }
        let kq = tokio::time::timeout_at(han_tokio, ncc.chat(&than_buoc, stream)).await;
        return Some(match kq {
            Err(_) => KetQuaThu::HetGio,
            Ok(Ok(PhanHoiChat::Json(raw))) => {
                let mut hdrs = HeaderMap::new();
                hdrs.insert(
                    header::CONTENT_TYPE,
                    HeaderValue::from_static("application/json"),
                );
                KetQuaThu::PhanHoi {
                    ma: 200_u16,
                    headers: hdrs,
                    than: ThanBuoc::Bytes(raw),
                }
            }
            Ok(Ok(PhanHoiChat::Sse(khucs))) => KetQuaThu::PhanHoi {
                ma: 200_u16,
                headers: HeaderMap::new(),
                than: ThanBuoc::Sse(khucs),
            },
            Ok(Err(loi)) => {
                let (ma, hdrs, body) = loi_api_sang_phan_hoi(&loi);
                KetQuaThu::PhanHoi {
                    ma,
                    headers: hdrs,
                    than: ThanBuoc::Bytes(body),
                }
            }
        });
    }

    let Some(tx) = snap.tu_xa.get(&b.module) else {
        let (ma, hdrs, body) = loi_api_sang_phan_hoi(&LoiApi::new(
            501_u16,
            format!("Module «{}» chưa hỗ trợ trực tiếp trên máy chủ Rust.", b.module),
            Some("api_error"),
            Some("not_yet_ported"),
        ));
        return Some(KetQuaThu::PhanHoi {
            ma,
            headers: hdrs,
            than: ThanBuoc::Bytes(body),
        });
    };

    for lan in 1_u8..=2_u8 {
        let moc = Instant::now();
        let kq = crate::tuyen::gui_tu_xa_co_han(
            state, tx, b.tien_to.as_deref(), viec.duong_cuoi,
            crate::tuyen::ThanGui::Json(than_buoc.clone()), Some(han_tokio),
        )
        .await;
        match kq {
            Ok((ma, hdrs, body)) => {
                return Some(KetQuaThu::PhanHoi {
                    ma,
                    headers: hdrs,
                    than: ThanBuoc::Bytes(body),
                });
            }
            Err(loi) => {
                if loi.code.as_deref() == Some("combo_timeout") {
                    return Some(KetQuaThu::HetGio);
                }
                if loi.code.as_deref() == Some("circuit_open") {
                    return None;
                }
                let nhanh = moc.elapsed().as_secs_f64() <= thu_lai_nhanh;
                if lan == 1_u8
                    && nhanh
                    && loi.code.as_deref() == Some("upstream_unreachable")
                    && Instant::now() < han
                    && kiem_cau_chi_tu_xa(state, &b.module, viec.ma).is_ok()
                {
                    ghi_log_combo(
                        state,
                        "canh_bao",
                        &format!(
                            "Combo {ten}: bước {} rớt nhanh ({}), thử lại ngay 1 lần",
                            b.model,
                            loi.code.as_deref().unwrap_or("upstream_error")
                        ),
                        &[
                            ("combo", Value::String(ten.to_string())),
                            ("route", Value::String(b.model.clone())),
                            ("viec", Value::String(viec.ma.to_string())),
                        ],
                    );
                    continue;
                }
                let (ma, hdrs, body) = loi_api_sang_phan_hoi(&loi);
                return Some(KetQuaThu::PhanHoi {
                    ma,
                    headers: hdrs,
                    than: ThanBuoc::Bytes(body),
                });
            }
        }
    }

    let (ma, hdrs, body) = loi_api_sang_phan_hoi(&LoiApi::new(
        502_u16,
        format!("Bước {} của combo «{ten}» lỗi trước khi trả lời", b.model),
        Some("api_error"),
        Some("upstream_error"),
    ));
    Some(KetQuaThu::PhanHoi {
        ma,
        headers: hdrs,
        than: ThanBuoc::Bytes(body),
    })
}

pub(crate) fn kiem_cau_chi_tu_xa(
    state: &AppState,
    module: &str,
    viec: &str,
) -> Result<(), LoiApi> {
    let nghi = thoi_gian_nghi_cau_chi();
    let cc = giu(&state.quan_tri.combo.cau_chi);
    let now = Instant::now();
    if matches!(cc.trang_thai(module, viec, now, nghi), "mo" | "dang_tham_do") {
        return Err(cc.loi_dang_nghi(module, viec, now, nghi));
    }
    Ok(())
}

/// Giữ quyền thăm dò tới khi nhận đủ phản hồi hoặc lượt gọi bị huỷ.
pub(crate) struct GiuThamDo {
    quan_tri: std::sync::Arc<super::TrangThaiQuanTri>,
    module: String,
    viec: &'static str,
    active: bool,
    lan_mo: u64,
    da_ghi: bool,
    // Vé hàng đợi sống cùng lượt đã gửi: hủy future vì hết hạn tổng không trả vé
    // cho lượt xếp hàng trước khi kết quả được ghi vào cầu chì.
    ve: Option<crate::hang_doi_tu_xa::VeChay>,
    ma_dich: std::sync::Arc<std::sync::atomic::AtomicU16>,
}

impl GiuThamDo {
    fn moi(state: &AppState, module: String, viec: &'static str) -> Self {
        Self::moi_trong(std::sync::Arc::clone(&state.quan_tri), module, viec)
    }

    fn moi_trong(
        quan_tri: std::sync::Arc<super::TrangThaiQuanTri>,
        module: String,
        viec: &'static str,
    ) -> Self {
        Self {
            quan_tri,
            module,
            viec,
            active: true,
            lan_mo: 0,
            da_ghi: false,
            ve: None,
            ma_dich: std::sync::Arc::new(std::sync::atomic::AtomicU16::new(0)),
        }
    }

    pub(crate) fn chiem_tu_xa(
        state: &AppState,
        module: &str,
        viec: &'static str,
    ) -> Result<Self, LoiApi> {
        Self::chiem_tu_xa_luc(state, module, viec, Instant::now(), thoi_gian_nghi_cau_chi())
    }

    fn chiem_tu_xa_luc(
        state: &AppState,
        module: &str,
        viec: &'static str,
        now: Instant,
        nghi: f64,
    ) -> Result<Self, LoiApi> {
        Self::chiem_tu_xa_luc_trong(std::sync::Arc::clone(&state.quan_tri), module, viec, now, nghi)
    }

    fn chiem_tu_xa_luc_trong(
        quan_tri: std::sync::Arc<super::TrangThaiQuanTri>,
        module: &str,
        viec: &'static str,
        now: Instant,
        nghi: f64,
    ) -> Result<Self, LoiApi> {
        let mut cc = giu(&quan_tri.combo.cau_chi);
        let Some((loai, _)) = cc.chiem_tu_xa(module, viec, now, nghi) else {
            return Err(cc.loi_dang_nghi(module, viec, now, nghi));
        };
        let mut g = Self::moi_trong(std::sync::Arc::clone(&quan_tri), module.to_string(), viec);
        g.active = loai == "tham_do";
        g.lan_mo = cc.states.get(&(module.to_string(), viec.to_string()))
            .map_or(0, |st| st.so_lan_mo);
        Ok(g)
    }

    pub(crate) fn giu_ve(&mut self, ve: crate::hang_doi_tu_xa::VeChay) {
        self.ve = Some(ve);
    }

    pub(crate) fn ghi_ma_dich(&self, ma: u16) {
        self.ma_dich.store(ma, std::sync::atomic::Ordering::SeqCst);
    }

    pub(crate) fn ma_dich(&self) -> Option<u16> {
        match self.ma_dich.load(std::sync::atomic::Ordering::SeqCst) {
            0 => None,
            ma => Some(ma),
        }
    }

    pub(crate) fn ghi_ket_qua(&mut self, ma: u16) {
        if self.da_ghi {
            self.ve = None;
            return;
        }
        self.da_ghi = true;
        let mut cc = giu(&self.quan_tri.combo.cau_chi);
        // Kết quả đến muộn của lượt cũ không được đóng mạch hay giành lượt thăm dò.
        if let Some(st) = cc.states.get(&(self.module.clone(), self.viec.to_string()))
            && (st.so_lan_mo != self.lan_mo || (!self.active && st.trang_thai != TrangThaiMo::Dong))
        {
            self.active = false;
            drop(cc);
            self.ve = None;
            return;
        }
        if phan_loai(ma) == "thanh_cong" {
            if cc.record_success(&self.module, self.viec) {
                tracing::info!(module = %self.module, viec = %self.viec, "Cầu chì ĐÓNG");
            }
            self.active = false;
        } else if self.active && (400..500).contains(&ma) {
            // 4xx/429 là kết quả trung tính: chỉ nhả quyền thăm dò bằng tha, mạch chờ lượt kế,
            // không sửa mốc mở mạch, chuỗi lỗi hay mức nghỉ, không ghi thành công.
            cc.tha(&self.module, self.viec);
            self.active = false;
        } else if (500..600).contains(&ma) {
            if let Some((so_loi, ma_mo)) = cc.ghi_loi_tu_xa(
                &self.module, self.viec, ma, &format!("Lỗi dịch vụ từ xa (HTTP {ma})"), false,
                nguong_cau_chi(), Instant::now(),
            ) {
                tracing::warn!(module = %self.module, viec = %self.viec, so_loi, ma = ma_mo, "Cầu chì MỞ");
            }
            self.active = false;
        }
        // Cập nhật mạch hoặc nhả quyền thăm dò xong mới trả vé, kể cả kết quả trung tính.
        if self.active {
            cc.tha(&self.module, self.viec);
            self.active = false;
        }
        drop(cc);
        self.ve = None;
    }

    fn bo_giu(&mut self) {
        self.active = false;
    }
}

impl Drop for GiuThamDo {
    fn drop(&mut self) {
        if self.active {
            giu(&self.quan_tri.combo.cau_chi).tha(&self.module, self.viec);
        }
    }
}

/// Chạy một yêu cầu `/v1` thân JSON qua một combo; mỗi việc giữ cầu chì và hạn mức riêng.
#[allow(clippy::too_many_arguments)]
pub async fn chay_combo(
    state: &AppState,
    snap: &ThongTinSnapshot,
    danh_tinh: &DanhTinh,
    headers: &HeaderMap,
    than: Value,
    stream: bool,
    ten: &str,
    viec: ViecCombo,
) -> Response {
    if let Err(e) = kiem_tra_pham_vi(danh_tinh, &[viec.ma], None, Some(snap)) {
        return e.into_response();
    }

    let Some(cb) = snap.combos.get(ten) else {
        return LoiApi::new(
            404_u16,
            format!("Không có combo '{ten}' (xem GET /v1/models)."),
            Some("invalid_request_error"),
            Some("model_not_found"),
        )
        .into_response();
    };
    let toi_da = toi_da_giay();
    chay_buoc(state, snap, danh_tinh, headers, than, stream, ten, &cb.buoc, viec, cong_giay(Instant::now(), toi_da), toi_da).await
}

/// Thử lần lượt một danh sách model: quyền của người gọi, cầu chì, hạn mức và phiên dính như nhau dù là bước của combo thường hay một
/// vị trí của combo code. `ten` là tên ghi nhật ký và khoá phiên dính; `han` là hạn chung, `toi_da` chỉ để ghi vào lời báo quá giờ.
#[allow(clippy::too_many_arguments)]
pub(super) async fn chay_buoc(
    state: &AppState,
    snap: &ThongTinSnapshot,
    danh_tinh: &DanhTinh,
    headers: &HeaderMap,
    than: Value,
    stream: bool,
    ten: &str,
    cac_buoc: &[BuocCombo],
    viec: ViecCombo,
    han: Instant,
    toi_da: f64,
) -> Response {
    let snap_rs = snap.thanh_snapshot_chon_model();
    let mut hop_le: Vec<BuocUngVien> = Vec::new();
    let mut ly_do: Vec<String> = Vec::new();
    let mut co_remote_bo_qua_stream = false;
    let mut loi_pham_vi: Option<LoiApi> = None;

    for (idx, b) in cac_buoc.iter().enumerate() {
        let so_buoc = idx + 1_usize;
        if !b.bat {
            ly_do.push(format!("bước {so_buoc}: buoc_tat"));
            continue;
        }
        let (mod_id, tien_to) = match phan_giai_buoc(snap, &snap_rs, &b.model) {
            Ok(kq) => kq,
            Err(code) => {
                ly_do.push(format!("bước {so_buoc}: {code}"));
                continue;
            }
        };
        if let Some((cung_cap, _)) = snap.kha_nang_module(&mod_id) {
            let co_refs: Vec<&str> = cung_cap.iter().map(String::as_str).collect();
            if kiem_kha_nang(&co_refs, &mod_id, viec.ten, &[viec.ma]).is_err() {
                ly_do.push(format!("bước {so_buoc}: capability_not_supported"));
                continue;
            }
        }
        if let Err(e) = kiem_tra_pham_vi(danh_tinh, &[viec.ma], Some(&mod_id), Some(snap)) {
            ly_do.push(format!("bước {so_buoc}: insufficient_scope"));
            if loi_pham_vi.is_none() {
                loi_pham_vi = Some(e);
            }
            continue;
        }
        if state.nha_cung_cap.tim(&mod_id).is_none() {
            match snap.tu_xa.get(&mod_id) {
                Some(tx) => {
                    if !tx.bat {
                        ly_do.push(format!("bước {so_buoc}: module_disabled"));
                        continue;
                    }
                    if stream {
                        co_remote_bo_qua_stream = true;
                        ly_do.push(format!("bước {so_buoc}: not_yet_ported"));
                        continue;
                    }
                }
                None => {
                    ly_do.push(format!("bước {so_buoc}: not_yet_ported"));
                    continue;
                }
            }
        }
        hop_le.push(BuocUngVien {
            module: mod_id,
            tien_to,
            model: b.model.clone(),
            cuoi: false,
        });
    }

    if hop_le.is_empty() {
        if let Some(loi) = loi_pham_vi {
            return loi.into_response();
        }
        if stream && co_remote_bo_qua_stream {
            return LoiApi::new(
                501_u16,
                "Truyền dòng SSE cho /v1/chat/completions qua module từ xa chưa hỗ trợ trên máy chủ Rust.",
                Some("api_error"),
                Some("not_yet_ported"),
            )
            .voi_tieu_de("x-web2api-combo", ten)
            .into_response();
        }
        return loi_khong_con_buoc(ten, &ly_do, viec);
    }

    let nguong = nguong_cau_chi();
    let nghi_giay = thoi_gian_nghi_cau_chi();
    let dinh_giay = thoi_gian_dinh_phien();
    let thu_lai_nhanh = thu_lai_nhanh_giay();

    let x_user = headers.get("x-user").and_then(|v| v.to_str().ok());
    // Lượt phụ của combo code (tên có «#») mỗi lần một nội dung: dính phiên chỉ đẩy phiên của người khác ra.
    let khoa_phien = if ten.contains('#') { None } else { BoDinhPhien::lay_khoa_phien(&than, x_user) };
    let cb_state = &state.quan_tri.combo;

    // Xếp thứ tự: tốt (kèm bước dính lên đầu) → hạ bậc → cầu chì mở/đang thăm dò.
    // NV196b: nếu không còn bước nào khoẻ hẳn (đóng + không hạ bậc), thử lại thứ tự gốc.
    let now_xep = Instant::now();
    let mut tot = Vec::new();
    let mut ha = Vec::new();
    let mut chan = Vec::new();
    let mut co_khoe = false;

    for buoc in &mut hop_le {
        let tt = giu(&cb_state.cau_chi).trang_thai(&buoc.module, viec.ma, now_xep, nghi_giay);
        if tt == "mo" || tt == "dang_tham_do" {
            buoc.cuoi = true;
            chan.push(buoc.clone());
        } else if giu(&cb_state.han_muc).dang_ha(&buoc.module, &buoc.model, viec.ma, now_xep) {
            ha.push(buoc.clone());
        } else {
            tot.push(buoc.clone());
            if tt == "dong" {
                co_khoe = true;
            }
        }
    }

    let mut hang = if !co_khoe {
        ghi_log_combo(
            state,
            "canh_bao",
            &format!(
                "Combo {ten}: lọc sạch → thử danh sách gốc ({} bước: {} hạ bậc, {} cầu chì, {} nửa mở)",
                hop_le.len(),
                ha.len(),
                chan.len(),
                tot.len()
            ),
            &[
                ("combo", Value::String(ten.to_string())),
                ("viec", Value::String(viec.ma.to_string())),
            ],
        );
        hop_le
    } else {
        let dinh_opt = giu(&cb_state.dinh_phien).get(
            ten,
            viec.ma,
            khoa_phien.as_deref(),
            dinh_giay,
            now_xep,
        );
        if let Some(dinh) = dinh_opt {
            if let Some(pos) = tot.iter().position(|b| b.model == dinh) {
                let uu_tien = tot.remove(pos);
                tot.insert(0_usize, uu_tien);
            } else {
                giu(&cb_state.dinh_phien).evict(ten, viec.ma, khoa_phien.as_deref());
            }
        }
        let mut gop = Vec::with_capacity(tot.len() + ha.len() + chan.len());
        gop.extend(tot);
        gop.extend(ha);
        gop.extend(chan);
        gop
    };

    let mut loi_400: Option<LoiBuoc> = None;
    let mut loi_cuoi: Option<LoiBuoc> = None;
    let mut duong: Vec<String> = Vec::new();
    let mut da_thu: usize = 0;
    let mut idx: usize = 0;

    while idx < hang.len() {
        let mut b = hang[idx].clone();
        idx += 1_usize;

        let tu_xa = state.nha_cung_cap.tim(&b.module).is_none()
            && snap.tu_xa.contains_key(&b.module);
        let mut tham_do_guard: Option<GiuThamDo> = None;
        if tu_xa {
            // Lõi gửi chiếm và ghi từng lượt thật, kể cả lượt thử lại nhanh.
            if kiem_cau_chi_tu_xa(state, &b.module, viec.ma).is_err() {
                ly_do.push(format!("{}: circuit_open", b.model));
                continue;
            }
        } else if !b.cuoi {
            let kq_chiem =
                giu(&cb_state.cau_chi).chiem(&b.module, viec.ma, Instant::now(), nghi_giay);
            match kq_chiem {
                None => {
                    b.cuoi = true;
                    hang.push(b);
                    continue;
                }
                Some((kind, vua_nua_mo)) => {
                    if kind == "tham_do" {
                        tham_do_guard = Some(GiuThamDo::moi(
                            state,
                            b.module.clone(),
                            viec.ma,
                        ));
                    }
                    if vua_nua_mo {
                        ghi_log_combo(
                            state,
                            "thong_tin",
                            &format!("Cầu chì NỬA MỞ cho ({}, {})", b.module, viec.ma),
                            &[
                                ("module", Value::String(b.module.clone())),
                                ("viec", Value::String(viec.ma.to_string())),
                            ],
                        );
                    }
                }
            }
        }

        if da_thu > 0_usize && Instant::now() >= han {
            return loi_het_gio(ten, toi_da);
        }
        da_thu += 1_usize;
        let bat_dau_buoc = Instant::now();

        let Some(kq_thu) =
            thu_mot_buoc(state, snap, ten, &b, &than, stream, han, thu_lai_nhanh, viec).await
        else {
            ly_do.push(format!("{}: circuit_open", b.model));
            da_thu -= 1;
            continue;
        };

        let (ma, resp_headers, resp_body) = match kq_thu {
            KetQuaThu::HetGio if tu_xa => return loi_het_gio(ten, toi_da),
            KetQuaThu::HetGio => {
                if let Some(mut g) = tham_do_guard.take() {
                    g.bo_giu();
                }
                let mo_info = giu(&cb_state.cau_chi).ghi_loi_cuc_bo(
                    &b.module,
                    viec.ma,
                    504_u16,
                    "quá trần thời gian tổng của combo",
                    false,
                    nguong,
                    Instant::now(),
                );
                if let Some((so_loi, ma_mo)) = mo_info {
                    ghi_log_combo(
                        state,
                        "canh_bao",
                        &format!(
                            "Cầu chì MỞ cho ({}, {}) sau {so_loi} lỗi liên tiếp (mã {ma_mo})",
                            b.module,
                            viec.ma
                        ),
                        &[
                            ("module", Value::String(b.module.clone())),
                            ("viec", Value::String(viec.ma.to_string())),
                            ("ma", Value::Number(u64::from(ma_mo).into())),
                        ],
                    );
                }
                return loi_het_gio(ten, toi_da);
            }
            KetQuaThu::PhanHoi { ma, headers, than } => (ma, headers, than),
        };

        let loai = phan_loai(ma);
        let tre_ms = bat_dau_buoc.elapsed().as_secs_f64() * 1000.0;
        let nhan_loai = if loai == "thanh_cong" { "ok" } else { loai };
        duong.push(format!("{}:{ma}:{nhan_loai} ({tre_ms:.0}ms)", b.model));

        if loai == "thanh_cong" {
            if let Some(mut g) = tham_do_guard.take() {
                g.bo_giu();
            }
            let vua_dong = !tu_xa && giu(&cb_state.cau_chi).record_success(&b.module, viec.ma);
            if vua_dong {
                ghi_log_combo(
                    state,
                    "thong_tin",
                    &format!("Cầu chì ĐÓNG cho ({}, {})", b.module, viec.ma),
                    &[
                        ("module", Value::String(b.module.clone())),
                        ("viec", Value::String(viec.ma.to_string())),
                    ],
                );
            }
            giu(&cb_state.dinh_phien).bind(
                ten,
                viec.ma,
                khoa_phien.as_deref(),
                &b.model,
                dinh_giay,
                Instant::now(),
            );
            if let Some(ref b400) = loi_400 {
                giu(&cb_state.han_muc).ha(
                    &b400.module,
                    &b400.model,
                    viec.ma,
                    nghi_giay,
                    400_u16,
                    Instant::now(),
                );
                ghi_log_combo(
                    state,
                    "canh_bao",
                    &format!(
                        "Combo {ten}: bước {} trả 400 trong khi bước {} trả {ma} cho cùng yêu cầu — 400 thuộc bước ấy, hạ bậc trong «{}»",
                        b400.model, b.model, viec.ma
                    ),
                    &[
                        ("combo", Value::String(ten.to_string())),
                        ("route", Value::String(b400.model.clone())),
                        ("viec", Value::String(viec.ma.to_string())),
                    ],
                );
            }
            return tra_loi_thanh_cong(state, ten, &b, ma, &resp_headers, resp_body, &duong, viec);
        }

        let raw_loi = match resp_body {
            ThanBuoc::Bytes(bytes) => bytes,
            ThanBuoc::Sse(khucs) => {
                let mut gop = Vec::new();
                for k in khucs {
                    gop.extend_from_slice(&k);
                    if gop.len() >= TRAN_THAN_LOI {
                        break;
                    }
                }
                gop
            }
        };
        let body_da_che = che_than_loi(state, &raw_loi);
        let hien_tai = LoiBuoc {
            ma,
            headers: resp_headers,
            body: body_da_che,
            module: b.module.clone(),
            model: b.model.clone(),
        };

        if loai == "phan_xu" {
            if let Some(l400) = loi_400 {
                return tra_loi_buoc(state, ten, l400, &duong, viec);
            }
            loi_400 = Some(hien_tai);
            continue;
        }
        if loai == "yeu_cau_sai" {
            return tra_loi_buoc(state, ten, hien_tai, &duong, viec);
        }

        if loai == "het_han_muc" {
            let ra_str = hien_tai
                .headers
                .get(header::RETRY_AFTER)
                .and_then(|v| v.to_str().ok());
            let giay = doc_retry_after(ra_str);
            giu(&cb_state.han_muc).ha(&b.module, &b.model, viec.ma, giay, ma, Instant::now());
            giu(&cb_state.dinh_phien).evict(ten, viec.ma, khoa_phien.as_deref());
            ghi_log_combo(
                state,
                "canh_bao",
                &format!(
                    "Bước {} ({}, {}) hạ xuống cuối thứ tự {} s (mã {ma})",
                    b.model,
                    b.module,
                    viec.ma,
                    lam_tron_1(giay)
                ),
                &[
                    ("module", Value::String(b.module.clone())),
                    ("model", Value::String(b.model.clone())),
                    ("viec", Value::String(viec.ma.to_string())),
                    ("ma", Value::Number(u64::from(ma).into())),
                    ("nghi_giay", json!(lam_tron_1(giay))),
                ],
            );
        } else if tu_xa && (loai == "khoa_hong" || loai == "may_chu_loi") {
            giu(&cb_state.dinh_phien).evict(ten, viec.ma, khoa_phien.as_deref());
        } else if loai == "khoa_hong" || loai == "may_chu_loi" {
            if let Some(mut g) = tham_do_guard.take() {
                g.bo_giu();
            }
            let mo_ngay = loai == "khoa_hong";
            let loi_text = String::from_utf8_lossy(&hien_tai.body).into_owned();
            let loi_che = state.xac_thuc_web.che_chuoi_nhat_ky(state, &loi_text);
            let mo_info = giu(&cb_state.cau_chi).ghi_loi_cuc_bo(
                &b.module,
                viec.ma,
                ma,
                &loi_che,
                mo_ngay,
                nguong,
                Instant::now(),
            );
            if let Some((so_loi, ma_mo)) = mo_info {
                ghi_log_combo(
                    state,
                    "canh_bao",
                    &format!(
                        "Cầu chì MỞ cho ({}, {}) sau {so_loi} lỗi liên tiếp (mã {ma_mo})",
                        b.module,
                        viec.ma
                    ),
                    &[
                        ("module", Value::String(b.module.clone())),
                        ("viec", Value::String(viec.ma.to_string())),
                        ("ma", Value::Number(u64::from(ma_mo).into())),
                    ],
                );
            }
            giu(&cb_state.dinh_phien).evict(ten, viec.ma, khoa_phien.as_deref());
        }

        ghi_log_combo(
            state,
            "canh_bao",
            &format!("Combo {ten}: bước {} trả {ma} ({loai}), thử bước kế", b.model),
            &[
                ("combo", Value::String(ten.to_string())),
                ("route", Value::String(b.model.clone())),
                ("viec", Value::String(viec.ma.to_string())),
                ("ma", Value::Number(u64::from(ma).into())),
            ],
        );
        loi_cuoi = Some(hien_tai);
    }

    match loi_400.or(loi_cuoi) {
        Some(ket) => tra_loi_buoc(state, ten, ket, &duong, viec),
        None => loi_khong_con_buoc(ten, &ly_do, viec),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kiem_ten_va_model_buoc() {
        assert!(kiem_ten("chinh-1").is_ok());
        assert!(kiem_ten("combo").is_err());
        assert!(kiem_ten("trang-thai").is_err());
        assert!(kiem_ten("A").is_err());
        assert!(mau_model_buoc_hop_le("oa/gpt-4o"));
        assert!(mau_model_buoc_hop_le("tx/a/b/c"));
        assert!(!mau_model_buoc_hop_le("khong_gach"));
        assert!(!mau_model_buoc_hop_le("oa/co khoang trang"));
    }

    #[test]
    fn kiem_hinh_dang_co_ban() {
        let ok = json!({
            "mo_ta": "  thử  ",
            "buoc": [{ "model": "oa/m1" }]
        });
        let cb = kiem_hinh_dang("cb1", &ok).unwrap();
        assert_eq!(cb.mo_ta, "thử");
        assert_eq!(cb.kha_nang, vec!["chat".to_string()]);
        assert!(cb.buoc[0].bat);

        let long_cb = json!({
            "buoc": [{ "model": "combo/khac" }]
        });
        assert!(kiem_hinh_dang("cb2", &long_cb).is_err());
    }

    #[test]
    fn test_retry_after_va_bo_dinh_phien() {
        assert_eq!(doc_retry_after(None), NGHI_429_MAC_DINH);
        assert_eq!(doc_retry_after(Some("0")), 1.0);
        assert_eq!(doc_retry_after(Some("15")), 15.0);
        assert_eq!(doc_retry_after(Some("9999")), NGHI_429_TRAN);
        assert_eq!(doc_retry_after(Some("invalid")), NGHI_429_MAC_DINH);

        let than = json!({ "user": "nguoi-1" });
        let k1 = BoDinhPhien::lay_khoa_phien(&than, None).unwrap();
        assert!(k1.starts_with("u:"));
        assert_eq!(k1.len(), 66_usize);

        let than_msg = json!({ "messages": [{ "role": "user", "content": "xin chao" }] });
        let k2 = BoDinhPhien::lay_khoa_phien(&than_msg, None).unwrap();
        assert!(k2.starts_with("h:"));
        assert_eq!(k2.len(), 66_usize);
    }

    #[test]
    fn cau_chi_ba_loi_nghi_tang_co_tran_va_phuc_hoi() {
        let mut cc = BoCauChi::default();
        let mut now = Instant::now();
        let nghi = 60.0;
        for _ in 0..2 {
            assert!(cc.ghi_loi("m1", "chat", 502, "lỗi", false, 3, now).is_none());
            assert_eq!(cc.trang_thai("m1", "chat", now, nghi), "dong");
        }
        assert!(!cc.record_success("m1", "chat"));
        assert_eq!(cc.cua_module("m1", now, nghi)["chat"]["consecutive_failures"], 0);
        for i in 1..=3 {
            let mo = cc.ghi_loi("m1", "chat", 503, "lỗi", false, 3, now);
            assert_eq!(mo.is_some(), i == 3);
            assert_eq!(cc.cua_module("m1", now, nghi)["chat"]["consecutive_failures"], i);
        }
        assert_eq!(cc.trang_thai("m2", "chat", now, nghi), "dong");
        assert_eq!(cc.trang_thai("m1", "nhung", now, nghi), "dong");
        assert_eq!(cc.chiem("m2", "chat", now, nghi), Some(("dong", false)));
        assert_eq!(cc.chiem("m1", "nhung", now, nghi), Some(("dong", false)));

        let mut cho = nghi;
        for _ in 0..15 {
            let tt = cc.cua_module("m1", now, nghi);
            assert_eq!(tt["chat"]["trang_thai"], "mo");
            assert_eq!(tt["chat"]["mo_con_lai_giay"], json!(cho));
            assert!(cc.chiem("m1", "chat", cong_giay(now, cho - 0.001), nghi).is_none());
            now = cong_giay(now, cho);
            assert_eq!(cc.trang_thai("m1", "chat", now, nghi), "cho_tham_do");
            assert_eq!(cc.cua_module("m1", now, nghi)["chat"]["trang_thai"], "nua_mo");
            assert_eq!(cc.chiem("m1", "chat", now, nghi), Some(("tham_do", true)));
            assert!(cc.chiem("m1", "chat", now, nghi).is_none());
            assert!(cc.ghi_loi("m1", "chat", 504, "hết giờ", false, 1000, now).is_some());
            cho = (cho * 2.0).min(TRAN_GIAY_AN_TOAN);
        }
        assert_eq!(cho, TRAN_GIAY_AN_TOAN);
        now = cong_giay(now, cho);
        assert_eq!(cc.chiem("m1", "chat", now, nghi), Some(("tham_do", true)));
        assert!(cc.record_success("m1", "chat"));
        assert_eq!(cc.trang_thai("m1", "chat", now, nghi), "dong");
        for _ in 0..3 {
            cc.ghi_loi("m1", "chat", 500, "lỗi", false, 3, now);
        }
        let tt = cc.cua_module("m1", now, nghi);
        assert_eq!(tt["chat"]["consecutive_failures"], 3);
        assert_eq!(tt["chat"]["mo_con_lai_giay"], json!(nghi));
    }

    #[test]
    fn cau_chi_tranh_chap_guard_that_va_huy_future() {
        use std::future::Future as _;
        // Một mạch duy nhất, mở bằng ba lỗi từ xa; không xóa mục, không dựng guard tay.
        let qt = std::sync::Arc::new(crate::quan_tri::TrangThaiQuanTri::moi());
        let mo = Instant::now();
        for _ in 0..3 {
            giu(&qt.combo.cau_chi).ghi_loi_tu_xa("m1", "chat", 502, "loi", false, 3, mo);
        }
        let tre = mo + Duration::from_secs(61);
        // Các luồng tranh qua đúng đường chiếm từ xa và giữ guard thật của người thắng.
        let mut ket: Vec<Option<GiuThamDo>> = std::thread::scope(|s| {
            let hs: Vec<_> = (0..8)
                .map(|_| {
                    let qt = std::sync::Arc::clone(&qt);
                    s.spawn(move || GiuThamDo::chiem_tu_xa_luc_trong(qt, "m1", "chat", tre, 60.0).ok())
                })
                .collect();
            hs.into_iter().map(|h| h.join().expect("luồng tranh chấp")).collect()
        });
        assert_eq!(ket.iter().filter(|g| g.is_some()).count(), 1, "đúng một lượt thăm dò");
        let thang = ket.iter_mut().find_map(Option::take).expect("guard thắng");
        // Guard thật nằm trong future đang chờ; đồng hồ vượt 30 giây vẫn không ai chiếm thêm được.
        let mut tuong_lai = Box::pin(async move {
            let _giu = thang;
            std::future::pending::<()>().await;
        });
        let waker = futures_util::task::noop_waker();
        let mut cx = std::task::Context::from_waker(&waker);
        assert!(matches!(tuong_lai.as_mut().poll(&mut cx), std::task::Poll::Pending));
        assert!(
            GiuThamDo::chiem_tu_xa_luc_trong(std::sync::Arc::clone(&qt), "m1", "chat", tre + Duration::from_secs(120), 60.0).is_err(),
            "quyền thăm dò từ xa không hết hạn theo đồng hồ"
        );
        // Hủy future phải nhả quyền qua Drop; bỏ nhả quyền trong Drop thì lượt kế dưới đây đỏ.
        drop(tuong_lai);
        let sau = tre + Duration::from_secs(120);
        let _moi = GiuThamDo::chiem_tu_xa_luc_trong(std::sync::Arc::clone(&qt), "m1", "chat", sau, 60.0)
            .expect("sau khi hủy phải chiếm lại được");
        assert!(
            GiuThamDo::chiem_tu_xa_luc_trong(std::sync::Arc::clone(&qt), "m1", "chat", sau, 60.0).is_err(),
            "chỉ đúng một lượt mới"
        );
        // Hủy lượt không xóa chuỗi lỗi hay tổng lỗi.
        let cc = giu(&qt.combo.cau_chi);
        let st = cc.states.get(&("m1".to_string(), "chat".to_string())).expect("mục cầu chì");
        assert_eq!(st.consecutive_failures, 3);
        assert_eq!(st.so_that_bai, 3);
    }

    #[test]
    fn cau_chi_tranh_chap_va_huy_tham_do() {
        use std::sync::{Arc, Barrier};

        let quan_tri = Arc::new(super::super::TrangThaiQuanTri::moi());
        let now = Instant::now();
        let sau = cong_giay(now, 60.0);
        giu(&quan_tri.combo.cau_chi).ghi_loi("m1", "chat", 502, "lỗi", false, 1, now);
        let hen = Arc::new(Barrier::new(8));
        let so_luot = std::thread::scope(|s| {
            let mut cac_luot = Vec::new();
            for _ in 0..8 {
                let hen = Arc::clone(&hen);
                let qt = Arc::clone(&quan_tri);
                cac_luot.push(s.spawn(move || {
                    hen.wait();
                    giu(&qt.combo.cau_chi).chiem("m1", "chat", sau, 60.0).is_some()
                }));
            }
            cac_luot.into_iter().map(|t| usize::from(t.join().unwrap())).sum::<usize>()
        });
        assert_eq!(so_luot, 1);
        let giu_luot = GiuThamDo {
            ve: None,
            ma_dich: std::sync::Arc::new(std::sync::atomic::AtomicU16::new(0)),
            quan_tri: Arc::clone(&quan_tri),
            module: "m1".to_string(),
            viec: "chat",
            active: true,
            lan_mo: 1,
            da_ghi: false,
        };
        let tre = cong_giay(sau, 120.0);
        {
            // Fixture đúng đường từ xa: ba lỗi từ xa mở mạch, các luồng tranh một quyền thăm dò bằng Instant giả lập.
            let mo = tre - Duration::from_secs(180);
            let mut cc = giu(&quan_tri.combo.cau_chi);
            cc.states.remove(&("m1".to_string(), "chat".to_string()));
            for _ in 0..3 {
                let _ = cc.ghi_loi_tu_xa("m1", "chat", 502, "lỗi giả", false, 3, mo);
            }
            drop(cc);
            let thang = std::sync::atomic::AtomicUsize::new(0);
            std::thread::scope(|pham_vi| {
                for _ in 0..8 {
                    pham_vi.spawn(|| {
                        if giu(&quan_tri.combo.cau_chi)
                            .chiem_tu_xa("m1", "chat", tre - Duration::from_secs(120), 60.0)
                            .is_some()
                        {
                            thang.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                        }
                    });
                }
            });
            assert_eq!(thang.load(std::sync::atomic::Ordering::SeqCst), 1);
        }
        assert!(giu(&quan_tri.combo.cau_chi).chiem("m1", "chat", tre, 60.0).is_none());
        let dang_cho = async move {
            let _giu = giu_luot;
            std::future::pending::<()>().await;
        };
        drop(dang_cho);
        let mut cc = giu(&quan_tri.combo.cau_chi);
        assert_eq!(cc.chiem("m1", "chat", tre, 60.0), Some(("tham_do", false)));
        assert_eq!(cc.cua_module("m1", tre, 60.0)["chat"]["consecutive_failures"], 3);
    }

    #[test]
    fn test_cau_chi_va_han_muc() {
        let mut cc = BoCauChi::default();
        let now = Instant::now();
        assert_eq!(cc.trang_thai("m1", "chat", now, 60.0), "dong");
        assert!(cc.ghi_loi("m1", "chat", 502_u16, "err", false, 2_u64, now).is_none());
        assert_eq!(cc.ghi_loi("m1", "chat", 502_u16, "err", false, 2_u64, now), Some((2_u64, 502_u16)));
        assert_eq!(cc.trang_thai("m1", "chat", now, 60.0), "mo");
        assert!(cc.chiem("m1", "chat", now, 60.0).is_none());

        let sau = now + Duration::from_secs(61_u64);
        assert_eq!(cc.trang_thai("m1", "chat", sau, 60.0), "cho_tham_do");
        assert_eq!(cc.chiem("m1", "chat", sau, 60.0), Some(("tham_do", true)));
        assert_eq!(cc.trang_thai("m1", "chat", sau, 60.0), "dang_tham_do");
        cc.tha("m1", "chat");
        assert_eq!(cc.trang_thai("m1", "chat", sau, 60.0), "cho_tham_do");
        assert!(cc.record_success("m1", "chat"));
        assert_eq!(cc.trang_thai("m1", "chat", sau, 60.0), "dong");

        let mut hm = BoHanMuc::default();
        hm.ha("m1", "m1/a", "chat", 30.0, 429_u16, now);
        assert!(hm.dang_ha("m1", "m1/a", "chat", now));
        assert!(!hm.dang_ha("m1", "m1/a", "chat", now + Duration::from_secs(31_u64)));
    }
}
