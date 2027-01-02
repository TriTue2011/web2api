//! Module `meta-ai`: trò chuyện, vẽ và sửa ảnh, tạo video bằng tài khoản meta.ai của người dùng.
//!
//! Trang meta.ai gửi câu hỏi qua một kết nối WebSocket tới `gateway.meta.ai`: khung nhị phân, bên trong là protobuf bọc JSON. Khoá truy
//! cập nằm trong trang chủ sau khi đăng nhập, dịch vụ đăng nhập đọc giúp. Định dạng đo trên tài khoản thật ngày 23 và 24/12/2026.

use std::collections::BTreeMap;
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
const THU_KHI_TRA_CHU: usize = 3;
const XEP_SAU_KHI_TRA_CHU: Duration = Duration::from_secs(30 * 60);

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
    let chu = if het {
        let mut chu = String::from_utf8_lossy(byte_cua(&phan, 2).unwrap_or_default()).into_owned();
        // Không có Markdown riêng: dùng trọn các mục chữ đã hoàn tất khi chúng nối dài phần đã phát
        // (kể cả chưa phát gì), miễn không có khối nội dung khác cần Markdown riêng như bảng/mã/công thức.
        if chu.trim().is_empty() {
            let co_khoi_khac = muc.iter().any(|m| {
                !matches!(
                    m["__typename"].as_str(),
                    Some(
                        "GenAIMarkdownTextUXPrimitive"
                            | "GenAIBotThinkingStatusPrimitive"
                            | "GenAIImagePrimitive"
                            | "GenAIVideoPrimitive"
                    )
                )
            });
            if !co_khoi_khac {
                let cac_chu: Option<Vec<&str>> = muc
                    .iter()
                    .filter(|m| m["__typename"] == "GenAIMarkdownTextUXPrimitive")
                    .map(|m| m["text"].as_str().filter(|c| c.trim().is_empty() || m["is_final"] == true))
                    .collect();
                if let Some(cac_chu) = cac_chu {
                    let gop = cac_chu.join("\n\n");
                    let gop = gop.trim_end();
                    if !gop.is_empty() && gop.starts_with(da_phat) {
                        chu = gop.to_string();
                    }
                }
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

/// Bản cuối trỏ ảnh, video bằng đường nội bộ của Meta; thay bằng địa chỉ tải được, theo đúng thứ tự.
fn thay_tep(chu: &str, anh: &[String], video: &[String]) -> String {
    let mut ra = String::new();
    let (mut con, mut anh, mut video) = (chu, anh.iter(), video.iter());
    while let Some((truoc, sau)) = con.split_once("](container://") {
        let Some((duong, cuoi)) = sau.split_once(')') else { break };
        ra.push_str(truoc);
        let la_video = duong.ends_with(".mp4");
        // Khung chat không nhúng được video như ảnh, nên để thành link.
        if la_video && let Some(i) = ra.rfind("![") {
            ra.remove(i);
        }
        ra.push_str("](");
        ra.push_str(if la_video { video.next() } else { anh.next() }.map_or("", String::as_str));
        ra.push(')');
        con = cuoi;
    }
    ra + con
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

/// Phần nối tiếp khi khung cuối chỉ khác bản đã phát ở khoảng trắng, xuống dòng; `None` khi khác chữ thật.
fn noi_bo_qua_trang(da: &str, cuoi: &str) -> Option<String> {
    let mut con = cuoi;
    for c in da.chars().filter(|c| !c.is_whitespace()) {
        con = con.trim_start().strip_prefix(c)?;
    }
    Some(con.to_string())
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
    /// Đang phát stream cho khách: chữ đã gửi không rút lại được nên khung cuối viết lại chữ đã phát là lỗi.
    stream: bool,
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
        let mut l = Self { ws, han_du_lieu: noi.han_du_lieu, da_phat: String::new(), cho: None, anh: Vec::new(), video: Vec::new(), het: false, stream: false, cuoi: None };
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
            // Giữa chừng giữ danh sách dài nhất; khung cuối có ảnh thì dùng bản cuối.
            if t.anh.len() > self.anh.len() || (t.het && !t.anh.is_empty()) {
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
                // Khung cuối chỉ có ảnh/video, hoặc chữ không kèm chỗ chèn: tự thêm liên kết Markdown
                // để đường chat không trả rỗng thành công mà khách không nhận được tệp nào.
                for url in &self.anh {
                    if !t.chu.contains(url.as_str()) {
                        if !t.chu.is_empty() {
                            t.chu.push_str("\n\n");
                        }
                        t.chu.push_str(&format!("![image]({url})"));
                    }
                }
                for url in &self.video {
                    if !t.chu.contains(url.as_str()) {
                        if !t.chu.is_empty() {
                            t.chu.push_str("\n\n");
                        }
                        t.chu.push_str(&format!("[video]({url})"));
                    }
                }
                self.cuoi = Some(t.chu.clone());
            }
            // Bản sau thường nối dài bản trước.
            let chung: usize = self.da_phat.chars().zip(t.chu.chars()).take_while(|(a, b)| a == b).map(|(a, _)| a.len_utf8()).sum();
            if t.chu == self.da_phat || (!t.het && chung < self.da_phat.len()) {
                continue;
            }
            let mut moi = t.chu.split_off(chung);
            if t.het && chung < self.da_phat.len() {
                // Khung cuối chèn liên kết ảnh, video lên TRƯỚC chữ đã gửi: chỉ phát phần nối tiếp rồi phần chèn.
                // Bản Markdown cuối hay khác bản hiển thị ở chỗ xuống dòng: cùng chữ thì phát phần còn lại.
                let da = &self.da_phat[chung..];
                if let Some(noi_tiep) = chen_truoc(da, &moi).or_else(|| noi_bo_qua_trang(da, &moi)) {
                    moi = noi_tiep;
                } else if self.stream {
                    // Khung cuối viết lại chữ đã phát mà không phải khối chèn hợp lệ: ghép tiếp sẽ sai chữ,
                    // nên báo lỗi luồng thay vì phát bản sai rồi kết thúc thành công.
                    return Err(Hong::TuChoi);
                } else {
                    // Không stream thì `tron` lấy chữ trọn vẹn của khung cuối trong `cuoi`.
                    return Ok(None);
                }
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

async fn ve_mot(noi: &Noi, khoa: &str, yc: &YeuCau, con_thieu: usize) -> Result<Vec<Vec<u8>>, Hong> {
    let mut l = Luot::bat_dau(noi, khoa, "MODE_FAST", &yeu_cau::loi_ve(yc), &yc.anh).await?;
    let chu = l.tron().await?;
    if l.anh.is_empty() {
        return Err(Hong::KhongCo("ảnh", chu));
    }
    // Chỉ tải đủ số còn thiếu; một địa chỉ hỏng sau khi đã có ảnh tốt không được làm mất các ảnh đã tải.
    let mut ds = Vec::new();
    for a in &l.anh {
        if ds.len() >= con_thieu {
            break;
        }
        let b = match tai_ve(noi, a, ANH_TOI_DA_MB).await {
            Ok(b) => b,
            Err(e) if ds.is_empty() => return Err(e),
            Err(_) => break,
        };
        if yeu_cau::kieu_anh(&b).is_none() {
            if ds.is_empty() {
                return Err(Hong::KetNoi);
            }
            break;
        }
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
    /// Chỉ đổi thứ tự thử theo từng khả năng, chưa ghi lỗi tài khoản.
    xep_sau: BTreeMap<String, BTreeMap<String, Instant>>,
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
        let mut tt = self.khoa_tt();
        let TrangThai { be, xep_sau, .. } = &mut *tt;
        let Some(sau) = xep_sau.get_mut(kn) else { return be.thu_tu_thu(kn, bay_gio()) };
        let luc = Instant::now();
        sau.retain(|_, han| *han > luc);
        be.thu_tu_thu_theo(kn, bay_gio(), |_| true, |email| sau.get(email).copied())
    }

    fn khoa_duoc_dung(&self, email: &str) -> Option<String> {
        let tt = self.khoa_tt();
        if tt.be.dang_tam_dung(email) {
            return None;
        }
        tt.ds.iter().find(|t| t.email == email).map(|t| t.khoa.clone())
    }

    /// So phiên và ghi lỗi dưới cùng khoá để không đánh dấu nhầm phiên mới.
    fn bao_loi_phien(&self, email: &str, khoa_da_dung: &str, ly_do: LyDo, kn: &str) {
        let mut tt = self.khoa_tt();
        if tt.ds.iter().find(|t| t.email == email).is_some_and(|t| t.khoa == khoa_da_dung) {
            tt.be.bao_loi(email, ly_do, kn, None, bay_gio());
        }
    }

    /// Chạy `viec` với từng tài khoản tới khi có tài khoản làm được. Lỗi không thuộc về tài khoản thì không đổi tài khoản.
    async fn xoay<'a, T>(&self, kn: &str, viec: impl Fn(String) -> LuotThu<'a, T> + Send + Sync) -> Result<T, LoiApi> {
        let mut loi_cuoi = None;
        // 403 trơn hoặc chỉ trả chữ: chỉ ghi sổ khi tài khoản sau làm được cùng yêu cầu.
        // Kèm khoá đã dùng để không ghi lỗi phiên cũ lên phiên vừa đăng nhập lại.
        let mut cho_ghi: Vec<(String, String, LyDo)> = Vec::new();
        let mut da_thu = 0;
        let mut tra_chu = false;
        for email in self.ung_vien(kn) {
            if tra_chu && da_thu >= THU_KHI_TRA_CHU {
                break;
            }
            let Some(khoa) = self.khoa_duoc_dung(&email) else { continue };
            da_thu += 1;
            let khoa_da_dung = khoa.clone();
            crate::luong_dung::bao_phuc_vu(&email);
            let e = match viec(khoa).await {
                Ok(v) => {
                    for (email, khoa_cu, ly_do) in &cho_ghi {
                        self.bao_loi_phien(email, khoa_cu, *ly_do, kn);
                    }
                    return Ok(v);
                }
                Err(e) => e,
            };
            let (loi, ly_do) = phan_loai(&e);
            if matches!(e, Hong::KhongCo(..)) {
                tra_chu = true;
                self.khoa_tt().xep_sau.entry(kn.to_owned()).or_default().insert(email.clone(), Instant::now() + XEP_SAU_KHI_TRA_CHU);
                cho_ghi.push((email, khoa_da_dung, LyDo::HetHanMuc));
                loi_cuoi = Some(loi);
                continue;
            }
            tracing::warn!(module = ID, tinh_nang = kn, ma = loi.code.as_deref().unwrap_or(""), "tài khoản không làm được lượt này");
            if e == Hong::Chan {
                cho_ghi.push((email, khoa_da_dung, LyDo::KhongRo));
                loi_cuoi = Some(loi);
                continue;
            }
            let Some(l) = ly_do else { return Err(loi) };
            self.bao_loi_phien(&email, &khoa_da_dung, l, kn);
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

    async fn ve(&self, kn: &str, yc: YeuCau) -> Result<PhanHoiTho, LoiApi> {
        if yc.mat_na.is_some() {
            return Err(yeu_cau::sai(format!("{TEN} chưa nhận «mask». Hãy mô tả chỗ cần sửa trong «prompt»."), "unsupported_parameter"));
        }
        let (yc, so) = (&yc, yc.so as usize);
        let mut anh = Vec::new();
        while anh.len() < so {
            let con_thieu = so - anh.len();
            match self.xoay(kn, |khoa| Box::pin(async move { ve_mot(&self.noi, &khoa, yc, con_thieu).await })).await {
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
    async fn loi_phien_cu_khong_ghi_len_phien_vua_dang_nhap_lai() {
        let mut tt = TrangThai::default();
        for (email, khoa) in [("a@example.test", "khoa-cu"), ("b@example.test", "khoa-b")] {
            assert!(tt.be.them_email(email).is_ok());
            tt.ds.push(TaiKhoan { email: email.into(), khoa: khoa.into() });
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
        let kq = ncc
            .xoay(CHAT, |khoa| {
                let tt = &ncc.tt;
                Box::pin(async move {
                    if khoa == "khoa-cu" {
                        // Đăng nhập lại giữa lượt: nap_phien thay khoá và xoá trạng thái lỗi.
                        let mut tt = tt.lock().unwrap_or_else(|e| e.into_inner());
                        if let Some(t) = tt.ds.iter_mut().find(|t| t.email == "a@example.test") {
                            t.khoa = "khoa-moi".to_string();
                        }
                        tt.be.xu_ly_xong("a@example.test");
                        return Err(Hong::Phien);
                    }
                    Ok(khoa)
                })
            })
            .await;
        assert_eq!(kq.ok().as_deref(), Some("khoa-b"));
        let ds = ncc.khoa_tt().be.trang_thai(CHAT, bay_gio());
        assert!(
            ds.iter().any(|t| t.id == "a@example.test" && t.ly_do.is_none()),
            "phiên mới không bị đánh dấu hỏng bởi lỗi phiên cũ"
        );
    }

    #[tokio::test]
    async fn loi_403_hoan_khong_ghi_len_phien_moi() {
        let ncc = MetaAi {
            noi: Noi {
                cong: String::new(),
                tai_len: String::new(),
                cho_phep_loopback: false,
                han_du_lieu: Duration::from_secs(1),
            },
            tt: Mutex::default(),
        };
        let phien = |khoa: &str| {
            Map::from_iter([
                ("a@example.test".to_owned(), json!({"luc": 1, "du_lieu": {"access_token": khoa}})),
                ("b@example.test".to_owned(), json!({"luc": 2, "du_lieu": {"access_token": "ecto1:du-phong"}})),
            ])
        };
        ncc.nap_phien(&phien("ecto1:cu"));
        let kq = ncc.xoay(CHAT, |khoa| {
            if khoa == "ecto1:cu" {
                return Box::pin(async { Err(Hong::Chan) });
            }
            ncc.nap_phien(&phien("ecto1:moi"));
            Box::pin(async move { Ok(khoa) })
        }).await;
        assert_eq!(kq.ok().as_deref(), Some("ecto1:du-phong"));
        let ds = ncc.khoa_tt().be.trang_thai(CHAT, bay_gio());
        assert!(ds.iter().any(|t| t.id == "a@example.test" && t.ly_do.is_none()));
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
            muc: vec![],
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
            let (model, mut l) = self.mo(than).await?;
            l.stream = true;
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
        Box::pin(async move { self.ve(kha_nang, yeu_cau::tu_json(than, TIEN_TO, TIEN_TO)?).await })
    }

    fn goi_kha_nang_tep<'a>(&'a self, kha_nang: &'a str, yc: &'a YeuCauTep) -> BoxFutureTho<'a> {
        Box::pin(async move { self.ve(kha_nang, yeu_cau::tu_tep(yc, TIEN_TO, TIEN_TO)?).await })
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
            for sau in tt.xep_sau.values_mut() {
                sau.remove(&e);
            }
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
    use super::chen_truoc;

    /// Khối chèn cách chữ đã phát một hay hai dấu xuống dòng đều không làm lặp chữ; chữ nằm giữa dòng thì không nhận.
    #[test]
    fn khoi_chen_truoc_cach_mot_dong_van_khong_lap_chu() {
        let ca = |da: &str, cuoi: &str| chen_truoc(da, cuoi);
        assert_eq!(ca("Chào bạn.", "![Ảnh](u)\nChào bạn."), Some("\n\n![Ảnh](u)".into()));
        assert_eq!(ca("Chào", "![Ảnh](u)\n\nChào bạn."), Some(" bạn.\n\n![Ảnh](u)".into()));
        assert_eq!(ca("bạn", "Chào bạn."), None);
    }
}
