#![forbid(unsafe_code)]
//! Meta AI: chat, vẽ và sửa ảnh, tạo video qua đường WebSocket của meta.ai, với máy chủ Meta GIẢ chạy ngay trong bài thử.

use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use axum::Router;
use axum::body::{Body, to_bytes};
use axum::http::Request;
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as B64;
use futures_util::{SinkExt, StreamExt};
use may_chu::cau_hinh::CauHinh;
use may_chu::kho_web::bam_sha256;
use may_chu::{AppState, tao_router};
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::handshake::server::{Request as YeuCauWs, Response as TraWs};
use tower::ServiceExt;

const KHOA_QT: &str = "khoa-quan-tri-gia-meta-0001";
const PNG_B64: &str = "iVBORw0KGgpnaWE=";
const MP4: &[u8] = b"\0\0\0\x18ftypisomgia";

struct Tam(PathBuf);

impl Tam {
    fn tao() -> Self {
        static DEM: AtomicU64 = AtomicU64::new(0);
        let p = std::env::temp_dir().join(format!("w2a-meta-{}-{}", std::process::id(), DEM.fetch_add(1, Ordering::Relaxed)));
        fs::create_dir_all(p.join("bi_mat")).expect("tạo thư mục");
        Self(p)
    }

    fn ghi(&self, ten: &str, v: &Value) {
        fs::write(self.0.join(ten), v.to_string()).expect("ghi");
    }
}

impl Drop for Tam {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// Những gì khách gửi: (khoá tài khoản, nội dung protobuf hoặc đầu yêu cầu HTTP).
type So = Arc<Mutex<Vec<(String, Vec<u8>)>>>;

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

fn khung(loai: u8, than: &[u8]) -> Message {
    let d = (than.len() as u32).to_le_bytes();
    Message::binary([&[loai, 0, 0, d[0], d[1], d[2]], than].concat())
}

/// Khung trả lời: các mục hiển thị; bản cuối thêm Markdown và cờ hết.
fn tra(muc: &Value, cuoi: Option<&str>) -> Message {
    let muc: Vec<Value> = muc.as_array().expect("mục").iter().map(|m| json!({"view_model": {"primitive": m}})).collect();
    let mut p = f(10, json!({"sections": muc}).to_string().as_bytes());
    if let Some(c) = cuoi {
        p = [f(2, c.as_bytes()), p].concat();
    }
    let mut b = f(1, &f(4, &p));
    if cuoi.is_some() {
        b.extend([3 << 3, 1]);
    }
    khung(0x0d, &[&[1, 0], b.as_slice()].concat())
}

fn chu(c: &str) -> Value {
    json!({"__typename": "GenAIMarkdownTextUXPrimitive", "text": c})
}

/// Dấu ghi vào sổ khi một lượt bị từ chối ngay từ bắt tay hoặc tải ảnh lên (trước khi có câu hỏi).
const TU_CHOI_403: &[u8] = b"403";

/// Thân của lỗi 403 theo khoá: `kiem*` kèm dấu hiệu xác minh; `cam403` trơn không thân; `cam403json` có thân JSON nhưng khác loại.
fn than_403(khoa: &str) -> Option<&'static str> {
    match khoa {
        "kiem" | "kiem2" => Some(r#"{"type":"checkpointRequired"}"#),
        "cam403json" => Some(r#"{"type":"khac","message":"checkpointRequired"}"#),
        "cam403" | "cam403b" => Some(""),
        _ => None,
    }
}

/// Cách cư xử theo khoá: `chet` không còn hiệu lực, `tuchoi` nhận câu hỏi rồi đóng lượt, `kiem*` và `cam403*` bị 403
/// (có và không có dấu hiệu xác minh) ngay từ bắt tay hoặc từ lúc tải ảnh lên.
#[allow(clippy::result_large_err)]
async fn phuc_vu(so: So, mut tcp: TcpStream, goc: String) {
    let mut dau = [0_u8; 8];
    tcp.peek(&mut dau).await.expect("đọc");
    if !dau.starts_with(b"GET /ws/") {
        let mut b = Vec::new();
        let mut buf = [0_u8; 4096];
        while !String::from_utf8_lossy(&b).contains("\r\n\r\n") {
            let n = tcp.read(&mut buf).await.expect("đọc");
            b.extend_from_slice(&buf[..n]);
        }
        let len = String::from_utf8_lossy(&b).to_lowercase().split("\r\ncontent-length: ").nth(1).and_then(|s| s.lines().next()?.trim().parse::<usize>().ok()).unwrap_or(0);
        let het = b.windows(4).position(|w| w == b"\r\n\r\n").expect("đầu") + 4 + len;
        while b.len() < het {
            let n = tcp.read(&mut buf).await.expect("đọc");
            b.extend_from_slice(&buf[..n]);
        }
        let dau = String::from_utf8_lossy(&b).into_owned();
        if let Some(khoa) = dau.split("ecto1:").nth(1).and_then(|s| s.split(|c: char| c.is_whitespace()).next()).and_then(|k| than_403(k).map(|t| (k.to_string(), t))) {
            so.lock().expect("khoá").push((khoa.0, TU_CHOI_403.to_vec()));
            let r = format!("HTTP/1.1 403 Forbidden\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{}", khoa.1.len(), khoa.1);
            let _ = tcp.write_all(r.as_bytes()).await;
            return;
        }
        if b.starts_with(b"GET /anh-hong") {
            so.lock().expect("khoá").push((String::new(), b));
            let _ = tcp.write_all(b"HTTP/1.1 403 Forbidden\r\ncontent-length: 0\r\nconnection: close\r\n\r\n").await;
            return;
        }
        let than = if b.starts_with(b"GET /anh") { B64.decode(PNG_B64).expect("png") } else if b.starts_with(b"GET /video") { MP4.to_vec() } else { br#"{"media_id":"987654321"}"#.to_vec() };
        so.lock().expect("khoá").push((String::new(), b));
        let r = format!("HTTP/1.1 200 OK\r\ncontent-length: {}\r\nconnection: close\r\n\r\n", than.len());
        let _ = tcp.write_all(&[r.as_bytes(), &than].concat()).await;
        return;
    }
    let khoa = Arc::new(Mutex::new(String::new()));
    let k = khoa.clone();
    let so_bat_tay = so.clone();
    let xem = move |r: &YeuCauWs, p: TraWs| {
        let h = |k: &str| r.headers().get(k).and_then(|v| v.to_str().ok()).unwrap_or("").to_string();
        assert!(h("user-agent").starts_with("web2api/") && h("origin") == "https://www.meta.ai" && h("cookie").is_empty());
        let q = r.uri().query().unwrap_or("").to_string();
        let ten = q.split("Authorization=ecto1%3A").nth(1).and_then(|s| s.split('&').next()).unwrap_or("").to_string();
        if let Some(than) = than_403(&ten) {
            so_bat_tay.lock().expect("khoá").push((ten, TU_CHOI_403.to_vec()));
            return Err(tokio_tungstenite::tungstenite::http::Response::builder().status(403).body(Some(than.to_string())).expect("lỗi"));
        }
        *k.lock().expect("khoá") = ten;
        Ok(p)
    };
    let Ok(mut ws) = tokio_tungstenite::accept_hdr_async(tcp, xem).await else { return };
    let khoa = khoa.lock().expect("khoá").clone();
    let _ = ws.send(Message::binary(vec![b'\n'])).await;
    while let Some(Ok(Message::Binary(b))) = ws.next().await {
        if b[0] == 0x0f {
            let r = if khoa == "chet" { Message::binary([&[0x0f, 0xa3], &b"Unauthorized 401"[..]].concat()) } else { khung(0x0f, br#"{"code":200}"#) };
            let _ = ws.send(r).await;
            continue;
        }
        let v: Value = serde_json::from_slice(&b[8..]).expect("json");
        let pb = B64.decode(v["payload"].as_str().expect("payload")).expect("b64");
        let hoi = String::from_utf8_lossy(&pb).into_owned();
        so.lock().expect("khoá").push((khoa.clone(), pb));
        if hoi.contains("chỉ nhịp") || hoi.contains("nhịp xen chữ") {
            // Khung nhịp đều đặn; «xen chữ» thì cứ 0,6 s có thêm một khung trả lời, xong sau 1,8 s.
            for i in 1..=100 {
                tokio::time::sleep(std::time::Duration::from_millis(100)).await;
                if ws.send(khung(0x0c, &[0, 0])).await.is_err() {
                    return;
                }
                if hoi.contains("nhịp xen chữ") && i % 6 == 0 {
                    let c = "Một hai ba".split(' ').take(i / 6).collect::<Vec<_>>().join(" ");
                    let _ = ws.send(tra(&json!([chu(&c)]), (i == 18).then_some(c.as_str()))).await;
                    if i == 18 {
                        break;
                    }
                }
            }
            continue;
        }
        let nghi = json!({"__typename": "GenAIBotThinkingStatusPrimitive", "title": "đang nghĩ"});
        if hoi.contains("lặp y nguyên") || hoi.contains("chữ xen suy nghĩ") {
            // Lặp cùng một chữ, có thể xen khung chỉ báo trạng thái suy nghĩ.
            let xen = hoi.contains("chữ xen suy nghĩ");
            for i in 0..100 {
                tokio::time::sleep(std::time::Duration::from_millis(100)).await;
                let muc = if xen && i % 2 == 1 { json!([nghi]) } else { json!([chu("Chào")]) };
                if ws.send(tra(&muc, None)).await.is_err() {
                    return;
                }
            }
            continue;
        }
        let anh = json!({"__typename": "GenAIImagePrimitive", "source": {"source_type": "IMAGE_GEN"}, "full_image": {"url": format!("{goc}/anh.png?a=1")}});
        let anh_moi = json!({"__typename": "GenAIImagePrimitive", "source": {"source_type": "IMAGE_GEN"}, "full_image": {"url": format!("{goc}/anh.png?a=2")}});
        let anh_hong = json!({"__typename": "GenAIImagePrimitive", "source": {"source_type": "IMAGE_GEN"}, "full_image": {"url": format!("{goc}/anh-hong.png")}});
        let ra = if khoa == "tuchoi" {
            vec![Message::binary(vec![0x0e, 0, 0])]
        } else if hoi.contains("sửa chữ đã phát") {
            vec![tra(&json!([chu("Giá là 15")]), None), tra(&json!([chu("Giá là 12.")]), Some("Giá là 12."))]
        } else if hoi.contains("chỉ khác xuống dòng") {
            vec![tra(&json!([chu("Một"), chu("Hai")]), None), tra(&json!([]), Some("Một\nHai\nBa"))]
        } else if hoi.contains("cắt đuôi đã phát") {
            vec![tra(&json!([chu("Giá là 15")]), None), tra(&json!([chu("Giá là 1")]), Some("Giá là 1"))]
        } else if hoi.contains("chữ hoàn tất dài hơn") {
            let mut cuoi = chu("Xin chào");
            cuoi["is_final"] = json!(true);
            vec![tra(&json!([chu("Xin")]), None), tra(&json!([cuoi]), Some(""))]
        } else if hoi.contains("chữ hoàn tất ngay") {
            let mut cuoi = chu("Xin chào");
            cuoi["is_final"] = json!(true);
            vec![tra(&json!([cuoi]), Some(""))]
        } else if hoi.contains("đổi địa chỉ ảnh") {
            vec![
                tra(&json!([anh, chu("Xong.")]), None),
                tra(&json!([anh_moi, chu("Xong.")]), Some("![image](container:///mnt/a.webp)\n\nXong.")),
            ]
        } else if hoi.contains("khung giữa ít ảnh hơn") {
            vec![
                tra(&json!([anh, anh_moi]), None),
                tra(&json!([anh]), None),
                tra(&json!([]), Some("")),
            ]
        } else if hoi.contains("bốn ảnh một hỏng") {
            vec![tra(&json!([anh, anh_hong, anh, anh, chu("Xong.")]), Some("Xong."))]
        } else if hoi.contains("video không chữ") {
            let video = json!({"__typename": "GenAIVideoPrimitive", "video": {"url": format!("{goc}/video.mp4?a=1"), "mime_type": "video/mp4"}});
            vec![tra(&json!([video]), None), tra(&json!([]), Some(""))]
        } else if hoi.contains("khung cuối rỗng") {
            vec![tra(&json!([chu("Bản nháp")]), None), tra(&json!([]), Some(""))]
        } else if hoi.contains("lặp bản nháp") {
            vec![tra(&json!([chu("Bản nháp")]), None), tra(&json!([chu("Bản nháp")]), Some(""))]
        } else if hoi.contains("xác nhận bản nháp") {
            let mut cuoi = chu("Đã xong.");
            cuoi["is_final"] = json!(true);
            vec![tra(&json!([chu("Đã xong.")]), None), tra(&json!([cuoi]), Some(""))]
        } else if hoi.contains("xác nhận chữ có đuôi trắng") {
            let mut cuoi = chu("Xong. \n");
            cuoi["is_final"] = json!(true);
            vec![tra(&json!([chu("Xong. \n")]), None), tra(&json!([cuoi]), Some(""))]
        } else if hoi.contains("xác nhận chữ cùng ảnh") {
            let mut cuoi = chu("Xong.");
            cuoi["is_final"] = json!(true);
            vec![tra(&json!([chu("Xong.")]), None), tra(&json!([cuoi, anh]), Some(""))]
        } else if hoi.contains("xác nhận chữ cùng mục rỗng") {
            let mut cuoi = chu("Xong.");
            cuoi["is_final"] = json!(true);
            vec![tra(&json!([chu("Xong.")]), None), tra(&json!([cuoi, chu("")]), Some(""))]
        } else if hoi.contains("khung cuối có chữ") {
            vec![tra(&json!([chu("Bản nháp")]), None), tra(&json!([]), Some("Bản hoàn tất."))]
        } else if hoi.contains("ảnh trước bản nháp") {
            vec![tra(&json!([anh, chu("Bản nháp")]), None), tra(&json!([]), Some(""))]
        } else if hoi.contains("chỉ có ảnh") {
            vec![tra(&json!([anh]), None), tra(&json!([]), Some(""))]
        } else if hoi.contains("cấm") {
            vec![tra(&json!([chu("Tôi không vẽ")]), None), tra(&json!([chu("Tôi không vẽ được.")]), Some("Tôi không vẽ được."))]
        } else if khoa.starts_with("chu") && (hoi.contains("Create a video") || hoi.contains("image")) {
            let loi = match khoa.as_str() {
                "chu1" => "Mây trắng.",
                "chu2" => "Trời xanh.",
                "chu3" => "Gió nhẹ.",
                "chu4" => "Nắng vàng.",
                _ => "Mưa rào.",
            };
            vec![tra(&json!([chu(loi)]), Some(loi))]
        } else if hoi.contains("Create a video") {
            let video = json!({"__typename": "GenAIVideoPrimitive", "video": {"url": format!("{goc}/video.mp4?a=1"), "mime_type": "video/mp4"}});
            vec![tra(&json!([nghi, video]), None), tra(&json!([nghi, video, chu("Xong.")]), Some("![video](container:///mnt/a.mp4)\n\nXong."))]
        } else if hoi.contains("kèm ảnh") {
            // Giữa chừng chữ đứng trước ảnh; khung cuối viết lại với liên kết ảnh ở đầu ⇒ không nối dài khung trước.
            vec![tra(&json!([nghi, chu("Xong.")]), None), tra(&json!([nghi, chu("Xong."), anh]), None), tra(&json!([nghi, chu("Xong."), anh]), Some("![image](container:///mnt/a.webp)\n\nXong."))]
        } else if hoi.contains("khung lặp") {
            // Cùng tiền tố gửi lặp qua nhiều khung, có khung lùi về bản ngắn hơn, và khung cuối trùng chữ đã phát.
            vec![
                tra(&json!([nghi]), None),
                tra(&json!([nghi, chu("Chào")]), None),
                tra(&json!([nghi, chu("Chào")]), None),
                tra(&json!([nghi, chu("Chào anh")]), None),
                tra(&json!([nghi, chu("Chào anh")]), None),
                tra(&json!([nghi, chu("Chào")]), None),
                tra(&json!([nghi, chu("Chào anh")]), None),
                tra(&json!([nghi, chu("Chào anh")]), Some("Chào anh")),
            ]
        } else if hoi.contains("ảnh dở") {
            // Chữ đã phát mới là phần đầu của câu cuối (cắt giữa chữ); khung cuối chèn liên kết ảnh lên trước.
            vec![tra(&json!([nghi, chu("Xon")]), None), tra(&json!([nghi, chu("Xong."), anh]), Some("![image](container:///mnt/a.webp)\n\nXong."))]
        } else if hoi.contains("image") {
            vec![tra(&json!([nghi, anh]), None), tra(&json!([nghi, anh, chu("Xong.")]), Some("![image](container:///mnt/a.webp)\n\nXong."))]
        } else {
            let bang = json!({"__typename": "GenATableUXPrimitive", "rows": []});
            vec![
                khung(0x0c, &[0, 0]),
                tra(&json!([nghi]), None),
                tra(&json!([nghi, chu("Chào")]), None),
                tra(&json!([nghi, chu("Chào anh"), bang, chu("sau bảng")]), None),
                tra(&json!([nghi, chu("Chào anh"), bang]), Some("Chào anh\n\n| a |\n| --- |")),
            ]
        };
        for r in ra {
            if ws.send(r).await.is_err() {
                return;
            }
        }
    }
}

async fn dung(tk: &[&str]) -> (Tam, So, Router) {
    let l = TcpListener::bind("127.0.0.1:0").await.expect("mở cổng");
    let (so, goc) = (So::default(), format!("http://{}", l.local_addr().expect("địa chỉ")));
    let (s, g) = (so.clone(), goc.clone());
    tokio::spawn(async move {
        while let Ok((tcp, _)) = l.accept().await {
            tokio::spawn(phuc_vu(s.clone(), tcp, g.clone()));
        }
    });
    let tam = Tam::tao();
    tam.ghi("modules.json", &json!({"modules": [{"id": "meta-ai", "cau_hinh_cong_khai": {"goc_thu": goc}}]}));
    let phien: serde_json::Map<String, Value> = tk
        .iter()
        .enumerate()
        .map(|(i, t)| (format!("{t}@example.com"), json!({"luc": i + 1, "du_lieu": {"cookies": {"ecto_1_sess": "x"}, "access_token": format!("ecto1:{t}")}})))
        .collect();
    let khoa: Vec<Value> = [("a", "video"), ("b", "video"), ("c", "chat"), ("d", "video_tao"), ("e", "video@khac")]
        .iter()
        .map(|(c, pv)| json!({"id": format!("kh_{c}"), "nhan": "k", "bat": true, "pham_vi": [pv], "bam": bam_sha256(khoa_khach(c).as_bytes()), "so_luot": 0}))
        .collect();
    tam.ghi("khoa_khach.json", &json!({"khoa": khoa}));
    tam.ghi("bi_mat/meta-ai.json", &json!({"phien_dang_nhap_tu_dong": phien}));
    let dir = tam.0.to_string_lossy().into_owned();
    let ch = CauHinh::tu_tra_cuu(|k| match k {
        "WEB2API_DATA" => Some(dir.clone()),
        "WEB2API_ADMIN_KEY" => Some(KHOA_QT.into()),
        "WEB2API_TEST_CHO_PHEP_LOOPBACK" => Some("1".into()),
        _ => None,
    });
    (tam, so, tao_router(AppState::moi(ch).expect("AppState")))
}

fn khoa_khach(c: &str) -> String {
    format!("w2a_{}", c.repeat(43))
}

/// Gọi bằng khoá bất kỳ; `than` rỗng là GET.
async fn gui(app: &Router, duong: &str, khoa: Option<&str>, kieu: &str, than: Option<Vec<u8>>) -> (u16, Vec<u8>) {
    let mut yc = Request::builder().method(if than.is_some() { "POST" } else { "GET" }).uri(duong).header("host", "testserver").header("content-type", kieu);
    if let Some(k) = khoa {
        yc = yc.header("authorization", format!("Bearer {k}"));
    }
    let yc = yc
        .extension(axum::extract::ConnectInfo(std::net::SocketAddr::from(([127, 0, 0, 1], 1234))))
        .body(Body::from(than.unwrap_or_default()))
        .expect("yêu cầu");
    let r = app.clone().oneshot(yc).await.expect("gọi");
    (r.status().as_u16(), to_bytes(r.into_body(), 1 << 20).await.expect("thân").to_vec())
}

/// Gửi yêu cầu video rồi hỏi tới khi xong; trả (mã, trạng thái cuối).
async fn lam_video(app: &Router, khoa: &str, kieu: &str, than: Vec<u8>) -> (String, Value) {
    let (ma, b) = gui(app, "/v1/videos", Some(khoa), kieu, Some(than)).await;
    let mut v: Value = serde_json::from_slice(&b).expect("json");
    assert_eq!((ma, v["status"].as_str(), v["object"].as_str()), (200, Some("in_progress"), Some("video")), "{v}");
    let id = v["id"].as_str().expect("id").to_string();
    for _ in 0..100 {
        if v["status"] != "in_progress" {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        let (ma, b) = gui(app, &format!("/v1/videos/{id}"), Some(khoa), "", None).await;
        assert_eq!(ma, 200);
        v = serde_json::from_slice(&b).expect("json");
    }
    (id, v)
}

async fn goi(app: &Router, duong: &str, than: Value) -> (u16, String) {
    let yc = Request::post(duong)
        .header("host", "testserver")
        .header("authorization", format!("Bearer {KHOA_QT}"))
        .header("content-type", "application/json")
        .extension(axum::extract::ConnectInfo(std::net::SocketAddr::from(([127, 0, 0, 1], 1234))))
        .body(Body::from(than.to_string()))
        .expect("yêu cầu");
    let r = app.clone().oneshot(yc).await.expect("gọi");
    let ma = r.status().as_u16();
    (ma, String::from_utf8_lossy(&to_bytes(r.into_body(), 1 << 20).await.expect("thân")).into_owned())
}

fn hoi(model: &str, stream: bool) -> Value {
    json!({"model": model, "stream": stream, "messages": [{"role": "user", "content": "xin chào"}]})
}

fn co(b: &[u8], c: &[u8]) -> bool {
    b.windows(c.len()).any(|w| w == c)
}

#[tokio::test(flavor = "multi_thread")]
async fn chat_doi_tai_khoan_khi_khoa_chet_va_gui_dung_che_do() {
    let (_tam, so, app) = dung(&["chet", "tot"]).await;
    let (ma, t) = goi(&app, "/v1/chat/completions", hoi("meta-ai/thinking", false)).await;
    let v: Value = serde_json::from_str(&t).expect("json");
    assert_eq!((ma, v["choices"][0]["message"]["content"].as_str(), v["model"].as_str()), (200, Some("Chào anh\n\n| a |\n| --- |"), Some("meta-ai/thinking")), "{t}");
    let g = so.lock().expect("khoá").clone();
    assert_eq!(g.len(), 1, "khoá chết thì chưa kịp gửi câu hỏi");
    assert!(g[0].0 == "tot" && co(&g[0].1, b"MODE_THINKING") && co(&g[0].1, "xin chào".as_bytes()));
    assert!(!co(&g[0].1, b"HUMAN_AGENT") && !co(&g[0].1, b"Mozilla"), "không tự nhận là người hay trình duyệt");
}

#[tokio::test(flavor = "multi_thread")]
async fn luong_phat_tung_phan_va_bang_chi_phat_o_ban_cuoi() {
    let (_tam, _, app) = dung(&["tot"]).await;
    let (ma, t) = goi(&app, "/v1/chat/completions", hoi("meta-ai/fast", true)).await;
    let ds: Vec<String> = t
        .lines()
        .filter_map(|l| serde_json::from_str::<Value>(l.strip_prefix("data: ")?).ok()?["choices"][0]["delta"]["content"].as_str().map(str::to_string))
        .collect();
    assert_eq!((ma, ds), (200, vec!["Chào".to_string(), " anh".into(), "\n\n| a |\n| --- |".into()]), "{t}");
    assert!(t.ends_with("data: [DONE]\n\n"));
}

#[tokio::test(flavor = "multi_thread")]
async fn loi_noi_dung_su_that() {
    let (_tam, so, app) = dung(&["tuchoi", "tot"]).await;
    assert_eq!(goi(&app, "/v1/chat/completions", hoi("meta-ai/fast", false)).await.0, 502);
    assert_eq!(so.lock().expect("khoá").len(), 1, "Meta từ chối nội dung thì không đổi sang tài khoản khác");
    assert_eq!(goi(&app, "/v1/chat/completions", hoi("meta-ai/khong-co", false)).await.0, 404);
    let (_tam, _, app) = dung(&["tot"]).await;
    let (ma, t) = goi(&app, "/v1/images/generations", json!({"model": "meta-ai/imagine", "prompt": "cấm"})).await;
    assert!(ma == 502 && t.contains("Tôi không vẽ được."), "{t}");
    let (_tam, _, app) = dung(&["chet"]).await;
    let (ma, t) = goi(&app, "/v1/chat/completions", hoi("meta-ai/fast", false)).await;
    assert!(ma == 503 && t.contains("đăng nhập"), "{t}");
}

/// Thứ tự các tài khoản đã gửi câu hỏi, bỏ qua lượt tải tệp.
fn thu_tu_hoi(so: &So) -> Vec<String> {
    so.lock().expect("khoá").iter().filter(|(k, _)| !k.is_empty()).map(|(k, _)| k.clone()).collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn anh_tra_chu_thi_sang_tai_khoan_ke_va_chi_nghi_anh() {
    let (_tam, so, app) = dung(&["chu1", "tot"]).await;
    let ve = |prompt: &str| json!({"model": "meta-ai/imagine", "prompt": prompt});
    for _ in 0..2 {
        let (ma, t) = goi(&app, "/v1/images/generations", ve("quả táo")).await;
        let v: Value = serde_json::from_str(&t).expect("json");
        assert_eq!((ma, v["data"][0]["b64_json"].as_str()), (200, Some(PNG_B64)), "{t}");
    }
    assert_eq!(thu_tu_hoi(&so), ["chu1", "tot", "tot"]);
    // Tài khoản đầu đã nghỉ ảnh, không chỉ bị xếp sau.
    let (ma, t) = goi(&app, "/v1/images/generations", ve("cấm")).await;
    assert!(ma == 502 && t.contains("no_image"), "{t}");
    assert_eq!(thu_tu_hoi(&so), ["chu1", "tot", "tot", "tot"]);
    assert_eq!(goi(&app, "/v1/chat/completions", hoi("meta-ai/fast", false)).await.0, 200);
    assert_eq!(da_hoi(&so, "chu1"), 2);
}

#[tokio::test(flavor = "multi_thread")]
async fn anh_nam_tai_khoan_tra_chu_chi_thu_ba_va_khong_ghi_het_han_muc() {
    let (_tam, so, app) = dung(&["chu1", "chu2", "chu3", "chu4", "chu5"]).await;
    for (lan, loi) in ["Gió nhẹ.", "Mây trắng.", "Nắng vàng."].into_iter().enumerate() {
        let (ma, t) = goi(&app, "/v1/images/generations", json!({"model": "meta-ai/imagine", "prompt": "quả táo"})).await;
        let v: Value = serde_json::from_str(&t).expect("json");
        assert_eq!((ma, v["error"]["code"].as_str()), (502, Some("no_image")), "{t}");
        assert!(v["error"]["message"].as_str().is_some_and(|m| m.contains(loi)), "{t}");
        assert_eq!(thu_tu_hoi(&so).len(), (lan + 1) * 3);
    }
    // Cả ba tài khoản đầu đều được thử lại, không tài khoản nào bị ghi nghỉ.
    assert_eq!(thu_tu_hoi(&so), ["chu1", "chu2", "chu3", "chu4", "chu5", "chu1", "chu2", "chu3", "chu4"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn ve_nhieu_anh_va_sua_anh_co_dinh_kem() {
    let (_tam, so, app) = dung(&["tot"]).await;
    let (ma, t) = goi(&app, "/v1/images/generations", json!({"model": "meta-ai/imagine", "prompt": "quả táo", "size": "1792x1024", "n": 2})).await;
    let v: Value = serde_json::from_str(&t).expect("json");
    assert_eq!((ma, v["data"].as_array().map(Vec::len), v["data"][0]["b64_json"].as_str()), (200, Some(2), Some(PNG_B64)), "{t}");
    assert!(so.lock().expect("khoá").iter().any(|(_, b)| co(b, b"Aspect ratio 16:9")));
    so.lock().expect("khoá").clear();

    let png = B64.decode(PNG_B64).expect("png");
    let mut than = b"--ranh\r\ncontent-disposition: form-data; name=\"model\"\r\n\r\nmeta-ai/imagine\r\n--ranh\r\ncontent-disposition: form-data; name=\"prompt\"\r\n\r\nxanh\r\n--ranh\r\ncontent-disposition: form-data; name=\"image\"; filename=\"a.png\"\r\ncontent-type: image/png\r\n\r\n".to_vec();
    than.extend_from_slice(&png);
    than.extend_from_slice(b"\r\n--ranh--\r\n");
    let yc = Request::post("/v1/images/edits")
        .header("host", "testserver")
        .header("authorization", format!("Bearer {KHOA_QT}"))
        .header("content-type", "multipart/form-data; boundary=ranh")
        .extension(axum::extract::ConnectInfo(std::net::SocketAddr::from(([127, 0, 0, 1], 1234))))
        .body(Body::from(than))
        .expect("yêu cầu");
    let r = app.clone().oneshot(yc).await.expect("gọi");
    assert_eq!(r.status().as_u16(), 200, "{:?}", to_bytes(r.into_body(), 1 << 20).await);
    let g = so.lock().expect("khoá").clone();
    let len = String::from_utf8_lossy(&g[0].1).to_lowercase();
    assert!(len.starts_with("post /gen_ai_document_gen_ai_tenant/") && len.contains("authorization: oauth ecto1:tot") && len.contains("x-entity-type: image/png"), "{len}");
    let dinh = f(3, &[f(1, &[&[8][..], &vi(987_654_321)].concat()), vec![2 << 3, 1]].concat());
    assert!(co(&g[1].1, "<|attachment:0|> Edit".as_bytes()) && co(&g[1].1, &dinh[2..]), "mã ảnh phải là số");
}

#[tokio::test(flavor = "multi_thread")]
async fn tao_video_that_su_ra_tep_va_dung_khung_hinh() {
    let (_tam, so, app) = dung(&["chet", "tot"]).await;
    let (_, b) = gui(&app, "/v1/models", Some(KHOA_QT), "", None).await;
    let ds: Value = serde_json::from_slice(&b).expect("json");
    assert!(ds["data"].as_array().expect("ds").iter().any(|m| m["id"] == "meta-ai/video" && m["kha_nang"] == json!(["video"])), "{ds}");
    let than = json!({"model": "meta-ai/video", "prompt": "thuyền giấy", "size": "720x1280"}).to_string();
    let (id, v) = lam_video(&app, KHOA_QT, "application/json", than.into_bytes()).await;
    assert!(id.starts_with("meta-ai:") && v["status"] == "completed" && v["progress"] == 100 && v["error"].is_null(), "{v}");
    assert_eq!(gui(&app, &format!("/v1/videos/{id}/content"), Some(KHOA_QT), "", None).await, (200, MP4.to_vec()));
    assert!(so.lock().expect("khoá").iter().any(|(_, b)| co(b, "Create a video. Aspect ratio 9:16.\n\nthuyền giấy".as_bytes())));
    so.lock().expect("khoá").clear();

    // Biểu mẫu như SDK openai, kèm ảnh mở đầu.
    let mut than = b"--ranh\r\ncontent-disposition: form-data; name=\"model\"\r\n\r\nmeta-ai/video\r\n--ranh\r\ncontent-disposition: form-data; name=\"prompt\"\r\n\r\nxanh\r\n--ranh\r\ncontent-disposition: form-data; name=\"input_reference\"; filename=\"a.png\"\r\ncontent-type: image/png\r\n\r\n".to_vec();
    than.extend_from_slice(&B64.decode(PNG_B64).expect("png"));
    than.extend_from_slice(b"\r\n--ranh--\r\n");
    let (_, v) = lam_video(&app, KHOA_QT, "multipart/form-data; boundary=ranh", than).await;
    assert_eq!(v["status"], "completed", "{v}");
    assert!(so.lock().expect("khoá").iter().any(|(_, b)| co(b, "<|attachment:0|> Create a video that brings the attached image to life.".as_bytes())));

    // Meta trả lời bằng chữ thay cho video: báo đúng lời của Meta, không có tệp để tải.
    let (id, v) = lam_video(&app, KHOA_QT, "application/json", json!({"model": "meta-ai/video", "prompt": "cấm"}).to_string().into_bytes()).await;
    assert!(v["status"] == "failed" && v["error"]["code"] == "no_video" && v["error"]["message"].as_str().is_some_and(|m| m.contains("Tôi không vẽ được.")), "{v}");
    assert_eq!(gui(&app, &format!("/v1/videos/{id}/content"), Some(KHOA_QT), "", None).await.0, 409);
    for sai in [json!({"model": "meta-ai/video"}), json!({"model": "meta-ai/video", "prompt": "a", "size": "to"}), json!({"model": "meta-ai/video", "prompt": "a", "input_reference": "http://vi.du/a.png"})] {
        assert_eq!(gui(&app, "/v1/videos", Some(KHOA_QT), "application/json", Some(sai.to_string().into_bytes())).await.0, 400, "{sai}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn video_tra_chu_thi_sang_tai_khoan_ke_va_chi_nghi_video() {
    let (_tam, so, app) = dung(&["chu1", "tot"]).await;
    let than = |prompt: &str| json!({"model": "meta-ai/video", "prompt": prompt}).to_string().into_bytes();
    for _ in 0..2 {
        let (id, v) = lam_video(&app, KHOA_QT, "application/json", than("thuyền giấy")).await;
        assert_eq!(v["status"], "completed", "{v}");
        assert_eq!(gui(&app, &format!("/v1/videos/{id}/content"), Some(KHOA_QT), "", None).await, (200, MP4.to_vec()));
    }
    assert_eq!(thu_tu_hoi(&so), ["chu1", "tot", "tot"]);
    // Khi tài khoản thứ hai cũng trả chữ, không thử lại tài khoản đã nghỉ video.
    let (_, v) = lam_video(&app, KHOA_QT, "application/json", than("cấm")).await;
    assert_eq!(v["error"]["code"], "no_video", "{v}");
    assert_eq!(thu_tu_hoi(&so), ["chu1", "tot", "tot", "tot"]);
    so.lock().expect("khoá").clear();
    assert_eq!(goi(&app, "/v1/chat/completions", hoi("meta-ai/fast", false)).await.0, 200);
    assert_eq!(thu_tu_hoi(&so), ["chu1"]);
    let (ma, t) = goi(&app, "/v1/images/generations", json!({"model": "meta-ai/imagine", "prompt": "quả táo"})).await;
    assert_eq!(ma, 200, "{t}");
    assert_eq!(thu_tu_hoi(&so), ["chu1", "chu1", "tot"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn video_nam_tai_khoan_tra_chu_chi_thu_ba_va_khong_ghi_het_han_muc() {
    let (_tam, so, app) = dung(&["chu1", "chu2", "chu3", "chu4", "chu5"]).await;
    let than = || json!({"model": "meta-ai/video", "prompt": "thuyền giấy"}).to_string().into_bytes();
    for (lan, loi) in ["Gió nhẹ.", "Mây trắng.", "Nắng vàng."].into_iter().enumerate() {
        let (_, v) = lam_video(&app, KHOA_QT, "application/json", than()).await;
        assert!(v["status"] == "failed" && v["error"]["code"] == "no_video", "{v}");
        assert!(v["error"]["message"].as_str().is_some_and(|m| m.contains(loi)), "{v}");
        assert_eq!(thu_tu_hoi(&so).len(), (lan + 1) * 3);
    }
    assert_eq!(thu_tu_hoi(&so), ["chu1", "chu2", "chu3", "chu4", "chu5", "chu1", "chu2", "chu3", "chu4"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn video_xep_sau_truoc_khi_cat_hang_du_tru() {
    let (_tam, so, app) = dung(&["chu1", "chu2", "chu3", "chu4", "chu5", "chu6", "tot", "chu7", "chu8"]).await;
    let than = || json!({"model": "meta-ai/video", "prompt": "thuyền giấy"}).to_string().into_bytes();
    for _ in 0..2 {
        let (_, v) = lam_video(&app, KHOA_QT, "application/json", than()).await;
        assert_eq!(v["error"]["code"], "no_video", "{v}");
    }
    let (_, v) = lam_video(&app, KHOA_QT, "application/json", than()).await;
    assert_eq!(v["status"], "completed", "{v}");
    assert_eq!(thu_tu_hoi(&so), ["chu1", "chu2", "chu3", "chu4", "chu5", "chu6", "tot"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn video_chi_nguoi_tao_moi_xem_duoc() {
    let (tam, _, app) = dung(&["tot"]).await;
    let than = || json!({"model": "meta-ai/video", "prompt": "a"}).to_string().into_bytes();
    let (a, b) = (khoa_khach("a"), khoa_khach("b"));
    let (id, v) = lam_video(&app, &a, "application/json", than()).await;
    assert_eq!(v["status"], "completed");
    let (hoi, tai) = (format!("/v1/videos/{id}"), format!("/v1/videos/{id}/content"));
    let khong_khoa = [gui(&app, "/v1/videos", None, "application/json", Some(than())).await.0, gui(&app, &hoi, None, "", None).await.0, gui(&app, &tai, None, "", None).await.0];
    assert_eq!(khong_khoa, [401; 3]);
    let chi_chat = khoa_khach("c");
    let thieu_quyen = [
        gui(&app, "/v1/videos", Some(&chi_chat), "application/json", Some(than())).await.0,
        gui(&app, &hoi, Some(&chi_chat), "", None).await.0,
        gui(&app, &tai, Some(&chi_chat), "", None).await.0,
        gui(&app, &tai, Some(&khoa_khach("d")), "", None).await.0,
        gui(&app, "/v1/videos", Some(&khoa_khach("e")), "application/json", Some(than())).await.0,
    ];
    assert_eq!(thieu_quyen, [403; 5]);
    assert_eq!(gui(&app, "/v1/videos", Some(&khoa_khach("d")), "application/json", Some(than())).await.0, 200, "khoá chỉ có quyền tạo vẫn tạo được");
    // Đổi mã sang video của người khác: như không có.
    for (duong, khoa) in [(&hoi, b.as_str()), (&tai, b.as_str()), (&tai, KHOA_QT)] {
        assert_eq!(gui(&app, duong, Some(khoa), "", None).await.0, 404);
    }
    let trong = id.rsplit(':').next().expect("mã");
    for ma in [format!("khac:{trong}"), trong.to_string(), "meta-ai:..".into(), "meta-ai:..%2F..%2Fbi_mat".into()] {
        assert_eq!(gui(&app, &format!("/v1/videos/{ma}"), Some(&a), "", None).await.0, 404, "{ma}");
    }
    assert_eq!(gui(&app, &tai, Some(&a), "", None).await, (200, MP4.to_vec()));

    // Máy chủ khởi động lại giữa chừng thì báo hỏng; quá hai ngày thì xoá hẳn.
    let so = tam.0.join("video").join(trong).join("video.json");
    let mut v: Value = serde_json::from_slice(&fs::read(&so).expect("sổ")).expect("json");
    (v["trang_thai"], v["lan_chay"]) = (json!("in_progress"), json!("lan-truoc"));
    fs::write(&so, v.to_string()).expect("ghi");
    let (_, r) = gui(&app, &hoi, Some(&a), "", None).await;
    assert_eq!(serde_json::from_slice::<Value>(&r).expect("json")["error"]["code"], "server_restarted");
    v["tao"] = json!(1);
    fs::write(&so, v.to_string()).expect("ghi");
    assert_eq!(gui(&app, &hoi, Some(&a), "", None).await.0, 404);
    assert!(!so.exists());
}

// ── 403 và lặp chữ (25/12) ──

/// Số lần khoá `k` bị từ chối 403 (bắt tay hoặc tải ảnh lên).
fn bi_403(so: &So, k: &str) -> usize {
    so.lock().expect("khoá").iter().filter(|(t, b)| t == k && b == TU_CHOI_403).count()
}

/// Số câu hỏi đã tới được máy chủ giả bằng khoá `k`.
fn da_hoi(so: &So, k: &str) -> usize {
    so.lock().expect("khoá").iter().filter(|(t, b)| t == k && b != TU_CHOI_403 && !b.is_empty()).count()
}

#[tokio::test(flavor = "multi_thread")]
async fn tu_choi_403_tron_thi_thu_tai_khoan_sau_va_chi_ghi_so_khi_tai_khoan_sau_lam_duoc() {
    for loai in ["cam403", "cam403json"] {
        let (_tam, so, app) = dung(&[loai, "tot"]).await;
        let (ma, t) = goi(&app, "/v1/chat/completions", hoi("meta-ai/fast", false)).await;
        assert_eq!(ma, 200, "{loai}: 403 trơn không được chặn lựa chọn cuối: {t}");
        assert_eq!((bi_403(&so, loai), da_hoi(&so, "tot")), (1, 1), "{loai}");
        // Tài khoản sau làm được ⇒ tài khoản bị 403 mới ghi sổ nghỉ: lượt sau không thử lại nó.
        assert_eq!(goi(&app, "/v1/chat/completions", hoi("meta-ai/fast", false)).await.0, 200);
        assert_eq!((bi_403(&so, loai), da_hoi(&so, "tot")), (1, 2), "{loai}: đã ghi sổ nghỉ thì không thử lại ở lượt sau");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn moi_tai_khoan_cung_403_tron_thi_tra_loi_goc_va_khong_danh_dau_ai() {
    for tk in [&["cam403", "cam403b"][..], &["cam403"][..]] {
        let (_tam, so, app) = dung(tk).await;
        for lan in 1..=2 {
            let (ma, t) = goi(&app, "/v1/chat/completions", hoi("meta-ai/fast", false)).await;
            assert!(ma == 502 && t.contains("403") && t.contains("upstream_forbidden"), "{tk:?} lần {lan}: {ma} {t}");
            assert!(!t.contains("tự làm mới") && !t.contains("xác minh"), "403 trơn không được đổ cho phiên hay xác minh: {t}");
            // Không ai bị đánh dấu ⇒ lần sau vẫn thử đủ mọi tài khoản.
            for k in tk {
                assert_eq!(bi_403(&so, k), lan, "{tk:?} {k} lần {lan}");
            }
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn tu_choi_403_kem_checkpoint_la_can_xac_minh_khac_voi_phien_het_han() {
    let (_tam, so, app) = dung(&["kiem", "tot"]).await;
    assert_eq!(goi(&app, "/v1/chat/completions", hoi("meta-ai/fast", false)).await.0, 200);
    assert_eq!(goi(&app, "/v1/chat/completions", hoi("meta-ai/fast", false)).await.0, 200);
    assert_eq!(bi_403(&so, "kiem"), 1, "cần xác minh là việc của người: ghi sổ ngay, không thử lại ở lượt sau");

    let (_tam, so, app) = dung(&["kiem", "kiem2"]).await;
    for _ in 0..2 {
        let (ma, t) = goi(&app, "/v1/chat/completions", hoi("meta-ai/fast", false)).await;
        assert!(ma == 503 && t.contains("xác minh") && !t.contains("tự làm mới"), "{ma} {t}");
    }
    assert_eq!((bi_403(&so, "kiem"), bi_403(&so, "kiem2")), (1, 1), "đã ghi sổ thì không gọi lại Meta");

    // Khoá hết hiệu lực (401) vẫn là «đăng nhập lại», không lẫn với xác minh.
    let (_tam, _, app) = dung(&["chet"]).await;
    let (ma, t) = goi(&app, "/v1/chat/completions", hoi("meta-ai/fast", false)).await;
    assert!(ma == 503 && t.contains("tự làm mới") && !t.contains("xác minh"), "{ma} {t}");
}

#[tokio::test(flavor = "multi_thread")]
async fn tai_anh_len_bi_403_cung_phan_loai_theo_cau_truc() {
    let sua = |app: &Router| {
        let than = b"--ranh\r\ncontent-disposition: form-data; name=\"model\"\r\n\r\nmeta-ai/imagine\r\n--ranh\r\ncontent-disposition: form-data; name=\"prompt\"\r\n\r\nxanh\r\n--ranh\r\ncontent-disposition: form-data; name=\"image\"; filename=\"a.png\"\r\ncontent-type: image/png\r\n\r\n"
            .iter()
            .chain(&B64.decode(PNG_B64).expect("png"))
            .chain(b"\r\n--ranh--\r\n")
            .copied()
            .collect::<Vec<u8>>();
        let yc = Request::post("/v1/images/edits")
            .header("host", "testserver")
            .header("authorization", format!("Bearer {KHOA_QT}"))
            .header("content-type", "multipart/form-data; boundary=ranh")
            .extension(axum::extract::ConnectInfo(std::net::SocketAddr::from(([127, 0, 0, 1], 1234))))
            .body(Body::from(than))
            .expect("yêu cầu");
        let app = app.clone();
        async move {
            let r = app.oneshot(yc).await.expect("gọi");
            (r.status().as_u16(), String::from_utf8_lossy(&to_bytes(r.into_body(), 1 << 20).await.expect("thân")).into_owned())
        }
    };
    let (_tam, so, app) = dung(&["cam403", "tot"]).await;
    let (ma, t) = sua(&app).await;
    assert_eq!((ma, bi_403(&so, "cam403")), (200, 1), "{t}");
    let (_tam, so, app) = dung(&["kiem"]).await;
    for _ in 0..2 {
        let (ma, t) = sua(&app).await;
        assert!(ma == 503 && t.contains("xác minh"), "{ma} {t}");
    }
    assert_eq!(bi_403(&so, "kiem"), 1);
}

/// Câu trả lời có ảnh: khung cuối là «![image](container://…)\n\nXong.», còn chữ đã phát chỉ là «Xong.».
fn hoi_co_anh(stream: bool) -> Value {
    json!({"model": "meta-ai/fast", "stream": stream, "messages": [{"role": "user", "content": "vẽ giúp, kèm ảnh"}]})
}

fn la_cuoi(c: &str) -> bool {
    c.starts_with("![image](http://127.0.0.1:") && c.ends_with("/anh.png?a=1)\n\nXong.")
}

#[tokio::test(flavor = "multi_thread")]
async fn chat_khong_stream_co_anh_tra_chu_cuoi_khong_lap_chu() {
    let (_tam, _, app) = dung(&["tot"]).await;
    let (ma, t) = goi(&app, "/v1/chat/completions", hoi_co_anh(false)).await;
    let v: Value = serde_json::from_str(&t).expect("json");
    let c = v["choices"][0]["message"]["content"].as_str().unwrap_or_default();
    assert!(ma == 200 && la_cuoi(c) && c.matches("Xong.").count() == 1, "{ma} {t}");
}

/// Các `delta.content` của một luồng SSE, theo thứ tự.
fn cac_delta(t: &str) -> Vec<String> {
    t.lines()
        .filter_map(|l| serde_json::from_str::<Value>(l.strip_prefix("data: ")?).ok()?["choices"][0]["delta"]["content"].as_str().map(str::to_string))
        .collect()
}

fn hoi_theo(chu: &str, stream: bool) -> Value {
    json!({"model": "meta-ai/fast", "stream": stream, "messages": [{"role": "user", "content": chu}]})
}

#[tokio::test(flavor = "multi_thread")]
async fn khung_cuoi_rong_khong_tra_ban_nhap() {
    let (_tam, _, app) = dung(&["tot"]).await;
    let (ma, t) = goi(&app, "/v1/chat/completions", hoi_theo("khung cuối rỗng", false)).await;
    let v: Value = serde_json::from_str(&t).expect("json");
    assert_eq!((ma, v["error"]["code"].as_str()), (502, Some("upstream_error")), "{t}");
    assert!(!t.contains("Bản nháp"), "{t}");
}

#[tokio::test(flavor = "multi_thread")]
async fn khung_cuoi_rong_sau_khi_phat_chu_thi_ket_luong_bang_loi() {
    let (_tam, _, app) = dung(&["tot"]).await;
    let (ma, t) = goi(&app, "/v1/chat/completions", hoi_theo("khung cuối rỗng", true)).await;
    assert_eq!((ma, cac_delta(&t)), (200, vec!["Bản nháp".to_string()]), "{t}");
    let ds: Vec<Value> = t.lines().filter_map(|l| l.strip_prefix("data: ")).map(|s| serde_json::from_str(s).expect("khung JSON")).collect();
    assert_eq!(ds.last().expect("khung cuối")["error"]["code"], "upstream_error", "{t}");
    assert!(ds.iter().all(|v| v["choices"][0]["finish_reason"] != "stop"), "{t}");
}

#[tokio::test(flavor = "multi_thread")]
async fn lap_ban_nhap_khong_phai_xac_nhan_hoan_tat() {
    let (_tam, _, app) = dung(&["tot"]).await;
    let (ma, t) = goi(&app, "/v1/chat/completions", hoi_theo("lặp bản nháp", false)).await;
    let v: Value = serde_json::from_str(&t).expect("json");
    assert_eq!((ma, v["error"]["code"].as_str()), (502, Some("upstream_error")), "{t}");
    assert!(!t.contains("Bản nháp"), "{t}");

    let (ma, t) = goi(&app, "/v1/chat/completions", hoi_theo("lặp bản nháp", true)).await;
    assert_eq!((ma, cac_delta(&t)), (200, vec!["Bản nháp".to_string()]), "{t}");
    let ds: Vec<Value> = t.lines().filter_map(|l| l.strip_prefix("data: ")).map(|s| serde_json::from_str(s).expect("khung JSON")).collect();
    assert_eq!(ds.last().expect("khung cuối")["error"]["code"], "upstream_error", "{t}");
    assert!(ds.iter().all(|v| v["choices"][0]["finish_reason"] != "stop"), "{t}");
}

#[tokio::test(flavor = "multi_thread")]
async fn xac_nhan_chu_co_duoi_trang_khong_lap_chu() {
    let (_tam, _, app) = dung(&["tot"]).await;
    let (ma, t) = goi(&app, "/v1/chat/completions", hoi_theo("xác nhận chữ có đuôi trắng", false)).await;
    let v: Value = serde_json::from_str(&t).expect("json");
    assert_eq!((ma, v["choices"][0]["message"]["content"].as_str()), (200, Some("Xong.")), "{t}");

    let (ma, t) = goi(&app, "/v1/chat/completions", hoi_theo("xác nhận chữ có đuôi trắng", true)).await;
    assert_eq!((ma, cac_delta(&t)), (200, vec!["Xong.".to_string()]), "{t}");
    assert!(t.ends_with("data: [DONE]\n\n"), "{t}");
}

#[tokio::test(flavor = "multi_thread")]
async fn khung_cuoi_xac_nhan_chu_cung_anh_van_tai_duoc_anh() {
    let (_tam, _, app) = dung(&["tot"]).await;
    let (ma, t) = goi(&app, "/v1/images/generations", json!({"model": "meta-ai/imagine", "prompt": "xác nhận chữ cùng ảnh"})).await;
    let v: Value = serde_json::from_str(&t).expect("json");
    assert_eq!((ma, v["data"][0]["b64_json"].as_str()), (200, Some(PNG_B64)), "{t}");
}

#[tokio::test(flavor = "multi_thread")]
async fn khung_cuoi_co_chu_hoac_xac_nhan_dung_chu_da_phat() {
    let (_tam, _, app) = dung(&["tot"]).await;
    for (hoi, chu) in [("khung cuối có chữ", "Bản hoàn tất."), ("xác nhận bản nháp", "Đã xong."), ("xác nhận chữ cùng mục rỗng", "Xong.")] {
        let (ma, t) = goi(&app, "/v1/chat/completions", hoi_theo(hoi, false)).await;
        let v: Value = serde_json::from_str(&t).expect("json");
        assert_eq!((ma, v["choices"][0]["message"]["content"].as_str()), (200, Some(chu)), "{t}");
        assert_eq!(v["choices"][0]["finish_reason"], "stop", "{t}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn anh_truoc_ban_nhap_khong_bien_luot_thanh_chi_co_anh() {
    let (_tam, _, app) = dung(&["tot"]).await;
    let (ma, t) = goi(&app, "/v1/chat/completions", hoi_theo("ảnh trước bản nháp", false)).await;
    let v: Value = serde_json::from_str(&t).expect("json");
    assert_eq!((ma, v["error"]["code"].as_str()), (502, Some("upstream_error")), "{t}");
    assert!(!t.contains("Bản nháp"), "{t}");
}

#[tokio::test(flavor = "multi_thread")]
async fn khung_cuoi_rong_van_nhan_luot_chi_co_anh() {
    let (_tam, _, app) = dung(&["tot"]).await;
    let (ma, t) = goi(&app, "/v1/images/generations", json!({"model": "meta-ai/imagine", "prompt": "chỉ có ảnh"})).await;
    let v: Value = serde_json::from_str(&t).expect("json");
    assert_eq!((ma, v["data"][0]["b64_json"].as_str()), (200, Some(PNG_B64)), "{t}");
}

#[tokio::test(flavor = "multi_thread")]
async fn khung_cuoi_sua_chu_da_phat_thi_stream_bao_loi_khong_ghep_sai() {
    let (_tam, _, app) = dung(&["tot"]).await;
    let (ma, t) = goi(&app, "/v1/chat/completions", hoi_theo("sửa chữ đã phát", true)).await;
    assert_eq!((ma, cac_delta(&t)), (200, vec!["Giá là 15".to_string()]), "{t}");
    assert!(!cac_delta(&t).concat().contains("152"), "{t}");
    let ds: Vec<Value> = t.lines().filter_map(|l| l.strip_prefix("data: ")).map(|s| serde_json::from_str(s).expect("khung JSON")).collect();
    assert_eq!(ds.last().expect("khung cuối")["error"]["code"], "upstream_error", "{t}");
    assert!(ds.iter().all(|v| v["choices"][0]["finish_reason"] != "stop"), "{t}");

    // Không stream vẫn lấy trọn chữ đúng của khung cuối.
    let (ma, t) = goi(&app, "/v1/chat/completions", hoi_theo("sửa chữ đã phát", false)).await;
    let v: Value = serde_json::from_str(&t).expect("json");
    assert_eq!((ma, v["choices"][0]["message"]["content"].as_str()), (200, Some("Giá là 12.")), "{t}");
}

#[tokio::test(flavor = "multi_thread")]
async fn khung_cuoi_chi_khac_xuong_dong_thi_phat_tiep_khong_bao_loi() {
    let (_tam, _, app) = dung(&["tot"]).await;
    let (ma, t) = goi(&app, "/v1/chat/completions", hoi_theo("chỉ khác xuống dòng", true)).await;
    assert_eq!((ma, cac_delta(&t).concat().as_str()), (200, "Một\n\nHai\nBa"), "{t}");
    assert!(t.ends_with("data: [DONE]\n\n"), "{t}");
}

#[tokio::test(flavor = "multi_thread")]
async fn khung_cuoi_cat_duoi_da_phat_thi_stream_bao_loi() {
    let (_tam, _, app) = dung(&["tot"]).await;
    let (ma, t) = goi(&app, "/v1/chat/completions", hoi_theo("cắt đuôi đã phát", true)).await;
    assert_eq!((ma, cac_delta(&t)), (200, vec!["Giá là 15".to_string()]), "{t}");
    let ds: Vec<Value> = t.lines().filter_map(|l| l.strip_prefix("data: ")).map(|s| serde_json::from_str(s).expect("khung JSON")).collect();
    assert_eq!(ds.last().expect("khung cuối")["error"]["code"], "upstream_error", "{t}");
    assert!(ds.iter().all(|v| v["choices"][0]["finish_reason"] != "stop"), "{t}");
    assert!(!t.contains("[DONE]"), "{t}");

    let (ma, t) = goi(&app, "/v1/chat/completions", hoi_theo("cắt đuôi đã phát", false)).await;
    let v: Value = serde_json::from_str(&t).expect("json");
    assert_eq!((ma, v["choices"][0]["message"]["content"].as_str()), (200, Some("Giá là 1")), "{t}");
}

#[tokio::test(flavor = "multi_thread")]
async fn chu_hoan_tat_khong_co_markdown_rieng_van_duoc_dung_tron() {
    let (_tam, _, app) = dung(&["tot"]).await;
    for hoi in ["chữ hoàn tất dài hơn", "chữ hoàn tất ngay"] {
        let (ma, t) = goi(&app, "/v1/chat/completions", hoi_theo(hoi, false)).await;
        let v: Value = serde_json::from_str(&t).expect("json");
        assert_eq!((ma, v["choices"][0]["message"]["content"].as_str()), (200, Some("Xin chào")), "{hoi}: {t}");
    }
    let (ma, t) = goi(&app, "/v1/chat/completions", hoi_theo("chữ hoàn tất dài hơn", true)).await;
    assert_eq!((ma, cac_delta(&t).concat().as_str()), (200, "Xin chào"), "{t}");
    assert!(t.ends_with("data: [DONE]\n\n"), "{t}");
}

#[tokio::test(flavor = "multi_thread")]
async fn chat_chi_co_anh_hoac_video_thi_tra_lien_ket_markdown() {
    let (_tam, _, app) = dung(&["tot"]).await;
    let (ma, t) = goi(&app, "/v1/chat/completions", hoi_theo("chỉ có ảnh", false)).await;
    let v: Value = serde_json::from_str(&t).expect("json");
    let c = v["choices"][0]["message"]["content"].as_str().unwrap_or_default();
    assert!(ma == 200 && c.starts_with("![image](http://127.0.0.1:") && c.ends_with("/anh.png?a=1)"), "{ma} {t}");

    let (ma, t) = goi(&app, "/v1/chat/completions", hoi_theo("video không chữ", false)).await;
    let v: Value = serde_json::from_str(&t).expect("json");
    let c = v["choices"][0]["message"]["content"].as_str().unwrap_or_default();
    assert!(ma == 200 && c.starts_with("[video](http://127.0.0.1:") && c.ends_with("/video.mp4?a=1)"), "{ma} {t}");
}

#[tokio::test(flavor = "multi_thread")]
async fn khung_cuoi_doi_dia_chi_anh_cung_so_luong_thi_dung_dia_chi_moi() {
    let (_tam, _, app) = dung(&["tot"]).await;
    let (ma, t) = goi(&app, "/v1/chat/completions", hoi_theo("đổi địa chỉ ảnh", false)).await;
    let v: Value = serde_json::from_str(&t).expect("json");
    let c = v["choices"][0]["message"]["content"].as_str().unwrap_or_default();
    assert!(ma == 200 && c.contains("/anh.png?a=2") && !c.contains("/anh.png?a=1"), "{ma} {t}");
}

#[tokio::test(flavor = "multi_thread")]
async fn khung_giua_it_anh_hon_khong_lam_mat_anh_da_nhan() {
    let (_tam, _, app) = dung(&["tot"]).await;
    let (ma, t) = goi(&app, "/v1/chat/completions", hoi_theo("khung giữa ít ảnh hơn", false)).await;
    let v: Value = serde_json::from_str(&t).expect("json");
    let c = v["choices"][0]["message"]["content"].as_str().expect("nội dung");
    assert_eq!(ma, 200);
    assert_eq!(c.matches("![image](").count(), 2);
    assert!(c.contains("/anh.png?a=1") && c.contains("/anh.png?a=2"), "{t}");
}

#[tokio::test(flavor = "multi_thread")]
async fn ve_du_so_thi_khong_tai_anh_thua_va_anh_hong_khong_lam_mat_anh_tot() {
    let (_tam, so, app) = dung(&["tot"]).await;
    let (ma, t) = goi(
        &app,
        "/v1/images/generations",
        json!({"model": "meta-ai/imagine", "prompt": "bốn ảnh một hỏng", "n": 1}),
    ).await;
    let v: Value = serde_json::from_str(&t).expect("json");
    assert_eq!((ma, v["data"].as_array().map(Vec::len), v["data"][0]["b64_json"].as_str()), (200, Some(1), Some(PNG_B64)), "{t}");
    assert!(
        so.lock().expect("khoá").iter().all(|(_, b)| !String::from_utf8_lossy(b).contains("anh-hong")),
        "đủ một ảnh thì không tải địa chỉ thừa"
    );

    // Cần hai ảnh: địa chỉ thứ hai hỏng nhưng ảnh đầu đã tải được vẫn được giữ, lượt sau bù ảnh còn thiếu.
    let (ma, t) = goi(
        &app,
        "/v1/images/generations",
        json!({"model": "meta-ai/imagine", "prompt": "bốn ảnh một hỏng", "n": 2}),
    ).await;
    let v: Value = serde_json::from_str(&t).expect("json");
    assert_eq!((ma, v["data"].as_array().map(Vec::len)), (200, Some(2)), "{t}");
    assert!(v["data"].as_array().expect("data").iter().all(|a| a["b64_json"] == PNG_B64), "{t}");
}

#[tokio::test(flavor = "multi_thread")]
async fn chat_stream_co_anh_khong_lap_chu_va_van_du_lien_ket() {
    let (_tam, _, app) = dung(&["tot"]).await;
    let (ma, t) = goi(&app, "/v1/chat/completions", hoi_co_anh(true)).await;
    let ds = cac_delta(&t);
    // Chữ đã gửi đi không rút lại được: khung cuối chỉ phát phần chèn (liên kết ảnh) sau chữ đã gửi; mỗi chữ đúng một lần.
    let ca = ds.concat();
    let url = ca.split_once("![image](").and_then(|(_, s)| s.split_once(')')).map_or("", |(u, _)| u);
    assert!(ma == 200 && ds.len() == 2 && ds[0] == "Xong.", "{ma} {ds:?}");
    assert!(ca.matches("Xong.").count() == 1 && url.starts_with("http://127.0.0.1:") && url.ends_with("/anh.png?a=1"), "{ca}");
    assert!(ca == format!("Xong.\n\n![image]({url})"), "{ca}");
    assert!(t.ends_with("data: [DONE]\n\n"));
}

/// Chữ đã phát mới là phần đầu của câu cuối: vẫn không nhân đôi, phần còn lại của câu rồi liên kết ảnh nối sau.
#[tokio::test(flavor = "multi_thread")]
async fn chat_stream_chu_da_phat_moi_la_mot_phan_cua_cau_cuoi_khong_lap_chu() {
    let (_tam, _, app) = dung(&["tot"]).await;
    let (ma, t) = goi(&app, "/v1/chat/completions", hoi_theo("vẽ giúp, ảnh dở", true)).await;
    let ds = cac_delta(&t);
    let ca = ds.concat();
    assert!(ma == 200 && ds[0] == "Xon", "{ma} {ds:?}");
    assert!(ca.starts_with("Xong.\n\n![image](http://127.0.0.1:") && ca.ends_with("/anh.png?a=1)") && ca.matches("Xon").count() == 1, "{ca}");
    // Đường không stream không đổi: chữ của khung cuối.
    let (ma, t) = goi(&app, "/v1/chat/completions", hoi_theo("vẽ giúp, ảnh dở", false)).await;
    let v: Value = serde_json::from_str(&t).expect("json");
    let c = v["choices"][0]["message"]["content"].as_str().unwrap_or_default();
    assert!(ma == 200 && c.starts_with("![image](http://127.0.0.1:") && c.ends_with("\n\nXong.") && c.matches("Xong.").count() == 1, "{ma} {t}");
}

/// Khung gửi lặp (cùng tiền tố nhiều lần, lùi về bản ngắn, khung cuối trùng chữ đã phát) không làm khách nhận chữ hai lần.
#[tokio::test(flavor = "multi_thread")]
async fn khung_gui_lap_khong_lam_nhan_doi_chu() {
    let (_tam, _, app) = dung(&["tot"]).await;
    let (ma, t) = goi(&app, "/v1/chat/completions", hoi_theo("xin chào, khung lặp", true)).await;
    assert_eq!((ma, cac_delta(&t)), (200, vec!["Chào".to_string(), " anh".into()]), "{t}");
    assert!(t.ends_with("data: [DONE]\n\n"));
    let (ma, t) = goi(&app, "/v1/chat/completions", hoi_theo("xin chào, khung lặp", false)).await;
    let v: Value = serde_json::from_str(&t).expect("json");
    assert_eq!((ma, v["choices"][0]["message"]["content"].as_str()), (200, Some("Chào anh")), "{t}");
}

fn hoi_chu(c: &str, stream: bool) -> Value {
    json!({"model": "meta-ai/fast", "stream": stream, "messages": [{"role": "user", "content": c}]})
}

/// Máy chủ chỉ gửi khung nhịp, không bao giờ trả lời: phải báo hết giờ (hạn 1 s ở máy giả; 15 phút thật), không để khách chờ mãi.
#[tokio::test(flavor = "multi_thread")]
async fn chi_co_khung_nhip_thi_het_gio() {
    let (_tam, so, app) = dung(&["tot", "du-phong"]).await;
    let cho = std::time::Duration::from_secs(5);
    let (ma, t) = tokio::time::timeout(cho, goi(&app, "/v1/chat/completions", hoi_chu("chỉ nhịp", false))).await.expect("khung nhịp làm khách chờ mãi");
    assert!(ma == 504 && t.contains("timeout"), "{ma} {t}");
    assert_eq!(so.lock().expect("khoá").len(), 1, "câu hỏi đã gửi thì không hỏi lại bằng tài khoản khác");
}

/// Trả lời dài hơn hạn mà chữ vẫn tới trong từng quãng ngắn hơn hạn thì nhận đủ.
#[tokio::test(flavor = "multi_thread")]
async fn nhip_xen_chu_dai_hon_han_van_nhan_du() {
    let (_tam, _, app) = dung(&["tot"]).await;
    let (ma, t) = goi(&app, "/v1/chat/completions", hoi_chu("nhịp xen chữ", false)).await;
    let v: Value = serde_json::from_str(&t).expect("json");
    assert_eq!((ma, v["choices"][0]["message"]["content"].as_str()), (200, Some("Một hai ba")), "{t}");
}

/// Chữ lặp xen khung chỉ có trạng thái suy nghĩ phải hết giờ trước trần tuyệt đối.
#[tokio::test(flavor = "multi_thread")]
async fn chu_lap_xen_khung_suy_nghi_thi_het_gio() {
    let (_tam, so, app) = dung(&["tot", "du-phong"]).await;
    let cho = std::time::Duration::from_secs(3);
    let (ma, t) = tokio::time::timeout(cho, goi(&app, "/v1/chat/completions", hoi_chu("chữ xen suy nghĩ", false)))
        .await
        .expect("khung suy nghĩ xen chữ lặp làm lùi hạn");
    assert!(ma == 504 && t.contains("timeout"), "{ma} {t}");
    assert_eq!(so.lock().expect("khoá").len(), 1, "câu hỏi đã gửi thì không hỏi lại bằng tài khoản khác");
}

/// Máy chủ lặp y nguyên một khung có chữ, không bao giờ xong: phải báo hết giờ, không để khách chờ mãi.
#[tokio::test(flavor = "multi_thread")]
async fn lap_y_nguyen_mot_khung_chu_thi_het_gio() {
    let (_tam, so, app) = dung(&["tot", "du-phong"]).await;
    let cho = std::time::Duration::from_secs(5);
    let (ma, t) = tokio::time::timeout(cho, goi(&app, "/v1/chat/completions", hoi_chu("lặp y nguyên", false))).await.expect("khung lặp làm khách chờ mãi");
    assert!(ma == 504 && t.contains("timeout"), "{ma} {t}");
    assert_eq!(so.lock().expect("khoá").len(), 1, "câu hỏi đã gửi thì không hỏi lại bằng tài khoản khác");
}
