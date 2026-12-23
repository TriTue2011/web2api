//! Điền yêu cầu ảnh theo lược đồ mà nơi cung cấp công bố cho TỪNG model.
//!
//! Mỗi model đặt tên và giới hạn tham số một kiểu (`width`/`height`, `aspect_ratio`, `image_size`; bội 32, tối đa 1440…). Đọc
//! lược đồ thì model mới dùng được ngay, không phải sửa mã; tham số model không khai thì không gửi.

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as B64;
use serde_json::{Map, Value, json};

use super::yeu_cau::{AnhVao, YeuCau, sai};
use crate::loi::LoiApi;

/// Mức đổi so với ảnh gốc (0 giữ nguyên, 1 bỏ qua ảnh gốc) khi model bắt khai.
pub const DO_MANH: f64 = 0.55;

pub fn data_url(a: &AnhVao) -> String {
    format!("data:{};base64,{}", a.kieu, B64.encode(&a.du_lieu))
}

/// Theo `$ref` trong cùng tài liệu OpenAPI.
pub fn theo_ref<'a>(goc: &'a Value, mut v: &'a Value) -> &'a Value {
    for _ in 0..8 {
        let Some(r) = v["$ref"].as_str().and_then(|r| r.strip_prefix('#')) else { break };
        v = goc.pointer(r).unwrap_or(&Value::Null);
    }
    v
}

/// Các dạng một trường nhận: chính nó, hoặc từng nhánh `anyOf`/`oneOf`/`allOf` đã theo `$ref`.
fn cac_dang<'a>(goc: &'a Value, truong: &'a Value) -> Vec<&'a Value> {
    let t = theo_ref(goc, truong);
    let nhanh: Vec<&Value> = ["anyOf", "oneOf", "allOf"].iter().filter_map(|k| t[*k].as_array()).flatten().map(|x| theo_ref(goc, x)).collect();
    if nhanh.is_empty() { vec![t] } else { nhanh }
}

fn la_kieu(goc: &Value, truong: &Value, kieu: &str) -> bool {
    cac_dang(goc, truong).iter().any(|d| d["type"] == kieu)
}

fn cac_gia_tri<'a>(goc: &'a Value, truong: &'a Value) -> Vec<&'a str> {
    cac_dang(goc, truong).into_iter().filter_map(|d| d["enum"].as_array()).flatten().filter_map(Value::as_str).collect()
}

fn ti_le(s: &str) -> Option<f64> {
    let (r, c) = s.split_once(':')?;
    let (r, c): (f64, f64) = (r.trim().parse().ok()?, c.trim().parse().ok()?);
    (r > 0.0 && c > 0.0).then(|| r / c)
}

/// Tỉ lệ gần nhất trong danh sách, so theo tỉ số nên 16:9 và 9:16 đối xứng.
pub fn ti_le_gan_nhat<'a>(kich: (u32, u32), ds: impl IntoIterator<Item = &'a str>) -> Option<&'a str> {
    let muon = (f64::from(kich.0) / f64::from(kich.1)).ln();
    ds.into_iter()
        .filter_map(|s| Some((s, (ti_le(s)?.ln() - muon).abs())))
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(s, _)| s)
}

/// Co kích thước vào khung cho phép, giữ tỉ lệ, làm tròn theo bội số.
pub fn vua_khung(kich: (u32, u32), nho: u32, lon: u32, boi: u32) -> (u32, u32) {
    let (r, c) = (f64::from(kich.0), f64::from(kich.1));
    let he_so = (f64::from(lon) / r.max(c)).min(1.0);
    let he_so = he_so.max(f64::from(nho) / r.min(c));
    let tron = |x: f64| (((x * he_so) / f64::from(boi)).round() as u32 * boi).clamp(nho.next_multiple_of(boi), lon / boi * boi);
    (tron(r), tron(c))
}

fn so_nguyen(goc: &Value, truong: &Value, khoa: &str, mac_dinh: u32) -> u32 {
    cac_dang(goc, truong).iter().find_map(|d| d[khoa].as_f64()).filter(|x| *x >= 1.0 && *x <= 65_536.0).map_or(mac_dinh, |x| x as u32)
}

/// Dựng thân yêu cầu từ lược đồ `tham_so` (đối tượng `properties`). `goc` là cả tài liệu, để theo `$ref`.
/// `anh_tho`: trường một ảnh nhận base64 trần thay vì `data:`.
pub fn dien(goc: &Value, tham_so: &Map<String, Value>, yc: &YeuCau, anh_tho: bool) -> Result<Map<String, Value>, LoiApi> {
    let mut ra = Map::from_iter([("prompt".to_string(), json!(yc.prompt))]);
    if yc.mat_na.is_some() {
        return Err(sai("Nơi cung cấp ảnh này chưa hỗ trợ «mask».", "mask_not_supported"));
    }
    if let Some(kich) = yc.kich {
        dien_kich(goc, tham_so, kich, &mut ra);
    }
    if yc.so > 1 && let Some(t) = tham_so.get("num_images") {
        ra.insert("num_images".into(), json!(yc.so.min(so_nguyen(goc, t, "maximum", 1))));
    }
    if yc.anh.is_empty() {
        return Ok(ra);
    }

    let ma_hoa = |a: &AnhVao| if anh_tho { B64.encode(&a.du_lieu) } else { data_url(a) };
    let mot: Vec<&String> = tham_so.keys().filter(|k| la_truong_mot_anh(k) && la_kieu(goc, &tham_so[*k], "string")).collect();
    let nhieu = tham_so.keys().find(|k| matches!(k.as_str(), "image_urls" | "images" | "input_images") && la_kieu(goc, &tham_so[*k], "array"));
    if let Some(k) = nhieu {
        ra.insert(k.clone(), yc.anh.iter().map(ma_hoa).collect());
    } else if yc.anh.len() <= mot.len() {
        let mut mot = mot;
        mot.sort_by_key(|k| (k.len(), k.as_str()));
        for (k, a) in mot.into_iter().zip(&yc.anh) {
            ra.insert(k.clone(), json!(ma_hoa(a)));
        }
    } else if mot.is_empty() {
        return Err(sai(format!("Model «{}» không nhận ảnh gốc. Hãy chọn model sửa ảnh.", yc.model), "image_edit_not_supported"));
    } else {
        return Err(sai(format!("Model «{}» chỉ nhận {} ảnh gốc.", yc.model, mot.len()), "too_many_images"));
    }
    if tham_so.contains_key("strength") {
        ra.insert("strength".into(), json!(DO_MANH));
    }
    Ok(ra)
}

/// `image`, `image_url`, `image_b64`, `input_image`, `input_image_2`… Không nhận `image_prompt` (gợi ý phong cách, không phải ảnh để sửa).
fn la_truong_mot_anh(k: &str) -> bool {
    matches!(k, "image" | "image_url" | "image_b64")
        || k.strip_prefix("input_image").is_some_and(|d| d.is_empty() || d.strip_prefix('_').is_some_and(|s| s.parse::<u8>().is_ok()))
}

fn dien_kich(goc: &Value, tham_so: &Map<String, Value>, kich: (u32, u32), ra: &mut Map<String, Value>) {
    if let (Some(r), Some(_)) = (tham_so.get("width"), tham_so.get("height")) {
        let boi = so_nguyen(goc, r, "multipleOf", 16);
        let (rong, cao) = vua_khung(kich, so_nguyen(goc, r, "minimum", 256), so_nguyen(goc, r, "maximum", 2048), boi);
        ra.extend([("width".into(), json!(rong)), ("height".into(), json!(cao))]);
    } else if let Some(t) = tham_so.get("aspect_ratio") {
        let ds = cac_gia_tri(goc, t);
        let chon = if ds.is_empty() { ti_le_gan_nhat(kich, super::TI_LE_CHUNG.iter().copied()) } else { ti_le_gan_nhat(kich, ds) };
        if let Some(c) = chon {
            ra.insert("aspect_ratio".into(), json!(c));
        }
    } else if let Some(t) = tham_so.get("image_size") {
        // fal: nhận `{width, height}` tuỳ ý, hoặc tên dạng `landscape_16_9`.
        if la_kieu(goc, t, "object") {
            let (rong, cao) = vua_khung(kich, 256, 2048, 16);
            ra.insert("image_size".into(), json!({"width": rong, "height": cao}));
        } else {
            let ds = cac_gia_tri(goc, t);
            let doi: Vec<(String, &str)> = ds.iter().filter_map(|s| Some((ti_le_ten(s)?, *s))).collect();
            if let Some(c) = ti_le_gan_nhat(kich, doi.iter().map(|d| d.0.as_str())) {
                ra.insert("image_size".into(), json!(doi.iter().find(|d| d.0 == c).map(|d| d.1)));
            }
        }
    }
}

/// `landscape_16_9` → `16:9`, `portrait_16_9` → `9:16`, `square_hd` → `1:1`; bản thân đã là tỉ lệ thì giữ.
fn ti_le_ten(s: &str) -> Option<String> {
    if ti_le(s).is_some() {
        return Some(s.to_string());
    }
    if s.starts_with("square") {
        return Some("1:1".into());
    }
    let (huong, so) = s.split_once('_')?;
    let (a, b) = so.split_once('_')?;
    let (a, b): (u32, u32) = (a.parse().ok()?, b.parse().ok()?);
    let (lon, nho) = (a.max(b), a.min(b));
    match huong {
        "landscape" => Some(format!("{lon}:{nho}")),
        "portrait" => Some(format!("{nho}:{lon}")),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn yc(kich: Option<(u32, u32)>, so_anh: usize) -> YeuCau {
        let a = AnhVao { kieu: "image/png", du_lieu: vec![1] };
        YeuCau { model: "m".into(), prompt: "mèo".into(), kich, so: 2, anh: vec![a; so_anh], mat_na: None, tra_url: false }
    }

    fn thu(p: Value, y: &YeuCau, tho: bool) -> Result<Value, String> {
        let goc = json!({"components": {"schemas": {"ImageSize": {"type": "object"}, "Ti": {"enum": ["1:1", "9:16", "21:9"], "type": "string"}}}});
        dien(&goc, p.as_object().expect("đối tượng"), y, tho).map(Value::Object).map_err(|e| e.code.unwrap_or_default())
    }

    #[test]
    fn dien_dung_kieu_tung_model() {
        let ngang = yc(Some((1792, 1024)), 0);
        // BFL: bội 32, tối đa 1440.
        let bfl = json!({"prompt": {}, "width": {"type": "integer", "multipleOf": 32.0, "maximum": 1440.0, "minimum": 256.0}, "height": {}});
        assert_eq!(thu(bfl, &ngang, true), Ok(json!({"prompt": "mèo", "width": 1440, "height": 832})));
        // Tỉ lệ có danh sách qua $ref trong anyOf; tỉ lệ gần nhất.
        let ti = json!({"aspect_ratio": {"anyOf": [{"$ref": "#/components/schemas/Ti"}, {"type": "null"}]}, "num_images": {"type": "integer", "maximum": 4}});
        assert_eq!(thu(ti.clone(), &yc(Some((1024, 1792)), 0), false), Ok(json!({"prompt": "mèo", "aspect_ratio": "9:16", "num_images": 2})));
        assert_eq!(thu(ti, &yc(None, 0), false), Ok(json!({"prompt": "mèo", "num_images": 2})));
        // fal: ưu tiên kích thước tự do; chỉ có tên thì chọn tên.
        let fal = json!({"image_size": {"anyOf": [{"$ref": "#/components/schemas/ImageSize"}, {"enum": ["square"], "type": "string"}]}});
        assert_eq!(thu(fal, &ngang, false), Ok(json!({"prompt": "mèo", "image_size": {"width": 1792, "height": 1024}})));
        let ten = json!({"image_size": {"type": "string", "enum": ["square_hd", "portrait_16_9", "landscape_4_3", "landscape_16_9"]}});
        assert_eq!(thu(ten.clone(), &ngang, false), Ok(json!({"prompt": "mèo", "image_size": "landscape_16_9"})));
        assert_eq!(thu(ten, &yc(Some((1024, 1792)), 0), false), Ok(json!({"prompt": "mèo", "image_size": "portrait_16_9"})));
        // Model không khai kích thước thì không gửi.
        assert_eq!(thu(json!({"prompt": {}, "steps": {}}), &ngang, false), Ok(json!({"prompt": "mèo"})));
    }

    #[test]
    fn anh_goc_khong_bao_gio_bi_bo_im() {
        let chuoi = json!({"type": "string"});
        let nhieu = json!({"image_url": chuoi, "image_urls": {"type": "array"}, "strength": {}});
        assert_eq!(thu(nhieu, &yc(None, 2), false), Ok(json!({"prompt": "mèo", "image_urls": ["data:image/png;base64,AQ==", "data:image/png;base64,AQ=="], "strength": DO_MANH})));
        let bfl = json!({"input_image": chuoi, "input_image_2": chuoi, "input_image_10": chuoi, "image_prompt": chuoi});
        assert_eq!(thu(bfl.clone(), &yc(None, 2), true), Ok(json!({"prompt": "mèo", "input_image": "AQ==", "input_image_2": "AQ=="})));
        assert_eq!(thu(bfl, &yc(None, 4), true), Err("too_many_images".into()));
        // Cloudflare có model khai `image` là mảng số: không phải chỗ đặt base64.
        assert_eq!(thu(json!({"image": {"type": "array"}, "image_prompt": chuoi}), &yc(None, 1), false), Err("image_edit_not_supported".into()));
        let mut y = yc(None, 1);
        y.mat_na = Some(y.anh[0].clone());
        assert_eq!(thu(json!({"image": chuoi}), &y, false), Err("mask_not_supported".into()));
    }

    #[test]
    fn co_khung_giu_ti_le() {
        assert_eq!(vua_khung((1792, 1024), 768, 1344, 64), (1344, 768));
        assert_eq!(vua_khung((1024, 1024), 768, 1344, 64), (1024, 1024));
        assert_eq!(vua_khung((64, 8192), 256, 2048, 16), (256, 2048));
        assert_eq!(vua_khung((512, 512), 768, 1344, 64), (768, 768));
    }
}
