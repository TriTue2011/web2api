//! Model chat do MODULE cung cấp (trợ lý nhà trả lời ở `/v1/chat/completions`), tách khỏi sổ nhà cung cấp.
//!
//! Vì sao tách: model này đọc và điều khiển nhà, nên chỉ quản trị được thấy và gọi. Nếu đưa vào sổ nhà cung cấp (`nha_cung_cap`) thì
//! khoá khách có phạm vi `chat` hay `*`, combo và việc tự chọn model đều chạm tới được. Ở đây:
//!
//! - Danh sách: model này KHÔNG hiện trong danh sách nào (`/v1/models`, Ollama); mã `tro-ly/nha` vẫn gọi được như cũ.
//! - Gọi: [`tim`] chỉ trả trợ lý khi người gọi đã xác thực là quản trị: mã khớp đúng `tro-ly/nha` (dùng model trong cài đặt), hoặc
//!   phiên web quản trị chọn một model của máy AI trong nhà ([`may_trong_nha`]) với tin `user` cuối chỉ có chữ (chính model đó trả lời qua
//!   trợ lý). Khoá API gọi thẳng model trong nhà và câu kèm ảnh/tệp đi đường thường. Khách nhận đúng câu 404 như gõ sai tên.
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
use crate::kho::{MucTuXa, ThongTinSnapshot};
use crate::loi::LoiApi;
use crate::module_rust::ModelChat;
use crate::nha_cung_cap::LuongByte;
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

/// Chữ của một tin chỉ có chữ (chuỗi, hoặc các khối `text`/`refusal`); tin kèm ảnh, tệp là `None`.
fn chi_chu(tin: &Value) -> Option<String> {
    match &tin["content"] {
        Value::String(s) => Some(s.clone()),
        Value::Array(a) if !a.is_empty() && a.iter().all(|k| matches!(k["type"].as_str(), Some("text" | "refusal"))) => Some(chu_trong(a)),
        _ => None,
    }
}

fn chu_trong(khoi: &[Value]) -> String {
    khoi.iter().filter_map(|k| k["text"].as_str()).collect::<Vec<_>>().join("\n")
}

/// Câu cuối chỉ có chữ, và lời đi kèm tệp nếu tin `user` ngay trước nó có tệp. Câu kèm ảnh/tệp thì `None`: đi thẳng vào model.
fn cau_chi_chu(than: &Value) -> Option<(String, Option<String>)> {
    let tin = than["messages"].as_array()?;
    let mut nguoi = tin.iter().rev().filter(|m| m["role"].as_str() == Some("user"));
    let cau = chi_chu(nguoi.next()?)?;
    let tep = nguoi.next().filter(|m| chi_chu(m).is_none()).map(|m| m["content"].as_array().map(|a| chu_trong(a)).unwrap_or_default());
    Some((cau, tep))
}

/// Máy AI chạy trong nhà: quản trị đã khai là máy AI tại nhà VÀ mọi địa chỉ của nó đều trong mạng nhà. Chỉ xét địa chỉ thì chưa đủ:
/// cầu nối sang AI ngoài cũng hay nằm ngay trong mạng nhà. Lỗi phân giải hay quá 2 giây là không.
pub(crate) async fn may_trong_nha(may: &MucTuXa) -> bool {
    if !may.bat || !may.la_nut_gpu {
        return false;
    }
    let Ok(url) = reqwest::Url::parse(&may.base_url) else { return false };
    let (Some(host), Some(cong)) = (url.host_str(), url.port_or_known_default()) else { return false };
    let host = host.trim_start_matches('[').trim_end_matches(']');
    let Ok(Ok(ds)) = tokio::time::timeout(Duration::from_secs(2), tokio::net::lookup_host((host, cong))).await else { return false };
    let mut ds = ds.peekable();
    ds.peek().is_some() && ds.all(|a| crate::module_rust::trong_mang_nha(a.ip()))
}

/// Trợ lý mà người gọi này được dùng và model trả lời (rỗng = model trong cài đặt). `None` = đi đường chat thường.
pub(crate) async fn tim(state: &AppState, snap: &ThongTinSnapshot, danh_tinh: &DanhTinh, than: &Value) -> Option<(Arc<dyn ModelChat>, String)> {
    // `module:<mã>` là chính các module gọi AI qua cổng nhà (`CongNha::hoi_ai`, mang danh tính quản trị): để chúng chọn trợ lý thì
    // trợ lý tự hỏi trợ lý. Đường này chỉ dành cho người đã xác thực qua khoá hoặc phiên quản trị.
    if danh_tinh.loai != LoaiNguoiGoi::QuanTri || danh_tinh.id.starts_with("module:") {
        return None;
    }
    let model = than.get("model")?.as_str()?;
    let ds = state.module_rust.cac_model_chat();
    if let Some(m) = ds.iter().find(|m| m.ma_model() == model) {
        return Some((m.clone(), String::new()));
    }
    if !danh_tinh.id.starts_with("nguoi_dung:") {
        return None;
    }
    let (cau, tep) = cau_chi_chu(than)?;
    // Model phải đang bật: không thì để đường thường nói đúng lý do.
    if !crate::tuyen::tao_danh_sach_models(snap, danh_tinh).iter().any(|m| m["id"] == model) {
        return None;
    }
    if let Some(ten) = model.strip_prefix("combo/") {
        let cb = snap.combos.get(ten)?;
        let mut co_bat = false;
        for b in cb.buoc.iter().filter(|b| b.bat) {
            co_bat = true;
            let tien_to = b.model.split_once('/')?.0;
            let may = snap.tu_xa.values().find(|t| t.tien_to == tien_to)?;
            if !may_trong_nha(may).await {
                return None;
            }
        }
        if !co_bat {
            return None;
        }
    } else {
        let tien_to = model.split_once('/')?.0;
        let may = snap.tu_xa.values().find(|t| t.tien_to == tien_to)?;
        if !may_trong_nha(may).await {
            return None;
        }
    }
    let tro_ly = ds.into_iter().next()?;
    // Trợ lý chỉ nhận câu cuối, không thấy tệp của lượt trước: câu hỏi tiếp về tệp đó phải để chính model đọc.
    if let Some(truoc) = tep
        && crate::module_rust::can_mo_lai_tep(state, model, &truoc, &cau).await
    {
        return None;
    }
    Some((tro_ly, model.to_string()))
}

fn loi_dau_vao(tin: &str) -> LoiApi {
    LoiApi::new(400, tin, Some("invalid_request_error"), Some("invalid_request"))
}

/// Tin `user` cuối, dạng chữ. Khối không phải chữ (ảnh, âm thanh, tệp) ở tin cuối bị từ chối: model này chỉ đọc lời người dùng tự gõ.
fn cau_cuoi(than: &Value) -> Result<String, LoiApi> {
    let tin = than["messages"].as_array().map_or(&[][..], Vec::as_slice);
    let nd = tin.iter().rev().find(|m| m["role"].as_str() == Some("user")).map(|m| &m["content"]);
    // Chỉ xét tin cuối: ảnh/tệp ở tin cũ không chặn câu chữ mới; khối lạ ở tin cuối vẫn bị từ chối như cũ.
    if let Some(Value::Array(a)) = nd
        && let Some(k) = a.iter().find(|k| !matches!(k["type"].as_str(), Some("text" | "refusal")))
    {
        return Err(LoiApi::new(400, format!("Model này chỉ nhận chữ, không nhận «{}». Hãy chọn model khác hoặc bỏ tệp đính kèm.", k["type"].as_str().unwrap_or("khối không rõ loại").chars().take(40).collect::<String>()), Some("invalid_request_error"), Some("unsupported_content")));
    }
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
fn chay(m: Arc<dyn ModelChat>, nguoi: String, model: String, cau: String, giu: GiuChoDongThoi) -> Doi {
    let tac_vu = tokio::spawn(trong_mot_cho(giu, async move { m.tra_loi(&nguoi, &model, &cau).await }));
    Box::pin(async move { tac_vu.await.unwrap_or_else(|_| Err("lượt trả lời bị ngắt".to_string())) })
}

fn ma_phan_hoi() -> String {
    format!("chatcmpl-{}", crate::kho_web::sinh_token().chars().take(24).collect::<String>())
}

fn loi_model(e: &str) -> LoiApi {
    LoiApi::new(502, e, Some("api_error"), Some("model_error"))
}

/// Trả lời một lượt chat qua trợ lý. Người gọi đã được [`tim`] xác nhận là quản trị.
pub(crate) async fn tra_loi(
    m: Arc<dyn ModelChat>,
    model_chon: &str,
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
    // Trường `model` trong phản hồi là model người dùng đã chọn; gọi mã trợ lý thì là chính mã đó.
    let (model, id) = (if model_chon.is_empty() { m.ma_model() } else { model_chon.to_string() }, ma_phan_hoi());
    let doi = chay(m, danh_tinh.id.clone(), model_chon.to_string(), cau, giu);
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
    fn cau_chi_chu_neu_ro_luot_truoc_co_tep() {
        let anh = json!({"role": "user", "content": [{"type": "text", "text": "đây"}, {"type": "image_url", "image_url": {"url": "x"}}]});
        let chu = |s: &str| json!({"role": "user", "content": s});
        let c = |v: Value| cau_chi_chu(&json!({"messages": v}));
        let ra = |cau: &str, tep: Option<&str>| Some((cau.to_string(), tep.map(str::to_string)));
        assert!(c(json!([])).is_none() && c(json!([anh])).is_none());
        assert_eq!(c(json!([anh, {"role": "assistant", "content": "a"}, chu("b")])), ra("b", Some("đây")));
        assert_eq!(c(json!([chu("a")])), ra("a", None));
        assert_eq!(c(json!([anh, chu("a"), chu("b")])), ra("b", None));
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
