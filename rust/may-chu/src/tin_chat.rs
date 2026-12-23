//! Đọc «messages» chuẩn OpenAI cho các trang chat: chữ theo vai, ảnh tách riêng.

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as B64;
use serde_json::Value;

use crate::anh_ai::yeu_cau::{AnhVao, kieu_anh};
use crate::loi::LoiApi;

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Tin {
    /// `system`, `user` hoặc `assistant`.
    pub vai: &'static str,
    pub chu: String,
    /// Chỉ số trong danh sách ảnh trả kèm.
    pub anh: Vec<usize>,
}

fn sai(ten: &str, tin: &str) -> LoiApi {
    LoiApi::new(400, format!("{ten}: {tin}"), Some("invalid_request_error"), Some("invalid_request"))
}

fn doc_anh(url: &str) -> Option<AnhVao> {
    let (dau, b64) = url.strip_prefix("data:")?.split_once(',')?;
    dau.strip_suffix(";base64")?;
    let du_lieu = B64.decode(b64).ok()?;
    Some(AnhVao { kieu: kieu_anh(&du_lieu)?, du_lieu })
}

/// Đọc mọi tin; tin rỗng thì bỏ. Trang chat không chạy được công cụ của bên gọi nên có «tools» là báo lỗi.
pub(crate) fn doc(than: &Value, ten: &str) -> Result<(Vec<Tin>, Vec<AnhVao>), LoiApi> {
    if than["tools"].as_array().is_some_and(|a| !a.is_empty()) {
        return Err(LoiApi::new(501, format!("{ten} chưa gọi được công cụ («tools»)."), Some("api_error"), Some("capability_not_supported")));
    }
    let (mut tin, mut anh) = (Vec::new(), Vec::new());
    for t in than["messages"].as_array().filter(|a| !a.is_empty()).ok_or_else(|| sai(ten, "thiếu «messages»"))? {
        let vai = match t["role"].as_str() {
            Some("system" | "developer") => "system",
            Some("user") => "user",
            Some("assistant") => "assistant",
            _ => return Err(sai(ten, "«role» phải là system, developer, user hoặc assistant")),
        };
        let mut m = Tin { vai, chu: String::new(), anh: Vec::new() };
        match &t["content"] {
            Value::Null => {}
            Value::String(s) => m.chu.clone_from(s),
            Value::Array(ds) => {
                let mut chu = Vec::new();
                for p in ds {
                    match p["type"].as_str() {
                        Some("text") => chu.extend(p["text"].as_str()),
                        Some("refusal") => chu.extend(p["refusal"].as_str()),
                        Some("image_url") => {
                            let a = p["image_url"]["url"].as_str().and_then(doc_anh);
                            anh.push(a.ok_or_else(|| sai(ten, "ảnh phải là PNG, JPEG, GIF hoặc WebP ở dạng «data:image/…;base64,…»"))?);
                            m.anh.push(anh.len() - 1);
                        }
                        k => return Err(sai(ten, &format!("chưa nhận phần «{}»", k.unwrap_or("không rõ loại").chars().take(40).collect::<String>()))),
                    }
                }
                m.chu = chu.join("\n");
            }
            _ => return Err(sai(ten, "«content» phải là chuỗi hoặc danh sách")),
        }
        if !m.chu.trim().is_empty() || !m.anh.is_empty() {
            tin.push(m);
        }
    }
    if tin.is_empty() { Err(sai(ten, "«messages» không có nội dung")) } else { Ok((tin, anh)) }
}

/// Gộp cả cuộc trò chuyện thành một lời nhắn có ghi vai, cho trang mà mỗi lượt là một hội thoại mới.
pub(crate) fn gop(tin: &[Tin]) -> String {
    let co: Vec<&Tin> = tin.iter().filter(|t| !t.chu.trim().is_empty()).collect();
    if let [mot] = co.as_slice()
        && mot.vai == "user"
    {
        return mot.chu.clone();
    }
    let ten = |v: &str| match v {
        "system" => "System",
        "user" => "User",
        _ => "Assistant",
    };
    co.iter().map(|t| format!("{}: {}", ten(t.vai), t.chu)).collect::<Vec<_>>().join("\n\n")
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn tach_anh_khoi_chu_va_gop_theo_vai() {
        let png = format!("data:image/png;base64,{}", B64.encode([0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a, 1]));
        let than = json!({"messages": [
            {"role": "developer", "content": "ngắn"}, {"role": "assistant", "content": " "},
            {"role": "user", "content": [{"type": "text", "text": "gì"}, {"type": "image_url", "image_url": {"url": png}}, {"type": "text", "text": "đây"}]},
        ]});
        let (tin, anh) = doc(&than, "X").expect("đọc");
        assert_eq!((tin.len(), tin[1].anh.as_slice(), anh[0].kieu), (2, &[0_usize][..], "image/png"));
        assert_eq!(gop(&tin), "System: ngắn\n\nUser: gì\nđây");
        assert_eq!(gop(&tin[1..]), "gì\nđây");
        for xau in [
            json!({"messages": []}), json!({"messages": [{"role": "user", "content": " "}]}), json!({"messages": [{"role": "tool", "content": "a"}]}),
            json!({"messages": [{"role": "user", "content": [{"type": "image_url", "image_url": {"url": "https://x/a.png"}}]}]}),
            json!({"messages": [{"role": "user", "content": [{"type": "file", "file": {}}]}]}),
            json!({"messages": [{"role": "user", "content": "a"}], "tools": [{}]}),
        ] {
            assert!(doc(&xau, "X").is_err(), "{xau}");
        }
    }
}
