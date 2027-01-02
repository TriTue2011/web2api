//! Module `grok-web`: trò chuyện và tạo ảnh bằng tài khoản grok.com của người dùng.
//!
//! Trang web grok.com nằm sau lớp chống bot của Cloudflare, máy chủ không gọi tới đó. Hai đường WebSocket (`/ws/mgw/`,
//! `/ws/imagine/listen`) chỉ đòi phiên đăng nhập, nên chỉ dùng hai đường này. Phiên do chủ tài khoản tự đăng nhập mà có.
//! Tệp đính kèm phải tải lên qua phần web nên chưa gửi được.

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

use crate::anh_ai::yeu_cau::{self, YeuCau};
use crate::be_tai_khoan::{Be, LyDo, NghiViec};
use crate::cau_hinh::CauHinh;
use crate::crypto::BoGiaiMaKhoa;
use crate::gemini_web::luong_moi::tach_tat_ca_cookie;
use crate::kho;
use crate::loi::LoiApi;
use crate::muse_web::cong::{Day, tls};
use crate::muse_web::{doc_loi_nhan, noi_cookie};
use crate::nha_cung_cap::{
    BoxFutureChat, BoxFutureLuong, BoxFutureTho, KetQuaLuong, NhaCungCapChat, PhanHoiChat, PhanHoiTho, SoNhaCungCap,
    ThongTinModel, danh_ma_cookie, ds_cookie,
};
use crate::ssrf::kiem_va_phan_giai_url;

const ID: &str = "grok-web";
const TEN: &str = "Grok";
const TIEN_TO: &str = "grok";
const GOC: &str = "https://grok.com";
const UA: &str = concat!("web2api/", env!("CARGO_PKG_VERSION"));
const HAN_MO: Duration = Duration::from_secs(20);
/// Im lặng tối đa giữa hai tin của máy chủ.
const HAN_IM: Duration = Duration::from_secs(45);
/// Máy chủ vẫn gửi tin mà không có tiến triển thật: chờ tối đa bấy lâu.
const HAN_DU_LIEU: Duration = Duration::from_secs(15 * 60);
/// Tính năng tạo ảnh trong bể tài khoản; chat dùng tên chế độ vì mỗi chế độ có hạn mức riêng.
const ANH: &str = "anh";
const TI_LE: [(&str, f64); 5] = [("1:1", 1.0), ("16:9", 16.0 / 9.0), ("9:16", 9.0 / 16.0), ("3:2", 1.5), ("2:3", 2.0 / 3.0)];

fn bay_gio() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

fn ma_ngau_nhien() -> String {
    format!("{:032x}", rand::random::<u128>())
}

fn mili() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(0))
}

/// Vì sao một lượt hỏng. `Nguon` mang mã có cấu trúc của Grok, không mang câu chữ.
#[derive(Debug, PartialEq, Eq)]
enum Hong {
    Phien,
    HetLuot,
    KiemDuyet,
    HetGio,
    Ma(u16),
    KetNoi,
    /// Grok chuyển phiên đi: mã người dùng trong địa chỉ thiếu hoặc không phải của phiên này (đo 27/12/2026 trên tài khoản thật).
    SaiNguoi,
    Nguon(String),
    /// Đã bắt đầu gửi yêu cầu, không chắc máy chủ đã xử lý hay chưa.
    DaGui(Box<Hong>),
}

impl Hong {
    fn sau_khi_gui(self) -> Self {
        match self {
            Self::HetGio | Self::KetNoi => Self::DaGui(Box::new(self)),
            _ => self,
        }
    }
}

/// Lỗi trả khách, và lý do ghi cho tài khoản nếu lỗi thuộc về tài khoản.
fn phan_loai(e: &Hong) -> (LoiApi, Option<LyDo>) {
    let loi = |ma: u16, tin: String, code: &str| LoiApi::new(ma, format!("{TEN}: {tin}"), Some("api_error"), Some(code));
    match e {
        Hong::Phien => (loi(503, LyDo::CanDangNhapLai.thong_diep().into(), "no_account_available"), Some(LyDo::CanDangNhapLai)),
        Hong::HetLuot => (loi(429, LyDo::HetHanMuc.thong_diep().into(), "rate_limit_exceeded"), Some(LyDo::HetHanMuc)),
        Hong::KiemDuyet => (loi(400, "từ chối vẽ nội dung này".into(), "content_policy_violation"), None),
        Hong::HetGio => (loi(504, "không trả lời kịp".into(), "timeout"), None),
        Hong::Ma(ma) => (loi(502, format!("từ chối kết nối, mã {ma}"), "upstream_error"), None),
        Hong::KetNoi => (loi(502, "mất kết nối".into(), "upstream_unreachable"), None),
        Hong::SaiNguoi => (loi(503, "phiên này không phải của tài khoản đã khai".into(), "no_account_available"), Some(LyDo::CanDangNhapLai)),
        Hong::Nguon(ma) => (loi(502, format!("báo lỗi «{ma}»"), "upstream_error"), None),
        Hong::DaGui(e) => (phan_loai(e).0, None),
    }
}

/// Mã lỗi Grok gửi → lỗi. Hai mã hết lượt đo trên tài khoản thật ở bản c2a ngày 02/10/2026.
fn tu_ma_nguon(ma: &str) -> Hong {
    match ma {
        "usage_limit_reached" | "rate_limit_exceeded" => Hong::HetLuot,
        _ => Hong::Nguon(ma.chars().filter(|c| c.is_ascii_alphanumeric() || "_-.".contains(*c)).take(60).collect()),
    }
}

// ── Kết nối ──

struct Ws(WebSocketStream<Box<dyn Day>>);

impl Ws {
    async fn mo(goc: &str, cho_phep_loopback: bool, duong: &str, cookie: &str) -> Result<Self, Hong> {
        timeout(HAN_MO, Self::mo_khong_han(goc, cho_phep_loopback, duong, cookie)).await.map_err(|_| Hong::HetGio)?
    }

    async fn mo_khong_han(goc: &str, cho_phep_loopback: bool, duong: &str, cookie: &str) -> Result<Self, Hong> {
        let (url, host, port, ip) = kiem_va_phan_giai_url(goc, cho_phep_loopback).await.map_err(|_| Hong::KetNoi)?;
        let tcp = TcpStream::connect(SocketAddr::new(ip, port)).await.map_err(|_| Hong::KetNoi)?;
        let ma_hoa = url.scheme() == "https";
        let day: Box<dyn Day> = if ma_hoa {
            let ten = ServerName::try_from(host).map_err(|_| Hong::KetNoi)?;
            Box::new(tls().connect(ten, tcp).await.map_err(|_| Hong::KetNoi)?)
        } else {
            Box::new(tcp)
        };
        let goc = goc.trim_end_matches('/').replacen("http", "ws", 1);
        let mut yc = format!("{goc}{duong}").into_client_request().map_err(|_| Hong::KetNoi)?;
        let mut cookie = HeaderValue::from_str(cookie).map_err(|_| Hong::Phien)?;
        cookie.set_sensitive(true);
        let h = yc.headers_mut();
        h.insert("Cookie", cookie);
        h.insert("User-Agent", HeaderValue::from_static(UA));
        h.insert("Origin", HeaderValue::from_static(GOC));
        match tokio_tungstenite::client_async(yc, day).await {
            Ok((ws, _)) => Ok(Self(ws)),
            Err(LoiWs::Http(r)) if r.status().as_u16() == 401 => Err(Hong::Phien),
            Err(LoiWs::Http(r)) if r.status().as_u16() == 429 => Err(Hong::HetLuot),
            Err(LoiWs::Http(r)) => Err(Hong::Ma(r.status().as_u16())),
            Err(_) => Err(Hong::KetNoi),
        }
    }

    async fn gui(&mut self, v: &Value) -> Result<(), Hong> {
        timeout(HAN_MO, self.0.send(Message::text(v.to_string()))).await.map_err(|_| Hong::HetGio)?.map_err(|_| Hong::KetNoi)
    }

    /// Tin JSON kế tiếp, không chờ quá hạn im lặng và không quá hạn tiến triển `han`; đóng kết nối là lỗi vì mọi lượt đều có tin báo xong.
    async fn nhan(&mut self, han: Instant) -> Result<Value, Hong> {
        timeout_at(han.min(Instant::now() + HAN_IM), async {
            loop {
                match self.0.next().await {
                    Some(Ok(Message::Text(t))) => {
                        if let Ok(v) = serde_json::from_str(&t) {
                            return Ok(v);
                        }
                    }
                    Some(Ok(Message::Close(_)) | Err(_)) | None => return Err(Hong::KetNoi),
                    Some(Ok(_)) => {}
                }
            }
        })
        .await
        .map_err(|_| Hong::HetGio)?
    }
}

// ── Trò chuyện ──

struct Luot {
    ws: Ws,
    han_du_lieu: Duration,
    /// Chữ đã nhận mà chưa phát: đọc trước để lỗi hết lượt vẫn đổi được tài khoản.
    cho: Option<String>,
    co_chu: bool,
}

impl Luot {
    /// Mở phiên trò chuyện, trả mã phiên. Grok đối chiếu mã người dùng với phiên đăng nhập ngay ở bước này, chưa tính lượt.
    async fn mo_phien(ws: &mut Ws, che_do: &str, han_du_lieu: Duration) -> Result<String, Hong> {
        ws.gui(&json!({"event": {
            "type": "session.create", "event_id": format!("evt_init_{}", ma_ngau_nhien()),
            "session": {"model": che_do, "x_grok": {
                "protocol_capabilities": ["conversation_attached", "custom_methods_v1"],
                "use_chunk": true, "enable_side_by_side": false, "force_side_by_side": false,
                "enable_image_generation": false, "disable_text_follow_ups": true, "disable_artifact": true,
                "force_concise": false, "keep_context": false, "is_temporary": true, "disable_memory": true
            }}
        }}))
        .await?;
        let (mut tao, mut gan, mut phien) = (false, false, String::new());
        // Tin không làm phiên tiến thêm bước nào thì không được lùi hạn này.
        let mut han = Instant::now() + han_du_lieu;
        while !(tao && gan && !phien.is_empty()) {
            let v = ws.nhan(han).await?;
            let sk = &v["event"];
            let cu = (tao, gan, phien.is_empty());
            match sk["type"].as_str() {
                Some("error") => return Err(loi_su_kien(sk)),
                Some("session.moved") => return Err(Hong::SaiNguoi),
                Some("session.created") => tao = true,
                Some("conversation.attached") => gan = true,
                _ => continue,
            }
            if phien.is_empty() {
                phien = [&v["session_id"], &sk["conversation"]["id"]].into_iter().find_map(Value::as_str).unwrap_or("").to_string();
            }
            if cu != (tao, gan, phien.is_empty()) {
                han = Instant::now() + han_du_lieu;
            }
        }
        Ok(phien)
    }

    async fn bat_dau(mut ws: Ws, che_do: &str, loi_nhan: &str, han_du_lieu: Duration) -> Result<Self, Hong> {
        let phien = Self::mo_phien(&mut ws, che_do, han_du_lieu).await?;
        let luc = mili();
        ws.gui(&json!({"session_id": phien, "event": {
            "type": "conversation.item.create", "event_id": format!("evt_msg_{luc}"),
            "item": {"type": "message", "role": "user", "x_grok": {
                "client_message_id": ma_ngau_nhien(), "input_chunks": [{"text": {"text": loi_nhan}}]
            }}
        }}))
        .await?;
        ws.gui(&json!({"session_id": phien, "event": {"type": "response.create", "event_id": format!("evt_resp_{luc}")}}))
            .await
            .map_err(Hong::sau_khi_gui)?;
        let mut l = Self { ws, han_du_lieu, cho: None, co_chu: false };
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

    async fn doc(&mut self) -> Result<Option<String>, Hong> {
        let dau = Instant::now();
        let tran = dau + (self.han_du_lieu * 4).min(Duration::from_secs(30 * 60));
        // Chỉ chữ mới, kể cả phần suy nghĩ, mới lùi hạn này; tin vô nghĩa gửi đều vẫn hết giờ.
        let mut han = dau + self.han_du_lieu;
        let mut nghi_truoc = String::new();
        loop {
            let han_doc = han.min(tran);
            if Instant::now() >= han_doc {
                return Err(Hong::HetGio.sau_khi_gui());
            }
            let v = self.ws.nhan(han_doc).await.map_err(Hong::sau_khi_gui)?;
            let sk = &v["event"];
            match sk["type"].as_str() {
                Some("error") => return Err(loi_su_kien(sk)),
                Some("response.grok.output") if sk["output"]["stream_error"].is_object() => {
                    return Err(tu_ma_nguon(sk["output"]["stream_error"]["kind"].as_str().unwrap_or("stream_error")));
                }
                Some("response.done") => {
                    // Grok kết thúc nửa chừng cũng gửi «done»: phải xem trạng thái, kẻo nửa câu bị coi là đã xong.
                    return match sk["response"]["status"].as_str() {
                        None | Some("completed") if self.co_chu => Ok(None),
                        None | Some("completed") => Err(Hong::Nguon("empty_response".into())),
                        Some(tt) => Err(tu_ma_nguon(sk["response"]["status_details"]["reason"].as_str().unwrap_or(tt))),
                    };
                }
                Some(loai) => {
                    if let Some(c) = chu_tra_loi(loai, sk) {
                        self.co_chu = true;
                        return Ok(Some(c.to_string()));
                    }
                    // Chỉ lùi hạn khi chữ khác khung suy nghĩ liền trước.
                    if loai == "response.chunk"
                        && let Some(c) = sk["chunk"]["text"]["text"].as_str()
                        && !c.is_empty()
                        && c != nghi_truoc
                    {
                        c.clone_into(&mut nghi_truoc);
                        han = Instant::now() + self.han_du_lieu;
                    }
                }
                None => {}
            }
        }
    }
}

fn loi_su_kien(sk: &Value) -> Hong {
    tu_ma_nguon([&sk["error"]["code"], &sk["error"]["type"]].into_iter().find_map(Value::as_str).unwrap_or("error"))
}

const KENH_TRA_LOI: &str = "CHANNEL_ASSISTANT_RESPONSE";

/// Chữ của câu trả lời; phần suy nghĩ của model thì bỏ.
fn chu_tra_loi<'a>(loai: &str, sk: &'a Value) -> Option<&'a str> {
    let chu = match loai {
        "response.chunk" => {
            let t = &sk["chunk"]["text"];
            // Đo 27/12/2026: câu trả lời chỉ đi ở một kênh; kênh khác là suy nghĩ hay dòng trạng thái («Thinking about your request»),
            // từng lọt vào câu trả lời khi mã chỉ chặn vài tên kênh đã biết.
            let kenh = t["channel"].as_str().unwrap_or("");
            if kenh != KENH_TRA_LOI {
                if t["text"].is_string() {
                    tracing::debug!(module = ID, kenh, "bỏ chữ không thuộc câu trả lời");
                }
                return None;
            }
            &t["text"]
        }
        "response.output_text.delta" => &sk["delta"],
        _ => return None,
    };
    chu.as_str().filter(|c| !c.is_empty())
}

// ── Ảnh ──

/// Khổ khách xin → tỉ lệ gần nhất Grok nhận.
fn ti_le(kich: Option<(u32, u32)>) -> &'static str {
    let (a, b) = kich.unwrap_or((1, 1));
    let lech = |t: f64| (t.ln() - (f64::from(a) / f64::from(b)).ln()).abs();
    TI_LE.iter().min_by(|x, y| lech(x.1).total_cmp(&lech(y.1))).map_or("1:1", |t| t.0)
}

fn loi_400(tin: &str) -> LoiApi {
    LoiApi::new(400, format!("{TEN}: {tin}"), Some("invalid_request_error"), Some("invalid_request"))
}

#[derive(Default)]
struct AnhDangVe {
    xong: bool,
    kiem_duyet: bool,
    hong: bool,
    du_lieu: Vec<u8>,
}

async fn ve(mut ws: Ws, yc: &YeuCau, net: bool, han_du_lieu: Duration) -> Result<Vec<Vec<u8>>, Hong> {
    let so = yc.so as usize;
    let goi = |nd: Value| json!({"type": "conversation.item.create", "timestamp": mili(), "item": {"type": "message", "content": [nd]}});
    ws.gui(&goi(json!({"type": "reset"}))).await?;
    ws.gui(&goi(json!({"requestId": ma_ngau_nhien(), "text": yc.prompt, "type": "input_text", "properties": {
        "section_count": 0, "is_kids_mode": false, "enable_nsfw": false, "skip_upsampler": false, "enable_side_by_side": true,
        "is_initial": false, "aspect_ratio": ti_le(yc.kich), "enable_pro": net, "num_generations": yc.so
    }})))
    .await
    .map_err(Hong::sau_khi_gui)?;
    let mut ds: Vec<(String, AnhDangVe)> = Vec::new();
    // Chỉ ảnh mới hoặc ảnh đổi trạng thái mới lùi hạn này; tin lặp y nguyên vẫn hết giờ. Trần tuyệt đối như `Luot::doc`:
    // mã ảnh mới cứ tới đều cũng không giữ vòng chờ mãi.
    let dau = Instant::now();
    let tran = dau + (han_du_lieu * 4).min(Duration::from_secs(30 * 60));
    let mut han = dau + han_du_lieu;
    loop {
        let han_doc = han.min(tran);
        // Chưa biết hết mã ảnh: ảnh hỏng có thể là ảnh thừa đến trước ảnh khách cần.
        let loi_cuoi = |e: Hong| {
            if ds.iter().any(|(_, a)| a.hong && a.xong && !a.kiem_duyet) {
                Hong::DaGui(Box::new(tu_ma_nguon("invalid_upstream_image")))
            } else {
                e.sau_khi_gui()
            }
        };
        if Instant::now() >= han_doc {
            return Err(loi_cuoi(Hong::HetGio));
        }
        let v = ws.nhan(han_doc).await.map_err(loi_cuoi)?;
        let loai = v["type"].as_str().unwrap_or("");
        if loai == "error" {
            return Err(tu_ma_nguon(v["err_code"].as_str().unwrap_or("error")));
        }
        let ma = [&v["image_id"], &v["job_id"], &v["id"]].into_iter().find_map(Value::as_str).filter(|m| !m.is_empty());
        let (Some(ma), "image" | "json") = (ma, loai) else { continue };
        let co_san = ds.iter().position(|(m, _)| m == ma);
        let vi_tri = co_san.unwrap_or_else(|| {
            ds.push((ma.to_string(), AnhDangVe::default()));
            ds.len() - 1
        });
        let a = &mut ds[vi_tri].1;
        let cu = (a.xong, a.kiem_duyet, a.hong, a.du_lieu.len());
        // Dưới 100 % là ảnh nháp.
        if loai == "image" && v["percentage_complete"].as_f64().is_none_or(|p| p >= 100.0) {
            let b = v["blob"].as_str().unwrap_or("");
            a.du_lieu = B64.decode(b.rsplit(',').next().unwrap_or("")).unwrap_or_default();
            a.hong = a.du_lieu.is_empty();
        } else if loai == "json" && v["current_status"] == "completed" {
            a.xong = true;
            a.kiem_duyet = v["moderated"] == true;
        }
        if co_san.is_none() || cu != (a.xong, a.kiem_duyet, a.hong, a.du_lieu.len()) {
            han = Instant::now() + han_du_lieu;
        }
        let xong: Vec<&AnhDangVe> = ds.iter().map(|(_, a)| a).filter(|a| a.xong && (a.kiem_duyet || !a.du_lieu.is_empty())).collect();
        if xong.len() < so {
            continue;
        }
        let anh: Vec<Vec<u8>> = xong.iter().filter(|a| !a.kiem_duyet).take(so).map(|a| a.du_lieu.clone()).collect();
        return if anh.is_empty() { Err(Hong::KiemDuyet) } else { Ok(anh) };
    }
}

// ── Tài khoản ──

#[derive(Clone)]
struct TaiKhoan {
    email: String,
    cookie: String,
    /// Mã người dùng của Grok, đường chat đòi trong địa chỉ.
    nguoi: String,
}

#[derive(Default)]
struct TrangThai {
    ds: Vec<TaiKhoan>,
    be: Be,
}

/// Phiên đủ dùng: có `sso` và mã người dùng. Cookie của Cloudflare gắn với trình duyệt đã nhận nó nên không gửi đi.
fn doc_phien(cookies: &Map<String, Value>) -> Result<(String, String), &'static str> {
    let co = |k: &str| cookies.get(k).and_then(Value::as_str).filter(|v| !v.is_empty());
    co("sso").ok_or("Chưa đăng nhập xong: phiên Grok thiếu «sso».")?;
    let nguoi = co("x-userid")
        .filter(|v| v.len() <= 64 && v.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-'))
        .unwrap_or_default();
    let giu: Map<String, Value> =
        cookies.iter().filter(|(k, _)| !k.starts_with("cf_") && !k.starts_with("__cf")).map(|(k, v)| (k.clone(), v.clone())).collect();
    Ok((noi_cookie(&giu).ok_or("Phiên Grok không đọc được.")?, nguoi.to_string()))
}

/// Đường chat. Thiếu mã người dùng thì Grok vẫn nhận kết nối (đủ để biết phiên còn sống) nhưng không cho trò chuyện.
fn duong_chat(nguoi: &str) -> String {
    if nguoi.is_empty() { "/ws/mgw/".into() } else { format!("/ws/mgw/?uid={nguoi}") }
}

type LuotThu<'a, T, E = Hong> = Pin<Box<dyn Future<Output = Result<T, E>> + Send + 'a>>;

pub struct GrokWeb {
    cho_phep_loopback: bool,
    goc: String,
    /// Xem [`HAN_DU_LIEU`]; máy giả dùng hạn ngắn.
    han_du_lieu: Duration,
    /// Tài khoản từ cookie quản trị dán tay.
    khai_tay: Mutex<Vec<TaiKhoan>>,
    tt: Mutex<TrangThai>,
}

/// Cookie dán tay thành tài khoản; chuỗi hỏng thì bỏ qua.
fn cookie_tay(ds: &[String]) -> Vec<TaiKhoan> {
    let doc = |(email, chuoi): (String, String)| match doc_phien(&tach_cookie(&chuoi)) {
        Ok((cookie, nguoi)) => Some(TaiKhoan { email, cookie, nguoi }),
        Err(e) => {
            tracing::warn!(module = ID, ly_do = e, "bỏ qua một cookie dán tay");
            None
        }
    };
    danh_ma_cookie(ds).into_iter().filter_map(doc).collect()
}

fn tach_cookie(chuoi: &str) -> Map<String, Value> {
    tach_tat_ca_cookie(chuoi).into_iter().map(|(k, v)| (k, v.into())).collect()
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
    // Phiên chỉ được gửi tới grok.com; địa chỉ khác chỉ dành cho kiểm thử trên chính máy này.
    let thu = cong_khai["goc_thu"].as_str().filter(|g| {
        cau_hinh.cho_phep_loopback && reqwest::Url::parse(g).is_ok_and(|u| u.host_str() == Some("127.0.0.1"))
    });
    let khai_tay = cookie_tay(&ds_cookie(bi_mat.get("tai_khoan")));
    let g = GrokWeb {
        cho_phep_loopback: cau_hinh.cho_phep_loopback,
        goc: thu.unwrap_or(GOC).to_string(),
        han_du_lieu: if thu.is_some() { Duration::from_secs(1) } else { HAN_DU_LIEU },
        khai_tay: Mutex::new(khai_tay),
        tt: Mutex::default(),
    };
    g.nap_phien(bi_mat["phien_dang_nhap_tu_dong"].as_object().unwrap_or(&Map::new()));
    so.dang_ky(Arc::new(g));
}

/// Tên model → các chế độ thử lần lượt. «auto»: hết lượt «fast» ở mọi tài khoản thì sang chế độ «auto» của Grok, có hạn mức riêng.
/// Tên khác gửi nguyên cho Grok, để chế độ mới của họ dùng được ngay mà không phải sửa mã.
fn che_do(than: &Value) -> Result<(String, Vec<&str>), LoiApi> {
    let model = than["model"].as_str().unwrap_or("");
    let ten = model.strip_prefix("grok/").unwrap_or(model);
    if matches!(ten, "" | "auto") {
        return Ok(("grok/auto".into(), vec!["fast", "auto"]));
    }
    if ten.len() > 64 || !ten.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.')) {
        return Err(loi_400("Tên model Grok chỉ gồm chữ không dấu, số và các dấu «-», «_», «.»."));
    }
    Ok((format!("grok/{ten}"), vec![ten]))
}

impl GrokWeb {
    /// Khoá này luôn lấy TRƯỚC `khoa_tt`.
    fn khoa_khai_tay(&self) -> MutexGuard<'_, Vec<TaiKhoan>> {
        self.khai_tay.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Thay toàn bộ tài khoản; tài khoản giữ nguyên cookie thì giữ nguyên trạng thái.
    fn dat_tai_khoan(&self, moi: Vec<TaiKhoan>) {
        let mut tt = self.khoa_tt();
        let bo: Vec<String> = tt.ds.iter().filter(|t| !moi.iter().any(|m| m.email == t.email)).map(|t| t.email.clone()).collect();
        for e in bo {
            tt.be.go(&e);
            tt.ds.retain(|t| t.email != e);
        }
        for tk in moi {
            if let Some(t) = tt.ds.iter_mut().find(|t| t.email == tk.email) {
                if t.cookie != tk.cookie {
                    let email = tk.email.clone();
                    *t = tk;
                    tt.be.xu_ly_xong(&email);
                }
            } else if tt.be.them_email(&tk.email).is_ok() {
                tt.ds.push(tk);
            } else {
                tracing::warn!(module = ID, "đã đủ tài khoản, phiên này không được dùng");
            }
        }
    }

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

    fn tai_khoan_duoc_dung(&self, email: &str) -> Option<TaiKhoan> {
        let tt = self.khoa_tt();
        if tt.be.dang_tam_dung(email) {
            return None;
        }
        tt.ds.iter().find(|t| t.email == email).cloned()
    }

    /// Chạy `viec` với từng tài khoản tới khi có tài khoản làm được. Lỗi không thuộc về tài khoản thì thử thêm đúng một tài khoản.
    async fn xoay<'a, T>(&self, kn: &str, viec: impl Fn(TaiKhoan) -> LuotThu<'a, Option<T>, (Hong, String)> + Send + Sync) -> Result<T, LoiApi> {
        let mut loi_cuoi = None;
        let mut da_loi_may_chu = false;
        for email in self.ung_vien(kn) {
            let Some(tk) = self.tai_khoan_duoc_dung(&email) else { continue };
            crate::luong_dung::bao_phuc_vu(&email);
            // Lỗi đi cùng cookie thực sự dùng ở lần kết nối thất bại.
            let (e, cookie_cu) = match viec(tk).await {
                Ok(Some(v)) => return Ok(v),
                Ok(None) => continue,
                Err(e) => e,
            };
            tracing::warn!(module = ID, tinh_nang = kn, loi = ?e, "tài khoản không làm được lượt này");
            let (loi, ly_do) = phan_loai(&e);
            if let Some(l) = ly_do {
                // Cookie vừa được thay (đăng nhập lại) thì lỗi của phiên cũ không ghi đè trạng thái mới.
                let mut tt = self.khoa_tt();
                if !tt.ds.iter().any(|t| t.email == email && t.cookie == cookie_cu) {
                    loi_cuoi = Some(loi);
                    continue;
                }
                tt.be.bao_loi(&email, l, kn, None, bay_gio());
                drop(tt);
                loi_cuoi = Some(if loi.ma == 503 { self.loi_het_tai_khoan(kn) } else { loi });
                continue;
            }
            let dung = matches!(e, Hong::KiemDuyet | Hong::DaGui(_));
            loi_cuoi = Some(loi);
            if dung || std::mem::replace(&mut da_loi_may_chu, true) {
                break;
            }
        }
        if self.khoa_tt().be.tat_ca_tam_dung() {
            return Err(self.loi_het_tai_khoan(kn));
        }
        Err(loi_cuoi.unwrap_or_else(|| self.loi_het_tai_khoan(kn)))
    }

    async fn mo(&self, than: &Value) -> Result<(String, Luot), LoiApi> {
        let (model, ds) = che_do(than)?;
        let loi_nhan = doc_loi_nhan(than, TEN)?;
        {
            let tt = self.khoa_tt();
            if !tt.ds.is_empty() && tt.ds.iter().all(|t| t.nguoi.is_empty()) {
                let tin = format!("{TEN}: chưa biết mã người dùng nên chỉ vẽ được. Liên kết Grok CLI cho cùng email rồi dán lại phiên web.");
                return Err(LoiApi::new(503, tin, Some("api_error"), Some("no_account_available")));
            }
        }
        let mut loi = None;
        for cd in ds {
            let kq = self
                .xoay(cd, |tk| {
                    let loi_nhan = &loi_nhan;
                    Box::pin(async move {
                        if tk.nguoi.is_empty() || self.khoa_tt().be.dang_tam_dung(&tk.email) {
                            return Ok(None);
                        }
                        let ws = Ws::mo(&self.goc, self.cho_phep_loopback, &duong_chat(&tk.nguoi), &tk.cookie)
                            .await.map_err(|e| (e, tk.cookie.clone()))?;
                        if self.khoa_tt().be.dang_tam_dung(&tk.email) {
                            return Ok(None);
                        }
                        Luot::bat_dau(ws, cd, loi_nhan, self.han_du_lieu).await.map(Some).map_err(|e| (e, tk.cookie))
                    })
                })
                .await;
            match kq {
                Ok(l) => return Ok((model, l)),
                Err(e) if e.ma == 429 => loi = Some(e),
                // Lượt trước đã khoá hạn mức: câu trả lời là «hết tài khoản», chế độ sau có thể còn.
                Err(e) if e.ma == 503 => loi = loi.or(Some(e)),
                Err(e) => return Err(e),
            }
        }
        if self.khoa_tt().be.tat_ca_tam_dung() {
            return Err(self.loi_het_tai_khoan("fast"));
        }
        Err(loi.unwrap_or_else(|| self.loi_het_tai_khoan("fast")))
    }

    async fn tao_anh(&self, than: &Value) -> Result<PhanHoiTho, LoiApi> {
        let yc = yeu_cau::tu_json(than, TIEN_TO, TIEN_TO)?;
        let yc = &yc;
        let anh = self
            .xoay(ANH, |tk| {
                Box::pin(async move {
                    // Mỗi lần mở kết nối, kể cả lần vẽ bản thường, đều đọc lại trạng thái và cookie.
                    for net in [true, false] {
                        let Some(hien_tai) = self.tai_khoan_duoc_dung(&tk.email) else { return Ok(None) };
                        let ws = Ws::mo(&self.goc, self.cho_phep_loopback, "/ws/imagine/listen", &hien_tai.cookie)
                            .await.map_err(|e| (e, hien_tai.cookie.clone()))?;
                        if self.khoa_tt().be.dang_tam_dung(&tk.email) {
                            return Ok(None);
                        }
                        match ve(ws, yc, net, self.han_du_lieu).await {
                            Err(Hong::HetLuot) if net => continue,
                            kq => return kq.map(Some).map_err(|e| (e, hien_tai.cookie)),
                        }
                    }
                    Ok(None)
                })
            })
            .await?;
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

impl NhaCungCapChat for GrokWeb {
    fn dat_tam_dung(&self, email: &std::collections::BTreeSet<String>) {
        self.khoa_tt().be.dat_tam_dung_email(email);
    }

    fn id(&self) -> &str {
        ID
    }

    fn ten(&self) -> &str {
        "Grok Web (grok.com)"
    }

    fn tien_to(&self) -> &str {
        TIEN_TO
    }

    fn cung_cap(&self) -> Vec<String> {
        vec!["chat".into(), ANH.into()]
    }

    /// Danh sách model của grok.com nằm sau Cloudflare nên không hỏi được: chỉ khai những tên tài khoản miễn phí dùng được.
    fn danh_sach_models(&self) -> Vec<ThongTinModel> {
        let tt = self.khoa_tt();
        if tt.ds.is_empty() {
            return Vec::new();
        }
        let m = |id: &str, nhan: &str, kn: &str| ThongTinModel { id: id.into(), nhan: Some(nhan.into()), kha_nang: vec![kn.into()], muc: vec![] };
        // Phiên thiếu mã người dùng chỉ vẽ được: không công bố model chat sẽ luôn trả 503.
        if tt.ds.iter().all(|t| t.nguoi.is_empty()) {
            return vec![m("grok/imagine", "Grok Imagine", ANH)];
        }
        vec![m("grok/auto", "Grok", "chat"), m("grok/fast", "Grok (nhanh)", "chat"), m("grok/imagine", "Grok Imagine", ANH)]
    }

    fn chat<'a>(&'a self, than: &'a Value, stream: bool) -> BoxFutureChat<'a> {
        Box::pin(async move {
            let (model, mut l) = self.mo(than).await?;
            let mut chu = String::new();
            while let Some(c) = l.ke().await.map_err(|e| phan_loai(&e).0)? {
                chu.push_str(&c);
            }
            let (id, luc) = (format!("chatcmpl-{}", ma_ngau_nhien()), bay_gio());
            if stream {
                let dau = khuc(&id, luc, &model, &json!({"role": "assistant", "content": chu}), None);
                let cuoi = khuc(&id, luc, &model, &json!({}), Some("stop"));
                return Ok(PhanHoiChat::Sse(vec![format!("{dau}{cuoi}data: [DONE]\n\n").into_bytes()]));
            }
            let tron = json!({
                "id": id, "object": "chat.completion", "created": luc, "model": model,
                "choices": [{"index": 0, "message": {"role": "assistant", "content": chu}, "finish_reason": "stop"}],
                // Grok web không báo số token.
                "usage": null
            });
            Ok(PhanHoiChat::Json(tron.to_string().into_bytes()))
        })
    }

    fn chat_luong<'a>(&'a self, than: &'a Value) -> BoxFutureLuong<'a> {
        Box::pin(async move {
            let (model, l) = self.mo(than).await?;
            let (id, luc) = (format!("chatcmpl-{}", ma_ngau_nhien()), bay_gio());
            Ok(KetQuaLuong::Luong(Box::pin(futures_util::stream::unfold(Some((l, true)), move |tt| {
                let (id, model) = (id.clone(), model.clone());
                async move {
                    let (mut l, dau) = tt?;
                    Some(match l.ke().await {
                        Ok(Some(chu)) => {
                            let d = if dau { json!({"role": "assistant", "content": chu}) } else { json!({"content": chu}) };
                            (Ok(khuc(&id, luc, &model, &d, None).into()), Some((l, false)))
                        }
                        Ok(None) => (Ok(format!("{}data: [DONE]\n\n", khuc(&id, luc, &model, &json!({}), Some("stop"))).into()), None),
                        Err(e) => {
                            tracing::warn!(module = ID, loi = ?e, "stream chat dừng sớm");
                            let loi = phan_loai(&e).0;
                            let v = json!({"error": {"message": loi.thong_diep, "type": loi.loai, "code": loi.code}});
                            (Ok(format!("data: {v}\n\n").into()), None)
                        }
                    })
                }
            }))))
        })
    }

    fn goi_kha_nang<'a>(&'a self, _kha_nang: &'a str, than: &'a Value) -> BoxFutureTho<'a> {
        Box::pin(self.tao_anh(than))
    }

    fn nap_phien(&self, phien: &Map<String, Value>) {
        let mut moi: Vec<(u64, TaiKhoan)> = Vec::new();
        for (email, p) in phien {
            let Some(c) = p["du_lieu"]["cookies"].as_object() else { continue };
            match doc_phien(c) {
                Ok((cookie, nguoi)) => {
                    let luc = p["luc_dau"].as_u64().or_else(|| p["luc"].as_u64()).unwrap_or(0);
                    moi.push((luc, TaiKhoan { email: email.clone(), cookie, nguoi }));
                }
                Err(e) => tracing::warn!(module = ID, ly_do = e, "bỏ qua một phiên đã lưu"),
            }
        }
        moi.sort_by_key(|(luc, _)| *luc);
        let tay = self.khoa_khai_tay();
        self.dat_tai_khoan(moi.into_iter().map(|(_, t)| t).chain(tay.iter().cloned()).collect());
    }

    fn phien_hong(&self) -> Vec<String> {
        let tay = self.khoa_khai_tay();
        let ds = self.khoa_tt().be.trang_thai(ANH, bay_gio());
        ds.into_iter()
            .filter(|s| s.ly_do == Some(LyDo::CanDangNhapLai) && !tay.iter().any(|t| t.email == s.id))
            .map(|s| s.id)
            .collect()
    }

    fn truong_cookie(&self) -> Option<&'static str> {
        Some("tai_khoan")
    }

    fn kiem_cookie<'a>(&'a self, cookie: &'a str) -> crate::module_rust::BoxFuture<'a, Result<(), String>> {
        Box::pin(async move { self.kiem_phien(&json!({"cookies": tach_cookie(cookie)})).await.map_err(|e| e.cau) })
    }

    fn nap_cookie(&self, ds: &[String]) {
        let mut tay = self.khoa_khai_tay();
        let mut moi: Vec<TaiKhoan> = self.khoa_tt().ds.iter().filter(|t| !tay.iter().any(|m| m.email == t.email)).cloned().collect();
        *tay = cookie_tay(ds);
        moi.extend(tay.iter().cloned());
        self.dat_tai_khoan(moi);
    }

    fn kiem_phien<'a>(&'a self, du_lieu: &'a Value) -> crate::module_rust::BoxFuture<'a, Result<(), crate::nha_cung_cap::LoiPhien>> {
        Box::pin(async move {
            let (cookie, nguoi) = doc_phien(du_lieu["cookies"].as_object().unwrap_or(&Map::new()))?;
            let thu = async {
                let mut ws = Ws::mo(&self.goc, self.cho_phep_loopback, &duong_chat(&nguoi), &cookie).await?;
                if !nguoi.is_empty() {
                    Luot::mo_phien(&mut ws, "fast", self.han_du_lieu.min(HAN_MO)).await?;
                }
                Ok(())
            };
            match thu.await {
                Ok(()) => Ok(()),
                Err(Hong::SaiNguoi) => Err("Phiên này là của một tài khoản khác. Đăng xuất rồi vào đúng tài khoản này.".into()),
                Err(Hong::Phien) => Err("Grok không nhận phiên này. Đăng nhập lại rồi thử tiếp.".into()),
                Err(e) => Err(crate::nha_cung_cap::LoiPhien { cau: phan_loai(&e).0.thong_diep, tam_thoi: true }),
            }
        })
    }

    fn dang_dung(&self) -> bool {
        !self.khoa_tt().ds.is_empty()
    }

    fn vai_tro(&self, email: &str) -> Option<&'static str> {
        self.khoa_tt().be.vai_tro("fast", email, bay_gio())
    }

    fn nghi(&self, email: &str) -> Vec<NghiViec> {
        // Hạn mức ở đây tính theo chế độ trả lời; chế độ mặc định chính là việc trò chuyện.
        let mut ds = self.khoa_tt().be.nghi(email, bay_gio());
        ds.iter_mut().filter(|n| n.viec == "fast").for_each(|n| n.viec = "chat".into());
        ds
    }

    fn trang_thai_suc_khoe(&self) -> Option<Value> {
        let ds: Vec<Value> = self
            .khoa_tt()
            .be
            .trang_thai("fast", bay_gio())
            .into_iter()
            .map(|s| {
                json!({
                    "thu_tu": s.thu_tu,
                    "vai_tro": s.vai_tro.ma(),
                    "ly_do": s.ly_do.map(LyDo::thong_diep),
                    "hoi_luc": s.het_luc,
                })
            })
            .collect();
        Some(json!({"tai_khoan": ds}))
    }
}
