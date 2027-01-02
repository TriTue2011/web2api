//! mcp-ngoai — nối máy chủ MCP của bên thứ ba (Streamable HTTP) để các công cụ của nó hiện thành thiết bị trong sổ thiết bị.
//!
//! Máy chủ ngoài là KHÔNG TIN ĐƯỢC, nên mọi thứ nó nói đều đi qua cùng cổng duyệt của sổ thiết bị:
//! - mỗi công cụ là MỘT thực thể loại `cong_cu` với một hành động `goi`, rủi ro «ghi». Thực thể mới ở trạng thái «chờ xác nhận»: quản
//!   trị bấm xác nhận thì mới chạy được. `readOnlyHint` của máy chủ ngoài bị bỏ qua — nó tự khai nên không đủ làm bằng chứng để hạ rủi ro;
//! - sổ thiết bị băm `tinh_nang` để biết định nghĩa có đổi không. Mô tả hiển thị bị cắt và làm sạch nên đổi chữ ở đuôi sẽ không làm băm
//!   đổi; vì vậy `dau_van_tay` trong `tinh_nang` là băm của định nghĩa NGUYÊN BẢN (tên, mô tả, lược đồ) cùng địa chỉ máy chủ. Máy chủ
//!   đổi định nghĩa hay đổi địa chỉ dưới cùng một tên đều phải duyệt lại, không cần kho duyệt thứ hai;
//! - máy chủ ngoài do QUẢN TRỊ khai (địa chỉ và mã truy cập nằm trong trường bí mật 0600), khách không khai được;
//! - chữ từ máy chủ ngoài (tên, mô tả, kết quả) bị bỏ ký tự điều khiển và ký tự vô hình, cắt độ dài, và kết quả luôn mang
//!   `nguon_ngoai: true` để chỗ dùng biết đó là dữ liệu chứ không phải lệnh;
//! - máy ngoài có thể vọng lại chính mã truy cập hay địa chỉ của nó: mọi chữ nhận về đều thay hai thứ đó bằng «***» trước khi cắt;
//! - danh sách công cụ lấy về và nhớ lại: `thuc_the()` không bao giờ gọi mạng. Một máy hỏng chỉ làm mất công cụ của chính nó;
//! - `tools/call` không bao giờ tự gửi lại: hết giờ hay đứt giữa chừng là chưa biết công cụ đã chạy chưa.

use std::collections::{BTreeMap, BTreeSet};
use std::future::Future;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};
use std::time::{Duration, Instant};

use futures_util::future::join_all;
use serde_json::{Map, Value, json};

use super::{BoiCanh, BoxFuture, CachGoi, LoiGoi, ModuleRust, PhamVi, doc_mang, khach_http, phan_loai_loi};
use crate::crypto::sha256_hex;
use crate::doc_sse::DocSse;
use crate::quan_tri::thiet_bi::{NguonThucThe, json_chuan_sap_xep};
use crate::quan_tri::tien_ich::percent_decode_path;
use crate::thoi_gian::{ghi_iso_utc_secs, unix_now_secs};

const PHIEN_BAN_GIAO_THUC: &str = "2025-06-18";
const TOI_DA_MAY: usize = 8;
const TOI_DA_CONG_CU: usize = 64;
const TOI_DA_THAM_SO: usize = 12;
const TOI_DA_TRANG: u64 = 5;
/// Đoạn địa chỉ dài từ đây trở lên thì coi là mã truy cập, ngắn hơn là chữ thường.
const DAI_NHU_MA: usize = 16;
const TRAN_THAN: usize = 2 * 1024 * 1024;
const TRAN_MO_TA: usize = 300;
const TRAN_KET_QUA: usize = 6000;
const HET_GIO_LIET_KE: Duration = Duration::from_secs(20);
const HET_GIO_GOI: Duration = Duration::from_secs(60);
/// Hạn cho phần việc của lượt nạp một máy (mở phiên + mọi trang), kể cả phân giải tên miền.
/// Đóng phiên nằm NGOÀI hạn này với trần riêng: hết hạn không được hủy DELETE hay bỏ danh sách đã lấy xong.
const HET_GIO_NAP: Duration = Duration::from_secs(45);
/// Trần riêng cho lượt đóng phiên (DELETE): máy ngoài treo ở bước này không được giữ lượt gọi.
const HET_GIO_DONG_PHIEN: Duration = Duration::from_secs(5);
const LAM_MOI: Duration = Duration::from_secs(600);
const THU_LAI: Duration = Duration::from_secs(60);

struct May {
    ten: String,
    /// Có thể chứa mã trong đường dẫn: không đưa vào câu lỗi, trạng thái hay nhật ký.
    url: String,
    token: Option<String>,
}

impl May {
    /// Bỏ mã truy cập và địa chỉ của chính máy này khỏi chữ nó gửi về.
    fn che(&self, s: &str) -> String {
        self.bi_mat().into_iter().fold(s.to_string(), |s, m| s.replace(&m, "***"))
    }

    /// Mọi chuỗi có thể là mã của máy này, dài trước ngắn sau trong từng nhóm.
    fn bi_mat(&self) -> Vec<String> {
        let goc = reqwest::Url::parse(&self.url).ok();
        // Phần sau tên miền chỉ che khi đủ dài để là mã: «/mcp» là chữ thường gặp trong tài liệu.
        let duoi = goc.as_ref().map(|u| u.query().map_or_else(|| u.path().to_string(), |q| format!("{}?{q}", u.path()))).filter(|d| d.len() >= DAI_NHU_MA);
        // Máy ngoài thường chỉ vọng lại GIÁ TRỊ của mã («khoá X sai»), nên từng đoạn đường dẫn và từng giá trị truy vấn cũng che riêng,
        // cả dạng còn mã hoá % lẫn dạng đã giải. Đoạn đường dẫn ngắn («products») là chữ thường gặp trong kết quả nên để nguyên.
        let mut le: Vec<String> = Vec::new();
        if let Some(u) = &goc {
            let doan = u.path_segments().into_iter().flatten().filter(|d| d.len() >= DAI_NHU_MA);
            le.extend(doan.flat_map(|d| [d.to_string(), percent_decode_path(d)]));
            le.extend(u.query().into_iter().flat_map(|q| q.split('&')).filter_map(|c| Some(c.split_once('=')?.1.to_string())));
            le.extend(u.query_pairs().map(|(_, v)| v.into_owned()));
        }
        le.retain(|d| d.len() >= 8);
        le.sort_by_key(|d| std::cmp::Reverse(d.len()));
        [Some(self.url.clone()), duoi, self.token.clone()].into_iter().flatten().chain(le).collect()
    }

    /// Tên đi nguyên văn tới AI và trang quản trị nên không che được: tên vọng lại mã truy cập của máy này thì bỏ. Chỉ xét chuỗi đủ dài
    /// để là mã: giá trị truy vấn ngắn («features=database») là chữ thường gặp trong tên công cụ.
    fn ten_sach(&self, s: &str) -> bool {
        ten_an_toan(s) && !self.token.as_deref().is_some_and(|t| s.contains(t)) && !self.bi_mat().iter().any(|m| m.len() >= DAI_NHU_MA && s.contains(m.as_str()))
    }

    fn gon(&self, s: &str, toi_da: usize) -> String {
        self.che(&gon(s)).chars().take(toi_da).collect()
    }
}

#[derive(Clone)]
struct CongCu {
    ten: String,
    mo_ta: String,
    /// Lược đồ rút gọn cho AI và bộ kiểm của lõi: tên, kiểu, bắt buộc. Mô tả tham số của bên thứ ba không giữ.
    tham_so: Value,
    dau_van_tay: String,
}

#[derive(Default)]
struct Nho {
    cong_cu: Vec<CongCu>,
    loi: Option<String>,
    /// Cảnh báo chỉ để hiện (ví dụ danh sách bị cắt vì vượt trần): không làm máy thành lỗi.
    canh_bao: Option<String>,
    het_han: Option<Instant>,
    luc: Option<i64>,
    /// Lúc bắt đầu lượt đọc đã ghi bản này: lượt đọc cũ hơn không được ghi đè.
    moc: Option<Instant>,
}

/// Bộ nhớ của từng máy, dùng chung giữa các thể hiện cùng cấu hình: thể hiện đang phục vụ và thể hiện của lượt cài lại.
static NHO_CHUNG: Mutex<BTreeMap<String, Weak<Mutex<Nho>>>> = Mutex::new(BTreeMap::new());

fn nho_chung(khoa: String) -> Arc<Mutex<Nho>> {
    let mut so = NHO_CHUNG.lock().unwrap_or_else(PoisonError::into_inner);
    so.retain(|_, n| n.strong_count() > 0);
    if let Some(n) = so.get(&khoa).and_then(Weak::upgrade) {
        return n;
    }
    let n: Arc<Mutex<Nho>> = Arc::default();
    so.insert(khoa, Arc::downgrade(&n));
    n
}

struct McpNgoai {
    id: String,
    tien_to: String,
    may: Vec<May>,
    cach: CachGoi,
    nho: BTreeMap<String, Arc<Mutex<Nho>>>,
    /// Dấu đã đưa cho cổng duyệt, không đổi theo lượt nạp nền.
    dau_da_dua: Mutex<BTreeMap<String, String>>,
}

enum Loi {
    Goi(LoiGoi),
    Khac(String),
    /// Yêu cầu đã đi mà luồng đóng/lỗi trước câu trả lời: chưa biết máy chủ đã làm gì.
    ChuaRo(String),
}

impl Loi {
    fn cau(&self) -> String {
        match self {
            Self::Goi(l) => l.cau().to_string(),
            Self::Khac(s) | Self::ChuaRo(s) => s.clone(),
        }
    }

    /// Yêu cầu đã đi mà không biết máy chủ đã làm gì.
    fn khong_ro(&self) -> bool {
        matches!(self, Self::Goi(LoiGoi::HetGio | LoiGoi::DutGiuaChung) | Self::ChuaRo(_))
    }
}

/// Thời gian còn lại của một yêu cầu trong hạn chót chung của lượt nạp, không quá trần từng yêu cầu.
/// Hết hạn thì báo hết giờ ngay thay vì gửi yêu cầu mới. Không có hạn chót (phiên gọi công cụ) thì dùng trần từng yêu cầu.
fn con_lai(han: Option<Instant>) -> Result<Duration, Loi> {
    match han {
        None => Ok(HET_GIO_LIET_KE),
        Some(han) => {
            let con = han.saturating_duration_since(Instant::now());
            if con.is_zero() { Err(Loi::Goi(LoiGoi::HetGio)) } else { Ok(con.min(HET_GIO_LIET_KE)) }
        }
    }
}

/// Chạy việc trong hạn chót rồi đóng phiên ngoài hạn đó: việc xong sát hạn vẫn giữ kết quả dù đóng phiên chậm,
/// việc quá hạn bị hủy nhưng phiên vẫn được đóng, không để phiên treo phía máy ngoài.
#[cfg(test)]
async fn trong_han_roi_dong<T, F, D>(han: Instant, viec: F, dong: D) -> Result<T, Loi>
where
    F: Future<Output = Result<T, Loi>>,
    D: Future<Output = ()>,
{
    let kq = tokio::time::timeout_at(tokio::time::Instant::from_std(han), viec).await.unwrap_or(Err(Loi::Goi(LoiGoi::HetGio)));
    dong.await;
    kq
}

/// Chữ, số, «-»; không «_» để «<máy>__<công cụ>» luôn tách được đúng một chỗ.
fn ten_may_hop_le(s: &str) -> bool {
    (1..=32).contains(&s.len()) && s.bytes().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-')
}

/// Cùng luật với khách MCP của Ralo: tên công cụ ngoài đi vào mã thực thể nên chỉ nhận bộ chữ hẹp.
fn ten_an_toan(s: &str) -> bool {
    (1..=64).contains(&s.len()) && s.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_' || c == b'-')
}

/// Một dòng chữ gọn: khoảng trắng thành dấu cách, bỏ ký tự điều khiển và vô hình.
fn gon(s: &str) -> String {
    let mut ra = String::new();
    for (c, an) in super::xet_vo_hinh(s) {
        let c = if c.is_whitespace() {
            ' '
        } else if c.is_control() || an {
            continue;
        } else {
            c
        };
        if c == ' ' && ra.ends_with(' ') {
            continue;
        }
        ra.push(c);
    }
    ra.trim().to_string()
}

/// Kết quả công cụ: giữ xuống dòng và tab, bỏ ký tự điều khiển khác và vô hình, che bí mật của máy, cắt theo ký tự. Trả thêm «đã cắt».
fn gon_ket_qua(may: &May, s: &str, toi_da: usize) -> (String, bool) {
    let sach: String = super::xet_vo_hinh(s)
        .filter_map(|(c, an)| (matches!(c, '\n' | '\t') || !(c.is_control() || an)).then_some(c))
        .collect();
    let sach = may.che(&sach);
    let sach = sach.trim();
    match sach.char_indices().nth(toi_da) {
        Some((i, _)) => (format!("{}\n…[đã cắt]", &sach[..i]), true),
        None => (sach.to_string(), false),
    }
}

fn dau_van_tay(url: &str, t: &Value) -> String {
    let goc = json!({"url": url, "name": t["name"], "title": t["title"], "description": t["description"], "inputSchema": t["inputSchema"]});
    sha256_hex(json_chuan_sap_xep(&goc).as_bytes())[..32].to_string()
}

pub(super) fn dung(bc: &BoiCanh<'_>) -> Result<Arc<dyn ModuleRust>, String> {
    let ds = doc_mang(bc.cau_hinh.get("danh_sach_may"), "danh_sach_may")?;
    if ds.is_empty() {
        return Err("Chưa khai máy chủ MCP nào (danh_sach_may).".into());
    }
    if ds.len() > TOI_DA_MAY {
        return Err(format!("Tối đa {TOI_DA_MAY} máy chủ MCP."));
    }
    let mut may: Vec<May> = Vec::new();
    for (i, m) in ds.iter().enumerate() {
        let chu = |k: &str| m[k].as_str().map_or("", str::trim);
        let ten = chu("ten");
        if !ten_may_hop_le(ten) {
            return Err(format!("Máy chủ thứ {} cần «ten» gồm chữ thường, số và «-», dài tối đa 32 ký tự.", i + 1));
        }
        if may.iter().any(|x| x.ten == ten) {
            return Err(format!("Tên máy chủ «{ten}» bị trùng."));
        }
        let loi = |e: &str| format!("Máy chủ «{ten}»: {e}.");
        let url = reqwest::Url::parse(chu("url")).map_err(|_| loi("«url» không hợp lệ"))?;
        // Chỉ https; http thuần chỉ cho test trên 127.0.0.1. Địa chỉ nội bộ vẫn bị `khach_http` chặn ở mỗi lượt gọi.
        let https_hoac_thu = url.scheme() == "https" || (url.scheme() == "http" && bc.cho_phep_loopback);
        if !https_hoac_thu || !url.has_host() || !url.username().is_empty() || url.password().is_some() {
            return Err(loi("«url» phải là https://… và không chứa tên đăng nhập"));
        }
        let token = match chu("token") {
            "" => None,
            t if t.len() <= 1024 && t.bytes().all(|c| c.is_ascii_graphic()) => Some(t.to_string()),
            _ => return Err(loi("«token» chỉ gồm ký tự in được, tối đa 1024")),
        };
        may.push(May { ten: ten.to_string(), url: url.to_string(), token });
    }
    let nho = may.iter().map(|m| (m.ten.clone(), nho_chung(sha256_hex(json!([bc.id, m.ten, m.url, m.token]).to_string().as_bytes())))).collect();
    Ok(Arc::new(McpNgoai {
        id: bc.id.into(),
        tien_to: bc.tien_to.into(),
        may,
        cach: CachGoi { cho_phep_loopback: bc.cho_phep_loopback, pham_vi: PhamVi::Internet, kiem_tls: true, het_gio: HET_GIO_LIET_KE, tran_byte: TRAN_THAN },
        nho,
        dau_da_dua: Mutex::default(),
    }))
}

/// Phần tử trả lời đúng với yêu cầu số `id`; thông báo và phần tử của yêu cầu khác bị bỏ qua.
fn khop(v: &Value, id: u64) -> Option<Value> {
    let ra = |v: &Value| (v["id"] == json!(id) && (v.get("result").is_some() || v.get("error").is_some())).then(|| v.clone());
    match v {
        Value::Array(a) => a.iter().find_map(ra),
        _ => ra(v),
    }
}

/// `result` của một câu trả lời JSON-RPC; `error` thành câu lỗi đã làm sạch.
fn ket_qua(may: &May, v: &Value) -> Result<Value, String> {
    match v.get("error") {
        Some(e) => Err(format!("máy chủ ngoài báo lỗi: {}", may.gon(e["message"].as_str().unwrap_or("không rõ"), 200))),
        None => Ok(v["result"].clone()),
    }
}

/// Phiên đang mở với một máy: mã phiên máy cấp (nếu có) và phiên bản giao thức máy đã chọn.
struct Phien {
    ma: Option<String>,
    ban: String,
}

/// Nhận mã phiên máy vừa cấp: mã cũ khác mã mới thì giữ lại trong `ma_thua` để đóng riêng, không để phiên nào treo.
fn nhan_ma(phien: &mut Phien, ma_thua: &mut Vec<String>, ma: Option<String>) {
    if let Some(ma) = ma {
        if let Some(cu) = phien.ma.replace(ma) {
            if Some(&cu) != phien.ma.as_ref() {
                ma_thua.push(cu);
            }
        }
    }
}

impl McpNgoai {
    fn nho(&self, ten: &str) -> MutexGuard<'_, Nho> {
        self.nho[ten].lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Gửi MỘT yêu cầu JSON-RPC. Có `doi_id` thì đọc cho tới khi gặp đúng câu trả lời (JSON một khối hoặc luồng SSE, luồng còn mở sau
    /// câu trả lời cũng không sao); không có thì là thông báo, không đọc thân. `het_gio` tính cả phân giải tên miền.
    /// Trả kèm mã phiên máy cấp trong tiêu đề phản hồi, kể cả khi thân hỏng hay hết giờ giữa chừng: mã được ghi vào ô riêng
    /// ngay khi nhận tiêu đề nên hủy future vì hết giờ cũng không mất mã cần đóng.
    async fn gui(&self, may: &May, phien: &Phien, than: &Value, doi_id: Option<u64>, het_gio: Duration) -> (Result<Option<Value>, Loi>, Option<String>) {
        let ma_phien = Arc::new(Mutex::new(None));
        let kq = tokio::time::timeout(het_gio, self.gui_mot(may, phien, than, doi_id, het_gio, &ma_phien)).await.unwrap_or(Err(Loi::Goi(LoiGoi::HetGio)));
        let ma = ma_phien.lock().unwrap_or_else(PoisonError::into_inner).take();
        (kq, ma)
    }

    async fn gui_mot(&self, may: &May, phien: &Phien, than: &Value, doi_id: Option<u64>, het_gio: Duration, ma_phien: &Mutex<Option<String>>) -> Result<Option<Value>, Loi> {
        let (khach, url) = khach_http(CachGoi { het_gio, ..self.cach }, &may.url).await.map_err(Loi::Goi)?;
        let mut yc = khach
            .post(url)
            .header("Accept", "application/json, text/event-stream")
            .header("MCP-Protocol-Version", &phien.ban)
            .json(than);
        if let Some(t) = &may.token {
            yc = yc.bearer_auth(t);
        }
        if let Some(p) = &phien.ma {
            yc = yc.header("Mcp-Session-Id", p);
        }
        let mut tra = yc.send().await.map_err(|e| Loi::Goi(phan_loai_loi(&e)))?;
        let ma = tra.status().as_u16();
        let phien_moi = tra
            .headers()
            .get("mcp-session-id")
            .and_then(|v| v.to_str().ok())
            .filter(|s| !s.is_empty() && s.len() <= 256 && s.bytes().all(|c| c.is_ascii_graphic()))
            .map(str::to_string);
        // Ghi mã ngay khi nhận tiêu đề, trước khi xét mã HTTP hay đọc thân: mọi đường hỏng sau đây vẫn còn mã để đóng phiên.
        if phien_moi.is_some() {
            *ma_phien.lock().unwrap_or_else(PoisonError::into_inner) = phien_moi;
        }
        match ma {
            200..=299 => {}
            401 | 403 => return Err(Loi::Khac(format!("máy chủ ngoài từ chối thông tin đăng nhập (HTTP {ma})"))),
            _ => return Err(Loi::Khac(format!("máy chủ ngoài trả HTTP {ma}"))),
        }
        let Some(id) = doi_id else { return Ok(None) };
        let la_sse = tra
            .headers()
            .get("content-type")
            .and_then(|v| v.to_str().ok())
            .is_some_and(|k| k.to_ascii_lowercase().contains("text/event-stream"));
        if la_sse {
            let mut sse = DocSse::moi(tra, TRAN_THAN);
            loop {
                match sse.ke().await {
                    Ok(Some(ds)) => {
                        if let Some(v) = ds.iter().find_map(|v| khop(v, id)) {
                            return Ok(Some(v));
                        }
                    }
                    Ok(None) => return Err(Loi::ChuaRo("luồng của máy chủ ngoài đóng mà chưa có câu trả lời".into())),
                    Err(e) => return Err(Loi::ChuaRo(format!("luồng của máy chủ ngoài: {e}"))),
                }
            }
        }
        let mut dem: Vec<u8> = Vec::new();
        while let Some(k) = tra.chunk().await.map_err(|e| Loi::Goi(phan_loai_loi(&e)))? {
            if dem.len().saturating_add(k.len()) > TRAN_THAN {
                return Err(Loi::Goi(LoiGoi::QuaLon));
            }
            dem.extend_from_slice(&k);
        }
        let v: Value = serde_json::from_slice(&dem).map_err(|_| Loi::Khac("phản hồi của máy chủ ngoài không phải JSON".into()))?;
        match khop(&v, id) {
            Some(v) => Ok(Some(v)),
            None => Err(Loi::Khac("phản hồi của máy chủ ngoài không có câu trả lời cho yêu cầu".into())),
        }
    }

    /// `initialize` rồi `notifications/initialized`; giữ mã phiên và phiên bản giao thức máy chủ chọn.
    /// Hỏng sau khi máy đã cấp mã phiên thì đóng phiên đó ngay, không để phiên treo phía máy ngoài.
    /// Có `han` (lượt nạp) thì mỗi yêu cầu chỉ được dùng thời gian còn lại của hạn chung, đóng phiên khi hỏng nằm ngoài hạn.
    async fn mo_phien(&self, may: &May, han: Option<Instant>) -> Result<Phien, Loi> {
        let dau = json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {
            "protocolVersion": PHIEN_BAN_GIAO_THUC, "capabilities": {}, "clientInfo": {"name": "web2api", "version": "1"}}});
        let mut phien = Phien { ma: None, ban: PHIEN_BAN_GIAO_THUC.into() };
        let mut ma_thua: Vec<String> = Vec::new();
        // Mọi đường hỏng sau khi máy đã cấp mã (thân hỏng, hết giờ, hết hạn, thông báo hỏng) đều về một bước đóng ở dưới,
        // giữ nguyên lỗi gốc; mã nhận được ghi ngay cả khi yêu cầu hỏng.
        let kq = async {
            let (kq, ma) = self.gui(may, &phien, &dau, Some(1), con_lai(han)?).await;
            nhan_ma(&mut phien, &mut ma_thua, ma);
            let r = ket_qua(may, &kq?.unwrap_or(Value::Null)).map_err(Loi::Khac)?;
            // Dạng ngày YYYY-MM-DD; chữ khác không được vào tiêu đề yêu cầu.
            if let Some(b) = r["protocolVersion"].as_str().filter(|b| b.len() == 10 && b.bytes().all(|c| c.is_ascii_digit() || c == b'-')) {
                phien.ban = b.into();
            }
            let xong = json!({"jsonrpc": "2.0", "method": "notifications/initialized"});
            // Hết hạn ngay sau `initialize` cũng phải đi qua nhánh lỗi để đóng phiên đã có mã, không trả về sớm.
            let (kq, ma) = match con_lai(han) {
                Ok(con) => self.gui(may, &phien, &xong, None, con).await,
                Err(e) => (Err(e), None),
            };
            nhan_ma(&mut phien, &mut ma_thua, ma);
            kq.map(|_| ())
        }
        .await;
        for ma in ma_thua {
            self.dong_phien(may, &Phien { ma: Some(ma), ban: phien.ban.clone() }).await;
        }
        match kq {
            Ok(()) => Ok(phien),
            Err(e) => {
                self.dong_phien(may, &phien).await;
                Err(e)
            }
        }
    }

    /// Đóng phiên có mã bằng HTTP DELETE theo giao thức MCP, trần giờ riêng, lỗi đóng thì bỏ qua:
    /// phiên chỉ dùng một lượt nên không đóng được cũng không đổi kết quả việc vừa làm.
    async fn dong_phien(&self, may: &May, phien: &Phien) {
        let Some(ma) = &phien.ma else { return };
        let viec = async {
            let (khach, url) = khach_http(CachGoi { het_gio: HET_GIO_DONG_PHIEN, ..self.cach }, &may.url).await.ok()?;
            let mut yc = khach.delete(url).header("MCP-Protocol-Version", &phien.ban).header("Mcp-Session-Id", ma);
            if let Some(t) = &may.token {
                yc = yc.bearer_auth(t);
            }
            let _ = yc.send().await;
            Some(())
        };
        let _ = tokio::time::timeout(HET_GIO_DONG_PHIEN, viec).await;
    }

    /// Lấy danh sách công cụ, đi theo `nextCursor` có trần. Công cụ tên lạ hoặc trùng bị bỏ.
    /// Trả kèm cờ danh sách bị cắt vì vượt trần công cụ/trang để nơi nạp báo ra, không lặng lẽ bỏ phần thừa.
    async fn liet_ke_trang(&self, may: &May, phien: &Phien, han: Instant) -> Result<(Vec<CongCu>, bool), Loi> {
        let (mut ra, mut da, mut con_tro, mut bi_cat) = (Vec::new(), BTreeSet::new(), None::<String>, false);
        for trang in 0..TOI_DA_TRANG {
            let id = 10 + trang;
            let tham = con_tro.as_ref().map_or_else(|| json!({}), |c| json!({"cursor": c}));
            let yc = json!({"jsonrpc": "2.0", "id": id, "method": "tools/list", "params": tham});
            let (kq, _) = self.gui(may, phien, &yc, Some(id), con_lai(Some(han))?).await;
            let r = ket_qua(may, &kq?.unwrap_or(Value::Null)).map_err(Loi::Khac)?;
            // Trang thiếu `tools` hay `tools` không phải mảng là phản hồi hỏng, không phải «máy không còn công cụ nào»:
            // báo lỗi để `nap` giữ danh sách cũ và thử lại sớm, thay vì ghi đè bằng danh sách rỗng.
            let Some(ds) = r["tools"].as_array() else {
                return Err(Loi::Khac("phản hồi danh sách công cụ của máy chủ ngoài thiếu «tools» dạng mảng".into()));
            };
            for t in ds {
                let Some(ten) = t["name"].as_str().filter(|s| may.ten_sach(s)) else { continue };
                if ra.len() >= TOI_DA_CONG_CU {
                    bi_cat |= !da.contains(ten);
                    continue;
                }
                if !da.insert(ten.to_string()) {
                    continue;
                }
                let tham_so = luoc_do_gon(may, &t["inputSchema"]);
                ra.push(CongCu { ten: ten.into(), mo_ta: may.gon(t["description"].as_str().unwrap_or(""), TRAN_MO_TA), tham_so, dau_van_tay: dau_van_tay(&may.url, t) });
            }
            con_tro = r["nextCursor"].as_str().filter(|c| !c.is_empty() && c.len() <= 512).map(str::to_string);
            if con_tro.is_none() || ra.len() >= TOI_DA_CONG_CU {
                bi_cat |= con_tro.is_some();
                break;
            }
        }
        // Hết trần trang mà vẫn còn con trỏ là danh sách bị cắt.
        bi_cat |= con_tro.is_some();
        Ok((ra, bi_cat))
    }

    /// Ghi danh sách vừa đọc vào bộ nhớ đệm để bản mới hiện ra chờ duyệt lại.
    fn ghi_nho(&self, may: &May, cc: &[CongCu], moc: Instant, bi_cat: bool) {
        let cc = cc.to_vec();
        let mut o = self.nho(&may.ten);
        if o.moc.is_some_and(|m| m > moc) {
            return;
        }
        // Bị cắt chỉ là cảnh báo: phần trong trần vẫn dùng tốt, không ghi vào `loi` kẻo cả máy thành không hợp lệ.
        let canh_bao = bi_cat.then(|| format!("Máy «{}»: danh sách công cụ vượt trần {TOI_DA_CONG_CU} công cụ/{TOI_DA_TRANG} trang nên đã bị cắt.", may.ten));
        *o = Nho { cong_cu: cc, loi: None, canh_bao, het_han: Some(Instant::now() + LAM_MOI), luc: Some(unix_now_secs()), moc: Some(moc) };
    }

    /// Ghi lỗi nạp vào bản ghi nhớ, giữ danh sách cũ (thực thể không chớp tắt) và hẹn thử lại sớm. Trả câu lỗi.
    fn ghi_loi_nap(&self, may: &May, e: &Loi, moc: Instant) -> String {
        let cau = format!("Máy «{}»: {}.", may.ten, e.cau());
        let mut o = self.nho(&may.ten);
        if o.moc.is_none_or(|m| m <= moc) {
            o.loi = Some(cau.clone());
            o.het_han = Some(Instant::now() + THU_LAI);
            o.moc = Some(moc);
        }
        cau
    }

    /// Nạp lại công cụ của một máy. Hỏng thì giữ danh sách cũ và thử lại sớm.
    /// Mở phiên và mọi trang dùng chung một hạn chót; kết quả nạp (thành công hay thất bại) ghi vào bộ nhớ đệm
    /// NGAY khi có, trước khi đóng phiên, như đường gọi công cụ: đóng phiên chậm không được giữ một bản cũ rồi
    /// ghi đè bản mới hơn mà lượt gọi đồng thời vừa ghi. Đóng phiên nằm ngoài hạn, lỗi đóng không đổi kết quả nạp.
    async fn nap(&self, may: &May) -> Result<(), String> {
        let bat_dau = Instant::now();
        let han = bat_dau + HET_GIO_NAP;
        let phien = match self.mo_phien(may, Some(han)).await {
            Ok(phien) => phien,
            Err(e) => return Err(self.ghi_loi_nap(may, &e, bat_dau)),
        };
        let moc = Instant::now();
        let ds = tokio::time::timeout_at(tokio::time::Instant::from_std(han), self.liet_ke_trang(may, &phien, han)).await.unwrap_or(Err(Loi::Goi(LoiGoi::HetGio)));
        let kq = match ds {
            Ok((cc, bi_cat)) => {
                self.ghi_nho(may, &cc, moc, bi_cat);
                Ok(())
            }
            Err(e) => Err(self.ghi_loi_nap(may, &e, moc)),
        };
        self.dong_phien(may, &phien).await;
        kq
    }

    fn can_nap(&self, ten: &str) -> bool {
        self.nho(ten).het_han.is_none_or(|h| Instant::now() >= h)
    }

    /// Máy, tên công cụ và đúng dấu đã đưa ra trong danh sách thực thể.
    fn tim(&self, id_thuc_the: &str) -> Option<(&May, String, String)> {
        let dau = self.dau_da_dua.lock().unwrap_or_else(PoisonError::into_inner).get(id_thuc_the).cloned()?;
        self.may.iter().find_map(|m| {
            let ten = id_thuc_the.strip_prefix(&format!("{}.{}__", self.tien_to, m.ten))?;
            Some((m, ten.to_string(), dau.clone()))
        })
    }

    async fn goi(&self, cong_cu: Option<(&May, String, String)>, hanh_dong: &str, ts: Map<String, Value>) -> Result<Value, String> {
        if hanh_dong != "goi" {
            return Err("Công cụ ngoài chỉ có hành động «goi».".into());
        }
        let (may, ten, dau_da_duyet) = cong_cu.ok_or("Công cụ này không còn ở máy chủ ngoài (đã đổi hoặc bị gỡ).")?;
        // Máy ngoài có thể đã đổi mô tả/lược đồ dưới cùng một tên từ lần nạp trước. Giữ dấu đã duyệt của chính lượt gọi này,
        // đọc lại định nghĩa hiện tại và gọi trên CÙNG một phiên, so dấu trực tiếp với bản vừa đọc: bộ nhớ đệm không phải
        // bằng chứng duyệt, và lượt nạp đồng thời ghi đè bộ nhớ đệm không được đổi dấu của lượt gọi này.
        // Vẫn cập nhật bộ nhớ đệm để bản đổi hiện ra chờ duyệt lại; nạp hỏng, mất công cụ hay lệch dấu thì không gửi `tools/call`.
        let bat_dau = Instant::now();
        let han = bat_dau + HET_GIO_NAP;
        let phien = match self.mo_phien(may, Some(han)).await {
            Ok(phien) => phien,
            Err(e) => return Err(self.ghi_loi_nap(may, &e, bat_dau)),
        };
        let kq = async {
            let moc = Instant::now();
            let ds = tokio::time::timeout_at(tokio::time::Instant::from_std(han), self.liet_ke_trang(may, &phien, han)).await.unwrap_or(Err(Loi::Goi(LoiGoi::HetGio)));
            match ds {
                Err(e) => Err(self.ghi_loi_nap(may, &e, moc)),
                Ok((cc, bi_cat)) => {
                    self.ghi_nho(may, &cc, moc, bi_cat);
                    match cc.iter().find(|c| c.ten == ten) {
                        Some(c) if c.dau_van_tay == dau_da_duyet => self.goi_trong(may, &ten, ts, &phien).await,
                        Some(_) => Err("Chưa gọi: công cụ đã đổi, cần duyệt lại.".into()),
                        None => Err("Định nghĩa công cụ ở máy chủ ngoài đã đổi hoặc công cụ đã bị gỡ; chưa gọi, cần duyệt lại bản mới.".into()),
                    }
                }
            }
        }
        .await;
        self.dong_phien(may, &phien).await;
        kq
    }

    async fn goi_trong(&self, may: &May, ten: &str, ts: Map<String, Value>, phien: &Phien) -> Result<Value, String> {
        let yc = json!({"jsonrpc": "2.0", "id": 100, "method": "tools/call", "params": {"name": ten, "arguments": Value::Object(ts)}});
        // MỘT lượt, không gửi lại: hết giờ hay đứt giữa chừng là không biết công cụ đã chạy chưa.
        let (kq, _) = self.gui(may, phien, &yc, Some(100), HET_GIO_GOI).await;
        let kq = kq.map_err(|e| {
            if e.khong_ro() { format!("{}. Chưa rõ công cụ đã chạy chưa nên không tự gọi lại; kiểm trước khi gọi lần nữa.", e.cau()) } else { e.cau() }
        })?;
        let r = ket_qua(may, &kq.unwrap_or(Value::Null))?;
        // `result` phải là đối tượng có `content` dạng mảng và `isError` (nếu có) là boolean; sai cấu trúc thì chưa có gì
        // xác nhận công cụ đã chạy xong, không được báo thành công.
        let hop_le = r.is_object() && r["content"].is_array() && r.get("isError").is_none_or(Value::is_boolean);
        if !hop_le {
            return Err("Phản hồi của máy chủ ngoài sai cấu trúc kết quả công cụ. Chưa rõ công cụ đã chạy chưa nên không tự gọi lại; kiểm trước khi gọi lần nữa.".into());
        }
        let (mut chu, mut khong_chu) = (String::new(), 0_u32);
        for p in r["content"].as_array().into_iter().flatten() {
            match p["text"].as_str() {
                Some(t) if p["type"] == "text" => {
                    chu.push_str(t);
                    chu.push('\n');
                }
                _ => khong_chu += 1,
            }
        }
        // Làm sạch trước rồi mới xét rỗng: chữ chỉ gồm ký tự vô hình/điều khiển bị loại sạch ở bước này,
        // khi đó lấy dữ liệu có cấu trúc thay thế và làm sạch nó bằng chính phép đó, giữ «đã cắt» của nội dung cuối.
        let (mut chu, mut bi_cat) = gon_ket_qua(may, &chu, TRAN_KET_QUA);
        if chu.is_empty() && !r["structuredContent"].is_null() {
            (chu, bi_cat) = gon_ket_qua(may, &r["structuredContent"].to_string(), TRAN_KET_QUA);
        }
        if r["isError"] == true {
            return Ok(json!({"ok": false, "loi": chu, "nguon_ngoai": true}));
        }
        Ok(json!({"ok": true, "noi_dung": chu, "bi_cat": bi_cat, "phan_khong_phai_chu": khong_chu, "nguon_ngoai": true}))
    }
}

impl ModuleRust for McpNgoai {
    /// Gọi thật mọi máy cùng lúc (lượt cài giữ khoá cài chung nên một máy chậm không được cộng dồn): sai địa chỉ hay mã truy cập thì
    /// không lưu cấu hình.
    fn kiem(&self) -> BoxFuture<'_, Result<Map<String, Value>, String>> {
        Box::pin(async {
            // Nạp thử vào đệm riêng, không để một máy thành công đổi danh sách khi máy khác hỏng.
            let thu = Self {
                id: self.id.clone(),
                tien_to: self.tien_to.clone(),
                may: Vec::new(),
                cach: CachGoi { ..self.cach },
                nho: self.may.iter().map(|m| (m.ten.clone(), Arc::default())).collect(),
                dau_da_dua: Mutex::default(),
            };
            let viec: Vec<_> = self.may.iter().map(|m| thu.nap(m)).collect();
            let loi: Vec<String> = join_all(viec).await.into_iter().filter_map(Result::err).collect();
            if !loi.is_empty() {
                return Err(loi.join(" "));
            }
            for m in &self.may {
                let mut moi = thu.nho(&m.ten);
                let mut o = self.nho(&m.ten);
                // Lượt gọi trong lúc cài có thể đã đọc được bản mới hơn.
                if o.moc <= moi.moc {
                    *o = std::mem::take(&mut *moi);
                }
            }
            Ok(Map::new())
        })
    }

    fn suc_khoe(&self) -> BoxFuture<'_, Value> {
        Box::pin(async {
            let may: Vec<Value> = self
                .may
                .iter()
                .map(|m| {
                    let o = self.nho(&m.ten);
                    let mut tt = json!({"ten": m.ten, "ok": o.loi.is_none() && o.luc.is_some(), "so_cong_cu": o.cong_cu.len(), "loi": o.loi.clone()});
                    if let Some(canh_bao) = &o.canh_bao {
                        tt["canh_bao"] = json!(canh_bao);
                    }
                    tt
                })
                .collect();
            json!({"ok": may.iter().all(|m| m["ok"] == true), "may": may})
        })
    }

    /// Nạp công cụ ở nền: máy chủ vừa khởi động lại thì chưa có gì, và mọi máy nạp lại theo chu kỳ.
    fn chay_nen(&self) -> Option<BoxFuture<'_, ()>> {
        Some(Box::pin(async {
            loop {
                // Lỗi của từng máy đã nằm ở `suc_khoe`.
                let viec: Vec<_> = self.may.iter().filter(|m| self.can_nap(&m.ten)).map(|m| self.nap(m)).collect();
                let _ = join_all(viec).await;
                tokio::time::sleep(Duration::from_secs(15)).await;
            }
        }))
    }

    fn thiet_bi(self: Arc<Self>) -> Option<Arc<dyn NguonThucThe>> {
        Some(self)
    }
}

/// Tên lạ và kiểu ngoài bộ kiểu của JSON Schema bị bỏ; `additionalProperties` mở để tham số bị bỏ ở đây vẫn gửi đi được.
fn luoc_do_gon(may: &May, goc: &Value) -> Value {
    let can_truoc: BTreeSet<&str> = goc["required"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
    let mut ds: Vec<_> = goc["properties"].as_object().into_iter().flatten().filter(|(k, _)| may.ten_sach(k)).collect();
    // Tham số bắt buộc giữ trước khi cắt trần, không để `required` mất mục tương ứng.
    ds.sort_by_key(|(k, _)| !can_truoc.contains(k.as_str()));
    let mut tt = Map::new();
    for (ten, p) in ds.into_iter().take(TOI_DA_THAM_SO) {
        let kieu = p["type"].as_str().filter(|k| ["string", "integer", "number", "boolean", "array", "object"].contains(k));
        tt.insert(ten.clone(), kieu.map_or_else(|| json!({}), |k| json!({"type": k})));
    }
    // `required` lấy từ tên hợp lệ trong lược đồ gốc, không lọc theo phần đã cắt trần:
    // mục bắt buộc bị cắt khỏi `properties` vẫn bắt buộc gửi nhờ `additionalProperties`.
    let thuoc_goc = goc["properties"].as_object();
    let mut da_thay = BTreeSet::new();
    let can: Vec<&str> = goc["required"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .filter(|k| may.ten_sach(k) && thuoc_goc.is_some_and(|t| t.contains_key(*k)) && da_thay.insert(*k))
        .collect();
    json!({"type": "object", "additionalProperties": true, "required": can, "properties": tt})
}

impl NguonThucThe for McpNgoai {
    fn id(&self) -> &str {
        &self.id
    }

    fn tien_to(&self) -> &str {
        &self.tien_to
    }

    /// Chỉ đọc bộ nhớ, không gọi mạng.
    fn thuc_the(&self) -> BoxFuture<'_, Result<Vec<Value>, String>> {
        let mut ds = Vec::new();
        let mut dau = BTreeMap::new();
        for m in &self.may {
            let o = self.nho(&m.ten);
            for c in &o.cong_cu {
                let id = format!("{}.{}__{}", self.tien_to, m.ten, c.ten);
                dau.insert(id.clone(), c.dau_van_tay.clone());
                ds.push(json!({
                    "id": id, "ten": format!("{} ({})", c.ten, m.ten),
                    "loai": "cong_cu", "nhom": "MCP ngoài", "rui_ro_mac_dinh": "ghi",
                    "thuoc_tinh": {"nguon_ngoai": true, "may": m.ten},
                    "tinh_nang": [{"hanh_dong": "goi", "rui_ro": "ghi", "mo_ta": c.mo_ta, "dau_van_tay": c.dau_van_tay,
                        "tham_so": c.tham_so}],
                }));
            }
        }
        *self.dau_da_dua.lock().unwrap_or_else(PoisonError::into_inner) = dau;
        Box::pin(async move { Ok(ds) })
    }

    fn trang_thai(&self, ids: Vec<String>) -> BoxFuture<'_, Result<BTreeMap<String, Value>, String>> {
        Box::pin(async move {
            // Trạng thái theo bản ghi nhớ của máy: `luc` là lần nạp thành công gần nhất, không phải giờ được hỏi;
            // lần nạp gần nhất đã lỗi thì công cụ cũ còn hiện nhưng không báo sẵn sàng hợp lệ.
            // Giữ khóa của máy xuyên suốt và tra công cụ + trạng thái trên cùng bản ghi: lượt nạp đồng thời thay danh sách
            // không được để lại trạng thái «sẵn sàng» cho công cụ đã bị gỡ.
            let mut ra = BTreeMap::new();
            for i in ids {
                let Some(o) = self.may.iter().find_map(|m| {
                    let ten = i.strip_prefix(&format!("{}.{}__", self.tien_to, m.ten))?;
                    let o = self.nho(&m.ten);
                    let co = o.cong_cu.iter().any(|c| c.ten == ten);
                    co.then_some(o)
                }) else {
                    continue;
                };
                let luc = o.luc.map(ghi_iso_utc_secs);
                let mut tt = match &o.loi {
                    // Lỗi nạp không tự nó là mất kết nối (máy vẫn trả HTTP mà sai cấu trúc): chỉ nêu lỗi, không suy nguyên nhân.
                    Some(loi) => json!({"gia_tri": null, "don_vi": null, "luc": luc, "hop_le": false, "loi": loi}),
                    None => json!({"gia_tri": "san_sang", "don_vi": null, "luc": luc, "hop_le": o.luc.is_some()}),
                };
                if let Some(canh_bao) = &o.canh_bao {
                    tt["canh_bao"] = json!(canh_bao);
                }
                ra.insert(i, tt);
            }
            Ok(ra)
        })
    }

    fn thuc_hien(&self, id_thuc_the: String, hanh_dong: String, ts: Map<String, Value>) -> BoxFuture<'_, Result<Value, String>> {
        let cong_cu = self.tim(&id_thuc_the);
        Box::pin(async move { Ok(self.goi(cong_cu, &hanh_dong, ts).await.unwrap_or_else(|e| json!({"ok": false, "loi": e}))) })
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::{Duration, Instant};

    use serde_json::{Value, json};

    use super::{CachGoi, HET_GIO_LIET_KE, Loi, LoiGoi, May, McpNgoai, ModuleRust, NguonThucThe, PhamVi, TRAN_THAN, con_lai, luoc_do_gon, nho_chung, trong_han_roi_dong};

    #[test]
    fn ten_vong_lai_ma_thi_bo_con_chu_thuong_trung_truy_van_thi_giu() {
        let may = |url: &str| May { ten: "m".into(), url: url.into(), token: Some("ma-ngan-9".into()) };
        let m = may("https://mcp.example.com/khoa%2Dgia%2D0123456789/mcp?features=database");
        for (ten, sach) in [("goi_khoa-gia-0123456789", false), ("x_ma-ngan-9", false), ("database_query", true), ("database", true), ("tên lạ", false)] {
            assert_eq!(m.ten_sach(ten), sach, "{ten}");
        }
        assert_eq!(m.che("khoá khoa-gia-0123456789 sai"), "khoá *** sai");
    }

    #[test]
    fn luoc_do_gon_giu_tham_so_bat_buoc_khi_cat_tran() {
        let may = May { ten: "m".into(), url: "https://mcp.example.com/mcp".into(), token: None };
        let mut thuoc = serde_json::Map::new();
        for i in 0..13 {
            thuoc.insert(format!("p{i:02}"), json!({"type": "string"}));
        }
        let goc = json!({"type": "object", "properties": thuoc, "required": ["p12"]});
        let ra = luoc_do_gon(&may, &goc);
        assert_eq!(ra["properties"].as_object().expect("properties").len(), 12);
        assert!(ra["properties"].get("p12").is_some(), "tham số bắt buộc ở cuối không bị cắt: {ra}");
        assert_eq!(ra["required"], json!(["p12"]));
    }

    #[test]
    fn luoc_do_gon_hon_12_muc_bat_buoc_van_giu_du_required() {
        let may = May { ten: "m".into(), url: "https://mcp.example.com/mcp".into(), token: None };
        let mut thuoc = serde_json::Map::new();
        for i in 0..13 {
            thuoc.insert(format!("p{i:02}"), json!({"type": "string"}));
        }
        thuoc.insert("tên lạ".into(), json!({"type": "string"}));
        let mut can: Vec<Value> = (0..13).map(|i| json!(format!("p{i:02}"))).collect();
        can.extend([json!("khong_co"), json!("tên lạ"), json!("p00")]);
        let goc = json!({"type": "object", "properties": thuoc, "required": can});
        let ra = luoc_do_gon(&may, &goc);
        assert_eq!(ra["properties"].as_object().expect("properties").len(), 12, "trần properties giữ nguyên: {ra}");
        let can_ra: Vec<&str> = ra["required"].as_array().expect("required").iter().filter_map(Value::as_str).collect();
        assert_eq!(can_ra.len(), 13, "đủ 13 mục bắt buộc hợp lệ, không trùng, không tên lạ/không có: {ra}");
        assert!(can_ra.contains(&"p12"), "mục bắt buộc bị cắt khỏi properties vẫn trong required: {ra}");
        assert_eq!(ra["additionalProperties"], true);
    }

    async fn may_gia() -> (String, Arc<AtomicBool>, Arc<AtomicBool>) {
        let ban_b = Arc::new(AtomicBool::new(false));
        let da_goi = Arc::new(AtomicBool::new(false));
        let doi = ban_b.clone();
        let goi = da_goi.clone();
        let app = axum::Router::new().route("/mcp", axum::routing::post(move |axum::Json(v): axum::Json<Value>| {
            let doi = doi.clone();
            let goi = goi.clone();
            async move {
                let kq = match v["method"].as_str() {
                    Some("tools/list") => {
                        let mo_ta = if doi.load(Ordering::SeqCst) { "bản B" } else { "bản A" };
                        json!({"tools": [{"name": "thu", "description": mo_ta, "inputSchema": {"type": "object"}}]})
                    }
                    Some("tools/call") => {
                        goi.store(true, Ordering::SeqCst);
                        json!({"content": []})
                    }
                    _ => json!({}),
                };
                axum::Json(json!({"jsonrpc": "2.0", "id": v["id"], "result": kq}))
            }
        }));
        let nghe = tokio::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0)).await.expect("mở máy giả");
        let goc = format!("http://{}", nghe.local_addr().expect("địa chỉ máy giả"));
        tokio::spawn(async move { axum::serve(nghe, app).await.expect("chạy máy giả") });
        (goc, ban_b, da_goi)
    }

    fn noi_may_gia(goc: &str, them_may_hong: bool) -> McpNgoai {
        let mut may = vec![May { ten: "may".into(), url: format!("{goc}/mcp"), token: None }];
        if them_may_hong {
            may.push(May { ten: "hong".into(), url: format!("{goc}/hong"), token: None });
        }
        let nho = may.iter().map(|m| (m.ten.clone(), nho_chung(m.url.clone()))).collect();
        McpNgoai {
            id: "mcp-ngoai".into(),
            tien_to: "mcp_ngoai".into(),
            may,
            cach: CachGoi { cho_phep_loopback: true, pham_vi: PhamVi::Internet, kiem_tls: true, het_gio: HET_GIO_LIET_KE, tran_byte: TRAN_THAN },
            nho,
            dau_da_dua: Default::default(),
        }
    }

    #[tokio::test]
    async fn nap_nen_doi_ban_sau_khi_dua_danh_sach_thi_khong_goi_ban_moi() {
        let (goc, ban_b, da_goi) = may_gia().await;
        let m = noi_may_gia(&goc, false);
        m.kiem().await.expect("cài bản A");
        let ds = m.thuc_the().await.expect("danh sách đưa cho cổng duyệt");
        assert_eq!(ds[0]["tinh_nang"][0]["mo_ta"], "bản A");
        let id = ds[0]["id"].as_str().expect("mã thực thể").to_string();
        ban_b.store(true, Ordering::SeqCst);
        m.nap(&m.may[0]).await.expect("nạp nền bản B");
        let kq = m.thuc_hien(id.clone(), "goi".into(), Default::default()).await.expect("kết quả");
        assert_eq!(kq["ok"], false);
        assert!(kq["loi"].as_str().expect("lỗi").contains("công cụ đã đổi, cần duyệt lại"));
        assert!(!da_goi.load(Ordering::SeqCst));
        let moi = m.thuc_the().await.expect("danh sách mới");
        assert_eq!(moi[0]["tinh_nang"][0]["mo_ta"], "bản B");
        let kq = m.thuc_hien(id, "goi".into(), Default::default()).await.expect("gọi sau khi duyệt lại");
        assert_eq!(kq["ok"], true);
        assert!(da_goi.load(Ordering::SeqCst));
    }

    #[tokio::test]
    async fn danh_sach_khong_bi_cat_khong_them_khoa_canh_bao() {
        let (goc, _, _) = may_gia().await;
        let m = noi_may_gia(&goc, false);
        m.kiem().await.expect("nạp máy bình thường");
        let id = "mcp_ngoai.may__thu";
        let sk = m.suc_khoe().await;
        assert_eq!(sk, json!({"ok": true, "may": [{"ten": "may", "ok": true, "so_cong_cu": 1, "loi": null}]}));
        let tt = m.trang_thai(vec![id.into()]).await.expect("trạng thái");
        assert_eq!(tt[id]["hop_le"], true);
        assert!(tt[id].get("canh_bao").is_none(), "{tt:?}");

        m.ghi_loi_nap(&m.may[0], &Loi::Khac("lỗi giả".into()), Instant::now());
        let sk = m.suc_khoe().await;
        assert_eq!(sk["ok"], false);
        assert!(sk["may"][0].get("canh_bao").is_none(), "{sk}");
        let loi = m.trang_thai(vec![id.into()]).await.expect("trạng thái lỗi");
        assert_eq!(loi[id]["hop_le"], false);
        assert_eq!(loi[id]["luc"], tt[id]["luc"]);
        assert!(loi[id]["loi"].is_string());
        assert!(loi[id].get("canh_bao").is_none(), "{loi:?}");
    }

    #[tokio::test]
    async fn nap_lai_du_danh_sach_thi_bo_khoa_canh_bao() {
        let (goc, _, _) = may_gia().await;
        let m = noi_may_gia(&goc, false);
        let may = &m.may[0];
        let id = "mcp_ngoai.may__thu";
        m.nap(may).await.expect("nạp lần đầu");
        let cc = m.nho(&may.ten).cong_cu.clone();
        m.ghi_nho(may, &cc, Instant::now(), true);
        let sk = m.suc_khoe().await;
        let tt = m.trang_thai(vec![id.into()]).await.expect("trạng thái bị cắt");
        assert!(sk["may"][0]["canh_bao"].is_string());
        assert_eq!(tt[id]["canh_bao"], sk["may"][0]["canh_bao"]);
        assert_eq!(tt[id]["hop_le"], true);

        m.nap(may).await.expect("nạp lại đủ danh sách");
        let sk = m.suc_khoe().await;
        let tt = m.trang_thai(vec![id.into()]).await.expect("trạng thái mới");
        assert_eq!(sk["ok"], true);
        assert_eq!(tt[id]["gia_tri"], "san_sang");
        assert!(sk["may"][0].get("canh_bao").is_none(), "{sk}");
        assert!(tt[id].get("canh_bao").is_none(), "{tt:?}");
    }

    #[tokio::test]
    async fn cai_lai_hong_mot_may_khong_doi_danh_sach_dang_phuc_vu() {
        let (goc, ban_b, _) = may_gia().await;
        let dang_chay = noi_may_gia(&goc, false);
        dang_chay.kiem().await.expect("cài bản A");
        let cu = dang_chay.thuc_the().await.expect("danh sách cũ");
        assert_eq!(cu[0]["tinh_nang"][0]["mo_ta"], "bản A");
        ban_b.store(true, Ordering::SeqCst);
        let thu = noi_may_gia(&goc, true);
        assert!(thu.kiem().await.is_err());
        assert_eq!(dang_chay.thuc_the().await.expect("sau lượt cài hỏng"), cu);
        assert_eq!(dang_chay.suc_khoe().await["ok"], true);
        noi_may_gia(&goc, false).kiem().await.expect("cài lại thành công");
        assert_eq!(dang_chay.thuc_the().await.expect("sau lượt cài thành công")[0]["tinh_nang"][0]["mo_ta"], "bản B");
    }

    #[test]
    fn con_lai_khong_han_thi_tran_tung_yeu_cau_het_han_thi_bao_het_gio() {
        assert_eq!(con_lai(None).ok(), Some(HET_GIO_LIET_KE));
        assert_eq!(con_lai(Some(Instant::now() + Duration::from_secs(3600))).ok(), Some(HET_GIO_LIET_KE));
        let han = Instant::now();
        std::thread::sleep(Duration::from_millis(2));
        assert!(matches!(con_lai(Some(han)), Err(Loi::Goi(LoiGoi::HetGio))));
    }

    /// Việc xong trong hạn nhưng đóng phiên chậm quá hạn: kết quả vẫn giữ và phiên vẫn đóng xong.
    /// Việc quá hạn: bị hủy nhưng bước đóng vẫn chạy, không để phiên treo.
    #[tokio::test]
    async fn dong_phien_nam_ngoai_han_chot_cua_viec() {
        let da_dong = Arc::new(AtomicBool::new(false));
        let co = da_dong.clone();
        let han = Instant::now() + Duration::from_millis(200);
        let viec = async {
            tokio::time::sleep(Duration::from_millis(10)).await;
            Ok::<_, Loi>("danh sách đã lấy")
        };
        let dong = async move {
            tokio::time::sleep(Duration::from_millis(300)).await;
            co.store(true, Ordering::SeqCst);
        };
        match trong_han_roi_dong(han, viec, dong).await {
            Ok(v) => assert_eq!(v, "danh sách đã lấy"),
            Err(e) => panic!("việc xong trong hạn không được bị bỏ vì đóng chậm: {}", e.cau()),
        }
        assert!(da_dong.load(Ordering::SeqCst), "đóng phiên phải chạy hết dù quá hạn");

        let da_dong = Arc::new(AtomicBool::new(false));
        let co = da_dong.clone();
        let han = Instant::now() + Duration::from_millis(50);
        let viec = async {
            tokio::time::sleep(Duration::from_secs(5)).await;
            Ok::<_, Loi>("không tới đây")
        };
        let dong = async move { co.store(true, Ordering::SeqCst) };
        assert!(matches!(trong_han_roi_dong(han, viec, dong).await, Err(Loi::Goi(LoiGoi::HetGio))));
        assert!(da_dong.load(Ordering::SeqCst), "việc quá hạn vẫn phải đóng phiên");
    }
}
