//! Model chat do MODULE cung cấp (trợ lý nhà trả lời ở `/v1/chat/completions`), tách khỏi sổ nhà cung cấp.
//!
//! Vì sao tách: model này đọc và điều khiển nhà, nên chỉ quản trị được thấy và gọi. Nếu đưa vào sổ nhà cung cấp (`nha_cung_cap`) thì
//! khoá khách có phạm vi `chat` hay `*`, combo và việc tự chọn model đều chạm tới được. Ở đây:
//!
//! - Danh sách: `/v1/models` chỉ thêm model này SAU khi đã dựng xong danh sách chung (kể cả combo), và chỉ cho quản trị. Combo nên
//!   không bao giờ chứa nó, và khách không thấy.
//! - Gọi: [`tim`] chỉ trả model khi người gọi đã xác thực là quản trị (khoá quản trị hoặc phiên web quản trị) VÀ `model` khớp đúng mã.
//!   Mọi trường hợp khác trả `None` để lượt chat đi tiếp đường thường, nơi mã này là model lạ: khách nhận đúng câu 404 như gõ sai
//!   tên, không lộ rằng module có cài, và không thiết bị hay công cụ nào bị chạm.
//! - Module chưa cài hoặc đã gỡ thì không có trong sổ module đang chạy, nên model không hiện và gọi cũng 404.
//!
//! Hợp đồng: thân là chat OpenAI; chỉ tin `user` cuối được dùng (module tự giữ lịch sử theo người gọi), tin hệ thống và tham số
//! lấy mẫu bị bỏ qua. Không stream: một thân `chat.completion`. Stream: khung đầu (vai) gửi ngay, rồi toàn bộ câu trả lời MỘT khúc,
//! rồi `finish_reason: stop` và `[DONE]`. Lượt hỏng giữa chừng: gửi một sự kiện lỗi rồi đóng, KHÔNG gửi `[DONE]` (như mọi nguồn khác).
//! Lượt chạy trong tác vụ riêng, nên khách ngắt kết nối không cắt ngang một việc trợ lý đang làm dở. Chỗ đồng thời đi theo tác vụ ấy:
//! còn chạy thì còn chiếm chỗ (ngắt rồi gọi lại liên tục không vượt được trần), và các lần hỏi AI bên trong dùng chung chỗ đó.

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use axum::body::Bytes;
use axum::http::{HeaderValue, header};
use axum::response::{IntoResponse, Json, Response};
use serde_json::{Value, json};

use crate::AppState;
use crate::loi::LoiApi;
use crate::module_rust::ModelChat;
use crate::nha_cung_cap::{LuongByte, chi_nhan_chu};
use crate::thoi_gian::unix_now_secs;
use crate::xac_thuc::{DanhTinh, GiuChoDongThoi, LoaiNguoiGoi};

/// Tin của người dùng dài hơn mức này bị từ chối (cùng mức với nút «Hỏi trợ lý» trên web).
const TRAN_CAU: usize = 4000;

tokio::task_local! {
    static DA_GIU_CHO: ();
}

/// Chạy `viec` tới hết trong chỗ đồng thời `giu`. Lần hỏi AI bên trong không xin thêm chỗ: lượt ngoài đứng chờ nó, nên khi đầy trần mà
/// đòi chỗ thứ hai thì lượt tự chặn chính mình.
pub(crate) async fn trong_mot_cho<F: Future>(giu: GiuChoDongThoi, viec: F) -> F::Output {
    let _giu = giu;
    DA_GIU_CHO.scope((), viec).await
}

/// Đang ở trong một lượt đã giữ chỗ bằng [`trong_mot_cho`]. Cờ không theo `tokio::spawn`: việc tách ra chạy riêng thì tự xin chỗ.
pub(crate) fn da_giu_cho() -> bool {
    DA_GIU_CHO.try_with(|()| ()).is_ok()
}

type Doi = Pin<Box<dyn Future<Output = Result<String, String>> + Send>>;

/// Model của module mà người gọi này được dùng, nếu `than["model"]` chọn đúng nó. `None` = đi đường chat thường.
pub(crate) fn tim(state: &AppState, danh_tinh: &DanhTinh, than: &Value) -> Option<Arc<dyn ModelChat>> {
    // `module:<mã>` là chính các module gọi AI qua cổng nhà (`CongNha::hoi_ai`, mang danh tính quản trị): để chúng chọn model này thì
    // trợ lý tự hỏi trợ lý. Model này chỉ dành cho người đã xác thực qua khoá hoặc phiên quản trị.
    if danh_tinh.loai != LoaiNguoiGoi::QuanTri || danh_tinh.id.starts_with("module:") {
        return None;
    }
    let model = than.get("model")?.as_str()?;
    state.module_rust.cac_model_chat().into_iter().find(|m| m.ma_model() == model)
}

/// Các mục thêm vào `/v1/models` cho quản trị.
pub(crate) fn muc_models(state: &AppState) -> Vec<Value> {
    state
        .module_rust
        .cac_model_chat()
        .into_iter()
        .map(|m| json!({"id": m.ma_model(), "object": "model", "created": 0, "owned_by": "module", "kha_nang": ["chat"], "nhan": m.nhan()}))
        .collect()
}

fn loi_dau_vao(tin: &str) -> LoiApi {
    LoiApi::new(400, tin, Some("invalid_request_error"), Some("invalid_request"))
}

/// Tin `user` cuối, dạng chữ. Khối không phải chữ (ảnh, âm thanh, tệp) bị từ chối: model này chỉ đọc lời người dùng tự gõ.
fn cau_cuoi(than: &Value) -> Result<String, LoiApi> {
    chi_nhan_chu(than)?;
    let tin = than["messages"].as_array().map_or(&[][..], Vec::as_slice);
    let nd = tin.iter().rev().find(|m| m["role"].as_str() == Some("user")).map(|m| &m["content"]);
    let chu = match nd {
        Some(Value::String(s)) => s.trim().to_string(),
        Some(Value::Array(a)) => a.iter().filter_map(|k| k["text"].as_str()).collect::<Vec<_>>().join("\n").trim().to_string(),
        _ => String::new(),
    };
    if chu.is_empty() {
        return Err(loi_dau_vao("Cần một tin «user» có chữ."));
    }
    if chu.chars().count() > TRAN_CAU {
        return Err(loi_dau_vao(&format!("Tin dài quá {TRAN_CAU} ký tự.")));
    }
    Ok(chu)
}

/// Chạy lượt trong tác vụ riêng, bắt đầu ngay, giữ chỗ tới khi xong. Tác vụ chết (panic) thì là lượt hỏng, chỗ vẫn được trả.
fn chay(m: Arc<dyn ModelChat>, nguoi: String, cau: String, giu: GiuChoDongThoi) -> Doi {
    let tac_vu = tokio::spawn(trong_mot_cho(giu, async move { m.tra_loi(&nguoi, &cau).await }));
    Box::pin(async move { tac_vu.await.unwrap_or_else(|_| Err("lượt trả lời bị ngắt".to_string())) })
}

fn ma_phan_hoi() -> String {
    format!("chatcmpl-{}", crate::kho_web::sinh_token().chars().take(24).collect::<String>())
}

fn loi_model(e: &str) -> LoiApi {
    LoiApi::new(502, e, Some("api_error"), Some("model_error"))
}

/// Trả lời một lượt chat cho model của module. Người gọi đã được [`tim`] xác nhận là quản trị.
pub(crate) async fn tra_loi(
    m: Arc<dyn ModelChat>,
    danh_tinh: &DanhTinh,
    than: &Value,
    stream: bool,
    giu: GiuChoDongThoi,
    nhip: Duration,
) -> Response {
    let cau = match cau_cuoi(than) {
        Ok(c) => c,
        Err(e) => return e.into_response(),
    };
    let (model, id) = (m.ma_model(), ma_phan_hoi());
    let doi = chay(m, danh_tinh.id.clone(), cau, giu);
    if stream {
        return crate::tuyen::phan_hoi_luong(luong_sse(model, id, doi), (), nhip);
    }
    match doi.await {
        Ok(chu) => {
            let mut resp = Json(json!({
                "id": id, "object": "chat.completion", "created": unix_now_secs(), "model": model,
                "choices": [{"index": 0, "message": {"role": "assistant", "content": chu}, "finish_reason": "stop"}],
            }))
            .into_response();
            resp.headers_mut().insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
            resp
        }
        Err(e) => loi_model(&e).into_response(),
    }
}

struct Dong {
    buoc: u8,
    id: String,
    model: String,
    luc: i64,
    doi: Option<Doi>,
}

impl Dong {
    fn khuc(&self, delta: Value, ket_thuc: Value) -> Bytes {
        let v = json!({"id": self.id, "object": "chat.completion.chunk", "created": self.luc, "model": self.model,
            "choices": [{"index": 0, "delta": delta, "finish_reason": ket_thuc}]});
        Bytes::from(format!("data: {v}\n\n"))
    }
}

/// Luồng SSE của một lượt: khung vai ngay, rồi câu trả lời, rồi `stop` và `[DONE]`. Lượt hỏng thì sự kiện lỗi và đóng, không `[DONE]`.
pub(crate) fn luong_sse(model: String, id: String, doi: Doi) -> LuongByte {
    let dau = Dong { buoc: 0, id, model, luc: unix_now_secs(), doi: Some(doi) };
    Box::pin(futures_util::stream::unfold(dau, |mut d| async move {
        let ra: Bytes = match d.buoc {
            0 => {
                d.buoc = 1;
                d.khuc(json!({"role": "assistant", "content": ""}), Value::Null)
            }
            1 => match d.doi.take()?.await {
                Ok(chu) => {
                    d.buoc = 2;
                    d.khuc(json!({"content": chu}), Value::Null)
                }
                Err(e) => {
                    tracing::warn!("model chat của module hỏng giữa luồng");
                    d.buoc = 9;
                    let loi = json!({"error": {"message": e, "type": "api_error", "code": "stream_interrupted"}});
                    Bytes::from(format!("data: {loi}\n\n"))
                }
            },
            2 => {
                d.buoc = 3;
                d.khuc(json!({}), json!("stop"))
            }
            3 => {
                d.buoc = 9;
                Bytes::from_static(b"data: [DONE]\n\n")
            }
            _ => return None,
        };
        Some((Ok::<Bytes, std::io::Error>(ra), d))
    }))
}

#[cfg(test)]
mod tests {
    use futures_util::StreamExt;

    use super::*;

    async fn doc(doi: Doi) -> String {
        let mut l = luong_sse("m/x".into(), "id1".into(), doi);
        let mut ra = String::new();
        while let Some(k) = l.next().await {
            ra.push_str(&String::from_utf8_lossy(&k.expect("khúc")));
        }
        ra
    }

    #[tokio::test]
    async fn luong_dung_dang_va_ket_thuc_bang_done() {
        let ra = doc(Box::pin(async { Ok("xin chào".to_string()) })).await;
        let su_kien: Vec<&str> = ra.split("\n\n").filter(|s| !s.is_empty()).collect();
        assert_eq!(su_kien.len(), 4, "{ra}");
        assert!(su_kien[0].contains("\"role\":\"assistant\"") && su_kien[1].contains("xin chào") && su_kien[2].contains("\"finish_reason\":\"stop\""), "{ra}");
        assert_eq!(su_kien[3], "data: [DONE]");
    }

    /// Lượt hỏng sau khi khung đầu đã đi: khách thấy sự kiện lỗi và luồng đóng, KHÔNG có [DONE] (khách không nhầm là câu đủ).
    #[tokio::test]
    async fn luot_hong_giua_luong_khong_gui_done() {
        let ra = doc(Box::pin(async { Err("hỏng".to_string()) })).await;
        assert!(ra.contains("\"role\":\"assistant\"") && ra.contains("stream_interrupted"), "{ra}");
        assert!(!ra.contains("[DONE]") && !ra.contains("\"finish_reason\":\"stop\""), "{ra}");
    }

    #[test]
    fn cau_cuoi_lay_tin_user_cuoi_va_tu_choi_tin_la() {
        let c = |v: Value| cau_cuoi(&json!({"messages": v}));
        assert_eq!(c(json!([{"role": "system", "content": "x"}, {"role": "user", "content": " a "}, {"role": "assistant", "content": "b"}, {"role": "user", "content": [{"type": "text", "text": "c"}, {"type": "text", "text": "d"}]}])).expect("hợp lệ"), "c\nd");
        assert_eq!(c(json!([{"role": "user", "content": " a "}, {"role": "assistant", "content": "b"}])).expect("hợp lệ"), "a");
        for sai in [json!([]), json!([{"role": "user", "content": "  "}]), json!([{"role": "assistant", "content": "a"}]), json!([{"role": "user", "content": [{"type": "image_url", "image_url": {"url": "x"}}]}])] {
            assert_eq!(c(sai.clone()).map_err(|e| e.ma), Err(400), "{sai}");
        }
        assert!(c(json!([{"role": "user", "content": "a".repeat(TRAN_CAU + 1)}])).is_err());
    }
}
