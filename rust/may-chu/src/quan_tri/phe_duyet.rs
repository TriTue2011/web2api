//! Tuyến `/api/phe-duyet/*`: hàng chờ phê duyệt hành động nguy hiểm (`<DATA>/phe_duyet.json`).

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::ErrorKind;
use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard};
use std::time::Duration;

use axum::Router;
use axum::extract::{Request, State};
use axum::http::Method;
use axum::response::Response;
use axum::routing::{any, get};
use futures_util::{StreamExt, stream};
use serde_json::{Map, Value, json};

use crate::AppState;
use crate::crypto::sha256_hex;
use crate::kho;
use crate::kho_web::sinh_id;
use crate::loi::LoiApi;
use crate::thoi_gian::{ghi_iso_utc_secs, parse_iso_utc_secs, unix_now_secs};
use crate::xac_thuc_web::{can_quan_tri, kiem_step_up, nguoi_goi_quan_tri};

use super::thiet_bi::{
    hanh_dong_nguy_hiem,
    TRAN_THAM_SO_BYTE, cac_hanh_dong_ho_tro, json_chuan_sap_xep, kiem_tra_non_finite_va_do_sau,
    kiem_tra_tham_so, lam_sach_tham_so, lay_luoc_do_tham_so, lay_mot_thuc_the,
    goi_module_thuc_hien,
};
use super::tien_ich::{
    doc_than_json_tuy_chon, ghi_nguyen_tu_quyen, json_no_store, loi_no_store, percent_decode_path,
};

/// Trạng thái khoá ghi nội bộ cho hàng chờ phê duyệt.
#[derive(Default)]
pub struct TrangThaiPheDuyet {
    khoa_ghi: Mutex<()>,
}

fn khoa<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

fn env_i64_duong(ten: &str, mac_dinh: i64) -> i64 {
    std::env::var(ten)
        .ok()
        .and_then(|s| s.trim().parse::<i64>().ok())
        .filter(|v| *v > 0_i64)
        .unwrap_or(mac_dinh)
}

fn env_usize_duong(ten: &str, mac_dinh: usize) -> usize {
    std::env::var(ten)
        .ok()
        .and_then(|s| s.trim().parse::<usize>().ok())
        .filter(|v| *v > 0_usize)
        .unwrap_or(mac_dinh)
}

fn thoi_han_phe_duyet_phut() -> i64 {
    env_i64_duong("WEB2API_PHE_DUYET_PHUT", 10_i64)
}

fn tran_phe_duyet_moi_khoa() -> usize {
    env_usize_duong("WEB2API_PHE_DUYET_TOI_DA_MOI_KHOA", 10_usize)
}

fn tran_so_muc_phe_duyet() -> usize {
    env_usize_duong("WEB2API_PHE_DUYET_TRAN_SO_MUC", 100_usize)
}

pub fn tao_router() -> Router<AppState> {
    Router::new()
        .route("/api/phe-duyet", get(danh_sach_phe_duyet))
        .route("/api/phe-duyet/{*duong}", any(dispatch_con))
}

async fn dispatch_con(State(state): State<AppState>, req: Request) -> Response {
    let raw_duong = req
        .uri()
        .path()
        .strip_prefix("/api/phe-duyet/")
        .unwrap_or("")
        .to_string();
    let method = req.method().clone();

    let Some((raw_id, sub)) = raw_duong.split_once('/') else {
        return loi_no_store(LoiApi::new(
            404_u16,
            "Không tìm thấy đường yêu cầu.",
            Some("invalid_request_error"),
            Some("not_found"),
        ));
    };
    let pd_id = percent_decode_path(raw_id);
    if pd_id.is_empty() || pd_id.contains('\0') {
        return loi_no_store(LoiApi::new(
            404_u16,
            "Không tìm thấy mục phê duyệt.",
            Some("invalid_request_error"),
            Some("not_found"),
        ));
    }

    match (sub, method) {
        ("duyet", Method::POST) => xu_ly_duyet(&state, &pd_id, req).await,
        ("tu-choi", Method::POST) => xu_ly_tu_choi(&state, &pd_id, req),
        ("duyet" | "tu-choi", _) => loi_no_store(LoiApi::new(
            405_u16,
            "Phương thức HTTP không được hỗ trợ.",
            Some("invalid_request_error"),
            Some("method_not_allowed"),
        )),
        _ => loi_no_store(LoiApi::new(
            404_u16,
            "Không tìm thấy đường yêu cầu.",
            Some("invalid_request_error"),
            Some("not_found"),
        )),
    }
}

fn duong_kho_phe_duyet(state: &AppState) -> Result<PathBuf, LoiApi> {
    kho::duong_an_toan_trong_goc(&state.cau_hinh.data_dir, "phe_duyet.json").map_err(|_| {
        LoiApi::new(
            503_u16,
            "Không đọc được hàng chờ phê duyệt (phe_duyet.json), không ghi đè.",
            Some("server_error"),
            Some("store_unreadable"),
        )
    })
}

fn luu_hang_cho(state: &AppState, ds: &[Map<String, Value>]) -> Result<(), LoiApi> {
    let p = duong_kho_phe_duyet(state)?;
    let arr: Vec<Value> = ds.iter().cloned().map(Value::Object).collect();
    let payload = json!({"hang_cho": arr});
    let raw = serde_json::to_vec_pretty(&payload).map_err(|_| {
        LoiApi::new(
            500_u16,
            "Không tuần tự hoá được hàng chờ phê duyệt.",
            Some("server_error"),
            Some("internal_error"),
        )
    })?;
    ghi_nguyen_tu_quyen(&p, &raw, 0o600_u32).map_err(|_| {
        LoiApi::new(
            500_u16,
            "Không ghi được hàng chờ phê duyệt (phe_duyet.json).",
            Some("server_error"),
            Some("store_write_failed"),
        )
    })
}

/// Đọc danh sách mục phê duyệt (cần gọi khi đang giữ `khoa_ghi`); tự dọn mục quá hạn.
fn doc_hang_cho_da_khoa(state: &AppState) -> Result<Vec<Map<String, Value>>, LoiApi> {
    let p = duong_kho_phe_duyet(state)?;
    let raw = match fs::read(&p) {
        Ok(b) => b,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
        Err(_) => {
            return Err(LoiApi::new(
                503_u16,
                "Không đọc được hàng chờ phê duyệt (phe_duyet.json), không ghi đè.",
                Some("server_error"),
                Some("store_unreadable"),
            ));
        }
    };
    let val: Value = serde_json::from_slice(&raw).map_err(|_| {
        LoiApi::new(
            503_u16,
            "Không đọc được hàng chờ phê duyệt (phe_duyet.json), không ghi đè.",
            Some("server_error"),
            Some("store_unreadable"),
        )
    })?;
    let Some(ds_val) = val
        .as_object()
        .and_then(|o| o.get("hang_cho"))
        .and_then(Value::as_array)
    else {
        return Err(LoiApi::new(
            503_u16,
            "Không đọc được hàng chờ phê duyệt (phe_duyet.json), không ghi đè.",
            Some("server_error"),
            Some("store_unreadable"),
        ));
    };

    let bay_gio = unix_now_secs();
    let mut con_han = Vec::new();
    let mut co_thay_doi = false;

    for item in ds_val {
        let Some(obj) = item.as_object() else {
            continue;
        };
        if let Some(het_han_str) = obj.get("het_han").and_then(Value::as_str) {
            match parse_iso_utc_secs(het_han_str) {
                Some(hh) if hh > bay_gio => con_han.push(obj.clone()),
                _ => {
                    co_thay_doi = true;
                }
            }
        } else {
            con_han.push(obj.clone());
        }
    }

    if co_thay_doi {
        let _ = luu_hang_cho(state, &con_han);
    }

    Ok(con_han)
}

/// Trả một mục vừa lấy ra về hàng chờ, giữ nguyên mã và hạn của nó.
fn tra_lai_hang_cho(state: &AppState, muc: Map<String, Value>) -> Result<(), LoiApi> {
    let _guard = khoa(&state.quan_tri.phe_duyet.khoa_ghi);
    let mut ds = doc_hang_cho_da_khoa(state)?;
    if !ds.iter().any(|m| m.get("id") == muc.get("id")) {
        ds.push(muc);
    }
    luu_hang_cho(state, &ds)
}

fn bam_trang_thai_phe_duyet(
    thuc_the: &str,
    tinh_nang: Option<&Value>,
    hanh_dong: &str,
    tham_so: &Map<String, Value>,
) -> String {
    let tn = match tinh_nang {
        Some(Value::Null) | None => json!([]),
        Some(other) => other.clone(),
    };
    let obj = json!({
        "thuc_the": thuc_the,
        "tinh_nang": tn,
        "hanh_dong": hanh_dong,
        "tham_so": Value::Object(tham_so.clone()),
    });
    let chuan = json_chuan_sap_xep(&obj);
    sha256_hex(chuan.as_bytes())
}

/// Thêm yêu cầu vào hàng chờ phê duyệt (chống trùng, kiểm trần theo khoá và toàn cục).
pub(crate) fn them_hang_cho(
    state: &AppState,
    ai_de_xuat: &str,
    thuc_the: &str,
    hanh_dong: &str,
    tham_so: &Map<String, Value>,
    ly_do: &str,
    tinh_nang: Option<&Value>,
) -> Result<Map<String, Value>, LoiApi> {
    let ai_de_xuat = ai_de_xuat.trim();
    if ai_de_xuat.chars().count() > 128_usize {
        return Err(LoiApi::new(
            400_u16,
            "Độ dài «ai_de_xuat» vượt quá giới hạn 128 ký tự",
            Some("invalid_request_error"),
            Some("invalid_request"),
        ));
    }
    let thuc_the = thuc_the.trim();
    if thuc_the.chars().count() > 256_usize {
        return Err(LoiApi::new(
            400_u16,
            "Độ dài «thuc_the» vượt quá giới hạn 256 ký tự",
            Some("invalid_request_error"),
            Some("invalid_request"),
        ));
    }
    let hanh_dong = hanh_dong.trim();
    if hanh_dong.chars().count() > 128_usize {
        return Err(LoiApi::new(
            400_u16,
            "Độ dài «hanh_dong» vượt quá giới hạn 128 ký tự",
            Some("invalid_request_error"),
            Some("invalid_request"),
        ));
    }
    if ly_do.chars().count() > 500_usize {
        return Err(LoiApi::new(
            400_u16,
            "Độ dài «ly_do» vượt quá giới hạn cho phép (tối đa 500 ký tự)",
            Some("invalid_request_error"),
            Some("invalid_request"),
        ));
    }

    let val_ts = Value::Object(tham_so.clone());
    kiem_tra_non_finite_va_do_sau(&val_ts, "", 0_usize, 10_usize)?;
    let raw_ts = serde_json::to_vec(&val_ts).map_err(|_| {
        LoiApi::new(
            400_u16,
            "«tham_so» không serialize được thành JSON",
            Some("invalid_request_error"),
            Some("invalid_request"),
        )
    })?;
    if raw_ts.len() > TRAN_THAM_SO_BYTE {
        return Err(LoiApi::new(
            400_u16,
            "Kích thước tham số vượt quá giới hạn 8 KB",
            Some("invalid_request_error"),
            Some("invalid_request"),
        ));
    }

    let bam_moi = bam_trang_thai_phe_duyet(thuc_the, tinh_nang, hanh_dong, tham_so);

    let muc_da_luu = {
        let _guard = khoa(&state.quan_tri.phe_duyet.khoa_ghi);
        let ds_cu = doc_hang_cho_da_khoa(state)?;
        let mut ds_moi = Vec::with_capacity(ds_cu.len() + 1_usize);

        for muc_cu in ds_cu {
            let trung_cap = muc_cu.get("ai_de_xuat").and_then(Value::as_str) == Some(ai_de_xuat)
                && muc_cu.get("thuc_the").and_then(Value::as_str) == Some(thuc_the)
                && muc_cu.get("hanh_dong").and_then(Value::as_str) == Some(hanh_dong);
            if trung_cap {
                let ts_giong = muc_cu.get("tham_so") == Some(&val_ts);
                let ld_giong = muc_cu.get("ly_do").and_then(Value::as_str) == Some(ly_do);
                let bam_giong = muc_cu.get("bam").and_then(Value::as_str) == Some(bam_moi.as_str());
                if ts_giong && ld_giong && bam_giong {
                    return Ok(muc_cu);
                }
                // Khác nội dung cùng (khoá, thực thể, hành động): huỷ mục cũ và cấp ID mới.
                continue;
            }
            ds_moi.push(muc_cu);
        }

        let tran_khoa = tran_phe_duyet_moi_khoa();
        let so_muc_khoa = ds_moi
            .iter()
            .filter(|m| m.get("ai_de_xuat").and_then(Value::as_str) == Some(ai_de_xuat))
            .count();
        if so_muc_khoa >= tran_khoa {
            return Err(LoiApi::new(
                429_u16,
                format!(
                    "Khoá «{ai_de_xuat}» đã đạt trần số mục phê duyệt chờ xử lý ({tran_khoa})."
                ),
                Some("rate_limit_error"),
                Some("queue_full_per_key"),
            ));
        }

        let tran_muc = tran_so_muc_phe_duyet();
        if ds_moi.len() >= tran_muc {
            return Err(LoiApi::new(
                429_u16,
                format!("Hàng chờ phê duyệt đã đạt trần số mục ({tran_muc})."),
                Some("rate_limit_error"),
                Some("queue_full"),
            ));
        }

        let now = unix_now_secs();
        let het_han = now.saturating_add(thoi_han_phe_duyet_phut().saturating_mul(60_i64));
        let pd_id = sinh_id("pd_");

        let mut muc = Map::new();
        muc.insert("id".to_string(), Value::String(pd_id));
        muc.insert("ai_de_xuat".to_string(), Value::String(ai_de_xuat.to_string()));
        muc.insert("thuc_the".to_string(), Value::String(thuc_the.to_string()));
        muc.insert("hanh_dong".to_string(), Value::String(hanh_dong.to_string()));
        muc.insert("tham_so".to_string(), val_ts);
        muc.insert("ly_do".to_string(), Value::String(ly_do.to_string()));
        muc.insert("luc".to_string(), Value::String(ghi_iso_utc_secs(now)));
        muc.insert("het_han".to_string(), Value::String(ghi_iso_utc_secs(het_han)));
        muc.insert("bam".to_string(), Value::String(bam_moi));

        ds_moi.push(muc.clone());
        luu_hang_cho(state, &ds_moi)?;
        muc
    };

    // Phát sự kiện SSE ngoài khoá với tham số đã làm sạch.
    let luoc_do = tinh_nang.and_then(|tn| lay_luoc_do_tham_so(tn, hanh_dong));
    let mut muc_phat = muc_da_luu.clone();
    muc_phat.insert(
        "tham_so".to_string(),
        Value::Object(lam_sach_tham_so(tham_so, luoc_do)),
    );
    state.quan_tri.thiet_bi.phat_su_kien(json!({
        "loai": "phe_duyet_moi",
        "muc": Value::Object(muc_phat),
    }), None);

    Ok(muc_da_luu)
}

async fn danh_sach_phe_duyet(State(state): State<AppState>, req: Request) -> Response {
    if let Err(e) = can_quan_tri(&state, &req) {
        return loi_no_store(e);
    }

    let raw_list = {
        let _guard = khoa(&state.quan_tri.phe_duyet.khoa_ghi);
        match doc_hang_cho_da_khoa(&state) {
            Ok(ds) => ds,
            Err(e) => return loi_no_store(e),
        }
    };

    if raw_list.is_empty() {
        return json_no_store(json!({"hang_cho": []}));
    }

    let cac_id: BTreeSet<String> = raw_list
        .iter()
        .filter_map(|m| m.get("thuc_the").and_then(Value::as_str).map(str::to_string))
        .collect();
    let mut ban_do_thuc_the: BTreeMap<String, Option<Map<String, Value>>> = BTreeMap::new();
    // Tối đa 8 tra cứu cùng lúc, chung hạn 3 giây; giữ các kết quả đã về.
    let mut cho = stream::iter(cac_id)
        .map(|eid| {
            let state = &state;
            async move {
                let ent = lay_mot_thuc_the(state, &eid).await;
                (eid, ent.ok().flatten())
            }
        })
        .buffer_unordered(8);
    let _ = tokio::time::timeout(Duration::from_secs(3_u64), async {
        while let Some((eid, ent)) = cho.next().await {
            ban_do_thuc_the.insert(eid, ent);
        }
    }).await;
    drop(cho);

    let mut res = Vec::with_capacity(raw_list.len());
    for mut item in raw_list {
        let eid = item
            .get("thuc_the")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let hanh_dong = item
            .get("hanh_dong")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let ts = item
            .get("tham_so")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        let ent_opt = ban_do_thuc_the.get(&eid).and_then(Option::as_ref);
        let luoc_do = ent_opt
            .and_then(|e| e.get("tinh_nang"))
            .and_then(|tn| lay_luoc_do_tham_so(tn, &hanh_dong));
        item.insert(
            "tham_so".to_string(),
            Value::Object(lam_sach_tham_so(&ts, luoc_do)),
        );
        res.push(Value::Object(item));
    }

    json_no_store(json!({"hang_cho": res}))
}

async fn xu_ly_duyet(state: &AppState, pd_id: &str, req: Request) -> Response {
    let (nguoi_duyet, phien) = match nguoi_goi_quan_tri(state, &req) {
        Ok(v) => v,
        Err(e) => return loi_no_store(e),
    };
    if let Err(e) = kiem_step_up(state, &phien) {
        return loi_no_store(e);
    }

    let than = match doc_than_json_tuy_chon(state, req).await {
        Ok(v) => v,
        Err(e) => return loi_no_store(e),
    };
    let bam_mong_doi: Option<String> = match than.as_ref().and_then(|m| m.get("bam")) {
        None | Some(Value::Null) => None,
        Some(Value::String(s)) => {
            if s.is_empty() {
                None
            } else {
                Some(s.clone())
            }
        }
        Some(_) => {
            return loi_no_store(LoiApi::new(
                400_u16,
                "Trường «bam» phải là chuỗi hoặc null.",
                Some("invalid_request_error"),
                Some("invalid_request"),
            ));
        }
    };

    // Giữ mục trong hàng chờ khi kiểm tra; chỉ chốt xoá ngay trước khi gửi lệnh.
    let tim_thay = {
        let _guard = khoa(&state.quan_tri.phe_duyet.khoa_ghi);
        let ds = match doc_hang_cho_da_khoa(state) {
            Ok(v) => v,
            Err(e) => return loi_no_store(e),
        };
        let Some(muc) = ds
            .iter()
            .find(|m| m.get("id").and_then(Value::as_str) == Some(pd_id))
            .cloned()
        else {
            return loi_no_store(LoiApi::new(
                404_u16,
                format!("Không tìm thấy mục phê duyệt «{pd_id}» hoặc mục đã quá hạn."),
                Some("invalid_request_error"),
                Some("not_found"),
            ));
        };
        if let Some(ref bam_md) = bam_mong_doi
            && muc.get("bam").and_then(Value::as_str) != Some(bam_md.as_str())
        {
            return loi_no_store(LoiApi::new(
                409_u16,
                "Băm nội dung phê duyệt không khớp với phiên bản quản trị đã xem.",
                Some("invalid_request_error"),
                Some("conflict"),
            ));
        }
        muc
    };

    // Chỉ lượt còn thấy đúng mục đã kiểm tra mới được gửi lệnh.
    let chot_duyet = || -> Result<(), LoiApi> {
        let _guard = khoa(&state.quan_tri.phe_duyet.khoa_ghi);
        let mut ds = doc_hang_cho_da_khoa(state)?;
        let Some(i) = ds.iter().position(|m| m.get("id").and_then(Value::as_str) == Some(pd_id)) else {
            return Err(LoiApi::new(
                404_u16,
                format!("Không tìm thấy mục phê duyệt «{pd_id}» hoặc mục đã quá hạn."),
                Some("invalid_request_error"),
                Some("not_found"),
            ));
        };
        if ds[i] != tim_thay {
            return Err(LoiApi::new(
                409_u16,
                "Băm nội dung phê duyệt không khớp với phiên bản quản trị đã xem.",
                Some("invalid_request_error"),
                Some("conflict"),
            ));
        }
        ds.remove(i);
        luu_hang_cho(state, &ds)
    };

    let thuc_the_id = tim_thay
        .get("thuc_the")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let hanh_dong = tim_thay
        .get("hanh_dong")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let tham_so = tim_thay
        .get("tham_so")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    let ai_de_xuat = tim_thay
        .get("ai_de_xuat")
        .and_then(Value::as_str)
        .unwrap_or("khach")
        .to_string();
    let bam_cu = tim_thay
        .get("bam")
        .and_then(Value::as_str)
        .map(str::to_string);

    let ghi_loi_duyet = |tom_tat: &str| {
        let mut them = BTreeMap::new();
        them.insert("nguoi_duyet".to_string(), Value::String(nguoi_duyet.clone()));
        them.insert("ai_de_xuat".to_string(), Value::String(ai_de_xuat.clone()));
        them.insert("thuc_the".to_string(), Value::String(thuc_the_id.clone()));
        them.insert("hanh_dong".to_string(), Value::String(hanh_dong.clone()));
        state
            .xac_thuc_web
            .ghi_nhat_ky(state, "thiet_bi", "loi", tom_tat, them);
    };

    // 1. Thực thể còn tồn tại
    let item = match lay_mot_thuc_the(state, &thuc_the_id).await {
        Ok(Some(v)) => v,
        Ok(None) => {
            ghi_loi_duyet(&format!(
                "Duyệt thất bại (409): Thực thể «{thuc_the_id}» không còn tồn tại."
            ));
            return loi_no_store(LoiApi::new(
                409_u16,
                format!("Thực thể «{thuc_the_id}» không còn tồn tại."),
                Some("invalid_request_error"),
                Some("conflict"),
            ));
        }
        Err(e) => return loi_no_store(e),
    };

    // 2. Hành động còn trong tinh_nang
    let tinh_nang = item
        .get("tinh_nang")
        .cloned()
        .unwrap_or_else(|| json!([]));
    let cac_hd = cac_hanh_dong_ho_tro(&tinh_nang);
    if !cac_hd.iter().any(|h| h == &hanh_dong) {
        ghi_loi_duyet(&format!(
            "Duyệt thất bại (409): Hành động «{hanh_dong}» không còn trong tính năng của «{thuc_the_id}»."
        ));
        return loi_no_store(LoiApi::new(
            409_u16,
            format!("Hành động «{hanh_dong}» không còn trong tính năng hỗ trợ của thực thể."),
            Some("invalid_request_error"),
            Some("conflict"),
        ));
    }

    // 3. Mức rủi ro vẫn nguy_hiem, xét đúng như lúc xếp hàng: thực thể đã hạ mức mà hành động tự khai nguy hiểm thì vẫn duyệt được
    if !hanh_dong_nguy_hiem(&item, &hanh_dong) {
        ghi_loi_duyet(&format!(
            "Duyệt thất bại (409): Mức rủi ro của «{hanh_dong}» trên «{thuc_the_id}» không còn là «nguy_hiem»."
        ));
        return loi_no_store(LoiApi::new(
            409_u16,
            format!("Mức rủi ro của hành động «{hanh_dong}» đã thay đổi (không còn «nguy_hiem»)."),
            Some("invalid_request_error"),
            Some("conflict"),
        ));
    }

    // 4. Băm tính năng + tham số khớp lúc tạo
    if let Some(ref b_cu) = bam_cu {
        let bam_moi = bam_trang_thai_phe_duyet(&thuc_the_id, Some(&tinh_nang), &hanh_dong, &tham_so);
        if bam_moi != *b_cu {
            ghi_loi_duyet(&format!(
                "Duyệt thất bại (409): Tính năng hoặc tham số của «{thuc_the_id}» đã thay đổi so với lúc yêu cầu."
            ));
            return loi_no_store(LoiApi::new(
                409_u16,
                "Tính năng hoặc tham số của thực thể đã thay đổi so với thời điểm yêu cầu phê duyệt.",
                Some("invalid_request_error"),
                Some("conflict"),
            ));
        }
    }

    // 5. Kiểm tra lại tham số theo lược đồ hiện tại
    if let Err(e) = kiem_tra_tham_so(&tinh_nang, &hanh_dong, &tham_so) {
        ghi_loi_duyet(&format!(
            "Duyệt thất bại (409): Tham số không còn phù hợp với lược đồ hiện tại của «{thuc_the_id}»: {}",
            e.thong_diep
        ));
        return loi_no_store(LoiApi::new(
            409_u16,
            format!(
                "Tham số không còn phù hợp với lược đồ tính năng hiện tại: {}",
                e.thong_diep
            ),
            Some("invalid_request_error"),
            Some("conflict"),
        ));
    }

    // Thực thi hành động qua module
    let kq = match ({
        if let Err(e) = chot_duyet() {
            return loi_no_store(e);
        }
        goi_module_thuc_hien
    })(state, &ai_de_xuat, &thuc_the_id, &hanh_dong, &tham_so).await {
        Ok(v) => v,
        Err(e) => {
            ghi_loi_duyet(&format!(
                "Duyệt nhưng lỗi: «{nguoi_duyet}» duyệt «{hanh_dong}» trên «{thuc_the_id}» nhưng module lỗi"
            ));
            return loi_no_store(e);
        }
    };

    let luoc_do = lay_luoc_do_tham_so(&tinh_nang, &hanh_dong);
    let ts_sach = Value::Object(lam_sach_tham_so(&tham_so, luoc_do));
    let mut them = BTreeMap::new();
    them.insert("nguoi_duyet".to_string(), Value::String(nguoi_duyet.clone()));
    them.insert("ai_de_xuat".to_string(), Value::String(ai_de_xuat.clone()));
    them.insert("thuc_the".to_string(), Value::String(thuc_the_id.clone()));
    them.insert("hanh_dong".to_string(), Value::String(hanh_dong.clone()));
    them.insert("tham_so".to_string(), ts_sach);

    state.xac_thuc_web.ghi_nhat_ky(
        state,
        "thiet_bi",
        "thong_tin",
        &format!(
            "Đã duyệt: «{nguoi_duyet}» duyệt hành động «{hanh_dong}» cho thực thể «{thuc_the_id}» (đề xuất bởi {ai_de_xuat})"
        ),
        them.clone(),
    );
    state.xac_thuc_web.ghi_nhat_ky(
        state,
        "quan_tri",
        "thong_tin",
        &format!(
            "Quản trị duyệt hành động «{hanh_dong}» cho thực thể «{thuc_the_id}» (đề xuất bởi {ai_de_xuat})"
        ),
        them,
    );

    state.quan_tri.thiet_bi.phat_su_kien(json!({
        "loai": "phe_duyet_xong",
        "id": pd_id,
        "thuc_the": thuc_the_id,
        "hanh_dong": hanh_dong,
    }), None);

    json_no_store(json!({
        "ok": true,
        "id": pd_id,
        "ket_qua": kq,
    }))
}

fn xu_ly_tu_choi(state: &AppState, pd_id: &str, req: Request) -> Response {
    let (nguoi_tu_choi, _phien) = match nguoi_goi_quan_tri(state, &req) {
        Ok(v) => v,
        Err(e) => return loi_no_store(e),
    };

    let tim_thay = {
        let _guard = khoa(&state.quan_tri.phe_duyet.khoa_ghi);
        let ds = match doc_hang_cho_da_khoa(state) {
            Ok(v) => v,
            Err(e) => return loi_no_store(e),
        };
        let Some(muc) = ds
            .iter()
            .find(|m| m.get("id").and_then(Value::as_str) == Some(pd_id))
            .cloned()
        else {
            return loi_no_store(LoiApi::new(
                404_u16,
                format!("Không tìm thấy mục phê duyệt «{pd_id}» hoặc mục đã quá hạn."),
                Some("invalid_request_error"),
                Some("not_found"),
            ));
        };
        let con_lai: Vec<Map<String, Value>> = ds
            .into_iter()
            .filter(|m| m.get("id").and_then(Value::as_str) != Some(pd_id))
            .collect();
        if let Err(e) = luu_hang_cho(state, &con_lai) {
            return loi_no_store(e);
        }
        muc
    };

    let thuc_the_id = tim_thay
        .get("thuc_the")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let hanh_dong = tim_thay
        .get("hanh_dong")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let ai_de_xuat = tim_thay
        .get("ai_de_xuat")
        .and_then(Value::as_str)
        .unwrap_or("khach")
        .to_string();

    let mut them = BTreeMap::new();
    them.insert(
        "nguoi_tu_choi".to_string(),
        Value::String(nguoi_tu_choi.clone()),
    );
    them.insert("ai_de_xuat".to_string(), Value::String(ai_de_xuat.clone()));
    them.insert("thuc_the".to_string(), Value::String(thuc_the_id.clone()));
    them.insert("hanh_dong".to_string(), Value::String(hanh_dong.clone()));
    state.xac_thuc_web.ghi_nhat_ky(
        state,
        "thiet_bi",
        "thong_tin",
        &format!(
            "Từ chối: «{nguoi_tu_choi}» từ chối hành động «{hanh_dong}» cho thực thể «{thuc_the_id}» (đề xuất bởi {ai_de_xuat})"
        ),
        them,
    );

    state.quan_tri.thiet_bi.phat_su_kien(json!({
        "loai": "phe_duyet_tu_choi",
        "id": pd_id,
        "thuc_the": thuc_the_id,
        "hanh_dong": hanh_dong,
    }), None);

    json_no_store(json!({
        "ok": true,
        "id": pd_id,
        "da_tu_choi": true,
    }))
}
