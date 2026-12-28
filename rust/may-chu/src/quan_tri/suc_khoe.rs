//! Kiểm tra sức khoẻ module (`GET /api/modules/{id}/suc-khoe`).

use std::net::{IpAddr, SocketAddr};
use std::time::{Duration, Instant};

use axum::response::Response;
use chuyen_tiep_thuan_rs::thuan::{che_khoa, nhan_khoa};
use serde_json::{Map, Value, json};

use crate::AppState;
use crate::kho::{self, MucTuXa};
use crate::loi::LoiApi;
use crate::quan_tri::tien_ich::{json_no_store, loi_no_store};
use crate::ssrf::kiem_va_phan_giai_url;
use crate::thoi_gian::{ghi_iso_utc_secs, unix_now_secs};

const TIMEOUT_KIEM_GIAY: u64 = 10;
const TIMEOUT_KET_NOI_GIAY: u64 = 5;
const TIMEOUT_TELEMETRY_GIAY: u64 = 5;
const TIMEOUT_TELEMETRY_KET_NOI_GIAY: u64 = 3;
const TRAN_BODY_MODELS: usize = 4 * 1024 * 1024;
const TRAN_BODY_TELEMETRY: usize = 64 * 1024;
const TRAN_GPU: usize = 8;
const DO_DAI_TEN_CARD: usize = 80;
const TRAN_THONG_DIEP_LOI: usize = 200;

const HEADER_HOP_BY_HOP_VA_CAM: &[&str] = &[
    "host",
    "content-length",
    "transfer-encoding",
    "connection",
    "keep-alive",
    "proxy-authenticate",
    "proxy-authorization",
    "te",
    "trailer",
    "upgrade",
    "cookie",
    "set-cookie",
];

fn tao_client_ghim(
    host: &str,
    port: u16,
    resolved_ip: IpAddr,
    timeout_giay: u64,
    connect_giay: u64,
) -> Option<reqwest::Client> {
    if host.parse::<IpAddr>().is_ok() {
        return reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(Duration::from_secs(connect_giay))
            .timeout(Duration::from_secs(timeout_giay))
            .build()
            .ok();
    }
    reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(connect_giay))
        .timeout(Duration::from_secs(timeout_giay))
        .resolve(host, SocketAddr::new(resolved_ip, port))
        .build()
        .ok()
}

fn ap_header_bi_mat(
    mut req: reqwest::RequestBuilder,
    bi_mat: &kho::BiMatTuXa,
) -> (reqwest::RequestBuilder, Vec<String>) {
    let mut nhay_cam = Vec::new();
    if let Some(ref key) = bi_mat.api_key {
        req = req.header("Authorization", format!("Bearer {key}"));
        nhay_cam.push(key.clone());
    }
    for (k, v) in &bi_mat.header_them {
        let lower = k.to_ascii_lowercase();
        if HEADER_HOP_BY_HOP_VA_CAM.contains(&lower.as_str()) {
            continue;
        }
        if lower == "authorization" && bi_mat.api_key.is_some() {
            continue;
        }
        if v.bytes().any(|b| b < 0x20 || b == 0x7f) {
            continue;
        }
        req = req.header(k.as_str(), v.as_str());
        if !v.is_empty() {
            nhay_cam.push(v.clone());
            if lower == "authorization"
                && let Some((_, tok)) = v.split_once(char::is_whitespace)
            {
                let tok_sach = tok.trim();
                if !tok_sach.is_empty() {
                    nhay_cam.push(tok_sach.to_string());
                }
            }
        }
    }
    (req, nhay_cam)
}

enum LoiDocBody {
    QuaLon,
    QuaThoiGian,
    Mang,
}

async fn doc_body_co_tran(
    mut resp: reqwest::Response,
    tran: usize,
) -> Result<Vec<u8>, LoiDocBody> {
    if let Some(cl) = resp.content_length()
        && cl > u64::try_from(tran).unwrap_or(u64::MAX)
    {
        return Err(LoiDocBody::QuaLon);
    }
    let mut buf = Vec::new();
    loop {
        match resp.chunk().await {
            Ok(Some(manh)) => {
                if buf.len().saturating_add(manh.len()) > tran {
                    return Err(LoiDocBody::QuaLon);
                }
                buf.extend_from_slice(&manh);
            }
            Ok(None) => return Ok(buf),
            Err(e) if e.is_timeout() => return Err(LoiDocBody::QuaThoiGian),
            Err(_) => return Err(LoiDocBody::Mang),
        }
    }
}

fn rut_thong_diep_loi(status: u16, body: &[u8], nhay_cam: &[&str]) -> String {
    let raw_msg = serde_json::from_slice::<Value>(body)
        .ok()
        .and_then(|v| {
            v.get("error")
                .and_then(|e| e.get("message"))
                .and_then(Value::as_str)
                .or_else(|| v.get("message").and_then(Value::as_str))
                .map(str::to_string)
        })
        .unwrap_or_else(|| {
            if status == 401 || status == 403 {
                "bị từ chối xác thực".to_string()
            } else {
                "lỗi từ dịch vụ từ xa".to_string()
            }
        });
    let da_che = che_khoa(&raw_msg, nhay_cam);
    loi_openai_thuan_rs::thuan::lam_sach_thong_diep(&da_che, TRAN_THONG_DIEP_LOI)
}

fn lam_sach_chuoi_gpu(s: Option<&str>, toi_da: usize) -> String {
    let Some(raw) = s else {
        return String::new();
    };
    raw.chars()
        .filter(|c| !c.is_control())
        .take(toi_da)
        .collect::<String>()
        .trim()
        .to_string()
}

fn lam_sach_so_gpu(val: Option<&Value>, mac_dinh: f64, min: f64, max: f64) -> f64 {
    let Some(v) = val else {
        return mac_dinh;
    };
    let so = match v {
        Value::Number(n) => n.as_f64(),
        Value::String(s) => s.trim().parse::<f64>().ok(),
        _ => None,
    };
    match so {
        Some(x) if x.is_finite() => x.clamp(min, max),
        _ => mac_dinh,
    }
}

fn lam_sach_telemetry_gpu(du_lieu: &Value) -> (Value, Value) {
    let Some(obj) = du_lieu.as_object() else {
        return (json!([]), json!({ "dang_chay": 0, "cho": 0 }));
    };

    let ds_tho: Vec<&Value> = match obj.get("gpu").or_else(|| obj.get("gpus")) {
        Some(Value::Array(arr)) => arr.iter().take(TRAN_GPU).collect(),
        Some(v @ Value::Object(_)) => vec![v],
        _ => Vec::new(),
    };

    let mut ds_gpu = Vec::with_capacity(ds_tho.len());
    for item in ds_tho {
        let Some(g) = item.as_object() else {
            continue;
        };
        let ten_raw = g
            .get("ten")
            .or_else(|| g.get("name"))
            .and_then(Value::as_str);
        let ten = {
            let s = lam_sach_chuoi_gpu(ten_raw, DO_DAI_TEN_CARD);
            if s.is_empty() {
                "GPU".to_string()
            } else {
                s
            }
        };
        let vram_tong = lam_sach_so_gpu(
            g.get("vram_tong_mb").or_else(|| g.get("vram_total_mb")),
            0.0,
            0.0,
            10_000_000.0,
        );
        let vram_dung = lam_sach_so_gpu(
            g.get("vram_dung_mb").or_else(|| g.get("vram_used_mb")),
            0.0,
            0.0,
            10_000_000.0,
        );
        let nhiet_c = lam_sach_so_gpu(
            g.get("nhiet_c")
                .or_else(|| g.get("nhiet_do_c"))
                .or_else(|| g.get("temperature_c")),
            0.0,
            0.0,
            150.0,
        );
        let tai_pct = lam_sach_so_gpu(
            g.get("tai_pct").or_else(|| g.get("utilization_gpu_pct")),
            0.0,
            0.0,
            100.0,
        );
        ds_gpu.push(json!({
            "ten": ten,
            "vram_tong_mb": vram_tong,
            "vram_dung_mb": vram_dung,
            "nhiet_c": nhiet_c,
            "tai_pct": tai_pct,
        }));
    }

    let hang_doi = if let Some(hd) = obj.get("hang_doi").and_then(Value::as_object) {
        let dang_chay = lam_sach_so_gpu(hd.get("dang_chay"), 0.0, 0.0, 1000.0) as u64;
        let cho = lam_sach_so_gpu(hd.get("cho"), 0.0, 0.0, 10_000.0) as u64;
        json!({ "dang_chay": dang_chay, "cho": cho })
    } else {
        json!({ "dang_chay": 0, "cho": 0 })
    };

    (Value::Array(ds_gpu), hang_doi)
}

async fn tham_do_telemetry_gpu(
    state: &AppState,
    origin_url: &str,
    bi_mat: &kho::BiMatTuXa,
) -> (Value, Value, Option<u64>, Option<String>) {
    let health_url = format!("{origin_url}/health");
    let Ok((parsed, host, port, resolved_ip)) =
        kiem_va_phan_giai_url(&health_url, state.cau_hinh.cho_phep_loopback).await
    else {
        return (json!([]), json!({ "dang_chay": 0, "cho": 0 }), None, None);
    };
    let Some(client) = tao_client_ghim(
        &host,
        port,
        resolved_ip,
        TIMEOUT_TELEMETRY_GIAY,
        TIMEOUT_TELEMETRY_KET_NOI_GIAY,
    ) else {
        return (json!([]), json!({ "dang_chay": 0, "cho": 0 }), None, None);
    };

    let (req, _) = ap_header_bi_mat(client.get(parsed), bi_mat);
    let bat_dau = Instant::now();
    let resp = match req.send().await {
        Ok(r) => r,
        Err(_) => return (json!([]), json!({ "dang_chay": 0, "cho": 0 }), None, None),
    };
    let do_tre_ms = u64::try_from(bat_dau.elapsed().as_millis()).unwrap_or(u64::MAX);
    if resp.status().as_u16() != 200_u16 {
        return (
            json!([]),
            json!({ "dang_chay": 0, "cho": 0 }),
            Some(do_tre_ms),
            None,
        );
    }
    let Ok(body) = doc_body_co_tran(resp, TRAN_BODY_TELEMETRY).await else {
        return (
            json!([]),
            json!({ "dang_chay": 0, "cho": 0 }),
            Some(do_tre_ms),
            None,
        );
    };
    let Ok(val) = serde_json::from_slice::<Value>(&body) else {
        return (
            json!([]),
            json!({ "dang_chay": 0, "cho": 0 }),
            Some(do_tre_ms),
            None,
        );
    };
    let (gpu, hang_doi) = lam_sach_telemetry_gpu(&val);
    let lan_cuoi = Some(ghi_iso_utc_secs(unix_now_secs()));
    (gpu, hang_doi, Some(do_tre_ms), lan_cuoi)
}

/// Đọc mạch thật đang điều phối lượt gọi; chỉ đọc, không đặt lại bộ đếm hay chiếm lượt thăm dò.
fn doc_cau_chi(state: &AppState, id: &str) -> (impl serde::Serialize, &'static str) {
    let cau_chi = state.quan_tri.combo.cau_chi.lock()
        .unwrap_or_else(|e| e.into_inner())
        .cua_module(id, Instant::now(), super::combo::thoi_gian_nghi_cau_chi());
    let mach_ngat = if cau_chi.values().any(|v| v["trang_thai"] == "mo") {
        "mo"
    } else if cau_chi.values().any(|v| v["trang_thai"] == "nua_mo") {
        "nua_mo"
    } else {
        "dong"
    };
    (cau_chi, mach_ngat)
}

async fn kiem_suc_khoe_tu_xa(
    state: &AppState,
    id: &str,
    tx: &MucTuXa,
    cung_cap: Vec<String>,
) -> Response {
    if !tx.bat {
        return loi_no_store(LoiApi::new(
            404_u16,
            format!("Module '{id}' đã cài nhưng chưa có khoá/cấu hình — chưa có gì để kiểm"),
            None,
            Some("not_found"),
        ));
    }

    let bi_mat = match kho::doc_bi_mat_tu_xa(&state.cau_hinh, id, state.bo_giai_ma.as_ref()) {
        Ok(b) => b,
        Err(_) => {
            // Vẫn báo mạch thật dù không đọc được bí mật để đo.
            let (cau_chi, mach_ngat) = doc_cau_chi(state, id);
            let loi = "Không đọc được tệp bí mật của module từ xa";
            let mut phan_hoi = json_no_store(json!({
                "ok": false,
                "base_url": tx.base_url,
                "khoa": [],
                "error": {"message": loi, "type": "server_error", "code": "secret_unreadable"},
                "mach_ngat": mach_ngat,
                "cau_chi": cau_chi,
            }));
            *phan_hoi.status_mut() = axum::http::StatusCode::INTERNAL_SERVER_ERROR;
            return phan_hoi;
        }
    };

    let nhan = nhan_khoa(bi_mat.api_key.as_deref().unwrap_or(""));
    let mut kha_nang = Map::new();
    for kn in cung_cap {
        kha_nang.insert(kn, json!({ "trang_thai": "chua_ro" }));
    }

    let mut ok = false;
    let mut do_tre_ms: Option<u64> = None;
    let mut so_model = 0_usize;
    let mut loi_chuoi: Option<String> = None;
    let mut origin_url: Option<String> = None;

    match kiem_va_phan_giai_url(&tx.base_url, state.cau_hinh.cho_phep_loopback).await {
        Err(_) => {
            loi_chuoi = Some("địa chỉ bị chặn theo chính sách chống SSRF".to_string());
        }
        Ok((parsed_url, host, port, resolved_ip)) => {
            origin_url = Some(parsed_url.origin().ascii_serialization());
            let target_url = format!("{}/models", parsed_url.as_str().trim_end_matches('/'));
            match tao_client_ghim(
                &host,
                port,
                resolved_ip,
                TIMEOUT_KIEM_GIAY,
                TIMEOUT_KET_NOI_GIAY,
            ) {
                None => {
                    loi_chuoi = Some("không khởi tạo được kết nối HTTP".to_string());
                }
                Some(client) => {
                    let (req, nhay_cam) = ap_header_bi_mat(client.get(&target_url), &bi_mat);
                    let nhay_cam_refs: Vec<&str> = nhay_cam.iter().map(String::as_str).collect();
                    let bat_dau = Instant::now();
                    match req.send().await {
                        Err(e) if e.is_timeout() => {
                            do_tre_ms =
                                Some(u64::try_from(bat_dau.elapsed().as_millis()).unwrap_or(u64::MAX));
                            loi_chuoi = Some("quá thời gian (upstream_timeout)".to_string());
                        }
                        Err(_) => {
                            do_tre_ms =
                                Some(u64::try_from(bat_dau.elapsed().as_millis()).unwrap_or(u64::MAX));
                            loi_chuoi = Some("lỗi mạng khi kết nối dịch vụ từ xa".to_string());
                        }
                        Ok(resp) => {
                            let status = resp.status().as_u16();
                            match doc_body_co_tran(resp, TRAN_BODY_MODELS).await {
                                Err(LoiDocBody::QuaLon) => {
                                    do_tre_ms = Some(
                                        u64::try_from(bat_dau.elapsed().as_millis())
                                            .unwrap_or(u64::MAX),
                                    );
                                    loi_chuoi =
                                        Some("phản hồi quá lớn (upstream_too_large)".to_string());
                                }
                                Err(LoiDocBody::QuaThoiGian) => {
                                    do_tre_ms = Some(
                                        u64::try_from(bat_dau.elapsed().as_millis())
                                            .unwrap_or(u64::MAX),
                                    );
                                    loi_chuoi = Some("quá thời gian (upstream_timeout)".to_string());
                                }
                                Err(LoiDocBody::Mang) => {
                                    do_tre_ms = Some(
                                        u64::try_from(bat_dau.elapsed().as_millis())
                                            .unwrap_or(u64::MAX),
                                    );
                                    loi_chuoi =
                                        Some("lỗi mạng khi đọc phản hồi dịch vụ từ xa".to_string());
                                }
                                Ok(body) => {
                                    do_tre_ms = Some(
                                        u64::try_from(bat_dau.elapsed().as_millis())
                                            .unwrap_or(u64::MAX),
                                    );
                                    if status != 200_u16 {
                                        let msg = rut_thong_diep_loi(status, &body, &nhay_cam_refs);
                                        loi_chuoi = Some(format!("HTTP {status}: {msg}"));
                                    } else {
                                        let data_arr = serde_json::from_slice::<Value>(&body)
                                            .ok()
                                            .and_then(|v| v.get("data").cloned());
                                        match data_arr {
                                            Some(Value::Array(arr)) => {
                                                ok = true;
                                                so_model = arr.len();
                                            }
                                            _ => {
                                                loi_chuoi = Some(
                                                    "trả 200 nhưng không phải danh sách model OpenAI"
                                                        .to_string(),
                                                );
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    let mut kq = json!({
        "ok": ok,
        "base_url": tx.base_url,
        "khoa": [
            {
                "khoa": nhan,
                "ok": ok,
                "do_tre_ms": do_tre_ms,
                "so_model": so_model,
                "loi": loi_chuoi,
                "dang_nghi_den": Value::Null,
                "kha_nang": kha_nang,
                "thu_tu": 1,
                "dang_dung": false,
                "dung_cuoi": Value::Null,
                "so_429": 0,
                "lan_429_cuoi": Value::Null,
                "han_muc": [],
            }
        ],
    });

    if tx.la_nut_gpu
        && let Some(obj) = kq.as_object_mut()
    {
        let (gpu, hang_doi, telemetry_ms, lan_cuoi_thay) = if let Some(ref origin) = origin_url {
            tham_do_telemetry_gpu(state, origin, &bi_mat).await
        } else {
            (json!([]), json!({ "dang_chay": 0, "cho": 0 }), None, None)
        };
        obj.insert("gpu".to_string(), gpu);
        obj.insert("hang_doi".to_string(), hang_doi);
        obj.insert("do_tre_ms".to_string(), json!(telemetry_ms.or(do_tre_ms)));
        obj.insert("lan_cuoi_thay".to_string(), json!(lan_cuoi_thay));
        obj.insert("gioi_han_dong_thoi".to_string(), Value::Null);
        obj.insert("bat".to_string(), Value::Bool(tx.bat));
        obj.insert("la_nut_gpu".to_string(), Value::Bool(tx.la_nut_gpu));
    }

    // Chỉ đọc sau khi đo xong; kết quả đo không phải kết quả gọi tác vụ.
    let (cau_chi, mach_ngat) = doc_cau_chi(state, id);
    kq["mach_ngat"] = json!(mach_ngat);
    kq["cau_chi"] = json!(cau_chi);
    json_no_store(kq)
}

/// Kiểm tra sức khoẻ một module theo `id` (dựng sẵn, từ xa, catalog).
pub async fn kiem_suc_khoe_module(state: &AppState, id: &str) -> Response {
    if let Some(ncc) = state.nha_cung_cap.tim(id)
        && let Some(val) = ncc.trang_thai_suc_khoe()
    {
        return json_no_store(val);
    }

    let mut snap = kho::nap_snapshot_va_model(&state.cau_hinh.data_dir);
    state.nha_cung_cap.gop_vao_snapshot(&mut snap);

    if let Some(tx) = snap.tu_xa.get(id) {
        let (cung_cap, _) = snap
            .kha_nang_module(id)
            .unwrap_or_else(|| (vec!["chat".to_string()], Vec::new()));
        return kiem_suc_khoe_tu_xa(state, id, tx, cung_cap).await;
    }

    if snap.catalog.contains_key(id) {
        if !snap.dang_chay.contains(id) {
            return loi_no_store(LoiApi::new(
                404_u16,
                format!("Module '{id}' đã cài nhưng chưa có khoá/cấu hình — chưa có gì để kiểm"),
                None,
                Some("not_found"),
            ));
        }
        return loi_no_store(LoiApi::new(
            501_u16,
            format!("Kiểm tra sức khoẻ cho module '{id}' chưa được chuyển sang máy chủ Rust thuần"),
            Some("not_implemented_error"),
            Some("not_yet_ported"),
        ));
    }

    let (catalog, _loi) = crate::kho_module::quet_catalog(&state.cau_hinh);
    if catalog.contains_key(id) {
        let (ds_mod, _) = crate::kho_module::doc_modules_json(&state.cau_hinh.data_dir);
        let da_cau_hinh = ds_mod
            .iter()
            .any(|m| m.get("id").and_then(Value::as_str) == Some(id));
        if !da_cau_hinh {
            return loi_no_store(LoiApi::new(
                404_u16,
                format!("Module '{id}' đã cài nhưng chưa có khoá/cấu hình — chưa có gì để kiểm"),
                None,
                Some("not_found"),
            ));
        }
        return loi_no_store(LoiApi::new(
            501_u16,
            format!("Kiểm tra sức khoẻ cho module '{id}' chưa được chuyển sang máy chủ Rust thuần"),
            Some("not_implemented_error"),
            Some("not_yet_ported"),
        ));
    }

    loi_no_store(LoiApi::new(
        404_u16,
        format!("Không có module '{id}'"),
        None,
        Some("not_found"),
    ))
}
