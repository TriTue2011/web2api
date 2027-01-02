//! Kho kỹ năng dạng SKILL.md. Nội dung chỉ là văn bản, không chạy mã hay tải mạng.
//! Sổ bật lưu băm lúc bật; nội dung khác băm thì coi như tắt.

use std::collections::BTreeMap;
use std::fs;
use std::io::{ErrorKind, Read};
use std::path::{Path as Duong, PathBuf};
use std::sync::Mutex;

use axum::Router;
use axum::extract::{Path, Request, State};
use axum::response::Response;
use axum::routing::{get, post};
use reqwest::Url;
use serde::Serialize;
use serde_json::{Value, json};

use crate::AppState;
use crate::crypto::sha256_hex;
use crate::kho::duong_an_toan_trong_goc;
use crate::loi::LoiApi;
use crate::quan_tri::tien_ich::{
    doc_than_json_mac_dinh, ghi_nguyen_tu_quyen, json_no_store, loi_no_store, tao_thu_muc_rieng,
};
use crate::xac_thuc_web::{can_quan_tri, ghi_nhat_ky};

const TRAN_BYTE: usize = 64 * 1024;
const TRAN_KY_NANG: usize = 200;
const SO_BAT: &str = "bat.json";
static KHOA_GHI: Mutex<()> = Mutex::new(());

type SoBat = BTreeMap<String, String>;

#[derive(Debug, Serialize)]
pub struct KyNang {
    pub ten: String,
    pub mo_ta: String,
    pub bat: bool,
    pub co: usize,
    pub sha256: String,
    #[serde(skip_serializing)]
    pub noi_dung: String,
}

fn loi_kho() -> LoiApi {
    LoiApi::new(503_u16, "Kho kỹ năng bị hỏng hoặc không truy cập được.", Some("server_error"), Some("kho_loi"))
}

fn sai(ma: u16, cau: &str) -> LoiApi {
    LoiApi::new(ma, cau.to_string(), Some("invalid_request_error"), Some("invalid_request"))
}

fn khong_co() -> LoiApi {
    LoiApi::new(404_u16, "Không có kỹ năng này.", Some("invalid_request_error"), Some("ky_nang_khong_co"))
}

fn ten_hop_le(ten: &str) -> bool {
    (1..=64).contains(&ten.len())
        && ten.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

fn kiem_ten(ten: &str) -> Result<(), LoiApi> {
    kiem_ten_cho(ten, false)
}

/// Kỹ năng «tu-lien-ket» lưu từ trước khi có đường xem trước vẫn xem, sửa, xoá được; chỉ cấm tạo mới.
fn kiem_ten_cho(ten: &str, cho_phep_cu: bool) -> Result<(), LoiApi> {
    if ten == "tu-lien-ket" && !cho_phep_cu {
        return Err(sai(400, "Tên «tu-lien-ket» đã dành cho đường xem trước kỹ năng."));
    }
    if !ten_hop_le(ten) {
        return Err(sai(400, "Tên kỹ năng dài 1–64 ký tự, chỉ gồm chữ thường a–z, số và dấu gạch ngang."));
    }
    Ok(())
}

struct ThuMuc {
    p: PathBuf,
    #[cfg(any(target_os = "linux", target_os = "android", target_os = "macos"))]
    _tep: fs::File,
}

/// Giữ thư mục đã mở để đổi tên hoặc thay liên kết không đổi đích thao tác.
fn mo_thu_muc(p: &Duong, tao: bool) -> Result<Option<ThuMuc>, LoiApi> {
    if tao {
        match fs::symlink_metadata(p) {
            Ok(m) if !m.is_dir() => return Err(loi_kho()),
            Ok(_) => {}
            Err(e) if e.kind() == ErrorKind::NotFound => {
                tao_thu_muc_rieng(p).map_err(|_| loi_kho())?;
            }
            Err(_) => return Err(loi_kho()),
        }
    }
    #[cfg(any(target_os = "linux", target_os = "android", target_os = "macos"))]
    {
        let tep = match tuy_chon_doc().open(p) {
            Ok(tep) => tep,
            Err(e) if !tao && e.kind() == ErrorKind::NotFound => return Ok(None),
            Err(_) => return Err(loi_kho()),
        };
        let m = tep.metadata().map_err(|_| loi_kho())?;
        if !m.is_dir() {
            return Err(loi_kho());
        }
        #[cfg(any(target_os = "linux", target_os = "android"))]
        let p = {
            use std::os::fd::AsRawFd;
            PathBuf::from(format!("/proc/self/fd/{}", tep.as_raw_fd()))
        };
        #[cfg(target_os = "macos")]
        let p = {
            use std::os::unix::fs::MetadataExt;

            // Tra theo định danh thư mục đã mở, không tra lại tên cũ.
            let p = PathBuf::from(format!("/.vol/{}/{}", m.dev(), m.ino()));
            let dich = fs::symlink_metadata(&p).map_err(|_| loi_kho())?;
            if !dich.is_dir() || dich.dev() != m.dev() || dich.ino() != m.ino() {
                return Err(loi_kho());
            }
            p
        };
        Ok(Some(ThuMuc { p, _tep: tep }))
    }
    #[cfg(not(any(target_os = "linux", target_os = "android", target_os = "macos")))]
    {
        match fs::symlink_metadata(p) {
            Ok(m) if m.is_dir() => Ok(Some(ThuMuc { p: p.to_path_buf() })),
            Err(e) if !tao && e.kind() == ErrorKind::NotFound => Ok(None),
            _ => Err(loi_kho()),
        }
    }
}

fn duong(goc: &Duong, rel: &str, tao: bool) -> Result<Option<ThuMuc>, LoiApi> {
    duong_an_toan_trong_goc(goc, rel).map_err(|_| loi_kho())?;
    let Some(mut muc) = mo_thu_muc(goc, false)? else {
        return Ok(None);
    };
    for doan in Duong::new(rel).components() {
        let Some(con) = mo_thu_muc(&muc.p.join(doan), tao)? else {
            return Ok(None);
        };
        muc = con;
    }
    Ok(Some(muc))
}

fn muc_ky_nang(goc: &Duong, ten: &str, tao: bool) -> Result<Option<ThuMuc>, LoiApi> {
    muc_ky_nang_cho(goc, ten, tao, false)
}

fn muc_ky_nang_cho(goc: &Duong, ten: &str, tao: bool, cho_phep_cu: bool) -> Result<Option<ThuMuc>, LoiApi> {
    kiem_ten_cho(ten, cho_phep_cu)?;
    duong(goc, &format!("ky_nang/{ten}"), tao)
}

/// Kỹ năng đang tắt vẫn được phép khai trong combo.
pub(crate) fn ton_tai_trong_kho(goc: &Duong, ten: &str) -> bool {
    use std::io::Read as _;

    if !ten_hop_le(ten) {
        return false;
    }
    let Ok(p) = crate::kho::duong_an_toan_trong_goc(goc, &format!("ky_nang/{ten}/SKILL.md")) else {
        return false;
    };
    if !p.is_file() {
        return false;
    }
    let mut mo = std::fs::OpenOptions::new();
    mo.read(true);
    #[cfg(all(target_os = "linux", any(target_arch = "x86_64", target_arch = "x86", target_arch = "aarch64", target_arch = "arm", target_arch = "riscv64")))]
    {
        use std::os::unix::fs::OpenOptionsExt;
        // O_NONBLOCK | O_NOFOLLOW: không chờ FIFO hoặc mở liên kết vừa bị tráo.
        mo.custom_flags(0o4000 | 0o400000);
    }
    let Ok(tep) = mo.open(&p) else {
        return false;
    };
    if !tep.metadata().is_ok_and(|m| m.is_file()) {
        return false;
    }
    let mut chu = String::new();
    tep.take(TRAN_BYTE as u64 + 1).read_to_string(&mut chu).is_ok()
        && phan_tich_cho(ten, &chu, true).is_ok()
}

#[cfg(test)]
mod thu_mo_ta_tiep {
    use super::*;

    #[test]
    fn chu_thich_thut_dau_khong_noi_vao_ten() {
        let tep = "---\nname: thu-1\n  # Nguồn: kho mẫu\ndescription: Mô tả mẫu\n---\nNội dung mẫu.\n";
        assert_eq!(phan_tich("thu-1", tep).expect("mô tả"), "Mô tả mẫu");
    }

    #[test]
    fn mo_ta_tiep_khong_can_dau_khoi() {
        for mo_ta in [
            "Câu đầu\n  câu tiếp",
            "\n  Câu đầu\n  câu tiếp",
            "\"Câu đầu\n  câu tiếp\"",
            ">-\n  Câu đầu\n  câu tiếp",
        ] {
            let tep = format!(
                "---\nname: thu-1\ndescription: {mo_ta}\nmetadata:\n  name: ten-con\nallowed-tools:\n- doc\n- ghi\n---\nNội dung mẫu.\n"
            );
            assert_eq!(phan_tich("thu-1", &tep).expect("mô tả"), "Câu đầu câu tiếp");
        }
    }
}

fn phan_tich(ten: &str, noi_dung: &str) -> Result<String, LoiApi> {
    phan_tich_cho(ten, noi_dung, false)
}

fn phan_tich_cho(ten: &str, noi_dung: &str, cho_phep_cu: bool) -> Result<String, LoiApi> {
    let (ten_tep, mo_ta) = phan_tich_tep_cho(noi_dung, cho_phep_cu)?;
    if ten_tep != ten {
        return Err(sai(400, "Trường «name» phải trùng tên thư mục kỹ năng."));
    }
    Ok(mo_ta)
}

fn phan_tich_tep(noi_dung: &str) -> Result<(String, String), LoiApi> {
    phan_tich_tep_cho(noi_dung, false)
}

fn phan_tich_tep_cho(noi_dung: &str, cho_phep_cu: bool) -> Result<(String, String), LoiApi> {
    if noi_dung.len() > TRAN_BYTE {
        return Err(sai(413, "Mỗi kỹ năng tối đa 64 KB."));
    }
    let mut dong = noi_dung.lines();
    if dong.next() != Some("---") {
        return Err(sai(400, "Dòng đầu tiên của SKILL.md phải là «---»."));
    }
    let la_chu_thich = |d: &str| d.trim_start().starts_with('#');
    let mut dong = dong.peekable();
    let mut dau = BTreeMap::new();
    loop {
        let Some(d) = dong.next() else {
            return Err(sai(400, "Thiếu dòng «---» kết thúc phần đầu."));
        };
        if d == "---" {
            break;
        }
        if d.trim().is_empty() || la_chu_thich(d) {
            continue;
        }
        if d.starts_with(char::is_whitespace) || d.starts_with("- ") {
            return Err(sai(400, "Dòng tiếp phải có khoá đứng trước."));
        }
        let Some((k, v)) = d.split_once(':') else {
            return Err(sai(400, "Phần đầu phải gồm các dòng «khoá: giá trị»."));
        };
        let k = k.trim();
        if k.is_empty() || dau.contains_key(k) {
            return Err(sai(400, "Khoá phần đầu bị trống hoặc trùng."));
        }
        let v = v.trim();
        let lay = matches!(k, "name" | "description");
        let khoi = lay && matches!(v, ">" | ">-" | ">+" | "|" | "|-" | "|+");
        let mut gia_tri = if khoi { String::new() } else { v.to_string() };
        let nhieu_dong = lay;
        // Khoá con và phần tử danh sách thuộc khoá gốc ngay trước đó.
        while let Some(tiep) = dong.next_if(|s| {
            s.trim().is_empty() || s.starts_with(char::is_whitespace) || s.starts_with("- ")
        }) {
            // Trong khối «|», «>» thì dòng bắt đầu bằng «#» là nội dung, chỗ khác là chú thích.
            if !khoi && la_chu_thich(tiep) {
                continue;
            }
            let tiep = tiep.trim();
            if nhieu_dong && !tiep.is_empty() {
                if !gia_tri.is_empty() {
                    gia_tri.push(' ');
                }
                gia_tri.push_str(tiep);
            }
        }
        if lay {
            for nhay in ['"', '\''] {
                if let Some(chu) = gia_tri.strip_prefix(nhay).and_then(|s| s.strip_suffix(nhay)) {
                    gia_tri = chu.to_string();
                    break;
                }
            }
        }
        dau.insert(k, gia_tri);
    }
    let ten = dau.remove("name")
        .ok_or_else(|| sai(400, "Phần đầu SKILL.md phải có trường «name»."))?;
    kiem_ten_cho(&ten, cho_phep_cu)?;
    let mo_ta = dau.remove("description").filter(|v| !v.trim().is_empty())
        .ok_or_else(|| sai(400, "Kỹ năng phải có «description» không trống."))?;
    // «allowed-tools» và các trường khác chỉ được giữ nguyên trong văn bản.
    Ok((ten, mo_ta))
}

#[cfg(test)]
mod thu_phan_dau {
    use super::phan_tich;

    #[test]
    fn mo_ta_nhieu_dong_va_khoa_con() {
        let noi_dung = [
            "---", "name: thu-1", "description: >-", "  Kiểm tra mã", "  # và trường hợp biên.", "", "metadata:", "  name: ten-con",
            "  description: Mô tả con", "allowed-tools:", "- doc", "- tim", "---", "Nội dung thử.",
        ].join("\n");
        assert_eq!(
            phan_tich("thu-1", &noi_dung).expect("phần đầu"),
            "Kiểm tra mã # và trường hợp biên."
        );
    }

    #[test]
    fn mo_ta_bo_mot_cap_nhay() {
        let noi_dung = "---\nname: 'thu-1'\ndescription: \"Kiểm tra: 'mẫu'\"\n---\nThử.";
        assert_eq!(
            phan_tich("thu-1", noi_dung).expect("phần đầu"),
            "Kiểm tra: 'mẫu'"
        );
    }

    #[test]
    fn cac_dau_nhieu_dong_deu_noi_bang_khoang_trang() {
        for dau in [">", ">-", ">+", "|", "|-", "|+"] {
            let noi_dung = format!(
                "---\nname: {dau}\n  thu-1\ndescription: {dau}\n  Dòng đầu\n\n  Dòng cuối\n---\nThử."
            );
            assert_eq!(
                phan_tich("thu-1", &noi_dung).expect("phần đầu"),
                "Dòng đầu Dòng cuối"
            );
        }
    }

    #[test]
    fn van_tu_choi_khoa_goc_trung_va_mo_ta_trong() {
        for dau in [
            "name: thu-1\nmetadata:\n  name: ten-con\nname: thu-1\ndescription: Mẫu",
            "name: thu-1\ndescription: >-\n  Mẫu\ndescription: Khác",
            "name: thu-1\ndescription: >-\n  ",
            "name: thu-1\ndescription: \"\"",
        ] {
            assert!(phan_tich("thu-1", &format!("---\n{dau}\n---\nThử.")).is_err());
        }
    }
}

fn tuy_chon_doc() -> fs::OpenOptions {
    let mut mo = fs::OpenOptions::new();
    mo.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;

        // O_NOFOLLOW | O_NONBLOCK: không theo liên kết hay chờ đầu ghi FIFO.
        #[cfg(all(any(target_os = "linux", target_os = "android"), not(any(target_arch = "arm", target_arch = "aarch64", target_arch = "powerpc", target_arch = "powerpc64", target_arch = "mips", target_arch = "mips64", target_arch = "sparc", target_arch = "sparc64"))))]
        mo.custom_flags(0o400000 | 0o4000);
        #[cfg(all(any(target_os = "linux", target_os = "android"), any(target_arch = "arm", target_arch = "aarch64", target_arch = "powerpc", target_arch = "powerpc64")))]
        mo.custom_flags(0o100000 | 0o4000);
        #[cfg(all(target_os = "linux", any(target_arch = "mips", target_arch = "mips64")))]
        mo.custom_flags(0o400000 | 0x80);
        #[cfg(all(target_os = "linux", any(target_arch = "sparc", target_arch = "sparc64")))]
        mo.custom_flags(0x20000 | 0x4000);
        #[cfg(any(target_vendor = "apple", target_os = "freebsd", target_os = "openbsd", target_os = "netbsd", target_os = "dragonfly"))]
        mo.custom_flags(0x100 | 0x4);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        // FILE_FLAG_OPEN_REPARSE_POINT: mở chính liên kết, không mở đích.
        mo.custom_flags(0x00200000);
    }
    mo
}

/// Chỉ đọc tệp thường, có trần cả khi tệp bị thay đổi ngoài kho.
fn doc_tep(p: &Duong, tran: usize) -> Result<Option<Vec<u8>>, LoiApi> {
    doc_tep_cho(p, tran, false)
}

fn doc_tep_cho(p: &Duong, tran: usize, bo_qua_hong: bool) -> Result<Option<Vec<u8>>, LoiApi> {
    let hong = || if bo_qua_hong { Ok(None) } else { Err(loi_kho()) };
    match fs::symlink_metadata(p) {
        Ok(m) if !m.is_file() || m.len() > tran as u64 => return hong(),
        Ok(_) => {}
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err(loi_kho()),
    }
    let tep = match tuy_chon_doc().open(p) {
        Ok(tep) => tep,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err(loi_kho()),
    };
    let m = tep.metadata().map_err(|_| loi_kho())?;
    if !m.is_file() || m.len() > tran as u64 {
        return hong();
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let hien_tai = fs::symlink_metadata(p).map_err(|_| loi_kho())?;
        if !hien_tai.is_file() || hien_tai.dev() != m.dev() || hien_tai.ino() != m.ino() {
            return Err(loi_kho());
        }
    }
    let mut b = Vec::new();
    tep.take(tran as u64 + 1)
        .read_to_end(&mut b)
        .map_err(|_| loi_kho())?;
    if b.len() > tran {
        return hong();
    }
    Ok(Some(b))
}

/// Băm theo luồng cả tệp hỏng hoặc quá cỡ, không nạp cả tệp vào bộ nhớ.
fn bam_tep(p: &Duong) -> Result<Option<String>, LoiApi> {
    use sha2::{Digest, Sha256};

    match fs::symlink_metadata(p) {
        Ok(m) if m.is_file() => {}
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        _ => return Err(loi_kho()),
    }
    let mut tep = match tuy_chon_doc().open(p) {
        Ok(tep) => tep,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err(loi_kho()),
    };
    let m = tep.metadata().map_err(|_| loi_kho())?;
    if !m.is_file() {
        return Err(loi_kho());
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let hien_tai = fs::symlink_metadata(p).map_err(|_| loi_kho())?;
        if !hien_tai.is_file() || hien_tai.dev() != m.dev() || hien_tai.ino() != m.ino() {
            return Err(loi_kho());
        }
    }
    let mut bam = Sha256::new();
    let mut dem = [0_u8; 8192];
    loop {
        let n = tep.read(&mut dem).map_err(|_| loi_kho())?;
        if n == 0 {
            break;
        }
        bam.update(&dem[..n]);
    }
    Ok(Some(format!("{:x}", bam.finalize())))
}

fn doc_so(goc: &Duong) -> Result<SoBat, LoiApi> {
    let Some(kho) = duong(goc, "ky_nang", false)? else {
        return Ok(SoBat::new());
    };
    let Some(b) = doc_tep(&kho.p.join(SO_BAT), TRAN_BYTE)? else {
        return Ok(SoBat::new());
    };
    let mut so: SoBat = serde_json::from_slice(&b).map_err(|_| loi_kho())?;
    if so.keys().any(|ten| !ten_hop_le(ten)) {
        return Err(loi_kho());
    }
    // Sổ cũ có thể thừa mục của kỹ năng đã bị xoá ngoài kho.
    if so.len() > TRAN_KY_NANG {
        let ten = cac_ten(goc)?;
        so.retain(|k, _| ten.binary_search(k).is_ok());
    }
    Ok(so)
}

fn chuan_bi_so(goc: &Duong, so: &SoBat) -> Result<(ThuMuc, PathBuf), LoiApi> {
    if so.len() > TRAN_KY_NANG {
        return Err(loi_kho());
    }
    let b = serde_json::to_vec_pretty(so).map_err(|_| loi_kho())?;
    if b.len() > TRAN_BYTE {
        return Err(loi_kho());
    }
    let kho = duong(goc, "ky_nang", false)?.ok_or_else(loi_kho)?;
    let p = kho.p.join(SO_BAT);
    match fs::symlink_metadata(&p) {
        Ok(m) if m.is_file() => {}
        Err(e) if e.kind() == ErrorKind::NotFound => {}
        _ => return Err(loi_kho()),
    }
    let tam = kho.p.join(format!(".w2a-{}", crate::kho_web::sinh_token()));
    ghi_nguyen_tu_quyen(&tam, &b, 0o600).map_err(|_| loi_kho())?;
    Ok((kho, tam))
}

#[cfg(test)]
std::thread_local! {
    static THU_LOI_CONG_BO: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Chuẩn bị sổ trước, chỉ công bố sau khi đổi tệp để không tắt nhầm bản cũ.
fn doi_tep(
    goc: &Duong,
    so: &mut SoBat,
    ten: &str,
    bam: Option<&str>,
    bam_moi: Option<&str>,
    doi: impl FnOnce() -> Result<(), LoiApi>,
    hoan: impl FnOnce(),
) -> Result<(), LoiApi> {
    if so.get(ten).map(String::as_str) == bam {
        return doi();
    }
    let cu = so.remove(ten);
    if let Some(bam) = bam {
        so.insert(ten.to_string(), bam.to_string());
    }
    let (kho, tam) = chuan_bi_so(goc, so)?;
    let p = kho.p.join(SO_BAT);
    let cong_bo = || {
        #[cfg(test)]
        if THU_LOI_CONG_BO.with(|thu| thu.replace(false)) {
            fs::remove_file(&tam).map_err(|_| loi_kho())?;
        }
        fs::rename(&tam, &p).map_err(|_| {
            let _ = fs::remove_file(&tam);
            loi_kho()
        })
    };
    // Băm còn sót trùng bản sắp ghi: phải bỏ trước để không tự bật lại.
    if bam.is_none() && bam_moi.is_some() && cu.as_deref() == bam_moi {
        cong_bo()?;
        if let Err(e) = doi() {
            if let Some(cu) = cu {
                so.insert(ten.to_string(), cu);
            }
            let (kho, tam) = chuan_bi_so(goc, so)?;
            fs::rename(&tam, kho.p.join(SO_BAT)).map_err(|_| {
                let _ = fs::remove_file(&tam);
                loi_kho()
            })?;
            return Err(e);
        }
        return Ok(());
    }
    if let Err(e) = doi() {
        let _ = fs::remove_file(&tam);
        return Err(e);
    }
    // Công bố sổ hỏng sau khi đã đổi tệp: hoàn tác tệp (xoá thì khôi phục bản sao lưu) thay vì mất nội dung.
    cong_bo().inspect_err(|_| hoan())
}

fn doc(goc: &Duong, ten: &str, so: &SoBat) -> Result<Option<KyNang>, LoiApi> {
    doc_cho(goc, ten, so, false)
}

fn doc_cho(goc: &Duong, ten: &str, so: &SoBat, bo_qua_hong: bool) -> Result<Option<KyNang>, LoiApi> {
    let Some(muc) = muc_ky_nang_cho(goc, ten, false, true)? else {
        return Ok(None);
    };
    let Some(b) = doc_tep_cho(&muc.p.join("SKILL.md"), TRAN_BYTE, bo_qua_hong)? else {
        return Ok(None);
    };
    let sha256 = sha256_hex(&b);
    let Ok(noi_dung) = String::from_utf8(b) else {
        return if bo_qua_hong { Ok(None) } else { Err(loi_kho()) };
    };
    let Ok(mo_ta) = phan_tich_cho(ten, &noi_dung, true) else {
        return if bo_qua_hong { Ok(None) } else { Err(loi_kho()) };
    };
    Ok(Some(KyNang {
        ten: ten.to_string(),
        mo_ta,
        bat: so.get(ten) == Some(&sha256),
        co: noi_dung.len(),
        sha256,
        noi_dung,
    }))
}

fn cac_ten(goc: &Duong) -> Result<Vec<String>, LoiApi> {
    let Some(thu_muc) = duong(goc, "ky_nang", false)? else {
        return Ok(Vec::new());
    };
    let ds = match fs::read_dir(&thu_muc.p) {
        Ok(ds) => ds,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
        Err(_) => return Err(loi_kho()),
    };
    let mut ra = Vec::new();
    for muc in ds {
        let muc = muc.map_err(|_| loi_kho())?;
        let Ok(ten) = muc.file_name().into_string() else {
            continue;
        };
        if !ten_hop_le(&ten) || !muc.file_type().map_err(|_| loi_kho())?.is_dir() {
            continue;
        }
        let Some(con) = mo_thu_muc(&muc.path(), false)? else {
            continue;
        };
        match fs::symlink_metadata(con.p.join("SKILL.md")) {
            Ok(m) if m.is_file() => ra.push(ten),
            Ok(_) => continue,
            Err(e) if e.kind() == ErrorKind::NotFound => continue,
            Err(_) => return Err(loi_kho()),
        }
        if ra.len() > TRAN_KY_NANG {
            return Err(loi_kho());
        }
    }
    ra.sort();
    Ok(ra)
}

type DanhSach = (Vec<KyNang>, Vec<String>, BTreeMap<String, String>);

fn danh_sach(goc: &Duong, chi_bat: bool) -> Result<DanhSach, LoiApi> {
    let so = doc_so(goc)?;
    let mut ra = Vec::new();
    let mut hong = Vec::new();
    let mut sha256_hong = BTreeMap::new();
    for ten in cac_ten(goc)? {
        if chi_bat && !so.contains_key(&ten) {
            continue;
        }
        match doc(goc, &ten, &so) {
            Ok(Some(k)) if !chi_bat || k.bat => ra.push(k),
            Err(_) if !chi_bat => {
                // Chỉ trả băm để quản trị sửa đúng phiên bản, không trả nội dung hỏng.
                if let Ok(Some(muc)) = muc_ky_nang_cho(goc, &ten, false, true)
                    && let Ok(Some(bam)) = bam_tep(&muc.p.join("SKILL.md"))
                {
                    sha256_hong.insert(ten.clone(), bam);
                }
                hong.push(ten);
            }
            _ => {}
        }
    }
    Ok((ra, hong, sha256_hong))
}

/// Các kỹ năng đang bật, theo thứ tự tên.
pub fn danh_sach_bat(data_dir: &Duong) -> Result<Vec<KyNang>, LoiApi> {
    let _g = KHOA_GHI.lock().map_err(|_| loi_kho())?;
    danh_sach(data_dir, true).map(|(ds, _, _)| ds)
}

/// Lấy trọn từng kỹ năng đang bật theo thứ tự yêu cầu, dừng trước kỹ năng vượt trần.
pub fn chon(
    data_dir: &Duong,
    cac_ten: &[impl AsRef<str>],
    tran_ky_tu: usize,
) -> Result<Vec<String>, LoiApi> {
    let _g = KHOA_GHI.lock().map_err(|_| loi_kho())?;
    let so = doc_so(data_dir)?;
    let mut con = tran_ky_tu;
    let mut ra = Vec::new();
    for ten in cac_ten {
        let ten = ten.as_ref();
        kiem_ten_cho(ten, true)?;
        if !so.contains_key(ten) {
            continue;
        }
        // Bỏ qua nội dung hỏng, không nuốt lỗi đọc kho.
        let Some(k) = doc_cho(data_dir, ten, &so, true)? else {
            continue;
        };
        if !k.bat {
            continue;
        }
        let co = k.noi_dung.chars().count();
        if co > con {
            break;
        }
        con -= co;
        ra.push(k.noi_dung);
    }
    Ok(ra)
}

fn tra(kq: Result<Value, LoiApi>) -> Response {
    match kq {
        Ok(v) => json_no_store(v),
        Err(e) => loi_no_store(e),
    }
}

async fn api_danh_sach(State(state): State<AppState>, req: Request) -> Response {
    tra(can_quan_tri(&state, &req).and_then(|()| {
        let _g = KHOA_GHI.lock().map_err(|_| loi_kho())?;
        let (ds, hong, sha256_hong) = danh_sach(&state.cau_hinh.data_dir, false)?;
        let mut v = json!({"ky_nang": ds});
        if !hong.is_empty() {
            v["hong"] = json!(hong);
            v["sha256_hong"] = json!(sha256_hong);
        }
        Ok(v)
    }))
}

async fn api_xem(State(state): State<AppState>, Path(ten): Path<String>, req: Request) -> Response {
    tra(can_quan_tri(&state, &req).and_then(|()| {
        kiem_ten_cho(&ten, true)?;
        let _g = KHOA_GHI.lock().map_err(|_| loi_kho())?;
        let goc = &state.cau_hinh.data_dir;
        match doc(goc, &ten, &doc_so(goc)?) {
            Ok(Some(k)) => {
                let mut v = json!(k);
                v["noi_dung"] = Value::String(k.noi_dung);
                Ok(v)
            }
            Ok(None) => Err(khong_co()),
            Err(e) => {
                // Tệp hỏng (quá cỡ, sai UTF-8, sai phần đầu) vẫn trả băm đúng các byte
                // trên đĩa kèm báo lỗi, để quản trị gửi lại băm đó khi PUT bản thay thế.
                // Không băm được (mất quyền đọc, không phải tệp thường) thì giữ lỗi kho.
                if let Ok(Some(muc)) = muc_ky_nang_cho(goc, &ten, false, true)
                    && let Ok(Some(bam)) = bam_tep(&muc.p.join("SKILL.md"))
                {
                    return Ok(json!({
                        "ten": ten,
                        "bat": false,
                        "hong": true,
                        "loi": "Tệp SKILL.md đang hỏng nên không đọc được nội dung.",
                        "sha256": bam,
                    }));
                }
                Err(e)
            }
        }
    }))
}

/// Chỉ đặt từ lớp của máy chủ thử, không nhận từ thân hay đầu yêu cầu.
#[derive(Clone, Copy)]
pub struct GocRawThu(pub std::net::SocketAddrV4);

fn duong_raw(lien_ket: &str) -> Result<String, LoiApi> {
    let loi = || sai(400, "Cần liên kết HTTPS tới SKILL.md hoặc thư mục kỹ năng trên GitHub.");
    let u = Url::parse(lien_ket).map_err(|_| loi())?;
    if u.scheme() != "https" || u.port().is_some()
        || !u.username().is_empty() || u.password().is_some()
        || u.query().is_some() || u.fragment().is_some()
        || lien_ket.chars().any(|c| c.is_control() || c.is_whitespace() || c == '\\')
    {
        return Err(loi());
    }

    // Kiểm tra trước khi Url rút gọn các đoạn «.» và «..».
    let (_, sau) = lien_ket.split_once("://").ok_or_else(loi)?;
    let (may, duong) = sau.split_once('/').ok_or_else(loi)?;
    if may.is_empty() || may.contains('@') || may.ends_with(':') {
        return Err(loi());
    }
    for doan in duong.split('/') {
        let chu = doan.to_ascii_lowercase();
        // «%25» là dấu phần trăm thật trong tên thư mục, giữ nguyên để máy chủ giải mã một lần.
        if doan.is_empty() || matches!(chu.replace("%2e", ".").as_str(), "." | "..")
            || chu.contains("%2f") || chu.contains("%5c")
        {
            return Err(loi());
        }
    }

    let mut doan: Vec<_> = u.path_segments().ok_or_else(loi)?.collect();
    match u.host_str() {
        Some("github.com") if doan.len() >= 4 => {
            match doan.remove(2) {
                "blob" if doan.len() >= 4 && doan.last() == Some(&"SKILL.md") => {}
                "tree" => doan.push("SKILL.md"),
                _ => return Err(loi()),
            }
        }
        Some("raw.githubusercontent.com")
            if doan.len() >= 4 && doan.last() == Some(&"SKILL.md") => {}
        _ => return Err(loi()),
    }
    Ok(doan.join("/"))
}

fn loi_tai() -> LoiApi {
    LoiApi::new(502_u16, "Không tải được SKILL.md từ kho công khai.", Some("server_error"), Some("tai_ky_nang_loi"))
}

async fn tai_ky_nang(dich: &str, cho_phep_loopback: bool) -> Result<String, LoiApi> {
    use crate::module_rust::{CachGoi, PhamVi, khach_http};

    let cach = CachGoi {
        cho_phep_loopback,
        pham_vi: PhamVi::Internet,
        kiem_tls: true,
        het_gio: std::time::Duration::from_secs(15),
        tran_byte: TRAN_BYTE,
    };
    // Khách chung kiểm địa chỉ, ghim IP và không tự theo chuyển hướng.
    let (khach, u) = khach_http(cach, dich).await.map_err(|_| loi_tai())?;
    let mut tra = khach.get(u)
        .header(reqwest::header::ACCEPT_ENCODING, "identity")
        .send().await.map_err(|_| loi_tai())?;
    if tra.status() != reqwest::StatusCode::OK {
        return Err(loi_tai());
    }
    let qua_tran = || sai(413, "Mỗi kỹ năng tối đa 64 KB.");
    if tra.content_length().is_some_and(|n| n > TRAN_BYTE as u64) {
        return Err(qua_tran());
    }
    let mut b = Vec::new();
    while let Some(khuc) = tra.chunk().await.map_err(|_| loi_tai())? {
        if khuc.len() > TRAN_BYTE - b.len() {
            return Err(qua_tran());
        }
        b.extend_from_slice(&khuc);
    }
    String::from_utf8(b).map_err(|_| sai(400, "SKILL.md phải là văn bản UTF-8."))
}

async fn api_tu_lien_ket(State(state): State<AppState>, req: Request) -> Response {
    tra(tu_lien_ket(&state, req).await)
}

async fn tu_lien_ket(state: &AppState, req: Request) -> Result<Value, LoiApi> {
    can_quan_tri(state, &req)?;
    let goc_thu = req.extensions().get::<GocRawThu>().copied();
    let than = doc_than_json_mac_dinh(state, req).await?;
    let lien_ket = than.get("lien_ket").and_then(Value::as_str)
        .ok_or_else(|| sai(400, "Cần «lien_ket» là chuỗi."))?;
    let duong = duong_raw(lien_ket)?;
    let (dich, loopback) = match goc_thu {
        Some(GocRawThu(goc)) if state.cau_hinh.cho_phep_loopback
            && *goc.ip() == std::net::Ipv4Addr::LOCALHOST =>
        {
            (format!("http://{goc}/{duong}"), true)
        }
        Some(_) => return Err(loi_tai()),
        None => (format!("https://raw.githubusercontent.com/{duong}"), false),
    };
    let noi_dung = tokio::time::timeout(
        std::time::Duration::from_secs(15),
        tai_ky_nang(&dich, loopback),
    ).await.map_err(|_| loi_tai())??;
    let (ten, mo_ta) = phan_tich_tep(&noi_dung)?;
    Ok(json!({
        "ten": ten,
        "mo_ta": mo_ta,
        "noi_dung": noi_dung,
        "co": noi_dung.len(),
        "sha256": sha256_hex(noi_dung.as_bytes()),
        "lien_ket": lien_ket,
    }))
}

async fn api_dat(State(state): State<AppState>, Path(ten): Path<String>, req: Request) -> Response {
    tra(dat(&state, &ten, req).await)
}

async fn dat(state: &AppState, ten: &str, req: Request) -> Result<Value, LoiApi> {
    can_quan_tri(state, &req)?;
    let goc = &state.cau_hinh.data_dir;
    // Chỉ sửa được kỹ năng «tu-lien-ket» đã có từ trước, không tạo mới bằng tên này.
    let cu = ten == "tu-lien-ket"
        && fs::symlink_metadata(goc.join("ky_nang/tu-lien-ket/SKILL.md")).is_ok_and(|m| m.is_file());
    kiem_ten_cho(ten, cu)?;
    let than = doc_than_json_mac_dinh(state, req).await?;
    let noi_dung = than.get("noi_dung").and_then(Value::as_str)
        .ok_or_else(|| sai(400, "Cần «noi_dung» là chuỗi."))?;
    let bat = match than.get("bat") {
        None => None,
        Some(Value::Bool(b)) => Some(*b),
        Some(_) => return Err(sai(400, "Trường «bat» phải là đúng hoặc sai.")),
    };
    // Cập nhật phải kèm băm của phiên bản đã đọc để hai người sửa cùng lúc không ghi đè nhau.
    let sha256_cu = match than.get("sha256_cu") {
        None => None,
        Some(Value::String(s)) => Some(s.as_str()),
        Some(_) => return Err(sai(400, "Trường «sha256_cu» phải là chuỗi.")),
    };
    let mo_ta = phan_tich_cho(ten, noi_dung, cu)?;
    let sha256 = sha256_hex(noi_dung.as_bytes());
    let _g = KHOA_GHI.lock().map_err(|_| loi_kho())?;
    let mut so = doc_so(goc)?;
    let muc = muc_ky_nang_cho(goc, ten, false, cu)?;
    let bam_hien_tai = match &muc {
        Some(muc) => bam_tep(&muc.p.join("SKILL.md"))?,
        None => None,
    };
    let da_co = bam_hien_tai.is_some();
    let giong_cu = bam_hien_tai.as_ref() == Some(&sha256);
    // Kiểm lại dưới khoá ghi: kỹ năng cũ có thể vừa bị xoá trong lúc đọc thân yêu cầu,
    // khi đó không được tạo lại bằng tên đã dành riêng.
    if ten == "tu-lien-ket" && !da_co {
        return Err(sai(400, "Tên «tu-lien-ket» đã dành cho đường xem trước kỹ năng."));
    }
    // So băm dưới khoá ghi: phiên bản đã đổi hoặc đã bị xoá từ lúc đọc thì 409, không ghi đè bản mới hơn.
    let phien_ban_dung = if da_co {
        sha256_cu.is_some() && sha256_cu == bam_hien_tai.as_deref()
    } else {
        sha256_cu.is_none_or(str::is_empty)
    };
    if !phien_ban_dung {
        return Err(sai(409, "Kỹ năng đã đổi hoặc bị xoá từ lúc đọc. Tải lại bản mới nhất rồi sửa tiếp."));
    }
    let giu_bat = giong_cu && so.get(ten) == Some(&sha256);
    let bat = bat.map_or(giu_bat, |b| b);
    if !da_co || (bat && !so.contains_key(ten) && so.len() >= TRAN_KY_NANG) {
        let ds = cac_ten(goc)?;
        if !da_co && ds.len() >= TRAN_KY_NANG {
            return Err(sai(409, "Kho chứa tối đa 200 kỹ năng."));
        }
        // Giữ mục đang sửa để có thể trả lại băm cũ.
        so.retain(|k, _| k == ten || ds.binary_search(k).is_ok());
    }
    let muc = match muc {
        Some(muc) => muc,
        None => muc_ky_nang_cho(goc, ten, true, cu)?.ok_or_else(loi_kho)?,
    };
    let p = muc.p.join("SKILL.md");
    // Ghi đủ bản mới và chuẩn bị sổ trước khi thay bản cũ.
    let tam = muc.p.join(format!(".w2a-{}", crate::kho_web::sinh_token()));
    ghi_nguyen_tu_quyen(&tam, noi_dung.as_bytes(), 0o600).map_err(|_| loi_kho())?;
    let bam_moi = (!giong_cu).then_some(sha256.as_str());
    // Sao lưu bản cũ trước khi thay: ghi sổ hỏng ở bước công bố thì
    // hoàn tác đúng bản cũ, kỹ năng đang bật vẫn chạy như trước.
    let sao_luu = muc.p.join(format!(".w2a-cu-{}", crate::kho_web::sinh_token()));
    if da_co
        && fs::copy(&p, &sao_luu).is_err()
    {
        let _ = fs::remove_file(&tam);
        let _ = fs::remove_file(&sao_luu);
        return Err(loi_kho());
    }
    let (p_hoan, sao_hoan) = (p.clone(), sao_luu.clone());
    let kq = doi_tep(goc, &mut so, ten, bat.then_some(sha256.as_str()), bam_moi, || {
        fs::rename(&tam, &p).map_err(|_| loi_kho())
    }, move || {
        if da_co {
            let _ = fs::rename(&sao_hoan, &p_hoan);
        }
    });
    // Hoàn tác không được thì giữ bản sao lại để còn cứu.
    if kq.is_ok() || fs::read(&p).ok().is_some_and(|nay| fs::read(&sao_luu).is_ok_and(|cu| cu == nay)) {
        let _ = fs::remove_file(&sao_luu);
    }
    if let Err(e) = kq {
        let _ = fs::remove_file(&tam);
        return Err(e);
    }
    ghi_nhat_ky(state, "quan_tri", "thong_tin", "lưu kỹ năng", BTreeMap::new());
    Ok(json!({"ten": ten, "mo_ta": mo_ta, "bat": bat, "co": noi_dung.len(), "sha256": sha256}))
}

async fn api_xoa(State(state): State<AppState>, Path(ten): Path<String>, req: Request) -> Response {
    tra(can_quan_tri(&state, &req).and_then(|()| {
        kiem_ten_cho(&ten, true)?;
        let _g = KHOA_GHI.lock().map_err(|_| loi_kho())?;
        let goc = &state.cau_hinh.data_dir;
        let kho = duong(goc, "ky_nang", false)?.ok_or_else(khong_co)?;
        let cha = kho.p.join(&ten);
        let muc = mo_thu_muc(&cha, false)?.ok_or_else(khong_co)?;
        let p = muc.p.join("SKILL.md");
        match fs::symlink_metadata(&p) {
            Ok(m) if m.is_file() => {}
            Err(e) if e.kind() == ErrorKind::NotFound => return Err(khong_co()),
            _ => return Err(loi_kho()),
        }
        let mut so = doc_so(goc)?;
        // Đổi tên sang bản sao lưu trước; chỉ xoá hẳn sau khi sổ đã công bố xong.
        // Công bố sổ hỏng thì khôi phục SKILL.md từ bản sao lưu.
        let sao_luu = muc.p.join(format!(".w2a-xoa-{}", crate::kho_web::sinh_token()));
        let (p_doi, sao_doi) = (p.clone(), sao_luu.clone());
        let (p_hoan, sao_hoan) = (p.clone(), sao_luu.clone());
        doi_tep(goc, &mut so, &ten, None, None, move || {
            fs::rename(&p_doi, &sao_doi).map_err(|_| loi_kho())
        }, move || {
            let _ = fs::rename(&sao_hoan, &p_hoan);
        })?;
        let _ = fs::remove_file(&sao_luu);
        // Chỉ bỏ thư mục rỗng, không xoá các tệp khác do chủ nhà đặt vào.
        let _ = fs::remove_dir(cha);
        ghi_nhat_ky(&state, "quan_tri", "thong_tin", "xoá kỹ năng", BTreeMap::new());
        Ok(json!({"ok": true}))
    }))
}

pub fn tao_router() -> Router<AppState> {
    Router::new()
        .route("/api/ky-nang", get(api_danh_sach))
        // POST là xem trước từ liên kết; các phương thức còn lại thuộc kỹ năng cũ cùng tên nếu đã có.
        .route("/api/ky-nang/tu-lien-ket", post(api_tu_lien_ket)
            .get(|state: State<AppState>, req: Request| api_xem(state, Path("tu-lien-ket".to_string()), req))
            .put(|state: State<AppState>, req: Request| api_dat(state, Path("tu-lien-ket".to_string()), req))
            .delete(|state: State<AppState>, req: Request| api_xoa(state, Path("tu-lien-ket".to_string()), req)))
        .route("/api/ky-nang/{ten}", get(api_xem).put(api_dat).delete(api_xoa))
}

#[cfg(test)]
#[test]
fn chua_doi_tep_thi_ban_cu_van_bat() {
    let goc = std::env::temp_dir().join(format!("w2a-ky-nang-{}", crate::kho_web::sinh_token()));
    let muc = goc.join("ky_nang/thu");
    let tep = muc.join("SKILL.md");
    let cu = "---\nname: thu\ndescription: Thử\n---\nBản cũ";
    let moi = "---\nname: thu\ndescription: Thử\n---\nBản mới";
    let bam_cu = sha256_hex(cu.as_bytes());
    let bam_moi = sha256_hex(moi.as_bytes());
    fs::create_dir_all(&muc).unwrap();
    fs::write(&tep, cu).unwrap();
    let so = SoBat::from([("thu".to_string(), bam_cu)]);
    fs::write(goc.join("ky_nang/bat.json"), serde_json::to_vec(&so).unwrap()).unwrap();

    for (bam, dich) in [(None, None), (None, Some(bam_moi.as_str())), (Some(bam_moi.as_str()), Some(bam_moi.as_str()))] {
        let mut so = doc_so(&goc).unwrap();
        let kq = doi_tep(&goc, &mut so, "thu", bam, dich, || {
            // Đọc lại từ đĩa ngay trước khi thay hoặc xoá tệp.
            let dang_bat = danh_sach_bat(&goc).unwrap();
            assert_eq!(dang_bat.len(), 1);
            assert_eq!(dang_bat[0].noi_dung, cu);
            Err(loi_kho())
        }, || {});
        assert!(kq.is_err());
        assert_eq!(fs::read_to_string(&tep).unwrap(), cu);
        assert_eq!(danh_sach_bat(&goc).unwrap().len(), 1);
    }
    fs::remove_dir_all(goc).unwrap();
}

#[cfg(test)]
#[test]
fn cong_bo_so_hong_sau_khi_xoa_thi_khoi_phuc_tep() {
    let goc = std::env::temp_dir().join(format!("w2a-ky-nang-{}", crate::kho_web::sinh_token()));
    let muc = goc.join("ky_nang/thu");
    let tep = muc.join("SKILL.md");
    let sao_luu = muc.join(".w2a-xoa-thu");
    let cu = "---\nname: thu\ndescription: Thử\n---\nBản cũ";
    fs::create_dir_all(&muc).unwrap();
    fs::write(&tep, cu).unwrap();
    let mut so = SoBat::from([("thu".to_string(), sha256_hex(cu.as_bytes()))]);
    fs::write(goc.join("ky_nang/bat.json"), serde_json::to_vec(&so).unwrap()).unwrap();

    let (tep_doi, sao_doi, goc_doi) = (tep.clone(), sao_luu.clone(), goc.clone());
    let (tep_hoan, sao_hoan) = (tep.clone(), sao_luu.clone());
    let kq = doi_tep(&goc, &mut so, "thu", None, None, move || {
        fs::rename(&tep_doi, &sao_doi).map_err(|_| loi_kho())?;
        // Làm bước đổi tên sổ tạm thành bat.json hỏng sau khi tệp đã rời chỗ.
        fs::remove_file(goc_doi.join("ky_nang/bat.json")).map_err(|_| loi_kho())?;
        fs::create_dir(goc_doi.join("ky_nang/bat.json")).map_err(|_| loi_kho())
    }, move || {
        let _ = fs::rename(&sao_hoan, &tep_hoan);
    });
    assert!(kq.is_err());
    assert_eq!(fs::read_to_string(&tep).unwrap(), cu, "xoá hỏng ở bước sổ không được mất nội dung");
    assert!(!sao_luu.exists());
    fs::remove_dir_all(goc).unwrap();
}

#[cfg(test)]
#[tokio::test]
async fn delete_loi_cong_bo_so_van_giu_ky_nang_dang_bat() {
    use axum::body::Body;
    use axum::extract::ConnectInfo;
    use axum::http::{StatusCode, header};
    use std::net::{Ipv4Addr, SocketAddr};
    use tower::ServiceExt;

    let goc = std::env::temp_dir().join(format!("w2a-ky-nang-{}", crate::kho_web::sinh_token()));
    fs::create_dir_all(&goc).unwrap();
    let khoa = "khoa-quan-tri-gia-kiem-thu-xoa-0000000001";
    let cau_hinh = crate::cau_hinh::CauHinh::tu_tra_cuu(|ten| match ten {
        "WEB2API_DATA" => Some(goc.to_string_lossy().into_owned()),
        "WEB2API_ADMIN_KEY" => Some(khoa.to_string()),
        _ => None,
    });
    let app = crate::tao_router(AppState::moi(cau_hinh).unwrap());
    let goi = |pp: &str, than: Body| {
        let req = Request::builder()
            .method(pp)
            .uri("/api/ky-nang/thu")
            .header(header::HOST, "testserver")
            .header(header::CONTENT_TYPE, "application/json")
            .header(header::AUTHORIZATION, format!("Bearer {khoa}"))
            .extension(ConnectInfo(SocketAddr::from((Ipv4Addr::LOCALHOST, 12345))))
            .body(than).unwrap();
        app.clone().oneshot(req)
    };
    let cu = "---\nname: thu\ndescription: Thử\n---\nBản cũ";
    let than = json!({"noi_dung": cu, "bat": true});
    assert_eq!(goi("PUT", Body::from(than.to_string())).await.unwrap().status(), StatusCode::OK);
    let so = fs::read(goc.join("ky_nang/bat.json")).unwrap();

    THU_LOI_CONG_BO.with(|thu| thu.set(true));
    let resp = goi("DELETE", Body::empty()).await.unwrap();
    assert_eq!(resp.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert!(!THU_LOI_CONG_BO.with(std::cell::Cell::get));
    assert_eq!(fs::read(goc.join("ky_nang/bat.json")).unwrap(), so);
    assert_eq!(fs::read_to_string(goc.join("ky_nang/thu/SKILL.md")).unwrap(), cu);
    assert_eq!(chon(&goc, &["thu"], usize::MAX).unwrap(), vec![cu]);
    assert_eq!(fs::read_dir(goc.join("ky_nang/thu")).unwrap().count(), 1);
    assert_eq!(goi("DELETE", Body::empty()).await.unwrap().status(), StatusCode::OK);
    assert!(!goc.join("ky_nang/thu/SKILL.md").exists());
    fs::remove_dir_all(goc).unwrap();
}

#[cfg(test)]
#[tokio::test]
async fn put_loi_cong_bo_so_van_giu_ban_cu_dang_bat() {
    use axum::body::Body;
    use axum::extract::ConnectInfo;
    use axum::http::{StatusCode, header};
    use std::net::{Ipv4Addr, SocketAddr};
    use tower::ServiceExt;

    let goc = std::env::temp_dir().join(format!("w2a-ky-nang-{}", crate::kho_web::sinh_token()));
    fs::create_dir_all(&goc).unwrap();
    let khoa = "khoa-quan-tri-gia-kiem-thu-sua-0000000001";
    let cau_hinh = crate::cau_hinh::CauHinh::tu_tra_cuu(|ten| match ten {
        "WEB2API_DATA" => Some(goc.to_string_lossy().into_owned()),
        "WEB2API_ADMIN_KEY" => Some(khoa.to_string()),
        _ => None,
    });
    let app = crate::tao_router(AppState::moi(cau_hinh).unwrap());
    let goi = |than: Body| {
        let req = Request::builder()
            .method("PUT")
            .uri("/api/ky-nang/thu")
            .header(header::HOST, "testserver")
            .header(header::CONTENT_TYPE, "application/json")
            .header(header::AUTHORIZATION, format!("Bearer {khoa}"))
            .extension(ConnectInfo(SocketAddr::from((Ipv4Addr::LOCALHOST, 12345))))
            .body(than).unwrap();
        app.clone().oneshot(req)
    };
    let cu = "---\nname: thu\ndescription: Thử\n---\nBản cũ";
    let moi = "---\nname: thu\ndescription: Thử\n---\nBản mới";
    let than = json!({"noi_dung": cu, "bat": true});
    assert_eq!(goi(Body::from(than.to_string())).await.unwrap().status(), StatusCode::OK);
    let so = fs::read(goc.join("ky_nang/bat.json")).unwrap();
    let than_moi = json!({
        "noi_dung": moi,
        "bat": true,
        "sha256_cu": sha256_hex(cu.as_bytes()),
    });

    THU_LOI_CONG_BO.with(|thu| thu.set(true));
    let resp = goi(Body::from(than_moi.to_string())).await.unwrap();
    assert_eq!(resp.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(fs::read(goc.join("ky_nang/bat.json")).unwrap(), so);
    assert_eq!(fs::read_to_string(goc.join("ky_nang/thu/SKILL.md")).unwrap(), cu);
    assert_eq!(chon(&goc, &["thu"], usize::MAX).unwrap(), vec![cu]);
    assert_eq!(fs::read_dir(goc.join("ky_nang/thu")).unwrap().count(), 1);
    assert_eq!(goi(Body::from(than_moi.to_string())).await.unwrap().status(), StatusCode::OK);
    assert_eq!(fs::read_to_string(goc.join("ky_nang/thu/SKILL.md")).unwrap(), moi);
    assert_eq!(chon(&goc, &["thu"], usize::MAX).unwrap(), vec![moi]);
    fs::remove_dir_all(goc).unwrap();
}

#[cfg(all(test, any(target_os = "linux", target_os = "android", target_os = "macos")))]
#[test]
fn thay_thu_muc_sau_khi_mo_khong_doi_dich_doc_va_xoa() {
    use std::os::unix::fs::symlink;

    let goc = std::env::temp_dir().join(format!("w2a-ky-nang-{}", crate::kho_web::sinh_token()));
    let cha = goc.join("ky_nang/thu");
    let cu = goc.join("ky_nang/cu");
    let ngoai = goc.join("ngoai");
    fs::create_dir_all(&cha).unwrap();
    fs::create_dir_all(&ngoai).unwrap();
    fs::write(cha.join("SKILL.md"), b"trong").unwrap();
    fs::write(ngoai.join("SKILL.md"), b"ngoai").unwrap();

    let muc = muc_ky_nang(&goc, "thu", false).unwrap().unwrap();
    let p = muc.p.join("SKILL.md");
    fs::rename(&cha, &cu).unwrap();
    symlink(&ngoai, &cha).unwrap();

    assert!(mo_thu_muc(&cha, false).is_err());
    assert_eq!(doc_tep(&p, TRAN_BYTE).unwrap().unwrap(), b"trong");
    fs::remove_file(&p).unwrap();
    assert!(!cu.join("SKILL.md").exists());
    assert_eq!(fs::read(ngoai.join("SKILL.md")).unwrap(), b"ngoai");
    fs::remove_dir_all(goc).unwrap();
}
