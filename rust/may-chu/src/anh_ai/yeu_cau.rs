//! Yêu cầu tạo/sửa ảnh theo chuẩn OpenAI, đọc từ thân JSON hoặc multipart.

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as B64;
use serde_json::{Value, json};

use crate::loi::LoiApi;
use crate::nha_cung_cap::PhanHoiTho;
use crate::yeu_cau_tep::YeuCauTep;

/// Số ảnh tối đa một lượt. Phần lớn nơi cung cấp vẽ từng tấm và tính tiền từng tấm.
const SO_ANH_TOI_DA: u32 = 4;
const ANH_VAO_TOI_DA: usize = 8;
const ANH_VAO_BYTE: usize = 20 << 20;
const PROMPT_TOI_DA: usize = 32_000;
/// Người dùng chủ yếu xem trên màn ngang: không nói gì thì vẽ 16:9.
const KICH_MAC_DINH: (u32, u32) = (1792, 1024);

#[derive(Clone)]
pub struct AnhVao {
    pub kieu: &'static str,
    pub du_lieu: Vec<u8>,
}

#[derive(Clone)]
pub struct YeuCau {
    /// Đã bỏ tiền tố module và tên nơi cung cấp.
    pub model: String,
    pub prompt: String,
    /// `None`: để nơi cung cấp tự chọn (khách ghi «auto», hoặc sửa ảnh mà không nói kích thước).
    pub kich: Option<(u32, u32)>,
    pub so: u32,
    pub anh: Vec<AnhVao>,
    pub mat_na: Option<AnhVao>,
    /// Trả ảnh trong trường `url` (dạng `data:`) thay vì `b64_json`.
    pub tra_url: bool,
}

pub fn sai(cau: impl Into<String>, ma: &'static str) -> LoiApi {
    LoiApi::new(400, cau.into(), Some("invalid_request_error"), Some(ma))
}

/// Kiểu ảnh theo byte đầu tệp, không theo lời khai.
pub fn kieu_anh(b: &[u8]) -> Option<&'static str> {
    match b {
        [0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a, ..] => Some("image/png"),
        [0xff, 0xd8, 0xff, ..] => Some("image/jpeg"),
        [b'G', b'I', b'F', b'8', b'7' | b'9', b'a', ..] => Some("image/gif"),
        [b'R', b'I', b'F', b'F', _, _, _, _, b'W', b'E', b'B', b'P', ..] => Some("image/webp"),
        _ => None,
    }
}

/// Trả ảnh theo chuẩn OpenAI. `thieu`: lời báo khi vẽ không đủ số ảnh.
pub fn tra_anh(anh: &[Vec<u8>], tra_url: bool, thieu: Option<String>) -> PhanHoiTho {
    let kieu = |a: &[u8]| kieu_anh(a).unwrap_or("image/png");
    let muc = |a: &Vec<u8>| {
        let b = B64.encode(a);
        if tra_url { json!({"url": format!("data:{};base64,{b}", kieu(a))}) } else { json!({"b64_json": b}) }
    };
    let luc = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let mut than = json!({
        "created": luc, "data": anh.iter().map(muc).collect::<Vec<_>>(),
        "output_format": anh.first().map_or("image/png", |a| kieu(a)).trim_start_matches("image/"),
    });
    if let Some(t) = thieu {
        than["canh_bao"] = json!(t);
    }
    PhanHoiTho { ma: 200, kieu: "application/json".into(), than: than.to_string().into_bytes(), retry_after: None }
}

fn doc_kich(s: Option<&str>, mac_dinh: Option<(u32, u32)>) -> Result<Option<(u32, u32)>, LoiApi> {
    let s = match s.map(str::trim) {
        None | Some("") => return Ok(mac_dinh),
        Some("auto") => return Ok(None),
        Some(s) => s,
    };
    s.split_once('x')
        .and_then(|(r, c)| Some((r.parse().ok()?, c.parse().ok()?)))
        .filter(|(r, c)| [r, c].into_iter().all(|x: &u32| (64..=8192).contains(x)))
        .map(Some)
        .ok_or_else(|| sai("«size» phải dạng <rộng>x<cao>, mỗi cạnh 64–8192, hoặc «auto».", "invalid_size"))
}

/// Tên model dùng được với nơi đang cấu hình: bỏ `anh_ai/` và `<nơi>/`.
fn doc_model(model: &str, tien_to: &str, nha: &str) -> Result<String, LoiApi> {
    let m = model.strip_prefix(tien_to).and_then(|m| m.strip_prefix('/')).unwrap_or(model);
    let ten = m.strip_prefix(nha).and_then(|m| m.strip_prefix('/')).unwrap_or(m);
    // Khoá chỉ thuộc về nơi đã cài: gọi tên nơi khác thì từ chối, không đem khoá đi thử.
    if ten == m && super::nha::la_ten_nha(m.split('/').next().unwrap_or("")) {
        return Err(sai(format!("Module ảnh đang dùng «{nha}», không gọi được model của nơi khác."), "model_not_found"));
    }
    if ten.is_empty() || ten.chars().count() > 200 || ten.chars().any(char::is_control) {
        return Err(sai(format!("Model phải dạng {tien_to}/{nha}/<tên model>."), "invalid_model"));
    }
    Ok(ten.to_string())
}

fn dung(model: Option<&str>, prompt: Option<&str>, tien_to: &str, nha: &str) -> Result<YeuCau, LoiApi> {
    let prompt = prompt.map(str::trim).filter(|p| !p.is_empty()).ok_or_else(|| sai("Thiếu «prompt» (chuỗi khác rỗng).", "missing_prompt"))?;
    if prompt.chars().count() > PROMPT_TOI_DA {
        return Err(sai(format!("«prompt» dài quá {PROMPT_TOI_DA} ký tự."), "prompt_too_long"));
    }
    Ok(YeuCau {
        model: doc_model(model.unwrap_or(""), tien_to, nha)?,
        prompt: prompt.to_string(),
        kich: None,
        so: 1,
        anh: Vec::new(),
        mat_na: None,
        tra_url: false,
    })
}

fn doc_so(n: Option<i64>) -> Result<u32, LoiApi> {
    match n {
        None => Ok(1),
        Some(n) => u32::try_from(n)
            .ok()
            .filter(|n| (1..=SO_ANH_TOI_DA).contains(n))
            .ok_or_else(|| sai(format!("Module này vẽ tối đa {SO_ANH_TOI_DA} ảnh mỗi lượt («n» từ 1 đến {SO_ANH_TOI_DA})."), "invalid_value")),
    }
}

const TI_LE: [(&str, f64); 5] = [("1:1", 1.0), ("16:9", 16.0 / 9.0), ("9:16", 9.0 / 16.0), ("4:3", 4.0 / 3.0), ("3:4", 0.75)];

/// Lời vẽ gửi cho trợ lý trò chuyện: nói rõ là cần ảnh, và khổ khách xin đổi thành tỉ lệ gần nhất.
pub fn loi_ve(yc: &YeuCau) -> String {
    let viec = if yc.anh.is_empty() { "Generate an image." } else { "Edit the attached image and return the edited image." };
    let ti_le = yc.kich.map_or(String::new(), |(r, c)| {
        let lech = |t: f64| (t.ln() - (f64::from(r) / f64::from(c)).ln()).abs();
        TI_LE.iter().min_by(|x, y| lech(x.1).total_cmp(&lech(y.1))).map_or(String::new(), |t| format!(" Aspect ratio {}.", t.0))
    });
    format!("{viec}{ti_le}\n\n{}", yc.prompt)
}

/// Thân JSON của `/v1/images/generations`.
pub fn tu_json(v: &Value, tien_to: &str, nha: &str) -> Result<YeuCau, LoiApi> {
    let chu = |k: &str| v[k].as_str();
    if v["stream"] == true {
        return Err(sai("Chưa hỗ trợ «stream» khi tạo ảnh.", "stream_not_supported"));
    }
    let mut yc = dung(chu("model"), chu("prompt"), tien_to, nha)?;
    yc.kich = doc_kich(chu("size"), Some(KICH_MAC_DINH))?;
    if let Some(n) = v.get("n").filter(|n| !n.is_null()) {
        yc.so = doc_so(Some(n.as_i64().ok_or_else(|| sai("«n» phải là số nguyên.", "invalid_value"))?))?;
    }
    yc.tra_url = chu("response_format") == Some("url");
    Ok(yc)
}

/// Biểu mẫu của `/v1/images/edits`.
pub fn tu_tep(b: &YeuCauTep, tien_to: &str, nha: &str) -> Result<YeuCau, LoiApi> {
    let mut yc = dung(b.truong_dau("model"), b.truong_dau("prompt"), tien_to, nha)?;
    yc.kich = doc_kich(b.truong_dau("size"), None)?;
    if let Some(n) = b.truong_dau("n") {
        yc.so = doc_so(Some(n.trim().parse().map_err(|_| sai("«n» phải là số nguyên.", "invalid_value"))?))?;
    }
    yc.tra_url = b.truong_dau("response_format") == Some("url");
    for t in &b.tep {
        let ten = t.ten_truong.strip_suffix("[]").unwrap_or(&t.ten_truong);
        if ten != "image" && ten != "mask" {
            continue;
        }
        if t.du_lieu.len() > ANH_VAO_BYTE {
            return Err(sai(format!("Mỗi ảnh tối đa {} MB.", ANH_VAO_BYTE >> 20), "image_too_large"));
        }
        let kieu = kieu_anh(&t.du_lieu).ok_or_else(|| sai(format!("Tệp «{ten}» không phải ảnh PNG, JPEG, WebP hay GIF."), "invalid_image"))?;
        let a = AnhVao { kieu, du_lieu: t.du_lieu.clone() };
        if ten == "mask" {
            yc.mat_na = Some(a);
        } else {
            yc.anh.push(a);
        }
    }
    if yc.anh.is_empty() || yc.anh.len() > ANH_VAO_TOI_DA {
        return Err(sai(format!("Cần từ 1 đến {ANH_VAO_TOI_DA} ảnh ở trường «image»."), "invalid_image_count"));
    }
    Ok(yc)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn doc(v: Value) -> Result<YeuCau, String> {
        tu_json(&v, "anh_ai", "fal_ai").map_err(|e| e.code.unwrap_or_default())
    }

    #[test]
    fn ten_model_khong_dem_khoa_sang_noi_khac() {
        let ten = |m: &str| doc(json!({"model": m, "prompt": "a"})).map(|y| y.model);
        assert_eq!(ten("anh_ai/fal_ai/fal-ai/flux/schnell").as_deref(), Ok("fal-ai/flux/schnell"));
        assert_eq!(ten("anh_ai/fal-ai/flux/schnell").as_deref(), Ok("fal-ai/flux/schnell"));
        assert_eq!(ten("anh_ai/gemini/gemini-3-pro-image"), Err("model_not_found".into()));
        assert_eq!(ten("anh_ai/custom:x/a"), Err("model_not_found".into()));
        assert_eq!(ten("anh_ai/fal_ai/"), Err("invalid_model".into()));
    }

    #[test]
    fn kich_thuoc_va_so_anh() {
        let k = |s: Value| doc(json!({"model": "anh_ai/fal_ai/a", "prompt": "a", "size": s})).map(|y| y.kich);
        assert_eq!(k(Value::Null), Ok(Some(KICH_MAC_DINH)));
        assert_eq!(k(json!("1024x1536")), Ok(Some((1024, 1536))));
        assert_eq!(k(json!("auto")), Ok(None));
        for la in ["to", "0x5", "1024x", "99999x64", "-1x64"] {
            assert_eq!(k(json!(la)), Err("invalid_size".into()), "{la}");
        }
        let n = |n: i64| doc(json!({"model": "anh_ai/fal_ai/a", "prompt": "a", "n": n})).map(|y| y.so);
        assert_eq!((n(4), n(5), n(-1)), (Ok(4), Err("invalid_value".into()), Err("invalid_value".into())));
        assert_eq!(doc(json!({"model": "anh_ai/fal_ai/a", "prompt": " "})).map(|y| y.so), Err("missing_prompt".into()));
    }

    #[test]
    fn chi_mac_dinh_mot_anh_khi_thieu_n() {
        let mut v = json!({"model": "anh_ai/fal_ai/a", "prompt": "a"});
        assert_eq!(doc(v.clone()).map(|y| y.so), Ok(1));
        for n in [json!("3"), json!(1.5), json!(true)] {
            v["n"] = n;
            assert_eq!(doc(v.clone()).map(|y| y.so), Err("invalid_value".into()));
        }
    }
}
