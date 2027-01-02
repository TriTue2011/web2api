//! Bể tài khoản của MỘT loại nhà cung cấp (ChatGPT, Gemini, Grok, Claude…): ba tài khoản làm việc,
//! dùng lần lượt, tài khoản lỗi thì chuyển sang tài khoản kế, báo rõ nguyên nhân. Tài khoản thứ tư trở đi là dự trữ.
//!
//! Quy tắc chủ máy chốt 22/12:
//! - Dùng tài khoản 1. Tài khoản 1 lỗi thì sang 2; khi đó 3 là tài khoản chờ.
//! - Đang dùng 1 mà tài khoản chờ (2) lỗi thì chờ ngay là 3.
//! - Cứ thế lần lượt; hết tài khoản dùng được thì chờ, lúc có tài khoản hồi lại thì quay về tài khoản thấp nhất (1).
//! - Đăng nhập trước mọi tài khoản để loại cái lỗi; ba cái tốt đầu tiên làm việc, có cái hỏng thì dự trữ lên thay (23/12).
//! - Mỗi lỗi ghi NGUYÊN NHÂN (sai mật khẩu, nhà cung cấp khoá tài khoản, cần xác minh, hết hạn mức…).
//! - Hạn mức tính theo TỪNG TÍNH NĂNG của từng tài khoản (chat, tạo ảnh, gắn tệp…): hết hạn mức ảnh không làm tài khoản
//!   ngừng chat. Mỗi tính năng có con trỏ «đang dùng» riêng. Tên tính năng là mã MỞ (chuỗi do người gọi đặt).
//!
//! Đây là logic thuần: không đọc đĩa, không gọi mạng, giờ do người gọi truyền vào (giây Unix) để test được.
//! Phân loại lỗi theo MÃ có cấu trúc (mã do chính w2a/dịch vụ đăng nhập phát ra và mã lỗi OpenAI đã công bố),
//! KHÔNG đoán theo từ trong câu chữ; mã lạ thì thành [`LyDo::KhongRo`] và có thời gian chờ ngắn thay vì bị coi là hỏng vĩnh viễn.

use std::collections::{BTreeMap, BTreeSet};

/// Số tài khoản làm việc cùng lúc của một tính năng: đang dùng, dự phòng, chờ.
const LAM_VIEC: usize = 3;
/// Số tài khoản lưu được cho mỗi loại nhà cung cấp, kể cả dự trữ.
pub const TOI_DA_MOI_LOAI: usize = 100;
/// Số tài khoản thử nhiều nhất cho một yêu cầu, để một lỗi chung không kéo qua hết các tài khoản dự trữ.
const THU_MOI_YEU_CAU: usize = 6;

/// Nguyên nhân một tài khoản không dùng được.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LyDo {
    /// Email hoặc mật khẩu sai. Vĩnh viễn tới khi người dùng sửa.
    SaiMatKhau,
    /// Nhà cung cấp khoá hoặc vô hiệu hoá tài khoản. Vĩnh viễn tới khi người dùng xử lý.
    TaiKhoanBiKhoa,
    /// Trang đăng nhập đòi captcha hoặc xác minh; w2a không tự bấm. Chờ người dùng.
    CanXacMinh,
    /// Phiên/token đã hết hạn, cần đăng nhập lại.
    PhienHetHan,
    /// Phiên không tự làm mới được nữa (refresh token hết hạn, đã dùng hoặc bị thu hồi). Chờ đăng nhập lại.
    CanDangNhapLai,
    /// Hết hạn mức sử dụng.
    HetHanMuc,
    /// Bị giới hạn tốc độ.
    QuaTai,
    /// Không nối được tới nhà cung cấp hoặc dịch vụ đăng nhập.
    LoiMang,
    /// Mã lỗi chưa biết.
    KhongRo,
}

/// Cách một lỗi được xử lý.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kieu {
    /// Không tự thử lại; chờ người sửa tài khoản.
    VinhVien,
    /// Không tự thử lại; chờ người xử lý trên trang rồi bấm «kiểm tra lại».
    CanNguoi,
    /// Tự thử lại sau số giây này.
    TamThoi(u64),
}

impl LyDo {
    /// Phân loại theo mã lỗi có cấu trúc. Khớp NGUYÊN mã, không khớp chuỗi con.
    #[must_use]
    pub fn tu_ma(ma: &str) -> Self {
        match ma {
            "sai_mat_khau" | "invalid_credentials" | "wrong_password" => Self::SaiMatKhau,
            "tai_khoan_bi_khoa" | "account_deactivated" | "account_suspended" | "account_banned" => {
                Self::TaiKhoanBiKhoa
            }
            "gap_captcha" | "can_nguoi" | "man_hinh_can_nguoi" | "thu_thach_truy_cap" | "verification_required" => {
                Self::CanXacMinh
            }
            "phien_chet" | "phien_het_han" | "token_expired" | "invalid_token" => Self::PhienHetHan,
            "invalid_grant" | "refresh_token_expired" | "refresh_token_reused" | "refresh_token_invalidated" => {
                Self::CanDangNhapLai
            }
            "het_han_muc" | "insufficient_quota" | "quota_exceeded" => Self::HetHanMuc,
            "qua_tran_thu" | "rate_limit_exceeded" | "rate_limited" => Self::QuaTai,
            "khong_noi_duoc_dich_vu" | "url_dich_vu_bi_chan" | "chua_cau_hinh" | "timeout" => Self::LoiMang,
            _ => Self::KhongRo,
        }
    }

    /// Lời giải thích tiếng Việt cho người dùng. Không chứa dữ liệu bí mật.
    #[must_use]
    pub fn thong_diep(self) -> &'static str {
        match self {
            Self::SaiMatKhau => "Sai email hoặc mật khẩu.",
            Self::TaiKhoanBiKhoa => "Nhà cung cấp đã khoá hoặc vô hiệu hoá tài khoản này.",
            Self::CanXacMinh => "Trang đăng nhập đòi xác minh (captcha hoặc xác minh điện thoại), cần xử lý tay.",
            Self::PhienHetHan => "Phiên đăng nhập đã hết hạn.",
            Self::CanDangNhapLai => "Phiên đăng nhập không còn tự làm mới được, cần đăng nhập lại.",
            Self::HetHanMuc => "Hết hạn mức sử dụng, chờ làm mới.",
            Self::QuaTai => "Bị giới hạn tốc độ tạm thời.",
            Self::LoiMang => "Không nối được tới nhà cung cấp hoặc dịch vụ đăng nhập.",
            Self::KhongRo => "Lỗi chưa rõ nguyên nhân (xem nhật ký).",
        }
    }

    fn kieu(self) -> Kieu {
        match self {
            Self::SaiMatKhau | Self::TaiKhoanBiKhoa => Kieu::VinhVien,
            Self::CanXacMinh | Self::CanDangNhapLai => Kieu::CanNguoi,
            Self::PhienHetHan => Kieu::TamThoi(60_u64),
            Self::HetHanMuc => Kieu::TamThoi(3600_u64),
            Self::QuaTai => Kieu::TamThoi(300_u64),
            Self::LoiMang => Kieu::TamThoi(60_u64),
            Self::KhongRo => Kieu::TamThoi(300_u64),
        }
    }

    /// Lỗi chỉ ảnh hưởng tính năng đang gọi (hết hạn mức, quá tải, lỗi lạ) hay cả tài khoản (đăng nhập, khoá, xác minh, mạng).
    /// Lỗi lạ gắn vào tính năng đang gọi để một lỗi chưa hiểu ở ảnh không làm tài khoản ngừng chat.
    #[must_use]
    pub fn theo_tinh_nang(self) -> bool {
        matches!(self, Self::HetHanMuc | Self::QuaTai | Self::KhongRo)
    }

    /// Có tự hồi lại theo thời gian không (lỗi tạm).
    #[must_use]
    pub fn tu_hoi(self) -> bool {
        matches!(self.kieu(), Kieu::TamThoi(_))
    }
}

/// Lỗi khi quản lý bể.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LoiBe {
    /// Loại này đã đủ [`TOI_DA_MOI_LOAI`] tài khoản.
    DaDay,
    /// Tài khoản này đã có trong bể.
    DaCo,
}

/// Thời gian chờ mặc định khi hết hạn mức mà nhà cung cấp không cho biết lúc hồi (không bịa số khác).
const CHO_HET_HAN_MUC_MAC_DINH: u64 = 3600;
/// Chặn lời khai «hồi sau N giây» quá ngắn hoặc quá dài.
const CHO_TOI_THIEU: u64 = 30;
const CHO_TOI_DA: u64 = 7 * 24 * 3600;

#[derive(Clone, Debug)]
struct LoiSlot {
    ly_do: LyDo,
    /// Hết lỗi vào lúc này (giây Unix); `None` = chờ người xử lý.
    het_luc: Option<u64>,
}

#[derive(Clone, Debug)]
struct Slot {
    /// Lỗi của chính danh tính, tách khỏi lỗi khoá riêng của nhà cung cấp
    /// để hai nguồn không ghi đè nhau.
    loi_danh_tinh: Option<LoiSlot>,
    id: String,
    /// Lỗi cả tài khoản.
    loi: Option<LoiSlot>,
    /// Lỗi theo tính năng: tên tính năng → (nguyên nhân, hết lúc).
    han_muc: BTreeMap<String, (LyDo, u64)>,
}

/// Vai trò của một tài khoản trong bể đối với MỘT tính năng.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VaiTro {
    DangDung,
    DuPhong,
    Cho,
    /// Dùng được nhưng ngoài ba tài khoản làm việc; lên thay khi có cái hỏng.
    DuTru,
    Loi,
    TamDung,
}

impl VaiTro {
    /// Mã cho API và giao diện.
    #[must_use]
    pub fn ma(self) -> &'static str {
        match self {
            Self::DangDung => "dang_dung",
            Self::DuPhong => "du_phong",
            Self::Cho => "cho",
            Self::DuTru => "du_tru",
            Self::Loi => "loi",
            Self::TamDung => "tam_dung",
        }
    }
}

/// Ảnh chụp trạng thái một tài khoản để hiện lên giao diện.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TrangThaiSlot {
    pub id: String,
    pub thu_tu: usize,
    /// Vai trò với tính năng được hỏi.
    pub vai_tro: VaiTro,
    /// Nguyên nhân đang chặn tính năng được hỏi (lỗi cả tài khoản hoặc lỗi riêng tính năng đó).
    pub ly_do: Option<LyDo>,
    pub het_luc: Option<u64>,
    /// Mọi tính năng đang hết hạn mức của tài khoản này: (tính năng, nguyên nhân, hết lúc).
    pub han_muc: Vec<(String, LyDo, u64)>,
}

/// Một việc mà tài khoản đang nghỉ, để người dùng biết vì sao và tới khi nào.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct NghiViec {
    /// Mã việc (chat, anh, tep…); rỗng = nghỉ mọi việc.
    pub viec: String,
    pub ly_do: &'static str,
    /// Lúc tự dùng lại (giây Unix); `None` = chờ người xử lý.
    pub hoi_luc: Option<u64>,
}

/// Kết quả khi báo một tài khoản lỗi.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KetQuaBaoLoi {
    /// Tài khoản vừa bị đánh dấu lỗi và nguyên nhân (để báo người dùng).
    pub id: String,
    pub ly_do: LyDo,
    /// Tính năng đang xét.
    pub kha_nang: String,
    /// Tài khoản đang dùng cho tính năng này sau khi xử lý (có thể chưa đổi).
    pub dang_dung: Option<String>,
    /// Tài khoản chờ cho tính năng này sau khi xử lý.
    pub du_phong: Option<String>,
    /// `true` khi tài khoản đang dùng của tính năng này vừa bị đổi vì lỗi này.
    pub da_chuyen: bool,
    /// `true` khi không còn tài khoản nào dùng được cho tính năng này.
    pub het_tai_khoan: bool,
}

impl Slot {
    /// Chọn lỗi chặn lâu nhất trong hai nguồn, ưu tiên lỗi không tự hồi.
    fn loi_ca_tai_khoan(&self) -> Option<&LoiSlot> {
        [&self.loi, &self.loi_danh_tinh]
            .into_iter()
            .filter_map(Option::as_ref)
            .max_by_key(|l| (l.het_luc.is_none(), l.het_luc))
    }
}

/// Bể tài khoản của một loại nhà cung cấp.
#[derive(Clone, Debug, Default)]
pub struct Be {
    slots: Vec<Slot>,
    /// Tài khoản đang dùng theo từng tính năng.
    dang_dung: BTreeMap<String, usize>,
    /// Mã tài khoản người dùng đang tạm dừng, độc lập với lỗi và hạn mức.
    tam_dung: BTreeSet<String>,
}

impl Be {
    #[must_use]
    pub fn moi() -> Self {
        Self::default()
    }

    /// Thay toàn bộ tập mã tài khoản tạm dừng, không đổi lỗi hay hạn mức.
    pub fn dat_tam_dung(&mut self, ids: BTreeSet<String>) {
        self.tam_dung = ids;
    }

    /// Người dùng đang tạm dừng tài khoản này: không gửi gì bằng nó, kể cả việc kiểm phụ.
    #[must_use]
    pub fn dang_tam_dung(&self, id: &str) -> bool {
        self.tam_dung.contains(id)
    }

    /// Bể rỗng không phải là bể có mọi tài khoản đang tạm dừng.
    #[must_use]
    pub(crate) fn tat_ca_tam_dung(&self) -> bool {
        !self.slots.is_empty() && self.slots.iter().all(|s| self.dang_tam_dung(&s.id))
    }

    /// Dành cho nơi dùng email làm mã: giữ cả email chữ thường cho tài khoản thêm sau.
    pub(crate) fn dat_tam_dung_email(&mut self, email: &BTreeSet<String>) {
        let mut ids = email.clone();
        ids.extend(self.slots.iter().filter(|s| email.contains(&s.id.to_lowercase())).map(|s| s.id.clone()));
        self.dat_tam_dung(ids);
    }

    /// Thêm tài khoản có mã là email, kể cả khi email có chữ hoa.
    pub(crate) fn them_email(&mut self, id: &str) -> Result<(), LoiBe> {
        let id = id.trim();
        self.them(id)?;
        if self.tam_dung.contains(&id.to_lowercase()) {
            self.tam_dung.insert(id.to_owned());
        }
        Ok(())
    }

    /// Thêm tài khoản vào cuối bể. Bể đầy hoặc trùng thì từ chối.
    ///
    /// # Errors
    /// [`LoiBe::DaDay`] khi đã đủ [`TOI_DA_MOI_LOAI`], [`LoiBe::DaCo`] khi `id` đã có.
    pub fn them(&mut self, id: &str) -> Result<(), LoiBe> {
        if self.slots.iter().any(|s| s.id == id) {
            return Err(LoiBe::DaCo);
        }
        if self.slots.len() >= TOI_DA_MOI_LOAI {
            return Err(LoiBe::DaDay);
        }
        self.slots.push(Slot { id: id.to_owned(), loi: None, loi_danh_tinh: None, han_muc: BTreeMap::new() });
        Ok(())
    }

    /// Gỡ một tài khoản khỏi bể. Thứ tự các tài khoản còn lại giữ nguyên.
    pub fn go(&mut self, id: &str) {
        let Some(vt) = self.slots.iter().position(|s| s.id == id) else {
            return;
        };
        self.slots.remove(vt);
        self.dang_dung.retain(|_, d| *d != vt);
        for d in self.dang_dung.values_mut() {
            if *d > vt {
                *d = d.saturating_sub(1_usize);
            }
        }
    }

    /// Tài khoản dùng được cho `kn` lúc `bay_gio`: không lỗi cả tài khoản và tính năng đó không hết hạn mức.
    fn khoe(&self, i: usize, kn: &str, bay_gio: u64) -> bool {
        self.slots.get(i).is_some_and(|s| {
            if self.tam_dung.contains(&s.id) {
                return false;
            }
            // Cả hai nguồn lỗi đều phải hết thì tài khoản mới dùng được.
            let tai_khoan_tot = [&s.loi, &s.loi_danh_tinh]
                .iter()
                .all(|loi| loi.as_ref().is_none_or(|l| l.het_luc.is_some_and(|h| h <= bay_gio)));
            tai_khoan_tot && s.han_muc.get(kn).is_none_or(|(_, h)| *h <= bay_gio)
        })
    }

    /// Xoá lỗi tạm đã hết hạn.
    fn lam_moi(&mut self, bay_gio: u64) {
        for s in &mut self.slots {
            for loi in [&mut s.loi, &mut s.loi_danh_tinh] {
                if loi.as_ref().is_some_and(|l| l.het_luc.is_some_and(|h| h <= bay_gio)) {
                    *loi = None;
                }
            }
            s.han_muc.retain(|_, (_, h)| *h > bay_gio);
        }
    }

    /// Tài khoản dùng được kế tiếp cho `kn` theo vòng tròn, bắt đầu SAU `tu`, không lấy `tu`.
    fn ke_tiep(&self, tu: usize, kn: &str, bay_gio: u64) -> Option<usize> {
        let n = self.slots.len();
        (1_usize..n).map(|b| tu.saturating_add(b) % n).find(|&i| self.khoe(i, kn, bay_gio))
    }

    /// Chọn lại tài khoản đang dùng cho `kn`: giữ nếu còn tốt, không thì lấy tài khoản thấp nhất dùng được.
    fn chot(&mut self, kn: &str, bay_gio: u64) {
        self.lam_moi(bay_gio);
        if let Some(&d) = self.dang_dung.get(kn)
            && self.khoe(d, kn, bay_gio)
        {
            return;
        }
        match (0_usize..self.slots.len()).find(|&i| self.khoe(i, kn, bay_gio)) {
            Some(i) => {
                self.dang_dung.insert(kn.to_owned(), i);
            }
            None => {
                self.dang_dung.remove(kn);
            }
        }
    }

    /// Tài khoản dùng được theo vòng, bắt đầu từ tài khoản đang dùng.
    fn vong(&self, kn: &str, bay_gio: u64) -> Vec<usize> {
        let n = self.slots.len();
        let Some(&d) = self.dang_dung.get(kn) else { return Vec::new() };
        (0_usize..n).map(|b| d.saturating_add(b) % n).filter(|&i| self.khoe(i, kn, bay_gio)).collect()
    }

    /// Các tài khoản cần thử cho một yêu cầu, theo thứ tự. Mọi tài khoản đều nghỉ thì thử một tài khoản sắp hồi nhất.
    pub fn thu_tu_thu(&mut self, kn: &str, bay_gio: u64) -> Vec<String> {
        self.thu_tu_thu_trong(kn, bay_gio, |_| true)
    }

    /// Như [`Self::thu_tu_thu`] nhưng chỉ xét tài khoản mà `hop` nhận (ví dụ có model được gọi). Lọc trước khi giới hạn số lần
    /// thử, nên tài khoản hợp nằm ở cuối hàng dự trữ vẫn được dùng.
    pub fn thu_tu_thu_trong(&mut self, kn: &str, bay_gio: u64, hop: impl Fn(&str) -> bool) -> Vec<String> {
        self.thu_tu_thu_theo(kn, bay_gio, hop, |_| ())
    }

    /// Xếp thứ tự trước khi giới hạn số lần thử; cùng mức ưu tiên thì giữ thứ tự trong bể.
    pub(crate) fn thu_tu_thu_theo<K: Ord>(&mut self, kn: &str, bay_gio: u64, hop: impl Fn(&str) -> bool, uu_tien: impl Fn(&str) -> K) -> Vec<String> {
        self.chot(kn, bay_gio);
        let mut vong = self.vong(kn, bay_gio);
        vong.sort_by_key(|&i| uu_tien(&self.slots[i].id));
        let khoe = vong.into_iter().filter_map(|i| self.slots.get(i)).map(|s| s.id.as_str());
        let ra: Vec<String> = khoe.filter(|id| hop(id)).take(THU_MOI_YEU_CAU).map(str::to_string).collect();
        if ra.is_empty() { self.cuoi(kn, hop).map(str::to_string).into_iter().collect() } else { ra }
    }

    /// Tài khoản đang dùng cho tính năng `kn`. `None` khi không còn tài khoản nào dùng được cho nó.
    pub fn dang_dung(&mut self, kn: &str, bay_gio: u64) -> Option<&str> {
        self.chot(kn, bay_gio);
        self.dang_dung.get(kn).and_then(|&i| self.slots.get(i)).map(|s| s.id.as_str())
    }

    /// Tài khoản chờ cho `kn`: tài khoản dùng được kế tiếp sau tài khoản đang dùng. Tài khoản chờ lỗi thì tự nhảy sang cái sau nó.
    pub fn du_phong(&mut self, kn: &str, bay_gio: u64) -> Option<&str> {
        self.chot(kn, bay_gio);
        let d = *self.dang_dung.get(kn)?;
        let i = self.ke_tiep(d, kn, bay_gio)?;
        self.slots.get(i).map(|s| s.id.as_str())
    }

    /// Báo một tài khoản lỗi khi gọi tính năng `kn`.
    ///
    /// Lỗi theo tính năng (hết hạn mức, quá tải, lỗi lạ) chỉ khoá tính năng `kn`; `hoi_sau` là số giây tới lúc hồi nếu
    /// nhà cung cấp cho biết (không có thì dùng mặc định, không bịa). Lỗi cả tài khoản khoá mọi tính năng.
    /// Tài khoản không có trong bể thì bỏ qua (`None`).
    pub fn bao_loi(&mut self, id: &str, ly_do: LyDo, kn: &str, hoi_sau: Option<u64>, bay_gio: u64) -> Option<KetQuaBaoLoi> {
        self.bao_loi_nguon(id, ly_do, kn, hoi_sau, bay_gio, false)
    }

    /// Như [`Self::bao_loi`], ghi rõ lỗi thuộc danh tính hay riêng nhà cung cấp
    /// để xử lý xong danh tính không xoá nhầm lỗi khoá riêng.
    pub(crate) fn bao_loi_nguon(&mut self, id: &str, ly_do: LyDo, kn: &str, hoi_sau: Option<u64>, bay_gio: u64, danh_tinh: bool) -> Option<KetQuaBaoLoi> {
        let vt = self.slots.iter().position(|s| s.id == id)?;
        crate::luong_dung::bao_loi_kn(id, ly_do, kn, hoi_sau);
        self.chot(kn, bay_gio);
        let truoc = self.dang_dung.get(kn).copied();
        if ly_do.theo_tinh_nang() {
            let cho = match ly_do.kieu() {
                Kieu::TamThoi(mac_dinh) => {
                    let goc = if ly_do == LyDo::HetHanMuc { CHO_HET_HAN_MUC_MAC_DINH } else { mac_dinh };
                    hoi_sau.unwrap_or(goc).clamp(CHO_TOI_THIEU, CHO_TOI_DA)
                }
                Kieu::VinhVien | Kieu::CanNguoi => CHO_TOI_DA,
            };
            if let Some(s) = self.slots.get_mut(vt) {
                // Giữ mốc hồi muộn hơn cùng nguyên nhân của nó.
                let het = bay_gio.saturating_add(cho);
                if s.han_muc.get(kn).is_none_or(|(_, h)| *h <= het) {
                    s.han_muc.insert(kn.to_owned(), (ly_do, het));
                }
            }
        } else {
            let het_luc = match ly_do.kieu() {
                Kieu::TamThoi(giay) => Some(bay_gio.saturating_add(giay)),
                Kieu::VinhVien | Kieu::CanNguoi => None,
            };
            if let Some(s) = self.slots.get_mut(vt) {
                // Ghi đúng nguồn: lỗi danh tính và lỗi khoá riêng ở hai chỗ
                // riêng, không ghi đè nhau. Trong cùng một nguồn, chỉ chặn
                // lỗi tạm ghi đè lỗi không tự hồi chưa xử lý.
                let cho = if danh_tinh { &mut s.loi_danh_tinh } else { &mut s.loi };
                let giu_cu = het_luc.is_some()
                    && cho.as_ref().is_some_and(|cu| cu.het_luc.is_none());
                if !giu_cu {
                    *cho = Some(LoiSlot { ly_do, het_luc });
                }
            }
        }
        // Mọi tính năng đang dùng tài khoản này mà nay không còn dùng được thì chuyển sang tài khoản kế.
        let cac: Vec<String> = self.dang_dung.keys().cloned().chain(std::iter::once(kn.to_owned())).collect();
        for k in cac {
            if self.dang_dung.get(&k) == Some(&vt) && !self.khoe(vt, &k, bay_gio) {
                match self.ke_tiep(vt, &k, bay_gio) {
                    Some(i) => {
                        self.dang_dung.insert(k, i);
                    }
                    None => {
                        self.dang_dung.remove(&k);
                    }
                }
            }
        }
        let dd = self.dang_dung.get(kn).copied();
        let dang_dung = dd.and_then(|i| self.slots.get(i)).map(|s| s.id.clone());
        let du_phong = dd
            .and_then(|d| self.ke_tiep(d, kn, bay_gio))
            .and_then(|i| self.slots.get(i))
            .map(|s| s.id.clone());
        Some(KetQuaBaoLoi {
            id: id.to_owned(),
            ly_do,
            kha_nang: kn.to_owned(),
            het_tai_khoan: dang_dung.is_none(),
            da_chuyen: truoc == Some(vt) && dd != Some(vt),
            dang_dung,
            du_phong,
        })
    }

    /// Nhà cung cấp cho biết tính năng `kn` của tài khoản `id` đã dùng được lại (đọc hạn mức thấy còn): xoá khoá riêng của nó.
    pub fn xoa_han_muc(&mut self, id: &str, kn: &str) {
        if let Some(s) = self.slots.iter_mut().find(|s| s.id == id) {
            s.han_muc.remove(kn);
        }
    }

    /// Lựa chọn cuối cho `kn` khi mọi tài khoản đang lỗi: tài khoản lỗi TẠM sắp hồi sớm nhất, để không chặn hẳn lần thử.
    /// Lỗi vĩnh viễn hoặc cần người thì không đưa ra (thử lại sai mật khẩu nhiều lần dễ làm nhà cung cấp khoá tài khoản).
    pub fn thu_cuoi(&mut self, kn: &str, bay_gio: u64) -> Option<&str> {
        self.chot(kn, bay_gio);
        self.cuoi(kn, |_| true)
    }

    fn cuoi(&self, kn: &str, hop: impl Fn(&str) -> bool) -> Option<&str> {
        self.slots
            .iter()
            .filter(|s| {
                !self.tam_dung.contains(&s.id)
                    && hop(&s.id)
                    && [&s.loi, &s.loi_danh_tinh].iter().all(|loi| loi.as_ref().is_none_or(|l| l.het_luc.is_some()))
            })
            .filter_map(|s| {
                let a = [&s.loi, &s.loi_danh_tinh]
                    .iter()
                    .filter_map(|loi| loi.as_ref().and_then(|l| l.het_luc))
                    .max()
                    .unwrap_or(0_u64);
                let b = s.han_muc.get(kn).map_or(0_u64, |(_, h)| *h);
                // Cả hai nguồn lỗi phải hồi thì mới dùng được: lấy mốc muộn hơn.
                Some((a.max(b), s.id.as_str()))
            })
            .min_by_key(|(h, _)| *h)
            .map(|(_, id)| id)
    }

    /// Người dùng đã xử lý xong tài khoản (sửa mật khẩu, qua xác minh…): xoá mọi lỗi để thử lại.
    pub fn xu_ly_xong(&mut self, id: &str) {
        if let Some(s) = self.slots.iter_mut().find(|s| s.id == id) {
            s.loi = None;
            s.loi_danh_tinh = None;
            s.han_muc.clear();
        }
    }

    /// Xử lý xong lỗi danh tính: chỉ xoá lỗi do danh tính gây ra, giữ lỗi
    /// khoá riêng của nhà cung cấp và hạn mức riêng từng tính năng.
    fn xu_ly_xong_danh_tinh(&mut self, id: &str) {
        // Chỉ xoá nguồn danh tính; lỗi khoá riêng và hạn mức giữ nguyên.
        if let Some(s) = self.slots.iter_mut().find(|s| s.id == id) {
            s.loi_danh_tinh = None;
        }
    }

    /// Vị trí theo mã: khớp nguyên mã trước, rồi mới so không phân biệt hoa thường (mã thường là email).
    fn tim_vi_tri(&self, id: &str) -> Option<usize> {
        let id = id.trim();
        self.slots.iter().position(|s| s.id == id).or_else(|| self.slots.iter().position(|s| s.id.eq_ignore_ascii_case(id)))
    }

    /// Mã vai trò của một tài khoản với tính năng `kn`.
    pub fn vai_tro(&mut self, kn: &str, id: &str, bay_gio: u64) -> Option<&'static str> {
        let i = self.tim_vi_tri(id)?;
        self.trang_thai(kn, bay_gio).get(i).map(|s| s.vai_tro.ma())
    }

    /// Vì sao tài khoản đang nghỉ và nghỉ những việc nào. Lỗi cả tài khoản thì một mục với `viec` rỗng.
    pub fn nghi(&mut self, id: &str, bay_gio: u64) -> Vec<NghiViec> {
        self.lam_moi(bay_gio);
        let Some(s) = self.tim_vi_tri(id).and_then(|i| self.slots.get(i)) else { return Vec::new() };
        if let Some(l) = s.loi_ca_tai_khoan() {
            return vec![NghiViec { viec: String::new(), ly_do: l.ly_do.thong_diep(), hoi_luc: l.het_luc }];
        }
        s.han_muc.iter().map(|(k, (ld, h))| NghiViec { viec: k.clone(), ly_do: ld.thong_diep(), hoi_luc: Some(*h) }).collect()
    }

    /// Ảnh chụp trạng thái cho tính năng `kn` để hiện lên giao diện.
    pub fn trang_thai(&mut self, kn: &str, bay_gio: u64) -> Vec<TrangThaiSlot> {
        self.chot(kn, bay_gio);
        let vong = self.vong(kn, bay_gio);
        self.slots
            .iter()
            .enumerate()
            .map(|(i, s)| {
                let (ly_do, het_luc) = if let Some(l) = s.loi_ca_tai_khoan() {
                    (Some(l.ly_do), l.het_luc)
                } else {
                    s.han_muc.get(kn).map_or((None, None), |(ld, h)| (Some(*ld), Some(*h)))
                };
                let vai_tro = if self.tam_dung.contains(&s.id) {
                    VaiTro::TamDung
                } else {
                    match vong.iter().position(|&v| v == i) {
                    None => VaiTro::Loi,
                    Some(0) => VaiTro::DangDung,
                    Some(1) => VaiTro::DuPhong,
                    Some(vt) if vt < LAM_VIEC => VaiTro::Cho,
                    Some(_) => VaiTro::DuTru,
                    }
                };
                TrangThaiSlot {
                    id: s.id.clone(),
                    thu_tu: i.saturating_add(1_usize),
                    vai_tro,
                    ly_do,
                    het_luc,
                    han_muc: s.han_muc.iter().map(|(k, (ld, h))| (k.clone(), *ld, *h)).collect(),
                }
            })
            .collect()
    }
}

/// Các bể của MỌI loại nhà cung cấp. Một danh tính (vd tài khoản Google) có thể nằm trong nhiều bể
/// (Gemini, agy, ChatGPT, Claude, Grok): lỗi của chính danh tính (sai mật khẩu, Google đòi xác minh) áp cho TẤT CẢ bể
/// chứa nó; lỗi riêng một nhà cung cấp (ChatGPT khoá tài khoản, hết hạn mức ảnh) chỉ áp cho bể của nhà cung cấp đó.
#[derive(Clone, Debug, Default)]
pub struct SoBe {
    be: BTreeMap<String, Be>,
}

impl SoBe {
    #[must_use]
    pub fn moi() -> Self {
        Self::default()
    }

    /// Bể của một loại nhà cung cấp (tạo mới nếu chưa có). Tên loại là mã mở.
    pub fn be(&mut self, loai: &str) -> &mut Be {
        self.be.entry(loai.to_owned()).or_default()
    }

    /// Báo lỗi CẢ DANH TÍNH: áp cho mọi bể đang chứa `id`. Trả về số bể bị ảnh hưởng.
    /// Chỉ nhận lỗi cả tài khoản (đăng nhập, xác minh, phiên, mạng); lỗi theo tính năng thì từ chối (trả 0)
    /// vì nó thuộc một nhà cung cấp, phải báo qua [`Be::bao_loi`] của bể đó.
    pub fn bao_loi_danh_tinh(&mut self, id: &str, ly_do: LyDo, bay_gio: u64) -> usize {
        if ly_do.theo_tinh_nang() {
            return 0;
        }
        let mut dem = 0_usize;
        for b in self.be.values_mut() {
            if b.bao_loi_nguon(id, ly_do, "chat", None, bay_gio, true).is_some() {
                dem = dem.saturating_add(1_usize);
            }
        }
        dem
    }

    /// Người dùng đã xử lý xong danh tính: xoá lỗi danh tính ở mọi bể chứa nó,
    /// giữ nguyên hạn mức riêng của từng nhà cung cấp.
    pub fn xu_ly_xong_danh_tinh(&mut self, id: &str) {
        for b in self.be.values_mut() {
            b.xu_ly_xong_danh_tinh(id);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CHAT: &str = "chat";
    const ANH: &str = "anh";
    const TEP: &str = "tep";

    fn be3() -> Be {
        let mut b = Be::moi();
        for id in ["tk1", "tk2", "tk3"] {
            b.them(id).expect("them");
        }
        b
    }

    #[test]
    fn tam_dung_tai_khoan_dang_dung_thi_sang_tai_khoan_ke() {
        let mut b = be3();
        assert_eq!(b.dang_dung(CHAT, 0_u64), Some("tk1"));
        b.dat_tam_dung(BTreeSet::from(["tk1".into()]));
        assert_eq!(b.dang_dung(CHAT, 1_u64), Some("tk2"));
        assert_eq!(b.du_phong(CHAT, 1_u64), Some("tk3"));
        assert_eq!(b.thu_tu_thu(CHAT, 1_u64), ["tk2", "tk3"]);
        assert_eq!(b.thu_tu_thu(ANH, 1_u64), ["tk2", "tk3"]);
        assert!(b.thu_tu_thu_trong(CHAT, 1_u64, |id| id == "tk1").is_empty());
        assert!(b.nghi("tk1", 1_u64).is_empty());
    }

    #[test]
    fn han_muc_chua_hoi_khong_vao_vong_khi_con_tai_khoan_khac() {
        let mut b = be3();
        b.bao_loi("tk1", LyDo::HetHanMuc, CHAT, Some(3600), 1000).expect("báo hết hạn mức");
        b.bao_loi("tk1", LyDo::QuaTai, CHAT, None, 1001).expect("báo quá tải");
        assert_eq!(b.thu_tu_thu(CHAT, 1301), ["tk2", "tk3"]);
        let tt = b.trang_thai(CHAT, 1301);
        assert_eq!((tt[0].ly_do, tt[0].het_luc), (Some(LyDo::HetHanMuc), Some(4600)));
        assert_eq!(b.thu_tu_thu(CHAT, 4600), ["tk2", "tk3", "tk1"]);
    }

    #[test]
    fn nghi_chi_mot_muc_loi_ca_tai_khoan_va_uu_tien_truoc_han_muc() {
        let mut so = SoBe::moi();
        let b = so.be("gemini");
        b.them("tk1").expect("thêm tài khoản");
        b.bao_loi("tk1", LyDo::HetHanMuc, ANH, Some(3600), 1000).expect("báo hạn mức ảnh");
        b.bao_loi("tk1", LyDo::LoiMang, CHAT, None, 1001).expect("báo lỗi mạng");
        assert_eq!(so.bao_loi_danh_tinh("tk1", LyDo::CanXacMinh, 1002), 1);
        let b = so.be("gemini");
        assert_eq!(b.nghi("tk1", 1002), [NghiViec {
            viec: String::new(), ly_do: LyDo::CanXacMinh.thong_diep(), hoi_luc: None,
        }]);
        so.xu_ly_xong_danh_tinh("tk1");
        let b = so.be("gemini");
        let tt = b.trang_thai(ANH, 1003);
        assert_eq!((tt[0].ly_do, tt[0].het_luc), (Some(LyDo::LoiMang), Some(1061)));
        let tt = b.trang_thai(ANH, 1061);
        assert_eq!((tt[0].ly_do, tt[0].het_luc), (Some(LyDo::HetHanMuc), Some(4600)));
    }

    #[test]
    fn email_trung_hoa_thuong_tra_dung_slot() {
        let mut b = Be::moi();
        b.them_email("  TK-Gia  ").expect("thêm email");
        b.them_email("tk-gia").expect("thêm email chữ thường");
        b.bao_loi("tk-gia", LyDo::CanXacMinh, CHAT, None, 1).expect("báo lỗi");
        assert_eq!(b.vai_tro(CHAT, "tk-gia", 1), Some("loi"));
        assert_eq!(b.vai_tro(CHAT, " Tk-GIA ", 1), Some("dang_dung"));
        assert!(b.nghi("TK-Gia", 1).is_empty());
        assert_eq!(b.nghi("tk-gia", 1), [NghiViec {
            viec: String::new(), ly_do: LyDo::CanXacMinh.thong_diep(), hoi_luc: None,
        }]);
    }

    #[test]
    fn tam_dung_tai_khoan_duy_nhat_khong_thu_ke_ca_lan_cuoi() {
        let mut b = Be::moi();
        b.them("tk1").expect("thêm tài khoản");
        assert_eq!(b.dang_dung(CHAT, 0_u64), Some("tk1"));
        b.dat_tam_dung(BTreeSet::from(["tk1".into()]));
        assert!(b.thu_tu_thu(CHAT, 1_u64).is_empty());
        assert_eq!(b.dang_dung(CHAT, 1_u64), None);
        assert_eq!(b.thu_cuoi(CHAT, 1_u64), None);
        b.xu_ly_xong("tk1");
        assert!(b.thu_tu_thu(CHAT, 2_u64).is_empty());
        assert_eq!(b.thu_cuoi(CHAT, 2_u64), None);
        b.go("tk1");
        b.them("tk1").expect("thêm lại tài khoản");
        assert!(b.thu_tu_thu(CHAT, 3_u64).is_empty());
        b.dat_tam_dung(BTreeSet::new());
        assert_eq!(b.dang_dung(CHAT, 3_u64), Some("tk1"));
        assert_eq!(b.thu_tu_thu(CHAT, 3_u64), ["tk1"]);
    }

    #[test]
    fn bat_lai_giu_loi_va_han_muc_cu() {
        let mut b = be3();
        b.bao_loi("tk1", LyDo::HetHanMuc, ANH, Some(600_u64), 0_u64);
        b.bao_loi("tk2", LyDo::SaiMatKhau, CHAT, None, 0_u64);
        let han_muc = b.nghi("tk1", 1_u64);
        let loi = b.nghi("tk2", 1_u64);
        assert!(!han_muc.is_empty() && !loi.is_empty());
        b.dat_tam_dung(BTreeSet::from(["tk1".into(), "tk2".into(), "tk3".into()]));
        assert!(b.thu_tu_thu(ANH, 2_u64).is_empty());
        assert_eq!(b.thu_cuoi(ANH, 2_u64), None);
        b.dat_tam_dung(BTreeSet::new());
        assert_eq!(b.nghi("tk1", 3_u64), han_muc);
        assert_eq!(b.nghi("tk2", 3_u64), loi);
        assert_eq!(b.thu_tu_thu(CHAT, 3_u64), ["tk1", "tk3"]);
        assert_eq!(b.thu_tu_thu(ANH, 3_u64), ["tk3"]);
        assert_eq!(b.nghi("tk1", 600_u64), []);
    }

    #[test]
    fn a3_hai_nguon_loi_khong_ghi_de_nhau_ca_hai_thu_tu() {
        for danh_tinh_truoc in [true, false] {
            let mut so = SoBe::moi();
            so.be("gemini").them("tk1").expect("thêm");
            so.be("gemini").bao_loi("tk1", LyDo::HetHanMuc, ANH, Some(3600_u64), 0_u64);
            if danh_tinh_truoc {
                assert_eq!(so.bao_loi_danh_tinh("tk1", LyDo::CanXacMinh, 1_u64), 1);
                so.be("gemini").bao_loi("tk1", LyDo::TaiKhoanBiKhoa, CHAT, None, 2_u64);
            } else {
                so.be("gemini").bao_loi("tk1", LyDo::TaiKhoanBiKhoa, CHAT, None, 1_u64);
                assert_eq!(so.bao_loi_danh_tinh("tk1", LyDo::CanXacMinh, 2_u64), 1);
            }
            so.xu_ly_xong_danh_tinh("tk1");
            let b = so.be("gemini");
            // Lỗi khoá riêng còn nguyên nên vẫn không dùng được, hạn mức ảnh còn.
            assert!(b.thu_tu_thu(CHAT, 3_u64).is_empty());
            assert_eq!(b.nghi("tk1", 3_u64).len(), 1);
            b.xu_ly_xong("tk1");
            assert_eq!(b.thu_tu_thu(ANH, 4_u64), ["tk1"]);
        }
    }

    #[test]
    fn a1_loi_tam_khong_de_loi_can_nguoi() {
        let mut b = be3();
        b.bao_loi("tk1", LyDo::CanXacMinh, CHAT, None, 0_u64);
        b.bao_loi("tk1", LyDo::LoiMang, CHAT, None, 10_u64);
        let tt = b.trang_thai(CHAT, 20_u64);
        assert_eq!(tt[0].ly_do, Some(LyDo::CanXacMinh));
        assert_eq!(tt[0].het_luc, None);
        // Sau 60 giây vẫn không chọn lại tài khoản chưa xác minh.
        assert!(!b.thu_tu_thu(CHAT, 100_u64).contains(&"tk1".to_owned()));
    }

    #[test]
    fn a2_han_muc_giu_moc_muon_cung_ly_do() {
        let mut b = be3();
        b.bao_loi("tk1", LyDo::HetHanMuc, CHAT, Some(3600_u64), 1000_u64);
        b.bao_loi("tk1", LyDo::QuaTai, CHAT, None, 1001_u64);
        let tt = b.trang_thai(CHAT, 1002_u64);
        assert_eq!(tt[0].ly_do, Some(LyDo::HetHanMuc));
        assert_eq!(tt[0].het_luc, Some(4600_u64));
    }

    #[test]
    fn a3_xu_ly_danh_tinh_giu_khoa_rieng_va_han_muc() {
        let mut so = SoBe::moi();
        so.be("gemini").them("tk1").expect("them");
        so.be("chatgpt").them("tk1").expect("them");
        so.be("gemini").bao_loi("tk1", LyDo::HetHanMuc, ANH, Some(3600_u64), 0_u64);
        so.bao_loi_danh_tinh("tk1", LyDo::CanXacMinh, 1_u64);
        // Khoá riêng của Gemini ghi sau, vẫn còn hiệu lực khi danh tính xong.
        so.be("gemini").bao_loi("tk1", LyDo::TaiKhoanBiKhoa, CHAT, None, 2_u64);
        so.xu_ly_xong_danh_tinh("tk1");
        let gemini = so.be("gemini").trang_thai(ANH, 3_u64);
        assert_eq!(gemini[0].ly_do, Some(LyDo::TaiKhoanBiKhoa));
        assert_eq!(gemini[0].han_muc.len(), 1);
        let chatgpt = so.be("chatgpt").trang_thai(CHAT, 3_u64);
        assert_eq!(chatgpt[0].ly_do, None);
    }

    #[test]
    fn tam_dung_so_nguyen_ma_va_nhan_email_them_sau() {
        let mut b = Be::moi();
        b.them("A@example.com").expect("thêm tài khoản");
        let email = BTreeSet::from(["a@example.com".into(), "b@example.com".into(), "tk3@example.invalid".into()]);
        b.dat_tam_dung(email.clone());
        assert_eq!(b.dang_dung(CHAT, 0_u64), Some("A@example.com"));
        b.dat_tam_dung_email(&email);
        b.them_email("B@example.com").expect("thêm email có chữ hoa");
        b.them_email("b@example.com").expect("thêm email chữ thường");
        assert!(b.thu_tu_thu(CHAT, 1_u64).is_empty());
        b.dat_tam_dung_email(&BTreeSet::new());
        assert_eq!(b.thu_tu_thu(CHAT, 2_u64), ["A@example.com", "B@example.com", "b@example.com"]);
    }

    #[test]
    fn loi_tam_khong_de_loi_can_nguoi_va_han_muc_giu_moc_muon() {
        let mut b = be3();
        b.bao_loi("tk1", LyDo::CanXacMinh, CHAT, None, 1000_u64);
        b.bao_loi("tk1", LyDo::LoiMang, CHAT, None, 1001_u64);
        let nghi = b.nghi("tk1", 2000_u64);
        assert_eq!(nghi.len(), 1);
        assert_eq!(nghi[0].hoi_luc, None, "lỗi cần người không bị lỗi tạm ghi đè");
        assert_eq!(b.dang_dung(CHAT, 2000_u64), Some("tk2"));
        b.bao_loi("tk2", LyDo::HetHanMuc, CHAT, Some(3600_u64), 1000_u64);
        b.bao_loi("tk2", LyDo::QuaTai, CHAT, None, 1001_u64);
        assert_eq!(b.nghi("tk2", 1002_u64)[0].hoi_luc, Some(4600_u64));
    }

    #[test]
    fn xu_ly_danh_tinh_giu_han_muc_rieng() {
        let mut so = SoBe::moi();
        for loai in ["gemini", "chatgpt"] {
            so.be(loai).them("a@example.com").expect("thêm");
        }
        so.be("gemini").bao_loi("a@example.com", LyDo::HetHanMuc, ANH, Some(3600_u64), 0_u64);
        so.bao_loi_danh_tinh("a@example.com", LyDo::CanXacMinh, 1_u64);
        so.xu_ly_xong_danh_tinh("a@example.com");
        let nghi = so.be("gemini").nghi("a@example.com", 2_u64);
        assert_eq!(nghi.len(), 1);
        assert_eq!((nghi[0].viec.as_str(), nghi[0].hoi_luc), (ANH, Some(3600_u64)));
        assert!(so.be("chatgpt").nghi("a@example.com", 2_u64).is_empty());
    }

    #[test]
    fn tam_dung_co_vai_tro_rieng() {
        let mut b = be3();
        b.dat_tam_dung(BTreeSet::from(["tk1".into()]));
        assert_eq!(b.vai_tro(CHAT, "tk1", 0_u64), Some("tam_dung"));
        assert_eq!(b.trang_thai(CHAT, 0_u64)[0].ly_do, None);
    }

    #[test]
    fn tai_khoan_thu_tu_la_du_tru_va_len_thay_khi_co_cai_hong() {
        let mut b = be3();
        b.them("tk4").expect("tk4");
        let vai = |b: &mut Be| b.trang_thai(CHAT, 0_u64).iter().map(|t| t.vai_tro).collect::<Vec<_>>();
        assert_eq!(vai(&mut b), [VaiTro::DangDung, VaiTro::DuPhong, VaiTro::Cho, VaiTro::DuTru]);
        b.bao_loi("tk2", LyDo::SaiMatKhau, CHAT, None, 0_u64);
        assert_eq!(vai(&mut b), [VaiTro::DangDung, VaiTro::Loi, VaiTro::DuPhong, VaiTro::Cho]);
        assert_eq!(b.thu_tu_thu(CHAT, 0_u64), ["tk1", "tk3", "tk4"]);
        for i in 5..=TOI_DA_MOI_LOAI {
            b.them(&format!("tk{i}")).expect("còn chỗ");
        }
        assert_eq!(b.them("thua"), Err(LoiBe::DaDay));
        assert_eq!(b.thu_tu_thu(CHAT, 0_u64).len(), THU_MOI_YEU_CAU, "một yêu cầu không kéo qua hết tài khoản");
        let cuoi = format!("tk{TOI_DA_MOI_LOAI}");
        assert_eq!(b.thu_tu_thu_trong(CHAT, 0_u64, |id| id == cuoi), [cuoi.clone()], "tài khoản hợp ở cuối hàng vẫn được thử");
        b.bao_loi(&cuoi, LyDo::HetHanMuc, CHAT, Some(100_u64), 0_u64);
        assert_eq!(b.thu_tu_thu_trong(CHAT, 1_u64, |id| id == cuoi), [cuoi.clone()], "đang nghỉ thì vẫn là nó, không lấy tài khoản không hợp");
        b.bao_loi(&cuoi, LyDo::SaiMatKhau, CHAT, None, 1_u64);
        assert!(b.thu_tu_thu_trong(CHAT, 1_u64, |id| id == cuoi).is_empty());
        let mut b2 = Be::moi();
        b2.them("a").expect("a");
        assert_eq!(b2.them("a"), Err(LoiBe::DaCo));
    }

    #[test]
    fn nghi_noi_ro_viec_ly_do_va_luc_hoi() {
        let mut b = be3();
        assert_eq!(b.nghi("tk1", 0_u64), []);
        b.bao_loi("tk1", LyDo::HetHanMuc, ANH, Some(600_u64), 0_u64);
        let mot = |viec: &str, ly_do: LyDo, hoi_luc| NghiViec { viec: viec.into(), ly_do: ly_do.thong_diep(), hoi_luc };
        assert_eq!(b.nghi("TK1", 10_u64), [mot(ANH, LyDo::HetHanMuc, Some(600_u64))], "hết lượt vẽ, vẫn trò chuyện");
        assert_eq!(b.nghi("tk1", 600_u64), [], "tới giờ thì hết nghỉ");
        b.bao_loi("tk1", LyDo::SaiMatKhau, CHAT, None, 700_u64);
        assert_eq!(b.nghi("tk1", 9_000_000_u64), [mot("", LyDo::SaiMatKhau, None)]);
        assert_eq!(b.nghi("la", 0_u64), []);
    }

    #[test]
    fn dung_tk1_tk2_du_phong_tk3_cho() {
        let mut b = be3();
        assert_eq!(b.dang_dung(CHAT, 0_u64), Some("tk1"));
        assert_eq!(b.du_phong(CHAT, 0_u64), Some("tk2"));
        let tt = b.trang_thai(CHAT, 0_u64);
        assert_eq!(tt.iter().map(|t| t.vai_tro).collect::<Vec<_>>(), [VaiTro::DangDung, VaiTro::DuPhong, VaiTro::Cho]);
    }

    #[test]
    fn tk1_bi_khoa_thi_sang_tk2_va_tk3_thanh_du_phong() {
        let mut b = be3();
        let kq = b.bao_loi("tk1", LyDo::TaiKhoanBiKhoa, CHAT, None, 0_u64).expect("kq");
        assert!(kq.da_chuyen);
        assert_eq!(kq.dang_dung.as_deref(), Some("tk2"));
        assert_eq!(kq.du_phong.as_deref(), Some("tk3"));
        assert_eq!(kq.ly_do, LyDo::TaiKhoanBiKhoa);
    }

    #[test]
    fn dang_dung_tk1_ma_du_phong_tk2_loi_thi_tk3_thay_ngay_va_tk1_khong_doi() {
        let mut b = be3();
        let kq = b.bao_loi("tk2", LyDo::SaiMatKhau, CHAT, None, 0_u64).expect("kq");
        assert!(!kq.da_chuyen, "tk1 vẫn đang dùng, không đổi");
        assert_eq!(kq.dang_dung.as_deref(), Some("tk1"));
        assert_eq!(kq.du_phong.as_deref(), Some("tk3"));
        assert_eq!(kq.ly_do.thong_diep(), "Sai email hoặc mật khẩu.");
    }

    #[test]
    fn het_anh_nhung_con_chat_chi_doi_tai_khoan_cua_anh() {
        let mut b = be3();
        // Chủ máy 22/12: ChatGPT hết hạn mức tạo ảnh nhưng chat vẫn còn.
        let kq = b.bao_loi("tk1", LyDo::HetHanMuc, ANH, Some(7200_u64), 0_u64).expect("kq");
        assert!(kq.da_chuyen);
        assert_eq!(kq.dang_dung.as_deref(), Some("tk2"), "ảnh sang tk2");
        assert_eq!(b.dang_dung(CHAT, 1_u64), Some("tk1"), "chat vẫn ở tk1, không bị kéo đi");
        assert_eq!(b.dang_dung(TEP, 1_u64), Some("tk1"));
    }

    #[test]
    fn mat_tinh_nang_nay_con_tinh_nang_kia_khac_nhau_giua_cac_tai_khoan() {
        let mut b = be3();
        // tk1 hết ảnh; tk2 hết gắn tệp nhưng chat còn: mỗi tính năng chọn đúng tài khoản còn dùng được.
        b.bao_loi("tk1", LyDo::HetHanMuc, ANH, Some(3600_u64), 0_u64);
        b.bao_loi("tk2", LyDo::HetHanMuc, TEP, Some(3600_u64), 0_u64);
        assert_eq!(b.dang_dung(CHAT, 1_u64), Some("tk1"));
        assert_eq!(b.dang_dung(ANH, 1_u64), Some("tk2"));
        assert_eq!(b.dang_dung(TEP, 1_u64), Some("tk1"));
        let tt = b.trang_thai(ANH, 1_u64);
        assert_eq!(tt[0].vai_tro, VaiTro::Loi);
        assert_eq!(tt[0].ly_do, Some(LyDo::HetHanMuc));
        assert_eq!(tt[1].han_muc.iter().map(|(k, _, _)| k.as_str()).collect::<Vec<_>>(), [TEP]);
    }

    #[test]
    fn het_han_muc_anh_o_ca_ba_thi_chi_anh_bao_het_chat_van_chay() {
        let mut b = be3();
        b.bao_loi("tk1", LyDo::HetHanMuc, ANH, Some(600_u64), 0_u64);
        b.bao_loi("tk2", LyDo::HetHanMuc, ANH, Some(300_u64), 0_u64);
        let kq = b.bao_loi("tk3", LyDo::HetHanMuc, ANH, Some(900_u64), 0_u64).expect("kq");
        assert!(kq.het_tai_khoan);
        assert_eq!(b.dang_dung(ANH, 1_u64), None);
        assert_eq!(b.thu_cuoi(ANH, 1_u64), Some("tk2"), "tk2 hồi ảnh sớm nhất");
        assert_eq!(b.dang_dung(CHAT, 1_u64), Some("tk1"));
        // Sau 300 s tk2 có ảnh lại; sau 600 s tk1 hồi thì quay về tk1 (thấp nhất).
        assert_eq!(b.dang_dung(ANH, 301_u64), Some("tk2"));
        assert_eq!(b.dang_dung(ANH, 601_u64), Some("tk2"), "đang dùng tk2 còn tốt thì giữ, không nhảy lui");
    }

    #[test]
    fn nha_cung_cap_khong_cho_biet_gio_hoi_thi_dung_mac_dinh_mot_gio() {
        let mut b = be3();
        b.bao_loi("tk1", LyDo::HetHanMuc, ANH, None, 100_u64);
        assert_eq!(b.dang_dung(ANH, 100_u64 + 3599_u64), Some("tk2"));
        let tt = b.trang_thai(ANH, 100_u64 + 3599_u64);
        assert_eq!(tt[0].het_luc, Some(100_u64 + 3600_u64));
        // Lời khai quá ngắn bị nâng lên mức tối thiểu, quá dài bị cắt: không để lời khai lạ làm khoá vô hạn.
        b.bao_loi("tk2", LyDo::HetHanMuc, TEP, Some(0_u64), 0_u64);
        assert_eq!(b.dang_dung(TEP, 29_u64), Some("tk1"));
        b.bao_loi("tk3", LyDo::HetHanMuc, "video", Some(u64::MAX), 0_u64);
        let tt = b.trang_thai("video", 0_u64);
        assert_eq!(tt[2].het_luc, Some(CHO_TOI_DA));
    }

    #[test]
    fn xoa_han_muc_khi_doc_thay_con_thi_tinh_nang_dung_duoc_lai() {
        let mut b = be3();
        b.bao_loi("tk1", LyDo::HetHanMuc, ANH, Some(7200_u64), 0_u64);
        assert_eq!(b.dang_dung(ANH, 1_u64), Some("tk2"));
        b.xoa_han_muc("tk1", ANH);
        // Đang dùng tk2 thì giữ tk2; tk2 lỗi thì sang tài khoản kế theo vòng tròn là tk3.
        assert_eq!(b.dang_dung(ANH, 2_u64), Some("tk2"));
        b.bao_loi("tk2", LyDo::QuaTai, ANH, None, 2_u64);
        assert_eq!(b.dang_dung(ANH, 3_u64), Some("tk3"));
        // tk3 cũng lỗi: hết vòng, quay về tk1 (đã được xoá khoá riêng).
        b.bao_loi("tk3", LyDo::QuaTai, ANH, None, 4_u64);
        assert_eq!(b.dang_dung(ANH, 5_u64), Some("tk1"));
    }

    #[test]
    fn loi_lang_o_anh_khong_lam_tai_khoan_ngung_chat_nhung_dang_nhap_hong_thi_ngung_het() {
        let mut b = be3();
        b.bao_loi("tk1", LyDo::KhongRo, ANH, None, 0_u64);
        assert_eq!(b.dang_dung(CHAT, 1_u64), Some("tk1"));
        // Lỗi cả tài khoản: mọi tính năng đang dùng tk1 đều chuyển.
        b.bao_loi("tk1", LyDo::SaiMatKhau, CHAT, None, 2_u64);
        assert_eq!(b.dang_dung(CHAT, 3_u64), Some("tk2"));
        assert_eq!(b.dang_dung(TEP, 3_u64), Some("tk2"));
    }

    #[test]
    fn het_tai_khoan_thi_bao_het_va_khong_quay_vong_voi_loi_vinh_vien() {
        let mut b = be3();
        b.bao_loi("tk1", LyDo::SaiMatKhau, CHAT, None, 0_u64);
        b.bao_loi("tk2", LyDo::TaiKhoanBiKhoa, CHAT, None, 0_u64);
        let kq = b.bao_loi("tk3", LyDo::CanXacMinh, CHAT, None, 0_u64).expect("kq");
        assert!(kq.het_tai_khoan);
        assert_eq!(kq.dang_dung, None);
        // Lỗi vĩnh viễn/cần người không tự hồi dù chờ rất lâu.
        assert_eq!(b.dang_dung(CHAT, 10_000_000_u64), None);
        assert_eq!(b.thu_cuoi(CHAT, 1_u64), None, "toàn lỗi vĩnh viễn/cần người: không thử lại");
    }

    #[test]
    fn loi_tam_tu_hoi_va_quay_ve_tai_khoan_thap_nhat() {
        let mut b = be3();
        b.bao_loi("tk1", LyDo::QuaTai, CHAT, None, 0_u64);
        assert_eq!(b.dang_dung(CHAT, 1_u64), Some("tk2"));
        b.bao_loi("tk2", LyDo::HetHanMuc, CHAT, None, 1_u64);
        assert_eq!(b.dang_dung(CHAT, 2_u64), Some("tk3"));
        let kq = b.bao_loi("tk3", LyDo::PhienHetHan, CHAT, None, 2_u64).expect("kq");
        assert!(kq.het_tai_khoan);
        // 63 s: tk3 hồi (phiên 60 s) nhưng tk1 (300 s) chưa → dùng tk3.
        assert_eq!(b.dang_dung(CHAT, 63_u64), Some("tk3"));
        // tk3 lỗi lại, tk1 hồi sau 300 s: quay về tk1 (thấp nhất), tk2 còn khoá tới 3601 s.
        b.bao_loi("tk3", LyDo::LoiMang, CHAT, None, 64_u64);
        assert_eq!(b.dang_dung(CHAT, 301_u64), Some("tk1"));
    }

    #[test]
    fn xu_ly_xong_thi_dung_lai_duoc() {
        let mut b = be3();
        for id in ["tk1", "tk2", "tk3"] {
            b.bao_loi(id, LyDo::CanXacMinh, CHAT, None, 0_u64);
        }
        assert_eq!(b.dang_dung(CHAT, 5_u64), None);
        b.xu_ly_xong("tk2");
        assert_eq!(b.dang_dung(CHAT, 5_u64), Some("tk2"));
    }

    #[test]
    fn bao_loi_tk_la_va_go_tai_khoan() {
        let mut b = be3();
        assert!(b.bao_loi("khong-co", LyDo::KhongRo, CHAT, None, 0_u64).is_none());
        assert_eq!(b.dang_dung(CHAT, 0_u64), Some("tk1"));
        b.go("tk1");
        assert_eq!(b.dang_dung(CHAT, 0_u64), Some("tk2"));
        assert_eq!(b.du_phong(CHAT, 0_u64), Some("tk3"));
        b.go("tk3");
        assert_eq!(b.du_phong(CHAT, 0_u64), None);
    }

    #[test]
    fn mot_tai_khoan_google_nam_o_nhieu_be_loi_danh_tinh_ap_het_loi_nha_cung_cap_ap_rieng() {
        let mut so = SoBe::moi();
        for loai in ["gemini", "chatgpt", "claude"] {
            let b = so.be(loai);
            b.them("g1").expect("g1");
            b.them("g2").expect("g2");
        }
        // ChatGPT khoá riêng tài khoản g1 (lỗi của nhà cung cấp): chỉ bể chatgpt đổi.
        so.be("chatgpt").bao_loi("g1", LyDo::TaiKhoanBiKhoa, CHAT, None, 0_u64);
        assert_eq!(so.be("chatgpt").dang_dung(CHAT, 1_u64), Some("g2"));
        assert_eq!(so.be("gemini").dang_dung(CHAT, 1_u64), Some("g1"));
        assert_eq!(so.be("claude").dang_dung(CHAT, 1_u64), Some("g1"));
        // Google đòi xác minh g1 (lỗi danh tính): mọi bể còn dùng g1 phải đổi sang g2.
        assert_eq!(so.bao_loi_danh_tinh("g1", LyDo::CanXacMinh, 2_u64), 3);
        assert_eq!(so.be("gemini").dang_dung(CHAT, 3_u64), Some("g2"));
        assert_eq!(so.be("claude").dang_dung(CHAT, 3_u64), Some("g2"));
        // Lỗi theo tính năng không được áp cho danh tính.
        assert_eq!(so.bao_loi_danh_tinh("g2", LyDo::HetHanMuc, 4_u64), 0);
        assert_eq!(so.be("gemini").dang_dung(CHAT, 5_u64), Some("g2"));
        // Xử lý xong danh tính: các bể không bị khoá riêng dùng lại được g1 khi cần.
        so.xu_ly_xong_danh_tinh("g1");
        so.be("gemini").bao_loi("g2", LyDo::PhienHetHan, CHAT, None, 6_u64);
        assert_eq!(so.be("gemini").dang_dung(CHAT, 7_u64), Some("g1"));
    }

    #[test]
    fn phan_loai_ly_do_theo_ma_nguyen_khong_theo_chuoi_con() {
        assert_eq!(LyDo::tu_ma("account_deactivated"), LyDo::TaiKhoanBiKhoa);
        assert_eq!(LyDo::tu_ma("gap_captcha"), LyDo::CanXacMinh);
        assert_eq!(LyDo::tu_ma("insufficient_quota"), LyDo::HetHanMuc);
        assert_eq!(LyDo::tu_ma("phien_chet"), LyDo::PhienHetHan);
        // Chuỗi chỉ CHỨA một mã quen vẫn là mã lạ: không đoán.
        assert_eq!(LyDo::tu_ma("loi_account_deactivated_khac"), LyDo::KhongRo);
        assert_eq!(LyDo::tu_ma(""), LyDo::KhongRo);
        assert!(LyDo::KhongRo.tu_hoi());
        assert!(!LyDo::SaiMatKhau.tu_hoi());
        assert!(!LyDo::CanXacMinh.tu_hoi());
        // Phạm vi: hạn mức/quá tải/lỗi lạ theo tính năng; đăng nhập, khoá, xác minh, phiên, mạng là cả tài khoản.
        for ld in [LyDo::HetHanMuc, LyDo::QuaTai, LyDo::KhongRo] {
            assert!(ld.theo_tinh_nang(), "{ld:?}");
        }
        for ld in [LyDo::SaiMatKhau, LyDo::TaiKhoanBiKhoa, LyDo::CanXacMinh, LyDo::PhienHetHan, LyDo::LoiMang] {
            assert!(!ld.theo_tinh_nang(), "{ld:?}");
        }
    }
}
