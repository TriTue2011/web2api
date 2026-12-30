//! Gọi công cụ («tools») theo chuẩn OpenAI cho nguồn không có đường gọi công cụ gốc.

use std::collections::{BTreeMap, BTreeSet};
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
            let mut chu = Vec::new();
            let mut khac = Vec::new();
            loop {
                let (s, phan) = tach_noi_dung(m["content"].take());
                let id = m["tool_call_id"].as_str().unwrap_or_default();
                let (ham, so) = ten.get(id).map_or((id, None), |(ham, so)| (ham.as_str(), *so));
                let so = so.map_or_else(String::new, |i| format!(" {i}"));
                chu.push(format!("Command result{so} ({ham}):\n{s}"));
                khac.extend(phan);
                let Some(tiep) = cu.next_if(|t| t["role"] == "tool") else { break };
                m = tiep;
            }
            if cu.peek().is_none() {
                chu.push("Continue.".to_owned());
            }
            ds.push(json!({"role": "user", "content": noi_dung(chu.join("\n"), khac)}));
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

/// JSON Schema coi 1 và 1.0 bằng nhau ở mọi cấp lồng nhau.
fn bang_json(x: &Value, v: &Value) -> bool {
    match (x, v) {
        // Hai số nguyên thì so nguyên vẹn: qua f64, 2^53 và 2^53 + 1 thành một.
        (Value::Number(a), Value::Number(b)) if !a.is_f64() && !b.is_f64() => a == b,
        (Value::Number(a), Value::Number(b)) => a.as_f64() == b.as_f64(),
        (Value::Array(a), Value::Array(b)) => {
            a.len() == b.len() && a.iter().zip(b).all(|(x, y)| bang_json(x, y))
        }
        (Value::Object(a), Value::Object(b)) => {
            a.len() == b.len()
                && a.iter().all(|(k, x)| b.get(k).is_some_and(|y| bang_json(x, y)))
        }
        _ => x == v,
    }
}

/// Chỉ tách lookahead đứng liền sau `^` đầu mẫu.
/// `None` khi không đánh giá được toàn bộ mẫu.
fn danh_gia_mau(mau: &str, s: &str) -> Option<bool> {
    if let Ok(re) = regex::Regex::new(mau) {
        return Some(re.is_match(s));
    }
    let mut con = mau.strip_prefix('^')?;
    let mut khop = true;
    loop {
        let (phu, sau) = if let Some(t) = con.strip_prefix("(?=") {
            (false, t)
        } else if let Some(t) = con.strip_prefix("(?!") {
            (true, t)
        } else {
            break;
        };
        // Bỏ qua ký tự thoát và ngoặc trong lớp ký tự.
        let (mut sau_ngoac, mut het) = (0usize, None);
        let (mut thoat, mut trong_lop) = (false, false);
        for (j, c) in sau.char_indices() {
            if thoat {
                thoat = false;
            } else if c == '\\' {
                thoat = true;
            } else if trong_lop {
                trong_lop = c != ']';
            } else {
                match c {
                    '[' => trong_lop = true,
                    '(' => sau_ngoac += 1,
                    ')' if sau_ngoac == 0 => { het = Some(j); break; }
                    ')' => sau_ngoac -= 1,
                    _ => {}
                }
            }
        }
        let het = het?;
        let trong = &sau[..het];
        let re = regex::Regex::new(&format!("^(?:{trong})")).ok()?;
        khop &= re.is_match(s) != phu;
        con = &sau[het + 1..];
    }
    if con.contains('|') {
        return None;
    }
    let re = regex::Regex::new(&format!("^{con}")).ok()?;
    Some(khop && re.is_match(s))
}

/// Các ràng buộc cùng cấp phải đồng thời đúng, kể cả khi có enum.
fn khop_schema(v: &Value, schema: &Value) -> bool {
    khop_schema_con(v, schema, schema, 0, &std::cell::Cell::new(0)) != Some(false)
}

/// `None` là chưa xác định, không được đảo thành sai trong `not`. `luot_ref` đếm mọi lần mở `$ref` của cả lượt kiểm.
fn khop_schema_con(v: &Value, schema: &Value, goc: &Value, sau_ref: usize, luot_ref: &std::cell::Cell<u32>) -> Option<bool> {
    if let Some(b) = schema.as_bool() {
        return Some(b);
    }
    // Vẫn kiểm các ràng buộc khác khi một ràng buộc chưa xác định.
    let mut chua_ro = false;
    let mut ghi_nhan = |kq: Option<bool>| {
        chua_ro |= kq.is_none();
        kq != Some(false)
    };
    if let Some(r) = schema.get("$ref") {
        let s = r.as_str().and_then(|r| r.strip_prefix('#')).and_then(|p| goc.pointer(p));
        if s.is_some() && sau_ref >= 64 {
            return Some(false);
        }
        // Mỗi tầng gọi hai lần tầng dưới là số lần kiểm nhân đôi theo tầng: quá trần thì tham chiếu là chưa xác định, ràng buộc cùng cấp vẫn kiểm.
        luot_ref.set(luot_ref.get() + 1);
        if !ghi_nhan(s.filter(|_| luot_ref.get() <= 100_000).and_then(|s| khop_schema_con(v, s, goc, sau_ref + 1, luot_ref))) {
            return Some(false);
        }
    }
    let khop_schema = |x: &Value, s: &Value| khop_schema_con(x, s, goc, sau_ref, luot_ref);
    let bang = |x: &Value| bang_json(x, v);
    if schema["enum"].as_array().is_some_and(|ds| !ds.iter().any(bang))
        || schema.get("const").is_some_and(|x| !bang(x))
    {
        return Some(false);
    }
    let dung_kieu = |k: &str| match k {
        "object" => v.is_object(),
        "array" => v.is_array(),
        "string" => v.is_string(),
        "number" => v.is_number(),
        "integer" => v.as_f64().is_some_and(|n| n.is_finite() && n.fract() == 0.0),
        "boolean" => v.is_boolean(),
        "null" => v.is_null(),
        _ => false,
    };
    match &schema["type"] {
        Value::String(k) if !dung_kieu(k) => return Some(false),
        Value::Array(ds) if !ds.iter().filter_map(Value::as_str).any(dung_kieu) => return Some(false),
        _ => {}
    }
    if let Some(ds) = schema["anyOf"].as_array() {
        let mut kq = Some(false);
        for s in ds {
            match khop_schema(v, s) {
                Some(true) => { kq = Some(true); break; }
                None => kq = None,
                Some(false) => {}
            }
        }
        if !ghi_nhan(kq) {
            return Some(false);
        }
    }
    if schema["allOf"].as_array().is_some_and(|ds| !ds.iter().all(|s| ghi_nhan(khop_schema(v, s)))) {
        return Some(false);
    }
    if let Some(ds) = schema["oneOf"].as_array() {
        let (mut khop, mut con_thieu) = (0, false);
        for s in ds {
            match khop_schema(v, s) {
                Some(true) => khop += 1,
                None => con_thieu = true,
                Some(false) => {}
            }
        }
        if khop > 1 || !ghi_nhan((!con_thieu).then_some(khop == 1)) {
            return Some(false);
        }
    }
    if let Some(s) = schema.get("not")
        && !ghi_nhan(khop_schema(v, s).map(|b| !b))
    {
        return Some(false);
    }
    let dung = match v {
        Value::Object(o) => {
            if schema["required"].as_array().into_iter().flatten().filter_map(Value::as_str).any(|k| !o.contains_key(k)) {
                return Some(false);
            }
            let props = schema["properties"].as_object();
            let mau_props = schema["patternProperties"].as_object();
            o.iter().all(|(k, x)| {
                // Mọi schema khớp tên trường đều phải đúng: properties
                // và từng patternProperties mà tên trường khớp mẫu.
                let mut co = false;
                if let Some(s) = props.and_then(|p| p.get(k)) {
                    co = true;
                    if !ghi_nhan(khop_schema(x, s)) {
                        return false;
                    }
                }
                if let Some(ds) = mau_props {
                    for (mau, s) in ds {
                        match danh_gia_mau(mau, k) {
                            Some(true) => {
                                co = true;
                                if !ghi_nhan(khop_schema(x, s)) {
                                    return false;
                                }
                            }
                            // Chưa rõ tên trường có thuộc additionalProperties không.
                            None => {
                                co = true;
                                ghi_nhan(None);
                            }
                            Some(false) => {}
                        }
                    }
                }
                co || ghi_nhan(khop_schema(x, &schema["additionalProperties"]))
            })
        }
        Value::Array(a) => {
            let n = a.len() as u64;
            schema["minItems"].as_u64().is_none_or(|min| n >= min)
                && schema["maxItems"].as_u64().is_none_or(|max| n <= max)
                && a.iter().all(|x| ghi_nhan(khop_schema(x, &schema["items"])))
        }
        Value::String(s) => {
            let n = s.chars().count() as u64;
            schema["pattern"].as_str().is_none_or(|p| ghi_nhan(danh_gia_mau(p, s)))
                && schema["minLength"].as_u64().is_none_or(|min| n >= min)
                && schema["maxLength"].as_u64().is_none_or(|max| n <= max)
        }
        Value::Number(n) => n.as_f64().is_some_and(|x| {
            schema["minimum"].as_f64().is_none_or(|min| x >= min)
                && schema["maximum"].as_f64().is_none_or(|max| x <= max)
                && schema["exclusiveMinimum"].as_f64().is_none_or(|min| x > min)
                && schema["exclusiveMaximum"].as_f64().is_none_or(|max| x < max)
                && schema["multipleOf"].as_f64().is_none_or(|m| {
                    m != 0.0 && ((x / m).fract().abs() < 1e-9
                        || (x / m).fract().abs() > 1.0 - 1e-9)
                })
        }),
        _ => true,
    };
    if dung && chua_ro { None } else { Some(dung) }
}

fn loi_goi(v: &Value, than: &Value, dien: &dyn Fn(&str) -> String) -> Result<Option<Value>, Value> {
    let Some(ten) = v["name"].as_str() else { return Ok(None) };
    let ten = dien(ten);
    if than["tool_choice"]["function"]["name"].as_str().is_some_and(|chon| chon != ten) {
        return Ok(None);
    }
    let Some(ham) = cac_ham(than).find(|f| f["name"] == ten.as_str()) else { return Ok(None) };
    // Công cụ không có tham số thì model hay bỏ hẳn «arguments».
    let args = v.get("arguments").filter(|a| !a.is_null()).map_or_else(|| json!({}), tham_so);
    // Chỉ điền trên bản kiểm schema, giữ nhãn trong phản hồi để cổng riêng tư điền sau.
    if ham["strict"] == true && (!args.is_object()
        || !serde_json::from_str::<Value>(&dien(&args.to_string()))
            .is_ok_and(|da_dien| khop_schema(&da_dien, &ham["parameters"])))
    {
        return Err(json!({"error": {
            "message": "Đối số công cụ không khớp schema bắt buộc.",
            "type": "api_error",
            "code": "tool_arguments_invalid"
        }}));
    }
    if !args.is_object() {
        return Ok(None);
    }
    Ok(Some(json!({
        "id": ma_goi(),
        "type": "function",
        "function": {"name": ten, "arguments": args.to_string()}
    })))
}

fn tach(chu: &str, than: &Value, dau: &str, dien: &dyn Fn(&str) -> String) -> Result<(String, Vec<Value>), Value> {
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
        // Giữ nguyên khối tên lạ, bỏ cả lỗi strict của lời gọi vượt giới hạn.
        let du_goi = !goi.is_empty() && than["parallel_tool_calls"] == false;
        match loi_goi(&v, than, dien) {
            Ok(None) => {
                tracing::warn!("tên công cụ hoặc đối số không hợp lệ, giữ nguyên nội dung");
                con.push_str(&du[..het]);
            }
            _ if du_goi => {}
            Ok(Some(t)) => goi.push(t),
            Err(loi) => return Err(loi),
        }
        du = &du[het..];
    }
    con.push_str(du);
    // tach chỉ nhận diện lời gọi và chuyển tiếp lỗi strict; cưỡng chế
    // tool_choice bắt buộc nằm ở sua_phan_hoi và ket_chon khi chốt lựa chọn.
    Ok((con, goi))
}

fn ly_do(nguon: &Value, co_goi: bool) -> Value {
    if co_goi && (nguon.is_null() || nguon == "stop") {
        json!("tool_calls")
    } else {
        nguon.clone()
    }
}

fn bat_buoc_goi(than: &Value) -> bool {
    than["tool_choice"] == "required" || than["tool_choice"]["function"]["name"].is_string()
}

fn loi_bat_buoc() -> Value {
    json!({"error": {
        "message": "Mô hình không gọi công cụ bắt buộc.",
        "type": "api_error",
        "code": "tool_choice_required"
    }})
}

/// Điều kiện lịch sử của lượt chốt JSON, dùng chung hai đường phản hồi:
/// khách xin khuôn JSON, và sau câu hỏi cuối đã có kết quả khớp theo
/// `tool_call_id` với lời gọi assistant; chỉ định hàm nào thì kết quả
/// phải của đúng hàm đó. Kết quả hàm khác không miễn cưỡng chế.
fn du_dieu_kien_chot_json(than: &Value) -> bool {
    if !matches!(than["response_format"]["type"].as_str(),
        Some("json_object" | "json_schema"))
    {
        return false;
    }
    let Some(ds) = than["messages"].as_array() else { return false };
    let sau_hoi = ds.iter().rposition(|m| m["role"] == "user").map_or(0, |u| u + 1);
    let mut ten_theo_id = BTreeMap::<&str, &str>::new();
    for m in &ds[sau_hoi..] {
        if m["role"] == "assistant" {
            for t in m["tool_calls"].as_array().into_iter().flatten() {
                if let (Some(id), Some(ten)) =
                    (t["id"].as_str(), t["function"]["name"].as_str())
                {
                    ten_theo_id.insert(id, ten);
                }
            }
        }
    }
    let chon = than["tool_choice"]["function"]["name"].as_str();
    ds[sau_hoi..].iter().any(|m| {
        m["role"] == "tool"
            && m["tool_call_id"].as_str()
                .and_then(|id| ten_theo_id.get(id))
                .is_some_and(|ten| chon.is_none_or(|c| c == *ten))
    })
}

/// Lượt chốt JSON cuối chỉ được miễn cưỡng chế khi đủ điều kiện lịch
/// sử của `du_dieu_kien_chot_json` và toàn văn thật là JSON đúng khuôn:
/// `json_object` phải là object, `json_schema` đối chiếu bằng
/// `khop_schema`. Kết quả của hàm khác không miễn.
fn la_cau_tra_loi_json_cuoi(chu: &str, than: &Value, dien: &dyn Fn(&str) -> String) -> bool {
    if !du_dieu_kien_chot_json(than) {
        return false;
    }
    // Gỡ khối trước khi điền nhãn để giá trị thật được thoát đúng
    // trong chuỗi JSON rồi mới đối chiếu với khuôn.
    let sach = crate::hop_dong_json::lay_json(chu);
    let da_dien = dien(sach.as_deref().unwrap_or_else(|| chu.trim()));
    let Ok(v) = serde_json::from_str::<Value>(&da_dien) else {
        return false;
    };
    match than["response_format"]["type"].as_str() {
        Some("json_object") => v.is_object(),
        Some("json_schema") => {
            let schema = &than["response_format"]["json_schema"]["schema"];
            schema.is_null() || khop_schema(&v, schema)
        }
        _ => false,
    }
}

#[test]
fn cau_chot_json_boc_khoi_json_van_duoc_mien() {
    let than = json!({
        "tools": [{"type": "function", "function": {"name": "doc"}}],
        "tool_choice": "required",
        "response_format": {"type": "json_object"},
        "messages": [
            {"role": "user", "content": "mèo"},
            {"role": "assistant", "tool_calls": [
                {"id": "goi1", "type": "function", "function": {"name": "doc", "arguments": "{}"}}
            ]},
            {"role": "tool", "tool_call_id": "goi1", "content": "một"}
        ]
    });
    let nguyen = |s: &str| s.to_owned();
    assert!(la_cau_tra_loi_json_cuoi("```json\n{\"ten\": \"Mướp\"}\n```", &than, &nguyen));
    assert!(la_cau_tra_loi_json_cuoi("{\"ten\": \"Mướp\"}", &than, &nguyen));
    assert!(!la_cau_tra_loi_json_cuoi("Trời đẹp.", &than, &nguyen));

    let mut than_enum = than.clone();
    than_enum["response_format"] = json!({
        "type": "json_schema",
        "json_schema": {"schema": {
            "type": "object",
            "properties": {"ten": {"type": "string", "enum": ["Mướp"]}},
            "required": ["ten"]
        }}
    });
    let dien_nhan = |s: &str| {
        assert_eq!(s, r#"{"ten":"nhan_gia"}"#);
        s.replace("nhan_gia", "Mướp")
    };
    let chu = "```json\n{\"ten\":\"nhan_gia\"}\n```";
    assert!(la_cau_tra_loi_json_cuoi(chu, &than_enum, &dien_nhan));
    assert!(!la_cau_tra_loi_json_cuoi(chu, &than_enum, &nguyen));
}

#[test]
fn loi_goi_strict_dien_nhan_truoc_khi_so_enum() {
    let than = json!({"tools": [{"type": "function", "function": {
        "name": "bat_den", "strict": true,
        "parameters": {"type": "object", "properties": {
            "phong": {"type": "string", "enum": ["Phòng \"mẫu\""]}
        }, "required": ["phong"]}
    }}]});
    let chu = "```command-abc\n{\"name\":\"bat_den\",\"arguments\":{\"phong\":\"nhan_gia\"}}\n```";
    let raw = json!({"choices": [{"message": {"content": chu}, "finish_reason": "stop"}]}).to_string().into_bytes();
    let dien = |s: &str| s.replace("nhan_gia", r#"Phòng \"mẫu\""#);
    let ra = sua_phan_hoi(raw.clone(), &than, "abc", &dien);
    let v: Value = serde_json::from_slice(&ra).expect("phản hồi");
    let c = &v["choices"][0];
    assert_eq!(c["finish_reason"], "tool_calls");
    assert_eq!(c["message"]["tool_calls"][0]["function"]["arguments"], r#"{"phong":"nhan_gia"}"#);
    let ra = sua_phan_hoi(raw, &than, "abc", &|s| s.to_owned());
    let v: Value = serde_json::from_slice(&ra).expect("phản hồi");
    assert_eq!(v["error"]["code"], "tool_arguments_invalid");
}

#[test]
fn loi_goi_strict_neo_lookahead_o_dau_chuoi() {
    let nguyen = |s: &str| s.to_owned();
    for (mau, chu, dung) in [
        (r"^(?!\.)[a-z.]+$", "a.txt", true),
        (r"^(?!\.)[a-z.]+$", ".a", false),
        (r"^(?!-)[a-z-]+$", "a-b", true),
        (r"^(?!-)[a-z-]+$", "-a", false),
        (r"^(?!\s*$).+", "abc", true),
        (r"^(?!\s*$).+", "   ", false),
        (r"^(?=.{3}$)(?!-)[a-z-]+$", "a-b", true),
        (r"^(?![)])(?=\().+$", "(a", true),
        (r"^(?!a)b|a$", "a", true),
        (r"^(?!a)[", "a", true),
        (r"^(?<=a)b$", "b", true),
        (r"^a(?=b).+$", "ax", true),
    ] {
        let than = json!({"tools": [{"type": "function", "function": {
            "name": "doc", "strict": true,
            "parameters": {"type": "object", "properties": {
                "x": {"type": "string", "pattern": mau}
            }}
        }}]});
        let v = json!({"name": "doc", "arguments": {"x": chu}});
        let kq = loi_goi(&v, &than, &nguyen);
        if dung {
            assert!(matches!(kq, Ok(Some(_))), "{mau}: {chu}");
        } else {
            assert_eq!(kq.unwrap_err()["error"]["code"], "tool_arguments_invalid");
        }
    }
}

#[test]
fn khop_schema_khong_loai_nhanh_tham_chieu() {
    assert!(khop_schema(
        &json!({"x": 1}),
        &json!({"oneOf": [{"$ref": "#/$defs/a"}, {"type": "object"}]})
    ));
    assert!(khop_schema(&json!(1), &json!({"not": {"$ref": "#/$defs/a"}})));
    assert!(!khop_schema(&json!(1), &json!({"oneOf": [{"type": "number"}, {"type": "integer"}]})));
    assert!(!khop_schema(&json!(1), &json!({"not": {"type": "integer"}})));
}

#[test]
fn khop_schema_so_nguyen_lon_va_tham_chieu_nhan_doi() {
    let lon = json!({"const": 9_007_199_254_740_992_u64});
    assert!(khop_schema(&json!(9_007_199_254_740_992_u64), &lon));
    assert!(!khop_schema(&json!(9_007_199_254_740_993_u64), &lon));
    assert!(khop_schema(&json!(1.0), &json!({"const": 1})));
    let mut defs = serde_json::Map::new();
    for i in 0..40 {
        let duoi = json!({"$ref": format!("#/$defs/t{}", i + 1)});
        defs.insert(format!("t{i}"), json!({"allOf": [duoi, duoi]}));
    }
    defs.insert("t40".into(), json!({"type": ["integer", "object"]}));
    let luc = std::time::Instant::now();
    assert!(khop_schema(&json!(1), &json!({"$ref": "#/$defs/t0", "$defs": defs.clone()})));
    let them = json!({"allOf": [{"$ref": "#/$defs/t0"}, {"$ref": "#/$defs/t0", "required": ["phong"]}], "$defs": defs});
    assert!(!khop_schema(&json!({}), &them), "hết trần tham chiếu vẫn phải kiểm required");
    assert!(luc.elapsed() < std::time::Duration::from_secs(5));
}

#[test]
fn loi_goi_strict_kiem_doi_so_mac_dinh_qua_tham_chieu() {
    let than = json!({"tools": [{"type": "function", "function": {
        "name": "bat_den", "strict": true,
        "parameters": {
            "$ref": "#/$defs/doi_so",
            "$defs": {
                "doi_so": {"type": "object", "required": ["phong"], "properties": {
                    "phong": {"$ref": "#/$defs/phong"}
                }},
                "phong": {"type": "string"}
            }
        }
    }}]});
    for (lenh, dung) in [
        (json!({"name": "bat_den"}), false),
        (json!({"name": "bat_den", "arguments": {"phong": 1}}), false),
        (json!({"name": "bat_den", "arguments": {"phong": "mẫu"}}), true),
    ] {
        let chu = format!("```command-abc\n{lenh}\n```");
        let raw = json!({"choices": [{"message": {"content": chu}, "finish_reason": "stop"}]}).to_string().into_bytes();
        let ra = sua_phan_hoi(raw, &than, "abc", &|s| s.to_owned());
        let v: Value = serde_json::from_slice(&ra).expect("phản hồi");
        if dung {
            assert_eq!(v["choices"][0]["finish_reason"], "tool_calls");
        } else {
            assert_eq!(v["error"]["code"], "tool_arguments_invalid");
        }
    }
}

/// Phải gọi khi phản hồi CÒN nhãn riêng tư: điền giá trị có dấu nháy hay xuống dòng
/// vào trước thì khối JSON vỡ. `dien` trả tên công cụ đã bị che về tên thật để so với `tools`.
pub(crate) fn sua_phan_hoi(raw: Vec<u8>, than: &Value, dau: &str, dien: &dyn Fn(&str) -> String) -> Vec<u8> {
    let Ok(mut v) = serde_json::from_slice::<Value>(&raw) else { return raw };
    if !v["error"].is_null() {
        return raw;
    }
    let mut doi = false;
    for c in v.get_mut("choices").and_then(Value::as_array_mut).into_iter().flatten() {
        if c["message"]["tool_calls"].as_array().is_some_and(|a| !a.is_empty()) {
            continue;
        }
        let chu = c["message"]["content"].as_str().unwrap_or_default();
        let (con, goi) = match tach(chu, than, dau, dien) {
            Ok(kq) => kq,
            Err(loi) => return loi.to_string().into_bytes(),
        };
        if goi.is_empty() {
            // Kết thúc bình thường mà không gọi công cụ bắt buộc là lỗi,
            // trừ lượt chốt JSON cuối và các lý do dừng khác như length.
            let ly = &c["finish_reason"];
            if bat_buoc_goi(than) && (ly.is_null() || ly == "stop")
                && !la_cau_tra_loi_json_cuoi(chu, than, dien)
            {
                return loi_bat_buoc().to_string().into_bytes();
            }
            continue;
        }
        let m = &mut c["message"];
        m["content"] = if con.trim().is_empty() { Value::Null } else { Value::String(con) };
        m["tool_calls"] = Value::Array(goi);
        c["finish_reason"] = ly_do(&c["finish_reason"], true);
        doi = true;
    }
    if doi { serde_json::to_vec(&v).unwrap_or(raw) } else { raw }
}

const TRAN_GIU: usize = 8 * 1024 * 1024;

#[derive(Default)]
struct Duoi {
    chu: String,
    gap_dau: bool,
    chuyen_thang: bool,
    // Nguyên văn đã phát của lượt chốt JSON, giữ có giới hạn để kiểm
    // khi chốt mà không phát chữ hai lần.
    toan_van: String,
    vuot_toan_van: bool,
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
    da_chot: BTreeSet<u64>,
    da_giu: usize,
    mau: Value,
    doc: crate::doc_sse::SuKien,
    dong: Vec<u8>,
    chot_json: bool,
    loi: bool,
    xong: bool,
    dung: bool,
}

impl DichLuong {
    pub(crate) fn moi(than: &Value, dau: String, bang: Bang) -> Self {
        Self {
            da_chot: BTreeSet::new(),
            than: json!({
                "tools": than["tools"],
                "tool_choice": than["tool_choice"],
                "parallel_tool_calls": than["parallel_tool_calls"],
                "response_format": than["response_format"],
                // Chỉ giữ vai trò, mã và tên lời gọi để xét lượt chốt
                // JSON, không giữ nội dung.
                "messages": than["messages"].as_array().map(|ds| {
                    ds.iter().map(|m| json!({
                        "role": m["role"],
                        "tool_call_id": m["tool_call_id"],
                        "tool_calls": m["tool_calls"].as_array().map(|goi| {
                            goi.iter().map(|t| json!({
                                "id": t["id"],
                                "function": {"name": t["function"]["name"]},
                            })).collect::<Vec<_>>()
                        }),
                    })).collect::<Vec<_>>()
                })
            }),
            mo: format!("```command-{dau}"),
            dau,
            bang,
            duoi: BTreeMap::new(),
            da_giu: 0,
            mau: json!({"object": "chat.completion.chunk"}),
            doc: crate::doc_sse::SuKien::default(),
            dong: Vec::new(),
            chot_json: bat_buoc_goi(than) && du_dieu_kien_chot_json(than),
            loi: false,
            xong: false,
            dung: false,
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
        let (con, mut goi) = match tach(&duoi.chu, &self.than, &self.dau, &|ten| {
            let mut v = Value::from(ten);
            self.bang.dien_gia_tri(&mut v);
            v.as_str().unwrap_or(ten).to_owned()
        }) {
            Ok(kq) => kq,
            Err(loi) => {
                Self::phat(&loi, ra);
                self.dung = true;
                return;
            }
        };
        // Chữ của lượt chốt JSON đã phát ngay từng khúc; kiểm trên
        // nguyên văn đã giữ, không chỉ phần đuôi còn lại. Nguyên văn
        // vượt trần giữ thì không lấy phần đuôi để kết luận JSON hỏng.
        let chu_kiem = if duoi.toan_van.is_empty() { &con } else { &duoi.toan_van };
        if goi.is_empty() && bat_buoc_goi(&self.than)
            && (cuoi["finish_reason"].is_null() || cuoi["finish_reason"] == "stop")
            && !duoi.vuot_toan_van
            && !la_cau_tra_loi_json_cuoi(chu_kiem, &self.than, &|chu| {
                let mut v = Value::from(chu);
                self.bang.dien_gia_tri(&mut v);
                v.as_str().unwrap_or(chu).to_owned()
            })
        {
            Self::phat(&loi_bat_buoc(), ra);
            self.dung = true;
            return;
        }
        if !con.is_empty() {
            self.phat_chon(json!({"index": i, "delta": {"content": con}, "finish_reason": null}), ra);
        }
        if !goi.is_empty() {
            for (j, t) in goi.iter_mut().enumerate() {
                t["index"] = json!(j);
            }
            self.phat_chon(json!({"index": i, "delta": {"tool_calls": goi}, "finish_reason": null}), ra);
            cuoi["finish_reason"] = ly_do(&cuoi["finish_reason"], true);
        }
        self.da_chot.insert(i);
        self.phat_chon(cuoi, ra);
    }

    fn ket_con_lai(&mut self, ra: &mut Vec<Vec<u8>>) {
        while !self.dung && !self.loi && let Some(&i) = self.duoi.keys().next() {
            self.ket_chon(i, json!({"index": i, "delta": {}, "finish_reason": "stop"}), ra);
        }
    }

    fn su_kien(&mut self, mut v: Value, ra: &mut Vec<Vec<u8>>) {
        if !v["error"].is_null() && !self.loi {
            // Xả phần đang giữ trước khi chuyển sang trạng thái lỗi.
            ra.extend(self.xa_truoc_loi());
            self.loi = true;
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
        let chot_json = self.chot_json;
        for (j, mut c) in ds.as_array().into_iter().flatten().cloned().enumerate() {
            let i = c["index"].as_u64().unwrap_or(j as u64);
            if self.da_chot.contains(&i) {
                continue;
            }
            let duoi = self.duoi.entry(i).or_default();
            if let Some(Value::String(s)) = c.pointer_mut("/delta/content") {
                if chot_json && !duoi.vuot_toan_van {
                    if duoi.toan_van.len() + s.len() <= TRAN_GIU {
                        duoi.toan_van.push_str(s);
                    } else {
                        duoi.vuot_toan_van = true;
                        duoi.toan_van.clear();
                    }
                }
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
                if self.dung {
                    return;
                }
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
            if self.dung {
                return;
            }
        }
        if xong {
            self.ket_con_lai(ra);
            if !self.dung {
                self.xong = true;
                ra.push(b"data: [DONE]\n\n".to_vec());
            }
        }
    }

    pub(crate) fn khuc(&mut self, b: &[u8]) -> Vec<Vec<u8>> {
        let mut ra = Vec::new();
        for dong in b.split_inclusive(|c| *c == b'\n') {
            if self.dung {
                break;
            }
            if dong.len() > TRAN_GIU - self.dong.len() {
                self.dung = true;
                Self::phat(&json!({"error": {"message": "Dòng dữ liệu luồng quá dài.", "type": "api_error", "code": "stream_line_too_long"}}), &mut ra);
                break;
            }
            if self.dong.is_empty() && dong.ends_with(b"\n") {
                self.doc_dong(dong, &mut ra);
            } else {
                self.dong.extend_from_slice(dong);
                if dong.ends_with(b"\n") {
                    let day_du = std::mem::take(&mut self.dong);
                    self.doc_dong(&day_du, &mut ra);
                }
            }
        }
        ra
    }

    pub(crate) fn ket(&mut self) -> Vec<Vec<u8>> {
        let mut ra = Vec::new();
        if self.dung {
            return ra;
        }
        if !self.dong.is_empty() {
            let dong = std::mem::take(&mut self.dong);
            self.doc_dong(&dong, &mut ra);
        }
        if !self.dung {
            self.doc_dong(b"", &mut ra);
        }
        ra.extend(self.xa_chu());
        ra
    }

    // Sự kiện error của nhà cung cấp: chỉ phát chữ còn lại sau khi tách,
    // bỏ lời gọi hợp lệ hoàn chỉnh và không phát thêm lỗi strict chồng
    // lên lỗi nhà cung cấp. Khác xa_chu nguyên văn của ket/đứt nguồn.
    fn xa_truoc_loi(&mut self) -> Vec<Vec<u8>> {
        let mut ra = Vec::new();
        for (i, d) in std::mem::take(&mut self.duoi) {
            if d.chu.is_empty() {
                continue;
            }
            let con = if d.gap_dau {
                match tach(&d.chu, &self.than, &self.dau, &|ten| {
                    let mut v = Value::from(ten);
                    self.bang.dien_gia_tri(&mut v);
                    v.as_str().unwrap_or(ten).to_owned()
                }) {
                    Ok((con, _goi)) => con,
                    Err(_) => String::new(),
                }
            } else {
                d.chu
            };
            if !con.is_empty() {
                self.phat_chon(json!({"index": i, "delta": {"content": con}, "finish_reason": null}), &mut ra);
            }
        }
        self.da_giu = 0;
        ra
    }

    // Xả phần đang giữ trước lỗi: hậu tố phát nguyên văn, khối lệnh
    // hoàn chỉnh dịch thành tool_calls, khối dở chỉ phát chữ trước dấu.
    fn xa_chu(&mut self) -> Vec<Vec<u8>> {
        let mut ra = Vec::new();
        for (i, d) in std::mem::take(&mut self.duoi) {
            if d.chu.is_empty() {
                continue;
            }
            if !d.gap_dau {
                self.phat_chon(json!({"index": i, "delta": {"content": d.chu}, "finish_reason": null}), &mut ra);
                continue;
            }
            // Xả khi nguồn lỗi hoặc hết nguồn mà chưa báo hoàn tất: phát
            // nguyên văn phần đang giữ, không phân tích thành lời gọi và
            // không sinh lý do dừng; chỉ ket_chon khi có tín hiệu hoàn
            // tất mới chốt khối lệnh thành tool_calls.
            if !d.chu.is_empty() {
                self.phat_chon(json!({"index": i, "delta": {"content": d.chu}, "finish_reason": null}), &mut ra);
            }
        }
        self.da_giu = 0;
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
                    Some(Ok(b)) => {
                        cho.extend(dich.khuc(&b));
                        het = dich.dung;
                    }
                    Some(Err(e)) => {
                        // Xả phần chữ đang giữ trước, lỗi nguồn phát sau.
                        cho.extend(dich.xa_chu());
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

    fn tach(chu: &str, than: &Value, dau: &str, dien: &dyn Fn(&str) -> String) -> (String, Vec<Value>) {
        super::tach(chu, than, dau, dien).expect("Tách lời gọi không được trả lỗi")
    }

    fn phan_hoi(s: &str) -> Vec<u8> {
        serde_json::to_vec_pretty(&json!({"choices": [{"message": {"role": "assistant", "content": s}, "finish_reason": "stop"}]})).expect("JSON")
    }

    fn than_chot(chi_dinh: Option<&str>) -> Value {
        let mut than = yeu_cau();
        than["response_format"] = json!({"type": "json_object"});
        than["tool_choice"] = match chi_dinh {
            Some(ten) => json!({"type": "function", "function": {"name": ten}}),
            None => json!("required"),
        };
        than["messages"] = json!([
            {"role": "user", "content": "Làm đi"},
            {"role": "assistant", "tool_calls": [
                {"id": "goi_1", "type": "function",
                 "function": {"name": "doc", "arguments": "{}"}}
            ]},
            {"role": "tool", "tool_call_id": "goi_1", "content": "xong"}
        ]);
        than
    }

    #[test]
    fn luong_chot_json_sau_ket_qua_khop_khong_bao_loi_bat_buoc() {
        let than = than_chot(None);
        let mut dich = DichLuong::moi(&than, "dau".to_owned(), Bang::default());
        let mut ra = Vec::new();
        dich.su_kien(json!({"choices": [{"index": 0, "delta": {"content": "{\"a\":"}, "finish_reason": null}]}), &mut ra);
        dich.su_kien(json!({"choices": [{"index": 0, "delta": {"content": "1}"}, "finish_reason": "stop"}]}), &mut ra);
        // Giải mã từng sự kiện rồi nối delta.content: hai khúc phát
        // riêng nên chuỗi JSON không liền mạch trong byte SSE thô.
        let mut chu = String::new();
        let mut co_stop = false;
        for sk in &ra {
            let dong = String::from_utf8(sk.clone()).expect("UTF-8");
            let v: Value = serde_json::from_str(dong.trim().strip_prefix("data: ").expect("sự kiện SSE"))
                .expect("JSON sự kiện");
            assert_ne!(v["error"]["code"], "tool_choice_required", "{v}");
            if let Some(s) = v["choices"][0]["delta"]["content"].as_str() {
                chu.push_str(s);
            }
            co_stop |= v["choices"][0]["finish_reason"] == "stop";
        }
        assert_eq!(chu, "{\"a\":1}");
        assert!(co_stop);
    }

    #[test]
    fn ket_qua_ham_khac_khong_mien_chi_dinh() {
        let than = than_chot(Some("ghi"));
        let ra = sua_phan_hoi(phan_hoi("{}"), &than, "dau", &nguyen);
        let v: Value = serde_json::from_slice(&ra).expect("JSON");
        assert_eq!(v["error"]["code"], "tool_choice_required");
        // Đúng hàm đã gọi thì lượt chốt JSON được chấp nhận.
        let than = than_chot(Some("doc"));
        let ra = sua_phan_hoi(phan_hoi("{}"), &than, "dau", &nguyen);
        let v: Value = serde_json::from_slice(&ra).expect("JSON");
        assert!(v.get("error").is_none(), "{v}");
    }

    #[test]
    fn song_song_tat_van_giu_khoi_ten_la() {
        let mut than = yeu_cau();
        than["parallel_tool_calls"] = json!(false);
        let chu = "```command-dau\n{\"name\":\"doc\",\"arguments\":{}}\n```\n\
                   ```command-dau\n{\"name\":\"la\",\"arguments\":{}}\n```";
        let (con, goi) = tach(chu, &than, "dau", &nguyen);
        assert_eq!(goi.len(), 1);
        assert!(con.contains("\"la\""), "{con}");
    }

    #[test]
    fn strict_pattern_properties_lookahead_va_const_long_nhau() {
        let than = json!({
            "tools": [{"type": "function", "function": {
                "name": "ghi", "strict": true,
                "parameters": {"type": "object",
                    "properties": {
                        "ma": {"type": "string", "pattern": "^(?=.{3}$)[A-Z]+$"},
                        "ds": {"const": [1]}
                    },
                    "patternProperties": {"^x_": {"type": "string"}},
                    "additionalProperties": false}
            }}],
            "messages": [{"role": "user", "content": "Làm đi"}]
        });
        let chu = "```command-dau\n{\"name\":\"ghi\",\"arguments\":{\"ma\":\"ABC\",\"ds\":[1.0],\"x_a\":\"1\"}}\n```";
        let (_, goi) = tach(chu, &than, "dau", &nguyen);
        assert_eq!(goi.len(), 1);
        let chu = "```command-dau\n{\"name\":\"ghi\",\"arguments\":{\"ma\":\"AB\",\"ds\":[1],\"x_a\":\"1\"}}\n```";
        assert!(super::tach(chu, &than, "dau", &nguyen).is_err());
    }

    #[test]
    fn strict_khong_ap_schema_cua_mau_khong_danh_gia_duoc() {
        let than = json!({"tools": [{"type": "function", "function": {
            "name": "ghi", "strict": true,
            "parameters": {"type": "object", "patternProperties": {
                "^a(?=b).+$": {"type": "string"},
                "^x_": {"type": "string"}
            }}
        }}]});
        for (args, dung) in [
            (json!({"ax": 1}), true),
            (json!({"ax": 1, "x_a": 2}), false),
        ] {
            let lenh = json!({"name": "ghi", "arguments": args});
            let chu = format!("```command-dau\n{lenh}\n```");
            let ra = sua_phan_hoi(phan_hoi(&chu), &than, "dau", &nguyen);
            let v: Value = serde_json::from_slice(&ra).expect("phản hồi");
            if dung {
                assert_eq!(v["choices"][0]["finish_reason"], "tool_calls");
                assert_eq!(v["choices"][0]["message"]["tool_calls"][0]["function"]["arguments"], r#"{"ax":1}"#);
            } else {
                assert_eq!(v["error"]["code"], "tool_arguments_invalid");
            }
        }
    }

    #[test]
    fn strict_not_khong_dao_mau_chua_danh_gia_duoc() {
        let chu = "```command-dau\n{\"name\":\"ghi\",\"arguments\":{\"x\":\"ax\"}}\n```";
        for (khuon, dung) in [
            (json!({"not": {"pattern": "^a(?=b).+$"}}), true),
            (json!({"not": {"pattern": "^a.+$"}}), false),
            (json!({"not": {"allOf": [{"pattern": "^a(?=b).+$"}]}}), true),
            (json!({"not": {"pattern": "^a(?=b).+$"}, "minLength": 3}), false),
            (json!({"not": {"anyOf": [{"pattern": "^a(?=b).+$"}, {"const": "ax"}]}}), false),
        ] {
            let than = json!({"tools": [{"type": "function", "function": {
                "name": "ghi", "strict": true,
                "parameters": {"type": "object", "properties": {"x": khuon}}
            }}]});
            let ra = sua_phan_hoi(phan_hoi(chu), &than, "dau", &nguyen);
            let v: Value = serde_json::from_slice(&ra).expect("phản hồi");
            if dung {
                let c = &v["choices"][0];
                assert_eq!(c["finish_reason"], "tool_calls", "{khuon}");
                assert_eq!(c["message"]["tool_calls"][0]["function"]["arguments"], r#"{"x":"ax"}"#);
            } else {
                assert_eq!(v["error"]["code"], "tool_arguments_invalid", "{khuon}");
            }
        }
    }

    #[test]
    fn khong_co_ham_thi_khong_chen_dan_hay_go_khuon() {
        let mut than = yeu_cau();
        than["tools"] = json!([{"type": "cong_cu_gia"}]);
        than["response_format"] = json!({"type": "json_object"});
        assert!(!can_goi(&than));
        let (ra, _) = dich(&than, can_goi(&than));
        assert_eq!(ra["messages"], than["messages"]);
        assert_eq!(ra["response_format"], than["response_format"]);
    }

    #[test]
    fn bat_buoc_goi_tren_tung_lua_chon() {
        let mut than = yeu_cau();
        than["tool_choice"] = json!("required");
        let ( _, dau) = dich(&than, can_goi(&than));
        let lenh = format!("```command-{dau}\n{{\"name\":\"doc\"}}\n```");
        for chu in [json!("Đã xong"), Value::Null] {
            let raw = json!({"choices": [
                {"index": 0, "message": {"content": lenh}, "finish_reason": "stop"},
                {"index": 1, "message": {"content": chu}, "finish_reason": "stop"}
            ]});
            let ra = sua_phan_hoi(raw.to_string().into_bytes(), &than, &dau, &nguyen);
            let v: Value = serde_json::from_slice(&ra).unwrap();
            assert_eq!(v["error"]["code"], "tool_choice_required");
            assert!(v.get("choices").is_none());
        }
    }

    #[test]
    fn strict_bao_loi_ca_khi_tu_chon_va_thieu_doi_so() {
        let mut than = yeu_cau();
        than["tool_choice"] = json!("auto");
        than["tools"][0]["function"]["strict"] = json!(true);
        than["tools"][0]["function"]["parameters"] = json!({
            "type": "object",
            "required": ["phong"],
            "properties": {"phong": {"type": "string", "enum": ["gia", 1]}},
            "additionalProperties": false
        });
        let (_, dau) = dich(&than, can_goi(&than));
        for lenh in [
            json!({"name": "doc"}),
            json!({"name": "doc", "arguments": null}),
            json!({"name": "doc", "arguments": {"phong": 1}}),
            json!({"name": "doc", "arguments": {"phong": "gia", "la": true}}),
            json!({"name": "doc", "arguments": []}),
        ] {
            let chu = format!("```command-{dau}\n{lenh}\n```");
            let ra = sua_phan_hoi(phan_hoi(&chu), &than, &dau, &nguyen);
            let v: Value = serde_json::from_slice(&ra).unwrap();
            assert_eq!(v["error"]["code"], "tool_arguments_invalid");
            assert!(v.get("choices").is_none());
        }
        let chu = format!("```command-{dau}\n{{\"name\":\"doc\",\"arguments\":{{\"phong\":\"gia\"}}}}\n```");
        let ra = sua_phan_hoi(phan_hoi(&chu), &than, &dau, &nguyen);
        let v: Value = serde_json::from_slice(&ra).unwrap();
        assert_eq!(v["choices"][0]["finish_reason"], "tool_calls");
    }

    #[test]
    fn luong_bat_buoc_goi_khong_ket_thuc_thanh_cong() {
        let mut than = yeu_cau();
        than["tool_choice"] = json!("required");
        for chu in [json!("Đã xong"), Value::Null] {
            let (_, dau) = dich(&than, can_goi(&than));
            let mut d = DichLuong::moi(&than, dau, Bang::default());
            let v = json!({"choices": [{"index": 0, "delta": {"content": chu}, "finish_reason": "stop"}]});
            let mut ra = d.khuc(format!("data: {v}\n\ndata: [DONE]\n\n").as_bytes());
            ra.extend(d.ket());
            let s = String::from_utf8(ra.concat()).unwrap();
            assert!(s.contains("tool_choice_required"));
            assert!(!s.contains("\"finish_reason\":\"stop\""));
            assert!(!s.contains("[DONE]"));
        }
    }

    #[test]
    fn luong_strict_khong_bien_loi_schema_thanh_chu() {
        let mut than = yeu_cau();
        than["tools"][0]["function"]["strict"] = json!(true);
        than["tools"][0]["function"]["parameters"] = json!({"type": "object", "required": ["phong"]});
        let (_, dau) = dich(&than, can_goi(&than));
        let chu = format!("```command-{dau}\n{{\"name\":\"doc\"}}\n```");
        let mut d = DichLuong::moi(&than, dau, Bang::default());
        let v = json!({"choices": [{"index": 0, "delta": {"content": chu}, "finish_reason": null}]});
        let mut ra = d.khuc(format!("data: {v}\n\ndata: [DONE]\n\n").as_bytes());
        ra.extend(d.ket());
        let s = String::from_utf8(ra.concat()).unwrap();
        assert!(s.contains("tool_arguments_invalid"));
        assert!(!s.contains("```command-"));
        assert!(!s.contains("\"finish_reason\":\"stop\""));
        assert!(!s.contains("[DONE]"));
    }

    #[test]
    fn luong_error_null_van_dich_khoi_lenh_cat_doi() {
        let than = yeu_cau();
        let (_, dau) = dich(&than, can_goi(&than));
        let mut d = DichLuong::moi(&than, dau.clone(), Bang::default());
        let a = json!({"choices": [{"index": 0, "delta": {"content": "```comm"}, "finish_reason": null}]});
        let b = json!({"error": null, "choices": [{
            "index": 0,
            "delta": {"content": format!("and-{dau}\n{{\"name\":\"doc\"}}\n```")},
            "finish_reason": "stop"
        }]});
        let mut ra = d.khuc(format!("data: {a}\n\n").as_bytes());
        ra.extend(d.khuc(format!("data: {b}\n\ndata: [DONE]\n\n").as_bytes()));
        ra.extend(d.ket());
        let s = String::from_utf8(ra.concat()).unwrap();
        assert!(s.contains("\"finish_reason\":\"tool_calls\""));
        assert!(s.contains("\"name\":\"doc\""));
        assert!(!s.contains("```comm"));
    }

    #[test]
    fn dong_sse_qua_tran_dung_ca_khi_den_tron_dong() {
        for cat in [false, true] {
            let mut d = DichLuong::moi(&yeu_cau(), "gia".to_owned(), Bang::default());
            let mut dong = vec![b'x'; TRAN_GIU + 1];
            dong.push(b'\n');
            let mut ra = if cat {
                assert!(d.khuc(&dong[..TRAN_GIU]).is_empty());
                d.khuc(&dong[TRAN_GIU..])
            } else {
                d.khuc(&dong)
            };
            ra.extend(d.khuc(b"data: [DONE]\n\n"));
            ra.extend(d.ket());
            assert_eq!(ra.len(), 1);
            assert!(std::str::from_utf8(&ra[0]).unwrap().contains("stream_line_too_long"));
        }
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
    fn khong_goi_song_song_bo_loi_strict_cua_lenh_thu_hai() {
        let mut than = json!({
            "parallel_tool_calls": false,
            "tools": [{"type": "function", "function": {
                "name": "doc", "strict": true,
                "parameters": {"type": "object", "required": ["x"]}
            }}]
        });
        let chu = concat!(
            "```command-dau\n{\"name\":\"doc\",\"arguments\":{\"x\":1}}\n```\n",
            "```command-dau\n{\"name\":\"doc\",\"arguments\":{}}\n```"
        );
        let ra = sua_phan_hoi(phan_hoi(chu), &than, "dau", &nguyen);
        let v: Value = serde_json::from_slice(&ra).expect("phản hồi");
        let c = &v["choices"][0];
        assert_eq!(c["finish_reason"], "tool_calls");
        assert!(c["message"]["content"].is_null());
        let ds = c["message"]["tool_calls"].as_array().expect("lời gọi");
        assert_eq!(ds.len(), 1);
        assert_eq!(ds[0]["function"]["arguments"], r#"{"x":1}"#);

        than["parallel_tool_calls"] = json!(true);
        let ra = sua_phan_hoi(phan_hoi(chu), &than, "dau", &nguyen);
        let v: Value = serde_json::from_slice(&ra).expect("phản hồi");
        assert_eq!(v["error"]["code"], "tool_arguments_invalid");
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
