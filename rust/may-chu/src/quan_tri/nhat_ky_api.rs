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

fn cac_duong_nhat_ky(data_dir: &Path) -> std::io::Result<Vec<(PathBuf, String)>> {
    let mut out = Vec::with_capacity(SO_TEP_XOAY);
    for idx in 0..SO_TEP_XOAY {
        let chi_so = (idx > 0).then_some(idx);
        let ten = match chi_so {
            None => "nhat_ky.jsonl".to_string(),
            Some(i) => format!("nhat_ky.{i}.jsonl"),
        };
        let p = duong_nhat_ky(data_dir, chi_so).map_err(std::io::Error::other)?;
        out.push((p, ten));
    }
    Ok(out)
}

fn mo_tep_thuong_doc(p: &Path) -> std::io::Result<Option<File>> {
    let meta = match fs::symlink_metadata(p) {
        Ok(meta) => meta,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e),
    };
    if meta.file_type().is_symlink() || !meta.is_file() {
        return Err(std::io::Error::other("Nhật ký không phải tệp thường"));
    }
    let tep = OpenOptions::new().read(true).open(p)?;
    let meta_mo = tep.metadata()?;
    if !meta_mo.is_file() {
        return Err(std::io::Error::other("Nhật ký không phải tệp thường"));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if meta.dev() != meta_mo.dev() || meta.ino() != meta_mo.ino() {
            return Err(std::io::Error::other("Tệp nhật ký đã thay đổi"));
        }
    }
    Ok(Some(tep))
}

/// Mở toàn bộ tệp nhật ký (mới → cũ) trong khi giữ khoá `nhat_ky` để tạo ảnh chụp nhất quán.
fn mo_anh_chup(state: &AppState) -> std::io::Result<Vec<(File, String)>> {
    let _guard = state.xac_thuc_web.khoa_nhat_ky();
    let mut out = Vec::new();
    for (p, ten) in cac_duong_nhat_ky(&state.cau_hinh.data_dir)? {
        if let Some(tep) = mo_tep_thuong_doc(&p)? {
            out.push((tep, ten));
        }
    }
    Ok(out)
}

/// Đọc từng dòng từ cuối tệp lên đầu; dừng ngay khi hàm `xu_ly` trả về `false`.
fn quet_dong_nguoc<F>(tep: &mut File, mut xu_ly: F) -> std::io::Result<()>
where
    F: FnMut(&[u8]) -> bool,
{
    let mut vi_tri = tep.seek(SeekFrom::End(0))?;
    let mut du: Vec<u8> = Vec::new();
    while vi_tri > 0_u64 {
        let doc_u64 = vi_tri.min(KHOI_DOC_NGUOC);
        let doc_len = usize::try_from(doc_u64).unwrap_or(65_536);
        vi_tri -= doc_u64;
        tep.seek(SeekFrom::Start(vi_tri))?;
        let mut buf = vec![0_u8; doc_len];
        tep.read_exact(&mut buf)?;
        buf.extend_from_slice(&du);
        let mut phan = buf.split(|&b| b == b'\n');
        let dau = phan.next().unwrap_or(&[]).to_vec();
        let cac_dong: Vec<&[u8]> = phan.collect();
        for raw in cac_dong.into_iter().rev() {
            if !raw.trim_ascii().is_empty() && !xu_ly(raw) {
                return Ok(());
            }
        }
        du = dau;
    }
    if !du.trim_ascii().is_empty() {
        let _ = xu_ly(&du);
    }
    Ok(())
}

fn parse_ban_ghi(raw: &[u8]) -> Option<serde_json::Map<String, Value>> {
    let val: Value = serde_json::from_slice(raw.trim_ascii()).ok()?;
    match val {
        Value::Object(map) => Some(map),
        _ => None,
    }
}

struct ConTroNhatKy {
    moc: Option<(i64, u32)>,
    bam: String,
    lan: usize,
    // Mốc ISO ban đầu của trang đầu, mang theo để trang sau lọc như trang đầu.
    tran: Option<(i64, u32)>,
}

fn doc_con_tro(s: &str) -> Option<ConTroNhatKy> {
    let phan: Vec<&str> = s.split('|').collect();
    if phan.len() != 3 && phan.len() != 4 {
        return None;
    }
    let lan = phan[2].parse::<usize>().ok()?;
    let bam = phan[1];
    if lan == 0 || bam.len() != 64 || !bam.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let moc = if phan[0] == "-" {
        None
    } else {
        Some(parse_iso_utc_micros(phan[0])?)
    };
    let tran = if phan.len() == 4 {
        let (giay, us) = phan[3].split_once('.')?;
        let tran = (giay.parse::<i64>().ok()?, us.parse::<u32>().ok()?);
        if tran.1 >= 1_000_000 {
            return None;
        }
        Some(tran)
    } else {
        None
    };
    Some(ConTroNhatKy {
        moc,
        bam: bam.to_ascii_lowercase(),
        lan,
        tran,
    })
}

pub(crate) fn doc_nhat_ky_blocking(
    state: &AppState,
    kenh_loc: Option<&str>,
    muc_loc: Option<&str>,
    q_loc: Option<&str>,
    truoc_moc: Option<(i64, u32)>,
    gioi_han: usize,
) -> Vec<Value> {
    // Đường nội bộ không có chỗ báo lỗi: tệp xoay không đọc được thì bỏ qua
    // tệp đó, vẫn trả bản ghi ở các tệp còn lại thay vì coi nhật ký là trống.
    // Các tuyến API vẫn dùng ảnh chụp chặt và trả lỗi như cũ.
    let tep_ds = {
        let _guard = state.xac_thuc_web.khoa_nhat_ky();
        cac_duong_nhat_ky(&state.cau_hinh.data_dir)
            .unwrap_or_default()
            .into_iter()
            .filter_map(|(p, ten)| {
                mo_tep_thuong_doc(&p)
                    .ok()
                    .flatten()
                    .map(|tep| (tep, ten))
            })
            .collect()
    };
    doc_trang_tu_tep(
        tep_ds,
        kenh_loc,
        muc_loc,
        q_loc,
        truoc_moc,
        None,
        gioi_han,
        true,
    )
    .map(|(ds, _)| ds)
    .unwrap_or_default()
}

fn doc_trang_nhat_ky(
    state: &AppState,
    kenh_loc: Option<&str>,
    muc_loc: Option<&str>,
    q_loc: Option<&str>,
    truoc_moc: Option<(i64, u32)>,
    con_tro: Option<ConTroNhatKy>,
    gioi_han: usize,
) -> std::io::Result<(Vec<Value>, Option<String>)> {
    doc_trang_tu_tep(
        mo_anh_chup(state)?,
        kenh_loc,
        muc_loc,
        q_loc,
        truoc_moc,
        con_tro,
        gioi_han,
        false,
    )
}

fn doc_trang_tu_tep(
    tep_ds: Vec<(File, String)>,
    kenh_loc: Option<&str>,
    muc_loc: Option<&str>,
    q_loc: Option<&str>,
    truoc_moc: Option<(i64, u32)>,
    con_tro: Option<ConTroNhatKy>,
    gioi_han: usize,
    giu_phan_doc_duoc: bool,
) -> std::io::Result<(Vec<Value>, Option<String>)> {
    let tran_hieu_luc = truoc_moc.or_else(|| con_tro.as_ref().and_then(|c| c.tran));
    let mut ket_qua = Vec::new();
    let mut trang_sau = None;
    let mut qua_moc = con_tro.is_none();
    let mut so_lan = BTreeMap::<String, usize>::new();
    for (mut tep, _) in tep_ds {
        let mut du = false;
        let ket_quet = quet_dong_nguoc(&mut tep, |raw| {
            let Some(rec) = parse_ban_ghi(raw) else {
                return true;
            };
            // Phân biệt cả những dòng cũ giống hệt nhau, chưa có băm chuỗi.
            let bam = sha256_hex(raw.trim_ascii());
            let lan = so_lan.entry(bam.clone()).or_default();
            *lan += 1;
            if !qua_moc {
                qua_moc = con_tro.as_ref().is_some_and(|c| {
                    c.bam == bam && c.lan == *lan && c.moc.is_none_or(|m| moc_ban_ghi(&rec) == Some(m))
                });
                return true;
            }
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
            if let Some(tran) = tran_hieu_luc {
                let Some(moc) = moc_ban_ghi(&rec) else {
                    return true;
                };
                if moc >= tran {
                    return true;
                }
            }
            ket_qua.push(Value::Object(rec));
            if ket_qua.len() >= gioi_han {
                let luc = ket_qua.last()
                    .and_then(|v| v["luc"].as_str())
                    .map(str::trim)
                    .filter(|s| parse_iso_utc_micros(s).is_some())
                    .unwrap_or("-");
                trang_sau = Some(match tran_hieu_luc {
                    Some((giay, us)) => format!("{luc}|{bam}|{lan}|{giay}.{us:06}"),
                    None => format!("{luc}|{bam}|{lan}"),
                });
                du = true;
                return false;
            }
            true
        });
        if let Err(e) = ket_quet
            && !giu_phan_doc_duoc
        {
            return Err(e);
        }
        if du {
            break;
        }
    }
    Ok((ket_qua, trang_sau))
}

fn danh_sach_kenh_blocking(state: &AppState) -> std::io::Result<Vec<Value>> {
    let mut thong_ke: BTreeMap<String, (u64, String)> = BTreeMap::new();
    for (tep, _) in mo_anh_chup(state)? {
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
                    // So mốc thời gian thật, không so từ điển: «Z» lớn hơn «.» nên chuỗi không có phần lẻ bị coi là mới hơn.
                    let moi_hon = match (parse_iso_utc_micros(luc), parse_iso_utc_micros(&entry.1)) {
                        (Some(a), Some(b)) => a > b,
                        (Some(_), None) => true,
                        _ => false,
                    };
                    if moi_hon {
                        entry.1 = luc.to_string();
                    }
                }
                Err(e) => return Err(e),
            }
        }
    }
    Ok(thong_ke
        .into_iter()
        .map(|(kenh, (so_dong, lan_cuoi))| {
            json!({
                "kenh": kenh,
                "so_dong": so_dong,
                "lan_cuoi": lan_cuoi,
            })
        })
        .collect())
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

fn kiem_tra_chuoi_blocking(state: &AppState) -> std::io::Result<Value> {
    kiem_tra_anh_chup(mo_anh_chup(state)?)
}

fn kiem_tra_anh_chup(tep_ds: Vec<(File, String)>) -> std::io::Result<Value> {
    let mut loi: Vec<Value> = Vec::new();
    let mut so_loi = 0_u64;
    let mut so_ban_ghi = 0_u64;
    let mut so_ban_ghi_cu = 0_u64;
    let mut neo_dau: Option<String> = None;
    let mut dau_cuoi: Option<String> = None;
    let mut bam_truoc: Option<String> = None;
    let mut trong_chuoi = false;
    let mut vi_tri = 0_u64;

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
                        so_loi = so_loi.saturating_add(1_u64);
                        if loi.len() < TRAN_LOI_CHUOI {
                            loi.push(json!({
                                "vi_tri": vi_tri,
                                "tep": ten_tep,
                                "dong": dong,
                                "ly_do": "ban_ghi_hong",
                                "luc": null,
                            }));
                        }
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
                Err(e) => return Err(e),
            }
        }
    }

    Ok(json!({
        "ok": so_loi == 0_u64,
        "so_ban_ghi": so_ban_ghi,
        "so_ban_ghi_cu": so_ban_ghi_cu,
        "neo_dau": neo_dau,
        "dau_cuoi": dau_cuoi,
        "loi": loi,
        "so_loi": so_loi,
    }))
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

#[derive(Default)]
struct KetQuaXoa {
    da_xoa: u64,
    giu_qua_tuoi: u64,
    mot_phan: bool,
}

fn xoa_cu_blocking(state: &AppState, truoc_ngay: f64) -> std::io::Result<KetQuaXoa> {
    let mut kq = KetQuaXoa::default();
    let Some(cutoff) = moc_cat_tu_ngay(truoc_ngay) else {
        return Ok(kq);
    };
    let mut guard = state.xac_thuc_web.khoa_nhat_ky();
    let ds = cac_duong_nhat_ky(&state.cau_hinh.data_dir)?;
    let ket_qua = cat_dau_chuoi(ds, cutoff, &mut kq);
    guard.dat_lai_cache();
    if let Err(e) = ket_qua {
        if kq.da_xoa == 0 {
            return Err(e);
        }
        kq.mot_phan = true;
    }
    Ok(kq)
}

fn cat_dau_chuoi(
    ds: Vec<(PathBuf, String)>,
    cutoff: (i64, u32),
    kq: &mut KetQuaXoa,
) -> std::io::Result<()> {
    let mut dang_cat = true;
    // Đi theo thứ tự ghi; sau dòng đầu tiên cần giữ thì không cắt tiếp.
    for (idx, (p, _)) in ds.into_iter().enumerate().rev() {
        let Some(tep) = mo_tep_thuong_doc(&p)? else {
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
        let mut giu: Vec<u8> = Vec::new();
        let mut xoa_tep = 0_u64;

        for raw in dong_goc {
            if raw.trim_ascii().is_empty() {
                continue;
            }
            let qua_tuoi = parse_ban_ghi(&raw)
                .and_then(|rec| moc_ban_ghi(&rec))
                .is_some_and(|moc| moc < cutoff);
            if dang_cat && qua_tuoi {
                xoa_tep = xoa_tep.saturating_add(1_u64);
            } else {
                dang_cat = false;
                if qua_tuoi {
                    kq.giu_qua_tuoi = kq.giu_qua_tuoi.saturating_add(1_u64);
                }
                giu.extend_from_slice(&raw);
            }
        }

        if xoa_tep == 0 {
            continue;
        }
        if giu.is_empty() && idx > 0 {
            xoa_tep_neu_co(&p)?;
        } else {
            ghi_nguyen_tu_quyen(&p, &giu, 0o600)?;
        }
        kq.da_xoa = kq.da_xoa.saturating_add(xoa_tep);
    }
    Ok(())
}

async fn xem_nhat_ky(State(state): State<AppState>, req: Request) -> Response {
    if let Err(e) = can_quan_tri(&state, &req) {
        return loi_no_store(e);
    }
    let params = doc_query_params(req.uri().query());
    let kenh_loc = query_get_trimmed(&params, "kenh");
    let muc_loc = query_get_trimmed(&params, "muc");
    let q_loc = query_get_trimmed(&params, "q").map(|s| s.to_lowercase());
    // Lật trang bằng X-Nhat-Ky-Truoc; thời điểm ISO riêng chỉ dùng để lọc.
    let (truoc_moc, con_tro) = match query_get_trimmed(&params, "truoc") {
        None => (None, None),
        Some(t) => {
            if let Some(c) = doc_con_tro(&t) {
                (None, Some(c))
            } else if let Some(m) = parse_iso_utc_micros(&t) {
                (Some(m), None)
            } else {
                return loi_no_store(LoiApi::new(
                    400_u16,
                    "Tham số «truoc» phải là thời điểm ISO 8601 hoặc con trỏ X-Nhat-Ky-Truoc của trang trước",
                    Some("invalid_request_error"),
                    Some("invalid_request"),
                ));
            }
        }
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
        doc_trang_nhat_ky(
            &state_bg,
            kenh_loc.as_deref(),
            muc_loc.as_deref(),
            q_loc.as_deref(),
            truoc_moc,
            con_tro,
            gioi_han,
        )
    })
    .await;

    match kq {
        Ok(Ok((ds, trang_sau))) => {
            let mut phan_hoi = json_no_store(Value::Array(ds));
            if let Some(s) = trang_sau
                && let Ok(gia_tri) = axum::http::HeaderValue::from_str(&s)
            {
                phan_hoi.headers_mut().insert("x-nhat-ky-truoc", gia_tri);
            }
            phan_hoi
        }
        Ok(Err(_)) | Err(_) => loi_no_store(LoiApi::new(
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
        Ok(Ok(ds)) => json_no_store(Value::Array(ds)),
        Ok(Err(_)) | Err(_) => loi_no_store(LoiApi::new(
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
        Ok(Ok(val)) => json_no_store(val),
        Ok(Err(_)) | Err(_) => loi_no_store(LoiApi::new(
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
    let KetQuaXoa { da_xoa, giu_qua_tuoi, mot_phan } = match kq {
        Ok(Ok(kq)) => kq,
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
    let mut ket_qua = json!({"ok": !mot_phan, "da_xoa": da_xoa});
    let mut tom_tat = format!("Xoá nhật ký kiểm toán cũ hơn {truoc_ngay} ngày: đã xoá {da_xoa} dòng");
    if mot_phan {
        them.insert("mot_phan".to_string(), json!(true));
        ket_qua["mot_phan"] = json!(true);
        tom_tat.push_str("; chỉ xoá được một phần");
    }
    if giu_qua_tuoi > 0 {
        them.insert("giu_qua_tuoi".to_string(), json!(giu_qua_tuoi));
        ket_qua["giu_qua_tuoi"] = json!(giu_qua_tuoi);
        tom_tat.push_str(&format!("; giữ {giu_qua_tuoi} dòng quá tuổi để tránh đứt chuỗi"));
    }
    state.xac_thuc_web.ghi_nhat_ky(
        &state,
        "quan_tri",
        "canh_bao",
        &tom_tat,
        them,
    );

    if mot_phan {
        ket_qua["error"] = json!({
            "message": "Không xoá được nhật ký cũ",
            "type": "server_error",
            "code": "internal_error",
            "param": null,
        });
        let mut phan_hoi = json_no_store(ket_qua);
        *phan_hoi.status_mut() = axum::http::StatusCode::INTERNAL_SERVER_ERROR;
        return phan_hoi;
    }
    json_no_store(ket_qua)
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

    struct ThuMucTam(PathBuf);

    impl Drop for ThuMucTam {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn nhat_ky_thu() -> (ThuMucTam, AppState, PathBuf) {
        use std::sync::atomic::{AtomicU64, Ordering};

        static DEM: AtomicU64 = AtomicU64::new(0);
        let so = DEM.fetch_add(1, Ordering::Relaxed);
        let tam = ThuMucTam(std::env::temp_dir().join(format!(
            "w2a-nhat-ky-thu-{}-{so}", std::process::id()
        )));
        let _ = fs::remove_dir_all(&tam.0);
        let thu_muc = tam.0.join("nhat_ky");
        fs::create_dir_all(&thu_muc).unwrap();
        let cau_hinh = crate::cau_hinh::CauHinh::tu_tra_cuu(|ten| {
            (ten == "WEB2API_DATA").then(|| tam.0.to_string_lossy().into_owned())
        });
        let state = AppState::moi(cau_hinh).unwrap();
        (tam, state, thu_muc)
    }

    #[tokio::test]
    async fn tep_cu_khong_doc_duoc_khong_bi_coi_la_thieu() {
        let (_tam, state, thu_muc) = nhat_ky_thu();
        let p = thu_muc.join("nhat_ky.1.jsonl");
        fs::create_dir(&p).unwrap();

        assert!(doc_trang_nhat_ky(&state, None, None, None, None, None, 10).is_err());
        assert!(danh_sach_kenh_blocking(&state).is_err());
        assert!(kiem_tra_chuoi_blocking(&state).is_err());
        assert!(xoa_cu_blocking(&state, 1.0).is_err());

        fs::remove_dir(p).unwrap();
        assert!(kiem_tra_chuoi_blocking(&state).is_ok());
    }

    #[tokio::test]
    async fn lan_cuoi_cua_kenh_so_theo_moc_thoi_gian_khong_so_chuoi() {
        let (_tam, state, thu_muc) = nhat_ky_thu();
        fs::write(
            thu_muc.join("nhat_ky.jsonl"),
            "{\"kenh\":\"thu\",\"luc\":\"2024-01-01T00:00:00.500Z\"}\n{\"kenh\":\"thu\",\"luc\":\"2024-01-01T00:00:00Z\"}\n",
        ).unwrap();
        let ds = danh_sach_kenh_blocking(&state).unwrap();
        assert_eq!(ds.len(), 1);
        assert_eq!(ds[0]["so_dong"], 2);
        assert_eq!(ds[0]["lan_cuoi"], "2024-01-01T00:00:00.500Z");
    }

    #[tokio::test]
    async fn doc_noi_bo_van_tra_ban_ghi_o_tep_doc_duoc() {
        let (_tam, state, thu_muc) = nhat_ky_thu();
        fs::write(
            thu_muc.join("nhat_ky.jsonl"),
            "{\"luc\":\"2024-01-01T00:00:00Z\",\"so\":1}\n",
        ).unwrap();
        fs::create_dir(thu_muc.join("nhat_ky.1.jsonl")).unwrap();

        // Tuyến API vẫn báo lỗi, nhưng đường nội bộ không được trả rỗng
        // như thể nhật ký trống khi tệp hiện tại vẫn đọc được.
        assert!(doc_trang_nhat_ky(&state, None, None, None, None, None, 10).is_err());
        let ds = doc_nhat_ky_blocking(&state, None, None, None, None, 10);
        assert_eq!(ds.len(), 1);
        assert_eq!(ds[0]["so"], 1);
    }

    #[tokio::test]
    async fn kiem_tra_bao_dung_dong_cuoi_ghi_do() {
        let (_tam, state, thu_muc) = nhat_ky_thu();
        fs::write(
            thu_muc.join("nhat_ky.jsonl"),
            "{\"kenh\":\"thu\"}\n \n{\"kenh\":",
        ).unwrap();

        let kq = kiem_tra_chuoi_blocking(&state).unwrap();
        assert_eq!(kq["ok"], false);
        assert_eq!(kq["so_loi"], 1);
        assert_eq!(kq["loi"][0]["tep"], "nhat_ky.jsonl");
        assert_eq!(kq["loi"][0]["dong"], 3);
        assert_eq!(kq["loi"][0]["ly_do"], "ban_ghi_hong");
    }

    #[tokio::test]
    async fn loi_doc_khong_phai_cuoi_tep() {
        let (_tam, _state, thu_muc) = nhat_ky_thu();
        let p = thu_muc.join("nhat_ky.jsonl");
        fs::write(&p, "{\"kenh\":\"thu\"}\n").unwrap();

        // Tệp chỉ mở để ghi gây lỗi đọc mà không cần ổ hỏng.
        let mut tep = OpenOptions::new().write(true).open(&p).unwrap();
        assert!(quet_dong_nguoc(&mut tep, |_| true).is_err());
        let ds = vec![(tep, "nhat_ky.jsonl".to_string())];
        assert!(kiem_tra_anh_chup(ds).is_err());
    }

    #[tokio::test]
    async fn lat_trang_khong_mat_dong_trung_luc_qua_hai_tep() {
        let (_tam, state, thu_muc) = nhat_ky_thu();
        let luc = "2024-01-01T00:00:00Z";
        let dong = |so| json!({"luc": luc, "kenh": "thu", "so": so}).to_string();
        fs::write(
            thu_muc.join("nhat_ky.1.jsonl"),
            format!("{}\n{}\n", dong(1), dong(2)),
        ).unwrap();
        fs::write(thu_muc.join("nhat_ky.jsonl"), format!("{}\n", dong(3))).unwrap();

        let mut con_tro = None;
        for so in [3, 2, 1] {
            let (ds, sau) = doc_trang_nhat_ky(
                &state, Some("thu"), None, None, None, con_tro, 1,
            ).unwrap();
            assert_eq!(ds.len(), 1);
            assert_eq!(ds[0]["so"], so);
            con_tro = Some(doc_con_tro(&sau.unwrap()).unwrap());
        }
        let (ds, _) = doc_trang_nhat_ky(
            &state, Some("thu"), None, None, None, con_tro, 1,
        ).unwrap();
        assert!(ds.is_empty());
    }

    #[tokio::test]
    async fn lat_trang_giu_moc_iso_ban_dau() {
        let (_tam, state, thu_muc) = nhat_ky_thu();
        // Thứ tự ghi: dòng đủ cũ, dòng không có luc, dòng mới hơn mốc
        // (đồng hồ lùi sau đó), rồi dòng chốt của trang đầu.
        let dong = [
            json!({"luc": "2023-01-01T00:00:00Z", "so": 1}).to_string(),
            json!({"so": 2}).to_string(),
            json!({"luc": "2025-01-01T00:00:00Z", "so": 3}).to_string(),
            json!({"luc": "2024-01-01T00:00:00Z", "so": 4}).to_string(),
        ];
        fs::write(thu_muc.join("nhat_ky.jsonl"), format!("{}\n", dong.join("\n"))).unwrap();
        let tran = parse_iso_utc_micros("2024-06-01T00:00:00Z");

        let (ds, sau) = doc_trang_nhat_ky(&state, None, None, None, tran, None, 1).unwrap();
        assert_eq!(ds.len(), 1);
        assert_eq!(ds[0]["so"], 4);
        let con_tro = doc_con_tro(&sau.unwrap()).unwrap();
        assert_eq!(con_tro.tran, tran);

        // Trang sau vẫn phải loại dòng không có luc và dòng mới hơn mốc.
        let (ds, sau) = doc_trang_nhat_ky(&state, None, None, None, None, Some(con_tro), 1).unwrap();
        assert_eq!(ds.len(), 1);
        assert_eq!(ds[0]["so"], 1);
        let con_tro = doc_con_tro(&sau.unwrap()).unwrap();
        let (ds, _) = doc_trang_nhat_ky(&state, None, None, None, None, Some(con_tro), 1).unwrap();
        assert!(ds.is_empty());
    }

    #[tokio::test]
    async fn xoa_loi_o_tep_sau_bao_so_dong_da_xoa() {
        let (_tam, state, thu_muc) = nhat_ky_thu();
        let cu = thu_muc.join("nhat_ky.2.jsonl");
        fs::write(&cu, "{\"luc\":\"2000-01-01T00:00:00Z\"}\n").unwrap();
        fs::create_dir(thu_muc.join("nhat_ky.1.jsonl")).unwrap();

        let kq = xoa_cu_blocking(&state, 1.0).unwrap();
        assert!(kq.mot_phan);
        assert_eq!(kq.da_xoa, 1);
        assert!(!cu.exists());
    }

    #[tokio::test]
    async fn dong_ho_lui_chi_xoa_phan_dau_lien_tuc() {
        let (_tam, state, thu_muc) = nhat_ky_thu();
        let mut truoc = "GOC".to_string();
        let mut dong = Vec::new();
        for luc in [
            "2000-01-01T00:00:00Z",
            "2099-01-01T00:00:00Z",
            "2000-01-02T00:00:00Z",
            "2099-01-02T00:00:00Z",
        ] {
            let mut rec = json!({"luc": luc, "truoc": truoc});
            let bam = tinh_bam_khong_bam(&truoc, rec.as_object().unwrap()).unwrap();
            rec["bam"] = json!(bam);
            truoc = bam;
            dong.push(rec.to_string());
        }
        fs::write(
            thu_muc.join("nhat_ky.1.jsonl"),
            format!("{}\n{}\n", dong[0], dong[1]),
        ).unwrap();
        fs::write(
            thu_muc.join("nhat_ky.jsonl"),
            format!("{}\n{}\n", dong[2], dong[3]),
        ).unwrap();

        assert_eq!(kiem_tra_chuoi_blocking(&state).unwrap()["ok"], true);
        let kq = xoa_cu_blocking(&state, 1.0).unwrap();
        assert_eq!(kq.da_xoa, 1);
        assert_eq!(kq.giu_qua_tuoi, 1);
        assert!(!kq.mot_phan);
        let chuoi = kiem_tra_chuoi_blocking(&state).unwrap();
        assert_eq!(chuoi["ok"], true);
        assert_eq!(chuoi["so_ban_ghi"], 3);
    }
}
