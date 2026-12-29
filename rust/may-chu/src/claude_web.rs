//! Module `claude-web`: trò chuyện bằng tài khoản claude.ai của người dùng.
//!
//! Phiên lấy từ kết quả đăng nhập tự động (`phien_dang_nhap_tu_dong` trong `bi_mat/claude-web.json`) hoặc cookie quản trị
//! đã khai (`cookies`). Đăng nhập xong là dùng được ngay: lõi gọi [`NhaCungCapChat::nap_phien`].
//!
//! Mỗi lượt tạo một hội thoại TẠM (`is_temporary`) nên không để lại gì trong lịch sử chat của người dùng.
//! Hội thoại tạm cũng là thứ chặn nhớ chéo: tài khoản dùng chung cho mọi người gọi API, nên claude.ai không được đưa câu của
//! người này sang người khác. Đo 25/12/2026 trên 3034 (mã bịa «cam-7N-xyz» ở lượt 1, hỏi lại ở hội thoại mới tinh): 0/3 lần
//! trả lại mã; hỏi thẳng có trí nhớ riêng của tài khoản trong ngữ cảnh không: 0/3 lần. Khác chatgpt-web (phải tắt công tắc bộ
//! nhớ của tài khoản): ở đây giữ `is_temporary` là đủ, bỏ nó thì phải đo lại.
//! claude.ai không có đường liệt kê model cho phiên web: chỉ công bố `clw/auto` và các tên model claude.ai đã tự báo khi
//! trả lời; tên khác sau `clw/` được gửi nguyên văn.
//!
//! Kết nối đi HTTP/1.1. Đo 23/12/2026: cùng máy, HTTP/2 bị Cloudflare chặn còn HTTP/1.1 thì không; bật `http2` cho reqwest
//! phải đo lại chỗ này.

use std::collections::BTreeSet;
use std::sync::{Arc, Mutex, MutexGuard, Weak};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use base64::Engine as _;
use reqwest::Method;
use serde_json::{Map, Value, json};

use crate::be_tai_khoan::{Be, LyDo, NghiViec};
use crate::cau_hinh::CauHinh;
use crate::chuyen_tiep_openai::ket_noi_ghim;
use crate::crypto::BoGiaiMaKhoa;
use crate::doc_sse::DocSse;
use crate::kho;
use crate::loi::LoiApi;
use crate::nha_cung_cap::{
    BoxFutureChat, BoxFutureLuong, KetQuaLuong, NhaCungCapChat, PhanHoiChat, SoNhaCungCap, ThongTinModel,
    danh_ma_cookie, ds_cookie,
};
use crate::tuyen::{chuan_hoa_loi_thuong_nguon, doc_phan_hoi_co_tran};

const ID: &str = "claude-web";
const TEN: &str = "Claude web";
const TIEN_TO: &str = "clw";
const GOC: &str = "https://claude.ai";
const UA: &str = concat!("web2api/", env!("CARGO_PKG_VERSION"));
const TRAN_NHO: usize = 4 * 1024 * 1024;
/// Hỏi lại danh sách model sau chừng này; hỏi hỏng thì thử lại sớm hơn.
const DEM_MODELS_GIAY: u64 = 3600;
const HOI_LAI_MODELS_GIAY: u64 = 60;

fn bay_gio() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

fn loi_400(tin: &str) -> LoiApi {
    LoiApi::new(400, format!("{TEN}: {tin}"), Some("invalid_request_error"), Some("invalid_request"))
}

fn loi_502(tin: &str, code: &str) -> LoiApi {
    LoiApi::new(502, format!("{TEN}: {tin}"), Some("api_error"), Some(code))
}

// ── Yêu cầu ──

struct Anh {
    kieu: String,
    du_lieu: Vec<u8>,
}

struct YeuCau {
    model: Option<String>,
    loi_nhan: String,
    anh: Vec<Anh>,
    tim_web: bool,
}

fn doc_anh(url: &str) -> Result<Anh, LoiApi> {
    let sai = || loi_400("ảnh phải ở dạng «data:image/…;base64,…»");
    let (dau, b64) = url.strip_prefix("data:").and_then(|s| s.split_once(',')).ok_or_else(sai)?;
    let kieu = dau.strip_suffix(";base64").filter(|k| k.starts_with("image/")).ok_or_else(sai)?;
    let du_lieu = base64::engine::general_purpose::STANDARD.decode(b64).map_err(|_| sai())?;
    Ok(Anh { kieu: kieu.to_string(), du_lieu })
}

/// Cả cuộc trò chuyện gộp thành một lời nhắn, vì mỗi lượt là một hội thoại mới.
fn doc_yeu_cau(than: &Value) -> Result<YeuCau, LoiApi> {
    if than["tools"].as_array().is_some_and(|a| !a.is_empty()) {
        return Err(LoiApi::new(
            501,
            format!("{TEN} chưa gọi được công cụ («tools»)."),
            Some("api_error"),
            Some("capability_not_supported"),
        ));
    }
    let tin = than["messages"].as_array().filter(|a| !a.is_empty()).ok_or_else(|| loi_400("thiếu «messages»"))?;
    let mut anh = Vec::new();
    let mut doan: Vec<(&str, String)> = Vec::new();
    // Một ảnh duy nhất ở cuối lời nhắn không cần đánh số.
    let nhieu_anh = tin.iter().filter_map(|t| t["content"].as_array()).flatten()
        .filter(|p| p["type"] == "image_url").nth(1).is_some();
    for (i, t) in tin.iter().enumerate() {
        let vai = match t["role"].as_str() {
            Some("system" | "developer") => "System",
            Some("user") => "Human",
            Some("assistant") => "Assistant",
            _ => return Err(loi_400("«role» phải là system, developer, user hoặc assistant")),
        };
        let chu = match &t["content"] {
            Value::Null => String::new(),
            Value::String(s) => s.clone(),
            Value::Array(ds) => {
                let mut ra = Vec::new();
                for (j, p) in ds.iter().enumerate() {
                    match (p["type"].as_str(), p["text"].as_str(), p["image_url"]["url"].as_str()) {
                        (Some("text"), Some(c), _) => ra.push(c.to_string()),
                        (Some("image_url"), _, Some(u)) => {
                            anh.push(doc_anh(u)?);
                            if nhieu_anh || i + 1 < tin.len() || j + 1 < ds.len() {
                                ra.push(format!("[Ảnh {}]", anh.len()));
                            }
                        }
                        _ => return Err(loi_400("nội dung chỉ nhận phần «text» và «image_url»")),
                    }
                }
                ra.join("\n")
            }
            _ => return Err(loi_400("«content» phải là chuỗi hoặc danh sách")),
        };
        if !chu.trim().is_empty() {
            doan.push((vai, chu));
        }
    }
    let loi_nhan = match doan.as_slice() {
        [] if anh.is_empty() => return Err(loi_400("«messages» không có nội dung")),
        [] => String::new(),
        [("Human", chu)] => chu.clone(),
        ds => ds.iter().map(|(v, c)| format!("{v}: {c}")).collect::<Vec<_>>().join("\n\n"),
    };
    let model = than["model"].as_str().unwrap_or("");
    let model = model.strip_prefix(TIEN_TO).and_then(|m| m.strip_prefix('/')).unwrap_or(model);
    Ok(YeuCau { model: (!matches!(model, "" | "auto")).then(|| model.to_string()), loi_nhan, anh, tim_web: than["web_search_options"].is_object() })
}

// ── Câu trả lời ──

/// Đổi sự kiện claude.ai thành khúc chat. Bản không stream lấy kết quả từ chính trạng thái này.
struct Dich {
    id: String,
    luc: u64,
    model: String,
    /// Tên model claude.ai tự báo.
    model_that: Option<String>,
    chu: String,
    /// Trang Claude dẫn khi có tìm web, theo dạng `annotations` của OpenAI.
    nguon: Vec<Value>,
    ly_do_dung: Option<String>,
    ket: Option<&'static str>,
    /// Đã có nội dung: từ đây không đổi tài khoản nữa.
    bat_dau: bool,
}

impl Dich {
    fn moi(model: &str) -> Self {
        Self {
            id: format!("chatcmpl-{:032x}", rand::random::<u128>()),
            luc: bay_gio(),
            model: model.to_string(),
            model_that: None,
            chu: String::new(),
            nguon: Vec::new(),
            ly_do_dung: None,
            ket: None,
            bat_dau: false,
        }
    }

    fn khuc(&self, delta: &Value, ra: &mut Vec<u8>) {
        let k = json!({
            "id": self.id, "object": "chat.completion.chunk", "created": self.luc, "model": self.model,
            "choices": [{"index": 0, "delta": delta, "finish_reason": self.ket}]
        });
        ra.extend_from_slice(format!("data: {k}\n\n").as_bytes());
    }

    /// `Err` = sự kiện lỗi của claude.ai (thân `error`).
    fn nap(&mut self, sk: &Value, ra: &mut Vec<u8>) -> Result<(), Value> {
        let mut het = false;
        let mut chu = "";
        match sk["type"].as_str().unwrap_or("") {
            "error" => return Err(sk["error"].clone()),
            "message_start" => self.model_that = sk["message"]["model"].as_str().map(str::to_string),
            "content_block_delta" if sk["delta"]["type"] == "citation_start_delta" => {
                let c = &sk["delta"]["citation"];
                if let Some(url) = c["url"].as_str() {
                    let tu = self.chu.chars().count();
                    self.nguon.push(json!({"type": "url_citation", "url_citation": {
                        "url": url, "title": c["title"].as_str().unwrap_or(""), "start_index": tu, "end_index": tu}}));
                }
            }
            "content_block_delta" if sk["delta"]["type"] == "citation_end_delta" => {
                if let Some(n) = self.nguon.last_mut() {
                    n["url_citation"]["end_index"] = json!(self.chu.chars().count());
                }
            }
            "content_block_delta" => {
                chu = sk["delta"]["text"].as_str().unwrap_or("");
            }
            "message_delta" => self.ly_do_dung = sk["delta"]["stop_reason"].as_str().map(str::to_string),
            "message_stop" => het = true,
            // Dạng cũ: chữ và lý do dừng nằm ngay trong sự kiện.
            "completion" => {
                chu = sk["completion"].as_str().unwrap_or("");
                self.ly_do_dung = sk["stop_reason"].as_str().map(str::to_string);
                het = self.ly_do_dung.is_some();
            }
            _ => {}
        }
        if !chu.is_empty() {
            self.bat_dau = true;
            let mut d = json!({"content": chu});
            if self.chu.is_empty() {
                d["role"] = json!("assistant");
            }
            self.khuc(&d, ra);
            self.chu.push_str(chu);
        }
        if het {
            self.bat_dau = true;
            self.ket = Some(match self.ly_do_dung.as_deref() {
                Some("max_tokens") => "length",
                Some("refusal") => "content_filter",
                _ => "stop",
            });
            self.khuc(&if self.nguon.is_empty() { json!({}) } else { json!({"annotations": self.nguon}) }, ra);
            ra.extend_from_slice(b"data: [DONE]\n\n");
        }
        Ok(())
    }

    fn tron(&self) -> Value {
        let mut tin = json!({"role": "assistant", "content": self.chu});
        if !self.nguon.is_empty() {
            tin["annotations"] = json!(self.nguon);
        }
        json!({
            "id": self.id, "object": "chat.completion", "created": self.luc, "model": self.model,
            "choices": [{"index": 0, "message": tin, "finish_reason": self.ket}],
            // claude.ai không báo số token.
            "usage": null
        })
    }
}

struct DangMo {
    doc: DocSse,
    dich: Dich,
    ra: Vec<u8>,
}

impl DangMo {
    async fn them(&mut self) -> Result<(), Value> {
        let dut = |s: &str| json!({"type": "stream_interrupted", "message": s});
        let ds = self.doc.ke().await.map_err(dut)?.ok_or_else(|| dut("luồng dừng giữa chừng"))?;
        for sk in &ds {
            self.dich.nap(sk, &mut self.ra)?;
            if self.dich.ket.is_some() {
                break;
            }
        }
        Ok(())
    }
}

/// Lỗi báo trong luồng → (mã HTTP, mã có cấu trúc, thông điệp).
fn doc_loi_luong(e: &Value) -> (u16, String, String) {
    let code = e["type"].as_str().unwrap_or("upstream_error").to_string();
    let ma = if code == "rate_limit_error" { 429 } else { 502 };
    let tin = e["message"].as_str().unwrap_or("claude.ai báo lỗi, không kèm lý do");
    (ma, code, format!("{TEN}: {tin}"))
}

// ── Tài khoản ──

struct TaiKhoan {
    /// Email, hoặc `cookie-<n>` khi là cookie quản trị khai.
    ma: String,
    cookie: String,
    to_chuc: Option<String>,
    /// Model claude.ai cho tài khoản này chọn: mã và tên hiện.
    models: Vec<(String, String)>,
}

#[derive(Default)]
struct TrangThai {
    ds: Vec<TaiKhoan>,
    be: Be,
    model_da_thay: BTreeSet<String>,
    /// Tới lúc này thì danh sách model đã cũ.
    hoi_models_luc: u64,
    dang_hoi_models: bool,
}

/// Model chọn được ở ô chat, theo đúng thứ tự claude.ai hiện. Mục bị khoá theo gói (`disabled`) thì bỏ.
fn doc_models(v: &Value) -> Vec<(String, String)> {
    v["model_selector_config"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|n| n["id"] == "chat")
        .flat_map(|n| n["models"].as_array().into_iter().flatten())
        .filter(|m| m["disabled"] != true)
        .filter_map(|m| {
            let id = m["id"].as_str().filter(|s| !s.is_empty())?;
            Some((id.to_owned(), m["name"].as_str().filter(|s| !s.is_empty()).unwrap_or(id).to_owned()))
        })
        .collect()
}

/// Claude chỉ cần `sessionKey`; phần còn lại của chuỗi dán vào không gửi đi.
fn cookie_day_du(s: &str) -> String {
    match s.split(';').map(str::trim).find(|p| p.starts_with("sessionKey=")) {
        Some(k) => k.to_string(),
        None if s.contains('=') => s.to_string(),
        None => format!("sessionKey={s}"),
    }
}

fn cookie_tay(ds: &[String]) -> Vec<(String, String)> {
    danh_ma_cookie(ds).into_iter().map(|(m, c)| (m, cookie_day_du(&c))).collect()
}

/// Các phiên đăng nhập tự động, tài khoản đăng nhập trước đứng trước.
fn ds_phien(phien: &Map<String, Value>) -> Vec<(String, String)> {
    let mut ds: Vec<_> = phien
        .iter()
        .filter_map(|(email, p)| {
            let khoa = p["du_lieu"]["session_key"].as_str().filter(|s| !s.is_empty())?;
            let luc = p["luc_dau"].as_u64().or_else(|| p["luc"].as_u64()).unwrap_or(0);
            Some((luc, email.clone(), cookie_day_du(khoa)))
        })
        .collect();
    ds.sort();
    ds.into_iter().map(|(_, e, c)| (e, c)).collect()
}

pub struct ClaudeWeb {
    cau_hinh: CauHinh,
    da_cai: bool,
    goc: String,
    /// Cookie quản trị dán tay.
    khai_tay: Mutex<Vec<(String, String)>>,
    tt: Mutex<TrangThai>,
    tu_than: Weak<ClaudeWeb>,
}

pub fn dang_ky(cau_hinh: &CauHinh, bo_giai_ma: &dyn BoGiaiMaKhoa, so: &SoNhaCungCap) {
    let bi_mat = match kho::doc_bi_mat_module_json(cau_hinh, ID, bo_giai_ma) {
        Ok(v) => v.unwrap_or(Value::Null),
        Err(e) => {
            tracing::warn!(module = ID, loi = %e, "không đọc được kho phiên, module không chạy");
            return;
        }
    };
    let goc = kho::doc_cau_hinh_cong_khai_module(&cau_hinh.data_dir, ID)
        .and_then(|c| c["base_url"].as_str().map(|s| s.trim().trim_end_matches('/').to_string()))
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| GOC.to_string());
    // Phiên chỉ được gửi tới claude.ai; địa chỉ khác chỉ dành cho kiểm thử trên chính máy này.
    let noi_bo = reqwest::Url::parse(&goc).is_ok_and(|u| u.host_str() == Some("127.0.0.1"));
    if goc != GOC && !(noi_bo && cau_hinh.cho_phep_loopback) {
        tracing::warn!(module = ID, "«base_url» chỉ dùng được khi kiểm thử với 127.0.0.1, module không chạy");
        return;
    }
    let khai_tay = Mutex::new(cookie_tay(&ds_cookie(bi_mat.get("cookies"))));
    let cw = Arc::new_cyclic(|tu_than| ClaudeWeb {
        cau_hinh: cau_hinh.clone(),
        da_cai: kho::co_cau_hinh_module(&cau_hinh.data_dir, ID),
        goc,
        khai_tay,
        tt: Mutex::default(),
        tu_than: tu_than.clone(),
    });
    cw.nap_phien(bi_mat["phien_dang_nhap_tu_dong"].as_object().unwrap_or(&Map::new()));
    so.dang_ky(cw);
}

/// Lỗi một lần gọi đối với vòng chọn tài khoản.
enum Tiep {
    TamDung,
    TaiKhoanKe,
    /// 403 không kèm mã cấu trúc: có thể do lớp chặn mạng/vùng chứ không do tài khoản. Đổi tài khoản kế nhưng CHƯA đánh dấu
    /// ai; chỉ ghi sổ khi một tài khoản sau trả lời được (xem `ghi_so_403`).
    Chan403,
    /// Lỗi phía claude.ai hoặc mạng: thử thêm đúng một tài khoản, không đổ lỗi cho tài khoản nào.
    MayChu,
    Dung,
}

impl ClaudeWeb {
    fn khoa_tt(&self) -> MutexGuard<'_, TrangThai> {
        self.tt.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Khoá này luôn lấy TRƯỚC `khoa_tt`.
    fn khoa_khai_tay(&self) -> MutexGuard<'_, Vec<(String, String)>> {
        self.khai_tay.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Thay toàn bộ tài khoản; tài khoản giữ nguyên cookie thì giữ nguyên trạng thái.
    fn dat_tai_khoan(&self, moi: Vec<(String, String)>) {
        let mut tt = self.khoa_tt();
        let bo: Vec<String> =
            tt.ds.iter().filter(|t| !moi.iter().any(|(m, _)| *m == t.ma)).map(|t| t.ma.clone()).collect();
        for ma in bo {
            tt.be.go(&ma);
            tt.ds.retain(|t| t.ma != ma);
        }
        for (ma, cookie) in moi {
            if let Some(t) = tt.ds.iter_mut().find(|t| t.ma == ma) {
                if t.cookie != cookie {
                    *t = TaiKhoan { ma: ma.clone(), cookie, to_chuc: None, models: Vec::new() };
                    tt.hoi_models_luc = 0;
                    tt.be.xu_ly_xong(&ma);
                }
            } else if tt.be.them_email(&ma).is_ok() {
                tt.ds.push(TaiKhoan { ma, cookie, to_chuc: None, models: Vec::new() });
                tt.hoi_models_luc = 0;
            } else {
                tracing::warn!(module = ID, "đã đủ tài khoản, phiên này không được dùng");
            }
        }
    }

    fn bao_loi(&self, tk: &str, ly_do: LyDo, hoi_sau: Option<u64>) {
        tracing::warn!(module = ID, ly_do = ly_do.thong_diep(), "tài khoản lỗi");
        self.khoa_tt().be.bao_loi(tk, ly_do, "chat", hoi_sau, bay_gio());
    }

    /// Phân loại theo mã HTTP và mã có cấu trúc, báo cho bể tài khoản.
    fn xu_ly_loi(&self, tk: &str, ma: u16, dau: &reqwest::header::HeaderMap, raw: &[u8], cookie: &str) -> (LoiApi, Tiep) {
        let doc = |k: &str| dau.get(k).and_then(|v| v.to_str().ok()).map(str::trim);
        if doc("cf-mitigated").is_some() {
            let l = loi_502("Cloudflare chặn máy chủ này, không phải lỗi tài khoản", "upstream_blocked");
            return (l, Tiep::Dung);
        }
        let khoa = cookie.strip_prefix("sessionKey=").unwrap_or(cookie).to_string();
        let mut loi = chuan_hoa_loi_thuong_nguon(ma, raw, TEN, &[cookie.to_string(), khoa]);
        let e = serde_json::from_slice::<Value>(raw).map_or(Value::Null, |v| v["error"].clone());
        match ma {
            401 => self.bao_loi(tk, LyDo::CanDangNhapLai, None),
            403 if e["details"]["error_code"] == "account_session_invalid" => self.bao_loi(tk, LyDo::CanDangNhapLai, None),
            // Không có mã cấu trúc: chưa biết lỗi của tài khoản hay của đường mạng, nên chưa đánh dấu (xem `mo`).
            403 => return (loi, Tiep::Chan403),
            429 => {
                // «message» là chuỗi JSON có «resetsAt» (giây epoch) khi hết hạn mức.
                let trong = e["message"].as_str().and_then(|s| serde_json::from_str::<Value>(s).ok());
                let het = trong.as_ref().unwrap_or(&e["message"])["resetsAt"].as_u64();
                let hoi = het
                    .map(|m| m.saturating_sub(bay_gio()))
                    .or_else(|| doc("retry-after").and_then(|s| s.parse().ok()));
                if let Some(h) = hoi {
                    loi.tieu_de.push(("Retry-After".into(), h.max(1).to_string()));
                }
                if tk.is_empty() {
                    return (loi, Tiep::MayChu);
                }
                self.bao_loi(tk, if het.is_some() { LyDo::HetHanMuc } else { LyDo::QuaTai }, hoi);
            }
            500..=599 => return (loi, Tiep::MayChu),
            _ => return (loi, Tiep::Dung),
        }
        // 401/403 của claude.ai không phải lỗi quyền của khách w2a.
        if matches!(ma, 401 | 403) {
            loi = self.loi_het_tai_khoan();
        }
        (loi, Tiep::TaiKhoanKe)
    }

    /// Một tài khoản sau đã trả lời được trong khi các tài khoản trước nhận 403 không mã: lúc này mới biết lỗi nằm ở chính
    /// các tài khoản đó, ghi nghỉ có hạn như mọi lỗi lạ (cùng luật `chuyen_tiep_openai::chat_mo`).
    fn ghi_so_403(&self, cac: &[String]) {
        for tk in cac {
            // Lượt khác vừa ghi lý do rõ hơn (hết lượt kèm giờ hồi) thì giữ lời đó.
            let da_ghi = !self.khoa_tt().be.nghi(tk, bay_gio()).is_empty();
            if !da_ghi {
                self.bao_loi(tk, LyDo::KhongRo, None);
            }
        }
    }

    fn cookie_duoc_dung(&self, tk: &str) -> Option<String> {
        let tt = self.khoa_tt();
        if tt.be.dang_tam_dung(tk) {
            return None;
        }
        tt.ds.iter().find(|t| t.ma == tk).map(|t| t.cookie.clone())
    }

    fn loi_het_tai_khoan(&self) -> LoiApi {
        let mut tt = self.khoa_tt();
        if tt.be.tat_ca_tam_dung() {
            return LoiApi::new(503, format!("Mọi tài khoản {TEN} đang tạm dừng."), Some("api_error"), Some("accounts_paused"));
        }
        let ds = tt.be.trang_thai("chat", bay_gio());
        let ly_do: Vec<String> =
            ds.iter().filter_map(|s| Some(format!("tài khoản {}: {}", s.thu_tu, s.ly_do?.thong_diep()))).collect();
        let tin = if ds.is_empty() {
            format!("{TEN} chưa có tài khoản nào.")
        } else {
            format!("Không còn tài khoản {TEN} dùng được ({}).", ly_do.join(" ; "))
        };
        LoiApi::new(503, tin, Some("api_error"), Some("no_account_available"))
    }

    /// Gửi một yêu cầu; `Ok` khi claude.ai trả 2xx.
    async fn gui(&self, tk: &str, rb: reqwest::RequestBuilder, cookie: &str) -> Result<reqwest::Response, (LoiApi, Tiep)> {
        if !tk.is_empty() && self.khoa_tt().be.dang_tam_dung(tk) {
            return Err((self.loi_het_tai_khoan(), Tiep::TamDung));
        }
        let rb = rb
            .header("Cookie", cookie)
            .header("User-Agent", UA)
            .header("Origin", &self.goc)
            .header("Referer", format!("{}/new", self.goc));
        let resp = rb.send().await.map_err(|e| {
            let l = if e.is_timeout() {
                LoiApi::new(504, format!("{TEN} không trả lời kịp"), Some("api_error"), Some("timeout"))
            } else {
                loi_502("không kết nối được claude.ai", "upstream_unreachable")
            };
            (l, Tiep::MayChu)
        })?;
        if resp.status().is_success() {
            return Ok(resp);
        }
        let (ma, dau) = (resp.status().as_u16(), resp.headers().clone());
        let raw = doc_phan_hoi_co_tran(resp, TRAN_NHO, 4.0, TEN).await.map_err(|l| (l, Tiep::MayChu))?;
        Err(self.xu_ly_loi(tk, ma, &dau, &raw, cookie))
    }

    async fn gui_json(&self, tk: &str, rb: reqwest::RequestBuilder, cookie: &str) -> Result<Value, (LoiApi, Tiep)> {
        let resp = self.gui(tk, rb, cookie).await?;
        let raw = doc_phan_hoi_co_tran(resp, TRAN_NHO, 4.0, TEN).await.map_err(|l| (l, Tiep::MayChu))?;
        Ok(serde_json::from_slice(&raw).unwrap_or(Value::Null))
    }

    async fn to_chuc_cua(&self, client: &reqwest::Client, goc: &str, tk: &str, cookie: &str) -> Result<String, (LoiApi, Tiep)> {
        let da_co = self.khoa_tt().ds.iter().find(|t| t.ma == tk).and_then(|t| t.to_chuc.clone());
        if let Some(t) = da_co {
            return Ok(t);
        }
        let la = |tin: &str| (loi_502(tin, "upstream_shape_changed"), Tiep::Dung);
        let v = self.gui_json(tk, client.get(format!("{goc}/api/organizations")), cookie).await?;
        let Some(ds) = v.as_array() else {
            return Err(la("danh sách tổ chức không đúng dạng"));
        };
        // Tổ chức chat được, nhiều quyền nhất (tổ chức riêng cho API không chat được).
        let quyen = |o: &&Value| o["capabilities"].as_array().map_or(0, Vec::len);
        let Some(to_chuc) = ds
            .iter()
            .filter(|o| o["capabilities"].as_array().is_some_and(|c| c.iter().any(|x| x == "chat")))
            .max_by_key(quyen)
        else {
            if ds.iter().any(|o| o["capabilities"].as_array().is_none_or(|c| c.iter().any(|x| !x.is_string()))) {
                return Err(la("danh sách tổ chức không đúng dạng"));
            }
            let tiep = if tk.is_empty() { Tiep::Dung } else { Tiep::TaiKhoanKe };
            return Err((loi_502("tài khoản không có tổ chức nào chat được", "upstream_shape_changed"), tiep));
        };
        let t = to_chuc["uuid"]
            .as_str()
            .filter(|u| u.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-'))
            .ok_or_else(|| la("tổ chức chat được thiếu mã hợp lệ"))?
            .to_string();
        if let Some(x) = self.khoa_tt().ds.iter_mut().find(|x| x.ma == tk && x.cookie == cookie) {
            x.to_chuc = Some(t.clone());
        }
        Ok(t)
    }

    /// Hỏi claude.ai từng tài khoản đang được chọn những model nào. Hỏng thì giữ danh sách cũ.
    fn hoi_models_nen(&self) {
        {
            let mut tt = self.khoa_tt();
            if tt.dang_hoi_models || tt.ds.is_empty() || tokio::runtime::Handle::try_current().is_err() {
                return;
            }
            tt.dang_hoi_models = true;
        }
        let Some(me) = self.tu_than.upgrade() else {
            self.khoa_tt().dang_hoi_models = false;
            return;
        };
        tokio::spawn(async move {
            // Danh sách model cũng được đọc ở đầu mỗi lượt chat: nhường lượt đó đi trước, khỏi gõ claude.ai hai lần cùng lúc.
            tokio::time::sleep(Duration::from_secs(1)).await;
            let ds: Vec<_> = me.khoa_tt().ds.iter().map(|t| t.ma.clone()).collect();
            let mut du = true;
            for tk in ds {
                let Some(cookie) = me.cookie_duoc_dung(&tk) else { continue };
                let Some(moi) = me.hoi_models(&tk, &cookie).await else {
                    if !me.khoa_tt().be.dang_tam_dung(&tk) {
                        du = false;
                    }
                    continue;
                };
                if let Some(t) = me.khoa_tt().ds.iter_mut().find(|t| t.ma == tk && t.cookie == cookie) {
                    t.models = moi;
                }
            }
            if !du {
                tracing::warn!(module = ID, "chưa đọc được danh sách model của mọi tài khoản");
            }
            let mut tt = me.khoa_tt();
            tt.hoi_models_luc = bay_gio() + if du { DEM_MODELS_GIAY } else { HOI_LAI_MODELS_GIAY };
            tt.dang_hoi_models = false;
        });
    }

    async fn hoi_models(&self, tk: &str, cookie: &str) -> Option<Vec<(String, String)>> {
        let (client, goc) = ket_noi_ghim(&self.goc, TEN, self.cau_hinh.cho_phep_loopback, Duration::from_secs(30), true).await.ok()?;
        let to_chuc = self.to_chuc_cua(&client, &goc, tk, cookie).await.ok()?;
        if self.khoa_tt().be.dang_tam_dung(tk) {
            return None;
        }
        let resp = client
            .get(format!("{goc}/api/bootstrap/{to_chuc}/app_start"))
            .header("Cookie", cookie)
            .header("User-Agent", UA)
            .send()
            .await
            .ok()
            .filter(|r| r.status().is_success())?;
        let raw = doc_phan_hoi_co_tran(resp, TRAN_NHO, 20.0, TEN).await.ok()?;
        Some(doc_models(&serde_json::from_slice(&raw).ok()?)).filter(|d| !d.is_empty())
    }

    async fn mo_voi(
        &self,
        client: &reqwest::Client,
        goc: &str,
        tk: &str,
        cookie: &str,
        yc: &YeuCau,
        model: &str,
    ) -> Result<DangMo, (LoiApi, Tiep)> {
        let la = |tin: &str| (loi_502(tin, "upstream_shape_changed"), Tiep::Dung);
        let to_chuc = self.to_chuc_cua(client, goc, tk, cookie).await?;
        let mut tep = Vec::new();
        for a in &yc.anh {
            let duoi = a.kieu.trim_start_matches("image/");
            let phan = reqwest::multipart::Part::bytes(a.du_lieu.clone())
                .file_name(format!("anh.{duoi}"))
                .mime_str(&a.kieu)
                .map_err(|_| (loi_400("kiểu ảnh không hợp lệ"), Tiep::Dung))?;
            let form = reqwest::multipart::Form::new().part("file", phan);
            let v = self.gui_json(tk, client.post(format!("{goc}/api/{to_chuc}/upload")).multipart(form), cookie).await?;
            tep.push(v["file_uuid"].as_str().ok_or_else(|| la("claude.ai không nhận ảnh"))?.to_string());
        }
        let hoi_thoai = crate::gemini_web::converter::tao_uuid_v4_hoa().to_lowercase();
        let duong = format!("{goc}/api/organizations/{to_chuc}/chat_conversations");
        let than = json!({"uuid": hoi_thoai, "name": "", "is_temporary": true});
        self.gui_json(tk, client.request(Method::POST, &duong).json(&than), cookie).await?;
        let mut than = json!({
            "prompt": yc.loi_nhan, "timezone": "Asia/Ho_Chi_Minh", "rendering_mode": "messages",
            "attachments": [], "files": tep
        });
        if let Some(m) = &yc.model {
            than["model"] = json!(m);
        }
        if yc.tim_web {
            than["tools"] = json!([{"type": "web_search_v0", "name": "web_search"}]);
        }
        let rb = client.post(format!("{duong}/{hoi_thoai}/completion")).header("Accept", "text/event-stream").json(&than);
        let resp = self.gui(tk, rb, cookie).await?;
        let mut m = DangMo {
            doc: DocSse::moi(resp, self.cau_hinh.phan_hoi_toi_da_bytes()),
            dich: Dich::moi(model),
            ra: Vec::new(),
        };
        while !m.dich.bat_dau {
            // Lỗi báo trong luồng nhưng trước chữ đầu: vẫn đổi tài khoản được như lỗi HTTP.
            if let Err(e) = m.them().await {
                let (ma, code, tin) = doc_loi_luong(&e);
                let loi = LoiApi::new(ma, tin, Some("api_error"), Some(&code));
                if ma == 429 {
                    self.bao_loi(tk, LyDo::QuaTai, None);
                    return Err((loi, Tiep::TaiKhoanKe));
                }
                return Err((loi, Tiep::MayChu));
            }
        }
        if let Some(t) = &m.dich.model_that {
            self.khoa_tt().model_da_thay.insert(t.clone());
        }
        Ok(m)
    }

    /// Thứ tự thử: đang dùng, dự phòng, còn lại. Mọi tài khoản đều nghỉ thì vẫn thử tài khoản sắp hồi nhất.
    /// Có chỉ định model thì chỉ thử tài khoản có model đó: gói khác nhau có model khác nhau.
    fn ung_vien(&self, model: Option<&str>) -> Vec<String> {
        let mut tt = self.khoa_tt();
        let TrangThai { ds, be, .. } = &mut *tt;
        let co = |t: &TaiKhoan| (!t.models.is_empty()).then(|| model.is_none_or(|m| t.models.iter().any(|(id, _)| id == m)));
        let song: Vec<Option<bool>> = ds.iter().filter(|t| !be.dang_tam_dung(&t.ma)).map(co).collect();
        be.thu_tu_thu_trong("chat", bay_gio(), |ma| {
            crate::model_theo_tk::duoc_giao(song.iter().copied(), ds.iter().find(|t| t.ma == ma).and_then(co))
        })
    }

    /// Gọi claude.ai, đổi tài khoản tới khi nguồn BẮT ĐẦU trả lời.
    async fn mo(&self, than: &Value) -> Result<DangMo, LoiApi> {
        let yc = doc_yeu_cau(than)?;
        let model = than["model"].as_str().unwrap_or("");
        if self.khoa_tt().be.tat_ca_tam_dung() {
            return Err(self.loi_het_tai_khoan());
        }
        let timeout = Duration::from_secs(self.cau_hinh.phan_hoi_toi_da_giay);
        let (client, goc) = ket_noi_ghim(&self.goc, TEN, self.cau_hinh.cho_phep_loopback, timeout, true).await?;
        let mut loi_cuoi = None;
        let mut da_loi_may_chu = false;
        // Tài khoản nhận 403 không mã trong lượt này, chờ biết tài khoản khác có trả lời được không mới ghi sổ.
        let mut nghi_403: Vec<String> = Vec::new();
        for tk in self.ung_vien(yc.model.as_deref()) {
            let Some(cookie) = self.cookie_duoc_dung(&tk) else { continue };
            crate::luong_dung::bao_phuc_vu(&tk);
            match self.mo_voi(&client, &goc, &tk, &cookie, &yc, model).await {
                Ok(m) => {
                    self.ghi_so_403(&nghi_403);
                    return Ok(m);
                }
                Err((_, Tiep::TamDung)) => continue,
                Err((l, Tiep::Dung)) => return Err(l),
                Err((l, Tiep::TaiKhoanKe)) => loi_cuoi = Some(l),
                // 403 không mã không ghi đè lỗi của tài khoản khác (429 giữ giờ hồi, 401 giữ «cần đăng nhập lại»).
                Err((_, Tiep::Chan403)) => nghi_403.push(tk.clone()),
                Err((l, Tiep::MayChu)) => {
                    loi_cuoi = Some(l);
                    if std::mem::replace(&mut da_loi_may_chu, true) {
                        break;
                    }
                }
            }
        }
        if self.khoa_tt().be.tat_ca_tam_dung() {
            return Err(self.loi_het_tai_khoan());
        }
        if loi_cuoi.is_none() && !nghi_403.is_empty() {
            // Mọi tài khoản thử đều 403 không mã: nói đúng chuyện đó, không bịa lý do «hết tài khoản» và không ghi ai.
            let tin = format!(
                "{TEN} từ chối (403) ở cả {} tài khoản đã thử, có thể địa chỉ máy chủ bị chặn; chưa tài khoản nào bị đánh dấu hỏng.",
                nghi_403.len()
            );
            return Err(LoiApi::new(502, tin, Some("api_error"), Some("upstream_forbidden")));
        }
        Err(loi_cuoi.unwrap_or_else(|| self.loi_het_tai_khoan()))
    }
}

impl NhaCungCapChat for ClaudeWeb {
    fn dat_tam_dung(&self, email: &BTreeSet<String>) {
        self.khoa_tt().be.dat_tam_dung_email(email);
    }

    fn id(&self) -> &str {
        ID
    }

    fn ten(&self) -> &str {
        "Claude Web (claude.ai)"
    }

    fn tien_to(&self) -> &str {
        TIEN_TO
    }

    fn tim_web(&self) -> bool {
        true
    }

    fn cung_cap(&self) -> Vec<String> {
        vec!["chat".into()]
    }

    fn danh_sach_models(&self) -> Vec<ThongTinModel> {
        let (mut ds, cu) = {
            let tt = self.khoa_tt();
            let mut ds: Vec<(String, String)> = Vec::new();
            for m in tt.ds.iter().flat_map(|t| &t.models) {
                if !ds.iter().any(|(id, _)| *id == m.0) {
                    ds.push(m.clone());
                }
            }
            // Chưa hỏi được danh sách thì ít nhất kể những model đã từng trả lời.
            if ds.is_empty() {
                ds = tt.model_da_thay.iter().map(|m| (m.clone(), m.clone())).collect();
            }
            (ds, bay_gio() >= tt.hoi_models_luc)
        };
        if cu {
            self.hoi_models_nen();
        }
        ds.insert(0, ("auto".into(), "Tự chọn".into()));
        ds.into_iter()
            .map(|(m, ten)| ThongTinModel { id: format!("{TIEN_TO}/{m}"), nhan: Some(ten), kha_nang: vec!["chat".into()] })
            .collect()
    }

    fn chat<'a>(&'a self, than: &'a Value, stream: bool) -> BoxFutureChat<'a> {
        Box::pin(async move {
            let mut m = self.mo(than).await?;
            while m.dich.ket.is_none() {
                m.them().await.map_err(|e| {
                    let (ma, code, tin) = doc_loi_luong(&e);
                    LoiApi::new(ma, tin, Some("api_error"), Some(&code))
                })?;
            }
            Ok(if stream { PhanHoiChat::Sse(vec![m.ra]) } else { PhanHoiChat::Json(m.dich.tron().to_string().into_bytes()) })
        })
    }

    fn chat_luong<'a>(&'a self, than: &'a Value) -> BoxFutureLuong<'a> {
        Box::pin(async move {
            let m = self.mo(than).await?;
            Ok(KetQuaLuong::Luong(Box::pin(futures_util::stream::unfold(Some(m), |m| async move {
                let mut m = m?;
                loop {
                    let mut ra = std::mem::take(&mut m.ra);
                    if m.dich.ket.is_some() {
                        return Some((Ok(ra.into()), None));
                    }
                    if !ra.is_empty() {
                        return Some((Ok(ra.into()), Some(m)));
                    }
                    if let Err(e) = m.them().await {
                        let (_, code, tin) = doc_loi_luong(&e);
                        tracing::warn!(module = ID, %code, "stream chat dừng sớm");
                        ra = std::mem::take(&mut m.ra);
                        let loi = json!({"error": {"message": tin, "type": "api_error", "code": code}});
                        ra.extend_from_slice(format!("data: {loi}\n\n").as_bytes());
                        return Some((Ok(ra.into()), None));
                    }
                }
            }))))
        })
    }

    fn nap_phien(&self, phien: &Map<String, Value>) {
        let tay = self.khoa_khai_tay();
        self.dat_tai_khoan(ds_phien(phien).into_iter().chain(tay.iter().cloned()).collect());
    }

    fn truong_cookie(&self) -> Option<&'static str> {
        Some("cookies")
    }

    fn nap_cookie(&self, ds: &[String]) {
        let mut tay = self.khoa_khai_tay();
        let mut moi: Vec<_> =
            self.khoa_tt().ds.iter().filter(|t| !tay.iter().any(|(m, _)| *m == t.ma)).map(|t| (t.ma.clone(), t.cookie.clone())).collect();
        *tay = cookie_tay(ds);
        moi.extend(tay.iter().cloned());
        self.dat_tai_khoan(moi);
    }

    fn kiem_cookie<'a>(&'a self, cookie: &'a str) -> crate::module_rust::BoxFuture<'a, Result<(), String>> {
        Box::pin(async move {
            let (client, goc) = ket_noi_ghim(&self.goc, TEN, self.cau_hinh.cho_phep_loopback, Duration::from_secs(20), false)
                .await
                .map_err(|e| e.thong_diep)?;
            // Mã rỗng: chưa thuộc tài khoản nào nên lỗi không ghi vào bể.
            match self.to_chuc_cua(&client, &goc, "", &cookie_day_du(cookie)).await {
                Ok(_) => Ok(()),
                Err((_, Tiep::TaiKhoanKe)) => Err("Claude không nhận cookie này. Đăng nhập lại claude.ai rồi lấy cookie mới.".into()),
                // 403 trơn: claude.ai từ chối nhưng không nói vì cookie — có thể IP máy chủ bị chặn, không bảo «đăng nhập lại».
                Err((e, _)) => {
                    if let Some((_, giay)) = e.tieu_de.iter().find(|(k, _)| k.eq_ignore_ascii_case("retry-after")) {
                        return Err(format!("{} Thử lại sau {giay} giây.", e.thong_diep));
                    }
                    Err(e.thong_diep)
                }
            }
        })
    }

    fn phien_hong(&self) -> Vec<String> {
        let tay = self.khoa_khai_tay();
        let mut tt = self.khoa_tt();
        let hong = tt.be.trang_thai("chat", bay_gio());
        hong.into_iter()
            .filter(|s| s.ly_do == Some(LyDo::CanDangNhapLai) && !tay.iter().any(|(m, _)| *m == s.id))
            .map(|s| s.id)
            .collect()
    }

    fn dang_dung(&self) -> bool {
        self.da_cai || !self.khoa_tt().ds.is_empty()
    }

    fn con_tra_loi(&self) -> bool {
        self.khoa_tt().be.dang_dung("chat", bay_gio()).is_some()
    }

    fn vai_tro(&self, email: &str) -> Option<&'static str> {
        self.khoa_tt().be.vai_tro("chat", email, bay_gio())
    }

    fn nghi(&self, email: &str) -> Vec<NghiViec> {
        self.khoa_tt().be.nghi(email, bay_gio())
    }

    fn trang_thai_suc_khoe(&self) -> Option<Value> {
        let ds: Vec<Value> = self
            .khoa_tt()
            .be
            .trang_thai("chat", bay_gio())
            .into_iter()
            .map(|s| {
                json!({
                    "thu_tu": s.thu_tu,
                    "vai_tro": s.vai_tro.ma(),
                    "ly_do": s.ly_do.map(LyDo::thong_diep),
                    "hoi_luc": s.het_luc,
                })
            })
            .collect();
        Some(json!({"tai_khoan": ds}))
    }
}
