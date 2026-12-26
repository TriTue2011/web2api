//! Cửa web phải có người đăng nhập một lần: mở trình duyệt thường ở máy đăng nhập, chờ người dùng vào xong thì lấy phiên.
//! Lần sau phiên hỏng thì mở lại đúng hồ sơ đó để nhà cung cấp tự cấp phiên mới, không cần người.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use axum::extract::{Path, Request, State};
use axum::http::Method;
use axum::response::{IntoResponse, Json, Response};
use serde_json::{Map, Value, json};
use tokio::time::Instant;

use crate::AppState;
use crate::loi::LoiApi;
use crate::quan_tri::gui_ra::bao_noi_nhan_bao;
use crate::xac_thuc_web::{chan_khach, kiem_step_up, phien_quan_tri};

use super::kho_tk::{TRANG_THAI_TAM_DUNG, che_email, loi_khong_tim_thay, str_cua, tim_theo_id};
use super::may_dang_nhap::{self, DangChay, KetNoi, goi, ket_noi, so_cua_so, ten_ho_so};

const NHIP: Duration = Duration::from_secs(3);
/// Dài hơn hạn của dịch vụ (20 phút, làm mới 90 giây) để kết quả cuối luôn là của dịch vụ.
const HAN: Duration = Duration::from_secs(21 * 60);
const HAN_LAM_MOI: Duration = Duration::from_secs(110);
const TOI_DA_LOI_LIEN_TIEP: u8 = 5;

#[derive(Clone)]
struct TienDo {
    giai_doan: &'static str,
    huong_dan: String,
}

fn so_tien_do() -> std::sync::MutexGuard<'static, HashMap<String, TienDo>> {
    static SO: OnceLock<Mutex<HashMap<String, TienDo>>> = OnceLock::new();
    SO.get_or_init(Mutex::default).lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Vì sao một lượt không lấy được phiên.
pub(super) struct Hong {
    pub(super) cau: String,
    /// Đã tới được trang mà phiên không dùng được: tự thử lại cũng vậy, chờ người đăng nhập.
    pub(super) can_nguoi: bool,
}

fn hong(cau: &str) -> Hong {
    Hong { cau: cau.to_owned(), can_nguoi: false }
}

/// Mở trình duyệt của đúng tài khoản này rồi chờ phiên. `lam_moi`: không ai ngồi trước màn hình, chỉ chờ ngắn. Người gọi giữ [`DangChay`].
/// Trả `true` khi đã đối chiếu được phiên đúng là của tài khoản này.
async fn luot(state: &AppState, id: &str, ban_ghi: &Map<String, Value>, lam_moi: bool) -> Result<bool, Hong> {
    let ho_so = ten_ho_so(may_dang_nhap::HO_SO_TAY, str_cua(ban_ghi, "email")).ok_or_else(|| hong("Email của tài khoản không hợp lệ."))?;
    let kn = ket_noi(state).await.map_err(|kq| {
        hong(if kq.huong_dan.is_empty() { "Không nối được máy đăng nhập." } else { &kq.huong_dan })
    })?;
    // Màn hình xem hỏi tài khoản nào thì đưa cửa sổ của lượt này lên, không phải cửa sổ đăng nhập tự động.
    so_cua_so().insert(id.to_owned(), ho_so.clone());
    let kq = cho_phien(state, id, ban_ghi, &kn, &ho_so, lam_moi).await;
    so_cua_so().remove(id);
    if kq.is_err() {
        // Mọi lối ra hỏng đều đóng trình duyệt; lượt đã tự kết thúc thì dịch vụ bỏ qua.
        let _ = goi(&kn, reqwest::Method::POST, &format!("/v1/grok-tay/{ho_so}/huy"), None).await;
    }
    kq
}

async fn cho_phien(state: &AppState, id: &str, ban_ghi: &Map<String, Value>, kn: &KetNoi, ho_so: &str, lam_moi: bool) -> Result<bool, Hong> {
    let duong = |cuoi: &str| format!("/v1/grok-tay/{ho_so}/{cuoi}");
    goi(kn, reqwest::Method::POST, &duong("mo"), Some(&json!({"lam_moi": lam_moi}))).await.map_err(|ma| {
        tracing::info!(%ma, "máy đăng nhập không mở được cửa sổ đăng nhập tay");
        hong("Máy đăng nhập đang bận hoặc không mở được trình duyệt, thử lại sau ít phút.")
    })?;
    let han = Instant::now() + if lam_moi { HAN_LAM_MOI } else { HAN };
    let mut loi_lien_tiep = 0_u8;
    let xong = loop {
        tokio::time::sleep(NHIP).await;
        match tim_theo_id(&state.cau_hinh, state.bo_giai_ma.as_ref(), id) {
            Ok(None) => return Err(hong("Tài khoản đã bị xoá nên huỷ lượt đăng nhập.")),
            Ok(Some(b)) if str_cua(&b, "trang_thai") == TRANG_THAI_TAM_DUNG => return Err(hong("Đã tạm dừng tài khoản nên huỷ lượt đăng nhập.")),
            _ => {}
        }
        match goi(kn, reqwest::Method::GET, &duong("trang-thai"), None).await {
            Ok(tt) => {
                loi_lien_tiep = 0;
                match tt["state"].as_str() {
                    Some("cho_nguoi") if Instant::now() < han => {}
                    Some("xong") => break true,
                    // Làm mới: nhà cung cấp có thể giữ nguyên phiên chính mà vẫn cấp cookie mới, nên cứ thử phiên đang có.
                    Some("het_gio" | "cho_nguoi") if lam_moi => break false,
                    Some("het_gio" | "cho_nguoi") => return Err(hong("Hết giờ chờ đăng nhập. Bấm lại khi anh sẵn sàng.")),
                    Some("da_dong") => return Err(hong("Cửa sổ đã đóng trước khi đăng nhập xong.")),
                    _ => return Err(hong("Máy đăng nhập không đọc được phiên, thử lại sau.")),
                }
            }
            Err(ma) => {
                loi_lien_tiep += 1;
                if loi_lien_tiep >= TOI_DA_LOI_LIEN_TIEP {
                    tracing::info!(%ma, "không hỏi được tiến độ đăng nhập tay");
                    return Err(hong("Mất liên lạc với máy đăng nhập, thử lại sau."));
                }
            }
        }
    };
    if !xong {
        let _ = goi(kn, reqwest::Method::POST, &duong("huy"), None).await;
    }
    let phien = goi(kn, reqwest::Method::GET, &duong("phien"), None).await.map_err(|_| hong("Máy đăng nhập không đọc được phiên, thử lại sau."))?;
    let (chu, email) = (str_cua(ban_ghi, "module_id").trim(), str_cua(ban_ghi, "email").trim().to_ascii_lowercase());
    let mut du_lieu = json!({"cookies": phien["cookies"]});
    let da_co = du_lieu["cookies"]["x-userid"].as_str().is_some_and(|m| !m.is_empty());
    if let Some(ma) = may_dang_nhap::ma_nguoi_con_thieu(state, chu, &email, da_co)
        && let Some(c) = du_lieu["cookies"].as_object_mut()
    {
        c.insert("x-userid".to_owned(), Value::String(ma));
    }
    let (ncc, _) = state.nha_cung_cap.nhan_cookie(chu).ok_or_else(|| hong("Loại tài khoản này không nhận phiên web."))?;
    ncc.kiem_phien(&du_lieu).await.map_err(|cau| Hong { cau, can_nguoi: true })?;
    if may_dang_nhap::da_tam_dung(state, id) {
        return Err(hong("Đã tạm dừng tài khoản nên huỷ lượt đăng nhập."));
    }
    may_dang_nhap::luu_phien_tay(state, chu, &email, ho_so, &du_lieu).map_err(|ma| hong(match ma {
        may_dang_nhap::PHIEN_CUA_TAI_KHOAN_KHAC => "Phiên vừa đăng nhập là của một tài khoản khác. Đăng xuất trong cửa sổ đó rồi vào đúng tài khoản này.",
        may_dang_nhap::TAI_KHOAN_DA_XOA => "Tài khoản đã bị xoá nên không lưu phiên.",
        _ => "Chưa ghi được phiên, hãy thử lại.",
    }))?;
    Ok(may_dang_nhap::da_doi_chieu_nguoi(state, &email, &du_lieu))
}

/// Vòng nền làm mới phiên hỏng của tài khoản đã đăng nhập tay một lần. Không được thì bỏ dấu và báo người, không thử lặp.
pub(super) async fn lam_moi(state: &AppState, id: &str, module: &str, ban_ghi: &Map<String, Value>) {
    let Some(_giu) = DangChay::giu(id) else { return };
    let che = che_email(str_cua(ban_ghi, "email"));
    match luot(state, id, ban_ghi, true).await {
        Ok(_) => tracing::info!(module, email = %che, "đã tự làm mới phiên web"),
        Err(h) => {
            tracing::warn!(module, email = %che, can_nguoi = h.can_nguoi, "chưa tự làm mới được phiên web");
            if h.can_nguoi && may_dang_nhap::bo_dau_ho_so_tay(state, module, str_cua(ban_ghi, "email")).is_ok() {
                let ten = state.nha_cung_cap.nhan_cookie(module).map_or_else(|| module.to_owned(), |(n, _)| n.ten().to_owned());
                let tin = format!("{ten}: phiên của {che} đã hết và máy không tự làm mới được. Mở w2a, chọn tài khoản này rồi bấm «Đăng nhập một lần».");
                bao_noi_nhan_bao(state, &tin, "can_nguoi").await;
            }
        }
    }
}

fn xu_ly(state: &AppState, id: &str, req: &Request) -> Result<Response, LoiApi> {
    chan_khach(state, req)?;
    let phien = phien_quan_tri(state, req)?;
    let mo = req.method() == Method::POST;
    if mo {
        kiem_step_up(state, &phien)?;
    }
    let ban_ghi = tim_theo_id(&state.cau_hinh, state.bo_giai_ma.as_ref(), id)
        .map_err(|_| LoiApi::new(503_u16, "Không đọc được kho tài khoản.", Some("server_error"), None))?
        .ok_or_else(loi_khong_tim_thay)?;
    if !mo {
        let td = so_tien_do().get(id).cloned().unwrap_or(TienDo { giai_doan: "khong_co_luot", huong_dan: String::new() });
        return Ok(Json(json!({"giai_doan": td.giai_doan, "huong_dan": td.huong_dan})).into_response());
    }
    if !may_dang_nhap::co_cua_web_rieng(str_cua(&ban_ghi, "module_id").trim()) {
        return Err(LoiApi::new(400_u16, "Loại tài khoản này không có cửa web riêng.", None, Some("invalid_value")));
    }
    if str_cua(&ban_ghi, "trang_thai") == TRANG_THAI_TAM_DUNG {
        return Err(LoiApi::new(409_u16, "Tài khoản đang tạm dừng, bật lại trước đã.", None, Some("tam_dung")));
    }
    let giu = DangChay::giu(id)
        .ok_or_else(|| LoiApi::new(409_u16, "Tài khoản này đang đăng nhập dở, đợi lượt đó xong.", None, Some("dang_chay")))?;
    so_tien_do().insert(id.to_owned(), TienDo { giai_doan: "dang_chay", huong_dan: String::new() });
    let (state, id) = (state.clone(), id.to_owned());
    tokio::spawn(async move {
        let _giu = giu;
        let td = match luot(&state, &id, &ban_ghi, false).await {
            Ok(true) => TienDo { giai_doan: "thanh_cong", huong_dan: String::new() },
            Ok(false) => TienDo {
                giai_doan: "thanh_cong",
                huong_dan: "Đã nhận phiên nhưng chưa đối chiếu được là của đúng tài khoản này. Nếu anh vừa đăng nhập tài khoản khác thì gỡ phiên rồi làm lại.".to_owned(),
            },
            Err(h) => TienDo { giai_doan: "loi", huong_dan: h.cau },
        };
        so_tien_do().insert(id, td);
    });
    Ok(Json(json!({"ok": true})).into_response())
}

/// `POST` mở trình duyệt cho người dùng đăng nhập, trả ngay; `GET` hỏi tiến độ.
pub(super) async fn mo(State(state): State<AppState>, Path(id): Path<String>, req: Request) -> Response {
    xu_ly(&state, &id, &req).unwrap_or_else(IntoResponse::into_response)
}
