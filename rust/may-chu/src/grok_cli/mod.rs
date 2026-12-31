//! Grok bằng Grok CLI chính hãng của xAI (`grok agent stdio`), dùng được với tài khoản miễn phí.
//!
//! Người dùng duyệt mã một lần trên trang xAI; CLI tự giữ và tự làm mới phiên. Mỗi lượt chat là một tiến trình CLI thật không
//! có công cụ nào, chạy trong thư mục tạm xoá ngay khi xong. xAI chỉ cho mỗi tài khoản miễn phí vài lượt cùng lúc nên mỗi tài
//! khoản chạy từng lượt một.
//!
//! Hạn mức: xAI cho biết gói và chu kỳ (`x.ai/billing`); phần trăm đã dùng chỉ có ở gói trả tiền nên không có thì không bịa.
//! Hết lượt nhận bằng mã lỗi, nghỉ tới đầu chu kỳ sau rồi đổi tài khoản trước byte đầu tiên.

use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, Weak};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use futures_util::StreamExt;
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use tokio::sync::OwnedMutexGuard;

use crate::be_tai_khoan::{Be, LyDo, NghiViec, TOI_DA_MOI_LOAI};
use crate::cau_hinh::CauHinh;
use crate::crypto::BoGiaiMaKhoa;
use crate::kho;
use crate::loi::LoiApi;
use crate::model_theo_tk::ModelTheoTk;
use crate::nha_cung_cap::{
    BoxFutureChat, BoxFutureLienKet, BoxFutureLuong, BoxFutureMo, BoxFutureNhan, KetQuaLuong, LienKetTaiKhoan, MaLienKet, NhaCungCapChat, PhanHoiChat, SoNhaCungCap,
    ThongTinModel, TienDoLienKet,
};

mod tien_trinh;
use tien_trinh::{Acp, Hong, Su};

const ID: &str = "grok-cli";
const TEN: &str = "Grok CLI";
const THU_MUC: &str = "bi_mat/mo-dun/grok-cli";
const TEP_TAI_KHOAN: &str = "bi_mat/mo-dun/grok-cli/tai_khoan.json";
const DEM_MODELS_GIAY: u64 = 3600;
const HOI_LAI_MODELS_GIAY: u64 = 60;
const DEM_HAN_MUC_GIAY: u64 = 600;
const HAN_MA_GIAY: u64 = 10 * 60;
/// Trang xAI báo xong rồi mà CLI chưa nhận phiên thì chờ thêm chừng này: CLI hỏi lại vài giây một lần.
const CHO_NHAN_GIAY: u32 = 40;
/// `GROK_CLI_BIN` đặt giá trị này là không dùng Grok CLI và không tải về.
const TAT: &str = "tat";
/// Chờ một tài khoản đang bận trả lời xong lượt trước.
const CHO_RANH: Duration = Duration::from_secs(120);

fn bay_gio() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

fn loi(ma: u16, tin: impl Into<String>, code: &str) -> LoiApi {
    let loai = if ma < 500 && ma != 429 { "invalid_request_error" } else { "api_error" };
    LoiApi::new(ma, tin, Some(loai), Some(code))
}

/// Một tài khoản. `email` cũng là mã trong bể.
#[derive(Clone)]
struct TaiKhoan {
    email: String,
    /// xAI không còn nhận phiên; chỉ duyệt lại mới dùng tiếp được.
    chet: bool,
    /// Lượng w2a đã dùng trong chu kỳ hiện tại, đếm từ `usage` xAI trả: {den, luot, token}.
    dung: Value,
    khoa: Arc<tokio::sync::Mutex<()>>,
}

#[derive(Default)]
struct TrangThai {
    ds: Vec<TaiKhoan>,
    be: Be,
    /// Email → {goi, chu_ky_den, da_dung_pct, luc_do}.
    han_muc: HashMap<String, Value>,
    models: ModelTheoTk,
    dang_lam_moi_models: bool,
    /// Email → (số hiệu lượt, tiến độ).
    lien_ket: HashMap<String, (u64, TienDoLienKet)>,
}

pub struct GrokCli {
    cau_hinh: CauHinh,
    goc: PathBuf,
    bin: Option<PathBuf>,
    tt: Mutex<TrangThai>,
    xin_ma: tokio::sync::Mutex<()>,
    tu_than: Weak<Self>,
}

/// Luôn đăng ký để liên kết được tài khoản đầu tiên; chưa có tài khoản thì ẩn. Kho hỏng thì KHÔNG chạy để không ghi đè.
pub fn dang_ky(cau_hinh: &CauHinh, bo_giai_ma: &dyn BoGiaiMaKhoa, so: &SoNhaCungCap) {
    if cau_hinh.grok_cli_bin.as_deref() == Some(Path::new(TAT)) {
        return;
    }
    let doc = kho::doc_tep_bi_mat_rel_json(cau_hinh, TEP_TAI_KHOAN, bo_giai_ma)
        .and_then(|k| Ok((k.unwrap_or(Value::Null), kho::duong_an_toan_trong_goc(&cau_hinh.data_dir, THU_MUC)?)));
    let (luu, goc) = match doc {
        Ok(v) => v,
        Err(e) => {
            tracing::warn!(module = ID, loi = %e, "không đọc được kho tài khoản, module không chạy");
            return;
        }
    };
    let mut tt = TrangThai::default();
    for d in luu["tai_khoan"].as_array().into_iter().flatten() {
        if let Some(email) = d["email"].as_str() {
            tt.them(email, d["chet"] == true, d["dung"].clone());
        }
    }
    let bin = cau_hinh.grok_cli_bin.clone();
    let g = Arc::new_cyclic(|w| GrokCli { cau_hinh: cau_hinh.clone(), goc, bin, tt: Mutex::new(tt), xin_ma: Default::default(), tu_than: w.clone() });
    g.lam_moi_models_nen();
    so.dang_ky(g);
}

impl TrangThai {
    fn duoc_dung(&self, t: &TaiKhoan) -> bool {
        !t.chet && !self.be.dang_tam_dung(&t.email)
    }

    fn can_hoi_model(&self) -> Vec<TaiKhoan> {
        let now = bay_gio();
        self.ds.iter().filter(|t| self.duoc_dung(t) && self.models.can_hoi(&t.email, now)).cloned().collect()
    }

    /// Danh sách gộp của các tài khoản đang dùng được; tạm dừng hết thì vẫn cho xem danh sách đã biết.
    fn danh_muc(&self) -> Vec<ThongTinModel> {
        let dung_het = self.be.tat_ca_tam_dung();
        self.models.gop(self.ds.iter().filter(|t| self.duoc_dung(t) || (dung_het && !t.chet)).map(|t| t.email.as_str()))
    }

    fn tim(&mut self, email: &str) -> Option<&mut TaiKhoan> {
        self.ds.iter_mut().find(|t| t.email == email)
    }

    fn them(&mut self, email: &str, chet: bool, dung: Value) {
        if let Some(t) = self.tim(email) {
            t.chet = chet;
            self.be.xu_ly_xong(email);
            return;
        }
        self.ds.push(TaiKhoan { email: email.to_string(), chet, dung, khoa: Arc::default() });
        self.them_vao_be(email, chet);
    }

    fn them_vao_be(&mut self, email: &str, chet: bool) {
        if self.be.them_email(email).is_err() {
            tracing::warn!(module = ID, "đã đủ {TOI_DA_MOI_LOAI} tài khoản, tài khoản này không được dùng");
        } else if chet {
            self.be.bao_loi(email, LyDo::CanDangNhapLai, "chat", None, bay_gio());
        }
    }
}

// ── Lời nhắn ──

/// Yêu cầu của khách sau khi dịch sang ACP.
#[derive(Clone, Debug)]
struct YeuCau {
    model: String,
    suy_nghi: &'static str,
    he_thong: Option<String>,
    khoi: Vec<Value>,
}

/// Nối vào khối chữ ngay trước nếu có; ảnh đứng giữa thì khối chữ mới
/// đứng riêng, nên thứ tự chữ/ảnh không đổi.
fn noi_chu(khoi: &mut Vec<Value>, text: &str, cach: &str) {
    if let Some(cuoi) = khoi.last_mut() && cuoi["type"] == "text" {
        let cu = cuoi["text"].as_str().unwrap_or("").to_owned();
        cuoi["text"] = json!(format!("{cu}{cach}{text}"));
    } else {
        khoi.push(json!({"type": "text", "text": text}));
    }
}

/// Các mức suy nghĩ Grok CLI nhận, dùng chung cho kiểm `reasoning_effort` và công bố ở `/v1/models`.
const MUC_SUY_NGHI: [&str; 4] = ["low", "medium", "high", "xhigh"];

/// CLI nhận một lời nhắn mỗi phiên, nên cả cuộc trò chuyện của khách gộp thành một lời nhắn có ghi vai.
fn doc_yeu_cau(than: &Value) -> Result<YeuCau, LoiApi> {
    let sai = |t: &str| loi(400, format!("{TEN}: {t}"), "invalid_request");
    if than["tools"].as_array().is_some_and(|a| !a.is_empty()) {
        return Err(loi(501, format!("{TEN} chưa gọi được công cụ («tools»)."), "capability_not_supported"));
    }
    // CLI chỉ mở công cụ tìm web cho khoá API trả tiền; không báo thì Grok bịa cả số lẫn đường dẫn.
    if than["web_search_options"].is_object() {
        return Err(loi(501, format!("{TEN} không tìm web được bằng tài khoản đăng nhập. Hãy chọn Gemini, Meta AI, Claude hoặc Muse."), "capability_not_supported"));
    }
    let model = than["model"].as_str().unwrap_or("");
    let model = model.strip_prefix("grok-cli/").unwrap_or(model);
    if model.is_empty() || model.len() > 80 || !model.bytes().all(|b| b.is_ascii_alphanumeric() || b"-._".contains(&b)) {
        return Err(sai("tên model không hợp lệ"));
    }
    // Suy nghĩ tính vào hạn mức, nên khách không nói gì thì dùng mức thấp nhất.
    let suy_nghi = match than["reasoning_effort"].as_str() {
        None | Some("none" | "minimal") => MUC_SUY_NGHI[0],
        Some("max") => MUC_SUY_NGHI[3],
        Some(muc) => match MUC_SUY_NGHI.iter().find(|m| **m == muc) {
            Some(muc) => muc,
            None => return Err(sai("«reasoning_effort» là low, medium, high hoặc xhigh")),
        },
    };
    let tin = than["messages"].as_array().filter(|a| !a.is_empty()).ok_or_else(|| sai("thiếu «messages»"))?;
    // Giữ đúng thứ tự chữ/ảnh và ranh giới từng lượt.
    let ghi_vai = tin.iter().any(|t| t["role"] == "assistant")
        || tin.iter().filter(|t| t["role"] == "user").count() > 1;
    let (mut he_thong, mut khoi) = (Vec::new(), Vec::new());
    for t in tin {
        let vai = match t["role"].as_str() {
            Some("system" | "developer") => None,
            Some("user") => Some("User"),
            Some("assistant") => Some("Assistant"),
            _ => return Err(sai("«role» phải là system, developer, user hoặc assistant")),
        };
        let dau_luot = std::cell::Cell::new(ghi_vai);
        let them_chu = |chu: &str, he_thong: &mut Vec<String>, khoi: &mut Vec<Value>| {
            if chu.trim().is_empty() {
                return;
            }
            match vai {
                None => he_thong.push(chu.to_string()),
                Some(v) => {
                    // Cùng một tin nối bằng một dòng trống nhỏ, khác lượt
                    // nối bằng dòng trống đôi để ranh giới vai còn rõ.
                    let dau = dau_luot.replace(false);
                    let text = if dau { format!("{v}: {chu}") } else { chu.to_string() };
                    noi_chu(khoi, &text, if dau { "\n\n" } else { "\n" });
                }
            }
        };
        match &t["content"] {
            Value::String(s) => them_chu(s, &mut he_thong, &mut khoi),
            Value::Null => {}
            Value::Array(ds) => {
                for p in ds {
                    match (p["type"].as_str(), p["text"].as_str()) {
                        (Some("text"), Some(s)) => them_chu(s, &mut he_thong, &mut khoi),
                        (Some("image_url"), _) => {
                            if let Some(v) = vai && dau_luot.replace(false) {
                                noi_chu(&mut khoi, &format!("{v}: "), "\n\n");
                            }
                            let url = p["image_url"]["url"].as_str().unwrap_or("");
                            khoi.push(khoi_anh(url).ok_or_else(|| sai("ảnh phải gửi kèm nội dung dạng «data:image/…;base64,…»"))?);
                        }
                        (Some("file"), _) => return Err(sai("chưa đọc được PDF; hãy chọn model khác, hoặc gửi tệp chữ, Word, Excel, ảnh")),
                        _ => return Err(sai("nội dung chỉ nhận phần «text», «image_url» và «file»")),
                    }
                }
            }
            _ => return Err(sai("«content» phải là chuỗi hoặc danh sách")),
        }
    }
    if khoi.is_empty() {
        return Err(sai("«messages» không có nội dung"));
    }
    Ok(YeuCau { model: model.to_string(), suy_nghi, he_thong: (!he_thong.is_empty()).then(|| he_thong.join("\n\n")), khoi })
}

/// `data:image/…;base64,…` → khối ảnh ACP. Kiểu ảnh xét theo byte, không tin kiểu khai báo.
fn khoi_anh(url: &str) -> Option<Value> {
    use base64::Engine as _;
    let b64 = url.strip_prefix("data:")?.split_once(";base64,")?.1.trim();
    let du = base64::engine::general_purpose::STANDARD.decode(b64).ok()?;
    let kieu = crate::anh_ai::yeu_cau::kieu_anh(&du)?;
    Some(json!({"type": "image", "mimeType": kieu, "data": b64}))
}

// ── Một lượt trả lời ──

/// Lượt đã có chữ đầu tiên (hoặc đã xong).
struct Luot {
    acp: Acp,
    giu: OwnedMutexGuard<()>,
    email: String,
    dau: String,
    ket: Option<Value>,
}

/// Kết quả mở một tài khoản: đã gửi câu hỏi, bỏ qua tài khoản này, hoặc
/// nhường vì lượt khác đã có chữ (chưa gửi câu hỏi, còn dùng lại được).
enum KetQuaMo {
    Luot(Luot),
    BoQua,
    Nhuong,
}

enum ThuKetQua {
    Luot(Luot),
    BoQua,
    Nhuong(TaiKhoan),
}

struct KetThuc {
    ly_do: &'static str,
    dung: Value,
}

/// Lượt đang có chữ mới thì không gửi dự phòng; im quá ngưỡng thì được gửi.
struct TienDoTraLoi {
    nguong: Duration,
    cuoi: Mutex<HashMap<String, tokio::time::Instant>>,
}

impl TienDoTraLoi {
    fn nhan_chu(&self, email: &str) {
        self.cuoi.lock().unwrap_or_else(|e| e.into_inner()).insert(email.to_string(), tokio::time::Instant::now());
    }

    fn hong(&self, email: &str) {
        self.cuoi.lock().unwrap_or_else(|e| e.into_inner()).remove(email);
    }

    /// Mốc hết hiệu lực của tiến độ mới nhất; `None` nếu chưa có chữ hoặc đã im quá ngưỡng.
    fn cho_den(&self) -> Option<tokio::time::Instant> {
        let cuoi = self.cuoi.lock().unwrap_or_else(|e| e.into_inner()).values().copied().max()?;
        Some(cuoi + self.nguong).filter(|m| *m > tokio::time::Instant::now())
    }
}

/// Dạng `usage` của OpenAI từ số liệu CLI trả ở cuối lượt.
fn ket_thuc(v: &Value) -> KetThuc {
    let m = &v["_meta"];
    let so = |k: &str| m[k].as_u64().unwrap_or(0);
    let (vao, ra) = (so("inputTokens"), so("outputTokens"));
    KetThuc {
        ly_do: match v["stopReason"].as_str() {
            Some("max_tokens") => "length",
            Some("refusal") => "content_filter",
            _ => "stop",
        },
        dung: json!({"prompt_tokens": vao, "completion_tokens": ra, "total_tokens": vao + ra,
            "prompt_tokens_details": {"cached_tokens": so("cachedReadTokens")}, "completion_tokens_details": {"reasoning_tokens": so("reasoningTokens")}}),
    }
}

struct VoTraLoi {
    ma: String,
    tao: u64,
    model: String,
}

impl VoTraLoi {
    fn moi(model: &str) -> Self {
        Self { ma: format!("chatcmpl-{:032x}", rand::random::<u128>()), tao: bay_gio(), model: format!("{ID}/{model}") }
    }

    fn khuc(&self, delta: Value, ly_do: Option<&str>) -> String {
        let v = json!({"id": self.ma, "object": "chat.completion.chunk", "created": self.tao, "model": self.model,
            "choices": [{"index": 0, "delta": delta, "finish_reason": ly_do}]});
        format!("data: {v}\n\n")
    }

    fn cuoi(&self, k: &KetThuc, kem_dung: bool) -> String {
        let mut ra = self.khuc(json!({}), Some(k.ly_do));
        if kem_dung {
            let v = json!({"id": self.ma, "object": "chat.completion.chunk", "created": self.tao, "model": self.model, "choices": [], "usage": k.dung});
            ra.push_str(&format!("data: {v}\n\n"));
        }
        ra.push_str("data: [DONE]\n\n");
        ra
    }

    fn tron(&self, chu: &str, k: &KetThuc) -> Value {
        json!({"id": self.ma, "object": "chat.completion", "created": self.tao, "model": self.model, "usage": k.dung,
            "choices": [{"index": 0, "message": {"role": "assistant", "content": chu}, "finish_reason": k.ly_do}]})
    }
}

impl GrokCli {
    fn khoa_tt(&self) -> MutexGuard<'_, TrangThai> {
        self.tt.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Tệp phiên của một tài khoản. CLI tự ghi tệp này ở dạng rõ (quyền 0600) nên nằm trong thư mục bí mật 0700.
    fn tep_phien(&self, email: &str) -> PathBuf {
        let bam: String = Sha256::digest(email.as_bytes()).iter().take(12).map(|b| format!("{b:02x}")).collect();
        self.goc.join(bam).join("auth.json")
    }

    fn luu(&self, tt: &TrangThai) -> Result<(), String> {
        self.luu_ds(&tt.ds)
    }

    fn luu_ds(&self, ds: &[TaiKhoan]) -> Result<(), String> {
        let ds: Vec<Value> = ds.iter().map(|t| json!({"email": t.email, "chet": t.chet, "dung": t.dung})).collect();
        kho::ghi_tep_bi_mat_rel_json(&self.cau_hinh, TEP_TAI_KHOAN, &json!({"tai_khoan": ds}), false).map_err(|e| {
            tracing::error!(module = ID, loi = %e, "không ghi được kho tài khoản");
            e.to_string()
        })
    }

    async fn cai(&self) -> Result<PathBuf, LoiApi> {
        tien_trinh::cai(&self.cau_hinh.data_dir, self.bin.as_deref()).await.map_err(|e| loi(503, format!("{TEN}: {e}."), "cli_unavailable"))
    }

    /// Các tài khoản có model được gọi, theo thứ tự thử.
    fn ung_vien(&self, model: &str) -> Vec<TaiKhoan> {
        let mut tt = self.khoa_tt();
        let model = format!("{ID}/{model}");
        let TrangThai { ds, be, models, .. } = &mut *tt;
        let song: Vec<String> = ds.iter().filter(|t| !t.chet && !be.dang_tam_dung(&t.email)).map(|t| t.email.clone()).collect();
        let now = bay_gio();
        let ma = be.thu_tu_thu_trong("chat", now, |ma| models.co(&song, ma, &model));
        let trang_thai = be.trang_thai("chat", now);
        ma.iter()
            .filter(|m| trang_thai.iter().any(|s| s.id == m.as_str() && s.ly_do.is_none()))
            .filter_map(|m| ds.iter().find(|t| t.email == *m).cloned())
            .filter(|t| self.tep_phien(&t.email).is_file())
            .collect()
    }

    /// Không còn tài khoản nào trả lời được: nêu nguyên nhân từng tài khoản, không lộ email.
    fn loi_het_tai_khoan(&self) -> LoiApi {
        self.loi_het_ung_vien(None)
    }

    fn loi_het_ung_vien(&self, model: Option<&str>) -> LoiApi {
        let now = bay_gio();
        let mut tt = self.khoa_tt();
        let mut ds = tt.be.trang_thai("chat", now);
        if ds.is_empty() {
            return loi(503, format!("{TEN} chưa có tài khoản nào được liên kết."), "no_account_available");
        }
        if let Some(model) = model {
            let id = format!("{ID}/{model}");
            let song: Vec<String> = tt.ds.iter().filter(|t| tt.duoc_dung(t)).map(|t| t.email.clone()).collect();
            // Tài khoản đang nghỉ vẫn có thể là nơi duy nhất có model này.
            if song.iter().any(|ma| tt.models.co(&song, ma, &id)) {
                ds.retain(|s| tt.models.co(&song, &s.id, &id));
            }
        }
        let ly_do: Vec<String> = ds.iter().filter_map(|s| Some(format!("tài khoản {}: {}", s.thu_tu, s.ly_do?.thong_diep()))).collect();
        let tin = format!("Không còn tài khoản {TEN} dùng được ({}).", ly_do.join(" ; "));
        match ds.iter().filter_map(|s| s.het_luc).min().filter(|_| ds.iter().any(|s| matches!(s.ly_do, Some(LyDo::HetHanMuc | LyDo::QuaTai)))) {
            Some(h) => {
                let mut l = loi(429, tin, "rate_limit_exceeded");
                l.tieu_de.push(("Retry-After".into(), h.saturating_sub(now).max(1).to_string()));
                l
            }
            None => loi(503, tin, "no_account_available"),
        }
    }

    fn kiem_tat_ca_tam_dung(&self) -> Result<(), LoiApi> {
        if self.khoa_tt().be.tat_ca_tam_dung() {
            return Err(loi(503, format!("Mọi tài khoản {TEN} đang tạm dừng."), "accounts_paused"));
        }
        Ok(())
    }

    /// Đọc gói và chu kỳ. Phần trăm đã dùng chỉ ghi khi xAI trả.
    async fn doc_han_muc(&self, acp: &mut Acp, email: &str) -> Option<u64> {
        if self.khoa_tt().be.dang_tam_dung(email) {
            return None;
        }
        let v = acp.hoi("_x.ai/billing", json!({})).await.ok()?;
        let c = &v["config"];
        let den = c["currentPeriod"]["end"].as_str().and_then(crate::thoi_gian::parse_iso_utc_secs).and_then(|t| u64::try_from(t).ok());
        let goi = v["subscription_tier"].as_str().or_else(|| v["subscriptionTier"].as_str());
        let mut tt = self.khoa_tt();
        let moc = den.or_else(|| tt.han_muc.get(email).and_then(|m| m["chu_ky_den"].as_u64()))
            .or_else(|| tt.tim(email).and_then(|t| t.dung["den"].as_u64()));
        // Mốc đầu tiên chưa chứng minh đã sang chu kỳ khác.
        if let Some(den) = den && let Some(t) = tt.tim(email)
            && t.dung.is_object() && t.dung["den"].is_null()
        {
            t.dung["den"] = json!(den);
            let _ = self.luu(&tt);
        }
        tt.han_muc.insert(
            email.to_string(),
            json!({"goi": goi, "chu_ky_den": moc, "da_dung_pct": c["creditUsagePercent"].as_f64(), "luc_do": bay_gio()}),
        );
        // Đã cập nhật số đo kể cả khi gói không cho mốc chu kỳ.
        Some(moc.unwrap_or(0))
    }

    /// Mở một lượt với một tài khoản, chờ tới chữ đầu tiên.
    async fn mo_mot(&self, bin: &Path, tk: &TaiKhoan, giu: OwnedMutexGuard<()>, yc: &YeuCau, da_xong: &tokio::sync::watch::Sender<bool>, tien_do: &TienDoTraLoi) -> Result<KetQuaMo, Hong> {
        let bat_dau = std::time::Instant::now();
        if self.khoa_tt().be.dang_tam_dung(&tk.email) {
            return Ok(KetQuaMo::BoQua);
        }
        let tep = self.tep_phien(&tk.email);
        let mut xong = da_xong.subscribe();
        // Tài khoản khác đã trả lời thì bỏ ngay phiên đang mở dở: chưa gửi câu hỏi nên không có số dùng để chờ.
        let (mut acp, phien) = tokio::select! {
            mo = Acp::mo(bin, &tep, Some(&yc.model), yc.suy_nghi, yc.he_thong.as_deref()) => mo?,
            _ = xong.wait_for(|x| *x) => return Ok(KetQuaMo::BoQua),
        };
        let ms_mo = bat_dau.elapsed().as_millis();
        let ds = doc_models(&phien);
        if !ds.is_empty() {
            let id = format!("{ID}/{}", yc.model);
            let co = ds.iter().any(|m| m.id == id);
            let noi_khac = {
                let mut tt = self.khoa_tt();
                tt.models.nhan(&tk.email, bay_gio().saturating_add(DEM_MODELS_GIAY), ds);
                tt.danh_muc().iter().any(|m| m.id == id)
            };
            if !co {
                if noi_khac {
                    return Ok(KetQuaMo::BoQua);
                }
                return Err(Hong::YeuCau(format!("không có model «{}»", yc.model)));
            }
        }
        let sid = phien["sessionId"].clone();
        if *da_xong.borrow() || self.khoa_tt().be.dang_tam_dung(&tk.email) {
            return Ok(KetQuaMo::BoQua);
        }
        // Lượt khác vừa trả thêm chữ trong lúc mở phiên thì chưa gửi câu hỏi.
        if tien_do.cho_den().is_some() {
            return Ok(KetQuaMo::Nhuong);
        }
        acp.gui("session/prompt", json!({"sessionId": sid, "prompt": yc.khoi}))?;
        let han = Duration::from_secs(self.cau_hinh.phan_hoi_toi_da_giay);
        let su = tokio::time::timeout(han, acp.nhan()).await.map_err(|_| Hong::HetGio)??;
        // Đo để biết chờ ở đâu: mở tiến trình + bắt tay ACP + tạo phiên, rồi từ lúc gửi câu hỏi tới tín hiệu đầu tiên.
        tracing::info!(module = ID, ms_mo, ms_chu_dau = bat_dau.elapsed().as_millis() - ms_mo, "grok-cli: tới chữ đầu");
        let (dau, ket) = match su {
            Su::Chu(c) => (c, None),
            Su::Xong(Ok(v)) => (String::new(), Some(v)),
            Su::Xong(Err(h)) => {
                if h == Hong::HetLuot {
                    self.doc_han_muc(&mut acp, &tk.email).await;
                }
                return Err(h);
            }
        };
        Ok(KetQuaMo::Luot(Luot { acp, giu, email: tk.email.clone(), dau, ket }))
    }

    fn bao_hong(&self, email: &str, h: &Hong) -> LoiApi {
        self.bao_hong_model(email, h, None)
    }

    /// Lỗi riêng của tài khoản thì ghi vào bể, để bên gọi quyết định có thử tiếp không.
    fn ghi_hong(&self, email: &str, h: &Hong) -> Option<LoiApi> {
        let now = bay_gio();
        let mut tt = self.khoa_tt();
        let (ld, hoi) = match h {
            Hong::HetLuot => {
                let den = tt.han_muc.get(email).and_then(|m| m["chu_ky_den"].as_u64());
                (LyDo::HetHanMuc, den.map(|d| d.saturating_sub(now)))
            }
            Hong::QuaTai => (LyDo::QuaTai, None),
            // CLI chỉ bỏ phiên khỏi tệp khi xAI thu hồi hẳn. Phiên còn đó thì là gia hạn hỏng tạm thời (mất mạng): lát nữa thử lại.
            Hong::Phien if tien_trinh::email_phien(&self.tep_phien(email)).is_some() => (LyDo::LoiMang, None),
            Hong::Phien => {
                if let Some(t) = tt.tim(email) {
                    t.chet = true;
                }
                let _ = self.luu(&tt);
                (LyDo::CanDangNhapLai, None)
            }
            Hong::YeuCau(t) => return Some(loi(400, format!("{TEN}: {t}"), "invalid_request")),
            Hong::BanCu => return Some(loi(503, "xAI đòi bản Grok CLI mới hơn; cần cập nhật w2a.", "cli_outdated")),
            Hong::HetGio => return Some(loi(504, format!("{TEN} không trả lời kịp."), "timeout")),
            Hong::May(t) => return Some(loi(502, format!("{TEN}: {t}."), "upstream_error")),
        };
        tt.be.bao_loi(email, ld, "chat", hoi, now);
        tracing::warn!(module = ID, ly_do = ld.thong_diep(), "một tài khoản tạm nghỉ, chuyển sang tài khoản kế");
        None
    }

    /// Lượt không thể đổi tài khoản nữa: chỉ báo hết tài khoản khi không còn dự phòng.
    fn bao_hong_model(&self, email: &str, h: &Hong, model: Option<&str>) -> LoiApi {
        if let Some(l) = self.ghi_hong(email, h) {
            return l;
        }
        let con_khac = match model {
            Some(m) => self.ung_vien(m).iter().any(|t| t.email != email),
            None => self.khoa_tt().be.trang_thai("chat", bay_gio()).iter().any(|s| s.id != email && s.ly_do.is_none()),
        };
        if con_khac {
            // Còn tài khoản tốt: lỗi lượt này, thử lại ngay, không kèm Retry-After dài.
            loi(503, format!("{TEN}: lượt này hỏng, hãy thử lại."), "upstream_error")
        } else {
            self.loi_het_ung_vien(model)
        }
    }

    async fn mo(&self, yc: &YeuCau, han_chung: Option<tokio::time::Instant>) -> Result<Luot, LoiApi> {
        let tron = han_chung.is_some();
        let ds = self.ung_vien(&yc.model);
        if ds.is_empty() {
            self.kiem_tat_ca_tam_dung()?;
            return Err(self.loi_het_ung_vien(Some(&yc.model)));
        }
        let het_gio = || loi(504, format!("{TEN} không trả lời kịp."), "timeout");
        let bin = match han_chung {
            Some(den) => tokio::time::timeout_at(den, self.cai()).await.map_err(|_| het_gio())??,
            None => self.cai().await?,
        };
        // Tài khoản đang bận thì dùng tài khoản rảnh kế tiếp; tất cả đều bận mới chờ.
        let mut hang: VecDeque<TaiKhoan> = VecDeque::new();
        let mut ban: Vec<TaiKhoan> = Vec::new();
        for t in ds {
            if t.khoa.try_lock().is_ok() { hang.push_back(t) } else { ban.push(t) }
        }
        hang.extend(ban);
        // Hàng dùng chung với các lượt đang thử: lượt chờ nhiều khoá trả tài khoản chưa dùng về đây.
        let hang = Arc::new(std::sync::Mutex::new(hang));
        let me = self.tu_than.upgrade().ok_or_else(|| self.loi_het_tai_khoan())?;
        let nguong = Duration::from_secs(self.cau_hinh.phan_hoi_toi_da_giay) / 2;
        let tien_do = Arc::new(TienDoTraLoi { nguong, cuoi: Mutex::default() });
        let da_xong = Arc::new(tokio::sync::watch::Sender::new(false));
        let thu = |mut ds: Vec<TaiKhoan>| {
            let (me, bin, yc) = (me.clone(), bin.clone(), yc.clone());
            let (tien_do, da_xong) = (tien_do.clone(), da_xong.clone());
            let hang = hang.clone();
            async move {
                ds.retain(|t| !me.khoa_tt().be.dang_tam_dung(&t.email));
                if ds.is_empty() {
                    return Ok(ThuKetQua::BoQua);
                }
                let den = tokio::time::Instant::now() + CHO_RANH;
                let den = han_chung.map_or(den, |h| h.min(den));
                // Không còn ai rảnh thì chờ khoá của mọi tài khoản cùng lúc, ai rảnh trước dùng người đó
                // và giữ luôn khoá vừa lấy; người còn lại về hàng, không giữ khoá của họ.
                let mut cho_khoa = futures_util::stream::FuturesUnordered::new();
                for (i, t) in ds.iter().enumerate() {
                    let khoa = t.khoa.clone();
                    cho_khoa.push(async move { (i, khoa.lock_owned().await) });
                }
                let Ok(Some((i, giu))) = tokio::time::timeout_at(den, cho_khoa.next()).await else {
                    return if ds.iter().all(|t| me.khoa_tt().be.dang_tam_dung(&t.email)) { Ok(ThuKetQua::BoQua) } else { Err(None) };
                };
                drop(cho_khoa);
                let tk = ds.remove(i);
                if !ds.is_empty() {
                    let mut h = hang.lock().unwrap_or_else(|e| e.into_inner());
                    for t in ds.into_iter().rev() {
                        h.push_front(t);
                    }
                }
                // Lượt trước có thể vừa báo hết hạn mức trong lúc chờ khoá.
                if *da_xong.borrow() || !me.ung_vien(&yc.model).iter().any(|t| t.email == tk.email) {
                    return Ok(ThuKetQua::BoQua);
                }
                match me.mo_mot(&bin, &tk, giu, &yc, &da_xong, &tien_do).await {
                    Ok(KetQuaMo::Nhuong) => Ok(ThuKetQua::Nhuong(tk)),
                    Ok(KetQuaMo::BoQua) => Ok(ThuKetQua::BoQua),
                    Ok(KetQuaMo::Luot(mut l)) if tron => {
                        let nhan_chu = || tien_do.nhan_chu(&tk.email);
                        nhan_chu();
                        match me.gom_chu(&mut l, false, nhan_chu).await {
                            Ok(()) => Ok(ThuKetQua::Luot(l)),
                            Err(h) => {
                                tien_do.hong(&tk.email);
                                let loi = me.ghi_hong(&tk.email, &h);
                                Err(Some((h, loi)))
                            }
                        }
                    }
                    Ok(KetQuaMo::Luot(l)) => Ok(ThuKetQua::Luot(l)),
                    Err(h) => {
                        let loi = me.ghi_hong(&tk.email, &h);
                        Err(Some((h, loi)))
                    }
                }
            }
        };
        let mut loi_cuoi = None;
        let mut da_loi_may_chu = false;
        // Có lượt hỏng vì chính tài khoản (hết lượt, quá tải, mất phiên).
        let mut co_tk_nghi = false;
        let mut het_han_chung = false;
        let mut dang_thu = futures_util::stream::FuturesUnordered::new();
        let ket_qua = loop {
            if han_chung.is_some_and(|den| tokio::time::Instant::now() >= den) {
                het_han_chung = true;
                loi_cuoi.get_or_insert_with(het_gio);
                break None;
            }
            let cho_chu = tien_do.cho_den();
            if cho_chu.is_none() {
                let mut h = hang.lock().unwrap_or_else(|e| e.into_inner());
                if let Some(vi_tri) = h.iter().position(|t| t.khoa.try_lock().is_ok()) {
                    // Còn tài khoản rảnh thì lấy tài khoản rảnh trước như trước nay.
                    if let Some(tk) = h.remove(vi_tri) {
                        drop(h);
                        dang_thu.push(thu(vec![tk]));
                    }
                } else if !h.is_empty() {
                    // Bận hết: một lượt chờ khoá của tất cả, thay vì chờ riêng tài khoản đầu.
                    let ds: Vec<TaiKhoan> = h.drain(..).collect();
                    drop(h);
                    dang_thu.push(thu(ds));
                }
            }
            let kq = if let Some(den) = han_chung {
                let now = tokio::time::Instant::now();
                // Chưa có chữ thì có thể thử thêm; đang có chữ thì xét lại tiến độ khi thức dậy.
                // Thức dậy giữa chừng cả khi hàng đang rỗng, vì lượt chờ khoá có thể vừa trả tài khoản về hàng.
                let moc = cho_chu.map_or_else(|| now + den.saturating_duration_since(now) / 2, |m| m.min(den));
                match tokio::time::timeout_at(moc, dang_thu.next()).await {
                    Ok(kq) => kq,
                    Err(_) if tokio::time::Instant::now() < den => continue,
                    Err(_) => {
                        het_han_chung = true;
                        loi_cuoi.get_or_insert_with(het_gio);
                        break None;
                    }
                }
            } else {
                dang_thu.next().await
            };
            let (h, l) = match kq {
                None => break None,
                Some(Ok(ThuKetQua::Luot(l))) => break Some(Ok(l)),
                Some(Ok(ThuKetQua::BoQua)) => continue,
                // Tài khoản nhường chưa gửi câu hỏi: trả về đầu hàng đợi
                // để lượt có chữ hỏng thì nó được thử ngay.
                Some(Ok(ThuKetQua::Nhuong(tk))) => {
                    hang.lock().unwrap_or_else(|e| e.into_inner()).push_front(tk);
                    continue;
                }
                Some(Err(None)) => {
                    if !tron || loi_cuoi.is_none() {
                        loi_cuoi = Some(loi(503, format!("Mọi tài khoản {TEN} đang bận trả lời; thử lại sau ít giây."), "accounts_busy"));
                    }
                    continue;
                }
                Some(Err(Some((_, None)))) => {
                    co_tk_nghi = true;
                    continue;
                }
                Some(Err(Some((h, Some(l))))) => (h, l),
            };
            match h {
                Hong::YeuCau(_) | Hong::BanCu => break Some(Err(l)),
                // Đường stream chỉ thử thêm một tài khoản khi lỗi máy chủ hoặc mạng.
                Hong::HetGio | Hong::May(_) if !tron && std::mem::replace(&mut da_loi_may_chu, true) => {
                    loi_cuoi = Some(l);
                    break None;
                }
                _ => loi_cuoi = Some(l),
            }
        };
        da_xong.send_replace(true);
        // Chỉ đọc tiếp các lượt đã gửi để nhận số dùng thật, kể cả khi khách đã hết giờ.
        if tron && !dang_thu.is_empty() {
            let me = me.clone();
            tokio::spawn(async move {
                let den = tokio::time::Instant::now() + Duration::from_secs(me.cau_hinh.phan_hoi_toi_da_giay);
                while let Ok(Some(kq)) = tokio::time::timeout_at(den, dang_thu.next()).await {
                    if let Ok(ThuKetQua::Luot(l)) = kq && let Some(v) = l.ket {
                        me.ghi_luot(l.acp, l.giu, l.email, &v);
                    }
                }
            });
        }
        if let Some(kq) = ket_qua {
            return kq;
        }
        self.kiem_tat_ca_tam_dung()?;
        // Có tài khoản phải nghỉ thì xét cả bể, không để lỗi của lượt cuối quyết định; riêng hết giờ chung thì báo đúng hết giờ.
        if (het_han_chung || !co_tk_nghi) && let Some(l) = loi_cuoi {
            return Err(l);
        }
        if self.ung_vien(&yc.model).is_empty() {
            return Err(self.loi_het_ung_vien(Some(&yc.model)));
        }
        Err(loi(503, format!("{TEN}: lượt này hỏng, hãy thử lại."), "upstream_error"))
    }

    /// Chỉ cộng số dùng khi CLI trả đủ số token của lượt đã gửi.
    fn ghi_luot(&self, acp: Acp, giu: OwnedMutexGuard<()>, email: String, ket: &Value) {
        let m = &ket["_meta"];
        if let (Some(vao), Some(ra)) = (m["inputTokens"].as_u64(), m["outputTokens"].as_u64()) {
            self.xong_luot(acp, giu, email, vao + ra);
        }
    }

    /// Xong một lượt: cộng số đã dùng, thỉnh thoảng hỏi lại hạn mức. Chạy nền, giữ tài khoản tới khi hỏi xong.
    fn xong_luot(&self, mut acp: Acp, giu: OwnedMutexGuard<()>, email: String, token: u64) {
        let now = bay_gio();
        let can_do = self.khoa_tt().han_muc.get(&email).is_none_or(|m| {
            now.saturating_sub(m["luc_do"].as_u64().unwrap_or(0)) > DEM_HAN_MUC_GIAY || m["chu_ky_den"].as_u64().is_some_and(|d| d <= now)
        });
        let Some(me) = self.tu_than.upgrade() else { return };
        tokio::spawn(async move {
            if can_do {
                me.doc_han_muc(&mut acp, &email).await;
            }
            drop(acp);
            let _giu = giu;
            let mut tt = me.khoa_tt();
            let den_moi = tt.han_muc.get(&email).map_or(Value::Null, |m| m["chu_ky_den"].clone());
            if let Some(t) = tt.tim(&email) {
                // Chưa đọc được mốc chu kỳ thì giữ mốc cũ, không đặt lại bộ đếm.
                let den = if den_moi.is_null() { t.dung["den"].clone() } else { den_moi };
                let cu = if t.dung["den"].is_null() || t.dung["den"] == den { t.dung.clone() } else { Value::Null };
                let so = |k: &str| cu[k].as_u64().unwrap_or(0);
                t.dung = json!({"den": den, "luot": so("luot") + 1, "token": so("token") + token});
                let _ = me.luu(&tt);
            }
        });
    }

    /// Gom riêng từng phiên để khi đổi tài khoản không lẫn chữ dở.
    /// `gia_han`: mỗi lần có chữ thì tính lại hạn chờ; không thì một hạn cho cả câu.
    async fn gom_chu(&self, l: &mut Luot, gia_han: bool, nhan_chu: impl Fn()) -> Result<(), Hong> {
        let han = Duration::from_secs(self.cau_hinh.phan_hoi_toi_da_giay);
        let mut den = tokio::time::Instant::now() + han;
        while l.ket.is_none() {
            let su = tokio::time::timeout_at(den, l.acp.nhan()).await.map_err(|_| Hong::HetGio)??;
            match su {
                Su::Chu(c) => {
                    l.dau.push_str(&c);
                    nhan_chu();
                    if gia_han {
                        den = tokio::time::Instant::now() + han;
                    }
                }
                Su::Xong(Ok(v)) => l.ket = Some(v),
                Su::Xong(Err(h)) => return Err(h),
            }
        }
        Ok(())
    }

    async fn doc_tron(&self, yc: &YeuCau, stream: bool) -> Result<(String, KetThuc), LoiApi> {
        let l = if stream {
            let mut l = self.mo(yc, None).await?;
            self.gom_chu(&mut l, true, || {}).await.map_err(|h| self.bao_hong_model(&l.email, &h, Some(&yc.model)))?;
            l
        } else {
            // Một hạn chung cho cả chờ tài khoản, mở phiên và gom chữ qua mọi lần thử.
            let den = tokio::time::Instant::now() + Duration::from_secs(self.cau_hinh.phan_hoi_toi_da_giay);
            self.mo(yc, Some(den)).await?
        };
        let ket = l.ket.ok_or_else(|| loi(502, format!("{TEN} chưa trả lời xong."), "upstream_error"))?;
        let k = ket_thuc(&ket);
        crate::luong_dung::bao_phuc_vu(&l.email);
        crate::luong_dung::nhan_usage()(&k.dung);
        self.ghi_luot(l.acp, l.giu, l.email, &ket);
        Ok((l.dau, k))
    }

    /// Hỏi lại hạn mức một tài khoản: giữ khoá phiên như lượt chat nên không mở tiến trình thứ hai khi đang bận.
    async fn do_han_muc(&self, email: &str) -> Result<(), String> {
        let email = email.trim().to_lowercase();
        let tk = self.khoa_tt().ds.iter().find(|t| t.email.eq_ignore_ascii_case(&email) && !t.chet).cloned()
            .ok_or_else(|| "Tài khoản không còn dùng được.".to_string())?;
        // Dùng đúng email đã lưu cho tệp phiên và sổ hạn mức, tránh lệch hoa thường.
        let email = tk.email.clone();
        // Chụp mốc đo trước khi chờ: lượt nền hoặc lượt chat đo xong trong lúc chờ thì không mở thêm phiên.
        let luc_do_cu = self.khoa_tt().han_muc.get(&email).and_then(|m| m["luc_do"].as_u64());
        // Chờ khoá với hạn CHO_RANH như lượt mở phiên và làm mới model, quá hạn mới báo bận;
        // giữ _giu tới hết hàm nên không mở tiến trình thứ hai trong lúc đo.
        let _giu = tokio::time::timeout(CHO_RANH, tk.khoa.clone().lock_owned()).await
            .map_err(|_| "Tài khoản đang bận, chưa đo lại được hạn mức.".to_string())?;
        // Trong lúc chờ khoá, tài khoản có thể vừa hỏng phiên hoặc bị tạm dừng.
        {
            let tt = self.khoa_tt();
            if tt.ds.iter().all(|t| t.email != email || t.chet) || tt.be.dang_tam_dung(&email) {
                return Err("Tài khoản không còn dùng được.".into());
            }
            // Đã có lượt khác đo xong sau lúc xin đo thì số đang giữ là số mới, không hỏi lại.
            if tt.han_muc.get(&email).and_then(|m| m["luc_do"].as_u64()) != luc_do_cu {
                return Ok(());
            }
        }
        let han = Duration::from_secs(self.cau_hinh.phan_hoi_toi_da_giay);
        let do_lai = async {
            let bin = self.cai().await.map_err(|_| format!("{TEN}: chưa mở được CLI để đo hạn mức."))?;
            let (mut acp, _) = Acp::mo(&bin, &self.tep_phien(&email), None, "low", None).await
                .map_err(|_| format!("{TEN}: chưa mở được phiên để đo hạn mức."))?;
            let ket = self.doc_han_muc(&mut acp, &email).await;
            drop(acp);
            ket.ok_or_else(|| format!("{TEN}: chưa hỏi được hạn mức."))
        };
        tokio::time::timeout(han, do_lai).await
            .map_err(|_| format!("{TEN}: hỏi hạn mức quá lâu."))??;
        Ok(())
    }

    /// Đọc danh sách model bằng một phiên trống, không tốn lượt.
    fn lam_moi_models_nen(&self) {
        {
            let mut tt = self.khoa_tt();
            if tt.dang_lam_moi_models || tt.ds.iter().all(|t| t.chet || tt.be.dang_tam_dung(&t.email)) || tokio::runtime::Handle::try_current().is_err() {
                return;
            }
            tt.dang_lam_moi_models = true;
        }
        let Some(me) = self.tu_than.upgrade() else {
            self.khoa_tt().dang_lam_moi_models = false;
            return;
        };
        tokio::spawn(async move {
            let Ok(bin) = me.cai().await else {
                // Chưa có CLI thì để lần xem sau thử tiếp.
                me.khoa_tt().dang_lam_moi_models = false;
                return;
            };
            let mut nghi = Duration::from_millis(300);
            loop {
                let ds = me.khoa_tt().can_hoi_model();
                let mut rong = false;
                for tk in ds {
                    // Đang trả lời thì để lượt sau; lượt chat nào cũng tự mang danh sách model về.
                    let Ok(_giu) = tokio::time::timeout(CHO_RANH, tk.khoa.clone().lock_owned()).await else { continue };
                    if me.khoa_tt().be.dang_tam_dung(&tk.email) {
                        continue;
                    }
                    let mo = Acp::mo(&bin, &me.tep_phien(&tk.email), None, "low", None).await;
                    let ds = mo.as_ref().map_or_else(|_| Vec::new(), |(_, phien)| doc_models(phien));
                    // Danh sách rỗng chưa phải kết quả để giữ lâu.
                    if mo.is_ok() && ds.is_empty() && nghi <= Duration::from_millis(1200) {
                        rong = true;
                    } else {
                        let sau = if ds.is_empty() { HOI_LAI_MODELS_GIAY } else { DEM_MODELS_GIAY };
                        me.khoa_tt().models.nhan(&tk.email, bay_gio().saturating_add(sau), ds);
                    }
                    match mo {
                        Ok((mut acp, _)) => {
                            me.doc_han_muc(&mut acp, &tk.email).await;
                        }
                        Err(h) => {
                            tracing::warn!(module = ID, loi = ?h, "chưa đọc được danh sách model");
                            if h == Hong::Phien {
                                // Chỉ ghi vào bể, không dựng lỗi cho khách.
                                let _ = me.ghi_hong(&tk.email, &h);
                            }
                        }
                    }
                }
                {
                    let mut tt = me.khoa_tt();
                    // Kể cả tài khoản vừa liên kết, chỉ hỏi lại khi còn tài khoản rảnh, chưa dừng.
                    let lam_lai = tt.can_hoi_model().iter().any(|t| {
                        !tt.be.dang_tam_dung(&t.email) && (rong || !tt.models.da_hoi(&t.email)) && t.khoa.try_lock().is_ok()
                    });
                    if !lam_lai {
                        tt.dang_lam_moi_models = false;
                        return;
                    }
                }
                // Giữ cờ trong lúc nghỉ để lần xem khác không mở thêm phiên.
                tokio::time::sleep(nghi).await;
                nghi = (nghi * 2).min(Duration::from_secs(30));
            }
        });
    }

    // ── Liên kết ──

    fn go_tai_khoan(&self, email: &str) -> Result<(), &'static str> {
        let email = email.trim().to_lowercase();
        let mut tt = self.khoa_tt();
        tt.lien_ket.remove(&email);
        tt.be.go(&email);
        tt.han_muc.remove(&email);
        tt.models.bo(&email);
        tt.ds.retain(|t| t.email != email);
        // Lưu danh sách và xoá phiên độc lập để một việc hỏng vẫn thử việc còn lại.
        let luu = self.luu(&tt).map_err(|_| "không lưu được danh sách khi gỡ tài khoản");
        let xoa_phien = match self.tep_phien(&email).parent() {
            Some(p) => match std::fs::remove_dir_all(p) {
                Ok(()) => Ok(()),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
                Err(_) => Err("không xoá được phiên của tài khoản đã gỡ"),
            },
            None => Ok(()),
        };
        luu?;
        xoa_phien
    }

    fn day(&self, email: &str) -> bool {
        let tt = self.khoa_tt();
        tt.ds.len() >= TOI_DA_MOI_LOAI && !tt.ds.iter().any(|t| t.email == email)
    }

    async fn xin_ma(&self, email: &str) -> Result<MaLienKet, LoiApi> {
        let _giu = self.xin_ma.lock().await;
        if let TienDoLienKet::Cho(m) = self.tien_do(email)
            && m.het_luc > bay_gio().saturating_add(HAN_MA_GIAY / 2)
        {
            return Ok(m);
        }
        if self.day(email) {
            let tin = format!("{TEN} đã đủ {TOI_DA_MOI_LOAI} tài khoản; xoá bớt một tài khoản rồi liên kết lại.");
            return Err(LoiApi::new(409, tin, None, Some("du_tai_khoan")));
        }
        let kho_hong = |_| loi(503, format!("{TEN}: không ghi được kho tài khoản"), "storage_error");
        self.luu(&self.khoa_tt()).map_err(kho_hong)?;
        let bin = self.cai().await?;
        // Đăng nhập vào chỗ riêng: chỉ khi đúng email mới thay phiên đang dùng.
        let so = rand::random::<u64>();
        let cho = self.goc.join(format!("cho-{so:016x}"));
        tao_thu_muc_kin(&cho).map_err(|e| kho_hong(e.to_string()))?;
        let don = XoaThuMuc(cho.clone());
        let auth = cho.join("auth.json");
        if self.khoa_tt().be.dang_tam_dung(email) {
            return Err(loi(503, format!("Tài khoản {TEN} đang tạm dừng."), "account_paused"));
        }
        let dn = tien_trinh::dang_nhap(&bin, &auth).await.map_err(|h| {
            tracing::warn!(module = ID, loi = ?h, "chưa xin được mã liên kết");
            loi(502, "xAI chưa cấp được mã liên kết; thử lại sau ít phút.", "device_code_failed")
        })?;
        let ra = MaLienKet { url: dn.url.clone(), ma: dn.ma.clone(), het_luc: bay_gio().saturating_add(HAN_MA_GIAY) };
        {
            let mut tt = self.khoa_tt();
            if tt.be.dang_tam_dung(email) {
                return Err(loi(503, format!("Tài khoản {TEN} đang tạm dừng."), "account_paused"));
            }
            tt.lien_ket.insert(email.to_string(), (so, TienDoLienKet::Cho(ra.clone())));
        }
        if let Some(me) = self.tu_than.upgrade() {
            let email = email.to_string();
            tokio::spawn(async move {
                let _don = don;
                let kq = if dn.cho(Duration::from_secs(HAN_MA_GIAY)).await {
                    me.nhan_phien(&email, so, &auth).await
                } else {
                    Err(("ma_het_han", "Chưa được duyệt hoặc mã đã hết hạn; bấm liên kết để lấy mã mới."))
                };
                let tien_do = match kq {
                    Ok(()) => TienDoLienKet::Xong,
                    Err((ma, tin)) => {
                        tracing::warn!(module = ID, ma_loi = ma, "liên kết tài khoản không thành");
                        TienDoLienKet::Loi { ma_loi: ma.into(), huong_dan: tin.into() }
                    }
                };
                if let Some(l) = me.khoa_tt().lien_ket.get_mut(&email).filter(|l| l.0 == so) {
                    l.1 = tien_do;
                }
            });
        }
        Ok(ra)
    }

    /// Nhận phiên CLI vừa ghi: đúng email và lượt còn hiệu lực mới đưa vào dùng.
    async fn nhan_phien(&self, email: &str, so: u64, auth: &Path) -> Result<(), (&'static str, &'static str)> {
        if tien_trinh::email_phien(auth).as_deref() != Some(email) {
            return Err(("email_khong_khop", "Bạn vừa duyệt bằng một tài khoản Grok khác. Mở liên kết trong cửa sổ ẩn danh, đăng nhập đúng tài khoản này rồi liên kết lại."));
        }
        const DAY: (&str, &str) = ("khong_luu_duoc", "Đã duyệt nhưng chưa ghi được xuống đĩa; kiểm tra dung lượng đĩa của w2a.");
        // Đang có lượt chat dùng phiên cũ thì chờ nó xong rồi mới thay tệp.
        let khoa = self.khoa_tt().tim(email).map(|t| t.khoa.clone()).unwrap_or_default();
        let _giu = khoa.lock().await;
        let dich = self.tep_phien(email);
        {
            let mut tt = self.khoa_tt();
            if tt.lien_ket.get(email).is_none_or(|l| l.0 != so) {
                return Err(("da_huy", "Lượt liên kết này đã bị huỷ."));
            }
            let mut ds = tt.ds.clone();
            let moi = if let Some(t) = ds.iter_mut().find(|t| t.email == email) {
                t.chet = false;
                false
            } else {
                ds.push(TaiKhoan { email: email.to_string(), chet: false, dung: Value::Null, khoa: khoa.clone() });
                true
            };
            dich.parent().map_or(Ok(()), tao_thu_muc_kin).map_err(|_| DAY)?;
            // Giữ phiên cũ trong thư mục chờ, không để trống đường dẫn đang dùng.
            // Chép thay vì liên kết cứng: hệ tệp không hỗ trợ hard link
            // vẫn liên kết lại được.
            let cu = auth.with_extension("cu");
            let co_cu = match std::fs::copy(&dich, &cu) {
                Ok(_) => true,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => false,
                Err(_) => return Err(DAY),
            };
            std::fs::rename(auth, &dich).map_err(|_| DAY)?;
            if self.luu_ds(&ds).is_err() {
                let hoan_tac = if co_cu { std::fs::rename(&cu, &dich) } else { std::fs::remove_file(&dich) };
                if hoan_tac.is_err() {
                    tracing::error!(module = ID, "không hoàn tác được việc thay phiên");
                }
                return Err(DAY);
            }
            tt.ds = ds;
            if moi {
                tt.them_vao_be(email, false);
            } else {
                tt.be.xu_ly_xong(email);
            }
            if co_cu {
                let _ = std::fs::remove_file(&cu);
            }
            tt.models.bo(email);
        }
        tracing::info!(module = ID, "đã liên kết một tài khoản");
        self.lam_moi_models_nen();
        Ok(())
    }
}

struct XoaThuMuc(PathBuf);

impl Drop for XoaThuMuc {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn tao_thu_muc_kin(p: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::DirBuilderExt;
    std::fs::DirBuilder::new().recursive(true).mode(0o700).create(p)
}

/// Model tài khoản đang được dùng, lấy từ thân `session/new`.
fn doc_models(phien: &Value) -> Vec<ThongTinModel> {
    let ds = phien["models"]["availableModels"].as_array().into_iter().flatten();
    ds.filter_map(|m| {
        let id = m["modelId"].as_str()?;
        Some(ThongTinModel { id: format!("{ID}/{id}"), nhan: m["name"].as_str().map(str::to_string), kha_nang: vec!["chat".into()], muc: MUC_SUY_NGHI.map(String::from).to_vec() })
    })
    .collect()
}

impl LienKetTaiKhoan for GrokCli {
    fn duong(&self) -> &'static str {
        "cli"
    }

    fn ten_duong(&self) -> &'static str {
        TEN
    }

    fn bat_dau<'a>(&'a self, email: &'a str) -> BoxFutureLienKet<'a> {
        Box::pin(async move { self.xin_ma(&email.trim().to_lowercase()).await })
    }

    /// Mã liên kết nằm sẵn trong địa chỉ, nên trình duyệt đã đăng nhập chỉ việc mở và đồng ý.
    fn mo_dang_nhap<'a>(&'a self, email: &'a str) -> BoxFutureMo<'a> {
        Box::pin(async move { self.xin_ma(&email.trim().to_lowercase()).await.map(|m| Some(m.url)) })
    }

    /// Trang xAI không quay về đâu cả: CLI đang chờ sẽ tự nhận phiên.
    fn nhan_dang_nhap<'a>(&'a self, email: &'a str, _url: &'a str) -> BoxFutureNhan<'a> {
        Box::pin(async move {
            for giay in 0..=CHO_NHAN_GIAY {
                match self.tien_do(email) {
                    TienDoLienKet::Xong => return Ok(()),
                    TienDoLienKet::Loi { huong_dan, .. } => return Err(huong_dan),
                    TienDoLienKet::ChuaBatDau => return Err("lượt liên kết đã bị huỷ".into()),
                    TienDoLienKet::Cho(_) if giay == CHO_NHAN_GIAY => {
                        let email = email.trim().to_lowercase();
                        let tt = self.khoa_tt();
                        match tt.lien_ket.get(&email) {
                            Some((so, TienDoLienKet::Cho(_))) => {
                                let auth = self.goc.join(format!("cho-{so:016x}")).join("auth.json");
                                if tien_trinh::email_phien(&auth).as_deref() == Some(email.as_str()) {
                                    break;
                                }
                                return Err("đã bấm «Allow» nhưng CLI chưa nhận được phiên. Bấm «Liên kết», mở địa chỉ hiện ra trên điện thoại hoặc máy tính của bạn rồi bấm «Allow» một lần; sau đó máy tự gia hạn".into());
                            }
                            Some((_, TienDoLienKet::Xong)) => return Ok(()),
                            Some((_, TienDoLienKet::Loi { huong_dan, .. })) => return Err(huong_dan.clone()),
                            _ => return Err("lượt liên kết đã bị huỷ".into()),
                        }
                    }
                    TienDoLienKet::Cho(_) => tokio::time::sleep(Duration::from_secs(1)).await,
                }
            }
            Err("đang xử lý liên kết, chờ thêm ít giây rồi kiểm tra lại".into())
        })
    }

    fn tien_do(&self, email: &str) -> TienDoLienKet {
        self.khoa_tt().lien_ket.get(&email.trim().to_lowercase()).map_or(TienDoLienKet::ChuaBatDau, |l| l.1.clone())
    }

    fn dung_duoc(&self, email: &str) -> Option<bool> {
        self.khoa_tt().tim(&email.trim().to_lowercase()).map(|t| !t.chet)
    }

    fn cac_muc(&self, email: &str) -> Vec<Value> {
        let tt = self.khoa_tt();
        let Some(m) = tt.han_muc.get(&email.trim().to_lowercase()) else {
            return Vec::new();
        };
        vec![json!({"ten": "chu_ky", "nhan": "Chu kỳ", "con_lai": null, "tong": null,
            "da_dung_pct": m["da_dung_pct"], "reset_luc": m["chu_ky_den"], "luc_do": m["luc_do"]})]
    }

    fn han_muc(&self, email: &str) -> Option<Value> {
        let email = email.trim().to_lowercase();
        let now = bay_gio();
        let mut tt = self.khoa_tt();
        let vai = tt.be.trang_thai("chat", now).into_iter().find(|s| s.id == email)?;
        let m = tt.han_muc.get(&email).cloned().unwrap_or(Value::Null);
        let dung_goc = tt.tim(&email).map_or(Value::Null, |t| t.dung.clone());
        // Đã sang chu kỳ mới mà chưa chat thì bộ đếm là 0, không ghép số cũ.
        let dung = if !m["chu_ky_den"].is_null() && dung_goc["den"] != m["chu_ky_den"] {
            json!({"luot": 0, "token": 0})
        } else {
            dung_goc
        };
        let het = vai.ly_do == Some(LyDo::HetHanMuc);
        Some(json!({"goi": m["goi"], "da_dung_pct": m["da_dung_pct"], "hoi_luc": vai.het_luc.filter(|_| het).map(|h| json!(h)).unwrap_or(m["chu_ky_den"].clone()),
            "het": het, "luot": dung["luot"], "token": dung["token"], "luc_do": m["luc_do"]}))
    }

    fn do_lai<'a>(&'a self, email: &'a str) -> Option<BoxFutureNhan<'a>> {
        let email_chuan = email.trim().to_lowercase();
        // Không có tài khoản hoặc phiên đã hỏng thì không có cách hỏi.
        self.khoa_tt().ds.iter().find(|t| t.email == email_chuan && !t.chet)?;
        Some(Box::pin(self.do_han_muc(email)))
    }

    fn go(&self, email: &str) {
        if let Err(tin) = self.go_tai_khoan(email) {
            tracing::error!(module = ID, "{tin}");
        }
    }
}

impl NhaCungCapChat for GrokCli {
    fn ma_nguoi(&self, email: &str) -> Option<String> {
        tien_trinh::ma_nguoi(&self.tep_phien(email))
    }

    fn dat_tam_dung(&self, email: &std::collections::BTreeSet<String>) {
        let mut tt = self.khoa_tt();
        tt.be.dat_tam_dung_email(email);
        // Mã đang chờ duyệt của tài khoản vừa dừng hết hiệu lực: duyệt muộn cũng không được nhận phiên.
        tt.lien_ket.retain(|e, l| !(matches!(l.1, TienDoLienKet::Cho(_)) && email.contains(e)));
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
        vec!["chat".into()]
    }

    fn phien_hong(&self) -> Vec<String> {
        self.khoa_tt().ds.iter().filter(|t| t.chet).map(|t| t.email.clone()).collect()
    }

    fn danh_sach_models(&self) -> Vec<ThongTinModel> {
        let (ds, cu) = {
            let tt = self.khoa_tt();
            (tt.danh_muc(), !tt.can_hoi_model().is_empty())
        };
        if cu {
            self.lam_moi_models_nen();
        }
        ds
    }

    fn chat<'a>(&'a self, than: &'a Value, stream: bool) -> BoxFutureChat<'a> {
        Box::pin(async move {
            let yc = doc_yeu_cau(than)?;
            let vo = VoTraLoi::moi(&yc.model);
            let (chu, k) = self.doc_tron(&yc, stream).await?;
            if !stream {
                return Ok(PhanHoiChat::Json(vo.tron(&chu, &k).to_string().into_bytes()));
            }
            let ra = vo.khuc(json!({"role": "assistant", "content": chu}), None) + &vo.cuoi(&k, than["stream_options"]["include_usage"] == true);
            Ok(PhanHoiChat::Sse(vec![ra.into_bytes()]))
        })
    }

    fn chat_luong<'a>(&'a self, than: &'a Value) -> BoxFutureLuong<'a> {
        Box::pin(async move {
            let yc = doc_yeu_cau(than)?;
            let kem = than["stream_options"]["include_usage"] == true;
            let vo = VoTraLoi::moi(&yc.model);
            let l = self.mo(&yc, None).await?;
            let me = self.tu_than.upgrade().ok_or_else(|| loi(503, format!("{TEN} đang dừng"), "shutting_down"))?;
            let han = Duration::from_secs(self.cau_hinh.phan_hoi_toi_da_giay);
            crate::luong_dung::bao_phuc_vu(&l.email);
            let nhan = crate::luong_dung::nhan_usage();
            Ok(KetQuaLuong::Luong(Box::pin(futures_util::stream::unfold(Some((me, vo, l, true, nhan)), move |st| async move {
                let (me, vo, mut l, dau, nhan) = st?;
                if dau {
                    let ra = vo.khuc(json!({"role": "assistant", "content": std::mem::take(&mut l.dau)}), None);
                    return Some((Ok(ra.into()), Some((me, vo, l, false, nhan))));
                }
                let su = match l.ket.take() {
                    Some(k) => Ok(Su::Xong(Ok(k))),
                    None => tokio::time::timeout(han, l.acp.nhan()).await.unwrap_or(Err(Hong::HetGio)),
                };
                match su {
                    Ok(Su::Chu(c)) => Some((Ok(vo.khuc(json!({"content": c}), None).into()), Some((me, vo, l, false, nhan)))),
                    Ok(Su::Xong(Ok(v))) => {
                        let k = ket_thuc(&v);
                        nhan(&k.dung);
                        me.xong_luot(l.acp, l.giu, l.email, k.dung["total_tokens"].as_u64().unwrap_or(0));
                        Some((Ok(vo.cuoi(&k, kem).into()), None))
                    }
                    Ok(Su::Xong(Err(h))) | Err(h) => {
                        let e = me.bao_hong(&l.email, &h);
                        tracing::warn!(module = ID, "stream chat dừng sớm");
                        let v = json!({"error": {"message": e.thong_diep, "type": "api_error", "code": e.code}});
                        Some((Ok(format!("data: {v}\n\n").into()), None))
                    }
                }
            }))))
        })
    }

    fn nhom(&self) -> Option<&str> {
        Some("grok")
    }

    fn dang_dung(&self) -> bool {
        !self.khoa_tt().ds.is_empty()
    }

    fn lien_ket(&self) -> Option<&dyn LienKetTaiKhoan> {
        Some(self)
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
        let mut tt = self.khoa_tt();
        let vai = tt.be.trang_thai("chat", bay_gio());
        let ds: Vec<Value> = vai
            .iter()
            .map(|s| {
                let vai_tro = s.vai_tro.ma();
                let mut m = Map::from_iter([("vai_tro".to_string(), json!(vai_tro))]);
                m.insert("tai_khoan".into(), json!(format!("tài khoản {}", s.thu_tu)));
                m.insert("ly_do".into(), json!(s.ly_do.map(LyDo::thong_diep)));
                m.insert("hoi_luc".into(), json!(s.het_luc));
                m.insert("han_muc".into(), tt.han_muc.get(&s.id).cloned().unwrap_or(Value::Null));
                Value::Object(m)
            })
            .collect();
        Some(json!({"tai_khoan": ds, "so_model": Some(tt.danh_muc().len()).filter(|n| *n > 0)}))
    }
}
