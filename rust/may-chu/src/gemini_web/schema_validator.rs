//! Bộ kiểm tra JSON Schema tối thiểu và an toàn cho module `gemini-web`.
//!
//! Cài đặt thuần `std` + `serde_json` (không phụ thuộc crate ngoài), hỗ trợ các từ khoá phổ biến:
//! - `type`: `"string"`, `"number"`, `"integer"`, `"boolean"`, `"object"`, `"array"`, `"null"`
//! - `properties`, `required`, `additionalProperties` (cho `object`)
//! - `items` (cho `array`)
//! - `enum` (danh sách giá trị cho phép)
//! - `minimum`, `maximum`, `minLength`, `maxLength`
//! - Từ chối có chủ đích từ khoá `pattern` để ngăn ngừa hoàn toàn nguy cơ ReDoS.

use serde_json::Value;

/// Trần độ dài tối đa (tính theo ký tự Unicode) cho mỗi giá trị tham số công cụ.
pub const TOI_DA_KY_TU_THAM_SO: usize = 65_536;

/// Trần độ sâu đệ quy tối đa khi kiểm tra JSON Schema (chống tràn ngăn xếp).
pub const TOI_DA_DO_SAU_SCHEMA: usize = 32;

fn khop_kieu_don(du_lieu: &Value, kieu: &str) -> bool {
    match kieu {
        "string" => du_lieu.is_string(),
        "number" => du_lieu.is_number(),
        "integer" => {
            matches!(du_lieu, Value::Number(n) if n.as_i64().is_some() || n.as_u64().is_some())
        }
        "boolean" => du_lieu.is_boolean(),
        "object" => du_lieu.is_object(),
        "array" => du_lieu.is_array(),
        "null" => du_lieu.is_null(),
        _ => false,
    }
}

fn kiem_tra_de_quy(du_lieu: &Value, schema: &Value, do_sau: usize) -> Result<(), String> {
    if do_sau > TOI_DA_DO_SAU_SCHEMA {
        return Err(format!(
            "JSON Schema vượt quá độ sâu tối đa cho phép ({TOI_DA_DO_SAU_SCHEMA})"
        ));
    }

    let Some(obj) = schema.as_object() else {
        return Ok(());
    };
    if obj.is_empty() {
        return Ok(());
    }

    // Từ chối từ khoá pattern để đảm bảo an toàn tuyệt đối (chống ReDoS)
    if obj.contains_key("pattern") {
        return Err("không hỗ trợ pattern trong JSON Schema (chống ReDoS)".to_string());
    }

    // 1. Kiểm tra enum
    if let Some(Value::Array(enum_list)) = obj.get("enum")
        && !enum_list.iter().any(|item| du_lieu == item)
    {
        return Err(format!(
            "giá trị {du_lieu} không nằm trong danh sách enum cho phép"
        ));
    }

    // 2. Kiểm tra type
    if let Some(loai_schema) = obj.get("type") {
        let can_kiem = match loai_schema {
            Value::String(s) => !s.is_empty(),
            Value::Array(arr) => !arr.is_empty(),
            _ => false,
        };
        if can_kiem {
            let khop_loai = match loai_schema {
                Value::String(kieu) => khop_kieu_don(du_lieu, kieu),
                Value::Array(arr) => arr
                    .iter()
                    .filter_map(Value::as_str)
                    .any(|kieu| khop_kieu_don(du_lieu, kieu)),
                _ => false,
            };
            if !khop_loai {
                return Err(format!(
                    "kiểu dữ liệu của {du_lieu} không khớp schema {loai_schema}"
                ));
            }
        }
    }

    // 3. Kiểm tra kiểu số (number / integer)
    if let Value::Number(n) = du_lieu
        && let Some(val) = n.as_f64()
    {
        if let Some(min_val) = obj.get("minimum").and_then(Value::as_f64)
            && val < min_val
        {
            return Err(format!("giá trị {n} nhỏ hơn minimum {min_val}"));
        }
        if let Some(max_val) = obj.get("maximum").and_then(Value::as_f64)
            && val > max_val
        {
            return Err(format!("giá trị {n} lớn hơn maximum {max_val}"));
        }
    }

    // 4. Kiểm tra kiểu chuỗi (string) theo số ký tự Unicode
    if let Value::String(s) = du_lieu {
        let so_ky_tu = s.chars().count();
        if let Some(min_len) = obj.get("minLength").and_then(Value::as_u64) {
            let nho_hon = match usize::try_from(min_len) {
                Ok(m) => so_ky_tu < m,
                Err(_) => true,
            };
            if nho_hon {
                return Err(format!(
                    "độ dài chuỗi {so_ky_tu} nhỏ hơn minLength {min_len}"
                ));
            }
        }
        if let Some(max_len) = obj.get("maxLength").and_then(Value::as_u64)
            && let Ok(m) = usize::try_from(max_len)
            && so_ky_tu > m
        {
            return Err(format!(
                "độ dài chuỗi {so_ky_tu} lớn hơn maxLength {max_len}"
            ));
        }
    }

    // 5. Kiểm tra kiểu đối tượng (object)
    if let Value::Object(data_obj) = du_lieu {
        if let Some(Value::Array(required)) = obj.get("required") {
            for req in required {
                if let Some(req_field) = req.as_str()
                    && !data_obj.contains_key(req_field)
                {
                    return Err(format!("thiếu trường bắt buộc '{req_field}'"));
                }
            }
        }

        let properties = obj.get("properties").and_then(Value::as_object);
        let additional = obj.get("additionalProperties");

        for (k, v) in data_obj {
            if let Some(sub_schema) = properties.and_then(|p| p.get(k)) {
                if sub_schema.is_object() {
                    kiem_tra_de_quy(v, sub_schema, do_sau + 1_usize)
                        .map_err(|msg| format!("trường '{k}': {msg}"))?;
                }
            } else {
                match additional {
                    Some(Value::Bool(false)) => {
                        return Err(format!("trường lạ không được phép: '{k}'"));
                    }
                    Some(add_schema) if add_schema.is_object() => {
                        kiem_tra_de_quy(v, add_schema, do_sau + 1_usize)
                            .map_err(|msg| format!("trường phụ '{k}': {msg}"))?;
                    }
                    _ => {}
                }
            }
        }
    }

    // 6. Kiểm tra kiểu mảng (array)
    if let Value::Array(arr) = du_lieu
        && let Some(items_schema) = obj.get("items")
        && items_schema.is_object()
    {
        for (i, item) in arr.iter().enumerate() {
            kiem_tra_de_quy(item, items_schema, do_sau + 1_usize)
                .map_err(|msg| format!("phần tử thứ {i}: {msg}"))?;
        }
    }

    Ok(())
}

/// Kiểm tra `du_lieu` có khớp với `schema` (JSON Schema) hay không.
///
/// Trả về `Ok(())` nếu hợp lệ, hoặc `Err(ly_do)` mô tả lỗi chi tiết bằng tiếng Việt.
/// Từ khoá `pattern` bị từ chối có chủ đích để chống tấn công ReDoS.
pub fn kiem_tra_json_schema(du_lieu: &Value, schema: &Value) -> Result<(), String> {
    kiem_tra_de_quy(du_lieu, schema, 0_usize)
}

/// Cố gắng bóc tách JSON từ văn bản phản hồi của model.
///
/// Hỗ trợ theo thứ tự ưu tiên:
/// 1. Chuỗi JSON thuần trực tiếp.
/// 2. Khối mã markdown ```` ```json ... ``` ```` hoặc ```` ``` ... ``` ````.
/// 3. Đoạn văn bản từ `{` đầu tiên tới `}` cuối cùng.
/// 4. Đoạn văn bản từ `[` đầu tiên tới `]` cuối cùng.
pub fn trich_xuat_json(text: &str) -> Result<Value, String> {
    let s = text.trim();
    if s.is_empty() {
        return Err("văn bản rỗng".to_string());
    }

    // 1. Thử phân tích trực tiếp
    if let Ok(val) = serde_json::from_str::<Value>(s) {
        return Ok(val);
    }

    // 2. Bóc tách từ hàng rào markdown ```json ... ``` hoặc ``` ... ```
    let mut vi_tri = 0_usize;
    while let Some(rel_open) = s[vi_tri..].find("```") {
        let sau_mo = vi_tri + rel_open + 3_usize;
        let Some(rel_close) = s[sau_mo..].find("```") else {
            break;
        };
        let ben_trong = &s[sau_mo..sau_mo + rel_close];
        let ung_vien = if let Some(nl) = ben_trong.find('\n') {
            ben_trong[nl + 1_usize..].trim()
        } else {
            let cat = ben_trong.trim();
            if cat.get(..4_usize).is_some_and(|p| p.eq_ignore_ascii_case("json")) {
                cat.get(4_usize..).map(str::trim).unwrap_or("")
            } else {
                cat
            }
        };
        if let Ok(val) = serde_json::from_str::<Value>(ung_vien) {
            return Ok(val);
        }
        vi_tri = sau_mo + rel_close + 3_usize;
    }

    // 3. Tìm vùng bắt đầu bằng { và kết thúc bằng }
    if let (Some(dau_obj), Some(cuoi_obj)) = (s.find('{'), s.rfind('}'))
        && cuoi_obj > dau_obj
        && let Ok(val) = serde_json::from_str::<Value>(&s[dau_obj..=cuoi_obj])
    {
        return Ok(val);
    }

    // 4. Tìm vùng bắt đầu bằng [ và kết thúc bằng ]
    if let (Some(dau_arr), Some(cuoi_arr)) = (s.find('['), s.rfind(']'))
        && cuoi_arr > dau_arr
        && let Ok(val) = serde_json::from_str::<Value>(&s[dau_arr..=cuoi_arr])
    {
        return Ok(val);
    }

    Err("không tìm thấy JSON hợp lệ trong phản hồi".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn kiem_tra_schema_hop_le_va_rong() {
        let du_lieu = json!({
            "thanh_pho": "Hà Nội",
            "nhiet_do": 28.5,
            "so_ngay": 3,
            "don_vi": "C",
            "chi_tiet": true,
            "ghi_chu": null,
            "the": ["thoi_tiet", "viet_nam"]
        });
        let schema = json!({
            "type": "object",
            "required": ["thanh_pho", "nhiet_do", "so_ngay"],
            "additionalProperties": false,
            "properties": {
                "thanh_pho": { "type": "string", "minLength": 2, "maxLength": 50 },
                "nhiet_do": { "type": "number", "minimum": -50.0, "maximum": 60.0 },
                "so_ngay": { "type": "integer", "minimum": 1, "maximum": 14 },
                "don_vi": { "type": "string", "enum": ["C", "F"] },
                "chi_tiet": { "type": "boolean" },
                "ghi_chu": { "type": ["string", "null"] },
                "the": { "type": "array", "items": { "type": "string" } }
            }
        });

        assert!(kiem_tra_json_schema(&du_lieu, &schema).is_ok());
        assert!(kiem_tra_json_schema(&du_lieu, &json!({})).is_ok());
        assert!(kiem_tra_json_schema(&du_lieu, &Value::Null).is_ok());
    }

    #[test]
    fn tu_choi_pattern_chong_redos() {
        let schema = json!({
            "type": "object",
            "properties": {
                "ma": { "type": "string", "pattern": "^(a+)+$" }
            }
        });
        let kq = kiem_tra_json_schema(&json!({ "ma": "aaaa" }), &schema);
        let loi = kq.expect_err("phải từ chối pattern");
        assert!(loi.contains("pattern"));
    }

    #[test]
    fn sai_kieu_va_integer_khong_nhan_float() {
        let schema_int = json!({ "type": "integer" });
        assert!(kiem_tra_json_schema(&json!(10), &schema_int).is_ok());
        assert!(kiem_tra_json_schema(&json!(10.5), &schema_int).is_err());
        assert!(kiem_tra_json_schema(&json!(true), &json!({ "type": "number" })).is_err());
        assert!(kiem_tra_json_schema(&json!(42), &json!({ "type": "string" })).is_err());
    }

    #[test]
    fn thieu_required_va_additional_properties_false() {
        let schema = json!({
            "type": "object",
            "required": ["a"],
            "additionalProperties": false,
            "properties": {
                "a": { "type": "string" }
            }
        });
        let loi_thieu = kiem_tra_json_schema(&json!({}), &schema).expect_err("thiếu trường a");
        assert!(loi_thieu.contains("thiếu trường bắt buộc"));

        let loi_la = kiem_tra_json_schema(&json!({ "a": "ok", "b": 1 }), &schema)
            .expect_err("trường lạ b không được phép");
        assert!(loi_la.contains("trường lạ"));

        let schema_phu = json!({
            "type": "object",
            "properties": { "a": { "type": "string" } },
            "additionalProperties": { "type": "integer" }
        });
        assert!(kiem_tra_json_schema(&json!({ "a": "ok", "b": 12 }), &schema_phu).is_ok());
        assert!(kiem_tra_json_schema(&json!({ "a": "ok", "b": "sai" }), &schema_phu).is_err());
    }

    #[test]
    fn kiem_tra_min_max_va_unicode_length() {
        let schema_so = json!({ "type": "number", "minimum": 0, "maximum": 10 });
        assert!(kiem_tra_json_schema(&json!(-1), &schema_so).is_err());
        assert!(kiem_tra_json_schema(&json!(11), &schema_so).is_err());

        let schema_chuoi = json!({ "type": "string", "minLength": 2, "maxLength": 4 });
        // "Việt" có 4 ký tự Unicode dù nhiều hơn 4 byte UTF-8
        assert!(kiem_tra_json_schema(&json!("Việt"), &schema_chuoi).is_ok());
        assert!(kiem_tra_json_schema(&json!("A"), &schema_chuoi).is_err());
        assert!(kiem_tra_json_schema(&json!("Tiếng"), &schema_chuoi).is_err());
    }

    #[test]
    fn kiem_tra_do_sau_toi_da() {
        // Tạo schema & dữ liệu lồng nhau đúng TOI_DA_DO_SAU_SCHEMA tầng (tầng 0..=32) -> hợp lệ
        let mut schema_hop_le = json!({ "type": "integer" });
        let mut du_lieu_hop_le = json!(1);
        for _ in 0_usize..TOI_DA_DO_SAU_SCHEMA {
            schema_hop_le = json!({
                "type": "object",
                "properties": { "x": schema_hop_le }
            });
            du_lieu_hop_le = json!({ "x": du_lieu_hop_le });
        }
        assert!(kiem_tra_json_schema(&du_lieu_hop_le, &schema_hop_le).is_ok());

        // Thêm 1 tầng nữa (độ sâu 33 > 32) -> phải báo lỗi
        let schema_qua_sau = json!({
            "type": "object",
            "properties": { "x": schema_hop_le }
        });
        let du_lieu_qua_sau = json!({ "x": du_lieu_hop_le });
        let loi = kiem_tra_json_schema(&du_lieu_qua_sau, &schema_qua_sau)
            .expect_err("vượt quá độ sâu tối đa phải lỗi");
        assert!(loi.contains("độ sâu tối đa"));
    }

    #[test]
    fn trich_xuat_json_tu_nhieu_dinh_dang() {
        assert!(trich_xuat_json("   \n  ").is_err());
        assert_eq!(trich_xuat_json(r#"{"a": 1}"#).expect("JSON thuần"), json!({"a": 1}));

        let md_json = "Đây là kết quả:\n```json\n{\"ok\": true, \"so\": [1, 2]}\n```\nCảm ơn.";
        assert_eq!(
            trich_xuat_json(md_json).expect("JSON trong markdown"),
            json!({"ok": true, "so": [1, 2]})
        );

        let md_thuong = "```\n[10, 20, 30]\n```";
        assert_eq!(
            trich_xuat_json(md_thuong).expect("mảng trong fence thường"),
            json!([10, 20, 30])
        );

        let chu_thua_obj = "Xin chào! Dữ liệu là {\"ten\": \"An\"} nhé.";
        assert_eq!(
            trich_xuat_json(chu_thua_obj).expect("bóc object giữa chữ thừa"),
            json!({"ten": "An"})
        );

        let chu_thua_arr = "Danh sách: [\"x\", \"y\"] xong rồi.";
        assert_eq!(
            trich_xuat_json(chu_thua_arr).expect("bóc array giữa chữ thừa"),
            json!(["x", "y"])
        );

        assert!(trich_xuat_json("```Tiếng```").is_err());
        assert!(trich_xuat_json("Không có JSON ở đây đâu").is_err());
    }
}
