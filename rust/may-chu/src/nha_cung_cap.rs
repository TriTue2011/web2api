//! Giao diện trừu tượng Tầng 1 cho các nhà cung cấp chat dựng sẵn trong lõi Rust.
//!
//! Lõi định tuyến (`/v1/models`, `/v1/chat/completions`) chỉ làm việc qua trait
//! [`NhaCungCapChat`] và sổ [`SoNhaCungCap`], không gắn cứng tên nhà cung cấp cụ thể.

use std::collections::{BTreeMap, BTreeSet};
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, PoisonError, RwLock};

use serde_json::{Map, Value};

use crate::be_tai_khoan::NghiViec;
use crate::kho::{MucCatalog, MucModelSo, ThongTinSnapshot};
use crate::loi::LoiApi;
use crate::yeu_cau_tep::YeuCauTep;

/// Các cookie dán tay trong cấu hình. Một cookie có khoảng trắng và dấu phẩy bên trong nên chỉ tách theo phần tử hoặc theo dòng.
pub fn ds_cookie(v: Option<&Value>) -> Vec<String> {
    let tho: Vec<&str> = match v {
        Some(Value::Array(a)) => a.iter().filter_map(Value::as_str).collect(),
        Some(Value::String(s)) => s.lines().collect(),
        _ => Vec::new(),
    };
    let mut ra: Vec<String> = Vec::new();
    for c in tho.into_iter().map(str::trim).filter(|c| !c.is_empty()) {
        if !ra.iter().any(|r| r == c) {
            ra.push(c.to_string());
        }
    }
    ra
}

/// Gắn mã `cookie-<n>` cho từng cookie dán tay: chúng không có email.
pub fn danh_ma_cookie(ds: &[String]) -> Vec<(String, String)> {
    ds.iter().enumerate().map(|(i, c)| (format!("cookie-{}", i + 1), c.clone())).collect()
}

/// Thông tin một model do nhà cung cấp dựng sẵn công bố.
#[derive(Debug, Clone)]
pub struct ThongTinModel {
    pub id: String,
    pub nhan: Option<String>,
    pub kha_nang: Vec<String>,
    /// Các mức suy nghĩ model nhận qua `reasoning_effort`; trống là không chọn được mức.
    pub muc: Vec<String>,
}

/// Kết quả trả về của một lượt chat qua nhà cung cấp dựng sẵn.
#[derive(Debug, Clone)]
pub enum PhanHoiChat {
    Json(Vec<u8>),
    Sse(Vec<Vec<u8>>),
}

/// Luồng SSE đang chảy từ nhà cung cấp. Mỗi phần tử phải là SỰ KIỆN trọn vẹn: lõi chen `: keep-alive` vào giữa.
pub type LuongByte =
    Pin<Box<dyn futures_util::Stream<Item = Result<axum::body::Bytes, std::io::Error>> + Send>>;

/// Kết quả của một lượt chat stream: chảy từng khúc, hoặc đã gom sẵn (nhà cung cấp chưa làm luồng thật).
pub enum KetQuaLuong {
    Luong(LuongByte),
    Dem(PhanHoiChat),
}

/// Kiểu tương lai đóng hộp cho [`NhaCungCapChat::chat_luong`].
pub type BoxFutureLuong<'a> = Pin<Box<dyn Future<Output = Result<KetQuaLuong, LoiApi>> + Send + 'a>>;

/// Kiểu tương lai đóng hộp cho phương thức bất đồng bộ của [`NhaCungCapChat`].
pub type BoxFutureChat<'a> = Pin<Box<dyn Future<Output = Result<PhanHoiChat, LoiApi>> + Send + 'a>>;

/// Nhà cung cấp chỉ gửi được chữ gọi hàm này trước mỗi lượt. Bỏ im tấm ảnh thì model vẫn trả lời như đã xem; báo lỗi thì khách biết,
/// còn combo chuyển sang nguồn nhận được ảnh.
pub fn chi_nhan_chu(than: &Value) -> Result<(), LoiApi> {
    let tin = than["messages"].as_array().map_or(&[][..], Vec::as_slice);
    let khoi = tin.iter().filter_map(|m| m["content"].as_array()).flatten();
    let la = |k: &Value| matches!(k["type"].as_str(), Some("text" | "refusal"));
    match khoi.into_iter().find(|k| !la(k)) {
        None => Ok(()),
        Some(k) => Err(LoiApi::new(
            400,
            format!("Model này chỉ nhận chữ, không nhận «{}». Hãy chọn model khác hoặc bỏ tệp đính kèm.", k["type"].as_str().unwrap_or("khối không rõ loại").chars().take(40).collect::<String>()),
            Some("invalid_request_error"),
            Some("unsupported_content"),
        )),
    }
}

/// Phản hồi thô của một khả năng ngoài chat (ảnh, nhúng, xếp hạng, âm thanh): trả NGUYÊN byte để âm thanh nhị phân đi qua được.
#[derive(Debug, Clone)]
pub struct PhanHoiTho {
    pub ma: u16,
    pub kieu: String,
    pub than: Vec<u8>,
    pub retry_after: Option<String>,
}

/// Kiểu tương lai đóng hộp cho khả năng ngoài chat.
pub type BoxFutureTho<'a> = Pin<Box<dyn Future<Output = Result<PhanHoiTho, LoiApi>> + Send + 'a>>;

/// Mã để người dùng tự duyệt ở trang của nhà cung cấp.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MaLienKet {
    pub url: String,
    pub ma: String,
    /// Lúc mã hết hạn (giây epoch).
    pub het_luc: u64,
}

/// Tiến độ một lượt liên kết.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TienDoLienKet {
    ChuaBatDau,
    Cho(MaLienKet),
    Xong,
    Loi { ma_loi: String, huong_dan: String },
}

pub type BoxFutureMo<'a> = Pin<Box<dyn Future<Output = Result<Option<String>, LoiApi>> + Send + 'a>>;
pub type BoxFutureNhan<'a> = Pin<Box<dyn Future<Output = Result<(), String>> + Send + 'a>>;
pub type BoxFutureLienKet<'a> = Pin<Box<dyn Future<Output = Result<MaLienKet, LoiApi>> + Send + 'a>>;

/// Nhà cung cấp cho tài khoản đã lưu «liên kết» bằng mã: người dùng nhập mã ở trang của nhà cung cấp, máy chủ tự nhận
/// phiên. Mỗi lượt gắn với email của tài khoản đã lưu; duyệt bằng tài khoản khác thì không nhận.
pub trait LienKetTaiKhoan: Send + Sync {
    /// Tên đường dùng trên giao diện (`codex`…).
    fn duong(&self) -> &'static str;
    /// Tên hiện cho người dùng: «Liên kết …».
    fn ten_duong(&self) -> &'static str;
    /// Có đường nối bằng mã người dùng tự nhập. `false` = chỉ nối trong lúc đăng nhập tự động, giao diện không hiện nút.
    fn bang_ma(&self) -> bool {
        true
    }
    fn bat_dau<'a>(&'a self, email: &'a str) -> BoxFutureLienKet<'a>;
    fn tien_do(&self, email: &str) -> TienDoLienKet;
    /// `None` = chưa liên kết; `Some(false)` = đã liên kết nhưng phiên hỏng, cần liên kết lại.
    fn dung_duoc(&self, email: &str) -> Option<bool>;
    /// Hạn mức thật của tài khoản cho đường này: {goi, da_dung_pct, hoi_luc, het, luot, token, luc_do}; số nào nhà cung cấp
    /// không cho biết thì để `null`.
    fn han_muc(&self, _email: &str) -> Option<Value> {
        None
    }
    /// Mỗi cửa sổ một mục {ten, nhan, con_lai, tong, da_dung_pct, reset_luc, luc_do}.
    /// Thời điểm tính bằng giây epoch; số chưa biết để `null`.
    fn cac_muc(&self, _email: &str) -> Vec<Value> {
        Vec::new()
    }
    /// Hỏi lại hạn mức của tài khoản. `None` = nhà cung cấp không có cách hỏi.
    fn do_lai<'a>(&'a self, _email: &'a str) -> Option<BoxFutureNhan<'a>> {
        None
    }
    /// Bỏ phiên của tài khoản khỏi nhà cung cấp; hỏng ghi kho/xoá phiên thì trả lỗi tiếng Việt, không chứa email hay đường dẫn.
    fn go(&self, email: &str) -> Result<(), String>;
    /// Địa chỉ cấp quyền để trình duyệt đã đăng nhập sẵn mở và đồng ý thay cho nhập mã. `None` = không cần hoặc không có.
    fn mo_dang_nhap<'a>(&'a self, _email: &'a str) -> BoxFutureMo<'a> {
        Box::pin(async { Ok(None) })
    }
    /// Đổi địa chỉ quay về của [`Self::mo_dang_nhap`] lấy phiên. Lỗi trả lời giải thích cho người dùng.
    fn nhan_dang_nhap<'a>(&'a self, _email: &'a str, _url: &'a str) -> BoxFutureNhan<'a> {
        Box::pin(async { Err("Nhà cung cấp này chưa hỗ trợ.".to_string()) })
    }
}

/// Vì sao chưa nhận một phiên vừa đăng nhập.
#[derive(Debug)]
pub struct LoiPhien {
    pub cau: String,
    /// Chưa kết luận được về phiên (mất mạng, nguồn trục trặc): để lần sau thử lại, đừng bắt người đăng nhập lại.
    pub tam_thoi: bool,
}

impl From<&str> for LoiPhien {
    fn from(cau: &str) -> Self {
        Self { cau: cau.to_owned(), tam_thoi: false }
    }
}

/// Hợp đồng cho một nhà cung cấp chat thuần Rust dựng sẵn ở Tầng 1.
pub trait NhaCungCapChat: Send + Sync {
    fn id(&self) -> &str;
    fn ten(&self) -> &str;
    fn tien_to(&self) -> &str;
    fn cung_cap(&self) -> Vec<String>;
    /// Mã người dùng ở nhà cung cấp mà phiên của `email` đang giữ, để đối chiếu phiên nhận ở cửa khác có đúng người. `None` = không biết.
    fn ma_nguoi(&self, _email: &str) -> Option<String> {
        None
    }
    /// Tra được web thật khi trả lời. Nơi không tra được thì hỏi tin mới nó dễ bịa cả số lẫn nguồn.
    fn tim_web(&self) -> bool {
        false
    }
    /// Tự đọc được PDF. Không thì lõi lấy chữ trong PDF ra trước khi gọi [`Self::chat`].
    fn nhan_pdf(&self) -> bool {
        false
    }
    /// Đưa `response_format` (`json_object`, `json_schema`) vào chế độ JSON GỐC của API nguồn nên tự bảo đảm JSON: lõi để
    /// nguyên. Không thì lõi nối lời dặn trả JSON vào tin người dùng cuối, gọi không stream và kiểm đầu ra
    /// (`hop_dong_json`). Chỉ dặn bằng lời nhắc thì KHÔNG phải bảo đảm (đo 25/12/2026: vẫn bọc ``` khi stream).
    fn bao_dam_response_format(&self, _model: &str) -> bool {
        false
    }
    /// Nguồn nhận `tools` và trả `tool_calls` gốc của API, không cần lõi giả lập.
    fn cong_cu_goc(&self, _model: &str) -> bool {
        false
    }
    fn danh_sach_models(&self) -> Vec<ThongTinModel>;
    fn chat<'a>(&'a self, than: &'a Value, stream: bool) -> BoxFutureChat<'a>;
    /// Chat stream chuyển TỪNG KHÚC tới khách. Đổi khoá/nguồn chỉ xảy ra trước khi trả về (trước byte đầu).
    /// Mặc định: gom trọn bằng [`Self::chat`]. Combo vẫn dùng `chat` vì cần trọn thân để xét chuyển nguồn.
    fn chat_luong<'a>(&'a self, than: &'a Value) -> BoxFutureLuong<'a> {
        Box::pin(async move { self.chat(than, true).await.map(KetQuaLuong::Dem) })
    }
    /// Gọi một khả năng ngoài chat theo mã phạm vi (`anh`, `nhung`, `xep_hang`, `noi`). Mặc định: chưa hỗ trợ.
    fn goi_kha_nang<'a>(&'a self, kha_nang: &'a str, _than: &'a Value) -> BoxFutureTho<'a> {
        let kn = kha_nang.to_string();
        Box::pin(async move {
            Err(LoiApi::new(
                501,
                format!("Nhà cung cấp này chưa hỗ trợ khả năng «{kn}»."),
                Some("api_error"),
                Some("capability_not_supported"),
            ))
        })
    }
    /// Như [`Self::goi_kha_nang`] nhưng cho khả năng nhận TỆP (`nghe`, `anh_sua`): lõi đã đọc multipart thành
    /// [`YeuCauTep`]. Mặc định: chưa hỗ trợ.
    fn goi_kha_nang_tep<'a>(&'a self, kha_nang: &'a str, _yc: &'a YeuCauTep) -> BoxFutureTho<'a> {
        let kn = kha_nang.to_string();
        Box::pin(async move {
            Err(LoiApi::new(
                501,
                format!("Nhà cung cấp này chưa hỗ trợ khả năng «{kn}»."),
                Some("api_error"),
                Some("capability_not_supported"),
            ))
        })
    }
    /// Nhận TOÀN BỘ phiên đăng nhập tự động đang lưu của module này, email → bản ghi (`du_lieu` là phần máy đăng nhập
    /// trả; riêng Google là chuỗi cookie). Gọi ngay sau mỗi lần lưu hoặc xoá; phiên không còn trong danh sách thì phải
    /// thôi dùng.
    fn nap_phien(&self, _phien: &Map<String, Value>) {}
    /// Danh sách email (chữ thường) người dùng đang tạm dừng, thay trọn danh sách cũ; phiên vẫn giữ.
    fn dat_tam_dung(&self, _email: &BTreeSet<String>) {}
    /// Email các tài khoản đăng nhập tự động mà nhà cung cấp dịch vụ không còn nhận phiên: cần đăng nhập lại.
    fn phien_hong(&self) -> Vec<String> {
        Vec::new()
    }
    /// Email các tài khoản mà phiên còn được nhận nhưng sắp hết hạn: đọc lại phiên trong hồ sơ trình duyệt là đủ, chưa phải đăng nhập.
    fn phien_sap_het(&self) -> Vec<String> {
        Vec::new()
    }
    /// Phiên nhà cung cấp dịch vụ đã đổi trong lúc chạy (cookie xoay vòng) mà đĩa chưa có: email → bản mới, cùng dạng với
    /// [`Self::nap_phien`]. Lưu xong thì gọi lại `nap_phien`.
    fn phien_doi(&self) -> Map<String, Value> {
        Map::new()
    }
    /// Phiên vừa đăng nhập tay có dùng được không, kèm câu cho người dùng khi không. Mặc định: không có cách kiểm, cứ nhận.
    fn kiem_phien<'a>(&'a self, _du_lieu: &'a Value) -> crate::module_rust::BoxFuture<'a, Result<(), LoiPhien>> {
        Box::pin(async { Ok(()) })
    }
    /// Trường cấu hình nhận phiên dán tay (cả chuỗi cookie, hoặc refresh token), mỗi phần tử là một tài khoản. `None`: không nhận.
    fn truong_cookie(&self) -> Option<&'static str> {
        None
    }
    /// Cookie vừa dán có dùng được không, kèm câu cho người dùng khi không. Lõi hỏi trước khi lưu.
    fn kiem_cookie<'a>(&'a self, _cookie: &'a str) -> crate::module_rust::BoxFuture<'a, Result<(), String>> {
        Box::pin(async { Ok(()) })
    }
    /// Nhận TOÀN BỘ cookie dán tay đang lưu. Gọi ngay sau mỗi lần lưu hoặc xoá.
    fn nap_cookie(&self, _ds: &[String]) {}
    /// Đã được cài hoặc đã có tài khoản. `false` = chỉ chờ liên kết: ẩn khỏi danh mục, model và định tuyến.
    fn dang_dung(&self) -> bool {
        true
    }
    /// Nhóm tài khoản dùng chung cho nhà cung cấp không có manifest riêng. Mặc định: đọc nhóm từ manifest theo mã.
    fn nhom(&self) -> Option<&str> {
        None
    }
    /// Liên kết tài khoản đã lưu bằng mã. Mặc định: không có.
    fn lien_ket(&self) -> Option<&dyn LienKetTaiKhoan> {
        None
    }
    /// Trạng thái sức khoẻ công khai (chỉ dành cho quản trị; mặc định không cung cấp).
    fn trang_thai_suc_khoe(&self) -> Option<Value> {
        None
    }
    /// Còn tài khoản trả lời chat được lúc này, theo hạn mức và lỗi đã biết. `false` thì các danh sách xếp nơi này xuống cuối.
    fn con_tra_loi(&self) -> bool {
        true
    }
    /// Gói thật của tài khoản `email` do nhà cung cấp tự báo trong phiên (ví dụ `free`, `plus`). `None` = không biết.
    fn goi_tai_khoan(&self, _email: &str) -> Option<String> {
        None
    }
    /// Hạn mức đã đo của phiên web tài khoản `email`, cùng dạng với [`LienKetTaiKhoan::cac_muc`]. Rỗng = chưa đo hoặc không đo được.
    fn cac_muc(&self, _email: &str) -> Vec<Value> {
        Vec::new()
    }
    /// Hỏi lại hạn mức của phiên web. `None` = tài khoản không ở đây hoặc nhà cung cấp không có cách hỏi.
    fn do_lai<'a>(&'a self, _email: &'a str) -> Option<BoxFutureNhan<'a>> {
        None
    }
    /// Vai trò của tài khoản `email` khi trả lời chat (mã của [`crate::be_tai_khoan::VaiTro`]). `None` = tài khoản không ở đây.
    fn vai_tro(&self, _email: &str) -> Option<&'static str> {
        None
    }
    /// Tài khoản `email` đang nghỉ việc gì, vì sao, tới khi nào. Rỗng = không nghỉ việc nào.
    fn nghi(&self, _email: &str) -> Vec<NghiViec> {
        Vec::new()
    }
}

/// Sổ đăng ký các nhà cung cấp chat dựng sẵn theo mã `id`. Thêm, thay, gỡ được trong lúc chạy.
#[derive(Default)]
pub struct SoNhaCungCap {
    ds: RwLock<BTreeMap<String, Arc<dyn NhaCungCapChat>>>,
    tam_dung: RwLock<BTreeMap<String, BTreeSet<String>>>,
}

impl std::fmt::Debug for SoNhaCungCap {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let ids: Vec<String> = self.tat_ca().iter().map(|n| n.id().to_string()).collect();
        f.debug_struct("SoNhaCungCap").field("ids", &ids).finish()
    }
}

impl SoNhaCungCap {
    /// Tạo sổ nhà cung cấp rỗng.
    pub fn moi() -> Self {
        Self::default()
    }

    /// Thay toàn bộ sổ tạm dừng và báo cả những nơi không còn email nào bị dừng.
    pub fn dat_tam_dung(&self, moi: BTreeMap<String, BTreeSet<String>>) {
        let mut tam_dung = self.tam_dung.write().unwrap_or_else(PoisonError::into_inner);
        *tam_dung = moi;
        let rong = BTreeSet::new();
        for ncc in self.tat_ca() {
            ncc.dat_tam_dung(tam_dung.get(ncc.id()).unwrap_or(&rong));
        }
    }

    /// Đăng ký một nhà cung cấp; bản cùng mã đang có thì được thay (lượt gọi đang dở vẫn chạy nốt trên bản cũ).
    pub fn dang_ky(&self, ncc: Arc<dyn NhaCungCapChat>) {
        // Giữ khoá đọc tới khi đăng ký xong để không bỏ lỡ lần thay sổ đồng thời.
        let tam_dung = self.tam_dung.read().unwrap_or_else(PoisonError::into_inner);
        ncc.dat_tam_dung(tam_dung.get(ncc.id()).unwrap_or(&BTreeSet::new()));
        self.ds.write().unwrap_or_else(PoisonError::into_inner).insert(ncc.id().to_string(), ncc);
    }

    pub fn bo_dang_ky(&self, id: &str) {
        self.ds.write().unwrap_or_else(PoisonError::into_inner).remove(id);
    }

    fn lay(&self, id: &str) -> Option<Arc<dyn NhaCungCapChat>> {
        self.ds.read().unwrap_or_else(PoisonError::into_inner).get(id).cloned()
    }

    /// Tìm nhà cung cấp ĐANG DÙNG theo mã `id`.
    pub fn tim(&self, id: &str) -> Option<Arc<dyn NhaCungCapChat>> {
        self.lay(id).filter(|n| n.dang_dung())
    }

    /// Nơi nhận cookie dán tay của module `id` cùng tên trường, kể cả khi đang ẩn vì chưa có tài khoản nào.
    pub fn nhan_cookie(&self, id: &str) -> Option<(Arc<dyn NhaCungCapChat>, &'static str)> {
        self.lay(id).and_then(|n| n.truong_cookie().map(|t| (n, t)))
    }

    /// Báo phiên của module `id` vừa đổi, kể cả khi nhà cung cấp đang ẩn vì chưa có tài khoản nào.
    pub fn nap_phien(&self, id: &str, phien: &Map<String, Value>) {
        if let Some(n) = self.lay(id) {
            n.nap_phien(phien);
        }
    }

    /// Mọi nhà cung cấp, kể cả nơi đang ẩn.
    pub fn tat_ca(&self) -> Vec<Arc<dyn NhaCungCapChat>> {
        self.ds.read().unwrap_or_else(PoisonError::into_inner).values().cloned().collect()
    }

    fn dang_dung(&self) -> impl Iterator<Item = Arc<dyn NhaCungCapChat>> {
        self.tat_ca().into_iter().filter(|n| n.dang_dung())
    }

    /// Các nhà cung cấp cho liên kết tài khoản đã lưu bằng mã, kể cả nơi chưa có tài khoản nào.
    pub fn co_lien_ket(&self) -> impl Iterator<Item = Arc<dyn NhaCungCapChat>> {
        self.tat_ca().into_iter().filter(|n| n.lien_ket().is_some())
    }

    /// Gom trạng thái sức khoẻ của các nhà cung cấp dựng sẵn có báo cáo.
    pub fn trang_thai_tat_ca(&self) -> serde_json::Map<String, Value> {
        let mut out = serde_json::Map::new();
        for ncc in self.dang_dung() {
            let id = ncc.id();
            if let Some(val) = ncc.trang_thai_suc_khoe() {
                out.insert(id.to_string(), val);
            }
        }
        out
    }

    /// Hợp nhất danh mục, trạng thái chạy và model của các nhà cung cấp dựng sẵn vào snapshot.
    pub fn gop_vao_snapshot(&self, snap: &mut ThongTinSnapshot) {
        for ncc in self.dang_dung() {
            let id = ncc.id().to_string();
            // Manifest viết cho bản Python; bản Rust làm được thêm gì thì khai thêm.
            let muc = snap.catalog.entry(id.clone()).or_insert_with(|| MucCatalog {
                id: id.clone(),
                ten: ncc.ten().to_string(),
                tien_to: ncc.tien_to().to_string(),
                cung_cap: ncc.cung_cap(),
                nguy_hiem: Vec::new(),
                loai: Some("ai".to_string()),
                so_do_tim_kiem: Vec::new(),
                webhook: None,
                quyen_tab: None,
                dich_vu_phu: Vec::new(),
                can_gpu: false,
            });
            for kn in ncc.cung_cap() {
                if !muc.cung_cap.contains(&kn) {
                    muc.cung_cap.push(kn);
                }
            }
            snap.dang_chay.insert(id.clone());

            let dang_co = ncc.danh_sach_models();
            let so = snap.model_so.entry(id.clone()).or_insert_with(|| {
                dang_co
                    .iter()
                    .map(|m| MucModelSo {
                        id: m.id.clone(),
                        nhan: m.nhan.clone(),
                        kha_nang: Some(m.kha_nang.clone()),
                        muc: Vec::new(),
                        con: true,
                    })
                    .collect()
            });
            // Sổ có thể đọc từ đĩa, nên mức luôn lấy theo model đang có.
            let tien_to = format!("{}/", ncc.tien_to());
            let ngan = |m: &str| m.strip_prefix(tien_to.as_str()).unwrap_or(m).to_string();
            for m in so {
                if let Some(co) = dang_co.iter().find(|co| ngan(&co.id) == ngan(&m.id)) {
                    m.muc.clone_from(&co.muc);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{BoxFutureChat, NhaCungCapChat, SoNhaCungCap, ThongTinModel, chi_nhan_chu};
    use serde_json::{Value, json};
    use std::collections::{BTreeMap, BTreeSet};
    use std::sync::{Arc, Mutex};

    struct NoiThu {
        ma: &'static str,
        da_nhan: Mutex<Vec<BTreeSet<String>>>,
    }

    impl NhaCungCapChat for NoiThu {
        fn id(&self) -> &str {
            self.ma
        }

        fn ten(&self) -> &str {
            self.ma
        }

        fn tien_to(&self) -> &str {
            self.ma
        }

        fn cung_cap(&self) -> Vec<String> {
            vec!["chat".into()]
        }

        fn danh_sach_models(&self) -> Vec<ThongTinModel> {
            Vec::new()
        }

        fn chat<'a>(&'a self, _than: &'a Value, _stream: bool) -> BoxFutureChat<'a> {
            Box::pin(async { unreachable!("không gọi chat trong phép thử này") })
        }

        fn dang_dung(&self) -> bool {
            false
        }

        fn dat_tam_dung(&self, email: &BTreeSet<String>) {
            self.da_nhan.lock().expect("khoá").push(email.clone());
        }
    }

    #[test]
    fn thay_nha_cung_cap_van_nhan_tam_dung_va_xoa_so_bao_moi_noi() {
        let so = SoNhaCungCap::moi();
        let tao = |ma| Arc::new(NoiThu { ma, da_nhan: Mutex::default() });
        let a = tao("a");
        let b = tao("b");
        let rong = BTreeSet::new();
        let email = BTreeSet::from(["a@example.com".to_string()]);
        so.dang_ky(a.clone());
        so.dang_ky(b.clone());
        so.dat_tam_dung(BTreeMap::from([("a".into(), email.clone())]));
        assert_eq!(*a.da_nhan.lock().expect("khoá"), [rong.clone(), email.clone()]);
        assert_eq!(*b.da_nhan.lock().expect("khoá"), [rong.clone(), rong.clone()]);
        let moi = tao("a");
        so.dang_ky(moi.clone());
        assert_eq!(*moi.da_nhan.lock().expect("khoá"), [email.clone()]);
        so.dat_tam_dung(BTreeMap::new());
        assert_eq!(*moi.da_nhan.lock().expect("khoá"), [email, rong.clone()]);
        assert_eq!(*b.da_nhan.lock().expect("khoá"), [rong.clone(), rong.clone(), rong]);
        assert_eq!(a.da_nhan.lock().expect("khoá").len(), 2);
    }

    #[test]
    fn khong_bo_im_khoi_khong_phai_chu() {
        let hoi = |nd: serde_json::Value| chi_nhan_chu(&json!({"messages": [{"role": "system", "content": "a"}, {"role": "user", "content": nd}]}));
        assert!(hoi(json!("chữ")).is_ok() && hoi(json!([{"type": "text", "text": "a"}])).is_ok() && hoi(json!(null)).is_ok() && chi_nhan_chu(&json!({})).is_ok());
        for la in [json!([{"type": "text", "text": "a"}, {"type": "image_url", "image_url": {"url": "x"}}]), json!([{"type": "input_audio"}]), json!(["a"])] {
            let e = hoi(la).expect_err("phải báo");
            assert_eq!((e.ma, e.code.as_deref()), (400, Some("unsupported_content")));
        }
    }
}
