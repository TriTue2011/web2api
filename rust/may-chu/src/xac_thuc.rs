//! Xác thực Bearer hai lớp (quản trị / khách có phạm vi), kiểm tra khả năng nguy hiểm, stat-cache và giới hạn đồng thời.

use std::collections::HashMap;
use std::fs;
use std::io::ErrorKind;
use std::path::Path;
use std::sync::{Arc, Mutex};

use axum::http::HeaderMap;
use zeroize::Zeroizing;

use crate::cau_hinh::CauHinh;
use crate::crypto::{BoBamSha256, BoGiaiMaKhoa, bam_sha256, so_bang_thoi_gian_hang};
use crate::kho::{
    self, BanGhiKhoaKhach, BanGhiNguoiDung, ThongTinSnapshot, doc_admin_key_chi_doc,
    doc_khoa_khach_chi_doc, doc_nguoi_dung_chi_doc,
};
use crate::loi::LoiApi;
use crate::thoi_gian::{la_tuong_lai, parse_iso_utc_secs, unix_now_secs};

const KHA_NANG_NGUY_HIEM: &[&str] = &[
    "thiet_bi:ghi",
    "thiet_bi",
    "thiet_bi:su_kien",
    "trinh_duyet",
    "trinh_duyet_mo",
    "trinh_duyet_dong",
    "trinh_duyet_ds",
    "trinh_duyet_tao",
    "trinh_duyet_cookie",
    "trinh_duyet_xem",
    "trinh_duyet_xem_mo",
    "gui_ra",
    "gui_tin",
    "kenh_ra",
    "webhook",
    "tich_hop",
];

const KHA_NANG_AN_TOAN_LOI: &[&str] = &[
    "chat",
    "anh",
    "anh_sua",
    "video",
    "video_tao",
    "video_trang_thai",
    "video_noi_dung",
    "noi",
    "nghe",
    "nhung",
    "xep_hang",
    "tim_kiem",
    "thiet_bi:doc",
    "thiet_bi:su_kien_doc",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LoaiNguoiGoi {
    QuanTri,
    Khach,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DanhTinh {
    pub loai: LoaiNguoiGoi,
    pub id: String,
    pub pham_vi: Vec<String>,
}

/// Kiểm tra chuỗi có đúng dạng khoá khách thô (`w2a_` + 43 ký tự `[A-Za-z0-9_-]`).
pub fn la_dang_khoa_khach_tho(s: &str) -> bool {
    let Some(duoi) = s.strip_prefix("w2a_") else {
        return false;
    };
    duoi.len() == 43
        && duoi
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

/// Kiểm tra khả năng có thuộc nhóm nguy hiểm hay không (fail-closed với khả năng lạ).
pub fn la_kha_nang_nguy_hiem(kn: &str) -> bool {
    la_kha_nang_nguy_hiem_voi_snapshot(kn, None, None)
}

/// Kiểm tra khả năng nguy hiểm có xét manifest của module trong snapshot nếu có.
pub fn la_kha_nang_nguy_hiem_voi_snapshot(
    kn: &str,
    module: Option<&str>,
    snapshot: Option<&ThongTinSnapshot>,
) -> bool {
    if KHA_NANG_NGUY_HIEM.contains(&kn)
        || kn.ends_with(":ghi")
        || kn.starts_with("gui:")
        || kn.starts_with("gui_ra:")
        || kn.starts_with("trinh_duyet:")
        || kn.starts_with("trinh_duyet_")
        || kn == "chay_ma"
        || kn.starts_with("chay_ma:")
    {
        return true;
    }

    if let (Some(mod_id), Some(snap)) = (module, snapshot) {
        if let Some((cung_cap, nguy_hiem)) = snap.kha_nang_module(mod_id) {
            if nguy_hiem.iter().any(|x| x == kn) {
                return true;
            }
            let goc_kn = kn.split_once(':').map_or(kn, |(a, _)| a);
            if cung_cap.iter().any(|x| x == kn || x == goc_kn) {
                return false;
            }
            return true;
        }
        return true;
    }

    if module.is_some() {
        return true;
    }

    !KHA_NANG_AN_TOAN_LOI.contains(&kn)
}

/// Kiểm tra quyền `pv` có nằm trong trần `tran` hay không (không vượt trần).
pub fn pham_vi_nam_trong_tran(pv: &str, tran: &[String]) -> bool {
    if tran.iter().any(|t| t == "*") {
        let kn = pv.split('@').next().unwrap_or("");
        if la_kha_nang_nguy_hiem(kn) {
            return tran.iter().any(|t| t == pv);
        }
        return true;
    }
    if tran.iter().any(|t| t == pv) {
        return true;
    }
    if let Some((kn, mod_id)) = pv.split_once('@') {
        if tran.iter().any(|t| t == kn) {
            return true;
        }
        let sao_mod = format!("*@{mod_id}");
        if tran.iter().any(|t| t == &sao_mod) {
            return !la_kha_nang_nguy_hiem(kn);
        }
    }
    false
}

/// Giao của hai phạm vi: giữ phần hẹp hơn khi bên này bao hàm bên kia. `*` không bao giờ sinh quyền nguy hiểm đích danh,
/// nên giao của `*` với quyền nguy hiểm là rỗng dù quyền đó nằm ở phía khoá hay phía trần.
fn giao_cap(pv: &str, tran: &str) -> Option<String> {
    let (pv_kn, pv_mod) = match pv.split_once('@') {
        Some((k, m)) => (k, Some(m)),
        None => (pv, None),
    };
    let (tran_kn, tran_mod) = match tran.split_once('@') {
        Some((k, m)) => (k, Some(m)),
        None => (tran, None),
    };
    let module = match (pv_mod, tran_mod) {
        (Some(a), Some(b)) if a != b => return None,
        (Some(a), _) => Some(a),
        (_, b) => b,
    };
    let kn = match (pv_kn, tran_kn) {
        ("*", "*") => "*",
        ("*", k) | (k, "*") => {
            if la_kha_nang_nguy_hiem(k) {
                return None;
            }
            k
        }
        (a, b) if a == b => a,
        (a, b) if b.starts_with(&format!("{a}:")) => b,
        (a, b) if a.starts_with(&format!("{b}:")) => a,
        _ => return None,
    };
    Some(module.map_or_else(|| kn.to_string(), |m| format!("{kn}@{m}")))
}

/// Phạm vi hiệu lực = GIAO của phạm vi khoá với trần người dùng, xét từng cặp theo nghĩa của từng phạm vi.
pub fn giao_pham_vi(pham_vi: &[String], tran: &[String]) -> Vec<String> {
    let mut ra: Vec<String> = Vec::new();
    for pv in pham_vi {
        for t in tran {
            if let Some(g) = giao_cap(pv, t)
                && !ra.contains(&g)
            {
                ra.push(g);
            }
        }
    }
    ra
}

/// Một tập quyền có bao hàm phạm vi `s` không (dùng để chống mở rộng qua header thu hẹp).
fn tap_bao_ham(tap: &[String], s: &str) -> bool {
    tap.iter().any(|g| giao_cap(s, g).as_deref() == Some(s))
}

/// Kết hợp các tập quyền độc lập đang áp dụng (khoá, trần chủ, thu hẹp header) thành danh sách hiệu lực:
/// mỗi mục là một tổ hợp lấy một quyền từ mỗi tập, nối bằng `&`; thao tác được phép khi có một tổ hợp mà
/// mọi thành phần đều khớp khả năng/module thật. Lấy mọi tổ hợp thay vì chọn một quyền đại diện nên kết quả
/// không phụ thuộc thứ tự quyền, và điều kiện của `*` vẫn được xét với manifest lúc kiểm, không bị giao sớm
/// theo danh sách nguy hiểm mặc định làm mất.
fn ket_hop_cac_tap(cac_tap: &[Vec<String>]) -> Vec<String> {
    let mut to_hop: Vec<Vec<String>> = vec![Vec::new()];
    for tap in cac_tap {
        let mut moi = Vec::new();
        for co_so in &to_hop {
            for muc in tap {
                let mut t = co_so.clone();
                if !t.contains(muc) {
                    t.push(muc.clone());
                }
                moi.push(t);
            }
        }
        to_hop = moi;
    }
    let mut ra: Vec<String> = Vec::new();
    for t in to_hop {
        let s = t.join("&");
        if !ra.contains(&s) {
            ra.push(s);
        }
    }
    ra
}

/// Kiểm tra quyền `pv` có thoả mãn khả năng `kn` trên `module` hay không.
pub fn khop_pham_vi(
    pv: &str,
    kn: &str,
    module: Option<&str>,
    snapshot: Option<&ThongTinSnapshot>,
) -> bool {
    // Mục hiệu lực dạng `a&b&…` là một tổ hợp lấy một quyền từ mỗi tập độc lập (khoá, trần chủ, thu hẹp):
    // mọi thành phần phải khớp thao tác/module thật, kẻo `*` lách phân loại nguy hiểm trong manifest.
    if pv.contains('&') {
        // Các vế nêu từ hai module khác nhau trở lên (khoá `chat@a`, trần chủ chỉ còn `chat@b`) thì giao
        // thực tế rỗng: tổ hợp không bao giờ khớp, bất kể nơi gọi có nêu module hay không. Không chặn ở
        // đây thì kiểm với `module=None` thấy cả hai vế đều khớp khả năng mà cho qua.
        let mut module_dau: Option<&str> = None;
        for ve in pv.split('&') {
            if let Some((_, m)) = ve.split_once('@') {
                match module_dau {
                    None => module_dau = Some(m),
                    Some(dau) if dau != m => return false,
                    _ => {}
                }
            }
        }
        return pv.split('&').all(|ve| khop_pham_vi(ve, kn, module, snapshot));
    }
    let nguy_hiem = la_kha_nang_nguy_hiem_voi_snapshot(kn, module, snapshot);
    if pv == "*" {
        return !nguy_hiem;
    }
    if let Some((pv_kn, pv_mod)) = pv.split_once('@') {
        if let Some(m) = module
            && pv_mod != m
        {
            return false;
        }
        if let Some(snap) = snapshot
            && !snap.module_ton_tai(pv_mod)
        {
            return false;
        }
        if pv_kn == "*" {
            return !nguy_hiem;
        }
        pv_kn == kn || kn.starts_with(&format!("{pv_kn}:"))
    } else {
        pv == kn || kn.starts_with(&format!("{pv}:"))
    }
}

/// Kiểm tra danh tính có đủ ít nhất một trong `cac_kha_nang` hay không (403 `insufficient_scope`).
pub fn kiem_tra_pham_vi(
    danh_tinh: &DanhTinh,
    cac_kha_nang: &[&str],
    module: Option<&str>,
    snapshot: Option<&ThongTinSnapshot>,
) -> Result<(), LoiApi> {
    if danh_tinh.loai == LoaiNguoiGoi::QuanTri {
        return Ok(());
    }
    for &kn in cac_kha_nang {
        for pv in &danh_tinh.pham_vi {
            if khop_pham_vi(pv, kn, module, snapshot) {
                return Ok(());
            }
        }
    }

    let can_kn = cac_kha_nang.first().copied().unwrap_or("chuc_nang");
    let co_sao = danh_tinh
        .pham_vi
        .iter()
        .flat_map(|p| p.split('&'))
        .any(|p| p == "*" || p.split('@').next() == Some("*"));
    let nguy_hiem = cac_kha_nang
        .iter()
        .any(|&kn| la_kha_nang_nguy_hiem_voi_snapshot(kn, module, snapshot));

    let thong_diep = if co_sao && nguy_hiem {
        format!(
            "Khoá không có quyền thực hiện thao tác này (khả năng nguy hiểm «{can_kn}» cần được cấp quyền đích danh, không bao gồm trong «*»)."
        )
    } else if let Some(m) = module {
        format!(
            "Khoá không có quyền thực hiện thao tác này (cần phạm vi «{can_kn}» hoặc «{can_kn}@{m}»)."
        )
    } else {
        format!("Khoá không có quyền thực hiện thao tác này (cần phạm vi «{can_kn}»).")
    };

    Err(LoiApi::thieu_pham_vi(thong_diep))
}

#[derive(Debug, Default)]
struct TrangThaiDongThoi {
    toan_cuc: usize,
    theo_khach: HashMap<String, usize>,
}

/// Bộ đếm giới hạn đồng thời toàn cục `/v1` và theo từng khoá khách.
#[derive(Debug)]
pub struct BoDemDongThoi {
    tran_toan_cuc: Option<usize>,
    tran_khach: Option<usize>,
    trang_thai: Mutex<TrangThaiDongThoi>,
}

impl BoDemDongThoi {
    pub fn moi(tran_toan_cuc: Option<usize>, tran_khach: Option<usize>) -> Arc<Self> {
        Arc::new(Self {
            tran_toan_cuc,
            tran_khach,
            trang_thai: Mutex::new(TrangThaiDongThoi::default()),
        })
    }

    /// Chiếm một chỗ xử lý đồng thời; trả về guard tự động giải phóng khi `Drop`.
    pub fn giu_cho(self: &Arc<Self>, khach_id: Option<&str>) -> Result<GiuChoDongThoi, LoiApi> {
        let mut st = self
            .trang_thai
            .lock()
            .unwrap_or_else(|e| e.into_inner());

        if let Some(tran) = self.tran_toan_cuc
            && st.toan_cuc >= tran
        {
            return Err(LoiApi::qua_tai(format!(
                "Cổng /v1 quá tải yêu cầu đồng thời toàn cục (tối đa {tran} yêu cầu cùng lúc)."
            )));
        }

        if let Some(kid) = khach_id
            && let Some(tran_k) = self.tran_khach
        {
            let hien_tai = st.theo_khach.get(kid).copied().unwrap_or(0);
            if hien_tai >= tran_k {
                return Err(LoiApi::qua_tai(format!(
                    "Quá giới hạn yêu cầu đồng thời cho khoá khách (tối đa {tran_k} yêu cầu cùng lúc)."
                )));
            }
        }

        st.toan_cuc += 1;
        if let Some(kid) = khach_id {
            let dem = st.theo_khach.entry(kid.to_string()).or_insert(0);
            *dem += 1;
        }

        Ok(GiuChoDongThoi {
            bo_dem: Arc::clone(self),
            khach_id: khach_id.map(str::to_string),
        })
    }

    /// Đọc số lượt đang chạy hiện tại (dùng cho chẩn đoán / kiểm thử).
    pub fn dang_chay(&self) -> (usize, usize) {
        let st = self
            .trang_thai
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let tong_khach: usize = st.theo_khach.values().sum();
        (st.toan_cuc, tong_khach)
    }
}

impl BoDemDongThoi {
    /// Trả tạm một chỗ chung khi lượt đang giữ chỗ phải xếp hàng chờ việc khác (hàng chờ module từ xa): lượt đang chờ
    /// không làm gì nên không được chiếm chỗ của lượt khác. Chỗ được lấy lại khi tay cầm bị huỷ, kể cả khi khách ngắt
    /// giữa lúc chờ; lấy lại không xét trần vì lượt đã được nhận từ trước. Đếm theo khoá khách giữ nguyên.
    pub fn tam_tra_cho_chung(self: &Arc<Self>) -> TamTraChoChung {
        let mut st = self.trang_thai.lock().unwrap_or_else(|e| e.into_inner());
        let da_tra = st.toan_cuc > 0;
        if da_tra {
            st.toan_cuc -= 1;
        }
        TamTraChoChung { bo_dem: Arc::clone(self), da_tra }
    }
}

/// Chỗ chung đang được trả tạm; huỷ thì lấy lại.
pub struct TamTraChoChung {
    bo_dem: Arc<BoDemDongThoi>,
    da_tra: bool,
}

impl Drop for TamTraChoChung {
    fn drop(&mut self) {
        if self.da_tra {
            self.bo_dem.trang_thai.lock().unwrap_or_else(|e| e.into_inner()).toan_cuc += 1;
        }
    }
}

/// Tay cầm giữ slot đồng thời; giải phóng ngay khi bị huỷ/drop.
pub struct GiuChoDongThoi {
    bo_dem: Arc<BoDemDongThoi>,
    khach_id: Option<String>,
}

impl Drop for GiuChoDongThoi {
    fn drop(&mut self) {
        let mut st = self
            .bo_dem
            .trang_thai
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        st.toan_cuc = st.toan_cuc.saturating_sub(1);
        if let Some(ref kid) = self.khach_id
            && let Some(dem) = st.theo_khach.get_mut(kid)
        {
            *dem = dem.saturating_sub(1);
            if *dem == 0 {
                st.theo_khach.remove(kid);
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct StatTep {
    #[cfg(unix)]
    dev: u64,
    #[cfg(unix)]
    ino: u64,
    size: u64,
    #[cfg(unix)]
    mtime_sec: i64,
    #[cfg(unix)]
    mtime_nsec: i64,
    #[cfg(not(unix))]
    modified: Option<std::time::SystemTime>,
}

fn lay_stat_tep(p: &Path) -> Result<Option<StatTep>, String> {
    match fs::symlink_metadata(p) {
        Ok(meta) => {
            #[cfg(unix)]
            {
                use std::os::unix::fs::MetadataExt;
                Ok(Some(StatTep {
                    dev: meta.dev(),
                    ino: meta.ino(),
                    size: meta.size(),
                    mtime_sec: meta.mtime(),
                    mtime_nsec: meta.mtime_nsec(),
                }))
            }
            #[cfg(not(unix))]
            {
                Ok(Some(StatTep {
                    size: meta.len(),
                    modified: meta.modified().ok(),
                }))
            }
        }
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("Không đọc được stat {}: {e}", p.display())),
    }
}

#[derive(Debug, Default)]
struct CacheXacThuc {
    admin: Option<(StatTep, KhoaAdminTrongCache)>,
    admin_ro_di_tru_loi: Option<(StatTep, KhoaAdminTrongCache)>,
    khoa_khach_stat: Option<StatTep>,
    khoa_khach: Option<Result<Vec<BanGhiKhoaKhach>, String>>,
    nguoi_dung_stat: Option<StatTep>,
    nguoi_dung: Option<Result<Vec<BanGhiNguoiDung>, String>>,
}

struct KhoaAdminTrongCache(Zeroizing<String>);

impl std::fmt::Debug for KhoaAdminTrongCache {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("***")
    }
}

/// Bộ nhớ đệm theo stat cho các kho xác thực chỉ đọc ở đường nóng.
#[derive(Debug, Default)]
pub struct KhoXacThuc {
    cache: Mutex<CacheXacThuc>,
}

impl KhoXacThuc {
    pub fn moi() -> Arc<Self> {
        Arc::new(Self::default())
    }

    pub fn lay_admin_key(
        &self,
        cau_hinh: &CauHinh,
        bo_giai_ma: &dyn BoGiaiMaKhoa,
    ) -> Result<Option<String>, String> {
        if let Some(ref khoa) = cau_hinh.admin_key {
            return Ok(Some(khoa.clone()));
        }
        let p = kho::duong_an_toan_trong_goc(&cau_hinh.data_dir, "admin_key")?;
        let stat = lay_stat_tep(&p)?;
        let mut cache = self.cache.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((cu, khoa)) = &cache.admin
            && stat.as_ref() == Some(cu)
        {
            return Ok(Some(khoa.0.as_str().to_string()));
        }
        cache.admin = None;
        if cache.admin_ro_di_tru_loi.as_ref().is_some_and(|(cu, _)| stat.as_ref() != Some(cu)) {
            cache.admin_ro_di_tru_loi = None;
        }
        let kq = match doc_admin_key_chi_doc(cau_hinh, bo_giai_ma) {
            Err(e) if cache.admin_ro_di_tru_loi.is_some() => {
                let raw = Zeroizing::new(fs::read(&p).map_err(|_| e.clone())?);
                let bam = bam_sha256(&raw);
                if !cache.admin_ro_di_tru_loi.as_ref().is_some_and(|(_, cu)| {
                    so_bang_thoi_gian_hang(cu.0.as_bytes(), bam.as_bytes())
                }) {
                    return Err(e);
                }
                let ro = std::str::from_utf8(&raw).map_err(|_| e)?.trim();
                Some(ro.to_string())
            }
            kq => kq?,
        };
        if stat != lay_stat_tep(&p)? {
            return Err("Tệp khoá quản trị vừa thay đổi trong lúc đọc.".into());
        }
        if let (Some(st), Some(khoa)) = (stat, &kq) {
            cache.admin = Some((st, KhoaAdminTrongCache(Zeroizing::new(khoa.clone()))));
        }
        Ok(kq)
    }

    pub(crate) fn chap_nhan_admin_ro_khi_di_tru_loi(&self, p: &Path, raw_da_kiem: &[u8]) -> Result<(), String> {
        let stat = lay_stat_tep(p)?.ok_or("Tệp khoá quản trị vừa bị xoá.")?;
        let mut cache = self.cache.lock().unwrap_or_else(|e| e.into_inner());
        cache.admin = None;
        cache.admin_ro_di_tru_loi = Some((stat, KhoaAdminTrongCache(Zeroizing::new(bam_sha256(raw_da_kiem)))));
        Ok(())
    }

    pub fn xoa_cache_khoa_khach_va_nguoi_dung(&self) {
        let mut cache = self.cache.lock().unwrap_or_else(|e| e.into_inner());
        cache.khoa_khach_stat = None;
        cache.khoa_khach = None;
        cache.nguoi_dung_stat = None;
        cache.nguoi_dung = None;
    }

    pub fn lay_khoa_khach(&self, cau_hinh: &CauHinh) -> Result<Vec<BanGhiKhoaKhach>, String> {
        let p = kho::duong_an_toan_trong_goc(&cau_hinh.data_dir, "khoa_khach.json")?;
        let stat_moi = lay_stat_tep(&p)?;

        let mut cache = self.cache.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(ref st) = stat_moi {
            if cache.khoa_khach_stat.as_ref() == Some(st)
                && let Some(ref kq) = cache.khoa_khach
            {
                return kq.clone();
            }
            let kq = doc_khoa_khach_chi_doc(&cau_hinh.data_dir);
            cache.khoa_khach_stat = Some(st.clone());
            cache.khoa_khach = Some(kq.clone());
            kq
        } else {
            cache.khoa_khach_stat = None;
            cache.khoa_khach = Some(Ok(Vec::new()));
            Ok(Vec::new())
        }
    }

    pub fn lay_nguoi_dung(&self, cau_hinh: &CauHinh) -> Result<Vec<BanGhiNguoiDung>, String> {
        let p = kho::duong_an_toan_trong_goc(&cau_hinh.data_dir, "nguoi_dung.json")?;
        let stat_moi = lay_stat_tep(&p)?;

        let mut cache = self.cache.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(ref st) = stat_moi {
            if cache.nguoi_dung_stat.as_ref() == Some(st)
                && let Some(ref kq) = cache.nguoi_dung
            {
                return kq.clone();
            }
            let kq = doc_nguoi_dung_chi_doc(&cau_hinh.data_dir);
            cache.nguoi_dung_stat = Some(st.clone());
            cache.nguoi_dung = Some(kq.clone());
            kq
        } else {
            cache.nguoi_dung_stat = None;
            cache.nguoi_dung = Some(Ok(Vec::new()));
            Ok(Vec::new())
        }
    }
}

pub(crate) fn tim_khoa_khach_theo_bam<'a>(
    ds: &'a [BanGhiKhoaKhach], bam: &str, now: i64,
) -> Option<&'a BanGhiKhoaKhach> {
    let zero_hash = [b'0'; 64];
    let mut khop = None;
    for k in ds {
        let khop_moi = so_bang_thoi_gian_hang(bam.as_bytes(), k.bam.as_bytes());
        let khop_cu = match (&k.bam_cu, &k.cu_het_han) {
            (Some(bc), Some(chh)) if la_tuong_lai(chh, now) => {
                so_bang_thoi_gian_hang(bam.as_bytes(), bc.as_bytes())
            }
            _ => {
                let _ = so_bang_thoi_gian_hang(bam.as_bytes(), &zero_hash);
                false
            }
        };
        if (khop_moi || khop_cu) && khop.is_none() {
            khop = Some(k);
        }
    }
    khop
}

pub(crate) fn khoa_het_han_hoac_tu_tat(k: &BanGhiKhoaKhach, khach_tu_tat_ngay: u64, now: i64) -> bool {
    if let Some(ref hh) = k.het_han
        && !la_tuong_lai(hh, now)
    {
        return true;
    }
    if khach_tu_tat_ngay > 0 {
        let moc = k.dung_cuoi.as_deref().or(k.tao_luc.as_deref());
        let Some(moc_secs) = moc.and_then(parse_iso_utc_secs) else {
            return true;
        };
        let han_giay = (khach_tu_tat_ngay as i64).saturating_mul(86_400);
        if now - moc_secs > han_giay {
            return true;
        }
    }
    false
}

/// Xác thực `Authorization: Bearer <khoá>` cho quản trị và khách (hỗ trợ `bam_cu`, `chu_id`, `X-Web2api-Scope`/`X-Scope`).
pub fn xac_thuc_bearer(
    cau_hinh: &CauHinh,
    kho_xac_thuc: &KhoXacThuc,
    bo_giai_ma: &dyn BoGiaiMaKhoa,
    bo_bam: &dyn BoBamSha256,
    headers: &HeaderMap,
) -> Result<DanhTinh, LoiApi> {
    let Some(auth_val) = headers.get(axum::http::header::AUTHORIZATION) else {
        return Err(LoiApi::thieu_hoac_sai_khoa());
    };
    let Ok(auth_str) = auth_val.to_str() else {
        return Err(LoiApi::thieu_hoac_sai_khoa());
    };
    let Some((loai_auth, gia_tri_tho)) = auth_str.split_once(' ') else {
        return Err(LoiApi::thieu_hoac_sai_khoa());
    };
    let gia_tri = gia_tri_tho.trim();
    if !loai_auth.eq_ignore_ascii_case("bearer") || gia_tri.is_empty() {
        return Err(LoiApi::thieu_hoac_sai_khoa());
    }

    // 1. So khớp khoá quản trị trước — kho khoá khách hỏng không được chặn quản trị.
    match kho_xac_thuc.lay_admin_key(cau_hinh, bo_giai_ma) {
        Ok(Some(admin_key)) => {
            if so_bang_thoi_gian_hang(gia_tri.as_bytes(), admin_key.as_bytes()) {
                return Ok(DanhTinh {
                    loai: LoaiNguoiGoi::QuanTri,
                    id: "quan_tri".to_string(),
                    pham_vi: vec!["*".to_string()],
                });
            }
        }
        Ok(None) => {}
        Err(e) => {
            tracing::warn!(loi = %e, "Không đọc được khoá quản trị");
            return Err(LoiApi::new(
                500,
                "Lỗi cấu hình khoá quản trị trên máy chủ.",
                Some("server_error"),
                Some("admin_key_unreadable"),
            ));
        }
    }

    // 2. Tra khoá khách. Kho hỏng → 503 CHỈ khi token đúng dạng `w2a_...`, chuỗi lạ → 401.
    let ds_khach = match kho_xac_thuc.lay_khoa_khach(cau_hinh) {
        Ok(ds) => ds,
        Err(e) => {
            tracing::warn!(loi = %e, "Kho khoá khách không đọc được");
            if la_dang_khoa_khach_tho(gia_tri) {
                return Err(LoiApi::kho_khoa_khach_hong());
            }
            return Err(LoiApi::thieu_hoac_sai_khoa());
        }
    };

    if ds_khach.is_empty() {
        return Err(LoiApi::thieu_hoac_sai_khoa());
    }

    let bam_hex = match bo_bam.bam_hex(gia_tri.as_bytes()) {
        Ok(h) => h,
        Err(e) => {
            tracing::warn!(loi = %e, "Bộ băm SHA-256 chưa sẵn sàng");
            if la_dang_khoa_khach_tho(gia_tri) {
                return Err(LoiApi::new(
                    503,
                    "Chức năng băm SHA-256 khoá khách chưa khả dụng.",
                    Some("server_error"),
                    Some("sha256_unapproved"),
                ));
            }
            return Err(LoiApi::thieu_hoac_sai_khoa());
        }
    };

    let now = unix_now_secs();
    let Some(khach) = tim_khoa_khach_theo_bam(&ds_khach, &bam_hex, now) else {
        return Err(LoiApi::thieu_hoac_sai_khoa());
    };

    if !khach.bat || khoa_het_han_hoac_tu_tat(khach, cau_hinh.khach_tu_tat_ngay, now) {
        return Err(LoiApi::khoa_khach_bi_tat());
    }

    // 3. Giữ độc lập tập quyền khoá và trần chủ (nếu khoá gắn với `chu_id`); không giao sớm thành một
    // danh sách đại diện vì điều kiện của `*` phải xét với manifest của module lúc kiểm thao tác thật.
    let mut cac_tap: Vec<Vec<String>> = vec![khach.pham_vi.clone()];
    if let Some(ref chu_id) = khach.chu_id {
        let ds_nd = match kho_xac_thuc.lay_nguoi_dung(cau_hinh) {
            Ok(ds) => ds,
            Err(_) => return Err(LoiApi::khoa_khach_bi_tat()),
        };
        let Some(nd) = ds_nd.into_iter().find(|u| &u.id == chu_id) else {
            return Err(LoiApi::khoa_khach_bi_tat());
        };
        if !nd.bat {
            return Err(LoiApi::khoa_khach_bi_tat());
        }
        cac_tap.push(nd.tran_pham_vi());
    }

    // 4. Khách chỉ được thu hẹp phạm vi qua `X-Web2api-Scope` hoặc `X-Scope`: mỗi phạm vi yêu cầu phải
    // được mọi tập đang áp dụng bao hàm, rồi thành một tập độc lập nữa khi kiểm thao tác.
    let thu_hep = headers
        .get("x-web2api-scope")
        .or_else(|| headers.get("x-scope"))
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|s| !s.is_empty());

    if let Some(hdr) = thu_hep {
        let cac_yeu_cau: Vec<String> = hdr
            .split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .collect();
        if !cac_yeu_cau.is_empty() {
            for s in &cac_yeu_cau {
                if !cac_tap.iter().all(|tap| tap_bao_ham(tap, s)) {
                    return Err(LoiApi::thieu_pham_vi(format!(
                        "Không thể mở rộng phạm vi vượt quá phạm vi của khoá (thiếu «{s}»)."
                    )));
                }
            }
            cac_tap.push(cac_yeu_cau);
        }
    }

    Ok(DanhTinh {
        loai: LoaiNguoiGoi::Khach,
        id: khach.id.clone(),
        pham_vi: ket_hop_cac_tap(&cac_tap),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ds(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn giao_khong_de_sao_giu_quyen_nguy_hiem() {
        // Trần chỉ còn `*`: quyền ghi đích danh của khoá không còn hiệu lực.
        assert_eq!(giao_pham_vi(&ds(&["chat", "thiet_bi:ghi"]), &ds(&["*"])), ds(&["chat"]));
        // Khoá `*`, trần đích danh quyền nguy hiểm: `*` không sinh quyền đó.
        assert_eq!(giao_pham_vi(&ds(&["*"]), &ds(&["chat", "thiet_bi:ghi"])), ds(&["chat"]));
        assert_eq!(giao_pham_vi(&ds(&["*"]), &ds(&["*"])), ds(&["*"]));
        assert_eq!(giao_pham_vi(&ds(&["thiet_bi:ghi@nha"]), &ds(&["thiet_bi:ghi"])), ds(&["thiet_bi:ghi@nha"]));
    }

    #[test]
    fn giao_giu_phan_hep_hon_cua_tung_cap() {
        assert_eq!(giao_pham_vi(&ds(&["chat"]), &ds(&["chat@viettel-ai"])), ds(&["chat@viettel-ai"]));
        assert_eq!(giao_pham_vi(&ds(&["chat@viettel-ai"]), &ds(&["chat"])), ds(&["chat@viettel-ai"]));
        assert_eq!(giao_pham_vi(&ds(&["chat@a"]), &ds(&["chat@b"])), Vec::<String>::new());
        assert_eq!(giao_pham_vi(&ds(&["chat", "anh"]), &ds(&["chat", "anh"])), ds(&["chat", "anh"]));
    }

    #[test]
    fn cac_tap_doc_lap_khong_phu_thuoc_thu_tu_quyen() {
        // Manifest module «nha» đánh dấu thiet_bi:doc là nguy hiểm: `*` không qua, quyền đích danh qua.
        let mut snap = ThongTinSnapshot::default();
        snap.catalog.insert(
            "nha".to_string(),
            crate::kho::MucCatalog {
                id: "nha".to_string(),
                ten: "Nhà".to_string(),
                tien_to: "nha".to_string(),
                cung_cap: ds(&["thiet_bi:doc"]),
                nguy_hiem: ds(&["thiet_bi:doc"]),
                loai: None,
                so_do_tim_kiem: Vec::new(),
                webhook: None,
                quyen_tab: None,
                dich_vu_phu: Vec::new(),
                can_gpu: false,
            },
        );
        let kiem = |cac_tap: &[Vec<String>]| {
            let dt = DanhTinh { loai: LoaiNguoiGoi::Khach, id: "kk".to_string(), pham_vi: ket_hop_cac_tap(cac_tap) };
            kiem_tra_pham_vi(&dt, &["thiet_bi:doc"], Some("nha"), Some(&snap)).is_ok()
        };
        // Khoá có cả `*` lẫn quyền đích danh, thu hẹp xuống thiet_bi:doc@nha: qua ở cả hai thứ tự.
        assert!(kiem(&[ds(&["*", "thiet_bi:doc"]), ds(&["thiet_bi:doc@nha"])]));
        assert!(kiem(&[ds(&["thiet_bi:doc", "*"]), ds(&["thiet_bi:doc@nha"])]));
        // Khoá chỉ có `*`: thu hẹp không sinh quyền đích danh trước manifest nguy hiểm.
        assert!(!kiem(&[ds(&["*"]), ds(&["thiet_bi:doc@nha"])]));
        // Trần chủ chỉ còn `*` chặn quyền ghi đích danh của khoá; trần đích danh thì qua.
        let dt = DanhTinh {
            loai: LoaiNguoiGoi::Khach,
            id: "kk".to_string(),
            pham_vi: ket_hop_cac_tap(&[ds(&["thiet_bi:ghi"]), ds(&["*"])]),
        };
        assert!(kiem_tra_pham_vi(&dt, &["thiet_bi:ghi"], None, None).is_err());
        // Chống mở rộng header: mọi tập phải bao hàm phạm vi yêu cầu.
        assert!(tap_bao_ham(&ds(&["*", "thiet_bi:doc"]), "thiet_bi:doc@nha"));
        assert!(!tap_bao_ham(&ds(&["*"]), "thiet_bi:ghi"));
        assert!(!tap_bao_ham(&ds(&["chat@b"]), "chat@a"));
    }

    #[test]
    fn to_hop_hai_module_khac_nhau_khong_khop() {
        // Khoá chỉ có `chat@a`, trần chủ chỉ còn `chat@b`: giao thực tế rỗng, đường không nêu
        // module cũng phải bị chặn, và nêu đúng một trong hai module cũng không qua.
        let dt = DanhTinh {
            loai: LoaiNguoiGoi::Khach,
            id: "kk".to_string(),
            pham_vi: ket_hop_cac_tap(&[ds(&["chat@a"]), ds(&["chat@b"])]),
        };
        assert!(kiem_tra_pham_vi(&dt, &["chat"], None, None).is_err());
        assert!(kiem_tra_pham_vi(&dt, &["chat"], Some("a"), None).is_err());
        assert!(kiem_tra_pham_vi(&dt, &["chat"], Some("b"), None).is_err());
        // Một vế không nêu module thì vẫn được như cũ; hai vế cùng một module cũng vậy.
        let dt = DanhTinh {
            loai: LoaiNguoiGoi::Khach,
            id: "kk".to_string(),
            pham_vi: ket_hop_cac_tap(&[ds(&["chat@a"]), ds(&["chat"])]),
        };
        assert!(kiem_tra_pham_vi(&dt, &["chat"], None, None).is_ok());
        let dt = DanhTinh {
            loai: LoaiNguoiGoi::Khach,
            id: "kk".to_string(),
            pham_vi: ket_hop_cac_tap(&[ds(&["chat@a"]), ds(&["*@a"])]),
        };
        assert!(kiem_tra_pham_vi(&dt, &["chat"], None, None).is_ok());
    }
}
