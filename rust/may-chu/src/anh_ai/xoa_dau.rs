//! Gỡ dấu ngôi sao Gemini NHÌN THẤY ở góc phải-dưới ảnh do Gemini vẽ.
//!
//! Thuật toán và ngưỡng chép từ bản Python của c2a (`gemini_watermark.py`, đã hiệu chỉnh trên 29 ảnh thật + đối chứng âm), gốc là
//! hai kho MIT: allenk/GeminiWatermarkTool (ảnh chụp dấu trên nền đen ở `assets/gemini-dau/`, luật vị trí, dò NCC có «snap») và
//! GargantuaX/gemini-watermark-remover (danh mục cỡ ảnh chính thức, chiếu cấu hình sang cỡ gần, khớp cường độ alpha theo từng ảnh).
//!
//! Gemini dán logo trắng bằng trộn alpha cố định: `có_dấu = α·255 + (1−α)·gốc`, nên `gốc = (có_dấu − α·255) / (1−α)`, với
//! `α = max(R,G,B)/255` của ảnh chụp dấu trên nền đen. Hình ngôi sao như nhau ở mọi đời, chỉ cường độ khác ⇒ khớp hệ số `g` trước
//! khi gỡ (`α_thật = g·α_mẫu`) bằng năng lượng biên Sobel của phần dư. Chi tiết ảnh tình cờ giống ngôi sao không «gỡ sạch» được ở
//! bất kỳ `g` nào nên bị loại.
//!
//! Không dò thấy (ảnh không có dấu, hay Google đổi dấu) thì trả `None` để giữ nguyên ảnh gốc: thà sót dấu còn hơn phá ảnh.
//! Dấu chìm SynthID trong điểm ảnh vẫn còn nguyên — cả hai kho gốc tự xác nhận không gỡ được.
//!
//! Để khớp từng con số với bản Python: làm tròn kiểu «chẵn gần nhất» như `round` của Python, và ảnh xám theo đúng công thức số
//! nguyên của PIL (BT.601), không dùng `to_luma8` (BT.709).

use std::collections::HashMap;
use std::io::Cursor;
use std::sync::{Arc, LazyLock, Mutex, PoisonError};

use image::imageops::FilterType;
use image::{DynamicImage, GrayImage, ImageFormat, RgbImage};

// Ngưỡng quyết định — chép nguyên bản Python (hiệu chỉnh 13/08/2026), ý nghĩa từng ngưỡng ghi ở đó.
const RAW_MIN: f64 = 0.15;
const RAW_SURE: f64 = 0.60;
const EDGE_PRESENT: f64 = 0.08;
const EDGE_CLEAN: f64 = 0.25;
const EDGE_DROP: f64 = 0.65;
const GAIN_MIN: f64 = 0.30;
const SNAP_ACCEPT: f64 = 0.60;
const SNAP: i64 = 3;
const GAINS_COARSE: [f64; 7] = [0.30, 0.45, 0.60, 0.75, 0.90, 1.05, 1.20];
const GAIN_MAX: f64 = 1.30;
const ALPHA_MIN: f64 = 0.002;
const ALPHA_MAX: f64 = 0.99;

const V1_48: &[u8] = include_bytes!("../../assets/gemini-dau/v1-48.png");
const V1_96: &[u8] = include_bytes!("../../assets/gemini-dau/v1-96.png");
const V2_36: &[u8] = include_bytes!("../../assets/gemini-dau/v2-36.png");

/// Danh mục cỡ ảnh chính thức theo tầng (từ kho JS): `(tầng, [(rộng, cao)])`.
const CATALOG: &[(&str, &[(u32, u32)])] = &[
    ("05", &[(512, 512), (256, 1024), (192, 1536), (424, 632), (632, 424), (448, 600), (1024, 256), (600, 448), (464, 576), (576, 464),
        (1536, 192), (384, 688), (688, 384), (792, 168)]),
    ("1k", &[(1024, 1024), (512, 2048), (384, 3072), (848, 1264), (1264, 848), (896, 1200), (2048, 512), (1200, 896), (928, 1152),
        (1152, 928), (3072, 384), (768, 1376), (1376, 768), (1408, 768), (1584, 672)]),
    ("2k", &[(2048, 2048), (1024, 4096), (768, 6144), (1696, 2528), (2528, 1696), (1792, 2400), (4096, 1024), (2400, 1792),
        (1856, 2304), (2304, 1856), (6144, 768), (1536, 2752), (2752, 1536), (3168, 1344)]),
    ("nm", &[(2816, 1536)]),
    ("4k", &[(4096, 4096), (2048, 8192), (1536, 12288), (3392, 5056), (5056, 3392), (3584, 4800), (8192, 2048), (4800, 3584),
        (3712, 4608), (4608, 3712), (12288, 1536), (3072, 5504), (5504, 3072), (6336, 2688)]),
    ("f1k", &[(832, 1248), (1248, 832), (864, 1184), (1184, 864), (896, 1152), (1152, 896), (768, 1344), (1344, 768), (1536, 672)]),
];

/// Cấu hình gốc theo tầng: (lề phải, lề dưới, cạnh logo).
fn tier_bases(tang: &str) -> &'static [(i64, i64, i64)] {
    match tang {
        "05" => &[(32, 32, 48)],
        "1k" => &[(32, 32, 48), (64, 64, 96)],
        "nm" => &[(192, 192, 96)],
        _ => &[(64, 64, 96)],
    }
}

/// `round` của Python 3: nửa thì về số chẵn.
fn tron(x: f64) -> i64 {
    x.round_ties_even() as i64
}

/// Mẫu alpha của một cỡ logo cùng các đại lượng tính sẵn.
struct Mau {
    tpl: Vec<f64>,
    tc: Vec<f64>,
    denom: f64,
    grad_c: Vec<f64>,
    grad_denom: f64,
    trong_so_bien: Vec<f64>,
}

static BO_NHO_MAU: LazyLock<Mutex<HashMap<u32, Arc<Mau>>>> = LazyLock::new(Mutex::default);

fn alpha_tu_png(png: &[u8], co: u32) -> Vec<f64> {
    // Ảnh mẫu nhúng sẵn trong mã: hỏng là lỗi dựng, không phải lỗi lúc chạy.
    let anh = image::load_from_memory_with_format(png, ImageFormat::Png).expect("ảnh mẫu dấu Gemini hỏng");
    let rgb = anh.to_rgb8();
    let mut xam = GrayImage::new(rgb.width(), rgb.height());
    for (x, y, p) in rgb.enumerate_pixels() {
        xam.put_pixel(x, y, image::Luma([p[0].max(p[1]).max(p[2])]));
    }
    if xam.dimensions() != (co, co) {
        xam = image::imageops::resize(&xam, co, co, FilterType::Triangle);
    }
    xam.pixels().map(|p| f64::from(p[0]) / 255.0).collect()
}

fn can_giua(v: &[f64]) -> (Vec<f64>, f64) {
    let tb = v.iter().sum::<f64>() / v.len() as f64;
    let c: Vec<f64> = v.iter().map(|x| x - tb).collect();
    let d = c.iter().map(|x| x * x).sum::<f64>().sqrt();
    (c, d)
}

fn mau(logo: u32) -> Arc<Mau> {
    let mut bo_nho = BO_NHO_MAU.lock().unwrap_or_else(PoisonError::into_inner);
    bo_nho
        .entry(logo)
        .or_insert_with(|| {
            // Ưu tiên mẫu V1 (đậm nhất) để g luôn ≤ ~1.3; cỡ 36 chỉ có ở đời V2.
            let tpl = match logo {
                36 => alpha_tu_png(V2_36, 36),
                48 => alpha_tu_png(V1_48, 48),
                _ => alpha_tu_png(V1_96, logo),
            };
            let (tc, denom) = can_giua(&tpl);
            let grad = sobel(&tpl, logo as usize, logo as usize);
            let (grad_c, grad_denom) = can_giua(&grad);
            let tong: f64 = grad.iter().sum();
            let trong_so_bien = grad.iter().map(|g| g / tong).collect();
            Arc::new(Mau { tpl, tc, denom, grad_c, grad_denom, trong_so_bien })
        })
        .clone()
}

fn v2_small_formula(w: u32, h: u32) -> (i64, i64) {
    let (dai, ngan) = (f64::from(w.max(h)), f64::from(w.min(h)));
    let nguon = if dai > 1100.0 {
        let gap_doi = 2.0 * dai;
        // `min` của Python giữ phần tử đầu khi bằng nhau.
        [2752.0, 2816.0, 2848.0].into_iter().fold((f64::MAX, 0.0), |m, c| if (gap_doi - c).abs() < m.0 { ((gap_doi - c).abs(), c) } else { m }).1
    } else if ngan >= 566.0 {
        2752.0
    } else if ngan >= 550.0 {
        2816.0
    } else {
        2848.0
    };
    let ti_le = dai / nguon;
    let ideal = tron(96.0 * ti_le);
    (tron(192.0 * ti_le), if ideal <= 40 { 36 } else { ideal })
}

/// Các ứng viên (lề phải, lề dưới, cạnh logo) cho ảnh `w×h`. Thừa không sao (phép chấm điểm sẽ loại); thiếu là gỡ sai chỗ.
fn ung_vien(w: u32, h: u32) -> Vec<(i64, i64, i64)> {
    let (wi, hi) = (i64::from(w), i64::from(h));
    let mut ra: Vec<(i64, i64, i64)> = Vec::new();
    let mut them = |mr: i64, mb: i64, logo: i64| {
        if !(24..=120).contains(&logo) || wi - mr - logo < 0 || hi - mb - logo < 0 {
            return;
        }
        if !ra.contains(&(mr, mb, logo)) {
            ra.push((mr, mb, logo));
        }
    };
    let mut khop = false;
    for (tang, co) in CATALOG {
        if co.contains(&(w, h)) {
            khop = true;
            for &(mr, mb, logo) in tier_bases(tang) {
                them(mr, mb, logo);
                if logo == 48 {
                    them(96, 96, 48);
                }
                if logo == 96 && (mr, mb) != (192, 192) {
                    them(192, 192, 96);
                }
            }
        }
    }
    if !khop {
        let ty = f64::from(w) / f64::from(h);
        for (tang, co) in CATALOG {
            for &(cw, ch) in *co {
                let ty_c = f64::from(cw) / f64::from(ch);
                if (ty - ty_c).abs() / ty_c > 0.05 {
                    continue;
                }
                let (sx, sy) = (f64::from(w) / f64::from(cw), f64::from(h) / f64::from(ch));
                let tl = (sx + sy) / 2.0;
                if (sx / sy - 1.0).abs() > 0.12 || !(0.25..=1.6).contains(&tl) {
                    continue;
                }
                for &(mr, mb, logo) in tier_bases(tang) {
                    them(tron(mr as f64 * sx).max(8), tron(mb as f64 * sy).max(8), tron(logo as f64 * tl));
                    if logo == 48 {
                        them(tron(96.0 * sx).max(8), tron(96.0 * sy).max(8), (48.0 * tl).ceil() as i64);
                    }
                }
            }
        }
    }
    if w > 1024 && h > 1024 {
        them(64, 64, 96);
        them(192, 192, 96);
        them(146, 146, 96);
    } else {
        them(32, 32, 48);
        let (le, logo) = v2_small_formula(w, h);
        them(le, le, logo);
        // Ảnh Google Flow: cùng ngôi sao nhưng neo lề gốc 146 thay vì 192.
        let le_flow = tron(le as f64 * 146.0 / 192.0);
        them(le_flow, le_flow, logo);
        them(96, 96, 36);
        them(96, 96, 48);
    }
    ra
}

fn ncc(cua_so: &[f64], tc: &[f64], denom_t: f64) -> f64 {
    let tb = cua_so.iter().sum::<f64>() / cua_so.len() as f64;
    let (mut tu, mut bp) = (0.0, 0.0);
    for (v, t) in cua_so.iter().zip(tc) {
        let c = v - tb;
        tu += c * t;
        bp += c * c;
    }
    if bp <= 1e-12 { 0.0 } else { tu / (denom_t * bp.sqrt()) }
}

fn cat(xam: &[f64], gw: usize, ox: usize, oy: usize, s: usize) -> Vec<f64> {
    let mut v = Vec::with_capacity(s * s);
    for hang in 0..s {
        let goc = (oy + hang) * gw + ox;
        v.extend_from_slice(&xam[goc..goc + s]);
    }
    v
}

/// NCC lớn nhất khi trượt mẫu trên cửa sổ xám `gw×gh`: (điểm, lệch x, lệch y).
fn ncc_tot_nhat(xam: &[f64], gw: usize, gh: usize, logo: usize, m: &Mau) -> (f64, usize, usize) {
    let mut tot = (-1.0, 0, 0);
    for oy in 0..=gh - logo {
        for ox in 0..=gw - logo {
            let d = ncc(&cat(xam, gw, ox, oy, logo), &m.tc, m.denom);
            if d > tot.0 {
                tot = (d, ox, oy);
            }
        }
    }
    tot
}

fn sobel(v: &[f64], w: usize, h: usize) -> Vec<f64> {
    let mut ra = vec![0.0; w * h];
    for y in 1..h.saturating_sub(1) {
        for x in 1..w - 1 {
            let i = y * w + x;
            let (a, b, c) = (v[i - w - 1], v[i - w], v[i - w + 1]);
            let (d, e) = (v[i - 1], v[i + 1]);
            let (f, g, hh) = (v[i + w - 1], v[i + w], v[i + w + 1]);
            let gx = (c + 2.0 * e + hh) - (a + 2.0 * d + f);
            let gy = (f + 2.0 * g + hh) - (a + 2.0 * b + c);
            ra[i] = (gx * gx + gy * gy).sqrt();
        }
    }
    ra
}

fn alpha_hieu_dung(t: f64, gain: f64) -> Option<f64> {
    let a = t * gain;
    (a >= ALPHA_MIN).then_some(a.min(ALPHA_MAX))
}

fn go_tron(vung: &[f64], tpl: &[f64], gain: f64) -> Vec<f64> {
    let mut ra = vung.to_vec();
    for (i, t) in tpl.iter().enumerate() {
        if let Some(a) = alpha_hieu_dung(*t, gain) {
            ra[i] = ((vung[i] - a * 255.0) / (1.0 - a)).clamp(0.0, 255.0);
        }
    }
    ra
}

/// (g đã chọn, NCC biên trước gỡ, |NCC biên| ở g, năng lượng biên trước gỡ, năng lượng biên ở g).
/// Chọn g bằng năng lượng biên tuyệt đối có trọng số theo viền mẫu; trong các g gần bằng nhau (≤ +5%) lấy g nhỏ nhất.
fn khop_gain(vung: &[f64], m: &Mau, logo: usize) -> (f64, f64, f64, f64, f64) {
    let nang_luong = |v: &[f64]| sobel(v, logo, logo).iter().zip(&m.trong_so_bien).map(|(s, w)| s * w).sum::<f64>();
    let tai = |g: f64| nang_luong(&go_tron(vung, &m.tpl, g));
    let edge0 = ncc(&sobel(vung, logo, logo), &m.grad_c, m.grad_denom);
    let e0 = nang_luong(vung);
    let thu: Vec<(f64, f64)> = GAINS_COARSE.iter().map(|&g| (g, tai(g))).collect();
    let san = thu.iter().map(|t| t.1).fold(f64::MAX, f64::min);
    let mut best_g = thu.iter().filter(|t| t.1 <= san * 1.05).map(|t| t.0).fold(f64::MAX, f64::min);
    let mut best_e = thu.iter().find(|t| t.0 == best_g).map_or(f64::MAX, |t| t.1);
    for g in [best_g - 0.10, best_g - 0.05, best_g + 0.05, best_g + 0.10] {
        if (GAIN_MIN..=GAIN_MAX).contains(&g) {
            let e = tai(g);
            if e < best_e {
                (best_g, best_e) = (g, e);
            }
        }
    }
    let edge_min = ncc(&sobel(&go_tron(vung, &m.tpl, best_g), logo, logo), &m.grad_c, m.grad_denom).abs();
    (best_g, edge0, edge_min, e0, best_e)
}

/// Ảnh xám theo công thức số nguyên của PIL `convert("L")`.
fn xam_pil(p: &image::Rgb<u8>) -> f64 {
    let (r, g, b) = (u32::from(p[0]), u32::from(p[1]), u32::from(p[2]));
    f64::from((r * 19595 + g * 38470 + b * 7471 + 0x8000) >> 16)
}

/// Dò dấu và khớp g: (x, y, cạnh logo, g) hoặc `None`.
fn do_tim(anh: &RgbImage) -> Option<(u32, u32, u32, f64)> {
    let (w, h) = anh.dimensions();
    let (wi, hi) = (i64::from(w), i64::from(h));
    // (điểm thô, x snap, y snap, x công thức, y công thức, logo, xám cửa sổ, x1, y1, rộng cửa sổ)
    let mut diem: Vec<(f64, i64, i64, i64, i64, usize, Vec<f64>, i64, i64, usize)> = Vec::new();
    for (mr, mb, logo) in ung_vien(w, h) {
        let (px, py) = (wi - mr - logo, hi - mb - logo);
        let (x1, y1) = ((px - SNAP).max(0), (py - SNAP).max(0));
        let (x2, y2) = ((px + logo + SNAP).min(wi), (py + logo + SNAP).min(hi));
        if x2 - x1 < logo || y2 - y1 < logo {
            continue;
        }
        let (gw, gh) = ((x2 - x1) as usize, (y2 - y1) as usize);
        let mut xam = Vec::with_capacity(gw * gh);
        for y in y1..y2 {
            for x in x1..x2 {
                xam.push(xam_pil(anh.get_pixel(x as u32, y as u32)));
            }
        }
        let m = mau(logo as u32);
        let (raw, ox, oy) = ncc_tot_nhat(&xam, gw, gh, logo as usize, &m);
        if raw >= RAW_MIN {
            diem.push((raw, x1 + ox as i64, y1 + oy as i64, px, py, logo as usize, xam, x1, y1, gw));
        }
    }
    // Python sort ổn định theo điểm giảm dần.
    diem.sort_by(|a, b| b.0.total_cmp(&a.0));
    for (raw, sx, sy, px, py, logo, xam, x1, y1, gw) in &diem {
        let m = mau(*logo as u32);
        let mut vi_tri = vec![(*sx, *sy)];
        if *raw < SNAP_ACCEPT && (*px, *py) != (*sx, *sy) {
            vi_tri.push((*px, *py));
        }
        for (x, y) in vi_tri {
            let vung = cat(xam, *gw, (x - x1) as usize, (y - y1) as usize, *logo);
            let (gain, edge0, edge_min, e0, eg) = khop_gain(&vung, &m, *logo);
            if gain < GAIN_MIN || eg > 0.97 * e0 {
                continue;
            }
            if *raw < RAW_SURE && !(edge0 >= EDGE_PRESENT && edge_min <= EDGE_CLEAN && edge_min <= EDGE_DROP * edge0) {
                continue;
            }
            return Some((x as u32, y as u32, *logo as u32, gain));
        }
    }
    None
}

fn go_tron_anh(anh: &mut RgbImage, m: &Mau, logo: u32, x: u32, y: u32, gain: f64) {
    for hang in 0..logo {
        for cot in 0..logo {
            let Some(a) = alpha_hieu_dung(m.tpl[(hang * logo + cot) as usize], gain) else { continue };
            let (inv, a255) = (1.0 / (1.0 - a), a * 255.0);
            let p = anh.get_pixel_mut(x + cot, y + hang);
            for k in 0..3 {
                p[k] = tron((f64::from(p[k]) - a255) * inv).clamp(0, 255) as u8;
            }
        }
    }
}

/// Ảnh động (APNG, WebP động) không đụng tới: giải mã chỉ lấy khung đầu sẽ làm mất chuyển động.
fn la_anh_dong(du_lieu: &[u8], dang: ImageFormat) -> bool {
    let co = |dau: &[u8]| du_lieu.windows(dau.len()).any(|w| w == dau);
    match dang {
        ImageFormat::Png => co(b"acTL"),
        ImageFormat::WebP => co(b"ANIM"),
        _ => false,
    }
}

/// Gỡ dấu ngôi sao nếu DÒ THẤY; `None` = giữ nguyên ảnh gốc (không đọc được, không phải PNG/JPEG/WebP tĩnh, hay không thấy dấu).
/// Giữ nguyên định dạng (JPEG mã lại chất lượng 95; WebP mã lại không mất dữ liệu vì crate `image` chỉ có bộ mã đó) và kênh alpha.
pub(crate) fn go_dau(du_lieu: &[u8]) -> Option<Vec<u8>> {
    let dang = image::guess_format(du_lieu).ok()?;
    if !matches!(dang, ImageFormat::Png | ImageFormat::Jpeg | ImageFormat::WebP) || la_anh_dong(du_lieu, dang) {
        return None;
    }
    let goc = image::load_from_memory_with_format(du_lieu, dang).ok()?;
    let alpha = goc.color().has_alpha().then(|| goc.to_rgba8());
    let mut rgb = goc.to_rgb8();
    let (x, y, logo, gain) = do_tim(&rgb)?;
    go_tron_anh(&mut rgb, &mau(logo), logo, x, y, gain);
    let ra = match alpha {
        Some(mut rgba) => {
            for (p, q) in rgba.pixels_mut().zip(rgb.pixels()) {
                p.0[..3].copy_from_slice(&q.0);
            }
            DynamicImage::ImageRgba8(rgba)
        }
        None => DynamicImage::ImageRgb8(rgb),
    };
    let mut buf = Cursor::new(Vec::new());
    match dang {
        ImageFormat::Jpeg => ra.to_rgb8().write_with_encoder(image::codecs::jpeg::JpegEncoder::new_with_quality(&mut buf, 95)).ok()?,
        _ => ra.write_to(&mut buf, dang).ok()?,
    }
    Some(buf.into_inner())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Ảnh nền nhiễu có gradient (không phẳng — nền phẳng thì NCC vô nghĩa), dán dấu theo đúng công thức của Gemini.
    fn anh_nen(w: u32, h: u32) -> RgbImage {
        let mut s: u32 = 12345;
        RgbImage::from_fn(w, h, |x, y| {
            s = s.wrapping_mul(1_103_515_245).wrapping_add(12345);
            let n = ((s >> 16) % 24) as u32;
            image::Rgb([(40 + x * 120 / w + n) as u8, (60 + y * 100 / h + n) as u8, (90 + n) as u8])
        })
    }

    fn dan_dau(anh: &mut RgbImage, mr: u32, mb: u32, logo: u32, gain: f64) {
        let m = mau(logo);
        let (x0, y0) = (anh.width() - mr - logo, anh.height() - mb - logo);
        for hang in 0..logo {
            for cot in 0..logo {
                let a = (m.tpl[(hang * logo + cot) as usize] * gain).min(1.0);
                let p = anh.get_pixel_mut(x0 + cot, y0 + hang);
                for k in 0..3 {
                    p[k] = (a * 255.0 + (1.0 - a) * f64::from(p[k])).round() as u8;
                }
            }
        }
    }

    fn png(anh: &RgbImage) -> Vec<u8> {
        let mut b = Cursor::new(Vec::new());
        anh.write_to(&mut b, ImageFormat::Png).unwrap();
        b.into_inner()
    }

    fn sai_so_vung(a: &RgbImage, b: &RgbImage, mr: u32, mb: u32, logo: u32) -> f64 {
        let (x0, y0) = (a.width() - mr - logo, a.height() - mb - logo);
        let mut tong = 0.0;
        for y in y0..y0 + logo {
            for x in x0..x0 + logo {
                for k in 0..3 {
                    tong += (f64::from(a.get_pixel(x, y)[k]) - f64::from(b.get_pixel(x, y)[k])).abs();
                }
            }
        }
        tong / f64::from(logo * logo * 3)
    }

    #[test]
    fn go_dau_v1_lon_tren_anh_2048() {
        let goc = anh_nen(2048, 2048);
        let mut co_dau = goc.clone();
        dan_dau(&mut co_dau, 64, 64, 96, 1.0);
        let truoc = sai_so_vung(&goc, &co_dau, 64, 64, 96);
        let ra = image::load_from_memory(&go_dau(&png(&co_dau)).expect("phải dò thấy dấu")).unwrap().to_rgb8();
        let sau = sai_so_vung(&goc, &ra, 64, 64, 96);
        assert!(sau < truoc / 5.0 && sau < 3.0, "trước {truoc:.2}, sau {sau:.2}");
    }

    #[test]
    fn go_dau_mo_v2_tren_anh_1024() {
        let goc = anh_nen(1024, 1024);
        let mut co_dau = goc.clone();
        dan_dau(&mut co_dau, 32, 32, 48, 0.6);
        let ra = image::load_from_memory(&go_dau(&png(&co_dau)).expect("dấu mờ vẫn phải dò thấy")).unwrap().to_rgb8();
        assert!(sai_so_vung(&goc, &ra, 32, 32, 48) < 3.0);
    }

    #[test]
    fn anh_khong_dau_giu_nguyen() {
        assert!(go_dau(&png(&anh_nen(1024, 1024))).is_none());
        assert!(go_dau(&png(&anh_nen(2048, 2048))).is_none());
    }

    #[test]
    fn du_lieu_hong_hay_co_la_khong_panic() {
        assert!(go_dau(b"khong phai anh").is_none());
        assert!(go_dau(&png(&anh_nen(20, 20))).is_none());
        assert!(go_dau(&png(&anh_nen(3000, 40))).is_none());
    }

    #[test]
    fn giu_kenh_alpha_va_dinh_dang() {
        let mut co_dau = anh_nen(1024, 1024);
        dan_dau(&mut co_dau, 32, 32, 48, 1.0);
        let rgba = image::RgbaImage::from_fn(1024, 1024, |x, y| {
            let p = co_dau.get_pixel(x, y);
            image::Rgba([p[0], p[1], p[2], if x < 10 { 0 } else { 255 }])
        });
        let mut b = Cursor::new(Vec::new());
        rgba.write_to(&mut b, ImageFormat::Png).unwrap();
        let ra = go_dau(&b.into_inner()).expect("dò thấy dấu");
        assert_eq!(image::guess_format(&ra).unwrap(), ImageFormat::Png);
        let anh = image::load_from_memory(&ra).unwrap().to_rgba8();
        assert_eq!(anh.get_pixel(0, 0)[3], 0);
        assert_eq!(anh.get_pixel(500, 500)[3], 255);
    }

    #[test]
    fn lam_tron_giong_python() {
        assert_eq!(tron(2.5), 2);
        assert_eq!(tron(3.5), 4);
        assert_eq!(tron(-0.5), 0);
    }
}
