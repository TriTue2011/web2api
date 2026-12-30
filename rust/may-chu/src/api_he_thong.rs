//! Tuyến thông tin máy chủ (`GET /api/he-thong`) và đo tài nguyên theo yêu cầu
//! (`POST /api/he-thong/do-tai-nguyen`).
//!
//! Tuân thủ `#![forbid(unsafe_code)]`: không gọi `libc::statvfs` hay `libc::sysconf`;
//! đọc dung lượng đĩa qua `df -B1 -P -- <thu_muc>` và GPU qua `nvidia-smi` với hạn 5 giây.

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::fs;
use std::io::{ErrorKind, Read};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use axum::Router;
use axum::extract::{Request, State};
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode, header};
use axum::response::{IntoResponse, Json, Response};
use axum::routing::any;
use serde_json::{Map, Value, json};

use crate::AppState;
use crate::cau_hinh::CauHinh;
use crate::crypto::sha256_hex;
use crate::kho::duong_an_toan_trong_goc;
use crate::kho_module::{doc_tu_xa_json, quet_catalog};
use crate::loi::LoiApi;
use crate::thoi_gian::{ghi_iso_utc_secs, unix_now_secs};
use crate::xac_thuc_web::can_quan_tri;

const MB: f64 = 1024.0 * 1024.0;
const HAN_LENH_NGOAI: Duration = Duration::from_secs(5);
const TRAN_LENH_OUT: u64 = 256 * 1024;
const HAN_CHO_DOC_PIPE: Duration = Duration::from_millis(250);
const GIAN_CACH_DO: Duration = Duration::from_secs(1);
const CLK_TCK_MAC_DINH: f64 = 100.0;
const GOC_CGROUP: &str = "/sys/fs/cgroup";
const MEMINFO: &str = "/proc/meminfo";
const PROC_SELF_STATUS: &str = "/proc/self/status";
const PROC_SELF_STAT: &str = "/proc/self/stat";
const LOI_DO_QUA_DAY: &str = "Đo quá dày: mỗi người dùng chỉ được đo 1 lần/giây.";

#[derive(Default)]
struct TrangThaiNguoiDung {
    dang_do: bool,
    xong_cuoi: Option<Instant>,
}

/// Trạng thái chống đo chồng và giới hạn 1 lần/giây sau khi đo xong theo từng người gọi.
#[derive(Default)]
pub struct TrangThaiDoTaiNguyen {
    nguoi_dung: Mutex<HashMap<String, TrangThaiNguoiDung>>,
}

struct GiuLuotDo<'a> {
    trang_thai: &'a TrangThaiDoTaiNguyen,
    khoa: String,
}

impl Drop for GiuLuotDo<'_> {
    fn drop(&mut self) {
        let mut map = self
            .trang_thai
            .nguoi_dung
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let muc = map.entry(self.khoa.clone()).or_default();
        muc.dang_do = false;
        muc.xong_cuoi = Some(Instant::now());
    }
}

impl TrangThaiDoTaiNguyen {
    fn thu_bat_dau(&self, khoa: String) -> Option<GiuLuotDo<'_>> {
        let now = Instant::now();
        let mut map = self
            .nguoi_dung
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if map.len() > 64 {
            map.retain(|_, v| {
                v.dang_do
                    || v.xong_cuoi
                        .is_some_and(|t| now.duration_since(t) < Duration::from_secs(60))
            });
        }
        let muc = map.entry(khoa.clone()).or_default();
        if muc.dang_do {
            return None;
        }
        if let Some(cuoi) = muc.xong_cuoi
            && now.duration_since(cuoi) < GIAN_CACH_DO
        {
            return None;
        }
        muc.dang_do = true;
        Some(GiuLuotDo {
            trang_thai: self,
            khoa,
        })
    }
}

/// Đăng ký các tuyến `/api/he-thong` và `/api/he-thong/do-tai-nguyen`.
pub fn tao_router() -> Router<AppState> {
    Router::new()
        .route("/api/he-thong", any(xu_ly_he_thong))
        .route("/api/he-thong/do-tai-nguyen", any(xu_ly_do_tai_nguyen))
}

fn gan_khong_luu(resp: &mut Response) {
    resp.headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
}

fn round1(x: f64) -> f64 {
    (x * 10.0).round() / 10.0
}

fn round2(x: f64) -> f64 {
    (x * 100.0).round() / 100.0
}

fn khoa_nguoi_goi(headers: &HeaderMap) -> String {
    if headers.contains_key(header::AUTHORIZATION) {
        return "bearer".to_string();
    }
    let mut co_host: Option<&str> = None;
    let mut trung_host = false;
    let mut co_thuong: Option<&str> = None;
    let mut trung_thuong = false;
    for raw in headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
    {
        for cap in raw.split(';') {
            let Some((ten, gia_tri)) = cap.trim().split_once('=') else {
                continue;
            };
            let ten = ten.trim();
            let gia_tri = gia_tri.trim();
            match ten {
                "__Host-w2a_phien" => {
                    if co_host.is_some() {
                        trung_host = true;
                    } else {
                        co_host = Some(gia_tri);
                    }
                }
                "w2a_phien" => {
                    if co_thuong.is_some() {
                        trung_thuong = true;
                    } else {
                        co_thuong = Some(gia_tri);
                    }
                }
                _ => {}
            }
        }
    }
    let chon = if co_host.is_some() {
        (!trung_host).then_some(co_host).flatten()
    } else if co_thuong.is_some() {
        (!trung_thuong).then_some(co_thuong).flatten()
    } else {
        return "quan_tri".to_string();
    };
    match chon {
        Some(v) if !v.is_empty() => format!("cookie:{}", sha256_hex(v.as_bytes())),
        _ => "cookie:chung".to_string(),
    }
}

// ───────────────────────── Chạy lệnh ngoài có hạn 5s ─────────────────────────

enum LenhLoi {
    KhongTimThay,
    QuaGio,
    Khac(String),
}

struct KetQuaLenh {
    thanh_cong: bool,
    stdout: String,
    stderr: String,
}

fn doc_pipe_gioi_han<R: Read>(reader: R, gioi_han: u64) -> Vec<u8> {
    let mut buf = Vec::new();
    let _ = reader.take(gioi_han).read_to_end(&mut buf);
    buf
}

fn thu_lay_ket_qua_luong(
    handle: Option<std::thread::JoinHandle<Vec<u8>>>,
    han_ket_thuc: Instant,
) -> Vec<u8> {
    let Some(h) = handle else {
        return Vec::new();
    };
    while !h.is_finished() && Instant::now() < han_ket_thuc {
        std::thread::sleep(Duration::from_millis(5));
    }
    if h.is_finished() {
        h.join().unwrap_or_default()
    } else {
        Vec::new()
    }
}

fn chay_lenh_co_han(cmd: &mut Command, han: Duration) -> Result<KetQuaLenh, LenhLoi> {
    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = cmd.spawn().map_err(|e| {
        if e.kind() == ErrorKind::NotFound {
            LenhLoi::KhongTimThay
        } else {
            LenhLoi::Khac(e.to_string())
        }
    })?;
    let out_handle = match child.stdout.take() {
        Some(out) => match std::thread::Builder::new()
            .spawn(move || doc_pipe_gioi_han(out, TRAN_LENH_OUT))
        {
            Ok(h) => Some(h),
            Err(e) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(LenhLoi::Khac(e.to_string()));
            }
        },
        None => None,
    };
    let err_handle = match child.stderr.take() {
        Some(err) => match std::thread::Builder::new()
            .spawn(move || doc_pipe_gioi_han(err, TRAN_LENH_OUT))
        {
            Ok(h) => Some(h),
            Err(e) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(LenhLoi::Khac(e.to_string()));
            }
        },
        None => None,
    };
    let bat_dau = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(st)) => break st,
            Ok(None) => {
                if bat_dau.elapsed() >= han {
                    let _ = child.kill();
                    let _ = child.wait();
                    drop(out_handle);
                    drop(err_handle);
                    return Err(LenhLoi::QuaGio);
                }
                std::thread::sleep(Duration::from_millis(25));
            }
            Err(e) => {
                let _ = child.kill();
                let _ = child.wait();
                drop(out_handle);
                drop(err_handle);
                return Err(LenhLoi::Khac(e.to_string()));
            }
        }
    };
    let han_doc = Instant::now() + HAN_CHO_DOC_PIPE;
    let stdout = thu_lay_ket_qua_luong(out_handle, han_doc);
    let stderr = thu_lay_ket_qua_luong(err_handle, han_doc);
    Ok(KetQuaLenh {
        thanh_cong: status.success(),
        stdout: String::from_utf8_lossy(&stdout).into_owned(),
        stderr: String::from_utf8_lossy(&stderr).into_owned(),
    })
}

// ───────────────────────── Đọc thông tin hệ thống ─────────────────────────

fn doc_so_u64_tep(p: &Path) -> Option<u64> {
    let noi_dung = fs::read_to_string(p).ok()?;
    let trimmed = noi_dung.trim();
    if trimmed.is_empty() || !trimmed.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    trimmed.parse::<u64>().ok()
}

fn parse_ram_may(noi_dung: &str) -> (Option<u64>, Option<u64>) {
    let mut tong = None;
    let mut trong = None;
    for dong in noi_dung.lines() {
        let Some((ten, gia_tri)) = dong.split_once(':') else {
            continue;
        };
        let Some(so_str) = gia_tri.split_whitespace().next() else {
            continue;
        };
        if !so_str.is_empty()
            && so_str.bytes().all(|b| b.is_ascii_digit())
            && let Ok(kb) = so_str.parse::<u64>()
        {
            let bytes = kb.saturating_mul(1024_u64);
            match ten.trim() {
                "MemTotal" => tong = Some(bytes),
                "MemAvailable" => trong = Some(bytes),
                _ => {}
            }
        }
    }
    (tong, trong)
}

fn doc_ram_may_theo_cau_hinh(cau_hinh: &CauHinh) -> (Option<u64>, Value) {
    if let Some(mb) = cau_hinh.may_ram_mb {
        let tong = mb.saturating_mul(1024_u64 * 1024_u64);
        return (
            Some(tong),
            json!({
                "tong": tong,
                "trong": Value::Null,
                "nguon": "khai_bao",
            }),
        );
    }
    let (tong, trong) = fs::read_to_string(MEMINFO)
        .ok()
        .map(|s| parse_ram_may(&s))
        .unwrap_or((None, None));
    (
        tong,
        json!({
            "tong": tong,
            "trong": trong,
            "nguon": "doc_tu_proc",
        }),
    )
}

fn doc_ram_container(cgroup: &Path) -> Value {
    json!({
        "gioi_han": doc_so_u64_tep(&cgroup.join("memory.max")),
        "dang_dung": doc_so_u64_tep(&cgroup.join("memory.current")),
    })
}

fn doc_cpu_container(cgroup: &Path) -> Option<f64> {
    let noi_dung = fs::read_to_string(cgroup.join("cpu.max")).ok()?;
    let mut phan = noi_dung.split_whitespace();
    let quota_s = phan.next()?;
    let period_s = phan.next()?;
    if phan.next().is_some() {
        return None;
    }
    if !quota_s.bytes().all(|b| b.is_ascii_digit())
        || !period_s.bytes().all(|b| b.is_ascii_digit())
    {
        return None;
    }
    let quota = quota_s.parse::<u64>().ok()?;
    let period = period_s.parse::<u64>().ok()?;
    if period == 0_u64 {
        return None;
    }
    Some(round2(quota as f64 / period as f64))
}

fn doc_cpu_may_theo_cau_hinh(cau_hinh: &CauHinh) -> (Option<u64>, &'static str) {
    if let Some(n) = cau_hinh.may_cpu {
        (Some(n), "khai_bao")
    } else {
        let so = std::thread::available_parallelism()
            .ok()
            .and_then(|n| u64::try_from(n.get()).ok());
        (so, "doc_tu_proc")
    }
}

pub(crate) fn doc_dia(data_dir: &Path) -> Value {
    let thu_muc = data_dir.to_string_lossy().into_owned();
    let mut cmd = Command::new("df");
    cmd.args(["-B1", "-P", "--"]).arg(data_dir);
    let kq = match chay_lenh_co_han(&mut cmd, HAN_LENH_NGOAI) {
        Ok(k) => k,
        Err(LenhLoi::QuaGio) => {
            return json!({
                "thu_muc": thu_muc,
                "tong": Value::Null,
                "trong": Value::Null,
                "loi": format!("Không đọc được {thu_muc}: quá thời gian chờ"),
            });
        }
        Err(LenhLoi::KhongTimThay) => {
            return json!({
                "thu_muc": thu_muc,
                "tong": Value::Null,
                "trong": Value::Null,
                "loi": format!("Không đọc được {thu_muc}: thiếu lệnh df"),
            });
        }
        Err(LenhLoi::Khac(e)) => {
            return json!({
                "thu_muc": thu_muc,
                "tong": Value::Null,
                "trong": Value::Null,
                "loi": format!("Không đọc được {thu_muc}: {e}"),
            });
        }
    };
    if !kq.thanh_cong {
        let ly_do = kq.stderr.trim();
        let thong_diep = if ly_do.is_empty() {
            format!("Không đọc được {thu_muc}: lệnh df thất bại")
        } else {
            format!("Không đọc được {thu_muc}: {ly_do}")
        };
        return json!({
            "thu_muc": thu_muc,
            "tong": Value::Null,
            "trong": Value::Null,
            "loi": thong_diep,
        });
    }
    let Some(dong) = kq.stdout.lines().nth(1) else {
        return json!({
            "thu_muc": thu_muc,
            "tong": Value::Null,
            "trong": Value::Null,
            "loi": format!("Không đọc được {thu_muc}: đầu ra df không hợp lệ"),
        });
    };
    let phan: Vec<&str> = dong.split_whitespace().collect();
    if phan.len() < 4 {
        return json!({
            "thu_muc": thu_muc,
            "tong": Value::Null,
            "trong": Value::Null,
            "loi": format!("Không đọc được {thu_muc}: đầu ra df không đủ cột"),
        });
    }
    let (Ok(tong), Ok(trong)) = (phan[1].parse::<u64>(), phan[3].parse::<u64>()) else {
        return json!({
            "thu_muc": thu_muc,
            "tong": Value::Null,
            "trong": Value::Null,
            "loi": format!("Không đọc được {thu_muc}: không phân tích được số dung lượng"),
        });
    };
    json!({
        "thu_muc": thu_muc,
        "tong": tong,
        "trong": trong,
        "loi": Value::Null,
    })
}

fn doc_gpu() -> Option<Vec<Value>> {
    let mut cmd = Command::new("nvidia-smi");
    cmd.args([
        "--query-gpu=name,memory.total,memory.used",
        "--format=csv,noheader,nounits",
    ]);
    let kq = match chay_lenh_co_han(&mut cmd, HAN_LENH_NGOAI) {
        Ok(k) => k,
        Err(LenhLoi::KhongTimThay) => return None,
        Err(LenhLoi::QuaGio) => {
            tracing::warn!("nvidia-smi quá thời gian chờ, coi như không có GPU");
            return None;
        }
        Err(LenhLoi::Khac(e)) => {
            tracing::warn!(loi = %e, "nvidia-smi không chạy được, coi như không có GPU");
            return None;
        }
    };
    if !kq.thanh_cong {
        tracing::warn!(
            loi = %kq.stderr.trim(),
            "nvidia-smi trả mã lỗi, coi như không có GPU"
        );
        return None;
    }
    let mut ds = Vec::new();
    for dong in kq.stdout.lines() {
        let phan: Vec<&str> = dong.split(',').map(str::trim).collect();
        if phan.len() != 3 {
            continue;
        }
        if let (Ok(tong), Ok(dung)) = (phan[1].parse::<u64>(), phan[2].parse::<u64>()) {
            ds.push(json!({
                "ten": phan[0],
                "vram_tong_mb": tong,
                "vram_dung_mb": dung,
            }));
        } else {
            tracing::warn!(dong = %dong, "Dòng nvidia-smi không đọc được");
        }
    }
    if ds.is_empty() { None } else { Some(ds) }
}

// ───────────────────────── Đo tài nguyên tiến trình ─────────────────────────

fn doc_vmrss_mb(tep: &Path) -> Option<f64> {
    let noi_dung = fs::read_to_string(tep).ok()?;
    for dong in noi_dung.lines() {
        if dong.starts_with("VmRSS:") {
            let kb_str = dong.split_whitespace().nth(1)?;
            let kb = kb_str.parse::<u64>().ok()?;
            return Some(kb as f64 / 1024.0);
        }
    }
    None
}

fn doc_cpu_tien_trinh_giay(tep: &Path) -> Option<f64> {
    let noi_dung = fs::read_to_string(tep).ok()?;
    let idx = noi_dung.rfind(')')?;
    let duoi = noi_dung.get(idx + 1..)?.trim_start();
    let phan: Vec<&str> = duoi.split_whitespace().collect();
    if phan.len() <= 12 {
        return None;
    }
    // Sau «) »: chỉ số 11 = trường 14 (utime), chỉ số 12 = trường 15 (stime).
    let utime = phan[11].parse::<u64>().ok()?;
    let stime = phan[12].parse::<u64>().ok()?;
    Some(utime.saturating_add(stime) as f64 / CLK_TCK_MAC_DINH)
}

fn mau_cpu_tien_trinh() -> (Option<f64>, Instant) {
    (doc_cpu_tien_trinh_giay(Path::new(PROC_SELF_STAT)), Instant::now())
}

fn tinh_cpu_tien_trinh(
    (d, td): (Option<f64>, Instant),
    (c, tc): (Option<f64>, Instant),
) -> (Option<f64>, f64) {
    let cua_so = tc.duration_since(td).as_secs_f64().max(0.01);
    let cpu = match (d, c) {
        (Some(d), Some(c)) => Some(round1(100.0 * (c - d).max(0.0) / cua_so)),
        _ => None,
    };
    (cpu, cua_so)
}

#[test]
fn cpu_tien_trinh_tinh_ca_thoi_gian_cho_doc_mau_cuoi() {
    let dau = Instant::now();
    let het_ngu = dau + Duration::from_secs(2);
    let cuoi = het_ngu + Duration::from_secs(1);
    let (cpu, cua_so) = tinh_cpu_tien_trinh((Some(5.0), dau), (Some(8.0), cuoi));
    assert_eq!(cua_so, 3.0);
    assert_eq!(cpu, Some(100.0));
}

fn tim_thu_muc_cgroup(ten: &str, goc: &Path, sau_toi_da: usize) -> Option<PathBuf> {
    if ten.is_empty() || !goc.is_dir() {
        return None;
    }
    let mut hang = VecDeque::new();
    hang.push_back((goc.to_path_buf(), 0_usize));
    while let Some((thu_muc, sau)) = hang.pop_front() {
        if sau > 0
            && thu_muc
                .file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| {
                    n.strip_suffix(".service").unwrap_or(n) == ten.strip_suffix(".service").unwrap_or(ten)
                })
            && thu_muc.join("memory.current").is_file()
        {
            return Some(thu_muc);
        }
        if sau < sau_toi_da
            && let Ok(entries) = fs::read_dir(&thu_muc)
        {
            let mut con: Vec<PathBuf> = entries
                .flatten()
                .filter_map(|e| {
                    let ft = e.file_type().ok()?;
                    if ft.is_dir() && !ft.is_symlink() {
                        Some(e.path())
                    } else {
                        None
                    }
                })
                .collect();
            con.sort();
            for c in con {
                hang.push_back((c, sau + 1));
            }
        }
    }
    None
}

fn thu_muc_cgroup_dich_vu(dv: &[String], goc: &Path) -> Vec<Option<PathBuf>> {
    let mut ps = Vec::new();
    for ten in dv {
        let p = tim_thu_muc_cgroup(ten, goc, 4);
        if p.is_none() || !ps.contains(&p) {
            ps.push(p);
        }
    }
    ps
}

#[test]
fn tim_cgroup_dung_ten_dich_vu() {
    let goc = std::env::temp_dir().join(format!("w2a-cgroup-ten-{}", std::process::id()));
    for (ten, ram) in [("camera-recorder.service", "2097152"), ("camera.service", "1048576")] {
        let p = goc.join(ten);
        fs::create_dir_all(&p).unwrap();
        fs::write(p.join("memory.current"), ram).unwrap();
    }
    for ten in ["camera", "camera.service"] {
        let p = tim_thu_muc_cgroup(ten, &goc, 4).unwrap();
        assert_eq!(p, goc.join("camera.service"));
        assert_eq!(doc_cgroup_dich_vu(&p).0, Some(1048576));
    }
    fs::remove_dir_all(goc.join("camera.service")).unwrap();
    assert_eq!(tim_thu_muc_cgroup("camera", &goc, 4), None);
    fs::remove_dir_all(goc).unwrap();
}

#[test]
fn do_cgroup_khong_cong_trung_va_giu_dich_vu_thieu() {
    let goc = std::env::temp_dir().join(format!("w2a-cgroup-trung-{}", std::process::id()));
    let p = goc.join("camera.service");
    fs::create_dir_all(&p).unwrap();
    fs::write(p.join("memory.current"), "104857600").unwrap();
    fs::write(p.join("cpu.stat"), "usage_usec 200000").unwrap();
    let mut dv = vec!["camera".to_owned(), "camera.service".to_owned()];
    for thieu in [false, true] {
        if thieu {
            dv.push("dich-vu-thieu".to_owned());
        }
        let ps = thu_muc_cgroup_dich_vu(&dv, &goc);
        let dau: Vec<_> = ps
            .iter()
            .map(|p| p.as_deref().and_then(|p| mau_cgroup(p).1))
            .collect();
        let muc = do_cgroup(&ps, &dau);
        assert_eq!(muc["ram_mb"], json!(100.0));
        if thieu {
            assert_eq!(muc["nguon"], json!("do_mot_phan"));
            assert!(muc["cpu_pct"].is_null());
        } else {
            assert_eq!(muc["nguon"], json!("do"));
            assert_eq!(muc["cpu_pct"], json!(0.0));
        }
    }
    fs::remove_dir_all(goc).unwrap();
}

fn doc_cgroup_dich_vu(thu_muc: &Path) -> (Option<u64>, Option<u64>) {
    let ram = doc_so_u64_tep(&thu_muc.join("memory.current"));
    let cpu_us = fs::read_to_string(thu_muc.join("cpu.stat"))
        .ok()
        .and_then(|noi_dung| {
            noi_dung.lines().find_map(|dong| {
                let mut phan = dong.split_whitespace();
                let khoa = phan.next()?;
                let gia_tri = phan.next()?;
                if khoa == "usage_usec" && phan.next().is_none() {
                    gia_tri.parse::<u64>().ok()
                } else {
                    None
                }
            })
        });
    (ram, cpu_us)
}

fn mau_cgroup(thu_muc: &Path) -> (Option<u64>, Option<(u64, Instant)>) {
    let (ram, cpu) = doc_cgroup_dich_vu(thu_muc);
    (ram, cpu.map(|us| (us, Instant::now())))
}

fn tinh_cpu_cgroup((cd, td): (u64, Instant), (cc, tc): (u64, Instant)) -> Option<f64> {
    let delta = cc.checked_sub(cd)? as f64;
    Some(100.0 * delta / 1_000_000.0 / tc.duration_since(td).as_secs_f64())
}

fn do_cgroup(ps: &[Option<PathBuf>], dau: &[Option<(u64, Instant)>]) -> Value {
    let mut ram_tong = 0.0;
    let mut cpu_tong = 0.0;
    let (mut so_ram, mut so_cpu) = (0, 0);
    for (p_opt, &cpu_d) in ps.iter().zip(dau) {
        let Some(p) = p_opt else {
            continue;
        };
        let (ram_c, cpu_c) = mau_cgroup(p);
        if let Some(ram_byte) = ram_c {
            so_ram += 1;
            ram_tong += ram_byte as f64 / MB;
        }
        if let (Some(d), Some(c)) = (cpu_d, cpu_c)
            && let Some(cpu) = tinh_cpu_cgroup(d, c)
        {
            cpu_tong += cpu;
            so_cpu += 1;
        }
    }
    let nguon = if so_ram == 0 && so_cpu == 0 {
        "chua_do"
    } else if so_ram == ps.len() && so_cpu == ps.len() {
        "do"
    } else {
        "do_mot_phan"
    };
    json!({
        "ram_mb": (so_ram > 0).then(|| round1(ram_tong)),
        "cpu_pct": (so_cpu == ps.len()).then(|| round1(cpu_tong)),
        "nguon": nguon,
        "rieng": true,
        "goc": "cgroup",
    })
}

#[test]
fn cpu_cgroup_bo_mau_khi_bo_dem_giam() {
    let goc = std::env::temp_dir().join(format!("w2a-cgroup-giam-{}", std::process::id()));
    fs::create_dir_all(&goc).unwrap();
    fs::write(goc.join("memory.current"), "1048576").unwrap();
    fs::write(goc.join("cpu.stat"), "usage_usec 5000000").unwrap();
    let dau = mau_cgroup(&goc).1;
    fs::write(goc.join("cpu.stat"), "usage_usec 200000").unwrap();
    let muc = do_cgroup(&[Some(goc.clone())], &[dau]);
    assert_eq!(muc["ram_mb"], json!(1.0));
    assert!(muc["cpu_pct"].is_null());
    assert_eq!(muc["nguon"], json!("do_mot_phan"));
    fs::remove_dir_all(goc).unwrap();
}

#[test]
fn cpu_cgroup_hai_khoang_do_co_moc_co_dinh() {
    let luc = Instant::now();
    let dau = (1_000_000, luc);
    let cuoi = (6_000_000, luc + Duration::from_secs(5));
    let dau_khac = (3_000_000, luc + Duration::from_secs(1));
    let cuoi_khac = (5_000_000, luc + Duration::from_secs(3));
    assert_eq!(tinh_cpu_cgroup(dau, cuoi), Some(100.0));
    assert_eq!(tinh_cpu_cgroup(dau_khac, cuoi_khac), Some(100.0));
}

#[test]
fn cpu_cgroup_tinh_theo_khoang_giua_hai_mau_rieng() {
    let goc = std::env::temp_dir().join(format!("w2a-cgroup-cpu-{}", std::process::id()));
    let mut ps = Vec::new();
    let mut dau = Vec::new();
    for (ten, giay) in [("dv-a", 5_u64), ("dv-b", 2_u64)] {
        let p = goc.join(format!("{ten}.service"));
        fs::create_dir_all(&p).unwrap();
        fs::write(p.join("memory.current"), "1048576").unwrap();
        fs::write(p.join("cpu.stat"), "usage_usec 1000\n").unwrap();
        let p = tim_thu_muc_cgroup(ten, &goc, 4).unwrap();
        let (us, luc) = mau_cgroup(&p).1.unwrap();
        // Hai dịch vụ cùng dùng một lõi nhưng bắt đầu lấy mẫu khác lúc.
        dau.push(Some((us, luc - Duration::from_secs(giay))));
        fs::write(p.join("cpu.stat"), format!("usage_usec {}\n", us + giay * 1_000_000)).unwrap();
        ps.push(Some(p));
    }
    let muc = do_cgroup(&ps, &dau);
    assert_eq!(muc["nguon"], "do");
    assert_eq!(muc["ram_mb"], 2.0);
    let cpu = muc["cpu_pct"].as_f64().unwrap();
    assert!((190.0..=200.0).contains(&cpu), "{muc}");
    fs::remove_dir_all(goc).unwrap();
}

#[test]
fn cpu_cgroup_thieu_mau_khong_phai_khong_dung_cpu() {
    let goc = std::env::temp_dir().join(format!("w2a-cgroup-thieu-{}", std::process::id()));
    fs::create_dir_all(&goc).unwrap();
    fs::write(goc.join("memory.current"), "1048576").unwrap();
    let dau = mau_cgroup(&goc).1;
    fs::write(goc.join("cpu.stat"), "usage_usec 1000\n").unwrap();
    let muc = do_cgroup(&[Some(goc.clone())], &[dau]);
    assert_eq!(muc["ram_mb"], 1.0);
    assert!(muc["cpu_pct"].is_null());
    assert_eq!(muc["nguon"], "do_mot_phan");

    let dau = mau_cgroup(&goc).1;
    let muc = do_cgroup(&[Some(goc.clone()), None], &[dau, None]);
    assert!(muc["cpu_pct"].is_null());
    assert_eq!(muc["nguon"], "do_mot_phan");
    fs::remove_file(goc.join("cpu.stat")).unwrap();
    let muc = do_cgroup(&[Some(goc.clone())], &[dau]);
    assert!(muc["cpu_pct"].is_null());
    assert_eq!(muc["nguon"], "do_mot_phan");
    fs::remove_dir_all(goc).unwrap();
}

fn doc_chi_phi_nap(data_dir: &Path) -> BTreeMap<String, f64> {
    let mut out = BTreeMap::new();
    let Ok(p) = duong_an_toan_trong_goc(data_dir, "tai-nguyen.json") else {
        return out;
    };
    let Ok(raw) = fs::read(p) else {
        return out;
    };
    let Ok(val) = serde_json::from_slice::<Value>(&raw) else {
        return out;
    };
    let Some(obj) = val
        .as_object()
        .and_then(|o| o.get("chi_phi_nap"))
        .and_then(Value::as_object)
    else {
        return out;
    };
    for (k, v) in obj {
        if !v.is_boolean()
            && let Some(n) = v.as_f64()
            && n.is_finite()
        {
            out.insert(k.clone(), n);
        }
    }
    out
}

// ───────────────────────── Handlers HTTP ─────────────────────────

async fn xu_ly_he_thong(State(state): State<AppState>, req: Request) -> Response {
    if let Err(e) = can_quan_tri(&state, &req) {
        return e.voi_tieu_de("Cache-Control", "no-store").into_response();
    }
    if *req.method() != Method::GET {
        return LoiApi::new(
            405_u16,
            format!("{} /api/he-thong: đường này chỉ nhận GET", req.method()),
            None,
            Some("method_not_allowed"),
        )
        .voi_tieu_de("Allow", "GET")
        .voi_tieu_de("Cache-Control", "no-store")
        .into_response();
    }

    let cau_hinh = state.cau_hinh.clone();
    let data_dir_dia = cau_hinh.data_dir.clone();
    let tac_vu_dia = tokio::task::spawn_blocking(move || doc_dia(&data_dir_dia));
    let tac_vu_gpu = tokio::task::spawn_blocking(doc_gpu);
    let tac_vu_he_thong = tokio::task::spawn_blocking(move || {
        let cgroup = Path::new(GOC_CGROUP);
        let (_, ram_may) = doc_ram_may_theo_cau_hinh(&cau_hinh);
        let ram_container = doc_ram_container(cgroup);
        let (so_nhan_may, cpu_nguon) = doc_cpu_may_theo_cau_hinh(&cau_hinh);
        let cpu_container = doc_cpu_container(cgroup);
        (ram_may, ram_container, so_nhan_may, cpu_nguon, cpu_container)
    });

    let (kq_ht, kq_dia, kq_gpu) = tokio::join!(tac_vu_he_thong, tac_vu_dia, tac_vu_gpu);
    let (Ok((ram_may, ram_container, so_nhan_may, cpu_nguon, cpu_container)), Ok(dia), Ok(gpu)) =
        (kq_ht, kq_dia, kq_gpu)
    else {
        return LoiApi::new(
            500_u16,
            "Không đọc được thông tin tài nguyên hệ thống.",
            Some("server_error"),
            Some("system_info_failed"),
        )
        .voi_tieu_de("Cache-Control", "no-store")
        .into_response();
    };

    let mut resp = (
        StatusCode::OK,
        Json(json!({
            "phien_ban": crate::phien_ban(),
            "ram": {
                "may": ram_may,
                "container": ram_container,
            },
            "cpu": {
                "so_nhan_may": so_nhan_may,
                "nguon": cpu_nguon,
                "gioi_han_container": cpu_container,
            },
            "dia": dia,
            "gpu": gpu,
        })),
    )
        .into_response();
    gan_khong_luu(&mut resp);
    resp
}

async fn xu_ly_do_tai_nguyen(State(state): State<AppState>, req: Request) -> Response {
    if let Err(e) = can_quan_tri(&state, &req) {
        return e.voi_tieu_de("Cache-Control", "no-store").into_response();
    }
    if *req.method() != Method::POST {
        return LoiApi::new(
            405_u16,
            format!(
                "{} /api/he-thong/do-tai-nguyen: đường này chỉ nhận POST",
                req.method()
            ),
            None,
            Some("method_not_allowed"),
        )
        .voi_tieu_de("Allow", "POST")
        .voi_tieu_de("Cache-Control", "no-store")
        .into_response();
    }

    let khoa = khoa_nguoi_goi(req.headers());
    let Some(_giu) = state.he_thong.thu_bat_dau(khoa) else {
        return (
            StatusCode::TOO_MANY_REQUESTS,
            [
                (header::RETRY_AFTER, HeaderValue::from_static("1")),
                (header::CACHE_CONTROL, HeaderValue::from_static("no-store")),
            ],
            Json(json!({ "loi": LOI_DO_QUA_DAY })),
        )
            .into_response();
    };

    let cua_so_yeu_cau = if state.cau_hinh.do_tai_nguyen_cua_so_giay.is_finite()
        && state.cau_hinh.do_tai_nguyen_cua_so_giay > 0.0
    {
        state.cau_hinh.do_tai_nguyen_cua_so_giay.clamp(0.01, 10.0)
    } else {
        2.0
    };

    let cau_hinh_dau = state.cau_hinh.clone();
    let kq_dau = tokio::task::spawn_blocking(move || {
        let gpu = doc_gpu();
        let luc = ghi_iso_utc_secs(unix_now_secs());
        let (catalog, _) = quet_catalog(&cau_hinh_dau);
        let tu_xa = doc_tu_xa_json(&cau_hinh_dau.data_dir).unwrap_or_default();
        let chi_phi = doc_chi_phi_nap(&cau_hinh_dau.data_dir);
        let goc_cg = Path::new(GOC_CGROUP);

        let mut thu_muc_dv: BTreeMap<String, Vec<Option<PathBuf>>> = BTreeMap::new();
        let mut cg_dau: BTreeMap<String, Vec<Option<(u64, Instant)>>> = BTreeMap::new();
        for (mid, muc) in &catalog {
            let dv: Vec<String> = muc
                .manifest
                .get("dich_vu_phu")
                .and_then(Value::as_array)
                .map(|arr| {
                    arr.iter()
                        .filter_map(|v| match v {
                            Value::String(s) if !s.is_empty() => Some(s.clone()),
                            _ => None,
                        })
                        .collect()
                })
                .unwrap_or_default();
            if !dv.is_empty() {
                let ps = thu_muc_cgroup_dich_vu(&dv, goc_cg);
                let dau_cpu = ps
                    .iter()
                    .map(|p_opt| p_opt.as_deref().and_then(|p| mau_cgroup(p).1))
                    .collect();
                thu_muc_dv.insert(mid.clone(), ps);
                cg_dau.insert(mid.clone(), dau_cpu);
            }
        }
        let cpu_dau = mau_cpu_tien_trinh();
        (luc, catalog, tu_xa, chi_phi, thu_muc_dv, cg_dau, cpu_dau, gpu)
    })
    .await;

    let Ok((luc, catalog, tu_xa, chi_phi, thu_muc_dv, cg_dau, cpu_dau, gpu)) = kq_dau else {
        return LoiApi::new(
            500_u16,
            "Không đo được tài nguyên hệ thống.",
            Some("server_error"),
            Some("resource_measure_failed"),
        )
        .voi_tieu_de("Cache-Control", "no-store")
        .into_response();
    };

    tokio::time::sleep(Duration::from_secs_f64(cua_so_yeu_cau)).await;

    let cau_hinh_cuoi = state.cau_hinh.clone();
    let kq_cuoi = tokio::task::spawn_blocking(move || {
        let cpu_cuoi = mau_cpu_tien_trinh();
        let (cpu_loi_pct, cua_so) = tinh_cpu_tien_trinh(cpu_dau, cpu_cuoi);
        let vmrss = doc_vmrss_mb(Path::new(PROC_SELF_STATUS));
        let (ram_may_tong, _) = doc_ram_may_theo_cau_hinh(&cau_hinh_cuoi);

        let mut ket_qua = Map::new();
        for (mid, muc_cat) in &catalog {
            let mut muc = if let Some(ps) = thu_muc_dv.get(mid) {
                let dau_list = cg_dau.get(mid).map(Vec::as_slice).unwrap_or(&[]);
                do_cgroup(ps, dau_list)
            } else {
                json!({
                    "ram_mb": Value::Null,
                    "cpu_pct": Value::Null,
                    "nguon": "chua_do",
                    "rieng": false,
                    "goc": "quet_tham_chieu",
                })
            };

            if let Some(obj) = muc.as_object_mut() {
                let can_gpu = muc_cat
                    .manifest
                    .get("tai_nguyen")
                    .and_then(Value::as_object)
                    .and_then(|tn| tn.get("gpu"))
                    .and_then(Value::as_bool)
                    == Some(true);
                if can_gpu && gpu.is_none() {
                    obj.insert(
                        "gpu".to_string(),
                        Value::String("cần GPU, máy này không có".to_string()),
                    );
                }
                if let Some(&nap_mb) = chi_phi.get(mid) {
                    obj.insert("nap_mb".to_string(), json!(nap_mb));
                }
            }

            ket_qua.insert(mid.clone(), muc);
        }

        for item in &tu_xa {
            if let Some(mid) = item
                .get("id")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                && !ket_qua.contains_key(mid)
            {
                ket_qua.insert(
                    mid.to_string(),
                    json!({
                        "ram_mb": Value::Null,
                        "cpu_pct": Value::Null,
                        "nguon": "chua_do",
                        "rieng": true,
                        "goc": "cgroup",
                    }),
                );
            }
        }

        json!({
            "luc": luc,
            "cua_so_cpu_giay": round2(cua_so),
            "module": Value::Object(ket_qua),
            "tong": {
                "ram_may": ram_may_tong.filter(|&b| b > 0_u64).map(|b| round1(b as f64 / MB)),
                "ram_loi_mb": vmrss.map(round1),
                "cpu_loi_pct": cpu_loi_pct,
                "gpu": gpu,
                "chua_quy_cho_module_mb": vmrss.map(|v| round1(v.max(0.0))),
            },
            "do_chuan": {
                "tracemalloc": false,
            },
        })
    })
    .await;

    let Ok(than) = kq_cuoi else {
        return LoiApi::new(
            500_u16,
            "Không hoàn tất được phép đo tài nguyên.",
            Some("server_error"),
            Some("resource_measure_failed"),
        )
        .voi_tieu_de("Cache-Control", "no-store")
        .into_response();
    };

    let mut resp = (StatusCode::OK, Json(than)).into_response();
    gan_khong_luu(&mut resp);
    resp
}
