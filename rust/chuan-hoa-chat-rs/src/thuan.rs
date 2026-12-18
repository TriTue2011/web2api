//! Thuần Rust của `chuan_hoa_chat.py`, dùng `serde_json` sau feature `json`.

use std::collections::BTreeSet;

use serde_json::{Map, Value};

fn is_truthy(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().is_some_and(|f| f != 0.0),
        Value::String(s) => !s.is_empty(),
        Value::Array(a) => !a.is_empty(),
        Value::Object(m) => !m.is_empty(),
    }
}

fn co_tool_calls(choice: &Map<String, Value>) -> bool {
    let msg = match choice.get("message") {
        Some(m) if is_truthy(m) => Some(m),
        _ => choice.get("delta"),
    };
    let Some(Value::Object(msg_map)) = msg else {
        return false;
    };
    matches!(msg_map.get("tool_calls"), Some(Value::Array(arr)) if !arr.is_empty())
}

fn index_hop_le(choice: &Map<String, Value>) -> Option<i64> {
    match choice.get("index") {
        None => Some(0_i64),
        Some(Value::Number(n)) => n.as_i64(),
        _ => None,
    }
}

fn is_py_ws(c: &u8) -> bool {
    matches!(c, b' ' | b'\t' | b'\r' | b'\n' | 11 | 12)
}

fn trim_bytes(mut b: &[u8]) -> &[u8] {
    while b.first().is_some_and(is_py_ws) {
        b = &b[1..];
    }
    while b.last().is_some_and(is_py_ws) {
        b = &b[..b.len() - 1];
    }
    b
}

/// Phản hồi chat KHÔNG stream có `tool_calls` mà `finish_reason` là `"stop"` hoặc thiếu/`null` → `"tool_calls"`.
pub fn chuan_hoa_chat_thuong(noi_dung: &[u8]) -> Vec<u8> {
    let Ok(mut val) = serde_json::from_slice::<Value>(noi_dung) else {
        return noi_dung.to_vec();
    };
    let Some(choices) = val.get_mut("choices").and_then(Value::as_array_mut) else {
        return noi_dung.to_vec();
    };
    let mut da_sua = false;
    for item in choices.iter_mut() {
        let Some(choice) = item.as_object_mut() else {
            continue;
        };
        let can_sua_reason = match choice.get("finish_reason") {
            None | Some(Value::Null) => true,
            Some(Value::String(s)) => s == "stop",
            _ => false,
        };
        if co_tool_calls(choice) && can_sua_reason {
            choice.insert(
                "finish_reason".to_owned(),
                Value::String("tool_calls".to_owned()),
            );
            da_sua = true;
        }
    }
    if da_sua {
        serde_json::to_vec(&val).unwrap_or_else(|_| noi_dung.to_vec())
    } else {
        noi_dung.to_vec()
    }
}

/// Chuẩn hoá một sự kiện SSE trọn vẹn: ghi nhận `index` có `tool_calls` vào `choices_co_tool`
/// và đổi `finish_reason == "stop"` thành `"tool_calls"` cho các `index` đó.
pub fn chuan_hoa_khuc_stream(su_kien: &[u8], choices_co_tool: &mut BTreeSet<i64>) -> Vec<u8> {
    if !su_kien.windows(5).any(|w| w == b"data:") {
        return su_kien.to_vec();
    }
    let mut da_sua_khuc = false;
    let mut output = Vec::with_capacity(su_kien.len());
    for (i, line) in su_kien.split(|b| *b == b'\n').enumerate() {
        if i > 0 {
            output.push(b'\n');
        }
        let stripped = trim_bytes(line);
        let mut value = if stripped.starts_with(b"data:") && trim_bytes(&stripped[5..]) != b"[DONE]"
        {
            serde_json::from_slice::<Value>(trim_bytes(&stripped[5..])).ok()
        } else {
            None
        };
        let mut da_sua_dong = false;
        if let Some(choices) = value
            .as_mut()
            .and_then(|v| v.get_mut("choices"))
            .and_then(Value::as_array_mut)
        {
            for item in choices.iter_mut() {
                let Some(choice) = item.as_object_mut() else {
                    continue;
                };
                let Some(idx) = index_hop_le(choice) else {
                    continue;
                };
                if co_tool_calls(choice) {
                    choices_co_tool.insert(idx);
                }
                if choice.get("finish_reason").and_then(Value::as_str) == Some("stop")
                    && choices_co_tool.contains(&idx)
                {
                    choice.insert(
                        "finish_reason".to_owned(),
                        Value::String("tool_calls".to_owned()),
                    );
                    da_sua_dong = true;
                }
            }
        }
        if da_sua_dong {
            da_sua_khuc = true;
            output.extend_from_slice(b"data: ");
            if let Some(bytes) = value.as_ref().and_then(|v| serde_json::to_vec(v).ok()) {
                output.extend_from_slice(&bytes);
            }
            let end = line
                .iter()
                .rposition(|c| !is_py_ws(c))
                .map_or(0_usize, |p| p + 1);
            output.extend_from_slice(&line[end..]);
        } else {
            output.extend_from_slice(line);
        }
    }
    if da_sua_khuc {
        output
    } else {
        su_kien.to_vec()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chat_thuong_sua_stop_va_null_giu_length() {
        let raw = br##"{"choices":[{"message":{"tool_calls":[{"id":"1"}]},"finish_reason":"stop"}]}"##;
        let out = chuan_hoa_chat_thuong(raw);
        let parsed: Value = serde_json::from_slice(&out).unwrap();
        assert_eq!(parsed["choices"][0]["finish_reason"], "tool_calls");

        let thieu = br##"{"choices":[{"delta":{"tool_calls":[{"id":"1"}]}}]}"##;
        let out_thieu = chuan_hoa_chat_thuong(thieu);
        let parsed_thieu: Value = serde_json::from_slice(&out_thieu).unwrap();
        assert_eq!(parsed_thieu["choices"][0]["finish_reason"], "tool_calls");

        let rong_msg =
            br##"{"choices":[{"message":{},"delta":{"tool_calls":[1]},"finish_reason":null}]}"##;
        let out_rong = chuan_hoa_chat_thuong(rong_msg);
        let parsed_rong: Value = serde_json::from_slice(&out_rong).unwrap();
        assert_eq!(parsed_rong["choices"][0]["finish_reason"], "tool_calls");

        let length =
            br##"{"choices":[{"message":{"tool_calls":[1]},"finish_reason":"length"}]}"##;
        assert_eq!(chuan_hoa_chat_thuong(length), length.as_slice());

        let khong_json = b"khong phai json";
        assert_eq!(chuan_hoa_chat_thuong(khong_json), khong_json.as_slice());
    }

    #[test]
    fn stream_cap_nhat_state_va_giu_crlf_va_done() {
        let mut state = BTreeSet::new();
        let no_data = b"event: ping\r\n\r\n";
        assert_eq!(chuan_hoa_khuc_stream(no_data, &mut state), no_data.as_slice());

        let tool_chunk = b"data: {\"choices\":[{\"delta\":{\"tool_calls\":[1]}}]}\r\n\r\n";
        assert_eq!(
            chuan_hoa_khuc_stream(tool_chunk, &mut state),
            tool_chunk.as_slice()
        );
        assert!(state.contains(&0));

        let done = b"data: [DONE]\r\n\r\n";
        assert_eq!(chuan_hoa_khuc_stream(done, &mut state), done.as_slice());

        let stop_chunk = b"data: {\"choices\":[{\"finish_reason\":\"stop\"}]}\r\n\r\n";
        let out = chuan_hoa_khuc_stream(stop_chunk, &mut state);
        assert!(out.starts_with(b"data: "));
        assert!(out.ends_with(b"\r\n\r\n"));
        let json_part = &out[6..out.len() - 4];
        let parsed: Value = serde_json::from_slice(json_part).unwrap();
        assert_eq!(parsed["choices"][0]["finish_reason"], "tool_calls");

        let other_idx = b"data: {\"choices\":[{\"index\":1,\"finish_reason\":\"stop\"}]}\r\n";
        assert_eq!(
            chuan_hoa_khuc_stream(other_idx, &mut state),
            other_idx.as_slice()
        );

        let bad_idx = b"data: {\"choices\":[{\"index\":true,\"delta\":{\"tool_calls\":[1]},\"finish_reason\":\"stop\"}]}\n";
        assert_eq!(
            chuan_hoa_khuc_stream(bad_idx, &mut state),
            bad_idx.as_slice()
        );
    }
}
