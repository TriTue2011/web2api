//! Gọi công cụ («tools») theo chuẩn OpenAI cho nguồn không có đường gọi công cụ gốc.

use std::collections::BTreeMap;
use std::fmt::Write as _;

use serde_json::{Value, json};

const DAU: &str = r#"[Output protocol]
Your reply is read by a program, not directly by a person. The program runs on the user's computer and can execute the commands listed below on your behalf. You never execute anything yourself: you only write a command block, the program executes it and sends you the result in the next message. So never say that you lack access; if a command can get the data or do the job, write its block.

Commands:
"#;

const CUOI: &str = r#"
To run commands, reply with ONLY one fenced block per command, nothing else:
```command
{"name": "<command name>", "arguments": {<arguments matching the schema>}}
```
If no command is needed, or the results you already have are enough, answer the user normally without any block.
"#;

pub(crate) fn can_goi(than: &Value) -> bool {
    than["tools"].as_array().is_some_and(|a| !a.is_empty()) && than["tool_choice"] != "none"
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

fn loi_dan(than: &Value) -> String {
    let mut s = DAU.to_owned();
    for f in cac_ham(than) {
        let ten = f["name"].as_str().unwrap_or_default();
        let mo_ta = f["description"].as_str().unwrap_or_default();
        let mac_dinh = json!({"type": "object", "properties": {}});
        let khuon = f.get("parameters").unwrap_or(&mac_dinh);
        let _ = writeln!(s, "- {ten}: {mo_ta}\n  arguments schema: {khuon}");
    }
    s.push_str(CUOI);
    if than["tool_choice"] == "required" {
        s.push_str("You must run at least one command in this reply.\n");
    } else if let Some(ten) = than["tool_choice"]["function"]["name"].as_str() {
        let _ = writeln!(s, "You must run the command \"{ten}\" in this reply.");
    }
    if than["parallel_tool_calls"] == false {
        s.push_str("Run at most one command in this reply.\n");
    }
    s.push_str("[End of protocol]\n\n");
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
fn dich_lich_su(ds: &mut Vec<Value>) {
    let mut ten = BTreeMap::<String, String>::new();
    let mut cu = std::mem::take(ds).into_iter().peekable();
    while let Some(mut m) = cu.next() {
        if m["role"] == "tool" {
            let mut chu = Vec::new();
            let mut khac = Vec::new();
            loop {
                let (s, anh) = tach_noi_dung(m["content"].take());
                let id = m["tool_call_id"].as_str().unwrap_or_default();
                let ham = ten.get(id).map_or(id, String::as_str);
                chu.push(format!("Command result ({ham}):\n{s}"));
                khac.extend(anh);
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
            for t in goi {
                let f = &t["function"];
                let Some(ham) = f["name"].as_str() else { continue };
                if let Some(id) = t["id"].as_str() {
                    ten.insert(id.to_owned(), ham.to_owned());
                }
                if !chu.is_empty() && !chu.ends_with('\n') {
                    chu.push('\n');
                }
                let ten_json = Value::String(ham.to_owned());
                let doi_so = tham_so(&f["arguments"]);
                let _ = write!(chu, "```command\n{{\"name\":{ten_json},\"arguments\":{doi_so}}}\n```");
            }
            m["content"] = noi_dung(chu, khac);
        }
        ds.push(m);
    }
}

/// Chèn lời dặn sau khi dịch kết quả để luôn đặt vào đúng tin người dùng cuối.
/// `goi` = false: bỏ công cụ, chỉ dịch lịch sử.
pub(crate) fn dich(than: &Value, goi: bool) -> Value {
    let mut t = than.clone();
    if let Some(ds) = t.get_mut("messages").and_then(Value::as_array_mut) {
        dich_lich_su(ds);
        if goi {
            let dan = loi_dan(than);
            if let Some(m) = ds.iter_mut().rev().find(|m| m["role"] == "user") {
                match &mut m["content"] {
                    Value::String(s) => s.insert_str(0, &dan),
                    Value::Array(a) => a.insert(0, json!({"type": "text", "text": dan})),
                    v => *v = Value::String(dan),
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
            o.remove("stream_options");
            o.insert("stream".to_owned(), json!(false));
        }
    }
    t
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

/// Dòng đóng phải đứng riêng, sau toàn bộ đối tượng JSON.
fn doc_khoi(s: &str) -> Option<(Value, usize)> {
    let (v, n) = doc_mot(s).or_else(|| doc_lai(s))?;
    let du = &s[n..];
    let dau = du.trim_start_matches([' ', '\t', '\r', '\n']);
    let trang = &du[..du.len() - dau.len()];
    if !trang.contains('\n') || !trang.ends_with('\n') {
        return None;
    }
    let dong = dau.split_inclusive('\n').next()?;
    if dong.trim_end_matches(['\r', '\n']) != "```" {
        return None;
    }
    Some((v, s.len() - dau.len() + dong.len()))
}

fn ma_goi() -> String {
    use std::hash::{BuildHasher, RandomState};
    let a = RandomState::new().hash_one(0u8);
    let b = RandomState::new().hash_one(1u8) as u32;
    format!("call_{a:016x}{b:08x}")
}

fn loi_goi(v: &Value, than: &Value, dien: &dyn Fn(&str) -> String) -> Option<Value> {
    let ten = dien(v["name"].as_str()?);
    if !cac_ham(than).any(|f| f["name"] == ten.as_str()) {
        return None;
    }
    let args = tham_so(&v["arguments"]);
    if !args.is_object() {
        return None;
    }
    Some(json!({
        "id": ma_goi(),
        "type": "function",
        "function": {"name": ten, "arguments": args.to_string()}
    }))
}

fn tach(chu: &str, than: &Value, dien: &dyn Fn(&str) -> String) -> (String, Vec<Value>) {
    let mut con = String::new();
    let mut goi = Vec::new();
    let mut du = chu;
    while !du.is_empty() {
        let dong = du.split_inclusive('\n').next().unwrap_or(du);
        du = &du[dong.len()..];
        if dong.trim_end_matches(['\r', '\n']) != "```command" {
            con.push_str(dong);
            continue;
        }
        let Some((v, n)) = doc_khoi(du) else {
            tracing::warn!("khối gọi công cụ hỏng, giữ nguyên nội dung");
            con.push_str(dong);
            continue;
        };
        if let Some(t) = loi_goi(&v, than, dien) {
            if goi.is_empty() || than["parallel_tool_calls"] != false {
                goi.push(t);
            }
        } else {
            tracing::warn!("tên công cụ hoặc đối số không hợp lệ, giữ nguyên nội dung");
            con.push_str(dong);
            con.push_str(&du[..n]);
        }
        du = &du[n..];
    }
    (con, goi)
}

/// Không có lời gọi hợp lệ thì không tuần tự hoá lại phản hồi. Phải gọi khi phản hồi CÒN nhãn riêng tư: điền giá trị có dấu nháy hay xuống dòng
/// vào trước thì khối JSON vỡ. `dien` trả tên công cụ đã bị che về tên thật để so với `tools`.
pub(crate) fn sua_phan_hoi(raw: Vec<u8>, than: &Value, dien: &dyn Fn(&str) -> String) -> Vec<u8> {
    let Ok(mut v) = serde_json::from_slice::<Value>(&raw) else { return raw };
    let mut doi = false;
    for c in v.get_mut("choices").and_then(Value::as_array_mut).into_iter().flatten() {
        let Some(m) = c.get_mut("message") else { continue };
        if m["tool_calls"].as_array().is_some_and(|a| !a.is_empty()) {
            continue;
        }
        let Some(chu) = m["content"].as_str() else { continue };
        let (con, goi) = tach(chu, than, dien);
        if goi.is_empty() {
            continue;
        }
        m["content"] = if con.trim().is_empty() { Value::Null } else { Value::String(con) };
        m["tool_calls"] = Value::Array(goi);
        c["finish_reason"] = json!("tool_calls");
        doi = true;
    }
    if doi { serde_json::to_vec(&v).unwrap_or(raw) } else { raw }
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

    const MOT: &str = "```command\n{\"name\":\"doc\",\"arguments\":{\"x\":1}}\n```";
    const HAI: &str = "```command\n{\"name\":\"ghi\",\"arguments\":\"{\\\"y\\\":2}\"}\n```";

    #[test]
    fn mot_va_nhieu_lenh() {
        let mut t = yeu_cau();
        let raw = sua_phan_hoi(phan_hoi(MOT), &t, &nguyen);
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
        let (con, ds) = tach(&s, &t, &nguyen);
        assert_eq!(con, "trước\nsau");
        assert_eq!(ds.len(), 2);
        assert_ne!(ds[0]["id"], ds[1]["id"]);
        assert_eq!(ds[1]["function"]["arguments"], "{\"y\":2}");
        t["parallel_tool_calls"] = json!(false);
        let (con, ds) = tach(&s, &t, &nguyen);
        assert_eq!(con, "trước\nsau");
        assert_eq!(ds.len(), 1);
        assert_eq!(ds[0]["function"]["name"], "doc");
    }

    #[test]
    fn chuoi_co_hang_rao_va_xuong_dong_that() {
        let s = "```command\n{\"name\":\"doc\",\"arguments\":{\"x\":\"a\n```\nb ``` c\t\\\"d\\\"\"}}\n```";
        let (con, ds) = tach(s, &yeu_cau(), &nguyen);
        assert!(con.is_empty());
        assert_eq!(ds.len(), 1);
        let a: Value = serde_json::from_str(ds[0]["function"]["arguments"].as_str().expect("chuỗi")).expect("đối số");
        assert_eq!(a["x"], "a\n```\nb ``` c\t\"d\"");
        let (con, ds) = tach(&MOT.replace('\n', "\r\n"), &yeu_cau(), &nguyen);
        assert!(con.is_empty());
        assert_eq!(ds.len(), 1);
    }

    #[test]
    fn khoi_hong_ten_la_va_van_xuoi_giu_nguyen_byte() {
        let t = yeu_cau();
        for s in [
            "Không cần lệnh.",
            "```command\n{hỏng}\n```",
            "```command\n{\"name\":\"la\",\"arguments\":{}}\n```",
            "```command\n{\"name\":\"doc\",\"arguments\":[]}\n```",
            "```command\n{\"name\":\"doc\",\"arguments\":{}}\n``` thêm",
            "ví dụ ```command\n{\"name\":\"doc\",\"arguments\":{}}\n```",
            "```command\n{\"name\":\"doc\",\"arguments\":{}}```",
        ] {
            let raw = phan_hoi(s);
            assert_eq!(sua_phan_hoi(raw.clone(), &t, &nguyen), raw);
        }
        let la = MOT.replace("doc", "la");
        let hong = "```command\n{hỏng}\n```";
        let (con, ds) = tach(&format!("{la}\n{hong}\n{MOT}"), &t, &nguyen);
        assert_eq!(con, format!("{la}\n{hong}\n"));
        assert_eq!(ds.len(), 1);
    }

    #[test]
    fn lua_chon_va_loi_dan() {
        let mut t = yeu_cau();
        t["tool_choice"] = json!("required");
        t["parallel_tool_calls"] = json!(false);
        t["response_format"] = json!({"type": "json_object"});
        let d = dich(&t, can_goi(&t));
        let s = d["messages"][0]["content"].as_str().expect("chữ");
        assert!(s.starts_with(DAU));
        assert!(s.contains("- doc: Đọc\n  arguments schema: {\"type\":\"object\"}"));
        assert!(s.contains("You must run at least one command in this reply.\nRun at most one command in this reply.\n[End of protocol]\n\nLàm đi"));
        assert!(s.contains("final answer"));
        for k in ["tools", "tool_choice", "parallel_tool_calls", "response_format"] {
            assert!(d.get(k).is_none());
        }
        t["tool_choice"] = json!({"type": "function", "function": {"name": "ghi"}});
        assert!(loi_dan(&t).contains("You must run the command \"ghi\" in this reply."));
        t["tool_choice"] = json!("none");
        assert!(!can_goi(&t));
        let d = dich(&t, can_goi(&t));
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
        let d = dich(&t, can_goi(&t));
        let ds = d["messages"].as_array().expect("tin");
        assert_eq!(ds.len(), 3);
        assert_eq!(ds[0]["content"], "Làm đi");
        assert!(ds[1].get("tool_calls").is_none());
        let s = ds[1]["content"].as_str().expect("chữ");
        assert!(s.starts_with("Đang đọc\n```command\n"));
        assert!(s.contains("\"arguments\":{\"x\":1}"));
        assert!(s.contains("\"arguments\":\"hỏng\""));
        assert_eq!(ds[2]["role"], "user");
        let p = &ds[2]["content"];
        assert!(p[0]["text"].as_str().expect("lời dặn").starts_with(DAU));
        assert_eq!(p[1]["text"], "Command result (doc):\nmột\nCommand result (ghi):\nhai\nCommand result (c):\nba\nContinue.");
        assert_eq!(p[2]["type"], "image_url");
        t["tool_choice"] = json!("none");
        let d = dich(&t, can_goi(&t));
        assert_eq!(d["messages"][2]["content"][0]["text"], p[1]["text"]);
        t.as_object_mut().expect("thân").remove("tools");
        t.as_object_mut().expect("thân").remove("tool_choice");
        assert!(can_dich(&t));
        assert!(!can_goi(&t));
        assert_eq!(dich(&t, can_goi(&t))["messages"], d["messages"]);
    }
}
