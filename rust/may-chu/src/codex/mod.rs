//! Module `openaicodex`: trò chuyện bằng gói ChatGPT của người dùng qua Codex Responses API.
//!
//! Bản Rust của phần chat trong `modules/openaicodex` (Python). Đọc và ghi CÙNG tệp tài khoản
//! `bi_mat/mo-dun/openaicodex/tai_khoan.json`, giữ nguyên trường lạ, nên tài khoản đã đăng nhập ở bản Python dùng
//! tiếp được. KHÔNG chạy hai bản trên cùng thư mục dữ liệu: refresh token chỉ dùng một lần, hai bên cùng làm mới là
//! mất phiên.
//!
//! Hợp đồng đối chiếu với mã nguồn `openai/codex` (codex-rs, 12/2026): danh sách model ở `models?client_version=`, làm
//! mới token bằng JSON, các mã lỗi refresh token đã chết. Máy chủ xưng tên thật (`originator: web2api`).
//!
//! Chọn tài khoản theo [`crate::be_tai_khoan`] (tối đa 3, tài khoản 1 hồi lại thì quay về 1).
//! Đăng nhập lần đầu bằng mã thiết bị: xem [`lien_ket`].

mod dich;
mod lien_ket;

use std::collections::{BTreeSet, HashMap};
use std::sync::{Arc, Mutex, MutexGuard, Weak};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use base64::Engine as _;
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};

use crate::anh_ai::yeu_cau::{self, YeuCau};
use crate::be_tai_khoan::{Be, LoiBe, LyDo, NghiViec, TOI_DA_MOI_LOAI};
use crate::cau_hinh::CauHinh;
use crate::chuyen_tiep_openai::{ds_khoa, ket_noi_ghim};
use crate::crypto::BoGiaiMaKhoa;
use crate::doc_sse::DocSse;
use crate::kho;
use crate::loi::LoiApi;
use crate::model_theo_tk::ModelTheoTk;
use crate::nha_cung_cap::{
    BoxFutureChat, BoxFutureLuong, BoxFutureTho, KetQuaLuong, NhaCungCapChat, PhanHoiChat, PhanHoiTho, SoNhaCungCap, ThongTinModel,
};
use crate::yeu_cau_tep::YeuCauTep;
use crate::tuyen::{chuan_hoa_loi_thuong_nguon, doc_phan_hoi_co_tran};
use dich::DichSse;

const ID: &str = "openaicodex";
const TEN: &str = "Codex";
/// Tên tính năng tạo và sửa ảnh trong bể tài khoản.
const ANH: &str = "anh";
const TEP_TAI_KHOAN: &str = "bi_mat/mo-dun/openaicodex/tai_khoan.json";
/// Client công khai của Codex CLI (không phải bí mật).
const CLIENT_ID: &str = "app_EMoamEEZ73f0CkXaXp7hrann";
const UA: &str = concat!("web2api/", env!("CARGO_PKG_VERSION"));
/// Làm mới sớm khi token còn ít hơn chừng này giây.
const LAM_MOI_SOM: u64 = 300;
const TIMEOUT_NGAN: Duration = Duration::from_secs(45);
const DEM_MODELS_GIAY: u64 = 3600;
const HOI_LAI_MODELS_GIAY: u64 = 60;
const DEM_PHIEN_BAN_GIAY: u64 = 24 * 3600;
/// Phiên bản Codex dùng khi không hỏi được GitHub. Danh sách model lọc theo phiên bản nên bình thường lấy bản mới nhất.
const PHIEN_BAN_CODEX: &str = "0.179.0";

fn bay_gio() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// Đọc payload của JWT do chính tài khoản này giữ. Không kiểm chữ ký: chỉ lấy email, mã tài khoản, hạn; không cấp quyền.
pub(crate) fn claims(token: &str) -> Value {
    token
        .split('.')
        .nth(1)
        .and_then(|p| base64::engine::general_purpose::URL_SAFE_NO_PAD.decode(p.trim_end_matches('=')).ok())
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or(Value::Null)
}

fn ma_tai_khoan_chatgpt(c: &Value) -> &str {
    c["https://api.openai.com/auth"]["chatgpt_account_id"].as_str().unwrap_or("")
}

fn email_cua(c: &Value) -> &str {
    c["email"].as_str().or_else(|| c["https://api.openai.com/profile"]["email"].as_str()).unwrap_or("")
}

fn che_email(e: &str) -> String {
    match e.rsplit_once('@') {
        Some((ten, mien)) => format!("{}***@{mien}", ten.chars().next().map(String::from).unwrap_or_default()),
        None => String::new(),
    }
}

fn bam_hat(rt: &str) -> String {
    Sha256::digest(rt.as_bytes()).iter().map(|b| format!("{b:02x}")).collect()
}

/// Một tài khoản, giữ nguyên bản ghi JSON của kho (kể cả trường bản Rust không dùng).
struct TaiKhoan {
    du: Map<String, Value>,
    /// Mỗi tài khoản chỉ một lượt làm mới tại một thời điểm.
    khoa_lam_moi: Arc<tokio::sync::Mutex<()>>,
    /// Giữ cả phần lẻ của giây để phân biệt các yêu cầu gửi cùng giây.
    luc_gui: HashMap<String, Duration>,
}

impl TaiKhoan {
    fn chuoi(&self, k: &str) -> &str {
        self.du.get(k).and_then(Value::as_str).unwrap_or("")
    }

    fn ma(&self) -> &str {
        self.chuoi("ma_tai_khoan")
    }

    /// Hạn của access token; 0 = không biết.
    fn het_han(&self) -> u64 {
        claims(self.chuoi("access_token"))["exp"]
            .as_u64()
            .or_else(|| self.du.get("expires_at").and_then(Value::as_f64).map(|f| f as u64))
            .unwrap_or(0)
    }

    fn email(&self) -> String {
        match self.chuoi("email") {
            "" => email_cua(&claims(self.chuoi("access_token"))).to_string(),
            e => e.to_string(),
        }
    }

    /// OpenAI đã từ chối phiên này: chỉ đăng nhập lại mới dùng tiếp được.
    fn da_chet(&self) -> bool {
        matches!(self.chuoi("trang_thai"), "deactivated" | "vo_hieu")
    }

    fn ap_token(&mut self, t: &TokenMoi) {
        let c = claims(&t.access);
        self.du.insert("access_token".into(), json!(t.access));
        self.du.insert("refresh_token".into(), json!(t.refresh));
        self.du.insert("expires_at".into(), json!(c["exp"].as_u64().unwrap_or(t.het_han)));
        self.du.insert("trang_thai".into(), json!("hoat_dong"));
        self.du.insert("so_401".into(), json!(0));
        if !email_cua(&c).is_empty() {
            self.du.insert("email".into(), json!(email_cua(&c)));
        }
        if let Some(p) = c["https://api.openai.com/auth"]["chatgpt_plan_type"].as_str() {
            self.du.insert("plan".into(), json!(p));
        }
    }
}

struct TokenMoi {
    access: String,
    refresh: String,
    het_han: u64,
}

#[derive(Debug)]
enum LoiLamMoi {
    /// Refresh token không dùng được nữa: chờ người đăng nhập lại.
    Chet(LyDo),
    /// Lỗi tạm (mạng, máy chủ OAuth, kho không ghi được): giữ nguyên tài khoản.
    Tam(String),
    /// Bỏ qua tài khoản vừa tạm dừng, không thay lỗi của tài khoản trước.
    TamDung,
}

#[derive(Default)]
struct TrangThai {
    ds: Vec<TaiKhoan>,
    be: Be,
    tam_dung: BTreeSet<String>,
    /// Băm các refresh token quản trị đã dán mà đã đổi xong; đổi lại lần hai sẽ làm mất phiên.
    hat_da_doi: Vec<String>,
    hat_bi_tu_choi: Vec<String>,
    hat_khong_nhan: Vec<String>,
    hat_cho: Vec<String>,
    hat_thu_lai: u64,
    /// Có token mới chưa ghi được xuống đĩa.
    can_luu: bool,
    han_muc: HashMap<String, Value>,
    models: ModelTheoTk,
    dang_lam_moi_models: bool,
    phien_ban: Option<(u64, String)>,
}

impl TrangThai {
    fn duoc_dung(&self, t: &TaiKhoan) -> bool {
        !t.da_chet() && !self.be.dang_tam_dung(t.ma())
    }

    fn can_hoi_model(&self) -> Vec<String> {
        let now = bay_gio();
        self.ds.iter().filter(|t| self.duoc_dung(t) && self.models.can_hoi(t.ma(), now)).map(|t| t.ma().to_string()).collect()
    }

    /// Danh sách gộp của các tài khoản đang dùng được; tạm dừng hết thì vẫn cho xem danh sách đã biết.
    fn danh_muc(&self) -> Vec<ThongTinModel> {
        let dung_het = self.be.tat_ca_tam_dung();
        self.models.gop(self.ds.iter().filter(|t| self.duoc_dung(t) || (dung_het && !t.da_chet())).map(TaiKhoan::ma))
    }

    /// Model cho việc `kn` không chọn model, xét trong các tài khoản còn làm được việc đó.
    fn model_chung(&mut self, kn: &str) -> Option<String> {
        let ds = self.be.thu_tu_thu_trong(kn, bay_gio(), |_| true);
        self.models.chung(&ds)
    }
}

pub struct Codex {
    cau_hinh: CauHinh,
    /// Người dùng đã cài module này lúc khởi động.
    da_cai: bool,
    goc: String,
    goc_oauth: String,
    goc_github: String,
    tt: Mutex<TrangThai>,
    /// Trường cấp gốc lạ của kho dùng chung, giữ nguyên khi ghi.
    goc_kho: Mutex<Map<String, Value>>,
    khoa_hat: tokio::sync::Mutex<()>,
    /// Đếm lượt xin chia đều, xem [`Self::ung_vien`].
    luot_chia: std::sync::atomic::AtomicUsize,
    lien_ket: lien_ket::SoLienKet,
    tu_than: Weak<Self>,
}

/// Luôn đăng ký để liên kết được tài khoản đầu tiên mà không phải khởi động lại; chưa cài và chưa có tài khoản thì
/// [`NhaCungCapChat::dang_dung`] giữ nó ẩn. Kho hỏng thì KHÔNG chạy, để không ghi đè tài khoản đang có.
pub fn dang_ky(cau_hinh: &CauHinh, bo_giai_ma: &dyn BoGiaiMaKhoa, so: &SoNhaCungCap) {
    let doc = kho::doc_tep_bi_mat_rel_json(cau_hinh, TEP_TAI_KHOAN, bo_giai_ma)
        .and_then(|k| Ok((k, kho::doc_bi_mat_module_json(cau_hinh, ID, bo_giai_ma)?)));
    let (kho_tk, bi_mat) = match doc {
        Ok(v) => v,
        Err(e) => {
            tracing::warn!(module = ID, loi = %e, "không đọc được kho tài khoản, module không chạy");
            return;
        }
    };
    let da_cai = kho::co_cau_hinh_module(&cau_hinh.data_dir, ID);
    let thay = kho::doc_cau_hinh_cong_khai_module(&cau_hinh.data_dir, ID)
        .and_then(|c| c["co_so_url"].as_str().map(|s| s.trim().trim_end_matches('/').to_string()))
        .filter(|s| !s.is_empty());
    // Token chỉ được gửi tới OpenAI; địa chỉ thay thế chỉ dành cho kiểm thử trên chính máy này.
    if let Some(u) = &thay {
        let noi_bo = reqwest::Url::parse(u).is_ok_and(|u| u.host_str() == Some("127.0.0.1"));
        if !(noi_bo && cau_hinh.cho_phep_loopback) {
            tracing::warn!(module = ID, "«co_so_url» chỉ dùng được khi kiểm thử với 127.0.0.1, module không chạy");
            return;
        }
    }
    let hat = ds_khoa(bi_mat.as_ref().and_then(|b| b.get("refresh_token")).unwrap_or(&Value::Null));
    let cx = Codex::khoi_tao(cau_hinh.clone(), da_cai, thay, kho_tk, hat);
    so.dang_ky(cx);
}

/// Lỗi riêng của đường đổi hạt giống: đã đổi token nhưng chưa ghi được kho
/// thì không được đổi lại lần hai, khác hẳn lỗi làm mới thông thường.
enum LoiDoiHat {
    LamMoi(LoiLamMoi),
    DaDoiChuaLuu(String),
}

/// Kết quả nhận phiên vào bể tài khoản.
enum KetQuaNhan {
    DaNhan,
    DaDay,
    DaCo,
}

/// Kết quả một lần gọi hỏng đối với vòng chọn tài khoản.
enum Tiep {
    LamMoi,
    TaiKhoanKe,
    /// 403 không kèm mã cấu trúc: có thể do lớp chặn mạng/vùng chứ không do tài khoản. Đổi tài khoản kế nhưng CHƯA đánh dấu
    /// ai; chỉ ghi sổ các tài khoản này khi một tài khoản sau trả lời được (xem `ghi_so_403`).
    Chan403,
    /// Lỗi phía máy chủ hoặc mạng: thử thêm đúng một tài khoản, không đổ lỗi cho tài khoản nào.
    MayChu,
    Dung,
}

/// Lượt gọi đã mở: phần đầu đã dịch (`ra`) và phần còn lại của luồng.
struct DangMo {
    /// Tài khoản đang trả lời.
    ma: String,
    doc: DocSse,
    dich: DichSse,
    ra: Vec<u8>,
}

impl Codex {
    fn khoi_tao(
        cau_hinh: CauHinh,
        da_cai: bool,
        thay: Option<String>,
        kho_tk: Option<Value>,
        hat: Vec<String>,
    ) -> Arc<Self> {
        let mut tt = TrangThai::default();
        let da_co_kho = kho_tk.is_some();
        let kho_tk = kho_tk.unwrap_or(Value::Null);
        let goc_kho = kho_tk.as_object().cloned().unwrap_or_default();
        tt.hat_da_doi = match kho_tk["hat_giong_da_doi"].as_array() {
            Some(a) => a.iter().filter_map(Value::as_str).map(str::to_string).collect(),
            // Kho do bản Python tạo: nó đã đổi mọi token dán vào. Đổi lại lần hai sẽ làm OpenAI thu hồi phiên đang sống.
            None if da_co_kho => hat.iter().map(|h| bam_hat(h)).collect(),
            None => Vec::new(),
        };
        for (ten, dich) in [
            ("hat_giong_bi_tu_choi", &mut tt.hat_bi_tu_choi),
            ("hat_giong_khong_nhan", &mut tt.hat_khong_nhan),
        ] {
            if let Some(ds) = kho_tk[ten].as_array() {
                dich.extend(ds.iter().filter_map(Value::as_str).map(str::to_string));
            }
        }
        tt.hat_cho = hat.into_iter().filter(|h| tt.ket_qua_hat(h).is_none()).collect();
        for d in kho_tk["tai_khoan"].as_array().into_iter().flatten() {
            let Some(mut du) = d.as_object().cloned() else { continue };
            if du.get("ma_tai_khoan").and_then(Value::as_str).is_none_or(str::is_empty) {
                du.insert("ma_tai_khoan".into(), json!(format!("tk-{:016x}", rand::random::<u64>())));
            }
            tt.them_vao_be(TaiKhoan { du, khoa_lam_moi: Arc::default(), luc_gui: HashMap::new() });
        }
        let goc = thay.clone().unwrap_or_else(|| "https://chatgpt.com".into());
        let cx = Arc::new_cyclic(|w| Self {
            cau_hinh,
            da_cai,
            goc: format!("{goc}/backend-api/codex"),
            goc_oauth: thay.clone().unwrap_or_else(|| "https://auth.openai.com".into()),
            goc_github: thay.unwrap_or_else(|| "https://api.github.com".into()),
            tt: Mutex::new(tt),
            goc_kho: Mutex::new(goc_kho),
            khoa_hat: tokio::sync::Mutex::new(()),
            luot_chia: std::sync::atomic::AtomicUsize::new(0),
            lien_ket: lien_ket::SoLienKet::default(),
            tu_than: w.clone(),
        });
        cx.lam_moi_models_nen();
        cx
    }

    fn khoa_tt(&self) -> MutexGuard<'_, TrangThai> {
        self.tt.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Ghi kho nguyên tử khi đang giữ `tt`, để bản ghi sau không bị bản ghi trước đè.
    fn luu(&self, tt: &mut TrangThai) -> Result<(), String> {
        let ds: Vec<&Map<String, Value>> = tt.ds.iter().map(|t| &t.du).collect();
        let mut goc = self.goc_kho.lock().unwrap_or_else(|e| e.into_inner()).clone();
        goc.insert("tai_khoan".into(), json!(ds));
        goc.insert("hat_giong_da_doi".into(), json!(tt.hat_da_doi));
        goc.insert("hat_giong_bi_tu_choi".into(), json!(tt.hat_bi_tu_choi));
        goc.insert("hat_giong_khong_nhan".into(), json!(tt.hat_khong_nhan));
        let v = Value::Object(goc);
        let kq = kho::ghi_tep_bi_mat_rel_json(&self.cau_hinh, TEP_TAI_KHOAN, &v, false).map_err(|e| e.to_string());
        tt.can_luu = kq.is_err();
        if let Err(e) = &kq {
            tracing::error!(module = ID, loi = %e, "không ghi được kho tài khoản");
        }
        kq
    }

    async fn ket_noi(&self, goc: &str, timeout: Duration, luong: bool) -> Result<(reqwest::Client, String), LoiApi> {
        ket_noi_ghim(goc, TEN, self.cau_hinh.cho_phep_loopback, timeout, luong).await
    }

    // ── Token ──

    async fn doi_refresh(&self, rt: &str, ma: Option<&str>) -> Result<TokenMoi, LoiLamMoi> {
        let (client, goc) =
            self.ket_noi(&self.goc_oauth, TIMEOUT_NGAN, false).await.map_err(|e| LoiLamMoi::Tam(e.thong_diep))?;
        let rb = client
            .post(format!("{goc}/oauth/token"))
            .header("User-Agent", UA)
            .json(&json!({"grant_type": "refresh_token", "client_id": CLIENT_ID, "refresh_token": rt}));
        // Tài khoản có thể vừa bị tạm dừng trong lúc chuẩn bị kết nối.
        if let Some(ma) = ma {
            let mut tt = self.khoa_tt();
            let tk = tt.tim(ma).ok_or_else(|| LoiLamMoi::Tam("tài khoản vừa bị gỡ".into()))?;
            let email = tk.email().to_lowercase();
            if tt.be.dang_tam_dung(ma) || tt.tam_dung.contains(&email) {
                return Err(LoiLamMoi::TamDung);
            }
        }
        Self::doc_token(rb, rt).await
    }

    /// Gửi một yêu cầu tới `/oauth/token` và đọc token. `rt_cu` dùng khi máy chủ không cấp refresh token mới.
    async fn doc_token(rb: reqwest::RequestBuilder, rt_cu: &str) -> Result<TokenMoi, LoiLamMoi> {
        let tam = |s: &str| LoiLamMoi::Tam(s.to_string());
        let resp = rb
            .send()
            .await
            .map_err(|_| tam("không nối được máy chủ đăng nhập OpenAI"))?;
        let ma = resp.status().as_u16();
        let raw = doc_phan_hoi_co_tran(resp, 1024 * 1024, 1.0, TEN).await.map_err(|e| LoiLamMoi::Tam(e.thong_diep))?;
        let v: Value = serde_json::from_slice(&raw).unwrap_or(Value::Null);
        if ma == 200 {
            let access = v["access_token"].as_str().filter(|s| !s.is_empty());
            let access = access.ok_or_else(|| tam("máy chủ đăng nhập không trả access token"))?.to_string();
            return Ok(TokenMoi {
                access,
                refresh: v["refresh_token"].as_str().filter(|s| !s.is_empty()).unwrap_or(rt_cu).to_string(),
                het_han: v["expires_in"].as_u64().map_or(0, |s| bay_gio().saturating_add(s)),
            });
        }
        let code = v["error"]["code"].as_str().or_else(|| v["error"].as_str()).or_else(|| v["code"].as_str());
        let ly_do = code.map_or(LyDo::KhongRo, LyDo::tu_ma);
        tracing::warn!(module = ID, ma, "máy chủ đăng nhập từ chối cấp token");
        match ly_do {
            LyDo::CanDangNhapLai | LyDo::TaiKhoanBiKhoa => Err(LoiLamMoi::Chet(ly_do)),
            _ if ma == 401 => Err(LoiLamMoi::Chet(LyDo::CanDangNhapLai)),
            _ => Err(LoiLamMoi::Tam(format!("máy chủ đăng nhập trả HTTP {ma}"))),
        }
    }

    /// Làm mới tài khoản `ma` khi access token `cu` hết hạn hoặc bị từ chối; trả access token dùng được.
    ///
    /// Chạy trong tác vụ riêng: khách ngắt giữa chừng không được làm mất refresh token vừa nhận.
    async fn lam_moi(&self, ma: &str, cu: &str) -> Result<String, LoiLamMoi> {
        let Some(me) = self.tu_than.upgrade() else { return Err(LoiLamMoi::Tam("đang tắt".into())) };
        let (ma, cu) = (ma.to_string(), cu.to_string());
        tokio::spawn(async move { me.lam_moi_that(&ma, &cu).await })
            .await
            .unwrap_or_else(|_| Err(LoiLamMoi::Tam("tác vụ làm mới hỏng".into())))
    }

    async fn lam_moi_that(&self, ma: &str, cu: &str) -> Result<String, LoiLamMoi> {
        let mat = || LoiLamMoi::Tam("tài khoản vừa bị gỡ".to_string());
        let khoa = self.khoa_tt().tim(ma).ok_or_else(mat)?.khoa_lam_moi.clone();
        let _giu = khoa.lock().await;
        let rt = {
            let mut tt = self.khoa_tt();
            // Tài khoản có thể bị tạm dừng trong lúc chờ khoá.
            let email = tt.tim(ma).ok_or_else(mat)?.email().to_lowercase();
            if tt.be.dang_tam_dung(ma) || tt.tam_dung.contains(&email) {
                return Err(LoiLamMoi::TamDung);
            }
            let tk = tt.tim(ma).ok_or_else(mat)?;
            let (at, rt) = (tk.chuoi("access_token").to_string(), tk.chuoi("refresh_token").to_string());
            if at != cu {
                return Ok(at); // lượt khác vừa làm mới xong
            }
            if rt.is_empty() {
                tt.danh_dau_chet(ma, LyDo::CanDangNhapLai);
                let _ = self.luu(&mut tt);
                return Err(LoiLamMoi::Chet(LyDo::CanDangNhapLai));
            }
            // Refresh token chỉ dùng một lần: phải chắc kho ghi được TRƯỚC khi đốt nó.
            self.luu(&mut tt).map_err(LoiLamMoi::Tam)?;
            rt
        };
        let kq = self.doi_refresh(&rt, Some(ma)).await;
        let mut tt = self.khoa_tt();
        match kq {
            Ok(t) => {
                tt.tim(ma).ok_or_else(mat)?.ap_token(&t);
                self.luu(&mut tt).map_err(LoiLamMoi::Tam)?;
                tracing::info!(module = ID, tai_khoan = ma, "đã làm mới token");
                Ok(t.access)
            }
            Err(LoiLamMoi::Chet(ld)) => {
                tt.danh_dau_chet(ma, ld);
                let _ = self.luu(&mut tt);
                Err(LoiLamMoi::Chet(ld))
            }
            Err(e) => Err(e),
        }
    }

    /// Nhận phiên mới: cùng tài khoản thì thay phiên cũ. Chờ lượt làm mới đang chạy của tài khoản đó xong, để token cũ về
    /// muộn không đè token mới.
    async fn nhan_token(&self, t: &TokenMoi) -> KetQuaNhan {
        let khoa = self.khoa_tt().cung_tai_khoan(t).map(|tk| tk.khoa_lam_moi.clone());
        let _giu = match &khoa {
            Some(k) => Some(k.lock().await),
            None => None,
        };
        self.khoa_tt().them_hoac_cap_nhat(t)
    }

    /// Chỉ ghi dấu đã dùng sau khi máy chủ cấp phiên.
    async fn doi_mot_hat(&self, hat: &str) -> Result<&'static str, LoiDoiHat> {
        // Cập nhật phiên, ghi dấu và lưu kho trong cùng một lần giữ tt.
        let t = match self.doi_refresh(hat, None).await {
            Ok(t) => t,
            Err(LoiLamMoi::Chet(ld)) => {
                let mut tt = self.khoa_tt();
                tt.ghi_hat(hat, if ld == LyDo::TaiKhoanBiKhoa { "khoa:" } else { "chet:" });
                let _ = self.luu(&mut tt);
                return Err(LoiDoiHat::LamMoi(LoiLamMoi::Chet(ld)));
            }
            Err(e) => return Err(LoiDoiHat::LamMoi(e)),
        };
        let khoa = self.khoa_tt().cung_tai_khoan(&t).map(|tk| tk.khoa_lam_moi.clone());
        let _giu = match &khoa {
            Some(k) => Some(k.lock().await),
            None => None,
        };
        let mut tt = self.khoa_tt();
        let dau = match tt.them_hoac_cap_nhat(&t) {
            KetQuaNhan::DaNhan => "",
            KetQuaNhan::DaDay => "day:",
            KetQuaNhan::DaCo => "trung:",
        };
        tt.ghi_hat(hat, dau);
        // Token đã đổi xong: lỗi ghi kho phải tách khỏi lỗi đổi token để bên gọi không đổi lại lần hai.
        self.luu(&mut tt).map_err(LoiDoiHat::DaDoiChuaLuu)?;
        Ok(dau)
    }

    /// Đổi các refresh token quản trị vừa dán thành tài khoản, mỗi token đúng một lần.
    async fn doi_hat_giong(&self) {
        let Some(me) = self.tu_than.upgrade() else { return };
        let _ = tokio::spawn(async move { me.doi_hat_giong_that().await }).await;
    }

    async fn doi_hat_giong_that(&self) {
        let _giu = self.khoa_hat.lock().await;
        loop {
            let hat = {
                let mut tt = self.khoa_tt();
                if tt.hat_thu_lai > bay_gio() {
                    return;
                }
                let Some(h) = tt.hat_cho.first().cloned() else { return };
                if tt.ket_qua_hat(&h).is_some() {
                    tt.hat_cho.retain(|hat| hat != &h);
                    continue;
                }
                if self.luu(&mut tt).is_err() {
                    return;
                }
                h
            };
            let kq = self.doi_mot_hat(&hat).await;
            let mut tt = self.khoa_tt();
            match kq {
                // doi_mot_hat đã ghi_hat và luu trong cùng một lần giữ tt, không ghi dấu lại ở đây.
                Ok(_dau) => {}
                Err(LoiDoiHat::LamMoi(LoiLamMoi::Chet(ld))) => {
                    tracing::warn!(module = ID, ly_do = ld.thong_diep(), "refresh token dán vào không dùng được");
                }
                Err(LoiDoiHat::DaDoiChuaLuu(e)) => {
                    tracing::warn!(module = ID, loi = %e, "đã đổi refresh token dán vào nhưng chưa ghi được kho, sẽ ghi lại sau");
                    tt.hat_thu_lai = bay_gio().saturating_add(60);
                    return;
                }
                Err(LoiDoiHat::LamMoi(LoiLamMoi::Tam(e))) => {
                    tracing::warn!(module = ID, loi = %e, "chưa đổi được refresh token dán vào, sẽ thử lại");
                    tt.hat_thu_lai = bay_gio().saturating_add(60);
                    return;
                }
                Err(_) => return,
            }
            drop(tt);
        }
    }

    /// Đổi ngay một refresh token vừa dán. Token chỉ dùng được một lần nên đổi được cũng là đã thêm xong tài khoản.
    async fn doi_token_dan_tay(&self, hat: &str) -> Result<(), String> {
        let _giu = self.khoa_hat.lock().await;
        {
            let mut tt = self.khoa_tt();
            if let Some(kq) = tt.ket_qua_hat(hat) {
                // Lần ghi trước hỏng thì ghi lại cho xong mới báo thành công.
                if tt.can_luu {
                    self.luu(&mut tt).map_err(|_| "Chưa ghi được kho tài khoản.".to_string())?;
                }
                return kq;
            }
            // Kho không ghi được thì không đổi: đổi xong mà không lưu là mất tài khoản.
            self.luu(&mut tt).map_err(|_| "Không ghi được kho tài khoản nên chưa đổi token này.".to_string())?;
        }
        let dau = self.doi_mot_hat(hat).await.map_err(|e| match e {
            LoiDoiHat::LamMoi(LoiLamMoi::Chet(ld)) => ld.thong_diep().to_string(),
            LoiDoiHat::LamMoi(LoiLamMoi::TamDung) => "Tài khoản đang tạm dừng.".into(),
            LoiDoiHat::DaDoiChuaLuu(_) => "Đã đổi token nhưng chưa ghi được kho tài khoản.".into(),
            LoiDoiHat::LamMoi(LoiLamMoi::Tam(e)) => format!("Chưa đổi được token, hãy thử lại: {e}"),
        })?;
        TrangThai::ket_qua_dau(dau)
    }

    // ── Gọi chat ──

    fn dat_tieu_de(rb: reqwest::RequestBuilder, access: &str) -> reqwest::RequestBuilder {
        let rb = rb.header("originator", "web2api").header("User-Agent", UA).bearer_auth(access);
        match ma_tai_khoan_chatgpt(&claims(access)) {
            "" => rb,
            id => rb.header("ChatGPT-Account-ID", id),
        }
    }

    /// Bí mật của một tài khoản, để che khỏi mọi thông điệp lỗi.
    fn nhay_cam(&self, ma: &str) -> Vec<String> {
        self.khoa_tt().tim(ma).map_or_else(Vec::new, |t| {
            ["access_token", "refresh_token"].iter().map(|k| t.chuoi(k).to_string()).filter(|s| !s.is_empty()).collect()
        })
    }

    /// Nhận cả mã hết hạn mức riêng của Codex và các mã dùng chung.
    fn ly_do_codex(ma: &str) -> LyDo {
        match ma {
            "usage_limit_reached" | "usage_not_included" => LyDo::HetHanMuc,
            _ => LyDo::tu_ma(ma),
        }
    }

    /// Phân loại lỗi theo mã trạng thái và mã có cấu trúc, báo cho bể tài khoản.
    fn xu_ly_loi(&self, kn: &str, tk: &str, tieu_de: &reqwest::header::HeaderMap, raw: &[u8], loi: &mut LoiApi) -> Tiep {
        let so = |k: &str| tieu_de.get(k).and_then(|v| v.to_str().ok()).and_then(|s| s.trim().parse::<f64>().ok());
        let e = serde_json::from_slice::<Value>(raw).ok().map_or(Value::Null, |v| v["error"].clone());
        let ly_do_ma = e["code"].as_str().map_or(LyDo::KhongRo, Self::ly_do_codex);
        let now = bay_gio();
        match loi.ma {
            401 => Tiep::LamMoi,
            403 => {
                // 403 cũng đến từ lớp chặn mạng/vùng: chỉ coi là hỏng hẳn khi OpenAI nói rõ bằng mã.
                if ly_do_ma == LyDo::KhongRo {
                    // Không có mã cấu trúc (hoặc mã lạ): chưa biết lỗi của tài khoản hay của đường mạng, nên không đánh dấu
                    // ở đây. Mọi tài khoản cùng 403 là lỗi chung (IP bị chặn), đánh dấu là cả bể nghỉ oan.
                    return Tiep::Chan403;
                }
                let mut tt = self.khoa_tt();
                if ly_do_ma == LyDo::TaiKhoanBiKhoa {
                    tt.danh_dau_chet(tk, ly_do_ma);
                    let _ = self.luu(&mut tt);
                } else {
                    tt.be.bao_loi(tk, LyDo::KhongRo, kn, None, now);
                }
                Tiep::TaiKhoanKe
            }
            402 | 429 => {
                let het_goi = loi.ma == 402
                    || e["type"].as_str().is_some_and(|ma| Self::ly_do_codex(ma) == LyDo::HetHanMuc)
                    || ly_do_ma == LyDo::HetHanMuc;
                let hoi = e["resets_at"].as_u64().map(|m| m.saturating_sub(now)).or_else(|| {
                    // Chỉ cửa sổ ĐÃ ĐẦY mới cho biết lúc hồi; cửa sổ còn chỗ hồi lúc khác.
                    ["primary", "secondary"]
                        .iter()
                        .filter(|w| so(&format!("x-codex-{w}-used-percent")).is_some_and(|p| p >= 100.0))
                        .filter_map(|w| so(&format!("x-codex-{w}-reset-at")))
                        .map(|m| (m as u64).saturating_sub(now))
                        .max()
                });
                let hoi = hoi.or_else(|| so("retry-after").map(|s| s as u64));
                let ld = if het_goi { LyDo::HetHanMuc } else { LyDo::QuaTai };
                self.khoa_tt().be.bao_loi(tk, ld, kn, hoi, now);
                if let Some(h) = hoi {
                    loi.tieu_de.push(("Retry-After".into(), h.max(1).to_string()));
                }
                Tiep::TaiKhoanKe
            }
            500..=599 => Tiep::MayChu,
            _ => Tiep::Dung,
        }
    }

    /// Một tài khoản sau đã trả lời được trong khi các tài khoản trước nhận 403 không mã: lúc này mới biết lỗi nằm ở chính
    /// các tài khoản đó, ghi sổ nghỉ như mọi lỗi lạ (cùng quy tắc `nghi_ngo` của `chuyen_tiep_openai::chat_mo`).
    fn ghi_so_403(&self, kn: &str, cac: &[String]) {
        let now = bay_gio();
        let mut tt = self.khoa_tt();
        for tk in cac {
            tt.be.bao_loi(tk, LyDo::KhongRo, kn, None, now);
        }
    }

    fn ghi_han_muc(&self, tk: &str, h: &reqwest::header::HeaderMap, luc_gui: Duration) {
        let doc = |k: &str| h.get(k).and_then(|v| v.to_str().ok()).map(str::trim).filter(|s| !s.is_empty());
        let so = |k: &str| doc(k).and_then(|s| s.parse::<f64>().ok()).filter(|p| p.is_finite());
        let mut ra = Map::new();
        for (w, nhan) in [("primary", "chinh"), ("secondary", "phu")] {
            if let Some(p) = so(&format!("x-codex-{w}-used-percent")).filter(|p| *p >= 0.0) {
                ra.insert(nhan.into(), json!({
                    "da_dung_pct": p.min(100.0),
                    "cua_so_phut": so(&format!("x-codex-{w}-window-minutes")),
                    "hoi_luc": so(&format!("x-codex-{w}-reset-at"))
                }));
            }
        }
        if !ra.is_empty() {
            self.khoa_tt().ghi_cac_muc(tk, ra, luc_gui, None);
        }
    }

    /// Đọc xong phản hồi mới ghi từng cửa sổ của đúng tài khoản.
    async fn do_han_muc(&self, email: &str) -> Result<(), String> {
        let email = email.trim().to_lowercase();
        let dung = "Tài khoản đang tạm dừng.";
        let mat = "Tài khoản chưa liên kết hoặc đã bị gỡ.";
        let phien = "Chưa làm mới được phiên Codex, hãy thử lại hoặc liên kết lại.";
        let mang = "Không kết nối được máy chủ hạn mức Codex, hãy thử lại sau.";
        let la = "Máy chủ trả hạn mức không đúng khuôn, vẫn giữ số cũ.";
        let ma = {
            let tt = self.khoa_tt();
            if tt.tam_dung.contains(&email) {
                return Err(dung.into());
            }
            let tk = tt.ds.iter()
                .filter(|t| !email.is_empty() && t.email().eq_ignore_ascii_case(&email))
                .min_by_key(|t| t.da_chet()).ok_or(mat)?;
            if tk.da_chet() {
                return Err("Phiên Codex không còn dùng được, hãy liên kết lại.".into());
            }
            tk.ma().to_string()
        };
        let (mut access, het_han) = self.access_duoc_dung(&ma).ok_or(dung)?;
        let mut da_lam_moi = false;
        if access.is_empty() || (het_han > 0 && het_han <= bay_gio().saturating_add(LAM_MOI_SOM)) {
            if self.khoa_tt().be.dang_tam_dung(&ma) {
                return Err(dung.into());
            }
            match self.lam_moi(&ma, &access).await {
                Ok(a) => (access, da_lam_moi) = (a, true),
                Err(LoiLamMoi::Tam(_)) if !access.is_empty() && het_han > bay_gio() => {}
                Err(LoiLamMoi::TamDung) => return Err(dung.into()),
                Err(_) => return Err(phien.into()),
            }
        }
        let goc = self.goc.strip_suffix("/codex").ok_or(mang)?;
        let (client, goc) = self.ket_noi(goc, TIMEOUT_NGAN, false).await.map_err(|_| mang)?;
        let url = format!("{goc}/wham/usage");
        let (resp, luc_gui) = loop {
            {
                let tt = self.khoa_tt();
                if tt.tam_dung.contains(&email) || tt.be.dang_tam_dung(&ma) {
                    return Err(dung.into());
                }
                if !tt.ds.iter().any(|t| t.ma() == ma && t.email().eq_ignore_ascii_case(&email)) {
                    return Err(mat.into());
                }
            }
            let rb = Self::dat_tieu_de(client.get(&url), &access);
            let luc_gui = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
            let resp = rb.send().await.map_err(|_| mang)?;
            match resp.status().as_u16() {
                200 => break (resp, luc_gui),
                401 if !da_lam_moi => {
                    if self.khoa_tt().be.dang_tam_dung(&ma) {
                        return Err(dung.into());
                    }
                    da_lam_moi = true;
                    access = self.lam_moi(&ma, &access).await.map_err(|e| match e {
                        LoiLamMoi::TamDung => dung,
                        _ => phien,
                    })?;
                }
                401 => return Err(phien.into()),
                403 => return Err("Máy chủ từ chối cho xem hạn mức (403), vẫn giữ số cũ.".into()),
                st => return Err(format!("Chưa lấy được hạn mức (HTTP {st}), hãy thử lại sau.")),
            }
        };
        let raw = doc_phan_hoi_co_tran(resp, 256 * 1024, 0.25, TEN).await
            .map_err(|_| "Không đọc được hạn mức hoặc phản hồi vượt quá 256 KB.")?;
        let v: Value = serde_json::from_slice(&raw).map_err(|_| la)?;
        let goi = match &v["plan_type"] {
            Value::Null => None,
            Value::String(s) if !s.trim().is_empty() => Some(s),
            _ => return Err(la.into()),
        };
        let mut ra = Map::new();
        for (k, ten) in [("primary_window", "chinh"), ("secondary_window", "phu")] {
            let Some(w) = v["rate_limit"].get(k) else { continue };
            if w.is_null() {
                continue;
            }
            let Some(p) = w.get("used_percent").ok_or(la)?.as_f64().filter(|p| *p >= 0.0) else {
                continue;
            };
            let p = p.min(100.0);
            let phut = match w.get("limit_window_seconds").ok_or(la)? {
                Value::Null => None,
                s => Some(s.as_u64().filter(|n| *n > 0).ok_or(la)? as f64 / 60.0),
            };
            let hoi = match w.get("reset_at").ok_or(la)? {
                Value::Null => None,
                s => Some(s.as_u64().ok_or(la)?),
            };
            ra.insert(ten.into(), json!({"da_dung_pct": p, "cua_so_phut": phut, "hoi_luc": hoi}));
        }
        if ra.is_empty() {
            return Err(la.into());
        }
        let mut tt = self.khoa_tt();
        tt.tim(&ma).filter(|t| t.email().eq_ignore_ascii_case(&email)).ok_or(mat)?;
        // Tên gói là một từ ngắn; thứ khác (kể cả mã phiên bị phản chiếu) không được lưu.
        let goi = goi.map(String::as_str)
            .filter(|s| s.len() <= 32 && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-'));
        tt.ghi_cac_muc(&ma, ra, luc_gui, goi);
        Ok(())
    }

    /// Thứ tự thử: đang dùng, dự phòng, còn lại. Mọi tài khoản đều nghỉ thì vẫn thử một tài khoản sắp hồi nhất.
    /// Tài khoản dùng được cho tính năng `kn`, theo thứ tự thử.
    /// Các tài khoản có model được gọi, theo thứ tự thử.
    /// `chia_deu` (yêu cầu có `"chia_deu": true`, dùng khi nhiều việc viết mã chạy cùng lúc): mỗi lượt bắt đầu từ một tài khoản khoẻ
    /// khác nhau. Không đụng con trỏ «đang dùng», nên mọi lượt thường vẫn dùng hết một tài khoản rồi mới sang tài khoản kế.
    fn ung_vien(&self, kn: &str, model: &str, chia_deu: bool) -> Vec<String> {
        let mut tt = self.khoa_tt();
        let model = format!("{ID}/{}", model.strip_prefix("openaicodex/").unwrap_or(model));
        let TrangThai { ds, be, models, .. } = &mut *tt;
        let song: Vec<String> = ds.iter().filter(|t| !t.da_chet() && !be.dang_tam_dung(t.ma())).map(|t| t.ma().to_string()).collect();
        let mut ds = be.thu_tu_thu_trong(kn, bay_gio(), |ma| models.co(&song, ma, &model));
        if chia_deu && ds.len() > 1 {
            let n = self.luot_chia.fetch_add(1, std::sync::atomic::Ordering::Relaxed) % ds.len();
            ds.rotate_left(n);
        }
        ds
    }

    fn access_duoc_dung(&self, ma: &str) -> Option<(String, u64)> {
        let mut tt = self.khoa_tt();
        if tt.be.dang_tam_dung(ma) {
            return None;
        }
        tt.tim(ma).map(|t| (t.chuoi("access_token").to_string(), t.het_han()))
    }

    /// Mọi tài khoản đều không dùng được vì lý do cần người: nêu nguyên nhân từng tài khoản, không lộ email.
    fn loi_het_tai_khoan(&self, kn: &str) -> LoiApi {
        let mut tt = self.khoa_tt();
        if tt.be.tat_ca_tam_dung() {
            return LoiApi::new(503, "Mọi tài khoản Codex đang tạm dừng.", Some("api_error"), Some("accounts_paused"));
        }
        let ds = tt.be.trang_thai(kn, bay_gio());
        let ly_do: Vec<String> = ds
            .iter()
            .filter_map(|s| Some(format!("tài khoản {}: {}", s.thu_tu, s.ly_do?.thong_diep())))
            .collect();
        let tin = if ds.is_empty() {
            "Codex chưa có tài khoản nào.".to_string()
        } else {
            format!("Không còn tài khoản Codex dùng được ({}).", ly_do.join(" ; "))
        };
        LoiApi::new(503, tin, Some("api_error"), Some("no_account_available"))
    }

    /// Gọi Codex, đổi tài khoản tới khi nguồn BẮT ĐẦU trả lời.
    async fn mo(&self, than: &Value, con_lai: &mut Option<std::vec::IntoIter<String>>) -> Result<DangMo, LoiApi> {
        self.mo_chat(than, con_lai, None).await
    }

    async fn mo_chat(
        &self, than: &Value, con_lai: &mut Option<std::vec::IntoIter<String>>, loi_giua_cau: Option<LoiApi>,
    ) -> Result<DangMo, LoiApi> {
        let model = than["model"].as_str().unwrap_or("");
        let model = model.strip_prefix("openaicodex/").unwrap_or(model);
        let yc = dich::yeu_cau(than, model)?;
        self.mo_yeu_cau_voi_loi("chat", than, yc, con_lai, loi_giua_cau).await
    }

    /// `kn` là tính năng đang gọi: hết lượt vẽ không làm tài khoản ngừng trò chuyện, và ngược lại.
    async fn mo_yeu_cau(
        &self, kn: &str, than: &Value, yc: Value, con_lai: &mut Option<std::vec::IntoIter<String>>,
    ) -> Result<DangMo, LoiApi> {
        self.mo_yeu_cau_voi_loi(kn, than, yc, con_lai, None).await
    }

    async fn mo_yeu_cau_voi_loi(
        &self, kn: &str, than: &Value, yc: Value, con_lai: &mut Option<std::vec::IntoIter<String>>,
        loi_giua_cau: Option<LoiApi>,
    ) -> Result<DangMo, LoiApi> {
        if !self.khoa_tt().hat_cho.is_empty() {
            self.doi_hat_giong().await;
        }
        {
            let mut tt = self.khoa_tt();
            if tt.can_luu && self.luu(&mut tt).is_err() {
                return Err(LoiApi::new(503, "Codex: không ghi được kho tài khoản", Some("api_error"), Some("storage_error")));
            }
        }
        if self.khoa_tt().be.tat_ca_tam_dung() {
            return Err(self.loi_het_tai_khoan(kn));
        }
        let (client, goc) = self.ket_noi(&self.goc, Duration::from_secs(self.cau_hinh.phan_hoi_toi_da_giay), true).await?;
        let url = format!("{goc}/responses");
        let phien = yc["prompt_cache_key"].as_str().unwrap_or("").to_string();
        let mut loi_cuoi: Option<LoiApi> = None;
        let mut da_loi_may_chu = false;
        // Tài khoản nhận 403 không mã trong lượt này, chờ biết tài khoản khác có trả lời được không mới ghi sổ.
        let mut nghi_403: Vec<String> = Vec::new();
        let mut co_403_co_ma = false;

        // Chốt danh sách sau khi đổi hạt giống; mở lại chỉ thử những tài khoản chưa đi qua.
        let ds = con_lai.get_or_insert_with(|| self.ung_vien(kn, than["model"].as_str().unwrap_or(""), than["chia_deu"] == true).into_iter());
        'tai_khoan: while ds.len() > 0 {
            // Lượt khác có thể vừa ghi nghỉ. Chỉ chọn trong phần còn lại, giữ thứ tự đã chốt
            // giữa các tài khoản khoẻ; không còn ai khoẻ thì để bể chọn tài khoản tạm nghỉ sắp hồi.
            let dung_duoc = self.khoa_tt().be.thu_tu_thu_trong(kn, bay_gio(), |id| {
                ds.as_slice().iter().any(|ma| ma == id)
            });
            let Some(i) = ds.as_slice().iter().position(|ma| dung_duoc.contains(ma)) else { break };
            ds.as_mut_slice()[..=i].rotate_right(1);
            let Some(ma) = ds.next() else { break };
            let Some((mut access, het_han)) = self.access_duoc_dung(&ma) else { continue };
            let mut da_lam_moi = false;
            if access.is_empty() || (het_han > 0 && het_han <= bay_gio().saturating_add(LAM_MOI_SOM)) {
                if self.khoa_tt().be.dang_tam_dung(&ma) {
                    continue;
                }
                match self.lam_moi(&ma, &access).await {
                    Ok(a) => (access, da_lam_moi) = (a, true),
                    Err(LoiLamMoi::Tam(_)) if !access.is_empty() && het_han > bay_gio() => {} // token cũ còn hạn
                    Err(LoiLamMoi::Chet(_) | LoiLamMoi::TamDung) => continue,
                    Err(LoiLamMoi::Tam(e)) => {
                        loi_cuoi = Some(loi_502(format!("Codex: chưa làm mới được phiên ({e})"), "session_refresh_failed"));
                        continue;
                    }
                }
            }
            loop {
                let rb = client.post(&url).header("Accept", "text/event-stream").header("session-id", &phien).json(&yc);
                if self.khoa_tt().be.dang_tam_dung(&ma) {
                    continue 'tai_khoan;
                }
                let mut loi;
                let rb = Self::dat_tieu_de(rb, &access);
                let luc_gui = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
                let tiep = match rb.send().await {
                    Err(e) => {
                        loi = if e.is_timeout() {
                            LoiApi::new(504, "Codex không trả lời kịp", Some("api_error"), Some("timeout"))
                        } else {
                            loi_502("Không kết nối được Codex".into(), "upstream_unreachable")
                        };
                        Tiep::MayChu
                    }
                    Ok(resp) => {
                        self.ghi_han_muc(&ma, resp.headers(), luc_gui);
                        let tieu_de = resp.headers().clone();
                        let st = resp.status().as_u16();
                        let tran = self.cau_hinh.phan_hoi_toi_da_bytes();
                        let nhay_cam = self.nhay_cam(&ma);
                        let raw = if st == 200 {
                            let mut m = DangMo {
                                ma: ma.clone(),
                                doc: DocSse::moi(resp, tran),
                                dich: DichSse::moi(than, bay_gio(), nhay_cam.clone()),
                                ra: Vec::new(),
                            };
                            match m.cho_bat_dau().await {
                                Ok(()) => {
                                    self.ghi_so_403(kn, &nghi_403);
                                    return Ok(m);
                                }
                                Err((code, tin)) => {
                                    // Lỗi báo trong luồng nhưng trước chữ đầu: vẫn đổi tài khoản được như lỗi HTTP.
                                    let het = matches!(Self::ly_do_codex(&code), LyDo::HetHanMuc | LyDo::QuaTai);
                                    loi = LoiApi::new(if het { 429 } else { 502 }, tin.as_str(), None, Some(&code));
                                    json!({"error": {"code": code, "message": tin}}).to_string().into_bytes()
                                }
                            }
                        } else {
                            let raw = doc_phan_hoi_co_tran(resp, tran, self.cau_hinh.phan_hoi_toi_da_mb, TEN).await?;
                            loi = chuan_hoa_loi_thuong_nguon(st, &raw, TEN, &nhay_cam);
                            raw
                        };
                        self.xu_ly_loi(kn, &ma, &tieu_de, &raw, &mut loi)
                    }
                };
                match tiep {
                    Tiep::Dung => return Err(loi),
                    Tiep::LamMoi if !da_lam_moi => {
                        if self.khoa_tt().be.dang_tam_dung(&ma) {
                            continue 'tai_khoan;
                        }
                        da_lam_moi = true;
                        match self.lam_moi(&ma, &access).await {
                            Ok(a) => {
                                access = a;
                                continue;
                            }
                            Err(LoiLamMoi::Chet(_) | LoiLamMoi::TamDung) => {}
                            Err(LoiLamMoi::Tam(e)) => {
                                let tin = format!("Codex: chưa làm mới được phiên ({e})");
                                loi_cuoi = Some(loi_502(tin, "session_refresh_failed"));
                            }
                        }
                        continue 'tai_khoan;
                    }
                    Tiep::LamMoi => {
                        self.khoa_tt().be.bao_loi(&ma, LyDo::PhienHetHan, kn, None, bay_gio());
                        continue 'tai_khoan;
                    }
                    Tiep::MayChu => {
                        loi_cuoi = Some(loi);
                        if std::mem::replace(&mut da_loi_may_chu, true) {
                            break 'tai_khoan;
                        }
                        continue 'tai_khoan;
                    }
                    Tiep::Chan403 => {
                        nghi_403.push(ma.clone());
                        continue 'tai_khoan;
                    }
                    Tiep::TaiKhoanKe => {
                        // 403 của OpenAI không phải lỗi quyền của khách w2a: báo như hết tài khoản.
                        if loi.ma != 403 {
                            loi_cuoi = Some(loi);
                        } else {
                            co_403_co_ma = true;
                        }
                        continue 'tai_khoan;
                    }
                }
            }
        }
        if self.khoa_tt().be.tat_ca_tam_dung() {
            return Err(self.loi_het_tai_khoan(kn));
        }
        // Mở lại sau lỗi giữa câu mà không tài khoản nào trả lời được: khách luôn nhận lỗi giữa câu, dù tài khoản còn lại
        // hỏng vì 403, làm mới phiên, 5xx hay hết giờ.
        if let Some(loi) = loi_giua_cau {
            return Err(loi);
        }
        // Có tài khoản 403 kèm mã (đã bị đánh dấu) thì câu «chưa ai bị đánh dấu» là sai: báo hết tài khoản như cũ.
        if loi_cuoi.is_none() && !nghi_403.is_empty() && !co_403_co_ma {
            // Mọi tài khoản thử đều 403 không mã: nói đúng chuyện đó, không bịa lý do «hết tài khoản».
            let tin = format!(
                "{TEN}: OpenAI từ chối (403) ở cả {} tài khoản đã thử, có thể địa chỉ máy chủ bị chặn; chưa tài khoản nào bị đánh dấu hỏng.",
                nghi_403.len()
            );
            return Err(LoiApi::new(502, tin, Some("api_error"), Some("upstream_forbidden")));
        }
        Err(loi_cuoi.unwrap_or_else(|| self.loi_het_tai_khoan(kn)))
    }

    /// Đọc trọn câu trả lời (không stream, hoặc combo cần xét chuyển nguồn).
    async fn doc_tron(&self, than: &Value) -> Result<(DichSse, Vec<u8>), LoiApi> {
        let mut con_lai = None;
        let mut loi_giua_cau = None;
        'thu_lai: loop {
            let mut m = self.mo_chat(than, &mut con_lai, loi_giua_cau.take()).await?;
            while !m.dich.xong() {
                if let Err((code, tin)) = m.them().await {
                    let ld = Self::ly_do_codex(&code);
                    let het = matches!(ld, LyDo::HetHanMuc | LyDo::QuaTai);
                    let loi = LoiApi::new(if het { 429 } else { 502 }, tin, Some(if het { "rate_limit_error" } else { "api_error" }), Some(&code));
                    if het {
                        self.khoa_tt().be.bao_loi(&m.ma, ld, "chat", None, bay_gio());
                        // Khách chưa nhận chữ nào, có thể bỏ câu dở và đọc lại từ đầu.
                        if con_lai.as_ref().is_some_and(|ds| ds.len() > 0) {
                            loi_giua_cau = Some(loi);
                            continue 'thu_lai;
                        }
                    }
                    return Err(loi);
                }
            }
            if let Some(tk) = self.khoa_tt().tim(&m.ma) {
                crate::luong_dung::bao_phuc_vu(&tk.email());
            }
            return Ok((m.dich, m.ra));
        }
    }

    // ── Ảnh ──

    async fn ve_mot(&self, yc: &YeuCau) -> Result<(Vec<u8>, String, crate::luong_dung::Token), LoiApi> {
        // Token chờ đổi có thể là tài khoản đầu tiên: đổi trước khi chốt số vòng.
        self.doi_hat_giong().await;
        let mut loi_cuoi = None;
        let so_tk = self.khoa_tt().ds.len();
        for _ in 0..so_tk {
            // Tài khoản trước vừa hết lượt thì tài khoản kế có thể thuộc gói khác, model khác.
            let co_san = self.khoa_tt().model_chung(ANH);
            let model = match co_san {
                Some(m) => m,
                None => {
                    self.khoa_tt().models.hoi_lai_neu_trong();
                    self.hoi_models().await?;
                    self.khoa_tt().model_chung(ANH).unwrap_or_default()
                }
            };
            let than = json!({"model": model});
            let gui = dich::yeu_cau_anh(yc, model.strip_prefix("openaicodex/").unwrap_or(&model));
            let mut m = match self.mo_yeu_cau(ANH, &than, gui, &mut None).await {
                Ok(m) => m,
                Err(e) if e.code.as_deref() == Some("accounts_paused") => return Err(e),
                // Mọi tài khoản có model này đều hết lượt; tài khoản còn lượt mà thuộc gói khác thì vẽ bằng model của nó.
                Err(e) if e.ma == 429 && self.khoa_tt().model_chung(ANH).is_some_and(|m| m != model) => {
                    loi_cuoi = Some(e);
                    continue;
                }
                Err(e) => return Err(loi_cuoi.unwrap_or(e)),
            };
            loop {
                if m.dich.xong() {
                    if let Some(a) = m.dich.anh.pop() {
                        let mut token = crate::luong_dung::Token::default();
                        token.nhan(&m.dich.tron()["usage"]);
                        return Ok((a, m.ma, token));
                    }
                    let noi: String = m.dich.chu().chars().take(300).collect();
                    let tin = if noi.is_empty() { "Codex không vẽ ảnh nào.".into() } else { format!("Codex không vẽ: {noi}") };
                    return Err(loi_502(tin, "no_image"));
                }
                if let Err((code, tin)) = m.them().await {
                    // Hết lượt vẽ thường chỉ lộ ra khi model đã bắt đầu gọi công cụ.
                    let ly_do = Self::ly_do_codex(&code);
                    if !matches!(ly_do, LyDo::HetHanMuc | LyDo::QuaTai) {
                        return Err(loi_502(tin, &code));
                    }
                    self.khoa_tt().be.bao_loi(&m.ma, ly_do, ANH, None, bay_gio());
                    loi_cuoi = Some(LoiApi::new(429, tin, Some("api_error"), Some(&code)));
                    break;
                }
            }
        }
        if self.khoa_tt().be.tat_ca_tam_dung() {
            return Err(self.loi_het_tai_khoan(ANH));
        }
        Err(loi_cuoi.unwrap_or_else(|| self.loi_het_tai_khoan(ANH)))
    }

    async fn ve(&self, yc: YeuCau) -> Result<PhanHoiTho, LoiApi> {
        let mut anh = Vec::new();
        let mut phuc_vu = None;
        let mut token = crate::luong_dung::Token::default();
        let mut thieu = None;
        for _ in 0..yc.so {
            match self.ve_mot(&yc).await {
                Ok((a, ma, dung)) => {
                    anh.push(a);
                    phuc_vu = Some(ma);
                    token.cong(dung);
                }
                Err(e) if anh.is_empty() => return Err(e),
                // Các ảnh đã vẽ đã tính vào hạn mức: trả về kèm lời báo thiếu, không bỏ đi.
                Err(e) => {
                    thieu = Some(format!("Chỉ vẽ được {}/{} ảnh: {}", anh.len(), yc.so, e.thong_diep));
                    break;
                }
            }
        }
        // Một lượt dù vẽ nhiều ảnh: tính cho tài khoản vẽ thành công cuối cùng.
        if let Some(ma) = phuc_vu
            && let Some(tk) = self.khoa_tt().tim(&ma)
        {
            crate::luong_dung::bao_phuc_vu_voi_token(&tk.email(), token);
        }
        Ok(yeu_cau::tra_anh(&anh, yc.tra_url, thieu))
    }

    // ── Danh sách model ──

    fn lam_moi_models_nen(&self) {
        let (Ok(rt), Some(me)) = (tokio::runtime::Handle::try_current(), self.tu_than.upgrade()) else { return };
        {
            let mut tt = self.khoa_tt();
            if (tt.ds.is_empty() && tt.hat_cho.is_empty()) || std::mem::replace(&mut tt.dang_lam_moi_models, true) {
                return;
            }
        }
        rt.spawn(async move {
            me.doi_hat_giong().await;
            let kq = me.hoi_models().await;
            me.khoa_tt().dang_lam_moi_models = false;
            if let Err(e) = kq {
                tracing::warn!(module = ID, loi = %e.thong_diep, "chưa lấy được danh sách model");
            }
        });
    }

    /// Phiên bản Codex mới nhất (hỏi GitHub một lần mỗi ngày): OpenAI chỉ liệt kê model mà phiên bản khai báo dùng được.
    async fn phien_ban_codex(&self) -> String {
        if let Some((luc, v)) = &self.khoa_tt().phien_ban
            && bay_gio().saturating_sub(*luc) < DEM_PHIEN_BAN_GIAY
        {
            return v.clone();
        }
        let hoi = async {
            let (client, goc) = self.ket_noi(&self.goc_github, TIMEOUT_NGAN, false).await.ok()?;
            let url = format!("{goc}/repos/openai/codex/releases/latest");
            let resp = client.get(url).header("User-Agent", "web2api").send().await.ok()?;
            let raw = doc_phan_hoi_co_tran(resp, 8 * 1024 * 1024, 8.0, "GitHub").await.ok()?;
            let v: Value = serde_json::from_slice(&raw).ok()?;
            let so = v["tag_name"].as_str()?.strip_prefix("rust-v")?;
            let hop_le = so.split('.').count() == 3 && so.split('.').all(|p| p.parse::<u32>().is_ok());
            hop_le.then(|| so.to_string())
        };
        let v = hoi.await.unwrap_or_else(|| PHIEN_BAN_CODEX.to_string());
        self.khoa_tt().phien_ban = Some((bay_gio(), v.clone()));
        v
    }

    /// Hỏi danh sách model của mọi tài khoản đã tới lúc hỏi lại. Chỉ báo lỗi khi không tài khoản nào cho được danh sách.
    async fn hoi_models(&self) -> Result<(), LoiApi> {
        let ds = self.khoa_tt().can_hoi_model();
        let mut loi_dau = None;
        for ma in ds {
            let (sau, ds) = match self.lay_models(&ma).await {
                Ok(ds) => (DEM_MODELS_GIAY, ds),
                Err(e) => {
                    loi_dau.get_or_insert(e);
                    (HOI_LAI_MODELS_GIAY, Vec::new())
                }
            };
            self.khoa_tt().models.nhan(&ma, bay_gio().saturating_add(sau), ds);
        }
        if !self.khoa_tt().danh_muc().is_empty() {
            return Ok(());
        }
        Err(loi_dau.unwrap_or_else(|| self.loi_het_tai_khoan("chat")))
    }

    async fn lay_models(&self, ma: &str) -> Result<Vec<ThongTinModel>, LoiApi> {
        let phien_ban = self.phien_ban_codex().await;
        let (client, goc) = self.ket_noi(&self.goc, TIMEOUT_NGAN, false).await?;
        let nghi = || LoiApi::new(503, "Tài khoản Codex đang tạm dừng.", Some("api_error"), Some("accounts_paused"));
        let (mut access, het_han) = self.access_duoc_dung(ma).ok_or_else(nghi)?;
        if access.is_empty() || (het_han > 0 && het_han <= bay_gio().saturating_add(LAM_MOI_SOM)) {
            access = self.lam_moi(ma, &access).await.map_err(|_| loi_502("Codex: chưa làm mới được phiên".into(), "session_refresh_failed"))?;
        }
        if self.khoa_tt().be.dang_tam_dung(ma) {
            return Err(nghi());
        }
        let resp = Self::dat_tieu_de(client.get(format!("{goc}/models?client_version={phien_ban}")), &access)
            .send()
            .await
            .map_err(|_| loi_502("Không kết nối được Codex".into(), "upstream_unreachable"))?;
        let ma_http = resp.status().as_u16();
        let raw = doc_phan_hoi_co_tran(resp, 8 * 1024 * 1024, 8.0, TEN).await?;
        if ma_http != 200 {
            return Err(chuan_hoa_loi_thuong_nguon(ma_http, &raw, TEN, &self.nhay_cam(ma)));
        }
        let v: Value = serde_json::from_slice(&raw).unwrap_or(Value::Null);
        let mut ds: Vec<&Value> =
            v["models"].as_array().into_iter().flatten().filter(|m| m["visibility"] == "list").collect();
        ds.sort_by_key(|m| m["priority"].as_i64().unwrap_or(i64::MAX));
        let ds: Vec<ThongTinModel> = ds
            .into_iter()
            .filter_map(|m| {
                Some(ThongTinModel {
                    id: format!("{ID}/{}", m["slug"].as_str().filter(|s| !s.is_empty())?),
                    nhan: m["display_name"].as_str().map(str::to_string),
                    kha_nang: vec!["chat".into()],
                    // Mức suy nghĩ lấy nguyên thứ tự Codex công bố; không có thì trống.
                    muc: m["supported_reasoning_levels"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(|muc| muc["effort"].as_str().filter(|s| !s.is_empty()))
                        .map(str::to_string)
                        .collect(),
                })
            })
            .collect();
        if ds.is_empty() {
            return Err(loi_502("Codex không liệt kê model nào cho tài khoản này".into(), "no_models"));
        }
        Ok(ds)
    }
}

fn loi_502(tin: String, code: &str) -> LoiApi {
    LoiApi::new(502, tin, Some("api_error"), Some(code))
}

#[cfg(test)]
#[tokio::test]
async fn doi_refresh_kiem_lai_tam_dung_truoc_khi_gui_oauth() {
    let l = tokio::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0)).await.expect("mở cổng");
    let goc = format!("http://{}", l.local_addr().expect("địa chỉ"));
    let ch = CauHinh::tu_tra_cuu(|ten| match ten {
        "WEB2API_TEST_CHO_PHEP_LOOPBACK" => Some("1".into()),
        _ => None,
    });
    let cx = Codex::khoi_tao(ch, true, Some(goc), None, Vec::new());
    let email = "tai-khoan-gia";
    cx.khoa_tt().them_vao_be(TaiKhoan {
        du: Map::from_iter([
            ("ma_tai_khoan".into(), json!("tk-gia")),
            ("email".into(), json!(email)),
            ("refresh_token".into(), json!("rt-gia")),
        ]),
        khoa_lam_moi: Arc::default(),
        luc_gui: HashMap::new(),
    });
    // Đã lấy mã làm mới nhưng tài khoản bị dừng trước khi gửi.
    let doi = cx.doi_refresh("rt-gia", Some("tk-gia"));
    cx.dat_tam_dung(&BTreeSet::from([email.to_string()]));
    tokio::select! {
        kq = doi => assert!(matches!(kq, Err(LoiLamMoi::TamDung))),
        _ = l.accept() => panic!("đã kết nối OAuth cho tài khoản tạm dừng"),
        _ = tokio::time::sleep(Duration::from_secs(5)) => panic!("chờ OAuth quá lâu"),
    }
}

#[cfg(test)]
fn codex_thu_ghi_kho(dir: &std::path::Path, goc: String) -> Arc<Codex> {
    let ch = CauHinh::tu_tra_cuu(|ten| match ten {
        "WEB2API_DATA" => Some(dir.to_string_lossy().into_owned()),
        "WEB2API_TEST_CHO_PHEP_LOOPBACK" | "WEB2API_CHO_DOC_RO" => Some("1".into()),
        "WEB2API_KHOA_CHINH" => Some("000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f".into()),
        _ => None,
    });
    let kho = dir.join(TEP_TAI_KHOAN);
    std::fs::create_dir_all(kho.parent().expect("thư mục kho")).expect("tạo thư mục kho");
    let cx = Codex::khoi_tao(ch, true, Some(goc), None, Vec::new());
    cx.luu(&mut cx.khoa_tt()).expect("ghi kho trước OAuth");
    assert!(kho.is_file());
    cx
}

#[cfg(test)]
#[tokio::test]
async fn dan_thanh_cong_xoa_moi_ban_sao_trong_hang_cho() {
    let l = tokio::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0)).await.expect("mở cổng");
    let goc = format!("http://{}", l.local_addr().expect("địa chỉ"));
    let app = axum::Router::new().route("/oauth/token", axum::routing::post(|| async {
        axum::Json(json!({"access_token":"phien-gia","refresh_token":"rt-gia-moi","expires_in":3600}))
    }));
    let may = tokio::spawn(async move { let _ = axum::serve(l, app).await; });
    let dir = std::env::temp_dir().join(format!("w2a-hat-cho-{:016x}", rand::random::<u64>()));
    let cx = codex_thu_ghi_kho(&dir, goc);
    let hat = "rt-gia-cho";
    cx.nap_cookie(&[hat.into(), "rt-gia-khac".into(), hat.into()]);
    cx.khoa_tt().hat_thu_lai = bay_gio() + 60;
    cx.kiem_cookie(hat).await.expect("đổi token dán tay");
    may.abort();
    assert_eq!(cx.khoa_tt().hat_cho, ["rt-gia-khac"]);
    std::fs::remove_dir_all(dir).expect("dọn thư mục");
}

#[cfg(test)]
#[tokio::test]
async fn dan_lai_sau_loi_ghi_kho_khong_doi_token_lan_hai() {
    use std::sync::atomic::{AtomicUsize, Ordering};

    let dir = std::env::temp_dir().join(format!("w2a-ghi-hat-{:016x}", rand::random::<u64>()));
    std::fs::create_dir_all(&dir).expect("tạo thư mục");
    let kho = dir.join(TEP_TAI_KHOAN);
    let so_lan = Arc::new(AtomicUsize::new(0));
    let l = tokio::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0)).await.expect("mở cổng");
    let goc = format!("http://{}", l.local_addr().expect("địa chỉ"));
    let app = axum::Router::new().route("/oauth/token", axum::routing::post({
        let kho = kho.clone();
        let so_lan = so_lan.clone();
        move || {
            let kho = kho.clone();
            let so_lan = so_lan.clone();
            async move {
                if so_lan.fetch_add(1, Ordering::SeqCst) == 0 {
                    // Lần ghi trước OAuth đã xong, chỉ làm hỏng lần ghi phiên mới.
                    std::fs::remove_file(&kho).expect("bỏ tệp kho");
                    std::fs::create_dir(&kho).expect("chặn ghi kho");
                }
                axum::Json(json!({"access_token":"phien-gia","refresh_token":"rt-gia-moi","expires_in":3600}))
            }
        }
    }));
    let may = tokio::spawn(async move { let _ = axum::serve(l, app).await; });
    let cx = codex_thu_ghi_kho(&dir, goc);
    let hat = "rt-gia-ghi-lai";
    let loi = cx.kiem_cookie(hat).await.expect_err("ghi phiên mới phải thất bại");
    assert_eq!(loi, "Đã đổi token nhưng chưa ghi được kho tài khoản.");
    assert_eq!(so_lan.load(Ordering::SeqCst), 1);
    assert!(cx.khoa_tt().can_luu);
    assert!(cx.kiem_cookie(hat).await.is_err(), "kho vẫn chưa ghi được");
    std::fs::remove_dir(&kho).expect("cho ghi kho trở lại");
    cx.kiem_cookie(hat).await.expect("ghi lại phiên đã nhận");
    may.abort();
    assert_eq!(so_lan.load(Ordering::SeqCst), 1);
    assert!(kho.is_file());
    assert!(!cx.khoa_tt().can_luu);
    std::fs::remove_dir_all(dir).expect("dọn thư mục");
}

#[cfg(test)]
#[tokio::test]
async fn het_han_muc_giua_cau_tra_429() {
    use futures_util::StreamExt;

    let l = tokio::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0)).await.expect("mở cổng");
    let goc = format!("http://{}", l.local_addr().expect("địa chỉ"));
    let app = axum::Router::new().route("/backend-api/codex/responses", axum::routing::post(|| async {
        let dau = "data: {\"type\":\"response.output_text.delta\",\"delta\":\"đang trả lời\"}\n\n";
        let cuoi = "data: {\"type\":\"response.failed\",\"response\":{\"error\":{\"code\":\"usage_limit_reached\",\"message\":\"hết lượt\"}}}\n\n";
        let luong = futures_util::stream::once(async move { Ok::<_, std::convert::Infallible>(dau) })
            .chain(futures_util::stream::once(async move {
                tokio::time::sleep(Duration::from_millis(50)).await;
                Ok(cuoi)
            }));
        ([("content-type", "text/event-stream")], axum::body::Body::from_stream(luong))
    }));
    let may = tokio::spawn(async move { let _ = axum::serve(l, app).await; });
    let ch = CauHinh::tu_tra_cuu(|ten| match ten {
        "WEB2API_TEST_CHO_PHEP_LOOPBACK" => Some("1".into()),
        _ => None,
    });
    let cx = Codex::khoi_tao(ch, true, Some(goc), None, Vec::new());
    cx.khoa_tt().them_vao_be(TaiKhoan {
        du: Map::from_iter([
            ("ma_tai_khoan".into(), json!("gia-a")),
            ("access_token".into(), json!("phien-gia-a")),
            ("expires_at".into(), json!(4_000_000_000_u64)),
        ]),
        khoa_lam_moi: Arc::default(),
        luc_gui: HashMap::new(),
    });
    let than = json!({"model":"gpt-a","messages":[{"role":"user","content":"chào"}]});
    let loi = cx.chat(&than, false).await.expect_err("hết lượt giữa câu");
    may.abort();
    assert_eq!(loi.ma, 429);
    assert_eq!(loi.code.as_deref(), Some("usage_limit_reached"));
}

#[cfg(test)]
#[tokio::test]
async fn tam_dung_khi_cho_lam_moi_khong_de_loi_429() {
    use axum::routing::post;

    for het_han in [true, false] {
        let l = tokio::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0)).await.expect("mở cổng");
        let goc = format!("http://{}", l.local_addr().expect("địa chỉ"));
        let app = axum::Router::new().route("/backend-api/codex/responses", post(|h: axum::http::HeaderMap| async move {
            use axum::response::IntoResponse;
            if h["authorization"] == "Bearer phien-a" {
                (axum::http::StatusCode::TOO_MANY_REQUESTS, [("retry-after", "900")],
                    axum::Json(json!({"error":{"code":"usage_limit_reached","message":"hết lượt"}}))).into_response()
            } else {
                (axum::http::StatusCode::UNAUTHORIZED, axum::Json(json!({"error":{"code":"token_expired"}}))).into_response()
            }
        }));
        let may = tokio::spawn(async move { let _ = axum::serve(l, app).await; });
        let ch = CauHinh::tu_tra_cuu(|ten| match ten {
            "WEB2API_TEST_CHO_PHEP_LOOPBACK" => Some("1".into()),
            _ => None,
        });
        let cx = Codex::khoi_tao(ch, true, Some(goc), None, Vec::new());
        let khoa = Arc::new(tokio::sync::Mutex::new(()));
        let giu = khoa.lock().await;
        for ma in ["a", "b"] {
            cx.khoa_tt().them_vao_be(TaiKhoan {
                du: Map::from_iter([
                    ("ma_tai_khoan".into(), json!(ma)),
                    ("email".into(), json!(ma)),
                    ("access_token".into(), json!(format!("phien-{ma}"))),
                    ("refresh_token".into(), json!(format!("rt-{ma}"))),
                    ("expires_at".into(), json!(if ma == "b" && het_han { 1_u64 } else { 4_000_000_000 })),
                ]),
                khoa_lam_moi: if ma == "b" { khoa.clone() } else { Arc::default() },
                luc_gui: HashMap::new(),
            });
        }
        let than = json!({"model":"gpt-a","messages":[{"role":"user","content":"chào"}]});
        let dung = async {
            // Chờ lượt làm mới của b lấy bản sao khoá sau khi a đã trả 429.
            while Arc::strong_count(&khoa) < 3 {
                tokio::task::yield_now().await;
            }
            cx.dat_tam_dung(&BTreeSet::from(["b".into()]));
            drop(giu);
        };
        let (kq, ()) = tokio::time::timeout(Duration::from_secs(5), async {
            tokio::join!(cx.chat(&than, false), dung)
        }).await.expect("không treo khi chờ khoá");
        may.abort();
        let loi = kq.expect_err("giữ lỗi của tài khoản đầu");
        assert_eq!(loi.ma, 429);
        assert!(loi.tieu_de.iter().any(|(k, v)| k.eq_ignore_ascii_case("retry-after") && v == "900"));
    }
}

impl DangMo {
    /// Đọc và dịch thêm một đợt sự kiện.
    async fn them(&mut self) -> Result<(), dich::LoiLuong> {
        match self.doc.ke().await {
            Ok(Some(ds)) => {
                for sk in &ds {
                    self.dich.nap(sk, &mut self.ra);
                    if self.dich.xong() {
                        return Ok(());
                    }
                    if let Some(l) = self.dich.loi.take() {
                        return Err(l);
                    }
                }
                Ok(())
            }
            Ok(None) => Err(self.dich.loi_dut("luồng dừng giữa chừng")),
            Err(ly_do) => Err(self.dich.loi_dut(ly_do)),
        }
    }

    async fn cho_bat_dau(&mut self) -> Result<(), dich::LoiLuong> {
        while !self.dich.bat_dau {
            self.them().await?;
        }
        Ok(())
    }
}

impl TrangThai {
    fn ket_qua_dau(dau: &str) -> Result<(), String> {
        match dau {
            "chet:" => Err(LyDo::CanDangNhapLai.thong_diep().to_string()),
            "khoa:" => Err(LyDo::TaiKhoanBiKhoa.thong_diep().to_string()),
            "day:" => Err(format!("Đã đủ {TOI_DA_MOI_LOAI} tài khoản Codex, tài khoản này không được dùng.")),
            "trung:" => Err("Mã tài khoản Codex đã có trong bể.".into()),
            _ => Ok(()),
        }
    }

    fn ket_qua_hat(&self, hat: &str) -> Option<Result<(), String>> {
        let bam = bam_hat(hat);
        if self.hat_da_doi.contains(&bam) {
            return Some(Ok(()));
        }
        self.hat_bi_tu_choi.iter().chain(&self.hat_khong_nhan).find_map(|s| {
            let dau = s.strip_suffix(bam.as_str())?;
            matches!(dau, "chet:" | "khoa:" | "day:" | "trung:").then(|| Self::ket_qua_dau(dau))
        })
    }

    fn ghi_hat(&mut self, hat: &str, dau: &str) {
        self.hat_cho.retain(|h| h != hat);
        let ds = match dau {
            "chet:" | "khoa:" => &mut self.hat_bi_tu_choi,
            "day:" | "trung:" => &mut self.hat_khong_nhan,
            _ => &mut self.hat_da_doi,
        };
        ds.push(format!("{dau}{}", bam_hat(hat)));
    }

    fn tim(&mut self, ma: &str) -> Option<&mut TaiKhoan> {
        self.ds.iter_mut().find(|t| t.ma() == ma)
    }

    /// Phản hồi về muộn chỉ được bổ sung cửa sổ chưa có mẫu mới hơn.
    fn ghi_cac_muc(&mut self, ma: &str, ra: Map<String, Value>, luc_gui: Duration, goi: Option<&str>) {
        let Some(tk) = self.ds.iter_mut().find(|t| t.ma() == ma) else { return };
        let so = self.han_muc.entry(ma.to_string()).or_insert_with(|| json!({}));
        let mut da_ghi = false;
        for (ten, mut w) in ra {
            if tk.luc_gui.get(&ten).is_some_and(|cu| *cu >= luc_gui) {
                continue;
            }
            w["luc_do"] = json!(luc_gui.as_secs());
            so[&ten] = w;
            tk.luc_gui.insert(ten, luc_gui);
            da_ghi = true;
        }
        if da_ghi && let Some(goi) = goi && tk.luc_gui.get("goi").is_none_or(|cu| *cu < luc_gui) {
            tk.du.insert("plan".into(), json!(goi));
            tk.luc_gui.insert("goi".into(), luc_gui);
        }
    }

    /// Một email có thể có nhiều mã tài khoản trong bể.
    fn ap_tam_dung(&mut self) {
        let ids = self.ds.iter()
            .filter(|t| !self.tam_dung.is_empty() && self.tam_dung.contains(&email_cua(&claims(t.chuoi("access_token"))).to_lowercase()))
            .map(|t| t.ma().to_string())
            .collect();
        self.be.dat_tam_dung(ids);
    }

    fn them_vao_be(&mut self, tk: TaiKhoan) -> KetQuaNhan {
        let ma = tk.ma().to_string();
        let ly_do = match tk.chuoi("trang_thai") {
            "deactivated" => Some(LyDo::TaiKhoanBiKhoa),
            "vo_hieu" => Some(LyDo::CanDangNhapLai),
            _ => None,
        };
        if self.be.them(&ma).is_err() {
            let kq = if self.ds.iter().any(|t| t.ma() == ma) {
                KetQuaNhan::DaCo
            } else {
                KetQuaNhan::DaDay
            };
            // Bể đầy vẫn giữ bản ghi để không mất phiên vừa đổi.
            self.ds.push(tk);
            return kq;
        }
        self.ds.push(tk);
        if let Some(ld) = ly_do {
            self.be.bao_loi(&ma, ld, "chat", None, bay_gio());
        }
        self.ap_tam_dung();
        KetQuaNhan::DaNhan
    }

    fn danh_dau_chet(&mut self, ma: &str, ly_do: LyDo) {
        let tt = if ly_do == LyDo::TaiKhoanBiKhoa { "deactivated" } else { "vo_hieu" };
        if let Some(t) = self.tim(ma) {
            t.du.insert("trang_thai".into(), json!(tt));
        }
        self.be.bao_loi(ma, ly_do, "chat", None, bay_gio());
        tracing::warn!(module = ID, tai_khoan = ma, ly_do = ly_do.thong_diep(), "tài khoản ngừng dùng");
    }

    fn cung_tai_khoan(&mut self, t: &TokenMoi) -> Option<&mut TaiKhoan> {
        let c = claims(&t.access);
        self.ds.iter_mut().find(|tk| {
            let cu = claims(tk.chuoi("access_token"));
            !email_cua(&c).is_empty()
                && email_cua(&cu) == email_cua(&c)
                && ma_tai_khoan_chatgpt(&cu) == ma_tai_khoan_chatgpt(&c)
        })
    }

    /// Đăng nhập lại cùng tài khoản (cùng email và cùng không gian làm việc) thì thay phiên, không thêm dòng mới.
    fn them_hoac_cap_nhat(&mut self, t: &TokenMoi) -> KetQuaNhan {
        if let Some(tk) = self.cung_tai_khoan(t) {
            tk.ap_token(t);
            let ma = tk.ma().to_string();
            self.be.xu_ly_xong(&ma);
            // Có trong ds chưa chắc đã trong bể: thử đưa vào, hết chỗ thì DaDay.
            return match self.be.them(&ma) {
                Ok(()) | Err(LoiBe::DaCo) => KetQuaNhan::DaNhan,
                Err(LoiBe::DaDay) => KetQuaNhan::DaDay,
            };
        }
        let ma = json!(format!("tk-{:016x}", rand::random::<u64>()));
        let mut tk = TaiKhoan {
            du: Map::from_iter([("ma_tai_khoan".into(), ma)]),
            khoa_lam_moi: Arc::default(),
            luc_gui: HashMap::new(),
        };
        tk.ap_token(t);
        self.them_vao_be(tk)
    }
}

impl NhaCungCapChat for Codex {
    fn dat_tam_dung(&self, email: &BTreeSet<String>) {
        let mut tt = self.khoa_tt();
        tt.tam_dung.clone_from(email);
        tt.ap_tam_dung();
        drop(tt);
        self.huy_lien_ket(email);
    }

    fn id(&self) -> &str {
        ID
    }

    fn ten(&self) -> &str {
        "OpenAI Codex"
    }

    fn tien_to(&self) -> &str {
        ID
    }

    fn nhan_pdf(&self) -> bool {
        true
    }

    fn bao_dam_response_format(&self, _model: &str) -> bool {
        true
    }

    fn cong_cu_goc(&self, _model: &str) -> bool {
        true
    }

    fn cung_cap(&self) -> Vec<String> {
        vec!["chat".into(), ANH.into(), "anh_sua".into()]
    }

    /// Tài khoản bị OpenAI vô hiệu hẳn thì đăng nhập lại cũng không được, nên không tính.
    fn phien_hong(&self) -> Vec<String> {
        self.khoa_tt().ds.iter().filter(|t| t.chuoi("trang_thai") == "vo_hieu").map(|t| t.email().to_owned()).collect()
    }

    fn truong_cookie(&self) -> Option<&'static str> {
        Some("refresh_token")
    }

    /// Chạy tách khỏi yêu cầu: người dùng đóng trang giữa chừng thì phiên mới vẫn được lưu.
    fn kiem_cookie<'a>(&'a self, hat: &'a str) -> crate::module_rust::BoxFuture<'a, Result<(), String>> {
        let (me, hat) = (self.tu_than.upgrade(), hat.to_string());
        Box::pin(async move {
            let Some(me) = me else { return Err("Máy chủ đang dừng.".into()) };
            tokio::spawn(async move { me.doi_token_dan_tay(&hat).await }).await.unwrap_or_else(|_| Err("Lượt đổi token bị ngắt.".into()))
        })
    }

    fn nap_cookie(&self, ds: &[String]) {
        let mut tt = self.khoa_tt();
        tt.hat_cho = ds.iter().filter(|h| tt.ket_qua_hat(h).is_none()).cloned().collect();
    }

    fn danh_sach_models(&self) -> Vec<ThongTinModel> {
        let (ds, cu) = {
            let tt = self.khoa_tt();
            (tt.danh_muc(), !tt.hat_cho.is_empty() || !tt.can_hoi_model().is_empty())
        };
        if cu {
            self.lam_moi_models_nen();
        }
        let mut ds = ds;
        if !ds.is_empty() {
            let kha_nang = vec![ANH.into(), "anh_sua".into()];
            ds.push(ThongTinModel { id: format!("{ID}/image"), nhan: Some("ChatGPT tạo ảnh".into()), kha_nang, muc: vec![] });
        }
        ds
    }

    fn chat<'a>(&'a self, than: &'a Value, stream: bool) -> BoxFutureChat<'a> {
        Box::pin(async move {
            let (dich, ra) = self.doc_tron(than).await?;
            let tron = dich.tron();
            crate::luong_dung::nhan_usage()(&tron["usage"]);
            Ok(if stream { PhanHoiChat::Sse(vec![ra]) } else { PhanHoiChat::Json(tron.to_string().into_bytes()) })
        })
    }

    fn goi_kha_nang<'a>(&'a self, _kha_nang: &'a str, than: &'a Value) -> BoxFutureTho<'a> {
        Box::pin(async move { self.ve(yeu_cau::tu_json(than, ID, ID)?).await })
    }

    fn goi_kha_nang_tep<'a>(&'a self, _kha_nang: &'a str, yc: &'a YeuCauTep) -> BoxFutureTho<'a> {
        Box::pin(async move { self.ve(yeu_cau::tu_tep(yc, ID, ID)?).await })
    }

    fn chat_luong<'a>(&'a self, than: &'a Value) -> BoxFutureLuong<'a> {
        Box::pin(async move {
            let m = self.mo(than, &mut None).await?;
            if let Some(tk) = self.khoa_tt().tim(&m.ma) {
                crate::luong_dung::bao_phuc_vu(&tk.email());
            }
            let nhan = crate::luong_dung::nhan_usage();
            let me = self.tu_than.upgrade();
            Ok(KetQuaLuong::Luong(Box::pin(futures_util::stream::unfold(Some((m, nhan, me)), |tt| async move {
                let (mut m, nhan, me) = tt?;
                loop {
                    let ra = std::mem::take(&mut m.ra);
                    if m.dich.xong() {
                        nhan(&m.dich.tron()["usage"]);
                        return Some((Ok(ra.into()), None));
                    }
                    if !ra.is_empty() {
                        return Some((Ok(ra.into()), Some((m, nhan, me))));
                    }
                    if let Err((code, tin)) = m.them().await {
                        tracing::warn!(module = ID, %code, "stream chat dừng sớm");
                        // Hết hạn mức giữa stream cũng phải ghi vào bể như đường không stream.
                        let ld = Self::ly_do_codex(&code);
                        if matches!(ld, LyDo::HetHanMuc | LyDo::QuaTai)
                            && let Some(me) = &me
                        {
                            me.khoa_tt().be.bao_loi(&m.ma, ld, "chat", None, bay_gio());
                        }
                        let loi = json!({"error": {"message": tin, "type": "api_error", "code": code}});
                        let mut ra = std::mem::take(&mut m.ra);
                        ra.extend_from_slice(format!("data: {loi}\n\n").as_bytes());
                        return Some((Ok(ra.into()), None));
                    }
                }
            }))))
        })
    }

    fn dang_dung(&self) -> bool {
        self.da_cai || !self.khoa_tt().ds.is_empty()
    }

    fn lien_ket(&self) -> Option<&dyn crate::nha_cung_cap::LienKetTaiKhoan> {
        Some(self)
    }

    fn con_tra_loi(&self) -> bool {
        self.khoa_tt().be.dang_dung("chat", bay_gio()).is_some()
    }

    fn goi_tai_khoan(&self, email: &str) -> Option<String> {
        let tt = self.khoa_tt();
        // Ưu tiên bản ghi còn phiên khi một email có nhiều không gian làm việc.
        let tk = tt.ds.iter().filter(|t| !matches!(t.chuoi("trang_thai"), "vo_hieu" | "deactivated"))
            .find(|t| t.email().eq_ignore_ascii_case(email.trim()))
            .or_else(|| tt.ds.iter().find(|t| t.email().eq_ignore_ascii_case(email.trim())))?;
        Some(tk.chuoi("plan").to_owned()).filter(|s| !s.is_empty())
    }

    fn vai_tro(&self, email: &str) -> Option<&'static str> {
        let mut tt = self.khoa_tt();
        let ma = tt.ds.iter().filter(|t| !matches!(t.chuoi("trang_thai"), "vo_hieu" | "deactivated"))
            .find(|t| t.email().eq_ignore_ascii_case(email.trim()))
            .or_else(|| tt.ds.iter().find(|t| t.email().eq_ignore_ascii_case(email.trim())))?
            .ma().to_owned();
        tt.be.vai_tro("chat", &ma, bay_gio())
    }

    fn nghi(&self, email: &str) -> Vec<NghiViec> {
        let mut tt = self.khoa_tt();
        let Some(ma) = tt.ds.iter().filter(|t| !matches!(t.chuoi("trang_thai"), "vo_hieu" | "deactivated"))
            .find(|t| t.email().eq_ignore_ascii_case(email.trim()))
            .or_else(|| tt.ds.iter().find(|t| t.email().eq_ignore_ascii_case(email.trim())))
            .map(|t| t.ma().to_owned()) else {
            return Vec::new();
        };
        tt.be.nghi(&ma, bay_gio())
    }

    fn trang_thai_suc_khoe(&self) -> Option<Value> {
        let mut tt = self.khoa_tt();
        let vai = tt.be.trang_thai("chat", bay_gio());
        let ds: Vec<Value> = tt
            .ds
            .iter()
            .map(|t| {
                let s = vai.iter().find(|s| s.id == t.ma());
                json!({
                    "tai_khoan": t.ma(),
                    "email_che": che_email(t.chuoi("email")),
                    "goi": t.chuoi("plan"),
                    "vai_tro": s.map_or("ngoai_be", |s| s.vai_tro.ma()),
                    "ly_do": s.and_then(|s| s.ly_do).map(LyDo::thong_diep),
                    "hoi_luc": s.and_then(|s| s.het_luc),
                    "han_muc": tt.han_muc.get(t.ma()),
                })
            })
            .collect();
        Some(json!({
            "tai_khoan": ds,
            "token_cho_doi": tt.hat_cho.len(),
            "so_model": Some(tt.danh_muc().len()).filter(|n| *n > 0),
        }))
    }
}
