//! Gói `.w2a` phiên bản 2: đi theo luồng, dùng khi bản sao lưu có dữ liệu của module (có thể hàng trăm MB).
//!
//! - Luôn mã hoá. Đầu tệp giống bản 1 (`W2ABACKUP`, phiên bản, kiểu, tham số scrypt, muối, 12 byte nonce) với phiên bản 2.
//! - Thân là chuỗi khúc 64 KiB, mỗi khúc một thẻ AES-256-GCM, theo cách của `age` (STREAM): nonce của khúc gồm 7 byte ngẫu nhiên, 4 byte
//!   số thứ tự, 1 byte «khúc cuối»; đầu tệp là dữ liệu xác thực kèm theo của mọi khúc. Đổi chỗ, cắt cụt, nối thêm đều không mở được.
//! - Bên trong là tar USTAR không nén; `manifest.json` nằm CUỐI vì cỡ và băm chỉ có sau khi ghi xong từng tệp. Không nén nên không có
//!   bom nén: byte ghi ra đĩa không bao giờ nhiều hơn byte đã đọc.

use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Component, Path, PathBuf};

use aes_gcm::aead::{Aead, KeyInit, Payload};
use aes_gcm::{Aes256Gcm, Nonce};
use rand::{RngCore, rngs::OsRng};
use sha2::{Digest, Sha256};

use super::{
    HEADER_MA_HOA_LEN, KIEU_MA_HOA, MAGIC, MUOI_LEN, NONCE_LEN, SCRYPT_N, SCRYPT_P, SCRYPT_R, TAG_LEN, TAR_BLOCK,
    TRAN_PAX_PAYLOAD, dan_xuat_khoa_scrypt, doc_chuoi_c_tar, doc_pax_path, doc_so_octal_tar, tach_prefix_name_ustar,
};

pub(super) const PHIEN_BAN_2: u8 = 2;
const KHUC: usize = 64 * 1024;
const VI_TRI_MUOI: usize = 23;

/// Lỗi mở gói. Sai mật khẩu và tệp bị sửa là MỘT lỗi: không cho người thử biết mình sai ở đâu.
#[derive(Debug)]
pub(super) enum LoiGoi {
    /// Sai mật khẩu, tệp giả mạo, cắt cụt hoặc sai khuôn.
    KhongMoDuoc,
    /// Mở được nhưng nội dung không theo quy tắc; câu này hiện cho quản trị.
    NoiDung(String),
    /// Đĩa đầy, mất quyền…
    Dia(io::Error),
}

impl From<io::Error> for LoiGoi {
    fn from(e: io::Error) -> Self {
        // Bộ giải mã báo hỏng bằng `InvalidData`; mọi lỗi khác là lỗi đĩa thật.
        if matches!(e.kind(), io::ErrorKind::InvalidData | io::ErrorKind::UnexpectedEof) { Self::KhongMoDuoc } else { Self::Dia(e) }
    }
}

struct Khoa {
    ma: Aes256Gcm,
    dau: [u8; HEADER_MA_HOA_LEN],
    thu_tu: u32,
}

impl Khoa {
    fn tu_dau(mat_khau: &str, dau: [u8; HEADER_MA_HOA_LEN]) -> io::Result<Self> {
        let khoa = dan_xuat_khoa_scrypt(mat_khau.as_bytes(), &dau[VI_TRI_MUOI..VI_TRI_MUOI + MUOI_LEN]).map_err(|_| hong())?;
        let ma = Aes256Gcm::new_from_slice(&*khoa).map_err(|_| hong())?;
        Ok(Self { ma, dau, thu_tu: 0 })
    }

    fn nonce(&mut self, cuoi: bool) -> io::Result<[u8; NONCE_LEN]> {
        let mut n = [0_u8; NONCE_LEN];
        n[..7].copy_from_slice(&self.dau[VI_TRI_MUOI + MUOI_LEN..][..7]);
        n[7..11].copy_from_slice(&self.thu_tu.to_be_bytes());
        n[11] = u8::from(cuoi);
        self.thu_tu = self.thu_tu.checked_add(1).ok_or_else(hong)?;
        Ok(n)
    }
}

fn hong() -> io::Error {
    io::ErrorKind::InvalidData.into()
}

/// Mã hoá mọi thứ ghi vào. Phải gọi [`GhiMa::xong`]; bỏ dở thì tệp thiếu khúc cuối và không mở được.
pub(super) struct GhiMa<W: Write> {
    ra: W,
    khoa: Khoa,
    dem: Vec<u8>,
}

impl<W: Write> GhiMa<W> {
    pub fn moi(mut ra: W, mat_khau: &str) -> io::Result<Self> {
        let mut dau = [0_u8; HEADER_MA_HOA_LEN];
        dau[..9].copy_from_slice(MAGIC);
        dau[9] = PHIEN_BAN_2;
        dau[10] = KIEU_MA_HOA;
        for (i, so) in [SCRYPT_N, SCRYPT_R, SCRYPT_P].into_iter().enumerate() {
            dau[11 + i * 4..15 + i * 4].copy_from_slice(&so.to_be_bytes());
        }
        OsRng.fill_bytes(&mut dau[VI_TRI_MUOI..]);
        ra.write_all(&dau)?;
        Ok(Self { ra, khoa: Khoa::tu_dau(mat_khau, dau)?, dem: Vec::with_capacity(KHUC) })
    }

    fn day(&mut self, cuoi: bool) -> io::Result<()> {
        let n = self.khoa.nonce(cuoi)?;
        let ma = self.khoa.ma.encrypt(Nonce::from_slice(&n), Payload { msg: &self.dem, aad: &self.khoa.dau }).map_err(|_| hong())?;
        self.dem.clear();
        self.ra.write_all(&ma)
    }

    pub fn xong(mut self) -> io::Result<W> {
        self.day(true)?;
        self.ra.flush()?;
        Ok(self.ra)
    }
}

impl<W: Write> Write for GhiMa<W> {
    fn write(&mut self, b: &[u8]) -> io::Result<usize> {
        // Chỉ đẩy khi còn dữ liệu tới sau: khúc cuối luôn do `xong` ghi nên không bao giờ rỗng, trừ khi cả gói rỗng.
        if self.dem.len() == KHUC && !b.is_empty() {
            self.day(false)?;
        }
        let n = b.len().min(KHUC - self.dem.len());
        self.dem.extend_from_slice(&b[..n]);
        Ok(n)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.ra.flush()
    }
}

/// Đọc hết tới `n` byte hoặc hết nguồn.
fn doc_khuc(r: &mut impl Read, n: usize) -> io::Result<Vec<u8>> {
    let mut v = Vec::with_capacity(n);
    r.by_ref().take(n as u64).read_to_end(&mut v)?;
    Ok(v)
}

/// Giải mã theo luồng. Byte nào trả ra cũng đã qua thẻ xác thực; hết nguồn mà chưa gặp khúc cuối là lỗi.
pub(super) struct DocMa<R: Read> {
    vao: R,
    khoa: Khoa,
    ke: Vec<u8>,
    ro: Vec<u8>,
    vi_tri: usize,
    het: bool,
}

impl<R: Read> DocMa<R> {
    pub fn moi(mut vao: R, mat_khau: &str) -> io::Result<Self> {
        let mut dau = [0_u8; HEADER_MA_HOA_LEN];
        vao.read_exact(&mut dau)?;
        let so = |i: usize| u32::from_be_bytes([dau[i], dau[i + 1], dau[i + 2], dau[i + 3]]);
        // Tham số băm kiểm TRƯỚC khi băm: tệp giả khai tham số lớn sẽ ăn hết RAM.
        if &dau[..9] != MAGIC || dau[9] != PHIEN_BAN_2 || dau[10] != KIEU_MA_HOA || (so(11), so(15), so(19)) != (SCRYPT_N, SCRYPT_R, SCRYPT_P) {
            return Err(hong());
        }
        let khoa = Khoa::tu_dau(mat_khau, dau)?;
        let ke = doc_khuc(&mut vao, KHUC + TAG_LEN)?;
        Ok(Self { vao, khoa, ke, ro: Vec::new(), vi_tri: 0, het: false })
    }
}

impl<R: Read> Read for DocMa<R> {
    fn read(&mut self, b: &mut [u8]) -> io::Result<usize> {
        while self.vi_tri == self.ro.len() {
            if self.het || b.is_empty() {
                return Ok(0);
            }
            let sau = if self.ke.len() == KHUC + TAG_LEN { doc_khuc(&mut self.vao, KHUC + TAG_LEN)? } else { Vec::new() };
            let nay = std::mem::replace(&mut self.ke, sau);
            self.het = self.ke.is_empty();
            let n = self.khoa.nonce(self.het)?;
            self.ro = self.khoa.ma.decrypt(Nonce::from_slice(&n), Payload { msg: &nay, aad: &self.khoa.dau }).map_err(|_| hong())?;
            self.vi_tri = 0;
        }
        let n = b.len().min(self.ro.len() - self.vi_tri);
        b[..n].copy_from_slice(&self.ro[self.vi_tri..self.vi_tri + n]);
        self.vi_tri += n;
        Ok(n)
    }
}

/// Phần đệm sau một tệp dài `co` byte.
fn dem(co: u64) -> usize {
    ((TAR_BLOCK as u64 - co % TAR_BLOCK as u64) % TAR_BLOCK as u64) as usize
}

/// Tính tổng kiểm USTAR (tổng byte không dấu, coi vùng 148..156 là khoảng trắng).
fn tong_kiem_dung(h: &[u8; TAR_BLOCK]) -> bool {
    let Some(ky_vong) = doc_so_octal_tar(&h[148..156]) else {
        return false;
    };
    let mut tong = 0_u64;
    for (i, b) in h.iter().enumerate() {
        tong += if (148..156).contains(&i) { u64::from(b' ') } else { u64::from(*b) };
    }
    tong == ky_vong
}

/// Tạo khối đầu mục tar USTAR 512 byte với tổng kiểm chuẩn.
fn dau_ustar(ten: &str, co: u64, loai: u8) -> io::Result<[u8; TAR_BLOCK]> {
    let mut h = [0_u8; TAR_BLOCK];
    if loai == b'0' && tach_prefix_name_ustar(ten).is_ok() {
        if let Ok((dau, goc)) = tach_prefix_name_ustar(ten) {
            let d = dau.as_bytes();
            let g = goc.as_bytes();
            if d.len() > 155 || g.len() > 100 {
                return Err(hong());
            }
            h[345..345 + d.len()].copy_from_slice(d);
            h[..g.len()].copy_from_slice(g);
        }
    } else {
        let t = ten.as_bytes();
        if t.len() > 100 {
            return Err(hong());
        }
        h[..t.len()].copy_from_slice(t);
    }
    h[100..107].copy_from_slice(b"0000644");
    h[108..115].copy_from_slice(b"0000000");
    h[116..123].copy_from_slice(b"0000000");
    if co > 0o77777777777_u64 {
        // Cỡ từ 8 GiB trở lên vượt khuôn bát phân 11 chữ số của USTAR.
        return Err(hong());
    }
    let co_oct = format!("{co:011o}");
    h[124..135].copy_from_slice(&co_oct.as_bytes()[co_oct.len().saturating_sub(11)..]);
    h[136..147].copy_from_slice(b"00000000000");
    h[156] = loai;
    h[257..263].copy_from_slice(b"ustar\0");
    h[263..265].copy_from_slice(b"00");
    h[148..156].fill(b' ');
    let tong: u64 = h.iter().map(|b| u64::from(*b)).sum();
    let sum_oct = format!("{tong:06o}\0 ");
    h[148..156].copy_from_slice(&sum_oct.as_bytes()[..8]);
    Ok(h)
}

/// Ghi đầu mục tar. Tên dài quá khuôn USTAR thì thêm mục PAX `path` (bộ đọc bản 1 cũng hiểu).
pub(super) fn ghi_dau(ra: &mut impl Write, rel: &str, co: u64) -> io::Result<()> {
    if tach_prefix_name_ustar(rel).is_ok() {
        return ra.write_all(&dau_ustar(rel, co, b'0')?);
    }
    // Bản ghi PAX: «<dài cả dòng> path=<tên>\n», số dài tính cả chính nó.
    let than = format!(" path={rel}\n");
    let mut dai = than.len() + 1;
    while dai != than.len() + dai.to_string().len() {
        dai = than.len() + dai.to_string().len();
    }
    let ban_ghi = format!("{dai}{than}");
    ra.write_all(&dau_ustar("pax", ban_ghi.len() as u64, b'x')?)?;
    ra.write_all(ban_ghi.as_bytes())?;
    ghi_dem(ra, ban_ghi.len() as u64)?;
    ra.write_all(&dau_ustar("dai", co, b'0')?)
}

pub(super) fn ghi_dem(ra: &mut impl Write, co: u64) -> io::Result<()> {
    ra.write_all(&[0_u8; TAR_BLOCK][..dem(co)])
}

pub(super) fn ghi_het(ra: &mut impl Write) -> io::Result<()> {
    ra.write_all(&[0_u8; TAR_BLOCK * 2])
}

fn sai_khuon() -> LoiGoi {
    LoiGoi::NoiDung("cấu trúc bên trong hỏng".into())
}

/// Duyệt tar theo luồng, gọi `muc(tên, cỡ, luồng đọc)` cho từng tệp thường. Mục khác (liên kết, thư mục, thiết bị) là lỗi. Đọc tới hết
/// nguồn: chỉ khi khúc cuối cùng đã được xác thực thì mới coi là đọc xong.
pub(super) fn duyet_tar(r: &mut impl Read, mut muc: impl FnMut(&str, u64, &mut dyn Read) -> Result<(), LoiGoi>) -> Result<(), LoiGoi> {
    let mut pax: Option<String> = None;
    loop {
        let mut h = [0_u8; TAR_BLOCK];
        r.read_exact(&mut h)?;
        if h.iter().all(|b| *b == 0) {
            break;
        }
        if !tong_kiem_dung(&h) || &h[257..263] != b"ustar\0" || &h[263..265] != b"00" {
            return Err(sai_khuon());
        }
        let co = doc_so_octal_tar(&h[124..136]).ok_or_else(sai_khuon)?;
        if h[156] == b'x' {
            if pax.is_some() || co == 0 || co > TRAN_PAX_PAYLOAD as u64 {
                return Err(sai_khuon());
            }
            let mut than = vec![0_u8; co as usize + dem(co)];
            r.read_exact(&mut than)?;
            than.truncate(co as usize);
            pax = Some(doc_pax_path(&than).map_err(|_| sai_khuon())?);
            continue;
        }
        let ten = match pax.take() {
            Some(t) => t,
            None => {
                let ten = doc_chuoi_c_tar(&h[..100]).ok_or_else(sai_khuon)?;
                let dau = doc_chuoi_c_tar(&h[345..500]).ok_or_else(sai_khuon)?;
                if dau.is_empty() { ten.to_string() } else { format!("{dau}/{ten}") }
            }
        };
        if h[156] != b'0' {
            return Err(LoiGoi::NoiDung(format!("có mục không phải tệp thường: {}", super::nhac_lai(&ten, 128))));
        }
        let mut than = r.by_ref().take(co);
        muc(&ten, co, &mut than)?;
        if than.limit() != 0 {
            return Err(LoiGoi::KhongMoDuoc);
        }
        r.read_exact(&mut [0_u8; TAR_BLOCK][..dem(co)])?;
    }
    let mut duoi = Vec::new();
    r.take(TAR_BLOCK as u64 + 1).read_to_end(&mut duoi)?;
    if pax.is_some() || duoi.len() != TAR_BLOCK || duoi.iter().any(|b| *b != 0) {
        // Khối kết thúc tar hỏng hoặc có dữ liệu nối thêm phải trả cùng lỗi không mở được.
        return Err(LoiGoi::KhongMoDuoc);
    }
    Ok(())
}

/// Một mục tệp nguồn cần ghi vào gói `.w2a` bản 2.
pub(super) struct TepNguon<'a> {
    pub duong_dan_tuong_doi: &'a str,
    pub duong_dan_thuc: &'a Path,
}

/// Bản kê cuối gói lưu cỡ và mã băm SHA-256 hex của từng tệp.
#[derive(Debug, Clone, PartialEq, Eq)]
struct MucBanKe {
    ten: String,
    co: u64,
    sha256: String,
}

fn kiem_tra_duong_dan_an_toan(rel: &str) -> Result<PathBuf, LoiGoi> {
    if rel.is_empty() || rel.starts_with('/') || rel.starts_with('\\') || rel.contains('\\') {
        return Err(LoiGoi::NoiDung("đường dẫn không hợp lệ".into()));
    }
    // Từ chối đoạn `.` hoặc `..` rõ ràng trước khi duyệt thành phần đường dẫn.
    if rel.split('/').any(|seg| seg.is_empty() || seg == "." || seg == "..") {
        return Err(LoiGoi::NoiDung("đường dẫn chứa đoạn cấm".into()));
    }
    let p = Path::new(rel);
    let mut out = PathBuf::new();
    for comp in p.components() {
        match comp {
            Component::Normal(seg) => {
                let s = seg.to_string_lossy();
                // Chặn tiền tố ổ đĩa kiểu `C:` để `PathBuf::push` không thay đường dẫn trên Windows.
                if s.contains(':') {
                    return Err(LoiGoi::NoiDung("đường dẫn chứa đoạn cấm".into()));
                }
                out.push(seg);
            }
            _ => return Err(LoiGoi::NoiDung("đường dẫn chứa đoạn cấm".into())),
        }
    }
    if out.as_os_str().is_empty() {
        return Err(LoiGoi::NoiDung("đường dẫn rỗng".into()));
    }
    Ok(out)
}

fn ma_hex(bytes: &[u8]) -> String {
    let mut s = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        use std::fmt::Write as _;
        let _ = write!(s, "{b:02x}");
    }
    s
}

fn phan_tich_manifest(data: &[u8]) -> Result<Vec<MucBanKe>, LoiGoi> {
    let text = std::str::from_utf8(data).map_err(|_| LoiGoi::NoiDung("manifest.json sai UTF-8".into()))?;
    let trimmed = text.trim();
    // Yêu cầu khung mảng JSON `{"files":[...]}` và từ chối phần tử rác khi mảng rỗng.
    let Some(inner) = trimmed.strip_prefix("{\"files\":[").and_then(|s| s.strip_suffix("]}")) else {
        return Err(LoiGoi::NoiDung("manifest.json sai khuôn".into()));
    };
    let inner_trim = inner.trim();
    if inner_trim.is_empty() {
        return Ok(Vec::new());
    }
    // Phân tích tối giản từng đối tượng `{"ten":"...","co":...,"sha256":"..."}` trong mảng JSON.
    let mut ds = Vec::new();
    let mut pos = 0;
    let bytes = text.as_bytes();
    let mut thay_muc = false;
    while let Some(rel_idx) = text[pos..].find("\"ten\"") {
        thay_muc = true;
        let i = pos + rel_idx;
        let ten = trich_chuoi_json(text, i + 5).ok_or_else(|| LoiGoi::NoiDung("manifest.json thiếu tên".into()))?;
        let co_idx = text[i..].find("\"co\"").ok_or_else(|| LoiGoi::NoiDung("manifest.json thiếu cỡ".into()))? + i;
        let co = trich_so_json(text, co_idx + 4).ok_or_else(|| LoiGoi::NoiDung("manifest.json sai cỡ".into()))?;
        let sha_idx = text[i..].find("\"sha256\"").ok_or_else(|| LoiGoi::NoiDung("manifest.json thiếu băm".into()))? + i;
        let sha256 = trich_chuoi_json(text, sha_idx + 8).ok_or_else(|| LoiGoi::NoiDung("manifest.json sai băm".into()))?;
        ds.push(MucBanKe { ten, co, sha256 });
        pos = sha_idx + 8;
        if pos >= bytes.len() {
            break;
        }
    }
    if !thay_muc {
        return Err(LoiGoi::NoiDung("manifest.json sai khuôn".into()));
    }
    Ok(ds)
}

fn trich_chuoi_json(s: &str, tu: usize) -> Option<String> {
    let colon = s[tu..].find(':')? + tu;
    let q1 = s[colon + 1..].find('"')? + colon + 1;
    let mut out = String::new();
    let mut chars = s[q1 + 1..].chars();
    while let Some(ch) = chars.next() {
        match ch {
            '"' => return Some(out),
            '\\' => match chars.next()? {
                'n' => out.push('\n'),
                'r' => out.push('\r'),
                't' => out.push('\t'),
                'b' => out.push('\u{8}'),
                'f' => out.push('\u{c}'),
                'u' => {
                    let doc4 = |chars: &mut std::str::Chars<'_>| -> Option<u32> {
                        let mut v = 0_u32;
                        for _ in 0..4 {
                            v = v * 16 + chars.next()?.to_digit(16)?;
                        }
                        Some(v)
                    };
                    let mut cp = doc4(&mut chars)?;
                    if (0xD800..0xDC00).contains(&cp) {
                        // Cặp thay thế (surrogate pair).
                        if chars.next()? != '\\' || chars.next()? != 'u' {
                            return None;
                        }
                        let lo = doc4(&mut chars)?;
                        if !(0xDC00..0xE000).contains(&lo) {
                            return None;
                        }
                        cp = 0x10000 + ((cp - 0xD800) << 10) + (lo - 0xDC00);
                    }
                    out.push(char::from_u32(cp)?);
                }
                c @ ('"' | '\\' | '/') => out.push(c),
                _ => return None,
            },
            _ => out.push(ch),
        }
    }
    None
}

fn trich_so_json(s: &str, tu: usize) -> Option<u64> {
    let colon = s[tu..].find(':')? + tu;
    let rest = s[colon + 1..].trim_start();
    let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
    digits.parse().ok()
}

fn thoat_json(s: &str) -> String {
    s.replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('\n', "\\n")
        .replace('\r', "\\r")
        .replace('\t', "\\t")
}

/// Ghi gói `.w2a` phiên bản 2 theo luồng; `manifest.json` nằm ở cuối gói.
pub(super) fn ghi_goi_v2<W: Write>(mat_khau: &str, ds_tep: &[TepNguon<'_>], ra: W) -> Result<W, LoiGoi> {
    let mut da_thay = HashSet::new();
    for tep in ds_tep {
        let rel_chuan = kiem_tra_duong_dan_an_toan(tep.duong_dan_tuong_doi)?;
        if tep.duong_dan_tuong_doi == "manifest.json" {
            return Err(LoiGoi::NoiDung("tên tệp trùng manifest.json".into()));
        }
        // Cùng quy tắc với bộ đọc: trùng không phân biệt hoa thường thì từ chối ngay khi ghi.
        if !da_thay.insert(rel_chuan.to_string_lossy().to_lowercase()) {
            return Err(LoiGoi::NoiDung("trùng đường dẫn trong gói".into()));
        }
        let meta = fs::symlink_metadata(tep.duong_dan_thuc).map_err(LoiGoi::Dia)?;
        if meta.file_type().is_symlink() || !meta.is_file() {
            return Err(LoiGoi::NoiDung("nguồn không phải tệp thường".into()));
        }
    }

    let mut ghi_ma = GhiMa::moi(ra, mat_khau).map_err(LoiGoi::from)?;
    let mut ban_ke = Vec::with_capacity(ds_tep.len());
    let mut dem = vec![0_u8; KHUC];

    for tep in ds_tep {
        let meta = fs::metadata(tep.duong_dan_thuc).map_err(LoiGoi::Dia)?;
        let co = meta.len();
        ghi_dau(&mut ghi_ma, tep.duong_dan_tuong_doi, co).map_err(LoiGoi::from)?;

        let mut f = File::open(tep.duong_dan_thuc).map_err(LoiGoi::Dia)?;
        let mut hasher = Sha256::new();
        let mut da_doc = 0_u64;
        loop {
            let n = f.read(&mut dem).map_err(LoiGoi::Dia)?;
            if n == 0 {
                break;
            }
            hasher.update(&dem[..n]);
            ghi_ma.write_all(&dem[..n]).map_err(LoiGoi::from)?;
            da_doc += n as u64;
        }
        if da_doc != co {
            return Err(LoiGoi::NoiDung("cỡ tệp thay đổi khi đang đọc".into()));
        }
        ghi_dem(&mut ghi_ma, co).map_err(LoiGoi::from)?;
        ban_ke.push(MucBanKe {
            ten: tep.duong_dan_tuong_doi.to_string(),
            co,
            sha256: ma_hex(&hasher.finalize()),
        });
    }

    // Ghi `manifest.json` ở cuối sau khi đã có cỡ và băm từng tệp.
    let mut json = String::from("{\"files\":[");
    for (idx, m) in ban_ke.iter().enumerate() {
        if idx > 0 {
            json.push(',');
        }
        json.push_str(&format!(
            "{{\"ten\":\"{}\",\"co\":{},\"sha256\":\"{}\"}}",
            thoat_json(&m.ten),
            m.co,
            m.sha256
        ));
    }
    json.push_str("]}");
    let manifest_bytes = json.as_bytes();
    ghi_dau(&mut ghi_ma, "manifest.json", manifest_bytes.len() as u64).map_err(LoiGoi::from)?;
    ghi_ma.write_all(manifest_bytes).map_err(LoiGoi::from)?;
    ghi_dem(&mut ghi_ma, manifest_bytes.len() as u64).map_err(LoiGoi::from)?;
    ghi_het(&mut ghi_ma).map_err(LoiGoi::from)?;

    let ra_xong = ghi_ma.xong().map_err(LoiGoi::from)?;
    Ok(ra_xong)
}

/// Mở gói `.w2a` phiên bản 2 vào thư mục đích trống; xoá sạch nếu lỗi.
pub(super) fn mo_goi_v2<R: Read>(mat_khau: &str, vao: R, thu_muc_dich: &Path, tran_tong_co: u64) -> Result<(), LoiGoi> {
    let mut entries = fs::read_dir(thu_muc_dich).map_err(LoiGoi::Dia)?;
    if entries.next().is_some() {
        return Err(LoiGoi::NoiDung("thư mục đích phải trống".into()));
    }

    let res = mo_goi_v2_noi_bo(mat_khau, vao, thu_muc_dich, tran_tong_co);
    if res.is_err() {
        // Dọn dẹp thư mục đích để người gọi không thể dùng dữ liệu giải mã dở.
        if let Ok(rd) = fs::read_dir(thu_muc_dich) {
            for item in rd.flatten() {
                let p = item.path();
                let _ = if p.is_dir() { fs::remove_dir_all(&p) } else { fs::remove_file(&p) };
            }
        }
    }
    res
}

/// Bộ bọc `Read` ép mọi lỗi từ `DocMa` thành `InvalidData` để `LoiGoi::from` trả `KhongMoDuoc`.
struct LuongDocGiaiMa<R: Read> {
    doc_ma: DocMa<R>,
    /// Đánh dấu đã gặp lỗi giải mã để phát hiện khi `duyet_tar` dừng sớm.
    loi_giai_ma: bool,
}

impl<R: Read> Read for LuongDocGiaiMa<R> {
    fn read(&mut self, b: &mut [u8]) -> io::Result<usize> {
        match self.doc_ma.read(b) {
            Ok(n) => Ok(n),
            Err(e) if matches!(e.kind(), io::ErrorKind::Interrupted | io::ErrorKind::WouldBlock) => Err(e),
            Err(e) if e.kind() == io::ErrorKind::InvalidData => {
                self.loi_giai_ma = true;
                Err(e)
            }
            Err(e) => Err(e),
        }
    }
}

/// Thư mục khôi phục chỉ chủ sở hữu đi qua được (0700 trên Unix).
fn tao_thu_muc_rieng(duong: &Path) -> io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        let mut b = fs::DirBuilder::new();
        b.recursive(true).mode(0o700);
        match b.create(duong) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => Ok(()),
            Err(e) => Err(e),
        }
    }
    #[cfg(not(unix))]
    fs::create_dir_all(duong)
}

/// Tệp khôi phục chỉ chủ sở hữu đọc được (0600 trên Unix), kể cả bí mật module.
fn tao_tep_rieng(duong: &Path) -> io::Result<File> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        fs::OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(duong)
    }
    #[cfg(not(unix))]
    File::create(duong)
}

fn mo_goi_v2_noi_bo<R: Read>(mat_khau: &str, vao: R, thu_muc_dich: &Path, tran_tong_co: u64) -> Result<(), LoiGoi> {
    let doc_ma = DocMa::moi(vao, mat_khau).map_err(LoiGoi::from)?;
    // Bọc `DocMa` để mọi lỗi đọc/giải mã ở tầng giải mã (sai mật khẩu, sửa byte, cắt cụt, đổi chỗ khúc) luôn quy về `KhongMoDuoc`.
    let mut luong_giai_ma = LuongDocGiaiMa { doc_ma, loi_giai_ma: false };
    let mut da_thay = HashSet::new();
    let mut tong_co = 0_u64;
    let mut ban_ke_thuc: HashMap<String, (u64, String)> = HashMap::new();
    let mut manifest_bytes: Option<Vec<u8>> = None;
    let mut dem = vec![0_u8; KHUC];

    // Nới trần manifest theo tổng cỡ tệp để gói nhiều tệp nhỏ vẫn khôi phục được.
    let tran_manifest: u64 = (1024 * 1024).max(tran_tong_co.saturating_mul(2));
    let kq_tar = duyet_tar(&mut luong_giai_ma, |ten, co, r| {
        if ten == "manifest.json" {
            if manifest_bytes.is_some() {
                return Err(LoiGoi::NoiDung("trùng manifest.json".into()));
            }
            if co > tran_manifest {
                return Err(LoiGoi::NoiDung("manifest.json vượt trần".into()));
            }
            let mut buf = Vec::with_capacity(co as usize);
            r.take(co).read_to_end(&mut buf).map_err(LoiGoi::from)?;
            if buf.len() as u64 != co {
                return Err(sai_khuon());
            }
            manifest_bytes = Some(buf);
            return Ok(());
        }
        if manifest_bytes.is_some() {
            // `manifest.json` phải là mục cuối cùng trước khối kết thúc tar.
            return Err(LoiGoi::NoiDung("manifest.json không ở cuối gói".into()));
        }

        let rel_path = kiem_tra_duong_dan_an_toan(ten)?;
        let khoa_trung = rel_path.to_string_lossy().to_lowercase();
        if !da_thay.insert(khoa_trung) {
            return Err(LoiGoi::NoiDung("trùng tên tệp trong gói".into()));
        }
        tong_co = tong_co.checked_add(co).ok_or_else(|| LoiGoi::NoiDung("vượt trần tổng cỡ".into()))?;
        if tong_co > tran_tong_co {
            return Err(LoiGoi::NoiDung("vượt trần tổng cỡ".into()));
        }

        let dich = thu_muc_dich.join(&rel_path);
        if let Some(cha) = dich.parent() {
            tao_thu_muc_rieng(cha).map_err(LoiGoi::Dia)?;
        }
        let mut f = tao_tep_rieng(&dich).map_err(LoiGoi::Dia)?;
        let mut hasher = Sha256::new();
        let mut da_ghi = 0_u64;
        loop {
            let n = r.read(&mut dem).map_err(LoiGoi::Dia)?;
            if n == 0 {
                break;
            }
            hasher.update(&dem[..n]);
            f.write_all(&dem[..n]).map_err(LoiGoi::Dia)?;
            da_ghi += n as u64;
        }
        if da_ghi != co {
            return Err(sai_khuon());
        }
        f.flush().map_err(LoiGoi::Dia)?;
        ban_ke_thuc.insert(ten.to_string(), (co, ma_hex(&hasher.finalize())));
        Ok(())
    });
    if luong_giai_ma.loi_giai_ma {
        // Ưu tiên lỗi giải mã (đổi chỗ khúc, sửa byte ở khúc cuối) thay vì lỗi cấu trúc tar sau khi dừng sớm.
        return Err(LoiGoi::KhongMoDuoc);
    }
    kq_tar?;

    let manifest_raw = manifest_bytes.ok_or_else(|| LoiGoi::NoiDung("thiếu manifest.json".into()))?;
    let ds_manifest = phan_tich_manifest(&manifest_raw)?;
    if ds_manifest.len() != ban_ke_thuc.len() {
        return Err(LoiGoi::NoiDung("manifest.json không khớp số tệp".into()));
    }
    let mut da_doi_chieu = HashSet::with_capacity(ds_manifest.len());
    for muc in ds_manifest {
        if !da_doi_chieu.insert(muc.ten.clone()) {
            return Err(LoiGoi::NoiDung("manifest.json trùng mục".into()));
        }
        let (co_thuc, sha_thuc) = ban_ke_thuc
            .get(&muc.ten)
            .ok_or_else(|| LoiGoi::NoiDung("manifest.json thiếu mục".into()))?;
        if *co_thuc != muc.co || *sha_thuc != muc.sha256 {
            return Err(LoiGoi::NoiDung("băm hoặc cỡ không khớp manifest.json".into()));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const MK: &str = "mat-khau-gia-de-thu-000";

    fn goi(ro: &[u8]) -> Vec<u8> {
        let mut g = GhiMa::moi(Vec::new(), MK).unwrap();
        g.write_all(ro).unwrap();
        g.xong().unwrap()
    }

    #[test]
    fn ghi_goi_tu_choi_hai_ten_chi_khac_hoa_thuong() {
        let nguon = std::env::temp_dir().join(format!("w2a-nguon-{}", crate::kho_web::sinh_token()));
        fs::write(&nguon, b"du lieu thu").unwrap();
        let ds = [
            TepNguon { duong_dan_tuong_doi: "camera/Anh.jpg", duong_dan_thuc: &nguon },
            TepNguon { duong_dan_tuong_doi: "camera/anh.jpg", duong_dan_thuc: &nguon },
        ];
        let mut ra = Vec::new();
        let kq = ghi_goi_v2(MK, &ds, &mut ra);
        fs::remove_file(&nguon).unwrap();
        assert!(matches!(kq, Err(LoiGoi::NoiDung(ref loi)) if loi == "trùng đường dẫn trong gói"));
        assert!(ra.is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn mo_goi_tao_tep_0600_va_thu_muc_0700() {
        use std::os::unix::fs::PermissionsExt;

        let goc = std::env::temp_dir().join(format!("w2a-quyen-{}", crate::kho_web::sinh_token()));
        let dich = goc.join("khoi-phuc");
        fs::create_dir_all(&dich).unwrap();
        let nguon = goc.join("nguon");
        fs::write(&nguon, b"du lieu thu").unwrap();
        let ds = [TepNguon {
            duong_dan_tuong_doi: "module/du-lieu/tep-thu",
            duong_dan_thuc: &nguon,
        }];
        let goi = ghi_goi_v2(MK, &ds, Vec::new()).unwrap();
        mo_goi_v2(MK, goi.as_slice(), &dich, 1024).unwrap();
        let quyen = |p: &Path| fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!(quyen(&dich.join("module")), 0o700);
        assert_eq!(quyen(&dich.join("module/du-lieu")), 0o700);
        let tep = dich.join("module/du-lieu/tep-thu");
        assert_eq!(quyen(&tep), 0o600);
        assert_eq!(fs::read(tep).unwrap(), b"du lieu thu");
        fs::remove_dir_all(goc).unwrap();
    }

    #[test]
    fn manifest_doc_dung_xuong_dong_tab_unicode_va_cap_thay_the() {
        let du_lieu = br#"{"files":[{"ten":"thu\n\t\u0111\uD83D\uDCF7.jpg","co":3,"sha256":"abc"}]}"#;
        let ds = phan_tich_manifest(du_lieu).unwrap();
        assert_eq!(ds, vec![MucBanKe {
            ten: "thu\n\tđ📷.jpg".to_string(),
            co: 3,
            sha256: "abc".to_string(),
        }]);
    }

    fn mo(ma: &[u8], mk: &str) -> io::Result<Vec<u8>> {
        let mut ra = Vec::new();
        DocMa::moi(ma, mk)?.read_to_end(&mut ra)?;
        Ok(ra)
    }

    #[test]
    fn di_ve_dung_moi_co_va_khong_mo_duoc_khi_bi_sua() {
        for co in [0, 1, KHUC - 1, KHUC, KHUC + 1, KHUC * 2, KHUC * 2 + 7] {
            let ro: Vec<u8> = (0..co).map(|i| (i % 251) as u8).collect();
            assert_eq!(mo(&goi(&ro), MK).unwrap(), ro, "{co}");
        }
        let ro = vec![7_u8; KHUC * 3 + 5];
        let ma = goi(&ro);
        assert!(mo(&ma, "mat-khau-khac-hoan-toan").is_err());
        // Sửa một byte ở đầu tệp, ở giữa và ở cuối.
        for vt in [30, 45, HEADER_MA_HOA_LEN + 100, ma.len() - 1] {
            let mut x = ma.clone();
            x[vt] ^= 1;
            assert!(mo(&x, MK).is_err(), "{vt}");
        }
        // Cắt đúng ranh giới khúc: mỗi khúc còn lại vẫn đúng thẻ, chỉ cờ «khúc cuối» phát hiện được.
        let khuc = KHUC + TAG_LEN;
        assert!(mo(&ma[..HEADER_MA_HOA_LEN + khuc * 3], MK).is_err());
        assert!(mo(&ma[..HEADER_MA_HOA_LEN], MK).is_err());
        let mut dai = ma.clone();
        dai.push(0);
        assert!(mo(&dai, MK).is_err());
        // Đổi chỗ hai khúc.
        let (a, b) = (HEADER_MA_HOA_LEN, HEADER_MA_HOA_LEN + khuc);
        let mut doi = ma.clone();
        doi[a..b].copy_from_slice(&ma[b..b + khuc]);
        doi[b..b + khuc].copy_from_slice(&ma[a..b]);
        assert!(mo(&doi, MK).is_err());
    }

    #[test]
    fn tham_so_bam_la_bi_tu_choi_truoc_khi_bam() {
        let mut ma = goi(b"x");
        ma[11..15].copy_from_slice(&(1_u32 << 30).to_be_bytes());
        let luc = std::time::Instant::now();
        assert!(mo(&ma, MK).is_err());
        assert!(luc.elapsed() < std::time::Duration::from_millis(20));
    }

    #[test]
    fn tar_ten_dai_lien_ket_va_du_lieu_thua() {
        let dai = format!("du_lieu/abc/{}/{}.json", "ư".repeat(80), "x".repeat(150));
        let mut t = Vec::new();
        for (ten, than) in [("a.json", &b"{}"[..]), (dai.as_str(), &[1_u8; 700][..])] {
            ghi_dau(&mut t, ten, than.len() as u64).unwrap();
            t.extend_from_slice(than);
            ghi_dem(&mut t, than.len() as u64).unwrap();
        }
        ghi_het(&mut t).unwrap();
        let doc = |t: &[u8]| {
            let mut ds = Vec::new();
            duyet_tar(&mut &t[..], |ten, co, r| {
                let mut v = Vec::new();
                r.read_to_end(&mut v)?;
                assert_eq!(v.len() as u64, co);
                ds.push(ten.to_string());
                Ok(())
            })
            .map(|()| ds)
        };
        assert_eq!(doc(&t).unwrap(), ["a.json".to_string(), dai.clone()]);
        let mut thua = t.clone();
        thua.extend_from_slice(b"thua");
        assert!(doc(&thua).is_err());
        assert!(doc(&t[..t.len() - 1]).is_err());
        assert!(matches!(doc(&t[..700]), Err(LoiGoi::KhongMoDuoc)));
        let mut lk = Vec::new();
        lk.extend_from_slice(&dau_ustar("du_lieu/abc/lk", 0, b'2').unwrap());
        ghi_het(&mut lk).unwrap();
        assert!(matches!(doc(&lk), Err(LoiGoi::NoiDung(_))));
        assert!(doc(&[0x1f, 0x8b].repeat(600)).is_err());
    }

    fn tao_thu_muc_tam(nhan: &str) -> PathBuf {
        let mut p = std::env::temp_dir();
        p.push(format!("w2a_goi_v2_{nhan}_{}", std::process::id()));
        let _ = fs::remove_dir_all(&p);
        fs::create_dir_all(&p).unwrap();
        p
    }

    #[test]
    fn vong_ghi_mo_cac_co_va_kiem_tra_an_toan() {
        let nguon = tao_thu_muc_tam("nguon");
        let dich = tao_thu_muc_tam("dich");
        let f0 = nguon.join("rong.bin");
        let f64 = nguon.join("khuc64.bin");
        let f3m = nguon.join("ba_mb.bin");
        fs::write(&f0, b"").unwrap();
        fs::write(&f64, vec![0x5a_u8; KHUC]).unwrap();
        fs::write(&f3m, vec![0x3c_u8; 3 * 1024 * 1024]).unwrap();

        let ds = [
            TepNguon { duong_dan_tuong_doi: "rong.bin", duong_dan_thuc: &f0 },
            TepNguon { duong_dan_tuong_doi: "khuc64.bin", duong_dan_thuc: &f64 },
            TepNguon { duong_dan_tuong_doi: "ba_mb.bin", duong_dan_thuc: &f3m },
        ];
        let goi_bytes = ghi_goi_v2(MK, &ds, Vec::new()).unwrap();

        // Quá trần tổng cỡ.
        assert!(matches!(mo_goi_v2(MK, &goi_bytes[..], &dich, 1024), Err(LoiGoi::NoiDung(_))));
        assert!(fs::read_dir(&dich).unwrap().next().is_none());

        // Mở thành công.
        mo_goi_v2(MK, &goi_bytes[..], &dich, 10 * 1024 * 1024).unwrap();
        assert_eq!(fs::read(dich.join("rong.bin")).unwrap().len(), 0);
        assert_eq!(fs::read(dich.join("khuc64.bin")).unwrap().len(), KHUC);
        assert_eq!(fs::read(dich.join("ba_mb.bin")).unwrap().len(), 3 * 1024 * 1024);

        // Sai mật khẩu, cắt cụt, đổi chỗ khúc, sửa 1 byte, nối thêm -> cùng lỗi KhongMoDuoc.
        let khuc_ma = KHUC + TAG_LEN;
        let mut bi_the = Vec::new();
        // Sai mật khẩu.
        let d_mk = tao_thu_muc_tam("d_mk");
        bi_the.push(mo_goi_v2("mk-sai", &goi_bytes[..], &d_mk, 10 * 1024 * 1024));
        // Cắt cụt.
        let d_cat = tao_thu_muc_tam("d_cat");
        bi_the.push(mo_goi_v2(MK, &goi_bytes[..goi_bytes.len() - 1], &d_cat, 10 * 1024 * 1024));
        // Sửa 1 byte.
        let mut sua = goi_bytes.clone();
        let vt = HEADER_MA_HOA_LEN + 5;
        sua[vt] ^= 0x01;
        let d_sua = tao_thu_muc_tam("d_sua");
        bi_the.push(mo_goi_v2(MK, &sua[..], &d_sua, 10 * 1024 * 1024));
        // Nối thêm.
        let mut noi = goi_bytes.clone();
        noi.push(0xaa);
        let d_noi = tao_thu_muc_tam("d_noi");
        bi_the.push(mo_goi_v2(MK, &noi[..], &d_noi, 10 * 1024 * 1024));
        // Đổi chỗ khúc nếu có ít nhất 2 khúc mã.
        if goi_bytes.len() >= HEADER_MA_HOA_LEN + khuc_ma * 2 {
            let mut doi = goi_bytes.clone();
            let a = HEADER_MA_HOA_LEN;
            let b = a + khuc_ma;
            let k1 = doi[a..b].to_vec();
            let k2 = doi[b..b + khuc_ma].to_vec();
            doi[a..b].copy_from_slice(&k2);
            doi[b..b + khuc_ma].copy_from_slice(&k1);
            let d_doi = tao_thu_muc_tam("d_doi");
            bi_the.push(mo_goi_v2(MK, &doi[..], &d_doi, 10 * 1024 * 1024));
        }
        for kq in bi_the {
            assert!(matches!(kq, Err(LoiGoi::KhongMoDuoc)));
        }

        // Đường dẫn ../x và /x bị từ chối.
        assert!(kiem_tra_duong_dan_an_toan("../x").is_err());
        assert!(kiem_tra_duong_dan_an_toan("/x").is_err());

        let _ = fs::remove_dir_all(&nguon);
        let _ = fs::remove_dir_all(&dich);
    }
}
