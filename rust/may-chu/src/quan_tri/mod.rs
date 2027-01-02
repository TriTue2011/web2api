//! Các tuyến quản trị `/api/*` còn lại trên máy chủ Rust thuần.

pub mod combo;
pub(crate) mod combo_code;
pub mod cong_cu;
pub mod dia_chi;
pub mod gui_ra;
pub mod kenh_vao;
pub mod nhat_ky_api;
pub mod phe_duyet;
pub mod sao_luu;
pub mod so_thiet_bi;
pub mod suc_khoe;
pub mod thiet_bi;
pub mod thong_bao;
pub mod tien_ich;
pub mod tim_kiem;
/// Đường quản trị vai `/api/vai`; nhúng thẳng trong `quan_tri/mod.rs`.
pub mod vai {
// Vai của bot và hồ sơ người nghe: quản trị đặt qua `/api/vai`, bảng lựa chọn qua `/api/vai/lua-chon`.
//
// Mọi tuyến chỉ quản trị (`can_quan_tri`) và gắn `no-store`. Thân yêu cầu không có ô nào về quyền:
// khoá lạ là 400, người chưa có bản ghi ở sổ kênh vào (hay tài khoản web) là 404, sổ vai hỏng là 500
// và không ghi đè (khoá ghi và việc không ghi đè nằm ở `vai::sua_so`).

use axum::Router;
use axum::extract::{Request, State};
use axum::response::Response;
use axum::routing::get;
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Map, Value, json};

use crate::AppState;
use crate::loi::LoiApi;
use crate::quan_tri::kenh_vao::{doc_so_raw, mau_id_hop_le, mau_nguoi_gui};
use crate::quan_tri::tien_ich::{doc_than_json_mac_dinh, json_no_store, loi_no_store, percent_decode_path};
use crate::thoi_gian::unix_now_secs;
use crate::vai::{self, NguoiNghe, VaiBot};
use crate::xac_thuc_web::can_quan_tri;

fn sai(ma: u16, cau: impl Into<String>, code: &str) -> LoiApi {
    LoiApi::new(ma, cau, Some("invalid_request_error"), Some(code))
}

/// Sổ vai hỏng hoặc không đọc/ghi được: 500, tệp cũ giữ nguyên (xem `vai::sua_so`).
fn loi_kho() -> LoiApi {
    LoiApi::new(500_u16, "Sổ vai bị hỏng hoặc không đọc/ghi được.", Some("server_error"), Some("kho_loi"))
}

/// Lỗi từ hàm sửa sổ: tiền tố `kiem:` là ô không hợp lệ sau khi điền mẫu (400), còn lại là lỗi kho (500).
fn loi_sua(e: String) -> LoiApi {
    match e.strip_prefix("kiem:") {
        Some(cau) => sai(400, cau.to_string(), "invalid_request"),
        None => loi_kho(),
    }
}

fn gia_tri<T: Serialize>(x: &T) -> Result<Value, LoiApi> {
    serde_json::to_value(x).map_err(|_| loi_kho())
}

/// Năm hiện tại theo UTC, suy từ giây Unix để khỏi thêm thư viện lịch.
fn nam_nay() -> i32 {
    let ngay_trong_nam = |n: i64| if n % 4 == 0 && (n % 100 != 0 || n % 400 == 0) { 366 } else { 365 };
    let mut con = unix_now_secs().div_euclid(86_400);
    let mut nam = 1970_i64;
    while con < 0 {
        nam -= 1;
        con += ngay_trong_nam(nam);
    }
    while con >= ngay_trong_nam(nam) {
        con -= ngay_trong_nam(nam);
        nam += 1;
    }
    i32::try_from(nam).unwrap_or(1970)
}

fn kiem_khoa_la(than: &Map<String, Value>, cho_phep: &[&str]) -> Result<(), LoiApi> {
    match than.keys().find(|k| !cho_phep.contains(&k.as_str())) {
        Some(k) => Err(sai(400, format!("Khoá «{k}» không được phép ở đây."), "invalid_request")),
        None => Ok(()),
    }
}

/// Một ô `nghe`/`bot` trong thân: không gửi là `None` (giữ nguyên), `null` là `Some(None)` (bỏ),
/// đối tượng là `Some(Some(..))` đã qua bộ kiểm của `vai` (khoá lạ, ô quá dài, năm/tuổi sai đều 400).
fn doc_o<T: DeserializeOwned>(
    than: &Map<String, Value>,
    ten: &str,
    kiem: fn(&T, i32) -> Result<(), String>,
    nam: i32,
) -> Result<Option<Option<Value>>, LoiApi> {
    match than.get(ten) {
        None => Ok(None),
        Some(Value::Null) => Ok(Some(None)),
        Some(v) => {
            let x: T = serde_json::from_value(v.clone())
                .map_err(|e| sai(400, format!("Trường «{ten}» không hợp lệ: {e}"), "invalid_request"))?;
            kiem(&x, nam).map_err(|e| sai(400, e, "invalid_request"))?;
            // Lưu bản đã cắt khoảng trắng hai đầu, đúng bản bộ kiểm đã đếm độ dài.
            let mut v = v.clone();
            if let Some(o) = v.as_object_mut() {
                for gia_tri in o.values_mut() {
                    if let Some(s) = gia_tri.as_str() {
                        *gia_tri = Value::String(s.trim().to_string());
                    }
                }
            }
            Ok(Some(Some(v)))
        }
    }
}

/// Gộp ô gửi vào ô cũ theo từng trường trong khoá ghi: trường không gửi giữ nguyên, `null` bỏ cả ô.
fn gop_o<T: DeserializeOwned + Serialize>(cu: Option<T>, gui: Option<Option<Value>>) -> Result<Option<T>, String> {
    match gui {
        None => Ok(cu),
        Some(None) => Ok(None),
        Some(Some(v)) => {
            let mut goc = match cu {
                Some(c) => serde_json::to_value(c).map_err(|e| e.to_string())?,
                None => json!({}),
            };
            if let (Some(g), Some(moi)) = (goc.as_object_mut(), v.as_object()) {
                for (k, x) in moi {
                    g.insert(k.clone(), x.clone());
                }
            }
            let x: T = serde_json::from_value(goc).map_err(|e| e.to_string())?;
            // Bỏ hết ô thì cả ô nghe/bot biến mất, không giữ bản ghi rỗng chặn vai chung.
            let rong = serde_json::to_value(&x)
                .map_err(|e| e.to_string())?
                .as_object()
                .is_some_and(|o| o.is_empty());
            Ok(if rong { None } else { Some(x) })
        }
    }
}

/// Người phải đã biết: `web` thì là tài khoản trong kho web, còn lại phải có bản ghi ở sổ người nhắn.
/// Không thấy là 404, không tự tạo người lạ.
fn kiem_nguoi_ton_tai(state: &AppState, module: &str, nguoi_id: &str) -> Result<(), LoiApi> {
    let co = if module == "web" {
        state.kho_web.nguoi_dung()?.iter().any(|u| u.id == nguoi_id)
    } else {
        let so = doc_so_raw(state)?;
        so.get("nguoi").and_then(Value::as_array).is_some_and(|ds| {
            ds.iter().any(|x| {
                x.get("module").and_then(Value::as_str) == Some(module)
                    && x.get("nguoi_id").and_then(Value::as_str) == Some(nguoi_id)
            })
        })
    };
    if co {
        Ok(())
    } else {
        Err(sai(404, "Không thấy người này: chưa có tài khoản web hay bản ghi ở sổ người nhắn.", "nguoi_khong_co"))
    }
}

fn xem(state: &AppState, req: &Request) -> Result<Value, LoiApi> {
    can_quan_tri(state, req)?;
    let so = vai::doc_so(&state.cau_hinh.data_dir).map_err(|_| loi_kho())?;
    gia_tri(&so)
}

fn lua_chon(state: &AppState, req: &Request) -> Result<Value, LoiApi> {
    can_quan_tri(state, req)?;
    let so = vai::doc_so(&state.cau_hinh.data_dir).map_err(|_| loi_kho())?;
    Ok(vai::bang_tu_so(&so).lua_chon())
}

/// Đặt vai chung: thân `{"chung": {"bot": …}}`, `bot` không gửi thì giữ, `null` thì bỏ.
fn dat_chung(state: &AppState, than: &Map<String, Value>, nam: i32) -> Result<Value, LoiApi> {
    kiem_khoa_la(than, &["chung"])?;
    let bot_gui = match &than["chung"] {
        Value::Null => Some(None),
        Value::Object(o) => {
            kiem_khoa_la(o, &["bot"])?;
            doc_o::<VaiBot>(o, "bot", |x: &VaiBot, n| x.kiem(n), nam)?
        }
        _ => return Err(sai(400, "Trường «chung» phải là đối tượng {\"bot\": …} hoặc null.", "invalid_request")),
    };
    let (bot, bang) = vai::sua_so(&state.cau_hinh.data_dir, |so| {
        so.chung.bot = gop_o(so.chung.bot.take(), bot_gui)?;
        let bang = vai::bang_tu_so(so);
        // Ô lấy từ mẫu (kể cả mẫu riêng) cũng phải qua kiểm như ô đặt trực tiếp.
        if let Some(bot) = &so.chung.bot {
            bang.dien_mau(bot).kiem(nam).map_err(|e| format!("kiem:{e}"))?;
        }
        Ok((so.chung.bot.clone(), bang))
    })
    .map_err(loi_sua)?;
    let xem_truoc = vai::khoi(&NguoiNghe::default(), bot.as_ref(), &bang, nam);
    Ok(json!({"chung": {"bot": bot}, "xem_truoc": xem_truoc}))
}

async fn dat(state: &AppState, req: Request) -> Result<Value, LoiApi> {
    can_quan_tri(state, &req)?;
    let than = doc_than_json_mac_dinh(state, req).await?;
    let nam = nam_nay();
    if than.contains_key("chung") {
        return dat_chung(state, &than, nam);
    }
    kiem_khoa_la(&than, &["module", "nguoi_id", "nghe", "bot"])?;
    // Đúng bộ kiểm của `PUT /api/kenh-vao/nguoi`.
    let module = than
        .get("module")
        .and_then(Value::as_str)
        .filter(|s| mau_id_hop_le(s))
        .ok_or_else(|| sai(400, "Trường «module» không hợp lệ.", "invalid_request"))?
        .to_string();
    let nguoi_id = than
        .get("nguoi_id")
        .and_then(Value::as_str)
        .filter(|s| mau_nguoi_gui(s))
        .ok_or_else(|| sai(400, "Trường «nguoi_id» không hợp lệ.", "invalid_request"))?
        .to_string();
    let nghe_gui = doc_o::<NguoiNghe>(&than, "nghe", |x: &NguoiNghe, n| x.kiem(n), nam)?;
    let bot_gui = doc_o::<VaiBot>(&than, "bot", |x: &VaiBot, n| x.kiem(n), nam)?;
    kiem_nguoi_ton_tai(state, &module, &nguoi_id)?;
    let co_bot_gui = bot_gui.is_some();
    // Gộp trong khoá ghi của `sua_so`: trường không gửi giữ nguyên của bản ghi cũ, hai lần sửa không mất nhau.
    let (muc, nghe, bot, bang) = vai::sua_so(&state.cau_hinh.data_dir, |so| {
        let vi_tri = match so.nguoi.iter().position(|x| x.module == module && x.nguoi_id == nguoi_id) {
            Some(i) => i,
            None => {
                so.nguoi.push(vai::BanGhiVai { module: module.clone(), nguoi_id: nguoi_id.clone(), nghe: None, bot: None });
                so.nguoi.len() - 1
            }
        };
        let (muc, nghe, bot_rieng) = {
            let m = &mut so.nguoi[vi_tri];
            m.nghe = gop_o(m.nghe.take(), nghe_gui)?;
            m.bot = gop_o(m.bot.take(), bot_gui)?;
            (m.clone(), m.nghe.clone().unwrap_or_default(), m.bot.clone())
        };
        let bang = vai::bang_tu_so(so);
        // Xem trước đúng vai sẽ dùng thật: bot riêng, không có (hoặc rỗng) thì vai chung.
        let co_bot_rieng = bot_rieng.as_ref().is_some_and(|b| b.co_o());
        let bot = bot_rieng
            .filter(|b| b.co_o())
            .or_else(|| so.chung.bot.clone().filter(|b| b.co_o()));
        // Ô lấy từ mẫu (kể cả mẫu riêng) cũng phải qua kiểm như ô đặt trực tiếp. Nhưng chỉ
        // đổi `nghe` mà vai đang dùng là vai chung kế thừa thì không kiểm vai chung: vai
        // chung sai vẫn phải lưu được tên người nghe.
        if (co_bot_gui || co_bot_rieng)
            && let Some(bot) = &bot
        {
            bang.dien_mau(bot).kiem(nam).map_err(|e| format!("kiem:{e}"))?;
        }
        Ok((muc, nghe, bot, bang))
    })
    .map_err(loi_sua)?;
    let mut ra = gia_tri(&muc)?;
    let xem_truoc = vai::khoi(&nghe, bot.as_ref(), &bang, nam);
    ra.as_object_mut().ok_or_else(loi_kho)?.insert("xem_truoc".to_string(), json!(xem_truoc));
    Ok(ra)
}

/// Bỏ bản ghi vai của một người; chưa có bản ghi là 404 và không ghi lại sổ.
fn bo(state: &AppState, req: &Request) -> Result<Value, LoiApi> {
    can_quan_tri(state, req)?;
    let (mut module, mut nguoi_id) = (None, None);
    for cap in req.uri().query().unwrap_or("").split('&').filter(|c| !c.is_empty()) {
        let (k, v) = cap.split_once('=').unwrap_or((cap, ""));
        match k {
            "module" => module = Some(percent_decode_path(v)),
            "nguoi_id" => nguoi_id = Some(percent_decode_path(v)),
            _ => {}
        }
    }
    let module = module
        .filter(|s| mau_id_hop_le(s))
        .ok_or_else(|| sai(400, "Tham số «module» không hợp lệ.", "invalid_request"))?;
    let nguoi_id = nguoi_id
        .filter(|s| mau_nguoi_gui(s))
        .ok_or_else(|| sai(400, "Tham số «nguoi_id» không hợp lệ.", "invalid_request"))?;
    vai::sua_so(&state.cau_hinh.data_dir, |so| {
        let truoc = so.nguoi.len();
        so.nguoi.retain(|x| !(x.module == module && x.nguoi_id == nguoi_id));
        if so.nguoi.len() == truoc {
            Err("khong_co".to_string())
        } else {
            Ok(())
        }
    })
    .map_err(|e| {
        if e == "khong_co" {
            sai(404, "Không có bản ghi vai của người này.", "nguoi_khong_co")
        } else {
            loi_kho()
        }
    })?;
    Ok(json!({"ok": true}))
}

async fn api_xem(State(state): State<AppState>, req: Request) -> Response {
    match xem(&state, &req) {
        Ok(v) => json_no_store(v),
        Err(e) => loi_no_store(e),
    }
}

async fn api_lua_chon(State(state): State<AppState>, req: Request) -> Response {
    match lua_chon(&state, &req) {
        Ok(v) => json_no_store(v),
        Err(e) => loi_no_store(e),
    }
}

async fn api_dat(State(state): State<AppState>, req: Request) -> Response {
    match dat(&state, req).await {
        Ok(v) => json_no_store(v),
        Err(e) => loi_no_store(e),
    }
}

async fn api_bo(State(state): State<AppState>, req: Request) -> Response {
    match bo(&state, &req) {
        Ok(v) => json_no_store(v),
        Err(e) => loi_no_store(e),
    }
}

pub fn tao_router() -> Router<AppState> {
    Router::new()
        .route("/api/vai", get(api_xem).put(api_dat).delete(api_bo))
        .route("/api/vai/lua-chon", get(api_lua_chon))
}
}
pub mod webhook;

use axum::Router;

use crate::AppState;

/// Trạng thái dùng chung cho toàn bộ các tuyến quản trị `/api/*`.
pub struct TrangThaiQuanTri {
    pub combo: combo::TrangThaiCombo,
    pub sao_luu: sao_luu::TrangThaiSaoLuu,
    pub thiet_bi: thiet_bi::TrangThaiThietBi,
    pub phe_duyet: phe_duyet::TrangThaiPheDuyet,
    pub gui_ra: gui_ra::TrangThaiGuiRa,
    pub webhook: webhook::TrangThaiWebhook,
    pub so_thiet_bi: so_thiet_bi::TrangThaiSoThietBi,
    pub kenh_vao: kenh_vao::TrangThaiKenhVao,
    pub thong_bao: thong_bao::TrangThaiThongBao,
}

impl Default for TrangThaiQuanTri {
    fn default() -> Self {
        Self::moi()
    }
}

impl TrangThaiQuanTri {
    /// Khởi tạo trạng thái mặc định cho tất cả nhóm API quản trị.
    pub fn moi() -> Self {
        Self {
            combo: combo::TrangThaiCombo::moi(),
            sao_luu: sao_luu::TrangThaiSaoLuu::default(),
            thiet_bi: thiet_bi::TrangThaiThietBi::moi(),
            phe_duyet: phe_duyet::TrangThaiPheDuyet::default(),
            gui_ra: gui_ra::TrangThaiGuiRa::moi(),
            webhook: webhook::TrangThaiWebhook::moi(),
            so_thiet_bi: so_thiet_bi::TrangThaiSoThietBi::moi(),
            kenh_vao: kenh_vao::TrangThaiKenhVao::moi(),
            thong_bao: thong_bao::TrangThaiThongBao::default(),
        }
    }
}

/// Dựng `Router` gộp toàn bộ các tuyến quản trị đã chuyển sang Rust.
pub fn tao_router() -> Router<AppState> {
    Router::new()
        .merge(dia_chi::tao_router())
        .merge(nhat_ky_api::tao_router())
        .merge(combo::tao_router())
        .merge(sao_luu::tao_router())
        .merge(thiet_bi::tao_router())
        .merge(phe_duyet::tao_router())
        .merge(tim_kiem::tao_router())
        .merge(cong_cu::tao_router())
        .merge(gui_ra::tao_router())
        .merge(webhook::tao_router())
        .merge(so_thiet_bi::tao_router())
        .merge(kenh_vao::tao_router())
        .merge(thong_bao::tao_router())
        .merge(vai::tao_router())
        .merge(crate::ky_nang::tao_router())
}
