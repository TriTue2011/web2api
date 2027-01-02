//! `POST /v1/responses`: dịch chuẩn Responses của OpenAI sang lượt chat sẵn có rồi dịch ngược kết quả.
//!
//! Mọi việc chọn module, phạm vi khoá, xoay khoá, SSRF là của [`crate::tuyen::chay_chat`]; tệp này chỉ đổi hình dữ
//! liệu, nên model nào trò chuyện được qua `/v1/chat/completions` thì dùng được ở đây (phạm vi khoá: `chat`).
//!
//! Máy chủ KHÔNG lưu hội thoại: `previous_response_id`, `conversation`, `background` và `item_reference` trả 400 thay
//! vì bị bỏ qua, vì bỏ qua thì model trả lời thiếu ngữ cảnh mà khách không biết. Công cụ chạy phía OpenAI
//! (`file_search`…) cũng trả 400: ở đây không có gì chạy chúng. Riêng `web_search` đi kèm công cụ khác thì bỏ qua.

use std::collections::{HashMap, HashSet};
use std::time::{SystemTime, UNIX_EPOCH};

use axum::body::{Body, Bytes, to_bytes};
use axum::extract::{Request, State};
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Json, Response};
use futures_util::StreamExt;
use serde_json::{Map, Value, json};

use crate::AppState;
use crate::loi::LoiApi;
use crate::tuyen::{chay_chat, doc_yeu_cau_json};

const DUONG: &str = "/v1/responses";

pub async fn v1_responses(State(state): State<AppState>, req: Request) -> Response {
    let mut yc = match doc_yeu_cau_json(&state, req, DUONG, &["chat"]).await {
        Ok(yc) => yc,
        Err(e) => return e.into_response(),
    };
    let (chat, bang_ten) = match thanh_chat(&yc.than) {
        Ok(c) => c,
        Err(e) => return e.into_response(),
    };
    let stream = chat["stream"] == json!(true);
    let bo_dich = BoDich::moi(&yc.than, bang_ten);
    yc.than = chat;

    let resp = chay_chat(&state, yc).await;
    if resp.status() != StatusCode::OK {
        return resp; // lỗi đã đúng khuôn OpenAI, giữ nguyên mã và Retry-After
    }
    let la_sse = resp
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|ct| ct.starts_with("text/event-stream"));
    if stream && la_sse {
        return phan_hoi_sse(Body::from_stream(luong_su_kien(resp.into_body(), bo_dich)));
    }

    let tran = state.cau_hinh.phan_hoi_toi_da_bytes();
    let than = to_bytes(resp.into_body(), tran).await.ok();
    let Some(chat) = than.and_then(|b| serde_json::from_slice::<Value>(&b).ok()) else {
        return loi_nguon("Phản hồi chat của module không phải JSON hợp lệ").into_response();
    };
    let mut bo_dich = bo_dich;
    let mut ra = bo_dich.mo_dau();
    let khuc = thanh_mot_khuc(chat);
    if let Some(khuc) = &khuc {
        bo_dich.nap(khuc, &mut ra);
        bo_dich.xong();
    }
    bo_dich.ket_thuc(&mut ra);
    if stream {
        return phan_hoi_sse(Body::from(ra)); // module bỏ qua `stream`: khách vẫn nhận đủ chuỗi sự kiện
    }
    if bo_dich.loi.is_some() {
        let tin = if khuc.is_none() {
            "Phản hồi chat của module thiếu «choices»"
        } else {
            "Phản hồi chat của module không đúng dạng"
        };
        return loi_nguon(tin).into_response();
    }
    Json(bo_dich.ket_qua()).into_response()
}

pub(crate) fn loi_nguon(tin: &str) -> LoiApi {
    LoiApi::new(502, tin, Some("api_error"), Some("upstream_error"))
}

pub(crate) fn phan_hoi_sse(body: Body) -> Response {
    let mut resp = Response::new(body);
    let h = resp.headers_mut();
    h.insert(header::CONTENT_TYPE, HeaderValue::from_static("text/event-stream; charset=utf-8"));
    h.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-cache"));
    h.insert("x-accel-buffering", HeaderValue::from_static("no"));
    resp
}

// ── Yêu cầu Responses → yêu cầu chat ──

fn loi_400(code: &'static str, tin: impl Into<String>) -> LoiApi {
    LoiApi::new(400, tin, None, Some(code))
}

pub(crate) fn co(v: Option<&Value>) -> Option<&Value> {
    v.filter(|v| !v.is_null())
}

#[derive(Clone)]
struct TenCongCu {
    namespace: Option<String>,
    ten: String,
    custom: bool,
}

type BangTen = HashMap<String, TenCongCu>;

fn ten_phang(namespace: Option<&str>, ten: &str, trung: bool) -> String {
    match namespace {
        Some(ns) if trung => format!("{ns}__{ten}"),
        _ => ten.to_string(),
    }
}

/// Gom mọi khai báo trước khi đặt tên để kết quả không phụ thuộc vị trí của `additional_tools`.
fn gom_cong_cu(than: &Value) -> Result<(Vec<Value>, BangTen), LoiApi> {
    let mut nhom = Vec::new();
    if let Some(v) = co(than.get("tools")) {
        nhom.push(v);
    }
    for muc in than["input"].as_array().into_iter().flatten() {
        if muc["type"] == "additional_tools" {
            nhom.push(&muc["tools"]);
        }
    }

    let mut ds = Vec::new();
    for v in nhom {
        let tools = v.as_array().ok_or_else(|| loi_400("invalid_value", "«tools» phải là danh sách"))?;
        for tool in tools {
            if tool["type"] == "namespace" {
                let ns = tool["name"].as_str()
                    .ok_or_else(|| loi_400("invalid_value", "Công cụ «namespace» thiếu «name»"))?;
                let con = tool["tools"].as_array()
                    .ok_or_else(|| loi_400("invalid_value", "«namespace.tools» phải là danh sách"))?;
                for t in con {
                    ds.push((Some(ns), t));
                }
            } else {
                ds.push((None, tool));
            }
        }
    }

    // Codex CLI luôn kèm tìm web cạnh công cụ của nó. Model được quyền không dùng tới, nên bỏ mục đó thì lượt vẫn đúng; đứng một
    // mình thì đó là việc khách cần, để `doi_cong_cu` báo rõ là không có.
    if ds.iter().any(|(_, t)| matches!(t["type"].as_str(), Some("function" | "custom"))) {
        ds.retain(|(_, t)| !t["type"].as_str().is_some_and(|k| k.starts_with("web_search")));
    }

    let mut dem = HashMap::new();
    for (_, tool) in &ds {
        if let Some(ten) = tool["name"].as_str() {
            *dem.entry(ten).or_insert(0_usize) += 1;
        }
    }
    let mut tools = Vec::with_capacity(ds.len());
    let mut bang = BangTen::new();
    for (namespace, tool) in ds {
        let mut ham = doi_cong_cu(tool)?;
        let ten = tool["name"].as_str().unwrap_or_default();
        let phang = ten_phang(namespace, ten, dem[ten] > 1);
        if namespace.is_some() && phang.chars().count() > 64 {
            return Err(loi_400("invalid_value", format!("Tên công cụ sau khi trải phẳng «{phang}» vượt quá 64 ký tự")));
        }
        if bang.get(&phang).is_some_and(|cu| {
            namespace.is_some() || cu.namespace.is_some() || cu.custom || tool["type"] == "custom"
        }) {
            return Err(loi_400("invalid_value", format!("Tên công cụ «{phang}» vẫn trùng sau khi trải phẳng")));
        }
        ham["function"]["name"] = json!(phang);
        bang.insert(phang, TenCongCu {
            namespace: namespace.map(str::to_string),
            ten: ten.to_string(),
            custom: tool["type"] == "custom",
        });
        tools.push(ham);
    }
    Ok((tools, bang))
}

/// Ưu tiên tên đã gửi sang chat; công cụ cũ không còn khai báo thì xét cả các tên trong lịch sử.
fn ten_lich_su(bang: &BangTen, ds: &[Value]) -> HashMap<(Option<String>, String), String> {
    let mut ten = HashMap::new();
    let mut nhom: HashMap<&str, HashSet<Option<&str>>> = HashMap::new();
    for (phang, goc) in bang {
        ten.insert((goc.namespace.clone(), goc.ten.clone()), phang.clone());
        nhom.entry(&goc.ten).or_default().insert(goc.namespace.as_deref());
    }
    for muc in ds {
        if matches!(muc["type"].as_str(), Some("function_call" | "custom_tool_call")) {
            if let Some(t) = muc["name"].as_str() {
                nhom.entry(t).or_default().insert(muc["namespace"].as_str());
            }
        }
    }
    let mut da_dung: HashSet<String> = bang.keys().cloned().collect();
    // Đặt tên theo thứ tự lịch sử để hậu tố không phụ thuộc thứ tự duyệt bảng băm.
    for muc in ds {
        if !matches!(muc["type"].as_str(), Some("function_call" | "custom_tool_call")) {
            continue;
        }
        let Some(t) = muc["name"].as_str() else { continue };
        let ns = muc["namespace"].as_str();
        ten.entry((ns.map(str::to_string), t.to_string())).or_insert_with(|| {
            let goc = ten_phang(ns, t, nhom[t].len() > 1);
            let mut phang = goc.clone();
            let mut so = 1;
            while !da_dung.insert(phang.clone()) {
                phang = format!("{goc}__{so}");
                so += 1;
            }
            phang
        });
    }
    ten
}

fn thanh_chat(than: &Value) -> Result<(Value, BangTen), LoiApi> {
    for ten in ["previous_response_id", "conversation"] {
        if co(than.get(ten)).is_some() {
            return Err(loi_400(
                "unsupported_parameter",
                format!("«{ten}» chưa hỗ trợ: máy chủ không lưu hội thoại, hãy gửi đủ các lượt trong «input»"),
            ));
        }
    }
    if than.get("background") == Some(&json!(true)) {
        return Err(loi_400("unsupported_parameter", "«background» chưa hỗ trợ"));
    }
    let stream = match co(than.get("stream")) {
        None => false,
        Some(Value::Bool(b)) => *b,
        Some(_) => return Err(loi_400("invalid_value", "Trường «stream» phải là true hoặc false")),
    };

    let mut tin: Vec<Value> = Vec::new();
    match co(than.get("instructions")) {
        None => {}
        Some(Value::String(s)) if s.is_empty() => {}
        Some(Value::String(s)) => tin.push(json!({"role": "system", "content": s})),
        Some(_) => return Err(loi_400("invalid_value", "«instructions» phải là chuỗi")),
    }
    let (tools, bang_ten) = gom_cong_cu(than)?;
    match co(than.get("input")) {
        Some(Value::String(s)) => tin.push(json!({"role": "user", "content": s})),
        Some(Value::Array(ds)) => {
            let ten = ten_lich_su(&bang_ten, ds);
            for muc in ds {
                them_muc(&mut tin, muc, &ten)?;
            }
        }
        _ => return Err(loi_400("invalid_input", "Thiếu hoặc sai trường «input» (chuỗi hoặc danh sách)")),
    }

    let mut chat = Map::new();
    // Tham số cùng nghĩa ở hai chuẩn, chỉ khác tên ở một số trường: (tên Responses, tên chat).
    for (tu, sang) in [
        ("model", "model"),
        ("temperature", "temperature"),
        ("top_p", "top_p"),
        ("parallel_tool_calls", "parallel_tool_calls"),
        ("user", "user"),
        ("max_output_tokens", "max_tokens"),
    ] {
        if let Some(v) = co(than.get(tu)) {
            chat.insert(sang.to_string(), v.clone());
        }
    }
    if let Some(e) = than.get("reasoning").and_then(|r| co(r.get("effort"))) {
        chat.insert("reasoning_effort".into(), e.clone());
    }
    if let Some(f) = than.get("text").and_then(|t| co(t.get("format"))) {
        match f.get("type").and_then(Value::as_str) {
            Some("text") => {}
            Some("json_object") => {
                chat.insert("response_format".into(), json!({"type": "json_object"}));
            }
            Some("json_schema") => {
                let mut khuon = f.as_object().cloned().unwrap_or_default();
                khuon.remove("type");
                chat.insert("response_format".into(), json!({"type": "json_schema", "json_schema": khuon}));
            }
            _ => return Err(loi_400("invalid_value", "«text.format.type» phải là text, json_object hoặc json_schema")),
        }
    }
    if !tools.is_empty() {
        chat.insert("tools".into(), Value::Array(tools));
        match co(than.get("tool_choice")) {
            None => {}
            Some(v @ Value::String(_)) => {
                chat.insert("tool_choice".into(), v.clone());
            }
            Some(v) if matches!(v["type"].as_str(), Some("function" | "custom")) && v["name"].is_string() => {
                let ten = v["name"].as_str().unwrap_or_default();
                let ns = v["namespace"].as_str();
                let phang = bang_ten.iter()
                    .find(|(_, goc)| goc.ten == ten && goc.namespace.as_deref() == ns)
                    .map_or(ten, |(k, _)| k.as_str());
                chat.insert("tool_choice".into(), json!({"type": "function", "function": {"name": phang}}));
            }
            Some(_) => {
                return Err(loi_400("invalid_value", "«tool_choice» phải là chuỗi hoặc công cụ «function» hay «custom» có «name»"));
            }
        }
    }
    chat.insert("messages".into(), Value::Array(tin));
    chat.insert("stream".into(), json!(stream));
    if stream {
        chat.insert("stream_options".into(), json!({"include_usage": true}));
    }
    Ok((Value::Object(chat), bang_ten))
}

fn doi_cong_cu(tool: &Value) -> Result<Value, LoiApi> {
    let kieu = tool.get("type").and_then(Value::as_str).unwrap_or("");
    if !matches!(kieu, "function" | "custom") {
        let kieu: String = kieu.chars().filter(|c| !c.is_control()).take(40).collect();
        return Err(loi_400(
            "unsupported_tool",
            format!("Công cụ loại «{kieu}» chưa hỗ trợ ở {DUONG}: chỉ nhận công cụ «function» hoặc «custom» do bên gọi tự chạy"),
        ));
    }
    if !tool["name"].is_string() {
        return Err(loi_400("invalid_value", format!("Công cụ «{kieu}» thiếu «name»")));
    }
    if kieu == "custom" {
        let mut mo_ta = tool["description"].as_str().unwrap_or_default().to_string();
        if let Some(f) = co(tool.get("format")) {
            mo_ta.push_str("\n\nCú pháp của input:\n");
            mo_ta.push_str(&f.to_string());
        }
        return Ok(json!({"type": "function", "function": {
            "name": tool["name"],
            "description": mo_ta,
            "parameters": {
                "type": "object",
                "properties": {"input": {"type": "string"}},
                "required": ["input"],
                "additionalProperties": false
            }
        }}));
    }
    let mut ham = Map::new();
    for k in ["name", "description", "parameters", "strict"] {
        if let Some(v) = co(tool.get(k)) {
            ham.insert(k.to_string(), v.clone());
        }
    }
    Ok(json!({"type": "function", "function": ham}))
}

/// Thêm một mục của `input` vào danh sách tin nhắn chat.
fn them_muc(
    tin: &mut Vec<Value>,
    muc: &Value,
    ten: &HashMap<(Option<String>, String), String>,
) -> Result<(), LoiApi> {
    let chuoi = |k: &str| {
        muc.get(k)
            .and_then(Value::as_str)
            .ok_or_else(|| loi_400("invalid_input", format!("Mục trong «input» thiếu «{k}» (chuỗi)")))
    };
    match muc.get("type").and_then(Value::as_str).unwrap_or("message") {
        "message" => {
            let vai = match chuoi("role")? {
                "developer" | "system" => "system",
                "user" => "user",
                "assistant" => "assistant",
                _ => {
                    return Err(loi_400(
                        "invalid_value",
                        "«role» của mục trong «input» phải là user, assistant, system hoặc developer",
                    ));
                }
            };
            let nd = doi_noi_dung(muc.get("content"))?;
            tin.push(json!({"role": vai, "content": nd}));
        }
        "function_call" | "custom_tool_call" => {
            let goc = chuoi("name")?;
            let ns = muc["namespace"].as_str().map(str::to_string);
            let phang = ten.get(&(ns, goc.to_string())).map_or(goc, String::as_str);
            let tham_so = if muc["type"] == "custom_tool_call" {
                json!({"input": chuoi("input")?}).to_string()
            } else {
                chuoi("arguments")?.to_string()
            };
            let goi = json!({
                "id": chuoi("call_id")?, "type": "function",
                "function": {"name": phang, "arguments": tham_so}
            });
            // Chuẩn chat gom chữ và mọi lời gọi của CÙNG một lượt vào một tin assistant.
            if let Some(cuoi) = tin.last_mut().filter(|t| t["role"] == "assistant") {
                match cuoi["tool_calls"].as_array_mut() {
                    Some(ds) => ds.push(goi),
                    None => cuoi["tool_calls"] = json!([goi]),
                }
            } else {
                tin.push(json!({"role": "assistant", "content": null, "tool_calls": [goi]}));
            }
        }
        "function_call_output" | "custom_tool_call_output" => {
            let nd = doi_noi_dung(muc.get("output"))?;
            tin.push(json!({"role": "tool", "tool_call_id": chuoi("call_id")?, "content": nd}));
        }
        // Khai báo công cụ đã được gom trước khi dịch lịch sử.
        "additional_tools" => {}
        // Suy nghĩ của lượt trước: chuẩn chat không có chỗ nhận lại, và bên gọi không cần nó để đúng nghĩa.
        "reasoning" => {}
        khac => {
            let khac: String = khac.chars().filter(|c| !c.is_control()).take(40).collect();
            return Err(loi_400("unsupported_input", format!("Mục «{khac}» trong «input» chưa hỗ trợ")));
        }
    }
    Ok(())
}

/// Nội dung Responses → nội dung chat: toàn chữ thì gộp thành chuỗi (mọi nhà cung cấp đều nhận), có ảnh thì giữ mảng.
fn doi_noi_dung(nd: Option<&Value>) -> Result<Value, LoiApi> {
    let ds = match nd {
        Some(Value::String(s)) => return Ok(json!(s)),
        Some(Value::Array(ds)) => ds,
        _ => return Err(loi_400("invalid_input", "Nội dung của mục trong «input» phải là chuỗi hoặc danh sách")),
    };
    let mut phan = Vec::new();
    let mut toan_chu = true;
    for p in ds {
        match p.get("type").and_then(Value::as_str) {
            Some("input_text" | "output_text") if p["text"].is_string() => {
                phan.push(json!({"type": "text", "text": p["text"]}));
            }
            Some("refusal") if p["refusal"].is_string() => {
                phan.push(json!({"type": "text", "text": p["refusal"]}));
            }
            Some("input_image") if p["image_url"].is_string() => {
                toan_chu = false;
                let mut anh = json!({"url": p["image_url"]});
                if let Some(d) = co(p.get("detail")) {
                    anh["detail"] = d.clone();
                }
                phan.push(json!({"type": "image_url", "image_url": anh}));
            }
            Some("input_file") if p["file_data"].is_string() => {
                toan_chu = false;
                phan.push(json!({"type": "file", "file": {"filename": p["filename"], "file_data": p["file_data"]}}));
            }
            _ => {
                return Err(loi_400(
                    "unsupported_input",
                    "Phần nội dung chỉ nhận input_text, output_text, input_image có «image_url» và input_file có «file_data»",
                ));
            }
        }
    }
    if toan_chu {
        let chu: Vec<&str> = phan.iter().filter_map(|p| p["text"].as_str()).collect();
        return Ok(json!(chu.join("\n")));
    }
    Ok(Value::Array(phan))
}

// ── Kết quả chat → đối tượng và chuỗi sự kiện Responses ──

fn ma(tien_to: &str) -> String {
    format!("{tien_to}_{:032x}", rand::random::<u128>())
}

enum Muc {
    Tin { id: String, chu: String },
    TuChoi { id: String, chu: String },
    Goi {
        id: String,
        call_id: String,
        ten: TenCongCu,
        tham_so: String,
    },
}

#[derive(Clone, Copy)]
enum ViTriGoi {
    DaPhat(usize),
    ChoCustom(usize),
}

fn input_custom(tham_so: &str, du_luot: bool) -> Result<String, ()> {
    let tho = tham_so.trim_start();
    match serde_json::from_str::<Value>(tham_so) {
        // Bọc JSON đúng khuôn: chỉ lấy trường input dạng chuỗi, sai kiểu hay thiếu đều là lỗi nguồn.
        Ok(v @ Value::Object(_)) => v.get("input").and_then(Value::as_str).map(str::to_string).ok_or(()),
        // JSON hợp lệ mà không phải object bọc (chuỗi, mảng, số…) là lỗi nguồn,
        // không giữ nguyên làm đầu vào.
        // Chỉ chữ thô không phải JSON mới giữ nguyên, kể cả chữ bắt đầu bằng dấu
        // ngoặc kép như «"/usr/bin/printf" '%s' ok». Chuỗi rỗng, và chuỗi mở đầu
        // bằng «{» hay «[» mà JSON gãy, là khuôn bọc bị cắt hay sai: lỗi nguồn,
        // không chốt lời gọi bằng chữ thô đó. Lượt bị cắt thì không biết đã đủ chưa.
        Err(_) if du_luot && !tho.is_empty() && !tho.starts_with('{') && !tho.starts_with('[') => {
            Ok(tham_so.to_string())
        }
        Ok(_) | Err(_) => Err(()),
    }
}

#[cfg(test)]
mod kiem_tra_custom {
    use super::input_custom;

    #[test]
    fn chu_tho_bat_dau_bang_ngoac_kep_giu_nguyen() {
        let tho = "\"/usr/bin/printf\" '%s' ok";
        assert_eq!(input_custom(tho, true).as_deref(), Ok(tho));
        assert_eq!(input_custom("{\"input\":\"x\"}", true).as_deref(), Ok("x"));
        // JSON hợp lệ không phải object bọc, input sai kiểu hay thiếu, chuỗi rỗng
        // và JSON gãy mở đầu bằng «{» hay «[» đều là lỗi nguồn.
        assert!(input_custom("\"xin chào\"", true).is_err());
        assert!(input_custom("[\"x\"]", true).is_err());
        assert!(input_custom("{\"input\":1}", true).is_err());
        assert!(input_custom("{}", true).is_err());
        assert!(input_custom("", true).is_err());
        assert!(input_custom("{\"input\":\"x\"", true).is_err());
        assert!(input_custom("[chữ thô]", true).is_err());
        assert!(input_custom(tho, false).is_err());
    }
}

impl Muc {
    fn json(&self, xong: bool) -> Value {
        let tt = if xong { "completed" } else { "in_progress" };
        match self {
            Self::Tin { id, chu } => {
                let nd = if xong { json!([phan_chu(chu)]) } else { json!([]) };
                json!({"type": "message", "id": id, "status": tt, "role": "assistant", "content": nd})
            }
            Self::TuChoi { id, chu } => {
                let nd = if xong { json!([{"type": "refusal", "refusal": chu}]) } else { json!([]) };
                json!({"type": "message", "id": id, "status": tt, "role": "assistant", "content": nd})
            }
            Self::Goi { id, call_id, ten, tham_so, .. } => {
                let mut muc = if ten.custom {
                    let input = if xong { tham_so.as_str() } else { "" };
                    json!({
                        "type": "custom_tool_call", "id": id, "status": tt, "call_id": call_id,
                        "name": ten.ten, "input": input
                    })
                } else {
                    json!({
                        "type": "function_call", "id": id, "status": tt, "call_id": call_id,
                        "name": ten.ten, "arguments": tham_so
                    })
                };
                if let Some(ns) = &ten.namespace {
                    muc["namespace"] = json!(ns);
                }
                muc
            }
        }
    }
}

fn phan_chu(chu: &str) -> Value {
    json!({"type": "output_text", "text": chu, "annotations": [], "logprobs": []})
}

/// Máy trạng thái dịch từng khúc `chat.completion.chunk` thành sự kiện Responses. Bản không stream cũng đi qua đây
/// (coi cả câu trả lời là một khúc) nên hai cách gọi luôn cho cùng một kết quả.
struct BoDich {
    khung: Map<String, Value>,
    bang_ten: BangTen,
    so: u64,
    /// Chỉ chứa các mục đã phát `output_item.added`, theo thứ tự phát.
    muc: Vec<Muc>,
    /// Lời gọi custom chờ đủ tham số mới phát.
    cho_custom: Vec<Muc>,
    /// Mục chưa đóng mặc định chưa hoàn tất.
    muc_xong: Vec<bool>,
    goi_theo_id: HashMap<String, ViTriGoi>,
    /// Vị trí lời gọi mới nhất của từng chỉ số bên nguồn.
    vi_tri_goi: HashMap<i64, ViTriGoi>,
    /// Mục chữ còn đang mở.
    tin_mo: Option<usize>,
    ly_do: Option<String>,
    da_done: bool,
    usage: Value,
    loi: Option<Value>,
}

impl BoDich {
    fn moi(yc: &Value, bang_ten: BangTen) -> Self {
        let mut khung = Map::new();
        let luc = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
        khung.insert("id".into(), json!(ma("resp")));
        khung.insert("object".into(), json!("response"));
        khung.insert("created_at".into(), json!(luc));
        // Nêu lại tham số của yêu cầu, như OpenAI; thiếu thì điền mặc định của chuẩn (SDK coi là trường bắt buộc).
        for (k, md) in [
            ("model", Value::Null),
            ("instructions", Value::Null),
            ("max_output_tokens", Value::Null),
            ("metadata", json!({})),
            ("parallel_tool_calls", json!(true)),
            ("reasoning", json!({"effort": null, "summary": null})),
            ("temperature", json!(1.0)),
            ("text", json!({"format": {"type": "text"}})),
            ("tool_choice", json!("auto")),
            ("tools", json!([])),
            ("top_p", json!(1.0)),
        ] {
            khung.insert(k.into(), co(yc.get(k)).cloned().unwrap_or(md));
        }
        khung.insert("previous_response_id".into(), Value::Null);
        khung.insert("store".into(), json!(false));
        khung.insert("truncation".into(), json!("disabled"));
        Self {
            khung,
            bang_ten,
            so: 0,
            muc: Vec::new(),
            cho_custom: Vec::new(),
            muc_xong: Vec::new(),
            goi_theo_id: HashMap::new(),
            vi_tri_goi: HashMap::new(),
            tin_mo: None,
            ly_do: None,
            da_done: false,
            usage: Value::Null,
            loi: None,
        }
    }

    fn phat(&mut self, ra: &mut Vec<u8>, ten: &str, mut du_lieu: Value) {
        du_lieu["type"] = json!(ten);
        du_lieu["sequence_number"] = json!(self.so);
        self.so += 1;
        ra.extend_from_slice(format!("event: {ten}\ndata: {du_lieu}\n\n").as_bytes());
    }

    fn doi_tuong_voi(&self, trang_thai: &str, output: Vec<Value>) -> Value {
        let mut r = self.khung.clone();
        r.insert("status".into(), json!(trang_thai));
        r.insert("output".into(), Value::Array(output));
        r.insert("usage".into(), self.usage.clone());
        r.insert("error".into(), self.loi.clone().unwrap_or(Value::Null));
        let do_dang = match self.ly_do.as_deref() {
            Some("length") => json!({"reason": "max_output_tokens"}),
            Some("content_filter") => json!({"reason": "content_filter"}),
            _ => Value::Null,
        };
        r.insert("incomplete_details".into(), do_dang);
        Value::Object(r)
    }

    fn trang_thai_cuoi(&self) -> &'static str {
        if self.loi.is_some() {
            "failed"
        } else if matches!(self.ly_do.as_deref(), Some("length" | "content_filter")) {
            "incomplete"
        } else {
            "completed"
        }
    }

    fn doi_tuong(&self) -> Value {
        let output = self.muc.iter()
            .filter(|m| self.loi.is_none() || matches!(m, Muc::Tin { .. }))
            .map(|m| m.json(self.trang_thai_cuoi() == "completed"))
            .collect();
        self.doi_tuong_voi(self.trang_thai_cuoi(), output)
    }

    fn phat_mo_dau(&mut self) -> Vec<u8> {
        let mut ra = Vec::new();
        let r = self.doi_tuong_voi("in_progress", Vec::new());
        self.phat(&mut ra, "response.created", json!({"response": r}));
        self.phat(&mut ra, "response.in_progress", json!({"response": r}));
        ra
    }

    fn mo_muc(&mut self, muc: Muc, ra: &mut Vec<u8>) -> usize {
        if let Some(i) = self.tin_mo.take() {
            self.dong_muc(i, ra);
        }
        let i = self.muc.len();
        let item = muc.json(false);
        self.muc.push(muc);
        self.phat(ra, "response.output_item.added", json!({"output_index": i, "item": item}));
        if let Muc::Tin { id, .. } = &self.muc[i] {
            self.tin_mo = Some(i);
            let d = json!({"item_id": id, "output_index": i, "content_index": 0, "part": phan_chu("")});
            self.phat(ra, "response.content_part.added", d);
        }
        i
    }

    fn muc_cuoi(&self, i: usize) -> Value {
        let mut item = self.muc[i].json(true);
        if !self.muc_xong.get(i).copied().unwrap_or(false) {
            item["status"] = json!("incomplete");
        }
        item
    }

    fn dong_muc(&mut self, i: usize, ra: &mut Vec<u8>) {
        let xong = self.trang_thai_cuoi() == "completed";
        self.muc_xong.resize(self.muc.len(), false);
        self.muc_xong[i] = xong;
        let item = self.muc_cuoi(i);
        let id = item["id"].clone();
        if xong && item["type"] == "message" {
            let phan = item["content"][0].clone();
            let vi_tri = json!({"item_id": id, "output_index": i, "content_index": 0});
            let mut d = vi_tri.clone();
            d["text"] = phan["text"].clone();
            d["logprobs"] = json!([]);
            self.phat(ra, "response.output_text.done", d);
            let mut d = vi_tri;
            d["part"] = phan;
            self.phat(ra, "response.content_part.done", d);
        } else if xong && item["type"] == "custom_tool_call" {
            // Chờ đủ JSON mới tháo lớp bọc để không phát từng mảnh chuỗi còn ký tự thoát.
            let d = json!({
                "item_id": id, "call_id": item["call_id"], "output_index": i, "delta": item["input"]
            });
            self.phat(ra, "response.custom_tool_call_input.delta", d);
            let d = json!({
                "item_id": id, "call_id": item["call_id"], "output_index": i, "input": item["input"]
            });
            self.phat(ra, "response.custom_tool_call_input.done", d);
        } else if xong {
            let d = json!({"item_id": id, "output_index": i, "name": item["name"], "arguments": item["arguments"]});
            self.phat(ra, "response.function_call_arguments.done", d);
        }
        self.phat(ra, "response.output_item.done", json!({"output_index": i, "item": item}));
    }

    fn ket_qua(&self) -> Value {
        let trang_thai = self.trang_thai_cuoi();
        if trang_thai == "completed" {
            return self.doi_tuong();
        }
        let output = self.muc.iter().enumerate()
            .filter(|(_, m)| self.loi.is_none() || !matches!(m, Muc::Goi { .. }))
            .map(|(i, _)| self.muc_cuoi(i))
            .collect();
        self.doi_tuong_voi(trang_thai, output)
    }

    fn dong_tin(&mut self, ra: &mut Vec<u8>) {
        let Some(i) = self.tin_mo.take() else { return };
        if let Muc::TuChoi { id, chu } = &self.muc[i] {
            let xong = self.trang_thai_cuoi() == "completed";
            self.muc_xong.resize(self.muc.len(), false);
            self.muc_xong[i] = xong;
            let item = self.muc_cuoi(i);
            if xong {
                let d = json!({"item_id": id, "output_index": i, "content_index": 0, "refusal": chu});
                let p = json!({"item_id": id, "output_index": i, "content_index": 0, "part": item["content"][0]});
                self.phat(ra, "response.refusal.done", d);
                self.phat(ra, "response.content_part.done", p);
            }
            self.phat(ra, "response.output_item.done", json!({"output_index": i, "item": item}));
        } else {
            self.dong_muc(i, ra);
        }
    }

    fn them_tu_choi(&mut self, them: &str, ra: &mut Vec<u8>) {
        if !self.tin_mo.is_some_and(|i| matches!(self.muc[i], Muc::TuChoi { .. })) {
            self.dong_tin(ra);
            let i = self.muc.len();
            let id = ma("msg");
            let muc = Muc::TuChoi { id: id.clone(), chu: String::new() };
            self.phat(ra, "response.output_item.added", json!({"output_index": i, "item": muc.json(false)}));
            self.phat(ra, "response.content_part.added", json!({
                "item_id": id, "output_index": i, "content_index": 0, "part": {"type": "refusal", "refusal": ""}
            }));
            self.muc.push(muc);
            self.tin_mo = Some(i);
        }
        let i = self.muc.len() - 1;
        if let Muc::TuChoi { id, chu } = &mut self.muc[i] {
            chu.push_str(them);
            let d = json!({"item_id": id, "output_index": i, "content_index": 0, "delta": them});
            self.phat(ra, "response.refusal.delta", d);
        }
    }

    fn them_chu(&mut self, them: &str, ra: &mut Vec<u8>) {
        if self.tin_mo.is_some_and(|i| matches!(self.muc[i], Muc::TuChoi { .. })) {
            self.dong_tin(ra);
        }
        if self.tin_mo.is_none() {
            self.mo_muc(Muc::Tin { id: ma("msg"), chu: String::new() }, ra);
        }
        let i = self.muc.len() - 1;
        if let Some(Muc::Tin { id, chu }) = self.muc.last_mut() {
            chu.push_str(them);
            let d = json!({"item_id": id, "output_index": i, "content_index": 0, "delta": them, "logprobs": []});
            self.phat(ra, "response.output_text.delta", d);
        }
    }

    fn them_goi(&mut self, tc: &Value, ra: &mut Vec<u8>) {
        let so = tc.get("index").and_then(Value::as_i64).unwrap_or(0);
        let id_moi = tc["id"].as_str().filter(|s| !s.is_empty());
        let ten_moi = tc["function"]["name"].as_str().filter(|s| !s.is_empty());
        // Có `id` thì tìm trong cả lượt, chỉ dùng `index` khi mảnh không có `id`.
        let cu = match id_moi {
            Some(id) => self.goi_theo_id.get(id),
            None => self.vi_tri_goi.get(&so),
        }.copied();
        let vi_tri = if let Some(vi_tri) = cu {
            self.vi_tri_goi.entry(so).or_insert(vi_tri);
            vi_tri
        } else {
            let phang = ten_moi.unwrap_or("");
            let ten = self.bang_ten.get(phang).cloned().unwrap_or_else(|| TenCongCu {
                namespace: None,
                ten: phang.to_string(),
                custom: false,
            });
            let custom = ten.custom;
            let call_id = id_moi.map_or_else(|| ma("call"), str::to_string);
            let muc = Muc::Goi {
                id: ma(if custom { "ctc" } else { "fc" }),
                call_id: call_id.clone(),
                ten,
                tham_so: String::new(),
            };
            self.dong_tin(ra);
            let vi_tri = if custom {
                let i = self.cho_custom.len();
                self.cho_custom.push(muc);
                ViTriGoi::ChoCustom(i)
            } else {
                ViTriGoi::DaPhat(self.mo_muc(muc, ra))
            };
            self.goi_theo_id.insert(call_id, vi_tri);
            // Chỉ lời gọi mới được thay chủ của chỉ số.
            self.vi_tri_goi.insert(so, vi_tri);
            vi_tri
        };
        let Some(them) = tc["function"]["arguments"].as_str().filter(|s| !s.is_empty()) else { return };
        match vi_tri {
            ViTriGoi::ChoCustom(i) => {
                if let Muc::Goi { tham_so, .. } = &mut self.cho_custom[i] {
                    tham_so.push_str(them);
                }
            }
            ViTriGoi::DaPhat(i) => {
                if let Muc::Goi { id, tham_so, .. } = &mut self.muc[i] {
                    tham_so.push_str(them);
                    let d = json!({"item_id": id, "output_index": i, "delta": them});
                    self.phat(ra, "response.function_call_arguments.delta", d);
                }
            }
        }
    }

    fn nap_khuc(&mut self, khuc: &Value, ra: &mut Vec<u8>) {
        if let Some(e) = co(khuc.get("error")) {
            let chuoi = |k: &str, md: &str| e[k].as_str().unwrap_or(md).to_string();
            self.loi = Some(json!({
                "code": chuoi("code", "server_error"), "message": chuoi("message", "Nguồn báo lỗi giữa chừng")
            }));
            return;
        }
        if let Some(u) = co(khuc.get("usage")) {
            let so = |v: &Value| v.as_u64().unwrap_or(0);
            let (vao, ra) = (so(&u["prompt_tokens"]), so(&u["completion_tokens"]));
            self.usage = json!({
                "input_tokens": vao,
                "input_tokens_details": {"cached_tokens": so(&u["prompt_tokens_details"]["cached_tokens"])},
                "output_tokens": ra,
                "output_tokens_details": {"reasoning_tokens": so(&u["completion_tokens_details"]["reasoning_tokens"])},
                "total_tokens": u["total_tokens"].as_u64().unwrap_or(vao + ra)
            });
        }
        // Responses chỉ có MỘT câu trả lời; không xin `n` nên chỉ đọc lựa chọn đầu.
        let Some(c) = khuc["choices"].get(0) else { return };
        if let Some(chu) = c["delta"]["refusal"].as_str().filter(|s| !s.is_empty()) {
            self.them_tu_choi(chu, ra);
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

}

/// Câu trả lời chat không stream → một khúc: `message` có cùng hình với `delta`, chỉ thiếu `index` của từng lời gọi.
/// `None` khi phản hồi không có «choices».
pub(crate) fn thanh_mot_khuc(mut chat: Value) -> Option<Value> {
    let c = chat["choices"].get_mut(0).and_then(Value::as_object_mut)?;
    let mut tin = c.remove("message").filter(Value::is_object)?;
    for (i, tc) in tin.get_mut("tool_calls").and_then(Value::as_array_mut).into_iter().flatten().enumerate() {
        if tc.is_object() {
            tc["index"] = json!(i);
        }
    }
    c.insert("delta".into(), tin);
    Some(chat)
}

/// Dịch chuỗi khúc chat sang chuỗi sự kiện của một chuẩn khác.
pub(crate) trait DichKhuc: Send {
    fn mo_dau(&mut self) -> Vec<u8>;
    /// Nạp một khúc chat (`delta`) và phát các sự kiện tương ứng.
    fn nap(&mut self, khuc: &Value, ra: &mut Vec<u8>);
    /// Nguồn đã báo hết.
    fn xong(&mut self);
    fn hong(&self) -> bool;
    /// Đóng mục đang mở và phát sự kiện kết. Nguồn dừng mà không báo lý do hay `[DONE]` là đứt, không phải xong.
    fn ket_thuc(&mut self, ra: &mut Vec<u8>);
}

impl DichKhuc for BoDich {
    fn mo_dau(&mut self) -> Vec<u8> {
        self.phat_mo_dau()
    }

    fn nap(&mut self, khuc: &Value, ra: &mut Vec<u8>) {
        self.nap_khuc(khuc, ra);
    }

    fn xong(&mut self) {
        self.da_done = true;
    }

    fn hong(&self) -> bool {
        self.loi.is_some()
    }

    fn ket_thuc(&mut self, ra: &mut Vec<u8>) {
        if self.loi.is_none() && !self.da_done && self.ly_do.is_none() {
            self.loi = Some(json!({"code": "server_error", "message": "Nguồn dừng giữa chừng"}));
        }
        self.dong_tin(ra);
        let xong = self.trang_thai_cuoi() == "completed";
        let mut cho = std::mem::take(&mut self.cho_custom);
        if self.loi.is_none() {
            cho.retain_mut(|m| {
                let Muc::Goi { tham_so, .. } = m else { return false };
                match input_custom(tham_so, xong) {
                    Ok(input) => {
                        *tham_so = input;
                        true
                    }
                    // Lượt bị cắt chỉ giữ lời gọi đã đủ input.
                    Err(()) if !xong => false,
                    Err(()) => {
                        self.loi = Some(json!({"code": "server_error", "message": "Tham số custom tool thiếu trường input dạng chuỗi"}));
                        false
                    }
                }
            });
        }
        if self.loi.is_none() {
            if xong {
                for i in 0..self.muc.len() {
                    if matches!(self.muc[i], Muc::Goi { .. }) {
                        self.dong_muc(i, ra);
                    }
                }
            }
            for muc in cho {
                let i = self.mo_muc(muc, ra);
                if xong {
                    self.dong_muc(i, ra);
                } else if let Muc::Goi { id, call_id, tham_so, .. } = &self.muc[i] {
                    let d = json!({"item_id": id, "call_id": call_id, "output_index": i, "delta": tham_so});
                    self.phat(ra, "response.custom_tool_call_input.delta", d);
                }
            }
        }
        let ten = format!("response.{}", self.trang_thai_cuoi());
        let r = self.ket_qua();
        self.phat(ra, &ten, json!({"response": r}));
    }
}

struct DangDich<B> {
    nguon: axum::body::BodyDataStream,
    dem: Vec<u8>,
    su_kien: Vec<u8>,
    bo: B,
}

impl<B: DichKhuc> DangDich<B> {
    /// Dịch mọi dòng trọn vẹn trong bộ đệm. Trả `true` khi gặp `[DONE]` hoặc lỗi: phần sau không còn ý nghĩa.
    fn dich_dong(&mut self, ra: &mut Vec<u8>) -> bool {
        let Some(het) = self.dem.iter().rposition(|b| *b == b'\n') else { return false };
        let du = self.dem.split_off(het + 1);
        let dong = std::mem::replace(&mut self.dem, du);
        for d in dong.split_inclusive(|b| *b == b'\n') {
            let d = &d[..d.len() - 1];
            let d = d.strip_suffix(b"\r").unwrap_or(d);
            if d.is_empty() {
                if self.su_kien.is_empty() { continue; }
                let mut than = std::mem::take(&mut self.su_kien);
                than.pop();
                if than.trim_ascii() == b"[DONE]" {
                    self.bo.xong();
                    return true;
                }
                if than.trim_ascii().is_empty() { continue; }
                match serde_json::from_slice::<Value>(&than) {
                    Ok(khuc) => self.bo.nap(&khuc, ra),
                    Err(_) => {
                        self.bo.nap(&json!({"error": {"message": "Sự kiện SSE của nguồn không phải JSON hợp lệ"}}), ra);
                        return true;
                    }
                }
                if self.bo.hong() { return true; }
            } else if d.starts_with(b":") {
                ra.extend_from_slice(b": keep-alive\n\n");
            } else if let Some(than) = d.strip_prefix(b"data:").or_else(|| (d == b"data").then_some(&b""[..])) {
                self.su_kien.extend_from_slice(than.strip_prefix(b" ").unwrap_or(than));
                self.su_kien.push(b'\n');
            }
        }
        false
    }
}

#[cfg(test)]
mod kiem_tra_sse {
    use super::*;

    #[tokio::test]
    async fn ghep_hai_dong_data_o_hai_khuc() {
        let khuc = [
            "data: {\"choices\":\r\n",
            "data: [{\"delta\":{\"content\":\"đủ\"},\"finish_reason\":\"stop\"}]}\r\n",
            "\r\ndata: [DONE]\r\n\r\n",
        ];
        let nguon = futures_util::stream::iter(khuc.map(|s| Ok::<_, std::io::Error>(Bytes::from_static(s.as_bytes()))));
        let bo = BoDich::moi(&json!({}), BangTen::new());
        let ra = Body::from_stream(luong_su_kien(Body::from_stream(nguon), bo));
        let b = to_bytes(ra, 1 << 20).await.expect("đọc luồng");
        let s = std::str::from_utf8(&b).expect("chữ");
        assert!(s.contains("event: response.completed\n"), "{s}");
        assert!(s.contains("\"delta\":\"đủ\""), "{s}");
        assert!(!s.contains("event: response.failed\n"));
    }

    #[tokio::test]
    async fn su_kien_sai_json_khong_duoc_done_che_loi() {
        let nguon = Body::from("data: {\"choices\":\ndata: sai}\n\ndata: [DONE]\n\n");
        let bo = BoDich::moi(&json!({}), BangTen::new());
        let b = to_bytes(Body::from_stream(luong_su_kien(nguon, bo)), 1 << 20).await.expect("đọc luồng");
        let s = std::str::from_utf8(&b).expect("chữ");
        assert!(s.contains("event: response.failed\n"), "{s}");
        assert!(!s.contains("event: response.completed\n"));
    }
}

/// Luồng chat SSE → luồng sự kiện của chuẩn đích. Thân gốc nằm trong trạng thái nên chỗ đồng thời và kết nối tới nguồn
/// sống đúng bằng luồng này.
pub(crate) fn luong_su_kien<B: DichKhuc>(body: Body, mut bo: B) -> impl futures_util::Stream<Item = Result<Bytes, std::io::Error>> {
    let dau = bo.mo_dau();
    let tt = DangDich { nguon: body.into_data_stream(), dem: Vec::new(), su_kien: Vec::new(), bo };
    futures_util::stream::once(async move { Ok(Bytes::from(dau)) }).chain(futures_util::stream::unfold(
        Some(tt),
        |tt| async move {
            let mut c = tt?;
            let mut ra = Vec::new();
            loop {
                let het = match c.nguon.next().await {
                    Some(Ok(khuc)) => {
                        c.dem.extend_from_slice(&khuc);
                        c.dich_dong(&mut ra)
                    }
                    Some(Err(_)) | None => true,
                };
                if het {
                    c.bo.ket_thuc(&mut ra);
                    return Some((Ok(Bytes::from(ra)), None));
                }
                if !ra.is_empty() {
                    return Some((Ok(Bytes::from(ra)), Some(c)));
                }
            }
        },
    ))
}
