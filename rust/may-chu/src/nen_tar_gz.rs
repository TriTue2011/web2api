//! Giải nén gzip (RFC 1952), DEFLATE (RFC 1951) và tách archive tar thuần Rust (không crate ngoài).
//!
//! Dùng để tải và kiểm tra tarball module từ GitHub (chốt theo SHA commit), kèm các chốt an toàn:
//! chặn zip-bomb (`max_out`), chặn traversal (`..`, `.`, `/`, `\`, `\0`), chặn symlink/hardlink/device/FIFO,
//! kiểm tra CRC-32/ISIZE và checksum header tar.

use std::collections::BTreeSet;

/// Số tệp tối đa được phép giải nén cho một module.
pub const TRAN_TEP: usize = 200;
/// Tổng dung lượng tối đa (50 MiB) cho tarball hoặc toàn bộ tệp của một module.
pub const TRAN_TONG: usize = 50 * 1024 * 1024;
/// Dung lượng tối đa (5 MiB) cho mỗi tệp trong module.
pub const TRAN_BLOB: usize = 5 * 1024 * 1024;

const TRAN_METADATA_TAR: usize = 1024 * 1024;
const MAX_BITS: usize = 15;
const CL_ORDER: [usize; 19] = [
    16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15,
];
const LEN_BASE: [usize; 29] = [
    3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 15, 17, 19, 23, 27, 31, 35, 43, 51, 59, 67, 83, 99, 115, 131,
    163, 195, 227, 258,
];
const LEN_EXTRA: [u32; 29] = [
    0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 5, 5, 0,
];
const DIST_BASE: [usize; 30] = [
    1, 2, 3, 4, 5, 7, 9, 13, 17, 25, 33, 49, 65, 97, 129, 193, 257, 385, 513, 769, 1025, 1537,
    2049, 3073, 4097, 6145, 8193, 12289, 16385, 24577,
];
const DIST_EXTRA: [u32; 30] = [
    0, 0, 0, 0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 6, 7, 7, 8, 8, 9, 9, 10, 10, 11, 11, 12, 12, 13,
    13,
];

/// Một tệp đã tách an toàn từ archive tar của module.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TepTar {
    pub duong: String,
    pub noi_dung: Vec<u8>,
}

/// Tính CRC-32 chuẩn IEEE 802.3 (đa thức đảo `0xedb8_8320`) không cần bảng tĩnh lớn.
fn crc32_ieee(data: &[u8]) -> u32 {
    let mut crc = 0xffff_ffff_u32;
    for &byte in data {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            let mask = (crc & 1).wrapping_neg();
            crc = (crc >> 1) ^ (0xedb8_8320_u32 & mask);
        }
    }
    !crc
}

/// Bộ đọc bit LSB-first trên lát byte DEFLATE.
struct BitReader<'a> {
    data: &'a [u8],
    pos: usize,
    bit_buf: u32,
    bit_count: u32,
}

impl<'a> BitReader<'a> {
    fn new(data: &'a [u8], pos: usize) -> Self {
        Self {
            data,
            pos,
            bit_buf: 0,
            bit_count: 0,
        }
    }

    fn read_bits(&mut self, n: u32) -> Result<u32, String> {
        debug_assert!(n <= 16);
        while self.bit_count < n {
            let Some(&b) = self.data.get(self.pos) else {
                return Err("Luồng DEFLATE bị cắt cụt".to_string());
            };
            self.pos += 1;
            self.bit_buf |= u32::from(b) << self.bit_count;
            self.bit_count += 8;
        }
        let mask = if n == 0 {
            0
        } else {
            (1_u32 << n).wrapping_sub(1)
        };
        let val = self.bit_buf & mask;
        self.bit_buf >>= n;
        self.bit_count -= n;
        Ok(val)
    }

    fn align_byte(&mut self) {
        self.bit_buf = 0;
        self.bit_count = 0;
    }

    fn read_bytes(&mut self, n: usize) -> Result<&'a [u8], String> {
        self.align_byte();
        let end = self
            .pos
            .checked_add(n)
            .ok_or_else(|| "Độ dài khối dữ liệu DEFLATE tràn số".to_string())?;
        let slice = self
            .data
            .get(self.pos..end)
            .ok_or_else(|| "Luồng DEFLATE bị cắt cụt ở khối lưu trữ".to_string())?;
        self.pos = end;
        Ok(slice)
    }
}

/// Bảng giải mã Huffman chuẩn tắc theo thuật toán compact của Mark Adler (`puff.c`).
struct HuffmanTable {
    count: [u16; MAX_BITS + 1],
    symbols: Vec<u16>,
}

impl HuffmanTable {
    fn from_lengths(lengths: &[u8]) -> Result<Self, String> {
        let mut count = [0_u16; MAX_BITS + 1];
        for &len in lengths {
            let len_usize = usize::from(len);
            if len_usize > MAX_BITS {
                return Err("Độ dài mã Huffman vượt quá 15 bit".to_string());
            }
            count[len_usize] = count[len_usize]
                .checked_add(1)
                .ok_or_else(|| "Số lượng ký hiệu Huffman tràn số".to_string())?;
        }
        if usize::from(count[0]) == lengths.len() {
            return Ok(Self {
                count,
                symbols: Vec::new(),
            });
        }
        let mut left = 1_i32;
        for &c in &count[1..] {
            left <<= 1;
            left -= i32::from(c);
            if left < 0 {
                return Err("Cây Huffman bị dư mã (oversubscribed)".to_string());
            }
        }
        let mut offsets = [0_usize; MAX_BITS + 1];
        for len in 1..MAX_BITS {
            offsets[len + 1] = offsets[len] + usize::from(count[len]);
        }
        let mut symbols = vec![0_u16; lengths.len()];
        for (sym, &len) in lengths.iter().enumerate() {
            if len != 0 {
                let idx = offsets[usize::from(len)];
                symbols[idx] = u16::try_from(sym)
                    .map_err(|_| "Ký hiệu Huffman vượt phạm vi u16".to_string())?;
                offsets[usize::from(len)] += 1;
            }
        }
        Ok(Self { count, symbols })
    }

    fn decode(&self, reader: &mut BitReader<'_>) -> Result<u16, String> {
        let mut code = 0_i32;
        let mut first = 0_i32;
        let mut index = 0_usize;
        for &c in &self.count[1..] {
            code |= i32::try_from(reader.read_bits(1)?).unwrap_or(0);
            let cnt = i32::from(c);
            if code - cnt < first {
                let pos = index + usize::try_from(code - first).unwrap_or(0);
                return self
                    .symbols
                    .get(pos)
                    .copied()
                    .ok_or_else(|| "Chỉ số ký hiệu Huffman vượt biên".to_string());
            }
            index += usize::from(c);
            first += cnt;
            first <<= 1;
            code <<= 1;
        }
        Err("Mã Huffman không hợp lệ trong luồng DEFLATE".to_string())
    }
}

fn fixed_tables() -> Result<(HuffmanTable, HuffmanTable), String> {
    let mut litlen = [0_u8; 288];
    litlen[..144].fill(8);
    litlen[144..256].fill(9);
    litlen[256..280].fill(7);
    litlen[280..288].fill(8);
    let dist = [5_u8; 32];
    Ok((
        HuffmanTable::from_lengths(&litlen)?,
        HuffmanTable::from_lengths(&dist)?,
    ))
}

fn dynamic_tables(reader: &mut BitReader<'_>) -> Result<(HuffmanTable, HuffmanTable), String> {
    let hlit = usize::try_from(reader.read_bits(5)?).unwrap_or(0) + 257;
    let hdist = usize::try_from(reader.read_bits(5)?).unwrap_or(0) + 1;
    let hclen = usize::try_from(reader.read_bits(4)?).unwrap_or(0) + 4;
    if hlit > 286 || hdist > 30 {
        return Err("Header bảng Huffman động không hợp lệ".to_string());
    }
    let mut cl_lens = [0_u8; 19];
    for &idx in &CL_ORDER[..hclen] {
        cl_lens[idx] = u8::try_from(reader.read_bits(3)?).unwrap_or(0);
    }
    let cl_table = HuffmanTable::from_lengths(&cl_lens)?;
    let total = hlit + hdist;
    let mut lengths = Vec::with_capacity(total);
    while lengths.len() < total {
        let sym = cl_table.decode(reader)?;
        match sym {
            0..=15 => {
                lengths.push(u8::try_from(sym).unwrap_or(0));
            }
            16 => {
                let Some(&prev) = lengths.last() else {
                    return Err("Mã lặp 16 ở đầu bảng độ dài Huffman".to_string());
                };
                let repeat = usize::try_from(reader.read_bits(2)?).unwrap_or(0) + 3;
                if lengths.len() + repeat > total {
                    return Err("Bảng độ dài Huffman động vượt quá giới hạn".to_string());
                }
                lengths.resize(lengths.len() + repeat, prev);
            }
            17 => {
                let repeat = usize::try_from(reader.read_bits(3)?).unwrap_or(0) + 3;
                if lengths.len() + repeat > total {
                    return Err("Bảng độ dài Huffman động vượt quá giới hạn".to_string());
                }
                lengths.resize(lengths.len() + repeat, 0);
            }
            18 => {
                let repeat = usize::try_from(reader.read_bits(7)?).unwrap_or(0) + 11;
                if lengths.len() + repeat > total {
                    return Err("Bảng độ dài Huffman động vượt quá giới hạn".to_string());
                }
                lengths.resize(lengths.len() + repeat, 0);
            }
            _ => return Err("Ký hiệu độ dài Huffman động không hợp lệ".to_string()),
        }
    }
    if lengths.get(256).copied().unwrap_or(0) == 0 {
        return Err("Bảng Huffman động thiếu mã kết thúc khối (256)".to_string());
    }
    Ok((
        HuffmanTable::from_lengths(&lengths[..hlit])?,
        HuffmanTable::from_lengths(&lengths[hlit..])?,
    ))
}

fn decode_huffman_block(
    reader: &mut BitReader<'_>,
    litlen: &HuffmanTable,
    dist_tbl: &HuffmanTable,
    out: &mut Vec<u8>,
    member_start: usize,
    max_out: usize,
) -> Result<(), String> {
    loop {
        let sym = litlen.decode(reader)?;
        if sym < 256 {
            if out.len() >= max_out {
                return Err(format!(
                    "Dữ liệu giải nén vượt quá giới hạn {max_out} byte"
                ));
            }
            out.push(u8::try_from(sym).unwrap_or(0));
            continue;
        }
        if sym == 256 {
            return Ok(());
        }
        let len_idx = usize::from(sym - 257);
        let (&base_len, &extra_len) = match (LEN_BASE.get(len_idx), LEN_EXTRA.get(len_idx)) {
            (Some(b), Some(e)) => (b, e),
            _ => return Err("Mã độ dài LZ77 không hợp lệ".to_string()),
        };
        let extra = usize::try_from(reader.read_bits(extra_len)?).unwrap_or(0);
        let length = base_len + extra;

        let dist_sym = usize::from(dist_tbl.decode(reader)?);
        let (&base_dist, &extra_dist) = match (DIST_BASE.get(dist_sym), DIST_EXTRA.get(dist_sym)) {
            (Some(b), Some(e)) => (b, e),
            _ => return Err("Mã khoảng cách LZ77 không hợp lệ".to_string()),
        };
        let dist_extra = usize::try_from(reader.read_bits(extra_dist)?).unwrap_or(0);
        let dist = base_dist + dist_extra;

        let produced = out.len() - member_start;
        if dist == 0 || dist > produced {
            return Err("Khoảng cách LZ77 vượt ngoài cửa sổ đã giải nén".to_string());
        }
        let new_len = out
            .len()
            .checked_add(length)
            .ok_or_else(|| "Kích thước dữ liệu giải nén tràn số".to_string())?;
        if new_len > max_out {
            return Err(format!(
                "Dữ liệu giải nén vượt quá giới hạn {max_out} byte"
            ));
        }
        out.reserve(length);
        for _ in 0..length {
            let b = out[out.len() - dist];
            out.push(b);
        }
    }
}

fn inflate_deflate(
    reader: &mut BitReader<'_>,
    out: &mut Vec<u8>,
    member_start: usize,
    max_out: usize,
) -> Result<(), String> {
    loop {
        let bfinal = reader.read_bits(1)?;
        let btype = reader.read_bits(2)?;
        match btype {
            0 => {
                let hdr = reader.read_bytes(4)?;
                let len = u16::from_le_bytes([hdr[0], hdr[1]]);
                let nlen = u16::from_le_bytes([hdr[2], hdr[3]]);
                if (len ^ nlen) != 0xffff {
                    return Err("Khối lưu trữ DEFLATE không khớp kiểm tra LEN/NLEN".to_string());
                }
                let len_usize = usize::from(len);
                let new_len = out
                    .len()
                    .checked_add(len_usize)
                    .ok_or_else(|| "Kích thước dữ liệu giải nén tràn số".to_string())?;
                if new_len > max_out {
                    return Err(format!(
                        "Dữ liệu giải nén vượt quá giới hạn {max_out} byte"
                    ));
                }
                out.extend_from_slice(reader.read_bytes(len_usize)?);
            }
            1 => {
                let (litlen, dist) = fixed_tables()?;
                decode_huffman_block(reader, &litlen, &dist, out, member_start, max_out)?;
            }
            2 => {
                let (litlen, dist) = dynamic_tables(reader)?;
                decode_huffman_block(reader, &litlen, &dist, out, member_start, max_out)?;
            }
            _ => return Err("Kiểu khối DEFLATE không hợp lệ (BTYPE=3)".to_string()),
        }
        if bfinal == 1 {
            reader.align_byte();
            return Ok(());
        }
    }
}

fn doc_chuoi_nul(data: &[u8], start: usize) -> Result<usize, String> {
    let Some(rel) = data
        .get(start..)
        .and_then(|s| s.iter().position(|&b| b == 0))
    else {
        return Err("Header gzip bị cắt cụt (thiếu byte kết thúc chuỗi)".to_string());
    };
    Ok(start + rel + 1)
}

/// Giải nén luồng gzip (RFC 1952 + RFC 1951), hỗ trợ multi-member, kiểm tra CRC-32/ISIZE
/// và chặn zip-bomb bằng trần `max_out`.
pub fn giai_nen_gzip(raw: &[u8], max_out: usize) -> Result<Vec<u8>, String> {
    if raw.is_empty() {
        return Err("Dữ liệu gzip rỗng".to_string());
    }
    let mut out = Vec::new();
    let mut pos = 0_usize;

    while pos < raw.len() {
        let member_start_raw = pos;
        let hdr = raw
            .get(pos..pos + 10)
            .ok_or_else(|| "Header gzip bị cắt cụt".to_string())?;
        if hdr[0] != 0x1f || hdr[1] != 0x8b {
            return Err("Dữ liệu không đúng định dạng gzip (sai magic)".to_string());
        }
        if hdr[2] != 8 {
            return Err(format!("Phương thức nén gzip không hỗ trợ: {}", hdr[2]));
        }
        let flg = hdr[3];
        if (flg & 0xe0) != 0 {
            return Err("Header gzip chứa cờ dự trữ không hợp lệ".to_string());
        }
        pos += 10;

        // FEXTRA
        if (flg & 0x04) != 0 {
            let xlen_bytes = raw
                .get(pos..pos + 2)
                .ok_or_else(|| "Header gzip FEXTRA bị cắt cụt".to_string())?;
            let xlen = usize::from(u16::from_le_bytes([xlen_bytes[0], xlen_bytes[1]]));
            pos = pos
                .checked_add(2)
                .and_then(|p| p.checked_add(xlen))
                .ok_or_else(|| "Header gzip FEXTRA tràn số".to_string())?;
            if pos > raw.len() {
                return Err("Header gzip FEXTRA vượt biên dữ liệu".to_string());
            }
        }
        // FNAME
        if (flg & 0x08) != 0 {
            pos = doc_chuoi_nul(raw, pos)?;
        }
        // FCOMMENT
        if (flg & 0x10) != 0 {
            pos = doc_chuoi_nul(raw, pos)?;
        }
        // FHCRC
        if (flg & 0x02) != 0 {
            let hcrc_bytes = raw
                .get(pos..pos + 2)
                .ok_or_else(|| "Header gzip FHCRC bị cắt cụt".to_string())?;
            let expected = u16::from_le_bytes([hcrc_bytes[0], hcrc_bytes[1]]);
            let actual = (crc32_ieee(&raw[member_start_raw..pos]) & 0xffff) as u16;
            if expected != actual {
                return Err("Header gzip sai checksum FHCRC".to_string());
            }
            pos += 2;
        }

        let member_out_start = out.len();
        let mut reader = BitReader::new(raw, pos);
        inflate_deflate(&mut reader, &mut out, member_out_start, max_out)?;
        pos = reader.pos;

        let trailer = raw
            .get(pos..pos + 8)
            .ok_or_else(|| "Đuôi gzip (CRC-32/ISIZE) bị cắt cụt".to_string())?;
        let crc_expect = u32::from_le_bytes([trailer[0], trailer[1], trailer[2], trailer[3]]);
        let isize_expect = u32::from_le_bytes([trailer[4], trailer[5], trailer[6], trailer[7]]);
        pos += 8;

        let member_bytes = &out[member_out_start..];
        let crc_actual = crc32_ieee(member_bytes);
        if crc_actual != crc_expect {
            return Err("Dữ liệu gzip sai CRC-32".to_string());
        }
        let isize_actual = (member_bytes.len() & 0xffff_ffff) as u32;
        if isize_actual != isize_expect {
            return Err("Dữ liệu gzip sai độ dài ISIZE".to_string());
        }
    }

    Ok(out)
}

fn cat_chuoi_nul(field: &[u8]) -> &[u8] {
    let end = field.iter().position(|&b| b == 0).unwrap_or(field.len());
    &field[..end]
}

fn parse_octal(field: &[u8], ten: &str) -> Result<u64, String> {
    let raw = cat_chuoi_nul(field);
    let trimmed = std::str::from_utf8(raw)
        .map_err(|_| format!("Trường {ten} trong header tar không phải ASCII hợp lệ"))?
        .trim_matches(|c: char| c == ' ' || c == '\0');
    if trimmed.is_empty() {
        return Ok(0_u64);
    }
    u64::from_str_radix(trimmed, 8)
        .map_err(|_| format!("Trường {ten} trong header tar không phải số bát phân hợp lệ"))
}

fn kiem_checksum_tar(header: &[u8; 512]) -> Result<(), String> {
    let expected = parse_octal(&header[148..156], "chksum")?;
    let mut sum = 0_u64;
    for (i, &b) in header.iter().enumerate() {
        if (148..156).contains(&i) {
            sum += u64::from(b' ');
        } else {
            sum += u64::from(b);
        }
    }
    if sum != expected {
        return Err("Header tar sai checksum".to_string());
    }
    Ok(())
}

fn parse_pax_headers(payload: &[u8]) -> Result<(Option<String>, Option<u64>), String> {
    let mut pos = 0_usize;
    let mut pax_path = None;
    let mut pax_size = None;
    while pos < payload.len() {
        let rest = &payload[pos..];
        let Some(sp) = rest.iter().position(|&b| b == b' ') else {
            return Err("Bản ghi PAX header trong tar thiếu dấu cách".to_string());
        };
        let len_str = std::str::from_utf8(&rest[..sp])
            .map_err(|_| "Độ dài bản ghi PAX không hợp lệ".to_string())?;
        if len_str.is_empty() || !len_str.bytes().all(|b| b.is_ascii_digit()) {
            return Err("Độ dài bản ghi PAX không phải số nguyên".to_string());
        }
        let rec_len: usize = len_str
            .parse()
            .map_err(|_| "Độ dài bản ghi PAX không phải số nguyên".to_string())?;
        if rec_len <= sp + 2 || rec_len > payload.len() - pos {
            return Err("Bản ghi PAX header trong tar sai độ dài".to_string());
        }
        let rec = &rest[sp + 1..rec_len];
        let rec = rec.strip_suffix(b"\n").unwrap_or(rec);
        let Some(eq) = rec.iter().position(|&b| b == b'=') else {
            return Err("Bản ghi PAX header trong tar thiếu dấu '='".to_string());
        };
        let key = std::str::from_utf8(&rec[..eq])
            .map_err(|_| "Khoá PAX header không phải UTF-8 hợp lệ".to_string())?;
        let val = std::str::from_utf8(&rec[eq + 1..])
            .map_err(|_| "Giá trị PAX header không phải UTF-8 hợp lệ".to_string())?;
        match key {
            "path" => pax_path = Some(val.to_string()),
            "size" => {
                if val.is_empty() || !val.bytes().all(|b| b.is_ascii_digit()) {
                    return Err("Trường PAX size không phải số nguyên dương".to_string());
                }
                let sz: u64 = val
                    .parse()
                    .map_err(|_| "Trường PAX size không phải số nguyên dương".to_string())?;
                pax_size = Some(sz);
            }
            _ => {}
        }
        pos += rec_len;
    }
    Ok((pax_path, pax_size))
}

fn ten_tar_an_toan(ten: &str) -> Result<(), String> {
    if ten.contains('\0') || ten.contains('\\') || ten.starts_with('/') {
        return Err(format!("Đường dẫn không an toàn trong tarball: {ten:?}"));
    }
    if ten.split('/').any(|p| p == "." || p == "..") {
        return Err(format!("Đường dẫn không an toàn trong tarball: {ten:?}"));
    }
    Ok(())
}

fn tach_rel_module<'a>(ten_goc: &'a str, tien: &str) -> Option<&'a str> {
    ten_goc.strip_prefix(tien)
}

#[cfg(test)]
mod thu_tach_module {
    use super::tach_tar_module;

    fn tao_tar(ten_tep: &[&str]) -> Vec<u8> {
        let mut tar = Vec::new();
        for ten in ten_tep {
            let mut dau = [0_u8; 512];
            dau[..ten.len()].copy_from_slice(ten.as_bytes());
            dau[124..136].copy_from_slice(b"00000000002\0");
            dau[148..156].fill(b' ');
            dau[156] = b'0';
            let tong: u32 = dau.iter().map(|&b| u32::from(b)).sum();
            dau[148..156].copy_from_slice(format!("{tong:06o}\0 ").as_bytes());
            tar.extend_from_slice(&dau);
            tar.extend_from_slice(b"{}");
            tar.extend_from_slice(&[0; 510]);
        }
        tar.extend_from_slice(&[0; 1024]);
        tar
    }

    #[test]
    fn khong_tron_module_voi_ban_vi_du() {
        for boc in ["", "kho-gia/"] {
            let manifest = format!("{boc}modules/camera/manifest.json");
            let module = format!("{boc}modules/camera/module.py");
            let vi_du = format!("{boc}examples/modules/camera/manifest.json");
            let phu = format!("{boc}examples/modules/camera/phu.py");
            for ds in [
                [&vi_du[..], &phu, &manifest, &module],
                [&manifest[..], &module, &vi_du, &phu],
            ] {
                let tar = tao_tar(&ds);
                let tep = tach_tar_module(&tar, "modules", "camera").expect("module thật");
                assert_eq!(tep.len(), 2);
                assert!(tep.iter().any(|t| t.duong == "manifest.json"));
                assert!(tep.iter().any(|t| t.duong == "module.py"));
            }
        }
    }

    #[test]
    fn khong_nhan_thu_muc_boc_rieng_cua_module() {
        for ds in [
            [
                "tai-lieu/huong-dan.txt",
                "kho-gia/modules/camera/manifest.json",
                "kho-gia/modules/camera/module.py",
            ],
            [
                "kho-gia/modules/camera/manifest.json",
                "kho-gia/modules/camera/module.py",
                "tai-lieu/huong-dan.txt",
            ],
        ] {
            let tar = tao_tar(&ds);
            assert!(tach_tar_module(&tar, "modules", "camera").is_err());
        }
    }

    #[test]
    fn tep_ngoai_module_khong_lam_mat_thu_muc_boc() {
        let tar = tao_tar(&[
            "kho-gia/tai-lieu/huong-dan.txt",
            "kho-gia/modules/camera/manifest.json",
            "kho-gia/modules/camera/module.py",
        ]);
        let tep = tach_tar_module(&tar, "modules", "camera").expect("module có thư mục bọc");
        assert_eq!(tep.len(), 2);
        assert!(tep.iter().any(|t| t.duong == "manifest.json"));
        assert!(tep.iter().any(|t| t.duong == "module.py"));
    }

    #[test]
    fn thu_muc_boc_tinh_theo_ten_hieu_luc_cua_ca_thu_muc() {
        for ten in ["kho-gia", "kho-gia/", "tai-lieu/"] {
            let mut tar = tao_tar(&[
                ten,
                "kho-gia/modules/camera/manifest.json",
                "kho-gia/modules/camera/module.py",
            ]);
            tar.drain(512..1024);
            tar[124..136].copy_from_slice(b"00000000000\0");
            tar[148..156].fill(b' ');
            tar[156] = b'5';
            let tong: u32 = tar[..512].iter().map(|&b| u32::from(b)).sum();
            tar[148..156].copy_from_slice(format!("{tong:06o}\0 ").as_bytes());
            let kq = tach_tar_module(&tar, "modules", "camera");
            if ten == "tai-lieu/" {
                assert!(kq.is_err(), "{ten}");
            } else {
                let tep = kq.expect("thư mục bọc chung");
                assert_eq!(tep.len(), 2);
                assert_eq!(tep[0].duong, "manifest.json");
                assert_eq!(tep[1].duong, "module.py");
            }
        }
    }

    #[test]
    fn thu_muc_rong_khong_lam_mat_thu_muc_boc() {
        for ten in ["modules/camera", "modules/camera/"] {
            let mut tar = tao_tar(&[
                ten,
                "modules/modules/camera/manifest.json",
                "modules/modules/camera/module.py",
            ]);
            tar.drain(512..1024);
            tar[124..136].copy_from_slice(b"00000000000\0");
            tar[148..156].fill(b' ');
            tar[156] = b'5';
            let tong: u32 = tar[..512].iter().map(|&b| u32::from(b)).sum();
            tar[148..156].copy_from_slice(format!("{tong:06o}\0 ").as_bytes());
            let tep = tach_tar_module(&tar, "modules", "camera").expect("module có thư mục bọc");
            assert_eq!(tep.len(), 2);
            assert_eq!(tep[0].duong, "manifest.json");
            assert_eq!(tep[1].duong, "module.py");
        }
    }

    #[test]
    fn tep_doc_le_khong_lam_mat_thu_muc_boc() {
        let doc = "modules/camera/README.md";
        let manifest = "modules/modules/camera/manifest.json";
        let module = "modules/modules/camera/module.py";
        for ds in [[doc, manifest, module], [manifest, module, doc]] {
            let tar = tao_tar(&ds);
            let tep = tach_tar_module(&tar, "modules", "camera").expect("module có thư mục bọc");
            assert_eq!(tep.len(), 2);
            assert_eq!(tep[0].duong, "manifest.json");
            assert_eq!(tep[1].duong, "module.py");
        }
    }

    #[test]
    fn ten_gnu_va_pax_quyet_dinh_thu_muc_boc() {
        for loai in [b'L', b'x'] {
            for goc in ["kho-gia", "kho-khac"] {
                let ten = format!("{goc}/modules/camera/phu.py");
                let du_lieu = if loai == b'L' {
                    format!("{ten}\0")
                } else {
                    let ban_ghi = format!(" path={ten}\n");
                    format!("{}{ban_ghi}", ban_ghi.len() + 2)
                };
                let mut tar = tao_tar(&[
                    "metadata/ten",
                    "ten-tam/phu.py",
                    "kho-gia/modules/camera/manifest.json",
                    "kho-gia/modules/camera/module.py",
                ]);
                tar[124..136].copy_from_slice(format!("{:011o}\0", du_lieu.len()).as_bytes());
                tar[148..156].fill(b' ');
                tar[156] = loai;
                let tong: u32 = tar[..512].iter().map(|&b| u32::from(b)).sum();
                tar[148..156].copy_from_slice(format!("{tong:06o}\0 ").as_bytes());
                tar[512..512 + du_lieu.len()].copy_from_slice(du_lieu.as_bytes());
                let kq = tach_tar_module(&tar, "modules", "camera");
                if goc == "kho-khac" {
                    assert!(kq.is_err(), "{loai} {goc}");
                } else {
                    let tep = kq.expect("tên hiệu lực cùng gốc");
                    let ds: Vec<_> = tep.iter().map(|t| t.duong.as_str()).collect();
                    assert_eq!(ds, ["phu.py", "manifest.json", "module.py"]);
                }
            }
        }
    }

    #[test]
    fn tar_phai_du_hai_block_ket_thuc() {
        let tar = tao_tar(&["modules/camera/manifest.json", "modules/camera/module.py"]);
        assert!(tach_tar_module(&tar, "modules", "camera").is_ok());
        for thieu in [512, 1024] {
            let cut = &tar[..tar.len() - thieu];
            assert!(tach_tar_module(cut, "modules", "camera").is_err());
        }
    }
}

/// Tách các tệp thuộc `{thu_muc_goc}/{mod_id}/` từ byte archive tar đã giải nén.
///
/// Lưu ý về trùng tên: thư viện chuẩn Rust không kèm bảng Unicode NFC nên khoá phát hiện trùng
/// dùng `.to_lowercase()` kết hợp từ chối ký tự điều khiển, `\`, `\0` và đường dẫn chưa chuẩn hoá.
pub fn tach_tar_module(
    tar_bytes: &[u8],
    thu_muc_goc: &str,
    mod_id: &str,
) -> Result<Vec<TepTar>, String> {
    let goc_sach = thu_muc_goc.trim_matches('/');
    if goc_sach.is_empty() || mod_id.is_empty() {
        return Err("Thư mục gốc hoặc ID module không được rỗng".to_string());
    }
    let mut tien = format!("{goc_sach}/{mod_id}/");
    let mut thu_muc_boc: Option<String> = None;
    let mut co_manifest_goc = false;
    let mut co_module_goc = false;
    let mut thanh_vien = Vec::new();

    let mut off = 0_usize;
    let mut zero_blocks = 0_u8;
    let mut pax_path: Option<String> = None;
    let mut pax_size: Option<u64> = None;
    let mut gnu_long_name: Option<String> = None;

    let mut tep_ra: Vec<TepTar> = Vec::new();
    let mut da_thay: BTreeSet<String> = BTreeSet::new();
    let mut tong = 0_usize;

    loop {
        let header_slice = tar_bytes
            .get(off..off + 512)
            .ok_or_else(|| "Archive tar bị cắt cụt (thiếu header block)".to_string())?;
        let header: &[u8; 512] = header_slice
            .try_into()
            .map_err(|_| "Header block tar không đủ 512 byte".to_string())?;
        off += 512;

        if header.iter().all(|&b| b == 0) {
            zero_blocks += 1;
            if zero_blocks >= 2 {
                break;
            }
            continue;
        }
        zero_blocks = 0;

        kiem_checksum_tar(header)?;
        let typeflag = header[156];
        let hdr_size = parse_octal(&header[124..136], "size")?;
        let size_u64 = if matches!(typeflag, b'x' | b'g' | b'L') {
            hdr_size
        } else {
            pax_size.take().unwrap_or(hdr_size)
        };
        let size = usize::try_from(size_u64)
            .map_err(|_| "Kích thước tệp trong tar vượt phạm vi nền tảng".to_string())?;
        let padded = size
            .checked_add(511)
            .map(|n| (n / 512) * 512)
            .ok_or_else(|| "Kích thước đệm tar tràn số".to_string())?;
        let data_end = off
            .checked_add(size)
            .ok_or_else(|| "Vị trí dữ liệu tar tràn số".to_string())?;
        let next_off = off
            .checked_add(padded)
            .ok_or_else(|| "Vị trí kế tiếp tar tràn số".to_string())?;
        if next_off > tar_bytes.len() {
            return Err("Archive tar bị cắt cụt (thiếu dữ liệu thành viên)".to_string());
        }
        let payload = &tar_bytes[off..data_end];
        off = next_off;

        match typeflag {
            b'x' => {
                if size > TRAN_METADATA_TAR {
                    return Err("PAX header trong tar vượt trần 1 MiB".to_string());
                }
                let (p, s) = parse_pax_headers(payload)?;
                if p.is_some() {
                    pax_path = p;
                }
                if s.is_some() {
                    pax_size = s;
                }
                continue;
            }
            b'g' => {
                if size > TRAN_METADATA_TAR {
                    return Err("PAX global header trong tar vượt trần 1 MiB".to_string());
                }
                let _ = parse_pax_headers(payload)?;
                continue;
            }
            b'L' => {
                if size > TRAN_METADATA_TAR {
                    return Err("GNU LongName trong tar vượt trần 1 MiB".to_string());
                }
                let ten = std::str::from_utf8(cat_chuoi_nul(payload))
                    .map_err(|_| "GNU LongName trong tar không phải UTF-8 hợp lệ".to_string())?;
                gnu_long_name = Some(ten.to_string());
                continue;
            }
            b'0' | 0 | b'5' => {}
            b'1' | b'2' => {
                return Err("Tarball chứa symlink hoặc hardlink — từ chối".to_string());
            }
            b'3' | b'4' | b'6' => {
                return Err("Tarball chứa thiết bị hoặc FIFO — từ chối".to_string());
            }
            _ => {
                return Err(format!(
                    "Tarball chứa loại mục không được phép (typeflag={typeflag})"
                ));
            }
        }

        let ten_goc = if let Some(p) = pax_path.take() {
            gnu_long_name.take();
            p
        } else if let Some(l) = gnu_long_name.take() {
            l
        } else {
            let name = std::str::from_utf8(cat_chuoi_nul(&header[0..100]))
                .map_err(|_| "Tên thành viên tar không phải UTF-8 hợp lệ".to_string())?;
            let la_ustar = header[257..263] == *b"ustar\0";
            let prefix = if la_ustar {
                std::str::from_utf8(cat_chuoi_nul(&header[345..500]))
                    .map_err(|_| "Tiền tố ustar tar không phải UTF-8 hợp lệ".to_string())?
            } else {
                ""
            };
            if prefix.is_empty() {
                name.to_string()
            } else {
                format!("{prefix}/{name}")
            }
        };

        // Kiểm tra an toàn trên MỌI thành viên của tarball, kể cả ngoài thư mục module.
        ten_tar_an_toan(&ten_goc)?;

        // Chỉ nhận thư mục bọc chung cho mọi thành viên thực.
        let dau = match ten_goc.split_once('/') {
            Some((dau, _)) => dau,
            None if typeflag == b'5' => ten_goc.as_str(),
            None => "",
        };
        match &mut thu_muc_boc {
            None => thu_muc_boc = Some(dau.to_string()),
            Some(goc) if goc != dau => goc.clear(),
            _ => {}
        }
        if typeflag != b'5' {
            match tach_rel_module(&ten_goc, &tien) {
                Some("manifest.json") => co_manifest_goc = true,
                Some("module.py") => co_module_goc = true,
                _ => {}
            }
        }
        if co_manifest_goc && co_module_goc {
            thu_muc_boc = Some(String::new());
        }
        if typeflag == b'5' {
            continue;
        }
        thanh_vien.push((ten_goc, size, payload));
    }

    if let Some(goc) = thu_muc_boc.filter(|g| !g.is_empty()) {
        tien = format!("{goc}/{tien}");
    }
    for (ten_goc, size, payload) in thanh_vien {

        let Some(rel) = tach_rel_module(&ten_goc, &tien) else {
            continue;
        };
        if rel.is_empty()
            || rel.starts_with('/')
            || rel.ends_with('/')
            || rel.contains('\\')
            || rel.contains('\0')
            || rel.chars().any(char::is_control)
            || rel.split('/').any(|p| p.is_empty() || p == "." || p == "..")
        {
            return Err(format!("Đường dẫn không an toàn trong module: {rel:?}"));
        }

        let khoa_chuan = rel.to_lowercase();
        if !da_thay.insert(khoa_chuan) {
            return Err(format!("Tên tệp trùng nhau trong module: {rel:?}"));
        }

        if size > TRAN_BLOB {
            return Err(format!("Tệp {rel:?} lớn {size} byte, vượt trần {TRAN_BLOB}"));
        }
        tong = tong
            .checked_add(size)
            .ok_or_else(|| "Tổng dung lượng module tràn số".to_string())?;
        if tong > TRAN_TONG {
            return Err(format!(
                "Tổng dung lượng {tong} byte vượt trần {TRAN_TONG}"
            ));
        }
        if tep_ra.len() + 1 > TRAN_TEP {
            return Err(format!(
                "Module có nhiều hơn {TRAN_TEP} tệp, vượt trần {TRAN_TEP}"
            ));
        }

        tep_ra.push(TepTar {
            duong: rel.to_string(),
            noi_dung: payload.to_vec(),
        });
    }

    if tep_ra.is_empty() {
        return Err(format!("Không tìm thấy thư mục {tien} trong tarball"));
    }
    let co_manifest = tep_ra.iter().any(|t| t.duong == "manifest.json");
    let co_module_py = tep_ra.iter().any(|t| t.duong == "module.py");
    if !co_manifest || !co_module_py {
        return Err("Module phải có manifest.json và module.py ở gốc thư mục".to_string());
    }

    Ok(tep_ra)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn giai_hex(s: &str) -> Vec<u8> {
        let mut out = Vec::with_capacity(s.len() / 2);
        let bytes = s.as_bytes();
        let mut i = 0;
        while i + 1 < bytes.len() {
            let cap = std::str::from_utf8(&bytes[i..i + 2]).expect("hex utf8");
            out.push(u8::from_str_radix(cap, 16).expect("byte hex"));
            i += 2;
        }
        out
    }

    fn ghi_header_tar(name: &str, typeflag: u8, size: usize) -> [u8; 512] {
        let mut h = [0_u8; 512];
        let nb = name.as_bytes();
        h[..nb.len()].copy_from_slice(nb);
        h[100..108].copy_from_slice(b"0000644\0");
        h[108..116].copy_from_slice(b"0000000\0");
        h[116..124].copy_from_slice(b"0000000\0");
        let sz_str = format!("{size:011o}\0");
        h[124..136].copy_from_slice(sz_str.as_bytes());
        h[136..148].copy_from_slice(b"00000000000\0");
        h[148..156].fill(b' ');
        h[156] = typeflag;
        h[257..263].copy_from_slice(b"ustar\0");
        h[263..265].copy_from_slice(b"00");
        let sum: u64 = h.iter().map(|&b| u64::from(b)).sum();
        let chk = format!("{sum:06o}\0 ");
        h[148..156].copy_from_slice(chk.as_bytes());
        h
    }

    fn them_muc_tar(buf: &mut Vec<u8>, name: &str, typeflag: u8, data: &[u8]) {
        buf.extend_from_slice(&ghi_header_tar(name, typeflag, data.len()));
        buf.extend_from_slice(data);
        let rem = data.len() % 512;
        if rem != 0 {
            buf.resize(buf.len() + (512 - rem), 0);
        }
    }

    #[test]
    fn giai_nen_stored_fixed_dynamic_multi_va_flags_tu_python() {
        // BTYPE=0 (stored) sinh từ Python zlib
        let stored = giai_hex(
            "1f8b0800000000000403012400dbff73746f72656420626c6f636b2074657374207061796c6f6164203031323334353637383902c3a2fb24000000",
        );
        assert_eq!(
            giai_nen_gzip(&stored, 1024).expect("stored ok"),
            b"stored block test payload 0123456789"
        );

        // BTYPE=1 (fixed Huffman) sinh từ Python zlib Z_FIXED
        let fixed = giai_hex(
            "1f8b0800000000000403cb48cdc9c95748cbac484d51c8284d4bcb4dcc5328cf2fca495154c8c094520400e67653c92f000000",
        );
        assert_eq!(
            giai_nen_gzip(&fixed, 1024).expect("fixed ok"),
            b"hello fixed huffman world! hello fixed huffman!"
        );

        // Multi-member gzip
        let multi = giai_hex(
            "1f8b08000000000002ff2bc848ccd335d40500dbd21f59070000001f8b08000000000002ff2bc848ccd3350200cded8c3a06000000",
        );
        assert_eq!(
            giai_nen_gzip(&multi, 1024).expect("multi ok"),
            b"phan-1-phan-2"
        );

        // Header có đủ FEXTRA | FNAME | FCOMMENT | FHCRC
        let flags = giai_hex(
            "1f8b081e0000000000ff0600414202005859746573742e62696e00636f6d6d656e742068657265009da1cb484d4c492d5248cb494c2f56c8cf560400ffa18c5610000000",
        );
        assert_eq!(
            giai_nen_gzip(&flags, 1024).expect("flags ok"),
            b"header flags ok!"
        );

        // Chặn zip-bomb
        assert!(giai_nen_gzip(&fixed, 10).is_err());

        // Sai CRC-32
        let mut bad_crc = stored.clone();
        let n = bad_crc.len();
        bad_crc[n - 8] ^= 0xff;
        assert!(giai_nen_gzip(&bad_crc, 1024).is_err());
    }

    #[test]
    fn giai_nen_va_tach_tarball_python_dynamic_huffman() {
        let gz = giai_hex(
            "1f8b08000000000002ffedd65b4fdb301407f03ce7531cbc1736d134b716e85ba5f2b897893784223771124362578eadadabfadd39690be33631c4547639bf97f41c3b7125e72f477f55c20c8c58e84118c5493a1a1f9f9cf2795e88f267f5b0d5856b44372c44ab07580c5bae64293a1b5c755a794f84689ca69b2b7a7c0de3e3bbb16d3f4ea224f520f4f6c075961b5cdefb3fad982cd884dd6e253b6256286cccb08145ab33cb77256cf71dbb8de6129b560a95c9bcc64e2539ceac5ddeb71dded3dfbc19b77af7786cd45c55584df1e7a2ee07e7bc5f2b0ac220ece71ba75595e5dc65b554359b5c5c6293cb4c556ed9ffab15c337adca0cef87d66b8fbc99fe2df9df3482c5f2f9355eca7f94c68ff21fc763caff5e7c80e247b47ddc65c0ec1e7e9cf8808cb0ce2858317dcd26706e9c3802d676986160b5681a0da5d12d144bc55b9943edca12038a4f3041f5fd80c12748d63e65ec9fcf7fe7e6437c1f16c204f69b7d75feef8ddd9eff713aa2fcefc376dba0914a40e4dfafe20755e2d3ccf79af9a7e5ffcbd974f6f92c688b5f5ce3a5fce379ff30ffd178948494ff7d9095d2461460b4b6504afc06a033911042082184104208218410420821e46f7603d301c1cf00280000",
        );
        let tar = giai_nen_gzip(&gz, TRAN_TONG).expect("dynamic huffman ok");
        let files = tach_tar_module(&tar, "modules", "demo-mod").expect("tach tar ok");
        assert_eq!(files.len(), 3);
        assert_eq!(files[0].duong, "manifest.json");
        assert_eq!(files[1].duong, "module.py");
        assert_eq!(files[2].duong, "sub/helper.txt");
        assert_eq!(files[2].noi_dung.len(), 140 * 3);
    }

    #[test]
    fn tach_tar_gnu_longname_va_pax() {
        let gz_long = giai_hex(
            "1f8b08000000000002ffedd4310e82301480e11ea51780965a8b6e1e804ba05425202558a3c757e3601c48583031fedfd2beaecdff5295aa4d11ba4351778d98877e193bb5b1effbeb3dcf97999085f882cb39968394e24f856be78764f07d4874661676e9f2d5badcee2abf1f9bd5295497d69f55e54f21790caa9c486d2752fbbaf569bc4581dfffff67d4cedad1fe75663ffb37ce382ba4a6ffd9b58fd52ffb321e6568a8010000000000000000000000e0f7dc01ffb31bfe00280000",
        );
        let mut tar = giai_nen_gzip(&gz_long, TRAN_TONG).expect("gnu long ok");
        // Bỏ toàn bộ các block zero đệm cuối của tarfile Python (10 KiB) rồi thêm manifest.json + module.py
        while tar.len() >= 512 && tar[tar.len() - 512..].iter().all(|&b| b == 0) {
            tar.truncate(tar.len() - 512);
        }
        them_muc_tar(&mut tar, "owner-repo-0123456789abcdef0123456789abcdef01234567/modules/demo-mod/manifest.json", b'0', b"{}");
        them_muc_tar(&mut tar, "owner-repo-0123456789abcdef0123456789abcdef01234567/modules/demo-mod/module.py", b'0', b"");
        tar.resize(tar.len() + 1024, 0);
        let files = tach_tar_module(&tar, "modules", "demo-mod").expect("longname ok");
        assert!(files.iter().any(|f| f.duong.ends_with("/file.txt")));

        // PAX header
        let mut pax_tar = Vec::new();
        let pax_path = "owner-repo-abc/modules/demo-mod/manifest.json";
        let rec_body = format!(" path={pax_path}\n");
        let rec_len = rec_body.len() + 2;
        let rec = format!("{rec_len}{rec_body}");
        them_muc_tar(&mut pax_tar, "PaxHeader/m", b'x', rec.as_bytes());
        them_muc_tar(&mut pax_tar, "placeholder", b'0', b"{\"ok\":true}");
        them_muc_tar(&mut pax_tar, "owner-repo-abc/modules/demo-mod/module.py", b'0', b"pass");
        pax_tar.resize(pax_tar.len() + 1024, 0);
        let pf = tach_tar_module(&pax_tar, "modules", "demo-mod").expect("pax ok");
        assert_eq!(pf.len(), 2);
        assert_eq!(pf[0].duong, "manifest.json");
    }

    #[test]
    fn tach_tar_chan_symlink_traversal_trung_ten_va_cat_cut() {
        let mut sym = Vec::new();
        them_muc_tar(&mut sym, "owner-repo/README.md", b'2', b"");
        sym.resize(sym.len() + 1024, 0);
        assert!(tach_tar_module(&sym, "modules", "demo").is_err());

        let mut trav = Vec::new();
        them_muc_tar(&mut trav, "owner-repo/../evil", b'0', b"x");
        trav.resize(trav.len() + 1024, 0);
        assert!(tach_tar_module(&trav, "modules", "demo").is_err());

        let mut dup = Vec::new();
        them_muc_tar(&mut dup, "owner-repo/modules/demo/manifest.json", b'0', b"{}");
        them_muc_tar(&mut dup, "owner-repo/modules/demo/Manifest.JSON", b'0', b"{}");
        them_muc_tar(&mut dup, "owner-repo/modules/demo/module.py", b'0', b"");
        dup.resize(dup.len() + 1024, 0);
        assert!(tach_tar_module(&dup, "modules", "demo").is_err());

        // Cắt cụt archive
        let mut trunc = Vec::new();
        them_muc_tar(&mut trunc, "owner-repo/modules/demo/manifest.json", b'0', b"{}");
        trunc.truncate(200);
        assert!(tach_tar_module(&trunc, "modules", "demo").is_err());
    }
}
