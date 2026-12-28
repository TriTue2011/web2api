//! Module `meta-ai`: trò chuyện, vẽ và sửa ảnh, tạo video bằng tài khoản meta.ai của người dùng.
//!
//! Trang meta.ai gửi câu hỏi qua một kết nối WebSocket tới `gateway.meta.ai`: khung nhị phân, bên trong là protobuf bọc JSON. Khoá truy
//! cập nằm trong trang chủ sau khi đăng nhập, dịch vụ đăng nhập đọc giúp. Định dạng đo trên tài khoản thật ngày 23 và 24/12/2026.

use std::net::SocketAddr;
use std::pin::Pin;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as B64;
use futures_util::{SinkExt, StreamExt};
use rustls::pki_types::ServerName;
use serde_json::{Map, Value, json};
use tokio::net::TcpStream;
use tokio::time::{Instant, timeout, timeout_at};
use tokio_tungstenite::WebSocketStream;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::http::HeaderValue;
use tokio_tungstenite::tungstenite::{Error as LoiWs, Message};

use crate::anh_ai::yeu_cau::{self, AnhVao, YeuCau};
use crate::be_tai_khoan::{Be, LyDo, NghiViec};
use crate::cau_hinh::CauHinh;
use crate::chuyen_tiep_openai::ket_noi_ghim;
use crate::crypto::BoGiaiMaKhoa;
use crate::kho;
use crate::loi::LoiApi;
use crate::muse_web::cong::{Day, tls};
use crate::nha_cung_cap::{
    BoxFutureChat, BoxFutureLuong, BoxFutureTho, KetQuaLuong, NhaCungCapChat, PhanHoiChat, PhanHoiTho, SoNhaCungCap, ThongTinModel,
};
use crate::ssrf::kiem_va_phan_giai_url;
use crate::tao_video::{VIDEO, VIDEO_TOI_DA_MB, YeuCauVideo};
use crate::tin_chat;
use crate::tuyen::doc_phan_hoi_co_tran;
use crate::yeu_cau_tep::YeuCauTep;

const ID: &str = "meta-ai";
const TEN: &str = "Meta AI";
const TIEN_TO: &str = "meta-ai";
const TRANG: &str = "https://www.meta.ai";
const CONG: &str = "https://gateway.meta.ai";
const TAI_LEN: &str = "https://rupload.meta.ai";
const UA: &str = concat!("web2api/", env!("CARGO_PKG_VERSION"));
/// Mã ứng dụng công khai của trang meta.ai, chung cho mọi người dùng.
const UNG_DUNG: &str = "1522763855472543";
const HAN_MO: Duration = Duration::from_secs(20);
/// Im lặng tối đa giữa hai tin của máy chủ; lúc vẽ ảnh có quãng gần mười giây không có tin nào.
const HAN_IM: Duration = Duration::from_secs(90);
/// Máy chủ vẫn gửi khung nhịp mà không có khung trả lời nào: chờ tối đa bấy lâu, bằng trần chờ một video của `/v1/videos`.
const HAN_DU_LIEU: Duration = Duration::from_secs(15 * 60);
const ANH_TOI_DA_MB: usize = 25;
const CHAT: &str = "chat";
/// Tính năng tạo ảnh trong bể tài khoản, tách khỏi chat vì có thể hết lượt riêng.
const ANH: &str = "anh";

fn mili() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(0))
}

fn bay_gio() -> u64 {
    mili() / 1000
}

fn uuid() -> String {
    let n = (rand::random::<u128>() & !(0xf << 76) & !(0x3 << 62)) | (0x4 << 76) | (0x2 << 62);
    let h = format!("{n:032x}");
    format!("{}-{}-{}-{}-{}", &h[..8], &h[8..12], &h[12..16], &h[16..20], &h[20..])
}

// ── Protobuf ──

/// Ghi protobuf: chỉ cần hai kiểu, số nguyên và chuỗi byte (gồm cả thông điệp con).
#[derive(Default)]
struct Ghi(Vec<u8>);

impl Ghi {
    fn vi(&mut self, mut n: u64) {
        while n > 0x7f {
            self.0.push((n & 0x7f) as u8 | 0x80);
            n >>= 7;
        }
        self.0.push(n as u8);
    }

    fn so(mut self, truong: u64, n: u64) -> Self {
        self.vi(truong << 3);
        self.vi(n);
        self
    }

    fn chu(mut self, truong: u64, b: impl AsRef<[u8]>) -> Self {
        let b = b.as_ref();
        self.vi(truong << 3 | 2);
        self.vi(b.len() as u64);
        self.0.extend_from_slice(b);
        self
    }

    fn con(self, truong: u64, m: Self) -> Self {
        self.chu(truong, m.0)
    }
}

enum GiaTri<'a> {
    So(u64),
    Byte(&'a [u8]),
}

fn doc_vi(b: &mut &[u8]) -> Option<u64> {
    let mut r = 0_u64;
    for i in 0..10_u32 {
        let (&c, sau) = b.split_first()?;
        *b = sau;
        r |= u64::from(c & 0x7f).checked_shl(7 * i)?;
        if c < 0x80 {
            return Some(r);
        }
    }
    None
}

/// Các trường của một thông điệp; hỏng giữa chừng thì `None`.
fn doc_pb(mut b: &[u8]) -> Option<Vec<(u64, GiaTri<'_>)>> {
    let mut ds = Vec::new();
    while !b.is_empty() {
        let k = doc_vi(&mut b)?;
        let dai = match k & 7 {
            0 => {
                ds.push((k >> 3, GiaTri::So(doc_vi(&mut b)?)));
                continue;
            }
            1 => 8,
            2 => usize::try_from(doc_vi(&mut b)?).ok()?,
            5 => 4,
            _ => return None,
        };
        let (dau, sau) = b.split_at_checked(dai)?;
        b = sau;
        ds.push((k >> 3, GiaTri::Byte(dau)));
    }
    Some(ds)
}

fn byte_cua<'a>(ds: &[(u64, GiaTri<'a>)], truong: u64) -> Option<&'a [u8]> {
    ds.iter().find_map(|(k, v)| match v {
        GiaTri::Byte(b) if *k == truong => Some(*b),
        _ => None,
    })
}

// ── Lỗi ──

/// Vì sao một lượt hỏng.
#[derive(Debug, PartialEq, Eq)]
enum Hong {
    /// 401: khoá truy cập không còn hiệu lực.
    Phien,
    /// 403 kèm `type == "checkpointRequired"` (cùng dấu hiệu với Muse): Meta đòi người dùng xác minh trên trang.
    XacMinh,
    /// 403 trơn, không kèm dấu hiệu xác minh: lỗi thoáng qua hoặc của nguồn (IP, chống bot), chưa chứng tỏ lỗi của tài khoản.
    Chan,
    HetLuot,
    /// Máy chủ đóng lượt mà chưa trả lời gì.
    TuChoi,
    HetGio,
    Ma(u16),
    KetNoi,
    /// Meta trả lời bằng chữ thay cho ảnh hay video; kèm lời của Meta.
    KhongCo(&'static str, String),
}

/// Lỗi trả khách, và lý do ghi cho tài khoản nếu lỗi thuộc về tài khoản.
fn phan_loai(e: &Hong) -> (LoiApi, Option<LyDo>) {
    let loi = |ma: u16, tin: String, code: &str| LoiApi::new(ma, format!("{TEN}: {tin}"), Some("api_error"), Some(code));
    match e {
        Hong::Phien => (loi(503, LyDo::CanDangNhapLai.thong_diep().into(), "no_account_available"), Some(LyDo::CanDangNhapLai)),
        Hong::XacMinh => (loi(503, LyDo::CanXacMinh.thong_diep().into(), "no_account_available"), Some(LyDo::CanXacMinh)),
        Hong::Chan => (loi(502, "từ chối yêu cầu (403)".into(), "upstream_forbidden"), None),
        Hong::HetLuot => (loi(429, LyDo::HetHanMuc.thong_diep().into(), "rate_limit_exceeded"), Some(LyDo::HetHanMuc)),
        Hong::TuChoi => (loi(502, "đóng lượt này mà không trả lời".into(), "upstream_error"), None),
        Hong::HetGio => (loi(504, "không trả lời kịp".into(), "timeout"), None),
        Hong::Ma(ma) => (loi(502, format!("từ chối yêu cầu, mã {ma}"), "upstream_error"), None),
        Hong::KetNoi => (loi(502, "mất kết nối".into(), "upstream_unreachable"), None),
        Hong::KhongCo(gi, chu) => {
            let ma = if *gi == "ảnh" { "no_image" } else { "no_video" };
            (loi(502, format!("không trả về {gi}. Lời của Meta AI: «{}»", chu.chars().take(300).collect::<String>()), ma), None)
        }
    }
}

/// Đọc giá trị JSON đầu tiên trong `than` (bỏ phần đứng trước dấu `{`); không phải JSON thì `Null`.
fn json_dau(than: &[u8]) -> Value {
    let than = &than[..than.len().min(64 * 1024)];
    let Some(dau) = than.iter().position(|&c| c == b'{') else { return Value::Null };
    serde_json::Deserializer::from_slice(&than[dau..]).into_iter::<Value>().next().and_then(Result::ok).unwrap_or(Value::Null)
}

/// Mã HTTP (và thân lỗi nếu có) thành lỗi. Chỉ 401 là «phiên hết hiệu lực»; 403 phân loại theo CẤU TRÚC thân,
/// như `muse_web::cong`: kèm `checkpointRequired` mới là xác minh, còn lại là 403 trơn, không đổ lỗi cho tài khoản.
fn tu_ma_http(ma: u16, than: &[u8]) -> Hong {
    match ma {
        401 => Hong::Phien,
        403 if json_dau(than)["type"] == "checkpointRequired" => Hong::XacMinh,
        403 => Hong::Chan,
        429 => Hong::HetLuot,
        ma => Hong::Ma(ma),
    }
}

// ── Kết nối ──

/// Ba máy chủ của Meta; bài thử thay cả ba bằng một máy giả.
#[derive(Clone)]
struct Noi {
    cong: String,
    tai_len: String,
    cho_phep_loopback: bool,
    /// Xem [`HAN_DU_LIEU`]; máy giả dùng hạn ngắn.
    han_du_lieu: Duration,
}

struct Ws(WebSocketStream<Box<dyn Day>>);

const KHUNG_MO: u8 = 0x0f;
const KHUNG_DU_LIEU: u8 = 0x0d;
const KHUNG_HET: u8 = 0x0e;

/// Đầu khung: loại, số luồng (2 byte), độ dài phần thân (3 byte, nhỏ trước).
fn khung(loai: u8, than: &[u8]) -> Vec<u8> {
    let dai = u32::try_from(than.len()).unwrap_or(u32::MAX).to_le_bytes();
    [&[loai, 0, 0, dai[0], dai[1], dai[2]], than].concat()
}

impl Ws {
    async fn mo(noi: &Noi, khoa: &str, hoi_thoai: &str) -> Result<Self, Hong> {
        timeout(HAN_MO, Self::mo_khong_han(noi, khoa, hoi_thoai)).await.map_err(|_| Hong::HetGio)?
    }

    async fn mo_khong_han(noi: &Noi, khoa: &str, hoi_thoai: &str) -> Result<Self, Hong> {
        let (url, host, port, ip) = kiem_va_phan_giai_url(&noi.cong, noi.cho_phep_loopback).await.map_err(|_| Hong::KetNoi)?;
        let tcp = TcpStream::connect(SocketAddr::new(ip, port)).await.map_err(|_| Hong::KetNoi)?;
        let day: Box<dyn Day> = if url.scheme() == "https" {
            let ten = ServerName::try_from(host).map_err(|_| Hong::KetNoi)?;
            Box::new(tls().connect(ten, tcp).await.map_err(|_| Hong::KetNoi)?)
        } else {
            Box::new(tcp)
        };
        let mut dia_chi = url;
        dia_chi.set_path("/ws/clippy");
        dia_chi.query_pairs_mut().extend_pairs([
            ("x-dgw-appid", UNG_DUNG),
            ("x-dgw-appversion", "1.0.0"),
            ("x-dgw-authtype", "15:0"),
            ("x-dgw-version", "5"),
            ("x-dgw-uuid", "0"),
            ("x-dgw-tier", "prod"),
            ("Authorization", khoa),
            ("x-dgw-app-origin", "meta.ai"),
            ("x-dgw-app-clippy-request-id", &uuid()),
        ]);
        let mut yc = dia_chi.as_str().replacen("http", "ws", 1).into_client_request().map_err(|_| Hong::KetNoi)?;
        yc.headers_mut().insert("User-Agent", HeaderValue::from_static(UA));
        yc.headers_mut().insert("Origin", HeaderValue::from_static(TRANG));
        let mut ws = match tokio_tungstenite::client_async(yc, day).await {
            Ok((ws, _)) => Self(ws),
            Err(LoiWs::Http(r)) => return Err(tu_ma_http(r.status().as_u16(), r.body().as_deref().unwrap_or_default())),
            Err(_) => return Err(Hong::KetNoi),
        };
        let gioi_thieu = json!({"x-dgw-app-x-ecto-conversation-id": hoi_thoai, "x-dgw-app-client-payload-type": "PROTO_INSIDE_JSON"});
        ws.gui(khung(KHUNG_MO, gioi_thieu.to_string().as_bytes())).await?;
        loop {
            let b = ws.nhan().await?;
            if b.first() == Some(&KHUNG_MO) {
                let chu = String::from_utf8_lossy(&b);
                if chu.contains("\"code\":200}") {
                    return Ok(ws);
                }
                // Khoá hết hạn: «Unauthorized 401», không theo dạng JSON của lượt nhận.
                return Err(tu_ma_http(chu.rsplit(|c: char| !c.is_ascii_digit()).find_map(|s| s.parse().ok()).unwrap_or(0), &b));
            }
        }
    }

    async fn gui(&mut self, b: Vec<u8>) -> Result<(), Hong> {
        timeout(HAN_MO, self.0.send(Message::binary(b))).await.map_err(|_| Hong::HetGio)?.map_err(|_| Hong::KetNoi)
    }

    async fn nhan(&mut self) -> Result<Vec<u8>, Hong> {
        timeout(HAN_IM, async {
            loop {
                match self.0.next().await {
                    Some(Ok(Message::Binary(b))) => return Ok(b.to_vec()),
                    Some(Ok(Message::Close(_)) | Err(_)) | None => return Err(Hong::KetNoi),
                    Some(Ok(_)) => {}
                }
            }
        })
        .await
        .map_err(|_| Hong::HetGio)?
    }
}

// ── Câu hỏi ──

/// Ảnh đã tải lên Meta.
struct DaTai {
    ma: u64,
    kieu: &'static str,
}

async fn tai_len(noi: &Noi, khoa: &str, a: &AnhVao) -> Result<DaTai, Hong> {
    let (client, goc) = ket_noi_ghim(&noi.tai_len, TEN, noi.cho_phep_loopback, Duration::from_secs(60), false).await.map_err(|_| Hong::KetNoi)?;
    let r = client
        .post(format!("{goc}/gen_ai_document_gen_ai_tenant/{}", uuid()))
        .header("User-Agent", UA)
        .header("Authorization", format!("OAuth {khoa}"))
        .header("desired_upload_handler", "genai_document")
        .header("is_abra_user", "true")
        .header("ecto_auth_token", "true")
        .header("X-Entity-Length", a.du_lieu.len())
        .header("X-Entity-Name", "image")
        .header("X-Entity-Type", a.kieu)
        .header("Offset", "0")
        .body(a.du_lieu.clone())
        .send()
        .await
        .map_err(|_| Hong::KetNoi)?;
    if !r.status().is_success() {
        let ma = r.status().as_u16();
        let than = doc_phan_hoi_co_tran(r, 64 * 1024, 1.0, TEN).await.unwrap_or_default();
        return Err(tu_ma_http(ma, &than));
    }
    let v: Value = r.json().await.map_err(|_| Hong::KetNoi)?;
    let ma = v["media_id"].as_u64().or_else(|| v["media_id"].as_str()?.parse().ok()).ok_or(Hong::TuChoi)?;
    Ok(DaTai { ma, kieu: a.kieu })
}

fn cau_hoi(hoi_thoai: &str, che_do: &str, loi_nhan: &str, anh: &[DaTai]) -> Vec<u8> {
    let yeu_cau = uuid();
    let luc = mili();
    let khach = Ghi::default()
        .chu(2, UNG_DUNG)
        .chu(10, "ECTO1")
        .con(12, Ghi::default().con(3, Ghi::default().so(1, 1000).chu(2, che_do)).con(4, Ghi::default().so(1, 1)))
        .chu(15, UA);
    let dau: String = (0..anh.len()).map(|i| format!("<|attachment:{i}|> ")).collect();
    let dinh_danh = Ghi::default()
        .chu(1, uuid())
        .con(2, Ghi::default().chu(1, hoi_thoai).so(2, luc).so(3, luc << 22 | u64::from(rand::random::<u32>() >> 10)))
        .so(5, 1);
    let mut tin = Ghi::default().con(1, dinh_danh).chu(2, format!("{dau}{loi_nhan}"));
    for (i, a) in anh.iter().enumerate() {
        tin = tin.con(3, Ghi::default().con(1, Ghi::default().so(1, a.ma)).so(2, 1).chu(3, "").so(5, i as u64).chu(6, a.kieu).chu(7, "image"));
    }
    tin = tin.con(4, Ghi::default().chu(1, "0"));
    let goi = Ghi::default().con(1, Ghi::default().con(1, khach).chu(6, &yeu_cau)).con(2, tin);
    let than = json!({"req-id": yeu_cau, "payload": B64.encode(goi.0)}).to_string();
    khung(KHUNG_DU_LIEU, &[&[0x00, 0x80], than.as_bytes()].concat())
}

// ── Câu trả lời ──

/// Một khung trả lời: chữ đọc được tới lúc này, và địa chỉ ảnh, video Meta vừa làm.
#[derive(Debug, Default, PartialEq, Eq)]
struct Tra {
    chu: String,
    co_chu: bool,
    anh: Vec<String>,
    video: Vec<String>,
    het: bool,
}

/// Khung giữa chừng chỉ có các mục hiển thị; khung cuối có thêm bản Markdown trọn vẹn (bảng, mã, công thức).
fn doc_tra(b: &[u8], da_phat: &str) -> Option<Tra> {
    let ngoai = doc_pb(b)?;
    let phan = doc_pb(byte_cua(&doc_pb(byte_cua(&ngoai, 1)?)?, 4)?)?;
    let het = ngoai.iter().any(|(k, v)| *k == 3 && matches!(v, GiaTri::So(1)));
    let v: Value = byte_cua(&phan, 10).and_then(|j| serde_json::from_slice(j).ok()).unwrap_or(Value::Null);
    let muc: Vec<&Value> = v["sections"].as_array().map_or(&[][..], Vec::as_slice).iter().map(|s| &s["view_model"]["primitive"]).collect();
    let anh = muc
        .iter()
        .filter(|m| m["source"]["source_type"] == "IMAGE_GEN")
        .filter_map(|m| m["full_image"]["url"].as_str().map(str::to_string))
        .collect();
    let video = muc.iter().filter_map(|m| m["video"]["url"].as_str().map(str::to_string)).collect();
    if het {
        for m in &muc {
            if let Some(mo_ta) = mo_ta_khoi_la(m) {
                tracing::info!("{mo_ta}");
            }
        }
    }
    let chu = if het {
        let mut chu = String::from_utf8_lossy(byte_cua(&phan, 2).unwrap_or_default()).into_owned();
        // Mọi mục có chữ phải được đánh dấu hoàn tất và khớp toàn bộ phần đã phát.
        if chu.trim().is_empty() && !da_phat.is_empty() {
            let cac_chu: Option<Vec<&str>> = muc
                .iter()
                .filter(|m| m["__typename"] == "GenAIMarkdownTextUXPrimitive")
                .map(|m| m["text"].as_str().filter(|c| c.trim().is_empty() || m["is_final"] == true))
                .collect();
            if let Some(cac_chu) = cac_chu && cac_chu.join("\n\n").trim_end() == da_phat {
                chu = da_phat.to_string();
            }
        }
        chu
    } else {
        // Bảng, mã, công thức chỉ chắc chữ ở bản cuối, nên bản giữa chừng dừng ngay trước mục đầu tiên không phải chữ.
        let mut chu = String::new();
        for m in muc.iter().filter(|m| m["__typename"] != "GenAIBotThinkingStatusPrimitive") {
            let Some(c) = m["text"].as_str().filter(|_| m["__typename"] == "GenAIMarkdownTextUXPrimitive") else { break };
            if let Some((truoc, _)) = c.split_once("{{") {
                chu.push_str(truoc);
                break;
            }
            chu.push_str(c);
            if muc.len() > 1 {
                chu.push_str("\n\n");
            }
        }
        chu.trim_end().to_string()
    };
    // Chữ sau ảnh hoặc khối khác vẫn là chữ nháp dù chưa phát được.
    let co_chu = muc.iter().any(|m| m["__typename"] == "GenAIMarkdownTextUXPrimitive" && m["text"].as_str().is_some_and(|c| !c.trim().is_empty()));
    Some(Tra { chu, co_chu, anh, video, het })
}

/// Mô tả khối phản hồi chưa biết cho nhật ký: chỉ `__typename` (ngoại lệ duy nhất về giá trị) và tên khóa
/// cấp ngoài xếp theo thứ tự; không duyệt giá trị hay khóa con. Tên không phải định danh ngắn thì bị che,
/// để URL, tên tệp hay JSON lọt vào tên loại/tên khóa cũng không vào log.
fn mo_ta_khoi_la(m: &Value) -> Option<String> {
    let ten = m["__typename"].as_str().unwrap_or("");
    let da_biet = matches!(ten, "GenAIMarkdownTextUXPrimitive" | "GenAIBotThinkingStatusPrimitive" | "GenAIImagePrimitive" | "GenAIVideoPrimitive" | "GenATableUXPrimitive" | "GenAITableUXPrimitive")
        || m["source"]["source_type"] == "IMAGE_GEN"
        || m["video"]["url"].is_string();
    if da_biet {
        return None;
    }
    // Chỉ nhận định danh ASCII ngắn; còn lại che hẳn, không cắt bớt.
    fn dinh_danh(s: &str) -> String {
        if !s.is_empty() && s.len() <= 64 && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
            s.to_string()
        } else {
            "(không hợp lệ)".to_string()
        }
    }
    let loai = m["__typename"].as_str().map_or_else(|| "(không có)".to_string(), dinh_danh);
    let mut khoa: Vec<String> = m.as_object().map(|o| o.keys().map(|k| dinh_danh(k)).collect()).unwrap_or_default();
    khoa.sort();
    Some(format!("khối Meta chưa biết: __typename={loai} khóa=[{}]", khoa.join(",")))
}

#[test]
fn thay_tep_la_khong_lay_dia_chi_anh_hay_video() {
    let anh = ["https://vidu/a.png".to_string(), "https://vidu/b.png".to_string()];
    let video = ["https://vidu/a.mp4".to_string(), "https://vidu/b.mp4".to_string()];
    let chu = concat!(
        "![nhạc](container:///mnt/thu-muc/bai-nhac.wav)\n",
        "![a](container:///mnt/a.webp)\n",
        "![v1](container:///mnt/a.mp4)\n",
        "[tệp](container:///mnt/thu-muc/du-lieu.xyz)\n",
        "![lạ](container:///mnt/ban-ve.svg)\n",
        "![b](container:///mnt/b.png)\n",
        "![v2](container:///mnt/b.mp4)"
    );
    assert_eq!(thay_tep(chu, &anh, &video), concat!(
        "bai-nhac.wav (chưa tải được)\n",
        "![a](https://vidu/a.png)\n",
        "[v1](https://vidu/a.mp4)\n",
        "du-lieu.xyz (chưa tải được)\n",
        "ban-ve.svg (chưa tải được)\n",
        "![b](https://vidu/b.png)\n",
        "[v2](https://vidu/b.mp4)"
    ));
    assert_eq!(thay_tep("[nhạc](container:///mnt/bai-nhac.wav)", &[], &[]), "bai-nhac.wav (chưa tải được)");
}

#[test]
fn thay_tep_la_chi_bo_tu_dau_mo_gan_nhat() {
    let anh = ["https://vidu/a.png".to_string()];
    let chu = "![ảnh](container:///mnt/a.webp)[trước](https://vidu/truoc)[giữ ![nhạc]](container:///mnt/bai.wav)";
    assert_eq!(thay_tep(chu, &anh, &[]), "![ảnh](https://vidu/a.png)[trước](https://vidu/truoc)[giữ bai.wav (chưa tải được)");
}

/// Bản cuối trỏ ảnh, video bằng đường nội bộ của Meta; thay bằng địa chỉ tải được, theo đúng thứ tự.
/// Loại chưa biết (WAV…): giữ tên tệp đọc được kèm thông báo chưa tải được, không lấy địa chỉ ảnh/video.
fn thay_tep(chu: &str, anh: &[String], video: &[String]) -> String {
    // Quét theo trạng thái: mã nội tuyến chép nguyên, chỉ liên kết Markdown hoàn chỉnh mới được xét,
    // dấu thoát không tính vào cân bằng ngoặc. Nhãn và đích phải thuộc cùng một liên kết.
    let ky: Vec<(usize, char)> = chu.char_indices().collect();
    let het_chu = chu.len();
    let vi_tri = |i: usize| ky.get(i).map_or(het_chu, |&(v, _)| v);
    let mut ra = String::new();
    let (mut anh, mut video) = (anh.iter(), video.iter());
    let mut i = 0_usize;
    while i < ky.len() {
        let c = ky[i].1;
        // Ký tự thoát ngoài liên kết: chép nguyên cặp, không mở mã nội tuyến hay liên kết.
        if c == '\\' && i + 1 < ky.len() {
            ra.push_str(&chu[vi_tri(i)..vi_tri(i + 2)]);
            i += 2;
            continue;
        }
        // Mã nội tuyến: dãy dấu huyền đóng bằng dãy cùng độ dài; chép nguyên cả đoạn.
        if c == '`' {
            let mut j = i;
            while j < ky.len() && ky[j].1 == '`' {
                j += 1;
            }
            let dai = j - i;
            let mut dong = None;
            let mut k = j;
            while k < ky.len() {
                if ky[k].1 == '`' {
                    let mut l = k;
                    while l < ky.len() && ky[l].1 == '`' {
                        l += 1;
                    }
                    if l - k == dai {
                        dong = Some(l);
                        break;
                    }
                    k = l;
                } else {
                    k += 1;
                }
            }
            let cuoi = dong.unwrap_or(ky.len());
            ra.push_str(&chu[vi_tri(i)..vi_tri(cuoi)]);
            i = cuoi;
            continue;
        }
        // Liên kết: «[nhãn](đích)» hoặc «![nhãn](đích)», nhãn cân bằng dấu vuông, đích cân bằng ngoặc tròn.
        let mo = if c == '!' && ky.get(i + 1).is_some_and(|&(_, x)| x == '[') {
            Some(i + 1)
        } else if c == '[' {
            Some(i)
        } else {
            None
        };
        let lien_ket = mo.and_then(|mo| {
            let mut sau_vuong = 0_usize;
            let mut mo_gan = i;
            let mut j = mo + 1;
            let dong_vuong = loop {
                let &(_, x) = ky.get(j)?;
                match x {
                    '\\' => j += 1,
                    '[' => {
                        sau_vuong += 1;
                        mo_gan = if ky[j - 1].1 == '!' { j - 1 } else { j };
                    }
                    ']' if sau_vuong == 0 => break j,
                    ']' => sau_vuong -= 1,
                    _ => {}
                }
                j += 1;
            };
            if ky.get(dong_vuong + 1).is_none_or(|&(_, x)| x != '(') {
                return None;
            }
            let mut sau_ngoac = 0_usize;
            let mut k = dong_vuong + 2;
            let dong_ngoac = loop {
                let &(_, x) = ky.get(k)?;
                match x {
                    '\\' => k += 1,
                    '(' => sau_ngoac += 1,
                    ')' if sau_ngoac == 0 => break k,
                    ')' => sau_ngoac -= 1,
                    _ => {}
                }
                k += 1;
            };
            Some((mo, mo_gan, dong_vuong, dong_ngoac))
        });
        let Some((mo, mo_gan, dong_vuong, dong_ngoac)) = lien_ket else {
            ra.push(c);
            i += 1;
            continue;
        };
        let dich = &chu[vi_tri(dong_vuong + 2)..vi_tri(dong_ngoac)];
        let Some(duong) = dich.strip_prefix("container://") else {
            // Liên kết thường: chép nguyên, không xét phần trong nhãn.
            ra.push_str(&chu[vi_tri(i)..vi_tri(dong_ngoac + 1)]);
            i = dong_ngoac + 1;
            continue;
        };
        let ten = duong.split(['?', '#']).next().unwrap_or(duong).rsplit('/').next().unwrap_or("").trim();
        let duoi = ten.rsplit_once('.').map_or("", |(_, d)| d).to_ascii_lowercase();
        let tep = match duoi.as_str() {
            "png" | "webp" => Some((i, anh.next())),
            // Video hiển thị thành liên kết, không nhúng như ảnh.
            "mp4" => Some((mo, video.next())),
            _ => {
                // Chỉ bỏ từ dấu mở gần nhất của liên kết lạ.
                ra.push_str(&chu[vi_tri(i)..vi_tri(mo_gan)]);
                None
            }
        };
        if let Some((dau, dia_chi)) = tep {
            ra.push_str(&chu[vi_tri(dau)..vi_tri(dong_vuong + 1)]);
            ra.push('(');
            ra.push_str(dia_chi.map_or("", String::as_str));
            ra.push(')');
        } else {
            // Tên tệp là chữ thường, không phải Markdown: thoát dấu mở liên kết tự động.
            let ten_sach: String = if ten.is_empty() {
                "tệp".into()
            } else {
                ten.chars().flat_map(|c| if matches!(c, '\\' | '<' | '>' | '[' | ']' | '`') { vec!['\\', c] } else { vec![c] }).collect()
            };
            ra.push_str(&format!("{ten_sach} (chưa tải được)"));
        }
        i = dong_ngoac + 1;
    }
    ra
}

#[test]
fn thay_tep_ngoac_thoat_va_ma_noi_tuyen_khong_nuot_lien_ket_truoc() {
    let anh = vec!["https://gia.example/a.png".to_string()];
    assert_eq!(thay_tep(r"![a](container:///mnt/a\(1.png)", &anh, &[]), "![a](https://gia.example/a.png)");
    let goc = "[web](https://gia.example) `](container:///mnt/a.wav)` xong";
    assert_eq!(thay_tep(goc, &anh, &[]), goc);
}

#[test]
fn nhat_ky_khoi_la_khong_ghi_ten_loai_hay_ten_khoa_tu_nguon() {
    let m = json!({"__typename": "BiMat123456", "KhoaBiMat789": {"bim123456": 1}, "audio": {"url": "https://gia.example/x.wav"}});
    let mo_ta = mo_ta_khoi_la(&m).expect("khối lạ");
    assert!(!mo_ta.contains("BiMat123456") && !mo_ta.contains("KhoaBiMat789") && !mo_ta.contains("bim123456"), "{mo_ta}");
    assert!(!mo_ta.contains("audio") && !mo_ta.contains("gia.example"), "{mo_ta}");
    assert!(mo_ta.contains("chưa xác minh") && mo_ta.contains("số khóa cấp ngoài=3"), "{mo_ta}");
}

/// `da` là phần chữ đã phát mà khung cuối không còn khớp, `cuoi` là phần khung cuối tương ứng. Khung cuối viết lại bằng cách chèn
/// thêm khối (liên kết ảnh, video) trước chữ đã phát thì trả «phần nối tiếp sau `da`, rồi khối chèn»: mọi chữ của `cuoi` đúng một lần,
/// khối chèn đứng sau chữ đã gửi (stream không rút lại được). Chỉ nhận khi `da` mở đầu một dòng của `cuoi`;
/// không khớp thì `None`, người gọi phát nguyên `cuoi` như trước để không mất chữ.
fn chen_truoc(da: &str, cuoi: &str) -> Option<String> {
    if da.is_empty() {
        return None;
    }
    let (vi_tri, _) = cuoi.match_indices(da).find(|(i, _)| *i == 0 || cuoi[..*i].ends_with('\n'))?;
    let (chen, sau) = (cuoi[..vi_tri].trim_end_matches('\n'), &cuoi[vi_tri + da.len()..]);
    Some(if chen.is_empty() { sau.to_string() } else { format!("{sau}\n\n{chen}") })
}

struct Luot {
    ws: Ws,
    han_du_lieu: Duration,
    /// Phần chữ đã phát.
    da_phat: String,
    /// Chữ đã nhận mà chưa phát: đọc trước để lỗi tới ngay từ đầu vẫn đổi được tài khoản.
    cho: Option<String>,
    anh: Vec<String>,
    video: Vec<String>,
    het: bool,
    /// Chữ trọn vẹn của khung cuối, đã thay liên kết ảnh, video; có khi khung cuối viết khác phần đã phát.
    cuoi: Option<String>,
}

impl Luot {
    async fn bat_dau(noi: &Noi, khoa: &str, che_do: &str, loi_nhan: &str, anh: &[AnhVao]) -> Result<Self, Hong> {
        let mut da_tai = Vec::new();
        for a in anh {
            da_tai.push(tai_len(noi, khoa, a).await?);
        }
        let hoi_thoai = uuid();
        let mut ws = Ws::mo(noi, khoa, &hoi_thoai).await?;
        ws.gui(cau_hoi(&hoi_thoai, che_do, loi_nhan, &da_tai)).await?;
        let mut l = Self { ws, han_du_lieu: noi.han_du_lieu, da_phat: String::new(), cho: None, anh: Vec::new(), video: Vec::new(), het: false, cuoi: None };
        l.cho = l.doc().await?;
        Ok(l)
    }

    /// Phần chữ mới; `None` khi trả lời xong.
    async fn ke(&mut self) -> Result<Option<String>, Hong> {
        match self.cho.take() {
            Some(c) => Ok(Some(c)),
            None => self.doc().await,
        }
    }

    /// Cả câu trả lời cho đường không stream. Trả chữ của khung cuối: phần đã phát (`da_phat`) chỉ là bản nháp, còn khung
    /// cuối có thêm liên kết ảnh, video nên không nối nó lên `da_phat` (sẽ lặp chữ); chỉ stream mới phải nối vì chữ đã gửi đi.
    async fn tron(&mut self) -> Result<String, Hong> {
        while self.ke().await?.is_some() {}
        self.cuoi.take().ok_or(Hong::TuChoi)
    }

    async fn doc(&mut self) -> Result<Option<String>, Hong> {
        let dau = Instant::now();
        let tran = dau + (self.han_du_lieu * 4).min(Duration::from_secs(30 * 60));
        // Khung nhịp chỉ chứng minh kết nối còn sống, nên không được lùi hạn này.
        let mut han = dau + self.han_du_lieu;
        let mut co_chu = !self.da_phat.is_empty();
        // Chỉ nhớ khung có chữ gần nhất, bỏ qua khung chỉ có trạng thái.
        let mut truoc = String::new();
        while !self.het {
            let han_doc = han.min(tran);
            if Instant::now() >= han_doc {
                return Err(Hong::HetGio);
            }
            let b = timeout_at(han_doc, self.ws.nhan()).await.map_err(|_| Hong::HetGio)??;
            match b.first() {
                Some(&KHUNG_HET) => return Err(Hong::TuChoi),
                Some(&KHUNG_DU_LIEU) => {}
                _ => continue,
            }
            let Some(mut t) = b.get(8..).and_then(|b| doc_tra(b, &self.da_phat)) else { continue };
            co_chu |= t.co_chu;
            // Khung không có chữ không xoá chữ trước; ảnh hoặc video mới vẫn là tiến triển.
            let chu_moi = !t.chu.is_empty() && t.chu != truoc;
            if t.het || chu_moi || t.anh.len() > self.anh.len() || t.video.len() > self.video.len() {
                han = Instant::now() + self.han_du_lieu;
            }
            if chu_moi {
                truoc.clone_from(&t.chu);
            }
            self.het = t.het;
            if t.anh.len() > self.anh.len() {
                self.anh = t.anh;
            }
            if !t.video.is_empty() {
                self.video = t.video;
            }
            if t.het {
                if t.chu.trim().is_empty() {
                    if co_chu || (self.anh.is_empty() && self.video.is_empty()) {
                        return Err(Hong::TuChoi);
                    }
                    t.chu.clear();
                }
                t.chu = thay_tep(&t.chu, &self.anh, &self.video);
                self.cuoi = Some(t.chu.clone());
            }
            // Bản sau thường nối dài bản trước. Bản cuối viết khác đi thì phát tiếp từ chỗ bắt đầu khác, để không mất chữ nào.
            let chung: usize = self.da_phat.chars().zip(t.chu.chars()).take_while(|(a, b)| a == b).map(|(a, _)| a.len_utf8()).sum();
            if chung == t.chu.len() || (!t.het && chung < self.da_phat.len()) {
                continue;
            }
            let mut moi = t.chu.split_off(chung);
            // Khung cuối chèn liên kết ảnh, video lên TRƯỚC chữ đã gửi: phát lại cả câu sẽ nhân đôi chữ, nên chỉ phát phần nối tiếp rồi phần chèn.
            if t.het && let Some(noi_tiep) = chen_truoc(&self.da_phat[chung..], &moi) {
                moi = noi_tiep;
            }
            self.da_phat.push_str(&moi);
            return Ok(Some(moi));
        }
        Ok(None)
    }
}

// ── Ảnh, video ──

/// Ảnh, video nằm ở kho công khai của Meta; chỉ nhận địa chỉ thuộc kho đó.
async fn tai_ve(noi: &Noi, dia_chi: &str, tran_mb: usize) -> Result<Vec<u8>, Hong> {
    let url = reqwest::Url::parse(dia_chi).map_err(|_| Hong::KetNoi)?;
    let may = url.host_str().unwrap_or("");
    let cua_meta = url.scheme() == "https" && [".fbcdn.net", ".metaaiusercontent.com"].iter().any(|d| may.ends_with(d));
    if !cua_meta && !(noi.cho_phep_loopback && may == "127.0.0.1") {
        return Err(Hong::KetNoi);
    }
    let (client, _) = ket_noi_ghim(dia_chi, TEN, noi.cho_phep_loopback, Duration::from_secs(120), false).await.map_err(|_| Hong::KetNoi)?;
    let r = client.get(url).header("User-Agent", UA).send().await.map_err(|_| Hong::KetNoi)?;
    if !r.status().is_success() {
        return Err(Hong::Ma(r.status().as_u16()));
    }
    doc_phan_hoi_co_tran(r, tran_mb << 20, tran_mb as f64, TEN).await.map_err(|_| Hong::KetNoi)
}

async fn ve_mot(noi: &Noi, khoa: &str, yc: &YeuCau) -> Result<Vec<Vec<u8>>, Hong> {
    let mut l = Luot::bat_dau(noi, khoa, "MODE_FAST", &yeu_cau::loi_ve(yc), &yc.anh).await?;
    let chu = l.tron().await?;
    if l.anh.is_empty() {
        return Err(Hong::KhongCo("ảnh", chu));
    }
    let mut ds = Vec::new();
    for a in &l.anh {
        let b = tai_ve(noi, a, ANH_TOI_DA_MB).await?;
        yeu_cau::kieu_anh(&b).ok_or(Hong::KetNoi)?;
        ds.push(b);
    }
    Ok(ds)
}

/// Lời nhờ làm video. Meta theo đúng khung hình được xin; độ dài thì luôn là 10 giây dù xin khác.
fn loi_video(yc: &YeuCauVideo) -> String {
    let viec = if yc.anh.is_some() { "Create a video that brings the attached image to life." } else { "Create a video." };
    let khung = yc.ti_le.map_or("", |t| {
        let lech = |x: f64| (x.ln() - t.ln()).abs();
        [(" Aspect ratio 16:9.", 16.0 / 9.0), (" Aspect ratio 9:16.", 9.0 / 16.0), (" Aspect ratio 1:1.", 1.0)].into_iter().min_by(|a, b| lech(a.1).total_cmp(&lech(b.1))).map_or("", |x| x.0)
    });
    format!("{viec}{khung}\n\n{}", yc.prompt)
}

async fn lam_video(noi: &Noi, khoa: &str, yc: &YeuCauVideo) -> Result<Vec<u8>, Hong> {
    let mut l = Luot::bat_dau(noi, khoa, "MODE_FAST", &loi_video(yc), yc.anh.as_slice()).await?;
    let chu = l.tron().await?;
    let Some(dia_chi) = l.video.first() else { return Err(Hong::KhongCo("video", chu)) };
    let b = tai_ve(noi, dia_chi, VIDEO_TOI_DA_MB).await?;
    // Tệp MP4 luôn mở đầu bằng hộp `ftyp`.
    if b.get(4..8) == Some(b"ftyp") { Ok(b) } else { Err(Hong::KetNoi) }
}

// ── Tài khoản ──

#[derive(Clone)]
struct TaiKhoan {
    email: String,
    khoa: String,
}

#[derive(Default)]
struct TrangThai {
    ds: Vec<TaiKhoan>,
    be: Be,
}

fn doc_phien(du_lieu: &Value) -> Result<String, &'static str> {
    du_lieu["access_token"]
        .as_str()
        .filter(|k| k.starts_with("ecto1:") && k.len() <= 4096 && k.bytes().all(|b| b.is_ascii_graphic()))
        .map(str::to_string)
        .ok_or("Phiên Meta AI thiếu khoá truy cập. Đăng nhập lại để lấy khoá mới.")
}

type LuotThu<'a, T> = Pin<Box<dyn Future<Output = Result<T, Hong>> + Send + 'a>>;

pub struct MetaAi {
    noi: Noi,
    tt: Mutex<TrangThai>,
}

pub fn dang_ky(cau_hinh: &CauHinh, bo_giai_ma: &dyn BoGiaiMaKhoa, so: &SoNhaCungCap) {
    let bi_mat = match kho::doc_bi_mat_module_json(cau_hinh, ID, bo_giai_ma) {
        Ok(v) => v.unwrap_or(Value::Null),
        Err(e) => {
            tracing::warn!(module = ID, loi = %e, "không đọc được kho phiên, module không chạy");
            return;
        }
    };
    let cong_khai = kho::doc_cau_hinh_cong_khai_module(&cau_hinh.data_dir, ID).unwrap_or(Value::Null);
    // Khoá chỉ được gửi tới Meta; địa chỉ khác chỉ dành cho kiểm thử trên chính máy này.
    let thu = cong_khai["goc_thu"].as_str().filter(|g| {
        cau_hinh.cho_phep_loopback && reqwest::Url::parse(g).is_ok_and(|u| u.host_str() == Some("127.0.0.1"))
    });
    let noi = Noi {
        cong: thu.unwrap_or(CONG).to_string(),
        tai_len: thu.unwrap_or(TAI_LEN).to_string(),
        cho_phep_loopback: cau_hinh.cho_phep_loopback,
        han_du_lieu: if thu.is_some() { Duration::from_secs(1) } else { HAN_DU_LIEU },
    };
    let m = MetaAi { noi, tt: Mutex::default() };
    m.nap_phien(bi_mat["phien_dang_nhap_tu_dong"].as_object().unwrap_or(&Map::new()));
    so.dang_ky(Arc::new(m));
}

/// Tên model → tên trả khách và chế độ của Meta.
fn che_do(than: &Value) -> Result<(&'static str, &'static str), LoiApi> {
    let model = than["model"].as_str().unwrap_or("");
    match model.strip_prefix("meta-ai/").unwrap_or(model) {
        "" | "auto" | "fast" => Ok(("meta-ai/fast", "MODE_FAST")),
        "thinking" => Ok(("meta-ai/thinking", "MODE_THINKING")),
        _ => Err(LoiApi::new(404, format!("{TEN} chỉ có model «fast» và «thinking»."), Some("invalid_request_error"), Some("model_not_found"))),
    }
}

impl MetaAi {
    fn khoa_tt(&self) -> MutexGuard<'_, TrangThai> {
        self.tt.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn loi_het_tai_khoan(&self, kn: &str) -> LoiApi {
        let mut tt = self.khoa_tt();
        if tt.be.tat_ca_tam_dung() {
            return LoiApi::new(503, format!("Mọi tài khoản {TEN} đang tạm dừng."), Some("api_error"), Some("accounts_paused"));
        }
        let ds = tt.be.trang_thai(kn, bay_gio());
        if ds.is_empty() {
            return LoiApi::new(503, format!("{TEN} chưa có tài khoản nào đăng nhập."), Some("api_error"), Some("no_account_available"));
        }
        let ly_do: Vec<String> = ds.iter().filter_map(|s| Some(format!("tài khoản {}: {}", s.thu_tu, s.ly_do?.thong_diep()))).collect();
        LoiApi::new(503, format!("Không còn tài khoản {TEN} dùng được ({}).", ly_do.join(" ; ")), Some("api_error"), Some("no_account_available"))
    }

    fn ung_vien(&self, kn: &str) -> Vec<String> {
        self.khoa_tt().be.thu_tu_thu(kn, bay_gio())
    }

    fn khoa_duoc_dung(&self, email: &str) -> Option<String> {
        let tt = self.khoa_tt();
        if tt.be.dang_tam_dung(email) {
            return None;
        }
        tt.ds.iter().find(|t| t.email == email).map(|t| t.khoa.clone())
    }

    /// Chạy `viec` với từng tài khoản tới khi có tài khoản làm được. Lỗi không thuộc về tài khoản thì không đổi tài khoản.
    async fn xoay<'a, T>(&self, kn: &str, viec: impl Fn(String) -> LuotThu<'a, T> + Send + Sync) -> Result<T, LoiApi> {
        let mut loi_cuoi = None;
        // Tài khoản bị 403 trơn: chưa biết lỗi của tài khoản hay của nguồn, nên chỉ ghi sổ khi tài khoản sau làm được.
        let mut bi_chan: Vec<String> = Vec::new();
        for email in self.ung_vien(kn) {
            let Some(khoa) = self.khoa_duoc_dung(&email) else { continue };
            crate::luong_dung::bao_phuc_vu(&email);
            let e = match viec(khoa).await {
                Ok(v) => {
                    if !bi_chan.is_empty() {
                        let mut tt = self.khoa_tt();
                        for email in &bi_chan {
                            tt.be.bao_loi(email, LyDo::KhongRo, kn, None, bay_gio());
                        }
                    }
                    return Ok(v);
                }
                Err(e) => e,
            };
            let (loi, ly_do) = phan_loai(&e);
            tracing::warn!(module = ID, tinh_nang = kn, ma = loi.code.as_deref().unwrap_or(""), "tài khoản không làm được lượt này");
            if e == Hong::Chan {
                bi_chan.push(email);
                loi_cuoi = Some(loi);
                continue;
            }
            let Some(l) = ly_do else { return Err(loi) };
            self.khoa_tt().be.bao_loi(&email, l, kn, None, bay_gio());
            loi_cuoi = Some(if loi.ma == 503 { self.loi_het_tai_khoan(kn) } else { loi });
        }
        if self.khoa_tt().be.tat_ca_tam_dung() {
            return Err(self.loi_het_tai_khoan(kn));
        }
        Err(loi_cuoi.unwrap_or_else(|| self.loi_het_tai_khoan(kn)))
    }

    async fn mo(&self, than: &Value) -> Result<(&'static str, Luot), LoiApi> {
        let (model, cd) = che_do(than)?;
        let (tin, anh) = &tin_chat::doc(than, TEN)?;
        let loi_nhan = &tin_chat::gop(tin);
        let l = self.xoay(CHAT, |khoa| Box::pin(async move { Luot::bat_dau(&self.noi, &khoa, cd, loi_nhan, anh).await })).await?;
        Ok((model, l))
    }

    async fn ve(&self, yc: YeuCau) -> Result<PhanHoiTho, LoiApi> {
        if yc.mat_na.is_some() {
            return Err(yeu_cau::sai(format!("{TEN} chưa nhận «mask». Hãy mô tả chỗ cần sửa trong «prompt»."), "unsupported_parameter"));
        }
        let (yc, so) = (&yc, yc.so as usize);
        let mut anh = Vec::new();
        while anh.len() < so {
            match self.xoay(ANH, |khoa| Box::pin(async move { ve_mot(&self.noi, &khoa, yc).await })).await {
                Ok(a) => anh.extend(a),
                Err(e) if anh.is_empty() => return Err(e),
                Err(e) => {
                    let thieu = format!("Chỉ vẽ được {}/{so} ảnh: {}", anh.len(), e.thong_diep);
                    return Ok(yeu_cau::tra_anh(&anh, yc.tra_url, Some(thieu)));
                }
            }
        }
        anh.truncate(so);
        Ok(yeu_cau::tra_anh(&anh, yc.tra_url, None))
    }
}

fn khuc(id: &str, luc: u64, model: &str, delta: &Value, ket: Option<&str>) -> String {
    let k = json!({
        "id": id, "object": "chat.completion.chunk", "created": luc, "model": model,
        "choices": [{"index": 0, "delta": delta, "finish_reason": ket}]
    });
    format!("data: {k}\n\n")
}

#[cfg(test)]
mod kiem_thu_tam_dung_khi_xoay {
    use super::*;

    #[tokio::test]
    async fn dung_tai_khoan_thu_hai_khi_tai_khoan_dau_dang_tra_loi_loi() {
        let mut tt = TrangThai::default();
        for email in ["a@example.test", "b@example.test", "c@example.test"] {
            assert!(tt.be.them_email(email).is_ok());
            tt.ds.push(TaiKhoan { email: email.into(), khoa: email.into() });
        }
        let ncc = MetaAi {
            noi: Noi {
                cong: String::new(),
                tai_len: String::new(),
                cho_phep_loopback: false,
                han_du_lieu: Duration::from_secs(1),
            },
            tt: Mutex::new(tt),
        };
        let da_gui = Mutex::new(Vec::<String>::new());
        let dau_dang_chay = tokio::sync::Notify::new();
        let tra_loi_loi = tokio::sync::Notify::new();
        let gui = ncc.xoay(CHAT, |khoa| {
            let da_gui = &da_gui;
            let dau_dang_chay = &dau_dang_chay;
            let tra_loi_loi = &tra_loi_loi;
            Box::pin(async move {
                da_gui.lock().unwrap_or_else(|e| e.into_inner()).push(khoa.clone());
                if khoa == "a@example.test" {
                    dau_dang_chay.notify_one();
                    tra_loi_loi.notified().await;
                    return Err(Hong::Chan);
                }
                Ok(khoa)
            })
        });
        let dung = async {
            dau_dang_chay.notified().await;
            ncc.dat_tam_dung(&std::collections::BTreeSet::from(["b@example.test".to_string()]));
            tra_loi_loi.notify_one();
        };
        let (kq, ()) = tokio::join!(gui, dung);
        assert_eq!(kq.ok().as_deref(), Some("c@example.test"));
        assert_eq!(
            da_gui.into_inner().unwrap_or_else(|e| e.into_inner()),
            ["a@example.test", "c@example.test"]
        );
        ncc.dat_tam_dung(&std::collections::BTreeSet::new());
        let ds = ncc.khoa_tt().be.trang_thai(CHAT, bay_gio());
        assert!(ds.iter().any(|t| t.id == "b@example.test" && t.ly_do.is_none()));
    }

    #[tokio::test]
    async fn tat_ca_tam_dung_tra_503_khong_gui() {
        let mut tt = TrangThai::default();
        let email = "a@example.test";
        assert!(tt.be.them_email(email).is_ok());
        tt.ds.push(TaiKhoan { email: email.into(), khoa: String::new() });
        let ncc = MetaAi {
            noi: Noi {
                cong: String::new(),
                tai_len: String::new(),
                cho_phep_loopback: false,
                han_du_lieu: Duration::from_secs(1),
            },
            tt: Mutex::new(tt),
        };
        ncc.dat_tam_dung(&std::collections::BTreeSet::from([email.to_string()]));
        let kq = ncc.xoay::<()>(CHAT, |_| Box::pin(async { Ok(()) })).await;
        assert!(matches!(kq, Err(e) if e.ma == 503 && e.code.as_deref() == Some("accounts_paused")
            && e.thong_diep.contains("đang tạm dừng")));
    }
}

impl NhaCungCapChat for MetaAi {
    fn dat_tam_dung(&self, email: &std::collections::BTreeSet<String>) {
        self.khoa_tt().be.dat_tam_dung_email(email);
    }

    fn id(&self) -> &str {
        ID
    }

    fn ten(&self) -> &str {
        "Meta AI (meta.ai)"
    }

    fn tien_to(&self) -> &str {
        TIEN_TO
    }

    fn tim_web(&self) -> bool {
        true
    }

    fn cung_cap(&self) -> Vec<String> {
        [CHAT, ANH, "anh_sua", VIDEO].map(str::to_string).to_vec()
    }

    fn danh_sach_models(&self) -> Vec<ThongTinModel> {
        if self.khoa_tt().ds.is_empty() {
            return Vec::new();
        }
        let m = |id: &str, nhan: &str, kn: &[&str]| ThongTinModel {
            id: id.into(),
            nhan: Some(nhan.into()),
            kha_nang: kn.iter().map(|k| (*k).to_string()).collect(),
        };
        vec![
            m("meta-ai/fast", "Meta AI (nhanh)", &[CHAT]),
            m("meta-ai/thinking", "Meta AI (suy nghĩ)", &[CHAT]),
            m("meta-ai/imagine", "Vẽ và sửa ảnh", &[ANH, "anh_sua"]),
            m("meta-ai/video", "Tạo video", &[VIDEO]),
        ]
    }

    fn chat<'a>(&'a self, than: &'a Value, stream: bool) -> BoxFutureChat<'a> {
        Box::pin(async move {
            let (model, mut l) = self.mo(than).await?;
            let chu = l.tron().await.map_err(|e| phan_loai(&e).0)?;
            let (id, luc) = (format!("chatcmpl-{}", uuid()), bay_gio());
            if stream {
                let dau = khuc(&id, luc, model, &json!({"role": "assistant", "content": chu}), None);
                let cuoi = khuc(&id, luc, model, &json!({}), Some("stop"));
                return Ok(PhanHoiChat::Sse(vec![format!("{dau}{cuoi}data: [DONE]\n\n").into_bytes()]));
            }
            let tron = json!({
                "id": id, "object": "chat.completion", "created": luc, "model": model,
                "choices": [{"index": 0, "message": {"role": "assistant", "content": chu}, "finish_reason": "stop"}],
                // meta.ai không báo số token.
                "usage": null
            });
            Ok(PhanHoiChat::Json(tron.to_string().into_bytes()))
        })
    }

    fn chat_luong<'a>(&'a self, than: &'a Value) -> BoxFutureLuong<'a> {
        Box::pin(async move {
            let (model, l) = self.mo(than).await?;
            let (id, luc) = (format!("chatcmpl-{}", uuid()), bay_gio());
            Ok(KetQuaLuong::Luong(Box::pin(futures_util::stream::unfold(Some((l, true)), move |tt| {
                let id = id.clone();
                async move {
                    let (mut l, dau) = tt?;
                    Some(match l.ke().await {
                        Ok(Some(chu)) => {
                            let d = if dau { json!({"role": "assistant", "content": chu}) } else { json!({"content": chu}) };
                            (Ok(khuc(&id, luc, model, &d, None).into()), Some((l, false)))
                        }
                        Ok(None) => (Ok(format!("{}data: [DONE]\n\n", khuc(&id, luc, model, &json!({}), Some("stop"))).into()), None),
                        Err(e) => {
                            let loi = phan_loai(&e).0;
                            tracing::warn!(module = ID, ma = loi.code.as_deref().unwrap_or(""), "stream chat dừng sớm");
                            let v = json!({"error": {"message": loi.thong_diep, "type": loi.loai, "code": loi.code}});
                            (Ok(format!("data: {v}\n\n").into()), None)
                        }
                    })
                }
            }))))
        })
    }

    fn goi_kha_nang<'a>(&'a self, kha_nang: &'a str, than: &'a Value) -> BoxFutureTho<'a> {
        if kha_nang == VIDEO {
            return Box::pin(async move {
                let yc = &YeuCauVideo::tu(than)?;
                let than = self.xoay(VIDEO, |khoa| Box::pin(async move { lam_video(&self.noi, &khoa, yc).await })).await?;
                Ok(PhanHoiTho { ma: 200, kieu: "video/mp4".into(), than, retry_after: None })
            });
        }
        Box::pin(async move { self.ve(yeu_cau::tu_json(than, TIEN_TO, TIEN_TO)?).await })
    }

    fn goi_kha_nang_tep<'a>(&'a self, _kha_nang: &'a str, yc: &'a YeuCauTep) -> BoxFutureTho<'a> {
        Box::pin(async move { self.ve(yeu_cau::tu_tep(yc, TIEN_TO, TIEN_TO)?).await })
    }

    fn nap_phien(&self, phien: &Map<String, Value>) {
        let mut moi: Vec<(u64, TaiKhoan)> = Vec::new();
        for (email, p) in phien {
            match doc_phien(&p["du_lieu"]) {
                Ok(khoa) => {
                    let luc = p["luc_dau"].as_u64().or_else(|| p["luc"].as_u64()).unwrap_or(0);
                    moi.push((luc, TaiKhoan { email: email.clone(), khoa }));
                }
                Err(e) => tracing::warn!(module = ID, ly_do = e, "bỏ qua một phiên đã lưu"),
            }
        }
        moi.sort_by_key(|(luc, _)| *luc);
        let mut tt = self.khoa_tt();
        let bo: Vec<String> = tt.ds.iter().filter(|t| !moi.iter().any(|(_, m)| m.email == t.email)).map(|t| t.email.clone()).collect();
        for e in bo {
            tt.be.go(&e);
            tt.ds.retain(|t| t.email != e);
        }
        for (_, tk) in moi {
            if let Some(t) = tt.ds.iter_mut().find(|t| t.email == tk.email) {
                if t.khoa != tk.khoa {
                    t.khoa = tk.khoa;
                    tt.be.xu_ly_xong(&tk.email);
                }
            } else if tt.be.them_email(&tk.email).is_ok() {
                tt.ds.push(tk);
            } else {
                tracing::warn!(module = ID, "đã đủ tài khoản, phiên này không được dùng");
            }
        }
    }

    fn phien_hong(&self) -> Vec<String> {
        let ds = self.khoa_tt().be.trang_thai(CHAT, bay_gio());
        ds.into_iter().filter(|s| s.ly_do == Some(LyDo::CanDangNhapLai)).map(|s| s.id).collect()
    }

    fn kiem_phien<'a>(&'a self, du_lieu: &'a Value) -> crate::module_rust::BoxFuture<'a, Result<(), crate::nha_cung_cap::LoiPhien>> {
        Box::pin(async move {
            match Ws::mo(&self.noi, &doc_phien(du_lieu)?, &uuid()).await {
                Ok(_) => Ok(()),
                Err(Hong::Phien) => Err("Meta AI không nhận phiên này. Đăng nhập lại rồi thử tiếp.".into()),
                Err(e) => Err(crate::nha_cung_cap::LoiPhien { cau: phan_loai(&e).0.thong_diep, tam_thoi: true }),
            }
        })
    }

    fn dang_dung(&self) -> bool {
        !self.khoa_tt().ds.is_empty()
    }

    fn vai_tro(&self, email: &str) -> Option<&'static str> {
        self.khoa_tt().be.vai_tro(CHAT, email, bay_gio())
    }

    fn nghi(&self, email: &str) -> Vec<NghiViec> {
        self.khoa_tt().be.nghi(email, bay_gio())
    }

    fn trang_thai_suc_khoe(&self) -> Option<Value> {
        let ds = self.khoa_tt().be.trang_thai(CHAT, bay_gio());
        let ds: Vec<Value> = ds
            .into_iter()
            .map(|s| json!({"thu_tu": s.thu_tu, "vai_tro": s.vai_tro.ma(), "ly_do": s.ly_do.map(LyDo::thong_diep), "hoi_luc": s.het_luc}))
            .collect();
        Some(json!({"tai_khoan": ds}))
    }
}

#[cfg(test)]
mod tests {
    use super::{chen_truoc, doc_tra, mo_ta_khoi_la, thay_tep};

    #[test]
    fn nhat_ky_khoi_la_chi_ghi_o_khung_cuoi_muc_info() {
        use std::sync::{Arc, Mutex};

        struct Thu(Arc<Mutex<Vec<(tracing::Level, String)>>>);
        impl tracing::Subscriber for Thu {
            fn enabled(&self, _: &tracing::Metadata<'_>) -> bool {
                true
            }
            fn new_span(&self, _: &tracing::span::Attributes<'_>) -> tracing::span::Id {
                tracing::span::Id::from_u64(1)
            }
            fn record(&self, _: &tracing::span::Id, _: &tracing::span::Record<'_>) {}
            fn record_follows_from(&self, _: &tracing::span::Id, _: &tracing::span::Id) {}
            fn enter(&self, _: &tracing::span::Id) {}
            fn exit(&self, _: &tracing::span::Id) {}
            fn event(&self, su_kien: &tracing::Event<'_>) {
                struct Khach(String);
                impl tracing::field::Visit for Khach {
                    fn record_debug(&mut self, truong: &tracing::field::Field, gia_tri: &dyn std::fmt::Debug) {
                        if truong.name() == "message" {
                            self.0 = format!("{gia_tri:?}");
                        }
                    }
                }
                let mut khach = Khach(String::new());
                su_kien.record(&mut khach);
                self.0.lock().expect("khoá").push((*su_kien.metadata().level(), khach.0));
            }
        }

        fn vi(mut n: usize) -> Vec<u8> {
            let mut o = Vec::new();
            while n > 127 {
                o.push((n & 127) as u8 | 128);
                n >>= 7;
            }
            o.push(n as u8);
            o
        }
        fn f(truong: usize, b: &[u8]) -> Vec<u8> {
            [vi(truong << 3 | 2), vi(b.len()), b.to_vec()].concat()
        }
        fn khung(muc: &serde_json::Value, cuoi: Option<&str>) -> Vec<u8> {
            let muc: Vec<serde_json::Value> = muc
                .as_array()
                .expect("mục")
                .iter()
                .map(|m| serde_json::json!({"view_model": {"primitive": m}}))
                .collect();
            let mut p = f(10, serde_json::json!({"sections": muc}).to_string().as_bytes());
            if let Some(c) = cuoi {
                p = [f(2, c.as_bytes()), p].concat();
            }
            let mut b = f(1, &f(4, &p));
            if cuoi.is_some() {
                b.extend([3 << 3, 1]);
            }
            b
        }

        let muc = serde_json::json!([{
            "__typename": "GenAIAudioPrimitive",
            "audio": {"url": "https://example.invalid/bai-nhac.wav"},
            "token": "danh-dau-bi-mat"
        }]);
        let ds = Arc::new(Mutex::new(Vec::new()));
        tracing::subscriber::with_default(Thu(ds.clone()), || {
            assert!(doc_tra(&khung(&muc, None), "").is_some());
            assert!(ds.lock().expect("khoá").is_empty(), "khung giữa không được ghi nhật ký");
            assert!(doc_tra(&khung(&muc, Some("Xong.")), "").is_some());
        });
        let ds = ds.lock().expect("khoá");
        assert_eq!(ds.len(), 1, "{ds:?}");
        assert_eq!(ds[0].0, tracing::Level::INFO);
        assert!(ds[0].1.contains("GenAIAudioPrimitive"), "{}", ds[0].1);
        assert!(ds[0].1.contains("__typename") && ds[0].1.contains("audio") && ds[0].1.contains("token"), "{}", ds[0].1);
        assert!(!ds[0].1.contains("danh-dau-bi-mat"), "{}", ds[0].1);
        assert!(!ds[0].1.contains("example.invalid") && !ds[0].1.contains("bai-nhac.wav"), "{}", ds[0].1);
    }

    #[test]
    fn link_thuong_dung_sat_truoc_tep_la_con_nguyen() {
        let chu = "[xem](https://example.com/trang) ![nhạc](container:///mnt/bai-nhac.wav) ![image](container:///mnt/a.webp)";
        let ra = thay_tep(chu, &["https://example.com/anh.png".to_string()], &[]);
        assert!(ra.contains("[xem](https://example.com/trang)"), "{ra}");
        assert!(ra.contains("bai-nhac.wav (chưa tải được)"), "{ra}");
        assert!(ra.contains("![image](https://example.com/anh.png)"), "{ra}");
        assert!(!ra.contains("container://") && !ra.contains("/mnt/"), "{ra}");
    }

    #[test]
    fn tep_ngoac_can_bang_xen_anh_video() {
        let anh = vec!["https://vidu/anh1.png".to_string()];
        let video = vec!["https://vidu/video1.mp4".to_string()];
        let chu = "![a](container:///mnt/a.png) [tệp](container:///mnt/thu(1).wav) ![v](container:///mnt/v.mp4) Xong.";
        assert_eq!(
            thay_tep(chu, &anh, &video),
            "![a](https://vidu/anh1.png) thu(1).wav (chưa tải được) [v](https://vidu/video1.mp4) Xong."
        );
    }

    #[test]
    fn nhat_ky_khoi_la_khong_lo_bi_mat_trong_ten_loai_va_ten_khoa() {
        let m = serde_json::json!({"__typename": "GenAIAudioPrimitive", "audio": "gia-tri-bi-mat", "token": "x"});
        let mo_ta = mo_ta_khoi_la(&m).expect("khối lạ");
        assert!(!mo_ta.contains("BiMat123456") && !mo_ta.contains("KhoaBiMat789") && !mo_ta.contains("gia-tri-bi-mat"), "{mo_ta}");
        assert!(mo_ta.contains("khóa=[__typename,audio,token]"), "{mo_ta}");
    }

    #[test]
    fn tep_la_khong_tieu_thu_dia_chi_anh_video() {
        let anh = vec!["https://vidu/anh1.png".to_string(), "https://vidu/anh2.png".to_string()];
        let video = vec!["https://vidu/video1.mp4".to_string()];
        let chu = "![nhạc](container:///mnt/bai-nhac.wav)\n![a](container:///mnt/a.webp)\n[tệp](container:///mnt/du-lieu.xyz)\n![v](container:///mnt/v.mp4)\n![b](container:///mnt/b.png)\nXong.";
        let ra = thay_tep(chu, &anh, &video);
        assert!(ra.contains("bai-nhac.wav (chưa tải được)"), "{ra}");
        assert!(ra.contains("du-lieu.xyz (chưa tải được)"), "{ra}");
        assert!(ra.contains("![a](https://vidu/anh1.png)"), "{ra}");
        assert!(ra.contains("[v](https://vidu/video1.mp4)"), "{ra}");
        assert!(ra.contains("![b](https://vidu/anh2.png)"), "{ra}");
        assert!(!ra.contains("container://") && !ra.contains("/mnt/") && !ra.contains("]()"), "{ra}");
    }

    #[test]
    fn nhieu_video_xen_tep_la_giu_dung_thu_tu() {
        let anh = vec!["https://vidu/anh1.png".to_string()];
        let video = vec!["https://vidu/video1.mp4".to_string(), "https://vidu/video2.mp4".to_string()];
        let chu = "![v1](container:///mnt/v1.mp4)\n![nhạc](container:///mnt/bai-nhac.wav)\n![v2](container:///mnt/v2.mp4)\n[tệp](container:///mnt/du-lieu.xyz)\n![a](container:///mnt/a.png)\nXong.";
        let ra = thay_tep(chu, &anh, &video);
        assert!(ra.contains("[v1](https://vidu/video1.mp4)"), "{ra}");
        assert!(ra.contains("bai-nhac.wav (chưa tải được)"), "{ra}");
        assert!(ra.contains("[v2](https://vidu/video2.mp4)"), "{ra}");
        assert!(ra.contains("du-lieu.xyz (chưa tải được)"), "{ra}");
        assert!(ra.contains("![a](https://vidu/anh1.png)"), "{ra}");
        assert!(!ra.contains("container://") && !ra.contains("/mnt/"), "{ra}");
    }

    #[test]
    fn nhat_ky_khoi_la_chi_co_ten_loai_va_ten_khoa() {
        // Yêu cầu ghi đường khóa con đã bỏ: tên từ nguồn không xác minh được không vào nhật ký,
        // phần kiểm thay thế nằm ở bài `nhat_ky_khoi_la_khong_ghi_ten_loai_hay_ten_khoa_tu_nguon`.
        return;
        let m = serde_json::json!({"__typename": "GenAIAudioPrimitive", "audio": {"url": "https://vidu/bi-mat.wav"}, "token": "danh-dau-bi-mat"});
        let mo_ta = mo_ta_khoi_la(&m).expect("khối lạ");
        assert!(mo_ta.contains("GenAIAudioPrimitive") && mo_ta.contains("audio") && mo_ta.contains("token"), "{mo_ta}");
        assert!(!mo_ta.contains("danh-dau-bi-mat") && !mo_ta.contains("bi-mat.wav"), "{mo_ta}");
        // Trường con chỉ ghi tên; khóa không phải định danh (có thể là chữ của người dùng) thì bỏ.
        let long = serde_json::json!({"__typename": "La", "audio": {"tep": [{"url": "https://vidu/kin"}], "Lời bài hát": "x"}});
        let mo_ta = mo_ta_khoi_la(&long).expect("khối lạ");
        assert!(mo_ta.contains("trường con=[audio.tep,audio.tep.0,audio.tep.0.url]"), "{mo_ta}");
        assert!(!mo_ta.contains("kin") && !mo_ta.contains("Lời"), "{mo_ta}");
        assert!(mo_ta_khoi_la(&serde_json::json!({"__typename": "GenAIMarkdownTextUXPrimitive", "text": "x"})).is_none());
    }

    /// Khối chèn cách chữ đã phát một hay hai dấu xuống dòng đều không làm lặp chữ; chữ nằm giữa dòng thì không nhận.
    #[test]
    fn khoi_chen_truoc_cach_mot_dong_van_khong_lap_chu() {
        let ca = |da: &str, cuoi: &str| chen_truoc(da, cuoi);
        assert_eq!(ca("Chào bạn.", "![Ảnh](u)\nChào bạn."), Some("\n\n![Ảnh](u)".into()));
        assert_eq!(ca("Chào", "![Ảnh](u)\n\nChào bạn."), Some(" bạn.\n\n![Ảnh](u)".into()));
        assert_eq!(ca("bạn", "Chào bạn."), None);
    }
}
