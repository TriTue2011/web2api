//! Tuyến `/api/tim-kiem/*`: nguồn tri thức, quy trình tìm kiếm thuần lõi và cây mục lục.

use std::collections::{BTreeMap, BTreeSet};
use std::time::Instant;

use axum::Router;
use axum::extract::{Request, State};
use axum::http::StatusCode;
use axum::response::Response;
use axum::routing::{get, post};
use serde_json::{Map, Value, json};

use crate::AppState;
use crate::kho;
use crate::loi::LoiApi;
use crate::xac_thuc::{DanhTinh, LoaiNguoiGoi, khop_pham_vi, kiem_tra_pham_vi};
use crate::xac_thuc_web::{can_quan_tri, xac_thuc_v1};

use super::tien_ich::{
    bo_dau, doc_than_json_mac_dinh, json_no_store, json_status_no_store, loi_no_store,
};

pub const TRAN_SO_TANG: usize = 8;
pub const MAC_DINH_DO_SAU_MUC_LUC: usize = 6;
pub const MAC_DINH_SO_NUT_MUC_LUC: usize = 2000;

const TOAN_TU_THUAN: &[&str] = &[
    "gop",
    "loc",
    "cat",
    "gop_ngu_canh",
    "cay",
    "muc_luc",
    "chi_muc",
];

pub fn tao_router() -> Router<AppState> {
    Router::new()
        .route("/api/tim-kiem/nguon", get(lay_nguon_tim_kiem))
        .route("/api/tim-kiem", post(goi_tim_kiem))
        .route("/api/tim-kiem/muc-luc", post(lay_muc_luc))
}

fn env_usize_duong(ten: &str, mac_dinh: usize) -> usize {
    std::env::var(ten)
        .ok()
        .and_then(|s| s.trim().parse::<usize>().ok())
        .filter(|v| *v > 0_usize)
        .unwrap_or(mac_dinh)
}

/// Kiểm tra số nguyên chặt (loại bool, float kể cả `1.0`, chuỗi) trong khoảng `[toi_thieu, toi_da]`.
fn so_nguyen_chat(val: &Value, ten: &str, toi_thieu: i64, toi_da: i64) -> Result<i64, LoiApi> {
    let Some(num) = val.as_number() else {
        return Err(LoiApi::new(
            400_u16,
            format!("«{ten}» phải là số nguyên"),
            Some("invalid_request_error"),
            Some("invalid_request"),
        ));
    };
    let n = if let Some(i) = num.as_i64() {
        i
    } else if let Some(u) = num.as_u64() {
        i64::try_from(u).map_err(|_| {
            LoiApi::new(
                400_u16,
                format!("«{ten}» vượt ngoài khoảng cho phép ({toi_thieu}..={toi_da})"),
                Some("invalid_request_error"),
                Some("invalid_request"),
            )
        })?
    } else {
        return Err(LoiApi::new(
            400_u16,
            format!("«{ten}» phải là số nguyên"),
            Some("invalid_request_error"),
            Some("invalid_request"),
        ));
    };
    if n < toi_thieu || n > toi_da {
        return Err(LoiApi::new(
            400_u16,
            format!("«{ten}» phải nằm trong khoảng {toi_thieu}..={toi_da}"),
            Some("invalid_request_error"),
            Some("invalid_request"),
        ));
    }
    Ok(n)
}

fn loi_quy_trinh_response(
    ma: u16,
    thong_diep: &str,
    code: &str,
    tang_loi: &str,
    bao_cao: &[Value],
) -> Response {
    let status = StatusCode::from_u16(ma).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
    let loai = if ma == 403_u16 {
        "insufficient_scope"
    } else if ma == 504_u16 {
        "server_error"
    } else {
        "invalid_request_error"
    };
    json_status_no_store(
        status,
        json!({
            "error": {
                "message": thong_diep,
                "type": loai,
                "code": code,
                "tang_loi": tang_loi,
                "bao_cao": bao_cao,
            },
            "bao_cao": bao_cao,
        }),
    )
}

// ───────────── Truy xuất đường dẫn lồng ─────────────

fn tra_cuu_duong_dan<'a>(goc: &'a Value, cac_khoa: &[&str]) -> Option<&'a Value> {
    let mut hien = goc;
    for k in cac_khoa {
        match hien.as_object().and_then(|o| o.get(*k)) {
            Some(v) => hien = v,
            None => return None,
        }
    }
    Some(hien)
}

fn lay_gia_tri_truong<'a>(item: &'a Map<String, Value>, duong_dan: &str) -> Option<&'a Value> {
    let parts: Vec<&str> = duong_dan
        .trim()
        .split('.')
        .filter(|p| !p.is_empty())
        .collect();
    if parts.is_empty() {
        return None;
    }

    if let Some(truong) = item.get("truong").filter(|v| v.is_object()) {
        if parts[0] == "truong"
            && parts.len() > 1_usize
            && let Some(v) = tra_cuu_duong_dan(truong, &parts[1..])
        {
            return Some(v);
        }
        if let Some(v) = tra_cuu_duong_dan(truong, &parts) {
            return Some(v);
        }
        if let Some(v) = truong.as_object().and_then(|o| o.get(duong_dan)) {
            return Some(v);
        }
    }

    lay_gia_tri_tu_map(item, &parts).or_else(|| item.get(duong_dan))
}

fn lay_gia_tri_tu_map<'a>(map: &'a Map<String, Value>, parts: &[&str]) -> Option<&'a Value> {
    let (dau, duoi) = parts.split_first()?;
    let val = map.get(*dau)?;
    if duoi.is_empty() {
        Some(val)
    } else {
        tra_cuu_duong_dan(val, duoi)
    }
}

fn gia_tri_cho_so_sanh(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Bool(b) => if *b { "True" } else { "False" }.to_string(),
        Value::Number(n) => n.to_string(),
        Value::Null => "None".to_string(),
        other => serde_json::to_string(other).unwrap_or_default(),
    }
}

fn so_sanh_tu_den(thuc_te: &Value, moc: &Value, la_tu: bool) -> bool {
    if let (Some(a), Some(b)) = (
        thuc_te.as_number().and_then(|n| n.as_f64()),
        moc.as_number().and_then(|n| n.as_f64()),
    ) {
        return if la_tu { a >= b } else { a <= b };
    }
    if let (Some(a), Some(b)) = (thuc_te.as_str(), moc.as_str()) {
        return if la_tu { a >= b } else { a <= b };
    }
    false
}

fn khop_dieu_kien(gia_tri_that: Option<&Value>, dieu_kien: &Value) -> bool {
    let Some(gt) = gia_tri_that else {
        return false;
    };

    if let Some(obj) = dieu_kien.as_object() {
        let co_khac = obj.contains_key("khac");
        let co_tu = obj.contains_key("tu");
        let co_den = obj.contains_key("den");

        if co_khac && let Some(v_khac) = obj.get("khac") {
            if let Some(arr) = v_khac.as_array() {
                if arr.contains(gt) {
                    return false;
                }
            } else if gt == v_khac {
                return false;
            }
        }

        if co_tu || co_den {
            if gt.is_null() {
                return false;
            }
            if let Some(tu) = obj.get("tu").filter(|v| !v.is_null())
                && !so_sanh_tu_den(gt, tu, true)
            {
                return false;
            }
            if let Some(den) = obj.get("den").filter(|v| !v.is_null())
                && !so_sanh_tu_den(gt, den, false)
            {
                return false;
            }
        }

        if !co_khac && !co_tu && !co_den && gt != dieu_kien {
            return false;
        }
        return true;
    }

    if let Some(arr) = dieu_kien.as_array() {
        return arr.contains(gt);
    }

    gt == dieu_kien
}

// ───────────── Các toán tử thuần của lõi ─────────────

/// Hợp nhất danh sách kết quả bằng Reciprocal Rank Fusion (RRF): `điểm = Σ 1 / (k + hạng)`.
pub(crate) fn toan_tu_gop(du_lieu_vao: &Map<String, Value>, k: i64) -> Map<String, Value> {
    let mut danh_sach_nguon: Vec<Vec<Map<String, Value>>> = Vec::new();

    if let Some(ds_val) = du_lieu_vao.get("danh_sach").and_then(Value::as_array) {
        for sub in ds_val {
            if let Some(sub_arr) = sub.as_array() {
                let items: Vec<Map<String, Value>> = sub_arr
                    .iter()
                    .filter_map(Value::as_object)
                    .cloned()
                    .collect();
                danh_sach_nguon.push(items);
            }
        }
    } else if let Some(muc_arr) = du_lieu_vao.get("muc").and_then(Value::as_array) {
        if muc_arr.first().is_some_and(Value::is_array) {
            for sub in muc_arr {
                if let Some(sub_arr) = sub.as_array() {
                    let items: Vec<Map<String, Value>> = sub_arr
                        .iter()
                        .filter_map(Value::as_object)
                        .cloned()
                        .collect();
                    danh_sach_nguon.push(items);
                }
            }
        } else {
            let mut nhom: BTreeMap<String, Vec<Map<String, Value>>> = BTreeMap::new();
            for item in muc_arr.iter().filter_map(Value::as_object) {
                let nguon_id = item
                    .get("nguon")
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
                    .unwrap_or("mac_dinh")
                    .to_string();
                nhom.entry(nguon_id).or_default().push(item.clone());
            }
            danh_sach_nguon.extend(nhom.into_values());
        }
    }

    let mut out = du_lieu_vao.clone();
    if danh_sach_nguon.is_empty() {
        let muc_cu = du_lieu_vao
            .get("muc")
            .filter(|v| v.is_array())
            .cloned()
            .unwrap_or_else(|| json!([]));
        out.insert("muc".to_string(), muc_cu);
        return out;
    }

    let mut bang_diem: BTreeMap<String, f64> = BTreeMap::new();
    let mut ban_ghi: BTreeMap<String, Map<String, Value>> = BTreeMap::new();
    let k_f64 = k as f64;

    for (ds_idx, ds) in danh_sach_nguon.iter().enumerate() {
        for (hang_0, item) in ds.iter().enumerate() {
            let hang = (hang_0 + 1_usize) as f64;
            let m_id = item
                .get("id")
                .filter(|v| !v.is_null())
                .map(gia_tri_cho_so_sanh)
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| format!("idx_{ds_idx}_{hang_0}"));
            let diem_them = 1.0_f64 / (k_f64 + hang);
            *bang_diem.entry(m_id.clone()).or_insert(0.0_f64) += diem_them;
            ban_ghi.entry(m_id).or_insert_with(|| item.clone());
        }
    }

    let mut xep: Vec<(String, f64)> = bang_diem.into_iter().collect();
    xep.sort_by(|a, b| b.1.total_cmp(&a.1));

    let mut ket_qua_muc = Vec::with_capacity(xep.len());
    for (m_id, tong_diem) in xep {
        if let Some(mut muc) = ban_ghi.remove(&m_id) {
            let diem_tron = (tong_diem * 100_000_000.0_f64).round() / 100_000_000.0_f64;
            muc.insert("diem".to_string(), json!(diem_tron));
            muc.insert("nguon_ngoai".to_string(), Value::Bool(true));
            ket_qua_muc.push(Value::Object(muc));
        }
    }

    out.insert("muc".to_string(), Value::Array(ket_qua_muc));
    out
}

pub(crate) fn toan_tu_loc(
    du_lieu_vao: &Map<String, Value>,
    dieu_kien: &Map<String, Value>,
) -> Map<String, Value> {
    let mut out = du_lieu_vao.clone();
    let Some(muc_in) = du_lieu_vao.get("muc").and_then(Value::as_array) else {
        out.insert("muc".to_string(), json!([]));
        return out;
    };
    if dieu_kien.is_empty() {
        return out;
    }

    let mut ket_qua = Vec::new();
    for item in muc_in.iter().filter_map(Value::as_object) {
        let mut khop = true;
        for (k, v) in dieu_kien {
            let gt = lay_gia_tri_truong(item, k);
            if !khop_dieu_kien(gt, v) {
                khop = false;
                break;
            }
        }
        if khop {
            ket_qua.push(Value::Object(item.clone()));
        }
    }
    out.insert("muc".to_string(), Value::Array(ket_qua));
    out
}

pub(crate) fn toan_tu_cat(du_lieu_vao: &Map<String, Value>, so_luong: i64) -> Map<String, Value> {
    let mut out = du_lieu_vao.clone();
    let Some(muc_in) = du_lieu_vao.get("muc").and_then(Value::as_array) else {
        out.insert("muc".to_string(), json!([]));
        return out;
    };
    let n = usize::try_from(so_luong.max(0_i64)).unwrap_or(0_usize);
    let da_cat: Vec<Value> = muc_in.iter().take(n).cloned().collect();
    out.insert("muc_truoc_cat".to_string(), Value::Array(muc_in.clone()));
    out.insert("muc".to_string(), Value::Array(da_cat));
    out
}

pub(crate) fn toan_tu_gop_ngu_canh(
    du_lieu_vao: &Map<String, Value>,
    tran_ky_tu: i64,
) -> Map<String, Value> {
    let mut out = du_lieu_vao.clone();
    let Some(muc_in) = du_lieu_vao.get("muc").and_then(Value::as_array) else {
        out.insert("muc".to_string(), json!([]));
        return out;
    };
    let tran = usize::try_from(tran_ky_tu.max(0_i64)).unwrap_or(0_usize);
    let mut tong: usize = 0;
    let mut ket_qua = Vec::new();
    for item in muc_in.iter().filter_map(Value::as_object) {
        let doan_len = item
            .get("doan")
            .and_then(Value::as_str)
            .map(|s| s.chars().count())
            .unwrap_or(0_usize);
        if tong.saturating_add(doan_len) <= tran {
            ket_qua.push(Value::Object(item.clone()));
            tong = tong.saturating_add(doan_len);
        } else {
            break;
        }
    }
    out.insert("muc".to_string(), Value::Array(ket_qua));
    out
}

pub(crate) fn dem_cay_nut(muc_ds: &[Value], cay_cfg: &Map<String, Value>) -> Vec<Value> {
    let truong_ten = cay_cfg
        .get("truong")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .unwrap_or("duong_dan");
    let goc = cay_cfg
        .get("goc")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .trim_matches('/');

    let mut cac_nut: BTreeMap<String, usize> = BTreeMap::new();
    for item in muc_ds.iter().filter_map(Value::as_object) {
        let Some(val) = lay_gia_tri_truong(item, truong_ten) else {
            continue;
        };
        if val.is_null() {
            continue;
        }
        let path_s = gia_tri_cho_so_sanh(val);
        let path = path_s.trim().trim_matches('/');
        if path.is_empty() {
            continue;
        }
        if !goc.is_empty() {
            let tien_to = format!("{goc}/");
            if let Some(rest) = path.strip_prefix(&tien_to) {
                let con = rest.trim_matches('/');
                if let Some(nhanh) = con.split('/').next().filter(|s| !s.is_empty()) {
                    let duong_nut = format!("{goc}/{nhanh}");
                    *cac_nut.entry(duong_nut).or_insert(0_usize) += 1_usize;
                }
            }
        } else if let Some(nhanh) = path.split('/').next().filter(|s| !s.is_empty()) {
            *cac_nut.entry(nhanh.to_string()).or_insert(0_usize) += 1_usize;
        }
    }

    cac_nut
        .into_iter()
        .map(|(duong, so_muc)| json!({"duong": duong, "so_muc": so_muc}))
        .collect()
}

pub(crate) fn dem_mat(muc_ds: &[Value], danh_sach_mat: &[Value]) -> Map<String, Value> {
    let mut ket_qua = Map::new();
    for mat_v in danh_sach_mat {
        let Some(ten_mat) = mat_v.as_str().map(str::trim).filter(|s| !s.is_empty()) else {
            continue;
        };
            let mut dem: BTreeMap<String, usize> = BTreeMap::new();
        for item in muc_ds.iter().filter_map(Value::as_object) {
            let Some(val) = lay_gia_tri_truong(item, ten_mat) else {
                continue;
            };
            if val.is_null() {
                continue;
            }
            if let Some(arr) = val.as_array() {
                for x in arr {
                    if !x.is_null() {
                        *dem.entry(gia_tri_cho_so_sanh(x)).or_insert(0_usize) += 1_usize;
                    }
                }
            } else if val.is_string() || val.is_number() || val.is_boolean() {
                *dem.entry(gia_tri_cho_so_sanh(val)).or_insert(0_usize) += 1_usize;
            }
        }
        let mut obj = Map::new();
        for (k, v) in dem {
            obj.insert(k, json!(v));
        }
        ket_qua.insert(ten_mat.to_string(), Value::Object(obj));
    }
    ket_qua
}

pub(crate) fn toan_tu_cay(
    du_lieu_vao: &Map<String, Value>,
    cay_cfg: &Map<String, Value>,
) -> Result<Map<String, Value>, LoiApi> {
    let mut out = du_lieu_vao.clone();
    let Some(muc_in) = du_lieu_vao.get("muc").and_then(Value::as_array) else {
        out.insert("muc".to_string(), json!([]));
        return Ok(out);
    };
    if cay_cfg.is_empty() {
        return Ok(out);
    }

    let truong_ten = cay_cfg
        .get("truong")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .unwrap_or("duong_dan");
    let goc = cay_cfg
        .get("goc")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .trim_matches('/');
    let do_sau_opt = match cay_cfg.get("do_sau") {
        None | Some(Value::Null) => None,
        Some(v) => Some(so_nguyen_chat(v, "do_sau", 1_i64, 100_i64)? as usize),
    };

    let mut ket_qua = Vec::new();
    for item in muc_in.iter().filter_map(Value::as_object) {
        if item.get("cay_da_ap").and_then(Value::as_bool) == Some(true) {
            ket_qua.push(Value::Object(item.clone()));
            continue;
        }
        let Some(val) = lay_gia_tri_truong(item, truong_ten) else {
            continue;
        };
        if val.is_null() {
            continue;
        }
        let path_s = gia_tri_cho_so_sanh(val);
        let path = path_s.trim().trim_matches('/');

        if !goc.is_empty() {
            let tien_to = format!("{goc}/");
            if path != goc && !path.starts_with(&tien_to) {
                continue;
            }
            if let Some(ds_max) = do_sau_opt {
                let so_phan = if path == goc {
                    0_usize
                } else {
                    path[goc.len() + 1_usize..]
                        .trim_matches('/')
                        .split('/')
                        .filter(|p| !p.is_empty())
                        .count()
                };
                if so_phan > ds_max {
                    continue;
                }
            }
        } else if let Some(ds_max) = do_sau_opt {
            let so_phan = path.split('/').filter(|p| !p.is_empty()).count();
            if so_phan > ds_max {
                continue;
            }
        }
        ket_qua.push(Value::Object(item.clone()));
    }

    if cay_cfg.get("dem").and_then(Value::as_bool) == Some(true) {
        let nut = dem_cay_nut(&ket_qua, cay_cfg);
        out.insert("cay_nut".to_string(), Value::Array(nut));
    }
    out.insert("muc".to_string(), Value::Array(ket_qua));
    Ok(out)
}

/// Lấy chữ cái đầu chuẩn hoá về `A-Z` (bỏ dấu tiếng Việt, `Đ`/`đ` -> `D`), còn lại `#`.
pub(crate) fn chuan_hoa_chu_cai_dau(s: &str) -> String {
    let trimmed = s.trim();
    let Some(dau) = trimmed.chars().next() else {
        return "#".to_string();
    };
    let khong_dau = bo_dau(&dau.to_string());
    let Some(c) = khong_dau.chars().next() else {
        return "#".to_string();
    };
    let hoa = c.to_ascii_uppercase();
    if hoa.is_ascii_uppercase() {
        hoa.to_string()
    } else {
        "#".to_string()
    }
}

pub(crate) fn dem_chi_muc(muc_ds: &[Value], chi_muc_cfg: &Map<String, Value>) -> Map<String, Value> {
    let truong_ten = chi_muc_cfg
        .get("truong")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("tieu_de");

    let mut dem: BTreeMap<String, usize> = BTreeMap::new();
    for item in muc_ds.iter().filter_map(Value::as_object) {
        // Trường null coi như không có, để còn rơi xuống đoạn/tên thay vì đếm dưới «N» của chữ "None".
        let chu_nguon = lay_gia_tri_truong(item, truong_ten)
            .filter(|v| !v.is_null())
            .or_else(|| item.get("tieu_de").filter(|v| !v.is_null()))
            .or_else(|| item.get("doan").filter(|v| !v.is_null()))
            .or_else(|| item.get("ten").filter(|v| !v.is_null()))
            .map(gia_tri_cho_so_sanh)
            .unwrap_or_default();
        let chu = chuan_hoa_chu_cai_dau(&chu_nguon);
        *dem.entry(chu).or_insert(0_usize) += 1_usize;
    }

    let mut out = Map::new();
    let mut co_thang = None;
    for (k, v) in dem {
        if k == "#" {
            co_thang = Some(v);
        } else {
            out.insert(k, json!(v));
        }
    }
    if let Some(v) = co_thang {
        out.insert("#".to_string(), json!(v));
    }
    out
}

pub(crate) fn toan_tu_chi_muc(
    du_lieu_vao: &Map<String, Value>,
    chi_muc_cfg: &Map<String, Value>,
) -> Map<String, Value> {
    let mut out = du_lieu_vao.clone();
    let Some(muc_in) = du_lieu_vao.get("muc").and_then(Value::as_array) else {
        out.insert("muc".to_string(), json!([]));
        return out;
    };
    if chi_muc_cfg.is_empty() {
        return out;
    }

    let dem = dem_chi_muc(muc_in, chi_muc_cfg);
    let truong_ten = chi_muc_cfg
        .get("truong")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("tieu_de");

    if let Some(chon_raw) = chi_muc_cfg
        .get("chon")
        .filter(|v| !v.is_null())
        .map(gia_tri_cho_so_sanh)
        .filter(|s| !s.trim().is_empty())
    {
        let chon_chuan = chuan_hoa_chu_cai_dau(&chon_raw);
        let mut ket_qua = Vec::new();
        for item in muc_in.iter().filter_map(Value::as_object) {
            let chu_nguon = lay_gia_tri_truong(item, truong_ten)
                .filter(|v| !v.is_null())
                .or_else(|| item.get("tieu_de").filter(|v| !v.is_null()))
                .or_else(|| item.get("doan").filter(|v| !v.is_null()))
                .or_else(|| item.get("ten").filter(|v| !v.is_null()))
                .map(gia_tri_cho_so_sanh)
                .unwrap_or_default();
            if chuan_hoa_chu_cai_dau(&chu_nguon) == chon_chuan {
                ket_qua.push(Value::Object(item.clone()));
            }
        }
        out.insert("muc".to_string(), Value::Array(ket_qua));
    }

    out.insert("chi_muc".to_string(), Value::Object(dem));
    out
}

#[cfg(test)]
mod kiem_thap_11_chi_muc {
    use super::*;

    #[test]
    fn tieu_de_null_roi_xuong_doan_khi_dem_va_chon_chu() {
        let muc = vec![json!({"tieu_de": null, "doan": "Cam"})];
        let cfg = json!({"truong": "tieu_de", "chon": "C"});
        let cfg = cfg.as_object().unwrap();
        let dem = dem_chi_muc(&muc, cfg);
        assert_eq!(dem.get("C"), Some(&json!(1)));
        assert!(!dem.contains_key("N"));
        let mut vao = Map::new();
        vao.insert("muc".to_string(), Value::Array(muc));
        let ra = toan_tu_chi_muc(&vao, cfg);
        assert_eq!(ra["muc"].as_array().map(Vec::len), Some(1));
    }
}

fn item_co_thong_tin_muc(item: &Map<String, Value>) -> bool {
    if item.get("muc_id").is_some_and(|v| !v.is_null()) {
        return true;
    }
    if item
        .get("truong")
        .and_then(Value::as_object)
        .and_then(|o| o.get("muc_id"))
        .is_some_and(|v| !v.is_null())
    {
        return true;
    }
    item.get("vi_tri").is_some_and(|v| !v.is_null())
}

fn item_khop_muc_luc(item: &Map<String, Value>, tai_lieu: Option<&str>, muc_id: &str) -> bool {
    if let Some(tl) = tai_lieu {
        let tl_item = item
            .get("tai_lieu")
            .filter(|v| !v.is_null())
            .or_else(|| {
                item.get("truong")
                    .and_then(Value::as_object)
                    .and_then(|o| o.get("tai_lieu"))
                    .filter(|v| !v.is_null())
            });
        if let Some(t) = tl_item
            && gia_tri_cho_so_sanh(t) != tl
        {
            return false;
        }
    }

    let m_id_item = item
        .get("muc_id")
        .filter(|v| !v.is_null())
        .or_else(|| {
            item.get("truong")
                .and_then(Value::as_object)
                .and_then(|o| o.get("muc_id"))
                .filter(|v| !v.is_null())
        });
    if let Some(m) = m_id_item
        && gia_tri_cho_so_sanh(m) == muc_id
    {
        return true;
    }

    if let Some(vi_tri) = item.get("vi_tri").filter(|v| !v.is_null()) {
        if gia_tri_cho_so_sanh(vi_tri) == muc_id {
            return true;
        }
        if let Some(vt_mid) = vi_tri
            .as_object()
            .and_then(|o| o.get("muc_id"))
            .filter(|v| !v.is_null())
            && gia_tri_cho_so_sanh(vt_mid) == muc_id
        {
            return true;
        }
    }
    false
}

pub(crate) fn toan_tu_muc_luc(
    du_lieu_vao: &Map<String, Value>,
    muc_luc_cfg: &Map<String, Value>,
) -> Map<String, Value> {
    let mut out = du_lieu_vao.clone();
    let Some(muc_in) = du_lieu_vao.get("muc").and_then(Value::as_array) else {
        out.insert("muc".to_string(), json!([]));
        return out;
    };
    if muc_luc_cfg.is_empty() {
        return out;
    }
    let Some(muc_id) = muc_luc_cfg
        .get("muc_id")
        .filter(|v| !v.is_null())
        .map(gia_tri_cho_so_sanh)
        .filter(|s| !s.is_empty())
    else {
        return out;
    };
    let tai_lieu = muc_luc_cfg
        .get("tai_lieu")
        .filter(|v| !v.is_null())
        .map(gia_tri_cho_so_sanh);

    let co_tt = muc_in.iter().filter_map(Value::as_object).any(|o| {
        item_co_thong_tin_muc(o)
            || o.get("muc_luc_da_ap").and_then(Value::as_bool) == Some(true)
    });
    if !co_tt {
        let mut so_do_bo_qua = du_lieu_vao
            .get("so_do_bo_qua")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        let mut nguon_ds: BTreeSet<String> = muc_in
            .iter()
            .filter_map(Value::as_object)
            .filter_map(|o| o.get("nguon").and_then(Value::as_str))
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .collect();
        if nguon_ds.is_empty()
            && let Some(ng) = du_lieu_vao.get("nguon")
        {
            if let Some(s) = ng.as_str().filter(|x| !x.is_empty()) {
                nguon_ds.insert(s.to_string());
            } else if let Some(arr) = ng.as_array() {
                for x in arr.iter().filter_map(Value::as_str).filter(|s| !s.is_empty()) {
                    nguon_ds.insert(x.to_string());
                }
            }
        }
        for ng in nguon_ds {
            let mut cur: Vec<Value> = so_do_bo_qua
                .get(&ng)
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            if !cur.iter().any(|v| v.as_str() == Some("muc_luc")) {
                cur.push(Value::String("muc_luc".to_string()));
            }
            so_do_bo_qua.insert(ng, Value::Array(cur));
        }
        out.insert("so_do_bo_qua".to_string(), Value::Object(so_do_bo_qua));
        return out;
    }

    // Xét cờ đã áp trên từng mục: mục đã lọc giữ nguyên, mục chưa lọc vẫn phải khớp.
    let ket_qua: Vec<Value> = muc_in
        .iter()
        .filter_map(Value::as_object)
        .filter(|o| {
            o.get("muc_luc_da_ap").and_then(Value::as_bool) == Some(true)
                || item_khop_muc_luc(o, tai_lieu.as_deref(), &muc_id)
        })
        .map(|o| Value::Object(o.clone()))
        .collect();
    out.insert("muc".to_string(), Value::Array(ket_qua));
    out
}

/// Kiểm hình dạng cây mục lục: bỏ nút sai, áp trần độ sâu và trần số nút.
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn lam_sach_cay_muc_luc(
    cac_muc_raw: &Value,
    do_sau_hien_tai: usize,
    tran_do_sau: usize,
    dem_nut: &mut usize,
    tran_nut: usize,
) -> Vec<Value> {
    let Some(arr) = cac_muc_raw.as_array() else {
        return Vec::new();
    };
    let mut ket_qua = Vec::new();
    for item in arr {
        if *dem_nut >= tran_nut {
            break;
        }
        let Some(obj) = item.as_object() else {
            continue;
        };
        let Some(id_val) = obj.get("id").filter(|v| !v.is_null()) else {
            continue;
        };
        let Some(td_val) = obj.get("tieu_de").filter(|v| !v.is_null()) else {
            continue;
        };
        let m_id = gia_tri_cho_so_sanh(id_val).trim().to_string();
        let tieu_de = gia_tri_cho_so_sanh(td_val).trim().to_string();
        if m_id.is_empty() || tieu_de.is_empty() {
            continue;
        }

        *dem_nut += 1_usize;
        let cap = obj
            .get("cap")
            .and_then(Value::as_number)
            .and_then(|n| n.as_f64())
            .map(|f| f as i64)
            .unwrap_or_else(|| i64::try_from(do_sau_hien_tai).unwrap_or(0_i64));

        let mut nut_sach = Map::new();
        nut_sach.insert("id".to_string(), Value::String(m_id));
        nut_sach.insert("tieu_de".to_string(), Value::String(tieu_de));
        nut_sach.insert("cap".to_string(), json!(cap));
        if let Some(vt) = obj.get("vi_tri").filter(|v| !v.is_null()) {
            nut_sach.insert("vi_tri".to_string(), vt.clone());
        }
        for (k, v) in obj {
            if !matches!(k.as_str(), "id" | "tieu_de" | "cap" | "vi_tri" | "con") {
                nut_sach.insert(k.clone(), v.clone());
            }
        }
        if let Some(con_raw) = obj.get("con").filter(|v| v.is_array()) {
            if do_sau_hien_tai < tran_do_sau {
                let con_sach = lam_sach_cay_muc_luc(
                    con_raw,
                    do_sau_hien_tai + 1_usize,
                    tran_do_sau,
                    dem_nut,
                    tran_nut,
                );
                nut_sach.insert("con".to_string(), Value::Array(con_sach));
            } else {
                nut_sach.insert("con".to_string(), json!([]));
            }
        }
        ket_qua.push(Value::Object(nut_sach));
    }
    ket_qua
}

// ───────────── Thực thi phễu tìm kiếm ─────────────

fn kiem_tra_pham_vi_tang(
    danh_tinh: &DanhTinh,
    kha_nang: &str,
    nguon: Option<&str>,
    snap: &kho::ThongTinSnapshot,
) -> Result<(), LoiApi> {
    if danh_tinh.loai == LoaiNguoiGoi::QuanTri {
        return Ok(());
    }
    let can = if TOAN_TU_THUAN.contains(&kha_nang) {
        "tim_kiem"
    } else {
        kha_nang
    };
    if danh_tinh
        .pham_vi
        .iter()
        .any(|pv| khop_pham_vi(pv, can, nguon, Some(snap)))
    {
        return Ok(());
    }
    Err(LoiApi::thieu_pham_vi(format!(
        "Khoá không có quyền thực hiện thao tác này (cần phạm vi «{can}»)."
    )))
}

fn dem_so_muc(du_lieu: &Map<String, Value>) -> usize {
    if let Some(arr) = du_lieu.get("muc").and_then(Value::as_array) {
        arr.len()
    } else if let Some(ds) = du_lieu.get("danh_sach").and_then(Value::as_array) {
        ds.iter()
            .filter_map(Value::as_array)
            .map(Vec::len)
            .sum()
    } else {
        0_usize
    }
}

fn thuc_hien_mot_tang(
    kha_nang: &str,
    nguon: Option<&str>,
    tham_so: &Map<String, Value>,
    du_lieu_vao: &Map<String, Value>,
    snap: &kho::ThongTinSnapshot,
) -> Result<Map<String, Value>, LoiApi> {
    match kha_nang {
        "gop" => {
            let k_val = tham_so.get("k").cloned().unwrap_or_else(|| json!(60));
            let k = so_nguyen_chat(&k_val, "k", 1_i64, 100_000_i64)?;
            Ok(toan_tu_gop(du_lieu_vao, k))
        }
        "loc" => {
            let dk = match tham_so.get("dieu_kien") {
                Some(Value::Object(m)) => m,
                _ => tham_so,
            };
            Ok(toan_tu_loc(du_lieu_vao, dk))
        }
        "cat" => {
            let n_val = tham_so
                .get("n")
                .or_else(|| tham_so.get("so_luong"))
                .or_else(|| tham_so.get("top_n"))
                .or_else(|| du_lieu_vao.get("so_luong"))
                .cloned()
                .unwrap_or_else(|| json!(10));
            let n = so_nguyen_chat(&n_val, "so_luong", 0_i64, 100_000_i64)?;
            Ok(toan_tu_cat(du_lieu_vao, n))
        }
        "gop_ngu_canh" => {
            let tran_val = tham_so
                .get("tran_ky_tu")
                .or_else(|| tham_so.get("tran"))
                .or_else(|| tham_so.get("max_chars"))
                .or_else(|| {
                    du_lieu_vao
                        .get("ngu_canh")
                        .and_then(Value::as_object)
                        .and_then(|o| o.get("tran_ky_tu"))
                })
                .cloned()
                .unwrap_or_else(|| json!(2000));
            let tran = so_nguyen_chat(&tran_val, "tran_ky_tu", 0_i64, 10_000_000_i64)?;
            Ok(toan_tu_gop_ngu_canh(du_lieu_vao, tran))
        }
        "cay" => {
            let cay_cfg = if tham_so.contains_key("truong") || tham_so.contains_key("goc") {
                tham_so
            } else {
                du_lieu_vao
                    .get("cay")
                    .and_then(Value::as_object)
                    .unwrap_or(tham_so)
            };
            toan_tu_cay(du_lieu_vao, cay_cfg)
        }
        "muc_luc" => {
            let ml_cfg = if tham_so.contains_key("muc_id") || tham_so.contains_key("tai_lieu") {
                tham_so
            } else {
                du_lieu_vao
                    .get("muc_luc")
                    .and_then(Value::as_object)
                    .unwrap_or(tham_so)
            };
            Ok(toan_tu_muc_luc(du_lieu_vao, ml_cfg))
        }
        "chi_muc" => {
            let cm_cfg = if tham_so.contains_key("truong")
                || tham_so.contains_key("kieu")
                || tham_so.contains_key("chon")
            {
                tham_so
            } else {
                du_lieu_vao
                    .get("chi_muc")
                    .and_then(Value::as_object)
                    .unwrap_or(tham_so)
            };
            Ok(toan_tu_chi_muc(du_lieu_vao, cm_cfg))
        }
        "tim_kiem" => {
            if let Some(nid) = nguon {
                if let Some(km) = snap.catalog.get(nid)
                    && !km.cung_cap.iter().any(|c| c == "tim_kiem")
                {
                    return Err(LoiApi::new(
                        400_u16,
                        format!("Khả năng «tim_kiem» không được module «{nid}» cung cấp"),
                        Some("invalid_request_error"),
                        Some("unknown_capability"),
                    ));
                }
                return Err(LoiApi::new(
                    404_u16,
                    format!("Module «{nid}» không sẵn sàng hoặc không hỗ trợ tim_kiem"),
                    Some("invalid_request_error"),
                    Some("module_not_ready"),
                ));
            }
            // Máy chủ Rust thuần chưa gắn bộ cung cấp tìm kiếm cục bộ:
            // trả danh sách rỗng và liệt kê mọi nguồn yêu cầu trong `nguon_bo_qua`.
            let mut nguon_bo_qua: Vec<String> = Vec::new();
            if let Some(loc_nguon) = du_lieu_vao.get("nguon") {
                if let Some(s) = loc_nguon.as_str().filter(|x| !x.is_empty()) {
                    nguon_bo_qua.push(s.to_string());
                } else if let Some(arr) = loc_nguon.as_array() {
                    for s in arr.iter().filter_map(Value::as_str).filter(|x| !x.is_empty()) {
                        if !nguon_bo_qua.iter().any(|da| da == s) {
                            nguon_bo_qua.push(s.to_string());
                        }
                    }
                }
            }
            if let Some(bt_nguon) = du_lieu_vao
                .get("bat_tat")
                .and_then(Value::as_object)
                .and_then(|o| o.get("nguon"))
                .and_then(Value::as_object)
            {
                for nid in bt_nguon.keys() {
                    if !nguon_bo_qua.iter().any(|da| da == nid) {
                        nguon_bo_qua.push(nid.clone());
                    }
                }
            }
            let mut out = du_lieu_vao.clone();
            out.insert("danh_sach".to_string(), json!([]));
            out.insert("muc".to_string(), json!([]));
            out.insert("tong".to_string(), json!(0));
            out.insert("nguon_bo_qua".to_string(), json!(nguon_bo_qua));
            out.insert("so_do_bo_qua".to_string(), json!({}));
            Ok(out)
        }
        "xep_hang" | "nhung" => {
            if let Some(nid) = nguon {
                if let Some(km) = snap.catalog.get(nid)
                    && !km.cung_cap.iter().any(|c| c == kha_nang)
                {
                    return Err(LoiApi::new(
                        400_u16,
                        format!("Khả năng «{kha_nang}» không được module «{nid}» cung cấp"),
                        Some("invalid_request_error"),
                        Some("unknown_capability"),
                    ));
                }
                return Err(LoiApi::new(
                    404_u16,
                    format!("Module «{nid}» không sẵn sàng hoặc không hỗ trợ {kha_nang}"),
                    Some("invalid_request_error"),
                    Some("module_not_ready"),
                ));
            }
            Err(LoiApi::new(
                400_u16,
                format!("Không có module nào hỗ trợ khả năng «{kha_nang}»"),
                Some("invalid_request_error"),
                Some("unknown_capability"),
            ))
        }
        _ => Err(LoiApi::new(
            400_u16,
            format!("Khả năng «{kha_nang}» không hợp lệ hoặc không có module nào hỗ trợ"),
            Some("invalid_request_error"),
            Some("unknown_capability"),
        )),
    }
}

// ───────────── Handlers HTTP ─────────────

async fn lay_nguon_tim_kiem(State(state): State<AppState>, req: Request) -> Response {
    if let Err(e) = can_quan_tri(&state, &req) {
        return loi_no_store(e);
    }
    let snap = kho::nap_snapshot_va_model(&state.cau_hinh.data_dir);
    let mut ds = Vec::new();
    for (mid, km) in &snap.catalog {
        if !km.cung_cap.iter().any(|c| c == "tim_kiem") {
            continue;
        }
        let da_cau_hinh = snap.dang_chay.contains(mid);
        let dung_chuan = true;
        let trang_thai = if da_cau_hinh {
            "san_sang"
        } else {
            "chua_cau_hinh"
        };
        let cau_hinh = kho::doc_cau_hinh_cong_khai_module(&state.cau_hinh.data_dir, mid)
            .filter(Value::is_object)
            .unwrap_or_else(|| json!({}));
        ds.push(json!({
            "id": mid,
            "ten": km.ten,
            "tien_to": km.tien_to,
            "da_cau_hinh": da_cau_hinh,
            "dung_chuan": dung_chuan,
            "trang_thai": trang_thai,
            "cau_hinh": cau_hinh,
            "so_do_tim_kiem": km.so_do_tim_kiem,
        }));
    }
    json_no_store(json!({"nguon": ds}))
}

async fn goi_tim_kiem(State(state): State<AppState>, req: Request) -> Response {
    let (danh_tinh, _phien, _slot) = match xac_thuc_v1(&state, &req) {
        Ok(v) => v,
        Err(e) => return loi_no_store(e),
    };
    let than = match doc_than_json_mac_dinh(&state, req).await {
        Ok(t) => t,
        Err(e) => return loi_no_store(e),
    };

    let snap = kho::nap_snapshot_va_model(&state.cau_hinh.data_dir);
    match than.get("nguon") {
        Some(Value::String(s)) if !s.trim().is_empty() => {
            if let Err(e) =
                kiem_tra_pham_vi(&danh_tinh, &["tim_kiem"], Some(s.trim()), Some(&snap))
            {
                return loi_no_store(e);
            }
        }
        Some(Value::Array(arr)) => {
            let mut co_phan_tu = false;
            for item in arr {
                if let Some(s) = item.as_str().map(str::trim).filter(|x| !x.is_empty()) {
                    co_phan_tu = true;
                    if let Err(e) =
                        kiem_tra_pham_vi(&danh_tinh, &["tim_kiem"], Some(s), Some(&snap))
                    {
                        return loi_no_store(e);
                    }
                }
            }
            if !co_phan_tu
                && let Err(e) = kiem_tra_pham_vi(&danh_tinh, &["tim_kiem"], None, Some(&snap))
            {
                return loi_no_store(e);
            }
        }
        _ => {
            if let Err(e) = kiem_tra_pham_vi(&danh_tinh, &["tim_kiem"], None, Some(&snap)) {
                return loi_no_store(e);
            }
        }
    }

    let chuoi_log: String = than
        .get("chuoi")
        .and_then(Value::as_str)
        .unwrap_or("")
        .chars()
        .take(200_usize)
        .collect();

    // Kiểm tra chặt `so_luong` nếu có trong thân.
    if let Some(sl_val) = than.get("so_luong").filter(|v| !v.is_null())
        && let Err(e) = so_nguyen_chat(sl_val, "so_luong", 0_i64, 100_000_i64)
    {
        return loi_no_store(e);
    }

    let pheu: Vec<Value> = match than.get("pheu") {
        None | Some(Value::Null) => {
            let loc_ts = than
                .get("loc")
                .filter(|v| v.is_object())
                .cloned()
                .unwrap_or_else(|| json!({}));
            let cay_ts = than
                .get("cay")
                .filter(|v| v.is_object())
                .cloned()
                .unwrap_or_else(|| json!({}));
            let sl_ts = than
                .get("so_luong")
                .filter(|v| !v.is_null())
                .cloned()
                .unwrap_or_else(|| json!(10));
            let mut p = vec![
                json!({"ten": "truy_hoi", "kha_nang": "tim_kiem"}),
                json!({"ten": "gop", "kha_nang": "gop"}),
                json!({"ten": "loc", "kha_nang": "loc", "tham_so": loc_ts}),
                json!({"ten": "cay", "kha_nang": "cay", "tham_so": cay_ts}),
            ];
            if let Some(ml) = than.get("muc_luc").filter(|v| v.is_object()) {
                p.push(json!({"ten": "muc_luc", "kha_nang": "muc_luc", "tham_so": ml}));
            }
            if let Some(cm) = than.get("chi_muc").filter(|v| v.is_object()) {
                p.push(json!({"ten": "chi_muc", "kha_nang": "chi_muc", "tham_so": cm}));
            }
            p.push(json!({"ten": "cat", "kha_nang": "cat", "tham_so": {"so_luong": sl_ts}}));
            p
        }
        Some(Value::Array(arr)) => arr.clone(),
        Some(_) => {
            return loi_no_store(LoiApi::new(
                400_u16,
                "«pheu» phải là danh sách các tầng quy trình",
                Some("invalid_request_error"),
                Some("invalid_pipeline"),
            ));
        }
    };

    if pheu.len() > TRAN_SO_TANG {
        return loi_no_store(LoiApi::new(
            400_u16,
            format!(
                "Vượt quá trần số tầng quy trình (tối đa {TRAN_SO_TANG}, nhận {})",
                pheu.len()
            ),
            Some("invalid_request_error"),
            Some("too_many_steps"),
        ));
    }

    // Phễu tường minh toàn toán tử thuần là chế độ xử lý dữ liệu gửi
    // kèm (lọc/cắt/đếm chỉ mục) theo hợp đồng cũ, kể cả khi thân có
    // «chuoi»: giữ «muc» đầu vào cho các toán tử ấy, chỉ tầng
    // «tim_kiem» mới sinh kết quả nguồn. Phễu có tầng truy hồi, phễu
    // rỗng hay tầng sai dạng thì «muc» khách tự gửi không được thành
    // kết quả tìm kiếm, nên xoá trước khi chạy.
    let pheu_thuan = !pheu.is_empty()
        && pheu.iter().all(|tang| {
            tang.as_object()
                .and_then(|o| o.get("kha_nang"))
                .and_then(Value::as_str)
                .map(str::trim)
                .is_some_and(|kn| TOAN_TU_THUAN.contains(&kn))
        });
    let mut du_lieu_hien_tai = than.clone();
    if !pheu_thuan {
        du_lieu_hien_tai.remove("muc");
        du_lieu_hien_tai.remove("danh_sach");
        du_lieu_hien_tai.remove("muc_truoc_cat");
        du_lieu_hien_tai.remove("tong");
    }
    let mut bao_cao: Vec<Value> = Vec::with_capacity(pheu.len());
    let mut chi_muc_da_tinh = false;

    for (i, tang_val) in pheu.iter().enumerate() {
        let Some(t_obj) = tang_val.as_object() else {
            return loi_no_store(LoiApi::new(
                400_u16,
                format!("Tầng thứ {} phải là đối tượng JSON", i + 1_usize),
                Some("invalid_request_error"),
                Some("invalid_step"),
            ));
        };
        let kha_nang = t_obj
            .get("kha_nang")
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or("");
        if kha_nang.is_empty() {
            return loi_no_store(LoiApi::new(
                400_u16,
                format!("Tầng thứ {} thiếu «kha_nang»", i + 1_usize),
                Some("invalid_request_error"),
                Some("missing_capability"),
            ));
        }
        let ten = t_obj
            .get("ten")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| format!("tang_{}_{kha_nang}", i + 1_usize));
        let nguon = t_obj
            .get("nguon")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let tham_so = t_obj
            .get("tham_so")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();

        let vao = dem_so_muc(&du_lieu_hien_tai);
        let t0 = Instant::now();

        if let Err(e) = kiem_tra_pham_vi_tang(&danh_tinh, kha_nang, nguon, &snap) {
            let ms = ((t0.elapsed().as_secs_f64() * 1000.0) * 100.0).round() / 100.0;
            bao_cao.push(json!({"ten": ten, "vao": vao, "ra": 0, "ms": ms, "loi": e.thong_diep}));
            let mut them = BTreeMap::new();
            them.insert("chuoi".to_string(), Value::String(chuoi_log));
            them.insert("tang_loi".to_string(), Value::String(ten.clone()));
            them.insert("loi".to_string(), Value::String(e.thong_diep.clone()));
            state.xac_thuc_web.ghi_nhat_ky(
                &state,
                "tri_thuc",
                "loi",
                &format!("Lỗi quy trình tại tầng {ten}"),
                them,
            );
            return loi_quy_trinh_response(
                e.ma,
                &format!("Lỗi tại tầng «{ten}»: {}", e.thong_diep),
                e.code.as_deref().unwrap_or("insufficient_scope"),
                &ten,
                &bao_cao,
            );
        }

        let du_lieu_moi = match thuc_hien_mot_tang(
            kha_nang,
            nguon,
            &tham_so,
            &du_lieu_hien_tai,
            &snap,
        ) {
            Ok(d) => d,
            Err(e) => {
                let ms = ((t0.elapsed().as_secs_f64() * 1000.0) * 100.0).round() / 100.0;
                bao_cao.push(json!({"ten": ten, "vao": vao, "ra": 0, "ms": ms, "loi": e.thong_diep}));
                let mut them = BTreeMap::new();
                them.insert("chuoi".to_string(), Value::String(chuoi_log));
                them.insert("tang_loi".to_string(), Value::String(ten.clone()));
                them.insert("loi".to_string(), Value::String(e.thong_diep.clone()));
                state.xac_thuc_web.ghi_nhat_ky(
                    &state,
                    "tri_thuc",
                    "loi",
                    &format!("Lỗi quy trình tại tầng {ten}"),
                    them,
                );
                return loi_quy_trinh_response(
                    e.ma,
                    &format!("Lỗi tại tầng «{ten}»: {}", e.thong_diep),
                    e.code.as_deref().unwrap_or("step_failed"),
                    &ten,
                    &bao_cao,
                );
            }
        };

        let ms = ((t0.elapsed().as_secs_f64() * 1000.0) * 100.0).round() / 100.0;
        let ra = dem_so_muc(&du_lieu_moi);
        let mut muc_bc = json!({"ten": ten, "vao": vao, "ra": ra, "ms": ms});
        if let Some(bo_qua) = du_lieu_moi
            .get("nguon_bo_qua")
            .and_then(Value::as_array)
            .filter(|a| !a.is_empty())
            && let Some(obj) = muc_bc.as_object_mut()
        {
            obj.insert("bo_qua".to_string(), Value::Array(bo_qua.clone()));
            obj.insert("nguon_bo_qua".to_string(), Value::Array(bo_qua.clone()));
        }
        bao_cao.push(muc_bc);
        if kha_nang == "chi_muc" {
            chi_muc_da_tinh = true;
        }
        du_lieu_hien_tai = du_lieu_moi;
    }

    let muc_hop_le: Vec<Value> = du_lieu_hien_tai
        .get("muc")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(Value::as_object)
                .map(|o| {
                    let mut m = o.clone();
                    m.insert("nguon_ngoai".to_string(), Value::Bool(true));
                    if !m.contains_key("nguon") {
                        m.insert("nguon".to_string(), Value::String("khong_ro".to_string()));
                    }
                    Value::Object(m)
                })
                .collect()
        })
        .unwrap_or_default();

    let muc_truoc_cat: Vec<Value> = du_lieu_hien_tai
        .get("muc_truoc_cat")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(Value::as_object)
                .map(|o| {
                    let mut m = o.clone();
                    m.insert("nguon_ngoai".to_string(), Value::Bool(true));
                    Value::Object(m)
                })
                .collect()
        })
        .unwrap_or_else(|| muc_hop_le.clone());

    let tong = du_lieu_hien_tai
        .get("tong")
        .cloned()
        .unwrap_or_else(|| json!(muc_hop_le.len()));

    let ms_tung_tang: Vec<Value> = bao_cao
        .iter()
        .filter_map(Value::as_object)
        .map(|b| json!({"ten": b.get("ten"), "ms": b.get("ms")}))
        .collect();
    let mut them = BTreeMap::new();
    them.insert("chuoi".to_string(), Value::String(chuoi_log.clone()));
    them.insert("so_muc".to_string(), json!(muc_hop_le.len()));
    them.insert("da_tim".to_string(), Value::Bool(false));
    them.insert("ms_tung_tang".to_string(), Value::Array(ms_tung_tang));
    let (muc_do, tom_tat) = if !pheu_thuan {
        them.insert("trang_thai".to_string(), json!("chua_co_nguon"));
        ("canh_bao", format!("Chưa có nguồn tìm kiếm nào, chưa tìm: {chuoi_log}"))
    } else if chuoi_log.is_empty() {
        ("thong_tin", "Tìm kiếm tri thức".to_string())
    } else {
        ("thong_tin", format!("Tìm kiếm: {chuoi_log}"))
    };
    state
        .xac_thuc_web
        .ghi_nhat_ky(&state, "tri_thuc", muc_do, &tom_tat, them);

    let mut phan_hoi = Map::new();
    phan_hoi.insert("muc".to_string(), Value::Array(muc_hop_le));
    phan_hoi.insert("tong".to_string(), tong);
    phan_hoi.insert("bao_cao".to_string(), Value::Array(bao_cao));

    if let Some(mat_ds) = than.get("mat").and_then(Value::as_array).filter(|a| !a.is_empty()) {
        phan_hoi.insert("mat".to_string(), Value::Object(dem_mat(&muc_truoc_cat, mat_ds)));
    } else if let Some(mat_kq) = du_lieu_hien_tai.get("mat") {
        phan_hoi.insert("mat".to_string(), mat_kq.clone());
    }

    if let Some(cay_cfg) = than
        .get("cay")
        .and_then(Value::as_object)
        .filter(|o| o.get("dem").and_then(Value::as_bool) == Some(true))
    {
        phan_hoi.insert(
            "cay_nut".to_string(),
            Value::Array(dem_cay_nut(&muc_truoc_cat, cay_cfg)),
        );
    } else if let Some(cn) = du_lieu_hien_tai.get("cay_nut") {
        phan_hoi.insert("cay_nut".to_string(), cn.clone());
    }

    // Chỉ dùng «chi_muc» trong dữ liệu khi tầng chi_muc đã thật sự tính;
    // nếu chưa, đó là cấu hình khách gửi, phải tự đếm.
    if let Some(cm_cfg) = than.get("chi_muc").and_then(Value::as_object) {
        if chi_muc_da_tinh && let Some(cm_kq) = du_lieu_hien_tai.get("chi_muc") {
            phan_hoi.insert("chi_muc".to_string(), cm_kq.clone());
        } else {
            phan_hoi.insert(
                "chi_muc".to_string(),
                Value::Object(dem_chi_muc(&muc_truoc_cat, cm_cfg)),
            );
        }
    } else if chi_muc_da_tinh && let Some(cm_kq) = du_lieu_hien_tai.get("chi_muc") {
        phan_hoi.insert("chi_muc".to_string(), cm_kq.clone());
    }

    if let Some(sd) = du_lieu_hien_tai.get("so_do_bo_qua") {
        phan_hoi.insert("so_do_bo_qua".to_string(), sd.clone());
    } else if than
        .get("bat_tat")
        .and_then(Value::as_object)
        .is_some_and(|o| o.contains_key("so_do"))
    {
        phan_hoi.insert("so_do_bo_qua".to_string(), json!({}));
    }

    // Chưa có bộ cung cấp tìm kiếm nào chạy: nói rõ để người gọi không tưởng đã tìm mà không thấy.
    phan_hoi.insert("da_tim".to_string(), Value::Bool(false));
    phan_hoi.insert(
        "canh_bao".to_string(),
        Value::String(
            if pheu_thuan {
                "Kết quả lấy từ dữ liệu gửi kèm, không tìm ở nguồn nào."
            } else {
                "Chưa có nguồn tìm kiếm nào chạy nên chưa tìm gì."
            }
            .to_string(),
        ),
    );

    json_no_store(Value::Object(phan_hoi))
}

async fn lay_muc_luc(State(state): State<AppState>, req: Request) -> Response {
    let (danh_tinh, _phien, _slot) = match xac_thuc_v1(&state, &req) {
        Ok(v) => v,
        Err(e) => return loi_no_store(e),
    };
    let than = match doc_than_json_mac_dinh(&state, req).await {
        Ok(t) => t,
        Err(e) => return loi_no_store(e),
    };

    let Some(nguon) = than
        .get("nguon")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
    else {
        return loi_no_store(LoiApi::new(
            400_u16,
            "«nguon» phải là chuỗi không rỗng",
            Some("invalid_request_error"),
            Some("invalid_request"),
        ));
    };

    let snap = kho::nap_snapshot_va_model(&state.cau_hinh.data_dir);
    if let Err(e) = kiem_tra_pham_vi(&danh_tinh, &["tim_kiem"], Some(nguon), Some(&snap)) {
        return loi_no_store(e);
    }

    let Some(_tai_lieu) = than
        .get("tai_lieu")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
    else {
        return loi_no_store(LoiApi::new(
            400_u16,
            "«tai_lieu» phải là chuỗi không rỗng",
            Some("invalid_request_error"),
            Some("invalid_request"),
        ));
    };

    if let Some(ds_val) = than.get("do_sau").filter(|v| !v.is_null())
        && let Err(e) = so_nguyen_chat(ds_val, "do_sau", 1_i64, 100_i64)
    {
        return loi_no_store(e);
    }

    let _tran_do_sau = env_usize_duong("WEB2API_MUC_LUC_TRAN_DO_SAU", MAC_DINH_DO_SAU_MUC_LUC);
    let _tran_so_nut = env_usize_duong("WEB2API_MUC_LUC_TRAN_SO_NUT", MAC_DINH_SO_NUT_MUC_LUC);

    loi_no_store(LoiApi::new(
        404_u16,
        format!("Module «{nguon}» không sẵn sàng hoặc không tồn tại"),
        Some("invalid_request_error"),
        Some("module_not_ready"),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kiem_toan_tu_rrf_va_loc() {
        let mut dau_vao = Map::new();
        dau_vao.insert(
            "danh_sach".to_string(),
            json!([
                [{"id": "a", "tieu_de": "Đất", "truong": {"nam": 2024}}, {"id": "b", "tieu_de": "An", "truong": {"nam": 2020}}],
                [{"id": "b", "tieu_de": "An", "truong": {"nam": 2020}}]
            ]),
        );
        let gop = toan_tu_gop(&dau_vao, 60_i64);
        let muc = gop.get("muc").and_then(Value::as_array).expect("muc");
        assert_eq!(muc[0].get("id").and_then(Value::as_str), Some("b"));

        let mut dk = Map::new();
        dk.insert("nam".to_string(), json!({"tu": 2022}));
        let loc = toan_tu_loc(&gop, &dk);
        assert_eq!(loc.get("muc").and_then(Value::as_array).map(Vec::len), Some(1_usize));
    }

    #[test]
    fn kiem_chi_muc_va_lam_sach_muc_luc() {
        assert_eq!(chuan_hoa_chu_cai_dau("Đà Nẵng"), "D");
        assert_eq!(chuan_hoa_chu_cai_dau("Ánh sáng"), "A");
        assert_eq!(chuan_hoa_chu_cai_dau("123"), "#");

        let raw = json!([
            {"id": "1", "tieu_de": "Gốc", "con": [
                {"id": "2", "tieu_de": "Con", "con": [
                    {"id": "3", "tieu_de": "Cháu"}
                ]}
            ]},
            {"id": "", "tieu_de": "Bỏ"}
        ]);
        let mut dem = 0_usize;
        let sach = lam_sach_cay_muc_luc(&raw, 1_usize, 2_usize, &mut dem, 10_usize);
        assert_eq!(sach.len(), 1_usize);
        assert_eq!(dem, 2_usize);
    }

    #[test]
    fn gop_khong_gop_chung_muc_id_null() {
        // g096 A5: hai mục khác nhau cùng id:null không được cộng chung một khóa.
        let mut dau_vao = Map::new();
        dau_vao.insert(
            "danh_sach".to_string(),
            json!([
                [{"id": null, "tieu_de": "Một"}],
                [{"id": null, "tieu_de": "Hai"}]
            ]),
        );
        let gop = toan_tu_gop(&dau_vao, 60_i64);
        let muc = gop.get("muc").and_then(Value::as_array).expect("muc");
        assert_eq!(muc.len(), 2_usize);
    }

    #[test]
    fn muc_luc_loc_tung_muc_chua_ap() {
        // g096 A6: một mục đã áp cờ không được cho cả danh sách qua.
        let mut dau_vao = Map::new();
        dau_vao.insert(
            "muc".to_string(),
            json!([
                {"tieu_de": "Thuộc A", "muc_id": "A", "muc_luc_da_ap": true},
                {"tieu_de": "Thuộc B", "muc_id": "B"}
            ]),
        );
        let mut cfg = Map::new();
        cfg.insert("muc_id".to_string(), json!("A"));
        let ra = toan_tu_muc_luc(&dau_vao, &cfg);
        let muc = ra.get("muc").and_then(Value::as_array).expect("muc");
        assert_eq!(muc.len(), 1_usize);
        assert_eq!(muc[0].get("tieu_de").and_then(Value::as_str), Some("Thuộc A"));
    }
}
