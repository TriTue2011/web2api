//! Động cơ chuyển tiếp OpenAI dùng chung cho các module «API chính thức» (grok-api, gemini-api…).
//!
//! Bản Rust của `app/chuyen_tiep.py::ChuyenTiepOpenAI` (phần chat + danh sách model + sức khoẻ). Việc của động cơ:
//! xoay vòng nhiều khoá, cho khoá nghỉ khi bị từ chối/hết hạn mức (đọc `Retry-After`), phân xử 400/404 mơ hồ
//! (chỉ kết luận khoá hỏng khi một khoá khác trả 200 cho CÙNG thân yêu cầu), thử thêm đúng một khoá khi 5xx/lỗi mạng,
//! che khoá khỏi mọi thông điệp, chặn SSRF lúc kết nối (ghim IP đã kiểm), lấy danh sách model từ nhà cung cấp.
//!
//! Stream: `chat_luong` chuyển từng khúc ngay khi nguồn gửi (chỉ đổi khoá trước byte đầu); `chat(.., true)` gom trọn, chỉ
//! dành cho combo. Chưa port (so với Python): bộ đếm dùng từng khoá.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::net::{IpAddr, SocketAddr};
use std::sync::{Arc, Mutex, Weak};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use chuan_hoa_chat_rs::thuan::chuan_hoa_khuc_stream;
use chuyen_tiep_thuan_rs::thuan::{nhan_khoa, phan_loai_loi_mac_dinh};
use serde_json::{Value, json};

use crate::loi::LoiApi;
use crate::nha_cung_cap::{
    BoxFutureChat, BoxFutureLuong, BoxFutureTho, KetQuaLuong, LuongByte, NhaCungCapChat, PhanHoiChat, PhanHoiTho,
    ThongTinModel,
};
use crate::ssrf::kiem_va_phan_giai_url;
use crate::tuyen::{chuan_hoa_loi_thuong_nguon, doc_phan_hoi_co_tran};
use crate::yeu_cau_tep::YeuCauTep;

const NGHI_429_MAC_DINH: f64 = 60.0;
const NGHI_429_TRAN: f64 = 600.0;
const NGHI_KHOA_HONG: f64 = 3600.0;
const NGHI_MODEL_KHONG_CO: f64 = 6.0 * 3600.0;
const DEM_MODELS_GIAY: f64 = 600.0;
const MODEL_KHOA_TOI_DA: usize = 256;
const TIMEOUT_KET_NOI: Duration = Duration::from_secs(10);

/// Việc «video» riêng của một module (Google Veo không có đường tương thích OpenAI): chạy trọn một lượt, trả tệp video.
pub type HamVideo = for<'a> fn(&'a ChuyenTiepOpenai, &'a Value) -> BoxFutureTho<'a>;

/// Nhãn khả năng model của một module (từ API gốc của nhà cung cấp): (id model như danh sách chat, khả năng). Gọi bằng
/// khoá đang dùng cho danh sách model; lỗi thì trả rỗng (danh sách chat giữ nguyên, không nhãn).
pub type HamNhanModel =
    for<'a> fn(&'a ChuyenTiepOpenai, &'a str) -> std::pin::Pin<Box<dyn std::future::Future<Output = Vec<(String, Vec<String>)>> + Send + 'a>>;

/// Cấu hình một thể hiện động cơ.
#[derive(Clone)]
pub struct CauHinhChuyenTiep {
    pub id: String,
    pub ten: String,
    pub tien_to: String,
    pub base_url: String,
    pub khoa: Vec<String>,
    pub cho_phep_loopback: bool,
    pub timeout_doc: Duration,
    pub toi_da_bytes: usize,
    pub toi_da_mb: f64,
    /// Hook phân loại lỗi (mã HTTP, thông điệp đã che khoá); `None` → dùng mặc định (`phan_loai_loi_mac_dinh`).
    pub phan_loai: fn(u16, &str) -> Option<&'static str>,
    /// Header gửi kèm mọi lời gọi tới nhà cung cấp (vd `X-Proxy-Token`); GIÁ TRỊ được che khỏi lỗi.
    pub header_them: Vec<(String, String)>,
    /// Khả năng ngoài chat module khai (`anh`, `nhung`, `xep_hang`, `noi`, `nghe`, `tai_lieu`) — mỗi khả năng nghỉ khoá riêng.
    pub kha_nang: Vec<&'static str>,
    /// Đổi id model sau khi bỏ tiền tố (vd gemini bỏ `models/`).
    pub doi_id_model: fn(&str) -> String,
    /// Gợi ý nối vào thông điệp khi hook trả `chan_vung`.
    pub goi_y_chan_vung: Option<&'static str>,
    /// Module tự lo việc «video» (phải có «video» trong `kha_nang`).
    pub video: Option<HamVideo>,
    /// Module gắn nhãn khả năng cho model (ảnh, video) — danh sách tương thích OpenAI không cho biết.
    pub nhan_model: Option<HamNhanModel>,
}

/// `kha_nang` → đường con sau `base_url` (khuôn OpenAI).
fn duong_kha_nang(kn: &str) -> Option<&'static str> {
    match kn {
        "anh" => Some("images/generations"),
        "nhung" => Some("embeddings"),
        "xep_hang" => Some("rerank"),
        "noi" => Some("audio/speech"),
        "nghe" => Some("audio/transcriptions"),
        "tai_lieu" => Some("ocr"),
        _ => None,
    }
}

/// Thân của một lời gọi ngoài chat. Thân có tệp phải dựng lại cho mỗi khoá.
pub(crate) enum ThanGoi {
    Json(Value),
    Tep(YeuCauTep),
}

const NGHI_KHA_NANG: f64 = 24.0 * 3600.0;

#[derive(Default)]
struct TrangThai {
    vi_tri: usize,
    nghi: HashMap<String, f64>,
    nghi_ma: HashMap<String, u16>,
    chat_duoc: HashSet<String>,
    model_duoc: HashSet<(String, String)>,
    khong_co: HashMap<(String, String), f64>,
    /// (khoá, khả năng) → (đã từng dùng được, hết nghỉ).
    kn: HashMap<(String, String), (bool, f64)>,
    models: Option<(f64, Vec<ThongTinModel>)>,
    dang_lam_moi_models: bool,
}

pub struct ChuyenTiepOpenai {
    cfg: CauHinhChuyenTiep,
    tt: Mutex<TrangThai>,
    tu_than: Weak<Self>,
}

fn bay_gio() -> f64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0.0, |d| d.as_secs_f64())
}

/// Số giây nghỉ từ `Retry-After` (giây); thiếu/hỏng → 60; trần 600; tối thiểu 1.
fn doc_retry_after(gia_tri: Option<&str>) -> f64 {
    let Some(s) = gia_tri.map(str::trim).filter(|s| !s.is_empty()) else {
        return NGHI_429_MAC_DINH;
    };
    match s.parse::<f64>() {
        Ok(v) if v.is_finite() => v.clamp(1.0, NGHI_429_TRAN),
        _ => NGHI_429_MAC_DINH,
    }
}

/// Danh sách khoá từ list hoặc chuỗi (xuống dòng/dấu phẩy/khoảng trắng), bỏ trùng giữ thứ tự.
pub fn ds_khoa(v: &Value) -> Vec<String> {
    let tho: Vec<String> = match v {
        Value::Array(a) => a.iter().filter_map(Value::as_str).map(str::to_string).collect(),
        Value::String(s) => vec![s.clone()],
        _ => Vec::new(),
    };
    let mut kq: Vec<String> = Vec::new();
    for chuoi in tho {
        for phan in chuoi.split(|c: char| c == ',' || c.is_whitespace()) {
            let p = phan.trim();
            if !p.is_empty() && !kq.iter().any(|k| k == p) {
                kq.push(p.to_string());
            }
        }
    }
    kq
}

impl ChuyenTiepOpenai {
    pub fn khoi_tao(mut cfg: CauHinhChuyenTiep) -> Arc<Self> {
        cfg.base_url = cfg.base_url.trim_end_matches('/').to_string();
        if cfg.khoa.is_empty() {
            cfg.khoa.push(String::new());
        }
        let nguon = Arc::new_cyclic(|w| Self {
            cfg,
            tt: Mutex::new(TrangThai::default()),
            tu_than: w.clone(),
        });
        nguon.lam_moi_models_nen();
        nguon
    }

    fn khoa_tt(&self) -> std::sync::MutexGuard<'_, TrangThai> {
        self.tt.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub(crate) fn cfg(&self) -> &CauHinhChuyenTiep {
        &self.cfg
    }

    pub(crate) fn chuoi_nhay_cam(&self) -> Vec<String> {
        self.cfg
            .khoa
            .iter()
            .filter(|k| !k.is_empty())
            .cloned()
            .chain(self.cfg.header_them.iter().map(|(_, v)| v.clone()).filter(|v| !v.is_empty()))
            .collect()
    }

    /// Gắn khoá + header thêm vào một lời gọi.
    fn gan_tieu_de(&self, rb: reqwest::RequestBuilder, khoa: &str) -> reqwest::RequestBuilder {
        self.gan_khoa(rb, khoa, None)
    }

    /// Khoá ở `Authorization: Bearer`, hoặc ở tiêu đề `tieu_de_khoa` (API gốc của nhà cung cấp), cùng tiêu đề thêm.
    pub(crate) fn gan_khoa(&self, mut rb: reqwest::RequestBuilder, khoa: &str, tieu_de_khoa: Option<&str>) -> reqwest::RequestBuilder {
        if !khoa.is_empty() {
            rb = match tieu_de_khoa {
                Some(h) => rb.header(h, khoa),
                None => rb.header("Authorization", format!("Bearer {khoa}")),
            };
        }
        for (k, v) in &self.cfg.header_them {
            rb = rb.header(k.as_str(), v.as_str());
        }
        rb
    }

    /// Số giây đến khi một khoá hết nghỉ vì hạn mức (≥ 1).
    fn con_nghi(&self, now: f64) -> u64 {
        let tt = self.khoa_tt();
        let som = tt
            .nghi
            .iter()
            .filter(|(k, _)| tt.nghi_ma.get(*k) == Some(&429))
            .map(|(_, h)| *h)
            .filter(|h| *h > now)
            .fold(f64::INFINITY, f64::min);
        if som.is_finite() { (som - now).ceil().max(1.0) as u64 } else { 1 }
    }

    pub(crate) async fn ket_noi(&self, timeout: Duration, luong: bool) -> Result<(reqwest::Client, String), LoiApi> {
        ket_noi_ghim(&self.cfg.base_url, &self.cfg.ten, self.cfg.cho_phep_loopback, timeout, luong).await
    }

    pub(crate) fn phan_loai(&self, ma: u16, tin: &str) -> &'static str {
        (self.cfg.phan_loai)(ma, tin).unwrap_or_else(|| phan_loai_loi_mac_dinh(ma))
    }

    /// Bỏ tiền tố `<tien_to>/` rồi đổi id model của nhà cung cấp.
    fn doi_model(&self, than: &mut Value) {
        let tien_to = format!("{}/", self.cfg.tien_to);
        if let Some(obj) = than.as_object_mut()
            && let Some(m) = obj.get("model").and_then(Value::as_str).map(str::to_string)
        {
            let sach = m.strip_prefix(&tien_to).unwrap_or(&m);
            obj.insert("model".to_string(), Value::String((self.cfg.doi_id_model)(sach)));
        }
    }

    async fn chat_noi_bo(&self, than: Value, stream: bool) -> Result<PhanHoiChat, LoiApi> {
        let resp = self.chat_mo(than, false).await?;
        let raw = doc_phan_hoi_co_tran(resp, self.cfg.toi_da_bytes, self.cfg.toi_da_mb, &self.cfg.ten).await?;
        Ok(if stream { PhanHoiChat::Sse(vec![raw]) } else { PhanHoiChat::Json(raw) })
    }

    fn ghi_khong_co(tt: &mut TrangThai, cap: (String, String)) {
        let now = bay_gio();
        tt.khong_co.retain(|_, het| *het > now);
        tt.khong_co.insert(cap, now + NGHI_MODEL_KHONG_CO);
        if tt.khong_co.len() > 4096
            && let Some(k) = tt.khong_co.iter().min_by(|a, b| a.1.total_cmp(b.1)).map(|(k, _)| k.clone())
        {
            tt.khong_co.remove(&k);
        }
    }

    /// Gọi chat, xoay khoá tới khi có phản hồi 200; trả phản hồi CHƯA đọc thân.
    async fn chat_mo(&self, mut than: Value, luong: bool) -> Result<reqwest::Response, LoiApi> {
        self.doi_model(&mut than);
        let model = than.get("model").map_or_else(|| "null".to_string(), |v| v.as_str().map_or_else(|| v.to_string(), str::to_string));
        if model.chars().count() > MODEL_KHOA_TOI_DA {
            return Err(LoiApi::new(
                400,
                format!("Tên model quá dài ({} ký tự, tối đa {MODEL_KHOA_TOI_DA}).", model.chars().count()),
                Some("invalid_request_error"),
                Some("invalid_request"),
            ));
        }
        let now = bay_gio();
        let n = self.cfg.khoa.len();
        let mut ung_vien: Vec<String> = {
            let mut tt = self.khoa_tt();
            let dau = tt.vi_tri % n;
            tt.vi_tri = (dau + 1) % n;
            (0..n)
                .map(|i| self.cfg.khoa[(dau + i) % n].clone())
                .filter(|k| tt.nghi.get(k).copied().unwrap_or(0.0) <= now)
                .collect()
        };
        if ung_vien.is_empty() {
            let ma = {
                let tt = self.khoa_tt();
                if self.cfg.khoa.iter().all(|k| matches!(tt.nghi_ma.get(k), Some(400 | 401 | 403))) {
                    self.cfg.khoa.iter()
                        .min_by(|a, b| tt.nghi[*a].total_cmp(&tt.nghi[*b]))
                        .and_then(|k| tt.nghi_ma.get(k).copied())
                } else {
                    None
                }
            };
            if let Some(ma @ (400 | 401 | 403)) = ma {
                let ma = if ma == 401 { 401 } else { 502 };
                return Err(LoiApi::new(ma, format!("Khoá của {} bị từ chối; hãy kiểm tra lại khoá.", self.cfg.ten),
                    Some("authentication_error"), Some("invalid_api_key")));
            }
            let con = self.con_nghi(bay_gio());
            return Err(LoiApi::new(
                429,
                format!(
                    "Mọi khoá của {} ({n}) đang nghỉ vì hết hạn mức; khoá sớm nhất dùng lại sau {con} s.",
                    self.cfg.ten
                ),
                Some("rate_limit_error"),
                Some("rate_limit_exceeded"),
            )
            .voi_tieu_de("Retry-After", con.to_string()));
        }
        {
            // Cặp (khoá, model) trong sổ «model không có» bị bỏ qua — trừ khi chỉ còn chúng.
            let tt = self.khoa_tt();
            let loc: Vec<String> = ung_vien
                .iter()
                .filter(|k| tt.khong_co.get(&((*k).clone(), format!("chat\0{model}"))).copied().unwrap_or(0.0) <= now)
                .cloned()
                .collect();
            if !loc.is_empty() {
                ung_vien = loc;
            }
        }

        let timeout = self.cfg.timeout_doc;
        let (client, goc) = self.ket_noi(timeout, luong).await?;
        let url = format!("{goc}/chat/completions");
        let nhay_cam = self.chuoi_nhay_cam();

        let mut loi_cuoi: Option<LoiApi> = None;
        let mut loi_429: Option<LoiApi> = None;
        let mut loi_so_sanh: Option<LoiApi> = None;
        let mut nghi_ngo: Vec<String> = Vec::new();
        // Khoá nhận 403 chưa phân loại được (lớp chặn mạng/vùng hay khoá hỏng?): chưa đánh dấu, chờ khoá khác trả 200.
        let mut nghi_403: Vec<String> = Vec::new();
        let mut loi_403: Option<LoiApi> = None;
        let mut khong_co: Vec<String> = Vec::new();
        let mut da_thu_lai = false;

        for khoa in ung_vien {
            let rb = self.gan_tieu_de(client.post(&url).json(&than), &khoa);
            match rb.send().await {
                Err(e) => {
                    loi_cuoi = Some(if e.is_timeout() {
                        LoiApi::new(504, format!("{} không trả lời kịp", self.cfg.ten), Some("api_error"), Some("timeout"))
                    } else {
                        LoiApi::new(502, format!("Không kết nối được {}", self.cfg.ten), Some("api_error"), Some("upstream_unreachable"))
                    });
                }
                Ok(resp) => {
                    let ma = resp.status().as_u16();
                    let retry_after = resp.headers().get("retry-after").and_then(|v| v.to_str().ok()).map(str::to_string);
                    if ma == 200 {
                        {
                            let mut tt = self.khoa_tt();
                            tt.chat_duoc.insert(khoa.clone());
                            tt.model_duoc.insert((khoa.clone(), model.clone()));
                            tt.khong_co.remove(&(khoa.clone(), format!("chat\0{model}")));
                            for k in &nghi_ngo {
                                tt.nghi.insert(k.clone(), bay_gio() + NGHI_KHOA_HONG);
                                tt.nghi_ma.insert(k.clone(), 400);
                                tracing::warn!(module = %self.cfg.id, khoa = %nhan_khoa(k), "khoá bị coi là hỏng (400 trong khi khoá khác trả 200)");
                            }
                            for k in &nghi_403 {
                                tt.nghi.insert(k.clone(), bay_gio() + NGHI_KHOA_HONG);
                                tt.nghi_ma.insert(k.clone(), 403);
                                tt.chat_duoc.remove(k);
                                tracing::warn!(module = %self.cfg.id, khoa = %nhan_khoa(k), "khoá bị coi là hỏng (403 trong khi khoá khác trả 200)");
                            }
                            for k in &khong_co {
                                Self::ghi_khong_co(&mut tt, (k.clone(), format!("chat\0{model}")));
                            }
                        }
                        return Ok(resp);
                    }
                    let raw = doc_phan_hoi_co_tran(resp, self.cfg.toi_da_bytes, self.cfg.toi_da_mb, &self.cfg.ten).await?;
                    let mut loi = chuan_hoa_loi_thuong_nguon(ma, &raw, &self.cfg.ten, &nhay_cam);
                    let loai = self.phan_loai(ma, &loi.thong_diep);
                    if loai == "chan_vung"
                        && let Some(goi_y) = self.cfg.goi_y_chan_vung
                        && !loi.thong_diep.contains(goi_y)
                    {
                        loi.thong_diep = format!("{} — {goi_y}", loi.thong_diep);
                    }
                    // 403 không phân loại được bằng cấu trúc: có thể do mạng/vùng chứ không do khoá. Đổi khoá kế, chưa đánh dấu ai
                    // (khoá từng chạy được cũng vậy). KHÔNG ghi đè `loi_cuoi`: lỗi của khoá khác (429 kèm Retry-After, 400…) đáng
                    // trả hơn; mọi khoá cùng 403 thì trả `loi_403` (xem cuối hàm), không ai bị ghi.
                    if loai == "khoa_hong" && ma == 403 {
                        tracing::warn!(module = %self.cfg.id, khoa = %nhan_khoa(&khoa), "khoá nhận 403, thử khoá kế trước khi kết luận");
                        nghi_403.push(khoa.clone());
                        loi_403 = Some(loi);
                        continue;
                    }
                    loi_cuoi = Some(clone_loi(&loi));
                    match loai {
                        "chan_vung" | "yeu_cau_sai" => return Err(loi),
                        "het_han_muc" => {
                            loi_429 = Some(loi);
                            let nghi = giay_retry_after(retry_after.as_deref()).unwrap_or_else(|| doc_retry_after(None));
                            let mut tt = self.khoa_tt();
                            tt.nghi.insert(khoa.clone(), bay_gio() + nghi);
                            tt.nghi_ma.insert(khoa.clone(), 429);
                            tracing::warn!(module = %self.cfg.id, khoa = %nhan_khoa(&khoa), nghi, "khoá hết hạn mức (429)");
                            continue;
                        }
                        "khoa_hong" => {
                            let mut tt = self.khoa_tt();
                            tt.nghi.insert(khoa.clone(), bay_gio() + NGHI_KHOA_HONG);
                            tt.nghi_ma.insert(khoa.clone(), ma);
                            tt.chat_duoc.remove(&khoa);
                            tracing::warn!(module = %self.cfg.id, khoa = %nhan_khoa(&khoa), ma, "khoá bị từ chối");
                            continue;
                        }
                        "khong_co_o_khoa" => {
                            Self::ghi_khong_co(&mut self.khoa_tt(), (khoa.clone(), format!("chat\0{model}")));
                            continue;
                        }
                        "khong_ro" => {
                            if ma == 400 {
                                let tung_chay = self.khoa_tt().chat_duoc.contains(&khoa);
                                if !tung_chay {
                                    nghi_ngo.push(khoa.clone());
                                    loi_so_sanh = Some(clone_loi(&loi));
                                    continue;
                                }
                                self.khoa_tt().chat_duoc.remove(&khoa);
                            } else if ma == 404 {
                                let tung_chay = self.khoa_tt().model_duoc.contains(&(khoa.clone(), model.clone()));
                                if tung_chay {
                                    self.khoa_tt().model_duoc.remove(&(khoa.clone(), model.clone()));
                                }
                                khong_co.push(khoa.clone());
                                loi_so_sanh = Some(clone_loi(&loi));
                                continue;
                            } else if ma < 500 {
                                return Err(loi);
                            }
                        }
                        _ => {}
                    }
                    if loai != "may_chu_loi" && ma < 500 {
                        return Err(loi);
                    }
                }
            }
            // 5xx hoặc lỗi mạng: thử thêm đúng một khoá.
            if da_thu_lai {
                break;
            }
            da_thu_lai = true;
        }

        let mut loi = loi_cuoi
            .or_else(|| loi_403.as_ref().map(|l| self.loi_chan_403(l, nghi_403.len())))
            .unwrap_or_else(|| LoiApi::new(502, format!("Không gọi được {}", self.cfg.ten), Some("api_error"), Some("upstream_unreachable")));
        if loi.ma == 404 && let Some(han_muc) = loi_429 {
            loi = han_muc;
        }
        if loi.ma < 500
            && let Some(ss) = loi_so_sanh
            && !(loi.ma == 429 && ss.ma == 404)
        {
            return Err(ss);
        }
        if loi.ma == 429 {
            loi = loi.voi_tieu_de("Retry-After", self.con_nghi(bay_gio()).to_string());
        }
        Err(loi)
    }

    /// Mọi khoá thử đều nhận 403 không phân loại được: giữ nguyên lời nơi cung cấp nhưng đổi mã trả khách sang 502 (403 của
    /// cổng này nghĩa là khách thiếu quyền), nói rõ chưa khoá nào bị đánh dấu.
    fn loi_chan_403(&self, goc: &LoiApi, so_khoa: usize) -> LoiApi {
        LoiApi::new(
            502,
            format!(
                "{} — {} từ chối (403) ở {so_khoa} khoá đã thử, có thể địa chỉ máy chủ bị chặn; chưa khoá nào bị đánh dấu hỏng.",
                goc.thong_diep, self.cfg.ten
            ),
            Some("api_error"),
            Some("upstream_forbidden"),
        )
    }

    fn co_model_viec(tt: &TrangThai, khoa: &str, model_kn: Option<&str>, now: f64) -> bool {
        model_kn.is_none_or(|m| tt.khong_co.get(&(khoa.to_string(), m.to_string())).copied().unwrap_or(0.0) <= now)
    }

    /// Gọi một khả năng ngoài chat. Khoá nghỉ THEO (khoá, khả năng): khoá bị từ chối ảnh vẫn dùng được cho chat.
    /// 401 → nghỉ 24 giờ; 403, 400 chưa rõ → chỉ kết luận khi khoá khác trả 2xx cho cùng thân.
    /// 429 → có `Retry-After` hợp lệ thì nghỉ đúng số giây đó kể cả khoá mới; thiếu hoặc hỏng thì khoá mới nghỉ 24 giờ.
    /// Các khoá đang không nghỉ cho việc `kn`, xoay vòng điểm bắt đầu; hết khoá thì 429 kèm `Retry-After`.
    fn khoa_cho_viec(&self, kn: &str, model_kn: Option<&str>, now: f64) -> Result<Vec<String>, LoiApi> {
        let n = self.cfg.khoa.len();
        let ung_vien: Vec<String> = {
            let mut tt = self.khoa_tt();
            let dau = tt.vi_tri % n;
            tt.vi_tri = (dau + 1) % n;
            (0..n)
                .map(|i| self.cfg.khoa[(dau + i) % n].clone())
                .filter(|k| tt.kn.get(&(k.clone(), kn.to_string())).map_or(0.0, |x| x.1) <= now)
                .collect()
        };
        if !ung_vien.is_empty() {
            let tt = self.khoa_tt();
            let loc: Vec<String> = ung_vien.iter()
                .filter(|k| Self::co_model_viec(&tt, k, model_kn, now))
                .cloned()
                .collect();
            if !loc.is_empty() {
                return Ok(loc);
            }
            if !self.cfg.khoa.iter().any(|k| Self::co_model_viec(&tt, k, model_kn, now)) {
                return Ok(ung_vien);
            }
        }
        let con = self.con_nghi_viec(kn, model_kn, bay_gio(), &[]);
        Err(LoiApi::new(
            429,
            format!("Mọi khoá của {} đều đang nghỉ cho việc «{kn}»; dùng lại sớm nhất sau {con} s.", self.cfg.ten),
            Some("rate_limit_error"),
            Some("rate_limit_exceeded"),
        )
        .voi_tieu_de("Retry-After", con.to_string()))
    }

    /// Bỏ qua khoá thiếu model hoặc vừa từ chối cùng yêu cầu.
    fn con_nghi_viec(&self, kn: &str, model_kn: Option<&str>, now: f64, bo_qua: &[String]) -> u64 {
        let tt = self.khoa_tt();
        let som = self.cfg.khoa.iter()
            .filter(|k| !bo_qua.contains(k) && Self::co_model_viec(&tt, k, model_kn, now))
            .map(|k| tt.kn.get(&(k.clone(), kn.to_string())).map_or(0.0, |v| v.1))
            .fold(f64::INFINITY, f64::min);
        if som.is_finite() { (som - now).ceil().max(1.0) as u64 } else { 1 }
    }

    /// Ghi kết quả và tính thời gian nghỉ từ lúc nhận phản hồi.
    fn danh_dau_viec(&self, khoa: &str, kn: &str, loai: &str, retry_after: Option<&str>) {
        let k = (khoa.to_string(), kn.to_string());
        let mut tt = self.khoa_tt();
        match loai {
            "ok" => {
                tt.kn.insert(k, (true, 0.0));
            }
            "khoa_hong" => {
                tt.kn.insert(k, (false, bay_gio() + NGHI_KHA_NANG));
            }
            "het_han_muc" => {
                let da_duoc = tt.kn.get(&k).is_some_and(|x| x.0);
                // Có Retry-After hợp lệ thì nghỉ đúng số giây đó kể cả
                // khoá chưa từng dùng được; thiếu hoặc hỏng thì khoá mới
                // nghỉ 24 giờ, khoá đã dùng được nghỉ mặc định.
                let nghi = match giay_retry_after(retry_after) {
                    Some(giay) => giay,
                    None if da_duoc => NGHI_429_MAC_DINH,
                    None => NGHI_KHA_NANG,
                };
                tt.kn.insert(k, (da_duoc, bay_gio() + nghi));
            }
            _ => {}
        }
    }

    async fn goi_kha_nang_noi_bo(&self, kn: &str, mut than: ThanGoi) -> Result<PhanHoiTho, LoiApi> {
        let Some(duong) = duong_kha_nang(kn).filter(|_| self.cfg.kha_nang.contains(&kn)) else {
            return Err(LoiApi::new(
                501,
                format!("Module «{}» không hỗ trợ khả năng «{kn}».", self.cfg.id),
                Some("api_error"),
                Some("capability_not_supported"),
            ));
        };
        match &mut than {
            ThanGoi::Json(v) => self.doi_model(v),
            ThanGoi::Tep(yc) => yc.bo_tien_to_model(&self.cfg.tien_to),
        }
        let url_tu_goc = |goc: &str| format!("{goc}/{duong}");
        self.goi_xoay_khoa(kn, &url_tu_goc, None, &than).await.map(|(_, ph)| ph)
    }

    /// Gọi POST tới `url_tu_goc(<base_url đã ghim IP>)`, xoay các khoá đang được dùng việc `kn` theo luật chung (phân loại
    /// bằng mã, 400 chỉ là nghi ngờ tới khi khoá khác được). `tieu_de_khoa`: gửi khoá ở tiêu đề này thay cho `Bearer`.
    /// Trả khoá đã được kèm phản hồi 2xx (việc nhiều bước của module phải hỏi tiếp bằng đúng khoá đó).
    pub(crate) async fn goi_xoay_khoa(
        &self,
        kn: &str,
        url_tu_goc: &(dyn Fn(&str) -> String + Sync),
        tieu_de_khoa: Option<&'static str>,
        than: &ThanGoi,
    ) -> Result<(String, PhanHoiTho), LoiApi> {
        // Dùng đúng tên model sau khi đổi tiền tố, tách sổ theo khả năng.
        let model_kn = match than {
            ThanGoi::Json(v) => v.get("model").and_then(Value::as_str),
            ThanGoi::Tep(yc) => yc.truong_dau("model"),
        }
        .filter(|m| !m.is_empty())
        .map(|m| format!("{kn}\0{m}"));
        let ung_vien = self.khoa_cho_viec(kn, model_kn.as_deref(), bay_gio())?;
        // Viettel AI cho phép xoay khoá đọc văn bản khi nguồn trả 5xx.
        let doc_viettel = self.cfg.id == "viettel-ai" && kn == "noi";
        let gui_lai_an_toan = duong_kha_nang(kn) == Some("embeddings");
        let timeout = self.cfg.timeout_doc;
        let (client, goc) = self.ket_noi(timeout, false).await?;
        let url = url_tu_goc(&goc);
        let nhay_cam = self.chuoi_nhay_cam();
        let mut loi_cuoi: Option<LoiApi> = None;
        let mut loi_429: Option<LoiApi> = None;
        let mut loi_400: Option<LoiApi> = None;
        let mut nghi_ngo: Vec<String> = Vec::new();
        // Khoá nhận 403 chưa phân loại được: chỉ nghỉ (theo việc) khi khoá khác trả 2xx cho cùng việc.
        let mut nghi_403: Vec<String> = Vec::new();
        let mut loi_403: Option<LoiApi> = None;
        let mut da_thu_lai = false;
        let mut so_da_thu = 0_usize;
        let mut so_400 = 0_usize;
        let mut khong_co: Vec<String> = Vec::new();
        for khoa in ung_vien.iter().cloned() {
            so_da_thu += 1;
            let rb = client.post(&url).timeout(timeout);
            let rb = match than {
                ThanGoi::Json(v) => rb.json(v),
                ThanGoi::Tep(yc) => rb.multipart(yc.thanh_form()),
            };
            let rb = self.gan_khoa(rb, &khoa, tieu_de_khoa);
            match rb.send().await {
                Err(e) => {
                    let loi = if e.is_timeout() {
                        LoiApi::new(504, format!("{} không trả lời kịp", self.cfg.ten), Some("api_error"), Some("timeout"))
                    } else {
                        LoiApi::new(502, format!("Không kết nối được {}", self.cfg.ten), Some("api_error"), Some("upstream_unreachable"))
                    };
                    // Nguồn có thể đã nhận và tính phí POST.
                    if !e.is_connect() && !gui_lai_an_toan {
                        return Err(loi);
                    }
                    loi_cuoi = Some(loi);
                }
                Ok(resp) => {
                    let ma = resp.status().as_u16();
                    let kieu = resp.headers().get("content-type").and_then(|v| v.to_str().ok()).map(str::to_string);
                    let retry_after = resp.headers().get("retry-after").and_then(|v| v.to_str().ok()).map(str::to_string);
                    let raw = doc_phan_hoi_co_tran(resp, self.cfg.toi_da_bytes, self.cfg.toi_da_mb, &self.cfg.ten).await?;
                    let khoa_kn = (khoa.clone(), kn.to_string());
                    if (200..300).contains(&ma) {
                        self.danh_dau_viec(&khoa, kn, "ok", None);
                        if let Some(model) = &model_kn {
                            let mut tt = self.khoa_tt();
                            tt.khong_co.remove(&(khoa.clone(), model.clone()));
                            for k in &khong_co {
                                Self::ghi_khong_co(&mut tt, (k.clone(), model.clone()));
                            }
                        }
                        for k in nghi_ngo.iter().chain(&nghi_403) {
                            self.danh_dau_viec(k, kn, "khoa_hong", None);
                        }
                        let kieu = chuyen_tiep_thuan_rs::thuan::lam_sach_content_type(
                            kieu.as_deref().map_or("application/json", |c| c.split(';').next().unwrap_or(c).trim()),
                        );
                        return Ok((khoa, PhanHoiTho { ma, kieu, than: raw, retry_after }));
                    }
                    let mut loi = chuan_hoa_loi_thuong_nguon(ma, &raw, &self.cfg.ten, &nhay_cam);
                    let loai = self.phan_loai(ma, &loi.thong_diep);
                    if loai == "chan_vung"
                        && let Some(goi_y) = self.cfg.goi_y_chan_vung
                        && !loi.thong_diep.contains(goi_y)
                    {
                        loi.thong_diep = format!("{} — {goi_y}", loi.thong_diep);
                    }
                    // 403 không phân loại được: chưa đánh dấu, không ghi đè `loi_cuoi` (xem chat_mo).
                    if loai == "khoa_hong" && ma == 403 {
                        tracing::warn!(module = %self.cfg.id, khoa = %nhan_khoa(&khoa), kn, "khoá nhận 403 cho khả năng này, thử khoá kế trước khi kết luận");
                        nghi_403.push(khoa.clone());
                        loi_403 = Some(loi);
                        continue;
                    }
                    if loai != "het_han_muc" && !(loai == "khong_ro" && ma == 400) {
                        loi_cuoi = Some(clone_loi(&loi));
                    }
                    match loai {
                        "chan_vung" | "yeu_cau_sai" => return Err(loi),
                        "khoa_hong" => {
                            self.danh_dau_viec(&khoa, kn, loai, None);
                            tracing::warn!(module = %self.cfg.id, khoa = %nhan_khoa(&khoa), ma, kn, "khoá bị từ chối khả năng này");
                            continue;
                        }
                        "khong_co_o_khoa" => {
                            // Chỉ ghi khi khoá khác nhận cùng yêu cầu và trả 2xx.
                            khong_co.push(khoa.clone());
                            continue;
                        }
                        "het_han_muc" => {
                            self.danh_dau_viec(&khoa, kn, loai, retry_after.as_deref());
                            loi_429 = Some(loi);
                            continue;
                        }
                        "khong_ro" => {
                            if ma == 404 {
                                khong_co.push(khoa.clone());
                                continue;
                            }
                            let da_duoc = self.khoa_tt().kn.get(&khoa_kn).is_some_and(|x| x.0);
                            if ma == 400 && !da_duoc {
                                so_400 += 1;
                                nghi_ngo.push(khoa.clone());
                                loi_400 = Some(clone_loi(&loi));
                                continue;
                            }
                        }
                        _ => {}
                    }
                    if ma < 500 && loai != "may_chu_loi" {
                        return Err(loi);
                    }
                    if !gui_lai_an_toan && !doc_viettel {
                        // Hết đường vì 503: xét lại một khoá thiếu model ở yêu cầu sau, không gửi lại POST này.
                        if ma == 503 && so_da_thu == ung_vien.len() && let Some(model) = &model_kn {
                            let mut tt = self.khoa_tt();
                            let now = bay_gio();
                            if let Some(k) = self.cfg.khoa.iter().find(|k| {
                                !ung_vien.contains(k)
                                    && tt.kn.get(&((*k).clone(), kn.to_string())).map_or(0.0, |x| x.1) <= now
                                    && !Self::co_model_viec(&tt, k, Some(model), now)
                            }) {
                                tt.khong_co.remove(&(k.clone(), model.clone()));
                            }
                        }
                        return Err(loi);
                    }
                }
            }
            if da_thu_lai {
                break;
            }
            da_thu_lai = true;
        }
        if let Some(loi) = loi_429 {
            nghi_ngo.extend(khong_co);
            nghi_ngo.extend(nghi_403);
            let con = self.con_nghi_viec(kn, model_kn.as_deref(), bay_gio(), &nghi_ngo);
            return Err(loi.voi_tieu_de("Retry-After", con.to_string()));
        }
        // Giữ lỗi 400 gốc khi đối chiếu khoá, không che lỗi mạng hoặc máy chủ.
        if let Some(mut l400) = loi_400 && loi_cuoi.as_ref().is_none_or(|l| l.ma < 500) {
            if so_400 == so_da_thu {
                l400.thong_diep = format!(
                    "{} — {} trả 400 cho mọi khoá đã thử ({}): nếu yêu cầu đúng thì có thể không khoá nào được dùng tính năng này.",
                    l400.thong_diep, self.cfg.ten, so_da_thu
                );
            }
            return Err(l400);
        }
        Err(loi_cuoi
            .or_else(|| loi_403.as_ref().map(|l| self.loi_chan_403(l, nghi_403.len())))
            .unwrap_or_else(|| LoiApi::new(502, format!("Không gọi được {}", self.cfg.ten), Some("api_error"), Some("upstream_unreachable"))))
    }

    /// Lấy danh sách model từ nhà cung cấp (GET /models), dùng khoá đầu tiên đang không nghỉ.
    pub async fn lam_moi_models(&self) -> Result<Vec<ThongTinModel>, LoiApi> {
        let now = bay_gio();
        let khoa = {
            let tt = self.khoa_tt();
            self.cfg.khoa.iter().find(|k| tt.nghi.get(*k).copied().unwrap_or(0.0) <= now).cloned()
        }
        .unwrap_or_default();
        let (client, goc) = self.ket_noi(Duration::from_secs(15), false).await?;
        let rb = self.gan_tieu_de(client.get(format!("{goc}/models")), &khoa);
        let resp = rb.send().await.map_err(|_| {
            LoiApi::new(502, format!("Không kết nối được {}", self.cfg.ten), Some("api_error"), Some("upstream_unreachable"))
        })?;
        let ma = resp.status().as_u16();
        let raw = doc_phan_hoi_co_tran(resp, self.cfg.toi_da_bytes, self.cfg.toi_da_mb, &self.cfg.ten).await?;
        if ma != 200 {
            return Err(chuan_hoa_loi_thuong_nguon(ma, &raw, &self.cfg.ten, &self.chuoi_nhay_cam()));
        }
        let j: Value = serde_json::from_slice(&raw).unwrap_or(Value::Null);
        let Some(data) = j.get("data").and_then(Value::as_array) else {
            return Err(LoiApi::new(502, "trả 200 nhưng không phải danh sách model OpenAI", None, None));
        };
        let mut ds: Vec<ThongTinModel> = data
            .iter()
            .filter_map(|m| m.get("id").and_then(Value::as_str))
            .map(|id| ThongTinModel { id: (self.cfg.doi_id_model)(id), nhan: None, kha_nang: vec!["chat".to_string()], muc: vec![] })
            .collect();
        if !data.is_empty() && ds.is_empty() {
            return Err(LoiApi::new(502, "trả 200 nhưng không phải danh sách model OpenAI", None, None));
        }
        if let Some(nhan) = self.cfg.nhan_model {
            for (id, kn) in nhan(self, &khoa).await {
                match ds.iter_mut().find(|m| m.id == id) {
                    Some(m) => m.kha_nang = kn,
                    None => ds.push(ThongTinModel { id, nhan: None, kha_nang: kn, muc: vec![] }),
                }
            }
        }
        self.khoa_tt().models = Some((bay_gio(), ds.clone()));
        Ok(ds)
    }

    /// Kiểm một khoá bằng `GET /models` thật (không tốn token): `{khoa (che), ok, do_tre_ms, so_model, loi}`.
    pub async fn kiem_khoa(&self, khoa: &str) -> Value {
        let luc = std::time::Instant::now();
        let kq = async {
            let (client, goc) = self.ket_noi(Duration::from_secs(15), false).await?;
            let rb = self.gan_tieu_de(client.get(format!("{goc}/models")), khoa);
            let resp = rb.send().await.map_err(|_| {
                LoiApi::new(502, format!("Không kết nối được {}", self.cfg.ten), Some("api_error"), Some("upstream_unreachable"))
            })?;
            let ma = resp.status().as_u16();
            let raw = doc_phan_hoi_co_tran(resp, self.cfg.toi_da_bytes, self.cfg.toi_da_mb, &self.cfg.ten).await?;
            if ma != 200 {
                return Err(chuan_hoa_loi_thuong_nguon(ma, &raw, &self.cfg.ten, &self.chuoi_nhay_cam()));
            }
            // 200 mà không phải danh sách model thường là trang đăng nhập của proxy, không phải dịch vụ thật.
            serde_json::from_slice::<Value>(&raw)
                .ok()
                .and_then(|j| j.get("data").and_then(Value::as_array).map(Vec::len))
                .ok_or_else(|| LoiApi::new(502, "trả 200 nhưng không phải danh sách model OpenAI", None, None))
        }
        .await;
        let (so_model, loi) = match kq {
            Ok(n) => (n, None),
            Err(e) => (0, Some(e.thong_diep)),
        };
        json!({
            "khoa": nhan_khoa(khoa), "ok": loi.is_none(), "do_tre_ms": luc.elapsed().as_millis() as u64,
            "so_model": so_model, "loi": loi,
        })
    }

    /// Làm mới danh sách model ở nền (nếu đang trong runtime tokio và chưa có lượt nào đang chạy).
    fn lam_moi_models_nen(&self) {
        let Ok(handle) = tokio::runtime::Handle::try_current() else { return };
        {
            let mut tt = self.khoa_tt();
            if tt.dang_lam_moi_models {
                return;
            }
            tt.dang_lam_moi_models = true;
        }
        let Some(me) = self.tu_than.upgrade() else {
            self.khoa_tt().dang_lam_moi_models = false;
            return;
        };
        handle.spawn(async move {
            let kq = me.lam_moi_models().await;
            if let Err(e) = kq {
                tracing::debug!(module = %me.cfg.id, loi = %e.thong_diep, "không lấy được danh sách model");
            }
            me.khoa_tt().dang_lam_moi_models = false;
        });
    }
}

#[cfg(test)]
mod kiem_chuyen_tiep {
    use super::*;
    use axum::Router;
    use axum::http::StatusCode;
    use axum::response::IntoResponse;
    use axum::routing::{get, post};
    use std::sync::atomic::{AtomicUsize, Ordering};

    async fn nguon_gia(app: Router) -> ChuyenTiepOpenai {
        let nghe = tokio::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0)).await.expect("mở nguồn giả");
        let dia_chi = nghe.local_addr().expect("địa chỉ nguồn giả");
        tokio::spawn(async move {
            axum::serve(nghe, app).await.expect("chạy nguồn giả");
        });
        let cfg = CauHinhChuyenTiep {
            id: "nguon-gia".into(),
            ten: "Nguồn giả".into(),
            tien_to: "gia".into(),
            base_url: format!("http://{dia_chi}"),
            khoa: vec!["khoa-gia-0001".into(), "khoa-gia-0002".into()],
            cho_phep_loopback: true,
            timeout_doc: Duration::from_secs(3),
            toi_da_bytes: 1024 * 1024,
            toi_da_mb: 1.0,
            phan_loai: |_, _| None,
            header_them: Vec::new(),
            doi_id_model: str::to_string,
            goi_y_chan_vung: None,
            kha_nang: ["anh"].as_slice().into(),
            video: None,
            nhan_model: None,
        };
        ChuyenTiepOpenai { cfg, tt: Mutex::new(TrangThai::default()), tu_than: Weak::new() }
    }

    #[tokio::test]
    async fn lam_moi_models_khong_co_id_giu_danh_sach_cu() {
        let dem = Arc::new(AtomicUsize::new(0));
        let app = Router::new().route("/models", get(move || {
            let dem = Arc::clone(&dem);
            async move {
                axum::Json(match dem.fetch_add(1, Ordering::SeqCst) {
                    0 => json!({"data": [{"id": "cu"}]}),
                    1 => json!({"data": [{"name": "gia"}, {"id": 123}]}),
                    2 => json!({"data": [{"name": "gia"}, {"id": "moi"}]}),
                    _ => json!({"data": []}),
                })
            }
        }));
        let nguon = nguon_gia(app).await;
        assert!(nguon.lam_moi_models().await.is_ok());
        assert_eq!(nguon.danh_sach_models()[0].id, "cu");
        let loi = nguon.lam_moi_models().await.err().expect("thiếu id");
        assert_eq!(loi.ma, 502);
        assert_eq!(nguon.danh_sach_models()[0].id, "cu");
        assert!(nguon.lam_moi_models().await.is_ok());
        let ds = nguon.danh_sach_models();
        assert_eq!(ds.len(), 1);
        assert_eq!(ds[0].id, "moi");
        assert!(nguon.lam_moi_models().await.is_ok());
        assert!(nguon.danh_sach_models().is_empty());
    }

    #[tokio::test]
    async fn anh_het_gio_sau_khi_nguon_nhan_post_khong_gui_lai() {
        let dem = Arc::new(AtomicUsize::new(0));
        let luot = Arc::clone(&dem);
        let app = Router::new().route("/images/generations", post(move |_: axum::Json<Value>| {
            let luot = Arc::clone(&luot);
            async move {
                luot.fetch_add(1, Ordering::SeqCst);
                tokio::time::sleep(Duration::from_secs(3)).await;
                axum::Json(json!({"data": []}))
            }
        }));
        let mut nguon = nguon_gia(app).await;
        nguon.cfg.timeout_doc = Duration::from_millis(500);
        let than = json!({"model": "gia/ve", "prompt": "hình tròn"});
        let loi = nguon.goi_kha_nang("anh", &than).await.err().expect("hết giờ");
        assert_eq!(loi.ma, 504);
        assert_eq!(dem.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn anh_400_roi_429_giu_loi_han_muc() {
        let dem = Arc::new(AtomicUsize::new(0));
        let luot = Arc::clone(&dem);
        let app = Router::new().route("/images/generations", post(move |_: axum::Json<Value>| {
            let luot = Arc::clone(&luot);
            async move {
                let ma = if luot.fetch_add(1, Ordering::SeqCst) == 0 {
                    StatusCode::BAD_REQUEST
                } else {
                    StatusCode::TOO_MANY_REQUESTS
                };
                (ma, [("retry-after", "30")], axum::Json(json!({"error": {"message": "từ chối"}})))
            }
        }));
        let nguon = nguon_gia(app).await;
        let than = json!({"model": "gia/ve", "prompt": "hình tròn"});
        let loi = nguon.goi_kha_nang("anh", &than).await.err().expect("hết lượt");
        assert_eq!(loi.ma, 429);
        assert!(!loi.thong_diep.contains("trả 400 cho mọi khoá"));
        assert_eq!(dem.load(Ordering::SeqCst), 2);
    }

    #[tokio::test]
    async fn anh_403_roi_429_giu_dung_hen() {
        let dem = Arc::new(AtomicUsize::new(0));
        let luot = Arc::clone(&dem);
        let app = Router::new().route("/images/generations", post(move |_: axum::Json<Value>| {
            let luot = Arc::clone(&luot);
            async move {
                let ma = match luot.fetch_add(1, Ordering::SeqCst) {
                    0 => StatusCode::FORBIDDEN,
                    1 => StatusCode::TOO_MANY_REQUESTS,
                    _ => StatusCode::OK,
                };
                (ma, [("retry-after", "30")], axum::Json(json!({"error": {"message": "từ chối"}})))
            }
        }));
        let nguon = nguon_gia(app).await;
        let than = json!({"model": "gia/ve", "prompt": "hình tròn"});
        let loi = nguon.goi_kha_nang("anh", &than).await.err().expect("hết lượt");
        assert_eq!(loi.ma, 429);
        let giay = loi.tieu_de.iter().find(|(k, _)| k.eq_ignore_ascii_case("retry-after"))
            .expect("có hẹn").1.parse::<u64>().expect("số giây");
        assert!((28..=30).contains(&giay));
        assert!(nguon.goi_kha_nang("anh", &than).await.is_ok());
        assert_eq!(dem.load(Ordering::SeqCst), 3);
    }

    #[tokio::test]
    async fn anh_khoa_moi_429_doc_ngay_http_va_bo_qua_so_sai() {
        for (hen, mong_doi) in [
            ("Sun, 06 Nov 1994 08:49:37 GMT", 1),
            ("-10", NGHI_KHA_NANG as u64),
            ("1.5", NGHI_KHA_NANG as u64),
            ("1e2", NGHI_KHA_NANG as u64),
            ("+10", NGHI_KHA_NANG as u64),
        ] {
            let app = Router::new().route("/images/generations", post(move || async move {
                (StatusCode::TOO_MANY_REQUESTS, [("retry-after", hen)],
                    axum::Json(json!({"error": {"message": "hết lượt"}})))
            }));
            let mut nguon = nguon_gia(app).await;
            nguon.cfg.khoa.truncate(1);
            let than = json!({"model": "gia/ve", "prompt": "hình tròn"});
            let loi = nguon.goi_kha_nang("anh", &than).await.err().expect("hết lượt");
            assert_eq!(loi.ma, 429);
            let giay = loi.tieu_de.iter().find(|(k, _)| k.eq_ignore_ascii_case("retry-after"))
                .expect("có hẹn").1.parse::<u64>().expect("số giây");
            assert!((mong_doi.saturating_sub(2)..=mong_doi).contains(&giay), "{hen}: {giay}");
        }
    }

    #[tokio::test]
    async fn viettel_ai_khoa_moi_429_nghi_theo_retry_after() {
        let dem = Arc::new(AtomicUsize::new(0));
        let luot = Arc::clone(&dem);
        let app = Router::new().route("/audio/speech", post(move |_: axum::Json<Value>| {
            let luot = Arc::clone(&luot);
            async move {
                if luot.fetch_add(1, Ordering::SeqCst) == 0 {
                    return (StatusCode::TOO_MANY_REQUESTS, [("retry-after", "1")],
                        axum::Json(json!({"error": {"message": "hết lượt"}})));
                }
                (StatusCode::OK, [("retry-after", "1")], axum::Json(json!({"data": []})))
            }
        }));
        let mut nguon = nguon_gia(app).await;
        nguon.cfg.id = "viettel-ai".into();
        nguon.cfg.kha_nang = ["noi"].as_slice().into();
        nguon.cfg.khoa.truncate(1);
        let than = json!({"model": "gia/doc", "input": "đọc thử"});
        for _ in 0..2 {
            let loi = nguon.goi_kha_nang("noi", &than).await.err().expect("khoá đang nghỉ");
            assert_eq!(loi.ma, 429);
        }
        assert_eq!(dem.load(Ordering::SeqCst), 1);
        tokio::time::sleep(Duration::from_millis(1100)).await;
        assert!(nguon.goi_kha_nang("noi", &than).await.is_ok());
        assert_eq!(dem.load(Ordering::SeqCst), 2);
    }

    #[tokio::test]
    async fn khoa_moi_429_thieu_hoac_hong_retry_after_nghi_24_gio() {
        for hen in [None, Some("hong")] {
            let dem = Arc::new(AtomicUsize::new(0));
            let luot = Arc::clone(&dem);
            let app = Router::new().route("/images/generations", post(move |_: axum::Json<Value>| {
                let luot = Arc::clone(&luot);
                async move {
                    luot.fetch_add(1, Ordering::SeqCst);
                    let mut r = (StatusCode::TOO_MANY_REQUESTS, axum::Json(json!({"error": {"message": "hết lượt"}}))).into_response();
                    if let Some(hen) = hen {
                        r.headers_mut().insert("retry-after", hen.parse().expect("tiêu đề"));
                    }
                    r
                }
            }));
            let mut nguon = nguon_gia(app).await;
            nguon.cfg.khoa.truncate(1);
            let than = json!({"model": "gia/ve", "prompt": "hình tròn"});
            for _ in 0..2 {
                let loi = nguon.goi_kha_nang("anh", &than).await.err().expect("khoá đang nghỉ");
                assert_eq!(loi.ma, 429);
            }
            assert_eq!(dem.load(Ordering::SeqCst), 1, "thiếu/hỏng Retry-After thì khoá mới không được thử lại ngay");
        }
    }

    #[tokio::test]
    async fn anh_429_den_cham_van_nghi_du_tu_luc_nhan() {
        let dem = Arc::new(AtomicUsize::new(0));
        let luot = Arc::clone(&dem);
        let app = Router::new().route("/images/generations", post(move |_: axum::Json<Value>| {
            let luot = Arc::clone(&luot);
            async move {
                let lan = luot.fetch_add(1, Ordering::SeqCst);
                if lan == 1 {
                    tokio::time::sleep(Duration::from_millis(1200)).await;
                    return (StatusCode::TOO_MANY_REQUESTS, [("retry-after", "1")],
                        axum::Json(json!({"error": {"message": "hết lượt"}})));
                }
                (StatusCode::OK, [("retry-after", "1")], axum::Json(json!({"data": []})))
            }
        }));
        let mut nguon = nguon_gia(app).await;
        nguon.cfg.khoa.truncate(1);
        let than = json!({"model": "gia/ve", "prompt": "hình tròn"});
        assert!(nguon.goi_kha_nang("anh", &than).await.is_ok());
        for _ in 0..2 {
            let loi = nguon.goi_kha_nang("anh", &than).await.err().expect("khoá đang nghỉ");
            assert_eq!(loi.ma, 429);
        }
        assert_eq!(dem.load(Ordering::SeqCst), 2);
    }

    #[tokio::test]
    async fn anh_429_roi_het_gio_sau_khi_nhan_post_tra_504() {
        let dem = Arc::new(AtomicUsize::new(0));
        let luot = Arc::clone(&dem);
        let app = Router::new().route("/images/generations", post(move |_: axum::Json<Value>| {
            let luot = Arc::clone(&luot);
            async move {
                if luot.fetch_add(1, Ordering::SeqCst) == 0 {
                    return (StatusCode::TOO_MANY_REQUESTS, axum::Json(json!({"error": {"message": "hết lượt"}})));
                }
                tokio::time::sleep(Duration::from_secs(3)).await;
                (StatusCode::OK, axum::Json(json!({"data": []})))
            }
        }));
        let mut nguon = nguon_gia(app).await;
        nguon.cfg.timeout_doc = Duration::from_millis(500);
        let than = json!({"model": "gia/ve", "prompt": "hình tròn"});
        let loi = nguon.goi_kha_nang("anh", &than).await.err().expect("hết giờ");
        assert_eq!(loi.ma, 504);
        assert_eq!(dem.load(Ordering::SeqCst), 2);
    }

    #[tokio::test]
    async fn anh_503_khong_gui_lai_bang_khoa_ke() {
        let dem = Arc::new(AtomicUsize::new(0));
        let luot = Arc::clone(&dem);
        let app = Router::new().route("/images/generations", post(move |_: axum::Json<Value>| {
            let luot = Arc::clone(&luot);
            async move {
                luot.fetch_add(1, Ordering::SeqCst);
                (StatusCode::SERVICE_UNAVAILABLE, axum::Json(json!({"error": {"message": "tạm lỗi"}})))
            }
        }));
        let nguon = nguon_gia(app).await;
        let than = json!({"model": "gia/ve", "prompt": "hình tròn"});
        let loi = nguon.goi_kha_nang("anh", &than).await.err().expect("nguồn trả lỗi");
        assert_eq!(loi.ma, 503);
        assert_eq!(dem.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn anh_502_khong_gui_lai_bang_khoa_ke() {
        let dem = Arc::new(AtomicUsize::new(0));
        let luot = Arc::clone(&dem);
        let app = Router::new().route("/images/generations", post(move |_: axum::Json<Value>| {
            let luot = Arc::clone(&luot);
            async move {
                luot.fetch_add(1, Ordering::SeqCst);
                (StatusCode::BAD_GATEWAY, axum::Json(json!({"error": {"message": "tạm lỗi"}})))
            }
        }));
        let nguon = nguon_gia(app).await;
        let than = json!({"model": "gia/ve", "prompt": "hình tròn"});
        let loi = nguon.goi_kha_nang("anh", &than).await.err().expect("nguồn trả lỗi");
        assert_eq!(loi.ma, 502);
        assert_eq!(dem.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn post_nhan_502_khong_gui_lai() {
        let dem = Arc::new(AtomicUsize::new(0));
        let luot = Arc::clone(&dem);
        let app = Router::new().route("/audio/speech", post(move || {
            let luot = Arc::clone(&luot);
            async move {
                luot.fetch_add(1, Ordering::SeqCst);
                (StatusCode::BAD_GATEWAY, axum::Json(json!({"error": {"message": "tạm lỗi"}})))
            }
        }));
        let mut nguon = nguon_gia(app).await;
        nguon.cfg.kha_nang = ["noi"].as_slice().into();
        let than = json!({"input": "đọc thử"});
        let loi = nguon.goi_kha_nang("noi", &than).await.err().expect("nguồn trả lỗi");
        assert_eq!(loi.ma, 502);
        assert_eq!(dem.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn anh_khoa_moi_429_nghi_theo_hen() {
        let app = Router::new().route("/images/generations", post(|| async {
            (StatusCode::TOO_MANY_REQUESTS, [("retry-after", "5")],
                axum::Json(json!({"error": {"message": "hết lượt"}})))
        }));
        let mut nguon = nguon_gia(app).await;
        nguon.cfg.khoa.truncate(1);
        let than = json!({"model": "gia/ve", "prompt": "hình tròn"});
        let loi = nguon.goi_kha_nang("anh", &than).await.err().expect("hết lượt");
        assert_eq!(loi.ma, 429);
        let loi = nguon.goi_kha_nang("anh", &than).await.err().expect("đang nghỉ");
        assert_eq!(loi.ma, 429);
        assert!(loi.thong_diep.contains("sau 5 s") || loi.thong_diep.contains("sau 4 s"));
    }

    #[tokio::test]
    async fn anh_404_va_429_giu_hen_ca_hai_thu_tu() {
        use axum::response::IntoResponse;

        for dau_404 in [true, false] {
            let dem = Arc::new(AtomicUsize::new(0));
            let luot = Arc::clone(&dem);
            let app = Router::new().route("/images/generations", post(move || {
                let luot = Arc::clone(&luot);
                async move {
                    if (luot.fetch_add(1, Ordering::SeqCst) == 0) == dau_404 {
                        (StatusCode::NOT_FOUND, axum::Json(json!({"error": {"message": "thiếu model"}}))).into_response()
                    } else {
                        (StatusCode::TOO_MANY_REQUESTS, [("retry-after", "30")],
                            axum::Json(json!({"error": {"message": "hết lượt"}}))).into_response()
                    }
                }
            }));
            let mut nguon = nguon_gia(app).await;
            nguon.cfg.phan_loai = |ma, _| (ma == 404).then_some("khong_co_o_khoa");
            let than = json!({"model": "gia/ve", "prompt": "hình tròn"});
            let loi = nguon.goi_kha_nang("anh", &than).await.err().expect("hết lượt");
            assert_eq!(loi.ma, 429);
            let ph = loi.into_response();
            let giay = ph.headers()["retry-after"].to_str().expect("chuỗi").parse::<u64>().expect("số giây");
            assert!((28..=30).contains(&giay));
            assert_eq!(dem.load(Ordering::SeqCst), 2);
        }
    }

    #[tokio::test]
    async fn anh_bo_qua_model_thieu_khi_tinh_hen() {
        let dem = Arc::new(AtomicUsize::new(0));
        let luot = Arc::clone(&dem);
        let app = Router::new().route("/images/generations", post(move || {
            let luot = Arc::clone(&luot);
            async move {
                let ma = match luot.fetch_add(1, Ordering::SeqCst) {
                    0 => StatusCode::NOT_FOUND,
                    1 => StatusCode::OK,
                    _ => StatusCode::TOO_MANY_REQUESTS,
                };
                (ma, [("retry-after", "30")], axum::Json(json!({"data": []})))
            }
        }));
        let mut nguon = nguon_gia(app).await;
        nguon.cfg.phan_loai = |ma, _| (ma == 404).then_some("khong_co_o_khoa");
        let than = json!({"model": "gia/ve", "prompt": "hình tròn"});
        assert!(nguon.goi_kha_nang("anh", &than).await.is_ok());
        let loi = nguon.goi_kha_nang("anh", &than).await.err().expect("hết lượt");
        assert_eq!(loi.ma, 429);
        let loi = nguon.goi_kha_nang("anh", &than).await.err().expect("đang nghỉ");
        assert_eq!(loi.ma, 429);
        assert!((28..=30).any(|s| loi.thong_diep.contains(&format!("sau {s} s"))));
        assert_eq!(dem.load(Ordering::SeqCst), 3);
    }

    #[tokio::test]
    async fn anh_503_luot_sau_xet_lai_khoa_tung_thieu_model() {
        let dem = Arc::new(AtomicUsize::new(0));
        let luot = Arc::clone(&dem);
        let app = Router::new().route("/images/generations", post(move |h: axum::http::HeaderMap| {
            let luot = Arc::clone(&luot);
            async move {
                let lan = luot.fetch_add(1, Ordering::SeqCst);
                let ma = if lan == 0 {
                    StatusCode::NOT_FOUND
                } else if lan >= 2 && h["authorization"] == "Bearer khoa-gia-0002" {
                    StatusCode::SERVICE_UNAVAILABLE
                } else {
                    StatusCode::OK
                };
                (ma, axum::Json(json!({"data": []})))
            }
        }));
        let mut nguon = nguon_gia(app).await;
        nguon.cfg.phan_loai = |ma, _| (ma == 404).then_some("khong_co_o_khoa");
        let than = json!({"model": "gia/ve", "prompt": "hình tròn"});
        assert!(nguon.goi_kha_nang("anh", &than).await.is_ok());
        let loi = nguon.goi_kha_nang("anh", &than).await.err().expect("nguồn lỗi");
        assert_eq!(loi.ma, 503);
        assert_eq!(dem.load(Ordering::SeqCst), 3);
        assert!(nguon.goi_kha_nang("anh", &than).await.is_ok());
        assert_eq!(dem.load(Ordering::SeqCst), 4);
    }

    #[tokio::test]
    async fn anh_400_va_404_giu_loi_400_goc() {
        let dem = Arc::new(AtomicUsize::new(0));
        let app = Router::new().route("/images/generations", post(move || {
            let dem = Arc::clone(&dem);
            async move {
                if dem.fetch_add(1, Ordering::SeqCst) == 0 {
                    (StatusCode::BAD_REQUEST, axum::Json(json!({"error": {"message": "lỗi giả"}})))
                } else {
                    (StatusCode::NOT_FOUND, axum::Json(json!({"error": {"message": "thiếu model"}})))
                }
            }
        }));
        let mut nguon = nguon_gia(app).await;
        nguon.cfg.phan_loai = |ma, _| match ma {
            400 => Some("khong_ro"),
            404 => Some("khong_co_o_khoa"),
            _ => None,
        };
        let than = json!({"model": "gia/ve", "prompt": "hình tròn"});
        let loi = nguon.goi_kha_nang("anh", &than).await.err().expect("yêu cầu lỗi");
        assert_eq!(loi.ma, 400);
        assert!(loi.thong_diep.contains("lỗi giả"));
        assert!(!loi.thong_diep.contains("mọi khoá"));
    }

    #[tokio::test]
    async fn chat_401_het_nghi_truoc_429_van_hen_theo_han_muc() {
        let app = Router::new().route("/chat/completions", post(|h: axum::http::HeaderMap| async move {
            let ma = if h["authorization"] == "Bearer khoa-gia-0001" {
                StatusCode::UNAUTHORIZED
            } else {
                StatusCode::TOO_MANY_REQUESTS
            };
            (ma, [("retry-after", "30")], axum::Json(json!({"error": {"message": "từ chối"}})))
        }));
        let nguon = nguon_gia(app).await;
        let than = json!({"model": "gia/chat", "messages": [{"role": "user", "content": "thử"}]});
        let loi = nguon.chat(&than, false).await.err().expect("hết lượt");
        assert_eq!(loi.ma, 429);
        // Khoá bị từ chối đã nghỉ gần hết một giờ.
        nguon.khoa_tt().nghi.insert("khoa-gia-0001".into(), bay_gio() + 5.0);
        let loi = nguon.chat(&than, false).await.err().expect("đang nghỉ");
        assert_eq!(loi.ma, 429);
        assert!((28..=30).any(|s| loi.thong_diep.contains(&format!("sau {s} s"))));
    }

    #[tokio::test]
    async fn anh_400_va_403_giu_loi_400_goc() {
        let dem = Arc::new(AtomicUsize::new(0));
        let app = Router::new().route("/images/generations", post(move || {
            let dem = Arc::clone(&dem);
            async move {
                if dem.fetch_add(1, Ordering::SeqCst) == 0 {
                    (StatusCode::BAD_REQUEST, axum::Json(json!({"error": {"message": "lỗi giả"}})))
                } else {
                    (StatusCode::FORBIDDEN, axum::Json(json!({"error": {"message": "từ chối"}})))
                }
            }
        }));
        let mut nguon = nguon_gia(app).await;
        nguon.cfg.phan_loai = |ma, _| match ma {
            400 => Some("khong_ro"),
            403 => Some("khoa_hong"),
            _ => None,
        };
        let than = json!({"model": "gia/ve", "prompt": "hình tròn"});
        let loi = nguon.goi_kha_nang("anh", &than).await.err().expect("nguồn từ chối");
        assert_eq!(loi.ma, 400);
        assert!(loi.thong_diep.contains("lỗi giả"));
        assert!(!loi.thong_diep.contains("mọi khoá"));
    }

    #[tokio::test]
    async fn anh_400_va_401_giu_loi_400_goc() {
        let dem = Arc::new(AtomicUsize::new(0));
        let app = Router::new().route("/images/generations", post(move || {
            let dem = Arc::clone(&dem);
            async move {
                if dem.fetch_add(1, Ordering::SeqCst) == 0 {
                    (StatusCode::BAD_REQUEST, axum::Json(json!({"error": {"message": "lỗi giả"}})))
                } else {
                    (StatusCode::UNAUTHORIZED, axum::Json(json!({"error": {"message": "từ chối"}})))
                }
            }
        }));
        let mut nguon = nguon_gia(app).await;
        nguon.cfg.phan_loai = |ma, _| (ma == 400).then_some("khong_ro");
        let than = json!({"model": "gia/ve", "prompt": "hình tròn"});
        let loi = nguon.goi_kha_nang("anh", &than).await.err().expect("nguồn từ chối");
        assert_eq!(loi.ma, 400);
        assert!(loi.thong_diep.contains("lỗi giả"));
        assert!(!loi.thong_diep.contains("mọi khoá"));
    }

    #[tokio::test]
    async fn anh_thieu_model_chi_bo_qua_dung_cap_sau_khi_doi_chieu() {
        let dem = Arc::new(AtomicUsize::new(0));
        let luot = Arc::clone(&dem);
        let app = Router::new().route("/images/generations", post(move |h: axum::http::HeaderMap, axum::Json(v): axum::Json<Value>| {
            let luot = Arc::clone(&luot);
            async move {
                luot.fetch_add(1, Ordering::SeqCst);
                if v["model"] == "sai" || (v["model"] == "ve" && h["authorization"] == "Bearer khoa-gia-0001") {
                    (StatusCode::NOT_FOUND, axum::Json(json!({"error": {"message": "thiếu model"}})))
                } else {
                    (StatusCode::OK, axum::Json(json!({"data": []})))
                }
            }
        }));
        let mut nguon = nguon_gia(app).await;
        nguon.cfg.phan_loai = |ma, _| (ma == 404).then_some("khong_co_o_khoa");
        let sai = json!({"model": "gia/sai", "prompt": "hình tròn"});
        let ve = json!({"model": "gia/ve", "prompt": "hình tròn"});
        let khac = json!({"model": "gia/khac", "prompt": "hình tròn"});
        let loi = nguon.goi_kha_nang("anh", &sai).await.err().expect("không có model");
        assert_eq!(loi.ma, 404);
        assert!(nguon.khoa_tt().khong_co.is_empty());
        assert_eq!(dem.load(Ordering::SeqCst), 2);
        assert!(nguon.goi_kha_nang("anh", &khac).await.is_ok());
        assert!(nguon.goi_kha_nang("anh", &ve).await.is_ok());
        assert_eq!(dem.load(Ordering::SeqCst), 5);
        assert!(nguon.goi_kha_nang("anh", &ve).await.is_ok());
        assert!(nguon.goi_kha_nang("anh", &ve).await.is_ok());
        assert_eq!(dem.load(Ordering::SeqCst), 7);
        assert!(nguon.goi_kha_nang("anh", &khac).await.is_ok());
        assert!(nguon.goi_kha_nang("anh", &khac).await.is_ok());
        assert_eq!(dem.load(Ordering::SeqCst), 9);
    }

    #[tokio::test]
    async fn chat_tung_chay_gap_404_khong_ro_thi_doi_chieu_khoa_ke() {
        let dem = Arc::new(AtomicUsize::new(0));
        let luot = Arc::clone(&dem);
        let app = Router::new().route("/chat/completions", post(move || {
            let luot = Arc::clone(&luot);
            async move {
                if luot.fetch_add(1, Ordering::SeqCst) == 2 {
                    (StatusCode::NOT_FOUND, axum::Json(json!({"error": {"message": "chưa rõ"}})))
                } else {
                    (StatusCode::OK, axum::Json(json!({"choices": []})))
                }
            }
        }));
        let mut nguon = nguon_gia(app).await;
        nguon.cfg.phan_loai = |ma, _| (ma == 404).then_some("khong_ro");
        let than = json!({"model": "gia/hoi", "messages": [{"role": "user", "content": "thử"}]});
        for _ in 0..3 {
            assert!(nguon.chat(&than, false).await.is_ok());
        }
        assert_eq!(dem.load(Ordering::SeqCst), 4);
    }

    #[tokio::test]
    async fn lam_moi_models_sai_dang_tra_502_va_giu_danh_sach_cu() {
        let dem = Arc::new(AtomicUsize::new(0));
        let app = Router::new().route("/models", get(move || {
            let dem = Arc::clone(&dem);
            async move {
                match dem.fetch_add(1, Ordering::SeqCst) {
                    0 => r#"{"data":[{"id":"model-gia"}]}"#,
                    1 => "<html>Đăng nhập</html>",
                    _ => r#"{"data":{}}"#,
                }
            }
        }));
        let nguon = nguon_gia(app).await;
        let ds = nguon.lam_moi_models().await.ok().expect("danh sách đầu");
        assert_eq!(ds.len(), 1);
        assert_eq!(ds[0].id, "model-gia");
        let cu = nguon.danh_sach_models();
        assert_eq!(cu.len(), 1);
        for _ in 0..2 {
            let loi = nguon.lam_moi_models().await.err().expect("danh sách sai dạng");
            assert_eq!(loi.ma, 502);
            let ds = nguon.danh_sach_models();
            assert_eq!(ds.len(), 1);
            assert_eq!(ds[0].id, cu[0].id);
        }
    }
}

/// Kết nối đã kiểm SSRF, ghim IP vừa phân giải (chống DNS rebinding).
pub(crate) async fn ket_noi_ghim(
    base_url: &str,
    ten: &str,
    cho_phep_loopback: bool,
    timeout: Duration,
    luong: bool,
) -> Result<(reqwest::Client, String), LoiApi> {
    let (url, host, port, ip) = kiem_va_phan_giai_url(base_url, cho_phep_loopback)
        .await
        .map_err(|_| {
            LoiApi::new(
                502,
                format!("{ten}: đích trỏ vào dải bị chặn lúc kết nối"),
                Some("api_error"),
                Some("ssrf_blocked"),
            )
        })?;
    let mut b = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(TIMEOUT_KET_NOI);
    // Luồng: giới hạn khoảng IM LẶNG giữa hai lần đọc, không giới hạn cả lượt — câu trả lời dài không bị cắt ngang.
    b = if luong { b.read_timeout(timeout) } else { b.timeout(timeout) };
    if host.parse::<IpAddr>().is_err() {
        b = b.resolve(&host, SocketAddr::new(ip, port));
    }
    let client = b.build().map_err(|_| {
        LoiApi::new(
            502,
            format!("Không khởi tạo được kết nối tới {ten}"),
            Some("api_error"),
            Some("upstream_unreachable"),
        )
    })?;
    Ok((client, url.as_str().trim_end_matches('/').to_string()))
}

pub(crate) fn clone_loi(l: &LoiApi) -> LoiApi {
    LoiApi {
        ma: l.ma,
        thong_diep: l.thong_diep.clone(),
        loai: l.loai.clone(),
        code: l.code.clone(),
        tieu_de: l.tieu_de.clone(),
    }
}

/// Retry-After là số giây nguyên không âm hoặc ngày HTTP.
fn giay_retry_after(retry_after: Option<&str>) -> Option<f64> {
    let s = retry_after?.trim();
    let giay = if !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()) {
        s.parse::<f64>().ok()?
    } else {
        ngay_http(s)? - bay_gio()
    };
    Some(giay.clamp(1.0, NGHI_429_TRAN))
}

/// Ba dạng ngày HTTP: IMF-fixdate, RFC 850 và asctime.
pub(crate) fn ngay_http(s: &str) -> Option<f64> {
    fn so(s: &str, dai: usize) -> Option<i64> {
        if s.len() != dai || !s.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        s.parse().ok()
    }

    fn dau_nam(nam: i64) -> i64 {
        let n = nam - 1;
        365 * n + n / 4 - n / 100 + n / 400
    }

    let phan: Vec<_> = s.split(' ').collect();
    let (thu, ngay, thang, nam, gio) = match phan.as_slice() {
        [thu, ngay, thang, nam, gio, "GMT"] => {
            (thu.strip_suffix(',')?, so(ngay, 2)?, *thang, so(nam, 4)?, *gio)
        }
        [thu, ngay_thang, gio, "GMT"] => {
            let thu = match thu.strip_suffix(',')? {
                "Monday" => "Mon",
                "Tuesday" => "Tue",
                "Wednesday" => "Wed",
                "Thursday" => "Thu",
                "Friday" => "Fri",
                "Saturday" => "Sat",
                "Sunday" => "Sun",
                _ => return None,
            };
            let (ngay, con) = ngay_thang.split_once('-')?;
            let (thang, nam) = con.split_once('-')?;
            let hom_nay = dau_nam(1970) + bay_gio() as i64 / 86400;
            let mut nam = 2000 + so(nam, 2)?;
            while dau_nam(nam - 50) > hom_nay {
                nam -= 100;
            }
            while dau_nam(nam + 51) <= hom_nay {
                nam += 100;
            }
            (thu, so(ngay, 2)?, thang, nam, *gio)
        }
        [thu, thang, ngay, gio, nam] => (*thu, so(ngay, 2)?, *thang, so(nam, 4)?, *gio),
        [thu, thang, "", ngay, gio, nam] => (*thu, so(ngay, 1)?, *thang, so(nam, 4)?, *gio),
        _ => return None,
    };
    let thang = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"]
        .iter().position(|t| *t == thang)?;
    let nhuan = nam % 4 == 0 && (nam % 100 != 0 || nam % 400 == 0);
    let so_ngay = [31, if nhuan { 29 } else { 28 }, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31];
    if nam == 0 || !(1..=so_ngay[thang]).contains(&ngay) {
        return None;
    }
    let ngay = dau_nam(nam) + so_ngay[..thang].iter().sum::<i64>() + ngay - 1;
    if ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"][(ngay % 7) as usize] != thu {
        return None;
    }
    let (gio, con) = gio.split_once(':')?;
    let (phut, giay) = con.split_once(':')?;
    let (gio, phut, giay) = (so(gio, 2)?, so(phut, 2)?, so(giay, 2)?);
    if gio > 23 || phut > 59 || giay > 59 {
        return None;
    }
    Some(((ngay - dau_nam(1970)) * 86400 + gio * 3600 + phut * 60 + giay) as f64)
}

/// Vị trí ngay SAU sự kiện trọn vẹn cuối cùng trong `dem` (dòng trống kết thúc, LF hoặc CRLF); chỉ dò từ `tu`.
fn cuoi_su_kien(dem: &[u8], tu: usize) -> Option<usize> {
    (tu..dem.len()).rev().find_map(|i| {
        let truoc = &dem[..i];
        (dem[i] == b'\n' && (truoc.ends_with(b"\n") || truoc.ends_with(b"\n\r"))).then_some(i + 1)
    })
}

struct DangChay {
    resp: reqwest::Response,
    dem: Vec<u8>,
    da_nhan: usize,
    co_tool: BTreeSet<i64>,
}

fn cuoi_done(dem: &[u8]) -> Option<usize> {
    let mut du_lieu = None;
    let mut het = 0;
    for dong in dem.split_inclusive(|b| *b == b'\n') {
        het += dong.len();
        let Some(dong) = dong.strip_suffix(b"\n") else { break };
        let dong = dong.strip_suffix(b"\r").unwrap_or(dong);
        if dong.is_empty() {
            if du_lieu == Some(true) {
                return Some(het);
            }
            du_lieu = None;
        } else if let Some(v) = dong.strip_prefix(b"data:") {
            let v = v.strip_prefix(b" ").unwrap_or(v);
            du_lieu = Some(du_lieu.is_none() && v == b"[DONE]");
        } else if dong == b"data" {
            du_lieu = Some(false);
        }
    }
    None
}

/// Phản hồi SSE của nguồn → luồng, mỗi phần tử là một hay nhiều SỰ KIỆN trọn vẹn (đã chuẩn hoá `finish_reason` khi có
/// gọi công cụ). Nguồn đứt, im quá lâu hoặc vượt trần: bỏ sự kiện dở, gửi một sự kiện lỗi rồi đóng, KHÔNG gửi
/// `[DONE]` — khách phân biệt được câu trả lời dở với câu trả lời đủ.
pub(crate) fn luong_sse(resp: reqwest::Response, tran: usize, ten: String) -> LuongByte {
    let dau = DangChay { resp, dem: Vec::new(), da_nhan: 0, co_tool: BTreeSet::new() };
    Box::pin(futures_util::stream::unfold(Some(dau), move |tt| {
        let ten = ten.clone();
        async move {
            let mut c = tt?;
            let ly_do = loop {
                match c.resp.chunk().await {
                    Ok(Some(khuc)) => {
                        c.da_nhan = c.da_nhan.saturating_add(khuc.len());
                        if c.da_nhan > tran {
                            break "phản hồi vượt trần dung lượng";
                        }
                        let tu = c.dem.len();
                        c.dem.extend_from_slice(&khuc);
                        if let Some(het) = cuoi_su_kien(&c.dem, tu) {
                            if let Some(xong) = cuoi_done(&c.dem[..het]) {
                                let ra = chuan_hoa_khuc_stream(&c.dem[..xong], &mut c.co_tool);
                                return Some((Ok(ra.into()), None));
                            }
                            let du = c.dem.split_off(het);
                            let ra = chuan_hoa_khuc_stream(&c.dem, &mut c.co_tool);
                            c.dem = du;
                            return Some((Ok(ra.into()), Some(c)));
                        }
                    }
                    Ok(None) => break "luồng kết thúc trước [DONE]",
                    Err(e) if e.is_timeout() => break "im lặng quá lâu giữa chừng",
                    Err(_) => break "luồng đứt giữa chừng",
                }
            };
            tracing::warn!(nguon = %ten, ly_do, "stream chat dừng sớm");
            let loi = json!({"error": {
                "message": format!("{ten}: {ly_do}"), "type": "api_error", "code": "stream_interrupted"
            }});
            Some((Ok(format!("data: {loi}\n\n").into()), None))
        }
    }))
}

impl NhaCungCapChat for ChuyenTiepOpenai {
    /// Chuyển nguyên `response_format` tới API chuẩn OpenAI của nguồn.
    fn bao_dam_response_format(&self, _model: &str) -> bool {
        true
    }

    fn cong_cu_goc(&self, _model: &str) -> bool {
        true
    }

    fn id(&self) -> &str {
        &self.cfg.id
    }

    fn ten(&self) -> &str {
        &self.cfg.ten
    }

    fn tien_to(&self) -> &str {
        &self.cfg.tien_to
    }

    fn cung_cap(&self) -> Vec<String> {
        std::iter::once("chat")
            .chain(self.cfg.kha_nang.iter().copied())
            .map(str::to_string)
            .collect()
    }

    fn danh_sach_models(&self) -> Vec<ThongTinModel> {
        let (ds, cu) = {
            let tt = self.khoa_tt();
            match &tt.models {
                Some((luc, ds)) => (ds.clone(), bay_gio() - luc > DEM_MODELS_GIAY),
                None => (Vec::new(), true),
            }
        };
        if cu {
            self.lam_moi_models_nen();
        }
        ds
    }

    fn chat<'a>(&'a self, than: &'a Value, stream: bool) -> BoxFutureChat<'a> {
        Box::pin(async move { self.chat_noi_bo(than.clone(), stream).await })
    }

    fn chat_luong<'a>(&'a self, than: &'a Value) -> BoxFutureLuong<'a> {
        Box::pin(async move {
            let resp = self.chat_mo(than.clone(), true).await?;
            Ok(KetQuaLuong::Luong(luong_sse(resp, self.cfg.toi_da_bytes, self.cfg.ten.clone())))
        })
    }

    fn goi_kha_nang<'a>(&'a self, kha_nang: &'a str, than: &'a Value) -> BoxFutureTho<'a> {
        if let Some(lam) = self.cfg.video.filter(|_| kha_nang == "video" && self.cfg.kha_nang.contains(&"video")) {
            return lam(self, than);
        }
        Box::pin(async move { self.goi_kha_nang_noi_bo(kha_nang, ThanGoi::Json(than.clone())).await })
    }

    fn goi_kha_nang_tep<'a>(&'a self, kha_nang: &'a str, yc: &'a YeuCauTep) -> BoxFutureTho<'a> {
        Box::pin(async move { self.goi_kha_nang_noi_bo(kha_nang, ThanGoi::Tep(yc.clone())).await })
    }

    fn trang_thai_suc_khoe(&self) -> Option<Value> {
        let now = bay_gio();
        let tt = self.khoa_tt();
        let khoa: Vec<Value> = self
            .cfg
            .khoa
            .iter()
            .map(|k| {
                let den = tt.nghi.get(k).copied().unwrap_or(0.0);
                json!({
                    "khoa": nhan_khoa(k),
                    "dang_nghi": den > now,
                    "nghi_con_giay": if den > now { (den - now).ceil() as i64 } else { 0 },
                    "ma_nghi": tt.nghi_ma.get(k),
                })
            })
            .collect();
        Some(json!({ "khoa": khoa, "so_model": tt.models.as_ref().map(|(_, d)| d.len()) }))
    }
}

#[cfg(test)]
mod tests {
    use super::cuoi_su_kien;

    #[test]
    fn cuoi_su_kien_nhan_lf_crlf_va_ranh_gioi_nam_giua_hai_khuc() {
        assert_eq!(cuoi_su_kien(b"data: a\n\ndata: b", 0), Some(9));
        assert_eq!(cuoi_su_kien(b"data: a\r\n\r\ndata: b", 0), Some(11));
        assert_eq!(cuoi_su_kien(b"data: a\n\ndata: b\n\n", 0), Some(18));
        assert_eq!(cuoi_su_kien(b"data: a\n\n", 8), Some(9), "khúc mới chỉ có dòng trống");
        assert_eq!(cuoi_su_kien(b"data: a\n", 0), None);
    }
}
