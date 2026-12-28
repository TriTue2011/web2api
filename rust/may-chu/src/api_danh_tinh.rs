//! Các tuyến quản trị `/api/danh-tinh/*` cho sổ danh tính dùng chung.
//!
//! Lưu ở `<WEB2API_DATA>/bi_mat/danh_tinh.json` theo khuôn `{"danh_tinh": [...]}`
//! qua tầng kho W2A1 (mã hoá AES-256-GCM + AAD khi đã cấu hình khoá chính).
//! Đóng khi lỗi: tệp tồn tại mà không đọc/giải mã/phân tích được thì trả 503
//! `identity_store_unreadable`, tuyệt đối không coi là rỗng hay ghi đè.

use std::collections::BTreeMap;

use axum::Router;
use axum::extract::{Request, State};
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use chon_model_rs::thuan::id_hop_le;
use loi_openai_thuan_rs::thuan::{TRAN_TOKEN, nhac_lai};
use serde_json::{Map, Value, json};

use crate::AppState;
use crate::cau_hinh::CauHinh;
use crate::crypto::BoGiaiMaKhoa;
use crate::kho::{
    LoiGhiBiMat, doc_tep_bi_mat_rel_json, ghi_tep_bi_mat_rel_json, nap_snapshot_va_model,
};
use crate::kho_web::{PhienWeb, bam_sha256};
use crate::loi::LoiApi;
use crate::thoi_gian::{ghi_iso_utc_secs, unix_now_secs};
use crate::xac_thuc_web::{
    chan_khach, chuoi_tuy_chon_str, doc_than, ghi_nhat_ky, json_tra, loi,
    nguoi_thuc_hien_tu_phien, phien_quan_tri,
};

const DUONG_KHO_DANH_TINH: &str = "bi_mat/danh_tinh.json";
const EMAIL_TOI_DA: usize = 254;
const NHAN_TOI_DA: usize = 100;
const TRANG_THAI_HOP_LE: &[&str] = &["chua_dang_nhap", "dang_nhap", "can_nguoi", "het_han"];

pub fn tao_router() -> Router<AppState> {
    Router::new()
        .route("/api/danh-tinh", get(ds).post(tao))
        .route("/api/danh-tinh/chua-gan", get(chua_gan))
        .route("/api/danh-tinh/tao-va-gan", post(tao_va_gan))
        .route("/api/danh-tinh/go-theo-module", post(go_theo_module))
        .route("/api/danh-tinh/nhan-ho-so", post(nhan_ho_so))
        .route("/api/danh-tinh/{id}", get(lay_mot).delete(xoa))
        .route("/api/danh-tinh/{id}/gan", post(gan))
        .route("/api/danh-tinh/{id}/go", post(go))
}

pub(crate) fn tim_theo_ho_so(
    cau_hinh: &CauHinh,
    bo_giai_ma: &dyn BoGiaiMaKhoa,
    ho_so: &str,
) -> Result<Option<Value>, LoiApi> {
    if ho_so.is_empty() {
        return Ok(None);
    }
    let ds = doc_danh_tinh(cau_hinh, bo_giai_ma)?;
    for d in &ds {
        if d.get("ho_so_trinh_duyet").and_then(Value::as_str) == Some(ho_so) {
            return Ok(Some(ban_ghi_cong_khai(d)));
        }
    }
    Ok(None)
}

/// Hồ sơ vừa đóng có gắn danh tính thì cập nhật trạng thái đăng nhập. Chỉ nâng lên «dang_nhap», không kiểm được thì giữ nguyên.
pub(crate) fn sau_khi_dong_ho_so(state: &AppState, ho_so: &str, dang_nhap: bool) -> Option<Value> {
    let _ghi = state.xac_thuc_web.khoa_ghi();
    let mut ds = doc_danh_tinh(&state.cau_hinh, state.bo_giai_ma.as_ref()).ok()?;
    let d = ds.iter_mut().find(|d| lay_ho_so_hop_le(d) == ho_so)?;
    if dang_nhap {
        d.insert("trang_thai_dang_nhap".to_owned(), json!("dang_nhap"));
    }
    let ra = ban_ghi_cong_khai(d);
    if dang_nhap {
        ghi_danh_tinh(&state.cau_hinh, &ds).ok()?;
    }
    Some(json!({ "id": ra["id"], "trang_thai_dang_nhap": ra["trang_thai_dang_nhap"] }))
}

fn loi_kho_danh_tinh() -> LoiApi {
    LoiApi::new(
        503,
        "Kho danh tính không đọc được. Khôi phục tệp bi_mat/danh_tinh.json từ bản sao lưu rồi thử lại.",
        Some("server_error"),
        Some("identity_store_unreadable"),
    )
}

fn loi_khong_tim_thay() -> LoiApi {
    LoiApi::new(
        404,
        "Không tìm thấy danh tính.",
        Some("not_found_error"),
        Some("danh_tinh_khong_co"),
    )
}

fn loi_khong_gan() -> LoiApi {
    LoiApi::new(
        404,
        "Danh tính chưa gắn với module này.",
        Some("not_found_error"),
        Some("khong_gan"),
    )
}

fn tra_ve(ket_qua: Result<Response, LoiApi>) -> Response {
    let mut resp = match ket_qua {
        Ok(r) => r,
        Err(e) => e.into_response(),
    };
    resp.headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    resp
}

fn json_tra_status(ma: StatusCode, than: Value) -> Response {
    let mut resp = json_tra(than);
    *resp.status_mut() = ma;
    resp
}

fn xac_thuc_quan_tri(state: &AppState, req: &Request) -> Result<Option<PhienWeb>, LoiApi> {
    chan_khach(state, req)?;
    phien_quan_tri(state, req)
}

fn ghi_nhat_ky_dt(
    state: &AppState,
    phien: &Option<PhienWeb>,
    tom_tat: &str,
    id_danh_tinh: Option<&str>,
    module_id: Option<&str>,
) {
    let mut them = BTreeMap::new();
    if let Some(id) = id_danh_tinh {
        them.insert("id_danh_tinh".to_owned(), Value::String(id.to_owned()));
    }
    if let Some(m) = module_id {
        them.insert("module".to_owned(), Value::String(m.to_owned()));
    }
    them.insert(
        "nguoi_thuc_hien".to_owned(),
        Value::String(nguoi_thuc_hien_tu_phien(phien)),
    );
    ghi_nhat_ky(state, "quan_tri", "thong_tin", tom_tat, them);
}

fn chuoi_bat_buoc<'a>(than: &'a Map<String, Value>, ten: &str) -> Result<&'a str, LoiApi> {
    let s = chuoi_tuy_chon_str(than, ten)?;
    if s.trim().is_empty() {
        return Err(LoiApi::new(
            400,
            format!("Thiếu trường «{ten}»."),
            None,
            Some("invalid_value"),
        ));
    }
    Ok(s)
}

fn chuan_hoa_email(email: &str) -> Result<String, LoiApi> {
    let e = email.trim().to_lowercase();
    let hop_le = if e.is_empty() || e.chars().count() > EMAIL_TOI_DA {
        false
    } else if let Some((local, domain)) = e.split_once('@') {
        if domain.contains('@') {
            false
        } else {
            let local_len = local.chars().count();
            let local_ok =
                (1..=64).contains(&local_len) && !local.chars().any(char::is_whitespace);
            let domain_ok = !domain.chars().any(char::is_whitespace)
                && domain.rsplit_once('.').is_some_and(|(truoc, cuoi)| {
                    (1..=253).contains(&truoc.chars().count())
                        && (1..=63).contains(&cuoi.chars().count())
                });
            local_ok && domain_ok
        }
    } else {
        false
    };
    if !hop_le {
        return Err(loi(400, "Địa chỉ email không hợp lệ.", "invalid_email"));
    }
    Ok(e)
}

fn id_tu_email(email_chuan: &str) -> String {
    let bam = bam_sha256(email_chuan.as_bytes());
    format!("dt-{}", &bam[..16])
}

fn kiem_nhan(nhan: &str) -> Result<String, LoiApi> {
    let n = nhan.trim();
    if n.is_empty() {
        return Ok(String::new());
    }
    if n.chars().count() > NHAN_TOI_DA {
        return Err(loi(400, "Nhãn không quá 100 ký tự.", "invalid_value"));
    }
    if n.chars().any(|c| c < ' ') {
        return Err(loi(400, "Nhãn chứa ký tự điều khiển.", "invalid_value"));
    }
    Ok(n.to_owned())
}

fn la_ho_so_hop_le(ho_so: &str) -> bool {
    (16..=64).contains(&ho_so.len())
        && ho_so
            .bytes()
            .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

fn kiem_module_id(module_id: &str) -> Result<(), LoiApi> {
    if !id_hop_le(module_id) {
        return Err(loi(
            400,
            "«module_id» phải là id module hợp lệ.",
            "invalid_value",
        ));
    }
    Ok(())
}

fn kiem_module_da_cai(state: &AppState, module_id: &str) -> Result<(), LoiApi> {
    let mut snap = nap_snapshot_va_model(&state.cau_hinh.data_dir);
    state.nha_cung_cap.gop_vao_snapshot(&mut snap);
    if !snap.module_ton_tai(module_id) {
        return Err(LoiApi::new(
            404,
            format!("Module «{}» chưa được cài.", nhac_lai(module_id, TRAN_TOKEN)),
            Some("not_found_error"),
            Some("module_chua_cai"),
        ));
    }
    Ok(())
}

fn lay_gan_giu_thu_tu(d: &Map<String, Value>) -> Vec<String> {
    d.get("gan")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default()
}

fn lay_ho_so_hop_le(d: &Map<String, Value>) -> String {
    match d.get("ho_so_trinh_duyet").and_then(Value::as_str) {
        Some(hs) if la_ho_so_hop_le(hs) => hs.to_owned(),
        _ => String::new(),
    }
}

fn ban_ghi_cong_khai(d: &Map<String, Value>) -> Value {
    let id = d.get("id").cloned().unwrap_or(Value::Null);
    let email = d.get("email").cloned().unwrap_or(Value::Null);
    let nhan = d
        .get("nhan")
        .cloned()
        .unwrap_or_else(|| Value::String(String::new()));
    let ngay_tao = d.get("ngay_tao").cloned().unwrap_or(Value::Null);
    let mut gan = lay_gan_giu_thu_tu(d);
    gan.sort();
    let trang_thai = d
        .get("trang_thai_dang_nhap")
        .and_then(Value::as_str)
        .filter(|s| TRANG_THAI_HOP_LE.contains(s))
        .unwrap_or("chua_dang_nhap");
    let ho_so = lay_ho_so_hop_le(d);
    let ho_so_do_nhan = d
        .get("ho_so_do_nhan")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    json!({
        "id": id,
        "email": email,
        "nhan": nhan,
        "ngay_tao": ngay_tao,
        "gan": gan,
        "trang_thai_dang_nhap": trang_thai,
        "ho_so_trinh_duyet": ho_so,
        "ho_so_do_nhan": ho_so_do_nhan,
    })
}

fn tao_ban_ghi_moi(email_chuan: &str, nhan_chuan: &str, gan: Vec<String>) -> Map<String, Value> {
    let mut d = Map::new();
    d.insert("id".to_owned(), Value::String(id_tu_email(email_chuan)));
    d.insert("email".to_owned(), Value::String(email_chuan.to_owned()));
    d.insert("nhan".to_owned(), Value::String(nhan_chuan.to_owned()));
    d.insert(
        "ngay_tao".to_owned(),
        Value::String(ghi_iso_utc_secs(unix_now_secs())),
    );
    d.insert(
        "gan".to_owned(),
        Value::Array(gan.into_iter().map(Value::String).collect()),
    );
    d.insert(
        "trang_thai_dang_nhap".to_owned(),
        Value::String("chua_dang_nhap".to_owned()),
    );
    d.insert(
        "ho_so_trinh_duyet".to_owned(),
        Value::String(String::new()),
    );
    d
}

fn doc_danh_tinh(
    cau_hinh: &CauHinh,
    bo_giai_ma: &dyn BoGiaiMaKhoa,
) -> Result<Vec<Map<String, Value>>, LoiApi> {
    let val = match doc_tep_bi_mat_rel_json(cau_hinh, DUONG_KHO_DANH_TINH, bo_giai_ma) {
        Ok(Some(v)) => v,
        Ok(None) => return Ok(Vec::new()),
        Err(_) => {
            tracing::warn!("Kho danh tính hỏng: không đọc hoặc giải mã được tệp");
            return Err(loi_kho_danh_tinh());
        }
    };
    let Some(obj) = val.as_object() else {
        tracing::warn!("Kho danh tính sai cấu trúc: gốc không phải đối tượng JSON");
        return Err(loi_kho_danh_tinh());
    };
    if obj.is_empty() {
        return Ok(Vec::new());
    }
    let Some(arr) = obj.get("danh_tinh").and_then(Value::as_array) else {
        tracing::warn!("Kho danh tính sai cấu trúc: thiếu hoặc sai trường danh_tinh");
        return Err(loi_kho_danh_tinh());
    };
    let mut ds = Vec::with_capacity(arr.len());
    for muc in arr {
        let Some(d) = muc.as_object() else {
            tracing::warn!("Kho danh tính sai cấu trúc: phần tử không phải đối tượng");
            return Err(loi_kho_danh_tinh());
        };
        if !d.get("id").is_some_and(Value::is_string) {
            tracing::warn!("Kho danh tính sai cấu trúc: thiếu id dạng chuỗi");
            return Err(loi_kho_danh_tinh());
        }
        ds.push(d.clone());
    }
    Ok(ds)
}

fn ghi_danh_tinh(cau_hinh: &CauHinh, ds: &[Map<String, Value>]) -> Result<(), LoiApi> {
    let mang: Vec<Value> = ds.iter().cloned().map(Value::Object).collect();
    let val = json!({ "danh_tinh": mang });
    ghi_tep_bi_mat_rel_json(cau_hinh, DUONG_KHO_DANH_TINH, &val, false).map_err(|e| match e {
        LoiGhiBiMat::ThieuKhoaChinh(_) | LoiGhiBiMat::LoiKho(_) => {
            tracing::warn!("Không ghi được kho danh tính: {e}");
            loi_kho_danh_tinh()
        }
    })
}

fn gia_tri_hex(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10_u8),
        b'A'..=b'F' => Some(b - b'A' + 10_u8),
        _ => None,
    }
}

fn giai_ma_phan_tram(s: &str, cong_la_khoang_trang: bool) -> Option<String> {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0_usize;
    while i < bytes.len() {
        let b = bytes[i];
        if b == b'%' {
            let hi = gia_tri_hex(*bytes.get(i + 1)?)?;
            let lo = gia_tri_hex(*bytes.get(i + 2)?)?;
            out.push((hi << 4) | lo);
            i += 3;
        } else if cong_la_khoang_trang && b == b'+' {
            out.push(b' ');
            i += 1;
        } else {
            out.push(b);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

fn lay_id_tu_duong(path: &str, hau_to: Option<&str>) -> Result<String, LoiApi> {
    let phan = path
        .strip_prefix("/api/danh-tinh/")
        .ok_or_else(loi_khong_tim_thay)?;
    let tho = match hau_to {
        Some(ht) => phan.strip_suffix(ht).ok_or_else(loi_khong_tim_thay)?,
        None => phan,
    };
    let id = giai_ma_phan_tram(tho, false).ok_or_else(loi_khong_tim_thay)?;
    if id.is_empty() {
        return Err(loi_khong_tim_thay());
    }
    Ok(id)
}

fn lay_tham_so_query(query: Option<&str>, ten: &str) -> Result<Option<String>, LoiApi> {
    let Some(q) = query else {
        return Ok(None);
    };
    let mut ket_qua = None;
    for cap in q.split('&') {
        if cap.is_empty() {
            continue;
        }
        let (k_tho, v_tho) = cap.split_once('=').unwrap_or((cap, ""));
        if let Some(k) = giai_ma_phan_tram(k_tho, true)
            && k == ten
        {
            let v = giai_ma_phan_tram(v_tho, true)
                .ok_or_else(|| loi(400, "Chuỗi truy vấn không hợp lệ.", "invalid_value"))?;
            ket_qua = Some(v);
        }
    }
    Ok(ket_qua)
}

async fn ds(State(state): State<AppState>, req: Request) -> Response {
    tra_ve(ds_noi_bo(&state, &req))
}

fn ds_noi_bo(state: &AppState, req: &Request) -> Result<Response, LoiApi> {
    let _phien = xac_thuc_quan_tri(state, req)?;
    let _ghi = state.xac_thuc_web.khoa_ghi();
    let ds = doc_danh_tinh(&state.cau_hinh, state.bo_giai_ma.as_ref())?;
    let cong_khai: Vec<Value> = ds.iter().map(ban_ghi_cong_khai).collect();
    Ok(json_tra(json!({ "danh_tinh": cong_khai })))
}

async fn tao(State(state): State<AppState>, req: Request) -> Response {
    tra_ve(tao_noi_bo(&state, req).await)
}

async fn tao_noi_bo(state: &AppState, req: Request) -> Result<Response, LoiApi> {
    let phien = xac_thuc_quan_tri(state, &req)?;
    let than = doc_than(state, req).await?;
    let email = chuoi_bat_buoc(&than, "email")?;
    let nhan = chuoi_tuy_chon_str(&than, "nhan")?;
    let email_chuan = chuan_hoa_email(email)?;
    let nhan_chuan = kiem_nhan(nhan)?;

    let (ban_ghi_ra, id_moi) = {
        let _ghi = state.xac_thuc_web.khoa_ghi();
        let mut ds = doc_danh_tinh(&state.cau_hinh, state.bo_giai_ma.as_ref())?;
        if ds
            .iter()
            .any(|d| d.get("email").and_then(Value::as_str) == Some(email_chuan.as_str()))
        {
            return Err(loi(
                400,
                "Email đã có trong sổ danh tính.",
                "email_ton_tai",
            ));
        }
        let ban_ghi = tao_ban_ghi_moi(&email_chuan, &nhan_chuan, Vec::new());
        let id_moi = ban_ghi
            .get("id")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned();
        let cong_khai = ban_ghi_cong_khai(&ban_ghi);
        ds.push(ban_ghi);
        ghi_danh_tinh(&state.cau_hinh, &ds)?;
        (cong_khai, id_moi)
    };

    ghi_nhat_ky_dt(
        state,
        &phien,
        &format!("Tạo danh tính «{}»", nhac_lai(&email_chuan, TRAN_TOKEN)),
        Some(&id_moi),
        None,
    );
    Ok(json_tra_status(
        StatusCode::CREATED,
        json!({ "danh_tinh": ban_ghi_ra }),
    ))
}

async fn chua_gan(State(state): State<AppState>, req: Request) -> Response {
    tra_ve(chua_gan_noi_bo(&state, &req))
}

fn chua_gan_noi_bo(state: &AppState, req: &Request) -> Result<Response, LoiApi> {
    let _phien = xac_thuc_quan_tri(state, req)?;
    let Some(module_id_tho) = lay_tham_so_query(req.uri().query(), "module_id")? else {
        return Err(LoiApi::new(
            422,
            "Thiếu tham số truy vấn «module_id».",
            Some("invalid_request_error"),
            Some("invalid_value"),
        ));
    };
    let module_id = module_id_tho.trim();
    kiem_module_id(module_id)?;
    kiem_module_da_cai(state, module_id)?;

    let _ghi = state.xac_thuc_web.khoa_ghi();
    let ds = doc_danh_tinh(&state.cau_hinh, state.bo_giai_ma.as_ref())?;
    let ket_qua: Vec<Value> = ds
        .iter()
        .filter(|d| {
            d.get("gan")
                .and_then(Value::as_array)
                .is_none_or(|arr| !arr.iter().any(|v| v.as_str() == Some(module_id)))
        })
        .map(ban_ghi_cong_khai)
        .collect();
    Ok(json_tra(json!({
        "module_id": module_id,
        "danh_tinh": ket_qua,
    })))
}

async fn tao_va_gan(State(state): State<AppState>, req: Request) -> Response {
    tra_ve(tao_va_gan_noi_bo(&state, req).await)
}

async fn tao_va_gan_noi_bo(state: &AppState, req: Request) -> Result<Response, LoiApi> {
    let phien = xac_thuc_quan_tri(state, &req)?;
    let than = doc_than(state, req).await?;
    let email = chuoi_bat_buoc(&than, "email")?;
    let nhan = chuoi_tuy_chon_str(&than, "nhan")?;
    let module_id = chuoi_bat_buoc(&than, "module_id")?;
    kiem_module_id(module_id)?;
    kiem_module_da_cai(state, module_id)?;
    let email_chuan = chuan_hoa_email(email)?;
    let nhan_chuan = kiem_nhan(nhan)?;

    let (ban_ghi_ra, id_dt, da_co_san) = {
        let _ghi = state.xac_thuc_web.khoa_ghi();
        let mut ds = doc_danh_tinh(&state.cau_hinh, state.bo_giai_ma.as_ref())?;
        if let Some(d) = ds
            .iter_mut()
            .find(|m| m.get("email").and_then(Value::as_str) == Some(email_chuan.as_str()))
        {
            let mut da_sua = false;
            if !d.get("gan").is_some_and(Value::is_array) {
                d.insert("gan".to_owned(), Value::Array(Vec::new()));
                da_sua = true;
            }
            let gan_arr = d
                .get_mut("gan")
                .and_then(Value::as_array_mut);
            if let Some(arr) = gan_arr
                && !arr.iter().any(|v| v.as_str() == Some(module_id))
            {
                arr.push(Value::String(module_id.to_owned()));
                da_sua = true;
            }
            let id_dt = d
                .get("id")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned();
            let cong_khai = ban_ghi_cong_khai(d);
            if da_sua {
                ghi_danh_tinh(&state.cau_hinh, &ds)?;
            }
            (cong_khai, id_dt, true)
        } else {
            let ban_ghi = tao_ban_ghi_moi(&email_chuan, &nhan_chuan, vec![module_id.to_owned()]);
            let id_dt = ban_ghi
                .get("id")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned();
            let cong_khai = ban_ghi_cong_khai(&ban_ghi);
            ds.push(ban_ghi);
            ghi_danh_tinh(&state.cau_hinh, &ds)?;
            (cong_khai, id_dt, false)
        }
    };

    let dong_tu = if da_co_san { "Gắn" } else { "Tạo và gắn" };
    ghi_nhat_ky_dt(
        state,
        &phien,
        &format!(
            "{dong_tu} danh tính «{}» vào module «{}»",
            nhac_lai(&email_chuan, TRAN_TOKEN),
            nhac_lai(module_id, TRAN_TOKEN)
        ),
        Some(&id_dt),
        Some(module_id),
    );
    let ma = if da_co_san {
        StatusCode::OK
    } else {
        StatusCode::CREATED
    };
    Ok(json_tra_status(
        ma,
        json!({
            "danh_tinh": ban_ghi_ra,
            "da_co_san": da_co_san,
        }),
    ))
}

async fn go_theo_module(State(state): State<AppState>, req: Request) -> Response {
    tra_ve(go_theo_module_noi_bo(&state, req).await)
}

async fn go_theo_module_noi_bo(state: &AppState, req: Request) -> Result<Response, LoiApi> {
    let phien = xac_thuc_quan_tri(state, &req)?;
    let than = doc_than(state, req).await?;
    let module_id = chuoi_bat_buoc(&than, "module_id")?;
    kiem_module_id(module_id)?;

    let da_go = {
        let _ghi = state.xac_thuc_web.khoa_ghi();
        let mut ds = doc_danh_tinh(&state.cau_hinh, state.bo_giai_ma.as_ref())?;
        let mut dem = 0_usize;
        for d in &mut ds {
            let gan_ds = lay_gan_giu_thu_tu(d);
            if gan_ds.iter().any(|m| m == module_id) {
                let moi: Vec<Value> = gan_ds
                    .into_iter()
                    .filter(|m| m != module_id)
                    .map(Value::String)
                    .collect();
                d.insert("gan".to_owned(), Value::Array(moi));
                dem += 1;
            }
        }
        if dem > 0 {
            ghi_danh_tinh(&state.cau_hinh, &ds)?;
        }
        dem
    };

    ghi_nhat_ky_dt(
        state,
        &phien,
        &format!(
            "Gỡ module «{}» khỏi {da_go} danh tính",
            nhac_lai(module_id, TRAN_TOKEN)
        ),
        None,
        Some(module_id),
    );
    Ok(json_tra(json!({
        "ok": true,
        "da_go": da_go,
    })))
}

async fn nhan_ho_so(State(state): State<AppState>, req: Request) -> Response {
    tra_ve(nhan_ho_so_noi_bo(&state, req).await)
}

async fn nhan_ho_so_noi_bo(state: &AppState, req: Request) -> Result<Response, LoiApi> {
    let phien = xac_thuc_quan_tri(state, &req)?;
    let than = doc_than(state, req).await?;
    let ho_so = chuoi_bat_buoc(&than, "ho_so")?;
    let email = chuoi_bat_buoc(&than, "email")?;
    let nhan = chuoi_tuy_chon_str(&than, "nhan")?;
    if !la_ho_so_hop_le(ho_so) {
        return Err(loi(400, "«ho_so» không hợp lệ.", "invalid_value"));
    }
    let email_chuan = chuan_hoa_email(email)?;
    let nhan_chuan = kiem_nhan(nhan)?;
    let Some(td) = state.module_rust.trinh_duyet() else {
        return Err(LoiApi::new(
            503,
            "Chưa có module trình duyệt đang chạy hỗ trợ nhận hồ sơ.",
            Some("api_error"),
            Some("chua_co_trinh_duyet"),
        ));
    };
    let ds_ho_so = td.danh_sach().await.map_err(|e| LoiApi::new(502, e.cau, Some("api_error"), Some("loi_dich_vu_trinh_duyet")))?;
    let Some(h) = ds_ho_so.iter().find(|h| h["ho_so"] == ho_so) else {
        return Err(loi(404, "Hồ sơ trình duyệt này không có ở dịch vụ trình duyệt.", "ho_so_khong_co"));
    };
    if h["dang_mo"] == true {
        return Err(loi(409, "Hồ sơ trình duyệt đang mở. Đóng trình duyệt (giữ phiên) rồi nhận lại.", "ho_so_dang_mo"));
    }
    let kiem = crate::api_trinh_duyet::da_dang_nhap_google(&td, ho_so).await;
    let trang_thai = if kiem == Some(true) { "dang_nhap" } else { "chua_dang_nhap" };

    let (cong_khai, da_co_san) = {
        let _ghi = state.xac_thuc_web.khoa_ghi();
        let mut ds = doc_danh_tinh(&state.cau_hinh, state.bo_giai_ma.as_ref())?;
        let cua_email = |d: &Map<String, Value>| d.get("email").and_then(Value::as_str) == Some(email_chuan.as_str());
        // Hai câu lỗi không nêu email hay hồ sơ của danh tính kia.
        if ds.iter().any(|d| lay_ho_so_hop_le(d) == ho_so && !cua_email(d)) {
            return Err(loi(409, "Hồ sơ trình duyệt này đã gắn với một danh tính khác.", "ho_so_da_gan"));
        }
        let vi_tri = ds.iter().position(cua_email);
        let da_co_san = vi_tri.is_some();
        let vi_tri = vi_tri.unwrap_or_else(|| {
            ds.push(tao_ban_ghi_moi(&email_chuan, &nhan_chuan, Vec::new()));
            ds.len() - 1
        });
        let d = &mut ds[vi_tri];
        let cu = lay_ho_so_hop_le(d);
        if !cu.is_empty() && cu != ho_so {
            return Err(loi(409, "Email này đã gắn với một hồ sơ trình duyệt khác.", "email_da_gan_ho_so_khac"));
        }
        // Nhận lại đúng hồ sơ cũ thì trạng thái chỉ được nâng lên.
        if cu.is_empty() || kiem == Some(true) {
            d.insert("trang_thai_dang_nhap".to_owned(), json!(trang_thai));
        }
        d.insert("ho_so_trinh_duyet".to_owned(), json!(ho_so));
        // Workspace có sẵn của người dùng: xoá danh tính chỉ gỡ gắn, không xoá hồ sơ.
        d.insert("ho_so_do_nhan".to_owned(), json!(true));
        let ra = ban_ghi_cong_khai(d);
        ghi_danh_tinh(&state.cau_hinh, &ds)?;
        (ra, da_co_san)
    };
    ghi_nhat_ky_dt(
        state,
        &phien,
        &format!("Nhận workspace làm tài khoản: danh tính «{}»", nhac_lai(&email_chuan, TRAN_TOKEN)),
        cong_khai["id"].as_str(),
        None,
    );
    Ok(json_tra_status(
        if da_co_san { StatusCode::OK } else { StatusCode::CREATED },
        json!({
            "ho_so": ho_so,
            "trang_thai_dang_nhap": cong_khai["trang_thai_dang_nhap"],
            "kiem_tin_hieu": if kiem.is_some() { "cookie_ho_so" } else { "khong_kiem_duoc" },
            "da_co_san": da_co_san,
            "danh_tinh": cong_khai,
            "buoc_tiep_theo": "Vào Hệ thống → AI → Thêm tài khoản → Qua danh tính để dùng tài khoản này.",
        }),
    ))
}

async fn lay_mot(State(state): State<AppState>, req: Request) -> Response {
    tra_ve(lay_mot_noi_bo(&state, &req))
}

fn lay_mot_noi_bo(state: &AppState, req: &Request) -> Result<Response, LoiApi> {
    let _phien = xac_thuc_quan_tri(state, req)?;
    let id = lay_id_tu_duong(req.uri().path(), None)?;
    let _ghi = state.xac_thuc_web.khoa_ghi();
    let ds = doc_danh_tinh(&state.cau_hinh, state.bo_giai_ma.as_ref())?;
    let Some(d) = ds
        .iter()
        .find(|m| m.get("id").and_then(Value::as_str) == Some(id.as_str()))
    else {
        return Err(loi_khong_tim_thay());
    };
    Ok(json_tra(json!({ "danh_tinh": ban_ghi_cong_khai(d) })))
}

async fn xoa(State(state): State<AppState>, req: Request) -> Response {
    tra_ve(xoa_noi_bo(&state, req).await)
}

async fn xoa_noi_bo(state: &AppState, req: Request) -> Result<Response, LoiApi> {
    let phien = xac_thuc_quan_tri(state, &req)?;
    let id = lay_id_tu_duong(req.uri().path(), None)?;
    drop(req);

    let (ho_so, giu_phien) = {
        let _ghi = state.xac_thuc_web.khoa_ghi();
        let mut ds = doc_danh_tinh(&state.cau_hinh, state.bo_giai_ma.as_ref())?;
        let Some(idx) = ds
            .iter()
            .position(|m| m.get("id").and_then(Value::as_str) == Some(id.as_str()))
        else {
            return Err(loi_khong_tim_thay());
        };
        let mut con = lay_gan_giu_thu_tu(&ds[idx]);
        con.sort();
        if !con.is_empty() {
            return Err(LoiApi::new(
                409,
                format!(
                    "Không thể xoá danh tính vì còn tài khoản provider đang trỏ tới: {}. Gỡ từng tài khoản trước.",
                    con.join(", ")
                ),
                Some("invalid_request_error"),
                Some("con_tai_khoan"),
            ));
        }
        let ho_so = lay_ho_so_hop_le(&ds[idx]);
        let giu_phien = ds[idx]
            .get("ho_so_do_nhan")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        ds.remove(idx);
        ghi_danh_tinh(&state.cau_hinh, &ds)?;
        (ho_so, giu_phien)
    };

    ghi_nhat_ky_dt(
        state,
        &phien,
        &format!("Xoá danh tính (id: {})", nhac_lai(&id, TRAN_TOKEN)),
        Some(&id),
        None,
    );
    let da_dong = if !ho_so.is_empty() && let Some(td) = state.module_rust.trinh_duyet() {
        match td.dong(&ho_so, giu_phien).await {
            Ok(()) => true,
            Err(_) => {
                tracing::warn!("không đóng được hồ sơ trình duyệt khi xoá danh tính");
                false
            }
        }
    } else {
        false
    };
    let mut ket_qua = json!({ "ok": true });
    if !ho_so.is_empty() && giu_phien {
        ket_qua["canh_bao"] = Value::String(
            "Đã xoá danh tính (chỉ gỡ gắn). Hồ sơ trình duyệt được GIỮ NGUYÊN \
             cả thư mục lẫn phiên đăng nhập vì workspace này có sẵn từ trước \
             khi «nhận» — kiểm tra trang Workspace nếu muốn tự xoá."
                .to_owned(),
        );
    } else if !ho_so.is_empty() && !da_dong {
        ket_qua["da_dong_ho_so"] = json!(false);
        ket_qua["ho_so"] = json!(ho_so);
        ket_qua["canh_bao"] = json!(
            "Đã xoá danh tính nhưng chưa đóng hồ sơ trình duyệt. Các tài khoản có thể \
             chưa đăng xuất — thử đóng lại hồ sơ tại trang Workspace."
        );
    } else if !ho_so.is_empty() {
        ket_qua["canh_bao"] = Value::String(
            "Đã xoá danh tính và đóng hồ sơ trình duyệt. Mọi tài khoản dùng chung \
             hồ sơ này coi như đã đăng xuất — kiểm tra lại từng tài khoản."
                .to_owned(),
        );
    }
    Ok(json_tra(ket_qua))
}

async fn gan(State(state): State<AppState>, req: Request) -> Response {
    tra_ve(gan_noi_bo(&state, req).await)
}

async fn gan_noi_bo(state: &AppState, req: Request) -> Result<Response, LoiApi> {
    let phien = xac_thuc_quan_tri(state, &req)?;
    let id = lay_id_tu_duong(req.uri().path(), Some("/gan"))?;
    let than = doc_than(state, req).await?;
    let module_id = chuoi_bat_buoc(&than, "module_id")?;
    kiem_module_id(module_id)?;
    kiem_module_da_cai(state, module_id)?;

    let cong_khai = {
        let _ghi = state.xac_thuc_web.khoa_ghi();
        let mut ds = doc_danh_tinh(&state.cau_hinh, state.bo_giai_ma.as_ref())?;
        let ra = {
            let Some(d) = ds
                .iter_mut()
                .find(|m| m.get("id").and_then(Value::as_str) == Some(id.as_str()))
            else {
                return Err(loi_khong_tim_thay());
            };
            if !d.get("gan").is_some_and(Value::is_array) {
                d.insert("gan".to_owned(), Value::Array(Vec::new()));
            }
            if let Some(arr) = d.get_mut("gan").and_then(Value::as_array_mut)
                && !arr.iter().any(|v| v.as_str() == Some(module_id))
            {
                arr.push(Value::String(module_id.to_owned()));
            }
            ban_ghi_cong_khai(d)
        };
        ghi_danh_tinh(&state.cau_hinh, &ds)?;
        ra
    };

    ghi_nhat_ky_dt(
        state,
        &phien,
        &format!(
            "Gắn danh tính (id: {}) vào module «{}»",
            nhac_lai(&id, TRAN_TOKEN),
            nhac_lai(module_id, TRAN_TOKEN)
        ),
        Some(&id),
        Some(module_id),
    );
    Ok(json_tra(json!({ "danh_tinh": cong_khai })))
}

async fn go(State(state): State<AppState>, req: Request) -> Response {
    tra_ve(go_noi_bo(&state, req).await)
}

async fn go_noi_bo(state: &AppState, req: Request) -> Result<Response, LoiApi> {
    let phien = xac_thuc_quan_tri(state, &req)?;
    let id = lay_id_tu_duong(req.uri().path(), Some("/go"))?;
    let than = doc_than(state, req).await?;
    let module_id = chuoi_bat_buoc(&than, "module_id")?;
    kiem_module_id(module_id)?;

    let cong_khai = {
        let _ghi = state.xac_thuc_web.khoa_ghi();
        let mut ds = doc_danh_tinh(&state.cau_hinh, state.bo_giai_ma.as_ref())?;
        let ra = {
            let Some(d) = ds
                .iter_mut()
                .find(|m| m.get("id").and_then(Value::as_str) == Some(id.as_str()))
            else {
                return Err(loi_khong_tim_thay());
            };
            let gan_ds = lay_gan_giu_thu_tu(d);
            if !gan_ds.iter().any(|m| m == module_id) {
                return Err(loi_khong_gan());
            }
            let moi: Vec<Value> = gan_ds
                .into_iter()
                .filter(|m| m != module_id)
                .map(Value::String)
                .collect();
            d.insert("gan".to_owned(), Value::Array(moi));
            ban_ghi_cong_khai(d)
        };
        ghi_danh_tinh(&state.cau_hinh, &ds)?;
        ra
    };

    ghi_nhat_ky_dt(
        state,
        &phien,
        &format!(
            "Gỡ danh tính (id: {}) khỏi module «{}»",
            nhac_lai(&id, TRAN_TOKEN),
            nhac_lai(module_id, TRAN_TOKEN)
        ),
        Some(&id),
        Some(module_id),
    );
    Ok(json_tra(json!({ "danh_tinh": cong_khai })))
}
