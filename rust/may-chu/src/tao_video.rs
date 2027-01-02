//! Tạo video: `POST /v1/videos`, hỏi trạng thái ở `GET /v1/videos/{mã}`, tải ở `GET /v1/videos/{mã}/content`.
//!
//! Gửi xong nhận mã ngay, máy chủ làm nền: nhờ nhà cung cấp bằng khả năng `video` (trả trọn tệp), rồi cất tệp vào `<data>/video/<mã>`.
//! Mã trả khách là `<tiền tố module>:<mã>`. Chỉ người đã tạo hỏi và tải được; mã của người khác trả 404 như mã không có.
//! Video tự xoá sau hai ngày; mỗi người giữ tối đa [`GIU_TOI_DA`] video, quá thì bỏ video cũ nhất đã xong.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex, PoisonError};
use std::time::Duration;

use axum::Json;
use axum::body::to_bytes;
use axum::extract::{Path as DuongDan, Request, State};
use axum::http::{Method, header};
use axum::response::{IntoResponse, Response};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as B64;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::AppState;
use crate::anh_ai::yeu_cau::{AnhVao, kieu_anh};
use crate::kho;
use crate::kho_web::{ghi_nguyen_tu, la_dang_token, sinh_token};
use crate::loi::LoiApi;
use crate::thoi_gian::unix_now_secs;
use crate::tuyen::{YeuCauJson, doc_yeu_cau_json, kiem_tra_content_length, xac_thuc_va_giu_cho};
use crate::v1_khac::{chon_va_kiem, loi_chua_port};
use crate::xac_thuc::{DanhTinh, LoaiNguoiGoi, kiem_tra_pham_vi};
use crate::yeu_cau_tep::{doc as doc_multipart, la_multipart};

/// Mã khả năng của nhà cung cấp làm được video.
pub const VIDEO: &str = "video";
const DUONG: &str = "/v1/videos";
const SO: &str = "video.json";
const TEP: &str = "video.mp4";
const HAN_GIU: i64 = 2 * 86_400;
const HAN_CHAY: Duration = Duration::from_secs(15 * 60);
const DANG_CHAY_TOI_DA: usize = 3;
const GIU_TOI_DA: usize = 20;
const PROMPT_TOI_DA: usize = 8000;
/// Trần một tệp video tải về từ nhà cung cấp.
pub const VIDEO_TOI_DA_MB: usize = 200;

/// Lần khởi động này. Video dở dang mang số khác là của lần chạy trước, không còn ai làm tiếp.
static LAN_CHAY: LazyLock<String> = LazyLock::new(sinh_token);
static KHOA: Mutex<()> = Mutex::new(());
/// Trạng thái cuối chưa ghi được xuống đĩa (đĩa đầy…): giữ trong bộ nhớ để hỏi trạng thái, tải và đếm lượt đang chạy vẫn đúng.
static DA_XONG: LazyLock<Mutex<HashMap<(PathBuf, String), Video>>> = LazyLock::new(|| Mutex::new(HashMap::new()));

// ── Yêu cầu, cho nhà cung cấp đọc ──

pub struct YeuCauVideo {
    pub prompt: String,
    /// Rộng chia cao, khi khách có xin khung hình.
    pub ti_le: Option<f64>,
    /// Ảnh mở đầu.
    pub anh: Option<AnhVao>,
}

fn sai(tin: impl Into<String>, ma: &'static str) -> LoiApi {
    LoiApi::new(400, tin.into(), Some("invalid_request_error"), Some(ma))
}

/// `16:9` hoặc `1280x720`.
fn doc_ti_le(than: &Value) -> Result<Option<f64>, LoiApi> {
    let Some(s) = ["aspect_ratio", "size"].iter().find_map(|k| than[*k].as_str()).map(str::trim).filter(|s| !matches!(*s, "" | "auto")) else {
        return Ok(None);
    };
    s.split_once([':', 'x'])
        .and_then(|(r, c)| Some((r.trim().parse::<u32>().ok()?, c.trim().parse::<u32>().ok()?)))
        .filter(|(r, c)| (1..=8192).contains(r) && (1..=8192).contains(c))
        .map(|(r, c)| Some(f64::from(r) / f64::from(c)))
        .ok_or_else(|| sai("Khung hình phải dạng «16:9» ở «aspect_ratio» hoặc «1280x720» ở «size».", "invalid_size"))
}

/// Ảnh mở đầu nằm ở `input_reference` (chuẩn OpenAI) hoặc `image`, dạng data URL.
fn doc_anh(than: &Value) -> Result<Option<AnhVao>, LoiApi> {
    let Some(v) = ["input_reference", "image"].iter().map(|k| &than[*k]).find(|v| !v.is_null()) else { return Ok(None) };
    let v = if v.is_object() { &v["image_url"] } else { v };
    v.as_str()
        .and_then(|s| s.strip_prefix("data:")?.split_once(";base64,"))
        .and_then(|(_, b)| B64.decode(b.trim()).ok())
        .and_then(|b| Some(AnhVao { kieu: kieu_anh(&b)?, du_lieu: b }))
        .map(Some)
        .ok_or_else(|| sai("Ảnh mở đầu phải là PNG, JPEG hoặc WebP dạng data URL («data:image/png;base64,…»), hoặc gửi tệp «input_reference».", "invalid_image"))
}

impl YeuCauVideo {
    pub fn tu(than: &Value) -> Result<Self, LoiApi> {
        let prompt = than["prompt"].as_str().map(str::trim).filter(|p| !p.is_empty()).ok_or_else(|| sai("Thiếu «prompt» (chuỗi khác rỗng).", "missing_prompt"))?;
        if prompt.chars().count() > PROMPT_TOI_DA {
            return Err(sai(format!("«prompt» dài quá {PROMPT_TOI_DA} ký tự."), "prompt_too_long"));
        }
        Ok(Self { prompt: prompt.to_string(), ti_le: doc_ti_le(than)?, anh: doc_anh(than)? })
    }
}

// ── Sổ ──

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum TrangThai {
    InProgress,
    Completed,
    Failed,
}

#[derive(Clone, Serialize, Deserialize)]
struct Video {
    ma: String,
    tien_to: String,
    /// Mã module, để kiểm lại phạm vi khoá theo module lúc hỏi và tải.
    module: String,
    chu: String,
    model: String,
    trang_thai: TrangThai,
    lan_chay: String,
    tao: i64,
    #[serde(default)]
    xong: Option<i64>,
    #[serde(default)]
    kieu: Option<String>,
    /// (mã lỗi, lời báo)
    #[serde(default)]
    loi: Option<(String, String)>,
}

impl Video {
    fn json(&self) -> Value {
        let mut v = json!({
            "id": format!("{}:{}", self.tien_to, self.ma), "object": "video", "model": self.model, "status": self.trang_thai,
            "created_at": self.tao, "completed_at": self.xong, "expires_at": self.tao + HAN_GIU, "error": null,
        });
        if self.trang_thai == TrangThai::Completed {
            v["progress"] = json!(100);
        }
        if let Some((ma, tin)) = &self.loi {
            v["error"] = json!({"code": ma, "message": tin});
        }
        v
    }
}

fn kho_video(state: &AppState) -> PathBuf {
    state.cau_hinh.data_dir.join("video")
}

fn loi_ghi(e: &dyn std::fmt::Display) -> LoiApi {
    tracing::error!(loi = %e, "không ghi được kho video");
    LoiApi::new(503, "Không ghi được vào kho dữ liệu.", Some("server_error"), Some("store_unwritable"))
}

fn ghi_thu(goc: &Path, v: &Video) -> Result<(), String> {
    ghi_nguyen_tu(&goc.join(&v.ma).join(SO), &serde_json::to_vec(v).unwrap_or_default()).map_err(|e| e.to_string())
}

fn ghi(goc: &Path, v: &Video) -> Result<(), LoiApi> {
    ghi_thu(goc, v).map_err(|e| loi_ghi(&e))
}

/// Ghi trạng thái cuối: thử lại vài lần, vẫn không được thì giữ trong bộ nhớ thay vì để sổ mãi ghi đang chạy.
/// Ghi và đệm cùng dưới KHOA với dọn cũ, để bản đệm không ghi lại video vừa bị dọn.
async fn ghi_cuoi(goc: &Path, v: &Video, lan_thu: u32, nghi: Duration) {
    let khoa_dem = (goc.to_path_buf(), v.ma.clone());
    let mut loi_cuoi = String::new();
    for lan in 0..lan_thu.max(1) {
        let kq = {
            let _khoa = KHOA.lock().unwrap_or_else(PoisonError::into_inner);
            let kq = ghi_thu(goc, v);
            if kq.is_ok() {
                DA_XONG.lock().unwrap_or_else(PoisonError::into_inner).remove(&khoa_dem);
            }
            kq
        };
        match kq {
            Ok(()) => return,
            Err(e) => loi_cuoi = e,
        }
        if lan + 1 < lan_thu {
            tokio::time::sleep(nghi).await;
        }
    }
    let _khoa = KHOA.lock().unwrap_or_else(PoisonError::into_inner);
    if ghi_thu(goc, v).is_ok() {
        DA_XONG.lock().unwrap_or_else(PoisonError::into_inner).remove(&khoa_dem);
        return;
    }
    tracing::error!(ma = %v.ma, loi = %loi_cuoi, "không ghi được trạng thái cuối của video, giữ trong bộ nhớ");
    DA_XONG.lock().unwrap_or_else(PoisonError::into_inner).insert(khoa_dem, v.clone());
}

/// Ghi sổ cho video mới xong mới xoá video cũ quá hạn giữ: ghi hỏng thì không mất video cũ.
/// Người gọi phải giữ KHOA (như `tao`), để dọn cũ không xen với `doc` ghi lại bản đệm.
fn ghi_va_don_cu(goc: &Path, ds: &[Video], v: &Video) -> Result<(), LoiApi> {
    ghi(goc, v)?;
    for cu in ds.iter().filter(|x| x.trang_thai != TrangThai::InProgress).take((ds.len() + 1).saturating_sub(GIU_TOI_DA)) {
        if std::fs::remove_dir_all(goc.join(&cu.ma)).is_ok() {
            DA_XONG.lock().unwrap_or_else(PoisonError::into_inner).remove(&(goc.to_path_buf(), cu.ma.clone()));
        }
    }
    Ok(())
}

/// Lỗi khi xin tải nội dung: hỏng hẳn thì báo nguyên nhân đã lưu, đang làm mới bảo chờ.
fn loi_noi_dung(v: &Video) -> Option<LoiApi> {
    match v.trang_thai {
        TrangThai::Completed if v.kieu.is_some() => None,
        TrangThai::Completed => Some(LoiApi::new(409, "Video đã xong nhưng thiếu thông tin nội dung.", Some("invalid_request_error"), Some("video_failed"))),
        TrangThai::Failed => {
            let tin = v.loi.as_ref().map_or_else(|| "Video tạo không thành công.".to_string(), |(_, tin)| tin.clone());
            Some(LoiApi::new(409, tin, Some("invalid_request_error"), Some("video_failed")))
        }
        _ => Some(LoiApi::new(409, "Video chưa có nội dung. Hỏi trạng thái tới khi «completed» rồi tải.", Some("invalid_request_error"), Some("video_not_ready"))),
    }
}

fn loi_doc_tep(e: &std::io::Error) -> LoiApi {
    if e.kind() == std::io::ErrorKind::NotFound {
        LoiApi::new(404, "Tệp video không còn.", Some("invalid_request_error"), Some("video_not_found"))
    } else {
        tracing::error!(loi = %e, "không đọc được tệp video");
        LoiApi::new(503, "Không đọc được tệp video. Hãy thử lại sau.", Some("server_error"), Some("store_unreadable"))
    }
}

/// Đọc một video còn hạn; `ma` phải là tên đã kiểm dạng. Video dở dang của lần chạy trước được chốt là hỏng.
/// Cùng KHOA với dọn cũ: bản đệm lấy ra không thể ghi lại video vừa bị dọn.
fn doc(goc: &Path, ma: &str) -> Option<Video> {
    let _khoa = KHOA.lock().unwrap_or_else(PoisonError::into_inner);
    doc_trong_khoa(goc, ma)
}

/// Như `doc`, cho nơi đã giữ KHOA (`tao` qua `cua`).
fn doc_trong_khoa(goc: &Path, ma: &str) -> Option<Video> {
    let khoa_dem = (goc.to_path_buf(), ma.to_string());
    // Lấy ra trước: để khoá trong điều kiện `if let` thì khoá sống hết khối, lần khoá bên trong tự chờ chính nó.
    let chua_ghi = DA_XONG.lock().unwrap_or_else(PoisonError::into_inner).get(&khoa_dem).cloned();
    if let Some(v) = chua_ghi {
        if v.tao + HAN_GIU < unix_now_secs() {
            DA_XONG.lock().unwrap_or_else(PoisonError::into_inner).remove(&khoa_dem);
            let _ = std::fs::remove_dir_all(goc.join(ma));
            return None;
        }
        // Đĩa ghi lại được thì chốt xuống sổ và thôi giữ trong bộ nhớ.
        if ghi_thu(goc, &v).is_ok() {
            DA_XONG.lock().unwrap_or_else(PoisonError::into_inner).remove(&khoa_dem);
        }
        return Some(v);
    }
    let mut v: Video = serde_json::from_slice(&std::fs::read(goc.join(ma).join(SO)).ok()?).ok()?;
    if v.tao + HAN_GIU < unix_now_secs() {
        let _ = std::fs::remove_dir_all(goc.join(ma));
        return None;
    }
    if v.trang_thai == TrangThai::InProgress && v.lan_chay != *LAN_CHAY {
        v.trang_thai = TrangThai::Failed;
        v.loi = Some(("server_restarted".into(), "Máy chủ khởi động lại khi đang làm. Hãy gửi lại yêu cầu.".into()));
        let _ = ghi(goc, &v);
    }
    Some(v)
}

/// Mọi video còn hạn của `chu`, cũ nhất trước; đọc tới đâu dọn video hết hạn tới đó.
/// Người gọi phải giữ KHOA (như `tao`).
fn cua(goc: &Path, chu: &str) -> Vec<Video> {
    let mut ds: Vec<Video> = std::fs::read_dir(goc).into_iter().flatten().flatten()
        .filter_map(|e| e.file_name().into_string().ok()).filter(|t| la_dang_token(t))
        .filter_map(|ma| doc_trong_khoa(goc, &ma)).filter(|v| v.chu == chu).collect();
    ds.sort_by_key(|v| v.tao);
    ds
}

fn chu_cua(d: &DanhTinh) -> String {
    format!("{}:{}", if d.loai == LoaiNguoiGoi::QuanTri { "quan_tri" } else { "khach" }, d.id)
}

/// Trần đồng thời của khoá khách thấp hơn thì theo trần ấy. Không giữ chỗ đồng thời suốt lúc làm nền vì hỏi trạng thái
/// cũng cần một chỗ: khoá chỉ có một chỗ sẽ không bao giờ hỏi được video của mình.
fn tran_dang_chay(loai: &LoaiNguoiGoi, khach_dong_thoi: Option<usize>) -> usize {
    khach_dong_thoi.filter(|_| *loai != LoaiNguoiGoi::QuanTri).map_or(DANG_CHAY_TOI_DA, |t| t.min(DANG_CHAY_TOI_DA))
}

// ── Các đường ──

fn tra(kq: Result<Response, LoiApi>) -> Response {
    let mut r = kq.unwrap_or_else(LoiApi::into_response);
    r.headers_mut().insert(header::CACHE_CONTROL, header::HeaderValue::from_static("private, no-store"));
    r
}

pub async fn v1_tao(State(state): State<AppState>, req: Request) -> Response {
    tra(tao(&state, req).await.map(|v| Json(v).into_response()))
}

pub async fn v1_trang_thai(State(state): State<AppState>, DuongDan(ma): DuongDan<String>, req: Request) -> Response {
    tra(tim(&state, &ma, "video_trang_thai", &req).map(|v| Json(v.json()).into_response()))
}

pub async fn v1_noi_dung(State(state): State<AppState>, DuongDan(ma): DuongDan<String>, req: Request) -> Response {
    let v = tim(&state, &ma, "video_noi_dung", &req);
    drop(req);
    tra(match v {
        Ok(v) => noi_dung(&state, v).await,
        Err(e) => Err(e),
    })
}

fn tim(state: &AppState, ma: &str, viec: &str, req: &Request) -> Result<Video, LoiApi> {
    let (danh_tinh, _giu) = xac_thuc_va_giu_cho(state, req)?;
    if *req.method() != Method::GET {
        return Err(LoiApi::new(405, "Đường này chỉ nhận GET.", None, Some("method_not_allowed")).voi_tieu_de("Allow", "GET"));
    }
    let mut snap = kho::nap_snapshot_va_model(&state.cau_hinh.data_dir);
    state.nha_cung_cap.gop_vao_snapshot(&mut snap);
    kiem_tra_pham_vi(&danh_tinh, &[VIDEO, viec], None, Some(&snap))?;
    let v = ma
        .rsplit_once(':')
        .filter(|(_, trong)| la_dang_token(trong))
        .and_then(|(tien_to, trong)| doc(&kho_video(state), trong).filter(|v| v.tien_to == tien_to))
        .filter(|v| v.chu == chu_cua(&danh_tinh))
        .ok_or_else(|| LoiApi::new(404, "Không có video này, hoặc video đã hết hạn.", Some("invalid_request_error"), Some("video_not_found")))?;
    kiem_tra_pham_vi(&danh_tinh, &[VIDEO, viec], Some(&v.module), Some(&snap))?;
    Ok(v)
}

async fn noi_dung(state: &AppState, v: Video) -> Result<Response, LoiApi> {
    if let Some(e) = loi_noi_dung(&v) {
        return Err(e);
    }
    let kieu = v.kieu.clone().unwrap_or_default();
    let b = tokio::fs::read(kho_video(state).join(&v.ma).join(TEP)).await.map_err(|e| loi_doc_tep(&e))?;
    Ok(([(header::CONTENT_TYPE, kieu.to_string()), (header::X_CONTENT_TYPE_OPTIONS, "nosniff".into())], b).into_response())
}

/// Thân JSON, hoặc biểu mẫu như SDK openai gửi: trường chữ giữ nguyên, tệp `input_reference` đổi thành data URL.
async fn doc_than(state: &AppState, req: Request) -> Result<YeuCauJson, LoiApi> {
    let pham_vi = &[VIDEO, "video_tao"];
    if !la_multipart(req.headers()) || *req.method() != Method::POST {
        return doc_yeu_cau_json(state, req, DUONG, pham_vi).await;
    }
    let (danh_tinh, giu) = xac_thuc_va_giu_cho(state, &req)?;
    let mut snap = kho::nap_snapshot_va_model(&state.cau_hinh.data_dir);
    state.nha_cung_cap.gop_vao_snapshot(&mut snap);
    kiem_tra_pham_vi(&danh_tinh, pham_vi, None, Some(&snap))?;
    let tran = state.cau_hinh.than_toi_da_bytes();
    kiem_tra_content_length(req.headers(), tran, state.cau_hinh.than_toi_da_mb)?;
    let (dau, than) = req.into_parts();
    let than = to_bytes(than, tran).await.map_err(|_| LoiApi::new(413, format!("Thân yêu cầu vượt trần {} MB.", state.cau_hinh.than_toi_da_mb), None, Some("request_too_large")))?;
    let yc = doc_multipart(&dau.headers, than).await?;
    let mut v: Map<String, Value> = yc.truong.into_iter().map(|(k, c)| (k, Value::String(c))).collect();
    for t in yc.tep {
        if !matches!(t.ten_truong.as_str(), "input_reference" | "image") {
            return Err(sai(format!("Không nhận tệp ở trường «{}»; ảnh mở đầu gửi ở «input_reference».", t.ten_truong), "unexpected_file"));
        }
        let kieu = kieu_anh(&t.du_lieu).ok_or_else(|| sai("Ảnh mở đầu phải là PNG, JPEG hoặc WebP.", "invalid_image"))?;
        v.insert("input_reference".into(), json!(format!("data:{kieu};base64,{}", B64.encode(&t.du_lieu))));
    }
    Ok(YeuCauJson { danh_tinh, giu, snap, headers: dau.headers, than: Value::Object(v) })
}

async fn tao(state: &AppState, req: Request) -> Result<Value, LoiApi> {
    let YeuCauJson { danh_tinh, giu: _giu, snap, mut than, .. } = doc_than(state, req).await?;
    snap.doi_model_trong_than(&mut than);
    let model = than["model"].as_str();
    let (id, tien_to) = chon_va_kiem(&danh_tinh, &snap, &[VIDEO, "video_tao"], "tạo video", DUONG, model)?;
    YeuCauVideo::tu(&than)?;
    let ncc = crate::rieng_tu::cong_ra(state, &id).ok_or_else(|| loi_chua_port(&id))?;

    let (goc, chu) = (kho_video(state), chu_cua(&danh_tinh));
    let mut v = {
        let _khoa = KHOA.lock().unwrap_or_else(PoisonError::into_inner);
        let ds = cua(&goc, &chu);
        let chay = |v: &&Video| v.trang_thai == TrangThai::InProgress;
        let tran = tran_dang_chay(&danh_tinh.loai, state.cau_hinh.khach_dong_thoi);
        if ds.iter().filter(chay).count() >= tran {
            return Err(LoiApi::new(429, format!("Đang tạo {tran} video, chờ xong rồi gửi tiếp."), Some("rate_limit_error"), Some("too_many_videos")));
        }
        let v = Video {
            ma: sinh_token(), tien_to: tien_to.unwrap_or_else(|| id.clone()), module: id, chu, model: model.unwrap_or("").to_string(),
            trang_thai: TrangThai::InProgress, lan_chay: LAN_CHAY.clone(), tao: unix_now_secs(), xong: None, kieu: None, loi: None,
        };
        ghi_va_don_cu(&goc, &ds, &v)?;
        v
    };
    let dau = v.json();
    tokio::spawn(async move {
        let lam = async {
            let ph = ncc.goi_kha_nang(VIDEO, &than).await?;
            if ph.ma != 200 || !ph.kieu.starts_with("video/") {
                return Err(LoiApi::new(502, "Nhà cung cấp không trả về tệp video.", Some("api_error"), Some("no_video")));
            }
            ghi_nguyen_tu(&goc.join(&v.ma).join(TEP), &ph.than).map_err(|e| loi_ghi(&e))?;
            Ok(ph.kieu)
        };
        let kq = tokio::time::timeout(HAN_CHAY, lam).await;
        let kq = kq.unwrap_or_else(|_| Err(LoiApi::new(504, "Quá 15 phút chưa xong nên đã dừng.", Some("api_error"), Some("timeout"))));
        v.xong = Some(unix_now_secs());
        match kq {
            Ok(kieu) => (v.trang_thai, v.kieu) = (TrangThai::Completed, Some(kieu)),
            Err(e) => (v.trang_thai, v.loi) = (TrangThai::Failed, Some((e.code.unwrap_or_else(|| "video_failed".into()).to_string(), e.thong_diep))),
        }
        ghi_cuoi(&goc, &v, 3, Duration::from_millis(200)).await;
    });
    Ok(dau)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn video(trang_thai: TrangThai) -> Video {
        Video {
            ma: sinh_token(), tien_to: "gia".into(), module: "gia".into(), chu: "khach:kh_0".into(), model: "gia/ve".into(),
            trang_thai, lan_chay: LAN_CHAY.clone(), tao: unix_now_secs(), xong: None, kieu: None, loi: None,
        }
    }

    fn thu_muc() -> PathBuf {
        let goc = std::env::temp_dir().join(format!("w2a-video-test-{}", sinh_token()));
        std::fs::create_dir_all(&goc).expect("tạo thư mục tạm");
        goc
    }

    #[tokio::test]
    async fn ghi_cuoi_that_bai_van_doc_duoc_trang_thai_xong() {
        let goc = thu_muc();
        let mut v = video(TrangThai::Completed);
        v.kieu = Some("video/mp4".into());
        let mut cu = v.clone();
        (cu.trang_thai, cu.kieu) = (TrangThai::InProgress, None);
        ghi(&goc, &cu).expect("ghi sổ đang chạy");
        // Chặn ghi sổ cuối như đĩa đầy: video.json thành thư mục thì ghi đè hỏng.
        std::fs::remove_file(goc.join(&v.ma).join(SO)).expect("xoá sổ");
        std::fs::create_dir(goc.join(&v.ma).join(SO)).expect("chặn ghi");
        ghi_cuoi(&goc, &v, 2, Duration::ZERO).await;
        let doc_duoc = doc(&goc, &v.ma).expect("đọc được");
        assert!(doc_duoc.trang_thai == TrangThai::Completed);
        assert_eq!(doc_duoc.kieu.as_deref(), Some("video/mp4"));
        let ds = cua(&goc, &v.chu);
        assert_eq!(ds.len(), 1, "sổ cũ còn đọc được, danh sách không rỗng");
        assert_eq!(ds[0].ma, v.ma);
        assert!(ds[0].trang_thai == TrangThai::Completed, "không còn chiếm chỗ đang chạy");
        // Đĩa ghi lại được: lượt hỏi kế tiếp chốt xuống sổ, không tự khoá mình.
        std::fs::remove_dir(goc.join(&v.ma).join(SO)).expect("gỡ chặn");
        assert!(doc(&goc, &v.ma).expect("đọc được").trang_thai == TrangThai::Completed);
        assert!(goc.join(&v.ma).join(SO).is_file());
        assert!(!DA_XONG.lock().unwrap_or_else(PoisonError::into_inner).contains_key(&(goc.clone(), v.ma.clone())));
        let _ = std::fs::remove_dir_all(&goc);
    }

    #[test]
    fn ghi_moi_that_bai_khong_xoa_video_cu() {
        let goc = thu_muc();
        let ds: Vec<Video> = (0..GIU_TOI_DA).map(|i| {
            let mut v = video(TrangThai::Completed);
            v.tao += i as i64;
            ghi(&goc, &v).expect("ghi video cũ");
            v
        }).collect();
        let moi = video(TrangThai::InProgress);
        std::fs::create_dir_all(goc.join(&moi.ma).join(SO)).expect("chặn ghi");
        assert!(ghi_va_don_cu(&goc, &ds, &moi).is_err());
        assert!(ds.iter().all(|cu| goc.join(&cu.ma).join(SO).is_file()), "video cũ còn nguyên");
        std::fs::remove_dir(goc.join(&moi.ma).join(SO)).expect("gỡ chặn");
        ghi_va_don_cu(&goc, &ds, &moi).expect("ghi video mới");
        assert!(!goc.join(&ds[0].ma).exists(), "cũ nhất bị xoá sau khi ghi xong");
        assert!(goc.join(&moi.ma).join(SO).is_file());
        let _ = std::fs::remove_dir_all(&goc);
    }

    #[tokio::test]
    async fn don_video_cu_xoa_ca_trang_thai_chua_ghi_duoc() {
        let goc = thu_muc();
        let mut cu = video(TrangThai::Completed);
        cu.tao -= 60;
        cu.kieu = Some("video/mp4".into());
        std::fs::create_dir_all(goc.join(&cu.ma).join(SO)).expect("chặn ghi sổ");
        ghi_cuoi(&goc, &cu, 1, Duration::ZERO).await;
        for _ in 1..GIU_TOI_DA {
            ghi(&goc, &video(TrangThai::Completed)).expect("ghi video khác");
        }
        let ds = cua(&goc, &cu.chu);
        assert_eq!(ds.len(), GIU_TOI_DA);
        assert_eq!(ds[0].ma, cu.ma);
        ghi_va_don_cu(&goc, &ds, &video(TrangThai::InProgress)).expect("ghi video mới");
        assert!(!goc.join(&cu.ma).exists());
        assert!(doc(&goc, &cu.ma).is_none(), "không trả lại video đã dọn");
        assert!(!goc.join(&cu.ma).exists(), "không tạo lại sổ đã dọn");
        let _ = std::fs::remove_dir_all(&goc);
    }

    #[test]
    fn tran_video_khong_vuot_tran_dong_thoi_cua_khoa_khach() {
        assert_eq!(tran_dang_chay(&LoaiNguoiGoi::Khach, Some(1)), 1);
        assert_eq!(tran_dang_chay(&LoaiNguoiGoi::Khach, Some(9)), DANG_CHAY_TOI_DA);
        assert_eq!(tran_dang_chay(&LoaiNguoiGoi::Khach, None), DANG_CHAY_TOI_DA);
        assert_eq!(tran_dang_chay(&LoaiNguoiGoi::QuanTri, Some(1)), DANG_CHAY_TOI_DA);
    }

    #[test]
    fn tai_noi_dung_phan_biet_hong_dang_chay_va_loi_doc_tep() {
        let mut hong = video(TrangThai::Failed);
        hong.loi = Some(("no_video".into(), "Nhà cung cấp không trả về tệp video.".into()));
        let e = loi_noi_dung(&hong).expect("lỗi kết thúc");
        assert_eq!(e.code.as_deref(), Some("video_failed"));
        assert!(e.thong_diep.contains("Nhà cung cấp"), "{}", e.thong_diep);
        let e = loi_noi_dung(&video(TrangThai::InProgress)).expect("đang chạy");
        assert_eq!(e.code.as_deref(), Some("video_not_ready"));
        let mut xong = video(TrangThai::Completed);
        xong.kieu = Some("video/mp4".into());
        assert!(loi_noi_dung(&xong).is_none());
        let e = loi_noi_dung(&video(TrangThai::Completed)).expect("xong mà thiếu kiểu");
        assert_eq!(e.code.as_deref(), Some("video_failed"));
        assert!(!e.thong_diep.contains("completed"), "{}", e.thong_diep);
        let e = loi_doc_tep(&std::io::Error::from(std::io::ErrorKind::NotFound));
        assert_eq!(e.code.as_deref(), Some("video_not_found"));
        let e = loi_doc_tep(&std::io::Error::from(std::io::ErrorKind::PermissionDenied));
        assert_eq!(e.code.as_deref(), Some("store_unreadable"));
        assert!(e.thong_diep.contains("thử lại"), "{}", e.thong_diep);
    }
}
