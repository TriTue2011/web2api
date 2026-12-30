//! Đổi giao thức Ollama sang các tuyến model và chat hiện có.

use std::collections::HashMap;

use axum::body::{Body, Bytes, to_bytes};
use axum::extract::{Request, State};
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Json, Response};
use futures_util::StreamExt;
use serde_json::{Value, json};

use crate::AppState;
use crate::kho::{self, ThongTinSnapshot};
use crate::loi::LoiApi;
use crate::thoi_gian::{format_iso_utc, unix_now_secs};
use crate::tuyen::{chay_chat, doc_yeu_cau_json, tao_danh_sach_models, xac_thuc_va_giu_cho};
use crate::v1_responses::{DichKhuc, co, loi_nguon, luong_su_kien, thanh_mot_khuc};
use crate::xac_thuc::{DanhTinh, LoaiNguoiGoi, kiem_tra_pham_vi};

fn sai(tin: &str) -> LoiApi {
    LoiApi::new(400, tin, None, Some("invalid_request"))
}

/// Giữ mã HTTP và các tiêu đề xác thực, giới hạn, thử lại của cổng chung.
async fn doi_loi(r: Response) -> Response {
    let (mut dau, than) = r.into_parts();
    let v: Value = to_bytes(than, 1 << 20).await.ok()
        .and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or(Value::Null);
    let tin = v["error"]["message"].as_str().or_else(|| v["error"].as_str())
        .unwrap_or("Không xử lý được yêu cầu");
    dau.headers.remove(header::CONTENT_LENGTH);
    dau.headers.insert(header::CONTENT_TYPE, HeaderValue::from_static("application/json"));
    Response::from_parts(dau, Body::from(json!({"error": tin}).to_string()))
}

pub(crate) async fn version(State(state): State<AppState>, req: Request) -> Response {
    let (_danh_tinh, _giu) = match xac_thuc_va_giu_cho(&state, &req) {
        Ok(kq) => kq,
        Err(e) => return doi_loi(e.into_response()).await,
    };
    Json(json!({"version": crate::phien_ban()})).into_response()
}

/// Chỉ giữ model chat trong danh sách mà `/v1/models` cho người gọi thấy.
fn danh_sach(state: &AppState, snap: &ThongTinSnapshot, danh_tinh: &DanhTinh) -> Vec<Value> {
    let mut ds = tao_danh_sach_models(snap, danh_tinh);
    ds.retain(|m| {
        let chat = m["kha_nang"].as_array()
            .is_none_or(|a| a.is_empty() || a.iter().any(|k| k == "chat"));
        let module = m["id"].as_str().and_then(|id| id.split_once('/'))
            .and_then(|(tien_to, _)| snap.tim_theo_tien_to(tien_to));
        chat && kiem_tra_pham_vi(danh_tinh, &["chat"], module, Some(snap)).is_ok()
    });
    if danh_tinh.loai == LoaiNguoiGoi::QuanTri {
        ds.extend(crate::v1_model_module::muc_models(state));
    }
    ds
}

fn chi_tiet() -> Value {
    json!({"parent_model": "", "format": "", "family": "", "families": [],
        "parameter_size": "", "quantization_level": ""})
}

pub(crate) async fn tags(State(state): State<AppState>, req: Request) -> Response {
    let (danh_tinh, _giu) = match xac_thuc_va_giu_cho(&state, &req) {
        Ok(kq) => kq,
        Err(e) => return doi_loi(e.into_response()).await,
    };
    let mut snap = kho::nap_snapshot_va_model(&state.cau_hinh.data_dir);
    state.nha_cung_cap.gop_vao_snapshot(&mut snap);
    let models: Vec<Value> = danh_sach(&state, &snap, &danh_tinh).iter().map(|m| {
        json!({"name": m["id"], "model": m["id"], "size": 0, "digest": "",
            "modified_at": format_iso_utc(m["created"].as_i64().unwrap_or(0)),
            "details": chi_tiet()})
    }).collect();
    Json(json!({"models": models})).into_response()
}

fn ten_model(v: Option<&Value>) -> Result<&str, LoiApi> {
    v.and_then(Value::as_str).filter(|s| !s.trim().is_empty())
        .ok_or_else(|| sai("Thiếu hoặc sai tên model"))
}

pub(crate) async fn show(State(state): State<AppState>, req: Request) -> Response {
    match thong_tin(&state, req).await {
        Ok(v) => Json(v).into_response(),
        Err(e) => doi_loi(e.into_response()).await,
    }
}

async fn thong_tin(state: &AppState, req: Request) -> Result<Value, LoiApi> {
    let yc = doc_yeu_cau_json(state, req, "/api/show", &["chat"]).await?;
    let ten = ten_model(yc.than.get("model").or_else(|| yc.than.get("name")))?;
    let ds = danh_sach(state, &yc.snap, &yc.danh_tinh);
    let muc = ds.iter().find(|m| m["id"] == ten)
        .ok_or_else(|| LoiApi::new(404, "Không tìm thấy model", None, Some("model_not_found")))?;
    let mut kha_nang = vec!["completion"];
    if muc["kha_nang"].as_array().is_some_and(|ds| ds.iter().any(|k| k == "tools")) {
        kha_nang.push("tools");
    }
    Ok(json!({"details": chi_tiet(), "model_info": {"general.name": ten},
        "capabilities": kha_nang}))
}

pub(crate) async fn chat(State(state): State<AppState>, req: Request) -> Response {
    match chay(&state, req).await {
        Ok(r) if r.status() == StatusCode::OK => r,
        Ok(r) => doi_loi(r).await,
        Err(e) => doi_loi(e.into_response()).await,
    }
}

async fn chay(state: &AppState, req: Request) -> Result<Response, LoiApi> {
    let mut yc = doc_yeu_cau_json(state, req, "/api/chat", &["chat"]).await?;
    yc.than = thanh_chat(&yc.than)?;
    let stream = yc.than["stream"] == true;
    let mut bo = BoDich::moi(ten_model(yc.than.get("model"))?, stream);
    let resp = chay_chat(state, yc).await;
    if resp.status() != StatusCode::OK {
        return Ok(resp);
    }
    let sse = resp.headers().get(header::CONTENT_TYPE).and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.starts_with("text/event-stream"));
    if stream && sse {
        // Báo lỗi đọc thân cho bộ dịch kể cả khi trước đó nguồn đã gửi lý do dừng.
        let nguon = resp.into_body().into_data_stream().map(|k| {
            Ok::<_, std::io::Error>(k.unwrap_or_else(|_| Bytes::from_static(b"\n\ndata: {\"error\":true}\n\n")))
        });
        let luong = luong_su_kien(Body::from_stream(nguon), bo).filter_map(|k| async move {
            // Bộ chuyển chung chèn chú thích SSE giữ kết nối, không phải dòng JSON.
            match k {
                Ok(b) if b.is_empty() => None,
                Ok(b) if b.contains(&b':') && b.split(|c| *c == b'\n').any(|d| d.starts_with(b":")) => {
                    let mut ra = Vec::new();
                    for d in b.split_inclusive(|c| *c == b'\n') {
                        if d.starts_with(b"{") {
                            ra.extend_from_slice(d);
                        }
                    }
                    (!ra.is_empty()).then(|| Ok(Bytes::from(ra)))
                }
                khac => Some(khac),
            }
        });
        return Ok(ndjson(Body::from_stream(luong)));
    }

    let than = to_bytes(resp.into_body(), state.cau_hinh.phan_hoi_toi_da_bytes()).await.ok();
    let khuc = than.and_then(|b| serde_json::from_slice::<Value>(&b).ok())
        .filter(|v| v["choices"][0]["message"].is_object())
        .and_then(thanh_mot_khuc)
        .ok_or_else(|| loi_nguon("Phản hồi chat của module không đúng dạng"))?;
    let mut ra = bo.mo_dau();
    bo.nap(&khuc, &mut ra);
    bo.xong();
    if stream {
        bo.ket_thuc(&mut ra);
        return Ok(ndjson(Body::from(ra)));
    }
    if bo.hong() {
        return Err(loi_nguon("Nguồn trả về lỗi chat"));
    }
    let goi = bo.cac_loi_goi().ok_or_else(|| loi_nguon("Lời gọi công cụ không hợp lệ"))?;
    let mut tin = bo.khung(&bo.chu, true);
    if !goi.is_empty() {
        tin["message"]["tool_calls"] = Value::Array(goi);
    }
    Ok(Json(tin).into_response())
}

fn ndjson(than: Body) -> Response {
    let mut r = Response::new(than);
    let h = r.headers_mut();
    h.insert(header::CONTENT_TYPE, HeaderValue::from_static("application/x-ndjson"));
    h.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    h.insert("x-accel-buffering", HeaderValue::from_static("no"));
    r
}

// ── Yêu cầu Ollama → yêu cầu chat ──

fn thanh_chat(than: &Value) -> Result<Value, LoiApi> {
    let model = ten_model(than.get("model"))?;
    let stream = match than.get("stream") {
        None => true,
        Some(Value::Bool(b)) => *b,
        _ => return Err(sai("«stream» phải là true hoặc false")),
    };
    let ds = than["messages"].as_array().filter(|a| !a.is_empty())
        .ok_or_else(|| sai("«messages» phải là danh sách không rỗng"))?;
    let mut tin = Vec::with_capacity(ds.len());
    let mut cho: Vec<(String, String)> = Vec::new();
    for m in ds {
        let vai = m["role"].as_str()
            .filter(|r| matches!(*r, "system" | "user" | "assistant" | "tool"))
            .ok_or_else(|| sai("Vai trò tin nhắn không hợp lệ"))?;
        let goi = match co(m.get("tool_calls")) {
            None => &[][..],
            Some(Value::Array(a)) if vai == "assistant" || a.is_empty() => a.as_slice(),
            _ => return Err(sai("«tool_calls» phải là danh sách của tin assistant")),
        };
        let chu = match &m["content"] {
            Value::String(s) => s.as_str(),
            Value::Null if vai == "assistant" && !goi.is_empty() => "",
            _ => return Err(sai("«content» phải là chuỗi")),
        };
        if co(m.get("images")).is_some_and(|v| !v.as_array().is_some_and(Vec::is_empty)) {
            return Err(sai("Tuyến này chưa nhận ảnh"));
        }
        let mut t = json!({"role": vai, "content": chu});
        if vai == "tool" {
            let id = m["tool_call_id"].as_str().filter(|s| !s.is_empty());
            let ten = m["tool_name"].as_str().filter(|s| !s.is_empty());
            let mut khop = cho.iter().enumerate().filter(|(_, (k, n))| {
                id.is_none_or(|s| s == k) && ten.is_none_or(|s| s == n)
            });
            let Some((vi_tri, _)) = khop.next() else {
                return Err(sai("Kết quả công cụ không khớp lời gọi"));
            };
            if id.is_none() && khop.next().is_some() {
                return Err(sai("Nhiều lời gọi công cụ cùng khớp, cần «tool_call_id»"));
            }
            let (ma, _) = cho.remove(vi_tri);
            t["tool_call_id"] = json!(ma);
        } else if !cho.is_empty() {
            return Err(sai("Thiếu kết quả công cụ của lượt trước"));
        }
        if !goi.is_empty() {
            let mut cac_goi = Vec::with_capacity(goi.len());
            for g in goi {
                let ham = &g["function"];
                let ten = ham["name"].as_str().filter(|s| !s.trim().is_empty())
                    .ok_or_else(|| sai("Lời gọi công cụ thiếu tên"))?;
                let tham_so = match &ham["arguments"] {
                    v @ Value::Object(_) => v.to_string(),
                    Value::String(s) if serde_json::from_str::<Value>(s).is_ok_and(|v| v.is_object()) => s.clone(),
                    _ => return Err(sai("«function.arguments» phải là đối tượng JSON")),
                };
                let id = g["id"].as_str().filter(|s| !s.is_empty()).map_or_else(
                    || format!("call_{:032x}", rand::random::<u128>()), str::to_string);
                if cho.iter().any(|(k, _)| k == &id) {
                    return Err(sai("Trùng mã lời gọi công cụ"));
                }
                cac_goi.push(json!({"id": id, "type": "function",
                    "function": {"name": ten, "arguments": tham_so}}));
                cho.push((id, ten.to_string()));
            }
            t["tool_calls"] = Value::Array(cac_goi);
        }
        tin.push(t);
    }
    if !cho.is_empty() {
        return Err(sai("Thiếu kết quả công cụ"));
    }

    let mut chat = json!({"model": model, "messages": tin, "stream": stream});
    if stream {
        chat["stream_options"] = json!({"include_usage": true});
    }
    if let Some(v) = co(than.get("tools")) {
        let ds = v.as_array().ok_or_else(|| sai("«tools» phải là danh sách"))?;
        let mut tools = Vec::with_capacity(ds.len());
        for t in ds {
            let f = &t["function"];
            // Hàm không tham số có thể bỏ hẳn «parameters».
            let tham_so = match co(f.get("parameters")) {
                None => json!({"type": "object", "properties": {}}),
                Some(v @ Value::Object(_)) => v.clone(),
                _ => return Err(sai("«parameters» phải là đối tượng")),
            };
            if t["type"] != "function" || !f["name"].as_str().is_some_and(|s| !s.trim().is_empty()) {
                return Err(sai("Công cụ cần loại function và tên"));
            }
            let mut ham = json!({"name": f["name"], "parameters": tham_so});
            if let Some(d) = co(f.get("description")) {
                if !d.is_string() {
                    return Err(sai("Mô tả công cụ phải là chuỗi"));
                }
                ham["description"] = d.clone();
            }
            tools.push(json!({"type": "function", "function": ham}));
        }
        if !tools.is_empty() {
            chat["tools"] = Value::Array(tools);
        }
    }
    if let Some(o) = co(than.get("options")) {
        if !o.is_object() {
            return Err(sai("«options» phải là đối tượng"));
        }
        for k in ["top_k", "min_p", "typical_p", "tfs_z", "repeat_last_n", "repeat_penalty",
            "mirostat", "mirostat_eta", "mirostat_tau", "penalize_newline"] {
            if co(o.get(k)).is_some() {
                return Err(sai(&format!("Tuyến chat chưa hỗ trợ tuỳ chọn lấy mẫu «{k}»")));
            }
        }
        for k in ["temperature", "top_p", "frequency_penalty", "presence_penalty"] {
            if let Some(v) = co(o.get(k)) {
                if !v.is_number() {
                    return Err(sai("Tuỳ chọn sinh phải là số"));
                }
                chat[k] = v.clone();
            }
        }
        for (tu, sang) in [("num_predict", "max_tokens"), ("seed", "seed")] {
            if let Some(v) = co(o.get(tu)) {
                let so = v.as_i64().ok_or_else(|| sai("«num_predict» và «seed» phải là số nguyên"))?;
                if tu != "num_predict" || so > 0 {
                    chat[sang] = json!(so);
                }
            }
        }
        if let Some(v) = co(o.get("stop")) {
            if !v.is_string() && !v.as_array().is_some_and(|a| a.iter().all(Value::is_string)) {
                return Err(sai("«stop» phải là chuỗi hoặc danh sách chuỗi"));
            }
            chat["stop"] = v.clone();
        }
    }
    match co(than.get("format")) {
        None => {}
        Some(Value::String(s)) if s.is_empty() => {}
        Some(Value::String(s)) if s == "json" => {
            chat["response_format"] = json!({"type": "json_object"});
        }
        Some(v @ Value::Object(_)) => {
            chat["response_format"] = json!({"type": "json_schema",
                "json_schema": {"name": "phan_hoi", "schema": v}});
        }
        _ => return Err(sai("«format» phải là json hoặc lược đồ JSON")),
    }
    Ok(chat)
}

// ── Khúc chat → JSON hoặc NDJSON ──

#[derive(Default)]
struct LoiGoi {
    /// Chỉ số của nguồn lúc lời gọi xuất hiện lần đầu, để xuất đúng thứ tự nguồn đã đánh.
    so: u64,
    id: String,
    ten: String,
    tham_so: String,
    /// Nguồn đã xác nhận hoàn tất riêng lời gọi này.
    da_xong: bool,
}

struct BoDich {
    model: String,
    stream: bool,
    chu: String,
    goi: Vec<LoiGoi>,
    theo_id: HashMap<String, usize>,
    theo_so: HashMap<u64, usize>,
    ly_do: Option<String>,
    vao: Option<u64>,
    ra: Option<u64>,
    xong: bool,
    loi: bool,
    da_nhan: bool,
}

impl BoDich {
    fn moi(model: &str, stream: bool) -> Self {
        Self {
            model: model.into(), stream, chu: String::new(), goi: Vec::new(),
            theo_id: HashMap::new(), theo_so: HashMap::new(), ly_do: None,
            vao: None, ra: None, xong: false, loi: false, da_nhan: false,
        }
    }

    fn khung(&self, chu: &str, xong: bool) -> Value {
        let mut v = json!({"model": self.model, "created_at": format_iso_utc(unix_now_secs()),
            "message": {"role": "assistant", "content": chu}, "done": xong});
        if xong {
            v["done_reason"] = json!(match self.ly_do.as_deref() {
                Some("length") => "length",
                Some("content_filter") => "content_filter",
                _ => "stop",
            });
            if let Some(n) = self.vao {
                v["prompt_eval_count"] = json!(n);
            }
            if let Some(n) = self.ra {
                v["eval_count"] = json!(n);
            }
        }
        v
    }

    fn phat(ra: &mut Vec<u8>, v: Value) {
        ra.extend_from_slice(v.to_string().as_bytes());
        ra.push(b'\n');
    }

    fn them_goi(&mut self, g: &Value, thu_tu: usize) {
        let so = g["index"].as_u64().unwrap_or(thu_tu as u64);
        let id = g["id"].as_str().filter(|s| !s.is_empty());
        let cu = match id {
            Some(k) => self.theo_id.get(k).copied().or_else(|| {
                self.theo_so.get(&so).copied().filter(|&i| self.goi[i].id.is_empty())
            }),
            None => self.theo_so.get(&so).copied(),
        };
        let i = cu.unwrap_or_else(|| {
            self.goi.push(LoiGoi::default());
            self.goi.len() - 1
        });
        self.theo_so.insert(so, i);
        let ham = &g["function"];
        let goi = &mut self.goi[i];
        if let Some(trang_thai) = g["status"].as_str() {
            goi.da_xong = trang_thai == "completed";
        }
        if cu.is_none() {
            goi.so = so;
        }
        if let Some(k) = id {
            goi.id = k.to_string();
            self.theo_id.insert(k.to_string(), i);
        }
        if let Some(ten) = ham["name"].as_str() {
            goi.ten.push_str(ten);
        }
        match &ham["arguments"] {
            Value::Null => {}
            Value::String(s) => goi.tham_so.push_str(s),
            v @ Value::Object(_) => goi.tham_so.push_str(&v.to_string()),
            _ => self.loi = true,
        }
    }

    /// Chỉ công bố lời gọi khi đã ghép đủ các mảnh và đọc được đối tượng tham số.
    /// Xếp theo chỉ số của nguồn, không theo thứ tự mảnh đến: mảnh của lời gọi sau có thể tới trước.
    fn cac_loi_goi(&self) -> Option<Vec<Value>> {
        // Lượt bị cắt chỉ giữ lời gọi đã hoàn chỉnh và đọc được tham số;
        // tham số rỗng thì không biết là không có hay chưa kịp gửi (các mảnh được đến xen kẽ), nên cũng bỏ;
        // lời gọi dở bị bỏ thay vì báo lỗi cả lượt.
        let ngat = matches!(self.ly_do.as_deref(), Some("length" | "content_filter"));
        let mut thu_tu: Vec<usize> = (0..self.goi.len()).filter(|&i| {
            let g = &self.goi[i];
            !ngat || (g.da_xong && !g.ten.trim().is_empty()
                && serde_json::from_str::<Value>(&g.tham_so).is_ok_and(|v| v.is_object()))
        }).collect();
        thu_tu.sort_by_key(|&i| (self.goi[i].so, i));
        thu_tu.into_iter().enumerate().map(|(i, j)| {
            let g = &self.goi[j];
            if g.ten.trim().is_empty() {
                return None;
            }
            // Công cụ không tham số: nguồn có thể gửi chuỗi rỗng hoặc không gửi gì.
            let tham_so = if g.tham_so.trim().is_empty() {
                json!({})
            } else {
                serde_json::from_str::<Value>(&g.tham_so).ok().filter(Value::is_object)?
            };
            let mut v = json!({"function": {"index": i, "name": g.ten, "arguments": tham_so}});
            if !g.id.is_empty() {
                v["id"] = json!(g.id);
            }
            Some(v)
        }).collect()
    }
}

impl DichKhuc for BoDich {
    fn mo_dau(&mut self) -> Vec<u8> {
        Vec::new()
    }

    fn nap(&mut self, khuc: &Value, ra: &mut Vec<u8>) {
        if co(khuc.get("error")).is_some() {
            self.loi = true;
            return;
        }
        if let Some(u) = co(khuc.get("usage")) {
            self.vao = u["prompt_tokens"].as_u64().or(self.vao);
            self.ra = u["completion_tokens"].as_u64().or(self.ra);
        }
        let dau = !self.da_nhan;
        self.da_nhan = true;
        let c = &khuc["choices"][0];
        let delta = &c["delta"];
        let chu = delta["content"].as_str().filter(|s| !s.is_empty())
            .or_else(|| delta["refusal"].as_str()).unwrap_or("");
        if self.stream {
            if dau || !chu.is_empty() {
                Self::phat(ra, self.khung(chu, false));
            }
        } else {
            self.chu.push_str(chu);
        }
        if let Some(v) = co(delta.get("tool_calls")) {
            let Some(ds) = v.as_array() else {
                self.loi = true;
                return;
            };
            for (i, g) in ds.iter().enumerate() {
                self.them_goi(g, i);
            }
        }
        if let Some(l) = c["finish_reason"].as_str().filter(|s| !s.is_empty()) {
            self.ly_do = Some(l.to_string());
        }
    }

    fn xong(&mut self) {
        self.xong = true;
    }

    fn hong(&self) -> bool {
        self.loi
    }

    fn ket_thuc(&mut self, ra: &mut Vec<u8>) {
        // Chưa nhận [DONE] là luồng bị cắt, kể cả khi đã có lý do dừng: không báo done=true giả.
        if self.loi || !self.da_nhan || !self.xong {
            Self::phat(ra, json!({"error": "Nguồn dừng hoặc báo lỗi giữa chừng"}));
            return;
        }
        let Some(goi) = self.cac_loi_goi() else {
            Self::phat(ra, json!({"error": "Lời gọi công cụ không hợp lệ"}));
            return;
        };
        if !goi.is_empty() {
            let mut tin = self.khung("", false);
            tin["message"]["tool_calls"] = Value::Array(goi);
            Self::phat(ra, tin);
        }
        Self::phat(ra, self.khung("", true));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loi_goi_xep_theo_chi_so_nguon_khong_theo_thu_tu_manh_den() {
        let mut bo = BoDich::moi("m", false);
        let mut ra = Vec::new();
        // Mảnh đầu của lời gọi index 1 tới trước mảnh của lời gọi index 0.
        for (so, ten) in [(1, "sau"), (0, "truoc")] {
            bo.nap(&json!({"choices": [{"delta": {"tool_calls": [
                {"index": so, "id": format!("call_{so}"), "function": {"name": ten, "arguments": "{}"}}
            ]}}]}), &mut ra);
        }
        let goi = bo.cac_loi_goi().expect("lời gọi");
        let ten: Vec<Value> = goi.iter().map(|g| g["function"]["name"].clone()).collect();
        let chi_so: Vec<Value> = goi.iter().map(|g| g["function"]["index"].clone()).collect();
        assert_eq!(ten, [json!("truoc"), json!("sau")]);
        assert_eq!(chi_so, [json!(0), json!(1)]);
    }

    #[test]
    fn ket_qua_cung_ten_can_ma_loi_goi() {
        let mut yc = json!({"model": "m", "messages": [
            {"role": "assistant", "tool_calls": [
                {"id": "a", "function": {"name": "doc_nhiet_do", "arguments": {"phong": "khach"}}},
                {"id": "b", "function": {"name": "doc_nhiet_do", "arguments": {"phong": "ngu"}}}
            ]},
            {"role": "tool", "tool_name": "doc_nhiet_do", "content": "24"},
            {"role": "tool", "tool_name": "doc_nhiet_do", "content": "28"}
        ]});
        assert_eq!(thanh_chat(&yc).expect_err("không được đoán mã").ma, 400);
        yc["messages"][1]["tool_call_id"] = json!("b");
        let chat = thanh_chat(&yc).expect("đã phân biệt được hai lời gọi");
        assert_eq!(chat["messages"][1]["tool_call_id"], "b");
        assert_eq!(chat["messages"][2]["tool_call_id"], "a");
    }

    #[test]
    fn khong_phat_loi_goi_khi_nguon_ngat_sinh() {
        for ly_do in ["length", "content_filter"] {
            let mut bo = BoDich::moi("m", true);
            let mut ra = bo.mo_dau();
            bo.nap(&json!({"choices": [{"delta": {"tool_calls": [
                {"index": 0, "id": "a", "function": {"name": "doc_nhiet_do", "arguments": ""}}
            ]}}]}), &mut ra);
            bo.nap(&json!({"choices": [{"delta": {}, "finish_reason": ly_do}]}), &mut ra);
            bo.xong();
            bo.ket_thuc(&mut ra);
            let ds: Vec<Value> = serde_json::Deserializer::from_slice(&ra).into_iter()
                .collect::<Result<_, _>>().expect("NDJSON");
            assert!(ds.iter().all(|v| v["message"].get("tool_calls").is_none()));
            let cuoi = ds.last().expect("dòng cuối");
            assert_eq!(cuoi["done"], true);
            assert_eq!(cuoi["done_reason"], ly_do);
        }
    }

    #[tokio::test]
    async fn luong_khong_phat_loi_goi_khi_nguon_ngat_sinh() {
        for ly_do in ["length", "content_filter", "tool_calls"] {
            let dau = json!({"choices": [{"delta": {"tool_calls": [
                {"index": 0, "id": "a", "function": {"name": "doc_nhiet_do", "arguments": ""}}
            ]}}]});
            let cuoi = json!({"choices": [{"delta": {}, "finish_reason": ly_do}]});
            let nguon = Body::from(format!("data: {dau}\n\ndata: {cuoi}\n\ndata: [DONE]\n\n"));
            let luong = luong_su_kien(nguon, BoDich::moi("m", true));
            let ra = to_bytes(Body::from_stream(luong), 1 << 20).await.expect("đọc luồng");
            let ds: Vec<Value> = std::str::from_utf8(&ra).expect("UTF-8").lines()
                .filter(|d| d.starts_with('{'))
                .map(|d| serde_json::from_str(d).expect("JSON")).collect();
            let goi: Vec<_> = ds.iter().filter_map(|v| v["message"].get("tool_calls")).collect();
            let dong_cuoi = ds.last().expect("dòng cuối");
            assert_eq!(dong_cuoi["done"], true);
            if ly_do == "tool_calls" {
                assert_eq!(goi.len(), 1);
                assert_eq!(goi[0][0]["function"]["arguments"], json!({}));
                assert_eq!(dong_cuoi["done_reason"], "stop");
            } else {
                assert!(goi.is_empty(), "{ly_do}");
                assert_eq!(dong_cuoi["done_reason"], ly_do);
            }
        }
    }

    #[test]
    fn khong_phat_loi_goi_khi_nguon_ngat_sinh_khong_stream() {
        for ly_do in ["length", "content_filter", "tool_calls"] {
            let khuc = thanh_mot_khuc(json!({"choices": [{"index": 0, "message": {
                "role": "assistant", "content": null, "tool_calls": [
                    {"id": "a", "type": "function", "function": {"name": "doc_nhiet_do", "arguments": ""}}
                ]
            }, "finish_reason": ly_do}]})).expect("phản hồi chat");
            let mut bo = BoDich::moi("m", false);
            let mut ra = bo.mo_dau();
            bo.nap(&khuc, &mut ra);
            bo.xong();
            assert!(!bo.hong());
            let goi = bo.cac_loi_goi().expect("lời gọi");
            let tin = bo.khung(&bo.chu, true);
            if ly_do == "tool_calls" {
                assert_eq!(goi.len(), 1);
                assert_eq!(goi[0]["function"]["arguments"], json!({}));
                assert_eq!(tin["done_reason"], "stop");
            } else {
                assert!(goi.is_empty(), "{ly_do}");
                assert_eq!(tin["done_reason"], ly_do);
            }
        }
    }

    #[test]
    fn giu_loi_goi_da_xong_khi_nguon_ngat_sinh() {
        for ly_do in ["length", "content_filter"] {
            // Cả hai có tham số hợp lệ nhưng nguồn chỉ xác nhận lời gọi đầu.
            let mut bo = BoDich::moi("m", false);
            let mut ra = bo.mo_dau();
            for (so, id, phong) in [(0, "a", "khach"), (1, "b", "ngu")] {
                bo.nap(&json!({"choices": [{"delta": {"tool_calls": [
                    {"index": so, "id": id, "function": {"name": "doc_nhiet_do",
                        "arguments": format!("{{\"phong\":\"{phong}\"}}")}}
                ]}}]}), &mut ra);
            }
            bo.nap(&json!({"choices": [{"delta": {"tool_calls": [
                {"index": 0, "id": "a", "status": "completed"}
            ]}}]}), &mut ra);
            bo.nap(&json!({"choices": [{"delta": {}, "finish_reason": ly_do}]}), &mut ra);
            bo.xong();
            let goi = bo.cac_loi_goi().expect("lời gọi");
            assert_eq!(goi.len(), 1, "{ly_do}");
            assert_eq!(goi[0]["id"], "a");
            assert_eq!(goi[0]["function"]["index"], 0);
            assert_eq!(goi[0]["function"]["arguments"], json!({"phong": "khach"}));
            assert_eq!(bo.khung("", true)["done_reason"], ly_do);

            // Nguồn xác nhận lời gọi rồi mới chuyển sang phần chữ.
            let mut bo = BoDich::moi("m", false);
            let mut ra = bo.mo_dau();
            bo.nap(&json!({"choices": [{"delta": {"tool_calls": [
                {"index": 0, "id": "a", "status": "completed", "function": {"name": "doc_nhiet_do",
                    "arguments": "{\"phong\":\"khach\"}"}}
            ]}}]}), &mut ra);
            bo.nap(&json!({"choices": [{"delta": {"content": "Đang đọc"}}]}), &mut ra);
            bo.nap(&json!({"choices": [{"delta": {}, "finish_reason": ly_do}]}), &mut ra);
            bo.xong();
            let goi = bo.cac_loi_goi().expect("lời gọi");
            assert_eq!(goi.len(), 1, "{ly_do}");
            assert_eq!(goi[0]["id"], "a");
        }
    }

    #[test]
    fn chuyen_sang_chu_khong_xac_nhan_loi_goi() {
        for ly_do in ["length", "content_filter"] {
            let mut bo = BoDich::moi("m", false);
            let mut ra = bo.mo_dau();
            bo.nap(&json!({"choices": [{"delta": {"tool_calls": [
                {"index": 0, "id": "a", "function": {"name": "doc_nhiet_do",
                    "arguments": "{\"phong\":\"khach\"}"}}
            ]}}]}), &mut ra);
            bo.nap(&json!({"choices": [{"delta": {"content": "Đang đọc"}}]}), &mut ra);
            bo.nap(&json!({"choices": [{"delta": {}, "finish_reason": ly_do}]}), &mut ra);
            bo.xong();
            assert!(bo.cac_loi_goi().expect("lời gọi").is_empty());
            assert_eq!(bo.chu, "Đang đọc");
            assert_eq!(bo.khung("", true)["done_reason"], ly_do);
        }
    }

    #[test]
    fn luot_bi_cat_bo_loi_goi_chua_nhan_tham_so_du_da_thay_loi_goi_sau() {
        let mut bo = BoDich::moi("m", true);
        let mut ra = bo.mo_dau();
        for (so, id, tham_so) in [(0, "a", ""), (1, "b", "{\"phong\":")] {
            bo.nap(&json!({"choices": [{"delta": {"tool_calls": [
                {"index": so, "id": id, "function": {"name": "doc_nhiet_do", "arguments": tham_so}}
            ]}}]}), &mut ra);
        }
        bo.nap(&json!({"choices": [{"delta": {}, "finish_reason": "length"}]}), &mut ra);
        bo.xong();
        assert!(bo.cac_loi_goi().expect("lời gọi").is_empty());
    }

    #[test]
    fn loi_goi_khong_tham_so_khi_nguon_hoan_tat() {
        let mut bo = BoDich::moi("m", true);
        let mut ra = bo.mo_dau();
        bo.nap(&json!({"choices": [{"delta": {"tool_calls": [
            {"index": 0, "id": "a", "function": {"name": "doc_nhiet_do", "arguments": ""}}
        ]}}]}), &mut ra);
        bo.nap(&json!({"choices": [{"delta": {}, "finish_reason": "tool_calls"}]}), &mut ra);
        bo.xong();
        bo.ket_thuc(&mut ra);
        let ds: Vec<Value> = serde_json::Deserializer::from_slice(&ra).into_iter()
            .collect::<Result<_, _>>().expect("NDJSON");
        let goi = ds.iter().find_map(|v| v["message"].get("tool_calls")).expect("lời gọi");
        assert_eq!(goi[0]["function"]["arguments"], json!({}));
        assert_eq!(ds.last().expect("dòng cuối")["done"], true);
    }

    #[tokio::test]
    async fn luong_tra_loi_tu_choi_thanh_chu() {
        let nguon = Body::from(concat!(
            "data: {\"choices\":[{\"delta\":{\"refusal\":\"Không \"}}]}\n\n",
            "data: {\"choices\":[{\"delta\":{\"content\":\"\",\"refusal\":\"thể.\"}}]}\n\n",
            "data: {\"choices\":[{\"delta\":{},\"finish_reason\":\"stop\"}]}\n\n",
            "data: [DONE]\n\n"
        ));
        let luong = luong_su_kien(nguon, BoDich::moi("m", true));
        let ra = to_bytes(Body::from_stream(luong), 1 << 20).await.expect("đọc luồng");
        let ds: Vec<Value> = std::str::from_utf8(&ra).expect("UTF-8").lines()
            .filter(|d| d.starts_with('{'))
            .map(|d| serde_json::from_str(d).expect("JSON")).collect();
        let chu: String = ds.iter().filter_map(|v| v["message"]["content"].as_str()).collect();
        assert_eq!(chu, "Không thể.");
        assert_eq!(ds.last().expect("dòng cuối")["done"], true);
    }

    #[test]
    fn khong_bo_im_tuy_chon_lay_mau() {
        let mut yc = json!({"model": "m", "messages": [{"role": "user", "content": "Thử"}],
            "options": {"top_p": 0.8, "temperature": 0.2, "seed": 7}});
        let chat = thanh_chat(&yc).expect("tuỳ chọn được hỗ trợ");
        assert_eq!(chat["top_p"], 0.8);
        assert_eq!(chat["temperature"], 0.2);
        assert_eq!(chat["seed"], 7);
        for k in ["top_k", "min_p", "repeat_penalty"] {
            yc["options"] = json!({(k): 1});
            let e = thanh_chat(&yc).expect_err("phải báo tuỳ chọn không hỗ trợ");
            assert_eq!((e.ma, e.code.as_deref()), (400, Some("invalid_request")));
        }
    }
}
