//! Tạo video bằng Google Veo cho module `gemini-api` (khả năng «video» của [`ChuyenTiepOpenai`]).
//!
//! Veo không có đường tương thích OpenAI: tạo việc ở API gốc (`POST {gốc}/models/<model>:predictLongRunning`), hỏi
//! thao tác tới khi xong (`GET {gốc}/<models/…/operations/…>`), rồi tải tệp từ địa chỉ Google trả về. Một lượt gọi chạy
//! trọn ba bước và trả tệp video — cùng hợp đồng với mọi nguồn video khác (`tao_video` giữ hạn 15 phút và sổ việc).
//!
//! - Tạo việc đi qua vòng xoay khoá chung ([`ChuyenTiepOpenai::goi_xoay_khoa`]): khoá hạng miễn phí bị từ chối Veo thì
//!   nghỉ việc «video» theo luật chung, không ảnh hưởng chat.
//! - Hỏi và tải dùng ĐÚNG khoá đã tạo việc (thao tác thuộc dự án của khoá đó).
//! - Tải: mỗi bước chuyển hướng qua bộ kiểm SSRF công khai và ghim IP đã kiểm; khoá chỉ gửi khi máy đích là máy của
//!   `base_url`. Không log URL (có thể mang chữ ký).

use std::net::SocketAddr;
use std::time::Duration;

use base64::Engine;
use serde_json::{Map, Value, json};

use crate::chuyen_tiep_openai::{ChuyenTiepOpenai, ThanGoi};
use crate::loi::LoiApi;
use crate::nha_cung_cap::{BoxFutureTho, PhanHoiTho};
use crate::tuyen::{chuan_hoa_loi_thuong_nguon, doc_phan_hoi_co_tran};

const VIEC: &str = "video";
const TIEU_DE_KHOA: &str = "x-goog-api-key";
/// Địa chỉ gốc thật của Google: tệp Google trả về nằm ở máy này thì tải qua máy của `base_url` (proxy chuyển nguyên đường).
const MAY_GOOGLE: &str = "generativelanguage.googleapis.com";
const HOI_MOI: Duration = Duration::from_secs(10);
/// Lỗi tạm (mạng, 5xx) liên tiếp khi hỏi thao tác trước khi bỏ cuộc.
const LOI_TAM_TOI_DA: u32 = 3;
const CHUYEN_HUONG_TOI_DA: usize = 5;
const HAN_TAI: Duration = Duration::from_secs(300);
/// Trường do lớp này tự dịch; trường khác của khách đi nguyên vào `parameters` (đổi tên sang camelCase).
const TRUONG_TU_DICH: &[&str] = &["model", "prompt", "image", "input_reference", "last_frame", "seconds", "size", "aspect_ratio"];

/// Móc `video` của [`crate::chuyen_tiep_openai::CauHinhChuyenTiep`].
pub fn lam<'a>(ncc: &'a ChuyenTiepOpenai, than: &'a Value) -> BoxFutureTho<'a> {
    Box::pin(chay(ncc, than))
}

fn sai(tin: impl Into<String>) -> LoiApi {
    LoiApi::new(400, tin.into(), Some("invalid_request_error"), Some("invalid_video_request"))
}

fn loi(ma: u16, tin: impl Into<String>, code: &str) -> LoiApi {
    LoiApi::new(ma, tin.into(), Some("api_error"), Some(code))
}

/// `^[A-Za-z0-9][A-Za-z0-9._-]{0,N}$`.
fn ten_hop_le(s: &str, toi_da: usize, cho_cham: bool) -> bool {
    let b = s.as_bytes();
    !b.is_empty()
        && b.len() <= toi_da
        && b[0].is_ascii_alphanumeric()
        && b[1..].iter().all(|&c| c.is_ascii_alphanumeric() || c == b'_' || c == b'-' || (cho_cham && c == b'.'))
}

/// Tên model đi vào ĐƯỜNG DẪN của API gốc: chặn «/», «:», «..».
fn ten_model_hop_le(s: &str) -> bool {
    ten_hop_le(s, 128, true) && !s.contains("..")
}

/// Tên thao tác Google trả về, sẽ ghép vào đường dẫn: đúng dạng `models/<model>/operations/<mã>`.
fn ten_thao_tac_hop_le(s: &str) -> bool {
    let p: Vec<&str> = s.split('/').collect();
    p.len() == 4 && p[0] == "models" && ten_model_hop_le(p[1]) && p[2] == "operations" && ten_hop_le(p[3], 256, false)
}

fn camel(ten: &str) -> String {
    let mut it = ten.split('_');
    let mut s = it.next().unwrap_or("").to_string();
    for x in it {
        let mut c = x.chars();
        if let Some(d) = c.next() {
            s.extend(d.to_uppercase());
            s.push_str(c.as_str());
        }
    }
    s
}

/// Ảnh đầu vào: data URL (`{"image_url": …}` cũng nhận) → `{bytesBase64Encoded, mimeType}`.
fn anh(v: &Value) -> Result<Value, LoiApi> {
    let v = if v.is_object() { &v["image_url"] } else { v };
    let hong = || sai("Ảnh đầu vào phải là data URL «data:image/…;base64,…».");
    let (dau, du_lieu) = v.as_str().and_then(|s| s.strip_prefix("data:")?.split_once(";base64,")).ok_or_else(hong)?;
    base64::engine::general_purpose::STANDARD.decode(du_lieu.trim()).map_err(|_| hong())?;
    let kieu = if dau.starts_with("image/") { dau } else { "image/png" };
    Ok(json!({"bytesBase64Encoded": du_lieu.trim(), "mimeType": kieu}))
}

fn co(v: &Value) -> bool {
    !(v.is_null() || v == &json!("") || v == &json!(false))
}

/// Thân yêu cầu `/v1/videos` → (tên model Veo, thân `predictLongRunning`).
fn than_veo(tien_to: &str, than: &Value) -> Result<(String, Value), LoiApi> {
    let model = than["model"].as_str().unwrap_or("");
    let ten = model.strip_prefix(&format!("{tien_to}/")).unwrap_or(model);
    let ten = ten.strip_prefix("models/").unwrap_or(ten);
    if !ten_model_hop_le(ten) {
        return Err(sai(format!("model «{model}» không hợp lệ (dạng {tien_to}/<tên model Veo>, ví dụ {tien_to}/veo-3.1-fast-generate-preview).")));
    }
    let prompt = than["prompt"].as_str().filter(|p| !p.trim().is_empty()).ok_or_else(|| sai("Thiếu «prompt» (mô tả video)."))?;
    let mut mau = json!({"prompt": prompt});
    if let Some(a) = ["image", "input_reference"].iter().map(|k| &than[*k]).find(|v| co(v)) {
        mau["image"] = anh(a)?;
    }
    if co(&than["last_frame"]) {
        mau["lastFrame"] = anh(&than["last_frame"])?;
    }
    let mut ts = Map::new();
    for (k, v) in than.as_object().into_iter().flatten() {
        if !v.is_null() && !TRUONG_TU_DICH.contains(&k.as_str()) {
            ts.insert(camel(k), v.clone());
        }
    }
    // Hợp đồng chỉ trả một tệp: không để khách trả tiền cho mẫu bị bỏ.
    if let Some(n) = ts.get_mut("sampleCount") {
        let so = match &*n {
            Value::Number(v) => v.as_i64(),
            Value::String(s) => s.trim().parse::<i64>().ok(),
            _ => None,
        };
        if so != Some(1) {
            return Err(sai("Chỉ hỗ trợ tạo một video mỗi lượt («sample_count» phải bằng 1)."));
        }
        *n = json!(1);
    }
    if let Some(s) = than.get("seconds").filter(|v| co(v)) {
        ts.entry("durationSeconds").or_insert_with(|| s.clone());
    }
    if let Some(ds) = ts.get("durationSeconds").cloned() {
        let so = match &ds {
            Value::Number(n) => n.as_i64(),
            Value::String(s) => s.trim().parse::<i64>().ok(),
            _ => None,
        };
        ts.insert("durationSeconds".into(), json!(so.ok_or_else(|| sai(format!("Thời lượng {ds} phải là số giây nguyên (Veo nhận 4, 6 hoặc 8).")))?));
    }
    // Tỷ lệ và kích thước là hai yêu cầu độc lập.
    let ty_le_goc = ts.remove("aspectRatio");
    for (truong, gia_tri) in [
        ("aspectRatio", ty_le_goc.as_ref()),
        ("aspect_ratio", than.get("aspect_ratio")),
        ("size", than.get("size")),
    ] {
        let Some(gia_tri) = gia_tri.filter(|v| !v.is_null()) else { continue };
        let s = gia_tri.as_str().map(str::trim)
            .ok_or_else(|| sai("Khung hình phải dạng «16:9» ở «aspect_ratio» hoặc «1280x720» ở «size»."))?;
        if matches!(s, "" | "auto") {
            continue;
        }
        let (r, c) = s
            .split_once([':', 'x'])
            .and_then(|(r, c)| Some((r.trim().parse::<u32>().ok()?, c.trim().parse::<u32>().ok()?)))
            .filter(|&(r, c)| r > 0 && c > 0)
            .ok_or_else(|| sai("Khung hình phải dạng «16:9» ở «aspect_ratio» hoặc «1280x720» ở «size»."))?;
        let (r, c) = (u64::from(r), u64::from(c));
        let ty_le = if r * 9 == c * 16 {
            "16:9"
        } else if r * 16 == c * 9 {
            "9:16"
        } else {
            return Err(sai("Veo chỉ hỗ trợ khung hình 16:9 hoặc 9:16."));
        };
        if ts.get("aspectRatio").is_some_and(|v| v != ty_le) {
            return Err(sai("Tỷ lệ khung hình và kích thước không khớp."));
        }
        ts.insert("aspectRatio".into(), json!(ty_le));
        if truong == "size" && s.contains('x') {
            let do_phan_giai = match (r.min(c), r.max(c)) {
                (720, 1280) => "720p",
                (1080, 1920) => "1080p",
                (2160, 3840) => "4k",
                _ => return Err(sai("Veo không hỗ trợ kích thước video này.")),
            };
            if ts.get("resolution").is_some_and(|v| v != do_phan_giai) {
                return Err(sai("Độ phân giải và kích thước không khớp."));
            }
            if do_phan_giai != "720p" {
                ts.insert("resolution".into(), json!(do_phan_giai));
            }
        }
    }
    let mut v = json!({"instances": [mau]});
    if !ts.is_empty() {
        v["parameters"] = Value::Object(ts);
    }
    Ok((ten.to_string(), v))
}

/// `base_url` tương thích OpenAI (`…/v1beta/openai`) → gốc API (`…/v1beta`).
fn goc_api(goc: &str) -> &str {
    goc.trim_end_matches('/').trim_end_matches("/openai")
}

/// Giữ tiền tố proxy, chỉ tính là đã có khi khớp trọn đoạn đường.
fn duong_tai(goc: &str, duong: &str) -> String {
    let goc = goc_api(goc);
    let tien_to = goc.strip_suffix("/v1beta").or_else(|| goc.strip_suffix("/v1")).unwrap_or(goc);
    if duong.strip_prefix(tien_to).is_some_and(|s| s.is_empty() || s.starts_with('/')) {
        duong.to_string()
    } else {
        format!("{tien_to}{duong}")
    }
}

/// (scheme, máy[:cổng]) — so «cùng máy» để quyết có gửi khoá không.
fn may_cua(u: &reqwest::Url) -> (String, String) {
    let may = u.host_str().map(|h| u.port().map_or_else(|| h.to_string(), |p| format!("{h}:{p}"))).unwrap_or_default();
    (u.scheme().to_string(), may)
}

/// Trạng thái một thao tác: chưa xong → `None`; xong → địa chỉ tệp, hoặc lỗi (Google báo lỗi, hay bộ lọc an toàn chặn).
fn ket_qua(ncc: &ChuyenTiepOpenai, j: &Value) -> Option<Result<String, LoiApi>> {
    if j["done"].as_bool() != Some(true) {
        return None;
    }
    let nhay_cam = ncc.chuoi_nhay_cam();
    let che = |s: &str| nhay_cam.iter().filter(|k| !k.is_empty()).fold(s.to_string(), |s, k| s.replace(k.as_str(), "…"));
    if let Some(e) = j.get("error").filter(|e| e.is_object()) {
        let tin = e["message"].as_str().filter(|s| !s.is_empty()).unwrap_or("Google báo tạo video lỗi");
        return Some(Err(loi(502, che(tin), "video_failed")));
    }
    let kq = &j["response"]["generateVideoResponse"];
    if let Some(uri) = kq.pointer("/generatedSamples/0/video/uri").and_then(Value::as_str).filter(|s| !s.is_empty()) {
        return Some(Ok(uri.to_string()));
    }
    let mut tin = "Google báo xong nhưng không có video".to_string();
    if let Some(ly_do) = kq["raiMediaFilteredReasons"].as_array().filter(|a| !a.is_empty()) {
        let ds: Vec<String> = ly_do.iter().map(|x| x.as_str().map_or_else(|| x.to_string(), str::to_owned)).collect();
        tin += &format!(" — bộ lọc an toàn của Google: {}", ds.join("; "));
    }
    Some(Err(loi(502, che(&tin), "no_video")))
}

async fn chay(ncc: &ChuyenTiepOpenai, than: &Value) -> Result<PhanHoiTho, LoiApi> {
    let cfg = ncc.cfg();
    let (ten, than_goc) = than_veo(&cfg.tien_to, than)?;
    let duong = format!("models/{ten}:predictLongRunning");
    let url_tao = |goc: &str| format!("{}/{duong}", goc_api(goc));
    let (khoa, ph) = ncc.goi_xoay_khoa(VIEC, &url_tao, Some(TIEU_DE_KHOA), &ThanGoi::Json(than_goc)).await?;
    let op = serde_json::from_slice::<Value>(&ph.than)
        .ok()
        .and_then(|j| j["name"].as_str().map(str::to_owned))
        .filter(|t| ten_thao_tac_hop_le(t))
        .ok_or_else(|| loi(502, format!("{} nhận yêu cầu tạo video nhưng không trả tên thao tác hợp lệ.", cfg.ten), "upstream_invalid"))?;

    let mut loi_tam = 0_u32;
    let uri = loop {
        let (client, goc) = ncc.ket_noi(cfg.timeout_doc, false).await?;
        let rb = ncc.gan_khoa(client.get(format!("{}/{op}", goc_api(&goc))), &khoa, Some(TIEU_DE_KHOA));
        let tra = match rb.send().await {
            Ok(r) => {
                let ma = r.status().as_u16();
                // Đứt mạng lúc đọc thân cũng là lỗi tạm, đi cùng vòng thử lại như lỗi gửi.
                match doc_phan_hoi_co_tran(r, cfg.toi_da_bytes, cfg.toi_da_mb, &cfg.ten).await {
                    Err(e) => Err(e),
                    Ok(raw) if ma == 200 => {
                        let j = serde_json::from_slice::<Value>(&raw).ok().filter(Value::is_object);
                        Ok(j.ok_or_else(|| loi(502, format!("{} trả trạng thái video không phải JSON.", cfg.ten), "upstream_invalid"))?)
                    }
                    Ok(raw) => Err(chuan_hoa_loi_thuong_nguon(ma, &raw, &cfg.ten, &ncc.chuoi_nhay_cam())),
                }
            }
            Err(_) => Err(loi(502, format!("Không hỏi được {} về video đang tạo.", cfg.ten), "upstream_unreachable")),
        };
        match tra {
            Ok(j) => {
                loi_tam = 0;
                if let Some(kq) = ket_qua(ncc, &j) {
                    break kq?;
                }
            }
            Err(e) if e.ma >= 500 && loi_tam < LOI_TAM_TOI_DA => loi_tam += 1,
            Err(e) => return Err(e),
        }
        tokio::time::sleep(HOI_MOI).await;
    };
    match tokio::time::timeout(HAN_TAI, tai(ncc, &uri, &khoa)).await {
        Ok(kq) => kq,
        Err(_) => Err(loi(504, "Tải video quá thời gian.", "upstream_timeout")),
    }
}

/// Tải tệp: địa chỉ ở máy Google thật đổi sang máy của `base_url`; tự đi chuyển hướng, mỗi bước kiểm SSRF và ghim IP.
async fn tai(ncc: &ChuyenTiepOpenai, uri: &str, khoa: &str) -> Result<PhanHoiTho, LoiApi> {
    let cfg = ncc.cfg();
    let khong_hop_le = || loi(502, "Địa chỉ tải video không hợp lệ.", "invalid_url");
    let goc = reqwest::Url::parse(&cfg.base_url).map_err(|_| khong_hop_le())?;
    let may_khoa = may_cua(&goc);
    let mut url = reqwest::Url::parse(uri).map_err(|_| khong_hop_le())?;
    if url.host_str() == Some(MAY_GOOGLE) && url.scheme() == "https" {
        let mut moi = goc.clone();
        moi.set_path(&duong_tai(goc.path(), url.path()));
        moi.set_query(url.query());
        url = moi;
    }
    let tran_mb = crate::tao_video::VIDEO_TOI_DA_MB;
    for _ in 0..=CHUYEN_HUONG_TOI_DA {
        let (u, host, port, ip) = crate::ssrf::kiem_va_phan_giai_url_cong_khai(url.as_str(), cfg.cho_phep_loopback)
            .await
            .map_err(|_| loi(502, "Đích tải video bị chặn (không phải địa chỉ công khai).", "ssrf_blocked"))?;
        let mut b = reqwest::Client::builder().redirect(reqwest::redirect::Policy::none()).connect_timeout(Duration::from_secs(10));
        if host.parse::<std::net::IpAddr>().is_err() {
            b = b.resolve(&host, SocketAddr::new(ip, port));
        }
        let client = b.build().map_err(|_| loi(502, "Không dựng được kết nối tải video.", "upstream_unreachable"))?;
        let mut rb = client.get(u.clone());
        rb = if may_cua(&u) == may_khoa {
            ncc.gan_khoa(rb, khoa, Some(TIEU_DE_KHOA))
        } else {
            rb
        };
        let r = rb.send().await.map_err(|_| loi(502, "Không tải được video: lỗi mạng.", "upstream_unreachable"))?;
        let ma = r.status().as_u16();
        if r.status().is_redirection() {
            let loc = r.headers().get(reqwest::header::LOCATION).and_then(|v| v.to_str().ok()).ok_or_else(khong_hop_le)?;
            url = u.join(loc).map_err(|_| khong_hop_le())?;
            continue;
        }
        let raw = doc_phan_hoi_co_tran(r, tran_mb * 1024 * 1024, tran_mb as f64, "tải video").await?;
        if ma != 200 {
            return Err(chuan_hoa_loi_thuong_nguon(ma, &raw, &cfg.ten, &ncc.chuoi_nhay_cam()));
        }
        let kieu = crate::gemini_web::kieu_video(&raw).ok_or_else(|| loi(502, "Tệp tải về không phải video.", "no_video"))?;
        return Ok(PhanHoiTho { ma: 200, kieu: kieu.to_string(), than: raw, retry_after: None });
    }
    Err(loi(502, format!("Tải video: quá {CHUYEN_HUONG_TOI_DA} lần chuyển hướng."), "too_many_redirects"))
}

/// Khả năng một model trong danh sách API gốc (như `_kha_nang` của bản Python, `modules/gemini-api/module.py`):
/// - «video»: có `predictLongRunning` (Veo) — dấu hiệu cấu trúc;
/// - «anh»: có `predict` (Imagen); hoặc có `generateContent` và tên (tách đoạn theo «-» «_» «.» «/») có đoạn «image» hay hai
///   đoạn liền «nano» «banana». Đây là chỗ duy nhất phân loại theo chữ, cố ý: model ảnh dạng Gemini khai phương thức giống hệt
///   model chat (đo 12/10/2026 trên 62 model thật), không trường nào cho biết kiểu đầu ra; tên là do Google đặt.
fn kha_nang(ten: &str, pt: &[&str]) -> Vec<String> {
    let thuong = ten.to_lowercase();
    let doan: Vec<&str> = thuong.split(['-', '_', '.', '/']).collect();
    let ten_anh = doan.contains(&"image") || doan.windows(2).any(|w| w == ["nano", "banana"]);
    let mut kn = Vec::new();
    if pt.contains(&"predict") || (pt.contains(&"generateContent") && ten_anh) {
        kn.push("anh".to_string());
    }
    if pt.contains(&"predictLongRunning") {
        kn.push("video".to_string());
    }
    kn
}

/// Móc `nhan_model`: hỏi danh sách model của API gốc, gắn nhãn ảnh/video.
pub fn nhan_model<'a>(
    ncc: &'a ChuyenTiepOpenai,
    khoa: &'a str,
) -> std::pin::Pin<Box<dyn std::future::Future<Output = Vec<(String, Vec<String>)>> + Send + 'a>> {
    Box::pin(async move { danh_sach_goc(ncc, khoa).await.unwrap_or_default() })
}

async fn danh_sach_goc(ncc: &ChuyenTiepOpenai, khoa: &str) -> Option<Vec<(String, Vec<String>)>> {
    let cfg = ncc.cfg();
    let (client, goc) = ncc.ket_noi(Duration::from_secs(15), false).await.ok()?;
    let r = ncc.gan_khoa(client.get(format!("{}/models?pageSize=1000", goc_api(&goc))), khoa, Some(TIEU_DE_KHOA)).send().await.ok()?;
    if r.status() != reqwest::StatusCode::OK {
        tracing::warn!(module = %cfg.id, ma = r.status().as_u16(), "không lấy được danh sách model gốc — model không gắn nhãn ảnh/video");
        return None;
    }
    let raw = doc_phan_hoi_co_tran(r, cfg.toi_da_bytes, cfg.toi_da_mb, &cfg.ten).await.ok()?;
    let j: Value = serde_json::from_slice(&raw).ok()?;
    let ds = j["models"].as_array()?.iter().filter_map(|m| {
        let ten = m["name"].as_str()?;
        let pt: Vec<&str> = m["supportedGenerationMethods"].as_array()?.iter().filter_map(Value::as_str).collect();
        let kn = kha_nang(ten.strip_prefix("models/").unwrap_or(ten), &pt);
        (!kn.is_empty()).then(|| ((cfg.doi_id_model)(ten), kn))
    });
    Some(ds.collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn than_veo_dich_truong_openai_sang_veo() {
        let anh = "data:image/jpeg;base64,AAAA";
        let (ten, v) = than_veo(
            "gemini-api",
            &json!({"model": "gemini-api/veo-3.1-fast-generate-preview", "prompt": "mèo", "seconds": "8", "size": "720x1280",
                    "input_reference": anh, "negative_prompt": "mờ"}),
        )
        .unwrap();
        assert_eq!(ten, "veo-3.1-fast-generate-preview");
        assert_eq!(v["instances"][0]["image"], json!({"bytesBase64Encoded": "AAAA", "mimeType": "image/jpeg"}));
        assert_eq!(v["parameters"], json!({"durationSeconds": 8, "aspectRatio": "9:16", "negativePrompt": "mờ"}));
    }

    #[test]
    fn than_veo_chi_nhan_mot_mau_va_chuan_hoa_chuoi_so() {
        for truong in ["sample_count", "sampleCount"] {
            let mut than = json!({"model": "veo-gia", "prompt": "mây"});
            for n in [json!(1), json!("1"), json!(" 1 ")] {
                than[truong] = n;
                let (_, v) = than_veo("gemini-api", &than).unwrap();
                assert_eq!(v["parameters"]["sampleCount"], json!(1));
            }
            for n in [json!(2), json!("2"), json!(0), json!(false), json!(""), json!(1.5)] {
                than[truong] = n;
                assert_eq!(than_veo("gemini-api", &than).unwrap_err().ma, 400);
            }
        }
    }

    #[test]
    fn than_veo_khong_suy_do_phan_giai_tu_ty_le() {
        let (_, v) = than_veo("gemini-api", &json!({"model": "veo-gia", "prompt": "mây", "aspect_ratio": "1920:1080"})).unwrap();
        assert_eq!(v["parameters"], json!({"aspectRatio": "16:9"}));
        let (_, v) = than_veo("gemini-api", &json!({"model": "veo-gia", "prompt": "mây", "size": "1920x1080"})).unwrap();
        assert_eq!(v["parameters"], json!({"aspectRatio": "16:9", "resolution": "1080p"}));
    }

    #[test]
    fn than_veo_giu_kich_thuoc_4k() {
        let than = json!({"model": "veo-gia", "prompt": "mây", "size": "3840x2160", "resolution": "4k"});
        let (_, v) = than_veo("gemini-api", &than).unwrap();
        assert_eq!(v["parameters"], json!({"aspectRatio": "16:9", "resolution": "4k"}));
        let than = json!({"model": "veo-gia", "prompt": "mây", "size": "2160x3840"});
        let (_, v) = than_veo("gemini-api", &than).unwrap();
        assert_eq!(v["parameters"], json!({"aspectRatio": "9:16", "resolution": "4k"}));
    }

    #[test]
    fn than_veo_doc_kich_thuoc_khi_da_co_ty_le() {
        for ty_le in ["16:9", "auto", ""] {
            let than = json!({"model": "veo-gia", "prompt": "mây", "aspect_ratio": ty_le, "size": "1920x1080"});
            let (_, v) = than_veo("gemini-api", &than).unwrap();
            assert_eq!(v["parameters"], json!({"aspectRatio": "16:9", "resolution": "1080p"}));
        }
        let than = json!({"model": "veo-gia", "prompt": "mây", "aspect_ratio": "auto", "size": "720x1280"});
        let (_, v) = than_veo("gemini-api", &than).unwrap();
        assert_eq!(v["parameters"], json!({"aspectRatio": "9:16"}));
    }

    #[test]
    fn than_veo_chan_khung_hinh_khong_the_dap_ung() {
        for (ty_le, kich_thuoc) in [
            ("0:0", ""), ("1:1", ""), ("", "0x0"), ("", "1792x1024"),
            ("", "640x360"), ("16:9", "720x1280"), ("1:1", "1920x1080"),
        ] {
            let than = json!({"model": "veo-gia", "prompt": "mây", "aspect_ratio": ty_le, "size": kich_thuoc});
            assert_eq!(than_veo("gemini-api", &than).unwrap_err().ma, 400, "{ty_le} {kich_thuoc}");
        }
    }

    #[test]
    fn than_veo_chan_khung_hinh_sai_kieu() {
        for truong in ["aspectRatio", "aspect_ratio", "size"] {
            let mut than = json!({"model": "veo-gia", "prompt": "mây"});
            for gia_tri in [json!(1), json!(false), json!([]), json!({})] {
                than[truong] = gia_tri;
                assert_eq!(than_veo("gemini-api", &than).unwrap_err().ma, 400);
            }
        }
    }

    #[test]
    fn than_veo_truong_null_la_de_trong() {
        let than = json!({"model": "veo-gia", "prompt": "mây", "aspect_ratio": null, "sample_count": null, "size": "720x1280"});
        let (_, v) = than_veo("gemini-api", &than).unwrap();
        assert_eq!(v["parameters"], json!({"aspectRatio": "9:16"}));
    }

    #[test]
    fn than_veo_chan_kich_thuoc_lon_khong_tran_so() {
        let than = json!({"model": "veo-gia", "prompt": "mây", "size": "4294967295x1"});
        assert_eq!(than_veo("gemini-api", &than).unwrap_err().ma, 400);
    }

    #[test]
    fn than_veo_chan_model_che_duong_va_thieu_prompt() {
        for m in ["gemini-api/../x", "gemini-api/a:b", "gemini-api/a/b", "gemini-api/"] {
            assert_eq!(than_veo("gemini-api", &json!({"model": m, "prompt": "p"})).unwrap_err().ma, 400, "{m}");
        }
        assert!(than_veo("gemini-api", &json!({"model": "gemini-api/veo-3", "prompt": " "})).is_err());
        assert!(than_veo("gemini-api", &json!({"model": "gemini-api/veo-3", "prompt": "p", "seconds": "tám"})).is_err());
    }

    #[test]
    fn ten_thao_tac_chi_nhan_dang_google() {
        assert!(ten_thao_tac_hop_le("models/veo-3.1/operations/abc-123"));
        for t in ["models/veo/operations/../../x", "models/veo/operations", "x/veo/operations/a", "models/veo/operations/a?b", "models/veo/operations/a/b"] {
            assert!(!ten_thao_tac_hop_le(t), "{t}");
        }
    }

    #[test]
    fn nhan_kha_nang_theo_phuong_thuc_va_ten_google() {
        let gc = ["generateContent", "countTokens"];
        assert_eq!(kha_nang("veo-3.1-generate-preview", &["predictLongRunning"]), vec!["video"]);
        assert_eq!(kha_nang("imagen-4.0-generate-001", &["predict"]), vec!["anh"]);
        assert_eq!(kha_nang("gemini-3-pro-image-preview", &gc), vec!["anh"]);
        assert_eq!(kha_nang("gemini-nano-banana-2.1", &gc), vec!["anh"]);
        for chat in ["gemini-2.5-flash", "gemini-imagery-x", "nanobanana-1"] {
            assert!(kha_nang(chat, &gc).is_empty(), "{chat}");
        }
    }

    #[test]
    fn goc_api_bo_duoi_openai() {
        assert_eq!(goc_api("https://may.vi-du.test/v1beta/openai"), "https://may.vi-du.test/v1beta");
        assert_eq!(goc_api("https://may.vi-du.test/v1beta"), "https://may.vi-du.test/v1beta");
    }

    #[test]
    fn duong_tai_khop_tron_doan_tien_to_proxy() {
        let goc = "/v1/v1beta/openai";
        assert_eq!(duong_tai(goc, "/v1beta/files/mau"), "/v1/v1beta/files/mau");
        assert_eq!(duong_tai(goc, "/v1/v1beta/files/mau"), "/v1/v1beta/files/mau");
        assert_eq!(duong_tai("/v1beta/openai", "/v1beta/files/mau"), "/v1beta/files/mau");
    }

    #[test]
    fn duong_tai_khong_ghep_trung_phien_ban_api() {
        assert_eq!(duong_tai("/v1/openai", "/v1beta/files/mau"), "/v1beta/files/mau");
        assert_eq!(duong_tai("/gemini/v1/openai", "/v1beta/files/mau"), "/gemini/v1beta/files/mau");
        assert_eq!(duong_tai("/gemini/v1beta/openai", "/v1beta/files/mau"), "/gemini/v1beta/files/mau");
    }
}
