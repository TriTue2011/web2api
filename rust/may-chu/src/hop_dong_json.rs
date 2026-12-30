//! Hợp đồng `response_format` (`json_object`, `json_schema`) của chuẩn OpenAI cho nhà cung cấp dựng sẵn.
//!
//! Đo 25/12/2026, gửi `response_format` thật tới các nguồn dựng sẵn: 5 nguồn trò chuyện qua trang web hoặc CLI bỏ hẳn
//! trường này và trả văn xuôi (cả stream, không stream, `json_schema`); nguồn tự dịch trường này vẫn có lúc bọc JSON trong
//! khối ``` khi stream. Cùng các nguồn đó trả JSON khi lời nhắn có dặn. Nên lõi làm như với PDF (`nhan_pdf`): nguồn
//! không đưa trường này vào chế độ JSON gốc của API (`bao_dam_response_format`) thì lõi dịch `response_format` thành lời
//! dặn ở tin người dùng cuối và kiểm lại đầu ra bằng cách PARSE (không khớp chuỗi): đã là JSON thì giữ nguyên byte, đúng một khối ``` hoặc một đoạn
//! `{…}`/`[…]` parse được thì lấy phần đó, còn lại trả nguyên văn (không bịa, không tự hỏi lại vì tốn hạn mức).
//!
//! Khách xin JSON kèm stream thì lõi gọi nguồn không stream rồi phát lại một lần: phải có cả khối mới kiểm được.
//! Module từ xa không đi qua đây: chúng là máy chủ chuẩn OpenAI tự thực thi trường này.

use serde_json::{Value, json};

/// Khách có xin JSON không: `None` là không; `Some(None)` là `json_object`; `Some(Some(khuôn))` là `json_schema`.
pub(crate) fn doc_yeu_cau(than: &Value) -> Option<Option<Value>> {
    let rf = than.get("response_format")?;
    match rf.get("type")?.as_str()? {
        "json_object" => Some(None),
        "json_schema" => Some(Some(rf["json_schema"]["schema"].clone()).filter(|k| !k.is_null())),
        _ => None,
    }
}

/// Lời dặn trả JSON, nối vào tin người dùng cuối (tin vai hệ thống có nguồn bỏ hoặc gộp khác đi). Có `tools` thì chỉ dặn
/// câu trả lời CUỐI và không cấm ``` — nguồn giả lập công cụ có thể bắt bọc tham số trong khối ```.
pub(crate) fn chen_loi_dan(than: &mut Value, khuon: Option<&Value>) {
    let co_cong_cu = than["tools"].as_array().is_some_and(|a| !a.is_empty());
    let mo = if co_cong_cu { "When you give your final answer instead of calling a tool, make it" } else { "Reply with" };
    let rao = if co_cong_cu { "" } else { " no markdown fences and" };
    let dan = match khuon {
        Some(k) => format!("{mo} ONLY one valid JSON object that conforms to this JSON schema, with{rao} no text before or after it:\n{k}"),
        None => format!("{mo} ONLY one valid JSON object, with{rao} no text before or after it."),
    };
    let Some(tin) = than.get_mut("messages").and_then(Value::as_array_mut) else { return };
    // Không có tin người dùng thì dặn ở tin hệ thống đầu, không âm thầm bỏ lời dặn.
    if !tin.iter().any(|t| t["role"] == "user") {
        tin.insert(0, json!({"role": "system", "content": dan}));
        return;
    }
    let Some(cuoi) = tin.iter_mut().rev().find(|t| t["role"] == "user") else { return };
    match &mut cuoi["content"] {
        Value::String(s) => {
            s.push_str("\n\n");
            s.push_str(&dan);
        }
        Value::Array(phan) => phan.push(json!({"type": "text", "text": dan})),
        _ => {}
    }
}

fn la_json(s: &str) -> bool {
    serde_json::from_str::<Value>(s).is_ok_and(|v| v.is_object() || v.is_array())
}

fn la_doi_tuong(s: &str) -> bool {
    serde_json::from_str::<Value>(s).is_ok_and(|v| v.as_object().is_some_and(|o| !o.is_empty()))
}

/// Đối tượng JSON trong `chu` khi `chu` CHƯA là JSON: ruột của đúng một khối ```, hoặc đoạn từ `{` đầu tới `}` cuối đứng
/// riêng dòng (sau lời mở kiểu «Đây là JSON:»). Chỉ nhận đối tượng không rỗng: chú dẫn `[1]` hay ví
/// dụ `{}` nằm giữa văn xuôi không được thay mất câu trả lời (`response_format` của OpenAI đòi gốc là đối tượng).
/// `None` khi `chu` đã là JSON (giữ nguyên) hoặc không tìm được.
pub(crate) fn lay_json(chu: &str) -> Option<String> {
    let t = chu.trim();
    if la_json(t) {
        return None;
    }
    if let Some(than) = t.strip_prefix("```").and_then(|r| r.strip_suffix("```")) {
        // Bỏ nhãn ngôn ngữ ở dòng mở khối (```json).
        let ruot = than.split_once('\n').map_or(than, |(dau, sau)| if dau.trim().contains(char::is_whitespace) { than } else { sau });
        if !ruot.contains("```") && la_doi_tuong(ruot.trim()) {
            return Some(ruot.trim().to_string());
        }
        // Ruột khối đã là JSON hợp lệ (kể cả mảng): giữ nguyên, không trích đối tượng con bên trong.
        if !ruot.contains("```") && la_json(ruot.trim()) {
            return None;
        }
    }
    let dau = t.find('{')?;
    let cuoi = t.rfind('}')?;
    let doan = t.get(dau..=cuoi)?;
    // Đối tượng phải đứng riêng dòng: `{` đầu dòng, `}` cuối dòng. Đối tượng viết lẫn giữa câu là ví dụ, không phải câu trả lời.
    let rieng_dong = t[..dau].rsplit('\n').next().is_some_and(|d| d.trim().is_empty())
        && t[cuoi + 1..].split('\n').next().is_some_and(|d| d.trim().is_empty());
    (rieng_dong && la_doi_tuong(doan)).then(|| doan.to_string())
}

/// Kiểm phản hồi chat không stream: nội dung chữ của từng lựa chọn (bỏ qua lựa chọn có `tool_calls`).
/// Không đổi gì thì trả nguyên byte.
pub(crate) fn sua_phan_hoi(raw: Vec<u8>, module: &str) -> Vec<u8> {
    let Ok(mut v) = serde_json::from_slice::<Value>(&raw) else { return raw };
    let mut da_sua = false;
    for c in v["choices"].as_array_mut().into_iter().flatten() {
        let m = &mut c["message"];
        if m["tool_calls"].as_array().is_some_and(|a| !a.is_empty()) {
            continue;
        }
        let Some(chu) = m["content"].as_str() else { continue };
        match lay_json(chu) {
            Some(j) => {
                m["content"] = Value::String(j);
                da_sua = true;
            }
            None if !la_json(chu.trim()) => tracing::warn!(module, do_dai = chu.len(), "nguồn không trả JSON dù khách xin response_format"),
            None => {}
        }
    }
    if da_sua { serde_json::to_vec(&v).unwrap_or(raw) } else { raw }
}

/// Phát lại một phản hồi chat đầy đủ thành các sự kiện SSE `chat.completion.chunk` (mỗi phần tử một sự kiện trọn vẹn).
/// Khúc `usage` chỉ phát khi khách xin (`stream_options.include_usage`), như chuẩn OpenAI. `None` khi không đọc được phản hồi.
pub(crate) fn thanh_sse(raw: &[u8], kem_usage: bool) -> Option<Vec<Vec<u8>>> {
    let v: Value = serde_json::from_slice(raw).ok()?;
    let choices = v["choices"].as_array()?;
    let khuc = |ds: Value| -> Value {
        let mut k = json!({"object": "chat.completion.chunk", "choices": ds});
        for t in ["id", "created", "model", "system_fingerprint"] {
            if !v[t].is_null() {
                k[t] = v[t].clone();
            }
        }
        k
    };
    let su_kien = |k: Value| format!("data: {k}\n\n").into_bytes();
    let mut ra = Vec::new();
    for (i, c) in choices.iter().enumerate() {
        let chi_so = c.get("index").cloned().unwrap_or_else(|| json!(i));
        let m = &c["message"];
        let mut delta = json!({"role": "assistant"});
        if !m["content"].is_null() {
            delta["content"] = m["content"].clone();
        }
        if !m["refusal"].is_null() {
            delta["refusal"] = m["refusal"].clone();
        }
        if let Some(tc) = m["tool_calls"].as_array().filter(|a| !a.is_empty()) {
            delta["tool_calls"] = tc.iter().enumerate().map(|(j, t)| {
                let mut t = t.clone();
                t["index"] = json!(j);
                t
            }).collect();
        }
        ra.push(su_kien(khuc(json!([{"index": chi_so, "delta": delta, "finish_reason": null}]))));
        ra.push(su_kien(khuc(json!([{"index": chi_so, "delta": {}, "finish_reason": c["finish_reason"].clone()}]))));
    }
    if kem_usage && !v["usage"].is_null() {
        let mut k = khuc(json!([]));
        k["usage"] = v["usage"].clone();
        ra.push(su_kien(k));
    }
    ra.push(b"data: [DONE]\n\n".to_vec());
    Some(ra)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn doc_yeu_cau_theo_loai() {
        assert_eq!(doc_yeu_cau(&json!({})), None);
        assert_eq!(doc_yeu_cau(&json!({"response_format": {"type": "text"}})), None);
        assert_eq!(doc_yeu_cau(&json!({"response_format": {"type": "json_object"}})), Some(None));
        let k = json!({"type": "object"});
        assert_eq!(doc_yeu_cau(&json!({"response_format": {"type": "json_schema", "json_schema": {"name": "x", "schema": k}}})), Some(Some(k)));
    }

    #[test]
    fn chen_vao_tin_nguoi_dung_cuoi_ca_chuoi_lan_danh_sach() {
        let mut t = json!({"messages": [{"role": "system", "content": "s"}, {"role": "user", "content": "a"},
            {"role": "assistant", "content": "b"}, {"role": "user", "content": "c"}]});
        chen_loi_dan(&mut t, None);
        assert_eq!(t["messages"][1]["content"], "a");
        assert!(t["messages"][3]["content"].as_str().is_some_and(|s| s.starts_with("c\n\n") && s.contains("JSON")));
        let mut t = json!({"messages": [{"role": "user", "content": [{"type": "text", "text": "c"}]}]});
        chen_loi_dan(&mut t, Some(&json!({"type": "object", "properties": {"ten": {}}})));
        assert!(t["messages"][0]["content"][1]["text"].as_str().is_some_and(|s| s.contains("\"ten\"")), "{t}");
        let mut t = json!({"tools": [{"type": "function"}], "messages": [{"role": "user", "content": "c"}]});
        chen_loi_dan(&mut t, None);
        let s = t["messages"][0]["content"].as_str().expect("chữ");
        assert!(s.contains("final answer") && !s.contains("fences"), "có công cụ thì không cấm ```: {s}");
        // Không có tin người dùng: lời dặn vẫn phải tới nguồn.
        let mut t = json!({"messages": [{"role": "system", "content": "s"}]});
        chen_loi_dan(&mut t, None);
        assert!(t["messages"][0]["content"].as_str().is_some_and(|s| s.contains("JSON")), "{t}");
    }

    #[test]
    fn lay_json_bang_parse() {
        assert_eq!(lay_json("{\"a\":1}"), None, "đã là JSON thì giữ nguyên");
        assert_eq!(lay_json("  [1,2] \n"), None);
        assert_eq!(lay_json("```json\n{\"a\": 1}\n```").as_deref(), Some("{\"a\": 1}"));
        assert_eq!(lay_json("```\n{\"a\": 1}\n```").as_deref(), Some("{\"a\": 1}"));
        assert_eq!(lay_json("Đây là kết quả:\n{\"a\": {\"b\": 2}}\nChúc vui!").as_deref(), Some("{\"a\": {\"b\": 2}}"));
        assert_eq!(lay_json("Con mèo tên Mướp, 3 tuổi."), None, "văn xuôi: không bịa");
        assert_eq!(lay_json("{a: 1}"), None, "JSON hỏng: không sửa đoán");
        // Hai khối: không chọn bừa một khối; đoạn từ { đầu tới } cuối cũng không parse được.
        assert_eq!(lay_json("```json\n{\"a\":1}\n```\nvà\n```json\n{\"b\":2}\n```"), None);
        // Văn xuôi có chú dẫn hay ví dụ ngắn: giữ nguyên câu trả lời.
        assert_eq!(lay_json("Mướp là mèo cái [1]."), None);
        assert_eq!(lay_json("Dùng {} khi rỗng."), None);
        assert_eq!(lay_json("Cấu hình mẫu là {\"a\": 1}, nhưng nhà bạn nên đặt khác tuỳ theo số phòng và số người ở."), None);
        assert_eq!(lay_json("```json\n[1]\n```"), None, "khối chứa mảng: không phải đối tượng");
        assert_eq!(lay_json("```json\n[\n{\"id\":1}\n]\n```"), None, "mảng một đối tượng: không thay bằng phần tử");
    }

    #[test]
    fn sua_phan_hoi_giu_nguyen_byte_khi_khong_doi_va_bo_qua_tool_calls() {
        let goc = br#"{"choices":[{"message":{"content":"{\"a\":1}"}}]}"#.to_vec();
        assert_eq!(sua_phan_hoi(goc.clone(), "m"), goc);
        let co_cong_cu = json!({"choices": [{"message": {"content": "```json\n{}\n```", "tool_calls": [{"id": "x"}]}}]}).to_string().into_bytes();
        assert_eq!(sua_phan_hoi(co_cong_cu.clone(), "m"), co_cong_cu);
        let boc = json!({"id": "c1", "choices": [{"message": {"role": "assistant", "content": "```json\n{\"a\": 1}\n```"}}]}).to_string().into_bytes();
        let v: Value = serde_json::from_slice(&sua_phan_hoi(boc, "m")).expect("json");
        assert_eq!((v["id"].as_str(), v["choices"][0]["message"]["content"].as_str()), (Some("c1"), Some("{\"a\": 1}")));
    }

    #[test]
    fn thanh_sse_du_khuc_va_done() {
        let raw = json!({"id": "c1", "model": "m", "choices": [{"index": 0, "message": {"role": "assistant", "content": "{}"},
            "finish_reason": "stop"}], "usage": {"total_tokens": 3}}).to_string();
        assert_eq!(thanh_sse(raw.as_bytes(), false).expect("sse").len(), 3, "không xin usage thì không có khúc usage");
        let ds = thanh_sse(raw.as_bytes(), true).expect("sse");
        let chu: Vec<String> = ds.iter().map(|b| String::from_utf8(b.clone()).expect("utf8")).collect();
        assert!(chu.iter().all(|s| s.starts_with("data: ") && s.ends_with("\n\n")));
        assert_eq!(chu.last().map(String::as_str), Some("data: [DONE]\n\n"));
        let k: Vec<Value> = chu[..chu.len() - 1].iter().map(|s| serde_json::from_str(&s[6..]).expect("khúc")).collect();
        assert_eq!(k[0]["choices"][0]["delta"]["content"], "{}");
        assert_eq!((k[0]["id"].as_str(), k[0]["object"].as_str()), (Some("c1"), Some("chat.completion.chunk")));
        assert_eq!(k[1]["choices"][0]["finish_reason"], "stop");
        assert_eq!(k[2]["usage"]["total_tokens"], 3);
        assert!(thanh_sse(b"khong phai json", true).is_none());
        // Lý do từ chối phải sang được phía khách xin stream.
        let raw = json!({"choices": [{"message": {"role": "assistant", "content": null, "refusal": "không làm được"},
            "finish_reason": "stop"}]}).to_string();
        let ds = thanh_sse(raw.as_bytes(), false).expect("sse");
        assert!(String::from_utf8_lossy(&ds[0]).contains("không làm được"));
    }
}
