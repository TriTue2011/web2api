//! Tiện ích thuần dùng chung cho các tuyến quản trị `/api/*`.

use std::collections::BTreeMap;
use std::fs::{self, DirBuilder, OpenOptions};
use std::io::{self, ErrorKind, Write};
use std::path::Path;

use axum::body::to_bytes;
use axum::extract::Request;
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Json, Response};
use serde_json::{Map, Value};

use crate::AppState;
use crate::kho_web::sinh_token;
use crate::loi::LoiApi;
use crate::tuyen::kiem_tra_content_length;

pub const MAX_MULTIPART_FILES: usize = 20;
pub const MAX_MULTIPART_FIELDS: usize = 100;
pub const MAX_MULTIPART_PART_BYTES: usize = 1024 * 1024;

/// Gắn `Cache-Control: no-store` lên phản hồi HTTP.
pub fn gan_no_store(resp: &mut Response) {
    resp.headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
}

/// Dựng phản hồi `200 OK` JSON kèm `Cache-Control: no-store`.
pub fn json_no_store(val: Value) -> Response {
    let mut resp = (StatusCode::OK, Json(val)).into_response();
    gan_no_store(&mut resp);
    resp
}

/// Dựng phản hồi JSON với mã trạng thái tuỳ chọn kèm `Cache-Control: no-store`.
pub fn json_status_no_store(status: StatusCode, val: Value) -> Response {
    let mut resp = (status, Json(val)).into_response();
    gan_no_store(&mut resp);
    resp
}

/// Dựng phản hồi `LoiApi` kèm `Cache-Control: no-store`.
pub fn loi_no_store(loi: LoiApi) -> Response {
    let mut resp = loi.into_response();
    gan_no_store(&mut resp);
    resp
}

/// Đọc biến môi trường dạng `f64` hữu hạn > 0 (hoặc mặc định).
pub fn env_f64(ten: &str, mac_dinh: f64) -> f64 {
    std::env::var(ten)
        .ok()
        .and_then(|s| s.trim().parse::<f64>().ok())
        .filter(|v| v.is_finite() && *v > 0.0)
        .unwrap_or(mac_dinh)
}

/// Đọc biến môi trường dạng `f64` hữu hạn >= 0 (hoặc mặc định).
pub fn env_f64_khong_am(ten: &str, mac_dinh: f64) -> f64 {
    std::env::var(ten)
        .ok()
        .and_then(|s| s.trim().parse::<f64>().ok())
        .filter(|v| v.is_finite() && *v >= 0.0)
        .unwrap_or(mac_dinh)
}

/// Đọc biến môi trường dạng `usize` (hoặc mặc định).
pub fn env_usize(ten: &str, mac_dinh: usize) -> usize {
    std::env::var(ten)
        .ok()
        .and_then(|s| s.trim().parse::<usize>().ok())
        .unwrap_or(mac_dinh)
}

/// Đọc biến môi trường dạng `u64` (hoặc mặc định).
pub fn env_u64(ten: &str, mac_dinh: u64) -> u64 {
    std::env::var(ten)
        .ok()
        .and_then(|s| s.trim().parse::<u64>().ok())
        .unwrap_or(mac_dinh)
}

/// Giải mã percent-encoding cho một thành phần query string (`+` -> khoảng trắng).
pub fn percent_decode_query(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i: usize = 0;
    while i < bytes.len() {
        let b = bytes[i];
        if b == b'+' {
            out.push(b' ');
            i += 1;
        } else if b == b'%' && i + 2 < bytes.len() {
            if let (Some(h), Some(l)) = (hex_nibble(bytes[i + 1]), hex_nibble(bytes[i + 2])) {
                out.push((h << 4) | l);
                i += 3;
            } else {
                out.push(b);
                i += 1;
            }
        } else {
            out.push(b);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Giải mã percent-encoding cho đoạn đường dẫn (giữ nguyên `+`).
pub fn percent_decode_path(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i: usize = 0;
    while i < bytes.len() {
        let b = bytes[i];
        if b == b'%' && i + 2 < bytes.len() {
            if let (Some(h), Some(l)) = (hex_nibble(bytes[i + 1]), hex_nibble(bytes[i + 2])) {
                out.push((h << 4) | l);
                i += 3;
            } else {
                out.push(b);
                i += 1;
            }
        } else {
            out.push(b);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn hex_nibble(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

/// Phân tích chuỗi query thành danh sách `(khoá, giá_trị)` giữ nguyên thứ tự.
pub fn doc_query_params(query: Option<&str>) -> Vec<(String, String)> {
    let Some(q) = query else {
        return Vec::new();
    };
    if q.is_empty() {
        return Vec::new();
    }
    let mut out = Vec::new();
    for cap in q.split('&') {
        if cap.is_empty() {
            continue;
        }
        let (k, v) = match cap.split_once('=') {
            Some((k, v)) => (k, v),
            None => (cap, ""),
        };
        out.push((percent_decode_query(k), percent_decode_query(v)));
    }
    out
}

/// Lấy giá trị đầu tiên của tham số query `ten`.
pub fn query_get<'a>(params: &'a [(String, String)], ten: &str) -> Option<&'a str> {
    params
        .iter()
        .find(|(k, _)| k == ten)
        .map(|(_, v)| v.as_str())
}

/// Lấy giá trị đầu tiên của tham số query `ten` sau khi cắt khoảng trắng (rỗng → `None`).
pub fn query_get_trimmed(params: &[(String, String)], ten: &str) -> Option<String> {
    query_get(params, ten)
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

/// Bỏ dấu tiếng Việt (kể cả `đ`/`Đ` → `d`) và chuyển về chữ thường ASCII để tìm kiếm/chuẩn hoá tên.
pub fn bo_dau(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        let mapped = match c {
            'à' | 'á' | 'ạ' | 'ả' | 'ã' | 'â' | 'ầ' | 'ấ' | 'ậ' | 'ẩ' | 'ẫ' | 'ă' | 'ằ' | 'ắ'
            | 'ặ' | 'ẳ' | 'ẵ' | 'À' | 'Á' | 'Ạ' | 'Ả' | 'Ã' | 'Â' | 'Ầ' | 'Ấ' | 'Ậ' | 'Ẩ' | 'Ẫ'
            | 'Ă' | 'Ằ' | 'Ắ' | 'Ặ' | 'Ẳ' | 'Ẵ' => Some('a'),
            'è' | 'é' | 'ẹ' | 'ẻ' | 'ẽ' | 'ê' | 'ề' | 'ế' | 'ệ' | 'ể' | 'ễ' | 'È' | 'É' | 'Ẹ'
            | 'Ẻ' | 'Ẽ' | 'Ê' | 'Ề' | 'Ế' | 'Ệ' | 'Ể' | 'Ễ' => Some('e'),
            'ì' | 'í' | 'ị' | 'ỉ' | 'ĩ' | 'Ì' | 'Í' | 'Ị' | 'Ỉ' | 'Ĩ' => Some('i'),
            'ò' | 'ó' | 'ọ' | 'ỏ' | 'õ' | 'ô' | 'ồ' | 'ố' | 'ộ' | 'ổ' | 'ỗ' | 'ơ' | 'ờ' | 'ớ'
            | 'ợ' | 'ở' | 'ỡ' | 'Ò' | 'Ó' | 'Ọ' | 'Ỏ' | 'Õ' | 'Ô' | 'Ồ' | 'Ố' | 'Ộ' | 'Ổ' | 'Ỗ'
            | 'Ơ' | 'Ờ' | 'Ớ' | 'Ợ' | 'Ở' | 'Ỡ' => Some('o'),
            'ù' | 'ú' | 'ụ' | 'ủ' | 'ũ' | 'ư' | 'ừ' | 'ứ' | 'ự' | 'ử' | 'ữ' | 'Ù' | 'Ú' | 'Ụ'
            | 'Ủ' | 'Ũ' | 'Ư' | 'Ừ' | 'Ứ' | 'Ự' | 'Ử' | 'Ữ' => Some('u'),
            'ỳ' | 'ý' | 'ỵ' | 'ỷ' | 'ỹ' | 'Ỳ' | 'Ý' | 'Ỵ' | 'Ỷ' | 'Ỹ' => Some('y'),
            'đ' | 'Đ' => Some('d'),
            // Bỏ dấu kết hợp Unicode (NFD combining marks)
            '\u{0300}'..='\u{036f}' => None,
            other => {
                for lc in other.to_lowercase() {
                    out.push(lc);
                }
                continue;
            }
        };
        if let Some(ch) = mapped {
            out.push(ch);
        }
    }
    out
}

/// Đọc thân JSON đối tượng có trần kích thước (không yêu cầu `Content-Type` như `_than_json` Python).
pub async fn doc_than_json_co_tran(
    req: Request,
    tran_bytes: usize,
    tran_mb: f64,
) -> Result<Map<String, Value>, LoiApi> {
    kiem_tra_content_length(req.headers(), tran_bytes, tran_mb)?;
    let bytes = to_bytes(req.into_body(), tran_bytes).await.map_err(|_| {
        LoiApi::new(
            413_u16,
            format!(
                "Thân yêu cầu vượt trần {tran_mb} MB (thân JSON; người vận hành đổi bằng WEB2API_THAN_TOI_DA_MB)"
            ),
            None,
            Some("request_too_large"),
        )
    })?;
    phan_tich_json_object(&bytes)
}

/// Đọc thân yêu cầu byte thô có trần kích thước và trả kèm `(HeaderMap, Vec<u8>)`.
pub async fn doc_than_bytes_co_tran(
    req: Request,
    tran_bytes: usize,
    tran_mb: f64,
) -> Result<(HeaderMap, Vec<u8>), LoiApi> {
    kiem_tra_content_length(req.headers(), tran_bytes, tran_mb)?;
    let (parts, body) = req.into_parts();
    let bytes = to_bytes(body, tran_bytes).await.map_err(|_| {
        LoiApi::new(
            413_u16,
            format!("Thân yêu cầu vượt trần {tran_mb} MB"),
            None,
            Some("request_too_large"),
        )
    })?;
    Ok((parts.headers, bytes.to_vec()))
}

/// Phân tích slice byte thành đối tượng JSON (từ chối JSON sai hoặc không phải object).
pub fn phan_tich_json_object(bytes: &[u8]) -> Result<Map<String, Value>, LoiApi> {
    let val: Value = serde_json::from_slice(bytes).map_err(|_| {
        LoiApi::new(
            400_u16,
            "Thân yêu cầu không phải JSON hợp lệ",
            Some("invalid_request_error"),
            Some("invalid_request"),
        )
    })?;
    match val {
        Value::Object(map) => Ok(map),
        _ => Err(LoiApi::new(
            400_u16,
            "Thân yêu cầu phải là đối tượng JSON",
            Some("invalid_request_error"),
            Some("invalid_request"),
        )),
    }
}

/// Đọc thân JSON đối tượng theo trần `state.cau_hinh.than_toi_da_bytes()`.
pub async fn doc_than_json_mac_dinh(
    state: &AppState,
    req: Request,
) -> Result<Map<String, Value>, LoiApi> {
    doc_than_json_co_tran(
        req,
        state.cau_hinh.than_toi_da_bytes(),
        state.cau_hinh.than_toi_da_mb,
    )
    .await
}

/// Đọc thân JSON tuỳ chọn: rỗng hoặc `Content-Length: 0` trả `Ok(None)`.
pub async fn doc_than_json_tuy_chon(
    state: &AppState,
    req: Request,
) -> Result<Option<Map<String, Value>>, LoiApi> {
    let tran_bytes = state.cau_hinh.than_toi_da_bytes();
    let tran_mb = state.cau_hinh.than_toi_da_mb;
    kiem_tra_content_length(req.headers(), tran_bytes, tran_mb)?;
    let bytes = to_bytes(req.into_body(), tran_bytes).await.map_err(|_| {
        LoiApi::new(
            413_u16,
            format!(
                "Thân yêu cầu vượt trần {tran_mb} MB (thân JSON; người vận hành đổi bằng WEB2API_THAN_TOI_DA_MB)"
            ),
            None,
            Some("request_too_large"),
        )
    })?;
    if bytes.is_empty() || bytes.iter().all(|b| b.is_ascii_whitespace()) {
        return Ok(None);
    }
    phan_tich_json_object(&bytes).map(Some)
}

/// Kiểm tra giá trị `Content-Type` có phải `multipart/form-data` không.
pub fn la_multipart_header(headers: &HeaderMap) -> bool {
    headers
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.split(';').next())
        .is_some_and(|m| m.trim().eq_ignore_ascii_case("multipart/form-data"))
}

/// Một tệp tải lên qua `multipart/form-data`.
#[derive(Debug, Clone)]
pub struct TepMultipart {
    pub ten_truong: String,
    pub ten_tep: String,
    pub content_type: String,
    pub du_lieu: Vec<u8>,
}

/// Kết quả phân tích `multipart/form-data`.
#[derive(Debug, Default)]
pub struct PhanMultipart {
    pub truong: BTreeMap<String, Vec<String>>,
    pub tep: Vec<TepMultipart>,
}

impl PhanMultipart {
    pub fn lay_truong(&self, ten: &str) -> Option<&str> {
        self.truong
            .get(ten)
            .and_then(|v| v.first())
            .map(String::as_str)
    }

    pub fn lay_tep(&self, ten: &str) -> Vec<&TepMultipart> {
        self.tep.iter().filter(|t| t.ten_truong == ten).collect()
    }
}

fn tach_boundary(content_type: &str) -> Result<String, LoiApi> {
    let mut parts = content_type.split(';');
    let media = parts.next().unwrap_or("").trim();
    if !media.eq_ignore_ascii_case("multipart/form-data") {
        return Err(LoiApi::new(
            415_u16,
            "Chỉ chấp nhận Content-Type: multipart/form-data",
            Some("invalid_request_error"),
            Some("unsupported_media_type"),
        ));
    }
    for param in parts {
        let p = param.trim();
        if let Some((k, v)) = p.split_once('=')
            && k.trim().eq_ignore_ascii_case("boundary")
        {
            let raw = v.trim();
            let cleaned = raw
                .strip_prefix('"')
                .and_then(|s| s.strip_suffix('"'))
                .unwrap_or(raw)
                .trim();
            if !cleaned.is_empty()
                && cleaned.len() <= 200
                && !cleaned.bytes().any(|b| b == b'\r' || b == b'\n' || b == 0)
            {
                return Ok(cleaned.to_string());
            }
        }
    }
    Err(LoiApi::new(
        400_u16,
        "Thiếu hoặc sai tham số boundary trong Content-Type multipart/form-data",
        Some("invalid_request_error"),
        Some("invalid_multipart"),
    ))
}

fn tim_subslice(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || needle.len() > haystack.len() {
        return None;
    }
    haystack
        .windows(needle.len())
        .position(|w| w == needle)
}

fn tach_tham_so_header(val: &str) -> Vec<&str> {
    let mut parts = Vec::new();
    let bytes = val.as_bytes();
    let mut in_quotes = false;
    let mut escaped = false;
    let mut start: usize = 0;
    for (i, &b) in bytes.iter().enumerate() {
        if escaped {
            escaped = false;
            continue;
        }
        if in_quotes && b == b'\\' {
            escaped = true;
        } else if b == b'"' {
            in_quotes = !in_quotes;
        } else if b == b';' && !in_quotes {
            parts.push(&val[start..i]);
            start = i + 1;
        }
    }
    parts.push(&val[start..]);
    parts
}

fn giai_thoat_chuoi_trich(inner: &str) -> String {
    let mut out = String::with_capacity(inner.len());
    let mut chars = inner.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            if let Some(next) = chars.next() {
                out.push(next);
            } else {
                out.push('\\');
            }
        } else {
            out.push(c);
        }
    }
    out
}

fn doc_tham_so_disposition(val: &str) -> (Option<String>, Option<String>) {
    let mut name = None;
    let mut filename = None;
    for part in tach_tham_so_header(val).into_iter().skip(1) {
        let p = part.trim();
        let Some((k, v)) = p.split_once('=') else {
            continue;
        };
        let key = k.trim().to_ascii_lowercase();
        let raw_v = v.trim();
        let unquoted = if let Some(inner) = raw_v
            .strip_prefix('"')
            .and_then(|s| s.strip_suffix('"'))
        {
            giai_thoat_chuoi_trich(inner)
        } else {
            raw_v.to_string()
        };
        if key == "name" {
            name = Some(unquoted);
        } else if key == "filename" {
            filename = Some(unquoted);
        }
    }
    (name, filename)
}

fn loi_multipart_khong_hop_le(msg: &str) -> LoiApi {
    LoiApi::new(
        400_u16,
        msg,
        Some("invalid_request_error"),
        Some("invalid_multipart"),
    )
}

/// Đọc và phân tích thân `multipart/form-data` thuần Rust (RFC 7578).
pub async fn doc_multipart(
    req: Request,
    tran_tong_bytes: usize,
    tran_mb: f64,
) -> Result<PhanMultipart, LoiApi> {
    let ct = req
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    let boundary = tach_boundary(ct)?;
    kiem_tra_content_length(req.headers(), tran_tong_bytes, tran_mb)?;
    let bytes = to_bytes(req.into_body(), tran_tong_bytes).await.map_err(|_| {
        LoiApi::new(
            413_u16,
            format!("Thân yêu cầu multipart vượt trần {tran_mb} MB"),
            Some("invalid_request_error"),
            Some("request_too_large"),
        )
    })?;
    phan_tich_multipart_bytes(&bytes, &boundary)
}

/// Phân tích slice byte `multipart/form-data` với boundary đã xác thực.
pub fn phan_tich_multipart_bytes(raw: &[u8], boundary: &str) -> Result<PhanMultipart, LoiApi> {
    let first_delim = format!("--{boundary}").into_bytes();
    let next_delim = format!("\r\n--{boundary}").into_bytes();

    let Some(start_idx) = tim_subslice(raw, &first_delim) else {
        return Err(loi_multipart_khong_hop_le("Không tìm thấy boundary mở đầu multipart"));
    };
    let mut cursor = start_idx + first_delim.len();
    let mut kq = PhanMultipart::default();
    let mut so_truong: usize = 0;

    loop {
        if raw.get(cursor..cursor + 2) == Some(b"--") {
            break;
        }
        if raw.get(cursor..cursor + 2) == Some(b"\r\n") {
            cursor += 2;
        } else if raw.get(cursor..cursor + 1) == Some(b"\n") {
            cursor += 1;
        } else {
            return Err(loi_multipart_khong_hop_le("Dữ liệu sau boundary multipart không hợp lệ"));
        }

        let rest = &raw[cursor..];
        let (header_end, body_offset) = if let Some(pos) = tim_subslice(rest, b"\r\n\r\n") {
            (pos, pos + 4)
        } else if let Some(pos) = tim_subslice(rest, b"\n\n") {
            (pos, pos + 2)
        } else {
            return Err(loi_multipart_khong_hop_le("Thiếu dấu phân cách tiêu đề trong phần multipart"));
        };

        let header_bytes = &rest[..header_end];
        let header_str = std::str::from_utf8(header_bytes)
            .map_err(|_| loi_multipart_khong_hop_le("Tiêu đề multipart không phải UTF-8"))?;

        let mut disposition = None;
        let mut part_ct = "application/octet-stream".to_string();
        for line in header_str.lines() {
            let trimmed = line.trim_end_matches('\r');
            let Some((k, v)) = trimmed.split_once(':') else {
                continue;
            };
            if k.trim().eq_ignore_ascii_case("content-disposition") {
                disposition = Some(v.trim());
            } else if k.trim().eq_ignore_ascii_case("content-type") {
                let ct_sach = v.trim();
                if !ct_sach.is_empty() {
                    part_ct = ct_sach.to_string();
                }
            }
        }

        let Some(disp) = disposition else {
            return Err(loi_multipart_khong_hop_le("Thiếu Content-Disposition trong phần multipart"));
        };
        let (field_name_opt, filename_opt) = doc_tham_so_disposition(disp);
        let Some(field_name) = field_name_opt.filter(|s| !s.is_empty()) else {
            return Err(loi_multipart_khong_hop_le("Thiếu tên trường trong phần multipart"));
        };

        let body_start = cursor + body_offset;
        let after_header = &raw[body_start..];
        let lf_delim = format!("\n--{boundary}").into_bytes();
        let pos_crlf = tim_subslice(after_header, &next_delim);
        let pos_lf = tim_subslice(after_header, &lf_delim);
        let (part_end_rel, next_cursor) = match (pos_crlf, pos_lf) {
            (Some(c), Some(l)) => {
                if c <= l {
                    (c, body_start + c + next_delim.len())
                } else {
                    (l, body_start + l + lf_delim.len())
                }
            }
            (Some(c), None) => (c, body_start + c + next_delim.len()),
            (None, Some(l)) => (l, body_start + l + lf_delim.len()),
            (None, None) => {
                return Err(loi_multipart_khong_hop_le("Thiếu boundary kết thúc phần multipart"));
            }
        };

        let part_data = &after_header[..part_end_rel];
        if let Some(filename) = filename_opt {
            if kq.tep.len() >= MAX_MULTIPART_FILES {
                return Err(loi_multipart_khong_hop_le("Quá nhiều tệp trong yêu cầu multipart"));
            }
            kq.tep.push(TepMultipart {
                ten_truong: field_name,
                ten_tep: filename,
                content_type: part_ct,
                du_lieu: part_data.to_vec(),
            });
        } else {
            if so_truong >= MAX_MULTIPART_FIELDS {
                return Err(loi_multipart_khong_hop_le("Quá nhiều trường văn bản trong yêu cầu multipart"));
            }
            if part_data.len() > MAX_MULTIPART_PART_BYTES {
                return Err(loi_multipart_khong_hop_le("Trường văn bản multipart vượt quá 1 MiB"));
            }
            let text = std::str::from_utf8(part_data)
                .map_err(|_| loi_multipart_khong_hop_le("Trường văn bản multipart không phải UTF-8"))?
                .to_string();
            kq.truong.entry(field_name).or_default().push(text);
            so_truong += 1;
        }

        cursor = next_cursor;
    }

    Ok(kq)
}

/// Tạo thư mục với quyền chỉ chủ sở hữu (`0o700` trên Unix).
pub fn tao_thu_muc_rieng(p: &Path) -> io::Result<()> {
    let mut tao = DirBuilder::new();
    tao.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        tao.mode(0o700);
    }
    tao.create(p)
}

/// Ghi tệp nguyên tử với quyền chỉ định (`0o600` hoặc `0o644` trên Unix).
pub fn ghi_nguyen_tu_quyen(p: &Path, raw: &[u8], mode: u32) -> io::Result<()> {
    let cha = p
        .parent()
        .ok_or_else(|| io::Error::new(ErrorKind::InvalidInput, "Thiếu thư mục cha"))?;
    tao_thu_muc_rieng(cha)?;
    let tam = cha.join(format!(".w2a-{}", sinh_token()));
    let mut tuy_chon = OpenOptions::new();
    tuy_chon.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        tuy_chon.mode(mode);
    }
    let mut tep = tuy_chon.open(&tam)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = tep.set_permissions(fs::Permissions::from_mode(mode));
    }
    let kq = tep.write_all(raw).and_then(|()| tep.sync_all());
    drop(tep);
    if kq.is_err() {
        let _ = fs::remove_file(&tam);
        return kq;
    }
    let doi = fs::rename(&tam, p);
    if doi.is_err() {
        let _ = fs::remove_file(&tam);
    }
    doi
}

/// Xoá tệp nếu tồn tại (bỏ qua `NotFound`).
pub fn xoa_tep_neu_co(p: &Path) -> io::Result<()> {
    match fs::remove_file(p) {
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(()),
        kq => kq,
    }
}
