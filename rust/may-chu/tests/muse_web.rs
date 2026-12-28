#![forbid(unsafe_code)]
//! Muse web: đăng nhập tự động xong là chat được ngay. Máy đăng nhập, muse.ai và máy ảo đều GIẢ và chung một cổng; phía máy ảo
//! dùng thư viện `snow` để bắt tay, nên mã hoá được đối chiếu với một bản Noise độc lập.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::body::{Body, Bytes, to_bytes};
use axum::extract::State;
use axum::http::{HeaderMap, Request, StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use axum::{Json, Router};
use futures_util::{SinkExt, StreamExt};
use may_chu::cau_hinh::CauHinh;
use may_chu::kho_web::bam_sha256;
use may_chu::{AppState, tao_router};
use serde_json::{Value, json};
use tokio::net::{TcpListener, TcpStream};
use tokio_tungstenite::tungstenite::Message;
use tower::ServiceExt;

const KHOA_QT: &str = "khoa-quan-tri-gia-muse-0001";

/// Ảnh PNG giả: đủ byte đầu tệp để nhận ra kiểu.
const ANH: &[u8] = b"\x89PNG\r\n\x1a\ngia";

struct Tam(PathBuf);

impl Tam {
    fn tao() -> Self {
        static DEM: AtomicU64 = AtomicU64::new(0);
        let so = DEM.fetch_add(1, Ordering::Relaxed);
        let p = std::env::temp_dir().join(format!("w2a-muse-{}-{so}", std::process::id()));
        fs::create_dir_all(p.join("bi_mat")).expect("tạo thư mục");
        Self(p)
    }

    fn ghi(&self, ten: &str, v: &Value) {
        let p = self.0.join(ten);
        fs::create_dir_all(p.parent().expect("cha")).expect("tạo thư mục");
        fs::write(&p, v.to_string()).expect("ghi");
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&p, fs::Permissions::from_mode(0o600)).expect("quyền");
    }
}

impl Drop for Tam {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

// ── Protobuf tối thiểu của máy ảo giả ──

fn vi(mut v: u64) -> Vec<u8> {
    let mut r = vec![];
    while v > 127 {
        r.push(v as u8 | 128);
        v >>= 7;
    }
    r.push(v as u8);
    r
}

fn f_so(t: u64, v: u64) -> Vec<u8> {
    [vi(t * 8), vi(v)].concat()
}

fn f_b(t: u64, v: &[u8]) -> Vec<u8> {
    [vi(t * 8 + 2), vi(v.len() as u64), v.to_vec()].concat()
}

/// (trường, số, byte)
fn tach(mut b: &[u8]) -> Vec<(u64, u64, Vec<u8>)> {
    fn doc(b: &mut &[u8]) -> u64 {
        let (mut v, mut i) = (0, 0);
        loop {
            let x = b[0];
            *b = &b[1..];
            v |= u64::from(x & 127) << i;
            i += 7;
            if x < 128 {
                return v;
            }
        }
    }
    let mut r = vec![];
    while !b.is_empty() {
        let t = doc(&mut b);
        let v = doc(&mut b);
        if t % 8 == 2 {
            r.push((t / 8, 0, b[..v as usize].to_vec()));
            b = &b[v as usize..];
        } else {
            r.push((t / 8, v, vec![]));
        }
    }
    r
}

fn truong(ds: &[(u64, u64, Vec<u8>)], t: u64) -> Vec<u8> {
    ds.iter().find(|x| x.0 == t).map(|x| x.2.clone()).unwrap_or_default()
}

fn so(ds: &[(u64, u64, Vec<u8>)], t: u64) -> u64 {
    ds.iter().find(|x| x.0 == t).map_or(0, |x| x.1)
}

/// Lời dặn đứng đầu mọi lời nhắn chat gửi Muse; máy giả bỏ qua khi chọn kịch bản, test so nguyên văn thì cộng lại.
const DOC_LAP: &str = "[Cuộc trò chuyện độc lập. Toàn bộ ngữ cảnh nằm trong tin này: không dùng và không nhắc tới tin nhắn, tệp hay trí nhớ nào trước đó.]";

// ── Máy giả ──

#[derive(Clone)]
enum Kieu {
    /// Trả lời dần: mỗi phần tử là bản đầy đủ hơn của cùng một tin.
    TraLoi(Vec<String>),
    /// Như `TraLoi`, rồi một lần hỏi sau bản cuối thì tin mang `status = completed` — đúng thứ tự đo trên Muse thật 25/12/2026
    /// (chữ đủ trước, cờ xong tới sau).
    TraLoiXong(Vec<String>),
    /// Nhắn một câu trước, rồi gửi ảnh ở tin sau.
    Ve,
    /// Nhận lời nhắn rồi ngắt kết nối.
    Ngat,
    /// Trả lời lần hỏi lấy mốc rồi giữ kết nối mà không đọc gì nữa.
    NgungDoc,
    /// `/api/auth/check` trả mã này kèm thân này.
    TuChoi(u16, Value),
    /// Lịch sử trò chuyện CHUNG của tài khoản, sống qua các kết nối (Muse thật chỉ có một cuộc trò chuyện chính): mỗi lời nhắn
    /// chạy một kịch bản theo THỜI GIAN kể từ lúc gửi, không theo số lần hỏi. Kịch bản: lời nhắn → các bước (chờ ms, chữ, đã xong?).
    Chung(Arc<dyn Fn(&str) -> Vec<(u64, String, bool)> + Send + Sync>),
}

/// Lịch sử một tài khoản của kiểu `Chung`. Tin trợ lý cùng `message_id` được cập nhật tại chỗ (mang `seq` mới), như máy thật.
#[derive(Default)]
struct Chung {
    sk: Vec<Value>,
    seq: u64,
}

impl Chung {
    fn them(&mut self, ten: &str, payload: Value) {
        self.seq += 1;
        let ma = payload["message_id"].clone();
        if ten == "message.assistant" {
            self.sk.retain(|e| e["event_name"] != ten || e["payload"]["message_id"] != ma);
        }
        self.sk.push(json!({"event_name": ten, "seq": self.seq, "payload": payload}));
    }
}

#[derive(Clone, Default)]
struct Gia {
    /// Giá trị cookie `hatch_sess` → cách cư xử. Không có → 401.
    kieu: Arc<Mutex<HashMap<String, Kieu>>>,
    web: Arc<Mutex<Vec<(String, HeaderMap, Value)>>>,
    /// Lời nhắn máy ảo nhận được, kèm tên tài khoản.
    nhan: Arc<Mutex<Vec<(String, Value)>>>,
    /// Báo khi máy ảo đã nhận lời nhắn.
    bao_nhan: Arc<tokio::sync::Notify>,
    /// Số lần máy ảo bị hỏi lịch sử.
    so_lan_hoi: Arc<std::sync::atomic::AtomicUsize>,
    /// Lúc máy ảo nhận từng lần hỏi lịch sử.
    luc_hoi: Arc<Mutex<Vec<std::time::Instant>>>,
    /// Lịch sử chung theo tài khoản, cho kiểu `Chung`.
    chung: Arc<Mutex<HashMap<String, Chung>>>,
    /// Mỗi lần nhận lời nhắn của kiểu `Chung`: (số lần đã hỏi lịch sử, số tin trợ lý đã xong) ngay lúc đó.
    luc_gui: Arc<Mutex<Vec<(usize, usize)>>>,
}

impl Gia {
    fn dat(&self, tk: &str, k: Kieu) {
        self.kieu.lock().expect("khoá").insert(tk.into(), k);
    }

    fn da_nhan(&self) -> Vec<(String, String)> {
        let g = self.nhan.lock().expect("khoá");
        g.iter().map(|(t, v)| (t.clone(), v["items"][0]["text"].as_str().expect("chữ").to_string())).collect()
    }
}

async fn web(State(g): State<Gia>, uri: Uri, h: HeaderMap, b: Bytes) -> Response {
    let duong = uri.path().to_string();
    let than: Value = serde_json::from_slice(&b).unwrap_or(Value::Null);
    g.web.lock().expect("khoá").push((duong.clone(), h.clone(), than.clone()));
    if let Some(r) = duong.strip_prefix("/v1/muse-web/") {
        return match r.split_once('/') {
            Some((ho_so, "session")) => Json(json!({"profile": ho_so, "email": "ai.do@example.com",
                "cookies": {"hatch_sess": ho_so.split("--").next().unwrap_or(ho_so), "datr": "d1"}})).into_response(),
            _ => Json(json!({"profile": "x", "state": "success"})).into_response(),
        };
    }
    let ck = h.get("cookie").and_then(|c| c.to_str().ok()).unwrap_or("");
    let tk = ck.split("; ").find_map(|c| c.strip_prefix("hatch_sess=")).unwrap_or("").to_string();
    let kieu = g.kieu.lock().expect("khoá").get(&tk).cloned();
    if duong == "/v1/chat/completions" {
        return Json(json!({
            "id": "chatcmpl-gia",
            "object": "chat.completion",
            "created": 1,
            "model": "ke",
            "choices": [{"index": 0, "message": {"role": "assistant", "content": "bước kế"}, "finish_reason": "stop"}]
        })).into_response();
    }
    // Hai phiên khác nhau của cùng tài khoản dùng chung máy ảo và lịch sử.
    let vm = if tk == "a-phu" { "a" } else { tk.as_str() };
    match (duong.as_str(), kieu) {
        (_, None) => (StatusCode::UNAUTHORIZED, Json(json!({"error": "unauthorized"}))).into_response(),
        ("/api/session", _) => Json(json!({"vm_id": format!("vm-{vm}")})).into_response(),
        (_, Some(Kieu::TuChoi(ma, v))) => (StatusCode::from_u16(ma).expect("mã"), Json(v)).into_response(),
        ("/api/auth/check", _) => Json(json!({"access_token": format!("at-{tk}")})).into_response(),
        ("/api/hatch/token", _) => {
            assert_eq!(h["authorization"], format!("Bearer at-{tk}"));
            assert_eq!(than["vmName"], format!("vm-{vm}"));
            Json(json!({"token": format!("vt-{tk}")})).into_response()
        }
        _ => StatusCode::NOT_FOUND.into_response(),
    }
}

/// Câu trả lời chia hai khung (đầu và thân), mỗi khung lại chia mảnh nhỏ để thử phần ghép.
fn khung_tra(luong: u64, than: &[u8]) -> Vec<Vec<u8>> {
    let (a, b) = than.split_at(than.len() / 2);
    let dau = [f_so(1, 200), f_b(3, a)].concat();
    let sau = [f_b(1, b), f_so(2, 1)].concat();
    let mut ra = vec![];
    for (i, k) in [[f_so(1, luong), f_b(3, &dau)].concat(), [f_so(1, luong), f_b(4, &sau)].concat()].iter().enumerate() {
        let tin = f_b(1, k);
        let n = tin.chunks(40).count();
        for (j, m) in tin.chunks(40).enumerate() {
            ra.push([f_so(1, luong * 10 + i as u64 + 1), f_so(2, j as u64), f_so(3, n as u64), f_b(4, m)].concat());
        }
    }
    ra
}

async fn may_ao(g: Gia, tcp: TcpStream) {
    let dia_chi = Arc::new(Mutex::new(String::new()));
    let d = dia_chi.clone();
    #[allow(clippy::result_large_err)]
    let xem = move |r: &tokio_tungstenite::tungstenite::handshake::server::Request, p| {
        *d.lock().expect("khoá") = r.uri().to_string();
        Ok(p)
    };
    let mut ws = tokio_tungstenite::accept_hdr_async(tcp, xem).await.expect("ws");
    let u = dia_chi.lock().expect("khoá").clone();
    let tk = u.strip_prefix("/v1/noise?vm_id=vm-").and_then(|s| s.split_once("&auth_token=vt-")).expect("địa chỉ").0.to_string();
    let kieu = g.kieu.lock().expect("khoá").get(&tk).cloned().expect("tài khoản");

    let mau: snow::params::NoiseParams = "Noise_XX_25519_AESGCM_SHA256".parse().expect("mẫu");
    let khoa = snow::Builder::new(mau.clone()).generate_keypair().expect("khoá").private;
    let mut hs = snow::Builder::new(mau).local_private_key(&khoa).build_responder().expect("bên nhận");
    let mut dem = vec![0; 65535];
    let m1 = ws.next().await.expect("tin 1").expect("tin 1").into_data();
    hs.read_message(&m1, &mut dem).expect("đọc tin 1");
    let n = hs.write_message(&[], &mut dem).expect("viết tin 2");
    ws.send(Message::binary(dem[..n].to_vec())).await.expect("gửi tin 2");
    let m3 = ws.next().await.expect("tin 3").expect("tin 3").into_data();
    hs.read_message(&m3, &mut dem).expect("đọc tin 3");
    let mut mm = hs.into_transport_mode().expect("chuyển sang truyền tin");

    let mut ghep: Vec<u8> = vec![];
    let mut buoc = 0;
    let mut da_hoi = false;
    while let Some(Ok(m)) = ws.next().await {
        let Message::Binary(m) = m else { break };
        let n = mm.read_message(&m, &mut dem).expect("giải mã");
        let ngoai = tach(&dem[..n]);
        ghep.extend(truong(&ngoai, 4));
        if so(&ngoai, 2) + 1 < so(&ngoai, 3) {
            continue;
        }
        let khung = tach(&truong(&tach(&std::mem::take(&mut ghep)), 2));
        let (luong, yc) = (so(&khung, 1), tach(&truong(&khung, 2)));
        let duong = String::from_utf8(truong(&yc, 2)).expect("đường");
        let ra = if duong == "/chat/stream" {
            assert_eq!(truong(&yc, 1), b"POST");
            let v: Value = serde_json::from_slice(&truong(&yc, 4)).expect("json");
            g.nhan.lock().expect("khoá").push((tk.clone(), v.clone()));
            g.bao_nhan.notify_waiters();
            da_hoi = true;
            if matches!(kieu, Kieu::Ngat) {
                return;
            }
            if let Kieu::Chung(kich_ban) = &kieu {
                let chu = v["items"][0]["text"].as_str().expect("chữ").to_string();
                let ma = {
                    let mut ds = g.chung.lock().expect("khoá");
                    let c = ds.entry(tk.clone()).or_default();
                    let xong = c.sk.iter().filter(|e| e["event_name"] == "message.assistant" && e["payload"]["status"] == "completed").count();
                    g.luc_gui.lock().expect("khoá").push((g.so_lan_hoi.load(Ordering::SeqCst), xong));
                    c.them("message.user", json!({"message_id": format!("u{}", c.seq + 1), "content": chu}));
                    format!("m{}", c.seq)
                };
                // Kịch bản chọn theo lời khách; lời dặn độc lập đứng đầu không tính vào.
                let loi_khach = chu.strip_prefix(DOC_LAP).and_then(|c| c.strip_prefix("\n\n")).unwrap_or(&chu);
                let (gg, tt, buoc_kb) = (g.clone(), tk.clone(), kich_ban(loi_khach));
                tokio::spawn(async move {
                    for (cho, chu, xong) in buoc_kb {
                        tokio::time::sleep(Duration::from_millis(cho)).await;
                        // Bước mở đầu bằng `[moi]` là một tin MỚI (mã khác), như ảnh tới muộn sau tin «Đang vẽ».
                        let (ma, chu) = match chu.strip_prefix("[moi]") {
                            Some(c) => (format!("{ma}-moi"), c.to_string()),
                            None => (ma.clone(), chu),
                        };
                        let mut p = json!({"message_id": ma, "display_text": chu});
                        // Bước mở đầu bằng `[anh]` mang kèm một ảnh (bỏ tiền tố khỏi chữ), như tin vẽ xong của Muse.
                        if let Some(chu) = chu.strip_prefix("[anh]") {
                            p["display_text"] = json!(chu);
                            p["resources"] = json!([{"kind": "image", "uri": "sandbox://workspace/imagine_media/táo đỏ.webp"}]);
                        }
                        if xong {
                            p["status"] = json!("completed");
                        }
                        gg.chung.lock().expect("khoá").entry(tt.clone()).or_default().them("message.assistant", p);
                    }
                });
            }
            json!({"ok": true, "result": {}}).to_string().into_bytes()
        } else if let Some(tep) = duong.strip_prefix("/media/raw/") {
            assert_eq!(tep, "workspace/imagine_media/t%C3%A1o%20%C4%91%E1%BB%8F.webp");
            ANH.to_vec()
        } else {
            assert_eq!(duong, "/chat/history?limit=15");
            g.so_lan_hoi.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            g.luc_hoi.lock().expect("khoá").push(std::time::Instant::now());
            let mut sk = vec![json!({"event_name": "message.assistant", "seq": 7, "payload": {"message_id": "cu", "content": "tin cũ"}})];
            if matches!(kieu, Kieu::Chung(_)) {
                sk = g.chung.lock().expect("khoá").get(&tk).map(|c| c.sk.clone()).unwrap_or_default();
            }
            if let (true, Kieu::TraLoi(ds) | Kieu::TraLoiXong(ds)) = (da_hoi, &kieu) {
                sk.push(json!({"event_name": "message.user", "seq": 8, "payload": {"message_id": "u", "content": "lời khách"}}));
                sk.push(json!({"event_name": "message.assistant", "seq": 9,
                    "payload": {"message_id": "tu-day", "reply_to_message_id": "cu", "content": "Muse tự nhắn"}}));
                if buoc > 0 {
                    let mut p = json!({"message_id": "moi", "display_text": ds[(buoc as usize - 1).min(ds.len() - 1)]});
                    if matches!(kieu, Kieu::TraLoiXong(_)) && buoc as usize > ds.len() {
                        p["status"] = json!("completed");
                    }
                    sk.push(json!({"event_name": "message.assistant", "seq": 9 + buoc, "payload": p}));
                }
                buoc += 1;
            }
            if da_hoi && matches!(kieu, Kieu::Ve) {
                buoc += 1;
                sk.push(json!({"event_name": "message.assistant", "seq": 10, "payload": {"message_id": "v1", "content": "Đang vẽ"}}));
                if buoc > 1 {
                    let tep = [json!({"kind": "image", "uri": "sandbox://workspace/imagine_media/táo đỏ.webp"}), json!({"kind": "image", "uri": "sandbox://workspace/../x"})];
                    sk.push(json!({"event_name": "message.assistant", "seq": 11, "resources": tep, "payload": {"message_id": "v2", "content": "Xong"}}));
                }
            }
            json!({"ok": true, "result": {"chat_events": sk}}).to_string().into_bytes()
        };
        for k in khung_tra(luong, &ra) {
            let n = mm.write_message(&k, &mut dem).expect("mã hoá");
            if ws.send(Message::binary(dem[..n].to_vec())).await.is_err() {
                return;
            }
        }
        if matches!(kieu, Kieu::NgungDoc) {
            std::future::pending::<()>().await;
        }
    }
}

/// Một cổng cho cả HTTP và WebSocket: nhìn dòng đầu của yêu cầu để biết đưa đi đâu.
async fn may_gia() -> (Gia, String) {
    let g = Gia::default();
    let trong = TcpListener::bind("127.0.0.1:0").await.expect("mở cổng");
    let dc = trong.local_addr().expect("địa chỉ");
    let app = Router::new().fallback(web).with_state(g.clone());
    tokio::spawn(async move { axum::serve(trong, app).await });
    let l = TcpListener::bind("127.0.0.1:0").await.expect("mở cổng");
    let url = format!("http://{}", l.local_addr().expect("địa chỉ"));
    let gg = g.clone();
    tokio::spawn(async move {
        while let Ok((mut s, _)) = l.accept().await {
            let g = gg.clone();
            tokio::spawn(async move {
                let mut b = [0; 13];
                while s.peek(&mut b).await.is_ok_and(|n| n > 0 && n < b.len()) {
                    tokio::time::sleep(Duration::from_millis(1)).await;
                }
                if &b == b"GET /v1/noise" {
                    may_ao(g, s).await;
                } else if let Ok(mut t) = TcpStream::connect(dc).await {
                    let _ = tokio::io::copy_bidirectional(&mut s, &mut t).await;
                }
            });
        }
    });
    (g, url)
}

fn ma_tk(email: &str) -> String {
    format!("tk-{}", &bam_sha256(email.as_bytes())[..16])
}

fn trang_thai(tam: &Tam, url: &str, email: &[&str]) -> AppState {
    for id in ["muse2api", "may-dang-nhap"] {
        let nguon = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../modules/{id}/manifest.json"));
        let v: Value = serde_json::from_slice(&fs::read(nguon).expect("manifest")).expect("json");
        tam.ghi(&format!("modules/{id}/manifest.json"), &v);
    }
    tam.ghi("modules.json", &json!({"modules": [{"id": "muse2api", "cau_hinh_cong_khai": {"base_url": url}}]}));
    let ds: serde_json::Map<String, Value> = email
        .iter()
        .map(|e| {
            let id = ma_tk(e);
            (id.clone(), json!({"id": id, "email": e, "mat_khau": "mk-gia", "bi_mat": "mk-gia", "module_id": "muse2api"}))
        })
        .collect();
    if !ds.is_empty() {
        tam.ghi("bi_mat/_tai_khoan_da_luu.json", &Value::Object(ds));
    }
    let (dir, url) = (tam.0.to_string_lossy().into_owned(), url.to_string());
    let ch = CauHinh::tu_tra_cuu(|k| match k {
        "WEB2API_DATA" => Some(dir.clone()),
        "WEB2API_ADMIN_KEY" => Some(KHOA_QT.into()),
        "WEB2API_TEST_CHO_PHEP_LOOPBACK" => Some("1".into()),
        "WEB2API_MAY_DANG_NHAP_URL" => Some(url.clone()),
        "WEB2API_MAY_DANG_NHAP_KEY" => Some("khoa-dich-vu-gia".into()),
        _ => None,
    });
    AppState::moi(ch).expect("AppState")
}

/// Kho phiên có sẵn các tài khoản, theo thứ tự đăng nhập.
fn app_co_phien(tam: &Tam, url: &str, tk: &[&str]) -> Router {
    let m: serde_json::Map<String, Value> = tk
        .iter()
        .enumerate()
        .map(|(i, k)| (format!("{k}@example.com"), json!({"luc": i + 1, "du_lieu": {"cookies": {"hatch_sess": k}}})))
        .collect();
    tam.ghi("bi_mat/muse2api.json", &json!({"phien_dang_nhap_tu_dong": m}));
    tao_router(trang_thai(tam, url, &[]))
}

async fn goi(app: &Router, m: &str, duong: &str, than: Value) -> (u16, String) {
    let req = Request::builder()
        .method(m)
        .uri(duong)
        .header("host", "testserver")
        .header("authorization", format!("Bearer {KHOA_QT}"))
        .header("content-type", "application/json")
        .extension(axum::extract::ConnectInfo(std::net::SocketAddr::from(([127, 0, 0, 1], 1234))))
        .body(Body::from(than.to_string()))
        .expect("yêu cầu");
    let r = app.clone().oneshot(req).await.expect("gọi");
    let st = r.status().as_u16();
    let b = to_bytes(r.into_body(), 1 << 20).await.expect("thân");
    (st, String::from_utf8_lossy(&b).into_owned())
}

async fn chat(app: &Router, chu: &str) -> (u16, Value) {
    let than = json!({"model": "muse2api/muse", "messages": [{"role": "user", "content": chu}]});
    let (st, t) = goi(app, "POST", "/v1/chat/completions", than).await;
    (st, serde_json::from_str(&t).unwrap_or(Value::String(t)))
}

fn tra(ds: &[&str]) -> Kieu {
    Kieu::TraLoi(ds.iter().map(|s| (*s).to_string()).collect())
}

#[tokio::test(flavor = "multi_thread")]
async fn dang_nhap_tu_dong_xong_la_chat_duoc() {
    let (g, url) = may_gia().await;
    let tam = Tam::tao();
    let app = tao_router(trang_thai(&tam, &url, &["nguoi.dung@example.com"]));
    assert!(!goi(&app, "GET", "/v1/models", json!({})).await.1.contains("muse"), "chưa đăng nhập thì không có model");

    let id = ma_tk("nguoi.dung@example.com");
    let (_, t) = goi(&app, "POST", &format!("/api/tai-khoan/da-luu/{id}/dang-nhap"), json!({"module_id": "may-dang-nhap"})).await;
    let v: Value = serde_json::from_str(&t).expect("json");
    assert_eq!(v["thanh_cong"], true, "{t}");
    assert!(!t.contains("hatch_sess"), "phiên không được lọt ra phản hồi");
    let (_, _, gui) = g.web.lock().expect("khoá").iter().find(|x| x.0 == "/v1/muse-web/onboard").cloned().expect("onboard");
    assert_eq!((gui["email"].as_str(), gui["password"].as_str()), (Some("nguoi.dung@example.com"), Some("mk-gia")));

    assert!(goi(&app, "GET", "/v1/models", json!({})).await.1.contains("muse2api/muse"));
    g.dat("muse-nguoi-dung", tra(&["Xin", "Xin chào"]));
    let (st, v) = chat(&app, "chào").await;
    assert_eq!((st, &v["choices"][0]["message"]["content"]), (200, &json!("Xin chào")), "{v}");
    assert_eq!(g.da_nhan(), [("muse-nguoi-dung".to_string(), format!("{}\n\nchào", DOC_LAP))]);
}

/// Cuộc nhiều lượt: w2a gửi lại đủ mọi tin cũ trong một lời nhắn, kèm lời dặn chỉ dùng ngữ cảnh ấy đứng đầu.
#[tokio::test(flavor = "multi_thread")]
async fn cuoc_nhieu_luot_gui_du_tin_cu_kem_loi_dan_dung_dau() {
    let (g, url) = may_gia().await;
    let tam = Tam::tao();
    let app = app_co_phien(&tam, &url, &["a"]);
    g.dat("a", Kieu::TraLoiXong(vec!["An".into()]));
    let than = json!({"model": "muse2api/muse", "messages": [
        {"role": "user", "content": "Tên tôi là An"},
        {"role": "assistant", "content": "Chào An"},
        {"role": "user", "content": "Tên tôi là gì?"}
    ]});
    let (st, t) = goi(&app, "POST", "/v1/chat/completions", than).await;
    let v: Value = serde_json::from_str(&t).unwrap_or(Value::String(t));
    assert_eq!((st, noi_dung(&v)), (200, "An"), "{v}");
    let nhan = g.da_nhan();
    assert_eq!(nhan.len(), 1);
    let chu = &nhan[0].1;
    assert!(chu.starts_with(&format!("{}\n\n", DOC_LAP)), "{chu}");
    let vi_tri: Vec<usize> = ["Tên tôi là An", "Chào An", "Tên tôi là gì?"].iter().map(|s| chu.find(*s).expect("tin cũ")).collect();
    assert!(vi_tri.windows(2).all(|w| w[0] < w[1]), "{chu}");
}

#[tokio::test(flavor = "multi_thread")]
async fn stream_tung_phan_va_loi_nhan_dai_chia_manh() {
    let (g, url) = may_gia().await;
    let tam = Tam::tao();
    let app = app_co_phien(&tam, &url, &["a"]);
    g.dat("a", tra(&["Một", "Một hai", "Một hai ba"]));
    let dai = "đ".repeat(100_000); // 200.000 byte, quá ba tin Noise
    let than = json!({"model": "muse2api/muse", "stream": true, "messages": [{"role": "user", "content": dai}]});
    let (st, t) = goi(&app, "POST", "/v1/chat/completions", than).await;
    assert_eq!(st, 200, "{t}");
    let khuc: Vec<Value> =
        t.lines().filter_map(|l| l.strip_prefix("data: ")).filter_map(|l| serde_json::from_str(l).ok()).collect();
    let chu: Vec<&str> = khuc.iter().filter_map(|k| k["choices"][0]["delta"]["content"].as_str()).collect();
    assert_eq!(chu, ["Một", " hai", " ba"]);
    assert_eq!(khuc.last().expect("khúc cuối")["choices"][0]["finish_reason"], "stop");
    assert!(t.trim_end().ends_with("data: [DONE]"));
    assert_eq!(g.da_nhan()[0].1, format!("{}\n\n{dai}", DOC_LAP));
}

/// Tin mang `status = completed` thì lượt kết thúc sau đúng một lần hỏi xác nhận, không chờ hết thời gian im lặng.
#[tokio::test(flavor = "multi_thread")]
async fn xong_theo_status_khong_cho_im_lang() {
    let (g, url) = may_gia().await;
    let tam = Tam::tao();
    let app = app_co_phien(&tam, &url, &["a"]);
    g.dat("a", Kieu::TraLoiXong(vec!["Một".into(), "Một hai".into()]));
    let (st, v) = chat(&app, "đếm").await;
    assert_eq!((st, &v["choices"][0]["message"]["content"]), (200, &json!("Một hai")), "{v}");
    // Hỏi trước khi gửi 1 lần, rồi: chưa có tin, «Một», «Một hai», cờ completed, một lần xác nhận = 6.
    // Bỏ lần xác nhận thì 5; chờ im lặng (450 ms) thì nhiều hơn.
    assert_eq!(g.so_lan_hoi.load(Ordering::SeqCst), 6, "số lần hỏi lịch sử");
}

/// Muse viết vài ký tự rồi ngừng để nghĩ, chưa có dấu `completed`: phải chờ viết tiếp (đo 26/12/2026: câu trả lời dài chỉ còn ba ký tự
/// đầu mà vẫn báo «stop»). Quãng ngừng ở đây dài hơn `lang` (200 ms) và ngắn hơn `im` (450 ms).
#[tokio::test(flavor = "multi_thread")]
async fn ngung_giua_cau_de_nghi_thi_khong_bi_cat() {
    let (g, url) = may_gia().await;
    let tam = Tam::tao();
    let app = app_co_phien(&tam, &url, &["a"]);
    g.dat("a", kich_ban(|_| vec![(30, "Một", false), (320, "Một hai ba", true)]));
    let (st, v) = chat(&app, "đếm").await;
    assert_eq!((st, noi_dung(&v)), (200, "Một hai ba"), "{v}");
}

#[tokio::test(flavor = "multi_thread")]
async fn doi_tai_khoan_truoc_khi_gui_va_noi_ro_nguyen_nhan() {
    let (g, url) = may_gia().await;
    let tam = Tam::tao();
    let app = app_co_phien(&tam, &url, &["a", "b"]);
    g.dat("b", tra(&["được"]));
    let (st, v) = chat(&app, "chào").await;
    assert_eq!((st, &v["choices"][0]["message"]["content"]), (200, &json!("được")), "{v}");
    assert_eq!(g.da_nhan().len(), 1);

    g.dat("b", Kieu::TuChoi(403, json!({"type": "checkpointRequired", "checkpoint_url": "https://example.com/bi-mat"})));
    let (st, v) = chat(&app, "chào").await;
    let tin = v["error"]["message"].as_str().unwrap_or("").to_string();
    assert_eq!((st, &v["error"]["code"]), (503, &json!("no_account_available")), "{v}");
    assert!(tin.contains("tài khoản 1:") && tin.contains("tài khoản 2:"), "{tin}");
    assert!(!v.to_string().contains("bi-mat") && !v.to_string().contains("example.com"));
}

#[tokio::test(flavor = "multi_thread")]
async fn da_gui_roi_moi_hong_thi_khong_hoi_lai_bang_tai_khoan_khac() {
    let (g, url) = may_gia().await;
    let tam = Tam::tao();
    let app = app_co_phien(&tam, &url, &["a", "b"]);
    g.dat("a", Kieu::Ngat);
    g.dat("b", tra(&["không được gọi tới"]));
    let (st, v) = chat(&app, "chào").await;
    assert_eq!((st, &v["error"]["code"]), (502, &json!("upstream_unreachable")), "{v}");
    assert_eq!(g.da_nhan().len(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn khong_gui_phien_toi_dia_chi_la() {
    let tam = Tam::tao();
    let app = app_co_phien(&tam, "https://example.com", &["a"]);
    assert!(!goi(&app, "GET", "/v1/models", json!({})).await.1.contains("muse"));
}

#[tokio::test(flavor = "multi_thread")]
async fn ve_va_sua_anh() {
    let (g, url) = may_gia().await;
    let tam = Tam::tao();
    let app = app_co_phien(&tam, &url, &["a", "chichu"]);
    g.dat("a", Kieu::Ve);
    let ve = json!({"model": "muse2api/muse-anh", "prompt": "quả táo", "size": "1024x1024"});
    let (st, t) = goi(&app, "POST", "/v1/images/generations", ve.clone()).await;
    let v: Value = serde_json::from_str(&t).expect("json");
    assert_eq!((st, v["data"][0]["b64_json"].as_str()), (200, Some("iVBORw0KGgpnaWE=")), "{t}");
    assert!(g.da_nhan()[0].1.contains("Generate an image. Aspect ratio 1:1.\n\nquả táo"));

    let mut than = b"--ranh\r\ncontent-disposition: form-data; name=\"model\"\r\n\r\nmuse2api/muse-anh\r\n--ranh\r\ncontent-disposition: form-data; name=\"prompt\"\r\n\r\nxanh\r\n--ranh\r\ncontent-disposition: form-data; name=\"image\"; filename=\"a.png\"\r\ncontent-type: image/png\r\n\r\n".to_vec();
    than.extend_from_slice(ANH);
    than.extend_from_slice(b"\r\n--ranh--\r\n");
    let yc = Request::post("/v1/images/edits")
        .header("host", "testserver")
        .header("authorization", format!("Bearer {KHOA_QT}"))
        .header("content-type", "multipart/form-data; boundary=ranh")
        .extension(axum::extract::ConnectInfo(std::net::SocketAddr::from(([127, 0, 0, 1], 1234))))
        .body(Body::from(than))
        .expect("yêu cầu");
    assert_eq!(app.clone().oneshot(yc).await.expect("gọi").status(), 200);
    let gui = g.nhan.lock().expect("khoá")[1].1["items"][1].clone();
    assert_eq!(gui, json!({"type": "image", "mime_type": "image/png", "data_base64": "iVBORw0KGgpnaWE=", "filename": "image-1.png"}));

    g.dat("a", tra(&["Con không vẽ được"]));
    let (st, t) = goi(&app, "POST", "/v1/images/generations", ve).await;
    assert!(st == 502 && t.contains("no_image"), "{t}");
}

#[tokio::test(flavor = "multi_thread")]
async fn cookie_dan_tay_dung_duoc_ngay_du_chua_co_tai_khoan_nao() {
    let (g, url) = may_gia().await;
    let tam = Tam::tao();
    let app = tao_router(trang_thai(&tam, &url, &[]));
    let cai = async |ck: &str| goi(&app, "POST", "/api/modules/muse2api/cai", json!({"cau_hinh": {"cookies": {"them": [ck]}}})).await;
    let (st, t) = cai("datr=d1; hatch_sess=la").await;
    assert_eq!(st, 400, "{t}");
    assert!(t.contains("Muse không nhận cookie này"), "{t}");
    g.dat("tay", tra(&["Chào"]));
    let (st, t) = cai("datr=d1; hatch_sess=tay").await;
    assert_eq!(st, 200, "{t}");
    let (st, v) = chat(&app, "hỏi").await;
    assert_eq!((st, &v["choices"][0]["message"]["content"]), (200, &json!("Chào")), "{v}");
}

// ── Tin trả lời muộn của lượt trước không được lọt sang lượt sau ──

fn kich_ban(f: impl Fn(&str) -> Vec<(u64, &'static str, bool)> + Send + Sync + 'static) -> Kieu {
    Kieu::Chung(Arc::new(move |chu| f(chu).into_iter().map(|(ms, c, xong)| (ms, c.to_string(), xong)).collect()))
}

/// Gửi lời nhắn kiểu stream, nhận khúc chữ đầu rồi bỏ đi như khách ngắt kết nối.
async fn chat_stream_roi_bo(app: &Router, chu: &str) -> String {
    let than = json!({"model": "muse2api/muse", "stream": true, "messages": [{"role": "user", "content": chu}]});
    let req = Request::builder()
        .method("POST")
        .uri("/v1/chat/completions")
        .header("host", "testserver")
        .header("authorization", format!("Bearer {KHOA_QT}"))
        .header("content-type", "application/json")
        .extension(axum::extract::ConnectInfo(std::net::SocketAddr::from(([127, 0, 0, 1], 1234))))
        .body(Body::from(than.to_string()))
        .expect("yêu cầu");
    let r = app.clone().oneshot(req).await.expect("gọi");
    let mut than_tra = r.into_body().into_data_stream();
    let khuc = than_tra.next().await.expect("có khúc đầu").expect("khúc đầu");
    String::from_utf8_lossy(&khuc).into_owned()
}

fn noi_dung(v: &Value) -> &str {
    v["choices"][0]["message"]["content"].as_str().unwrap_or("")
}

/// Kịch bản chung: lượt A viết dở, im lặng, rồi viết nốt và báo xong khá muộn; lượt B trả lời chậm hơn thế.
fn a_muon_b_cham() -> Kieu {
    kich_ban(|chu| match chu {
        "A" => vec![(30, "A viết dở", false), (700, "A viết dở rồi xong", true)],
        // B viết liên tục (mỗi nhịp dưới ngưỡng im lặng) cỡ một giây, dài hơn khoảng chờ tin muộn của A.
        _ => vec![
            (30, "B 1", false), (120, "B 2", false), (120, "B 3", false), (120, "B 4", false), (120, "B 5", false),
            (120, "B 6", false), (120, "B 7", false), (120, "B 8", false), (120, "B xong", true),
        ],
    })
}

/// Lượt A kết thúc vì im lặng (Muse còn viết sau đó): lượt B không được nhận tin muộn của A.
#[tokio::test(flavor = "multi_thread")]
async fn tin_muon_cua_luot_truoc_khong_lot_sang_luot_sau_khi_im_lang() {
    let (g, url) = may_gia().await;
    let tam = Tam::tao();
    let app = app_co_phien(&tam, &url, &["a"]);
    g.dat("a", a_muon_b_cham());
    let (st, a) = chat(&app, "A").await;
    assert_eq!((st, noi_dung(&a)), (200, "A viết dở"), "{a}");
    let (st, b) = chat(&app, "B").await;
    assert_eq!((st, noi_dung(&b)), (200, "B xong"), "lượt B nhận nhầm tin của A: {b}");
    // Lúc B được gửi đi thì tin của A đã xong: B đã chờ A.
    assert_eq!(g.luc_gui.lock().expect("khoá").iter().map(|x| x.1).collect::<Vec<_>>(), [0, 1]);
}

/// Khách ngắt luồng ngay khi nhận khúc chữ đầu: Muse vẫn viết nốt cho A, B không được nhận.
#[tokio::test(flavor = "multi_thread")]
async fn tin_muon_cua_luot_truoc_khong_lot_sang_luot_sau_khi_khach_ngat_luong() {
    let (g, url) = may_gia().await;
    let tam = Tam::tao();
    let app = app_co_phien(&tam, &url, &["a"]);
    g.dat("a", a_muon_b_cham());
    let khuc = chat_stream_roi_bo(&app, "A").await;
    assert!(khuc.contains("A viết dở"), "{khuc}");
    let (st, b) = chat(&app, "B").await;
    assert_eq!((st, noi_dung(&b)), (200, "B xong"), "lượt B nhận nhầm tin của A: {b}");
    assert_eq!(g.luc_gui.lock().expect("khoá").iter().map(|x| x.1).collect::<Vec<_>>(), [0, 1]);
}

/// Lượt trước viết dở rồi đứng yên mãi (không bao giờ báo xong): lượt sau chờ một lúc rồi vẫn được phục vụ.
#[tokio::test(flavor = "multi_thread")]
async fn luot_truoc_dung_yen_mai_thi_luot_sau_van_duoc_phuc_vu() {
    let (g, url) = may_gia().await;
    let tam = Tam::tao();
    let app = app_co_phien(&tam, &url, &["a"]);
    g.dat("a", kich_ban(|chu| match chu {
        "A" => vec![(30, "A treo", false)],
        _ => vec![(30, "B", false), (30, "B xong", true)],
    }));
    assert_eq!(noi_dung(&chat(&app, "A").await.1), "A treo");
    let bat_dau = std::time::Instant::now();
    let (st, b) = tokio::time::timeout(Duration::from_secs(6), chat(&app, "B")).await.expect("B không được treo");
    assert_eq!((st, noi_dung(&b)), (200, "B xong"), "{b}");
    let cho = bat_dau.elapsed();
    // A đã im 450 ms mới trả về, nên B chỉ chờ nốt tới ngưỡng đứng yên 1 s tính từ lúc chữ của A đổi, không đếm lại từ đầu.
    assert!(cho >= Duration::from_millis(400) && cho < Duration::from_millis(900), "B chờ {cho:?}");
}

/// A viết dở rồi im hẳn, không bao giờ `completed`: A trả về vì im đủ `im`, B đọc lại đúng chữ ấy thì được gửi đi mà không
/// chờ thêm trọn một quãng đứng yên nữa (đếm lại từ đầu thì riêng lúc chờ đã 1 s ở nhịp test).
#[tokio::test(flavor = "multi_thread")]
async fn luot_sau_khong_dem_lai_im_lang_cua_luot_truoc() {
    let (g, url) = may_gia().await;
    let tam = Tam::tao();
    let app = app_co_phien(&tam, &url, &["a"]);
    g.dat("a", kich_ban(|chu| match chu {
        "A" => vec![(30, "A viết dở", false)],
        _ => vec![(30, "B", false), (30, "B xong", true)],
    }));
    assert_eq!(noi_dung(&chat(&app, "A").await.1), "A viết dở");
    let bat_dau = std::time::Instant::now();
    let (st, b) = tokio::time::timeout(Duration::from_secs(6), chat(&app, "B")).await.expect("B không được treo");
    assert_eq!((st, noi_dung(&b)), (200, "B xong"), "{b}");
    assert!(bat_dau.elapsed() < Duration::from_millis(900), "B chờ thêm trọn quãng im lặng: {:?}", bat_dau.elapsed());
}

/// Hai tài khoản: A bị im lặng bỏ dở trên tài khoản «a» thì câu hỏi B đi sang tài khoản «b» ngay, không chờ trên «a».
#[tokio::test(flavor = "multi_thread")]
async fn luot_truoc_bo_do_thi_cau_sau_sang_tai_khoan_khac() {
    let (g, url) = may_gia().await;
    let tam = Tam::tao();
    let app = app_co_phien(&tam, &url, &["a", "b"]);
    let kich = || {
        kich_ban(|chu| match chu {
            "A" => vec![(30, "A viết dở", false)],
            _ => vec![(30, "B", false), (30, "B xong", true)],
        })
    };
    g.dat("a", kich());
    g.dat("b", kich());
    assert_eq!(noi_dung(&chat(&app, "A").await.1), "A viết dở");
    let (st, b) = chat(&app, "B").await;
    assert_eq!((st, noi_dung(&b)), (200, "B xong"), "{b}");
    assert_eq!(g.da_nhan().iter().map(|x| x.0.as_str()).collect::<Vec<_>>(), ["a", "b"], "B phải đi sang tài khoản b ngay");
}

/// Tài khoản «a» đang giữ khoá trả lời lâu: câu mới sang «b» ngay, không đứng chờ khoá của «a».
#[tokio::test(flavor = "multi_thread")]
async fn tai_khoan_dang_giu_khoa_thi_cau_moi_sang_tai_khoan_khac() {
    let (g, url) = may_gia().await;
    let tam = Tam::tao();
    let app = app_co_phien(&tam, &url, &["a", "b"]);
    let kich = || {
        kich_ban(|chu| match chu {
            // Chưa có chữ đầu thì không nhả khoá vì im lặng 450 ms, lâu hơn ngưỡng 700 ms của B.
            "A" => vec![(1500, "A xong", true)],
            _ => vec![(30, "B", false), (30, "B xong", true)],
        })
    };
    g.dat("a", kich());
    g.dat("b", kich());
    let app_a = app.clone();
    let luot_a = tokio::spawn(async move { chat(&app_a, "A").await });
    for _ in 0..200 {
        if !g.da_nhan().is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(g.da_nhan().iter().map(|x| x.0.as_str()).collect::<Vec<_>>(), ["a"], "A phải đang giữ tài khoản a");
    let bat_dau = std::time::Instant::now();
    let (st, b) = tokio::time::timeout(Duration::from_secs(6), chat(&app, "B")).await.expect("B không được treo");
    assert_eq!((st, noi_dung(&b)), (200, "B xong"), "{b}");
    assert!(bat_dau.elapsed() < Duration::from_millis(700), "B đứng chờ khoá của a: {:?}", bat_dau.elapsed());
    assert_eq!(g.da_nhan().iter().map(|x| x.0.as_str()).collect::<Vec<_>>(), ["a", "b"]);
    let _ = luot_a.await;
}

/// Giữ lượt A bằng lịch sử chưa có câu trả lời, không đoán lúc máy nhận tin bằng thời gian ngủ.
async fn giu_luot_a(g: &Gia, app: &Router) -> tokio::task::JoinHandle<(u16, Value)> {
    g.dat("a", kich_ban(|chu| match chu {
        "A" => vec![],
        _ => vec![(30, "B xong", true)],
    }));
    let bao = g.bao_nhan.notified();
    let app_a = app.clone();
    let a = tokio::spawn(async move { chat(&app_a, "A").await });
    tokio::time::timeout(Duration::from_secs(2), bao).await.expect("máy phải nhận A");
    assert!(g.da_nhan().last().expect("tin A").1.ends_with('A'));
    a
}

fn tra_loi_a(g: &Gia) {
    let mut ds = g.chung.lock().expect("khoá");
    let c = ds.get_mut("a").expect("lịch sử A");
    c.them("message.assistant", json!({
        "message_id": format!("tra-{}", c.seq),
        "display_text": "A xong",
        "status": "completed",
    }));
}

async fn chat_co_tieu_de(app: &Router, model: &str, phien: &str) -> (u16, HeaderMap, Value) {
    let than = json!({"model": model, "user": phien, "messages": [{"role": "user", "content": "B"}]});
    let req = Request::builder()
        .method("POST")
        .uri("/v1/chat/completions")
        .header("host", "testserver")
        .header("authorization", format!("Bearer {KHOA_QT}"))
        .header("content-type", "application/json")
        .extension(axum::extract::ConnectInfo(std::net::SocketAddr::from((std::net::Ipv4Addr::LOCALHOST, 1234))))
        .body(Body::from(than.to_string()))
        .expect("yêu cầu");
    let (dau, than) = app.clone().oneshot(req).await.expect("gọi").into_parts();
    let b = to_bytes(than, 1 << 20).await.expect("thân");
    (dau.status.as_u16(), dau.headers, serde_json::from_slice(&b).expect("json"))
}

#[tokio::test(flavor = "multi_thread")]
async fn het_han_cho_khoa_khong_gui_khong_lam_hong_luot_dang_chay() {
    let (g, url) = may_gia().await;
    let tam = Tam::tao();
    tam.ghi("bi_mat/muse2api.json", &json!({
        "phien_dang_nhap_tu_dong": {
            "a@example.com": {"luc": 1, "du_lieu": {"cookies": {"hatch_sess": "a"}}}
        }
    }));
    let state = trang_thai(&tam, &url, &[]);
    let ncc = state.nha_cung_cap.tim("muse2api").expect("nhà cung cấp");
    let app = tao_router(state);
    let a = giu_luot_a(&g, &app).await;
    let bat_dau = std::time::Instant::now();
    let (st, dau, b) = tokio::time::timeout(
        Duration::from_millis(2300), chat_co_tieu_de(&app, "muse2api/muse", "hai"),
    ).await.expect("B phải hết hạn chờ trước hạn trả lời của A");
    assert!(bat_dau.elapsed() >= Duration::from_millis(1200), "B phải được xếp hàng");
    assert_eq!((st, &b["error"]["code"]), (503, &json!("account_busy")), "{b}");
    assert!(dau["retry-after"].to_str().expect("tiêu đề").parse::<u64>().expect("số giây") > 0);
    assert_eq!(g.da_nhan().len(), 1);
    assert!(!a.is_finished(), "A vẫn phải giữ khoá");
    assert!(ncc.con_tra_loi());
    assert!(ncc.nghi("a@example.com").is_empty());
    assert!(ncc.phien_hong().is_empty());
    tra_loi_a(&g);
    let (st, v) = a.await.expect("lượt A");
    assert_eq!((st, noi_dung(&v)), (200, "A xong"), "{v}");
    let (st, v) = tokio::time::timeout(Duration::from_secs(1), chat(&app, "B")).await.expect("dùng lại ngay");
    assert_eq!((st, noi_dung(&v)), (200, "B xong"), "{v}");
    assert_eq!(g.da_nhan().len(), 2);
    assert_eq!(g.luc_gui.lock().expect("khoá").iter().map(|x| x.1).collect::<Vec<_>>(), [0, 1]);
}

#[tokio::test(flavor = "multi_thread")]
async fn nha_khoa_truoc_han_thi_luot_dang_cho_van_duoc_gui() {
    let (g, url) = may_gia().await;
    let tam = Tam::tao();
    let app = app_co_phien(&tam, &url, &["a"]);
    let a = giu_luot_a(&g, &app).await;
    let app_b = app.clone();
    let b = tokio::spawn(async move { chat(&app_b, "B").await });
    // A mở một cổng; B thử ngay một lần rồi mở cổng để xếp hàng.
    tokio::time::timeout(Duration::from_millis(800), async {
        loop {
            if g.web.lock().expect("khoá").iter().filter(|x| x.0 == "/api/session").count() >= 3 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }).await.expect("B phải thử khoá rồi xếp hàng");
    assert!(!b.is_finished());
    assert_eq!(g.da_nhan().len(), 1);
    tra_loi_a(&g);
    let (st, v) = a.await.expect("lượt A");
    assert_eq!((st, noi_dung(&v)), (200, "A xong"), "{v}");
    let (st, v) = tokio::time::timeout(Duration::from_secs(2), b).await.expect("B không treo").expect("lượt B");
    assert_eq!((st, noi_dung(&v)), (200, "B xong"), "{v}");
    assert_eq!(g.luc_gui.lock().expect("khoá").iter().map(|x| x.1).collect::<Vec<_>>(), [0, 1]);
}

/// Hai mục đăng nhập cùng máy ảo: B chỉ được gửi sau khi Muse trả lời xong A.
#[tokio::test(flavor = "multi_thread")]
async fn hai_muc_cung_may_ao_phai_cho_nhau_khong_lan_chu() {
    let (g, url) = may_gia().await;
    let tam = Tam::tao();
    let app = app_co_phien(&tam, &url, &["a", "a-phu"]);
    let kich = kich_ban(|chu| match chu {
        "A" => vec![
            (30, "A viết dở", false),
            (250, "A đang viết", false),
            (250, "A sắp xong", false),
            (250, "A xong", true),
        ],
        _ => vec![(30, "B", false), (30, "B xong", true)],
    });
    g.dat("a", kich.clone());
    g.dat("a-phu", kich);
    let app_a = app.clone();
    let luot_a = tokio::spawn(async move { chat(&app_a, "A").await });
    tokio::time::timeout(Duration::from_secs(2), async {
        loop {
            let dang_viet = g.chung.lock().expect("khoá").get("a").is_some_and(|c| {
                c.sk.iter().any(|e| e["payload"]["display_text"] == "A viết dở")
            });
            if dang_viet {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }).await.expect("A phải đang được trả lời");
    let (st, b) = tokio::time::timeout(Duration::from_secs(6), chat(&app, "B")).await.expect("B không được treo");
    assert_eq!((st, noi_dung(&b)), (200, "B xong"), "B nhận nhầm chữ của A: {b}");
    let (st, a) = luot_a.await.expect("lượt A");
    assert_eq!((st, noi_dung(&a)), (200, "A xong"), "A nhận nhầm chữ của B: {a}");
    assert_eq!(g.luc_gui.lock().expect("khoá").iter().map(|x| x.1).collect::<Vec<_>>(), [0, 1], "B gửi trước khi A xong");
    assert!(g.web.lock().expect("khoá").iter().any(|(duong, h, _)| {
        duong == "/api/session" && h.get("cookie").and_then(|v| v.to_str().ok()).is_some_and(|s| s.contains("hatch_sess=a-phu"))
    }), "B phải thử cả mục đăng nhập thứ hai");
}

fn app_combo_muse(tam: &Tam, url: &str) -> Router {
    tam.ghi("tu_xa.json", &json!({"modules": [{
        "id": "txke", "ten": "Bước kế", "tien_to": "ke", "base_url": format!("{url}/v1"), "bat": true
    }]}));
    tam.ghi("bi_mat/txke.json", &json!({"api_key": "khoa-gia-buoc-ke"}));
    tam.ghi("combo.json", &json!({
        "chinh": {"buoc": [
            {"model": "muse2api/muse", "bat": true},
            {"model": "ke/ke", "bat": true}
        ]},
        "don": {"buoc": [{"model": "muse2api/muse", "bat": true}]}
    }));
    app_co_phien(tam, url, &["a"])
}

/// Cả hai tài khoản cùng bận, C xếp hàng ở «a»; «b» rảnh sau khi C hết hạn chờ «a» thì C phải sang «b», không nhận 503.
#[tokio::test(flavor = "multi_thread")]
async fn het_han_cho_tai_khoan_nay_thi_thu_tai_khoan_con_lai() {
    let (g, url) = may_gia().await;
    let tam = Tam::tao();
    let app = app_co_phien(&tam, &url, &["a", "b"]);
    let a = giu_luot_a(&g, &app).await;
    g.dat("b", kich_ban(|chu| match chu {
        "B" => vec![],
        _ => vec![(30, "C xong", true)],
    }));
    let app_b = app.clone();
    let b = tokio::spawn(async move { chat(&app_b, "B").await });
    for _ in 0..200 {
        if g.da_nhan().len() == 2 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(g.da_nhan().iter().map(|x| x.0.as_str()).collect::<Vec<_>>(), ["a", "b"], "A và B phải giữ hai tài khoản");
    let app_c = app.clone();
    let c = tokio::spawn(async move { chat(&app_c, "C").await });
    // Qua hạn chờ khoá kiểm thử (1200 ms) ở «a» rồi mới nhả «b»: C phải thử tiếp «b» thay vì kết luận bận.
    tokio::time::sleep(Duration::from_millis(1400)).await;
    {
        let mut ds = g.chung.lock().expect("khoá");
        let chung_b = ds.get_mut("b").expect("lịch sử B");
        chung_b.them("message.assistant", json!({
            "message_id": format!("tra-{}", chung_b.seq),
            "display_text": "B xong",
            "status": "completed",
        }));
    }
    let (st, v) = tokio::time::timeout(Duration::from_secs(4), c).await.expect("C không được treo").expect("lượt C");
    assert_eq!((st, noi_dung(&v)), (200, "C xong"), "{v}");
    assert_eq!(g.da_nhan().iter().map(|x| x.0.as_str()).collect::<Vec<_>>(), ["a", "b", "b"], "C phải gửi qua tài khoản b");
    tra_loi_a(&g);
    let _ = a.await;
    let _ = b.await;
}

#[tokio::test(flavor = "multi_thread")]
async fn combo_ban_chuyen_ngay_khong_thu_lai_khong_mo_cau_chi() {
    let (g, url) = may_gia().await;
    let tam = Tam::tao();
    let app = app_combo_muse(&tam, &url);
    let dem = |duong: &str| g.web.lock().expect("khoá").iter().filter(|x| x.0 == duong).count();
    for lan in 0..4 {
        let a = giu_luot_a(&g, &app).await;
        let truoc = dem("/api/session");
        let phien = format!("phien-{lan}");
        let (st, dau, v) = tokio::time::timeout(
            Duration::from_secs(2), chat_co_tieu_de(&app, "combo/chinh", &phien),
        ).await.expect("không ngủ theo Retry-After hay thử lại bước bận");
        assert_eq!((st, noi_dung(&v)), (200, "bước kế"), "{v}");
        assert_eq!(dau["x-web2api-route"], "ke/ke");
        let duong = dau["x-web2api-duong"].to_str().expect("đường đi");
        assert!(duong.starts_with("muse2api/muse:503") && duong.contains("ke/ke:200"), "{duong}");
        assert_eq!(duong.matches("muse2api/muse:503").count(), 1);
        assert_eq!(dem("/api/session") - truoc, 2, "chỉ thử khoá ngay rồi xếp hàng một lần");
        assert_eq!(dem("/v1/chat/completions"), lan + 1);
        assert_eq!(g.da_nhan().len(), lan + 1, "chỉ A được gửi");
        assert!(!a.is_finished());
        tra_loi_a(&g);
        let (st, v) = a.await.expect("lượt A");
        assert_eq!((st, noi_dung(&v)), (200, "A xong"), "{v}");
    }

    let (st, dau, v) = chat_co_tieu_de(&app, "combo/chinh", "het-ban").await;
    assert_eq!((st, noi_dung(&v)), (200, "B xong"), "{v}");
    assert_eq!(dau["x-web2api-route"], "muse2api/muse");
    assert_eq!(dem("/v1/chat/completions"), 4);
    assert_eq!(g.da_nhan().len(), 5);
}

#[tokio::test(flavor = "multi_thread")]
async fn combo_chi_con_buoc_ban_giu_ma_va_retry_after() {
    let (g, url) = may_gia().await;
    let tam = Tam::tao();
    let app = app_combo_muse(&tam, &url);
    let a = giu_luot_a(&g, &app).await;
    let (st, dau, v) = tokio::time::timeout(
        Duration::from_secs(2), chat_co_tieu_de(&app, "combo/don", "don"),
    ).await.expect("không chờ thử lại");
    assert_eq!((st, &v["error"]["code"]), (503, &json!("account_busy")), "{v}");
    assert_eq!(dau["retry-after"], "1");
    assert_eq!(dau["x-web2api-route"], "muse2api/muse");
    assert_eq!(g.da_nhan().len(), 1);
    tra_loi_a(&g);
    let (st, v) = a.await.expect("lượt A");
    assert_eq!((st, noi_dung(&v)), (200, "A xong"), "{v}");
}

#[tokio::test(flavor = "multi_thread")]
async fn combo_503_khong_con_tai_khoan_van_mo_cau_chi() {
    let (g, url) = may_gia().await;
    let tam = Tam::tao();
    let app = app_combo_muse(&tam, &url);
    g.dat("a", Kieu::TuChoi(403, json!({"type": "checkpointRequired"})));
    for lan in 0..3 {
        let (st, dau, v) = chat_co_tieu_de(&app, "combo/chinh", &format!("loi-{lan}")).await;
        assert_eq!((st, noi_dung(&v)), (200, "bước kế"), "{v}");
        let duong = dau["x-web2api-duong"].to_str().expect("đường đi");
        assert!(duong.starts_with("muse2api/muse:503"), "{duong}");
    }
    let (st, dau, v) = chat_co_tieu_de(&app, "combo/chinh", "sau-loi").await;
    assert_eq!((st, noi_dung(&v)), (200, "bước kế"), "{v}");
    let duong = dau["x-web2api-duong"].to_str().expect("đường đi");
    assert!(duong.starts_with("ke/ke:200") && !duong.contains("muse2api/muse"), "{duong}");
}

/// «a» bị để sau, «b» và «c» đều lỗi máy chủ: trần hai lỗi không được bỏ luôn «a», câu hỏi vẫn quay lại «a».
#[tokio::test(flavor = "multi_thread")]
async fn hai_loi_may_chu_khong_bo_tai_khoan_da_de_sau() {
    let (g, url) = may_gia().await;
    let tam = Tam::tao();
    let app = app_co_phien(&tam, &url, &["a", "b", "c"]);
    g.dat("a", kich_ban(|chu| match chu {
        "A" => vec![(30, "A viết dở", false)],
        _ => vec![(30, "B", false), (30, "B xong", true)],
    }));
    g.dat("b", Kieu::TuChoi(500, json!({"error": "máy chủ hỏng"})));
    g.dat("c", Kieu::TuChoi(500, json!({"error": "máy chủ hỏng"})));
    assert_eq!(noi_dung(&chat(&app, "A").await.1), "A viết dở");
    let (st, b) = tokio::time::timeout(Duration::from_secs(6), chat(&app, "B")).await.expect("B không được treo");
    assert_eq!((st, noi_dung(&b)), (200, "B xong"), "B phải quay lại tài khoản a đã để sau: {b}");
    assert_eq!(g.da_nhan().iter().map(|x| x.0.as_str()).collect::<Vec<_>>(), ["a", "a"]);
}

/// Lượt trước bị huỷ khi Muse chưa nhắn gì: lượt sau chờ tới hạn của lượt trước (3 s trên máy giả) rồi đi tiếp, không treo.
#[tokio::test(flavor = "multi_thread")]
async fn luot_truoc_khong_bao_gio_tra_loi_thi_het_han_van_nha_khoa() {
    let (g, url) = may_gia().await;
    let tam = Tam::tao();
    let app = app_co_phien(&tam, &url, &["a"]);
    g.dat("a", kich_ban(|chu| match chu {
        "A" => vec![],
        _ => vec![(30, "B", false), (30, "B xong", true)],
    }));
    assert!(tokio::time::timeout(Duration::from_millis(300), chat(&app, "A")).await.is_err(), "A phải bị huỷ giữa chừng");
    let bat_dau = std::time::Instant::now();
    let (st, b) = tokio::time::timeout(Duration::from_secs(8), chat(&app, "B")).await.expect("B không được treo");
    assert_eq!((st, noi_dung(&b)), (200, "B xong"), "{b}");
    // Soát 26/12: A không có tin nào thì B chỉ chờ «chữ đứng yên lang × 5» (1 s ở nhịp test), không giữ khoá tới hạn 3 s của A.
    let cho = bat_dau.elapsed();
    assert!(cho >= Duration::from_millis(1000) && cho < Duration::from_millis(2500), "B chờ {cho:?}");
}

/// Ca bình thường không đổi: lượt trước đã báo xong theo status thì lượt sau không chờ gì (chỉ một lần hỏi lấy mốc).
#[tokio::test(flavor = "multi_thread")]
async fn luot_truoc_da_xong_theo_status_thi_luot_sau_khong_cho() {
    let (g, url) = may_gia().await;
    let tam = Tam::tao();
    let app = app_co_phien(&tam, &url, &["a"]);
    g.dat("a", kich_ban(|chu| vec![(30, if chu == "A" { "A một" } else { "B một" }, false), (30, if chu == "A" { "A một hai" } else { "B một hai" }, true)]));
    assert_eq!(noi_dung(&chat(&app, "A").await.1), "A một hai");
    let sau_a = g.so_lan_hoi.load(Ordering::SeqCst);
    assert_eq!(noi_dung(&chat(&app, "B").await.1), "B một hai");
    assert_eq!(g.luc_gui.lock().expect("khoá")[1], (sau_a + 1, 1), "B chỉ hỏi một lần để lấy mốc rồi gửi");
}

// ── Lượt vẽ ảnh xong thì lượt sau không phải chờ ──

/// Yêu cầu vẽ một ảnh rồi trả `(số lần hỏi lịch sử sau khi vẽ, lời gọi chat kế)`; ảnh phải ra đúng một tệp.
async fn ve_roi_chat(g: &Gia, app: &Router, tin_ve_xong: bool) -> (usize, usize, String) {
    g.dat("a", kich_ban_chung(move |chu| {
        if chu.contains("Generate an image") {
            vec![(30, "Đang vẽ".into(), false), (30, "[anh]Xong".into(), tin_ve_xong)]
        } else {
            vec![(30, "B một".into(), false), (30, "B xong".into(), true)]
        }
    }));
    let ve = json!({"model": "muse2api/muse-anh", "prompt": "quả táo", "size": "1024x1024"});
    let (st, t) = goi(app, "POST", "/v1/images/generations", ve).await;
    let v: Value = serde_json::from_str(&t).expect("json");
    assert_eq!((st, v["data"][0]["b64_json"].as_str()), (200, Some("iVBORw0KGgpnaWE=")), "{t}");
    let sau_ve = g.so_lan_hoi.load(Ordering::SeqCst);
    let (st, b) = chat(app, "B").await;
    assert_eq!((st, noi_dung(&b)), (200, "B xong"), "{b}");
    let (hoi_truoc_khi_gui, _) = g.luc_gui.lock().expect("khoá")[1];
    (sau_ve, hoi_truoc_khi_gui, noi_dung(&b).to_string())
}

fn kich_ban_chung(f: impl Fn(&str) -> Vec<(u64, String, bool)> + Send + Sync + 'static) -> Kieu {
    Kieu::Chung(Arc::new(f))
}

/// Ảnh đã tới và mọi tin của lượt vẽ đã `completed`, không đổi qua lần hỏi xác nhận: lượt chat kế chỉ hỏi một lần lấy mốc.
#[tokio::test(flavor = "multi_thread")]
async fn luot_ve_anh_da_xong_theo_status_thi_luot_sau_khong_cho() {
    let (g, url) = may_gia().await;
    let tam = Tam::tao();
    let app = app_co_phien(&tam, &url, &["a"]);
    let (sau_ve, hoi_truoc_khi_gui, _) = ve_roi_chat(&g, &app, true).await;
    assert_eq!(hoi_truoc_khi_gui, sau_ve + 1, "chat kế phải chỉ hỏi một lần lấy mốc rồi gửi");
    // Lần hỏi xác nhận phải cách lần thấy ảnh ít nhất một nhịp (20 ms ở nhịp test): hỏi ngay thì chẳng xác nhận được gì.
    let luc = g.luc_hoi.lock().expect("khoá").clone();
    let cach = luc[sau_ve - 1] - luc[sau_ve - 2];
    assert!(cach >= Duration::from_millis(19), "hỏi xác nhận quá sớm: {cach:?}");
}

/// Đối chứng: tin vẽ không mang `status` thì chưa chắc Muse hết viết, dấu ở lại và lượt sau vẫn chờ (không nới an toàn).
#[tokio::test(flavor = "multi_thread")]
async fn luot_ve_anh_chua_co_status_thi_luot_sau_van_cho() {
    let (g, url) = may_gia().await;
    let tam = Tam::tao();
    let app = app_co_phien(&tam, &url, &["a"]);
    let (sau_ve, hoi_truoc_khi_gui, _) = ve_roi_chat(&g, &app, false).await;
    assert!(hoi_truoc_khi_gui > sau_ve + 1, "dấu phải còn: chat kế hỏi {hoi_truoc_khi_gui} lần, sau vẽ là {sau_ve}");
}

// ── Muse dừng quá ngưỡng chờ rồi viết tiếp; trả lời dài mà chữ vẫn ra đều ──

/// Lượt A viết dở rồi im lâu hơn «chữ đứng yên `lang × 5`» (1 s ở nhịp test; 50 s thật), nên lượt B không chờ nữa mà gửi đi. Sau đó Muse
/// viết nốt tin dở của A (cùng mã tin, `seq` mới lớn hơn mốc của B) giữa lúc B đang trả lời: chữ của A không được lọt vào câu trả lời của B.
#[tokio::test(flavor = "multi_thread")]
async fn tin_dang_viet_cua_luot_truoc_viet_tiep_sau_khi_luot_sau_da_gui_khong_lot_sang() {
    let (g, url) = may_gia().await;
    let tam = Tam::tao();
    let app = app_co_phien(&tam, &url, &["a"]);
    g.dat("a", kich_ban_chung(|chu| {
        if chu == "A" {
            vec![(30, "A dở".into(), false), (2200, "A dở rồi viết nốt".into(), true)]
        } else {
            let mut b = vec![(30, "B 1".to_string(), false)];
            b.extend((2..=10).map(|i| (150, format!("B {i}"), false)));
            b.push((150, "B xong".into(), true));
            b
        }
    }));
    let (st, a) = chat(&app, "A").await;
    assert_eq!((st, noi_dung(&a)), (200, "A dở"), "{a}");
    let (st, b) = chat(&app, "B").await;
    assert_eq!((st, noi_dung(&b)), (200, "B xong"), "chữ của A lọt sang B: {b}");
}

/// Trả lời dài hơn hạn tổng `toi_da` (3 s ở nhịp test; 300 s thật) mà chữ vẫn ra đều thì phải nhận đủ: hết giờ tính theo im lặng, không theo
/// tổng thời gian.
#[tokio::test(flavor = "multi_thread")]
async fn tra_loi_dai_hon_han_tong_ma_chu_van_ra_deu_thi_nhan_du() {
    let (g, url) = may_gia().await;
    let tam = Tam::tao();
    let app = app_co_phien(&tam, &url, &["a"]);
    let buoc: Vec<(u64, String, bool)> = (1..=36)
        .scan(String::new(), |acc, i| {
            if i > 1 {
                acc.push(' ');
            }
            acc.push_str(&format!("c{i}"));
            Some((100, acc.clone(), i == 36))
        })
        .collect();
    let day_du = buoc.last().expect("bước cuối").1.clone();
    g.dat("a", kich_ban_chung(move |_| buoc.clone()));
    let bat_dau = std::time::Instant::now();
    let (st, v) = chat(&app, "dài").await;
    assert!(bat_dau.elapsed() > Duration::from_secs(3), "câu trả lời phải dài hơn hạn tổng 3 s: {:?}", bat_dau.elapsed());
    assert_eq!((st, noi_dung(&v)), (200, day_du.as_str()), "bị cắt giữa chừng: {v}");
}

/// Chữ ra đều mãi không dứt: hạn theo im lặng được lùi mỗi lần có chữ, nhưng trần cả lượt (6 s ở nhịp test; 30 phút thật) vẫn chặn lại, và
/// câu bị cắt phải báo lỗi chứ không trông như câu đủ.
#[tokio::test(flavor = "multi_thread")]
async fn chu_ra_mai_khong_dut_thi_tran_ca_luot_van_nha_khoa() {
    let (g, url) = may_gia().await;
    let tam = Tam::tao();
    let app = app_co_phien(&tam, &url, &["a"]);
    g.dat("a", kich_ban_chung(|_| (0..150).map(|i| (100, format!("câu {i}"), false)).collect()));
    let (st, v) = tokio::time::timeout(Duration::from_secs(10), chat(&app, "kể mãi")).await.expect("lượt không có trần");
    assert_eq!((st, &v["error"]["code"]), (504, &json!("timeout")), "{v}");
}

/// Máy ảo giữ kết nối mà ngừng đọc giữa lúc nhận ảnh lớn: lượt phải dừng có hạn; chưa rõ lời nhắn đã tới hay chưa nên không hỏi tài khoản
/// khác, còn câu kế thì tránh tài khoản đang dở.
#[tokio::test(flavor = "multi_thread")]
async fn may_ao_ngung_doc_giua_luc_gui_thi_dung_co_han_va_giu_dau_do_dang() {
    let (g, url) = may_gia().await;
    let tam = Tam::tao();
    let app = app_co_phien(&tam, &url, &["a", "b"]);
    g.dat("a", Kieu::NgungDoc);
    g.dat("b", tra(&["câu của b"]));
    // Phải lớn hơn hẳn bộ đệm gửi và nhận của hệ điều hành (tới khoảng 10 MB trên loopback) thì việc gửi mới đứng.
    let mut anh = ANH.to_vec();
    anh.resize(11_900_000, 0);
    let anh = base64::Engine::encode(&base64::engine::general_purpose::STANDARD, &anh);
    let nd = json!([{"type": "text", "text": "xem"}, {"type": "image_url", "image_url": {"url": format!("data:image/png;base64,{anh}")}}]);
    let than = json!({"model": "muse2api/muse", "messages": [{"role": "user", "content": nd}]});
    let (st, t) = tokio::time::timeout(Duration::from_secs(15), goi(&app, "POST", "/v1/chat/completions", than)).await.expect("gửi đứng vô hạn");
    assert!(st == 504 && t.contains("chưa rõ đã tới hay chưa"), "{st} {t}");
    assert!(g.da_nhan().is_empty(), "không được hỏi tài khoản khác");

    g.dat("a", tra(&["tài khoản a còn dở, không được nhận câu mới"]));
    let (st, b) = tokio::time::timeout(Duration::from_secs(8), chat(&app, "B")).await.expect("khoá tài khoản bị giữ");
    assert_eq!((st, noi_dung(&b)), (200, "câu của b"), "dấu dở dang trên a phải còn: {b}");
}

// ── Lượt vẽ bỏ cuộc mà ảnh tới muộn dưới mã tin mới ──

async fn ve_tao(app: &Router) -> (u16, String) {
    goi(app, "POST", "/v1/images/generations", json!({"model": "muse2api/muse-anh", "prompt": "quả táo"})).await
}

/// Lượt vẽ nhắn «Đang vẽ» (đã `completed`) rồi im; `anh_sau` là lúc ảnh tới dưới mã tin mới. Lượt khác trả lời trong khoảng một giây.
fn ve_muon(anh_sau: Option<u64>) -> Kieu {
    kich_ban_chung(move |chu| {
        if chu.contains("Generate an image") {
            let mut b = vec![(30, "Đang vẽ".to_string(), true)];
            b.extend(anh_sau.map(|ms| (ms, "[moi][anh]Ảnh của A".to_string(), true)));
            b
        } else {
            let mut b: Vec<_> = (1..=8).map(|i| (120, format!("B {i}"), false)).collect();
            b.push((120, "B xong".into(), true));
            b
        }
    })
}

#[tokio::test(flavor = "multi_thread")]
async fn anh_toi_muon_duoi_ma_tin_moi_khong_lot_sang_luot_sau() {
    let (g, url) = may_gia().await;
    let tam = Tam::tao();
    let app = app_co_phien(&tam, &url, &["a"]);
    // A bỏ cuộc sau 1 s im lặng; theo luật cũ B thấy tin «Đang vẽ» đã xong nên gửi gần như ngay, ảnh ở 1,6 s rơi đúng lúc B đang được trả lời.
    g.dat("a", ve_muon(Some(1600)));
    let (st, t) = ve_tao(&app).await;
    assert!(st == 502 && t.contains("no_image"), "{t}");
    let (st, b) = tokio::time::timeout(Duration::from_secs(8), chat(&app, "B")).await.expect("B không được treo");
    assert_eq!((st, noi_dung(&b)), (200, "B xong"), "tin của A lọt sang B: {b}");
    assert_eq!(g.luc_gui.lock().expect("khoá")[1].1, 2, "B chỉ được gửi sau khi ảnh của A đã tới");
}

#[tokio::test(flavor = "multi_thread")]
async fn tai_khoan_con_no_anh_thi_luot_sau_dung_tai_khoan_khac() {
    let (g, url) = may_gia().await;
    let tam = Tam::tao();
    let app = app_co_phien(&tam, &url, &["a", "b"]);
    g.dat("a", ve_muon(None));
    g.dat("b", tra(&["b trả lời"]));
    assert_eq!(ve_tao(&app).await.0, 502);
    let (st, v) = chat(&app, "B").await;
    assert_eq!((st, noi_dung(&v)), (200, "b trả lời"), "{v}");
    let nhan = g.da_nhan();
    assert_eq!((nhan.len(), nhan[1].0.as_str()), (2, "b"), "{nhan:?}");
}

/// Ảnh không bao giờ tới và không có tài khoản khác: lượt sau chờ tới hạn của lượt vẽ (3 s sau chữ cuối ở nhịp test) rồi vẫn được phục vụ.
#[tokio::test(flavor = "multi_thread")]
async fn anh_khong_bao_gio_toi_thi_het_han_luot_sau_van_duoc_phuc_vu() {
    let (g, url) = may_gia().await;
    let tam = Tam::tao();
    let app = app_co_phien(&tam, &url, &["a"]);
    g.dat("a", ve_muon(None));
    let bat_dau = std::time::Instant::now();
    assert_eq!(ve_tao(&app).await.0, 502);
    let (st, b) = tokio::time::timeout(Duration::from_secs(8), chat(&app, "B")).await.expect("B không được treo");
    assert_eq!((st, noi_dung(&b)), (200, "B xong"), "{b}");
    // Hạn của lượt vẽ là 3 s sau chữ cuối, rồi B trả lời mất hơn 1 s; luật cũ xong cả hai lượt trong khoảng 2,2 s.
    assert!(bat_dau.elapsed() >= Duration::from_millis(3900), "không chờ hạn của lượt vẽ: {:?}", bat_dau.elapsed());
}
