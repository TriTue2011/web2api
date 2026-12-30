//! Tệp gửi kèm và ảnh do Gemini vẽ.
//!
//! Tệp được tải lên kho tạm của Google rồi gắn địa chỉ vào lượt chat, đúng cách trang gemini.google.com làm. Ảnh vẽ xong nằm ở
//! máy chủ ảnh của Google, phải tải về bằng chính phiên đó.

use std::collections::BTreeMap;
use std::time::Duration;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as B64;
use reqwest::header::{COOKIE, LOCATION, REFERER};
use serde_json::{Value, json};

use super::client::{LoiGeminiWeb, MAY_CHU_MAC_DINH, tao_header_cookie_cho_url};
use super::converter::tao_uuid_v4_hoa;
use super::luong_moi::ThongTinPhienMoi;
use crate::anh_ai::yeu_cau::kieu_anh;
use crate::loi::LoiApi;

const TOI_DA_TEP: usize = 10;
const TOI_DA_BYTE: usize = 20 << 20;
const TOI_DA_ANH_VE: usize = 30 << 20;
const TOI_DA_CHUYEN_HUONG: usize = 5;
const TAI_LEN_MAC_DINH: &str = "https://push.clients6.google.com/upload/";
/// Kênh tải lên của trang web khi trang không khai kênh riêng.
const KENH_MAC_DINH: &str = "feeds/mcudyrk2a4khkz";

/// Một tệp khách gửi kèm.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TepVao {
    pub ten: String,
    pub kieu: &'static str,
    pub du_lieu: Vec<u8>,
}

/// Tệp đã nằm ở kho tạm của Google.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TepDaTai {
    pub url: String,
    pub ten: String,
    pub kieu: &'static str,
    pub uuid: String,
}

fn loi_400(tin: &str, ma: &str) -> LoiApi {
    LoiApi::new(400, tin, Some("invalid_request_error"), Some(ma))
}

fn doc_data_url(s: &str) -> Option<Vec<u8>> {
    let (dau, b64) = s.strip_prefix("data:")?.split_once(',')?;
    dau.ends_with(";base64").then(|| B64.decode(b64.trim()).ok()).flatten().filter(|d| !d.is_empty())
}

/// Tách ảnh và PDF khỏi tin nhắn. Phần chữ giữ nguyên chỗ.
pub fn tach(than: &Value) -> Result<(Value, Vec<TepVao>), LoiApi> {
    let mut than = than.clone();
    let mut ra = Vec::new();
    let tin = than["messages"].as_array_mut().map(|a| a.iter_mut()).into_iter().flatten();
    for phan in tin.filter_map(|m| m.get_mut("content").and_then(Value::as_array_mut)).flatten() {
        let du = match phan["type"].as_str() {
            Some("image_url") => phan["image_url"]["url"].as_str().or_else(|| phan["image_url"].as_str()),
            Some("file") => phan["file"]["file_data"].as_str(),
            _ => continue,
        };
        let du = du
            .and_then(doc_data_url)
            .ok_or_else(|| loi_400("Ảnh và tệp phải gửi kèm nội dung dạng «data:…;base64,…»; chưa nhận đường dẫn.", "invalid_file"))?;
        let kieu = kieu_anh(&du)
            .or_else(|| du.starts_with(b"%PDF-").then_some("application/pdf"))
            .ok_or_else(|| loi_400("Tệp gửi kèm không phải ảnh PNG, JPEG, WebP, GIF hay PDF.", "invalid_file"))?;
        if du.len() > TOI_DA_BYTE {
            return Err(loi_400(&format!("Mỗi tệp tối đa {} MB.", TOI_DA_BYTE >> 20), "file_too_large"));
        }
        let mac_dinh = format!("tep-{}.{}", ra.len() + 1, kieu.rsplit('/').next().unwrap_or("bin"));
        let ten: String = phan["file"]["filename"].as_str().unwrap_or("").chars().filter(|c| !c.is_control() && !"/\\\"".contains(*c)).take(120).collect();
        let ten = if ten.trim().is_empty() { mac_dinh } else { ten };
        // Model cần biết tệp nào ứng với chỗ nào trong câu hỏi.
        *phan = json!({"type": "text", "text": format!("[Tệp gửi kèm: {ten}]")});
        ra.push(TepVao { ten, kieu, du_lieu: du });
        if ra.len() > TOI_DA_TEP {
            return Err(loi_400(&format!("Mỗi lượt gửi tối đa {TOI_DA_TEP} tệp."), "too_many_files"));
        }
    }
    Ok((than, ra))
}

/// Địa chỉ do Google trả về chỉ được trỏ tới máy chủ của Google (hoặc đúng máy chủ giả khi kiểm thử).
fn kiem_dich(goc: &str, dich: &str) -> Option<reqwest::Url> {
    let u = reqwest::Url::parse(dich).ok()?;
    let goc = reqwest::Url::parse(goc).ok()?;
    if !u.username().is_empty() || u.password().is_some() {
        return None;
    }
    let hop_le = if goc.as_str().trim_end_matches('/') == MAY_CHU_MAC_DINH {
        let h = u.host_str()?;
        u.scheme() == "https"
            && u.port_or_known_default() == Some(443)
            && [".google.com", ".googleapis.com", ".googleusercontent.com"].iter().any(|d| h.ends_with(d))
    } else {
        u.origin() == goc.origin()
    };
    hop_le.then_some(u)
}

fn loi_gui(e: &reqwest::Error, viec: &str) -> LoiGeminiWeb {
    if e.is_timeout() { LoiGeminiWeb::het_gio(format!("hết giờ khi {viec}")) } else { LoiGeminiWeb::may_chu(format!("không kết nối được khi {viec}")) }
}

/// Tải một tệp lên kho tạm của Google.
pub async fn tai_len(
    http: &reqwest::Client,
    goc: &str,
    phien: &ThongTinPhienMoi,
    cookies: &BTreeMap<String, String>,
    tep: &TepVao,
    han: Duration,
) -> Result<TepDaTai, LoiGeminiWeb> {
    let mac_dinh = if goc == MAY_CHU_MAC_DINH { TAI_LEN_MAC_DINH.to_string() } else { format!("{goc}/upload/") };
    let dich = kiem_dich(goc, phien.tai_len_url.as_deref().unwrap_or(&mac_dinh))
        .ok_or_else(|| LoiGeminiWeb::may_chu("địa chỉ tải tệp lên không thuộc Google"))?;
    let phan = reqwest::multipart::Part::bytes(tep.du_lieu.clone())
        .file_name(tep.ten.clone())
        .mime_str(tep.kieu)
        .map_err(|_| LoiGeminiWeb::may_chu("kiểu tệp không hợp lệ"))?;
    let kenh = if phien.kenh_tai_len.is_empty() { KENH_MAC_DINH } else { &phien.kenh_tai_len };
    let mut rb = http
        .post(dich.clone())
        .header(COOKIE, tao_header_cookie_cho_url(cookies, dich.as_str()))
        .header(REFERER, format!("{MAY_CHU_MAC_DINH}/"))
        .header("X-Tenant-Id", "bard-storage")
        .header("Push-ID", kenh);
    if !phien.client_pctx.is_empty() {
        rb = rb.header("X-Client-Pctx", &phien.client_pctx);
    }
    let resp = rb
        .multipart(reqwest::multipart::Form::new().part("file", phan))
        .timeout(han)
        .send()
        .await
        .map_err(|e| loi_gui(&e, "tải tệp lên Gemini"))?;
    LoiGeminiWeb::kiem_ma_http_voi_headers(resp.status().as_u16(), resp.headers(), "tải tệp lên")?;
    let ok = resp.status().is_success();
    let url = doc_co_tran(resp, 4096, "nhận địa chỉ tệp").await?;
    let url = String::from_utf8(url).unwrap_or_default().trim().to_string();
    if !ok || !url.starts_with('/') || url.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return Err(LoiGeminiWeb::may_chu("Google không trả địa chỉ tệp vừa tải lên"));
    }
    Ok(TepDaTai { url, ten: tep.ten.clone(), kieu: tep.kieu, uuid: tao_uuid_v4_hoa().to_lowercase() })
}

async fn doc_co_tran(mut resp: reqwest::Response, tran: usize, viec: &str) -> Result<Vec<u8>, LoiGeminiWeb> {
    let mut ra = Vec::new();
    while let Some(m) = resp.chunk().await.map_err(|e| loi_gui(&e, viec))? {
        if ra.len() + m.len() > tran {
            return Err(LoiGeminiWeb::may_chu(format!("phản hồi quá lớn khi {viec}")));
        }
        ra.extend_from_slice(&m);
    }
    Ok(ra)
}

/// Địa chỉ mặc định là bản xem trước 1024 điểm ảnh; xin bản 2048.
fn ban_lon(url: &str) -> String {
    if url.contains("=s1024-rj") { url.replace("=s1024-rj", "=s2048-rj") } else if url.contains("=s2048-rj") { url.to_string() } else { format!("{url}=s2048-rj") }
}

/// Tải một ảnh Gemini vừa vẽ. Tự đi theo chuyển hướng để kiểm từng đích và chỉ gửi cookie đúng miền.
pub async fn tai_anh_ve(
    http: &reqwest::Client,
    goc: &str,
    cookies: &BTreeMap<String, String>,
    url: &str,
    han: Duration,
) -> Result<Vec<u8>, LoiGeminiWeb> {
    let mut dich = kiem_dich(goc, &ban_lon(url));
    for _ in 0..=TOI_DA_CHUYEN_HUONG {
        let u = dich.ok_or_else(|| LoiGeminiWeb::may_chu("địa chỉ ảnh không thuộc Google"))?;
        let ck = tao_header_cookie_cho_url(cookies, u.as_str());
        let mut rb = http.get(u.clone()).header(REFERER, format!("{MAY_CHU_MAC_DINH}/")).timeout(han);
        if !ck.is_empty() {
            rb = rb.header(COOKIE, ck);
        }
        let resp = rb.send().await.map_err(|e| loi_gui(&e, "tải ảnh Gemini vẽ"))?;
        if resp.status().is_redirection() {
            let toi = resp.headers().get(LOCATION).and_then(|v| v.to_str().ok()).and_then(|l| u.join(l).ok());
            dich = toi.and_then(|t| kiem_dich(goc, t.as_str()));
            continue;
        }
        if !resp.status().is_success() {
            return Err(LoiGeminiWeb::may_chu(format!("máy chủ ảnh trả mã {}", resp.status().as_u16())));
        }
        let anh = doc_co_tran(resp, TOI_DA_ANH_VE, "tải ảnh Gemini vẽ").await?;
        return if kieu_anh(&anh).is_some() { Ok(anh) } else { Err(LoiGeminiWeb::may_chu("máy chủ ảnh không trả ảnh")) };
    }
    Err(LoiGeminiWeb::may_chu("máy chủ ảnh chuyển hướng quá nhiều lần"))
}

/// Byte đầu là MP4/MOV (hộp `ftyp`) hoặc WebM (EBML).
pub fn kieu_video(b: &[u8]) -> Option<&'static str> {
    if b.get(4..8) == Some(b"ftyp") {
        Some("video/mp4")
    } else if b.starts_with(&[0x1a, 0x45, 0xdf, 0xa3]) {
        Some("video/webm")
    } else {
        None
    }
}

/// Mỗi lần hỏi lại khi máy chủ còn đang dựng video (mã 206), và số lần hỏi tối đa. Đường gọi tự dừng ở hạn 15 phút của `/v1/videos`.
const CHO_VIDEO: Duration = Duration::from_secs(10);
const LAN_CHO_VIDEO: usize = 90;

/// Tải video Gemini vừa tạo. `ds_url` là mọi địa chỉ trong khối video (có cả ảnh xem trước): lấy địa chỉ đầu tiên trả về
/// byte video thật (kiểm bằng [`kieu_video`]). Mã 206 nghĩa là còn đang dựng: bỏ phần thân, chờ rồi hỏi lại.
pub async fn tai_video_ve(
    http: &reqwest::Client,
    goc: &str,
    cookies: &BTreeMap<String, String>,
    ds_url: &[String],
    han: Duration,
) -> Result<Vec<u8>, LoiGeminiWeb> {
    let tran = crate::tao_video::VIDEO_TOI_DA_MB << 20;
    let mut loi = LoiGeminiWeb::may_chu("Gemini không trả địa chỉ video nào");
    'url: for url in ds_url {
        for _ in 0..LAN_CHO_VIDEO {
            let mut dich = kiem_dich(goc, url);
            let mut resp = None;
            for _ in 0..=TOI_DA_CHUYEN_HUONG {
                let Some(u) = dich.take() else { break };
                let ck = tao_header_cookie_cho_url(cookies, u.as_str());
                let mut rb = http.get(u.clone()).header(REFERER, format!("{MAY_CHU_MAC_DINH}/")).timeout(han);
                if !ck.is_empty() {
                    rb = rb.header(COOKIE, ck);
                }
                let r = rb.send().await.map_err(|e| loi_gui(&e, "tải video Gemini"))?;
                if r.status().is_redirection() {
                    let toi = r.headers().get(LOCATION).and_then(|v| v.to_str().ok()).and_then(|l| u.join(l).ok());
                    dich = toi.and_then(|t| kiem_dich(goc, t.as_str()));
                    continue;
                }
                resp = Some(r);
                break;
            }
            let Some(r) = resp else {
                loi = LoiGeminiWeb::may_chu("địa chỉ video không thuộc Google hoặc chuyển hướng quá nhiều lần");
                continue 'url;
            };
            match r.status().as_u16() {
                206 => {
                    drop(r);
                    tokio::time::sleep(CHO_VIDEO).await;
                }
                200 => {
                    let b = doc_co_tran(r, tran, "tải video Gemini").await?;
                    if kieu_video(&b).is_some() {
                        return Ok(b);
                    }
                    loi = LoiGeminiWeb::may_chu("địa chỉ trong khối video không trả về video");
                    continue 'url;
                }
                m => {
                    loi = LoiGeminiWeb::may_chu(format!("máy chủ video trả mã {m}"));
                    continue 'url;
                }
            }
        }
        loi = LoiGeminiWeb::het_gio("Gemini dựng video quá lâu");
    }
    Err(loi)
}

/// Nhận dạng âm thanh bằng cấu trúc tệp, không theo đuôi URL. MP4 video thường không phải nhạc;
/// mẫu cắt cụt chỉ có dấu hiệu đầu mà thiếu dữ liệu tương ứng thì loại.
pub fn kieu_nhac(b: &[u8]) -> Option<&'static str> {
    // Khung MPEG phải đủ độ dài suy từ header, không chỉ đủ byte đồng bộ.
    fn khung_mpeg(b: &[u8]) -> bool {
        if b.len() < 4 || b[0] != 0xff || b[1] & 0xe0 != 0xe0 {
            return false;
        }
        let phien_ban = (b[1] >> 3) & 3;
        let lop = (b[1] >> 1) & 3;
        let chi_so_bit = (b[2] >> 4) & 15;
        let chi_so_mau = (b[2] >> 2) & 3;
        if phien_ban == 1 || lop == 0 || chi_so_bit == 0 || chi_so_bit == 15 || chi_so_mau == 3 {
            return false;
        }
        let i = usize::from(chi_so_bit - 1);
        let bit = match (phien_ban, lop) {
            (3, 3) => [32, 64, 96, 128, 160, 192, 224, 256, 288, 320, 352, 384, 416, 448][i],
            (3, 2) => [32, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320, 384][i],
            (3, 1) => [32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320][i],
            (_, 3) => [32, 48, 56, 64, 80, 96, 112, 128, 144, 160, 176, 192, 224, 256][i],
            _ => [8, 16, 24, 32, 40, 48, 56, 64, 80, 96, 112, 128, 144, 160][i],
        };
        let mau = [44_100, 48_000, 32_000][usize::from(chi_so_mau)]
            / match phien_ban {
                3 => 1,
                2 => 2,
                _ => 4,
            };
        let dem = usize::from((b[2] >> 1) & 1);
        let dai = if lop == 3 {
            ((12 * bit * 1000 / mau) + dem) * 4
        } else if lop == 1 && phien_ban != 3 {
            72 * bit * 1000 / mau + dem
        } else {
            144 * bit * 1000 / mau + dem
        };
        dai >= 4 && b.len() >= dai
    }

    // Duyệt mọi khối RIFF theo kích thước và byte đệm: JUNK/bext trước fmt vẫn hợp lệ.
    fn wav(b: &[u8]) -> bool {
        if b.len() < 12 || &b[0..4] != b"RIFF" || &b[8..12] != b"WAVE" {
            return false;
        }
        let co_riff = u32::from_le_bytes([b[4], b[5], b[6], b[7]]) as usize;
        let Some(het) = 8_usize.checked_add(co_riff) else { return false };
        if het < 12 || het > b.len() {
            return false;
        }
        let (mut vi_tri, mut co_fmt, mut co_data) = (12_usize, false, false);
        while vi_tri + 8 <= het {
            let ten = &b[vi_tri..vi_tri + 4];
            let co = u32::from_le_bytes([b[vi_tri + 4], b[vi_tri + 5], b[vi_tri + 6], b[vi_tri + 7]]) as usize;
            let dau = vi_tri + 8;
            let Some(cuoi) = dau.checked_add(co) else { return false };
            if cuoi > het {
                return false;
            }
            if ten == b"fmt " && co >= 16 {
                let p = &b[dau..cuoi];
                let dang = u16::from_le_bytes([p[0], p[1]]);
                let kenh = u16::from_le_bytes([p[2], p[3]]);
                let mau = u32::from_le_bytes([p[4], p[5], p[6], p[7]]);
                co_fmt = dang != 0 && kenh > 0 && mau > 0;
            } else if ten == b"data" {
                if !co_fmt || co == 0 {
                    return false;
                }
                co_data = true;
            }
            vi_tri = cuoi + (co & 1);
            if vi_tri > het {
                if cuoi == het {
                    vi_tri = het;
                } else {
                    return false;
                }
            }
        }
        co_fmt && co_data && vi_tri == het
    }

    // Trang OGG đầu phải trọn vẹn và mang đầu gói Vorbis, Opus hoặc FLAC.
    fn ogg(b: &[u8]) -> bool {
        if b.len() < 27 || !b.starts_with(b"OggS") || b[4] != 0 || b[5] & !7 != 0 || b[5] & 2 == 0 {
            return false;
        }
        let so_doan = usize::from(b[26]);
        if so_doan == 0 || b.len() < 27 + so_doan {
            return false;
        }
        let dau = 27 + so_doan;
        let dai: usize = b[27..dau].iter().map(|x| usize::from(*x)).sum();
        let Some(het) = dau.checked_add(dai) else { return false };
        if dai == 0 || het > b.len() {
            return false;
        }
        let than = &b[dau..het];
        than.starts_with(b"\x01vorbis") || than.starts_with(b"OpusHead") || than.starts_with(b"\x7fFLAC")
    }

    // M4A phải có ftyp nhãn tiếng, mdat có dữ liệu và mục mẫu mp4a trong moov.
    fn m4a(b: &[u8]) -> bool {
        fn cac_hop<'a>(b: &'a [u8]) -> Option<Vec<(&'a [u8], &'a [u8])>> {
            let mut ra = Vec::new();
            let mut vi_tri = 0_usize;
            while vi_tri < b.len() {
                if b.len() - vi_tri < 8 {
                    return None;
                }
                let co32 = u32::from_be_bytes([b[vi_tri], b[vi_tri + 1], b[vi_tri + 2], b[vi_tri + 3]]);
                let ten = &b[vi_tri + 4..vi_tri + 8];
                let (dau, co) = match co32 {
                    1 => {
                        if b.len() - vi_tri < 16 {
                            return None;
                        }
                        let co = u64::from_be_bytes([
                            b[vi_tri + 8], b[vi_tri + 9], b[vi_tri + 10], b[vi_tri + 11],
                            b[vi_tri + 12], b[vi_tri + 13], b[vi_tri + 14], b[vi_tri + 15],
                        ]);
                        (vi_tri + 16, usize::try_from(co).ok()?)
                    }
                    0 => (vi_tri + 8, b.len() - vi_tri),
                    n => (vi_tri + 8, n as usize),
                };
                if co < dau - vi_tri || co > b.len() - vi_tri {
                    return None;
                }
                ra.push((ten, &b[dau..vi_tri + co]));
                vi_tri += co;
            }
            Some(ra)
        }
        fn tim<'a>(ds: &[(&'a [u8], &'a [u8])], ten: &[u8]) -> Option<&'a [u8]> {
            ds.iter().find(|(t, _)| *t == ten).map(|(_, p)| *p)
        }

        let Some(ds) = cac_hop(b) else { return false };
        let Some((ten_ftyp, ftyp)) = ds.first().copied() else { return false };
        if ten_ftyp != b"ftyp" || ftyp.len() < 8 {
            return false;
        }
        let nhan = |x: &[u8]| matches!(x, b"M4A " | b"M4B " | b"mp4a");
        if !nhan(&ftyp[0..4]) && !ftyp[8..].chunks_exact(4).any(nhan) {
            return false;
        }
        if !ds.iter().any(|(t, p)| *t == b"mdat" && !p.is_empty()) {
            return false;
        }
        let Some(moov) = tim(&ds, b"moov") else { return false };
        let Some(trak) = cac_hop(moov).and_then(|ds| tim(&ds, b"trak")) else { return false };
        let Some(mdia) = cac_hop(trak).and_then(|ds| tim(&ds, b"mdia")) else { return false };
        let Some(minf) = cac_hop(mdia).and_then(|ds| tim(&ds, b"minf")) else { return false };
        let Some(stbl) = cac_hop(minf).and_then(|ds| tim(&ds, b"stbl")) else { return false };
        let Some(stsd) = cac_hop(stbl).and_then(|ds| tim(&ds, b"stsd")) else { return false };
        if stsd.len() < 8 || u32::from_be_bytes([stsd[4], stsd[5], stsd[6], stsd[7]]) == 0 {
            return false;
        }
        let Some(muc) = cac_hop(&stsd[8..]) else { return false };
        matches!(muc.first(), Some((ten, p)) if *ten == b"mp4a" && p.len() >= 28)
    }

    let dau = if b.starts_with(b"ID3") {
        if b.len() < 10 || b[3] == 0xff || b[4] == 0xff || b[6..10].iter().any(|x| x & 0x80 != 0) {
            return None;
        }
        let co_the = (usize::from(b[6]) << 21)
            | (usize::from(b[7]) << 14)
            | (usize::from(b[8]) << 7)
            | usize::from(b[9]);
        10 + co_the + if b[5] & 0x10 != 0 { 10 } else { 0 }
    } else {
        0
    };
    if b.get(dau..).is_some_and(khung_mpeg) {
        Some("audio/mpeg")
    } else if wav(b) {
        Some("audio/wav")
    } else if ogg(b) {
        Some("audio/ogg")
    } else if m4a(b) {
        Some("audio/mp4")
    } else {
        None
    }
}

const TOI_DA_NHAC: usize = 10 << 20;
const CHO_NHAC: Duration = Duration::from_secs(2);
const LAN_CHO_NHAC: usize = 90;

/// Tải nhạc Gemini vừa tạo: ưu tiên URL tệp tiếng và URL không đuôi trước MP4, ảnh bìa sau cùng;
/// 206 là đang dựng, chờ rồi hỏi lại trong một hạn chờ chung cho mọi URL.
/// Kiểm từng đích và chuyển hướng như video; trần 10 MiB ngay trong lúc đọc.
pub async fn tai_nhac_ve(
    http: &reqwest::Client,
    goc: &str,
    cookies: &BTreeMap<String, String>,
    ds_url: &[String],
    han: Duration,
) -> Result<(Vec<u8>, &'static str), LoiGeminiWeb> {
    let uu_tien = |u: &String| {
        let duong = u.split(['?', '#']).next().unwrap_or(u);
        let ten = duong.rsplit('/').next().unwrap_or(duong);
        let duoi = ten.rsplit_once('.').map(|(_, d)| d.to_ascii_lowercase()).unwrap_or_default();
        match duoi.as_str() {
            "mp3" | "wav" | "ogg" | "m4a" => 0,
            "mp4" => 2,
            "png" | "jpg" | "jpeg" | "webp" | "gif" => 3,
            _ => 1,
        }
    };
    let mut ds: Vec<&String> = ds_url.iter().collect();
    ds.sort_by_key(|u| uu_tien(u));
    let mut loi = LoiGeminiWeb::may_chu("Gemini không trả địa chỉ nhạc nào");
    let mut con_cho = LAN_CHO_NHAC;
    'url: for url in ds {
        loop {
            let mut dich = kiem_dich(goc, url);
            let mut resp = None;
            for _ in 0..=TOI_DA_CHUYEN_HUONG {
                let Some(u) = dich.take() else { break };
                let ck = tao_header_cookie_cho_url(cookies, u.as_str());
                let mut rb = http.get(u.clone()).header(REFERER, format!("{MAY_CHU_MAC_DINH}/")).timeout(han);
                if !ck.is_empty() {
                    rb = rb.header(COOKIE, ck);
                }
                let r = match rb.send().await {
                    Ok(r) => r,
                    Err(e) => {
                        if loi.loai != super::client::LoaiLoiGemini::HetGio {
                            loi = loi_gui(&e, "tải nhạc Gemini");
                        }
                        continue 'url;
                    }
                };
                if r.status().is_redirection() {
                    let toi = r.headers().get(LOCATION).and_then(|v| v.to_str().ok()).and_then(|l| u.join(l).ok());
                    dich = toi.and_then(|t| kiem_dich(goc, t.as_str()));
                    continue;
                }
                resp = Some(r);
                break;
            }
            let Some(r) = resp else {
                if loi.loai != super::client::LoaiLoiGemini::HetGio {
                    loi = LoiGeminiWeb::may_chu("địa chỉ nhạc không thuộc Google hoặc chuyển hướng quá nhiều lần");
                }
                continue 'url;
            };
            match r.status().as_u16() {
                206 => {
                    drop(r);
                    if con_cho == 0 {
                        loi = LoiGeminiWeb::het_gio("Gemini dựng nhạc quá lâu");
                        continue 'url;
                    }
                    con_cho -= 1;
                    tokio::time::sleep(CHO_NHAC).await;
                }
                200 => {
                    match doc_co_tran(r, TOI_DA_NHAC, "tải nhạc Gemini").await {
                        Ok(b) => {
                            if let Some(kieu) = kieu_nhac(&b) {
                                return Ok((b, kieu));
                            }
                            if loi.loai != super::client::LoaiLoiGemini::HetGio {
                                loi = LoiGeminiWeb::may_chu("địa chỉ trong khối nhạc không trả về âm thanh");
                            }
                        }
                        Err(e) => {
                            if loi.loai != super::client::LoaiLoiGemini::HetGio {
                                loi = e;
                            }
                        }
                    }
                    continue 'url;
                }
                m => {
                    if loi.loai != super::client::LoaiLoiGemini::HetGio {
                        loi = LoiGeminiWeb::may_chu(format!("máy chủ nhạc trả mã {m}"));
                    }
                    continue 'url;
                }
            }
        }
    }
    Err(loi)
}

/// Ảnh chèn vào câu trả lời chat.
pub fn anh_markdown(anh: &[u8]) -> String {
    format!("\n\n![Ảnh]({})", data_url(anh))
}

fn data_url(anh: &[u8]) -> String {
    format!("data:{};base64,{}", kieu_anh(anh).unwrap_or("image/png"), B64.encode(anh))
}

#[cfg(test)]
mod tests {
    use super::*;

    const PNG: &[u8] = &[0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a, 1];

    #[test]
    fn tach_anh_va_pdf_giu_chu() {
        let pdf = format!("data:application/pdf;base64,{}", B64.encode(b"%PDF-1.7 x"));
        let than = json!({"messages": [{"role": "user", "content": [
            {"type": "text", "text": "So sánh"},
            {"type": "image_url", "image_url": {"url": data_url(PNG)}},
            {"type": "file", "file": {"filename": "../hop\"dong.pdf", "file_data": pdf}},
        ]}]});
        let (sach, tep) = tach(&than).expect("tách");
        assert_eq!(tep.iter().map(|t| (t.ten.as_str(), t.kieu)).collect::<Vec<_>>(), [("tep-1.png", "image/png"), ("..hopdong.pdf", "application/pdf")]);
        assert_eq!(sach["messages"][0]["content"][0]["text"], "So sánh");
        assert_eq!(sach["messages"][0]["content"][2]["text"], "[Tệp gửi kèm: ..hopdong.pdf]");
        assert!(crate::nha_cung_cap::chi_nhan_chu(&sach).is_ok());

        for url in ["https://vi-du.test/a.png", "data:image/png;base64,", "data:text/plain;base64,YWJj"] {
            let than = json!({"messages": [{"role": "user", "content": [{"type": "image_url", "image_url": {"url": url}}]}]});
            assert_eq!(tach(&than).expect_err(url).ma, 400, "{url}");
        }
    }

    #[test]
    fn nhan_dang_nhac_bang_byte_dau() {
        // Header ff fb 90 khai khung MPEG dài 417 byte.
        let mut khung = vec![0xff, 0xfb, 0x90, 0];
        khung.resize(417, 0);
        assert_eq!(kieu_nhac(&khung), Some("audio/mpeg"));
        let mut mp3 = b"ID3\x04\0\0\0\0\0\0".to_vec();
        mp3.extend(&khung);
        assert_eq!(kieu_nhac(&mp3), Some("audio/mpeg"));
        assert_eq!(kieu_nhac(&khung[..64]), None, "khung MP3 cắt cụt");
        assert_eq!(kieu_nhac(&mp3[..10 + 64]), None, "MP3 có ID3 nhưng khung cắt cụt");
        // Thẻ ID3 khai dài hơn tệp: loại, không panic.
        assert_eq!(kieu_nhac(b"ID3\x04\0\0\0\0\0\x20"), None);

        fn doan(loai: &[u8; 4], du_lieu: &[u8]) -> Vec<u8> {
            let mut ra = loai.to_vec();
            ra.extend((du_lieu.len() as u32).to_le_bytes());
            ra.extend(du_lieu);
            if du_lieu.len() % 2 == 1 {
                ra.push(0);
            }
            ra
        }
        let mut fmt = vec![1, 0, 1, 0];
        fmt.extend(44_100_u32.to_le_bytes());
        fmt.extend(88_200_u32.to_le_bytes());
        fmt.extend([2, 0, 16, 0]);
        let dung_wav = |co_data: bool| {
            let mut wav = b"RIFF\0\0\0\0WAVE".to_vec();
            wav.extend(doan(b"JUNK", &[1, 2, 3]));
            wav.extend(doan(b"fmt ", &fmt));
            if co_data {
                wav.extend(doan(b"data", &[0, 0]));
            }
            let co = (wav.len() - 8) as u32;
            wav[4..8].copy_from_slice(&co.to_le_bytes());
            wav
        };
        assert_eq!(kieu_nhac(&dung_wav(true)), Some("audio/wav"), "JUNK lẻ byte trước fmt");
        assert_eq!(kieu_nhac(&dung_wav(false)), None, "WAV thiếu data");

        let mut ogg = b"OggS".to_vec();
        ogg.extend([0, 2]);
        ogg.extend([0; 8]);
        ogg.extend(1_u32.to_le_bytes());
        ogg.extend(0_u32.to_le_bytes());
        ogg.extend(0_u32.to_le_bytes());
        ogg.extend([1, 19]);
        ogg.extend(b"OpusHead");
        ogg.extend([1, 2, 0, 0]);
        ogg.extend(48_000_u32.to_le_bytes());
        ogg.extend([0, 0, 0]);
        assert_eq!(kieu_nhac(&ogg), Some("audio/ogg"));
        assert_eq!(kieu_nhac(&ogg[..ogg.len() - 1]), None, "trang OGG cắt cụt");

        fn hop(loai: &[u8; 4], du_lieu: &[u8]) -> Vec<u8> {
            let mut ra = ((du_lieu.len() + 8) as u32).to_be_bytes().to_vec();
            ra.extend(loai);
            ra.extend(du_lieu);
            ra
        }
        let ftyp = hop(b"ftyp", b"M4A \0\0\0\0M4A mp4a");
        let mdat = hop(b"mdat", &[1, 2, 3, 4]);
        let mut stsd_noi = vec![0; 8];
        stsd_noi[7] = 1;
        stsd_noi.extend(hop(b"mp4a", &[0; 28]));
        let stsd = hop(b"stsd", &stsd_noi);
        let moov = hop(b"moov", &hop(b"trak", &hop(b"mdia", &hop(b"minf", &hop(b"stbl", &stsd)))));
        let m4a = [ftyp.clone(), mdat.clone(), moov].concat();
        assert_eq!(kieu_nhac(&m4a), Some("audio/mp4"));
        assert_eq!(kieu_nhac(&ftyp), None, "M4A chỉ có ftyp");
        // Hộp khai kích thước 64 bit cực lớn: loại, không tràn số.
        let hop_lon = [&[0, 0, 0, 1][..], b"mdat", &u64::MAX.to_be_bytes()].concat();
        assert_eq!(kieu_nhac(&[ftyp.clone(), hop_lon].concat()), None);
        assert_eq!(kieu_nhac(&[ftyp, mdat].concat()), None, "M4A thiếu moov/mp4a");

        for gia in [
            b"\0\0\0\x18ftypmp42\0\0\0\0".to_vec(),
            PNG.to_vec(),
            b"<html>nhac.mp3</html>".to_vec(),
            b"RIFF\x24\0\0\0WEBP".to_vec(),
            b"ID3".to_vec(),
            b"ID3\x04\0\0\0".to_vec(),
            vec![0xff, 0xfb, 0x90],
            b"OggS".to_vec(),
            {
                let mut ogg_gia = b"OggS\0\x02".to_vec();
                ogg_gia.resize(64, 0);
                ogg_gia
            },
        ] {
            assert_eq!(kieu_nhac(&gia), None, "{gia:?}");
        }
    }

    #[test]
    fn chi_tai_tu_may_chu_google() {
        let g = |u: &str| kiem_dich(MAY_CHU_MAC_DINH, u).is_some();
        assert!(g("https://lh3.googleusercontent.com/a=s2048-rj") && g("https://push.clients6.google.com/upload/"));
        for la in ["http://lh3.google.com/a", "https://google.com.ke-xau.test/", "https://evilgoogle.com/", "https://a:b@lh3.google.com/", "https://lh3.google.com:8443/", "https://127.0.0.1/"] {
            assert!(!g(la), "{la}");
        }
        assert!(kiem_dich("http://127.0.0.1:9", "http://127.0.0.1:9/x").is_some());
        assert!(kiem_dich("http://127.0.0.1:9", "https://lh3.google.com/x").is_none());
    }
}
