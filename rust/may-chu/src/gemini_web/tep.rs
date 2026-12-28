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

/// Nhận dạng âm thanh bằng cấu trúc đầu tệp, không theo đuôi URL. MP4 video thường không phải nhạc;
/// mẫu cắt cụt chỉ có dấu hiệu đầu mà thiếu cấu trúc tối thiểu thì loại.
pub fn kieu_nhac(b: &[u8]) -> Option<&'static str> {
    // Khung MPEG audio: đồng bộ 11 bit, phiên bản/lớp hợp lệ, chỉ số tốc độ bit và tần số lấy mẫu dùng được.
    let khung_mpeg = |b: &[u8]| {
        b.len() >= 36
            && b[0] == 0xff
            && b[1] & 0xe0 == 0xe0
            && b[1] & 0x18 != 0x08
            && b[1] & 0x06 != 0
            && b[2] & 0xf0 != 0
            && b[2] & 0xf0 != 0xf0
            && b[2] & 0x0c != 0x0c
    };
    // Thẻ ID3v2 đủ 10 byte đầu: phiên bản khác 0xFF, kích thước syncsafe, và sau thẻ phải có khung MPEG.
    let id3 = b.len() >= 10
        && b.starts_with(b"ID3")
        && b[3] != 0xff
        && b[4] != 0xff
        && b[6..10].iter().all(|x| x & 0x80 == 0)
        && b.get(10 + ((usize::from(b[6]) << 21) | (usize::from(b[7]) << 14) | (usize::from(b[8]) << 7) | usize::from(b[9]))..).is_some_and(khung_mpeg);
    if id3 || khung_mpeg(b) {
        Some("audio/mpeg")
    } else if b.len() >= 44 && &b[0..4] == b"RIFF" && &b[8..12] == b"WAVE" && &b[12..16] == b"fmt " {
        Some("audio/wav")
    } else if b.len() >= 58 && b.starts_with(b"OggS") && b[4] == 0 {
        Some("audio/ogg")
    } else if b.len() >= 24
        && &b[4..8] == b"ftyp"
        && matches!(&b[8..12], b"M4A " | b"M4B " | b"mp4a")
        && (16..=b.len()).contains(&(u32::from_be_bytes([b[0], b[1], b[2], b[3]]) as usize))
    {
        Some("audio/mp4")
    } else {
        None
    }
}

const TOI_DA_NHAC: usize = 10 << 20;
const CHO_NHAC: Duration = Duration::from_secs(2);
const LAN_CHO_NHAC: usize = 90;

/// Tải nhạc Gemini vừa tạo: ưu tiên URL tệp tiếng trước MP4, bỏ ảnh bìa; 206 là đang dựng, chờ rồi hỏi lại.
/// Kiểm từng đích và chuyển hướng như video; trần 10 MiB ngay trong lúc đọc.
pub async fn tai_nhac_ve(
    http: &reqwest::Client,
    goc: &str,
    cookies: &BTreeMap<String, String>,
    ds_url: &[String],
    han: Duration,
) -> Result<(Vec<u8>, &'static str), LoiGeminiWeb> {
    let uu_tien = |u: &String| {
        let duoi = u.split(['?', '#']).next().unwrap_or(u).rsplit('.').next().unwrap_or("").to_ascii_lowercase();
        match duoi.as_str() {
            "mp3" | "wav" | "ogg" | "m4a" => 0,
            "mp4" => 1,
            _ => 2,
        }
    };
    let mut ds: Vec<&String> = ds_url.iter().collect();
    ds.sort_by_key(|u| uu_tien(u));
    let mut loi = LoiGeminiWeb::may_chu("Gemini không trả địa chỉ nhạc nào");
    'url: for url in ds {
        for _ in 0..LAN_CHO_NHAC {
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
                loi = LoiGeminiWeb::may_chu("địa chỉ nhạc không thuộc Google hoặc chuyển hướng quá nhiều lần");
                continue 'url;
            };
            match r.status().as_u16() {
                206 => {
                    drop(r);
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
        loi = LoiGeminiWeb::het_gio("Gemini dựng nhạc quá lâu");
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
        let mut mp3 = b"ID3\x04\0\0\0\0\0\0\xff\xfb\x90\0".to_vec();
        mp3.resize(64, 0);
        assert_eq!(kieu_nhac(&mp3), Some("audio/mpeg"));
        let mut khung = vec![0xff, 0xfb, 0x90, 0];
        khung.resize(64, 0);
        assert_eq!(kieu_nhac(&khung), Some("audio/mpeg"));
        // Thẻ ID3 khai dài hơn tệp: loại, không panic.
        assert_eq!(kieu_nhac(b"ID3\x04\0\0\0\0\0\x20"), None);
        let mut wav = b"RIFF\x24\0\0\0WAVEfmt ".to_vec();
        wav.resize(44, 0);
        assert_eq!(kieu_nhac(&wav), Some("audio/wav"));
        let mut ogg = b"OggS\0\x02".to_vec();
        ogg.resize(64, 0);
        assert_eq!(kieu_nhac(&ogg), Some("audio/ogg"));
        assert_eq!(kieu_nhac(b"\0\0\0\x18ftypM4A \0\0\0\0M4A mp4a"), Some("audio/mp4"));
        for gia in [&b"\0\0\0\x18ftypmp42\0\0\0\0"[..], PNG, b"<html>nhac.mp3</html>", b"RIFF\x24\0\0\0WEBP", b"ID3", b"ID3\x04\0\0\0", &[0xff, 0xfb, 0x90][..], b"OggS"] {
            assert_eq!(kieu_nhac(gia), None, "{gia:?}");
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
