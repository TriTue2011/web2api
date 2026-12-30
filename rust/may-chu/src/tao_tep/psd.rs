//! Tách ảnh thành các lớp rời và ghi tệp .psd. Lớp lấy đúng điểm ảnh của ảnh gốc tại đúng chỗ cũ, nên ghép lại là ra ảnh gốc.

use image::{Rgba, RgbaImage, imageops};

pub(super) struct Lop {
    pub ten: String,
    pub x: u32,
    pub y: u32,
    pub anh: RgbaImage,
    pub an: bool,
}

/// Một phần cần tách: tên và khung `(x0, y0, x1, y1)` theo điểm ảnh.
pub(super) struct Phan {
    pub ten: String,
    pub khung: (u32, u32, u32, u32),
}

/// Khác nhau dưới mức này coi như cùng là nền (ảnh nền do AI vẽ lại luôn lệch nhẹ).
const NGUONG: i32 = 36;
/// Khoảng chuyển dần để viền không bị răng cưa.
const CHUYEN: i32 = 48;
/// Lớp chỉ hiện dưới một phần chừng này của khung là nhiễu: AI đã không xoá vật đó khỏi nền.
const HIEN_TOI_THIEU: u64 = 200;

fn trong(k: (u32, u32, u32, u32), x: u32, y: u32) -> bool {
    x >= k.0 && x < k.2 && y >= k.1 && y < k.3
}

fn khac(a: &Rgba<u8>, b: &Rgba<u8>) -> i32 {
    (0..3).map(|k| (i32::from(a[k]) - i32::from(b[k])).abs()).sum()
}

/// Màu vật bên dưới nếu vòng viền hai điểm quanh khung gần như một màu và khác nền đã xoá.
fn mau_vien(goc: &RgbaImage, nen: &RgbaImage, khung: (u32, u32, u32, u32)) -> Option<Rgba<u8>> {
    let (x0, y0, x1, y1) = khung;
    let (trai, phai) = (x0.saturating_sub(2), (x1 + 2).min(goc.width()));
    let mut vien = Vec::new();
    for y in y0.saturating_sub(2)..(y1 + 2).min(goc.height()) {
        let giua = (y0..y1).contains(&y);
        for x in (trai..if giua { x0 } else { phai }).chain(if giua { x1 } else { phai }..phai) {
            vien.push((goc.get_pixel(x, y), nen.get_pixel(x, y)));
        }
    }
    if vien.is_empty() {
        return None;
    }
    let mut mau = Rgba([255; 4]);
    for k in 0..3 {
        let mut kenh: Vec<_> = vien.iter().map(|(g, _)| g[k]).collect();
        mau[k] = *kenh.select_nth_unstable(vien.len() / 2).1;
    }
    let deu = vien.iter().filter(|(g, _)| khac(g, &mau) <= NGUONG).count();
    let rieng = vien.iter().filter(|(g, n)| khac(g, n) > NGUONG).count();
    (deu * 5 >= vien.len() * 4 && rieng * 2 > vien.len()).then_some(mau)
}

/// `nen`: ảnh AI vẽ lại sau khi bỏ hết các phần. Trả các lớp từ dưới lên.
pub(super) fn tach(goc: &RgbaImage, nen: &RgbaImage, mut phan: Vec<Phan>) -> Vec<Lop> {
    let (r, c) = goc.dimensions();
    let mut nen = if nen.dimensions() == (r, c) { nen.clone() } else { imageops::resize(nen, r, c, imageops::FilterType::Lanczos3) };
    let ngoai = |x: u32, y: u32| !phan.iter().any(|p| trong(p.khung, x, y));
    // AI hay đổi nhẹ sắc độ cả ảnh: đo độ lệch ở vùng không phải tách rồi trừ đi.
    let (mut tong, mut dem) = ([0_i64; 3], 0_i64);
    for (x, y, g) in goc.enumerate_pixels().filter(|(x, y, _)| ngoai(*x, *y)) {
        let n = nen.get_pixel(x, y);
        for k in 0..3 {
            tong[k] += i64::from(g[k]) - i64::from(n[k]);
        }
        dem += 1;
    }
    let lech = tong.map(|t| i32::try_from(t / dem.max(1)).unwrap_or(0));
    for (x, y, n) in nen.enumerate_pixels_mut() {
        let g = goc.get_pixel(x, y);
        if ngoai(x, y) {
            *n = *g;
        } else {
            for k in 0..3 {
                n[k] = (i32::from(n[k]) + lech[k]).clamp(0, 255) as u8;
            }
        }
    }
    // Khung nhỏ nằm trên: chữ đè lên hình thì điểm ảnh thuộc về chữ.
    phan.sort_by_key(|p| std::cmp::Reverse(u64::from(p.khung.2 - p.khung.0) * u64::from(p.khung.3 - p.khung.1)));
    let mut giu_nen = Vec::new();
    // Khung nằm trọn trong vật khác: lấy màu của vật chứa gần nhất làm nền riêng.
    let nen_rieng: Vec<_> = phan.iter().enumerate().map(|(i, q)| {
        let (x0, y0, x1, y1) = q.khung;
        let cha = phan[..i].iter().rposition(|p| {
            p.khung != q.khung && trong(p.khung, x0, y0) && trong(p.khung, x1 - 1, y1 - 1)
        })?;
        Some((cha, mau_vien(goc, &nen, q.khung)?))
    }).collect();
    // Mặt nạ từng phần trước: vật lớn chỉ bị khoét chỗ vật nhỏ thật sự hiện, không khoét cả khung.
    let mat_na: Vec<Vec<u8>> = phan.iter().enumerate().map(|(i, p)| {
        let (x0, y0, x1, y1) = p.khung;
        (y0..y1).flat_map(|y| (x0..x1).map(move |x| (x, y))).map(|(x, y)| {
            let g = goc.get_pixel(x, y);
            let n = nen_rieng[i].as_ref().map_or_else(|| nen.get_pixel(x, y), |(_, mau)| mau);
            (((khac(g, n) - NGUONG) * 255 / CHUYEN).clamp(0, 255) as u8).min(g[3])
        }).collect()
    }).collect();
    let lop: Vec<Lop> = phan.iter().enumerate().filter_map(|(i, p)| {
        let (x0, y0, x1, y1) = p.khung;
        let mut hien = 0_u64;
        let anh = RgbaImage::from_fn(x1 - x0, y1 - y0, |dx, dy| {
            let (x, y) = (x0 + dx, y0 + dy);
            for (j, q) in phan.iter().enumerate().skip(i + 1) {
                if !trong(q.khung, x, y) {
                    continue;
                }
                let mo = mat_na[j][((y - q.khung.1) * (q.khung.2 - q.khung.0) + (x - q.khung.0)) as usize];
                if let Some((cha, mau)) = nen_rieng[j] {
                    if cha == i && mo > 0 {
                        hien += 1;
                        return mau;
                    }
                }
                if mo > 127 {
                    return Rgba([0, 0, 0, 0]);
                }
            }
            let g = goc.get_pixel(x, y);
            let n = nen_rieng[i].as_ref().map_or_else(|| nen.get_pixel(x, y), |(_, mau)| mau);
            let mo = mat_na[i][(dy * (x1 - x0) + dx) as usize];
            let mut mau = Rgba([g[0], g[1], g[2], mo]);
            // Không biểu diễn được màu sau gỡ trộn thì giữ nguyên cả điểm ảnh gốc.
            if mo != 0 && mo != 255 {
                for k in 0..3 {
                    let gia_tri = i32::from(n[k]) + (i32::from(g[k]) - i32::from(n[k])) * 255 / i32::from(mo);
                    let Ok(kenh) = u8::try_from(gia_tri) else {
                        mau = *g;
                        break;
                    };
                    mau[k] = kenh;
                }
            }
            hien += u64::from(mau[3] > 127);
            mau
        });
        if hien * HIEN_TOI_THIEU < u64::from(x1 - x0) * u64::from(y1 - y0) {
            giu_nen.push((i, p.khung));
            return None;
        }
        Some(Lop { ten: p.ten.clone(), x: x0, y: y0, anh, an: false })
    }).collect();
    // Vật không tách được thì nền giữ nguyên ảnh gốc ở chỗ đó, trừ chỗ có vật khác chồng lên.
    for (i, (x0, y0, x1, y1)) in giu_nen {
        for (x, y) in (y0..y1).flat_map(|y| (x0..x1).map(move |x| (x, y))) {
            if !phan.iter().enumerate().any(|(k, q)| k != i && trong(q.khung, x, y)) {
                nen.put_pixel(x, y, *goc.get_pixel(x, y));
            }
        }
    }
    let mut ra = vec![Lop { ten: "Nền".into(), x: 0, y: 0, anh: nen, an: false }];
    ra.extend(lop);
    ra.push(Lop { ten: "Ảnh gốc (đang ẩn)".into(), x: 0, y: 0, anh: goc.clone(), an: true });
    ra
}

/// Nén PackBits một dòng.
fn nen_dong(d: &[u8], ra: &mut Vec<u8>) {
    let mut i = 0;
    while i < d.len() {
        let lap = d[i..].iter().take(128).take_while(|b| **b == d[i]).count();
        if lap >= 3 {
            ra.extend([(257 - lap) as u8, d[i]]);
            i += lap;
            continue;
        }
        let dau = i;
        while i < d.len() && i - dau < 128 && !(i + 2 < d.len() && d[i] == d[i + 1] && d[i] == d[i + 2]) {
            i += 1;
        }
        ra.push((i - dau - 1) as u8);
        ra.extend(&d[dau..i]);
    }
}

/// Một kênh màu: bảng độ dài từng dòng và dữ liệu đã nén.
fn kenh(a: &RgbaImage, k: usize) -> (Vec<u8>, Vec<u8>) {
    let (mut dai, mut du) = (Vec::new(), Vec::new());
    for hang in a.rows() {
        let dau = du.len();
        nen_dong(&hang.map(|p| p[k]).collect::<Vec<_>>(), &mut du);
        dai.extend(((du.len() - dau) as u16).to_be_bytes());
    }
    (dai, du)
}

fn khoi(ra: &mut Vec<u8>, b: &[u8]) {
    ra.extend((b.len() as u32).to_be_bytes());
    ra.extend(b);
}

/// Cạnh ảnh phải trong 1..=30000 (giới hạn của định dạng). `lop` xếp từ dưới lên.
pub(super) fn ghi(gop: &RgbaImage, lop: &[Lop]) -> Vec<u8> {
    let co_alpha = gop.pixels().any(|p| p[3] < 255);
    let mut ra = b"8BPS\0\x01\0\0\0\0\0\0\0".to_vec();
    ra.push(if co_alpha { 4 } else { 3 });
    ra.extend(gop.height().to_be_bytes());
    ra.extend(gop.width().to_be_bytes());
    // 8 bit mỗi kênh, hệ màu RGB; không có bảng màu và tài nguyên ảnh.
    ra.extend([0, 8, 0, 3, 0, 0, 0, 0, 0, 0, 0, 0]);

    // Số lớp âm báo ảnh tổng hợp có kênh trong suốt.
    let so_lop = if co_alpha { -(lop.len() as i16) } else { lop.len() as i16 };
    let mut tt = so_lop.to_be_bytes().to_vec();
    let mut du = Vec::new();
    for l in lop {
        for so in [l.y, l.x, l.y + l.anh.height(), l.x + l.anh.width()] {
            tt.extend(so.to_be_bytes());
        }
        tt.extend(4_u16.to_be_bytes());
        for (ma, k) in [(-1_i16, 3), (0, 0), (1, 1), (2, 2)] {
            let (dai, nd) = kenh(&l.anh, k);
            tt.extend(ma.to_be_bytes());
            tt.extend(((2 + dai.len() + nd.len()) as u32).to_be_bytes());
            du.extend([0, 1]);
            du.extend(dai);
            du.extend(nd);
        }
        tt.extend(b"8BIMnorm");
        tt.extend([255, 0, if l.an { 2 } else { 0 }, 0]);
        // Không mặt nạ, không dải trộn; tên ASCII rỗng, tên thật ở khối «luni».
        let mut them = vec![0; 12];
        let ten: Vec<u16> = l.ten.encode_utf16().take(120).collect();
        let mut luni = (ten.len() as u32).to_be_bytes().to_vec();
        luni.extend(ten.iter().flat_map(|c| c.to_be_bytes()));
        luni.resize(luni.len().next_multiple_of(4), 0);
        them.extend(b"8BIMluni");
        khoi(&mut them, &luni);
        khoi(&mut tt, &them);
    }
    tt.extend(du);
    tt.resize(tt.len().next_multiple_of(4), 0);
    let mut muc = Vec::new();
    khoi(&mut muc, &tt);
    muc.extend([0; 4]);
    khoi(&mut ra, &muc);

    let k: Vec<_> = (0..if co_alpha { 4 } else { 3 }).map(|i| kenh(gop, i)).collect();
    ra.extend([0, 1]);
    ra.extend(k.iter().flat_map(|k| &k.0));
    ra.extend(k.iter().flat_map(|k| &k.1));
    ra
}

#[cfg(test)]
mod tests {
    use image::Pixel as _;

    use super::*;

    #[test]
    fn tach_lop_ghep_lai_ra_anh_goc() {
        let nen_goc = RgbaImage::from_fn(60, 40, |x, y| Rgba([200, (x * 2) as u8, (y * 3) as u8, 255]));
        let mut goc = nen_goc.clone();
        for (x, y) in (10..30).flat_map(|x| (10..20).map(move |y| (x, y))) {
            goc.put_pixel(x, y, Rgba([10, 20, 30, 255]));
        }
        // Một chấm lẻ trong khung thứ hai: chưa đủ thành lớp, nền phải giữ nguyên chấm đó.
        goc.put_pixel(50, 35, Rgba([0, 0, 0, 255]));
        // AI trả nền cỡ khác và hơi sáng hơn.
        let lech = RgbaImage::from_fn(60, 40, |x, y| nen_goc.get_pixel(x, y).map_with_alpha(|c| c.saturating_add(6), |a| a));
        let lop = tach(&goc, &lech, vec![Phan { ten: "Hộp".into(), khung: (5, 5, 35, 25) }, Phan { ten: "Trống".into(), khung: (38, 22, 60, 40) }]);
        assert_eq!(lop.iter().map(|l| l.ten.as_str()).collect::<Vec<_>>(), ["Nền", "Hộp", "Ảnh gốc (đang ẩn)"]);
        assert!(lop[0].anh.get_pixel(20, 15)[0] > 190, "nền không còn hộp");
        assert_eq!(lop[0].anh.get_pixel(50, 35), goc.get_pixel(50, 35));
        assert_eq!((lop[1].anh.get_pixel(0, 0)[3], lop[1].anh.get_pixel(10, 8)[3]), (0, 255));
        let mut ghep = lop[0].anh.clone();
        imageops::overlay(&mut ghep, &lop[1].anh, i64::from(lop[1].x), i64::from(lop[1].y));
        let sai = ghep.pixels().zip(goc.pixels()).map(|(a, b)| (0..3).map(|k| a[k].abs_diff(b[k])).max().unwrap_or(0)).max();
        assert!(sai <= Some(3), "{sai:?}");
        let tep = ghi(&goc, &lop);
        assert!(tep.starts_with(b"8BPS\0\x01") && tep.windows(8).filter(|w| w == b"8BIMluni").count() == 3);
    }

    fn kiem_ghep(goc: &RgbaImage, lop: &[Lop]) {
        let mut ghep = RgbaImage::new(goc.width(), goc.height());
        for l in lop.iter().filter(|l| !l.an) {
            imageops::overlay(&mut ghep, &l.anh, i64::from(l.x), i64::from(l.y));
        }
        for (x, y, a) in ghep.enumerate_pixels() {
            let b = goc.get_pixel(x, y);
            assert!((0..4).all(|k| a[k].abs_diff(b[k]) <= 2), "({x}, {y}): {a:?} khác {b:?}");
        }
    }

    #[test]
    fn chu_xanh_khong_keo_theo_bien_do() {
        let mau_do = Rgba([220, 20, 20, 255]);
        let xanh = Rgba([10, 40, 220, 255]);
        let nen = RgbaImage::from_pixel(40, 30, Rgba([240, 240, 240, 255]));
        let mut goc = nen.clone();
        for y in 4..26 {
            for x in 4..36 {
                goc.put_pixel(x, y, mau_do);
            }
        }
        for y in 10..20 {
            for x in 12..28 {
                if x == 12 || x == 27 || y == 15 {
                    goc.put_pixel(x, y, xanh);
                }
            }
        }
        let lop = tach(&goc, &nen, vec![
            Phan { ten: "Chữ".into(), khung: (12, 10, 28, 20) },
            Phan { ten: "Biển".into(), khung: (4, 4, 36, 26) },
        ]);
        assert_eq!(lop.len(), 4);
        assert_eq!(lop[1].ten, "Biển");
        assert_eq!(lop[2].ten, "Chữ");
        assert!(lop[1].anh.pixels().all(|p| *p == mau_do), "biển phải nguyên khi dời chữ");
        for (x, y, p) in lop[2].anh.enumerate_pixels() {
            if *goc.get_pixel(x + 12, y + 10) == xanh {
                assert_eq!(*p, xanh);
            } else {
                assert_eq!(p[3], 0, "điểm đỏ giữa các nét chữ");
            }
        }
        kiem_ghep(&goc, &lop);
    }

    #[test]
    fn ghep_vien_mo_va_mau_vuot_khoang_ra_dung_anh_goc() {
        let nen = RgbaImage::from_pixel(8, 4, Rgba([100, 100, 100, 255]));
        let mut goc = nen.clone();
        goc.put_pixel(1, 1, Rgba([120, 120, 120, 255]));
        goc.put_pixel(2, 1, Rgba([145, 100, 100, 255]));
        goc.put_pixel(3, 1, Rgba([55, 100, 100, 255]));
        goc.put_pixel(4, 1, Rgba([230, 30, 10, 255]));
        let lop = tach(&goc, &nen, vec![Phan { ten: "Vật".into(), khung: (0, 0, 8, 4) }]);
        assert_eq!(lop.len(), 3);
        assert_eq!(lop[1].anh.get_pixel(1, 1)[3], 127);
        for x in [2, 3] {
            assert_eq!(lop[1].anh.get_pixel(x, 1), goc.get_pixel(x, 1));
        }
        kiem_ghep(&goc, &lop);
    }

    #[test]
    fn diem_trong_suot_khong_thanh_diem_den_duc() {
        let nen = RgbaImage::from_pixel(8, 8, Rgba([255, 255, 255, 255]));
        let mut goc = RgbaImage::from_pixel(8, 8, Rgba([20, 40, 80, 255]));
        goc.put_pixel(3, 3, Rgba([0, 0, 0, 0]));
        let lop = tach(&goc, &nen, vec![Phan { ten: "Logo".into(), khung: (0, 0, 8, 8) }]);
        assert_eq!(lop.len(), 3);
        assert_eq!(lop[1].anh.get_pixel(3, 3)[3], 0);
    }

    #[test]
    fn psd_chi_ghi_kenh_trong_suot_khi_can() {
        for (alpha, so_kenh, so_lop) in [(0, 4_u16, -2_i16), (255, 3, 2)] {
            let goc = RgbaImage::from_pixel(1, 1, Rgba([10, 20, 30, alpha]));
            let lop = tach(&goc, &goc, vec![]);
            let tep = ghi(&goc, &lop);
            assert_eq!(&tep[12..14], &so_kenh.to_be_bytes());
            assert_eq!(&tep[42..44], &so_lop.to_be_bytes());
            let dau = 38 + u32::from_be_bytes(tep[34..38].try_into().expect("độ dài khối lớp")) as usize;
            assert_eq!(&tep[dau..dau + 2], &[0, 1]);
            let du = &tep[dau + 2 + usize::from(so_kenh) * 2..];
            let mut mong = vec![0, 10, 0, 20, 0, 30];
            if alpha == 0 {
                mong.extend([0, 0]);
            }
            assert_eq!(du, mong.as_slice());
        }
    }

    #[test]
    fn nen_packbits_giai_ra_dung() {
        let d: Vec<u8> = [vec![7; 300], vec![1, 2, 3, 3, 4, 4, 4, 4], (0..200).map(|i| i as u8).collect(), vec![9]].concat();
        let (mut n, mut ra, mut i) = (Vec::new(), Vec::new(), 0);
        nen_dong(&d, &mut n);
        while i < n.len() {
            let k = n[i] as i8;
            if k >= 0 {
                ra.extend(&n[i + 1..=i + 1 + k as usize]);
                i += k as usize + 2;
            } else {
                ra.extend(std::iter::repeat_n(n[i + 1], (1 - i32::from(k)) as usize));
                i += 2;
            }
        }
        assert_eq!(ra, d);
    }
}
