//! Các tuyến quản trị module trên máy chủ Rust (`/api/tinh-nang`, `/api/modules/*`).
//!
//! Toàn bộ 27 tuyến đều bắt buộc quyền quản trị (`can_quan_tri`), gắn `Cache-Control: no-store`
//! và trả `405 Method Not Allowed` kèm `Allow` khi gọi sai phương thức HTTP.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::net::{IpAddr, SocketAddr};
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use axum::Router;
use axum::body::to_bytes;
use axum::extract::{Path as AxumPath, Request, State};
use axum::http::{HeaderValue, Method, StatusCode, header};
use axum::response::{IntoResponse, Json, Response};
use axum::routing::any;
use chon_model_rs::thuan::id_hop_le;
use chuan_hoa_chat_rs::thuan::chuan_hoa_chat_thuong;
use chuyen_tiep_thuan_rs::thuan::che_khoa;
use rand::{RngCore, rngs::OsRng};
use serde_json::{Map, Value, json};

use crate::AppState;
use crate::api_nguon_git::KetQuaCaiGit;
use crate::gemini_web::khoi_phuc::doc_cau_hinh_may_dang_nhap;
use crate::kho::{self, BiMatTuXa};
use crate::kho_module::{
    self, MucCatalogDayDu, TOI_DA_MODEL_BO_SUNG, TOI_DA_THAN_MODEL_BO_SUNG, TrangThaiModule,
};
use crate::loi::LoiApi;
use crate::module_dung_san;
use crate::module_rust;
use crate::nha_cung_cap::ds_cookie;
use crate::ssrf::kiem_va_phan_giai_url;
use crate::thoi_gian::{format_iso_utc, unix_now_secs};
use crate::tuyen::kiem_tra_content_length;
use crate::xac_thuc_web::can_quan_tri;

const PRESET_TU_XA_JSON: &str = include_str!("../../../app/tu_xa_preset.json");
const TRAN_JSON_PROBE: usize = 64 * 1024;
const TRAN_JSON_MODELS: usize = 2 * 1024 * 1024;
const TRAN_THEM_MAC_DINH: usize = 5;
const TRAN_GPU: usize = 8;
const TRAN_MO_HINH_GPU: usize = 64;
const TRAN_KHA_NANG_GPU: usize = 16;
const DO_DAI_TEN_CARD: usize = 80;
const DO_DAI_MO_HINH: usize = 80;
const THU_CHAT_TRA_LOI_TOI_DA: usize = 80;
const THU_CHAT_TIMEOUT_GIAY: u64 = 15;
const THU_CHAT_PROMPT: &str = "Reply with OK";
const TOI_DA_TEP_MODULE_PY: u64 = 2 * 1024 * 1024;

const HEADER_HOP_BY_HOP_VA_CAM: &[&str] = &[
    "connection",
    "keep-alive",
    "proxy-authenticate",
    "proxy-authorization",
    "te",
    "trailer",
    "transfer-encoding",
    "upgrade",
    "host",
    "content-length",
];

const THONG_DIEP_CHUA_CO_RUST: &str =
    "Module này chưa có bản Rust; không thể chạy mã Python cài đặt trên máy chủ Rust.";

/// Dựng router con cho `/api/tinh-nang` và toàn bộ các tuyến `/api/modules/*`.
pub fn tao_router() -> Router<AppState> {
    Router::new()
        .route("/api/tinh-nang", any(api_tinh_nang))
        .route("/api/modules", any(api_ds_modules))
        .route("/api/modules/catalog", any(api_catalog))
        .route("/api/modules/thong-bao", any(api_thong_bao))
        .route("/api/modules/do-thi-phu-thuoc", any(api_do_thi_phu_thuoc))
        .route(
            "/api/modules/cai-theo-ke-hoach",
            any(api_cai_theo_ke_hoach),
        )
        .route("/api/modules/nap-lai", any(api_nap_lai))
        .route("/api/modules/tu-xa", any(api_them_tu_xa))
        .route("/api/modules/tu-xa/preset", any(api_tu_xa_preset))
        .route("/api/modules/tu-xa/kiem-tra", any(api_tu_xa_kiem_tra))
        .route("/api/modules/do-nut-gpu", any(api_do_nut_gpu))
        .route("/api/modules/{id}/ke-hoach-cai", any(api_ke_hoach_cai))
        .route("/api/modules/{id}/bat-tat", any(api_bat_tat))
        .route("/api/modules/{id}/cai", any(api_cai))
        .route("/api/modules/{id}/tin-chung-chi", any(api_tin_chung_chi))
        .route("/api/modules/{id}", any(api_go_module))
        .route("/api/modules/{id}/khoa", any(api_xoa_khoa))
        .route("/api/modules/{id}/suc-khoe", any(api_suc_khoe))
        .route("/api/modules/{id}/jwt-trang-thai", any(api_jwt_trang_thai))
        .route("/api/modules/{id}/thu-chat", any(api_thu_chat))
        .route("/api/modules/{id}/cau-hinh", any(api_cau_hinh))
        .route("/api/modules/{id}/model", any(api_model))
        .route("/api/modules/{id}/lam-moi-model", any(api_lam_moi_model))
        .route("/api/modules/{id}/model-so", any(api_model_so))
        .route("/api/modules/{id}/model-bo-sung", any(api_model_bo_sung))
}

// ──────────────────────── Tiện ích phản hồi & kiểm phương thức ────────────────────────

fn gan_no_store(mut resp: Response) -> Response {
    resp.headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    resp
}

fn json_ok(val: Value) -> Response {
    gan_no_store((StatusCode::OK, Json(val)).into_response())
}

fn json_ma(ma: StatusCode, val: Value) -> Response {
    gan_no_store((ma, Json(val)).into_response())
}

fn loi_resp(loi: LoiApi) -> Response {
    gan_no_store(loi.into_response())
}

fn loi_chua_co_rust() -> LoiApi {
    LoiApi::new(
        501_u16,
        THONG_DIEP_CHUA_CO_RUST,
        Some("api_error"),
        Some("module_chua_co_ban_rust"),
    )
}

fn loi_khong_tim_thay(thong_diep: impl Into<String>) -> LoiApi {
    LoiApi::new(404_u16, thong_diep, Some("not_found_error"), Some("not_found"))
}

fn loi_bad_request(thong_diep: impl Into<String>, code: &str) -> LoiApi {
    LoiApi::new(
        400_u16,
        thong_diep,
        Some("invalid_request_error"),
        Some(code),
    )
}

fn kiem_phuong_thuc(method: &Method, path: &str, cho_phep: &str) -> Result<(), LoiApi> {
    let khop = cho_phep
        .split(',')
        .map(str::trim)
        .any(|m| m.eq_ignore_ascii_case(method.as_str()));
    if khop {
        return Ok(());
    }
    Err(LoiApi::new(
        405_u16,
        format!("{method} {path}: đường này chỉ nhận {cho_phep}"),
        None,
        Some("method_not_allowed"),
    )
    .voi_tieu_de("Allow", cho_phep))
}

async fn doc_than_json_gioi_han(
    req: Request,
    tran_bytes: usize,
    tran_mb: f64,
    cho_phep_rong: bool,
) -> Result<Value, LoiApi> {
    kiem_tra_content_length(req.headers(), tran_bytes, tran_mb)?;
    let bytes = to_bytes(req.into_body(), tran_bytes).await.map_err(|_| {
        LoiApi::new(
            413_u16,
            format!("Thân yêu cầu vượt trần {tran_bytes} byte"),
            Some("invalid_request_error"),
            Some("request_too_large"),
        )
    })?;
    if bytes.is_empty() && cho_phep_rong {
        return Ok(json!({}));
    }
    serde_json::from_slice(&bytes)
        .map_err(|_| loi_bad_request("Thân yêu cầu không phải JSON hợp lệ.", "invalid_request"))
}

async fn doc_than_object(state: &AppState, req: Request, cho_phep_rong: bool) -> Result<Map<String, Value>, LoiApi> {
    let val = doc_than_json_gioi_han(
        req,
        state.cau_hinh.than_toi_da_bytes(),
        state.cau_hinh.than_toi_da_mb,
        cho_phep_rong,
    )
    .await?;
    val.as_object()
        .cloned()
        .ok_or_else(|| loi_bad_request("Thân yêu cầu phải là đối tượng JSON.", "invalid_request"))
}

fn kiem_id_route(id: &str) -> Result<(), LoiApi> {
    if !id_hop_le(id) {
        return Err(loi_bad_request("Mã module không hợp lệ.", "invalid_request"));
    }
    Ok(())
}

fn kiem_id_module_route(id: &str) -> Result<(), LoiApi> {
    if !kho_module::id_module_hop_le(id) {
        return Err(loi_bad_request("Mã module không hợp lệ.", "invalid_request"));
    }
    Ok(())
}

fn sinh_hex_ngau_nhien_8() -> String {
    let mut b = [0_u8; 4];
    OsRng.fill_bytes(&mut b);
    format!("{:02x}{:02x}{:02x}{:02x}", b[0], b[1], b[2], b[3])
}

fn kiem_mui_gio(tz: Option<&str>) -> Value {
    let Some(raw) = tz.map(str::trim).filter(|s| !s.is_empty()) else {
        return Value::Null;
    };
    if raw.len() > 100
        || raw.starts_with('/')
        || raw.starts_with('.')
        || raw.contains("..")
        || raw.contains('\\')
        || !raw
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'/' | b'_' | b'-' | b'+'))
    {
        return Value::Null;
    }
    let zone_goc = Path::new("/usr/share/zoneinfo");
    if zone_goc.is_dir() {
        let dich = zone_goc.join(raw);
        let Ok(goc_canon) = fs::canonicalize(zone_goc) else {
            return Value::Null;
        };
        let Ok(dich_canon) = fs::canonicalize(&dich) else {
            return Value::Null;
        };
        if !dich_canon.starts_with(&goc_canon) {
            return Value::Null;
        }
        let Ok(meta) = fs::metadata(&dich_canon) else {
            return Value::Null;
        };
        if !meta.is_file() {
            return Value::Null;
        }
    }
    Value::String(raw.to_string())
}

// ──────────────────────── Tiện ích HTTP tới module từ xa ────────────────────────

fn tao_client_ghim_ip(
    host: &str,
    port: u16,
    ip: IpAddr,
    timeout: Duration,
    connect_timeout: Duration,
) -> Result<reqwest::Client, String> {
    let mut builder = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(connect_timeout)
        .timeout(timeout);
    if host.parse::<IpAddr>().is_err() {
        builder = builder.resolve(host, SocketAddr::new(ip, port));
    }
    builder
        .build()
        .map_err(|_| "Không khởi tạo được kết nối HTTP".to_string())
}

/// Độ dài tối thiểu để một khoá/giá trị header được coi là bí mật khi lọc tên model của nguồn từ xa.
const DO_DAI_BI_MAT_LOC_MODEL: usize = 8;

fn gan_header_tu_xa(
    mut rb: reqwest::RequestBuilder,
    api_key: Option<&str>,
    header_them: &BTreeMap<String, String>,
) -> (reqwest::RequestBuilder, Vec<String>) {
    let mut nhay_cam = Vec::new();
    if let Some(k) = api_key.map(str::trim).filter(|s| !s.is_empty()) {
        rb = rb.header("Authorization", format!("Bearer {k}"));
        nhay_cam.push(k.to_string());
    }
    for (k, v) in header_them {
        let lower = k.to_ascii_lowercase();
        if HEADER_HOP_BY_HOP_VA_CAM.contains(&lower.as_str()) {
            continue;
        }
        if lower == "authorization" && api_key.is_some_and(|s| !s.trim().is_empty()) {
            continue;
        }
        if v.bytes().any(|b| b < 0x20 || b == 0x7f) {
            continue;
        }
        rb = rb.header(k.as_str(), v.as_str());
        if !v.is_empty() {
            nhay_cam.push(v.clone());
        }
    }
    (rb, nhay_cam)
}

async fn doc_body_co_tran(mut resp: reqwest::Response, tran_bytes: usize) -> Result<Vec<u8>, String> {
    let mut buf = Vec::new();
    while let Some(khuc) = resp.chunk().await.map_err(|e| {
        if e.is_timeout() {
            "hết thời gian đọc phản hồi".to_string()
        } else {
            "lỗi đọc phản hồi".to_string()
        }
    })? {
        if buf.len().saturating_add(khuc.len()) > tran_bytes {
            return Err("phản hồi vượt trần kích thước".to_string());
        }
        buf.extend_from_slice(&khuc);
    }
    Ok(buf)
}

fn bo_hau_to_v1(base_url: &str) -> Option<String> {
    let trimmed = base_url.trim_end_matches('/');
    let stripped = trimmed.strip_suffix("/v1")?;
    if stripped.ends_with("://") || stripped.is_empty() {
        return None;
    }
    Some(stripped.to_string())
}

fn trich_danh_sach_models_tu_json(raw: &[u8]) -> Result<Vec<(String, Option<String>)>, String> {
    let val: Value =
        serde_json::from_slice(raw).map_err(|_| "phản hồi /models không phải JSON hợp lệ".to_string())?;
    let arr = val
        .as_object()
        .and_then(|o| o.get("data"))
        .and_then(Value::as_array)
        .ok_or_else(|| "phản hồi /models thiếu mảng «data»".to_string())?;
    let mut out = Vec::new();
    for item in arr {
        let Some(obj) = item.as_object() else {
            continue;
        };
        let Some(mid) = obj.get("id").and_then(Value::as_str).map(str::trim) else {
            continue;
        };
        if mid.is_empty() {
            continue;
        }
        let nhan = obj
            .get("name")
            .or_else(|| obj.get("nhan"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        out.push((mid.to_string(), nhan));
    }
    Ok(out)
}

struct KetQuaProbeModels {
    ok: bool,
    status: Option<u16>,
    do_tre_ms: u64,
    models: Vec<(String, Option<String>)>,
    loi: Option<String>,
}

const LOI_BASE_URL_QUERY_FRAGMENT: &str =
    "URL gốc không được chứa query (?) hoặc fragment (#)";

async fn kiem_va_phan_giai_base_url(
    base_url: &str,
    cho_phep_loopback: bool,
) -> Result<(reqwest::Url, String, u16, IpAddr), String> {
    let (parsed_url, host, port, ip) = kiem_va_phan_giai_url(base_url, cho_phep_loopback).await?;
    if parsed_url.query().is_some() || parsed_url.fragment().is_some() {
        return Err(LOI_BASE_URL_QUERY_FRAGMENT.to_string());
    }
    Ok((parsed_url, host, port, ip))
}

async fn goi_probe_models(
    base_url: &str,
    api_key: Option<&str>,
    header_them: &BTreeMap<String, String>,
    cho_phep_loopback: bool,
    timeout: Duration,
) -> Result<KetQuaProbeModels, String> {
    let (parsed_url, host, port, ip) = kiem_va_phan_giai_base_url(base_url, cho_phep_loopback).await?;
    let base_sach = parsed_url.as_str().trim_end_matches('/').to_string();
    let client = tao_client_ghim_ip(&host, port, ip, timeout, Duration::from_secs(5_u64))?;

    let mut urls = vec![format!("{base_sach}/models")];
    if let Some(goc_khong_v1) = bo_hau_to_v1(&base_sach) {
        urls.push(format!("{goc_khong_v1}/models"));
    }

    let bat_dau = Instant::now();
    let mut cuoi: Option<KetQuaProbeModels> = None;
    for (idx, url) in urls.iter().enumerate() {
        let (rb, nhay_cam) = gan_header_tu_xa(client.get(url), api_key, header_them);
        let resp = match rb.send().await {
            Ok(r) => r,
            Err(e) => {
                let do_tre_ms = bat_dau.elapsed().as_millis() as u64;
                let msg = if e.is_timeout() {
                    "hết thời gian chờ"
                } else {
                    "không kết nối được"
                };
                return Ok(KetQuaProbeModels {
                    ok: false,
                    status: None,
                    do_tre_ms,
                    models: Vec::new(),
                    loi: Some(msg.to_string()),
                });
            }
        };
        let status = resp.status().as_u16();
        if status == 404_u16 && idx + 1_usize < urls.len() {
            continue;
        }
        let do_tre_ms = bat_dau.elapsed().as_millis() as u64;
        if status == 200_u16 {
            let body = match doc_body_co_tran(resp, TRAN_JSON_MODELS).await {
                Ok(b) => b,
                Err(e) => {
                    return Ok(KetQuaProbeModels {
                        ok: false,
                        status: Some(status),
                        do_tre_ms,
                        models: Vec::new(),
                        loi: Some(e),
                    });
                }
            };
            match trich_danh_sach_models_tu_json(&body) {
                Ok(mut models) => {
                    // Tên model được lưu và trả nguyên ở /v1/models: nguồn phản chiếu khoá hay giá trị header bí mật vào id/nhãn
                    // thì bỏ model đó (so với chính bí mật đã khai, như `che_khoa`, không dò từ khoá). Bỏ model là mất thật,
                    // nên chỉ xét bí mật đủ dài: giá trị header ngắn («1», «vn») trùng tình cờ với tên model thường.
                    let truoc = models.len();
                    let bi_mat: Vec<&str> =
                        nhay_cam.iter().map(String::as_str).filter(|b| b.chars().count() >= DO_DAI_BI_MAT_LOC_MODEL).collect();
                    models.retain(|(mid, nhan)| {
                        !bi_mat.iter().any(|b| mid.contains(b) || nhan.as_deref().is_some_and(|n| n.contains(b)))
                    });
                    if models.len() < truoc {
                        tracing::warn!(bo = truoc - models.len(), "bỏ model có tên chứa bí mật của nguồn từ xa");
                    }
                    return Ok(KetQuaProbeModels {
                        ok: true,
                        status: Some(status),
                        do_tre_ms,
                        models,
                        loi: None,
                    });
                }
                Err(e) => {
                    return Ok(KetQuaProbeModels {
                        ok: false,
                        status: Some(status),
                        do_tre_ms,
                        models: Vec::new(),
                        loi: Some(e),
                    });
                }
            }
        }
        let refs: Vec<&str> = nhay_cam.iter().map(String::as_str).collect();
        let loi = che_khoa(&format!("HTTP {status}"), &refs);
        cuoi = Some(KetQuaProbeModels {
            ok: false,
            status: Some(status),
            do_tre_ms,
            models: Vec::new(),
            loi: Some(loi),
        });
        break;
    }

    Ok(cuoi.unwrap_or_else(|| KetQuaProbeModels {
        ok: false,
        status: None,
        do_tre_ms: bat_dau.elapsed().as_millis() as u64,
        models: Vec::new(),
        loi: Some("không kết nối được".to_string()),
    }))
}

fn tim_ban_ghi_tu_xa(data_dir: &Path, id: &str) -> Result<Option<Map<String, Value>>, String> {
    let ds = kho_module::doc_tu_xa_json(data_dir)?;
    Ok(ds
        .into_iter()
        .filter_map(|v| v.as_object().cloned())
        .find(|o| o.get("id").and_then(Value::as_str) == Some(id)))
}

fn module_tu_xa_manifest(ban_ghi: &Map<String, Value>) -> Value {
    let id = ban_ghi.get("id").and_then(Value::as_str).unwrap_or("");
    let ten = ban_ghi.get("ten").and_then(Value::as_str).unwrap_or(id);
    let tien_to = ban_ghi.get("tien_to").and_then(Value::as_str).unwrap_or(id);
    let la_nut_gpu = ban_ghi
        .get("la_nut_gpu")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let cung_cap: Vec<String> = if la_nut_gpu {
        let khai = ban_ghi.get("kha_nang").and_then(Value::as_array);
        let bat = ban_ghi.get("kha_nang_bat").and_then(Value::as_array);
        match (khai, bat) {
            (None, None) => vec!["chat".to_string()],
            _ => {
                let mut ds = Vec::new();
                if let Some(arr) = khai.or(bat) {
                    for x in arr {
                        let Some(xs) = x.as_str() else {
                            continue;
                        };
                        let ok_bat = bat.is_none_or(|b| b.iter().any(|v| v.as_str() == Some(xs)));
                        let ok_khai = khai.is_none_or(|c| c.iter().any(|v| v.as_str() == Some(xs)));
                        if ok_bat && ok_khai && !ds.iter().any(|d| d == xs) {
                            ds.push(xs.to_string());
                        }
                    }
                }
                if ds.is_empty() {
                    vec!["chat".to_string()]
                } else {
                    ds
                }
            }
        }
    } else {
        vec!["chat".to_string()]
    };
    json!({
        "id": id,
        "ten": ten,
        "loai": "ai",
        "tien_to": tien_to,
        "cung_cap": cung_cap,
    })
}

// ──────────────────────── Làm sạch dữ liệu nút GPU ────────────────────────

fn lam_sach_chuoi(val: Option<&Value>, mac_dinh: &str, toi_da: usize) -> String {
    let Some(v) = val else {
        return mac_dinh.to_string();
    };
    if v.is_null() {
        return mac_dinh.to_string();
    }
    let tho = match v {
        Value::String(s) => s.clone(),
        other => other.to_string(),
    };
    tho.chars()
        .filter(|c| !c.is_control())
        .take(toi_da)
        .collect::<String>()
        .trim()
        .to_string()
}

fn lam_sach_so(val: Option<&Value>, mac_dinh: f64, nho_nhat: f64, lon_nhat: f64) -> f64 {
    let Some(v) = val else {
        return mac_dinh;
    };
    let so = match v {
        Value::Number(n) => n.as_f64(),
        Value::String(s) => s.trim().parse::<f64>().ok(),
        _ => None,
    };
    match so {
        Some(x) if x.is_finite() => x.clamp(nho_nhat, lon_nhat),
        _ => mac_dinh,
    }
}

fn lam_sach_telemetry_gpu(du_lieu: &Value) -> Value {
    let Some(obj) = du_lieu.as_object() else {
        return json!({
            "ok": false,
            "phien_ban": "",
            "gpu": [],
            "mo_hinh_da_nap": [],
            "hang_doi": { "dang_chay": 0_u64, "cho": 0_u64 },
        });
    };

    let mut ds_gpu = Vec::new();
    let gpu_raw = obj.get("gpu").or_else(|| obj.get("gpus"));
    let gpu_items: Vec<&Value> = match gpu_raw {
        Some(Value::Array(arr)) => arr.iter().take(TRAN_GPU).collect(),
        Some(v @ Value::Object(_)) => vec![v],
        _ => Vec::new(),
    };
    for item in gpu_items {
        let Some(g) = item.as_object() else {
            continue;
        };
        let ten = lam_sach_chuoi(
            g.get("ten").or_else(|| g.get("name")),
            "GPU",
            DO_DAI_TEN_CARD,
        );
        let vram_tong_mb = lam_sach_so(
            g.get("vram_tong_mb").or_else(|| g.get("vram_total_mb")),
            0.0,
            0.0,
            10_000_000.0,
        );
        let vram_dung_mb = lam_sach_so(
            g.get("vram_dung_mb").or_else(|| g.get("vram_used_mb")),
            0.0,
            0.0,
            10_000_000.0,
        );
        let nhiet_c = lam_sach_so(
            g.get("nhiet_c")
                .or_else(|| g.get("nhiet_do_c"))
                .or_else(|| g.get("temperature_c")),
            0.0,
            0.0,
            150.0,
        );
        let tai_pct = lam_sach_so(
            g.get("tai_pct").or_else(|| g.get("utilization_gpu_pct")),
            0.0,
            0.0,
            100.0,
        );
        ds_gpu.push(json!({
            "ten": ten,
            "vram_tong_mb": vram_tong_mb,
            "vram_dung_mb": vram_dung_mb,
            "nhiet_c": nhiet_c,
            "tai_pct": tai_pct,
        }));
    }

    let (dang_chay, cho) = if let Some(hd) = obj.get("hang_doi").and_then(Value::as_object) {
        (
            lam_sach_so(hd.get("dang_chay"), 0.0, 0.0, 1000.0) as u64,
            lam_sach_so(hd.get("cho"), 0.0, 0.0, 10_000.0) as u64,
        )
    } else {
        (0_u64, 0_u64)
    };

    let mut mo_hinh_da_nap = Vec::new();
    if let Some(arr) = obj
        .get("mo_hinh_da_nap")
        .or_else(|| obj.get("models"))
        .and_then(Value::as_array)
    {
        for m in arr.iter().take(TRAN_MO_HINH_GPU) {
            let ten_m = lam_sach_chuoi(Some(m), "", DO_DAI_MO_HINH);
            if !ten_m.is_empty() {
                mo_hinh_da_nap.push(Value::String(ten_m));
            }
        }
    }

    let ok = obj.get("ok").and_then(Value::as_bool).unwrap_or(true);
    let phien_ban = lam_sach_chuoi(obj.get("phien_ban"), "", 32);

    json!({
        "ok": ok,
        "phien_ban": phien_ban,
        "gpu": ds_gpu,
        "mo_hinh_da_nap": mo_hinh_da_nap,
        "hang_doi": { "dang_chay": dang_chay, "cho": cho },
    })
}

fn lam_sach_manifest_nut(du_lieu: &Value) -> Value {
    let Some(obj) = du_lieu.as_object() else {
        return json!({
            "id": "",
            "ten": "",
            "kha_nang": ["chat"],
            "mo_hinh": [],
            "gioi_han_dong_thoi": 1_u64,
        });
    };

    let id_tho = lam_sach_chuoi(obj.get("id"), "", 40).to_ascii_lowercase();
    let id_nut = if !id_tho.is_empty()
        && id_tho.len() <= 41
        && id_tho.as_bytes()[0].is_ascii_alphanumeric()
        && id_tho
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-')
    {
        id_tho
    } else {
        String::new()
    };
    let ten = lam_sach_chuoi(obj.get("ten"), "Máy GPU", DO_DAI_TEN_CARD);

    let mut kha_nang = Vec::new();
    if let Some(arr) = obj.get("kha_nang").and_then(Value::as_array) {
        for k in arr.iter().take(TRAN_KHA_NANG_GPU) {
            let ks = lam_sach_chuoi(Some(k), "", 31).to_ascii_lowercase();
            if kho_module::ma_kha_nang_hop_le(&ks) && !kha_nang.iter().any(|d| d == &ks) {
                kha_nang.push(ks);
            }
        }
    }
    if kha_nang.is_empty() {
        kha_nang.push("chat".to_string());
    }

    let mut mo_hinh = Vec::new();
    if let Some(arr) = obj.get("mo_hinh").and_then(Value::as_array) {
        for m in arr.iter().take(TRAN_MO_HINH_GPU) {
            let ms = lam_sach_chuoi(Some(m), "", DO_DAI_MO_HINH);
            if !ms.is_empty() && !mo_hinh.iter().any(|d| d == &ms) {
                mo_hinh.push(ms);
            }
        }
    }

    let gioi_han_dong_thoi = lam_sach_so(obj.get("gioi_han_dong_thoi"), 1.0, 1.0, 8.0) as u64;

    json!({
        "id": id_nut,
        "ten": ten,
        "kha_nang": kha_nang,
        "mo_hinh": mo_hinh,
        "gioi_han_dong_thoi": gioi_han_dong_thoi,
    })
}

/// Module dùng được ngay: có trong sổ đã cài, nhà cung cấp dựng sẵn đang chạy, hoặc là máy đăng nhập mà máy chủ đã tự nối
/// tới dịch vụ (không ai phải cài nó nên nó không có trong sổ).
fn da_ket_noi(state: &AppState, snap: &kho::ThongTinSnapshot, id: &str) -> bool {
    snap.dang_chay.contains(id)
        || state.nha_cung_cap.tim(id).is_some()
        || (id == crate::api_trinh_duyet::MAY_DANG_NHAP_ID
            && doc_cau_hinh_may_dang_nhap(&state.cau_hinh, state.bo_giai_ma.as_ref()).is_ok_and(|c| c.is_some()))
}

// ──────────────────────── 1. GET /api/tinh-nang ────────────────────────

async fn api_tinh_nang(State(state): State<AppState>, req: Request) -> Response {
    if let Err(e) = can_quan_tri(&state, &req) {
        return loi_resp(e);
    }
    if let Err(e) = kiem_phuong_thuc(req.method(), "/api/tinh-nang", "GET") {
        return loi_resp(e);
    }

    let (catalog, _loi) = kho_module::quet_catalog(&state.cau_hinh);
    let mut snap = kho::nap_snapshot_va_model(&state.cau_hinh.data_dir);
    state.nha_cung_cap.gop_vao_snapshot(&mut snap);

    let mut bi_thay = BTreeSet::new();
    for muc in catalog.values() {
        if let Some(arr) = muc.manifest.get("thay_the").and_then(Value::as_array) {
            for x in arr {
                if let Some(s) = x.as_str() {
                    bi_thay.insert(s.to_string());
                }
            }
        }
    }

    let bang_phan_loai = crate::api_tai_khoan::kho_tk::BangPhanLoaiAi::tai(&state.cau_hinh.data_dir);
    let mut modules_ra: Vec<Value> = Vec::new();
    let mut loai_map: BTreeMap<String, (Option<String>, Option<i64>, u64, u64)> = BTreeMap::new();
    let mut da_cai: BTreeMap<String, u64> = BTreeMap::new();
    let mut lien_ket: BTreeMap<String, u64> = BTreeMap::new();
    let mut tab: Vec<Value> = Vec::new();
    let mut muc_ra: Vec<Value> = Vec::new();
    let mut da_ghi_id = BTreeSet::new();

    let mut ghi_muc = |id: &str, man: &Value, tu_xa: bool, lk: bool, nut_gpu: Option<bool>| {
        let ten = man.get("ten").and_then(Value::as_str).unwrap_or(id);
        let loai = man.get("loai").and_then(Value::as_str).unwrap_or("ai");
        let tien_to = man.get("tien_to").and_then(Value::as_str).unwrap_or(id);
        let cc: Vec<String> = man
            .get("cung_cap")
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(|v| v.as_str().map(str::to_string))
                    .collect()
            })
            .unwrap_or_default();
        // Bản Rust làm được thêm gì ngoài manifest thì `gop_vao_snapshot` đã khai vào danh mục.
        let cc = snap.catalog.get(id).filter(|_| !tu_xa).map_or(cc, |c| c.cung_cap.clone());
        let nhom = if !tu_xa {
            man.get("nhom").filter(|v| v.is_object()).cloned()
        } else {
            None
        };
        let gd = if tu_xa || bi_thay.contains(id) {
            Value::Null
        } else {
            kho_module::giao_dien_cua(man)
        };

        let mut obj = Map::new();
        obj.insert("id".to_string(), json!(id));
        obj.insert("ten".to_string(), json!(ten));
        obj.insert("loai".to_string(), json!(loai));
        obj.insert("cung_cap".to_string(), json!(cc));
        obj.insert("tien_to".to_string(), json!(tien_to));
        obj.insert("tu_xa".to_string(), Value::Bool(tu_xa));
        obj.insert("da_lien_ket".to_string(), Value::Bool(lk));
        let het_luot = !tu_xa && state.nha_cung_cap.tim(id).is_some_and(|n| !n.con_tra_loi());
        obj.insert("het_luot".to_string(), Value::Bool(het_luot));
        // Suy từ cấu trúc (module có đường đăng nhập tự động trong bảng), như bản Python suy từ hàm `dang_nhap` của lớp module.
        let dn_tu_dong = !tu_xa && crate::api_tai_khoan::may_dang_nhap::module_dang_nhap_tu_dong_duoc(id);
        obj.insert("dang_nhap_tu_dong".to_string(), Value::Bool(dn_tu_dong));
        let khong_can_mk = dn_tu_dong && crate::api_tai_khoan::may_dang_nhap::module_khong_can_mat_khau(id);
        obj.insert("khong_can_mat_khau".to_string(), Value::Bool(khong_can_mk));
        obj.insert("tai_dung_ho_so".to_string(), Value::Bool(false));
        obj.insert("man_hinh".to_string(), Value::Bool(false));
        obj.insert("nhom".to_string(), nhom.unwrap_or(Value::Null));
        obj.insert("giao_dien".to_string(), gd.clone());
        obj.insert(
            "cach_dang_nhap_ho_tro".to_string(),
            match (dn_tu_dong, crate::api_tai_khoan::may_dang_nhap::module_nho_google_duoc(id)) {
                (true, true) => json!([bang_phan_loai.cach_dang_nhap.ho_so, bang_phan_loai.cach_dang_nhap.email]),
                (true, false) => json!([bang_phan_loai.cach_dang_nhap.email]),
                _ => json!([]),
            },
        );
        // Tài khoản lưu ở module này dùng để đăng nhập nhờ được cho các module có cách «hồ sơ».
        obj.insert("giu_tai_khoan_chung".to_string(), Value::Bool(crate::api_tai_khoan::may_dang_nhap::module_giu_tai_khoan_google(id)));
        if man.get("duong_module").is_some_and(Value::is_object) {
            obj.insert("duong_ngoai".to_string(), Value::Bool(true));
        }
        if tu_xa
            && lk
            && let Some(bat) = nut_gpu
        {
            obj.insert("la_nut_gpu".to_string(), Value::Bool(true));
            obj.insert("bat".to_string(), Value::Bool(bat));
        }
        modules_ra.push(Value::Object(obj));

        let entry = loai_map
            .entry(loai.to_string())
            .or_insert((None, None, 0_u64, 0_u64));
        entry.2 = entry.2.saturating_add(1_u64);
        if lk {
            entry.3 = entry.3.saturating_add(1_u64);
        }
        if entry.0.is_none()
            && let Some(lt) = man.get("loai_ten").and_then(Value::as_str)
        {
            entry.0 = Some(lt.to_string());
        }
        if entry.1.is_none()
            && let Some(ltt) = man.get("loai_thu_tu").and_then(Value::as_i64)
        {
            entry.1 = Some(ltt);
        }

        let mut cac_ma = BTreeSet::new();
        cac_ma.insert(loai.to_string());
        for c in &cc {
            cac_ma.insert(c.clone());
        }
        if let Some(khu) = gd.as_object().and_then(|o| o.get("khu")).and_then(Value::as_str) {
            cac_ma.insert(format!("khu_{khu}"));
        }
        for ma in cac_ma {
            *da_cai.entry(ma.clone()).or_insert(0_u64) += 1_u64;
            if lk {
                *lien_ket.entry(ma).or_insert(0_u64) += 1_u64;
            }
        }
    };

    for (id, muc) in &catalog {
        let lk = da_ket_noi(&state, &snap, id);
        ghi_muc(id, &muc.manifest, false, lk, None);
        da_ghi_id.insert(id.clone());

        if let Some(t) = muc.manifest.get("tab_web").and_then(Value::as_object)
            && lk
            && !bi_thay.contains(id)
        {
            let nhan = t.get("nhan").and_then(Value::as_str).unwrap_or(id);
            let trang = t.get("trang").and_then(Value::as_str).unwrap_or("");
            let duoi = trang.strip_prefix("web/").unwrap_or(trang);
            let an = t
                .get("an_khoi_thanh")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            tab.push(json!({
                "module": id,
                "nhan": nhan,
                "duong": format!("m/{id}/{duoi}"),
                "an_khoi_thanh": an,
            }));
        }
        if let Some(arr) = muc.manifest.get("muc").and_then(Value::as_array) {
            for x in arr {
                if let Some(xo) = x.as_object() {
                    muc_ra.push(json!({
                        "module": id,
                        "id": xo.get("id").cloned().unwrap_or(Value::Null),
                        "nhan": xo.get("nhan").cloned().unwrap_or(Value::Null),
                        "can": xo.get("can").cloned().unwrap_or_else(|| json!([])),
                    }));
                }
            }
        }
    }

    // Nhà cung cấp dựng sẵn trong Rust chưa có manifest trên đĩa.
    for (id, cat) in &snap.catalog {
        let Some(ncc) = state.nha_cung_cap.tim(id).filter(|_| !da_ghi_id.contains(id)) else { continue };
        let man = json!({
            "id": cat.id,
            "ten": cat.ten,
            "loai": "ai",
            "tien_to": cat.tien_to,
            "cung_cap": cat.cung_cap,
            "nhom": ncc.nhom().map(|n| json!({"id": n, "ten": ncc.ten()})),
        });
        ghi_muc(id, &man, false, true, None);
        da_ghi_id.insert(id.clone());
    }

    // Module từ xa đang chạy.
    if let Ok(ds_tx) = kho_module::doc_tu_xa_json(&state.cau_hinh.data_dir) {
        let mut ds_sorted: Vec<(String, Map<String, Value>)> = ds_tx
            .into_iter()
            .filter_map(|v| {
                let o = v.as_object()?.clone();
                let id = o.get("id")?.as_str()?.to_string();
                Some((id, o))
            })
            .collect();
        ds_sorted.sort_by(|a, b| a.0.cmp(&b.0));
        for (id, ban_ghi) in ds_sorted {
            let bat = ban_ghi.get("bat").and_then(Value::as_bool).unwrap_or(true);
            if !bat {
                continue;
            }
            let man = module_tu_xa_manifest(&ban_ghi);
            let nut_gpu = ban_ghi
                .get("la_nut_gpu")
                .and_then(Value::as_bool)
                .filter(|&b| b)
                .map(|_| bat);
            ghi_muc(&id, &man, true, true, nut_gpu);
        }
    } else {
        return loi_resp(LoiApi::new(
            500_u16,
            "Không đọc được tu_xa.json.",
            Some("server_error"),
            Some("store_unreadable"),
        ));
    }

    if state.cau_hinh.mcp_bat {
        da_cai.entry("mcp".to_string()).or_insert(1_u64);
    }

    let mut loai_vec: Vec<(String, Option<String>, Option<i64>, u64, u64)> = loai_map
        .into_iter()
        .map(|(ma, (ten, thu_tu, sc, slk))| (ma, ten, thu_tu, sc, slk))
        .collect();
    loai_vec.sort_by(|a, b| (a.2.is_none(), a.2.unwrap_or(0_i64), &a.0).cmp(&(b.2.is_none(), b.2.unwrap_or(0_i64), &b.0)));
    let loai_json: Vec<Value> = loai_vec
        .into_iter()
        .map(|(ma, ten, thu_tu, so_da_cai, so_da_lien_ket)| {
            json!({
                "ma": ma,
                "ten": ten,
                "thu_tu": thu_tu,
                "so_da_cai": so_da_cai,
                "so_da_lien_ket": so_da_lien_ket,
            })
        })
        .collect();

    let mui_gio = kiem_mui_gio(state.cau_hinh.tz.as_deref());
    let phien = kho_module::thong_ke_phien(&state.cau_hinh, state.bo_giai_ma.as_ref());
    let co_combo = !snap.combos.is_empty();

    json_ok(json!({
        "modules": modules_ra,
        "loai": loai_json,
        "kha_nang_da_cai": da_cai,
        "kha_nang_lien_ket": lien_ket,
        "tab": tab,
        "muc": muc_ra,
        "mui_gio": mui_gio,
        "phien": phien,
        "co_combo": co_combo,
    }))
}

// ──────────────────────── 2. GET /api/modules ────────────────────────

async fn api_ds_modules(State(state): State<AppState>, req: Request) -> Response {
    if let Err(e) = can_quan_tri(&state, &req) {
        return loi_resp(e);
    }
    if let Err(e) = kiem_phuong_thuc(req.method(), "/api/modules", "GET") {
        return loi_resp(e);
    }

    let (catalog, _loi) = kho_module::quet_catalog(&state.cau_hinh);
    let mut snap = kho::nap_snapshot_va_model(&state.cau_hinh.data_dir);
    state.nha_cung_cap.gop_vao_snapshot(&mut snap);

    let (ds_luu, canh_bao) = kho_module::doc_modules_json(&state.cau_hinh.data_dir);
    let mut da_luu_map: BTreeMap<String, Value> = BTreeMap::new();
    for m in &ds_luu {
        if let Some(id) = m.as_object().and_then(|o| o.get("id")).and_then(Value::as_str) {
            da_luu_map.insert(id.to_string(), m.clone());
        }
    }

    let mut ra: Vec<Value> = Vec::new();
    let mut da_hien_id = BTreeSet::new();

    for (id, muc) in &catalog {
        let mut obj = da_luu_map
            .get(id)
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_else(|| {
                let mut m = Map::new();
                m.insert("id".to_string(), json!(id));
                m
            });
        let ten_mf = muc
            .manifest
            .get("ten")
            .and_then(Value::as_str)
            .unwrap_or(id);
        obj.entry("ten".to_string())
            .or_insert_with(|| json!(ten_mf));
        let can_cau_hinh = muc
            .manifest
            .get("truong_cau_hinh")
            .and_then(Value::as_array)
            .is_some_and(|a| {
                let (thua, tuy) = (module_rust::truong_thua(id), module_rust::truong_tuy_chon(id));
                a.iter().any(|t| t["bat_buoc"] == true && !t["khoa"].as_str().is_some_and(|k| thua.contains(&k) || tuy.contains(&k)))
            });
        let da_cau_hinh = da_ket_noi(&state, &snap, id);
        let (cho_duyet_quyen, cho_duyet_loi) = match kho_module::doc_cho_duyet(&state.cau_hinh.data_dir, id) {
            Ok(v) => (v.is_some(), false),
            Err(_) => (false, true),
        };

        obj.insert(
            "loai".to_string(),
            muc.manifest.get("loai").cloned().unwrap_or_else(|| json!("ai")),
        );
        obj.insert(
            "tien_to".to_string(),
            muc.manifest.get("tien_to").cloned().unwrap_or_else(|| json!(id)),
        );
        obj.insert(
            "phien_ban".to_string(),
            muc.manifest.get("phien_ban").cloned().unwrap_or(Value::Null),
        );
        obj.insert("nguon".to_string(), json!(muc.nguon));
        obj.insert("can_cau_hinh".to_string(), Value::Bool(can_cau_hinh));
        obj.insert("da_cau_hinh".to_string(), Value::Bool(da_cau_hinh));
        obj.insert("tab_web".to_string(), kho_module::duong_tab(&muc.manifest));
        obj.insert(
            "can_module".to_string(),
            muc.manifest
                .get("can_module")
                .cloned()
                .unwrap_or_else(|| json!([])),
        );
        obj.insert(
            "nhom".to_string(),
            muc.manifest.get("nhom").cloned().unwrap_or(Value::Null),
        );
        obj.insert("cho_duyet_quyen".to_string(), Value::Bool(cho_duyet_quyen));
        obj.insert("cho_duyet_loi".to_string(), Value::Bool(cho_duyet_loi));

        ra.push(Value::Object(obj));
        da_hien_id.insert(id.clone());
    }

    // Nhà cung cấp dựng sẵn trong Rust chưa có manifest trên đĩa.
    for (id, cat) in &snap.catalog {
        if da_hien_id.contains(id) || state.nha_cung_cap.tim(id).is_none() {
            continue;
        }
        let mut obj = da_luu_map
            .get(id)
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_else(|| {
                let mut m = Map::new();
                m.insert("id".to_string(), json!(id));
                m
            });
        obj.entry("ten".to_string())
            .or_insert_with(|| json!(cat.ten));
        obj.insert("loai".to_string(), json!("ai"));
        obj.insert("tien_to".to_string(), json!(cat.tien_to));
        obj.insert("phien_ban".to_string(), Value::Null);
        obj.insert("nguon".to_string(), json!("anh"));
        obj.insert("can_cau_hinh".to_string(), Value::Bool(false));
        obj.insert("da_cau_hinh".to_string(), Value::Bool(true));
        obj.insert(
            "tab_web".to_string(),
            json!({
                "nhan": cat.ten,
                "duong": format!("He-thong.dc.html#module-{id}"),
            }),
        );
        obj.insert("can_module".to_string(), json!([]));
        obj.insert("nhom".to_string(), Value::Null);
        obj.insert("cho_duyet_quyen".to_string(), Value::Bool(false));
        ra.push(Value::Object(obj));
        da_hien_id.insert(id.clone());
    }

    // Bản ghi mồ côi hoặc hỏng trong modules.json.
    for m in ds_luu {
        if let Some(id) = m.as_object().and_then(|o| o.get("id")).and_then(Value::as_str)
            && da_hien_id.contains(id)
        {
            continue;
        }
        if m.is_object() {
            ra.push(m);
        } else {
            ra.push(json!({ "id": Value::Null, "hong": m.to_string() }));
        }
    }

    // Module từ xa.
    let mut canh_bao = canh_bao;
    match kho_module::doc_tu_xa_json(&state.cau_hinh.data_dir) {
        Ok(ds_tx) => {
            for tx in ds_tx {
                if let Some(obj) = tx.as_object() {
                    ra.push(kho_module::cong_khai_tu_xa(
                        obj,
                        &state.cau_hinh,
                        state.bo_giai_ma.as_ref(),
                    ));
                }
            }
        }
        Err(e) => {
            let them = format!("Không đọc được tu_xa.json: {e}");
            canh_bao = Some(match canh_bao {
                Some(cu) if !cu.is_empty() => format!("{cu}; {them}"),
                _ => them,
            });
        }
    }

    let thong_bao_so = state.nguon_git.so_thong_bao(&state);
    json_ok(json!({
        "modules": ra,
        "canh_bao": canh_bao,
        "thong_bao_so": thong_bao_so,
    }))
}

// ──────────────────────── 3. GET /api/modules/catalog ────────────────────────

async fn api_catalog(State(state): State<AppState>, req: Request) -> Response {
    if let Err(e) = can_quan_tri(&state, &req) {
        return loi_resp(e);
    }
    if let Err(e) = kiem_phuong_thuc(req.method(), "/api/modules/catalog", "GET") {
        return loi_resp(e);
    }

    let (catalog, loi) = kho_module::quet_catalog(&state.cau_hinh);
    let mut snap = kho::nap_snapshot_va_model(&state.cau_hinh.data_dir);
    state.nha_cung_cap.gop_vao_snapshot(&mut snap);

    let truong_giu = [
        "id",
        "ten",
        "mo_ta",
        "phien_ban",
        "loai",
        "giao_thuc",
        "tien_to",
        "truong_cau_hinh",
        "tai_nguyen",
        "yeu_cau_goi",
        "tab_web",
        "cung_cap",
        "loai_ten",
        "loai_thu_tu",
        "nhom",
        "nhom_con",
        "muc",
        "can_module",
    ];

    let ds: Vec<Value> = catalog
        .values()
        .map(|muc| {
            let mut obj = Map::new();
            for k in truong_giu {
                obj.insert(
                    k.to_string(),
                    muc.manifest.get(k).cloned().unwrap_or(Value::Null),
                );
            }
            let thua = module_rust::truong_thua(&muc.id);
            if let Some(Value::Array(ds)) = obj.get_mut("truong_cau_hinh") {
                ds.retain(|t| !t["khoa"].as_str().is_some_and(|k| thua.contains(&k)));
                let tuy = module_rust::truong_tuy_chon(&muc.id);
                for t in ds.iter_mut().filter(|t| t["khoa"].as_str().is_some_and(|k| tuy.contains(&k))) {
                    t["bat_buoc"] = json!(false);
                }
            }
            obj.insert("nguon".to_string(), json!(muc.nguon));
            obj.insert(
                "da_cau_hinh".to_string(),
                Value::Bool(
                    da_ket_noi(&state, &snap, &muc.id),
                ),
            );
            obj.insert("dung_luong_dia".to_string(), json!(muc.dung_luong_dia));
            Value::Object(obj)
        })
        .collect();

    let loi_json: Vec<Value> = loi.iter().map(|l| l.thanh_json()).collect();
    json_ok(json!({
        "modules": ds,
        "loi": loi_json,
    }))
}

// ──────────────────────── 4. GET /api/modules/thong-bao ────────────────────────

async fn api_thong_bao(State(state): State<AppState>, req: Request) -> Response {
    if let Err(e) = can_quan_tri(&state, &req) {
        return loi_resp(e);
    }
    if let Err(e) = kiem_phuong_thuc(req.method(), "/api/modules/thong-bao", "GET") {
        return loi_resp(e);
    }
    json_ok(state.nguon_git.thong_bao(&state))
}

// ──────────────────────── 5. GET /api/modules/do-thi-phu-thuoc ────────────────────────

async fn api_do_thi_phu_thuoc(State(state): State<AppState>, req: Request) -> Response {
    if let Err(e) = can_quan_tri(&state, &req) {
        return loi_resp(e);
    }
    if let Err(e) = kiem_phuong_thuc(req.method(), "/api/modules/do-thi-phu-thuoc", "GET") {
        return loi_resp(e);
    }
    let (catalog, _loi) = kho_module::quet_catalog(&state.cau_hinh);
    let git_mods = state.nguon_git.modules_tu_git();
    match kho_module::do_thi_phu_thuoc(&catalog, &git_mods) {
        Ok(val) => json_ok(val),
        Err(e) => loi_resp(e),
    }
}

// ──────────────────────── 6. POST /api/modules/cai-theo-ke-hoach ────────────────────────

async fn api_cai_theo_ke_hoach(State(state): State<AppState>, req: Request) -> Response {
    if let Err(e) = can_quan_tri(&state, &req) {
        return loi_resp(e);
    }
    if let Err(e) = kiem_phuong_thuc(req.method(), "/api/modules/cai-theo-ke-hoach", "POST") {
        return loi_resp(e);
    }

    let than = match doc_than_object(&state, req, false).await {
        Ok(t) => t,
        Err(e) => return loi_resp(e),
    };
    let Some(id_raw) = than.get("id_").and_then(Value::as_str).filter(|s| !s.is_empty()) else {
        return loi_resp(loi_bad_request(
            "Thân cần {\"id_\": \"<id module>\", \"ke_hoach\": [...]}",
            "invalid_request",
        ));
    };
    if let Err(e) = kiem_id_module_route(id_raw) {
        return loi_resp(e);
    }
    let Some(kh_arr) = than.get("ke_hoach").and_then(Value::as_array) else {
        return loi_resp(loi_bad_request(
            "Thân cần {\"id_\": \"<id module>\", \"ke_hoach\": [...]}",
            "invalid_request",
        ));
    };
    let mut ke_hoach_gui = Vec::with_capacity(kh_arr.len());
    for item in kh_arr {
        let Some(s) = item.as_str() else {
            return loi_resp(loi_bad_request(
                "«ke_hoach» phải là danh sách chuỗi id module.",
                "invalid_request",
            ));
        };
        ke_hoach_gui.push(s.to_string());
    }

    let (catalog, _loi) = kho_module::quet_catalog(&state.cau_hinh);
    let git_mods = state.nguon_git.modules_tu_git();
    let fresh_val = match kho_module::ke_hoach_cai(id_raw, &catalog, &git_mods) {
        Ok(v) => v,
        Err(e) => return loi_resp(e),
    };
    let fresh: Vec<String> = fresh_val
        .get("ke_hoach")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(|v| v.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default();

    if ke_hoach_gui != fresh {
        return json_ma(
            StatusCode::CONFLICT,
            json!({
                "ok": false,
                "ma": "ke_hoach_cu",
                "id": id_raw,
                "ke_hoach_gui": ke_hoach_gui,
                "ke_hoach_moi": fresh,
                "thong_diep": "Kế hoạch cài đã thay đổi so với hiện tại; tải lại kế hoạch rồi xác nhận.",
            }),
        );
    }

    let mut ma_xac_nhan_theo_id: BTreeMap<String, String> = BTreeMap::new();
    match than.get("ma_xac_nhan_theo_id") {
        None | Some(Value::Null) => {}
        Some(Value::Object(obj)) => {
            for (k, v) in obj {
                let Some(tok) = v.as_str() else {
                    return loi_resp(loi_bad_request(
                        "«ma_xac_nhan_theo_id» chỉ chấp nhận giá trị chuỗi.",
                        "invalid_request",
                    ));
                };
                let tok_trim = tok.trim();
                if !tok_trim.is_empty() {
                    ma_xac_nhan_theo_id.insert(k.clone(), tok_trim.to_string());
                }
            }
        }
        Some(_) => {
            return loi_resp(loi_bad_request(
                "«ma_xac_nhan_theo_id» phải là đối tượng JSON ánh xạ id -> mã xác nhận.",
                "invalid_request",
            ));
        }
    }

    let mut cai_than_chinh = Map::new();
    if let Some(xn) = than.get("xac_nhan") {
        cai_than_chinh.insert("xac_nhan".to_string(), xn.clone());
    }
    if let Some(mxn) = than.get("ma_xac_nhan") {
        cai_than_chinh.insert("ma_xac_nhan".to_string(), mxn.clone());
    }
    let da_xac_nhan_chinh = than
        .get("xac_nhan")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let tao_cai_than = |m_id: &str| -> Map<String, Value> {
        if let Some(tok) = ma_xac_nhan_theo_id.get(m_id) {
            let mut m = Map::new();
            m.insert("xac_nhan".to_string(), Value::Bool(true));
            m.insert("ma_xac_nhan".to_string(), Value::String(tok.clone()));
            m
        } else if m_id == id_raw && (fresh.is_empty() || da_xac_nhan_chinh) {
            cai_than_chinh.clone()
        } else {
            Map::new()
        }
    };

    let mut da_cai: Vec<String> = Vec::new();
    let mut ket_qua: Vec<Value> = Vec::new();

    for dep_id in &fresh {
        let cai_than_buoc = tao_cai_than(dep_id);
        match state
            .nguon_git
            .cai_noi_bo(&state, dep_id, &cai_than_buoc, "quan_tri")
            .await
        {
            Ok(KetQuaCaiGit::ThanhCong(v)) => {
                da_cai.push(dep_id.clone());
                ket_qua.push(json!({ "id": dep_id, "ok": true, "ket_qua": v }));
            }
            Ok(KetQuaCaiGit::CanXacNhanCaiMoi(v)) => {
                return json_ma(
                    StatusCode::CONFLICT,
                    json!({
                        "ok": false,
                        "ma": "can_xac_nhan_cai_moi",
                        "id": id_raw,
                        "buoc_loi": dep_id,
                        "da_cai": da_cai,
                        "ket_qua": ket_qua,
                        "chi_tiet": v,
                    }),
                );
            }
            Ok(KetQuaCaiGit::CanDuyetQuyen(v)) => {
                return json_ma(
                    StatusCode::CONFLICT,
                    json!({
                        "ok": false,
                        "ma": "can_duyet_quyen",
                        "id": id_raw,
                        "buoc_loi": dep_id,
                        "da_cai": da_cai,
                        "ket_qua": ket_qua,
                        "chi_tiet": v,
                    }),
                );
            }
            Err(e) => {
                let st = StatusCode::from_u16(e.ma).unwrap_or(StatusCode::BAD_REQUEST);
                return json_ma(
                    st,
                    json!({
                        "ok": false,
                        "ma": e.code,
                        "id": id_raw,
                        "buoc_loi": dep_id,
                        "thong_diep": e.thong_diep,
                        "da_cai": da_cai,
                        "ket_qua": ket_qua,
                    }),
                );
            }
        }
    }

    let cai_than_id = tao_cai_than(id_raw);
    match state
        .nguon_git
        .cai_noi_bo(&state, id_raw, &cai_than_id, "quan_tri")
        .await
    {
        Ok(KetQuaCaiGit::ThanhCong(chinh)) => json_ok(json!({
            "ok": true,
            "id": id_raw,
            "ke_hoach": fresh,
            "ket_qua": ket_qua,
            "chinh": chinh,
        })),
        Ok(KetQuaCaiGit::CanXacNhanCaiMoi(v)) => json_ma(
            StatusCode::CONFLICT,
            json!({
                "ok": false,
                "ma": "can_xac_nhan_cai_moi",
                "id": id_raw,
                "buoc_loi": id_raw,
                "da_cai": da_cai,
                "ket_qua": ket_qua,
                "chi_tiet": v,
            }),
        ),
        Ok(KetQuaCaiGit::CanDuyetQuyen(v)) => json_ma(
            StatusCode::CONFLICT,
            json!({
                "ok": false,
                "ma": "can_duyet_quyen",
                "id": id_raw,
                "buoc_loi": id_raw,
                "da_cai": da_cai,
                "ket_qua": ket_qua,
                "chi_tiet": v,
            }),
        ),
        Err(e) => {
            let st = StatusCode::from_u16(e.ma).unwrap_or(StatusCode::BAD_REQUEST);
            json_ma(
                st,
                json!({
                    "ok": false,
                    "ma": e.code,
                    "id": id_raw,
                    "buoc_loi": id_raw,
                    "thong_diep": e.thong_diep,
                    "da_cai": da_cai,
                    "ket_qua": ket_qua,
                }),
            )
        }
    }
}

// ──────────────────────── 7. POST /api/modules/nap-lai ────────────────────────

async fn api_nap_lai(State(state): State<AppState>, req: Request) -> Response {
    if let Err(e) = can_quan_tri(&state, &req) {
        return loi_resp(e);
    }
    if let Err(e) = kiem_phuong_thuc(req.method(), "/api/modules/nap-lai", "POST") {
        return loi_resp(e);
    }

    let (catalog, loi_cat) = kho_module::quet_catalog(&state.cau_hinh);
    let mut loi: Vec<Value> = loi_cat.iter().map(|l| l.thanh_json()).collect();
    if let Err(e) = kho_module::doc_tu_xa_json(&state.cau_hinh.data_dir) {
        loi.push(json!({
            "thu_muc": "tu_xa.json",
            "ly_do": e,
        }));
    }
    let (them, doi, go) = state.modules.cap_nhat_snapshot(&catalog);

    json_ok(json!({
        "them": them,
        "doi": doi,
        "go": go,
        "loi": loi,
    }))
}

// ──────────────────────── 8. POST /api/modules/tu-xa ────────────────────────

async fn api_them_tu_xa(State(state): State<AppState>, req: Request) -> Response {
    if let Err(e) = can_quan_tri(&state, &req) {
        return loi_resp(e);
    }
    if let Err(e) = kiem_phuong_thuc(req.method(), "/api/modules/tu-xa", "POST") {
        return loi_resp(e);
    }

    let than = match doc_than_object(&state, req, false).await {
        Ok(t) => t,
        Err(e) => return loi_resp(e),
    };

    let api_key_opt: Option<String> = match than.get("api_key") {
        None | Some(Value::Null) => None,
        Some(Value::String(s)) => {
            let t = s.trim();
            if t.is_empty() {
                None
            } else {
                Some(t.to_string())
            }
        }
        Some(_) => {
            return loi_resp(loi_bad_request("«api_key» phải là chuỗi.", "invalid_request"));
        }
    };

    let (ban_ghi, _ht_opt) = match kho_module::kiem_ban_ghi_tu_xa(&than, api_key_opt.as_deref()) {
        Ok(kq) => kq,
        Err(msg) => return loi_resp(loi_bad_request(msg, "invalid_request")),
    };
    let header_values: BTreeMap<String, String> = match than.get("header_them") {
        None | Some(Value::Null) => BTreeMap::new(),
        Some(v) => match kho_module::kiem_header_them(v, api_key_opt.is_some()) {
            Ok((_names, vals)) => vals,
            Err(msg) => return loi_resp(loi_bad_request(msg, "invalid_request")),
        },
    };

    let id = ban_ghi
        .get("id")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let tien_to = ban_ghi
        .get("tien_to")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let base_url = ban_ghi
        .get("base_url")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();

    if let Err(msg) = kiem_va_phan_giai_base_url(&base_url, state.cau_hinh.cho_phep_loopback).await {
        return loi_resp(loi_bad_request(format!("địa chỉ: {msg}"), "invalid_request"));
    }

    let cong_khai = {
        let _khoa = state
            .modules
            .khoa_ghi
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let (catalog, _loi) = kho_module::quet_catalog(&state.cau_hinh);
        let ds_tx = match kho_module::doc_tu_xa_json(&state.cau_hinh.data_dir) {
            Ok(d) => d,
            Err(e) => {
                return loi_resp(LoiApi::new(
                    500_u16,
                    format!("Không đọc được tu_xa.json: {e}"),
                    Some("server_error"),
                    Some("store_unreadable"),
                ));
            }
        };

        if catalog.contains_key(&id)
            || state.nha_cung_cap.tim(&id).is_some()
            || ds_tx
                .iter()
                .any(|m| m.get("id").and_then(Value::as_str) == Some(id.as_str()))
        {
            return loi_resp(LoiApi::new(
                409_u16,
                format!("id «{id}» đã có."),
                Some("invalid_request_error"),
                Some("duplicate_id"),
            ));
        }

        let trung_tien_to = catalog
            .values()
            .find(|c| c.manifest.get("tien_to").and_then(Value::as_str) == Some(tien_to.as_str()))
            .map(|c| c.id.clone())
            .or_else(|| {
                ds_tx
                    .iter()
                    .find(|m| m.get("tien_to").and_then(Value::as_str) == Some(tien_to.as_str()))
                    .and_then(|m| m.get("id").and_then(Value::as_str).map(str::to_string))
            })
            .or_else(|| {
                let mut snap = kho::nap_snapshot_va_model(&state.cau_hinh.data_dir);
                state.nha_cung_cap.gop_vao_snapshot(&mut snap);
                snap.tim_theo_tien_to(&tien_to).map(str::to_string)
            });
        if let Some(chu) = trung_tien_to {
            return loi_resp(LoiApi::new(
                409_u16,
                format!("tiền tố «{tien_to}» đã thuộc module «{chu}»."),
                Some("invalid_request_error"),
                Some("duplicate_prefix"),
            ));
        }

        let ht_luu = if header_values.is_empty() {
            None
        } else {
            Some(&header_values)
        };
        let da_luu = match kho_module::luu_tu_xa(
            &state.cau_hinh,
            ban_ghi,
            api_key_opt.as_deref(),
            ht_luu,
        ) {
            Ok(bg) => bg,
            Err(e) => {
                return loi_resp(LoiApi::new(
                    500_u16,
                    format!("Không lưu được module từ xa: {e}"),
                    Some("server_error"),
                    Some("store_unreadable"),
                ));
            }
        };
        kho_module::cong_khai_tu_xa(&da_luu, &state.cau_hinh, state.bo_giai_ma.as_ref())
    };

    let probe = goi_probe_models(
        &base_url,
        api_key_opt.as_deref(),
        &header_values,
        state.cau_hinh.cho_phep_loopback,
        Duration::from_secs(5_u64),
    )
    .await;
    let suc_khoe = match probe {
        Ok(kq) => {
            // Ghi luôn danh sách vừa thăm dò vào sổ model như «làm mới model», để model hiện ở /v1/models ngay
            // khi đăng ký xong thay vì phải bấm tay (đo 24/12: đăng ký Qwen xong /v1/models không có gì).
            let ghi_so = if kq.ok && !kq.models.is_empty() {
                let _khoa = state.modules.khoa_ghi.lock().unwrap_or_else(|e| e.into_inner());
                // Trong lúc thăm dò, nguồn có thể đã bị xoá hoặc đăng ký lại cùng id với địa chỉ khác: chỉ ghi khi bản ghi
                // còn đúng là nguồn vừa thăm dò, không thì bỏ qua (danh sách đó không còn của ai).
                match tim_ban_ghi_tu_xa(&state.cau_hinh.data_dir, &id) {
                    Ok(Some(bg)) if bg.get("base_url").and_then(Value::as_str) == Some(base_url.as_str()) => {
                        kho_module::cap_nhat_model_so_module(&state.cau_hinh.data_dir, &id, &kq.models).err()
                    }
                    Ok(_) => None,
                    Err(e) => Some(e),
                }
            } else {
                None
            };
            json!({
                "ok": kq.ok,
                "do_tre_ms": kq.do_tre_ms,
                "so_model": kq.models.len(),
                "loi": kq.loi.or(ghi_so.map(|e| format!("Không lưu được sổ model: {e}"))),
            })
        }
        Err(e) => json!({
            "ok": false,
            "do_tre_ms": Value::Null,
            "so_model": 0_u64,
            "loi": e,
        }),
    };

    json_ok(json!({
        "ok": true,
        "module": cong_khai,
        "suc_khoe": suc_khoe,
    }))
}

// ──────────────────────── 9. GET /api/modules/tu-xa/preset ────────────────────────

async fn api_tu_xa_preset(State(state): State<AppState>, req: Request) -> Response {
    if let Err(e) = can_quan_tri(&state, &req) {
        return loi_resp(e);
    }
    if let Err(e) = kiem_phuong_thuc(req.method(), "/api/modules/tu-xa/preset", "GET") {
        return loi_resp(e);
    }
    let preset: Value = serde_json::from_str::<Value>(PRESET_TU_XA_JSON)
        .ok()
        .and_then(|v| v.as_object()?.get("preset").cloned())
        .filter(Value::is_array)
        .unwrap_or_else(|| json!([]));
    json_ok(json!({ "preset": preset }))
}

// ──────────────────────── 10. POST /api/modules/tu-xa/kiem-tra ────────────────────────

async fn api_tu_xa_kiem_tra(State(state): State<AppState>, req: Request) -> Response {
    if let Err(e) = can_quan_tri(&state, &req) {
        return loi_resp(e);
    }
    if let Err(e) = kiem_phuong_thuc(req.method(), "/api/modules/tu-xa/kiem-tra", "POST") {
        return loi_resp(e);
    }

    let than = match doc_than_object(&state, req, false).await {
        Ok(t) => t,
        Err(e) => return loi_resp(e),
    };
    let Some(base_url) = than
        .get("base_url")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
    else {
        return loi_resp(loi_bad_request(
            "địa chỉ: thiếu trường «base_url».",
            "invalid_request",
        ));
    };
    let api_key: Option<String> = match than.get("api_key") {
        None | Some(Value::Null) => None,
        Some(Value::String(s)) => Some(s.trim().to_string()).filter(|x| !x.is_empty()),
        Some(_) => {
            return loi_resp(loi_bad_request("«api_key» phải là chuỗi.", "invalid_request"));
        }
    };
    let mo_hinh: Option<String> = match than.get("model") {
        None | Some(Value::Null) => None,
        Some(Value::String(s)) => Some(s.trim().to_string()).filter(|x| !x.is_empty()),
        Some(_) => {
            return loi_resp(loi_bad_request("«model» phải là chuỗi.", "invalid_request"));
        }
    };

    if let Err(msg) = kiem_va_phan_giai_base_url(base_url, state.cau_hinh.cho_phep_loopback).await {
        return loi_resp(loi_bad_request(format!("địa chỉ: {msg}"), "invalid_request"));
    }

    let header_values: BTreeMap<String, String> = match than.get("header_them") {
        None | Some(Value::Null) => BTreeMap::new(),
        Some(v) => match kho_module::kiem_header_them(v, api_key.is_some()) {
            Ok((_names, vals)) => vals,
            Err(msg) => return loi_resp(loi_bad_request(msg, "invalid_request")),
        },
    };
    let kq = match goi_probe_models(
        base_url,
        api_key.as_deref(),
        &header_values,
        state.cau_hinh.cho_phep_loopback,
        Duration::from_secs(5_u64),
    )
    .await
    {
        Ok(k) => k,
        Err(msg) => {
            return json_ok(json!({
                "ok": false,
                "do_tre_ms": Value::Null,
                "so_model": 0_u64,
                "loai": "dia_chi",
                "thong_diep": format!("Không kết nối được tới địa chỉ: {msg}."),
            }));
        }
    };

    if !kq.ok {
        let (loai, thong_diep) = match kq.status {
            Some(401_u16 | 403_u16) => (
                "khoa",
                "Khoá API sai hoặc hết hạn (nhà cung cấp trả 401/403).".to_string(),
            ),
            Some(429_u16) => (
                "han_muc",
                "Hết hạn mức gọi — chờ rồi thử lại sau.".to_string(),
            ),
            Some(404_u16) => (
                "dia_chi",
                "Địa chỉ không có đường /models — kiểm lại base_url (thường kết thúc bằng /v1)."
                    .to_string(),
            ),
            _ => (
                "dia_chi",
                format!(
                    "Không kết nối được tới địa chỉ: {}.",
                    kq.loi.unwrap_or_else(|| "lỗi không xác định".to_string())
                ),
            ),
        };
        return json_ok(json!({
            "ok": false,
            "do_tre_ms": kq.do_tre_ms,
            "so_model": kq.models.len(),
            "loai": loai,
            "thong_diep": thong_diep,
        }));
    }

    if let Some(ref yeu_cau_model) = mo_hinh {
        let co = kq.models.iter().any(|(id, _)| id == yeu_cau_model);
        if !co {
            return json_ok(json!({
                "ok": false,
                "do_tre_ms": kq.do_tre_ms,
                "so_model": kq.models.len(),
                "loai": "mo_hinh",
                "thong_diep": format!(
                    "Không thấy model «{yeu_cau_model}» trong {} model nhà này trả về.",
                    kq.models.len()
                ),
            }));
        }
        return json_ok(json!({
            "ok": true,
            "do_tre_ms": kq.do_tre_ms,
            "so_model": kq.models.len(),
            "loai": Value::Null,
            "thong_diep": Value::Null,
            "mo_hinh_co": true,
        }));
    }

    json_ok(json!({
        "ok": true,
        "do_tre_ms": kq.do_tre_ms,
        "so_model": kq.models.len(),
        "loai": Value::Null,
        "thong_diep": Value::Null,
    }))
}

// ──────────────────────── 11. POST /api/modules/do-nut-gpu ────────────────────────

async fn api_do_nut_gpu(State(state): State<AppState>, req: Request) -> Response {
    if let Err(e) = can_quan_tri(&state, &req) {
        return loi_resp(e);
    }
    if let Err(e) = kiem_phuong_thuc(req.method(), "/api/modules/do-nut-gpu", "POST") {
        return loi_resp(e);
    }

    let than = match doc_than_object(&state, req, false).await {
        Ok(t) => t,
        Err(e) => return loi_resp(e),
    };
    let Some(base_url) = than
        .get("base_url")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
    else {
        return loi_resp(loi_bad_request("Thiếu trường «base_url».", "invalid_request"));
    };
    let api_key: Option<String> = match than.get("api_key") {
        None | Some(Value::Null) => None,
        Some(Value::String(s)) => Some(s.trim().to_string()).filter(|x| !x.is_empty()),
        Some(_) => {
            return loi_resp(loi_bad_request("«api_key» phải là chuỗi.", "invalid_request"));
        }
    };

    let (parsed_url, host, port, ip) =
        match kiem_va_phan_giai_base_url(base_url, state.cau_hinh.cho_phep_loopback).await {
            Ok(kq) => kq,
            Err(msg) => return loi_resp(loi_bad_request(msg, "invalid_request")),
        };
    let url_chuan = parsed_url.as_str().trim_end_matches('/').to_string();
    let origin = format!(
        "{}://{}{}",
        parsed_url.scheme(),
        if host.contains(':') {
            format!("[{host}]")
        } else {
            host.clone()
        },
        parsed_url
            .port()
            .map(|p| format!(":{p}"))
            .unwrap_or_default()
    );

    let client = match tao_client_ghim_ip(
        &host,
        port,
        ip,
        Duration::from_secs(5_u64),
        Duration::from_secs(3_u64),
    ) {
        Ok(c) => c,
        Err(msg) => {
            return loi_resp(LoiApi::new(
                502_u16,
                format!("Không kết nối được tới nút GPU: {msg}"),
                Some("api_error"),
                Some("upstream_unreachable"),
            ));
        }
    };

    let empty_headers = BTreeMap::new();
    let bat_dau = Instant::now();
    let mut doc_duoc_health = false;
    let mut co_health = false;
    let mut co_w2a = false;
    let mut co_loi_mang = false;
    let mut telemetry = json!({
        "ok": false,
        "phien_ban": "",
        "gpu": [],
        "mo_hinh_da_nap": [],
        "hang_doi": { "dang_chay": 0_u64, "cho": 0_u64 },
    });
    let mut manifest_nut = json!({
        "id": "",
        "ten": "Máy GPU",
        "kha_nang": ["chat"],
        "mo_hinh": [],
        "gioi_han_dong_thoi": 1_u64,
    });

    // 1. GET /health
    let (rb_h, _) = gan_header_tu_xa(
        client.get(format!("{origin}/health")),
        api_key.as_deref(),
        &empty_headers,
    );
    let do_tre_ms = match rb_h.send().await {
        Ok(r) => {
            let dt = bat_dau.elapsed().as_millis() as u64;
            if r.status().as_u16() == 200_u16
                && let Ok(raw) = doc_body_co_tran(r, TRAN_JSON_PROBE).await
                && let Ok(j) = serde_json::from_slice::<Value>(&raw)
            {
                doc_duoc_health = true;
                // Xét `ok` trên phản hồi gốc, không phụ thuộc bước làm sạch có giữ trường này hay không.
                let ok_goc = j.get("ok").and_then(Value::as_bool) != Some(false);
                telemetry = lam_sach_telemetry_gpu(&j);
                co_health = ok_goc && telemetry.get("ok").and_then(Value::as_bool) != Some(false);
                if !co_health
                    && let Some(obj) = telemetry.as_object_mut()
                {
                    obj.insert("ok".to_string(), Value::Bool(false));
                }
            }
            dt
        }
        Err(_) => {
            co_loi_mang = true;
            bat_dau.elapsed().as_millis() as u64
        }
    };

    // 2. GET /.well-known/w2a-node
    let (rb_n, _) = gan_header_tu_xa(
        client.get(format!("{origin}/.well-known/w2a-node")),
        api_key.as_deref(),
        &empty_headers,
    );
    match rb_n.send().await {
        Ok(r) => {
            if r.status().as_u16() == 200_u16
                && let Ok(raw) = doc_body_co_tran(r, TRAN_JSON_PROBE).await
                && let Ok(j) = serde_json::from_slice::<Value>(&raw)
            {
                // JSON lỗi trả kèm 200 không phải manifest nút.
                let chuoi_hop_le = |v: &Value| v.as_str().is_some_and(|s| !s.trim().is_empty());
                let danh_sach_hop_le = |v: &Value| {
                    v.as_array().is_some_and(|a| a.iter().all(chuoi_hop_le))
                };
                // ID chỉ là dấu hiệu nhận diện khi đúng cú pháp như bước
                // làm sạch manifest, không lấy giá trị mặc định làm bằng chứng.
                let id_hop_le = |v: &Value| {
                    v.as_str().is_some_and(|s| {
                        let t = s.trim().to_ascii_lowercase();
                        !t.is_empty()
                            && t.len() <= 41
                            && t.as_bytes()[0].is_ascii_alphanumeric()
                            && t.bytes().all(|b| {
                                b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-'
                            })
                    })
                };
                // Mã khả năng lạ chỉ bị bỏ ở bước làm sạch manifest,
                // không loại cả manifest; ở đây chỉ đòi đúng dạng
                // danh sách chuỗi.
                if j.get("error").is_none_or(Value::is_null)
                    && j.get("ok") != Some(&Value::Bool(false))
                    && j.get("id").is_none_or(chuoi_hop_le)
                    && j.get("kha_nang").is_none_or(danh_sach_hop_le)
                    && j.get("mo_hinh").is_none_or(danh_sach_hop_le)
                    && (j.get("id").is_some_and(id_hop_le)
                        || j.get("kha_nang").is_some()
                        || j.get("mo_hinh").is_some())
                {
                    manifest_nut = lam_sach_manifest_nut(&j);
                    co_w2a = true;
                }
            }
        }
        Err(_) => {
            co_loi_mang = true;
        }
    }

    // 3. Fallback GET /models khi không có w2a-node
    let mut co_models = false;
    if !co_w2a {
        let (rb_m, _) = gan_header_tu_xa(
            client.get(format!("{url_chuan}/models")),
            api_key.as_deref(),
            &empty_headers,
        );
        match rb_m.send().await {
            Ok(r) => {
                if r.status().as_u16() == 200_u16
                    && let Ok(raw) = doc_body_co_tran(r, TRAN_JSON_MODELS).await
                    && let Ok(models) = trich_danh_sach_models_tu_json(&raw)
                {
                    let ids: Vec<Value> = models
                        .into_iter()
                        .take(TRAN_MO_HINH_GPU)
                        .map(|(id, _)| Value::String(lam_sach_chuoi(Some(&Value::String(id)), "", DO_DAI_MO_HINH)))
                        .filter(|v| v.as_str().is_some_and(|s| !s.is_empty()))
                        .collect();
                    if let Some(obj) = manifest_nut.as_object_mut() {
                        obj.insert("mo_hinh".to_string(), Value::Array(ids));
                    }
                    co_models = true;
                }
            }
            Err(_) => {
                co_loi_mang = true;
            }
        }
    }

    if !doc_duoc_health && !co_w2a && !co_models && co_loi_mang {
        return loi_resp(LoiApi::new(
            502_u16,
            "Không kết nối được tới nút GPU.",
            Some("api_error"),
            Some("upstream_unreachable"),
        ));
    }

    json_ok(json!({
        "ok": co_health || co_w2a || co_models,
        "co_w2a": co_w2a,
        "base_url": url_chuan,
        "do_tre_ms": do_tre_ms,
        "id": manifest_nut.get("id").cloned().unwrap_or_else(|| json!("")),
        "ten": manifest_nut.get("ten").cloned().unwrap_or_else(|| json!("Máy GPU")),
        "gpu": telemetry.get("gpu").cloned().unwrap_or_else(|| json!([])),
        "mo_hinh": manifest_nut.get("mo_hinh").cloned().unwrap_or_else(|| json!([])),
        "mo_hinh_da_nap": telemetry.get("mo_hinh_da_nap").cloned().unwrap_or_else(|| json!([])),
        "kha_nang": manifest_nut.get("kha_nang").cloned().unwrap_or_else(|| json!(["chat"])),
        "gioi_han_dong_thoi": manifest_nut.get("gioi_han_dong_thoi").cloned().unwrap_or_else(|| json!(1_u64)),
        "hang_doi": telemetry.get("hang_doi").cloned().unwrap_or_else(|| json!({ "dang_chay": 0_u64, "cho": 0_u64 })),
        "manifest": manifest_nut,
        "telemetry": telemetry,
    }))
}

// ──────────────────────── 12. GET /api/modules/{id}/ke-hoach-cai ────────────────────────

async fn api_ke_hoach_cai(
    State(state): State<AppState>,
    AxumPath(id): AxumPath<String>,
    req: Request,
) -> Response {
    if let Err(e) = can_quan_tri(&state, &req) {
        return loi_resp(e);
    }
    if let Err(e) = kiem_phuong_thuc(req.method(), &format!("/api/modules/{id}/ke-hoach-cai"), "GET")
    {
        return loi_resp(e);
    }
    if let Err(e) = kiem_id_module_route(&id) {
        return loi_resp(e);
    }
    let (catalog, _loi) = kho_module::quet_catalog(&state.cau_hinh);
    let git_mods = state.nguon_git.modules_tu_git();
    match kho_module::ke_hoach_cai(&id, &catalog, &git_mods) {
        Ok(val) => json_ok(val),
        Err(e) => loi_resp(e),
    }
}

// ──────────────────────── 13. POST /api/modules/{id}/bat-tat ────────────────────────

async fn api_bat_tat(
    State(state): State<AppState>,
    AxumPath(id): AxumPath<String>,
    req: Request,
) -> Response {
    if let Err(e) = can_quan_tri(&state, &req) {
        return loi_resp(e);
    }
    if let Err(e) = kiem_phuong_thuc(req.method(), &format!("/api/modules/{id}/bat-tat"), "POST") {
        return loi_resp(e);
    }
    if let Err(e) = kiem_id_module_route(&id) {
        return loi_resp(e);
    }
    let than = match doc_than_object(&state, req, false).await {
        Ok(t) => t,
        Err(e) => return loi_resp(e),
    };
    let Some(bat) = than.get("bat").and_then(Value::as_bool) else {
        return loi_resp(loi_bad_request(
            "Thiếu hoặc sai trường «bat» (cần true hoặc false).",
            "invalid_request",
        ));
    };

    let _khoa = state
        .modules
        .khoa_ghi
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    match kho_module::dat_bat_tu_xa(&state.cau_hinh, &id, bat, state.bo_giai_ma.as_ref()) {
        Ok(Some(())) => json_ok(json!({ "ok": true, "id": id, "bat": bat })),
        Ok(None) => loi_resp(loi_khong_tim_thay(format!("Không tìm thấy module từ xa «{id}»."))),
        Err(e) => loi_resp(LoiApi::new(
            500_u16,
            format!("Không cập nhật được trạng thái module: {e}"),
            Some("server_error"),
            Some("store_unreadable"),
        )),
    }
}

// ──────────────────────── 14. POST /api/modules/{id}/cai ────────────────────────

fn la_khoa_bi_mat(khoa: &str, bi_mat_tu_mf: &BTreeSet<String>) -> bool {
    if bi_mat_tu_mf.contains(khoa) {
        return true;
    }
    let lower = khoa.to_ascii_lowercase();
    lower.contains("key")
        || lower.contains("token")
        || lower.contains("secret")
        || lower.contains("cookie")
        || lower.contains("password")
        || lower.contains("bi_mat")
        || lower.contains("authorization")
        || lower.contains("headers")
        || lower.contains("header")
        || lower.contains("auth")
}

async fn api_cai(
    State(state): State<AppState>,
    AxumPath(id): AxumPath<String>,
    req: Request,
) -> Response {
    if let Err(e) = can_quan_tri(&state, &req) {
        return loi_resp(e);
    }
    if let Err(e) = kiem_phuong_thuc(req.method(), &format!("/api/modules/{id}/cai"), "POST") {
        return loi_resp(e);
    }
    if let Err(e) = kiem_id_module_route(&id) {
        return loi_resp(e);
    }

    let than = match doc_than_object(&state, req, false).await {
        Ok(t) => t,
        Err(e) => return loi_resp(e),
    };
    let Some(cau_hinh_moi) = than.get("cau_hinh").and_then(Value::as_object) else {
        return loi_resp(loi_bad_request(
            "Thân cần dạng {\"cau_hinh\": {...}}.",
            "invalid_request",
        ));
    };

    cai_module(&state, &id, cau_hinh_moi).await
}

/// Ghép cấu hình mới vào cấu hình cũ, gọi thật, đạt thì lưu và cho phục vụ ngay. Nơi gọi đã kiểm quyền quản trị và mã module.
pub(crate) async fn cai_module(state: &AppState, id: &str, cau_hinh_moi: &Map<String, Value>) -> Response {
    let (catalog, _loi) = kho_module::quet_catalog(&state.cau_hinh);
    let manifest = catalog.get(id).map(|m| &m.manifest);
    let la_module_rust = manifest.is_some() && module_rust::co_ban_rust(id);
    let dung_khoa_api = module_dung_san::co(id);
    let nhan_cookie = state.nha_cung_cap.nhan_cookie(id);
    let cai_duoc = manifest.is_some() && (la_module_rust || dung_khoa_api || nhan_cookie.is_some());
    if !cai_duoc && state.nha_cung_cap.tim(id).is_none() {
        return loi_resp(if manifest.is_some() {
            loi_chua_co_rust()
        } else {
            loi_khong_tim_thay(format!("Không tìm thấy module «{id}»."))
        });
    }

    // Kiểu từng trường theo manifest; nhà cung cấp dựng sẵn chưa có manifest thì đoán theo tên trường.
    let kieu_mf: BTreeMap<&str, &str> = manifest
        .and_then(|m| m.get("truong_cau_hinh").and_then(Value::as_array))
        .into_iter()
        .flatten()
        .filter_map(|t| Some((t.get("khoa")?.as_str()?.trim(), t.get("kieu").and_then(Value::as_str).unwrap_or("chuoi"))))
        .collect();
    if !kieu_mf.is_empty()
        && let Some(la) = cau_hinh_moi.keys().find(|k| !kieu_mf.contains_key(k.as_str()))
    {
        return loi_resp(loi_bad_request(
            format!("Khoá cấu hình «{la}» không được khai báo trong manifest."),
            "invalid_request",
        ));
    }
    let kieu = |k: &str| match kieu_mf.get(k).copied() {
        Some("danh_sach_bi_mat") => "danh_sach_bi_mat",
        Some("bi_mat") => "bi_mat",
        None if kieu_mf.is_empty() && la_khoa_bi_mat(k, &BTreeSet::new()) => "bi_mat",
        _ => "chuoi",
    };
    let loi_kho = |e: String| {
        loi_resp(LoiApi::new(
            500_u16,
            format!("Không đọc hoặc lưu được cấu hình module: {e}"),
            Some("server_error"),
            Some("store_unreadable"),
        ))
    };

    let _luot_cai = state.module_rust.khoa_cai.lock().await;
    let mut cau_hinh = match kho_module::CauHinhGhep::doc(&state.cau_hinh, state.bo_giai_ma.as_ref(), id) {
        Ok(c) => c,
        Err(e) => return loi_kho(e),
    };
    // Khoá quản trị tự gõ trong thân yêu cầu, lấy TRƯỚC lần trộn đầu
    // tiên với khoá đã lưu: mảng, chuỗi, hoặc phần «them»; «giu» không
    // tính. Sau khi trộn không còn phân biệt được khoá tự gõ với khoá cũ.
    let khoa_tu_go: Vec<String> = if dung_khoa_api {
        let mut ds: Vec<String> = Vec::new();
        for truong in ["api_keys", "api_key"] {
            if let Some(v) = cau_hinh_moi.get(truong) {
                let phan = if v.is_object() { &v["them"] } else { v };
                for k in crate::chuyen_tiep_openai::ds_khoa(phan) {
                    if !ds.contains(&k) {
                        ds.push(k);
                    }
                }
            }
        }
        ds
    } else {
        Vec::new()
    };
    let cu = cau_hinh.day_du();
    if let Err(e) = cau_hinh.ghep(cau_hinh_moi, kieu) {
        return loi_resp(loi_bad_request(e, "invalid_request"));
    }

    // Module Rust: gọi thật bằng cấu hình mới trước, đạt mới lưu và thay bản đang chạy.
    let mut moi = None;
    if la_module_rust && let Some(mf) = manifest {
        let kq = async {
            let m = module_rust::dung_module(state, mf, id, &cau_hinh.day_du()).map_err(|e| (e, None))?;
            let doi = m.kiem().await.map_err(|e| (e, m.de_nghi_tin()))?;
            if doi.is_empty() {
                return Ok(m);
            }
            cau_hinh.ghep(&doi, kieu).map_err(|e| (e, None))?;
            module_rust::dung_module(state, mf, id, &cau_hinh.day_du()).map_err(|e| (e, None))
        }
        .await;
        match kq {
            Ok(m) => moi = Some(m),
            Err((e, tin)) => {
                let mut than = json!({ "ok": false, "ket_qua_tung_khoa": [], "loi": e });
                if let Some(t) = tin {
                    than["tin_chung_chi"] = state.module_rust.moi_tin(id, t);
                }
                return json_ma(StatusCode::BAD_REQUEST, than);
            }
        }
    }

    // API dùng khoá: kiểm từng khoá, bỏ khoá mới không gọi được, dùng được ngay không cần khởi động lại.
    let mut tung_khoa = Vec::new();
    let mut ncc_moi = None;
    if dung_khoa_api {
        let kiem = module_dung_san::kiem(&state.cau_hinh, id, &cu, &cau_hinh.day_du(), &khoa_tu_go).await;
        tung_khoa = kiem.tung_khoa;
        match kiem.kq {
            Ok((ncc, ghi_de)) => {
                ncc_moi = Some(ncc);
                if let Err(e) = cau_hinh.ghep(&ghi_de, kieu) {
                    return loi_resp(loi_bad_request(e, "invalid_request"));
                }
            }
            Err(e) => {
                return json_ma(
                    StatusCode::BAD_REQUEST,
                    json!({ "ok": false, "ket_qua_tung_khoa": tung_khoa, "loi": e }),
                );
            }
        }
    }

    // Cookie dán tay: cookie mới phải được nhà cung cấp nhận thì mới lưu.
    if let Some((ncc, truong)) = &nhan_cookie {
        let da_co = ds_cookie(cu.get(*truong));
        let mut tot = Vec::new();
        for c in ds_cookie(cau_hinh.day_du().get(*truong)) {
            if !da_co.contains(&c) {
                let kq = ncc.kiem_cookie(&c).await;
                let ok = kq.is_ok();
                tung_khoa.push(json!({"khoa": kho::che_bi_mat(&c), "ok": ok, "loi": kq.err()}));
                if !ok {
                    continue;
                }
            }
            tot.push(json!(c));
        }
        let co = |ok: bool| tung_khoa.iter().any(|k| k["ok"] == ok);
        if co(false) {
            if !co(true) {
                return json_ma(
                    StatusCode::BAD_REQUEST,
                    json!({ "ok": false, "ket_qua_tung_khoa": tung_khoa, "loi": "Không mục nào vừa dán dùng được. Xem lý do ở từng mục." }),
                );
            }
            if let Err(e) = cau_hinh.ghep(&Map::from_iter([(truong.to_string(), Value::Array(tot))]), kieu) {
                return loi_resp(loi_bad_request(e, "invalid_request"));
            }
        }
    }

    let _khoa = state
        .modules
        .khoa_ghi
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    if let Err(e) = cau_hinh.luu(&state.cau_hinh, id) {
        return loi_kho(e);
    }
    if let Some(m) = moi {
        module_rust::dat(state, id, m);
    }
    if let Some(n) = ncc_moi {
        state.nha_cung_cap.dang_ky(n);
    }
    if let Some((ncc, truong)) = nhan_cookie {
        ncc.nap_cookie(&ds_cookie(cau_hinh.day_du().get(truong)));
    }
    json_ok(json!({ "ok": true, "ket_qua_tung_khoa": tung_khoa, "loi": Value::Null }))
}

// ──────────────────────── 15. POST /api/modules/{id}/tin-chung-chi ────────────────────────

async fn api_tin_chung_chi(
    State(state): State<AppState>,
    AxumPath(id): AxumPath<String>,
    req: Request,
) -> Response {
    if let Err(e) = can_quan_tri(&state, &req) {
        return loi_resp(e);
    }
    if let Err(e) = kiem_phuong_thuc(req.method(), &format!("/api/modules/{id}/tin-chung-chi"), "POST")
    {
        return loi_resp(e);
    }
    if let Err(e) = kiem_id_module_route(&id) {
        return loi_resp(e);
    }

    let than = match doc_than_object(&state, req, false).await {
        Ok(t) => t,
        Err(e) => return loi_resp(e),
    };
    let (Some(cau_hinh), Some(ve), Some(ma)) = (
        than.get("cau_hinh").and_then(Value::as_object),
        than.get("ve").and_then(Value::as_str),
        than.get("ma_hien_thi").and_then(Value::as_str),
    ) else {
        return loi_resp(loi_bad_request(
            "Thân cần dạng {\"cau_hinh\": {...}, \"ve\": \"...\", \"ma_hien_thi\": \"...\"}.",
            "invalid_request",
        ));
    };

    if module_rust::co_ban_rust(&id) {
        let Some((truong, van_tay)) = state.module_rust.doi_ve_tin(&id, ve, ma) else {
            return json_ma(
                StatusCode::BAD_REQUEST,
                json!({ "ok": false, "ket_qua_tung_khoa": [], "loi": "Lời mời tin chứng chỉ đã hết hạn hoặc không đúng. Bấm Lưu để xem lại mã mới." }),
            );
        };
        // Cài lại như thường, thêm vân tay đã xác nhận: chứng chỉ mà đổi tiếp thì lượt cài này cũng hỏng.
        let mut moi = cau_hinh.clone();
        moi.insert(truong.to_string(), json!(van_tay));
        return cai_module(&state, &id, &moi).await;
    }

    let (catalog, _loi) = kho_module::quet_catalog(&state.cau_hinh);
    if state.nha_cung_cap.tim(&id).is_some() {
        return loi_resp(loi_bad_request(
            "Module dựng sẵn không hỗ trợ vé tin chứng chỉ.",
            "invalid_ticket",
        ));
    }
    if catalog.contains_key(&id) {
        return loi_resp(loi_chua_co_rust());
    }

    loi_resp(loi_khong_tim_thay(format!("Không tìm thấy module «{id}».")))
}

// ──────────────────────── 16. DELETE /api/modules/{id} ────────────────────────

fn tim_dang_duoc_can_boi(catalog: &BTreeMap<String, MucCatalogDayDu>, id: &str) -> Vec<String> {
    let mut ra = Vec::new();
    for (other_id, muc) in catalog {
        if other_id == id {
            continue;
        }
        if let Some(arr) = muc.manifest.get("can_module").and_then(Value::as_array)
            && arr.iter().any(|v| v.as_str() == Some(id))
        {
            ra.push(other_id.clone());
        }
    }
    ra.sort();
    ra
}

async fn api_go_module(
    State(state): State<AppState>,
    AxumPath(id): AxumPath<String>,
    req: Request,
) -> Response {
    if let Err(e) = can_quan_tri(&state, &req) {
        return loi_resp(e);
    }
    if let Err(e) = kiem_phuong_thuc(req.method(), &format!("/api/modules/{id}"), "DELETE") {
        return loi_resp(e);
    }
    if let Err(e) = kiem_id_module_route(&id) {
        return loi_resp(e);
    }

    enum LoaiGo {
        TuXa,
        Anh,
        DuLieu {
            hoi_giu_phu_thuoc: Vec<String>,
            nap_lai: Value,
            rac: std::path::PathBuf,
        },
    }

    let kq_go = {
        let _khoa = state
            .modules
            .khoa_ghi
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let (catalog, _loi) = kho_module::quet_catalog(&state.cau_hinh);
        let dang_duoc_can = tim_dang_duoc_can_boi(&catalog, &id);
        if !dang_duoc_can.is_empty() {
            return json_ma(
                StatusCode::CONFLICT,
                json!({
                    "ok": false,
                    "ma": "module_dang_duoc_can",
                    "id": id,
                    "dang_duoc_can_boi": dang_duoc_can,
                }),
            );
        }

        let la_tu_xa = match tim_ban_ghi_tu_xa(&state.cau_hinh.data_dir, &id) {
            Ok(Some(_)) => true,
            // Bản ghi đã mất nhưng còn dấu chờ xoá: dọn bí mật sót qua
            // xoa_tu_xa trước nhánh catalog, không dấu thì đi tiếp như cũ.
            Ok(None) => match kho_module::xoa_tu_xa(&state.cau_hinh.data_dir, &id) {
                Ok(da_don) => da_don,
                Err(e) => {
                    return loi_resp(LoiApi::new(
                        500_u16,
                        format!("Không xoá được module từ xa: {e}"),
                        Some("server_error"),
                        Some("store_unreadable"),
                    ));
                }
            },
            Err(e) => {
                return loi_resp(LoiApi::new(
                    500_u16,
                    format!("Không đọc được tu_xa.json: {e}"),
                    Some("server_error"),
                    Some("store_unreadable"),
                ));
            }
        };

        if la_tu_xa {
            if let Err(e) = kho_module::xoa_tu_xa(&state.cau_hinh.data_dir, &id) {
                return loi_resp(LoiApi::new(
                    500_u16,
                    format!("Không xoá được module từ xa: {e}"),
                    Some("server_error"),
                    Some("store_unreadable"),
                ));
            }
            let _ = kho_module::xoa_model_cai_dat(&state.cau_hinh.data_dir, &id);
            LoaiGo::TuXa
        } else if let Some(muc) = catalog.get(&id) {
            if muc.nguon == "anh" {
                let co_cau_hinh = kho::co_cau_hinh_module(&state.cau_hinh.data_dir, &id);
                if !co_cau_hinh {
                    return loi_resp(loi_bad_request(
                        format!(
                            "Module «{id}» đi kèm ảnh: mã nằm trong ảnh nên không xoá được, và hiện chưa cài cấu hình nào để gỡ."
                        ),
                        "invalid_request",
                    ));
                }
                if let Err(e) = kho_module::xoa_cau_hinh_module(&state.cau_hinh.data_dir, &id) {
                    return loi_resp(LoiApi::new(
                        500_u16,
                        e,
                        Some("server_error"),
                        Some("store_unreadable"),
                    ));
                }
                let _ = kho_module::xoa_model_cai_dat(&state.cau_hinh.data_dir, &id);
                LoaiGo::Anh
            } else {
                let can_cu: Vec<String> = muc
                    .manifest
                    .get("can_module")
                    .and_then(Value::as_array)
                    .map(|a| {
                        a.iter()
                            .filter_map(|v| v.as_str().map(str::to_string))
                            .collect()
                    })
                    .unwrap_or_default();

                // Kiểm tra đường dẫn thư mục không phải symlink trước khi đổi tên.
                if let Ok(meta) = fs::symlink_metadata(&muc.thu_muc)
                    && meta.file_type().is_symlink()
                {
                    return loi_resp(loi_bad_request(
                        "Thư mục module không được là liên kết tượng trưng.",
                        "invalid_request",
                    ));
                }
                let Some(cha) = muc.thu_muc.parent() else {
                    return loi_resp(LoiApi::new(
                        500_u16,
                        "Không xác định được thư mục cha của module.",
                        Some("server_error"),
                        Some("internal_error"),
                    ));
                };
                let rac = cha.join(format!(".xoa-{id}-{}", sinh_hex_ngau_nhien_8()));
                if let Err(e) = fs::rename(&muc.thu_muc, &rac) {
                    return loi_resp(LoiApi::new(
                        500_u16,
                        format!("Không gỡ được thư mục module: {e}"),
                        Some("server_error"),
                        Some("internal_error"),
                    ));
                }
                if let Err(e) = kho_module::xoa_cau_hinh_module(&state.cau_hinh.data_dir, &id) {
                    let _ = fs::rename(&rac, &muc.thu_muc);
                    return loi_resp(LoiApi::new(
                        500_u16,
                        e,
                        Some("server_error"),
                        Some("store_unreadable"),
                    ));
                }
                let _ = kho_module::xoa_model_cai_dat(&state.cau_hinh.data_dir, &id);
                let _ = kho_module::xoa_cho_duyet(&state.cau_hinh.data_dir, &id);

                let (catalog_moi, loi_moi) = kho_module::quet_catalog(&state.cau_hinh);
                let (them, doi, go) = state.modules.cap_nhat_snapshot(&catalog_moi);
                let loi_json: Vec<Value> = loi_moi.iter().map(|l| l.thanh_json()).collect();

                let mut hoi_giu_phu_thuoc: Vec<String> = can_cu
                    .into_iter()
                    .filter(|d| {
                        catalog_moi.contains_key(d)
                            && tim_dang_duoc_can_boi(&catalog_moi, d).is_empty()
                    })
                    .collect();
                hoi_giu_phu_thuoc.sort();

                LoaiGo::DuLieu {
                    hoi_giu_phu_thuoc,
                    nap_lai: json!({
                        "them": them,
                        "doi": doi,
                        "go": go,
                        "loi": loi_json,
                    }),
                    rac,
                }
            }
        } else {
            return loi_resp(loi_khong_tim_thay(format!("Không có module «{id}».")));
        }
    };

    module_rust::go(&state, &id);
    let chua_luu = state.nguon_git.da_go(&state.cau_hinh, &id).is_err().then_some(
        "Đã gỡ nhưng chưa lưu được dấu đã gỡ: khởi động lại máy chủ thì module có thể tự cài lại.",
    );

    match kq_go {
        LoaiGo::TuXa => json_ok(json!({ "ok": true, "id": id, "loai": "tu_xa", "canh_bao": chua_luu })),
        LoaiGo::Anh => json_ok(json!({
            "ok": true,
            "id": id,
            "ghi_chu": "đã gỡ cấu hình; mã đi kèm ảnh vẫn còn",
            "canh_bao": chua_luu,
        })),
        LoaiGo::DuLieu {
            hoi_giu_phu_thuoc,
            nap_lai,
            rac,
        } => {
            let rac_hien = rac.display().to_string();
            let don = tokio::task::spawn_blocking(move || fs::remove_dir_all(&rac)).await;
            let canh_bao = match don {
                Ok(Ok(())) => json!(chua_luu),
                _ => {
                    let rac = format!("Chưa dọn được thư mục rác {rac_hien}, cần xoá tay.");
                    json!(chua_luu.map_or(rac.clone(), |c| format!("{rac} {c}")))
                }
            };
            json_ok(json!({
                "ok": true,
                "id": id,
                "nap_lai": nap_lai,
                "hoi_giu_phu_thuoc": hoi_giu_phu_thuoc,
                "canh_bao": canh_bao,
            }))
        }
    }
}

// ──────────────────────── 17. DELETE /api/modules/{id}/khoa ────────────────────────

async fn api_xoa_khoa(
    State(state): State<AppState>,
    AxumPath(id): AxumPath<String>,
    req: Request,
) -> Response {
    if let Err(e) = can_quan_tri(&state, &req) {
        return loi_resp(e);
    }
    if let Err(e) = kiem_phuong_thuc(req.method(), &format!("/api/modules/{id}/khoa"), "DELETE") {
        return loi_resp(e);
    }
    if let Err(e) = kiem_id_module_route(&id) {
        return loi_resp(e);
    }

    let _khoa = state
        .modules
        .khoa_ghi
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let (catalog, _loi) = kho_module::quet_catalog(&state.cau_hinh);
    let la_tu_xa = match tim_ban_ghi_tu_xa(&state.cau_hinh.data_dir, &id) {
        Ok(opt) => opt.is_some(),
        Err(e) => {
            return loi_resp(LoiApi::new(
                500_u16,
                format!("Không đọc được tu_xa.json: {e}"),
                Some("server_error"),
                Some("store_unreadable"),
            ));
        }
    };

    if la_tu_xa && !catalog.contains_key(&id) {
        return json_ma(
            StatusCode::BAD_REQUEST,
            json!({ "ok": false, "ma": "module_tu_xa" }),
        );
    }
    if !catalog.contains_key(&id) {
        return loi_resp(loi_khong_tim_thay(format!("Không có module «{id}».")));
    }

    match kho_module::xoa_cau_hinh_module(&state.cau_hinh.data_dir, &id) {
        Ok(da_xoa) => {
            module_rust::go(&state, &id);
            json_ok(json!({ "ok": true, "id": id, "da_xoa": da_xoa }))
        }
        Err(e) => loi_resp(LoiApi::new(
            500_u16,
            format!("Không xoá được khoá module: {e}"),
            Some("server_error"),
            Some("store_unreadable"),
        )),
    }
}

// ──────────────────────── 18. GET /api/modules/{id}/suc-khoe ────────────────────────

async fn api_suc_khoe(
    State(state): State<AppState>,
    AxumPath(id): AxumPath<String>,
    req: Request,
) -> Response {
    if let Err(e) = can_quan_tri(&state, &req) {
        return loi_resp(e);
    }
    if let Err(e) = kiem_phuong_thuc(req.method(), &format!("/api/modules/{id}/suc-khoe"), "GET") {
        return loi_resp(e);
    }
    if let Err(e) = kiem_id_route(&id) {
        return loi_resp(e);
    }

    if let Some(m) = state.module_rust.tim(&id) {
        return json_ok(m.suc_khoe().await);
    }
    crate::quan_tri::suc_khoe::kiem_suc_khoe_module(&state, &id).await
}

// ──────────────────────── 19. GET /api/modules/{id}/jwt-trang-thai ────────────────────────

async fn api_jwt_trang_thai(
    State(state): State<AppState>,
    AxumPath(id): AxumPath<String>,
    req: Request,
) -> Response {
    if let Err(e) = can_quan_tri(&state, &req) {
        return loi_resp(e);
    }
    if let Err(e) =
        kiem_phuong_thuc(req.method(), &format!("/api/modules/{id}/jwt-trang-thai"), "GET")
    {
        return loi_resp(e);
    }
    if let Err(e) = kiem_id_route(&id) {
        return loi_resp(e);
    }

    let (catalog, _loi) = kho_module::quet_catalog(&state.cau_hinh);
    if let Some(muc) = catalog.get(&id) {
        let p = muc.thu_muc.join("module.py");
        if let Ok(meta) = fs::symlink_metadata(&p)
            && meta.is_file()
            && !meta.file_type().is_symlink()
            && meta.len() <= TOI_DA_TEP_MODULE_PY
            && let Ok(noi_dung) = fs::read_to_string(&p)
            && noi_dung.contains("def jwt_trang_thai")
        {
            return loi_resp(loi_chua_co_rust());
        }
    }

    loi_resp(loi_khong_tim_thay(format!(
        "Module «{id}» không hỗ trợ trạng thái JWT."
    )))
}

// ──────────────────────── 20. POST /api/modules/{id}/thu-chat ────────────────────────

struct KhoaThuChatGuard {
    modules: Arc<TrangThaiModule>,
    id: String,
}

impl Drop for KhoaThuChatGuard {
    fn drop(&mut self) {
        let mut map = self
            .modules
            .thu_chat
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if let Some(st) = map.get_mut(&self.id) {
            st.dang_chay = false;
        }
    }
}

fn phan_loai_loi_thu_chat(ma: Option<u16>) -> (&'static str, String) {
    match ma {
        Some(401_u16) => ("token_bi_tu_choi", "Token bị từ chối (401)".to_string()),
        Some(403_u16) => ("bi_chan_chong_bot", "Bị chặn chống bot (403)".to_string()),
        Some(404_u16) => ("khong_tim_thay", "Không tìm thấy (404)".to_string()),
        Some(429_u16) => ("het_han_muc", "Hết hạn mức (429)".to_string()),
        Some(m @ 500_u16..=599_u16) => ("dich_vu_loi", format!("Dịch vụ lỗi ({m})")),
        Some(m @ 400_u16..=499_u16) => ("loi_yeu_cau", format!("Yêu cầu không hợp lệ ({m})")),
        _ => ("loi_khac", "Lỗi không xác định".to_string()),
    }
}

fn lam_sach_tra_loi_chat(s: &str, nhay_cam: &[String]) -> String {
    let refs: Vec<&str> = nhay_cam.iter().map(String::as_str).collect();
    let da_che = che_khoa(s, &refs);
    let sach: String = da_che
        .trim()
        .chars()
        .filter(|c| !c.is_control() || matches!(c, '\n' | '\t'))
        .collect();
    sach.split_whitespace()
        .collect::<Vec<&str>>()
        .join(" ")
        .chars()
        .take(THU_CHAT_TRA_LOI_TOI_DA)
        .collect()
}

fn trich_tra_loi_ngan(noi_dung: &[u8], nhay_cam: &[String]) -> Option<String> {
    let j: Value = serde_json::from_slice(noi_dung).ok()?;
    let nd = j
        .get("choices")
        .and_then(Value::as_array)
        .and_then(|a| a.first())
        .and_then(|c| c.get("message"))
        .and_then(|m| m.get("content"))
        .and_then(Value::as_str)?;
    let sach = lam_sach_tra_loi_chat(nd, nhay_cam);
    if sach.is_empty() { None } else { Some(sach) }
}

fn chiem_cho_thu_chat(
    modules: &Arc<TrangThaiModule>,
    id: &str,
    gian_cach_giay: f64,
) -> Result<KhoaThuChatGuard, LoiApi> {
    let mut map = modules.thu_chat.lock().unwrap_or_else(|e| e.into_inner());
    let st = map
        .entry(id.to_string())
        .or_insert(crate::kho_module::TrangThaiThuChat {
            dang_chay: false,
            lan_cuoi: None,
        });
    if st.dang_chay {
        return Err(LoiApi::new(
            429_u16,
            "Đang có một lượt thử chat cho module này — chờ xong rồi thử lại.",
            Some("rate_limit_error"),
            Some("thu_chat_dang_chay"),
        ));
    }
    if let Some(lan_cuoi) = st.lan_cuoi {
        let da_qua = lan_cuoi.elapsed().as_secs_f64();
        if da_qua < gian_cach_giay {
            let con_lai = (gian_cach_giay - da_qua).ceil().max(1.0);
            return Err(LoiApi::new(
                429_u16,
                format!("Đang thử dồn — thử lại sau {con_lai:.0} giây."),
                Some("rate_limit_error"),
                Some("thu_chat_qua_nhanh"),
            ));
        }
    }
    st.dang_chay = true;
    st.lan_cuoi = Some(Instant::now());
    Ok(KhoaThuChatGuard {
        modules: Arc::clone(modules),
        id: id.to_string(),
    })
}

async fn api_thu_chat(
    State(state): State<AppState>,
    AxumPath(id): AxumPath<String>,
    req: Request,
) -> Response {
    if let Err(e) = can_quan_tri(&state, &req) {
        return loi_resp(e);
    }
    if let Err(e) = kiem_phuong_thuc(req.method(), &format!("/api/modules/{id}/thu-chat"), "POST") {
        return loi_resp(e);
    }
    if let Err(e) = kiem_id_route(&id) {
        return loi_resp(e);
    }

    let than_qt = match doc_than_object(&state, req, true).await {
        Ok(t) => t,
        Err(e) => return loi_resp(e),
    };
    let model_goi = than_qt
        .get("model")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);

    let ncc_opt = state.nha_cung_cap.tim(&id);
    let tx_opt = if ncc_opt.is_none() {
        match tim_ban_ghi_tu_xa(&state.cau_hinh.data_dir, &id) {
            Ok(opt) => opt,
            Err(e) => {
                return loi_resp(LoiApi::new(
                    500_u16,
                    format!("Không đọc được tu_xa.json: {e}"),
                    Some("server_error"),
                    Some("store_unreadable"),
                ));
            }
        }
    } else {
        None
    };

    if ncc_opt.is_none() && tx_opt.is_none() {
        let (catalog, _loi) = kho_module::quet_catalog(&state.cau_hinh);
        if catalog.contains_key(&id) {
            return loi_resp(loi_chua_co_rust());
        }
        return loi_resp(loi_khong_tim_thay(format!("Không có module «{id}».")));
    }

    let tien_to = if let Some(ref ncc) = ncc_opt {
        ncc.tien_to().to_string()
    } else if let Some(ref tx) = tx_opt {
        tx.get("tien_to")
            .and_then(Value::as_str)
            .unwrap_or(&id)
            .to_string()
    } else {
        id.clone()
    };

    if let Some(ref m_goi) = model_goi {
        let Some((tt, _)) = m_goi.split_once('/') else {
            return loi_resp(loi_bad_request(
                format!("Model «{m_goi}» không thuộc module «{id}»."),
                "model_khong_thuoc_module",
            ));
        };
        if tt != tien_to {
            return loi_resp(loi_bad_request(
                format!("Model «{m_goi}» không thuộc module «{id}»."),
                "model_khong_thuoc_module",
            ));
        }
    }

    if let Some(ref tx) = tx_opt
        && !tx.get("bat").and_then(Value::as_bool).unwrap_or(true)
    {
        return loi_resp(LoiApi::new(
            503_u16,
            "Module đang tắt.",
            Some("server_error"),
            Some("module_disabled"),
        ));
    }

    let _guard = match chiem_cho_thu_chat(
        &state.modules,
        &id,
        state.cau_hinh.thu_chat_gian_cach_giay,
    ) {
        Ok(g) => g,
        Err(e) => return loi_resp(e),
    };

    let timeout_dur = Duration::from_secs(THU_CHAT_TIMEOUT_GIAY);
    let bat_dau = Instant::now();

    fn tra_loi_thu_chat(raw: &[u8], trich: impl FnOnce(&[u8]) -> Value) -> Value {
        let Ok(goc) = serde_json::from_slice::<Value>(raw) else {
            return Value::Null;
        };
        if goc.get("error").is_some_and(|e| !e.is_null()) {
            return Value::Null;
        }
        let chuan = chuan_hoa_chat_thuong(raw);
        let tra_loi = trich(&chuan);
        if tra_loi.as_str().is_some_and(|s| !s.trim().is_empty()) {
            tra_loi
        } else {
            Value::Null
        }
    }

    if let Some(ncc) = ncc_opt {
        let model_chon = if let Some(m) = model_goi {
            m
        } else {
            let ds = ncc.danh_sach_models();
            let first = ds
                .iter()
                .find(|m| m.kha_nang.iter().any(|k| k == "chat"))
                .or_else(|| ds.first());
            let Some(m) = first else {
                return loi_resp(LoiApi::new(
                    502_u16,
                    format!("Module «{id}» không có model nào khả dụng."),
                    Some("api_error"),
                    Some("khong_co_model"),
                ));
            };
            if m.id.starts_with(&format!("{tien_to}/")) {
                m.id.clone()
            } else {
                format!("{tien_to}/{}", m.id)
            }
        };
        let than_chat = json!({
            "model": model_chon,
            "messages": [{ "role": "user", "content": THU_CHAT_PROMPT }],
            "max_tokens": 16_u64,
            "stream": false,
        });
        let ket_qua = tokio::time::timeout(timeout_dur, ncc.chat(&than_chat, false)).await;
        let do_tre_ms = bat_dau.elapsed().as_millis() as u64;
        let lan_thu = format_iso_utc(unix_now_secs());
        return match ket_qua {
            Err(_) => json_ok(json!({
                "ok": false,
                "model": model_chon,
                "do_tre_ms": do_tre_ms,
                "tra_loi_ngan": Value::Null,
                "ma_loi": "het_gio",
                "thong_diep_ngan": "Hết thời gian chờ",
                "lan_thu": lan_thu,
            })),
            Ok(Ok(crate::nha_cung_cap::PhanHoiChat::Json(raw))) => {
                let tra_loi = tra_loi_thu_chat(&raw, |chuan| json!(trich_tra_loi_ngan(chuan, &[])));
                let co_loi = tra_loi.is_null();
                json_ok(json!({
                    "ok": !co_loi,
                    "model": model_chon,
                    "do_tre_ms": do_tre_ms,
                    "tra_loi_ngan": tra_loi,
                    "ma_loi": if co_loi { json!("dich_vu_loi") } else { Value::Null },
                    "thong_diep_ngan": if co_loi { json!("Nhà cung cấp báo lỗi") } else { Value::Null },
                    "lan_thu": lan_thu,
                }))
            }
            Ok(Ok(crate::nha_cung_cap::PhanHoiChat::Sse(_))) => json_ok(json!({
                "ok": false,
                "model": model_chon,
                "do_tre_ms": do_tre_ms,
                "tra_loi_ngan": Value::Null,
                "ma_loi": "dich_vu_loi",
                "thong_diep_ngan": "Nhà cung cấp báo lỗi",
                "lan_thu": lan_thu,
            })),
            Ok(Err(e)) => {
                let (ma_loi, thong_diep_ngan) = phan_loai_loi_thu_chat(Some(e.ma));
                json_ok(json!({
                    "ok": false,
                    "model": model_chon,
                    "do_tre_ms": do_tre_ms,
                    "tra_loi_ngan": Value::Null,
                    "ma_loi": ma_loi,
                    "thong_diep_ngan": thong_diep_ngan,
                    "lan_thu": lan_thu,
                }))
            }
        };
    }

    // Nhánh module từ xa
    let tx = tx_opt.unwrap_or_default();
    let base_url = tx.get("base_url").and_then(Value::as_str).unwrap_or("");
    let bm: BiMatTuXa = kho::doc_bi_mat_tu_xa(&state.cau_hinh, &id, state.bo_giai_ma.as_ref())
        .unwrap_or_default();

    let model_chon = if let Some(m) = model_goi {
        m
    } else {
        let probe = goi_probe_models(
            base_url,
            bm.api_key.as_deref(),
            &bm.header_them,
            state.cau_hinh.cho_phep_loopback,
            Duration::from_secs(5_u64),
        )
        .await;
        match probe {
            Ok(kq) if kq.ok && !kq.models.is_empty() => format!("{tien_to}/{}", kq.models[0].0),
            Ok(kq) if kq.ok => {
                return loi_resp(LoiApi::new(
                    502_u16,
                    format!("Module «{id}» không có model nào khả dụng."),
                    Some("api_error"),
                    Some("khong_co_model"),
                ));
            }
            Ok(kq) => {
                return loi_resp(LoiApi::new(
                    502_u16,
                    format!("Không đọc được danh sách model: {}", kq.loi.unwrap_or_else(|| "lỗi thượng nguồn".to_string())),
                    Some("api_error"),
                    Some("upstream_error"),
                ));
            }
            Err(e) if e == LOI_BASE_URL_QUERY_FRAGMENT => {
                return loi_resp(loi_bad_request(e, "invalid_request"));
            }
            Err(e) => {
                return loi_resp(LoiApi::new(
                    502_u16,
                    format!("Không kết nối được tới module: {e}"),
                    Some("api_error"),
                    Some("upstream_unreachable"),
                ));
            }
        }
    };

    // Bóc đúng một lớp định tuyến, kể cả khi ID gốc bắt đầu bằng cùng tiền tố.
    let model_gui = model_chon
        .strip_prefix(&format!("{tien_to}/"))
        .unwrap_or(&model_chon);

    let (parsed_url, host, port, ip) =
        match kiem_va_phan_giai_base_url(base_url, state.cau_hinh.cho_phep_loopback).await {
            Ok(kq) => kq,
            Err(msg) if msg == LOI_BASE_URL_QUERY_FRAGMENT => {
                return loi_resp(loi_bad_request(msg, "invalid_request"));
            }
            Err(_) => {
                let do_tre_ms = bat_dau.elapsed().as_millis() as u64;
                return json_ok(json!({
                    "ok": false,
                    "model": model_chon,
                    "do_tre_ms": do_tre_ms,
                    "tra_loi_ngan": Value::Null,
                    "ma_loi": "loi_ket_noi",
                    "thong_diep_ngan": "Lỗi kết nối",
                    "lan_thu": format_iso_utc(unix_now_secs()),
                }));
            }
        };
    let client = match tao_client_ghim_ip(&host, port, ip, timeout_dur, Duration::from_secs(5_u64)) {
        Ok(c) => c,
        Err(_) => {
            let do_tre_ms = bat_dau.elapsed().as_millis() as u64;
            return json_ok(json!({
                "ok": false,
                "model": model_chon,
                "do_tre_ms": do_tre_ms,
                "tra_loi_ngan": Value::Null,
                "ma_loi": "loi_ket_noi",
                "thong_diep_ngan": "Lỗi kết nối",
                "lan_thu": format_iso_utc(unix_now_secs()),
            }));
        }
    };

    let target = format!(
        "{}/chat/completions",
        parsed_url.as_str().trim_end_matches('/')
    );
    let body_gui = json!({
        "model": model_gui,
        "messages": [{ "role": "user", "content": THU_CHAT_PROMPT }],
        "max_tokens": 16_u64,
        "stream": false,
    });
    let (rb, nhay_cam) =
        gan_header_tu_xa(client.post(&target).json(&body_gui), bm.api_key.as_deref(), &bm.header_them);

    let ket_qua = tokio::time::timeout(timeout_dur, rb.send()).await;
    let do_tre_ms = bat_dau.elapsed().as_millis() as u64;
    let lan_thu = format_iso_utc(unix_now_secs());

    match ket_qua {
        Err(_) => json_ok(json!({
            "ok": false,
            "model": model_chon,
            "do_tre_ms": do_tre_ms,
            "tra_loi_ngan": Value::Null,
            "ma_loi": "het_gio",
            "thong_diep_ngan": "Hết thời gian chờ",
            "lan_thu": lan_thu,
        })),
        Ok(Err(e)) => {
            let (ma_loi, thong_diep_ngan) = if e.is_timeout() {
                ("het_gio", "Hết thời gian chờ")
            } else {
                ("loi_ket_noi", "Lỗi kết nối")
            };
            json_ok(json!({
                "ok": false,
                "model": model_chon,
                "do_tre_ms": do_tre_ms,
                "tra_loi_ngan": Value::Null,
                "ma_loi": ma_loi,
                "thong_diep_ngan": thong_diep_ngan,
                "lan_thu": lan_thu,
            }))
        }
        Ok(Ok(resp)) => {
            let status = resp.status().as_u16();
            if status == 200_u16 {
                let raw = match doc_body_co_tran(resp, state.cau_hinh.phan_hoi_toi_da_bytes()).await
                {
                    Ok(b) => b,
                    Err(e) => {
                        let (ma_loi, thong_diep_ngan) = if e.contains("hết thời gian") {
                            ("het_gio", "Hết thời gian chờ")
                        } else if e.contains("vượt trần") {
                            ("phan_hoi_qua_lon", "Phản hồi quá lớn")
                        } else {
                            ("loi_ket_noi", "Lỗi đọc phản hồi")
                        };
                        return json_ok(json!({
                            "ok": false,
                            "model": model_chon,
                            "do_tre_ms": do_tre_ms,
                            "tra_loi_ngan": Value::Null,
                            "ma_loi": ma_loi,
                            "thong_diep_ngan": lam_sach_tra_loi_chat(thong_diep_ngan, &nhay_cam),
                            "lan_thu": lan_thu,
                        }));
                    }
                };
                let tra_loi = tra_loi_thu_chat(&raw, |chuan| {
                    json!(trich_tra_loi_ngan(chuan, &nhay_cam))
                });
                let co_loi = tra_loi.is_null();
                json_ok(json!({
                    "ok": !co_loi,
                    "model": model_chon,
                    "do_tre_ms": do_tre_ms,
                    "tra_loi_ngan": tra_loi,
                    "ma_loi": if co_loi { json!("dich_vu_loi") } else { Value::Null },
                    "thong_diep_ngan": if co_loi { json!("Nhà cung cấp báo lỗi") } else { Value::Null },
                    "lan_thu": lan_thu,
                }))
            } else {
                let (ma_loi, thong_diep_ngan) = phan_loai_loi_thu_chat(Some(status));
                json_ok(json!({
                    "ok": false,
                    "model": model_chon,
                    "do_tre_ms": do_tre_ms,
                    "tra_loi_ngan": Value::Null,
                    "ma_loi": ma_loi,
                    "thong_diep_ngan": thong_diep_ngan,
                    "lan_thu": lan_thu,
                }))
            }
        }
    }
}

// ──────────────────────── 21. GET /api/modules/{id}/cau-hinh ────────────────────────

async fn api_cau_hinh(
    State(state): State<AppState>,
    AxumPath(id): AxumPath<String>,
    req: Request,
) -> Response {
    if let Err(e) = can_quan_tri(&state, &req) {
        return loi_resp(e);
    }
    if let Err(e) = kiem_phuong_thuc(req.method(), &format!("/api/modules/{id}/cau-hinh"), "GET") {
        return loi_resp(e);
    }
    if let Err(e) = kiem_id_route(&id) {
        return loi_resp(e);
    }

    let (catalog, _loi) = kho_module::quet_catalog(&state.cau_hinh);
    let gia_tri = kho::doc_cau_hinh_cong_khai_module(&state.cau_hinh.data_dir, &id)
        .unwrap_or_else(|| json!({}));

    if let Some(muc) = catalog.get(&id) {
        let mut snap = kho::nap_snapshot_va_model(&state.cau_hinh.data_dir);
        state.nha_cung_cap.gop_vao_snapshot(&mut snap);
        let da_cau_hinh = da_ket_noi(&state, &snap, &id);
        return json_ok(json!({
            "id": id,
            "ten": muc.manifest.get("ten").cloned().unwrap_or_else(|| json!(id)),
            "truong_cau_hinh": muc.manifest.get("truong_cau_hinh").cloned().unwrap_or_else(|| json!([])),
            "gia_tri": gia_tri,
            "da_cau_hinh": da_cau_hinh,
        }));
    }

    if let Some(ncc) = state.nha_cung_cap.tim(&id) {
        return json_ok(json!({
            "id": id,
            "ten": ncc.ten(),
            "truong_cau_hinh": [],
            "gia_tri": gia_tri,
            "da_cau_hinh": true,
        }));
    }

    loi_resp(loi_khong_tim_thay(format!("Không có module «{id}».")))
}

// ──────────────────────── 22. GET/PUT /api/modules/{id}/model ────────────────────────

fn nhom_cua_model(item: &Value) -> String {
    if let Some(nhom) = item
        .get("nhom")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        return nhom.to_string();
    }
    if let Some(kn) = item
        .get("kha_nang")
        .and_then(Value::as_array)
        .and_then(|a| a.first())
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        return kn.to_string();
    }
    "chat".to_string()
}

fn loi_kho_model_bo_sung(e: String) -> LoiApi {
    LoiApi::new(
        500_u16,
        format!("Không đọc được model bổ sung: {e}"),
        Some("server_error"),
        Some("store_unreadable"),
    )
}

fn them_model_bo_sung_vao_raw(bo_sung: &[Value], tien_to: &str, raw: &mut Vec<Value>) {
    let mut da_co: BTreeSet<String> = raw
        .iter()
        .filter_map(|v| v.get("id").and_then(Value::as_str).map(str::to_string))
        .collect();
    for muc in bo_sung {
        let Some(mid_raw) = muc.get("id").and_then(Value::as_str).map(str::trim) else {
            continue;
        };
        if mid_raw.is_empty() {
            continue;
        }
        let full_id = if mid_raw.starts_with(&format!("{tien_to}/")) {
            mid_raw.to_string()
        } else {
            format!("{tien_to}/{mid_raw}")
        };
        if da_co.insert(full_id.clone()) {
            let mut obj = Map::new();
            obj.insert("id".to_string(), Value::String(full_id));
            if let Some(nhan) = muc.get("nhan").and_then(Value::as_str) {
                obj.insert("nhan".to_string(), Value::String(nhan.to_string()));
            }
            raw.push(Value::Object(obj));
        }
    }
}

async fn lay_raw_models_module(state: &AppState, id: &str) -> Result<Vec<Value>, LoiApi> {
    let bo_sung = kho_module::doc_model_bo_sung(&state.cau_hinh.data_dir, id)
        .map_err(loi_kho_model_bo_sung)?;
    let them_model_bo_sung_vao_raw = |_: &Path, _: &str, tien_to: &str, raw: &mut Vec<Value>| {
        them_model_bo_sung_vao_raw(&bo_sung, tien_to, raw);
    };
    if let Some(ncc) = state.nha_cung_cap.tim(id) {
        let tien_to = ncc.tien_to();
        let mut raw: Vec<Value> = ncc
            .danh_sach_models()
            .into_iter()
            .map(|m| {
                let full_id = if m.id.starts_with(&format!("{tien_to}/")) {
                    m.id
                } else {
                    format!("{tien_to}/{}", m.id)
                };
                json!({
                    "id": full_id,
                    "nhan": m.nhan,
                    "kha_nang": m.kha_nang,
                })
            })
            .collect();
        them_model_bo_sung_vao_raw(&state.cau_hinh.data_dir, id, tien_to, &mut raw);
        return Ok(raw);
    }

    let tx_opt = tim_ban_ghi_tu_xa(&state.cau_hinh.data_dir, id).map_err(|e| {
        LoiApi::new(
            500_u16,
            format!("Không đọc được tu_xa.json: {e}"),
            Some("server_error"),
            Some("store_unreadable"),
        )
    })?;
    if let Some(ban_ghi) = tx_opt {
        let tien_to = ban_ghi
            .get("tien_to")
            .and_then(Value::as_str)
            .unwrap_or(id);
        let base_url = ban_ghi
            .get("base_url")
            .and_then(Value::as_str)
            .unwrap_or("");
        let bm = kho::doc_bi_mat_tu_xa(&state.cau_hinh, id, state.bo_giai_ma.as_ref())
            .unwrap_or_default();
        let probe = goi_probe_models(
            base_url,
            bm.api_key.as_deref(),
            &bm.header_them,
            state.cau_hinh.cho_phep_loopback,
            Duration::from_secs(5_u64),
        )
        .await
        .map_err(|e| {
            LoiApi::new(
                502_u16,
                format!("Không đọc được danh sách model từ module: {e}"),
                Some("api_error"),
                Some("upstream_error"),
            )
        })?;
        if !probe.ok {
            return Err(LoiApi::new(
                502_u16,
                format!(
                    "Không đọc được danh sách model từ module: {}",
                    probe.loi.unwrap_or_else(|| "lỗi thượng nguồn".to_string())
                ),
                Some("api_error"),
                Some("upstream_error"),
            ));
        }
        let mut raw: Vec<Value> = probe
            .models
            .into_iter()
            .map(|(mid, nhan)| {
                // Luôn thêm đúng một lớp tiền tố định tuyến vào ID gốc của nhà cung cấp.
                let full_id = format!("{tien_to}/{mid}");
                let mut obj = Map::new();
                obj.insert("id".to_string(), Value::String(full_id));
                if mid.starts_with(&format!("{tien_to}/")) {
                    obj.insert("id_cu".to_string(), Value::String(mid));
                }
                if let Some(n) = nhan {
                    obj.insert("nhan".to_string(), Value::String(n));
                }
                Value::Object(obj)
            })
            .collect();
        them_model_bo_sung_vao_raw(&state.cau_hinh.data_dir, id, tien_to, &mut raw);
        return Ok(raw);
    }

    let (catalog, _loi) = kho_module::quet_catalog(&state.cau_hinh);
    if let Some(muc) = catalog.get(id) {
        let tien_to = muc
            .manifest
            .get("tien_to")
            .and_then(Value::as_str)
            .unwrap_or(id);
        let so_data = kho_module::doc_model_so_json(&state.cau_hinh.data_dir);
        let mut raw = Vec::new();
        if let Some(mod_map) = so_data
            .get("modules")
            .and_then(|v| v.get(id))
            .and_then(Value::as_object)
        {
            for (mid, info) in mod_map {
                let con = info.get("con").and_then(Value::as_bool).unwrap_or(true);
                if !con {
                    continue;
                }
                let full_id = if mid.starts_with(&format!("{tien_to}/")) {
                    mid.clone()
                } else {
                    format!("{tien_to}/{mid}")
                };
                let mut obj = Map::new();
                obj.insert("id".to_string(), Value::String(full_id));
                if let Some(nhan) = info.get("nhan").and_then(Value::as_str) {
                    obj.insert("nhan".to_string(), Value::String(nhan.to_string()));
                }
                raw.push(Value::Object(obj));
            }
        }
        them_model_bo_sung_vao_raw(&state.cau_hinh.data_dir, id, tien_to, &mut raw);
        if !raw.is_empty() {
            return Ok(raw);
        }
        if kho::co_cau_hinh_module(&state.cau_hinh.data_dir, id) {
            return Err(loi_chua_co_rust());
        }
        return Err(LoiApi::new(
            404_u16,
            format!("Module «{id}» chưa liên kết."),
            Some("not_found_error"),
            Some("module_not_configured"),
        ));
    }

    Err(loi_khong_tim_thay(format!("Không có module «{id}».")))
}

fn bang_doi_id_model(raw: &[Value]) -> BTreeMap<&str, &str> {
    // ID hiện hành luôn thắng ID cũ trùng tên.
    let hien_co: BTreeSet<&str> = raw.iter().filter_map(|m| m["id"].as_str()).collect();
    raw.iter()
        .filter_map(|m| {
            let cu = m.get("id_cu")?.as_str()?;
            if hien_co.contains(cu) {
                return None;
            }
            Some((cu, m["id"].as_str()?))
        })
        .collect()
}

#[derive(Default)]
struct CaiDatModel {
    tat: BTreeSet<String>,
    mac_dinh: BTreeMap<String, String>,
    muc: BTreeMap<String, String>,
    kho_cu: bool,
    tat_cho: BTreeSet<String>,
    mac_dinh_cho: BTreeMap<String, String>,
}

fn doc_cai_dat_model(data_dir: &Path, id: &str, raw: &[Value]) -> Result<CaiDatModel, String> {
    let root = kho_module::doc_model_json(data_dir)?;
    let mut ra = CaiDatModel::default();
    let Some(obj) = root.get(id).and_then(Value::as_object) else {
        return Ok(ra);
    };
    // Chỉ đổi bí danh của kho chưa đóng dấu; ID chưa rõ giữ nguyên.
    ra.kho_cu = !obj.contains_key("phien_ban_id");
    let doi_id = if ra.kho_cu {
        bang_doi_id_model(raw)
    } else {
        BTreeMap::new()
    };
    let phan_giai = |mid: &str| doi_id.get(mid).copied().unwrap_or(mid).to_string();
    let ds = obj.get("tat").and_then(Value::as_array).into_iter().flatten();
    for mid in ds.filter_map(Value::as_str) {
        ra.tat.insert(phan_giai(mid));
    }
    for (nhom, v) in obj.get("mac_dinh").and_then(Value::as_object).into_iter().flatten() {
        if let Some(mid) = v.as_str() {
            ra.mac_dinh.insert(nhom.clone(), phan_giai(mid));
        }
    }
    for (goc, v) in obj.get("muc").and_then(Value::as_object).into_iter().flatten() {
        if let Some(muc) = v.as_str() {
            ra.muc.insert(goc.clone(), muc.to_string());
        }
    }
    Ok(ra)
}

fn tom_tat_model(
    raw_models: &[Value],
    tat: &BTreeSet<String>,
    mac_dinh: &BTreeMap<String, String>,
) -> Value {
    tom_tat_model_muc(raw_models, tat, mac_dinh, &BTreeMap::new())
}

fn tom_tat_model_muc(
    raw_models: &[Value],
    tat: &BTreeSet<String>,
    mac_dinh: &BTreeMap<String, String>,
    muc_da_luu: &BTreeMap<String, String>,
) -> Value {
    let mut models = Vec::new();
    let mut tat_ra = Vec::new();
    let mut dang_bat = 0_u64;
    // Tắt cả mã gốc thì mọi mức của nhóm đều tắt ở các trường cũ, và
    // `tat` phải hiện mã gốc ấy thay vì báo mọi mức vẫn bật.
    let ds_so_dau: Vec<kho::MucModelSo> = raw_models
        .iter()
        .filter_map(|item| {
            Some(kho::MucModelSo {
                id: item.get("id")?.as_str()?.to_string(),
                nhan: item.get("nhan").and_then(Value::as_str).map(str::to_string),
                kha_nang: item.get("kha_nang").and_then(Value::as_array).map(|a| {
                    a.iter().filter_map(|v| v.as_str().map(str::to_string)).collect()
                }),
                con: true,
            })
        })
        .collect();
    let mut goc_tat_ra: BTreeSet<String> = BTreeSet::new();

    for item in raw_models {
        let Some(mid) = item.get("id").and_then(Value::as_str).filter(|s| !s.is_empty()) else {
            continue;
        };
        let nhom = nhom_cua_model(item);
        let tien_to = mid.split('/').next().unwrap_or("");
        let goc_tat = kho::nhom_muc(&ds_so_dau, &format!("{tien_to}/"), mid).and_then(|(goc, _)| {
            let goc_day = if goc.starts_with(&format!("{tien_to}/")) {
                goc.to_string()
            } else {
                format!("{tien_to}/{goc}")
            };
            tat.contains(&goc_day).then_some(goc_day)
        });
        let bat = !tat.contains(mid) && goc_tat.is_none();
        if bat {
            dang_bat += 1_u64;
        } else if let Some(goc_day) = goc_tat {
            goc_tat_ra.insert(goc_day);
        } else {
            tat_ra.push(Value::String(mid.to_string()));
        }
        let la_md = bat && mac_dinh.get(&nhom).map(String::as_str) == Some(mid);
        let mut muc = Map::new();
        muc.insert("id".to_string(), json!(mid));
        muc.insert("nhom".to_string(), json!(nhom));
        muc.insert("bat".to_string(), Value::Bool(bat));
        muc.insert("mac_dinh".to_string(), Value::Bool(la_md));
        if let Some(kn) = item.get("kha_nang") {
            muc.insert("kha_nang".to_string(), kn.clone());
        }
        models.push(Value::Object(muc));
    }

    tat_ra.extend(goc_tat_ra.into_iter().map(Value::String));

    let mut md_ra = Map::new();
    for (nh, mid) in mac_dinh {
        let hop_le = models.iter().any(|x| {
            x.get("id").and_then(Value::as_str) == Some(mid.as_str())
                && x.get("bat").and_then(Value::as_bool).unwrap_or(false)
        }) || raw_models.iter().any(|item| {
            let Some(mid_day) = item.get("id").and_then(Value::as_str) else {
                return false;
            };
            let tien_to = mid_day.split('/').next().unwrap_or("");
            kho::nhom_muc(
                &raw_models
                    .iter()
                    .filter_map(|x| {
                        Some(kho::MucModelSo {
                            id: x.get("id")?.as_str()?.to_string(),
                            nhan: x.get("nhan").and_then(Value::as_str).map(str::to_string),
                            kha_nang: x.get("kha_nang").and_then(Value::as_array).map(|a| {
                                a.iter().filter_map(|v| v.as_str().map(str::to_string)).collect()
                            }),
                            con: true,
                        })
                    })
                    .collect::<Vec<_>>(),
                // `nhom_muc` cắt tiền tố khỏi mã đầy đủ: phải kèm dấu gạch,
                // truyền «thu» thì «thu/m-low» còn «/m-low» và không nhận nhóm.
                &format!("{tien_to}/"),
                mid_day,
            )
            .is_some_and(|(goc, _)| {
                let goc_day = if goc.starts_with(&format!("{tien_to}/")) {
                    goc.to_string()
                } else {
                    format!("{tien_to}/{goc}")
                };
                goc_day == *mid && !tat.contains(mid)
            })
        });
        if hop_le {
            md_ra.insert(nh.clone(), Value::String(mid.clone()));
        }
    }

    let ds_so: Vec<kho::MucModelSo> = raw_models
        .iter()
        .filter_map(|item| {
            Some(kho::MucModelSo {
                id: item.get("id")?.as_str()?.to_string(),
                nhan: item.get("nhan").and_then(Value::as_str).map(str::to_string),
                kha_nang: item.get("kha_nang").and_then(Value::as_array).map(|a| {
                    a.iter().filter_map(|v| v.as_str().map(str::to_string)).collect()
                }),
                con: true,
            })
        })
        .collect();
    let cai = kho::CaiDatModelModule {
        tat: tat.iter().cloned().collect(),
        mac_dinh: mac_dinh.clone(),
        muc: muc_da_luu.clone(),
    };
    let mut gom = Vec::new();
    let mut da_gom: BTreeSet<String> = BTreeSet::new();
    for item in raw_models {
        let Some(mid) = item.get("id").and_then(Value::as_str).filter(|s| !s.is_empty()) else {
            continue;
        };
        let tien_to = mid.split('/').next().unwrap_or("");
        let nhom = nhom_cua_model(item);
        // Tiền tố kèm dấu gạch như trên: không có nó `gom` tách mỗi mức
        // thành một mục riêng thay vì một mục cho mã gốc.
        if let Some((goc, cac_muc)) = kho::nhom_muc(&ds_so, &format!("{tien_to}/"), mid) {
            let goc_day = if goc.starts_with(&format!("{tien_to}/")) {
                goc.to_string()
            } else {
                format!("{tien_to}/{goc}")
            };
            if !da_gom.insert(goc_day.clone()) {
                continue;
            }
            let chon = kho::muc_dang_chon(&ds_so, tien_to, &goc_day, Some(&cai));
            let tat_het = cac_muc
                .iter()
                .all(|m| tat.contains(&format!("{goc_day}-{m}")));
            let bat = !tat.contains(&goc_day) && !tat_het;
            let la_md = bat
                && mac_dinh.values().any(|v| {
                    v == &goc_day || cac_muc.iter().any(|m| v == &format!("{goc_day}-{m}"))
                });
            let mut cac_muc_ra: Vec<&str> = cac_muc.clone();
            cac_muc_ra.reverse();
            gom.push(json!({
                "id": goc_day,
                "nhan": chon
                    .and_then(|(muc, day)| day.nhan.as_deref().map(|n| kho::bo_nhan_muc(n, muc)))
                    .unwrap_or_else(|| goc_day.clone()),
                "cac_muc": cac_muc_ra,
                "muc": chon.map(|(muc, _)| muc),
                "bat": bat,
                "kha_nang": chon
                    .and_then(|(_, day)| day.kha_nang.clone())
                    .unwrap_or_default(),
                "nhom": nhom,
                "mac_dinh": la_md,
            }));
        } else {
            let bat = !tat.contains(mid);
            gom.push(json!({
                "id": mid,
                "nhan": item.get("nhan").and_then(Value::as_str).unwrap_or(mid),
                "cac_muc": [],
                "muc": Value::Null,
                "bat": bat,
                "kha_nang": item.get("kha_nang").cloned().unwrap_or_else(|| json!([])),
                "nhom": nhom,
                "mac_dinh": bat && mac_dinh.get(&nhom).map(String::as_str) == Some(mid),
            }));
        }
    }

    json!({
        "models": models,
        "gom": gom,
        "tat": tat_ra,
        "mac_dinh": Value::Object(md_ra),
        "tong_so": models.len(),
        "dang_bat": dang_bat,
    })
}

async fn api_model(
    State(state): State<AppState>,
    AxumPath(id): AxumPath<String>,
    req: Request,
) -> Response {
    if let Err(e) = can_quan_tri(&state, &req) {
        return loi_resp(e);
    }
    if let Err(e) = kiem_phuong_thuc(req.method(), &format!("/api/modules/{id}/model"), "GET, PUT") {
        return loi_resp(e);
    }
    if let Err(e) = kiem_id_route(&id) {
        return loi_resp(e);
    }

    if *req.method() == Method::GET {
        let raw = match lay_raw_models_module(&state, &id).await {
            Ok(r) => r,
            Err(e) => return loi_resp(e),
        };
        let cai = match doc_cai_dat_model(&state.cau_hinh.data_dir, &id, &raw) {
            Ok(v) => v,
            Err(e) => {
                return loi_resp(LoiApi::new(
                    500_u16,
                    format!("Không đọc được cài đặt model: {e}"),
                    Some("server_error"),
                    Some("store_unreadable"),
                ));
            }
        };
        let mut val = tom_tat_model_muc(&raw, &cai.tat, &cai.mac_dinh, &cai.muc);
        if let Some(obj) = val.as_object_mut() {
            obj.insert("id".to_string(), json!(id));
        }
        return json_ok(val);
    }

    // PUT
    let than = match doc_than_object(&state, req, false).await {
        Ok(t) => t,
        Err(e) => return loi_resp(e),
    };
    let mut tat_in = match than.get("tat") {
        None | Some(Value::Null) => None,
        Some(Value::Array(arr)) if arr.iter().all(Value::is_string) => Some(arr.clone()),
        Some(_) => {
            return loi_resp(loi_bad_request(
                "«tat» phải là danh sách id model.",
                "invalid_request",
            ));
        }
    };
    let mut mac_dinh_in = match than.get("mac_dinh") {
        None | Some(Value::Null) => None,
        Some(Value::Object(obj)) if obj.values().all(Value::is_string) => Some(obj.clone()),
        Some(_) => {
            return loi_resp(loi_bad_request(
                "«mac_dinh» phải là đối tượng {nhóm: id}.",
                "invalid_request",
            ));
        }
    };

    let muc_in = match than.get("muc") {
        None | Some(Value::Null) => None,
        Some(Value::Object(obj)) if obj.values().all(Value::is_string) => Some(obj.clone()),
        Some(_) => {
            return loi_resp(loi_bad_request(
                "«muc» phải là đối tượng {mã gốc: mức}.",
                "invalid_request",
            ));
        }
    };

    let raw = match lay_raw_models_module(&state, &id).await {
        Ok(r) => r,
        Err(e) => return loi_resp(e),
    };
    let ds_so: Vec<kho::MucModelSo> = raw
        .iter()
        .filter_map(|item| {
            Some(kho::MucModelSo {
                id: item.get("id")?.as_str()?.to_string(),
                nhan: item.get("nhan").and_then(Value::as_str).map(str::to_string),
                kha_nang: item.get("kha_nang").and_then(Value::as_array).map(|a| {
                    a.iter().filter_map(|v| v.as_str().map(str::to_string)).collect()
                }),
                con: true,
            })
        })
        .collect();
    let mut goc_muc: BTreeMap<String, Vec<&'static str>> = BTreeMap::new();
    for item in &raw {
        let Some(mid) = item.get("id").and_then(Value::as_str) else {
            continue;
        };
        let tien_to = mid.split('/').next().unwrap_or("");
        if let Some((goc, cac_muc)) = kho::nhom_muc(&ds_so, tien_to, mid) {
            let goc_day = if goc.starts_with(&format!("{tien_to}/")) {
                goc.to_string()
            } else {
                format!("{tien_to}/{goc}")
            };
            goc_muc.entry(goc_day).or_insert(cac_muc);
        }
    }
    if let Some(muc) = &muc_in {
        for (goc, muc_chon) in muc {
            let Some(cac_muc) = goc_muc.get(goc) else {
                return loi_resp(loi_bad_request(
                    format!("Không có nhóm mức «{goc}»."),
                    "invalid_request",
                ));
            };
            if !muc_chon.as_str().is_some_and(|m| cac_muc.contains(&m)) {
                return loi_resp(loi_bad_request(
                    format!("Model «{goc}» không có mức ấy."),
                    "invalid_request",
                ));
            }
        }
    }
    let mut hop_le: BTreeSet<String> = raw
        .iter()
        .filter_map(|item| item.get("id").and_then(Value::as_str).map(str::to_string))
        .collect();
    hop_le.extend(goc_muc.keys().cloned());
    let nhom_that: BTreeSet<String> = raw.iter().map(nhom_cua_model).collect();

    if let Some(ref md) = mac_dinh_in {
        let tran = nhom_that.len() + TRAN_THEM_MAC_DINH;
        if md.len() > tran {
            return loi_resp(loi_bad_request(
                format!("«mac_dinh» vượt trần số mục cho phép ({tran})."),
                "invalid_value",
            ));
        }
    }

    // Giữ khoá ghi từ lúc đọc cài đặt cũ tới lúc lưu, tránh hai PUT ghi đè nhau.
    let _khoa_ghi = state
        .modules
        .khoa_ghi
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let CaiDatModel { tat: tat_cu, mac_dinh: md_cu, muc: _muc_cu, kho_cu, tat_cho, mac_dinh_cho } =
        match doc_cai_dat_model(&state.cau_hinh.data_dir, &id, &raw) {
        Ok(v) => v,
        Err(e) => {
            return loi_resp(LoiApi::new(
                500_u16,
                format!("Không đọc được cài đặt model: {e}"),
                Some("server_error"),
                Some("store_unreadable"),
            ));
        }
    };

    // PUT rỗng không đóng dấu kho cũ khi còn ID chưa phân giải.
    if kho_cu
        && tat_in.is_none()
        && mac_dinh_in.is_none()
        && muc_in.is_none()
        && tat_cu.iter().chain(md_cu.values()).any(|mid| !hop_le.contains(mid))
    {
        let mut val = tom_tat_model_muc(&raw, &tat_cu, &md_cu, &_muc_cu);
        if let Some(obj) = val.as_object_mut() {
            obj.insert("id".to_string(), json!(id));
            obj.insert("ok".to_string(), Value::Bool(true));
            obj.insert("bo_qua".to_string(), json!([]));
        }
        return json_ok(val);
    }

    // Không đổi ID đã lưu của model tạm vắng thành bí danh.
    let doi_id = bang_doi_id_model(&raw);
    // Bí danh chỉ được đổi khi cài đặt cũ của cùng trường, và cùng nhóm nếu là mặc định, đã chứa ID mới.
    for (mid, nhom) in tat_in
        .iter_mut()
        .flatten()
        .map(|v| (v, None))
        .chain(mac_dinh_in.iter_mut().flat_map(|m| m.iter_mut()).map(|(n, v)| (v, Some(n.as_str()))))
    {
        if let Value::String(s) = mid {
            if hop_le.contains(s.as_str()) || !doi_id.contains_key(s.as_str()) {
                continue;
            }
            let moi = doi_id[s.as_str()];
            let va_cham = tat_cu.contains(s.as_str()) || md_cu.values().any(|v| v == s);
            let co_can_cu = match nhom {
                Some(n) => md_cu.get(n).is_some_and(|v| v == moi),
                None => tat_cu.contains(moi),
            };
            if !va_cham && co_can_cu {
                *s = moi.to_string();
            } else {
                return loi_resp(loi_bad_request(
                    "Không xác định được id model.",
                    "invalid_request",
                ));
            }
        }
    }
    let mut bo_qua = BTreeSet::new();

    // Kiểm xung đột tắt/mặc định TRƯỚC khi ghi `muc`: trả 400 mà mức đã
    // đổi trên đĩa là sai. Kiểm này khớp kiểm ở phần dựng `mac_dinh_moi`.
    if let Some(md) = &mac_dinh_in {
        for (nhom, mid_v) in md {
            let Some(mid) = mid_v.as_str() else {
                continue;
            };
            let dang_tat = match &tat_in {
                Some(arr) => arr.iter().any(|x| x.as_str() == Some(mid)),
                None => tat_cu.contains(mid),
            };
            if dang_tat && hop_le.contains(mid) {
                return loi_resp(loi_bad_request(
                    format!("Không thể đặt model đã tắt «{mid}» làm mặc định cho nhóm «{nhom}»."),
                    "invalid_request",
                ));
            }
        }
    }

    if let Some(muc) = &muc_in {
        let muc_moi: BTreeMap<String, String> = muc
            .iter()
            .filter_map(|(goc, v)| v.as_str().map(|m| (goc.clone(), m.to_string())))
            .collect();
        if let Err(e) = kho_module::ghi_muc_model(&state.cau_hinh.data_dir, &id, &muc_moi) {
            return loi_resp(LoiApi::new(
                500_u16,
                format!("Không ghi được mức model: {e}"),
                Some("server_error"),
                Some("store_unreadable"),
            ));
        }
    }

    let tat_moi: BTreeSet<String> = match tat_in {
        None => tat_cu.clone(),
        Some(arr) => {
            let mut set = BTreeSet::new();
            for x in arr {
                let Some(xs) = x.as_str() else {
                    continue;
                };
                if hop_le.contains(xs) {
                    set.insert(xs.to_string());
                } else {
                    bo_qua.insert(xs.to_string());
                }
            }
            set
        }
    };

    let co_mac_dinh_in = mac_dinh_in.is_some();
    let mut nhom_cua: BTreeMap<String, String> = raw
        .iter()
        .filter_map(|item| {
            item.get("id")
                .and_then(Value::as_str)
                .map(|mid| (mid.to_string(), nhom_cua_model(item)))
        })
        .collect();
    for goc in goc_muc.keys() {
        if let Some(nhom) = raw.iter().find_map(|item| {
            let mid = item.get("id").and_then(Value::as_str)?;
            mid.strip_prefix(goc)
                .and_then(|duoi| duoi.strip_prefix('-'))
                .filter(|muc| ["low", "medium", "high", "xhigh"].contains(muc))
                .map(|_| nhom_cua_model(item))
        }) {
            nhom_cua.insert(goc.clone(), nhom);
        }
    }
    let mut mac_dinh_moi = match mac_dinh_in {
        None => md_cu,
        Some(obj) => {
            let mut map = BTreeMap::new();
            for (nhom, mid_v) in obj {
                let Some(mid) = mid_v.as_str() else {
                    continue;
                };
                if !hop_le.contains(mid) {
                    bo_qua.insert(mid.to_string());
                } else if tat_moi.contains(mid) {
                    return loi_resp(loi_bad_request(
                        format!("Không thể đặt model đã tắt «{mid}» làm mặc định cho nhóm «{nhom}»."),
                        "model_disabled",
                    ));
                } else if !nhom_that.contains(&nhom) || nhom_cua.get(mid).map(String::as_str) != Some(nhom.as_str()) {
                    bo_qua.insert(nhom);
                } else {
                    map.insert(nhom, mid.to_string());
                }
            }
            map
        }
    };
    // PUT không gửi mặc định thì giữ lựa chọn của model tạm vắng, chỉ loại model bị tắt.
    mac_dinh_moi.retain(|_, mid| !tat_moi.contains(mid) && (!co_mac_dinh_in || hop_le.contains(mid)));

    // Giữ ID vắng mặt và ID cũ còn chờ; model đang có thì theo PUT.
    let mut tat_giu = tat_moi.clone();
    tat_giu.extend(tat_cu.difference(&hop_le).cloned());
    let (tat_cho_luu, tat_luu): (Vec<String>, Vec<String>) =
        tat_giu.into_iter().partition(|x| tat_cho.contains(x));
    let (md_cho_luu, md_luu): (BTreeMap<String, String>, BTreeMap<String, String>) = mac_dinh_moi
        .clone()
        .into_iter()
        .partition(|(nhom, mid)| !co_mac_dinh_in && mac_dinh_cho.get(nhom) == Some(mid));

    {
        if let Err(e) =
            kho_module::luu_model_cai_dat_phan_loai(
                &state.cau_hinh.data_dir,
                &id,
                &tat_luu,
                &md_luu,
                &tat_cho_luu,
                &md_cho_luu,
            )
        {
            return loi_resp(LoiApi::new(
                500_u16,
                format!("Không lưu được cài đặt model: {e}"),
                Some("server_error"),
                Some("store_unreadable"),
            ));
        }
    }

    // Đọc lại mức đã lưu sau khi ghi để bản tóm tắt cuối PUT không
    // bỏ mất `muc` như `tom_tat_model` với bản đồ rỗng.
    let muc_hien_hanh = doc_cai_dat_model(&state.cau_hinh.data_dir, &id, &raw)
        .map(|cai| cai.muc)
        .unwrap_or_default();
    let mut val = tom_tat_model_muc(&raw, &tat_moi, &mac_dinh_moi, &muc_hien_hanh);
    let bo_qua_vec: Vec<String> = bo_qua.into_iter().collect();
    if let Some(obj) = val.as_object_mut() {
        obj.insert("ok".to_string(), Value::Bool(true));
        obj.insert("bo_qua".to_string(), json!(bo_qua_vec));
    }
    json_ok(val)
}

// ──────────────────────── 23. POST /api/modules/{id}/lam-moi-model ────────────────────────

async fn api_lam_moi_model(
    State(state): State<AppState>,
    AxumPath(id): AxumPath<String>,
    req: Request,
) -> Response {
    if let Err(e) = can_quan_tri(&state, &req) {
        return loi_resp(e);
    }
    if let Err(e) = kiem_phuong_thuc(req.method(), &format!("/api/modules/{id}/lam-moi-model"), "POST")
    {
        return loi_resp(e);
    }
    if let Err(e) = kiem_id_route(&id) {
        return loi_resp(e);
    }

    let tx_opt = match tim_ban_ghi_tu_xa(&state.cau_hinh.data_dir, &id) {
        Ok(opt) => opt,
        Err(e) => {
            return loi_resp(LoiApi::new(
                500_u16,
                format!("Không đọc được tu_xa.json: {e}"),
                Some("server_error"),
                Some("store_unreadable"),
            ));
        }
    };
    if let Some(ban_ghi) = tx_opt {
        let base_url = ban_ghi
            .get("base_url")
            .and_then(Value::as_str)
            .unwrap_or("");
        let bm = kho::doc_bi_mat_tu_xa(&state.cau_hinh, &id, state.bo_giai_ma.as_ref())
            .unwrap_or_default();
        let probe = match goi_probe_models(
            base_url,
            bm.api_key.as_deref(),
            &bm.header_them,
            state.cau_hinh.cho_phep_loopback,
            Duration::from_secs(10_u64),
        )
        .await
        {
            Ok(k) => k,
            Err(e) => {
                return loi_resp(LoiApi::new(
                    502_u16,
                    format!("Lỗi khi làm mới model: {e}"),
                    Some("api_error"),
                    Some("upstream_error"),
                ));
            }
        };
        if !probe.ok {
            return loi_resp(LoiApi::new(
                502_u16,
                format!(
                    "Lỗi khi làm mới model: {}",
                    probe.loi.unwrap_or_else(|| "lỗi thượng nguồn".to_string())
                ),
                Some("api_error"),
                Some("upstream_error"),
            ));
        }

        let (moi, khong_con) = {
            let _khoa = state
                .modules
                .khoa_ghi
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            match kho_module::cap_nhat_model_so_module(&state.cau_hinh.data_dir, &id, &probe.models)
            {
                Ok(kq) => kq,
                Err(e) => {
                    return loi_resp(LoiApi::new(
                        500_u16,
                        format!("Không lưu được sổ model: {e}"),
                        Some("server_error"),
                        Some("store_unreadable"),
                    ));
                }
            }
        };

        return json_ok(json!({
            "id": id,
            "ho_tro": true,
            "ket_qua": "ok",
            "moi": moi,
            "khong_con": khong_con,
        }));
    }

    if state.nha_cung_cap.tim(&id).is_some() {
        return json_ok(json!({ "id": id, "ho_tro": false }));
    }

    let (catalog, _loi) = kho_module::quet_catalog(&state.cau_hinh);
    if catalog.contains_key(&id) {
        return loi_resp(loi_chua_co_rust());
    }

    loi_resp(loi_khong_tim_thay(format!("Không có module «{id}».")))
}

// ──────────────────────── 24. GET /api/modules/{id}/model-so ────────────────────────

fn module_ton_tai_cho_model(state: &AppState, id: &str) -> Result<bool, LoiApi> {
    if state.nha_cung_cap.tim(id).is_some() {
        return Ok(true);
    }
    if tim_ban_ghi_tu_xa(&state.cau_hinh.data_dir, id)
        .map_err(|e| {
            LoiApi::new(
                500_u16,
                format!("Không đọc được tu_xa.json: {e}"),
                Some("server_error"),
                Some("store_unreadable"),
            )
        })?
        .is_some()
    {
        return Ok(true);
    }
    let (catalog, _loi) = kho_module::quet_catalog(&state.cau_hinh);
    Ok(catalog.contains_key(id))
}

async fn api_model_so(
    State(state): State<AppState>,
    AxumPath(id): AxumPath<String>,
    req: Request,
) -> Response {
    if let Err(e) = can_quan_tri(&state, &req) {
        return loi_resp(e);
    }
    if let Err(e) = kiem_phuong_thuc(req.method(), &format!("/api/modules/{id}/model-so"), "GET") {
        return loi_resp(e);
    }
    if let Err(e) = kiem_id_route(&id) {
        return loi_resp(e);
    }
    match module_ton_tai_cho_model(&state, &id) {
        Ok(true) => {}
        Ok(false) => {
            return loi_resp(loi_khong_tim_thay(format!("Không có module «{id}».")));
        }
        Err(e) => return loi_resp(e),
    }

    let so_data = kho_module::doc_model_so_json(&state.cau_hinh.data_dir);
    let chay_cuoi = so_data.get("chay_cuoi").cloned().unwrap_or(Value::Null);
    let mut models: Vec<(String, Value)> = so_data
        .get("modules")
        .and_then(|v| v.get(&id))
        .and_then(Value::as_object)
        .map(|mod_map| {
            mod_map
                .iter()
                .map(|(mid, muc)| {
                    (
                        mid.clone(),
                        json!({
                            "id": mid,
                            "nhan": muc.get("nhan").cloned().unwrap_or(Value::Null),
                            "con": muc.get("con").and_then(Value::as_bool).unwrap_or(true),
                            "vang": muc.get("vang").and_then(Value::as_u64).unwrap_or(0_u64),
                            "thay_dau": muc.get("thay_dau").cloned().unwrap_or(Value::Null),
                            "thay_cuoi": muc.get("thay_cuoi").cloned().unwrap_or(Value::Null),
                        }),
                    )
                })
                .collect()
        })
        .unwrap_or_default();
    models.sort_by(|a, b| a.0.cmp(&b.0));
    let models_json: Vec<Value> = models.into_iter().map(|(_, v)| v).collect();

    json_ok(json!({
        "id": id,
        "chu_ky_gio": state.cau_hinh.chu_ky_model_gio,
        "chay_cuoi": chay_cuoi,
        "models": models_json,
    }))
}

// ──────────────────────── 25. GET/PUT /api/modules/{id}/model-bo-sung ────────────────────────

async fn api_model_bo_sung(
    State(state): State<AppState>,
    AxumPath(id): AxumPath<String>,
    req: Request,
) -> Response {
    if let Err(e) = can_quan_tri(&state, &req) {
        return loi_resp(e);
    }
    if let Err(e) = kiem_phuong_thuc(
        req.method(),
        &format!("/api/modules/{id}/model-bo-sung"),
        "GET, PUT",
    ) {
        return loi_resp(e);
    }
    if let Err(e) = kiem_id_route(&id) {
        return loi_resp(e);
    }
    match module_ton_tai_cho_model(&state, &id) {
        Ok(true) => {}
        Ok(false) => {
            return loi_resp(loi_khong_tim_thay(format!("Không có module «{id}».")));
        }
        Err(e) => return loi_resp(e),
    }

    if *req.method() == Method::GET {
        let ds = match kho_module::doc_model_bo_sung(&state.cau_hinh.data_dir, &id) {
            Ok(ds) => ds,
            Err(e) => return loi_resp(loi_kho_model_bo_sung(e)),
        };
        return json_ok(json!({
            "id": id,
            "models": ds,
            "toi_da": TOI_DA_MODEL_BO_SUNG,
        }));
    }

    let than = match doc_than_json_gioi_han(req, TOI_DA_THAN_MODEL_BO_SUNG, 0.0625, false).await {
        Ok(v) => v,
        Err(e) => return loi_resp(e),
    };

    let ds_sach = {
        let _khoa = state
            .modules
            .khoa_ghi
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        match kho_module::kiem_va_luu_model_bo_sung(&state.cau_hinh.data_dir, &id, &than) {
            Ok(d) => d,
            Err(msg) => {
                if let Err(e) = kho_module::doc_model_bo_sung(&state.cau_hinh.data_dir, &id) {
                    return loi_resp(loi_kho_model_bo_sung(e));
                }
                return loi_resp(loi_bad_request(msg, "invalid_request"));
            }
        }
    };

    json_ok(json!({
        "id": id,
        "models": ds_sach,
        "toi_da": TOI_DA_MODEL_BO_SUNG,
    }))
}
