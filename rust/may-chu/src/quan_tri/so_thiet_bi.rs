//! Sổ thiết bị mạng và cấu hình báo máy lạ: `/api/so-thiet-bi` và `/api/so-thiet-bi/{*duong}`.
//!
//! Lưu bền dạng JSON thường tại `<WEB2API_DATA>/so_thiet_bi.json` (quyền `0o600`, ghi nguyên tử).
//! Khi kho hỏng → trả `503 kho_loi` (riêng `GET /trang-thai` trả `200` với `loi_kho: true`).
//! Mọi tuyến yêu cầu quyền quản trị (`can_quan_tri`) và gắn `Cache-Control: no-store`.

pub mod quet;

use std::collections::BTreeMap;
use std::fs;
use std::io::ErrorKind;
use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard};

use axum::Router;
use axum::extract::{Path, Request, State};
use axum::http::Method;
use axum::response::Response;
use axum::routing::{any, get};
use serde_json::{Map, Value, json};

use crate::AppState;
use crate::kho::duong_an_toan_trong_goc;
use crate::loi::LoiApi;
use crate::quan_tri::gui_ra;
use crate::quan_tri::tien_ich::{
    bo_dau, doc_query_params, doc_than_json_mac_dinh, ghi_nguyen_tu_quyen, json_no_store,
    loi_no_store, percent_decode_path, query_get_trimmed,
};
use crate::xac_thuc_web::can_quan_tri;

const TEN_TEP_SO: &str = "so_thiet_bi.json";
const TOI_DA_DONG_DS: usize = 500;
const TOI_DA_THU_LAI_BAO: u64 = 5;
const TRANG_THAI_HOP_LE: &[&str] = &["quen", "la", "bo_qua"];
const CHE_DO_MAC_NGAU_NHIEN_HOP_LE: &[&str] = &["gop", "co", "khong"];

/// Trạng thái khoá ghi đồng bộ cho sổ thiết bị.
#[derive(Default)]
pub struct TrangThaiSoThietBi {
    khoa_ghi: Mutex<()>,
}

impl TrangThaiSoThietBi {
    pub fn moi() -> Self {
        Self::default()
    }
}

fn giu<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// Chuẩn hoá địa chỉ MAC về dạng `aa:bb:cc:dd:ee:ff` và cờ `ngau_nhien` (bit `0x02` của octet đầu).
/// Từ chối MAC sai khuôn 12 hex, toàn `0`, broadcast `ff:..:ff` và multicast (bit `0x01`).
pub fn chuan_hoa_mac(mac: &str) -> Option<(String, bool)> {
    let sach: String = mac
        .trim()
        .chars()
        .filter(|&c| c != ':' && c != '-' && c != '.')
        .collect();
    if sach.len() != 12 || !sach.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let raw = sach.to_ascii_lowercase();
    let mac_chuan = format!(
        "{}:{}:{}:{}:{}:{}",
        &raw[0..2],
        &raw[2..4],
        &raw[4..6],
        &raw[6..8],
        &raw[8..10],
        &raw[10..12]
    );
    if mac_chuan == "00:00:00:00:00:00" || mac_chuan == "ff:ff:ff:ff:ff:ff" {
        return None;
    }
    let octet0 = u8::from_str_radix(&raw[0..2], 16).ok()?;
    if (octet0 & 0x01) != 0 {
        return None;
    }
    let ngau_nhien = (octet0 & 0x02) != 0;
    Some((mac_chuan, ngau_nhien))
}

/// Che địa chỉ MAC khi ghi nhật ký: `aa:bb:cc:**:**:ff`.
pub fn che_mac(mac: &str) -> String {
    let parts: Vec<&str> = mac.split(':').collect();
    if parts.len() == 6 {
        format!("{}:{}:{}:**:**:{}", parts[0], parts[1], parts[2], parts[5])
    } else {
        "…che_mac".to_string()
    }
}

/// Làm sạch tên máy do chủ máy đặt: bỏ ký tự điều khiển / `Zl` / `Zp`, cắt tối đa 60 ký tự.
pub fn lam_sach_ten(val: &str) -> Option<String> {
    let loc: String = val
        .trim()
        .chars()
        .filter(|&c| {
            !c.is_control()
                && !matches!(
                    c,
                    '\u{2028}'
                        | '\u{2029}'
                        | '\u{200b}'..='\u{200f}'
                        | '\u{202a}'..='\u{202e}'
                        | '\u{2066}'..='\u{2069}'
                        | '\u{feff}'
                )
        })
        .collect();
    let trimmed = loc.trim();
    if trimmed.is_empty() {
        return None;
    }
    let ket_qua: String = trimmed.chars().take(60).collect();
    let cuoi = ket_qua.trim();
    if cuoi.is_empty() {
        None
    } else {
        Some(cuoi.to_string())
    }
}

fn duong_dan_so(state: &AppState) -> Result<PathBuf, LoiApi> {
    duong_an_toan_trong_goc(&state.cau_hinh.data_dir, TEN_TEP_SO).map_err(|_| loi_kho_hong())
}

fn loi_kho_hong() -> LoiApi {
    LoiApi::new(
        503_u16,
        "Kho dữ liệu sổ thiết bị bị hỏng.",
        Some("server_error"),
        Some("kho_loi"),
    )
}

fn so_mac_dinh() -> Value {
    json!({
        "da_chot": false,
        "tam_dung": false,
        "cau_hinh_bao": {
            "bat": false,
            "dich": [],
            "bao_mac_ngau_nhien": "gop",
        },
        "trang_thai_nguon": {},
        "thiet_bi": {},
    })
}

fn doc_so_raw(state: &AppState) -> Result<Value, LoiApi> {
    let p = duong_dan_so(state)?;
    let raw = match fs::read(&p) {
        Ok(b) => b,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(so_mac_dinh()),
        Err(_) => return Err(loi_kho_hong()),
    };
    let mut val: Value = serde_json::from_slice(&raw).map_err(|_| loi_kho_hong())?;
    let Some(obj) = val.as_object_mut() else {
        return Err(loi_kho_hong());
    };
    if !obj.get("thiet_bi").is_some_and(Value::is_object) {
        return Err(loi_kho_hong());
    }
    obj.entry("da_chot").or_insert(Value::Bool(false));
    obj.entry("tam_dung").or_insert(Value::Bool(false));
    obj.entry("cau_hinh_bao").or_insert_with(|| {
        json!({
            "bat": false,
            "dich": [],
            "bao_mac_ngau_nhien": "gop",
        })
    });
    obj.entry("trang_thai_nguon")
        .or_insert_with(|| Value::Object(Map::new()));
    Ok(val)
}

/// Đọc sổ thiết bị (dùng nội bộ cho kênh vào kiểm tra cấu hình báo người lạ).
pub(crate) fn doc_so_thiet_bi(state: &AppState) -> Result<Value, LoiApi> {
    let _g = giu(&state.quan_tri.so_thiet_bi.khoa_ghi);
    doc_so_raw(state)
}

fn ghi_so_raw(state: &AppState, so: &Value) -> Result<(), LoiApi> {
    let p = duong_dan_so(state)?;
    let bytes = serde_json::to_vec_pretty(so).map_err(|_| loi_kho_hong())?;
    ghi_nguyen_tu_quyen(&p, &bytes, 0o600).map_err(|_| loi_kho_hong())
}

fn ghi_nhat_ky(
    state: &AppState,
    muc: &str,
    tom_tat: &str,
    them: BTreeMap<String, Value>,
) {
    state
        .xac_thuc_web
        .ghi_nhat_ky(state, "so_thiet_bi", muc, tom_tat, them);
}

fn kiem_mac_url(mac_param: &str) -> Result<String, LoiApi> {
    let (mac_chuan, _) = chuan_hoa_mac(mac_param).ok_or_else(|| {
        LoiApi::new(
            404_u16,
            "Địa chỉ MAC không hợp lệ hoặc sai định dạng.",
            Some("invalid_request_error"),
            Some("mac_khong_hop_le"),
        )
    })?;
    Ok(mac_chuan)
}

fn kiem_tra_dich_hop_le(state: &AppState, module: &str, kenh_id: &str) -> bool {
    match gui_ra::lay_danh_sach_kenh(state, module) {
        Ok(ds) => ds.iter().any(|k| k.kenh_id == kenh_id),
        Err(_) => false,
    }
}

fn trich_dich_hop_le(state: &AppState, cau_hinh_dich: &[Value]) -> (Vec<Value>, bool) {
    let mut ket_qua = Vec::new();
    let mut co_hop_le = false;
    for d in cau_hinh_dich {
        let Some(obj) = d.as_object() else {
            continue;
        };
        let Some(mid) = obj.get("module").and_then(Value::as_str).filter(|s| !s.is_empty()) else {
            continue;
        };
        let Some(kid) = obj.get("kenh_id").and_then(Value::as_str).filter(|s| !s.is_empty()) else {
            continue;
        };
        let hl = kiem_tra_dich_hop_le(state, mid, kid);
        if hl {
            co_hop_le = true;
        }
        ket_qua.push(json!({
            "module": mid,
            "kenh_id": kid,
            "hop_le": hl,
        }));
    }
    (ket_qua, co_hop_le)
}

/// Cập nhật trạng thái hoặc tên của một thiết bị theo MAC chuẩn.
pub(crate) fn cap_nhat_trang_thai_thiet_bi(
    state: &AppState,
    mac_chuan: &str,
    trang_thai: Option<&str>,
    ten: Option<Option<&str>>,
) -> Result<Option<Value>, LoiApi> {
    let _g = giu(&state.quan_tri.so_thiet_bi.khoa_ghi);
    let mut so = doc_so_raw(state)?;
    let Some(tb_map) = so.get_mut("thiet_bi").and_then(Value::as_object_mut) else {
        return Err(loi_kho_hong());
    };
    let Some(tb_val) = tb_map.get_mut(mac_chuan) else {
        return Ok(None);
    };
    let Some(tb) = tb_val.as_object_mut() else {
        return Err(loi_kho_hong());
    };
    if let Some(tt) = trang_thai {
        tb.insert("trang_thai".to_string(), Value::String(tt.to_string()));
    }
    if let Some(ten_moi) = ten {
        match ten_moi.and_then(lam_sach_ten) {
            Some(s) => {
                tb.insert("ten".to_string(), Value::String(s));
            }
            None => {
                tb.insert("ten".to_string(), Value::Null);
            }
        }
    }
    let ban_sao = Value::Object(tb.clone());
    ghi_so_raw(state, &so)?;
    Ok(Some(ban_sao))
}

/// Dựng nội dung trả lời lệnh `may-la` của kênh vào (tối đa 10 máy lạ đang chờ).
pub(crate) fn danh_sach_may_la_cho_lenh(state: &AppState) -> String {
    let so = match doc_so_thiet_bi(state) {
        Ok(s) => s,
        Err(_) => return "Kho dữ liệu sổ thiết bị bị hỏng.".to_string(),
    };
    let Some(tb_map) = so.get("thiet_bi").and_then(Value::as_object) else {
        return "Kho dữ liệu sổ thiết bị bị hỏng.".to_string();
    };
    let ds_la: Vec<&Value> = tb_map
        .values()
        .filter(|tb| tb.get("trang_thai").and_then(Value::as_str) == Some("la"))
        .collect();
    if ds_la.is_empty() {
        return "Không có máy lạ nào đang chờ.".to_string();
    }
    let mut dong = vec!["Danh sách máy lạ đang chờ:".to_string()];
    for tb in ds_la.iter().take(10) {
        let mac = tb.get("mac").and_then(Value::as_str).unwrap_or("?");
        let ip = tb.get("ip").and_then(Value::as_str).unwrap_or("chưa rõ");
        let ten = match tb.get("ten_tu_khai").and_then(Value::as_str).filter(|s| !s.is_empty()) {
            Some(tk) => format!("{tk} (tự khai)"),
            None => "(không tên)".to_string(),
        };
        dong.push(format!("• {mac} · IP {ip} · {ten}"));
    }
    if ds_la.len() > 10 {
        dong.push(format!("• ... và {} máy khác.", ds_la.len() - 10));
    }
    dong.join("\n")
}

fn loi_phuong_thuc() -> LoiApi {
    LoiApi::new(
        405_u16,
        "Phương thức HTTP không được hỗ trợ.",
        Some("invalid_request_error"),
        Some("method_not_allowed"),
    )
}

fn lay_danh_sach(state: &AppState, query: Option<&str>) -> Result<Response, LoiApi> {
    let so = doc_so_thiet_bi(state)?;
    let params = doc_query_params(query);
    let trang_thai_loc = query_get_trimmed(&params, "trang_thai");
    let q_loc = query_get_trimmed(&params, "q").map(|s| bo_dau(&s));

    let Some(tb_map) = so.get("thiet_bi").and_then(Value::as_object) else {
        return Err(loi_kho_hong());
    };
    let mut ket_qua = Vec::new();
    for tb in tb_map.values() {
        if let Some(ref tt) = trang_thai_loc
            && tb.get("trang_thai").and_then(Value::as_str) != Some(tt.as_str())
        {
            continue;
        }
        if let Some(ref tu_khoa) = q_loc {
            let mac = tb
                .get("mac")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_ascii_lowercase();
            let ten = bo_dau(tb.get("ten").and_then(Value::as_str).unwrap_or(""));
            let ten_tk = bo_dau(tb.get("ten_tu_khai").and_then(Value::as_str).unwrap_or(""));
            let ip = tb
                .get("ip")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_ascii_lowercase();
            if !mac.contains(tu_khoa.as_str())
                && !ten.contains(tu_khoa.as_str())
                && !ten_tk.contains(tu_khoa.as_str())
                && !ip.contains(tu_khoa.as_str())
            {
                continue;
            }
        }
        ket_qua.push(tb.clone());
        if ket_qua.len() >= TOI_DA_DONG_DS {
            break;
        }
    }
    Ok(json_no_store(Value::Array(ket_qua)))
}

fn lay_trang_thai(state: &AppState) -> Response {
    let so = match doc_so_thiet_bi(state) {
        Ok(s) => s,
        Err(_) => {
            return json_no_store(json!({
                "tong": 0,
                "la": 0,
                "quen": 0,
                "bo_qua": 0,
                "chua_bao": 0,
                "da_chot": false,
                "tam_dung": false,
                "dich_hop_le": false,
                "loi_kho": true,
                "trang_thai_nguon": {},
                "bao_loi": false,
            }));
        }
    };

    let tb_map = so.get("thiet_bi").and_then(Value::as_object);
    let mut tong: usize = 0;
    let mut la: usize = 0;
    let mut quen: usize = 0;
    let mut bo_qua: usize = 0;
    let mut chua_bao: usize = 0;
    let mut bao_loi = false;
    let cfg = &so["cau_hinh_bao"];
    let dang_bao = quet::dang_bao(&so);
    let tam_dung = so.get("tam_dung").and_then(Value::as_bool).unwrap_or(false);
    let cac_khoa: Vec<_> = quet::dich_hien_hanh(cfg).map(|(_, _, khoa)| khoa).collect();

    if let Some(m) = tb_map {
        tong = m.len();
        for tb in m.values() {
            match tb.get("trang_thai").and_then(Value::as_str) {
                Some("la") => {
                    la += 1;
                    let da_bao_trong = tb
                        .get("da_bao")
                        .and_then(Value::as_object)
                        .is_none_or(Map::is_empty);
                    if da_bao_trong {
                        chua_bao += 1;
                    }
                    if dang_bao && !tam_dung
                        && !(tb["ngau_nhien"] == true && cfg["bao_mac_ngau_nhien"] == "khong")
                        && cac_khoa.iter().any(|khoa| {
                            tb["da_bao"][khoa].is_null()
                                && tb["lan_loi_bao"][khoa].as_u64().unwrap_or(0) >= TOI_DA_THU_LAI_BAO
                        })
                    {
                        bao_loi = true;
                    }
                }
                Some("quen") => quen += 1,
                Some("bo_qua") => bo_qua += 1,
                _ => {}
            }
        }
    }

    let cac_dich = so
        .get("cau_hinh_bao")
        .and_then(Value::as_object)
        .and_then(|o| o.get("dich"))
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    let (_, co_dich_hop_le) = trich_dich_hop_le(state, cac_dich);

    let da_chot = so.get("da_chot").and_then(Value::as_bool).unwrap_or(false);
    if dang_bao && tam_dung && cac_khoa.iter().any(|khoa| {
        so["bao_cho"][khoa]["lan_loi"].as_u64().unwrap_or(0) >= TOI_DA_THU_LAI_BAO
    }) {
        bao_loi = true;
    }
    let trang_thai_nguon = so
        .get("trang_thai_nguon")
        .cloned()
        .unwrap_or_else(|| Value::Object(Map::new()));

    json_no_store(json!({
        "tong": tong,
        "la": la,
        "quen": quen,
        "bo_qua": bo_qua,
        "chua_bao": chua_bao,
        "da_chot": da_chot,
        "tam_dung": tam_dung,
        "dich_hop_le": co_dich_hop_le,
        "loi_kho": false,
        "trang_thai_nguon": trang_thai_nguon,
        "bao_loi": bao_loi,
    }))
}

fn chot_so(state: &AppState) -> Result<Response, LoiApi> {
    let dem = {
        let _g = giu(&state.quan_tri.so_thiet_bi.khoa_ghi);
        let mut so = doc_so_raw(state)?;
        let Some(tb_map) = so.get_mut("thiet_bi").and_then(Value::as_object_mut) else {
            return Err(loi_kho_hong());
        };
        let mut dem: usize = 0;
        for tb in tb_map.values_mut() {
            if let Some(obj) = tb.as_object_mut()
                && obj.get("trang_thai").and_then(Value::as_str) == Some("la")
            {
                obj.insert("trang_thai".to_string(), Value::String("quen".to_string()));
                dem += 1;
            }
        }
        so["da_chot"] = Value::Bool(true);
        so["tam_dung"] = Value::Bool(false);
        so["bao_cho"] = json!({});
        ghi_so_raw(state, &so)?;
        dem
    };

    let mut them = BTreeMap::new();
    them.insert("so_luong".to_string(), json!(dem));
    ghi_nhat_ky(
        state,
        "thong_tin",
        &format!("Quản trị viên đã chốt sổ ({dem} máy thành quen)"),
        them,
    );
    Ok(json_no_store(json!({
        "ok": true,
        "da_chot": true,
        "so_luong": dem,
    })))
}

fn tiep_tuc(state: &AppState) -> Result<Response, LoiApi> {
    {
        let _g = giu(&state.quan_tri.so_thiet_bi.khoa_ghi);
        let mut so = doc_so_raw(state)?;
        so["tam_dung"] = Value::Bool(false);
        // Báo tiếp là tiêu thụ cảnh báo bão đang chờ: các máy đang chờ sẽ được
        // gộp vào tin báo thường ở lượt quét sau.
        so["bao_cho"] = json!({});
        ghi_so_raw(state, &so)?;
    }
    ghi_nhat_ky(
        state,
        "thong_tin",
        "Quản trị viên đã tiếp tục báo thiết bị",
        BTreeMap::new(),
    );
    Ok(json_no_store(json!({
        "ok": true,
        "tam_dung": false,
    })))
}

fn lay_cau_hinh_bao(state: &AppState) -> Result<Response, LoiApi> {
    let so = doc_so_thiet_bi(state)?;
    let mut ch = so
        .get("cau_hinh_bao")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_else(|| {
            let mut m = Map::new();
            m.insert("bat".to_string(), Value::Bool(false));
            m.insert("dich".to_string(), Value::Array(Vec::new()));
            m.insert(
                "bao_mac_ngau_nhien".to_string(),
                Value::String("gop".to_string()),
            );
            m
        });
    let raw_dich = ch
        .get("dich")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let (ds_dich, _) = trich_dich_hop_le(state, &raw_dich);
    ch.insert("dich".to_string(), Value::Array(ds_dich));
    let co_the_chon = gui_ra::moi_kenh(state).into_iter().map(|(m, k)| json!({"module": m, "ten": k.ten.as_ref().unwrap_or(&k.kenh_id), "kenh_id": k.kenh_id}));
    ch.insert("co_the_chon".to_string(), co_the_chon.collect());
    Ok(json_no_store(Value::Object(ch)))
}

async fn luu_cau_hinh_bao(state: &AppState, req: Request) -> Result<Response, LoiApi> {
    let body = doc_than_json_mac_dinh(state, req).await?;
    dat_cau_hinh_bao(state, &body).map(json_no_store)
}

/// Kiểm và lưu cấu hình báo tin; trả cấu hình đã lưu.
pub(crate) fn dat_cau_hinh_bao(state: &AppState, body: &Map<String, Value>) -> Result<Value, LoiApi> {
    dat_cau_hinh_voi_kenh(state, body, |mid| {
        gui_ra::lay_danh_sach_kenh(state, mid).map(|ds| ds.into_iter().map(|k| k.kenh_id).collect())
    })
}

fn dat_cau_hinh_voi_kenh(
    state: &AppState,
    body: &Map<String, Value>,
    lay_kenh: impl Fn(&str) -> Result<Vec<String>, LoiApi>,
) -> Result<Value, LoiApi> {
    let bat = match body.get("bat") {
        None => false,
        Some(Value::Bool(b)) => *b,
        Some(_) => {
            return Err(LoiApi::new(
                400_u16,
                "Trường «bat» phải là true hoặc false.",
                Some("invalid_request_error"),
                Some("invalid_request"),
            ));
        }
    };
    let bao_nn = match body.get("bao_mac_ngau_nhien") {
        None => "gop",
        Some(Value::String(s)) => s.as_str(),
        Some(_) => {
            return Err(LoiApi::new(
                400_u16,
                "Trường «bao_mac_ngau_nhien» phải là một trong [\"gop\", \"co\", \"khong\"].",
                Some("invalid_request_error"),
                Some("invalid_request"),
            ));
        }
    };
    if !CHE_DO_MAC_NGAU_NHIEN_HOP_LE.contains(&bao_nn) {
        return Err(LoiApi::new(
            400_u16,
            "Trường «bao_mac_ngau_nhien» phải là một trong [\"gop\", \"co\", \"khong\"].",
            Some("invalid_request_error"),
            Some("invalid_request"),
        ));
    }

    let raw_dich = match body.get("dich") {
        None => Vec::new(),
        Some(Value::Array(arr)) => arr.clone(),
        Some(_) => {
            return Err(LoiApi::new(
                400_u16,
                "Trường «dich» phải là danh sách.",
                Some("invalid_request_error"),
                Some("invalid_request"),
            ));
        }
    };

    let mut dich_luu = Vec::with_capacity(raw_dich.len());
    for d in raw_dich {
        let Some(obj) = d.as_object() else {
            return Err(LoiApi::new(
                400_u16,
                "Mục trong «dich» phải là object.",
                Some("invalid_request_error"),
                Some("invalid_request"),
            ));
        };
        let Some(mid) = obj
            .get("module")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        else {
            return Err(LoiApi::new(
                400_u16,
                "Mục trong «dich» thiếu «module».",
                Some("invalid_request_error"),
                Some("invalid_request"),
            ));
        };

        let ds_kenh = match lay_kenh(mid) {
            Ok(ds) => ds,
            Err(e) if e.ma == 404 => {
                return Err(LoiApi::new(
                    400_u16,
                    format!("Module «{mid}» không tồn tại hoặc chưa hỗ trợ chuẩn gửi ra «kenh_ra»."),
                    Some("invalid_request_error"),
                    Some("module_khong_co"),
                ));
            }
            Err(e) => return Err(e),
        };
        if ds_kenh.is_empty() {
            return Err(LoiApi::new(
                400_u16,
                format!("Module «{mid}» chưa có đích gửi nào khả dụng."),
                Some("invalid_request_error"),
                Some("chua_co_kenh"),
            ));
        }

        let kid_opt = match obj.get("kenh_id") {
            None | Some(Value::Null) => None,
            Some(Value::String(s)) => {
                let t = s.trim();
                if t.is_empty() {
                    None
                } else {
                    Some(t.to_string())
                }
            }
            Some(_) => {
                return Err(LoiApi::new(
                    400_u16,
                    "Trường «kenh_id» phải là chuỗi.",
                    Some("invalid_request_error"),
                    Some("invalid_request"),
                ));
            }
        };

        let kid = match kid_opt {
            Some(id) => id,
            None => {
                if ds_kenh.len() == 1 {
                    ds_kenh[0].clone()
                } else {
                    return Err(LoiApi::new(
                        400_u16,
                        format!("Phải chỉ định «kenh_id» vì module «{mid}» có nhiều đích."),
                        Some("invalid_request_error"),
                        Some("kenh_required"),
                    ));
                }
            }
        };

        if !ds_kenh.contains(&kid) {
            return Err(LoiApi::new(
                400_u16,
                format!("Đích «{kid}» không tồn tại trong module «{mid}»."),
                Some("invalid_request_error"),
                Some("kenh_khong_co"),
            ));
        }

        // Loại trùng cặp (module, kenh_id) để không gửi hai tin giống nhau.
        if dich_luu.iter().any(|d: &Value| d["module"] == mid && d["kenh_id"] == kid) {
            continue;
        }
        // Lưu sạch KHÔNG kèm cờ `hop_le`.
        dich_luu.push(json!({
            "module": mid,
            "kenh_id": kid,
        }));
    }

    let cau_hinh_moi = json!({
        "bat": bat,
        "dich": dich_luu,
        "bao_mac_ngau_nhien": bao_nn,
    });

    {
        let _g = giu(&state.quan_tri.so_thiet_bi.khoa_ghi);
        let mut so = doc_so_raw(state)?;
        so["cau_hinh_bao"] = cau_hinh_moi.clone();
        if !bat {
            // Tắt báo là bỏ luôn đợt bão đang chờ gửi: bật lại không gửi chuyện cũ.
            so["bao_cho"] = json!({});
        }
        ghi_so_raw(state, &so)?;
    }
    Ok(cau_hinh_moi)
}

async fn gui_thu_bao(state: &AppState) -> Result<Response, LoiApi> {
    let so = doc_so_thiet_bi(state)?;
    let danh_sach_dich = so
        .get("cau_hinh_bao")
        .and_then(Value::as_object)
        .and_then(|o| o.get("dich"))
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    if danh_sach_dich.is_empty() {
        return Err(LoiApi::new(
            400_u16,
            "Chưa cấu hình đích gửi nào.",
            Some("invalid_request_error"),
            Some("chua_co_kenh"),
        ));
    }

    let noi_dung_thu = json!({
        "van_ban": "Thử nghiệm kênh báo sổ thiết bị web2api",
    });
    let mut ket_qua = Vec::with_capacity(danh_sach_dich.len());
    let mut tat_ca_ok = true;

    for d in danh_sach_dich {
        let mid = d.get("module").and_then(Value::as_str).unwrap_or("");
        let kid = d.get("kenh_id").and_then(Value::as_str).unwrap_or("");
        let kq = gui_ra::gui_den_dich(
            state,
            mid,
            if kid.is_empty() { None } else { Some(kid) },
            noi_dung_thu.clone(),
            "so_thiet_bi",
        )
        .await;
        match kq {
            Ok(_) => {
                ket_qua.push(json!({
                    "module": mid,
                    "kenh_id": kid,
                    "ok": true,
                    "loi": Value::Null,
                }));
            }
            Err(_) => {
                tat_ca_ok = false;
                tracing::warn!(module = %mid, "Thử gửi tin báo sổ thiết bị thất bại");
                ket_qua.push(json!({
                    "module": mid,
                    "kenh_id": kid,
                    "ok": false,
                    "loi": "gui_that_bai",
                }));
            }
        }
    }

    Ok(json_no_store(json!({
        "ok": tat_ca_ok,
        "ket_qua": ket_qua,
    })))
}

async fn sua_thiet_bi(state: &AppState, mac_param: &str, req: Request) -> Result<Response, LoiApi> {
    let mac_chuan = kiem_mac_url(mac_param)?;
    let body = doc_than_json_mac_dinh(state, req).await?;

    let trang_thai = match body.get("trang_thai") {
        None | Some(Value::Null) => None,
        Some(Value::String(s)) => {
            if !TRANG_THAI_HOP_LE.contains(&s.as_str()) {
                return Err(LoiApi::new(
                    400_u16,
                    "Trường «trang_thai» phải là một trong [\"quen\", \"la\", \"bo_qua\"].",
                    Some("invalid_request_error"),
                    Some("invalid_request"),
                ));
            }
            Some(s.as_str())
        }
        Some(_) => {
            return Err(LoiApi::new(
                400_u16,
                "Trường «trang_thai» phải là một trong [\"quen\", \"la\", \"bo_qua\"].",
                Some("invalid_request_error"),
                Some("invalid_request"),
            ));
        }
    };

    let ten = match body.get("ten") {
        None => None,
        Some(Value::Null) => Some(None),
        Some(Value::String(s)) => Some(Some(s.as_str())),
        Some(_) => {
            return Err(LoiApi::new(
                400_u16,
                "Trường «ten» phải là chuỗi.",
                Some("invalid_request_error"),
                Some("invalid_request"),
            ));
        }
    };

    let tb = cap_nhat_trang_thai_thiet_bi(state, &mac_chuan, trang_thai, ten)?.ok_or_else(|| {
        LoiApi::new(
            404_u16,
            "Không tìm thấy thiết bị trong sổ.",
            Some("invalid_request_error"),
            Some("thiet_bi_khong_co"),
        )
    })?;

    Ok(json_no_store(tb))
}

fn xoa_thiet_bi(state: &AppState, mac_param: &str) -> Result<Response, LoiApi> {
    let mac_chuan = kiem_mac_url(mac_param)?;
    {
        let _g = giu(&state.quan_tri.so_thiet_bi.khoa_ghi);
        let mut so = doc_so_raw(state)?;
        let Some(tb_map) = so.get_mut("thiet_bi").and_then(Value::as_object_mut) else {
            return Err(loi_kho_hong());
        };
        if tb_map.remove(&mac_chuan).is_none() {
            return Err(LoiApi::new(
                404_u16,
                "Không tìm thấy thiết bị trong sổ.",
                Some("invalid_request_error"),
                Some("thiet_bi_khong_co"),
            ));
        }
        ghi_so_raw(state, &so)?;
    }

    let mac_che = che_mac(&mac_chuan);
    let mut them = BTreeMap::new();
    them.insert("mac".to_string(), Value::String(mac_che.clone()));
    ghi_nhat_ky(
        state,
        "thong_tin",
        &format!("Đã xoá thiết bị {mac_che} khỏi sổ"),
        them,
    );
    Ok(json_no_store(json!({
        "ok": true,
        "mac": mac_chuan,
    })))
}

/// Xử lý `GET /api/so-thiet-bi`.
pub async fn danh_sach_root(State(state): State<AppState>, req: Request) -> Response {
    if let Err(loi) = can_quan_tri(&state, &req) {
        return loi_no_store(loi);
    }
    let query = req.uri().query().map(str::to_string);
    match lay_danh_sach(&state, query.as_deref()) {
        Ok(resp) => resp,
        Err(loi) => loi_no_store(loi),
    }
}

/// Điều phối duy nhất cho `/api/so-thiet-bi/{*duong}` (tránh xung đột route tĩnh/động trên axum 0.8).
pub async fn dieu_phoi_duong(
    State(state): State<AppState>,
    Path(duong_tho): Path<String>,
    req: Request,
) -> Response {
    if let Err(loi) = can_quan_tri(&state, &req) {
        return loi_no_store(loi);
    }

    let method = req.method().clone();
    let duong = percent_decode_path(&duong_tho);
    let kq = match duong.as_str() {
        "trang-thai" => {
            if method == Method::GET {
                Ok(lay_trang_thai(&state))
            } else {
                Err(loi_phuong_thuc())
            }
        }
        "chot" => {
            if method == Method::POST {
                chot_so(&state)
            } else {
                Err(loi_phuong_thuc())
            }
        }
        "tiep-tuc" => {
            if method == Method::POST {
                tiep_tuc(&state)
            } else {
                Err(loi_phuong_thuc())
            }
        }
        "bao" => match method {
            Method::GET => lay_cau_hinh_bao(&state),
            Method::PUT => luu_cau_hinh_bao(&state, req).await,
            _ => Err(loi_phuong_thuc()),
        },
        "bao/thu" => {
            if method == Method::POST {
                gui_thu_bao(&state).await
            } else {
                Err(loi_phuong_thuc())
            }
        }
        mac => match method {
            Method::PATCH => sua_thiet_bi(&state, mac, req).await,
            Method::DELETE => xoa_thiet_bi(&state, mac),
            _ => Err(loi_phuong_thuc()),
        },
    };

    match kq {
        Ok(resp) => resp,
        Err(loi) => loi_no_store(loi),
    }
}

/// Dựng router con cho `/api/so-thiet-bi` và `/api/so-thiet-bi/{*duong}`.
pub fn tao_router() -> Router<AppState> {
    Router::new()
        .route("/api/so-thiet-bi", get(danh_sach_root))
        .route("/api/so-thiet-bi/{*duong}", any(dieu_phoi_duong))
}
