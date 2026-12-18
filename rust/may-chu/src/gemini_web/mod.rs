//! Nhà cung cấp `gemini_web` thuần Rust cho cổng `/v1` (Tầng 1).
//!
//! Hỗ trợ:
//! - Đường truyền mặc định `cu` (`batchexecute` với `__Secure-1PSID` / `__Secure-1PSIDTS`).
//! - Đường truyền mới `moi` (`processSession` WebChannel v8) sau cờ `W2A_GEMINI_DUONG_TRUYEN=moi`.
//! - Xoay vòng nhiều tài khoản (round-robin), tạm nghỉ khi 401/403/429, không chặn lựa chọn cuối.
//! - Giả lập gọi công cụ (`tools` / `tool_choice` / `role="tool"`) và `response_format` JSON/Schema.

pub mod client;
pub mod converter;
pub mod luong_moi;
pub mod schema_validator;

use std::collections::BTreeMap;
use std::fmt::{self, Write as _};
use std::net::{IpAddr, SocketAddr};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use chuyen_tiep_thuan_rs::thuan::che;
use serde_json::Value;
use sha1::{Digest, Sha1};
use tokio::sync::mpsc;

use crate::cau_hinh::CauHinh;
use crate::crypto::BoGiaiMaKhoa;
use crate::kho;
use crate::loi::LoiApi;
use crate::nha_cung_cap::{BoxFutureChat, NhaCungCapChat, PhanHoiChat, ThongTinModel};
use crate::ssrf::kiem_va_phan_giai_url;

use self::client::{
    LoaiLoiGemini, LoiGeminiWeb, MAY_CHU_MAC_DINH, generate_stream_cu, init_cu,
};
use self::converter::{
    LocToolCallStream, MO_HINH_HO_TRO, TIEN_TO, TOI_DA_KY_TU_PROMPT, chunk_delta,
    chunk_delta_tool_calls, chunk_ket_thuc, chunk_loi, chunk_vai_tro, chuyen_thanh_prompt,
    dong_done, giai_quyet_model_day_du, id_day_du, nhan_model, phan_hoi_json, tao_hoan_thanh_id,
    trich_xuat_tool_calls,
};
use self::luong_moi::{
    ThongTinPhienMoi, bootstrap_app, chay_luot_process_session, tach_tat_ca_cookie,
};
use self::schema_validator::{kiem_tra_json_schema, trich_xuat_json};

const NGHI_XAC_THUC_GIAY: u64 = 300;
const NGHI_HAN_MUC_GIAY: u64 = 60;
const NGHI_MAY_CHU_GIAY: u64 = 30;

struct TaiKhoanGemini {
    id_mo: String,
    che_psid: String,
    psid: String,
    psidts: Option<String>,
    cookies: BTreeMap<String, String>,
    snlm0e: Option<String>,
    thong_tin_moi: Option<ThongTinPhienMoi>,
    khoe: bool,
    nghi_den: Option<Instant>,
}

impl fmt::Debug for TaiKhoanGemini {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TaiKhoanGemini")
            .field("id_mo", &self.id_mo)
            .field("che_psid", &self.che_psid)
            .field("co_snlm0e", &self.snlm0e.is_some())
            .field("khoe", &self.khoe)
            .finish()
    }
}

#[derive(Clone)]
struct BanSaoTaiKhoan {
    idx: usize,
    id_mo: String,
    che_psid: String,
    psid: String,
    psidts: Option<String>,
    cookies: BTreeMap<String, String>,
    snlm0e: Option<String>,
    thong_tin_moi: Option<ThongTinPhienMoi>,
}

fn tao_id_mo(psid: &str) -> String {
    let digest = Sha1::digest(psid.as_bytes());
    let mut hex = String::with_capacity(12_usize);
    for &b in &digest.as_slice()[..6_usize] {
        let _ = write!(hex, "{b:02x}");
    }
    format!("tk-{hex}")
}

fn tao_tai_khoan_tu_chuoi(chuoi: &str) -> Option<TaiKhoanGemini> {
    let cookies = tach_tat_ca_cookie(chuoi);
    let psid = cookies
        .get("__Secure-1PSID")
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())?;
    let psidts = cookies
        .get("__Secure-1PSIDTS")
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let id_mo = tao_id_mo(&psid);
    let che_psid = che(&psid);
    Some(TaiKhoanGemini {
        id_mo,
        che_psid,
        psid,
        psidts,
        cookies,
        snlm0e: None,
        thong_tin_moi: None,
        khoe: true,
        nghi_den: None,
    })
}

/// Nhà cung cấp `gemini_web` thuần Rust tích hợp vào lõi `may-chu`.
pub struct GeminiWebProvider {
    tai_khoan: Mutex<Vec<TaiKhoanGemini>>,
    con_tro_xoay: AtomicUsize,
    loi_kho: Option<String>,
    duong_truyen: String,
    base_url: String,
    botguard_url: Option<String>,
    botguard_key: Option<String>,
    cho_phep_loopback: bool,
    max_resp_bytes: usize,
    timeout_dur: Duration,
    http_client: reqwest::Client,
}

impl fmt::Debug for GeminiWebProvider {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let so_tk = self
            .tai_khoan
            .lock()
            .map(|ds| ds.len())
            .unwrap_or(0_usize);
        f.debug_struct("GeminiWebProvider")
            .field("so_tai_khoan", &so_tk)
            .field("loi_kho", &self.loi_kho)
            .field("duong_truyen", &self.duong_truyen)
            .field("base_url", &self.base_url)
            .field("co_botguard", &self.botguard_url.is_some())
            .finish()
    }
}

impl GeminiWebProvider {
    /// Khởi tạo nhà cung cấp nếu phát hiện cấu hình cookie tệp ngoài hoặc cấu hình module trong `/data`.
    pub fn khoi_tao_neu_co(
        cau_hinh: &CauHinh,
        bo_giai_ma: &dyn BoGiaiMaKhoa,
        http_client: reqwest::Client,
    ) -> Option<Self> {
        let co_file = cau_hinh.gemini_cookies_file.is_some();
        let co_data = kho::co_cau_hinh_module(&cau_hinh.data_dir, "gemini-web");
        if !co_file && !co_data {
            return None;
        }

        let mut loi_kho: Option<String> = None;
        let mut ds_cookie_tho: Vec<String> = Vec::new();
        let mut co_so_url_tu_kho: Option<String> = None;
        let mut duong_truyen_tu_kho: Option<String> = None;

        if let Some(ref path) = cau_hinh.gemini_cookies_file {
            match kho::doc_tep_cookies_quan_tri(path) {
                Ok(ds) => ds_cookie_tho = ds,
                Err(e) => {
                    tracing::warn!("gemini-web: không đọc được tệp cookie cấu hình");
                    loi_kho = Some(e);
                }
            }
        } else {
            match kho::doc_bi_mat_module_json(cau_hinh, "gemini-web", bo_giai_ma) {
                Ok(Some(val)) => {
                    if let Some(obj) = val.as_object() {
                        if let Some(arr) = obj.get("cookies").and_then(Value::as_array) {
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
                    loi_kho = Some(e);
                }
            }
        }

        let tai_khoan: Vec<TaiKhoanGemini> = ds_cookie_tho
            .iter()
            .filter_map(|s| tao_tai_khoan_tu_chuoi(s))
            .collect();

        let base_url = cau_hinh
            .gemini_base_url
            .clone()
            .or(co_so_url_tu_kho)
            .unwrap_or_else(|| MAY_CHU_MAC_DINH.to_string());

        let duong_truyen = if cau_hinh.gemini_duong_truyen == "moi" {
            "moi".to_string()
        } else {
            duong_truyen_tu_kho.unwrap_or_else(|| cau_hinh.gemini_duong_truyen.clone())
        };

        Some(Self {
            tai_khoan: Mutex::new(tai_khoan),
            con_tro_xoay: AtomicUsize::new(0_usize),
            loi_kho,
            duong_truyen,
            base_url,
            botguard_url: cau_hinh.gemini_botguard_url.clone(),
            botguard_key: cau_hinh.gemini_botguard_key.clone(),
            cho_phep_loopback: cau_hinh.cho_phep_loopback,
            max_resp_bytes: cau_hinh.phan_hoi_toi_da_bytes(),
            timeout_dur: Duration::from_secs(cau_hinh.phan_hoi_toi_da_giay),
            http_client,
        })
    }

    fn thu_tu_tai_khoan(&self) -> Vec<BanSaoTaiKhoan> {
        let ds = self.tai_khoan.lock().unwrap_or_else(|e| e.into_inner());
        let tong = ds.len();
        if tong == 0_usize {
            return Vec::new();
        }
        let bat_dau = self.con_tro_xoay.fetch_add(1_usize, Ordering::Relaxed) % tong;
        let now = Instant::now();
        let mut san_sang = Vec::new();
        let mut dang_nghi = Vec::new();

        for buoc in 0_usize..tong {
            let idx = (bat_dau + buoc) % tong;
            let tk = &ds[idx];
            let ban_sao = BanSaoTaiKhoan {
                idx,
                id_mo: tk.id_mo.clone(),
                che_psid: tk.che_psid.clone(),
                psid: tk.psid.clone(),
                psidts: tk.psidts.clone(),
                cookies: tk.cookies.clone(),
                snlm0e: tk.snlm0e.clone(),
                thong_tin_moi: tk.thong_tin_moi.clone(),
            };
            let het_nghi = tk.nghi_den.is_some_and(|han| now >= han);
            if tk.khoe || het_nghi {
                san_sang.push(ban_sao);
            } else {
                dang_nghi.push(ban_sao);
            }
        }
        san_sang.extend(dang_nghi);
        san_sang
    }

    fn danh_dau_thanh_cong(
        &self,
        idx: usize,
        snlm0e: Option<String>,
        psidts_moi: Option<String>,
        thong_tin_moi: Option<ThongTinPhienMoi>,
        cookies_moi: Option<BTreeMap<String, String>>,
    ) {
        let mut ds = self.tai_khoan.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(tk) = ds.get_mut(idx) {
            tk.khoe = true;
            tk.nghi_den = None;
            if let Some(s) = snlm0e {
                tk.snlm0e = Some(s);
            }
            if let Some(ts) = psidts_moi {
                tk.cookies
                    .insert("__Secure-1PSIDTS".to_string(), ts.clone());
                tk.psidts = Some(ts);
            }
            if let Some(tt) = thong_tin_moi {
                tk.thong_tin_moi = Some(tt);
            }
            if let Some(ck) = cookies_moi {
                tk.cookies = ck;
            }
        }
    }

    fn danh_dau_loi(&self, idx: usize, che_psid: &str, loai: LoaiLoiGemini) {
        let giay_nghi = match loai {
            LoaiLoiGemini::XacThuc => NGHI_XAC_THUC_GIAY,
            LoaiLoiGemini::HanMuc => NGHI_HAN_MUC_GIAY,
            LoaiLoiGemini::MayChu | LoaiLoiGemini::HetGio => NGHI_MAY_CHU_GIAY,
            LoaiLoiGemini::BotGuardChuaCauHinh | LoaiLoiGemini::BotGuardLoi => return,
        };
        tracing::warn!(
            tai_khoan = %che_psid,
            loai = ?loai,
            "gemini-web: tài khoản gặp lỗi, tạm chuyển sang tài khoản kế"
        );
        let mut ds = self.tai_khoan.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(tk) = ds.get_mut(idx) {
            tk.khoe = false;
            tk.nghi_den = Some(Instant::now() + Duration::from_secs(giay_nghi));
            if loai == LoaiLoiGemini::XacThuc {
                tk.snlm0e = None;
                tk.thong_tin_moi = None;
            }
        }
    }

    async fn tao_http_client_an_toan(&self) -> Result<(reqwest::Client, String), LoiGeminiWeb> {
        let goc_sach = self.base_url.trim().trim_end_matches('/').to_string();
        if goc_sach == MAY_CHU_MAC_DINH {
            return Ok((self.http_client.clone(), goc_sach));
        }

        let (_, host, port, resolved_ip) =
            kiem_va_phan_giai_url(&goc_sach, self.cho_phep_loopback)
                .await
                .map_err(|e| {
                    LoiGeminiWeb::may_chu(format!("Địa chỉ nguồn Gemini bị chặn SSRF: {e}"))
                })?;

        if host.parse::<IpAddr>().is_ok() {
            return Ok((self.http_client.clone(), goc_sach));
        }

        let client = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(Duration::from_secs(10))
            .timeout(self.timeout_dur)
            .resolve(&host, SocketAddr::new(resolved_ip, port))
            .build()
            .map_err(|_| LoiGeminiWeb::may_chu("Không khởi tạo được kết nối tới nguồn Gemini"))?;
        Ok((client, goc_sach))
    }

    async fn chay_mot_luot_tk(
        &self,
        http_client: &reqwest::Client,
        base_url: &str,
        tk: &BanSaoTaiKhoan,
        prompt: &str,
        ten_model: &str,
        tx: mpsc::Sender<String>,
    ) -> Result<(), LoiGeminiWeb> {
        if self.duong_truyen == "moi" {
            let mut cookies_cap_nhat = tk.cookies.clone();
            let thong_tin = match tk.thong_tin_moi.clone() {
                Some(tt) => tt,
                None => {
                    bootstrap_app(
                        http_client,
                        base_url,
                        &mut cookies_cap_nhat,
                        self.timeout_dur,
                    )
                    .await?
                }
            };

            let kq = chay_luot_process_session(
                http_client,
                base_url,
                &thong_tin,
                &cookies_cap_nhat,
                prompt,
                ten_model,
                tx,
                self.botguard_url.as_deref(),
                self.botguard_key.as_deref(),
                &tk.id_mo,
                self.cho_phep_loopback,
                self.max_resp_bytes,
                self.timeout_dur,
            )
            .await;

            match kq {
                Ok(()) => {
                    self.danh_dau_thanh_cong(
                        tk.idx,
                        Some(thong_tin.snlm0e.clone()),
                        cookies_cap_nhat.get("__Secure-1PSIDTS").cloned(),
                        Some(thong_tin),
                        Some(cookies_cap_nhat),
                    );
                    Ok(())
                }
                Err(err) => Err(err),
            }
        } else {
            let mut snlm0e = tk.snlm0e.clone();
            let mut psidts_hien_tai = tk.psidts.clone();
            if snlm0e.is_none() {
                let (snl, ts_moi) = init_cu(
                    http_client,
                    base_url,
                    &tk.psid,
                    psidts_hien_tai.as_deref(),
                    self.timeout_dur,
                )
                .await?;
                snlm0e = Some(snl);
                if ts_moi.is_some() {
                    psidts_hien_tai = ts_moi;
                }
            }
            let snl_str = snlm0e.as_deref().unwrap_or("");
            let ts_sau_chat = generate_stream_cu(
                http_client,
                base_url,
                &tk.psid,
                psidts_hien_tai.as_deref(),
                snl_str,
                prompt,
                ten_model,
                self.max_resp_bytes,
                self.timeout_dur,
                tx,
            )
            .await?;

            let ts_cuoi = ts_sau_chat.or(psidts_hien_tai);
            self.danh_dau_thanh_cong(tk.idx, snlm0e, ts_cuoi, None, None);
            Ok(())
        }
    }

    async fn thu_gom_van_ban_khong_stream(
        &self,
        http_client: &reqwest::Client,
        base_url: &str,
        tk: &BanSaoTaiKhoan,
        prompt: &str,
        ten_model: &str,
    ) -> Result<String, LoiGeminiWeb> {
        let (tx, mut rx) = mpsc::channel::<String>(64_usize);
        let (kq, van_ban) = tokio::join!(
            self.chay_mot_luot_tk(http_client, base_url, tk, prompt, ten_model, tx),
            async move {
                let mut gop = String::new();
                while let Some(delta) = rx.recv().await {
                    gop.push_str(&delta);
                }
                gop
            }
        );
        kq?;
        Ok(van_ban)
    }

    fn chuyen_loi_het_tai_khoan(loi_cuoi: Option<LoiGeminiWeb>) -> LoiApi {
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
                "Mọi tài khoản gemini-web đều bị từ chối — cookie hết hạn hoặc không hợp lệ, export lại.",
                Some("authentication_error"),
                Some("cookie_rejected"),
            )
            .voi_tieu_de("WWW-Authenticate", "Bearer"),
            LoaiLoiGemini::HanMuc => LoiApi::new(
                429_u16,
                "Mọi tài khoản gemini-web đều bị giới hạn lượt — thử lại sau.",
                Some("rate_limit_error"),
                Some("rate_limit_exceeded"),
            )
            .voi_tieu_de("Retry-After", "1"),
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
        van_ban: &str,
        response_format: Option<&serde_json::Map<String, Value>>,
    ) -> Result<Option<String>, Result<LoiApi, LoiGeminiWeb>> {
        let Some(rf) = response_format else {
            return Ok(None);
        };
        let rf_type = rf.get("type").and_then(Value::as_str).unwrap_or("");
        if rf_type == "json_object" {
            if let Ok(parsed) = trich_xuat_json(van_ban)
                && parsed.is_object()
            {
                return Ok(Some(
                    serde_json::to_string(&parsed).unwrap_or_else(|_| "{}".to_string()),
                ));
            }
            let prompt_sua = format!(
                "{prompt}\n\nSystem: Your previous response was not valid JSON. \
                You MUST return ONLY a valid JSON object. Do not include markdown fences or text outside JSON."
            );
            let van_ban_2 = self
                .thu_gom_van_ban_khong_stream(http_client, base_url, tk, &prompt_sua, ten_model)
                .await
                .map_err(Err)?;
            if let Ok(parsed) = trich_xuat_json(&van_ban_2)
                && parsed.is_object()
            {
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

            let err_msg = match trich_xuat_json(van_ban)
                .and_then(|parsed| kiem_tra_json_schema(&parsed, schema).map(|()| parsed))
            {
                Ok(parsed) => {
                    return Ok(Some(
                        serde_json::to_string(&parsed).unwrap_or_else(|_| "{}".to_string()),
                    ));
                }
                Err(e) => e,
            };
            let schema_str = serde_json::to_string(schema).unwrap_or_else(|_| "{}".to_string());
            let prompt_sua = format!(
                "{prompt}\n\nSystem: Your previous response did not match the JSON Schema. Error: {err_msg}. \
                You MUST return ONLY a valid JSON object strictly conforming to schema:\n{schema_str}\n\
                Do not include markdown fences or text outside JSON."
            );
            let van_ban_2 = self
                .thu_gom_van_ban_khong_stream(http_client, base_url, tk, &prompt_sua, ten_model)
                .await
                .map_err(Err)?;
            let err_msg_2 = match trich_xuat_json(&van_ban_2)
                .and_then(|parsed| kiem_tra_json_schema(&parsed, schema).map(|()| parsed))
            {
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

    async fn thuc_hien_chat(&self, than: &Value, stream: bool) -> Result<PhanHoiChat, LoiApi> {
        if let Some(ref err_msg) = self.loi_kho {
            tracing::warn!(loi = %err_msg, "gemini-web: kho cookie không đọc được");
            return Err(LoiApi::new(
                503_u16,
                "Kho cookie gemini-web không đọc được (kiểm tra tệp cấu hình, quyền 0600 và nhật ký máy chủ).",
                Some("server_error"),
                Some("cookie_store_unreadable"),
            ));
        }

        let model_goc = than.get("model").and_then(Value::as_str);
        let ten_model = giai_quyet_model_day_du(model_goc, &[]).map_err(|e| {
            LoiApi::new(
                400_u16,
                e,
                Some("invalid_request_error"),
                Some("invalid_model"),
            )
        })?;
        let model_id = id_day_du(&ten_model);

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

        let ds = self.thu_tu_tai_khoan();
        if ds.is_empty() {
            return Err(LoiApi::new(
                401_u16,
                "gemini-web chưa có phiên hợp lệ (__Secure-1PSID): cấu hình cookie rồi gọi lại.",
                Some("authentication_error"),
                Some("can_dang_nhap"),
            )
            .voi_tieu_de("WWW-Authenticate", "Bearer"));
        }

        if self.duong_truyen == "moi"
            && self
                .botguard_url
                .as_deref()
                .map(str::trim)
                .is_none_or(str::is_empty)
        {
            return Err(LoiGeminiWeb::botguard_chua_cau_hinh(
                "Đường truyền mới (processSession) yêu cầu dịch vụ phụ BotGuard — đặt W2A_GEMINI_BOTGUARD_URL hoặc dùng W2A_GEMINI_DUONG_TRUYEN=cu.",
            )
            .into());
        }

        let (http_client, base_url) = self
            .tao_http_client_an_toan()
            .await
            .map_err(LoiApi::from)?;

        let tools_opt = than.get("tools").and_then(Value::as_array);
        let tool_choice_none = than
            .get("tool_choice")
            .and_then(Value::as_str)
            .is_some_and(|s| s == "none");
        let tools_hieu_luc: Option<&[Value]> =
            tools_opt.filter(|arr| !arr.is_empty() && !tool_choice_none).map(Vec::as_slice);
        let response_format = than.get("response_format").and_then(Value::as_object);

        if !stream {
            let mut loi_cuoi: Option<LoiGeminiWeb> = None;
            for tk in &ds {
                match self
                    .thu_gom_van_ban_khong_stream(&http_client, &base_url, tk, &prompt, &ten_model)
                    .await
                {
                    Ok(van_ban) => {
                        let (mut van_ban_sach, tool_calls) = match tools_hieu_luc {
                            Some(tools) => trich_xuat_tool_calls(&van_ban, tools),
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
                                    &van_ban,
                                    response_format,
                                )
                                .await
                            {
                                Ok(Some(json_str)) => van_ban_sach = json_str,
                                Ok(None) => {}
                                Err(Ok(api_err)) => return Err(api_err),
                                Err(Err(gem_err)) => {
                                    self.danh_dau_loi(tk.idx, &tk.che_psid, gem_err.loai);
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
                        self.danh_dau_loi(tk.idx, &tk.che_psid, e.loai);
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
            return Err(Self::chuyen_loi_het_tai_khoan(loi_cuoi));
        }

        // Đường stream SSE
        let hoan_thanh_id = tao_hoan_thanh_id();
        let tao_luc = crate::thoi_gian::unix_now_secs();
        let mut loi_cuoi: Option<LoiGeminiWeb> = None;

        for tk in &ds {
            let (tx, mut rx) = mpsc::channel::<String>(64_usize);
            let mut loc_opt = tools_hieu_luc.map(|_| LocToolCallStream::moi());
            let mut chunks_luot: Vec<Vec<u8>> = Vec::new();
            let mut da_ra_du_lieu = false;

            let (kq_luot, _) = tokio::join!(
                self.chay_mot_luot_tk(&http_client, &base_url, tk, &prompt, &ten_model, tx),
                async {
                    while let Some(delta) = rx.recv().await {
                        da_ra_du_lieu = true;
                        if let Some(ref mut loc) = loc_opt {
                            let phat = loc.feed(&delta);
                            if !phat.is_empty() {
                                chunks_luot.push(chunk_delta(
                                    &model_id,
                                    &hoan_thanh_id,
                                    tao_luc,
                                    &phat,
                                ));
                            }
                        } else if !delta.is_empty() {
                            chunks_luot.push(chunk_delta(
                                &model_id,
                                &hoan_thanh_id,
                                tao_luc,
                                &delta,
                            ));
                        }
                    }
                }
            );

            match kq_luot {
                Ok(()) => {
                    let mut out = vec![chunk_vai_tro(&model_id, &hoan_thanh_id, tao_luc)];
                    out.extend(chunks_luot);

                    if let (Some(mut loc), Some(tools)) = (loc_opt, tools_hieu_luc) {
                        let duoi = loc.flush();
                        if !duoi.is_empty() {
                            out.push(chunk_delta(&model_id, &hoan_thanh_id, tao_luc, &duoi));
                        }
                        let (_, tool_calls) = trich_xuat_tool_calls(&loc.van_ban_day_du(), tools);
                        let phan_chua_phat = loc.phan_chua_phat_sau_loc();
                        if !phan_chua_phat.is_empty() {
                            out.push(chunk_delta(
                                &model_id,
                                &hoan_thanh_id,
                                tao_luc,
                                &phan_chua_phat,
                            ));
                        }
                        if !tool_calls.is_empty() {
                            out.push(chunk_delta_tool_calls(
                                &model_id,
                                &hoan_thanh_id,
                                tao_luc,
                                &tool_calls,
                            ));
                            out.push(chunk_ket_thuc(
                                &model_id,
                                &hoan_thanh_id,
                                tao_luc,
                                "tool_calls",
                            ));
                        } else {
                            out.push(chunk_ket_thuc(&model_id, &hoan_thanh_id, tao_luc, "stop"));
                        }
                    } else {
                        out.push(chunk_ket_thuc(&model_id, &hoan_thanh_id, tao_luc, "stop"));
                    }
                    out.push(dong_done());
                    return Ok(PhanHoiChat::Sse(out));
                }
                Err(e) => {
                    self.danh_dau_loi(tk.idx, &tk.che_psid, e.loai);
                    if da_ra_du_lieu {
                        let mut out = vec![chunk_vai_tro(&model_id, &hoan_thanh_id, tao_luc)];
                        out.extend(chunks_luot);
                        out.push(chunk_loi(&e.thong_diep));
                        out.push(dong_done());
                        return Ok(PhanHoiChat::Sse(out));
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

        Err(Self::chuyen_loi_het_tai_khoan(loi_cuoi))
    }
}

impl NhaCungCapChat for GeminiWebProvider {
    fn id(&self) -> &str {
        TIEN_TO
    }

    fn ten(&self) -> &str {
        "Gemini Web (gemini.google.com, cookie)"
    }

    fn tien_to(&self) -> &str {
        TIEN_TO
    }

    fn cung_cap(&self) -> Vec<String> {
        vec!["chat".to_string()]
    }

    fn danh_sach_models(&self) -> Vec<ThongTinModel> {
        MO_HINH_HO_TRO
            .iter()
            .map(|&m| ThongTinModel {
                id: id_day_du(m),
                nhan: Some(nhan_model(m)),
                kha_nang: vec!["chat".to_string()],
            })
            .collect()
    }

    fn chat<'a>(&'a self, than: &'a Value, stream: bool) -> BoxFutureChat<'a> {
        Box::pin(self.thuc_hien_chat(than, stream))
    }
}
