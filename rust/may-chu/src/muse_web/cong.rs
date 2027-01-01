//! Một kết nối tới máy ảo Muse của tài khoản: đổi cookie lấy token qua HTTPS, rồi WebSocket mã hoá Noise mang các lời gọi kiểu HTTP.

use std::net::SocketAddr;
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use reqwest::Method;
use rustls::pki_types::ServerName;
use rustls::{ClientConfig, RootCertStore};
use serde_json::{Value, json};
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::net::TcpStream;
use tokio::time::timeout;
use tokio_rustls::TlsConnector;
use tokio_tungstenite::WebSocketStream;
use tokio_tungstenite::tungstenite::Message;

use super::khung::{Ghep, Tin, yeu_cau};
use super::noise::{BatTay, MatMa, TIN_TOI_DA};
use super::{GOC, TEN};
use crate::chuyen_tiep_openai::ket_noi_ghim;
use crate::ssrf::kiem_va_phan_giai_url;
use crate::tuyen::doc_phan_hoi_co_tran;

const CONG: &str = "https://hatch.metaaivm.com";
const HAN_BAT_TAY: Duration = Duration::from_secs(20);
const HAN_HOI: Duration = Duration::from_secs(30);
const TRAN_THAN: usize = 25 * 1024 * 1024;
const UA: &str = concat!("web2api/", env!("CARGO_PKG_VERSION"));

/// Vì sao một bước với muse.ai hỏng. Không mang nội dung phản hồi, chỉ mang cấu trúc.
#[derive(Debug, PartialEq, Eq)]
pub enum Hong {
    /// Cookie không còn được nhận.
    Phien,
    /// Meta đòi chủ tài khoản kiểm tra tài khoản.
    CanXacMinh,
    HetGio,
    /// Có bấy nhiêu tin tới mà không nhận ra kiểu.
    TinLa(usize),
    /// Đang gửi thì máy ảo ngừng nhận: không biết lời nhắn đã tới hay chưa.
    GuiDo,
    /// Mã HTTP khác 2xx, kèm tên bước.
    Ma(u16, &'static str),
    KetNoi(&'static str),
    /// Câu trả lời không đúng dạng đã biết.
    Dang(&'static str),
    /// Trợ lý trả lời xong mà không có ảnh.
    KhongAnh,
}

pub(crate) trait Day: AsyncRead + AsyncWrite + Unpin + Send {}
impl<T: AsyncRead + AsyncWrite + Unpin + Send> Day for T {}

pub struct Cong {
    pub(super) vm_id: String,
    ws: WebSocketStream<Box<dyn Day>>,
    gui: MatMa,
    nhan: MatMa,
    ghep: Ghep,
    luong: u64,
    /// Luồng gửi lời nhắn, đọc phản hồi xen với lịch sử.
    luong_gui: Option<u64>,
}

fn chuoi_id(v: &Value) -> Option<String> {
    v.as_str().filter(|s| !s.is_empty() && s.len() <= 128 && s.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_".contains(&b))).map(str::to_string)
}

fn chuoi(v: &Value) -> Option<&str> {
    v.as_str().filter(|s| !s.trim().is_empty())
}

struct Web<'a> {
    client: reqwest::Client,
    goc: String,
    cookie: &'a str,
}

impl Web<'_> {
    async fn goi(&self, pt: Method, duong: &'static str, token: Option<&str>, than: Option<Value>) -> Result<Value, Hong> {
        let mut rb = self
            .client
            .request(pt, format!("{}{duong}", self.goc))
            .header("Cookie", self.cookie)
            .header("User-Agent", UA)
            .header("Accept", "application/json")
            .header("Content-Type", "application/json")
            .header("Origin", GOC)
            .header("Referer", format!("{GOC}/"))
            // muse.ai chặn lời gọi ghi không khai đủ ba dòng cùng nguồn (đo 23/12/2026: thiếu một dòng là 403 dù phiên còn sống).
            .header("Sec-Fetch-Site", "same-origin")
            .header("Sec-Fetch-Mode", "cors")
            .header("Sec-Fetch-Dest", "empty");
        if let Some(t) = token {
            rb = rb.bearer_auth(t);
        }
        rb = rb.body(than.map_or_else(String::new, |t| t.to_string()));
        let resp = rb.send().await.map_err(|e| if e.is_timeout() { Hong::HetGio } else { Hong::KetNoi(duong) })?;
        let ma = resp.status().as_u16();
        let raw = doc_phan_hoi_co_tran(resp, 1024 * 1024, 1.0, TEN).await.map_err(|_| Hong::KetNoi(duong))?;
        let v = serde_json::from_slice::<Value>(&raw).unwrap_or(Value::Null);
        match ma {
            200..=299 => Ok(v),
            401 => Err(Hong::Phien),
            403 if v["type"] == "checkpointRequired" => Err(Hong::CanXacMinh),
            _ => Err(Hong::Ma(ma, duong)),
        }
    }
}

pub(crate) fn tls() -> TlsConnector {
    static CH: OnceLock<Arc<ClientConfig>> = OnceLock::new();
    let ch = CH.get_or_init(|| {
        let goc = RootCertStore { roots: webpki_roots::TLS_SERVER_ROOTS.to_vec() };
        let nha = Arc::new(rustls::crypto::ring::default_provider());
        let b = ClientConfig::builder_with_provider(nha).with_safe_default_protocol_versions().expect("ring có TLS 1.2 và 1.3");
        Arc::new(b.with_root_certificates(goc).with_no_client_auth())
    });
    TlsConnector::from(Arc::clone(ch))
}

/// `goc` là [`GOC`], trừ khi kiểm thử với máy giả trên chính máy này (khi đó cổng Noise cũng nằm ở `goc`).
pub async fn mo(goc: &str, cho_phep_loopback: bool, cookie: &str) -> Result<Cong, Hong> {
    let ket = |_| Hong::KetNoi("muse.ai");
    let (client, dich) = ket_noi_ghim(goc, TEN, cho_phep_loopback, HAN_BAT_TAY, false).await.map_err(ket)?;
    let web = Web { client, goc: dich, cookie };
    let phien = web.goi(Method::GET, "/api/session", None, None).await?;
    let vm = chuoi_id(&phien["vm_id"]).ok_or(Hong::Dang("tài khoản chưa có máy ảo Muse; mở muse.ai một lần rồi thử lại"))?;
    let v = web.goi(Method::POST, "/api/auth/check", None, None).await?;
    let truy_cap = chuoi(&v["access_token"]).ok_or(Hong::Dang("muse.ai không trả token truy cập"))?;
    let than = json!({"vmAddress": format!("wss://{vm}.metaaivm.com/"), "vmName": vm});
    let v = web.goi(Method::POST, "/api/hatch/token", Some(truy_cap), Some(than)).await?;
    let token = chuoi(&v["token"]).ok_or(Hong::Dang("muse.ai không trả token máy ảo"))?;
    let cong = if goc == GOC { CONG } else { goc };
    timeout(HAN_BAT_TAY, bat_tay(cong, cho_phep_loopback, &vm, token)).await.map_err(|_| Hong::HetGio)?
}

async fn bat_tay(cong: &str, cho_phep_loopback: bool, vm: &str, token: &str) -> Result<Cong, Hong> {
    const BUOC: &str = "cổng máy ảo";
    let ket = || Hong::KetNoi(BUOC);
    let (mut url, host, port, ip) = kiem_va_phan_giai_url(cong, cho_phep_loopback).await.map_err(|_| ket())?;
    let tcp = TcpStream::connect(SocketAddr::new(ip, port)).await.map_err(|_| ket())?;
    let day: Box<dyn Day> = if url.scheme() == "https" {
        let ten = ServerName::try_from(host).map_err(|_| ket())?;
        Box::new(tls().connect(ten, tcp).await.map_err(|_| ket())?)
    } else {
        Box::new(tcp)
    };
    let ws_scheme = if url.scheme() == "https" { "wss" } else { "ws" };
    url.set_path("/v1/noise");
    url.query_pairs_mut().append_pair("vm_id", vm).append_pair("auth_token", token);
    let dich = format!("{ws_scheme}{}", &url.as_str()[url.scheme().len()..]);
    let (ws, _) = tokio_tungstenite::client_async(dich, day).await.map_err(|e| match e {
        tokio_tungstenite::tungstenite::Error::Http(r) => Hong::Ma(r.status().as_u16(), BUOC),
        _ => ket(),
    })?;
    let (bt, tin1) = BatTay::bat_dau();
    let mut ws = ws;
    ws.send(Message::binary(tin1)).await.map_err(|_| ket())?;
    let tin2 = nhan(&mut ws).await?;
    let (tin3, gui, nhan) = bt.ket_thuc(&tin2).map_err(|_| Hong::KetNoi("bắt tay mã hoá"))?;
    ws.send(Message::binary(tin3)).await.map_err(|_| ket())?;
    Ok(Cong { vm_id: vm.to_string(), ws, gui, nhan, ghep: Ghep::default(), luong: 1, luong_gui: None })
}

async fn nhan(ws: &mut WebSocketStream<Box<dyn Day>>) -> Result<Vec<u8>, Hong> {
    loop {
        match ws.next().await {
            Some(Ok(Message::Binary(b))) => return Ok(b.to_vec()),
            Some(Ok(Message::Close(_)) | Err(_)) | None => return Err(Hong::KetNoi("cổng máy ảo")),
            Some(Ok(_)) => {}
        }
    }
}

impl Cong {
    /// Gửi một yêu cầu, trả số luồng. Không chờ trả lời. `han` là hạn cho TỪNG tin mã hoá: máy ảo giữ kết nối mà ngừng đọc thì thôi,
    /// còn đường truyền chậm mà vẫn nhích thì không bị cắt.
    pub async fn gui(&mut self, dong_tu: &str, duong: &str, than: Option<&Value>, han: Duration) -> Result<u64, Hong> {
        let luong = self.luong;
        self.luong += 1;
        let than = than.map(|t| t.to_string().into_bytes());
        for m in yeu_cau(luong, dong_tu, duong, than.as_deref()) {
            debug_assert!(m.len() <= TIN_TOI_DA);
            let kin = self.gui.ma_hoa(&m).map_err(|_| Hong::KetNoi("mã hoá"))?;
            timeout(han, self.ws.send(Message::binary(kin))).await.map_err(|_| Hong::GuiDo)?.map_err(|_| Hong::KetNoi("cổng máy ảo"))?;
        }
        if dong_tu == "POST" && duong == "/chat/stream" {
            self.luong_gui = Some(luong);
        }
        Ok(luong)
    }

    /// Gọi `GET` và đọc trọn câu trả lời JSON, đồng thời nhận lỗi của lời nhắn đã gửi.
    pub async fn hoi(&mut self, duong: &str) -> Result<Value, Hong> {
        timeout(HAN_HOI, self.hoi_khong_han(duong)).await.map_err(|_| Hong::HetGio)?
    }

    /// Tải nguyên một tệp trong máy ảo.
    pub async fn tai(&mut self, duong: &str) -> Result<Vec<u8>, Hong> {
        timeout(HAN_HOI, self.lay(duong)).await.map_err(|_| Hong::HetGio)?
    }

    async fn hoi_khong_han(&mut self, duong: &str) -> Result<Value, Hong> {
        let du = self.lay(duong).await?;
        let v: Value = serde_json::from_slice(&du).map_err(|_| Hong::Dang("Muse trả lời không phải JSON"))?;
        if v["ok"] == false {
            return Err(Hong::Dang("Muse báo yêu cầu không hợp lệ"));
        }
        Ok(match v.get("result") {
            Some(r) => r.clone(),
            None => v,
        })
    }

    async fn lay(&mut self, duong: &str) -> Result<Vec<u8>, Hong> {
        let luong = self.gui("GET", duong, None, HAN_HOI).await.map_err(|e| if e == Hong::GuiDo { Hong::HetGio } else { e })?;
        let (mut ma, mut du) = (None, Vec::new());
        loop {
            let kin = nhan(&mut self.ws).await?;
            let ro = self.nhan.giai_ma(&kin).map_err(|_| Hong::KetNoi("giải mã"))?;
            let tin = self.ghep.nap(&ro).map_err(|()| Hong::Dang("khung tin của Muse không đọc được"))?;
            let Some((so, tin)) = tin else { continue };
            if Some(so) == self.luong_gui {
                // Luồng gửi bị đóng ngang không cho biết lời nhắn đã tới hay chưa: vẫn chờ câu trả lời trong lịch sử.
                let Tin::Than { trang_thai, het, .. } = tin else {
                    self.luong_gui = None;
                    continue;
                };
                match trang_thai {
                    Some(401) => return Err(Hong::Phien),
                    Some(m) if !(200..=299).contains(&m) => return Err(Hong::Ma(m, "/chat/stream")),
                    _ => {}
                }
                if het {
                    self.luong_gui = None;
                }
                continue;
            }
            if so != luong {
                continue;
            }
            let Tin::Than { trang_thai, than, het } = tin else { return Err(Hong::KetNoi("máy ảo huỷ yêu cầu")) };
            ma = ma.or(trang_thai);
            if du.len() + than.len() > TRAN_THAN {
                return Err(Hong::Dang("câu trả lời của Muse quá lớn"));
            }
            du.extend(than);
            if het {
                break;
            }
        }
        match ma {
            Some(200..=299) => Ok(du),
            Some(401) => Err(Hong::Phien),
            Some(m) => Err(Hong::Ma(m, "máy ảo")),
            None => Err(Hong::Dang("Muse trả lời thiếu trạng thái")),
        }
    }
}
