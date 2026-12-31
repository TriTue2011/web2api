//! Nhà cung cấp `gemini_web` thuần Rust cho cổng `/v1` (Tầng 1).
//!
//! Hỗ trợ:
//! - Đường truyền mặc định `cu` (`batchexecute` với `__Secure-1PSID` / `__Secure-1PSIDTS`).
//! - Đường truyền mới `moi` (`processSession` WebChannel v8) sau cờ `W2A_GEMINI_DUONG_TRUYEN=moi`.
//! - Xoay vòng nhiều tài khoản (round-robin), tạm nghỉ khi 401/403/429, không chặn lựa chọn cuối.
//! - Giả lập gọi công cụ (`tools` / `tool_choice` / `role="tool"`) và `response_format` JSON/Schema.

pub mod client;
pub mod converter;
pub mod khoi_phuc;
pub mod luong_moi;
pub mod schema_validator;
mod tep;
pub(crate) use tep::kieu_video;

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::{self, Write as _};
use std::net::{IpAddr, SocketAddr};
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, Weak};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use chuyen_tiep_thuan_rs::thuan::che;
use serde_json::{Map, Value};
use sha1::{Digest, Sha1};
use tokio::sync::{Notify, mpsc};

use crate::be_tai_khoan::{LyDo, NghiViec};
use crate::cau_hinh::CauHinh;
use crate::crypto::BoGiaiMaKhoa;
use crate::kho;
use crate::loi::LoiApi;
use crate::anh_ai::yeu_cau::{self, YeuCau};
use crate::nha_cung_cap::{BoxFutureChat, BoxFutureLuong, BoxFutureTho, KetQuaLuong, NhaCungCapChat, PhanHoiChat, PhanHoiTho, ThongTinModel};
use crate::yeu_cau_tep::YeuCauTep;
use crate::ssrf::kiem_va_phan_giai_url;

use self::client::{
    CauHinhXoayCookie, HanMucWeb, KHOANG_XOAY_COOKIE_MAC_DINH_GIAY, KHOANG_XOAY_COOKIE_TOI_THIEU_GIAY,
    KetQuaTrangThaiNguoiDung, LoaiLoiGemini, LoiGeminiWeb, MAY_CHU_MAC_DINH, NguCanhXoayCookie,
    TrangThaiTaiKhoan, chi_co_psid_va_psidts, dong_bo_kho_cookie_da_tai_khoan,
    generate_stream_cu_voi_cookies, hop_nhat_cookie_khong_ghi_de_cu, init_cu_voi_cookies,
    lay_han_muc, lay_ngu_canh_xoay_cookie, lay_trang_thai_nguoi_dung, tinh_khoang_xoay_tiep, xoay_1psidts,
};
use self::converter::{
    LocToolCallStream, ModelKhaDung, TIEN_TO, TOI_DA_KY_TU_PROMPT, chunk_delta,
    chunk_delta_tool_calls, chunk_ket_thuc, chunk_loi, chunk_vai_tro, chuyen_thanh_prompt,
    dong_done, chon_model, id_day_du, phan_hoi_json, tao_hoan_thanh_id,
    tao_uuid_v4_hoa, trich_xuat_tool_calls_chi_tiet,
};
use self::luong_moi::{
    CongCu, MucSuyLuan, NguCanhHeaderModel, ThongTinPhienMoi, TuyChonLuotMoi,
    bootstrap_app, chay_luot_process_session_voi_cookies_mut,
    tach_tat_ca_cookie, tao_bo_header_model,
};
use self::tep::TepVao;
use self::schema_validator::{kiem_tra_json_schema, trich_xuat_json};

const NGHI_XAC_THUC_GIAY: u64 = 300;
const NGHI_HAN_MUC_GIAY: u64 = 60;
const NGHI_MAY_CHU_GIAY: u64 = 30;
const CHU_KY_HOI_MODEL: Duration = Duration::from_secs(6 * 3600);
const THU_LAI_HOI_MODEL: Duration = Duration::from_secs(300);

/// Bản lưu trên đĩa của một phiên đăng nhập tự động.
struct PhienLuu {
    email: String,
    /// Chuỗi cookie đang nằm trên đĩa.
    tren_dia: String,
    /// Chuỗi vừa đưa đi lưu, chưa biết đã ghi xong chưa.
    dang_ghi: Option<String>,
}

static SO_KE: AtomicUsize = AtomicUsize::new(0_usize);

struct TaiKhoanGemini {
    /// Số riêng, không dùng lại. Lượt đang chạy ghi kết quả theo số này: vị trí trong danh sách đổi khi thêm, thay, xoá.
    so: usize,
    /// Có khi tài khoản đến từ đăng nhập tự động; cookie khai tay thì không.
    phien: Option<PhienLuu>,
    id_mo: String,
    che_psid: String,
    cookies: BTreeMap<String, String>,
    snlm0e: Option<String>,
    thong_tin_moi: Option<ThongTinPhienMoi>,
    trang_thai: TrangThaiTaiKhoan,
    khoe: bool,
    nghi_den: Option<Instant>,
    /// Vì sao đang nghỉ mọi việc (chỉ có nghĩa khi `khoe` là `false`).
    ly_do_nghi: LyDo,
    khoi_tao_cuoi: Instant,
    hoat_dong_cuoi: Option<Instant>,
    thanh_cong_cuoi: Option<Instant>,
    cau_hinh_xoay: Option<CauHinhXoayCookie>,
    ngu_canh_xoay: Option<NguCanhXoayCookie>,
    khoang_xoay_giay: u64,
    lan_xoay_tiep: Option<Instant>,
    models_kha_dung: Vec<ModelKhaDung>,
    personal_context_disabled: Option<bool>,
    da_goi_user_status: bool,
    /// Lần cuối hỏi được danh sách model.
    lay_model_cuoi: Option<Instant>,
    /// Hết lượt riêng của việc vẽ hay gửi tệp: việc khác vẫn chạy bằng tài khoản này.
    nghi_rieng: BTreeMap<&'static str, Instant>,
    /// Hạn mức đo lần gần nhất, kèm lúc đo (giây epoch).
    han_muc: Option<(HanMucWeb, i64)>,
}

impl fmt::Debug for TaiKhoanGemini {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TaiKhoanGemini")
            .field("id_mo", &self.id_mo)
            .field("che_psid", &self.che_psid)
            .field("co_snlm0e", &self.snlm0e.is_some())
            .field("co_cau_hinh_xoay", &self.cau_hinh_xoay.is_some())
            .field("khoang_xoay_giay", &self.khoang_xoay_giay)
            .field("so_model_kha_dung", &self.models_kha_dung.len())
            .field("da_goi_user_status", &self.da_goi_user_status)
            .field("trang_thai", &self.trang_thai)
            .field("khoe", &self.khoe)
            .finish()
    }
}

#[derive(Clone)]
struct BanSaoTaiKhoan {
    /// [`TaiKhoanGemini::so`].
    idx: usize,
    id_mo: String,
    che_psid: String,
    cookies: BTreeMap<String, String>,
    snlm0e: Option<String>,
    thong_tin_moi: Option<ThongTinPhienMoi>,
    can_khoi_tao_lai_ranh: bool,
    models_kha_dung: Vec<ModelKhaDung>,
    personal_context_disabled: Option<bool>,
    da_goi_user_status: bool,
    /// Email của phiên đăng nhập (tài khoản khai cookie tay thì không có): để báo sổ lượng dùng.
    email: Option<String>,
}

const VIEC_CHAT: &str = "chat";
const VIEC_TEP: &str = "tep";
const VIEC_VE: &str = "ve";
const VIEC_VIDEO: &str = "video";
const VIEC_NHAC: &str = "nhac";
const MODEL_ANH: &str = "gemini-web/image";
const MODEL_VIDEO: &str = "gemini-web/video";

#[derive(Clone, Default)]
struct TuyChonChat {
    temporary: bool,
    thinking_level: Option<MucSuyLuan>,
    tep: Vec<TepVao>,
    cong_cu: CongCu,
    /// Người gọi gom trọn câu trả lời: chỉ nhận bản toàn văn cuối, không nhận từng đoạn.
    chi_ban_cuoi: bool,
}

impl TuyChonChat {
    /// Google tính lượt riêng cho từng việc.
    fn viec(&self) -> &'static str {
        match self.cong_cu {
            CongCu::Ve => VIEC_VE,
            CongCu::Video { .. } => VIEC_VIDEO,
            CongCu::Nhac => VIEC_NHAC,
            CongCu::Khong if self.tep.is_empty() => VIEC_CHAT,
            CongCu::Khong => VIEC_TEP,
        }
    }
}

/// Nơi nhận các khúc SSE của một lượt: đẩy ngay cho khách nếu có kênh, không thì gom lại. Khúc `dau` luôn đi trước khúc đầu tiên.
struct RaSse {
    kenh: Option<mpsc::Sender<Vec<u8>>>,
    gom: Vec<Vec<u8>>,
    dau: Option<Vec<u8>>,
}

impl RaSse {
    /// `false` khi khách đã ngắt.
    async fn phat(&mut self, khuc: Vec<u8>) -> bool {
        for k in self.dau.take().into_iter().chain([khuc]) {
            let Some(tx) = &self.kenh else {
                self.gom.push(k);
                continue;
            };
            if tx.send(k).await.is_err() {
                return false;
            }
        }
        true
    }
}

/// Ảnh vẽ trong một lượt; tải về hỏng thì giữ lỗi, không vẽ lại vì lượt vẽ đã bị trừ.
type AnhVe = Vec<Result<Vec<u8>, LoiGeminiWeb>>;

/// Kiểm tra tài khoản đã rảnh vượt quá ngưỡng cần khởi tạo lại phiên hay chưa.
pub fn can_khoi_tao_lai_sau_ranh(
    khoi_tao_cuoi: Instant,
    hoat_dong_cuoi: Option<Instant>,
    bay_gio: Instant,
    nguong: Option<Duration>,
) -> bool {
    let Some(han) = nguong else {
        return false;
    };
    let hoat_dong = hoat_dong_cuoi.map_or(khoi_tao_cuoi, |hd| hd.max(khoi_tao_cuoi));
    bay_gio.saturating_duration_since(hoat_dong) > han
}

fn tao_id_mo(psid: &str) -> String {
    let digest = Sha1::digest(psid.as_bytes());
    let mut hex = String::with_capacity(12_usize);
    for &b in &digest.as_slice()[..6_usize] {
        let _ = write!(hex, "{b:02x}");
    }
    format!("tk-{hex}")
}

fn tao_tai_khoan_tu_chuoi(chuoi: &str, bat_buoc_cookie_day_du: bool) -> Option<TaiKhoanGemini> {
    let cookies = tach_tat_ca_cookie(chuoi);
    let psid = cookies
        .get("__Secure-1PSID")
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())?;
    let id_mo = tao_id_mo(&psid);
    let che_psid = che(&psid);
    if chi_co_psid_va_psidts(&cookies) {
        if bat_buoc_cookie_day_du {
            tracing::warn!(
                tai_khoan = %che_psid,
                "gemini-web: bỏ qua tài khoản chỉ có __Secure-1PSID/__Secure-1PSIDTS do bật bắt buộc cookie đầy đủ"
            );
            return None;
        }
        tracing::warn!(
            tai_khoan = %che_psid,
            "gemini-web: chỉ có __Secure-1PSID/__Secure-1PSIDTS; Google hiện yêu cầu đủ header Cookie"
        );
    }
    Some(TaiKhoanGemini {
        so: SO_KE.fetch_add(1_usize, Ordering::Relaxed),
        phien: None,
        id_mo,
        che_psid,
        cookies,
        snlm0e: None,
        thong_tin_moi: None,
        trang_thai: TrangThaiTaiKhoan::SanSang,
        khoe: true,
        nghi_den: None,
        ly_do_nghi: LyDo::KhongRo,
        khoi_tao_cuoi: Instant::now(),
        hoat_dong_cuoi: None,
        thanh_cong_cuoi: None,
        cau_hinh_xoay: None,
        ngu_canh_xoay: None,
        khoang_xoay_giay: KHOANG_XOAY_COOKIE_MAC_DINH_GIAY,
        lan_xoay_tiep: None,
        models_kha_dung: Vec::new(),
        personal_context_disabled: None,
        da_goi_user_status: false,
        lay_model_cuoi: None,
        nghi_rieng: BTreeMap::new(),
        han_muc: None,
    })
}

fn theo_so(ds: &mut [TaiKhoanGemini], so: usize) -> Option<&mut TaiKhoanGemini> {
    ds.iter_mut().find(|tk| tk.so == so)
}

fn chuoi_cookie(cookies: &BTreeMap<String, String>) -> String {
    cookies.iter().map(|(k, v)| format!("{k}={v}")).collect::<Vec<_>>().join("; ")
}

/// Model đang khả dụng, gom từ lần khởi tạo gần nhất của các tài khoản (nhà cung cấp tự công bố, không ghi cứng).
/// Trùng tên chỉ giữ một. Chưa tài khoản nào khởi tạo xong thì rỗng.
fn models_da_biet<'a>(ds: impl IntoIterator<Item = &'a TaiKhoanGemini>) -> Vec<ModelKhaDung> {
    let mut thay = std::collections::BTreeSet::new();
    let mut ra = Vec::new();
    for tk in ds {
        for m in &tk.models_kha_dung {
            if m.is_available && !m.model_name.is_empty() && thay.insert(m.model_name.clone()) {
                ra.push(m.clone());
            }
        }
    }
    ra
}

/// Model các tài khoản không tạm dừng gọi được; tài khoản đang đăng nhập đứng trước, không có thì tới các tài khoản còn lại.
fn models_dung_duoc(ds: &[TaiKhoanGemini], tam_dung: &BTreeSet<String>) -> Vec<ModelKhaDung> {
    let ds: Vec<_> = ds.iter().filter(|tk| !tk.phien.as_ref().is_some_and(|p| tam_dung.contains(&p.email.to_lowercase()))).collect();
    let san = models_da_biet(ds.iter().copied().filter(|tk| tk.trang_thai.la_san_sang()));
    if san.is_empty() { models_da_biet(ds) } else { san }
}

/// Danh sách công bố ở `/v1/models`: đúng những model các tài khoản còn đăng nhập đang được dùng. Chưa đăng nhập thì rỗng.
fn models_cong_bo(ds: &[TaiKhoanGemini]) -> Vec<ThongTinModel> {
    models_da_biet(ds.iter().filter(|tk| tk.trang_thai.la_san_sang()))
        .into_iter()
        .map(|m| ThongTinModel {
            id: id_day_du(&m.model_name),
            nhan: Some(m.display_name),
            kha_nang: vec!["chat".to_string()],
            muc: vec![],
        })
        .collect()
}

struct GeminiWebLoi {
    tai_khoan: Mutex<Vec<TaiKhoanGemini>>,
    tam_dung: Mutex<BTreeSet<String>>,
    cookies_file: Option<PathBuf>,
    thong_bao_xoay: Arc<Notify>,
    /// Có tài khoản vừa thêm hay đổi phiên: hỏi lại danh sách model.
    thong_bao_model: Arc<Notify>,
    /// Mỗi lúc chỉ một lượt hỏi danh sách model.
    khoa_hoi_model: tokio::sync::Mutex<()>,
    loi_kho: Option<String>,
    duong_truyen: String,
    base_url: String,
    /// Máy khách HTTP tới Google, giữ lại theo User-Agent đang dùng.
    http_google: Mutex<Option<(String, reqwest::Client)>>,
    botguard_url: Option<String>,
    botguard_key: Option<String>,
    cho_phep_loopback: bool,
    max_resp_bytes: usize,
    timeout_dur: Duration,
    idle_reinit_dur: Option<Duration>,
    chat_tam_mac_dinh: bool,
    bat_buoc_cookie_day_du: bool,
    /// Gỡ dấu ngôi sao nhìn thấy trên ảnh Gemini vẽ (trường cấu hình `xoa_dau_anh`, mặc định bật).
    xoa_dau_anh: bool,
}

/// Nhà cung cấp `gemini_web` thuần Rust tích hợp vào lõi `may-chu`.
pub struct GeminiWebProvider {
    loi: Arc<GeminiWebLoi>,
    /// Đã cài module hoặc khai cookie. Không thì ẩn cho tới khi có tài khoản đăng nhập tự động.
    da_khai: bool,
    tac_vu_nen: Vec<tokio::task::AbortHandle>,
}

impl Drop for GeminiWebProvider {
    fn drop(&mut self) {
        for tac_vu in &self.tac_vu_nen {
            tac_vu.abort();
        }
    }
}

impl fmt::Debug for GeminiWebProvider {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let so_tk = self
            .loi
            .tai_khoan
            .lock()
            .map(|ds| ds.len())
            .unwrap_or(0_usize);
        f.debug_struct("GeminiWebProvider")
            .field("so_tai_khoan", &so_tk)
            .field("loi_kho", &self.loi.loi_kho)
            .field("duong_truyen", &self.loi.duong_truyen)
            .field("base_url", &self.loi.base_url)
            .field(
                "co_botguard",
                &self.loi.botguard_url.is_some(),
            )
            .field("idle_reinit_dur", &self.loi.idle_reinit_dur)
            .field("chat_tam_mac_dinh", &self.loi.chat_tam_mac_dinh)
            .finish()
    }
}

async fn vong_nen_xoay_cookie(weak: Weak<GeminiWebLoi>) {
    loop {
        let Some(loi) = weak.upgrade() else {
            break;
        };
        let notify = Arc::clone(&loi.thong_bao_xoay);
        let notified = notify.notified();
        tokio::pin!(notified);
        notified.as_mut().enable();

        let han_gan_nhat = loi.han_xoay_gan_nhat();
        drop(loi);

        match han_gan_nhat {
            Some(han) => {
                let now = Instant::now();
                if han <= now {
                    if let Some(loi_chay) = weak.upgrade() {
                        let _ = loi_chay.chay_mot_vong_xoay_noi_bo().await;
                    } else {
                        break;
                    }
                    continue;
                }
                tokio::select! {
                    _ = tokio::time::sleep_until(tokio::time::Instant::from_std(han)) => {}
                    _ = &mut notified => {}
                }
            }
            None => {
                notified.await;
            }
        }
    }
}

/// Hỏi danh sách model ngay khi có tài khoản, rồi hỏi lại theo chu kỳ để theo kịp khi Google thêm, bớt, đổi tên model.
/// Tài khoản còn đăng nhập mà chưa hỏi được thì thử lại sau 5 phút, giãn dần tới 1 giờ.
async fn vong_nen_hoi_model(weak: Weak<GeminiWebLoi>) {
    let mut thu_lai = THU_LAI_HOI_MODEL;
    loop {
        let Some(loi) = weak.upgrade() else { break };
        let bao = Arc::clone(&loi.thong_bao_model);
        let _ = loi.hoi_model().await;
        let (thieu, han_thu_lai) = {
            let tam_dung = loi.tam_dung.lock().unwrap_or_else(|e| e.into_inner()).clone();
            let ds = loi.tai_khoan.lock().unwrap_or_else(|e| e.into_inner());
            let mut thieu = false;
            let mut han_thu_lai = None;
            for tk in ds.iter() {
                if tk.phien.as_ref().is_some_and(|p| tam_dung.contains(&p.email.to_lowercase())) {
                    continue;
                }
                if tk.trang_thai.la_san_sang() {
                    thieu |= tk.models_kha_dung.is_empty();
                } else if tk.trang_thai == TrangThaiTaiKhoan::ChuaXacThuc
                    && let Some(han) = tk.nghi_den
                {
                    if han > Instant::now() {
                        han_thu_lai = Some(han_thu_lai.map_or(han, |cu: Instant| cu.min(han)));
                    } else {
                        thieu = true;
                    }
                }
            }
            (thieu, han_thu_lai)
        };
        drop(loi);
        let mut cho = if thieu { thu_lai } else { CHU_KY_HOI_MODEL };
        if let Some(han) = han_thu_lai {
            cho = cho.min(han.saturating_duration_since(Instant::now()));
        }
        thu_lai = if thieu { (thu_lai * 2).min(Duration::from_secs(3600)) } else { THU_LAI_HOI_MODEL };
        tokio::select! {
            () = tokio::time::sleep(cho) => {}
            () = bao.notified() => thu_lai = THU_LAI_HOI_MODEL,
        }
    }
}

#[cfg(test)]
fn tao_tep_cookie_gia() -> PathBuf {
    use std::io::Write as _;
    #[cfg(unix)]
    use std::os::unix::fs::OpenOptionsExt;

    let path = std::env::temp_dir().join(format!("w2a-cookie-{}.txt", tao_uuid_v4_hoa()));
    let mut mo = std::fs::OpenOptions::new();
    mo.write(true).create_new(true);
    #[cfg(unix)]
    mo.mode(0o600);
    let mut tep = mo.open(&path).expect("tạo tệp cookie giả");
    tep.write_all(b"__Secure-1PSID=phien-gia; __Secure-1PSIDTS=thoi-gian-gia; SID=gia\n")
        .expect("ghi tệp cookie giả");
    path
}

#[cfg(test)]
#[test]
fn tep_cookie_ngoai_khong_bi_loi_kho_module_chan() {
    let path = tao_tep_cookie_gia();
    let mut cau_hinh = CauHinh::tu_tra_cuu(|_| None);
    cau_hinh.gemini_cookies_file = Some(path.clone());
    cau_hinh.gemini_bat_buoc_cookie_day_du = false;
    let nha_cung_cap = GeminiWebProvider::khoi_tao_tu_kho(&cau_hinh, Err("Kho giả bị lỗi".into()));
    std::fs::remove_file(path).expect("xoá tệp cookie giả");
    assert!(nha_cung_cap.loi.loi_kho.is_none());
    assert_eq!(nha_cung_cap.loi.thu_tu_tai_khoan(VIEC_CHAT).len(), 1);
}

#[cfg(test)]
#[test]
fn tep_cookie_ngoai_chi_nap_tai_khoan_ngoai_va_giu_tuy_chon_anh() {
    let path = tao_tep_cookie_gia();
    let mut cau_hinh = CauHinh::tu_tra_cuu(|_| None);
    cau_hinh.gemini_cookies_file = Some(path.clone());
    cau_hinh.gemini_bat_buoc_cookie_day_du = false;
    let bi_mat = serde_json::json!({
        "cookies": ["__Secure-1PSID=phien-trong-kho-gia; __Secure-1PSIDTS=thoi-gian-gia; SID=gia"],
        "xoa_dau_anh": false
    });
    let nha_cung_cap = GeminiWebProvider::khoi_tao_tu_kho(&cau_hinh, Ok(Some(bi_mat)));
    std::fs::remove_file(path).expect("xoá tệp cookie giả");
    assert!(nha_cung_cap.loi.loi_kho.is_none());
    let ds = nha_cung_cap.loi.thu_tu_tai_khoan(VIEC_CHAT);
    assert_eq!(ds.len(), 1);
    assert_eq!(ds[0].id_mo, tao_id_mo("phien-gia"));
    assert!(!nha_cung_cap.loi.xoa_dau_anh);
}

impl GeminiWebProvider {
    /// Khởi tạo nhà cung cấp nếu phát hiện cấu hình cookie tệp ngoài hoặc cấu hình module trong `/data`.
    pub fn khoi_tao_neu_co(
        cau_hinh: &CauHinh,
        bo_giai_ma: &dyn BoGiaiMaKhoa,
        _http_client: reqwest::Client,
    ) -> Option<Self> {
        Some(Self::khoi_tao(cau_hinh, bo_giai_ma)).filter(|p| p.dang_dung())
    }

    /// Khởi tạo nhà cung cấp. Chưa khai gì vẫn khởi tạo để tài khoản đăng nhập sau đó
    /// dùng được ngay.
    pub fn khoi_tao(
        cau_hinh: &CauHinh,
        bo_giai_ma: &dyn BoGiaiMaKhoa,
    ) -> Self {
        let bi_mat = kho::doc_bi_mat_module_json(cau_hinh, TIEN_TO, bo_giai_ma);
        Self::khoi_tao_tu_kho(cau_hinh, bi_mat)
    }

    fn khoi_tao_tu_kho(
        cau_hinh: &CauHinh,
        bi_mat: Result<Option<Value>, String>,
    ) -> Self {
        let co_file = cau_hinh.gemini_cookies_file.is_some();
        let co_data = kho::co_cau_hinh_module(&cau_hinh.data_dir, "gemini-web");

        let mut loi_kho: Option<String> = None;
        let mut ds_cookie_tho: Vec<String> = Vec::new();
        let mut co_so_url_tu_kho: Option<String> = None;
        let mut duong_truyen_tu_kho: Option<String> = None;
        let mut xoa_dau_anh = true;
        let mut tu_dong = Map::new();

        if let Ok(Some(v)) = &bi_mat
            && let Some(p) = v["cookie_dang_nhap_tu_dong"].as_object()
        {
            tu_dong = p.clone();
        }
        if let Some(ref path) = cau_hinh.gemini_cookies_file {
            match kho::doc_tep_cookies_quan_tri(path) {
                Ok(ds) => ds_cookie_tho = ds,
                Err(e) => {
                    tracing::warn!("gemini-web: không đọc được tệp cookie cấu hình");
                    loi_kho = Some(e);
                }
            }
        }
        match bi_mat {
                Ok(Some(val)) => {
                    if let Some(obj) = val.as_object() {
                        if !co_file && let Some(arr) = obj.get("cookies").and_then(Value::as_array) {
                            for muc in arr {
                                if let Some(s) = muc.as_str() {
                                    let trimmed = s.trim();
                                    if !trimmed.is_empty() {
                                        ds_cookie_tho.push(trimmed.to_string());
                                    }
                                }
                            }
                        }
                        co_so_url_tu_kho = obj
                            .get("co_so_url")
                            .and_then(Value::as_str)
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                            .map(str::to_string);
                        // Cùng nghĩa với `BoiCanh::dung` của module Rust: chỉ «false»/«0»/«tat» mới tắt.
                        xoa_dau_anh = match obj.get("xoa_dau_anh") {
                            Some(Value::Bool(b)) => *b,
                            Some(Value::String(c)) => !matches!(c.trim().to_lowercase().as_str(), "false" | "0" | "tat"),
                            _ => true,
                        };
                        duong_truyen_tu_kho = obj
                            .get("duong_truyen")
                            .and_then(Value::as_str)
                            .map(|s| s.trim().to_ascii_lowercase())
                            .filter(|s| s == "cu" || s == "moi");
                    }
                }
                Ok(None) => {}
                Err(e) => {
                    tracing::warn!("gemini-web: không đọc được kho bí mật module");
                    if !co_file {
                        loi_kho = Some(e);
                    }
                }
        }

        let tai_khoan: Vec<TaiKhoanGemini> = ds_cookie_tho
            .iter()
            .filter_map(|s| tao_tai_khoan_tu_chuoi(s, cau_hinh.gemini_bat_buoc_cookie_day_du))
            .collect();

        let base_url = cau_hinh
            .gemini_base_url
            .clone()
            .or(co_so_url_tu_kho)
            .unwrap_or_else(|| MAY_CHU_MAC_DINH.to_string());

        let duong_truyen = cau_hinh.gemini_duong_truyen.clone().or(duong_truyen_tu_kho).unwrap_or_else(|| {
            // Trang Gemini hiện nay chạy bằng đường mới, đường đó cần BotGuard.
            let co_botguard = cau_hinh.gemini_botguard_url.is_some();
            if co_botguard { "moi" } else { "cu" }.to_string()
        });

        let idle_reinit_dur = (cau_hinh.gemini_idle_reinit_giay > 0_u64)
            .then(|| Duration::from_secs(cau_hinh.gemini_idle_reinit_giay));

        let loi = Arc::new(GeminiWebLoi {
            tai_khoan: Mutex::new(tai_khoan),
            tam_dung: Mutex::default(),
            cookies_file: cau_hinh.gemini_cookies_file.clone(),
            thong_bao_xoay: Arc::new(Notify::new()),
            thong_bao_model: Arc::new(Notify::new()),
            khoa_hoi_model: tokio::sync::Mutex::new(()),
            loi_kho,
            duong_truyen,
            base_url,
            http_google: Mutex::new(None),
            botguard_url: cau_hinh.gemini_botguard_url.clone(),
            botguard_key: cau_hinh.gemini_botguard_key.clone(),
            cho_phep_loopback: cau_hinh.cho_phep_loopback,
            max_resp_bytes: cau_hinh.phan_hoi_toi_da_bytes(),
            timeout_dur: Duration::from_secs(cau_hinh.phan_hoi_toi_da_giay),
            idle_reinit_dur,
            chat_tam_mac_dinh: cau_hinh.gemini_chat_tam,
            bat_buoc_cookie_day_du: cau_hinh.gemini_bat_buoc_cookie_day_du,
            xoa_dau_anh,
        });

        let tac_vu_nen = tokio::runtime::Handle::try_current().map_or_else(
            |_| Vec::new(),
            |rt| {
                vec![
                    rt.spawn(vong_nen_xoay_cookie(Arc::downgrade(&loi))).abort_handle(),
                    rt.spawn(vong_nen_hoi_model(Arc::downgrade(&loi))).abort_handle(),
                ]
            },
        );

        let ncc = Self { loi, da_khai: co_file || co_data, tac_vu_nen };
        ncc.nap_phien(&tu_dong);
        ncc
    }

    /// Trả về danh sách `(id_mo, trang_thai)` của các tài khoản (không lộ bí mật).
    pub fn trang_thai_cac_tai_khoan(&self) -> Vec<(String, TrangThaiTaiKhoan)> {
        let ds = self.loi.tai_khoan.lock().unwrap_or_else(|e| e.into_inner());
        ds.iter()
            .map(|tk| (tk.id_mo.clone(), tk.trang_thai))
            .collect()
    }

    /// Chạy một vòng xoay cookie `__Secure-1PSIDTS` cho các tài khoản tới hạn.
    pub async fn chay_mot_vong_xoay_cookie(&self) -> usize {
        self.loi.chay_mot_vong_xoay_noi_bo().await
    }

    /// Đặt hạn xoay kế tiếp cho mọi tài khoản đã có `cau_hinh_xoay` và đánh thức vòng nền.
    pub fn dat_han_xoay_kiem_thu(&self, sau: Duration) {
        let han = Instant::now() + sau;
        {
            let mut ds = self.loi.tai_khoan.lock().unwrap_or_else(|e| e.into_inner());
            for tk in ds.iter_mut() {
                if tk.cau_hinh_xoay.is_some() {
                    tk.lan_xoay_tiep = Some(han);
                }
            }
        }
        self.loi.thong_bao_xoay.notify_one();
    }

    /// Kiểm tra `__Secure-1PSIDTS` của tài khoản `idx` có khớp `ky_vong` hay không (không lộ giá trị).
    pub fn co_psidts_khop(&self, idx: usize, ky_vong: &str) -> bool {
        let ds = self.loi.tai_khoan.lock().unwrap_or_else(|e| e.into_inner());
        ds.get(idx)
            .and_then(|tk| tk.cookies.get("__Secure-1PSIDTS"))
            .is_some_and(|v| v == ky_vong)
    }
}

impl GeminiWebLoi {
    fn dang_tam_dung(&self, email: Option<&str>) -> bool {
        email.is_some_and(|e| {
            self.tam_dung.lock().unwrap_or_else(|e| e.into_inner()).contains(&e.to_lowercase())
        })
    }

    fn so_tam_dung(&self, so: usize) -> bool {
        let email = {
            let ds = self.tai_khoan.lock().unwrap_or_else(|e| e.into_inner());
            ds.iter().find(|tk| tk.so == so).and_then(|tk| tk.phien.as_ref().map(|p| p.email.clone()))
        };
        self.dang_tam_dung(email.as_deref())
    }

    /// Như `con_duoc_gui`, nhưng bị tạm dừng thì lưu cookie mới trước khi
    /// trả lỗi, không bỏ mất cookie vừa cập nhật lúc chuẩn bị.
    fn kiem_con_duoc_gui_giu_cookie(
        &self,
        tk: &BanSaoTaiKhoan,
        cookies_cap_nhat: &BTreeMap<String, String>,
    ) -> Result<(), LoiGeminiWeb> {
        match self.con_duoc_gui(tk) {
            Ok(()) => Ok(()),
            Err(e) => {
                if cookies_cap_nhat != &tk.cookies {
                    self.luu_cookie_sau_loi_khong_xac_thuc(tk.idx, &tk.cookies, cookies_cap_nhat);
                }
                Err(e)
            }
        }
    }

    /// Các bước chuẩn bị (BotGuard, mở phiên, tải tệp) lâu nhiều giây: hỏi lại ngay trước khi gửi câu hỏi.
    fn con_duoc_gui(&self, tk: &BanSaoTaiKhoan) -> Result<(), LoiGeminiWeb> {
        if self.dang_tam_dung(tk.email.as_deref()) {
            return Err(LoiGeminiWeb {
                ma: 503,
                loai: LoaiLoiGemini::MayChu,
                code: "account_paused",
                thong_diep: "Tài khoản Gemini đang tạm dừng.".to_owned(),
                thu_lai_sau_giay: None,
            });
        }
        Ok(())
    }

    fn kiem_tat_ca_tam_dung(&self) -> Result<(), LoiApi> {
        let tam_dung = self.tam_dung.lock().unwrap_or_else(|e| e.into_inner()).clone();
        let ds = self.tai_khoan.lock().unwrap_or_else(|e| e.into_inner());
        if !ds.is_empty() && ds.iter().all(|tk| {
            tk.phien.as_ref().is_some_and(|p| tam_dung.contains(&p.email.to_lowercase()))
        }) {
            return Err(LoiApi::new(503, "Mọi tài khoản Gemini đang tạm dừng.", Some("api_error"), Some("accounts_paused")));
        }
        Ok(())
    }

    fn han_xoay_gan_nhat(&self) -> Option<Instant> {
        let tam_dung = self.tam_dung.lock().unwrap_or_else(|e| e.into_inner()).clone();
        let ds = self.tai_khoan.lock().unwrap_or_else(|e| e.into_inner());
        ds.iter()
            .filter(|tk| !tk.phien.as_ref().is_some_and(|p| tam_dung.contains(&p.email.to_lowercase())))
            .filter(|tk| tk.cau_hinh_xoay.is_some() && tk.trang_thai.la_san_sang())
            .filter_map(|tk| tk.lan_xoay_tiep)
            .min()
    }

    async fn chay_mot_vong_xoay_noi_bo(&self) -> usize {
        let now = Instant::now();
        let den_han: Vec<usize> = {
            let tam_dung = self.tam_dung.lock().unwrap_or_else(|e| e.into_inner()).clone();
            let ds = self.tai_khoan.lock().unwrap_or_else(|e| e.into_inner());
            ds.iter()
                .filter(|tk| tk.trang_thai.la_san_sang() && tk.cau_hinh_xoay.is_some())
                .filter(|tk| tk.lan_xoay_tiep.is_some_and(|h| h <= now))
                .filter(|tk| !tk.phien.as_ref().is_some_and(|p| tam_dung.contains(&p.email.to_lowercase())))
                .map(|tk| tk.so)
                .collect()
        };

        if den_han.is_empty() {
            return 0_usize;
        }

        let (http_client, base_url) = match self.tao_http_client_an_toan().await {
            Ok(kq) => kq,
            Err(_) => {
                let mut ds = self.tai_khoan.lock().unwrap_or_else(|e| e.into_inner());
                let lui = Instant::now() + Duration::from_secs(KHOANG_XOAY_COOKIE_TOI_THIEU_GIAY);
                for idx in &den_han {
                    if let Some(tk) = theo_so(&mut ds, *idx) {
                        tk.lan_xoay_tiep = Some(lui);
                    }
                }
                return 0_usize;
            }
        };

        let mut so_da_xoay = 0_usize;
        for idx in den_han {
            let (che_psid, ban_goc, ch_xoay, ngu_canh_opt, khoang_hien_tai) = {
                let tam_dung = self.tam_dung.lock().unwrap_or_else(|e| e.into_inner()).clone();
                let ds = self.tai_khoan.lock().unwrap_or_else(|e| e.into_inner());
                let Some(tk) = ds.iter().find(|tk| tk.so == idx) else { continue };
                if !tk.trang_thai.la_san_sang()
                    || !tk.lan_xoay_tiep.is_some_and(|h| h <= now)
                    || tk.phien.as_ref().is_some_and(|p| tam_dung.contains(&p.email.to_lowercase()))
                {
                    continue;
                }
                let Some(ch_xoay) = tk.cau_hinh_xoay.clone() else { continue };
                (
                    tk.che_psid.clone(),
                    tk.cookies.clone(),
                    ch_xoay,
                    tk.ngu_canh_xoay.clone(),
                    tk.khoang_xoay_giay,
                )
            };
            let mut ck_moi = ban_goc.clone();
            let nc = match ngu_canh_opt {
                Some(nc) => nc,
                None => {
                    match lay_ngu_canh_xoay_cookie(
                        &http_client,
                        &ch_xoay,
                        &mut ck_moi,
                        &base_url,
                        self.timeout_dur,
                    )
                    .await
                    {
                        Ok(nc) => nc,
                        Err(e) => {
                            if e.loai == LoaiLoiGemini::XacThuc {
                                let mut ds =
                                    self.tai_khoan.lock().unwrap_or_else(|err| err.into_inner());
                                if let Some(tk) = theo_so(&mut ds, idx) {
                                    tk.trang_thai = TrangThaiTaiKhoan::ChuaXacThuc;
                                    tk.snlm0e = None;
                                    tk.thong_tin_moi = None;
                                    tk.ngu_canh_xoay = None;
                                    tk.lan_xoay_tiep = None;
                                    tk.khoe = false;
                                }
                            } else {
                                if !matches!(
                                    e.loai,
                                    LoaiLoiGemini::XacThuc | LoaiLoiGemini::BiChanTruyCap
                                ) && ck_moi != ban_goc
                                {
                                    self.luu_cookie_sau_loi_khong_xac_thuc(idx, &ban_goc, &ck_moi);
                                }
                                let khoang_moi = tinh_khoang_xoay_tiep(Err(&e), khoang_hien_tai);
                                let mut ds =
                                    self.tai_khoan.lock().unwrap_or_else(|err| err.into_inner());
                                if let Some(tk) = theo_so(&mut ds, idx) {
                                    tk.khoang_xoay_giay = khoang_moi;
                                    tk.lan_xoay_tiep =
                                        Some(Instant::now() + Duration::from_secs(khoang_moi));
                                }
                            }
                            continue;
                        }
                    }
                }
            };

            if self.so_tam_dung(idx) {
                continue;
            }
            match xoay_1psidts(&http_client, &nc, &mut ck_moi, self.timeout_dur).await {
                Ok(kq) => {
                    let khoang_moi = tinh_khoang_xoay_tiep(Ok(&kq), khoang_hien_tai);
                    let ck_sau_hop_nhat = {
                        let mut ds = self.tai_khoan.lock().unwrap_or_else(|e| e.into_inner());
                        if let Some(tk) = theo_so(&mut ds, idx) {
                            tk.cookies =
                                hop_nhat_cookie_khong_ghi_de_cu(&tk.cookies, &ck_moi, Some(&ban_goc));
                            tk.ngu_canh_xoay = Some(nc);
                            tk.khoang_xoay_giay = khoang_moi;
                            tk.lan_xoay_tiep =
                                Some(Instant::now() + Duration::from_secs(khoang_moi));
                            tk.cookies.clone()
                        } else {
                            ck_moi
                        }
                    };
                    if let Some(path) = self.cookies_file.clone()
                        && let Some(psid) = ban_goc
                            .get("__Secure-1PSID")
                            .or_else(|| ck_sau_hop_nhat.get("__Secure-1PSID"))
                            .cloned()
                    {
                        let ban_goc_clone = ban_goc.clone();
                        let ck_ghi = ck_sau_hop_nhat.clone();
                        let kq_ghi = tokio::task::spawn_blocking(move || {
                            dong_bo_kho_cookie_da_tai_khoan(&path, &psid, &ban_goc_clone, &ck_ghi)
                        })
                        .await;
                        match kq_ghi {
                            Ok(Ok(_)) => {}
                            Ok(Err(e)) => {
                                tracing::warn!(
                                    tai_khoan = %che_psid,
                                    loi = %e,
                                    "gemini-web: không đồng bộ được kho cookie xoay"
                                );
                            }
                            Err(_) => {
                                tracing::warn!(
                                    tai_khoan = %che_psid,
                                    "gemini-web: tác vụ đồng bộ kho cookie bị huỷ"
                                );
                            }
                        }
                    }
                    so_da_xoay = so_da_xoay.saturating_add(1_usize);
                }
                Err(e) => {
                    if e.loai == LoaiLoiGemini::XacThuc {
                        let mut ds =
                            self.tai_khoan.lock().unwrap_or_else(|err| err.into_inner());
                        if let Some(tk) = theo_so(&mut ds, idx) {
                            tk.trang_thai = TrangThaiTaiKhoan::ChuaXacThuc;
                            tk.snlm0e = None;
                            tk.thong_tin_moi = None;
                            tk.ngu_canh_xoay = None;
                            tk.lan_xoay_tiep = None;
                            tk.khoe = false;
                        }
                    } else {
                        let ck_sau_loi = if !matches!(
                            e.loai,
                            LoaiLoiGemini::XacThuc | LoaiLoiGemini::BiChanTruyCap
                        ) && ck_moi != ban_goc
                        {
                            self.luu_cookie_sau_loi_khong_xac_thuc(idx, &ban_goc, &ck_moi)
                        } else {
                            None
                        };
                        let khoang_moi = tinh_khoang_xoay_tiep(Err(&e), khoang_hien_tai);
                        {
                            let mut ds =
                                self.tai_khoan.lock().unwrap_or_else(|err| err.into_inner());
                            if let Some(tk) = theo_so(&mut ds, idx) {
                                tk.ngu_canh_xoay = Some(nc);
                                tk.khoang_xoay_giay = khoang_moi;
                                tk.lan_xoay_tiep =
                                    Some(Instant::now() + Duration::from_secs(khoang_moi));
                            }
                        }
                        if let (Some(path), Some(ck_ghi)) = (self.cookies_file.clone(), ck_sau_loi)
                            && let Some(psid) = ban_goc.get("__Secure-1PSID").cloned()
                        {
                            let ban_goc_clone = ban_goc.clone();
                            let _ = tokio::task::spawn_blocking(move || {
                                dong_bo_kho_cookie_da_tai_khoan(
                                    &path,
                                    &psid,
                                    &ban_goc_clone,
                                    &ck_ghi,
                                )
                            })
                            .await;
                        }
                    }
                }
            }
        }
        so_da_xoay
    }

    /// Hỏi Google danh sách model cho những tài khoản còn đăng nhập mà chưa biết model hoặc đã hỏi lâu. Trả lỗi cuối cùng.
    async fn hoi_model(&self) -> Option<LoiGeminiWeb> {
        let _khoa = self.khoa_hoi_model.lock().await;
        let can: Vec<(usize, String, BTreeMap<String, String>)> = {
            let tam_dung = self.tam_dung.lock().unwrap_or_else(|e| e.into_inner()).clone();
            let ds = self.tai_khoan.lock().unwrap_or_else(|e| e.into_inner());
            ds.iter()
                .filter(|tk| !tk.phien.as_ref().is_some_and(|p| tam_dung.contains(&p.email.to_lowercase())))
                .filter(|tk| {
                    if tk.trang_thai == TrangThaiTaiKhoan::ChuaXacThuc {
                        return tk.nghi_den.is_some_and(|han| Instant::now() >= han);
                    }
                    tk.trang_thai.la_san_sang()
                        && (tk.models_kha_dung.is_empty() || !tk.da_goi_user_status
                            || tk.lay_model_cuoi.is_none_or(|l| l.elapsed() >= CHU_KY_HOI_MODEL))
                })
                .map(|tk| (tk.so, tk.che_psid.clone(), tk.cookies.clone()))
                .collect()
        };
        if can.is_empty() {
            return None;
        }
        let (http_client, base_url) = match self.tao_http_client_an_toan().await {
            Ok(kq) => kq,
            Err(e) => return Some(e),
        };
        let mut loi_cuoi = None;
        for (idx, che_psid, ban_goc) in can {
            if self.so_tam_dung(idx) {
                continue;
            }
            let mut ck = ban_goc.clone();
            let kq = async {
                let (snl, xoay) = init_cu_voi_cookies(&http_client, &base_url, &mut ck, self.timeout_dur).await?;
                let us = lay_trang_thai_nguoi_dung(&http_client, &base_url, &mut ck, &snl, self.timeout_dur).await?;
                Ok::<_, LoiGeminiWeb>((snl, xoay, us))
            }
            .await;
            match kq {
                Ok((snl, xoay, us)) => {
                    // Hỏi model không phải phục vụ một lượt: chỉ cập nhật
                    // phiên, giữ nguyên thời gian nghỉ (vd hết hạn mức).
                    self.cap_nhat_phien(idx, Some(snl), None, &ban_goc, Some(ck), xoay.is_some(), xoay);
                    self.cap_nhat_ket_qua_user_status(idx, &us);
                    tracing::info!(tai_khoan = %che_psid, so_model = us.models.len(), trang_thai = ?us.trang_thai, "gemini-web: đã lấy danh sách model");
                    if !us.trang_thai.la_san_sang() {
                        loi_cuoi = Some(Self::loi_tu_trang_thai_khong_san_sang(us.trang_thai));
                    }
                }
                Err(e) => {
                    tracing::warn!(tai_khoan = %che_psid, loai = ?e.loai, "gemini-web: chưa lấy được danh sách model");
                    self.luu_cookie_khi_loi(idx, &ban_goc, &ck, &e);
                    if e.loai == LoaiLoiGemini::XacThuc {
                        self.danh_dau_loi(idx, &che_psid, e.loai, None, VIEC_CHAT);
                    }
                    loi_cuoi = Some(e);
                }
            }
        }
        loi_cuoi
    }

    /// Đo hạn mức của một tài khoản. Không đụng tới trạng thái nghỉ: đọc được hạn mức chưa có nghĩa là còn lượt.
    async fn do_han_muc(&self, idx: usize, ban_goc: BTreeMap<String, String>) -> Result<(), LoiGeminiWeb> {
        let (http, goc) = self.tao_http_client_an_toan().await?;
        let mut ck = ban_goc.clone();
        let kq = async {
            let (snl, _) = init_cu_voi_cookies(&http, &goc, &mut ck, self.timeout_dur).await?;
            lay_han_muc(&http, &goc, &mut ck, &snl, self.timeout_dur).await
        }
        .await;
        match kq {
            Ok(hm) => {
                self.luu_cookie_sau_loi_khong_xac_thuc(idx, &ban_goc, &ck);
                let luc = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs().cast_signed());
                let mut ds = self.tai_khoan.lock().unwrap_or_else(|e| e.into_inner());
                let tk = theo_so(&mut ds, idx).ok_or_else(|| LoiGeminiWeb::may_chu("Phiên của tài khoản vừa được thay, đo lại sau ít giây.".to_owned()))?;
                tk.han_muc = Some((hm, luc));
                Ok(())
            }
            Err(e) => {
                self.luu_cookie_khi_loi(idx, &ban_goc, &ck, &e);
                Err(e)
            }
        }
    }

    fn luu_cookie_khi_loi(&self, idx: usize, ban_goc: &BTreeMap<String, String>, moi: &BTreeMap<String, String>, e: &LoiGeminiWeb) {
        if !matches!(e.loai, LoaiLoiGemini::XacThuc | LoaiLoiGemini::BiChanTruyCap) && moi != ban_goc {
            self.luu_cookie_sau_loi_khong_xac_thuc(idx, ban_goc, moi);
        }
    }

    /// Model tên `ten_model` của chính tài khoản này, kèm cờ tắt ngữ cảnh cá nhân; phiên vừa khởi tạo lại thì hỏi lại Google.
    async fn model_cua_tk(
        &self,
        http_client: &reqwest::Client,
        base_url: &str,
        tk: &BanSaoTaiKhoan,
        cookies: &mut BTreeMap<String, String>,
        snlm0e: &str,
        ten_model: &str,
    ) -> Result<(ModelKhaDung, Option<bool>), LoiGeminiWeb> {
        let mut models = tk.models_kha_dung.clone();
        let mut tat_ngu_canh = tk.personal_context_disabled;
        if !tk.da_goi_user_status || models.is_empty() {
            match lay_trang_thai_nguoi_dung(http_client, base_url, cookies, snlm0e, self.timeout_dur).await {
                Ok(us) => {
                    self.cap_nhat_ket_qua_user_status(tk.idx, &us);
                    if !us.trang_thai.la_san_sang() {
                        return Err(Self::loi_tu_trang_thai_khong_san_sang(us.trang_thai));
                    }
                    models = us.models;
                    tat_ngu_canh = us.personal_context_disabled;
                }
                Err(e) if models.is_empty() => {
                    self.luu_cookie_khi_loi(tk.idx, &tk.cookies, cookies, &e);
                    return Err(e);
                }
                Err(e) => tracing::debug!(tai_khoan = %tk.che_psid, loai = ?e.loai, "gemini-web: dùng danh sách model lần trước"),
            }
        }
        chon_model(&models, Some(ten_model))
            .cloned()
            .map(|m| (m, tat_ngu_canh))
            .ok_or_else(|| LoiGeminiWeb::may_chu(format!("Tài khoản Gemini này không có model «{ten_model}».")))
    }

    fn cap_nhat_ket_qua_user_status(&self, idx: usize, kq: &KetQuaTrangThaiNguoiDung) {
        let mut can_thong_bao = false;
        {
            let mut ds = self.tai_khoan.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(tk) = theo_so(&mut ds, idx) {
                tk.models_kha_dung = kq.models.clone();
                tk.lay_model_cuoi = Some(Instant::now());
                tk.personal_context_disabled = kq.personal_context_disabled;
                tk.da_goi_user_status = true;
                if kq.trang_thai == TrangThaiTaiKhoan::SanSang {
                    if !tk.trang_thai.la_san_sang() {
                        tk.trang_thai = TrangThaiTaiKhoan::SanSang;
                        // Giữ nghi_den: hết nghỉ mới thử lại, và vòng xoay
                        // cookie phải được đánh thức khi tài khoản hồi lại.
                        if tk.cau_hinh_xoay.is_some() {
                            if tk.lan_xoay_tiep.is_none() {
                                tk.lan_xoay_tiep =
                                    Some(Instant::now() + Duration::from_secs(tk.khoang_xoay_giay));
                            }
                            can_thong_bao = true;
                        }
                    }
                } else if kq.trang_thai == TrangThaiTaiKhoan::ChuaXacThuc {
                    tk.trang_thai = TrangThaiTaiKhoan::ChuaXacThuc;
                    tk.khoe = false;
                    // Luôn đặt hạn thử lại, không để nghi_den trống.
                    tk.nghi_den =
                        Some(Instant::now() + Duration::from_secs(NGHI_XAC_THUC_GIAY));
                } else {
                    tk.trang_thai = kq.trang_thai;
                }
            }
        }
        if can_thong_bao {
            self.thong_bao_xoay.notify_one();
        }
    }

    fn danh_dau_403_chua_xac_thuc(&self, cac_tk: &[(usize, String)]) {
        let mut ds = self.tai_khoan.lock().unwrap_or_else(|e| e.into_inner());
        for (idx, che_psid) in cac_tk {
            if let Some(tk) = theo_so(&mut ds, *idx) {
                if tk.trang_thai == TrangThaiTaiKhoan::SanSang {
                    tracing::warn!(
                        tai_khoan = %che_psid,
                        "gemini-web: tài khoản gặp HTTP 403 trong khi tài khoản khác chạy bình thường, đánh dấu chưa xác thực"
                    );
                }
                tk.trang_thai = TrangThaiTaiKhoan::ChuaXacThuc;
                tk.snlm0e = None;
                tk.thong_tin_moi = None;
                tk.khoe = false;
                tk.nghi_den = Some(Instant::now() + Duration::from_secs(NGHI_XAC_THUC_GIAY));
                self.thong_bao_model.notify_one();
            }
        }
    }

    fn co_tk_khac_chay_duoc_gan_day(
        &self,
        cac_tk_403: &[(usize, String)],
        cua_so: Duration,
    ) -> bool {
        let ds = self.tai_khoan.lock().unwrap_or_else(|e| e.into_inner());
        let now = Instant::now();
        ds.iter().any(|tk| {
            !cac_tk_403.iter().any(|(i403, _)| *i403 == tk.so)
                && tk
                    .thanh_cong_cuoi
                    .is_some_and(|t| now.saturating_duration_since(t) <= cua_so)
        })
    }

    fn thu_tu_tai_khoan(&self, viec: &str) -> Vec<BanSaoTaiKhoan> {
        let tam_dung = self.tam_dung.lock().unwrap_or_else(|e| e.into_inner()).clone();
        let ds = self.tai_khoan.lock().unwrap_or_else(|e| e.into_inner());
        let tong = ds.len();
        if tong == 0_usize {
            return Vec::new();
        }
        let now = Instant::now();
        let mut san_sang = Vec::new();
        let mut dang_nghi = Vec::new();
        let mut chua_xac_thuc = Vec::new();

        // Dùng hết tài khoản đầu mới sang tài khoản kế, như các nguồn khác.
        for tk in ds.iter() {
            if tk.phien.as_ref().is_some_and(|p| tam_dung.contains(&p.email.to_lowercase())) {
                continue;
            }
            let can_khoi_tao_lai_ranh = can_khoi_tao_lai_sau_ranh(
                tk.khoi_tao_cuoi,
                tk.hoat_dong_cuoi,
                now,
                self.idle_reinit_dur,
            );
            let mut ban_sao = BanSaoTaiKhoan {
                idx: tk.so,
                id_mo: tk.id_mo.clone(),
                che_psid: tk.che_psid.clone(),
                cookies: tk.cookies.clone(),
                snlm0e: tk.snlm0e.clone(),
                thong_tin_moi: tk.thong_tin_moi.clone(),
                can_khoi_tao_lai_ranh,
                models_kha_dung: tk.models_kha_dung.clone(),
                personal_context_disabled: tk.personal_context_disabled,
                da_goi_user_status: tk.da_goi_user_status,
                email: tk.phien.as_ref().map(|p| p.email.clone()),
            };
            if can_khoi_tao_lai_ranh {
                ban_sao.snlm0e = None;
                ban_sao.thong_tin_moi = None;
                ban_sao.da_goi_user_status = false;
            }
            let het_nghi = tk.nghi_den.is_some_and(|han| now >= han);
            if !tk.trang_thai.la_san_sang() {
                chua_xac_thuc.push(ban_sao);
            } else if (tk.khoe || het_nghi) && tk.nghi_rieng.get(viec).is_none_or(|han| now >= *han) {
                san_sang.push(ban_sao);
            } else {
                dang_nghi.push(ban_sao);
            }
        }
        san_sang.extend(dang_nghi);
        san_sang.extend(chua_xac_thuc);
        san_sang
    }

    fn luu_cookie_sau_loi_khong_xac_thuc(
        &self,
        idx: usize,
        ban_goc: &BTreeMap<String, String>,
        cookies_moi: &BTreeMap<String, String>,
    ) -> Option<BTreeMap<String, String>> {
        let mut ds = self.tai_khoan.lock().unwrap_or_else(|e| e.into_inner());
        let tk = theo_so(&mut ds, idx)?;
        tk.cookies = hop_nhat_cookie_khong_ghi_de_cu(&tk.cookies, cookies_moi, Some(ban_goc));
        Some(tk.cookies.clone())
    }

    fn loi_tu_trang_thai_khong_san_sang(trang_thai: TrangThaiTaiKhoan) -> LoiGeminiWeb {
        match trang_thai {
            TrangThaiTaiKhoan::ChuaXacThuc => LoiGeminiWeb::xac_thuc(trang_thai.mo_ta()),
            TrangThaiTaiKhoan::KhuVucBiChan
            | TrangThaiTaiKhoan::BiTuChoi
            | TrangThaiTaiKhoan::TamKhongKhaDung => {
                LoiGeminiWeb::bi_chan_truy_cap(trang_thai.mo_ta())
            }
            _ => LoiGeminiWeb::xac_thuc(trang_thai.mo_ta()),
        }
    }

    /// Chỉ cập nhật phiên: snlm0e, cookie, mốc khởi tạo, cấu hình và lịch
    /// xoay. Không đụng trạng thái, sức khoẻ hay thời gian nghỉ.
    #[allow(clippy::too_many_arguments)]
    fn cap_nhat_phien(
        &self,
        idx: usize,
        snlm0e: Option<String>,
        thong_tin_moi: Option<ThongTinPhienMoi>,
        ban_goc_cookies: &BTreeMap<String, String>,
        cookies_moi: Option<BTreeMap<String, String>>,
        da_khoi_tao_lai: bool,
        cau_hinh_xoay: Option<CauHinhXoayCookie>,
    ) {
        let mut can_thong_bao = false;
        {
            let mut ds = self.tai_khoan.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(tk) = theo_so(&mut ds, idx) {
                let now = Instant::now();
                if da_khoi_tao_lai {
                    tk.khoi_tao_cuoi = now;
                }
                if let Some(s) = snlm0e {
                    tk.snlm0e = Some(s);
                }
                if let Some(ck) = cookies_moi {
                    tk.cookies =
                        hop_nhat_cookie_khong_ghi_de_cu(&tk.cookies, &ck, Some(ban_goc_cookies));
                }
                if let Some(tt) = thong_tin_moi {
                    tk.thong_tin_moi = Some(tt);
                }
                if let Some(ch_xoay) = cau_hinh_xoay {
                    let thay_doi = tk.cau_hinh_xoay.as_ref() != Some(&ch_xoay);
                    if thay_doi {
                        tk.cau_hinh_xoay = Some(ch_xoay);
                        tk.ngu_canh_xoay = None;
                    }
                    if tk.lan_xoay_tiep.is_none() {
                        tk.lan_xoay_tiep = Some(now + Duration::from_secs(tk.khoang_xoay_giay));
                        can_thong_bao = true;
                    }
                }
            }
        }
        if can_thong_bao {
            self.thong_bao_xoay.notify_one();
        }
    }

    /// Đã phục vụ xong một lượt: cập nhật phiên rồi mới ghi nhận thành công.
    #[allow(clippy::too_many_arguments)]
    fn danh_dau_thanh_cong(
        &self,
        idx: usize,
        snlm0e: Option<String>,
        thong_tin_moi: Option<ThongTinPhienMoi>,
        ban_goc_cookies: &BTreeMap<String, String>,
        cookies_moi: Option<BTreeMap<String, String>>,
        da_khoi_tao_lai: bool,
        cau_hinh_xoay: Option<CauHinhXoayCookie>,
    ) {
        self.cap_nhat_phien(
            idx,
            snlm0e,
            thong_tin_moi,
            ban_goc_cookies,
            cookies_moi,
            da_khoi_tao_lai,
            cau_hinh_xoay,
        );
        let mut can_thong_bao = false;
        {
            let mut ds = self.tai_khoan.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(tk) = theo_so(&mut ds, idx) {
                let now = Instant::now();
                can_thong_bao = !tk.trang_thai.la_san_sang() && tk.cau_hinh_xoay.is_some();
                tk.trang_thai = TrangThaiTaiKhoan::SanSang;
                tk.khoe = true;
                tk.nghi_den = None;
                tk.hoat_dong_cuoi = Some(now);
                tk.thanh_cong_cuoi = Some(now);
            }
        }
        if can_thong_bao {
            self.thong_bao_xoay.notify_one();
        }
    }

    fn danh_dau_loi(
        &self,
        idx: usize,
        che_psid: &str,
        loai: LoaiLoiGemini,
        thu_lai_sau_giay: Option<u64>,
        viec: &'static str,
    ) {
        // Tài khoản bị dừng giữa lượt không phải tài khoản hỏng: bật lại là dùng được ngay.
        if self.so_tam_dung(idx) {
            return;
        }
        let giay_nghi = match loai {
            LoaiLoiGemini::XacThuc => NGHI_XAC_THUC_GIAY,
            LoaiLoiGemini::BiChanTruyCap => NGHI_MAY_CHU_GIAY,
            LoaiLoiGemini::HanMuc => thu_lai_sau_giay.unwrap_or(NGHI_HAN_MUC_GIAY),
            LoaiLoiGemini::MayChu | LoaiLoiGemini::HetGio => NGHI_MAY_CHU_GIAY,
            LoaiLoiGemini::BotGuardChuaCauHinh | LoaiLoiGemini::BotGuardLoi => return,
        };
        tracing::warn!(
            tai_khoan = %che_psid,
            loai = ?loai,
            "gemini-web: tài khoản gặp lỗi, tạm chuyển sang tài khoản kế"
        );
        let mut ds = self.tai_khoan.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(tk) = theo_so(&mut ds, idx) {
            if let Some(p) = &tk.phien {
                let (ly_do, cho) = match loai {
                    LoaiLoiGemini::XacThuc | LoaiLoiGemini::BiChanTruyCap => (LyDo::PhienHetHan, None),
                    LoaiLoiGemini::HanMuc => (LyDo::HetHanMuc, Some(giay_nghi)),
                    _ => (LyDo::LoiMang, None),
                };
                crate::luong_dung::bao_loi(&p.email, ly_do, cho);
            }
            if loai == LoaiLoiGemini::XacThuc {
                if tk.trang_thai == TrangThaiTaiKhoan::SanSang {
                    tracing::warn!(
                        tai_khoan = %che_psid,
                        "gemini-web: tài khoản chuyển sang chưa xác thực"
                    );
                }
                tk.trang_thai = TrangThaiTaiKhoan::ChuaXacThuc;
                tk.snlm0e = None;
                tk.thong_tin_moi = None;
            }
            let den = Instant::now() + Duration::from_secs(giay_nghi);
            if loai == LoaiLoiGemini::HanMuc && viec != VIEC_CHAT {
                tk.nghi_rieng.insert(viec, den);
                return;
            }
            tk.khoe = false;
            tk.nghi_den = Some(den);
            if loai == LoaiLoiGemini::XacThuc {
                self.thong_bao_model.notify_one();
            }
            tk.ly_do_nghi = match loai {
                LoaiLoiGemini::XacThuc => LyDo::PhienHetHan,
                LoaiLoiGemini::HanMuc => LyDo::HetHanMuc,
                LoaiLoiGemini::MayChu | LoaiLoiGemini::HetGio => LyDo::LoiMang,
                _ => LyDo::KhongRo,
            };
        }
    }

    async fn tao_http_client_an_toan(&self) -> Result<(reqwest::Client, String), LoiGeminiWeb> {
        let ua = client::USER_AGENT_WEB.to_string();
        let goc_sach = self.base_url.trim().trim_end_matches('/').to_string();
        let mut ghim = None;
        if goc_sach != MAY_CHU_MAC_DINH {
            let (_, host, port, ip) = kiem_va_phan_giai_url(&goc_sach, self.cho_phep_loopback).await.map_err(|e| {
                tracing::warn!(chi_tiet = %e, "gemini-web: địa chỉ nguồn Gemini bị chặn theo chính sách an toàn");
                LoiGeminiWeb::may_chu("Địa chỉ nguồn Gemini không hợp lệ hoặc bị chặn theo chính sách an toàn.")
            })?;
            if host.parse::<IpAddr>().is_err() {
                ghim = Some((host, SocketAddr::new(ip, port)));
            }
        }
        let mut giu = self.http_google.lock().unwrap_or_else(|e| e.into_inner());
        if ghim.is_none()
            && let Some((ref ua_cu, ref client)) = *giu
            && *ua_cu == ua
        {
            return Ok((client.clone(), goc_sach));
        }
        let mut builder = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(Duration::from_secs(10))
            .timeout(self.timeout_dur)
            .user_agent(ua.as_str());
        if let Some((ref host, dia_chi)) = ghim {
            builder = builder.resolve(host, dia_chi);
        }
        let client = builder.build().map_err(|_| LoiGeminiWeb::may_chu("Không khởi tạo được kết nối tới nguồn Gemini"))?;
        if ghim.is_none() {
            *giu = Some((ua, client.clone()));
        }
        Ok((client, goc_sach))
    }

    #[allow(clippy::too_many_arguments)]
    async fn chay_mot_luot_tk(
        &self,
        http_client: &reqwest::Client,
        base_url: &str,
        tk: &BanSaoTaiKhoan,
        prompt: &str,
        ten_model: &str,
        tuy_chon: &TuyChonChat,
        tx: mpsc::Sender<String>,
    ) -> Result<AnhVe, LoiGeminiWeb> {
        if let Some(e) = &tk.email {
            crate::luong_dung::bao_phuc_vu(e);
        }
        if tk.can_khoi_tao_lai_ranh {
            tracing::info!(
                tai_khoan = %tk.che_psid,
                "gemini-web: tài khoản rảnh quá ngưỡng, sẽ khởi tạo lại phiên"
            );
        }
        if self.duong_truyen == "moi" {
            let mut cookies_cap_nhat = tk.cookies.clone();
            let mut da_khoi_tao_lai = tk.can_khoi_tao_lai_ranh;
            let mut tuy_chon_moi = TuyChonLuotMoi {
                temporary: tuy_chon.temporary,
                thinking_level: tuy_chon.thinking_level,
                personal_context_disabled: None,
                tep: Vec::new(),
                cong_cu: tuy_chon.cong_cu,
                chi_ban_cuoi: tuy_chon.chi_ban_cuoi,
            };
            let tx_anh = tx.clone();

            let (thong_tin, kq) = {
                let thong_tin = match tk.thong_tin_moi.clone() {
                    Some(tt) => tt,
                    None => {
                        da_khoi_tao_lai = true;
                        match bootstrap_app(
                            http_client,
                            base_url,
                            &mut cookies_cap_nhat,
                            self.timeout_dur,
                        )
                        .await
                        {
                            Ok(tt) => tt,
                            Err(err) => {
                                if !matches!(
                                    err.loai,
                                    LoaiLoiGemini::XacThuc | LoaiLoiGemini::BiChanTruyCap
                                ) && cookies_cap_nhat != tk.cookies
                                {
                                    self.luu_cookie_sau_loi_khong_xac_thuc(
                                        tk.idx,
                                        &tk.cookies,
                                        &cookies_cap_nhat,
                                    );
                                }
                                return Err(err);
                            }
                        }
                    }
                };

                let (model, tat_ngu_canh) =
                    self.model_cua_tk(http_client, base_url, tk, &mut cookies_cap_nhat, &thong_tin.snlm0e, ten_model).await?;
                tuy_chon_moi.personal_context_disabled = tat_ngu_canh;
                tuy_chon_moi.temporary |= phai_chat_tam(tat_ngu_canh);
                for t in &tuy_chon.tep {
                    self.kiem_con_duoc_gui_giu_cookie(tk, &cookies_cap_nhat)?;
                    let da_tai = tep::tai_len(http_client, base_url, &thong_tin, &cookies_cap_nhat, t, self.timeout_dur).await?;
                    tuy_chon_moi.tep.push(da_tai);
                }

                let kq = chay_luot_process_session_voi_cookies_mut(
                    http_client,
                    base_url,
                    &thong_tin,
                    &mut cookies_cap_nhat,
                    prompt,
                    &model,
                    tx,
                    self.botguard_url.as_deref(),
                    self.botguard_key.as_deref(),
                    &tk.id_mo,
                    self.cho_phep_loopback,
                    self.max_resp_bytes,
                    self.timeout_dur,
                    &tuy_chon_moi,
                    None,
                    None,
                    &|| self.con_duoc_gui(tk),
                )
                .await;
                (thong_tin, kq)
            };

            match kq {
                Ok(ds_url) => {
                    let mut anh = AnhVe::new();
                    let la_video = matches!(tuy_chon.cong_cu, CongCu::Video { .. });
                    let la_nhac = matches!(tuy_chon.cong_cu, CongCu::Nhac);
                    if la_nhac && !ds_url.is_empty() {
                        let kq = tep::tai_nhac_ve(http_client, base_url, &cookies_cap_nhat, &ds_url, self.timeout_dur).await.map(|(b, _)| b);
                        if let Err(e) = &kq {
                            tracing::warn!(chi_tiet = %e.thong_diep, "gemini-web: đã tạo nhạc nhưng không tải được âm thanh hợp lệ");
                        }
                        anh.push(kq);
                    }
                    if la_video && !ds_url.is_empty() {
                        let kq = tep::tai_video_ve(http_client, base_url, &cookies_cap_nhat, &ds_url, self.timeout_dur).await;
                        if let Err(e) = &kq {
                            tracing::warn!(chi_tiet = %e.thong_diep, "gemini-web: đã tạo video nhưng không tải về được");
                        }
                        anh.push(kq);
                    }
                    for u in ds_url.iter().filter(|_| !la_video && !la_nhac) {
                        let mut kq = tep::tai_anh_ve(http_client, base_url, &cookies_cap_nhat, u, self.timeout_dur).await;
                        if self.xoa_dau_anh
                            && let Ok(a) = &kq
                        {
                            let a = a.clone();
                            // Giải mã và mã lại ảnh 2048 điểm tốn CPU: không chạy trên luồng async.
                            if let Ok(Some(sach)) = tokio::task::spawn_blocking(move || crate::anh_ai::xoa_dau::go_dau(&a)).await {
                                tracing::info!("gemini-web: đã gỡ dấu ngôi sao trên ảnh vẽ");
                                kq = Ok(sach);
                            }
                        }
                        if let Err(e) = &kq {
                            tracing::warn!(chi_tiet = %e.thong_diep, "gemini-web: đã vẽ ảnh nhưng không tải về được");
                        }
                        if tuy_chon.cong_cu == CongCu::Khong {
                            let chu = kq.as_ref().map_or_else(|_| "\n\n(Gemini đã vẽ ảnh nhưng không tải về được.)".to_string(), |a| tep::anh_markdown(a));
                            let _ = tx_anh.send(chu).await;
                        }
                        anh.push(kq);
                    }
                    let cau_hinh_xoay = thong_tin.rotation_settings.clone();
                    // Nhạc chỉ tính thành công khi đã có byte âm thanh hợp lệ.
                    if la_nhac && !anh.iter().any(|a| a.as_ref().is_ok_and(|b| tep::kieu_nhac(b).is_some())) {
                        // Không tính thành công, nhưng cookie mới trong lượt vẫn phải giữ.
                        if cookies_cap_nhat != tk.cookies {
                            self.luu_cookie_sau_loi_khong_xac_thuc(tk.idx, &tk.cookies, &cookies_cap_nhat);
                        }
                        return Ok(anh);
                    }
                    self.danh_dau_thanh_cong(
                        tk.idx,
                        Some(thong_tin.snlm0e.clone()),
                        Some(thong_tin),
                        &tk.cookies,
                        Some(cookies_cap_nhat),
                        da_khoi_tao_lai,
                        cau_hinh_xoay,
                    );
                    Ok(anh)
                }
                Err(err) => {
                    if !matches!(
                        err.loai,
                        LoaiLoiGemini::XacThuc | LoaiLoiGemini::BiChanTruyCap
                    ) && cookies_cap_nhat != tk.cookies
                    {
                        self.luu_cookie_sau_loi_khong_xac_thuc(
                            tk.idx,
                            &tk.cookies,
                            &cookies_cap_nhat,
                        );
                    }
                    Err(err)
                }
            }
        } else {
            let mut cookies_cap_nhat = tk.cookies.clone();
            let mut snlm0e = tk.snlm0e.clone();
            let mut da_khoi_tao_lai = tk.can_khoi_tao_lai_ranh;
            let mut cau_hinh_xoay: Option<CauHinhXoayCookie> = None;
            if snlm0e.is_none() {
                let (snl, ch_xoay) = match init_cu_voi_cookies(
                    http_client,
                    base_url,
                    &mut cookies_cap_nhat,
                    self.timeout_dur,
                )
                .await
                {
                    Ok(kq) => kq,
                    Err(err) => {
                        if !matches!(
                            err.loai,
                            LoaiLoiGemini::XacThuc | LoaiLoiGemini::BiChanTruyCap
                        ) && cookies_cap_nhat != tk.cookies
                        {
                            self.luu_cookie_sau_loi_khong_xac_thuc(
                                tk.idx,
                                &tk.cookies,
                                &cookies_cap_nhat,
                            );
                        }
                        return Err(err);
                    }
                };
                snlm0e = Some(snl);
                cau_hinh_xoay = ch_xoay;
                da_khoi_tao_lai = true;
            }
            let snl_str = snlm0e.as_deref().unwrap_or("");
            let (model, tat_ngu_canh) = self.model_cua_tk(http_client, base_url, tk, &mut cookies_cap_nhat, snl_str, ten_model).await?;
            let mut ctx = NguCanhHeaderModel::tu_model(
                &model,
                "en",
                "",
                &tao_uuid_v4_hoa(),
                "",
                "UTC",
            );
            ctx.temporary = tuy_chon.temporary || phai_chat_tam(tat_ngu_canh);
            ctx.thinking |= tuy_chon.thinking_level.is_some();
            ctx.thinking_level = tuy_chon
                .thinking_level
                .map(MucSuyLuan::gia_tri_proto)
                .unwrap_or(1_u64);
            let header_them: BTreeMap<String, String> = tao_bo_header_model(&ctx, true)
                .into_iter()
                .filter(|(k, _)| {
                    k == "x-goog-ext-525001261-jspb" || k == "x-goog-ext-73010989-jspb"
                })
                .collect();

            self.kiem_con_duoc_gui_giu_cookie(tk, &cookies_cap_nhat)?;
            let kq = generate_stream_cu_voi_cookies(
                http_client,
                base_url,
                &mut cookies_cap_nhat,
                snl_str,
                prompt,
                ten_model,
                Some(&header_them),
                self.max_resp_bytes,
                self.timeout_dur,
                tuy_chon.chi_ban_cuoi,
                tx,
            )
            .await;

            match kq {
                Ok(()) => {
                    self.danh_dau_thanh_cong(
                        tk.idx,
                        snlm0e,
                        None,
                        &tk.cookies,
                        Some(cookies_cap_nhat),
                        da_khoi_tao_lai,
                        cau_hinh_xoay,
                    );
                    Ok(AnhVe::new())
                }
                Err(err) => {
                    if !matches!(
                        err.loai,
                        LoaiLoiGemini::XacThuc | LoaiLoiGemini::BiChanTruyCap
                    ) && cookies_cap_nhat != tk.cookies
                    {
                        self.luu_cookie_sau_loi_khong_xac_thuc(
                            tk.idx,
                            &tk.cookies,
                            &cookies_cap_nhat,
                        );
                    }
                    Err(err)
                }
            }
        }
    }

    async fn thu_gom_van_ban_khong_stream(
        &self,
        http_client: &reqwest::Client,
        base_url: &str,
        tk: &BanSaoTaiKhoan,
        prompt: &str,
        ten_model: &str,
        tuy_chon: &TuyChonChat,
    ) -> Result<(String, bool), LoiGeminiWeb> {
        let (tx, mut rx) = mpsc::channel::<String>(64_usize);
        let (kq, van_ban) = tokio::join!(
            self.chay_mot_luot_tk(http_client, base_url, tk, prompt, ten_model, tuy_chon, tx),
            async move {
                let mut gop = String::new();
                while let Some(delta) = rx.recv().await {
                    gop.push_str(&delta);
                }
                gop
            }
        );
        Ok((van_ban, !kq?.is_empty()))
    }

    fn chuyen_loi_het_tai_khoan(
        loi_cuoi: Option<LoiGeminiWeb>,
        retry_after_max: Option<u64>,
    ) -> LoiApi {
        let Some(err) = loi_cuoi else {
            return LoiApi::new(
                502_u16,
                "gemini.google.com lỗi phía máy chủ.",
                Some("api_error"),
                Some("gemini_upstream_error"),
            );
        };
        match err.loai {
            LoaiLoiGemini::XacThuc => LoiApi::new(
                401_u16,
                "Google không nhận phiên của tài khoản Gemini web nào. Vào Tài khoản, bấm đăng nhập tự động để lấy phiên mới.",
                Some("authentication_error"),
                Some("cookie_rejected"),
            )
            .voi_tieu_de("WWW-Authenticate", "Bearer"),
            LoaiLoiGemini::BiChanTruyCap => LoiApi::new(
                403_u16,
                "gemini.google.com từ chối truy cập (có thể bị chặn IP/vùng hoặc quyền tài khoản).",
                Some("permission_error"),
                Some("gemini_forbidden"),
            ),
            LoaiLoiGemini::HanMuc => LoiApi::new(
                429_u16,
                "Mọi tài khoản gemini-web đều bị giới hạn lượt — thử lại sau.",
                Some("rate_limit_error"),
                Some("rate_limit_exceeded"),
            )
            .voi_tieu_de(
                "Retry-After",
                retry_after_max
                    .or(err.thu_lai_sau_giay)
                    .unwrap_or(1_u64)
                    .to_string(),
            ),
            LoaiLoiGemini::HetGio => LoiApi::new(
                504_u16,
                "gemini.google.com không phản hồi kịp.",
                Some("api_error"),
                Some("gemini_timeout"),
            ),
            LoaiLoiGemini::BotGuardChuaCauHinh | LoaiLoiGemini::BotGuardLoi => err.into(),
            LoaiLoiGemini::MayChu => LoiApi::new(
                502_u16,
                "gemini.google.com lỗi phía máy chủ.",
                Some("api_error"),
                Some("gemini_upstream_error"),
            ),
        }
    }

    #[allow(clippy::too_many_arguments)]
    async fn xu_ly_response_format(
        &self,
        http_client: &reqwest::Client,
        base_url: &str,
        tk: &BanSaoTaiKhoan,
        prompt: &str,
        ten_model: &str,
        tuy_chon: &TuyChonChat,
        van_ban: &str,
        response_format: Option<&Map<String, Value>>,
        da_ve: bool,
    ) -> Result<Option<String>, Result<LoiApi, LoiGeminiWeb>> {
        let Some(rf) = response_format else {
            return Ok(None);
        };
        let rf_type = rf.get("type").and_then(Value::as_str).unwrap_or("");
        if rf_type == "json_object" {
            if let Ok(parsed) = schema_validator::trich_xuat_json_theo(van_ban, |v| {
                if v.is_object() { Ok(()) } else { Err("không phải đối tượng JSON".to_string()) }
            }) {
                return Ok(Some(
                    serde_json::to_string(&parsed).unwrap_or_else(|_| "{}".to_string()),
                ));
            }
            if da_ve {
                return Err(Ok(LoiApi::new(
                    502_u16,
                    "Không thể tạo đầu ra JSON hợp lệ",
                    Some("server_error"),
                    Some("structured_output_failed"),
                )));
            }
            let prompt_sua = format!(
                "{prompt}\n\nSystem: Your previous response was not valid JSON. \
                You MUST return ONLY a valid JSON object. Do not include markdown fences or text outside JSON."
            );
            if self.dang_tam_dung(tk.email.as_deref()) {
                return Err(Ok(LoiApi::new(503, "Tài khoản Gemini đang tạm dừng.", Some("api_error"), Some("account_paused"))));
            }
            let (van_ban_2, _) = self
                .thu_gom_van_ban_khong_stream(
                    http_client,
                    base_url,
                    tk,
                    &prompt_sua,
                    ten_model,
                    tuy_chon,
                )
                .await
                .map_err(Err)?;
            if let Ok(parsed) = schema_validator::trich_xuat_json_theo(&van_ban_2, |v| {
                if v.is_object() { Ok(()) } else { Err("không phải đối tượng JSON".to_string()) }
            }) {
                return Ok(Some(
                    serde_json::to_string(&parsed).unwrap_or_else(|_| "{}".to_string()),
                ));
            }
            return Err(Ok(LoiApi::new(
                502_u16,
                "Không thể tạo đầu ra JSON hợp lệ sau khi thử lại",
                Some("server_error"),
                Some("structured_output_failed"),
            )));
        }

        if rf_type == "json_schema" {
            let empty_schema = Value::Object(Default::default());
            let schema = rf
                .get("json_schema")
                .and_then(Value::as_object)
                .and_then(|o| o.get("schema"))
                .unwrap_or(&empty_schema);

            let err_msg = match schema_validator::trich_xuat_json_theo(van_ban, |v| {
                kiem_tra_json_schema(v, schema)
            }) {
                Ok(parsed) => {
                    return Ok(Some(
                        serde_json::to_string(&parsed).unwrap_or_else(|_| "{}".to_string()),
                    ));
                }
                Err(e) => e,
            };
            if da_ve {
                return Err(Ok(LoiApi::new(
                    502_u16,
                    "Không thể tạo đầu ra JSON Schema hợp lệ",
                    Some("server_error"),
                    Some("structured_output_failed"),
                )));
            }
            let schema_str = serde_json::to_string(schema).unwrap_or_else(|_| "{}".to_string());
            let prompt_sua = format!(
                "{prompt}\n\nSystem: Your previous response did not match the JSON Schema. Error: {err_msg}. \
                You MUST return ONLY a valid JSON object strictly conforming to schema:\n{schema_str}\n\
                Do not include markdown fences or text outside JSON."
            );
            if self.dang_tam_dung(tk.email.as_deref()) {
                return Err(Ok(LoiApi::new(503, "Tài khoản Gemini đang tạm dừng.", Some("api_error"), Some("account_paused"))));
            }
            let (van_ban_2, _) = self
                .thu_gom_van_ban_khong_stream(
                    http_client,
                    base_url,
                    tk,
                    &prompt_sua,
                    ten_model,
                    tuy_chon,
                )
                .await
                .map_err(Err)?;
            let err_msg_2 = match schema_validator::trich_xuat_json_theo(&van_ban_2, |v| {
                kiem_tra_json_schema(v, schema)
            }) {
                Ok(parsed) => {
                    return Ok(Some(
                        serde_json::to_string(&parsed).unwrap_or_else(|_| "{}".to_string()),
                    ));
                }
                Err(e) => e,
            };
            return Err(Ok(LoiApi::new(
                502_u16,
                format!("Không thể tạo đầu ra JSON Schema hợp lệ sau khi thử lại: {err_msg_2}"),
                Some("server_error"),
                Some("structured_output_failed"),
            )));
        }

        Ok(None)
    }

    /// Đổi tên khách gọi thành tên chuẩn của model đang có. Chưa biết model nào thì hỏi Google ngay, hỏi hỏng thì báo đúng lý do.
    async fn giai_ten_model(&self, ten: Option<&str>) -> Result<String, LoiApi> {
        let tim = || {
            let tam_dung = self.tam_dung.lock().unwrap_or_else(|e| e.into_inner()).clone();
            let co = models_dung_duoc(&self.tai_khoan.lock().unwrap_or_else(|e| e.into_inner()), &tam_dung);
            (chon_model(&co, ten).map(|m| m.model_name.clone()), co)
        };
        if let (Some(m), _) = tim() {
            return Ok(m);
        }
        self.kiem_tat_ca_tam_dung()?;
        let loi = self.hoi_model().await;
        self.kiem_tat_ca_tam_dung()?;
        match tim() {
            (Some(m), _) => Ok(m),
            (None, co) if !co.is_empty() => Err(LoiApi::new(
                400_u16,
                format!(
                    "Tài khoản Gemini không có model «{}». Đang có: {}.",
                    ten.unwrap_or(""),
                    co.iter().map(|m| id_day_du(&m.model_name)).collect::<Vec<_>>().join(", ")
                ),
                Some("invalid_request_error"),
                Some("invalid_model"),
            )),
            _ => Err(loi.map_or_else(
                || {
                    LoiApi::new(
                        503_u16,
                        "Chưa lấy được danh sách model từ Gemini. Kiểm tra tài khoản Google ở phần Tài khoản rồi thử lại.",
                        Some("server_error"),
                        Some("model_list_unavailable"),
                    )
                },
                LoiApi::from,
            )),
        }
    }

    async fn cho_luot_json<T>(kenh: &mpsc::Sender<Vec<u8>>, luot: impl std::future::Future<Output = T>) -> Option<T> {
        tokio::select! {
            biased;
            () = kenh.closed() => None,
            kq = luot => Some(kq),
        }
    }

    async fn thuc_hien_chat(&self, than: &Value, stream: bool, kenh: Option<mpsc::Sender<Vec<u8>>>) -> Result<PhanHoiChat, LoiApi> {
        if stream
            && let Some(tx) = &kenh
            && matches!(than["response_format"]["type"].as_str(), Some("json_object" | "json_schema"))
        {
            // Huỷ cả lượt sửa JSON đang chờ Gemini khi khách ngắt SSE.
            return Self::cho_luot_json(tx, self.chay_chat(than, stream, kenh.clone())).await
                .unwrap_or_else(|| Err(LoiApi::new(499, "Khách đã ngắt kết nối.", None, None)));
        }
        self.chay_chat(than, stream, kenh).await
    }

    async fn chay_chat(&self, than: &Value, stream: bool, kenh: Option<mpsc::Sender<Vec<u8>>>) -> Result<PhanHoiChat, LoiApi> {
        if let Some(ref err_msg) = self.loi_kho {
            tracing::warn!(loi = %err_msg, "gemini-web: kho cookie không đọc được");
            return Err(LoiApi::new(
                503_u16,
                "Kho cookie gemini-web không đọc được (kiểm tra tệp cấu hình, quyền 0600 và nhật ký máy chủ).",
                Some("server_error"),
                Some("cookie_store_unreadable"),
            ));
        }

        // Đường truyền cũ không có chỗ gắn tệp.
        let (than, tep) = if self.duong_truyen == "moi" { tep::tach(than)? } else { (than.clone(), Vec::new()) };
        let than = &than;
        crate::nha_cung_cap::chi_nhan_chu(than)?;
        let prompt = chuyen_thanh_prompt(than);
        if prompt.is_empty() {
            return Err(LoiApi::new(
                400_u16,
                "Thiếu messages (danh sách hội thoại rỗng).",
                Some("invalid_request_error"),
                Some("invalid_request"),
            ));
        }
        let so_ky_tu = prompt.chars().count();
        if so_ky_tu > TOI_DA_KY_TU_PROMPT {
            return Err(LoiApi::new(
                413_u16,
                format!(
                    "Nội dung yêu cầu quá dài ({so_ky_tu} ký tự, tối đa {TOI_DA_KY_TU_PROMPT} ký tự)."
                ),
                Some("invalid_request_error"),
                Some("request_too_large"),
            ));
        }

        if self.tai_khoan.lock().unwrap_or_else(|e| e.into_inner()).is_empty() {
            return Err(LoiApi::new(
                401_u16,
                "gemini-web chưa có phiên hợp lệ (__Secure-1PSID): cấu hình cookie rồi gọi lại.",
                Some("authentication_error"),
                Some("can_dang_nhap"),
            )
            .voi_tieu_de("WWW-Authenticate", "Bearer"));
        }

        self.kiem_tat_ca_tam_dung()?;
        if self.duong_truyen == "moi"
            && self
                .botguard_url
                .as_deref()
                .map(str::trim)
                .is_none_or(str::is_empty)
        {
            return Err(LoiGeminiWeb::botguard_chua_cau_hinh(
                "Đường truyền mới chưa được cấu hình dịch vụ BotGuard.",
            )
            .into());
        }

        let (http_client, base_url) = self
            .tao_http_client_an_toan()
            .await
            .map_err(LoiApi::from)?;

        let ten_model = self.giai_ten_model(than.get("model").and_then(Value::as_str)).await?;
        let model_id = id_day_du(&ten_model);

        let tools_opt = than.get("tools").and_then(Value::as_array);
        let tool_choice_none = than
            .get("tool_choice")
            .and_then(Value::as_str)
            .is_some_and(|s| s == "none");
        let tools_hieu_luc: Option<&[Value]> =
            tools_opt.filter(|arr| !arr.is_empty() && !tool_choice_none).map(Vec::as_slice);
        let response_format = than.get("response_format").and_then(Value::as_object);
        let temporary = than
            .get("temporary")
            .and_then(Value::as_bool)
            .or_else(|| {
                than.get("extra_body")
                    .and_then(|v| v.get("temporary"))
                    .and_then(Value::as_bool)
            })
            .unwrap_or(self.chat_tam_mac_dinh);
        let thinking_level = than
            .get("thinking_level")
            .and_then(Value::as_str)
            .or_else(|| {
                than.get("extra_body")
                    .and_then(|v| v.get("thinking_level"))
                    .and_then(Value::as_str)
            })
            .and_then(MucSuyLuan::tu_chuoi);
        // Stream có định dạng JSON phải gom bản cuối: Gemini viết lại phần
        // đã phát thì chuỗi gom theo delta có thể hỏng JSON.
        let dinh_dang_json = response_format.filter(|rf| {
            matches!(rf.get("type").and_then(Value::as_str), Some("json_object" | "json_schema"))
        });
        let tuy_chon = TuyChonChat {
            temporary,
            thinking_level,
            tep,
            cong_cu: CongCu::Khong,
            chi_ban_cuoi: !stream || dinh_dang_json.is_some(),
        };
        // Tài khoản biết chắc là không có model này thì bỏ qua, không đổi sang model khác.
        let ds: Vec<BanSaoTaiKhoan> = self
            .thu_tu_tai_khoan(tuy_chon.viec())
            .into_iter()
            .filter(|tk| tk.models_kha_dung.is_empty() || chon_model(&tk.models_kha_dung, Some(&ten_model)).is_some())
            .collect();

        if !stream {
            let mut loi_cuoi: Option<LoiGeminiWeb> = None;
            let mut retry_after_max: Option<u64> = None;
            let mut cac_tk_bi_403: Vec<(usize, String)> = Vec::new();
            for tk in &ds {
                if self.dang_tam_dung(tk.email.as_deref()) {
                    continue;
                }
                match self
                    .thu_gom_van_ban_khong_stream(
                        &http_client,
                        &base_url,
                        tk,
                        &prompt,
                        &ten_model,
                        &tuy_chon,
                    )
                    .await
                {
                    Ok((van_ban, da_ve)) => {
                        if !cac_tk_bi_403.is_empty() {
                            self.danh_dau_403_chua_xac_thuc(&cac_tk_bi_403);
                        }
                        let (mut van_ban_sach, tool_calls) = match tools_hieu_luc {
                            Some(tools) => {
                                let kq_tc = trich_xuat_tool_calls_chi_tiet(&van_ban, tools);
                                (kq_tc.van_ban_sach, kq_tc.tool_calls)
                            }
                            None => (van_ban.clone(), Vec::new()),
                        };

                        if tool_calls.is_empty() {
                            match self
                                .xu_ly_response_format(
                                    &http_client,
                                    &base_url,
                                    tk,
                                    &prompt,
                                    &ten_model,
                                    &tuy_chon,
                                    &van_ban,
                                    response_format,
                                    da_ve,
                                )
                                .await
                            {
                                Ok(Some(json_str)) => van_ban_sach = json_str,
                                Ok(None) => {}
                                Err(Ok(api_err)) if api_err.code.as_deref() == Some("account_paused") => continue,
                                Err(Ok(api_err)) => return Err(api_err),
                                Err(Err(gem_err)) => {
                                    self.danh_dau_loi(
                                        tk.idx,
                                        &tk.che_psid,
                                        gem_err.loai,
                                        gem_err.thu_lai_sau_giay,
                                        tuy_chon.viec(),
                                    );
                                    if gem_err.loai == LoaiLoiGemini::BiChanTruyCap {
                                        cac_tk_bi_403.push((tk.idx, tk.che_psid.clone()));
                                    } else if gem_err.loai == LoaiLoiGemini::HanMuc {
                                        let giay = gem_err.thu_lai_sau_giay.unwrap_or(1_u64);
                                        retry_after_max = Some(
                                            retry_after_max.map_or(giay, |cu| cu.max(giay)),
                                        );
                                    }
                                    if matches!(
                                        gem_err.loai,
                                        LoaiLoiGemini::BotGuardChuaCauHinh
                                            | LoaiLoiGemini::BotGuardLoi
                                    ) {
                                        return Err(gem_err.into());
                                    }
                                    loi_cuoi = Some(gem_err);
                                    continue;
                                }
                            }
                        }

                        let tc_opt = (!tool_calls.is_empty()).then_some(tool_calls.as_slice());
                        return Ok(PhanHoiChat::Json(phan_hoi_json(
                            &model_id,
                            &van_ban_sach,
                            tc_opt,
                        )));
                    }
                    Err(e) => {
                        tracing::warn!(ma = e.ma, ma_loi = e.code, thong_diep = %e.thong_diep, "gemini-web: lỗi từ lượt gọi Gemini");
                        self.danh_dau_loi(tk.idx, &tk.che_psid, e.loai, e.thu_lai_sau_giay, tuy_chon.viec());
                        if e.loai == LoaiLoiGemini::BiChanTruyCap {
                            cac_tk_bi_403.push((tk.idx, tk.che_psid.clone()));
                        } else if e.loai == LoaiLoiGemini::HanMuc {
                            let giay = e.thu_lai_sau_giay.unwrap_or(1_u64);
                            retry_after_max =
                                Some(retry_after_max.map_or(giay, |cu| cu.max(giay)));
                        }
                        if matches!(
                            e.loai,
                            LoaiLoiGemini::BotGuardChuaCauHinh | LoaiLoiGemini::BotGuardLoi
                        ) {
                            return Err(e.into());
                        }
                        loi_cuoi = Some(e);
                    }
                }
            }
            if !cac_tk_bi_403.is_empty() {
                if self.co_tk_khac_chay_duoc_gan_day(&cac_tk_bi_403, Duration::from_secs(60_u64)) {
                    self.danh_dau_403_chua_xac_thuc(&cac_tk_bi_403);
                } else {
                    tracing::warn!(
                        "gemini-web: mọi tài khoản đều gặp HTTP 403 cùng lúc, nghi chặn IP/vùng — KHÔNG đánh dấu hết hạn cookie"
                    );
                }
            }
            self.kiem_tat_ca_tam_dung()?;
            return Err(Self::chuyen_loi_het_tai_khoan(loi_cuoi, retry_after_max));
        }

        // Đường stream SSE
        let dinh_dang_json = response_format.filter(|rf| {
            matches!(rf.get("type").and_then(Value::as_str), Some("json_object" | "json_schema"))
        });
        let hoan_thanh_id = tao_hoan_thanh_id();
        let tao_luc = crate::thoi_gian::unix_now_secs();
        let mut loi_cuoi: Option<LoiGeminiWeb> = None;
        let mut retry_after_max: Option<u64> = None;
        let mut cac_tk_bi_403: Vec<(usize, String)> = Vec::new();

        let mut ra = RaSse { kenh, gom: Vec::new(), dau: Some(chunk_vai_tro(&model_id, &hoan_thanh_id, tao_luc)) };
        for tk in &ds {
            if self.dang_tam_dung(tk.email.as_deref()) {
                continue;
            }
            let (tx, mut rx) = mpsc::channel::<String>(64_usize);
            let mut loc_opt = tools_hieu_luc.map(|_| LocToolCallStream::moi());
            let mut da_ra_du_lieu = false;
            let mut van_ban_json = String::new();

            let (kq_luot, _) = tokio::join!(
                self.chay_mot_luot_tk(
                    &http_client,
                    &base_url,
                    tk,
                    &prompt,
                    &ten_model,
                    &tuy_chon,
                    tx,
                ),
                async {
                    while let Some(delta) = rx.recv().await {
                        if dinh_dang_json.is_some() {
                            van_ban_json.push_str(&delta);
                            if ra.kenh.as_ref().is_some_and(|k| k.is_closed()) {
                                rx.close();
                            }
                            continue;
                        }
                        da_ra_du_lieu = true;
                        let phat = loc_opt.as_mut().map_or_else(|| delta.clone(), |loc| loc.feed(&delta));
                        if !phat.is_empty() && !ra.phat(chunk_delta(&model_id, &hoan_thanh_id, tao_luc, &phat)).await {
                            // Khách đã đi: đóng kênh để lượt với Gemini kết thúc gọn.
                            rx.close();
                        }
                    }
                }
            );

            if kq_luot.is_ok() && dinh_dang_json.is_some()
                && ra.kenh.as_ref().is_some_and(|k| k.is_closed())
            {
                return Ok(PhanHoiChat::Sse(ra.gom));
            }
            let kq_luot = if let (Ok(anh), Some(rf)) = (&kq_luot, dinh_dang_json) {
                let co_goi_cong_cu = tools_hieu_luc.is_some_and(|tools| {
                    !trich_xuat_tool_calls_chi_tiet(&van_ban_json, tools).tool_calls.is_empty()
                });
                if co_goi_cong_cu {
                    if let Some(loc) = &mut loc_opt {
                        let phat = loc.feed(&van_ban_json);
                        if !phat.is_empty() {
                            ra.phat(chunk_delta(&model_id, &hoan_thanh_id, tao_luc, &phat)).await;
                        }
                    }
                    kq_luot
                } else {
                    // Đã trừ lượt vẽ, kể cả khi tải ảnh về hỏng.
                    match self.xu_ly_response_format(
                        &http_client, &base_url, tk, &prompt, &ten_model, &tuy_chon, &van_ban_json, Some(rf), !anh.is_empty(),
                    ).await {
                        Ok(sach) => {
                            loc_opt = None;
                            let chu = sach.as_deref().unwrap_or(&van_ban_json);
                            ra.phat(chunk_delta(&model_id, &hoan_thanh_id, tao_luc, chu)).await;
                            kq_luot
                        }
                        Err(Ok(e)) if e.code.as_deref() == Some("account_paused") => continue,
                        Err(Ok(e)) => return Err(e),
                        Err(Err(e)) => Err(e),
                    }
                }
            } else {
                kq_luot
            };
            match kq_luot {
                Ok(_) => {
                    if !cac_tk_bi_403.is_empty() {
                        self.danh_dau_403_chua_xac_thuc(&cac_tk_bi_403);
                    }
                    if let (Some(mut loc), Some(tools)) = (loc_opt, tools_hieu_luc) {
                        let duoi = loc.flush();
                        if !duoi.is_empty() {
                            ra.phat(chunk_delta(&model_id, &hoan_thanh_id, tao_luc, &duoi)).await;
                        }
                        let kq_tc = trich_xuat_tool_calls_chi_tiet(&loc.van_ban_day_du(), tools);
                        let phan_chua_phat = loc.duoi_cuoi(&kq_tc.van_ban_sach);
                        let tool_calls = kq_tc.tool_calls;
                        if !phan_chua_phat.is_empty() {
                            ra.phat(chunk_delta(
                                &model_id,
                                &hoan_thanh_id,
                                tao_luc,
                                &phan_chua_phat,
                            )).await;
                        }
                        if !tool_calls.is_empty() {
                            ra.phat(chunk_delta_tool_calls(
                                &model_id,
                                &hoan_thanh_id,
                                tao_luc,
                                &tool_calls,
                            )).await;
                            ra.phat(chunk_ket_thuc(
                                &model_id,
                                &hoan_thanh_id,
                                tao_luc,
                                "tool_calls",
                            )).await;
                        } else {
                            ra.phat(chunk_ket_thuc(&model_id, &hoan_thanh_id, tao_luc, "stop")).await;
                        }
                    } else {
                        ra.phat(chunk_ket_thuc(&model_id, &hoan_thanh_id, tao_luc, "stop")).await;
                    }
                    ra.phat(dong_done()).await;
                    return Ok(PhanHoiChat::Sse(ra.gom));
                }
                Err(e) => {
                    tracing::warn!(ma = e.ma, ma_loi = e.code, thong_diep = %e.thong_diep, "gemini-web: lỗi từ lượt gọi Gemini");
                        self.danh_dau_loi(tk.idx, &tk.che_psid, e.loai, e.thu_lai_sau_giay, tuy_chon.viec());
                    if e.loai == LoaiLoiGemini::BiChanTruyCap {
                        cac_tk_bi_403.push((tk.idx, tk.che_psid.clone()));
                    } else if e.loai == LoaiLoiGemini::HanMuc {
                        let giay = e.thu_lai_sau_giay.unwrap_or(1_u64);
                        retry_after_max = Some(retry_after_max.map_or(giay, |cu| cu.max(giay)));
                    }
                    if da_ra_du_lieu {
                        // Lỗi giữa luồng: sự kiện lỗi rồi đóng, KHÔNG `[DONE]` (như chuyen_tiep_openai::luong_sse) — khách phân biệt
                        // được câu trả lời dở với câu trả lời đủ.
                        ra.phat(chunk_loi(&e.thong_diep)).await;
                        return Ok(PhanHoiChat::Sse(ra.gom));
                    }
                    if matches!(
                        e.loai,
                        LoaiLoiGemini::BotGuardChuaCauHinh | LoaiLoiGemini::BotGuardLoi
                    ) {
                        return Err(e.into());
                    }
                    loi_cuoi = Some(e);
                }
            }
        }

        if !cac_tk_bi_403.is_empty() {
            if self.co_tk_khac_chay_duoc_gan_day(&cac_tk_bi_403, Duration::from_secs(60_u64)) {
                self.danh_dau_403_chua_xac_thuc(&cac_tk_bi_403);
            } else {
                tracing::warn!(
                    "gemini-web: mọi tài khoản đều gặp HTTP 403 cùng lúc, nghi chặn IP/vùng — KHÔNG đánh dấu hết hạn cookie"
                );
            }
        }
        self.kiem_tat_ca_tam_dung()?;
        Err(Self::chuyen_loi_het_tai_khoan(loi_cuoi, retry_after_max))
    }
}

impl GeminiWebLoi {
    /// Vẽ hoặc sửa một ảnh. Lỗi trước khi vẽ thì sang tài khoản kế.
    async fn ve_mot(&self, yc: &YeuCau) -> Result<Vec<Vec<u8>>, LoiApi> {
        self.kiem_tat_ca_tam_dung()?;
        if self.tai_khoan.lock().unwrap_or_else(|e| e.into_inner()).is_empty() {
            return Err(LoiApi::new(401, "Chưa có tài khoản Gemini nào đăng nhập.", Some("authentication_error"), Some("can_dang_nhap")));
        }
        let (http, goc) = self.tao_http_client_an_toan().await?;
        let ten_model = self.giai_ten_model(None).await?;
        let mut prompt = yc.prompt.clone();
        if let Some((r, c)) = yc.kich {
            let _ = write!(prompt, "\n\nTỉ lệ khung hình {}.", ti_le_gan(r, c));
        }
        if yc.mat_na.is_some() {
            prompt.push_str("\n\nẢnh cuối là mặt nạ: chỉ sửa vùng trong suốt của nó, giữ nguyên phần còn lại.");
        }
        let tep = yc.anh.iter().chain(&yc.mat_na).enumerate().map(|(i, a)| TepVao {
            ten: format!("anh-{}.{}", i + 1, a.kieu.trim_start_matches("image/")),
            kieu: a.kieu,
            du_lieu: a.du_lieu.clone(),
        });
        let tuy_chon = TuyChonChat { temporary: self.chat_tam_mac_dinh, tep: tep.collect(), cong_cu: CongCu::Ve, chi_ban_cuoi: true, ..Default::default() };
        let (mut loi_cuoi, mut cho) = (None, None);
        for tk in self.thu_tu_tai_khoan(VIEC_VE) {
            if self.dang_tam_dung(tk.email.as_deref()) {
                continue;
            }
            let (tx, mut rx) = mpsc::channel::<String>(64);
            let gom = async {
                let mut chu = String::new();
                while let Some(d) = rx.recv().await {
                    chu.push_str(&d);
                }
                chu
            };
            let (kq, chu) = tokio::join!(self.chay_mot_luot_tk(&http, &goc, &tk, &prompt, &ten_model, &tuy_chon, tx), gom);
            match kq {
                Ok(ds) if ds.is_empty() => {
                    let noi: String = chu.trim().chars().take(300).collect();
                    let tin = if noi.is_empty() { "Gemini không vẽ ảnh nào.".to_string() } else { format!("Gemini không vẽ: {noi}") };
                    return Err(LoiApi::new(502, tin, Some("api_error"), Some("no_image")));
                }
                Ok(ds) => {
                    let mut loi = None;
                    let anh: Vec<_> = ds.into_iter().filter_map(|a| a.map_err(|e| loi = Some(e)).ok()).collect();
                    return match loi {
                        Some(e) if anh.is_empty() => Err(e.into()),
                        _ => Ok(anh),
                    };
                }
                Err(e) => {
                    tracing::warn!(ma = e.ma, ma_loi = e.code, thong_diep = %e.thong_diep, "gemini-web: chưa vẽ được bằng tài khoản này");
                    self.danh_dau_loi(tk.idx, &tk.che_psid, e.loai, e.thu_lai_sau_giay, VIEC_VE);
                    if matches!(e.loai, LoaiLoiGemini::BotGuardChuaCauHinh | LoaiLoiGemini::BotGuardLoi) {
                        return Err(e.into());
                    }
                    cho = cho.max(e.thu_lai_sau_giay);
                    loi_cuoi = Some(e);
                }
            }
        }
        self.kiem_tat_ca_tam_dung()?;
        Err(Self::chuyen_loi_het_tai_khoan(loi_cuoi, cho))
    }

    /// Tạo một video bằng công cụ «Tạo video» của trang Gemini; trả trọn tệp cho `/v1/videos`.
    /// Đã có địa chỉ video mà tải hỏng thì báo lỗi luôn, không tốn thêm lượt của tài khoản khác. Gemini chỉ trả chữ (khối video
    /// không có địa chỉ nào, ví dụ tài khoản không có gói được tạo video) là thuộc tính của tài khoản đó: thử tài khoản kế, không
    /// đánh dấu ai; mọi tài khoản đều vậy thì trả nguyên văn câu trả lời cuối.
    async fn tao_video(&self, than: &Value) -> Result<PhanHoiTho, LoiApi> {
        if self.duong_truyen != "moi" {
            return Err(LoiApi::new(501, "Đường truyền Gemini đang chọn không tạo được video; hãy đổi sang đường truyền mới.", Some("api_error"), Some("capability_not_supported")));
        }
        let yc = crate::tao_video::YeuCauVideo::tu(than)?;
        self.kiem_tat_ca_tam_dung()?;
        if self.tai_khoan.lock().unwrap_or_else(|e| e.into_inner()).is_empty() {
            return Err(LoiApi::new(401, "Chưa có tài khoản Gemini nào đăng nhập.", Some("authentication_error"), Some("can_dang_nhap")));
        }
        let (http, goc) = self.tao_http_client_an_toan().await?;
        let ten_model = self.giai_ten_model(None).await?;
        let tep = yc.anh.iter().map(|a| TepVao { ten: format!("anh-dau.{}", a.kieu.trim_start_matches("image/")), kieu: a.kieu, du_lieu: a.du_lieu.clone() });
        let cong_cu = CongCu::Video { doc: yc.ti_le.is_some_and(|r| r < 1.0) };
        let tuy_chon = TuyChonChat { temporary: self.chat_tam_mac_dinh, tep: tep.collect(), cong_cu, chi_ban_cuoi: true, ..Default::default() };
        let (mut loi_cuoi, mut cho, mut chi_chu) = (None, None, None::<String>);
        for tk in self.thu_tu_tai_khoan(VIEC_VIDEO) {
            if self.dang_tam_dung(tk.email.as_deref()) {
                continue;
            }
            let (tx, mut rx) = mpsc::channel::<String>(64);
            let gom = async {
                let mut chu = String::new();
                while let Some(d) = rx.recv().await {
                    chu.push_str(&d);
                }
                chu
            };
            let (kq, chu) = tokio::join!(self.chay_mot_luot_tk(&http, &goc, &tk, &yc.prompt, &ten_model, &tuy_chon, tx), gom);
            match kq {
                Ok(ds) => match ds.into_iter().next() {
                    Some(Ok(than)) => {
                        let kieu = tep::kieu_video(&than).unwrap_or("video/mp4").to_string();
                        return Ok(PhanHoiTho { ma: 200, kieu, than, retry_after: None });
                    }
                    Some(Err(e)) => return Err(e.into()),
                    None => chi_chu = Some(chu.trim().chars().take(300).collect()),
                },
                Err(e) => {
                    tracing::warn!(ma = e.ma, ma_loi = e.code, thong_diep = %e.thong_diep, "gemini-web: chưa tạo được video bằng tài khoản này");
                    self.danh_dau_loi(tk.idx, &tk.che_psid, e.loai, e.thu_lai_sau_giay, VIEC_VIDEO);
                    if matches!(e.loai, LoaiLoiGemini::BotGuardChuaCauHinh | LoaiLoiGemini::BotGuardLoi) {
                        return Err(e.into());
                    }
                    cho = cho.max(e.thu_lai_sau_giay);
                    loi_cuoi = Some(e);
                }
            }
        }
        self.kiem_tat_ca_tam_dung()?;
        if let Some(noi) = chi_chu {
            let tin = if noi.is_empty() { "Gemini không tạo video nào.".to_string() } else { format!("Gemini không tạo video: {noi}") };
            return Err(LoiApi::new(502, tin, Some("api_error"), Some("video_not_available")));
        }
        Err(Self::chuyen_loi_het_tai_khoan(loi_cuoi, cho))
    }

    /// Tạo nhạc: đầu vào JSON chỉ có `prompt`, đầu ra byte âm thanh thực. Lượt độc lập, tạm thời, chỉ chuỗi prompt.
    async fn tao_nhac(&self, than: &Value) -> Result<PhanHoiTho, LoiApi> {
        let prompt = match than.as_object() {
            Some(o) if o.len() == 1 => o.get("prompt").and_then(Value::as_str).map(str::trim).filter(|p| !p.is_empty()),
            _ => None,
        }.ok_or_else(|| LoiApi::new(400, "Đầu vào tạo nhạc phải là JSON chỉ có «prompt» kiểu chuỗi không rỗng.", Some("invalid_request_error"), Some("invalid_prompt")))?;
        if self.duong_truyen != "moi" {
            return Err(LoiApi::new(501, "Đường truyền Gemini đang chọn không tạo được nhạc; hãy đổi sang đường truyền mới.", Some("api_error"), Some("capability_not_supported")));
        }
        self.kiem_tat_ca_tam_dung()?;
        if self.tai_khoan.lock().unwrap_or_else(|e| e.into_inner()).is_empty() {
            return Err(LoiApi::new(401, "Chưa có tài khoản Gemini nào đăng nhập.", Some("authentication_error"), Some("can_dang_nhap")));
        }
        let (http, goc) = self.tao_http_client_an_toan().await?;
        let ten_model = self.giai_ten_model(None).await?;
        let tuy_chon = TuyChonChat { temporary: true, cong_cu: CongCu::Nhac, chi_ban_cuoi: true, ..Default::default() };
        let (mut loi_cuoi, mut cho, mut chi_chu, mut rong) = (None, None, None::<String>, false);
        for tk in self.thu_tu_tai_khoan(VIEC_NHAC) {
            if self.dang_tam_dung(tk.email.as_deref()) {
                continue;
            }
            let (tx, mut rx) = mpsc::channel::<String>(64);
            let gom = async {
                let mut chu = String::new();
                while let Some(d) = rx.recv().await {
                    chu.push_str(&d);
                }
                chu
            };
            let (kq, chu) = tokio::join!(self.chay_mot_luot_tk(&http, &goc, &tk, prompt, &ten_model, &tuy_chon, tx), gom);
            match kq {
                Ok(ds) => match ds.into_iter().next() {
                    Some(Ok(than)) if tep::kieu_nhac(&than).is_some() => {
                        let kieu = tep::kieu_nhac(&than).unwrap_or("audio/mpeg").to_string();
                        return Ok(PhanHoiTho { ma: 200, kieu, than, retry_after: None });
                    }
                    // Đã tải được byte nhưng không phải âm thanh: lỗi tệp, không phải chỉ trả chữ.
                    Some(Ok(_)) => {
                        return Err(LoiApi::new(502, "Gemini không trả âm thanh hợp lệ.", Some("api_error"), Some("no_music")));
                    }
                    // Đã có địa chỉ nhạc mà tải hỏng: báo lỗi luôn như video, không tốn lượt tài khoản kế.
                    Some(Err(e)) => return Err(e.into()),
                    None if !chu.trim().is_empty() => chi_chu = Some(chu.trim().chars().take(300).collect()),
                    None => rong = true,
                },
                Err(e) => {
                    tracing::warn!(ma = e.ma, ma_loi = e.code, thong_diep = %e.thong_diep, "gemini-web: chưa tạo được nhạc bằng tài khoản này");
                    self.danh_dau_loi(tk.idx, &tk.che_psid, e.loai, e.thu_lai_sau_giay, VIEC_NHAC);
                    if matches!(e.loai, LoaiLoiGemini::BotGuardChuaCauHinh | LoaiLoiGemini::BotGuardLoi) {
                        return Err(e.into());
                    }
                    cho = cho.max(e.thu_lai_sau_giay);
                    loi_cuoi = Some(e);
                }
            }
        }
        self.kiem_tat_ca_tam_dung()?;
        // Có tài khoản chỉ trả chữ thì như tao_video: music_not_available, kể cả tài khoản khác bị 429.
        // Kết quả trống không phải chữ; chỉ khi toàn lỗi lượt mới qua chuyen_loi_het_tai_khoan.
        if chi_chu.is_some() {
            return Err(LoiApi::new(502, "Gemini không tạo được nhạc.", Some("api_error"), Some("music_not_available")));
        }
        if rong {
            return Err(LoiApi::new(502, "Gemini không trả nhạc hay chữ nào.", Some("api_error"), Some("no_music")));
        }
        Err(Self::chuyen_loi_het_tai_khoan(loi_cuoi, cho))
    }

    async fn ve(&self, yc: YeuCau) -> Result<PhanHoiTho, LoiApi> {
        if self.duong_truyen != "moi" {
            return Err(LoiApi::new(501, "Đường truyền Gemini đang chọn không vẽ được ảnh; hãy đổi sang đường truyền mới.", Some("api_error"), Some("capability_not_supported")));
        }
        let so = usize::try_from(yc.so).unwrap_or(1);
        let mut anh = Vec::new();
        while anh.len() < so {
            match self.ve_mot(&yc).await {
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
}

#[cfg(test)]
#[tokio::test]
async fn khong_gui_lai_luot_ve_khi_sua_json() {
    let cau_hinh = CauHinh::tu_tra_cuu(|_| None);
    let nha_cung_cap = GeminiWebProvider::khoi_tao_tu_kho(&cau_hinh, Ok(None));
    let loi = &nha_cung_cap.loi;
    let tk = tao_tai_khoan_tu_chuoi("__Secure-1PSID=phien-gia; SID=gia", false).expect("tài khoản giả");
    loi.tai_khoan.lock().expect("khoá").push(tk);
    let ds = loi.thu_tu_tai_khoan(VIEC_CHAT);
    let tuy_chon = TuyChonChat {
        temporary: false,
        thinking_level: None,
        tep: Vec::new(),
        cong_cu: CongCu::Khong,
        chi_ban_cuoi: false,
    };
    let http = reqwest::Client::new();
    let anh = tep::anh_markdown(b"anh-gia");
    for rf in [
        serde_json::json!({"type": "json_object"}),
        serde_json::json!({"type": "json_schema", "json_schema": {"schema": {"type": "object"}}}),
    ] {
        let kq = loi.xu_ly_response_format(
            &http, "", &ds[0], "Vẽ hình tròn", "model-gia", &tuy_chon, &anh, rf.as_object(), true,
        ).await;
        assert!(matches!(kq, Err(Ok(e)) if e.code.as_deref() == Some("structured_output_failed")));
        let kq = loi.xu_ly_response_format(
            &http, "", &ds[0], "Vẽ hình tròn", "model-gia", &tuy_chon, r#"{"ok":true}"#, rf.as_object(), true,
        ).await;
        assert!(matches!(kq, Ok(Some(chu)) if chu == r#"{"ok":true}"#));
        let chu = r#"Các lựa chọn: ["đỏ","xanh"]. Kết quả: {"mau":"đỏ"}"#;
        let kq = loi.xu_ly_response_format(
            &http, "", &ds[0], "Chọn màu", "model-gia", &tuy_chon, chu, rf.as_object(), true,
        ).await;
        assert!(matches!(kq, Ok(Some(chu)) if chu == r#"{"mau":"đỏ"}"#));
        let chu = r#"Tham khảo [1]. Dữ liệu: {"ok":true}"#;
        let kq = loi.xu_ly_response_format(
            &http, "", &ds[0], "Trả dữ liệu", "model-gia", &tuy_chon, chu, rf.as_object(), false,
        ).await;
        assert!(matches!(kq, Ok(Some(chu)) if chu == r#"{"ok":true}"#));
    }
}

#[cfg(test)]
#[tokio::test]
async fn ngat_sse_huy_luot_sua_json_dang_cho_gemini() {
    let cau_hinh = CauHinh::tu_tra_cuu(|_| None);
    let nha_cung_cap = GeminiWebProvider::khoi_tao_tu_kho(&cau_hinh, Ok(None));
    let loi = &nha_cung_cap.loi;
    let _khoa = loi.khoa_hoi_model.lock().await;
    let tk = tao_tai_khoan_tu_chuoi("__Secure-1PSID=phien-gia; SID=gia", false).expect("tài khoản giả");
    loi.tai_khoan.lock().expect("khoá").push(tk);
    let ds = loi.thu_tu_tai_khoan(VIEC_CHAT);
    let nghe = tokio::net::TcpListener::bind("localhost:0").await.expect("mở máy giả");
    let goc = format!("http://{}", nghe.local_addr().expect("địa chỉ"));
    let http = reqwest::Client::builder().no_proxy().build().expect("máy khách");
    let rf = serde_json::json!({"type": "json_object"});
    let tuy_chon = TuyChonChat { chi_ban_cuoi: true, ..Default::default() };
    let (tx, rx) = mpsc::channel(1);
    let sua = loi.xu_ly_response_format(
        &http, &goc, &ds[0], "Trả JSON", "model-gia", &tuy_chon, "sai định dạng", rf.as_object(), false,
    );
    let luot = GeminiWebLoi::cho_luot_json(&tx, sua);
    tokio::pin!(luot);
    let (_noi, _) = tokio::select! {
        kq = nghe.accept() => kq.expect("Gemini nhận lượt sửa"),
        _ = &mut luot => panic!("lượt sửa kết thúc trước khi gửi"),
        () = tokio::time::sleep(Duration::from_secs(3)) => panic!("không gửi lượt sửa"),
    };
    drop(rx);
    let kq = tokio::time::timeout(Duration::from_secs(1), luot).await.expect("phải huỷ ngay");
    assert!(kq.is_none());
}

/// Tỉ lệ gần nhất trong các tỉ lệ Gemini vẽ được.
fn ti_le_gan(r: u32, c: u32) -> &'static str {
    let can = f64::from(r) / f64::from(c);
    let lech = |x: &(&str, f64)| (x.1.ln() - can.ln()).abs();
    let ds = [("1:1", 1.0), ("9:16", 9.0 / 16.0), ("3:4", 0.75), ("4:3", 4.0 / 3.0), ("16:9", 16.0 / 9.0)];
    ds.into_iter().min_by(|a, b| lech(a).total_cmp(&lech(b))).map_or("1:1", |x| x.0)
}

fn cua_email<'a>(ds: &'a [TaiKhoanGemini], email: &str) -> Option<&'a TaiKhoanGemini> {
    ds.iter().find(|tk| tk.phien.as_ref().is_some_and(|p| p.email.eq_ignore_ascii_case(email.trim())))
}

impl NhaCungCapChat for GeminiWebProvider {
    fn dat_tam_dung(&self, email: &BTreeSet<String>) {
        let co_bat_lai = {
            let mut cu = self.loi.tam_dung.lock().unwrap_or_else(|e| e.into_inner());
            if *cu == *email {
                return;
            }
            let co_bat_lai = cu.iter().any(|e| !email.contains(e));
            cu.clone_from(email);
            co_bat_lai
        };
        self.loi.thong_bao_xoay.notify_one();
        if co_bat_lai {
            self.loi.thong_bao_model.notify_one();
        }
    }

    fn id(&self) -> &str {
        TIEN_TO
    }

    fn ten(&self) -> &str {
        "Gemini Web (gemini.google.com, cookie)"
    }

    fn tien_to(&self) -> &str {
        TIEN_TO
    }

    fn nhan_pdf(&self) -> bool {
        true
    }

    fn tim_web(&self) -> bool {
        true
    }

    fn cung_cap(&self) -> Vec<String> {
        ["chat", "anh", "anh_sua", crate::tao_video::VIDEO, "nhac"].map(str::to_string).to_vec()
    }

    fn danh_sach_models(&self) -> Vec<ThongTinModel> {
        let mut ds = models_cong_bo(&self.loi.tai_khoan.lock().unwrap_or_else(|e| e.into_inner()));
        if !ds.is_empty() && self.loi.duong_truyen == "moi" {
            let kha_nang = vec!["anh".to_string(), "anh_sua".to_string()];
            ds.push(ThongTinModel { id: MODEL_ANH.to_string(), nhan: Some("Vẽ và sửa ảnh".to_string()), kha_nang, muc: vec![] });
            ds.push(ThongTinModel { id: MODEL_VIDEO.to_string(), nhan: Some("Tạo video".to_string()), kha_nang: vec![crate::tao_video::VIDEO.to_string()], muc: vec![] });
        }
        ds
    }

    fn goi_kha_nang<'a>(&'a self, kha_nang: &'a str, than: &'a Value) -> BoxFutureTho<'a> {
        Box::pin(async move {
            if kha_nang == crate::tao_video::VIDEO {
                return self.loi.tao_video(than).await;
            }
            if kha_nang == "nhac" {
                return self.loi.tao_nhac(than).await;
            }
            self.loi.ve(yeu_cau::tu_json(than, TIEN_TO, TIEN_TO)?).await
        })
    }

    fn goi_kha_nang_tep<'a>(&'a self, _kha_nang: &'a str, yc: &'a YeuCauTep) -> BoxFutureTho<'a> {
        Box::pin(async move { self.loi.ve(yeu_cau::tu_tep(yc, TIEN_TO, TIEN_TO)?).await })
    }

    fn chat<'a>(&'a self, than: &'a Value, stream: bool) -> BoxFutureChat<'a> {
        Box::pin(self.loi.thuc_hien_chat(than, stream, None))
    }

    fn chat_luong<'a>(&'a self, than: &'a Value) -> BoxFutureLuong<'a> {
        Box::pin(async move {
            let (tx, mut rx) = mpsc::channel::<Vec<u8>>(64_usize);
            let (loi, than) = (Arc::clone(&self.loi), than.clone());
            let viec = tokio::spawn(crate::luong_dung::mang_theo(async move { loi.thuc_hien_chat(&than, true, Some(tx)).await }));
            // Chưa có chữ nào thì lỗi vẫn trả bằng mã HTTP để combo đổi được sang nguồn khác.
            let Some(dau) = rx.recv().await else {
                return match viec.await {
                    Ok(kq) => kq.map(KetQuaLuong::Dem),
                    Err(_) => Err(LoiApi::new(500_u16, "Lượt hỏi Gemini dừng bất ngờ.", Some("server_error"), Some("internal_error"))),
                };
            };
            Ok(KetQuaLuong::Luong(Box::pin(futures_util::stream::unfold((Some(dau), rx), |(dau, mut rx)| async move {
                let k = match dau {
                    Some(k) => k,
                    None => rx.recv().await?,
                };
                Some((Ok(k.into()), (None, rx)))
            }))))
        })
    }

    fn dang_dung(&self) -> bool {
        self.da_khai || !self.loi.tai_khoan.lock().unwrap_or_else(|e| e.into_inner()).is_empty()
    }

    fn nap_phien(&self, phien: &Map<String, Value>) {
        let mut ds = self.loi.tai_khoan.lock().unwrap_or_else(|e| e.into_inner());
        ds.retain(|tk| tk.phien.as_ref().is_none_or(|p| phien.contains_key(&p.email)));
        for (email, chuoi) in phien {
            let cua_email = |tk: &TaiKhoanGemini| tk.phien.as_ref().is_some_and(|p| p.email == *email);
            let Some(chuoi) = chuoi.as_str() else {
                ds.retain(|tk| !cua_email(tk));
                tracing::warn!("gemini-web: không nạp được phiên, dữ liệu cookie không hợp lệ");
                continue;
            };
            // Đĩa vẫn là bản tài khoản đang giữ, hoặc bản do chính nó đưa đi lưu: giữ nguyên trạng thái đang chạy.
            if let Some(p) = ds.iter_mut().find(|tk| cua_email(tk)).and_then(|tk| tk.phien.as_mut())
                && (p.tren_dia == chuoi || p.dang_ghi.as_deref() == Some(chuoi))
            {
                p.tren_dia = chuoi.to_string();
                continue;
            }
            let Some(mut moi) = tao_tai_khoan_tu_chuoi(chuoi, self.loi.bat_buoc_cookie_day_du) else {
                ds.retain(|tk| !cua_email(tk));
                tracing::warn!("gemini-web: không nạp được phiên, cookie chưa đủ");
                continue;
            };
            moi.phien = Some(PhienLuu { email: email.clone(), tren_dia: chuoi.to_string(), dang_ghi: None });
            let vi_tri = ds.iter().position(|tk| cua_email(tk) || tk.id_mo == moi.id_mo).unwrap_or(ds.len());
            // Cùng tài khoản, chỉ đổi phiên: giữ danh sách model cũ cho tới khi hỏi lại xong.
            if let Some(cu) = ds.get(vi_tri).filter(|tk| cua_email(tk)) {
                moi.models_kha_dung = cu.models_kha_dung.clone();
                moi.han_muc = cu.han_muc.clone();
            }
            ds.retain(|tk| !cua_email(tk) && tk.id_mo != moi.id_mo);
            let vi_tri = vi_tri.min(ds.len());
            ds.insert(vi_tri, moi);
        }
        drop(ds);
        self.loi.thong_bao_xoay.notify_waiters();
        self.loi.thong_bao_model.notify_one();
    }

    /// Quản trị trỏ sang tệp cookie riêng thì cookie nằm ở tệp đó, không nhận dán tay.
    fn truong_cookie(&self) -> Option<&'static str> {
        self.loi.cookies_file.is_none().then_some("cookies")
    }

    fn kiem_cookie<'a>(&'a self, cookie: &'a str) -> crate::module_rust::BoxFuture<'a, Result<(), String>> {
        Box::pin(async move {
            let Some(tk) = tao_tai_khoan_tu_chuoi(cookie, self.loi.bat_buoc_cookie_day_du) else {
                return Err("Cookie Gemini chưa đủ: chép cả dòng Cookie của một yêu cầu tới gemini.google.com đã đăng nhập.".into());
            };
            let (http, goc) = self.loi.tao_http_client_an_toan().await.map_err(|e| e.thong_diep)?;
            let mut ck = tk.cookies;
            let hoi = async {
                let (snl, _) = init_cu_voi_cookies(&http, &goc, &mut ck, self.loi.timeout_dur).await?;
                lay_trang_thai_nguoi_dung(&http, &goc, &mut ck, &snl, self.loi.timeout_dur).await
            };
            match hoi.await {
                Ok(us) if us.trang_thai.la_san_sang() => Ok(()),
                Ok(us) => Err(GeminiWebLoi::loi_tu_trang_thai_khong_san_sang(us.trang_thai).thong_diep),
                Err(e) if e.ma == 401 => Err("Gemini không nhận cookie này. Đăng nhập lại gemini.google.com rồi lấy cookie mới.".into()),
                Err(e) => Err(e.thong_diep),
            }
        })
    }

    fn nap_cookie(&self, ds: &[String]) {
        let moi: Vec<_> = ds.iter().filter_map(|c| tao_tai_khoan_tu_chuoi(c, self.loi.bat_buoc_cookie_day_du)).collect();
        let mut tk = self.loi.tai_khoan.lock().unwrap_or_else(|e| e.into_inner());
        tk.retain(|t| t.phien.is_some() || moi.iter().any(|m| m.id_mo == t.id_mo));
        for m in moi {
            match tk.iter_mut().find(|t| t.id_mo == m.id_mo) {
                // Đang chạy tốt thì cookie trong bộ nhớ mới hơn bản đã lưu.
                Some(t) if t.phien.is_none() && !(t.khoe && t.trang_thai.la_san_sang()) => *t = m,
                Some(_) => {}
                None => tk.push(m),
            }
        }
        drop(tk);
        self.loi.thong_bao_xoay.notify_waiters();
        self.loi.thong_bao_model.notify_one();
    }

    /// Theo đúng thứ tự `thu_tu_tai_khoan` chọn khi chat: tài khoản khoẻ đứng trước thì được hỏi trước.
    fn vai_tro(&self, email: &str) -> Option<&'static str> {
        use crate::be_tai_khoan::VaiTro;
        let tam_dung = self.loi.tam_dung.lock().unwrap_or_else(|e| e.into_inner()).clone();
        let ds = self.loi.tai_khoan.lock().unwrap_or_else(|e| e.into_inner());
        let bay_gio = Instant::now();
        let dung_duoc = |tk: &&TaiKhoanGemini| {
            !tk.phien.as_ref().is_some_and(|p| tam_dung.contains(&p.email.to_lowercase()))
                && tk.trang_thai.la_san_sang()
                && (tk.khoe || tk.nghi_den.is_some_and(|han| bay_gio >= han))
        };
        let vt = ds.iter().position(|tk| tk.phien.as_ref().is_some_and(|p| p.email.eq_ignore_ascii_case(email.trim())))?;
        let vai = match ds[..vt].iter().filter(dung_duoc).count() {
            _ if !dung_duoc(&&ds[vt]) => VaiTro::Loi,
            0 => VaiTro::DangDung,
            1 => VaiTro::DuPhong,
            2 => VaiTro::Cho,
            _ => VaiTro::DuTru,
        };
        Some(vai.ma())
    }

    fn goi_tai_khoan(&self, email: &str) -> Option<String> {
        let ds = self.loi.tai_khoan.lock().unwrap_or_else(|e| e.into_inner());
        Some(cua_email(&ds, email)?.han_muc.as_ref()?.0.goi?.to_owned())
    }

    fn cac_muc(&self, email: &str) -> Vec<Value> {
        let ds = self.loi.tai_khoan.lock().unwrap_or_else(|e| e.into_inner());
        let Some((hm, luc)) = cua_email(&ds, email).and_then(|tk| tk.han_muc.as_ref()) else { return Vec::new() };
        hm.cua_so
            .iter()
            .map(|c| {
                let nhan = match c.loai {
                    1 => "5 giờ".to_owned(),
                    2 => "7 ngày".to_owned(),
                    n => format!("Loại {n}"),
                };
                serde_json::json!({"ten": format!("web_{}", c.loai), "nhan": nhan, "da_dung_pct": (c.da_dung * 100.0).round().clamp(0.0, 100.0),
                    "het": c.da_dung >= 1.0, "reset_luc": c.hoi_luc, "luc_do": luc})
            })
            .collect()
    }

    fn do_lai<'a>(&'a self, email: &'a str) -> Option<crate::nha_cung_cap::BoxFutureNhan<'a>> {
        let (so, cookies) = {
            let ds = self.loi.tai_khoan.lock().unwrap_or_else(|e| e.into_inner());
            let tk = cua_email(&ds, email).filter(|tk| tk.trang_thai.la_san_sang())?;
            (tk.so, tk.cookies.clone())
        };
        Some(Box::pin(async move { self.loi.do_han_muc(so, cookies).await.map_err(|e| e.thong_diep) }))
    }

    fn nghi(&self, email: &str) -> Vec<NghiViec> {
        let ds = self.loi.tai_khoan.lock().unwrap_or_else(|e| e.into_inner());
        let Some(tk) = cua_email(&ds, email) else { return Vec::new() };
        if !tk.trang_thai.la_san_sang() {
            return vec![NghiViec { viec: String::new(), ly_do: tk.trang_thai.mo_ta(), hoi_luc: None }];
        }
        let bay_gio = Instant::now();
        let unix = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
        let hoi = |den: Instant| den.checked_duration_since(bay_gio).map(|con| unix.saturating_add(con.as_secs()));
        if !tk.khoe
            && let Some(luc) = tk.nghi_den.and_then(hoi)
        {
            return vec![NghiViec { viec: String::new(), ly_do: tk.ly_do_nghi.thong_diep(), hoi_luc: Some(luc) }];
        }
        tk.nghi_rieng
            .iter()
            .filter_map(|(viec, den)| {
                let viec = if *viec == VIEC_VE { "anh" } else { viec };
                Some(NghiViec { viec: viec.to_owned(), ly_do: LyDo::HetHanMuc.thong_diep(), hoi_luc: Some(hoi(*den)?) })
            })
            .collect()
    }

    fn phien_hong(&self) -> Vec<String> {
        let ds = self.loi.tai_khoan.lock().unwrap_or_else(|e| e.into_inner());
        ds.iter()
            .filter(|tk| tk.trang_thai == TrangThaiTaiKhoan::ChuaXacThuc)
            .filter_map(|tk| Some(tk.phien.as_ref()?.email.clone()))
            .collect()
    }

    fn phien_doi(&self) -> Map<String, Value> {
        let mut ds = self.loi.tai_khoan.lock().unwrap_or_else(|e| e.into_inner());
        let mut ra = Map::new();
        for tk in ds.iter_mut().filter(|tk| tk.trang_thai.la_san_sang()) {
            let chuoi = chuoi_cookie(&tk.cookies);
            if let Some(p) = tk.phien.as_mut().filter(|p| p.tren_dia != chuoi) {
                p.dang_ghi = Some(chuoi.clone());
                ra.insert(p.email.clone(), Value::String(chuoi));
            }
        }
        ra
    }
}

#[cfg(test)]
mod thu_nap_phien {
    use super::*;
    use serde_json::json;

    fn nha_cung_cap() -> GeminiWebProvider {
        let mut ch = CauHinh::tu_tra_cuu(|_| None);
        ch.gemini_bat_buoc_cookie_day_du = false;
        GeminiWebProvider::khoi_tao_tu_kho(&ch, Ok(None))
    }

    #[test]
    fn tep_cookie_ngoai_van_doc_tuy_chon_anh() {
        let mut ch = CauHinh::tu_tra_cuu(|_| None);
        let tep = std::env::temp_dir().join(format!("gemini-{}.json", tao_uuid_v4_hoa()));
        std::fs::write(&tep, "[]").expect("ghi tệp cookie giả");
        ch.gemini_cookies_file = Some(tep.clone());
        let ncc = GeminiWebProvider::khoi_tao_tu_kho(&ch, Ok(Some(json!({
            "xoa_dau_anh": false,
            "cookies": ["__Secure-1PSID=gia-trong-kho; phu=gia"]
        }))));
        std::fs::remove_file(tep).expect("xoá tệp giả");
        assert!(!ncc.loi.xoa_dau_anh);
        assert!(ncc.trang_thai_cac_tai_khoan().is_empty());
    }

    #[test]
    fn phien_moi_hong_khong_dung_lai_cookie_cu() {
        let ncc = nha_cung_cap();
        let mut phien = Map::new();
        phien.insert("tk-gia".into(), json!("__Secure-1PSID=gia-cu; phu=gia"));
        phien.insert("tk-khac".into(), json!("__Secure-1PSID=gia-khac; phu=gia"));
        ncc.nap_phien(&phien);
        assert_eq!(ncc.loi.thu_tu_tai_khoan(VIEC_CHAT).len(), 2);
        phien.insert("tk-gia".into(), json!("phu=gia-moi"));
        ncc.nap_phien(&phien);
        let ds = ncc.loi.thu_tu_tai_khoan(VIEC_CHAT);
        assert_eq!(ds.len(), 1);
        assert_eq!(ds[0].email.as_deref(), Some("tk-khac"));
        assert!(ncc.vai_tro("tk-gia").is_none());
    }

    #[test]
    fn vai_tro_bo_qua_tai_khoan_tam_dung() {
        use crate::be_tai_khoan::VaiTro;
        let ncc = nha_cung_cap();
        let mut phien = Map::new();
        phien.insert("tk-a".into(), json!("__Secure-1PSID=gia-a; phu=gia"));
        phien.insert("tk-b".into(), json!("__Secure-1PSID=gia-b; phu=gia"));
        ncc.nap_phien(&phien);
        assert_eq!(ncc.vai_tro("tk-b"), Some(VaiTro::DuPhong.ma()));
        ncc.dat_tam_dung(&BTreeSet::from(["tk-a".to_string()]));
        assert_eq!(ncc.loi.thu_tu_tai_khoan(VIEC_CHAT)[0].email.as_deref(), Some("tk-b"));
        assert_eq!(ncc.vai_tro("tk-b"), Some(VaiTro::DangDung.ma()));
        assert_ne!(ncc.vai_tro("tk-a"), Some(VaiTro::DangDung.ma()));
        ncc.dat_tam_dung(&BTreeSet::new());
        assert_eq!(ncc.vai_tro("tk-a"), Some(VaiTro::DangDung.ma()));
    }

    #[test]
    fn cap_nhat_phien_khong_xoa_nghi_va_status_hong_co_han_thu_lai() {
        let ncc = nha_cung_cap();
        ncc.nap_cookie(&["__Secure-1PSID=gia; phu=gia".to_string()]);
        let tk = ncc.loi.thu_tu_tai_khoan(VIEC_CHAT).remove(0);
        let han_nghi = Instant::now() + Duration::from_secs(600);
        {
            let mut ds = ncc.loi.tai_khoan.lock().expect("khoá");
            let tk_goc = theo_so(&mut ds, tk.idx).expect("tài khoản giả");
            tk_goc.khoe = false;
            tk_goc.nghi_den = Some(han_nghi);
            tk_goc.thanh_cong_cuoi = None;
        }
        // Hỏi model thành công không được xoá nghỉ hết hạn mức.
        ncc.loi.cap_nhat_phien(
            tk.idx,
            Some("snl-gia".to_string()),
            None,
            &tk.cookies,
            Some(tk.cookies.clone()),
            true,
            None,
        );
        {
            let ds = ncc.loi.tai_khoan.lock().expect("khoá");
            let tk_goc = ds.iter().find(|t| t.so == tk.idx).expect("tài khoản giả");
            assert_eq!(tk_goc.nghi_den, Some(han_nghi));
            assert!(!tk_goc.khoe);
            assert!(tk_goc.thanh_cong_cuoi.is_none());
        }
        // User status vẫn chưa xác thực: phải có hạn thử lại.
        ncc.loi.cap_nhat_ket_qua_user_status(
            tk.idx,
            &KetQuaTrangThaiNguoiDung {
                trang_thai: TrangThaiTaiKhoan::ChuaXacThuc,
                models: Vec::new(),
                capacity_mac_dinh: Default::default(),
                personal_context_disabled: Some(false),
            },
        );
        let ds = ncc.loi.tai_khoan.lock().expect("khoá");
        let tk_goc = ds.iter().find(|t| t.so == tk.idx).expect("tài khoản giả");
        assert_eq!(tk_goc.trang_thai, TrangThaiTaiKhoan::ChuaXacThuc);
        assert!(tk_goc.nghi_den.is_some_and(|han| han > Instant::now()));
    }

    #[test]
    fn user_status_moi_khoi_phuc_tai_khoan_tam_khong_kha_dung() {
        let ncc = nha_cung_cap();
        ncc.nap_cookie(&["__Secure-1PSID=gia; phu=gia".to_string()]);
        let tk = ncc.loi.thu_tu_tai_khoan(VIEC_CHAT).remove(0);
        let mut kq = KetQuaTrangThaiNguoiDung {
            trang_thai: TrangThaiTaiKhoan::TamKhongKhaDung,
            models: Vec::new(),
            capacity_mac_dinh: Default::default(),
            personal_context_disabled: Some(false),
        };
        // Lượt chat ghi trạng thái trong khi lượt hỏi model còn chờ.
        ncc.loi.cap_nhat_ket_qua_user_status(tk.idx, &kq);
        ncc.loi.danh_dau_loi(tk.idx, &tk.che_psid, LoaiLoiGemini::HanMuc, Some(600), VIEC_CHAT);
        let han_nghi = {
            let ds = ncc.loi.tai_khoan.lock().expect("khoá");
            assert_eq!(ds[0].trang_thai, TrangThaiTaiKhoan::TamKhongKhaDung);
            ds[0].nghi_den.expect("đang nghỉ hạn mức")
        };
        kq.trang_thai = TrangThaiTaiKhoan::SanSang;
        ncc.loi.cap_nhat_ket_qua_user_status(tk.idx, &kq);
        let ds = ncc.loi.tai_khoan.lock().expect("khoá");
        assert_eq!(ds[0].trang_thai, TrangThaiTaiKhoan::SanSang);
        assert_eq!(ds[0].nghi_den, Some(han_nghi));
        assert!(!ds[0].khoe);
        assert!(ds[0].thanh_cong_cuoi.is_none());
    }

    #[test]
    fn hoi_lai_model_sau_khi_het_nghi_xac_thuc() {
        let mut ch = CauHinh::tu_tra_cuu(|_| None);
        ch.gemini_bat_buoc_cookie_day_du = false;
        ch.gemini_base_url = Some("khong-phai-url".to_string());
        let ncc = GeminiWebProvider::khoi_tao_tu_kho(&ch, Ok(None));
        ncc.nap_cookie(&["__Secure-1PSID=gia; phu=gia".to_string()]);
        let tk = ncc.loi.thu_tu_tai_khoan(VIEC_CHAT).remove(0);
        ncc.loi.danh_dau_loi(tk.idx, &tk.che_psid, LoaiLoiGemini::XacThuc, None, VIEC_CHAT);
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().expect("runtime");
        rt.block_on(async {
            assert!(ncc.loi.hoi_model().await.is_none());
            ncc.loi.tai_khoan.lock().expect("khoá")[0].nghi_den = Some(Instant::now());
            // Đã thử kết nối lại nên gặp lỗi địa chỉ giả, không bỏ qua tài khoản.
            let loi = ncc.loi.hoi_model().await.expect("phải thử hỏi lại");
            assert!(loi.loai == LoaiLoiGemini::MayChu);
        });
    }
}

/// Tài khoản Gemini dùng chung cho mọi người gọi: chưa biết CHẮC «ngữ cảnh cá nhân» (Gemini đọc lại hội thoại cũ) đã tắt thì
/// mọi lượt đi bằng chat tạm, kẻo người này được trả lời theo hội thoại của người khác. Khách không tắt được điều này bằng
/// `temporary: false`; tài khoản đã tắt ngữ cảnh cá nhân thì theo yêu cầu/mặc định như cũ.
fn phai_chat_tam(tat_ngu_canh: Option<bool>) -> bool {
    tat_ngu_canh != Some(true)
}

#[cfg(test)]
mod tests {

    use super::*;

    /// Đường truyền: biến môi trường, rồi cấu hình đã lưu, sau cùng mới tới mặc định theo BotGuard.
    #[test]
    fn duong_truyen_mac_dinh_khong_de_len_lua_chon_da_luu() {
        for (bien, da_luu, botguard, mong) in [
            (None, None, false, "cu"),
            (None, None, true, "moi"),
            (None, Some("cu"), true, "cu"),
            (Some("moi"), Some("cu"), false, "moi"),
            (Some("cu"), Some("moi"), true, "cu"),
        ] {
            let goc = std::env::temp_dir().join(format!("w2a-dt-{:032x}", rand::random::<u128>()));
            std::fs::create_dir_all(goc.join("bi_mat")).expect("thư mục tạm");
            if let Some(d) = da_luu {
                std::fs::write(goc.join("bi_mat/gemini-web.json"), serde_json::json!({"duong_truyen": d}).to_string()).expect("ghi");
            }
            let ch = CauHinh::tu_tra_cuu(|k| match k {
                "WEB2API_DATA" => Some(goc.to_string_lossy().into_owned()),
                "W2A_GEMINI_DUONG_TRUYEN" => bien.map(str::to_string),
                "W2A_GEMINI_BOTGUARD_URL" => botguard.then(|| "http://dich-vu:9223".to_string()),
                _ => None,
            });
            let ncc = GeminiWebProvider::khoi_tao(&ch, &crate::crypto::BoGiaiMaW2a1);
            assert_eq!(ncc.loi.duong_truyen, mong, "{bien:?} {da_luu:?} {botguard}");
            let _ = std::fs::remove_dir_all(&goc);
        }
    }

    /// Máy chưa cài module, chưa khai cookie: nhà cung cấp ẩn nhưng vẫn nhận phiên đăng nhập tự động, và lượt đang chạy của
    /// phiên cũ không ghi được gì vào phiên mới.
    #[test]
    fn may_moi_nhan_phien_ngay_va_ket_qua_cu_khong_lan_sang_phien_moi() {
        let goc = std::env::temp_dir().join(format!("w2a-gm-{:032x}", rand::random::<u128>()));
        std::fs::create_dir_all(&goc).expect("thư mục tạm");
        let ch = CauHinh::tu_tra_cuu(|k| (k == "WEB2API_DATA").then(|| goc.to_string_lossy().into_owned()));
        let ncc = GeminiWebProvider::khoi_tao(&ch, &crate::crypto::BoGiaiMaW2a1);
        let nap = |v: Value| ncc.nap_phien(v.as_object().expect("map"));
        assert!(!ncc.dang_dung());
        nap(serde_json::json!({"a@x.vn": "SAPISID=s; __Secure-1PSID=a1", "b@x.vn": "SAPISID=s; __Secure-1PSID=b1"}));
        assert!(ncc.dang_dung() && ncc.phien_hong().is_empty() && ncc.phien_doi().is_empty());

        let a = ncc.loi.thu_tu_tai_khoan(VIEC_CHAT).into_iter().find(|t| t.cookies["__Secure-1PSID"] == "a1").expect("tài khoản a");
        ncc.loi.danh_dau_loi(a.idx, &a.che_psid, LoaiLoiGemini::XacThuc, None, VIEC_CHAT);
        assert_eq!(ncc.phien_hong(), ["a@x.vn"]);
        assert_eq!(["a@x.vn", "B@x.vn", "la@x.vn"].map(|e| ncc.vai_tro(e)), [Some("loi"), Some("dang_dung"), None]);
        nap(serde_json::json!({"a@x.vn": "SAPISID=s; __Secure-1PSID=a2", "b@x.vn": "SAPISID=s; __Secure-1PSID=b1"}));
        assert!(ncc.phien_hong().is_empty());
        let vai = ncc.loi.thu_tu_tai_khoan(VIEC_CHAT).iter().map(|t| if t.cookies["__Secure-1PSID"] == "a2" { "a@x.vn" } else { "b@x.vn" }).map(|e| ncc.vai_tro(e)).collect::<Vec<_>>();
        assert_eq!(vai, [Some("dang_dung"), Some("du_phong")]);
        // Lượt cũ của phiên a1 kết thúc muộn.
        ncc.loi.danh_dau_loi(a.idx, &a.che_psid, LoaiLoiGemini::XacThuc, None, VIEC_CHAT);
        ncc.loi.danh_dau_thanh_cong(a.idx, None, None, &a.cookies, Some(BTreeMap::from([("NID".into(), "cu".into())])), false, None);
        assert!(ncc.phien_hong().is_empty() && ncc.phien_doi().is_empty());

        // Cookie xoay vòng: đưa đi lưu, nạp lại đúng bản đó thì giữ nguyên tài khoản đang chạy.
        let b = ncc.loi.thu_tu_tai_khoan(VIEC_CHAT).into_iter().find(|t| t.cookies["__Secure-1PSID"] == "b1").expect("tài khoản b");
        let moi = BTreeMap::from([("__Secure-1PSIDTS".to_string(), "xoay".to_string())]);
        ncc.loi.danh_dau_thanh_cong(b.idx, Some("snl".into()), None, &b.cookies, Some(moi), false, None);
        let doi = ncc.phien_doi();
        assert_eq!(doi.keys().collect::<Vec<_>>(), ["b@x.vn"]);
        nap(serde_json::json!({"a@x.vn": "SAPISID=s; __Secure-1PSID=a2", "b@x.vn": doi["b@x.vn"]}));
        assert!(ncc.phien_doi().is_empty());
        let b2 = ncc.loi.thu_tu_tai_khoan(VIEC_CHAT).into_iter().find(|t| t.idx == b.idx).expect("vẫn là tài khoản cũ");
        assert_eq!(b2.snlm0e.as_deref(), Some("snl"));
        std::fs::remove_dir_all(&goc).expect("dọn");
    }

    /// Hạn mức đọc đúng tài khoản được hỏi, và đọc được số không làm tài khoản đang nghỉ thành khoẻ.
    #[tokio::test]
    async fn do_han_muc_dung_tai_khoan_va_giu_trang_thai_nghi() {
        use axum::extract::{Request, State};
        type Than = std::sync::Arc<Mutex<String>>;
        let khung = |than: Value| format!(")]}}'\n{}\n", serde_json::json!(["wrb.fr", "jSf9Qc", than.to_string(), null, null, null, "generic"]));
        let than: Than = std::sync::Arc::new(Mutex::new(khung(serde_json::json!([
            2, [[30, 0.254, 1, [[1_900_000_000, 0]]], [0, 1.0, 2, [[1_900_500_000, 0]]], [500, null, 3, null]], false
        ]))));
        async fn tra(State(than): State<Than>, req: Request) -> (axum::http::StatusCode, String) {
            let cua_b = req.headers().get("cookie").and_then(|c| c.to_str().ok()).is_some_and(|c| c.contains("__Secure-1PSID=b1"));
            let hoi = req.uri().query().is_some_and(|q| q.contains("rpcids=jSf9Qc"));
            match (cua_b, req.method().as_str(), hoi) {
                (true, "GET", _) => (axum::http::StatusCode::OK, r#"<script>window.WIZ_global_data={"SNlM0e":"ma-phien-gia"};</script>"#.into()),
                (true, "POST", true) => (axum::http::StatusCode::OK, than.lock().expect("khoá").clone()),
                _ => (axum::http::StatusCode::INTERNAL_SERVER_ERROR, String::new()),
            }
        }
        let lis = tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("mở cổng");
        let url = format!("http://{}", lis.local_addr().expect("địa chỉ"));
        let app = axum::Router::new().fallback(tra).with_state(std::sync::Arc::clone(&than));
        tokio::spawn(async move { axum::serve(lis, app).await });
        let goc = std::env::temp_dir().join(format!("w2a-hm-{:032x}", rand::random::<u128>()));
        std::fs::create_dir_all(&goc).expect("thư mục tạm");
        let ch = CauHinh::tu_tra_cuu(|k| match k {
            "WEB2API_DATA" => Some(goc.to_string_lossy().into_owned()),
            "W2A_GEMINI_BASE_URL" => Some(url.clone()),
            "WEB2API_TEST_CHO_PHEP_LOOPBACK" => Some("1".into()),
            _ => None,
        });
        let ncc = GeminiWebProvider::khoi_tao(&ch, &crate::crypto::BoGiaiMaW2a1);
        ncc.nap_phien(serde_json::json!({"a@x.vn": "SAPISID=s; __Secure-1PSID=a1", "b@x.vn": "SAPISID=s; __Secure-1PSID=b1"}).as_object().expect("map"));
        let b = ncc.loi.thu_tu_tai_khoan(VIEC_CHAT).into_iter().find(|t| t.cookies["__Secure-1PSID"] == "b1").expect("tài khoản b");
        ncc.loi.danh_dau_loi(b.idx, &b.che_psid, LoaiLoiGemini::HanMuc, None, VIEC_CHAT);
        assert!(ncc.do_lai("la@x.vn").is_none() && ncc.cac_muc("b@x.vn").is_empty());

        ncc.do_lai("B@x.vn").expect("hỏi được").await.expect("đo xong");
        let ds = ncc.cac_muc("b@x.vn");
        let gon: Vec<Value> = ds.iter().map(|m| serde_json::json!([m["nhan"], m["da_dung_pct"], m["het"], m["reset_luc"]])).collect();
        assert_eq!(serde_json::json!(gon), serde_json::json!([["5 giờ", 25.0, false, 1_900_000_000], ["7 ngày", 100.0, true, 1_900_500_000]]));
        assert!(ds.iter().all(|m| m["luc_do"].as_i64().is_some_and(|l| l > 1_700_000_000)));
        assert_eq!(ncc.goi_tai_khoan("b@x.vn").as_deref(), Some("pro"));
        assert!(!ncc.nghi("b@x.vn").is_empty(), "đọc được hạn mức chưa có nghĩa là hết nghỉ");
        assert!(ncc.cac_muc("a@x.vn").is_empty() && ncc.goi_tai_khoan("a@x.vn").is_none(), "số của b không lẫn sang a");

        // Hỏi hỏng, hoặc Google đổi dạng trả, thì báo lỗi và giữ số cũ.
        for la in [")]}'\n[]\n".to_owned(), khung(serde_json::json!([2, null])), khung(serde_json::json!([2, [[30, null, 1, null]]]))] {
            *than.lock().expect("khoá") = la;
            assert!(ncc.do_lai("b@x.vn").expect("hỏi được").await.is_err());
            assert_eq!(ncc.cac_muc("b@x.vn"), ds);
        }
        // Đang đo mà phiên của tài khoản bị thay thì không báo «đã đo»; số cũ của chính tài khoản đó vẫn giữ.
        *than.lock().expect("khoá") = khung(serde_json::json!([2, [[30, 0.1, 1, null]]]));
        let luot = ncc.do_lai("b@x.vn").expect("hỏi được");
        ncc.nap_phien(serde_json::json!({"b@x.vn": "SAPISID=s; __Secure-1PSID=b2"}).as_object().expect("map"));
        assert!(luot.await.is_err());
        assert_eq!(ncc.cac_muc("b@x.vn"), ds);
        std::fs::remove_dir_all(&goc).expect("dọn");
    }

    fn tk_co_model(cookie: &str, models: Vec<ModelKhaDung>) -> TaiKhoanGemini {
        let mut tk = tao_tai_khoan_tu_chuoi(cookie, false).expect("tài khoản giả");
        tk.models_kha_dung = models;
        tk
    }

    fn model_gia(ten: &str, hien_thi: &str, kha_dung: bool) -> ModelKhaDung {
        ModelKhaDung {
            model_id: format!("id-{ten}"),
            model_name: ten.to_string(),
            display_name: hien_thi.to_string(),
            description: String::new(),
            capacity: 1_u64,
            capacity_field: 12_u32,
            model_number: 0_u64,
            mode_category: 0_u64,
            is_available: kha_dung,
            aliases: vec![format!("{ten}-bi-danh")],
            slug: String::new(),
            thinking: false,
        }
    }

    #[test]
    fn danh_sach_model_theo_nha_cung_cap_khong_ghi_cung_va_tu_doi_khi_nha_cung_cap_doi() {
        // Chưa đăng nhập, hoặc đăng nhập đã hỏng: không có model nào.
        assert!(models_cong_bo(&[]).is_empty());
        let mut hong = tk_co_model("__Secure-1PSID=cccccccccccccccc; SAPISID=s", vec![model_gia("gemini-9-ultra", "Gemini 9 Ultra", true)]);
        hong.trang_thai = TrangThaiTaiKhoan::ChuaXacThuc;
        assert!(models_cong_bo(&[hong]).is_empty());

        // Nhà cung cấp công bố model MỚI (tên chưa từng có trong mã): xuất hiện ngay, kèm nhãn của chính nhà cung cấp.
        let cookie = "__Secure-1PSID=aaaaaaaaaaaaaaaa; __Secure-1PSIDTS=ts1; SAPISID=sap1";
        let ds = vec![tk_co_model(cookie, vec![model_gia("gemini-9-ultra", "Gemini 9 Ultra", true), model_gia("gemini-9-nhe", "Gemini 9 Nhẹ", true)])];
        let moi = models_cong_bo(&ds);
        assert_eq!(moi.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(), ["gemini-web/gemini-9-ultra", "gemini-web/gemini-9-nhe"]);
        assert_eq!(moi[0].nhan.as_deref(), Some("Gemini 9 Ultra"));
        // Hai tài khoản cùng model → chỉ một dòng; model báo không khả dụng bị bỏ.
        let ds2 = vec![
            tk_co_model(cookie, vec![model_gia("gemini-9-ultra", "Gemini 9 Ultra", true), model_gia("gemini-9-cu", "Cũ", false)]),
            tk_co_model("__Secure-1PSID=bbbbbbbbbbbbbbbb; __Secure-1PSIDTS=ts2; SAPISID=sap2", vec![model_gia("gemini-9-ultra", "Gemini 9 Ultra", true)]),
        ];
        assert_eq!(models_cong_bo(&ds2).len(), 1);
    }

    /// Tạm dừng tài khoản Pro thì không chọn model chỉ Pro có: gói miễn phí không gọi được, cả lượt sẽ hỏng dù còn tài khoản dùng tốt.
    #[test]
    fn model_cua_tai_khoan_tam_dung_khong_duoc_chon() {
        let tk = |cookie: &str, email: &str, ten: &str| {
            let mut tk = tk_co_model(&format!("__Secure-1PSID={cookie}; SAPISID=s"), vec![model_gia(ten, ten, true)]);
            tk.phien = Some(PhienLuu { email: email.to_string(), tren_dia: String::new(), dang_ghi: None });
            tk
        };
        let ds = [tk("aaaaaaaaaaaaaaaa", "Pro@example.com", "gemini-9-pro"), tk("bbbbbbbbbbbbbbbb", "free@example.com", "gemini-9-nhe")];
        let ten = |dung: &[&str]| {
            let dung = dung.iter().map(|e| e.to_string()).collect();
            models_dung_duoc(&ds, &dung).into_iter().map(|m| m.model_name).collect::<Vec<_>>()
        };
        assert_eq!(ten(&[]), ["gemini-9-pro", "gemini-9-nhe"]);
        assert_eq!(ten(&["pro@example.com"]), ["gemini-9-nhe"]);
        assert!(ten(&["pro@example.com", "free@example.com"]).is_empty());
    }

    #[test]
    fn test_can_khoi_tao_lai_sau_ranh() {
        let goc = Instant::now();
        let nguong = Some(Duration::from_secs(86_400_u64));

        // Tắt tính năng khi ngưỡng là None
        assert!(!can_khoi_tao_lai_sau_ranh(
            goc,
            None,
            goc + Duration::from_secs(200_000_u64),
            None,
        ));

        // Trong phạm vi 86400s (bao gồm đúng biên) -> false
        assert!(!can_khoi_tao_lai_sau_ranh(
            goc,
            None,
            goc + Duration::from_secs(86_400_u64),
            nguong,
        ));

        // Quá 86400s -> true
        assert!(can_khoi_tao_lai_sau_ranh(
            goc,
            None,
            goc + Duration::from_secs(86_401_u64),
            nguong,
        ));

        // Hoạt động gần đây chặn khởi tạo lại dù khoi_tao_cuoi đã cũ
        let hoat_dong_moi = goc + Duration::from_secs(80_000_u64);
        assert!(!can_khoi_tao_lai_sau_ranh(
            goc,
            Some(hoat_dong_moi),
            goc + Duration::from_secs(100_000_u64),
            nguong,
        ));

        // Dùng max(khoi_tao_cuoi, hoat_dong_cuoi) khi khoi_tao_cuoi mới hơn
        let khoi_tao_moi = goc + Duration::from_secs(50_000_u64);
        assert!(!can_khoi_tao_lai_sau_ranh(
            khoi_tao_moi,
            Some(goc),
            goc + Duration::from_secs(100_000_u64),
            nguong,
        ));
        assert!(can_khoi_tao_lai_sau_ranh(
            khoi_tao_moi,
            Some(goc),
            goc + Duration::from_secs(136_401_u64),
            nguong,
        ));
    }

    #[test]
    fn test_cau_hinh_mac_dinh_gemini_luuquangvu() {
        let mac_dinh = CauHinh::tu_tra_cuu(|_| None);
        assert_eq!(mac_dinh.gemini_idle_reinit_giay, 86_400_u64);
        assert!(!mac_dinh.gemini_chat_tam);
        assert!(!mac_dinh.gemini_bat_buoc_cookie_day_du);

        let ghi_de = CauHinh::tu_tra_cuu(|ten| match ten {
            "W2A_GEMINI_IDLE_REINIT_GIAY" => Some("0".to_string()),
            "W2A_GEMINI_CHAT_TAM" => Some("1".to_string()),
            "W2A_GEMINI_BAT_BUOC_COOKIE_DAY_DU" => Some("1".to_string()),
            _ => None,
        });
        assert_eq!(ghi_de.gemini_idle_reinit_giay, 0_u64);
        assert!(ghi_de.gemini_chat_tam);
        assert!(ghi_de.gemini_bat_buoc_cookie_day_du);
    }

    #[test]
    fn test_tao_tai_khoan_tu_chuoi_canh_bao_va_bat_buoc_cookie_day_du() {
        let chi_psid = "__Secure-1PSID=psid_gia_1; __Secure-1PSIDTS=ts_gia_1";
        let day_du =
            "__Secure-1PSID=psid_gia_1; __Secure-1PSIDTS=ts_gia_1; SAPISID=sapi_gia_1; SID=sid_gia_1";

        let tk_cho_phep =
            tao_tai_khoan_tu_chuoi(chi_psid, false).expect("chấp nhận khi chưa bắt buộc đầy đủ");
        assert_eq!(tk_cho_phep.trang_thai, TrangThaiTaiKhoan::SanSang);
        assert_eq!(
            tk_cho_phep.khoang_xoay_giay,
            KHOANG_XOAY_COOKIE_MAC_DINH_GIAY
        );
        assert!(tk_cho_phep.hoat_dong_cuoi.is_none());

        assert!(tao_tai_khoan_tu_chuoi(chi_psid, true).is_none());

        let tk_day_du_false =
            tao_tai_khoan_tu_chuoi(day_du, false).expect("cookie đầy đủ hợp lệ (false)");
        let tk_day_du_true =
            tao_tai_khoan_tu_chuoi(day_du, true).expect("cookie đầy đủ hợp lệ (true)");
        assert_eq!(tk_day_du_false.trang_thai, TrangThaiTaiKhoan::SanSang);
        assert_eq!(tk_day_du_true.trang_thai, TrangThaiTaiKhoan::SanSang);

        let dbg = format!("{tk_day_du_true:?}");
        assert!(!dbg.contains("psid_gia_1"));
        assert!(!dbg.contains("ts_gia_1"));
        assert!(!dbg.contains("sapi_gia_1"));
        assert!(!dbg.contains("sid_gia_1"));
    }
}
