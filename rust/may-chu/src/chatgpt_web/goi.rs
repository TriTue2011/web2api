//! Gọi chatgpt.com bằng khoá phiên của tài khoản: HTTP, phân loại lỗi, tải tệp.

use std::time::Duration;

use reqwest::{Method, RequestBuilder, Response};
use serde_json::{Value, json};

use super::hoi_thoai::TepDaTai;
use super::{TEN, UA};
use crate::anh_ai::yeu_cau::AnhVao;
use crate::be_tai_khoan::LyDo;
use crate::chuyen_tiep_openai::ket_noi_ghim;
use crate::loi::LoiApi;
use crate::module_rust::cameranha::kich_thuoc_jpeg;
use crate::tuyen::doc_phan_hoi_co_tran;

const TRAN_JSON: usize = 16 * 1024 * 1024;
const TRAN_ANH: usize = 25 * 1024 * 1024;

/// Lỗi trả khách. `ly_do` có thì lỗi thuộc về tài khoản, tài khoản khác có thể làm được.
#[derive(Debug)]
pub(super) struct Hong {
    pub loi: LoiApi,
    pub ly_do: Option<LyDo>,
    pub hoi_sau: Option<u64>,
}

impl From<LoiApi> for Hong {
    fn from(loi: LoiApi) -> Self {
        Self { loi, ly_do: None, hoi_sau: None }
    }
}

pub(super) fn loi(ma: u16, tin: &str, code: &str) -> Hong {
    LoiApi::new(ma, format!("{TEN}: {tin}"), Some("api_error"), Some(code)).into()
}

/// Lời báo lỗi của OpenAI, để người dùng thấy đúng nguyên nhân.
fn loi_cua_nguon(raw: &[u8]) -> Option<String> {
    let v: Value = serde_json::from_slice(raw).ok()?;
    let d = &v["detail"];
    let chu = d.as_str().or(d["message"].as_str()).or(v["error"]["message"].as_str())?;
    Some(chu.chars().filter(|c| !c.is_control()).take(200).collect())
}

/// Số giây tới lúc dùng lại được mà OpenAI ghi trong thân lỗi 429.
pub(super) fn cho_trong_than(than: &Value) -> Option<u64> {
    than["detail"]["clears_in"].as_u64()
}

pub(super) fn phan_loai(ma: u16, cho: Option<u64>, raw: &[u8]) -> Hong {
    let ke = loi_cua_nguon(raw).map(|c| format!(" OpenAI báo: «{c}»")).unwrap_or_default();
    let (mut h, ly_do) = match ma {
        401 => (loi(503, &format!("{}{ke}", LyDo::CanDangNhapLai.thong_diep()), "no_account_available"), Some(LyDo::CanDangNhapLai)),
        // Bị từ chối vì nghi ngờ thiết bị: đổi tài khoản không giúp gì, chỉ kéo thêm tài khoản khác bị nghi.
        403 => (loi(502, &format!("bị từ chối (403).{ke}"), "upstream_forbidden"), None),
        429 => (loi(429, &format!("{}{ke}", LyDo::HetHanMuc.thong_diep()), "rate_limit_exceeded"), Some(LyDo::HetHanMuc)),
        400..=499 => (loi(400, &format!("không nhận yêu cầu ({ma}).{ke}"), "upstream_rejected"), None),
        _ => (loi(502, &format!("máy chủ lỗi {ma}.{ke}"), "upstream_error"), None),
    };
    (h.ly_do, h.hoi_sau) = (ly_do, cho);
    h
}

/// Kết nối đã ghim địa chỉ, dùng cho một lượt của một tài khoản.
pub(super) struct Noi {
    client: reqwest::Client,
    goc: String,
    khoa: String,
    loopback: bool,
}

impl Noi {
    pub(super) async fn mo(goc: &str, khoa: &str, loopback: bool, im: Duration) -> Result<Self, Hong> {
        let (client, goc) = ket_noi_ghim(goc, TEN, loopback, im, true).await?;
        Ok(Self { client, goc, khoa: khoa.to_string(), loopback })
    }

    pub(super) fn yeu_cau(&self, cach: Method, duong: &str) -> RequestBuilder {
        self.client.request(cach, format!("{}{duong}", self.goc)).bearer_auth(&self.khoa).header("User-Agent", UA)
    }

    /// Gửi; `Ok` khi máy chủ trả 2xx.
    pub(super) async fn gui(&self, rb: RequestBuilder) -> Result<Response, Hong> {
        let r = rb.send().await.map_err(|e| if e.is_timeout() { loi(504, "không trả lời kịp", "timeout") } else { loi(502, "không kết nối được", "upstream_unreachable") })?;
        if r.status().is_success() {
            return Ok(r);
        }
        let ma = r.status().as_u16();
        let cho = r.headers().get("retry-after").and_then(|v| v.to_str().ok()?.trim().parse().ok());
        let raw = doc_phan_hoi_co_tran(r, 64 * 1024, 5.0, TEN).await.unwrap_or_default();
        let cho = cho.or_else(|| cho_trong_than(&serde_json::from_slice(&raw).ok()?));
        Err(phan_loai(ma, cho, &raw))
    }

    pub(super) async fn json(&self, rb: RequestBuilder) -> Result<Value, Hong> {
        let raw = doc_phan_hoi_co_tran(self.gui(rb).await?, TRAN_JSON, 30.0, TEN).await?;
        serde_json::from_slice(&raw).map_err(|_| loi(502, "trả về dữ liệu không đọc được", "upstream_shape_changed"))
    }

    /// Tải ảnh lên bằng ba bước: xin chỗ, gửi byte thẳng tới kho tệp, báo đã xong.
    pub(super) async fn tai_len(&self, a: &AnhVao) -> Result<TepDaTai, Hong> {
        let la = || loi(502, "không nhận tệp tải lên", "upstream_shape_changed");
        let (rong, cao) = kich_anh(&a.du_lieu).ok_or_else(|| loi(400, "không đọc được kích thước ảnh", "invalid_image"))?;
        let than = json!({"file_name": "image", "file_size": a.du_lieu.len(), "use_case": "multimodal", "width": rong, "height": cao});
        let v = self.json(self.yeu_cau(Method::POST, "/backend-api/files").json(&than)).await?;
        let (ma, noi) = v["file_id"].as_str().filter(|m| ma_sach(m)).zip(v["upload_url"].as_str()).ok_or_else(la)?;
        // Kho tệp là máy khác: không gửi khoá phiên tới đó.
        let (kho, dia_chi) = self.may_khac(noi).await?;
        let r = kho.put(dia_chi).header("Content-Type", a.kieu).header("x-ms-blob-type", "BlockBlob").header("x-ms-version", "2020-04-08");
        self.gui(r.body(a.du_lieu.clone())).await?;
        self.json(self.yeu_cau(Method::POST, &format!("/backend-api/files/{ma}/uploaded")).json(&json!({}))).await?;
        Ok(TepDaTai { ma: ma.to_string(), kieu: a.kieu, co: a.du_lieu.len(), rong, cao })
    }

    pub(super) async fn tai_ve(&self, ma: &str, hoi_thoai: &str) -> Result<Vec<u8>, Hong> {
        let la = || loi(502, "không cho tải ảnh vừa vẽ", "upstream_shape_changed");
        if !ma_sach(ma) {
            return Err(la());
        }
        let duong = format!("/backend-api/files/download/{ma}?download_intent=false&inline=true&conversation_id={hoi_thoai}");
        let v = self.json(self.yeu_cau(Method::GET, &duong)).await?;
        let noi = v["download_url"].as_str().ok_or_else(la)?;
        let rb = match noi.strip_prefix(&self.goc).filter(|d| d.starts_with('/')) {
            Some(duong) => self.yeu_cau(Method::GET, duong),
            None => {
                let (kho, dia_chi) = self.may_khac(noi).await?;
                kho.get(dia_chi)
            }
        };
        Ok(doc_phan_hoi_co_tran(self.gui(rb).await?, TRAN_ANH, 60.0, TEN).await?)
    }

    /// Kết nối tới địa chỉ do OpenAI đưa, sau khi kiểm nó không trỏ vào mạng nội bộ.
    async fn may_khac(&self, dia_chi: &str) -> Result<(reqwest::Client, String), Hong> {
        let u = reqwest::Url::parse(dia_chi).map_err(|_| loi(502, "đưa địa chỉ tệp hỏng", "upstream_shape_changed"))?;
        let goc = u.origin().ascii_serialization();
        let (c, goc) = ket_noi_ghim(&goc, TEN, self.loopback, Duration::from_secs(60), true).await?;
        let hoi = u.query().map(|q| format!("?{q}")).unwrap_or_default();
        Ok((c, format!("{goc}{}{hoi}", u.path())))
    }
}

/// Mã do nguồn trả được ghép vào đường dẫn: chỉ nhận chữ, số, gạch.
pub(super) fn ma_sach(ma: &str) -> bool {
    !ma.is_empty() && ma.len() <= 128 && ma.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// Rộng × cao ghi trong đầu tệp ảnh.
fn kich_anh(b: &[u8]) -> Option<(u32, u32)> {
    let n2 = |i: usize| Some(u32::from(u16::from_le_bytes([*b.get(i)?, *b.get(i + 1)?])));
    let n4 = |i: usize| Some(u32::from_be_bytes(b.get(i..i + 4)?.try_into().ok()?));
    let n3 = |i: usize| Some(u32::from_le_bytes([*b.get(i)?, *b.get(i + 1)?, *b.get(i + 2)?, 0]) + 1);
    let kq = match (b.get(..4)?, b.get(12..16)?) {
        ([0x89, b'P', ..], _) => (n4(16)?, n4(20)?),
        (b"GIF8", _) => (n2(6)?, n2(8)?),
        (b"RIFF", b"VP8 ") => (n2(26)? & 0x3fff, n2(28)? & 0x3fff),
        (b"RIFF", b"VP8L") => {
            let v = u32::from_le_bytes(b.get(21..25)?.try_into().ok()?);
            ((v & 0x3fff) + 1, (v >> 14 & 0x3fff) + 1)
        }
        (b"RIFF", b"VP8X") => (n3(24)?, n3(27)?),
        _ => kich_thuoc_jpeg(b).map(|(r, c)| (r.into(), c.into()))?,
    };
    (kq.0 > 0 && kq.1 > 0).then_some(kq)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kich_anh_theo_dau_tep() {
        let png = [&[0x89, b'P', b'N', b'G', 13, 10, 26, 10, 0, 0, 0, 13][..], b"IHDR", &[0, 0, 0, 5, 0, 0, 1, 0]].concat();
        assert_eq!(kich_anh(&png), Some((5, 256)));
        let vp8x = [&b"RIFF\0\0\0\0WEBPVP8X"[..], &[10, 0, 0, 0, 0, 0, 0, 0, 4, 0, 0, 1, 1, 0]].concat();
        assert_eq!(kich_anh(&vp8x), Some((5, 258)));
        assert_eq!((kich_anh(b"GIF89a\x02\x00\x03\x00\0\0\0\0\0\0"), kich_anh(b"abc")), (Some((2, 3)), None));
    }

    #[test]
    fn loi_giu_loi_cua_openai_va_chi_doi_tai_khoan_khi_dung() {
        let h = phan_loai(403, None, br#"{"detail":"Unusual activity"}"#);
        assert!(h.ly_do.is_none() && h.loi.thong_diep.contains("Unusual activity"), "{h:?}");
        assert_eq!(phan_loai(429, Some(9), b"{}").hoi_sau, Some(9));
        assert_eq!(phan_loai(401, None, b"").ly_do, Some(LyDo::CanDangNhapLai));
        assert!(ma_sach("file_0-a") && !ma_sach("../a") && !ma_sach(""));
    }
}
