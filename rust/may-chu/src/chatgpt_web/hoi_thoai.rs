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
    /// Chỉ số (trường `c`) của tin trả lời: mẩu vá mang `c` thuộc đúng tin có chỉ số đó, mẩu không mang `c` thuộc tin mở gần nhất.
    c_tra_loi: Option<i64>,
    c_mo_gan: Option<i64>,
    /// Bản sao ẩn kênh `final` của từng khúc câu trả lời (chỉ số, chữ), theo thứ tự mở. Chỉ dùng khi luồng không phát ra chữ nào.
    ban_an: Vec<(Option<i64>, String)>,
    an_dang_mo: Option<usize>,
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
        let co_c = v["c"].as_i64();
        if let Some(tin) = [&v["message"], &v["v"]["message"]].into_iter().find(|m| m.is_object()) {
            self.c_mo_gan = co_c.or(self.c_mo_gan);
            self.nhan_tin(tin);
        } else if co_c.map_or(self.dang_nhan, |c| self.c_tra_loi == Some(c)) {
            va(&mut self.tho, v);
        } else if let Some(i) = co_c.map_or(self.an_dang_mo, |c| self.ban_an.iter().position(|(x, _)| *x == Some(c))) {
            va(&mut self.ban_an[i].1, v);
        }
        let sach = bo_dau_trich(&self.tho);
        // Chữ bị viết lại (vá «replace», tin mới thay tin cũ) thì không còn nối dài phần đã phát: không phát lặp, nhưng mốc phải
        // theo chữ mới — giữ mốc cũ thì mọi khúc sau đều bị bỏ, câu trả lời cụt mà vẫn báo «stop».
        let moi = sach.strip_prefix(self.da_phat.as_str()).filter(|m| !m.is_empty()).map(str::to_string);
        self.da_phat = sach;
        moi
    }

    fn nhan_tin(&mut self, tin: &Value) {
        let kenh = tin["channel"].as_str().unwrap_or("");
        let an = tin["metadata"]["is_visually_hidden_from_conversation"] == true;
        let cho_khach = tin["author"]["role"] == "assistant" && matches!(tin["recipient"].as_str(), None | Some("all")) && matches!(kenh, "" | "final");
        let ma = tin["id"].as_str();
        self.an_dang_mo = None;
        if cho_khach && an && kenh == "final" {
            // Bản sao ẩn của một khúc câu trả lời: chữ của nó cũng nằm trong tin trả lời hiển thị, nên chỉ giữ riêng để dự phòng.
            let chu = chu_cua(tin);
            let c = self.c_mo_gan;
            let i = match self.ban_an.iter().position(|(x, _)| c.is_some() && *x == c) {
                Some(i) => i,
                None => {
                    self.ban_an.push((c, String::new()));
                    self.ban_an.len() - 1
                }
            };
            if !chu.is_empty() {
                self.ban_an[i].1 = chu;
            }
            self.an_dang_mo = Some(i);
            self.dang_nhan = false;
            return;
        }
        let cho_khach = cho_khach && !an;
        // Tin của công cụ hay phần suy nghĩ cũng được vá bằng cùng khuôn mẩu: ngừng nhận tới khi có lại đúng tin trả lời.
        let khac = self.ma_tin.is_some() && ma.is_some() && self.ma_tin.as_deref() != ma;
        self.dang_nhan = cho_khach && !khac;
        if !self.dang_nhan {
            return;
        }
        if self.ma_tin.is_none() {
            self.ma_tin = ma.map(str::to_string);
            self.c_tra_loi = self.c_mo_gan;
        }
        let chu = chu_cua(tin);
        if !chu.is_empty() {
            self.tho = chu;
        }
    }

    /// Hết luồng: chưa phát ra chữ nào thì câu trả lời là các bản sao ẩn nối lại.
    pub(super) fn het(&mut self) -> Option<String> {
        if !self.da_phat.is_empty() {
            return None;
        }
        let chu = bo_dau_trich(&self.ban_an.drain(..).map(|(_, c)| c).collect::<String>());
        self.da_phat.clone_from(&chu);
        (!chu.is_empty()).then_some(chu)
    }
}

/// Chữ một tin mang theo khi được gửi nguyên tin.
fn chu_cua(tin: &Value) -> String {
    let nd = &tin["content"];
    let chu: String = nd["parts"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
    if chu.is_empty() { nd["text"].as_str().unwrap_or("").to_string() } else { chu }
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

const MO_BOC: &str = "<escape>";
const DONG_BOC: &str = "</escape>";

/// ChatGPT có lúc bọc NGUYÊN câu trả lời trong `<escape>…</escape>`: đo trên c2a 828 trong 1671 lượt nhìn ảnh qua ChatGPT Free,
/// lần nào cũng bọc trọn từ chữ đầu tới chữ cuối; bắt lại được với câu «Trả về đúng một khối JSON…». Khách gọi API nhận nguyên
/// thẻ thì đọc JSON hỏng. Chỉ gỡ cặp thẻ bọc trọn; thẻ ở giữa câu giữ nguyên. Đặt sau mọi đường (gọi thẳng, qua dịch vụ).
#[derive(Default)]
pub(super) struct BoBoc {
    tho: String,
    da_phat: usize,
    xong: bool,
}

impl BoBoc {
    /// Nhận một khúc chữ (`None` là hết luồng), trả phần phát được ngay. Phần có thể còn là thẻ thì giữ lại chờ khúc sau.
    pub(super) fn qua(&mut self, khuc: Option<&str>) -> Option<String> {
        if self.xong {
            return None;
        }
        match khuc {
            Some(k) => self.tho.push_str(k),
            None => self.xong = true,
        }
        // Chữ đã gỡ của các lần sau luôn nối dài chữ của lần trước, nên phần mới là phần đuôi.
        let sach = bo_boc(&self.tho, self.xong);
        let moi = sach.get(self.da_phat..).unwrap_or("").to_string();
        self.da_phat = sach.len();
        (!moi.is_empty()).then_some(moi)
    }

    pub(super) fn xong(&self) -> bool {
        self.xong
    }
}

/// `het`: luồng đã hết. Chưa hết thì giữ lại phần đầu có thể là thẻ mở, và phần đuôi có thể là thẻ đóng.
fn bo_boc(chu: &str, het: bool) -> String {
    if !het && MO_BOC.starts_with(chu) {
        return String::new();
    }
    let Some(trong) = chu.strip_prefix(MO_BOC) else { return chu.to_string() };
    if het {
        return trong.strip_suffix(DONG_BOC).unwrap_or(trong).to_string();
    }
    let giu = (1..=DONG_BOC.len().min(trong.len()))
        .rev()
        .find(|&n| trong.is_char_boundary(trong.len() - n) && DONG_BOC.starts_with(&trong[trong.len() - n..]))
        .unwrap_or(0);
    trong[..trong.len() - giu].to_string()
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

    /// Chữ bị viết lại (vá «replace») không còn nối dài phần đã phát: không phát lặp, và các khúc SAU vẫn phải được phát.
    #[test]
    fn chu_bi_viet_lai_thi_cac_khuc_sau_van_phat() {
        let (ra, _) = chay(&[
            json!({"v": {"message": {"id": "a", "author": {"role": "assistant"}, "recipient": "all", "channel": "final", "content": {"parts": [""]}}}}),
            json!({"p": "/message/content/parts/0", "o": "append", "v": "Xin chào"}),
            json!({"p": "/message/content/parts/0", "o": "replace", "v": "Chào anh"}),
            json!({"p": "/message/content/parts/0", "o": "append", "v": ", đèn đã bật"}),
        ]);
        assert_eq!(ra, ["Xin chào", ", đèn đã bật"]);
    }

    fn tin_final(ma: &str, an: bool, chu: &str, c: i64) -> Value {
        json!({"v": {"message": {"id": ma, "author": {"role": "assistant"}, "channel": "final", "recipient": "all",
            "metadata": {"is_visually_hidden_from_conversation": an}, "status": "in_progress", "content": {"content_type": "text", "parts": [chu]}}}, "c": c})
    }

    /// Tin trả lời hiển thị (c=11) chảy song song với các bản sao ẩn của từng khúc (c=10, rồi c=15 sau lượt gọi công cụ).
    /// Chỉ chữ của tin hiển thị được phát, đúng một lần.
    #[test]
    fn bo_ban_sao_an_cua_cau_tra_loi() {
        let (ra, _) = chay(&[
            tin_final("an-1", true, "#", 10),
            tin_final("tra-loi", false, "#", 11),
            json!({"p": "/message/content/parts/0", "o": "append", "v": " một", "c": 10}),
            json!({"p": "", "o": "patch", "v": [{"p": "/message/update_time", "o": "replace", "v": 1}, {"p": "/message/content/parts/0", "o": "append", "v": " một"}]}),
            json!({"v": {"message": {"id": "goi", "author": {"role": "assistant"}, "channel": "commentary", "recipient": "tool.x", "content": {"content_type": "code", "text": ""}}}, "c": 12, "o": "add", "p": ""}),
            json!({"p": "/message/content/text", "o": "append", "v": "{\"n\":1}"}),
            json!({"v": [{"p": "/message/status", "o": "replace", "v": "finished_successfully"}, {"p": "/message/end_turn", "o": "replace", "v": false}], "c": 11}),
            json!({"v": {"message": {"id": "cong-cu", "author": {"role": "tool"}, "channel": "commentary", "recipient": "all", "content": {"content_type": "multimodal_text", "parts": []}}}, "c": 13, "o": "add", "p": ""}),
            json!({"v": {"message": {"id": "tom-tat", "author": {"role": "assistant"}, "recipient": "all", "status": "finished_successfully", "content": {"content_type": "reasoning_recap", "content": "Đã nghĩ"}}}, "c": 14}),
            tin_final("an-2", true, "##", 15),
            json!({"o": "patch", "v": [{"p": "/message/metadata/streaming_parent_id", "o": "replace", "v": "an-1"}], "c": 12}),
            json!({"v": [{"p": "/message/content/parts/0", "o": "append", "v": "##"}], "c": 11}),
            json!({"p": "/message/content/parts/0", "o": "append", "v": " hai", "c": 15}),
            json!({"p": "/message/content/parts/0", "o": "append", "v": " hai", "c": 11}),
        ]);
        assert_eq!(ra.concat(), "# một## hai");
    }

    /// Gỡ lớp bọc escape trọn câu dù thẻ bị chẻ ra nhiều khúc; thẻ ở giữa câu, câu không bọc thì giữ nguyên.
    #[test]
    fn go_lop_boc_escape_tron_cau() {
        let chay = |khuc: &[&str]| {
            let mut b = BoBoc::default();
            let mut ra: Vec<String> = khuc.iter().filter_map(|k| b.qua(Some(k))).collect();
            ra.extend(b.qua(None));
            assert_eq!(b.qua(None), None);
            ra.concat()
        };
        assert_eq!(chay(&["<esc", "ape>{\"co_nguoi\"", ": true}</esc", "ape>"]), "{\"co_nguoi\": true}");
        assert_eq!(chay(&["<escape>{\"a\": 1}</escape>"]), "{\"a\": 1}");
        assert_eq!(chay(&["Dùng thẻ <escape>x</escape> nhé"]), "Dùng thẻ <escape>x</escape> nhé");
        assert_eq!(chay(&["<b>đậm</b>"]), "<b>đậm</b>");
        assert_eq!(chay(&["<escape>a</escape> và b"]), "a</escape> và b");
        assert_eq!(chay(&["<escape>chưa đóng </esc"]), "chưa đóng </esc");
        assert_eq!(chay(&["<", "esc"]), "<esc");
        assert_eq!(chay(&["Tiếng Việt có dấu ở cuối ể"]), "Tiếng Việt có dấu ở cuối ể");
    }

    /// Chỉ có bản sao ẩn thì chữ của chúng vẫn là câu trả lời, phát ra khi hết luồng.
    #[test]
    fn chi_co_ban_sao_an_thi_dung_chung_khi_het_luong() {
        let (ra, mut d) = chay(&[
            tin_final("an-1", true, "a", 3),
            json!({"p": "/message/content/parts/0", "o": "append", "v": "b", "c": 3}),
            tin_final("an-2", true, "c", 4),
            json!({"v": "d"}),
        ]);
        assert!(ra.is_empty());
        assert_eq!(d.het().as_deref(), Some("abcd"));
        assert_eq!(d.het(), None);
        let (ra, mut d) = chay(&[tin_final("an", true, "x", 1), tin_final("tra-loi", false, "y", 2)]);
        assert_eq!((ra.concat(), d.het()), ("y".to_string(), None));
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
