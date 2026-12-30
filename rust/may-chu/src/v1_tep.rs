//! Các đường `/v1` nhận TỆP bằng `multipart/form-data`: `audio/transcriptions` (nhận dạng giọng nói) và
//! `images/edits` (sửa ảnh).
//!
//! Khuôn: [`crate::v1_khac`] (cùng hàm `chon_va_kiem`: xác thực → phạm vi → chọn module theo `model` → khả năng) và
//! bản Python `app/tuyen.py` (`v1_nghe`, `v1_anh_sua`). Khác biệt có chủ ý: tên trường khách gửi đi nguyên văn tới
//! module từ xa (xem `yeu_cau_tep`).
//!
//! Thứ tự cổng (đúng bản Python, để khoá hẹp không dò được module nào tồn tại): 401 → 405 → phạm vi toàn cục 403 →
//! trần thân 413 → 415 (không phải multipart) → đọc multipart 400 → chọn module → phạm vi theo module → khả năng →
//! kiểm đầu vào riêng (tệp/prompt) → chuyển tiếp. Tệp không bao giờ ghi ra đĩa: chỉ ở RAM trong một lượt.

use axum::body::to_bytes;
use axum::extract::{Request, State};
use axum::http::Method;
use axum::response::{IntoResponse, Response};

use crate::kho;
use crate::loi::LoiApi;
use crate::tuyen::{ThanGui, gui_tu_xa, kiem_tra_content_length, xac_thuc_va_giu_cho};
use crate::v1_khac::{chon_va_kiem, loi_chua_port, phan_hoi_tho, phan_hoi_tu_xa};
use crate::xac_thuc::kiem_tra_pham_vi;
use crate::yeu_cau_tep::{YeuCauTep, doc, la_multipart};
use crate::AppState;

/// Số ảnh tối đa một lượt (cùng `/v1/images/generations`).
const N_ANH_TOI_DA: i64 = 10;

#[derive(Clone, Copy)]
enum DuongTep {
    Nghe,
    AnhSua,
}

impl DuongTep {
    fn pham_vi(self) -> &'static str {
        match self {
            Self::Nghe => "nghe",
            Self::AnhSua => "anh_sua",
        }
    }

    fn duong_v1(self) -> &'static str {
        match self {
            Self::Nghe => "/v1/audio/transcriptions",
            Self::AnhSua => "/v1/images/edits",
        }
    }

    fn duong_cuoi(self) -> &'static str {
        &self.duong_v1()[4..]
    }

    fn viec(self) -> &'static str {
        match self {
            Self::Nghe => "nhận dạng giọng nói",
            Self::AnhSua => "sửa ảnh",
        }
    }
}

pub async fn v1_nghe(State(state): State<AppState>, req: Request) -> Response {
    xu_ly(&state, req, DuongTep::Nghe).await
}

pub async fn v1_anh_sua(State(state): State<AppState>, req: Request) -> Response {
    xu_ly(&state, req, DuongTep::AnhSua).await
}

/// Phần tệp/trường bắt buộc theo CHUẨN OpenAI của đường (không theo nhà cung cấp nào).
fn kiem_dau_vao(duong: DuongTep, yc: &YeuCauTep) -> Result<(), LoiApi> {
    let thieu_tep = |ten: &str| {
        LoiApi::new(
            400,
            format!("Thiếu tệp «{ten}» (phần multipart có filename, không phải trường chữ)"),
            None,
            Some("missing_file"),
        )
    };
    let nhieu_tep = |ten: &str, toi_da: usize, co: usize| {
        LoiApi::new(
            400,
            format!("Chỉ nhận tối đa {toi_da} tệp «{ten}», nhận {co}"),
            None,
            Some("too_many_files"),
        )
    };
    match duong {
        DuongTep::Nghe => match yc.dem_tep("file") {
            0 => Err(thieu_tep("file")),
            1 => Ok(()),
            n => Err(nhieu_tep("file", 1, n)),
        },
        DuongTep::AnhSua => {
            if yc.dem_tep("image") == 0 {
                return Err(thieu_tep("image"));
            }
            let mask = yc.dem_tep("mask");
            if mask > 1 {
                return Err(nhieu_tep("mask", 1, mask));
            }
            if yc.truong_dau("prompt").is_none_or(|p| p.trim().is_empty()) {
                return Err(LoiApi::new(
                    400,
                    "Thiếu «prompt» (chuỗi khác rỗng)",
                    None,
                    Some("missing_prompt"),
                ));
            }
            // `n` từ form là CHUỖI số nguyên 1..=10 (thân JSON mới là số).
            if let Some(n) = yc.truong_dau("n") {
                let ok = n.trim().parse::<i64>().is_ok_and(|v| (1..=N_ANH_TOI_DA).contains(&v));
                if !ok {
                    return Err(LoiApi::new(
                        400,
                        format!("«n» phải là số nguyên từ 1 đến {N_ANH_TOI_DA}"),
                        None,
                        Some("invalid_value"),
                    ));
                }
            }
            Ok(())
        }
    }
}

async fn xu_ly(state: &AppState, req: Request, duong: DuongTep) -> Response {
    let (danh_tinh, _giu) = match xac_thuc_va_giu_cho(state, &req) {
        Ok(kq) => kq,
        Err(e) => return e.into_response(),
    };
    if *req.method() != Method::POST {
        return LoiApi::new(
            405,
            format!("{} {}: đường này chỉ nhận POST", req.method(), duong.duong_v1()),
            None,
            Some("method_not_allowed"),
        )
        .voi_tieu_de("Allow", "POST")
        .into_response();
    }

    let mut snap = kho::nap_snapshot_va_model(&state.cau_hinh.data_dir);
    state.nha_cung_cap.gop_vao_snapshot(&mut snap);
    if let Err(e) = kiem_tra_pham_vi(&danh_tinh, &[duong.pham_vi()], None, Some(&snap)) {
        return e.into_response();
    }

    let tran_bytes = state.cau_hinh.than_toi_da_bytes();
    if let Err(e) = kiem_tra_content_length(req.headers(), tran_bytes, state.cau_hinh.than_toi_da_mb) {
        return e.into_response();
    }
    if !la_multipart(req.headers()) {
        return LoiApi::new(
            415,
            format!("{} cần thân multipart/form-data (như SDK openai gửi)", duong.duong_v1()),
            None,
            Some("unsupported_media_type"),
        )
        .into_response();
    }
    let (parts, body) = req.into_parts();
    let Ok(than) = to_bytes(body, tran_bytes).await else {
        return LoiApi::new(
            413,
            format!(
                "Thân yêu cầu vượt trần {} MB (tệp + trường chữ; người vận hành đổi bằng WEB2API_THAN_TOI_DA_MB)",
                state.cau_hinh.than_toi_da_mb
            ),
            None,
            Some("request_too_large"),
        )
        .into_response();
    };
    let mut yc = match doc(&parts.headers, than).await {
        Ok(yc) => yc,
        Err(e) => return e.into_response(),
    };
    for (ten, gia_tri) in &mut yc.truong {
        if ten == "model" {
            *gia_tri = match snap.model_chay(gia_tri) {
                Ok(model) => model,
                Err((ma, code, tin)) => return LoiApi::new(ma, tin, None, Some(code)).into_response(),
            };
        }
    }

    let (id, tien_to) = match chon_va_kiem(
        &danh_tinh,
        &snap,
        &[duong.pham_vi()],
        duong.viec(),
        duong.duong_v1(),
        yc.truong_dau("model"),
    ) {
        Ok(kq) => kq,
        Err(e) => return e.into_response(),
    };
    if let Err(e) = kiem_dau_vao(duong, &yc) {
        return e.into_response();
    }

    if let Some(ncc) = crate::rieng_tu::cong_ra(state, &id) {
        return match ncc.goi_kha_nang_tep(duong.pham_vi(), yc).await {
            Ok(ph) => phan_hoi_tho(ph),
            Err(e) => e.into_response(),
        };
    }
    let Some(tx) = snap.tu_xa.get(&id) else {
        return loi_chua_port(&id).into_response();
    };
    match gui_tu_xa(state, tx, tien_to.as_deref(), duong.duong_cuoi(), ThanGui::Tep(yc)).await {
        Ok((status, headers, raw)) => phan_hoi_tu_xa(status, &headers, raw),
        Err(e) => e.into_response(),
    }
}
