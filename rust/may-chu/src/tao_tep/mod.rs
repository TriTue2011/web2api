//! Tạo tệp sửa được: `POST /v1/ppt/generations`, `POST /v1/psd/generations` và `/v1/editable-file-tasks`; tải về ở `/files/…`.
//!
//! Mỗi lượt là một tác vụ chạy nền: gửi xong nhận mã ngay, hỏi lại bằng `GET /v1/editable-file-tasks?ids=…`. AI chỉ soạn nội dung, chỉ
//! ra các phần trong ảnh và vẽ; tệp do w2a dựng. Mỗi tác vụ nằm trong một thư mục `<data>/tep_tao/<mã>` và tự xoá sau bảy ngày.
//!
//! **Đường không cần khoá:** `GET /files/<loại>/<mã>/<tên>`, để mở link bằng trình duyệt hay ứng dụng không gửi được khoá. Mã dài 256 bit
//! ngẫu nhiên, chỉ chủ tác vụ nhận được, hết hạn cùng tác vụ; sai ở đâu cũng trả cùng một lỗi 404.

mod pptx;
mod psd;

use std::io::{Cursor, Write};
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex, PoisonError};
use std::time::Duration;

use axum::extract::{Path as DuongDan, Request, State};
use axum::http::{Method, header};
use axum::response::{IntoResponse, Json, Response};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as B64;
use image::{DynamicImage, ImageFormat, ImageReader, Limits, RgbaImage};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use zip::ZipWriter;
use zip::write::SimpleFileOptions;

use crate::AppState;
use crate::anh_ai::yeu_cau::kieu_anh;
use crate::hoi_ai::{NguoiHoi, json_trong_cau};
use crate::kho;
use crate::kho_web::{ghi_nguyen_tu, la_dang_token, sinh_token};
use crate::loi::LoiApi;
use crate::thoi_gian::{ghi_iso_utc_secs, unix_now_secs};
use crate::tuyen::{YeuCauJson, doc_yeu_cau_json, xac_thuc_va_giu_cho};
use crate::xac_thuc::{DanhTinh, LoaiNguoiGoi, kiem_tra_pham_vi};

const DUONG: &str = "/v1/editable-file-tasks";
const SO_TAC_VU: &str = "tac_vu.json";
const HAN_GIU: i64 = 7 * 86_400;
const HAN_CHAY: Duration = Duration::from_secs(20 * 60);
const DANG_CHAY_TOI_DA: usize = 3;
const GIU_TOI_DA: usize = 50;
const ANH_VAO_TOI_DA: usize = 10;
const CANH_TOI_DA: u32 = 8192;
const TRANG_TOI_DA: usize = 30;
/// Số trang được vẽ minh hoạ, không kể ảnh người dùng gửi: mỗi ảnh tốn một lượt vẽ của tài khoản.
const VE_TOI_DA: usize = 3;
const PHAN_TOI_DA: usize = 12;
/// Giới hạn ảnh đầu vào và ảnh gốc khi tách lớp.
const DIEM_ANH_TOI_DA: u64 = 16_000_000;

/// Lần khởi động này. Tác vụ dở dang mang số khác là của lần chạy trước, không còn ai làm tiếp.
static LAN_CHAY: LazyLock<String> = LazyLock::new(sinh_token);
static KHOA: Mutex<()> = Mutex::new(());
/// Mỗi lúc chỉ dựng một tệp, để nhiều người gửi cùng lúc không cộng dồn bộ nhớ.
static DUNG_TEP: LazyLock<std::sync::Arc<tokio::sync::Mutex<()>>> = LazyLock::new(|| std::sync::Arc::new(tokio::sync::Mutex::new(())));

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Loai {
    Ppt,
    Psd,
}

impl Loai {
    fn ma(self) -> &'static str {
        if self == Loai::Ppt { "ppt" } else { "psd" }
    }

    /// Khoá phải có đủ các quyền này.
    fn pham_vi(self) -> &'static [&'static str] {
        if self == Loai::Ppt { &["chat"] } else { &["chat", "anh_sua"] }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
enum TrangThai {
    Running,
    Success,
    Error,
}

#[derive(Clone, Serialize, Deserialize)]
struct TacVu {
    /// Tên thư mục và phần bí mật của link tải.
    ma: String,
    /// Mã khách đặt hoặc máy chủ sinh; chỉ duy nhất trong các tác vụ của cùng một người.
    id: String,
    chu: String,
    loai: Loai,
    trang_thai: TrangThai,
    lan_chay: String,
    tao: i64,
    sua: i64,
    #[serde(default)]
    model: Option<String>,
    /// Tệp chính rồi tới tệp .zip.
    #[serde(default)]
    tep: Vec<String>,
    #[serde(default)]
    canh_bao: Option<String>,
    #[serde(default)]
    loi: Option<String>,
    /// Vân tay yêu cầu để mã khách đặt không dùng lại cho nội dung khác.
    #[serde(default)]
    van_tay: String,
}

/// Trạng thái cuối chưa ghi được xuống sổ: giữ trong bộ nhớ, thử ghi lại mỗi lần đọc.
static CHUA_GHI: Mutex<Vec<TacVu>> = Mutex::new(Vec::new());

impl TacVu {
    fn json(&self, state: &AppState) -> Value {
        let chay = self.trang_thai == TrangThai::Running;
        let het = if chay { unix_now_secs() } else { self.sua };
        let mut v = json!({
            "id": self.id, "kind": self.loai, "status": self.trang_thai, "is_active": chay,
            "created_at": ghi_iso_utc_secs(self.tao), "updated_at": ghi_iso_utc_secs(self.sua), "expires_at": ghi_iso_utc_secs(self.tao + HAN_GIU),
            "elapsed_seconds": (het - self.tao).max(0), "can_download": !self.tep.is_empty(), "can_delete": !chay,
        });
        if let [chinh, zip] = self.tep.as_slice() {
            let goc = crate::host::dia_chi_cong_khai(state).map(|u| u.as_str().trim_end_matches('/').to_string()).unwrap_or_default();
            let link = |ten: &str| format!("{goc}/files/{}/{}/{ten}", self.loai.ma(), self.ma);
            v["result"] = json!({"primary_url": link(chinh), "zip_url": link(zip), "model": self.model});
            if let Some(c) = &self.canh_bao {
                v["result"]["warning"] = json!(c);
            }
        }
        if let Some(l) = &self.loi {
            v["error"] = json!(l);
        }
        v
    }
}

fn kho_tac_vu(state: &AppState) -> PathBuf {
    state.cau_hinh.data_dir.join("tep_tao")
}

fn ghi(goc: &Path, t: &TacVu) -> Result<(), LoiApi> {
    let raw = serde_json::to_vec(t).unwrap_or_default();
    ghi_nguyen_tu(&goc.join(&t.ma).join(SO_TAC_VU), &raw).map_err(|e| {
        tracing::error!(loi = %e, "không ghi được sổ tác vụ tạo tệp");
        LoiApi::new(503, "Không ghi được vào kho dữ liệu.", Some("server_error"), Some("store_unwritable"))
    })
}

/// Đọc một tác vụ còn hạn. Tác vụ dở dang của lần chạy trước được chốt là hỏng.
fn doc(goc: &Path, ma: &str) -> Option<TacVu> {
    let thu_muc = goc.join(ma);
    let cho_ghi = {
        let mut cho = CHUA_GHI.lock().unwrap_or_else(PoisonError::into_inner);
        cho.iter().position(|x| x.ma == ma).map(|i| {
            let t = cho[i].clone();
            if ghi(goc, &t).is_ok() {
                cho.remove(i);
            }
            t
        })
    };
    let mut t: TacVu = match cho_ghi {
        Some(t) => t,
        None => serde_json::from_slice(&std::fs::read(thu_muc.join(SO_TAC_VU)).ok()?).ok()?,
    };
    if t.tao + HAN_GIU < unix_now_secs() {
        // Chỉ xoá đúng thư mục của tác vụ: `ma` luôn là tên đã kiểm dạng.
        let _ = std::fs::remove_dir_all(&thu_muc);
        return None;
    }
    if t.trang_thai == TrangThai::Running && t.lan_chay != *LAN_CHAY {
        t.trang_thai = TrangThai::Error;
        t.loi = Some("Máy chủ khởi động lại khi đang làm. Hãy gửi lại yêu cầu.".into());
        let _ = ghi(goc, &t);
    }
    Some(t)
}

/// Mọi tác vụ của `chu`, mới nhất trước.
fn cua(goc: &Path, chu: &str) -> Vec<TacVu> {
    let mut ds: Vec<TacVu> = std::fs::read_dir(goc).into_iter().flatten().flatten()
        .filter_map(|e| e.file_name().into_string().ok()).filter(|t| la_dang_token(t))
        .filter_map(|ma| doc(goc, &ma)).filter(|t| t.chu == chu).collect();
    ds.sort_by_key(|t| std::cmp::Reverse(t.tao));
    ds
}

fn chu_cua(d: &DanhTinh) -> String {
    format!("{}:{}", if d.loai == LoaiNguoiGoi::QuanTri { "quan_tri" } else { "khach" }, d.id)
}

fn sai(tin: impl Into<String>, ma: &'static str) -> LoiApi {
    LoiApi::new(400, tin.into(), Some("invalid_request_error"), Some(ma))
}

fn khong_co() -> LoiApi {
    LoiApi::new(404, "Không có tác vụ này.", Some("invalid_request_error"), Some("not_found"))
}

fn tra(kq: Result<Value, LoiApi>) -> Response {
    let mut r = kq.map_or_else(LoiApi::into_response, |v| Json(v).into_response());
    r.headers_mut().insert(header::CACHE_CONTROL, header::HeaderValue::from_static("no-store"));
    r
}

pub async fn v1_ppt(State(state): State<AppState>, req: Request) -> Response {
    tra(gui(&state, req, "/v1/ppt/generations", Some(Loai::Ppt)).await)
}

pub async fn v1_psd(State(state): State<AppState>, req: Request) -> Response {
    tra(gui(&state, req, "/v1/psd/generations", Some(Loai::Psd)).await)
}

/// `GET ?ids=a,b&limit=n` liệt kê, `POST` gửi tác vụ mới.
pub async fn v1_tac_vu(State(state): State<AppState>, req: Request) -> Response {
    tra(if req.method() == Method::GET { liet_ke(&state, &req) } else { gui(&state, req, DUONG, None).await })
}

fn nguoi_goi(state: &AppState, req: &Request) -> Result<String, LoiApi> {
    let (danh_tinh, _giu) = xac_thuc_va_giu_cho(state, req)?;
    let mut snap = kho::nap_snapshot_va_model(&state.cau_hinh.data_dir);
    state.nha_cung_cap.gop_vao_snapshot(&mut snap);
    kiem_tra_pham_vi(&danh_tinh, &["chat"], None, Some(&snap))?;
    Ok(chu_cua(&danh_tinh))
}

fn liet_ke(state: &AppState, req: &Request) -> Result<Value, LoiApi> {
    let chu = nguoi_goi(state, req)?;
    let url = reqwest::Url::parse(&format!("http://w2a/?{}", req.uri().query().unwrap_or(""))).map_err(|_| sai("Tham số không hợp lệ.", "invalid_request"))?;
    let lay = |ten: &str| url.query_pairs().find(|(k, _)| k == ten).map(|(_, v)| v.into_owned());
    let mut ds = cua(&kho_tac_vu(state), &chu);
    let ids: Vec<String> = lay("ids").unwrap_or_default().split(',').map(str::trim).filter(|i| !i.is_empty()).map(str::to_string).collect();
    let thieu: Vec<&String> = ids.iter().filter(|i| !ds.iter().any(|t| t.id == **i)).collect();
    let thieu = json!(thieu);
    if !ids.is_empty() {
        ds.retain(|t| ids.contains(&t.id));
    }
    match lay("limit").map(|l| l.parse::<usize>()) {
        None | Some(Ok(0)) => {}
        Some(Ok(n)) if n <= 100 => ds.truncate(n),
        Some(_) => return Err(sai("«limit» phải là số từ 0 đến 100.", "invalid_limit")),
    }
    Ok(json!({"items": ds.iter().map(|t| t.json(state)).collect::<Vec<_>>(), "missing_ids": thieu}))
}

pub async fn v1_xoa(State(state): State<AppState>, DuongDan(id): DuongDan<String>, req: Request) -> Response {
    tra(xoa(&state, &id, &req))
}

fn xoa(state: &AppState, id: &str, req: &Request) -> Result<Value, LoiApi> {
    let chu = nguoi_goi(state, req)?;
    let goc = kho_tac_vu(state);
    let t = cua(&goc, &chu).into_iter().find(|t| t.id == id).ok_or_else(khong_co)?;
    if t.trang_thai == TrangThai::Running {
        return Err(LoiApi::new(409, "Tác vụ đang chạy, chờ xong rồi xoá.", Some("invalid_request_error"), Some("task_running")));
    }
    let mut cho = CHUA_GHI.lock().unwrap_or_else(PoisonError::into_inner);
    std::fs::remove_dir_all(goc.join(&t.ma)).map_err(|_| LoiApi::new(503, "Không xoá được tệp của tác vụ.", Some("server_error"), Some("store_unwritable")))?;
    cho.retain(|x| x.ma != t.ma);
    Ok(json!({"task_id": t.id, "deleted": true}))
}

/// Tải tệp. Không cần khoá, xem đầu tệp.
pub async fn tai(State(state): State<AppState>, DuongDan((loai, ma, ten)): DuongDan<(String, String, String)>) -> Response {
    let mo = || {
        let goc = kho_tac_vu(&state);
        let t = la_dang_token(&ma).then(|| doc(&goc, &ma)).flatten().filter(|t| t.loai.ma() == loai)?;
        let ten = t.tep.iter().find(|x| **x == ten)?;
        Some((ten.clone(), std::fs::read(goc.join(&t.ma).join(ten)).ok()?))
    };
    let Some((ten, than)) = mo() else { return khong_co().into_response() };
    let kieu = match ten.rsplit('.').next() {
        Some("pptx") => "application/vnd.openxmlformats-officedocument.presentationml.presentation",
        Some("psd") => "image/vnd.adobe.photoshop",
        _ => "application/zip",
    };
    (
        [
            (header::CONTENT_TYPE, kieu.to_string()), (header::CONTENT_DISPOSITION, format!("attachment; filename=\"{ten}\"")),
            (header::X_CONTENT_TYPE_OPTIONS, "nosniff".into()), (header::CACHE_CONTROL, "private, no-store".into()),
        ],
        than,
    ).into_response()
}

// ── Nhận yêu cầu ──

/// Ảnh PNG hoặc JPEG đã kiểm, chèn được vào PowerPoint.
#[derive(Clone)]
struct Anh {
    duoi: &'static str,
    byte: Vec<u8>,
    rong: u32,
    cao: u32,
}

/// Chỉ trần điểm ảnh mới từ chối ngay lúc nhận yêu cầu; giới hạn cạnh giữ ở bước mở ảnh như cũ.
fn kiem_diem_anh(rong: u32, cao: u32) -> Result<(), LoiApi> {
    if u64::from(rong) * u64::from(cao) > DIEM_ANH_TOI_DA {
        return Err(sai(format!("Ảnh quá lớn, vượt giới hạn {} triệu điểm ảnh. Hãy thu nhỏ rồi gửi lại.", DIEM_ANH_TOI_DA / 1_000_000), "image_too_many_pixels"));
    }
    Ok(())
}

fn kiem_kich_anh(rong: u32, cao: u32) -> Result<(), LoiApi> {
    if rong > CANH_TOI_DA || cao > CANH_TOI_DA {
        return Err(sai(format!("Ảnh quá lớn: mỗi cạnh tối đa {CANH_TOI_DA} điểm."), "image_too_large"));
    }
    kiem_diem_anh(rong, cao)
}

fn loi_anh_hong() -> String {
    format!("Ảnh hỏng, quá lớn (mỗi cạnh tối đa {CANH_TOI_DA} điểm) hoặc không phải PNG, JPEG, WebP.")
}

/// Kích thước đọc từ đầu tệp, không giải mã điểm ảnh. Không đọc được thì lỗi, không bỏ qua để giải mã.
fn doc_kich(b: &[u8]) -> Result<(u32, u32), String> {
    ImageReader::new(Cursor::new(b)).with_guessed_format().map_err(|_| loi_anh_hong())?.into_dimensions().map_err(|_| loi_anh_hong())
}

#[test]
fn dau_anh_hong_khong_giai_ma() {
    let hong = b"\x89PNG\r\n\x1a\n";
    assert_eq!(doc_kich(hong), Err(loi_anh_hong()));
    // Kích thước cực lớn thử thẳng hàm điểm ảnh: tích vượt u32 vẫn không tràn.
    assert!(kiem_diem_anh(4000, 4000).is_ok());
    for (rong, cao) in [(4000, 4001), (65536, 65536), (u32::MAX, u32::MAX)] {
        assert_eq!(kiem_diem_anh(rong, cao).expect_err("vượt trần").code.as_deref(), Some("image_too_many_pixels"));
    }
    assert_eq!(mo_anh(hong).err(), Some(loi_anh_hong()));
}

#[test]
fn gioi_han_kich_anh() {
    assert!(kiem_kich_anh(4000, 4000).is_ok());
    assert_eq!(kiem_kich_anh(4000, 4001).expect_err("vượt trần").code.as_deref(), Some("image_too_many_pixels"));
    assert!(kiem_kich_anh(8192, 1).is_ok());
    for (rong, cao) in [(8193, 1), (1, 8193), (65536, 65536), (u32::MAX, u32::MAX)] {
        assert_eq!(kiem_kich_anh(rong, cao).expect_err("quá cạnh").code.as_deref(), Some("image_too_large"));
    }
}

fn mo_anh(b: &[u8]) -> Result<DynamicImage, String> {
    // Đầu tệp hỏng thì báo luôn, không thử giải mã toàn bộ.
    let (rong, cao) = doc_kich(b)?;
    kiem_kich_anh(rong, cao).map_err(|e| e.thong_diep)?;
    giai_ma_anh(b)
}

fn giai_ma_anh(b: &[u8]) -> Result<DynamicImage, String> {
    let mut d = ImageReader::new(Cursor::new(b)).with_guessed_format().map_err(|_| "Không đọc được ảnh.")?;
    let mut han = Limits::default();
    (han.max_image_width, han.max_image_height, han.max_alloc) = (Some(CANH_TOI_DA), Some(CANH_TOI_DA), Some(300 << 20));
    d.limits(han);
    d.decode().map_err(|_| loi_anh_hong())
}

fn png(a: &DynamicImage) -> Result<Vec<u8>, String> {
    let mut ra = Cursor::new(Vec::new());
    a.write_to(&mut ra, ImageFormat::Png).map_err(|_| "Không ghi được ảnh.")?;
    Ok(ra.into_inner())
}

impl Anh {
    /// Đọc trọn ảnh để chắc nó mở được; WebP đổi sang PNG vì PowerPoint không nhận.
    fn tu(b: Vec<u8>) -> Result<Self, String> {
        let a = mo_anh(&b)?;
        Self::tu_anh_da_mo(b, a)
    }

    fn tu_anh_ve(b: Vec<u8>) -> Result<Self, String> {
        let a = giai_ma_anh(&b)?;
        Self::tu_anh_da_mo(b, a)
    }

    fn tu_anh_da_mo(b: Vec<u8>, a: DynamicImage) -> Result<Self, String> {
        let (duoi, byte) = match kieu_anh(&b) {
            Some("image/jpeg") => ("jpeg", b),
            Some("image/png") => ("png", b),
            _ => ("png", png(&a)?),
        };
        Ok(Self { duoi, byte, rong: a.width(), cao: a.height() })
    }

    fn data_url(&self) -> String {
        format!("data:image/{};base64,{}", self.duoi, B64.encode(&self.byte))
    }
}

fn anh_vao(than: &Value) -> Result<Vec<Vec<u8>>, LoiApi> {
    let ds = match &than["base64_images"] {
        Value::Null => return Ok(vec![]),
        Value::Array(a) if a.len() <= ANH_VAO_TOI_DA => a,
        _ => return Err(sai(format!("«base64_images» phải là danh sách tối đa {ANH_VAO_TOI_DA} ảnh."), "invalid_images")),
    };
    ds.iter().map(|a| {
        let a = a.as_str().unwrap_or("").trim();
        let b = if a.starts_with("data:") { a.split_once(";base64,").map_or("", |(_, b)| b) } else { a };
        let b = B64.decode(b).ok().filter(|b| kieu_anh(b).is_some()).ok_or_else(|| sai("«base64_images» có ảnh không đọc được.", "invalid_images"))?;
        // Kiểm điểm ảnh đúng một lần trước khi tạo tác vụ; giới hạn cạnh giữ ở mo_anh như cũ.
        let (rong, cao) = doc_kich(&b).map_err(|_| sai("«base64_images» có ảnh không đọc được.", "invalid_images"))?;
        kiem_diem_anh(rong, cao)?;
        Ok(b)
    }).collect()
}

struct DauVao {
    loi_nhan: String,
    model: Option<String>,
    anh: Vec<Vec<u8>>,
}

async fn gui(state: &AppState, req: Request, duong: &'static str, loai: Option<Loai>) -> Result<Value, LoiApi> {
    let YeuCauJson { danh_tinh, giu, snap, than, .. } = doc_yeu_cau_json(state, req, duong, &["chat"]).await?;
    let loai = match (loai, than["kind"].as_str().unwrap_or("ppt")) {
        (Some(l), _) => l,
        (None, "ppt") => Loai::Ppt,
        (None, "psd") => Loai::Psd,
        _ => return Err(sai("«kind» phải là ppt hoặc psd.", "invalid_kind")),
    };
    for pv in loai.pham_vi() {
        kiem_tra_pham_vi(&danh_tinh, &[pv], None, Some(&snap))?;
    }
    let vao = DauVao {
        loi_nhan: than["prompt"].as_str().unwrap_or("").trim().to_string(),
        model: than["model"].as_str().filter(|m| !matches!(*m, "" | "auto")).map(str::to_string),
        anh: anh_vao(&than)?,
    };
    if vao.loi_nhan.is_empty() && (loai == Loai::Ppt || vao.anh.is_empty()) {
        return Err(sai("Thiếu «prompt».", "missing_prompt"));
    }
    if vao.loi_nhan.chars().count() > 20_000 {
        return Err(sai("«prompt» quá dài.", "prompt_too_long"));
    }
    let dat = than["client_task_id"].as_str().unwrap_or("").trim();
    if dat.len() > 160 || !dat.bytes().all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b)) || matches!(dat, "." | "..") {
        return Err(sai("«client_task_id» chỉ gồm chữ không dấu, số, «.», «_», «-», dài tối đa 160.", "invalid_task_id"));
    }

    let goc = kho_tac_vu(state);
    let (mut t, moi) = nhan_tac_vu(&goc, chu_cua(&danh_tinh), dat, loai, &vao)?;
    let dau = t.json(state);
    if !moi {
        return Ok(dau);
    }
    let hoi = NguoiHoi { state: state.clone(), danh_tinh, snap, duong };
    tokio::spawn(async move {
        // Giữ chỗ đồng thời của người gọi tới khi làm xong.
        let _giu = giu;
        let lam = async {
            match loai {
                Loai::Ppt => lam_ppt(&hoi, vao).await,
                Loai::Psd => lam_psd(&hoi, vao).await,
            }
        };
        let kq = tokio::time::timeout(HAN_CHAY, lam).await.unwrap_or_else(|_| Err("Quá 20 phút chưa xong nên đã dừng.".into()));
        t.sua = unix_now_secs();
        let luu = kq.and_then(|x| {
            for (ten, b) in &x.tep {
                ghi_nguyen_tu(&goc.join(&t.ma).join(ten), b).map_err(|_| "Không ghi được tệp vào kho dữ liệu.")?;
            }
            Ok(x)
        });
        match luu {
            Ok(x) => (t.trang_thai, t.model, t.canh_bao, t.tep) = (TrangThai::Success, Some(x.model), x.canh_bao, x.tep.into_iter().map(|(ten, _)| ten.to_string()).collect()),
            Err(e) => (t.trang_thai, t.loi) = (TrangThai::Error, Some(e)),
        }
        ghi_cuoi(&goc, t);
    });
    Ok(dau)
}

/// Trả tác vụ và cho biết có cần chạy mới hay không.
fn nhan_tac_vu(goc: &Path, chu: String, dat: &str, loai: Loai, vao: &DauVao) -> Result<(TacVu, bool), LoiApi> {
    let van_tay = {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        (loai.ma(), &vao.loi_nhan, &vao.model, vao.anh.len()).hash(&mut h);
        for a in &vao.anh {
            a.hash(&mut h);
        }
        format!("{:x}", h.finish())
    };
    let luc = unix_now_secs();
    let _khoa = KHOA.lock().unwrap_or_else(PoisonError::into_inner);
    let ds = cua(goc, &chu);
    // Gửi lại cùng mã thì nhận lại đúng tác vụ cũ, không làm hai lần.
    if let Some(cu) = ds.iter().find(|t| !dat.is_empty() && t.id == dat) {
        if !cu.van_tay.is_empty() && cu.van_tay != van_tay {
            return Err(LoiApi::new(409, "Mã tác vụ này đã dùng cho yêu cầu khác.", Some("invalid_request_error"), Some("task_id_conflict")));
        }
        return Ok((cu.clone(), false));
    }
    if ds.iter().filter(|t| t.trang_thai == TrangThai::Running).count() >= DANG_CHAY_TOI_DA {
        return Err(LoiApi::new(429, format!("Đang có {DANG_CHAY_TOI_DA} tác vụ chạy, chờ xong rồi gửi tiếp."), Some("rate_limit_error"), Some("too_many_tasks")));
    }
    if ds.len() >= GIU_TOI_DA {
        return Err(LoiApi::new(409, format!("Đã giữ {GIU_TOI_DA} tác vụ. Hãy xoá bớt tác vụ cũ."), Some("invalid_request_error"), Some("too_many_tasks")));
    }
    let ma = sinh_token();
    let t = TacVu {
        id: if dat.is_empty() { ma[..22].to_string() } else { dat.to_string() },
        ma, chu, loai, trang_thai: TrangThai::Running, lan_chay: LAN_CHAY.clone(), tao: luc, sua: luc, model: None, tep: vec![], canh_bao: None, loi: None, van_tay,
    };
    ghi(goc, &t)?;
    Ok((t, true))
}

fn ghi_cuoi(goc: &Path, t: TacVu) {
    if ghi(goc, &t).is_err() {
        tracing::error!(ma = %t.ma, "chưa ghi được trạng thái cuối của tác vụ tạo tệp, giữ trong bộ nhớ và thử lại khi đọc");
        CHUA_GHI.lock().unwrap_or_else(PoisonError::into_inner).push(t);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cung_ma_chi_dung_lai_khi_trung_noi_dung() {
        let goc = std::env::temp_dir().join(sinh_token());
        let mut vao = DauVao { loi_nhan: "Bài thử".into(), model: None, anh: vec![] };
        let nhan = |loai, vao: &DauVao| nhan_tac_vu(&goc, "khach:thu".into(), "bai-1", loai, vao);
        let (dau, moi) = nhan(Loai::Ppt, &vao).ok().expect("tạo tác vụ");
        assert!(moi);
        let (cu, moi) = nhan(Loai::Ppt, &vao).ok().expect("gửi lại");
        assert!(!moi);
        assert_eq!(cu.ma, dau.ma);
        let xung_dot = |loai, vao: &DauVao| {
            let loi = nhan(loai, vao).err().expect("xung đột mã");
            assert_eq!(loi.code.as_deref(), Some("task_id_conflict"));
            assert_eq!(loi.into_response().status().as_u16(), 409);
        };
        xung_dot(Loai::Psd, &vao);
        vao.loi_nhan = "Bài khác".into();
        xung_dot(Loai::Ppt, &vao);
        vao.loi_nhan = "Bài thử".into();
        vao.model = Some("gia/chu".into());
        xung_dot(Loai::Ppt, &vao);
        vao.model = None;
        vao.anh.push(png(&DynamicImage::new_rgba8(2, 2)).expect("ảnh thử"));
        xung_dot(Loai::Ppt, &vao);
        assert_eq!(cua(&goc, "khach:thu").len(), 1);
        std::fs::remove_dir_all(goc).expect("dọn kho");
    }

    #[test]
    fn so_cuoi_hong_van_doc_duoc_va_khong_chiem_luot() {
        let goc = std::env::temp_dir().join(sinh_token());
        let vao = DauVao { loi_nhan: "Bài thử".into(), model: None, anh: vec![] };
        let nhan = |id: &str| nhan_tac_vu(&goc, "khach:thu".into(), id, Loai::Ppt, &vao);
        let (mut t, _) = nhan("bai-1").ok().expect("tạo tác vụ");
        assert!(nhan("bai-2").is_ok());
        assert!(nhan("bai-3").is_ok());
        assert_eq!(nhan("bai-4").err().expect("đủ lượt").into_response().status().as_u16(), 429);
        let so = goc.join(&t.ma).join(SO_TAC_VU);
        std::fs::remove_file(&so).expect("bỏ sổ cũ");
        std::fs::create_dir(&so).expect("chặn ghi sổ");
        t.trang_thai = TrangThai::Success;
        t.tep = vec!["trinh-chieu.pptx".into(), "trinh-chieu.zip".into()];
        ghi_cuoi(&goc, t);
        let ds = cua(&goc, "khach:thu");
        let cu = ds.iter().find(|t| t.id == "bai-1").expect("vẫn thấy tác vụ");
        assert!(cu.trang_thai == TrangThai::Success);
        assert_eq!(cu.tep, ["trinh-chieu.pptx", "trinh-chieu.zip"]);
        assert!(so.is_dir());
        assert!(nhan("bai-4").is_ok(), "tác vụ xong không chiếm lượt");
        std::fs::remove_dir(&so).expect("cho ghi lại");
        assert!(doc(&goc, &cu.ma).is_some_and(|t| t.trang_thai == TrangThai::Success));
        let da_ghi: TacVu = serde_json::from_slice(&std::fs::read(&so).expect("sổ ghi lại")).expect("đọc sổ");
        assert!(da_ghi.trang_thai == TrangThai::Success);
        assert_eq!(da_ghi.tep, cu.tep);
        std::fs::remove_dir_all(goc).expect("dọn kho");
    }

    #[test]
    fn de_cuong_35_trang_bao_bo_5_trang() {
        let trang: Vec<_> = (1..=35).map(|i| json!({"title": format!("Trang {i}"), "bullets": ["Ý thử"]})).collect();
        let noi_dung = json!({"title": "Bài thử", "slides": trang}).to_string();
        let tin = json!({"role": "assistant", "content": noi_dung});
        let dc = doc_de_cuong(&tin).expect("đề cương hợp lệ");
        assert_eq!(dc.trang.len(), 30);
        assert_eq!(dc.trang[29].0.tieu_de, "Trang 30");
        assert_eq!(canh_bao_ppt(None, dc.bi_cat).as_deref(), Some("Đề cương có 5 trang vượt giới hạn 30 nên đã bỏ."));
    }
}

// ── Làm tệp ──

struct Xong {
    model: String,
    /// Tệp chính rồi tới tệp .zip.
    tep: Vec<(&'static str, Vec<u8>)>,
    canh_bao: Option<String>,
}

fn goi_zip(ds: &[(String, &[u8])]) -> Result<Vec<u8>, String> {
    let mut z = ZipWriter::new(Cursor::new(Vec::new()));
    for (ten, b) in ds {
        z.start_file(ten.as_str(), SimpleFileOptions::default()).and_then(|()| Ok(z.write_all(b)?)).map_err(|_| "Không đóng gói được tệp.")?;
    }
    z.finish().map(Cursor::into_inner).map_err(|_| "Không đóng gói được tệp.".into())
}

/// Việc nặng (đọc, nén ảnh) chạy ngoài luồng phục vụ, lần lượt từng việc.
async fn nang<T: Send + 'static>(f: impl FnOnce() -> Result<T, String> + Send + 'static) -> Result<T, String> {
    // Khoá đi cùng việc blocking: future bị huỷ thì khoá vẫn giữ tới khi việc thật sự xong.
    let luot = DUNG_TEP.clone().lock_owned().await;
    tokio::task::spawn_blocking(move || {
        let _luot = luot;
        f()
    }).await.unwrap_or_else(|_| Err("Lỗi khi dựng tệp.".into()))
}

const DAN_PPT: &str = "You write slide decks. Reply with ONE JSON object and nothing else:\n\
{\"title\": \"…\", \"subtitle\": \"…\", \"cover\": \"…\", \"slides\": [{\"title\": \"…\", \"bullets\": [\"…\"], \"image\": \"…\", \"photo\": 1}]}\n\
Rules: write in the language of the request. Make 5 to 8 slides unless the request says otherwise; each covers one idea with 3 to 5 complete, concrete bullets of at most 20 words. \
Plain text only, no Markdown. Never invent figures, quotes or sources: leave out what you do not know. \
\"cover\" is an English description of a background picture for the title slide. \"image\" is an English description of an illustration without any text; give it to at most 3 slides that gain from a picture and omit it elsewhere. \
\"photo\" is the number of an attached picture to show on that slide, only when pictures are attached; use each picture once.";

struct DeCuong {
    ten: String,
    phu: String,
    bia: Option<String>,
    trang: Vec<(pptx::Trang, Option<String>, Option<usize>)>,
    bi_cat: usize,
}

fn doc_de_cuong(tin: &Value) -> Option<DeCuong> {
    let v = json_trong_cau(tin)?;
    let chu = |v: &Value, tran: usize| v.as_str().map(|s| s.trim().chars().take(tran).collect::<String>()).filter(|s| !s.is_empty());
    let tat_ca = v["slides"].as_array()?;
    let bi_cat = tat_ca.len().saturating_sub(TRANG_TOI_DA);
    let trang: Vec<_> = tat_ca.iter().take(TRANG_TOI_DA).filter_map(|t| {
        let y = t["bullets"].as_array().into_iter().flatten().take(10).filter_map(|b| chu(b, 400)).collect();
        let so = t["photo"].as_u64().and_then(|n| usize::try_from(n).ok()).and_then(|n| n.checked_sub(1));
        Some((pptx::Trang { tieu_de: chu(&t["title"], 200)?, y, anh: None }, chu(&t["image"], 1000), so))
    }).collect();
    (!trang.is_empty()).then_some(DeCuong { ten: chu(&v["title"], 200)?, phu: chu(&v["subtitle"], 300).unwrap_or_default(), bia: chu(&v["cover"], 1000), trang, bi_cat })
}

fn canh_bao_ppt(thieu: Option<String>, bi_cat: usize) -> Option<String> {
    let mut canh_bao = thieu.map(|e| format!("Tệp thiếu ảnh minh hoạ: {e}"));
    if bi_cat > 0 {
        let them = format!("Đề cương có {bi_cat} trang vượt giới hạn {TRANG_TOI_DA} nên đã bỏ.");
        canh_bao = Some(canh_bao.map_or(them.clone(), |c| format!("{c} {them}")));
    }
    canh_bao
}

async fn lam_ppt(hoi: &NguoiHoi, vao: DauVao) -> Result<Xong, String> {
    let anh: Vec<Anh> = nang(move || vao.anh.into_iter().map(Anh::tu).collect()).await?;
    let mut noi_dung = vec![json!({"type": "text", "text": vao.loi_nhan})];
    noi_dung.extend(anh.iter().map(|a| json!({"type": "image_url", "image_url": {"url": a.data_url()}})));
    let noi_dung = if anh.is_empty() { json!(vao.loi_nhan) } else { json!(noi_dung) };
    let than = json!({"messages": [{"role": "system", "content": DAN_PPT}, {"role": "user", "content": noi_dung}]});
    let (model, mut dc) = hoi.chat(vao.model.as_deref(), "soạn trang chiếu", |_| true, than, doc_de_cuong).await.map_err(|e| e.thong_diep)?;

    // Khoá không có quyền vẽ, hoặc hết lượt vẽ, thì vẫn ra tệp chữ và báo thiếu ảnh.
    let ve = async |ta: &str, kieu: &str| -> Result<Anh, String> {
        let b = hoi.ve(&format!("{ta}\n\n{kieu} No text, letters or numbers in the picture."), None).await.map_err(|e| e.thong_diep)?;
        nang(move || Anh::tu_anh_ve(b)).await
    };
    let mut thieu: Option<String> = None;
    let mut can: Vec<(usize, String)> = Vec::new();
    for (i, (trang, ta, so)) in dc.trang.iter_mut().enumerate() {
        trang.anh = so.and_then(|k| anh.get(k)).cloned();
        if let Some(ta) = ta.take().filter(|_| trang.anh.is_none() && can.len() < VE_TOI_DA) {
            can.push((i, ta));
        }
    }
    let mut bia = None;
    if let Some(ta) = &dc.bia {
        match ve(ta, "Wide 16:9 background photograph or illustration.").await {
            Ok(a) => bia = Some(a),
            Err(e) => thieu = Some(e),
        }
    }
    for (i, ta) in can {
        // Một lần vẽ hỏng là đã thử hết các nơi vẽ được, thử tiếp chỉ tốn thời gian.
        if thieu.is_some() {
            break;
        }
        match ve(&ta, "Portrait 3:4 illustration.").await {
            Ok(a) => dc.trang[i].0.anh = Some(a),
            Err(e) => thieu = Some(e),
        }
    }
    let canh_bao = canh_bao_ppt(thieu, dc.bi_cat);
    nang(move || {
        let trang: Vec<_> = dc.trang.into_iter().map(|t| t.0).collect();
        let tep = pptx::dung(&dc.ten, &dc.phu, bia.as_ref(), &trang)?;
        let mut ds: Vec<(String, &[u8])> = vec![("trinh-chieu.pptx".into(), &tep)];
        for (i, a) in std::iter::once(bia.as_ref()).chain(trang.iter().map(|t| t.anh.as_ref())).enumerate() {
            if let Some(a) = a {
                ds.push((format!("anh/trang-{}.{}", i + 1, a.duoi), &a.byte));
            }
        }
        let zip = goi_zip(&ds)?;
        Ok(Xong { model, tep: vec![("trinh-chieu.pptx", tep), ("trinh-chieu.zip", zip)], canh_bao })
    }).await
}

const DAN_PSD: &str = "You prepare a picture for layered editing. Find every separate foreground element a designer would want to move: each block of text, logo, person, object. \
Do not list the background, nor any mark showing that the picture was made by AI: that mark must stay in place. Reply with ONE JSON object and nothing else: {\"elements\": [{\"name\": \"…\", \"box_2d\": [ymin, xmin, ymax, xmax]}]}. \
Coordinates are integers from 0 to 1000 relative to the picture height and width, and the box must fully contain the element. For text, name is the text itself. \
At most 12 elements; merge small ones that belong together.";

/// Khung `[ymin, xmin, ymax, xmax]` thang 0–1000 thành điểm ảnh, nới nhẹ để không cắt mất viền.
fn doc_phan(tin: &Value, rong: u32, cao: u32) -> Option<Vec<psd::Phan>> {
    let v = json_trong_cau(tin)?;
    let ds: Vec<_> = v["elements"].as_array()?.iter().filter_map(|p| {
        let b: Vec<f64> = p["box_2d"].as_array()?.iter().filter_map(Value::as_f64).collect();
        let [y0, x0, y1, x1] = b[..] else { return None };
        let diem = |v: f64, noi: f64, canh: u32| ((v + noi).clamp(0.0, 1000.0) / 1000.0 * f64::from(canh)).round() as u32;
        let khung = (diem(x0, -8.0, rong), diem(y0, -8.0, cao), diem(x1, 8.0, rong), diem(y1, 8.0, cao));
        let ten: String = p["name"].as_str()?.trim().chars().take(80).collect();
        (khung.2 > khung.0 && khung.3 > khung.1 && !ten.is_empty()).then_some(psd::Phan { ten, khung })
    }).take(PHAN_TOI_DA).collect();
    (!ds.is_empty()).then_some(ds)
}

async fn lam_psd(hoi: &NguoiHoi, vao: DauVao) -> Result<Xong, String> {
    let mut anh = vao.anh.into_iter();
    let (goc, anh_ve) = match anh.next() {
        Some(a) => (a, false),
        None => (hoi.ve(&vao.loi_nhan, None).await.map_err(|e| e.thong_diep)?, true),
    };
    let canh_bao = (anh.len() > 0).then(|| "Mỗi tệp PSD làm từ một ảnh, chỉ ảnh đầu được dùng.".to_string());
    let (goc, diem): (Anh, RgbaImage) = nang(move || {
        let a = if anh_ve { Anh::tu_anh_ve(goc)? } else { Anh::tu(goc)? };
        if u64::from(a.rong) * u64::from(a.cao) > DIEM_ANH_TOI_DA {
            return Err(format!("Ảnh quá lớn để tách lớp: tối đa {} triệu điểm ảnh. Hãy thu nhỏ rồi gửi lại.", DIEM_ANH_TOI_DA / 1_000_000));
        }
        let d = giai_ma_anh(&a.byte)?.into_rgba8();
        Ok((a, d))
    }).await?;
    let (rong, cao) = (goc.rong, goc.cao);
    let them = if vao.loi_nhan.is_empty() { String::new() } else { format!("Request about this picture: {}", vao.loi_nhan) };
    let than = json!({"messages": [{"role": "system", "content": DAN_PSD}, {"role": "user", "content": [
        {"type": "text", "text": format!("List the elements of this picture. {them}")}, {"type": "image_url", "image_url": {"url": goc.data_url()}}]}]});
    let (model, phan) = hoi.chat(vao.model.as_deref(), "đọc ảnh", |_| true, than, |t| doc_phan(t, rong, cao)).await.map_err(|e| e.thong_diep)?;
    let ten: Vec<&str> = phan.iter().map(|p| p.ten.as_str()).collect();
    let nen = hoi.ve(&format!("Remove these elements from the picture and fill the space with the background behind them: {}. Keep everything else, the framing and the size exactly as they are. Add nothing new.", ten.join("; ")), Some(&goc.byte))
        .await.map_err(|e| e.thong_diep)?;
    nang(move || {
        let lop = psd::tach(&diem, &giai_ma_anh(&nen)?.into_rgba8(), phan);
        if lop.len() < 3 {
            return Err("AI chưa bỏ được phần nào khỏi nền nên không tách lớp được. Hãy thử lại.".into());
        }
        let tep = psd::ghi(&diem, &lop);
        let roi = lop.into_iter().map(|l| png(&DynamicImage::ImageRgba8(l.anh))).collect::<Result<Vec<_>, _>>()?;
        let mut ds: Vec<(String, &[u8])> = vec![("anh-lop.psd".into(), &tep)];
        ds.extend(roi.iter().enumerate().map(|(i, b)| (format!("lop/{:02}.png", i + 1), b.as_slice())));
        let zip = goi_zip(&ds)?;
        Ok(Xong { model, tep: vec![("anh-lop.psd", tep), ("anh-lop.zip", zip)], canh_bao })
    }).await
}
