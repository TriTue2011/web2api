//! Module `chatgpt-web`: chatgpt.com bằng khoá phiên của tài khoản người dùng.
//!
//! Đo trên tài khoản Free thật ngày 24/12/2026, khai đúng tên `web2api`: danh sách model, hạn mức, tải tệp và chuyển giọng nói thành
//! chữ chạy được. Gửi tin thì máy chủ đòi mã xác minh do trang web tự sinh; phần đó tách ở [`xac_minh`]. Mỗi lượt đều hỏi lại máy
//! chủ, nên khi nó không đòi nữa thì trò chuyện và vẽ ảnh chạy mà không phải sửa gì.
//!
//! Mọi lượt gọi thẳng chatgpt.com ([`dich_vu`] ở bản này là rỗng).

mod dich_vu;
mod goi;
mod hoi_thoai;
pub mod xac_minh;

use std::pin::Pin;
use std::sync::{Arc, Mutex, MutexGuard, Weak};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use reqwest::Method;
use serde_json::{Map, Value, json};

use self::dich_vu::{DichVu, LuongDv, than_chat};
use self::goi::{Hong, Noi, loi, ma_sach};
use self::hoi_thoai::{BoBoc, Doc, anh_da_ve, than_gui};
use self::xac_minh::{ChuaCo, Doi, XacMinh};
use crate::anh_ai::yeu_cau::{self, AnhVao, YeuCau};
use crate::be_tai_khoan::{Be, LyDo, NghiViec};
use crate::cau_hinh::CauHinh;
use crate::codex::claims;
use crate::crypto::BoGiaiMaKhoa;
use crate::doc_sse::DocSse;
use crate::kho;
use crate::loi::LoiApi;
use crate::nha_cung_cap::{
    BoxFutureChat, BoxFutureLuong, BoxFutureTho, KetQuaLuong, NhaCungCapChat, PhanHoiChat, PhanHoiTho, SoNhaCungCap, ThongTinModel,
};
use crate::tin_chat::{self, Tin};
use crate::yeu_cau_tep::YeuCauTep;

const ID: &str = "chatgpt-web";
const TEN: &str = "ChatGPT Web";
const TIEN_TO: &str = "chatgpt-web";
const TRANG: &str = "https://chatgpt.com";
const UA: &str = concat!("web2api/", env!("CARGO_PKG_VERSION"));
const CHAT: &str = "chat";
const ANH: &str = "anh";
const NGHE: &str = "nghe";
/// Bao lâu hỏi lại model và hạn mức; hỏi hỏng thì hỏi lại sớm hơn.
const LAM_MOI_GIAY: u64 = 1800;
const LAM_MOI_KHI_HONG_GIAY: u64 = 120;
/// Phiên còn dưới chừng này thì đọc lại sớm, để khách không gặp lượt hỏng vì hết hạn.
const SAP_HET_GIAY: u64 = 2 * 86_400;
const CHO_ANH: Duration = Duration::from_secs(240);

fn bay_gio() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

fn uuid() -> String {
    crate::gemini_web::converter::tao_uuid_v4_hoa().to_lowercase()
}

#[derive(Clone)]
struct TaiKhoan {
    email: String,
    khoa: String,
    /// (mã, tên) theo đúng danh sách OpenAI trả cho tài khoản này.
    models: Vec<(String, String)>,
    /// (việc, số lượt còn, lúc đặt lại) theo lời OpenAI.
    con_lai: Vec<(String, i64, String)>,
    /// CHƯA xác nhận bộ nhớ ChatGPT của tài khoản đã tắt (mới nạp, chưa đọc được, hoặc vẫn bật sau khi tắt): không dùng (xem
    /// `tat_bo_nho`). Mặc định là chưa: lượt đầu sau khi nạp không được đi trước bước kiểm.
    /// Bộ nhớ ChatGPT của tài khoản: None = chưa kiểm được, Some(true) = bật mà không tắt được, Some(false) = đã tắt.
    /// Chỉ Some(false) mới được gửi câu của người gọi.
    nho_bat: Option<bool>,
}

impl TaiKhoan {
    /// Lúc phiên hết hạn, đọc từ chính khoá phiên.
    fn het_han(&self) -> Option<u64> {
        claims(&self.khoa)["exp"].as_u64()
    }
}

#[derive(Default)]
struct TrangThai {
    ds: Vec<TaiKhoan>,
    be: Be,
    hoi_lai_luc: u64,
    dang_hoi: bool,
    /// Lượt gửi tin gần nhất đi qua được: máy chủ không đòi xác minh, hoặc đã có phần đáp ứng.
    gui_duoc: bool,
}

pub struct ChatGptWeb {
    goc: String,
    cho_phep_loopback: bool,
    im_lang: Duration,
    tran: usize,
    xac_minh: Box<dyn XacMinh>,
    dich_vu: Option<DichVu>,
    tt: Mutex<TrangThai>,
    tu_than: Weak<Self>,
}

fn doc_phien(du_lieu: &Value) -> Result<String, &'static str> {
    du_lieu["access_token"]
        .as_str()
        .filter(|k| (20..=16_384).contains(&k.len()) && k.bytes().all(|b| b.is_ascii_graphic()))
        .map(str::to_string)
        .ok_or("Phiên ChatGPT thiếu khoá truy cập. Hãy đăng nhập lại.")
}

pub fn dang_ky(cau_hinh: &CauHinh, bo_giai_ma: &dyn BoGiaiMaKhoa, so: &SoNhaCungCap) {
    let bi_mat = match kho::doc_bi_mat_module_json(cau_hinh, ID, bo_giai_ma) {
        Ok(v) => v.unwrap_or(Value::Null),
        Err(e) => {
            tracing::warn!(module = ID, loi = %e, "không đọc được kho phiên, module không chạy");
            return;
        }
    };
    let cong_khai = kho::doc_cau_hinh_cong_khai_module(&cau_hinh.data_dir, ID).unwrap_or(Value::Null);
    // Khoá phiên chỉ được gửi tới OpenAI; địa chỉ khác chỉ dành cho kiểm thử trên chính máy này.
    let thu = cong_khai["co_so_url"].as_str().filter(|g| {
        cau_hinh.cho_phep_loopback && reqwest::Url::parse(g).is_ok_and(|u| u.host_str() == Some("127.0.0.1"))
    });
    let m = Arc::new_cyclic(|tu_than| ChatGptWeb {
        goc: thu.unwrap_or(TRANG).to_string(),
        cho_phep_loopback: cau_hinh.cho_phep_loopback,
        im_lang: Duration::from_secs(cau_hinh.phan_hoi_toi_da_giay),
        tran: cau_hinh.phan_hoi_toi_da_bytes(),
        xac_minh: Box::new(ChuaCo),
        dich_vu: DichVu::tu_cau_hinh(cau_hinh),
        tt: Mutex::default(),
        tu_than: tu_than.clone(),
    });
    m.nap_phien(bi_mat["phien_dang_nhap_tu_dong"].as_object().unwrap_or(&Map::new()));
    so.dang_ky(m);
}

/// Một lượt gửi tin đã được máy chủ nhận.
struct Luot {
    noi: Noi,
    doc: DocSse,
    tin: Doc,
}

impl Luot {
    /// Phần chữ kế tiếp; `None` khi hết.
    async fn ke(&mut self) -> Result<Option<String>, LoiApi> {
        while let Some(ds) = self.doc.ke().await.map_err(|e| loi(502, e, "upstream_error").loi)? {
            let moi: String = ds.iter().filter_map(|v| self.tin.nap(v)).collect();
            if let Some(e) = &self.tin.loi {
                return Err(loi(502, e, "upstream_error").loi);
            }
            if !moi.is_empty() {
                return Ok(Some(moi));
            }
        }
        Ok(self.tin.het())
    }
}

/// Câu trả lời đang chảy về, gọi thẳng hoặc qua dịch vụ.
enum Nguon {
    Thang(Box<Luot>),
    DichVu(LuongDv),
}

/// Câu trả lời đã gỡ lớp bọc escape (xem `BoBoc`), chung cho mọi đường.
struct TraLoi(Nguon, BoBoc);

impl TraLoi {
    async fn ke(&mut self) -> Result<Option<String>, LoiApi> {
        while !self.1.xong() {
            let m = match &mut self.0 {
                Nguon::Thang(l) => l.ke().await?,
                Nguon::DichVu(l) => l.ke().await.map_err(|h| h.loi)?,
            };
            if let Some(chu) = self.1.qua(m.as_deref()) {
                return Ok(Some(chu));
            }
        }
        Ok(None)
    }
}

struct Gui<'a> {
    tin: &'a [Tin],
    anh: &'a [AnhVao],
    model: &'a str,
    suy_nghi: Option<&'a str>,
    goi_y: &'a [&'a str],
}

type LuotThu<'a, T> = Pin<Box<dyn Future<Output = Result<T, Hong>> + Send + 'a>>;

fn khuc(id: &str, luc: u64, model: &str, delta: &Value, ket: Option<&str>) -> String {
    let k = json!({
        "id": id, "object": "chat.completion.chunk", "created": luc, "model": model,
        "choices": [{"index": 0, "delta": delta, "finish_reason": ket}]
    });
    format!("data: {k}\n\n")
}

/// Tên model sau tiền tố; trống là để ChatGPT tự chọn.
fn ten_model(than: &Value) -> &str {
    let m = than["model"].as_str().unwrap_or("");
    let m = m.strip_prefix(TIEN_TO).and_then(|m| m.strip_prefix('/')).unwrap_or(m);
    if m.is_empty() { "auto" } else { m }
}

impl ChatGptWeb {
    fn khoa_tt(&self) -> MutexGuard<'_, TrangThai> {
        self.tt.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn loi_het_tai_khoan(&self, kn: &str) -> LoiApi {
        let mut tt = self.khoa_tt();
        if tt.be.tat_ca_tam_dung() {
            return loi(503, "mọi tài khoản đang tạm dừng.", "accounts_paused").loi;
        }
        let ds = tt.be.trang_thai(kn, bay_gio());
        if ds.is_empty() {
            return loi(503, "chưa có tài khoản nào đăng nhập.", "no_account_available").loi;
        }
        let ly_do: Vec<String> = ds.iter().filter_map(|s| Some(format!("tài khoản {}: {}", s.thu_tu, s.ly_do?.thong_diep()))).collect();
        loi(503, &format!("không còn tài khoản dùng được ({}).", ly_do.join(" ; ")), "no_account_available").loi
    }

    /// Chạy `viec` với từng tài khoản tới khi có tài khoản làm được. Lỗi không thuộc về tài khoản thì không đổi tài khoản.
    /// `model` khác «auto» thì chỉ thử tài khoản có model đó: gói khác nhau có model khác nhau.
    async fn xoay<'a, T>(&self, kn: &str, model: &str, viec: impl Fn(TaiKhoan) -> LuotThu<'a, T> + Send + Sync) -> Result<T, LoiApi> {
        // Chưa hỏi được danh sách của một tài khoản thì chỉ giao model mà các tài khoản đã biết đều có (hoặc chưa ai biết là có).
        let biet = |t: &TaiKhoan| (!t.models.is_empty()).then(|| t.models.iter().any(|(m, _)| m == model));
        let chua_biet = {
            let tt = self.khoa_tt();
            crate::model_theo_tk::duoc_giao(tt.ds.iter().filter(|t| !tt.be.dang_tam_dung(&t.email)).map(biet), None)
        };
        let co = |t: &TaiKhoan| model == "auto" || biet(t).unwrap_or(chua_biet);
        // Tài khoản chưa kiểm bộ nhớ (vừa nạp phiên, việc nền chưa tới lượt) thì kiểm NGAY trong lượt này: chờ việc nền thì lượt
        // đầu sau mỗi lần khởi động hay thêm tài khoản luôn hỏng 503.
        let chua_kiem: Vec<String> = {
            let tt = self.khoa_tt();
            tt.ds.iter().filter(|t| co(t) && t.nho_bat.is_none() && !tt.be.dang_tam_dung(&t.email)).map(|t| t.khoa.clone()).collect()
        };
        if self.khoa_tt().be.tat_ca_tam_dung() {
            return Err(self.loi_het_tai_khoan(kn));
        }
        for k in chua_kiem {
            if let Some(bat) = self.tat_bo_nho(&k).await
                && let Some(x) = self.khoa_tt().ds.iter_mut().find(|x| x.khoa == k)
            {
                x.nho_bat = Some(bat);
            }
        }
        let ds: Vec<TaiKhoan> = {
            let mut tt = self.khoa_tt();
            let hop: Vec<TaiKhoan> = tt.ds.iter().filter(|t| co(t) && !tt.be.dang_tam_dung(&t.email)).cloned().collect();
            if !hop.is_empty() && hop.iter().all(|t| t.nho_bat != Some(false)) {
                return Err(loi(
                    503,
                    "chưa xác nhận được bộ nhớ ChatGPT đã tắt ở tài khoản nào (đang kiểm, hoặc bật mà không tắt được); w2a không gửi để câu của người này khỏi lộ sang người khác. Thử lại sau ít giây; vẫn vậy thì tắt ở Cài đặt → Cá nhân hoá → Bộ nhớ.",
                    "account_memory_on",
                )
                .loi);
            }
            let hop: Vec<TaiKhoan> = hop.into_iter().filter(|t| t.nho_bat == Some(false)).collect();
            // 404 chỉ khi không tài khoản nào có model này; có mà đang nghỉ thì để lỗi nói đúng lý do nghỉ.
            if hop.is_empty() && !tt.ds.is_empty() {
                return Err(loi(404, &format!("không tài khoản nào có model «{model}»."), "model_not_found").loi);
            }
            let ma = tt.be.thu_tu_thu_trong(kn, bay_gio(), |id| hop.iter().any(|t| t.email == id));
            ma.iter().filter_map(|m| hop.iter().find(|t| t.email == *m).cloned()).collect()
        };
        let mut loi_cuoi = None;
        for tk in ds {
            let email = tk.email.clone();
            // Danh sách chụp từ đầu lượt: tài khoản có thể vừa bị tạm dừng trong lúc thử tài khoản trước.
            if self.khoa_tt().be.dang_tam_dung(&email) {
                continue;
            }
            crate::luong_dung::bao_phuc_vu(&email);
            let h = match viec(tk).await {
                Ok(v) => return Ok(v),
                Err(h) => h,
            };
            tracing::warn!(module = ID, tinh_nang = kn, ma = h.loi.code.as_deref().unwrap_or(""), "tài khoản không làm được lượt này");
            let Some(l) = h.ly_do else { return Err(h.loi) };
            self.khoa_tt().be.bao_loi(&email, l, kn, h.hoi_sau, bay_gio());
            loi_cuoi = Some(if h.loi.ma == 503 { self.loi_het_tai_khoan(kn) } else { h.loi });
        }
        Err(loi_cuoi.unwrap_or_else(|| self.loi_het_tai_khoan(kn)))
    }

    fn go_khoi_dich_vu(&self, bo: Vec<TaiKhoan>) {
        let Some(me) = self.tu_than.upgrade().filter(|m| m.dich_vu.is_some()) else { return };
        if bo.is_empty() || tokio::runtime::Handle::try_current().is_err() {
            return;
        }
        tokio::spawn(async move {
            let Some(dv) = &me.dich_vu else { return };
            for t in &bo {
                dv.go(t).await;
            }
        });
    }

    async fn noi(&self, tk: &TaiKhoan) -> Result<Noi, Hong> {
        Noi::mo(&self.goc, &tk.khoa, self.cho_phep_loopback, self.im_lang).await
    }

    /// Hỏi máy chủ lượt này cần xác minh gì, đáp ứng nếu làm được, rồi gửi tin.
    async fn gui_tin(&self, noi: Noi, g: &Gui<'_>) -> Result<Luot, Hong> {
        let v = noi.json(noi.yeu_cau(Method::POST, "/backend-api/sentinel/chat-requirements").json(&json!({}))).await?;
        let doi = Doi::doc(&v);
        let them = if doi.0.is_empty() {
            Vec::new()
        } else {
            self.xac_minh.dap_ung(&doi).await.inspect_err(|_| self.khoa_tt().gui_duoc = false)?
        };
        let mut tep = Vec::new();
        for a in g.anh {
            tep.push(noi.tai_len(a).await?);
        }
        let luc = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0.0, |d| d.as_secs_f64());
        let than = than_gui(g.tin, &tep, g.model, g.suy_nghi, g.goi_y, luc);
        let mut rb = noi.yeu_cau(Method::POST, "/backend-api/f/conversation").header("Accept", "text/event-stream").json(&than);
        if let Some(t) = v["token"].as_str() {
            rb = rb.header("OpenAI-Sentinel-Chat-Requirements-Token", t);
        }
        for (k, v) in &them {
            rb = rb.header(k, v);
        }
        let r = noi.gui(rb).await?;
        self.khoa_tt().gui_duoc = true;
        Ok(Luot { doc: DocSse::moi(r, self.tran), tin: Doc::default(), noi })
    }

    async fn mo(&self, than: &Value) -> Result<(String, TraLoi), LoiApi> {
        let (tin, anh) = &tin_chat::doc(than, TEN)?;
        let model = ten_model(than);
        let (tim, suy_nghi) = (than["web_search_options"].is_object(), than["reasoning_effort"].as_str());
        let l = if let Some(dv) = &self.dich_vu {
            let than = &than_chat(tin, anh, model, suy_nghi, tim);
            Nguon::DichVu(self.xoay(CHAT, model, |tk| Box::pin(async move { dv.chat(&tk, than, self.im_lang, self.tran).await })).await?)
        } else {
            let g = &Gui { tin, anh, model, suy_nghi, goi_y: if tim { &["search"] } else { &[] } };
            Nguon::Thang(Box::new(self.xoay(CHAT, model, |tk| Box::pin(async move { self.gui_tin(self.noi(&tk).await?, g).await })).await?))
        };
        Ok((format!("{TIEN_TO}/{model}"), TraLoi(l, BoBoc::default())))
    }

    /// Vẽ một lượt: gửi lời nhờ, chờ công cụ vẽ ghi ảnh vào hội thoại, rồi tải về.
    async fn ve_mot(&self, noi: Noi, yc: &YeuCau, tin: &[Tin]) -> Result<Vec<Vec<u8>>, Hong> {
        let model = if yc.model.is_empty() { "auto" } else { &yc.model };
        let mut l = self.gui_tin(noi, &Gui { tin, anh: &yc.anh, model, suy_nghi: None, goi_y: &["picture_v2"] }).await?;
        let mut chu = String::new();
        while let Some(m) = l.ke().await? {
            chu += &m;
        }
        let hoi_thoai = l.tin.hoi_thoai.take().filter(|h| ma_sach(h)).ok_or_else(|| loi(502, "không cho biết hội thoại vừa mở", "upstream_shape_changed"))?;
        let han = tokio::time::Instant::now() + CHO_ANH;
        loop {
            let v = l.noi.json(l.noi.yeu_cau(Method::GET, &format!("/backend-api/conversation/{hoi_thoai}"))).await?;
            let ma = anh_da_ve(&v);
            if !ma.is_empty() {
                let mut anh = Vec::new();
                for m in &ma {
                    anh.push(l.noi.tai_ve(m, &hoi_thoai).await?);
                }
                return Ok(anh);
            }
            if v["async_status"].is_null() && !chu.is_empty() {
                let chu: String = chu.chars().take(300).collect();
                return Err(loi(502, &format!("không trả về ảnh. Lời của ChatGPT: «{chu}»"), "no_image"));
            }
            if tokio::time::Instant::now() >= han {
                return Err(loi(504, "vẽ ảnh quá lâu", "timeout"));
            }
            tokio::time::sleep(Duration::from_secs(5)).await;
        }
    }

    async fn ve(&self, yc: YeuCau) -> Result<PhanHoiTho, LoiApi> {
        if yc.mat_na.is_some() {
            return Err(yeu_cau::sai(format!("{TEN} chưa nhận «mask». Hãy mô tả chỗ cần sửa trong «prompt»."), "unsupported_parameter"));
        }
        let tin = &[Tin { vai: "user", chu: yeu_cau::loi_ve(&yc), anh: (0..yc.anh.len()).collect() }];
        let (yc, so) = (&yc, yc.so as usize);
        let mut anh = Vec::new();
        while anh.len() < so {
            let kq = self.xoay(ANH, "auto", |tk| {
                Box::pin(async move {
                    match &self.dich_vu {
                        Some(dv) => dv.ve(&tk, yc).await,
                        None => self.ve_mot(self.noi(&tk).await?, yc, tin).await,
                    }
                })
            });
            match kq.await {
                Ok(a) => anh.extend(a),
                Err(e) if anh.is_empty() => return Err(e),
                Err(e) => {
                    let thieu = format!("Chỉ vẽ được {}/{so} ảnh: {}", anh.len(), e.thong_diep);
                    return Ok(yeu_cau::tra_anh(&anh, yc.tra_url, Some(thieu)));
                }
            }
        }
        anh.truncate(so);
        Ok(yeu_cau::tra_anh(&anh, yc.tra_url, None))
    }

    async fn nghe(&self, yc: &YeuCauTep) -> Result<PhanHoiTho, LoiApi> {
        let tep = yc.tep.iter().find(|t| t.ten_truong == "file").ok_or_else(|| yeu_cau::sai("Thiếu tệp «file».", "missing_file"))?;
        let dang = yc.truong_dau("response_format").unwrap_or("json");
        if !matches!(dang, "json" | "text") {
            return Err(yeu_cau::sai(format!("{TEN} chỉ trả «json» hoặc «text»."), "unsupported_format"));
        }
        // Tên tệp khách gửi có thể chứa thông tin riêng; OpenAI chỉ cần đuôi để đoán dạng.
        let duoi = tep.ten_tep.rsplit_once('.').map(|(_, d)| d).filter(|d| (1..=5).contains(&d.len()) && d.bytes().all(|b| b.is_ascii_alphanumeric())).unwrap_or("mp3");
        let v = self
            .xoay(NGHE, "auto", |tk| {
                Box::pin(async move {
                    let noi = self.noi(&tk).await?;
                    let phan = reqwest::multipart::Part::bytes(tep.du_lieu.clone())
                        .file_name(format!("audio.{duoi}"))
                        .mime_str(&tep.kieu)
                        .map_err(|_| loi(400, "kiểu tệp âm thanh không hợp lệ", "invalid_request"))?;
                    let form = reqwest::multipart::Form::new().part("file", phan);
                    noi.json(noi.yeu_cau(Method::POST, "/backend-api/transcribe").multipart(form)).await
                })
            })
            .await?;
        let chu = v["text"].as_str().ok_or_else(|| loi(502, "không trả về chữ", "upstream_shape_changed").loi)?;
        let (kieu, than) = match dang {
            "text" => ("text/plain; charset=utf-8", chu.as_bytes().to_vec()),
            _ => ("application/json", json!({"text": chu}).to_string().into_bytes()),
        };
        Ok(PhanHoiTho { ma: 200, kieu: kieu.into(), than, retry_after: None })
    }

    /// Hỏi OpenAI model, hạn mức và yêu cầu xác minh của từng tài khoản. Hỏng thì giữ số cũ.
    fn lam_moi_nen(&self) {
        {
            let mut tt = self.khoa_tt();
            if tt.dang_hoi || tt.ds.is_empty() || bay_gio() < tt.hoi_lai_luc || tokio::runtime::Handle::try_current().is_err() {
                return;
            }
            tt.dang_hoi = true;
        }
        let Some(me) = self.tu_than.upgrade() else { return };
        tokio::spawn(async move {
            let ds = me.khoa_tt().ds.clone();
            let da_hoi: Vec<String> = ds.iter().map(|t| t.khoa.clone()).collect();
            let (mut du, mut gui_duoc, co_tk) = (true, false, !ds.is_empty());
            for t in ds {
                if let Some(bat) = me.tat_bo_nho(&t.khoa).await
                    && let Some(x) = me.khoa_tt().ds.iter_mut().find(|x| x.khoa == t.khoa)
                {
                    x.nho_bat = Some(bat);
                }
                match me.hoi_mot(&t.khoa).await {
                    Ok((models, con_lai, duoc)) => {
                        let mut tt = me.khoa_tt();
                        gui_duoc |= duoc;
                        if let Some(x) = tt.ds.iter_mut().find(|x| x.khoa == t.khoa) {
                            (x.models, x.con_lai) = (models, con_lai);
                        }
                    }
                    Err(h) => {
                        du = false;
                        tracing::warn!(module = ID, ma = h.loi.code.as_deref().unwrap_or(""), "chưa hỏi được model và hạn mức");
                        // Hết lượt hỏi danh sách không có nghĩa là hết lượt chuyển giọng nói: chỉ ghi nhận phiên hỏng.
                        if let Some(l) = h.ly_do.filter(|l| *l == LyDo::CanDangNhapLai) {
                            me.khoa_tt().be.bao_loi(&t.email, l, NGHE, h.hoi_sau, bay_gio());
                        }
                    }
                }
            }
            if let Some(dv) = me.dich_vu.as_ref().filter(|_| co_tk) {
                gui_duoc = dv.song().await;
                du &= gui_duoc;
            }
            let mut tt = me.khoa_tt();
            // Tài khoản thêm vào hay đổi phiên trong lúc đang hỏi thì chưa có danh sách model: lượt kế hỏi ngay, không đợi nửa giờ.
            let co_moi = tt.ds.iter().any(|t| !da_hoi.contains(&t.khoa));
            tt.hoi_lai_luc = if co_moi { 0 } else { bay_gio() + if du { LAM_MOI_GIAY } else { LAM_MOI_KHI_HONG_GIAY } };
            (tt.dang_hoi, tt.gui_duoc) = (false, gui_duoc);
        });
    }

    /// Tài khoản w2a dùng chung cho mọi người gọi API, nên bộ nhớ ChatGPT (công tắc tổng `m3m`, gồm cả «tham khảo lịch sử trò
    /// chuyện») phải tắt: đo 25/12 trên 3034, bộ nhớ bật thì hỏi «trạng thái đèn» ở hội thoại mới tinh vẫn ra trạng thái thiết bị mà
    /// trợ lý đã gửi qua tài khoản này từ trước — ai cầm khoá gọi chatgpt-web cũng đọc được. Cờ «trò chuyện tạm» và xoá hội thoại sau
    /// lượt không ngăn được. Đang bật thì tắt rồi đọc lại. Trả `Some(true)` khi vẫn bật, `None` khi chưa đọc được (giữ kết luận cũ).
    async fn tat_bo_nho(&self, khoa: &str) -> Option<bool> {
        let noi = Noi::mo(&self.goc, khoa, self.cho_phep_loopback, Duration::from_secs(30)).await.ok()?;
        let doc = async || noi.json(noi.yeu_cau(Method::GET, "/backend-api/settings/user")).await.ok().map(|v| v["settings"]["m3m"].as_bool());
        match doc().await? {
            Some(false) => return Some(false),
            Some(true) => {}
            None => {
                tracing::warn!(module = ID, "chatgpt.com không trả công tắc bộ nhớ theo khuôn đã biết, chưa kiểm được");
                return None;
            }
        }
        let tat = noi.yeu_cau(Method::PATCH, "/backend-api/settings/account_user_setting?feature=m3m&value=false");
        if let Err(h) = noi.json(tat).await {
            tracing::warn!(module = ID, ma = h.loi.code.as_deref().unwrap_or(""), "chưa tắt được bộ nhớ ChatGPT của tài khoản");
        }
        let con_bat = doc().await? != Some(false);
        if con_bat {
            tracing::warn!(module = ID, "bộ nhớ ChatGPT của tài khoản vẫn bật: không dùng tài khoản này");
        }
        Some(con_bat)
    }

    #[allow(clippy::type_complexity)]
    async fn hoi_mot(&self, khoa: &str) -> Result<(Vec<(String, String)>, Vec<(String, i64, String)>, bool), Hong> {
        let noi = Noi::mo(&self.goc, khoa, self.cho_phep_loopback, Duration::from_secs(30)).await?;
        let v = noi.json(noi.yeu_cau(Method::GET, "/backend-api/models?history_and_training_disabled=false")).await?;
        let models = model_nguoi_dung_thay(&v);
        let than = json!({"conversation_id": null, "timezone_offset_min": -420});
        let v = noi.json(noi.yeu_cau(Method::POST, "/backend-api/conversation/init").json(&than)).await?;
        let muc = v["limits_progress"].as_array().into_iter().flatten();
        let con = muc.filter_map(|l| Some((l["feature_name"].as_str()?.to_string(), l["remaining"].as_i64()?, l["reset_after"].as_str().unwrap_or("").to_string()))).collect();
        if self.dich_vu.is_some() {
            return Ok((models, con, true));
        }
        let v = noi.json(noi.yeu_cau(Method::POST, "/backend-api/sentinel/chat-requirements").json(&json!({}))).await?;
        Ok((models, con, Doi::doc(&v).0.is_empty() || self.xac_minh.san_sang()))
    }
}

/// Model mà ô chọn của chính ChatGPT cho tài khoản này thấy. `models` còn kèm model nội bộ và model gói này không chọn được;
/// phần được chọn nằm ở `versions` và `categories`. Phản hồi không có hai phần đó thì dùng cả danh sách.
fn model_nguoi_dung_thay(v: &Value) -> Vec<(String, String)> {
    let ds = |v: &Value, k: &str| v[k].as_array().cloned().unwrap_or_default();
    let chu = |v: &Value| v.as_str().map(str::to_string);
    let mut thay: std::collections::BTreeSet<String> = ds(v, "categories").iter().filter_map(|c| chu(&c["default_model"])).collect();
    for p in ds(v, "versions") {
        thay.extend(ds(&p, "slugs").iter().filter_map(chu));
        thay.extend(ds(&p, "intelligence_presets").iter().filter_map(|x| chu(&x["model_slug"])));
    }
    let an = |m: &Value| ds(m, "tags").iter().any(|t| t == "hidden");
    ds(v, "models")
        .iter()
        .filter_map(|m| Some((chu(&m["slug"])?, chu(&m["title"])?, an(m))))
        .filter(|(m, _, an)| thay.is_empty() || (thay.contains(m) && !an))
        .map(|(m, t, _)| (m, t))
        .collect()
}

impl NhaCungCapChat for ChatGptWeb {
    fn id(&self) -> &str {
        ID
    }

    fn ten(&self) -> &str {
        "ChatGPT Web (chatgpt.com)"
    }

    fn tien_to(&self) -> &str {
        TIEN_TO
    }

    fn cung_cap(&self) -> Vec<String> {
        [CHAT, ANH, "anh_sua", NGHE].map(str::to_string).to_vec()
    }

    /// Model trò chuyện và vẽ chỉ hiện khi gửi tin được, để không ai chọn phải thứ chắc chắn hỏng.
    fn danh_sach_models(&self) -> Vec<ThongTinModel> {
        self.lam_moi_nen();
        let tt = self.khoa_tt();
        if tt.ds.is_empty() {
            return Vec::new();
        }
        let m = |id: &str, nhan: &str, kn: &[&str]| ThongTinModel {
            id: format!("{TIEN_TO}/{id}"),
            nhan: Some(nhan.into()),
            kha_nang: kn.iter().map(|k| (*k).to_string()).collect(),
            muc: vec![],
        };
        let mut ra = vec![m("transcribe", "Giọng nói thành chữ", &[NGHE])];
        if tt.gui_duoc {
            let mut da_co = std::collections::BTreeSet::new();
            for (id, ten) in tt.ds.iter().flat_map(|t| &t.models) {
                if da_co.insert(id) {
                    ra.push(m(id, ten, &[CHAT]));
                }
            }
            ra.push(m("image", "Vẽ và sửa ảnh", &[ANH, "anh_sua"]));
        }
        ra
    }

    fn chat<'a>(&'a self, than: &'a Value, stream: bool) -> BoxFutureChat<'a> {
        Box::pin(async move {
            let (model, mut l) = self.mo(than).await?;
            let mut chu = String::new();
            while let Some(m) = l.ke().await? {
                chu += &m;
            }
            if chu.is_empty() {
                return Err(loi(502, "đóng lượt mà không trả lời", "upstream_error").loi);
            }
            let (id, luc) = (format!("chatcmpl-{}", uuid()), bay_gio());
            if stream {
                let dau = khuc(&id, luc, &model, &json!({"role": "assistant", "content": chu}), None);
                let cuoi = khuc(&id, luc, &model, &json!({}), Some("stop"));
                return Ok(PhanHoiChat::Sse(vec![format!("{dau}{cuoi}data: [DONE]\n\n").into_bytes()]));
            }
            let tron = json!({
                "id": id, "object": "chat.completion", "created": luc, "model": model,
                "choices": [{"index": 0, "message": {"role": "assistant", "content": chu}, "finish_reason": "stop"}],
                // chatgpt.com không báo số token.
                "usage": null
            });
            Ok(PhanHoiChat::Json(tron.to_string().into_bytes()))
        })
    }

    fn chat_luong<'a>(&'a self, than: &'a Value) -> BoxFutureLuong<'a> {
        Box::pin(async move {
            let (model, l) = self.mo(than).await?;
            let (id, luc) = (format!("chatcmpl-{}", uuid()), bay_gio());
            Ok(KetQuaLuong::Luong(Box::pin(futures_util::stream::unfold(Some((l, true)), move |tt| {
                let (id, model) = (id.clone(), model.clone());
                async move {
                    let (mut l, dau) = tt?;
                    Some(match l.ke().await {
                        Ok(Some(chu)) => {
                            let d = if dau { json!({"role": "assistant", "content": chu}) } else { json!({"content": chu}) };
                            (Ok(khuc(&id, luc, &model, &d, None).into()), Some((l, false)))
                        }
                        Ok(None) if !dau => (Ok(format!("{}data: [DONE]\n\n", khuc(&id, luc, &model, &json!({}), Some("stop"))).into()), None),
                        kq => {
                            let e = kq.err().unwrap_or_else(|| loi(502, "đóng lượt mà không trả lời", "upstream_error").loi);
                            tracing::warn!(module = ID, ma = e.code.as_deref().unwrap_or(""), "stream chat dừng sớm");
                            let v = json!({"error": {"message": e.thong_diep, "type": e.loai, "code": e.code}});
                            (Ok(format!("data: {v}\n\n").into()), None)
                        }
                    })
                }
            }))))
        })
    }

    fn goi_kha_nang<'a>(&'a self, _kha_nang: &'a str, than: &'a Value) -> BoxFutureTho<'a> {
        Box::pin(async move { self.ve(ve_tu_dong(yeu_cau::tu_json(than, TIEN_TO, TIEN_TO)?)).await })
    }

    fn goi_kha_nang_tep<'a>(&'a self, kha_nang: &'a str, yc: &'a YeuCauTep) -> BoxFutureTho<'a> {
        Box::pin(async move {
            if kha_nang == NGHE { self.nghe(yc).await } else { self.ve(ve_tu_dong(yeu_cau::tu_tep(yc, TIEN_TO, TIEN_TO)?)).await }
        })
    }

    fn dat_tam_dung(&self, email: &std::collections::BTreeSet<String>) {
        self.khoa_tt().be.dat_tam_dung_email(email);
    }

    fn nap_phien(&self, phien: &Map<String, Value>) {
        let mut moi: Vec<(u64, TaiKhoan)> = Vec::new();
        for (email, p) in phien {
            match doc_phien(&p["du_lieu"]) {
                Ok(khoa) => {
                    let luc = p["luc_dau"].as_u64().or_else(|| p["luc"].as_u64()).unwrap_or(0);
                    moi.push((luc, TaiKhoan { email: email.clone(), khoa, models: Vec::new(), con_lai: Vec::new(), nho_bat: None }));
                }
                Err(e) => tracing::warn!(module = ID, ly_do = e, "bỏ qua một phiên đã lưu"),
            }
        }
        moi.sort_by_key(|(luc, _)| *luc);
        let mut tt = self.khoa_tt();
        let (giu, bo) = std::mem::take(&mut tt.ds).into_iter().partition(|t| moi.iter().any(|(_, m)| m.email == t.email));
        tt.ds = giu;
        for t in &bo {
            tt.be.go(&t.email);
        }
        self.go_khoi_dich_vu(bo);
        for (_, tk) in moi {
            if let Some(t) = tt.ds.iter_mut().find(|t| t.email == tk.email) {
                if t.khoa != tk.khoa {
                    t.khoa = tk.khoa;
                    tt.be.xu_ly_xong(&tk.email);
                    tt.hoi_lai_luc = 0;
                }
            } else if tt.be.them_email(&tk.email).is_ok() {
                tt.ds.push(tk);
                tt.hoi_lai_luc = 0;
            } else {
                tracing::warn!(module = ID, "đã đủ tài khoản, phiên này không được dùng");
            }
        }
    }

    fn phien_hong(&self) -> Vec<String> {
        let ds = self.khoa_tt().be.trang_thai(NGHE, bay_gio());
        ds.into_iter().filter(|s| s.ly_do == Some(LyDo::CanDangNhapLai)).map(|s| s.id).collect()
    }

    fn phien_sap_het(&self) -> Vec<String> {
        let hong = self.phien_hong();
        let moc = bay_gio() + SAP_HET_GIAY;
        let tt = self.khoa_tt();
        tt.ds.iter().filter(|t| t.het_han().is_some_and(|h| h < moc) && !hong.contains(&t.email)).map(|t| t.email.clone()).collect()
    }

    fn kiem_phien<'a>(&'a self, du_lieu: &'a Value) -> crate::module_rust::BoxFuture<'a, Result<(), crate::nha_cung_cap::LoiPhien>> {
        Box::pin(async move { self.hoi_mot(&doc_phien(du_lieu)?).await.map(|_| ()).map_err(|h| crate::nha_cung_cap::LoiPhien {
            tam_thoi: h.ly_do != Some(LyDo::CanDangNhapLai),
            cau: h.loi.thong_diep,
        }) })
    }

    fn dang_dung(&self) -> bool {
        !self.khoa_tt().ds.is_empty()
    }

    fn con_tra_loi(&self) -> bool {
        self.khoa_tt().gui_duoc
    }

    fn vai_tro(&self, email: &str) -> Option<&'static str> {
        self.khoa_tt().be.vai_tro(NGHE, email, bay_gio())
    }

    fn nghi(&self, email: &str) -> Vec<NghiViec> {
        self.khoa_tt().be.nghi(email, bay_gio())
    }

    fn goi_tai_khoan(&self, email: &str) -> Option<String> {
        let tt = self.khoa_tt();
        let t = tt.ds.iter().find(|t| t.email.eq_ignore_ascii_case(email.trim()))?;
        claims(&t.khoa)["https://api.openai.com/auth"]["chatgpt_plan_type"].as_str().filter(|s| !s.is_empty()).map(str::to_owned)
    }

    fn trang_thai_suc_khoe(&self) -> Option<Value> {
        let mut tt = self.khoa_tt();
        let ds = tt.be.trang_thai(NGHE, bay_gio());
        let ds: Vec<Value> = ds
            .into_iter()
            .map(|s| {
                let t = tt.ds.iter().find(|t| t.email == s.id);
                let con: Vec<Value> = t.iter().flat_map(|t| &t.con_lai).map(|(v, n, l)| json!({"viec": v, "con_lai": n, "dat_lai": l})).collect();
                let goi = t.map(|t| claims(&t.khoa)["https://api.openai.com/auth"]["chatgpt_plan_type"].clone());
                json!({"thu_tu": s.thu_tu, "vai_tro": s.vai_tro.ma(), "ly_do": s.ly_do.map(LyDo::thong_diep), "hoi_luc": s.het_luc,
                    "goi": goi, "phien_het_luc": t.and_then(TaiKhoan::het_han), "han_muc": con})
            })
            .collect();
        Some(json!({"tai_khoan": ds, "gui_tin_duoc": tt.gui_duoc}))
    }
}

/// «image» là tên w2a đặt cho việc vẽ; phía ChatGPT để tự chọn model.
fn ve_tu_dong(mut yc: YeuCau) -> YeuCau {
    if yc.model == "image" {
        yc.model.clear();
    }
    yc
}

#[cfg(test)]
mod thu_model {
    use super::*;

    #[test]
    fn chi_lay_model_o_chon_cua_chatgpt_cho_thay() {
        let m = |s: &str, tags: Value| json!({"slug": s, "title": s.to_uppercase(), "tags": tags});
        let mut v = json!({
            "models": [m("gpt-a", json!([])), m("gpt-a-nghi", json!([])), m("auto", json!([])), m("noi-bo", json!(["hidden"])), m("goi-cao", json!([])), m("an-ma-co-ten", json!(["hidden"]))],
            "versions": [
                {"id": "a", "slugs": ["gpt-a", "an-ma-co-ten"], "intelligence_presets": [{"model_slug": "gpt-a-nghi"}, {"nhan": "không có model"}]},
                {"id": "auto", "slugs": ["auto"]}
            ],
            "categories": [{"category": "x", "default_model": "khong-co-trong-models"}]
        });
        let ten = |v: &Value| model_nguoi_dung_thay(v).into_iter().map(|(m, _)| m).collect::<Vec<_>>();
        assert_eq!(ten(&v), ["gpt-a", "gpt-a-nghi", "auto"]);
        // Chỉ có «categories» cũng đủ biết ô chọn có gì.
        v["versions"] = Value::Null;
        v["categories"] = json!([{"default_model": "goi-cao"}]);
        assert_eq!(ten(&v), ["goi-cao"]);
        // Không có phần nào nói về ô chọn thì không đoán: giữ cả danh sách.
        v["categories"] = Value::Null;
        assert_eq!(ten(&v).len(), 6);
    }
}
