#![forbid(unsafe_code)]

mod chung_gemini;

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use axum::body::{Body, to_bytes};
use axum::extract::{Path as AxumPath, Query, State as AxumState};
use axum::http::{HeaderMap, Method, Request, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::Router;
use base64::{Engine as _, engine::general_purpose::STANDARD};
use serde_json::{Value, json};
use tower::ServiceExt;

use may_chu::cau_hinh::CauHinh;
use may_chu::crypto::{BoBamSha256, BoGiaiMaKhoa};
use may_chu::gemini_web::luong_moi::{BanTinProto, GiaTriProto, ma_hoa_proto};
use may_chu::{AppState, tao_router};

const KHOA_QT_GIA: &str = "khoa-quan-tri-gia-mvp-0001";
const KHOA_KHACH_MOD_A: &str = "w2a_0000000000000000000000000000000000000000001";
const KHOA_KHACH_GEMINI: &str = "w2a_0000000000000000000000000000000000000000002";

const BAM_MOD_A: &str = "1111111111111111111111111111111111111111111111111111111111111111";
const BAM_GEMINI: &str = "2222222222222222222222222222222222222222222222222222222222222222";

const BOTGUARD_KEY_GIA: &str = "khoa-botguard-gia-mvp-00001";

struct ThuMucTam {
    duong_dan: PathBuf,
}

impl ThuMucTam {
    fn tao(nhan: &str) -> Self {
        static DEM: AtomicU64 = AtomicU64::new(0);
        let id = DEM.fetch_add(1_u64, Ordering::Relaxed);
        let pid = std::process::id();
        let dir = std::env::temp_dir().join(format!("w2a-gemini-mvp-{nhan}-{pid}-{id}"));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("tạo thư mục tạm");
        Self { duong_dan: dir }
    }

    fn path(&self) -> &Path {
        &self.duong_dan
    }
}

impl Drop for ThuMucTam {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.duong_dan);
    }
}

struct BoBamStub;

impl BoBamSha256 for BoBamStub {
    fn bam_hex(&self, du_lieu: &[u8]) -> Result<String, String> {
        if du_lieu == KHOA_KHACH_MOD_A.as_bytes() {
            return Ok(BAM_MOD_A.to_string());
        }
        if du_lieu == KHOA_KHACH_GEMINI.as_bytes() {
            return Ok(BAM_GEMINI.to_string());
        }
        Ok("ffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff".to_string())
    }
}

#[cfg(target_os = "linux")]
#[test]
fn ghi_nhat_ky_khong_doc_lai_toan_tep_va_nhan_ra_tep_da_doi() {
    use may_chu::gemini_web::khoi_phuc::ghi_nhat_ky_gemini;

    fn so_byte_da_doc() -> u64 {
        let io = fs::read_to_string("/proc/thread-self/io").expect("đọc thống kê luồng");
        io.lines().find_map(|s| s.strip_prefix("rchar: "))
            .expect("số byte đã đọc").parse().expect("số nguyên")
    }

    let tmp = ThuMucTam::tao("nhat-ky-lon");
    let tm = tmp.path().join("nhat_ky");
    fs::create_dir_all(&tm).expect("tạo thư mục nhật ký");
    let chinh = tm.join("nhat_ky.jsonl");
    let xoay = tm.join("nhat_ky.1.jsonl");
    let dong = format!("{{\"tom_tat\":\"{}\"}}\n", "x".repeat(1024));
    let du_lieu = dong.repeat(2048);
    fs::write(&chinh, &du_lieu).expect("ghi nhật ký chính");
    fs::write(&xoay, &du_lieu).expect("ghi nhật ký xoay");
    let ghi = || ghi_nhat_ky_gemini(
        tmp.path(), &BoBamStub, "thong_tin", "sự kiện giả", serde_json::Map::new(),
    );
    ghi();
    let truoc = so_byte_da_doc();
    ghi();
    ghi();
    assert!(so_byte_da_doc() - truoc < 512 * 1024, "không đọc lại hai tệp lớn");
    let noi_dung = fs::read_to_string(&chinh).expect("đọc nhật ký chính");
    assert_eq!(noi_dung.lines().count(), 2051);

    let thay = tm.join("thay.jsonl");
    fs::write(&thay, format!("{{\"bam\":\"bam-gia\"}}\n{du_lieu}"))
        .expect("ghi tệp có băm ở đầu");
    fs::rename(&thay, &chinh).expect("thay nhật ký chính");
    let co = fs::metadata(&chinh).expect("thông tin tệp").len();
    ghi();
    assert_eq!(fs::metadata(&chinh).expect("thông tin tệp").len(), co);
    assert!(tm.join("gemini_web.jsonl").is_file());

    fs::write(&chinh, &du_lieu).expect("tạo lại nhật ký chính");
    fs::write(&xoay, b"{\"bam\":\"bam-xoay-gia\"}\n").expect("đổi nhật ký xoay");
    ghi();
    let noi_dung = fs::read_to_string(&chinh).expect("đọc nhật ký mới");
    let cuoi: Value = serde_json::from_str(noi_dung.lines().last().expect("dòng cuối"))
        .expect("bản ghi JSON");
    assert_eq!(cuoi["truoc"], "bam-xoay-gia");
    assert!(cuoi["bam"].is_string());
}

struct BoGiaiMaStub;

impl BoGiaiMaKhoa for BoGiaiMaStub {
    fn giai_ma(
        &self,
        _khoa: &[u8; 32],
        _nonce: &[u8; 12],
        _ban_ma_va_tag: &[u8],
        _aad: &[u8],
    ) -> Result<Vec<u8>, String> {
        Err("không dùng W2A1 trong test này".to_string())
    }
}

fn cau_hinh_tu_map(data_dir: &Path, them: &[(&str, &str)]) -> CauHinh {
    let mut map: HashMap<String, String> = HashMap::new();
    map.insert(
        "WEB2API_DATA".to_string(),
        data_dir.to_string_lossy().to_string(),
    );
    map.insert("WEB2API_ADMIN_KEY".to_string(), KHOA_QT_GIA.to_string());
    for &(k, v) in them {
        map.insert(k.to_string(), v.to_string());
    }
    CauHinh::tu_tra_cuu(|ten| map.get(ten).cloned())
}

fn app_voi_cau_hinh(ch: CauHinh) -> Router {
    let state = AppState::voi_crypto(ch, Arc::new(BoGiaiMaStub), Arc::new(BoBamStub))
        .expect("khởi tạo AppState");
    tao_router(state)
}

fn ghi_tep_cookie_0600(dir: &Path, ten: &str, noi_dung: &[u8]) -> PathBuf {
    let p = dir.join(ten);
    fs::write(&p, noi_dung).expect("ghi tệp cookie");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&p, fs::Permissions::from_mode(0o600)).expect("chmod 0600");
    }
    p
}

fn ghi_khoa_khach(dir: &Path, gia_tri: Value) {
    let raw = serde_json::to_vec_pretty(&gia_tri).expect("serialize");
    fs::write(dir.join("khoa_khach.json"), raw).expect("ghi khoa_khach.json");
}

async fn doc_json(resp: Response) -> (StatusCode, HeaderMap, Value) {
    let status = resp.status();
    let headers = resp.headers().clone();
    let bytes = to_bytes(resp.into_body(), 2 * 1024 * 1024)
        .await
        .expect("đọc thân phản hồi");
    let json: Value = serde_json::from_slice(&bytes).expect("phản hồi JSON hợp lệ");
    (status, headers, json)
}

fn phan_tich_sse(raw: &[u8]) -> Vec<Value> {
    let txt = std::str::from_utf8(raw).expect("SSE UTF-8");
    let mut kq = Vec::new();
    for khoi in txt.split("\n\n") {
        let s = khoi.trim();
        if s.is_empty() {
            continue;
        }
        let du_lieu = s.strip_prefix("data: ").expect("khối SSE phải bắt đầu bằng data: ");
        if du_lieu == "[DONE]" {
            kq.push(json!("[DONE]"));
        } else {
            kq.push(serde_json::from_str::<Value>(du_lieu).expect("khung SSE JSON hợp lệ"));
        }
    }
    kq
}

fn tao_khung_wrb(text: &str) -> String {
    let inner = json!([null, ["cid-1", "rid-1", "rcid-1"], null, null, [["cid-1", text]]]).to_string();
    json!(["wrb.fr", "hNvQH", inner, null, null, null, "generic"]).to_string()
}

fn tach_psid_tu_cookie_hdr(headers: &HeaderMap) -> String {
    let raw = headers
        .get("cookie")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    for phan in raw.split(';') {
        let s = phan.trim();
        if let Some(val) = s.strip_prefix("__Secure-1PSID=") {
            return val.trim().to_string();
        }
    }
    String::new()
}

fn trich_prompt_tu_form(body: &[u8]) -> String {
    let s = std::str::from_utf8(body).unwrap_or("");
    for (k, v) in reqwest::Url::parse(&format!("http://localhost/?{s}"))
        .ok()
        .into_iter()
        .flat_map(|u| {
            u.query_pairs()
                .map(|(a, b)| (a.into_owned(), b.into_owned()))
                .collect::<Vec<_>>()
        })
    {
        if k == "f.req"
            && let Ok(outer) = serde_json::from_str::<Value>(&v)
            && let Some(inner_str) = outer.get(1).and_then(Value::as_str)
            && let Ok(inner) = serde_json::from_str::<Value>(inner_str)
            && let Some(prompt) = inner
                .get(0)
                .and_then(|x| x.get(0))
                .and_then(Value::as_str)
        {
            return prompt.to_string();
        }
    }
    String::new()
}

#[derive(Clone, Default)]
struct MockGeminiState {
    che_do_theo_psid: HashMap<String, String>,
    prompts_da_nhan: Arc<Mutex<Vec<String>>>,
    phan_hoi_tuy_chon: Arc<Mutex<Vec<String>>>,
}

async fn chay_mock_gemini(state: MockGeminiState) -> (String, tokio::task::JoinHandle<()>) {
    let app = Router::new()
        .route(
            "/app",
            get(|AxumState(st): AxumState<MockGeminiState>, headers: HeaderMap| async move {
                let psid = tach_psid_tu_cookie_hdr(&headers);
                if st.che_do_theo_psid.get(&psid).map(String::as_str) == Some("init_401") {
                    return Response::builder()
                        .status(StatusCode::UNAUTHORIZED)
                        .body(Body::from("unauthorized"))
                        .expect("resp");
                }
                Response::builder()
                    .status(StatusCode::OK)
                    .body(Body::from(r##"<html>"SNlM0e":"snl-mock-001"</html>"##))
                    .expect("resp")
            }),
        )
        .route(
            "/_/BardChatUi/data/batchexecute",
            post(
                |AxumState(st): AxumState<MockGeminiState>, headers: HeaderMap, body: axum::body::Bytes| async move {
                    let psid = tach_psid_tu_cookie_hdr(&headers);
                    let prompt = trich_prompt_tu_form(&body);
                    // Model thật chép dấu riêng của lượt từ lời dặn, nên mock cũng vậy.
                    let dau = prompt.split_once("```command-").and_then(|(_, d)| d.get(..8)).map(str::to_owned);
                    st.prompts_da_nhan.lock().expect("lock").push(prompt);

                    let hv = st
                        .che_do_theo_psid
                        .get(&psid)
                        .map(String::as_str)
                        .unwrap_or("ok");
                    if hv == "401" {
                        return Response::builder()
                            .status(StatusCode::UNAUTHORIZED)
                            .body(Body::from("cookie expired"))
                            .expect("resp");
                    }
                    if hv == "403" {
                        return Response::builder()
                            .status(StatusCode::FORBIDDEN)
                            .body(Body::from("forbidden"))
                            .expect("resp");
                    }
                    if hv == "429" {
                        return Response::builder()
                            .status(StatusCode::TOO_MANY_REQUESTS)
                            .body(Body::from("rate limited"))
                            .expect("resp");
                    }
                    if hv == "stream_loi" {
                        // Đã ra một khúc chữ rồi Gemini báo lỗi giữa luồng: khung `wrb.fr` mang mã RPC ở phần tử thứ 6 (đúng khuôn
                        // `kiem_khung_wrb_loi_rpc`; 1037 = hết hạn mức). Một JSON lạ ngoài khuôn này bị bộ đọc bỏ qua, luồng kết thúc «stop».
                        let khung_loi = json!(["wrb.fr", "hNvQH", null, null, null, [1037]]);
                        let out = format!(")]}}'\n{}\n{}\n", tao_khung_wrb("Xin "), khung_loi);
                        return Response::builder().status(StatusCode::OK).body(Body::from(out)).expect("resp");
                    }
                    if hv == "stream" {
                        let out = format!(
                            ")]}}'\n{}\n{}\n{}\n",
                            tao_khung_wrb("Xin "),
                            tao_khung_wrb("Xin chao "),
                            tao_khung_wrb("Xin chao Gemini"),
                        );
                        return Response::builder()
                            .status(StatusCode::OK)
                            .body(Body::from(out))
                            .expect("resp");
                    }
                    // Gemini sửa đoạn đã viết: bản sau đổi chữ, hay ngắn hơn bản trước.
                    if let Some((truoc, sau)) = hv.strip_prefix("sua:").and_then(|c| c.split_once('|')) {
                        let out = format!(")]}}'\n{}\n{}\n", tao_khung_wrb(truoc), tao_khung_wrb(sau));
                        return Response::builder().status(StatusCode::OK).body(Body::from(out)).expect("resp");
                    }
                    let custom = {
                        let mut q = st.phan_hoi_tuy_chon.lock().expect("lock");
                        if q.is_empty() {
                            None
                        } else {
                            Some(q.remove(0_usize))
                        }
                    };
                    let text = custom.unwrap_or_else(|| format!("tra-loi-cua-{psid}"));
                    let text = dau.map_or_else(|| text.clone(), |d| text.replace("```command\n", &format!("```command-{d}\n")));
                    let out = format!(")]}}'\n{}\n", tao_khung_wrb(&text));
                    Response::builder()
                        .status(StatusCode::OK)
                        .body(Body::from(out))
                        .expect("resp")
                },
            ),
        )
        .with_state(state);

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind mock");
    let addr = listener.local_addr().expect("addr");
    let handle = tokio::spawn(async move {
        let _ = axum::serve(listener, chung_gemini::co_model(app)).await;
    });
    (format!("http://127.0.0.1:{}", addr.port()), handle)
}

#[tokio::test]
async fn test_models_va_chat_khong_stream_va_stream_delta() {
    let tmp = ThuMucTam::tao("mvp_chat_stream");
    let mut che_do = HashMap::new();
    che_do.insert("psid-stream-001".to_string(), "stream".to_string());
    let (base_url, mock_srv) = chay_mock_gemini(MockGeminiState {
        che_do_theo_psid: che_do,
        ..Default::default()
    })
    .await;

    let cookie_path = ghi_tep_cookie_0600(
        tmp.path(),
        "cookies.json",
        serde_json::to_vec(&json!(["__Secure-1PSID=psid-stream-001; __Secure-1PSIDTS=ts-1"]))
            .expect("json")
            .as_slice(),
    );

    let cookie_str = cookie_path.to_string_lossy().to_string();
    let app = app_voi_cau_hinh(cau_hinh_tu_map(
        tmp.path(),
        &[
            ("W2A_GEMINI_COOKIES_FILE", &cookie_str),
            ("W2A_GEMINI_BASE_URL", &base_url),
            ("WEB2API_TEST_CHO_PHEP_LOOPBACK", "1"),
        ],
    ));

    // 1. /v1/models liệt kê các model gemini-web thật
    let mut body_m = Value::Null;
    for _ in 0..50 {
        let req_models = Request::builder()
            .method(Method::GET)
            .uri("/v1/models")
            .header("Authorization", format!("Bearer {KHOA_QT_GIA}"))
            .body(Body::empty())
            .expect("req");
        let (st_m, _, b) = doc_json(app.clone().oneshot(req_models).await.expect("resp")).await;
        assert_eq!(st_m, StatusCode::OK);
        body_m = b;
        if body_m["data"].as_array().is_some_and(|d| !d.is_empty()) {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    let ids: Vec<&str> = body_m["data"]
        .as_array()
        .expect("data array")
        .iter()
        .filter_map(|v| v["id"].as_str())
        .collect();
    assert!(ids.contains(&"gemini-web/gemini-3-flash"));
    assert!(ids.contains(&"gemini-web/gemini-3-pro"));

    // Ảnh không được bỏ im: model sẽ trả lời như đã xem.
    let anh = json!({"model": "gemini-web/gemini-3.5-flash", "messages": [{"role": "user", "content": [
        {"type": "text", "text": "tả ảnh"}, {"type": "image_url", "image_url": {"url": "data:image/png;base64,AA"}}]}]});
    let req_anh = Request::builder()
        .method(Method::POST)
        .uri("/v1/chat/completions")
        .header("Authorization", format!("Bearer {KHOA_QT_GIA}"))
        .header("Content-Type", "application/json")
        .body(Body::from(anh.to_string()))
        .expect("req");
    let (st_a, _, body_a) = doc_json(app.clone().oneshot(req_anh).await.expect("resp")).await;
    assert_eq!((st_a, body_a["error"]["code"].as_str()), (StatusCode::BAD_REQUEST, Some("unsupported_content")), "{body_a}");

    // 2. Non-stream chat
    let req_chat = Request::builder()
        .method(Method::POST)
        .uri("/v1/chat/completions")
        .header("Authorization", format!("Bearer {KHOA_QT_GIA}"))
        .header("Content-Type", "application/json")
        .body(Body::from(
            json!({
                "model": "gemini-web/gemini-3.5-flash",
                "messages": [{"role": "user", "content": "Chào"}]
            })
            .to_string(),
        ))
        .expect("req");
    let (st_c, _, body_c) = doc_json(app.clone().oneshot(req_chat).await.expect("resp")).await;
    assert_eq!(st_c, StatusCode::OK);
    assert_eq!(body_c["model"], json!("gemini-web/gemini-3-flash"));
    assert_eq!(body_c["choices"][0]["message"]["content"], json!("Xin chao Gemini"));
    assert_eq!(body_c["choices"][0]["finish_reason"], json!("stop"));

    // 3. Stream SSE chat
    let req_sse = Request::builder()
        .method(Method::POST)
        .uri("/v1/chat/completions")
        .header("Authorization", format!("Bearer {KHOA_QT_GIA}"))
        .header("Content-Type", "application/json")
        .body(Body::from(
            json!({
                "model": "gemini-web/gemini-3-flash",
                "stream": true,
                "messages": [{"role": "user", "content": "Chào stream"}]
            })
            .to_string(),
        ))
        .expect("req");
    let resp_sse = app.oneshot(req_sse).await.expect("resp");
    assert_eq!(resp_sse.status(), StatusCode::OK);
    let ct = resp_sse
        .headers()
        .get("content-type")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    assert!(ct.starts_with("text/event-stream"));
    let sse_bytes = to_bytes(resp_sse.into_body(), 1024 * 1024)
        .await
        .expect("đọc SSE");
    let su_kien = phan_tich_sse(&sse_bytes);
    assert_eq!(su_kien.last(), Some(&json!("[DONE]")));
    assert_eq!(su_kien[0]["choices"][0]["delta"], json!({"role": "assistant"}));
    let mut gop_delta = String::new();
    for ev in &su_kien {
        if let Some(c) = ev["choices"][0]["delta"]["content"].as_str() {
            gop_delta.push_str(c);
        }
    }
    assert_eq!(gop_delta, "Xin chao Gemini");
    assert_eq!(
        su_kien[su_kien.len() - 2]["choices"][0]["finish_reason"],
        json!("stop")
    );

    mock_srv.abort();
}

/// Lỗi giữa luồng sau khi đã ra chữ: gửi sự kiện lỗi rồi đóng, KHÔNG gửi `[DONE]` (như chuyen_tiep_openai::luong_sse) — khách phân
/// biệt được câu trả lời dở với câu trả lời đủ.
#[tokio::test]
async fn loi_giua_luong_khong_gui_done() {
    let tmp = ThuMucTam::tao("mvp_loi_giua_luong");
    let (base_url, mock_srv) = chay_mock_gemini(MockGeminiState {
        che_do_theo_psid: HashMap::from([("psid-loi-001".to_string(), "stream_loi".to_string())]),
        ..Default::default()
    })
    .await;
    let cookie = serde_json::to_vec(&json!(["__Secure-1PSID=psid-loi-001; __Secure-1PSIDTS=ts-1"])).expect("json");
    let cookie_str = ghi_tep_cookie_0600(tmp.path(), "cookies.json", &cookie).to_string_lossy().to_string();
    let app = app_voi_cau_hinh(cau_hinh_tu_map(
        tmp.path(),
        &[("W2A_GEMINI_COOKIES_FILE", &cookie_str), ("W2A_GEMINI_BASE_URL", &base_url), ("WEB2API_TEST_CHO_PHEP_LOOPBACK", "1")],
    ));
    for _ in 0..50 {
        let req = Request::builder().uri("/v1/models").header("Authorization", format!("Bearer {KHOA_QT_GIA}")).body(Body::empty()).expect("req");
        let (_, _, b) = doc_json(app.clone().oneshot(req).await.expect("resp")).await;
        if b["data"].as_array().is_some_and(|d| !d.is_empty()) {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    let req = Request::builder()
        .method(Method::POST)
        .uri("/v1/chat/completions")
        .header("Authorization", format!("Bearer {KHOA_QT_GIA}"))
        .header("Content-Type", "application/json")
        .body(Body::from(json!({"model": "gemini-web/gemini-3-flash", "stream": true, "messages": [{"role": "user", "content": "x"}]}).to_string()))
        .expect("req");
    let resp = app.oneshot(req).await.expect("resp");
    let su_kien = phan_tich_sse(&to_bytes(resp.into_body(), 1024 * 1024).await.expect("đọc SSE"));
    assert!(su_kien.iter().any(|e| e["choices"][0]["delta"]["content"] == json!("Xin ")), "{su_kien:?}");
    assert!(su_kien.last().is_some_and(|e| e.get("error").is_some()), "sự kiện cuối phải là lỗi: {su_kien:?}");
    assert!(!su_kien.contains(&json!("[DONE]")), "lỗi giữa luồng không được kèm [DONE]: {su_kien:?}");
    mock_srv.abort();
}

#[tokio::test]
async fn test_tool_calls_khu_hoi_va_stream_loc_the() {
    let tmp = ThuMucTam::tao("mvp_tools");
    let prompts = Arc::new(Mutex::new(Vec::new()));
    let replies = Arc::new(Mutex::new(vec![
        "```command\n{\"name\": \"get_weather\", \"arguments\": {\"location\": \"Hanoi\"}}\n```".to_string(),
        "Nhiệt độ ở Hà Nội là 28 độ C.".to_string(),
        "Tôi kiểm tra ngay:\n```command\n{\"name\": \"get_weather\", \"arguments\": {\"location\": \"Da Nang\"}}\n```".to_string(),
    ]));

    let (base_url, mock_srv) = chay_mock_gemini(MockGeminiState {
        che_do_theo_psid: HashMap::new(),
        prompts_da_nhan: Arc::clone(&prompts),
        phan_hoi_tuy_chon: replies,
        ..Default::default()
    })
    .await;

    let cookie_path = ghi_tep_cookie_0600(
        tmp.path(),
        "cookies.txt",
        b"__Secure-1PSID=psid-tools-001; __Secure-1PSIDTS=ts-1\n",
    );
    let cookie_str = cookie_path.to_string_lossy().to_string();
    let app = app_voi_cau_hinh(cau_hinh_tu_map(
        tmp.path(),
        &[
            ("W2A_GEMINI_COOKIES_FILE", &cookie_str),
            ("W2A_GEMINI_BASE_URL", &base_url),
            ("WEB2API_TEST_CHO_PHEP_LOOPBACK", "1"),
        ],
    ));

    let tools = json!([{
        "type": "function",
        "function": {
            "name": "get_weather",
            "description": "Lấy thời tiết",
            "parameters": {
                "type": "object",
                "required": ["location"],
                "properties": {
                    "location": {"type": "string"}
                }
            }
        }
    }]);

    // Lượt 1: model trả khối lệnh -> OpenAI trả tool_calls + finish_reason = "tool_calls"
    let req_1 = Request::builder()
        .method(Method::POST)
        .uri("/v1/chat/completions")
        .header("Authorization", format!("Bearer {KHOA_QT_GIA}"))
        .header("Content-Type", "application/json")
        .body(Body::from(
            json!({
                "model": "gemini-web/gemini-3-flash",
                "tools": tools,
                "tool_choice": "required",
                "messages": [{"role": "user", "content": "Thời tiết Hà Nội?"}]
            })
            .to_string(),
        ))
        .expect("req");
    let (st_1, _, body_1) = doc_json(app.clone().oneshot(req_1).await.expect("resp")).await;
    assert_eq!(st_1, StatusCode::OK);
    assert_eq!(body_1["choices"][0]["finish_reason"], json!("tool_calls"));
    let call_1 = &body_1["choices"][0]["message"]["tool_calls"][0];
    let call_id = call_1["id"].as_str().expect("call_id");
    assert!(call_id.starts_with("call_"));
    assert_eq!(call_id.len(), 29_usize);
    assert_eq!(call_1["function"]["name"], json!("get_weather"));
    let args_1: Value = serde_json::from_str(
        call_1["function"]["arguments"]
            .as_str()
            .expect("arguments"),
    )
    .expect("json args");
    assert_eq!(args_1["location"], json!("Hanoi"));

    // Lượt 2: gửi kết quả role=tool -> prompt phải có kết quả lệnh -> câu trả lời cuối
    let req_2 = Request::builder()
        .method(Method::POST)
        .uri("/v1/chat/completions")
        .header("Authorization", format!("Bearer {KHOA_QT_GIA}"))
        .header("Content-Type", "application/json")
        .body(Body::from(
            json!({
                "model": "gemini-web/gemini-3-flash",
                "tools": tools,
                "messages": [
                    {"role": "user", "content": "Thời tiết Hà Nội?"},
                    {
                        "role": "assistant",
                        "content": null,
                        "tool_calls": [call_1]
                    },
                    {
                        "role": "tool",
                        "name": "get_weather",
                        "tool_call_id": call_id,
                        "content": "{\"temp\": 28}"
                    }
                ]
            })
            .to_string(),
        ))
        .expect("req");
    let (st_2, _, body_2) = doc_json(app.clone().oneshot(req_2).await.expect("resp")).await;
    assert_eq!(st_2, StatusCode::OK);
    assert_eq!(body_2["choices"][0]["finish_reason"], json!("stop"));
    assert_eq!(
        body_2["choices"][0]["message"]["content"],
        json!("Nhiệt độ ở Hà Nội là 28 độ C.")
    );

    // Lượt 3: stream SSE với tools -> không rò khối lệnh ra content delta
    let req_3 = Request::builder()
        .method(Method::POST)
        .uri("/v1/chat/completions")
        .header("Authorization", format!("Bearer {KHOA_QT_GIA}"))
        .header("Content-Type", "application/json")
        .body(Body::from(
            json!({
                "model": "gemini-web/gemini-3-flash",
                "stream": true,
                "tools": tools,
                "messages": [{"role": "user", "content": "Thời tiết Đà Nẵng?"}]
            })
            .to_string(),
        ))
        .expect("req");
    let resp_3 = app.oneshot(req_3).await.expect("resp");
    assert_eq!(resp_3.status(), StatusCode::OK);
    let sse_raw = to_bytes(resp_3.into_body(), 1024 * 1024)
        .await
        .expect("sse");
    let sse_text = std::str::from_utf8(&sse_raw).expect("utf8");
    assert!(!sse_text.contains("```command"));
    let sk = phan_tich_sse(&sse_raw);
    assert_eq!(sk.last(), Some(&json!("[DONE]")));
    assert_eq!(sk[sk.len() - 2]["choices"][0]["finish_reason"], json!("tool_calls"));
    assert!(sk.iter().any(|ev| {
        ev["choices"][0]["delta"]["tool_calls"][0]["function"]["name"] == json!("get_weather")
    }));

    let da_nhan = prompts.lock().expect("lock");
    assert!(da_nhan[0].contains("- get_weather: Lấy thời tiết"));
    assert!(da_nhan[1].contains("Command result (get_weather):\n{\"temp\": 28}"));

    mock_srv.abort();
}

/// Tài khoản bị tạm dừng trong lúc BotGuard đang chuẩn bị bằng chứng: câu hỏi không được gửi sang Google; bật lại thì gửi bình thường.
#[tokio::test]
async fn test_tam_dung_khi_dang_chuan_bi_thi_khong_gui_cau_hoi() {
    use std::collections::BTreeSet;
    type Viec = Arc<Mutex<Option<Box<dyn FnOnce() + Send>>>>;
    async fn chay(app: Router) -> String {
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("mở cổng");
        let url = format!("http://{}", l.local_addr().expect("địa chỉ"));
        tokio::spawn(async move { axum::serve(l, app).await });
        url
    }

    let tmp = ThuMucTam::tao("mvp_tam_dung_sat_luc_gui");
    let email = "gemini-gia@example.invalid";
    let khi_chuan_bi: Viec = Arc::default();
    let viec = Arc::clone(&khi_chuan_bi);
    let bg_url = chay(Router::new().route(
        "/phien/{account_id}/snapshot",
        post(move || {
            if let Some(f) = viec.lock().expect("khoá").take() {
                f();
            }
            async { axum::Json(json!({"response": "!bg_sig_test", "salt": "salt_test"})) }
        }),
    ))
    .await;
    let da_gui = Arc::new(AtomicUsize::new(0));
    let dem = Arc::clone(&da_gui);
    let khi_mo_luong: Viec = Arc::default();
    let mo_luong = Arc::clone(&khi_mo_luong);
    let khung_hoi = Arc::new(AtomicUsize::new(0));
    let dem_hoi = Arc::clone(&khung_hoi);
    let ps_app = Router::new()
        .route("/app", get(|| async {
            r##"<script>WIZ_global_data={"SNlM0e":"snl-moi-1","cfb2h":"bl-1","FdrFJe":"123","TuX5cc":"vi","PI9WOb":"srv-1","d2zJAe":"api-1","W3Yyqf":"123456789012345678901"};</script>"##
        }))
        .route(
            "/v1/processSession",
            post(move |Query(params): Query<HashMap<String, String>>, than: String| {
                // Khung thứ hai (`ofs=1`) là khung mang câu hỏi.
                if than.split('&').any(|p| p == "ofs=1") {
                    dem_hoi.fetch_add(1_usize, Ordering::Relaxed);
                }
                let mo_kenh = params.contains_key("$httpHeaders");
                if !mo_kenh {
                    dem.fetch_add(1_usize, Ordering::Relaxed);
                }
                async move {
                    if mo_kenh {
                        let bind = r##"[[0,["c","sid-moi-1"]]]"##;
                        return ([("x-http-session-id", "gsess-moi-1")], format!("{}\n{bind}", bind.len())).into_response();
                    }
                    "ok".into_response()
                }
            })
            .get(move || async move {
                if let Some(f) = mo_luong.lock().expect("khoá").take() {
                    f();
                }
                let k = json!([[1_i64, [tao_su_kien_protobuf_b64("Đã trả lời", true)]]]).to_string();
                format!("{}\n{k}\n", k.len())
            }),
        );
    let ps_url = chay(chung_gemini::co_model(ps_app)).await;

    fs::create_dir_all(tmp.path().join("bi_mat")).expect("tạo thư mục bí mật");
    let phien = json!({"cookie_dang_nhap_tu_dong": {email: "__Secure-1PSID=psid-tam-dung-gia; __Secure-1PSIDTS=ts-gia; SAPISID=sapi-gia-001"}});
    ghi_tep_cookie_0600(&tmp.path().join("bi_mat"), "gemini-web.json", phien.to_string().as_bytes());
    let ch = cau_hinh_tu_map(
        tmp.path(),
        &[
            ("W2A_GEMINI_DUONG_TRUYEN", "moi"),
            ("W2A_GEMINI_BASE_URL", &ps_url),
            ("W2A_GEMINI_BOTGUARD_URL", &bg_url),
            ("W2A_GEMINI_BOTGUARD_KEY", BOTGUARD_KEY_GIA),
            ("WEB2API_TEST_CHO_PHEP_LOOPBACK", "1"),
        ],
    );
    let state = AppState::voi_crypto(ch, Arc::new(BoGiaiMaStub), Arc::new(BoBamStub)).expect("khởi tạo AppState");
    let gemini = state.nha_cung_cap.tat_ca().into_iter().find(|n| n.id() == "gemini-web").expect("đã đăng ký Gemini");
    let app = tao_router(state);
    let hoi = || {
        Request::builder()
            .method(Method::POST)
            .uri("/v1/chat/completions")
            .header("Authorization", format!("Bearer {KHOA_QT_GIA}"))
            .header("Content-Type", "application/json")
            .body(Body::from(json!({"model": "gemini-web/gemini-3-flash", "messages": [{"role": "user", "content": "Câu hỏi giả"}]}).to_string()))
            .expect("tạo yêu cầu")
    };

    let g = Arc::clone(&gemini);
    *khi_chuan_bi.lock().expect("khoá") = Some(Box::new(move || g.dat_tam_dung(&BTreeSet::from([email.to_string()]))));
    let (ma, _, than) = doc_json(app.clone().oneshot(hoi()).await.expect("phản hồi")).await;
    assert!(khi_chuan_bi.lock().expect("khoá").is_none(), "phải đi qua bước chuẩn bị: {than}");
    assert_eq!((ma, da_gui.load(Ordering::Relaxed)), (StatusCode::SERVICE_UNAVAILABLE, 0), "{than}");

    // Dừng muộn hơn nữa, lúc đang mở luồng nhận: câu hỏi vẫn chưa được rời máy.
    gemini.dat_tam_dung(&BTreeSet::new());
    let g = Arc::clone(&gemini);
    *khi_mo_luong.lock().expect("khoá") = Some(Box::new(move || g.dat_tam_dung(&BTreeSet::from([email.to_string()]))));
    let (ma, _, than) = doc_json(app.clone().oneshot(hoi()).await.expect("phản hồi")).await;
    assert!(khi_mo_luong.lock().expect("khoá").is_none(), "phải đi qua bước mở luồng: {than}");
    assert_eq!((ma, khung_hoi.load(Ordering::Relaxed)), (StatusCode::SERVICE_UNAVAILABLE, 0), "{than}");

    gemini.dat_tam_dung(&BTreeSet::new());
    let (ma, _, than) = doc_json(app.oneshot(hoi()).await.expect("phản hồi")).await;
    assert_eq!((ma, &than["choices"][0]["message"]["content"]), (StatusCode::OK, &json!("Đã trả lời")), "{than}");
    assert_eq!(khung_hoi.load(Ordering::Relaxed), 1);
}

#[tokio::test]
async fn test_xoay_tai_khoan_va_tat_ca_401_khong_lo_cookie() {
    let tmp = ThuMucTam::tao("mvp_rotate");
    let mut che_do = HashMap::new();
    che_do.insert("psid-bi-mat-hong-1".to_string(), "401".to_string());
    let (base_url, mock_srv) = chay_mock_gemini(MockGeminiState {
        che_do_theo_psid: che_do,
        ..Default::default()
    })
    .await;

    let cookie_path = ghi_tep_cookie_0600(
        tmp.path(),
        "cookies.json",
        serde_json::to_vec(&json!({
            "cookies": [
                "__Secure-1PSID=psid-bi-mat-hong-1; __Secure-1PSIDTS=ts-bi-mat-1",
                "__Secure-1PSID=psid-tot-2; __Secure-1PSIDTS=ts-tot-2"
            ]
        }))
        .expect("json")
        .as_slice(),
    );
    let cookie_str = cookie_path.to_string_lossy().to_string();
    let app = app_voi_cau_hinh(cau_hinh_tu_map(
        tmp.path(),
        &[
            ("W2A_GEMINI_COOKIES_FILE", &cookie_str),
            ("W2A_GEMINI_BASE_URL", &base_url),
            ("WEB2API_TEST_CHO_PHEP_LOOPBACK", "1"),
        ],
    ));

    // Lượt đầu có thể vào tài khoản 1 (401) -> tự xoay sang tài khoản 2 (200)
    let req_ok = Request::builder()
        .method(Method::POST)
        .uri("/v1/chat/completions")
        .header("Authorization", format!("Bearer {KHOA_QT_GIA}"))
        .header("Content-Type", "application/json")
        .body(Body::from(
            json!({
                "model": "gemini-web/gemini-3-flash",
                "messages": [{"role": "user", "content": "Thử xoay"}]
            })
            .to_string(),
        ))
        .expect("req");
    let (st_ok, _, body_ok) = doc_json(app.oneshot(req_ok).await.expect("resp")).await;
    assert_eq!(st_ok, StatusCode::OK);
    assert_eq!(
        body_ok["choices"][0]["message"]["content"],
        json!("tra-loi-cua-psid-tot-2")
    );
    mock_srv.abort();

    // Trường hợp tất cả tài khoản đều 401 -> trả 401 cookie_rejected và không lộ cookie
    let mut che_do_401 = HashMap::new();
    che_do_401.insert("psid-bi-mat-hong-1".to_string(), "401".to_string());
    che_do_401.insert("psid-tot-2".to_string(), "init_401".to_string());
    let (base_url_2, mock_srv_2) = chay_mock_gemini(MockGeminiState {
        che_do_theo_psid: che_do_401,
        ..Default::default()
    })
    .await;

    let app_401 = app_voi_cau_hinh(cau_hinh_tu_map(
        tmp.path(),
        &[
            ("W2A_GEMINI_COOKIES_FILE", &cookie_str),
            ("W2A_GEMINI_BASE_URL", &base_url_2),
            ("WEB2API_TEST_CHO_PHEP_LOOPBACK", "1"),
        ],
    ));
    let req_401 = Request::builder()
        .method(Method::POST)
        .uri("/v1/chat/completions")
        .header("Authorization", format!("Bearer {KHOA_QT_GIA}"))
        .header("Content-Type", "application/json")
        .body(Body::from(
            json!({
                "model": "gemini-web/gemini-3-flash",
                "messages": [{"role": "user", "content": "Thử hết"}]
            })
            .to_string(),
        ))
        .expect("req");
    let (st_401, _, body_401) = doc_json(app_401.oneshot(req_401).await.expect("resp")).await;
    mock_srv_2.abort();

    assert_eq!(st_401, StatusCode::UNAUTHORIZED);
    assert_eq!(body_401["error"]["code"], json!("cookie_rejected"));
    let body_txt = body_401.to_string();
    assert!(!body_txt.contains("psid-bi-mat-hong-1"));
    assert!(!body_txt.contains("ts-bi-mat-1"));
}

#[tokio::test]
async fn test_cookie_hong_quyen_sai_tra_503_va_thieu_psid_tra_401() {
    let tmp = ThuMucTam::tao("mvp_cookie_errors");

    // 1. Tệp JSON hỏng -> 503 cookie_store_unreadable
    let bad_json = ghi_tep_cookie_0600(tmp.path(), "bad.json", b"{khong phai json");
    let bad_str = bad_json.to_string_lossy().to_string();
    let app_bad = app_voi_cau_hinh(cau_hinh_tu_map(
        tmp.path(),
        &[("W2A_GEMINI_COOKIES_FILE", &bad_str)],
    ));
    let req_bad = Request::builder()
        .method(Method::POST)
        .uri("/v1/chat/completions")
        .header("Authorization", format!("Bearer {KHOA_QT_GIA}"))
        .header("Content-Type", "application/json")
        .body(Body::from(
            json!({"model": "gemini-web/gemini-3-flash", "messages": [{"role": "user", "content": "hi"}]})
                .to_string(),
        ))
        .expect("req");
    let (st_bad, _, body_bad) = doc_json(app_bad.oneshot(req_bad).await.expect("resp")).await;
    assert_eq!(st_bad, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(body_bad["error"]["code"], json!("cookie_store_unreadable"));

    // 2. Quyền tệp quá rộng (0644 trên Unix) -> 503 cookie_store_unreadable
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let open_file = tmp.path().join("open.json");
        fs::write(&open_file, b"[\"__Secure-1PSID=psid-1\"]").expect("ghi");
        fs::set_permissions(&open_file, fs::Permissions::from_mode(0o644)).expect("chmod");
        let open_str = open_file.to_string_lossy().to_string();
        let app_open = app_voi_cau_hinh(cau_hinh_tu_map(
            tmp.path(),
            &[("W2A_GEMINI_COOKIES_FILE", &open_str)],
        ));
        let req_open = Request::builder()
            .method(Method::POST)
            .uri("/v1/chat/completions")
            .header("Authorization", format!("Bearer {KHOA_QT_GIA}"))
            .header("Content-Type", "application/json")
            .body(Body::from(
                json!({"model": "gemini-web/gemini-3-flash", "messages": [{"role": "user", "content": "hi"}]})
                    .to_string(),
            ))
            .expect("req");
        let (st_open, _, body_open) = doc_json(app_open.oneshot(req_open).await.expect("resp")).await;
        assert_eq!(st_open, StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(body_open["error"]["code"], json!("cookie_store_unreadable"));
    }

    // 3. Tệp hợp lệ nhưng thiếu __Secure-1PSID -> 401 can_dang_nhap
    let no_psid = ghi_tep_cookie_0600(
        tmp.path(),
        "no_psid.json",
        br#"["foo=bar; __Secure-1PSIDTS=only_ts"]"#,
    );
    let no_psid_str = no_psid.to_string_lossy().to_string();
    let app_no_psid = app_voi_cau_hinh(cau_hinh_tu_map(
        tmp.path(),
        &[("W2A_GEMINI_COOKIES_FILE", &no_psid_str)],
    ));
    let req_np = Request::builder()
        .method(Method::POST)
        .uri("/v1/chat/completions")
        .header("Authorization", format!("Bearer {KHOA_QT_GIA}"))
        .header("Content-Type", "application/json")
        .body(Body::from(
            json!({"model": "gemini-web/gemini-3-flash", "messages": [{"role": "user", "content": "hi"}]})
                .to_string(),
        ))
        .expect("req");
    let (st_np, _, body_np) = doc_json(app_no_psid.oneshot(req_np).await.expect("resp")).await;
    assert_eq!(st_np, StatusCode::UNAUTHORIZED);
    assert_eq!(body_np["error"]["code"], json!("can_dang_nhap"));
}

#[tokio::test]
async fn test_bao_mat_leo_thang_quyen_va_idor_gemini_web() {
    let tmp = ThuMucTam::tao("mvp_auth_idor");
    let (base_url, mock_srv) = chay_mock_gemini(MockGeminiState::default()).await;
    let cookie_path = ghi_tep_cookie_0600(
        tmp.path(),
        "cookies.json",
        br#"["__Secure-1PSID=psid-idor-1; __Secure-1PSIDTS=ts-idor-1"]"#,
    );
    ghi_khoa_khach(
        tmp.path(),
        json!({
            "khoa": [
                {
                    "id": "kk_mod_a",
                    "nhan": "Chỉ mod-a",
                    "bat": true,
                    "pham_vi": ["chat@mod-a"],
                    "bam": BAM_MOD_A
                },
                {
                    "id": "kk_gemini",
                    "nhan": "Được dùng gemini-web",
                    "bat": true,
                    "pham_vi": ["chat@gemini-web"],
                    "bam": BAM_GEMINI
                }
            ]
        }),
    );

    let cookie_str = cookie_path.to_string_lossy().to_string();
    let app = app_voi_cau_hinh(cau_hinh_tu_map(
        tmp.path(),
        &[
            ("W2A_GEMINI_COOKIES_FILE", &cookie_str),
            ("W2A_GEMINI_BASE_URL", &base_url),
            ("WEB2API_TEST_CHO_PHEP_LOOPBACK", "1"),
        ],
    ));

    // 1. Không khoá -> 401
    let req_no_key = Request::builder()
        .method(Method::POST)
        .uri("/v1/chat/completions")
        .header("Content-Type", "application/json")
        .body(Body::from(
            json!({"model": "gemini-web/gemini-3-flash", "messages": [{"role": "user", "content": "hi"}]})
                .to_string(),
        ))
        .expect("req");
    let (st_401, _, _) = doc_json(app.clone().oneshot(req_no_key).await.expect("resp")).await;
    assert_eq!(st_401, StatusCode::UNAUTHORIZED);

    // 2. Sai khoá -> 401
    let req_bad_key = Request::builder()
        .method(Method::GET)
        .uri("/v1/models")
        .header("Authorization", "Bearer sai-khoa-0001")
        .body(Body::empty())
        .expect("req");
    let (st_bad, _, _) = doc_json(app.clone().oneshot(req_bad_key).await.expect("resp")).await;
    assert_eq!(st_bad, StatusCode::UNAUTHORIZED);

    // 3. Khoá khách gọi đường quản trị -> 403
    let req_qt = Request::builder()
        .method(Method::GET)
        .uri("/api/modules")
        .header("Authorization", format!("Bearer {KHOA_KHACH_GEMINI}"))
        .body(Body::empty())
        .expect("req");
    let (st_qt, _, _) = doc_json(app.clone().oneshot(req_qt).await.expect("resp")).await;
    assert_eq!(st_qt, StatusCode::FORBIDDEN);

    // 4. IDOR: khoá phạm vi chat@mod-a không thấy gemini-web và gọi sang gemini-web -> 403
    let req_idor_models = Request::builder()
        .method(Method::GET)
        .uri("/v1/models")
        .header("Authorization", format!("Bearer {KHOA_KHACH_MOD_A}"))
        .body(Body::empty())
        .expect("req");
    let (st_im, _, body_im) = doc_json(app.clone().oneshot(req_idor_models).await.expect("resp")).await;
    assert_eq!(st_im, StatusCode::OK);
    assert_eq!(body_im["data"], json!([]));

    let req_idor_chat = Request::builder()
        .method(Method::POST)
        .uri("/v1/chat/completions")
        .header("Authorization", format!("Bearer {KHOA_KHACH_MOD_A}"))
        .header("Content-Type", "application/json")
        .body(Body::from(
            json!({"model": "gemini-web/gemini-3-flash", "messages": [{"role": "user", "content": "hi"}]})
                .to_string(),
        ))
        .expect("req");
    let (st_ic, _, body_ic) = doc_json(app.clone().oneshot(req_idor_chat).await.expect("resp")).await;
    assert_eq!(st_ic, StatusCode::FORBIDDEN);
    assert_eq!(body_ic["error"]["code"], json!("insufficient_scope"));

    // 5. Khoá khách đúng phạm vi chat@gemini-web -> 200
    let req_ok = Request::builder()
        .method(Method::POST)
        .uri("/v1/chat/completions")
        .header("Authorization", format!("Bearer {KHOA_KHACH_GEMINI}"))
        .header("Content-Type", "application/json")
        .body(Body::from(
            json!({"model": "gemini-web/gemini-3-flash", "messages": [{"role": "user", "content": "hi"}]})
                .to_string(),
        ))
        .expect("req");
    let (st_ok, _, body_ok) = doc_json(app.oneshot(req_ok).await.expect("resp")).await;
    assert_eq!(st_ok, StatusCode::OK);
    assert_eq!(
        body_ok["choices"][0]["message"]["content"],
        json!("tra-loi-cua-psid-idor-1")
    );

    mock_srv.abort();
}

fn tao_su_kien_protobuf_b64(text: &str, done: bool) -> String {
    let mut uv = BanTinProto::new();
    uv.insert(1_u32, vec![GiaTriProto::Bytes(b"rcid-1".to_vec())]);
    let mut t_msg = BanTinProto::new();
    t_msg.insert(1_u32, vec![GiaTriProto::Bytes(text.as_bytes().to_vec())]);
    uv.insert(2_u32, vec![GiaTriProto::Message(t_msg)]);
    if done {
        let mut d_msg = BanTinProto::new();
        d_msg.insert(1_u32, vec![GiaTriProto::Varint(2_u64)]);
        uv.insert(9_u32, vec![GiaTriProto::Message(d_msg)]);
    }

    let mut ids = BanTinProto::new();
    ids.insert(1_u32, vec![GiaTriProto::Bytes(b"cid-1".to_vec())]);
    ids.insert(2_u32, vec![GiaTriProto::Bytes(b"rid-1".to_vec())]);

    let mut hop = BanTinProto::new();
    hop.insert(2_u32, vec![GiaTriProto::Message(ids)]);
    hop.insert(5_u32, vec![GiaTriProto::Message(uv)]);
    if done {
        hop.insert(26_u32, vec![GiaTriProto::Bytes(b"conv-tok-1".to_vec())]);
    }

    let mut m4b = BanTinProto::new();
    m4b.insert(4_u32, vec![GiaTriProto::Message(hop)]);
    let mut m4a = BanTinProto::new();
    m4a.insert(4_u32, vec![GiaTriProto::Message(m4b)]);
    let mut m1 = BanTinProto::new();
    m1.insert(1_u32, vec![GiaTriProto::Message(m4a)]);
    let mut m7 = BanTinProto::new();
    m7.insert(7_u32, vec![GiaTriProto::Message(m1)]);
    let mut ngoai = BanTinProto::new();
    ngoai.insert(2_u32, vec![GiaTriProto::Message(m7)]);

    STANDARD.encode(ma_hoa_proto(&ngoai))
}

#[tokio::test]
async fn test_duong_truyen_moi_botguard_va_process_session() {
    let tmp = ThuMucTam::tao("mvp_duong_moi");
    let cookie_path = ghi_tep_cookie_0600(
        tmp.path(),
        "cookies_moi.json",
        br#"["__Secure-1PSID=psid-moi-001; __Secure-1PSIDTS=ts-moi-1; SAPISID=sapi-gia-001"]"#,
    );
    let cookie_str = cookie_path.to_string_lossy().to_string();

    // 1. Chưa cấu hình W2A_GEMINI_BOTGUARD_URL -> 503 botguard_not_configured
    let app_no_bg = app_voi_cau_hinh(cau_hinh_tu_map(
        tmp.path(),
        &[
            ("W2A_GEMINI_COOKIES_FILE", &cookie_str),
            ("W2A_GEMINI_DUONG_TRUYEN", "moi"),
            ("W2A_GEMINI_BASE_URL", &chung_gemini::may_google().await),
            ("WEB2API_TEST_CHO_PHEP_LOOPBACK", "1"),
        ],
    ));
    let req_no_bg = Request::builder()
        .method(Method::POST)
        .uri("/v1/chat/completions")
        .header("Authorization", format!("Bearer {KHOA_QT_GIA}"))
        .header("Content-Type", "application/json")
        .body(Body::from(
            json!({"model": "gemini-web/gemini-3-flash", "messages": [{"role": "user", "content": "hi"}]})
                .to_string(),
        ))
        .expect("req");
    let (st_no_bg, _, body_no_bg) = doc_json(app_no_bg.oneshot(req_no_bg).await.expect("resp")).await;
    assert_eq!(st_no_bg, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(body_no_bg["error"]["code"], json!("botguard_not_configured"));

    // 2. Có dịch vụ phụ BotGuard + processSession giả -> 200
    let bg_auth_seen: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));
    let bg_auth_c = Arc::clone(&bg_auth_seen);
    let bg_app = Router::new().route(
        "/phien/{account_id}/snapshot",
        post(move |AxumPath(account_id): AxumPath<String>, headers: HeaderMap| {
            let auth_ref = Arc::clone(&bg_auth_c);
            async move {
                assert!(account_id.starts_with("tk-"));
                *auth_ref.lock().expect("lock") = headers
                    .get("authorization")
                    .and_then(|v| v.to_str().ok())
                    .map(str::to_string);
                axum::Json(json!({"response": "!bg_sig_test", "salt": "salt_test"}))
            }
        }),
    );
    let bg_listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind bg");
    let bg_addr = bg_listener.local_addr().expect("bg addr");
    let bg_srv = tokio::spawn(async move {
        let _ = axum::serve(bg_listener, bg_app).await;
    });
    let bg_url = format!("http://127.0.0.1:{}", bg_addr.port());

    let bind_http_headers: Arc<Mutex<String>> = Arc::new(Mutex::new(String::new()));
    let bind_hdr_c = Arc::clone(&bind_http_headers);
    let terminated = Arc::new(AtomicUsize::new(0));
    let term_c = Arc::clone(&terminated);

    let ps_app = Router::new()
        .route(
            "/app",
            get(|| async {
                let html = r##"<script>WIZ_global_data={"SNlM0e":"snl-moi-1","cfb2h":"bl-1","FdrFJe":"123","TuX5cc":"vi","PI9WOb":"srv-1","d2zJAe":"api-1","W3Yyqf":"123456789012345678901"};</script>"##;
                Response::builder()
                    .status(StatusCode::OK)
                    .body(Body::from(html))
                    .expect("resp")
            }),
        )
        .route(
            "/v1/processSession",
            post(move |Query(params): Query<HashMap<String, String>>| {
                let bh = Arc::clone(&bind_hdr_c);
                let tm = Arc::clone(&term_c);
                async move {
                    if let Some(h) = params.get("$httpHeaders") {
                        *bh.lock().expect("lock") = h.clone();
                        let bind_body = r##"[[0,["c","sid-moi-1"]]]"##;
                        let frame = format!("{}\n{bind_body}", bind_body.len());
                        return Response::builder()
                            .status(StatusCode::OK)
                            .header("x-http-session-id", "gsess-moi-1")
                            .body(Body::from(frame))
                            .expect("resp");
                    }
                    if params.get("TYPE").map(String::as_str) == Some("terminate") {
                        tm.fetch_add(1_usize, Ordering::Relaxed);
                    }
                    Response::builder()
                        .status(StatusCode::OK)
                        .body(Body::from("ok"))
                        .expect("resp")
                }
            })
            .get(|| async {
                let k1 = json!([[1_i64, [tao_su_kien_protobuf_b64("Xin chào ", false)]]]).to_string();
                let k2 = json!([[2_i64, [tao_su_kien_protobuf_b64("Xin chào từ processSession!", true)]]]).to_string();
                let body = format!("{}\n{k1}\n{}\n{k2}\n", k1.len(), k2.len());
                Response::builder()
                    .status(StatusCode::OK)
                    .body(Body::from(body))
                    .expect("resp")
            }),
        );
    let ps_listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind ps");
    let ps_addr = ps_listener.local_addr().expect("ps addr");
    let ps_srv = tokio::spawn(async move {
        let _ = axum::serve(ps_listener, chung_gemini::co_model(ps_app)).await;
    });
    let ps_url = format!("http://127.0.0.1:{}", ps_addr.port());

    let ch = cau_hinh_tu_map(
        tmp.path(),
        &[
            ("W2A_GEMINI_COOKIES_FILE", &cookie_str),
            ("W2A_GEMINI_DUONG_TRUYEN", "moi"),
            ("W2A_GEMINI_BASE_URL", &ps_url),
            ("W2A_GEMINI_BOTGUARD_URL", &bg_url),
            ("W2A_GEMINI_BOTGUARD_KEY", BOTGUARD_KEY_GIA),
            ("WEB2API_TEST_CHO_PHEP_LOOPBACK", "1"),
        ],
    );
    // Kiểm tra Debug của CauHinh che khoá BotGuard
    let dbg = format!("{ch:?}");
    assert!(!dbg.contains(BOTGUARD_KEY_GIA));
    assert!(dbg.contains("***"));

    let app_moi = app_voi_cau_hinh(ch);
    let req_moi = Request::builder()
        .method(Method::POST)
        .uri("/v1/chat/completions")
        .header("Authorization", format!("Bearer {KHOA_QT_GIA}"))
        .header("Content-Type", "application/json")
        .body(Body::from(
            json!({
                "model": "gemini-web/gemini-3-flash",
                "messages": [{"role": "user", "content": "Chào đường mới"}]
            })
            .to_string(),
        ))
        .expect("req");
    let (st_moi, _, body_moi) = doc_json(app_moi.oneshot(req_moi).await.expect("resp")).await;

    bg_srv.abort();
    ps_srv.abort();

    assert_eq!(st_moi, StatusCode::OK);
    assert_eq!(
        body_moi["choices"][0]["message"]["content"],
        json!("Xin chào từ processSession!")
    );
    assert_eq!(
        bg_auth_seen.lock().expect("lock").as_deref(),
        Some("Bearer khoa-botguard-gia-mvp-00001")
    );
    let http_hdrs = bind_http_headers.lock().expect("lock").clone();
    assert!(http_hdrs.contains("Authorization:SAPISIDHASH "));
    assert!(http_hdrs.contains("x-goog-ext-525001261-bin:"));
    assert!(http_hdrs.contains("x-goog-ext-73010989-bin:"));
    assert!(http_hdrs.contains("x-goog-ext-73010990-bin:"));
    assert!(http_hdrs.contains("x-goog-ext-525005358-bin:"));
    assert!(terminated.load(Ordering::Relaxed) >= 1_usize);
}

/// Dựng cổng với một hay nhiều tài khoản theo cách cư xử `che_do`, hỏi một câu; trả (mã, thân).
async fn hoi_mot_cau(nhan: &str, che_do: &[&str], stream: bool) -> (StatusCode, Vec<u8>) {
    let tmp = ThuMucTam::tao(nhan);
    let ten = |i: usize| format!("psid-{nhan}-{i}");
    let (base_url, mock_srv) = chay_mock_gemini(MockGeminiState {
        che_do_theo_psid: che_do.iter().enumerate().map(|(i, c)| (ten(i), (*c).to_string())).collect(),
        ..Default::default()
    })
    .await;
    let ck: Vec<String> = (0..che_do.len()).map(|i| format!("__Secure-1PSID={}; __Secure-1PSIDTS=ts-1", ten(i))).collect();
    let tep = ghi_tep_cookie_0600(tmp.path(), "cookies.json", json!(ck).to_string().as_bytes());
    let app = app_voi_cau_hinh(cau_hinh_tu_map(
        tmp.path(),
        &[("W2A_GEMINI_COOKIES_FILE", &tep.to_string_lossy()), ("W2A_GEMINI_BASE_URL", &base_url), ("WEB2API_TEST_CHO_PHEP_LOOPBACK", "1")],
    ));
    let than = json!({"model": "gemini-web/gemini-3-flash", "stream": stream, "messages": [{"role": "user", "content": "chào"}]});
    let req = Request::builder()
        .method(Method::POST)
        .uri("/v1/chat/completions")
        .header("Authorization", format!("Bearer {KHOA_QT_GIA}"))
        .header("Content-Type", "application/json")
        .body(Body::from(than.to_string()))
        .expect("req");
    let resp = app.oneshot(req).await.expect("resp");
    let ma = resp.status();
    let b = to_bytes(resp.into_body(), 1024 * 1024).await.expect("thân").to_vec();
    mock_srv.abort();
    (ma, b)
}

/// Gemini sửa đoạn đã viết thì đường không stream trả đúng bản toàn văn cuối (đổi chữ, hay ngắn hơn bản trước), kể cả khi tài khoản đầu
/// ra chữ dở rồi hỏng và tài khoản sau làm tiếp.
#[tokio::test]
async fn khong_stream_tra_ban_cuoi_khi_gemini_sua_doan_da_viet() {
    let ca: [(&str, &[&str], &str); 3] = [
        ("sua-doi", &["sua:Xin chào Lan|Xin chào Mai!"], "Xin chào Mai!"),
        ("sua-ngan", &["sua:Xin chào Lan nhé|Xin chào"], "Xin chào"),
        ("sua-doi-tk", &["stream_loi", "sua:Xin chào Lan|Xin chào Mai!"], "Xin chào Mai!"),
    ];
    for (nhan, che_do, mong) in ca {
        let (ma, b) = hoi_mot_cau(nhan, che_do, false).await;
        let v: Value = serde_json::from_slice(&b).expect("json");
        assert_eq!((ma, &v["choices"][0]["message"]["content"]), (StatusCode::OK, &json!(mong)), "{nhan}: {v}");
    }
}

/// Đường stream giữ nguyên chữ đã phát và báo lỗi khi Gemini sửa đoạn đó.
#[tokio::test]
async fn stream_bao_loi_khi_gemini_sua_phan_da_phat() {
    let (ma, b) = hoi_mot_cau("sua-stream", &["sua:Xin chào Lan|Xin chào Mai!"], true).await;
    let cac_khung = phan_tich_sse(&b);
    let chu: Vec<String> =
        cac_khung.iter().filter_map(|e| e["choices"][0]["delta"]["content"].as_str().map(str::to_string)).collect();
    assert_eq!((ma, chu), (StatusCode::OK, vec!["Xin chào Lan".to_string()]));
    let cuoi = cac_khung.iter().rev().find(|e| e.as_str() != Some("[DONE]")).expect("khung cuối");
    assert!(
        cuoi["error"]["message"].as_str().is_some_and(|s| !s.trim().is_empty()),
        "luồng phải kết thúc bằng thông báo lỗi khi Gemini sửa chữ đã phát"
    );
}
