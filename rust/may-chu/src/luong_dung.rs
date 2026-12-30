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
const O_NGAY: [&str; 7] = ["luot", "token_vao", "token_ra", "loi_han_muc", "loi_het_phien", "loi_khac", "khach_ngat"];

#[derive(Clone, Copy, Default, serde::Serialize, serde::Deserialize)]
pub(crate) struct Token {
    vao: u64,
    ra: u64,
}

impl Token {
    /// Cộng các phản hồi riêng trong cùng một lượt.
    pub(crate) fn cong(&mut self, khac: Self) {
        self.vao = self.vao.saturating_add(khac.vao);
        self.ra = self.ra.saturating_add(khac.ra);
    }

    /// Số liệu cuối lượt, không cộng dồn các khung báo lại cùng một số.
    pub(crate) fn nhan(&mut self, usage: &Value) {
        if usage["uoc_tinh"] == true {
            return;
        }
        if let Some(n) = usage["prompt_tokens"].as_u64().or_else(|| usage["input_tokens"].as_u64()) {
            self.vao = n;
        }
        if let Some(n) = usage["completion_tokens"].as_u64().or_else(|| usage["output_tokens"].as_u64()) {
            self.ra = n;
        }
    }
}

static KHOA: Mutex<()> = Mutex::new(());

/// Trong một lượt: tài khoản phục vụ cuối cùng, và lỗi của từng tài khoản đã thử (email, mã kiểu HTTP, số giây chờ).
#[derive(Default)]
struct Luot {
    phuc_vu: Option<String>,
    loi: Vec<(String, u16, Option<i64>)>,
    token: Token,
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
    let ma = match ly_do {
        LyDo::HetHanMuc | LyDo::QuaTai => 429,
        LyDo::SaiMatKhau | LyDo::TaiKhoanBiKhoa | LyDo::CanXacMinh | LyDo::PhienHetHan | LyDo::CanDangNhapLai => 401,
        LyDo::LoiMang | LyDo::KhongRo => 502,
    };
    let hoi_sau = hoi_sau.and_then(|g| i64::try_from(g).ok());
    let _ = PHUC_VU.try_with(|c| c.lock().unwrap_or_else(PoisonError::into_inner).loi.push((email.to_owned(), ma, hoi_sau)));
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
    loi: Vec<(String, u16, Option<i64>)>,
    phuc_vu: Option<String>,
    o: O,
}

impl BaoCao {
    pub(crate) fn nhan_usage(&self, usage: &Value) {
        self.o.lock().unwrap_or_else(PoisonError::into_inner).token.nhan(usage);
    }
}

/// Chạy một lượt gọi và trả kèm những gì nhà cung cấp đã báo.
pub(crate) async fn trong_luot<F: Future>(f: F) -> (F::Output, BaoCao) {
    let o: O = Arc::default();
    let kq = PHUC_VU.scope(Arc::clone(&o), f).await;
    let (phuc_vu, loi) = {
        let mut luot = o.lock().unwrap_or_else(PoisonError::into_inner);
        (luot.phuc_vu.take(), std::mem::take(&mut luot.loi))
    };
    (kq, BaoCao { loi, phuc_vu, o })
}

type Dong = (String, u16, Option<i64>, Token);

#[cfg(test)]
type Lo = (String, i64, Vec<Dong>);
type ThuTu = [u64; 2];
type HangCho = std::collections::BTreeMap<std::path::PathBuf, Arc<Mutex<KhoCho>>>;

const MUC_CHO: &str = "luong_dung_cho";
const TRAN_GHI_BU: usize = 32;
const TRAN_DONG_CHO: usize = 4096;
const TRAN_BYTE_CHO: u64 = 8 * 1024 * 1024;
static CHO_GHI: Mutex<HangCho> = Mutex::new(HangCho::new());
static THU_TU_NHAN: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

#[derive(Default)]
struct KhoCho {
    dot: u64,
    sau: String,
}

fn khoa_cho(goc: &Path) -> Arc<Mutex<KhoCho>> {
    let mut cho = CHO_GHI.lock().unwrap_or_else(PoisonError::into_inner);
    Arc::clone(cho.entry(goc.to_path_buf()).or_default())
}

// Mỗi lần khởi động dùng một đợt mới, kể cả khi đồng hồ vẫn cùng giây.
fn dot_ghi(goc: &Path, cho: &mut KhoCho) -> Result<u64, ()> {
    if cho.dot == 0 {
        let p = crate::kho::duong_an_toan_trong_goc(goc, "luong_dung_dot").map_err(|_| ())?;
        let cu = match std::fs::read_to_string(&p) {
            Ok(s) => s.parse::<u64>().map_err(|_| ())?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => 0,
            Err(_) => return Err(()),
        };
        let moi = cu.checked_add(1).ok_or(())?;
        crate::kho::ghi_nguyen_tu_quyen(&p, moi.to_string().as_bytes(), 0o600).map_err(|_| ())?;
        cho.dot = moi;
    }
    Ok(cho.dot)
}

#[cfg(test)]
tokio::task_local! {
    static LUC_THU: i64;
}

#[cfg(test)]
fn giu_lai(cho: &mut Vec<Lo>, module_id: String, luc: i64, dong: Vec<Dong>) {
    cho.push((module_id, luc, dong));
}

type DongCho = (u64, Dong);

#[derive(serde::Deserialize)]
struct TepCho(String, String, i64, Dong, #[serde(default)] ThuTu);

/// Chỉ lấy khỏi lô những dòng đã lưu thành công.
fn luu_cho(goc: &Path, module_id: &str, luc: i64, dot: u64, dong: &mut Vec<DongCho>) -> Result<(), ()> {
    let muc = crate::kho::duong_an_toan_trong_goc(goc, MUC_CHO).map_err(|_| ())?;
    crate::quan_tri::tien_ich::tao_thu_muc_rieng(&muc).map_err(|_| ())?;
    let mut so = 0;
    let mut byte = 0_u64;
    for tep in std::fs::read_dir(&muc).map_err(|_| ())? {
        let tep = tep.map_err(|_| ())?;
        if tep.file_type().map_err(|_| ())?.is_file() {
            so += 1;
            byte = byte.saturating_add(tep.metadata().map_err(|_| ())?.len());
        }
    }
    let mut da_luu = 0;
    let kq = (|| {
        for (stt, d) in dong.iter() {
            let ten = crate::kho_web::sinh_token();
            let raw = serde_json::to_vec(&(&ten, module_id, luc, d, [dot, *stt])).map_err(|_| ())?;
            if so >= TRAN_DONG_CHO || byte.saturating_add(raw.len() as u64) > TRAN_BYTE_CHO {
                return Err(());
            }
            crate::kho::ghi_nguyen_tu_quyen(&muc.join(format!("{ten}.json")), &raw, 0o600).map_err(|_| ())?;
            da_luu += 1;
            so += 1;
            byte += raw.len() as u64;
        }
        Ok(())
    })();
    dong.drain(..da_luu);
    kq
}

/// Duyệt luân phiên, kể cả tệp dang_ghi còn lại từ bản cũ.
fn ghi_bu(state: &AppState, kho: &Map<String, Value>, cho: &mut KhoCho) -> Result<(), ()> {
    let goc = &state.cau_hinh.data_dir;
    let muc = crate::kho::duong_an_toan_trong_goc(goc, MUC_CHO).map_err(|_| ())?;
    let ds = match std::fs::read_dir(&muc) {
        Ok(ds) => ds,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(_) => return Err(()),
    };
    let mut ten_tep = std::collections::BTreeSet::new();
    let mut kq = Ok(());
    for muc_cho in ds {
        let Ok(tep) = muc_cho else {
            kq = Err(());
            continue;
        };
        let Ok(ten) = tep.file_name().into_string() else { continue };
        if ten == "dang_ghi" || ten.ends_with(".json") {
            ten_tep.insert(ten);
        }
    }
    let sau = cho.sau.clone();
    let ds = ten_tep.iter().filter(|t| *t > &sau).chain(ten_tep.iter().filter(|t| *t <= &sau));
    for ten in ds.take(TRAN_GHI_BU) {
        cho.sau.clone_from(ten);
        let ghi_mot = || -> Result<(), ()> {
            let p = crate::kho::duong_an_toan_trong_goc(goc, &format!("{MUC_CHO}/{ten}")).map_err(|_| ())?;
            if !std::fs::symlink_metadata(&p).map_err(|_| ())?.is_file() {
                return Err(());
            }
            let raw = std::fs::read(&p).map_err(|_| ())?;
            let TepCho(dau, module_id, luc, (email, ma, hoi_sau, token), thu_tu) =
                serde_json::from_slice(&raw).map_err(|_| ())?;
            if let Some((id, chinh)) = tim_ma(state, kho, &module_id, &email) {
                ghi_dong(goc, &id, chinh, ma, hoi_sau, luc, token, thu_tu, Some((ten, &dau))).map_err(|_| ())?;
            }
            std::fs::remove_file(p).map_err(|_| ())
        };
        if ghi_mot().is_err() {
            kq = Err(());
        }
    }
    kq
}

fn ghi_lo_theo_thu_tu(
    state: &AppState,
    kho: Option<&Map<String, Value>>,
    module_id: &str,
    luc: i64,
    dong: &mut Vec<DongCho>,
    cho: &mut KhoCho,
) -> Result<(), ()> {
    let goc = &state.cau_hinh.data_dir;
    let dot = dot_ghi(goc, cho)?;
    if let Some(kho) = kho {
        dong.retain(|(stt, (email, ma, hoi_sau, token))| {
            let Some((id, chinh)) = tim_ma(state, kho, module_id, email) else { return false };
            ghi_dong(goc, &id, chinh, *ma, *hoi_sau, luc, *token, [dot, *stt], None).is_err()
        });
        if !dong.is_empty() {
            tracing::warn!("sổ lượng dùng: không ghi được, giữ dòng lại để ghi bù");
        }
        if ghi_bu(state, kho, cho).is_err() {
            tracing::warn!("sổ lượng dùng: chưa ghi bù được");
        }
    } else {
        tracing::warn!("sổ lượng dùng: không đọc được kho tài khoản, giữ lượt lại để ghi bù");
    }
    if !dong.is_empty() {
        luu_cho(goc, module_id, luc, dot, dong)?;
    }
    Ok(())
}

fn danh_so(dong: Vec<Dong>) -> Vec<DongCho> {
    let dau = THU_TU_NHAN.fetch_add(dong.len() as u64, std::sync::atomic::Ordering::Relaxed);
    dong.into_iter().enumerate().map(|(i, d)| (dau + i as u64, d)).collect()
}

#[cfg(test)]
fn ghi_lo(state: &AppState, kho: Option<&Map<String, Value>>, lo: Lo) {
    let (module_id, luc, dong) = lo;
    let khoa = khoa_cho(&state.cau_hinh.data_dir);
    let mut cho = khoa.lock().expect("khoá");
    ghi_lo_theo_thu_tu(state, kho, &module_id, luc, &mut danh_so(dong), &mut cho).expect("ghi lô");
}

/// Ghi sổ cho tài khoản đã lưu của `module_id`: mỗi lỗi giữa lượt một dòng, rồi kết quả cuối (`ma`, `hoi_sau` = `retry-after`)
/// cho tài khoản phục vụ — trừ khi lượt hỏng và tài khoản ấy đã có dòng lỗi của chính nó (không đếm hai lần).
pub(crate) async fn ghi(state: &AppState, module_id: &str, bc: BaoCao, ma: u16, hoi_sau: Option<i64>) {
    let token = bc.o.lock().unwrap_or_else(PoisonError::into_inner).token;
    let mut dong: Vec<Dong> = bc.loi.into_iter().map(|(e, ma, cho)| (e, ma, cho, Token::default())).collect();
    if let Some(e) = bc.phuc_vu
        && ((200..300).contains(&ma) || ma == 499 || !dong.iter().any(|(x, ..)| *x == e))
    {
        dong.push((e, ma, hoi_sau, token));
    }
    if dong.is_empty() {
        return;
    }
    let mut dong = danh_so(dong);
    let luc = unix_now_secs();
    #[cfg(test)]
    let luc = LUC_THU.try_with(|t| *t).unwrap_or(luc);
    let mut da_bao = false;
    loop {
        let (state, module_id) = (state.clone(), module_id.to_owned());
        let kq = tokio::task::spawn_blocking(move || {
            let khoa = khoa_cho(&state.cau_hinh.data_dir);
            let mut cho = khoa.lock().unwrap_or_else(PoisonError::into_inner);
            let kho = doc_kho_tai_khoan(&state.cau_hinh, state.bo_giai_ma.as_ref());
            let _ = ghi_lo_theo_thu_tu(&state, kho.as_ref().ok(), &module_id, luc, &mut dong, &mut cho);
            dong
        }).await;
        let Ok(con) = kq else {
            tracing::warn!("sổ lượng dùng: tác vụ ghi bị ngắt");
            return;
        };
        if con.is_empty() {
            return;
        }
        // Hàng chờ đầy hoặc chưa ghi được: giữ phần còn lại, nhả khoá trước khi chờ.
        if !da_bao {
            tracing::warn!("sổ lượng dùng: chưa lưu được dòng chờ ghi bù, chờ thử lại");
            da_bao = true;
        }
        dong = con;
        tokio::time::sleep(std::time::Duration::from_secs(1)).await;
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
    let stt = THU_TU_NHAN.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    ghi_dong(data_dir, id, chinh, ma, hoi_sau, bay_gio, token, [0, stt], None)
}

/// `chinh` = lượt đi bằng module gốc của tài khoản; hết hạn mức ở đường nối thêm không được khoá luôn module gốc.
fn ghi_dong(data_dir: &Path, id: &str, chinh: bool, ma: u16, hoi_sau: Option<i64>, bay_gio: i64, token: Token, thu_tu: ThuTu, dau: Option<(&str, &str)>) -> Result<(), String> {
    let p = crate::kho::duong_an_toan_trong_goc(data_dir, REL_LUONG_DUNG)?;
    let _khoa = KHOA.lock().unwrap_or_else(PoisonError::into_inner);
    // Sổ hỏng JSON không làm hỏng lần ghi (yêu cầu đã chốt ở test so_hong_hay_qua_tran_khong_lam_hong_lan_ghi):
    // dời bản hỏng sang .hong để còn khôi phục lịch sử, rồi ghi sổ mới kèm mốc hạn mức của lượt này.
    let mut goc = match std::fs::read(&p) {
        Ok(b) => match serde_json::from_slice::<Value>(&b) {
            Ok(Value::Object(goc)) if goc.get("tai_khoan").is_some_and(Value::is_object) => goc,
            Ok(_) => return Err("sổ lượng dùng hỏng, giữ nguyên tệp".to_owned()),
            Err(_) => {
                let hong = p.with_extension("hong");
                if hong.try_exists().map_err(|_| "không kiểm tra được bản sổ hỏng")? {
                    return Err("sổ lượng dùng hỏng, giữ nguyên tệp".to_owned());
                }
                std::fs::rename(&p, &hong).map_err(|_| "không dời được sổ lượng dùng hỏng")?;
                Map::new()
            }
        },
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Map::new(),
        Err(e) => return Err(format!("không đọc được sổ lượng dùng: {e}")),
    };
    if let Some((ten, dau)) = dau {
        if goc.get("dong_ghi_bu").and_then(Value::as_str) == Some(dau) {
            return Ok(());
        }
        // Giữ dấu từng tệp chưa xoá được, kể cả khi dòng khác đã ghi sau nó.
        let da_ghi = goc.entry("cac_dong_ghi_bu").or_insert_with(|| json!({}));
        let da_ghi = da_ghi.as_object_mut().ok_or("sổ lượng dùng hỏng, giữ nguyên tệp")?;
        if da_ghi.get(ten).and_then(Value::as_str) == Some(dau) {
            return Ok(());
        }
        da_ghi.retain(|ten, _| {
            let Ok(p) = crate::kho::duong_an_toan_trong_goc(data_dir, &format!("{MUC_CHO}/{ten}")) else {
                return true;
            };
            !matches!(p.try_exists(), Ok(false))
        });
        da_ghi.insert(ten.to_owned(), json!(dau));
    }
    let ds = goc.entry("tai_khoan").or_insert_with(|| json!({}));
    let ds = ds.as_object_mut().ok_or("sổ lượng dùng hỏng, giữ nguyên tệp")?;
    let ban = ds.entry(id.to_owned()).or_insert_with(|| json!({"ngay": {}, "thay_lan_cuoi": 0}));
    if !ban.get("ngay").is_some_and(Value::is_object) {
        return Err("sổ lượng dùng hỏng, giữ nguyên tệp".to_owned());
    }
    let ban = ban.as_object_mut().ok_or("sổ lượng dùng hỏng, giữ nguyên tệp")?;
    let ngay = ban.get_mut("ngay").and_then(Value::as_object_mut).ok_or("sổ lượng dùng hỏng, giữ nguyên tệp")?;
    let o = ngay.entry(ngay_utc_tu_unix(bay_gio)).or_insert_with(|| Value::Object(O_NGAY.iter().map(|k| ((*k).to_owned(), json!(0))).collect()));
    if !o.is_object() || O_NGAY.iter().any(|k| o.get(k).is_some_and(|v| v.as_u64().is_none())) {
        return Err("sổ lượng dùng hỏng, giữ nguyên tệp".to_owned());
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
    if ngay.len() > TRAN_NGAY {
        let mut khoa: Vec<String> = ngay.keys().cloned().collect();
        khoa.sort();
        for k in &khoa[..khoa.len() - TRAN_NGAY] {
            ngay.remove(k);
        }
    }
    if ma == 429 && chinh {
        let thu_tu_cu = match ban.get("bao_han_muc_thu_tu") {
            Some(v) => serde_json::from_value::<ThuTu>(v.clone()).map_err(|_| "sổ lượng dùng hỏng, giữ nguyên tệp")?,
            None => [0, 0],
        };
        // Cùng giây thì so thứ tự nhận, không so thời điểm hết hạn.
        if ban.get("bao_han_muc_luc").and_then(Value::as_i64)
            .is_none_or(|cu| (bay_gio, thu_tu) > (cu, thu_tu_cu))
        {
            ban.insert("bao_han_muc_luc".to_owned(), json!(bay_gio));
            ban.insert("bao_han_muc_thu_tu".to_owned(), json!(thu_tu));
            ban.insert("het_han_muc_den".to_owned(), json!(bay_gio + hoi_sau.unwrap_or(CHO_MAC_DINH)));
        }
    }
    let lan_cuoi = ban.get("thay_lan_cuoi").and_then(Value::as_i64).unwrap_or(0);
    ban.insert("thay_lan_cuoi".to_owned(), json!(bay_gio.max(lan_cuoi)));
    if ds.len() > TRAN_TAI_KHOAN {
        let mut xep: Vec<(i64, String)> = ds.iter().map(|(k, b)| (b.get("thay_lan_cuoi").and_then(Value::as_i64).unwrap_or(0), k.clone())).collect();
        xep.sort();
        for (_, k) in &xep[..xep.len() - TRAN_TAI_KHOAN] {
            ds.remove(k);
        }
    }
    let raw = serde_json::to_vec(&goc).map_err(|e| e.to_string())?;
    crate::kho::ghi_nguyen_tu_quyen(&p, &raw, 0o644).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api_tai_khoan::kho_tk::{doc_so_luong_dung, tom_tat_dung_tu_so};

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
        ghi_vao_so(&d, "tk-1", true, 429, None, 1_000_000, Token::default()).expect("sổ hỏng JSON không làm hỏng lần ghi");
        assert_eq!(doc_so_luong_dung(&d)["tk-1"]["het_han_muc_den"], json!(1_000_000 + CHO_MAC_DINH), "vẫn lưu mốc hạn mức");
        assert_eq!(
            std::fs::read(d.join(REL_LUONG_DUNG).with_extension("hong")).expect("đọc bản hỏng"),
            b"khong phai json",
            "bản hỏng được dời sang .hong để còn khôi phục"
        );
        for hong in [br#"{"tai_khoan":[]}"#.as_slice(), br#"{"tai_khoan":{"tk-1":{"ngay":[]}}}"#.as_slice()] {
            std::fs::write(d.join(REL_LUONG_DUNG), hong).expect("ghi");
            assert!(ghi_vao_so(&d, "tk-1", true, 429, None, 1_000_000, Token::default()).is_err());
            assert_eq!(std::fs::read(d.join(REL_LUONG_DUNG)).expect("đọc"), hong, "không ghi đè sổ sai cấu trúc");
        }
        std::fs::remove_file(d.join(REL_LUONG_DUNG)).expect("xoá");
        ghi_vao_so(&d, "tk-1", true, 429, None, 1_000_000, Token::default()).expect("khởi tạo sổ mới");
        assert_eq!(doc_so_luong_dung(&d)["tk-1"]["het_han_muc_den"], json!(1_000_000 + CHO_MAC_DINH));
        for i in 0..(TRAN_NGAY as i64 + 5) {
            ghi_vao_so(&d, "tk-1", true, 200, None, 1_000_000 + i * 86_400, Token::default()).expect("ghi");
        }
        assert_eq!(doc_so_luong_dung(&d)["tk-1"]["ngay"].as_object().map(Map::len), Some(TRAN_NGAY));
        let _ = std::fs::remove_dir_all(&d);
    }

    fn may_thu(d: &Path) -> AppState {
        let cau_hinh = crate::cau_hinh::CauHinh::tu_tra_cuu(|ten| match ten {
            "WEB2API_DATA" => Some(d.to_string_lossy().into_owned()),
            "WEB2API_ADMIN_KEY" => Some("khoa-quan-tri-gia-kiem-thu-0000000001".to_owned()),
            _ => None,
        });
        AppState::moi(cau_hinh).expect("tạo máy chủ")
    }

    fn kho_thu(state: &AppState) -> [String; 2] {
        use crate::api_tai_khoan::kho_tk::{ghi_kho_tai_khoan, ma_tai_khoan};

        let mut kho = Map::new();
        let ids = ["tai-khoan-a", "tai-khoan-b"].map(|email| {
            let id = ma_tai_khoan(email, "");
            kho.insert(id.clone(), json!({"id": id, "module_id": "module-gia", "email": email, "mat_khau": ""}));
            id
        });
        ghi_kho_tai_khoan(&state.cau_hinh, &kho).expect("lưu kho giả");
        ids
    }

    async fn ghi_thu(state: &AppState, email: &str, ma: u16, cho: Option<i64>) {
        let (_, bc) = trong_luot(async { bao_phuc_vu(email) }).await;
        LUC_THU.scope(1_000_000, ghi(state, "module-gia", bc, ma, cho)).await;
    }

    #[tokio::test]
    async fn so_hong_lan_hai_khong_mat_lich_su() {
        let d = tam();
        let state = may_thu(&d);
        let [a, _] = kho_thu(&state);
        let p = d.join(REL_LUONG_DUNG);
        let hong = p.with_extension("hong");
        std::fs::write(&hong, b"ban hong cu").expect("bản cũ");
        let lich_su = br#"{"tai_khoan":{"tk-cu":{"ngay":{"2026-01-01":{"luot":17}}}}"#;
        std::fs::write(&p, lich_su).expect("sổ hỏng lần hai");
        ghi_thu(&state, "tai-khoan-a", 200, None).await;
        assert_eq!(std::fs::read(&p).expect("sổ"), lich_su);
        assert_eq!(std::fs::read(&hong).expect("bản cũ"), b"ban hong cu");
        assert_eq!(std::fs::read_dir(d.join(MUC_CHO)).expect("hàng chờ").count(), 1);

        std::fs::write(&p, br#"{"tai_khoan":{}}"#).expect("khôi phục");
        ghi_thu(&state, "tai-khoan-a", 200, None).await;
        let so = doc_so_luong_dung(&d);
        assert_eq!(so[&a]["ngay"][ngay_utc_tu_unix(1_000_000)]["luot"], 2);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn ghi_bu_dong_429_cu_khong_de_moc_het_han_muc_moi_hon() {
        let d = tam();
        ghi_vao_so(&d, "tk-1", true, 429, None, 1_000_100, Token::default()).expect("ghi dòng mới");
        ghi_vao_so(&d, "tk-1", true, 429, None, 1_000_000, Token::default()).expect("ghi bù dòng cũ");
        assert_eq!(doc_so_luong_dung(&d)["tk-1"]["het_han_muc_den"], json!(1_000_100 + CHO_MAC_DINH));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn ghi_bu_429_cu_cho_lau_hon_van_giu_thong_bao_moi() {
        let d = tam();
        ghi_vao_so(&d, "tk-1", true, 429, Some(30), 1_000_010, Token::default()).expect("ghi dòng mới");
        ghi_vao_so(&d, "tk-1", true, 429, Some(120), 1_000_000, Token::default()).expect("ghi bù dòng cũ");
        let so = doc_so_luong_dung(&d);
        assert_eq!(so["tk-1"]["het_han_muc_den"], 1_000_040);
        assert_eq!(so["tk-1"]["ngay"][ngay_utc_tu_unix(1_000_000)]["loi_han_muc"], 2);
        assert_eq!(so["tk-1"]["thay_lan_cuoi"], 1_000_010);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[tokio::test]
    async fn ghi_bu_429_cung_giay_giu_dung_thu_tu_qua_khoi_dong_lai() {
        let d = tam();
        let state = may_thu(&d);
        let [a, _] = kho_thu(&state);
        let p = d.join(REL_LUONG_DUNG);
        std::fs::write(&p, br#"{"tai_khoan":[]}"#).expect("sổ hỏng");
        ghi_thu(&state, "tai-khoan-a", 429, Some(120)).await;
        assert_eq!(std::fs::read_dir(d.join(MUC_CHO)).expect("hàng chờ").count(), 1);

        std::fs::write(&p, br#"{"tai_khoan":{}}"#).expect("khôi phục");
        drop(state);
        CHO_GHI.lock().expect("khoá").remove(&d);
        let state = may_thu(&d);
        ghi_thu(&state, "tai-khoan-a", 429, Some(30)).await;
        let so = doc_so_luong_dung(&d);
        assert_eq!(so[&a]["het_han_muc_den"], 1_000_030);
        assert_eq!(so[&a]["ngay"][ngay_utc_tu_unix(1_000_000)]["loi_han_muc"], 2);
        assert_eq!(std::fs::read_dir(d.join(MUC_CHO)).expect("hàng chờ").count(), 0);

        ghi_thu(&state, "tai-khoan-a", 429, Some(15)).await;
        assert_eq!(doc_so_luong_dung(&d)[&a]["het_han_muc_den"], 1_000_015);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn hang_cho_ghi_bu_giu_moi_dong() {
        let mut cho = Vec::new();
        let dong: Vec<Dong> = (0..=1000).map(|i| (format!("tk-{i}"), 200, None, Token::default())).collect();
        giu_lai(&mut cho, "module-gia".to_owned(), 1_000_000, dong);
        assert_eq!(cho.iter().map(|(_, _, d)| d.len()).sum::<usize>(), 1001);
        assert_eq!(cho[0].2[0].0, "tk-0", "không bỏ dòng cũ nhất khi kho chưa phục hồi");
        assert_eq!(cho[0].1, 1_000_000);
    }

    #[tokio::test]
    async fn hang_cho_day_cho_phuc_hoi_khong_bo_dong() {
        let d = tam();
        let state = may_thu(&d);
        let [a, _] = kho_thu(&state);
        let p = d.join(REL_LUONG_DUNG);
        std::fs::write(&p, br#"{"tai_khoan":[]}"#).expect("sổ hỏng");
        let muc = d.join(MUC_CHO);
        std::fs::create_dir_all(&muc).expect("hàng chờ");
        let day = muc.join("tep-thu");
        std::fs::File::create(&day).expect("tệp thử").set_len(TRAN_BYTE_CHO).expect("đầy");
        let viec = ghi_thu(&state, "tai-khoan-a", 200, None);
        tokio::pin!(viec);
        assert!(tokio::time::timeout(std::time::Duration::from_millis(300), &mut viec).await.is_err());
        assert_eq!(std::fs::read_dir(&muc).expect("hàng chờ").count(), 1);
        assert_eq!(std::fs::metadata(&day).expect("tệp cũ").len(), TRAN_BYTE_CHO);

        std::fs::remove_file(&day).expect("giải phóng chỗ");
        tokio::time::timeout(std::time::Duration::from_secs(5), &mut viec).await.expect("lưu lại");
        assert_eq!(std::fs::read_dir(&muc).expect("hàng chờ").count(), 1);
        std::fs::write(&p, br#"{"tai_khoan":{}}"#).expect("khôi phục");
        ghi_thu(&state, "tai-khoan-a", 200, None).await;
        assert_eq!(doc_so_luong_dung(&d)[&a]["ngay"][ngay_utc_tu_unix(1_000_000)]["luot"], 2);
        assert_eq!(std::fs::read_dir(&muc).expect("hàng chờ").count(), 0);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[tokio::test]
    async fn ghi_bu_tu_dia_khi_kho_va_so_phuc_hoi() {
        let d = tam();
        let tao = || {
            let cau_hinh = crate::cau_hinh::CauHinh::tu_tra_cuu(|ten| match ten {
                "WEB2API_DATA" => Some(d.to_string_lossy().into_owned()),
                "WEB2API_ADMIN_KEY" => Some("khoa-quan-tri-gia-kiem-thu-0000000001".to_owned()),
                _ => None,
            });
            AppState::moi(cau_hinh).expect("tạo máy chủ")
        };
        let state = tao();
        let kho = Map::from_iter([("tk-1".to_owned(), json!({"module_id": "module-gia", "email": "tai-khoan-gia"}))]);
        let lo = |luc, ma, token| ("module-gia".to_owned(), luc, vec![("tai-khoan-gia".to_owned(), ma, None, token)]);
        for _ in 0..2 {
            ghi_lo(&state, None, lo(1_000_000, 200, Token { vao: 7, ra: 3 }));
        }
        let muc = d.join(MUC_CHO);
        assert_eq!(std::fs::read_dir(&muc).expect("hàng chờ").count(), 2);
        assert!(!d.join(REL_LUONG_DUNG).exists());
        drop(state);

        let state = tao();
        let p = d.join(REL_LUONG_DUNG);
        std::fs::write(&p, br#"{"tai_khoan":[]}"#).expect("sổ sai cấu trúc");
        ghi_lo(&state, Some(&kho), lo(1_000_010, 429, Token::default()));
        assert_eq!(std::fs::read_dir(&muc).expect("hàng chờ").count(), 3);
        std::fs::write(&p, br#"{"tai_khoan":{}}"#).expect("khôi phục sổ");
        ghi_lo(&state, Some(&kho), lo(1_000_020, 200, Token::default()));
        let so = doc_so_luong_dung(&d);
        let ngay = &so["tk-1"]["ngay"][ngay_utc_tu_unix(1_000_000)];
        assert_eq!(ngay["luot"], 3);
        assert_eq!(ngay["token_vao"], 14);
        assert_eq!(ngay["token_ra"], 6);
        assert_eq!(ngay["loi_han_muc"], 1);
        assert_eq!(so["tk-1"]["het_han_muc_den"], 1_000_010 + CHO_MAC_DINH);
        assert_eq!(std::fs::read_dir(&muc).expect("hàng chờ").count(), 0);

        ghi_lo(&state, Some(&Map::new()), lo(1_000_030, 200, Token::default()));
        assert_eq!(std::fs::read_dir(&muc).expect("hàng chờ").count(), 0);
        assert_eq!(doc_so_luong_dung(&d), so);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[tokio::test]
    async fn dong_hong_khong_chan_ghi_bu_tai_khoan_khac() {
        let d = tam();
        let state = may_thu(&d);
        let [a, b] = kho_thu(&state);
        let p = d.join(REL_LUONG_DUNG);
        let muc = d.join(MUC_CHO);
        std::fs::write(&p, br#"{"tai_khoan":[]}"#).expect("sổ hỏng");
        ghi_thu(&state, "tai-khoan-a", 200, None).await;
        let tep_a = std::fs::read_dir(&muc).unwrap().next().unwrap().unwrap().path();
        std::fs::rename(tep_a, muc.join("dang_ghi")).expect("dòng đang ghi");
        ghi_thu(&state, "tai-khoan-b", 200, None).await;

        let mut so = json!({"tai_khoan": {}});
        so["tai_khoan"][&a] = json!({"ngay": []});
        std::fs::write(&p, so.to_string()).expect("chỉ A hỏng");
        ghi_thu(&state, "tai-khoan-b", 200, None).await;
        let ngay = ngay_utc_tu_unix(1_000_000);
        assert_eq!(doc_so_luong_dung(&d)[&b]["ngay"][&ngay]["luot"], 2);
        assert!(muc.join("dang_ghi").is_file());
        assert_eq!(std::fs::read_dir(&muc).expect("hàng chờ").count(), 1);

        let mut so: Value = serde_json::from_slice(&std::fs::read(&p).unwrap()).unwrap();
        so["tai_khoan"][&a]["ngay"] = json!({});
        std::fs::write(&p, so.to_string()).expect("khôi phục A");
        ghi_thu(&state, "tai-khoan-b", 200, None).await;
        let so = doc_so_luong_dung(&d);
        assert_eq!(so[&a]["ngay"][&ngay]["luot"], 1);
        assert_eq!(so[&b]["ngay"][&ngay]["luot"], 3);
        assert_eq!(std::fs::read_dir(&muc).expect("hàng chờ").count(), 0);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[tokio::test]
    async fn ghi_bu_luan_phien_qua_tran_dong_hong() {
        let d = tam();
        let state = may_thu(&d);
        let [a, b] = kho_thu(&state);
        let muc = d.join(MUC_CHO);
        std::fs::create_dir_all(&muc).expect("hàng chờ");
        for i in 0..TRAN_GHI_BU {
            std::fs::write(muc.join(format!("a-{i:03}.json")), b"hong").expect("dòng hỏng");
        }
        let dong = json!(["dau-gia", "module-gia", 1_000_000, ["tai-khoan-b", 200, null, {"vao": 7, "ra": 3}]]);
        std::fs::write(muc.join("z.json"), dong.to_string()).expect("dòng hợp lệ");
        ghi_thu(&state, "tai-khoan-a", 200, None).await;
        ghi_thu(&state, "tai-khoan-a", 200, None).await;
        let so = doc_so_luong_dung(&d);
        let ngay = ngay_utc_tu_unix(1_000_000);
        assert_eq!(so[&a]["ngay"][&ngay]["luot"], 2);
        assert_eq!(so[&b]["ngay"][&ngay]["luot"], 1);
        assert_eq!(so[&b]["ngay"][&ngay]["token_vao"], 7);
        assert_eq!(std::fs::read_dir(&muc).expect("hàng chờ").count(), TRAN_GHI_BU);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[tokio::test]
    async fn tep_da_ghi_con_lai_khong_cong_trung_sau_dong_khac() {
        let d = tam();
        let state = may_thu(&d);
        let [a, b] = kho_thu(&state);
        let muc = d.join(MUC_CHO);
        let p = d.join(REL_LUONG_DUNG);
        std::fs::write(&p, br#"{"tai_khoan":[]}"#).expect("sổ hỏng");
        ghi_thu(&state, "tai-khoan-a", 200, None).await;
        let tep = std::fs::read_dir(&muc).unwrap().next().unwrap().unwrap().path();
        let raw = std::fs::read(&tep).expect("dòng A");
        std::fs::write(&p, br#"{"tai_khoan":{}}"#).expect("khôi phục");
        ghi_thu(&state, "tai-khoan-b", 200, None).await;

        // Dựng lại trạng thái đã ghi sổ nhưng chưa xoá được tệp A.
        std::fs::write(&tep, &raw).expect("tệp A còn lại");
        let dong_b = json!(["dau-b", "module-gia", 1_000_000, ["tai-khoan-b", 200, null, {"vao": 0, "ra": 0}]]);
        std::fs::write(muc.join("0.json"), dong_b.to_string()).expect("dòng B");
        ghi_thu(&state, "tai-khoan-b", 200, None).await;
        let so = doc_so_luong_dung(&d);
        let ngay = ngay_utc_tu_unix(1_000_000);
        assert_eq!(so[&a]["ngay"][&ngay]["luot"], 1);
        assert_eq!(so[&b]["ngay"][&ngay]["luot"], 3);
        assert_eq!(std::fs::read_dir(&muc).expect("hàng chờ").count(), 0);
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
        assert_eq!(bc.loi, vec![("a@vi-du.test".to_owned(), 429, Some(30)), ("c@vi-du.test".to_owned(), 401, None)]);
        // Việc tách sang tác vụ khác vẫn báo về đúng lượt nhờ `mang_theo`; không bọc thì mất.
        let (_, email) = trong_luot(async { tokio::spawn(mang_theo(async { bao_phuc_vu("d@vi-du.test") })).await.ok() }).await;
        assert_eq!(email.phuc_vu.as_deref(), Some("d@vi-du.test"));
        let (_, email) = trong_luot(async { tokio::spawn(async { bao_phuc_vu("e@vi-du.test") }).await.ok() }).await;
        assert_eq!(email.phuc_vu, None);
        // Ngoài một lượt do cổng bọc: không làm gì, không panic.
        bao_phuc_vu("c@vi-du.test");
    }
}
