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
    let mau = b"__muse_get_401__";
    if than.windows(mau.len()).any(|b| b == mau) {
        return khung_tra_ma(luong, 401, b"{}");
    }
    khung_tra_ma(luong, 200, than)
}

fn khung_tra_ma(luong: u64, ma: u64, than: &[u8]) -> Vec<Vec<u8>> {
    let (a, b) = than.split_at(than.len() / 2);
    let dau = [f_so(1, ma), f_b(3, a)].concat();
    let sau = [f_b(1, b), f_so(2, 1)].concat();
    let mut ra = vec![];
    for (i, k) in [[f_so(1, luong), f_b(3, &dau)].concat(), [f_so(1, luong), f_b(4, &sau)].concat()].iter().enumerate() {
        let tin = f_b(1, k);
        // Mảnh 40 byte để thử phần ghép; câu trả lời dài thì mảnh to hơn, như Muse thật.
        let co = (tin.len() / 100).max(40);
        let n = tin.chunks(co).count();
        for (j, m) in tin.chunks(co).enumerate() {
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
            da_hoi = true;
            if matches!(kieu, Kieu::Ngat) {
                return;
            }
            // POST bị từ chối: trả 429 thay cho lời xác nhận, lịch sử vẫn phục vụ bình thường.
            if v["items"][0]["text"].as_str().is_some_and(|c| c.contains("__muse_post_429__")) {
                for k in khung_tra_ma(luong, 429, b"{}") {
                    let n = mm.write_message(&k, &mut dem).expect("mã hoá");
                    if ws.send(Message::binary(dem[..n].to_vec())).await.is_err() {
                        return;
                    }
                }
                continue;
            }
            // Luồng gửi bị đóng ngang (trường 5) nhưng lời nhắn đã được nhận.
            if v["items"][0]["text"].as_str().is_some_and(|c| c.contains("__muse_post_ngat__")) {
                let tin = f_b(1, &[f_so(1, luong), f_so(5, 1)].concat());
                let k = [f_so(1, luong * 10 + 9), f_so(2, 0), f_so(3, 1), f_b(4, &tin)].concat();
                let n = mm.write_message(&k, &mut dem).expect("mã hoá");
                if ws.send(Message::binary(dem[..n].to_vec())).await.is_err() {
                    return;
                }
            }
            if let Kieu::Chung(kich_ban) = &kieu {
                let chu = v["items"][0]["text"].as_str().expect("chữ").to_string();
                let may_gui = v["node_id"].clone();
                let ma = {
                    let mut ds = g.chung.lock().expect("khoá");
                    let c = ds.entry(tk.clone()).or_default();
                    let xong = c.sk.iter().filter(|e| e["event_name"] == "message.assistant" && e["payload"]["status"] == "completed").count();
                    g.luc_gui.lock().expect("khoá").push((g.so_lan_hoi.load(Ordering::SeqCst), xong));
                    c.them("message.user", json!({"message_id": format!("u{}", c.seq + 1), "content": chu,
                        "metadata": {"root_message_execution_id": format!("chay-u{}", c.seq + 1)}}));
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
                        // Dấu lượt chạy như Muse thật (đo 30/12/2026): `[thang]` trỏ đúng lượt chạy của lời nhắn, `[sau]` là kết quả trợ
                        // lý phụ trả ở lượt chạy khác, `[day]` là tin Muse khác đẩy vào, `[la]` là kiểu w2a chưa biết.
                        for (dau, chay, may) in [("[thang]", format!("chay-u{}", ma[1..].trim_end_matches("-moi")), true), ("[sau]", "chay-khac".into(), true), ("[day]", "chay-la".into(), false), ("[la]", "chay-la".into(), false)] {
                            if let Some(c) = chu.strip_prefix(dau) {
                                p["display_text"] = json!(c);
                                p["reply_to_message_id"] = json!(chay);
                                p["chat_context"] = if may { json!({"device_id": may_gui}) } else { json!({}) };
                                if dau == "[day]" {
                                    p["metadata"] = json!({"connection_sources": [{"kind": "report", "provider": "peer"}]});
                                }
                            }
                        }
                        // `[tep]tên|kiểu|đường`: sự kiện riêng mang tệp gửi kèm, đúng khuôn đo trên Muse thật 30/12/2026.
                        if let Some(c) = chu.strip_prefix("[tep]") {
                            let m: Vec<&str> = c.split('|').collect();
                            let p = json!({"message_id": format!("{ma}-tep-{}", m[0]), "chat_context": {"device_id": may_gui}, "display_text": m[0], "status": "completed",
                                "data": {"file": {"byte_len": 27, "label": m[0], "mime": m[1], "missing": false, "path": m[2]}}});
                            gg.chung.lock().expect("khoá").entry(tt.clone()).or_default().them("delta.presentation", p);
                            continue;
                        }
                        // `[tran]`: 15 tin của Muse khác đẩy mọi thứ trước đó khỏi cửa sổ lịch sử.
                        if chu == "[tran]" {
                            let mut ds = gg.chung.lock().expect("khoá");
                            let c = ds.entry(tt.clone()).or_default();
                            for i in 0..15 {
                                c.them("message.assistant", json!({"message_id": format!("{ma}-tran-{i}"), "display_text": "báo cáo", "status": "completed",
                                    "reply_to_message_id": "chay-la", "metadata": {"connection_sources": [{"kind": "report", "provider": "peer"}]}}));
                            }
                            continue;
                        }
                        // `[cu]`: câu trả lời thẳng tới muộn cho lời nhắn ĐẦU TIÊN, dưới mã tin mới, chỉ mang mã lượt chạy trong metadata.
                        if let Some(c) = chu.strip_prefix("[cu]") {
                            let p = json!({"message_id": format!("{ma}-cu"), "display_text": c, "status": "completed",
                                "metadata": {"root_message_execution_id": "chay-u1"}, "chat_context": {"device_id": may_gui}});
                            gg.chung.lock().expect("khoá").entry(tt.clone()).or_default().them("message.assistant", p);
                            continue;
                        }
                        // `[dt]`: Muse trả lời khung chat trên điện thoại của chủ nhà, cùng tài khoản.
                        if let Some(c) = chu.strip_prefix("[dt]") {
                            let p = json!({"message_id": format!("{ma}-dt"), "display_text": c, "status": "completed", "reply_to_message_id": "chay-dt",
                                "metadata": {"root_message_execution_id": "chay-dt"}, "chat_context": {"device_id": "dien-thoai"}});
                            gg.chung.lock().expect("khoá").entry(tt.clone()).or_default().them("message.assistant", p);
                            continue;
                        }
                        // Bước mở đầu bằng `[anh]` mang kèm một ảnh (bỏ tiền tố khỏi chữ), như tin vẽ xong của Muse.
                        if let Some(chu) = chu.strip_prefix("[thang]").unwrap_or(&chu).strip_prefix("[anh]") {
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
            match tep {
                "workspace/your_files/ket%20qua.txt" => "@@@TEP a.rs\nmã sửa".as_bytes().to_vec(),
                "workspace/your_files/nhi-phan.bin" => vec![0xff, 0, 1],
                _ => {
                    assert_eq!(tep, "workspace/imagine_media/t%C3%A1o%20%C4%91%E1%BB%8F.webp");
                    ANH.to_vec()
                }
            }
        } else {
            assert_eq!(duong, "/chat/history?limit=15");
            g.so_lan_hoi.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            g.luc_hoi.lock().expect("khoá").push(std::time::Instant::now());
            let mut sk = vec![json!({"event_name": "message.assistant", "seq": 7, "payload": {"message_id": "cu", "content": "tin cũ"}})];
            if matches!(kieu, Kieu::Chung(_)) {
                sk = g.chung.lock().expect("khoá").get(&tk).map(|c| c.sk.clone()).unwrap_or_default();
                // Muse thật chỉ trả 15 sự kiện gần nhất.
                sk.drain(..sk.len().saturating_sub(15));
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
    g.dat("a", Kieu::TraLoiXong(vec!["Một".into(), "Một hai".into(), "Một hai ba".into()]));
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
    assert_eq!(tep_da_nhan(&g, 0), dai.as_bytes());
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

/// Tệp đính kèm trong lời nhắn thứ `i` máy ảo nhận được.
fn tep_da_nhan(g: &Gia, i: usize) -> Vec<u8> {
    use base64::Engine as _;
    let nhan = g.nhan.lock().expect("khoá");
    let m = &nhan[i].1["items"][1];
    assert_eq!((&m["type"], &m["mime_type"], &m["filename"]), (&json!("file"), &json!("text/plain"), &json!("noi-dung.txt")));
    base64::engine::general_purpose::STANDARD.decode(m["data_base64"].as_str().expect("tệp")).expect("base64")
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

/// Tin dài vẫn phải có lời dặn độc lập trong khung chat và đủ từng byte trong tệp.
#[tokio::test(flavor = "multi_thread")]
async fn tin_dai_giu_loi_dan_doc_lap_va_du_tung_byte_tep() {
    use base64::Engine as _;
    use base64::engine::general_purpose::STANDARD as B64;

    let (g, url) = may_gia().await;
    let tam = Tam::tao();
    let app = app_co_phien(&tam, &url, &["a"]);
    g.dat("a", Kieu::TraLoiXong(vec!["Đã nhận".into()]));
    let dai = "đ".repeat(100_000);
    let (st, v) = chat(&app, &dai).await;
    assert_eq!((st, noi_dung(&v)), (200, "Đã nhận"), "{v}");
    let nhan = g.nhan.lock().expect("khoá");
    assert_eq!(nhan.len(), 1);
    let muc = &nhan[0].1["items"];
    let dan = "Tin này dài nên nằm trong tệp đính kèm «noi-dung.txt». Đọc HẾT tệp từ đầu tới cuối, đừng đoán phần chưa đọc, rồi trả lời đúng như thể toàn bộ chữ trong tệp được nhắn thẳng ở đây.";
    assert_eq!(muc[0]["text"], format!("{DOC_LAP}\n\n{dan}"));
    assert_eq!(muc[1]["type"], "file");
    assert_eq!(muc[1]["filename"], "noi-dung.txt");
    assert_eq!(B64.decode(muc[1]["data_base64"].as_str().expect("tệp")).expect("base64"), dai.as_bytes());
}

/// Tin đã hoàn thành nhưng không có chữ, tệp hay ảnh không phải là tin chưa nhận dạng.
#[tokio::test(flavor = "multi_thread")]
async fn tin_xong_rong_thi_bao_khong_co_van_ban_sau_quang_cho() {
    let (g, url) = may_gia().await;
    let tam = Tam::tao();
    let app = app_co_phien(&tam, &url, &["a"]);
    g.dat("a", Kieu::TraLoiXong(vec![String::new()]));
    let (st, v) = chat(&app, "hỏi").await;
    assert_eq!(st, 502, "{v}");
    assert_eq!(v["error"]["code"], "upstream_shape_changed", "{v}");
    assert_eq!(v["error"]["message"], "Muse: Muse trả lời không có văn bản", "{v}");
}

/// Tin trống báo xong trước, câu thật tới ngay sau dưới mã tin khác: không được báo hỏng oan.
#[tokio::test(flavor = "multi_thread")]
async fn tin_trong_xong_truoc_roi_cau_that_toi_sau_van_nhan_duoc() {
    let (g, url) = may_gia().await;
    let tam = Tam::tao();
    let app = app_co_phien(&tam, &url, &["a"]);
    g.dat("a", kich_ban(|_| vec![(30, "", true), (120, "[moi][thang]Câu thật", true)]));
    let (st, v) = chat(&app, "hỏi").await;
    assert_eq!((st, noi_dung(&v)), (200, "Câu thật"), "{v}");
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

/// Khách ngắt lượt vẽ khi chưa có ảnh: B phải đợi ảnh A tới rồi mới gửi.
#[tokio::test(flavor = "multi_thread")]
async fn khach_ngat_luot_ve_thi_b_chi_gui_sau_khi_anh_a_toi() {
    let (g, url) = may_gia().await;
    let tam = Tam::tao();
    let app = app_co_phien(&tam, &url, &["a"]);
    g.dat("a", ve_muon(Some(1600)));
    assert!(tokio::time::timeout(Duration::from_millis(300), ve_tao(&app)).await.is_err());
    assert_eq!(g.luc_gui.lock().expect("khoá").len(), 1);
    let (st, b) = tokio::time::timeout(Duration::from_secs(8), chat(&app, "B")).await.expect("B không được treo");
    assert_eq!((st, noi_dung(&b)), (200, "B xong"), "{b}");
    assert_eq!(g.luc_gui.lock().expect("khoá")[1].1, 2, "B chỉ được gửi sau khi ảnh của A đã tới");
}

/// Khách ngắt sớm, tin đã xong nhưng không có ảnh: nhả chỗ sau im_anh, không đợi hết hạn lượt vẽ.
#[tokio::test(flavor = "multi_thread")]
async fn khach_ngat_som_luot_ve_khong_co_anh_thi_b_khong_cho_het_han() {
    let (g, url) = may_gia().await;
    let tam = Tam::tao();
    let app = app_co_phien(&tam, &url, &["a"]);
    g.dat("a", kich_ban_chung(|chu| {
        if chu.contains("Generate an image") {
            vec![(30, "Đang vẽ".into(), true)]
        } else {
            vec![(30, "B xong".into(), true)]
        }
    }));
    assert!(tokio::time::timeout(Duration::from_millis(300), ve_tao(&app)).await.is_err());
    assert_eq!(g.luc_gui.lock().expect("khoá").len(), 1);
    let (st, b) = tokio::time::timeout(Duration::from_secs(8), chat(&app, "B")).await.expect("B không được treo");
    assert_eq!((st, noi_dung(&b)), (200, "B xong"), "{b}");
    let gui = g.luc_gui.lock().expect("khoá");
    let hoi = g.luc_hoi.lock().expect("khoá");
    let cho = hoi[gui[1].0 - 1] - hoi[gui[0].0];
    // Nhả sớm thì B gửi sau `im_anh` (2,4 s) kể từ chữ cuối; bỏ nhánh đó thì B phải chờ hạn, không sớm hơn 3 s sau lần đọc này.
    assert!(cho >= Duration::from_millis(2400), "B gửi quá sớm: {cho:?}");
    assert!(cho < Duration::from_millis(2850), "B chờ hết hạn lượt vẽ: {cho:?}");
}

/// Ảnh tới sau lang × 5 nhưng trước im_anh vẫn thuộc lượt vẽ đang chờ.
#[tokio::test(flavor = "multi_thread")]
async fn cho_anh_qua_nam_nhip_lang_nhung_chua_het_im_anh() {
    let (g, url) = may_gia().await;
    let tam = Tam::tao();
    let app = app_co_phien(&tam, &url, &["a"]);
    g.dat("a", ve_muon(Some(1800)));
    let (st, t) = ve_tao(&app).await;
    let v: Value = serde_json::from_str(&t).expect("json");
    assert_eq!((st, v["data"][0]["b64_json"].as_str()), (200, Some("iVBORw0KGgpnaWE=")), "{t}");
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
    // A bỏ cuộc sau quãng chờ ảnh 2,4 s, B gửi gần như ngay sau đó, ảnh ở 3 s rơi đúng lúc B đang được trả lời.
    g.dat("a", kich_ban_chung(|chu| if chu.contains("Generate an image") {
        vec![(30, "Đang vẽ".into(), true), (3000, "[moi][thang][anh]Ảnh của A".into(), true)]
    } else {
        (1..=8).map(|i| (120, format!("B {i}"), false)).chain([(120, "B xong".into(), true)]).collect()
    }));
    let (st, t) = ve_tao(&app).await;
    assert!(st == 502 && t.contains("no_image"), "{t}");
    let (st, b) = tokio::time::timeout(Duration::from_secs(8), chat(&app, "B")).await.expect("B không được treo");
    assert_eq!((st, noi_dung(&b)), (200, "B xong"), "tin của A lọt sang B: {b}");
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

/// Ảnh không bao giờ tới và không có tài khoản khác: lượt sau chờ hết quãng chờ ảnh (2,4 s sau chữ cuối ở nhịp test) rồi vẫn được phục vụ.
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
    // Lượt vẽ chờ ảnh 2,4 s sau chữ cuối, rồi B trả lời mất hơn 1 s; luật cũ xong cả hai lượt trong khoảng 2,2 s.
    assert!(bat_dau.elapsed() >= Duration::from_millis(3400), "không chờ ảnh của lượt vẽ: {:?}", bat_dau.elapsed());
}

/// Lượt vẽ xong theo status mà không có ảnh: lượt chữ sau được nhả chỗ sau quãng đứng yên `im_anh` (2,4 s ở nhịp thử),
/// trả lời xong trước hạn 3 s của lượt vẽ, không chờ tới `het_han` rồi mới gửi.
#[tokio::test(flavor = "multi_thread")]
async fn luot_ve_xong_khong_co_anh_thi_luot_sau_khong_cho_het_han() {
    let (g, url) = may_gia().await;
    let tam = Tam::tao();
    let app = app_co_phien(&tam, &url, &["a"]);
    g.dat("a", kich_ban_chung(|chu| {
        if chu.contains("Generate an image") {
            vec![(30, "Đang vẽ".to_string(), true)]
        } else {
            vec![(30, "B một".into(), false), (30, "B xong".into(), true)]
        }
    }));
    let (st, t) = ve_tao(&app).await;
    assert!(st == 502 && t.contains("no_image"), "{t}");
    let bat_dau = std::time::Instant::now();
    let (st, b) = tokio::time::timeout(Duration::from_secs(8), chat(&app, "B")).await.expect("B không được treo");
    assert_eq!((st, noi_dung(&b)), (200, "B xong"), "{b}");
    // A bỏ cuộc sau quãng chờ ảnh 2,4 s; B phải xong trước mốc hạn của lượt vẽ, tức dưới 2 s kể từ lúc B bắt đầu.
    assert!(bat_dau.elapsed() < Duration::from_millis(2000), "B chờ tới hạn của lượt vẽ: {:?}", bat_dau.elapsed());
}

/// Ảnh tới muộn nhưng còn trong quãng chờ `im_anh`: chính lượt vẽ nhận được ảnh, lượt sau không dính ảnh ấy.
#[tokio::test(flavor = "multi_thread")]
async fn anh_toi_muon_trong_quang_cho_anh_khong_lot_sang_luot_sau() {
    let (g, url) = may_gia().await;
    let tam = Tam::tao();
    let app = app_co_phien(&tam, &url, &["a"]);
    // Ảnh tới ở 1,9 s, trước khi hết quãng chờ 2,4 s tính từ chữ cuối.
    g.dat("a", ve_muon(Some(1900)));
    let (st, t) = ve_tao(&app).await;
    assert!(st == 200 && t.contains("b64_json"), "{t}");
    let (st, b) = tokio::time::timeout(Duration::from_secs(8), chat(&app, "B")).await.expect("B không được treo");
    assert_eq!((st, noi_dung(&b)), (200, "B xong"), "tin của A lọt sang B: {b}");
    assert_eq!(g.luc_gui.lock().expect("khoá")[1].1, 2, "B chỉ được gửi sau khi ảnh của A đã tới");
}

/// Câu trả lời thẳng vẫn có lúc mang `reply_to_message_id` (mã lượt chạy của chính lời nhắn). Từng bị coi là tin tự đẩy: câu có
/// trong khung chat mà khách nhận 504 (30/12/2026).
#[tokio::test(flavor = "multi_thread")]
async fn cau_tra_loi_mang_ma_luot_chay_cua_loi_nhan_van_nhan_duoc() {
    let (g, url) = may_gia().await;
    let tam = Tam::tao();
    let app = app_co_phien(&tam, &url, &["a"]);
    g.dat("a", kich_ban(|_| vec![(30, "[day]Muse khác báo cáo", true), (60, "[thang]ĐÃ NHẬN", true)]));
    let (st, v) = chat(&app, "giao việc").await;
    assert_eq!((st, noi_dung(&v)), (200, "ĐÃ NHẬN"), "{v}");
}

/// Muse giao trợ lý phụ làm rồi trả kết quả ở một lượt chạy khác; tin Muse khác đẩy vào cùng lúc thì không lẫn vào.
#[tokio::test(flavor = "multi_thread")]
async fn ket_qua_tro_ly_phu_tra_o_luot_chay_sau_van_nhan_duoc() {
    let (g, url) = may_gia().await;
    let tam = Tam::tao();
    let app = app_co_phien(&tam, &url, &["a"]);
    g.dat("a", kich_ban(|_| vec![(30, "[day]Muse khác báo cáo", true), (100, "[moi][sau]kết quả ba việc", true)]));
    let (st, v) = chat(&app, "trả kết quả").await;
    assert_eq!((st, noi_dung(&v)), (200, "kết quả ba việc"), "{v}");
}

/// Chỉ có tin Muse khác đẩy vào thì không phải câu trả lời.
#[tokio::test(flavor = "multi_thread")]
async fn chi_co_tin_tu_day_thi_khong_lay_lam_cau_tra_loi() {
    let (g, url) = may_gia().await;
    let tam = Tam::tao();
    let app = app_co_phien(&tam, &url, &["a"]);
    g.dat("a", kich_ban(|_| vec![(30, "[day]Muse khác báo cáo", true)]));
    let (st, v) = chat(&app, "hỏi").await;
    assert_eq!((st, &v["error"]["code"]), (504, &json!("timeout")), "{v}");
}

/// Muse đổi cách trả lời thành kiểu chưa biết: không nhận bừa, và phải nói rõ là có tin chứ không báo «không trả lời kịp».
#[tokio::test(flavor = "multi_thread")]
async fn tin_kieu_la_thi_bao_ro_chu_khong_bo_im_lang() {
    let (g, url) = may_gia().await;
    let tam = Tam::tao();
    let app = app_co_phien(&tam, &url, &["a"]);
    g.dat("a", kich_ban(|_| vec![(30, "[la]chữ của người dùng", true)]));
    let (st, v) = chat(&app, "hỏi").await;
    assert_eq!((st, &v["error"]["code"]), (504, &json!("upstream_shape_changed")), "{v}");
    assert!(!v.to_string().contains("chữ của người dùng"), "{v}");
}

/// Lượt A đã trả lời «đang làm» rồi trợ lý phụ mới xong, đúng lúc lượt B đang chờ: B chỉ nhận câu trả lời của mình.
#[tokio::test(flavor = "multi_thread")]
async fn ket_qua_lam_sau_cua_luot_truoc_khong_lot_sang_luot_sau() {
    let (g, url) = may_gia().await;
    let tam = Tam::tao();
    let app = app_co_phien(&tam, &url, &["a"]);
    g.dat("a", kich_ban(|chu| if chu == "A" { vec![(10, "A đang làm", true), (200, "[moi][sau]A xong", true)] } else { vec![(180, "B", true)] }));
    let (st, a) = chat(&app, "A").await;
    assert_eq!((st, noi_dung(&a)), (200, "A đang làm"), "{a}");
    let (st, b) = chat(&app, "B").await;
    assert_eq!((st, noi_dung(&b)), (200, "B"), "lượt B nhận nhầm kết quả của A: {b}");
    // Kết quả của A có thật trong lịch sử trước câu trả lời của B, kẻo bài này đạt vì A chưa kịp trả.
    let ds = g.chung.lock().expect("khoá");
    let chu: Vec<_> = ds["a"].sk.iter().filter(|e| e["event_name"] == "message.assistant").map(|e| e["payload"]["display_text"].as_str().expect("chữ")).collect();
    assert_eq!(chu, ["A đang làm", "A xong", "B"]);
}

/// Khách của lượt A ngắt ngay sau khi Muse nhận lời nhắn, chưa kịp đọc lịch sử lần nào, rồi lời nhắn A trôi khỏi cửa sổ lịch sử:
/// lượt B vẫn phải nhận ra câu trả lời muộn của A.
#[tokio::test(flavor = "multi_thread")]
async fn khach_ngat_truoc_lan_doc_dau_thi_cau_tra_loi_muon_khong_lot_sang_luot_sau() {
    let (g, url) = may_gia().await;
    let tam = Tam::tao();
    let app = app_co_phien(&tam, &url, &["a"]);
    g.dat("a", kich_ban(|chu| match chu {
        "A" => vec![(1, "[moi][sau]A phụ", false), (300, "[tran]", true)],
        _ => vec![(30, "[cu]A muộn", true), (500, "[thang]B", true)],
    }));
    let a = tokio::spawn({ let app = app.clone(); async move { chat(&app, "A").await } });
    while g.luc_gui.lock().expect("khoá").is_empty() {
        tokio::time::sleep(Duration::from_millis(1)).await;
    }
    a.abort();
    // «A phụ» chưa xong nên B phải chờ, và lời nhắn A trôi mất trong lúc B chờ.
    let (st, b) = chat(&app, "B").await;
    assert_eq!((st, noi_dung(&b)), (200, "B"), "lượt B nhận nhầm câu của A: {b}");
}

/// Kết quả trợ lý phụ đã đọc được nhưng còn đang đợi xem có câu trả lời thẳng không thì trôi khỏi cửa sổ lịch sử: vẫn phải trả.
#[tokio::test(flavor = "multi_thread")]
async fn ket_qua_tro_ly_phu_troi_khoi_lich_su_trong_luc_doi_van_nhan_duoc() {
    let (g, url) = may_gia().await;
    let tam = Tam::tao();
    let app = app_co_phien(&tam, &url, &["a"]);
    g.dat("a", kich_ban(|_| vec![(10, "[moi][sau]kết quả ba việc", true), (90, "[tran]", true)]));
    let (st, v) = chat(&app, "trả kết quả").await;
    assert_eq!((st, noi_dung(&v), &v["choices"][0]["finish_reason"]), (200, "kết quả ba việc", &json!("stop")), "{v}");
}

/// Muse trả mã bằng tệp đính kèm: người gọi nhận chữ trong tệp như khi trả lời bằng chữ. Tệp không phải chữ thì báo tên tệp.
#[tokio::test(flavor = "multi_thread")]
async fn muse_tra_bang_tep_thi_nhan_duoc_chu_trong_tep() {
    let (g, url) = may_gia().await;
    let tam = Tam::tao();
    let app = app_co_phien(&tam, &url, &["a"]);
    g.dat("a", kich_ban(|chu| match chu {
        "mã" => vec![(30, "Con gửi tệp ạ", true), (1, "[tep]ket qua.txt|text/plain|sandbox://workspace/your_files/ket qua.txt", true)],
        "nhị phân" => vec![(30, "Đây", true), (1, "[tep]nhi-phan.bin|application/zip|sandbox://workspace/your_files/nhi-phan.bin", true)],
        // Đường ra ngoài thư mục làm việc thì không tải.
        _ => vec![(30, "Đây", true), (1, "[tep]x|text/plain|sandbox://workspace/../bi-mat", true)],
    }));
    let (st, v) = chat(&app, "mã").await;
    assert_eq!((st, noi_dung(&v)), (200, "Con gửi tệp ạ\n\n@@@TEP a.rs\nmã sửa"), "{v}");
    let (st, v) = chat(&app, "nhị phân").await;
    assert_eq!((st, noi_dung(&v)), (200, "Đây\n\n[Muse gửi tệp «nhi-phan.bin» (application/zip, 27 byte), mở Muse để tải.]"), "{v}");
    let (st, v) = chat(&app, "đường lạ").await;
    assert_eq!((st, noi_dung(&v)), (200, "Đây"), "{v}");
}

/// Tin dài đi thành tệp đính kèm, đủ từng chữ; tin ngắn vẫn là chữ.
#[tokio::test(flavor = "multi_thread")]
async fn tin_dai_gui_thanh_tep_dinh_kem() {
    let (g, url) = may_gia().await;
    let tam = Tam::tao();
    let app = app_co_phien(&tam, &url, &["a"]);
    g.dat("a", kich_ban(|_| vec![(30, "xong", true)]));
    let (ngan, dai) = ("ữ".repeat(20_000), "ữ".repeat(20_001));
    for chu in [&ngan, &dai] {
        let (st, v) = chat(&app, chu).await;
        assert_eq!((st, noi_dung(&v)), (200, "xong"), "{v}");
    }
    assert_eq!(g.da_nhan()[0].1, format!("{DOC_LAP}\n\n{ngan}"));
    assert_eq!(g.nhan.lock().expect("khoá")[0].1["items"].as_array().map(Vec::len), Some(1));
    let dan = g.da_nhan()[1].1.clone();
    assert!(dan.starts_with(DOC_LAP) && dan.contains("noi-dung.txt") && dan.len() < 1_000, "{dan}");
    assert_eq!(tep_da_nhan(&g, 1), dai.as_bytes());
}

/// Chủ nhà nhắn Muse bằng điện thoại cùng lúc: câu trả lời cho điện thoại không được lọt ra API, dù tới trước hay sau câu của w2a.
#[tokio::test(flavor = "multi_thread")]
async fn cau_tra_loi_cho_may_khac_khong_lot_ra_api() {
    let (g, url) = may_gia().await;
    let tam = Tam::tao();
    let app = app_co_phien(&tam, &url, &["a"]);
    g.dat("a", kich_ban(|chu| match chu {
        "xen giữa" => vec![(30, "[dt]chuyện riêng", true), (1_500, "[thang]của w2a", true)],
        _ => vec![(30, "[dt]chuyện riêng", true)],
    }));
    let (st, v) = chat(&app, "xen giữa").await;
    assert_eq!((st, noi_dung(&v)), (200, "của w2a"), "{v}");
    let (st, v) = chat(&app, "chỉ có điện thoại").await;
    assert!(st == 504 && !v.to_string().contains("chuyện riêng"), "{st} {v}");
}

// ── Lỗi và im lặng sau khi đã gửi lời nhắn ──

/// Viết một phần rồi im, không bao giờ báo xong: khách phải biết câu có thể bị cắt, cả khi không luồng lẫn khi luồng.
#[tokio::test(flavor = "multi_thread")]
async fn im_lang_khong_thay_dau_xong_thi_bao_length() {
    let (g, url) = may_gia().await;
    let tam = Tam::tao();
    let app = app_co_phien(&tam, &url, &["a"]);
    g.dat("a", kich_ban(|_| vec![(30, "một phần", false)]));
    let (st, v) = chat(&app, "A").await;
    assert_eq!((st, noi_dung(&v)), (200, "một phần"), "{v}");
    assert_eq!(v["choices"][0]["finish_reason"], "length", "{v}");
    let than = json!({"model": "muse2api/muse", "stream": true, "messages": [{"role": "user", "content": "B"}]});
    let (st, t) = goi(&app, "POST", "/v1/chat/completions", than).await;
    assert!(st == 200 && t.contains(r#""finish_reason":"length""#), "{st} {t}");
    assert!(!t.contains(r#""finish_reason":"stop""#), "{t}");
}

#[tokio::test(flavor = "multi_thread")]
async fn chat_xong_chi_co_anh_thi_bao_loi_ngay() {
    let (g, url) = may_gia().await;
    let tam = Tam::tao();
    let app = app_co_phien(&tam, &url, &["a"]);
    g.dat("a", kich_ban_chung(|_| vec![(30, "[anh]".into(), true)]));
    let (st, v) = tokio::time::timeout(Duration::from_secs(2), chat(&app, "vẽ")).await.expect("đã xong mà vẫn chờ chữ");
    assert_eq!(st, 502, "{v}");
    assert_ne!(v["error"]["code"], "timeout", "{v}");
}

#[tokio::test(flavor = "multi_thread")]
async fn post_qua_tai_xen_lich_su_thanh_cong_thi_be_nghi_tai_khoan() {
    let (g, url) = may_gia().await;
    let tam = Tam::tao();
    let app = app_co_phien(&tam, &url, &["a", "b"]);
    g.dat("a", Kieu::TraLoiXong(vec!["không liên quan".into()]));
    g.dat("b", Kieu::TraLoiXong(vec!["câu của b".into()]));
    let (st, v) = chat(&app, "__muse_post_429__").await;
    assert_eq!(st, 429, "{v}");
    assert_eq!(g.da_nhan().into_iter().map(|x| x.0).collect::<Vec<_>>(), ["a"], "không tự gửi lại");
    g.dat("a", Kieu::TraLoiXong(vec!["không được gửi".into()]));
    for cau in ["B", "C"] {
        let (st, v) = chat(&app, cau).await;
        assert_eq!((st, noi_dung(&v)), (200, "câu của b"), "{v}");
    }
    assert_eq!(g.da_nhan().into_iter().map(|x| x.0).collect::<Vec<_>>(), ["a", "b", "b"], "bể chưa ghi quá tải");
}

/// Máy ảo đóng ngang luồng gửi mà vẫn trả lời: khách nhận đủ câu, không bị báo mất kết nối.
#[tokio::test(flavor = "multi_thread")]
async fn luong_gui_bi_dong_ngang_van_nhan_cau_tra_loi() {
    let (g, url) = may_gia().await;
    let tam = Tam::tao();
    let app = app_co_phien(&tam, &url, &["a"]);
    g.dat("a", Kieu::TraLoiXong(vec!["đủ câu".into()]));
    let (st, v) = chat(&app, "__muse_post_ngat__").await;
    assert_eq!((st, noi_dung(&v)), (200, "đủ câu"), "{v}");
    assert_eq!(g.da_nhan().len(), 1, "không tự gửi lại");
}

/// GET lịch sử trả 401 sau khi gửi: SSE báo lỗi, không kết thúc thành công hay gửi lại.
#[tokio::test(flavor = "multi_thread")]
async fn luong_mat_phien_sau_gui_thi_bao_loi_khong_gui_lai() {
    let (g, url) = may_gia().await;
    let tam = Tam::tao();
    let app = app_co_phien(&tam, &url, &["a"]);
    g.dat("a", Kieu::TraLoiXong(vec!["__muse_get_401__".into()]));
    let than = json!({"model": "muse2api/muse", "stream": true, "messages": [{"role": "user", "content": "A"}]});
    let (st, t) = goi(&app, "POST", "/v1/chat/completions", than).await;
    assert_eq!(st, 200, "{t}");
    let loi = t.lines().filter_map(|dong| dong.strip_prefix("data: "))
        .filter_map(|du| serde_json::from_str::<Value>(du).ok())
        .find(|v| v["error"].is_object()).expect("SSE phải báo lỗi");
    assert_ne!(loi["error"]["code"], "timeout", "{loi}");
    assert!(!t.contains("[DONE]") && !t.contains("\"stop\""), "{t}");
    assert_eq!(g.da_nhan().len(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn lich_su_mat_phien_sau_gui_thi_be_nghi_tai_khoan() {
    let (g, url) = may_gia().await;
    let tam = Tam::tao();
    let app = app_co_phien(&tam, &url, &["a"]);
    g.dat("a", Kieu::TraLoiXong(vec!["__muse_get_401__".into()]));
    let (st, v) = chat(&app, "A").await;
    assert_ne!(st, 200, "{v}");
    assert_ne!(v["error"]["code"], "timeout", "{v}");
    assert_eq!(g.da_nhan().len(), 1);
    g.dat("a", Kieu::TraLoiXong(vec!["không được gửi".into()]));
    let (st, v) = chat(&app, "B").await;
    assert_ne!(st, 200, "{v}");
    assert_eq!(g.da_nhan().len(), 1, "bể chưa ghi phiên hỏng");
}
