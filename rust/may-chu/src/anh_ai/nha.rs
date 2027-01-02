//! Cách gọi từng nơi cung cấp ảnh. Viết theo tài liệu và lược đồ OpenAPI chính thức đọc ngày 23/12/2026.
//!
//! Khoá chỉ đi tới máy chủ của đúng nơi đã cài; ảnh kết quả tải KHÔNG kèm khoá.

use std::time::Duration;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as B64;
use chuyen_tiep_thuan_rs::thuan::che_khoa;
use reqwest::multipart::{Form, Part};
use reqwest::{Method, RequestBuilder, Url};
use serde_json::{Map, Value, json};

use super::luoc_do::{self, DO_MANH, data_url};
use super::yeu_cau::{AnhVao, YeuCau, kieu_anh, sai};
use super::{AnhAi, TI_LE_CHUNG};
use crate::loi::LoiApi;
use crate::module_rust::{CachGoi, LoiGoi, PhamVi, TraVe, goi_http};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Nha {
    Gemini,
    Fal,
    Bfl,
    Cloudflare,
    HuggingFace,
    Nvidia,
    SdWebui,
    /// Máy chủ tương thích OpenAI tự khai.
    Custom,
}

pub const CAC_NHA: &[(&str, Nha, &str)] = &[
    ("gemini", Nha::Gemini, "Gemini"),
    ("fal_ai", Nha::Fal, "fal.ai"),
    ("black_forest_labs", Nha::Bfl, "Black Forest Labs"),
    ("cloudflare_ai", Nha::Cloudflare, "Cloudflare Workers AI"),
    ("huggingface", Nha::HuggingFace, "Hugging Face"),
    ("nvidia_nim_image", Nha::Nvidia, "NVIDIA NIM"),
    ("sdwebui", Nha::SdWebui, "Stable Diffusion WebUI"),
];

/// Đoạn đầu của tên model có phải tên một nơi cung cấp không (kể cả hai nơi bản Python có mà bản này không làm).
pub fn la_ten_nha(s: &str) -> bool {
    matches!(s, "flow" | "stability_ai" | "custom") || s.starts_with("custom:") || CAC_NHA.iter().any(|(t, ..)| *t == s)
}

const HOI_LAI: Duration = Duration::from_millis(1500);
const HONG_LIEN_TIEP: u32 = 5;
const NGHI_KHOA_HONG: f64 = 3600.0;

/// Lỗi một lượt gọi.
pub enum LoiNha {
    /// Không đổi khoá: yêu cầu sai, nơi cung cấp hỏng, hoặc đã nhận việc nên gọi lại sẽ tính tiền lần nữa.
    Dung(LoiApi),
    /// Khoá này không dùng được lúc này: cho nghỉ `nghi` giây rồi thử khoá kế.
    Khoa { ma: u16, nghi: f64 },
    /// 403 không kèm mã cấu trúc của khoá sai: có thể do lớp chặn mạng/vùng chứ không do khoá. Chưa cho khoá nghỉ; đổi khoá
    /// kế, chỉ ghi nghỉ `nghi` giây khi khoá sau vẽ được. Mọi khoá cùng 403 thì trả `loi` (nguyên văn nơi cung cấp), không ai bị ghi.
    Chan403 { loi: LoiApi, nghi: f64 },
    /// Đã có một phần ảnh đã tính tiền nhưng phần còn lại hỏng: trả phần đã có kèm cảnh báo, không vẽ bù.
    MotPhan { anh: Vec<Vec<u8>>, loi: LoiApi },
}

impl From<LoiApi> for LoiNha {
    fn from(e: LoiApi) -> Self {
        Self::Dung(e)
    }
}

type Kq<T> = Result<T, LoiNha>;

/// Một yêu cầu: gắn khoá và thân vào `RequestBuilder`.
type Gan<'a> = Box<dyn FnOnce(RequestBuilder) -> RequestBuilder + Send + 'a>;

fn hong(ten: &str, cau: &str, ma: &'static str) -> LoiNha {
    LoiNha::Dung(LoiApi::new(502, format!("{ten}: {cau}"), Some("api_error"), Some(ma)))
}

fn chan_noi_dung(ten: &str) -> LoiNha {
    LoiNha::Dung(sai(format!("{ten} từ chối vẽ vì nội dung vi phạm chính sách của họ."), "content_policy_violation"))
}

/// Câu lỗi của nơi cung cấp, dù họ đặt ở trường nào.
fn cau_loi(v: &Value) -> Option<String> {
    let chu = |x: &Value| x.as_str().map(str::trim).filter(|s| !s.is_empty()).map(str::to_string);
    for x in [&v["error"], &v["detail"], &v["errors"][0], v] {
        let kq = chu(x).or_else(|| chu(&x["message"])).or_else(|| chu(&x[0]["msg"])).or_else(|| chu(&x["msg"]));
        if kq.is_some() {
            return kq;
        }
    }
    None
}

/// Tên model ghép vào đường dẫn: từng đoạn chỉ gồm chữ, số và `@ . _ : -`, không có đoạn rỗng, `.` hay `..`.
fn duong_model(m: &str) -> Kq<&str> {
    let doan_dung = |d: &str| !d.is_empty() && !d.chars().all(|c| c == '.') && d.chars().all(|c| c.is_ascii_alphanumeric() || "@._:-".contains(c));
    if m.split('/').all(doan_dung) { Ok(m) } else { Err(sai("Tên model có ký tự không hợp lệ.", "invalid_model").into()) }
}

/// Phần của URL có đúng là máy chủ của `ten_mien` (hoặc máy con) qua HTTPS không.
fn thuoc_mien(u: &Url, ten_mien: &str) -> bool {
    u.scheme() == "https" && u.host_str().is_some_and(|h| h == ten_mien || h.strip_suffix(ten_mien).is_some_and(|d| d.ends_with('.')))
}

fn bieu_mau(chu: &Map<String, Value>) -> Form {
    chu.iter().fold(Form::new(), |f, (k, v)| f.text(k.clone(), v.as_str().map_or_else(|| v.to_string(), str::to_string)))
}

fn phan_anh(a: &AnhVao) -> Part {
    let duoi = a.kieu.strip_prefix("image/").unwrap_or("png");
    Part::bytes(a.du_lieu.clone()).file_name(format!("anh.{duoi}")).mime_str(a.kieu).expect("kiểu MIME cố định")
}

/// Một lượt làm việc với nơi cung cấp bằng một khoá.
pub struct Phien<'a> {
    pub m: &'a AnhAi,
    pub khoa: &'a str,
}

impl Phien<'_> {
    fn ten(&self) -> &str {
        &self.m.cfg.ten
    }

    /// Địa chỉ chính thức; bộ kiểm thử thay bằng máy giả.
    fn goc(&self, that: &str) -> String {
        self.m.cfg.goc_thu.clone().unwrap_or_else(|| that.to_string())
    }

    fn base(&self) -> &str {
        self.m.cfg.base_url.as_deref().unwrap_or("")
    }

    fn cach(&self, het_gio: Duration) -> CachGoi {
        let pham_vi = if matches!(self.m.cfg.nha, Nha::SdWebui | Nha::Custom | Nha::Gemini) { PhamVi::CaHai } else { PhamVi::Internet };
        CachGoi { cho_phep_loopback: self.m.cfg.cho_phep_loopback, pham_vi, kiem_tls: true, het_gio, tran_byte: self.m.cfg.tran_byte }
    }

    fn gan_khoa(&self, yc: RequestBuilder) -> RequestBuilder {
        if self.khoa.is_empty() {
            return yc;
        }
        match self.m.cfg.nha {
            Nha::Gemini => yc.header("x-goog-api-key", self.khoa),
            Nha::Fal => yc.header("authorization", format!("Key {}", self.khoa)),
            Nha::Bfl => yc.header("x-key", self.khoa),
            _ => yc.bearer_auth(self.khoa),
        }
    }

    async fn gui(&self, pt: Method, url: &str, het_gio: Duration, gan: Gan<'_>) -> Kq<TraVe> {
        goi_http(self.cach(het_gio), pt, url, |yc| gan(self.gan_khoa(yc))).await.map_err(|e| self.loi_mang(e))
    }

    fn loi_mang(&self, e: LoiGoi) -> LoiNha {
        let (ma, code) = if matches!(e, LoiGoi::HetGio) { (504, "timeout") } else { (502, "upstream_unreachable") };
        LoiNha::Dung(LoiApi::new(ma, format!("{}: {}.", self.ten(), e.cau()), Some("api_error"), Some(code)))
    }

    /// Gửi việc vẽ; trả 2xx thì đưa nguyên phản hồi về.
    async fn ve_bang(&self, url: &str, gan: Gan<'_>) -> Kq<TraVe> {
        self.dat(self.gui(Method::POST, url, self.m.cfg.het_gio, gan).await?)
    }

    async fn lay(&self, url: &str) -> Kq<TraVe> {
        self.dat(self.gui(Method::GET, url, Duration::from_secs(30), Box::new(|yc| yc)).await?)
    }

    fn dat(&self, t: TraVe) -> Kq<TraVe> {
        if (200..300).contains(&t.ma) { Ok(t) } else { Err(self.doc_loi(&t)) }
    }

    /// Phân loại lỗi theo mã trạng thái và mã lỗi có cấu trúc, không dò chữ.
    fn doc_loi(&self, t: &TraVe) -> LoiNha {
        let v = t.json();
        let nha = self.m.cfg.nha;
        let khoa_sai = match nha {
            // Google trả 400 cho khoá sai; Cloudflare trả 400 kèm mã 9106/6003.
            Nha::Gemini => v["error"]["details"].as_array().into_iter().flatten().any(|d| d["reason"] == "API_KEY_INVALID"),
            Nha::Cloudflare => v["errors"].as_array().into_iter().flatten().any(|e| matches!(e["code"].as_u64(), Some(6003 | 9106 | 9109 | 10000 | 10001))),
            _ => false,
        };
        match t.ma {
            // Mã cấu trúc của «khoá sai» (Gemini/Cloudflare) đi trước: có mã thì đánh dấu ngay, kể cả khi mã HTTP là 403.
            _ if khoa_sai => return LoiNha::Khoa { ma: t.ma, nghi: NGHI_KHOA_HONG },
            401 => return LoiNha::Khoa { ma: 401, nghi: NGHI_KHOA_HONG },
            403 => {
                let cau = self.sach(&cau_loi(&v).unwrap_or_else(|| "trả HTTP 403".to_string()));
                let loi = LoiApi::new(
                    502,
                    format!("{}: {cau} — có thể địa chỉ máy chủ bị chặn, chưa khoá nào bị đánh dấu hỏng.", self.ten()),
                    Some("api_error"),
                    Some("upstream_forbidden"),
                );
                return LoiNha::Chan403 { loi, nghi: NGHI_KHOA_HONG };
            }
            // Hết tiền trong tài khoản: nghỉ như khoá hỏng, nạp tiền xong cài lại là dùng được ngay.
            402 => return LoiNha::Khoa { ma: 402, nghi: NGHI_KHOA_HONG },
            429 => {
                let cho = t.dau.get("retry-after").and_then(|x| x.to_str().ok()).and_then(|s| s.trim().parse::<f64>().ok());
                return LoiNha::Khoa { ma: 429, nghi: cho.filter(|x| x.is_finite()).unwrap_or(60.0).clamp(1.0, 600.0) };
            }
            _ => {}
        }
        if v["detail"].as_array().into_iter().flatten().any(|d| d["type"] == "content_policy_violation") {
            return chan_noi_dung(self.ten());
        }
        let mut cau = self.sach(&cau_loi(&v).unwrap_or_else(|| format!("trả HTTP {}", t.ma)));
        if nha == Nha::Gemini && v["error"]["status"] == "FAILED_PRECONDITION" {
            cau.push_str(" — nếu do vùng bị chặn, đặt «Địa chỉ máy chủ» qua proxy.");
        }
        let (ma, loai, code) = match t.ma {
            404 => (404, "invalid_request_error", "model_not_found"),
            400..500 => (400, "invalid_request_error", "upstream_rejected"),
            _ => (502, "api_error", "upstream_error"),
        };
        LoiNha::Dung(LoiApi::new(ma, format!("{}: {cau}", self.ten()), Some(loai), Some(code)))
    }

    /// Bỏ khoá, ký tự điều khiển và cắt ngắn chữ từ ngoài.
    fn sach(&self, s: &str) -> String {
        let nhay_cam: Vec<&str> = self.m.cfg.khoa.iter().map(String::as_str).chain([self.m.cfg.account_id.as_str()]).filter(|k| !k.is_empty()).collect();
        che_khoa(s, &nhay_cam).chars().map(|c| if c.is_control() { ' ' } else { c }).take(300).collect()
    }

    /// Base64 (có hoặc không có `data:`) → byte ảnh.
    fn giai(&self, s: &str) -> Kq<Vec<u8>> {
        let tho = if s.starts_with("data:") { s.split_once(',').map_or("", |x| x.1) } else { s };
        let b = B64.decode(tho.trim()).ok().filter(|b| kieu_anh(b).is_some());
        b.ok_or_else(|| hong(self.ten(), "trả dữ liệu không phải ảnh.", "invalid_upstream_image"))
    }

    /// Tải ảnh kết quả. Không gửi khoá; chỉ ra Internet, trừ khi ảnh nằm ngay trên máy chủ người dùng đã khai.
    async fn tai(&self, url: &str) -> Kq<Vec<u8>> {
        if url.starts_with("data:") {
            return self.giai(url);
        }
        let sai_url = || hong(self.ten(), "trả địa chỉ ảnh không hợp lệ.", "invalid_upstream_image");
        let goc = Url::parse(self.base()).ok();
        let mut u = match (Url::parse(url), &goc) {
            (Ok(u), _) => u,
            (Err(_), Some(g)) => g.join(url).map_err(|_| sai_url())?,
            _ => return Err(sai_url()),
        };
        for _ in 0..3 {
            let cua_nha = self.m.cfg.nha == Nha::Custom && goc.as_ref().is_some_and(|g| g.origin() == u.origin());
            if u.scheme() != "https" && !cua_nha && !self.m.cfg.cho_phep_loopback {
                return Err(sai_url());
            }
            let cach = CachGoi { pham_vi: if cua_nha { PhamVi::CaHai } else { PhamVi::Internet }, ..self.cach(Duration::from_secs(60)) };
            let t = goi_http(cach, Method::GET, u.as_str(), |yc| yc).await.map_err(|e| self.loi_mang(e))?;
            if (300..400).contains(&t.ma) {
                u = t.dau.get("location").and_then(|l| l.to_str().ok()).and_then(|l| u.join(l).ok()).ok_or_else(sai_url)?;
                continue;
            }
            return if t.ma == 200 && kieu_anh(&t.than).is_some() { Ok(t.than) } else { Err(sai_url()) };
        }
        Err(sai_url())
    }

    async fn tai_het(&self, ds: Vec<&Value>, da_tai: &mut Vec<Vec<u8>>) -> Kq<Vec<Vec<u8>>> {
        let mut loi = None;
        let mut theo_vi_tri: Vec<Option<Vec<u8>>> = vec![None; ds.len()];
        // Ảnh nhúng sẵn giải trước, khỏi mất vì URL chậm hết hạn: cả `b64_json`
        // lẫn `data:` trong `url`/chuỗi trần (đường chat của cổng custom).
        // Hàm lồng thay closure: vòng đời chuỗi trả về gắn với `a`, closure không suy ra được.
        fn nhung(a: &Value) -> Option<&str> {
            if let Some(s) = a["b64_json"].as_str() {
                Some(s)
            } else if let Some(s) = a.as_str().filter(|s| s.starts_with("data:")) {
                Some(s)
            } else {
                a["url"].as_str().filter(|s| s.starts_with("data:"))
            }
        }
        for (i, a) in ds.iter().enumerate() {
            if let Some(chu) = nhung(a) {
                match self.giai(chu) {
                    Ok(x) => { da_tai.push(x.clone()); theo_vi_tri[i] = Some(x); }
                    Err(LoiNha::Dung(e)) => { loi.get_or_insert(e); }
                    Err(e) => return Err(e),
                }
            }
        }
        for (i, a) in ds.iter().enumerate() {
            if nhung(a).is_some() { continue; }
            match self.tai(a.as_str().or_else(|| a["url"].as_str()).unwrap_or("")).await {
                Ok(x) => { da_tai.push(x.clone()); theo_vi_tri[i] = Some(x); }
                Err(LoiNha::Dung(e)) => { loi.get_or_insert(e); }
                Err(e) => return Err(e),
            }
        }
        da_tai.clear();
        da_tai.extend(theo_vi_tri.into_iter().flatten());
        let ra = std::mem::take(da_tai);
        match loi {
            Some(e) if ra.is_empty() => Err(LoiNha::Dung(e)),
            Some(e) => Err(LoiNha::MotPhan { anh: ra, loi: e }),
            None if ra.is_empty() => Err(hong(self.ten(), "báo xong nhưng không có ảnh.", "no_image")),
            None => Ok(ra),
        }
    }

    /// Nhớ tạm tài liệu lấy được. Nơi gọi quyết định có cần tài liệu để vẽ không.
    async fn tai_lieu(&self, url: &str, kem_khoa: bool) -> Kq<std::sync::Arc<Value>> {
        if let Some(v) = self.m.doc_dem(url) {
            return Ok(v);
        }
        let gan = |yc: RequestBuilder| if kem_khoa { self.gan_khoa(yc) } else { yc };
        let t = goi_http(self.cach(Duration::from_secs(20)), Method::GET, url, gan).await.map_err(|e| self.loi_mang(e))?;
        if t.ma != 200 {
            return Err(if kem_khoa { self.doc_loi(&t) } else { hong(self.ten(), "không lấy được tài liệu.", "upstream_error") });
        }
        let v = t.json();
        if v.is_null() {
            return Err(hong(self.ten(), "trả 200 nhưng không phải JSON, có thể là trang đăng nhập.", "invalid_response"));
        }
        Ok(self.m.ghi_dem(url, v))
    }

    /// Hỏi lại địa chỉ trạng thái tới khi `xet` trả kết quả. Đứt mạng thoáng qua thì hỏi tiếp: việc đã gửi và đã tính tiền.
    async fn cho_xong<T>(&self, url: &str, xet: impl Fn(&Value) -> Option<Kq<T>>) -> Kq<T> {
        let mut hong_lien = 0;
        loop {
            tokio::time::sleep(if self.m.cfg.goc_thu.is_some() { Duration::from_millis(20) } else { HOI_LAI }).await;
            match self.lay(url).await {
                Ok(t) => {
                    hong_lien = 0;
                    if let Some(kq) = xet(&t.json()) {
                        return kq;
                    }
                }
                Err(e) => {
                    hong_lien += 1;
                    if hong_lien >= HONG_LIEN_TIEP {
                        return Err(match e {
                            LoiNha::Khoa { .. } | LoiNha::Chan403 { .. } => hong(self.ten(), "không cho xem kết quả của việc đã gửi.", "upstream_error"),
                            e => e,
                        });
                    }
                }
            }
        }
    }

    /// Địa chỉ do nơi cung cấp trả về mà sẽ được gửi kèm khoá: phải đúng máy chủ của họ.
    fn url_kem_khoa(&self, v: &Value, ten_mien: &str) -> Kq<String> {
        let s = v.as_str().unwrap_or("");
        let dung = Url::parse(s).is_ok_and(|u| match &self.m.cfg.goc_thu {
            Some(g) => Url::parse(g).is_ok_and(|g| g.origin() == u.origin()),
            None => thuoc_mien(&u, ten_mien),
        });
        if dung { Ok(s.to_string()) } else { Err(hong(self.ten(), "trả địa chỉ theo dõi không thuộc máy chủ của họ.", "invalid_upstream_url")) }
    }

    /// Vẽ một lượt; có nơi chỉ trả một ảnh mỗi lượt dù `yc.so` lớn hơn.
    pub async fn ve(&self, yc: &YeuCau, chon_kich: bool, da_tai: &mut Vec<Vec<u8>>) -> Kq<Vec<Vec<u8>>> {
        let nha = self.m.cfg.nha;
        if yc.mat_na.is_some() && nha != Nha::Custom {
            return Err(sai(format!("{} chưa hỗ trợ «mask» qua module này.", self.ten()), "mask_not_supported").into());
        }
        if !yc.anh.is_empty() && matches!(nha, Nha::HuggingFace | Nha::Nvidia) {
            // Bản dùng thử của NVIDIA chỉ nhận ảnh mẫu có sẵn của họ, không nhận ảnh tải lên.
            return Err(sai(format!("{} không nhận ảnh gốc để sửa.", self.ten()), "image_edit_not_supported").into());
        }
        match nha {
            Nha::Gemini => self.ve_gemini(yc).await,
            Nha::Fal => self.ve_fal(yc, chon_kich, da_tai).await,
            Nha::Bfl => self.ve_bfl(yc, chon_kich, da_tai).await,
            Nha::Cloudflare => self.ve_cloudflare(yc, chon_kich).await,
            Nha::HuggingFace => self.ve_huggingface(yc, da_tai).await,
            Nha::Nvidia => self.ve_nvidia(yc).await,
            Nha::SdWebui => self.ve_sdwebui(yc).await,
            Nha::Custom => self.ve_custom(yc, da_tai).await,
        }
    }

    fn goc_gemini(&self) -> String {
        let b = self.base();
        if b.is_empty() { self.goc("https://generativelanguage.googleapis.com") } else { b.to_string() }
    }

    async fn ve_gemini(&self, yc: &YeuCau) -> Kq<Vec<Vec<u8>>> {
        let mut phan = vec![json!({"text": yc.prompt})];
        phan.extend(yc.anh.iter().map(|a| json!({"inlineData": {"mimeType": a.kieu, "data": B64.encode(&a.du_lieu)}})));
        let mut ch = json!({"responseModalities": ["TEXT", "IMAGE"]});
        if let Some(t) = yc.kich.and_then(|k| luoc_do::ti_le_gan_nhat(k, TI_LE_CHUNG.iter().copied())) {
            ch["imageConfig"] = json!({"aspectRatio": t});
        }
        let than = json!({"contents": [{"role": "user", "parts": phan}], "generationConfig": ch});
        let url = format!("{}/v1beta/models/{}:generateContent", self.goc_gemini(), duong_model(&yc.model)?);
        let v = self.ve_bang(&url, Box::new(move |r| r.json(&than))).await?.json();
        // Phần có «thought» là bản nháp trong lúc model suy nghĩ, không phải ảnh trả lời.
        let ung_vien = v["candidates"].as_array().map_or(&[][..], Vec::as_slice);
        let mut anh = Vec::new();
        let mut loi_anh = None;
        for chu in ung_vien.iter().filter_map(|c| c["content"]["parts"].as_array()).flatten()
            .filter(|p| p["thought"] != true).filter_map(|p| p["inlineData"]["data"].as_str()) {
            match self.giai(chu) {
                Ok(x) => anh.push(x),
                Err(LoiNha::Dung(e)) => { loi_anh.get_or_insert(e); }
                Err(e) => return Err(e),
            }
        }
        if !anh.is_empty() {
            return match loi_anh { Some(e) => Err(LoiNha::MotPhan { anh, loi: e }), None => Ok(anh) };
        }
        if let Some(e) = loi_anh {
            return Err(LoiNha::Dung(e));
        }
        let ket = ung_vien.first().and_then(|c| c["finishReason"].as_str()).unwrap_or("STOP");
        if v["promptFeedback"]["blockReason"].is_string() || !matches!(ket, "STOP" | "MAX_TOKENS" | "NO_IMAGE" | "OTHER") {
            return Err(chan_noi_dung(self.ten()));
        }
        Err(hong(self.ten(), "model trả lời bằng chữ, không vẽ ảnh. Kiểm lại model có hỗ trợ tạo ảnh không.", "no_image"))
    }

    async fn ve_fal(&self, yc: &YeuCau, chon_kich: bool, da_tai: &mut Vec<Vec<u8>>) -> Kq<Vec<Vec<u8>>> {
        let model = duong_model(&yc.model)?;
        let ld = self.tai_lieu(&format!("{}/api/openapi/queue/openapi.json?endpoint_id={model}", self.goc("https://fal.ai")), false).await.unwrap_or_default();
        let than = self.than_theo_openapi(&ld, &format!("/{model}"), yc, false, chon_kich)?;
        let v = self.ve_bang(&format!("{}/{model}", self.goc("https://queue.fal.run")), Box::new(move |r| r.json(&than))).await?.json();
        // Địa chỉ theo dõi không ghép được từ tên model (bỏ phần sau tên ứng dụng), phải dùng đúng cái họ trả.
        let trang_thai = self.url_kem_khoa(&v["status_url"], "queue.fal.run")?;
        let ket_qua = self.url_kem_khoa(&v["response_url"], "queue.fal.run")?;
        self.cho_xong(&trang_thai, |v| {
            // Việc hỏng cũng báo COMPLETED, kèm «error».
            if v["status"] != "COMPLETED" {
                return None;
            }
            Some(if v["error_type"].is_null() && v["error"].is_null() {
                Ok(())
            } else {
                Err(hong(self.ten(), &self.sach(&cau_loi(v).unwrap_or_else(|| "vẽ không thành công".into())), "upstream_error"))
            })
        })
        .await?;
        // Việc đã tính tiền: chỉ hỏi lại địa chỉ kết quả khi lỗi tạm thời.
        let mut lan = 0;
        let v = loop {
            lan += 1;
            let kq = self.gui(Method::GET, &ket_qua, Duration::from_secs(30), Box::new(|r| r)).await;
            if lan < HONG_LIEN_TIEP && kq.as_ref().map_or(true, |t| matches!(t.ma, 408 | 429 | 500 | 502 | 503 | 504)) {
                tokio::time::sleep(if self.m.cfg.goc_thu.is_some() { Duration::from_millis(20) } else { HOI_LAI }).await;
                continue;
            }
            match self.dat(kq?) {
                Ok(t) => break t.json(),
                Err(LoiNha::Khoa { .. } | LoiNha::Chan403 { .. }) => return Err(hong(self.ten(), "không cho xem kết quả của việc đã gửi.", "upstream_error")),
                Err(e) => return Err(e),
            }
        };
        match v["images"].as_array() {
            Some(ds) => self.tai_het(ds.iter().map(|a| if a.is_string() { a } else { &a["url"] }).collect(), da_tai).await,
            None if v["image"]["url"].is_string() => self.tai_het(vec![&v["image"]["url"]], da_tai).await,
            None => Err(hong(self.ten(), "báo xong nhưng không có ảnh.", "no_image")),
        }
    }

    /// Thân yêu cầu theo lược đồ của `POST <duong>` trong tài liệu OpenAPI.
    fn than_theo_openapi(&self, ld: &Value, duong: &str, yc: &YeuCau, anh_tho: bool, chon_kich: bool) -> Kq<Map<String, Value>> {
        let than = &ld["paths"][duong]["post"]["requestBody"]["content"]["application/json"]["schema"];
        let tham_so = luoc_do::theo_ref(ld, than)["properties"].as_object();
        if tham_so.is_none() && yc.anh.is_empty() && chon_kich {
            return Err(hong(self.ten(), "chưa lấy được mô tả tham số của model này nên không biết đặt kích thước đã chọn vào đâu. Thử lại sau.", "schema_unavailable"));
        }
        self.than_theo_luoc_do(ld, tham_so, yc, anh_tho)
    }

    fn than_theo_luoc_do(&self, goc: &Value, tham_so: Option<&Map<String, Value>>, yc: &YeuCau, anh_tho: bool) -> Kq<Map<String, Value>> {
        match tham_so {
            Some(p) => Ok(luoc_do::dien(goc, p, yc, anh_tho)?),
            None if yc.anh.is_empty() => Ok(Map::from_iter([("prompt".to_string(), json!(yc.prompt))])),
            None => Err(hong(self.ten(), "chưa lấy được mô tả tham số của model này nên không biết đặt ảnh gốc vào đâu. Thử lại sau.", "schema_unavailable")),
        }
    }

    async fn ve_bfl(&self, yc: &YeuCau, chon_kich: bool, da_tai: &mut Vec<Vec<u8>>) -> Kq<Vec<Vec<u8>>> {
        let goc = self.goc("https://api.bfl.ai");
        let duong = format!("/v1/{}", duong_model(&yc.model)?);
        let ld = self.tai_lieu(&format!("{goc}/openapi.json"), false).await.unwrap_or_default();
        if ld["paths"].is_object() && !la_duong_ve_bfl(&ld, &duong) {
            return Err(sai(format!("Black Forest Labs không có model tạo ảnh «{}».", yc.model), "model_not_found").into());
        }
        let than = self.than_theo_openapi(&ld, &duong, yc, true, chon_kich)?;
        let v = self.ve_bang(&format!("{goc}{duong}"), Box::new(move |r| r.json(&than))).await?.json();
        // Bắt buộc dùng đúng địa chỉ họ trả: mỗi vùng một máy chủ.
        let theo_doi = self.url_kem_khoa(&v["polling_url"], "bfl.ai")?;
        let kq = self
            .cho_xong(&theo_doi, |v| match v["status"].as_str().unwrap_or("") {
                "Ready" => Some(Ok(v["result"].clone())),
                "Request Moderated" | "Content Moderated" => Some(Err(chan_noi_dung(self.ten()))),
                "Error" | "Failed" | "Task not found" | "No Card Generated" => Some(Err(hong(self.ten(), "vẽ không thành công.", "upstream_error"))),
                _ => None,
            })
            .await?;
        match kq["samples"].as_array() {
            Some(ds) => self.tai_het(ds.iter().collect(), da_tai).await,
            None => self.tai_het(vec![&kq["sample"]], da_tai).await,
        }
    }

    fn goc_cloudflare(&self) -> String {
        format!("{}/client/v4/accounts/{}/ai", self.goc("https://api.cloudflare.com"), self.m.cfg.account_id)
    }

    async fn ve_cloudflare(&self, yc: &YeuCau, chon_kich: bool) -> Kq<Vec<Vec<u8>>> {
        let (goc, model) = (self.goc_cloudflare(), duong_model(&yc.model)?);
        let url_ld = format!("{goc}/models/schema?model={model}");
        let ld = match self.tai_lieu(&url_ld, true).await {
            Ok(ld) => ld,
            Err(e @ (LoiNha::Khoa { .. } | LoiNha::Chan403 { .. })) if !yc.anh.is_empty() || chon_kich => return Err(e),
            Err(_) if chon_kich && yc.anh.is_empty() => {
                return Err(hong(self.ten(), "chưa lấy được mô tả tham số nên không biết đặt kích thước đã chọn. Thử lại sau.", "schema_unavailable"));
            }
            // Không có ảnh gốc thì vẫn thử gửi riêng câu mô tả.
            Err(_) => std::sync::Arc::new(Value::Null),
        };
        let vao = &ld["result"]["input"];
        // Lược đồ lấy được nhưng thiếu `result.input`/`properties` cũng là chưa có
        // lược đồ: khách đã chọn kích thước thì chặn trước việc tính tiền, và xoá
        // đệm để lượt sau lấy lại thay vì đọc mãi bản hỏng.
        let co_tham_so = [vao["properties"].as_object(), vao["oneOf"][0]["properties"].as_object()]
            .into_iter()
            .flatten()
            .any(|p| !p.is_empty());
        if chon_kich && yc.anh.is_empty() && !co_tham_so {
            self.m.xoa_dem(&url_ld);
            return Err(hong(self.ten(), "chưa lấy được mô tả tham số nên không biết đặt kích thước đã chọn. Thử lại sau.", "schema_unavailable"));
        }
        let url = format!("{goc}/run/{model}");
        // Model khai «multipart» không nhận JSON, dù chỉ có mỗi câu mô tả.
        let t = if vao["properties"]["multipart"].is_object() {
            if yc.anh.len() > 4 {
                return Err(sai("Cloudflare nhận tối đa 4 ảnh gốc.", "too_many_images").into());
            }
            let mut chu = Map::from_iter([("prompt".to_string(), json!(yc.prompt))]);
            if let Some(k) = yc.kich {
                let (rong, cao) = luoc_do::vua_khung(k, 256, 1920, 32);
                chu.extend([("width".into(), json!(rong)), ("height".into(), json!(cao))]);
            }
            let form = yc.anh.iter().enumerate().fold(bieu_mau(&chu), |f, (i, a)| f.part(format!("input_image_{i}"), phan_anh(a)));
            self.ve_bang(&url, Box::new(move |r| r.multipart(form))).await?
        } else {
            let tham_so = vao["properties"].as_object().or_else(|| vao["oneOf"][0]["properties"].as_object());
            let than = self.than_theo_luoc_do(&ld, tham_so, yc, true)?;
            self.ve_bang(&url, Box::new(move |r| r.json(&than))).await?
        };
        // Có model trả thẳng tệp ảnh, có model trả base64 trong JSON.
        if kieu_anh(&t.than).is_some() {
            return Ok(vec![t.than]);
        }
        Ok(vec![self.giai(t.json()["result"]["image"].as_str().unwrap_or(""))?])
    }

    async fn ve_huggingface(&self, yc: &YeuCau, da_tai: &mut Vec<Vec<u8>>) -> Kq<Vec<Vec<u8>>> {
        let model = duong_model(&yc.model)?;
        // Gửi khoá để tránh hạn mức ẩn danh; không lấy được vẫn thử hf-inference.
        let v = self.tai_lieu(&format!("{}/api/models/{model}?expand[]=inferenceProviderMapping", self.goc("https://huggingface.co")), true).await.unwrap_or_default();
        let noi = &v["inferenceProviderMapping"];
        let song = |p: &str| noi[p]["status"] == "live" && noi[p]["task"] == "text-to-image";
        let goc = self.goc("https://router.huggingface.co");
        let kich = yc.kich.map(|k| luoc_do::vua_khung(k, 256, 2048, 16));
        if song("hf-inference") || !noi.is_object() {
            let mut than = json!({"inputs": yc.prompt});
            if let Some((rong, cao)) = kich {
                than["parameters"] = json!({"width": rong, "height": cao});
            }
            let t = self.ve_bang(&format!("{goc}/hf-inference/models/{model}"), Box::new(move |r| r.json(&than))).await?;
            return if kieu_anh(&t.than).is_some() { Ok(vec![t.than]) } else { Err(hong(self.ten(), "trả dữ liệu không phải ảnh.", "invalid_upstream_image")) };
        }
        if song("fal-ai") {
            let ma = duong_model(noi["fal-ai"]["providerId"].as_str().unwrap_or(""))?;
            let mut than = json!({"prompt": yc.prompt});
            if let Some((rong, cao)) = kich {
                than["image_size"] = json!({"width": rong, "height": cao});
            }
            let v = self.ve_bang(&format!("{goc}/fal-ai/{ma}"), Box::new(move |r| r.json(&than))).await?.json();
            return self.tai_het(v["images"].as_array().into_iter().flatten().map(|a| &a["url"]).collect(), da_tai).await;
        }
        let co: Vec<&str> = noi.as_object().into_iter().flatten().filter(|(_, x)| x["status"] == "live").map(|(k, _)| k.as_str()).collect();
        Err(sai(
            format!("Model «{model}» hiện chỉ chạy ở [{}]; module mới hỗ trợ hf-inference và fal-ai.", self.sach(&co.join(", "))),
            "model_not_available",
        )
        .into())
    }

    async fn ve_nvidia(&self, yc: &YeuCau) -> Kq<Vec<Vec<u8>>> {
        let mut than = json!({"prompt": yc.prompt});
        if let Some(k) = yc.kich {
            let (rong, cao) = luoc_do::vua_khung(k, 768, 1344, 64);
            than["width"] = json!(rong);
            than["height"] = json!(cao);
        }
        // Không gửi số bước: mỗi model một trần, vượt là bị từ chối; để họ dùng mặc định.
        let v = self.ve_bang(&self.url_nvidia(&yc.model)?, Box::new(move |r| r.header("accept", "application/json").json(&than))).await?.json();
        let a = &v["artifacts"][0];
        if a["finishReason"] == "CONTENT_FILTERED" {
            return Err(chan_noi_dung(self.ten()));
        }
        Ok(vec![self.giai(a["base64"].as_str().or_else(|| v["image"].as_str()).unwrap_or(""))?])
    }

    fn url_nvidia(&self, model: &str) -> Kq<String> {
        Ok(format!("{}/v1/genai/{}", self.goc("https://ai.api.nvidia.com"), duong_model(model)?))
    }

    async fn ve_sdwebui(&self, yc: &YeuCau) -> Kq<Vec<Vec<u8>>> {
        let mut than = json!({
            "prompt": yc.prompt, "batch_size": yc.so,
            "override_settings": {"sd_model_checkpoint": yc.model}, "override_settings_restore_afterwards": true,
        });
        if let Some(k) = yc.kich {
            let (rong, cao) = luoc_do::vua_khung(k, 64, 2048, 8);
            than["width"] = json!(rong);
            than["height"] = json!(cao);
        }
        let duong = if yc.anh.is_empty() {
            "txt2img"
        } else {
            than["init_images"] = yc.anh.iter().map(|a| B64.encode(&a.du_lieu)).collect();
            than["denoising_strength"] = json!(DO_MANH);
            "img2img"
        };
        let v = self.ve_bang(&format!("{}/sdapi/v1/{duong}", self.base()), Box::new(move |r| r.json(&than))).await?.json();
        // Tấm thừa cuối danh sách là ảnh ghép cả loạt.
        let mut anh = Vec::new();
        let mut loi_anh = None;
        for chu in v["images"].as_array().into_iter().flatten().take(yc.so as usize) {
            match self.giai(chu.as_str().unwrap_or("")) {
                Ok(x) => anh.push(x),
                Err(LoiNha::Dung(e)) => { loi_anh.get_or_insert(e); }
                Err(e) => return Err(e),
            }
        }
        match loi_anh {
            Some(e) if anh.is_empty() => Err(LoiNha::Dung(e)),
            Some(e) => Err(LoiNha::MotPhan { anh, loi: e }),
            None => Ok(anh),
        }
    }

    async fn ve_custom(&self, yc: &YeuCau, da_tai: &mut Vec<Vec<u8>>) -> Kq<Vec<Vec<u8>>> {
        let mut chu = Map::from_iter([("model".to_string(), json!(yc.model)), ("prompt".to_string(), json!(yc.prompt)), ("n".to_string(), json!(yc.so))]);
        if let Some((r, c)) = yc.kich {
            chu.insert("size".into(), json!(format!("{r}x{c}")));
        }
        let (duong, gan): (_, Gan<'_>) = if yc.anh.is_empty() {
            ("images/generations", Box::new(move |r| r.json(&chu)))
        } else {
            let ten = if yc.anh.len() == 1 { "image" } else { "image[]" };
            let mut form = yc.anh.iter().fold(bieu_mau(&chu), |f, a| f.part(ten, phan_anh(a)));
            if let Some(m) = &yc.mat_na {
                form = form.part("mask", phan_anh(m));
            }
            ("images/edits", Box::new(move |r| r.multipart(form)))
        };
        let t = self.gui(Method::POST, &format!("{}/{duong}", self.base()), self.m.cfg.het_gio, gan).await?;
        // Máy chủ không có đường ảnh (404/405/501): nhiều cổng trộn vẽ ảnh qua đường chat.
        if matches!(t.ma, 404 | 405 | 501) && yc.mat_na.is_none() {
            return self.ve_custom_chat(yc, &t, da_tai).await;
        }
        let v = self.dat(t)?.json();
        let ds = v["data"].as_array().filter(|ds| !ds.is_empty()).ok_or_else(|| hong(self.ten(), "trả về không có ảnh.", "no_image"))?;
        self.tai_het(ds.iter().collect(), da_tai).await
    }

    async fn ve_custom_chat(&self, yc: &YeuCau, duong_anh: &TraVe, da_tai: &mut Vec<Vec<u8>>) -> Kq<Vec<Vec<u8>>> {
        let mut nd = vec![json!({"type": "text", "text": yc.prompt})];
        nd.extend(yc.anh.iter().map(|a| json!({"type": "image_url", "image_url": {"url": data_url(a)}})));
        let than = json!({"model": yc.model, "messages": [{"role": "user", "content": nd}], "modalities": ["image", "text"]});
        let t = self.gui(Method::POST, &format!("{}/chat/completions", self.base()), self.m.cfg.het_gio, Box::new(move |r| r.json(&than))).await?;
        // 404 có thể là thiếu model, không phải thiếu đường chat.
        if matches!(t.ma, 405 | 501) || (t.ma == 404 && matches!(t.json()["error"]["code"].as_str(), Some("endpoint_not_found" | "route_not_found"))) {
            return Err(self.doc_loi(duong_anh));
        }
        let v = self.dat(t)?.json();
        let tin = &v["choices"][0]["message"];
        // Chỉ nhận ảnh ở trường dành cho ảnh hoặc `data:` nhúng trong chữ; không tải link do model viết ra.
        let khoi = [&tin["images"], &tin["content"]].into_iter().filter_map(Value::as_array).flatten();
        let url: Vec<&Value> = khoi.map(|k| &k["image_url"]["url"]).filter(|u| u.is_string()).collect();
        if !url.is_empty() {
            return self.tai_het(url, da_tai).await;
        }
        let chu = tin["content"].as_str().unwrap_or("");
        let nhung = chu.find("data:image/").map(|i| &chu[i..]).map(|s| s.split([')', '"', '\'', ' ', '\n', '>']).next().unwrap_or(""));
        Ok(vec![self.giai(nhung.ok_or_else(|| hong(self.ten(), "không có ảnh trong câu trả lời.", "no_image"))?)?])
    }

    /// Hỏi một câu không tốn tiền để biết khoá có dùng được không.
    pub async fn kiem_khoa(&self) -> Result<(), String> {
        let goc = |s: &str| self.goc(s);
        let url = match self.m.cfg.nha {
            Nha::Gemini => format!("{}/v1beta/models?pageSize=1", self.goc_gemini()),
            Nha::Fal => format!("{}/v1/models?limit=1", goc("https://api.fal.ai")),
            Nha::Bfl => format!("{}/v1/credits", goc("https://api.bfl.ai")),
            Nha::Cloudflare => format!("{}/models/search?task=Text-to-Image&per_page=1", self.goc_cloudflare()),
            Nha::HuggingFace => format!("{}/api/whoami-v2", goc("https://huggingface.co")),
            Nha::SdWebui => format!("{}/sdapi/v1/sd-models", self.base()),
            Nha::Custom => format!("{}/models", self.base()),
            Nha::Nvidia => String::new(),
        };
        let kq = if self.m.cfg.nha == Nha::Nvidia {
            // Danh sách model của NVIDIA mở cho cả khoá sai. Gửi yêu cầu vẽ thiếu câu mô tả: khoá sai bị 401 trước khi xét thân.
            let url = self.url_nvidia(NVIDIA_CO_SAN[0]).unwrap_or_default();
            let gui = self.gui(Method::POST, &url, Duration::from_secs(20), Box::new(|r| r.json(&json!({})))).await;
            gui.and_then(|t| if matches!(t.ma, 400 | 422) { Ok(()) } else { self.dat(t).map(|_| ()) })
        } else {
            self.lay(&url).await.and_then(|t| {
                let v = t.json();
                if v.is_null() {
                    Err(hong(self.ten(), "trả 200 nhưng không phải JSON, có thể là trang đăng nhập.", "invalid_response"))
                } else if self.m.cfg.nha == Nha::Custom && (v.as_object().is_some_and(|o| o.contains_key("error")) || !v["data"].is_array()) {
                    Err(hong(self.ten(), "trả phản hồi lỗi hoặc thiếu danh sách model.", "invalid_response"))
                } else { Ok(()) }
            })
        };
        kq.map_err(|e| match e {
            LoiNha::Dung(e) => e.thong_diep,
            LoiNha::Khoa { ma: 402, .. } => format!("{}: tài khoản hết tiền (HTTP 402).", self.ten()),
            LoiNha::Khoa { ma: 429, .. } => format!("{}: khoá đang bị giới hạn (HTTP 429).", self.ten()),
            LoiNha::Khoa { ma, .. } => format!("{} không nhận khoá này (HTTP {ma}).", self.ten()),
            LoiNha::Chan403 { loi, .. } => loi.thong_diep,
            LoiNha::MotPhan { loi, .. } => loi.thong_diep,
        })
    }

    /// Danh sách model tạo ảnh lấy từ nơi cung cấp: (tên, có sửa được ảnh không).
    /// Lấy dở một nhóm mà đã có model của nhóm trước thì trả phần đã lấy
    /// kèm lỗi, không bỏ cả danh sách.
    pub async fn models(&self) -> Result<(Vec<(String, bool)>, Option<LoiNha>), LoiNha> {
        let ten = |v: &Value, k: &str| v[k].as_str().map(str::to_string);
        let ds = |v: &Value| v.as_array().cloned().ok_or_else(|| {
            match self.m.cfg.nha {
                Nha::Custom => self.m.xoa_dem(&format!("{}/models", self.base())),
                Nha::SdWebui => self.m.xoa_dem(&format!("{}/sdapi/v1/sd-models", self.base())),
                _ => {}
            }
            hong(self.ten(), "không lấy được danh sách model.", "invalid_response")
        });
        Ok((match self.m.cfg.nha {
            Nha::Gemini => {
                let url = format!("{}/v1beta/models?pageSize=1000", self.goc_gemini());
                let v = self.tai_lieu(&url, true).await?;
                // Google không khai model nào vẽ được, chỉ nói lên ở tên. Đây chỉ là gợi ý hiển thị: gõ tên model khác vẫn gọi được.
                // Cấu trúc sai thì xoá đệm, kẻo lần làm mới sau lại đọc đúng bản hỏng (lỗi 5).
                ds(&v["models"]).inspect_err(|_| self.m.xoa_dem(&url))?
                    .iter()
                    .filter(|m| m["supportedGenerationMethods"].as_array().is_some_and(|a| a.iter().any(|x| x == "generateContent")))
                    .filter_map(|m| ten(m, "name"))
                    .map(|n| n.trim_start_matches("models/").to_string())
                    .filter(|n| n.contains("image") || n.contains("banana"))
                    .map(|n| (n, true))
                    .collect()
            }
            Nha::Fal => {
                let mut ra = Vec::new();
                let mut loi_nhom = None;
                for (loai, sua) in [("text-to-image", false), ("image-to-image", true)] {
                    let url = format!("{}/v1/models?category={loai}&status=active&limit=50", self.goc("https://api.fal.ai"));
                    let kq = async {
                        let v = self.tai_lieu(&url, true).await?;
                        ds(&v["models"]).inspect_err(|_| self.m.xoa_dem(&url))
                    }
                    .await;
                    match kq {
                        Ok(ds) => ra.extend(ds.iter().filter_map(|m| ten(m, "endpoint_id")).map(|n| (n, sua))),
                        Err(e) => { loi_nhom.get_or_insert(e); }
                    }
                }
                if ra.is_empty() && let Some(e) = loi_nhom { return Err(e); }
                return Ok((ra, loi_nhom));
            }
            Nha::Bfl => {
                let url = format!("{}/openapi.json", self.goc("https://api.bfl.ai"));
                let v = self.tai_lieu(&url, false).await?;
                let duong = v["paths"].as_object().ok_or_else(|| {
                    self.m.xoa_dem(&url);
                    hong(self.ten(), "không lấy được danh sách model.", "invalid_response")
                })?.keys();
                duong.filter(|d| la_duong_ve_bfl(&v, d)).filter_map(|d| Some((d.strip_prefix("/v1/")?.to_string(), nhan_anh_goc_bfl(&v, d)))).collect()
            }
            Nha::Cloudflare => {
                let url = format!("{}/models/search?task=Text-to-Image&per_page=100", self.goc_cloudflare());
                let v = self.tai_lieu(&url, true).await?;
                ds(&v["result"]).inspect_err(|_| self.m.xoa_dem(&url))?.iter().filter_map(|m| ten(m, "name")).map(|n| (n, false)).collect()
            }
            Nha::HuggingFace => {
                let mut ra = Vec::new();
                let mut loi_nhom = None;
                for noi in ["hf-inference", "fal-ai"] {
                    let url = format!("{}/api/models?inference_provider={noi}&pipeline_tag=text-to-image&sort=trendingScore&limit=30", self.goc("https://huggingface.co"));
                    let kq = async {
                        let v = self.tai_lieu(&url, false).await?;
                        ds(&v).inspect_err(|_| self.m.xoa_dem(&url))
                    }
                    .await;
                    match kq {
                        Ok(ds) => ra.extend(ds.iter().filter_map(|m| ten(m, "id")).map(|n| (n, false))),
                        Err(e) => { loi_nhom.get_or_insert(e); }
                    }
                }
                if ra.is_empty() && let Some(e) = loi_nhom { return Err(e); }
                return Ok((ra, loi_nhom));
            }
            Nha::Nvidia => NVIDIA_CO_SAN.iter().map(|n| (n.to_string(), false)).collect(),
            Nha::SdWebui => {
                let v = self.tai_lieu(&format!("{}/sdapi/v1/sd-models", self.base()), true).await?;
                ds(&v)?.iter().filter_map(|m| ten(m, "model_name")).map(|n| (n, true)).collect()
            }
            Nha::Custom => {
                let v = self.tai_lieu(&format!("{}/models", self.base()), true).await?;
                // Cổng nào khai kiểu đầu ra thì chỉ lấy model ra ảnh; không khai thì liệt kê hết.
                let ra_anh = |m: &Value| m["architecture"]["output_modalities"].as_array().is_none_or(|a| a.iter().any(|x| x == "image"));
                ds(&v["data"])?.iter().filter(|m| ra_anh(m)).filter_map(|m| ten(m, "id")).map(|n| (n, true)).collect()
            }
        }, None))
    }
}

/// NVIDIA không có danh mục model ảnh gọi được bằng máy; hai tên này có trong tài liệu của họ, model khác gõ thẳng tên.
const NVIDIA_CO_SAN: &[&str] = &["black-forest-labs/flux.2-klein-4b", "black-forest-labs/flux.1-schnell"];

fn tham_so_bfl<'a>(ld: &'a Value, duong: &str) -> &'a Value {
    luoc_do::theo_ref(ld, &ld["paths"][duong]["post"]["requestBody"]["content"]["application/json"]["schema"])
}

/// Đường vẽ ảnh: chỉ bắt buộc câu mô tả và cho chọn khung hình. Loại video (có thời lượng), tinh chỉnh và các công cụ sửa riêng.
fn la_duong_ve_bfl(ld: &Value, duong: &str) -> bool {
    let s = tham_so_bfl(ld, duong);
    let co = |k: &str| s["properties"][k].is_object();
    let bat_buoc = s["required"].as_array().map_or(&[][..], Vec::as_slice);
    co("prompt") && (co("width") || co("aspect_ratio")) && !co("duration") && bat_buoc.iter().all(|b| b == "prompt")
}

fn nhan_anh_goc_bfl(ld: &Value, duong: &str) -> bool {
    let p = &tham_so_bfl(ld, duong)["properties"];
    p["input_image"].is_object() || p["images"].is_object()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn khoa_chi_theo_dia_chi_dung_mien() {
        let u = |s: &str| thuoc_mien(&Url::parse(s).expect("url"), "bfl.ai");
        assert!(u("https://bfl.ai/a") && u("https://api.us1.bfl.ai/v1/get_result?id=1"));
        assert!(!u("http://api.bfl.ai/a") && !u("https://xbfl.ai/a") && !u("https://bfl.ai.la.example/a") && !u("https://la.example/bfl.ai"));
    }

    #[test]
    fn ten_model_khong_thoat_duong_dan() {
        for m in ["@cf/black-forest-labs/flux-2-dev", "fal-ai/flux/schnell", "flux-pro-1.1", "imagen:x"] {
            assert!(duong_model(m).is_ok(), "{m}");
        }
        for m in ["../v1/credits", "a/../b", "a//b", "a?b=1", "a#b", "a%2fb", "a\\b", "", "a/", "a b", "."] {
            assert!(duong_model(m).is_err(), "{m}");
        }
    }

    #[test]
    fn cau_loi_o_moi_cho_ho_hay_dat() {
        for v in [json!({"error": {"message": "x"}}), json!({"error": "x"}), json!({"detail": [{"msg": "x"}]}), json!({"detail": "x"}), json!({"errors": [{"message": "x"}]}), json!({"errors": ["x"]}), json!({"message": "x"})] {
            assert_eq!(cau_loi(&v).as_deref(), Some("x"), "{v}");
        }
        assert_eq!(cau_loi(&json!({"a": 1})), None);
    }
}
