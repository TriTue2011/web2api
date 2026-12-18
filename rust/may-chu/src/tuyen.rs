//! Tuyến HTTP của máy chủ Rust thuần.
//!
//! Lý do mở không xác thực: CHỈ `/healthz` và `/health` được mở không cần khoá để phục vụ
//! kiểm tra sống/chết của container; hai tuyến này chỉ trả `{ "ok": true, "phien_ban": ... }`
//! và tuyệt đối không đọc kho bí mật hay cấu hình. Mọi tuyến `/v1/*`, `/api/*` và `*.dc.html`
//! đều bắt buộc xác thực Bearer theo nguyên tắc đóng-khi-lỗi.

use std::collections::BTreeSet;
use std::net::{IpAddr, SocketAddr};
use std::time::Duration;

use axum::body::to_bytes;
use axum::extract::{Request, State};
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode, header};
use axum::response::{IntoResponse, Json, Response};
use chon_model_rs::thuan::{
    KetQuaChonModel, KetQuaChonModule, chon_module_cho_model, chon_theo_model, kiem_kha_nang,
};
use chuan_hoa_chat_rs::thuan::chuan_hoa_chat_thuong;
use chuyen_tiep_thuan_rs::thuan::{che_khoa, lam_sach_content_type};
use loi_openai_thuan_rs::thuan::{TRAN_TOKEN, nhac_lai};
use serde_json::{Map, Value};

use crate::kho::{self, ThongTinSnapshot};
use crate::loi::LoiApi;
use crate::nha_cung_cap::PhanHoiChat;
use crate::ssrf::kiem_va_phan_giai_url;
use crate::xac_thuc::{
    DanhTinh, GiuChoDongThoi, LoaiNguoiGoi, khop_pham_vi, kiem_tra_pham_vi, xac_thuc_bearer,
};
use crate::{AppState, phien_ban};

const HEADER_HOP_BY_HOP_VA_CAM: &[&str] = &[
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

/// Tuyến kiểm tra sống không xác thực (không đọc kho bí mật).
pub async fn health() -> impl IntoResponse {
    Json(serde_json::json!({
        "ok": true,
        "phien_ban": phien_ban(),
    }))
}

fn xac_thuc_va_giu_cho(
    state: &AppState,
    headers: &HeaderMap,
) -> Result<(DanhTinh, GiuChoDongThoi), LoiApi> {
    let danh_tinh = xac_thuc_bearer(
        &state.cau_hinh,
        &state.kho_xac_thuc,
        state.bo_giai_ma.as_ref(),
        state.bo_bam.as_ref(),
        headers,
    )?;
    let khach_id = if danh_tinh.loai == LoaiNguoiGoi::Khach {
        Some(danh_tinh.id.as_str())
    } else {
        None
    };
    let giu = state.bo_dem_dong_thoi.giu_cho(khach_id)?;
    Ok((danh_tinh, giu))
}

fn tao_danh_sach_models(snap: &ThongTinSnapshot, danh_tinh: &DanhTinh) -> Vec<Value> {
    let mut data: Vec<Value> = Vec::new();

    for (mod_id, muc_list) in &snap.model_so {
        if !snap.dang_chay.contains(mod_id) {
            continue;
        }
        let tien_to = snap
            .catalog
            .get(mod_id)
            .map(|c| c.tien_to.as_str())
            .or_else(|| snap.tu_xa.get(mod_id).map(|t| t.tien_to.as_str()));
        let Some(tien_to) = tien_to else {
            continue;
        };

        let cai_dat = snap.model_cai_dat.get(mod_id);
        let tat: &[String] = cai_dat.map(|c| c.tat.as_slice()).unwrap_or(&[]);
        let mac_dinh_ids: BTreeSet<&str> = cai_dat
            .map(|c| c.mac_dinh.values().map(String::as_str).collect())
            .unwrap_or_default();
        let mod_kns = snap
            .kha_nang_module(mod_id)
            .map(|(c, _)| c)
            .unwrap_or_else(|| vec!["chat".to_string()]);

        for muc in muc_list {
            if !muc.con {
                continue;
            }
            let full_id = if muc.id.starts_with(&format!("{tien_to}/")) {
                muc.id.clone()
            } else {
                format!("{tien_to}/{}", muc.id)
            };
            if tat.iter().any(|t| t == &full_id || t == &muc.id) {
                continue;
            }
            let kns = muc.kha_nang.clone().unwrap_or_else(|| mod_kns.clone());
            let mut obj = Map::new();
            obj.insert("id".to_string(), Value::String(full_id.clone()));
            obj.insert("object".to_string(), Value::String("model".to_string()));
            obj.insert("created".to_string(), Value::Number(0_u64.into()));
            obj.insert("owned_by".to_string(), Value::String(mod_id.clone()));
            obj.insert(
                "kha_nang".to_string(),
                Value::Array(kns.into_iter().map(Value::String).collect()),
            );
            if let Some(ref nhan) = muc.nhan {
                obj.insert("nhan".to_string(), Value::String(nhan.clone()));
            }
            if mac_dinh_ids.contains(full_id.as_str()) {
                obj.insert("mac_dinh".to_string(), Value::Bool(true));
            }
            data.push(Value::Object(obj));
        }
    }

    // Bổ sung các mục combo hợp lệ từ `combo.json`
    for (ten, cb) in &snap.combos {
        let mut cac_kn: Vec<BTreeSet<String>> = Vec::new();
        for b in &cb.buoc {
            if !b.bat {
                continue;
            }
            if let Some(found) = data
                .iter()
                .find(|m| m.get("id").and_then(|v| v.as_str()) == Some(b.model.as_str()))
                && let Some(arr) = found.get("kha_nang").and_then(|v| v.as_array())
            {
                let set: BTreeSet<String> = arr
                    .iter()
                    .filter_map(|x| x.as_str().map(str::to_string))
                    .collect();
                cac_kn.push(set);
            }
        }
        let chung: Vec<String> = if let Some(first) = cac_kn.first() {
            let mut inter = first.clone();
            for s in &cac_kn[1..] {
                inter = inter.intersection(s).cloned().collect();
            }
            if inter.is_empty() {
                vec!["chat".to_string()]
            } else {
                inter.into_iter().collect()
            }
        } else {
            cb.kha_nang.clone()
        };

        let mut obj = Map::new();
        obj.insert("id".to_string(), Value::String(format!("combo/{ten}")));
        obj.insert("object".to_string(), Value::String("model".to_string()));
        obj.insert("created".to_string(), Value::Number(0_u64.into()));
        obj.insert("owned_by".to_string(), Value::String("combo".to_string()));
        obj.insert(
            "kha_nang".to_string(),
            Value::Array(chung.into_iter().map(Value::String).collect()),
        );
        data.push(Value::Object(obj));
    }

    if danh_tinh.loai == LoaiNguoiGoi::Khach {
        data.retain(|m| {
            let m_id = m.get("id").and_then(|v| v.as_str()).unwrap_or("");
            let tien_to = m_id.split('/').next().unwrap_or("");
            let mod_id = snap.tim_theo_tien_to(tien_to);
            let kns: Vec<&str> = m
                .get("kha_nang")
                .and_then(|v| v.as_array())
                .map(|arr| arr.iter().filter_map(|x| x.as_str()).collect())
                .filter(|v: &Vec<&str>| !v.is_empty())
                .unwrap_or_else(|| vec!["chat"]);
            kns.iter().any(|&kn| {
                danh_tinh
                    .pham_vi
                    .iter()
                    .any(|pv| khop_pham_vi(pv, kn, mod_id, Some(snap)))
            })
        });
    }

    data
}

/// Điều phối `GET /v1/models` (sai phương thức trả 405 kèm `Allow: GET`).
pub async fn v1_models_dispatch(State(state): State<AppState>, req: Request) -> Response {
    let (danh_tinh, _giu) = match xac_thuc_va_giu_cho(&state, req.headers()) {
        Ok(kq) => kq,
        Err(e) => return e.into_response(),
    };
    if *req.method() != Method::GET {
        return LoiApi::new(
            405,
            format!("{} /v1/models: đường này chỉ nhận GET", req.method()),
            None,
            Some("method_not_allowed"),
        )
        .voi_tieu_de("Allow", "GET")
        .into_response();
    }

    let mut snap = kho::nap_snapshot_va_model(&state.cau_hinh.data_dir);
    state.nha_cung_cap.gop_vao_snapshot(&mut snap);
    let data = tao_danh_sach_models(&snap, &danh_tinh);
    (
        StatusCode::OK,
        Json(serde_json::json!({
            "object": "list",
            "data": data,
        })),
    )
        .into_response()
}

fn kiem_tra_content_length(headers: &HeaderMap, tran_bytes: usize, tran_mb: f64) -> Result<(), LoiApi> {
    let Some(val) = headers.get(header::CONTENT_LENGTH) else {
        return Ok(());
    };
    let Ok(s_raw) = val.to_str() else {
        return Err(LoiApi::new(
            400,
            "Header Content-Length không hợp lệ",
            None,
            Some("invalid_content_length"),
        ));
    };
    let s = s_raw.trim();
    if s.is_empty() || !s.bytes().all(|b| b.is_ascii_digit()) {
        return Err(LoiApi::new(
            400,
            "Header Content-Length không hợp lệ",
            None,
            Some("invalid_content_length"),
        ));
    }
    let trimmed = s.trim_start_matches('0');
    let so_str = if trimmed.is_empty() { "0" } else { trimmed };
    let tran_str = tran_bytes.to_string();
    let vuot = so_str.len() > tran_str.len()
        || so_str
            .parse::<usize>()
            .ok()
            .is_none_or(|n| n > tran_bytes);
    if vuot {
        return Err(LoiApi::new(
            413,
            format!(
                "Thân yêu cầu vượt trần {tran_mb} MB (thân JSON; người vận hành đổi bằng WEB2API_THAN_TOI_DA_MB)"
            ),
            None,
            Some("request_too_large"),
        ));
    }
    Ok(())
}

async fn doc_phan_hoi_co_tran(
    mut resp: reqwest::Response,
    tran_bytes: usize,
    tran_mb: f64,
    ten_dich: &str,
) -> Result<Vec<u8>, LoiApi> {
    let mut buf = Vec::new();
    while let Some(khuc) = resp.chunk().await.map_err(|e| {
        if e.is_timeout() {
            LoiApi::new(
                504,
                format!("{ten_dich} không trả lời kịp: quá thời gian đọc"),
                Some("api_error"),
                Some("upstream_timeout"),
            )
        } else {
            LoiApi::new(
                502,
                format!("Lỗi đọc phản hồi từ {ten_dich}"),
                Some("api_error"),
                Some("upstream_error"),
            )
        }
    })? {
        if buf.len().saturating_add(khuc.len()) > tran_bytes {
            return Err(LoiApi::new(
                502,
                format!("{ten_dich}: phản hồi vượt trần {tran_mb} MB"),
                Some("api_error"),
                Some("upstream_too_large"),
            ));
        }
        buf.extend_from_slice(&khuc);
    }
    Ok(buf)
}

fn chuan_hoa_loi_thuong_nguon(
    ma: u16,
    noi_dung: &[u8],
    ten_dich: &str,
    chuoi_nhay_cam: &[String],
) -> LoiApi {
    let j: Option<Value> = serde_json::from_slice(noi_dung).ok().map(|v: Value| {
        if let Some(arr) = v.as_array()
            && let Some(first) = arr.first()
            && first.is_object()
        {
            return first.clone();
        }
        v
    });

    let loi_val = j.as_ref().and_then(|v| v.get("error"));
    let mut code_str: Option<String> = None;
    let tin_tho = if let Some(obj) = loi_val.and_then(|v| v.as_object()) {
        if let Some(c) = obj
            .get("status")
            .or_else(|| obj.get("code"))
            .and_then(|v| v.as_str())
        {
            code_str = Some(c.to_string());
        }
        obj.get("message")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string()
    } else if let Some(s) = loi_val.and_then(|v| v.as_str()) {
        s.to_string()
    } else {
        let txt = String::from_utf8_lossy(noi_dung);
        txt.trim().chars().take(500).collect()
    };

    let tin_goc = if tin_tho.trim().is_empty() {
        format!("{ten_dich} trả HTTP {ma}")
    } else {
        tin_tho
    };
    let refs: Vec<&str> = chuoi_nhay_cam.iter().map(String::as_str).collect();
    let tin_sach = che_khoa(&tin_goc, &refs);
    LoiApi::new(ma, tin_sach, None, code_str.as_deref())
}

/// Điều phối `POST /v1/chat/completions` (sai phương thức trả 405 kèm `Allow: POST`).
pub async fn v1_chat_dispatch(State(state): State<AppState>, req: Request) -> Response {
    let (danh_tinh, _giu) = match xac_thuc_va_giu_cho(&state, req.headers()) {
        Ok(kq) => kq,
        Err(e) => return e.into_response(),
    };
    if *req.method() != Method::POST {
        return LoiApi::new(
            405,
            format!(
                "{} /v1/chat/completions: đường này chỉ nhận POST",
                req.method()
            ),
            None,
            Some("method_not_allowed"),
        )
        .voi_tieu_de("Allow", "POST")
        .into_response();
    }

    let mut snap = kho::nap_snapshot_va_model(&state.cau_hinh.data_dir);
    state.nha_cung_cap.gop_vao_snapshot(&mut snap);
    if let Err(e) = kiem_tra_pham_vi(&danh_tinh, &["chat"], None, Some(&snap)) {
        return e.into_response();
    }

    let tran_bytes = state.cau_hinh.than_toi_da_bytes();
    if let Err(e) = kiem_tra_content_length(req.headers(), tran_bytes, state.cau_hinh.than_toi_da_mb) {
        return e.into_response();
    }

    let body_bytes = match to_bytes(req.into_body(), tran_bytes).await {
        Ok(b) => b,
        Err(_) => {
            return LoiApi::new(
                413,
                format!(
                    "Thân yêu cầu vượt trần {} MB (thân JSON; người vận hành đổi bằng WEB2API_THAN_TOI_DA_MB)",
                    state.cau_hinh.than_toi_da_mb
                ),
                None,
                Some("request_too_large"),
            )
            .into_response();
        }
    };

    let mut than: Value = match serde_json::from_slice(&body_bytes) {
        Ok(v) => v,
        Err(_) => {
            return LoiApi::new(
                400,
                "Thân yêu cầu không phải JSON hợp lệ",
                None,
                Some("invalid_request"),
            )
            .into_response();
        }
    };
    if !than.is_object() {
        return LoiApi::new(
            400,
            "Thân yêu cầu phải là đối tượng JSON",
            None,
            Some("invalid_request"),
        )
        .into_response();
    }

    let stream = match than.get("stream") {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(_) => {
            return LoiApi::new(
                400,
                "Trường «stream» phải là true hoặc false",
                None,
                Some("invalid_value"),
            )
            .into_response();
        }
    };

    let snap_rs = snap.thanh_snapshot_chon_model();
    let model_opt = than.get("model").and_then(|v| v.as_str()).map(str::to_string);
    let mut kq = chon_theo_model(&snap_rs, model_opt.as_deref(), None, &[]);
    if let KetQuaChonModel::CanCombo { ref ten, .. } = kq {
        let ton_tai = snap.combos.contains_key(ten);
        kq = chon_theo_model(&snap_rs, model_opt.as_deref(), Some(ton_tai), &[]);
    }

    let la_ncc_dung_san = matches!(
        &kq,
        KetQuaChonModel::Module { id, .. } if state.nha_cung_cap.tim(id).is_some()
    );
    if stream && !la_ncc_dung_san {
        return LoiApi::new(
            501,
            "Truyền dòng SSE cho /v1/chat/completions chưa hỗ trợ trên máy chủ Rust.",
            Some("api_error"),
            Some("not_yet_ported"),
        )
        .into_response();
    }

    let (id, tien_to) = match kq {
        KetQuaChonModel::Module { id, tien_to, .. } => (id, tien_to),
        KetQuaChonModel::Combo { .. } => {
            return LoiApi::new(
                501,
                "Định tuyến combo chưa chuyển sang máy chủ Rust.",
                Some("api_error"),
                Some("not_yet_ported"),
            )
            .into_response();
        }
        KetQuaChonModel::Loi {
            ma,
            code,
            thong_diep,
            ..
        } => return LoiApi::new(ma, thong_diep, None, Some(code)).into_response(),
        KetQuaChonModel::CanCombo { .. } => {
            return LoiApi::new(
                500,
                "Lỗi nội bộ phân giải combo.",
                Some("server_error"),
                Some("internal_error"),
            )
            .into_response();
        }
    };

    if let Some(cd) = snap.model_cai_dat.get(&id)
        && !cd.tat.is_empty()
        && let Some(ref model_str) = model_opt
        && let KetQuaChonModule::Loi {
            ma,
            code,
            thong_diep,
        } = chon_module_cho_model(&snap_rs, model_str, &cd.tat)
    {
        return LoiApi::new(ma, thong_diep, None, Some(code)).into_response();
    }

    if let Err(e) = kiem_tra_pham_vi(&danh_tinh, &["chat"], Some(&id), Some(&snap)) {
        return e.into_response();
    }

    if let Some((cung_cap, _)) = snap.kha_nang_module(&id) {
        let co_refs: Vec<&str> = cung_cap.iter().map(String::as_str).collect();
        if let Err((ma, code, thong_diep)) = kiem_kha_nang(&co_refs, &id, "trò chuyện", &["chat"])
        {
            return LoiApi::new(ma, thong_diep, None, Some(code)).into_response();
        }
    }

    if let Some(ncc) = state.nha_cung_cap.tim(&id) {
        return match ncc.chat(&than, stream).await {
            Ok(PhanHoiChat::Json(raw)) => {
                let than_chuan = chuan_hoa_chat_thuong(&raw);
                let mut resp = (StatusCode::OK, than_chuan).into_response();
                resp.headers_mut().insert(
                    header::CONTENT_TYPE,
                    HeaderValue::from_static("application/json"),
                );
                resp
            }
            Ok(PhanHoiChat::Sse(khucs)) => {
                let mut than_sse = Vec::new();
                for k in khucs {
                    than_sse.extend_from_slice(&k);
                }
                let mut resp = (StatusCode::OK, than_sse).into_response();
                let headers = resp.headers_mut();
                headers.insert(
                    header::CONTENT_TYPE,
                    HeaderValue::from_static("text/event-stream; charset=utf-8"),
                );
                headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-cache"));
                headers.insert("x-accel-buffering", HeaderValue::from_static("no"));
                resp
            }
            Err(e) => e.into_response(),
        };
    }

    let Some(tx) = snap.tu_xa.get(&id) else {
        return LoiApi::new(
            501,
            format!("Module cục bộ «{id}» chạy mã Python chưa hỗ trợ trực tiếp trên máy chủ Rust."),
            Some("api_error"),
            Some("not_yet_ported"),
        )
        .into_response();
    };

    if !tx.bat {
        return LoiApi::new(
            503,
            "Module đang tắt",
            Some("server_error"),
            Some("module_disabled"),
        )
        .into_response();
    }

    let bi_mat = match kho::doc_bi_mat_tu_xa(&state.cau_hinh, &id, state.bo_giai_ma.as_ref()) {
        Ok(bm) => bm,
        Err(e) => {
            tracing::warn!(module = %id, loi = %e, "Không đọc được bí mật module từ xa");
            return LoiApi::new(
                503,
                "Không đọc được cấu hình bí mật của module từ xa.",
                Some("server_error"),
                Some("secret_store_unreadable"),
            )
            .into_response();
        }
    };

    let (parsed_url, host, port, resolved_ip) =
        match kiem_va_phan_giai_url(&tx.base_url, state.cau_hinh.cho_phep_loopback).await {
            Ok(kq_url) => kq_url,
            Err(e) => {
                tracing::warn!(module = %id, loi = %e, "Chặn SSRF khi chuyển tiếp tới module từ xa");
                return LoiApi::new(
                    502,
                    format!("{}: đích trỏ vào dải bị chặn lúc kết nối", tx.ten),
                    Some("api_error"),
                    Some("ssrf_blocked"),
                )
                .into_response();
            }
        };

    // Bỏ tiền tố `<tien_to>/` trong `model`, giữ nguyên mọi trường lạ (như `thought_signature`).
    if let Some(ref tt) = tien_to
        && let Some(obj) = than.as_object_mut()
        && let Some(m_val) = obj.get("model").and_then(|v| v.as_str()).map(str::to_string)
    {
        let prefix = format!("{tt}/");
        if let Some(stripped) = m_val.strip_prefix(&prefix) {
            obj.insert("model".to_string(), Value::String(stripped.to_string()));
        }
    }

    let target_url = format!(
        "{}/chat/completions",
        parsed_url.as_str().trim_end_matches('/')
    );
    let timeout_dur = Duration::from_secs(state.cau_hinh.phan_hoi_toi_da_giay);

    let client = if host.parse::<IpAddr>().is_ok() {
        state.http_client.clone()
    } else {
        match reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(Duration::from_secs(10))
            .timeout(timeout_dur)
            .resolve(&host, SocketAddr::new(resolved_ip, port))
            .build()
        {
            Ok(c) => c,
            Err(_) => {
                return LoiApi::new(
                    502,
                    format!("Không khởi tạo được kết nối tới {}", tx.ten),
                    Some("api_error"),
                    Some("upstream_unreachable"),
                )
                .into_response();
            }
        }
    };

    let mut req_builder = client.post(&target_url).timeout(timeout_dur).json(&than);
    let mut chuoi_nhay_cam: Vec<String> = Vec::new();
    if let Some(ref key) = bi_mat.api_key {
        req_builder = req_builder.header("Authorization", format!("Bearer {key}"));
        chuoi_nhay_cam.push(key.clone());
    }
    for (k, v) in &bi_mat.header_them {
        let lower = k.to_ascii_lowercase();
        if HEADER_HOP_BY_HOP_VA_CAM.contains(&lower.as_str()) {
            continue;
        }
        if lower == "authorization" && bi_mat.api_key.is_some() {
            continue;
        }
        if v.bytes().any(|b| b < 0x20 || b == 0x7f) {
            continue;
        }
        req_builder = req_builder.header(k.as_str(), v.as_str());
        if !v.is_empty() {
            chuoi_nhay_cam.push(v.clone());
        }
    }

    let kq_gui = tokio::time::timeout(timeout_dur, async {
        let resp = req_builder.send().await.map_err(|e| {
            if e.is_timeout() {
                LoiApi::new(
                    504,
                    format!("{} không trả lời kịp", tx.ten),
                    Some("api_error"),
                    Some("timeout"),
                )
            } else {
                LoiApi::new(
                    502,
                    format!("Không kết nối được {}", tx.ten),
                    Some("api_error"),
                    Some("upstream_unreachable"),
                )
            }
        })?;
        let status = resp.status().as_u16();
        let ct_goc = resp
            .headers()
            .get("content-type")
            .and_then(|v| v.to_str().ok())
            .unwrap_or("application/json")
            .split(';')
            .next()
            .unwrap_or("application/json")
            .trim()
            .to_string();
        let bytes = doc_phan_hoi_co_tran(
            resp,
            state.cau_hinh.phan_hoi_toi_da_bytes(),
            state.cau_hinh.phan_hoi_toi_da_mb,
            &tx.ten,
        )
        .await?;
        Ok::<(u16, String, Vec<u8>), LoiApi>((status, ct_goc, bytes))
    })
    .await;

    let (status, ct_goc, raw_bytes) = match kq_gui {
        Ok(Ok(v)) => v,
        Ok(Err(e)) => return e.into_response(),
        Err(_) => {
            return LoiApi::new(
                504,
                format!("{} không trả lời kịp: quá thời gian đọc", tx.ten),
                Some("api_error"),
                Some("upstream_timeout"),
            )
            .into_response();
        }
    };

    if status == 200 {
        let ct_sach = lam_sach_content_type(&ct_goc);
        let than_chuan = chuan_hoa_chat_thuong(&raw_bytes);
        let mut resp = (StatusCode::OK, than_chuan).into_response();
        if let Ok(hv) = HeaderValue::from_str(&ct_sach) {
            resp.headers_mut().insert(header::CONTENT_TYPE, hv);
        }
        return resp;
    }

    chuan_hoa_loi_thuong_nguon(status, &raw_bytes, &tx.ten, &chuoi_nhay_cam).into_response()
}

/// Catch-all cho các đường `/v1` lạ hoặc sai phương thức.
pub async fn v1_khong_co(State(state): State<AppState>, req: Request) -> Response {
    if let Err(e) = xac_thuc_va_giu_cho(&state, req.headers()) {
        return e.into_response();
    }
    let path = req.uri().path();
    let trimmed = path.trim_end_matches('/');
    let sach = nhac_lai(path, TRAN_TOKEN);
    if trimmed == "/v1/models" {
        return LoiApi::new(
            405,
            format!("{} {sach}: đường này chỉ nhận GET", req.method()),
            None,
            Some("method_not_allowed"),
        )
        .voi_tieu_de("Allow", "GET")
        .into_response();
    }
    if trimmed == "/v1/chat/completions" {
        return LoiApi::new(
            405,
            format!("{} {sach}: đường này chỉ nhận POST", req.method()),
            None,
            Some("method_not_allowed"),
        )
        .voi_tieu_de("Allow", "POST")
        .into_response();
    }
    LoiApi::new(
        404,
        format!(
            "web2api không có đường {} {sach} (chưa hỗ trợ). Danh sách model: GET /v1/models.",
            req.method()
        ),
        Some("invalid_request_error"),
        Some("unknown_endpoint"),
    )
    .into_response()
}

fn kiem_tra_quyen_quan_tri(state: &AppState, headers: &HeaderMap) -> Result<(), LoiApi> {
    let danh_tinh = xac_thuc_bearer(
        &state.cau_hinh,
        &state.kho_xac_thuc,
        state.bo_giai_ma.as_ref(),
        state.bo_bam.as_ref(),
        headers,
    )?;
    if danh_tinh.loai != LoaiNguoiGoi::QuanTri {
        return Err(LoiApi::cam_truy_cap());
    }
    Ok(())
}

/// Tuyến `/api/*` quản trị: thiếu khoá → 401; khoá khách → 403 `forbidden`; quản trị → 501 `not_yet_ported`.
pub async fn api_quan_tri(State(state): State<AppState>, req: Request) -> Response {
    match kiem_tra_quyen_quan_tri(&state, req.headers()) {
        Ok(()) => LoiApi::new(
            501,
            "Đường quản trị /api/* chưa chuyển sang máy chủ Rust.",
            Some("api_error"),
            Some("not_yet_ported"),
        )
        .into_response(),
        Err(e) => e.into_response(),
    }
}

/// Các đường ngoài `/v1` và `/api`: chặn `.dc.html` đối với khoá khách (403) / chưa xác thực (401).
pub async fn duong_ngoai_v1(State(state): State<AppState>, req: Request) -> Response {
    let path = req.uri().path();
    if path.ends_with(".dc.html") {
        return match kiem_tra_quyen_quan_tri(&state, req.headers()) {
            Ok(()) => LoiApi::new(
                501,
                "Trang quản trị giao diện chưa chuyển sang máy chủ Rust.",
                Some("api_error"),
                Some("not_yet_ported"),
            )
            .into_response(),
            Err(e) => e.into_response(),
        };
    }
    let sach = nhac_lai(path, TRAN_TOKEN);
    LoiApi::new(
        404,
        format!("Không tìm thấy đường {sach}."),
        Some("not_found_error"),
        Some("not_found"),
    )
    .into_response()
}
