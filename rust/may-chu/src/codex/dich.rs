//! Đổi định dạng chat ↔ Responses của Codex. Thuần, không gọi mạng.
//!
//! `/backend-api/codex/responses` luôn đòi `stream: true`, `store: false` và từ chối trần đầu ra; Codex CLI cũng không gửi
//! `temperature`/`top_p`. Vì vậy `max_tokens`, `temperature`, `top_p` của khách bị BỎ (ghi ở `docs/RUST-MAY-CHU.md`).

use std::collections::{BTreeMap, BTreeSet};

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as B64;
use chuyen_tiep_thuan_rs::thuan::che_khoa;
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};

use crate::anh_ai::yeu_cau::{AnhVao, YeuCau};
use crate::loi::LoiApi;

fn loi_400(tin: impl Into<String>) -> LoiApi {
    LoiApi::new(400, tin, Some("invalid_request_error"), Some("invalid_request"))
}

fn co(v: Option<&Value>) -> Option<&Value> {
    v.filter(|v| !v.is_null())
}

/// Các phần chữ của nội dung, nối bằng xuống dòng.
fn chi_chu(nd: Option<&Value>) -> Result<String, LoiApi> {
    match co(nd) {
        None => Ok(String::new()),
        Some(Value::String(s)) => Ok(s.clone()),
        Some(Value::Array(ds)) => {
            let mut ra = Vec::new();
            for p in ds {
                match p.get("type").and_then(Value::as_str) {
                    Some("text") if p["text"].is_string() => ra.push(p["text"].as_str().unwrap_or_default()),
                    Some("refusal") if p["refusal"].is_string() => ra.push(p["refusal"].as_str().unwrap_or_default()),
                    _ => return Err(loi_400("Codex: phần nội dung này chỉ nhận chữ")),
                }
            }
            Ok(ra.join("\n"))
        }
        Some(_) => Err(loi_400("Codex: «content» phải là chuỗi hoặc danh sách")),
    }
}

fn noi_dung_nguoi_dung(nd: Option<&Value>) -> Result<Value, LoiApi> {
    let ds = match co(nd) {
        Some(Value::Array(ds)) => ds,
        _ => return Ok(json!([{"type": "input_text", "text": chi_chu(nd)?}])),
    };
    let mut ra = Vec::new();
    for p in ds {
        match p.get("type").and_then(Value::as_str) {
            Some("text") if p["text"].is_string() => ra.push(json!({"type": "input_text", "text": p["text"]})),
            Some("image_url") if p["image_url"]["url"].is_string() => {
                let mut anh = json!({"type": "input_image", "image_url": p["image_url"]["url"]});
                if let Some(d) = co(p["image_url"].get("detail")) {
                    anh["detail"] = d.clone();
                }
                ra.push(anh);
            }
            Some("file") if p["file"]["file_data"].is_string() => ra.push(json!({
                "type": "input_file", "filename": p["file"]["filename"], "file_data": p["file"]["file_data"]
            })),
            _ => return Err(loi_400("Codex: nội dung chỉ nhận phần «text», «image_url» và «file»")),
        }
    }
    Ok(Value::Array(ra))
}

/// Yêu cầu chat → thân gửi Codex. `model` đã bỏ tiền tố.
pub fn yeu_cau(than: &Value, model: &str) -> Result<Value, LoiApi> {
    let tin = than
        .get("messages")
        .and_then(Value::as_array)
        .filter(|a| !a.is_empty())
        .ok_or_else(|| loi_400("Thiếu «messages»"))?;
    let mut chi_dan: Vec<String> = Vec::new();
    let mut muc: Vec<Value> = Vec::new();
    for t in tin {
        match t.get("role").and_then(Value::as_str) {
            Some("system" | "developer") => chi_dan.push(chi_chu(t.get("content"))?),
            Some("user") => muc.push(json!({
                "type": "message", "role": "user", "content": noi_dung_nguoi_dung(t.get("content"))?
            })),
            Some("assistant") => {
                let chu = chi_chu(t.get("content"))?;
                if !chu.is_empty() {
                    muc.push(json!({
                        "type": "message", "role": "assistant", "content": [{"type": "output_text", "text": chu}]
                    }));
                }
                for g in t.get("tool_calls").and_then(Value::as_array).into_iter().flatten() {
                    muc.push(json!({
                        "type": "function_call", "call_id": g["id"],
                        "name": g["function"]["name"], "arguments": g["function"]["arguments"]
                    }));
                }
            }
            Some("tool") => muc.push(json!({
                "type": "function_call_output", "call_id": t["tool_call_id"], "output": chi_chu(t.get("content"))?
            })),
            _ => return Err(loi_400("Codex: «role» phải là system, developer, user, assistant hoặc tool")),
        }
    }
    chi_dan.retain(|s| !s.trim().is_empty());
    let chi_dan = if chi_dan.is_empty() { "You are a helpful assistant.".to_string() } else { chi_dan.join("\n\n") };

    // Khoá bộ đệm prompt ổn định theo hội thoại (chỉ dẫn + lượt đầu): lượt sau của cùng hội thoại đỡ tốn hạn mức.
    let mut bam = Sha256::new();
    bam.update(chi_dan.as_bytes());
    bam.update(muc.first().map(Value::to_string).unwrap_or_default().as_bytes());
    let khoa_dem: String = bam.finalize().iter().take(16).map(|b| format!("{b:02x}")).collect();

    let mut ra = Map::new();
    ra.insert("model".into(), json!(model));
    ra.insert("stream".into(), json!(true));
    ra.insert("store".into(), json!(false));
    ra.insert("instructions".into(), json!(chi_dan));
    ra.insert("input".into(), Value::Array(muc));
    ra.insert("prompt_cache_key".into(), json!(khoa_dem));
    if let Some(p) = co(than.get("parallel_tool_calls")) {
        ra.insert("parallel_tool_calls".into(), p.clone());
    }
    if let Some(e) = co(than.get("reasoning_effort")) {
        ra.insert("reasoning".into(), json!({"effort": e}));
    }
    if let Some(ds) = than.get("tools").and_then(Value::as_array).filter(|a| !a.is_empty()) {
        let mut tools = Vec::new();
        for t in ds {
            if t["type"] != "function" || !t["function"]["name"].is_string() {
                return Err(loi_400("Codex: «tools» chỉ nhận công cụ «function» có «name»"));
            }
            let mut ham = Map::from_iter([("type".to_string(), json!("function"))]);
            for k in ["name", "description", "parameters"] {
                if let Some(v) = co(t["function"].get(k)) {
                    ham.insert(k.into(), v.clone());
                }
            }
            // Chuẩn chat mặc định KHÔNG nghiêm ngặt, chuẩn Responses mặc định CÓ: phải ghi rõ kẻo schema của khách bị từ chối.
            ham.insert("strict".into(), co(t["function"].get("strict")).cloned().unwrap_or(json!(false)));
            tools.push(Value::Object(ham));
        }
        ra.insert("tools".into(), Value::Array(tools));
        if let Some(c) = co(than.get("tool_choice")) {
            let c = match c["function"]["name"].as_str() {
                Some(ten) => json!({"type": "function", "name": ten}),
                None => c.clone(),
            };
            ra.insert("tool_choice".into(), c);
        }
    }
    if let Some(f) = co(than.get("response_format")) {
        let khuon = match f["json_schema"].as_object() {
            Some(s) => {
                let mut k = s.clone();
                k.insert("type".into(), json!("json_schema"));
                Value::Object(k)
            }
            None => f.clone(),
        };
        ra.insert("text".into(), json!({"format": khuon}));
    }
    Ok(Value::Object(ra))
}

/// Yêu cầu vẽ (hoặc sửa ảnh gửi kèm) → thân gửi Codex. `model` là model trò chuyện đứng ra gọi công cụ vẽ; model vẽ để OpenAI chọn.
pub fn yeu_cau_anh(yc: &YeuCau, model: &str) -> Value {
    // Mọi đời model vẽ đều nhận ba khổ này.
    let kho = match yc.kich {
        None => "auto",
        Some((r, c)) if r * 5 > c * 6 => "1536x1024",
        Some((r, c)) if c * 5 > r * 6 => "1024x1536",
        Some(_) => "1024x1024",
    };
    let url = |a: &AnhVao| format!("data:{};base64,{}", a.kieu, B64.encode(&a.du_lieu));
    let mut nd = vec![json!({"type": "input_text", "text": yc.prompt})];
    nd.extend(yc.anh.iter().map(|a| json!({"type": "input_image", "image_url": url(a)})));
    let mut cong_cu = json!({"type": "image_generation", "size": kho, "output_format": "png"});
    if let Some(m) = &yc.mat_na {
        cong_cu["input_image_mask"] = json!({"image_url": url(m)});
    }
    json!({
        "model": model, "stream": true, "store": false,
        "instructions": "Use the image generation tool once to fulfil the request.",
        "input": [{"type": "message", "role": "user", "content": nd}],
        "tools": [cong_cu], "tool_choice": {"type": "image_generation"}
    })
}

struct Goi {
    id: Value,
    ten: Value,
    tham_so: String,
    /// Nguồn đã báo xong riêng lời gọi này.
    xong: bool,
}

/// Lỗi do nguồn báo TRONG luồng: (mã có cấu trúc, thông điệp đã che bí mật).
pub type LoiLuong = (String, String);

/// Máy trạng thái đổi sự kiện Responses thành khúc chat. Bản không stream lấy kết quả từ chính trạng thái này.
pub struct DichSse {
    id: String,
    luc: u64,
    model: String,
    kem_usage: bool,
    nhay_cam: Vec<String>,
    da_vai: bool,
    chu: String,
    tu_choi: String,
    /// `(output_index, content_index)` của phần đã phát, tránh lặp khi nhận bản trọn.
    phan_da_phat: BTreeSet<(u64, u64)>,
    goi: Vec<Goi>,
    /// `output_index` → vị trí trong `goi`.
    vi_tri_goi: BTreeMap<u64, usize>,
    usage: Value,
    ket: Option<&'static str>,
    /// Nguồn đã bắt đầu trả lời: từ đây không được đổi tài khoản nữa.
    pub bat_dau: bool,
    pub loi: Option<LoiLuong>,
    /// Ảnh đã vẽ xong.
    pub anh: Vec<Vec<u8>>,
    /// Sự kiện `error` có thể chỉ là thông báo (Codex CLI bỏ qua mã lạ): chỉ dùng nếu luồng dừng mà không có kết.
    loi_nhac: Option<LoiLuong>,
}

impl DichSse {
    pub fn moi(than: &Value, luc: u64, nhay_cam: Vec<String>) -> Self {
        Self {
            id: format!("chatcmpl-{:032x}", rand::random::<u128>()),
            luc,
            model: than["model"].as_str().unwrap_or_default().to_string(),
            kem_usage: than["stream_options"]["include_usage"] == json!(true),
            nhay_cam,
            da_vai: false,
            chu: String::new(),
            tu_choi: String::new(),
            phan_da_phat: BTreeSet::new(),
            goi: Vec::new(),
            vi_tri_goi: BTreeMap::new(),
            usage: Value::Null,
            ket: None,
            bat_dau: false,
            loi: None,
            anh: Vec::new(),
            loi_nhac: None,
        }
    }

    /// Chữ model trả lời; chỉ có lời từ chối thì trả lời đó để nơi báo lỗi không nhận chuỗi rỗng.
    pub fn chu(&self) -> &str {
        if self.chu.is_empty() { &self.tu_choi } else { &self.chu }
    }

    pub fn xong(&self) -> bool {
        self.ket.is_some()
    }

    fn khuc(&mut self, ra: &mut Vec<u8>, mut delta: Value, ket: Option<&str>) {
        if ket.is_none() && !std::mem::replace(&mut self.da_vai, true) {
            delta["role"] = json!("assistant");
        }
        let k = json!({
            "id": self.id, "object": "chat.completion.chunk", "created": self.luc, "model": self.model,
            "choices": [{"index": 0, "delta": delta, "finish_reason": ket}]
        });
        ra.extend_from_slice(format!("data: {k}\n\n").as_bytes());
    }

    fn them_chu(&mut self, phan: (u64, u64), chu: &str, ra: &mut Vec<u8>) {
        if !chu.is_empty() {
            self.bat_dau = true;
            self.phan_da_phat.insert(phan);
            self.chu.push_str(chu);
            self.khuc(ra, json!({"content": chu}), None);
        }
    }

    fn them_tu_choi(&mut self, phan: (u64, u64), chu: &str, ra: &mut Vec<u8>) {
        if !chu.is_empty() {
            self.bat_dau = true;
            self.phan_da_phat.insert(phan);
            self.tu_choi.push_str(chu);
            self.khuc(ra, json!({"refusal": chu}), None);
        }
    }

    fn mo_goi(&mut self, i: u64, muc: &Value, ra: &mut Vec<u8>) -> usize {
        if let Some(&v) = self.vi_tri_goi.get(&i) {
            return v;
        }
        let v = self.goi.len();
        self.vi_tri_goi.insert(i, v);
        self.goi.push(Goi { id: muc["call_id"].clone(), ten: muc["name"].clone(), tham_so: String::new(), xong: false });
        let ham = json!({"name": muc["name"], "arguments": ""});
        let d = json!({"tool_calls": [{"index": v, "id": muc["call_id"], "type": "function", "function": ham}]});
        self.khuc(ra, d, None);
        v
    }

    fn them_tham_so(&mut self, v: usize, them: &str, ra: &mut Vec<u8>) {
        if let Some(g) = self.goi.get_mut(v).filter(|_| !them.is_empty()) {
            g.tham_so.push_str(them);
            self.khuc(ra, json!({"tool_calls": [{"index": v, "function": {"arguments": them}}]}), None);
        }
    }

    fn doc_loi(&self, e: &Value) -> LoiLuong {
        let nhay_cam: Vec<&str> = self.nhay_cam.iter().map(String::as_str).collect();
        let tin = e["message"].as_str().filter(|s| !s.is_empty()).unwrap_or("Codex báo lỗi, không kèm lý do");
        (e["code"].as_str().unwrap_or("upstream_error").to_string(), che_khoa(tin, &nhay_cam))
    }

    /// Nạp một sự kiện; khúc chat sinh ra được nối vào `ra`.
    pub fn nap(&mut self, sk: &Value, ra: &mut Vec<u8>) {
        let i = sk["output_index"].as_u64().unwrap_or(0);
        let phan = (i, sk["content_index"].as_u64().unwrap_or(0));
        let muc = &sk["item"];
        match sk["type"].as_str().unwrap_or("") {
            "response.output_text.delta" => {
                self.them_chu(phan, sk["delta"].as_str().unwrap_or(""), ra);
            }
            "response.refusal.delta" => {
                self.them_tu_choi(phan, sk["delta"].as_str().unwrap_or(""), ra);
            }
            "response.output_item.added" => {
                self.bat_dau = true;
                if muc["type"] == "function_call" {
                    self.mo_goi(i, muc, ra);
                }
            }
            "response.function_call_arguments.delta" => {
                if let Some(&v) = self.vi_tri_goi.get(&i) {
                    self.them_tham_so(v, sk["delta"].as_str().unwrap_or(""), ra);
                }
            }
            "response.output_item.done" => {
                self.bat_dau = true;
                if muc["type"] == "function_call" {
                    let v = self.mo_goi(i, muc, ra);
                    // Bản trọn chỉ dùng khi chưa nhận khúc nào, không cộng cả hai.
                    if self.goi[v].tham_so.is_empty() {
                        self.them_tham_so(v, muc["arguments"].as_str().unwrap_or(""), ra);
                    }
                    self.goi[v].xong = matches!(muc["status"].as_str(), None | Some("completed"));
                } else if muc["type"] == "image_generation_call" {
                    self.anh.extend(muc["result"].as_str().and_then(|b| B64.decode(b).ok()).filter(|b| !b.is_empty()));
                } else if muc["type"] == "message" {
                    for (j, p) in muc["content"].as_array().into_iter().flatten().enumerate() {
                        let phan = (i, j as u64);
                        if self.phan_da_phat.contains(&phan) {
                            continue;
                        }
                        if let Some(chu) = p["refusal"].as_str() {
                            self.them_tu_choi(phan, chu, ra);
                        } else {
                            self.them_chu(phan, p["text"].as_str().unwrap_or(""), ra);
                        }
                    }
                }
            }
            "response.completed" | "response.incomplete" => {
                self.bat_dau = true;
                let r = &sk["response"];
                if let Some(u) = co(r.get("usage")) {
                    let so = |v: &Value| v.as_u64().unwrap_or(0);
                    let (vao, het) = (so(&u["input_tokens"]), so(&u["output_tokens"]));
                    self.usage = json!({
                        "prompt_tokens": vao, "completion_tokens": het,
                        "total_tokens": u["total_tokens"].as_u64().unwrap_or(vao + het),
                        "prompt_tokens_details": {"cached_tokens": so(&u["input_tokens_details"]["cached_tokens"])},
                        "completion_tokens_details":
                            {"reasoning_tokens": so(&u["output_tokens_details"]["reasoning_tokens"])}
                    });
                }
                let ket = match r["incomplete_details"]["reason"].as_str() {
                    Some("content_filter") => "content_filter",
                    Some(_) => "length",
                    None if !self.goi.is_empty() => "tool_calls",
                    None => "stop",
                };
                self.ket = Some(ket);
                // Lượt bị cắt: nói rõ lời gọi nào đã trọn để nơi nhận không chạy lời gọi dở. Lượt xong bình thường giữ đúng khuôn OpenAI.
                if matches!(ket, "length" | "content_filter") {
                    let ds: Vec<Value> = self.goi.iter().enumerate().filter(|(_, g)| g.xong)
                        .map(|(v, _)| json!({"index": v, "status": "completed", "function": {"arguments": ""}})).collect();
                    if !ds.is_empty() {
                        self.khuc(ra, json!({"tool_calls": ds}), None);
                    }
                }
                self.khuc(ra, json!({}), Some(ket));
                if self.kem_usage {
                    let k = json!({
                        "id": self.id, "object": "chat.completion.chunk", "created": self.luc, "model": self.model,
                        "choices": [], "usage": self.usage
                    });
                    ra.extend_from_slice(format!("data: {k}\n\n").as_bytes());
                }
                ra.extend_from_slice(b"data: [DONE]\n\n");
            }
            "response.failed" => self.loi = Some(self.doc_loi(&sk["response"]["error"])),
            "error" => {
                let e = co(sk.get("error")).unwrap_or(sk);
                self.loi_nhac = Some(self.doc_loi(e));
            }
            _ => {}
        }
    }

    /// Luồng dừng khi chưa có sự kiện kết: lỗi cần báo cho khách.
    pub fn loi_dut(&mut self, ly_do: &str) -> LoiLuong {
        self.loi
            .take()
            .or_else(|| self.loi_nhac.take())
            .unwrap_or_else(|| ("stream_interrupted".to_string(), format!("Codex: {ly_do}")))
    }

    /// Câu trả lời trọn (không stream).
    pub fn tron(&self) -> Value {
        let noi_dung = if self.chu.is_empty() && (!self.goi.is_empty() || !self.tu_choi.is_empty()) {
            Value::Null
        } else {
            json!(self.chu)
        };
        let mut tin = json!({"role": "assistant", "content": noi_dung});
        if !self.tu_choi.is_empty() {
            tin["refusal"] = json!(self.tu_choi);
        }
        if !self.goi.is_empty() {
            tin["tool_calls"] = self
                .goi
                .iter()
                .map(|g| {
                    let mut v = json!({"id": g.id, "type": "function", "function": {"name": g.ten, "arguments": g.tham_so}});
                    if g.xong && matches!(self.ket, Some("length" | "content_filter")) {
                        v["status"] = json!("completed");
                    }
                    v
                })
                .collect();
        }
        json!({
            "id": self.id, "object": "chat.completion", "created": self.luc, "model": self.model,
            "choices": [{"index": 0, "message": tin, "finish_reason": self.ket}], "usage": self.usage
        })
    }
}

#[cfg(test)]
mod kiem {
    use super::*;

    #[test]
    fn tu_choi_di_qua_truong_refusal() {
        let mut dich = DichSse::moi(&json!({"model": "mau"}), 1, Vec::new());
        let mut ra = Vec::new();
        dich.nap(&json!({"type": "response.refusal.delta", "output_index": 0, "delta": "Không làm được"}), &mut ra);
        dich.nap(&json!({"type": "response.completed", "response": {}}), &mut ra);
        let stream = String::from_utf8(ra).expect("utf8");
        assert!(stream.contains("\"refusal\":\"Không làm được\""), "{stream}");
        assert!(!stream.contains("\"content\":\"Không làm được\""), "{stream}");
        let tron = dich.tron();
        assert_eq!(tron["choices"][0]["message"]["content"], Value::Null);
        assert_eq!(tron["choices"][0]["message"]["refusal"], json!("Không làm được"));
    }

    #[test]
    fn chi_co_loi_tu_choi_thi_chu_tra_loi_tu_choi() {
        let mut dich = DichSse::moi(&json!({"model": "mau"}), 1, Vec::new());
        dich.nap(&json!({"type": "response.refusal.delta", "delta": "Không vẽ được"}), &mut Vec::new());
        assert_eq!(dich.chu(), "Không vẽ được");
        assert_eq!(dich.tron()["choices"][0]["message"]["content"], Value::Null);
    }

    #[test]
    fn ban_tron_bo_sung_phan_tu_choi_chua_phat_va_khong_lap_chu() {
        let mut dich = DichSse::moi(&json!({"model": "mau"}), 1, Vec::new());
        let mut ra = Vec::new();
        dich.nap(&json!({
            "type": "response.output_text.delta", "output_index": 2, "content_index": 0, "delta": "Đã đọc"
        }), &mut ra);
        dich.nap(&json!({
            "type": "response.output_item.done", "output_index": 2,
            "item": {"type": "message", "content": [
                {"type": "output_text", "text": "Đã đọc"},
                {"type": "refusal", "refusal": "Không làm được"}
            ]}
        }), &mut ra);
        dich.nap(&json!({"type": "response.completed", "response": {}}), &mut ra);
        let stream = String::from_utf8(ra).expect("utf8");
        assert_eq!(stream.matches("\"content\":\"Đã đọc\"").count(), 1, "{stream}");
        assert_eq!(stream.matches("\"refusal\":\"Không làm được\"").count(), 1, "{stream}");
        let tron = dich.tron();
        assert_eq!(tron["choices"][0]["message"]["content"], "Đã đọc");
        assert_eq!(tron["choices"][0]["message"]["refusal"], "Không làm được");
    }
}
