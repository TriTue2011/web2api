//! Gỡ thông tin ẩn trong ảnh (vị trí GPS, tên máy, giờ chụp, ảnh phụ kèm theo) trước khi ảnh rời máy chủ.
//!
//! Đi theo cấu trúc tệp và chỉ giữ những khối cần để HIỆN ảnh, nên loại thông tin ẩn mới cũng bị bỏ mà không phải kể tên. Điểm ảnh
//! giữ nguyên từng byte. Chiều xoay của ảnh JPEG được giữ, nếu không ảnh chụp bằng điện thoại sẽ nằm ngang.

use crate::anh_ai::yeu_cau::kieu_anh;

/// Khối PNG cần để hiện ảnh, gồm ảnh động. Khối «quan trọng» của chuẩn PNG nhận ra bằng chữ hoa ở đầu tên.
const PNG_GIU: &[&[u8]] = &[b"tRNS", b"gAMA", b"cHRM", b"sRGB", b"iCCP", b"sBIT", b"cICP", b"bKGD", b"acTL", b"fcTL", b"fdAT"];

/// `Err` = ảnh có dấu hiệu mang thông tin ẩn mà không gỡ được. Ảnh sạch hoặc không phải ảnh thì trả nguyên.
pub fn go(du: Vec<u8>) -> Result<Vec<u8>, &'static str> {
    let sach = match kieu_anh(&du) {
        Some("image/jpeg") => jpeg(&du),
        Some("image/png") => png(&du),
        Some("image/webp") => webp(&du),
        Some(_) => None,
        // Ảnh điện thoại dạng HEIC/AVIF và TIFF: thông tin ẩn nằm lẫn trong bảng con trỏ, gỡ nhầm là hỏng ảnh.
        None if du.get(4..8) == Some(b"ftyp") || du.starts_with(b"II*\0") || du.starts_with(b"MM\0*") => {
            return if co_dau_an(&du) { Err("Ảnh dạng này có thông tin ẩn (vị trí, máy chụp) mà máy chủ chưa gỡ được. Hãy đổi sang JPEG hoặc PNG rồi gửi lại.") } else { Ok(du) };
        }
        None => return Ok(du),
    };
    match sach {
        Some(s) => Ok(s),
        None if co_dau_an(&du) => Err("Ảnh bị hỏng và có thông tin ẩn (vị trí, máy chụp) không gỡ được. Hãy lưu lại ảnh rồi gửi."),
        None => Ok(du),
    }
}

fn co_dau_an(du: &[u8]) -> bool {
    let co = |mau: &[u8]| du.windows(mau.len()).any(|w| w == mau);
    co(b"Exif") || co(b"eXIf") || co(b"EXIF") || co(b"ns.adobe.com/xap")
}

fn so_be(b: &[u8]) -> usize {
    b.iter().fold(0, |a, x| (a << 8) | usize::from(*x))
}

/// Chiều xoay (2–8) trong khối EXIF; 1 hoặc không có thì không cần giữ.
fn chieu_xoay(tiff: &[u8]) -> Option<u8> {
    let be = tiff.starts_with(b"MM");
    let so = |tu: usize, n: usize| -> Option<usize> {
        let b = tiff.get(tu..tu.checked_add(n)?)?;
        Some(if be { so_be(b) } else { b.iter().rev().fold(0, |a, x| (a << 8) | usize::from(*x)) })
    };
    let ifd = so(4, 4)?;
    (0..so(ifd, 2)?.min(200)).map(|i| ifd + 2 + i * 12).find(|o| so(*o, 2) == Some(0x0112)).and_then(|o| so(o + 8, 2)).and_then(|v| u8::try_from(v).ok()).filter(|v| (2..=8).contains(v))
}

fn jpeg(du: &[u8]) -> Option<Vec<u8>> {
    let mut ra = du.get(..2)?.to_vec();
    let mut i = 2;
    loop {
        if *du.get(i)? != 0xff {
            return None;
        }
        while *du.get(i)? == 0xff {
            i += 1;
        }
        let ma = du[i];
        i += 1;
        // Hết ảnh: phần nối đuôi (ảnh phụ, đoạn phim của ảnh động) bỏ đi.
        if ma == 0xd9 {
            ra.extend([0xff, 0xd9]);
            return Some(ra);
        }
        let dai = so_be(du.get(i..i + 2)?);
        let khoi = du.get(i..i.checked_add(dai)?)?;
        let trong = khoi.get(2..)?;
        i += dai;
        let giu = match ma {
            0xe0 if trong.starts_with(b"JFIF\0") && trong.len() >= 14 => {
                // Giữ phiên bản và mật độ điểm ảnh, bỏ ảnh thu nhỏ.
                ra.extend([0xff, 0xe0, 0, 16]);
                ra.extend_from_slice(&trong[..12]);
                ra.extend([0, 0]);
                false
            }
            0xe0 => trong.starts_with(b"JFIF"),
            0xe2 => trong.starts_with(b"ICC_PROFILE"),
            0xee => trong.starts_with(b"Adobe"),
            0xe1..=0xef | 0xfe => false,
            _ => true,
        };
        if giu {
            ra.extend([0xff, ma]);
            ra.extend_from_slice(khoi);
        } else if ma == 0xe1
            && let Some(x) = trong.strip_prefix(b"Exif\0\0").and_then(chieu_xoay)
        {
            // Khối EXIF mới chỉ có một mục: chiều xoay.
            ra.extend_from_slice(b"\xff\xe1\x00\x22Exif\0\0MM\0*\0\0\0\x08\0\x01\x01\x12\0\x03\0\0\0\x01\0");
            ra.extend([x, 0, 0, 0, 0, 0, 0]);
        }
        if ma == 0xda {
            // Dữ liệu điểm ảnh: chạy tới dấu tiếp theo (bỏ qua byte đệm FF00 và dấu khởi động lại).
            let dau = i;
            while !(*du.get(i)? == 0xff && !matches!(du.get(i + 1)?, 0x00 | 0xd0..=0xd7 | 0xff)) {
                i += 1;
            }
            ra.extend_from_slice(&du[dau..i]);
        }
    }
}

fn png(du: &[u8]) -> Option<Vec<u8>> {
    let mut ra = du.get(..8)?.to_vec();
    let mut i = 8_usize;
    loop {
        let dai = so_be(du.get(i..i + 4)?);
        let ten = du.get(i + 4..i + 8)?;
        let khoi = du.get(i..i.checked_add(dai)?.checked_add(12)?)?;
        i += khoi.len();
        if ten[0].is_ascii_uppercase() || PNG_GIU.contains(&ten) {
            ra.extend_from_slice(khoi);
        }
        if ten == b"IEND" {
            return Some(ra);
        }
    }
}

fn webp(du: &[u8]) -> Option<Vec<u8>> {
    let so_le = |b: &[u8]| b.iter().rev().fold(0_usize, |a, x| (a << 8) | usize::from(*x));
    let het = so_le(du.get(4..8)?).checked_add(8)?;
    let du = du.get(..het)?;
    let mut ra = du.get(..12)?.to_vec();
    let mut i = 12_usize;
    while i < du.len() {
        let ten = du.get(i..i + 4)?;
        let dai = so_le(du.get(i + 4..i + 8)?);
        let het = i.checked_add(8)?.checked_add(dai)?;
        // Khối lẻ có một byte đệm; khối cuối của vài bộ ghi thiếu byte này.
        let khoi = du.get(i..het)?;
        i = het + dai % 2;
        if !matches!(ten, b"VP8 " | b"VP8L" | b"VP8X" | b"ALPH" | b"ANIM" | b"ANMF" | b"ICCP") {
            continue;
        }
        let dau = ra.len();
        ra.extend_from_slice(khoi);
        if dai % 2 == 1 {
            ra.push(0);
        }
        if ten == b"VP8X" {
            // Cờ «có EXIF», «có XMP» phải tắt theo.
            *ra.get_mut(dau + 8)? &= !0x0c;
        }
    }
    let dai = u32::try_from(ra.len() - 8).ok()?.to_le_bytes();
    ra[4..8].copy_from_slice(&dai);
    Some(ra)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn khoi_jpeg(ma: u8, du: &[u8]) -> Vec<u8> {
        let mut r = vec![0xff, ma];
        r.extend(u16::try_from(du.len() + 2).expect("ngắn").to_be_bytes());
        r.extend_from_slice(du);
        r
    }

    fn exif(xoay: u8) -> Vec<u8> {
        // Little-endian, hai mục: chiều xoay rồi con trỏ GPS.
        let mut r = b"Exif\0\0II*\0\x08\0\0\0\x02\0\x12\x01\x03\0\x01\0\0\0".to_vec();
        r.extend([xoay, 0, 0, 0]);
        r.extend_from_slice(b"\x25\x88\x04\0\x01\0\0\0\x30\0\0\0\0\0\0\0VI-DO-NHA");
        r
    }

    #[test]
    fn jpeg_bo_vi_tri_giu_chieu_xoay_va_diem_anh() {
        let anh = [
            &[0xff, 0xd8][..],
            &khoi_jpeg(0xe0, b"JFIF\0abc"),
            &khoi_jpeg(0xe1, &exif(6)),
            &khoi_jpeg(0xe1, b"http://ns.adobe.com/xap/1.0/\0VI-DO-NHA"),
            &khoi_jpeg(0xed, b"Photoshop ten-chu-nha"),
            &khoi_jpeg(0xfe, b"ghi chu"),
            &khoi_jpeg(0xdb, b"bang"),
            &khoi_jpeg(0xda, b"quet"),
            &[1, 2, 0xff, 0x00, 3, 0xff, 0xd0, 4],
            &khoi_jpeg(0xda, b"quet2"),
            &[5, 6, 0xff, 0xd9],
            b"PHIM-PHU",
        ]
        .concat();
        let ra = go(anh).expect("gỡ được");
        let mut xoay = b"Exif\0\0MM\0*\0\0\0\x08\0\x01\x01\x12\0\x03\0\0\0\x01\0".to_vec();
        xoay.extend([6, 0, 0, 0, 0, 0, 0]);
        let dung = [
            &[0xff, 0xd8][..],
            &khoi_jpeg(0xe0, b"JFIF\0abc"),
            &khoi_jpeg(0xe1, &xoay),
            &khoi_jpeg(0xdb, b"bang"),
            &khoi_jpeg(0xda, b"quet"),
            &[1, 2, 0xff, 0x00, 3, 0xff, 0xd0, 4],
            &khoi_jpeg(0xda, b"quet2"),
            &[5, 6, 0xff, 0xd9],
        ]
        .concat();
        assert_eq!(ra, dung);
        assert_eq!(chieu_xoay(&xoay[6..]), Some(6), "khối ghi ra phải đọc lại được");
        assert_eq!(go(ra.clone()).expect("gỡ lần hai"), ra, "ảnh sạch thì không đổi nữa");
    }

    #[test]
    fn jpeg_bo_anh_thu_nho_trong_jfif() {
        let anh = |jfif: &[u8]| [&[0xff, 0xd8][..], &khoi_jpeg(0xe0, jfif), &khoi_jpeg(0xda, b"quet"), &[1, 2, 0xff, 0xd9]].concat();
        let vao = anh(b"JFIF\0\x01\x02\x01\0\x48\0\x48\x02\x01ANH-CU");
        let dung = anh(b"JFIF\0\x01\x02\x01\0\x48\0\x48\0\0");
        assert_eq!(go(vao).expect("gỡ ảnh thu nhỏ"), dung);
    }

    #[test]
    fn png_va_webp_chi_giu_khoi_hien_anh() {
        let k = |ten: &[u8], du: &[u8]| [&u32::try_from(du.len()).expect("ngắn").to_be_bytes()[..], ten, du, b"crc!"].concat();
        let dau = b"\x89PNG\r\n\x1a\n";
        let anh = [&dau[..], &k(b"IHDR", b"kich"), &k(b"eXIf", b"GPS"), &k(b"tEXt", b"Author ten"), &k(b"tRNS", b"t"), &k(b"IDAT", b"diem"), &k(b"IEND", b""), b"duoi"].concat();
        assert_eq!(go(anh).expect("png"), [&dau[..], &k(b"IHDR", b"kich"), &k(b"tRNS", b"t"), &k(b"IDAT", b"diem"), &k(b"IEND", b"")].concat());

        let k = |ten: &[u8], du: &[u8]| [ten, &u32::try_from(du.len()).expect("ngắn").to_le_bytes()[..], du, if du.len() % 2 == 1 { b"\0" } else { b"" }].concat();
        let vo = |ds: &[Vec<u8>]| [b"RIFF", &u32::try_from(ds.concat().len() + 4).expect("ngắn").to_le_bytes()[..], b"WEBP", &ds.concat()].concat();
        let anh = vo(&[k(b"VP8X", &[0x1c, 0, 0, 0]), k(b"VP8 ", b"abc"), k(b"EXIF", b"GPS"), k(b"XMP ", b"ten")]);
        assert_eq!(go(anh).expect("webp"), vo(&[k(b"VP8X", &[0x10, 0, 0, 0]), k(b"VP8 ", b"abc")]));
    }

    #[test]
    fn khong_go_duoc_thi_khong_cho_di() {
        assert!(go(b"\0\0\0\x18ftypheic....Exif\0\0GPS".to_vec()).is_err());
        assert!(go([&[0xff, 0xd8, 0xff, 0xe1, 0xff, 0xff][..], b"Exif\0\0GPS"].concat()).is_err(), "ảnh cụt mà có EXIF");
        assert_eq!(go(b"khong phai anh".to_vec()).expect("nguyên"), b"khong phai anh");
    }

    #[test]
    fn tiff_co_exif_khong_duoc_gui_nguyen() {
        for dau in [b"II*\0", b"MM\0*"] {
            let anh = [&dau[..], b"\0\0\0\x08Exif\0\0GPS"].concat();
            assert!(go(anh).is_err());
        }
    }

    #[test]
    fn pdf_co_xmp_khong_phai_anh_hong() {
        let pdf = b"%PDF-1.7\n1 0 obj\n<< /Type /Metadata /Subtype /XML >>\nstream\n<x:xmpmeta xmlns:x=\"http://ns.adobe.com/xap/1.0/\"/>\nendstream\nendobj\n%%EOF";
        assert_eq!(go(pdf.to_vec()).expect("giữ nguyên PDF"), pdf);
    }
}
