//! Các tuyến đọc, kiểm tra chuỗi băm và xoá nhật ký hệ thống (`/api/nhat-ky*`).
//!
//! Tương thích định dạng JSONL và chuỗi băm của `app/nhat_ky.py` và
//! `crate::xac_thuc_web::nhat_ky`.

use std::collections::BTreeMap;
use std::fs::{self, File, OpenOptions};
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use axum::Router;
use axum::extract::{Request, State};
use axum::response::Response;
use axum::routing::get;
use serde_json::{Value, json};

use crate::AppState;
use crate::crypto::sha256_hex;
use crate::kho;
use crate::loi::LoiApi;
use crate::quan_tri::tien_ich::{
    doc_query_params, env_f64_khong_am, ghi_nguyen_tu_quyen, json_no_store, loi_no_store,
    query_get, query_get_trimmed, xoa_tep_neu_co,
};
use crate::thoi_gian::parse_iso_utc_secs;
use crate::xac_thuc_web::{can_quan_tri, ip_khach, nguoi_goi_quan_tri};

const SO_TEP_XOAY: usize = 5;
const GIOI_HAN_MAC_DINH: usize = 50;
const GIOI_HAN_TOI_DA: usize = 500;
const KHOI_DOC_NGUOC: u64 = 65_536;
const TRAN_LOI_CHUOI: usize = 20;
const TRAN_TRUOC_NGAY: f64 = 36_500.0;

pub fn tao_router() -> Router<AppState> {
    Router::new()
        .route("/api/nhat-ky", get(xem_nhat_ky).delete(xoa_nhat_ky))
        .route("/api/nhat-ky/kenh", get(cac_kenh_nhat_ky))
        .route("/api/nhat-ky/chuoi", get(kiem_tra_chuoi_nhat_ky))
}

/// Phân tích chuỗi ISO-8601 thành `(giây Unix UTC, micro giây 0..1_000_000)`.
///
/// Dựa trên `parse_iso_utc_secs` để kiểm lịch/múi giờ chặt và tách chính xác phần lẻ giây.
fn parse_iso_utc_micros(s: &str) -> Option<(i64, u32)> {
    let t = s.trim();
    let secs = parse_iso_utc_secs(t)?;
    let bytes = t.as_bytes();
    let mut micros = 0_u32;
    if bytes.len() > 20 && bytes[19] == b'.' {
        let mut mul = 100_000_u32;
        for &b in &bytes[20..] {
            if !b.is_ascii_digit() {
                break;
            }
            if mul > 0_u32 {
                micros += u32::from(b - b'0') * mul;
                mul /= 10_u32;
            }
        }
    }
    Some((secs, micros))
}

fn moc_ban_ghi(rec: &serde_json::Map<String, Value>) -> Option<(i64, u32)> {
    let luc = rec.get("luc")?.as_str()?;
    parse_iso_utc_micros(luc)
}

fn duong_nhat_ky(data_dir: &Path, chi_so: Option<usize>) -> Result<PathBuf, String> {
    let rel = match chi_so {
        None => "nhat_ky/nhat_ky.jsonl".to_string(),
        Some(i) => format!("nhat_ky/nhat_ky.{i}.jsonl"),
    };
    kho::duong_an_toan_trong_goc(data_dir, &rel)
}

fn cac_duong_nhat_ky(data_dir: &Path) -> Vec<(PathBuf, String)> {
    let mut out = Vec::with_capacity(SO_TEP_XOAY);
    for idx in 0..SO_TEP_XOAY {
        let chi_so = (idx > 0).then_some(idx);
        let ten = match chi_so {
            None => "nhat_ky.jsonl".to_string(),
            Some(i) => format!("nhat_ky.{i}.jsonl"),
        };
        if let Ok(p) = duong_nhat_ky(data_dir, chi_so) {
            out.push((p, ten));
        }
    }
    out
}

fn mo_tep_thuong_doc(p: &Path) -> Option<File> {
    let meta = fs::symlink_metadata(p).ok()?;
    if meta.file_type().is_symlink() || !meta.is_file() {
        return None;
    }
    let tep = OpenOptions::new().read(true).open(p).ok()?;
    let meta_mo = tep.metadata().ok()?;
    if !meta_mo.is_file() {
        return None;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if meta.dev() != meta_mo.dev() || meta.ino() != meta_mo.ino() {
            return None;
        }
    }
    Some(tep)
}

/// Mở toàn bộ tệp nhật ký (mới → cũ) trong khi giữ khoá `nhat_ky` để tạo ảnh chụp nhất quán.
fn mo_anh_chup(state: &AppState) -> Vec<(File, String)> {
    let _guard = state.xac_thuc_web.khoa_nhat_ky();
    let mut out = Vec::new();
    for (p, ten) in cac_duong_nhat_ky(&state.cau_hinh.data_dir) {
        if let Some(tep) = mo_tep_thuong_doc(&p) {
            out.push((tep, ten));
        }
    }
    out
}

/// Đọc từng dòng từ cuối tệp lên đầu; dừng ngay khi hàm `xu_ly` trả về `false`.
fn quet_dong_nguoc<F>(tep: &mut File, mut xu_ly: F)
where
    F: FnMut(&[u8]) -> bool,
{
    let Ok(mut vi_tri) = tep.seek(SeekFrom::End(0)) else {
        return;
    };
    let mut du: Vec<u8> = Vec::new();
    while vi_tri > 0_u64 {
        let doc_u64 = vi_tri.min(KHOI_DOC_NGUOC);
        let doc_len = usize::try_from(doc_u64).unwrap_or(65_536);
        vi_tri -= doc_u64;
        if tep.seek(SeekFrom::Start(vi_tri)).is_err() {
            return;
        }
        let mut buf = vec![0_u8; doc_len];
        if tep.read_exact(&mut buf).is_err() {
            return;
        }
        buf.extend_from_slice(&du);
        let mut phan = buf.split(|&b| b == b'\n');
        let dau = phan.next().unwrap_or(&[]).to_vec();
        let cac_dong: Vec<&[u8]> = phan.collect();
        for raw in cac_dong.into_iter().rev() {
            if !raw.trim_ascii().is_empty() && !xu_ly(raw) {
                return;
            }
        }
        du = dau;
    }
    if !du.trim_ascii().is_empty() {
        let _ = xu_ly(&du);
    }
}

fn parse_ban_ghi(raw: &[u8]) -> Option<serde_json::Map<String, Value>> {
    let val: Value = serde_json::from_slice(raw.trim_ascii()).ok()?;
    match val {
        Value::Object(map) => Some(map),
        _ => None,
    }
}

pub(crate) fn doc_nhat_ky_blocking(
    state: &AppState,
    kenh_loc: Option<&str>,
    muc_loc: Option<&str>,
    q_loc: Option<&str>,
    truoc_moc: Option<(i64, u32)>,
    gioi_han: usize,
) -> Vec<Value> {
    let mut ket_qua = Vec::new();
    let tep_ds = mo_anh_chup(state);
    for (mut tep, _) in tep_ds {
        let mut du = false;
        quet_dong_nguoc(&mut tep, |raw| {
            let Some(rec) = parse_ban_ghi(raw) else {
                return true;
            };
            if let Some(k) = kenh_loc
                && rec.get("kenh").and_then(Value::as_str) != Some(k)
            {
                return true;
            }
            if let Some(m) = muc_loc
                && rec.get("muc").and_then(Value::as_str) != Some(m)
            {
                return true;
            }
            if let Some(q) = q_loc {
                let tom_tat = rec
                    .get("tom_tat")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_lowercase();
                if !tom_tat.contains(q) {
                    return true;
                }
            }
            if let Some(tran) = truoc_moc {
                let Some(moc) = moc_ban_ghi(&rec) else {
                    return true;
                };
                if moc >= tran {
                    return true;
                }
            }
            ket_qua.push(Value::Object(rec));
            if ket_qua.len() >= gioi_han {
                du = true;
                return false;
            }
            true
        });
        if du {
            break;
        }
    }
    ket_qua
}

fn danh_sach_kenh_blocking(state: &AppState) -> Vec<Value> {
    let mut thong_ke: BTreeMap<String, (u64, String)> = BTreeMap::new();
    for (tep, _) in mo_anh_chup(state) {
        let mut reader = BufReader::new(tep);
        let mut line = Vec::new();
        loop {
            line.clear();
            match reader.read_until(b'\n', &mut line) {
                Ok(0) => break,
                Ok(_) => {
                    if line.trim_ascii().is_empty() {
                        continue;
                    }
                    let Some(rec) = parse_ban_ghi(&line) else {
                        continue;
                    };
                    let Some(k) = rec.get("kenh").and_then(Value::as_str) else {
                        continue;
                    };
                    let Some(luc) = rec.get("luc").and_then(Value::as_str) else {
                        continue;
                    };
                    if k.is_empty() {
                        continue;
                    }
                    let entry = thong_ke
                        .entry(k.to_string())
                        .or_insert_with(|| (0_u64, luc.to_string()));
                    entry.0 = entry.0.saturating_add(1_u64);
                    if luc > entry.1.as_str() {
                        entry.1 = luc.to_string();
                    }
                }
                Err(_) => break,
            }
        }
    }
    thong_ke
        .into_iter()
        .map(|(kenh, (so_dong, lan_cuoi))| {
            json!({
                "kenh": kenh,
                "so_dong": so_dong,
                "lan_cuoi": lan_cuoi,
            })
        })
        .collect()
}

fn tinh_bam_khong_bam(truoc: &str, rec: &serde_json::Map<String, Value>) -> Option<String> {
    let mut khong_bam: BTreeMap<&str, &Value> = BTreeMap::new();
    for (k, v) in rec {
        if k != "bam" {
            khong_bam.insert(k.as_str(), v);
        }
    }
    let chuan = serde_json::to_string(&khong_bam).ok()?;
    Some(sha256_hex(format!("{truoc}{chuan}").as_bytes()))
}

fn kiem_tra_chuoi_blocking(state: &AppState) -> Value {
    let mut loi: Vec<Value> = Vec::new();
    let mut so_loi = 0_u64;
    let mut so_ban_ghi = 0_u64;
    let mut so_ban_ghi_cu = 0_u64;
    let mut neo_dau: Option<String> = None;
    let mut dau_cuoi: Option<String> = None;
    let mut bam_truoc: Option<String> = None;
    let mut trong_chuoi = false;
    let mut vi_tri = 0_u64;

    let tep_ds = mo_anh_chup(state);
    for (tep, ten_tep) in tep_ds.into_iter().rev() {
        let mut reader = BufReader::new(tep);
        let mut line = Vec::new();
        let mut dong = 0_u64;
        loop {
            line.clear();
            match reader.read_until(b'\n', &mut line) {
                Ok(0) => break,
                Ok(_) => {
                    dong = dong.saturating_add(1_u64);
                    if line.trim_ascii().is_empty() {
                        continue;
                    }
                    vi_tri = vi_tri.saturating_add(1_u64);
                    let Some(rec) = parse_ban_ghi(&line) else {
                        continue;
                    };
                    let luc_hop_le = rec
                        .get("luc")
                        .and_then(Value::as_str)
                        .filter(|s| parse_iso_utc_micros(s).is_some())
                        .map(str::to_string);

                    let bam_opt = rec
                        .get("bam")
                        .and_then(Value::as_str)
                        .filter(|s| !s.is_empty());
                    let Some(bam) = bam_opt else {
                        if trong_chuoi {
                            so_loi = so_loi.saturating_add(1_u64);
                            if loi.len() < TRAN_LOI_CHUOI {
                                loi.push(json!({
                                    "vi_tri": vi_tri,
                                    "tep": ten_tep,
                                    "dong": dong,
                                    "ly_do": "thieu_bam_giua_chuoi",
                                    "luc": luc_hop_le,
                                }));
                            }
                        } else {
                            so_ban_ghi_cu = so_ban_ghi_cu.saturating_add(1_u64);
                        }
                        continue;
                    };

                    let truoc = rec.get("truoc").and_then(Value::as_str).unwrap_or("");
                    let bam_hop_le = tinh_bam_khong_bam(truoc, &rec)
                        .is_some_and(|tinh_duoc| tinh_duoc == bam);

                    if !bam_hop_le {
                        so_loi = so_loi.saturating_add(1_u64);
                        if loi.len() < TRAN_LOI_CHUOI {
                            loi.push(json!({
                                "vi_tri": vi_tri,
                                "tep": ten_tep,
                                "dong": dong,
                                "ly_do": "bam_sai",
                                "luc": luc_hop_le,
                            }));
                        }
                    } else if !trong_chuoi {
                        trong_chuoi = true;
                        neo_dau = Some(truoc.to_string());
                    } else if bam_truoc.as_deref() != Some(truoc) {
                        so_loi = so_loi.saturating_add(1_u64);
                        if loi.len() < TRAN_LOI_CHUOI {
                            loi.push(json!({
                                "vi_tri": vi_tri,
                                "tep": ten_tep,
                                "dong": dong,
                                "ly_do": "dut_chuoi",
                                "luc": luc_hop_le,
                            }));
                        }
                    }

                    // Luôn cập nhật bam_truoc để quy lỗi sau về đúng điểm đứt đầu tiên.
                    bam_truoc = Some(bam.to_string());
                    dau_cuoi = Some(bam.to_string());
                    so_ban_ghi = so_ban_ghi.saturating_add(1_u64);
                }
                Err(_) => break,
            }
        }
    }

    json!({
        "ok": so_loi == 0_u64,
        "so_ban_ghi": so_ban_ghi,
        "so_ban_ghi_cu": so_ban_ghi_cu,
        "neo_dau": neo_dau,
        "dau_cuoi": dau_cuoi,
        "loi": loi,
        "so_loi": so_loi,
    })
}

fn moc_cat_tu_ngay(truoc_ngay: f64) -> Option<(i64, u32)> {
    let now_dur = SystemTime::now().duration_since(UNIX_EPOCH).ok()?;
    let delta_secs = truoc_ngay * 86_400.0;
    if !delta_secs.is_finite() || delta_secs < 0.0 {
        return None;
    }
    let delta = Duration::try_from_secs_f64(delta_secs).ok()?;
    if now_dur >= delta {
        let cutoff = now_dur - delta;
        let secs = i64::try_from(cutoff.as_secs()).ok()?;
        Some((secs, cutoff.subsec_micros()))
    } else {
        let am = delta - now_dur;
        let secs_am = i64::try_from(am.as_secs()).ok()?;
        let sub_us = am.subsec_micros();
        if sub_us == 0_u32 {
            Some((-secs_am, 0_u32))
        } else {
            Some((-secs_am - 1_i64, 1_000_000_u32 - sub_us))
        }
    }
}

fn xoa_cu_blocking(state: &AppState, truoc_ngay: f64) -> Result<u64, std::io::Error> {
    let Some(cutoff) = moc_cat_tu_ngay(truoc_ngay) else {
        return Ok(0_u64);
    };
    let mut guard = state.xac_thuc_web.khoa_nhat_ky();
    let mut da_xoa = 0_u64;
    let ds = cac_duong_nhat_ky(&state.cau_hinh.data_dir);

    for (idx, (p, _)) in ds.into_iter().enumerate() {
        let Some(tep) = mo_tep_thuong_doc(&p) else {
            continue;
        };
        let mut reader = BufReader::new(tep);
        let mut dong_goc: Vec<Vec<u8>> = Vec::new();
        loop {
            let mut buf = Vec::new();
            match reader.read_until(b'\n', &mut buf) {
                Ok(0) => break,
                Ok(_) => dong_goc.push(buf),
                Err(e) => return Err(e),
            }
        }
        let so_dong_goc = dong_goc.len();
        let mut giu: Vec<u8> = Vec::new();
        let mut so_dong_giu = 0_usize;
        let mut xoa_tep = 0_u64;

        for raw in dong_goc {
            if raw.trim_ascii().is_empty() {
                continue;
            }
            let xoa_dong = parse_ban_ghi(&raw)
                .and_then(|rec| moc_ban_ghi(&rec))
                .is_some_and(|moc| moc < cutoff);
            if xoa_dong {
                xoa_tep = xoa_tep.saturating_add(1_u64);
            } else {
                giu.extend_from_slice(&raw);
                so_dong_giu += 1;
            }
        }

        if so_dong_giu == so_dong_goc {
            continue;
        }
        if giu.is_empty() && idx > 0 {
            xoa_tep_neu_co(&p)?;
        } else {
            ghi_nguyen_tu_quyen(&p, &giu, 0o600)?;
        }
        da_xoa = da_xoa.saturating_add(xoa_tep);
    }

    guard.dat_lai_cache();
    drop(guard);
    Ok(da_xoa)
}

async fn xem_nhat_ky(State(state): State<AppState>, req: Request) -> Response {
    if let Err(e) = can_quan_tri(&state, &req) {
        return loi_no_store(e);
    }
    let params = doc_query_params(req.uri().query());
    let kenh_loc = query_get_trimmed(&params, "kenh");
    let muc_loc = query_get_trimmed(&params, "muc");
    let q_loc = query_get_trimmed(&params, "q").map(|s| s.to_lowercase());
    let truoc_moc = match query_get_trimmed(&params, "truoc") {
        None => None,
        Some(t) => match parse_iso_utc_micros(&t) {
            Some(m) => Some(m),
            None => {
                return loi_no_store(LoiApi::new(
                    400_u16,
                    "Tham số «truoc» phải là thời điểm ISO 8601 — lấy nguyên `luc` của dòng cuối trang trước",
                    Some("invalid_request_error"),
                    Some("invalid_request"),
                ));
            }
        },
    };
    let gioi_han = match query_get(&params, "gioi_han") {
        None | Some("") => GIOI_HAN_MAC_DINH,
        Some(s) => match s.trim().parse::<isize>() {
            Ok(n) if n <= 0 => 1_usize,
            Ok(n) => usize::try_from(n).unwrap_or(GIOI_HAN_TOI_DA).min(GIOI_HAN_TOI_DA),
            Err(_) => {
                return loi_no_store(LoiApi::new(
                    400_u16,
                    "Tham số «gioi_han» phải là số nguyên",
                    Some("invalid_request_error"),
                    Some("invalid_request"),
                ));
            }
        },
    };

    let state_bg = state.clone();
    let kq = tokio::task::spawn_blocking(move || {
        doc_nhat_ky_blocking(
            &state_bg,
            kenh_loc.as_deref(),
            muc_loc.as_deref(),
            q_loc.as_deref(),
            truoc_moc,
            gioi_han,
        )
    })
    .await;

    match kq {
        Ok(ds) => json_no_store(Value::Array(ds)),
        Err(_) => loi_no_store(LoiApi::new(
            500_u16,
            "Không đọc được nhật ký hệ thống",
            Some("server_error"),
            Some("internal_error"),
        )),
    }
}

async fn cac_kenh_nhat_ky(State(state): State<AppState>, req: Request) -> Response {
    if let Err(e) = can_quan_tri(&state, &req) {
        return loi_no_store(e);
    }
    let state_bg = state.clone();
    let kq = tokio::task::spawn_blocking(move || danh_sach_kenh_blocking(&state_bg)).await;
    match kq {
        Ok(ds) => json_no_store(Value::Array(ds)),
        Err(_) => loi_no_store(LoiApi::new(
            500_u16,
            "Không đọc được danh sách kênh nhật ký",
            Some("server_error"),
            Some("internal_error"),
        )),
    }
}

async fn kiem_tra_chuoi_nhat_ky(State(state): State<AppState>, req: Request) -> Response {
    if let Err(e) = can_quan_tri(&state, &req) {
        return loi_no_store(e);
    }
    let state_bg = state.clone();
    let kq = tokio::task::spawn_blocking(move || kiem_tra_chuoi_blocking(&state_bg)).await;
    match kq {
        Ok(val) => json_no_store(val),
        Err(_) => loi_no_store(LoiApi::new(
            500_u16,
            "Không kiểm tra được chuỗi băm nhật ký",
            Some("server_error"),
            Some("internal_error"),
        )),
    }
}

async fn xoa_nhat_ky(State(state): State<AppState>, req: Request) -> Response {
    let (nguoi_goi, _phien) = match nguoi_goi_quan_tri(&state, &req) {
        Ok(v) => v,
        Err(e) => return loi_no_store(e),
    };
    let ip_str = ip_khach(&state, &req).ip.map(|ip| ip.to_string());
    let params = doc_query_params(req.uri().query());

    let Some(truoc_ngay_tho) = query_get_trimmed(&params, "truoc_ngay") else {
        return loi_no_store(LoiApi::new(
            400_u16,
            "Thiếu tham số «truoc_ngay» (số ngày)",
            Some("invalid_request_error"),
            Some("invalid_request"),
        ));
    };
    let Ok(truoc_ngay) = truoc_ngay_tho.parse::<f64>() else {
        return loi_no_store(LoiApi::new(
            400_u16,
            "Tham số «truoc_ngay» phải là số",
            Some("invalid_request_error"),
            Some("invalid_request"),
        ));
    };
    let nguong_min = env_f64_khong_am("WEB2API_NHAT_KY_XOA_TOI_THIEU_NGAY", 1.0);
    if !(truoc_ngay.is_finite() && truoc_ngay >= nguong_min && truoc_ngay <= TRAN_TRUOC_NGAY) {
        let ghi_chu = if truoc_ngay.is_finite() && truoc_ngay < nguong_min {
            format!(" (ngưỡng tối thiểu {nguong_min} ngày để chống xoá lén nhật ký)")
        } else {
            String::new()
        };
        return loi_no_store(LoiApi::new(
            400_u16,
            format!("Tham số «truoc_ngay» phải trong khoảng {nguong_min}…{TRAN_TRUOC_NGAY}{ghi_chu}"),
            Some("invalid_request_error"),
            Some("invalid_request"),
        ));
    }

    let state_bg = state.clone();
    let kq = tokio::task::spawn_blocking(move || xoa_cu_blocking(&state_bg, truoc_ngay)).await;
    let da_xoa = match kq {
        Ok(Ok(n)) => n,
        Ok(Err(_)) | Err(_) => {
            return loi_no_store(LoiApi::new(
                500_u16,
                "Không xoá được nhật ký cũ",
                Some("server_error"),
                Some("internal_error"),
            ));
        }
    };

    let mut them = BTreeMap::new();
    them.insert("da_xoa".to_string(), json!(da_xoa));
    them.insert("nguoi_goi".to_string(), Value::String(nguoi_goi.clone()));
    them.insert("nguoi_thuc_hien".to_string(), Value::String(nguoi_goi));
    if let Some(ip) = ip_str {
        them.insert("ip".to_string(), Value::String(ip));
    }
    them.insert("truoc_ngay".to_string(), json!(truoc_ngay));
    state.xac_thuc_web.ghi_nhat_ky(
        &state,
        "quan_tri",
        "canh_bao",
        &format!("Xoá nhật ký kiểm toán cũ hơn {truoc_ngay} ngày: đã xoá {da_xoa} dòng"),
        them,
    );

    json_no_store(json!({
        "ok": true,
        "da_xoa": da_xoa,
    }))
}

#[cfg(test)]
mod kiem {
    use super::*;

    #[test]
    fn bam_ban_ghi_co_so_le_17_chu_so_khong_bi_bao_sai_oan() {
        // Hai số có thật trong nhật ký; đọc không chính xác thì in lại thành số khác.
        for so in ["7.1265532050000004", "3.8922936889999997"] {
            let dong = format!(r#"{{"kenh":"combo","them":{{"giay":{so}}}}}"#);
            let rec: serde_json::Map<String, Value> = serde_json::from_str(&dong).unwrap();
            assert_eq!(tinh_bam_khong_bam("GOC", &rec), Some(sha256_hex(format!("GOC{dong}").as_bytes())));
        }
    }
}
