//! Đọc «messages» chuẩn OpenAI cho các trang chat: chữ theo vai, ảnh tách riêng.

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as B64;
use serde_json::{Value, json};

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
                        Some("text") => chu.push(p["text"].as_str().ok_or_else(|| sai(ten, "phần «text» phải có «text» là chuỗi"))?),
                        Some("refusal") => chu.push(p["refusal"].as_str().ok_or_else(|| sai(ten, "phần «refusal» phải có «refusal» là chuỗi"))?),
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

/// Ghép mọi tin hệ thống không nằm ở đầu cuộc trò chuyện vào tin người dùng ngay sau nó, trả về số tin đã ghép.
///
/// Khuôn trò chuyện của model mở thường chỉ đọc tin hệ thống ở đầu, tin chen giữa bị bỏ mà không báo (Qwen 3.6, đo 28/12/2026: Studio
/// gửi giờ thật ngay trước câu hỏi, model không thấy nên bịa giờ). Không dồn lên đầu: lời dặn đổi theo từng lượt sẽ phá bộ nhớ đệm
/// của cả cuộc trò chuyện. Không có tin người dùng nào phía sau thì tin hệ thống thành một tin người dùng ở đúng chỗ đó.
pub(crate) fn gop_loi_dan_giua_chung(than: &mut Value) -> usize {
    let Some(tin) = than.get_mut("messages").and_then(Value::as_array_mut) else { return 0 };
    let la_he_thong = |t: &Value| matches!(t["role"].as_str(), Some("system" | "developer"));
    let dau = tin.iter().take_while(|t| la_he_thong(t)).count();
    let (mut gop, mut cho) = (0, String::new());
    for mut t in tin.split_off(dau) {
        if la_he_thong(&t) {
            let chu = match &t["content"] {
                Value::Array(ds) => ds.iter().filter_map(|p| p["text"].as_str()).collect::<Vec<_>>().join("\n"),
                c => c.as_str().unwrap_or_default().to_string(),
            };
            cho.push_str(&format!("[Lời dặn hệ thống]\n{chu}\n[Hết lời dặn]\n\n"));
            gop += 1;
            continue;
        }
        if t["role"] == "user" && !cho.is_empty() {
            let dan = std::mem::take(&mut cho);
            match &mut t["content"] {
                Value::Array(ds) => ds.insert(0, json!({"type": "text", "text": dan.trim_end()})),
                Value::String(s) => s.insert_str(0, &dan),
                khac => *khac = json!(dan.trim_end()),
            }
        }
        tin.push(t);
    }
    if !cho.is_empty() {
        tin.push(json!({"role": "user", "content": cho.trim_end()}));
    }
    gop
}

/// Đưa lời dặn đứng SAU ảnh lên TRƯỚC ảnh, trong từng tin `user` dạng danh sách phần, cho nút AI local.
///
/// Đo 24/12/2026 trên Qwen3.6-35B-A3B qua llama.cpp với ảnh camera thật: lời dặn lọc NGẮN đặt sau ảnh bị bỏ qua
/// (6/6, mô hình viết bài thay vì trả JSON), đặt trước ảnh thì đúng (4/4); lời dặn dài có cấu trúc đúng ở cả hai thứ
/// tự (4/4, kể cả xen kẽ) nên việc đưa lên trước không làm hỏng ca đang đúng. Chỉ sắp tin dạng «toàn ảnh rồi tới
/// chữ»; có chữ trước hay xen giữa các ảnh (nhãn khung, «ảnh trên…») thì giữ nguyên. Hình dạng lạ thì bỏ qua, không
/// bao giờ báo lỗi.
/// Trả về số tin đã sắp lại.
pub(crate) fn sap_loi_dan_truoc_anh(than: &mut Value) -> usize {
    let la_anh = |p: &Value| matches!(p.get("type").and_then(Value::as_str), Some("image_url" | "input_image"));
    let la_chu = |p: &Value| p.get("type").and_then(Value::as_str) == Some("text");
    let Some(ds) = than.get_mut("messages").and_then(Value::as_array_mut) else {
        return 0;
    };
    let mut dem = 0;
    for tin in ds.iter_mut() {
        if tin.get("role").and_then(Value::as_str) != Some("user") {
            continue;
        }
        let Some(phan) = tin.get_mut("content").and_then(Value::as_array_mut) else {
            continue;
        };
        let Some(anh_cuoi) = phan.iter().rposition(la_anh) else {
            continue;
        };
        // Chỉ dạng «toàn ảnh rồi tới chữ» (như HA gửi): có chữ trước hoặc xen giữa các ảnh thì chữ cuối có thể đang
        // nói về ảnh ngay trên nó («ảnh trên…»), đưa lên đầu là đổi nghĩa — giữ nguyên.
        let (dau, duoi) = phan.split_at(anh_cuoi + 1);
        if duoi.is_empty() || !duoi.iter().all(la_chu) || !dau.iter().all(la_anh) {
            continue;
        }
        let khoi: Vec<Value> = phan.drain(anh_cuoi + 1..).collect();
        phan.splice(0..0, khoi);
        dem += 1;
    }
    dem
}

#[cfg(test)]
mod tests {

    use super::*;

    fn anh(n: u8) -> Value {
        json!({"type": "image_url", "image_url": {"url": format!("data:image/jpeg;base64,{n}")}})
    }
    fn chu(t: &str) -> Value {
        json!({"type": "text", "text": t})
    }

    #[test]
    fn loi_dan_giua_chung_toi_tin_nguoi_dung_ke_sau() {
        let mut than = json!({"messages": [
            {"role": "system", "content": "A"}, {"role": "system", "content": "B"},
            {"role": "user", "content": "chào"}, {"role": "assistant", "content": "vâng"},
            {"role": "system", "content": "giờ là 08:23"}, {"role": "developer", "content": [{"type": "text", "text": "đáp ngắn"}]},
            {"role": "user", "content": "mấy giờ rồi"}
        ]});
        assert_eq!(gop_loi_dan_giua_chung(&mut than), 2);
        let t = than["messages"].as_array().expect("tin");
        assert_eq!(t.iter().map(|t| t["role"].as_str().expect("vai")).collect::<Vec<_>>(), ["system", "system", "user", "assistant", "user"]);
        assert_eq!(t[2]["content"], "chào");
        assert_eq!(t[4]["content"], "[Lời dặn hệ thống]\ngiờ là 08:23\n[Hết lời dặn]\n\n[Lời dặn hệ thống]\nđáp ngắn\n[Hết lời dặn]\n\nmấy giờ rồi");
        assert_eq!(gop_loi_dan_giua_chung(&mut than), 0, "làm lại không đổi gì");
    }

    #[test]
    fn loi_dan_giua_chung_voi_anh_va_o_cuoi() {
        let anh = json!({"type": "image_url", "image_url": {"url": "data:image/png;base64,AA=="}});
        let mut than = json!({"messages": [
            {"role": "user", "content": "chào"}, {"role": "system", "content": "x"}, {"role": "user", "content": [anh.clone()]},
            {"role": "assistant", "content": "ảnh đẹp"}, {"role": "system", "content": "kết thúc"}
        ]});
        assert_eq!(gop_loi_dan_giua_chung(&mut than), 2);
        assert_eq!(than["messages"][1]["content"], json!([{"type": "text", "text": "[Lời dặn hệ thống]\nx\n[Hết lời dặn]"}, anh]));
        assert_eq!(than["messages"][3], json!({"role": "user", "content": "[Lời dặn hệ thống]\nkết thúc\n[Hết lời dặn]"}));
        for mut la in [json!({}), json!({"messages": "x"}), json!({"messages": []})] {
            assert_eq!(gop_loi_dan_giua_chung(&mut la), 0);
        }
    }

    #[test]
    fn loi_dan_sau_anh_duoc_dua_len_truoc() {
        // Đúng hình dạng custom local_openai của HA gửi: ảnh trước, lời dặn sau, kèm tin hệ thống.
        let mut than = json!({"messages": [
            {"role": "system", "content": "You are a Home Assistant expert."},
            {"role": "user", "content": [anh(1), chu("Is there a person? Return JSON only.")]},
        ]});
        assert_eq!(sap_loi_dan_truoc_anh(&mut than), 1);
        assert_eq!(than["messages"][1]["content"], json!([chu("Is there a person? Return JSON only."), anh(1)]));
        assert_eq!(than["messages"][0], json!({"role": "system", "content": "You are a Home Assistant expert."}));
    }

    #[test]
    fn nhieu_anh_va_nhieu_doan_chu_o_duoi_giu_thu_tu() {
        let mut than = json!({"messages": [{"role": "user", "content": [anh(1), anh(2), anh(3), chu("a"), chu("b")]}]});
        assert_eq!(sap_loi_dan_truoc_anh(&mut than), 1);
        assert_eq!(than["messages"][0]["content"], json!([chu("a"), chu("b"), anh(1), anh(2), anh(3)]));
    }

    #[test]
    fn co_chu_truoc_hoac_xen_giua_anh_thi_giu_nguyen() {
        // Chữ cuối có thể đang nói về ảnh ngay trên nó: đưa lên đầu là đổi nghĩa (Codex 2 soát 9c9524c).
        for content in [
            json!([anh(1), chu("Frame 1 above."), anh(2), chu("Đếm người.")]),
            json!([chu("Đây là camera cổng."), anh(1), chu("Ảnh trên có người không?")]),
        ] {
            let mut than = json!({"messages": [{"role": "user", "content": content.clone()}]});
            assert_eq!(sap_loi_dan_truoc_anh(&mut than), 0);
            assert_eq!(than["messages"][0]["content"], content);
        }
    }

    #[test]
    fn input_image_cung_tinh_la_anh() {
        let mut than = json!({"messages": [{"role": "user", "content": [{"type": "input_image", "image_url": "x"}, chu("hỏi")]}]});
        assert_eq!(sap_loi_dan_truoc_anh(&mut than), 1);
        assert_eq!(than["messages"][0]["content"][0], chu("hỏi"));
    }

    #[test]
    fn khong_doi_khi_khong_can_hoac_hinh_dang_la() {
        let giu_nguyen = [
            json!({"messages": [{"role": "user", "content": "chuỗi thường"}]}),
            json!({"messages": [{"role": "user", "content": [chu("chỉ chữ")]}]}),
            json!({"messages": [{"role": "user", "content": [chu("dặn trước"), anh(1)]}]}),
            json!({"messages": [{"role": "user", "content": [anh(1)]}]}),
            json!({"messages": [{"role": "user", "content": [anh(1), chu("x"), {"type": "input_audio"}]}]}),
            json!({"messages": [{"role": "assistant", "content": [anh(1), chu("x")]}]}),
            json!({"messages": [{"role": "user", "content": [anh(1), 5]}]}),
            json!({"messages": "không phải danh sách"}),
            json!({"model": "x"}),
            json!(["không phải object"]),
        ];
        for goc in giu_nguyen {
            let mut than = goc.clone();
            assert_eq!(sap_loi_dan_truoc_anh(&mut than), 0, "{goc}");
            assert_eq!(than, goc);
        }
    }

    #[test]
    fn nhieu_tin_user_moi_tin_xet_rieng() {
        let mut than = json!({"messages": [
            {"role": "user", "content": [anh(1), chu("lượt 1")]},
            {"role": "assistant", "content": "ok"},
            {"role": "user", "content": [chu("lượt 2"), anh(2)]},
            {"role": "user", "content": [anh(3), chu("lượt 3")]},
        ]});
        assert_eq!(sap_loi_dan_truoc_anh(&mut than), 2);
        assert_eq!(than["messages"][0]["content"][0], chu("lượt 1"));
        assert_eq!(than["messages"][2]["content"][0], chu("lượt 2"));
        assert_eq!(than["messages"][3]["content"][0], chu("lượt 3"));
    }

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

    #[test]
    fn phan_chu_khong_phai_chuoi_thi_bao_loi() {
        for phan in [json!({"type": "text", "text": 125}), json!({"type": "text"}), json!({"type": "refusal", "refusal": 125}), json!({"type": "refusal"})] {
            let than = json!({"messages": [{"role": "user", "content": [{"type": "text", "text": "Phân tích chỉ số sau"}, phan]}]});
            let e = doc(&than, "X").err().expect("phải báo lỗi");
            assert_eq!(e.code.as_deref(), Some("invalid_request"), "{}", e.thong_diep);
        }
    }
}
