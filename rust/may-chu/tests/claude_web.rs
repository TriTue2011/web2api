#![forbid(unsafe_code)]
//! Claude web: đăng nhập tự động xong là chat được ngay, chuyển tài khoản khi lỗi. Máy đăng nhập và claude.ai đều GIẢ;
//! thân phản hồi của máy đăng nhập chép đúng dạng dịch vụ thật trả.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use axum::body::{Body, Bytes, to_bytes};
use axum::extract::State;
use axum::http::{HeaderMap, Method, Request, StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use axum::{Json, Router};
use may_chu::cau_hinh::CauHinh;
use may_chu::kho_web::bam_sha256;
use may_chu::{AppState, tao_router};
use serde_json::{Value, json};
use tower::ServiceExt;

const KHOA_QT: &str = "khoa-quan-tri-gia-claude-0001";

struct Tam(PathBuf);

impl Tam {
    fn tao() -> Self {
        static DEM: AtomicU64 = AtomicU64::new(0);
        let so = DEM.fetch_add(1, Ordering::Relaxed);
        let p = std::env::temp_dir().join(format!("w2a-claude-{}-{so}", std::process::id()));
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

type TraLoi = (u16, Vec<(&'static str, &'static str)>, String);

/// Vừa là máy đăng nhập (`/v1/…`) vừa là claude.ai (`/api/…`).
#[derive(Clone, Default)]
struct Gia {
    /// sessionKey → câu trả lời của `/completion`. Không có → phiên hỏng, đúng thân claude.ai trả thật.
    tra: Arc<Mutex<HashMap<String, TraLoi>>>,
    goi: Arc<Mutex<Vec<(String, String, HeaderMap, Value, String)>>>,
}

impl Gia {
    fn dat(&self, khoa: &str, ma: u16, than: String) {
        self.tra.lock().expect("khoá").insert(khoa.into(), (ma, vec![], than));
    }

    fn cac_goi(&self, duoi: &str) -> Vec<(HeaderMap, Value, String)> {
        let g = self.goi.lock().expect("khoá");
        g.iter().filter(|x| x.1.ends_with(duoi)).map(|x| (x.2.clone(), x.3.clone(), x.4.clone())).collect()
    }
}

fn noi(ds: &[&str]) -> String {
    let mut s = String::new();
    let mut them = |v: Value| s.push_str(&format!("event: {}\ndata: {v}\n\n", v["type"].as_str().expect("type")));
    them(json!({"type": "message_start", "message": {"model": "claude-that-9", "content": []}}));
    them(json!({"type": "content_block_start", "index": 0, "content_block": {"type": "text", "text": ""}}));
    for c in ds {
        them(json!({"type": "content_block_delta", "index": 0, "delta": {"type": "text_delta", "text": c}}));
    }
    them(json!({"type": "message_delta", "delta": {"stop_reason": "end_turn"}}));
    them(json!({"type": "message_stop"}));
    s
}

async fn tra_loi(State(g): State<Gia>, m: Method, uri: Uri, h: HeaderMap, b: Bytes) -> Response {
    let duong = uri.path().to_string();
    let than: Value = serde_json::from_slice(&b).unwrap_or(Value::Null);
    g.goi.lock().expect("khoá").push((m.to_string(), duong.clone(), h.clone(), than, String::from_utf8_lossy(&b).into()));
    if let Some(r) = duong.strip_prefix("/v1/claude-web/") {
        return match r.split_once('/') {
            None => Json(json!({"profile": "x", "state": "success"})).into_response(),
            Some((ho_so, "session")) => {
                Json(json!({"profile": ho_so, "session_key": format!("sk-{}", ho_so.split("--").next().unwrap_or(ho_so)), "email": "ai.do@example.com"})).into_response()
            }
            _ => Json(json!({"state": "success"})).into_response(),
        };
    }
    let khoa = h.get("cookie").and_then(|c| c.to_str().ok()).and_then(|c| c.strip_prefix("sessionKey=")).unwrap_or("").to_string();
    let Some((ma, dau, than)) = g.tra.lock().expect("khoá").get(&khoa).cloned() else {
        let e = json!({"error": {"details": {"error_code": "account_session_invalid", "error_visibility": "user_facing"},
            "message": "Invalid authorization", "type": "permission_error"}});
        return (StatusCode::FORBIDDEN, Json(e)).into_response();
    };
    if duong == "/api/organizations" {
        if khoa == "sk-gia-het-luot" {
            return (StatusCode::TOO_MANY_REQUESTS, [("retry-after", "37")],
                Json(json!({"error": {"type": "rate_limit_error", "message": "quá tải"}}))).into_response();
        }
        if khoa == "sk-gia-chi-api" {
            return Json(json!([{"uuid": "aaaa-1", "capabilities": ["api"]}])).into_response();
        }
        if khoa == "sk-gia-sai-dang" {
            return Json(json!([{"uuid": "aaaa-1", "capabilities": "api"}])).into_response();
        }
        return Json(json!([
            {"uuid": "aaaa-1", "capabilities": ["api"]},
            {"uuid": "bbbb-2", "capabilities": ["chat"]},
            {"uuid": "cccc-3", "capabilities": ["chat", "claude_pro"]}
        ])).into_response();
    }
    if duong.ends_with("/app_start") {
        let khoa_goi = khoa != "sk-pro";
        return Json(json!({"model_selector_config": [
            {"id": "code", "models": [{"id": "claude-chi-code", "name": "Chỉ code"}]},
            {"id": "chat", "models": [
                {"id": "claude-to", "name": "Claude To", "disabled": khoa_goi},
                {"id": "claude-vua", "name": "Claude Vừa"}
            ]}
        ]})).into_response();
    }
    if duong.ends_with("/upload") {
        let tep = if b.windows(6).any(|w| w == b"anh-B!") {
            "tep-2"
        } else if b.windows(6).any(|w| w == b"anh-C!") {
            "tep-3"
        } else {
            "tep-1"
        };
        return Json(json!({"file_uuid": tep})).into_response();
    }
    if duong.ends_with("/chat_conversations") {
        return (StatusCode::CREATED, Json(json!({"uuid": "x"}))).into_response();
    }
    if khoa == "sk-gia-nghi" && duong.ends_with("/completion") {
        let nghi = json!({"type": "content_block_delta", "delta": {"type": "thinking_delta", "thinking": "đang nghĩ"}});
        let loi = json!({"type": "error", "error": {"type": "rate_limit_error", "message": "hết lượt"}});
        let luong = futures_util::stream::unfold((0, [nghi, loi]), |(i, ds)| async move {
            let sk = ds.get(i)?;
            if i == 1 {
                tokio::time::sleep(std::time::Duration::from_millis(50)).await;
            }
            let khuc = Ok::<_, std::convert::Infallible>(Bytes::from(format!("data: {sk}\n\n")));
            Some((khuc, (i + 1, ds)))
        });
        return Response::builder().header("content-type", "text/event-stream")
            .body(Body::from_stream(luong)).expect("luồng");
    }
    let mut r = (StatusCode::from_u16(ma).expect("mã"), than).into_response();
    for (k, v) in dau {
        r.headers_mut().insert(k, v.parse().expect("header"));
    }
    r
}

async fn may_chu_gia() -> (Gia, String) {
    let g = Gia::default();
    let app = Router::new().fallback(tra_loi).with_state(g.clone());
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("mở cổng");
    let url = format!("http://{}", l.local_addr().expect("địa chỉ"));
    tokio::spawn(async move { axum::serve(l, app).await });
    (g, url)
}

fn ma_tk(email: &str) -> String {
    format!("tk-{}", &bam_sha256(email.as_bytes())[..16])
}

/// App thật với các tài khoản Claude đã lưu. `cai` = module đã cài; địa chỉ claude.ai giả nằm ở cấu hình công khai.
fn app(tam: &Tam, url: &str, email: &[&str]) -> Router {
    tao_router(trang_thai(tam, url, email))
}

fn trang_thai(tam: &Tam, url: &str, email: &[&str]) -> AppState {
    for id in ["claude-web", "may-dang-nhap"] {
        let nguon = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../modules/{id}/manifest.json"));
        let v: Value = serde_json::from_slice(&fs::read(nguon).expect("manifest")).expect("json");
        tam.ghi(&format!("modules/{id}/manifest.json"), &v);
    }
    tam.ghi("modules.json", &json!({"modules": [{"id": "claude-web", "cau_hinh_cong_khai": {"base_url": url}}]}));
    if !email.is_empty() {
        let ds: serde_json::Map<String, Value> = email
            .iter()
            .map(|e| {
                let id = ma_tk(e);
                (id.clone(), json!({"id": id, "email": e, "mat_khau": "mk-gia", "bi_mat": "mk-gia",
                    "module_id": "claude-web", "dang_nhap_bang": "truc_tiep"}))
            })
            .collect();
        tam.ghi("bi_mat/_tai_khoan_da_luu.json", &Value::Object(ds));
    }
    let dir = tam.0.to_string_lossy().into_owned();
    let ch = CauHinh::tu_tra_cuu(|k| match k {
        "WEB2API_DATA" => Some(dir.clone()),
        "WEB2API_ADMIN_KEY" => Some(KHOA_QT.into()),
        "WEB2API_TEST_CHO_PHEP_LOOPBACK" => Some("1".into()),
        "WEB2API_MAY_DANG_NHAP_URL" => Some(url.into()),
        "WEB2API_MAY_DANG_NHAP_KEY" => Some("khoa-dich-vu-gia".into()),
        _ => None,
    });
    AppState::moi(ch).expect("AppState")
}

async fn goi(app: &Router, m: &str, duong: &str, than: Value) -> (StatusCode, HeaderMap, String) {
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
    let (st, h) = (r.status(), r.headers().clone());
    let b = to_bytes(r.into_body(), 1 << 20).await.expect("thân");
    (st, h, String::from_utf8_lossy(&b).into_owned())
}

async fn chat(app: &Router, than: Value) -> (StatusCode, HeaderMap, Value) {
    let (st, h, t) = goi(app, "POST", "/v1/chat/completions", than).await;
    (st, h, serde_json::from_str(&t).unwrap_or(Value::String(t)))
}

fn hoi() -> Value {
    json!({"model": "clw/auto", "messages": [{"role": "user", "content": "chào"}]})
}

fn phien(ds: &[(&str, u64)]) -> Value {
    let m: serde_json::Map<String, Value> = ds
        .iter()
        .map(|(k, luc)| (format!("{k}@example.com"), json!({"luc": luc, "du_lieu": {"session_key": format!("sk-{k}")}})))
        .collect();
    json!({"phien_dang_nhap_tu_dong": m})
}

#[tokio::test(flavor = "multi_thread")]
async fn dang_nhap_tu_dong_xong_chat_ngay_roi_xoa_tai_khoan_la_het_phien() {
    let (g, url) = may_chu_gia().await;
    let tam = Tam::tao();
    let email = "Nguoi.Dung@example.com";
    let app = app(&tam, &url, &[email]);
    let (st, _, v) = chat(&app, hoi()).await;
    assert_eq!((st, &v["error"]["code"]), (StatusCode::SERVICE_UNAVAILABLE, &json!("no_account_available")), "{v}");

    let id = ma_tk(email);
    let (_, _, t) = goi(&app, "POST", &format!("/api/tai-khoan/da-luu/{id}/dang-nhap"), json!({"module_id": "may-dang-nhap"})).await;
    let v: Value = serde_json::from_str(&t).expect("json");
    assert_eq!(v["thanh_cong"], true, "{t}");
    assert!(!t.contains("sk-claude"), "phiên không được lọt ra phản hồi");

    g.dat("sk-claude-nguoi-dung", 200, noi(&["Xin ", "chào"]));
    let (st, _, v) = chat(&app, hoi()).await;
    assert_eq!(st, StatusCode::OK, "{v}");
    assert_eq!(v["choices"][0]["message"]["content"], "Xin chào");
    assert_eq!(v["choices"][0]["finish_reason"], "stop");

    let tao = g.cac_goi("/chat_conversations");
    assert_eq!(tao[0].1["is_temporary"], true, "hội thoại phải TẠM: không để lại lịch sử và không dính trí nhớ chéo của claude.ai giữa những người gọi");
    let gui = &g.cac_goi("/completion")[0];
    assert_eq!((gui.1["prompt"].as_str(), gui.1.get("model")), (Some("chào"), None));
    assert!(gui.0["user-agent"].to_str().expect("ua").starts_with("web2api/"));
    assert!(g.goi.lock().expect("khoá").iter().any(|x| x.1.contains("/organizations/cccc-3/")), "chọn tổ chức nhiều quyền nhất");

    // Tên model claude.ai tự báo được thêm vào danh sách.
    let (_, _, t) = goi(&app, "GET", "/v1/models", Value::Null).await;
    assert!(t.contains("clw/auto") && t.contains("clw/claude-that-9"), "{t}");

    let (st, _, t) = goi(&app, "DELETE", &format!("/api/tai-khoan/da-luu/{id}"), Value::Null).await;
    assert_eq!(st, StatusCode::OK, "{t}");
    assert!(!fs::read_to_string(tam.0.join("bi_mat/claude-web.json")).expect("kho").contains("sk-claude"));
    assert_eq!(chat(&app, hoi()).await.0, StatusCode::SERVICE_UNAVAILABLE);
}

#[tokio::test(flavor = "multi_thread")]
async fn stream_tung_khuc_dung_dang_openai() {
    let (g, url) = may_chu_gia().await;
    let tam = Tam::tao();
    tam.ghi("bi_mat/claude-web.json", &phien(&[("a", 1)]));
    let app = app(&tam, &url, &[]);
    g.dat("sk-a", 200, noi(&["một ", "hai"]));
    let mut y = hoi();
    y["stream"] = json!(true);
    let (st, h, t) = goi(&app, "POST", "/v1/chat/completions", y).await;
    assert_eq!(st, StatusCode::OK);
    assert!(h["content-type"].to_str().expect("kiểu").starts_with("text/event-stream"));
    let khuc: Vec<Value> = t.lines().filter_map(|d| d.strip_prefix("data: ")).filter_map(|d| serde_json::from_str(d).ok()).collect();
    let chu: String = khuc.iter().filter_map(|k| k["choices"][0]["delta"]["content"].as_str()).collect();
    assert_eq!(chu, "một hai");
    assert_eq!(khuc[0]["choices"][0]["delta"]["role"], "assistant");
    assert_eq!(khuc.last().expect("khúc")["choices"][0]["finish_reason"], "stop");
    assert!(t.trim_end().ends_with("data: [DONE]"));

    // Đứt giữa chừng: báo lỗi, không giả vờ xong.
    let dut = noi(&["dở"]).split("event: message_delta").next().expect("đầu").to_string();
    g.dat("sk-a", 200, dut);
    let mut y = hoi();
    y["stream"] = json!(true);
    let (_, _, t) = goi(&app, "POST", "/v1/chat/completions", y).await;
    assert!(t.contains("dở") && t.contains("stream_interrupted") && !t.contains("[DONE]"), "{t}");
    assert_eq!(chat(&app, hoi()).await.0, StatusCode::BAD_GATEWAY);
}

#[tokio::test(flavor = "multi_thread")]
async fn phien_hong_va_het_han_muc_thi_chuyen_tai_khoan_theo_thu_tu_dang_nhap() {
    let (g, url) = may_chu_gia().await;
    let tam = Tam::tao();
    // «z» đăng nhập trước nên là tài khoản 1, dù tên xếp sau.
    tam.ghi("bi_mat/claude-web.json", &phien(&[("z", 1), ("a", 2), ("b", 3)]));
    let app = app(&tam, &url, &[]);
    let hoi_luc = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).expect("giờ").as_secs() + 1000;
    let trong = json!({"type": "exceeded_limit", "resetsAt": hoi_luc}).to_string();
    g.dat("sk-a", 429, json!({"type": "error", "error": {"type": "rate_limit_error", "message": trong}}).to_string());
    g.dat("sk-b", 200, noi(&["từ b"]));
    let (st, _, v) = chat(&app, hoi()).await;
    assert_eq!((st, &v["choices"][0]["message"]["content"]), (StatusCode::OK, &json!("từ b")), "{v}");
    let cookie = |g: &Gia| -> Vec<String> {
        g.cac_goi("/organizations").iter().map(|x| x.0["cookie"].to_str().expect("cookie").to_string()).collect()
    };
    assert_eq!(cookie(&g), ["sessionKey=sk-z", "sessionKey=sk-a", "sessionKey=sk-b"]);

    // Lượt sau dùng thẳng b, không gõ lại tài khoản đang hỏng.
    let truoc = g.goi.lock().expect("khoá").len();
    assert_eq!(chat(&app, hoi()).await.0, StatusCode::OK);
    assert!(g.goi.lock().expect("khoá")[truoc..].iter().all(|x| x.2["cookie"] == "sessionKey=sk-b"));

    // b cũng hết hạn mức: trả 429 kèm giờ hồi.
    g.dat("sk-b", 429, json!({"error": {"type": "rate_limit_error", "message": trong}}).to_string());
    let (st, h, v) = chat(&app, hoi()).await;
    assert_eq!(st, StatusCode::TOO_MANY_REQUESTS, "{v}");
    let cho: u64 = h["retry-after"].to_str().expect("giờ").parse().expect("số");
    assert!((900..=1000).contains(&cho), "{cho}");
}

#[tokio::test(flavor = "multi_thread")]
async fn cloudflare_chan_thi_khong_do_loi_tai_khoan() {
    let (g, url) = may_chu_gia().await;
    let tam = Tam::tao();
    tam.ghi("bi_mat/claude-web.json", &phien(&[("a", 1), ("b", 2)]));
    let app = app(&tam, &url, &[]);
    g.tra.lock().expect("khoá").insert("sk-a".into(), (403, vec![("cf-mitigated", "challenge")], "<html>".into()));
    let (st, _, v) = chat(&app, hoi()).await;
    assert_eq!((st, &v["error"]["code"]), (StatusCode::BAD_GATEWAY, &json!("upstream_blocked")), "{v}");
    assert!(g.goi.lock().expect("khoá").iter().all(|x| x.2["cookie"] == "sessionKey=sk-a"), "đổi tài khoản không giúp được gì");
    g.dat("sk-a", 200, noi(&["lại chạy"]));
    assert_eq!(chat(&app, hoi()).await.0, StatusCode::OK);
}

#[tokio::test(flavor = "multi_thread")]
async fn anh_xen_giua_cac_doan_chu_giu_dung_thu_tu() {
    let (g, url) = may_chu_gia().await;
    let tam = Tam::tao();
    tam.ghi("bi_mat/claude-web.json", &phien(&[("a", 1)]));
    g.dat("sk-a", 200, noi(&["ổn"]));
    let app = app(&tam, &url, &[]);
    let mut than = hoi();
    than["messages"][0]["content"] = json!([
        {"type": "text", "text": "Phòng khách:"},
        {"type": "image_url", "image_url": {"url": "data:image/png;base64,QQ=="}},
        {"type": "image_url", "image_url": {"url": "data:image/png;base64,Qg=="}},
        {"type": "text", "text": "Phòng bếp:"},
        {"type": "image_url", "image_url": {"url": "data:image/png;base64,Qw=="}}
    ]);
    let (st, _, v) = chat(&app, than).await;
    assert_eq!(st, StatusCode::OK, "{v}");
    let ds = g.cac_goi("/completion");
    assert_eq!(ds[0].1["prompt"], "Phòng khách:\n[Ảnh 1]\n[Ảnh 2]\nPhòng bếp:\n[Ảnh 3]");
    let tep = g.cac_goi("/upload");
    assert_eq!(tep.len(), 3);
    for (t, chu) in tep.iter().zip(["A", "B", "C"]) {
        assert!(t.2.contains(&format!("\r\n\r\n{chu}\r\n")));
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn hoi_thoai_nhieu_luot_anh_va_model_chi_dinh() {
    let (g, url) = may_chu_gia().await;
    let tam = Tam::tao();
    tam.ghi("bi_mat/claude-web.json", &json!({"cookies": ["sk-tay"]}));
    let app = app(&tam, &url, &[]);
    g.dat("sk-tay", 200, noi(&["ok"]));
    let (st, _, v) = chat(&app, json!({"model": "clw/claude-moi-ra", "messages": [
        {"role": "system", "content": "ngắn thôi"},
        {"role": "user", "content": "một"},
        {"role": "assistant", "content": "hai"},
        {"role": "user", "content": [{"type": "text", "text": "ảnh gì"},
            {"type": "image_url", "image_url": {"url": "data:image/png;base64,iVBORw0KGgo="}}]}
    ]})).await;
    assert_eq!(st, StatusCode::OK, "{v}");
    let gui = &g.cac_goi("/completion")[0].1;
    assert_eq!(gui["model"], "claude-moi-ra");
    assert_eq!(gui["prompt"], "System: ngắn thôi\n\nHuman: một\n\nAssistant: hai\n\nHuman: ảnh gì");
    assert_eq!(gui["files"], json!(["tep-1"]));
    assert!(g.cac_goi("/api/cccc-3/upload")[0].2.contains("image/png"));

    let (st, _, v) = chat(&app, json!({"model": "clw/auto", "messages": [{"role": "user", "content": [
        {"type": "image_url", "image_url": {"url": "http://10.0.0.1/a.png"}}]}]})).await;
    assert_eq!(st.as_u16(), 400, "{v}");
    let (st, _, v) = chat(&app, json!({"model": "clw/auto", "messages": [{"role": "user", "content": "x"}],
        "tools": [{"type": "function", "function": {"name": "f"}}]})).await;
    assert_eq!(st, StatusCode::OK, "{v}");
    let gui = g.cac_goi("/completion").pop().expect("lượt cuối").1;
    assert!(gui["prompt"].as_str().is_some_and(|p| p.contains("- f: ")), "công cụ của bên gọi đi bằng lời dặn: {gui}");
}

#[tokio::test]
async fn model_lay_tu_claude_theo_goi_cua_tai_khoan() {
    let (g, url) = may_chu_gia().await;
    // Danh mục hiện dần theo từng tài khoản: đợi đủ `can` model, không lấy lúc mới có tài khoản đầu.
    let ten = async |app: &Router, can: usize| {
        for _ in 0..400 {
            let (st, _, t) = goi(app, "GET", "/v1/models", Value::Null).await;
            assert_eq!(st, StatusCode::OK);
            let v: Value = serde_json::from_str(&t).expect("json");
            let ds: Vec<String> = v["data"].as_array().expect("data").iter().filter_map(|m| m["id"].as_str())
                .filter(|m| m.starts_with("clw/")).map(str::to_owned).collect();
            if ds.len() >= can {
                return ds;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
        panic!("không lấy được model");
    };
    for k in ["sk-thuong", "sk-pro"] {
        g.dat(k, 200, noi(&["ok"]));
    }
    let tam = Tam::tao();
    tam.ghi("bi_mat/claude-web.json", &json!({"cookies": ["sk-thuong"]}));
    assert_eq!(ten(&app(&tam, &url, &[]), 2).await, ["clw/auto", "clw/claude-vua"], "model khoá theo gói thì không kể");

    let tam = Tam::tao();
    tam.ghi("bi_mat/claude-web.json", &json!({"cookies": ["sk-thuong", "sk-pro"]}));
    let app = app(&tam, &url, &[]);
    assert_eq!(ten(&app, 3).await.len(), 3);
    let (st, _, v) = chat(&app, json!({"model": "clw/claude-to", "messages": [{"role": "user", "content": "x"}]})).await;
    assert_eq!(st, StatusCode::OK, "{v}");
    let goi_chat = g.cac_goi("/completion");
    assert_eq!(goi_chat.last().expect("có gọi").0["cookie"], "sessionKey=sk-pro", "tài khoản được dùng model đó đứng trước");
}

#[tokio::test]
async fn dia_chi_la_thi_khong_gui_phien_di() {
    let tam = Tam::tao();
    tam.ghi("bi_mat/claude-web.json", &phien(&[("a", 1)]));
    let app = app(&tam, "https://ke-gian.example", &[]);
    let (_, _, t) = goi(&app, "GET", "/v1/models", Value::Null).await;
    assert!(!t.contains("clw/"), "{t}");
}

/// Trọn vòng: claude.ai không còn nhận phiên → lượt chat báo lỗi ngay → vòng nền đăng nhập lại → lượt sau chat được.
#[tokio::test(flavor = "multi_thread")]
async fn phien_hong_thi_tu_dang_nhap_lai_o_nen() {
    let (g, url) = may_chu_gia().await;
    g.dat("sk-claude-a", 200, noi(&["phiên mới"]));
    let tam = Tam::tao();
    tam.ghi("bi_mat/claude-web.json", &phien(&[("a", 1)]));
    let st = trang_thai(&tam, &url, &["a@example.com"]);
    tokio::spawn(may_chu::api_tai_khoan::tu_dang_nhap_lai::chay_nen(st.clone()));
    let app = tao_router(st);

    let dau = std::time::Instant::now();
    assert_eq!(chat(&app, hoi()).await.0, StatusCode::SERVICE_UNAVAILABLE);
    assert!(dau.elapsed().as_secs() < 3, "lượt chat không được chờ trình duyệt");

    let mut ra = (StatusCode::OK, Value::Null);
    for _ in 0..60 {
        tokio::time::sleep(std::time::Duration::from_millis(250)).await;
        let (st, _, v) = chat(&app, hoi()).await;
        ra = (st, v);
        if ra.0 == StatusCode::OK {
            break;
        }
    }
    assert_eq!(ra.0, StatusCode::OK, "{}", ra.1);
    assert_eq!(ra.1["choices"][0]["message"]["content"], "phiên mới");
    assert_eq!(g.cac_goi("/onboard-email").len(), 1);
}

/// Tìm web: xin đúng công cụ của claude.ai, trả nguồn theo dạng `annotations`, và `/v1/search` gom thành danh sách nguồn.
#[tokio::test(flavor = "multi_thread")]
async fn tim_web_tra_nguon_that() {
    let tam = Tam::tao();
    let (g, url) = may_chu_gia().await;
    let nguon = json!({"type": "content_block_delta", "index": 0, "delta": {"type": "citation_start_delta", "citation": {"url": "https://bao.vn/1", "title": "Báo"}}});
    let het = json!({"type": "content_block_delta", "index": 0, "delta": {"type": "citation_end_delta"}});
    let than = noi(&["Giá ", "80"]).replacen("event: content_block_delta\ndata: {\"delta\":{\"text\":\"80\"", &format!("event: x\ndata: {nguon}\n\nevent: content_block_delta\ndata: {{\"delta\":{{\"text\":\"80\""), 1);
    let than = than.replacen("event: message_delta", &format!("event: x\ndata: {het}\n\nevent: message_delta"), 1);
    assert!(than.contains("citation_start_delta"), "{than}");
    g.dat("sk-mot", 200, than);
    tam.ghi("bi_mat/claude-web.json", &phien(&[("mot", 1)]));
    let app = app(&tam, &url, &[]);
    let mut h = hoi();
    h["web_search_options"] = json!({});
    let (st, _, v) = chat(&app, h.clone()).await;
    assert_eq!(st, StatusCode::OK, "{v}");
    assert_eq!(v["choices"][0]["message"]["annotations"], json!([{"type": "url_citation", "url_citation": {"url": "https://bao.vn/1", "title": "Báo", "start_index": 4, "end_index": 6}}]));
    assert_eq!(g.cac_goi("/completion")[0].1["tools"], json!([{"type": "web_search_v0", "name": "web_search"}]));
    h["stream"] = json!(true);
    assert!(goi(&app, "POST", "/v1/chat/completions", h).await.2.contains("url_citation"));

    let (st, _, t) = goi(&app, "POST", "/v1/search", json!({"prompt": "giá vàng?"})).await;
    let v: Value = serde_json::from_str(&t).expect("json");
    assert_eq!((st, &v["answer"], &v["sources"]), (StatusCode::OK, &json!("Giá 80"), &json!([{"title": "Báo", "url": "https://bao.vn/1"}])), "{t}");
    assert_eq!(goi(&app, "POST", "/v1/search", json!({"prompt": " "})).await.0, StatusCode::BAD_REQUEST);
}

/// Cookie dán ở trang Module: kiểm thật rồi mới lưu, dùng được ngay không cần khởi động lại, xoá là thôi dùng.
#[tokio::test(flavor = "multi_thread")]
async fn cookie_dan_tay_kiem_roi_moi_luu_va_dung_duoc_ngay() {
    let (g, url) = may_chu_gia().await;
    let tam = Tam::tao();
    tam.ghi("bi_mat/claude-web.json", &phien(&[("a", 1)]));
    let app = app(&tam, &url, &[]);
    g.dat("sk-a", 200, noi(&["từ đăng nhập"]));
    g.dat("sk-tay", 200, noi(&["từ cookie"]));
    let cai = async |ck: Value| {
        let (st, _, t) = goi(&app, "POST", "/api/modules/claude-web/cai", json!({"cau_hinh": {"cookies": {"them": ck}}})).await;
        (st.as_u16(), serde_json::from_str::<Value>(&t).expect("json"))
    };
    let kho = || fs::read_to_string(tam.0.join("bi_mat/claude-web.json")).expect("kho");

    let (st, v) = cai(json!(["sessionKey=sk-la-lam-day"])).await;
    assert_eq!((st, &v["ok"], &v["ket_qua_tung_khoa"][0]["ok"]), (400, &json!(false), &json!(false)), "{v}");
    assert!(v["ket_qua_tung_khoa"][0]["loi"].as_str().expect("lý do").contains("không nhận cookie"), "{v}");
    assert!(!v.to_string().contains("sk-la") && !kho().contains("sk-la"), "cookie hỏng không được lưu, cũng không lọt ra phản hồi");

    g.dat("sk-gia-het-luot", 200, noi(&["ổn"]));
    let (st, v) = cai(json!(["sessionKey=sk-gia-het-luot"])).await;
    assert_eq!((st, &v["ok"]), (400, &json!(false)), "{v}");
    let loi = v["ket_qua_tung_khoa"][0]["loi"].as_str().expect("lý do");
    assert!(loi.contains("quá tải") && loi.contains("37 giây"), "{v}");
    assert!(!loi.contains("Đăng nhập lại") && !v.to_string().contains("sk-gia-het-luot"));
    assert!(!kho().contains("sk-gia-het-luot"));

    // Cookie có dấu cách và nhiều phần vẫn là MỘT tài khoản; chỉ sessionKey được gửi đi.
    let (st, v) = cai(json!(["anthropic-device-id=may-1; sessionKey=sk-tay; cf_clearance=bo", "sessionKey=sk-la-lam-day"])).await;
    assert_eq!((st, &v["ok"]), (200, &json!(true)), "{v}");
    assert!(kho().contains("sk-tay") && kho().contains("sk-a") && !kho().contains("sk-la"), "giữ cả phiên đăng nhập tự động");
    g.tra.lock().expect("khoá").remove("sk-a");
    let (st, _, v) = chat(&app, hoi()).await;
    assert_eq!((st, &v["choices"][0]["message"]["content"]), (StatusCode::OK, &json!("từ cookie")), "{v}");
    assert_eq!(g.cac_goi("/completion").last().expect("có gọi").0["cookie"], "sessionKey=sk-tay");

    assert_eq!(goi(&app, "DELETE", "/api/modules/claude-web/khoa", Value::Null).await.0, StatusCode::OK);
    let (st, _, v) = chat(&app, hoi()).await;
    assert_eq!((st, &v["error"]["code"]), (StatusCode::SERVICE_UNAVAILABLE, &json!("no_account_available")), "{v}");
}

#[tokio::test]
async fn kiem_cookie_het_luot_giu_loi_va_thoi_gian_thu_lai() {
    let (g, url) = may_chu_gia().await;
    let tam = Tam::tao();
    g.dat("sk-gia-het-luot", 200, noi(&["ổn"]));
    let state = trang_thai(&tam, &url, &[]);
    let n = state.nha_cung_cap.tat_ca().into_iter().find(|n| n.id() == "claude-web").expect("Claude");
    let loi = n.kiem_cookie("sk-gia-het-luot").await.expect_err("hết lượt");
    assert!(loi.contains("quá tải") && loi.contains("37 giây"), "{loi}");
    assert!(!loi.contains("Đăng nhập lại") && !loi.contains("sk-gia-het-luot"));
}

#[tokio::test]
async fn kiem_cookie_chi_co_to_chuc_api_khong_bao_sai_cookie() {
    let (g, url) = may_chu_gia().await;
    let tam = Tam::tao();
    g.dat("sk-gia-chi-api", 200, noi(&["ổn"]));
    let state = trang_thai(&tam, &url, &[]);
    let n = state.nha_cung_cap.tat_ca().into_iter().find(|n| n.id() == "claude-web").expect("Claude");
    let loi = n.kiem_cookie("sk-gia-chi-api").await.expect_err("không có quyền chat");
    assert!(loi.contains("không có tổ chức nào chat được"), "{loi}");
    assert!(!loi.contains("Đăng nhập lại"));
}

#[tokio::test]
async fn chi_co_quyen_api_thi_chat_bang_tai_khoan_ke() {
    let (g, url) = may_chu_gia().await;
    let tam = Tam::tao();
    tam.ghi("bi_mat/claude-web.json", &phien(&[("gia-chi-api", 1), ("gia-du-phong", 2)]));
    g.dat("sk-gia-chi-api", 200, noi(&["không gọi"]));
    g.dat("sk-gia-du-phong", 200, noi(&["từ dự phòng"]));
    let app = app(&tam, &url, &[]);
    let (st, _, v) = chat(&app, hoi()).await;
    assert_eq!(st, StatusCode::OK, "{v}");
    assert_eq!(v["choices"][0]["message"]["content"], "từ dự phòng");
    let ds = g.cac_goi("/api/organizations");
    assert_eq!(ds[0].0["cookie"], "sessionKey=sk-gia-chi-api");
    assert_eq!(ds[1].0["cookie"], "sessionKey=sk-gia-du-phong");
    assert_eq!(cookie_buoc_tra_loi(&g), ["sessionKey=sk-gia-du-phong"]);
}

#[tokio::test]
async fn danh_sach_quyen_sai_dang_khong_chuyen_tai_khoan() {
    let (g, url) = may_chu_gia().await;
    let tam = Tam::tao();
    tam.ghi("bi_mat/claude-web.json", &phien(&[("gia-sai-dang", 1), ("gia-thu-hai", 2)]));
    g.dat("sk-gia-sai-dang", 200, noi(&["không gọi"]));
    g.dat("sk-gia-thu-hai", 200, noi(&["không gọi"]));
    let app = app(&tam, &url, &[]);
    let (st, _, v) = chat(&app, hoi()).await;
    assert_eq!(st, StatusCode::BAD_GATEWAY, "{v}");
    assert_eq!(v["error"]["code"], "upstream_shape_changed");
    assert!(v["error"]["message"].as_str().expect("thông báo").contains("tài khoản không có tổ chức nào chat được"), "{v}");
    assert!(cookie_buoc_tra_loi(&g).is_empty());
}

#[tokio::test]
async fn chua_phat_chu_ma_het_luot_thi_doi_tai_khoan_khi_chat_luong() {
    let (g, url) = may_chu_gia().await;
    let tam = Tam::tao();
    tam.ghi("bi_mat/claude-web.json", &phien(&[("gia-nghi", 1), ("gia-thu-hai", 2)]));
    g.dat("sk-gia-nghi", 200, String::new());
    g.dat("sk-gia-thu-hai", 200, noi(&["từ dự phòng"]));
    let app = app(&tam, &url, &[]);
    let mut yc = hoi();
    yc["stream"] = json!(true);
    let (st, _, luong) = goi(&app, "POST", "/v1/chat/completions", yc).await;
    assert_eq!(st, StatusCode::OK, "{luong}");
    assert_eq!(cookie_buoc_tra_loi(&g), ["sessionKey=sk-gia-nghi", "sessionKey=sk-gia-thu-hai"]);
    assert!(luong.contains("từ dự phòng") && luong.contains("[DONE]"), "{luong}");
    assert!(!luong.contains("rate_limit_error") && !luong.contains("đang nghĩ"), "{luong}");
}

#[tokio::test]
async fn vi_tri_anh_trong_loi_nhan_khop_thu_tu_tep_tai_len() {
    let (g, url) = may_chu_gia().await;
    let tam = Tam::tao();
    tam.ghi("bi_mat/claude-web.json", &phien(&[("gia-anh", 1)]));
    g.dat("sk-gia-anh", 200, noi(&["đã xem"]));
    let app = app(&tam, &url, &[]);
    let anh = |ma: &str| json!({"type": "image_url", "image_url": {"url": format!("data:image/png;base64,{ma}")}});
    let mut yc = hoi();
    yc["messages"][0]["content"] = json!([
        {"type": "text", "text": "Phòng khách:"},
        anh("YW5oLUEh"), anh("YW5oLUIh"),
        {"type": "text", "text": "Phòng bếp:"},
        anh("YW5oLUMh")
    ]);
    let (st, _, v) = chat(&app, yc).await;
    assert_eq!(st, StatusCode::OK, "{v}");
    let tai = g.cac_goi("/upload");
    assert_eq!(tai.len(), 3);
    for (i, dau) in ["anh-A!", "anh-B!", "anh-C!"].iter().enumerate() {
        assert!(tai[i].2.contains(dau), "ảnh {}", i + 1);
    }
    let goi = g.cac_goi("/completion");
    assert_eq!(goi.len(), 1);
    assert_eq!(goi[0].1["prompt"], "Phòng khách:\n[Ảnh 1]\n[Ảnh 2]\nPhòng bếp:\n[Ảnh 3]");
    assert_eq!(goi[0].1["files"], json!(["tep-1", "tep-2", "tep-3"]));
}

/// Cookie đã gọi bước trả lời (`/completion`), theo thứ tự. Bước «tổ chức» chỉ gọi một lần rồi nhớ nên không dùng để đếm.
fn cookie_buoc_tra_loi(g: &Gia) -> Vec<String> {
    g.cac_goi("/completion").iter().map(|x| x.0["cookie"].to_str().expect("cookie").to_string()).collect()
}

#[tokio::test]
async fn tam_dung_claude_khong_gui_cookie_va_bo_dung_chat_duoc_ngay() {
    let (g, url) = may_chu_gia().await;
    let tam = Tam::tao();
    let kho = phien(&[("a", 1), ("b", 2)]);
    let email = |khoa: &str| {
        kho["phien_dang_nhap_tu_dong"].as_object().expect("kho").iter()
            .find(|(_, p)| p["du_lieu"]["session_key"] == khoa).expect("phiên").0.clone()
    };
    let (a, b) = (email("sk-a"), email("sk-b"));
    tam.ghi("bi_mat/claude-web.json", &kho);
    g.dat("sk-a", 200, noi(&["từ a"]));
    g.dat("sk-b", 200, noi(&["từ b"]));
    let state = trang_thai(&tam, &url, &[]);
    let app = tao_router(state.clone());
    let dung = |ds: &[&str]| {
        state.nha_cung_cap.dat_tam_dung(std::collections::BTreeMap::from([(
            "claude-web".to_string(),
            ds.iter().map(|e| e.to_lowercase()).collect(),
        )]));
    };

    dung(&[&a]);
    let truoc = g.goi.lock().expect("sổ").len();
    for _ in 0..2 {
        let (st, _, v) = chat(&app, hoi()).await;
        assert_eq!(st, StatusCode::OK, "{v}");
        assert_eq!(v["choices"][0]["message"]["content"], "từ b");
    }
    {
        let ds = g.goi.lock().expect("sổ");
        let moi = &ds[truoc..];
        assert_eq!(moi.iter().filter(|x| x.1.ends_with("/completion")).count(), 2);
        // Kiểm cả bước lấy tổ chức và tạo hội thoại.
        for x in moi {
            assert_eq!(x.2["cookie"], "sessionKey=sk-b", "{}", x.1);
        }
    }

    dung(&[&a, &b]);
    let truoc = g.goi.lock().expect("sổ").len();
    let (st, _, v) = chat(&app, hoi()).await;
    assert_eq!(st, StatusCode::SERVICE_UNAVAILABLE, "{v}");
    assert_eq!(v["error"]["code"], "accounts_paused", "{v}");
    assert_eq!(g.goi.lock().expect("sổ").len(), truoc);

    dung(&[]);
    let (st, _, v) = chat(&app, hoi()).await;
    assert_eq!(st, StatusCode::OK, "{v}");
    let n = state.nha_cung_cap.tat_ca().into_iter().find(|n| n.id() == "claude-web").expect("Claude");
    assert!(n.phien_hong().is_empty());
    assert!(n.nghi(&a).is_empty() && n.nghi(&b).is_empty());

    // Bể dùng tiếp tài khoản đang dùng, nên dừng B để biết A vừa bật lại có dùng được ngay không.
    dung(&[&b]);
    let (st, _, v) = chat(&app, hoi()).await;
    assert_eq!(st, StatusCode::OK, "{v}");
    assert_eq!(v["choices"][0]["message"]["content"], "từ a");
    assert_eq!(cookie_buoc_tra_loi(&g).last().expect("lượt"), "sessionKey=sk-a");
}

#[tokio::test(flavor = "multi_thread")]
async fn tai_khoan_403_tron_chi_nghi_khi_tai_khoan_sau_tra_loi_duoc() {
    let (g, url) = may_chu_gia().await;
    let tam = Tam::tao();
    tam.ghi("bi_mat/claude-web.json", &phien(&[("a", 1), ("b", 2)]));
    let app = app(&tam, &url, &[]);
    g.dat("sk-a", 403, "<html>nope</html>".into());
    g.dat("sk-b", 200, noi(&["từ b"]));
    let (st, _, v) = chat(&app, hoi()).await;
    assert_eq!((st, &v["choices"][0]["message"]["content"]), (StatusCode::OK, &json!("từ b")), "{v}");
    // b trả lời được ⇒ a mới bị ghi nghỉ có hạn. Giờ a «lành» lại nhưng b hết lượt: a vẫn đang nghỉ nên không được gọi.
    g.dat("sk-a", 200, noi(&["từ a"]));
    g.dat("sk-b", 429, json!({"type": "error", "error": {"type": "rate_limit_error", "message": "quá tải"}}).to_string());
    let (st, _, v) = chat(&app, hoi()).await;
    assert_eq!(st, StatusCode::TOO_MANY_REQUESTS, "{v}");
    assert_eq!(cookie_buoc_tra_loi(&g), ["sessionKey=sk-a", "sessionKey=sk-b", "sessionKey=sk-b"], "a nghỉ nên lượt 2 không gọi a");
}

#[tokio::test(flavor = "multi_thread")]
async fn moi_tai_khoan_cung_403_tron_thi_tra_502_goc_va_khong_ai_bi_ghi_nghi() {
    let (g, url) = may_chu_gia().await;
    let tam = Tam::tao();
    tam.ghi("bi_mat/claude-web.json", &phien(&[("a", 1), ("b", 2)]));
    let app = app(&tam, &url, &[]);
    for k in ["sk-a", "sk-b"] {
        g.dat(k, 403, "<html>nope</html>".into());
    }
    for _ in 0..2 {
        let (st, _, v) = chat(&app, hoi()).await;
        assert_eq!((st, &v["error"]["code"]), (StatusCode::BAD_GATEWAY, &json!("upstream_forbidden")), "{v}");
        assert!(!v.to_string().contains("sk-a") && !v.to_string().contains("sk-b"), "lộ cookie: {v}");
    }
    // Không ai bị ghi: lượt 2 vẫn thử lại cả hai (trước đây lượt 2 trả «hết tài khoản» mà không gọi).
    assert_eq!(cookie_buoc_tra_loi(&g), ["sessionKey=sk-a", "sessionKey=sk-b", "sessionKey=sk-a", "sessionKey=sk-b"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn tai_khoan_403_roi_tai_khoan_sau_het_luot_thi_tai_khoan_403_khong_bi_ghi() {
    let (g, url) = may_chu_gia().await;
    let tam = Tam::tao();
    tam.ghi("bi_mat/claude-web.json", &phien(&[("a", 1), ("b", 2)]));
    let app = app(&tam, &url, &[]);
    g.dat("sk-a", 403, "<html>nope</html>".into());
    g.dat("sk-b", 429, json!({"type": "error", "error": {"type": "rate_limit_error", "message": "quá tải"}}).to_string());
    assert_eq!(chat(&app, hoi()).await.0, StatusCode::TOO_MANY_REQUESTS);
    let (st, _, v) = chat(&app, hoi()).await;
    assert_eq!((st, &v["error"]["code"]), (StatusCode::BAD_GATEWAY, &json!("upstream_forbidden")), "{v}");
    // b (429) nghỉ ngay; a chưa có bằng chứng nên lượt 2 vẫn được thử lại.
    assert_eq!(cookie_buoc_tra_loi(&g), ["sessionKey=sk-a", "sessionKey=sk-b", "sessionKey=sk-a"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn tai_khoan_429_roi_tai_khoan_sau_403_thi_van_tra_429_kem_gio_hoi() {
    let (g, url) = may_chu_gia().await;
    let tam = Tam::tao();
    tam.ghi("bi_mat/claude-web.json", &phien(&[("a", 1), ("b", 2)]));
    let app = app(&tam, &url, &[]);
    let hoi_luc = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).expect("giờ").as_secs() + 1000;
    let trong = json!({"type": "exceeded_limit", "resetsAt": hoi_luc}).to_string();
    g.dat("sk-a", 429, json!({"type": "error", "error": {"type": "rate_limit_error", "message": trong}}).to_string());
    g.dat("sk-b", 403, "<html>nope</html>".into());
    // 403 trơn đến SAU lỗi hết hạn mức: không được ghi đè lời của a (mất giờ hồi, hoặc lọt 403 ra cho khách).
    let (st, h, v) = chat(&app, hoi()).await;
    assert_eq!(st, StatusCode::TOO_MANY_REQUESTS, "{v}");
    let cho: u64 = h["retry-after"].to_str().expect("giờ").parse().expect("số");
    assert!((900..=1000).contains(&cho), "{cho}");
}

#[tokio::test(flavor = "multi_thread")]
async fn tai_khoan_401_roi_tai_khoan_sau_403_thi_khong_lot_403_ra_cho_khach() {
    let (g, url) = may_chu_gia().await;
    let tam = Tam::tao();
    tam.ghi("bi_mat/claude-web.json", &phien(&[("a", 1), ("b", 2)]));
    let app = app(&tam, &url, &[]);
    g.dat("sk-a", 401, json!({"type": "error", "error": {"type": "authentication_error", "message": "hết phiên"}}).to_string());
    g.dat("sk-b", 403, "<html>nope</html>".into());
    let (st, _, v) = chat(&app, hoi()).await;
    assert_eq!(st, StatusCode::SERVICE_UNAVAILABLE, "{v}");
    assert_ne!(v["error"]["code"], json!("upstream_forbidden"), "a đã được xác định là cần đăng nhập lại, không phải chuyện chặn mạng: {v}");
}

#[tokio::test(flavor = "multi_thread")]
async fn thinking_delta_roi_het_luot_thi_doi_tai_khoan() {
    let (g, url) = may_chu_gia().await;
    let tam = Tam::tao();
    tam.ghi("bi_mat/claude-web.json", &phien(&[("a", 1), ("b", 2)]));
    let app = app(&tam, &url, &[]);
    let stream_a = concat!(
        "event: message_start\ndata: {\"type\":\"message_start\",\"message\":{\"model\":\"claude-that-9\"}}\n\n",
        "event: content_block_delta\ndata: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"thinking_delta\",\"thinking\":\"đang nghĩ\"}}\n\n",
        "event: error\ndata: {\"type\":\"error\",\"error\":{\"type\":\"rate_limit_error\",\"message\":\"quá tải\"}}\n\n"
    );
    g.dat("sk-a", 200, stream_a.into());
    g.dat("sk-b", 200, noi(&["từ b"]));
    let (st, _, v) = chat(&app, hoi()).await;
    assert_eq!((st, &v["choices"][0]["message"]["content"]), (StatusCode::OK, &json!("từ b")), "{v}");
}

#[tokio::test(flavor = "multi_thread")]
async fn anh_giu_vi_tri_trong_loi_nhan() {
    let (g, url) = may_chu_gia().await;
    let tam = Tam::tao();
    tam.ghi("bi_mat/claude-web.json", &phien(&[("a", 1)]));
    let app = app(&tam, &url, &[]);
    g.dat("sk-a", 200, noi(&["xong"]));
    let anh = "data:image/png;base64,iVBORw0KGgo=";
    let than = json!({"model": "clw/auto", "messages": [{"role": "user", "content": [
        {"type": "text", "text": "Phòng khách:"},
        {"type": "image_url", "image_url": {"url": anh}},
        {"type": "text", "text": "Phòng bếp:"},
        {"type": "image_url", "image_url": {"url": anh}}
    ]}]});
    let (st, _, v) = chat(&app, than).await;
    assert_eq!(st, StatusCode::OK, "{v}");
    let goi = g.cac_goi("/completion");
    let prompt = goi.last().expect("lượt completion").1["prompt"].as_str().expect("prompt");
    assert!(prompt.contains("Phòng khách:\n[Ảnh 1]\nPhòng bếp:\n[Ảnh 2]"), "{prompt}");
}
