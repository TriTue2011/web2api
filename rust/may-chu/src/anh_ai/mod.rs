//! Module `anh-ai`: tạo và sửa ảnh qua `/v1/images/generations`, `/v1/images/edits` bằng khoá API của một nơi cung cấp.
//!
//! Khác bản Python: khoá chỉ đi tới đúng nơi đã cài; tham số điền theo lược đồ từng model công bố (`luoc_do`); danh sách model
//! lấy từ nơi cung cấp. Không làm Google Flow (phải qua bộ giải CAPTCHA)
//! và Stability AI (đã đóng API ảnh, mọi đường trả 410). Hàng đợi tác vụ chưa có: khách chờ thẳng câu trả lời.
//!
//! Một khoá bị từ chối, hết tiền hay hết lượt thì nghỉ và thử khoá kế. Các lỗi khác KHÔNG tự gọi lại: việc có thể đã nhận và
//! tính tiền.

mod luoc_do;
mod nha;
pub(crate) mod xoa_dau;
pub(crate) mod yeu_cau;

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use chuyen_tiep_thuan_rs::thuan::nhan_khoa;
use serde_json::{Map, Value, json};
use tokio::sync::Semaphore;

use crate::cau_hinh::CauHinh;
use crate::chuyen_tiep_openai::ds_khoa;
use crate::loi::LoiApi;
use crate::module_dung_san::{KetQuaKiem, chuan_hoa_base_xai};
use crate::nha_cung_cap::{BoxFutureChat, BoxFutureTho, NhaCungCapChat, PhanHoiTho, ThongTinModel};
use crate::yeu_cau_tep::YeuCauTep;
use nha::{CAC_NHA, LoiNha, Nha, Phien};
use yeu_cau::YeuCau;

pub const ID: &str = "anh-ai";
const TIEN_TO: &str = "anh_ai";
/// Các tỉ lệ Gemini nhận; dùng chung cho nơi nhận tỉ lệ tự do.
const TI_LE_CHUNG: &[&str] = &["1:1", "2:3", "3:2", "3:4", "4:3", "4:5", "5:4", "9:16", "16:9", "21:9"];
const DEM_GIAY: u64 = 600;
const DEM_MUC: usize = 64;

struct CauHinhAnh {
    nha: Nha,
    /// Tên trong cấu hình và trong id model (`fal_ai`, `custom:may-nha`…).
    ma: String,
    ten: String,
    base_url: Option<String>,
    /// Chỉ bộ kiểm thử đặt được: thay mọi địa chỉ chính thức.
    goc_thu: Option<String>,
    account_id: String,
    khoa: Vec<String>,
    cho_phep_loopback: bool,
    het_gio: Duration,
    tran_byte: usize,
}

#[derive(Default)]
struct TrangThai {
    vi_tri: usize,
    /// Khoá → (hết nghỉ lúc, mã HTTP).
    nghi: HashMap<String, (f64, u16)>,
    dem: HashMap<String, (Instant, Arc<Value>)>,
    models: Option<(Instant, Vec<ThongTinModel>)>,
    dang_lay_models: bool,
}

pub struct AnhAi {
    cfg: CauHinhAnh,
    cho: Semaphore,
    tt: Mutex<TrangThai>,
    tu_than: Weak<Self>,
}

fn bay_gio() -> f64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0.0, |d| d.as_secs_f64())
}

fn khoa_trong(v: &Map<String, Value>) -> Vec<String> {
    let mut ds = ds_khoa(v.get("api_keys").unwrap_or(&Value::Null));
    for k in ds_khoa(v.get("api_key").unwrap_or(&Value::Null)) {
        if !ds.contains(&k) {
            ds.push(k);
        }
    }
    ds
}

impl CauHinhAnh {
    fn doc(cau_hinh: &CauHinh, v: &Map<String, Value>) -> Result<Self, String> {
        let chu = |k: &str| v.get(k).and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty());
        let ma = chu("nha_cung_cap").unwrap_or("gemini").to_string();
        let (nha, ten) = match CAC_NHA.iter().find(|(m, ..)| *m == ma) {
            Some((_, n, ten)) => (*n, ten.to_string()),
            None if ma.strip_prefix("custom:").is_some_and(|i| (1..=40).contains(&i.len()) && i.chars().all(|c| c.is_ascii_alphanumeric() || "_-".contains(c))) => {
                (Nha::Custom, format!("Máy chủ ảnh «{}»", &ma["custom:".len()..]))
            }
            None if ma == "flow" => return Err("Google Flow chỉ chạy được khi vượt CAPTCHA nên bản này không hỗ trợ. Hãy chọn «gemini» với khoá API.".into()),
            None if ma == "stability_ai" => return Err("Stability AI đã đóng API ảnh từ 10/12/2026. Hãy chọn nơi khác.".into()),
            None => return Err(format!("Nhà cung cấp ảnh phải là một trong: {}, custom:<tên tự đặt>.", CAC_NHA.iter().map(|x| x.0).collect::<Vec<_>>().join(", "))),
        };
        let khai = chu("base_url");
        let hop_le = |s: &str| chuan_hoa_base_xai(s, "").ok_or("Địa chỉ máy chủ phải là http(s)://tên-máy, không kèm tài khoản hay mật khẩu.".to_string());
        let base_url = match nha {
            Nha::Custom => Some(hop_le(khai.ok_or("Máy chủ tự khai cần «Địa chỉ máy chủ».")?)?),
            Nha::SdWebui => Some(hop_le(khai.ok_or("Cần «Địa chỉ máy chủ» của máy chạy Stable Diffusion WebUI, ví dụ http://192.168.1.10:7860.")?)?.trim_end_matches("/v1").to_string()),
            Nha::Gemini => khai.map(|b| hop_le(b.trim_end_matches('/').trim_end_matches("/v1beta"))).transpose()?.map(|b| b.trim_end_matches("/v1").to_string()),
            _ => None,
        };
        let account_id = chu("account_id").unwrap_or("").to_string();
        if nha == Nha::Cloudflare && (account_id.len() != 32 || !account_id.bytes().all(|b| b.is_ascii_hexdigit())) {
            return Err("Cloudflare cần «ID tài khoản» gồm 32 ký tự (trang Workers & Pages → Overview).".into());
        }
        let mut khoa = khoa_trong(v);
        if khoa.is_empty() {
            if !matches!(nha, Nha::SdWebui | Nha::Custom) {
                return Err(format!("Chưa nhập khoá API của {ten} (khoá đã lưu của nơi khác không dùng lại được)."));
            }
            khoa.push(String::new());
        }
        Ok(Self {
            nha,
            ma,
            ten,
            base_url,
            goc_thu: chu("goc_thu").filter(|_| cau_hinh.cho_phep_loopback).map(str::to_string),
            account_id,
            khoa,
            cho_phep_loopback: cau_hinh.cho_phep_loopback,
            // `het_gio_giay` chưa khai ở tầng kiểm cấu hình nên bị từ chối 400
            // trước khi tới đây; dùng `goc_thu` (trường ẩn chỉ bộ kiểm thử đặt
            // được, đã khai sẵn) làm dấu rút hạn xuống 1 giây cho máy custom
            // để thử đường hết hạn, cấu hình thật không có trường này.
            het_gio: if nha == Nha::Custom && cau_hinh.cho_phep_loopback && chu("goc_thu").is_some() {
                Duration::from_secs(1)
            } else {
                Duration::from_secs(cau_hinh.phan_hoi_toi_da_giay)
            },
            tran_byte: cau_hinh.phan_hoi_toi_da_bytes(),
        })
    }
}

fn dung(cau_hinh: &CauHinh, v: &Map<String, Value>) -> Result<Arc<AnhAi>, String> {
    let cfg = CauHinhAnh::doc(cau_hinh, v)?;
    let dong_thoi = match v.get("dong_thoi_toi_da").map(|x| x.as_str().map_or_else(|| x.to_string(), |s| s.trim().to_string())) {
        None => 6,
        Some(s) if s.is_empty() || s == "null" => 6,
        Some(s) => s.parse::<usize>().ok().filter(|n| (1..=20).contains(n)).ok_or("Số tác vụ chạy đồng thời phải là số nguyên 1–20.")?,
    };
    Ok(Arc::new_cyclic(|w| AnhAi { cfg, cho: Semaphore::new(dong_thoi), tt: Mutex::default(), tu_than: w.clone() }))
}

/// Dựng từ cấu hình đã lưu lúc khởi động.
pub fn tu_dia(cau_hinh: &CauHinh, v: &Map<String, Value>) -> Result<Arc<dyn NhaCungCapChat>, String> {
    let m = dung(cau_hinh, v)?;
    m.lay_models_nen();
    Ok(m)
}

/// Kiểm lúc cài: gọi thật bằng từng khoá, câu hỏi không tốn tiền. `cu` là cấu hình đang lưu.
/// `khoa_tu_go` là khoá quản trị tự gõ trong thân yêu cầu (không tính «giu»),
/// vì tới đây khoá đã lưu đã trộn vào `moi` nên không đoán lại được.
pub async fn kiem(cau_hinh: &CauHinh, cu: &Map<String, Value>, moi: &Map<String, Value>, khoa_tu_go: &[String]) -> KetQuaKiem {
    let mut tung_khoa = Vec::new();
    let khoa_cu = khoa_trong(cu);
    // Nơi nhận khoá là nhà cung cấp kèm địa chỉ máy chủ thực sự dùng,
    // chuẩn hoá như CauHinhAnh::doc: thiếu nhà cung cấp là gemini mặc
    // định, gemini/sdwebui cũng nhận base_url nên đổi proxy của chúng
    // là đổi nơi. Chỉ đổi tên tự đặt của cùng một máy tự khai thì khoá
    // vẫn là của máy đó.
    let noi = |v: &Map<String, Value>| -> (String, Option<String>) {
        let chu = |k: &str| v.get(k).and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty());
        let ma = chu("nha_cung_cap").unwrap_or("gemini").to_string();
        let khai = chu("base_url");
        let dc = match ma.as_str() {
            "gemini" => khai.map(|b| {
                chuan_hoa_base_xai(b.trim_end_matches('/').trim_end_matches("/v1beta"), "")
                    .map(|b| b.trim_end_matches("/v1").to_string())
                    .unwrap_or_else(|| b.to_string())
            }),
            "sdwebui" => khai.map(|b| {
                chuan_hoa_base_xai(b, "")
                    .map(|b| b.trim_end_matches("/v1").to_string())
                    .unwrap_or_else(|| b.to_string())
            }),
            m if m.starts_with("custom:") => {
                khai.map(|b| chuan_hoa_base_xai(b, "").unwrap_or_else(|| b.to_string()))
            }
            _ => None,
        };
        (ma, dc)
    };
    let (ma_cu, dc_cu) = noi(cu);
    let (ma_moi, dc_moi) = noi(moi);
    let cung_may = ma_cu.starts_with("custom:")
        && ma_moi.starts_with("custom:")
        && dc_cu.is_some()
        && dc_cu == dc_moi;
    let doi_nha = !cung_may && (ma_cu != ma_moi || dc_cu != dc_moi);
    let mut moi = moi.clone();
    let mut khoa = khoa_trong(&moi);
    if doi_nha {
        // Đổi nơi cung cấp hoặc đổi địa chỉ: chỉ giữ khoá quản trị tự gõ
        // (kể cả gõ lại đúng khoá cũ), bỏ mọi khoá còn lại để khoá của
        // nơi cũ không bị gửi sang nơi mới. Máy tự khai không còn khoá
        // nào thì vẫn kiểm không kèm khoá ở dưới.
        khoa.retain(|k| khoa_tu_go.contains(k));
    }
    moi.insert("api_key".into(), json!(""));
    moi.insert("api_keys".into(), json!(khoa));
    let kq = async {
        let m = dung(cau_hinh, &moi)?;
        let (mut giu, mut co_khoa_chay) = (Vec::new(), false);
        for k in &m.cfg.khoa {
            let luc = Instant::now();
            let loi = Phien { m: &m, khoa: k }.kiem_khoa().await.err();
            co_khoa_chay |= loi.is_none();
            if !k.is_empty() && (loi.is_none() || (!doi_nha && khoa_cu.contains(k))) {
                giu.push(k.clone());
            }
            tung_khoa.push(json!({"khoa": nhan_khoa(k), "ok": loi.is_none(), "do_tre_ms": luc.elapsed().as_millis() as u64, "loi": loi}));
        }
        if !co_khoa_chay {
            return Err(match tung_khoa.as_slice() {
                [mot] => mot["loi"].as_str().unwrap_or("Không kiểm được.").to_string(),
                _ => format!("Không khoá {} nào gọi được. Xem lý do ở từng khoá.", m.cfg.ten),
            });
        }
        moi.insert("api_keys".into(), json!(giu));
        let ghep = Map::from_iter([("api_key".to_string(), json!("")), ("api_keys".to_string(), json!(giu))]);
        Ok((tu_dia(cau_hinh, &moi)?, ghep))
    }
    .await;
    KetQuaKiem { tung_khoa, kq }
}

impl AnhAi {
    fn khoa_tt(&self) -> MutexGuard<'_, TrangThai> {
        self.tt.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn doc_dem(&self, url: &str) -> Option<Arc<Value>> {
        self.khoa_tt().dem.get(url).filter(|(luc, _)| luc.elapsed().as_secs() < DEM_GIAY).map(|(_, v)| v.clone())
    }

    fn xoa_dem(&self, url: &str) {
        self.khoa_tt().dem.remove(url);
    }

    fn ghi_dem(&self, url: &str, v: Value) -> Arc<Value> {
        let v = Arc::new(v);
        let mut tt = self.khoa_tt();
        if tt.dem.len() >= DEM_MUC {
            tt.dem.clear();
        }
        tt.dem.insert(url.to_string(), (Instant::now(), v.clone()));
        v
    }

    /// Làm mới danh sách model ở nền. Lấy hỏng thì giữ danh sách cũ.
    fn lay_models_nen(&self) {
        let (Ok(rt), Some(me)) = (tokio::runtime::Handle::try_current(), self.tu_than.upgrade()) else { return };
        if std::mem::replace(&mut self.khoa_tt().dang_lay_models, true) {
            return;
        }
        rt.spawn(async move {
            // Lấy danh sách model không được ăn lượt xoay khoá của lượt vẽ kế tiếp.
            let mut cac_khoa: Vec<String> = {
                let (now, tt) = (bay_gio(), me.khoa_tt());
                me.cfg.khoa.iter().filter(|k| tt.nghi.get(*k).is_none_or(|(het, _)| *het <= now)).cloned().collect()
            };
            if cac_khoa.is_empty() {
                // Mọi khoá đang nghỉ vẫn thử danh mục công khai bằng khoá rỗng.
                cac_khoa.push(String::new());
            }
            let ma_nha = me.cfg.ma.clone();
            let doi = |ds: Vec<(String, bool)>| -> Vec<ThongTinModel> {
                ds.into_iter()
                    .map(|(ten, sua)| ThongTinModel {
                        id: format!("{ma_nha}/{ten}"),
                        nhan: None,
                        kha_nang: if sua { vec!["anh".into(), "anh_sua".into()] } else { vec!["anh".into()] },
                    })
                    .collect()
            };
            let mut mot_phan: Option<Vec<ThongTinModel>> = None;
            let mut day_du = false;
            for khoa in cac_khoa {
                let (ds, loi) = match (Phien { m: &me, khoa: &khoa }).models().await {
                    Ok(kq) => kq,
                    Err(LoiNha::Khoa { .. } | LoiNha::Chan403 { .. }) => continue,
                    Err(_) => break,
                };
                if let Some(loi) = loi {
                    // Lấy được một phần: giữ lại, khoá hỏng thì thử khoá kế
                    // để lấy đủ, lỗi khác thì dừng và công bố phần đã có.
                    if mot_phan.is_none() {
                        mot_phan = Some(doi(ds));
                    }
                    if matches!(loi, LoiNha::Khoa { .. } | LoiNha::Chan403 { .. }) {
                        continue;
                    }
                    break;
                }
                let ds = doi(ds);
                let mut tt = me.khoa_tt();
                let giu_cu = ds.is_empty() && tt.models.as_ref().is_some_and(|(_, cu)| !cu.is_empty());
                if !giu_cu {
                    tt.models = Some((Instant::now(), ds));
                }
                drop(tt);
                day_du = true;
                break;
            }
            if !day_du && let Some(ds) = mot_phan {
                // Chưa có danh sách cũ thì công bố phần lấy được, nhưng
                // không ghi mốc thành công đầy đủ để lượt sau lấy lại.
                let mut tt = me.khoa_tt();
                if tt.models.as_ref().is_none_or(|(_, cu)| cu.is_empty()) {
                    let moc = Instant::now()
                        .checked_sub(Duration::from_secs(DEM_GIAY + 1))
                        .unwrap_or_else(Instant::now);
                    tt.models = Some((moc, ds));
                }
            }
            me.khoa_tt().dang_lay_models = false;
        });
    }

    /// Các khoá không nghỉ, bắt đầu từ khoá kế khoá dùng lần trước.
    fn cac_khoa(&self) -> Vec<String> {
        let (now, n) = (bay_gio(), self.cfg.khoa.len());
        let mut tt = self.khoa_tt();
        let dau = tt.vi_tri % n;
        tt.vi_tri = (dau + 1) % n;
        (0..n).map(|i| self.cfg.khoa[(dau + i) % n].clone()).filter(|k| tt.nghi.get(k).is_none_or(|(het, _)| *het <= now)).collect()
    }

    /// Mọi khoá đang nghỉ: nói lý do của khoá được dùng lại sớm nhất.
    fn loi_het_khoa(&self) -> LoiApi {
        let now = bay_gio();
        let som = self.khoa_tt().nghi.values().copied().filter(|x| x.0 > now).min_by(|a, b| a.0.total_cmp(&b.0));
        let (het, ma) = som.unwrap_or((now, 429));
        let con = (het - now).ceil().max(1.0) as u64;
        let ten = &self.cfg.ten;
        let (tra, loai, cau, code) = match ma {
            429 => (429, "rate_limit_error", format!("{ten} đang giới hạn số lượt. Thử lại sau {con} giây."), "rate_limit_exceeded"),
            402 => (429, "insufficient_quota", format!("Tài khoản {ten} đã hết tiền."), "insufficient_quota"),
            _ => (502, "api_error", format!("{ten} không nhận khoá API (HTTP {ma}). Kiểm lại khoá ở trang Module."), "upstream_key_rejected"),
        };
        LoiApi::new(tra, cau, Some(loai), Some(code)).voi_tieu_de("Retry-After", con.to_string())
    }

    async fn ve_mot_luot(&self, yc: &YeuCau, chon_kich: bool, da_tai: &mut Vec<Vec<u8>>) -> Result<(Vec<Vec<u8>>, Option<LoiApi>), LoiApi> {
        // Khoá nhận 403 không mã trong lượt này: chưa ghi nghỉ, chờ biết khoá khác vẽ được không.
        let mut nghi_403: Vec<(String, f64)> = Vec::new();
        let mut loi_403: Option<LoiApi> = None;
        let mut co_khoa_nghi = false;
        for khoa in self.cac_khoa() {
            match (Phien { m: self, khoa: &khoa }).ve(yc, chon_kich, da_tai).await {
                Ok(anh) => {
                    let mut tt = self.khoa_tt();
                    tt.nghi.remove(&khoa);
                    for (k, nghi) in nghi_403 {
                        tracing::warn!(module = ID, khoa = %nhan_khoa(&k), "khoá ảnh tạm nghỉ (403 trong khi khoá khác vẽ được)");
                        tt.nghi.insert(k, (bay_gio() + nghi, 403));
                    }
                    return Ok((anh, None));
                }
                Err(LoiNha::MotPhan { anh, loi }) => {
                    // Khoá này đã vẽ được một phần: khoá 403 trước đó cũng ghi nghỉ như nhánh Ok.
                    let mut tt = self.khoa_tt();
                    tt.nghi.remove(&khoa);
                    for (k, nghi) in nghi_403 {
                        tt.nghi.insert(k, (bay_gio() + nghi, 403));
                    }
                    return Ok((anh, Some(loi)));
                }
                Err(LoiNha::Dung(e)) => return Err(e),
                Err(LoiNha::Chan403 { loi, nghi }) => {
                    nghi_403.push((khoa, nghi));
                    loi_403 = Some(loi);
                }
                Err(LoiNha::Khoa { ma, nghi }) => {
                    tracing::warn!(module = ID, khoa = %nhan_khoa(&khoa), ma, nghi, "khoá ảnh tạm nghỉ");
                    self.khoa_tt().nghi.insert(khoa, (bay_gio() + nghi, ma));
                    co_khoa_nghi = true;
                }
            }
        }
        // Mọi khoá thử đều 403 không mã: trả nguyên văn nơi cung cấp, không ai bị ghi. Có khoá nghỉ vì lý do khác thì nói lý do đó.
        match loi_403 {
            Some(l) if !co_khoa_nghi => Err(l),
            _ => Err(self.loi_het_khoa()),
        }
    }

    async fn ve(&self, mut yc: YeuCau, chon_kich: bool) -> Result<PhanHoiTho, LoiApi> {
        let _cho = self.cho.try_acquire().map_err(|_| {
            LoiApi::new(429, "Đang vẽ quá nhiều ảnh cùng lúc. Thử lại sau ít giây.", Some("rate_limit_error"), Some("too_many_image_jobs")).voi_tieu_de("Retry-After", "5".to_string())
        })?;
        let tong = yc.so as usize;
        let mut anh: Vec<Vec<u8>> = Vec::new();
        let mut thieu = None;
        let het = tokio::time::Instant::now() + self.cfg.het_gio;
        while anh.len() < tong {
            yc.so = (tong - anh.len()) as u32;
            // Giữ ảnh ngoài lượt bị huỷ khi hết hạn, không rút ngắn thời gian tải.
            let mut da_tai = Vec::new();
            let kq = match tokio::time::timeout_at(het, self.ve_mot_luot(&yc, chon_kich, &mut da_tai)).await {
                Ok(kq) => kq,
                Err(_) => {
                    anh.extend(da_tai);
                    Err(LoiApi::new(504, format!("{} vẽ quá {} giây chưa xong.", self.cfg.ten, self.cfg.het_gio.as_secs()), Some("api_error"), Some("timeout")))
                }
            };
            match kq {
                Ok((moi, _)) if moi.is_empty() && anh.is_empty() => return Err(LoiApi::new(502, format!("{} không trả ảnh nào.", self.cfg.ten), Some("api_error"), Some("no_image"))),
                Ok((moi, _)) if moi.is_empty() => {
                    thieu = Some(format!("Chỉ vẽ được {}/{tong} ảnh: nhà cung cấp không trả thêm ảnh.", anh.len()));
                    break;
                }
                Ok((moi, Some(e))) => {
                    anh.extend(moi);
                    if anh.len() < tong {
                        thieu = Some(format!("Chỉ vẽ được {}/{tong} ảnh: {}", anh.len(), e.thong_diep));
                    }
                    break;
                }
                Ok((moi, None)) => anh.extend(moi),
                Err(e) if anh.is_empty() => return Err(e),
                // Các ảnh đã vẽ đã tính tiền: trả về kèm lời báo thiếu nếu chưa đủ số ảnh.
                Err(e) => {
                    if anh.len() < tong {
                        thieu = Some(format!("Chỉ vẽ được {}/{tong} ảnh: {}", anh.len(), e.thong_diep));
                    }
                    break;
                }
            }
        }
        anh.truncate(tong);
        Ok(yeu_cau::tra_anh(&anh, yc.tra_url, thieu))
    }
}

impl NhaCungCapChat for AnhAi {
    fn id(&self) -> &str {
        ID
    }

    fn ten(&self) -> &str {
        "Ảnh AI"
    }

    fn tien_to(&self) -> &str {
        TIEN_TO
    }

    fn cung_cap(&self) -> Vec<String> {
        vec!["anh".into(), "anh_sua".into()]
    }

    fn danh_sach_models(&self) -> Vec<ThongTinModel> {
        let (ds, cu) = match &self.khoa_tt().models {
            Some((luc, ds)) => (ds.clone(), luc.elapsed().as_secs() > DEM_GIAY),
            None => (Vec::new(), true),
        };
        if cu {
            self.lay_models_nen();
        }
        ds
    }

    fn chat<'a>(&'a self, _than: &'a Value, _stream: bool) -> BoxFutureChat<'a> {
        Box::pin(async { Err(yeu_cau::sai("Module này chỉ tạo ảnh. Gọi /v1/images/generations hoặc /v1/images/edits.", "capability_not_supported")) })
    }

    fn goi_kha_nang<'a>(&'a self, _kha_nang: &'a str, than: &'a Value) -> BoxFutureTho<'a> {
        Box::pin(async move {
            let yc = yeu_cau::tu_json(than, TIEN_TO, &self.cfg.ma)?;
            let chon_kich = yc.kich.is_some() && than["size"].as_str().is_some_and(|s| !s.trim().is_empty() && s.trim() != "auto");
            self.ve(yc, chon_kich).await
        })
    }

    fn goi_kha_nang_tep<'a>(&'a self, _kha_nang: &'a str, yc: &'a YeuCauTep) -> BoxFutureTho<'a> {
        Box::pin(async move {
            let yc = yeu_cau::tu_tep(yc, TIEN_TO, &self.cfg.ma)?;
            let chon_kich = yc.kich.is_some();
            self.ve(yc, chon_kich).await
        })
    }

    fn trang_thai_suc_khoe(&self) -> Option<Value> {
        let now = bay_gio();
        let tt = self.khoa_tt();
        let khoa: Vec<Value> = self
            .cfg
            .khoa
            .iter()
            .map(|k| {
                let nghi = tt.nghi.get(k).filter(|x| x.0 > now);
                json!({"khoa": nhan_khoa(k), "dang_nghi": nghi.is_some(), "nghi_con_giay": nghi.map_or(0, |x| (x.0 - now).ceil() as i64), "ma_nghi": nghi.map(|x| x.1)})
            })
            .collect();
        Some(json!({"nha_cung_cap": self.cfg.ma, "khoa": khoa, "so_model": tt.models.as_ref().map(|x| x.1.len())}))
    }
}
