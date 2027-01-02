//! Module `viettel-ai`: trò chuyện, đọc ra tiếng, nghe ra chữ, đọc giấy tờ và biển số bằng Viettel AI.
//!
//! Hai nguồn, khai một hoặc cả hai:
//! - **Model Hub** (khoá API, chuẩn OpenAI): đi qua bộ chuyển tiếp chung, danh sách model lấy từ `GET /models`.
//! - **Gói Trải nghiệm** (token riêng, dạng gọi riêng): đọc, nghe, nhận biển số.
//!
//! Đọc và nghe dùng gói Trải nghiệm trước vì có hạn mức cho sẵn, hỏng thì sang Model Hub. Biển số và giấy tờ gọi như một
//! model trò chuyện: gửi ảnh, nhận chữ.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as B64;
use chuyen_tiep_thuan_rs::thuan::nhan_khoa;
use reqwest::multipart::{Form, Part};
use serde_json::{Map, Value, json};

use crate::anh_ai::yeu_cau::kieu_anh;
use crate::cau_hinh::CauHinh;
use crate::chuyen_tiep_openai::{CauHinhChuyenTiep, ChuyenTiepOpenai, ds_khoa, ket_noi_ghim};
use crate::loi::LoiApi;
use crate::module_dung_san::KetQuaKiem;
use crate::nha_cung_cap::{
    BoxFutureChat, BoxFutureLuong, BoxFutureTho, KetQuaLuong, NhaCungCapChat, PhanHoiChat, PhanHoiTho, ThongTinModel,
};
use crate::tuyen::doc_phan_hoi_co_tran;
use crate::yeu_cau_tep::YeuCauTep;

pub const ID: &str = "viettel-ai";
const TEN: &str = "Viettel AI";
const GOC: &str = "https://viettelai.vn";
const DUONG_HUB: &str = "/model-as-a-service/v1";
const M_DOC: &str = "vai-tts";
const M_NGHE: &str = "vai-stt";
const M_BIEN_SO: &str = "bien-so";
/// Model đọc giấy tờ của Model Hub đi đường `/ocr` thay vì trò chuyện.
const GIAY_TO: &[&str] = &["car_inspection", "car_registration", "id_card", "passport", "driver_license", "invoice"];
/// Phần giấy tờ có trong tài liệu của Viettel; các loại còn lại vẫn gọi được nhưng không quảng cáo.
const GIAY_TO_HIEN: usize = 2;
const GIONG_MAC_DINH: &str = "hn-quynhanh";
/// Gói Trải nghiệm chỉ đọc tối đa ngần này ký tự mỗi lượt gọi.
const DOC_TOI_DA: usize = 500;
const NGHI_TOKEN: f64 = 3600.0;
const NGHI_DON_DAP: f64 = 60.0;

fn bay_gio() -> f64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0.0, |d| d.as_secs_f64())
}

fn sai(cau: impl Into<String>, code: &str) -> LoiApi {
    LoiApi::new(400, cau.into(), Some("invalid_request_error"), Some(code))
}

/// `/models` chỉ trả tên, không nói model làm được gì, nên phải nhìn tên. Tên lạ thì coi là model trò chuyện.
fn kha_nang_model(id: &str) -> &'static str {
    let t = id.to_lowercase();
    if t == M_DOC {
        "noi"
    } else if t == M_NGHE {
        "nghe"
    } else if t.contains("rerank") {
        "xep_hang"
    } else if t.contains("embed") {
        "nhung"
    } else {
        "chat"
    }
}

/// Mã giọng của Viettel luôn có dạng `vùng-tên`. Khách chuẩn OpenAI hay gửi «alloy»… hoặc bỏ trống (Model Hub trả 500): dùng giọng mặc định.
fn giong(than: &Value) -> &str {
    than["voice"].as_str().map(str::trim).filter(|g| g.contains('-')).unwrap_or(GIONG_MAC_DINH)
}

/// Chia chữ thành các đoạn không quá `DOC_TOI_DA` ký tự, ưu tiên cắt ở cuối câu, rồi dấu phẩy, rồi khoảng trắng.
fn chia_doan(chu: &str) -> Vec<String> {
    let mut ra = Vec::new();
    let mut con: Vec<char> = chu.trim().chars().collect();
    while con.len() > DOC_TOI_DA {
        let dau = &con[..=DOC_TOI_DA];
        let sau = |dau_cau: &[char]| (1..DOC_TOI_DA).rev().find(|i| dau_cau.contains(&dau[*i]) && dau[i + 1].is_whitespace()).map(|i| i + 1);
        let cat = dau
            .iter()
            .rposition(|c| *c == '\n')
            .filter(|i| *i > 0)
            .or_else(|| sau(&['.', '!', '?', '…', ':', ';']))
            .or_else(|| sau(&[',']))
            .or_else(|| dau.iter().rposition(|c| c.is_whitespace()).filter(|i| *i > 0))
            .unwrap_or(DOC_TOI_DA);
        let duoi = con.split_off(cat);
        ra.push(con.iter().collect::<String>().trim().to_string());
        con = duoi.into_iter().skip_while(|c| c.is_whitespace()).collect();
    }
    ra.push(con.into_iter().collect());
    ra.retain(|s: &String| !s.is_empty());
    ra
}

/// Bỏ thẻ ID3 giữa các đoạn MP3, kẻo vài máy phát dừng ở chỗ nối.
fn noi_mp3(ds: &[Vec<u8>]) -> Vec<u8> {
    let mut ra = Vec::new();
    for (i, d) in ds.iter().enumerate() {
        let mut d = d.as_slice();
        if i > 0 && d.starts_with(b"ID3") && d.len() > 10 {
            let dai = d[6..10].iter().fold(0_usize, |a, b| (a << 7) | usize::from(b & 0x7f)) + if d[5] & 0x10 == 0 { 10 } else { 20 };
            d = d.get(dai..).unwrap_or(d);
        }
        if i + 1 < ds.len() && d.len() >= 128 && d[d.len() - 128..].starts_with(b"TAG") {
            d = &d[..d.len() - 128];
        }
        ra.extend_from_slice(d);
    }
    ra
}

/// (khối `fmt `, dữ liệu) của một tệp WAV.
fn tach_wav(b: &[u8]) -> Option<(&[u8], &[u8])> {
    if !b.starts_with(b"RIFF") || b.get(8..12)? != b"WAVE" {
        return None;
    }
    let (mut i, mut fmt) = (12_usize, None);
    loop {
        let dai = u32::from_le_bytes(b.get(i + 4..i + 8)?.try_into().ok()?) as usize;
        let tu = i + 8;
        match b.get(i..i + 4)? {
            b"fmt " => fmt = Some(b.get(tu..tu.checked_add(dai)?)?),
            // Bản ghi ra theo luồng có khi khai độ dài quá thật: lấy tới hết tệp.
            b"data" => return Some((fmt?, &b[tu..tu.checked_add(dai)?.min(b.len())])),
            _ => {}
        }
        i = tu.checked_add(dai)?.checked_add(dai % 2)?;
    }
}

fn noi_wav(ds: &[Vec<u8>]) -> Option<Vec<u8>> {
    let phan: Vec<_> = ds.iter().map(|d| tach_wav(d)).collect::<Option<_>>()?;
    let fmt = phan.first()?.0;
    if phan.iter().any(|p| p.0 != fmt) {
        return None;
    }
    let du: Vec<u8> = phan.iter().flat_map(|p| p.1).copied().collect();
    let dai = |n: usize| u32::try_from(n).ok().map(u32::to_le_bytes);
    let mut ra = [&b"RIFF"[..], &dai(20 + fmt.len() + du.len())?, b"WAVEfmt ", &dai(fmt.len())?, fmt, b"data", &dai(du.len())?].concat();
    ra.extend(du);
    Some(ra)
}

/// MP3 hợp lệ: bỏ qua thẻ ID3 đúng kích thước khai trong thẻ, rồi phải có một khung MPEG Layer III
/// đủ dữ liệu theo tốc độ bit/tần số mẫu khai trong đầu khung. Thẻ ID3 đơn độc hay vài byte đầu khung giả không đủ.
fn la_mp3(than: &[u8]) -> bool {
    let mut du = than;
    if du.starts_with(b"ID3") {
        if du.len() < 10 || du[6..10].iter().any(|b| b & 0x80 != 0) {
            return false;
        }
        let dai = du[6..10].iter().fold(0_usize, |a, b| (a << 7) | usize::from(*b)) + 10 + if du[5] & 0x10 == 0 { 0 } else { 10 };
        du = match du.get(dai..) {
            Some(r) => r,
            None => return false,
        };
    }
    if du.len() < 4 || du[0] != 0xff || du[1] & 0xe0 != 0xe0 {
        return false;
    }
    let (phien_ban, lop) = ((du[1] >> 3) & 0x03, (du[1] >> 1) & 0x03);
    let (chi_so_bit, chi_so_mau, dem) = ((du[2] >> 4) & 0x0f, (du[2] >> 2) & 0x03, usize::from((du[2] >> 1) & 1));
    // Chỉ Layer III; tốc độ bit tự do (0) không tính được độ dài khung nên không xác nhận được.
    if phien_ban == 1 || lop != 1 || chi_so_bit == 0 || chi_so_bit == 15 || chi_so_mau == 3 {
        return false;
    }
    let (bang_bit, bang_mau, he_so): (&[usize], &[usize], usize) = match phien_ban {
        3 => (&[0, 32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320], &[44100, 48000, 32000], 144),
        2 => (&[0, 8, 16, 24, 32, 40, 48, 56, 64, 80, 96, 112, 128, 144, 160], &[22050, 24000, 16000], 72),
        _ => (&[0, 8, 16, 24, 32, 40, 48, 56, 64, 80, 96, 112, 128, 144, 160], &[11025, 12000, 8000], 72),
    };
    let dai_khung = he_so * bang_bit[usize::from(chi_so_bit)] * 1000 / bang_mau[usize::from(chi_so_mau)] + dem;
    du.len() >= dai_khung
}

/// Thân có đúng dạng âm thanh đã yêu cầu không (3 = MP3, 2 = WAV). Trang HTML bảo trì hay JSON lỗi trả HTTP 200
/// không phải tiếng, không được đưa cho khách hay coi là token dùng được.
fn la_am_thanh(than: &[u8], ma: u8) -> bool {
    match ma {
        2 => tach_wav(than).is_some(),
        _ => la_mp3(than),
    }
}

struct ViettelAi {
    hub: Option<Arc<ChuyenTiepOpenai>>,
    token: Vec<String>,
    goc: String,
    cho_phep_loopback: bool,
    het_gio: Duration,
    tran: (usize, f64),
    /// (token, việc) → hết nghỉ lúc. Hạn mức của gói tính riêng từng việc.
    nghi: Mutex<HashMap<(String, &'static str), f64>>,
}

/// Thân gửi đi; token khác nhau mỗi lượt nên phải dựng lại.
enum Than {
    Json(Value),
    Tep(Form),
}

struct TraVe {
    kieu: String,
    than: Vec<u8>,
}

fn doc_json(than: &[u8]) -> Option<Value> {
    serde_json::from_slice::<Value>(than).ok().filter(Value::is_object)
}

/// Mã lỗi nằm trong thân: gói Trải nghiệm có lúc trả HTTP 200 kèm `{"code": 401, "vi_message": …}`.
fn ma_trong_than(v: &Value) -> Option<u16> {
    match &v["code"] {
        Value::Number(n) => n.as_u64().and_then(|n| u16::try_from(n).ok()),
        Value::String(s) => s.trim().parse().ok(),
        _ => None,
    }
    .filter(|m| (400..600).contains(m))
}

/// Chữ nghe được: Viettel lồng kết quả trong `response`/`result`, bên trong là chuỗi, đối tượng hoặc danh sách câu.
fn chu_nghe(v: &Value, sau: u8) -> Option<String> {
    match v {
        Value::String(s) => Some(s.trim().to_string()),
        Value::Array(a) if sau > 0 => {
            let ds: Vec<String> = a.iter().filter_map(|x| chu_nghe(x, sau - 1)).filter(|s| !s.is_empty()).collect();
            (a.is_empty() || !ds.is_empty()).then(|| ds.join(" "))
        }
        Value::Object(o) if sau > 0 => ["text", "transcript", "transcription", "sentence", "utterance", "content"]
            .iter()
            .find_map(|k| o.get(*k).and_then(Value::as_str).map(|s| s.trim().to_string()))
            .or_else(|| {
                // Nhiều phương án cho cùng một câu: chỉ lấy phương án đầu, không ghép.
                ["alternatives", "hypotheses"].iter().find_map(|k| o.get(*k)?.get(0)).and_then(|x| chu_nghe(x, sau - 1))
            })
            .or_else(|| ["response", "result", "results", "data", "segments", "sentences"].iter().find_map(|k| chu_nghe(o.get(*k)?, sau - 1))),
        _ => None,
    }
}

/// Ảnh cuối cùng người dùng gửi, dạng `data:`.
fn anh_cuoi(than: &Value) -> Result<(Vec<u8>, &'static str), LoiApi> {
    let url = than["messages"]
        .as_array()
        .into_iter()
        .flatten()
        .rev()
        .filter(|m| m["role"] == "user")
        .filter_map(|m| m["content"].as_array())
        .flat_map(|k| k.iter().rev())
        .find_map(|k| k["image_url"]["url"].as_str().or_else(|| k["image_url"].as_str()))
        .ok_or_else(|| sai("Model này đọc ảnh: hãy gửi kèm một tấm ảnh.", "missing_image"))?;
    let b64 = url
        .strip_prefix("data:")
        .and_then(|s| s.split_once(";base64,"))
        .ok_or_else(|| sai("Hãy gửi ảnh ở dạng data:image/…;base64, không gửi đường dẫn.", "unsupported_image_url"))?;
    let du = B64.decode(b64.1.trim()).map_err(|_| sai("Ảnh gửi lên bị hỏng (base64 sai).", "invalid_image"))?;
    let kieu = kieu_anh(&du).ok_or_else(|| sai("Chỉ nhận ảnh JPEG, PNG, GIF hoặc WebP.", "invalid_image"))?;
    Ok((du, kieu))
}

fn tra_chat(model: &str, chu: &str, stream: bool) -> PhanHoiChat {
    let (ma, tao) = (format!("chatcmpl-{:032x}", rand::random::<u128>()), bay_gio() as u64);
    let model = format!("{ID}/{model}");
    let dung = json!({"prompt_tokens": 0, "completion_tokens": 0, "total_tokens": 0});
    if !stream {
        let v = json!({"id": ma, "object": "chat.completion", "created": tao, "model": model, "usage": dung,
            "choices": [{"index": 0, "message": {"role": "assistant", "content": chu}, "finish_reason": "stop"}]});
        return PhanHoiChat::Json(v.to_string().into_bytes());
    }
    let khuc = |d: Value, ly_do: Option<&str>| {
        let v = json!({"id": ma, "object": "chat.completion.chunk", "created": tao, "model": model, "choices": [{"index": 0, "delta": d, "finish_reason": ly_do}]});
        format!("data: {v}\n\n")
    };
    let ra = khuc(json!({"role": "assistant", "content": chu}), None) + &khuc(json!({}), Some("stop")) + "data: [DONE]\n\n";
    PhanHoiChat::Sse(vec![ra.into_bytes()])
}

impl ViettelAi {
    fn nghi_tt(&self) -> MutexGuard<'_, HashMap<(String, &'static str), f64>> {
        self.nghi.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Chỉ đổi lời hẹn của Model Hub khi có token hết nghỉ sớm hơn.
    fn hen_thu_lai(&self, viec: &'static str, mut loi: LoiApi) -> LoiApi {
        if loi.ma != 429 {
            return loi;
        }
        let now = bay_gio();
        let som = {
            let nghi = self.nghi_tt();
            self.token.iter()
                .filter_map(|t| nghi.get(&(t.clone(), viec)).copied())
                .reduce(f64::min)
        };
        let Some(som) = som else { return loi };
        let con = (som - now).ceil().max(1.0) as u64;
        for (ten, gia_tri) in &mut loi.tieu_de {
            if ten.eq_ignore_ascii_case("Retry-After") {
                if gia_tri.parse::<u64>().is_ok_and(|h| con < h) {
                    *gia_tri = con.to_string();
                    loi.thong_diep = format!("{TEN} hết hạn mức cho việc này; dùng lại sớm nhất sau {con} s.");
                }
                return loi;
            }
        }
        loi.voi_tieu_de("Retry-After", con.to_string())
    }

    /// Gọi gói Trải nghiệm bằng một token. `Err((mã, câu))`: câu đã che token.
    async fn goi(&self, duong: &str, token: &str, than: Than) -> Result<TraVe, (u16, String)> {
        let (client, goc) = ket_noi_ghim(&self.goc, TEN, self.cho_phep_loopback, self.het_gio, false).await.map_err(|e| (e.ma, e.thong_diep))?;
        let rb = client.post(format!("{goc}{duong}"));
        let rb = match than {
            Than::Json(v) => rb.json(&v),
            Than::Tep(f) => rb.multipart(f),
        };
        let r = rb.send().await.map_err(|e| if e.is_timeout() { (504, format!("{TEN} không trả lời kịp.")) } else { (502, format!("Không kết nối được {TEN}.")) })?;
        let ma = r.status().as_u16();
        let kieu = r.headers().get("content-type").and_then(|v| v.to_str().ok()).unwrap_or("").to_string();
        let than = doc_phan_hoi_co_tran(r, self.tran.0, self.tran.1, TEN).await.map_err(|e| (e.ma, e.thong_diep))?;
        let v = doc_json(&than);
        let hong = if ma >= 300 { Some(ma) } else { v.as_ref().and_then(ma_trong_than) };
        let Some(hong) = hong else { return Ok(TraVe { kieu, than }) };
        let cau = v
            .as_ref()
            .and_then(|v| ["vi_message", "message", "en_message"].iter().find_map(|k| v[*k].as_str().map(str::trim).filter(|s| !s.is_empty())))
            .map_or_else(|| format!("{TEN} trả HTTP {hong}."), |s| format!("{TEN}: {}", s.chars().take(300).collect::<String>().replace(token, "***")));
        Err((hong, cau))
    }

    /// Thử lần lượt các token chưa nghỉ cho việc này. Token bị từ chối (401/402) hay hết lượt thì nghỉ riêng việc đó; 403
    /// chưa phân loại được (có thể do lớp chặn mạng chứ không do token) chỉ nghỉ khi token khác trả lời được.
    /// `None`: không có token nào để thử.
    async fn goi_tung_token(&self, viec: &'static str, duong: &str, dung: impl Fn(&str) -> Than) -> Option<Result<TraVe, LoiApi>> {
        let mut cuoi = None;
        let mut nghi_403: Vec<(String, &'static str)> = Vec::new();
        // Lời của token 403 gần nhất: chỉ trả khi không có lỗi nào khác (429 hết lượt đáng trả hơn).
        let mut loi_403 = None;
        for t in &self.token {
            let khoa = (t.clone(), viec);
            if self.nghi_tt().get(&khoa).is_some_and(|h| *h > bay_gio()) {
                continue;
            }
            match self.goi(duong, t, dung(t)).await {
                Ok(r) => {
                    let sau = bay_gio() + NGHI_TOKEN;
                    for k in nghi_403 {
                        self.nghi_tt().insert(k, sau);
                    }
                    return Some(Ok(r));
                }
                Err((403, cau)) => {
                    tracing::warn!(module = ID, khoa = %nhan_khoa(t), viec, "gói Trải nghiệm trả 403, thử token kế trước khi kết luận");
                    nghi_403.push(khoa.clone());
                    loi_403 = Some(LoiApi::new(502, cau, Some("api_error"), Some("upstream_forbidden")));
                }
                Err((ma, cau)) => {
                    let nghi = match ma {
                        401 | 402 => NGHI_TOKEN,
                        429 => NGHI_DON_DAP,
                        _ => 0.0,
                    };
                    tracing::warn!(module = ID, khoa = %nhan_khoa(t), viec, ma, "gói Trải nghiệm từ chối");
                    if nghi > 0.0 {
                        self.nghi_tt().insert(khoa, bay_gio() + nghi);
                    }
                    cuoi = Some(match ma {
                        401 => LoiApi::new(502, cau, Some("api_error"), Some("upstream_key_rejected")),
                        402 | 429 => LoiApi::new(429, cau, Some("rate_limit_error"), Some("rate_limit_exceeded")),
                        m => LoiApi::new(m, cau, Some(if m < 500 { "invalid_request_error" } else { "api_error" }), Some("upstream_error")),
                    });
                }
            }
        }
        cuoi.or(loi_403).map(Err)
    }

    fn het_nguon(&self, viec: &str) -> LoiApi {
        if self.token.is_empty() {
            LoiApi::new(501, format!("{viec} cần token gói Trải nghiệm của {TEN}. Thêm ở trang Module."), Some("api_error"), Some("capability_not_supported"))
        } else {
            LoiApi::new(429, format!("Token gói Trải nghiệm của {TEN} đang nghỉ cho việc này vì bị từ chối hoặc hết lượt."), Some("rate_limit_error"), Some("rate_limit_exceeded"))
        }
    }

    async fn doc_ra_tieng(&self, than: &Value) -> Result<PhanHoiTho, LoiApi> {
        let chu = than["input"].as_str().map(str::trim).filter(|s| !s.is_empty()).ok_or_else(|| sai("Thiếu «input»: phần chữ cần đọc.", "missing_input"))?;
        let dang = match than["response_format"].as_str().unwrap_or("mp3") {
            "mp3" => Some((3, "audio/mpeg")),
            "wav" => Some((2, "audio/wav")),
            _ => None,
        };
        let mut loi = None;
        // Gói Trải nghiệm chỉ đọc tốc độ 0,8–1,2: ngoài khoảng (hoặc sai kiểu)
        // thì không lặng lẽ kẹp tốc độ, để Model Hub đọc đúng yêu cầu; không
        // có Model Hub thì báo rõ thay vì trả tiếng ở tốc độ khác.
        let toc = match than.get("speed") {
            None | Some(Value::Null) => Some(1.0),
            Some(v) => v.as_f64().filter(|t| (0.8..=1.2).contains(t)),
        };
        if dang.is_some() && toc.is_none() {
            loi = Some(sai(
                format!("Gói Trải nghiệm của {TEN} chỉ đọc tốc độ từ 0,8 đến 1,2; tốc độ này cần khoá Model Hub."),
                "unsupported_speed",
            ));
        }
        if let (Some((ma, kieu)), Some(toc)) = (dang, toc) {
            let khong_tra = || LoiApi::new(502, format!("{TEN} không trả âm thanh."), Some("api_error"), Some("upstream_error"));
            let doan = chia_doan(chu);
            let mut am = Vec::new();
            for d in &doan {
                let kq = self
                    .goi_tung_token("noi", "/tts/speech_synthesis", |t| {
                        Than::Json(json!({"text": d, "voice": giong(than), "speed": toc, "tts_return_option": ma, "token": t, "without_filter": false}))
                    })
                    .await;
                match kq {
                    // Chỉ nhận thân đúng dạng âm thanh đã yêu cầu; HTML/JSON trả HTTP 200 thì sang Model Hub.
                    Some(Ok(r)) if la_am_thanh(&r.than, ma) => am.push(r.than),
                    Some(Ok(_)) => loi = Some(khong_tra()),
                    Some(Err(e)) => loi = Some(e),
                    None => {}
                }
                // Hỏng giữa chừng thì cả bài sang Model Hub, không trả bài đọc thiếu đoạn.
                if am.len() < doan.len() && loi.is_some() {
                    break;
                }
            }
            if am.len() == doan.len() {
                let than = match am.len() {
                    1 => am.pop(),
                    _ if ma == 3 => Some(noi_mp3(&am)),
                    _ => noi_wav(&am),
                };
                match than {
                    Some(than) => return Ok(PhanHoiTho { ma: 200, kieu: kieu.into(), than, retry_after: None }),
                    None => loi = Some(khong_tra()),
                }
            }
        }
        if let Some(h) = &self.hub {
            let mut than = than.clone();
            than["voice"] = json!(giong(&than));
            let kq = h.goi_kha_nang("noi", &than).await;
            return if dang.is_some() { kq.map_err(|e| self.hen_thu_lai("noi", e)) } else { kq };
        }
        Err(match dang {
            None => sai(format!("Gói Trải nghiệm của {TEN} chỉ trả mp3 hoặc wav."), "unsupported_format"),
            Some(_) => self.hen_thu_lai("noi", loi.unwrap_or_else(|| self.het_nguon("Đọc ra tiếng"))),
        })
    }

    async fn nghe(&self, yc: &YeuCauTep) -> Result<PhanHoiTho, LoiApi> {
        let tep = yc.tep.iter().find(|t| t.ten_truong == "file").ok_or_else(|| sai("Thiếu tệp «file».", "missing_file"))?;
        // Gói Trải nghiệm chỉ trả đúng json/text; srt/vtt/verbose_json… phải sang Model Hub, không trả JSON thay thế.
        let dung_goi = matches!(yc.truong_dau("response_format"), None | Some("json") | Some("text"));
        let kq = if !dung_goi {
            None
        } else {
            self.goi_tung_token("nghe", "/asr/recognize", |t| {
                // Tên tệp khách gửi có thể chứa thông tin riêng; Viettel chỉ cần đuôi để đoán dạng.
                let duoi = tep.ten_tep.rsplit_once('.').map(|(_, d)| d).filter(|d| (1..=5).contains(&d.len()) && d.bytes().all(|b| b.is_ascii_alphanumeric())).unwrap_or("wav");
                Than::Tep(Form::new().text("token", t.to_string()).part("file", Part::bytes(tep.du_lieu.clone()).file_name(format!("am-thanh.{duoi}"))))
            })
            .await
        };
        let loi = match kq {
            Some(Ok(r)) => match doc_json(&r.than).and_then(|v| chu_nghe(&v, 6)) {
                Some(chu) => {
                    let (kieu, than) = match yc.truong_dau("response_format") {
                        Some("text") => ("text/plain; charset=utf-8", chu.into_bytes()),
                        _ => ("application/json", json!({"text": chu}).to_string().into_bytes()),
                    };
                    return Ok(PhanHoiTho { ma: 200, kieu: kieu.into(), than, retry_after: None });
                }
                None => Some(LoiApi::new(502, format!("{TEN} trả lời không có phần chữ."), Some("api_error"), Some("upstream_error"))),
            },
            Some(Err(e)) => Some(e),
            None => None,
        };
        let kq = match &self.hub {
            Some(h) => {
                let mut yc = yc.clone();
                if yc.truong_dau("language").is_none() {
                    yc.truong.push(("language".into(), "vi".into()));
                }
                h.goi_kha_nang_tep("nghe", &yc).await
            }
            None => Err(match loi {
                Some(e) => e,
                None if !dung_goi => sai(format!("Gói Trải nghiệm của {TEN} chỉ trả json hoặc text; định dạng này cần khoá Model Hub."), "unsupported_format"),
                None => self.het_nguon("Nghe ra chữ"),
            }),
        };
        // Định dạng gói Trải nghiệm không phục vụ được thì token của gói đang nghỉ không rút ngắn lời hẹn của Model Hub.
        if dung_goi { kq.map_err(|e| self.hen_thu_lai("nghe", e)) } else { kq }
    }

    async fn bien_so(&self, than: &Value) -> Result<String, LoiApi> {
        let (anh, kieu) = anh_cuoi(than)?;
        let duoi = kieu.rsplit('/').next().unwrap_or("jpeg");
        let r = self
            .goi_tung_token("bien_so", "/plate/detect_plate", |t| {
                let phan = Part::bytes(anh.clone()).file_name(format!("anh.{duoi}"));
                Than::Tep(Form::new().text("token", t.to_string()).part("file", phan.mime_str(kieu).unwrap_or_else(|_| Part::bytes(anh.clone()).file_name("anh.jpg"))))
            })
            .await
            .unwrap_or_else(|| Err(self.het_nguon("Nhận biển số")))
            .map_err(|e| self.hen_thu_lai("bien_so", e))?;
        let v = doc_json(&r.than).ok_or_else(|| LoiApi::new(502, format!("{TEN} trả lời không đọc được ({}).", r.kieu), Some("api_error"), Some("upstream_error")))?;
        let so = v["number"].as_str().map(str::trim).unwrap_or("");
        if so.is_empty() {
            return Ok("Không thấy biển số nào trong ảnh.".into());
        }
        let tin = v["confident"].as_f64().or_else(|| v["confident"].as_str().and_then(|s| s.trim().parse().ok()));
        Ok(match tin {
            Some(t) => format!("Biển số: {so}\nĐộ tin cậy: {t}"),
            None => format!("Biển số: {so}"),
        })
    }

    async fn giay_to(&self, loai: &str, than: &Value) -> Result<String, LoiApi> {
        let hub = self.hub.as_ref().ok_or_else(|| LoiApi::new(501, format!("Đọc giấy tờ cần khoá Model Hub của {TEN}. Thêm ở trang Module."), Some("api_error"), Some("capability_not_supported")))?;
        let (anh, kieu) = anh_cuoi(than)?;
        let r = hub
            .goi_kha_nang("tai_lieu", &json!({"model": loai, "document": {"type": "image_url", "image_url": format!("data:{kieu};base64,{}", B64.encode(&anh))}}))
            .await?;
        let v = doc_json(&r.than).unwrap_or(Value::Null);
        let trang: Vec<&str> = v["pages"].as_array().into_iter().flatten().filter_map(|t| t["markdown"].as_str().or_else(|| t.as_str())).collect();
        if trang.is_empty() {
            return Err(LoiApi::new(502, format!("{TEN} không trả nội dung giấy tờ."), Some("api_error"), Some("upstream_error")));
        }
        Ok(trang.join("\n\n"))
    }

    /// Model do w2a dựng từ ảnh; `None` là model trò chuyện thật của Model Hub.
    async fn doc_anh(&self, than: &Value) -> Option<Result<(String, String), LoiApi>> {
        let m = than["model"].as_str().unwrap_or("");
        let m = m.strip_prefix("viettel-ai/").unwrap_or(m);
        let kq = if m == M_BIEN_SO {
            self.bien_so(than).await
        } else if GIAY_TO.contains(&m) {
            self.giay_to(m, than).await
        } else {
            return None;
        };
        Some(kq.map(|chu| (m.to_string(), chu)))
    }

    fn can_hub(&self) -> Result<&Arc<ChuyenTiepOpenai>, LoiApi> {
        self.hub.as_ref().ok_or_else(|| LoiApi::new(501, format!("Việc này cần khoá Model Hub của {TEN}. Thêm ở trang Module."), Some("api_error"), Some("capability_not_supported")))
    }
}

impl NhaCungCapChat for ViettelAi {
    /// Model Hub là API chuẩn OpenAI: `response_format` đi qua bộ chuyển tiếp chung tới thẳng nguồn. Model đọc ảnh do w2a
    /// dựng (biển số, giấy tờ) trả chữ thường, không bảo đảm.
    fn bao_dam_response_format(&self, model: &str) -> bool {
        let m = model.strip_prefix("viettel-ai/").unwrap_or(model);
        m != M_BIEN_SO && !GIAY_TO.contains(&m)
    }

    fn cong_cu_goc(&self, model: &str) -> bool {
        let m = model.strip_prefix("viettel-ai/").unwrap_or(model);
        m != M_BIEN_SO && !GIAY_TO.contains(&m) && self.hub.as_ref().is_some_and(|h| h.cong_cu_goc(model))
    }

    fn id(&self) -> &str {
        ID
    }

    fn ten(&self) -> &str {
        TEN
    }

    fn tien_to(&self) -> &str {
        ID
    }

    fn cung_cap(&self) -> Vec<String> {
        let ds: &[&str] = if self.hub.is_some() { &["chat", "noi", "nghe", "nhung", "xep_hang"] } else { &["chat", "noi", "nghe"] };
        ds.iter().map(|s| (*s).to_string()).collect()
    }

    fn danh_sach_models(&self) -> Vec<ThongTinModel> {
        let mut ds = self.hub.as_ref().map(|h| h.danh_sach_models()).unwrap_or_default();
        for m in &mut ds {
            m.kha_nang = vec![kha_nang_model(&m.id).to_string()];
        }
        let bien = (!self.token.is_empty()).then_some(M_BIEN_SO);
        let giay = GIAY_TO.iter().copied().take(if self.hub.is_some() { GIAY_TO_HIEN } else { 0 });
        for id in [M_DOC, M_NGHE].into_iter().chain(bien).chain(giay) {
            if !ds.iter().any(|m| m.id == id) {
                ds.push(ThongTinModel { id: id.to_string(), nhan: None, kha_nang: vec![kha_nang_model(id).to_string()], muc: vec![] });
            }
        }
        ds
    }

    fn chat<'a>(&'a self, than: &'a Value, stream: bool) -> BoxFutureChat<'a> {
        Box::pin(async move {
            match self.doc_anh(than).await {
                Some(kq) => kq.map(|(m, chu)| tra_chat(&m, &chu, stream)),
                None => self.can_hub()?.chat(than, stream).await,
            }
        })
    }

    fn chat_luong<'a>(&'a self, than: &'a Value) -> BoxFutureLuong<'a> {
        Box::pin(async move {
            match self.doc_anh(than).await {
                Some(kq) => kq.map(|(m, chu)| KetQuaLuong::Dem(tra_chat(&m, &chu, true))),
                None => self.can_hub()?.chat_luong(than).await,
            }
        })
    }

    fn goi_kha_nang<'a>(&'a self, kha_nang: &'a str, than: &'a Value) -> BoxFutureTho<'a> {
        Box::pin(async move { if kha_nang == "noi" { self.doc_ra_tieng(than).await } else { self.can_hub()?.goi_kha_nang(kha_nang, than).await } })
    }

    fn goi_kha_nang_tep<'a>(&'a self, kha_nang: &'a str, yc: &'a YeuCauTep) -> BoxFutureTho<'a> {
        Box::pin(async move { if kha_nang == "nghe" { self.nghe(yc).await } else { self.can_hub()?.goi_kha_nang_tep(kha_nang, yc).await } })
    }

    fn trang_thai_suc_khoe(&self) -> Option<Value> {
        let mut v = self.hub.as_ref().and_then(|h| h.trang_thai_suc_khoe()).unwrap_or_else(|| json!({"khoa": []}));
        let now = bay_gio();
        let nghi = self.nghi_tt();
        if let Some(ds) = v["khoa"].as_array_mut() {
            ds.extend(self.token.iter().map(|t| {
                let den = nghi.iter().filter(|((k, _), h)| k == t && **h > now).map(|(_, h)| *h).fold(0.0, f64::max);
                json!({"khoa": nhan_khoa(t), "dang_nghi": den > now, "nghi_con_giay": (den - now).max(0.0).ceil() as i64, "ma_nghi": null})
            }));
        }
        Some(v)
    }
}

fn phan_loai(ma: u16, _tin: &str) -> Option<&'static str> {
    (ma == 402).then_some("het_han_muc")
}

fn dung(cau_hinh: &CauHinh, v: &Map<String, Value>) -> Result<Arc<ViettelAi>, String> {
    let ds = |k: &str| ds_khoa(v.get(k).unwrap_or(&Value::Null));
    let (khoa, token) = (ds("api_keys"), ds("token_trai_nghiem"));
    if khoa.is_empty() && token.is_empty() {
        return Err("Nhập ít nhất một thứ: khoá API Model Hub hoặc token gói Trải nghiệm.".into());
    }
    let goc = v.get("goc_thu").and_then(Value::as_str).filter(|_| cau_hinh.cho_phep_loopback).unwrap_or(GOC).trim_end_matches('/').to_string();
    let het_gio = Duration::from_secs(cau_hinh.phan_hoi_toi_da_giay);
    let tran = (cau_hinh.phan_hoi_toi_da_bytes(), cau_hinh.phan_hoi_toi_da_mb);
    let hub = (!khoa.is_empty()).then(|| {
        ChuyenTiepOpenai::khoi_tao(CauHinhChuyenTiep {
            id: ID.into(),
            ten: TEN.into(),
            tien_to: ID.into(),
            base_url: format!("{goc}{DUONG_HUB}"),
            khoa,
            cho_phep_loopback: cau_hinh.cho_phep_loopback,
            timeout_doc: het_gio,
            toi_da_bytes: tran.0,
            toi_da_mb: tran.1,
            phan_loai,
            header_them: Vec::new(),
            kha_nang: vec!["noi", "nghe", "nhung", "xep_hang", "tai_lieu"],
            doi_id_model: str::to_string,
            goi_y_chan_vung: None,
            video: None,
            nhan_model: None,
        })
    });
    Ok(Arc::new(ViettelAi { hub, token, goc, cho_phep_loopback: cau_hinh.cho_phep_loopback, het_gio, tran, nghi: Mutex::default() }))
}

pub fn tu_dia(cau_hinh: &CauHinh, v: &Map<String, Value>) -> Result<Arc<dyn NhaCungCapChat>, String> {
    Ok(dung(cau_hinh, v)?)
}

/// Kiểm lúc cài: khoá Model Hub bằng `GET /models` (không tốn gì), token Trải nghiệm bằng một câu đọc rất ngắn vì gói này không có
/// đường kiểm riêng. Khoá mới không chạy thì bỏ; khoá đã lưu thì giữ, có thể nó chỉ đang hết lượt.
pub async fn kiem(cau_hinh: &CauHinh, cu: &Map<String, Value>, moi: &Map<String, Value>) -> KetQuaKiem {
    let mut tung_khoa = Vec::new();
    let kq = async {
        let m = dung(cau_hinh, moi)?;
        let (mut ghep, mut co) = (Map::new(), false);
        for truong in ["api_keys", "token_trai_nghiem"] {
            let da_co = ds_khoa(cu.get(truong).unwrap_or(&Value::Null));
            let mut giu = Vec::new();
            for k in ds_khoa(moi.get(truong).unwrap_or(&Value::Null)) {
                let kq = match (&m.hub, truong) {
                    (Some(h), "api_keys") => h.kiem_khoa(&k).await,
                    _ => {
                        let luc = Instant::now();
                        let than = Than::Json(json!({"text": "xin chào", "voice": GIONG_MAC_DINH, "speed": 1.0, "tts_return_option": 3, "token": k, "without_filter": false}));
                        // HTTP 200 mà thân không phải MP3 (rỗng, HTML, JSON lỗi thiếu code) thì token chưa dùng được.
                        let loi = match m.goi("/tts/speech_synthesis", &k, than).await {
                            Ok(r) if la_am_thanh(&r.than, 3) => None,
                            Ok(_) => Some(format!("{TEN} không trả âm thanh.")),
                            Err(e) => Some(e.1),
                        };
                        json!({"khoa": nhan_khoa(&k), "ok": loi.is_none(), "do_tre_ms": luc.elapsed().as_millis() as u64, "loi": loi})
                    }
                };
                let ok = kq["ok"] == true;
                co |= ok;
                if ok || da_co.contains(&k) {
                    giu.push(k);
                }
                tung_khoa.push(kq);
            }
            ghep.insert(truong.to_string(), json!(giu));
        }
        if !co {
            return Err(format!("Không khoá hay token {TEN} nào gọi được. Xem lý do ở từng dòng."));
        }
        let mut du = moi.clone();
        du.extend(ghep.clone());
        Ok((tu_dia(cau_hinh, &du)?, ghep))
    }
    .await;
    KetQuaKiem { tung_khoa, kq }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn token_het_nghi_trong_luc_cho_hub() {
        let m = ViettelAi {
            hub: None,
            token: vec!["token-gia".into()],
            goc: String::new(),
            cho_phep_loopback: false,
            het_gio: Duration::from_secs(5),
            tran: (1024, 1.0),
            nghi: Mutex::default(),
        };
        m.nghi_tt().insert(("token-gia".into(), "noi"), bay_gio() - 2.0);
        let loi = LoiApi::new(429, "Hết lượt ở Hub", Some("rate_limit_error"), Some("rate_limit_exceeded"))
            .voi_tieu_de("Retry-After", "600".to_string());
        let loi = m.hen_thu_lai("noi", loi);
        let giay = loi.tieu_de.iter().find(|(ten, _)| ten.eq_ignore_ascii_case("Retry-After"))
            .expect("có Retry-After").1.parse::<u64>().expect("số giây");
        assert_eq!(giay, 1, "token đã dùng lại được");
        assert!(loi.thong_diep.contains(&format!("sau {giay} s")));
    }

    #[test]
    fn chu_nghe_lay_dung_cho() {
        for (v, ra) in [
            (json!({"code": 200, "response": {"result": "xin chào"}}), Some("xin chào")),
            (json!({"response": {"results": [{"text": "một"}, {"text": "hai"}]}}), Some("một hai")),
            (json!({"result": {"hypotheses": [{"transcript": "đúng"}, {"transcript": "sai"}]}}), Some("đúng")),
            (json!({"response": []}), Some("")),
            (json!({"code": 200, "message": "SUCCESS"}), None),
        ] {
            assert_eq!(chu_nghe(&v, 6).as_deref(), ra, "{v}");
        }
    }

    #[test]
    fn chia_doan_dung_cho_khong_mat_chu() {
        let cau = "Hôm nay trời đẹp, cả nhà đi chơi. ";
        let dai = cau.repeat(60);
        let ds = chia_doan(&dai);
        assert!(ds.len() > 3 && ds.iter().all(|d| d.chars().count() <= DOC_TOI_DA && d.ends_with('.')), "{ds:?}");
        assert_eq!(ds.join(" "), dai.trim());
        let lien = "a".repeat(1200);
        assert_eq!(chia_doan(&lien).concat(), lien);
        assert_eq!(chia_doan("ngắn"), ["ngắn"]);
    }

    #[test]
    fn noi_am_thanh() {
        let mot = |du: &[u8]| [&b"RIFF\0\0\0\0WAVEfmt \x02\0\0\0ab"[..], b"LIST\x01\0\0\0x\0", b"data", &u32::try_from(du.len()).expect("ngắn").to_le_bytes(), du].concat();
        let ra = noi_wav(&[mot(b"1234"), mot(b"56")]).expect("nối được");
        assert_eq!(tach_wav(&ra), Some((&b"ab"[..], &b"123456"[..])));
        assert_eq!(ra.len(), 8 + u32::from_le_bytes(ra[4..8].try_into().expect("4 byte")) as usize);
        assert!(noi_wav(&[mot(b"1"), b"hong".to_vec()]).is_none());
        let duoi = [b"TAG", &[0_u8; 125][..]].concat();
        let ds = [[b"ID3\x04\0\0\0\0\0\x01", &b"tA"[..], &duoi].concat(), [b"ID3\x04\0\0\0\0\0\x01", &b"tB"[..], &duoi].concat()];
        assert_eq!(noi_mp3(&ds), [b"ID3\x04\0\0\0\0\0\x01", &b"tA"[..], b"B", &duoi].concat());
    }

    #[test]
    fn chi_nhan_than_dung_dang_am_thanh() {
        // Khung MPEG 2.5 Layer III, 8 kbps, 8000 Hz: dài đúng 72 byte.
        let khung = [b"\xff\xe3\x18\0".as_slice(), &[0_u8; 68]].concat();
        assert!(la_am_thanh(&khung, 3));
        assert!(la_am_thanh(&[b"ID3\x04\0\0\0\0\0\0".as_slice(), &khung].concat(), 3));
        // Thẻ ID3 đơn độc, khung thiếu dữ liệu, Layer II và ID3 khai quá thân đều không phải MP3.
        assert!(!la_am_thanh(b"ID3\x04\0\0\0\0\0\0tieng", 3));
        assert!(!la_am_thanh(&khung[..40], 3));
        assert!(!la_am_thanh(&[b"\xff\xfd\x90\0".as_slice(), &[0_u8; 200]].concat(), 3));
        assert!(!la_am_thanh(&[b"ID3\x04\0\0\0\0\0\x7f".as_slice(), &khung].concat(), 3));
        assert!(!la_am_thanh(b"<html>bao tri</html>", 3));
        assert!(!la_am_thanh(b"", 3));
        assert!(!la_am_thanh(br#"{"message":"loi"}"#, 3));
        assert!(!la_am_thanh(&khung, 2));
        let wav = [&b"RIFF\0\0\0\0WAVEfmt \x02\0\0\0ab"[..], b"data\x02\0\0\0xy"].concat();
        assert!(la_am_thanh(&wav, 2));
        assert!(!la_am_thanh(b"<html>bao tri</html>", 2));
    }

    #[test]
    fn giong_la_thi_ve_mac_dinh() {
        assert_eq!(giong(&json!({"voice": "alloy"})), GIONG_MAC_DINH);
        assert_eq!(giong(&json!({})), GIONG_MAC_DINH);
        assert_eq!(giong(&json!({"voice": "hue-maingoc"})), "hue-maingoc");
    }
}
