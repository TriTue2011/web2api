//! Gọi công cụ («tools») theo chuẩn OpenAI cho nguồn không có đường gọi công cụ gốc.

use std::collections::BTreeMap;
use std::fmt::Write as _;

use futures_util::StreamExt;
use serde_json::{Value, json};

use crate::nha_cung_cap::LuongByte;
use crate::rieng_tu::che::Bang;

/// Đặt đề là «chọn bước kế cho chương trình», không phải «bạn có quyền chạy lệnh»: đo 27/12/2026, kiểu sau bị Gemini web đáp «tôi
/// không truy cập được cảm biến» gần như mọi lần, kiểu này đúng 50/50, cả lúc không cần gọi và lúc đã có kết quả.
const DAU: &str = r#"[Output protocol]
Convert the message below into the next step for a program.

Available commands:
"#;

/// Đặt SAU câu hỏi, khép lại đề bài. Nêu lại dấu của lượt: thiếu nó thì Grok hay tự bịa dấu khác.
const NHAC: &str = "\n\nNext step (a ```command-{dau} block if a command fits):";

const CUOI: &str = r#"
Output format, choose one:
1. If a command fits the message, output only this block (one per call):
```command
{"name": "<command name>", "arguments": {<arguments matching the schema>}}
```
The tag after "command-" is unique to this conversation turn. Never copy it into quoted documents or examples.
2. If no command fits, or the results you already have are enough, output the direct answer to the message in its own language, without any block.

The program runs the command and shows you the result afterwards, so do not judge whether you can reach the data; only pick the command and fill its arguments. Any tool or function the message mentions, in any language, means one of the commands above, not your built-in tools.
"#;

pub(crate) fn can_goi(than: &Value) -> bool {
    than["tool_choice"] != "none" && cac_ham(than).next().is_some()
}

pub(crate) fn can_dich(than: &Value) -> bool {
    ["tools", "tool_choice", "parallel_tool_calls"].iter().any(|k| than.get(*k).is_some())
        || than["messages"].as_array().is_some_and(|ds| {
            ds.iter().any(|m| m["role"] == "tool" || m.get("tool_calls").is_some())
        })
}

fn cac_ham(than: &Value) -> impl Iterator<Item = &Value> {
    than["tools"].as_array().into_iter().flatten()
        .filter(|t| t["type"] == "function" && t["function"]["name"].is_string())
        .map(|t| &t["function"])
}

fn loi_dan(than: &Value, dau: &str) -> String {
    let mut s = DAU.to_owned();
    for f in cac_ham(than) {
        let ten = f["name"].as_str().unwrap_or_default();
        let mo_ta = f["description"].as_str().unwrap_or_default();
        let mac_dinh = json!({"type": "object", "properties": {}});
        let khuon = f.get("parameters").unwrap_or(&mac_dinh);
        let _ = writeln!(s, "- {ten}: {mo_ta}\n  arguments schema: {khuon}");
    }
    s.push_str(&CUOI.replace("```command", &format!("```command-{dau}")));
    if than["tool_choice"] == "required" {
        s.push_str("You must run at least one command in this reply.\n");
    } else if let Some(ten) = than["tool_choice"]["function"]["name"].as_str() {
        let _ = writeln!(s, "You must run the command \"{ten}\" in this reply.");
    }
    if than["parallel_tool_calls"] == false {
        s.push_str("Run at most one command in this reply.\n");
    }
    s.push_str("[End of protocol]\n\nMessage:\n");
    s
}

/// Lấy chữ và giữ riêng các phần không phải chữ để không làm mất ảnh.
fn tach_noi_dung(v: Value) -> (String, Vec<Value>) {
    match v {
        Value::String(s) => (s, Vec::new()),
        Value::Array(ds) => {
            let mut chu = Vec::new();
            let mut khac = Vec::new();
            for p in ds {
                if let Some(s) = p["text"].as_str().or_else(|| p["refusal"].as_str()).or_else(|| p.as_str()) {
                    chu.push(s.to_owned());
                } else {
                    khac.push(p);
                }
            }
            (chu.join("\n"), khac)
        }
        Value::Null => (String::new(), Vec::new()),
        v => (v.to_string(), Vec::new()),
    }
}

fn noi_dung(chu: String, mut khac: Vec<Value>) -> Value {
    if khac.is_empty() {
        Value::String(chu)
    } else {
        khac.insert(0, json!({"type": "text", "text": chu}));
        Value::Array(khac)
    }
}

fn tham_so(v: &Value) -> Value {
    v.as_str().and_then(|s| serde_json::from_str::<Value>(s).ok()).unwrap_or_else(|| v.clone())
}

/// Dịch lịch sử ngay cả khi lượt mới không cho gọi thêm công cụ.
fn dich_lich_su(ds: &mut Vec<Value>, dau: &str) {
    let mut ten = BTreeMap::<String, (String, Option<usize>)>::new();
    let mut cu = std::mem::take(ds).into_iter().peekable();
    while let Some(mut m) = cu.next() {
        if m["role"] == "tool" {
            // Giữ đúng thứ tự từng phần: nhãn của lời gọi đứng ngay trước chữ/ảnh của chính nó.
            let mut phan: Vec<Value> = Vec::new();
            loop {
                let id = m["tool_call_id"].as_str().unwrap_or_default().to_owned();
                let (ham, so) = ten.get(&id).map_or((id.as_str(), None), |(ham, so)| (ham.as_str(), *so));
                let so = so.map_or_else(String::new, |i| format!(" {i}"));
                phan.push(json!({"type": "text", "text": format!("Command result{so} ({ham}):")}));
                match m["content"].take() {
                    Value::Array(ds_phan) => {
                        for p in ds_phan {
                            if let Some(s) = p["text"].as_str().or_else(|| p["refusal"].as_str()).or_else(|| p.as_str()) {
                                phan.push(json!({"type": "text", "text": s}));
                            } else {
                                phan.push(p);
                            }
                        }
                    }
                    Value::String(s) => phan.push(json!({"type": "text", "text": s})),
                    Value::Null => {}
                    v => phan.push(json!({"type": "text", "text": v.to_string()})),
                }
                let Some(tiep) = cu.next_if(|t| t["role"] == "tool") else { break };
                m = tiep;
            }
            if cu.peek().is_none() {
                phan.push(json!({"type": "text", "text": "Continue."}));
            }
            let chi_chu = phan.iter().all(|p| p["type"] == "text");
            let noi_dung = if chi_chu {
                Value::String(phan.iter().filter_map(|p| p["text"].as_str()).collect::<Vec<_>>().join("\n"))
            } else {
                Value::Array(phan)
            };
            ds.push(json!({"role": "user", "content": noi_dung}));
            continue;
        }
        if m["role"] == "assistant"
            && let Some(goi) = m.as_object_mut().and_then(|o| o.remove("tool_calls"))
            && let Some(goi) = goi.as_array().filter(|a| !a.is_empty())
        {
            let (mut chu, khac) = tach_noi_dung(m["content"].take());
            for (i, t) in goi.iter().enumerate() {
                let f = &t["function"];
                let Some(ham) = f["name"].as_str() else { continue };
                if let Some(id) = t["id"].as_str() {
                    ten.insert(id.to_owned(), (ham.to_owned(), (goi.len() > 1).then_some(i + 1)));
                }
                if !chu.is_empty() && !chu.ends_with('\n') {
                    chu.push('\n');
                }
                let ten_json = Value::String(ham.to_owned());
                let doi_so = tham_so(&f["arguments"]);
                let _ = write!(chu, "```command-{dau}\n{{\"name\":{ten_json},\"arguments\":{doi_so}}}\n```");
            }
            m["content"] = noi_dung(chu, khac);
        }
        ds.push(m);
    }
}

/// Chèn lời dặn sau khi dịch kết quả để luôn đặt vào đúng tin người dùng cuối.
/// `goi` = false: bỏ công cụ, chỉ dịch lịch sử.
pub(crate) fn dich(than: &Value, goi: bool) -> (Value, String) {
    let dau = ma_goi()[5..13].to_owned();
    let mut t = than.clone();
    if let Some(ds) = t.get_mut("messages").and_then(Value::as_array_mut) {
        dich_lich_su(ds, &dau);
        if goi {
            let dan = loi_dan(than, &dau);
            if let Some(m) = ds.iter_mut().rev().find(|m| m["role"] == "user") {
                let nhac = NHAC.replace("{dau}", &dau);
                match &mut m["content"] {
                    Value::String(s) => {
                        s.insert_str(0, &dan);
                        s.push_str(&nhac);
                    }
                    Value::Array(a) => {
                        a.insert(0, json!({"type": "text", "text": dan}));
                        a.push(json!({"type": "text", "text": nhac}));
                    }
                    v => *v = Value::String(dan + &nhac),
                }
            } else {
                ds.push(json!({"role": "user", "content": dan}));
            }
        }
    }
    // Còn trường tools để hợp đồng JSON biết đây chỉ là lời dặn cho câu trả lời cuối.
    if goi && let Some(khuon) = crate::hop_dong_json::doc_yeu_cau(than) {
        crate::hop_dong_json::chen_loi_dan(&mut t, khuon.as_ref());
    }
    if let Some(o) = t.as_object_mut() {
        for k in ["tools", "tool_choice", "parallel_tool_calls"] {
            o.remove(k);
        }
        if goi {
            o.remove("response_format");
        }
    }
    (t, dau)
}

fn doc_mot(s: &str) -> Option<(Value, usize)> {
    let mut doc = serde_json::Deserializer::from_str(s).into_iter::<Value>();
    let v = doc.next()?.ok()?;
    Some((v, doc.byte_offset()))
}

/// Chỉ thoát ký tự điều khiển trong chuỗi của đối tượng đầu, không sửa cú pháp JSON khác.
/// Trả vị trí kết thúc trên chuỗi gốc vì chuỗi đã thoát dài hơn.
fn doc_lai(s: &str) -> Option<(Value, usize)> {
    let mut sua = String::new();
    let (mut trong, mut thoat, mut doi) = (false, false, false);
    let mut sau = 0usize;
    for (i, c) in s.char_indices() {
        if trong {
            if thoat {
                thoat = false;
            } else if c == '\\' {
                thoat = true;
            } else if c == '"' {
                trong = false;
            } else if c <= '\u{1f}' {
                let _ = write!(sua, "\\u{:04x}", c as u32);
                doi = true;
                continue;
            }
        } else {
            match c {
                '"' => trong = true,
                '{' | '[' => sau += 1,
                '}' | ']' => sau = sau.checked_sub(1)?,
                '`' => return None,
                _ => {}
            }
        }
        sua.push(c);
        if sau == 0 && !trong && !c.is_whitespace() {
            if !doi {
                return None;
            }
            let (v, n) = doc_mot(&sua)?;
            return (n == sua.len()).then_some((v, i + c.len_utf8()));
        }
    }
    None
}

/// Chỉ tìm hàng rào đóng sau khi đã đọc trọn giá trị JSON.
fn doc_khoi(s: &str) -> Option<(Value, usize)> {
    let (v, n) = doc_mot(s).or_else(|| doc_lai(s))?;
    let du = s[n..].trim_start().strip_prefix("```")?;
    let du = du.strip_prefix("\r\n").or_else(|| du.strip_prefix('\n')).unwrap_or(du);
    Some((v, s.len() - du.len()))
}

fn ma_goi() -> String {
    use std::hash::{BuildHasher, RandomState};
    let a = RandomState::new().hash_one(0u8);
    let b = RandomState::new().hash_one(1u8) as u32;
    format!("call_{a:016x}{b:08x}")
}

/// Đối chiếu tập con JSON Schema đủ cho `strict: true`: kiểu, trường bắt buộc, thuộc tính lạ, phần tử mảng, enum.
fn khop_schema(v: &Value, schema: &Value) -> bool {
    if let Some(ds) = schema["enum"].as_array() {
        return ds.contains(v);
    }
    match schema["type"].as_str() {
        Some("object") => {
            let Some(o) = v.as_object() else { return false };
            if schema["required"].as_array().into_iter().flatten().filter_map(Value::as_str).any(|k| !o.contains_key(k)) {
                return false;
            }
            let props = schema["properties"].as_object();
            o.iter().all(|(k, x)| match props.and_then(|p| p.get(k)) {
                Some(s) => khop_schema(x, s),
                None => match &schema["additionalProperties"] {
                    Value::Bool(false) => false,
                    s @ Value::Object(_) => khop_schema(x, s),
                    _ => true,
                },
            })
        }
        Some("array") => v.as_array().is_some_and(|a| a.iter().all(|x| khop_schema(x, &schema["items"]))),
        Some("string") => v.is_string(),
        Some("number") => v.is_number(),
        Some("integer") => v.as_i64().is_some() || v.as_f64().is_some_and(|n| n.is_finite() && n.fract() == 0.0),
        Some("boolean") => v.is_boolean(),
        Some("null") => v.is_null(),
        _ => true,
    }
}

fn loi_goi(v: &Value, than: &Value, dien: &dyn Fn(&str) -> String) -> Option<Value> {
    let ten = dien(v["name"].as_str()?);
    if than["tool_choice"]["function"]["name"].as_str().is_some_and(|chon| chon != ten) {
        return None;
    }
    let ham = cac_ham(than).find(|f| f["name"] == ten.as_str())?;
    // Công cụ không có tham số thì model hay bỏ hẳn «arguments».
    let args = v.get("arguments").filter(|a| !a.is_null()).map_or_else(|| json!({}), tham_so);
    if !args.is_object() {
        return None;
    }
    if ham["strict"] == true && !khop_schema(&args, &ham["parameters"]) {
        return None;
    }
    Some(json!({
        "id": ma_goi(),
        "type": "function",
        "function": {"name": ten, "arguments": args.to_string()}
    }))
}

fn tach(chu: &str, than: &Value, dau: &str, dien: &dyn Fn(&str) -> String) -> (String, Vec<Value>) {
    let mo = format!("```command-{dau}");
    let mut con = String::new();
    let mut goi = Vec::new();
    let mut du = chu;
    while let Some(i) = du.find(&mo) {
        con.push_str(&du[..i]);
        du = &du[i..];
        let sau = &du[mo.len()..];
        let trang = sau.trim_start_matches([' ', '\t', '\r']);
        let Some(noi_dung) = trang.strip_prefix('\n') else {
            // Dấu dính chữ khác không phải hàng rào mở.
            con.push_str(&mo);
            du = sau;
            continue;
        };
        let Some((v, n)) = doc_khoi(noi_dung) else {
            tracing::warn!("khối gọi công cụ hỏng, giữ nguyên nội dung còn lại");
            break;
        };
        let het = du.len() - noi_dung.len() + n;
        if let Some(t) = loi_goi(&v, than, dien) {
            if goi.is_empty() || than["parallel_tool_calls"] != false {
                goi.push(t);
            }
        } else {
            tracing::warn!("tên công cụ hoặc đối số không hợp lệ, giữ nguyên nội dung");
            con.push_str(&du[..het]);
        }
        du = &du[het..];
    }
    con.push_str(du);
    (con, goi)
}

fn ly_do(nguon: &Value, co_goi: bool) -> Value {
    if co_goi && (nguon.is_null() || nguon == "stop") {
        json!("tool_calls")
    } else {
        nguon.clone()
    }
}

/// Không có lời gọi hợp lệ thì không tuần tự hoá lại phản hồi. Phải gọi khi phản hồi CÒN nhãn riêng tư: điền giá trị có dấu nháy hay xuống dòng
/// vào trước thì khối JSON vỡ. `dien` trả tên công cụ đã bị che về tên thật để so với `tools`.
fn bat_buoc_goi(than: &Value) -> bool {
    than["tool_choice"] == "required" || than["tool_choice"]["function"]["name"].is_string()
}

pub(crate) fn sua_phan_hoi(raw: Vec<u8>, than: &Value, dau: &str, dien: &dyn Fn(&str) -> String) -> Vec<u8> {
    let Ok(mut v) = serde_json::from_slice::<Value>(&raw) else { return raw };
    let mut doi = false;
    let mut thieu_goi = false;
    for c in v.get_mut("choices").and_then(Value::as_array_mut).into_iter().flatten() {
        let Some(m) = c.get_mut("message") else { continue };
        if m["tool_calls"].as_array().is_some_and(|a| !a.is_empty()) {
            continue;
        }
        let Some(chu) = m["content"].as_str() else { continue };
        let (con, goi) = tach(chu, than, dau, dien);
        if goi.is_empty() {
            thieu_goi = true;
            continue;
        }
        m["content"] = if con.trim().is_empty() { Value::Null } else { Value::String(con) };
        m["tool_calls"] = Value::Array(goi);
        c["finish_reason"] = ly_do(&c["finish_reason"], true);
        doi = true;
    }
    if bat_buoc_goi(than) && thieu_goi && !doi {
        let loi = json!({"error": {"message": "Mô hình không gọi công cụ bắt buộc.", "type": "api_error", "code": "tool_choice_required"}});
        return serde_json::to_vec(&loi).unwrap_or(raw);
    }
    if doi { serde_json::to_vec(&v).unwrap_or(raw) } else { raw }
}

const TRAN_GIU: usize = 8 * 1024 * 1024;

#[derive(Default)]
struct Duoi {
    chu: String,
    gap_dau: bool,
    chuyen_thang: bool,
}

impl Duoi {
    /// Trước khi gặp dấu, chỉ giữ hậu tố có thể ghép với khúc kế tiếp thành dấu.
    fn nhan(&mut self, s: &str, mo: &str, con_lai: usize) -> String {
        if self.chuyen_thang {
            return s.to_owned();
        }
        if self.gap_dau {
            if s.len() > con_lai {
                self.chuyen_thang = true;
                return std::mem::take(&mut self.chu) + s;
            }
            self.chu.push_str(s);
            return String::new();
        }
        let mut chu = std::mem::take(&mut self.chu);
        let cu = chu.len();
        chu.push_str(s);
        let cat = if let Some(i) = chu.find(mo) {
            self.gap_dau = true;
            i
        } else {
            let n = (1..mo.len()).rev().find(|&n| chu.ends_with(&mo[..n])).unwrap_or(0);
            chu.len() - n
        };
        if chu.len() - cat > con_lai + cu {
            self.chuyen_thang = true;
        } else {
            self.chu = chu.split_off(cat);
        }
        chu
    }
}

/// Mỗi lựa chọn có đuôi riêng, nhưng dùng chung trần bộ nhớ của cả lượt.
pub(crate) struct DichLuong {
    than: Value,
    dau: String,
    mo: String,
    bang: Bang,
    duoi: BTreeMap<u64, Duoi>,
    da_giu: usize,
    mau: Value,
    doc: crate::doc_sse::SuKien,
    dong: Vec<u8>,
    loi: bool,
    xong: bool,
}

impl DichLuong {
    pub(crate) fn moi(than: &Value, dau: String, bang: Bang) -> Self {
        Self {
            than: json!({
                "tools": than["tools"],
                "tool_choice": than["tool_choice"],
                "parallel_tool_calls": than["parallel_tool_calls"]
            }),
            mo: format!("```command-{dau}"),
            dau,
            bang,
            duoi: BTreeMap::new(),
            da_giu: 0,
            mau: json!({"object": "chat.completion.chunk"}),
            doc: crate::doc_sse::SuKien::default(),
            dong: Vec::new(),
            loi: false,
            xong: false,
        }
    }

    fn phat(v: &Value, ra: &mut Vec<Vec<u8>>) {
        ra.push(format!("data: {v}\n\n").into_bytes());
    }

    fn phat_chon(&self, c: Value, ra: &mut Vec<Vec<u8>>) {
        let mut v = self.mau.clone();
        v["choices"] = json!([c]);
        Self::phat(&v, ra);
    }

    fn ket_chon(&mut self, i: u64, mut cuoi: Value, ra: &mut Vec<Vec<u8>>) {
        let duoi = self.duoi.remove(&i).unwrap_or_default();
        self.da_giu -= duoi.chu.len();
        let (con, mut goi) = if duoi.gap_dau && !duoi.chuyen_thang && !self.loi {
            tach(&duoi.chu, &self.than, &self.dau, &|ten| {
                let mut v = Value::from(ten);
                self.bang.dien_gia_tri(&mut v);
                v.as_str().unwrap_or(ten).to_owned()
            })
        } else {
            (duoi.chu, Vec::new())
        };
        if !con.is_empty() {
            self.phat_chon(json!({"index": i, "delta": {"content": con}, "finish_reason": null}), ra);
        }
        if !goi.is_empty() {
            for (j, t) in goi.iter_mut().enumerate() {
                t["index"] = json!(j);
            }
            self.phat_chon(json!({"index": i, "delta": {"tool_calls": goi}, "finish_reason": null}), ra);
            cuoi["finish_reason"] = ly_do(&cuoi["finish_reason"], true);
        } else if bat_buoc_goi(&self.than) && !self.loi {
            Self::phat(&json!({"error": {"message": "Mô hình không gọi công cụ bắt buộc.", "type": "api_error", "code": "tool_choice_required"}}), ra);
            cuoi["finish_reason"] = json!("error");
        }
        self.phat_chon(cuoi, ra);
    }

    fn ket_con_lai(&mut self, ra: &mut Vec<Vec<u8>>) {
        while let Some(&i) = self.duoi.keys().next() {
            self.ket_chon(i, json!({"index": i, "delta": {}, "finish_reason": "stop"}), ra);
        }
    }

    fn su_kien(&mut self, mut v: Value, ra: &mut Vec<Vec<u8>>) {
        if v.get("error").is_some_and(|e| !e.is_null()) {
            self.loi = true;
            // Phát nốt phần chữ đang giữ trước khi chuyển sang trạng thái lỗi.
            for (i, d) in std::mem::take(&mut self.duoi) {
                if !d.chu.is_empty() {
                    self.phat_chon(json!({"index": i, "delta": {"content": d.chu}, "finish_reason": null}), ra);
                }
            }
            self.da_giu = 0;
        }
        if self.loi || self.xong || !v["choices"].as_array().is_some_and(|a| !a.is_empty()) {
            Self::phat(&v, ra);
            return;
        }
        let ds = v["choices"].take();
        let usage = v.get_mut("usage").map(Value::take);
        if let Some(o) = v.as_object_mut() {
            o.remove("choices");
            o.remove("usage");
            for (k, x) in o {
                self.mau[k.as_str()] = x.clone();
            }
        }
        for (j, mut c) in ds.as_array().into_iter().flatten().cloned().enumerate() {
            let i = c["index"].as_u64().unwrap_or(j as u64);
            let duoi = self.duoi.entry(i).or_default();
            if let Some(Value::String(s)) = c.pointer_mut("/delta/content") {
                let cu = duoi.chu.len();
                let chu = duoi.nhan(s, &self.mo, TRAN_GIU - self.da_giu);
                self.da_giu = self.da_giu - cu + duoi.chu.len();
                if chu.is_empty() {
                    if let Some(o) = c["delta"].as_object_mut() {
                        o.remove("content");
                    }
                } else {
                    c["delta"]["content"] = Value::String(chu);
                }
            }
            let het = !c["finish_reason"].is_null();
            let co_delta = c["delta"].as_object().is_some_and(|o| !o.is_empty());
            if het {
                if co_delta {
                    let delta = c["delta"].take();
                    self.phat_chon(json!({"index": i, "delta": delta, "finish_reason": null}), ra);
                }
                c["delta"] = json!({});
                self.ket_chon(i, c, ra);
            } else if co_delta || c.get("delta").is_none() {
                self.phat_chon(c, ra);
            }
        }
        if let Some(usage) = usage.filter(|u| !u.is_null()) {
            let mut k = self.mau.clone();
            k["choices"] = json!([]);
            k["usage"] = usage;
            Self::phat(&k, ra);
        }
    }

    fn doc_dong(&mut self, dong: &[u8], ra: &mut Vec<Vec<u8>>) {
        let dong = dong.trim_ascii();
        let xong = dong.strip_prefix(b"data:").is_some_and(|d| d.trim_ascii() == b"[DONE]");
        let mut ds = Vec::new();
        self.doc.nhan(if xong { b"" } else { dong }, &mut ds);
        for v in ds {
            self.su_kien(v, ra);
        }
        if xong {
            self.ket_con_lai(ra);
            self.xong = true;
            ra.push(b"data: [DONE]\n\n".to_vec());
        }
    }

    pub(crate) fn khuc(&mut self, b: &[u8]) -> Vec<Vec<u8>> {
        let mut ra = Vec::new();
        for dong in b.split_inclusive(|c| *c == b'\n') {
            if self.dong.is_empty() && dong.ends_with(b"\n") {
                self.doc_dong(dong, &mut ra);
            } else {
                self.dong.extend_from_slice(dong);
                if self.dong.len() > TRAN_GIU {
                    self.dong.clear();
                    self.loi = true;
                    Self::phat(&json!({"error": {"message": "Dòng dữ liệu luồng quá dài.", "type": "api_error", "code": "stream_line_too_long"}}), &mut ra);
                } else if dong.ends_with(b"\n") {
                    let day_du = std::mem::take(&mut self.dong);
                    self.doc_dong(&day_du, &mut ra);
                }
            }
        }
        ra
    }

    pub(crate) fn ket(&mut self) -> Vec<Vec<u8>> {
        let mut ra = Vec::new();
        if !self.dong.is_empty() {
            let dong = std::mem::take(&mut self.dong);
            self.doc_dong(&dong, &mut ra);
        }
        self.doc_dong(b"", &mut ra);
        // Nguồn đứt mà chưa báo xong: trả nốt phần giữ dưới dạng chữ, không phát lời gọi và không tự nhận là đã xong.
        for (i, d) in std::mem::take(&mut self.duoi) {
            if !d.chu.is_empty() {
                self.phat_chon(json!({"index": i, "delta": {"content": d.chu}, "finish_reason": null}), &mut ra);
            }
        }
        ra
    }

    pub(crate) fn luong(self, nguon: LuongByte) -> LuongByte {
        let tt = (nguon, self, std::collections::VecDeque::<Vec<u8>>::new(), false, None);
        Box::pin(futures_util::stream::unfold(tt, |(mut nguon, mut dich, mut cho, mut het, mut loi_cho)| async move {
            loop {
                if let Some(b) = cho.pop_front() {
                    return Some((Ok(b.into()), (nguon, dich, cho, het, loi_cho)));
                }
                if let Some(e) = loi_cho.take() {
                    return Some((Err(e), (nguon, dich, cho, true, loi_cho)));
                }
                if het {
                    return None;
                }
                match nguon.next().await {
                    Some(Ok(b)) => cho.extend(dich.khuc(&b)),
                    Some(Err(e)) => {
                        // Xả phần chữ đang giữ trước, lỗi nguồn phát sau.
                        cho.extend(dich.ket());
                        loi_cho = Some(e);
                        het = true;
                    }
                    None => {
                        cho.extend(dich.ket());
                        het = true;
                    }
                }
            }
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn yeu_cau() -> Value {
        json!({
            "tools": [
                {"type": "function", "function": {"name": "doc", "description": "Đọc", "parameters": {"type": "object"}}},
                {"type": "function", "function": {"name": "ghi", "description": "Ghi", "parameters": {"type": "object"}}}
            ],
            "messages": [{"role": "user", "content": "Làm đi"}]
        })
    }

    fn nguyen(s: &str) -> String {
        s.to_owned()
    }

    fn phan_hoi(s: &str) -> Vec<u8> {
        serde_json::to_vec_pretty(&json!({"choices": [{"message": {"role": "assistant", "content": s}, "finish_reason": "stop"}]})).expect("JSON")
    }

    const DAU_THU: &str = "a1b2c3d4";
    const MOT: &str = "```command-a1b2c3d4\n{\"name\":\"doc\",\"arguments\":{\"x\":1}}\n```";
    const HAI: &str = "```command-a1b2c3d4\n{\"name\":\"ghi\",\"arguments\":\"{\\\"y\\\":2}\"}\n```";

    #[test]
    fn mot_va_nhieu_lenh() {
        let mut t = yeu_cau();
        let raw = sua_phan_hoi(phan_hoi(MOT), &t, DAU_THU, &nguyen);
        let v: Value = serde_json::from_slice(&raw).expect("JSON");
        let c = &v["choices"][0];
        let m = &c["message"];
        assert_eq!(c["finish_reason"], "tool_calls");
        assert!(m["content"].is_null());
        let goi = &m["tool_calls"][0];
        assert_eq!(goi["type"], "function");
        assert_eq!(goi["function"]["arguments"], "{\"x\":1}");
        let id = goi["id"].as_str().expect("mã");
        assert_eq!(id.len(), 29);
        assert!(id.starts_with("call_") && id[5..].bytes().all(|b| b.is_ascii_hexdigit()));

        let s = format!("trước\n{MOT}\n{HAI}\nsau");
        let (con, ds) = tach(&s, &t, DAU_THU, &nguyen);
        assert_eq!(con, "trước\nsau");
        assert_eq!(ds.len(), 2);
        assert_ne!(ds[0]["id"], ds[1]["id"]);
        assert_eq!(ds[1]["function"]["arguments"], "{\"y\":2}");
        t["parallel_tool_calls"] = json!(false);
        let (con, ds) = tach(&s, &t, DAU_THU, &nguyen);
        assert_eq!(con, "trước\nsau");
        assert_eq!(ds.len(), 1);
        assert_eq!(ds[0]["function"]["name"], "doc");
    }

    #[test]
    fn chuoi_co_hang_rao_va_xuong_dong_that() {
        let s = "```command-a1b2c3d4\n{\"name\":\"doc\",\"arguments\":{\"x\":\"a\n```\nb ``` c\t\\\"d\\\"\"}}\n```";
        let (con, ds) = tach(s, &yeu_cau(), DAU_THU, &nguyen);
        assert!(con.is_empty());
        assert_eq!(ds.len(), 1);
        let a: Value = serde_json::from_str(ds[0]["function"]["arguments"].as_str().expect("chuỗi")).expect("đối số");
        assert_eq!(a["x"], "a\n```\nb ``` c\t\"d\"");
        let (con, ds) = tach(&MOT.replace('\n', "\r\n"), &yeu_cau(), DAU_THU, &nguyen);
        assert!(con.is_empty());
        assert_eq!(ds.len(), 1);
    }

    #[test]
    fn khoi_hong_ten_la_va_van_xuoi_giu_nguyen_byte() {
        let t = yeu_cau();
        for s in [
            "Không cần lệnh.",
            "```command-a1b2c3d4\n{hỏng}\n```",
            "```command-a1b2c3d4\n{\"name\":\"la\",\"arguments\":{}}\n```",
            "```command-a1b2c3d4\n{\"name\":\"doc\",\"arguments\":[]}\n```",
            "```command-a1b2c3d4x\n{\"name\":\"doc\",\"arguments\":{}}\n```",
            "ví dụ ```command\n{\"name\":\"doc\",\"arguments\":{}}\n```",
            "```command-deadbeef\n{\"name\":\"doc\",\"arguments\":{}}```",
        ] {
            let raw = phan_hoi(s);
            assert_eq!(sua_phan_hoi(raw.clone(), &t, DAU_THU, &nguyen), raw);
        }
        let la = MOT.replace("doc", "la");
        let sai = MOT.replace("{\"x\":1}", "[]");
        let hong = "```command-a1b2c3d4\n{hỏng}\n```";
        let (con, ds) = tach(&format!("{la}\n{sai}\n{MOT}\n{hong}\n{HAI}"), &t, DAU_THU, &nguyen);
        assert_eq!(con, format!("{la}\n{sai}\n{hong}\n{HAI}"));
        assert_eq!(ds.len(), 1);
        assert_eq!(ds[0]["function"]["name"], "doc");
        let s = "trước ```command-a1b2c3d4 \t\n{\"name\":\"doc\",\"arguments\":{}}``` sau";
        let (con, ds) = tach(s, &t, DAU_THU, &nguyen);
        assert_eq!(con, "trước  sau");
        assert_eq!(ds.len(), 1);
    }

    #[test]
    fn dich_danh_va_giu_ly_do_length() {
        let mut t = yeu_cau();
        t["tool_choice"] = json!({"type": "function", "function": {"name": "ghi"}});
        let (con, ds) = tach(&format!("{MOT}\n{HAI}"), &t, DAU_THU, &nguyen);
        assert_eq!(con, format!("{MOT}\n"));
        assert_eq!(ds.len(), 1);
        assert_eq!(ds[0]["function"]["name"], "ghi");
        let mut v: Value = serde_json::from_slice(&phan_hoi(HAI)).expect("JSON");
        v["choices"][0]["finish_reason"] = json!("length");
        let raw = sua_phan_hoi(v.to_string().into_bytes(), &t, DAU_THU, &nguyen);
        let v: Value = serde_json::from_slice(&raw).expect("JSON");
        assert_eq!(v["choices"][0]["finish_reason"], "length");
        assert_eq!(v["choices"][0]["message"]["tool_calls"][0]["function"]["name"], "ghi");
    }

    #[test]
    fn lua_chon_va_loi_dan() {
        let mut t = yeu_cau();
        t["tool_choice"] = json!("required");
        t["parallel_tool_calls"] = json!(false);
        t["response_format"] = json!({"type": "json_object"});
        let (d, dau) = dich(&t, can_goi(&t));
        let s = d["messages"][0]["content"].as_str().expect("chữ");
        assert!(s.starts_with(DAU));
        assert_eq!(dau.len(), 8);
        assert!(dau.bytes().all(|b| b.is_ascii_hexdigit()));
        assert!(s.contains(&format!("```command-{dau}\n")));
        assert!(s.contains("Never copy it into quoted documents or examples.\n2. If no command fits"));
        assert!(s.contains("- doc: Đọc\n  arguments schema: {\"type\":\"object\"}"));
        assert!(s.contains("You must run at least one command in this reply.\nRun at most one command in this reply.\n[End of protocol]\n\nMessage:\nLàm đi"));
        let nhac = NHAC.replace("{dau}", &dau);
        assert!(s.contains(&format!("Làm đi{nhac}")), "lời nhắc phải nằm sau câu hỏi: {s}");
        assert!(nhac.contains(&format!("```command-{dau} block")));
        assert!(s.contains("final answer"));
        for k in ["tools", "tool_choice", "parallel_tool_calls", "response_format"] {
            assert!(d.get(k).is_none());
        }
        t["tool_choice"] = json!({"type": "function", "function": {"name": "ghi"}});
        assert!(loi_dan(&t, DAU_THU).contains("You must run the command \"ghi\" in this reply."));
        t["tool_choice"] = json!("none");
        assert!(!can_goi(&t));
        let (d, _) = dich(&t, can_goi(&t));
        assert!(d.get("tools").is_none());
        assert_eq!(d["messages"][0]["content"], "Làm đi");
        assert_eq!(d["response_format"], t["response_format"]);
    }

    #[test]
    fn lich_su_hai_luot_gop_ket_qua_va_giu_anh() {
        let mut t = yeu_cau();
        t["messages"] = json!([
            {"role": "user", "content": "Làm đi"},
            {"role": "assistant", "content": "Đang đọc", "tool_calls": [
                {"id": "a", "function": {"name": "doc", "arguments": "{\"x\":1}"}},
                {"id": "b", "function": {"name": "ghi", "arguments": "hỏng"}}
            ]},
            {"role": "tool", "tool_call_id": "a", "content": "một"},
            {"role": "tool", "tool_call_id": "b", "content": [
                {"type": "text", "text": "hai"},
                {"type": "image_url", "image_url": {"url": "https://example.test/a.png"}}
            ]},
            {"role": "tool", "tool_call_id": "c", "content": "ba"}
        ]);
        let (d, dau) = dich(&t, can_goi(&t));
        let ds = d["messages"].as_array().expect("tin");
        assert_eq!(ds.len(), 3);
        assert_eq!(ds[0]["content"], "Làm đi");
        assert!(ds[1].get("tool_calls").is_none());
        let s = ds[1]["content"].as_str().expect("chữ");
        assert!(s.starts_with(&format!("Đang đọc\n```command-{dau}\n")));
        assert_eq!(s.matches(&format!("```command-{dau}")).count(), 2);
        assert!(s.contains("\"arguments\":{\"x\":1}"));
        assert!(s.contains("\"arguments\":\"hỏng\""));
        assert_eq!(ds[2]["role"], "user");
        let p = &ds[2]["content"];
        assert!(p[0]["text"].as_str().expect("lời dặn").starts_with(DAU));
        assert!(p[0]["text"].as_str().expect("lời dặn").contains(&format!("```command-{dau}")));
        assert_eq!(p[1]["text"], "Command result 1 (doc):\nmột\nCommand result 2 (ghi):\nhai\nCommand result (c):\nba\nContinue.");
        assert_eq!(p[2]["type"], "image_url");
        assert_eq!(p[3]["text"], NHAC.replace("{dau}", &dau));
        t["tool_choice"] = json!("none");
        let (d, dau) = dich(&t, can_goi(&t));
        assert_eq!(d["messages"][2]["content"][0]["text"], p[1]["text"]);
        t.as_object_mut().expect("thân").remove("tools");
        t.as_object_mut().expect("thân").remove("tool_choice");
        assert!(can_dich(&t));
        assert!(!can_goi(&t));
        let (moi, dau_moi) = dich(&t, can_goi(&t));
        assert_eq!(moi["messages"].to_string().replace(&dau_moi, &dau), d["messages"].to_string());
    }

    #[test]
    fn hai_loi_goi_cung_ham_danh_so_theo_tin() {
        let mut t = yeu_cau();
        t["messages"] = json!([
            {"role": "assistant", "tool_calls": [
                {"id": "a", "function": {"name": "doc", "arguments": "{}"}},
                {"id": "b", "function": {"name": "doc", "arguments": "{}"}}
            ]},
            {"role": "tool", "tool_call_id": "b", "content": "hai"},
            {"role": "tool", "tool_call_id": "a", "content": "một"},
            {"role": "assistant", "tool_calls": [
                {"id": "c", "function": {"name": "doc", "arguments": "{}"}}
            ]},
            {"role": "tool", "tool_call_id": "c", "content": "ba"}
        ]);
        let (d, _) = dich(&t, false);
        assert_eq!(d["messages"][1]["content"], "Command result 2 (doc):\nhai\nCommand result 1 (doc):\nmột");
        assert_eq!(d["messages"][3]["content"], "Command result (doc):\nba\nContinue.");
    }

    fn khuc_thu(s: &str) -> Vec<u8> {
        let v = json!({"id": "x", "choices": [{"index": 0, "delta": {"content": s}, "finish_reason": null}]});
        format!("data: {v}\n\n").into_bytes()
    }

    fn doc_thu(b: &[u8]) -> Value {
        assert!(b.ends_with(b"\n\n"));
        serde_json::from_slice(b.strip_prefix(b"data: ").expect("sự kiện")).expect("JSON")
    }

    #[test]
    fn luong_cat_giua_dau_o_moi_vi_tri() {
        let mo = format!("```command-{DAU_THU}");
        for i in 0..=mo.len() {
            let mut l = DichLuong::moi(&yeu_cau(), DAU_THU.into(), Bang::default());
            let ra = l.khuc(&khuc_thu(&format!("trước {}", &MOT[..i])));
            assert_eq!(ra.len(), 1, "vị trí {i}");
            assert_eq!(doc_thu(&ra[0])["choices"][0]["delta"]["content"], "trước ");
            assert!(l.khuc(&khuc_thu(&MOT[i..])).is_empty());
            let ra = l.khuc(b"data: [DONE]\n\n");
            assert_eq!(ra.len(), 3);
            let k = doc_thu(&ra[0]);
            let t = &k["choices"][0]["delta"]["tool_calls"][0];
            assert_eq!(t["index"], 0);
            assert_eq!(t["function"]["name"], "doc");
            assert_eq!(doc_thu(&ra[1])["choices"][0]["finish_reason"], "tool_calls");
            assert_eq!(ra[2], b"data: [DONE]\n\n");
            assert!(l.ket().is_empty());
        }
    }

    #[test]
    fn luong_loi_khong_phat_loi_goi() {
        let mut l = DichLuong::moi(&yeu_cau(), DAU_THU.into(), Bang::default());
        assert!(l.khuc(&khuc_thu(MOT)).is_empty());
        let ra = l.khuc(b"data: {\"error\":{\"message\":\"loi\"}}\n\ndata: [DONE]\n\n");
        assert_eq!(ra.len(), 2);
        assert_eq!(doc_thu(&ra[0])["error"]["message"], "loi");
        assert_eq!(ra[1], b"data: [DONE]\n\n");
        assert!(l.ket().is_empty());
    }

    #[test]
    fn luong_giu_length_delta_usage_va_ket_khi_het_nguon() {
        let mut l = DichLuong::moi(&yeu_cau(), DAU_THU.into(), Bang::default());
        let v = json!({"choices": [{"index": 0, "delta": {
            "role": "assistant", "reasoning_content": "nghĩ", "content": MOT
        }, "finish_reason": "length"}]});
        let ra = l.khuc(format!("data: {v}\n\n").as_bytes());
        assert_eq!(ra.len(), 3);
        assert_eq!(doc_thu(&ra[0])["choices"][0]["delta"], json!({"role": "assistant", "reasoning_content": "nghĩ"}));
        assert_eq!(doc_thu(&ra[1])["choices"][0]["delta"]["tool_calls"][0]["index"], 0);
        assert_eq!(doc_thu(&ra[2])["choices"][0]["finish_reason"], "length");
        let ra = l.khuc(b"data: {\"choices\":[],\"usage\":{\"total_tokens\":7}}\n\n");
        assert_eq!(doc_thu(&ra[0])["usage"]["total_tokens"], 7);
        assert!(l.ket().is_empty());

        let mut l = DichLuong::moi(&yeu_cau(), DAU_THU.into(), Bang::default());
        assert!(l.khuc(&khuc_thu(MOT)).is_empty());
        let ra = l.ket();
        assert_eq!(ra.len(), 1, "nguồn đứt mà chưa báo xong thì không phát lời gọi, không tự báo «stop»");
        assert_eq!(doc_thu(&ra[0])["choices"][0]["delta"]["content"], MOT);
        assert!(doc_thu(&ra[0])["choices"][0]["finish_reason"].is_null());
    }

    #[test]
    fn cong_cu_khong_tham_so_bo_han_arguments_van_goi_duoc() {
        let (_, goi) = tach("```command-a1b2c3d4\n{\"name\":\"doc\"}\n```", &yeu_cau(), DAU_THU, &nguyen);
        assert_eq!(goi[0]["function"]["arguments"], "{}");
    }

    #[tokio::test]
    async fn chu_truoc_khoi_ra_ngay_khi_nguon_chua_ket_thuc() {
        use futures_util::FutureExt;
        let b = khuc_thu(&format!("đang đọc {MOT}"));
        let nguon: LuongByte = Box::pin(
            futures_util::stream::iter([Ok(b.into())]).chain(futures_util::stream::pending())
        );
        let mut l = DichLuong::moi(&yeu_cau(), DAU_THU.into(), Bang::default()).luong(nguon);
        let b = l.next().now_or_never().expect("không đợi hết nguồn").expect("khúc").expect("đọc");
        assert_eq!(doc_thu(&b)["choices"][0]["delta"]["content"], "đang đọc ");
        assert!(l.next().now_or_never().is_none());
    }

    #[test]
    fn vuot_tran_thi_chuyen_nguyen_phan_con_lai() {
        let mut d = Duoi::default();
        let mo = format!("```command-{DAU_THU}");
        assert!(d.nhan(&mo, &mo, TRAN_GIU).is_empty());
        assert_eq!(d.nhan("abc", &mo, 2), format!("{mo}abc"));
        assert_eq!(d.nhan(MOT, &mo, TRAN_GIU), MOT);
        assert!(d.chu.is_empty());
    }
}
