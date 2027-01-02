//! Tuyến HTTP của máy chủ Rust thuần.
//!
//! Lý do mở không xác thực: CHỈ `/healthz` và `/health` (không kèm `chi_tiet=1`/`chi_tiet=true`)
//! được mở không cần khoá để phục vụ kiểm tra sống/chết của container; phản hồi công khai chỉ trả
//! `{ "ok": true, "phien_ban": ... }` và tuyệt đối không đọc kho bí mật hay cấu hình. Riêng
//! `/health?chi_tiet=1` (hoặc `true`) bắt buộc xác thực khoá quản trị trước khi trả trạng thái
//! nhà cung cấp. Mọi tuyến `/v1/*`, `/api/*` và `*.dc.html` đều bắt buộc xác thực Bearer theo
//! nguyên tắc đóng-khi-lỗi.

use std::collections::BTreeSet;
use std::net::{IpAddr, SocketAddr};
use std::time::Duration;

use axum::body::{Body, to_bytes};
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

use crate::chuyen_tiep_openai::luong_sse;
use crate::kho::{self, ThongTinSnapshot};
use crate::loi::LoiApi;
use crate::nha_cung_cap::{KetQuaLuong, LuongByte, PhanHoiChat};
use crate::sach_dau_ra::YeuCau;
use crate::ssrf::{kiem_va_phan_giai_url, la_ip_cong_khai_hop_le};
use crate::xac_thuc::{
    DanhTinh, GiuChoDongThoi, LoaiNguoiGoi, khop_pham_vi, kiem_tra_pham_vi,
};
use crate::{AppState, phien_ban};

#[doc(hidden)]
pub use crate::tep_dinh_kem::{LENH_DOC_TEP, doc_tep_con};

/// Chat nhận 200; chỉ các đường tạo kết quả đầy đủ đã biết mới giữ nguyên 201, 2xx khác là lỗi cổng.
fn ma_phan_hoi_tu_xa(ma: u16, duong: &str, luong: bool, la_sse: bool) -> Result<u16, LoiApi> {
    match ma {
        200 if !la_sse || luong => Ok(200),
        201 if !la_sse && duong == "chat/completions" => Ok(200),
        201 if !la_sse && matches!(duong, "audio/transcriptions" | "images/generations" | "images/edits" | "videos") => Ok(201),
        200..=299 => Err(LoiApi::new(502, "Module từ xa trả phản hồi không hợp lệ.", Some("api_error"), Some("upstream_error"))),
        _ => Ok(ma),
    }
}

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

/// Tuyến kiểm tra sống không xác thực (riêng `chi_tiet=1`/`true` bắt buộc khoá quản trị).
pub async fn health(State(state): State<AppState>, req: Request) -> Response {
    let co_chi_tiet = req
        .uri()
        .query()
        .unwrap_or("")
        .split('&')
        .any(|cap| matches!(cap, "chi_tiet=1" | "chi_tiet=true"));

    if !co_chi_tiet {
        return (
            StatusCode::OK,
            Json(serde_json::json!({
                "ok": true,
                "phien_ban": phien_ban(),
            })),
        )
            .into_response();
    }

    if let Err(e) = crate::xac_thuc_web::can_quan_tri(&state, &req) {
        return e.voi_tieu_de("Cache-Control", "no-store").into_response();
    }

    let mut resp = (
        StatusCode::OK,
        Json(serde_json::json!({
            "ok": true,
            "phien_ban": phien_ban(),
            "nha_cung_cap": state.nha_cung_cap.trang_thai_tat_ca(),
        })),
    )
        .into_response();
    resp.headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    resp
}

/// Xác thực cho `/v1/*`: khoá Bearer HOẶC phiên quản trị (hợp đồng Python: «đòi khoá/phiên quản trị»).
/// Giao diện web chỉ gửi cookie phiên, không có khoá; trước đây đường này chỉ nhận Bearer nên Studio gọi
/// `/v1/models` bị 401 `invalid_api_key`, `khung.js` hiểu là phiên hết hạn và đá về Đăng nhập — vòng lặp nháy.
pub(crate) fn xac_thuc_va_giu_cho(
    state: &AppState,
    req: &Request,
) -> Result<(DanhTinh, GiuChoDongThoi), LoiApi> {
    let (danh_tinh, _phien, giu) = crate::xac_thuc_web::xac_thuc_v1(state, req)?;
    Ok((danh_tinh, giu))
}

pub(crate) fn tao_danh_sach_models(snap: &ThongTinSnapshot, danh_tinh: &DanhTinh) -> Vec<Value> {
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
        let mut da_gom: BTreeSet<String> = BTreeSet::new();

        for muc in muc_list {
            if !muc.con {
                continue;
            }
            // Module từ xa: sổ ghi id gốc của nhà cung cấp, id gốc có thể tự mang cùng tiền tố; luôn thêm một lớp như `api_modules`.
            let full_id = if snap.catalog.contains_key(mod_id) && muc.id.starts_with(&format!("{tien_to}/")) {
                muc.id.clone()
            } else {
                format!("{tien_to}/{}", muc.id)
            };
            // Nhận nhóm trên mã nguồn như trong sổ: mã nguồn có thể tự mang
            // tiền tố («thu/m-low»), dùng mã đã ghép «thu/thu/m-low» thì hai
            // bên lệch một lớp tiền tố và không nhận ra nhóm.
            if let Some((goc, cac_muc)) =
                crate::kho::nhom_muc(muc_list, &format!("{tien_to}/"), &muc.id)
            {
                let goc_day = if goc.starts_with(&format!("{tien_to}/")) {
                    goc.to_string()
                } else {
                    format!("{tien_to}/{goc}")
                };
                if !da_gom.insert(goc_day.clone()) {
                    continue;
                }
                let goc_ngan = goc_day.strip_prefix(&format!("{tien_to}/")).unwrap_or(&goc_day);
                let tat_goc = tat.iter().any(|t| t == &goc_day || t == goc_ngan);
                let tat_het = cac_muc.iter().all(|m| {
                    tat.iter().any(|t| t == &format!("{goc_day}-{m}") || t == &format!("{goc_ngan}-{m}"))
                });
                if tat_goc || tat_het {
                    continue;
                }
                let Some((muc_chon, muc_day)) =
                    crate::kho::muc_dang_chon(muc_list, tien_to, &goc_day, cai_dat)
                else {
                    continue;
                };
                let kns = muc_day.kha_nang.clone().unwrap_or_else(|| mod_kns.clone());
                let mut obj = Map::new();
                obj.insert("id".to_string(), Value::String(goc_day.clone()));
                obj.insert("object".to_string(), Value::String("model".to_string()));
                obj.insert("created".to_string(), Value::Number(0_u64.into()));
                obj.insert("owned_by".to_string(), Value::String(mod_id.clone()));
                obj.insert(
                    "kha_nang".to_string(),
                    Value::Array(kns.into_iter().map(Value::String).collect()),
                );
                if let Some(ref nhan) = muc_day.nhan {
                    obj.insert(
                        "nhan".to_string(),
                        Value::String(crate::kho::bo_nhan_muc(nhan, muc_chon)),
                    );
                }
                if mac_dinh_ids.contains(goc_day.as_str())
                    || cac_muc.iter().any(|m| mac_dinh_ids.contains(format!("{goc_day}-{m}").as_str()))
                {
                    obj.insert("mac_dinh".to_string(), Value::Bool(true));
                }
                data.push(Value::Object(obj));
                continue;
            }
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
            if !muc.muc.is_empty() {
                obj.insert("muc".to_string(), Value::from(muc.muc.clone()));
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
            // Khớp chính xác trước: model thật «thu/m» không được che model
            // riêng «thu/m-high» khi bước combo ghi đúng mã sau.
            let found = data
                .iter()
                .find(|m| m.get("id").and_then(|v| v.as_str()) == Some(b.model.as_str()))
                .or_else(|| {
                    data.iter().find(|m| {
                        let Some(id) = m.get("id").and_then(|v| v.as_str()) else {
                            return false;
                        };
                        b.model
                            .strip_prefix(id)
                            .and_then(|duoi| duoi.strip_prefix('-'))
                            .is_some_and(|muc| {
                                ["low", "medium", "high", "xhigh"].contains(&muc)
                            })
                    })
                });
            if let Some(found) = found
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
        if cb.nhom.is_some() {
            obj.insert("nhom_code".to_string(), Value::Bool(true));
        }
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

/// Lỗi của bộ chọn model, đúng phần người gọi được biết. Câu gốc kể tiền tố của MỌI module đang chạy và cách cấu hình module chưa có
/// khoá: hợp với quản trị, còn khách thì từ đó biết trong nhà cài gì. Khách nhận câu dựng lại từ đúng những module `/v1/models` cho họ thấy.
pub(crate) fn loi_chon_model(snap: &ThongTinSnapshot, danh_tinh: &DanhTinh, model: Option<&str>, ma: u16, code: &'static str, thong_diep: String) -> LoiApi {
    let goc = (ma, code, thong_diep);
    let (ma, code, thong_diep) = if danh_tinh.loai == LoaiNguoiGoi::Khach {
        let ds = tao_danh_sach_models(snap, danh_tinh);
        let thay: BTreeSet<&str> = ds.iter().filter_map(|m| m["owned_by"].as_str()).collect();
        let mut hep = snap.thanh_snapshot_chon_model();
        hep.catalog.retain(|m| thay.contains(m.id.as_str()));
        hep.tu_xa.retain(|m| thay.contains(m.id.as_str()));
        hep.dang_chay.retain(|m| thay.contains(m.as_str()));
        match chon_theo_model(&hep, model, Some(false), &[]) {
            KetQuaChonModel::Loi { ma, code, thong_diep, .. } => (ma, code, thong_diep),
            // Model có thật nhưng không thuộc phần khách được dùng: câu gốc kể tên module của nhà nên không đưa ra.
            _ => (goc.0, goc.1, "Khoá này không gọi được model đó; xem các model được dùng ở /v1/models.".to_owned()),
        }
    } else {
        goc
    };
    LoiApi::new(ma, thong_diep, None, Some(code))
}

/// Điều phối `GET /v1/models` (sai phương thức trả 405 kèm `Allow: GET`).
pub async fn v1_models_dispatch(State(state): State<AppState>, req: Request) -> Response {
    let (danh_tinh, _giu) = match xac_thuc_va_giu_cho(&state, &req) {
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
    let mut data = tao_danh_sach_models(&snap, &danh_tinh);
    // Cờ «trong nhà» tính tươi theo địa chỉ thật của máy, chỉ cho quản trị; mục khác không có trường này.
    if danh_tinh.loai == LoaiNguoiGoi::QuanTri {
        for may in snap.tu_xa.values() {
            if !crate::v1_model_module::may_trong_nha(may).await {
                continue;
            }
            let tien_to = format!("{}/", may.tien_to);
            for muc in data.iter_mut().filter(|m| m["id"].as_str().is_some_and(|id| id.starts_with(&tien_to))) {
                muc["trong_nha"] = Value::Bool(true);
            }
        }
    }
    (
        StatusCode::OK,
        Json(serde_json::json!({
            "object": "list",
            "data": data,
        })),
    )
        .into_response()
}

pub(crate) fn kiem_tra_content_length(headers: &HeaderMap, tran_bytes: usize, tran_mb: f64) -> Result<(), LoiApi> {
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

pub(crate) async fn doc_phan_hoi_co_tran(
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

pub(crate) fn chuan_hoa_loi_thuong_nguon(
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

fn dat_tieu_de_sse(resp: &mut Response) {
    let headers = resp.headers_mut();
    headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("text/event-stream; charset=utf-8"),
    );
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-cache"));
    headers.insert("x-accel-buffering", HeaderValue::from_static("no"));
}

/// Trả luồng SSE từng khúc, chen `: keep-alive` khi nguồn im quá `nhip` để proxy ở giữa không cắt. Chỗ đồng thời
/// `giu` sống CÙNG luồng: khách đang nhận chữ vẫn tính là một lượt đang chạy; khách ngắt thì thân bị huỷ, kết nối tới
/// nguồn đóng và chỗ được trả lại. Nơi gọi tự giữ chỗ (việc chạy tiếp sau khi khách ngắt) thì đưa `()`.
pub(crate) fn phan_hoi_luong<G: Send + 'static>(luong: LuongByte, giu: G, nhip: Duration) -> Response {
    let luong = futures_util::stream::unfold((luong, giu), move |(mut luong, giu)| async move {
        let khuc = match tokio::time::timeout(nhip, futures_util::StreamExt::next(&mut luong)).await {
            Ok(khuc) => khuc?,
            Err(_) => Ok(axum::body::Bytes::from_static(b": keep-alive\n\n")),
        };
        Some((khuc, (luong, giu)))
    });
    let mut resp = Response::new(Body::from_stream(luong));
    dat_tieu_de_sse(&mut resp);
    resp
}

fn phan_hoi_chat(ph: PhanHoiChat) -> Response {
    match ph {
        PhanHoiChat::Json(raw) => {
            let mut resp = (StatusCode::OK, chuan_hoa_chat_thuong(&raw)).into_response();
            resp.headers_mut().insert(
                header::CONTENT_TYPE,
                HeaderValue::from_static("application/json"),
            );
            resp
        }
        PhanHoiChat::Sse(khucs) => {
            let mut resp = (StatusCode::OK, khucs.concat()).into_response();
            dat_tieu_de_sse(&mut resp);
            resp
        }
    }
}

/// Một yêu cầu `/v1` thân JSON đã qua các cổng chung.
pub(crate) struct YeuCauJson {
    pub danh_tinh: DanhTinh,
    pub giu: GiuChoDongThoi,
    pub snap: ThongTinSnapshot,
    pub headers: HeaderMap,
    pub than: Value,
}

/// Cổng chung của các đường `/v1` thân JSON: 401 → 405 → phạm vi 403 → trần thân 413 → JSON đối tượng 400.
pub(crate) async fn doc_yeu_cau_json(
    state: &AppState,
    req: Request,
    duong: &str,
    pham_vi: &[&str],
) -> Result<YeuCauJson, LoiApi> {
    let (danh_tinh, giu) = xac_thuc_va_giu_cho(state, &req)?;
    if *req.method() != Method::POST {
        return Err(LoiApi::new(
            405,
            format!("{} {duong}: đường này chỉ nhận POST", req.method()),
            None,
            Some("method_not_allowed"),
        )
        .voi_tieu_de("Allow", "POST"));
    }

    let mut snap = kho::nap_snapshot_va_model(&state.cau_hinh.data_dir);
    state.nha_cung_cap.gop_vao_snapshot(&mut snap);
    kiem_tra_pham_vi(&danh_tinh, pham_vi, None, Some(&snap))?;

    let tran_bytes = state.cau_hinh.than_toi_da_bytes();
    kiem_tra_content_length(req.headers(), tran_bytes, state.cau_hinh.than_toi_da_mb)?;
    let headers = req.headers().clone();
    let Ok(body_bytes) = to_bytes(req.into_body(), tran_bytes).await else {
        return Err(LoiApi::new(
            413,
            format!(
                "Thân yêu cầu vượt trần {} MB (thân JSON; người vận hành đổi bằng WEB2API_THAN_TOI_DA_MB)",
                state.cau_hinh.than_toi_da_mb
            ),
            None,
            Some("request_too_large"),
        ));
    };
    let loi_than = |tin: &str| LoiApi::new(400, tin, None, Some("invalid_request"));
    let than: Value =
        serde_json::from_slice(&body_bytes).map_err(|_| loi_than("Thân yêu cầu không phải JSON hợp lệ"))?;
    if !than.is_object() {
        return Err(loi_than("Thân yêu cầu phải là đối tượng JSON"));
    }
    Ok(YeuCauJson { danh_tinh, giu, snap, headers, than })
}

/// Điều phối `POST /v1/chat/completions` (sai phương thức trả 405 kèm `Allow: POST`).
pub async fn v1_chat_dispatch(State(state): State<AppState>, req: Request) -> Response {
    match doc_yeu_cau_json(&state, req, "/v1/chat/completions", &["chat"]).await {
        Ok(yc) => chay_chat(&state, yc).await,
        Err(e) => e.into_response(),
    }
}

/// Chạy một lượt chat đã qua cổng chung (dùng bởi `/v1/chat/completions` và `/v1/responses`).
pub(crate) async fn chay_chat(state: &AppState, yc: YeuCauJson) -> Response {
    let YeuCauJson { danh_tinh, giu, snap, headers: req_headers, than } = yc;
    let nhip = Duration::from_secs_f64(state.cau_hinh.sse_giu_giay);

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

    // Trợ lý nhà: quản trị gọi mã `tro-ly/nha`, hoặc phiên web quản trị chọn model trong nhà với tin cuối chỉ có chữ.
    // Đứng TRƯỚC bước đổi tệp thành chữ: chữ trong tệp của người khác mà nhập vào lời chủ nhà thì thành lệnh điều khiển nhà. Còn là
    // khối tệp thì model này từ chối, câu kèm ảnh/tệp chọn model trong nhà thì đi thẳng vào model đó.
    if let Some((m, model)) = crate::v1_model_module::tim(state, &snap, &danh_tinh, &than).await {
        return crate::v1_model_module::tra_loi(m, &model, &danh_tinh, &than, stream, giu, nhip).await;
    }
    // Nhóm Phụ: mã nội bộ, không có trong sổ combo nên bước chọn model bên dưới không biết. `chay_combo` tự chặn người ngoài bằng 404.
    if let Some(ten) = than["model"].as_str().and_then(|m| m.strip_prefix("combo/")).filter(|m| m.ends_with("#phu")).map(str::to_string) {
        return crate::quan_tri::combo::chay_combo(state, &snap, &danh_tinh, &req_headers, than, stream, &ten, crate::quan_tri::combo::CHAT).await;
    }
    let mut than = match crate::tep_dinh_kem::doi_thanh_chu(than).await {
        Ok(t) => t,
        Err(e) => return e.into_response(),
    };

    snap.doi_model_trong_than(&mut than);
    let snap_rs = snap.thanh_snapshot_chon_model();
    let model_opt = than.get("model").and_then(|v| v.as_str()).map(str::to_string);
    let mut kq = chon_theo_model(&snap_rs, model_opt.as_deref(), None, &[]);
    if let KetQuaChonModel::CanCombo { ref ten, .. } = kq {
        let ton_tai = snap.combos.contains_key(ten);
        kq = chon_theo_model(&snap_rs, model_opt.as_deref(), Some(ton_tai), &[]);
    }

    let (id, tien_to) = match kq {
        KetQuaChonModel::Module { id, tien_to, .. } => (id, tien_to),
        KetQuaChonModel::Combo { ten, .. } => {
            if crate::quan_tri::combo_code::nen_chay(&snap, &danh_tinh, &than, &ten) {
                return crate::quan_tri::combo_code::chay(state, YeuCauJson { danh_tinh, giu, snap, headers: req_headers, than }, stream, ten, nhip).await;
            }
            return crate::quan_tri::combo::chay_combo(
                state,
                &snap,
                &danh_tinh,
                &req_headers,
                than,
                stream,
                &ten,
                crate::quan_tri::combo::CHAT,
            )
            .await;
        }
        KetQuaChonModel::Loi {
            ma,
            code,
            thong_diep,
            ..
        } => return loi_chon_model(&snap, &danh_tinh, model_opt.as_deref(), ma, code, thong_diep).into_response(),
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

    if let Some(model) = model_opt.as_deref()
        && let Err((ma, code, thong_diep)) = snap.kiem_model_bat(&snap_rs, &id, model)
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

    if let Some(ncc) = crate::rieng_tu::cong_ra(state, &id) {
        if stream {
            return match ncc.chat_luong(&than).await {
                Ok(KetQuaLuong::Luong(luong)) => phan_hoi_luong(luong, giu, nhip),
                Ok(KetQuaLuong::Dem(ph)) => phan_hoi_chat(ph),
                Err(e) => e.into_response(),
            };
        }
        return match ncc.chat(&than, false).await {
            Ok(ph) => phan_hoi_chat(ph),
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

    let (status, resp_headers, raw_bytes) =
        match goi_tu_xa(state, tx, tien_to.as_deref(), "chat/completions", ThanGui::Json(than), stream).await {
            Ok(TraLoiTuXa::Luong(luong)) => return phan_hoi_luong(luong, giu, nhip),
            Ok(TraLoiTuXa::Du(status, headers, raw)) => (status, headers, raw),
            Err(e) => return e.into_response(),
        };

    if status == 200 {
        let ct_goc = resp_headers
            .get(header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("application/json")
            .split(';')
            .next()
            .unwrap_or("application/json")
            .trim();
        let ct_sach = lam_sach_content_type(ct_goc);
        let than_chuan = chuan_hoa_chat_thuong(&raw_bytes);
        let mut resp = (StatusCode::OK, than_chuan).into_response();
        if let Ok(hv) = HeaderValue::from_str(&ct_sach) {
            resp.headers_mut().insert(header::CONTENT_TYPE, hv);
        }
        return resp;
    }

    let st = StatusCode::from_u16(status).unwrap_or(StatusCode::BAD_GATEWAY);
    let mut resp = (st, raw_bytes).into_response();
    resp.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/json"),
    );
    if let Some(ra) = resp_headers.get("retry-after") {
        resp.headers_mut().insert("retry-after", ra.clone());
    }
    resp
}

/// Gửi một lượt JSON không stream tới module từ xa, dùng cho mọi đường của chuẩn OpenAI: `duong_cuoi` là phần sau `base_url`
/// (`chat/completions`, `embeddings`, `rerank`, `images/generations`, `audio/speech`). Thân thành công trả NGUYÊN
/// byte (có thể nhị phân như âm thanh); thân lỗi được che khoá và chuẩn hoá về dạng lỗi OpenAI.
pub(crate) async fn gui_json_tu_xa(
    state: &AppState,
    tx: &kho::MucTuXa,
    tien_to: Option<&str>,
    duong_cuoi: &str,
    than: Value,
) -> Result<(u16, HeaderMap, Vec<u8>), LoiApi> {
    gui_tu_xa(state, tx, tien_to, duong_cuoi, ThanGui::Json(than)).await
}

/// Thân gửi tới module từ xa: JSON (hầu hết các đường) hoặc multipart (nghe, sửa ảnh).
pub(crate) enum ThanGui {
    Json(Value),
    Tep(crate::yeu_cau_tep::YeuCauTep),
}

/// Như [`gui_json_tu_xa`] nhưng nhận cả thân multipart. Luôn đọc trọn phản hồi.
pub(crate) async fn gui_tu_xa(
    state: &AppState,
    tx: &kho::MucTuXa,
    tien_to: Option<&str>,
    duong_cuoi: &str,
    than: ThanGui,
) -> Result<(u16, HeaderMap, Vec<u8>), LoiApi> {
    match goi_tu_xa(state, tx, tien_to, duong_cuoi, than, false).await? {
        TraLoiTuXa::Du(status, headers, raw) => Ok((status, headers, raw)),
        TraLoiTuXa::Luong(_) => Err(LoiApi::new(500, "Lỗi nội bộ chuyển tiếp.", Some("server_error"), Some("internal_error"))),
    }
}

/// Trả lời của module từ xa: đã đọc đủ, hoặc luồng SSE đang chảy (chỉ khi `luong` và nguồn trả 200 kiểu SSE).
enum TraLoiTuXa {
    Du(u16, HeaderMap, Vec<u8>),
    Luong(LuongByte),
}

/// Lõi chung của mọi lượt gọi module từ xa: đọc bí mật, kiểm SSRF, ghim IP, che khoá, chuẩn hoá lỗi.
async fn goi_tu_xa(
    state: &AppState,
    tx: &kho::MucTuXa,
    tien_to: Option<&str>,
    duong_cuoi: &str,
    mut than: ThanGui,
    luong: bool,
) -> Result<TraLoiTuXa, LoiApi> {
    if !tx.bat {
        return Err(LoiApi::new(
            503,
            "Module đang tắt",
            Some("server_error"),
            Some("module_disabled"),
        ));
    }
    // Giữ chỗ chạy tới khi trả lời xong; với luồng thì tới khi luồng hết hoặc khách ngắt.
    // Phải xếp hàng thì trả tạm chỗ chung của /v1 trong lúc chờ: lượt dồn vào một máy chậm không được làm nghẽn nguồn khác.
    let ve = match state.hang_doi_tu_xa.thu_vao(&tx.id, tx.gioi_han_dong_thoi) {
        Some(ve) => ve,
        None => {
            let _tra = state.bo_dem_dong_thoi.tam_tra_cho_chung();
            let hang = crate::hang_doi_tu_xa::hang_hien_tai();
            // Để đo trên chạy thật rằng hạng nền tới được đây (một tokio::spawn ở giữa sẽ âm thầm đưa về gấp).
            tracing::info!(module = %tx.id, ?hang, "xếp hàng module từ xa");
            state.hang_doi_tu_xa.vao(&tx.id, tx.gioi_han_dong_thoi, hang).await?
        }
    };
    if tx.la_nut_gpu
        && duong_cuoi == "chat/completions"
        && let ThanGui::Json(v) = &mut than
    {
        // Mô hình mở chạy tại nhà bỏ qua lời dặn ngắn đặt sau ảnh (đo 24/12). Đặt ở đây để mọi đường chat tới nút
        // AI tại nhà (gọi thẳng, combo) đều qua; nguồn đám mây giữ nguyên thân.
        crate::tin_chat::gop_loi_dan_giua_chung(v);
        crate::tin_chat::sap_loi_dan_truoc_anh(v);
    }

    let id = tx.id.as_str();
    let bi_mat = match kho::doc_bi_mat_tu_xa(&state.cau_hinh, id, state.bo_giai_ma.as_ref()) {
        Ok(bm) => bm,
        Err(e) => {
            tracing::warn!(module = %id, loi = %e, "Không đọc được bí mật module từ xa");
            return Err(LoiApi::new(
                503,
                "Không đọc được cấu hình bí mật của module từ xa.",
                Some("server_error"),
                Some("secret_store_unreadable"),
            ));
        }
    };

    let (parsed_url, host, port, resolved_ip) =
        match kiem_va_phan_giai_url(&tx.base_url, state.cau_hinh.cho_phep_loopback).await {
            Ok(kq_url) => kq_url,
            Err(e) => {
                tracing::warn!(module = %id, loi = %e, "Chặn SSRF khi chuyển tiếp tới module từ xa");
                return Err(LoiApi::new(
                    502,
                    format!("{}: đích trỏ vào dải bị chặn lúc kết nối", tx.ten),
                    Some("api_error"),
                    Some("ssrf_blocked"),
                ));
            }
        };

    // Đọc trước khi cổng riêng tư đổi thân: xét đúng chữ người dùng viết.
    let sach = match &than {
        ThanGui::Json(v) if duong_cuoi == "chat/completions" => Some(YeuCau::doc(v)),
        _ => None,
    };
    // Địa chỉ ngoài nhà thì đi qua cổng riêng tư; máy trong mạng nhà nhận nguyên văn.
    let mut bang = crate::rieng_tu::che::Bang::default();
    if la_ip_cong_khai_hop_le(resolved_ip, false) {
        (than, bang) = crate::rieng_tu::loc_tu_xa(state, duong_cuoi == "chat/completions", than).await?;
    } else {
        // Không công khai chưa chắc là trong nhà (dải nhà mạng, liên kết cục bộ), và máy trong mạng nhà cũng có thể chỉ là cầu nối
        // sang AI ngoài: lượt đã khoá chỉ được tới máy quản trị khai là AI tại nhà.
        crate::rieng_tu::chi_trong_nha::kiem_dich(tx.la_nut_gpu && crate::module_rust::trong_mang_nha(resolved_ip))?;
    }

    // Bỏ tiền tố `<tien_to>/` trong `model`, giữ nguyên mọi trường lạ (như `thought_signature`).
    if let Some(tt) = tien_to {
        match &mut than {
            ThanGui::Json(v) => {
                if let Some(obj) = v.as_object_mut()
                    && let Some(m_val) = obj.get("model").and_then(|v| v.as_str()).map(str::to_string)
                {
                    let prefix = format!("{tt}/");
                    if let Some(stripped) = m_val.strip_prefix(&prefix) {
                        obj.insert("model".to_string(), Value::String(stripped.to_string()));
                    }
                }
            }
            ThanGui::Tep(yc) => yc.bo_tien_to_model(tt),
        }
    }

    let target_url = format!(
        "{}/{}",
        parsed_url.as_str().trim_end_matches('/'),
        duong_cuoi.trim_start_matches('/')
    );
    let timeout_dur = Duration::from_secs(state.cau_hinh.phan_hoi_toi_da_giay);

    let client = if !luong && host.parse::<IpAddr>().is_ok() {
        state.http_client.clone()
    } else {
        let b = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(Duration::from_secs(10));
        // Luồng: giới hạn khoảng im lặng, không giới hạn cả lượt.
        let b = if luong { b.read_timeout(timeout_dur) } else { b.timeout(timeout_dur) };
        b.resolve(&host, SocketAddr::new(resolved_ip, port))
            .build()
            .map_err(|_| {
                LoiApi::new(
                    502,
                    format!("Không khởi tạo được kết nối tới {}", tx.ten),
                    Some("api_error"),
                    Some("upstream_unreachable"),
                )
            })?
    };

    let req_builder = client.post(&target_url);
    let req_builder = if luong { req_builder } else { req_builder.timeout(timeout_dur) };
    let mut req_builder = match &than {
        ThanGui::Json(v) => req_builder.json(v),
        ThanGui::Tep(yc) => req_builder.multipart(yc.thanh_form()),
    };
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
        let resp_headers = resp.headers().clone();
        let la_sse = resp_headers
            .get(header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .is_some_and(|ct| lam_sach_content_type(ct.split(';').next().unwrap_or(ct).trim()) == "text/event-stream");
        let status = ma_phan_hoi_tu_xa(status, duong_cuoi, luong, la_sse)?;
        if status == 200 && la_sse {
            let tran = state.cau_hinh.phan_hoi_toi_da_bytes();
            let luong = luong_sse(resp, tran, tx.ten.clone());
            let luong = match sach {
                Some(yc) => crate::sach_dau_ra::luong(luong, yc),
                None => luong,
            };
            let luong = crate::rieng_tu::dien_luong_tu_xa(bang.clone(), luong);
            let luong = futures_util::stream::unfold((luong, ve), |(mut luong, ve)| async move {
                let khuc = futures_util::StreamExt::next(&mut luong).await?;
                Some((khuc, (luong, ve)))
            });
            return Ok(TraLoiTuXa::Luong(Box::pin(luong)));
        }
        let bytes = doc_phan_hoi_co_tran(
            resp,
            state.cau_hinh.phan_hoi_toi_da_bytes(),
            state.cau_hinh.phan_hoi_toi_da_mb,
            &tx.ten,
        )
        .await?;
        Ok::<TraLoiTuXa, LoiApi>(TraLoiTuXa::Du(status, resp_headers, bytes))
    })
    .await;

    let (status, resp_headers, raw_bytes) = match kq_gui {
        Ok(Ok(TraLoiTuXa::Du(status, headers, raw))) => (status, headers, raw),
        Ok(Ok(dang_chay)) => return Ok(dang_chay),
        Ok(Err(e)) => return Err(e),
        Err(_) => {
            return Err(LoiApi::new(
                504,
                format!("{} không trả lời kịp: quá thời gian đọc", tx.ten),
                Some("api_error"),
                Some("upstream_timeout"),
            ));
        }
    };

    if matches!(status, 200 | 201) {
        if raw_bytes.is_empty() {
            return Err(LoiApi::new(502, "Module từ xa trả phản hồi không hợp lệ.", Some("api_error"), Some("upstream_error")));
        }
        // Khai JSON mà thân không phải JSON thì là phản hồi hỏng, không giữ mã thành công.
        let la_json = resp_headers.get(header::CONTENT_TYPE).and_then(|v| v.to_str().ok())
            .is_some_and(|ct| ct.split(';').next().unwrap_or(ct).trim().ends_with("json"));
        if la_json && serde_json::from_slice::<Value>(&raw_bytes).is_err() {
            return Err(LoiApi::new(502, "Module từ xa trả phản hồi không hợp lệ.", Some("api_error"), Some("upstream_error")));
        }
        let raw_bytes = match sach {
            Some(yc) => crate::sach_dau_ra::phan_hoi(raw_bytes, yc),
            None => raw_bytes,
        };
        return Ok(TraLoiTuXa::Du(status, resp_headers, crate::rieng_tu::dien_tu_xa(&bang, raw_bytes)));
    }

    let loi = chuan_hoa_loi_thuong_nguon(status, &raw_bytes, &tx.ten, &chuoi_nhay_cam);
    let tl = loi_openai_thuan_rs::thuan::than_loi(
        loi.ma,
        &loi.thong_diep,
        loi.loai.as_deref(),
        loi.code.as_deref(),
    );
    let code_json = match tl.code {
        loi_openai_thuan_rs::thuan::MaLoi::Chuoi(s) => Value::String(s),
        loi_openai_thuan_rs::thuan::MaLoi::So(n) => Value::Number(n.into()),
    };
    let body = serde_json::to_vec(&serde_json::json!({
        "error": {
            "message": tl.message,
            "type": tl.kind,
            "code": code_json,
        }
    }))
    .unwrap_or_default();
    Ok(TraLoiTuXa::Du(status, resp_headers, body))
}

/// Catch-all cho các đường `/v1` lạ hoặc sai phương thức.
pub async fn v1_khong_co(State(state): State<AppState>, req: Request) -> Response {
    if let Err(e) = xac_thuc_va_giu_cho(&state, &req) {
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

/// Tuyến `/api/*` quản trị dự phòng cho các đường chưa chuyển sang máy chủ Rust:
/// thiếu khoá → 401; khoá khách → 403 `forbidden`; khoá quản trị → 501 `not_yet_ported`.
pub async fn api_quan_tri(State(state): State<AppState>, req: Request) -> Response {
    if let Err(e) = crate::xac_thuc_web::can_quan_tri(&state, &req) {
        return e.into_response();
    }

    let mut resp = LoiApi::new(
        501_u16,
        "Đường quản trị /api/* chưa chuyển sang máy chủ Rust.",
        Some("api_error"),
        Some("not_yet_ported"),
    )
    .into_response();

    resp.headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    resp
}
