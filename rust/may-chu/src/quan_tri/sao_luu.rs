//! Tuyến sao lưu và khôi phục cấu hình (`POST /api/sao-luu`, `POST /api/khoi-phuc`).
//!
//! Tương thích định dạng `.w2a` của `app/sao_luu.py`:
//! - Đầu tệp `W2ABACKUP` + phiên bản (`1`) + kiểu (`0` thô / `1` mã hoá AES-256-GCM + scrypt).
//! - Lưu trữ tar POSIX USTAR không nén thuần Rust (chống bom nén, symlink, PAX/GNU mở rộng).
//! - Tham số scrypt cố định `(N=32768, r=8, p=1)` được kiểm trước khi băm; mọi khoá/mật khẩu bọc `Zeroizing`.
//! - Khôi phục dùng một kế hoạch chung cho cả `kiem` và `ap_dung`, giữ bản trước tối đa 3 bản (0700),
//!   ghi nguyên tử theo đúng quyền và hoàn tác nếu ghi hoặc kiểm chứng sau ghi lỗi.

mod goi_v2;

/// Tráo dữ liệu khôi phục đời 2 lúc khởi động (mô-đun viết thẳng trong tệp này).
pub mod khoi_phuc_v2 {
//! Tráo dữ liệu khôi phục đời 2 lúc khởi động, trước khi máy chủ mở kho.
//!
//! Lượt `ap_dung` chỉ giải gói vào `.khoi-phuc-cho/<mã>/du_lieu` và ghi
//! `SAN_SANG.json` sau cùng. Ở đây từng tệp được đổi tên sang bản trước rồi
//! tệp mới đổi vào chỗ; nhật ký ghi sau mỗi lần đổi tên để mất điện giữa
//! chừng thì lần khởi động sau đi tiếp, lỗi thì lùi hết về dữ liệu cũ.

use std::collections::BTreeMap;
use std::fs;
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use super::{
    TIEN_TO_BAN_TRUOC, dau_thoi_gian_ban_truoc, don_ban_truoc_khoi_phuc, hex_ngau_nhien,
    la_duong_rel_chuan, ly_do_bo_qua,
};
use crate::kho::duong_an_toan_trong_goc;
use crate::quan_tri::tien_ich::tao_thu_muc_rieng;

const TM_CHO: &str = ".khoi-phuc-cho";
const TEP_SAN_SANG: &str = "SAN_SANG.json";
const TEP_NHAT_KY: &str = "nhat-ky-truoc.json";
const TEP_LOI: &str = "khoi-phuc-loi.json";

fn dong_bo_thu_muc(p: &Path) {
    if let Ok(f) = fs::File::open(p) {
        let _ = f.sync_all();
    }
}

/// Ghi nguyên tử kèm fsync tệp và thư mục cha.
fn ghi_fsync(p: &Path, du_lieu: &[u8]) -> io::Result<()> {
    let cha = p.parent().unwrap_or_else(|| Path::new("."));
    tao_thu_muc_rieng(cha)?;
    let tam = cha.join(format!(".tam-{}", hex_ngau_nhien(6_usize)));
    let kq = (|| -> io::Result<()> {
        let mut f = fs::File::create(&tam)?;
        f.write_all(du_lieu)?;
        f.sync_all()?;
        drop(f);
        fs::rename(&tam, p)?;
        dong_bo_thu_muc(cha);
        Ok(())
    })();
    if kq.is_err() {
        let _ = fs::remove_file(&tam);
    }
    kq
}

/// Ghi dấu sẵn sàng sau cùng, nguyên tử kèm fsync.
pub fn ghi_san_sang(cho: &Path, san_sang: &Value) -> io::Result<()> {
    ghi_fsync(
        &cho.join(TEP_SAN_SANG),
        &serde_json::to_vec_pretty(san_sang).unwrap_or_default(),
    )
}

fn doc_json(p: &Path) -> Option<Value> {
    serde_json::from_slice(&fs::read(p).ok()?).ok()
}

fn xoa_muc(p: &Path) {
    let _ = match fs::symlink_metadata(p) {
        Ok(m) if m.is_dir() && !m.file_type().is_symlink() => fs::remove_dir_all(p),
        Ok(_) => fs::remove_file(p),
        Err(_) => Ok(()),
    };
}

/// Xoá thư mục chờ dở không có dấu sẵn sàng: bản rõ `bi_mat` không nằm lại.
fn don_cho_do(data_dir: &Path) {
    let Ok(rd) = fs::read_dir(data_dir) else {
        return;
    };
    for e in rd.flatten() {
        let ten = e.file_name().to_string_lossy().into_owned();
        if !ten.starts_with(".khoi-phuc-") {
            continue;
        }
        if ten == TM_CHO && e.path().join(TEP_SAN_SANG).is_file() {
            continue;
        }
        xoa_muc(&e.path());
    }
}

struct KeHoach {
    ma: String,
    tep: Vec<String>,
    ten_truoc: String,
    co_truoc: BTreeMap<String, bool>,
}

fn ghi_nhat_ky(cho: &Path, kh: &KeHoach, buoc: usize) -> io::Result<()> {
    let tep: Vec<Value> = kh
        .tep
        .iter()
        .map(|rel| json!({"duong": rel, "co_truoc": kh.co_truoc.get(rel).copied().unwrap_or(false)}))
        .collect();
    let v = json!({
        "ma": kh.ma,
        "ten_truoc": kh.ten_truoc,
        "buoc": buoc,
        "tep": tep,
    });
    ghi_fsync(
        &cho.join(TEP_NHAT_KY),
        &serde_json::to_vec_pretty(&v).unwrap_or_default(),
    )
}

fn doi_ten_tu(nguon: &Path, dich: &Path) -> io::Result<()> {
    if let Some(cha) = dich.parent() {
        tao_thu_muc_rieng(cha)?;
    }
    fs::rename(nguon, dich)?;
    if let Some(cha) = dich.parent() {
        dong_bo_thu_muc(cha);
    }
    if let Some(cha) = nguon.parent() {
        dong_bo_thu_muc(cha);
    }
    Ok(())
}

fn co_muc(p: &Path) -> bool {
    fs::symlink_metadata(p).is_ok()
}

/// Lùi hết: tệp cũ từ bản trước về chỗ, tệp mới không có bản cũ thì gỡ.
fn lui_het(data_dir: &Path, kh: &KeHoach, goc_cho_du_lieu: &Path) -> Vec<String> {
    let mut loi = Vec::new();
    for rel in kh.tep.iter().rev() {
        for duoi in ["", "-wal", "-shm"] {
            let rel_du = format!("{rel}{duoi}");
            let dich = data_dir.join(&rel_du);
            let ban_cu = data_dir.join(&kh.ten_truoc).join(&rel_du);
            let cho = goc_cho_du_lieu.join(&rel_du);
            if co_muc(&ban_cu) {
                if co_muc(&dich) {
                    xoa_muc(&dich);
                }
                if let Err(e) = doi_ten_tu(&ban_cu, &dich) {
                    loi.push(format!("{rel_du}: {e}"));
                }
            } else if duoi.is_empty()
                && !kh.co_truoc.get(rel).copied().unwrap_or(false)
                && !co_muc(&cho)
                && co_muc(&dich)
            {
                // Tệp mới đã vào chỗ mà trước đó không có tệp cũ.
                xoa_muc(&dich);
            }
        }
    }
    loi
}

fn ghi_loi(data_dir: &Path, ly_do: &str) {
    let v = json!({
        "ok": false,
        "ly_do": ly_do,
        "luc": crate::thoi_gian::ghi_iso_utc_secs(crate::thoi_gian::unix_now_secs()),
    });
    let _ = ghi_fsync(
        &data_dir.join(TEP_LOI),
        &serde_json::to_vec_pretty(&v).unwrap_or_default(),
    );
}

/// Áp dụng lượt chờ (nếu có). Lỗi thì lùi hết và vẫn trả `Ok` để máy chủ lên
/// với dữ liệu cũ; lý do ghi ở `khoi-phuc-loi.json` cho web đọc.
pub fn ap_dung_khoi_phuc_cho(data_dir: &Path) -> io::Result<()> {
    ap_dung_khoi_phuc_cho_voi_diem_dung(data_dir, None).map(|_| ())
}

/// Như trên, nhưng dừng sau `dung_sau_buoc` lần đổi tên để thử cắt ngang.
/// Trả `true` khi đã xong hoặc không có lượt chờ, `false` khi dừng thử/lùi.
pub fn ap_dung_khoi_phuc_cho_voi_diem_dung(
    data_dir: &Path,
    dung_sau_buoc: Option<usize>,
) -> io::Result<bool> {
    if !data_dir.is_dir() {
        return Ok(true);
    }
    don_cho_do(data_dir);
    let cho = data_dir.join(TM_CHO);
    let Some(san_sang) = doc_json(&cho.join(TEP_SAN_SANG)) else {
        return Ok(true);
    };
    let ma = san_sang
        .get("ma")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let mut tep: Vec<String> = Vec::new();
    if let Some(ds) = san_sang.get("tep").and_then(Value::as_array) {
        for muc in ds {
            let rel = match muc {
                Value::String(s) => Some(s.clone()),
                Value::Object(o) => o
                    .get("duong")
                    .and_then(Value::as_str)
                    .map(str::to_string),
                _ => None,
            };
            if let Some(rel) = rel {
                tep.push(rel);
            }
        }
    }
    tep.sort();
    tep.dedup();
    let goc_cho_du_lieu = cho.join(&ma).join("du_lieu");

    // Nhật ký đã có thì dùng lại bản trước và dấu có-tệp-cũ của lượt đầu.
    let nhat_ky_cu = doc_json(&cho.join(TEP_NHAT_KY));
    let (ten_truoc, co_truoc) = match &nhat_ky_cu {
        Some(nk) => {
            let ten = nk
                .get("ten_truoc")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string();
            let mut co = BTreeMap::new();
            if let Some(ds) = nk.get("tep").and_then(Value::as_array) {
                for muc in ds {
                    if let (Some(rel), Some(c)) = (
                        muc.get("duong").and_then(Value::as_str),
                        muc.get("co_truoc").and_then(Value::as_bool),
                    ) {
                        co.insert(rel.to_string(), c);
                    }
                }
            }
            (ten, co)
        }
        None => {
            let ten = format!(
                "{TIEN_TO_BAN_TRUOC}{}-{}",
                dau_thoi_gian_ban_truoc(),
                hex_ngau_nhien(3_usize)
            );
            let co = tep
                .iter()
                .map(|rel| (rel.clone(), co_muc(&data_dir.join(rel))))
                .collect();
            (ten, co)
        }
    };
    let kh = KeHoach {
        ma,
        tep,
        ten_truoc,
        co_truoc,
    };

    let hop_le = !kh.ma.is_empty()
        && kh.ma.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        && kh.ten_truoc.starts_with(TIEN_TO_BAN_TRUOC)
        && goc_cho_du_lieu.is_dir()
        && kh.tep.iter().all(|rel| {
            la_duong_rel_chuan(rel)
                && (rel.starts_with("bi_mat/")
                    || rel == "thong_tin.json"
                    || ly_do_bo_qua(rel).is_none())
                && duong_an_toan_trong_goc(data_dir, rel).is_ok()
        });
    if !hop_le {
        let loi = lui_het(data_dir, &kh, &goc_cho_du_lieu);
        ghi_loi(
            data_dir,
            &format!("Lượt chờ khôi phục không hợp lệ; đã lùi hết. {}", loi.join("; ")),
        );
        xoa_muc(&cho);
        return Ok(false);
    }
    if let Err(e) = ghi_nhat_ky(&cho, &kh, 0_usize) {
        ghi_loi(data_dir, &format!("Không ghi được nhật ký khôi phục: {e}"));
        return Ok(false);
    }
    if dung_sau_buoc == Some(0_usize) {
        return Ok(false);
    }

    let mut buoc = 0_usize;
    let mut loi_truoc: Option<String> = None;
    'vong: for rel in &kh.tep {
        // Cất tệp cũ (kèm -wal/-shm của SQLite) rồi đưa tệp mới vào.
        for duoi in ["-wal", "-shm", ""] {
            let rel_du = format!("{rel}{duoi}");
            let dich = data_dir.join(&rel_du);
            let ban_cu = data_dir.join(&kh.ten_truoc).join(&rel_du);
            if co_muc(&dich) && !co_muc(&ban_cu) {
                // Tệp mới đã vào chỗ ở lượt trước thì không cất nó làm bản cũ:
                // dấu hiệu là tệp chờ đã mất và bản cũ đã có (xét ở trên),
                // hoặc tệp này vốn không có bản cũ và tệp chờ đã mất.
                let cho_tep = goc_cho_du_lieu.join(rel);
                let da_vao_cho = duoi.is_empty()
                    && !co_muc(&cho_tep)
                    && !kh.co_truoc.get(rel).copied().unwrap_or(false);
                if !da_vao_cho {
                    match doi_ten_tu(&dich, &ban_cu) {
                        Ok(()) => {
                            buoc += 1;
                            let _ = ghi_nhat_ky(&cho, &kh, buoc);
                            if dung_sau_buoc == Some(buoc) {
                                return Ok(false);
                            }
                        }
                        Err(e) => {
                            loi_truoc = Some(format!("{rel_du}: {e}"));
                            break 'vong;
                        }
                    }
                }
            }
        }
        let cho_tep = goc_cho_du_lieu.join(rel);
        let dich = data_dir.join(rel);
        if co_muc(&cho_tep) {
            if co_muc(&dich) {
                loi_truoc = Some(format!("{rel}: tệp đích còn đó mà tệp chờ cũng còn"));
                break;
            }
            match doi_ten_tu(&cho_tep, &dich) {
                Ok(()) => {
                    buoc += 1;
                    let _ = ghi_nhat_ky(&cho, &kh, buoc);
                    if dung_sau_buoc == Some(buoc) {
                        return Ok(false);
                    }
                }
                Err(e) => {
                    loi_truoc = Some(format!("{rel}: {e}"));
                    break;
                }
            }
        } else if !co_muc(&dich) {
            loi_truoc = Some(format!("{rel}: mất cả tệp chờ lẫn tệp đích"));
            break;
        }
    }

    if let Some(ly_do) = loi_truoc {
        let loi = lui_het(data_dir, &kh, &goc_cho_du_lieu);
        ghi_loi(
            data_dir,
            &format!(
                "Khôi phục đời 2 thất bại ({ly_do}); đã lùi về dữ liệu cũ. {}",
                loi.join("; ")
            ),
        );
        xoa_muc(&cho);
        if loi.is_empty() {
            xoa_muc(&data_dir.join(&kh.ten_truoc));
        }
        return Ok(false);
    }

    xoa_muc(&cho);
    let _ = fs::remove_file(data_dir.join(TEP_LOI));
    don_ban_truoc_khoi_phuc(data_dir);
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    fn canh() -> PathBuf {
        static DEM: AtomicU64 = AtomicU64::new(0);
        let p = std::env::temp_dir().join(format!(
            "w2a-khoi-phuc-v2-{}-{}",
            std::process::id(),
            DEM.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&p);
        fs::create_dir_all(p.join(".khoi-phuc-cho/ma1/du_lieu/sub")).unwrap();
        fs::create_dir_all(p.join("sub")).unwrap();
        fs::create_dir_all(p.join("bi_mat/mo-dun/x/y")).unwrap();
        fs::write(p.join("a.txt"), "cu-a").unwrap();
        fs::write(p.join("a.txt-wal"), "wal-cu").unwrap();
        fs::write(p.join("sub/b.txt"), "cu-b").unwrap();
        fs::write(p.join("chi_tieu.json"), "{\"cu\":1}").unwrap();
        fs::write(p.join("bi_mat/khoa_van_tay"), "van-tay").unwrap();
        fs::write(p.join("bi_mat/mo-dun/x/y/z.log"), "log-cu").unwrap();
        let cho = p.join(".khoi-phuc-cho/ma1/du_lieu");
        fs::write(cho.join("a.txt"), "moi-a").unwrap();
        fs::write(cho.join("sub/b.txt"), "moi-b").unwrap();
        fs::write(cho.join("c.txt"), "moi-c").unwrap();
        fs::write(
            p.join(".khoi-phuc-cho/SAN_SANG.json"),
            json!({"ma": "ma1", "tep": ["a.txt", "c.txt", "sub/b.txt"]}).to_string(),
        )
        .unwrap();
        p
    }

    fn kiem_moi(p: &Path) {
        assert_eq!(fs::read_to_string(p.join("a.txt")).unwrap(), "moi-a");
        assert_eq!(fs::read_to_string(p.join("sub/b.txt")).unwrap(), "moi-b");
        assert_eq!(fs::read_to_string(p.join("c.txt")).unwrap(), "moi-c");
        assert_eq!(fs::read_to_string(p.join("chi_tieu.json")).unwrap(), "{\"cu\":1}");
        assert_eq!(fs::read_to_string(p.join("bi_mat/khoa_van_tay")).unwrap(), "van-tay");
        assert_eq!(fs::read_to_string(p.join("bi_mat/mo-dun/x/y/z.log")).unwrap(), "log-cu");
        assert!(!p.join("a.txt-wal").exists(), "-wal cũ phải theo bản trước");
        assert!(!p.join(".khoi-phuc-cho").exists());
    }

    #[test]
    fn trao_tung_tep_va_cat_ngang_moi_buoc_deu_di_tiep_duoc() {
        // 6 lần đổi tên: a-wal, a, a vào; b, b vào; c vào.
        for dung in 0_usize..=6_usize {
            let p = canh();
            let _ = ap_dung_khoi_phuc_cho_voi_diem_dung(&p, Some(dung)).unwrap();
            ap_dung_khoi_phuc_cho(&p).unwrap();
            kiem_moi(&p);
            let _ = fs::remove_dir_all(&p);
        }
    }

    #[test]
    fn cho_do_khong_san_sang_bi_xoa() {
        let p = canh();
        fs::remove_file(p.join(".khoi-phuc-cho/SAN_SANG.json")).unwrap();
        fs::create_dir_all(p.join(".khoi-phuc-kiem-x/du_lieu/bi_mat")).unwrap();
        fs::write(p.join(".khoi-phuc-kiem-x/du_lieu/bi_mat/a.json"), "{}").unwrap();
        ap_dung_khoi_phuc_cho(&p).unwrap();
        assert!(!p.join(".khoi-phuc-cho").exists());
        assert!(!p.join(".khoi-phuc-kiem-x").exists());
        assert_eq!(fs::read_to_string(p.join("a.txt")).unwrap(), "cu-a");
        let _ = fs::remove_dir_all(&p);
    }
}
}

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::ErrorKind;
use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

use aes_gcm::aead::{Aead, KeyInit, Payload};
use aes_gcm::{Aes256Gcm, Nonce};
use axum::Router;
use axum::body::{Body, Bytes};
use axum::extract::{Request, State};
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::Response;
use axum::routing::{delete, post};
use chon_model_rs::thuan::id_hop_le;
use loi_openai_thuan_rs::thuan::nhac_lai;
use rand::{RngCore, rngs::OsRng};
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use zeroize::Zeroizing;

use crate::AppState;
use crate::cau_hinh::CauHinh;
use crate::crypto::BoGiaiMaKhoa;
use crate::kho::{
    BanGhiKhoaKhach, BanGhiNguoiDung, doc_khoa_khach_chi_doc, doc_nguoi_dung_chi_doc,
    duong_an_toan_trong_goc, giai_ma_tep_bi_mat, la_ma_pham_vi, ma_hoa_tep_bi_mat,
    nap_snapshot_va_model,
};
use crate::loi::LoiApi;
use crate::quan_tri::tien_ich::{
    doc_than_json_mac_dinh, gan_no_store, ghi_nguyen_tu_quyen, json_no_store, loi_no_store,
    tao_thu_muc_rieng, xoa_tep_neu_co,
};
use crate::ssrf::kiem_va_phan_giai_url;
use crate::thoi_gian::{ghi_iso_utc_secs, parse_iso_utc_secs, unix_now_secs};

const MAGIC: &[u8; 9] = b"W2ABACKUP";
const PHIEN_BAN: u8 = 1_u8;
const KIEU_THO: u8 = 0_u8;
const KIEU_MA_HOA: u8 = 1_u8;

const SCRYPT_N: u32 = 32_768_u32;
const SCRYPT_R: u32 = 8_u32;
const SCRYPT_P: u32 = 1_u32;
const SCRYPT_LOG_N: u8 = 15_u8;
const MUOI_LEN: usize = 16_usize;
const NONCE_LEN: usize = 12_usize;
const TAG_LEN: usize = 16_usize;
const HEADER_THO_LEN: usize = 11_usize;
const HEADER_MA_HOA_LEN: usize = 51_usize;

const TRAN_TONG: usize = 2_usize * 1024_usize * 1024_usize;
const TRAN_MOI_TEP: usize = 1024_usize * 1024_usize;
const TRAN_SO_THANH_VIEN: usize = 256_usize;
const TRAN_TEP_TAI_LEN: usize =
    TRAN_TONG + (TRAN_SO_THANH_VIEN + 2_usize) * 4096_usize + HEADER_MA_HOA_LEN + TAG_LEN;

const TAR_BLOCK: usize = 512_usize;
const TRAN_PAX_PAYLOAD: usize = 16_usize * 1024_usize;
const TRAN_SCRYPT_DONG_THOI: usize = 2_usize;
const TOI_DA_BAN_TRUOC: usize = 3_usize;
const TIEN_TO_BAN_TRUOC: &str = ".truoc-khoi-phuc-";
const CU_GIAY_TOI_DA: i64 = 30_i64 * 86_400_i64;
const TOI_DA_PHAN_TU_PHAM_VI: usize = 64_usize;
const TOI_DA_NHAN_KHOA: usize = 200_usize;
const TOI_DA_NHAN_DANH_TINH: usize = 100_usize;
const TOI_DA_EMAIL: usize = 254_usize;
const TOI_DA_URL_DIA_CHI: usize = 2048_usize;
const TOI_DA_HEADER_DIA_CHI: usize = 260_usize;
const TOI_DA_SO_BUOC_COMBO: usize = 20_usize;
const TOI_DA_KHA_NANG_COMBO: usize = 20_usize;
const TOI_DA_MO_TA_COMBO: usize = 500_usize;
const TOI_DA_HEADER_THEM: usize = 16_usize;
const TOI_DA_HEADER_TEN: usize = 256_usize;
const TOI_DA_HEADER_GIA_TRI: usize = 8192_usize;
const HONG_B_TOI_DA: u64 = 2_u64;
const HONG_D_TOI_DA: u64 = 2_u64;

const TEP_CONG_KHAI: &[&str] = &[
    "combo.json",
    "dia_chi.json",
    "khoa_khach.json",
    "model.json",
    "modules.json",
    "nguon_git.json",
    "tu_xa.json",
];
const ID_DANH_RIENG_MODULE: &[&str] = &["catalog", "thong-bao", "nap-lai", "tu-xa"];
const TEN_DANH_RIENG_COMBO: &[&str] = &["combo", "trang-thai"];
const HEADER_HOP_BY_HOP: &[&str] = &[
    "connection",
    "keep-alive",
    "proxy-authenticate",
    "proxy-authorization",
    "te",
    "trailer",
    "transfer-encoding",
    "upgrade",
];
const HEADER_CAM_DAT_TAY: &[&str] = &["host", "content-length"];

/// Trạng thái đồng thời của tuyến sao lưu/khôi phục (một lượt khôi phục, giới hạn scrypt).
pub struct TrangThaiSaoLuu {
    dang_khoi_phuc: AtomicBool,
    scrypt_sem: Arc<tokio::sync::Semaphore>,
    /// Một lượt sao lưu đầy đủ mỗi lúc, giữ tới khi gửi xong: thư mục tạm và dung lượng ổ chỉ của một lượt.
    day_du_sem: Arc<tokio::sync::Semaphore>,
    luot_kiem: Mutex<LuotKiem>,
}

impl Default for TrangThaiSaoLuu {
    fn default() -> Self {
        Self {
            dang_khoi_phuc: AtomicBool::new(false),
            scrypt_sem: Arc::new(tokio::sync::Semaphore::new(TRAN_SCRYPT_DONG_THOI)),
            day_du_sem: Arc::new(tokio::sync::Semaphore::new(1)),
            luot_kiem: Mutex::default(),
        }
    }
}

fn giu_suat_scrypt(
    tt: &TrangThaiSaoLuu,
) -> Result<tokio::sync::OwnedSemaphorePermit, LoiApi> {
    tt.scrypt_sem.clone().try_acquire_owned().map_err(|_| {
        LoiApi::new(
            429_u16,
            "Hệ thống đang xử lý quá nhiều yêu cầu sao lưu/khôi phục có mật khẩu — thử lại sau ít giây.",
            Some("rate_limit_error"),
            Some("sao_luu_dang_ban"),
        )
        .voi_tieu_de("Retry-After", "5")
    })
}

fn giu_suat_day_du(
    tt: &TrangThaiSaoLuu,
) -> Result<tokio::sync::OwnedSemaphorePermit, LoiApi> {
    tt.day_du_sem.clone().try_acquire_owned().map_err(|_| {
        LoiApi::new(
            429_u16,
            "Đang có một bản sao lưu đầy đủ khác chưa tải xong — thử lại sau.",
            Some("rate_limit_error"),
            Some("sao_luu_dang_ban"),
        )
        .voi_tieu_de("Retry-After", "30")
    })
}

fn giu_khoa_combo(m: &Mutex<()>) -> MutexGuard<'_, ()> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

struct KhoaKhoiPhucGuard<'a> {
    co: &'a AtomicBool,
}

impl Drop for KhoaKhoiPhucGuard<'_> {
    fn drop(&mut self) {
        self.co.store(false, Ordering::Release);
    }
}

fn giu_khoa_khoi_phuc(tt: &TrangThaiSaoLuu) -> Result<KhoaKhoiPhucGuard<'_>, LoiApi> {
    if tt
        .dang_khoi_phuc
        .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
        .is_err()
    {
        return Err(LoiApi::new(
            429_u16,
            "Đang có một lượt khôi phục khác — thử lại sau ít giây.",
            Some("rate_limit_error"),
            Some("khoi_phuc_dang_chay"),
        )
        .voi_tieu_de("Retry-After", "5"));
    }
    Ok(KhoaKhoiPhucGuard {
        co: &tt.dang_khoi_phuc,
    })
}

/// Dựng router con cho `/api/sao-luu` và `/api/khoi-phuc`.
pub fn tao_router() -> Router<AppState> {
    Router::new()
        .route("/api/sao-luu", post(tao_sao_luu_handler))
        .route("/api/khoi-phuc", post(khoi_phuc_handler))
        .route("/api/khoi-phuc/cho", delete(xoa_cho_handler))
}

fn loi_sai_sao_luu(thong_diep: impl Into<String>) -> LoiApi {
    LoiApi::new(
        400_u16,
        thong_diep,
        Some("invalid_request_error"),
        Some("sao_luu_khong_hop_le"),
    )
}

fn loi_khong_hop_le_chung() -> LoiApi {
    loi_sai_sao_luu("Bản sao lưu không hợp lệ.")
}

fn loi_duong_kho() -> LoiApi {
    LoiApi::new(
        409_u16,
        "Đường tệp hoặc thư mục của kho dữ liệu không an toàn.",
        Some("conflict_error"),
        Some("duong_kho_khong_an_toan"),
    )
}

fn sha256_hex(data: &[u8]) -> String {
    format!("{:x}", Sha256::digest(data))
}

fn ghi_nhat_ky_qt(
    state: &AppState,
    muc: &str,
    tom_tat: &str,
    them: BTreeMap<String, Value>,
) {
    state
        .xac_thuc_web
        .ghi_nhat_ky(state, "quan_tri", muc, tom_tat, them);
}

fn bay_gio_iso() -> String {
    ghi_iso_utc_secs(unix_now_secs())
}

fn ngay_hien_tai_utc() -> String {
    let iso = bay_gio_iso();
    iso.get(..10).unwrap_or("1970-01-01").to_string()
}

fn dau_thoi_gian_ban_truoc() -> String {
    let iso = bay_gio_iso();
    let s = iso.strip_suffix("+00:00").unwrap_or(&iso);
    s.chars()
        .filter(|c| c.is_ascii_digit())
        .take(14)
        .collect::<String>()
        .into_bytes()
        .chunks(8)
        .map(|c| String::from_utf8_lossy(c).into_owned())
        .collect::<Vec<String>>()
        .join("-")
}

fn hex_ngau_nhien(so_byte: usize) -> String {
    let mut buf = vec![0_u8; so_byte];
    OsRng.fill_bytes(&mut buf);
    let mut out = String::with_capacity(so_byte * 2_usize);
    for b in buf {
        use std::fmt::Write as _;
        let _ = write!(&mut out, "{b:02x}");
    }
    out
}

// ───────────── kiểm tra tên tệp và phạm vi sao lưu ─────────────

fn la_hex_thuong(s: &str, do_dai: usize) -> bool {
    s.len() == do_dai
        && s.bytes()
            .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

fn la_sha_commit(s: &str) -> bool {
    la_hex_thuong(s, 40_usize)
}

fn la_sha256_hex(s: &str) -> bool {
    la_hex_thuong(s, 64_usize)
}

fn la_ten_bi_mat_hop_le(s: &str) -> bool {
    let rest = s.strip_prefix('_').unwrap_or(s);
    let b = rest.as_bytes();
    (2_usize..=41_usize).contains(&b.len())
        && (b[0].is_ascii_lowercase() || b[0].is_ascii_digit())
        && b[1..]
            .iter()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == b'_' || *c == b'-')
}

fn la_id_phien_hop_le(s: &str) -> bool {
    let b = s.as_bytes();
    (1_usize..=64_usize).contains(&b.len())
        && (b[0].is_ascii_lowercase() || b[0].is_ascii_digit())
        && b[1..]
            .iter()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == b'_' || *c == b'-')
}

fn la_id_khoa_hop_le(s: &str) -> bool {
    let b = s.as_bytes();
    (1_usize..=64_usize).contains(&b.len())
        && b.iter()
            .all(|c| c.is_ascii_alphanumeric() || *c == b'_' || *c == b'-')
}

fn la_id_danh_tinh_hop_le(s: &str) -> bool {
    s.strip_prefix("dt-")
        .is_some_and(|duoi| la_hex_thuong(duoi, 16_usize))
}

fn la_mau_khoa_kpp(s: &str) -> bool {
    let b = s.as_bytes();
    (1_usize..=64_usize).contains(&b.len())
        && b[0].is_ascii_alphanumeric()
        && b[1..]
            .iter()
            .all(|c| c.is_ascii_alphanumeric() || *c == b'_' || *c == b'-')
}

fn la_ma_kha_nang(s: &str) -> bool {
    let b = s.as_bytes();
    (1_usize..=31_usize).contains(&b.len())
        && b[0].is_ascii_lowercase()
        && b[1..]
            .iter()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == b'_')
}

fn la_tien_to_hop_le(s: &str) -> bool {
    let b = s.as_bytes();
    (1_usize..=41_usize).contains(&b.len())
        && b[0].is_ascii_alphanumeric()
        && b[1..].iter().all(|c| {
            c.is_ascii_alphanumeric() || *c == b'.' || *c == b'_' || *c == b'-'
        })
}

fn la_duong_rel_chuan(rel: &str) -> bool {
    if rel.is_empty()
        || rel.starts_with('/')
        || rel.ends_with('/')
        || rel
            .bytes()
            .any(|b| b == 0_u8 || b == b'\r' || b == b'\n' || b == b'\\')
    {
        return false;
    }
    rel.split('/')
        .all(|seg| !seg.is_empty() && seg != "." && seg != "..")
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LoaiBoKiem {
    Modules,
    TuXa,
    NguonGit,
    DiaChi,
    Model,
    Combo,
    KhoaKhach,
    KhoiPhucPhien,
    DanhTinh,
    DoiTuong,
}

fn bo_kiem_cua(rel: &str) -> Option<LoaiBoKiem> {
    match rel {
        "modules.json" => return Some(LoaiBoKiem::Modules),
        "tu_xa.json" => return Some(LoaiBoKiem::TuXa),
        "nguon_git.json" => return Some(LoaiBoKiem::NguonGit),
        "dia_chi.json" => return Some(LoaiBoKiem::DiaChi),
        "model.json" => return Some(LoaiBoKiem::Model),
        "combo.json" => return Some(LoaiBoKiem::Combo),
        "khoa_khach.json" => return Some(LoaiBoKiem::KhoaKhach),
        "bi_mat/khoi_phuc_phien.json" => return Some(LoaiBoKiem::KhoiPhucPhien),
        "bi_mat/danh_tinh.json" => return Some(LoaiBoKiem::DanhTinh),
        _ => {}
    }
    let parts: Vec<&str> = rel.split('/').collect();
    if parts.len() == 2_usize && parts[0] == "bi_mat" {
        if let Some(ten) = parts[1].strip_suffix(".json")
            && la_ten_bi_mat_hop_le(ten)
        {
            return Some(LoaiBoKiem::DoiTuong);
        }
        return None;
    }
    if parts.len() == 4_usize
        && parts[0] == "bi_mat"
        && (parts[1] == "phien" || parts[1] == "mo-dun")
        && let Some(tk) = parts[3].strip_suffix(".json")
        && la_id_phien_hop_le(parts[2])
        && la_id_phien_hop_le(tk)
    {
        return Some(LoaiBoKiem::DoiTuong);
    }
    None
}

fn la_tep_cho_phep(rel: &str) -> bool {
    if !la_duong_rel_chuan(rel) {
        return false;
    }
    rel == "manifest.json" || bo_kiem_cua(rel).is_some()
}

fn quyen_tep(rel: &str) -> u32 {
    if rel.starts_with("bi_mat/") || rel == "khoa_khach.json" || rel == "combo.json" {
        0o600
    } else {
        0o644
    }
}

fn duong_du_lieu(goc: &Path, rel: &str) -> Result<PathBuf, LoiApi> {
    duong_an_toan_trong_goc(goc, rel).map_err(|_| loi_duong_kho())
}

// ───────────── POSIX USTAR tar thuần Rust (không nén) ─────────────

fn tach_prefix_name_ustar(rel: &str) -> Result<(&str, &str), LoiApi> {
    if rel.is_empty() || rel.bytes().any(|b| b == 0_u8) {
        return Err(loi_khong_hop_le_chung());
    }
    if rel.len() <= 100_usize {
        return Ok(("", rel));
    }
    for (idx, ch) in rel.char_indices().rev() {
        if ch == '/' {
            let prefix = &rel[..idx];
            let name = &rel[idx + 1_usize..];
            if !prefix.is_empty()
                && !name.is_empty()
                && prefix.len() <= 155_usize
                && name.len() <= 100_usize
            {
                return Ok((prefix, name));
            }
        }
    }
    Err(loi_sai_sao_luu("Tên tệp trong bản sao lưu quá dài cho định dạng tar USTAR."))
}

fn ghi_octal(dich: &mut [u8], gia_tri: u64) -> Result<(), LoiApi> {
    let so_chu_so = dich.len().saturating_sub(1_usize);
    let s = format!("{gia_tri:0width$o}", width = so_chu_so);
    if s.len() > so_chu_so {
        return Err(loi_sai_sao_luu("Giá trị kích thước vượt giới hạn tiêu đề tar."));
    }
    dich[..so_chu_so].copy_from_slice(s.as_bytes());
    dich[so_chu_so] = 0_u8;
    Ok(())
}

fn tao_tar(muc: &[(String, Vec<u8>)]) -> Result<Vec<u8>, LoiApi> {
    let now_u64 = u64::try_from(unix_now_secs().max(0_i64)).unwrap_or(0_u64) & 0x1_ffff_ffff_u64;
    let mut out = Vec::new();
    for (rel, data) in muc {
        let (prefix, name) = tach_prefix_name_ustar(rel)?;
        let mut hdr = [0_u8; TAR_BLOCK];
        hdr[..name.len()].copy_from_slice(name.as_bytes());
        ghi_octal(&mut hdr[100..108], 0o600_u64)?;
        ghi_octal(&mut hdr[108..116], 0_u64)?;
        ghi_octal(&mut hdr[116..124], 0_u64)?;
        let co_u64 = u64::try_from(data.len())
            .map_err(|_| loi_sai_sao_luu("Kích thước tệp vượt giới hạn."))?;
        ghi_octal(&mut hdr[124..136], co_u64)?;
        ghi_octal(&mut hdr[136..148], now_u64)?;
        hdr[148..156].fill(b' ');
        hdr[156] = b'0';
        hdr[257..263].copy_from_slice(b"ustar\0");
        hdr[263..265].copy_from_slice(b"00");
        if !prefix.is_empty() {
            hdr[345..345 + prefix.len()].copy_from_slice(prefix.as_bytes());
        }
        let sum: u32 = hdr.iter().map(|&b| u32::from(b)).sum();
        let chksum_str = format!("{sum:06o}\0 ");
        hdr[148..156].copy_from_slice(chksum_str.as_bytes());

        out.extend_from_slice(&hdr);
        out.extend_from_slice(data);
        let du = data.len() % TAR_BLOCK;
        if du != 0_usize {
            out.resize(out.len() + (TAR_BLOCK - du), 0_u8);
        }
    }
    out.resize(out.len() + TAR_BLOCK * 2_usize, 0_u8);
    Ok(out)
}

fn co_dau_hieu_nen(data: &[u8]) -> bool {
    // gzip (1f 8b), bzip2 ("BZh"), xz (fd 37 7a 58 5a 00), zstd (28 b5 2f fd)
    data.starts_with(&[0x1f_u8, 0x8b_u8])
        || data.starts_with(b"BZh")
        || data.starts_with(&[0xfd_u8, 0x37_u8, 0x7a_u8, 0x58_u8, 0x5a_u8, 0x00_u8])
        || data.starts_with(&[0x28_u8, 0xb5_u8, 0x2f_u8, 0xfd_u8])
}

fn doc_so_octal_tar(field: &[u8]) -> Option<u64> {
    if field.first().is_some_and(|&b| (b & 0x80_u8) != 0_u8) {
        return None;
    }
    let end = field.iter().position(|&b| b == 0_u8).unwrap_or(field.len());
    let sliced = field[..end].trim_ascii();
    if sliced.is_empty() || !sliced.iter().all(|b| matches!(b, b'0'..=b'7')) {
        return None;
    }
    let s = std::str::from_utf8(sliced).ok()?;
    u64::from_str_radix(s, 8).ok()
}

fn doc_chuoi_c_tar(field: &[u8]) -> Option<&str> {
    let end = field.iter().position(|&b| b == 0_u8).unwrap_or(field.len());
    std::str::from_utf8(&field[..end]).ok()
}

fn doc_pax_path(payload: &[u8]) -> Result<String, LoiApi> {
    let mut pos: usize = 0_usize;
    let mut found: Option<String> = None;

    while pos < payload.len() {
        let rest = &payload[pos..];
        let Some(sp) = rest.iter().position(|&b| b == b' ') else {
            return Err(loi_sai_sao_luu(
                "Bản sao lưu không hợp lệ (header PAX hỏng).",
            ));
        };
        let len_bytes = &rest[..sp];
        if len_bytes.is_empty()
            || !len_bytes.iter().all(|b| b.is_ascii_digit())
            || (len_bytes.len() > 1_usize && len_bytes[0] == b'0')
        {
            return Err(loi_sai_sao_luu(
                "Bản sao lưu không hợp lệ (header PAX hỏng).",
            ));
        }
        let Ok(len_str) = std::str::from_utf8(len_bytes) else {
            return Err(loi_sai_sao_luu(
                "Bản sao lưu không hợp lệ (header PAX hỏng).",
            ));
        };
        let Ok(rec_len) = len_str.parse::<usize>() else {
            return Err(loi_sai_sao_luu(
                "Bản sao lưu không hợp lệ (header PAX hỏng).",
            ));
        };
        if rec_len <= sp + 2_usize || rec_len > rest.len() {
            return Err(loi_sai_sao_luu(
                "Bản sao lưu không hợp lệ (header PAX hỏng).",
            ));
        }
        let rec = &rest[..rec_len];
        if rec.last().copied() != Some(b'\n') {
            return Err(loi_sai_sao_luu(
                "Bản sao lưu không hợp lệ (header PAX hỏng).",
            ));
        }
        let kv = &rec[sp + 1_usize..rec_len - 1_usize];
        let Some(eq) = kv.iter().position(|&b| b == b'=') else {
            return Err(loi_sai_sao_luu(
                "Bản sao lưu không hợp lệ (header PAX hỏng).",
            ));
        };
        let key_bytes = &kv[..eq];
        let val_bytes = &kv[eq + 1_usize..];
        let Ok(key) = std::str::from_utf8(key_bytes) else {
            return Err(loi_sai_sao_luu(
                "Bản sao lưu không hợp lệ (header PAX hỏng).",
            ));
        };
        if key != "path" {
            return Err(loi_sai_sao_luu(format!(
                "Bản sao lưu chứa khoá PAX không được phép: {}",
                nhac_lai(key, 64_usize)
            )));
        }
        if found.is_some() || val_bytes.is_empty() || val_bytes.contains(&0_u8) {
            return Err(loi_sai_sao_luu(
                "Bản sao lưu không hợp lệ (header PAX path trùng hoặc rỗng).",
            ));
        }
        let Ok(val) = std::str::from_utf8(val_bytes) else {
            return Err(loi_sai_sao_luu(
                "Bản sao lưu không hợp lệ (header PAX path không phải UTF-8).",
            ));
        };
        found = Some(val.to_string());
        pos = pos.checked_add(rec_len).ok_or_else(|| {
            loi_sai_sao_luu("Bản sao lưu không hợp lệ (header PAX hỏng).")
        })?;
    }

    found.ok_or_else(|| {
        loi_sai_sao_luu("Bản sao lưu không hợp lệ (header PAX thiếu khoá path).")
    })
}

fn doc_tar(tar_bytes: &[u8]) -> Result<BTreeMap<String, Vec<u8>>, LoiApi> {
    if tar_bytes.len() < TAR_BLOCK || co_dau_hieu_nen(tar_bytes) {
        return Err(loi_sai_sao_luu(
            "Bản sao lưu không hợp lệ (chỉ nhận tar không nén do web2api tạo).",
        ));
    }

    let mut tho: BTreeMap<String, Vec<u8>> = BTreeMap::new();
    let mut offset: usize = 0_usize;
    let mut tong: usize = 0_usize;
    let mut pax_path: Option<String> = None;

    while offset < tar_bytes.len() {
        let Some(hdr_end) = offset.checked_add(TAR_BLOCK) else {
            return Err(loi_sai_sao_luu("Bản sao lưu không hợp lệ (tar hỏng)."));
        };
        let Some(hdr) = tar_bytes.get(offset..hdr_end) else {
            return Err(loi_sai_sao_luu("Bản sao lưu không hợp lệ (tar hỏng)."));
        };
        if hdr.iter().all(|&b| b == 0_u8) {
            break;
        }

        let Some(chksum_khai) = doc_so_octal_tar(&hdr[148..156]) else {
            return Err(loi_sai_sao_luu(
                "Bản sao lưu không hợp lệ (chỉ nhận tar không nén do web2api tạo).",
            ));
        };
        let chksum_tinh: u64 = hdr
            .iter()
            .enumerate()
            .map(|(i, &b)| {
                if (148_usize..156_usize).contains(&i) {
                    u64::from(b' ')
                } else {
                    u64::from(b)
                }
            })
            .sum();
        if chksum_khai != chksum_tinh {
            return Err(loi_sai_sao_luu(
                "Bản sao lưu không hợp lệ (chỉ nhận tar không nén do web2api tạo).",
            ));
        }

        let la_ustar = &hdr[257..263] == b"ustar\0" && &hdr[263..265] == b"00";
        let la_gnu = &hdr[257..265] == b"ustar  \0";
        if !la_ustar && !la_gnu {
            return Err(loi_sai_sao_luu(
                "Bản sao lưu không hợp lệ (chỉ nhận tar không nén do web2api tạo).",
            ));
        }

        let typeflag = hdr[156];
        let Some(co_u64) = doc_so_octal_tar(&hdr[124..136]) else {
            return Err(loi_sai_sao_luu("Bản sao lưu không hợp lệ (tar hỏng)."));
        };
        let Ok(co) = usize::try_from(co_u64) else {
            return Err(loi_sai_sao_luu(
                "Bản sao lưu không hợp lệ (vượt trần giải nén).",
            ));
        };
        let Some(tong_moi) = tong.checked_add(co) else {
            return Err(loi_sai_sao_luu(
                "Bản sao lưu không hợp lệ (vượt trần giải nén).",
            ));
        };
        if typeflag == b'x' {
            if pax_path.is_some() {
                return Err(loi_sai_sao_luu(
                    "Bản sao lưu không hợp lệ (nhiều header PAX liên tiếp).",
                ));
            }
            if co == 0_usize || co > TRAN_PAX_PAYLOAD || tong_moi > TRAN_TONG {
                return Err(loi_sai_sao_luu(format!(
                    "Bản sao lưu không hợp lệ (header PAX vượt trần {} KiB).",
                    TRAN_PAX_PAYLOAD / 1024_usize
                )));
            }
            tong = tong_moi;

            let du = co % TAR_BLOCK;
            let pad = if du == 0_usize {
                0_usize
            } else {
                TAR_BLOCK - du
            };
            let Some(co_dem) = co.checked_add(pad) else {
                return Err(loi_sai_sao_luu("Bản sao lưu không hợp lệ (tar hỏng)."));
            };
            let Some(data_end) = hdr_end.checked_add(co) else {
                return Err(loi_sai_sao_luu(
                    "Bản sao lưu không hợp lệ (header PAX bị cắt cụt).",
                ));
            };
            let Some(next_offset) = hdr_end.checked_add(co_dem) else {
                return Err(loi_sai_sao_luu(
                    "Bản sao lưu không hợp lệ (header PAX bị cắt cụt).",
                ));
            };
            let Some(data) = tar_bytes.get(hdr_end..data_end) else {
                return Err(loi_sai_sao_luu(
                    "Bản sao lưu không hợp lệ (header PAX bị cắt cụt).",
                ));
            };
            if next_offset > tar_bytes.len() {
                return Err(loi_sai_sao_luu(
                    "Bản sao lưu không hợp lệ (header PAX bị cắt cụt).",
                ));
            }
            pax_path = Some(doc_pax_path(data)?);
            offset = next_offset;
            continue;
        }

        if tho.len() >= TRAN_SO_THANH_VIEN {
            return Err(loi_sai_sao_luu(format!(
                "Bản sao lưu không hợp lệ (quá {TRAN_SO_THANH_VIEN} tệp)."
            )));
        }

        let ten_day_du = match pax_path.take() {
            Some(p) => p,
            None => {
                let Some(name_raw) = doc_chuoi_c_tar(&hdr[0..100]) else {
                    return Err(loi_sai_sao_luu("Bản sao lưu không hợp lệ (tar hỏng)."));
                };
                let prefix_raw = if la_ustar {
                    let Some(p) = doc_chuoi_c_tar(&hdr[345..500]) else {
                        return Err(loi_sai_sao_luu("Bản sao lưu không hợp lệ (tar hỏng)."));
                    };
                    p
                } else {
                    ""
                };
                if prefix_raw.is_empty() {
                    name_raw.to_string()
                } else {
                    format!("{prefix_raw}/{name_raw}")
                }
            }
        };

        if typeflag != b'0' && typeflag != 0_u8 {
            return Err(loi_sai_sao_luu(format!(
                "Bản sao lưu chứa thành phần không phải tệp thường: {}",
                nhac_lai(&ten_day_du, 128_usize)
            )));
        }
        if !la_tep_cho_phep(&ten_day_du) {
            return Err(loi_sai_sao_luu(format!(
                "Bản sao lưu chứa tệp ngoài phạm vi cho phép: {}",
                nhac_lai(&ten_day_du, 128_usize)
            )));
        }
        if tho.contains_key(&ten_day_du) {
            return Err(loi_sai_sao_luu(format!(
                "Bản sao lưu chứa tệp trùng tên: {}",
                nhac_lai(&ten_day_du, 128_usize)
            )));
        }

        if co > TRAN_MOI_TEP || tong_moi > TRAN_TONG {
            return Err(loi_sai_sao_luu(format!(
                "Bản sao lưu không hợp lệ (vượt trần giải nén: mỗi tệp ≤ {} MiB, tổng ≤ {} MiB).",
                TRAN_MOI_TEP / (1024_usize * 1024_usize),
                TRAN_TONG / (1024_usize * 1024_usize),
            )));
        }
        tong = tong_moi;

        let du = co % TAR_BLOCK;
        let pad = if du == 0_usize {
            0_usize
        } else {
            TAR_BLOCK - du
        };
        let Some(co_dem) = co.checked_add(pad) else {
            return Err(loi_sai_sao_luu("Bản sao lưu không hợp lệ (tar hỏng)."));
        };
        let Some(data_end) = hdr_end.checked_add(co) else {
            return Err(loi_sai_sao_luu(format!(
                "Bản sao lưu không hợp lệ (tệp {} bị cắt cụt).",
                nhac_lai(&ten_day_du, 128_usize)
            )));
        };
        let Some(next_offset) = hdr_end.checked_add(co_dem) else {
            return Err(loi_sai_sao_luu(format!(
                "Bản sao lưu không hợp lệ (tệp {} bị cắt cụt).",
                nhac_lai(&ten_day_du, 128_usize)
            )));
        };
        let Some(data) = tar_bytes.get(hdr_end..data_end) else {
            return Err(loi_sai_sao_luu(format!(
                "Bản sao lưu không hợp lệ (tệp {} bị cắt cụt).",
                nhac_lai(&ten_day_du, 128_usize)
            )));
        };
        if next_offset > tar_bytes.len() {
            return Err(loi_sai_sao_luu(format!(
                "Bản sao lưu không hợp lệ (tệp {} bị cắt cụt).",
                nhac_lai(&ten_day_du, 128_usize)
            )));
        }

        tho.insert(ten_day_du, data.to_vec());
        offset = next_offset;
    }

    if pax_path.is_some() {
        return Err(loi_sai_sao_luu(
            "Bản sao lưu không hợp lệ (header PAX mồ côi).",
        ));
    }

    Ok(tho)
}

// ───────────── mã hoá / giải mã gói .w2a ─────────────

fn dan_xuat_khoa_scrypt(
    mat_khau: &[u8],
    muoi: &[u8],
) -> Result<Zeroizing<[u8; 32]>, LoiApi> {
    let params = scrypt::Params::new(SCRYPT_LOG_N, SCRYPT_R, SCRYPT_P, 32_usize)
        .map_err(|_| loi_khong_hop_le_chung())?;
    let mut khoa = Zeroizing::new([0_u8; 32]);
    scrypt::scrypt(mat_khau, muoi, &params, &mut *khoa)
        .map_err(|_| loi_khong_hop_le_chung())?;
    Ok(khoa)
}

async fn dong_goi_w2a(
    tar_bytes: Vec<u8>,
    mat_khau: Option<Zeroizing<String>>,
    tt: &TrangThaiSaoLuu,
) -> Result<Vec<u8>, LoiApi> {
    let goi = if let Some(mk) = mat_khau {
        let _suat = giu_suat_scrypt(tt)?;
        tokio::task::spawn_blocking(move || -> Result<Vec<u8>, LoiApi> {
            let _suat = _suat;
            let mut muoi = [0_u8; MUOI_LEN];
            let mut nonce = [0_u8; NONCE_LEN];
            OsRng.fill_bytes(&mut muoi);
            OsRng.fill_bytes(&mut nonce);

            let mut header = Vec::with_capacity(HEADER_MA_HOA_LEN);
            header.extend_from_slice(MAGIC);
            header.push(PHIEN_BAN);
            header.push(KIEU_MA_HOA);
            header.extend_from_slice(&SCRYPT_N.to_be_bytes());
            header.extend_from_slice(&SCRYPT_R.to_be_bytes());
            header.extend_from_slice(&SCRYPT_P.to_be_bytes());
            header.extend_from_slice(&muoi);
            header.extend_from_slice(&nonce);

            let khoa = dan_xuat_khoa_scrypt(mk.as_bytes(), &muoi)?;
            let cipher = Aes256Gcm::new_from_slice(&*khoa)
                .map_err(|_| loi_khong_hop_le_chung())?;
            let ban_ma = cipher
                .encrypt(
                    Nonce::from_slice(&nonce),
                    Payload {
                        msg: &tar_bytes,
                        aad: &header,
                    },
                )
                .map_err(|_| loi_khong_hop_le_chung())?;

            let mut out = Vec::with_capacity(header.len() + ban_ma.len());
            out.extend_from_slice(&header);
            out.extend_from_slice(&ban_ma);
            Ok(out)
        })
        .await
        .map_err(|_| loi_khong_hop_le_chung())??
    } else {
        let mut out = Vec::with_capacity(HEADER_THO_LEN + tar_bytes.len());
        out.extend_from_slice(MAGIC);
        out.push(PHIEN_BAN);
        out.push(KIEU_THO);
        out.extend_from_slice(&tar_bytes);
        out
    };

    if goi.len() > TRAN_TEP_TAI_LEN {
        return Err(LoiApi::new(
            400_u16,
            "Bản sao lưu vượt trần khôi phục.",
            Some("invalid_request_error"),
            Some("sao_luu_qua_lon"),
        ));
    }
    Ok(goi)
}

async fn giai_ma_goi_w2a(
    du_lieu: Vec<u8>,
    mat_khau: Option<Zeroizing<String>>,
    tt: &TrangThaiSaoLuu,
) -> Result<Vec<u8>, LoiApi> {
    if du_lieu.len() < HEADER_THO_LEN || du_lieu.len() > TRAN_TEP_TAI_LEN {
        return Err(loi_khong_hop_le_chung());
    }
    if &du_lieu[..9] != MAGIC || du_lieu[9] != PHIEN_BAN {
        return Err(loi_khong_hop_le_chung());
    }
    match du_lieu[10] {
        KIEU_THO => Ok(du_lieu[HEADER_THO_LEN..].to_vec()),
        KIEU_MA_HOA => {
            if du_lieu.len() < HEADER_MA_HOA_LEN + TAG_LEN {
                return Err(loi_khong_hop_le_chung());
            }
            let Some(mk) = mat_khau.filter(|s| !s.is_empty()) else {
                return Err(loi_khong_hop_le_chung());
            };
            let n = u32::from_be_bytes([du_lieu[11], du_lieu[12], du_lieu[13], du_lieu[14]]);
            let r = u32::from_be_bytes([du_lieu[15], du_lieu[16], du_lieu[17], du_lieu[18]]);
            let p = u32::from_be_bytes([du_lieu[19], du_lieu[20], du_lieu[21], du_lieu[22]]);
            if (n, r, p) != (SCRYPT_N, SCRYPT_R, SCRYPT_P) {
                return Err(loi_khong_hop_le_chung());
            }
            let _suat = giu_suat_scrypt(tt)?;
            tokio::task::spawn_blocking(move || -> Result<Vec<u8>, LoiApi> {
                let _suat = _suat;
                let header = &du_lieu[..HEADER_MA_HOA_LEN];
                let muoi = &du_lieu[23..39];
                let nonce = &du_lieu[39..51];
                let ban_ma = &du_lieu[HEADER_MA_HOA_LEN..];

                let khoa = dan_xuat_khoa_scrypt(mk.as_bytes(), muoi)?;
                let cipher = Aes256Gcm::new_from_slice(&*khoa)
                    .map_err(|_| loi_khong_hop_le_chung())?;
                cipher
                    .decrypt(
                        Nonce::from_slice(nonce),
                        Payload {
                            msg: ban_ma,
                            aad: header,
                        },
                    )
                    .map_err(|_| loi_khong_hop_le_chung())
            })
            .await
            .map_err(|_| loi_khong_hop_le_chung())?
        }
        _ => Err(loi_khong_hop_le_chung()),
    }
}

// ───────────── tạo bản sao lưu (POST /api/sao-luu) ─────────────

fn thu_thap_bi_mat(
    goc: &Path,
    kem_phien: bool,
    mut tep_can_sao: &mut Vec<(String, PathBuf)>,
) -> Result<(), LoiApi> {
    let tm_bimat = duong_du_lieu(goc, "bi_mat")?;
    if tm_bimat.is_dir() {
        // Lỗi duyệt từng mục phải dừng sao lưu, không lặng lẽ bỏ
        // tệp bí mật khỏi bản sao lưu (g090 A4).
        let rd = fs::read_dir(&tm_bimat).map_err(|_| loi_duong_kho())?;
        let mut entries: Vec<PathBuf> = Vec::new();
        for e in rd {
            entries.push(e.map_err(|_| {
                loi_sai_sao_luu("Không duyệt được thư mục bi_mat khi sao lưu.")
            })?.path());
        }
        entries.sort();
        for p in entries {
            let Some(ten) = p.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            let rel = format!("bi_mat/{ten}");
            if la_tep_cho_phep(&rel) && duong_du_lieu(goc, &rel)?.is_file() {
                tep_can_sao.push((rel, p));
            }
        }

        let tm_modun = duong_du_lieu(goc, "bi_mat/mo-dun")?;
        if tm_modun.is_dir() {
            thu_thap_json_de_quy(goc, &tm_modun, &mut tep_can_sao)?;
        }
    }
    if kem_phien {
        let tm_phien = duong_du_lieu(goc, "bi_mat/phien")?;
        if tm_phien.is_dir() {
            thu_thap_json_de_quy(goc, &tm_phien, &mut tep_can_sao)?;
        }
    }
    Ok(())
}

fn doc_modules_git(goc: &Path) -> Result<Vec<Value>, LoiApi> {
    let mut modules_git: Vec<Value> = Vec::new();
    let tm_modules = duong_du_lieu(goc, "modules")?;
    if tm_modules.is_dir()
        && let Ok(rd) = fs::read_dir(&tm_modules)
    {
        let mut dirs: Vec<PathBuf> = rd.flatten().map(|e| e.path()).collect();
        dirs.sort();
        for d in dirs {
            let Some(name) = d.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            if !id_hop_le(name) {
                continue;
            }
            let rel_nguon = format!("modules/{name}/.nguon.json");
            let p_nguon = duong_du_lieu(goc, &rel_nguon)?;
            if p_nguon.is_file() {
                let Ok(raw) = fs::read(&p_nguon) else {
                    continue;
                };
                let Ok(val) = serde_json::from_slice::<Value>(&raw) else {
                    continue;
                };
                let Some(obj) = val.as_object() else {
                    continue;
                };
                let sha = obj
                    .get("sha_commit")
                    .and_then(Value::as_str)
                    .filter(|s| la_sha_commit(s))
                    .map(|s| Value::String(s.to_string()))
                    .unwrap_or(Value::Null);
                modules_git.push(json!({
                    "id": name,
                    "sha_commit": sha,
                }));
            }
        }
    }
    Ok(modules_git)
}

// ───────────── tạo bản sao lưu đời 2 (đầy đủ, luôn có mật khẩu) ─────────────

const TRAN_TONG_V2: u64 = 512_u64 * 1024_u64 * 1024_u64;

/// Mục không vào gói đời 2: (đường đầu hoặc mẫu đuôi, lý do). Mọi tệp còn lại đều vào.
const BO_QUA: &[(&str, &str)] = &[
    ("bi_mat", "bí mật đi đường riêng đã giải mã"),
    ("phien_web.json", "phiên đăng nhập"),
    ("nhat_ky", "nhật ký"),
    ("tep_tao", "tệp sinh ra"),
    ("video", "tệp sinh ra, lớn"),
    ("modules", "mã module tải lại từ nguồn git, đã ghi sha"),
    ("claude-cli", "hồ sơ tiến trình ngoài, đăng nhập lại"),
    ("ho-so-grok", "hồ sơ tiến trình ngoài, đăng nhập lại"),
    ("manifest.json", "bản kê do gói tự tạo"),
    ("thong_tin.json", "thông tin do bản sao lưu tự tạo"),
    ("*.lock", "tệp khoá"),
    ("*.tmp", "tệp tạm"),
    ("*.temp", "tệp tạm"),
    ("*.tam", "tệp tạm"),
    ("*-wal", "tệp phụ SQLite, dữ liệu đã chụp bằng VACUUM INTO"),
    ("*-shm", "tệp phụ SQLite"),
    ("*-journal", "tệp phụ SQLite"),
    (".truoc-khoi-phuc-*", "bản trước khôi phục"),
    (".khoi-phuc-cho", "thư mục chờ khôi phục"),
    (".*", "mục bắt đầu bằng dấu chấm"),
];

fn ly_do_bo_qua(rel: &str) -> Option<&'static str> {
    let ten = rel.rsplit('/').next().unwrap_or(rel);
    for (mau, ly_do) in BO_QUA {
        let khop = if let Some(duoi) = mau.strip_prefix('*') {
            ten.ends_with(duoi)
        } else if let Some(dau) = mau.strip_suffix('*') {
            ten.starts_with(dau)
        } else {
            rel == *mau || rel.starts_with(&format!("{mau}/"))
        };
        if khop {
            return Some(ly_do);
        }
    }
    None
}

const DAU_THU_MUC_TAM: &str = ".sao-luu-tam-";

/// Thư mục tạm của một lượt sao lưu đời 2; xoá ở mọi nhánh bằng `Drop`, xoá xong mới trả suất.
struct ThuMucTamSaoLuu {
    duong: PathBuf,
    _suat: tokio::sync::OwnedSemaphorePermit,
}

impl Drop for ThuMucTamSaoLuu {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.duong);
    }
}

fn tao_thu_muc_tam_sao_luu(
    goc: &Path,
    suat: tokio::sync::OwnedSemaphorePermit,
) -> Result<ThuMucTamSaoLuu, LoiApi> {
    // Đang giữ suất duy nhất nên mọi thư mục tạm còn lại đều là của lượt trước bị ngắt giữa chừng.
    if let Ok(rd) = fs::read_dir(goc) {
        for e in rd.flatten().filter(|e| e.file_name().to_string_lossy().starts_with(DAU_THU_MUC_TAM)) {
            // Liên kết tượng trưng thì chỉ gỡ liên kết, không đi theo.
            let _ = if e.file_type().is_ok_and(|t| t.is_dir()) {
                fs::remove_dir_all(e.path())
            } else {
                fs::remove_file(e.path())
            };
        }
    }
    let duong = goc.join(format!("{DAU_THU_MUC_TAM}{}", hex_ngau_nhien(8_usize)));
    tao_thu_muc_rieng(&duong).map_err(|_| loi_duong_kho())?;
    Ok(ThuMucTamSaoLuu { duong, _suat: suat })
}

#[cfg(test)]
mod kiem_sua_sao_luu_v2 {
    use super::*;

    fn goc_tam() -> PathBuf {
        let goc = std::env::temp_dir().join(format!(
            "w2a-sao-luu-v2-kiem-{}",
            hex_ngau_nhien(8_usize)
        ));
        fs::create_dir_all(&goc).unwrap();
        goc
    }

    #[test]
    fn moi_luc_mot_luot_va_don_ban_sot() {
        let goc = goc_tam();
        let sot = goc.join(".sao-luu-tam-sot");
        fs::create_dir_all(&sot).unwrap();
        fs::write(sot.join("do.json"), b"{}").unwrap();
        let tt = TrangThaiSaoLuu::default();
        let suat = giu_suat_day_du(&tt).map_err(|_| "suất").unwrap();
        let tam = tao_thu_muc_tam_sao_luu(&goc, suat).map_err(|_| "tạo tạm").unwrap();
        assert!(!sot.exists(), "bản sót phải được dọn");
        assert!(giu_suat_day_du(&tt).is_err(), "chưa gửi xong thì lượt khác phải chờ");
        drop(tam);
        assert!(giu_suat_day_du(&tt).is_ok());
        assert!(fs::read_dir(&goc).unwrap().next().is_none(), "không còn thư mục tạm nào");
        let _ = fs::remove_dir_all(&goc);
    }

    #[test]
    fn o_gan_day_thi_dung_truoc_va_tep_tam_khong_vao() {
        assert!(kiem_o_trong(O_CHUA_LAI + 10, 10).is_ok());
        assert!(kiem_o_trong(O_CHUA_LAI + 9, 10).is_err());
        for ten in ["a.json.tmp", "khoa.12.34.tam", ".an", "bi_mat/x.json"] {
            assert!(ly_do_bo_qua(ten).is_some(), "{ten}");
        }
        assert!(ly_do_bo_qua("vai.json").is_none());
    }

    #[test]
    fn tran_truoc_chup_khong_tinh_co_nguon_sqlite() {
        let goc = goc_tam();
        let db = goc.join("kho.db");
        fs::write(&db, b"SQLite format 3\0").unwrap();
        // Nguồn SQLite vượt trần vì trang trống vẫn được chụp VACUUM INTO;
        // trần chỉ xét cỡ bản chụp sau đó.
        let tep_db = vec![("kho.db".to_string(), db, TRAN_TONG_V2 + 1_u64)];
        assert!(kiem_tran_truoc_chup(&tep_db).is_ok());

        // Dữ liệu thật lớn hơn phần còn lại: dừng trước khi ghi bản chụp.
        let that = goc.join("that.db");
        rusqlite::Connection::open(&that).unwrap().execute_batch("CREATE TABLE t(v); INSERT INTO t VALUES (randomblob(200000));").unwrap();
        let dich = goc.join("chup/that.db");
        assert!(chup_tep_v2(&that, &dich, "that.db", 100_000).is_err());
        assert!(!dich.exists(), "vượt trần thì chưa được ghi gì");
        assert!(chup_tep_v2(&that, &dich, "that.db", 1_000_000).is_ok());

        let thuong = goc.join("lon.json");
        fs::write(&thuong, b"{}").unwrap();
        let tep_thuong = vec![("lon.json".to_string(), thuong, TRAN_TONG_V2 + 1_u64)];
        assert!(kiem_tran_truoc_chup(&tep_thuong).is_err());
        let _ = fs::remove_dir_all(&goc);
    }

    #[cfg(unix)]
    #[test]
    fn duyet_bao_loi_ten_khong_utf8_thay_vi_bo_qua() {
        use std::os::unix::ffi::OsStrExt as _;

        let goc = goc_tam();
        let ten_xau = std::ffi::OsStr::from_bytes(b"tep-\xff.json");
        fs::write(goc.join(ten_xau), b"{}").unwrap();
        let mut tep = Vec::new();
        let mut bo_qua = Vec::new();
        assert!(
            duyet_du_lieu_v2(&goc, "", &mut tep, &mut bo_qua).is_err(),
            "tệp thường tên không phải UTF-8 phải làm cả lượt lỗi, không trả bản thiếu"
        );
        let _ = fs::remove_dir_all(&goc);

        // Liên kết tượng trưng tên không phải UTF-8 vẫn chỉ bị bỏ qua như cũ.
        let goc = goc_tam();
        std::os::unix::fs::symlink("/etc/hostname", goc.join(ten_xau)).unwrap();
        let mut tep = Vec::new();
        let mut bo_qua = Vec::new();
        assert!(duyet_du_lieu_v2(&goc, "", &mut tep, &mut bo_qua).is_ok());
        assert!(tep.is_empty());
        let _ = fs::remove_dir_all(&goc);
    }
}

fn duyet_du_lieu_v2(
    goc: &Path,
    rel_dir: &str,
    tep: &mut Vec<(String, PathBuf, u64)>,
    bo_qua: &mut Vec<Value>,
) -> Result<(), LoiApi> {
    let dir = if rel_dir.is_empty() {
        goc.to_path_buf()
    } else {
        goc.join(rel_dir)
    };
    let rd = fs::read_dir(&dir).map_err(|_| {
        loi_sai_sao_luu(format!("Không liệt kê được thư mục {rel_dir} khi sao lưu."))
    })?;
    let mut entries: Vec<PathBuf> = Vec::new();
    for e in rd {
        entries.push(
            e.map_err(|_| loi_sai_sao_luu("Không duyệt được thư mục dữ liệu khi sao lưu."))?
                .path(),
        );
    }
    entries.sort();
    for p in entries {
        let rel = p.file_name().and_then(|n| n.to_str()).map(|ten| {
            if rel_dir.is_empty() {
                ten.to_string()
            } else {
                format!("{rel_dir}/{ten}")
            }
        });
        // Xét tên trước khi chạm tệp: máy chủ ghi nguyên tử nên tệp tạm có thể biến mất bất cứ lúc nào.
        if let Some((rel, ly_do)) = rel.as_deref().and_then(|rel| Some((rel, ly_do_bo_qua(rel)?))) {
            bo_qua.push(json!({"duong": rel, "ly_do": ly_do}));
            continue;
        }
        let meta = match fs::symlink_metadata(&p) {
            Ok(meta) => meta,
            // Vừa liệt kê đã không còn: tệp bị xoá thật, không phải bản sao thiếu.
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(_) => {
                return Err(loi_sai_sao_luu(format!(
                    "Không xem được mục {} khi sao lưu.",
                    rel.as_deref().unwrap_or(&p.to_string_lossy())
                )));
            }
        };
        if meta.file_type().is_symlink() {
            bo_qua.push(json!({
                "duong": rel.unwrap_or_else(|| p.to_string_lossy().into_owned()),
                "ly_do": "liên kết tượng trưng"
            }));
            continue;
        }
        // Tên không phải UTF-8 không ghi được vào gói: lỗi cả lượt thay vì
        // lặng lẽ trả bản sao thiếu tệp (thư mục cũng vậy, bên trong có dữ liệu).
        let Some(rel) = rel else {
            return Err(loi_sai_sao_luu(format!(
                "Tên mục {} không phải UTF-8, không tạo bản sao lưu thiếu tệp.",
                p.to_string_lossy()
            )));
        };
        if meta.is_dir() {
            duyet_du_lieu_v2(goc, &rel, tep, bo_qua)?;
        } else if meta.is_file() {
            tep.push((rel, p, meta.len()));
        } else {
            bo_qua.push(json!({"duong": rel, "ly_do": "không phải tệp thường"}));
        }
    }
    Ok(())
}

fn la_tep_sqlite(nguon: &Path) -> bool {
    use std::io::Read as _;
    let mut dau = [0_u8; 16];
    fs::File::open(nguon)
        .and_then(|mut f| f.read_exact(&mut dau))
        .is_ok()
        && &dau == b"SQLite format 3\0"
}

/// Kiểm trần trước khi chụp chỉ với tệp thường. SQLite không tính cỡ nguồn
/// ở bước này vì trang trống bị `VACUUM INTO` bỏ đi; cỡ bản chụp được tính
/// vào tổng ngay sau khi chụp trong `tao_goi_v2`.
fn kiem_tran_truoc_chup(tep: &[(String, PathBuf, u64)]) -> Result<(), LoiApi> {
    let mut tong: u64 = 0_u64;
    let mut lon_nhat: (String, u64) = (String::new(), 0_u64);
    for (rel, nguon, co) in tep {
        if la_tep_sqlite(nguon) {
            continue;
        }
        tong = tong.saturating_add(*co);
        if *co > lon_nhat.1 {
            lon_nhat = (rel.clone(), *co);
        }
    }
    if tong > TRAN_TONG_V2 {
        return Err(loi_vuot_tran_v2(&lon_nhat.0, lon_nhat.1));
    }
    Ok(())
}

/// Chừa lại cho các lượt ghi khác của máy chủ trong lúc sao lưu.
const O_CHUA_LAI: u64 = 256_u64 * 1024_u64 * 1024_u64;

fn kiem_o_trong(trong: u64, can: u64) -> Result<(), LoiApi> {
    if trong >= can.saturating_add(O_CHUA_LAI) {
        return Ok(());
    }
    Err(LoiApi::new(
        507_u16,
        format!(
            "Ổ dữ liệu còn {} MiB, sao lưu đầy đủ cần chừng {} MiB. Dọn bớt rồi thử lại.",
            trong / (1024_u64 * 1024_u64),
            can.saturating_add(O_CHUA_LAI) / (1024_u64 * 1024_u64),
        ),
        Some("server_error"),
        Some("o_dia_day"),
    ))
}

fn chup_tep_v2(nguon: &Path, dich: &Path, rel: &str, con_lai: u64) -> Result<u64, LoiApi> {
    if let Some(cha) = dich.parent() {
        tao_thu_muc_rieng(cha).map_err(|_| loi_duong_kho())?;
    }
    let la_sqlite = la_tep_sqlite(nguon);
    if !la_sqlite {
        let co = fs::metadata(nguon).map_err(|_| loi_duong_kho())?.len();
        if co > con_lai {
            return Err(loi_vuot_tran_v2(rel, co));
        }
    }
    if la_sqlite {
        // Chụp nhất quán kể cả dữ liệu còn trong WAL; hỏng thì lỗi cả lượt, nêu tên tệp.
        let ket_noi = rusqlite::Connection::open_with_flags(
            nguon,
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
        )
        .map_err(|_| loi_chup_sqlite(rel))?;
        // Trang đang dùng là cỡ bản chụp; vượt trần thì dừng trước khi ghi ra ổ.
        let so = |ten: &str| ket_noi.pragma_query_value(None, ten, |h| h.get::<_, i64>(0)).map_err(|_| loi_chup_sqlite(rel));
        let co = (so("page_count")? - so("freelist_count")?).max(0).saturating_mul(so("page_size")?) as u64;
        if co > con_lai {
            return Err(loi_vuot_tran_v2(rel, co));
        }
        ket_noi
            .execute("VACUUM INTO ?1", [dich.to_string_lossy().as_ref()])
            .map_err(|_| loi_chup_sqlite(rel))?;
    } else {
        fs::copy(nguon, dich)
            .map_err(|_| loi_sai_sao_luu(format!("Không chép được tệp {rel} khi sao lưu.")))?;
    }
    fs::metadata(dich)
        .map(|m| m.len())
        .map_err(|_| loi_duong_kho())
}

fn loi_chup_sqlite(rel: &str) -> LoiApi {
    LoiApi::new(
        500_u16,
        format!("Không chụp được tệp SQLite {rel} khi sao lưu, không trả bản thiếu."),
        Some("server_error"),
        Some("sao_luu_khong_doc_duoc"),
    )
}

fn loi_vuot_tran_v2(tep_lon_nhat: &str, co_lon_nhat: u64) -> LoiApi {
    LoiApi::new(
        400_u16,
        format!(
            "Bản sao lưu vượt trần {} MiB; mục {tep_lon_nhat} nặng {} MiB.",
            TRAN_TONG_V2 / (1024_u64 * 1024_u64),
            co_lon_nhat / (1024_u64 * 1024_u64),
        ),
        Some("invalid_request_error"),
        Some("sao_luu_qua_lon"),
    )
}

/// Tạo gói đời 2 trong thư mục tạm; người gọi giữ thư mục tới khi gửi xong.
fn tao_goi_v2(
    cau_hinh: &CauHinh,
    bo_giai_ma: &dyn BoGiaiMaKhoa,
    mat_khau: &str,
    kem_phien: bool,
    suat: tokio::sync::OwnedSemaphorePermit,
) -> Result<(ThuMucTamSaoLuu, PathBuf, usize), LoiApi> {
    let goc = &cau_hinh.data_dir;
    let tam = tao_thu_muc_tam_sao_luu(goc, suat)?;
    let tm_du_lieu = tam.duong.join("du_lieu");
    tao_thu_muc_rieng(&tm_du_lieu).map_err(|_| loi_duong_kho())?;

    let mut tep: Vec<(String, PathBuf, u64)> = Vec::new();
    let mut bo_qua: Vec<Value> = Vec::new();
    duyet_du_lieu_v2(goc, "", &mut tep, &mut bo_qua)?;

    // Bí mật đi đường riêng: gom và giải mã đúng như đời 1.
    let mut tep_bi_mat: Vec<(String, PathBuf)> = Vec::new();
    thu_thap_bi_mat(goc, kem_phien, &mut tep_bi_mat)?;

    // Trần trước khi chụp chỉ tính tệp thường; SQLite tính theo cỡ bản chụp
    // VACUUM INTO ở vòng dưới, không tính cỡ nguồn còn trang trống.
    kiem_tran_truoc_chup(&tep)?;
    // Bản chụp và gói cùng nằm trên ổ dữ liệu tới khi gửi xong. Không đo được ổ thì vẫn làm.
    let can = tep.iter().map(|(_, _, co)| *co).fold(0_u64, u64::saturating_add).min(TRAN_TONG_V2).saturating_mul(2_u64);
    if let Some(trong) = crate::api_he_thong::doc_dia(goc)["trong"].as_u64() {
        kiem_o_trong(trong, can)?;
    }
    let mut tong: u64 = 0_u64;
    let mut lon_nhat: (String, u64) = (String::new(), 0_u64);
    let mut ghi_nhan = |rel: &str, co: u64, tong: &mut u64, lon_nhat: &mut (String, u64)| {
        *tong = tong.saturating_add(co);
        if co > lon_nhat.1 {
            *lon_nhat = (rel.to_string(), co);
        }
    };

    let mut ds_rel: Vec<String> = Vec::new();
    for (rel, nguon, _) in &tep {
        let co = chup_tep_v2(nguon, &tm_du_lieu.join(rel), rel, TRAN_TONG_V2.saturating_sub(tong))?;
        ghi_nhan(rel, co, &mut tong, &mut lon_nhat);
        if tong > TRAN_TONG_V2 {
            return Err(loi_vuot_tran_v2(&lon_nhat.0, lon_nhat.1));
        }
        ds_rel.push(rel.clone());
    }
    // Bí mật đã giải mã chỉ giữ trong bộ nhớ rồi ghi thẳng vào gói mã hoá.
    let mut bo_nho: BTreeMap<String, Vec<u8>> = BTreeMap::new();
    for (rel, p) in &tep_bi_mat {
        let loi_doc = || loi_sai_sao_luu(format!("Không đọc/giải mã được tệp {rel} khi sao lưu."));
        let raw = fs::read(p).map_err(|_| loi_doc())?;
        let data = giai_ma_tep_bi_mat(p, &raw, cau_hinh, bo_giai_ma).map_err(|_| loi_doc())?;
        let val = serde_json::from_slice::<Value>(&data).map_err(|_| {
            loi_sai_sao_luu(format!("Tệp {rel} không phải JSON hợp lệ, không tạo bản sao lưu hỏng."))
        })?;
        let data = serde_json::to_vec_pretty(&val).unwrap_or(data);
        ghi_nhan(rel, data.len() as u64, &mut tong, &mut lon_nhat);
        if tong > TRAN_TONG_V2 {
            return Err(loi_vuot_tran_v2(&lon_nhat.0, lon_nhat.1));
        }
        bo_nho.insert(rel.clone(), data);
        ds_rel.push(rel.clone());
    }

    let thong_tin = json!({
        "phien_ban_may_chu": crate::phien_ban(),
        "tao_luc": bay_gio_iso(),
        "modules_git": doc_modules_git(goc)?,
        "co_phien": tep_bi_mat.iter().any(|(rel, _)| rel.starts_with("bi_mat/phien/")),
        "bo_qua": bo_qua,
    });
    let thong_tin_bytes = serde_json::to_vec_pretty(&thong_tin)
        .map_err(|_| loi_sai_sao_luu("Không tạo được thong_tin.json."))?;
    ghi_nhan("thong_tin.json", thong_tin_bytes.len() as u64, &mut tong, &mut lon_nhat);
    ds_rel.push("thong_tin.json".to_string());
    bo_nho.insert("thong_tin.json".to_string(), thong_tin_bytes);

    if tong > TRAN_TONG_V2 {
        return Err(loi_vuot_tran_v2(&lon_nhat.0, lon_nhat.1));
    }

    ds_rel.sort();
    let duong_thuc: Vec<PathBuf> = ds_rel.iter().map(|rel| tm_du_lieu.join(rel)).collect();
    let ds_tep: Vec<goi_v2::TepNguon<'_>> = ds_rel
        .iter()
        .zip(&duong_thuc)
        .map(|(rel, thuc)| goi_v2::TepNguon {
            duong_dan_tuong_doi: rel,
            nguon: bo_nho.get(rel).map_or(goi_v2::Nguon::Tep(thuc), |chu| goi_v2::Nguon::BoNho(chu)),
        })
        .collect();
    let duong_goi = tam.duong.join("goi.w2a");
    let tep_goi = fs::File::create(&duong_goi).map_err(|_| loi_duong_kho())?;
    goi_v2::ghi_goi_v2(mat_khau, &ds_tep, tep_goi).map_err(|e| match e {
        goi_v2::LoiGoi::NoiDung(s) => loi_sai_sao_luu(s),
        _ => LoiApi::new(
            500_u16,
            "Không ghi được gói sao lưu.",
            Some("server_error"),
            Some("sao_luu_khong_ghi_duoc"),
        ),
    })?;
    let so_tep = ds_rel.len();
    Ok((tam, duong_goi, so_tep))
}

fn thu_thap_va_dong_tar(
    cau_hinh: &CauHinh,
    bo_giai_ma: &dyn BoGiaiMaKhoa,
    co_mat_khau: bool,
    kem_phien: bool,
) -> Result<(Vec<u8>, usize), LoiApi> {
    let goc = &cau_hinh.data_dir;
    let mut tep_can_sao: Vec<(String, PathBuf)> = Vec::new();

    for &ten in TEP_CONG_KHAI {
        let p = duong_du_lieu(goc, ten)?;
        if p.is_file() {
            tep_can_sao.push((ten.to_string(), p));
        }
    }

    if co_mat_khau {
        thu_thap_bi_mat(goc, kem_phien, &mut tep_can_sao)?;
    }

    let modules_git = doc_modules_git(goc)?;

    if tep_can_sao.len() + 1_usize > TRAN_SO_THANH_VIEN {
        return Err(LoiApi::new(
            400_u16,
            format!("Quá {TRAN_SO_THANH_VIEN} tệp — vượt trần khôi phục."),
            Some("invalid_request_error"),
            Some("sao_luu_qua_lon"),
        ));
    }

    let mut noi_dung_cac_tep: Vec<(String, Vec<u8>)> = Vec::new();
    let mut danh_sach_tep: Vec<Value> = Vec::new();
    let mut tong_kich_thuoc: usize = 0_usize;
    let mut tinh_kich_thuoc = |rel: &str, kich_thuoc: usize| -> Result<(), LoiApi> {
        if kich_thuoc > TRAN_MOI_TEP || kich_thuoc > TRAN_TONG - tong_kich_thuoc {
            let thong_diep = if rel == "manifest.json" {
                "Tổng dữ liệu kèm manifest vượt trần khôi phục.".to_string()
            } else {
                format!(
                    "Tệp {rel} hoặc tổng dữ liệu vượt trần khôi phục (mỗi tệp ≤ {} MiB, tổng ≤ {} MiB).",
                    TRAN_MOI_TEP / (1024_usize * 1024_usize),
                    TRAN_TONG / (1024_usize * 1024_usize),
                )
            };
            return Err(LoiApi::new(
                400_u16,
                thong_diep,
                Some("invalid_request_error"),
                Some("sao_luu_qua_lon"),
            ));
        }
        tong_kich_thuoc += kich_thuoc;
        Ok(())
    };

    for (rel, p) in tep_can_sao {
        let loi_doc = || {
            loi_sai_sao_luu(format!("Không đọc/giải mã được tệp {rel} khi sao lưu."))
        };
        let raw = fs::read(&p).map_err(|_| loi_doc())?;
        let bi_mat = rel.starts_with("bi_mat/");
        let data = if bi_mat {
            giai_ma_tep_bi_mat(&p, &raw, cau_hinh, bo_giai_ma).map_err(|_| loi_doc())?
        } else {
            raw
        };
        let val = serde_json::from_slice::<Value>(&data).map_err(|_| {
            loi_sai_sao_luu(format!(
                "Tệp {rel} không phải JSON hợp lệ, không tạo bản sao lưu hỏng."
            ))
        })?;
        let data = if bi_mat {
            serde_json::to_vec_pretty(&val).unwrap_or(data)
        } else {
            data
        };
        tinh_kich_thuoc(&rel, data.len())?;
        danh_sach_tep.push(json!({
            "duong": rel,
            "sha256": sha256_hex(&data),
            "kich_thuoc": data.len(),
        }));
        noi_dung_cac_tep.push((rel, data));
    }

    let manifest = json!({
        "phien_ban": PHIEN_BAN,
        "tao_luc": bay_gio_iso(),
        "tep": danh_sach_tep,
        "modules_git": modules_git,
        "co_bi_mat": co_mat_khau,
        "co_phien": co_mat_khau && kem_phien,
        "ghi_chu": if co_mat_khau {
            Value::Null
        } else {
            Value::String("đã bỏ bí mật vì không có mật khẩu".to_string())
        },
    });
    let manifest_bytes = serde_json::to_vec_pretty(&manifest)
        .map_err(|_| loi_sai_sao_luu("Không tạo được manifest.json."))?;

    tinh_kich_thuoc("manifest.json", manifest_bytes.len())?;
    let so_tep = noi_dung_cac_tep.len();
    let mut goi_tar: Vec<(String, Vec<u8>)> = Vec::with_capacity(so_tep + 1_usize);
    goi_tar.push(("manifest.json".to_string(), manifest_bytes));
    goi_tar.extend(noi_dung_cac_tep);
    let tar_bytes = tao_tar(&goi_tar)?;
    Ok((tar_bytes, so_tep))
}

fn thu_thap_json_de_quy(
    goc: &Path,
    dir: &Path,
    ra: &mut Vec<(String, PathBuf)>,
) -> Result<(), LoiApi> {
    let rel = dir.strip_prefix(goc).map_err(|_| loi_duong_kho())?;
    let rd = fs::read_dir(dir).map_err(|_| {
        loi_sai_sao_luu(format!("Không liệt kê được thư mục {} khi sao lưu.", rel.display()))
    })?;
    let loi_duyet = || {
        loi_sai_sao_luu(format!("Không duyệt được thư mục {} khi sao lưu.", rel.display()))
    };
    let mut entries: Vec<PathBuf> = Vec::new();
    for e in rd {
        entries.push(e.map_err(|_| loi_duyet())?.path());
    }
    entries.sort();
    for p in entries {
        // Không xem được một mục đã liệt kê thì dừng, không báo
        // thành công với bản sao lưu thiếu phiên (g090 A4).
        let meta = fs::symlink_metadata(&p).map_err(|_| loi_duyet())?;
        if meta.file_type().is_symlink() {
            continue;
        }
        if meta.is_dir() {
            thu_thap_json_de_quy(goc, &p, ra)?;
        } else if meta.is_file()
            && p.extension().and_then(|e| e.to_str()) == Some("json")
            && let Ok(rel_path) = p.strip_prefix(goc)
        {
            let rel = rel_path
                .components()
                .filter_map(|c| c.as_os_str().to_str())
                .collect::<Vec<&str>>()
                .join("/");
            if la_tep_cho_phep(&rel) && duong_du_lieu(goc, &rel)?.is_file() {
                ra.push((rel, p));
            }
        }
    }
    Ok(())
}

async fn tao_sao_luu_handler(State(state): State<AppState>, req: Request) -> Response {
    match xu_ly_tao_sao_luu(&state, req).await {
        Ok(resp) => resp,
        Err(loi) => loi_no_store(loi),
    }
}

async fn xu_ly_tao_sao_luu(state: &AppState, req: Request) -> Result<Response, LoiApi> {
    let (_, phien) = crate::xac_thuc_web::nguoi_goi_quan_tri(state, &req)?;
    crate::xac_thuc_web::kiem_step_up(state, &phien)?;
    let than = doc_than_json_mac_dinh(state, req).await?;

    let kem_phien = match than.get("kem_phien") {
        None => false,
        Some(Value::Bool(b)) => *b,
        Some(_) => {
            return Err(LoiApi::new(
                400_u16,
                "«kem_phien» phải là true/false.",
                Some("invalid_request_error"),
                Some("invalid_request"),
            ));
        }
    };

    let mat_khau: Option<Zeroizing<String>> = match than.get("mat_khau") {
        None | Some(Value::Null) => None,
        Some(Value::String(s)) => {
            let trimmed = s.trim();
            if trimmed.is_empty() {
                None
            } else if trimmed.chars().count() < 12_usize {
                ghi_nhat_ky_qt(
                    state,
                    "canh_bao",
                    "Tạo bản sao lưu thất bại: mật khẩu quá ngắn (< 12 ký tự)",
                    BTreeMap::new(),
                );
                return Err(LoiApi::new(
                    400_u16,
                    "Mật khẩu sao lưu phải có ít nhất 12 ký tự.",
                    Some("invalid_request_error"),
                    Some("mat_khau_ngan"),
                ));
            } else {
                Some(Zeroizing::new(trimmed.to_string()))
            }
        }
        Some(_) => {
            ghi_nhat_ky_qt(
                state,
                "canh_bao",
                "Tạo bản sao lưu thất bại: mật khẩu không phải chuỗi",
                BTreeMap::new(),
            );
            return Err(LoiApi::new(
                400_u16,
                "Mật khẩu phải là chuỗi hoặc null.",
                Some("invalid_request_error"),
                Some("mat_khau_khong_hop_le"),
            ));
        }
    };

    // «day_du»: gói đời 2 đủ mọi kho. Phải nêu rõ vì gói này chỉ khôi phục được bằng đường đời 2.
    let day_du = match than.get("day_du") {
        None => false,
        Some(Value::Bool(b)) => *b,
        Some(_) => {
            return Err(LoiApi::new(400_u16, "«day_du» phải là true/false.", Some("invalid_request_error"), Some("invalid_request")));
        }
    };
    if day_du && mat_khau.is_none() {
        return Err(LoiApi::new(
            400_u16,
            "Bản sao lưu đầy đủ có dữ liệu riêng nên phải đặt mật khẩu.",
            Some("invalid_request_error"),
            Some("can_mat_khau"),
        ));
    }

    let co_mat_khau = mat_khau.is_some();
    let cau_hinh = state.cau_hinh.clone();
    let bo_giai_ma = state.bo_giai_ma.clone();

    // Đầy đủ: gói đời 2, trả theo luồng từ tệp tạm. Còn lại: giữ nguyên đường đời 1.
    let (than_resp, so_tep, co_goi) = if let Some(mk) = mat_khau.as_ref().filter(|_| day_du).cloned() {
        let suat_day_du = giu_suat_day_du(&state.quan_tri.sao_luu)?;
        let _suat = giu_suat_scrypt(&state.quan_tri.sao_luu)?;
        let (tam, duong_goi, so_tep) = tokio::task::spawn_blocking(move || {
            let _suat = _suat;
            tao_goi_v2(&cau_hinh, bo_giai_ma.as_ref(), &mk, kem_phien, suat_day_du)
        })
        .await
        .map_err(|_| loi_khong_hop_le_chung())??;
        let co_goi = tokio::fs::metadata(&duong_goi).await.map(|m| m.len()).ok();
        let tep = tokio::fs::File::open(&duong_goi)
            .await
            .map_err(|_| loi_khong_hop_le_chung())?;
        // Giữ thư mục tạm trong trạng thái luồng: chỉ xoá khi gửi xong hoặc người tải ngắt.
        let luong = futures_util::stream::unfold((tep, tam), |(mut tep, tam)| async move {
            use tokio::io::AsyncReadExt as _;
            let mut dem = vec![0_u8; 64_usize * 1024_usize];
            match tep.read(&mut dem).await {
                Ok(0_usize) => None,
                Ok(n) => {
                    dem.truncate(n);
                    Some((Ok::<Bytes, std::io::Error>(Bytes::from(dem)), (tep, tam)))
                }
                Err(e) => Some((Err(e), (tep, tam))),
            }
        });
        (Body::from_stream(luong), so_tep, co_goi)
    } else {
        let (tar_bytes, so_tep) = tokio::task::spawn_blocking(move || {
            thu_thap_va_dong_tar(&cau_hinh, bo_giai_ma.as_ref(), co_mat_khau, kem_phien)
        })
        .await
        .map_err(|_| loi_khong_hop_le_chung())??;
        let du_lieu = dong_goi_w2a(tar_bytes, mat_khau, &state.quan_tri.sao_luu).await?;
        (Body::from(du_lieu), so_tep, None)
    };
    let ten_tep = format!("web2api-sao-luu-{}.w2a", ngay_hien_tai_utc());

    let mut them = BTreeMap::new();
    them.insert("co_mat_khau".to_string(), Value::Bool(co_mat_khau));
    them.insert(
        "kem_phien".to_string(),
        Value::Bool(co_mat_khau && kem_phien),
    );
    them.insert("day_du".to_string(), Value::Bool(day_du));
    them.insert("so_tep".to_string(), json!(so_tep));
    ghi_nhat_ky_qt(
        state,
        "thong_tin",
        "Tạo bản sao lưu cấu hình thành công",
        them,
    );

    let mut resp = Response::new(than_resp);
    if let Some(co) = co_goi {
        resp.headers_mut()
            .insert(header::CONTENT_LENGTH, HeaderValue::from(co));
    }
    *resp.status_mut() = StatusCode::OK;
    resp.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/octet-stream"),
    );
    if let Ok(cd) = HeaderValue::from_str(&format!("attachment; filename=\"{ten_tep}\"")) {
        resp.headers_mut().insert(header::CONTENT_DISPOSITION, cd);
    }
    gan_no_store(&mut resp);
    Ok(resp)
}

// ───────────── kiểm định dạng và toàn vẹn manifest + từng tệp ─────────────

fn giai_ma_va_kiem_manifest(
    tar_bytes: &[u8],
) -> Result<(Value, BTreeMap<String, Value>), LoiApi> {
    let mut tho = doc_tar(tar_bytes)?;
    let Some(manifest_raw) = tho.remove("manifest.json") else {
        return Err(loi_sai_sao_luu(
            "Bản sao lưu không hợp lệ (thiếu manifest.json).",
        ));
    };
    let manifest: Value = serde_json::from_slice(&manifest_raw).map_err(|_| {
        loi_sai_sao_luu("Bản sao lưu không hợp lệ (manifest.json hỏng).")
    })?;
    let Some(m_obj) = manifest.as_object() else {
        return Err(loi_sai_sao_luu(
            "Bản sao lưu không hợp lệ (manifest.json sai hình dạng).",
        ));
    };
    let Some(tep_arr) = m_obj.get("tep").and_then(Value::as_array) else {
        return Err(loi_sai_sao_luu(
            "Bản sao lưu không hợp lệ (manifest.json sai hình dạng).",
        ));
    };
    let pb = m_obj.get("phien_ban").and_then(Value::as_u64);
    if pb != Some(u64::from(PHIEN_BAN)) {
        return Err(loi_sai_sao_luu(
            "Bản sao lưu không hợp lệ (phiên bản manifest không được hỗ trợ).",
        ));
    }

    if let Some(mg_val) = m_obj.get("modules_git") {
        let Some(mg_arr) = mg_val.as_array() else {
            return Err(loi_sai_sao_luu(
                "Bản sao lưu không hợp lệ (manifest.json: «modules_git» sai hình dạng).",
            ));
        };
        for item in mg_arr {
            let Some(obj) = item.as_object() else {
                return Err(loi_sai_sao_luu(
                    "Bản sao lưu không hợp lệ (manifest.json: «modules_git» sai hình dạng).",
                ));
            };
            let Some(id) = obj.get("id").and_then(Value::as_str) else {
                return Err(loi_sai_sao_luu(
                    "Bản sao lưu không hợp lệ (manifest.json: «modules_git» sai hình dạng).",
                ));
            };
            if !id_hop_le(id) {
                return Err(loi_sai_sao_luu(
                    "Bản sao lưu không hợp lệ (manifest.json: «modules_git» sai hình dạng).",
                ));
            }
            let sha_ok = match obj.get("sha_commit") {
                None | Some(Value::Null) => true,
                Some(Value::String(s)) => la_sha_commit(s),
                Some(_) => false,
            };
            if !sha_ok {
                return Err(loi_sai_sao_luu(
                    "Bản sao lưu không hợp lệ (manifest.json: «modules_git» sai hình dạng).",
                ));
            }
        }
    }

    let mut da_khai: BTreeSet<String> = BTreeSet::new();
    for item in tep_arr {
        let Some(obj) = item.as_object() else {
            return Err(loi_sai_sao_luu(
                "Bản sao lưu không hợp lệ (manifest.json: mục «tep» sai hình dạng).",
            ));
        };
        let (Some(duong), Some(sha_khai), Some(co_khai)) = (
            obj.get("duong").and_then(Value::as_str),
            obj.get("sha256").and_then(Value::as_str),
            obj.get("kich_thuoc").and_then(Value::as_u64),
        ) else {
            return Err(loi_sai_sao_luu(
                "Bản sao lưu không hợp lệ (manifest.json: mục «tep» sai hình dạng).",
            ));
        };
        if da_khai.contains(duong) || !tho.contains_key(duong) {
            return Err(loi_sai_sao_luu(format!(
                "Bản sao lưu không hợp lệ (manifest khai trùng hoặc thiếu tệp {}).",
                nhac_lai(duong, 128_usize)
            )));
        }
        da_khai.insert(duong.to_string());
        let data = &tho[duong];
        let co_thuc = u64::try_from(data.len()).unwrap_or(u64::MAX);
        if co_thuc != co_khai || sha256_hex(data) != sha_khai {
            return Err(loi_sai_sao_luu(format!(
                "Bản sao lưu không hợp lệ (kích thước hoặc băm tệp {} sai).",
                nhac_lai(duong, 128_usize)
            )));
        }
    }

    for k in tho.keys() {
        if !da_khai.contains(k) {
            return Err(loi_sai_sao_luu(format!(
                "Bản sao lưu không hợp lệ (tệp thừa không khai: {}).",
                nhac_lai(k, 128_usize)
            )));
        }
    }

    let mut noi_dung: BTreeMap<String, Value> = BTreeMap::new();
    for (k, raw) in tho {
        let val: Value = serde_json::from_slice(&raw).map_err(|_| {
            loi_sai_sao_luu(format!(
                "Bản sao lưu không hợp lệ ({} không phải JSON hợp lệ).",
                nhac_lai(&k, 128_usize)
            ))
        })?;
        noi_dung.insert(k, val);
    }
    Ok((manifest, noi_dung))
}

fn kiem_modules(val: &Value) -> Result<Value, String> {
    let ds = val
        .as_object()
        .and_then(|o| o.get("modules"))
        .and_then(Value::as_array)
        .ok_or_else(|| r#"cần dạng {"modules": [...]}"#.to_string())?;
    let mut ra: Vec<Value> = Vec::with_capacity(ds.len());
    let mut da_thay: BTreeSet<String> = BTreeSet::new();
    for (i, m) in ds.iter().enumerate() {
        let obj = m
            .as_object()
            .ok_or_else(|| format!("modules[{i}]: «id» phải là id module hợp lệ"))?;
        let id = obj
            .get("id")
            .and_then(Value::as_str)
            .filter(|s| id_hop_le(s))
            .ok_or_else(|| format!("modules[{i}]: «id» phải là id module hợp lệ"))?;
        if !da_thay.insert(id.to_string()) {
            return Err(format!("modules[{i}]: «id» trùng mục trước"));
        }
        let cai_luc = obj
            .get("cai_luc")
            .and_then(Value::as_str)
            .ok_or_else(|| format!("modules[{i}]: «cai_luc» phải là chuỗi"))?;
        let ck = obj
            .get("cau_hinh_cong_khai")
            .and_then(Value::as_object)
            .ok_or_else(|| format!("modules[{i}]: «cau_hinh_cong_khai» phải là đối tượng"))?;
        ra.push(json!({
            "id": id,
            "cai_luc": cai_luc,
            "cau_hinh_cong_khai": Value::Object(ck.clone()),
        }));
    }
    Ok(json!({ "modules": ra }))
}

fn kiem_tu_xa_ngoai(val: &Value) -> Result<Value, String> {
    let ds = val
        .as_object()
        .and_then(|o| o.get("modules"))
        .and_then(Value::as_array)
        .ok_or_else(|| r#"cần dạng {"modules": [{...}]}"#.to_string())?;
    if !ds.iter().all(Value::is_object) {
        return Err(r#"cần dạng {"modules": [{...}]}"#.to_string());
    }
    Ok(json!({ "modules": ds.clone() }))
}

#[cfg(test)]
mod kiem_sao_luu {
    use super::*;

    #[test]
    fn header_them_dang_doi_tuong_bi_tu_choi_khong_mat_gia_tri() {
        // g091 B1: dạng {tên: giá trị} trước đây chỉ giữ tên.
        let loi = kiem_header_them_tu_xa(&json!({ "X-Thu": "gia-tri-gia" }))
            .expect_err("dạng đối tượng phải bị từ chối");
        assert!(loi.contains("header_them"), "{loi}");
    }

    #[test]
    fn header_them_dang_danh_sach_ten_van_duoc_nhan() {
        let ds = kiem_header_them_tu_xa(&json!(["X-Thu"])).unwrap();
        assert_eq!(ds, vec!["X-Thu".to_string()]);
    }

    #[test]
    fn header_them_doi_tuong_rong_thanh_danh_sach_rong() {
        let ds = kiem_header_them_tu_xa(&json!({})).unwrap();
        assert!(ds.is_empty());
    }

    #[tokio::test]
    async fn khoi_phuc_tu_xa_tu_choi_co_sai_kieu() {
        let muc = json!({
            "id": "thu-xa",
            "ten": "Module thử",
            "tien_to": "thuxa",
            "base_url": "http://localhost:8765",
            "bat": true,
            "la_nut_gpu": false,
        });
        assert!(kiem_cac_ban_ghi_tu_xa(std::slice::from_ref(&muc), true).await.is_ok());
        for truong in ["bat", "la_nut_gpu"] {
            let mut sai = muc.clone();
            sai[truong] = json!("true");
            let loi = kiem_cac_ban_ghi_tu_xa(&[sai], true)
                .await
                .expect_err("cờ dạng chuỗi phải bị từ chối");
            assert!(loi.thong_diep.contains(truong));
        }
    }

    #[tokio::test]
    async fn tu_xa_so_cau_hinh_sau_chuan_hoa() {
        let cu = json!({
            "id": "thu-xa",
            "ten": "Module thử",
            "tien_to": "thuxa",
            "base_url": "http://localhost:8765",
            "bat": true,
            "la_nut_gpu": false,
            "gioi_han_dong_thoi": "2",
            "header_them": ["X-Thu"],
            "cai_luc": "2000-01-01T00:00:00Z",
        });
        let mut moi = kiem_cac_ban_ghi_tu_xa(std::slice::from_ref(&cu), true)
            .await.unwrap().remove(0);
        moi["cai_luc"] = json!("2001-01-01T00:00:00Z");
        let cu = cu.as_object().unwrap();
        assert!(tu_xa_cung_cau_hinh(cu, &moi));
        for (k, v) in [
            ("bat", json!(false)),
            ("la_nut_gpu", json!(true)),
            ("gioi_han_dong_thoi", json!(3)),
            ("header_them", json!(["X-Khac"])),
        ] {
            let mut doi = moi.clone();
            doi[k] = v;
            assert!(!tu_xa_cung_cau_hinh(cu, &doi), "{k}");
        }
    }

    fn thu_muc_thu(ten: &str) -> PathBuf {
        let p = std::env::temp_dir().join(format!(
            "w2a-sao-luu-{ten}-{}-{}",
            std::process::id(),
            hex_ngau_nhien(3_usize)
        ));
        let _ = fs::remove_dir_all(&p);
        fs::create_dir_all(&p).expect("thư mục thử");
        p
    }

    fn trang_thai_thu(goc: &Path) -> AppState {
        let goc_chu = goc.to_string_lossy().into_owned();
        AppState::moi(CauHinh::tu_tra_cuu(move |ten| {
            (ten == "WEB2API_DATA").then(|| goc_chu.clone())
        }))
        .expect("AppState thử")
    }

    #[tokio::test]
    async fn sao_luu_tep_json_rong_bi_tu_choi() {
        // g090 A1: tệp rỗng đóng gói được nhưng khôi phục thì từ chối cả gói.
        let goc = thu_muc_thu("json-rong");
        fs::write(goc.join("modules.json"), b"").expect("ghi tệp rỗng");
        let st = trang_thai_thu(&goc);
        let kq = thu_thap_va_dong_tar(&st.cau_hinh, st.bo_giai_ma.as_ref(), false, false);
        let _ = fs::remove_dir_all(&goc);
        assert!(kq.expect_err("phải từ chối").thong_diep.contains("modules.json"));
    }

    #[tokio::test]
    async fn sao_luu_tinh_ca_manifest_vao_tran_tong() {
        // g090 A2: hai tệp vừa dưới trần tổng, cộng manifest thì vượt trần khôi phục.
        let goc = thu_muc_thu("tran-manifest");
        let noi_dung = format!("{{\"pad\":\"{}\"}}", "a".repeat(1_048_400_usize - 10_usize));
        assert_eq!(noi_dung.len(), 1_048_400_usize);
        fs::write(goc.join("modules.json"), &noi_dung).expect("ghi modules");
        fs::write(goc.join("model.json"), &noi_dung).expect("ghi model");
        let st = trang_thai_thu(&goc);
        let kq = thu_thap_va_dong_tar(&st.cau_hinh, st.bo_giai_ma.as_ref(), false, false);
        let _ = fs::remove_dir_all(&goc);
        assert!(kq.is_err(), "manifest đẩy tổng qua trần thì phải từ chối");
    }

    #[test]
    fn sao_luu_v2_du_du_lieu_va_bo_qua_dung_luat() {
        let goc = thu_muc_thu("v2-du");
        let khoa_hex = "000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f";
        let goc_chu = goc.to_string_lossy().into_owned();
        let st = AppState::moi(CauHinh::tu_tra_cuu(move |ten| match ten {
            "WEB2API_DATA" => Some(goc_chu.clone()),
            "WEB2API_KHOA_CHINH" => Some(khoa_hex.to_string()),
            _ => None,
        }))
        .expect("AppState thử");
        for (ten, noi_dung) in [
            ("nguoi_dung.json", "{\"nguoi\":[]}"),
            ("thiet_bi.json", "{\"thiet_bi\":[]}"),
            ("quyen_nguoi.json", "{\"quyen\":[]}"),
            ("vai.json", "{\"vai\":{}}"),
            ("tep_la_chua_tung_co.json", "{\"la\":true}"),
            ("phien_web.json", "{\"phien\":[]}"),
        ] {
            fs::write(goc.join(ten), noi_dung).expect("ghi tệp thử");
        }
        fs::create_dir_all(goc.join("nhat_ky")).unwrap();
        fs::write(goc.join("nhat_ky/a.log"), "nhật ký").unwrap();
        fs::create_dir_all(goc.join("modules/mau")).unwrap();
        fs::write(goc.join("modules/mau/module.py"), "x=1").unwrap();
        // SQLite còn dữ liệu trong WAL: giữ kết nối mở khi sao lưu.
        let ket_noi = rusqlite::Connection::open(goc.join("chi_tieu.db")).unwrap();
        ket_noi
            .execute_batch(
                "PRAGMA journal_mode=WAL; CREATE TABLE t (v TEXT); INSERT INTO t VALUES ('trong-wal');",
            )
            .unwrap();
        // Bí mật mã hoá trên đĩa; gói phải chứa bản đã giải mã.
        fs::create_dir_all(goc.join("bi_mat")).unwrap();
        let p_bm = goc.join("bi_mat/khoa.json");
        let ban_ro = b"{\"khoa\":\"gia-tri-gia\"}";
        let ban_ma = ma_hoa_tep_bi_mat(&p_bm, ban_ro, &st.cau_hinh).expect("mã hoá bí mật thử");
        fs::write(&p_bm, &ban_ma).unwrap();
        fs::write(goc.join("bi_mat/khoa_van_tay"), "vân tay giả").unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink("/etc/hostname", goc.join("lien_ket.json")).unwrap();

        let (tam, duong_goi, _) =
            tao_goi_v2(&st.cau_hinh, st.bo_giai_ma.as_ref(), "mat-khau-sao-luu-dai", false, giu_suat_day_du(&st.quan_tri.sao_luu).map_err(|_| "suất").unwrap())
                .expect("tạo gói đời 2");
        let dich = thu_muc_thu("v2-mo");
        goi_v2::mo_goi_v2(
            "mat-khau-sao-luu-dai",
            fs::File::open(&duong_goi).unwrap(),
            &dich,
            TRAN_TONG_V2,
        )
        .expect("mở gói đời 2");
        for ten in [
            "nguoi_dung.json",
            "thiet_bi.json",
            "quyen_nguoi.json",
            "vai.json",
            "tep_la_chua_tung_co.json",
            "thong_tin.json",
        ] {
            assert!(dich.join(ten).is_file(), "thiếu {ten}");
        }
        for ten in [
            "phien_web.json",
            "nhat_ky/a.log",
            "modules/mau/module.py",
            "chi_tieu.db-wal",
            "bi_mat/khoa_van_tay",
            "lien_ket.json",
        ] {
            assert!(!dich.join(ten).exists(), "không được có {ten}");
        }
        let bm = fs::read(dich.join("bi_mat/khoa.json")).unwrap();
        assert!(!bm.starts_with(b"W2A1"), "bí mật trong gói phải đã giải mã");
        assert_eq!(
            serde_json::from_slice::<Value>(&bm).unwrap(),
            json!({"khoa": "gia-tri-gia"})
        );
        let ban_chup = rusqlite::Connection::open(dich.join("chi_tieu.db")).unwrap();
        let v: String = ban_chup
            .query_row("SELECT v FROM t", [], |r| r.get(0))
            .unwrap();
        assert_eq!(v, "trong-wal");
        drop(tam);
        let _ = fs::remove_dir_all(&dich);
        let _ = fs::remove_dir_all(&goc);
    }

    #[test]
    fn sao_luu_v2_sqlite_hong_loi_neu_ten_tep_va_don_tam() {
        let goc = thu_muc_thu("v2-sqlite-hong");
        let mut hong = b"SQLite format 3\0".to_vec();
        hong.extend_from_slice(&[0xff_u8; 64]);
        fs::write(goc.join("hong.db"), hong).unwrap();
        let st = trang_thai_thu(&goc);
        let loi = match tao_goi_v2(&st.cau_hinh, st.bo_giai_ma.as_ref(), "mat-khau-sao-luu-dai", false, giu_suat_day_du(&st.quan_tri.sao_luu).map_err(|_| "suất").unwrap()) {
            Ok(_) => panic!("SQLite hỏng phải lỗi cả lượt"),
            Err(e) => e,
        };
        assert!(loi.thong_diep.contains("hong.db"), "{}", loi.thong_diep);
        let con_tam = fs::read_dir(&goc)
            .unwrap()
            .flatten()
            .any(|e| e.file_name().to_string_lossy().starts_with(".sao-luu-tam-"));
        assert!(!con_tam, "thư mục tạm phải đã xoá");
        let _ = fs::remove_dir_all(&goc);
    }

    #[tokio::test]
    async fn sao_luu_bi_mat_hong_bi_tu_choi() {
        // g090 B1: bí mật hỏng không được lặng lẽ bỏ khỏi bản sao lưu.
        let goc = thu_muc_thu("bi-mat-hong");
        fs::create_dir_all(goc.join("bi_mat")).expect("thư mục bi_mat");
        fs::write(goc.join("bi_mat/thu.json"), b"khong-phai-json").expect("ghi bí mật hỏng");
        let st = trang_thai_thu(&goc);
        let kq = thu_thap_va_dong_tar(&st.cau_hinh, st.bo_giai_ma.as_ref(), true, false);
        let _ = fs::remove_dir_all(&goc);
        assert!(kq.expect_err("phải từ chối").thong_diep.contains("bi_mat/thu.json"));
    }

    #[tokio::test]
    async fn sao_luu_bi_mat_w2a1_hong_dung_o_buoc_giai_ma() {
        let goc = thu_muc_thu("w2a1-hong");
        let st = trang_thai_thu(&goc);
        fs::create_dir_all(goc.join("bi_mat")).unwrap();
        let p = goc.join("bi_mat/thu.json");
        let raw = b"W2A1";
        fs::write(&p, raw).unwrap();
        assert!(giai_ma_tep_bi_mat(&p, raw, &st.cau_hinh, st.bo_giai_ma.as_ref()).is_err());
        let loi = thu_thap_va_dong_tar(&st.cau_hinh, st.bo_giai_ma.as_ref(), true, false)
            .expect_err("không được bỏ qua bí mật không giải mã được");
        let _ = fs::remove_dir_all(&goc);
        assert_eq!(
            loi.thong_diep,
            "Không đọc/giải mã được tệp bi_mat/thu.json khi sao lưu."
        );
    }

    #[cfg(unix)]
    #[test]
    fn sao_luu_truoc_khoi_phuc_khong_bo_qua_loi_tao_lien_ket() {
        let goc = thu_muc_thu("lien-ket");
        let nguon = goc.join("nguon");
        let dich = goc.join("dich");
        fs::create_dir(&nguon).unwrap();
        fs::create_dir(&dich).unwrap();
        std::os::unix::fs::symlink("tep-thu", nguon.join("lien-ket")).unwrap();
        fs::write(dich.join("lien-ket"), b"{}").unwrap();
        let loi = chep_thu_muc_de_quy(&nguon, &dich)
            .expect_err("không tạo được liên kết thì bản lưu chưa đầy đủ");
        let _ = fs::remove_dir_all(&goc);
        assert_eq!(loi.kind(), ErrorKind::AlreadyExists);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn sao_luu_tep_cong_khai_khong_doc_duoc_bi_tu_choi() {
        // g090 A3: tệp công khai đã chọn mà không đọc được thì dừng,
        // không trả bản sao lưu thiếu cấu hình kèm cảnh báo nhật ký.
        use std::os::unix::fs::PermissionsExt;
        let goc = thu_muc_thu("tep-khong-doc");
        let p = goc.join("model.json");
        fs::write(&p, b"{}").expect("ghi model");
        fs::set_permissions(&p, fs::Permissions::from_mode(0o000)).expect("cấm đọc model");
        if fs::read(&p).is_ok() {
            // Chạy bằng root thì quyền 000 vẫn đọc được, bài này không đo được.
            let _ = fs::set_permissions(&p, fs::Permissions::from_mode(0o600));
            let _ = fs::remove_dir_all(&goc);
            return;
        }
        let st = trang_thai_thu(&goc);
        let kq = thu_thap_va_dong_tar(&st.cau_hinh, st.bo_giai_ma.as_ref(), false, false);
        let _ = fs::set_permissions(&p, fs::Permissions::from_mode(0o600));
        let _ = fs::remove_dir_all(&goc);
        assert!(kq.expect_err("phải từ chối").thong_diep.contains("model.json"));
    }

    async fn kiem_ban_sao_thu(st: &AppState) -> (Vec<u8>, KeHoachKhoiPhuc) {
        let (tar, _) = thu_thap_va_dong_tar(
            &st.cau_hinh, st.bo_giai_ma.as_ref(), false, false,
        ).unwrap();
        let goi = dong_goi_w2a(tar, None, &st.quan_tri.sao_luu).await.unwrap();
        let kh = lap_ke_hoach(st, goi.clone(), None, None).await.unwrap();
        assert!(kh.tu_choi.is_empty());
        (goi, kh)
    }

    #[tokio::test]
    async fn khoi_phuc_sau_mot_luot_dung_khoa_van_ap_dung_duoc() {
        let goc = thu_muc_thu("luot-dung-khoa");
        let st = trang_thai_thu(&goc);
        let p = goc.join("khoa_khach.json");
        let mut kho = json!({"khoa": [{
            "id": "khoa-thu",
            "nhan": "Khoá thử",
            "bam": sha256_hex(b"du-lieu-thu"),
            "bat": true,
            "pham_vi": ["*"],
            "so_luot": 0,
        }]});
        fs::write(&p, kho.to_string()).unwrap();
        let (goi, da_kiem) = kiem_ban_sao_thu(&st).await;
        assert!(da_kiem.ghi.contains_key("khoa_khach.json"));
        kho["khoa"][0]["so_luot"] = json!(1);
        kho["khoa"][0]["dung_cuoi"] = json!("2025-01-01T00:00:00Z");
        fs::write(&p, serde_json::to_vec_pretty(&kho).unwrap()).unwrap();
        let kh = lap_ke_hoach(&st, goi, None, Some(&da_kiem.sha256)).await.unwrap();
        assert!(kh.tu_choi.is_empty());
        let kq = ap_dung_va_kiem_chung_khoi_phuc(
            &st, &kh.ghi, Some(&da_kiem.dau_trang_thai),
        );
        let _ = fs::remove_dir_all(&goc);
        assert!(matches!(kq, KetQuaApDungKhoiPhuc::ThanhCong(_)));
    }

    #[tokio::test]
    async fn khoi_phuc_tu_choi_khi_them_module_sau_luc_kiem() {
        let goc = thu_muc_thu("them-module");
        let st = trang_thai_thu(&goc);
        let p = goc.join("tu_xa.json");
        fs::write(&p, br#"{"modules":[]}"#).unwrap();
        let (goi, da_kiem) = kiem_ban_sao_thu(&st).await;
        let moi = json!({"modules": [{
            "id": "thu-xa",
            "ten": "Module thử",
            "tien_to": "thuxa",
            "base_url": "https://dich-vu.invalid",
            "bat": true,
        }]}).to_string();
        fs::write(&p, &moi).unwrap();
        let kh = lap_ke_hoach(&st, goi, None, Some(&da_kiem.sha256)).await.unwrap();
        assert_eq!(kh.khac_biet["tu_xa_se_go"], json!(["thu-xa"]));
        let kq = ap_dung_va_kiem_chung_khoi_phuc(
            &st, &kh.ghi, Some(&da_kiem.dau_trang_thai),
        );
        let KetQuaApDungKhoiPhuc::LoiGhi(loi) = kq else {
            panic!("không được gỡ module chưa duyệt");
        };
        assert_eq!(loi_no_store(loi).status(), StatusCode::CONFLICT);
        assert_eq!(fs::read_to_string(&p).unwrap(), moi);
        let _ = fs::remove_dir_all(&goc);
    }

    #[tokio::test]
    async fn khoi_phuc_thieu_dau_khong_duoc_ghi() {
        let goc = thu_muc_thu("thieu-dau");
        let st = trang_thai_thu(&goc);
        let p = goc.join("tu_xa.json");
        fs::write(&p, br#"{"modules":[]}"#).unwrap();
        let (_, kh) = kiem_ban_sao_thu(&st).await;
        let kq = ap_dung_va_kiem_chung_khoi_phuc(&st, &kh.ghi, None);
        let KetQuaApDungKhoiPhuc::LoiGhi(loi) = kq else {
            panic!("thiếu dấu phải kiểm tra lại");
        };
        assert_eq!(loi_no_store(loi).status(), StatusCode::CONFLICT);
        assert_eq!(fs::read(&p).unwrap(), br#"{"modules":[]}"#);
        let _ = fs::remove_dir_all(&goc);
    }

    #[test]
    fn dau_trang_thai_doi_khi_tep_se_ghi_de_doi_ban_dau() {
        // g091 A1: tệp sẽ ghi đè xuất hiện hoặc đổi nội dung sau lúc
        // kiểm tra thì dấu phải lệch để lượt áp dụng trả 409.
        let goc = thu_muc_thu("dau-trang-thai");
        let ghi = BTreeMap::from([(
            "tu_xa.json".to_string(),
            json!({"modules": []}),
        )]);
        let dau_chua_co = dau_trang_thai_hien_tai(&goc, &ghi);
        fs::create_dir(goc.join("tu_xa.json")).expect("thư mục cùng tên tệp");
        let dau_khong_doc_duoc = dau_trang_thai_hien_tai(&goc, &ghi);
        fs::remove_dir(goc.join("tu_xa.json")).expect("xoá thư mục thử");
        fs::write(goc.join("tu_xa.json"), b"{\"modules\":[]}").expect("ghi tu_xa");
        let dau_co_tep = dau_trang_thai_hien_tai(&goc, &ghi);
        fs::write(goc.join("tu_xa.json"), b"{\"modules\":[{\"id\":\"thu\"}]}")
            .expect("đổi tu_xa");
        let dau_da_doi = dau_trang_thai_hien_tai(&goc, &ghi);
        let _ = fs::remove_dir_all(&goc);
        assert_ne!(dau_chua_co, dau_khong_doc_duoc);
        assert_ne!(dau_chua_co, dau_co_tep);
        assert_ne!(dau_co_tep, dau_da_doi);
    }

    #[test]
    fn sao_luu_thu_muc_khong_doc_duoc_bi_tu_choi() {
        // g090 A4: không liệt kê được thư mục phiên thì không báo thành công thiếu phiên.
        let goc = thu_muc_thu("thu-muc-hong");
        let kq = thu_thap_json_de_quy(&goc, &goc.join("khong-co"), &mut Vec::new());
        let _ = fs::remove_dir_all(&goc);
        assert!(kq.is_err());
    }

    #[tokio::test]
    async fn bi_mat_doc_lai_tu_may_khong_bao_co_trong_ban_sao() {
        // g091 A2: bản sao không có bí mật, máy đang có thì giữ nguyên nhưng không báo sai nguồn.
        let goc = thu_muc_thu("bi-mat-may");
        fs::create_dir_all(goc.join("bi_mat")).expect("thư mục bi_mat");
        fs::write(goc.join("bi_mat/thu.json"), json!({"khoa": "gia"}).to_string()).expect("ghi bí mật");
        let st = trang_thai_thu(&goc);
        let sach = BTreeMap::from([(
            "modules.json".to_string(),
            json!({"modules": [{"id": "thu", "cai_luc": "2026-01-01T00:00:00Z", "cau_hinh_cong_khai": {}}]}),
        )]);
        let kh = doi_chieu(&st.cau_hinh, st.bo_giai_ma.as_ref(), json!({}), sach, "gia".to_string())
            .ok()
            .expect("kế hoạch");
        let _ = fs::remove_dir_all(&goc);
        assert!(!kh.ghi.contains_key("bi_mat/thu.json"), "không ghi lại bí mật đọc từ máy");
        assert!(!kh.khac_biet.contains_key("bi_mat"), "không báo có trong bản sao lưu");
        assert!(!kh.ghi.keys().any(|k| k.starts_with("bi_mat/")));
    }

    #[test]
    fn doi_ten_ban_truoc_hong_thi_xoa_thu_muc_dang_chep() {
        // g091 A4: đổi tên hỏng không để lại bản dở dang.
        let goc = thu_muc_thu("doi-ten-hong");
        let dang_chep = goc.join(".truoc.dang-chep");
        let chinh = goc.join("truoc");
        fs::create_dir_all(&dang_chep).expect("thư mục đang chép");
        fs::create_dir_all(&chinh).expect("thư mục chính");
        fs::write(chinh.join("tep.json"), b"{}").expect("ghi tệp chặn đổi tên");
        let kq = doi_ten_ban_truoc(&dang_chep, &chinh);
        let con_lai = dang_chep.exists();
        let _ = fs::remove_dir_all(&goc);
        assert!(kq.is_err() && !con_lai);
    }

    #[test]
    fn mat_tep_se_ghi_de_hoac_bi_mat_giu_lai_deu_phai_kiem_tra_lai() {
        let ghi = BTreeMap::from([("modules.json".to_string(), json!({}))]);
        let dau = |module: &str, bi_mat: &str| {
            DauTrangThai::from([("modules.json".into(), module.into()), ("bi_mat/thu.json".into(), bi_mat.into())])
        };
        assert!(!con_dung_dau(&dau("a", "b"), &dau("", "b"), &ghi));
        assert!(!con_dung_dau(&dau("a", "b"), &dau("a", ""), &ghi), "bản sao không có bí mật này để ghi lại");
        assert!(!con_dung_dau(&dau("", "b"), &dau("a", "b"), &ghi));
        assert!(!con_dung_dau(&dau("a", "b"), &dau("c", "b"), &ghi));
        // Tệp chỉ bị ghi đè: mất rồi thì ghi lại không làm mất gì, còn đổi nội dung thì phải kiểm lại.
        let ghi = BTreeMap::from([("dia_chi.json".to_string(), json!({}))]);
        let dau = |v: &str| DauTrangThai::from([("dia_chi.json".into(), v.into())]);
        assert!(con_dung_dau(&dau("a"), &dau(""), &ghi));
        assert!(!con_dung_dau(&dau("a"), &dau("c"), &ghi));
        assert!(!con_dung_dau(&dau(""), &dau("c"), &ghi));
    }

    #[test]
    fn dau_trang_thai_doi_khi_tep_se_ghi_de_doi() {
        // g091 A1: cấu hình đổi sau lúc kiểm thì dấu phải lệch.
        let goc = thu_muc_thu("dau-trang-thai");
        let ghi = BTreeMap::from([("tu_xa.json".to_string(), json!({"modules": []}))]);
        fs::write(goc.join("tu_xa.json"), b"{\"modules\":[]}").expect("ghi bản đầu");
        let dau = dau_trang_thai_hien_tai(&goc, &ghi);
        fs::write(goc.join("tu_xa.json"), b"{\"modules\":[{\"id\":\"xa\"}]}").expect("ghi bản sau");
        let dau_sau = dau_trang_thai_hien_tai(&goc, &ghi);
        let _ = fs::remove_dir_all(&goc);
        assert_ne!(dau, dau_sau);
    }

    #[test]
    fn tu_xa_lech_cai_luc_van_giu_nguyen_nhung_doi_bat_thi_khong() {
        let cu = json!({"id": "xa-1", "ten": "Xa", "tien_to": "xa", "base_url": "https://vi-du.test", "bat": true, "cai_luc": "2026-01-01T00:00:00Z"});
        let cu_obj = cu.as_object().unwrap();
        // Chỉ lệch mốc cài thì vẫn là giữ nguyên.
        let moi = json!({"id": "xa-1", "ten": "Xa", "tien_to": "xa", "base_url": "https://vi-du.test", "bat": true, "cai_luc": "2026-12-30T00:00:00Z"});
        assert!(tu_xa_cung_cau_hinh(cu_obj, &moi));
        // `bat` là cấu hình có hiệu lực: bản sao lưu tắt module phải báo đổi.
        let tat = json!({"id": "xa-1", "ten": "Xa", "tien_to": "xa", "base_url": "https://vi-du.test", "bat": false, "cai_luc": "2026-01-01T00:00:00Z"});
        assert!(!tu_xa_cung_cau_hinh(cu_obj, &tat));
    }
}

fn la_repo_git_hop_le(repo: &str) -> bool {
    let Some((chu, kho)) = repo.split_once('/') else {
        return false;
    };
    if kho.contains('/') || chu.is_empty() || kho.is_empty() {
        return false;
    }
    if chu == "." || chu == ".." || kho == "." || kho == ".." {
        return false;
    }
    let hop_le = |p: &str| {
        p.bytes().all(|b| {
            b.is_ascii_alphanumeric() || b == b'_' || b == b'.' || b == b'-'
        })
    };
    hop_le(chu) && hop_le(kho)
}

fn la_duong_git_hop_le(ten: &str) -> bool {
    if ten.is_empty() || ten.len() > 200_usize || ten.starts_with('/') || ten.ends_with('/') {
        return false;
    }
    ten.split('/').all(|p| {
        !p.is_empty()
            && p != "."
            && p != ".."
            && p.bytes().all(|b| {
                b.is_ascii_alphanumeric() || b == b'.' || b == b'_' || b == b'-'
            })
    })
}

fn kiem_nguon_git(val: &Value) -> Result<Value, String> {
    let obj = val
        .as_object()
        .ok_or_else(|| "cấu hình nguồn git phải là đối tượng JSON".to_string())?;
    let repo = obj
        .get("repo")
        .and_then(Value::as_str)
        .filter(|s| la_repo_git_hop_le(s))
        .ok_or_else(|| "repo phải dạng chủ/kho, ví dụ TriTue2011/web2api".to_string())?;
    let nhanh = match obj.get("nhanh") {
        None => "main",
        Some(v) => v
            .as_str()
            .filter(|s| la_duong_git_hop_le(s))
            .ok_or_else(|| {
                "nhanh chỉ gồm chữ, số, . _ - và «/» giữa các phần (không «..»)".to_string()
            })?,
    };
    let thu_muc = match obj.get("thu_muc") {
        None => "modules",
        Some(v) => v
            .as_str()
            .filter(|s| la_duong_git_hop_le(s))
            .ok_or_else(|| {
                "thu_muc chỉ gồm chữ, số, . _ - và «/» giữa các phần (không «..»)".to_string()
            })?,
    };
    let chu_ky = match obj.get("chu_ky_giay") {
        None => 300_u64,
        Some(v) => {
            let Some(n) = v.as_u64() else {
                return Err("chu_ky_giay phải là số nguyên 1..86400".to_string());
            };
            if !(1_u64..=86_400_u64).contains(&n) {
                return Err("chu_ky_giay phải là số nguyên 1..86400".to_string());
            }
            n
        }
    };
    let tu_dong = match obj.get("tu_dong") {
        None => false,
        Some(Value::Bool(b)) => *b,
        Some(_) => return Err("tu_dong phải là true/false".to_string()),
    };
    let yeu_cau_chu_ky = match obj.get("yeu_cau_chu_ky") {
        None => false,
        Some(Value::Bool(b)) => *b,
        Some(_) => return Err("yeu_cau_chu_ky phải là true/false".to_string()),
    };
    Ok(json!({
        "repo": repo,
        "nhanh": nhanh,
        "thu_muc": thu_muc,
        "chu_ky_giay": chu_ky,
        "tu_dong": tu_dong,
        "yeu_cau_chu_ky": yeu_cau_chu_ky,
    }))
}

fn la_nhan_ten_may_hop_le(nhan: &str) -> bool {
    let b = nhan.as_bytes();
    (1_usize..=63_usize).contains(&b.len())
        && b[0] != b'-'
        && b[b.len() - 1_usize] != b'-'
        && b.iter().all(|c| {
            c.is_ascii_lowercase() || c.is_ascii_digit() || *c == b'-' || *c == b'_'
        })
}

fn chuan_hoa_ten_may(ten: &str) -> Option<String> {
    if ten.is_empty() {
        return None;
    }
    if let Ok(ip) = ten.parse::<IpAddr>() {
        return match ip {
            IpAddr::V6(v6) => Some(format!("[{v6}]")),
            IpAddr::V4(v4) => Some(v4.to_string()),
        };
    }
    if !ten.is_ascii() || ten.len() > 253_usize {
        return None;
    }
    let lower = ten.to_ascii_lowercase();
    let trimmed = lower.strip_suffix('.').unwrap_or(&lower);
    if trimmed.is_empty() || !trimmed.split('.').all(la_nhan_ten_may_hop_le) {
        return None;
    }
    Some(lower)
}

fn chuan_hoa_authority(gia_tri: &str) -> Option<String> {
    if gia_tri.is_empty()
        || gia_tri.len() > TOI_DA_HEADER_DIA_CHI
        || gia_tri
            .chars()
            .any(|c| c.is_control() || c.is_whitespace() || matches!(c, '/' | '?' | '#' | '@' | '\\'))
    {
        return None;
    }
    let (host_raw, port_opt) = if let Some(rest) = gia_tri.strip_prefix('[') {
        let (ip_str, after) = rest.split_once(']')?;
        ip_str.parse::<std::net::Ipv6Addr>().ok()?;
        let port = if after.is_empty() {
            None
        } else {
            let p_str = after.strip_prefix(':')?;
            let p = p_str.parse::<u16>().ok()?;
            if p == 0_u16 {
                return None;
            }
            Some(p)
        };
        (ip_str, port)
    } else if let Some((h, p_str)) = gia_tri.rsplit_once(':') {
        if h.contains(':') {
            return None;
        }
        let p = p_str.parse::<u16>().ok()?;
        if p == 0_u16 {
            return None;
        }
        (h, Some(p))
    } else {
        (gia_tri, None)
    };
    let host = chuan_hoa_ten_may(host_raw)?;
    Some(match port_opt {
        Some(p) => format!("{host}:{p}"),
        None => host,
    })
}

fn la_duong_url_dia_chi_hop_le(path: &str) -> bool {
    let b = path.as_bytes();
    let mut i: usize = 0_usize;
    while i < b.len() {
        let c = b[i];
        if c == b'%' {
            if i + 2_usize >= b.len()
                || !b[i + 1_usize].is_ascii_hexdigit()
                || !b[i + 2_usize].is_ascii_hexdigit()
            {
                return false;
            }
            i += 3_usize;
        } else if c.is_ascii_alphanumeric() || matches!(c, b'/' | b'.' | b'_' | b'~' | b'-') {
            i += 1_usize;
        } else {
            return false;
        }
    }
    true
}

fn kiem_dia_chi(val: &Value) -> Result<Value, String> {
    let raw = val
        .as_object()
        .and_then(|o| o.get("url"))
        .and_then(Value::as_str)
        .ok_or_else(|| r#"cần dạng {"url": "<chuỗi>"}"#.to_string())?;
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("Địa chỉ URL không được để trống".to_string());
    }
    if trimmed.len() > TOI_DA_URL_DIA_CHI {
        return Err(format!("Địa chỉ URL quá dài (tối đa {TOI_DA_URL_DIA_CHI} ký tự)"));
    }
    if trimmed.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return Err("Địa chỉ URL chứa ký tự không hợp lệ (khoảng trắng hoặc ký tự điều khiển)".to_string());
    }
    let (scheme_raw, rest) = trimmed
        .split_once("://")
        .ok_or_else(|| "URL phải dùng giao thức http hoặc https".to_string())?;
    let scheme = scheme_raw.to_ascii_lowercase();
    if scheme != "http" && scheme != "https" {
        return Err("URL phải dùng giao thức http hoặc https".to_string());
    }
    if rest.contains('?') {
        return Err("URL không được chứa tham số query (?…)".to_string());
    }
    if rest.contains('#') {
        return Err("URL không được chứa đoạn neo (#…)".to_string());
    }
    let (netloc, path_raw) = match rest.find('/') {
        Some(pos) => (&rest[..pos], &rest[pos..]),
        None => (rest, ""),
    };
    if netloc.contains('@') {
        return Err("URL không được chứa thông tin xác thực (user:pass)".to_string());
    }
    let authority = chuan_hoa_authority(netloc)
        .ok_or_else(|| "URL thiếu hoặc sai tên máy chủ / cổng (cổng 1–65535; tên máy chỉ chữ, số, «-», «.»)".to_string())?;
    let path = path_raw.trim_end_matches('/');
    if !la_duong_url_dia_chi_hop_le(path) {
        return Err("Đường dẫn trong URL chỉ được gồm chữ, số, «-», «.», «_», «~», «/» và «%XX»".to_string());
    }
    Ok(json!({ "url": format!("{scheme}://{authority}{path}") }))
}

fn kiem_model(val: &Value) -> Result<Value, String> {
    let obj = val
        .as_object()
        .ok_or_else(|| "cần dạng đối tượng {<id module>: {...}}".to_string())?;
    let mut ra = Map::new();
    for (id, muc_v) in obj {
        if !id_hop_le(id) {
            return Err("khoá phải là id module hợp lệ".to_string());
        }
        let muc = muc_v
            .as_object()
            .ok_or_else(|| "«tat» phải là danh sách chuỗi".to_string())?;
        let mut tat: Vec<String> = Vec::new();
        if let Some(tat_v) = muc.get("tat") {
            let arr = tat_v
                .as_array()
                .ok_or_else(|| "«tat» phải là danh sách chuỗi".to_string())?;
            for x in arr {
                let s = x
                    .as_str()
                    .ok_or_else(|| "«tat» phải là danh sách chuỗi".to_string())?;
                if !tat.iter().any(|da| da == s) {
                    tat.push(s.to_string());
                }
            }
        }
        let mut mac_dinh = Map::new();
        if let Some(md_v) = muc.get("mac_dinh") {
            let md = md_v
                .as_object()
                .ok_or_else(|| "«mac_dinh» phải là đối tượng {nhóm: id model}".to_string())?;
            for (k, v) in md {
                let vs = v
                    .as_str()
                    .ok_or_else(|| "«mac_dinh» phải là đối tượng {nhóm: id model}".to_string())?;
                mac_dinh.insert(k.clone(), Value::String(vs.to_string()));
            }
        }
        ra.insert(
            id.clone(),
            json!({
                "tat": tat,
                "mac_dinh": Value::Object(mac_dinh),
            }),
        );
    }
    Ok(Value::Object(ra))
}

fn la_mau_model_buoc(model: &str) -> bool {
    let Some((tien_to, ten)) = model.split_once('/') else {
        return false;
    };
    la_tien_to_hop_le(tien_to)
        && (1_usize..=200_usize).contains(&ten.len())
        && ten.bytes().all(|b| (0x21_u8..=0x7e_u8).contains(&b))
}

fn kiem_combo(val: &Value) -> Result<Value, String> {
    let obj = val
        .as_object()
        .ok_or_else(|| "cần dạng đối tượng {<tên combo>: {...}}".to_string())?;
    let mut ra = Map::new();
    for (ten, muc_v) in obj {
        if !id_hop_le(ten) || TEN_DANH_RIENG_COMBO.contains(&ten.as_str()) {
            return Err("Tên combo không hợp lệ: chữ thường, số, «_», «-», dài 2–41 ký tự; không được là «combo» hay «trang-thai»".to_string());
        }
        let muc = muc_v
            .as_object()
            .ok_or_else(|| "Combo phải là đối tượng JSON".to_string())?;
        let buoc_arr = muc
            .get("buoc")
            .and_then(Value::as_array)
            .ok_or_else(|| format!("«buoc» phải là danh sách 1–{TOI_DA_SO_BUOC_COMBO} bước"))?;
        if buoc_arr.is_empty() || buoc_arr.len() > TOI_DA_SO_BUOC_COMBO {
            return Err(format!("«buoc» phải là danh sách 1–{TOI_DA_SO_BUOC_COMBO} bước"));
        }
        let mut buoc_chuan: Vec<Value> = Vec::with_capacity(buoc_arr.len());
        for (idx, b) in buoc_arr.iter().enumerate() {
            let i = idx + 1_usize;
            let b_obj = b
                .as_object()
                .ok_or_else(|| format!(r#"Bước {i}: phải là đối tượng {{"model", "bat"}}"#))?;
            let model = b_obj
                .get("model")
                .and_then(Value::as_str)
                .filter(|s| la_mau_model_buoc(s))
                .ok_or_else(|| {
                    format!("Bước {i}: «model» phải có dạng <tiền tố>/<tên> (ASCII in được, không khoảng trắng)")
                })?;
            if model.starts_with("combo/") {
                return Err(format!("Bước {i}: không lồng combo trong combo"));
            }
            let bat = match b_obj.get("bat") {
                None => true,
                Some(Value::Bool(flag)) => *flag,
                Some(_) => return Err(format!("Bước {i}: «bat» phải là true/false")),
            };
            buoc_chuan.push(json!({ "model": model, "bat": bat }));
        }
        let mut kha_nang: Vec<String> = Vec::new();
        match muc.get("kha_nang") {
            None => kha_nang.push("chat".to_string()),
            Some(Value::Array(arr)) if arr.len() <= TOI_DA_KHA_NANG_COMBO => {
                for x in arr {
                    let s = x
                        .as_str()
                        .filter(|s| la_ma_kha_nang(s))
                        .ok_or_else(|| {
                            format!("«kha_nang» phải là danh sách (≤ {TOI_DA_KHA_NANG_COMBO}) mã khả năng dạng chữ thường/số/«_»")
                        })?;
                    if !kha_nang.iter().any(|da| da == s) {
                        kha_nang.push(s.to_string());
                    }
                }
            }
            Some(_) => {
                return Err(format!(
                    "«kha_nang» phải là danh sách (≤ {TOI_DA_KHA_NANG_COMBO}) mã khả năng dạng chữ thường/số/«_»"
                ));
            }
        }
        let mo_ta = match muc.get("mo_ta") {
            None => String::new(),
            Some(Value::String(s)) if s.chars().count() <= TOI_DA_MO_TA_COMBO => {
                s.trim().to_string()
            }
            Some(_) => return Err(format!("«mo_ta» phải là chuỗi ≤ {TOI_DA_MO_TA_COMBO} ký tự")),
        };
        ra.insert(
            ten.clone(),
            json!({
                "ten": ten,
                "mo_ta": mo_ta,
                "kha_nang": kha_nang,
                "buoc": buoc_chuan,
            }),
        );
    }
    Ok(Value::Object(ra))
}

fn kiem_khoa_khach(val: &Value) -> Result<Value, String> {
    let ds = val
        .as_object()
        .and_then(|o| o.get("khoa"))
        .and_then(Value::as_array)
        .ok_or_else(|| r#"cần dạng {"khoa": [...]}"#.to_string())?;
    let mut ra: Vec<Value> = Vec::with_capacity(ds.len());
    let mut id_da_thay: BTreeSet<String> = BTreeSet::new();
    let mut bam_da_thay: BTreeSet<String> = BTreeSet::new();

    for (i, k) in ds.iter().enumerate() {
        let obj = k
            .as_object()
            .ok_or_else(|| format!("khoa[{i}]: phải là đối tượng"))?;
        let id = obj
            .get("id")
            .and_then(Value::as_str)
            .filter(|s| la_id_khoa_hop_le(s))
            .ok_or_else(|| {
                format!("khoa[{i}]: «id» phải gồm chữ, số, «_», «-» (1–64 ký tự)")
            })?;
        let bam = obj
            .get("bam")
            .and_then(Value::as_str)
            .filter(|s| la_sha256_hex(s))
            .ok_or_else(|| {
                format!("khoa[{i}]: «bam» phải là SHA-256 dạng 64 ký tự hex thường")
            })?;
        let bam_cu_v = obj.get("bam_cu").filter(|v| !v.is_null());
        let cu_hh_v = obj.get("cu_het_han").filter(|v| !v.is_null());
        let (bam_cu, cu_het_han) = match (bam_cu_v, cu_hh_v) {
            (None, None) => (None, None),
            (Some(bc_v), Some(chh_v)) => {
                let bc = bc_v
                    .as_str()
                    .filter(|s| la_sha256_hex(s))
                    .ok_or_else(|| {
                        format!("khoa[{i}]: «bam_cu» phải là SHA-256 dạng 64 ký tự hex thường")
                    })?;
                let chh = chh_v
                    .as_str()
                    .filter(|s| parse_iso_utc_secs(s).is_some())
                    .ok_or_else(|| {
                        format!("khoa[{i}]: «cu_het_han» phải là chuỗi thời gian ISO hợp lệ")
                    })?;
                if bc == bam {
                    return Err(format!(
                        "khoa[{i}]: «bam_cu» không được trùng «bam» của chính khoá này"
                    ));
                }
                if bam_da_thay.contains(bc) {
                    return Err(format!("khoa[{i}]: «bam_cu» trùng băm mục trước"));
                }
                (Some(bc), Some(chh))
            }
            _ => {
                return Err(format!(
                    "khoa[{i}]: phải có đủ cả «bam_cu» và «cu_het_han» (hoặc không có cả hai)"
                ));
            }
        };
        if id_da_thay.contains(id) || bam_da_thay.contains(bam) {
            return Err(format!("khoa[{i}]: «id» hoặc «bam» trùng mục trước"));
        }
        let Some(bat) = obj.get("bat").and_then(Value::as_bool) else {
            return Err(format!("khoa[{i}]: «bat» phải là true/false"));
        };
        let pv_arr = obj
            .get("pham_vi")
            .and_then(Value::as_array)
            .filter(|a| !a.is_empty() && a.len() <= TOI_DA_PHAN_TU_PHAM_VI)
            .ok_or_else(|| {
                format!(
                    "khoa[{i}]: «pham_vi» phải là danh sách khác rỗng (tối đa {TOI_DA_PHAN_TU_PHAM_VI} phần tử) gồm «*» hoặc mã khả năng (có thể kèm «:<mã>»)"
                )
            })?;
        let mut pham_vi: Vec<String> = Vec::with_capacity(pv_arr.len());
        for muc in pv_arr {
            let s = muc.as_str().filter(|s| la_ma_pham_vi(s)).ok_or_else(|| {
                format!(
                    "khoa[{i}]: «pham_vi» phải là danh sách khác rỗng (tối đa {TOI_DA_PHAN_TU_PHAM_VI} phần tử) gồm «*» hoặc mã khả năng (có thể kèm «:<mã>»)"
                )
            })?;
            if !pham_vi.iter().any(|da| da == s) {
                pham_vi.push(s.to_string());
            }
        }
        let nhan = match obj.get("nhan") {
            None => "Khoá khách",
            Some(Value::String(s)) if s.chars().count() <= TOI_DA_NHAN_KHOA => s.as_str(),
            Some(_) => {
                return Err(format!(
                    "khoa[{i}]: «nhan» phải là chuỗi ≤ {TOI_DA_NHAN_KHOA} ký tự"
                ));
            }
        };
        let so_luot = match obj.get("so_luot") {
            None => 0_u64,
            Some(v) if v.as_u64().is_some() => v.as_u64().unwrap_or(0_u64),
            Some(_) => {
                return Err(format!("khoa[{i}]: «so_luot» phải là số nguyên ≥ 0"));
            }
        };
        let tao_luc = doc_chuoi_hoac_null(obj, "tao_luc", i)?;
        let dung_cuoi = doc_chuoi_hoac_null(obj, "dung_cuoi", i)?;
        let het_han = doc_chuoi_hoac_null(obj, "het_han", i)?;
        let chu_id = match obj.get("chu_id") {
            None | Some(Value::Null) => None,
            Some(Value::String(s)) if la_id_khoa_hop_le(s) => Some(s.as_str()),
            Some(_) => {
                return Err(format!(
                    "khoa[{i}]: «chu_id» phải là null hoặc mã người dùng hợp lệ"
                ));
            }
        };

        id_da_thay.insert(id.to_string());
        bam_da_thay.insert(bam.to_string());
        if let Some(bc) = bam_cu {
            bam_da_thay.insert(bc.to_string());
        }

        let mut muc_ra = Map::new();
        muc_ra.insert("id".to_string(), Value::String(id.to_string()));
        muc_ra.insert("nhan".to_string(), Value::String(nhan.to_string()));
        muc_ra.insert("bat".to_string(), Value::Bool(bat));
        muc_ra.insert("pham_vi".to_string(), json!(pham_vi));
        muc_ra.insert("tao_luc".to_string(), tao_luc);
        muc_ra.insert("dung_cuoi".to_string(), dung_cuoi);
        muc_ra.insert("so_luot".to_string(), json!(so_luot));
        muc_ra.insert("bam".to_string(), Value::String(bam.to_string()));
        if let Some(cid) = chu_id {
            muc_ra.insert("chu_id".to_string(), Value::String(cid.to_string()));
        }
        if !het_han.is_null() {
            muc_ra.insert("het_han".to_string(), het_han);
        }
        if let (Some(bc), Some(chh)) = (bam_cu, cu_het_han) {
            muc_ra.insert("bam_cu".to_string(), Value::String(bc.to_string()));
            muc_ra.insert("cu_het_han".to_string(), Value::String(chh.to_string()));
        }
        ra.push(Value::Object(muc_ra));
    }
    Ok(json!({ "khoa": ra }))
}

fn doc_chuoi_hoac_null(obj: &Map<String, Value>, ten: &str, i: usize) -> Result<Value, String> {
    match obj.get(ten) {
        None | Some(Value::Null) => Ok(Value::Null),
        Some(Value::String(s)) => Ok(Value::String(s.clone())),
        Some(_) => Err(format!("khoa[{i}]: «{ten}» phải là chuỗi hoặc null")),
    }
}

fn la_email_hop_le(s: &str) -> bool {
    if s.is_empty() || s.len() > TOI_DA_EMAIL || s.chars().any(char::is_whitespace) {
        return false;
    }
    let Some((local, domain)) = s.split_once('@') else {
        return false;
    };
    if domain.contains('@')
        || local.is_empty()
        || local.len() > 64_usize
        || domain.is_empty()
    {
        return false;
    }
    let Some((host, tld)) = domain.rsplit_once('.') else {
        return false;
    };
    !host.is_empty()
        && host.len() <= 253_usize
        && !tld.is_empty()
        && tld.len() <= 63_usize
}

fn kiem_danh_tinh(val: &Value) -> Result<Value, String> {
    let ds = val
        .as_object()
        .and_then(|o| o.get("danh_tinh"))
        .and_then(Value::as_array)
        .ok_or_else(|| r#"cần dạng đối tượng {"danh_tinh": [...]}"#.to_string())?;
    let mut sach: Vec<Value> = Vec::with_capacity(ds.len());
    let mut id_thay: BTreeSet<String> = BTreeSet::new();
    let mut email_thay: BTreeSet<String> = BTreeSet::new();

    for (i, d) in ds.iter().enumerate() {
        let vi_tri = format!("danh_tinh[{i}]");
        let obj = d
            .as_object()
            .ok_or_else(|| format!("{vi_tri}: phải là đối tượng"))?;
        let id = obj
            .get("id")
            .and_then(Value::as_str)
            .filter(|s| la_id_danh_tinh_hop_le(s))
            .ok_or_else(|| format!("{vi_tri}: «id» phải có dạng dt-<16 ký tự hex>"))?;
        let email = obj
            .get("email")
            .and_then(Value::as_str)
            .ok_or_else(|| format!("{vi_tri}: «email» không hợp lệ"))?;
        let email_chuan = email.trim().to_lowercase();
        if !la_email_hop_le(&email_chuan) {
            return Err(format!("{vi_tri}: «email» không hợp lệ"));
        }
        if email != email_chuan {
            return Err(format!(
                "{vi_tri}: «email» phải ở dạng đã chuẩn hoá (không khoảng trắng, chữ thường)"
            ));
        }
        if !email_thay.insert(email_chuan.clone()) {
            return Err(format!("{vi_tri}: «email» trùng với bản ghi trước"));
        }
        if !id_thay.insert(id.to_string()) {
            return Err(format!("{vi_tri}: «id» trùng với bản ghi trước"));
        }
        let nhan = match obj.get("nhan") {
            None | Some(Value::Null) => String::new(),
            Some(Value::String(s)) => {
                let n = s.trim();
                if n.is_empty() {
                    String::new()
                } else if n.chars().count() > TOI_DA_NHAN_DANH_TINH
                    || n.chars().any(|c| u32::from(c) < 32_u32)
                {
                    return Err(format!("{vi_tri}: «nhan» không hợp lệ"));
                } else {
                    n.to_string()
                }
            }
            Some(_) => return Err(format!("{vi_tri}: «nhan» không hợp lệ")),
        };
        let gan_arr = obj
            .get("gan")
            .and_then(Value::as_array)
            .ok_or_else(|| format!("{vi_tri}: «gan» phải là danh sách id module"))?;
        let mut gan_sach: Vec<String> = Vec::with_capacity(gan_arr.len());
        for m in gan_arr {
            let mid = m
                .as_str()
                .filter(|s| id_hop_le(s))
                .ok_or_else(|| format!("{vi_tri}: «gan» chứa id module không hợp lệ"))?;
            gan_sach.push(mid.to_string());
        }
        let ngay_tao = match obj.get("ngay_tao") {
            None | Some(Value::Null) => Value::Null,
            Some(Value::String(s)) => Value::String(s.clone()),
            Some(_) => {
                return Err(format!("{vi_tri}: «ngay_tao» phải là chuỗi hoặc null"));
            }
        };
        sach.push(json!({
            "id": id,
            "email": email_chuan,
            "nhan": nhan,
            "ngay_tao": ngay_tao,
            "gan": gan_sach,
        }));
    }
    Ok(json!({ "danh_tinh": sach }))
}

fn kiem_khoi_phuc_phien(val: &Value) -> Result<Value, String> {
    let obj = val
        .as_object()
        .ok_or_else(|| "kho trạng thái phải là đối tượng".to_string())?;
    let mut ra = Map::new();
    ra.insert("phien_ban".to_string(), json!(1_u64));
    let mut khoa_hop_le: Vec<(String, Map<String, Value>)> = Vec::new();

    for (khoa, muc_v) in obj {
        if khoa == "phien_ban" || khoa.len() > 129_usize {
            continue;
        }
        let Some((mod_id, tk)) = khoa.split_once('\0') else {
            continue;
        };
        if tk.contains('\0') || !la_mau_khoa_kpp(mod_id) || !la_mau_khoa_kpp(tk) {
            continue;
        }
        let Some(muc) = muc_v.as_object() else {
            continue;
        };
        let hong_b = muc
            .get("hong_b_lien_tiep")
            .and_then(Value::as_u64)
            .unwrap_or(0_u64)
            .min(HONG_B_TOI_DA);
        let hong_d = muc
            .get("hong_d_lien_tiep")
            .and_then(Value::as_u64)
            .unwrap_or(0_u64)
            .min(HONG_D_TOI_DA);
        let mut ngung = muc
            .get("ngung_tu_dang_nhap")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        if hong_b >= HONG_B_TOI_DA {
            ngung = true;
        }
        let can_nguoi = muc
            .get("can_nguoi")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let tinh_huong = if can_nguoi {
            match muc.get("tinh_huong").and_then(Value::as_str) {
                Some(s @ ("ho_so_dang_mo" | "ho_so_khong_con" | "anh_xa_thieu" | "cau_hinh_thieu")) => {
                    Value::String(s.to_string())
                }
                _ => Value::Null,
            }
        } else {
            Value::Null
        };
        let ma_ly_do = if can_nguoi {
            match muc.get("ma_ly_do").and_then(Value::as_str) {
                Some(s @ ("can_nguoi" | "man_hinh_can_nguoi" | "thu_thach_truy_cap" | "khong_tu_khoi_phuc_duoc")) => {
                    s.to_string()
                }
                _ => "khong_tu_khoi_phuc_duoc".to_string(),
            }
        } else {
            String::new()
        };
        let mut chuan = Map::new();
        chuan.insert("hong_b_lien_tiep".to_string(), json!(hong_b));
        chuan.insert(
            "hong_d_lien_tiep".to_string(),
            json!(if can_nguoi { hong_d } else { 0_u64 }),
        );
        chuan.insert("ngung_tu_dang_nhap".to_string(), Value::Bool(ngung));
        chuan.insert("can_nguoi".to_string(), Value::Bool(can_nguoi));
        chuan.insert("ma_ly_do".to_string(), Value::String(ma_ly_do));
        chuan.insert(
            "huong_dan_workspace_mac_dinh".to_string(),
            Value::Bool(
                can_nguoi
                    && muc
                        .get("huong_dan_workspace_mac_dinh")
                        .and_then(Value::as_bool)
                        .unwrap_or(false),
            ),
        );
        chuan.insert(
            "novnc_da_cap_ve".to_string(),
            Value::Bool(
                can_nguoi
                    && muc
                        .get("novnc_da_cap_ve")
                        .and_then(Value::as_bool)
                        .unwrap_or(false),
            ),
        );
        chuan.insert(
            "t2_xac_minh".to_string(),
            Value::Bool(
                can_nguoi
                    && muc
                        .get("t2_xac_minh")
                        .and_then(Value::as_bool)
                        .unwrap_or(false),
            ),
        );
        chuan.insert("t2_da_thu".to_string(), json!([]));
        chuan.insert("tang_da_chay".to_string(), json!([]));
        chuan.insert("tang_bo_qua".to_string(), json!({}));
        chuan.insert("tang_ket_qua".to_string(), json!({}));
        chuan.insert("tinh_huong".to_string(), tinh_huong);
        chuan.insert("luot_id".to_string(), Value::String(String::new()));
        chuan.insert("tang_chi_tiet".to_string(), json!([]));
        khoa_hop_le.push((khoa.clone(), chuan));
    }

    for (k, v) in khoa_hop_le {
        ra.insert(k, Value::Object(v));
    }
    Ok(Value::Object(ra))
}

fn kiem_hinh_dang(
    noi_dung: BTreeMap<String, Value>,
) -> Result<BTreeMap<String, Value>, LoiApi> {
    let mut sach: BTreeMap<String, Value> = BTreeMap::new();
    for (rel, val) in noi_dung {
        let Some(loai) = bo_kiem_cua(&rel) else {
            return Err(loi_khong_hop_le_chung());
        };
        let kq = match loai {
            LoaiBoKiem::Modules => kiem_modules(&val),
            LoaiBoKiem::TuXa => kiem_tu_xa_ngoai(&val),
            LoaiBoKiem::NguonGit => kiem_nguon_git(&val),
            LoaiBoKiem::DiaChi => kiem_dia_chi(&val),
            LoaiBoKiem::Model => kiem_model(&val),
            LoaiBoKiem::Combo => kiem_combo(&val),
            LoaiBoKiem::KhoaKhach => kiem_khoa_khach(&val),
            LoaiBoKiem::KhoiPhucPhien => kiem_khoi_phuc_phien(&val),
            LoaiBoKiem::DanhTinh => kiem_danh_tinh(&val),
            LoaiBoKiem::DoiTuong => {
                if val.is_object() {
                    Ok(val)
                } else {
                    Err("phải là đối tượng JSON".to_string())
                }
            }
        };
        match kq {
            Ok(chuan) => {
                sach.insert(rel, chuan);
            }
            Err(e) => {
                return Err(loi_sai_sao_luu(format!(
                    "Bản sao lưu không hợp lệ ({rel}: {}).",
                    nhac_lai(&e, 300_usize)
                )));
            }
        }
    }
    Ok(sach)
}

fn la_token_header_rfc7230(ten: &str) -> bool {
    !ten.is_empty()
        && ten.len() <= TOI_DA_HEADER_TEN
        && ten.bytes().all(|b| {
            b.is_ascii_alphanumeric()
                || matches!(
                    b,
                    b'!' | b'#'
                        | b'$'
                        | b'%'
                        | b'&'
                        | b'\''
                        | b'*'
                        | b'+'
                        | b'-'
                        | b'.'
                        | b'^'
                        | b'_'
                        | b'`'
                        | b'|'
                        | b'~'
                )
        })
}

fn kiem_ten_header_them(ten: &str) -> Result<(), String> {
    if !la_token_header_rfc7230(ten) {
        return Err(format!("tên header «{}» không hợp lệ (RFC 7230)", nhac_lai(ten, 64_usize)));
    }
    let thap = ten.to_ascii_lowercase();
    if HEADER_HOP_BY_HOP.contains(&thap.as_str()) {
        return Err(format!("header «{}» là hop-by-hop — không được đặt tay", nhac_lai(ten, 64_usize)));
    }
    if HEADER_CAM_DAT_TAY.contains(&thap.as_str()) {
        return Err(format!("header «{}» do tầng HTTP tự quản — không được đặt tay", nhac_lai(ten, 64_usize)));
    }
    Ok(())
}

fn kiem_header_them_tu_xa(dang: &Value) -> Result<Vec<String>, String> {
    match dang {
        Value::Null => Ok(Vec::new()),
        Value::Array(arr) => {
            let mut ten_ds: BTreeSet<String> = BTreeSet::new();
            for item in arr {
                let s = item
                    .as_str()
                    .ok_or_else(|| "tên header phải là chuỗi không rỗng".to_string())?;
                kiem_ten_header_them(s)?;
                ten_ds.insert(s.to_string());
            }
            Ok(ten_ds.into_iter().collect())
        }
        // Bản cũ có thể lưu đối tượng rỗng thay cho danh sách tên.
        Value::Object(obj) if obj.is_empty() => Ok(Vec::new()),
        Value::Object(_) => Err("header_them dạng đối tượng {tên: giá trị} không được hỗ trợ khi khôi phục vì giá trị sẽ bị mất; hãy dùng danh sách tên".to_string()),
        _ => Err("header_them phải là đối tượng {tên: giá trị} hoặc danh sách tên".to_string()),
    }
}

async fn kiem_cac_ban_ghi_tu_xa(
    ds_raw: &[Value],
    cho_phep_loopback: bool,
) -> Result<Vec<Value>, LoiApi> {
    let mut ds: Vec<Value> = Vec::with_capacity(ds_raw.len());
    let mut id_thay: BTreeSet<String> = BTreeSet::new();
    let mut tt_thay: BTreeSet<String> = BTreeSet::new();

    for (i, rec_v) in ds_raw.iter().enumerate() {
        let Some(rec) = rec_v.as_object() else {
            return Err(loi_sai_sao_luu(format!(
                "Bản sao lưu không hợp lệ (tu_xa.json: modules[{i}]: bản ghi phải là đối tượng)."
            )));
        };
        let id = rec
            .get("id")
            .and_then(Value::as_str)
            .filter(|s| id_hop_le(s) && !ID_DANH_RIENG_MODULE.contains(s))
            .ok_or_else(|| {
                loi_sai_sao_luu(format!(
                    "Bản sao lưu không hợp lệ (tu_xa.json: modules[{i}]: id không hợp lệ)."
                ))
            })?;
        let ten = rec
            .get("ten")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| {
                loi_sai_sao_luu(format!(
                    "Bản sao lưu không hợp lệ (tu_xa.json: modules[{i}]: thiếu «ten»)."
                ))
            })?;
        let tien_to = rec
            .get("tien_to")
            .and_then(Value::as_str)
            .filter(|s| la_tien_to_hop_le(s))
            .ok_or_else(|| {
                loi_sai_sao_luu(format!(
                    "Bản sao lưu không hợp lệ (tu_xa.json: modules[{i}]: tien_to không hợp lệ)."
                ))
            })?;
        let base_raw = rec
            .get("base_url")
            .and_then(Value::as_str)
            .map(|s| s.trim().trim_end_matches('/'))
            .filter(|s| !s.is_empty())
            .ok_or_else(|| {
                loi_sai_sao_luu(format!(
                    "Bản sao lưu không hợp lệ (tu_xa.json: modules[{i}]: thiếu «base_url»)."
                ))
            })?;

        if let Err(e) = kiem_va_phan_giai_url(base_raw, cho_phep_loopback).await {
            return Err(loi_sai_sao_luu(format!(
                "Bản sao lưu không hợp lệ (tu_xa.json: modules[{i}]: {}).",
                nhac_lai(&e, 300_usize)
            )));
        }

        if !id_thay.insert(id.to_string()) || !tt_thay.insert(tien_to.to_string()) {
            return Err(loi_sai_sao_luu(format!(
                "Bản sao lưu không hợp lệ (tu_xa.json: modules[{i}]: id hoặc tiền tố trùng mục trước)."
            )));
        }

        let mut chuan = Map::new();
        chuan.insert("id".to_string(), Value::String(id.to_string()));
        chuan.insert("ten".to_string(), Value::String(ten.to_string()));
        chuan.insert("tien_to".to_string(), Value::String(tien_to.to_string()));
        chuan.insert("base_url".to_string(), Value::String(base_raw.to_string()));

        if let Some(ht_v) = rec.get("header_them") {
            let ds_ten = kiem_header_them_tu_xa(ht_v).map_err(|e| {
                loi_sai_sao_luu(format!(
                    "Bản sao lưu không hợp lệ (tu_xa.json: modules[{i}]: {}).",
                    nhac_lai(&e, 300_usize)
                ))
            })?;
            chuan.insert("header_them".to_string(), json!(ds_ten));
        }
        for khoa_bool in ["la_nut_gpu", "bat"] {
            if let Some(v) = rec.get(khoa_bool) {
                let Some(b) = v.as_bool() else {
                    return Err(loi_sai_sao_luu(format!("Bản sao lưu không hợp lệ (tu_xa.json: modules[{i}]: «{khoa_bool}» phải là boolean).")));
                };
                chuan.insert(khoa_bool.to_string(), Value::Bool(b));
            }
        }
        if let Some(v) = rec.get("gioi_han_dong_thoi") {
            let gh = v
                .as_i64()
                .or_else(|| v.as_str().and_then(|s| s.parse::<i64>().ok()))
                .unwrap_or(1_i64)
                .clamp(1_i64, 8_i64);
            chuan.insert("gioi_han_dong_thoi".to_string(), json!(gh));
        }
        for key_kn in ["kha_nang", "kha_nang_bat"] {
            if let Some(Value::Array(arr)) = rec.get(key_kn) {
                let loc: Vec<String> = arr
                    .iter()
                    .filter_map(Value::as_str)
                    .map(str::trim)
                    .filter(|s| la_ma_kha_nang(s))
                    .take(16_usize)
                    .map(str::to_string)
                    .collect();
                chuan.insert(key_kn.to_string(), json!(loc));
            }
        }
        let cai_luc = rec
            .get("cai_luc")
            .and_then(Value::as_str)
            .map(str::to_string)
            .unwrap_or_else(bay_gio_iso);
        chuan.insert("cai_luc".to_string(), Value::String(cai_luc));
        ds.push(Value::Object(chuan));
    }
    Ok(ds)
}

// ───────────── đối chiếu với trạng thái đang có ─────────────

/// So cấu hình module từ xa bỏ `cai_luc`: mốc cài không phải cấu hình có
/// hiệu lực (bản sao lưu thiếu trường này được chuẩn hoá thành giờ hiện
/// tại), lệch riêng nó không được báo là «đổi»; `bat` và các trường còn
/// lại vẫn so đầy đủ (g091 A3).
fn tu_xa_cung_cau_hinh(cu: &Map<String, Value>, moi: &Value) -> bool {
    let Some(moi_obj) = moi.as_object() else {
        return false;
    };
    let chuan = |m: &Map<String, Value>| -> Option<Value> {
        let mut ra = Map::new();
        for k in ["id", "ten", "tien_to", "base_url"] {
            if let Some(v) = m.get(k) {
                ra.insert(k.to_string(), Value::String(v.as_str()?.trim().to_string()));
            }
        }
        for (k, mac_dinh) in [("bat", true), ("la_nut_gpu", false)] {
            let b = match m.get(k) {
                Some(v) => v.as_bool()?,
                None => mac_dinh,
            };
            ra.insert(k.to_string(), Value::Bool(b));
        }
        let gh = m.get("gioi_han_dong_thoi")
            .and_then(|v| v.as_i64().or_else(|| v.as_str()?.parse::<i64>().ok()))
            .unwrap_or(1_i64)
            .clamp(1_i64, 8_i64);
        ra.insert("gioi_han_dong_thoi".to_string(), json!(gh));
        let mut ds_ten = match m.get("header_them") {
            Some(v) => kiem_header_them_tu_xa(v).ok()?,
            None => Vec::new(),
        };
        ds_ten.sort();
        ra.insert("header_them".to_string(), json!(ds_ten));
        for k in ["kha_nang", "kha_nang_bat"] {
            if let Some(Value::Array(arr)) = m.get(k) {
                let ds: Vec<&str> = arr.iter()
                    .filter_map(Value::as_str)
                    .map(str::trim)
                    .filter(|s| la_ma_kha_nang(s))
                    .take(16_usize)
                    .collect();
                ra.insert(k.to_string(), json!(ds));
            }
        }
        Some(Value::Object(ra))
    };
    matches!((chuan(cu), chuan(moi_obj)), (Some(a), Some(b)) if a == b)
}

fn che_url(url: Option<&str>) -> Value {
    let Some(raw) = url else {
        return Value::Null;
    };
    let Some((scheme, rest)) = raw.split_once("://") else {
        return Value::String(raw.to_string());
    };
    let (netloc, path) = match rest.find('/') {
        Some(pos) => (&rest[..pos], &rest[pos..]),
        None => (rest, ""),
    };
    let host_only = netloc.rsplit_once('@').map_or(netloc, |(_, h)| h);
    Value::String(format!("{scheme}://{host_only}{path}"))
}

fn che_gia_tri_ngan(s: &str) -> String {
    let dem = s.chars().count();
    if dem >= 12_usize {
        let duoi: String = s
            .chars()
            .rev()
            .take(4_usize)
            .collect::<Vec<char>>()
            .into_iter()
            .rev()
            .collect();
        format!("…{duoi}")
    } else {
        "…".to_string()
    }
}

fn la_dang_che(val: &Value) -> bool {
    match val {
        Value::String(s) => {
            s.starts_with('…') && matches!(s.chars().count(), 1_usize | 5_usize)
        }
        Value::Array(arr) => {
            !arr.is_empty()
                && arr.iter().all(|x| {
                    x.as_str().is_some_and(|s| {
                        s.starts_with('…') && matches!(s.chars().count(), 1_usize | 5_usize)
                    })
                })
        }
        _ => false,
    }
}

fn co_dang_che(val: &Value) -> bool {
    match val {
        Value::String(_) => la_dang_che(val),
        Value::Array(arr) => arr.iter().any(la_dang_che),
        _ => false,
    }
}

fn che_cau_hinh_chua_manifest(val: &Value) -> Value {
    match val {
        Value::String(s) => Value::String(che_gia_tri_ngan(s)),
        Value::Array(arr) => Value::Array(arr.iter().map(che_cau_hinh_chua_manifest).collect()),
        Value::Object(map) => {
            let mut out = Map::new();
            for (k, v) in map {
                out.insert(k.clone(), che_cau_hinh_chua_manifest(v));
            }
            Value::Object(out)
        }
        _ => Value::String("…".to_string()),
    }
}

fn bo_dang_che_khoi_cau_hinh(val: &Value) -> Option<Value> {
    match val {
        Value::String(_) => {
            if la_dang_che(val) {
                None
            } else {
                Some(val.clone())
            }
        }
        Value::Array(arr) => Some(Value::Array(
            arr.iter().filter_map(bo_dang_che_khoi_cau_hinh).collect(),
        )),
        Value::Object(map) => {
            let mut out = Map::new();
            for (k, v) in map {
                if let Some(sach) = bo_dang_che_khoi_cau_hinh(v) {
                    out.insert(k.clone(), sach);
                }
            }
            Some(Value::Object(out))
        }
        _ => Some(val.clone()),
    }
}

fn gia_tri_rong(val: &Value) -> bool {
    match val {
        Value::Null => true,
        Value::Array(a) => a.is_empty(),
        Value::Object(o) => o.is_empty(),
        _ => false,
    }
}

fn doc_json_neu_co(goc: &Path, rel: &str) -> Option<Value> {
    let p = duong_an_toan_trong_goc(goc, rel).ok()?;
    let raw = fs::read(&p).ok()?;
    serde_json::from_slice(&raw).ok()
}

fn pham_vi_rong_hon(moi: &[String], cu: Option<&[String]>) -> bool {
    let Some(cu_ds) = cu else {
        return moi.iter().any(|x| x == "*");
    };
    if cu_ds.iter().any(|x| x == "*") {
        for x in moi {
            let kn = x.split('@').next().unwrap_or("");
            if crate::xac_thuc::la_kha_nang_nguy_hiem(kn) && !cu_ds.iter().any(|c| c == x) {
                return true;
            }
        }
        return false;
    }
    if moi.iter().any(|x| x == "*") {
        return true;
    }
    moi.iter()
        .any(|x| !crate::xac_thuc::pham_vi_nam_trong_tran(x, cu_ds))
}

fn chu_cua_ly_do(ds_nd: &[BanGhiNguoiDung], chu_id: &str, nd_hong: bool) -> Option<&'static str> {
    if nd_hong {
        return Some("kho người dùng không đọc được");
    }
    let Some(nd) = ds_nd.iter().find(|u| u.id == chu_id) else {
        return Some("chủ không tồn tại trên máy này");
    };
    if !nd.bat {
        return Some("chủ đang bị tắt");
    }
    None
}

fn doc_truong_cau_hinh_manifest(goc: &Path, mod_id: &str) -> Option<Vec<(String, String)>> {
    let rel = format!("modules/{mod_id}/manifest.json");
    let val = doc_json_neu_co(goc, &rel)?;
    let arr = val.as_object()?.get("truong_cau_hinh")?.as_array()?;
    let mut kq = Vec::with_capacity(arr.len());
    for item in arr {
        let obj = item.as_object()?;
        let khoa = obj.get("khoa")?.as_str()?;
        let kieu = obj.get("kieu")?.as_str()?;
        kq.push((khoa.to_string(), kieu.to_string()));
    }
    Some(kq)
}

fn kiem_cau_hinh_cong_khai_manifest(
    truong: &[(String, String)],
    cong_khai: &Map<String, Value>,
) -> Result<(), String> {
    for (k, v) in cong_khai {
        let Some((_, kieu)) = truong.iter().find(|(tk, _)| tk == k) else {
            return Err("có trường không được manifest của module khai".to_string());
        };
        if kieu == "bi_mat" || kieu == "danh_sach_bi_mat" {
            let hop_le = v.is_string()
                || v.as_array()
                    .is_some_and(|a| a.iter().all(Value::is_string));
            if !hop_le {
                return Err(
                    "trường bí mật (dạng che) phải là chuỗi hoặc danh sách chuỗi".to_string(),
                );
            }
        } else if !v.is_string() {
            return Err("trường cấu hình thường phải là chuỗi".to_string());
        }
    }
    Ok(())
}

/// Trạng thái từng tệp lúc «Kiểm tra»: chuỗi rỗng là chưa có tệp, còn lại là mã băm nội dung.
type DauTrangThai = BTreeMap<String, String>;

/// Mã gọn của dấu, trả cho người gọi để gửi lại lúc áp dụng.
fn ma_dau(dau: &DauTrangThai) -> String {
    sha256_hex(json!(dau).to_string().as_bytes())
}

/// Tệp mà nội dung đang có trên máy quyết định kế hoạch khôi phục.
const TEP_DOI_CHIEU: &[&str] = &["tu_xa.json", "modules.json", "khoa_khach.json", "nguon_git.json"];

/// Máy còn như lúc «Kiểm tra». Chỉ bỏ qua một khác biệt: tệp sắp ghi đè đã mất, vì ghi vào không làm mất gì.
/// Tệp dùng để đối chiếu và bí mật thì mất cũng làm đổi kế hoạch, phải kiểm lại.
fn con_dung_dau(cu: &DauTrangThai, moi: &DauTrangThai, ghi: &BTreeMap<String, Value>) -> bool {
    let bo_qua = |ten: &str| ghi.contains_key(ten) && !TEP_DOI_CHIEU.contains(&ten) && !ten.starts_with("bi_mat/");
    cu.len() == moi.len()
        && cu.iter().all(|(ten, truoc)| {
            moi.get(ten).is_some_and(|sau| sau == truoc || (sau.is_empty() && bo_qua(ten)))
        })
}

/// Mỗi quản trị giữ một lượt cũ cho mỗi tệp hoặc các lượt có dấu riêng.
type LuotKiem = BTreeMap<(String, String, String), (std::time::Instant, DauTrangThai)>;

const TRAN_LUOT_KIEM: usize = 64_usize;

fn khoa_luot_kiem(state: &AppState) -> std::sync::MutexGuard<'_, LuotKiem> {
    state.quan_tri.sao_luu.luot_kiem.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

struct KeHoachKhoiPhuc {
    sha256: String,
    dau_trang_thai: DauTrangThai,
    manifest: Value,
    ghi: BTreeMap<String, Value>,
    bo: Vec<String>,
    giu_lai: Vec<Value>,
    tu_choi: Vec<Value>,
    khac_biet: Map<String, Value>,
}

/// Dấu cấu hình được ghi đè và dữ liệu dùng để đối chiếu.
fn dau_trang_thai_hien_tai(goc: &Path, ghi: &BTreeMap<String, Value>) -> DauTrangThai {
    let mut dau = DauTrangThai::new();
    let mut tep: BTreeSet<String> = ghi.keys().cloned().collect();
    for ten in ["modules.json", "tu_xa.json"] {
        if let Some(ds) = ghi.get(ten).and_then(|v| v["modules"].as_array()) {
            for muc in ds {
                if let Some(id) = muc["id"].as_str().filter(|id| id_hop_le(id)) {
                    tep.insert(format!("bi_mat/{id}.json"));
                    if ten == "modules.json" {
                        tep.insert(format!("modules/{id}/manifest.json"));
                    }
                }
            }
        }
    }
    if let Some(ds) = ghi.get("khoa_khach.json").and_then(|v| v["khoa"].as_array()) {
        let chu: BTreeSet<&str> = ds.iter().filter_map(|k| k["chu_id"].as_str()).collect();
        if !chu.is_empty() {
            let (ds_nd, nd_hong) = match doc_nguoi_dung_chi_doc(goc) {
                Ok(ds) => (ds, false),
                Err(_) => (Vec::new(), true),
            };
            for id in chu {
                dau.insert(format!("chu:{id}"), json!(chu_cua_ly_do(&ds_nd, id, nd_hong)).to_string());
            }
        }
    }
    for rel in tep {
        let co_tep = |p: &Path| if p.symlink_metadata().is_ok() { "khong_doc_duoc" } else { "" }.to_string();
        let ma = match duong_an_toan_trong_goc(goc, &rel) {
            Ok(p) => match fs::read(&p) {
                Ok(raw) => {
                    if rel == "khoa_khach.json"
                        && let Ok(mut val) = serde_json::from_slice::<Value>(&raw)
                        && let Some(ds) = val.get_mut("khoa").and_then(Value::as_array_mut)
                    {
                        // Lượt dùng không đổi quyền, chủ hay hiệu lực của khoá.
                        for k in ds.iter_mut().filter_map(Value::as_object_mut) {
                            k.remove("so_luot");
                            k.remove("dung_cuoi");
                        }
                        sha256_hex(val.to_string().as_bytes())
                    } else {
                        sha256_hex(&raw)
                    }
                }
                // Tệp vừa xuất hiện nhưng không đọc được vẫn là trạng
                // thái khác với chưa có tệp (g091 A1).
                Err(_) => co_tep(&p),
            },
            Err(_) => co_tep(&goc.join(&rel)),
        };
        dau.insert(rel, ma);
    }
    dau
}

fn doi_chieu(
    cau_hinh: &CauHinh,
    bo_giai_ma: &dyn BoGiaiMaKhoa,
    manifest: Value,
    mut sach: BTreeMap<String, Value>,
    sha: String,
) -> Result<KeHoachKhoiPhuc, LoiApi> {
    let goc = &cau_hinh.data_dir;
    for rel in sach.keys() {
        duong_du_lieu(goc, rel)?;
    }
    let mut ghi = sach.clone();
    let tep_bi_mat_ban_sao: BTreeSet<String> = sach
        .keys()
        .filter(|k| k.starts_with("bi_mat/"))
        .cloned()
        .collect();
    let mut bo: Vec<String> = Vec::new();
    let mut giu_lai: Vec<Value> = Vec::new();
    let mut tu_choi: Vec<Value> = Vec::new();
    let mut khac_biet = Map::new();

    let bi_mat_cu_o_lai = |id: &str| -> bool {
        let rel = format!("bi_mat/{id}.json");
        !tep_bi_mat_ban_sao.contains(&rel)
            && duong_an_toan_trong_goc(goc, &rel).is_ok_and(|p| p.is_file())
    };

    let snap = nap_snapshot_va_model(goc);

    // nguon_git.json
    if let Some(moi_v) = sach.get("nguon_git.json")
        && let Some(moi) = moi_v.as_object()
    {
        let hien_tai = doc_json_neu_co(goc, "nguon_git.json")
            .and_then(|v| kiem_nguon_git(&v).ok())
            .and_then(|v| v.as_object().cloned());
        let dinh_danh = ["repo", "nhanh", "thu_muc"];
        let mut kb = Map::new();
        kb.insert(
            "hien_tai".to_string(),
            match &hien_tai {
                None => Value::Null,
                Some(ht) => Value::Object(ht.clone()),
            },
        );
        kb.insert("ban_sao_luu".to_string(), Value::Object(moi.clone()));
        kb.insert("se_ghi".to_string(), Value::Null);

        let tm_mod = duong_du_lieu(goc, "modules")?;
        let co_module_git = tm_mod.is_dir()
            && fs::read_dir(&tm_mod).is_ok_and(|rd| {
                rd.flatten().any(|e| {
                    let name = e.file_name();
                    let s = name.to_string_lossy();
                    !s.starts_with('.')
                        && e.file_type()
                            .is_ok_and(|ft| !ft.is_symlink() && ft.is_dir())
                })
            });

        let mut doi: Vec<&str> = Vec::new();
        if let Some(ref ht) = hien_tai {
            for k in dinh_danh {
                if ht.get(k) != moi.get(k) {
                    doi.push(k);
                }
            }
        }

        if !doi.is_empty() || (hien_tai.is_none() && co_module_git) {
            ghi.remove("nguon_git.json");
            bo.push("nguon_git.json".to_string());
            let truong_doi: Vec<&str> = if doi.is_empty() { vec!["repo"] } else { doi };
            for k in truong_doi {
                giu_lai.push(json!({
                    "tep": "nguon_git.json",
                    "truong": k,
                    "ly_do": "khôi phục không đổi nguồn mã module (đổi nguồn = tự cập nhật module đã cài ở lần đồng bộ đầu); muốn đổi thì đặt tay ở Hệ thống → Module",
                }));
            }
        } else {
            let mut se_ghi = moi.clone();
            let td_cu = hien_tai
                .as_ref()
                .and_then(|ht| ht.get("tu_dong"))
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let yk_cu = hien_tai
                .as_ref()
                .and_then(|ht| ht.get("yeu_cau_chu_ky"))
                .and_then(Value::as_bool)
                .unwrap_or(false);
            se_ghi.insert("tu_dong".to_string(), Value::Bool(td_cu));
            se_ghi.insert("yeu_cau_chu_ky".to_string(), Value::Bool(yk_cu));
            for (k, giu_val) in [("tu_dong", td_cu), ("yeu_cau_chu_ky", yk_cu)] {
                if moi.get(k).and_then(Value::as_bool) != Some(giu_val) {
                    giu_lai.push(json!({
                        "tep": "nguon_git.json",
                        "truong": k,
                        "ly_do": "khôi phục không nới cờ an toàn của nguồn git — giữ giá trị đang có; đổi tay ở Hệ thống → Module nếu muốn",
                    }));
                }
            }
            ghi.insert("nguon_git.json".to_string(), Value::Object(se_ghi.clone()));
            kb.insert("se_ghi".to_string(), Value::Object(se_ghi));
        }
        khac_biet.insert("nguon_git".to_string(), Value::Object(kb));
    }

    // tu_xa.json
    if let Some(tx_v) = sach.get("tu_xa.json")
        && let Some(arr) = tx_v
            .as_object()
            .and_then(|o| o.get("modules"))
            .and_then(Value::as_array)
    {
        let mut cu: BTreeMap<String, Map<String, Value>> = BTreeMap::new();
        if let Some(cu_ds) = doc_json_neu_co(goc, "tu_xa.json")
            .and_then(|v| v.as_object().and_then(|o| o.get("modules")).cloned())
            .and_then(|v| v.as_array().cloned())
        {
            for m in cu_ds {
                if let Some(obj) = m.as_object()
                    && let Some(id) = obj.get("id").and_then(Value::as_str)
                {
                    cu.insert(id.to_string(), obj.clone());
                }
            }
        }
        let tt_catalog: BTreeSet<&str> = snap
            .catalog
            .values()
            .map(|km| km.tien_to.as_str())
            .collect();
        let mut ds_kb: Vec<Value> = Vec::with_capacity(arr.len());
        let mut moi_ids: BTreeSet<String> = BTreeSet::new();

        for rec_v in arr {
            let Some(rec) = rec_v.as_object() else {
                continue;
            };
            let id = rec.get("id").and_then(Value::as_str).unwrap_or("");
            let ten = rec.get("ten").and_then(Value::as_str).unwrap_or("");
            let tien_to = rec.get("tien_to").and_then(Value::as_str).unwrap_or("");
            let base_url = rec.get("base_url").and_then(Value::as_str).unwrap_or("");
            moi_ids.insert(id.to_string());
            let c = cu.get(id);
            let trang_thai = match c {
                None => "moi",
                Some(c_obj) if tu_xa_cung_cau_hinh(c_obj, rec_v) => "giu_nguyen",
                Some(_) => "doi",
            };
            ds_kb.push(json!({
                "id": id,
                "ten": ten,
                "tien_to": tien_to,
                "base_url": che_url(Some(base_url)),
                "base_url_hien_tai": che_url(c.and_then(|o| o.get("base_url")).and_then(Value::as_str)),
                "trang_thai": trang_thai,
            }));
            if snap.catalog.contains_key(id) || tt_catalog.contains(tien_to) {
                tu_choi.push(json!({
                    "tep": "tu_xa.json",
                    "id": id,
                    "ly_do": "trùng id hoặc tiền tố với module có mã đang cài (sẽ chiếm tuyến của nó)",
                }));
            } else if bi_mat_cu_o_lai(id)
                && c.is_none_or(|c_obj| {
                    c_obj.get("base_url").and_then(Value::as_str) != Some(base_url)
                })
            {
                tu_choi.push(json!({
                    "tep": "tu_xa.json",
                    "id": id,
                    "ly_do": "base_url khác địa chỉ mà khoá API đang lưu trên máy đi cùng — khoá cũ sẽ bị gửi tới máy mới; gỡ module từ xa này rồi khôi phục, hoặc dùng bản sao lưu có mật khẩu (mang khoá của chính nó)",
                }));
            }
        }

        let se_go: Vec<String> = cu
            .keys()
            .filter(|id| !moi_ids.contains(*id))
            .cloned()
            .collect();
        khac_biet.insert("tu_xa".to_string(), Value::Array(ds_kb));
        khac_biet.insert("tu_xa_se_go".to_string(), json!(se_go));
    }

    // modules.json
    if let Some(mods_moi_arr) = sach
        .get("modules.json")
        .and_then(Value::as_object)
        .and_then(|o| o.get("modules"))
        .and_then(Value::as_array)
        .cloned()
    {
        let mut cu: BTreeMap<String, Map<String, Value>> = BTreeMap::new();
        if let Some(cu_ds) = doc_json_neu_co(goc, "modules.json")
            .and_then(|v| v.as_object().and_then(|o| o.get("modules")).cloned())
            .and_then(|v| v.as_array().cloned())
        {
            for m in cu_ds {
                if let Some(obj) = m.as_object()
                    && let Some(id) = obj.get("id").and_then(Value::as_str)
                {
                    cu.insert(id.to_string(), obj.clone());
                }
            }
        }

        let mut ds_kb: Vec<Value> = Vec::with_capacity(mods_moi_arr.len());
        let mut moi_ids: BTreeSet<String> = BTreeSet::new();
        let mut mods_da_chuan: Vec<Value> = Vec::with_capacity(mods_moi_arr.len());

        for mut m_v in mods_moi_arr {
            let Some(m_obj) = m_v.as_object_mut() else {
                continue;
            };
            let id = m_obj
                .get("id")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            moi_ids.insert(id.clone());
            let duong_bm = format!("bi_mat/{id}.json");
            if bo_kiem_cua(&duong_bm) != Some(LoaiBoKiem::DoiTuong) {
                return Err(loi_sai_sao_luu(format!(
                    "Bản sao lưu không hợp lệ (modules.json: {duong_bm} không phải kho cấu hình module)."
                )));
            }
            let p_bm = duong_du_lieu(goc, &duong_bm)?;
            let mut bi_mat_luu: Map<String, Value> = if let Some(bm_v) = sach.get(&duong_bm) {
                bm_v.as_object().cloned().ok_or_else(|| {
                    loi_sai_sao_luu(format!(
                        "Bản sao lưu không hợp lệ ({duong_bm}: phải là đối tượng)."
                    ))
                })?
            } else if p_bm.is_file() {
                let raw = fs::read(&p_bm).map_err(|_| loi_khong_hop_le_chung())?;
                let pt = giai_ma_tep_bi_mat(&p_bm, &raw, cau_hinh, bo_giai_ma)
                    .map_err(|_| loi_khong_hop_le_chung())?;
                let val: Value =
                    serde_json::from_slice(&pt).map_err(|_| loi_khong_hop_le_chung())?;
                val.as_object().cloned().unwrap_or_default()
            } else {
                Map::new()
            };
            // Bí mật đang có trên máy trước khi trộn cấu hình công khai,
            // để biết có phải ghi lại tệp bí mật hay không (g091 A2).
            let bi_mat_may = bi_mat_luu.clone();

            let mut cong_khai = m_obj
                .get("cau_hinh_cong_khai")
                .and_then(Value::as_object)
                .cloned()
                .unwrap_or_default();

            let truong_opt = if snap.catalog.contains_key(&id) {
                doc_truong_cau_hinh_manifest(goc, &id)
            } else {
                None
            };
            let bi_mat_k: BTreeSet<String> = if let Some(truong) = truong_opt {
                let khoa_bm: BTreeSet<String> = truong
                    .iter()
                    .filter(|(_, kieu)| kieu == "bi_mat" || kieu == "danh_sach_bi_mat")
                    .map(|(k, _)| k.clone())
                    .collect();
                for k in &khoa_bm {
                    if let Some(v) = bi_mat_luu.get(k) {
                        let che_v = match v {
                            Value::Array(arr) => Value::Array(
                                arr.iter()
                                    .map(|x| {
                                        Value::String(che_gia_tri_ngan(
                                            x.as_str().unwrap_or(""),
                                        ))
                                    })
                                    .collect(),
                            ),
                            _ => Value::String(che_gia_tri_ngan(v.as_str().unwrap_or(""))),
                        };
                        cong_khai.insert(k.clone(), che_v);
                    } else if let Some(v) = cong_khai.get(k).cloned() {
                        if !co_dang_che(&v) {
                            let che_v = match &v {
                                Value::Array(arr) => Value::Array(
                                    arr.iter()
                                        .map(|x| {
                                            Value::String(che_gia_tri_ngan(
                                                x.as_str().unwrap_or(""),
                                            ))
                                        })
                                        .collect(),
                                ),
                                _ => Value::String(che_gia_tri_ngan(v.as_str().unwrap_or(""))),
                            };
                            bi_mat_luu.insert(k.clone(), v);
                            cong_khai.insert(k.clone(), che_v);
                        } else if let Value::Array(arr) = v {
                            let that: Vec<Value> = arr
                                .iter()
                                .filter(|x| !co_dang_che(x))
                                .cloned()
                                .collect();
                            if !that.is_empty() {
                                bi_mat_luu.insert(k.clone(), Value::Array(that));
                            }
                            let che_arr: Vec<Value> = arr
                                .iter()
                                .map(|x| {
                                    Value::String(che_gia_tri_ngan(x.as_str().unwrap_or("")))
                                })
                                .collect();
                            cong_khai.insert(k.clone(), Value::Array(che_arr));
                        }
                    }
                }
                if let Err(e) = kiem_cau_hinh_cong_khai_manifest(&truong, &cong_khai) {
                    return Err(loi_sai_sao_luu(format!(
                        "Bản sao lưu không hợp lệ (modules.json: {id}: {e})."
                    )));
                }
                khoa_bm
            } else {
                let mut cong_khai_moi = Map::new();
                for (k, v) in &cong_khai {
                    if !bi_mat_luu.contains_key(k)
                        && let Some(that) = bo_dang_che_khoi_cau_hinh(v)
                        && !gia_tri_rong(&that)
                    {
                        bi_mat_luu.insert(k.clone(), that);
                    }
                    cong_khai_moi.insert(k.clone(), che_cau_hinh_chua_manifest(v));
                }
                cong_khai = cong_khai_moi;
                BTreeSet::new()
            };

            if !bi_mat_luu.is_empty() {
                // Chỉ ghi vào `sach` khi tệp bí mật thật sự có trong bản
                // sao lưu; bí mật đọc lại từ máy hiện tại vẫn được ghi
                // giữ nguyên nhưng không được báo là có trong bản sao
                // lưu (g091 A2).
                let tu_ban_sao = sach.contains_key(&duong_bm);
                let bm_val = Value::Object(bi_mat_luu);
                if tu_ban_sao {
                    sach.insert(duong_bm.clone(), bm_val.clone());
                }
                // Bí mật đọc lại từ máy mà không đổi thì tệp trên đĩa
                // đã đúng, không đưa vào `ghi`: đưa vào sẽ khiến báo
                // cáo kiểm tra và áp dụng nói bản sao lưu có bí mật
                // trong khi thực tế không có (g091 A2).
                if tu_ban_sao || bm_val.as_object() != Some(&bi_mat_may) {
                    ghi.insert(duong_bm, bm_val);
                }
            }

            let c = cu.get(&id);
            let ck_cu = c
                .and_then(|o| o.get("cau_hinh_cong_khai"))
                .and_then(Value::as_object);
            let mut tap_k: BTreeSet<String> = cong_khai.keys().cloned().collect();
            if let Some(cu_map) = ck_cu {
                for k in cu_map.keys() {
                    tap_k.insert(k.clone());
                }
            }
            let truong_doi: Vec<String> = tap_k
                .into_iter()
                .filter(|k| {
                    !bi_mat_k.contains(k)
                        && ck_cu.and_then(|m| m.get(k)) != cong_khai.get(k)
                })
                .collect();
            let trang_thai = if c.is_none() {
                "moi"
            } else if !truong_doi.is_empty() {
                "doi"
            } else {
                "giu_nguyen"
            };
            ds_kb.push(json!({
                "id": id,
                "trang_thai": trang_thai,
                "truong_doi": truong_doi,
            }));
            if bi_mat_cu_o_lai(&id) && trang_thai != "giu_nguyen" {
                tu_choi.push(json!({
                    "tep": "modules.json",
                    "id": id,
                    "ly_do": "cấu hình công khai khác cấu hình mà khoá API đang lưu trên máy đi cùng — gỡ cấu hình module này rồi khôi phục, hoặc dùng bản sao lưu có mật khẩu",
                }));
            }
            m_obj.insert("cau_hinh_cong_khai".to_string(), Value::Object(cong_khai));
            mods_da_chuan.push(m_v);
        }

        ghi.insert(
            "modules.json".to_string(),
            json!({ "modules": mods_da_chuan }),
        );
        let se_go: Vec<String> = cu
            .keys()
            .filter(|id| !moi_ids.contains(*id))
            .cloned()
            .collect();
        khac_biet.insert("modules".to_string(), Value::Array(ds_kb));
        khac_biet.insert("modules_se_go".to_string(), json!(se_go));
    }

    // combo.json
    if let Some(combo_obj) = sach.get("combo.json").and_then(Value::as_object) {
        let mut ds_ten: Vec<String> = combo_obj.keys().cloned().collect();
        ds_ten.sort();
        for ten in &ds_ten {
            if snap.tim_theo_tien_to(ten).is_some() {
                tu_choi.push(json!({
                    "tep": "combo.json",
                    "id": ten,
                    "ly_do": "tên combo trùng tiền tố của một module",
                }));
            }
        }
        khac_biet.insert("combo".to_string(), json!(ds_ten));
    }

    // khoa_khach.json
    if let Some(kk_arr) = sach
        .get("khoa_khach.json")
        .and_then(Value::as_object)
        .and_then(|o| o.get("khoa"))
        .and_then(Value::as_array)
    {
        let (cu_ds, kho_hong): (Vec<BanGhiKhoaKhach>, bool) =
            match doc_khoa_khach_chi_doc(goc) {
                Ok(ds) => (ds, false),
                Err(_) => (Vec::new(), true),
            };
        let (ds_nd, nd_hong): (Vec<BanGhiNguoiDung>, bool) =
            match doc_nguoi_dung_chi_doc(goc) {
                Ok(ds) => (ds, false),
                Err(_) => (Vec::new(), true),
            };
        let mut cu_theo_id: BTreeMap<&str, &BanGhiKhoaKhach> = BTreeMap::new();
        let mut cu_theo_bam: BTreeMap<&str, &BanGhiKhoaKhach> = BTreeMap::new();
        for c in &cu_ds {
            cu_theo_id.insert(c.id.as_str(), c);
            cu_theo_bam.insert(c.bam.as_str(), c);
            if let Some(ref bc) = c.bam_cu {
                cu_theo_bam.insert(bc.as_str(), c);
            }
        }

        let now = unix_now_secs();
        let mut kb_khoa_ds: Vec<Value> = Vec::with_capacity(kk_arr.len());
        let mut con_ids: BTreeSet<String> = BTreeSet::new();

        for item in kk_arr {
            let Some(k) = item.as_object() else {
                continue;
            };
            let id = k.get("id").and_then(Value::as_str).unwrap_or("");
            let nhan = k.get("nhan").and_then(Value::as_str).unwrap_or("Khoá khách");
            let bat = k.get("bat").and_then(Value::as_bool).unwrap_or(false);
            let bam = k.get("bam").and_then(Value::as_str).unwrap_or("");
            let bam_cu = k.get("bam_cu").and_then(Value::as_str);
            let cu_het_han = k.get("cu_het_han").and_then(Value::as_str);
            let het_han = k.get("het_han").and_then(Value::as_str);
            let chu_id = k.get("chu_id").and_then(Value::as_str);
            let pham_vi: Vec<String> = k
                .get("pham_vi")
                .and_then(Value::as_array)
                .map(|a| {
                    a.iter()
                        .filter_map(Value::as_str)
                        .map(str::to_string)
                        .collect()
                })
                .unwrap_or_default();
            con_ids.insert(id.to_string());

            let c = cu_theo_id.get(id).copied();
            let mut dang_co: Vec<&BanGhiKhoaKhach> = Vec::new();
            if let Some(ce) = c {
                dang_co.push(ce);
            }
            for b in [Some(bam), bam_cu].into_iter().flatten() {
                if let Some(cb) = cu_theo_bam.get(b).copied()
                    && !dang_co.iter().any(|x| x.id == cb.id)
                {
                    dang_co.push(cb);
                }
            }

            let tt = match c {
                None => "moi",
                Some(ce) if ce.bam != bam => "doi_bam",
                Some(ce) if ce.chu_id.as_deref() != chu_id => "doi_chu",
                Some(ce)
                    if (
                        ce.bat,
                        ce.pham_vi.as_slice(),
                        ce.nhan.as_str(),
                        ce.bam_cu.as_deref(),
                        ce.cu_het_han.as_deref(),
                        ce.het_han.as_deref(),
                    ) != (bat, pham_vi.as_slice(), nhan, bam_cu, cu_het_han, het_han) =>
                {
                    "doi"
                }
                Some(_) => "giu_nguyen",
            };
            let trung_khoa_khac = dang_co.iter().any(|x| x.id != id);
            let bo_chu = dang_co
                .iter()
                .filter_map(|x| x.chu_id.as_deref())
                .any(|ch| Some(ch) != chu_id);
            let mo_rong_pv =
                pham_vi_rong_hon(&pham_vi, c.map(|ce| ce.pham_vi.as_slice()));
            let bat_lai = bat && dang_co.iter().any(|x| !x.bat);

            let mut canh_bao: Vec<String> = Vec::new();
            if tt != "giu_nguyen" && pham_vi.iter().any(|x| x == "*") {
                canh_bao.push("phạm vi «*» — chỉ bao gồm khả năng đọc/suy luận an toàn; các khả năng nguy hiểm (điều khiển thiết bị, trình duyệt, gửi ra) cần cấp đích danh".to_string());
            }
            if bat_lai {
                canh_bao.push("khoá đang TẮT sẽ được BẬT LẠI".to_string());
            }
            if let Some(cid) = chu_id
                && let Some(ly_do) = chu_cua_ly_do(&ds_nd, cid, nd_hong)
            {
                canh_bao.push(format!(
                    "{ly_do} — khoá sẽ bị đóng sau khôi phục (401) cho tới khi chủ có mặt và được bật"
                ));
            }

            let mut muc_kb = Map::new();
            muc_kb.insert("id".to_string(), Value::String(id.to_string()));
            muc_kb.insert("nhan".to_string(), Value::String(nhan.to_string()));
            muc_kb.insert("bat".to_string(), Value::Bool(bat));
            muc_kb.insert("pham_vi".to_string(), json!(pham_vi));
            muc_kb.insert(
                "chu_id".to_string(),
                chu_id
                    .map(|s| Value::String(s.to_string()))
                    .unwrap_or(Value::Null),
            );
            muc_kb.insert("trang_thai".to_string(), Value::String(tt.to_string()));
            muc_kb.insert("mo_rong_pham_vi".to_string(), Value::Bool(mo_rong_pv));
            muc_kb.insert("bat_lai".to_string(), Value::Bool(bat_lai));
            muc_kb.insert(
                "canh_bao".to_string(),
                if canh_bao.is_empty() {
                    Value::Null
                } else {
                    Value::String(canh_bao.join("; "))
                },
            );
            muc_kb.insert("bo_chu".to_string(), Value::Bool(bo_chu));
            muc_kb.insert("trung_khoa_khac".to_string(), Value::Bool(trung_khoa_khac));
            muc_kb.insert("co_khoa_cu".to_string(), Value::Bool(bam_cu.is_some()));
            muc_kb.insert(
                "cu_het_han".to_string(),
                cu_het_han
                    .map(|s| Value::String(s.to_string()))
                    .unwrap_or(Value::Null),
            );
            muc_kb.insert(
                "het_han".to_string(),
                het_han
                    .map(|s| Value::String(s.to_string()))
                    .unwrap_or(Value::Null),
            );
            if let Some(ce) = c {
                muc_kb.insert(
                    "chu_id_hien_tai".to_string(),
                    ce.chu_id
                        .as_deref()
                        .map(|s| Value::String(s.to_string()))
                        .unwrap_or(Value::Null),
                );
            }
            kb_khoa_ds.push(Value::Object(muc_kb));

            if bo_chu {
                tu_choi.push(json!({
                    "tep": "khoa_khach.json",
                    "id": id,
                    "ly_do": "khoá đang có chủ mà bản sao lưu bỏ hoặc đổi chủ (khoá sẽ thoát trần của chủ và không còn tắt theo chủ) — thu hồi khoá này rồi khôi phục, hoặc sửa bản sao lưu giữ đúng chủ",
                }));
            }
            if trung_khoa_khac {
                tu_choi.push(json!({
                    "tep": "khoa_khach.json",
                    "id": id,
                    "ly_do": "khoá mang băm (bam hoặc bam_cu) trùng với khoá khác đang có trên máy",
                }));
            }
            if let Some(chh) = cu_het_han {
                match parse_iso_utc_secs(chh) {
                    Some(ts) if ts.saturating_sub(now) > CU_GIAY_TOI_DA => {
                        tu_choi.push(json!({
                            "tep": "khoa_khach.json",
                            "id": id,
                            "ly_do": format!(
                                "cu_het_han vượt quá trần {} ngày tính từ lúc khôi phục",
                                CU_GIAY_TOI_DA / 86_400_i64
                            ),
                        }));
                    }
                    Some(_) => {}
                    None => {
                        tu_choi.push(json!({
                            "tep": "khoa_khach.json",
                            "id": id,
                            "ly_do": "cu_het_han không phải chuỗi thời gian ISO hợp lệ",
                        }));
                    }
                }
            }
        }

        let se_mat: Vec<String> = cu_ds
            .iter()
            .filter(|c| !con_ids.contains(&c.id))
            .map(|c| c.id.clone())
            .collect();
        khac_biet.insert(
            "khoa_khach".to_string(),
            json!({
                "so_khoa": kk_arr.len(),
                "khoa": kb_khoa_ds,
                "se_mat": se_mat,
                "kho_hien_tai_hong": kho_hong,
            }),
        );
    }

    let bi_mat: Vec<String> = sach
        .keys()
        .filter(|k| k.starts_with("bi_mat/"))
        .cloned()
        .collect();
    if !bi_mat.is_empty() {
        khac_biet.insert("bi_mat".to_string(), json!(bi_mat));
    }

    bo.sort();
    let dau_trang_thai = dau_trang_thai_hien_tai(goc, &ghi);
    Ok(KeHoachKhoiPhuc {
        sha256: sha,
        dau_trang_thai,
        manifest,
        ghi,
        bo,
        giu_lai,
        tu_choi,
        khac_biet,
    })
}

async fn lap_ke_hoach(
    state: &AppState,
    du_lieu: Vec<u8>,
    mat_khau: Option<Zeroizing<String>>,
    sha256_can: Option<&str>,
) -> Result<KeHoachKhoiPhuc, LoiApi> {
    let sha = sha256_hex(&du_lieu);
    if let Some(can) = sha256_can
        && can != sha
    {
        return Err(LoiApi::new(
            409_u16,
            "Tệp áp dụng không phải tệp đã «Kiểm tra» (sha256 lệch) — kiểm tra lại đúng tệp này.",
            Some("conflict_error"),
            Some("chua_kiem_dung_tep"),
        ));
    }

    let tar_bytes = giai_ma_goi_w2a(du_lieu, mat_khau, &state.quan_tri.sao_luu).await?;
    let (manifest, mut sach) = tokio::task::spawn_blocking(move || {
        let (m, nd) = giai_ma_va_kiem_manifest(&tar_bytes)?;
        let s = kiem_hinh_dang(nd)?;
        Ok::<(Value, BTreeMap<String, Value>), LoiApi>((m, s))
    })
    .await
    .map_err(|_| loi_khong_hop_le_chung())??;

    if let Some(ds_raw) = sach
        .get("tu_xa.json")
        .and_then(Value::as_object)
        .and_then(|o| o.get("modules"))
        .and_then(Value::as_array)
        .cloned()
    {
        let chuan = kiem_cac_ban_ghi_tu_xa(&ds_raw, state.cau_hinh.cho_phep_loopback).await?;
        sach.insert("tu_xa.json".to_string(), json!({ "modules": chuan }));
    }

    let state = state.clone();
    tokio::task::spawn_blocking(move || {
        // Kế hoạch và dấu phải cùng phản ánh một lần đọc dưới khoá ghi.
        let _ghi_web = state.xac_thuc_web.khoa_ghi();
        let _combo_guard = giu_khoa_combo(&state.quan_tri.combo.khoa_tep);
        doi_chieu(&state.cau_hinh, state.bo_giai_ma.as_ref(), manifest, sach, sha)
    })
    .await
    .map_err(|_| loi_khong_hop_le_chung())?
}

// ───────────── sao lưu trước ghi, ghi nguyên tử và hoàn tác ─────────────

fn chep_thu_muc_de_quy(nguon: &Path, dich: &Path) -> std::io::Result<()> {
    tao_thu_muc_rieng(dich)?;
    for entry in fs::read_dir(nguon)? {
        let entry = entry?;
        let p_nguon = entry.path();
        let p_dich = dich.join(entry.file_name());
        let meta = fs::symlink_metadata(&p_nguon)?;
        if meta.file_type().is_symlink() {
            #[cfg(unix)]
            {
                let target = fs::read_link(&p_nguon)?;
                std::os::unix::fs::symlink(target, &p_dich)?;
            }
        } else if meta.is_dir() {
            chep_thu_muc_de_quy(&p_nguon, &p_dich)?;
        } else if meta.is_file() {
            let mode = {
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    meta.permissions().mode() & 0o777
                }
                #[cfg(not(unix))]
                {
                    0o600_u32
                }
            };
            let raw = fs::read(&p_nguon)?;
            ghi_nguyen_tu_quyen(&p_dich, &raw, mode)?;
        }
    }
    Ok(())
}

fn don_ban_truoc_khoi_phuc(goc: &Path) {
    if !goc.is_dir() {
        return;
    }
    let Ok(rd) = fs::read_dir(goc) else {
        return;
    };
    let han_giay: Option<i64> = std::env::var("WEB2API_GIU_TRUOC_KHOI_PHUC_NGAY")
        .ok()
        .and_then(|s| s.trim().parse::<i64>().ok())
        .filter(|&n| n > 0_i64)
        .map(|n| n.saturating_mul(86_400_i64));
    let now = unix_now_secs();

    let mut ds: Vec<(i64, String, PathBuf)> = Vec::new();
    for entry in rd.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if !name.starts_with(TIEN_TO_BAN_TRUOC) {
            continue;
        }
        let p = entry.path();
        let Ok(meta) = fs::symlink_metadata(&p) else {
            continue;
        };
        if meta.file_type().is_symlink() || !meta.is_dir() {
            continue;
        }
        let mtime = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .and_then(|d| i64::try_from(d.as_secs()).ok())
            .unwrap_or(0_i64);
        ds.push((mtime, name, p));
    }
    ds.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));

    let mut con_lai: Vec<PathBuf> = Vec::new();
    for (mtime, _, p) in ds {
        if han_giay.is_some_and(|han| now.saturating_sub(mtime) > han) {
            if fs::remove_dir_all(&p).is_err() {
                con_lai.push(p);
            }
        } else {
            con_lai.push(p);
        }
    }
    while con_lai.len() > TOI_DA_BAN_TRUOC {
        let bo = con_lai.remove(0_usize);
        let _ = fs::remove_dir_all(&bo);
    }
}

struct NhatKyGhi {
    goc: PathBuf,
    ten_truoc: String,
    so_ban: usize,
    tep: Vec<(String, bool)>,
    thu_muc_moi: Vec<PathBuf>,
}

fn doi_ten_ban_truoc(tm_truoc: &Path, tm_chinh: &Path) -> Result<(), std::io::Error> {
    fs::rename(tm_truoc, tm_chinh).map_err(|e| {
        let _ = fs::remove_dir_all(tm_truoc);
        e
    })
}

fn sao_luu_truoc_khi_ap_dung(goc: &Path) -> Result<(String, usize), std::io::Error> {
    let ten_truoc = format!(
        "{TIEN_TO_BAN_TRUOC}{}-{}",
        dau_thoi_gian_ban_truoc(),
        hex_ngau_nhien(3_usize)
    );
    let tm_chinh = duong_an_toan_trong_goc(goc, &ten_truoc)
        .map_err(|e| std::io::Error::new(ErrorKind::InvalidInput, e))?;
    let tm_truoc = goc.join(format!(".{ten_truoc}.dang-chep"));
    let kq = sao_luu_truoc_vao(goc, &tm_truoc);
    match kq {
        Ok(()) => doi_ten_ban_truoc(&tm_truoc, &tm_chinh)?,
        Err(e) => {
            let _ = fs::remove_dir_all(&tm_truoc);
            return Err(e);
        }
    }
    don_ban_truoc_khoi_phuc(goc);
    let so_ban = fs::read_dir(goc).map_or(0_usize, |rd| {
        rd.flatten()
            .filter(|e| {
                let name = e.file_name();
                let s = name.to_string_lossy();
                s.starts_with(TIEN_TO_BAN_TRUOC)
                    && e.file_type()
                        .is_ok_and(|ft| !ft.is_symlink() && ft.is_dir())
            })
            .count()
    });
    Ok((ten_truoc, so_ban))
}

fn sao_luu_truoc_vao(goc: &Path, tm_truoc: &Path) -> Result<(), std::io::Error> {
    tao_thu_muc_rieng(tm_truoc)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(tm_truoc, fs::Permissions::from_mode(0o700))?;
    }
    for &ten in TEP_CONG_KHAI {
        if let Ok(p) = duong_an_toan_trong_goc(goc, ten)
            && p.is_file()
        {
            let mode = {
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    fs::metadata(&p)
                        .map(|m| m.permissions().mode() & 0o777)
                        .unwrap_or(0o644_u32)
                }
                #[cfg(not(unix))]
                {
                    0o644_u32
                }
            };
            let raw = fs::read(&p)?;
            ghi_nguyen_tu_quyen(&tm_truoc.join(ten), &raw, mode)?;
        }
    }
    if let Ok(bm) = duong_an_toan_trong_goc(goc, "bi_mat")
        && bm.is_dir()
    {
        chep_thu_muc_de_quy(&bm, &tm_truoc.join("bi_mat"))?;
    }
    Ok(())
}

fn hoan_tac(nk: &mut NhatKyGhi) -> Vec<String> {
    let mut loi = Vec::new();
    for (rel, co_truoc) in nk.tep.iter().rev() {
        let kq: Result<(), String> = (|| {
            let p = duong_an_toan_trong_goc(&nk.goc, rel)?;
            if *co_truoc {
                let rel_cu = format!("{}/{rel}", nk.ten_truoc);
                let nguon = duong_an_toan_trong_goc(&nk.goc, &rel_cu)?;
                let mode = {
                    #[cfg(unix)]
                    {
                        use std::os::unix::fs::PermissionsExt;
                        fs::metadata(&nguon)
                            .map(|m| m.permissions().mode() & 0o777)
                            .unwrap_or_else(|_| quyen_tep(rel))
                    }
                    #[cfg(not(unix))]
                    {
                        quyen_tep(rel)
                    }
                };
                let raw = fs::read(&nguon).map_err(|e| e.to_string())?;
                ghi_nguyen_tu_quyen(&p, &raw, mode).map_err(|e| e.to_string())?;
            } else {
                xoa_tep_neu_co(&p).map_err(|e| e.to_string())?;
            }
            Ok(())
        })();
        if let Err(e) = kq {
            loi.push(format!("{rel}: {e}"));
        }
    }
    for d in nk.thu_muc_moi.iter().rev() {
        let _ = fs::remove_dir(d);
    }
    nk.tep.clear();
    nk.thu_muc_moi.clear();
    loi
}

fn loi_hoan_tac(ly_do: &str, loi: &[String], ten_truoc: &str) -> LoiApi {
    if !loi.is_empty() {
        return LoiApi::new(
            500_u16,
            format!(
                "Khôi phục thất bại: {ly_do}; hoàn tác CHƯA trọn ({}) — bản trước khôi phục còn nguyên ở <DATA>/{ten_truoc}/",
                loi.join("; ")
            ),
            Some("server_error"),
            Some("khoi_phuc_hoan_tac_loi"),
        );
    }
    LoiApi::new(
        500_u16,
        format!("Khôi phục thất bại: {ly_do} — đã hoàn tác, cấu hình như trước khi khôi phục."),
        Some("server_error"),
        Some("khoi_phuc_da_hoan_tac"),
    )
}

fn ghi_ke_hoach_ra_dia(
    cau_hinh: &CauHinh,
    ghi: &BTreeMap<String, Value>,
) -> Result<NhatKyGhi, LoiApi> {
    let goc = &cau_hinh.data_dir;
    for rel in ghi.keys() {
        duong_du_lieu(goc, rel)?;
    }
    let (ten_truoc, so_ban) = sao_luu_truoc_khi_ap_dung(goc).map_err(|e| {
        LoiApi::new(
            500_u16,
            format!(
                "Không tạo được bản lưu trước khi khôi phục ({}) — chưa ghi gì.",
                e.kind()
            ),
            Some("server_error"),
            Some("khoi_phuc_loi_ghi"),
        )
    })?;
    let mut nk = NhatKyGhi {
        goc: goc.clone(),
        ten_truoc,
        so_ban,
        tep: Vec::new(),
        thu_muc_moi: Vec::new(),
    };

    let kq_ghi: Result<(), String> = (|| {
        for (rel, val) in ghi {
            let p = duong_an_toan_trong_goc(goc, rel)?;
            if let Some(cha) = p.parent()
                && !cha.exists()
            {
                let mut thieu: Vec<PathBuf> = Vec::new();
                let mut cur = cha;
                while cur != goc && !cur.exists() {
                    thieu.push(cur.to_path_buf());
                    match cur.parent() {
                        Some(next) => cur = next,
                        None => break,
                    }
                }
                for d in thieu.into_iter().rev() {
                    tao_thu_muc_rieng(&d).map_err(|e| e.to_string())?;
                    #[cfg(unix)]
                    {
                        use std::os::unix::fs::PermissionsExt;
                        let _ = fs::set_permissions(&d, fs::Permissions::from_mode(0o700));
                    }
                    nk.thu_muc_moi.push(d);
                }
            }
            let co_truoc = p.exists();
            let plain = serde_json::to_vec_pretty(val).map_err(|e| e.to_string())?;
            let bytes = if rel.starts_with("bi_mat/") {
                ma_hoa_tep_bi_mat(&p, &plain, cau_hinh)?
            } else {
                plain
            };
            ghi_nguyen_tu_quyen(&p, &bytes, quyen_tep(rel)).map_err(|e| e.to_string())?;
            nk.tep.push((rel.clone(), co_truoc));
        }
        Ok(())
    })();

    if let Err(e) = kq_ghi {
        let loi = hoan_tac(&mut nk);
        let ten_truoc = nk.ten_truoc.clone();
        tracing::warn!(loi = %e, "Ghi kế hoạch khôi phục lỗi");
        return Err(loi_hoan_tac("ghi tệp lỗi", &loi, &ten_truoc));
    }
    Ok(nk)
}

fn kiem_chung_sau_ghi(state: &AppState, ghi: &BTreeMap<String, Value>) -> Option<String> {
    let Some(kk_arr) = ghi
        .get("khoa_khach.json")
        .and_then(Value::as_object)
        .and_then(|o| o.get("khoa"))
        .and_then(Value::as_array)
    else {
        return None;
    };
    let ds_dia = match doc_khoa_khach_chi_doc(&state.cau_hinh.data_dir) {
        Ok(ds) => ds,
        Err(e) => return Some(format!("khoá khách không đọc lại được sau ghi: {e}")),
    };
    let ds_cache = match state.kho_xac_thuc.lay_khoa_khach(&state.cau_hinh) {
        Ok(ds) => ds,
        Err(e) => return Some(format!("cache xác thực không đọc lại được khoá khách: {e}")),
    };

    for item in kk_arr {
        let Some(k) = item.as_object() else {
            continue;
        };
        let id = k.get("id").and_then(Value::as_str).unwrap_or("");
        let bam = k.get("bam").and_then(Value::as_str).unwrap_or("");
        let bat = k.get("bat").and_then(Value::as_bool).unwrap_or(false);
        let chu_id = k.get("chu_id").and_then(Value::as_str);
        let bam_cu = k.get("bam_cu").and_then(Value::as_str);
        let cu_het_han = k.get("cu_het_han").and_then(Value::as_str);
        let pham_vi: Vec<String> = k
            .get("pham_vi")
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(Value::as_str)
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default();

        let Some(r) = ds_dia.iter().find(|x| x.bam == bam) else {
            return Some(format!("khoá khách {id} không đọc lại được đúng như bản sao lưu"));
        };
        if r.id != id
            || r.bat != bat
            || r.pham_vi != pham_vi
            || r.chu_id.as_deref() != chu_id
        {
            return Some(format!("khoá khách {id} không đọc lại được đúng như bản sao lưu"));
        }
        if bam_cu.is_some()
            && (r.bam_cu.as_deref() != bam_cu || r.cu_het_han.as_deref() != cu_het_han)
        {
            return Some(format!(
                "khoá khách {id} không giữ đúng bam_cu hoặc cu_het_han"
            ));
        }
        let Some(t) = ds_cache.iter().find(|x| x.bam == bam) else {
            return Some(format!("khoá khách {id} không tra được qua đường xác thực"));
        };
        if t.id != id {
            return Some(format!("khoá khách {id} không tra được qua đường xác thực"));
        }
    }
    None
}

enum KetQuaApDungKhoiPhuc {
    ThanhCong(NhatKyGhi),
    LoiGhi(LoiApi),
    HoanTacSauKiemChung {
        ly_do: String,
        loi_hoan_tac: Vec<String>,
        ten_truoc: String,
    },
}

fn ap_dung_va_kiem_chung_khoi_phuc(
    state: &AppState,
    ghi: &BTreeMap<String, Value>,
    dau_can: Option<&DauTrangThai>,
) -> KetQuaApDungKhoiPhuc {
    // Thứ tự khoá cố định: xac_thuc_web.khoa_ghi() -> quan_tri.combo.khoa_tep
    let _ghi_web = state.xac_thuc_web.khoa_ghi();
    let _combo_guard = giu_khoa_combo(&state.quan_tri.combo.khoa_tep);
    // Chưa có lượt kiểm nào thì phải kiểm tra trước.
    if dau_can.is_none_or(|can| !con_dung_dau(can, &dau_trang_thai_hien_tai(&state.cau_hinh.data_dir, ghi), ghi)) {
        return KetQuaApDungKhoiPhuc::LoiGhi(LoiApi::new(
            409_u16,
            "Cấu hình trên máy đã đổi sau lúc kiểm tra, hãy kiểm tra lại",
            Some("conflict_error"),
            Some("cau_hinh_da_doi"),
        ));
    }
    let mut nk = match ghi_ke_hoach_ra_dia(&state.cau_hinh, ghi) {
        Ok(nk) => nk,
        Err(e) => {
            state.kho_xac_thuc.xoa_cache_khoa_khach_va_nguoi_dung();
            state.xac_thuc_web.tang_the_he_khoa_khach();
            state.cong_mcp.xoa_bo_dem_dung_cuoi_cho();
            return KetQuaApDungKhoiPhuc::LoiGhi(e);
        }
    };
    state.kho_xac_thuc.xoa_cache_khoa_khach_va_nguoi_dung();
    state.xac_thuc_web.tang_the_he_khoa_khach();
    state.cong_mcp.xoa_bo_dem_dung_cuoi_cho();
    if let Some(ly_do) = kiem_chung_sau_ghi(state, ghi) {
        let ten_truoc = nk.ten_truoc.clone();
        let loi_ht = hoan_tac(&mut nk);
        state.kho_xac_thuc.xoa_cache_khoa_khach_va_nguoi_dung();
        state.xac_thuc_web.tang_the_he_khoa_khach();
        state.cong_mcp.xoa_bo_dem_dung_cuoi_cho();
        return KetQuaApDungKhoiPhuc::HoanTacSauKiemChung {
            ly_do,
            loi_hoan_tac: loi_ht,
            ten_truoc,
        };
    }
    KetQuaApDungKhoiPhuc::ThanhCong(nk)
}

// ───────────── handler POST /api/khoi-phuc ─────────────


// ───────────── khôi phục đời 2: tải lên tệp tạm, kiểm, chờ khởi động ─────────────

const TRAN_TEP_TAI_LEN_V2: u64 = TRAN_TONG_V2 + 1024_u64 * 1024_u64;

/// Tải lên đã ghi vào tệp tạm; xoá thư mục tạm ở mọi nhánh bằng `Drop`.
struct TaiLen {
    thu_muc: PathBuf,
    tep: PathBuf,
    sha256: String,
    dau: Vec<u8>,
    co: u64,
    so_tep: usize,
    truong: BTreeMap<String, Vec<String>>,
}

impl Drop for TaiLen {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.thu_muc);
    }
}

impl TaiLen {
    fn lay_truong(&self, ten: &str) -> Option<&str> {
        self.truong
            .get(ten)
            .and_then(|v| v.first())
            .map(String::as_str)
    }

    fn la_v2(&self) -> bool {
        self.dau.len() >= 11_usize && &self.dau[..9] == MAGIC && self.dau[9] == 2_u8
    }
}

fn loi_qua_lon() -> LoiApi {
    LoiApi::new(
        413_u16,
        "Thân yêu cầu multipart vượt trần cho phép.",
        Some("invalid_request_error"),
        Some("request_too_large"),
    )
}

fn loi_multipart(msg: &str) -> LoiApi {
    LoiApi::new(
        400_u16,
        msg.to_string(),
        Some("invalid_request_error"),
        Some("invalid_multipart"),
    )
}

/// Bộ đọc đệm trên tệp thân multipart đã tải xuống.
struct DocDem {
    tep: fs::File,
    dem: Vec<u8>,
    het: bool,
}

impl DocDem {
    fn nap(&mut self) -> Result<bool, LoiApi> {
        use std::io::Read as _;
        if self.het {
            return Ok(false);
        }
        let mut khuc = [0_u8; 64_usize * 1024_usize];
        let n = self
            .tep
            .read(&mut khuc)
            .map_err(|_| loi_multipart("Không đọc được thân multipart."))?;
        if n == 0_usize {
            self.het = true;
            Ok(false)
        } else {
            self.dem.extend_from_slice(&khuc[..n]);
            Ok(true)
        }
    }

    fn tim(&self, mau: &[u8]) -> Option<usize> {
        if mau.is_empty() || mau.len() > self.dem.len() {
            return None;
        }
        self.dem.windows(mau.len()).position(|w| w == mau)
    }

    /// Đọc tới khi đệm có ít nhất `can` byte hoặc hết tệp.
    fn du(&mut self, can: usize) -> Result<(), LoiApi> {
        while self.dem.len() < can && self.nap()? {}
        Ok(())
    }
}

enum DichPhan {
    Tep {
        tep: fs::File,
        bam: Sha256,
        dau: Vec<u8>,
        co: u64,
    },
    Truong(Vec<u8>),
    Bo,
}

impl DichPhan {
    fn ghi(&mut self, du_lieu: &[u8]) -> Result<(), LoiApi> {
        use std::io::Write as _;
        match self {
            DichPhan::Tep { tep, bam, dau, co } => {
                if dau.len() < 11_usize {
                    let lay = (11_usize - dau.len()).min(du_lieu.len());
                    dau.extend_from_slice(&du_lieu[..lay]);
                }
                *co = co.saturating_add(du_lieu.len() as u64);
                // Trần chỉ nới khi đầu tệp là đời 2.
                let tran = if dau.len() >= 11_usize && &dau[..9] == MAGIC && dau[9] == 2_u8 {
                    TRAN_TEP_TAI_LEN_V2
                } else {
                    TRAN_TEP_TAI_LEN as u64
                };
                if *co > tran {
                    return Err(loi_qua_lon());
                }
                bam.update(du_lieu);
                tep.write_all(du_lieu)
                    .map_err(|_| loi_multipart("Không ghi được tệp tải lên."))?;
            }
            DichPhan::Truong(v) => {
                if v.len() + du_lieu.len() > 1024_usize * 1024_usize {
                    return Err(loi_multipart("Trường văn bản multipart vượt quá 1 MiB."));
                }
                v.extend_from_slice(du_lieu);
            }
            DichPhan::Bo => {}
        }
        Ok(())
    }
}

fn tham_so_disposition(val: &str, khoa: &str) -> Option<String> {
    for phan in val.split(';').skip(1_usize) {
        let Some((k, v)) = phan.trim().split_once('=') else {
            continue;
        };
        if k.trim().eq_ignore_ascii_case(khoa) {
            let v = v.trim();
            let v = v
                .strip_prefix('"')
                .and_then(|s| s.strip_suffix('"'))
                .unwrap_or(v);
            return Some(v.replace("\\\"", "\"").replace("\\\\", "\\"));
        }
    }
    None
}

/// Ghi thân multipart xuống tệp tạm theo luồng rồi tách trường/tệp, cũng theo
/// luồng: gói đời 2 tới 512 MiB không vào RAM.
async fn doc_multipart_tep_tam(state: &AppState, req: Request) -> Result<TaiLen, LoiApi> {
    use futures_util::StreamExt as _;
    use std::io::Write as _;

    let ct = req
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_string();
    let mut phan_ct = ct.split(';');
    if !phan_ct
        .next()
        .unwrap_or("")
        .trim()
        .eq_ignore_ascii_case("multipart/form-data")
    {
        return Err(LoiApi::new(
            415_u16,
            "Chỉ chấp nhận Content-Type: multipart/form-data",
            Some("invalid_request_error"),
            Some("unsupported_media_type"),
        ));
    }
    let boundary = phan_ct
        .filter_map(|p| p.trim().split_once('='))
        .find(|(k, _)| k.trim().eq_ignore_ascii_case("boundary"))
        .map(|(_, v)| {
            v.trim()
                .strip_prefix('"')
                .and_then(|s| s.strip_suffix('"'))
                .unwrap_or_else(|| v.trim())
                .to_string()
        })
        .filter(|b| !b.is_empty() && b.len() <= 200_usize)
        .ok_or_else(|| loi_multipart("Thiếu hoặc sai tham số boundary trong Content-Type multipart/form-data."))?;
    if let Some(cl) = req
        .headers()
        .get(header::CONTENT_LENGTH)
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.parse::<u64>().ok())
        && cl > TRAN_TEP_TAI_LEN_V2 + 2_u64 * 1024_u64 * 1024_u64
    {
        return Err(loi_qua_lon());
    }

    let goc = state.cau_hinh.data_dir.clone();
    let thu_muc = goc.join(format!(".khoi-phuc-tai-{}", hex_ngau_nhien(8_usize)));
    tao_thu_muc_rieng(&thu_muc).map_err(|_| loi_duong_kho())?;
    let mut tai = TaiLen {
        tep: thu_muc.join("tep.w2a"),
        thu_muc,
        sha256: String::new(),
        dau: Vec::new(),
        co: 0_u64,
        so_tep: 0_usize,
        truong: BTreeMap::new(),
    };
    let than_path = tai.thu_muc.join("than.bin");
    {
        let mut than = fs::File::create(&than_path).map_err(|_| loi_duong_kho())?;
        let mut luong = req.into_body().into_data_stream();
        let mut tong: u64 = 0_u64;
        while let Some(khuc) = luong.next().await {
            let khuc = khuc.map_err(|_| loi_multipart("Không đọc được thân multipart."))?;
            tong = tong.saturating_add(khuc.len() as u64);
            if tong > TRAN_TEP_TAI_LEN_V2 + 2_u64 * 1024_u64 * 1024_u64 {
                return Err(loi_qua_lon());
            }
            than.write_all(&khuc)
                .map_err(|_| loi_multipart("Không ghi được thân multipart."))?;
        }
        than.sync_all()
            .map_err(|_| loi_multipart("Không ghi được thân multipart."))?;
    }

    // Tách multipart trên tệp tạm.
    let tep_than = fs::File::open(&than_path).map_err(|_| loi_duong_kho())?;
    let mut doc = DocDem {
        tep: tep_than,
        dem: Vec::new(),
        het: false,
    };
    let dau_tien = format!("--{boundary}").into_bytes();
    loop {
        if let Some(pos) = doc.tim(&dau_tien) {
            doc.dem.drain(..pos + dau_tien.len());
            break;
        }
        if !doc.nap()? {
            return Err(loi_multipart("Không tìm thấy boundary mở đầu multipart."));
        }
        if doc.dem.len() > 1024_usize * 1024_usize {
            return Err(loi_multipart("Không tìm thấy boundary mở đầu multipart."));
        }
    }
    let delim_crlf = format!("\r\n--{boundary}").into_bytes();
    let delim_lf = format!("\n--{boundary}").into_bytes();
    loop {
        doc.du(2_usize)?;
        if doc.dem.starts_with(b"--") {
            break;
        }
        if doc.dem.starts_with(b"\r\n") {
            doc.dem.drain(..2_usize);
        } else if doc.dem.starts_with(b"\n") {
            doc.dem.drain(..1_usize);
        } else {
            return Err(loi_multipart("Dữ liệu sau boundary multipart không hợp lệ."));
        }
        // Tiêu đề của phần.
        let (vi_tri, do_dai) = loop {
            let a = doc.tim(b"\r\n\r\n").map(|p| (p, 4_usize));
            let b = doc.tim(b"\n\n").map(|p| (p, 2_usize));
            match (a, b) {
                (Some(x), Some(y)) => break if x.0 <= y.0 { x } else { y },
                (Some(x), None) => break x,
                (None, Some(y)) => break y,
                (None, None) => {
                    if doc.dem.len() > 64_usize * 1024_usize || !doc.nap()? {
                        return Err(loi_multipart("Thiếu dấu phân cách tiêu đề trong phần multipart."));
                    }
                }
            }
        };
        let dau_phan: Vec<u8> = doc.dem.drain(..vi_tri + do_dai).collect();
        let dau_chu = String::from_utf8_lossy(&dau_phan[..vi_tri]).into_owned();
        let disp = dau_chu
            .lines()
            .filter_map(|dong| dong.split_once(':'))
            .find(|(k, _)| k.trim().eq_ignore_ascii_case("content-disposition"))
            .map(|(_, v)| v.trim().to_string())
            .ok_or_else(|| loi_multipart("Thiếu Content-Disposition trong phần multipart."))?;
        let ten_truong = tham_so_disposition(&disp, "name")
            .filter(|s| !s.is_empty())
            .ok_or_else(|| loi_multipart("Thiếu tên trường trong phần multipart."))?;
        let ten_tep = tham_so_disposition(&disp, "filename");
        let mut dich = match &ten_tep {
            Some(_) if ten_truong == "tep" => {
                tai.so_tep += 1_usize;
                if tai.so_tep > 1_usize {
                    DichPhan::Bo
                } else {
                    DichPhan::Tep {
                        tep: fs::File::create(&tai.tep).map_err(|_| loi_duong_kho())?,
                        bam: Sha256::new(),
                        dau: Vec::new(),
                        co: 0_u64,
                    }
                }
            }
            Some(_) => {
                tai.so_tep += 1_usize;
                DichPhan::Bo
            }
            None => DichPhan::Truong(Vec::new()),
        };
        // Thân phần tới boundary kế.
        loop {
            let a = doc.tim(&delim_crlf).map(|p| (p, delim_crlf.len()));
            let b = doc.tim(&delim_lf).map(|p| (p, delim_lf.len()));
            let tim_thay = match (a, b) {
                (Some(x), Some(y)) => Some(if x.0 <= y.0 { x } else { y }),
                (Some(x), None) => Some(x),
                (None, Some(y)) => Some(y),
                (None, None) => None,
            };
            if let Some((pos, do_dai)) = tim_thay {
                let du_lieu: Vec<u8> = doc.dem.drain(..pos).collect();
                dich.ghi(&du_lieu)?;
                doc.dem.drain(..do_dai);
                break;
            }
            let giu = delim_crlf.len().max(delim_lf.len());
            if doc.dem.len() > giu {
                let xa = doc.dem.len() - giu;
                let du_lieu: Vec<u8> = doc.dem.drain(..xa).collect();
                dich.ghi(&du_lieu)?;
            }
            if !doc.nap()? {
                return Err(loi_multipart("Thiếu boundary kết thúc phần multipart."));
            }
        }
        match dich {
            DichPhan::Tep { tep, bam, dau, co } => {
                drop(tep);
                tai.sha256 = format!("{:x}", bam.finalize());
                tai.dau = dau;
                tai.co = co;
            }
            DichPhan::Truong(v) => {
                let chu = String::from_utf8(v)
                    .map_err(|_| loi_multipart("Trường văn bản multipart không phải UTF-8."))?;
                tai.truong.entry(ten_truong).or_default().push(chu);
            }
            DichPhan::Bo => {}
        }
    }
    let _ = fs::remove_file(&than_path);
    Ok(tai)
}

/// Liệt kê tệp trong thư mục gói đã mở, đường tương đối chuẩn, không symlink.
fn liet_ke_tep_goi(goc: &Path) -> Result<Vec<(String, u64)>, LoiApi> {
    fn di(
        goc: &Path,
        rel_dir: &str,
        ra: &mut Vec<(String, u64)>,
    ) -> Result<(), LoiApi> {
        let dir = if rel_dir.is_empty() {
            goc.to_path_buf()
        } else {
            goc.join(rel_dir)
        };
        let mut muc: Vec<PathBuf> = Vec::new();
        for e in fs::read_dir(&dir).map_err(|_| loi_khong_hop_le_chung())? {
            muc.push(e.map_err(|_| loi_khong_hop_le_chung())?.path());
        }
        muc.sort();
        for p in muc {
            let ten = p
                .file_name()
                .and_then(|n| n.to_str())
                .ok_or_else(loi_khong_hop_le_chung)?;
            let rel = if rel_dir.is_empty() {
                ten.to_string()
            } else {
                format!("{rel_dir}/{ten}")
            };
            let meta = fs::symlink_metadata(&p).map_err(|_| loi_khong_hop_le_chung())?;
            if meta.file_type().is_symlink() {
                return Err(loi_khong_hop_le_chung());
            }
            if meta.is_dir() {
                di(goc, &rel, ra)?;
            } else if meta.is_file() {
                ra.push((rel, meta.len()));
            } else {
                return Err(loi_khong_hop_le_chung());
            }
        }
        Ok(())
    }
    let mut ra = Vec::new();
    di(goc, "", &mut ra)?;
    ra.sort();
    Ok(ra)
}

/// Kiểm gói đời 2 đã mở: BO_QUA, JSON, SQLite, bộ kiểm đời 1 cho cấu hình/bí mật.
fn kiem_goi_v2_da_mo(
    goc: &Path,
    cau_hinh: &CauHinh,
) -> Result<Vec<(String, u64)>, LoiApi> {
    let ds = liet_ke_tep_goi(goc)?;
    let mut sach: BTreeMap<String, Value> = BTreeMap::new();
    for (rel, _) in &ds {
        if !la_duong_rel_chuan(rel)
            || duong_an_toan_trong_goc(&cau_hinh.data_dir, rel).is_err()
        {
            return Err(loi_khong_hop_le_chung());
        }
        let la_bi_mat = rel.starts_with("bi_mat/");
        if !la_bi_mat && rel != "thong_tin.json" && ly_do_bo_qua(rel).is_some() {
            return Err(loi_sai_sao_luu(format!(
                "Bản sao lưu không hợp lệ (mục {rel} thuộc danh sách bỏ qua)."
            )));
        }
        let p = goc.join(rel);
        if la_tep_sqlite(&p) {
            let ket_noi = rusqlite::Connection::open_with_flags(
                &p,
                rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
            )
            .map_err(|_| loi_khong_hop_le_chung())?;
            let kq: String = ket_noi
                .pragma_query_value(None, "integrity_check", |h| h.get(0))
                .map_err(|_| loi_khong_hop_le_chung())?;
            if kq != "ok" {
                return Err(loi_sai_sao_luu(format!(
                    "Bản sao lưu không hợp lệ (SQLite {rel} hỏng)."
                )));
            }
            continue;
        }
        if rel.ends_with(".json") {
            let raw = fs::read(&p).map_err(|_| loi_khong_hop_le_chung())?;
            let val: Value = serde_json::from_slice(&raw).map_err(|_| {
                loi_sai_sao_luu(format!(
                    "Bản sao lưu không hợp lệ ({rel} không phải JSON hợp lệ)."
                ))
            })?;
            if bo_kiem_cua(rel).is_some() {
                sach.insert(rel.clone(), val);
            } else if la_bi_mat {
                // Bí mật ngoài bộ kiểm cũ thì không nhận.
                return Err(loi_khong_hop_le_chung());
            }
        } else if la_bi_mat {
            return Err(loi_khong_hop_le_chung());
        }
    }
    // Cấu hình đời 1 và bi_mat qua đúng bộ kiểm cũ.
    kiem_hinh_dang(sach)?;
    Ok(ds)
}

/// Mã hoá lại `bi_mat/` dạng rõ trong thư mục chờ bằng khoá máy này,
/// AAD theo đường đích cuối cùng.
fn ma_hoa_lai_bi_mat(
    goc_cho: &Path,
    cau_hinh: &CauHinh,
    ds: &[(String, u64)],
) -> Result<(), LoiApi> {
    for (rel, _) in ds {
        if !rel.starts_with("bi_mat/") {
            continue;
        }
        let p_cho = goc_cho.join(rel);
        let ro = fs::read(&p_cho).map_err(|_| loi_khong_hop_le_chung())?;
        let dich = cau_hinh.data_dir.join(rel);
        let ma = ma_hoa_tep_bi_mat(&dich, &ro, cau_hinh)
            .map_err(|_| loi_khong_hop_le_chung())?;
        fs::write(&p_cho, &ma).map_err(|_| loi_duong_kho())?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(&p_cho, fs::Permissions::from_mode(0o600));
        }
    }
    Ok(())
}

fn loi_409_chua_kiem() -> LoiApi {
    LoiApi::new(
        409_u16,
        "Chưa «Kiểm tra» đúng tệp này — hãy kiểm tra trước khi áp dụng.",
        Some("conflict_error"),
        Some("chua_kiem_dung_tep"),
    )
}

async fn xu_ly_khoi_phuc_v2(
    state: &AppState,
    nguoi_goi: &str,
    tai: &TaiLen,
) -> Result<Response, LoiApi> {
    let che_do = tai
        .lay_truong("che_do")
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("kiem")
        .to_ascii_lowercase();
    if che_do != "kiem" && che_do != "ap_dung" {
        return Err(LoiApi::new(
            400_u16,
            "«che_do» chỉ nhận «kiem» hoặc «ap_dung».",
            Some("invalid_request_error"),
            Some("invalid_request"),
        ));
    }
    let Some(mat_khau) = tai
        .lay_truong("mat_khau")
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| Zeroizing::new(s.to_string()))
    else {
        return Err(loi_khong_hop_le_chung());
    };
    if che_do == "ap_dung" {
        let sha_can = tai
            .lay_truong("sha256")
            .map(str::trim)
            .filter(|s| la_sha256_hex(s));
        if sha_can != Some(tai.sha256.as_str()) {
            return Err(loi_409_chua_kiem());
        }
        let co_luot = khoa_luot_kiem(state)
            .keys()
            .any(|(nguoi, sha, _)| nguoi == nguoi_goi && sha == &tai.sha256);
        if !co_luot {
            return Err(loi_409_chua_kiem());
        }
    }
    // Đo ổ trống trước khi mở gói.
    let goc = state.cau_hinh.data_dir.clone();
    if let Some(trong) = crate::api_he_thong::doc_dia(&goc)["trong"].as_u64() {
        kiem_o_trong(trong, tai.co.saturating_mul(2_u64).min(TRAN_TONG_V2))?;
    }
    let _suat = giu_suat_scrypt(&state.quan_tri.sao_luu)?;
    let cau_hinh = state.cau_hinh.clone();
    let tep_goi = tai.tep.clone();
    let sha = tai.sha256.clone();
    let ap_dung = che_do == "ap_dung";
    let ma = hex_ngau_nhien(8_usize);
    let ma_bg = ma;
    let ds = tokio::task::spawn_blocking(move || -> Result<Vec<(String, u64)>, LoiApi> {
        let _suat = _suat;
        let goc = &cau_hinh.data_dir;
        let (thu_muc_cho, du_lieu) = if ap_dung {
            let cho = goc.join(".khoi-phuc-cho");
            // Gọi lại thì thay lượt chờ cũ.
            let _ = fs::remove_dir_all(&cho);
            let du_lieu = cho.join(&ma_bg).join("du_lieu");
            tao_thu_muc_rieng(&du_lieu).map_err(|_| loi_duong_kho())?;
            (Some(cho), du_lieu)
        } else {
            let tam = goc.join(format!(".khoi-phuc-kiem-{}", hex_ngau_nhien(8_usize)));
            let du_lieu = tam.join("du_lieu");
            tao_thu_muc_rieng(&du_lieu).map_err(|_| loi_duong_kho())?;
            (Some(tam), du_lieu)
        };
        let kq = (|| -> Result<Vec<(String, u64)>, LoiApi> {
            let tep = fs::File::open(&tep_goi).map_err(|_| loi_khong_hop_le_chung())?;
            goi_v2::mo_goi_v2(&mat_khau, tep, &du_lieu, TRAN_TONG_V2)
                .map_err(|_| loi_khong_hop_le_chung())?;
            let ds = kiem_goi_v2_da_mo(&du_lieu, &cau_hinh)?;
            // Bản rõ bi_mat không nằm lại: mã hoá ngay sau khi mở/kiểm.
            ma_hoa_lai_bi_mat(&du_lieu, &cau_hinh, &ds)?;
            if ap_dung {
                let cho = thu_muc_cho.as_ref().expect("thư mục chờ");
                let tep_json: Vec<Value> = ds
                    .iter()
                    .map(|(rel, co)| json!({"duong": rel, "kich_thuoc": co}))
                    .collect();
                let san_sang = json!({
                    "ma": ma_bg,
                    "sha256": sha,
                    "tao_luc": bay_gio_iso(),
                    "tep": tep_json,
                });
                // Dấu sẵn sàng ghi SAU CÙNG, nguyên tử kèm fsync.
                khoi_phuc_v2::ghi_san_sang(cho, &san_sang)
                    .map_err(|_| loi_duong_kho())?;
            }
            Ok(ds)
        })();
        if !ap_dung || kq.is_err() {
            if let Some(tm) = &thu_muc_cho {
                let _ = fs::remove_dir_all(tm);
            }
        }
        kq
    })
    .await
    .map_err(|_| loi_khong_hop_le_chung())??;

    let tong_co: u64 = ds.iter().map(|(_, co)| *co).sum();
    if ap_dung {
        khoa_luot_kiem(state).retain(|(nguoi, sha_luot, _), _| {
            !(nguoi == nguoi_goi && sha_luot == &tai.sha256)
        });
        let mut them = BTreeMap::new();
        them.insert("so_tep".to_string(), json!(ds.len()));
        ghi_nhat_ky_qt(
            state,
            "thong_tin",
            "Khôi phục đời 2 đã sẵn sàng chờ khởi động lại",
            them,
        );
        return Ok(json_no_store(json!({
            "ok": true,
            "can_khoi_dong_lai": true,
            "thong_bao": "Đã sẵn sàng. Khởi động lại máy chủ để hoàn tất.",
        })));
    }
    let dau = tai.sha256.clone();
    {
        let mut luot = khoa_luot_kiem(state);
        luot.insert(
            (nguoi_goi.to_string(), tai.sha256.clone(), dau.clone()),
            (std::time::Instant::now(), DauTrangThai::new()),
        );
        if luot.len() > TRAN_LUOT_KIEM
            && let Some(cu_nhat) = luot
                .iter()
                .min_by_key(|(_, (luc, _))| *luc)
                .map(|(k, _)| k.clone())
        {
            luot.remove(&cu_nhat);
        }
    }
    let se_ap_dung: Vec<Value> = ds
        .iter()
        .map(|(rel, co)| json!({"duong": rel, "kich_thuoc": co, "co": co}))
        .collect();
    let ten_tep: Vec<&str> = ds.iter().map(|(rel, _)| rel.as_str()).collect();
    Ok(json_no_store(json!({
        "ok": true,
        "che_do": "kiem",
        "phien_ban": 2,
        "sha256": tai.sha256,
        "dau_trang_thai": dau,
        "se_ap_dung": ten_tep,
        "tep": se_ap_dung,
        "so_tep": ds.len(),
        "tong_co": tong_co,
        "se_bo": [],
        "co_the_ap_dung": true,
        "tu_choi": [],
        "giu_lai": [],
        "khac_biet": {},
    })))
}

async fn xoa_cho_handler(State(state): State<AppState>, req: Request) -> Response {
    match xu_ly_xoa_cho(&state, req).await {
        Ok(resp) => resp,
        Err(loi) => loi_no_store(loi),
    }
}

async fn xu_ly_xoa_cho(state: &AppState, req: Request) -> Result<Response, LoiApi> {
    let (_, phien) = crate::xac_thuc_web::nguoi_goi_quan_tri(state, &req)?;
    crate::xac_thuc_web::kiem_step_up(state, &phien)?;
    let _guard = giu_khoa_khoi_phuc(&state.quan_tri.sao_luu)?;
    let cho = state.cau_hinh.data_dir.join(".khoi-phuc-cho");
    match fs::remove_dir_all(&cho) {
        Ok(()) => {}
        Err(e) if e.kind() == ErrorKind::NotFound => {}
        Err(_) => return Err(loi_duong_kho()),
    }
    ghi_nhat_ky_qt(
        state,
        "thong_tin",
        "Đã bỏ lượt chờ khôi phục đời 2",
        BTreeMap::new(),
    );
    Ok(json_no_store(json!({"ok": true})))
}

async fn khoi_phuc_handler(State(state): State<AppState>, req: Request) -> Response {
    match xu_ly_khoi_phuc(&state, req).await {
        Ok(resp) => resp,
        Err(loi) => loi_no_store(loi),
    }
}

async fn xu_ly_khoi_phuc(state: &AppState, req: Request) -> Result<Response, LoiApi> {
    let (nguoi_goi, _) = crate::xac_thuc_web::nguoi_goi_quan_tri(state, &req)?;
    let _guard = giu_khoa_khoi_phuc(&state.quan_tri.sao_luu)?;

    let tai = doc_multipart_tep_tam(state, req).await?;
    let yc = &tai;
    if tai.so_tep != 1_usize || tai.co == 0_u64 {
        ghi_nhat_ky_qt(
            state,
            "canh_bao",
            "Khôi phục thất bại: thiếu hoặc thừa tệp trong trường «tep»",
            BTreeMap::new(),
        );
        return Err(loi_sai_sao_luu(
            "Cần đúng một tệp sao lưu trong trường «tep».",
        ));
    }
    if tai.la_v2() {
        return xu_ly_khoi_phuc_v2(state, &nguoi_goi, &tai).await;
    }
    let du_lieu = fs::read(&tai.tep).map_err(|_| loi_khong_hop_le_chung())?;
    let mat_khau = yc
        .lay_truong("mat_khau")
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| Zeroizing::new(s.to_string()));
    let che_do = yc
        .lay_truong("che_do")
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("kiem")
        .to_ascii_lowercase();
    if che_do != "kiem" && che_do != "ap_dung" {
        return Err(LoiApi::new(
            400_u16,
            "«che_do» chỉ nhận «kiem» hoặc «ap_dung».",
            Some("invalid_request_error"),
            Some("invalid_request"),
        ));
    }

    let ho_tro_dau = yc.lay_truong("ho_tro_dau_trang_thai") == Some("true");
    let luot_can = if che_do == "ap_dung" {
        // Tra bản ghi đã duyệt phía máy chủ theo sha256 của tệp và dấu
        // trạng thái: chưa kiểm tra đúng tệp này thì không áp dụng, gửi
        // dấu không có bản ghi tương ứng cũng không áp dụng (g091 A1).
        let sha_thuc = sha256_hex(&du_lieu);
        if let Some(sha_can) = yc
            .lay_truong("sha256")
            .map(str::trim)
            .filter(|s| !s.is_empty())
            && sha_can != sha_thuc
        {
            return Err(LoiApi::new(
                409_u16,
                "Tệp áp dụng không phải tệp đã «Kiểm tra» (sha256 lệch) — kiểm tra lại đúng tệp này.",
                Some("conflict_error"),
                Some("chua_kiem_dung_tep"),
            ));
        }
        let dau_gui = yc
            .lay_truong("dau_trang_thai")
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let (co_luot, luot) = {
            let ds = khoa_luot_kiem(state);
            let co_luot = ds.keys().any(|(nguoi, sha, _)| {
                nguoi == &nguoi_goi && sha == &sha_thuc
            });
            let khoa = (
                nguoi_goi.clone(),
                sha_thuc.clone(),
                dau_gui.unwrap_or_default().to_string(),
            );
            let luot = if ho_tro_dau && dau_gui.is_none() {
                None
            } else {
                ds.get(&khoa).map(|(_, dau)| (khoa, dau.clone())).or_else(|| {
                    // Client chưa báo hỗ trợ dấu lúc kiểm nhưng có gửi lại dấu.
                    let dau_gui = dau_gui?;
                    let khoa_cu = (nguoi_goi.clone(), sha_thuc.clone(), String::new());
                    let (_, dau) = ds.get(&khoa_cu)?;
                    (ma_dau(dau) == dau_gui).then(|| (khoa_cu, dau.clone()))
                })
            };
            (co_luot, luot)
        };
        let Some(luot) = luot else {
            return Err(if !co_luot {
                LoiApi::new(
                    409_u16,
                    "Chưa «Kiểm tra» đúng tệp này — hãy kiểm tra trước khi áp dụng.",
                    Some("conflict_error"),
                    Some("chua_kiem_dung_tep"),
                )
            } else {
                LoiApi::new(
                    409_u16,
                    "Cấu hình trên máy đã đổi sau lúc kiểm tra, hãy kiểm tra lại",
                    Some("conflict_error"),
                    Some("cau_hinh_da_doi"),
                )
            });
        };
        Some(luot)
    } else {
        None
    };

    if che_do == "kiem" {
        let kh = match lap_ke_hoach(state, du_lieu, mat_khau, None).await {
            Ok(kh) => kh,
            Err(e) => {
                let mut them = BTreeMap::new();
                them.insert("che_do".to_string(), Value::String("kiem".to_string()));
                ghi_nhat_ky_qt(
                    state,
                    "canh_bao",
                    &format!("Khôi phục thất bại (kiem): {}", e.thong_diep),
                    them,
                );
                return Err(e);
            }
        };
        let dau = ma_dau(&kh.dau_trang_thai);
        {
            let mut ds = khoa_luot_kiem(state);
            // Giữ lượt của client cũ nếu trạng thái máy chưa đổi.
            let khoa_cu = (nguoi_goi.clone(), kh.sha256.clone(), String::new());
            let khoa = if ho_tro_dau {
                (nguoi_goi, kh.sha256.clone(), dau.clone())
            } else {
                khoa_cu.clone()
            };
            if kh.tu_choi.is_empty() {
                if ds.get(&khoa_cu).is_some_and(|(_, cu)| cu != &kh.dau_trang_thai) {
                    ds.remove(&khoa_cu);
                }
                ds.insert(khoa, (std::time::Instant::now(), kh.dau_trang_thai.clone()));
                if ds.len() > TRAN_LUOT_KIEM
                    && let Some(cu_nhat) = ds.iter()
                        .min_by_key(|(_, (luc, _))| *luc)
                        .map(|(k, _)| k.clone())
                {
                    ds.remove(&cu_nhat);
                }
            } else {
                // Lượt kiểm không áp dụng được thì không giữ để áp dụng,
                // và bỏ lượt cũ cùng tệp để không dùng nhầm lượt trước.
                ds.remove(&khoa_cu);
                ds.remove(&khoa);
            }
        }
        let mut them = BTreeMap::new();
        them.insert("so_tep".to_string(), json!(kh.ghi.len()));
        them.insert("tu_choi".to_string(), json!(kh.tu_choi.len()));
        ghi_nhat_ky_qt(
            state,
            "thong_tin",
            "Kiểm tra bản sao lưu (chế độ kiem)",
            them,
        );
        let se_ap_dung: Vec<String> = kh.ghi.keys().cloned().collect();
        let modules_git = kh
            .manifest
            .get("modules_git")
            .cloned()
            .unwrap_or_else(|| json!([]));
        let co_the_ap_dung = kh.tu_choi.is_empty();
        return Ok(json_no_store(json!({
            "ok": true,
            "che_do": "kiem",
            "sha256": kh.sha256,
            "dau_trang_thai": dau,
            "se_ap_dung": se_ap_dung,
            "se_bo": kh.bo,
            "bi_mat": if kh.khac_biet.contains_key("bi_mat") {
                "có trong bản sao lưu"
            } else {
                "không có trong bản sao lưu"
            },
            "modules_git": modules_git,
            "co_the_ap_dung": co_the_ap_dung,
            "tu_choi": kh.tu_choi,
            "giu_lai": kh.giu_lai,
            "khac_biet": Value::Object(kh.khac_biet),
        })));
    }

    // che_do == "ap_dung"
    let sha_da_kiem = yc
        .lay_truong("sha256")
        .map(str::trim)
        .filter(|s| la_sha256_hex(s));
    let Some(sha_can) = sha_da_kiem else {
        return Err(LoiApi::new(
            409_u16,
            "Áp dụng cần «sha256» của tệp đã «Kiểm tra» (trả về ở chế độ kiem).",
            Some("conflict_error"),
            Some("chua_kiem_dung_tep"),
        ));
    };
    let kh = match lap_ke_hoach(state, du_lieu, mat_khau, Some(sha_can)).await {
        Ok(kh) => kh,
        Err(e) => {
            let mut them = BTreeMap::new();
            them.insert("che_do".to_string(), Value::String("ap_dung".to_string()));
            ghi_nhat_ky_qt(
                state,
                "canh_bao",
                &format!("Khôi phục thất bại (ap_dung): {}", e.thong_diep),
                them,
            );
            return Err(e);
        }
    };

    if !kh.tu_choi.is_empty() {
        let ds = kh
            .tu_choi
            .iter()
            .filter_map(|t| {
                let obj = t.as_object()?;
                let tep = obj.get("tep").and_then(Value::as_str).unwrap_or("");
                let id = obj.get("id").and_then(Value::as_str).unwrap_or("");
                let ly_do = obj.get("ly_do").and_then(Value::as_str).unwrap_or("");
                Some(format!("{tep} «{}»: {ly_do}", nhac_lai(id, 64_usize)))
            })
            .collect::<Vec<String>>()
            .join("; ");
        let err = LoiApi::new(
            409_u16,
            format!("Không áp dụng — có mục bị từ chối: {ds}"),
            Some("conflict_error"),
            Some("khoi_phuc_xung_dot"),
        );
        let mut them = BTreeMap::new();
        them.insert("che_do".to_string(), Value::String("ap_dung".to_string()));
        ghi_nhat_ky_qt(
            state,
            "canh_bao",
            &format!("Khôi phục thất bại (ap_dung): {}", err.thong_diep),
            them,
        );
        return Err(err);
    }

    let Some((khoa_luot, dau_can)) = luot_can else {
        return Err(loi_khong_hop_le_chung());
    };
    if !con_dung_dau(&dau_can, &kh.dau_trang_thai, &kh.ghi) {
        return Err(LoiApi::new(
            409_u16,
            "Cấu hình trên máy đã đổi sau lúc kiểm tra, hãy kiểm tra lại",
            Some("conflict_error"),
            Some("cau_hinh_da_doi"),
        ));
    }
    let state_bg = state.clone();
    let ghi = kh.ghi;
    let ghi_clone = ghi.clone();
    let khoa_luot_bg = khoa_luot.clone();
    let kq_ap_dung = tokio::task::spawn_blocking(move || {
        let kq = ap_dung_va_kiem_chung_khoi_phuc(&state_bg, &ghi_clone, Some(&dau_can));
        // Xoá lượt ngay trong tác vụ nền: người gọi ngắt kết nối thì
        // lượt đã áp dụng xong cũng không còn dùng lại được.
        if matches!(kq, KetQuaApDungKhoiPhuc::ThanhCong(_)) {
            khoa_luot_kiem(&state_bg).remove(&khoa_luot_bg);
        }
        kq
    })
    .await
    .map_err(|_| loi_khong_hop_le_chung())?;

    let nk = match kq_ap_dung {
        KetQuaApDungKhoiPhuc::ThanhCong(nk) => nk,
        KetQuaApDungKhoiPhuc::LoiGhi(e) => return Err(e),
        KetQuaApDungKhoiPhuc::HoanTacSauKiemChung {
            ly_do,
            loi_hoan_tac: loi,
            ten_truoc,
        } => {
            ghi_nhat_ky_qt(
                state,
                "loi",
                &format!("Khôi phục bị hoàn tác: {ly_do}"),
                BTreeMap::new(),
            );
            return Err(loi_hoan_tac(
                &format!("kiểm chứng sau ghi không đạt: {ly_do}"),
                &loi,
                &ten_truoc,
            ));
        }
    };

    khoa_luot_kiem(state).remove(&khoa_luot);
    let da_ap_dung: Vec<String> = ghi.keys().cloned().collect();
    // `ghi` có thể chứa bí mật giữ lại từ máy hiện tại; chỉ `khac_biet`
    // (dựng từ `sach`) mới phản ánh bí mật thật có trong bản sao lưu.
    let co_bm = kh.khac_biet.contains_key("bi_mat");
    let mut them = BTreeMap::new();
    them.insert("so_tep".to_string(), json!(da_ap_dung.len()));
    them.insert(
        "bi_mat".to_string(),
        Value::String(if co_bm {
            "có trong bản sao lưu".to_string()
        } else {
            "không có trong bản sao lưu".to_string()
        }),
    );
    them.insert(
        "ban_truoc".to_string(),
        Value::String(nk.ten_truoc.clone()),
    );
    ghi_nhat_ky_qt(
        state,
        "thong_tin",
        "Khôi phục cấu hình thành công (chế độ áp dụng)",
        them,
    );

    Ok(json_no_store(json!({
        "ok": true,
        "da_ap_dung": da_ap_dung,
        "da_bo": kh.bo,
        "giu_lai": kh.giu_lai,
        "bi_mat": if co_bm {
            "đã khôi phục"
        } else {
            "không có trong bản sao lưu"
        },
        "nap_lai": {},
        "ban_truoc": {
            "thu_muc": nk.ten_truoc,
            "so_ban_giu": nk.so_ban,
            "toi_da": TOI_DA_BAN_TRUOC,
        },
    })))
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::fs;
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::sync::{Mutex, mpsc};
    use std::thread;
    use std::time::{Duration, Instant};

    use serde_json::{Value, json};

    use super::{KetQuaApDungKhoiPhuc, ap_dung_va_kiem_chung_khoi_phuc};
    use crate::AppState;
    use crate::cau_hinh::CauHinh;
    use crate::kho::doc_khoa_khach_chi_doc;
    use crate::thoi_gian::{ghi_iso_utc_secs, unix_now_secs};

    const KHOA_CHINH_HEX: &str =
        "000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f";

    fn goc_kho() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../..")
            .canonicalize()
            .unwrap()
    }

    struct ThuMucTam(PathBuf);

    static KHOA_TM: Mutex<()> = Mutex::new(());

    impl ThuMucTam {
        fn tao() -> Self {
            let _g = KHOA_TM.lock().unwrap_or_else(|e| e.into_inner());
            static DEM: AtomicU64 = AtomicU64::new(0_u64);
            let so = DEM.fetch_add(1_u64, Ordering::Relaxed);
            let p = goc_kho()
                .join(".pytest-tmp-rust-sao-luu-khoa-ghi")
                .join(format!("{}-{so}", std::process::id()));
            fs::create_dir_all(&p).unwrap();
            Self(p)
        }
    }

    impl Drop for ThuMucTam {
        fn drop(&mut self) {
            let _g = KHOA_TM.lock().unwrap_or_else(|e| e.into_inner());
            let _ = fs::remove_dir_all(&self.0);
            let _ = fs::remove_dir(goc_kho().join(".pytest-tmp-rust-sao-luu-khoa-ghi"));
        }
    }

    #[test]
    fn khoi_phuc_dung_chung_khoa_ghi_va_chan_ghi_de_dung_cuoi_cu() {
        use crate::quan_tri::sao_luu::dau_trang_thai_hien_tai;

        let tm = ThuMucTam::tao();
        let cau_hinh = CauHinh::tu_tra_cuu(|ten| match ten {
            "WEB2API_DATA" => Some(tm.0.to_string_lossy().into_owned()),
            "WEB2API_KHOA_CHINH" => Some(KHOA_CHINH_HEX.to_owned()),
            _ => None,
        });
        let state = AppState::moi(cau_hinh).unwrap();
        let now = unix_now_secs();
        let tao_luc = ghi_iso_utc_secs(now);
        let bam_a = "a".repeat(64_usize);
        let bam_b = "b".repeat(64_usize);

        let ban_dau = json!({
            "khoa": [
                {
                    "id": "kk_a",
                    "nhan": "Khoa A",
                    "bat": true,
                    "pham_vi": ["mcp"],
                    "tao_luc": tao_luc,
                    "dung_cuoi": Value::Null,
                    "so_luot": 2_u64,
                    "bam": bam_a,
                },
                {
                    "id": "kk_b",
                    "nhan": "Khoa B",
                    "bat": true,
                    "pham_vi": ["chat"],
                    "tao_luc": tao_luc,
                    "dung_cuoi": Value::Null,
                    "so_luot": 5_u64,
                    "bam": bam_b,
                }
            ]
        });
        fs::write(
            tm.0.join("khoa_khach.json"),
            serde_json::to_vec_pretty(&ban_dau).unwrap(),
        )
        .unwrap();

        let khoi_phuc = json!({
            "khoa": [
                {
                    "id": "kk_b",
                    "nhan": "Khoa B khoi phuc",
                    "bat": true,
                    "pham_vi": ["mcp"],
                    "tao_luc": tao_luc,
                    "dung_cuoi": Value::Null,
                    "so_luot": 0_u64,
                    "bam": bam_b,
                }
            ]
        });
        let mut ghi = BTreeMap::new();
        ghi.insert("khoa_khach.json".to_owned(), khoi_phuc);

        let the_he_truoc = state.xac_thuc_web.the_he_khoa_khach();
        let _ = state.cong_mcp.ghi_nhan_hoac_lay_dot_ghi_dung_cuoi(
            "kk_a",
            Instant::now(),
            now,
            Duration::from_secs(60_u64),
        );
        assert_eq!(state.cong_mcp.so_khoa_dung_cuoi_cho(), 1_usize);

        let dau = dau_trang_thai_hien_tai(&state.cau_hinh.data_dir, &ghi);
        let ghi_guard = state.xac_thuc_web.khoa_ghi();
        let (tx_xong, rx_xong) = mpsc::channel::<KetQuaApDungKhoiPhuc>();
        let state_thread = state.clone();
        let ghi_thread = ghi.clone();
        let luong = thread::spawn(move || {
            let kq =
                ap_dung_va_kiem_chung_khoi_phuc(&state_thread, &ghi_thread, Some(&dau));
            let _ = tx_xong.send(kq);
        });

        assert!(matches!(
            rx_xong.recv_timeout(Duration::from_millis(120_u64)),
            Err(mpsc::RecvTimeoutError::Timeout)
        ));
        let ds_giua = doc_khoa_khach_chi_doc(&state.cau_hinh.data_dir).unwrap();
        assert_eq!(ds_giua.len(), 2_usize);
        assert!(ds_giua.iter().any(|k| k.id == "kk_a"));

        drop(ghi_guard);
        let kq = rx_xong.recv_timeout(Duration::from_secs(5_u64)).unwrap();
        luong.join().unwrap();
        assert!(matches!(kq, KetQuaApDungKhoiPhuc::ThanhCong(_)));

        assert!(state.xac_thuc_web.the_he_khoa_khach() > the_he_truoc);
        assert_eq!(state.cong_mcp.so_khoa_dung_cuoi_cho(), 0_usize);

        assert!(!crate::api_khoa_phien::ghi_nhan_su_dung_khoa_khach(
            &state,
            "kk_a",
            3_u64,
            now.saturating_add(10_i64),
            the_he_truoc,
        ));
        let ds_sau = doc_khoa_khach_chi_doc(&state.cau_hinh.data_dir).unwrap();
        assert_eq!(ds_sau.len(), 1_usize);
        assert_eq!(ds_sau[0].id, "kk_b");
        assert_eq!(ds_sau[0].pham_vi, vec!["mcp".to_owned()]);
        assert_eq!(ds_sau[0].so_luot, 0_u64);

        let the_he_moi = state.xac_thuc_web.the_he_khoa_khach();
        assert!(crate::api_khoa_phien::ghi_nhan_su_dung_khoa_khach(
            &state,
            "kk_b",
            1_u64,
            now.saturating_add(20_i64),
            the_he_moi,
        ));
        let ds_cuoi = doc_khoa_khach_chi_doc(&state.cau_hinh.data_dir).unwrap();
        assert_eq!(ds_cuoi.len(), 1_usize);
        assert_eq!(ds_cuoi[0].id, "kk_b");
        assert_eq!(ds_cuoi[0].so_luot, 1_u64);
    }
}
