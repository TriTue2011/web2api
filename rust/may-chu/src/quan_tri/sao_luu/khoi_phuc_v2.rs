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
    la_duong_rel_chuan, la_tep_sqlite, ly_do_bo_qua,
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

/// Xoá thư mục chờ dở không có dấu sẵn sàng (kể cả `.khoi-phuc-moi-*`):
/// bản rõ `bi_mat` không nằm lại.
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
    dang_lui: bool,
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
        "dang_lui": kh.dang_lui,
        "tep": tep,
    });
    ghi_fsync(
        &cho.join(TEP_NHAT_KY),
        &serde_json::to_vec_pretty(&v).unwrap_or_default(),
    )
}

/// fsync `p` và mọi thư mục cha của nó lên tới `goc` (kể cả `goc`).
fn dong_bo_to_tien(p: &Path, goc: &Path) {
    let mut hien = Some(p);
    while let Some(tm) = hien {
        dong_bo_thu_muc(tm);
        if tm == goc {
            break;
        }
        hien = tm.parent();
    }
}

fn doi_ten_tu(goc: &Path, nguon: &Path, dich: &Path) -> io::Result<()> {
    if let Some(cha) = dich.parent() {
        tao_thu_muc_rieng(cha)?;
        // Cây vừa tạo phải bền cả các cha, không chỉ thư mục cuối.
        dong_bo_to_tien(cha, goc);
    }
    fs::rename(nguon, dich)?;
    if let Some(cha) = dich.parent() {
        dong_bo_to_tien(cha, goc);
    }
    if let Some(cha) = nguon.parent() {
        dong_bo_to_tien(cha, goc);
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
        let la_sqlite = la_tep_sqlite(&data_dir.join(rel))
            || la_tep_sqlite(&goc_cho_du_lieu.join(rel))
            || la_tep_sqlite(&data_dir.join(&kh.ten_truoc).join(rel));
        let cac_duoi: &[&str] = if la_sqlite { &["", "-wal", "-shm"] } else { &[""] };
        for duoi in cac_duoi.iter().copied() {
            let rel_du = format!("{rel}{duoi}");
            let dich = data_dir.join(&rel_du);
            let ban_cu = data_dir.join(&kh.ten_truoc).join(&rel_du);
            let cho = goc_cho_du_lieu.join(&rel_du);
            if co_muc(&ban_cu) {
                if co_muc(&dich) {
                    xoa_muc(&dich);
                }
                if let Err(e) = doi_ten_tu(data_dir, &ban_cu, &dich) {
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
    tep.retain(|rel| rel != "thong_tin.json");
    tep.sort();
    tep.dedup();
    let goc_cho_du_lieu = cho.join(&ma).join("du_lieu");

    // Nhật ký đã có thì dùng lại bản trước và dấu có-tệp-cũ của lượt đầu.
    let nhat_ky_cu = doc_json(&cho.join(TEP_NHAT_KY));
    let dang_lui_cu = nhat_ky_cu
        .as_ref()
        .and_then(|nk| nk.get("dang_lui"))
        .and_then(Value::as_bool)
        .unwrap_or(false);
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
    let mut kh = KeHoach {
        ma,
        tep,
        ten_truoc,
        co_truoc,
        dang_lui: dang_lui_cu,
    };

    let hop_le = !kh.ma.is_empty()
        && kh.ma.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        && kh.ten_truoc.starts_with(TIEN_TO_BAN_TRUOC)
        && goc_cho_du_lieu.is_dir()
        && kh.tep.iter().all(|rel| {
            la_duong_rel_chuan(rel)
                && (rel.starts_with("bi_mat/")
                    || ly_do_bo_qua(rel).is_none())
                && duong_an_toan_trong_goc(data_dir, rel).is_ok()
        });
    // Lùi hết; lùi chưa hết thì giữ nguyên lượt chờ/bản trước và trả
    // `Err` để `main` dừng, không mở kho nửa cũ nửa mới.
    let lui_va_ket = |kh: &mut KeHoach, ly_do: &str| -> io::Result<bool> {
        kh.dang_lui = true;
        ghi_nhat_ky(&cho, kh, 0_usize)?;
        let loi = lui_het(data_dir, kh, &goc_cho_du_lieu);
        if !loi.is_empty() {
            let msg = format!(
                "Khôi phục đời 2 thất bại ({ly_do}) và lùi chưa hết: {}. Giữ nguyên lượt chờ để lần khởi động sau lùi tiếp.",
                loi.join("; ")
            );
            ghi_loi(data_dir, &msg);
            return Err(io::Error::other(msg));
        }
        ghi_loi(
            data_dir,
            &format!("Khôi phục đời 2 thất bại ({ly_do}); đã lùi về dữ liệu cũ."),
        );
        xoa_muc(&cho);
        xoa_muc(&data_dir.join(&kh.ten_truoc));
        Ok(false)
    };
    if kh.dang_lui {
        // Lần trước lùi dở: lùi tiếp, không đi tới.
        return lui_va_ket(&mut kh, "lùi tiếp lượt trước");
    }
    if !hop_le {
        return lui_va_ket(&mut kh, "lượt chờ khôi phục không hợp lệ");
    }
    if let Err(e) = ghi_nhat_ky(&cho, &kh, 0_usize) {
        ghi_loi(data_dir, &format!("Không ghi được nhật ký khôi phục: {e}"));
        return Err(e);
    }
    if dung_sau_buoc == Some(0_usize) {
        return Ok(false);
    }

    let mut buoc = 0_usize;
    let mut loi_truoc: Option<String> = None;
    'vong: for rel in &kh.tep {
        // Cất tệp cũ rồi đưa tệp mới vào; -wal/-shm chỉ theo tệp SQLite.
        let la_sqlite = la_tep_sqlite(&data_dir.join(rel))
            || la_tep_sqlite(&goc_cho_du_lieu.join(rel));
        let cac_duoi: &[&str] = if la_sqlite { &["-wal", "-shm", ""] } else { &[""] };
        for duoi in cac_duoi.iter().copied() {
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
                    match doi_ten_tu(data_dir, &dich, &ban_cu) {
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
            match doi_ten_tu(data_dir, &cho_tep, &dich) {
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
        return lui_va_ket(&mut kh, &ly_do);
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
        fs::write(p.join("a.txt-wal"), "wal-la").unwrap();
        fs::write(p.join("kho.db"), b"SQLite format 3\0cu").unwrap();
        fs::write(p.join("kho.db-wal"), "wal-cu").unwrap();
        fs::write(p.join("sub/b.txt"), "cu-b").unwrap();
        fs::write(p.join("chi_tieu.json"), "{\"cu\":1}").unwrap();
        fs::write(p.join("bi_mat/khoa_van_tay"), "van-tay").unwrap();
        fs::write(p.join("bi_mat/mo-dun/x/y/z.log"), "log-cu").unwrap();
        let cho = p.join(".khoi-phuc-cho/ma1/du_lieu");
        fs::write(cho.join("a.txt"), "moi-a").unwrap();
        fs::write(cho.join("sub/b.txt"), "moi-b").unwrap();
        fs::write(cho.join("c.txt"), "moi-c").unwrap();
        fs::write(cho.join("kho.db"), b"SQLite format 3\0moi").unwrap();
        fs::write(cho.join("thong_tin.json"), "{}").unwrap();
        fs::write(
            p.join(".khoi-phuc-cho/SAN_SANG.json"),
            json!({"ma": "ma1", "tep": ["a.txt", "c.txt", "kho.db", "sub/b.txt", "thong_tin.json"]}).to_string(),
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
        assert_eq!(fs::read_to_string(p.join("a.txt-wal")).unwrap(), "wal-la", "-wal của tệp thường phải còn nguyên");
        assert!(!p.join("kho.db-wal").exists(), "-wal cũ của SQLite phải theo bản trước");
        assert_eq!(fs::read(p.join("kho.db")).unwrap(), b"SQLite format 3\0moi");
        assert!(!p.join("thong_tin.json").exists(), "thong_tin.json không vào data_dir");
        assert!(!p.join(".khoi-phuc-cho").exists());
    }

    #[test]
    fn trao_tung_tep_va_cat_ngang_moi_buoc_deu_di_tiep_duoc() {
        // 8 lần đổi tên: a, a vào; c vào; kho.db-wal, kho.db, kho.db vào; b, b vào.
        for dung in 0_usize..=8_usize {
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
    #[test]
    fn dang_lui_thi_lui_tiep_va_loi_lui_giu_luot_cho() {
        // Đã tráo dở rồi ghi dấu dang_lui: lần sau lùi về cũ.
        let p = canh();
        fs::create_dir_all(p.join(".truoc-khoi-phuc-thu")).unwrap();
        fs::rename(p.join("a.txt"), p.join(".truoc-khoi-phuc-thu/a.txt")).unwrap();
        fs::rename(
            p.join(".khoi-phuc-cho/ma1/du_lieu/a.txt"),
            p.join("a.txt"),
        )
        .unwrap();
        fs::write(
            p.join(".khoi-phuc-cho/nhat-ky-truoc.json"),
            json!({"ma": "ma1", "ten_truoc": ".truoc-khoi-phuc-thu", "buoc": 2,
                   "dang_lui": true,
                   "tep": [{"duong": "a.txt", "co_truoc": true}]}).to_string(),
        )
        .unwrap();
        fs::write(
            p.join(".khoi-phuc-cho/SAN_SANG.json"),
            json!({"ma": "ma1", "tep": ["a.txt"]}).to_string(),
        )
        .unwrap();
        assert!(!ap_dung_khoi_phuc_cho_voi_diem_dung(&p, None).unwrap());
        assert_eq!(fs::read_to_string(p.join("a.txt")).unwrap(), "cu-a");
        assert!(!p.join(".khoi-phuc-cho").exists());
        let _ = fs::remove_dir_all(&p);

        // Lùi không được (cha của đích là tệp): Err, giữ lượt chờ/bản trước.
        let p = canh();
        fs::remove_dir_all(p.join("sub")).unwrap();
        fs::write(p.join("sub"), "chan").unwrap();
        fs::create_dir_all(p.join(".truoc-khoi-phuc-thu/sub")).unwrap();
        fs::write(p.join(".truoc-khoi-phuc-thu/sub/b.txt"), "cu-b").unwrap();
        fs::write(
            p.join(".khoi-phuc-cho/nhat-ky-truoc.json"),
            json!({"ma": "ma1", "ten_truoc": ".truoc-khoi-phuc-thu", "buoc": 1,
                   "dang_lui": true,
                   "tep": [{"duong": "sub/b.txt", "co_truoc": true}]}).to_string(),
        )
        .unwrap();
        fs::write(
            p.join(".khoi-phuc-cho/SAN_SANG.json"),
            json!({"ma": "ma1", "tep": ["sub/b.txt"]}).to_string(),
        )
        .unwrap();
        assert!(ap_dung_khoi_phuc_cho(&p).is_err());
        assert!(p.join(".khoi-phuc-cho/SAN_SANG.json").is_file());
        assert!(p.join(".truoc-khoi-phuc-thu/sub/b.txt").is_file());
        let _ = fs::remove_dir_all(&p);
    }

    #[test]
    fn bi_mat_ma_hoa_lai_doc_duoc_o_duong_cuoi() {
        use crate::cau_hinh::CauHinh;
        use crate::kho::{giai_ma_tep_bi_mat, ma_hoa_tep_bi_mat};
        let p = canh();
        let cau_hinh = CauHinh::tu_tra_cuu(|ten| match ten {
            "WEB2API_DATA" => Some(p.to_string_lossy().into_owned()),
            "WEB2API_KHOA_CHINH" => Some(
                "000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f".to_string(),
            ),
            _ => None,
        });
        let ro = br#"{"khoa":"gia-tri-gia"}"#;
        // Mã hoá với AAD đường cuối cùng, ghi bản mã vào thư mục chờ.
        let ma = ma_hoa_tep_bi_mat(&p.join("bi_mat/x.json"), ro, &cau_hinh).unwrap();
        let cho_bi = p.join(".khoi-phuc-cho/ma1/du_lieu/bi_mat");
        fs::create_dir_all(&cho_bi).unwrap();
        fs::write(cho_bi.join("x.json"), &ma).unwrap();
        fs::write(
            p.join(".khoi-phuc-cho/SAN_SANG.json"),
            json!({"ma": "ma1", "tep": ["bi_mat/x.json"]}).to_string(),
        )
        .unwrap();
        ap_dung_khoi_phuc_cho(&p).unwrap();
        let raw = fs::read(p.join("bi_mat/x.json")).unwrap();
        let doc = giai_ma_tep_bi_mat(
            &p.join("bi_mat/x.json"),
            &raw,
            &cau_hinh,
            &crate::crypto::BoGiaiMaKhoaThat,
        )
        .unwrap();
        assert_eq!(doc, ro);
        let _ = fs::remove_dir_all(&p);
    }
}
