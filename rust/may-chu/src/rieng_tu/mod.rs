//! Cổng riêng tư: mọi thứ gửi cho AI ngoài nhà đi qua đây.
//!
//! - Ảnh luôn được gỡ thông tin ẩn (vị trí, máy chụp), không có công tắc tắt.
//! - Chữ: thay số điện thoại, email, khoá… bằng nhãn rồi điền lại vào câu trả lời ([`che`]). Mặc định bật.
//! - Chủ nhà có thể cấm hẳn ảnh, tệp và giọng nói ra ngoài; AI chạy trong nhà vẫn nhận bình thường.
//!
//! Không che được: tên và địa chỉ chưa khai, chữ nằm trong ảnh hay tệp, chữ gửi để đọc, vẽ hoặc nhúng.
//!
//! Nhà cung cấp dựng sẵn đều là dịch vụ trên mạng. Module từ xa có địa chỉ trong mạng nhà thì không bị lọc.
//!
//! Đường quản trị `/api/rieng-tu`: đổi cài đặt cần xác nhận lại. Cụm từ riêng chỉ trả cho quản trị, lưu ở kho bí mật.

pub mod anh;
pub mod che;
pub mod chi_trong_nha;

use std::sync::Arc;

use axum::Router;
use axum::extract::{Request, State};
use axum::response::Response;
use axum::routing::{get, post};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as B64;
use futures_util::StreamExt;
use serde_json::{Value, json};

use crate::AppState;
use crate::cong_cu_gia_lap;
use crate::kho::{doc_tep_bi_mat_rel_json, ghi_tep_bi_mat_rel_json};
use crate::loi::LoiApi;
use crate::luong_dung::{self, BaoCao};
use crate::nha_cung_cap::{KetQuaLuong, LuongByte, NhaCungCapChat, PhanHoiChat, PhanHoiTho};
use crate::quan_tri::tien_ich::{doc_than_json_tuy_chon, json_no_store, loi_no_store};
use crate::sach_dau_ra::{self, YeuCau};
use crate::xac_thuc_web::{can_quan_tri, ghi_nhat_ky, kiem_step_up, nguoi_goi_quan_tri, nguoi_thuc_hien_tu_phien};
use crate::yeu_cau_tep::YeuCauTep;
use che::{Bang, DienLuong, Duong};

const TEP: &str = "bi_mat/_rieng_tu.json";
const TU_TOI_DA: usize = 200;
const TU_DAI: std::ops::RangeInclusive<usize> = 2..=200;
const DAN: &str = "Các nhãn dạng [[LOẠI_1]] là chỗ thay thông tin riêng. Cần nhắc tới thì chép nguyên nhãn, đừng đoán giá trị thật.";

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct CaiDat {
    che_chu: bool,
    tep_ra_ngoai: bool,
    tu_rieng: Vec<String>,
}

impl CaiDat {
    fn json(&self) -> Value {
        json!({"che_chu": self.che_chu, "tep_ra_ngoai": self.tep_ra_ngoai, "tu_rieng": self.tu_rieng})
    }
}

/// Đọc hỏng thì dừng lượt gọi: thà không trả lời còn hơn gửi đi thứ chủ nhà đã cấm.
fn doc(state: &AppState) -> Result<CaiDat, LoiApi> {
    let v = doc_tep_bi_mat_rel_json(&state.cau_hinh, TEP, state.bo_giai_ma.as_ref()).map_err(|e| {
        tracing::error!(loi = %e, "không đọc được cài đặt riêng tư");
        LoiApi::new(503, "Không đọc được cài đặt riêng tư nên chưa gửi gì cho AI. Hãy lưu lại ở mục Riêng tư.", Some("server_error"), Some("store_unreadable"))
    })?;
    let v = v.unwrap_or(Value::Null);
    Ok(CaiDat {
        che_chu: v["che_chu"].as_bool().unwrap_or(true),
        tep_ra_ngoai: v["tep_ra_ngoai"].as_bool().unwrap_or(true),
        tu_rieng: v["tu_rieng"].as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_string).collect(),
    })
}

fn cam_tep() -> LoiApi {
    LoiApi::new(403, "Chủ nhà đã đặt không gửi ảnh, tệp và giọng nói cho AI ngoài nhà. Hãy chọn AI chạy trong nhà.", Some("permission_error"), Some("privacy_blocked"))
}

fn anh_hong(cau: &str) -> LoiApi {
    LoiApi::new(400, cau, Some("invalid_request_error"), Some("image_metadata"))
}

/// Chỉ địa chỉ trong khối ảnh mới là ảnh đính kèm.
fn go_anh(v: &mut Value) -> Result<(), LoiApi> {
    for m in v["messages"].as_array().into_iter().flatten() {
        for p in m["content"].as_array().into_iter().flatten() {
            if matches!(p["type"].as_str(), Some("image_url" | "input_image"))
                && let Some(url) = p["image_url"].as_str().or_else(|| p["image_url"]["url"].as_str())
                && !url.starts_with("data:image/")
            {
                return Err(anh_hong("Không gỡ được thông tin ẩn của ảnh từ địa chỉ ngoài. Hãy gửi trực tiếp tệp ảnh."));
            }
        }
    }
    go_anh_nhung(v)
}

/// Gỡ thông tin ẩn khỏi mọi ảnh `data:` nằm ở bất kỳ đâu trong thân.
fn go_anh_nhung(v: &mut Value) -> Result<(), LoiApi> {
    match v {
        Value::String(s) => {
            // Base64 hỏng để nguyên: nơi nhận tự báo lỗi, và không giải ra được thì cũng không lộ gì.
            if let Some((dau, b64)) = s.split_once(";base64,").filter(|(d, _)| d.starts_with("data:image/"))
                && let Ok(du) = B64.decode(b64.trim())
            {
                let sach = anh::go(du).map_err(anh_hong)?;
                *s = format!("{dau};base64,{}", B64.encode(sach));
            }
            Ok(())
        }
        Value::Array(a) => a.iter_mut().try_for_each(go_anh_nhung),
        Value::Object(o) => o.values_mut().try_for_each(go_anh_nhung),
        _ => Ok(()),
    }
}

/// Ghi nhận hết nhãn của khách trước khi cấp nhãn cho bất kỳ trường nào.
fn ghi_nhan_san(v: &Value, bang: &mut Bang) {
    match v {
        Value::String(s) => bang.ghi_nhan_san(s),
        Value::Number(n) => bang.ghi_so_san(n),
        Value::Array(a) => a.iter().for_each(|x| ghi_nhan_san(x, bang)),
        Value::Object(o) => {
            for (k, x) in o {
                bang.ghi_nhan_san(k);
                ghi_nhan_san(x, bang);
                if k == "arguments" && let Some(s) = x.as_str()
                    && let Ok(doi_so) = serde_json::from_str::<Value>(s)
                {
                    bang.ghi_toa_do(s);
                    ghi_nhan_san(&doi_so, bang);
                }
            }
        }
        _ => {}
    }
}

/// Giá trị mẫu cũng phải dùng số thay thế hợp lệ trong khuôn chứa nó.
fn ghi_khuon(khuon: &Value, bang: &mut Bang, duong: &Duong) {
    ghi_khuon_trong(khuon, khuon, bang, duong, &mut Vec::new(), &mut 0);
}

/// `$defs`/`definitions` không tự ghi đường ở gốc: chỉ ghi khi có `$ref` dùng tới,
/// tại đúng đường của nơi dùng. `dang` giữ tên các `$ref` đang mở trên đường đi (không theo đường thuộc tính, nên cây đệ quy hai nhánh
/// không nhân đôi lượt duyệt); `dem` là trần tổng số nút đã duyệt.
fn ghi_khuon_trong(khuon: &Value, goc: &Value, bang: &mut Bang, duong: &Duong, dang: &mut Vec<String>, dem: &mut usize) {
    *dem += 1;
    if *dem > 50_000 {
        return;
    }
    let Some(o) = khuon.as_object() else { return };
    for (k, x) in o {
        match k.as_str() {
            "const" | "default" | "example" => bang.ghi_gioi_han(x, khuon, duong),
            "enum" | "examples" => {
                for muc in x.as_array().into_iter().flatten() {
                    bang.ghi_gioi_han(muc, khuon, duong);
                }
            }
            "$ref" => {
                // `$ref` đang mở thì không mở lại, dù đường thuộc tính đã dài thêm; trần độ sâu giữ cho chuỗi tham chiếu khác nhau.
                if let Some(tham) = x.as_str()
                    && dang.len() < 32
                    && !dang.iter().any(|r| r == tham)
                    && let Some(duong_dan) = tham.strip_prefix('#')
                {
                    // Giải mã mảnh URI trước khi tra JSON Pointer, như lúc che tham chiếu.
                    let b = duong_dan.as_bytes();
                    let mut byte = Vec::new();
                    let mut i = 0;
                    while i < b.len() {
                        if b[i] == b'%' && i + 2 < b.len() && b[i + 1].is_ascii_hexdigit() && b[i + 2].is_ascii_hexdigit()
                            && let Ok(n) = u8::from_str_radix(&duong_dan[i + 1..i + 3], 16)
                        {
                            byte.push(n);
                            i += 3;
                        } else {
                            byte.push(b[i]);
                            i += 1;
                        }
                    }
                    if let Some(dich) = goc.pointer(&String::from_utf8_lossy(&byte)) {
                        dang.push(tham.to_owned());
                        ghi_khuon_trong(dich, goc, bang, duong, dang, dem);
                        dang.pop();
                    }
                }
            }
            "$defs" | "definitions" => {}
            "properties" => {
                for (ten, muc) in x.as_object().into_iter().flatten() {
                    ghi_khuon_trong(muc, goc, bang, &duong.con(ten), dang, dem);
                }
            }
            "dependentSchemas" | "patternProperties" => {
                for (_, muc) in x.as_object().into_iter().flatten() {
                    ghi_khuon_trong(muc, goc, bang, duong, dang, dem);
                }
            }
            "items" | "prefixItems" => {
                if let Some(ds) = x.as_array() {
                    for (i, muc) in ds.iter().enumerate() {
                        ghi_khuon_trong(muc, goc, bang, &duong.muc(Some(i)), dang, dem);
                    }
                } else {
                    ghi_khuon_trong(x, goc, bang, &duong.muc(None), dang, dem);
                }
            }
            "allOf" | "anyOf" | "oneOf" => {
                for muc in x.as_array().into_iter().flatten() {
                    ghi_khuon_trong(muc, goc, bang, duong, dang, dem);
                }
            }
            "additionalProperties" | "contains" | "not" | "if" | "then" | "else" => ghi_khuon_trong(x, goc, bang, duong, dang, dem),
            _ => {}
        }
    }
}

fn ghi_gioi_han(than: &Value, bang: &mut Bang) {
    let ham: Vec<&Value> = than["tools"].as_array().into_iter().flatten().map(|t| &t["function"])
        .chain(than["functions"].as_array().into_iter().flatten()).collect();
    bang.da_gom = true;
    for f in &ham {
        ghi_khuon(&f["parameters"], bang, &Duong::ham(f["name"].as_str().unwrap_or("")));
    }
    ghi_khuon(&than["response_format"]["json_schema"]["schema"], bang, &Duong::default());
    for m in than["messages"].as_array().into_iter().flatten() {
        let goi = m["tool_calls"].as_array().into_iter().flatten().map(|t| &t["function"])
            .chain(m.get("function_call"));
        for f in goi {
            if let Some(s) = f["arguments"].as_str()
                && let Ok(v) = serde_json::from_str::<Value>(s)
            {
                let khuon = ham.iter().find(|h| h["name"] == f["name"]).map_or(&Value::Null, |h| &h["parameters"]);
                bang.ghi_gioi_han(&v, khuon, &Duong::ham(f["name"].as_str().unwrap_or("")));
            }
        }
    }
}

/// Định danh công cụ phải khớp giữa khai báo, lịch sử và lựa chọn.
fn dinh_danh_cong_cu(duong: &[&str]) -> bool {
    matches!(duong,
        ["messages", "tool_calls", "id" | "type"]
        | ["messages", "tool_calls", "function", "name"]
        | ["messages", "function_call", "name"]
        | ["tools" | "tool_choice", "type"]
        | ["tools" | "tool_choice", "function", "name"]
        | ["functions" | "function_call", "name"]
        | ["tool_choice", "allowed_tools", "mode"]
        | ["tool_choice", "allowed_tools", "tools", "type" | "name"]
        | ["tool_choice", "allowed_tools", "tools", "function", "name"]
    )
}

/// Tham chiếu nội bộ: che từng thành phần của JSON Pointer như tên thuộc tính nó trỏ tới, không che nguyên chuỗi.
fn che_tham_chieu(s: &str, bang: &mut Bang) -> String {
    let Some(tho) = s.strip_prefix('#') else { return bang.che_giai_ma(s) };
    // Giải mã mảnh URI trước khi tách và giải thoát JSON Pointer.
    let b = tho.as_bytes();
    let mut byte = Vec::new();
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() && b[i + 1].is_ascii_hexdigit() && b[i + 2].is_ascii_hexdigit()
            && let Ok(n) = u8::from_str_radix(&tho[i + 1..i + 3], 16)
        {
            byte.push(n);
            i += 3;
        } else {
            byte.push(b[i]);
            i += 1;
        }
    }
    let giai = String::from_utf8_lossy(&byte);
    let mut ra = String::new();
    if let Some(duong) = giai.strip_prefix('/') {
        for phan in duong.split('/') {
            ra.push('/');
            let ten = phan.replace("~1", "/").replace("~0", "~");
            let moi = bang.che_giai_ma(&ten);
            ra.push_str(&moi.replace('~', "~0").replace('/', "~1"));
        }
    } else {
        ra = bang.che_giai_ma(&giai);
    }
    if ra == giai {
        return s.to_owned();
    }
    let mut ma = "#".to_string();
    for b in ra.bytes() {
        if b.is_ascii_alphanumeric() || b"-._~!$&'()*+,;=:@/?[]".contains(&b) {
            ma.push(char::from(b));
        } else {
            ma.push_str(&format!("%{b:02X}"));
        }
    }
    ma
}

/// Hằng số của chính nút và các nhánh tổ hợp áp lên cùng một giá trị.
fn gom_hang_so(v: &Value, ra: &mut Vec<Value>) {
    if let Some(x) = v.get("const") {
        ra.push(x.clone());
    }
    ra.extend(v["enum"].as_array().into_iter().flatten().cloned());
    for k in ["allOf", "anyOf", "oneOf"] {
        for muc in v[k].as_array().into_iter().flatten() {
            gom_hang_so(muc, ra);
        }
    }
}

/// Bỏ ràng buộc chuỗi mà nhãn thay thế không thoả, kể cả trong nhánh tổ hợp của nút.
fn no_rang_buoc(v: &mut Value, chu: &[String]) {
    if chu.is_empty() {
        return;
    }
    let bo_mau = v["pattern"].as_str().is_some_and(|mau| {
        regex::Regex::new(mau).map_or(true, |r| chu.iter().any(|s| !r.is_match(s)))
    });
    let bo_ngan = v["minLength"].as_u64().is_some_and(|n| chu.iter().any(|s| (s.chars().count() as u64) < n));
    let bo_dai = v["maxLength"].as_u64().is_some_and(|n| chu.iter().any(|s| (s.chars().count() as u64) > n));
    if let Some(o) = v.as_object_mut() {
        // Nhãn không phải email, ngày, uuid… nên `format` cũ không còn giá trị nào thoả cùng hằng số.
        o.remove("format");
        if bo_mau {
            o.remove("pattern");
        }
        if bo_ngan {
            o.remove("minLength");
        }
        if bo_dai {
            o.remove("maxLength");
        }
    }
    for k in ["allOf", "anyOf", "oneOf"] {
        if let Some(ds) = v.get_mut(k).and_then(Value::as_array_mut) {
            for muc in ds {
                no_rang_buoc(muc, chu);
            }
        }
    }
}

/// Nhãn dài hơn giới hạn ở nút `$ref` dùng chung: miễn đúng nhãn ấy khỏi tham chiếu tại chỗ áp,
/// không sửa nút dùng chung cho các nơi khác. Chỉ đi theo `allOf` (ràng buộc cùng áp lên một giá trị).
fn no_tham_chieu_dai(v: &mut Value, chu: &[String]) {
    let Some(o) = v.as_object_mut() else { return };
    if let Some(ds) = o.get_mut("allOf").and_then(Value::as_array_mut) {
        for muc in ds {
            no_tham_chieu_dai(muc, chu);
        }
    }
    let mut mien = Vec::new();
    for k in ["$ref", "$dynamicRef"] {
        if let Some(tham) = o.remove(k) {
            mien.push(json!({"anyOf": [{(k): tham}, {"enum": chu}]}));
        }
    }
    if mien.is_empty() {
        return;
    }
    let mut ds = match o.remove("allOf") {
        Some(Value::Array(ds)) => ds,
        Some(khac) => vec![khac],
        None => Vec::new(),
    };
    ds.extend(mien);
    o.insert("allOf".into(), Value::Array(ds));
}

/// Giữ các ràng buộc còn chấp nhận được giá trị sau khi che.
fn che_khuon(v: &mut Value, bang: &mut Bang) {
    let mut truoc = Vec::new();
    gom_hang_so(v, &mut truoc);
    let ngan = v.get("minLength").cloned();
    let dai = v.get("maxLength").cloned();
    che_nut_khuon(v, bang);
    let mut sau = Vec::new();
    gom_hang_so(v, &mut sau);
    if truoc == sau {
        return;
    }
    let chu: Vec<String> = sau.iter().filter_map(Value::as_str).map(str::to_owned).collect();
    let doi: Vec<String> = truoc.iter().zip(&sau).filter(|(t, s)| t != s).filter_map(|(_, s)| s.as_str()).map(str::to_owned).collect();
    let giu_ngan = ngan.as_ref().and_then(Value::as_u64).is_some_and(|n| chu.iter().all(|s| s.chars().count() as u64 >= n));
    let giu_dai = dai.as_ref().and_then(Value::as_u64).is_some_and(|n| chu.iter().all(|s| s.chars().count() as u64 <= n));
    no_rang_buoc(v, &chu);
    if let Some(o) = v.as_object_mut() {
        if giu_ngan && let Some(n) = ngan {
            o.insert("minLength".into(), n);
        }
        if giu_dai && let Some(n) = dai {
            o.insert("maxLength".into(), n);
        }
    }
    if !doi.is_empty() {
        no_tham_chieu_dai(v, &doi);
    }
}

/// Chỉ diễn giải từ khoá ở nút khuôn, không diễn giải tên thuộc tính như từ khoá.
fn che_nut_khuon(v: &mut Value, bang: &mut Bang) {
    let Value::Object(o) = v else {
        if let Value::Array(a) = v {
            a.iter_mut().for_each(|x| che_khuon(x, bang));
        }
        return;
    };
    let mut hang_so_doi = false;
    for (k, x) in o.iter_mut() {
        match k.as_str() {
            "type" => {
                let mut che_kieu = |v: &mut Value| {
                    if let Value::String(s) = v
                        && !matches!(s.as_str(), "object" | "array" | "string" | "number" | "integer" | "boolean" | "null")
                    {
                        *s = bang.che_giai_ma(s);
                    }
                };
                if let Value::Array(a) = x {
                    a.iter_mut().for_each(che_kieu);
                } else {
                    che_kieu(x);
                }
            }
            "$schema" if x.as_str().is_some_and(|s| {
                s.strip_prefix("https://").or_else(|| s.strip_prefix("http://"))
                    .is_some_and(|d| d == "json-schema.org" || d.starts_with("json-schema.org/"))
            }) => {}
            "$ref" | "$dynamicRef" => {
                if let Value::String(s) = x {
                    *s = che_tham_chieu(s, bang);
                }
            }
            "pattern" => {
                if let Value::String(s) = x {
                    *s = bang.che_mau(s);
                }
            }
            "properties" | "$defs" | "definitions" | "dependentSchemas" | "patternProperties" => {
                if let Value::Object(ds) = x {
                    for (ten, mut muc) in std::mem::take(ds) {
                        let moi = if k == "patternProperties" { bang.che_mau(&ten) } else { bang.che_giai_ma(&ten) };
                        che_khuon(&mut muc, bang);
                        ds.insert(moi, muc);
                    }
                }
            }
            "items" | "prefixItems" | "additionalItems" | "additionalProperties" | "unevaluatedProperties"
            | "unevaluatedItems" | "propertyNames" | "contains" | "allOf" | "anyOf" | "oneOf"
            | "not" | "if" | "then" | "else" | "contentSchema" => che_khuon(x, bang),
            "const" | "enum" => {
                let goc = x.clone();
                if k == "enum" && let Value::Array(ds) = x {
                    ds.iter_mut().for_each(|muc| bang.che_doi_so(muc, ""));
                } else {
                    bang.che_doi_so(x, "");
                }
                hang_so_doi |= *x != goc;
            }
            "default" | "example" => bang.che_doi_so(x, ""),
            "examples" if x.is_array() => {
                for muc in x.as_array_mut().into_iter().flatten() {
                    bang.che_doi_so(muc, "");
                }
            }
            _ if x.is_string() || x.is_array() || x.is_object() => bang.che_doi_so(x, ""),
            _ => {}
        }
    }
    // Nhãn dài ngắn khác giá trị thật: giữ giới hạn độ dài thì không chuỗi nào thoả cả hai.
    if hang_so_doi {
        o.remove("maxLength");
        o.remove("minLength");
    }
}

/// Chỉ phần dữ liệu base64 của `data:` được giữ nguyên; đầu URI và chữ quanh nó vẫn qua bộ che.
fn che_chu_co_data(s: &str, bang: &mut Bang) -> String {
    let mut ra = String::new();
    let mut con = s;
    loop {
        let Some(dau_data) = con.find("data:") else {
            ra.push_str(&bang.che_giai_ma(con));
            break;
        };
        let Some(vi_tri) = con[dau_data..].find(";base64,").map(|i| dau_data + i) else {
            ra.push_str(&bang.che_giai_ma(con));
            break;
        };
        let dau = &con[..vi_tri];
        // Đầu URI không có khoảng trắng hay dấu nháy; có thì đây chỉ là chữ thường nhắc tới `data:`.
        if dau[dau_data..].contains(|c: char| c.is_whitespace() || matches!(c, '"' | '\'' | '<' | '>')) {
            let het = dau_data + "data:".len();
            ra.push_str(&bang.che_giai_ma(&con[..het]));
            con = &con[het..];
            continue;
        }
        let sau = &con[vi_tri + ";base64,".len()..];
        let dai = sau.bytes().take_while(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/' | b'=' | b'-' | b'_')).count();
        // «10.0.0.27», «0901234567»: chữ thường mượn đầu `data:`. Dữ liệu thật không dính tiếp dấu câu rồi chữ, và không chỉ toàn số.
        let mut ke = sau[dai..].chars();
        let dinh_tiep = match ke.next() {
            Some('@') => true,
            Some('.' | ':' | '%') => ke.next().is_some_and(char::is_alphanumeric),
            _ => false,
        };
        if dai == 0 || dinh_tiep || sau[..dai].bytes().all(|b| b.is_ascii_digit()) {
            // Không phải dữ liệu base64 thật: che cả đoạn như chữ thường.
            ra.push_str(&bang.che_giai_ma(con));
            break;
        }
        ra.push_str(&bang.che_giai_ma(dau));
        ra.push_str(";base64,");
        ra.push_str(&sau[..dai]);
        con = &sau[dai..];
    }
    ra
}

/// Che chữ trong thân chat, giữ các trường điều khiển và dữ liệu tệp.
fn che_than(v: &mut Value, bang: &mut Bang, duong: &[&str]) {
    if matches!(duong,
        ["tools", "function", "parameters"]
        | ["functions", "parameters"]
        | ["response_format", "json_schema", "schema"]
    ) {
        che_khuon(v, bang);
        return;
    }
    if duong == ["metadata"] {
        bang.che_doi_so(v, "");
        return;
    }
    match v {
        Value::String(s) => {
            if dinh_danh_cong_cu(duong) || matches!(duong,
                ["model" | "tool_choice" | "function_call" | "service_tier" | "reasoning_effort" | "modalities"]
                | ["messages", "role" | "name" | "tool_call_id"]
                | ["messages", "content", "type" | "image_url"]
                | ["messages", "content", "image_url", "url" | "detail"]
                | ["messages", "content", "input_audio", "data" | "format"]
                | ["messages", "content", "file", "file_data" | "file_id"]
                | ["response_format", "type"]
                | ["response_format", "json_schema", "name"]
                | ["audio", "voice" | "format"]
                | ["messages", "reasoning_details", "data" | "id" | "format" | "type"]
                // Chữ ký suy luận phải về đúng nguyên văn cho nơi đã cấp, đổi một ký tự là bị từ chối.
                | [.., "thought_signature" | "signature" | "encrypted_content"]
            )
            {
                return;
            }
            let la_doi_so = matches!(duong,
                ["messages", "tool_calls", "function", "arguments"]
                | ["messages", "function_call", "arguments"]
            );
            if la_doi_so {
                *s = bang.che_chuoi_doi_so(s);
            } else {
                *s = che_chu_co_data(s, bang);
            }
        }
        // Phần tử mảng vẫn thuộc cùng đường dẫn giao thức.
        Value::Array(a) => {
            bang.che_mang(a, |b, x| che_than(x, b, duong));
        }
        Value::Object(o) => {
            for (k, x) in o {
                let mut con = duong.to_vec();
                con.push(k.as_str());
                che_than(x, bang, &con);
            }
        }
        _ => {}
    }
}

/// Lọc thân của một lượt trò chuyện. Trả bảng nhãn để điền lại câu trả lời.
fn loc_chat(than: &mut Value, cd: &CaiDat) -> Result<Bang, LoiApi> {
    let mut bang = Bang::moi(&cd.tu_rieng);
    bang.noi_dung_json = crate::hop_dong_json::doc_yeu_cau(than).is_some();
    if !cd.tep_ra_ngoai {
        for m in than["messages"].as_array().into_iter().flatten() {
            for p in m["content"].as_array().into_iter().flatten() {
                if !matches!(p["type"].as_str(), Some("text" | "refusal")) {
                    return Err(cam_tep());
                }
            }
        }
    }
    go_anh(than)?;
    if cd.che_chu {
        ghi_nhan_san(than, &mut bang);
        ghi_gioi_han(than, &mut bang);
        che_than(than, &mut bang, &[]);
        if bang.thieu_so {
            return Err(LoiApi::new(400, "Không thể che số riêng mà vẫn đúng khuôn dữ liệu.", Some("invalid_request_error"), Some("privacy_blocked")));
        }
    }
    if !bang.trong()
        && let Some(ds) = than.get_mut("messages").and_then(Value::as_array_mut)
    {
        match ds.first_mut().filter(|m| m["role"] == "system").and_then(|m| m.get_mut("content")) {
            Some(Value::String(s)) => *s = format!("{s}\n\n{DAN}"),
            _ => ds.insert(0, json!({"role": "system", "content": DAN})),
        }
    }
    Ok(bang)
}

fn loc_tep(yc: &mut YeuCauTep, cd: &CaiDat) -> Result<(), LoiApi> {
    if !cd.tep_ra_ngoai && !yc.tep.is_empty() {
        return Err(cam_tep());
    }
    for t in &mut yc.tep {
        t.du_lieu = anh::go(std::mem::take(&mut t.du_lieu)).map_err(anh_hong)?;
    }
    Ok(())
}

/// Thân không phải trò chuyện (vẽ ảnh, nhúng, đọc): giữ nguyên chữ, vì nhãn sẽ bị đọc to hay vẽ ra; chỉ lọc ảnh.
fn loc_khac(than: &mut Value, cd: &CaiDat) -> Result<(), LoiApi> {
    fn co_anh(v: &Value) -> bool {
        match v {
            Value::String(s) => s.starts_with("data:"),
            Value::Array(a) => a.iter().any(co_anh),
            Value::Object(o) => o.values().any(co_anh),
            _ => false,
        }
    }
    if !cd.tep_ra_ngoai && co_anh(than) {
        return Err(cam_tep());
    }
    go_anh(than)
}

/// Gỡ ảnh lớn tốn CPU nên chạy ngoài luồng phục vụ.
async fn ngoai_luong<T: Send + 'static>(f: impl FnOnce() -> Result<T, LoiApi> + Send + 'static) -> Result<T, LoiApi> {
    tokio::task::spawn_blocking(f).await.unwrap_or_else(|_| Err(LoiApi::new(500, "Không chuẩn bị được nội dung gửi AI.", Some("server_error"), Some("internal_error"))))
}

/// `json`: khách xin `response_format`, nội dung câu trả lời là JSON (luồng SSE cần biết trước; câu trả lời trọn thì
/// `dien_gia_tri` tự nhận chuỗi là JSON).
fn dien_tho(bang: &Bang, raw: Vec<u8>, json: bool) -> Vec<u8> {
    if bang.trong() {
        return raw;
    }
    if let Ok(mut v) = serde_json::from_slice::<Value>(&raw) {
        bang.dien_gia_tri(&mut v);
        return v.to_string().into_bytes();
    }
    let mut l = DienLuong::moi_json(bang.clone(), json);
    let mut ra = l.khuc(&raw);
    ra.extend(l.ket());
    ra
}

fn dien_luong(bang: Bang, luong: LuongByte, json: bool) -> LuongByte {
    if bang.trong() {
        return luong;
    }
    Box::pin(futures_util::stream::unfold(Some((luong, DienLuong::moi_json(bang, json))), |tt| async move {
        let (mut luong, mut d) = tt?;
        match luong.next().await {
            Some(Ok(b)) => Some((Ok(d.khuc(&b).into()), Some((luong, d)))),
            Some(Err(e)) => Some((Err(e), None)),
            None => Some((Ok(d.ket().into()), None)).filter(|(r, _): &(Result<axum::body::Bytes, std::io::Error>, _)| r.as_ref().is_ok_and(|b| !b.is_empty())),
        }
    }))
}

/// Đếm ký tự nội dung, không tính vỏ JSON, mã lời gọi hay dữ liệu ảnh.
fn dem_chu(m: &Value) -> usize {
    let dem = |v: &Value| v.as_str().map_or(0, |s| s.chars().count());
    let mut n = dem(&m["content"]) + dem(&m["refusal"]) + dem(&m["reasoning_content"]);
    for p in m["content"].as_array().into_iter().flatten() {
        n += dem(&p["text"]) + dem(&p["refusal"]);
    }
    for t in m["tool_calls"].as_array().into_iter().flatten() {
        n += dem(&t["function"]["name"]) + dem(&t["function"]["arguments"]);
    }
    n
}

fn dem_vao(than: &Value) -> usize {
    let mut n: usize = than["messages"].as_array().into_iter().flatten().map(dem_chu).sum();
    if than["tool_choice"] != "none"
        && let Some(tools) = than["tools"].as_array().filter(|a| !a.is_empty())
    {
        n += Value::Array(tools.clone()).to_string().chars().count();
    }
    n
}

fn uoc_tinh(vao: usize, ra: usize) -> Value {
    let vao = vao.div_ceil(4).max(1);
    let ra = ra.div_ceil(4).max(1);
    json!({"prompt_tokens": vao, "completion_tokens": ra, "total_tokens": vao + ra, "uoc_tinh": true})
}

fn usage_json(raw: Vec<u8>, than: &Value) -> Vec<u8> {
    let Ok(mut v) = serde_json::from_slice::<Value>(&raw) else { return raw };
    if !v["usage"].is_null() {
        return raw;
    }
    let Some(ds) = v["choices"].as_array() else { return raw };
    let ra = ds.iter().map(|c| dem_chu(&c["message"])).sum();
    v["usage"] = uoc_tinh(dem_vao(than), ra);
    serde_json::to_vec(&v).unwrap_or(raw)
}

/// Đếm trên nội dung đã điền lại, không giữ cả câu trả lời trong bộ nhớ.
struct DemLuong {
    vao: usize,
    ra: usize,
    da_co: bool,
    mau: Value,
    doc: crate::doc_sse::SuKien,
    /// Dòng chưa đủ của khúc trước: nguồn chuyển byte thô có thể cắt ở bất cứ đâu, kể cả giữa `[DONE]`.
    do_dang: Vec<u8>,
}

impl DemLuong {
    fn moi(than: &Value) -> Self {
        Self {
            vao: dem_vao(than),
            ra: 0,
            da_co: false,
            mau: json!({"object": "chat.completion.chunk", "choices": []}),
            doc: crate::doc_sse::SuKien::default(),
            do_dang: Vec::new(),
        }
    }

    fn nhan(&mut self, v: Value) {
        if !v["usage"].is_null() {
            self.da_co = true;
        }
        for k in ["id", "created", "model", "system_fingerprint"] {
            if !v[k].is_null() {
                self.mau[k] = v[k].clone();
            }
        }
        for c in v["choices"].as_array().into_iter().flatten() {
            self.ra += dem_chu(&c["delta"]);
        }
    }

    /// Trả các dòng đã đủ, chèn số đếm ngay trước `[DONE]` khi nguồn không tự báo.
    fn khuc(&mut self, b: &[u8]) -> Vec<u8> {
        let mut vao = std::mem::take(&mut self.do_dang);
        vao.extend_from_slice(b);
        if self.da_co {
            return vao;
        }
        self.do_dang = vao.split_off(vao.iter().rposition(|c| *c == b'\n').map_or(0, |i| i + 1));
        let mut ra = Vec::with_capacity(vao.len() + 256);
        let mut ds = Vec::new();
        for dong in vao.split_inclusive(|c| *c == b'\n') {
            let d = dong.trim_ascii();
            let xong = d.strip_prefix(b"data:").is_some_and(|s| s.trim_ascii() == b"[DONE]");
            self.doc.nhan(if xong { b"" } else { d }, &mut ds);
            for v in ds.drain(..) {
                self.nhan(v);
            }
            if xong && !self.da_co {
                self.da_co = true;
                self.mau["usage"] = uoc_tinh(self.vao, self.ra);
                ra.extend_from_slice(format!("data: {}\n\n", self.mau).as_bytes());
            }
            ra.extend_from_slice(dong);
        }
        if self.da_co {
            ra.append(&mut self.do_dang);
        }
        ra
    }

    /// Nguồn hết mà dòng cuối không có dấu xuống dòng.
    fn ket(&mut self) -> Vec<u8> {
        if self.do_dang.is_empty() { Vec::new() } else { self.khuc(b"\n") }
    }
}

/// Giữ số liệu cho sổ trước khi đổi JSON sang SSE không kèm `usage`.
fn phat_json(raw: Vec<u8>, than: &Value, stream: bool) -> PhanHoiChat {
    if stream {
        let kem = than["stream_options"]["include_usage"] == true;
        if !kem && let Ok(v) = serde_json::from_slice::<Value>(&raw) {
            luong_dung::nhan_usage()(&v["usage"]);
        }
        if let Some(ds) = crate::hop_dong_json::thanh_sse(&raw, kem) {
            return PhanHoiChat::Sse(ds);
        }
    }
    PhanHoiChat::Json(raw)
}

fn usage_dem(ph: PhanHoiChat, than: &Value, stream: bool) -> PhanHoiChat {
    let kem = than["stream_options"]["include_usage"] == true;
    match ph {
        PhanHoiChat::Json(raw) if !stream => PhanHoiChat::Json(usage_json(raw, than)),
        PhanHoiChat::Json(raw) if kem => {
            let raw = usage_json(raw, than);
            match crate::hop_dong_json::thanh_sse(&raw, true) {
                Some(ds) => PhanHoiChat::Sse(ds),
                None => PhanHoiChat::Json(raw),
            }
        }
        PhanHoiChat::Sse(mut ds) if kem => {
            let mut dem = DemLuong::moi(than);
            for b in &mut ds {
                *b = dem.khuc(b);
            }
            ds.push(dem.ket());
            ds.retain(|b| !b.is_empty());
            PhanHoiChat::Sse(ds)
        }
        ph => ph,
    }
}

fn usage_luong(kq: KetQuaLuong, than: &Value) -> KetQuaLuong {
    match kq {
        KetQuaLuong::Dem(ph) => KetQuaLuong::Dem(usage_dem(ph, than, true)),
        KetQuaLuong::Luong(l) if than["stream_options"]["include_usage"] == true => {
            let tt = (l, DemLuong::moi(than), false);
            KetQuaLuong::Luong(Box::pin(futures_util::stream::unfold(tt, |(mut l, mut dem, mut het)| async move {
                while !het {
                    let ra = match l.next().await {
                        Some(Ok(b)) => dem.khuc(&b),
                        Some(Err(e)) => return Some((Err(e), (l, dem, true))),
                        None => {
                            het = true;
                            dem.ket()
                        }
                    };
                    if !ra.is_empty() {
                        return Some((Ok(ra.into()), (l, dem, het)));
                    }
                }
                None
            })))
        }
        kq => kq,
    }
}

/// Đọc số liệu và kết cục SSE trước khi bổ sung số ước lượng cho khách.
#[derive(Default)]
struct KetLuong {
    doc: crate::doc_sse::SuKien,
    do_dang: Vec<u8>,
    vua_cr: bool,
    ma: Option<u16>,
    vao: usize,
    ra: usize,
    da_co_usage: bool,
    da_uoc: bool,
}

impl KetLuong {
    fn moi(than: &Value) -> Self {
        Self { vao: dem_vao(than), ..Self::default() }
    }

    fn uoc_cho_so(&mut self, bc: &BaoCao) {
        if self.ma == Some(200) && !self.da_co_usage && !self.da_uoc {
            self.da_uoc = true;
            bc.nhan_usage(&uoc_tinh(self.vao, self.ra));
        }
    }
}

impl KetLuong {
    fn khuc(&mut self, b: &[u8], bc: &BaoCao) {
        if self.ma.is_some() {
            return;
        }
        let mut ds = Vec::new();
        for &c in b {
            // CRLF là một dấu xuống dòng, kể cả khi bị cắt giữa hai khúc.
            let vua_cr = std::mem::replace(&mut self.vua_cr, c == b'\r');
            if vua_cr && c == b'\n' {
                continue;
            }
            if !matches!(c, b'\r' | b'\n') {
                self.do_dang.push(c);
                continue;
            }
            let d = self.do_dang.trim_ascii();
            let xong = d.strip_prefix(b"data:").is_some_and(|s| s.trim_ascii() == b"[DONE]");
            if d.strip_prefix(b"event:").is_some_and(|s| s.trim_ascii() == b"error") {
                self.ma = Some(502);
                break;
            }
            self.doc.nhan(if xong { b"" } else { d }, &mut ds);
            for v in ds.drain(..) {
                if !v["usage"].is_null() {
                    self.da_co_usage = true;
                }
                bc.nhan_usage(&v["usage"]);
                for c in v["choices"].as_array().into_iter().flatten() {
                    self.ra += dem_chu(&c["delta"]);
                }
                if !v["error"].is_null() {
                    self.ma = Some(502);
                }
            }
            self.do_dang.clear();
            if xong || self.ma.is_some() {
                self.ma.get_or_insert(200);
                self.uoc_cho_so(bc);
                break;
            }
        }
    }

    fn ket(&mut self, bc: &BaoCao) -> u16 {
        self.khuc(b"\n\n", bc);
        self.ma.unwrap_or(502)
    }
}

fn ma_chat(ph: &PhanHoiChat, bc: &BaoCao, than: &Value) -> u16 {
    match ph {
        PhanHoiChat::Json(raw) => {
            if let Ok(v) = serde_json::from_slice::<Value>(raw) {
                if !v["error"].is_null() {
                    return 502;
                }
                if v["usage"].is_null() {
                    if let Some(ds) = v["choices"].as_array() {
                        let ra = ds.iter().map(|c| dem_chu(&c["message"])).sum();
                        bc.nhan_usage(&uoc_tinh(dem_vao(than), ra));
                    }
                } else {
                    bc.nhan_usage(&v["usage"]);
                }
            }
            200
        }
        PhanHoiChat::Sse(ds) => {
            let mut ket = KetLuong::moi(than);
            for b in ds {
                ket.khuc(b, bc);
            }
            ket.ket(bc)
        }
    }
}

/// Lấy báo cáo ra đúng một lần, kể cả khi khách bỏ luồng chưa đọc.
struct SoLuong {
    state: AppState,
    module: String,
    bc: Option<BaoCao>,
    ket: KetLuong,
}

impl SoLuong {
    fn ghi(&mut self, ma: u16) -> Option<tokio::task::JoinHandle<()>> {
        let bc = self.bc.take()?;
        let (state, module) = (self.state.clone(), self.module.clone());
        let rt = tokio::runtime::Handle::try_current().ok()?;
        Some(rt.spawn(async move {
            luong_dung::ghi_kn(&state, &module, "chat", bc, ma, None).await;
        }))
    }
}

impl Drop for SoLuong {
    fn drop(&mut self) {
        drop(self.ghi(499));
    }
}

fn ghi_luong(l: LuongByte, state: AppState, module: String, bc: BaoCao, than: &Value) -> LuongByte {
    let so = SoLuong { state, module, bc: Some(bc), ket: KetLuong::moi(than) };
    Box::pin(futures_util::stream::unfold((l, so), |(mut l, mut so)| async move {
        let khuc = l.next().await;
        if let Some(bc) = &so.bc {
            let ma = match &khuc {
                Some(Ok(b)) => {
                    so.ket.khuc(b, bc);
                    so.ket.ma
                }
                Some(Err(_)) => Some(502),
                None => Some(so.ket.ket(bc)),
            };
            if let Some(ma) = ma
                && let Some(ghi) = so.ghi(ma)
            {
                let _ = ghi.await;
            }
        }
        khuc.map(|b| (b, (l, so)))
    }))
}

/// Một nhà cung cấp dựng sẵn đã đặt sau cổng riêng tư.
pub(crate) struct CongRa {
    trong: Arc<dyn NhaCungCapChat>,
    cd: Result<CaiDat, LoiApi>,
    /// Để ghi sổ lượng dùng theo tài khoản (`crate::luong_dung`) sau mỗi lượt.
    state: AppState,
    module: String,
}

/// Mọi lượt gọi của người dùng tới nhà cung cấp dựng sẵn phải lấy qua đây.
pub(crate) fn cong_ra(state: &AppState, id: &str) -> Option<CongRa> {
    let trong = state.nha_cung_cap.tim(id)?;
    Some(CongRa { trong, cd: doc(state), state: state.clone(), module: id.to_owned() })
}

impl CongRa {
    async fn loc_chat(self, than: &Value) -> Result<(Arc<dyn NhaCungCapChat>, Value, Bang), LoiApi> {
        let (cd, mut than) = (self.cd?, than.clone());
        if !self.trong.nhan_pdf() {
            than = crate::tep_dinh_kem::pdf_thanh_chu(than).await?;
        }
        let (than, bang) = ngoai_luong(move || loc_chat(&mut than, &cd).map(|b| (than, b))).await?;
        Ok((self.trong, than, bang))
    }

    /// Chạy một lượt gọi nhà cung cấp rồi ghi sổ lượng dùng cho tài khoản nó báo đã phục vụ.
    async fn ghi_so<T>(state: AppState, module: String, kn: &str, f: impl std::future::Future<Output = Result<T, LoiApi>>, ma_ok: impl Fn(&T, &BaoCao) -> (u16, Option<i64>)) -> Result<T, LoiApi> {
        let (kq, bc) = luong_dung::trong_luot(async move {
            luong_dung::dat_kha_nang(kn);
            f.await
        }).await;
        let (ma, hoi_sau) = match &kq {
            Ok(t) => ma_ok(t, &bc),
            Err(e) => ma_loi(e),
        };
        luong_dung::ghi_kn(&state, &module, kn, bc, ma, hoi_sau).await;
        kq
    }

    pub(crate) async fn chat(self, than: &Value, stream: bool) -> Result<PhanHoiChat, LoiApi> {
        // Nhà cung cấp dựng sẵn đều ở ngoài nhà: lượt đã khoá thì chặn ngay tại biên, trước khi gửi nội dung nào.
        // Kiểm lúc gọi chứ không lúc lấy cổng, nên cổng lấy trước khi bật dấu vẫn bị chặn.
        chi_trong_nha::kiem_dich(false)?;
        let (state, module) = (self.state.clone(), self.module.clone());
        let ph = Self::ghi_so(state, module, "chat", self.chat_trong(than, stream), |ph, bc| (ma_chat(ph, bc, than), None)).await?;
        // Chỉ bổ sung số ước lượng sau khi đã ghi sổ.
        Ok(usage_dem(ph, than, stream))
    }

    fn can_dich_cong_cu(&self, than: &Value) -> bool {
        cong_cu_gia_lap::can_dich(than) && !self.trong.cong_cu_goc(than["model"].as_str().unwrap_or(""))
    }

    /// Model tạo ảnh hay video không gọi công cụ: lời dặn sẽ lẫn vào lời tả ảnh, nên chỉ bỏ `tools`.
    fn goi_cong_cu(&self, than: &Value) -> bool {
        let model = than["model"].as_str().unwrap_or("");
        let ten = |id: &str| id.strip_prefix(self.trong.tien_to()).and_then(|r| r.strip_prefix('/')).unwrap_or(id).to_owned();
        cong_cu_gia_lap::can_goi(than)
            && self.trong.danh_sach_models().iter().find(|m| ten(&m.id) == ten(model)).is_none_or(|m| m.kha_nang.iter().any(|k| k == "chat"))
    }

    async fn chat_trong(self, than: &Value, stream: bool) -> Result<PhanHoiChat, LoiApi> {
        let dich = self.can_dich_cong_cu(than);
        if dich && self.goi_cong_cu(than) {
            return self.chat_cong_cu(than, stream).await;
        }
        let yc = YeuCau::doc(than);
        let da_dich = dich.then(|| cong_cu_gia_lap::dich(than, false).0);
        let than = da_dich.as_ref().unwrap_or(than);
        if let Some(khuon) = crate::hop_dong_json::doc_yeu_cau(than).filter(|_| !self.trong.bao_dam_response_format(than["model"].as_str().unwrap_or(""))) {
            return self.chat_json(than, khuon, stream, yc).await;
        }
        let json = crate::hop_dong_json::doc_yeu_cau(than).is_some();
        let (ncc, than, bang) = self.loc_chat(than).await?;
        // Kiểm lại sát lúc gửi: dấu có thể vừa bật trong lúc chờ lọc nội dung.
        chi_trong_nha::kiem_dich(false)?;
        // Làm sạch TRƯỚC khi điền: chữ thật của người dùng không bao giờ bị xét là thẻ.
        Ok(match sach_dau_ra::gom(ncc.chat(&than, stream).await?, yc) {
            PhanHoiChat::Json(raw) => PhanHoiChat::Json(dien_tho(&bang, raw, json)),
            PhanHoiChat::Sse(ds) if bang.trong() => PhanHoiChat::Sse(ds),
            PhanHoiChat::Sse(ds) => PhanHoiChat::Sse(vec![dien_tho(&bang, ds.concat(), json)]),
        })
    }

    /// Thân lỗi do chính bộ giả lập công cụ sinh ra phải thành lỗi HTTP
    /// 502, không để khách nhận mã 200 kèm thân lỗi; lỗi nguồn trả sẵn
    /// thì giữ nguyên như cũ.
    fn kiem_loi_cong_cu(truoc: &[u8], sau: &[u8]) -> Result<(), LoiApi> {
        let loi_cua = |raw: &[u8]| {
            serde_json::from_slice::<Value>(raw).ok().and_then(|v| {
                let e = v.get("error")?.as_object()?;
                Some((
                    e.get("code").and_then(Value::as_str).unwrap_or_default().to_owned(),
                    e.get("message").and_then(Value::as_str).unwrap_or_default().to_owned(),
                    e.get("type").and_then(Value::as_str).unwrap_or("api_error").to_owned(),
                ))
            })
        };
        if loi_cua(truoc).is_some() {
            return Ok(());
        }
        match loi_cua(sau) {
            Some((ma, thong_diep, loai))
                if matches!(ma.as_str(), "tool_choice_required" | "tool_arguments_invalid") =>
            {
                Err(LoiApi::new(502, thong_diep, Some(&loai), Some(&ma)))
            }
            _ => Ok(()),
        }
    }

    /// Dịch trước bộ lọc để cả mô tả, khuôn tham số và kết quả lệnh đều qua cổng riêng tư.
    async fn chat_cong_cu(self, than: &Value, stream: bool) -> Result<PhanHoiChat, LoiApi> {
        let module = self.module.clone();
        let json = crate::hop_dong_json::doc_yeu_cau(than).is_some();
        let (mut gui, dau) = cong_cu_gia_lap::dich(than, true);
        if let Some(o) = gui.as_object_mut() {
            o.remove("stream_options");
            o.insert("stream".to_owned(), json!(false));
        }
        let (ncc, gui, bang) = self.loc_chat(&gui).await?;
        chi_trong_nha::kiem_dich(false)?;
        let yc = YeuCau::doc(than);
        let raw = match ncc.chat(&gui, false).await? {
            PhanHoiChat::Json(raw) => raw,
            ph @ PhanHoiChat::Sse(_) => {
                let ph = sach_dau_ra::gom(ph, yc);
                return Ok(match ph {
                    PhanHoiChat::Sse(ds) if !bang.trong() => PhanHoiChat::Sse(vec![dien_tho(&bang, ds.concat(), json)]),
                    ph => ph,
                });
            }
        };
        let dien_ten = |ten: &str| {
            let mut v = Value::from(ten);
            bang.dien_gia_tri(&mut v);
            v.as_str().unwrap_or(ten).to_owned()
        };
        let raw_sua = cong_cu_gia_lap::sua_phan_hoi(raw.clone(), than, &dau, &dien_ten);
        Self::kiem_loi_cong_cu(&raw, &raw_sua)?;
        let mut raw = sach_dau_ra::phan_hoi(raw_sua, yc);
        if json {
            // Hợp đồng JSON tự bỏ qua lựa chọn đã có lời gọi công cụ.
            raw = crate::hop_dong_json::sua_phan_hoi(raw, &module);
        }
        // Điền SAU khi tách: đối số lúc này là chuỗi JSON nên giá trị được thoát ký tự.
        let raw = dien_tho(&bang, raw, json);
        Ok(phat_json(raw, than, stream))
    }

    /// Tách lời gọi khi còn nhãn riêng tư, sau đó mới điền vào chữ và đối số JSON.
    async fn chat_cong_cu_luong(self, than: &Value) -> Result<KetQuaLuong, LoiApi> {
        let (mut gui, dau) = cong_cu_gia_lap::dich(than, true);
        gui["stream"] = json!(true);
        let yc = YeuCau::doc(than);
        let (ncc, gui, bang) = self.loc_chat(&gui).await?;
        chi_trong_nha::kiem_dich(false)?;
        Ok(match ncc.chat_luong(&gui).await? {
            KetQuaLuong::Luong(l) => {
                let dich = cong_cu_gia_lap::DichLuong::moi(than, dau, bang.clone());
                KetQuaLuong::Luong(dien_luong(bang, sach_dau_ra::luong(dich.luong(l), yc), false))
            }
            KetQuaLuong::Dem(PhanHoiChat::Sse(ds)) => {
                let mut dich = cong_cu_gia_lap::DichLuong::moi(than, dau, bang.clone());
                let mut ra = Vec::new();
                for b in ds {
                    ra.extend(dich.khuc(&b));
                }
                ra.extend(dich.ket());
                let mut ra = match sach_dau_ra::gom(PhanHoiChat::Sse(ra), yc) {
                    PhanHoiChat::Sse(ds) => ds,
                    ph => return Ok(KetQuaLuong::Dem(ph)),
                };
                if !bang.trong() {
                    let mut dien = DienLuong::moi(bang);
                    for b in &mut ra {
                        *b = dien.khuc(b);
                    }
                    let du = dien.ket();
                    if !du.is_empty() {
                        ra.push(du);
                    }
                }
                KetQuaLuong::Dem(PhanHoiChat::Sse(ra))
            }
            KetQuaLuong::Dem(PhanHoiChat::Json(raw)) => {
                let raw_sua = cong_cu_gia_lap::sua_phan_hoi(raw.clone(), than, &dau, &|ten| {
                    let mut v = Value::from(ten);
                    bang.dien_gia_tri(&mut v);
                    v.as_str().unwrap_or(ten).to_owned()
                });
                Self::kiem_loi_cong_cu(&raw, &raw_sua)?;
                let raw = dien_tho(&bang, sach_dau_ra::phan_hoi(raw_sua, yc), false);
                KetQuaLuong::Dem(phat_json(raw, than, true))
            }
        })
    }

    /// Khách xin JSON (`response_format`) mà nguồn không tự bảo đảm: dặn TRƯỚC bộ lọc (khuôn khách gửi cũng được che), gọi không stream, điền lại chỗ
    /// đã che rồi mới kiểm JSON; khách xin stream thì phát lại cả câu một lần.
    async fn chat_json(self, than: &Value, khuon: Option<Value>, stream: bool, yc: YeuCau) -> Result<PhanHoiChat, LoiApi> {
        let module = self.module.clone();
        let mut than = than.clone();
        crate::hop_dong_json::chen_loi_dan(&mut than, khuon.as_ref());
        let (ncc, than, bang) = self.loc_chat(&than).await?;
        chi_trong_nha::kiem_dich(false)?;
        let raw = match sach_dau_ra::gom(ncc.chat(&than, false).await?, yc) {
            // Gỡ khối ``` TRƯỚC khi điền: lúc còn nhãn, JSON bên trong vẫn đúng; điền vào JSON thuần thì giá trị được thoát ký tự.
            PhanHoiChat::Json(raw) => dien_tho(&bang, crate::hop_dong_json::sua_phan_hoi(raw, &module), true),
            PhanHoiChat::Sse(ds) if bang.trong() => return Ok(PhanHoiChat::Sse(ds)),
            PhanHoiChat::Sse(ds) => return Ok(PhanHoiChat::Sse(vec![dien_tho(&bang, ds.concat(), true)])),
        };
        Ok(phat_json(raw, &than, stream))
    }

    /// Luồng thật chỉ ghi khi có kết cục; phản hồi đã đệm thì xét ngay.
    pub(crate) async fn chat_luong(self, than: &Value) -> Result<KetQuaLuong, LoiApi> {
        chi_trong_nha::kiem_dich(false)?;
        let (state, module) = (self.state.clone(), self.module.clone());
        let (kq, bc) = luong_dung::trong_luot(async {
            luong_dung::dat_kha_nang("chat");
            self.chat_luong_trong(than).await
        }).await;
        let kq = match kq {
            Ok(KetQuaLuong::Luong(l)) => KetQuaLuong::Luong(ghi_luong(l, state, module, bc, than)),
            Ok(KetQuaLuong::Dem(ph)) => {
                let ma = ma_chat(&ph, &bc, than);
                luong_dung::ghi_kn(&state, &module, "chat", bc, ma, None).await;
                KetQuaLuong::Dem(ph)
            }
            Err(e) => {
                let (ma, hoi_sau) = ma_loi(&e);
                luong_dung::ghi_kn(&state, &module, "chat", bc, ma, hoi_sau).await;
                return Err(e);
            }
        };
        Ok(usage_luong(kq, than))
    }

    async fn chat_luong_trong(self, than: &Value) -> Result<KetQuaLuong, LoiApi> {
        let dich = self.can_dich_cong_cu(than);
        if dich && self.goi_cong_cu(than) {
            if crate::hop_dong_json::doc_yeu_cau(than).is_none() {
                return self.chat_cong_cu_luong(than).await;
            }
            return Ok(KetQuaLuong::Dem(self.chat_cong_cu(than, true).await?));
        }
        let yc = YeuCau::doc(than);
        let da_dich = dich.then(|| cong_cu_gia_lap::dich(than, false).0);
        let than = da_dich.as_ref().unwrap_or(than);
        if let Some(khuon) = crate::hop_dong_json::doc_yeu_cau(than).filter(|_| !self.trong.bao_dam_response_format(than["model"].as_str().unwrap_or(""))) {
            return Ok(KetQuaLuong::Dem(self.chat_json(than, khuon, true, yc).await?));
        }
        let json = crate::hop_dong_json::doc_yeu_cau(than).is_some();
        let (ncc, than, bang) = self.loc_chat(than).await?;
        chi_trong_nha::kiem_dich(false)?;
        let kq = match ncc.chat_luong(&than).await? {
            KetQuaLuong::Luong(l) => KetQuaLuong::Luong(sach_dau_ra::luong(l, yc)),
            KetQuaLuong::Dem(ph) => KetQuaLuong::Dem(sach_dau_ra::gom(ph, yc)),
        };
        Ok(match kq {
            KetQuaLuong::Luong(l) => KetQuaLuong::Luong(dien_luong(bang, l, json)),
            KetQuaLuong::Dem(PhanHoiChat::Sse(ds)) if !bang.trong() => KetQuaLuong::Dem(PhanHoiChat::Sse(vec![dien_tho(&bang, ds.concat(), json)])),
            KetQuaLuong::Dem(PhanHoiChat::Json(raw)) => KetQuaLuong::Dem(PhanHoiChat::Json(dien_tho(&bang, raw, json))),
            dem => dem,
        })
    }

    pub(crate) async fn goi_kha_nang(self, kha_nang: &str, than: &Value) -> Result<PhanHoiTho, LoiApi> {
        chi_trong_nha::kiem_dich(false)?;
        let (state, module) = (self.state.clone(), self.module.clone());
        let lam = async move {
            let (cd, mut than) = (self.cd?, than.clone());
            let than = ngoai_luong(move || loc_khac(&mut than, &cd).map(|()| than)).await?;
            chi_trong_nha::kiem_dich(false)?;
            self.trong.goi_kha_nang(kha_nang, &than).await
        };
        let kn = kha_nang.to_owned();
        Self::ghi_so(state, module, kha_nang, lam, move |ph, bc| {
            if (200..300).contains(&ph.ma) {
                bc.dat_so_dung(dem_ket_qua(&kn, ph));
            }
            ma_tho(ph, bc)
        }).await
    }

    pub(crate) async fn goi_kha_nang_tep(self, kha_nang: &str, mut yc: YeuCauTep) -> Result<PhanHoiTho, LoiApi> {
        chi_trong_nha::kiem_dich(false)?;
        let (state, module) = (self.state.clone(), self.module.clone());
        let lam = async move {
            let cd = self.cd?;
            let yc = ngoai_luong(move || loc_tep(&mut yc, &cd).map(|()| yc)).await?;
            chi_trong_nha::kiem_dich(false)?;
            self.trong.goi_kha_nang_tep(kha_nang, &yc).await
        };
        let kn = kha_nang.to_owned();
        Self::ghi_so(state, module, kha_nang, lam, move |ph, bc| {
            if (200..300).contains(&ph.ma) {
                bc.dat_so_dung(dem_ket_qua(&kn, ph));
            }
            ma_tho(ph, bc)
        }).await
    }
}

/// Trong sổ, 499 chỉ dành cho khách tự ngắt luồng.
fn ma_nguon(ma: u16) -> u16 {
    if ma == 499 { 502 } else { ma }
}

fn ma_loi(e: &LoiApi) -> (u16, Option<i64>) {
    (ma_nguon(e.ma), luong_dung::giay(e.tieu_de.iter().find(|(k, _)| k.eq_ignore_ascii_case("retry-after")).map(|(_, v)| v.as_str())))
}

fn ma_tho(ph: &PhanHoiTho, _: &BaoCao) -> (u16, Option<i64>) {
    (ma_nguon(ph.ma), luong_dung::giay(ph.retry_after.as_deref()))
}

/// Đếm từ kết quả thật: ảnh theo số phần tử `data` (thân tệp ảnh là 1),
/// video theo độ dài trong hộp `mvhd`; khả năng khác chỉ đếm lượt ở sổ.
fn dem_ket_qua(kn: &str, ph: &PhanHoiTho) -> f64 {
    dem_ket_qua_than(kn, &ph.than)
}

fn dem_ket_qua_than(kn: &str, than: &[u8]) -> f64 {
    match kn {
        "anh" | "anh_sua" => match serde_json::from_slice::<Value>(than) {
            Ok(v) => v["data"].as_array().map_or(0, Vec::len) as f64,
            Err(_) => f64::from(!than.is_empty()),
        },
        "video" => giay_mp4(than).unwrap_or(0.0),
        _ => 0.0,
    }
}

/// Độ dài MP4 từ hộp `mvhd` (bản 0 và 1). Tệp không tin: mọi kích thước đều kiểm bounds.
fn giay_mp4(than: &[u8]) -> Option<f64> {
    fn hop(than: &[u8], ten: &[u8; 4]) -> Option<(usize, usize)> {
        let mut i = 0_usize;
        while i + 8 <= than.len() {
            let co32 = u32::from_be_bytes(than[i..i + 4].try_into().ok()?) as usize;
            let (co, dau) = match co32 {
                1 => {
                    if i + 16 > than.len() {
                        return None;
                    }
                    (usize::try_from(u64::from_be_bytes(than[i + 8..i + 16].try_into().ok()?)).ok()?, 16)
                }
                0 => (than.len() - i, 8),
                n => (n, 8),
            };
            if co < dau || i.checked_add(co)? > than.len() {
                return None;
            }
            if &than[i + 4..i + 8] == ten {
                return Some((i + dau, i + co));
            }
            i += co;
        }
        None
    }
    let (moov_dau, moov_cuoi) = hop(than, b"moov")?;
    let (dau, cuoi) = hop(&than[moov_dau..moov_cuoi], b"mvhd")?;
    let mvhd = &than[moov_dau + dau..moov_dau + cuoi];
    let u32_tai = |i: usize| mvhd.get(i..i + 4).and_then(|b| b.try_into().ok()).map(u32::from_be_bytes);
    let ban = *mvhd.first()?;
    let (timescale, duration) = match ban {
        0 => (u32_tai(12)? as u64, u32_tai(16)? as u64),
        1 => {
            let duration = mvhd.get(24..32).and_then(|b| b.try_into().ok()).map(u64::from_be_bytes)?;
            (u32_tai(20)? as u64, duration)
        }
        _ => return None,
    };
    // Thời lượng toàn bit 1 nghĩa là chưa biết, coi như không đọc được.
    if timescale == 0 || duration == if ban == 0 { u32::MAX as u64 } else { u64::MAX } {
        return None;
    }
    Some(duration as f64 / timescale as f64)
}

/// Cổng cho module từ xa có địa chỉ ngoài nhà. Trả bảng nhãn để điền lại.
pub(crate) async fn loc_tu_xa(state: &AppState, la_chat: bool, than: crate::tuyen::ThanGui) -> Result<(crate::tuyen::ThanGui, Bang), LoiApi> {
    use crate::tuyen::ThanGui;
    // Đường này chỉ gọi cho module từ xa ngoài nhà, đích không chứng minh được là trong nhà nên lượt đã khoá bị từ chối.
    chi_trong_nha::kiem_dich(false)?;
    let cd = doc(state)?;
    let than = ngoai_luong(move || match than {
        ThanGui::Json(mut v) if la_chat => loc_chat(&mut v, &cd).map(|b| (ThanGui::Json(v), b)),
        ThanGui::Json(mut v) => loc_khac(&mut v, &cd).map(|()| (ThanGui::Json(v), Bang::default())),
        ThanGui::Tep(mut yc) => loc_tep(&mut yc, &cd).map(|()| (ThanGui::Tep(yc), Bang::default())),
    })
    .await?;
    // Kiểm lại sau khi chờ lọc: dấu bật trong lúc chờ vẫn phải chặn trước khi nơi gọi gửi đi.
    chi_trong_nha::kiem_dich(false)?;
    Ok(than)
}

pub(crate) fn dien_tu_xa(bang: &Bang, raw: Vec<u8>) -> Vec<u8> {
    dien_tho(bang, raw, bang.noi_dung_json)
}

pub(crate) fn dien_luong_tu_xa(bang: Bang, luong: LuongByte) -> LuongByte {
    let json = bang.noi_dung_json;
    dien_luong(bang, luong, json)
}

#[cfg(test)]
mod tests_usage {
    use super::*;

    #[test]
    fn khuon_tham_chieu_va_phu_thuoc_doi_ten_cung_nhan() {
        let cd = CaiDat { che_chu: true, tep_ra_ngoai: true, tu_rieng: vec![] };
        let thu = "an.binh@example.com";
        let mut than = json!({"messages": [{"role": "user", "content": "chào"}],
            "tools": [{"type": "function", "function": {"name": "thu", "parameters": {
                "type": "object",
                "properties": {(thu): {"type": "string"}, "lien_ket": {"$ref": format!("#/$defs/{thu}")}},
                "required": [thu],
                "dependentRequired": {(thu): [thu]},
                "$defs": {(thu): {"type": "string"}}
            }}}]});
        loc_chat(&mut than, &cd).ok().expect("lọc");
        assert!(!than.to_string().contains(thu), "{than}");
        let khuon = &than["tools"][0]["function"]["parameters"];
        let nhan = khuon["properties"].as_object().expect("thuộc tính").keys().find(|k| k.starts_with("[[")).expect("nhãn").clone();
        assert_eq!(khuon["properties"]["lien_ket"]["$ref"], format!("#/$defs/{nhan}"));
        assert_eq!(khuon["required"], json!([nhan]));
        assert_eq!(khuon["dependentRequired"], json!({(nhan.clone()): [nhan.clone()]}));
        assert!(khuon["$defs"].as_object().expect("định nghĩa").contains_key(&nhan));
    }

    #[test]
    fn khuon_cay_nhi_phan_de_quy_khong_nhan_doi_luot_duyet() {
        let cd = CaiDat { che_chu: true, tep_ra_ngoai: true, tu_rieng: vec![] };
        let mut than = json!({"messages": [{"role": "user", "content": "chào"}],
            "tools": [{"type": "function", "function": {"name": "thu", "parameters": {
                "$ref": "#/$defs/cay",
                "$defs": {"cay": {"type": "object", "properties": {
                    "trai": {"$ref": "#/$defs/cay"},
                    "phai": {"$ref": "#/$defs/cay"}
                }}}
            }}}]});
        let bat_dau = std::time::Instant::now();
        loc_chat(&mut than, &cd).ok().expect("lọc");
        assert!(bat_dau.elapsed() < std::time::Duration::from_secs(1), "{:?}", bat_dau.elapsed());
    }

    #[test]
    fn chu_ky_suy_luan_va_tep_nhung_giu_nguyen() {
        let cd = CaiDat { che_chu: true, tep_ra_ngoai: true, tu_rieng: vec![] };
        let ky = "GiaAbC123dEfGhI456jKlMnO789pQr";
        let video = format!("data:video/mp4;base64,{ky}");
        let mut than = json!({"messages": [
            {"role": "assistant", "content": ky, "reasoning_details": [{"type": "reasoning.encrypted", "data": ky}],
                "tool_calls": [{"id": "goi_1", "type": "function", "function": {"name": "thu", "arguments": "{}"},
                    "extra_content": {"google": {"thought_signature": ky}}}]},
            {"role": "user", "content": [{"type": "video_url", "video_url": {"url": video}}]}
        ]});
        loc_chat(&mut than, &cd).ok().expect("lọc");
        let ds = than["messages"].as_array().expect("tin");
        let (goi, hoi) = (&ds[ds.len() - 2], &ds[ds.len() - 1]);
        assert_eq!(goi["content"], "[[KHOA_1]]", "cùng chuỗi ấy trong lời nhắn vẫn che");
        assert_eq!(goi["reasoning_details"][0]["data"], ky);
        assert_eq!(goi["tool_calls"][0]["extra_content"]["google"]["thought_signature"], ky);
        assert_eq!(hoi["content"][0]["video_url"]["url"], video);
    }

    #[test]
    fn data_trong_van_ban_chi_giu_phan_base64() {
        let cd = CaiDat { che_chu: true, tep_ra_ngoai: true, tu_rieng: vec![] };
        let thu = "ai@vidu.test";
        let mut than = json!({"messages": [{"role": "user", "content": [
            {"type": "text", "text": format!("xem data:text/plain;name={thu};base64,QUJDRA== xong {thu}")},
            {"type": "video_url", "video_url": {"url": "data:video/mp4;base64,QUJD"}}
        ]}]});
        loc_chat(&mut than, &cd).ok().expect("lọc");
        let m = than["messages"].as_array().expect("tin").last().expect("tin cuối");
        let chu = m["content"][0]["text"].as_str().expect("văn bản");
        assert!(!chu.contains(thu), "{chu}");
        assert!(chu.contains("[[EMAIL_1]]"), "{chu}");
        assert!(chu.contains(";base64,QUJDRA=="), "{chu}");
        assert_eq!(m["content"][1]["video_url"]["url"], "data:video/mp4;base64,QUJD");
        for rieng in ["10.0.0.27", "0901234567"] {
            let mut than = json!({"messages": [{"role": "user", "content": format!("xem data:text/plain;base64,{rieng}")}]});
            loc_chat(&mut than, &cd).ok().expect("lọc");
            assert!(!than.to_string().contains(rieng), "{than}");
        }
    }

    #[test]
    fn mau_khop_cum_rieng_da_thoat_regex_van_duoc_che() {
        let cd = CaiDat { che_chu: true, tep_ra_ngoai: true, tu_rieng: vec!["cụm.giả".into()] };
        let mut than = json!({"messages": [{"role": "assistant", "tool_calls": [
                {"type": "function", "function": {"name": "thu", "arguments": json!({"x": "cụm.giả"}).to_string()}}
            ]}],
            "tools": [{"type": "function", "function": {"name": "thu", "parameters": {
                "type": "object", "properties": {"x": {"type": "string", "pattern": "^cụm\\.giả$"}}
            }}}]});
        loc_chat(&mut than, &cd).ok().expect("lọc");
        assert!(!than.to_string().contains("cụm"), "{than}");
        assert_eq!(than["tools"][0]["function"]["parameters"]["properties"]["x"]["pattern"], "^\\[\\[RIENG_1\\]\\]$");
        let m = than["messages"].as_array().expect("tin").last().expect("lời gọi");
        let doi_so: Value = serde_json::from_str(m["tool_calls"][0]["function"]["arguments"].as_str().expect("chuỗi")).expect("JSON");
        assert_eq!(doi_so["x"], "[[RIENG_1]]");
    }

    #[test]
    fn hai_khoa_gach_cheo_khong_ghi_de_nhau() {
        let cd = CaiDat { che_chu: true, tep_ra_ngoai: true, tu_rieng: vec!["D:\\Work".into()] };
        let doi_so = json!({"D:\\Work": 1, "D:\\\\Work": 2});
        let mut than = json!({"messages": [{"role": "assistant", "tool_calls": [
            {"type": "function", "function": {"name": "thu", "arguments": doi_so.to_string()}}
        ]}]});
        let bang = loc_chat(&mut than, &cd).ok().expect("lọc");
        let m = than["messages"].as_array().expect("tin").last().expect("lời gọi");
        let gui = m["tool_calls"][0]["function"]["arguments"].as_str().expect("chuỗi").to_string();
        assert!(!gui.contains("Work"), "{gui}");
        let ra: Value = serde_json::from_str(&gui).expect("JSON");
        assert_eq!(ra.as_object().expect("đối tượng").len(), 2, "{ra}");
        let mut resp = json!({"choices": [{"message": {"tool_calls": [{"function": {"arguments": gui}}]}}]});
        bang.dien_gia_tri(&mut resp);
        let ve: Value = serde_json::from_str(resp["choices"][0]["message"]["tool_calls"][0]["function"]["arguments"].as_str().expect("chuỗi")).expect("JSON");
        assert_eq!(ve, doi_so);
    }

    #[test]
    fn khong_dem_cong_cu_khi_chon_none() {
        let mut t = json!({"messages": [{"content": "abc"}], "tools": [{"type": "function"}]});
        assert!(dem_vao(&t) > 3);
        t["tool_choice"] = json!("none");
        assert_eq!(dem_vao(&t), 3);
    }

    #[test]
    fn loc_lich_su_cong_cu_giu_kieu_va_cau_truc_doi_so() {
        let cd = CaiDat { che_chu: true, tep_ra_ngoai: true, tu_rieng: vec!["cụm giả".into()] };
        let vi_do = 12.3125;
        let kinh_do = 123.6875;
        let doi_so = json!({"coords": [vi_do, kinh_do], "ds": [{"name": "cụm giả"}, true, null]});
        // Đầu vào phải là JSON hợp lệ, và che thẳng trên chuỗi thô phải làm hỏng nó.
        let tho = doi_so.to_string();
        assert!(serde_json::from_str::<Value>(&tho).is_ok());
        assert!(serde_json::from_str::<Value>(&Bang::moi(&[]).che(&tho)).is_err());
        let mut than = json!({"messages": [{"role": "assistant", "tool_calls": [
            {"type": "function", "function": {"name": "thu", "arguments": tho}}
        ]}]});
        let bang = loc_chat(&mut than, &cd).ok().expect("lọc");
        let m = than["messages"].as_array().expect("tin").last().expect("lời gọi");
        let mut ra: Value = serde_json::from_str(m["tool_calls"][0]["function"]["arguments"].as_str().expect("chuỗi")).expect("đối số vẫn là JSON");
        assert!(ra["coords"].as_array().is_some_and(|a| a.len() == 2 && a.iter().all(Value::is_number)));
        assert_ne!(ra["coords"], doi_so["coords"], "toạ độ thật không được gửi nguyên: {ra}");
        assert_ne!(ra["coords"], json!([0.0, 0.0]));
        assert_eq!(ra["ds"], json!([{"name": "[[RIENG_1]]"}, true, null]));
        ra = json!({"choices": [{"message": {"tool_calls": [
            {"function": {"name": "thu", "arguments": ra.to_string()}}
        ]}}]});
        bang.dien_gia_tri(&mut ra);
        let s = ra["choices"][0]["message"]["tool_calls"][0]["function"]["arguments"].as_str().expect("đối số");
        let ra: Value = serde_json::from_str(s).expect("JSON");
        assert_eq!(ra, doi_so);
    }

    #[test]
    fn che_email_lam_khoa_tra_cuu_trong_doi_so() {
        let cd = CaiDat { che_chu: true, tep_ra_ngoai: true, tu_rieng: vec![] };
        let thu = format!("hop-thu-gia@{}", "thu.invalid");
        let doi_so = json!({"bang": {(thu.as_str()): 7, "[[EMAIL_1]]": 8}});
        let mut than = json!({"messages": [{"role": "assistant", "tool_calls": [
            {"type": "function", "function": {"name": "tra", "arguments": doi_so.to_string()}}
        ]}]});
        than["tools"] = json!([{"type": "function", "function": {
            "name": "tra",
            "parameters": {"type": "object", "properties": {"bang": {
                "type": "object",
                "properties": {(thu.as_str()): {"type": "integer"}, "[[EMAIL_1]]": {"type": "integer"}},
                "required": [thu, "[[EMAIL_1]]"]
            }}}
        }}]);
        let bang = loc_chat(&mut than, &cd).ok().expect("lọc");
        assert!(!than.to_string().contains(&thu));
        let khuon = &than["tools"][0]["function"]["parameters"]["properties"]["bang"];
        assert_eq!(khuon["properties"], json!({"[[EMAIL_2]]": {"type": "integer"}, "[[EMAIL_1]]": {"type": "integer"}}));
        assert_eq!(khuon["required"], json!(["[[EMAIL_2]]", "[[EMAIL_1]]"]));
        let m = than["messages"].as_array().expect("tin").last().expect("lời gọi");
        let mut f = m["tool_calls"][0]["function"].clone();
        let da: Value = serde_json::from_str(f["arguments"].as_str().expect("chuỗi")).expect("đối số");
        // Khách đã có sẵn khoá trông như nhãn: email phải nhận nhãn khác, không thì hai khoá đè nhau.
        assert_eq!(da["bang"], json!({"[[EMAIL_2]]": 7, "[[EMAIL_1]]": 8}));
        bang.dien_gia_tri(&mut f);
        let ra: Value = serde_json::from_str(f["arguments"].as_str().expect("chuỗi")).expect("đối số");
        assert_eq!(ra, doi_so);
    }

    #[test]
    fn che_ca_mo_ta_cong_cu_khuon_va_chu_ngoai_tin_nhan() {
        let cd = CaiDat { che_chu: true, tep_ra_ngoai: true, tu_rieng: vec!["cum_gia".into()] };
        let mut than = json!({
            "model": "cum_gia",
            "messages": [{"role": "user", "content": "thử"}],
            "system": "cum_gia",
            "tools": [{"type": "function", "function": {
                "name": "cum_gia", "description": "gọi cum_gia",
                "parameters": {"type": "object", "properties": {"x": {"type": "string", "description": "cum_gia"}}}
            }}],
            "metadata": {"ghi_chu": ["cum_gia"]}
        });
        let _ = loc_chat(&mut than, &cd).ok().expect("lọc");
        assert_eq!(than["model"], "cum_gia");
        assert_eq!(than["system"], "[[RIENG_1]]");
        assert_eq!(than["metadata"]["ghi_chu"][0], "[[RIENG_1]]");
        let f = &than["tools"][0]["function"];
        assert_eq!(f["name"], "cum_gia");
        assert_eq!(f["description"], "gọi [[RIENG_1]]");
        assert_eq!(f["parameters"]["properties"]["x"]["description"], "[[RIENG_1]]");
    }

    #[test]
    fn ten_cong_cu_duoc_phep_khop_ten_khai_bao() {
        let cd = CaiDat { che_chu: true, tep_ra_ngoai: true, tu_rieng: vec!["cum_gia".into()] };
        let mut than = json!({
            "messages": [{"role": "user", "content": "thử"}],
            "tools": [{"type": "function", "function": {"name": "cum_gia"}}],
            "tool_choice": {"type": "allowed_tools", "allowed_tools": {
                "mode": "auto",
                "tools": [{"type": "function", "function": {"name": "cum_gia"}}]
            }},
            "metadata": {"name": "cum_gia"}
        });
        let _ = loc_chat(&mut than, &cd).ok().expect("lọc");
        let ten = &than["tools"][0]["function"]["name"];
        assert_eq!(ten, "cum_gia");
        assert_eq!(&than["tool_choice"]["allowed_tools"]["tools"][0]["function"]["name"], ten);
        assert_eq!(than["metadata"]["name"], "[[RIENG_1]]");
    }

    #[test]
    fn mau_tham_so_khop_nguyen_nhan_da_che() {
        let cd = CaiDat { che_chu: true, tep_ra_ngoai: true, tu_rieng: vec!["cum_gia".into()] };
        let mut than = json!({
            "messages": [{"role": "user", "content": "cum_gia"}],
            "tools": [{"type": "function", "function": {
                "name": "thu",
                "parameters": {"type": "object", "properties": {
                    "x": {"type": "string", "pattern": "^(cum_gia|khac)$"}
                }}
            }}]
        });
        let _ = loc_chat(&mut than, &cd).ok().expect("lọc");
        let mau = than["tools"][0]["function"]["parameters"]["properties"]["x"]["pattern"].as_str().expect("mẫu");
        assert!(!mau.contains("cum_gia"));
        let r = regex::Regex::new(mau).expect("mẫu hợp lệ");
        let m = than["messages"].as_array().expect("tin").last().expect("tin cuối");
        assert_eq!(m["content"], "[[RIENG_1]]");
        assert!(r.is_match(m["content"].as_str().expect("nhãn")));
        assert!(r.is_match("khac"));
        assert!(!r.is_match("R"));
    }

    #[test]
    fn hang_so_da_che_khong_bi_gioi_han_dai_o_nut_tham_chieu_dung_chung() {
        let cd = CaiDat { che_chu: true, tep_ra_ngoai: true, tu_rieng: vec!["cum1".into()] };
        let mut than = json!({
            "messages": [{"role": "user", "content": "chào"}],
            "tools": [{"type": "function", "function": {"name": "thu", "parameters": {
                "type": "object",
                "properties": {
                    "x": {"const": "cum1", "$ref": "#/$defs/ma"},
                    "y": {"$ref": "#/$defs/ma"}
                },
                "$defs": {"ma": {"type": "string", "maxLength": 4}}
            }}}]
        });
        loc_chat(&mut than, &cd).ok().expect("lọc");
        let khuon = &than["tools"][0]["function"]["parameters"];
        let x = &khuon["properties"]["x"];
        assert_eq!(x["const"], "[[RIENG_1]]");
        assert!(x.get("$ref").is_none(), "{x}");
        assert_eq!(x["allOf"][0]["anyOf"][0]["$ref"], "#/$defs/ma");
        assert_eq!(x["allOf"][0]["anyOf"][1]["enum"], json!(["[[RIENG_1]]"]));
        // Nút dùng chung và nơi dùng khác giữ nguyên giới hạn.
        assert_eq!(khuon["$defs"]["ma"]["maxLength"], 4);
        assert_eq!(khuon["properties"]["y"]["$ref"], "#/$defs/ma");
    }

    #[test]
    fn nhan_trong_tin_khong_bi_cap_cho_mo_ta_ham() {
        let cd = CaiDat { che_chu: true, tep_ra_ngoai: true, tu_rieng: vec!["cụm giả".into()] };
        let mut than = json!({
            "functions": [{"name": "thu", "description": "cụm giả"}],
            "messages": [{"role": "user", "content": "giữ [[RIENG_1]]"}]
        });
        let bang = loc_chat(&mut than, &cd).ok().expect("lọc");
        assert_eq!(than["functions"][0]["description"], "[[RIENG_2]]");
        let m = than["messages"].as_array().expect("tin").last().expect("tin cuối");
        let mut ra = json!({"choices": [{"message": {"content": m["content"]}}]});
        bang.dien_gia_tri(&mut ra);
        assert_eq!(ra["choices"][0]["message"]["content"], "giữ [[RIENG_1]]");
    }

    #[test]
    fn chi_giu_truong_dieu_khien_dung_vi_tri() {
        let cd = CaiDat { che_chu: true, tep_ra_ngoai: true, tu_rieng: vec!["cum_gia".into()] };
        let mut than = json!({
            "messages": [{"role": "user", "content": [
                {"type": "text", "text": "data:cum_gia"}
            ]}],
            "metadata": [{
                "type": "cum_gia",
                "function": {"name": "cum_gia"},
                "image_url": {"url": "https://anh.invalid/cum_gia"}
            }],
            "tool_choice": {"type": "function", "function": {"name": "cum_gia"}}
        });
        let _ = loc_chat(&mut than, &cd).ok().expect("lọc");
        let m = than["messages"].as_array().expect("tin").last().expect("tin cuối");
        assert_eq!(m["content"][0]["text"], "data:[[RIENG_1]]");
        assert_eq!(than["metadata"][0]["type"], "[[RIENG_1]]");
        assert_eq!(than["metadata"][0]["function"]["name"], "[[RIENG_1]]");
        assert_eq!(than["metadata"][0]["image_url"]["url"], "https://anh.invalid/[[RIENG_1]]");
        assert_eq!(than["tool_choice"]["function"]["name"], "cum_gia");
    }

    #[test]
    fn truong_image_url_trong_du_lieu_khong_phai_anh_dinh_kem() {
        let cd = CaiDat { che_chu: false, tep_ra_ngoai: true, tu_rieng: vec![] };
        let url = "https://anh.invalid/anh-gia.jpg";
        let mut than = json!({
            "messages": [{"role": "user", "content": [{"type": "text", "text": url}]}],
            "metadata": {"image_url": url},
            "tools": [{"type": "function", "function": {
                "name": "thu", "parameters": {"type": "object", "examples": [{"image_url": {"url": url}}]}
            }}]
        });
        let goc = than.clone();
        let _ = loc_chat(&mut than, &cd).ok().expect("cho gửi văn bản");
        assert_eq!(than, goc);
        than["messages"][0]["content"] = json!([{"type": "image_url", "image_url": {"url": url}}]);
        assert_eq!(loc_chat(&mut than, &cd).err().expect("chặn ảnh ngoài").ma, 400);
        let cam = CaiDat { tep_ra_ngoai: false, ..cd };
        assert_eq!(loc_chat(&mut than, &cam).err().expect("cấm tệp").ma, 403);
    }

    #[test]
    fn usage_json_thieu_va_co_that() {
        let t = json!({"messages": [{"role": "user", "content": "ếếếếế"}]});
        let raw = json!({"choices": [{"message": {"content": "abcdefghij"}}]}).to_string().into_bytes();
        let v: Value = serde_json::from_slice(&usage_json(raw, &t)).expect("JSON");
        assert_eq!(v["usage"], json!({"prompt_tokens": 2, "completion_tokens": 3, "total_tokens": 5, "uoc_tinh": true}));
        assert_eq!(uoc_tinh(0, 0)["total_tokens"], 2);
        let raw = br#"{ "choices": [], "usage": {"total_tokens": 123} }"#.to_vec();
        assert_eq!(usage_json(raw.clone(), &t), raw);
    }

    #[tokio::test]
    async fn so_nhan_uoc_tinh_ca_json_sse_dem_va_luong_that() {
        let t = json!({"messages": [{"role": "user", "content": "ếếếếế"}]});
        let so = |bc: &BaoCao| { let tk = bc.token(); (tk.vao, tk.ra, tk.uoc_vao, tk.uoc_ra) };
        let (_, bc) = luong_dung::trong_luot(async {}).await;
        let raw = json!({"choices": [{"message": {"content": "abcdefghij"}}], "usage": null}).to_string().into_bytes();
        assert_eq!(ma_chat(&PhanHoiChat::Json(raw), &bc, &t), 200);
        assert_eq!(so(&bc), (0, 0, 2, 3));
        let (_, bc) = luong_dung::trong_luot(async {}).await;
        let raw = json!({"choices": [{"message": {"content": "abcdefghij"}}],
            "usage": {"prompt_tokens": 7, "completion_tokens": 8}}).to_string().into_bytes();
        assert_eq!(ma_chat(&PhanHoiChat::Json(raw), &bc, &t), 200);
        assert_eq!(so(&bc), (7, 8, 0, 0));
        let ds = vec![
            b"data: {\"choices\":[{\"delta\":{\"content\":\"abcdefghij\"}}]}\n\n".to_vec(),
            b"data: [DONE]\n\n".to_vec(),
        ];
        let (_, bc) = luong_dung::trong_luot(async {}).await;
        assert_eq!(ma_chat(&PhanHoiChat::Sse(ds), &bc, &t), 200);
        assert_eq!(so(&bc), (0, 0, 2, 3));
        // Luồng thật không xin usage: KetLuong vẫn ước tính khi thấy [DONE].
        let (_, bc) = luong_dung::trong_luot(async {}).await;
        let mut ket = KetLuong::moi(&t);
        ket.khuc(b"data: {\"choices\":[{\"delta\":{\"content\":\"abcdefghij\"}}]}\n\n", &bc);
        assert_eq!(so(&bc), (0, 0, 0, 0));
        ket.khuc(b"data: [DONE]\n\n", &bc);
        assert_eq!(so(&bc), (0, 0, 2, 3));
    }

    #[test]
    fn dem_anh_va_giay_video_tu_ket_qua_that() {
        assert_eq!(dem_ket_qua_than("anh", br#"{"data":[{},{}]}"#), 2.0);
        assert_eq!(dem_ket_qua_than("anh_sua", b"\x89PNG"), 1.0);
        let mp4 = |ban: u8, timescale: u32, duration: u64| {
            let mut mvhd = vec![ban, 0, 0, 0];
            if ban == 1 {
                mvhd.extend_from_slice(&[0; 16]);
                mvhd.extend_from_slice(&timescale.to_be_bytes());
                mvhd.extend_from_slice(&duration.to_be_bytes());
            } else {
                mvhd.extend_from_slice(&[0; 8]);
                mvhd.extend_from_slice(&timescale.to_be_bytes());
                mvhd.extend_from_slice(&(duration as u32).to_be_bytes());
            }
            let hop = |ten: &[u8; 4], than: &[u8]| {
                let mut ra = ((than.len() + 8) as u32).to_be_bytes().to_vec();
                ra.extend_from_slice(ten);
                ra.extend_from_slice(than);
                ra
            };
            hop(b"moov", &hop(b"mvhd", &mvhd))
        };
        assert_eq!(dem_ket_qua_than("video", &mp4(0, 600, 6_000)), 10.0);
        assert_eq!(dem_ket_qua_than("video", &mp4(1, 1_000, 5_000)), 5.0);
        assert_eq!(dem_ket_qua_than("video", &mp4(0, 600, u32::MAX as u64)), 0.0);
        assert_eq!(dem_ket_qua_than("video", &mp4(1, 1_000, u64::MAX)), 0.0);
        assert_eq!(dem_ket_qua_than("video", &mp4(0, 0, 6_000)), 0.0);
        assert_eq!(dem_ket_qua_than("video", b"khong phai mp4"), 0.0);
        assert_eq!(dem_ket_qua_than("video", &[0, 0, 0, 4, b'm', b'o', b'o', b'v']), 0.0);
    }

    #[tokio::test]
    async fn luong_that_dem_tung_khuc_va_khong_ghi_de_usage() {
        let t = json!({"messages": [{"content": "12345"}], "stream_options": {"include_usage": true}});
        let a = "data: {\"id\":\"x\",\"choices\":[{\"delta\":{\"content\":\"123\"}}]}\r\n\r\n";
        let b = "data: {\"choices\":[{\"delta\":{\"content\":\"45678\"}}]}\n\n";
        let that = "data: {\"choices\":[],\"usage\":{\"total_tokens\":999}}\n\n";
        let xong = "data: [DONE]\n\n";
        for co_that in [false, true] {
            let cuoi = format!("{b}{}{xong}", if co_that { that } else { "" });
            let ds: Vec<Result<axum::body::Bytes, std::io::Error>> = vec![
                Ok(axum::body::Bytes::from_static(a.as_bytes())),
                Ok(cuoi.clone().into()),
            ];
            let l: LuongByte = Box::pin(futures_util::stream::iter(ds));
            let KetQuaLuong::Luong(mut l) = usage_luong(KetQuaLuong::Luong(l), &t) else { panic!("phải giữ luồng") };
            assert_eq!(l.next().await.expect("khúc").expect("đọc").as_ref(), a.as_bytes());
            let s = String::from_utf8(l.next().await.expect("khúc").expect("đọc").to_vec()).expect("chữ");
            assert!(l.next().await.is_none());
            assert!(s.ends_with(xong));
            if co_that {
                assert_eq!(s, cuoi);
            } else {
                let k = s.strip_prefix(b).expect("nội dung").strip_suffix(xong).expect("kết thúc");
                let v: Value = serde_json::from_str(k.strip_prefix("data: ").expect("dữ liệu")).expect("JSON");
                assert_eq!(v["choices"], json!([]));
                assert_eq!(v["id"], "x");
                assert_eq!(v["usage"], json!({"prompt_tokens": 2, "completion_tokens": 2, "total_tokens": 4, "uoc_tinh": true}));
            }
        }
    }

    #[tokio::test]
    async fn luong_cat_o_moi_vi_tri_van_dem_dung_mot_lan() {
        let t = json!({"messages": [{"content": "12345"}], "stream_options": {"include_usage": true}});
        let chu = "data: {\"choices\":[{\"delta\":{\"content\":\"xin chào\"}}]}\n\n";
        let that = "data: {\"choices\":[],\"usage\":{\"total_tokens\":999}}\n\n";
        for (ca, duoi) in [(format!("{chu}data: [DONE]\n\n"), 0), (format!("{chu}{that}data: [DONE]\n\n"), 1), (format!("{chu}data: [DONE]"), 0)] {
            for i in 0..=ca.len() {
                let ds: Vec<Result<axum::body::Bytes, std::io::Error>> =
                    [&ca.as_bytes()[..i], &ca.as_bytes()[i..]].map(|b| Ok(axum::body::Bytes::copy_from_slice(b))).into();
                let l: LuongByte = Box::pin(futures_util::stream::iter(ds));
                let KetQuaLuong::Luong(l) = usage_luong(KetQuaLuong::Luong(l), &t) else { panic!("phải giữ luồng") };
                let ra: Vec<u8> = l.map(|b| b.expect("đọc").to_vec()).concat().await;
                let ra = String::from_utf8(ra).expect("chữ");
                assert_eq!(ra.matches("\"usage\"").count(), 1, "cắt ở {i}: {ra}");
                assert_eq!(ra.matches("999").count(), duoi, "cắt ở {i}: {ra}");
                assert!(ra.starts_with(chu) && ra.trim_end().ends_with("\n\ndata: [DONE]"), "cắt ở {i}: {ra}");
            }
        }
    }

    #[tokio::test]
    async fn luong_tu_xa_cat_giua_ky_tu_van_dien_dung() {
        let cd = CaiDat { che_chu: true, tep_ra_ngoai: true, tu_rieng: vec!["cụm giả".into()] };
        let mut than = json!({"messages": [{"role": "user", "content": "cụm giả"}]});
        let bang = loc_chat(&mut than, &cd).ok().expect("lọc");
        let v = json!({"choices": [{"index": 0, "delta": {"content": "ở [[RIENG_1]]"}}]});
        let s = format!("data: {v}\r\n\r\ndata: [DONE]\r\n\r\n");
        let cat = s.find('ở').expect("chữ Việt") + 1;
        let ds: Vec<Result<axum::body::Bytes, std::io::Error>> =
            [&s.as_bytes()[..cat], &s.as_bytes()[cat..]].map(|b| Ok(axum::body::Bytes::copy_from_slice(b))).into();
        let l = dien_luong_tu_xa(bang, Box::pin(futures_util::stream::iter(ds)));
        let ra: Vec<u8> = l.map(|b| b.expect("đọc").to_vec()).concat().await;
        let ra = String::from_utf8(ra).expect("UTF-8");
        assert!(ra.contains("ở cụm giả"), "{ra}");
        assert!(ra.ends_with("data: [DONE]\r\n\r\n"));
    }

    #[tokio::test]
    async fn luong_tu_xa_dien_duong_dan_trong_json_theo_yeu_cau_goc() {
        let goc = r"D:\Work";
        let cd = CaiDat { che_chu: true, tep_ra_ngoai: true, tu_rieng: vec![goc.into()] };
        let mut than = json!({
            "messages": [{"role": "user", "content": goc}],
            "response_format": {"type": "json_object"},
            "stream": true
        });
        let bang = loc_chat(&mut than, &cd).ok().expect("lọc");
        let nhan = &than["messages"].as_array().expect("tin").last().expect("tin cuối")["content"];
        assert_eq!(nhan, "[[RIENG_1]]");
        let noi_dung = json!({"duong": nhan}).to_string();
        let cat = noi_dung.find("[[").expect("nhãn") + 4;
        let ds: Vec<Result<axum::body::Bytes, std::io::Error>> = [&noi_dung[..cat], &noi_dung[cat..]]
            .into_iter().map(|s| {
                let v = json!({"choices": [{"index": 0, "delta": {"content": s}}]});
                Ok(format!("data: {v}\n\n").into())
            }).collect();
        let l = dien_luong_tu_xa(bang, Box::pin(futures_util::stream::iter(ds)));
        let ra: Vec<u8> = l.map(|b| b.expect("đọc").to_vec()).concat().await;
        let mut chu = String::new();
        for dong in std::str::from_utf8(&ra).expect("UTF-8").lines() {
            if let Some(s) = dong.strip_prefix("data: ") {
                let v: Value = serde_json::from_str(s).expect("sự kiện");
                chu.push_str(v["choices"][0]["delta"]["content"].as_str().expect("nội dung"));
            }
        }
        assert_eq!(serde_json::from_str::<Value>(&chu).expect("JSON bên trong"), json!({"duong": goc}));
    }

    #[tokio::test]
    async fn luong_tu_xa_dien_duong_dan_trong_json() {
        let cd = CaiDat { che_chu: true, tep_ra_ngoai: true, tu_rieng: vec![r"D:\Work".into()] };
        let mut than = json!({"messages": [{"role": "user", "content": r"D:\Work"}], "response_format": {"type": "json_object"}});
        let bang = loc_chat(&mut than, &cd).ok().expect("lọc");
        let v = json!({"choices": [{"index": 0, "delta": {"content": r#"{"tep":"[[RIENG_1]]"}"#}}]});
        let ds: Vec<Result<axum::body::Bytes, std::io::Error>> = vec![Ok(format!("data: {v}\n\ndata: [DONE]\n\n").into())];
        let l = dien_luong_tu_xa(bang, Box::pin(futures_util::stream::iter(ds)));
        let ra: Vec<u8> = l.map(|b| b.expect("đọc").to_vec()).concat().await;
        let ra = String::from_utf8(ra).expect("chữ");
        let dong = ra.lines().next().expect("sự kiện").strip_prefix("data: ").expect("dữ liệu");
        let v: Value = serde_json::from_str(dong).expect("JSON ngoài");
        let noi_dung: Value = serde_json::from_str(v["choices"][0]["delta"]["content"].as_str().expect("nội dung")).expect("JSON trong");
        assert_eq!(noi_dung["tep"], r"D:\Work");
    }

    #[test]
    fn khong_xin_usage_thi_khong_chen() {
        let ds = vec![b"data: [DONE]\n\n".to_vec()];
        let PhanHoiChat::Sse(ra) = usage_dem(PhanHoiChat::Sse(ds.clone()), &json!({}), true) else { panic!("phải là SSE") };
        assert_eq!(ra, ds);
    }
}

// ── Đường quản trị ──

pub fn tao_router() -> Router<AppState> {
    Router::new().route("/api/rieng-tu", get(xem).put(dat)).route("/api/rieng-tu/thu", post(thu))
}

fn tra(kq: Result<Value, LoiApi>) -> Response {
    kq.map_or_else(loi_no_store, json_no_store)
}

async fn xem(State(state): State<AppState>, req: Request) -> Response {
    tra(can_quan_tri(&state, &req).and_then(|()| doc(&state)).map(|c| c.json()))
}

fn sai(cau: String) -> LoiApi {
    LoiApi::new(400, cau, Some("invalid_request_error"), Some("invalid_value"))
}

/// Trường không gửi thì giữ giá trị đang lưu; kho hỏng thì phải gửi đủ cả ba.
async fn dat(State(state): State<AppState>, req: Request) -> Response {
    let kq = async {
        let (_, phien) = nguoi_goi_quan_tri(&state, &req)?;
        kiem_step_up(&state, &phien)?;
        let than = doc_than_json_tuy_chon(&state, req).await?.unwrap_or_default();
        let co = |k: &str| match than.get(k) {
            None => Ok(None),
            Some(Value::Bool(b)) => Ok(Some(*b)),
            Some(_) => Err(sai(format!("Trường «{k}» phải là true hoặc false."))),
        };
        let tu = match than.get("tu_rieng") {
            None => None,
            Some(Value::Array(a)) if a.len() <= TU_TOI_DA => {
                let mut ds: Vec<String> = Vec::new();
                for v in a {
                    let s = v.as_str().map(str::trim).filter(|s| TU_DAI.contains(&s.chars().count()) && !s.contains(['[', ']']) && !s.chars().any(char::is_control));
                    let s = s.ok_or_else(|| sai(format!("Mỗi cụm từ riêng dài từ {} tới {} ký tự, không có dấu ngoặc vuông.", TU_DAI.start(), TU_DAI.end())))?;
                    if !ds.iter().any(|x| x == s) {
                        ds.push(s.to_string());
                    }
                }
                Some(ds)
            }
            Some(_) => return Err(sai(format!("«tu_rieng» phải là danh sách tối đa {TU_TOI_DA} cụm từ."))),
        };
        let (che_chu, tep) = (co("che_chu")?, co("tep_ra_ngoai")?);
        // Cả yêu cầu đủ ba trường cũng phải chờ lượt đọc–ghép–ghi đang chạy.
        static KHOA_GHI: std::sync::Mutex<()> = std::sync::Mutex::new(());
        let khoa = KHOA_GHI.lock().unwrap_or_else(|e| e.into_inner());
        let moi = match (che_chu, tep, tu) {
            (Some(che_chu), Some(tep_ra_ngoai), Some(tu_rieng)) => CaiDat { che_chu, tep_ra_ngoai, tu_rieng },
            (a, b, c) => {
                let cu = doc(&state)?;
                CaiDat { che_chu: a.unwrap_or(cu.che_chu), tep_ra_ngoai: b.unwrap_or(cu.tep_ra_ngoai), tu_rieng: c.unwrap_or(cu.tu_rieng) }
            }
        };
        ghi_tep_bi_mat_rel_json(&state.cau_hinh, TEP, &moi.json(), false).map_err(|e| {
            tracing::error!(loi = %e, "không ghi được cài đặt riêng tư");
            LoiApi::new(500, "Không lưu được cài đặt riêng tư.", Some("server_error"), Some("store_write_failed"))
        })?;
        drop(khoa);
        let bat = |b: bool| if b { "bật" } else { "tắt" };
        ghi_nhat_ky(
            &state,
            "quan_tri",
            "thong_tin",
            &format!("Đổi cài đặt riêng tư: che thông tin riêng {}, gửi tệp ra ngoài {}, {} cụm từ riêng", bat(moi.che_chu), bat(moi.tep_ra_ngoai), moi.tu_rieng.len()),
            std::collections::BTreeMap::from([("nguoi_thuc_hien".to_string(), json!(nguoi_thuc_hien_tu_phien(&phien)))]),
        );
        Ok(moi.json())
    }
    .await;
    tra(kq)
}

/// Cho chủ nhà xem đúng những chữ AI bên ngoài sẽ nhận. Không gọi AI nào.
async fn thu(State(state): State<AppState>, req: Request) -> Response {
    let kq = async {
        can_quan_tri(&state, &req)?;
        let than = doc_than_json_tuy_chon(&state, req).await?.unwrap_or_default();
        let chu = than.get("van_ban").and_then(Value::as_str).filter(|s| s.len() <= 200_000).ok_or_else(|| sai("Thiếu «van_ban» hoặc quá dài.".into()))?;
        let cd = doc(&state)?;
        if !cd.che_chu {
            return Ok(json!({"gui_di": chu, "da_che": {}}));
        }
        let mut b = Bang::moi(&cd.tu_rieng);
        Ok(json!({"gui_di": b.che(chu), "da_che": b.dem()}))
    }
    .await;
    tra(kq)
}
