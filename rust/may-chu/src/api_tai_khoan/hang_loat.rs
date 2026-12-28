//! Logic tách dòng hàng loạt, trạng thái lượt chạy, mốc làm mới và kho khôi phục phiên.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use loi_openai_thuan_rs::thuan::{TRAN_TOKEN, nhac_lai};
use serde_json::{Map, Value, json};
use zeroize::Zeroizing;

use crate::AppState;
use crate::kho::{LoiGhiBiMat, doc_tep_bi_mat_rel_json, ghi_tep_bi_mat_rel_json};
use crate::kho_web::{bam_sha256, giai_base32, sinh_token};
use crate::loi::LoiApi;
use crate::xac_thuc_web::loi;

/// Đường dẫn tệp công tắc tự đăng nhập lại khi phiên hết hạn.
pub(crate) const REL_TU_DANG_NHAP_LAI: &str = "bi_mat/_tu_dang_nhap_lai.json";
/// Đường dẫn tệp trạng thái khôi phục phiên nhiều tầng.
pub(crate) const REL_KHOI_PHUC_PHIEN: &str = "bi_mat/khoi_phuc_phien.json";

/// Mã dòng khi module chưa hỗ trợ đăng nhập tự động.
pub(crate) const MA_CHUA_HO_TRO_TU_DONG: &str = "module_chua_ho_tro_dang_nhap_tu_dong";
/// Mã lý do mặc định khi rơi xuống tầng (d).
pub(crate) const MA_LY_DO_MAC_DINH: &str = "khong_tu_khoi_phuc_duoc";

/// Ngưỡng lỗi tầng (b) liên tiếp để ngừng tự đăng nhập.
pub(crate) const HONG_B_TOI_DA: i64 = 2_i64;
/// Ngưỡng rơi tầng (d) liên tiếp bền.
pub(crate) const HONG_D_TOI_DA: i64 = 2_i64;

const PHIEN_BAN_KHOI_PHUC: i64 = 1_i64;
const COOLDOWN_LAM_MOI: Duration = Duration::from_secs(60_u64);
const TRAN_MOC_LAM_MOI: usize = 1000_usize;
const TIEN_TO_COOKIE: &str = "cookie=";
const HUONG_DAN_CAN_NGUOI: &str = "Hãy mở noVNC để đăng nhập tay rồi bấm «Đã xử lý xong».";
const HUONG_DAN_T2_XAC_MINH: &str = "Mở noVNC xử lý bước xác minh rồi bấm «Kiểm tra lại».";

const CAC_TANG_TRANG_THAI: &[&str] = &["a", "b", "c", "d"];
const CAC_TRANG_THAI_BAN_GHI: &[&str] = &["da_chay", "bo_qua"];
const CAC_KET_QUA_BAN_GHI: &[&str] = &["thanh_cong", "that_bai", "bo_qua", "can_nguoi"];
const CAC_LUOT_T2_CHO_PHEP: &[&str] = &[
    "T0-kiem-phien",
    "T1-kiem-lai-1",
    "T1-kiem-lai-2",
    "T2-dang-nhap-lai",
    "T3-kiem-lai-1",
    "T3-kiem-lai-2",
];
const CAC_NGUON_LOI_CHO_PHEP: &[&str] = &[
    "nha_cung_cap",
    "dich_vu_phu",
    "cau_hinh",
    "mang",
    "parser",
    "dieu_phoi",
    "khong_xac_dinh",
];
const CAC_NGUYEN_NHAN_CHO_PHEP: &[&str] = &[
    "thanh_cong",
    "phien_bi_tu_choi",
    "loi_mang",
    "loi_may_chu",
    "sai_cau_truc",
    "thieu_mat_khau",
    "thieu_email",
    "anh_xa_thieu",
    "cau_hinh_thieu",
    "loi_dich_vu",
    "ho_so_dang_mo",
    "ho_so_khong_con",
    "het_tai_khoan",
    "ngung_sau_hai_loi",
    "thu_thach",
    "can_nguoi",
    "khong_ho_tro",
    "tang_truoc_ok",
    "het_duong",
    "khong_co_khoa",
    "dang_nghi",
    "chua_xet",
    "khong_the_kiem_tra",
    "truy_cap_bi_tu_choi",
    "dich_vu_tu_choi",
    "dang_chay",
    "khong_xac_dinh",
];
const CAC_MA_LOI_BAN_GHI: &[&str] = &[
    "",
    "thanh_cong",
    "bo_qua",
    "can_nguoi",
    "sai_chung_thuc",
    "bi_cam",
    "khong_tim_thay",
    "han_muc",
    "yeu_cau_sai",
    "loi_may_chu",
    "loi_mang",
    "loi_khong_ro",
    "het_han",
    "khoa_khong_co",
    "loi_module",
    "sai_mat_khau",
    "thieu_mat_khau",
    "trinh_duyet_none",
    "trinh_duyet_ban",
    "captcha_hoan",
    "khong_lay_phien",
    "het_tai_khoan",
    "loi_dich_vu",
    "cau_hinh_thieu",
    "ngung_sau_hai_loi",
    "phien_bi_tu_choi",
    "anh_xa_thieu",
    "ho_so_dang_mo",
    "ho_so_khong_con",
    "het_tran_thu",
];

fn mo_ta_ma_ly_do(ma: &str) -> &'static str {
    match ma {
        "can_nguoi" => "can_nguoi",
        "man_hinh_can_nguoi" => "gặp màn hình cần người xử lý",
        "thu_thach_truy_cap" => "gặp thử thách truy cập cần người xử lý",
        _ => "không khôi phục được tự động",
    }
}

fn ma_ly_do_hop_le(ma: &str) -> bool {
    matches!(
        ma,
        "can_nguoi" | "man_hinh_can_nguoi" | "thu_thach_truy_cap" | MA_LY_DO_MAC_DINH
    )
}

fn huong_dan_tinh_huong(th: &str) -> Option<&'static str> {
    match th {
        "ho_so_dang_mo" => {
            Some("Hồ sơ trình duyệt đang mở. Hãy đóng hồ sơ (giữ phiên) rồi thử lại.")
        }
        "ho_so_khong_con" => Some(
            "Hồ sơ trình duyệt không còn khả dụng. Hãy tái dùng hồ sơ hoặc đăng nhập lại, rồi bấm «Đã xử lý xong».",
        ),
        "anh_xa_thieu" => {
            Some("Hãy gắn danh tính với đúng hồ sơ và tài khoản trong Khu tài khoản, rồi thử lại.")
        }
        "cau_hinh_thieu" => {
            Some("Hãy cấu hình dịch vụ trình duyệt cho hồ sơ đã gắn, hoặc đăng nhập tay.")
        }
        _ => None,
    }
}

fn tang_bo_qua_hop_le(s: &str) -> bool {
    matches!(
        s,
        "dừng sau tín hiệu cần người ở tầng (a)"
            | "dừng sau tín hiệu cần người ở tầng (b)"
            | "dừng do thử thách cần người xử lý trước khi đăng nhập tự động"
            | "đã đạt ngưỡng dừng sau các lần đăng nhập tự động hỏng"
            | "không bật dùng mật khẩu đã lưu"
            | "không có mật khẩu để đăng nhập tự động"
            | "không giành được trình duyệt; đăng nhập tự động chưa chạy"
            | "không đọc được mật khẩu đã lưu"
            | "chưa lưu mật khẩu; hãy lưu mật khẩu ở Khu tài khoản hoặc đăng nhập tay"
            | "module không cung cấp mật khẩu đã lưu"
            | "module không hỗ trợ đăng nhập tự động"
            | "module không hỗ trợ chuyển sang tài khoản kế"
            | "module không hỗ trợ làm mới phiên"
            | "module không trả mật khẩu lưu theo kiểu an toàn"
            | "chưa gắn đúng danh tính và hồ sơ trình duyệt của tài khoản"
            | "chưa cấu hình được bộ điều khiển cho hồ sơ đã gắn"
            | "tầng (a) thành công nên không cần chạy tiếp"
            | "tầng (b) thành công nên không cần chạy tiếp"
            | "tầng (c) thành công nên không cần chạy tiếp"
    )
}

fn ket_qua_tang_hop_le(s: &str) -> bool {
    matches!(
        s,
        "cần người xử lý"
            | "cần người xử lý trước khi đăng nhập tự động"
            | "đã chuyển sang tài khoản kế"
            | "không còn tài khoản kế khả dụng"
            | "không thành công"
            | "không tra cứu được tài khoản kế"
            | "tài khoản kế trả về mã không hợp lệ"
            | "thành công"
    )
}

fn giu<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

fn dong_ho_thuc_giay() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0.0_f64, |d| d.as_secs_f64())
}

// ── Trạng thái bộ nhớ dùng chung cho `/api/tai-khoan/*` ──────────────────────

#[derive(Default)]
struct QuanLyLuotChay {
    dem: u64,
    hien_tai: Option<LuotChayLuu>,
}

struct LuotChayLuu {
    luot_id: String,
    module_id: String,
    trang_thai_luot: String,
    bat_dau_luc: f64,
    ket_thuc_luc: Option<f64>,
    ket_qua: Vec<BanGhiKetQua>,
}

struct BanGhiKetQua {
    dong: usize,
    email: String,
    trang_thai: &'static str,
    ma_loi: String,
    ma_trang_thai: Option<i64>,
}

/// Trạng thái trong bộ nhớ cho các tuyến vận hành tài khoản.
#[derive(Default)]
pub struct TrangThaiTaiKhoan {
    moc_lam_moi: Mutex<HashMap<String, Instant>>,
    luot_chay: Mutex<QuanLyLuotChay>,
    khoa_khoi_phuc: Mutex<HashSet<String>>,
    /// Khoá lá riêng cho đọc-sửa-ghi `bi_mat/khoi_phuc_phien.json` (tránh deadlock
    /// khi bên gọi như `tuyen_luu.rs` đang giữ `xac_thuc_web.khoa_ghi()`).
    khoa_kho_khoi_phuc: Mutex<()>,
}

/// Guard RAII cho single-flight khôi phục (không giữ `MutexGuard` qua `.await`).
pub(crate) struct LuotKhoiPhucGuard<'a> {
    trang_thai: &'a TrangThaiTaiKhoan,
    khoa: String,
}

impl Drop for LuotKhoiPhucGuard<'_> {
    fn drop(&mut self) {
        giu(&self.trang_thai.khoa_khoi_phuc).remove(&self.khoa);
    }
}

impl TrangThaiTaiKhoan {
    /// Kiểm tra giãn cách 60 giây khi làm mới tài khoản; vượt qua thì ghi mốc mới.
    pub(crate) fn kiem_va_ghi_moc_lam_moi(&self, id: &str) -> Result<(), u64> {
        let mut moc = giu(&self.moc_lam_moi);
        let now = Instant::now();
        if let Some(&cu) = moc.get(id) {
            let da_qua = now.saturating_duration_since(cu);
            if da_qua < COOLDOWN_LAM_MOI {
                let con_lai = COOLDOWN_LAM_MOI.saturating_sub(da_qua);
                let giay = con_lai.as_secs().saturating_add(u64::from(con_lai.subsec_nanos() > 0_u32));
                return Err(giay.max(1_u64));
            }
        }
        if moc.len() >= TRAN_MOC_LAM_MOI {
            moc.retain(|_, &mut t| now.saturating_duration_since(t) < COOLDOWN_LAM_MOI);
        }
        moc.insert(id.to_owned(), now);
        Ok(())
    }

    pub(crate) fn khoa_kho_khoi_phuc(&self) -> MutexGuard<'_, ()> {
        giu(&self.khoa_kho_khoi_phuc)
    }

    pub(crate) fn thu_giu_luot_khoi_phuc(&self, key: &str) -> Option<LuotKhoiPhucGuard<'_>> {
        let mut set = giu(&self.khoa_khoi_phuc);
        if set.contains(key) {
            return None;
        }
        set.insert(key.to_owned());
        Some(LuotKhoiPhucGuard {
            trang_thai: self,
            khoa: key.to_owned(),
        })
    }

    pub(crate) fn bat_dau_luot_bo_qua(
        &self,
        module_id: &str,
        danh_sach: &[DongDaTach],
    ) -> Result<Value, LoiApi> {
        let mut ql = giu(&self.luot_chay);
        if ql
            .hien_tai
            .as_ref()
            .is_some_and(|ht| ht.trang_thai_luot == "dang_chay")
        {
            return Err(loi(
                409_u16,
                "Đã có một lượt đăng nhập hàng loạt đang chạy.",
                "da_co_luot_chay",
            ));
        }
        ql.dem = ql.dem.saturating_add(1_u64);
        let luot_id = format!("luot-{}", ql.dem);
        let now = dong_ho_thuc_giay();
        let ket_qua: Vec<BanGhiKetQua> = danh_sach
            .iter()
            .map(|tk| BanGhiKetQua {
                dong: tk.dong,
                email: tk.email.clone(),
                trang_thai: "bo_qua",
                ma_loi: MA_CHUA_HO_TRO_TU_DONG.to_owned(),
                ma_trang_thai: None,
            })
            .collect();
        let tong = ket_qua.len();
        ql.hien_tai = Some(LuotChayLuu {
            luot_id: luot_id.clone(),
            module_id: module_id.to_owned(),
            trang_thai_luot: "hoan_thanh".to_owned(),
            bat_dau_luc: now,
            ket_thuc_luc: Some(now),
            ket_qua,
        });
        Ok(json!({
            "luot_id": luot_id,
            "module_id": module_id,
            "tong": tong,
        }))
    }

    /// Giữ chỗ cho một lượt đăng nhập lần lượt; giữ chung khoá để tránh hai lượt tranh chấp.
    pub(crate) fn mo_luot(&self, module_id: &str, danh_sach: &[DongDaTach]) -> Result<String, LoiApi> {
        let mut ql = giu(&self.luot_chay);
        if ql
            .hien_tai
            .as_ref()
            .is_some_and(|ht| ht.trang_thai_luot == "dang_chay")
        {
            return Err(loi(
                409_u16,
                "Đã có một lượt đăng nhập hàng loạt đang chạy.",
                "da_co_luot_chay",
            ));
        }
        ql.dem = ql.dem.saturating_add(1_u64);
        let luot_id = format!("luot-{}", ql.dem);
        let now = dong_ho_thuc_giay();
        let ket_qua: Vec<BanGhiKetQua> = danh_sach
            .iter()
            .map(|tk| BanGhiKetQua {
                dong: tk.dong,
                email: tk.email.clone(),
                trang_thai: "cho",
                ma_loi: String::new(),
                ma_trang_thai: None,
            })
            .collect();
        ql.hien_tai = Some(LuotChayLuu {
            luot_id: luot_id.clone(),
            module_id: module_id.to_owned(),
            trang_thai_luot: "dang_chay".to_owned(),
            bat_dau_luc: now,
            ket_thuc_luc: None,
            ket_qua,
        });
        Ok(luot_id)
    }

    /// Ghi kết quả một dòng. Dòng đang đăng nhập dở lúc người dùng bấm «Dừng» vẫn được ghi kết quả thật.
    pub(crate) fn ghi_dong(&self, luot_id: &str, vi_tri: usize, trang_thai: &'static str, ma_loi: &str) {
        let mut ql = giu(&self.luot_chay);
        if let Some(b) = ql.hien_tai.as_mut().filter(|ht| ht.luot_id == luot_id).and_then(|ht| ht.ket_qua.get_mut(vi_tri)) {
            (b.trang_thai, b.ma_loi) = (trang_thai, ma_loi.to_owned());
        }
    }

    pub(crate) fn luot_con_chay(&self, luot_id: &str) -> bool {
        giu(&self.luot_chay).hien_tai.as_ref().is_some_and(|ht| ht.luot_id == luot_id && ht.trang_thai_luot == "dang_chay")
    }

    /// Đóng đúng lượt nếu nó còn chạy, giữ chung khoá để không đóng nhầm lượt mới.
    pub(crate) fn dong_luot(&self, luot_id: &str) {
        let mut ql = giu(&self.luot_chay);
        let Some(ht) = ql.hien_tai.as_mut() else {
            return;
        };
        if ht.luot_id != luot_id || ht.trang_thai_luot != "dang_chay" {
            return;
        }
        ht.trang_thai_luot = "hoan_thanh".to_owned();
        ht.ket_thuc_luc = Some(dong_ho_thuc_giay());
        for b in ht.ket_qua.iter_mut().filter(|b| b.trang_thai == "cho") {
            (b.trang_thai, b.ma_loi) = ("bo_qua", "da_dung".to_owned());
        }
    }

    pub(crate) fn trang_thai_luot(&self) -> Option<Value> {
        let ql = giu(&self.luot_chay);
        let ht = ql.hien_tai.as_ref()?;
        let mut xong = 0_usize;
        let mut dem_loi = 0_usize;
        let mut bo_qua = 0_usize;
        let mut ket_qua_json = Vec::with_capacity(ht.ket_qua.len());
        for b in &ht.ket_qua {
            match b.trang_thai {
                "xong" => xong += 1_usize,
                "loi" => dem_loi += 1_usize,
                "bo_qua" => bo_qua += 1_usize,
                _ => {}
            }
            ket_qua_json.push(json!({
                "dong": b.dong,
                "email": b.email,
                "trang_thai": b.trang_thai,
                "ma_loi": b.ma_loi,
                "ma_trang_thai": b.ma_trang_thai,
            }));
        }
        Some(json!({
            "luot_id": ht.luot_id,
            "module_id": ht.module_id,
            "trang_thai_luot": ht.trang_thai_luot,
            "bat_dau_luc": ht.bat_dau_luc,
            "ket_thuc_luc": ht.ket_thuc_luc,
            "ket_qua": ket_qua_json,
            "tom_tat": {
                "tong": ht.ket_qua.len(),
                "xong": xong,
                "loi": dem_loi,
                "bo_qua": bo_qua,
            },
        }))
    }

    pub(crate) fn dung_luot(&self) -> bool {
        let mut ql = giu(&self.luot_chay);
        let Some(ht) = ql.hien_tai.as_mut() else {
            return false;
        };
        if ht.trang_thai_luot != "dang_chay" {
            return false;
        }
        ht.trang_thai_luot = "hoan_thanh".to_owned();
        ht.ket_thuc_luc = Some(dong_ho_thuc_giay());
        for b in ht.ket_qua.iter_mut().filter(|b| b.trang_thai == "cho") {
            (b.trang_thai, b.ma_loi) = ("bo_qua", "da_dung".to_owned());
        }
        true
    }
}

// ── Kiểm khuôn dữ liệu thuần ─────────────────────────────────────────────────

/// Kiểm tra email ASCII hẹp khớp `^[A-Za-z0-9._%+-]+@[A-Za-z0-9.-]+\.[A-Za-z]{2,}$`.
pub(crate) fn la_email_hop_le_ascii(s: &str) -> bool {
    let Some((local, domain)) = s.split_once('@') else {
        return false;
    };
    if local.is_empty() || domain.contains('@') {
        return false;
    }
    if !local.bytes().all(|b| {
        b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'%' | b'+' | b'-')
    }) {
        return false;
    }
    let Some((host, tld)) = domain.rsplit_once('.') else {
        return false;
    };
    if host.is_empty() || tld.len() < 2_usize {
        return false;
    }
    host.bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-'))
        && tld.bytes().all(|b| b.is_ascii_alphabetic())
}

/// Kiểm tra khoá tài khoản mờ: độ dài 1..=64, ký tự đầu ASCII alphanumeric, còn lại `[A-Za-z0-9_-]`.
pub(crate) fn la_khoa_hop_le(s: &str) -> bool {
    let b = s.as_bytes();
    (1_usize..=64_usize).contains(&b.len())
        && b[0].is_ascii_alphanumeric()
        && b[1..]
            .iter()
            .all(|c| c.is_ascii_alphanumeric() || matches!(*c, b'_' | b'-'))
}

/// Kiểm tra mã hồ sơ trình duyệt: `[a-f0-9]{16,64}`.
pub(crate) fn la_ho_so_hop_le(s: &str) -> bool {
    let b = s.as_bytes();
    (16_usize..=64_usize).contains(&b.len())
        && b.iter().all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(c))
}

fn la_luot_id_hop_le(s: &str) -> bool {
    let parts: Vec<&str> = s.split('.').collect();
    parts.len() == 4_usize
        && parts.iter().all(|p| {
            p.len() == 8_usize
                && p.bytes()
                    .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        })
}

fn la_luc_utc_hop_le(s: &str) -> bool {
    let b = s.as_bytes();
    let (co_ms, tong_len) = match b.len() {
        20_usize => (false, 20_usize),
        24_usize => (true, 24_usize),
        _ => return false,
    };
    if b.len() != tong_len {
        return false;
    }
    let digits = |idxs: &[usize]| idxs.iter().all(|&i| b[i].is_ascii_digit());
    if !digits(&[0, 1, 2, 3, 5, 6, 8, 9, 11, 12, 14, 15, 17, 18]) {
        return false;
    }
    if b[4] != b'-' || b[7] != b'-' || b[10] != b'T' || b[13] != b':' || b[16] != b':' {
        return false;
    }
    if co_ms {
        b[19] == b'.' && digits(&[20, 21, 22]) && b[23] == b'Z'
    } else {
        b[19] == b'Z'
    }
}

// ── Tách dòng tài khoản hàng loạt ────────────────────────────────────────────

#[allow(dead_code)]
pub(crate) enum MaTuHopThu {
    Khong,
    TuEmail,
    Email(String),
}

#[allow(dead_code)]
pub(crate) enum BiMatOtp {
    Ma(Zeroizing<String>),
    Totp(Zeroizing<String>),
}

#[allow(dead_code)]
pub(crate) struct DongDaTach {
    pub(crate) dong: usize,
    pub(crate) email: String,
    pub(crate) loai: &'static str,
    pub(crate) mat_khau: Option<Zeroizing<String>>,
    pub(crate) totp: Option<BiMatOtp>,
    pub(crate) cookie: Option<Zeroizing<String>>,
    pub(crate) ma_tu_hop_thu: MaTuHopThu,
}

impl std::fmt::Debug for DongDaTach {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DongDaTach")
            .field("dong", &self.dong)
            .field("email", &self.email)
            .field("loai", &self.loai)
            .finish()
    }
}

pub(crate) struct LoiDong {
    pub(crate) dong: usize,
    pub(crate) loi: &'static str,
}

pub(crate) struct DongBiTrung {
    pub(crate) dong: usize,
    pub(crate) email: String,
}

fn tach_cot_hop_thu(gia_tri: &str) -> Result<MaTuHopThu, ()> {
    let g = gia_tri.trim();
    if g.is_empty() {
        return Ok(MaTuHopThu::Khong);
    }
    if g.eq_ignore_ascii_case("true") {
        return Ok(MaTuHopThu::TuEmail);
    }
    if g.eq_ignore_ascii_case("false") {
        return Ok(MaTuHopThu::Khong);
    }
    if la_email_hop_le_ascii(g) {
        Ok(MaTuHopThu::Email(g.to_owned()))
    } else {
        Err(())
    }
}

fn kiem_tra_va_tao_otp(otp_tho: &str) -> Result<Option<BiMatOtp>, ()> {
    let s = otp_tho.trim();
    if s.is_empty() {
        return Ok(None);
    }
    if (6_usize..=8_usize).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_digit()) {
        return Ok(Some(BiMatOtp::Ma(Zeroizing::new(s.to_owned()))));
    }
    let mut sach = Zeroizing::new(String::with_capacity(s.len()));
    for c in s.chars() {
        if c.is_whitespace() || c == '-' {
            continue;
        }
        sach.push(c.to_ascii_uppercase());
    }
    if (16_usize..=128_usize).contains(&sach.len())
        && sach
            .bytes()
            .all(|b| b.is_ascii_uppercase() || (b'2'..=b'7').contains(&b))
        && giai_base32(&sach).is_some()
    {
        return Ok(Some(BiMatOtp::Totp(sach)));
    }
    Err(())
}

fn bat_dau_bang_cookie(s: &str) -> Option<&str> {
    if s.len() >= TIEN_TO_COOKIE.len()
        && s.is_char_boundary(TIEN_TO_COOKIE.len())
        && s[..TIEN_TO_COOKIE.len()].eq_ignore_ascii_case(TIEN_TO_COOKIE)
    {
        Some(&s[TIEN_TO_COOKIE.len()..])
    } else {
        None
    }
}

/// Tách văn bản dán hàng loạt thành `(danh_sach, loi, bo_trung)`.
/// Số dòng tính từ 1 (bao gồm dòng trống và dòng `#`).
pub(crate) fn tach_dong(
    van_ban: &str,
    nang_cap_totp: bool,
) -> (Vec<DongDaTach>, Vec<LoiDong>, Vec<DongBiTrung>) {
    let mut danh_sach = Vec::new();
    let mut ds_loi = Vec::new();
    let mut bo_trung = Vec::new();
    let mut da_thay: HashSet<String> = HashSet::new();

    for (idx, dong_tho) in van_ban.lines().enumerate() {
        let so_dong = idx.saturating_add(1_usize);
        let dong = dong_tho.trim();
        if dong.is_empty() || dong.starts_with('#') {
            continue;
        }
        let phan: Vec<&str> = dong.split('|').map(str::trim).collect();
        let email = phan[0];
        if !la_email_hop_le_ascii(email) {
            ds_loi.push(LoiDong {
                dong: so_dong,
                loi: "thiếu email hợp lệ",
            });
            continue;
        }

        let khoa_trung = email.to_ascii_lowercase();
        if da_thay.contains(&khoa_trung) {
            bo_trung.push(DongBiTrung {
                dong: so_dong,
                email: email.to_owned(),
            });
            continue;
        }

        let ban_ghi = match phan.len() {
            1_usize => DongDaTach {
                dong: so_dong,
                email: email.to_owned(),
                loai: "dang_nhap_lai",
                mat_khau: None,
                totp: None,
                cookie: None,
                ma_tu_hop_thu: MaTuHopThu::Khong,
            },
            2_usize => {
                if let Some(sau_tien_to) = bat_dau_bang_cookie(phan[1]) {
                    let gia_tri = sau_tien_to.trim();
                    if gia_tri.is_empty() {
                        ds_loi.push(LoiDong {
                            dong: so_dong,
                            loi: "cookie trống sau 'cookie='",
                        });
                        continue;
                    }
                    DongDaTach {
                        dong: so_dong,
                        email: email.to_owned(),
                        loai: "cookie",
                        mat_khau: None,
                        totp: None,
                        cookie: Some(Zeroizing::new(gia_tri.to_owned())),
                        ma_tu_hop_thu: MaTuHopThu::Khong,
                    }
                } else if !phan[1].is_empty() {
                    DongDaTach {
                        dong: so_dong,
                        email: email.to_owned(),
                        loai: "mat_khau",
                        mat_khau: Some(Zeroizing::new(phan[1].to_owned())),
                        totp: None,
                        cookie: None,
                        ma_tu_hop_thu: MaTuHopThu::Khong,
                    }
                } else {
                    ds_loi.push(LoiDong {
                        dong: so_dong,
                        loi: "thiếu mật khẩu",
                    });
                    continue;
                }
            }
            3_usize => {
                if bat_dau_bang_cookie(phan[1]).is_some() {
                    ds_loi.push(LoiDong {
                        dong: so_dong,
                        loi: "sai khuôn: 'cookie=' chỉ đi với email",
                    });
                    continue;
                }
                if phan[1].is_empty() {
                    ds_loi.push(LoiDong {
                        dong: so_dong,
                        loi: "thiếu mật khẩu",
                    });
                    continue;
                }
                let totp = if phan[2].is_empty() {
                    None
                } else if nang_cap_totp {
                    match kiem_tra_va_tao_otp(phan[2]) {
                        Ok(v) => v,
                        Err(()) => {
                            ds_loi.push(LoiDong {
                                dong: so_dong,
                                loi: "mã OTP hoặc khoá 2FA không hợp lệ",
                            });
                            continue;
                        }
                    }
                } else {
                    Some(BiMatOtp::Ma(Zeroizing::new(phan[2].to_owned())))
                };
                DongDaTach {
                    dong: so_dong,
                    email: email.to_owned(),
                    loai: "mat_khau",
                    mat_khau: Some(Zeroizing::new(phan[1].to_owned())),
                    totp,
                    cookie: None,
                    ma_tu_hop_thu: MaTuHopThu::Khong,
                }
            }
            4_usize => {
                if bat_dau_bang_cookie(phan[1]).is_some() {
                    ds_loi.push(LoiDong {
                        dong: so_dong,
                        loi: "sai khuôn: 'cookie=' chỉ đi với email",
                    });
                    continue;
                }
                if phan[1].is_empty() {
                    ds_loi.push(LoiDong {
                        dong: so_dong,
                        loi: "thiếu mật khẩu",
                    });
                    continue;
                }
                let totp = if phan[2].is_empty() {
                    None
                } else if nang_cap_totp {
                    match kiem_tra_va_tao_otp(phan[2]) {
                        Ok(v) => v,
                        Err(()) => {
                            ds_loi.push(LoiDong {
                                dong: so_dong,
                                loi: "mã OTP hoặc khoá 2FA không hợp lệ",
                            });
                            continue;
                        }
                    }
                } else {
                    Some(BiMatOtp::Ma(Zeroizing::new(phan[2].to_owned())))
                };
                let ma_tu_hop_thu = match tach_cot_hop_thu(phan[3]) {
                    Ok(v) => v,
                    Err(()) => {
                        drop(totp);
                        ds_loi.push(LoiDong {
                            dong: so_dong,
                            loi: "hop_thu sai khuôn",
                        });
                        continue;
                    }
                };
                DongDaTach {
                    dong: so_dong,
                    email: email.to_owned(),
                    loai: "mat_khau",
                    mat_khau: Some(Zeroizing::new(phan[1].to_owned())),
                    totp,
                    cookie: None,
                    ma_tu_hop_thu,
                }
            }
            _ => {
                ds_loi.push(LoiDong {
                    dong: so_dong,
                    loi: "sai khuôn: quá nhiều dấu '|'",
                });
                continue;
            }
        };

        da_thay.insert(khoa_trung);
        danh_sach.push(ban_ghi);
    }

    (danh_sach, ds_loi, bo_trung)
}

/// Kiểm tra danh sách tài khoản cấu trúc (tối đa 20 phần tử) cho `dang-nhap-tu-dong/bat-dau`.
pub(crate) fn tach_danh_sach_tai_khoan(
    danh_sach_tho: &[Value],
) -> Result<(Vec<DongDaTach>, Vec<DongBiTrung>), String> {
    if danh_sach_tho.len() > 20_usize {
        return Err("Danh sách «tai_khoan» vượt quá tối đa 20 phần tử.".to_owned());
    }
    let mut ket_qua = Vec::new();
    let mut bo_trung = Vec::new();
    let mut da_thay: HashSet<String> = HashSet::new();

    for (i, item) in danh_sach_tho.iter().enumerate() {
        let idx = i.saturating_add(1_usize);
        let Some(obj) = item.as_object() else {
            return Err(format!(
                "Phần tử thứ {idx} sai khuôn: phải là đối tượng JSON."
            ));
        };

        let Some(email_raw) = obj.get("email").and_then(Value::as_str) else {
            return Err(format!(
                "Phần tử thứ {idx} sai khuôn: email không hợp lệ."
            ));
        };
        let email = email_raw.trim();
        if !la_email_hop_le_ascii(email) || email.len() > 254_usize {
            return Err(format!(
                "Phần tử thứ {idx} sai khuôn: email không hợp lệ."
            ));
        }

        let Some(mat_khau_raw) = obj.get("mat_khau").and_then(Value::as_str) else {
            return Err(format!(
                "Phần tử thứ {idx} sai khuôn: mật khẩu không hợp lệ (chuỗi 1..256 ký tự, không chứa ký tự điều khiển)."
            ));
        };
        let mk_len = mat_khau_raw.chars().count();
        if !(1_usize..=256_usize).contains(&mk_len)
            || mat_khau_raw.chars().any(|c| (c as u32) < 32_u32 || c == '\x7f')
        {
            return Err(format!(
                "Phần tử thứ {idx} sai khuôn: mật khẩu không hợp lệ (chuỗi 1..256 ký tự, không chứa ký tự điều khiển)."
            ));
        }

        let totp = match obj.get("otp") {
            None | Some(Value::Null) => None,
            Some(Value::String(s)) if s.trim().is_empty() => None,
            Some(Value::String(s)) => {
                if s.chars().count() > 128_usize {
                    return Err(format!(
                        "Phần tử thứ {idx} sai khuôn: trường «otp» không hợp lệ (chuỗi tối đa 128 ký tự)."
                    ));
                }
                match kiem_tra_va_tao_otp(s) {
                    Ok(v) => v,
                    Err(()) => {
                        return Err(format!(
                            "Phần tử thứ {idx} sai khuôn: trường «otp» không hợp lệ (chỉ nhận mã 6-8 số hoặc khoá Base32)."
                        ));
                    }
                }
            }
            Some(_) => {
                return Err(format!(
                    "Phần tử thứ {idx} sai khuôn: trường «otp» không hợp lệ."
                ));
            }
        };

        let ma_tu_hop_thu = match obj.get("ma_tu_hop_thu") {
            None | Some(Value::Null) => MaTuHopThu::Khong,
            Some(Value::Bool(true)) => MaTuHopThu::TuEmail,
            Some(Value::Bool(false)) => MaTuHopThu::Khong,
            Some(Value::String(s)) if la_email_hop_le_ascii(s.trim()) => {
                MaTuHopThu::Email(s.trim().to_owned())
            }
            Some(_) => {
                drop(totp);
                return Err(format!(
                    "Phần tử thứ {idx} sai khuôn: ma_tu_hop_thu không hợp lệ."
                ));
            }
        };

        let khoa_trung = email.to_ascii_lowercase();
        if da_thay.contains(&khoa_trung) {
            drop(totp);
            bo_trung.push(DongBiTrung {
                dong: idx,
                email: email.to_owned(),
            });
            continue;
        }
        da_thay.insert(khoa_trung);
        ket_qua.push(DongDaTach {
            dong: idx,
            email: email.to_owned(),
            loai: "mat_khau",
            mat_khau: Some(Zeroizing::new(mat_khau_raw.to_owned())),
            totp,
            cookie: None,
            ma_tu_hop_thu,
        });
    }

    Ok((ket_qua, bo_trung))
}

// ── Kho trạng thái khôi phục (`bi_mat/khoi_phuc_phien.json`) ─────────────────

pub(crate) fn khoa_trang_thai(module_id: &str, khoa: &str) -> String {
    format!("{module_id}\0{khoa}")
}

pub(crate) fn tao_luot_id_khoi_phuc() -> String {
    let tok = Zeroizing::new(sinh_token());
    let hex = bam_sha256(tok.as_bytes());
    format!("{}.{}.{}.{}", &hex[0..8], &hex[8..16], &hex[16..24], &hex[24..32])
}

fn muc_trang_thai_mac_dinh() -> Map<String, Value> {
    let mut m = Map::new();
    m.insert("hong_b_lien_tiep".to_owned(), json!(0_i64));
    m.insert("hong_d_lien_tiep".to_owned(), json!(0_i64));
    m.insert("ngung_tu_dang_nhap".to_owned(), json!(false));
    m.insert("can_nguoi".to_owned(), json!(false));
    m.insert("ma_ly_do".to_owned(), json!(""));
    m.insert("huong_dan_workspace_mac_dinh".to_owned(), json!(false));
    m.insert("novnc_da_cap_ve".to_owned(), json!(false));
    m.insert("t2_xac_minh".to_owned(), json!(false));
    m.insert("t2_da_thu".to_owned(), json!([]));
    m.insert("tang_da_chay".to_owned(), json!([]));
    m.insert("tang_bo_qua".to_owned(), json!({}));
    m.insert("tang_ket_qua".to_owned(), json!({}));
    m.insert("tinh_huong".to_owned(), Value::Null);
    m.insert("luot_id".to_owned(), json!(""));
    m.insert("tang_chi_tiet".to_owned(), json!([]));
    m
}

fn chuan_hoa_ban_ghi_tang(gia_tri: &Value) -> Option<Value> {
    let obj = gia_tri.as_object()?;
    let tang = obj.get("tang").and_then(Value::as_str)?;
    let trang_thai = obj.get("trang_thai").and_then(Value::as_str)?;
    let ket_qua = obj.get("ket_qua").and_then(Value::as_str)?;
    let luc = obj.get("luc").and_then(Value::as_str)?;
    if !CAC_TANG_TRANG_THAI.contains(&tang)
        || !CAC_TRANG_THAI_BAN_GHI.contains(&trang_thai)
        || !CAC_KET_QUA_BAN_GHI.contains(&ket_qua)
        || !la_luc_utc_hop_le(luc)
    {
        return None;
    }
    let ms_val = obj.get("ms")?;
    if ms_val.is_boolean() {
        return None;
    }
    let ms_f = ms_val.as_f64()?;
    if !ms_f.is_finite() || ms_f < 0.0_f64 || ms_f > 3_600_000.0_f64 {
        return None;
    }
    let ms = ms_f.round() as i64;
    let ma_trang_thai = obj
        .get("ma_trang_thai")
        .and_then(Value::as_i64)
        .filter(|&c| (100_i64..=599_i64).contains(&c));
    let ma_loi = obj
        .get("ma_loi")
        .and_then(Value::as_str)
        .filter(|s| CAC_MA_LOI_BAN_GHI.contains(s))
        .unwrap_or("loi_khong_ro");
    let nguon_loi = obj
        .get("nguon_loi")
        .and_then(Value::as_str)
        .filter(|s| CAC_NGUON_LOI_CHO_PHEP.contains(s))
        .unwrap_or("khong_xac_dinh");
    let nguyen_nhan = obj
        .get("nguyen_nhan")
        .and_then(Value::as_str)
        .filter(|s| CAC_NGUYEN_NHAN_CHO_PHEP.contains(s))
        .unwrap_or("khong_xac_dinh");
    Some(json!({
        "tang": tang,
        "trang_thai": trang_thai,
        "ket_qua": ket_qua,
        "ma_loi": ma_loi,
        "ma_trang_thai": ma_trang_thai,
        "nguon_loi": nguon_loi,
        "nguyen_nhan": nguyen_nhan,
        "luc": luc,
        "ms": ms,
    }))
}

fn chuan_hoa_cac_ban_ghi(gia_tri: Option<&Value>) -> Vec<Value> {
    let Some(arr) = gia_tri.and_then(Value::as_array) else {
        return Vec::new();
    };
    let mut ra = Vec::new();
    let mut da_co: BTreeSet<String> = BTreeSet::new();
    for muc in arr.iter().take(4_usize) {
        let Some(sach) = chuan_hoa_ban_ghi_tang(muc) else {
            continue;
        };
        let Some(tang) = sach.get("tang").and_then(Value::as_str) else {
            continue;
        };
        if da_co.insert(tang.to_owned()) {
            ra.push(sach);
        }
    }
    ra
}

fn chuan_hoa_muc_trang_thai(muc: &Map<String, Value>, phien_ban_hien_hanh: bool) -> Map<String, Value> {
    let mut tt = muc_trang_thai_mac_dinh();
    let hong_b = muc
        .get("hong_b_lien_tiep")
        .and_then(Value::as_i64)
        .unwrap_or(0_i64)
        .clamp(0_i64, HONG_B_TOI_DA);
    let hong_d = muc
        .get("hong_d_lien_tiep")
        .and_then(Value::as_i64)
        .unwrap_or(0_i64)
        .clamp(0_i64, HONG_D_TOI_DA);
    let ngung = muc.get("ngung_tu_dang_nhap").and_then(Value::as_bool) == Some(true)
        || hong_b >= HONG_B_TOI_DA;
    let can_nguoi = muc.get("can_nguoi").and_then(Value::as_bool) == Some(true);

    tt.insert("hong_b_lien_tiep".to_owned(), json!(hong_b));
    tt.insert("hong_d_lien_tiep".to_owned(), json!(hong_d));
    tt.insert("ngung_tu_dang_nhap".to_owned(), json!(ngung));
    tt.insert("can_nguoi".to_owned(), json!(can_nguoi));

    if let Some(arr) = muc.get("tang_da_chay").and_then(Value::as_array) {
        let mut da_chay = Vec::new();
        for v in arr.iter().take(4_usize) {
            if let Some(s) = v.as_str()
                && CAC_TANG_TRANG_THAI.contains(&s)
            {
                da_chay.push(Value::String(s.to_owned()));
            }
        }
        tt.insert("tang_da_chay".to_owned(), Value::Array(da_chay));
    }

    if let Some(obj) = muc.get("tang_bo_qua").and_then(Value::as_object) {
        let mut bo_qua = Map::new();
        for (k, v) in obj {
            if CAC_TANG_TRANG_THAI.contains(&k.as_str())
                && let Some(s) = v.as_str()
                && tang_bo_qua_hop_le(s)
            {
                bo_qua.insert(k.clone(), Value::String(s.to_owned()));
            }
        }
        tt.insert("tang_bo_qua".to_owned(), Value::Object(bo_qua));
    }

    if let Some(obj) = muc.get("tang_ket_qua").and_then(Value::as_object) {
        let mut kq = Map::new();
        for (k, v) in obj {
            if CAC_TANG_TRANG_THAI.contains(&k.as_str())
                && let Some(s) = v.as_str()
                && ket_qua_tang_hop_le(s)
            {
                kq.insert(k.clone(), Value::String(s.to_owned()));
            }
        }
        tt.insert("tang_ket_qua".to_owned(), Value::Object(kq));
    }

    if let Some(th) = muc.get("tinh_huong").and_then(Value::as_str)
        && huong_dan_tinh_huong(th).is_some()
    {
        tt.insert("tinh_huong".to_owned(), Value::String(th.to_owned()));
    }

    if phien_ban_hien_hanh {
        let ma_ly_do = muc.get("ma_ly_do").and_then(Value::as_str).unwrap_or("");
        if ma_ly_do_hop_le(ma_ly_do) {
            tt.insert("ma_ly_do".to_owned(), Value::String(ma_ly_do.to_owned()));
        } else if can_nguoi {
            tt.insert(
                "ma_ly_do".to_owned(),
                Value::String(MA_LY_DO_MAC_DINH.to_owned()),
            );
        }
        tt.insert(
            "huong_dan_workspace_mac_dinh".to_owned(),
            json!(muc.get("huong_dan_workspace_mac_dinh").and_then(Value::as_bool) == Some(true)),
        );
        tt.insert(
            "novnc_da_cap_ve".to_owned(),
            json!(muc.get("novnc_da_cap_ve").and_then(Value::as_bool) == Some(true)),
        );
        tt.insert(
            "t2_xac_minh".to_owned(),
            json!(muc.get("t2_xac_minh").and_then(Value::as_bool) == Some(true)),
        );
        let luot_id = muc
            .get("luot_id")
            .and_then(Value::as_str)
            .filter(|s| la_luot_id_hop_le(s))
            .unwrap_or("");
        tt.insert("luot_id".to_owned(), json!(luot_id));
        tt.insert(
            "tang_chi_tiet".to_owned(),
            Value::Array(chuan_hoa_cac_ban_ghi(muc.get("tang_chi_tiet"))),
        );
        if let Some(arr) = muc.get("t2_da_thu").and_then(Value::as_array) {
            let mut da_thu = Vec::new();
            for v in arr.iter().take(6_usize) {
                if let Some(s) = v.as_str()
                    && CAC_LUOT_T2_CHO_PHEP.contains(&s)
                {
                    da_thu.push(Value::String(s.to_owned()));
                }
            }
            tt.insert("t2_da_thu".to_owned(), Value::Array(da_thu));
        }
    } else if can_nguoi {
        tt.insert("ma_ly_do".to_owned(), json!("can_nguoi"));
    }

    if !can_nguoi {
        tt.insert("tinh_huong".to_owned(), Value::Null);
        tt.insert("ma_ly_do".to_owned(), json!(""));
        tt.insert("hong_d_lien_tiep".to_owned(), json!(0_i64));
        tt.insert("huong_dan_workspace_mac_dinh".to_owned(), json!(false));
        tt.insert("novnc_da_cap_ve".to_owned(), json!(false));
        tt.insert("t2_xac_minh".to_owned(), json!(false));
        tt.insert("t2_da_thu".to_owned(), json!([]));
    }
    tt
}

fn gop_chot(dich: &Map<String, Value>, cu: &Map<String, Value>) -> Map<String, Value> {
    let mut tt = dich.clone();
    let hb_d = dich.get("hong_b_lien_tiep").and_then(Value::as_i64).unwrap_or(0_i64);
    let hb_c = cu.get("hong_b_lien_tiep").and_then(Value::as_i64).unwrap_or(0_i64);
    let hb = hb_d.max(hb_c).min(HONG_B_TOI_DA);
    let hd_d = dich.get("hong_d_lien_tiep").and_then(Value::as_i64).unwrap_or(0_i64);
    let hd_c = cu.get("hong_d_lien_tiep").and_then(Value::as_i64).unwrap_or(0_i64);
    let hd = hd_d.max(hd_c).min(HONG_D_TOI_DA);
    let ngung = dich.get("ngung_tu_dang_nhap").and_then(Value::as_bool) == Some(true)
        || cu.get("ngung_tu_dang_nhap").and_then(Value::as_bool) == Some(true)
        || hb >= HONG_B_TOI_DA;
    tt.insert("hong_b_lien_tiep".to_owned(), json!(hb));
    tt.insert("hong_d_lien_tiep".to_owned(), json!(hd));
    tt.insert("ngung_tu_dang_nhap".to_owned(), json!(ngung));
    let dich_cn = dich.get("can_nguoi").and_then(Value::as_bool) == Some(true);
    let cu_cn = cu.get("can_nguoi").and_then(Value::as_bool) == Some(true);
    if cu_cn && !dich_cn {
        for (k, v) in cu {
            if !matches!(
                k.as_str(),
                "hong_b_lien_tiep" | "hong_d_lien_tiep" | "ngung_tu_dang_nhap"
            ) {
                tt.insert(k.clone(), v.clone());
            }
        }
    }
    tt
}

fn chuan_hoa_kho_trang_thai(du_lieu: &Value) -> Result<Map<String, Value>, String> {
    let obj = du_lieu
        .as_object()
        .ok_or_else(|| "Kho trạng thái khôi phục phải là đối tượng JSON.".to_owned())?;
    let phien_ban_hien_hanh = obj.get("phien_ban").and_then(Value::as_i64) == Some(PHIEN_BAN_KHOI_PHUC);
    let mut ra = Map::new();
    ra.insert("phien_ban".to_owned(), json!(PHIEN_BAN_KHOI_PHUC));

    for (k, v) in obj {
        if k == "phien_ban" || k.len() > 129_usize {
            continue;
        }
        let Some((mod_id, tk)) = k.split_once('\0') else {
            continue;
        };
        if tk.contains('\0') || !la_khoa_hop_le(mod_id) || !la_khoa_hop_le(tk) {
            continue;
        }
        let Some(muc) = v.as_object() else {
            continue;
        };
        ra.insert(k.clone(), Value::Object(chuan_hoa_muc_trang_thai(muc, phien_ban_hien_hanh)));
    }

    // Liên kết 1 bước alias `{"danh_tinh_id": "..."}` trong cùng module.
    let keys: Vec<String> = ra.keys().filter(|k| *k != "phien_ban").cloned().collect();
    for k in keys {
        let Some(dt_id) = obj
            .get(&k)
            .and_then(Value::as_object)
            .and_then(|m| m.get("danh_tinh_id"))
            .and_then(Value::as_str)
            .filter(|s| la_khoa_hop_le(s))
        else {
            continue;
        };
        let Some((mod_id, _)) = k.split_once('\0') else {
            continue;
        };
        let dich = khoa_trang_thai(mod_id, dt_id);
        if dich == k || !ra.contains_key(&dich) {
            continue;
        }
        let dich_la_alias = obj
            .get(&dich)
            .and_then(Value::as_object)
            .is_some_and(|m| m.contains_key("danh_tinh_id"));
        if dich_la_alias {
            continue;
        }
        if let (Some(Value::Object(dich_obj)), Some(Value::Object(cu_obj))) =
            (ra.get(&dich), ra.get(&k))
        {
            let gop = gop_chot(dich_obj, cu_obj);
            ra.insert(dich, Value::Object(gop));
            ra.insert(k, json!({ "danh_tinh_id": dt_id }));
        }
    }

    Ok(ra)
}

fn khoa_ben(du_lieu: &Map<String, Value>, module_id: &str, khoa: &str) -> String {
    let key = khoa_trang_thai(module_id, khoa);
    if let Some(dt_id) = du_lieu
        .get(&key)
        .and_then(Value::as_object)
        .and_then(|m| m.get("danh_tinh_id"))
        .and_then(Value::as_str)
        .filter(|s| la_khoa_hop_le(s))
    {
        khoa_trang_thai(module_id, dt_id)
    } else {
        key
    }
}

pub(crate) fn doc_kho_khoi_phuc(state: &AppState) -> Result<Map<String, Value>, String> {
    match doc_tep_bi_mat_rel_json(&state.cau_hinh, REL_KHOI_PHUC_PHIEN, state.bo_giai_ma.as_ref())? {
        None => {
            let mut m = Map::new();
            m.insert("phien_ban".to_owned(), json!(PHIEN_BAN_KHOI_PHUC));
            Ok(m)
        }
        Some(val) => chuan_hoa_kho_trang_thai(&val),
    }
}

fn ghi_kho_khoi_phuc(state: &AppState, du_lieu: &Map<String, Value>) -> Result<(), LoiGhiBiMat> {
    let mut goi = Map::new();
    goi.insert("phien_ban".to_owned(), json!(PHIEN_BAN_KHOI_PHUC));
    for (k, v) in du_lieu {
        if k != "phien_ban" {
            goi.insert(k.clone(), v.clone());
        }
    }
    let chuan = chuan_hoa_kho_trang_thai(&Value::Object(goi)).map_err(LoiGhiBiMat::LoiKho)?;
    ghi_tep_bi_mat_rel_json(
        &state.cau_hinh,
        REL_KHOI_PHUC_PHIEN,
        &Value::Object(chuan),
        false,
    )
}

pub(crate) fn tom_tat_tien_trinh(
    tang_da_chay: &[String],
    tang_bo_qua: &Map<String, Value>,
    tang_ket_qua: &Map<String, Value>,
) -> String {
    let mut phan = Vec::new();
    if !tang_da_chay.is_empty() {
        let ds: Vec<String> = tang_da_chay
            .iter()
            .map(|t| format!("tầng ({t})"))
            .collect();
        phan.push(format!("Đã chạy {}", ds.join(", ")));
    } else {
        phan.push("Chưa chạy tầng khôi phục nào".to_owned());
    }
    for (t, kq) in tang_ket_qua {
        if let Some(s) = kq.as_str() {
            phan.push(format!("kết quả tầng ({t}): {s}"));
        }
    }
    for (t, ly_do) in tang_bo_qua {
        if let Some(s) = ly_do.as_str() {
            phan.push(format!("bỏ qua tầng ({t}): {s}"));
        }
    }
    format!("{}.", phan.join("; "))
}

pub(crate) fn trang_thai_khoi_phuc_mac_dinh() -> Map<String, Value> {
    let mut m = Map::new();
    m.insert("hong_b_lien_tiep".to_owned(), json!(0_i64));
    m.insert("hong_d_lien_tiep".to_owned(), json!(0_i64));
    m.insert("ngung_tu_dang_nhap".to_owned(), json!(false));
    m.insert("can_nguoi".to_owned(), json!(false));
    m.insert("huong_dan".to_owned(), json!(""));
    m.insert("ly_do".to_owned(), json!(""));
    m.insert("tang_da_chay".to_owned(), json!([]));
    m.insert("tang_bo_qua".to_owned(), json!({}));
    m.insert("tang_ket_qua".to_owned(), json!({}));
    m.insert("tinh_huong".to_owned(), Value::Null);
    m.insert("luot_id".to_owned(), json!(""));
    m.insert("tang_chi_tiet".to_owned(), json!([]));
    m
}

fn trinh_bay_trang_thai(tt: &Map<String, Value>, khoa_tt: &str) -> Map<String, Value> {
    let mut ra = trang_thai_khoi_phuc_mac_dinh();
    let hb = tt.get("hong_b_lien_tiep").and_then(Value::as_i64).unwrap_or(0_i64);
    let hd = tt.get("hong_d_lien_tiep").and_then(Value::as_i64).unwrap_or(0_i64);
    let ngung = tt.get("ngung_tu_dang_nhap").and_then(Value::as_bool) == Some(true);
    let can_nguoi = tt.get("can_nguoi").and_then(Value::as_bool) == Some(true);
    let tang_da_chay: Vec<String> = tt
        .get("tang_da_chay")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default();
    let tang_bo_qua = tt
        .get("tang_bo_qua")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    let tang_ket_qua = tt
        .get("tang_ket_qua")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    let tinh_huong = tt.get("tinh_huong").cloned().unwrap_or(Value::Null);
    let luot_id = tt
        .get("luot_id")
        .and_then(Value::as_str)
        .filter(|s| la_luot_id_hop_le(s))
        .unwrap_or("");
    let tang_chi_tiet = chuan_hoa_cac_ban_ghi(tt.get("tang_chi_tiet"));

    ra.insert("hong_b_lien_tiep".to_owned(), json!(hb));
    ra.insert("hong_d_lien_tiep".to_owned(), json!(hd));
    ra.insert("ngung_tu_dang_nhap".to_owned(), json!(ngung));
    ra.insert("can_nguoi".to_owned(), json!(can_nguoi));
    ra.insert("tang_da_chay".to_owned(), json!(tang_da_chay));
    ra.insert("tang_bo_qua".to_owned(), Value::Object(tang_bo_qua.clone()));
    ra.insert("tang_ket_qua".to_owned(), Value::Object(tang_ket_qua.clone()));
    ra.insert("tinh_huong".to_owned(), tinh_huong.clone());
    ra.insert("luot_id".to_owned(), json!(luot_id));
    ra.insert("tang_chi_tiet".to_owned(), Value::Array(tang_chi_tiet));

    if !can_nguoi {
        return ra;
    }

    let ma_ly_do = tt
        .get("ma_ly_do")
        .and_then(Value::as_str)
        .filter(|s| ma_ly_do_hop_le(s))
        .unwrap_or(MA_LY_DO_MAC_DINH);
    let ly_do_goc = mo_ta_ma_ly_do(ma_ly_do);
    let co_tien_trinh =
        !tang_da_chay.is_empty() || !tang_bo_qua.is_empty() || !tang_ket_qua.is_empty();
    let tom_tat = if co_tien_trinh {
        tom_tat_tien_trinh(&tang_da_chay, &tang_bo_qua, &tang_ket_qua)
    } else {
        String::new()
    };
    let ly_do = if tom_tat.is_empty() {
        ly_do_goc.to_owned()
    } else {
        format!("{ly_do_goc}; {tom_tat}")
    };

    let mut huong_dan = tinh_huong
        .as_str()
        .and_then(huong_dan_tinh_huong)
        .map(str::to_owned);
    if huong_dan.is_none()
        && tt.get("huong_dan_workspace_mac_dinh").and_then(Value::as_bool) == Some(true)
        && let Some((mod_id, khoa)) = khoa_tt.split_once('\0')
        && la_khoa_hop_le(mod_id)
        && la_khoa_hop_le(khoa)
    {
        let ho_so = format!("{mod_id}-{khoa}");
        if la_khoa_hop_le(&ho_so) {
            huong_dan = Some(format!(
                "Tài khoản cần bạn thao tác trực tiếp ({ly_do}). Hãy mở noVNC cho workspace «{ho_so}» rồi đăng nhập tay; xong quay lại bấm «Đã xử lý xong»."
            ));
        }
    }
    let mut hd_cuoi = huong_dan.unwrap_or_else(|| HUONG_DAN_CAN_NGUOI.to_owned());
    if tt.get("t2_xac_minh").and_then(Value::as_bool) == Some(true) && tinh_huong.is_null() {
        hd_cuoi = format!("{HUONG_DAN_T2_XAC_MINH} {hd_cuoi}");
    }
    if let Some(arr) = tt.get("t2_da_thu").and_then(Value::as_array)
        && !arr.is_empty()
    {
        let ds: Vec<&str> = arr.iter().filter_map(Value::as_str).collect();
        if !ds.is_empty() {
            hd_cuoi.push_str(&format!(" Đã thử: {}.", ds.join(" → ")));
        }
    }
    if !tom_tat.is_empty() {
        hd_cuoi.push(' ');
        hd_cuoi.push_str(&tom_tat);
    }

    ra.insert("ly_do".to_owned(), Value::String(ly_do));
    ra.insert("huong_dan".to_owned(), Value::String(hd_cuoi));
    ra
}

pub(crate) fn lay_trang_thai_khoi_phuc(
    state: &AppState,
    module_id: &str,
    khoa: &str,
) -> Map<String, Value> {
    let Ok(du_lieu) = doc_kho_khoi_phuc(state) else {
        let mut tt = trang_thai_khoi_phuc_mac_dinh();
        tt.insert("can_nguoi".to_owned(), json!(true));
        tt.insert("huong_dan".to_owned(), json!("Không đọc được kho trạng thái khôi phục. Kiểm tra tệp trạng thái rồi thử lại."));
        return tt;
    };
    let khoa_tt = khoa_ben(&du_lieu, module_id, khoa);
    let Some(tt) = du_lieu.get(&khoa_tt).and_then(Value::as_object) else {
        return trang_thai_khoi_phuc_mac_dinh();
    };
    trinh_bay_trang_thai(tt, &khoa_tt)
}

pub(crate) fn co_khoa_trong_kho_khoi_phuc(
    state: &AppState,
    module_id: &str,
    khoa: &str,
) -> bool {
    let Ok(du_lieu) = doc_kho_khoi_phuc(state) else {
        return false;
    };
    let key = khoa_trang_thai(module_id, khoa);
    let dich = khoa_ben(&du_lieu, module_id, khoa);
    du_lieu.contains_key(&key) || du_lieu.contains_key(&dich)
}

pub(crate) fn ly_do_dung_khoi_phuc(
    state: &AppState,
    module_id: &str,
    khoa: &str,
) -> Option<&'static str> {
    let Ok(du_lieu) = doc_kho_khoi_phuc(state) else {
        return Some("can_nguoi");
    };
    let khoa_tt = khoa_ben(&du_lieu, module_id, khoa);
    let Some(tt) = du_lieu.get(&khoa_tt).and_then(Value::as_object) else {
        return None;
    };
    if tt.get("ngung_tu_dang_nhap").and_then(Value::as_bool) == Some(true) {
        return Some("ngung_sau_hai_loi");
    }
    if tt.get("can_nguoi").and_then(Value::as_bool) == Some(true) {
        return Some("can_nguoi");
    }
    None
}

fn dat_lai_muc_can_nguoi(tt: &mut Map<String, Value>) {
    tt.insert("can_nguoi".to_owned(), json!(false));
    tt.insert("ma_ly_do".to_owned(), json!(""));
    tt.insert("huong_dan_workspace_mac_dinh".to_owned(), json!(false));
    tt.insert("novnc_da_cap_ve".to_owned(), json!(false));
    tt.insert("t2_xac_minh".to_owned(), json!(false));
    tt.insert("t2_da_thu".to_owned(), json!([]));
    tt.insert("hong_b_lien_tiep".to_owned(), json!(0_i64));
    tt.insert("hong_d_lien_tiep".to_owned(), json!(0_i64));
    tt.insert("ngung_tu_dang_nhap".to_owned(), json!(false));
    tt.insert("tang_da_chay".to_owned(), json!([]));
    tt.insert("tang_bo_qua".to_owned(), json!({}));
    tt.insert("tang_ket_qua".to_owned(), json!({}));
    tt.insert("tinh_huong".to_owned(), Value::Null);
}

pub(crate) fn xoa_can_nguoi_khoi_phuc(
    state: &AppState,
    module_id: &str,
    khoa: &str,
) -> Result<(), LoiGhiBiMat> {
    let _giu = state.api_tai_khoan.khoa_kho_khoi_phuc();
    let mut du_lieu = doc_kho_khoi_phuc(state).map_err(LoiGhiBiMat::LoiKho)?;
    let khoa_tt = khoa_ben(&du_lieu, module_id, khoa);
    let mut tt = du_lieu
        .get(&khoa_tt)
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_else(muc_trang_thai_mac_dinh);
    dat_lai_muc_can_nguoi(&mut tt);
    du_lieu.insert(khoa_tt, Value::Object(tt));
    ghi_kho_khoi_phuc(state, &du_lieu)
}

/// Đặt chốt «cần người» cho (module, tài khoản): các lượt đăng nhập tự động sau đó dừng cho tới khi người
/// xử lý xong rồi bấm «Kiểm tra lại». `ma_ly_do` ngoài tập hợp lệ thì dùng `can_nguoi`.
pub(crate) fn dat_can_nguoi_khoi_phuc(
    state: &AppState,
    module_id: &str,
    khoa: &str,
    ma_ly_do: &str,
) -> Result<(), LoiGhiBiMat> {
    let _giu = state.api_tai_khoan.khoa_kho_khoi_phuc();
    let mut du_lieu = doc_kho_khoi_phuc(state).map_err(LoiGhiBiMat::LoiKho)?;
    let khoa_tt = khoa_ben(&du_lieu, module_id, khoa);
    let mut tt = du_lieu
        .get(&khoa_tt)
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_else(muc_trang_thai_mac_dinh);
    tt.insert("can_nguoi".to_owned(), json!(true));
    let ma = if ma_ly_do_hop_le(ma_ly_do) { ma_ly_do } else { "can_nguoi" };
    tt.insert("ma_ly_do".to_owned(), json!(ma));
    du_lieu.insert(khoa_tt, Value::Object(tt));
    ghi_kho_khoi_phuc(state, &du_lieu)
}

/// Xoá chốt/bộ đếm hỏng cho cùng một mã tài khoản ở mọi module (best-effort).
pub(crate) fn xoa_can_nguoi_theo_khoa(state: &AppState, id: &str) {
    if !la_khoa_hop_le(id) {
        return;
    }
    let _giu = state.api_tai_khoan.khoa_kho_khoi_phuc();
    let Ok(mut du_lieu) = doc_kho_khoi_phuc(state) else {
        return;
    };
    let duoi = format!("\0{id}");
    let mut cac_dich: BTreeSet<String> = BTreeSet::new();
    for k in du_lieu.keys() {
        if let Some(mod_id) = k.strip_suffix(&duoi)
            && la_khoa_hop_le(mod_id)
        {
            cac_dich.insert(khoa_ben(&du_lieu, mod_id, id));
        }
    }
    if cac_dich.is_empty() {
        return;
    }
    let mut da_doi = false;
    for dich in cac_dich {
        if let Some(muc) = du_lieu.get_mut(&dich).and_then(Value::as_object_mut) {
            dat_lai_muc_can_nguoi(muc);
            da_doi = true;
        }
    }
    if da_doi {
        let _ = ghi_kho_khoi_phuc(state, &du_lieu);
    }
}

/// Kiểm tra lý do dừng và nếu còn cho phép thì ghi trạng thái tầng (d) `can_nguoi: true`.
/// Trả về bản đồ 16 trường `KetQuaKhoiPhuc`.
pub(crate) fn chay_va_ghi_tang_d(
    state: &AppState,
    module_id: &str,
    khoa: &str,
    tang_bo_qua: &Map<String, Value>,
    tang_chi_tiet: &[Value],
    luot_id: &str,
) -> Result<Value, LoiGhiBiMat> {
    let _giu = state.api_tai_khoan.khoa_kho_khoi_phuc();
    let mut du_lieu = doc_kho_khoi_phuc(state).map_err(LoiGhiBiMat::LoiKho)?;
    let khoa_tt = khoa_ben(&du_lieu, module_id, khoa);
    let cu = du_lieu
        .get(&khoa_tt)
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_else(muc_trang_thai_mac_dinh);

    let ngung = cu.get("ngung_tu_dang_nhap").and_then(Value::as_bool) == Some(true);
    let can_nguoi_cu = cu.get("can_nguoi").and_then(Value::as_bool) == Some(true);
    let ma_ly_do_cu = cu.get("ma_ly_do").and_then(Value::as_str).unwrap_or("");
    let tinh_huong_cu_rong = cu.get("tinh_huong").is_none_or(Value::is_null);
    let hb_cu = cu.get("hong_b_lien_tiep").and_then(Value::as_i64).unwrap_or(0_i64);
    let hd_cu = cu.get("hong_d_lien_tiep").and_then(Value::as_i64).unwrap_or(0_i64);

    let co_the_tiep_tuc = can_nguoi_cu
        && ma_ly_do_cu == MA_LY_DO_MAC_DINH
        && tinh_huong_cu_rong
        && !ngung
        && hb_cu < HONG_B_TOI_DA
        && hd_cu < HONG_D_TOI_DA;

    if ngung || (can_nguoi_cu && !co_the_tiep_tuc) {
        let tb = trinh_bay_trang_thai(&cu, &khoa_tt);
        let nguyen_nhan = if ngung { "ngung_sau_hai_loi" } else { "can_nguoi" };
        let huong_dan = tb
            .get("huong_dan")
            .and_then(Value::as_str)
            .unwrap_or(HUONG_DAN_CAN_NGUOI);
        return Ok(json!({
            "thanh_cong": false,
            "tang": "d",
            "ma_loi": "can_nguoi",
            "ma_trang_thai": Value::Null,
            "can_nguoi": true,
            "huong_dan": huong_dan,
            "khoa_moi": Value::Null,
            "url_novnc": Value::Null,
            "tang_da_chay": tb.get("tang_da_chay").cloned().unwrap_or_else(|| json!([])),
            "tang_bo_qua": tb.get("tang_bo_qua").cloned().unwrap_or_else(|| json!({})),
            "tang_ket_qua": tb.get("tang_ket_qua").cloned().unwrap_or_else(|| json!({})),
            "tinh_huong": tb.get("tinh_huong").cloned().unwrap_or(Value::Null),
            "luot_id": tb.get("luot_id").cloned().unwrap_or_else(|| json!("")),
            "tang_chi_tiet": tb.get("tang_chi_tiet").cloned().unwrap_or_else(|| json!([])),
            "nguon_loi": "dieu_phoi",
            "nguyen_nhan": nguyen_nhan,
        }));
    }

    let hd_moi = hd_cu.saturating_add(1_i64).min(HONG_D_TOI_DA);
    let mut moi = cu;
    moi.insert("can_nguoi".to_owned(), json!(true));
    moi.insert("ma_ly_do".to_owned(), json!(MA_LY_DO_MAC_DINH));
    moi.insert("hong_d_lien_tiep".to_owned(), json!(hd_moi));
    moi.insert("huong_dan_workspace_mac_dinh".to_owned(), json!(true));
    moi.insert("novnc_da_cap_ve".to_owned(), json!(false));
    moi.insert("t2_xac_minh".to_owned(), json!(false));
    moi.insert("t2_da_thu".to_owned(), json!([]));
    moi.insert("tang_da_chay".to_owned(), json!([]));
    moi.insert("tang_bo_qua".to_owned(), Value::Object(tang_bo_qua.clone()));
    moi.insert("tang_ket_qua".to_owned(), json!({}));
    moi.insert("tinh_huong".to_owned(), Value::Null);
    moi.insert("luot_id".to_owned(), json!(luot_id));
    moi.insert("tang_chi_tiet".to_owned(), Value::Array(tang_chi_tiet.to_vec()));

    let tb = trinh_bay_trang_thai(&moi, &khoa_tt);
    du_lieu.insert(khoa_tt, Value::Object(moi));
    ghi_kho_khoi_phuc(state, &du_lieu)?;

    let huong_dan = tb
        .get("huong_dan")
        .and_then(Value::as_str)
        .unwrap_or(HUONG_DAN_CAN_NGUOI);
    Ok(json!({
        "thanh_cong": false,
        "tang": "d",
        "ma_loi": "can_nguoi",
        "ma_trang_thai": Value::Null,
        "can_nguoi": true,
        "huong_dan": huong_dan,
        "khoa_moi": Value::Null,
        "url_novnc": Value::Null,
        "tang_da_chay": [],
        "tang_bo_qua": Value::Object(tang_bo_qua.clone()),
        "tang_ket_qua": {},
        "tinh_huong": Value::Null,
        "luot_id": luot_id,
        "tang_chi_tiet": Value::Array(tang_chi_tiet.to_vec()),
        "nguon_loi": "dieu_phoi",
        "nguyen_nhan": "het_duong",
    }))
}

pub(crate) fn ket_qua_dang_chay_khoi_phuc(luot_id: &str) -> Value {
    json!({
        "thanh_cong": false,
        "tang": "d",
        "ma_loi": "dang_chay",
        "ma_trang_thai": Value::Null,
        "can_nguoi": false,
        "huong_dan": "Tài khoản đang có lượt khôi phục chạy. Vui lòng đợi lượt hiện tại xong rồi thử lại.",
        "khoa_moi": Value::Null,
        "url_novnc": Value::Null,
        "tang_da_chay": [],
        "tang_bo_qua": {},
        "tang_ket_qua": {},
        "tinh_huong": Value::Null,
        "luot_id": luot_id,
        "tang_chi_tiet": [],
        "nguon_loi": "dieu_phoi",
        "nguyen_nhan": "dang_chay",
    })
}

pub(crate) fn tao_ban_ghi_tang_bo_qua(tang: &str, luc: &str) -> Value {
    json!({
        "tang": tang,
        "trang_thai": "bo_qua",
        "ket_qua": "bo_qua",
        "ma_loi": "bo_qua",
        "ma_trang_thai": Value::Null,
        "nguon_loi": "dieu_phoi",
        "nguyen_nhan": "khong_ho_tro",
        "luc": luc,
        "ms": 0_i64,
    })
}

pub(crate) fn nhan_module_an_toan(module_id: &str) -> String {
    nhac_lai(module_id, TRAN_TOKEN)
}
