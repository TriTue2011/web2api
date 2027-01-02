//! `gemini-web`: gửi ảnh, PDF; vẽ và sửa ảnh; tạo video. Google và BotGuard đều là máy giả.
#![forbid(unsafe_code)]

mod chung_gemini;

use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use axum::Router;
use axum::body::{Body, to_bytes};
use axum::extract::{Form, Query};
use axum::http::{HeaderMap, Request};
use axum::response::{IntoResponse, Redirect, Response};
use axum::routing::{get, post};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use serde_json::{Value, json};
use tower::ServiceExt;

use may_chu::cau_hinh::CauHinh;
use may_chu::gemini_web::luong_moi::{BanTinProto, GiaTriProto, giai_ma_proto, lay_chuoi_proto, lay_duong_dan_proto, ma_hoa_proto};
use may_chu::nha_cung_cap::NhaCungCapChat;
use may_chu::{AppState, tao_router};

const KHOA_QT: &str = "khoa-quan-tri-gia-anh-0001";
const PNG_B64: &str = "iVBORw0KGgpnaWE=";
/// MP4 tối thiểu có một track hình (moov/trak/mdia/hdlr «vide»), như tệp Gemini trả thật.
const MP4: &[u8] = b"\0\0\0\x18ftypmp42\0\0\0\0mp42isom\0\0\0\x2cmoov\0\0\0\x24trak\0\0\0\x1cmdia\0\0\0\x14hdlr\0\0\0\0\0\0\0\0vide-video-gia";

fn mp3_gia() -> Vec<u8> {
    // Header ff fb 90 khai khung MPEG dài đúng 417 byte.
    let mut b = vec![0xff, 0xfb, 0x90, 0];
    b.resize(417, 0);
    b
}

struct Tam(PathBuf);

impl Drop for Tam {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[derive(Default)]
struct So {
    /// Khung ngữ cảnh gần nhất của từng tài khoản.
    ngu_canh: HashMap<String, BanTinProto>,
    /// (tài khoản, việc)
    luot: Vec<(String, &'static str)>,
    tai_len: Vec<String>,
    loi_nhan: Vec<BanTinProto>,
    /// Số lần tải địa chỉ video: lần đầu trả 206 (đang dựng).
    tai_video: usize,
    /// Các đường nhạc đã thật sự được hỏi, theo thứ tự.
    tai_nhac: Vec<String>,
}

type Chung = Arc<Mutex<So>>;

fn tk(h: &HeaderMap) -> String {
    let ck = h.get("cookie").and_then(|v| v.to_str().ok()).unwrap_or("");
    ck.split("; ").find_map(|c| c.strip_prefix("__Secure-1PSID=")).unwrap_or("").to_string()
}

fn msg(ds: Vec<(u32, GiaTriProto)>) -> GiaTriProto {
    let mut m = BanTinProto::new();
    for (k, v) in ds {
        m.entry(k).or_default().push(v);
    }
    GiaTriProto::Message(m)
}

fn chu(s: &str) -> GiaTriProto {
    GiaTriProto::Bytes(s.as_bytes().to_vec())
}

fn su_kien(van_ban: &str, anh: &[String], video: &[String]) -> String {
    su_kien_day_du(van_ban, anh, video, &[])
}

fn su_kien_day_du(van_ban: &str, anh: &[String], video: &[String], nhac: &[String]) -> String {
    let mut uv = vec![(1, chu("rc_1")), (2, msg(vec![(1, chu(van_ban))])), (9, msg(vec![(1, GiaTriProto::Varint(2))]))];
    let mut rich = Vec::new();
    if !anh.is_empty() {
        let muc = anh.iter().map(|u| (1, msg(vec![(1, msg(vec![(4, msg(vec![(4, chu(u))]))]))]))).collect();
        rich.push((8, msg(muc)));
    }
    if !video.is_empty() {
        // Khối video lồng nhiều tầng; tầng trong cùng còn ở dạng bytes như Google gửi.
        let trong = msg(video.iter().map(|u| (8, chu(u))).collect());
        let GiaTriProto::Message(m) = msg(vec![(1, trong)]) else { unreachable!() };
        let khoi_video = msg(vec![(1, GiaTriProto::Bytes(ma_hoa_proto(&m)))]);
        rich.push((60, msg(vec![(1, khoi_video)])));
    }
    if !nhac.is_empty() {
        // Khối nhạc [13, 87] cùng dạng lồng với video nhưng tách biệt [13, 60].
        let trong = msg(nhac.iter().map(|u| (8, chu(u))).collect());
        let GiaTriProto::Message(m) = msg(vec![(1, trong)]) else { unreachable!() };
        let khoi_nhac = msg(vec![(1, GiaTriProto::Bytes(ma_hoa_proto(&m)))]);
        rich.push((87, msg(vec![(1, khoi_nhac)])));
    }
    if !rich.is_empty() {
        uv.push((13, msg(rich)));
    }
    let hop = msg(vec![(2, msg(vec![(1, chu("c_1")), (2, chu("r_1"))])), (5, msg(uv)), (26, chu("ma-hoi-thoai"))]);
    let boc = [4, 4, 1, 7, 2].into_iter().fold(hop, |trong, k| msg(vec![(k, trong)]));
    let GiaTriProto::Message(m) = boc else { unreachable!() };
    STANDARD.encode(ma_hoa_proto(&m))
}

/// Sự kiện giữa chừng: chỉ có chữ, chưa xong.
fn su_kien_do(van_ban: &str) -> String {
    let uv = msg(vec![(1, chu("rc_1")), (2, msg(vec![(1, chu(van_ban))]))]);
    let hop = msg(vec![(2, msg(vec![(1, chu("c_1")), (2, chu("r_1"))])), (5, uv)]);
    let boc = [4, 4, 1, 7, 2].into_iter().fold(hop, |trong, k| msg(vec![(k, trong)]));
    let GiaTriProto::Message(m) = boc else { unreachable!() };
    STANDARD.encode(ma_hoa_proto(&m))
}

fn khung(v: &Value) -> String {
    let s = v.to_string();
    format!("{}\n{s}", s.len())
}

fn dem(m: &BanTinProto, duong: &[u32], cuoi: u32) -> usize {
    match lay_duong_dan_proto(m, duong) {
        Some(GiaTriProto::Message(x)) => x.get(&cuoi).map_or(0, Vec::len),
        _ => 0,
    }
}

fn google(so: &Chung) -> Router {
    let (s1, s2, s3, s4, s5) = (so.clone(), so.clone(), so.clone(), so.clone(), so.clone());
    let gui = move |Query(q): Query<HashMap<String, String>>, h: HeaderMap, Form(f): Form<HashMap<String, String>>| async move {
        if q.contains_key("$httpHeaders") {
            return ([("x-http-session-id", "gs-1")], khung(&json!([[0, ["c", "sid-1"]]]))).into_response();
        }
        if let (Some(ofs), Some(d)) = (f.get("ofs"), f.get("req0___data__")) {
            let m = giai_ma_proto(&STANDARD.decode(d).expect("b64")).expect("proto");
            let mut s = s1.lock().expect("khoá");
            match ofs.as_str() {
                "0" => _ = s.ngu_canh.insert(tk(&h), m),
                "1" => s.loi_nhan.push(m),
                _ => {}
            }
        }
        "ok".into_response()
    };
    let nhan = move |h: HeaderMap| async move {
        let ten = tk(&h);
        let goc = format!("http://{}", h["host"].to_str().expect("host"));
        let mut s = s2.lock().expect("khoá");
        let nc = s.ngu_canh.get(&ten).cloned().unwrap_or_default();
        let ve = matches!(lay_duong_dan_proto(&nc, &[1, 8, 5, 1, 50]), Some(GiaTriProto::Varint(14)));
        let video = matches!(lay_duong_dan_proto(&nc, &[1, 8, 5, 1, 50]), Some(GiaTriProto::Varint(11)));
        let nhac = matches!(lay_duong_dan_proto(&nc, &[1, 8, 5, 1, 50]), Some(GiaTriProto::Varint(21)));
        let tep = dem(&nc, &[1, 8, 5, 1, 1], 4);
        s.luot.push((ten.clone(), if ve { "ve" } else if video { "video" } else if nhac { "nhac" } else { "chat" }));
        if ten.starts_with("sua") {
            // Gemini sửa đoạn đã viết; chỉ kèm ảnh khi khách gửi tệp.
            let anh = if tep > 0 { vec![format!("{goc}/anh/1")] } else { vec![] };
            return khung(&json!([[1, [su_kien_do("Ảnh của Lan")]], [2, [su_kien("Ảnh của Mai!", &anh, &[])]]]));
        }
        if nhac {
            if ten.starts_with("het") {
                return khung(&json!({"error": {"code": 400, "details": [{"code": 1056}]}}));
            }
            // Kiểm «chuyen» trước «chu»: tên tài khoản tải hỏng cũng bắt đầu bằng «chu»,
            // xét ngược thứ tự thì ca chuyển hướng thành chỉ-trả-chữ và sang tài khoản kế.
            if ten.starts_with("doi") {
                // Khung đầu đưa URL cũ, khung sau thay bằng URL mới: chỉ URL cuối được tải.
                return khung(&json!([
                    [1, [su_kien_day_du("Nhạc đây.", &[], &[], &[format!("{goc}/nhac/bai.mp4")])]],
                    [2, [su_kien_day_du("Nhạc đây.", &[], &[], &[format!("{goc}/nhac/bai")])]]
                ]));
            }
            let (chu, ds, ds_video) = if ten.starts_with("chuyen") {
                ("Nhạc đây.", vec![format!("{goc}/nhac/chuyen")], Vec::new())
            } else if ten.starts_with("rac") {
                ("Nhạc đây.", vec![format!("{goc}/nhac/rac.mp3")], Vec::new())
            } else if ten.starts_with("lon") {
                ("Nhạc đây.", vec![format!("{goc}/nhac/lon.mp3")], Vec::new())
            } else if ten.starts_with("chu") {
                ("Tôi không tạo được nhạc.", Vec::new(), Vec::new())
            } else if ten.starts_with("rong") {
                ("", Vec::new(), Vec::new())
            } else {
                (
                    "Nhạc đây.",
                    vec![
                        format!("{goc}/nhac/bia.png"),
                        "https://vi-du.test/nhac.mp3".to_string(),
                        format!("{goc}/nhac/bai.mp4"),
                        format!("{goc}/nhac/bai"),
                    ],
                    vec![format!("{goc}/video/1")],
                )
            };
            return khung(&json!([[1, [su_kien_day_du(chu, &[], &ds_video, &ds)]]]));
        }
        if video {
            let ds = if ten.starts_with("chu") {
                vec![]
            } else {
                vec!["https://vi-du.test/ngoai.mp4".to_string(), format!("{goc}/video/xem-truoc"), format!("{goc}/video/1")]
            };
            return khung(&json!([[1, [su_kien("Video của bạn đây.", &[], &ds)]]]));
        }
        let giu_cho = "http://googleusercontent.com/image_generation_content/0";
        if ve && ten.starts_with("het") {
            return khung(&json!({"error": {"code": 400, "details": [{"code": 1056}]}}));
        }
        let anh = if ve || tep > 0 { vec![format!("{goc}/anh/1")] } else { vec![] };
        let van_ban = if ve { giu_cho.to_string() } else { format!("có {tep} tệp {giu_cho}") };
        khung(&json!([[1, [su_kien(&van_ban, &anh, &[])]]]))
    };
    let tai_len = move |h: HeaderMap, than: axum::body::Bytes| async move {
        assert!(h["x-tenant-id"] == "bard-storage" && h["push-id"] == "feeds/thu" && tk(&h).contains('-'));
        let mut s = s3.lock().expect("khoá");
        s.tai_len.push(String::from_utf8_lossy(&than).into_owned());
        format!("/contrib_service/ttl_1d/tep-{}", s.tai_len.len())
    };
    let app = Router::new()
        .route("/app", get(|| async { r#"<script>WIZ_global_data={"SNlM0e":"snl-1","qKIAYe":"feeds\/thu"};</script>"# }))
        .route("/v1/processSession", post(gui).get(nhan))
        .route("/upload/", post(tai_len))
        .route("/anh/{ten}", get(|p: axum::extract::Path<String>| async move {
            assert_eq!(p.0, "1=s2048-rj", "xin bản lớn");
            Redirect::temporary("/anh-that")
        }))
        .route("/anh-that", get(|| async { STANDARD.decode(PNG_B64).expect("b64") }))
        .route("/video/xem-truoc", get(|| async { STANDARD.decode(PNG_B64).expect("b64") }))
        .route("/video/1", get(move || async move {
            let mut s = s4.lock().expect("khoá");
            s.tai_video += 1;
            if s.tai_video == 1 { (axum::http::StatusCode::PARTIAL_CONTENT, b"dang-dung".to_vec()) } else { (axum::http::StatusCode::OK, MP4.to_vec()) }
        }))
        .route("/nhac/{ten}", get(move |p: axum::extract::Path<String>| async move {
            let ten = p.0;
            let lan_bai = {
                let mut s = s5.lock().expect("khoá");
                s.tai_nhac.push(format!("/nhac/{ten}"));
                s.tai_nhac.iter().filter(|d| *d == "/nhac/bai").count()
            };
            match ten.as_str() {
                "bia.png" => (axum::http::StatusCode::OK, STANDARD.decode(PNG_B64).expect("b64")).into_response(),
                "bai.mp4" => (axum::http::StatusCode::OK, MP4.to_vec()).into_response(),
                "bai" if lan_bai == 1 => (axum::http::StatusCode::PARTIAL_CONTENT, b"dang-dung".to_vec()).into_response(),
                "bai" => (axum::http::StatusCode::OK, mp3_gia()).into_response(),
                "chuyen" => Redirect::temporary("https://vi-du.test/nhac.mp3").into_response(),
                "rac.mp3" => (axum::http::StatusCode::OK, b"<html>khong phai nhac</html>".to_vec()).into_response(),
                "lon.mp3" => {
                    let mut b = mp3_gia();
                    b.resize((10 << 20) + 1, 0);
                    (axum::http::StatusCode::OK, b).into_response()
                }
                _ => (axum::http::StatusCode::NOT_FOUND, Vec::new()).into_response(),
            }
        }));
    chung_gemini::co_model(app)
}

async fn mo(app: Router) -> String {
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("mở cổng");
    let goc = format!("http://{}", l.local_addr().expect("địa chỉ"));
    tokio::spawn(async move { axum::serve(l, app).await });
    goc
}

async fn dung_trang_thai(tai_khoan: &[&str]) -> (Tam, Chung, AppState) {
    static DEM: AtomicU64 = AtomicU64::new(0);
    let tam = Tam(std::env::temp_dir().join(format!("w2a-gemini-anh-{}-{}", std::process::id(), DEM.fetch_add(1, Ordering::Relaxed))));
    fs::create_dir_all(&tam.0).expect("tạo thư mục");
    let tep = tam.0.join("ck.json");
    let ck: Vec<String> = tai_khoan.iter().map(|t| format!("__Secure-1PSID={t}; __Secure-1PSIDTS=ts; SAPISID=gia")).collect();
    fs::write(&tep, json!(ck).to_string()).expect("ghi");
    fs::set_permissions(&tep, std::os::unix::fs::PermissionsExt::from_mode(0o600)).expect("quyền");
    let so = Chung::default();
    let bg = mo(Router::new().route("/phien/{ma}/snapshot", post(|| async { axum::Json(json!({"response": "!bg", "salt": "s"})) }))).await;
    let bien: HashMap<&str, String> = HashMap::from([
        ("WEB2API_DATA", tam.0.to_string_lossy().into_owned()),
        ("WEB2API_ADMIN_KEY", KHOA_QT.into()),
        ("W2A_GEMINI_COOKIES_FILE", tep.to_string_lossy().into_owned()),
        ("W2A_GEMINI_DUONG_TRUYEN", "moi".into()),
        ("W2A_GEMINI_BASE_URL", mo(google(&so)).await),
        ("W2A_GEMINI_BOTGUARD_URL", bg),
        ("W2A_GEMINI_BOTGUARD_KEY", "khoa-botguard-gia-anh-00001".into()),
        ("WEB2API_TEST_CHO_PHEP_LOOPBACK", "1".into()),
    ]);
    let ch = CauHinh::tu_tra_cuu(|k| bien.get(k).cloned());
    (tam, so, AppState::moi(ch).expect("AppState"))
}

async fn dung(tai_khoan: &[&str]) -> (Tam, Chung, Router) {
    let (tam, so, st) = dung_trang_thai(tai_khoan).await;
    (tam, so, tao_router(st))
}

/// Gọi thẳng khả năng `nhac` của nhà cung cấp, không mở đường API.
async fn goi_nhac(
    st: &AppState,
    than: Value,
) -> Result<(u16, String, Vec<u8>), (u16, Option<String>, String, String)> {
    let ncc = st
        .nha_cung_cap
        .tat_ca()
        .into_iter()
        .find(|n| n.cung_cap().iter().any(|c| c == "nhac"))
        .expect("nhà cung cấp nhạc");
    match ncc.goi_kha_nang("nhac", &than).await {
        Ok(ph) => Ok((ph.ma, ph.kieu, ph.than)),
        Err(e) => Err((e.ma, e.code.clone(), e.thong_diep.clone(), format!("{e:?}"))),
    }
}

async fn gui(app: &Router, duong: &str, khoa: Option<&str>, kieu: &str, than: Vec<u8>) -> (u16, Value) {
    let mut yc = Request::post(duong)
        .header("host", "testserver")
        .header("content-type", kieu)
        .extension(axum::extract::ConnectInfo(std::net::SocketAddr::from(([127, 0, 0, 1], 1234))));
    if let Some(k) = khoa {
        yc = yc.header("authorization", format!("Bearer {k}"));
    }
    let r: Response = app.clone().oneshot(yc.body(Body::from(than)).expect("yêu cầu")).await.expect("gọi");
    let ma = r.status().as_u16();
    let b = to_bytes(r.into_body(), 1 << 20).await.expect("thân");
    (ma, serde_json::from_slice(&b).unwrap_or(Value::Null))
}

async fn goi(app: &Router, duong: &str, than: Value) -> (u16, Value) {
    gui(app, duong, Some(KHOA_QT), "application/json", than.to_string().into_bytes()).await
}

fn ve(prompt: &str) -> Value {
    json!({"model": "gemini-web/image", "prompt": prompt, "size": "1024x1792"})
}

#[tokio::test(flavor = "multi_thread")]
async fn chat_kem_anh_va_pdf_va_nhan_anh_ve() {
    let (_t, so, app) = dung(&["tk-1"]).await;
    let pdf = format!("data:application/pdf;base64,{}", STANDARD.encode("%PDF-1.7 thu"));
    let nd = json!([
        {"type": "text", "text": "Xem giúp"},
        {"type": "image_url", "image_url": {"url": format!("data:image/png;base64,{PNG_B64}")}},
        {"type": "file", "file": {"filename": "hop-dong.pdf", "file_data": pdf}},
    ]);
    let (ma, v) = goi(&app, "/v1/chat/completions", json!({"model": "gemini-web/auto", "messages": [{"role": "user", "content": nd}]})).await;
    let tra = v["choices"][0]["message"]["content"].as_str().unwrap_or("").to_string();
    assert_eq!((ma, tra.as_str()), (200, format!("có 2 tệp \n\n![Ảnh](data:image/png;base64,{PNG_B64})").as_str()), "{v}");
    let s = so.lock().expect("khoá");
    assert!(s.tai_len.len() == 2 && s.tai_len[1].contains("hop-dong.pdf") && s.tai_len[1].contains("%PDF-1.7 thu"), "{:?}", s.tai_len);
    let kem = |m: &BanTinProto, d: &[u32]| lay_chuoi_proto(m, d).unwrap_or_default();
    let p = &s.loi_nhan[0];
    assert!(kem(p, &[2, 9, 1]).contains("Xem giúp") && kem(p, &[2, 9, 1]).contains("hop-dong.pdf"));
    assert_eq!(dem(p, &[2, 9, 3], 3), 2);
    assert_eq!((kem(p, &[2, 9, 3, 3, 1, 1]), kem(p, &[2, 9, 3, 3, 1, 4])), ("/contrib_service/ttl_1d/tep-1".into(), "image/png".into()));
}

#[tokio::test(flavor = "multi_thread")]
async fn het_luot_ve_thi_doi_tai_khoan_ma_van_chat() {
    let (_t, so, app) = dung(&["het-1", "tot-2"]).await;
    for _ in 0..3 {
        let (ma, v) = goi(&app, "/v1/images/generations", ve("con mèo")).await;
        assert_eq!((ma, &v["data"]), (200, &json!([{"b64_json": PNG_B64}])), "{v}");
    }
    for _ in 0..2 {
        let (ma, v) = goi(&app, "/v1/chat/completions", json!({"model": "gemini-web/auto", "messages": [{"role": "user", "content": "chào"}]})).await;
        assert_eq!((ma, &v["choices"][0]["message"]["content"]), (200, &json!("có 0 tệp ")), "{v}");
    }
    let s = so.lock().expect("khoá");
    let lan = |t: &str, viec: &str| s.luot.iter().filter(|(a, b)| a == t && *b == viec).count();
    // Hết lượt vẽ chỉ bỏ qua khi vẽ: chat vẫn dùng tài khoản đầu, không nhảy sang tài khoản dự phòng.
    assert_eq!((lan("het-1", "ve"), lan("tot-2", "ve"), lan("het-1", "chat")), (1, 3, 2), "{:?}", s.luot);
    assert!(lay_chuoi_proto(&s.loi_nhan[0], &[2, 9, 1]).unwrap_or_default().contains("9:16"));
}

#[tokio::test(flavor = "multi_thread")]
async fn sua_anh_va_moi_tai_khoan_het_luot() {
    let (_t, so, app) = dung(&["tk-1"]).await;
    let mut than = "--b\r\nContent-Disposition: form-data; name=\"model\"\r\n\r\ngemini-web/image\r\n--b\r\nContent-Disposition: form-data; name=\"prompt\"\r\n\r\nthêm mũ\r\n--b\r\nContent-Disposition: form-data; name=\"image\"; filename=\"a.png\"\r\nContent-Type: image/png\r\n\r\n".as_bytes().to_vec();
    than.extend(STANDARD.decode(PNG_B64).expect("b64"));
    than.extend(b"\r\n--b--\r\n");
    let (ma, v) = gui(&app, "/v1/images/edits", Some(KHOA_QT), "multipart/form-data; boundary=b", than).await;
    assert_eq!((ma, &v["data"][0]["b64_json"]), (200, &json!(PNG_B64)), "{v}");
    assert_eq!(so.lock().expect("khoá").tai_len.len(), 1);

    let (_t, _so, app) = dung(&["het-1"]).await;
    let (ma, v) = goi(&app, "/v1/images/generations", ve("a")).await;
    assert_eq!((ma, &v["error"]["code"]), (429, &json!("rate_limit_exceeded")), "{v}");
}

#[tokio::test(flavor = "multi_thread")]
async fn khong_khoa_thi_khong_ve_duoc() {
    let (_t, so, app) = dung(&["tk-1"]).await;
    for khoa in [None, Some("khoa-la")] {
        assert_eq!(gui(&app, "/v1/images/generations", khoa, "application/json", ve("a").to_string().into_bytes()).await.0, 401);
    }
    assert!(so.lock().expect("khoá").luot.is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn tao_nhac_uu_tien_tieng_cho_206_va_chi_gui_prompt() {
    let (_t, so, st) = dung_trang_thai(&["nhac-1"]).await;
    let loi = goi_nhac(&st, json!({"prompt": "bài hát về mưa", "lich_su": "câu trò chuyện khác"}))
        .await
        .expect_err("thừa trường phải bị loại");
    assert_eq!((loi.0, loi.1.as_deref()), (400, Some("invalid_prompt")), "{loi:?}");
    assert!(so.lock().expect("khoá").luot.is_empty());

    let (ma, kieu, than) = goi_nhac(&st, json!({"prompt": "bài hát về mưa"}))
        .await
        .expect("tạo nhạc");
    assert_eq!((ma, kieu.as_str(), than), (200, "audio/mpeg", mp3_gia()));

    let s = so.lock().expect("khoá");
    assert_eq!(s.luot, vec![("nhac-1".to_string(), "nhac")]);
    // Ảnh bìa đứng đầu khối, địa chỉ ngoài Google bị chặn trước khi gửi, URL không đuôi được thử
    // trước MP4 và 206 được hỏi lại tới 200; khối video đi kèm không bị tải.
    assert_eq!(s.tai_nhac, vec!["/nhac/bai".to_string(), "/nhac/bai".to_string()]);
    assert_eq!(s.tai_video, 0);
    let nc = &s.ngu_canh["nhac-1"];
    assert_eq!(tho(nc, &[1, 1, 5], 3), Some(GiaTriProto::Bytes(vec![5])), "cờ công cụ nhạc");
    assert_eq!(tho(nc, &[1, 8, 5, 1], 50), Some(GiaTriProto::Varint(21)), "chế độ nhạc");
    assert_eq!(tho(nc, &[1, 8, 5, 1], 46), Some(GiaTriProto::Varint(1)), "lượt tạm thời");
    assert_eq!(lay_chuoi_proto(&s.loi_nhan[0], &[2, 9, 1]).as_deref(), Some("bài hát về mưa"));
}

#[tokio::test(flavor = "multi_thread")]
async fn tao_nhac_phan_biet_chu_rong_429_va_tai_hong() {
    let loi_cua = |kq: Result<(u16, String, Vec<u8>), (u16, Option<String>, String, String)>| match kq {
        Err(e) => e,
        Ok(v) => panic!("phải lỗi, nhận {v:?}"),
    };

    // Tài khoản đầu chỉ trả chữ thì sang tài khoản kế.
    let (_t, so, st) = dung_trang_thai(&["chu-1", "nhac-2"]).await;
    let (ma, kieu, than) = goi_nhac(&st, json!({"prompt": "a"})).await.expect("tài khoản kế tạo nhạc");
    assert_eq!((ma, kieu.as_str(), than), (200, "audio/mpeg", mp3_gia()));
    assert_eq!(
        so.lock().expect("khoá").luot,
        vec![("chu-1".to_string(), "nhac"), ("nhac-2".to_string(), "nhac")]
    );

    // Mọi tài khoản chỉ trả chữ, và chữ kèm 429, đều là music_not_available như tao_video.
    for tai_khoan in [&["chu-1", "chu-2"][..], &["chu-1", "het-2"][..]] {
        let (_t, _so, st) = dung_trang_thai(tai_khoan).await;
        let loi = loi_cua(goi_nhac(&st, json!({"prompt": "a"})).await);
        assert_eq!((loi.0, loi.1.as_deref()), (502, Some("music_not_available")), "{loi:?}");
    }

    // Kết quả trống không có chữ thì không phải music_not_available.
    let (_t, _so, st) = dung_trang_thai(&["rong-1"]).await;
    let loi = loi_cua(goi_nhac(&st, json!({"prompt": "a"})).await);
    assert_eq!((loi.0, loi.1.as_deref()), (502, Some("no_music")), "{loi:?}");

    // Mọi tài khoản 429 giữ lỗi giới hạn lượt kèm Retry-After.
    let (_t, so, st) = dung_trang_thai(&["het-1", "het-2"]).await;
    let loi = loi_cua(goi_nhac(&st, json!({"prompt": "a"})).await);
    assert_eq!((loi.0, loi.1.as_deref()), (429, Some("rate_limit_exceeded")), "{loi:?}");
    assert!(loi.3.contains("Retry-After"), "{loi:?}");
    assert_eq!(
        so.lock().expect("khoá").luot,
        vec![("het-1".to_string(), "nhac"), ("het-2".to_string(), "nhac")]
    );

    // Chuyển hướng ra ngoài, byte không phải âm thanh và tệp vượt trần đều là lỗi tải:
    // báo luôn, không tốn lượt tài khoản kế.
    for (tai_khoan, duong) in [
        ("chuyen-1", "/nhac/chuyen"),
        ("rac-1", "/nhac/rac.mp3"),
        ("lon-1", "/nhac/lon.mp3"),
    ] {
        let (_t, so, st) = dung_trang_thai(&[tai_khoan, "nhac-2"]).await;
        let loi = match goi_nhac(&st, json!({"prompt": "a"})).await {
            Err(e) => e,
            Ok(v) => {
                let s = so.lock().expect("khoá");
                panic!("ca {tai_khoan} phải lỗi tải, nhận {v:?}; luot={:?} tai_nhac={:?}", s.luot, s.tai_nhac)
            }
        };
        assert_eq!(loi.0, 502, "{tai_khoan}: {loi:?}");
        let s = so.lock().expect("khoá");
        assert_eq!(s.luot, vec![(tai_khoan.to_string(), "nhac")], "{tai_khoan}");
        assert_eq!(s.tai_nhac, vec![duong.to_string()], "{tai_khoan}");
    }

    // Gemini sửa kết quả giữa lượt: URL cũ bị thay thì không được tải, chỉ tải URL cuối.
    let (_t, so, st) = dung_trang_thai(&["doi-1"]).await;
    let (ma, kieu, than) = goi_nhac(&st, json!({"prompt": "a"})).await.expect("nhạc bản cuối");
    assert_eq!((ma, kieu.as_str(), than), (200, "audio/mpeg", mp3_gia()));
    let s = so.lock().expect("khoá");
    assert_eq!(s.luot, vec![("doi-1".to_string(), "nhac")]);
    assert_eq!(s.tai_nhac, vec!["/nhac/bai".to_string(), "/nhac/bai".to_string()], "không tải URL cũ bai.mp4");
}

/// Trường lá ở dạng thô (bytes ngắn như `[4]` không phải message con).
fn tho(m: &BanTinProto, cha: &[u32], k: u32) -> Option<GiaTriProto> {
    match lay_duong_dan_proto(m, cha)? {
        GiaTriProto::Message(x) => x.get(&k)?.first().cloned(),
        _ => None,
    }
}

async fn lay(app: &Router, duong: &str) -> (u16, Vec<u8>) {
    let yc = Request::get(duong)
        .header("host", "testserver")
        .header("authorization", format!("Bearer {KHOA_QT}"))
        .extension(axum::extract::ConnectInfo(std::net::SocketAddr::from(([127, 0, 0, 1], 1234))));
    let r: Response = app.clone().oneshot(yc.body(Body::empty()).expect("yêu cầu")).await.expect("gọi");
    let ma = r.status().as_u16();
    (ma, to_bytes(r.into_body(), 1 << 20).await.expect("thân").to_vec())
}

/// Gửi yêu cầu tạo video rồi hỏi tới khi xong; trả bản ghi cuối.
async fn tao_video(app: &Router, than: Value) -> Value {
    let (ma, v) = goi(app, "/v1/videos", than).await;
    assert_eq!(ma, 200, "{v}");
    let id = v["id"].as_str().expect("mã video").to_string();
    for _ in 0..80 {
        let (_, b) = lay(app, &format!("/v1/videos/{id}")).await;
        let v: Value = serde_json::from_slice(&b).expect("json");
        if v["status"] != "in_progress" {
            return v;
        }
        tokio::time::sleep(std::time::Duration::from_millis(250)).await;
    }
    panic!("video chưa xong");
}

#[tokio::test(flavor = "multi_thread")]
async fn tao_video_khung_doc_cho_dung_xong_va_bo_dia_chi_khong_phai_video() {
    let (_t, so, app) = dung(&["tk-1"]).await;
    let (_, b) = lay(&app, "/v1/models").await;
    assert!(String::from_utf8_lossy(&b).contains("gemini-web/video"));
    let v = tao_video(&app, json!({"model": "gemini-web/video", "prompt": "con mèo chạy", "aspect_ratio": "9:16"})).await;
    assert_eq!(v["status"], "completed", "{v}");
    let id = v["id"].as_str().expect("mã");
    assert_eq!(lay(&app, &format!("/v1/videos/{id}/content")).await, (200, MP4.to_vec()));
    let s = so.lock().expect("khoá");
    // Lần đầu 206 (đang dựng) thì chờ rồi hỏi lại; ảnh xem trước và địa chỉ ngoài Google bị bỏ.
    assert_eq!((s.tai_video, s.luot.clone()), (2, vec![("tk-1".to_string(), "video")]));
    let nc = &s.ngu_canh["tk-1"];
    assert_eq!(tho(nc, &[1, 1, 5], 3), Some(GiaTriProto::Bytes(vec![4])), "cờ công cụ video");
    assert_eq!(tho(nc, &[1, 8, 5, 1, 56], 1), Some(GiaTriProto::Bytes(vec![17])), "mã tính năng khung dọc");
    assert_eq!(tho(nc, &[1, 8, 5, 1, 1, 10, 7, 1], 4), Some(GiaTriProto::Varint(2)), "khung 9:16");
    assert_eq!(tho(nc, &[1, 8, 5, 1, 1, 10, 7], 11), Some(GiaTriProto::Varint(3)));
}

#[tokio::test(flavor = "multi_thread")]
async fn gemini_chi_tra_chu_thi_bao_khong_tao_duoc_video() {
    let (_t, so, app) = dung(&["chu-1"]).await;
    let v = tao_video(&app, json!({"model": "gemini-web/video", "prompt": "a"})).await;
    assert_eq!((&v["status"], &v["error"]["code"]), (&json!("failed"), &json!("video_not_available")), "{v}");
    let s = so.lock().expect("khoá");
    // Không xin khung thì mặc định ngang 16:9.
    assert_eq!(tho(&s.ngu_canh["chu-1"], &[1, 8, 5, 1, 1, 10, 7, 1], 4), Some(GiaTriProto::Varint(1)));
    assert_eq!(s.tai_video, 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn tai_khoan_khong_tao_duoc_video_thi_thu_tai_khoan_ke() {
    let (_t, so, app) = dung(&["chu-1", "tk-2"]).await;
    let v = tao_video(&app, json!({"model": "gemini-web/video", "prompt": "a"})).await;
    assert_eq!(v["status"], "completed", "{v}");
    let s = so.lock().expect("khoá");
    assert_eq!(s.luot, vec![("chu-1".to_string(), "video"), ("tk-2".to_string(), "video")]);
    drop(s);
    // Không đánh dấu tài khoản chỉ trả chữ: lượt sau vẫn thử nó trước.
    let v = tao_video(&app, json!({"model": "gemini-web/video", "prompt": "b"})).await;
    assert_eq!(v["status"], "completed", "{v}");
    assert_eq!(so.lock().expect("khoá").luot[2].0, "chu-1");
}

/// Gemini sửa đoạn đã viết: ảnh vẫn nối đúng sau bản chữ cuối, và câu báo «không vẽ», «không tạo video» cũng là bản cuối.
#[tokio::test(flavor = "multi_thread")]
async fn gemini_sua_chu_thi_duong_anh_va_video_dung_ban_cuoi() {
    let (_t, _so, app) = dung(&["sua-1"]).await;
    let nd = json!([{"type": "text", "text": "Xem"}, {"type": "image_url", "image_url": {"url": format!("data:image/png;base64,{PNG_B64}")}}]);
    let (ma, v) = goi(&app, "/v1/chat/completions", json!({"model": "gemini-web/auto", "messages": [{"role": "user", "content": nd}]})).await;
    let mong = format!("Ảnh của Mai!\n\n![Ảnh](data:image/png;base64,{PNG_B64})");
    assert_eq!((ma, &v["choices"][0]["message"]["content"]), (200, &json!(mong)), "{v}");
    let (ma, v) = goi(&app, "/v1/images/generations", ve("a")).await;
    assert!(ma == 502 && v["error"]["message"].as_str().is_some_and(|t| t.ends_with("Gemini không vẽ: Ảnh của Mai!")), "{v}");
    let v = tao_video(&app, json!({"model": "gemini-web/video", "prompt": "a"})).await;
    assert!(v["error"]["message"].as_str().is_some_and(|t| t.ends_with("Gemini không tạo video: Ảnh của Mai!")), "{v}");
}
