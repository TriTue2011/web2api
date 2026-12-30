//! Các tuyến quản trị khoá khách (`/api/khoa-khach/*`), phiên tài khoản (`/api/phien/*`),
//! và hộp thư mã xác minh (`/api/ma-xac-minh/hop-thu`).
//!
//! Mọi tuyến đều yêu cầu quyền quản trị (`chan_khach` + `phien_quan_tri`) và đặt
//! `Cache-Control: no-store`. Các thao tác sinh/xoay/thu hồi khoá khách bắt buộc
//! xác nhận lại (`kiem_step_up`) với phiên cookie web trước khi đọc thân yêu cầu.

use std::collections::BTreeMap;
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use axum::Router;
use axum::extract::{Path as AxumPath, Request, State};
use axum::http::{HeaderValue, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, post};
use serde_json::{Map, Value, json};
use zeroize::Zeroizing;

use crate::AppState;
use crate::kho::{
    BanGhiKhoaKhach, LoiGhiBiMat, doc_tep_bi_mat_rel_json, duong_an_toan_trong_goc,
    ghi_tep_bi_mat_rel_json,
};
use crate::kho_web::{PhienWeb, bam_sha256, doc_tep, ghi_nguyen_tu, sinh_id, sinh_token, xoa_tep};
use crate::loi::LoiApi;
use crate::thoi_gian::{ghi_iso_utc_secs, la_tuong_lai, parse_iso_utc_secs, unix_now_secs};
use crate::xac_thuc::{giao_pham_vi, khoa_het_han_hoac_tu_tat};
use crate::xac_thuc_web::{
    chan_khach, chuan_hoa_pham_vi, doc_than, doc_than_tuy_chon, ghi_nhat_ky, json_tra,
    kiem_nhan_khoa, kiem_step_up, loi, nguoi_thuc_hien_tu_phien, phien_quan_tri, van_tay,
};

const CU_GIAY_MAC_DINH: i64 = 604_800_i64;
const CU_GIAY_TOI_DA: i64 = 2_592_000_i64;
const TOI_DA_NHAN_KHOA: usize = 200_usize;

/// Dựng router con cho `/api/khoa-khach/*`, `/api/phien/*`, và `/api/ma-xac-minh/hop-thu`.
pub fn tao_router() -> Router<AppState> {
    Router::new()
        .route(
            "/api/khoa-khach",
            get(ds_khoa_khach)
                .post(tao_khoa_khach)
                .patch(sua_khoa_khach_khong_path),
        )
        .route(
            "/api/khoa-khach/{id}",
            axum::routing::patch(sua_khoa_khach).delete(xoa_khoa_khach),
        )
        .route("/api/khoa-khach/{id}/xoay", post(xoay_khoa_khach))
        .route("/api/phien", get(xem_phien))
        .route("/api/phien/{module}/{tai_khoan}", delete(xoa_phien))
        .route("/api/phien/{module}/{tai_khoan}/kiem", post(kiem_phien))
        .route("/api/ma-xac-minh/hop-thu", get(hop_thu_ma_xac_minh))
}

fn tra_khong_luu(ket_qua: Result<Response, LoiApi>) -> Response {
    let mut resp = match ket_qua {
        Ok(r) => r,
        Err(e) => e.into_response(),
    };
    resp.headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    resp
}

fn xac_thuc_qt(state: &AppState, req: &Request) -> Result<Option<PhienWeb>, LoiApi> {
    chan_khach(state, req)?;
    phien_quan_tri(state, req)
}

fn la_id_phien(s: &str) -> bool {
    let b = s.as_bytes();
    (1_usize..=64_usize).contains(&b.len())
        && (b[0].is_ascii_lowercase() || b[0].is_ascii_digit())
        && b[1..]
            .iter()
            .all(|&c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'_' || c == b'-')
}

fn loi_id_phien() -> LoiApi {
    LoiApi::new(400_u16, "id module hoặc tài khoản không hợp lệ", None, None)
}

fn loi_khong_tim_thay_phien() -> LoiApi {
    LoiApi::new(404_u16, "Không tìm thấy phiên", None, None)
}

fn loi_kho_phien() -> LoiApi {
    LoiApi::new(
        500_u16,
        "Không đọc được kho phiên tài khoản.",
        Some("server_error"),
        Some("session_store_error"),
    )
}

// ───────────── /api/khoa-khach — quản lý khoá khách ─────────────

fn doc_kho_khoa_khach_tho(state: &AppState) -> Result<(PathBuf, Value), LoiApi> {
    // Kiểm chặt cấu trúc bằng bộ đọc chuẩn trước (fail-closed -> 503).
    state
        .kho_xac_thuc
        .lay_khoa_khach(&state.cau_hinh)
        .map_err(|_| LoiApi::kho_khoa_khach_hong())?;
    let p = duong_an_toan_trong_goc(&state.cau_hinh.data_dir, "khoa_khach.json")
        .map_err(|_| LoiApi::kho_khoa_khach_hong())?;
    let val = match doc_tep(&p).map_err(|_| LoiApi::kho_khoa_khach_hong())? {
        Some(raw) => serde_json::from_slice::<Value>(&raw).map_err(|_| LoiApi::kho_khoa_khach_hong())?,
        None => json!({ "khoa": [] }),
    };
    if !val
        .as_object()
        .and_then(|o| o.get("khoa"))
        .is_some_and(Value::is_array)
    {
        return Err(LoiApi::kho_khoa_khach_hong());
    }
    Ok((p, val))
}

fn don_khoa_cu_het_han(ds: &mut [Value], now: i64) {
    for muc in ds {
        if let Some(obj) = muc.as_object_mut() {
            let co_bam_cu = obj
                .get("bam_cu")
                .and_then(Value::as_str)
                .is_some_and(|s| !s.is_empty());
            let con_han = obj
                .get("cu_het_han")
                .and_then(Value::as_str)
                .is_some_and(|s| la_tuong_lai(s, now));
            if co_bam_cu && !con_han {
                obj.remove("bam_cu");
                obj.remove("cu_het_han");
            }
        }
    }
}

fn ghi_kho_khoa_khach(state: &AppState, p: &Path, kho: &Value) -> Result<(), LoiApi> {
    let raw = serde_json::to_vec_pretty(kho).map_err(|_| LoiApi::kho_khoa_khach_hong())?;
    ghi_nguyen_tu(p, &raw).map_err(|_| LoiApi::kho_khoa_khach_hong())?;
    state.kho_xac_thuc.xoa_cache_khoa_khach_va_nguoi_dung();
    Ok(())
}

/// Ghi nhận lượt sử dụng khoá khách: cộng `so_luot_them` và cập nhật `dung_cuoi` nếu thế hệ kho
/// không đổi và khoá vẫn đang bật. Trả `true` nếu đã ghi thành công xuống đĩa.
pub(crate) fn ghi_nhan_su_dung_khoa_khach(
    state: &AppState,
    khoa_id: &str,
    so_luot_them: u64,
    dung_cuoi_secs: i64,
    the_he_truoc: u64,
) -> bool {
    if so_luot_them == 0_u64 {
        return false;
    }
    let _ghi = state.xac_thuc_web.khoa_ghi();
    if state.xac_thuc_web.the_he_khoa_khach() != the_he_truoc {
        return false;
    }
    let (p, mut kho) = match doc_kho_khoa_khach_tho(state) {
        Ok(cap) => cap,
        Err(e) => {
            tracing::warn!(loi = %e, "Không đọc được kho khoá khách để cập nhật dung_cuoi");
            return false;
        }
    };
    let Some(ds) = kho.get_mut("khoa").and_then(Value::as_array_mut) else {
        return false;
    };
    let Some(obj) = ds
        .iter_mut()
        .find(|k| k.get("id").and_then(Value::as_str) == Some(khoa_id))
        .and_then(Value::as_object_mut)
    else {
        return false;
    };
    if obj.get("bat").and_then(Value::as_bool) != Some(true) {
        return false;
    }
    let so_luot_moi = obj
        .get("so_luot")
        .and_then(Value::as_u64)
        .unwrap_or(0_u64)
        .saturating_add(so_luot_them);
    let dung_cuoi_moi = obj
        .get("dung_cuoi")
        .and_then(Value::as_str)
        .and_then(parse_iso_utc_secs)
        .map_or(dung_cuoi_secs, |cu| cu.max(dung_cuoi_secs));
    obj.insert("so_luot".to_owned(), json!(so_luot_moi));
    obj.insert(
        "dung_cuoi".to_owned(),
        Value::String(ghi_iso_utc_secs(dung_cuoi_moi)),
    );
    if let Err(e) = ghi_kho_khoa_khach(state, &p, &kho) {
        tracing::warn!(loi = %e, "Không ghi được dung_cuoi khoá khách");
        return false;
    }
    true
}

fn sach_khoa_tu_ban_ghi(state: &AppState, k: &BanGhiKhoaKhach, now: i64) -> Value {
    let co_khoa_cu = k.bam_cu.is_some()
        && k.cu_het_han
            .as_deref()
            .is_some_and(|s| la_tuong_lai(s, now));
    let vt = if k.bam.is_empty() {
        "?".to_owned()
    } else {
        van_tay(state, &k.bam)
    };
    json!({
        "id": k.id,
        "nhan": k.nhan,
        "bat": k.bat,
        "pham_vi": k.pham_vi,
        "chu_id": k.chu_id,
        "tao_luc": k.tao_luc,
        "dung_cuoi": k.dung_cuoi,
        "so_luot": k.so_luot,
        "van_tay": vt,
        "het_han": k.het_han,
        "cu_het_han": k.cu_het_han,
        "co_khoa_cu": co_khoa_cu,
    })
}

fn sach_khoa_tu_obj(state: &AppState, obj: &Map<String, Value>, now: i64) -> Value {
    let bam = obj.get("bam").and_then(Value::as_str).unwrap_or("");
    let co_khoa_cu = obj
        .get("bam_cu")
        .and_then(Value::as_str)
        .is_some_and(|s| !s.is_empty())
        && obj
            .get("cu_het_han")
            .and_then(Value::as_str)
            .is_some_and(|s| la_tuong_lai(s, now));
    let vt = if bam.is_empty() {
        "?".to_owned()
    } else {
        van_tay(state, bam)
    };
    json!({
        "id": obj.get("id").cloned().unwrap_or(Value::Null),
        "nhan": obj.get("nhan").cloned().unwrap_or(Value::Null),
        "bat": obj.get("bat").and_then(Value::as_bool).unwrap_or(true),
        "pham_vi": obj.get("pham_vi").cloned().unwrap_or_else(|| json!(["*"])),
        "chu_id": obj.get("chu_id").cloned().unwrap_or(Value::Null),
        "tao_luc": obj.get("tao_luc").cloned().unwrap_or(Value::Null),
        "dung_cuoi": obj.get("dung_cuoi").cloned().unwrap_or(Value::Null),
        "so_luot": obj.get("so_luot").and_then(Value::as_u64).unwrap_or(0_u64),
        "van_tay": vt,
        "het_han": obj.get("het_han").cloned().unwrap_or(Value::Null),
        "cu_het_han": obj.get("cu_het_han").cloned().unwrap_or(Value::Null),
        "co_khoa_cu": co_khoa_cu,
    })
}

async fn ds_khoa_khach(State(state): State<AppState>, req: Request) -> Response {
    let kq = (|| -> Result<Response, LoiApi> {
        let _phien = xac_thuc_qt(&state, &req)?;
        let ds = state
            .kho_xac_thuc
            .lay_khoa_khach(&state.cau_hinh)
            .map_err(|_| LoiApi::kho_khoa_khach_hong())?;
        let ds_nd = if ds.iter().any(|k| k.chu_id.as_deref().is_some_and(|s| !s.is_empty())) {
            Some(state.kho_xac_thuc.lay_nguoi_dung(&state.cau_hinh)
                .map_err(|_| LoiApi::new(
                    503_u16,
                    "Không đọc được kho người dùng.",
                    Some("server_error"),
                    Some("user_store_error"),
                ))?)
        } else {
            None
        };
        let now = unix_now_secs();
        let mut ra = Vec::with_capacity(ds.len());
        for k in &ds {
            let pham_vi_hieu_luc = if !k.bat
                || khoa_het_han_hoac_tu_tat(k, state.cau_hinh.khach_tu_tat_ngay, now)
            {
                Vec::new()
            } else if let Some(chu_id) = k.chu_id.as_deref().filter(|s| !s.is_empty()) {
                match ds_nd.as_ref().and_then(|ds| ds.iter().find(|u| u.id == chu_id)) {
                    Some(nd) if nd.bat => giao_pham_vi(&k.pham_vi, &nd.tran_pham_vi()),
                    _ => Vec::new(),
                }
            } else {
                k.pham_vi.clone()
            };
            let mut muc = sach_khoa_tu_ban_ghi(&state, k, now);
            if let Some(obj) = muc.as_object_mut() {
                obj.insert("pham_vi_hieu_luc".to_owned(), json!(pham_vi_hieu_luc));
            }
            ra.push(muc);
        }
        Ok(json_tra(json!({ "ok": true, "khoa": ra })))
    })();
    tra_khong_luu(kq)
}

async fn tao_khoa_khach(State(state): State<AppState>, req: Request) -> Response {
    let kq = async {
        let phien = xac_thuc_qt(&state, &req)?;
        kiem_step_up(&state, &phien)?;
        let than = doc_than(&state, req).await?;

        let nhan = kiem_nhan_khoa(than.get("nhan"))?;
        let pham_vi = match than.get("pham_vi") {
            None | Some(Value::Null) => vec!["chat".to_owned()],
            Some(v) => chuan_hoa_pham_vi(&state, v, "pham_vi", false)?,
        };
        let het_han = match than.get("het_han") {
            None | Some(Value::Null) => None,
            Some(Value::String(s)) => match parse_iso_utc_secs(s) {
                Some(t) if t > unix_now_secs() => Some(s.clone()),
                Some(_) => {
                    return Err(loi(
                        400_u16,
                        "Trường «het_han» phải ở tương lai.",
                        "invalid_value",
                    ));
                }
                None => {
                    return Err(loi(
                        400_u16,
                        "Trường «het_han» phải là chuỗi thời gian ISO hợp lệ.",
                        "invalid_value",
                    ));
                }
            },
            Some(_) => {
                return Err(loi(
                    400_u16,
                    "Trường «het_han» phải là chuỗi thời gian ISO hợp lệ.",
                    "invalid_value",
                ));
            }
        };

        let nguoi_thuc_hien = nguoi_thuc_hien_tu_phien(&phien);
        let ghi = state.xac_thuc_web.khoa_ghi();
        let (p, mut kho) = doc_kho_khoa_khach_tho(&state)?;
        let ds = kho
            .get_mut("khoa")
            .and_then(Value::as_array_mut)
            .ok_or_else(LoiApi::kho_khoa_khach_hong)?;

        let now = unix_now_secs();
        don_khoa_cu_het_han(ds, now);

        let khoa_tho = Zeroizing::new(format!("w2a_{}", sinh_token()));
        let bam = bam_sha256(khoa_tho.as_bytes());
        let mut id_khoa = sinh_id("kk_");
        while ds
            .iter()
            .any(|k| k.get("id").and_then(Value::as_str) == Some(id_khoa.as_str()))
        {
            id_khoa = sinh_id("kk_");
        }
        let tao_luc = ghi_iso_utc_secs(now);

        let mut muc = json!({
            "id": id_khoa,
            "nhan": nhan,
            "bat": true,
            "pham_vi": pham_vi,
            "chu_id": Value::Null,
            "tao_luc": tao_luc,
            "dung_cuoi": Value::Null,
            "so_luot": 0_u64,
            "bam": bam,
        });
        if let Some(ref hh) = het_han {
            muc["het_han"] = Value::String(hh.clone());
        }
        ds.push(muc);
        ghi_kho_khoa_khach(&state, &p, &kho)?;
        drop(ghi);

        let vt = van_tay(&state, &bam);
        let mut them = BTreeMap::new();
        them.insert("id_khoa".to_owned(), Value::String(id_khoa.clone()));
        them.insert("khoa_van_tay".to_owned(), Value::String(vt.clone()));
        them.insert("nhan".to_owned(), Value::String(nhan.clone()));
        them.insert("pham_vi".to_owned(), json!(pham_vi));
        them.insert("chu_id".to_owned(), Value::Null);
        them.insert("nguoi_thuc_hien".to_owned(), Value::String(nguoi_thuc_hien));
        if let Some(ref hh) = het_han {
            them.insert("het_han".to_owned(), Value::String(hh.clone()));
        }
        ghi_nhat_ky(
            &state,
            "quan_tri",
            "thong_tin",
            &format!("Tạo khoá khách «{nhan}» (id: {id_khoa})"),
            them,
        );

        let ban_ghi = json!({
            "id": id_khoa,
            "nhan": nhan,
            "bat": true,
            "pham_vi": pham_vi,
            "chu_id": Value::Null,
            "tao_luc": tao_luc,
            "dung_cuoi": Value::Null,
            "so_luot": 0_u64,
            "van_tay": vt,
            "het_han": het_han,
            "cu_het_han": Value::Null,
            "co_khoa_cu": false,
            "khoa": khoa_tho.as_str(),
        });
        Ok(json_tra(json!({ "ok": true, "khoa": ban_ghi })))
    }
    .await;
    tra_khong_luu(kq)
}

async fn xoay_khoa_khach(
    State(state): State<AppState>,
    AxumPath(id): AxumPath<String>,
    req: Request,
) -> Response {
    let kq = async {
        let phien = xac_thuc_qt(&state, &req)?;
        kiem_step_up(&state, &phien)?;
        let than = doc_than_tuy_chon(&state, req).await?;

        let cu_giay = match than.get("cu_giay") {
            None | Some(Value::Null) => CU_GIAY_MAC_DINH,
            Some(v) => match v.as_i64() {
                Some(n) => {
                    if !(0_i64..=CU_GIAY_TOI_DA).contains(&n) {
                        return Err(loi(
                            400_u16,
                            "Trường «cu_giay» phải từ 0 đến 2592000 giây.",
                            "invalid_value",
                        ));
                    }
                    n
                }
                None => {
                    return Err(loi(
                        400_u16,
                        "Trường «cu_giay» phải là số nguyên (giây).",
                        "invalid_value",
                    ));
                }
            },
        };

        let nguoi_thuc_hien = nguoi_thuc_hien_tu_phien(&phien);
        let ghi = state.xac_thuc_web.khoa_ghi();
        let (p, mut kho) = doc_kho_khoa_khach_tho(&state)?;
        let ds = kho
            .get_mut("khoa")
            .and_then(Value::as_array_mut)
            .ok_or_else(LoiApi::kho_khoa_khach_hong)?;

        let now = unix_now_secs();
        don_khoa_cu_het_han(ds, now);

        let Some(vi_tri) = ds
            .iter()
            .position(|k| k.get("id").and_then(Value::as_str) == Some(id.as_str()))
        else {
            return Err(loi(
                404_u16,
                &format!("Không tìm thấy khoá khách có id {id:?}"),
                "key_not_found",
            ));
        };

        let khoa_tho = Zeroizing::new(format!("w2a_{}", sinh_token()));
        let bam_moi = bam_sha256(khoa_tho.as_bytes());
        let cu_het_han = ghi_iso_utc_secs(now.saturating_add(cu_giay));

        let Some(obj) = ds[vi_tri].as_object_mut() else {
            return Err(LoiApi::kho_khoa_khach_hong());
        };
        let bam_cu = obj
            .get("bam")
            .cloned()
            .ok_or_else(LoiApi::kho_khoa_khach_hong)?;
        obj.insert("bam_cu".to_owned(), bam_cu);
        obj.insert("cu_het_han".to_owned(), Value::String(cu_het_han.clone()));
        obj.insert("bam".to_owned(), Value::String(bam_moi.clone()));
        let mut ban_ghi = sach_khoa_tu_obj(&state, obj, now);

        ghi_kho_khoa_khach(&state, &p, &kho)?;
        drop(ghi);

        let vt_moi = van_tay(&state, &bam_moi);
        let mut them = BTreeMap::new();
        them.insert("id_khoa".to_owned(), Value::String(id.clone()));
        them.insert("khoa_van_tay".to_owned(), Value::String(vt_moi));
        them.insert("cu_het_han".to_owned(), Value::String(cu_het_han));
        them.insert("nguoi_thuc_hien".to_owned(), Value::String(nguoi_thuc_hien));
        ghi_nhat_ky(
            &state,
            "quan_tri",
            "thong_tin",
            &format!("Xoay khoá khách (id: {id})"),
            them,
        );

        if let Some(bg_obj) = ban_ghi.as_object_mut() {
            bg_obj.insert("khoa".to_owned(), Value::String(khoa_tho.as_str().to_owned()));
        }
        Ok(json_tra(json!({ "ok": true, "khoa": ban_ghi })))
    }
    .await;
    tra_khong_luu(kq)
}

enum CapNhatHetHan {
    GiuNguyen,
    Xoa,
    Dat(String),
}

fn sua_khoa_chung(
    state: &AppState,
    phien: &Option<PhienWeb>,
    id: &str,
    than: &Map<String, Value>,
) -> Result<Response, LoiApi> {
    let bat_moi = match than.get("bat") {
        None | Some(Value::Null) => None,
        Some(Value::Bool(b)) => Some(*b),
        Some(_) => {
            return Err(loi(
                400_u16,
                "Trường «bat» phải là true hoặc false.",
                "invalid_request",
            ));
        }
    };

    let nhan_moi = match than.get("nhan") {
        None | Some(Value::Null) => None,
        Some(Value::String(s)) => {
            if s.chars().count() > TOI_DA_NHAN_KHOA {
                return Err(loi(
                    400_u16,
                    "Trường «nhan» tối đa 200 ký tự.",
                    "invalid_value",
                ));
            }
            // Chuỗi rỗng xoá nhãn; chỉ có khoảng trắng thì giữ nhãn cũ.
            let sach = s.trim();
            if !s.is_empty() && sach.is_empty() {
                None
            } else {
                Some(sach.to_owned())
            }
        }
        Some(_) => {
            return Err(loi(400_u16, "Trường «nhan» phải là chuỗi.", "invalid_value"));
        }
    };

    let pham_vi_moi = match than.get("pham_vi") {
        None | Some(Value::Null) => None,
        Some(v) => Some(chuan_hoa_pham_vi(state, v, "pham_vi", false)?),
    };

    let het_han_moi = match than.get("het_han") {
        None => CapNhatHetHan::GiuNguyen,
        Some(Value::Null) => CapNhatHetHan::Xoa,
        Some(Value::String(s)) if s.is_empty() => CapNhatHetHan::Xoa,
        Some(Value::String(s)) if parse_iso_utc_secs(s).is_some() => CapNhatHetHan::Dat(s.clone()),
        Some(_) => {
            return Err(loi(
                400_u16,
                "Trường «het_han» phải là chuỗi thời gian ISO hợp lệ.",
                "invalid_value",
            ));
        }
    };

    // Chỉ đổi nhãn thì không cần xác nhận lại; đổi phạm vi, bật/tắt, hạn dùng là đổi quyền của khoá ⇒ phải xác nhận lại như
    // tạo/xoay/xoá khoá. Xét theo TÁC DỤNG đã đọc ra, không theo JSON thô: «het_han»: null là XOÁ hạn dùng (khoá thành vĩnh viễn).
    if bat_moi.is_some() || pham_vi_moi.is_some() || !matches!(het_han_moi, CapNhatHetHan::GiuNguyen) {
        kiem_step_up(state, phien)?;
    }

    let nguoi_thuc_hien = nguoi_thuc_hien_tu_phien(phien);
    let ghi = state.xac_thuc_web.khoa_ghi();
    let (p, mut kho) = doc_kho_khoa_khach_tho(state)?;
    let ds = kho
        .get_mut("khoa")
        .and_then(Value::as_array_mut)
        .ok_or_else(LoiApi::kho_khoa_khach_hong)?;

    let now = unix_now_secs();
    don_khoa_cu_het_han(ds, now);

    let Some(vi_tri) = ds
        .iter()
        .position(|k| k.get("id").and_then(Value::as_str) == Some(id))
    else {
        return Err(loi(
            404_u16,
            &format!("Không tìm thấy khoá khách có id {id:?}"),
            "key_not_found",
        ));
    };

    let Some(obj) = ds[vi_tri].as_object_mut() else {
        return Err(LoiApi::kho_khoa_khach_hong());
    };
    if let Some(b) = bat_moi {
        obj.insert("bat".to_owned(), Value::Bool(b));
    }
    if let Some(n) = nhan_moi {
        obj.insert("nhan".to_owned(), Value::String(n));
    }
    if let Some(pv) = pham_vi_moi {
        obj.insert("pham_vi".to_owned(), json!(pv));
    }
    match het_han_moi {
        CapNhatHetHan::GiuNguyen => {}
        CapNhatHetHan::Xoa => {
            obj.remove("het_han");
        }
        CapNhatHetHan::Dat(hh) => {
            obj.insert("het_han".to_owned(), Value::String(hh));
        }
    }

    let kq = sach_khoa_tu_obj(state, obj, now);
    let vt = kq
        .get("van_tay")
        .and_then(Value::as_str)
        .unwrap_or("?")
        .to_owned();
    ghi_kho_khoa_khach(state, &p, &kho)?;
    drop(ghi);

    let mut them = BTreeMap::new();
    them.insert("id_khoa".to_owned(), Value::String(id.to_owned()));
    them.insert("khoa_van_tay".to_owned(), Value::String(vt));
    them.insert(
        "bat".to_owned(),
        kq.get("bat").cloned().unwrap_or(Value::Bool(true)),
    );
    them.insert(
        "nhan".to_owned(),
        kq.get("nhan").cloned().unwrap_or(Value::Null),
    );
    them.insert(
        "pham_vi".to_owned(),
        kq.get("pham_vi").cloned().unwrap_or_else(|| json!([])),
    );
    them.insert(
        "het_han".to_owned(),
        kq.get("het_han").cloned().unwrap_or(Value::Null),
    );
    them.insert("nguoi_thuc_hien".to_owned(), Value::String(nguoi_thuc_hien));
    ghi_nhat_ky(
        state,
        "quan_tri",
        "thong_tin",
        &format!("Cập nhật khoá khách (id: {id})"),
        them,
    );

    Ok(json_tra(json!({ "ok": true, "khoa": kq })))
}

async fn sua_khoa_khach(
    State(state): State<AppState>,
    AxumPath(id): AxumPath<String>,
    req: Request,
) -> Response {
    let kq = async {
        let phien = xac_thuc_qt(&state, &req)?;
        let than = doc_than(&state, req).await?;
        sua_khoa_chung(&state, &phien, &id, &than)
    }
    .await;
    tra_khong_luu(kq)
}

async fn sua_khoa_khach_khong_path(State(state): State<AppState>, req: Request) -> Response {
    let kq = async {
        let phien = xac_thuc_qt(&state, &req)?;
        let than = doc_than(&state, req).await?;
        let id = match than.get("id") {
            Some(Value::String(s)) if !s.is_empty() => s.clone(),
            _ => {
                return Err(LoiApi::new(
                    400_u16,
                    "Thiếu trường «id» trong thân yêu cầu.",
                    None,
                    None,
                ));
            }
        };
        sua_khoa_chung(&state, &phien, &id, &than)
    }
    .await;
    tra_khong_luu(kq)
}

async fn xoa_khoa_khach(
    State(state): State<AppState>,
    AxumPath(id): AxumPath<String>,
    req: Request,
) -> Response {
    let kq = (|| -> Result<Response, LoiApi> {
        let phien = xac_thuc_qt(&state, &req)?;
        kiem_step_up(&state, &phien)?;
        let nguoi_thuc_hien = nguoi_thuc_hien_tu_phien(&phien);

        let ghi = state.xac_thuc_web.khoa_ghi();
        let (p, mut kho) = doc_kho_khoa_khach_tho(&state)?;
        let ds = kho
            .get_mut("khoa")
            .and_then(Value::as_array_mut)
            .ok_or_else(LoiApi::kho_khoa_khach_hong)?;

        let now = unix_now_secs();
        don_khoa_cu_het_han(ds, now);

        let bam_da_xoa = ds
            .iter()
            .find(|k| k.get("id").and_then(Value::as_str) == Some(id.as_str()))
            .and_then(|k| k.get("bam").and_then(Value::as_str))
            .map(str::to_owned);
        let truoc = ds.len();
        ds.retain(|k| k.get("id").and_then(Value::as_str) != Some(id.as_str()));
        let da_xoa = ds.len() < truoc;
        if da_xoa {
            ghi_kho_khoa_khach(&state, &p, &kho)?;
        }
        drop(ghi);

        if da_xoa {
            let vt = bam_da_xoa
                .as_deref()
                .filter(|b| !b.is_empty())
                .map_or_else(|| "?".to_owned(), |b| van_tay(&state, b));
            let mut them = BTreeMap::new();
            them.insert("id_khoa".to_owned(), Value::String(id.clone()));
            them.insert("khoa_van_tay".to_owned(), Value::String(vt));
            them.insert("nguoi_thuc_hien".to_owned(), Value::String(nguoi_thuc_hien));
            ghi_nhat_ky(
                &state,
                "quan_tri",
                "thong_tin",
                &format!("Thu hồi khoá khách (id: {id})"),
                them,
            );
        }

        Ok(json_tra(json!({ "ok": true, "da_xoa": da_xoa })))
    })();
    tra_khong_luu(kq)
}

// ───────────── /api/phien — quản lý phiên tài khoản ─────────────

fn da_het_han_phien(obj: &Map<String, Value>, now: i64) -> bool {
    obj.get("het_han")
        .and_then(Value::as_str)
        .and_then(parse_iso_utc_secs)
        .is_some_and(|t| t <= now)
}

fn sach_phien(mod_id: &str, tk_mac_dinh: &str, obj: &Map<String, Value>) -> Value {
    let tai_khoan = obj
        .get("tai_khoan")
        .cloned()
        .unwrap_or_else(|| Value::String(tk_mac_dinh.to_owned()));
    let luc_luu = obj.get("luc_luu").cloned().unwrap_or(Value::Null);
    let luc_kiem = obj.get("luc_kiem").cloned().unwrap_or(Value::Null);
    let het_han = obj.get("het_han").cloned().unwrap_or(Value::Null);
    let trang_thai = obj
        .get("trang_thai")
        .cloned()
        .unwrap_or_else(|| Value::String("chua_ro".to_owned()));
    let so_lan_loi = obj
        .get("so_lan_loi")
        .cloned()
        .unwrap_or_else(|| Value::Number(0_u64.into()));
    json!({
        "module": mod_id,
        "tai_khoan": tai_khoan,
        "luc_luu": luc_luu,
        "luc_kiem": luc_kiem,
        "het_han": het_han,
        "trang_thai": trang_thai,
        "so_lan_loi": so_lan_loi,
    })
}

async fn xem_phien(State(state): State<AppState>, req: Request) -> Response {
    let kq = (|| -> Result<Response, LoiApi> {
        let _phien = xac_thuc_qt(&state, &req)?;
        let goc_phien = duong_an_toan_trong_goc(&state.cau_hinh.data_dir, "bi_mat/phien")
            .map_err(|_| loi_kho_phien())?;

        let ghi = state.xac_thuc_web.khoa_ghi();
        match fs::symlink_metadata(&goc_phien) {
            Ok(meta) => {
                if meta.file_type().is_symlink() || !meta.is_dir() {
                    return Err(loi_kho_phien());
                }
            }
            Err(e) if e.kind() == ErrorKind::NotFound => {
                return Ok(json_tra(json!({
                    "phien": [],
                    "tong": 0_usize,
                    "can_dang_nhap_tong": 0_usize,
                })));
            }
            Err(_) => return Err(loi_kho_phien()),
        }

        let mut cac_mod = Vec::new();
        let Ok(doc_goc) = fs::read_dir(&goc_phien) else {
            return Err(loi_kho_phien());
        };
        for muc in doc_goc {
            let muc = muc.map_err(|_| loi_kho_phien())?;
            let ft = muc.file_type().map_err(|_| loi_kho_phien())?;
            if !ft.is_dir() || ft.is_symlink() {
                continue;
            }
            let Some(ten) = muc.file_name().to_str().map(str::to_owned) else {
                continue;
            };
            if la_id_phien(&ten) {
                cac_mod.push(ten);
            }
        }
        cac_mod.sort();

        let now = unix_now_secs();
        let mut ds = Vec::new();
        let mut can_dang_nhap_tong = 0_usize;

        for mod_id in cac_mod {
            let d_mod = goc_phien.join(&mod_id);
            let doc_mod = fs::read_dir(&d_mod).map_err(|_| loi_kho_phien())?;
            let mut cac_tep = Vec::new();
            for muc in doc_mod {
                let muc = muc.map_err(|_| loi_kho_phien())?;
                let ft = muc.file_type().map_err(|_| loi_kho_phien())?;
                if !ft.is_file() || ft.is_symlink() {
                    continue;
                }
                let Some(ten_tep) = muc.file_name().to_str().map(str::to_owned) else {
                    continue;
                };
                let Some(tk_id) = ten_tep.strip_suffix(".json").map(str::to_owned) else {
                    continue;
                };
                if la_id_phien(&tk_id) {
                    cac_tep.push((ten_tep, tk_id));
                }
            }
            cac_tep.sort_by(|a, b| a.0.cmp(&b.0));

            for (_ten_tep, tk_id) in cac_tep {
                let rel = format!("bi_mat/phien/{mod_id}/{tk_id}.json");
                let val = match doc_tep_bi_mat_rel_json(
                    &state.cau_hinh,
                    &rel,
                    state.bo_giai_ma.as_ref(),
                ) {
                    Ok(Some(v)) => v,
                    Ok(None) => continue,
                    Err(_) => return Err(loi_kho_phien()),
                };
                let Some(mut obj) = val.as_object().cloned() else {
                    continue;
                };
                if da_het_han_phien(&obj, now)
                    && obj.get("trang_thai").and_then(Value::as_str) != Some("can_dang_nhap")
                {
                    obj.insert(
                        "trang_thai".to_owned(),
                        Value::String("can_dang_nhap".to_owned()),
                    );
                    ghi_tep_bi_mat_rel_json(
                        &state.cau_hinh,
                        &rel,
                        &Value::Object(obj.clone()),
                        true,
                    )
                    .map_err(|e| match e {
                        LoiGhiBiMat::ThieuKhoaChinh(msg) => LoiApi::new(
                            503_u16, msg, Some("server_error"), Some("thieu_khoa_chinh"),
                        ),
                        LoiGhiBiMat::LoiKho(_) => loi_kho_phien(),
                    })?;
                }
                if obj.get("trang_thai").and_then(Value::as_str) == Some("can_dang_nhap") {
                    can_dang_nhap_tong += 1;
                }
                ds.push(sach_phien(&mod_id, &tk_id, &obj));
            }
        }
        drop(ghi);

        let tong = ds.len();
        Ok(json_tra(json!({
            "phien": ds,
            "tong": tong,
            "can_dang_nhap_tong": can_dang_nhap_tong,
        })))
    })();
    tra_khong_luu(kq)
}

async fn xoa_phien(
    State(state): State<AppState>,
    AxumPath((module, tai_khoan)): AxumPath<(String, String)>,
    req: Request,
) -> Response {
    let kq = (|| -> Result<Response, LoiApi> {
        let phien = xac_thuc_qt(&state, &req)?;
        if !la_id_phien(&module) || !la_id_phien(&tai_khoan) {
            return Err(loi_id_phien());
        }
        let nguoi_thuc_hien = nguoi_thuc_hien_tu_phien(&phien);

        let rel = format!("bi_mat/phien/{module}/{tai_khoan}.json");
        let ghi = state.xac_thuc_web.khoa_ghi();
        let p = duong_an_toan_trong_goc(&state.cau_hinh.data_dir, &rel)
            .map_err(|_| loi_id_phien())?;
        match fs::symlink_metadata(&p) {
            Ok(meta) if meta.is_file() && !meta.file_type().is_symlink() => {}
            _ => return Err(loi_khong_tim_thay_phien()),
        }
        xoa_tep(&p).map_err(|_| loi_kho_phien())?;
        drop(ghi);

        let mut them = BTreeMap::new();
        them.insert("module".to_owned(), Value::String(module.clone()));
        them.insert("tai_khoan".to_owned(), Value::String(tai_khoan.clone()));
        them.insert("nguoi_thuc_hien".to_owned(), Value::String(nguoi_thuc_hien));
        ghi_nhat_ky(
            &state,
            "phien",
            "thong_tin",
            &format!("Xoá phiên cho {module}/{tai_khoan}"),
            them,
        );

        Ok(json_tra(json!({
            "ok": true,
            "module": module,
            "tai_khoan": tai_khoan,
        })))
    })();
    tra_khong_luu(kq)
}

async fn kiem_phien(
    State(state): State<AppState>,
    AxumPath((module, tai_khoan)): AxumPath<(String, String)>,
    req: Request,
) -> Response {
    let kq = (|| -> Result<Response, LoiApi> {
        let phien = xac_thuc_qt(&state, &req)?;
        if !la_id_phien(&module) || !la_id_phien(&tai_khoan) {
            return Err(loi_id_phien());
        }
        let nguoi_thuc_hien = nguoi_thuc_hien_tu_phien(&phien);

        let rel = format!("bi_mat/phien/{module}/{tai_khoan}.json");
        let ghi = state.xac_thuc_web.khoa_ghi();
        let val = match doc_tep_bi_mat_rel_json(&state.cau_hinh, &rel, state.bo_giai_ma.as_ref()) {
            Ok(Some(v)) => v,
            Ok(None) => return Err(loi_khong_tim_thay_phien()),
            Err(_) => return Err(loi_kho_phien()),
        };
        let Some(mut obj) = val.as_object().cloned() else {
            return Err(loi_khong_tim_thay_phien());
        };
        if state.cau_hinh.khoa_chinh.is_none() && state.cau_hinh.khoa_chinh_tep.is_none() {
            return Err(LoiApi::new(
                503_u16,
                "Thiếu khoá chính.",
                Some("server_error"),
                Some("thieu_khoa_chinh"),
            ));
        }

        // Không xoá cảnh báo cần đăng nhập khi chưa kiểm được với nhà cung cấp.
        if obj.get("trang_thai").and_then(Value::as_str) == Some("con_song") {
            let now = unix_now_secs();
            let trang_thai = if da_het_han_phien(&obj, now) {
                "can_dang_nhap"
            } else {
                "chua_ro"
            };
            obj.insert("trang_thai".to_owned(), Value::String(trang_thai.to_owned()));
            obj.insert("luc_kiem".to_owned(), Value::String(ghi_iso_utc_secs(now)));
            ghi_tep_bi_mat_rel_json(
                &state.cau_hinh,
                &rel,
                &Value::Object(obj.clone()),
                true,
            )
            .map_err(|e| match e {
                LoiGhiBiMat::ThieuKhoaChinh(msg) => LoiApi::new(
                    503_u16, msg, Some("server_error"), Some("thieu_khoa_chinh"),
                ),
                LoiGhiBiMat::LoiKho(_) => loi_kho_phien(),
            })?;
        }
        drop(ghi);

        let mut them = BTreeMap::new();
        them.insert("module".to_owned(), Value::String(module.clone()));
        them.insert("tai_khoan".to_owned(), Value::String(tai_khoan.clone()));
        them.insert("nguoi_thuc_hien".to_owned(), Value::String(nguoi_thuc_hien));
        ghi_nhat_ky(
            &state,
            "phien",
            "thong_tin",
            &format!("Kiểm phiên {module}/{tai_khoan}: module không có phien_con_song"),
            them,
        );

        let mut tra = sach_phien(&module, &tai_khoan, &obj);
        if let Some(tra_obj) = tra.as_object_mut() {
            tra_obj.insert("ok".to_owned(), Value::Bool(true));
            tra_obj.insert("ho_tro_kiem".to_owned(), Value::Bool(false));
            tra_obj.insert(
                "thong_bao".to_owned(),
                Value::String("Module không hỗ trợ kiểm phiên.".to_owned()),
            );
        }
        Ok(json_tra(tra))
    })();
    tra_khong_luu(kq)
}

// ───────────── /api/ma-xac-minh/hop-thu ─────────────

async fn hop_thu_ma_xac_minh(State(state): State<AppState>, req: Request) -> Response {
    let kq = (|| -> Result<Response, LoiApi> {
        let _phien = xac_thuc_qt(&state, &req)?;
        let hop: Vec<Value> = state
            .module_rust
            .tat_ca()
            .iter()
            // Giữ trường `id` (email đầy đủ) để tương thích quản trị; bỏ `email_che` tránh đánh lừa.
            .flat_map(|(id, m)| m.hop_thu_ma().into_iter().map(move |e| json!({"id": e, "module": id})))
            .collect();
        Ok(json_tra(json!({ "hop_thu": hop })))
    })();
    tra_khong_luu(kq)
}
