//! Tuyến `GET /api/cong-cu`: sinh danh sách tool chuẩn OpenAI function-calling từ thực thể thiết bị.

use std::collections::{BTreeMap, BTreeSet};

use axum::Router;
use axum::extract::{Request, State};
use axum::response::Response;
use axum::routing::get;
use serde_json::{Map, Value, json};

use crate::AppState;
use crate::crypto::sha256_hex;
use crate::kho;
use crate::xac_thuc::{LoaiNguoiGoi, khop_pham_vi, kiem_tra_pham_vi};
use crate::xac_thuc_web::xac_thuc_v1;

use super::thiet_bi::lay_danh_sach_thuc_the;
use super::tien_ich::{doc_query_params, json_no_store, loi_no_store, query_get_trimmed};

pub const TRAN_CONG_CU: usize = 128;
pub const TRAN_DUNG_LUONG_SCHEMA: usize = 4096;
pub const TRAN_DO_SAU_SCHEMA: usize = 4;

/// Kết quả sinh danh sách công cụ OpenAI kèm `tong` và `bi_cat`.
#[derive(Debug, Clone)]
pub struct DanhSachCongCu {
    pub data: Vec<Value>,
    pub tong: usize,
    pub bi_cat: bool,
}

pub fn tao_router() -> Router<AppState> {
    Router::new().route("/api/cong-cu", get(lay_danh_sach_cong_cu))
}

fn bac_rui_ro(v: &str) -> u8 {
    match v {
        "doc" => 0_u8,
        "ghi" => 1_u8,
        _ => 2_u8,
    }
}

fn chuan_rui_ro(v: Option<&str>) -> &'static str {
    match v {
        Some("doc") => "doc",
        Some("ghi") => "ghi",
        Some("nguy_hiem") => "nguy_hiem",
        _ => "nguy_hiem",
    }
}

/// Kiểm tra định danh an toàn `^[A-Za-z0-9_.:-]{1,64}$`.
fn dinh_danh_hop_le(s: &str) -> bool {
    (1_usize..=64_usize).contains(&s.len())
        && s.bytes().all(|b| {
            b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b':' | b'-')
        })
}

/// Bỏ dấu tiếng Việt nhưng giữ nguyên chữ hoa/thường ASCII (khớp `app/cong_cu.py`).
fn bo_dau_giu_hoa(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        let mapped = match c {
            'à' | 'á' | 'ạ' | 'ả' | 'ã' | 'â' | 'ầ' | 'ấ' | 'ậ' | 'ẩ' | 'ẫ' | 'ă' | 'ằ' | 'ắ'
            | 'ặ' | 'ẳ' | 'ẵ' => Some('a'),
            'À' | 'Á' | 'Ạ' | 'Ả' | 'Ã' | 'Â' | 'Ầ' | 'Ấ' | 'Ậ' | 'Ẩ' | 'Ẫ' | 'Ă' | 'Ằ' | 'Ắ'
            | 'Ặ' | 'Ẳ' | 'Ẵ' => Some('A'),
            'è' | 'é' | 'ẹ' | 'ẻ' | 'ẽ' | 'ê' | 'ề' | 'ế' | 'ệ' | 'ể' | 'ễ' => Some('e'),
            'È' | 'É' | 'Ẹ' | 'Ẻ' | 'Ẽ' | 'Ê' | 'Ề' | 'Ế' | 'Ệ' | 'Ể' | 'Ễ' => Some('E'),
            'ì' | 'í' | 'ị' | 'ỉ' | 'ĩ' => Some('i'),
            'Ì' | 'Í' | 'Ị' | 'Ỉ' | 'Ĩ' => Some('I'),
            'ò' | 'ó' | 'ọ' | 'ỏ' | 'õ' | 'ô' | 'ồ' | 'ố' | 'ộ' | 'ổ' | 'ỗ' | 'ơ' | 'ờ' | 'ớ'
            | 'ợ' | 'ở' | 'ỡ' => Some('o'),
            'Ò' | 'Ó' | 'Ọ' | 'Ỏ' | 'Õ' | 'Ô' | 'Ồ' | 'Ố' | 'Ộ' | 'Ổ' | 'Ỗ' | 'Ơ' | 'Ờ' | 'Ớ'
            | 'Ợ' | 'Ở' | 'Ỡ' => Some('O'),
            'ù' | 'ú' | 'ụ' | 'ủ' | 'ũ' | 'ư' | 'ừ' | 'ứ' | 'ự' | 'ử' | 'ữ' => Some('u'),
            'Ù' | 'Ú' | 'Ụ' | 'Ủ' | 'Ũ' | 'Ư' | 'Ừ' | 'Ứ' | 'Ự' | 'Ử' | 'Ữ' => Some('U'),
            'ỳ' | 'ý' | 'ỵ' | 'ỷ' | 'ỹ' => Some('y'),
            'Ỳ' | 'Ý' | 'Ỵ' | 'Ỷ' | 'Ỹ' => Some('Y'),
            'đ' | 'Đ' => Some('d'),
            '\u{0300}'..='\u{036f}' => None,
            other => Some(other),
        };
        if let Some(ch) = mapped {
            out.push(ch);
        }
    }
    out
}

fn loc_ky_tu_ten(s: &str, mac_dinh: &str) -> String {
    let khong_dau = bo_dau_giu_hoa(s);
    let mut out = String::new();
    let mut truoc_la_gach = false;
    for b in khong_dau.bytes() {
        if b.is_ascii_alphanumeric() || b == b'_' || b == b'-' {
            out.push(b as char);
            truoc_la_gach = false;
        } else if !truoc_la_gach && !out.is_empty() {
            out.push('_');
            truoc_la_gach = true;
        }
    }
    let sach = out.trim_matches('_');
    if sach.is_empty() {
        mac_dinh.to_string()
    } else {
        sach.to_string()
    }
}

/// Sinh định danh tool chuẩn OpenAI `^[A-Za-z0-9_-]{1,64}$`, thêm hậu tố `_<sha256[:6]>` khi trùng.
pub fn chuan_hoa_ten_openai(loai: &str, hanh_dong: &str, da_dung: &mut BTreeSet<String>) -> String {
    let l_sach = loc_ky_tu_ten(loai, "thiet_bi");
    let h_sach = loc_ky_tu_ten(hanh_dong, "hanh_dong");

    let ghep = format!("{l_sach}_{h_sach}");
    let co_ban = if ghep.len() > 64_usize {
        &ghep[..64]
    } else {
        &ghep
    };
    if da_dung.insert(co_ban.to_string()) {
        return co_ban.to_string();
    }

    let tien_to = if co_ban.len() > 57_usize {
        &co_ban[..57]
    } else {
        co_ban
    };
    let bam_dau = sha256_hex(format!("{loai}\0{hanh_dong}").as_bytes());
    let mut ten_moi = format!("{tien_to}_{}", &bam_dau[..6]);
    let mut lan_lap: u64 = 1_u64;
    while da_dung.contains(&ten_moi) {
        lan_lap += 1_u64;
        let bam_i = sha256_hex(format!("{loai}\0{hanh_dong}\0{lan_lap}").as_bytes());
        ten_moi = format!("{tien_to}_{}", &bam_i[..6]);
    }
    da_dung.insert(ten_moi.clone());
    ten_moi
}

fn lam_sach_de_quy(luoc_do: &Value, do_sau: usize) -> Result<Map<String, Value>, ()> {
    let Some(obj) = luoc_do.as_object() else {
        let mut mac_dinh = Map::new();
        mac_dinh.insert("type".to_string(), Value::String("object".to_string()));
        return Ok(mac_dinh);
    };
    if do_sau > TRAN_DO_SAU_SCHEMA {
        return Err(());
    }

    let mut kq = Map::new();

    // 1. type
    if let Some(t) = obj.get("type") {
        if let Some(s) = t.as_str().map(str::trim) {
            if dinh_danh_hop_le(s) {
                kq.insert("type".to_string(), Value::String(s.to_string()));
            }
        } else if let Some(arr) = t.as_array() {
            let cac_t: Vec<Value> = arr
                .iter()
                .filter_map(Value::as_str)
                .map(str::trim)
                .filter(|s| dinh_danh_hop_le(s))
                .map(|s| Value::String(s.to_string()))
                .collect();
            if !cac_t.is_empty() {
                kq.insert("type".to_string(), Value::Array(cac_t));
            }
        }
    }

    // 2. enum
    if let Some(arr) = obj.get("enum").and_then(Value::as_array) {
        let mut cac_enum = Vec::new();
        for v in arr {
            if v.is_boolean() {
                cac_enum.push(v.clone());
            } else if let Some(n) = v.as_number() {
                if n.as_f64().is_some_and(f64::is_finite) {
                    cac_enum.push(v.clone());
                }
            } else if let Some(s) = v.as_str().map(str::trim)
                && dinh_danh_hop_le(s)
            {
                cac_enum.push(Value::String(s.to_string()));
            }
        }
        if !cac_enum.is_empty() {
            kq.insert("enum".to_string(), Value::Array(cac_enum));
        }
    }

    // 3. properties (loại bỏ `xac_nhan`)
    if let Some(props_in) = obj.get("properties").and_then(Value::as_object) {
        let mut props = Map::new();
        for (k, v) in props_in {
            let k_sach = k.trim();
            if k_sach == "xac_nhan" || !dinh_danh_hop_le(k_sach) {
                continue;
            }
            props.insert(
                k_sach.to_string(),
                Value::Object(lam_sach_de_quy(v, do_sau + 1_usize)?),
            );
        }
        if !props.is_empty() {
            kq.insert("properties".to_string(), Value::Object(props));
        }
    }

    // 4. required (loại bỏ `xac_nhan`)
    if let Some(req_in) = obj.get("required").and_then(Value::as_array) {
        let reqs: Vec<Value> = req_in
            .iter()
            .filter_map(Value::as_str)
            .map(str::trim)
            .filter(|r| *r != "xac_nhan" && dinh_danh_hop_le(r))
            .map(|r| Value::String(r.to_string()))
            .collect();
        if !reqs.is_empty() {
            kq.insert("required".to_string(), Value::Array(reqs));
        }
    }

    // 5. items
    if let Some(items) = obj.get("items") {
        if items.is_object() {
            kq.insert(
                "items".to_string(),
                Value::Object(lam_sach_de_quy(items, do_sau + 1_usize)?),
            );
        } else if let Some(arr) = items.as_array() {
            let mut cac_it = Vec::new();
            for it in arr {
                if it.is_object() {
                    cac_it.push(Value::Object(lam_sach_de_quy(it, do_sau + 1_usize)?));
                }
            }
            kq.insert("items".to_string(), Value::Array(cac_it));
        }
    }

    // 6. Ràng buộc số hữu hạn & độ dài >= 0
    for k in [
        "minimum",
        "maximum",
        "exclusiveMinimum",
        "exclusiveMaximum",
    ] {
        if let Some(v) = obj.get(k)
            && !v.is_boolean()
            && v.as_number()
                .and_then(|n| n.as_f64())
                .is_some_and(f64::is_finite)
        {
            kq.insert(k.to_string(), v.clone());
        }
    }
    for k in ["minLength", "maxLength"] {
        if let Some(v) = obj.get(k)
            && !v.is_boolean()
            && let Some(n) = v.as_number()
            && (n.as_u64().is_some() || n.as_i64().is_some_and(|i| i >= 0_i64))
        {
            kq.insert(k.to_string(), v.clone());
        }
    }

    if kq.is_empty() {
        kq.insert("type".to_string(), Value::String("object".to_string()));
    }
    Ok(kq)
}

/// Lọc sạch lược đồ tham số: chỉ giữ khoá cấu trúc, loại `xac_nhan`, trần độ sâu 4 và 4096 bytes.
pub fn lam_sach_luoc_do(luoc_do: &Value) -> Value {
    let Ok(kq) = lam_sach_de_quy(luoc_do, 1_usize) else {
        return json!({"type": "object"});
    };
    let val = Value::Object(kq);
    match serde_json::to_vec(&val) {
        Ok(bytes) if bytes.len() <= TRAN_DUNG_LUONG_SCHEMA => val,
        _ => json!({"type": "object"}),
    }
}

fn tao_luoc_do_parameters(luoc_do_tham_so: Option<&Value>) -> Value {
    let tham_so_schema = match luoc_do_tham_so {
        Some(ld) if ld.is_object() => lam_sach_luoc_do(ld),
        _ => json!({"type": "object"}),
    };
    json!({
        "type": "object",
        "required": ["thuc_the"],
        "properties": {
            "thuc_the": {
                "type": "string",
                "description": "id thực thể, lấy từ GET /api/thiet-bi",
            },
            "tham_so": tham_so_schema,
            "ly_do": {
                "type": "string",
            },
        },
        "additionalProperties": false,
    })
}

struct MucCap {
    rui_ro: &'static str,
    luoc_do: Option<Value>,
    co_ghi_hop_le: bool,
}

/// Chuyển danh sách thực thể thành tối đa 128 tool chuẩn OpenAI function-calling.
pub fn sinh_cong_cu(thuc_the: &[Map<String, Value>], duoc_ghi: bool) -> DanhSachCongCu {
    sinh_cong_cu_theo_quyen(thuc_the, |_| duoc_ghi)
}

/// Chuyển danh sách thực thể thành tối đa 128 tool với cờ `duoc_ghi` tính riêng theo từng thực thể.
pub fn sinh_cong_cu_theo_quyen<F>(
    thuc_the: &[Map<String, Value>],
    duoc_ghi_theo_thuc_the: F,
) -> DanhSachCongCu
where
    F: Fn(&Map<String, Value>) -> bool,
{
    let mut cac_cap: BTreeMap<(String, String), MucCap> = BTreeMap::new();
    let mut so_bi_loai: usize = 0_usize;

    for item in thuc_the {
        let duoc_ghi = duoc_ghi_theo_thuc_the(item);
        let raw_loai = item
            .get("loai")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("thiet_bi");
        let rr_thuc_the = chuan_rui_ro(item.get("rui_ro").and_then(Value::as_str));

        let ds_tn: Vec<Value> = match item.get("tinh_nang") {
            Some(Value::String(s)) => vec![Value::String(s.clone())],
            Some(Value::Array(arr)) => arr.clone(),
            _ => continue,
        };

        for tn in ds_tn {
            let (raw_hd, luoc_do_opt, rr_hd) = if let Some(s) = tn.as_str() {
                (s.trim().to_string(), None, rr_thuc_the)
            } else if let Some(obj) = tn.as_object() {
                let hd = obj
                    .get("hanh_dong")
                    .or_else(|| obj.get("ten"))
                    .or_else(|| obj.get("name"))
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .unwrap_or("")
                    .to_string();
                let ld = obj
                    .get("tham_so")
                    .or_else(|| obj.get("parameters"))
                    .or_else(|| obj.get("luoc_do"))
                    .or_else(|| obj.get("schema"))
                    .filter(|v| v.is_object())
                    .cloned();
                let rr_tn = chuan_rui_ro(obj.get("rui_ro_mac_dinh").and_then(Value::as_str));
                let rr = if bac_rui_ro(rr_thuc_the) >= bac_rui_ro(rr_tn) {
                    rr_thuc_the
                } else {
                    rr_tn
                };
                (hd, ld, rr)
            } else {
                continue;
            };

            if raw_hd.is_empty() {
                continue;
            }
            if !dinh_danh_hop_le(raw_loai) || !dinh_danh_hop_le(&raw_hd) {
                so_bi_loai += 1_usize;
                continue;
            }

            let khoa = (raw_loai.to_string(), raw_hd);
            match cac_cap.get_mut(&khoa) {
                Some(muc) => {
                    if bac_rui_ro(rr_hd) > bac_rui_ro(muc.rui_ro) {
                        muc.rui_ro = rr_hd;
                    }
                    if muc.luoc_do.is_none() && luoc_do_opt.is_some() {
                        muc.luoc_do = luoc_do_opt;
                    }
                    if duoc_ghi && rr_hd != "doc" {
                        muc.co_ghi_hop_le = true;
                    }
                }
                None => {
                    cac_cap.insert(
                        khoa,
                        MucCap {
                            rui_ro: rr_hd,
                            luoc_do: luoc_do_opt,
                            co_ghi_hop_le: duoc_ghi && rr_hd != "doc",
                        },
                    );
                }
            }
        }
    }

    let mut cap_hop_le: Vec<(String, String, &'static str, Option<Value>)> = Vec::new();
    for ((loai, hanh_dong), thong_tin) in cac_cap {
        if thong_tin.rui_ro != "doc" && !thong_tin.co_ghi_hop_le {
            continue;
        }
        cap_hop_le.push((loai, hanh_dong, thong_tin.rui_ro, thong_tin.luoc_do));
    }

    let tong = cap_hop_le.len() + so_bi_loai;
    let bi_cat = cap_hop_le.len() > TRAN_CONG_CU || so_bi_loai > 0_usize;

    let mut da_dung_ten = BTreeSet::new();
    let mut data = Vec::with_capacity(cap_hop_le.len().min(TRAN_CONG_CU));

    for (loai, hanh_dong, rui_ro, luoc_do) in cap_hop_le.into_iter().take(TRAN_CONG_CU) {
        let ten_tool = chuan_hoa_ten_openai(&loai, &hanh_dong, &mut da_dung_ten);
        let mo_ta = if rui_ro == "nguy_hiem" {
            format!(
                "Thực hiện hành động «{hanh_dong}» cho thực thể loại «{loai}» (mức rủi ro: {rui_ro}) — cần quản trị xác nhận hoặc vào hàng chờ phê duyệt."
            )
        } else {
            format!(
                "Thực hiện hành động «{hanh_dong}» cho thực thể loại «{loai}» (mức rủi ro: {rui_ro})."
            )
        };
        let parameters = tao_luoc_do_parameters(luoc_do.as_ref());
        data.push(json!({
            "type": "function",
            "function": {
                "name": ten_tool,
                "description": mo_ta,
                "parameters": parameters,
            },
            "x_web2api": {
                "loai": loai,
                "hanh_dong": hanh_dong,
                "rui_ro": rui_ro,
            },
        }));
    }

    DanhSachCongCu { data, tong, bi_cat }
}

async fn lay_danh_sach_cong_cu(State(state): State<AppState>, req: Request) -> Response {
    let (danh_tinh, _phien, _slot) = match xac_thuc_v1(&state, &req) {
        Ok(v) => v,
        Err(e) => return loi_no_store(e),
    };
    let snap = kho::nap_snapshot_va_model(&state.cau_hinh.data_dir);
    if let Err(e) =
        kiem_tra_pham_vi(&danh_tinh, &["thiet_bi:doc", "thiet_bi:ghi"], None, Some(&snap))
    {
        return loi_no_store(e);
    }

    let params = doc_query_params(req.uri().query());
    let loai = query_get_trimmed(&params, "loai");
    let q = query_get_trimmed(&params, "q");

    let (mut ds, _) = match lay_danh_sach_thuc_the(
        &state,
        q.as_deref(),
        loai.as_deref(),
        None,
        None,
        None,
    )
    .await
    {
        Ok(v) => v,
        Err(e) => return loi_no_store(e),
    };

    if danh_tinh.loai == LoaiNguoiGoi::Khach {
        ds.retain(|e| {
            let mod_id = e.get("module").and_then(Value::as_str);
            danh_tinh.pham_vi.iter().any(|p| {
                khop_pham_vi(p, "thiet_bi:doc", mod_id, Some(&snap))
                    || khop_pham_vi(p, "thiet_bi:ghi", mod_id, Some(&snap))
            })
        });
    }

    let tools = sinh_cong_cu_theo_quyen(&ds, |e| {
        if danh_tinh.loai == LoaiNguoiGoi::QuanTri {
            return true;
        }
        let mod_id = e.get("module").and_then(Value::as_str);
        danh_tinh
            .pham_vi
            .iter()
            .any(|p| khop_pham_vi(p, "thiet_bi:ghi", mod_id, Some(&snap)))
    });
    json_no_store(json!({
        "object": "list",
        "data": tools.data,
        "tong": tools.tong,
        "bi_cat": tools.bi_cat,
        "nguon_ngoai": true,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kiem_chuan_hoa_ten_va_trung_lap() {
        let mut da_dung = BTreeSet::new();
        let t1 = chuan_hoa_ten_openai("Đèn", "bật", &mut da_dung);
        let t2 = chuan_hoa_ten_openai("den", "bat", &mut da_dung);
        assert_eq!(t1, "den_bat");
        assert_ne!(t1, t2);
        assert!(t2.starts_with("den_bat_"));
        assert_eq!(t2.len(), "den_bat_".len() + 6_usize);
    }

    #[test]
    fn kiem_sinh_cong_cu_loc_quyen_va_bo_xac_nhan() {
        let mut e1 = Map::new();
        e1.insert("loai".to_string(), json!("den"));
        e1.insert("rui_ro".to_string(), json!("doc"));
        e1.insert(
            "tinh_nang".to_string(),
            json!([{"hanh_dong": "xem", "rui_ro_mac_dinh": "doc"}]),
        );

        let mut e2 = Map::new();
        e2.insert("loai".to_string(), json!("cong_tac"));
        e2.insert("rui_ro".to_string(), json!("ghi"));
        e2.insert(
            "tinh_nang".to_string(),
            json!([{
                "hanh_dong": "bat",
                "rui_ro_mac_dinh": "ghi",
                "tham_so": {
                    "type": "object",
                    "required": ["xac_nhan", "muc"],
                    "properties": {
                        "xac_nhan": {"type": "boolean"},
                        "muc": {"type": "integer", "description": "bo"}
                    }
                }
            }]),
        );

        let doc_only = sinh_cong_cu(&[e1.clone(), e2.clone()], false);
        assert_eq!(doc_only.data.len(), 1_usize);
        let full = sinh_cong_cu(&[e1, e2], true);
        assert_eq!(full.data.len(), 2_usize);
        let ts_props = full.data[0]["function"]["parameters"]["properties"]["tham_so"]["properties"]
            .as_object()
            .expect("props");
        assert!(!ts_props.contains_key("xac_nhan"));
        assert!(ts_props.contains_key("muc"));
        assert!(ts_props["muc"].get("description").is_none());
    }
}
