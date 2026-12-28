//! Các đường `/v1` JSON ngoài chat: `embeddings`, `rerank`, `images/generations`, `audio/speech`, `audio/music`.
//!
//! Khuôn: `tuyen::v1_chat_dispatch` (xác thực → phạm vi → chọn module theo `model` → kiểm khả năng → chuyển tiếp)
//! và bản Python `app/tuyen.py` (`v1_embeddings`, `v1_rerank`, `v1_anh`, `v1_noi`). Hợp đồng:
//! - chỉ nhận POST (sai phương thức → 405 `Allow: POST`);
//! - phạm vi khoá: `nhung` / `xep_hang` / `anh` / `noi` / `nhac`, kiểm hai lần (toàn cục rồi theo module);
//! - combo chạy lần lượt từng bước như chat, cầu chì và hạn mức tính riêng cho từng việc;
//! - module từ xa → chuyển tiếp nguyên thân (bỏ tiền tố `model`), trả nguyên byte + `Content-Type` + `Retry-After`;
//! - module Python cục bộ chưa port → 501 `not_yet_ported` (không phải 404).

use axum::extract::{Request, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use chon_model_rs::thuan::{
    KetQuaChonModel, KetQuaChonModule, chon_module_cho_model, chon_theo_model, kiem_kha_nang,
};
use chuyen_tiep_thuan_rs::thuan::lam_sach_content_type;
use serde_json::Value;

use crate::kho;
use crate::loi::LoiApi;
use crate::quan_tri::combo::{ViecCombo, chay_combo};
use crate::tuyen::{YeuCauJson, doc_yeu_cau_json, gui_json_tu_xa};
use crate::nha_cung_cap::PhanHoiTho;
use crate::xac_thuc::{DanhTinh, kiem_tra_pham_vi};
use crate::AppState;

/// Số ảnh tối đa một lượt (cùng `N_ANH_TOI_DA` của bản Python).
const N_ANH_TOI_DA: i64 = 10;

#[derive(Clone, Copy)]
enum Duong {
    Nhung,
    XepHang,
    Anh,
    Noi,
    Nhac,
}

impl Duong {
    fn pham_vi(self) -> &'static str {
        match self {
            Self::Nhung => "nhung",
            Self::XepHang => "xep_hang",
            Self::Anh => "anh",
            Self::Noi => "noi",
            Self::Nhac => "nhac",
        }
    }

    fn duong_v1(self) -> &'static str {
        match self {
            Self::Nhung => "/v1/embeddings",
            Self::XepHang => "/v1/rerank",
            Self::Anh => "/v1/images/generations",
            Self::Noi => "/v1/audio/speech",
            Self::Nhac => "/v1/audio/music",
        }
    }

    fn duong_cuoi(self) -> &'static str {
        &self.duong_v1()[4..]
    }

    fn viec(self) -> &'static str {
        match self {
            Self::Nhung => "nhúng vector",
            Self::XepHang => "xếp hạng",
            Self::Anh => "tạo ảnh",
            Self::Noi => "đọc văn bản thành giọng nói",
            Self::Nhac => "tạo nhạc",
        }
    }
}

pub async fn v1_embeddings(State(state): State<AppState>, req: Request) -> Response {
    xu_ly(&state, req, Duong::Nhung).await
}

pub async fn v1_rerank(State(state): State<AppState>, req: Request) -> Response {
    xu_ly(&state, req, Duong::XepHang).await
}

pub async fn v1_anh(State(state): State<AppState>, req: Request) -> Response {
    xu_ly(&state, req, Duong::Anh).await
}

pub async fn v1_noi(State(state): State<AppState>, req: Request) -> Response {
    xu_ly(&state, req, Duong::Noi).await
}

pub async fn v1_nhac(State(state): State<AppState>, req: Request) -> Response {
    xu_ly(&state, req, Duong::Nhac).await
}

/// Kiểm đầu vào riêng của từng đường, SAU khi đã chọn module và kiểm khả năng (đúng thứ tự của bản Python).
fn kiem_dau_vao(duong: Duong, than: &Value) -> Result<(), LoiApi> {
    let loi = |code: &'static str, msg: String| LoiApi::new(400, msg, None, Some(code));
    match duong {
        Duong::Nhung => match than.get("input") {
            Some(Value::String(_) | Value::Array(_)) => Ok(()),
            _ => Err(loi(
                "invalid_input",
                "Thiếu hoặc sai trường «input» (chuỗi hoặc danh sách)".to_string(),
            )),
        },
        Duong::XepHang => {
            if !than.get("query").is_some_and(Value::is_string) {
                return Err(loi("invalid_query", "Trường «query» phải là chuỗi".to_string()));
            }
            let Some(docs) = than.get("documents").and_then(Value::as_array) else {
                return Err(loi(
                    "invalid_documents",
                    "Trường «documents» phải là danh sách".to_string(),
                ));
            };
            for d in docs {
                let hop_le = d.is_string() || d.as_object().is_some_and(|o| o.contains_key("text"));
                if !hop_le {
                    return Err(loi(
                        "invalid_documents",
                        "Mỗi phần tử trong «documents» phải là chuỗi hoặc đối tượng có trường «text»"
                            .to_string(),
                    ));
                }
            }
            match than.get("top_n") {
                None | Some(Value::Null) => Ok(()),
                Some(v) => {
                    let ok = v
                        .as_i64()
                        .is_some_and(|n| n > 0 && usize::try_from(n).is_ok_and(|n| n <= docs.len()));
                    if ok {
                        Ok(())
                    } else {
                        Err(loi(
                            "invalid_top_n",
                            format!(
                                "Trường «top_n» phải là số nguyên dương ≤ số tài liệu ({})",
                                docs.len()
                            ),
                        ))
                    }
                }
            }
        }
        Duong::Anh => match than.get("n") {
            None | Some(Value::Null) => Ok(()),
            Some(v) => {
                if v.as_i64().is_some_and(|n| (1..=N_ANH_TOI_DA).contains(&n)) {
                    Ok(())
                } else {
                    Err(loi(
                        "invalid_value",
                        format!("«n» phải là số nguyên từ 1 đến {N_ANH_TOI_DA}"),
                    ))
                }
            }
        },
        Duong::Noi => Ok(()),
        Duong::Nhac => match than.get("prompt").and_then(Value::as_str) {
            Some(chu) if !chu.trim().is_empty() => Ok(()),
            _ => Err(loi("invalid_prompt", "Trường «prompt» phải là chuỗi không rỗng".to_string())),
        },
    }
}

async fn chuan_hoa_giong_noi(state: &AppState, duong: Duong, than: &mut Value) -> Result<(), LoiApi> {
    if !matches!(duong, Duong::Noi) {
        return Ok(());
    }
    let Some(chu) = than.get("input").and_then(Value::as_str) else {
        return Ok(());
    };
    let chu = chu.to_string();
    let ngon_ngu = than.get("language").and_then(Value::as_str).map(str::to_string);
    let state = state.clone();
    let doc = tokio::task::spawn_blocking(move || state.chuan_hoa_loi_noi(&chu, ngon_ngu.as_deref()))
        .await
        .map_err(|_| LoiApi::new(500, "Không chuẩn hoá được văn bản.".to_string(), Some("api_error"), Some("speech_normalization_failed")))?
        .map_err(|loi| LoiApi::new(400, loi.to_string(), None, Some("input_too_long")))?;
    than["input"] = Value::String(doc);
    Ok(())
}

/// Tạo nhạc chỉ dùng model để chọn nguồn, không gửi sang nhà cung cấp.
fn than_gui(duong: Duong, mut than: Value) -> Value {
    if matches!(duong, Duong::Nhac)
        && let Some(obj) = than.as_object_mut()
    {
        obj.retain(|k, _| k == "prompt");
    }
    than
}

async fn xu_ly(state: &AppState, req: Request, duong: Duong) -> Response {
    let YeuCauJson { danh_tinh, giu: _giu, snap, headers, mut than } =
        match doc_yeu_cau_json(state, req, duong.duong_v1(), &[duong.pham_vi()]).await {
            Ok(yc) => yc,
            Err(e) => return e.into_response(),
        };
    let model_opt = than.get("model").and_then(Value::as_str).map(str::to_string);
    if let Some(ten) = combo_cua_model(&snap, model_opt.as_deref()) {
        if let Err(e) = kiem_dau_vao(duong, &than) {
            return e.into_response();
        }
        if let Err(e) = chuan_hoa_giong_noi(state, duong, &mut than).await {
            return e.into_response();
        }
        let viec = ViecCombo { ma: duong.pham_vi(), ten: duong.viec(), duong_cuoi: duong.duong_cuoi() };
        let than = than_gui(duong, than);
        return chay_combo(state, &snap, &danh_tinh, &headers, than, false, &ten, viec).await;
    }
    let (id, tien_to) = match chon_va_kiem(
        &danh_tinh,
        &snap,
        &[duong.pham_vi()],
        duong.viec(),
        duong.duong_v1(),
        model_opt.as_deref(),
    ) {
        Ok(kq) => kq,
        Err(e) => return e.into_response(),
    };
    if let Err(e) = kiem_dau_vao(duong, &than) {
        return e.into_response();
    }
    if let Err(e) = chuan_hoa_giong_noi(state, duong, &mut than).await {
        return e.into_response();
    }

    let than = than_gui(duong, than);
    if let Some(ncc) = crate::rieng_tu::cong_ra(state, &id) {
        return match ncc.goi_kha_nang(duong.pham_vi(), &than).await {
            Ok(ph) => phan_hoi_tho(ph),
            Err(e) => e.into_response(),
        };
    }
    let Some(tx) = snap.tu_xa.get(&id) else {
        return loi_chua_port(&id).into_response();
    };

    match gui_json_tu_xa(state, tx, tien_to.as_deref(), duong.duong_cuoi(), than).await {
        Ok((status, headers, raw)) => phan_hoi_tu_xa(status, &headers, raw),
        Err(e) => e.into_response(),
    }
}

/// Tên combo đã lưu mà `model` gọi tới; `None` khi model thuộc một module, hoặc combo không có (bộ chọn sẽ báo lỗi).
fn combo_cua_model(snap: &kho::ThongTinSnapshot, model: Option<&str>) -> Option<String> {
    match chon_theo_model(&snap.thanh_snapshot_chon_model(), model, None, &[]) {
        KetQuaChonModel::CanCombo { ten, .. } | KetQuaChonModel::Combo { ten, .. } => snap.combos.contains_key(&ten).then_some(ten),
        _ => None,
    }
}

/// Chọn module theo `model` rồi kiểm mọi cổng của một đường `/v1` (dùng chung với đường multipart): combo → 501,
/// model không có/mơ hồ → lỗi của bộ chọn, model bị tắt, phạm vi khoá theo module (có một trong `pham_vi` là đủ), module có
/// khả năng `pham_vi[0]`.
/// Trả `(id module, tiền tố)`.
pub(crate) fn chon_va_kiem(
    danh_tinh: &DanhTinh,
    snap: &kho::ThongTinSnapshot,
    pham_vi: &[&str],
    viec: &str,
    duong_v1: &str,
    model_opt: Option<&str>,
) -> Result<(String, Option<String>), LoiApi> {
    let snap_rs = snap.thanh_snapshot_chon_model();
    let mut kq = chon_theo_model(&snap_rs, model_opt, None, &[]);
    if let KetQuaChonModel::CanCombo { ref ten, .. } = kq {
        let ton_tai = snap.combos.contains_key(ten);
        kq = chon_theo_model(&snap_rs, model_opt, Some(ton_tai), &[]);
    }
    let (id, tien_to) = match kq {
        KetQuaChonModel::Module { id, tien_to, .. } => (id, tien_to),
        KetQuaChonModel::Combo { .. } | KetQuaChonModel::CanCombo { .. } => {
            return Err(LoiApi::new(
                501,
                format!("Combo cho {duong_v1} chưa hỗ trợ trên máy chủ Rust."),
                Some("api_error"),
                Some("not_yet_ported"),
            ));
        }
        KetQuaChonModel::Loi { ma, code, thong_diep, .. } => {
            return Err(crate::tuyen::loi_chon_model(snap, danh_tinh, model_opt, ma, code, thong_diep));
        }
    };

    if let Some(cd) = snap.model_cai_dat.get(&id)
        && !cd.tat.is_empty()
        && let Some(model_str) = model_opt
        && let KetQuaChonModule::Loi { ma, code, thong_diep } =
            chon_module_cho_model(&snap_rs, model_str, &cd.tat)
    {
        return Err(LoiApi::new(ma, thong_diep, None, Some(code)));
    }
    kiem_tra_pham_vi(danh_tinh, pham_vi, Some(&id), Some(snap))?;
    if let Some((cung_cap, _)) = snap.kha_nang_module(&id) {
        let co_refs: Vec<&str> = cung_cap.iter().map(String::as_str).collect();
        if let Err((ma, code, thong_diep)) = kiem_kha_nang(&co_refs, &id, viec, &pham_vi[..1]) {
            return Err(LoiApi::new(ma, thong_diep, None, Some(code)));
        }
    }
    Ok((id, tien_to))
}

/// Phản hồi thô của nhà cung cấp dựng sẵn → HTTP, giữ `Content-Type` và `Retry-After`.
pub(crate) fn phan_hoi_tho(ph: PhanHoiTho) -> Response {
    let st = StatusCode::from_u16(ph.ma).unwrap_or(StatusCode::BAD_GATEWAY);
    let mut resp = (st, ph.than).into_response();
    if let Ok(hv) = HeaderValue::from_str(&ph.kieu) {
        resp.headers_mut().insert(header::CONTENT_TYPE, hv);
    }
    if let Some(ra) = ph.retry_after.as_deref()
        && let Ok(hv) = HeaderValue::from_str(ra)
    {
        resp.headers_mut().insert(header::RETRY_AFTER, hv);
    }
    resp
}

/// Phản hồi của module từ xa → HTTP: thành công giữ `Content-Type` đã làm sạch, lỗi luôn JSON; giữ `Retry-After`.
pub(crate) fn phan_hoi_tu_xa(status: u16, headers: &HeaderMap, raw: Vec<u8>) -> Response {
    let st = StatusCode::from_u16(status).unwrap_or(StatusCode::BAD_GATEWAY);
    let mut resp = (st, raw).into_response();
    let kieu = if status == 200 {
        headers
            .get(header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .map(|ct| lam_sach_content_type(ct.split(';').next().unwrap_or(ct).trim()))
            .unwrap_or_else(|| "application/json".to_string())
    } else {
        "application/json".to_string()
    };
    if let Ok(hv) = HeaderValue::from_str(&kieu) {
        resp.headers_mut().insert(header::CONTENT_TYPE, hv);
    }
    if let Some(ra) = headers.get("retry-after") {
        resp.headers_mut().insert("retry-after", ra.clone());
    }
    resp
}

/// Module cục bộ chạy mã Python: chưa có bản Rust.
pub(crate) fn loi_chua_port(id: &str) -> LoiApi {
    LoiApi::new(
        501,
        format!("Module cục bộ «{id}» chạy mã Python chưa hỗ trợ trực tiếp trên máy chủ Rust."),
        Some("api_error"),
        Some("not_yet_ported"),
    )
}
