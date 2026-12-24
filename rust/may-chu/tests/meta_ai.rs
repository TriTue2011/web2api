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

/// Cách cư xử theo khoá: `chet` không còn hiệu lực, `tuchoi` nhận câu hỏi rồi đóng lượt.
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
        let than = if b.starts_with(b"GET /anh") { B64.decode(PNG_B64).expect("png") } else if b.starts_with(b"GET /video") { MP4.to_vec() } else { br#"{"media_id":"987654321"}"#.to_vec() };
        so.lock().expect("khoá").push((String::new(), b));
        let r = format!("HTTP/1.1 200 OK\r\ncontent-length: {}\r\nconnection: close\r\n\r\n", than.len());
        let _ = tcp.write_all(&[r.as_bytes(), &than].concat()).await;
        return;
    }
    let khoa = Arc::new(Mutex::new(String::new()));
    let k = khoa.clone();
    let xem = move |r: &YeuCauWs, p: TraWs| {
        let h = |k: &str| r.headers().get(k).and_then(|v| v.to_str().ok()).unwrap_or("").to_string();
        assert!(h("user-agent").starts_with("web2api/") && h("origin") == "https://www.meta.ai" && h("cookie").is_empty());
        let q = r.uri().query().unwrap_or("").to_string();
        *k.lock().expect("khoá") = q.split("Authorization=ecto1%3A").nth(1).and_then(|s| s.split('&').next()).unwrap_or("").to_string();
        Ok(p)
    };
    let mut ws = tokio_tungstenite::accept_hdr_async(tcp, xem).await.expect("bắt tay");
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
        let nghi = json!({"__typename": "GenAIBotThinkingStatusPrimitive", "title": "đang nghĩ"});
        let anh = json!({"__typename": "GenAIImagePrimitive", "source": {"source_type": "IMAGE_GEN"}, "full_image": {"url": format!("{goc}/anh.png?a=1")}});
        let ra = if khoa == "tuchoi" {
            vec![Message::binary(vec![0x0e, 0, 0])]
        } else if hoi.contains("cấm") {
            vec![tra(&json!([chu("Tôi không vẽ")]), None), tra(&json!([chu("Tôi không vẽ được.")]), Some("Tôi không vẽ được."))]
        } else if hoi.contains("Create a video") {
            let video = json!({"__typename": "GenAIVideoPrimitive", "video": {"url": format!("{goc}/video.mp4?a=1"), "mime_type": "video/mp4"}});
            vec![tra(&json!([nghi, video]), None), tra(&json!([nghi, video, chu("Xong.")]), Some("![video](container:///mnt/a.mp4)\n\nXong."))]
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
