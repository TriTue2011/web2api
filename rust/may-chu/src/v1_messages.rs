//! `POST /v1/messages`: dịch chuẩn Messages của Anthropic sang lượt chat sẵn có rồi dịch ngược kết quả, để công cụ viết cho
//! Claude dùng được mọi model trò chuyện của w2a. Cùng cách làm với [`crate::v1_responses`].
//!
//! Công cụ chạy phía Anthropic (`code_execution_…`) trả 400: ở đây không có gì chạy chúng. Riêng `web_search_…` đi kèm công cụ khác thì bỏ qua.

use std::collections::HashMap;

use axum::body::{Body, to_bytes};
use axum::extract::{Request, State};
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Json, Response};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as B64;
use serde_json::{Map, Value, json};

use crate::AppState;
use crate::loi::LoiApi;
use crate::tuyen::{chay_chat, doc_yeu_cau_json};
use crate::v1_responses::{DichKhuc, co, loi_nguon, luong_su_kien, phan_hoi_sse, thanh_mot_khuc};

const DUONG: &str = "/v1/messages";

pub async fn v1_messages(State(state): State<AppState>, mut req: Request) -> Response {
    // Thư viện của Anthropic gửi khoá ở `x-api-key`; cổng xác thực chung đọc `Authorization`.
    if !req.headers().contains_key(header::AUTHORIZATION)
        && let Some(mut v) = req.headers().get("x-api-key").and_then(|k| HeaderValue::from_str(&format!("Bearer {}", k.to_str().ok()?)).ok())
    {
        v.set_sensitive(true);
        req.headers_mut().insert(header::AUTHORIZATION, v);
    }
    match chay(&state, req).await {
        Ok(r) if r.status() == StatusCode::OK => r,
        Ok(r) => doi_loi(r).await,
        Err(e) => doi_loi(e.into_response()).await,
    }
}

async fn chay(state: &AppState, req: Request) -> Result<Response, LoiApi> {
    let mut yc = doc_yeu_cau_json(state, req, DUONG, &["chat"]).await?;
    yc.than = thanh_chat(&yc.than)?;
    let stream = yc.than["stream"] == true;
    let mut bo = BoDich::moi(yc.than["model"].as_str().unwrap_or(""));
    let resp = chay_chat(state, yc).await;
    if resp.status() != StatusCode::OK {
        return Ok(resp);
    }
    let kieu = resp.headers().get(header::CONTENT_TYPE).and_then(|v| v.to_str().ok()).unwrap_or("");
    if stream && kieu.starts_with("text/event-stream") {
        return Ok(phan_hoi_sse(Body::from_stream(luong_su_kien(resp.into_body(), bo))));
    }
    let than = to_bytes(resp.into_body(), state.cau_hinh.phan_hoi_toi_da_bytes()).await.ok();
    let khuc = than.and_then(|b| serde_json::from_slice(&b).ok()).and_then(thanh_mot_khuc);
    let khuc = khuc.ok_or_else(|| loi_nguon("Phản hồi chat của module không đúng dạng"))?;
    let mut ra = bo.mo_dau();
    bo.nap(&khuc, &mut ra);
    bo.xong();
    if !stream {
        if let Some(tin) = &bo.loi {
            return Err(loi_nguon(tin));
        }
        return Ok(Json(bo.tin()?).into_response());
    }
    bo.ket_thuc(&mut ra);
    Ok(phan_hoi_sse(Body::from(ra)))
}

/// Lỗi khuôn OpenAI → khuôn Anthropic, giữ nguyên mã và mọi tiêu đề (`Retry-After`, `Allow`).
async fn doi_loi(r: Response) -> Response {
    let (mut dau, than) = r.into_parts();
    let v: Value = to_bytes(than, 1 << 20).await.ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or(Value::Null);
    let loai = match dau.status.as_u16() {
        401 => "authentication_error",
        403 => "permission_error",
        404 => "not_found_error",
        413 => "request_too_large",
        429 => "rate_limit_error",
        400..=499 => "invalid_request_error",
        529 | 503 => "overloaded_error",
        _ => "api_error",
    };
    dau.headers.remove(header::CONTENT_LENGTH);
    let tin = v["error"]["message"].as_str().unwrap_or("Lỗi không rõ");
    (dau.status, dau.headers, json!({"type": "error", "error": {"type": loai, "message": tin}}).to_string()).into_response()
}

// ── Yêu cầu Messages → yêu cầu chat ──

fn sai(tin: impl Into<String>) -> LoiApi {
    LoiApi::new(400, tin, None, Some("invalid_request"))
}

fn thanh_chat(than: &Value) -> Result<Value, LoiApi> {
    let stream = match co(than.get("stream")) {
        None => false,
        Some(Value::Bool(b)) => *b,
        Some(_) => return Err(sai("Trường «stream» phải là true hoặc false")),
    };
    let mut tin = Vec::new();
    if let Some(s) = co(than.get("system")) {
        let chu = chu_cua(s).ok_or_else(|| sai("«system» phải là chuỗi hoặc danh sách khối chữ"))?;
        if !chu.is_empty() {
            tin.push(json!({"role": "system", "content": chu}));
        }
    }
    for m in than["messages"].as_array().filter(|a| !a.is_empty()).ok_or_else(|| sai("Thiếu «messages»"))? {
        them_tin(&mut tin, m)?;
    }
    let mut chat = Map::new();
    for (tu, sang) in [("model", "model"), ("max_tokens", "max_tokens"), ("temperature", "temperature"), ("top_p", "top_p"), ("stop_sequences", "stop")] {
        if let Some(v) = co(than.get(tu)) {
            chat.insert(sang.into(), v.clone());
        }
    }
    // Như ở `v1_responses`: tìm web đứng cạnh công cụ của bên gọi thì bỏ mục đó, đứng một mình thì báo không có.
    let ds = than["tools"].as_array().map_or(&[][..], Vec::as_slice);
    let co_ham = ds.iter().any(|t| t["type"].as_str().is_none_or(|k| k == "custom"));
    let bo = |t: &&Value| co_ham && t["type"].as_str().is_some_and(|k| k.starts_with("web_search"));
    let tools = ds.iter().filter(|t| !bo(t)).map(doi_cong_cu).collect::<Result<Vec<_>, _>>()?;
    if !tools.is_empty() {
        chat.insert("tools".into(), Value::Array(tools));
        let chon = &than["tool_choice"];
        let doi = match chon["type"].as_str() {
            None | Some("auto") => json!("auto"),
            Some("any") => json!("required"),
            Some("none") => json!("none"),
            Some("tool") if chon["name"].is_string() => json!({"type": "function", "function": {"name": chon["name"]}}),
            Some(_) => return Err(sai("«tool_choice.type» phải là auto, any, none hoặc tool kèm «name»")),
        };
        chat.insert("tool_choice".into(), doi);
        if chon["disable_parallel_tool_use"] == true {
            chat.insert("parallel_tool_calls".into(), json!(false));
        }
    }
    chat.insert("messages".into(), Value::Array(tin));
    chat.insert("stream".into(), json!(stream));
    if stream {
        chat.insert("stream_options".into(), json!({"include_usage": true}));
    }
    Ok(Value::Object(chat))
}

/// Chuỗi, hoặc danh sách toàn khối chữ.
fn chu_cua(v: &Value) -> Option<String> {
    match v {
        Value::String(s) => Some(s.clone()),
        Value::Array(ds) => Some(ds.iter().map(|k| k["text"].as_str()).collect::<Option<Vec<_>>>()?.join("\n")),
        _ => None,
    }
}

fn doi_cong_cu(t: &Value) -> Result<Value, LoiApi> {
    if t["type"].as_str().is_some_and(|k| k != "custom") {
        return Err(sai(format!("Công cụ loại «{}» chưa hỗ trợ: chỉ nhận công cụ do bên gọi tự chạy", t["type"].as_str().unwrap_or("").chars().take(40).collect::<String>())));
    }
    if !t["name"].is_string() || !t["input_schema"].is_object() {
        return Err(sai("Mỗi công cụ cần «name» và «input_schema»"));
    }
    let mut ham = json!({"name": t["name"], "parameters": t["input_schema"]});
    if let Some(d) = co(t.get("description")) {
        ham["description"] = d.clone();
    }
    Ok(json!({"type": "function", "function": ham}))
}

fn them_tin(tin: &mut Vec<Value>, m: &Value) -> Result<(), LoiApi> {
    let vai = m["role"].as_str().filter(|r| matches!(*r, "user" | "assistant" | "system")).ok_or_else(|| sai("«role» phải là user hoặc assistant"))?;
    let khoi = match &m["content"] {
        Value::String(s) => {
            tin.push(json!({"role": vai, "content": s}));
            return Ok(());
        }
        Value::Array(ds) => ds,
        _ => return Err(sai("«content» phải là chuỗi hoặc danh sách khối")),
    };
    let (mut phan, mut goi, mut tep_rieng) = (Vec::new(), Vec::new(), Vec::new());
    for k in khoi {
        match k["type"].as_str().unwrap_or("") {
            // Kết quả công cụ là tin riêng ở chuẩn chat, và phải đứng ngay sau lượt gọi.
            "tool_result" => {
                let (nd, tep) = ket_qua_cong_cu(k)?;
                tin.push(json!({"role": "tool", "tool_call_id": k["tool_use_id"].as_str().ok_or_else(|| sai("«tool_result» thiếu «tool_use_id»"))?, "content": nd}));
                tep_rieng.extend(tep);
            }
            "tool_use" => goi.push(json!({
                "id": k["id"].as_str().ok_or_else(|| sai("«tool_use» thiếu «id»"))?, "type": "function",
                "function": {"name": k["name"].as_str().ok_or_else(|| sai("«tool_use» thiếu «name»"))?, "arguments": k["input"].to_string()}
            })),
            // Suy nghĩ của lượt trước: chuẩn chat không có chỗ nhận lại.
            "thinking" | "redacted_thinking" => {}
            _ => phan.push(doi_khoi(k)?),
        }
    }
    if !tep_rieng.is_empty() {
        tin.push(json!({"role": "user", "content": tep_rieng}));
    }
    if phan.is_empty() && goi.is_empty() {
        return Ok(());
    }
    let toan_chu = phan.iter().all(|p| p["type"] == "text");
    let nd = if phan.is_empty() {
        Value::Null
    } else if toan_chu {
        json!(phan.iter().filter_map(|p| p["text"].as_str()).collect::<Vec<_>>().join("\n"))
    } else {
        Value::Array(phan)
    };
    let mut t = json!({"role": vai, "content": nd});
    if !goi.is_empty() {
        t["tool_calls"] = Value::Array(goi);
    }
    tin.push(t);
    Ok(())
}

/// Chữ của kết quả công cụ; ảnh và tệp trong đó chuyển sang tin người dùng ngay sau, vì tin `tool` của chuẩn chat chỉ nhận chữ.
fn ket_qua_cong_cu(k: &Value) -> Result<(String, Vec<Value>), LoiApi> {
    let (mut chu, mut tep) = (Vec::new(), Vec::new());
    match &k["content"] {
        Value::Null => {}
        Value::String(s) => chu.push(s.clone()),
        Value::Array(ds) => {
            for k in ds {
                // Tài liệu chữ trong kết quả công cụ ở lại tin công cụ, đúng chỗ của nó.
                if let ("document", "text", Some(c)) = (k["type"].as_str().unwrap_or(""), k["source"]["type"].as_str().unwrap_or(""), k["source"]["data"].as_str()) {
                    chu.push(c.to_string());
                    continue;
                }
                let p = doi_khoi(k)?;
                match p["text"].as_str() {
                    Some(c) => chu.push(c.to_string()),
                    None => tep.push(p),
                }
            }
        }
        _ => return Err(sai("«content» của «tool_result» phải là chuỗi hoặc danh sách khối")),
    }
    let dau = if k["is_error"] == true { "Lỗi: " } else { "" };
    Ok((format!("{dau}{}", chu.join("\n")), tep))
}

fn doi_khoi(k: &Value) -> Result<Value, LoiApi> {
    let n = &k["source"];
    let du_lieu = || Some(format!("data:{};base64,{}", n["media_type"].as_str()?, n["data"].as_str()?));
    let ra = match (k["type"].as_str().unwrap_or(""), n["type"].as_str().unwrap_or("")) {
        ("text", _) => k["text"].as_str().map(|t| json!({"type": "text", "text": t})),
        ("image", "base64") => du_lieu().map(|u| json!({"type": "image_url", "image_url": {"url": u}})),
        ("image", "url") => n["url"].as_str().map(|u| json!({"type": "image_url", "image_url": {"url": u}})),
        ("document", "base64") => {
            let ten = k["title"].as_str().unwrap_or("tai-lieu.pdf");
            du_lieu().map(|u| json!({"type": "file", "file": {"filename": ten, "file_data": u}}))
        }
        // Vẫn là TỆP, không hoà vào lời người dùng: bước đọc tệp chung mới gắn nhãn, và nơi không nhận tệp thì từ chối được.
        ("document", "text") => n["data"].as_str().map(|t| {
            let ten = k["title"].as_str().unwrap_or("tai-lieu.txt");
            json!({"type": "file", "file": {"filename": ten, "file_data": format!("data:text/plain;base64,{}", B64.encode(t))}})
        }),
        _ => None,
    };
    ra.ok_or_else(|| sai(format!("Khối «{}» thiếu dữ liệu hoặc chưa hỗ trợ", k["type"].as_str().unwrap_or("").chars().take(40).collect::<String>())))
}

// ── Kết quả chat → tin và chuỗi sự kiện Messages ──

enum Khoi {
    Chu(String),
    Goi { id: String, ten: String, tham_so: Vec<String> },
}

struct BoDich {
    id: String,
    model: String,
    khoi: Vec<Khoi>,
    /// Từ lời gọi đầu tiên, chờ đủ mảnh để phát từng khối theo thứ tự.
    cho: Vec<Khoi>,
    goi_theo_id: HashMap<String, usize>,
    vi_tri_goi: HashMap<i64, usize>,
    dang_mo: bool,
    tu_choi: bool,
    ly_do: Option<String>,
    xong: bool,
    /// (vào, ra). Nguồn web không báo số token thì để 0, vì chuẩn này bắt buộc là số.
    token: (u64, u64),
    loi: Option<String>,
}

impl BoDich {
    fn moi(model: &str) -> Self {
        Self {
            id: format!("msg_{:032x}", rand::random::<u128>()),
            model: model.into(),
            khoi: Vec::new(),
            cho: Vec::new(),
            goi_theo_id: HashMap::new(),
            vi_tri_goi: HashMap::new(),
            dang_mo: false,
            tu_choi: false,
            ly_do: None,
            xong: false,
            token: (0, 0),
            loi: None,
        }
    }

    fn phat(ra: &mut Vec<u8>, ten: &str, mut v: Value) {
        v["type"] = json!(ten);
        ra.extend_from_slice(format!("event: {ten}\ndata: {v}\n\n").as_bytes());
    }

    fn ly_do_dung(&self) -> &'static str {
        match self.ly_do.as_deref() {
            Some("length") => "max_tokens",
            Some("content_filter") => "refusal",
            _ if self.tu_choi => "refusal",
            _ if self.khoi.iter().chain(&self.cho).any(|k| matches!(k, Khoi::Goi { .. })) => "tool_use",
            _ => "end_turn",
        }
    }

    fn tin(&self) -> Result<Value, LoiApi> {
        let mut nd = Vec::new();
        for k in self.khoi.iter().chain(&self.cho) {
            nd.push(match k {
                Khoi::Chu(c) => json!({"type": "text", "text": c}),
                Khoi::Goi { id, ten, tham_so } => {
                    // Hết token giữa tham số là lượt bị cắt, không phải lỗi nguồn:
                    // giữ chữ đã sinh và khối tool_use với input rỗng, stop_reason
                    // max_tokens cho khách biết tham số chưa đủ.
                    let input = match serde_json::from_str::<Value>(&tham_so.concat()) {
                        Ok(v) if v.is_object() => v,
                        _ if self.ly_do.as_deref() == Some("length") => json!({}),
                        _ => return Err(loi_nguon("Tham số công cụ của nguồn không phải JSON đối tượng")),
                    };
                    json!({"type": "tool_use", "id": id, "name": ten, "input": input})
                }
            });
        }
        Ok(self.khung_tin(nd))
    }

    fn khung_tin(&self, nd: Vec<Value>) -> Value {
        json!({
            "id": self.id, "type": "message", "role": "assistant", "model": self.model, "content": nd,
            "stop_reason": self.ly_do_dung(), "stop_sequence": null,
            "usage": {"input_tokens": self.token.0, "output_tokens": self.token.1}
        })
    }

    fn dong(&mut self, ra: &mut Vec<u8>) {
        if std::mem::take(&mut self.dang_mo) {
            Self::phat(ra, "content_block_stop", json!({"index": self.khoi.len() - 1}));
        }
    }

    fn mo(&mut self, k: Khoi, ra: &mut Vec<u8>) {
        self.dong(ra);
        let dau = match &k {
            Khoi::Chu(_) => json!({"type": "text", "text": ""}),
            Khoi::Goi { id, ten, .. } => json!({"type": "tool_use", "id": id, "name": ten, "input": {}}),
        };
        Self::phat(ra, "content_block_start", json!({"index": self.khoi.len(), "content_block": dau}));
        self.khoi.push(k);
        self.dang_mo = true;
    }

    fn them_goi(&mut self, tc: &Value, ra: &mut Vec<u8>) {
        let so = tc["index"].as_i64().unwrap_or(0);
        let id_moi = tc["id"].as_str().filter(|s| !s.is_empty());
        let cu = match id_moi {
            Some(id) => self.goi_theo_id.get(id),
            None => self.vi_tri_goi.get(&so),
        }.copied();
        let i = if let Some(i) = cu {
            self.vi_tri_goi.entry(so).or_insert(i);
            i
        } else {
            self.dong(ra);
            let i = self.cho.len();
            let id = id_moi.map_or_else(|| format!("toolu_{:032x}", rand::random::<u128>()), str::to_string);
            self.goi_theo_id.insert(id.clone(), i);
            self.cho.push(Khoi::Goi {
                id,
                ten: tc["function"]["name"].as_str().unwrap_or("").to_string(),
                tham_so: Vec::new(),
            });
            // Chỉ lời gọi mới được thay chủ của chỉ số.
            self.vi_tri_goi.insert(so, i);
            i
        };
        if let Khoi::Goi { tham_so, .. } = &mut self.cho[i]
            && let Some(them) = tc["function"]["arguments"].as_str().filter(|s| !s.is_empty())
        {
            tham_so.push(them.to_string());
        }
    }

    fn them_chu(&mut self, chu: &str, ra: &mut Vec<u8>) {
        if !self.cho.is_empty() {
            if let Some(Khoi::Chu(c)) = self.cho.last_mut() {
                c.push_str(chu);
            } else {
                self.cho.push(Khoi::Chu(chu.to_string()));
            }
            return;
        }
        if !(self.dang_mo && matches!(self.khoi.last(), Some(Khoi::Chu(_)))) {
            self.mo(Khoi::Chu(String::new()), ra);
        }
        if let Some(Khoi::Chu(c)) = self.khoi.last_mut() {
            c.push_str(chu);
        }
        Self::phat(ra, "content_block_delta", json!({"index": self.khoi.len() - 1, "delta": {"type": "text_delta", "text": chu}}));
    }
}

impl DichKhuc for BoDich {
    fn mo_dau(&mut self) -> Vec<u8> {
        let mut ra = Vec::new();
        let mut tin = self.khung_tin(Vec::new());
        tin["stop_reason"] = Value::Null;
        Self::phat(&mut ra, "message_start", json!({"message": tin}));
        ra
    }

    fn nap(&mut self, khuc: &Value, ra: &mut Vec<u8>) {
        if let Some(e) = co(khuc.get("error")) {
            self.loi = Some(e["message"].as_str().unwrap_or("Nguồn báo lỗi giữa chừng").to_string());
            return;
        }
        if let Some(u) = co(khuc.get("usage")) {
            self.token = (u["prompt_tokens"].as_u64().unwrap_or(0), u["completion_tokens"].as_u64().unwrap_or(0));
        }
        let Some(c) = khuc["choices"].get(0) else { return };
        if let Some(chu) = c["delta"]["refusal"].as_str().filter(|s| !s.is_empty()) {
            self.tu_choi = true;
            self.them_chu(chu, ra);
        }
        if let Some(chu) = c["delta"]["content"].as_str().filter(|s| !s.is_empty()) {
            self.them_chu(chu, ra);
        }
        for tc in c["delta"]["tool_calls"].as_array().into_iter().flatten() {
            self.them_goi(tc, ra);
        }
        if let Some(l) = c["finish_reason"].as_str() {
            self.ly_do = Some(l.to_string());
        }
    }

    fn xong(&mut self) {
        self.xong = true;
    }

    fn hong(&self) -> bool {
        self.loi.is_some()
    }

    fn ket_thuc(&mut self, ra: &mut Vec<u8>) {
        // Chỉ coi tham số hỏng là lỗi nguồn khi lượt không bị cắt vì hết token;
        // bị cắt thì vẫn phát partial_json và kết thúc bằng max_tokens.
        if self.loi.is_none() && self.ly_do.as_deref() != Some("length") && self.cho.iter().any(|k| matches!(k, Khoi::Goi { tham_so, .. }
            if !tham_so.is_empty() && !matches!(serde_json::from_str::<Value>(&tham_so.concat()), Ok(Value::Object(_))))) {
            self.loi = Some("Tham số công cụ của nguồn không phải JSON đối tượng".into());
        }
        if self.loi.is_none() && !self.xong && self.ly_do.is_none() {
            self.loi = Some("Nguồn dừng giữa chừng".into());
        }
        if let Some(tin) = &self.loi {
            Self::phat(ra, "error", json!({"error": {"type": "api_error", "message": tin}}));
            return;
        }
        for k in std::mem::take(&mut self.cho) {
            let i = self.khoi.len();
            self.mo(k, ra);
            match &self.khoi[i] {
                Khoi::Chu(chu) => {
                    Self::phat(ra, "content_block_delta", json!({"index": i, "delta": {"type": "text_delta", "text": chu}}));
                }
                Khoi::Goi { tham_so, .. } => {
                    for them in tham_so {
                        Self::phat(ra, "content_block_delta", json!({"index": i, "delta": {"type": "input_json_delta", "partial_json": them}}));
                    }
                }
            }
        }
        self.dong(ra);
        let d = json!({"stop_reason": self.ly_do_dung(), "stop_sequence": null});
        Self::phat(ra, "message_delta", json!({"delta": d, "usage": {"input_tokens": self.token.0, "output_tokens": self.token.1}}));
        Self::phat(ra, "message_stop", json!({}));
    }
}
