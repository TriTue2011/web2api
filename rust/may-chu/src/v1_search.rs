//! `POST /v1/search`: hỏi một câu, nhận câu trả lời đã tra web kèm danh sách nguồn.
//!
//! Vào `{"prompt", "model"?}`, ra `{"answer", "sources": [{"title", "url"}], "model"}`. Không nêu `model` thì w2a lần lượt thử các
//! nhà cung cấp tra được web. Nguồn chỉ lấy từ thứ nhà cung cấp dẫn trong lượt đó; không có thì danh sách rỗng, không tự thêm.

use axum::extract::{Request, State};
use axum::response::{IntoResponse, Json, Response};
use serde_json::{Value, json};

use crate::AppState;
use crate::loi::LoiApi;
use crate::nha_cung_cap::PhanHoiChat;
use crate::rieng_tu;
use crate::tuyen::{YeuCauJson, doc_yeu_cau_json};
use crate::v1_khac::chon_va_kiem;

const DUONG: &str = "/v1/search";
const TRAN_HOI: usize = 20_000;

pub async fn v1_search(State(state): State<AppState>, req: Request) -> Response {
    chay(&state, req).await.map_or_else(LoiApi::into_response, |v| Json(v).into_response())
}

fn sai(tin: &str, code: &'static str) -> LoiApi {
    LoiApi::new(400, tin.to_string(), Some("invalid_request_error"), Some(code))
}

async fn chay(state: &AppState, req: Request) -> Result<Value, LoiApi> {
    let YeuCauJson { danh_tinh, giu: _giu, snap, than, .. } = doc_yeu_cau_json(state, req, DUONG, &["chat"]).await?;
    let hoi = than["prompt"].as_str().map(str::trim).filter(|p| !p.is_empty()).ok_or_else(|| sai("Thiếu «prompt».", "missing_prompt"))?;
    if hoi.chars().count() > TRAN_HOI {
        return Err(sai("«prompt» quá dài.", "prompt_too_long"));
    }
    let neu = than["model"].as_str().filter(|m| !matches!(*m, "" | "auto"));
    let ds: Vec<String> = match neu {
        Some(m) => vec![m.to_string()],
        None => {
            let mut co: Vec<_> = state.nha_cung_cap.tat_ca().into_iter().filter(|n| n.tim_web() && n.dang_dung()).collect();
            // Nơi còn tài khoản rảnh đứng trước.
            co.sort_by_key(|n| !n.con_tra_loi());
            co.iter().filter_map(|n| n.danh_sach_models().into_iter().find(|m| m.kha_nang.iter().any(|k| k == "chat")).map(|m| m.id)).collect()
        }
    };
    let mut loi = LoiApi::new(503, "Chưa có nhà cung cấp nào tra được web. Hãy thêm tài khoản Gemini, Meta AI, Claude hoặc Muse.".to_string(), Some("api_error"), Some("no_account_available"));
    for model in ds {
        let (id, _) = match chon_va_kiem(&danh_tinh, &snap, "chat", "tìm web", DUONG, Some(&model)) {
            Ok(v) => v,
            Err(e) if neu.is_some() => return Err(e),
            Err(e) => {
                loi = e;
                continue;
            }
        };
        if !state.nha_cung_cap.tim(&id).is_some_and(|n| n.tim_web()) {
            return Err(sai("Model này không tra web được. Hãy bỏ trống «model» hoặc chọn Gemini, Meta AI, Claude, Muse.", "capability_not_supported"));
        }
        let Some(ncc) = rieng_tu::cong_ra(state, &id) else { continue };
        let than = json!({"model": model, "web_search_options": {}, "messages": [
            {"role": "system", "content": "Search the web before answering. Answer in the language of the question. Cite every source you used as a Markdown link with its full URL. If the web gives no answer, say so; never invent a source."},
            {"role": "user", "content": hoi}]});
        match ncc.chat(&than, false).await {
            Ok(PhanHoiChat::Json(raw)) => {
                let v: Value = serde_json::from_slice(&raw).unwrap_or(Value::Null);
                let tin = &v["choices"][0]["message"];
                if let Some(chu) = tin["content"].as_str().filter(|c| !c.trim().is_empty()) {
                    return Ok(json!({"object": "search.result", "model": model, "answer": chu, "sources": nguon(chu, &tin["annotations"])}));
                }
                loi = LoiApi::new(502, "Nhà cung cấp không trả lời.".to_string(), Some("api_error"), Some("upstream_error"));
            }
            Ok(PhanHoiChat::Sse(_)) => loi = LoiApi::new(502, "Nhà cung cấp trả sai dạng.".to_string(), Some("api_error"), Some("upstream_shape_changed")),
            Err(e) => loi = e,
        }
    }
    Err(loi)
}

/// Nguồn từ `annotations`, rồi các đường dẫn nằm trong câu trả lời; mỗi địa chỉ một lần.
fn nguon(chu: &str, chu_thich: &Value) -> Vec<Value> {
    let mut ra: Vec<Value> = Vec::new();
    let mut them = |url: &str, ten: &str| {
        if reqwest::Url::parse(url).is_ok_and(|u| matches!(u.scheme(), "http" | "https") && u.host_str().is_some_and(|h| h.contains('.'))) && !ra.iter().any(|n| n["url"] == url) {
            ra.push(json!({"title": ten.trim(), "url": url}));
        }
    };
    for c in chu_thich.as_array().into_iter().flatten() {
        let c = &c["url_citation"];
        them(c["url"].as_str().unwrap_or(""), c["title"].as_str().unwrap_or(""));
    }
    for (i, _) in chu.match_indices("http") {
        let url = chu[i..].split(|c: char| c.is_whitespace() || matches!(c, '<' | '>' | '"' | ']' | '[' | '`')).next().unwrap_or("");
        // Dấu ngoặc chỉ thuộc địa chỉ khi nó được mở ngay trong địa chỉ.
        let mut mo = 0_i32;
        let het = url.char_indices().find(|(_, c)| {
            mo += i32::from(*c == '(') - i32::from(*c == ')');
            mo < 0
        });
        let url = het.map_or(url, |(j, _)| &url[..j]).trim_end_matches(['.', ',', ';', ':', '!', '?', '*', '_']);
        let ten = chu[..i].strip_suffix("](").and_then(|t| t.rsplit_once('[')).map_or("", |t| t.1);
        them(url, ten);
    }
    ra
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nguon_tu_chu_thich_va_duong_dan_trong_cau_khong_lap() {
        let ct = json!([{"type": "url_citation", "url_citation": {"url": "https://a.vn/1", "title": "Báo A"}}]);
        let chu = "Theo [Báo A](https://a.vn/1) và [Wiki](https://vi.wikipedia.org/wiki/V_(phim)), xem (https://b.vn/x?y=1). Còn https://c.vn/z, [http hỏng](http://).";
        assert_eq!(
            nguon(chu, &ct),
            [
                json!({"title": "Báo A", "url": "https://a.vn/1"}), json!({"title": "Wiki", "url": "https://vi.wikipedia.org/wiki/V_(phim)"}),
                json!({"title": "", "url": "https://b.vn/x?y=1"}), json!({"title": "", "url": "https://c.vn/z"}),
            ]
        );
    }
}
