//! Đổi tin nhắn chuẩn OpenAI sang khuôn của chatgpt.com, và đọc luồng trả lời thành chữ.

use serde_json::{Value, json};

use super::uuid;
use crate::tin_chat::Tin;

/// Tệp đã tải lên chatgpt.com.
pub(super) struct TepDaTai {
    pub ma: String,
    pub kieu: &'static str,
    pub co: usize,
    pub rong: u32,
    pub cao: u32,
}

/// `goi_y` là việc nhờ thêm của lượt này (`search`, `picture_v2`).
pub(super) fn than_gui(tin: &[Tin], tep: &[TepDaTai], model: &str, suy_nghi: Option<&str>, goi_y: &[&str], luc: f64) -> Value {
    let cuoi = tin.len().saturating_sub(1);
    let ds: Vec<Value> = tin.iter().enumerate().map(|(i, t)| mot_tin(t, tep, if i == cuoi { goi_y } else { &[] }, luc)).collect();
    let mut than = json!({
        "action": "next", "messages": ds, "model": model, "parent_message_id": "client-created-root",
        "timezone": "Asia/Ho_Chi_Minh", "timezone_offset_min": -420, "supported_encodings": ["v1"],
        // Trò chuyện tạm: không lẫn vào lịch sử của chủ tài khoản. Ảnh phải đọc lại từ hội thoại nên để hội thoại thường.
        "history_and_training_disabled": !goi_y.contains(&"picture_v2"),
    });
    if let Some(s) = suy_nghi {
        // Tên mức của OpenAI API đổi sang hai mức chatgpt.com cho chọn.
        than["thinking_effort"] = json!(if matches!(s, "high" | "xhigh" | "extended") { "extended" } else { "standard" });
    }
    if !goi_y.is_empty() {
        than["system_hints"] = json!(goi_y);
    }
    if goi_y.contains(&"search") {
        than["force_use_search"] = json!(true);
    }
    than
}

fn mot_tin(t: &Tin, tep: &[TepDaTai], goi_y: &[&str], luc: f64) -> Value {
    let anh: Vec<&TepDaTai> = t.anh.iter().filter_map(|i| tep.get(*i)).collect();
    let mut phan: Vec<Value> = anh
        .iter()
        .map(|a| json!({"content_type": "image_asset_pointer", "asset_pointer": format!("sediment://{}", a.ma), "width": a.rong, "height": a.cao, "size_bytes": a.co}))
        .collect();
    if !t.chu.is_empty() || phan.is_empty() {
        phan.push(json!(t.chu));
    }
    let mut them = json!({});
    if !anh.is_empty() {
        them["attachments"] = anh.iter().map(|a| json!({"id": a.ma, "name": "image", "size": a.co, "width": a.rong, "height": a.cao, "mime_type": a.kieu, "source": "local"})).collect();
    }
    if !goi_y.is_empty() {
        them["system_hints"] = json!(goi_y);
    }
    json!({
        "id": uuid(), "author": {"role": t.vai}, "create_time": luc, "metadata": them,
        "content": {"content_type": if anh.is_empty() { "text" } else { "multimodal_text" }, "parts": phan},
    })
}

/// Trạng thái một câu trả lời: nguồn gửi cả tin, rồi gửi từng mẩu vá vào tin đó.
#[derive(Default)]
pub(super) struct Doc {
    pub hoi_thoai: Option<String>,
    ma_tin: Option<String>,
    dang_nhan: bool,
    tho: String,
    da_phat: String,
    pub loi: Option<String>,
}

impl Doc {
    /// Nhận một sự kiện, trả phần chữ mới.
    pub(super) fn nap(&mut self, v: &Value) -> Option<String> {
        if let Some(e) = v.get("error").filter(|e| !e.is_null()) {
            self.loi = Some(e["message"].as_str().or(e.as_str()).unwrap_or("nguồn báo lỗi").chars().take(300).collect());
        }
        for x in [v, &v["v"]] {
            if let Some(id) = x["conversation_id"].as_str() {
                self.hoi_thoai = Some(id.to_string());
            }
        }
        if let Some(tin) = [&v["message"], &v["v"]["message"]].into_iter().find(|m| m.is_object()) {
            self.nhan_tin(tin);
        } else if self.dang_nhan {
            va(&mut self.tho, v);
        }
        let sach = bo_dau_trich(&self.tho);
        let moi = sach.strip_prefix(self.da_phat.as_str())?;
        let moi = (!moi.is_empty()).then(|| moi.to_string());
        self.da_phat = sach;
        moi
    }

    fn nhan_tin(&mut self, tin: &Value) {
        let kenh = tin["channel"].as_str().unwrap_or("");
        let an = tin["metadata"]["is_visually_hidden_from_conversation"] == true && kenh != "final";
        let cho_khach = tin["author"]["role"] == "assistant" && !an && matches!(tin["recipient"].as_str(), None | Some("all")) && matches!(kenh, "" | "final");
        let ma = tin["id"].as_str();
        // Tin của công cụ hay phần suy nghĩ cũng được vá bằng cùng khuôn mẩu: ngừng nhận tới khi có lại đúng tin trả lời.
        let khac = self.ma_tin.is_some() && ma.is_some() && self.ma_tin.as_deref() != ma;
        self.dang_nhan = cho_khach && !khac;
        if !self.dang_nhan {
            return;
        }
        if self.ma_tin.is_none() {
            self.ma_tin = ma.map(str::to_string);
        }
        let nd = &tin["content"];
        let chu: String = nd["parts"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
        let chu = if chu.is_empty() { nd["text"].as_str().unwrap_or("").to_string() } else { chu };
        if !chu.is_empty() {
            self.tho = chu;
        }
    }
}

/// Áp một mẩu vá: nối vào cuối, thay cả đoạn, hoặc một danh sách mẩu.
fn va(chu: &mut String, v: &Value) {
    match (&v["v"], v["p"].as_str()) {
        (Value::Array(ds), _) => ds.iter().for_each(|x| va(chu, x)),
        (Value::String(s), Some("/message/content/parts/0")) if v["o"] == "replace" => chu.clone_from(s),
        (Value::String(s), None | Some("/message/content/parts/0")) => chu.push_str(s),
        _ => {}
    }
}

/// Bỏ dấu trích nguồn nội bộ (U+E200 … U+E201). Dấu chưa đóng thì giữ lại từ đó, chờ phần sau.
fn bo_dau_trich(chu: &str) -> String {
    let mut ra = String::with_capacity(chu.len());
    let mut con = chu;
    while let Some((truoc, sau)) = con.split_once('\u{e200}') {
        ra.push_str(truoc);
        match sau.split_once('\u{e201}') {
            Some((_, het)) => con = het,
            None => return ra,
        }
    }
    ra + con
}

/// Mã tệp ảnh do công cụ vẽ trả về trong một hội thoại.
pub(super) fn anh_da_ve(hoi_thoai: &Value) -> Vec<String> {
    let nut = hoi_thoai["mapping"].as_object().into_iter().flat_map(|m| m.values()).map(|n| &n["message"]);
    let mut ra: Vec<String> = Vec::new();
    for tin in nut.chain(hoi_thoai["messages"].as_array().into_iter().flatten()) {
        for p in tin["content"]["parts"].as_array().into_iter().flatten() {
            let ma = p["asset_pointer"].as_str().and_then(|a| a.strip_prefix("sediment://").or_else(|| a.strip_prefix("file-service://")));
            if let Some(ma) = ma.filter(|_| p["metadata"]["generation"].is_object())
                && !ra.iter().any(|r| r == ma)
            {
                ra.push(ma.to_string());
            }
        }
    }
    ra
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chay(ds: &[Value]) -> (Vec<String>, Doc) {
        let mut d = Doc::default();
        let ra = ds.iter().filter_map(|v| d.nap(v)).collect();
        (ra, d)
    }

    #[test]
    fn doc_tin_roi_cac_mau_va_va_bo_phan_khong_phai_tra_loi() {
        let (ra, d) = chay(&[
            json!({"v": {"message": {"id": "u", "author": {"role": "user"}, "content": {"parts": ["câu hỏi"]}}, "conversation_id": "c1"}}),
            json!({"v": "bỏ"}),
            json!({"v": {"message": {"id": "n", "author": {"role": "assistant"}, "channel": "analysis", "content": {"parts": [""]}}}}),
            json!({"v": "nghĩ thầm"}),
            json!({"v": {"message": {"id": "a", "author": {"role": "assistant"}, "recipient": "all", "channel": "final", "content": {"parts": [""]}}}}),
            json!({"p": "/message/content/parts/0", "o": "append", "v": "Xin "}),
            json!({"v": "chào\u{e200}cite\u{e202}tur"}),
            json!({"p": "", "o": "patch", "v": [{"p": "/message/content/parts/0", "o": "append", "v": "n0\u{e201} anh"}, {"p": "/message/status", "o": "replace", "v": "finished_successfully"}]}),
        ]);
        assert_eq!(ra, ["Xin ", "chào", " anh"]);
        assert_eq!((d.hoi_thoai.as_deref(), d.loi), (Some("c1"), None));
        assert_eq!(chay(&[json!({"error": {"message": "quá tải"}})]).1.loi.as_deref(), Some("quá tải"));
    }

    #[test]
    fn than_gui_kem_anh_va_goi_y() {
        let tep = [TepDaTai { ma: "file_1".into(), kieu: "image/png", co: 9, rong: 2, cao: 3 }];
        let tin = [Tin { vai: "system", chu: "ngắn".into(), anh: vec![] }, Tin { vai: "user", chu: "gì đây".into(), anh: vec![0] }];
        let v = than_gui(&tin, &tep, "auto", Some("high"), &["search"], 1.0);
        assert_eq!((&v["history_and_training_disabled"], &v["force_use_search"], &v["thinking_effort"]), (&json!(true), &json!(true), &json!("extended")));
        assert_eq!(v["messages"][0]["content"], json!({"content_type": "text", "parts": ["ngắn"]}));
        assert_eq!(v["messages"][1]["content"]["parts"][0]["asset_pointer"], json!("sediment://file_1"));
        assert_eq!((&v["messages"][1]["content"]["parts"][1], &v["messages"][1]["metadata"]["system_hints"]), (&json!("gì đây"), &json!(["search"])));
        let anh = json!({"mapping": {"a": {"message": {"content": {"parts": [{"asset_pointer": "sediment://file_2", "metadata": {"generation": {}}}, {"asset_pointer": "sediment://file_1"}]}}}}});
        assert_eq!(anh_da_ve(&anh), ["file_2"]);
    }
}
