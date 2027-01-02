//! Sổ thông báo `<DATA>/thong_bao.json`: mỗi sự kiện bật/tắt và chọn kênh nhận riêng, quản trị đặt qua `/api/thong-bao`.
//!
//! Mã sự kiện suy từ nơi phát: tin do module báo mang mã module, chuyện của lõi mang mã ở [`SU_KIEN_LOI`]. Không có kênh mặc định
//! ngầm: chưa chọn thì không gửi và nhật ký nói vì sao. Sự kiện chưa có mục riêng dùng nơi nhận quản trị đã khai cho cả nhà ở sổ
//! thiết bị (`cau_hinh_bao`), nên bản cài cũ không mất tin khi lên bản này; đã có mục riêng thì mục riêng quyết hết, kể cả khi tắt.
//!
//! Mọi tuyến đều cần quyền quản trị. Nội dung tin không vào sổ, nhật ký hay phản hồi.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::ErrorKind;
use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard, PoisonError};

use axum::Router;
use axum::extract::{Path, Request, State};
use axum::response::Response;
use axum::routing::{get, put};
use futures_util::future::join_all;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::AppState;
use crate::kho::{duong_an_toan_trong_goc, nap_snapshot_va_model};
use crate::loi::LoiApi;
use crate::quan_tri::tien_ich::{doc_than_json_mac_dinh, ghi_nguyen_tu_quyen, json_no_store, loi_no_store, percent_decode_path};
use crate::quan_tri::{gui_ra, so_thiet_bi};
use crate::thoi_gian::{ghi_iso_utc_secs, unix_now_secs};
use crate::xac_thuc_web::{can_quan_tri, ghi_nhat_ky};

const TEN_TEP: &str = "thong_bao.json";
const NOI_NHAN_TOI_DA: usize = 20;
pub(crate) const NGUOI_LA: &str = "nguoi_la";
pub(crate) const HET_HAN_QUYEN: &str = "het_han_quyen";
/// Các chuyện chính lõi báo. Tin của module không nằm ở đây: mã của nó là mã module.
const SU_KIEN_LOI: [(&str, &str); 4] =
    [(NGUOI_LA, "Người lạ nhắn tin cho bot"), ("tai_khoan", "Tài khoản AI bị nhà cung cấp cấm"), ("can_nguoi", "Đăng nhập cần người làm nốt"), (HET_HAN_QUYEN, "Quyền người nhắn qua kênh hết hạn")];

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Noi {
    module: String,
    kenh_id: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct SuKien {
    bat: bool,
    dich: Vec<Noi>,
}

#[derive(Default, Serialize, Deserialize)]
struct So {
    su_kien: BTreeMap<String, SuKien>,
}

struct LanCuoi {
    luc: String,
    /// `None` là đã tới ít nhất một nơi.
    loi: Option<String>,
}

#[derive(Default)]
pub struct TrangThaiThongBao {
    khoa_ghi: Mutex<()>,
    lan_cuoi: Mutex<BTreeMap<String, LanCuoi>>,
}

fn giu<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

fn loi_kho() -> LoiApi {
    LoiApi::new(503_u16, "Sổ thông báo bị hỏng hoặc không đọc được.", Some("server_error"), Some("kho_loi"))
}

fn sai(ma: u16, cau: impl Into<String>, code: &str) -> LoiApi {
    LoiApi::new(ma, cau, Some("invalid_request_error"), Some(code))
}

fn duong(state: &AppState) -> Result<PathBuf, LoiApi> {
    duong_an_toan_trong_goc(&state.cau_hinh.data_dir, TEN_TEP).map_err(|_| loi_kho())
}

/// Sổ hỏng thì báo lỗi, không coi như trống: coi như trống là lặng lẽ bật lại tin quản trị đã tắt.
fn doc(state: &AppState) -> Result<So, LoiApi> {
    match fs::read(duong(state)?) {
        Ok(b) => serde_json::from_slice(&b).map_err(|_| loi_kho()),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(So::default()),
        Err(_) => Err(loi_kho()),
    }
}

fn sua<T>(state: &AppState, f: impl FnOnce(&mut So) -> T) -> Result<T, LoiApi> {
    let _g = giu(&state.quan_tri.thong_bao.khoa_ghi);
    let mut so = doc(state)?;
    let ra = f(&mut so);
    let tho = serde_json::to_vec_pretty(&so).map_err(|_| loi_kho())?;
    ghi_nguyen_tu_quyen(&duong(state)?, &tho, 0o600).map_err(|_| loi_kho())?;
    Ok(ra)
}

/// Cài đặt đang có hiệu lực của một sự kiện.
struct HieuLuc {
    /// Có mục riêng, hay đang theo nơi nhận dùng chung cả nhà.
    rieng: bool,
    bat: bool,
    dich: Vec<Noi>,
}

impl HieuLuc {
    fn vi_sao_khong_gui(&self) -> Option<&'static str> {
        if self.dich.is_empty() {
            Some("chưa khai nơi nhận báo tin")
        } else if !self.bat {
            Some("thông báo này đang tắt")
        } else {
            None
        }
    }
}

fn hieu_luc(state: &AppState, ma: &str) -> Result<HieuLuc, LoiApi> {
    if let Some(s) = doc(state)?.su_kien.remove(ma) {
        return Ok(HieuLuc { rieng: true, bat: s.bat, dich: s.dich });
    }
    let so = so_thiet_bi::doc_so_thiet_bi(state)?;
    let chung = &so["cau_hinh_bao"];
    let chu = |d: &Value, k: &str| d[k].as_str().unwrap_or("").trim().to_string();
    let dich = chung["dich"].as_array().into_iter().flatten().map(|d| Noi { module: chu(d, "module"), kenh_id: chu(d, "kenh_id") });
    // Công tắc `bat` của sổ thiết bị xưa nay chỉ tắt tin của lõi; module báo thì chỉ cần quản trị đã đặt nơi nhận.
    let bat = chung["bat"] == json!(true) || !SU_KIEN_LOI.iter().any(|(m, _)| *m == ma);
    Ok(HieuLuc { rieng: false, bat, dich: dich.filter(|d| !d.module.is_empty()).collect() })
}

/// Nhớ kết quả lần cuối cho trang quản trị. Chỉ ghi nhật ký khi lý do đổi: module thử lại mỗi phút không làm ngập nhật ký.
fn ghi_ket_qua(state: &AppState, ma: &str, loi: Option<&str>) {
    let mut ds = giu(&state.quan_tri.thong_bao.lan_cuoi);
    let cu = ds.insert(ma.to_string(), LanCuoi { luc: ghi_iso_utc_secs(unix_now_secs()), loi: loi.map(str::to_string) });
    if let Some(ly_do) = loi.filter(|l| cu.and_then(|c| c.loi).as_deref() != Some(*l)) {
        tracing::warn!(su_kien = ma, ly_do, "thông báo không gửi được");
    }
}

async fn gui_mot(state: &AppState, ma: &str, d: &Noi, van_ban: &str, cho: bool) -> Result<(), String> {
    let (kenh, noi_dung) = (Some(d.kenh_id.as_str()), json!({"van_ban": van_ban}));
    let kq = if cho {
        gui_ra::gui_cho_luot(state, &d.module, kenh, noi_dung, ma, gui_ra::CHO_LUOT_NEN).await.map_err(|e| e.api)
    } else {
        match gui_ra::gui_den_dich(state, &d.module, kenh, noi_dung.clone(), ma).await {
            Err(e) if e.ma == 429 => {
                let (state, ma, d) = (state.clone(), ma.to_string(), d.clone());
                tokio::spawn(async move {
                    if gui_ra::gui_cho_luot(&state, &d.module, Some(&d.kenh_id), noi_dung, &ma, gui_ra::CHO_LUOT_NEN).await.is_err() {
                        ghi_ket_qua(&state, &ma, Some("chờ tới lượt gửi mà vẫn không gửi được"));
                    }
                });
                return Ok(());
            }
            kq => kq,
        }
    };
    kq.map(|_| ()).map_err(|e| format!("{}: {}", d.module, e.thong_diep))
}

async fn gui_moi_noi(state: &AppState, ma: &str, van_ban: &str, cho: bool) -> Result<(), String> {
    let h = hieu_luc(state, ma).map_err(|e| e.thong_diep)?;
    if let Some(ly_do) = h.vi_sao_khong_gui() {
        return Err(ly_do.to_string());
    }
    // Gửi cùng lúc: một kênh phải chờ lượt không giữ chân kênh khác.
    let viec: Vec<_> = h.dich.iter().map(|d| gui_mot(state, ma, d, van_ban, cho)).collect();
    let mut hong = Vec::new();
    for kq in join_all(viec).await {
        match kq {
            Ok(()) => return Ok(()),
            Err(e) => hong.push(e),
        }
    }
    Err(hong.join("; "))
}

async fn phat(state: &AppState, ma: &str, van_ban: &str, cho: bool) -> Result<(), String> {
    let kq = gui_moi_noi(state, ma, van_ban, cho).await;
    ghi_ket_qua(state, ma, kq.as_ref().err().map(String::as_str));
    kq
}

/// Chốt mã đích thật trước khi ghi lô, kể cả khi cấu hình chỉ ghi tên module.
pub(crate) fn dich_lo(state: &AppState, ma: &str) -> Result<Vec<Noi>, String> {
    let mut h = hieu_luc(state, ma).map_err(|e| e.thong_diep)?;
    if let Some(ly_do) = h.vi_sao_khong_gui() {
        return Err(ly_do.to_string());
    }
    let mut loi = Vec::new();
    h.dich.retain_mut(|d| {
        match gui_ra::kiem_dich(state, &d.module, Some(&d.kenh_id), None) {
            Ok(id) => {
                d.kenh_id = id;
                true
            }
            Err(e) => {
                loi.push(format!("{}: {}", d.module, e.thong_diep));
                false
            }
        }
    });
    if h.dich.is_empty() { Err(loi.join("; ")) } else { Ok(h.dich) }
}

/// Chỉ gửi tới các đích đã ghi cùng lô. Lỗi kèm cờ chắc chắn chưa gửi.
pub(crate) async fn gui_lo(state: &AppState, ma: &str, dich: &[Noi], ma_lo: &str, tin: &str) -> Result<(), (String, bool)> {
    let viec = dich.iter().map(|d| async move {
        let nd = json!({"van_ban": tin, "ma_lo": ma_lo});
        gui_ra::gui_cho_luot(state, &d.module, Some(&d.kenh_id), nd, ma, gui_ra::CHO_LUOT_NEN).await
            .map_err(|e| (format!("{}: {}", d.module, e.api.thong_diep), e.chac_chua_gui))
    });
    let mut hong = Vec::new();
    let mut chac = true;
    for kq in join_all(viec).await {
        match kq {
            Ok(_) => {
                ghi_ket_qua(state, ma, None);
                return Ok(());
            }
            Err((e, chua_gui)) => {
                hong.push(e);
                chac &= chua_gui;
            }
        }
    }
    let loi = hong.join("; ");
    ghi_ket_qua(state, ma, Some(&loi));
    Err((loi, chac))
}

/// Một nơi đã nhận là đủ; chỉ gửi lại khi mọi nơi ban đầu xác nhận chưa nhận.
pub(crate) async fn da_nhan_lo(state: &AppState, ma: &str, dich: &[Noi], ma_lo: &str) -> Result<Option<bool>, String> {
    // Lô cũ chưa lưu đích: chỉ tin xác nhận đã nhận, không suy ra chưa nhận.
    let cu;
    let mut ket = if dich.is_empty() { None } else { Some(false) };
    let dich = if dich.is_empty() {
        cu = hieu_luc(state, ma).map_err(|e| e.thong_diep)?.dich;
        cu.as_slice()
    } else {
        dich
    };
    for d in dich {
        match state.quan_tri.gui_ra.da_nhan_lo(&d.module, &d.kenh_id, ma_lo).await {
            Some(true) => return Ok(Some(true)),
            Some(false) => {}
            None => ket = None,
        }
    }
    Ok(ket)
}

/// Phát một thông báo và chờ kết quả; gặp trần gửi ra thì chờ tới lượt chứ không bỏ tin. Tới được một nơi là đạt. `Err` là chưa
/// tin nào đi, kèm lý do.
pub async fn gui(state: &AppState, ma: &str, van_ban: &str) -> Result<(), String> {
    phat(state, ma, van_ban, true).await
}

/// Như [`gui`] cho nơi gọi không giữ lại được tin và không được phép chờ lâu (đang trả lời webhook): gặp trần thì chờ ở nền.
pub async fn bao_loi(state: &AppState, ma: &str, van_ban: &str) {
    let _ = phat(state, ma, van_ban, false).await;
}

async fn api_xem(State(state): State<AppState>, req: Request) -> Response {
    match xem(&state, &req) {
        Ok(v) => json_no_store(v),
        Err(e) => loi_no_store(e),
    }
}

fn xem(state: &AppState, req: &Request) -> Result<Value, LoiApi> {
    can_quan_tri(state, req)?;
    let kenh: Vec<Value> = gui_ra::moi_kenh(state)
        .into_iter()
        .map(|(m, k)| json!({"bot": gui_ra::ten_bot(state, &m, &k.kenh_id), "module": m, "kenh_id": k.kenh_id, "ten": k.ten}))
        .collect();
    let mut ma: BTreeSet<String> = SU_KIEN_LOI.iter().map(|(m, _)| (*m).to_string()).collect();
    ma.extend(doc(state)?.su_kien.into_keys());
    ma.extend(giu(&state.quan_tri.thong_bao.lan_cuoi).keys().cloned());
    let snap = nap_snapshot_va_model(&state.cau_hinh.data_dir);
    let mut su_kien = Vec::new();
    for m in &ma {
        let h = hieu_luc(state, m)?;
        let ten = SU_KIEN_LOI.iter().find(|(k, _)| k == m).map(|(_, t)| (*t).to_string()).or_else(|| snap.catalog.get(m).map(|c| c.ten.clone()));
        let dich: Vec<Value> = h
            .dich
            .iter()
            .map(|d| json!({"module": d.module, "kenh_id": d.kenh_id, "hop_le": gui_ra::kiem_dich(state, &d.module, Some(&d.kenh_id), None).is_ok()}))
            .collect();
        let lan_cuoi = giu(&state.quan_tri.thong_bao.lan_cuoi).get(m).map(|l| json!({"luc": l.luc, "ok": l.loi.is_none(), "loi": l.loi}));
        su_kien.push(json!({"ma": m, "ten": ten, "nguon": if h.rieng { "rieng" } else { "dung_chung" }, "bat": h.bat, "dich": dich,
            "khong_gui_vi": h.vi_sao_khong_gui(), "lan_cuoi": lan_cuoi}));
    }
    let them: Vec<String> = state.module_rust.tat_ca().into_iter().map(|(id, _)| id).filter(|id| !ma.contains(id)).collect();
    Ok(json!({"su_kien": su_kien, "co_the_them": them, "kenh": kenh}))
}

async fn api_dat(State(state): State<AppState>, Path(ma): Path<String>, req: Request) -> Response {
    match dat(&state, &percent_decode_path(&ma), req).await {
        Ok(v) => json_no_store(v),
        Err(e) => loi_no_store(e),
    }
}

async fn dat(state: &AppState, ma: &str, req: Request) -> Result<Value, LoiApi> {
    can_quan_tri(state, &req)?;
    if !SU_KIEN_LOI.iter().any(|(m, _)| *m == ma) && !nap_snapshot_va_model(&state.cau_hinh.data_dir).module_ton_tai(ma) {
        return Err(sai(404, "Không có sự kiện này: mã phải là mã một module trên máy hoặc sự kiện của lõi.", "su_kien_khong_co"));
    }
    let than = doc_than_json_mac_dinh(state, req).await?;
    let (Some(bat), Some(ds)) = (than.get("bat").and_then(Value::as_bool), than.get("dich").and_then(Value::as_array)) else {
        return Err(sai(400, "Cần «bat» (đúng/sai) và «dich» (danh sách nơi nhận).", "invalid_request"));
    };
    if ds.len() > NOI_NHAN_TOI_DA {
        return Err(sai(400, format!("Tối đa {NOI_NHAN_TOI_DA} nơi nhận cho một sự kiện."), "invalid_request"));
    }
    let mut dich: Vec<Noi> = Vec::new();
    for d in ds {
        let chu = |k: &str| match &d[k] {
            Value::Null => Ok(None),
            Value::String(s) => Ok(Some(s.trim())),
            _ => Err(sai(400, format!("Trường «{k}» của nơi nhận phải là chuỗi."), "invalid_request")),
        };
        let module = chu("module")?.filter(|m| !m.is_empty()).ok_or_else(|| sai(400, "Nơi nhận thiếu «module».", "invalid_request"))?;
        let noi = Noi { kenh_id: gui_ra::kiem_dich(state, module, chu("kenh_id")?, chu("bot")?)?, module: module.to_string() };
        if !dich.contains(&noi) {
            dich.push(noi);
        }
    }
    if bat && dich.is_empty() {
        return Err(sai(400, "Bật thông báo thì phải chọn ít nhất một nơi nhận.", "chua_chon_kenh"));
    }
    let muc = SuKien { bat, dich };
    sua(state, |so| so.su_kien.insert(ma.to_string(), muc.clone()))?;
    ghi_nhat_ky(state, "quan_tri", "thong_tin", &format!("đổi cài đặt thông báo «{ma}»"), BTreeMap::new());
    Ok(json!({"ma": ma, "nguon": "rieng", "bat": muc.bat, "dich": muc.dich}))
}

/// Bỏ mục riêng: sự kiện lại theo nơi nhận dùng chung cả nhà.
async fn api_bo(State(state): State<AppState>, Path(ma): Path<String>, req: Request) -> Response {
    let ma = percent_decode_path(&ma);
    let kq = can_quan_tri(&state, &req).and_then(|()| sua(&state, |so| so.su_kien.remove(&ma)));
    match kq {
        Ok(Some(_)) => {
            ghi_nhat_ky(&state, "quan_tri", "thong_tin", &format!("bỏ cài đặt riêng của thông báo «{ma}»"), BTreeMap::new());
            json_no_store(json!({"ok": true}))
        }
        Ok(None) => loi_no_store(sai(404, "Sự kiện này không có cài đặt riêng.", "su_kien_khong_co")),
        Err(e) => loi_no_store(e),
    }
}

pub fn tao_router() -> Router<AppState> {
    Router::new().route("/api/thong-bao", get(api_xem)).route("/api/thong-bao/{ma}", put(api_dat).delete(api_bo))
}
