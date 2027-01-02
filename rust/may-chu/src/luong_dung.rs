//! Sổ lượng dùng theo tài khoản đã lưu (bản Rust của `app/luong_dung_tai_khoan.py`, NV197d).
//!
//! - Ghi ở MỘT điểm chung: cổng riêng tư ([`crate::rieng_tu::CongRa`]) bọc mọi lượt gọi của người dùng tới nhà cung cấp dựng
//!   sẵn. Nhà cung cấp chỉ báo tài khoản nào vừa phục vụ bằng [`bao_phuc_vu`] (email, đúng khoá trong bể tài khoản của nó);
//!   cổng đổi (module, email) sang mã tài khoản đã lưu rồi ghi một lượt. Nhà cung cấp không báo thì không ghi: không đoán.
//! - Sổ là `<data>/luong_dung_tai_khoan.json` (số liệu dùng, không phải bí mật), cùng khuôn với bản Python nên trang quản trị đọc
//!   chung (`kho_tk::tom_tat_dung_tu_so`): `{"tai_khoan": {mã: {"ngay": {"YYYY-MM-DD": {...}}, "thay_lan_cuoi", "het_han_muc_den"}}}`.
//! - Lỗi phân loại theo MÃ HTTP (429 hạn mức, 401/403 hết phiên, còn lại khác), không dò chữ. 429 thì đặt `het_han_muc_den` theo
//!   `retry-after` nhà cung cấp gửi, không có thì 1 giờ. Không ghi nội dung hội thoại, không ghi bí mật.
//! - Không bao giờ làm hỏng đường gọi: lỗi đọc, ghi sổ chỉ vào nhật ký.

use std::future::Future;
use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError};

use serde_json::{Map, Value, json};

use crate::AppState;
use crate::api_tai_khoan::kho_tk::{BangPhanLoaiAi, REL_LUONG_DUNG, doc_kho_tai_khoan, ngay_utc_tu_unix};
use crate::api_tai_khoan::tuyen_luu::nha_lien_ket;
use crate::be_tai_khoan::LyDo;
use crate::thoi_gian::unix_now_secs;

const TRAN_NGAY: usize = 90;
const TRAN_TAI_KHOAN: usize = 500;
const CHO_MAC_DINH: i64 = 3600;
const O_NGAY: [&str; 9] = ["luot", "token_vao", "token_ra", "token_uoc_vao", "token_uoc_ra", "loi_han_muc", "loi_het_phien", "loi_khac", "khach_ngat"];

#[derive(Clone, Copy, Default)]
pub(crate) struct Token {
    pub(crate) vao: u64,
    pub(crate) ra: u64,
    pub(crate) uoc_vao: u64,
    pub(crate) uoc_ra: u64,
    tong_that: u64,
    co_that: bool,
}

impl Token {
    /// Cộng các phản hồi riêng trong cùng một lượt.
    pub(crate) fn cong(&mut self, khac: Self) {
        self.vao = self.vao.saturating_add(khac.vao);
        self.ra = self.ra.saturating_add(khac.ra);
        self.uoc_vao = self.uoc_vao.saturating_add(khac.uoc_vao);
        self.uoc_ra = self.uoc_ra.saturating_add(khac.uoc_ra);
        self.tong_that = self.tong_that.saturating_add(khac.tong_that);
        self.co_that |= khac.co_that;
    }

    /// Số liệu cuối một phản hồi, không cộng dồn các khung báo lại cùng một số.
    /// Số ước tính ở ô riêng; đã có số thật của cùng phản hồi thì bỏ số ước tính.
    pub(crate) fn nhan(&mut self, usage: &Value) {
        if usage.is_null() {
            return;
        }
        if usage["uoc_tinh"] == true {
            if !self.co_that {
                self.uoc_vao = usage["prompt_tokens"].as_u64().or_else(|| usage["input_tokens"].as_u64()).unwrap_or(0);
                self.uoc_ra = usage["completion_tokens"].as_u64().or_else(|| usage["output_tokens"].as_u64()).unwrap_or(0);
            }
            return;
        }
        self.co_that = true;
        self.uoc_vao = 0;
        self.uoc_ra = 0;
        if let Some(n) = usage["prompt_tokens"].as_u64().or_else(|| usage["input_tokens"].as_u64()) {
            self.vao = n;
        }
        if let Some(n) = usage["completion_tokens"].as_u64().or_else(|| usage["output_tokens"].as_u64()) {
            self.ra = n;
        }
        self.tong_that = usage["total_tokens"].as_u64().unwrap_or_else(|| self.vao.saturating_add(self.ra));
    }

    fn dung_va_uoc(&self) -> (f64, f64) {
        // Nhiều phản hồi trong một lượt: phần thật và phần ước của phản hồi khác
        // cộng cả hai, phần ước vẫn đánh dấu là ước.
        let uoc = self.uoc_vao.saturating_add(self.uoc_ra) as f64;
        if self.co_that {
            (self.tong_that as f64 + uoc, uoc)
        } else {
            (uoc, uoc)
        }
    }
}

static KHOA: Mutex<()> = Mutex::new(());

/// Trong một lượt: tài khoản phục vụ cuối cùng, và lỗi của từng tài khoản đã thử (email, mã kiểu HTTP, số giây chờ).
#[derive(Default)]
struct Luot {
    phuc_vu: Option<String>,
    loi: Vec<(String, u16, Option<i64>, Option<LyDo>, String)>,
    token: Token,
    kha_nang: String,
    so_dung: Option<f64>,
}

/// Cổng chung khai khả năng của lượt này để sổ tách đợt theo khả năng.
pub(crate) fn dat_kha_nang(kn: &str) {
    let _ = PHUC_VU.try_with(|c| c.lock().unwrap_or_else(PoisonError::into_inner).kha_nang = kn.to_owned());
}

type O = Arc<Mutex<Luot>>;

tokio::task_local! {
    static PHUC_VU: O;
}

/// Nhà cung cấp gọi khi đã chọn tài khoản cho lượt này (gọi lại khi đổi tài khoản: tài khoản cuối cùng được tính).
/// Ngoài một lượt do cổng bọc (ví dụ việc nền) thì không làm gì.
pub fn bao_phuc_vu(email: &str) {
    bao_phuc_vu_voi_token(email, Token::default());
}

pub(crate) fn bao_phuc_vu_voi_token(email: &str, token: Token) {
    let _ = PHUC_VU.try_with(|c| {
        let mut luot = c.lock().unwrap_or_else(PoisonError::into_inner);
        luot.phuc_vu = Some(email.to_owned());
        luot.token = token;
    });
}

/// Giữ đúng lượt khi nguồn báo số liệu sau lúc mở luồng, kể cả khi khách không xin `usage`.
pub(crate) fn nhan_usage() -> impl Fn(&Value) {
    let o = PHUC_VU.try_with(Arc::clone).ok();
    move |usage| {
        if let Some(o) = &o {
            o.lock().unwrap_or_else(PoisonError::into_inner).token.nhan(usage);
        }
    }
}

/// Nhà cung cấp gọi khi một tài khoản hỏng giữa lượt rồi đổi sang tài khoản khác (như bản Python ghi mỗi lần thử): tài khoản
/// hết lượt vẫn được ghi «hết hạn mức» kèm lúc hồi dù tài khoản sau phục vụ được. Ngoài lượt thì không làm gì.
pub fn bao_loi(email: &str, ly_do: LyDo, hoi_sau: Option<u64>) {
    bao_loi_kn(email, ly_do, "", hoi_sau);
}

/// Như [`bao_loi`] nhưng giữ nguyên lý do và khả năng thật: sổ không suy ngược từ mã 429
/// nên phân biệt được «bận vài giây» (`QuaTai`) với «hết lượt» (`HetHanMuc`).
pub fn bao_loi_kn(email: &str, ly_do: LyDo, kn: &str, hoi_sau: Option<u64>) {
    let ma = match ly_do {
        LyDo::HetHanMuc | LyDo::QuaTai => 429,
        LyDo::SaiMatKhau | LyDo::TaiKhoanBiKhoa | LyDo::CanXacMinh | LyDo::PhienHetHan | LyDo::CanDangNhapLai => 401,
        LyDo::LoiMang | LyDo::KhongRo => 502,
    };
    let hoi_sau = hoi_sau.and_then(|g| i64::try_from(g).ok());
    let _ = PHUC_VU.try_with(|c| {
        c.lock().unwrap_or_else(PoisonError::into_inner).loi.push((email.to_owned(), ma, hoi_sau, Some(ly_do), kn.to_owned()))
    });
}

/// Bọc việc sắp đưa vào `tokio::spawn` trong một lượt: tác vụ mới không tự mang ngữ cảnh của lượt, thiếu bước này thì
/// tài khoản nó báo sẽ không được ghi.
pub fn mang_theo<F: Future>(f: F) -> impl Future<Output = F::Output> {
    let o = PHUC_VU.try_with(Arc::clone).ok();
    async move {
        match o {
            Some(o) => PHUC_VU.scope(o, f).await,
            None => f.await,
        }
    }
}

/// Kết quả một lượt cho sổ: lỗi từng tài khoản đã thử và tài khoản phục vụ cuối cùng.
pub(crate) struct BaoCao {
    loi: Vec<(String, u16, Option<i64>, Option<LyDo>, String)>,
    phuc_vu: Option<String>,
    kha_nang: String,
    so_dung: Option<f64>,
    o: O,
}

impl BaoCao {
    pub(crate) fn nhan_usage(&self, usage: &Value) {
        self.o.lock().unwrap_or_else(PoisonError::into_inner).token.nhan(usage);
    }

    /// Số đã dùng đếm từ kết quả thật của lượt ảnh/video (số ảnh, số giây).
    pub(crate) fn dat_so_dung(&self, so: f64) {
        if so.is_finite() && so >= 0.0 {
            self.o.lock().unwrap_or_else(PoisonError::into_inner).so_dung = Some(so);
        }
    }

    /// Token của lượt để ghi sổ, số ước tính vẫn ở ô riêng.
    pub(crate) fn token(&self) -> Token {
        self.o.lock().unwrap_or_else(PoisonError::into_inner).token
    }
}

/// Chạy một lượt gọi và trả kèm những gì nhà cung cấp đã báo.
pub(crate) async fn trong_luot<F: Future>(f: F) -> (F::Output, BaoCao) {
    let o: O = Arc::default();
    let kq = PHUC_VU.scope(Arc::clone(&o), f).await;
    let (phuc_vu, loi, kha_nang, so_dung) = {
        let mut luot = o.lock().unwrap_or_else(PoisonError::into_inner);
        (luot.phuc_vu.take(), std::mem::take(&mut luot.loi), std::mem::take(&mut luot.kha_nang), luot.so_dung.take())
    };
    (kq, BaoCao { loi, phuc_vu, kha_nang, so_dung, o })
}

/// Một dòng chưa vào sổ. Chỉ nằm trong bộ nhớ: máy chủ khởi động lại lúc kho đang lỗi thì mất.
struct DongCho {
    goc: std::path::PathBuf,
    module_id: String,
    email: String,
    ma: u16,
    hoi_sau: Option<i64>,
    ly_do: Option<LyDo>,
    kn: String,
    token: Token,
    so_dung: Option<f64>,
    luc: i64,
}

/// Quá số này thì bỏ dòng cũ nhất.
const TRAN_CHO: usize = 2000;
static CHO_GHI: Mutex<std::collections::VecDeque<DongCho>> = Mutex::new(std::collections::VecDeque::new());
static LUOT_GHI: Mutex<()> = Mutex::new(());

/// Ghi sổ cho tài khoản đã lưu của `module_id`: mỗi lỗi giữa lượt một dòng, rồi kết quả cuối (`ma`, `hoi_sau` = `retry-after`)
/// cho tài khoản phục vụ — trừ khi lượt hỏng và tài khoản ấy đã có dòng lỗi của chính nó (không đếm hai lần).
pub(crate) async fn ghi(state: &AppState, module_id: &str, bc: BaoCao, ma: u16, hoi_sau: Option<i64>) {
    ghi_kn(state, module_id, "chat", bc, ma, hoi_sau).await;
}

/// Như [`ghi`], kèm khả năng thật của lượt để tách đợt đếm theo module + khả năng.
pub(crate) async fn ghi_kn(state: &AppState, module_id: &str, kn_mac_dinh: &str, bc: BaoCao, ma: u16, hoi_sau: Option<i64>) {
    let token = bc.token();
    let so_dung = bc.o.lock().unwrap_or_else(PoisonError::into_inner).so_dung.or(bc.so_dung);
    let kn_cuoi = if bc.kha_nang.is_empty() { kn_mac_dinh.to_owned() } else { bc.kha_nang.clone() };
    let mut dong: Vec<_> = bc.loi.into_iter()
        .map(|(e, ma, cho, ly_do, kn)| (e, ma, cho, ly_do, if kn.is_empty() { kn_mac_dinh.to_owned() } else { kn }, Token::default(), None))
        .collect();
    if let Some(e) = bc.phuc_vu
        && ((200..300).contains(&ma) || ma == 499 || !dong.iter().any(|(x, ..)| *x == e))
    {
        dong.push((e, ma, hoi_sau, None, kn_cuoi, token, so_dung));
    }
    if dong.is_empty() {
        return;
    }
    let luc = unix_now_secs();
    {
        let mut cho = CHO_GHI.lock().unwrap_or_else(PoisonError::into_inner);
        cho.extend(dong.into_iter().map(|(email, ma, hoi_sau, ly_do, kn, token, so_dung)| DongCho {
            goc: state.cau_hinh.data_dir.clone(),
            module_id: module_id.to_owned(),
            email,
            ma,
            hoi_sau,
            ly_do,
            kn,
            token,
            so_dung,
            luc,
        }));
        let thua = cho.len().saturating_sub(TRAN_CHO);
        cho.drain(..thua);
    }
    let state = state.clone();
    let _ = tokio::task::spawn_blocking(move || ghi_cac_dong_cho(&state)).await;
}

/// Mỗi lượt chỉ ghi một lô đã chốt. Dòng đến trong lúc ghi dành cho lượt sau.
fn ghi_cac_dong_cho(state: &AppState) {
    let goc = &state.cau_hinh.data_dir;
    // Một người ghi một lúc, kẻo mốc hết hạn mức cũ ghi sau mốc mới.
    let _luot = LUOT_GHI.lock().unwrap_or_else(PoisonError::into_inner);
    let khoa_cho = || CHO_GHI.lock().unwrap_or_else(PoisonError::into_inner);
    let lo = {
        let mut cho = khoa_cho();
        let (lo, con): (Vec<_>, _) = cho.drain(..).partition(|d| d.goc == *goc);
        *cho = con.into();
        lo
    };
    if lo.is_empty() {
        return;
    }
    let tra_lai = |lo: Vec<DongCho>| {
        let mut cho = khoa_cho();
        for d in lo.into_iter().rev() {
            cho.push_front(d);
        }
        let thua = cho.len().saturating_sub(TRAN_CHO);
        cho.drain(..thua);
    };
    let Ok(kho) = doc_kho_tai_khoan(&state.cau_hinh, state.bo_giai_ma.as_ref()) else {
        tracing::warn!("sổ lượng dùng: không đọc được kho tài khoản, giữ lượt này lại để ghi bù");
        tra_lai(lo);
        return;
    };
    let dong: Vec<_> = lo.into_iter().filter_map(|d| {
        let (id, chinh) = tim_ma(state, &kho, &d.module_id, &d.email)?;
        Some((id, chinh, d))
    }).collect();
    if dong.is_empty() {
        return;
    }
    if let Err(e) = ghi_lo(goc, |ds| {
        for (id, chinh, d) in &dong {
            cap_nhat_dong(ds, id, &d.module_id, *chinh, d.ma, d.ly_do, &d.kn, d.hoi_sau, d.luc, d.token, d.so_dung)?;
        }
        Ok(())
    }) {
        tracing::warn!(chi_tiet = %e, "sổ lượng dùng: không ghi được, giữ lại để ghi bù (không chặn lượt gọi)");
        tra_lai(dong.into_iter().map(|(_, _, d)| d).collect());
    }
}

/// Số giây trong tiêu đề `retry-after` (chỉ nhận số).
pub(crate) fn giay(retry_after: Option<&str>) -> Option<i64> {
    retry_after?.trim().parse::<i64>().ok().filter(|s| *s >= 0)
}

/// Tài khoản đã lưu ứng với email vừa phục vụ, kèm `true` khi `module_id` là module gốc của nó. Đường nối thêm vào tài khoản của
/// module khác (cùng nhóm, đúng như trang Tài khoản ghép) thì trả tài khoản ấy với `false`.
fn tim_ma(state: &AppState, kho: &Map<String, Value>, module_id: &str, email: &str) -> Option<(String, bool)> {
    let email = email.trim();
    if email.is_empty() {
        return None;
    }
    let s = |b: &Value, k: &str| b.get(k).and_then(Value::as_str).unwrap_or("").to_owned();
    let cung: Vec<_> = kho.iter().filter(|(_, b)| s(b, "loai") != "nhap" && s(b, "email").eq_ignore_ascii_case(email)).collect();
    if let Some((id, _)) = cung.iter().find(|(_, b)| s(b, "module_id") == module_id) {
        return Some(((*id).clone(), true));
    }
    let bang = BangPhanLoaiAi::tai(&state.cau_hinh.data_dir);
    cung.into_iter()
        .find(|(_, b)| b.as_object().and_then(|b| nha_lien_ket(state, &bang, b)).is_some_and(|n| n.id() == module_id))
        .map(|(id, _)| (id.clone(), false))
}

#[cfg(test)]
fn ghi_vao_so(data_dir: &Path, id: &str, chinh: bool, ma: u16, hoi_sau: Option<i64>, bay_gio: i64, token: Token) -> Result<(), String> {
    ghi_vao_so_dot(data_dir, id, "", chinh, ma, None, "chat", hoi_sau, bay_gio, token, None)
}

#[cfg(test)]
#[allow(clippy::too_many_arguments)]
fn ghi_vao_so_dot(data_dir: &Path, id: &str, module_id: &str, chinh: bool, ma: u16, ly_do: Option<LyDo>, kn: &str, hoi_sau: Option<i64>, bay_gio: i64, token: Token, so_dung: Option<f64>) -> Result<(), String> {
    ghi_lo(data_dir, |ds| cap_nhat_dong(ds, id, module_id, chinh, ma, ly_do, kn, hoi_sau, bay_gio, token, so_dung))
}

#[cfg(test)]
static THU_CONG_BO: Mutex<Option<(std::path::PathBuf, usize, Option<DongCho>)>> = Mutex::new(None);

/// Đọc và công bố sổ đúng một lần cho cả lô.
fn ghi_lo(data_dir: &Path, cap_nhat: impl FnOnce(&mut Map<String, Value>) -> Result<(), String>) -> Result<(), String> {
    let p = crate::kho::duong_an_toan_trong_goc(data_dir, REL_LUONG_DUNG)?;
    let _khoa = KHOA.lock().unwrap_or_else(PoisonError::into_inner);
    let mut goc = match std::fs::read(&p) {
        Ok(b) => match serde_json::from_slice::<Value>(&b) {
            Ok(Value::Object(o)) if o.get("tai_khoan").is_none_or(Value::is_object) => o,
            _ => {
                // Cất bản hỏng để còn khôi phục lịch sử, rồi ghi sổ mới: mốc hết hạn mức của lượt này vẫn phải được lưu.
                let hong = p.with_extension(format!("hong-{}", crate::kho_web::sinh_token()));
                std::fs::rename(&p, hong).map_err(|e| format!("không cất được sổ hỏng: {e}"))?;
                tracing::warn!("sổ lượng dùng hỏng, đã cất sang tệp .hong và ghi sổ mới");
                Map::new()
            }
        },
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Map::new(),
        Err(e) => return Err(format!("không đọc được sổ: {e}")),
    };
    let ds = goc.entry("tai_khoan").or_insert_with(|| json!({}));
    let ds = ds.as_object_mut().ok_or("sổ hỏng")?;
    cap_nhat(ds)?;
    let raw = serde_json::to_vec(&goc).map_err(|e| e.to_string())?;
    crate::kho::ghi_nguyen_tu_quyen(&p, &raw, 0o644).map_err(|e| e.to_string())?;
    #[cfg(test)]
    if let Some((goc, dem, moi)) = THU_CONG_BO.lock().expect("khoá thử").as_mut()
        && goc.as_path() == data_dir
    {
        *dem += 1;
        if let Some(d) = moi.take() {
            CHO_GHI.lock().expect("hàng chờ").push_back(d);
        }
    }
    Ok(())
}

fn so_json(so: f64) -> Value {
    if so.fract() == 0.0 && so.abs() <= 9_007_199_254_740_992.0 {
        json!(so as i64)
    } else {
        json!(so)
    }
}

fn don_vi_cua(kn: &str) -> &'static str {
    match kn {
        "chat" => "token",
        "anh" | "anh_sua" => "anh",
        "video" => "giay",
        _ => "luot",
    }
}

/// Cập nhật bộ đếm theo đợt của một module + khả năng. Chỉ để hiện ước lượng:
/// không chặn lượt nào; dùng quá trần mà vẫn chạy thì nâng trần.
#[allow(clippy::too_many_arguments)]
fn cap_nhat_dot(ban: &mut Map<String, Value>, module_id: &str, kn: &str, ma: u16, ly_do: Option<LyDo>, hoi_sau: Option<i64>, bay_gio: i64, token: Token, so_dung: Option<f64>) {
    let thanh_cong = (200..300).contains(&ma);
    if !thanh_cong && ly_do != Some(LyDo::HetHanMuc) {
        return;
    }
    let kn = if kn.is_empty() { "chat" } else { kn };
    let dot = ban.entry("dot".to_owned()).or_insert_with(|| json!({}));
    if !dot.is_object() {
        *dot = json!({});
    }
    let Some(dot) = dot.as_object_mut() else { return };
    let khoa = format!("{module_id}|{kn}");
    let muc = dot.entry(khoa).or_insert_with(|| json!({
        "don_vi": don_vi_cua(kn), "tu_luc": bay_gio, "luot": 0, "dung": 0, "uoc": 0,
        "tran": null, "het_luc": null, "hoi_luc": null, "hoi_do_duoc": null, "hoi_uoc": false
    }));
    if !muc.is_object() {
        *muc = json!({"don_vi": don_vi_cua(kn), "tu_luc": bay_gio, "luot": 0, "dung": 0, "uoc": 0,
            "tran": null, "het_luc": null, "hoi_luc": null, "hoi_do_duoc": null, "hoi_uoc": false});
    }
    let Some(muc) = muc.as_object_mut() else { return };
    muc.insert("don_vi".to_owned(), json!(don_vi_cua(kn)));
    let so = |muc: &Map<String, Value>, k: &str| muc.get(k).and_then(Value::as_f64).unwrap_or(0.0);
    if ly_do == Some(LyDo::HetHanMuc) && !thanh_cong {
        let mut het_tu = bay_gio;
        if let Some(het_cu) = muc.get("het_luc").and_then(Value::as_i64) {
            // Chưa tới giờ hồi thì 429 lặp không ghi đè; đã tới giờ hồi mà thử lại
            // vẫn hết thì đây là đợt mới hết ngay, ghi mốc mới bên dưới.
            match muc.get("hoi_luc").and_then(Value::as_i64) {
                Some(hoi_luc) if bay_gio >= hoi_luc => {
                    // Giờ hồi cũ chỉ là ước lượng và nguồn vẫn không nói giờ: vẫn là đợt cũ, đo tiếp từ lúc hết.
                    if hoi_sau.is_none() && muc.get("hoi_uoc").and_then(Value::as_bool) == Some(true) {
                        het_tu = het_cu;
                    }
                    muc.insert("tu_luc".to_owned(), json!(bay_gio));
                    muc.insert("luot".to_owned(), json!(0));
                    muc.insert("dung".to_owned(), json!(0));
                    muc.insert("uoc".to_owned(), json!(0));
                }
                _ => return,
            }
        }
        let dung = so(muc, "dung");
        // Chưa đếm được gì mà đã hết (dùng ở ngoài w2a, hay lượt không đo được) thì chưa biết trần.
        if dung > 0.0 {
            muc.insert("tran".to_owned(), so_json(dung));
        }
        muc.insert("het_luc".to_owned(), json!(het_tu));
        let (hoi_luc, hoi_uoc) = match hoi_sau {
            Some(g) => (Some(bay_gio.saturating_add(g)), false),
            None => match muc.get("hoi_do_duoc").and_then(Value::as_i64) {
                Some(g) => (Some(bay_gio.saturating_add(g)), true),
                None => (None, false),
            },
        };
        muc.insert("hoi_luc".to_owned(), hoi_luc.map_or(Value::Null, |g| json!(g)));
        muc.insert("hoi_uoc".to_owned(), json!(hoi_uoc));
        return;
    }
    if let Some(het_luc) = muc.get("het_luc").and_then(Value::as_i64) {
        let nguon_bao_hoi = muc.get("hoi_luc").and_then(Value::as_i64).is_some()
            && muc.get("hoi_uoc").and_then(Value::as_bool) != Some(true);
        if !nguon_bao_hoi {
            muc.insert("hoi_do_duoc".to_owned(), json!((bay_gio - het_luc).max(0)));
        }
        muc.insert("tu_luc".to_owned(), json!(bay_gio));
        muc.insert("luot".to_owned(), json!(0));
        muc.insert("dung".to_owned(), json!(0));
        muc.insert("uoc".to_owned(), json!(0));
        muc.insert("het_luc".to_owned(), Value::Null);
        muc.insert("hoi_luc".to_owned(), Value::Null);
        muc.insert("hoi_uoc".to_owned(), json!(false));
    }
    let (them, them_uoc) = if kn == "chat" { token.dung_va_uoc() } else { (so_dung.unwrap_or(0.0), 0.0) };
    let dung = so(muc, "dung") + them;
    let uoc = so(muc, "uoc") + them_uoc;
    let luot = muc.get("luot").and_then(Value::as_u64).unwrap_or(0).saturating_add(1);
    muc.insert("luot".to_owned(), json!(luot));
    muc.insert("dung".to_owned(), so_json(dung));
    muc.insert("uoc".to_owned(), so_json(uoc));
    if let Some(tran) = muc.get("tran").and_then(Value::as_f64)
        && dung > tran
    {
        muc.insert("tran".to_owned(), so_json(dung));
    }
}

/// `chinh` = lượt đi bằng module gốc của tài khoản; hết hạn mức ở đường nối thêm không được khoá luôn module gốc.
#[allow(clippy::too_many_arguments)]
fn cap_nhat_dong(ds: &mut Map<String, Value>, id: &str, module_id: &str, chinh: bool, ma: u16, ly_do: Option<LyDo>, kn: &str, hoi_sau: Option<i64>, bay_gio: i64, token: Token, so_dung: Option<f64>) -> Result<(), String> {
    let ban = ds.entry(id.to_owned()).or_insert_with(|| json!({"ngay": {}, "thay_lan_cuoi": 0}));
    if !ban.is_object() {
        *ban = json!({"ngay": {}, "thay_lan_cuoi": 0});
    }
    if !ban["ngay"].is_object() {
        // Chỉ phần ngày hỏng: giữ mốc hết hạn mức.
        ban["ngay"] = json!({});
    }
    let ban = ban.as_object_mut().ok_or("sổ hỏng")?;
    let ngay = ban.get_mut("ngay").and_then(Value::as_object_mut).ok_or("sổ hỏng")?;
    let o = ngay.entry(ngay_utc_tu_unix(bay_gio)).or_insert_with(|| Value::Object(O_NGAY.iter().map(|k| ((*k).to_owned(), json!(0))).collect()));
    if !o.is_object() {
        *o = json!({});
    }
    let cong = |o: &mut Value, k: &str, n: u64| {
        let cu = o.get(k).and_then(Value::as_u64).unwrap_or(0);
        o[k] = json!(cu.saturating_add(n));
    };
    match ma {
        200..=299 => cong(o, "luot", 1),
        429 => cong(o, "loi_han_muc", 1),
        401 | 403 => cong(o, "loi_het_phien", 1),
        499 => cong(o, "khach_ngat", 1),
        _ => cong(o, "loi_khac", 1),
    }
    cong(o, "token_vao", token.vao);
    cong(o, "token_ra", token.ra);
    cong(o, "token_uoc_vao", token.uoc_vao);
    cong(o, "token_uoc_ra", token.uoc_ra);
    if ngay.len() > TRAN_NGAY {
        let mut khoa: Vec<String> = ngay.keys().cloned().collect();
        khoa.sort();
        for k in &khoa[..khoa.len() - TRAN_NGAY] {
            ngay.remove(k);
        }
    }
    cap_nhat_dot(ban, module_id, kn, ma, ly_do, hoi_sau, bay_gio, token, so_dung);
    let cho = match ly_do {
        Some(LyDo::QuaTai) => hoi_sau,
        Some(LyDo::HetHanMuc) | None => Some(hoi_sau.unwrap_or(CHO_MAC_DINH)),
        _ => hoi_sau,
    };
    if ma == 429 && chinh && let Some(cho) = cho {
        ban.insert("het_han_muc_den".to_owned(), json!(bay_gio + cho));
    }
    ban.insert("thay_lan_cuoi".to_owned(), json!(bay_gio));
    if ds.len() > TRAN_TAI_KHOAN {
        let mut xep: Vec<(i64, String)> = ds.iter().map(|(k, b)| (b.get("thay_lan_cuoi").and_then(Value::as_i64).unwrap_or(0), k.clone())).collect();
        xep.sort();
        for (_, k) in &xep[..xep.len() - TRAN_TAI_KHOAN] {
            ds.remove(k);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api_tai_khoan::kho_tk::{doc_so_luong_dung, han_muc_chi_tiet_tu_so, han_muc_theo_duong, tom_tat_dung_tu_so};

    fn tam() -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("w2a-luong-dung-{}-{}", std::process::id(), crate::kho_web::sinh_token()));
        std::fs::create_dir_all(&d).expect("tạo");
        d
    }

    #[test]
    fn ghi_luot_theo_ma_http_va_doc_lai_bang_trang_quan_tri() {
        let d = tam();
        let bay_gio = 1_798_000_000;
        for ma in [200, 200, 429, 401, 500] {
            ghi_vao_so(&d, "tk-1", true, ma, Some(120), bay_gio, Token::default()).expect("ghi");
        }
        let so = doc_so_luong_dung(&d);
        let (dung, _) = tom_tat_dung_tu_so(&so, "tk-1", bay_gio);
        assert_eq!(dung, json!({"hom_nay": 2, "7_ngay": 2}));
        let ngay = &so["tk-1"]["ngay"][ngay_utc_tu_unix(bay_gio)];
        assert_eq!((&ngay["loi_han_muc"], &ngay["loi_het_phien"], &ngay["loi_khac"]), (&json!(1), &json!(1), &json!(1)));
        assert_eq!(so["tk-1"]["het_han_muc_den"], json!(bay_gio + 120));
        assert_eq!(so["tk-1"]["thay_lan_cuoi"], json!(bay_gio));
        ghi_vao_so(&d, "tk-2", false, 429, Some(120), bay_gio, Token::default()).expect("ghi");
        let so = doc_so_luong_dung(&d);
        assert_eq!(so["tk-2"]["ngay"][ngay_utc_tu_unix(bay_gio)]["loi_han_muc"], 1);
        assert!(so["tk-2"]["het_han_muc_den"].is_null(), "đường nối thêm hết lượt không được khoá module gốc");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn so_hong_hay_qua_tran_khong_lam_hong_lan_ghi() {
        let d = tam();
        std::fs::write(d.join(REL_LUONG_DUNG), b"khong phai json").expect("ghi");
        ghi_vao_so(&d, "tk-1", true, 429, None, 1_000_000, Token::default()).expect("ghi đè sổ hỏng");
        assert_eq!(doc_so_luong_dung(&d)["tk-1"]["het_han_muc_den"], json!(1_000_000 + CHO_MAC_DINH));
        // Bản hỏng được cất nguyên, kể cả khi hỏng nhiều lần.
        std::fs::write(d.join(REL_LUONG_DUNG), br#"{"tai_khoan":[1]}"#).expect("ghi");
        ghi_vao_so(&d, "tk-1", true, 429, None, 1_000_000, Token::default()).expect("ghi đè sổ hỏng lần hai");
        let mut hong: Vec<_> = std::fs::read_dir(&d).expect("thư mục").map(|t| t.expect("tệp").path())
            .filter(|p| p.to_string_lossy().contains(".hong-")).map(|p| std::fs::read(p).expect("đọc")).collect();
        hong.sort();
        assert_eq!(hong, [b"khong phai json".to_vec(), br#"{"tai_khoan":[1]}"#.to_vec()]);
        assert_eq!(doc_so_luong_dung(&d)["tk-1"]["het_han_muc_den"], json!(1_000_000 + CHO_MAC_DINH));
        // Chỉ ô ngày hay phần ngày sai kiểu: không sập, không mất mốc hết hạn mức.
        let ngay = ngay_utc_tu_unix(1_000_000);
        for hong in [json!({ngay.as_str(): 5}), json!(7)] {
            let so = json!({"tai_khoan": {"tk-2": {"ngay": hong, "thay_lan_cuoi": 0, "het_han_muc_den": 1_009_000}}});
            std::fs::write(d.join(REL_LUONG_DUNG), so.to_string()).expect("ghi");
            ghi_vao_so(&d, "tk-2", true, 500, None, 1_000_000, Token::default()).expect("ghi qua ô hỏng");
            let so = doc_so_luong_dung(&d);
            assert_eq!((&so["tk-2"]["het_han_muc_den"], &so["tk-2"]["ngay"][ngay.as_str()]["loi_khac"]), (&json!(1_009_000), &json!(1)));
        }
        for i in 0..(TRAN_NGAY as i64 + 5) {
            ghi_vao_so(&d, "tk-1", true, 200, None, 1_000_000 + i * 86_400, Token::default()).expect("ghi");
        }
        assert_eq!(doc_so_luong_dung(&d)["tk-1"]["ngay"].as_object().map(Map::len), Some(TRAN_NGAY));
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Kho tài khoản hay sổ đang lỗi thì dòng không mất: lượt sau ghi bù, đúng thứ tự.
    #[tokio::test]
    async fn kho_loi_thi_giu_lai_luot_sau_ghi_bu() {
        use crate::api_tai_khoan::kho_tk::{REL_TAI_KHOAN_DA_LUU, ghi_kho_tai_khoan, ma_tai_khoan};
        let d = tam();
        let st = AppState::moi(crate::cau_hinh::CauHinh::tu_tra_cuu(|k| match k {
            "WEB2API_DATA" => Some(d.to_string_lossy().into_owned()),
            "WEB2API_ADMIN_KEY" => Some("khoa-quan-tri-gia-kiem-thu-0000000001".to_owned()),
            _ => None,
        }))
        .expect("máy chủ");
        let luot = async |ma, cho| {
            let (_, bc) = trong_luot(async { bao_phuc_vu("tai-khoan-a") }).await;
            ghi(&st, "module-gia", bc, ma, cho).await;
        };
        let kho = d.join(REL_TAI_KHOAN_DA_LUU);
        std::fs::create_dir_all(kho.parent().expect("thư mục")).expect("tạo");
        std::fs::write(&kho, b"hong").expect("ghi");
        luot(429, Some(9000)).await;
        assert!(doc_so_luong_dung(&d).is_empty());
        std::fs::remove_file(&kho).expect("xoá");
        let id = ma_tai_khoan("tai-khoan-a", "");
        let ban = json!({"id": id, "module_id": "module-gia", "email": "tai-khoan-a", "mat_khau": ""});
        ghi_kho_tai_khoan(&st.cau_hinh, &Map::from_iter([(id.clone(), ban)])).expect("lưu kho");
        // Sổ không đọc được (đường dẫn là thư mục).
        std::fs::create_dir(d.join(REL_LUONG_DUNG)).expect("tạo");
        luot(200, None).await;
        std::fs::remove_dir(d.join(REL_LUONG_DUNG)).expect("xoá");
        let truoc = unix_now_secs();
        luot(429, Some(60)).await;
        let so = doc_so_luong_dung(&d);
        let cong = |k: &str| so[&id]["ngay"].as_object().expect("ngày").values().filter_map(|o| o[k].as_u64()).sum::<u64>();
        assert_eq!((cong("luot"), cong("loi_han_muc")), (1, 2));
        let den = so[&id]["het_han_muc_den"].as_i64().expect("mốc");
        assert!((truoc + 60..truoc + 120).contains(&den), "mốc của thông báo mới nhất, không phải của dòng ghi bù");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[tokio::test]
    async fn ghi_bu_mot_lan_va_de_dong_moi_cho_lo_sau() {
        use crate::api_tai_khoan::kho_tk::{REL_TAI_KHOAN_DA_LUU, ghi_kho_tai_khoan, ma_tai_khoan};
        let d = tam();
        let st = AppState::moi(crate::cau_hinh::CauHinh::tu_tra_cuu(|k| match k {
            "WEB2API_DATA" => Some(d.to_string_lossy().into_owned()),
            "WEB2API_ADMIN_KEY" => Some("khoa-quan-tri-gia-kiem-thu-0000000001".to_owned()),
            _ => None,
        }))
        .expect("máy chủ");
        let luot = async |ma, cho| {
            let (_, bc) = trong_luot(async {
                bao_phuc_vu_voi_token("tai-khoan-gia", Token { vao: 3, ra: 2, ..Token::default() });
            }).await;
            ghi(&st, "module-gia", bc, ma, cho).await;
        };
        let kho = d.join(REL_TAI_KHOAN_DA_LUU);
        std::fs::create_dir_all(kho.parent().expect("thư mục")).expect("tạo");
        std::fs::write(&kho, b"hong").expect("ghi");
        luot(429, Some(9000)).await;
        for _ in 0..100 {
            luot(200, None).await;
        }
        assert!(doc_so_luong_dung(&d).is_empty());
        std::fs::remove_file(&kho).expect("xoá");
        let id = ma_tai_khoan("tai-khoan-gia", "");
        let ban = json!({"id": id, "module_id": "module-gia", "email": "tai-khoan-gia", "mat_khau": ""});
        ghi_kho_tai_khoan(&st.cau_hinh, &Map::from_iter([(id.clone(), ban)])).expect("lưu kho");

        // Một dòng đến ngay khi công bố sổ, trước lúc nhả khoá lượt ghi.
        let moi = DongCho {
            goc: d.clone(),
            module_id: "module-gia".to_owned(),
            email: "tai-khoan-gia".to_owned(),
            ma: 200,
            hoi_sau: None,
            ly_do: None,
            kn: "chat".to_owned(),
            token: Token { vao: 11, ra: 7, ..Token::default() },
            so_dung: None,
            luc: unix_now_secs(),
        };
        *THU_CONG_BO.lock().expect("khoá thử") = Some((d.clone(), 0, Some(moi)));
        let truoc = unix_now_secs();
        luot(429, Some(60)).await;
        let sau = unix_now_secs();
        assert_eq!(THU_CONG_BO.lock().expect("khoá thử").as_ref().expect("đếm").1, 1);
        let tong = |so: &Map<String, Value>, k: &str| {
            so[&id]["ngay"].as_object().expect("ngày").values().filter_map(|o| o[k].as_u64()).sum::<u64>()
        };
        let so = doc_so_luong_dung(&d);
        assert_eq!((tong(&so, "luot"), tong(&so, "loi_han_muc")), (100, 2));
        assert_eq!((tong(&so, "token_vao"), tong(&so, "token_ra")), (306, 204));
        let den = so[&id]["het_han_muc_den"].as_i64().expect("mốc");
        assert!((truoc + 60..=sau + 60).contains(&den));

        luot(200, None).await;
        assert_eq!(THU_CONG_BO.lock().expect("khoá thử").take().expect("đếm").1, 2);
        let so = doc_so_luong_dung(&d);
        assert_eq!((tong(&so, "luot"), tong(&so, "loi_han_muc")), (102, 2));
        assert_eq!((tong(&so, "token_vao"), tong(&so, "token_ra")), (320, 213));
        assert_eq!(so[&id]["het_han_muc_den"], json!(den));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn dot_uoc_luong_chot_tran_hoi_va_tach_kha_nang() {
        let d = tam();
        let ghi = |id: &str, module: &str, ma: u16, ly_do: Option<LyDo>, kn: &str, hoi: Option<i64>, luc: i64, token: Token, so: Option<f64>| {
            ghi_vao_so_dot(&d, id, module, true, ma, ly_do, kn, hoi, luc, token, so).expect("ghi");
        };
        let mut uoc = Token::default();
        uoc.nhan(&json!({"prompt_tokens": 40, "completion_tokens": 60, "uoc_tinh": true}));
        ghi("tk-1", "chatgpt-web", 200, None, "chat", None, 1_000, uoc, None);
        let so = doc_so_luong_dung(&d);
        let ngay = &so["tk-1"]["ngay"][ngay_utc_tu_unix(1_000)];
        assert_eq!((&ngay["token_vao"], &ngay["token_uoc_vao"], &ngay["token_uoc_ra"]), (&json!(0), &json!(40), &json!(60)));
        let dot = &so["tk-1"]["dot"]["chatgpt-web|chat"];
        assert_eq!((&dot["don_vi"], &dot["dung"], &dot["uoc"], &dot["tran"]), (&json!("token"), &json!(100), &json!(100), &Value::Null));
        let hm = han_muc_chi_tiet_tu_so(&so, "tk-1");
        assert_eq!(hm["nguon"], "uoc_luong");
        assert_eq!(hm["muc"][0]["nhan"], "Chat ước lượng");
        assert_eq!(hm["muc"][0]["tong"], Value::Null);
        assert_eq!(hm["muc"][0]["da_dung_pct"], Value::Null);
        // Quá tải ngắn hạn không chốt trần, không hiện hết lượt.
        ghi("tk-1", "chatgpt-web", 429, Some(LyDo::QuaTai), "chat", Some(5), 1_010, Token::default(), None);
        let so = doc_so_luong_dung(&d);
        assert_eq!(so["tk-1"]["dot"]["chatgpt-web|chat"]["tran"], Value::Null);
        assert_eq!(so["tk-1"]["dot"]["chatgpt-web|chat"]["het_luc"], Value::Null);
        // Hết lượt chốt trần đúng một lần; 429 lặp không ghi đè.
        ghi("tk-1", "chatgpt-web", 429, Some(LyDo::HetHanMuc), "chat", Some(3_600), 1_020, Token::default(), None);
        ghi("tk-1", "chatgpt-web", 429, Some(LyDo::HetHanMuc), "chat", Some(10), 1_030, Token::default(), None);
        let so = doc_so_luong_dung(&d);
        let dot = &so["tk-1"]["dot"]["chatgpt-web|chat"];
        assert_eq!((&dot["tran"], &dot["het_luc"], &dot["hoi_luc"]), (&json!(100), &json!(1_020), &json!(4_620)));
        // Qua giờ hồi, lượt thành công mở đợt mới, trần cũ còn.
        let mut that = Token::default();
        that.nhan(&json!({"prompt_tokens": 4, "completion_tokens": 6}));
        ghi("tk-1", "chatgpt-web", 200, None, "chat", None, 4_700, that, None);
        // Ảnh/video tách đợt với chat; hết video không đụng ảnh/chat.
        ghi("tk-1", "chatgpt-web", 200, None, "anh", None, 4_800, Token::default(), Some(2.0));
        ghi("tk-1", "chatgpt-web", 200, None, "video", None, 4_810, Token::default(), Some(15.0));
        ghi("tk-1", "chatgpt-web", 429, Some(LyDo::HetHanMuc), "video", Some(600), 4_900, Token::default(), None);
        let so = doc_so_luong_dung(&d);
        assert_eq!(so["tk-1"]["dot"]["chatgpt-web|chat"]["dung"], 10);
        assert_eq!(so["tk-1"]["dot"]["chatgpt-web|chat"]["tran"], 100);
        assert_eq!(so["tk-1"]["dot"]["chatgpt-web|anh"]["dung"], 2);
        assert_eq!(so["tk-1"]["dot"]["chatgpt-web|anh"]["tran"], Value::Null);
        let video = &so["tk-1"]["dot"]["chatgpt-web|video"];
        assert_eq!((&video["don_vi"], &video["dung"], &video["luot"], &video["tran"], &video["hoi_luc"]),
            (&json!("giay"), &json!(15), &json!(1), &json!(15), &json!(5_500)));
        // Chạm trần ước lượng mà vẫn chạy thì vẫn ghi và nâng trần.
        let mut lon = Token::default();
        lon.nhan(&json!({"prompt_tokens": 100, "completion_tokens": 100}));
        ghi("tk-1", "chatgpt-web", 200, None, "chat", None, 5_000, lon, None);
        // Codex tách khỏi ChatGPT web của cùng tài khoản.
        ghi("tk-1", "codex-cli", 200, None, "chat", None, 5_010, that, None);
        let so = doc_so_luong_dung(&d);
        assert_eq!(so["tk-1"]["dot"]["chatgpt-web|chat"]["dung"], 210);
        assert_eq!(so["tk-1"]["dot"]["chatgpt-web|chat"]["tran"], 210);
        assert_eq!(so["tk-1"]["dot"]["codex-cli|chat"]["dung"], 10);
        assert_eq!(han_muc_theo_duong(&so, "tk-1", "web")["token"], 210);
        assert_eq!(han_muc_theo_duong(&so, "tk-1", "web")["uoc_luong"], true);
        assert_eq!(han_muc_theo_duong(&so, "tk-1", "codex")["token"], 10);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn het_khong_bao_gio_hoi_thi_do_roi_muon_va_so_cu_doc_duoc() {
        let d = tam();
        std::fs::write(d.join(REL_LUONG_DUNG), json!({"tai_khoan": {"tk-2": {"ngay": {}, "thay_lan_cuoi": 1}}}).to_string()).expect("sổ cũ");
        let ghi = |ma: u16, ly_do: Option<LyDo>, luc: i64, token: Token| {
            ghi_vao_so_dot(&d, "tk-2", "gemini-web", true, ma, ly_do, "chat", None, luc, token, None).expect("ghi");
        };
        let mut t = Token::default();
        t.nhan(&json!({"prompt_tokens": 50, "completion_tokens": 50, "uoc_tinh": true}));
        ghi(200, None, 1_000, t);
        ghi(429, Some(LyDo::HetHanMuc), 1_100, Token::default());
        let so = doc_so_luong_dung(&d);
        let dot = &so["tk-2"]["dot"]["gemini-web|chat"];
        assert_eq!((&dot["tran"], &dot["hoi_luc"]), (&json!(100), &Value::Null));
        let hm = han_muc_chi_tiet_tu_so(&so, "tk-2");
        assert_eq!(hm["muc"][0]["reset_luc"], Value::Null);
        assert_eq!(han_muc_theo_duong(&so, "tk-2", "web")["het"], true);
        ghi(200, None, 2_000, t);
        let so = doc_so_luong_dung(&d);
        let dot = &so["tk-2"]["dot"]["gemini-web|chat"];
        assert_eq!((&dot["hoi_do_duoc"], &dot["dung"], &dot["luot"]), (&json!(900), &json!(100), &json!(1)));
        ghi(429, Some(LyDo::HetHanMuc), 2_100, Token::default());
        let so = doc_so_luong_dung(&d);
        let dot = &so["tk-2"]["dot"]["gemini-web|chat"];
        assert_eq!((&dot["tran"], &dot["hoi_luc"], &dot["hoi_uoc"]), (&json!(100), &json!(3_000), &json!(true)));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn het_phim_khong_thanh_het_hoi_dap_va_qua_gio_hoi_thi_thoi_bao_het() {
        let d = tam();
        let nay = unix_now_secs();
        let ghi = |module: &str, ma: u16, ly_do: Option<LyDo>, kn: &str, hoi: Option<i64>, luc: i64, token: Token| {
            ghi_vao_so_dot(&d, "tk-3", module, true, ma, ly_do, kn, hoi, luc, token, None).expect("ghi");
        };
        let mut t = Token::default();
        t.nhan(&json!({"prompt_tokens": 50, "completion_tokens": 50}));
        ghi("meta-web", 200, None, "chat", None, nay - 900, t);
        ghi("meta-web", 429, Some(LyDo::HetHanMuc), "video", Some(3_600), nay - 800, Token::default());
        let so = doc_so_luong_dung(&d);
        let web = han_muc_theo_duong(&so, "tk-3", "web");
        assert_eq!((&web["het"], &web["hoi_luc"], &web["luot"]), (&json!(false), &Value::Null, &json!(1)));
        // Hết khi chưa đếm được gì: báo hết nhưng không bịa trần bằng 0.
        let hm = han_muc_chi_tiet_tu_so(&so, "tk-3");
        let video = hm["muc"].as_array().and_then(|m| m.iter().find(|m| m["kha_nang"] == "video")).expect("mục video");
        assert_eq!((&video["tong"], &video["con_lai"], &video["da_dung_pct"], &video["reset_luc"]), (&Value::Null, &json!(0), &json!(100), &json!(nay + 2_800)));
        // Hết hỏi đáp, đã qua giờ hồi: không còn báo hết, đợt mới chưa dùng gì, trần cũ còn.
        ghi("meta-web", 429, Some(LyDo::HetHanMuc), "chat", Some(100), nay - 700, Token::default());
        let so = doc_so_luong_dung(&d);
        let web = han_muc_theo_duong(&so, "tk-3", "web");
        assert_eq!((&web["het"], &web["da_dung_pct"], &web["hoi_luc"], &web["token"]), (&json!(false), &json!(0), &Value::Null, &json!(0)));
        let hm = han_muc_chi_tiet_tu_so(&so, "tk-3");
        let chat = hm["muc"].as_array().and_then(|m| m.iter().find(|m| m["kha_nang"] == "chat")).expect("mục chat");
        assert_eq!((&chat["tong"], &chat["con_lai"], &chat["reset_luc"]), (&json!(100), &json!(100), &Value::Null));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[tokio::test]
    async fn nhieu_phan_hoi_cong_token_moi_phan_mot_lan() {
        let (_, bc) = trong_luot(async {
            let mut tong = Token::default();
            for usage in [
                json!({"input_tokens": 11, "output_tokens": 7}),
                Value::Null,
                json!({"prompt_tokens": 13, "completion_tokens": 5}),
                json!({"prompt_tokens": 100, "completion_tokens": 100, "uoc_tinh": true}),
            ] {
                let mut token = Token::default();
                token.nhan(&usage);
                token.nhan(&usage);
                tong.cong(token);
            }
            bao_phuc_vu_voi_token("tai-khoan-gia", tong);
        }).await;
        assert_eq!(bc.phuc_vu.as_deref(), Some("tai-khoan-gia"));
        let token = bc.o.lock().expect("khoá").token;
        assert_eq!((token.vao, token.ra), (24, 12));
    }

    #[test]
    fn phan_hoi_that_va_phan_hoi_uoc_cong_ca_hai() {
        let mut that = Token::default();
        that.nhan(&json!({"prompt_tokens": 40, "completion_tokens": 60}));
        let mut uoc = Token::default();
        uoc.nhan(&json!({"prompt_tokens": 10, "completion_tokens": 5, "uoc_tinh": true}));
        let mut tong = that;
        tong.cong(uoc);
        assert_eq!(tong.dung_va_uoc(), (115.0, 15.0));
        let mut tong = uoc;
        tong.cong(that);
        assert_eq!(tong.dung_va_uoc(), (115.0, 15.0));
    }

    #[test]
    fn toi_gio_hoi_thu_lai_van_het_thi_ghi_moc_moi() {
        let d = tam();
        let ghi = |ma: u16, ly_do: Option<LyDo>, hoi: Option<i64>, luc: i64, token: Token| {
            ghi_vao_so_dot(&d, "tk-9", "module-gia", true, ma, ly_do, "chat", hoi, luc, token, None).expect("ghi");
        };
        let mut t = Token::default();
        t.nhan(&json!({"prompt_tokens": 50, "completion_tokens": 50}));
        ghi(200, None, None, 1_000, t);
        ghi(429, Some(LyDo::HetHanMuc), Some(3_600), 1_020, Token::default());
        // Chưa tới giờ hồi: mốc cũ giữ nguyên.
        ghi(429, Some(LyDo::HetHanMuc), Some(10), 1_030, Token::default());
        let so = doc_so_luong_dung(&d);
        let dot = &so["tk-9"]["dot"]["module-gia|chat"];
        assert_eq!((&dot["het_luc"], &dot["hoi_luc"]), (&json!(1_020), &json!(4_620)));
        // Đúng giờ hồi thử lại vẫn hết: ghi mốc mới, trần cũ còn, đợt mới chưa dùng.
        ghi(429, Some(LyDo::HetHanMuc), Some(600), 4_620, Token::default());
        let so = doc_so_luong_dung(&d);
        let dot = &so["tk-9"]["dot"]["module-gia|chat"];
        assert_eq!((&dot["het_luc"], &dot["hoi_luc"], &dot["tran"], &dot["dung"]),
            (&json!(4_620), &json!(5_220), &json!(100), &json!(0)));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[tokio::test]
    async fn chi_tinh_tai_khoan_nha_cung_cap_bao_cuoi_cung() {
        let (kq, email) = trong_luot(async {
            bao_phuc_vu("a@vi-du.test");
            bao_phuc_vu("b@vi-du.test");
            7
        })
        .await;
        assert_eq!((kq, email.phuc_vu.as_deref()), (7, Some("b@vi-du.test")));
        assert_eq!(trong_luot(async { 1 }).await.1.phuc_vu, None);
        let (_, bc) = trong_luot(async {
            bao_loi("a@vi-du.test", LyDo::HetHanMuc, Some(30));
            bao_loi("c@vi-du.test", LyDo::PhienHetHan, None);
            bao_phuc_vu("b@vi-du.test");
        })
        .await;
        assert_eq!(bc.loi, vec![
            ("a@vi-du.test".to_owned(), 429, Some(30), Some(LyDo::HetHanMuc), String::new()),
            ("c@vi-du.test".to_owned(), 401, None, Some(LyDo::PhienHetHan), String::new()),
        ]);
        // Việc tách sang tác vụ khác vẫn báo về đúng lượt nhờ `mang_theo`; không bọc thì mất.
        let (_, email) = trong_luot(async { tokio::spawn(mang_theo(async { bao_phuc_vu("d@vi-du.test") })).await.ok() }).await;
        assert_eq!(email.phuc_vu.as_deref(), Some("d@vi-du.test"));
        let (_, email) = trong_luot(async { tokio::spawn(async { bao_phuc_vu("e@vi-du.test") }).await.ok() }).await;
        assert_eq!(email.phuc_vu, None);
        // Ngoài một lượt do cổng bọc: không làm gì, không panic.
        bao_phuc_vu("c@vi-du.test");
    }
}
