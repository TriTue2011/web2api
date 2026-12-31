//! Khung tin của cổng Muse (protobuf). Chỉ tám kiểu tin nhỏ nên viết tay, không thêm bộ sinh mã.
//!
//! `NoiseTransportFrame{chunk_id, chunk_index, total_chunks, payload}` → `ServiceRequest{service, payload}` (gửi) hoặc
//! `ServiceResponse{payload}` (nhận) → `ServiceFrame{stream_id, request | response | body_chunk | reset}`.

use std::collections::HashMap;

/// Phần dữ liệu mỗi mảnh, chừa chỗ cho đầu khung trong một tin Noise. Cùng số với ứng dụng web của Muse.
const MANH: usize = 65_489;
const TOI_DA_MANH: u64 = 256;
const TOI_DA_GHEP: usize = 16;
const TOI_DA_BYTE: usize = 16 * 1024 * 1024;

fn varint(mut v: u64, ra: &mut Vec<u8>) {
    while v >= 0x80 {
        ra.push((v & 0x7f) as u8 | 0x80);
        v >>= 7;
    }
    ra.push(v as u8);
}

fn so(truong: u32, v: u64, ra: &mut Vec<u8>) {
    varint(u64::from(truong) << 3, ra);
    varint(v, ra);
}

fn byte(truong: u32, v: &[u8], ra: &mut Vec<u8>) {
    varint(u64::from(truong) << 3 | 2, ra);
    varint(v.len() as u64, ra);
    ra.extend_from_slice(v);
}

enum GiaTri<'a> {
    So(u64),
    Byte(&'a [u8]),
}

fn doc_varint(b: &mut &[u8]) -> Option<u64> {
    let mut v = 0_u64;
    for i in 0..10 {
        let (&x, con) = b.split_first()?;
        *b = con;
        v |= u64::from(x & 0x7f) << (7 * i);
        if x & 0x80 == 0 {
            return Some(v);
        }
    }
    None
}

/// Mọi trường của một tin; `None` khi tin hỏng.
fn doc(mut b: &[u8]) -> Option<Vec<(u32, GiaTri<'_>)>> {
    let mut ra = Vec::new();
    while !b.is_empty() {
        let the = doc_varint(&mut b)?;
        let truong = u32::try_from(the >> 3).ok()?;
        let dai = match the & 7 {
            0 => {
                ra.push((truong, GiaTri::So(doc_varint(&mut b)?)));
                continue;
            }
            1 => 8,
            2 => usize::try_from(doc_varint(&mut b)?).ok()?,
            5 => 4,
            _ => return None,
        };
        let v = b.get(..dai)?;
        b = &b[dai..];
        if the & 7 == 2 {
            ra.push((truong, GiaTri::Byte(v)));
        }
    }
    Some(ra)
}

/// Yêu cầu tới dịch vụ `daemon` (số 0) trên luồng `luong`, đã chia mảnh, chưa mã hoá.
pub fn yeu_cau(luong: u64, dong_tu: &str, duong: &str, than: Option<&[u8]>) -> Vec<Vec<u8>> {
    let mut yc = Vec::new();
    byte(1, dong_tu.as_bytes(), &mut yc);
    byte(2, duong.as_bytes(), &mut yc);
    let ma = format!("{:032x}", rand::random::<u128>());
    for (k, v) in [("x-request-id", ma.as_str())].into_iter().chain(than.map(|_| ("content-type", "application/json"))) {
        let mut h = Vec::new();
        byte(1, k.as_bytes(), &mut h);
        byte(2, v.as_bytes(), &mut h);
        byte(3, &h, &mut yc);
    }
    if let Some(t) = than {
        byte(4, t, &mut yc);
    }
    so(5, 1, &mut yc);
    let mut khung = Vec::new();
    so(1, luong, &mut khung);
    byte(2, &yc, &mut khung);
    let mut ngoai = Vec::new();
    byte(2, &khung, &mut ngoai);

    let ma = rand::random::<u64>();
    let tong = ngoai.len().div_ceil(MANH);
    ngoai
        .chunks(MANH)
        .enumerate()
        .map(|(i, m)| {
            let mut f = Vec::with_capacity(m.len() + 32);
            so(1, ma, &mut f);
            so(2, i as u64, &mut f);
            so(3, tong as u64, &mut f);
            byte(4, m, &mut f);
            f
        })
        .collect()
}

#[derive(Debug, PartialEq, Eq)]
pub enum Tin {
    /// `trang_thai` chỉ có ở khung mở đầu câu trả lời.
    Than { trang_thai: Option<u16>, than: Vec<u8>, het: bool },
    Ngat,
}

/// Ghép mảnh rồi đọc khung trả lời.
#[derive(Default)]
pub struct Ghep {
    dang: HashMap<u64, Vec<Option<Vec<u8>>>>,
}

impl Ghep {
    /// `Ok(None)` khi còn thiếu mảnh hoặc khung không phải câu trả lời; `Err` khi khung hỏng.
    pub fn nap(&mut self, ro: &[u8]) -> Result<Option<(u64, Tin)>, ()> {
        let (mut ma, mut thu, mut tong, mut manh) = (0, 0, 0, &[][..]);
        for t in doc(ro).ok_or(())? {
            match t {
                (1, GiaTri::So(v)) => ma = v,
                (2, GiaTri::So(v)) => thu = v,
                (3, GiaTri::So(v)) => tong = v,
                (4, GiaTri::Byte(b)) => manh = b,
                _ => {}
            }
        }
        if tong <= 1 {
            return doc_tra_loi(manh);
        }
        if tong > TOI_DA_MANH || thu >= tong || (self.dang.len() >= TOI_DA_GHEP && !self.dang.contains_key(&ma)) {
            return Err(());
        }
        let ds = self.dang.entry(ma).or_insert_with(|| vec![None; tong as usize]);
        let o = ds.get_mut(thu as usize).filter(|o| o.is_none()).ok_or(())?;
        *o = Some(manh.to_vec());
        if self.dang.values().flatten().flatten().map(Vec::len).sum::<usize>() > TOI_DA_BYTE {
            return Err(());
        }
        if self.dang[&ma].iter().any(Option::is_none) {
            return Ok(None);
        }
        let du: Vec<u8> = self.dang.remove(&ma).into_iter().flatten().flatten().flatten().collect();
        doc_tra_loi(&du)
    }
}

fn doc_tra_loi(b: &[u8]) -> Result<Option<(u64, Tin)>, ()> {
    let mut luong = 0;
    let mut tin = None;
    for (_, g) in doc(b).ok_or(())?.into_iter().filter(|(t, _)| *t == 1) {
        let GiaTri::Byte(khung) = g else { return Err(()) };
        for t in doc(khung).ok_or(())? {
            match t {
                (1, GiaTri::So(v)) => luong = v,
                (3, GiaTri::Byte(b)) => {
                    // Khung mở đầu bắt buộc có «status»: thiếu thì là khung hỏng,
                    // không tự điền mã 0 rồi báo khách «trả mã 0».
                    let (mut st, mut than, mut het) = (None, Vec::new(), false);
                    for t in doc(b).ok_or(())? {
                        match t {
                            (1, GiaTri::So(v)) => st = Some(u16::try_from(v).map_err(|_| ())?),
                            (3, GiaTri::Byte(b)) => than = b.to_vec(),
                            (4, GiaTri::So(v)) => het = v != 0,
                            _ => {}
                        }
                    }
                    tin = Some(Tin::Than { trang_thai: Some(st.ok_or(())?), than, het });
                }
                (4, GiaTri::Byte(b)) => {
                    let (mut than, mut het) = (Vec::new(), false);
                    for t in doc(b).ok_or(())? {
                        match t {
                            (1, GiaTri::Byte(b)) => than = b.to_vec(),
                            (2, GiaTri::So(v)) => het = v != 0,
                            _ => {}
                        }
                    }
                    tin = Some(Tin::Than { trang_thai: None, than, het });
                }
                (5, _) => tin = Some(Tin::Ngat),
                _ => {}
            }
        }
    }
    Ok(tin.map(|t| (luong, t)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn khung_tra_loi(trang_thai: Option<u64>) -> Vec<u8> {
        let mut phan_hoi = Vec::new();
        if let Some(st) = trang_thai {
            so(1, st, &mut phan_hoi);
        }
        byte(3, b"x", &mut phan_hoi);
        so(4, 1, &mut phan_hoi);
        let mut khung = Vec::new();
        so(1, 7, &mut khung);
        byte(3, &phan_hoi, &mut khung);
        let mut ngoai = Vec::new();
        byte(1, &khung, &mut ngoai);
        // Ghep::nap nhận khung mảnh Noise chứ không nhận thẳng ServiceResponse:
        // bọc đủ một mảnh để khung thiếu status thật sự tới doc_tra_loi.
        let mut manh = Vec::new();
        so(1, 1, &mut manh);
        so(2, 0, &mut manh);
        so(3, 1, &mut manh);
        byte(4, &ngoai, &mut manh);
        manh
    }

    #[test]
    fn khung_mo_dau_thieu_trang_thai_la_khung_hong() {
        assert_eq!(Ghep::default().nap(&khung_tra_loi(None)), Err(()));
        assert_eq!(
            Ghep::default().nap(&khung_tra_loi(Some(200))),
            Ok(Some((7, Tin::Than { trang_thai: Some(200), than: b"x".to_vec(), het: true })))
        );
    }
}
