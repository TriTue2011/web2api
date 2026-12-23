#![allow(dead_code)]
#![forbid(unsafe_code)]

use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::sync::atomic::{AtomicU64, Ordering};

use axum::Router;
use axum::body::{Body, to_bytes};
use axum::http::{HeaderMap, Method, Request, StatusCode};
use axum::routing::post;
use axum::Json;
use serde_json::{Value, json};
use tower::ServiceExt;

use may_chu::cau_hinh::CauHinh;
use may_chu::crypto::{
    BoBamSha256, BoGiaiMaKhoa, PHIEN_BAN_MA_HOA, TIEN_TO_MA_HOA,
};
use may_chu::kho::{
    doc_admin_key_chi_doc, duong_an_toan_trong_goc, kiem_tra_tep_khoa_chinh, tinh_aad,
};
use may_chu::ssrf::{kiem_va_phan_giai_url, la_ip_hop_le};
use may_chu::xac_thuc::{BoDemDongThoi, DanhTinh, LoaiNguoiGoi, kiem_tra_pham_vi};
use may_chu::{AppState, phien_ban, tao_router};

const KHOA_QT_GIA: &str = "khoa-quan-tri-gia-0001";
const KHOA_KHACH_1: &str = "w2a_0000000000000000000000000000000000000000001";
const KHOA_KHACH_2: &str = "w2a_0000000000000000000000000000000000000000002";
const KHOA_KHACH_CU: &str = "w2a_0000000000000000000000000000000000000000003";

const BAM_1: &str = "1111111111111111111111111111111111111111111111111111111111111111";
const BAM_2: &str = "2222222222222222222222222222222222222222222222222222222222222222";
const BAM_CU: &str = "3333333333333333333333333333333333333333333333333333333333333333";

const KHOA_CHINH_HEX: &str = "000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f";

struct ThuMucTam {
    duong_dan: PathBuf,
}

impl ThuMucTam {
    fn tao(nhan: &str) -> Self {
        static DEM: AtomicU64 = AtomicU64::new(0);
        let id = DEM.fetch_add(1, Ordering::Relaxed);
        let pid = std::process::id();
        let dir = std::env::temp_dir().join(format!("w2a-may-chu-test-{nhan}-{pid}-{id}"));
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

/// Stub băm ánh xạ các khoá giả trong test (không tự cài SHA-256).
struct BoBamStub {
    bang: BTreeMap<Vec<u8>, String>,
}

impl BoBamStub {
    fn mac_dinh() -> Arc<Self> {
        let mut bang = BTreeMap::new();
        bang.insert(KHOA_KHACH_1.as_bytes().to_vec(), BAM_1.to_string());
        bang.insert(KHOA_KHACH_2.as_bytes().to_vec(), BAM_2.to_string());
        bang.insert(KHOA_KHACH_CU.as_bytes().to_vec(), BAM_CU.to_string());
        Arc::new(Self { bang })
    }
}

impl BoBamSha256 for BoBamStub {
    fn bam_hex(&self, du_lieu: &[u8]) -> Result<String, String> {
        if let Some(hex) = self.bang.get(du_lieu) {
            return Ok(hex.clone());
        }
        Ok("ffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff".to_string())
    }
}

#[derive(Clone)]
struct GoiMaStub {
    khoa: [u8; 32],
    nonce: [u8; 12],
    aad: Vec<u8>,
    ban_ma: Vec<u8>,
    ban_ro: Vec<u8>,
}

/// Stub giải mã W2A1 kiểm đúng khoá + nonce + AAD + bản mã đã đăng ký (không tự cài AES-GCM).
#[derive(Default)]
struct BoGiaiMaStub {
    danh_sach: Mutex<Vec<GoiMaStub>>,
}

impl BoGiaiMaStub {
    fn moi() -> Arc<Self> {
        Arc::new(Self::default())
    }

    fn dong_goi(&self, khoa: &[u8; 32], nonce: &[u8; 12], aad: &[u8], ban_ro: &[u8]) -> Vec<u8> {
        let mut ban_ma = ban_ro.to_vec();
        ban_ma.extend_from_slice(&[0xaa_u8; 16]);
        let mut out = Vec::with_capacity(17 + ban_ma.len());
        out.extend_from_slice(TIEN_TO_MA_HOA);
        out.push(PHIEN_BAN_MA_HOA);
        out.extend_from_slice(nonce);
        out.extend_from_slice(&ban_ma);
        self.danh_sach
            .lock()
            .expect("lock")
            .push(GoiMaStub {
                khoa: *khoa,
                nonce: *nonce,
                aad: aad.to_vec(),
                ban_ma,
                ban_ro: ban_ro.to_vec(),
            });
        out
    }
}

impl BoGiaiMaKhoa for BoGiaiMaStub {
    fn giai_ma(
        &self,
        khoa: &[u8; 32],
        nonce: &[u8; 12],
        ban_ma_va_tag: &[u8],
        aad: &[u8],
    ) -> Result<Vec<u8>, String> {
        let ds = self.danh_sach.lock().expect("lock");
        for m in ds.iter() {
            if &m.khoa == khoa
                && &m.nonce == nonce
                && m.ban_ma.as_slice() == ban_ma_va_tag
                && m.aad.as_slice() == aad
            {
                return Ok(m.ban_ro.clone());
            }
        }
        Err("Giải mã W2A1 stub thất bại (sai khoá, sai AAD hoặc dữ liệu hỏng)".to_string())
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
    let state = AppState::voi_crypto(ch, BoGiaiMaStub::moi(), BoBamStub::mac_dinh())
        .expect("khởi tạo AppState");
    tao_router(state)
}

async fn doc_json(resp: axum::response::Response) -> (StatusCode, HeaderMap, Value) {
    let status = resp.status();
    let headers = resp.headers().clone();
    let bytes = to_bytes(resp.into_body(), 1024 * 1024)
        .await
        .expect("đọc thân phản hồi");
    let json: Value = serde_json::from_slice(&bytes).expect("phản hồi là JSON hợp lệ");
    (status, headers, json)
}

fn ghi_khoa_khach(dir: &Path, gia_tri: Value) {
    let raw = serde_json::to_vec_pretty(&gia_tri).expect("serialize");
    fs::write(dir.join("khoa_khach.json"), raw).expect("ghi khoa_khach.json");
}

fn ghi_manifest_module(dir: &Path, id: &str, tien_to: &str, cung_cap: &[&str]) {
    let mod_dir = dir.join("modules").join(id);
    fs::create_dir_all(&mod_dir).expect("tạo thư mục module");
    let mf = json!({
        "id": id,
        "ten": format!("Module {id}"),
        "mo_ta": "Module giả lập kiểm thử",
        "loai": "ai",
        "giao_thuc": "openai",
        "tien_to": tien_to,
        "hang": "A",
        "truong_cau_hinh": [],
        "tai_nguyen": {"mang_ra": []},
        "cung_cap": cung_cap
    });
    fs::write(
        mod_dir.join("manifest.json"),
        serde_json::to_vec_pretty(&mf).expect("serialize"),
    )
    .expect("ghi manifest");
}

fn ghi_modules_da_cai(dir: &Path, ids: &[&str]) {
    let ds: Vec<Value> = ids
        .iter()
        .map(|id| {
            json!({
                "id": id,
                "cai_luc": "2026-01-01T00:00:00Z",
                "cau_hinh_cong_khai": {}
            })
        })
        .collect();
    fs::write(
        dir.join("modules.json"),
        serde_json::to_vec_pretty(&json!({ "modules": ds })).expect("serialize"),
    )
    .expect("ghi modules.json");
}


use std::sync::atomic::AtomicUsize;

use axum::response::IntoResponse;

/// Một lượt gọi tới máy chủ giả: (khoá Bearer, thân JSON).
type Thay = Arc<Mutex<Vec<(String, Value)>>>;

/// Kịch bản máy chủ giả theo KHOÁ: mã trả về, thân, Retry-After. Khoá không có trong bảng → 200 + thân mặc định.
#[derive(Clone, Default)]
struct KichBan {
    theo_khoa: Arc<Mutex<HashMap<String, (u16, String, Option<String>)>>>,
    thay: Thay,
    models: Arc<Mutex<Vec<String>>>,
    so_models: Arc<AtomicUsize>,
}

async fn may_chu_gia(kb: KichBan) -> (u16, tokio::task::JoinHandle<()>) {
    let kb_c = kb.clone();
    let kb_m = kb.clone();
    let app = Router::new()
        .route(
            "/v1/chat/completions",
            post(move |headers: HeaderMap, Json(body): Json<Value>| {
                let kb = kb_c.clone();
                async move {
                    let khoa = headers
                        .get("authorization")
                        .and_then(|v| v.to_str().ok())
                        .and_then(|v| v.strip_prefix("Bearer "))
                        .unwrap_or("")
                        .to_string();
                    kb.thay.lock().expect("lock").push((khoa.clone(), body.clone()));
                    let (ma, than, ra) = kb
                        .theo_khoa
                        .lock()
                        .expect("lock")
                        .get(&khoa)
                        .cloned()
                        .unwrap_or((200, json!({"id":"c1","object":"chat.completion","choices":[{"index":0,"message":{"role":"assistant","content":format!("ok-{khoa}")},"finish_reason":"stop"}]}).to_string(), None));
                    let mut r = (StatusCode::from_u16(ma).expect("ma"), than).into_response();
                    r.headers_mut().insert("content-type", "application/json".parse().expect("ct"));
                    if let Some(ra) = ra {
                        r.headers_mut().insert("retry-after", ra.parse().expect("ra"));
                    }
                    r
                }
            }),
        )
        .route(
            "/v1/models",
            axum::routing::get(move || {
                let kb = kb_m.clone();
                async move {
                    kb.so_models.fetch_add(1, Ordering::SeqCst);
                    let ds: Vec<Value> = kb.models.lock().expect("lock").iter().map(|m| json!({"id": m, "object": "model"})).collect();
                    Json(json!({"object":"list","data":ds}))
                }
            }),
        );
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let cong = l.local_addr().expect("addr").port();
    (cong, tokio::spawn(async move { let _ = axum::serve(l, app).await; }))
}

fn ghi_module_grok(dir: &Path, cong: u16, khoa: &[&str]) {
    ghi_manifest_module(dir, "grok-api", "grok-api", &["chat"]);
    fs::write(
        dir.join("modules.json"),
        serde_json::to_vec_pretty(&json!({"modules":[{"id":"grok-api","cai_luc":"2026-01-01T00:00:00Z","cau_hinh_cong_khai":{"base_url":format!("http://127.0.0.1:{cong}/v1")}}]})).expect("ser"),
    ).expect("ghi");
    fs::create_dir_all(dir.join("bi_mat")).expect("bi_mat");
    fs::write(dir.join("bi_mat").join("grok-api.json"), serde_json::to_vec(&json!({"api_keys": khoa})).expect("ser")).expect("ghi bm");
}

fn app_grok(dir: &Path) -> Router {
    app_voi_cau_hinh(cau_hinh_tu_map(dir, &[("WEB2API_TEST_CHO_PHEP_LOOPBACK", "1")]))
}

fn chat_body(stream: bool) -> Value {
    json!({"model":"grok-api/grok-4","stream":stream,"messages":[{"role":"user","content":"chào"}]})
}

async fn goi_chat(app: &Router, stream: bool) -> (StatusCode, HeaderMap, Vec<u8>) {
    let resp = app.clone().oneshot(Request::builder().method(Method::POST).uri("/v1/chat/completions")
        .header("Authorization", format!("Bearer {KHOA_QT_GIA}")).header("Content-Type", "application/json")
        .body(Body::from(chat_body(stream).to_string())).expect("req")).await.expect("resp");
    let st = resp.status();
    let h = resp.headers().clone();
    let b = to_bytes(resp.into_body(), 1024 * 1024).await.expect("body").to_vec();
    (st, h, b)
}

/// Đích giả gửi khúc đầu rồi CHỜ `mo` mới gửi tiếp: bên nhận nào gom trọn thân sẽ không bao giờ thấy khúc đầu.
/// `hong` = sau khi mở thì cắt ngang luồng thay vì kết thúc tử tế.
async fn may_chu_nho_giot(mo: Arc<tokio::sync::Notify>, hong: bool) -> (u16, tokio::task::JoinHandle<()>) {
    let app = Router::new().route(
        "/v1/chat/completions",
        post(move || {
            let mo = Arc::clone(&mo);
            async move {
                let luong = futures_util::stream::unfold(0_u8, move |buoc| {
                    let mo = Arc::clone(&mo);
                    async move {
                        match buoc {
                            0 => Some((Ok::<_, std::io::Error>("data: {\"n\":1}\n\n".to_string()), 1)),
                            1 => {
                                mo.notified().await;
                                if hong {
                                    Some((Err(std::io::Error::other("đứt")), 2))
                                } else {
                                    Some((Ok("data: {\"n\":2}\n\ndata: [DONE]\n\n".to_string()), 2))
                                }
                            }
                            _ => None,
                        }
                    }
                });
                ([("content-type", "text/event-stream")], Body::from_stream(luong)).into_response()
            }
        }),
    );
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let cong = l.local_addr().expect("addr").port();
    (cong, tokio::spawn(async move { let _ = axum::serve(l, app).await; }))
}


async fn goi_r(app: &Router, khoa: &str, than: Value) -> (StatusCode, HeaderMap, String) {
    let resp = app.clone().oneshot(Request::builder().method(Method::POST).uri("/v1/responses")
        .header("Authorization", format!("Bearer {khoa}")).header("Content-Type", "application/json")
        .body(Body::from(than.to_string())).expect("req")).await.expect("resp");
    let (st, h) = (resp.status(), resp.headers().clone());
    let b = to_bytes(resp.into_body(), 1024 * 1024).await.expect("body");
    (st, h, String::from_utf8_lossy(&b).to_string())
}

fn js(s: &str) -> Value {
    serde_json::from_str(s).expect("json")
}

/// Tách luồng thành (tên sự kiện, dữ liệu), kiểm `type` khớp tên và số thứ tự liền nhau từ 0.
fn su_kien(s: &str) -> Vec<(String, Value)> {
    let ds: Vec<(String, Value)> = s.split("\n\n").filter(|k| !k.is_empty() && !k.starts_with(':')).map(|k| {
        let (e, d) = k.split_once('\n').expect("event + data");
        (e.strip_prefix("event: ").expect("event").to_string(), js(d.strip_prefix("data: ").expect("data")))
    }).collect();
    for (i, (ten, d)) in ds.iter().enumerate() {
        assert_eq!(d["type"], json!(ten));
        assert_eq!(d["sequence_number"], json!(i));
    }
    ds
}

fn ten(ds: &[(String, Value)]) -> Vec<&str> {
    ds.iter().map(|(t, _)| t.strip_prefix("response.").expect("tiền tố")).collect()
}

async fn dung(nhan: &str, tra: Option<(u16, String, Option<String>)>) -> (ThuMucTam, KichBan, Router, tokio::task::JoinHandle<()>) {
    let tmp = ThuMucTam::tao(nhan);
    let kb = KichBan::default();
    if let Some(t) = tra {
        kb.theo_khoa.lock().expect("lock").insert("khoa-aaaa-0001".into(), t);
    }
    let (cong, h) = may_chu_gia(kb.clone()).await;
    ghi_module_grok(tmp.path(), cong, &["khoa-aaaa-0001"]);
    let app = app_grok(tmp.path());
    (tmp, kb, app, h)
}

#[tokio::test]
async fn test_khong_stream_dich_du_hoi_thoai_cong_cu_va_tra_doi_tuong_response() {
    let chat = json!({"id":"c","object":"chat.completion","choices":[{"index":0,"finish_reason":"tool_calls","message":{
        "role":"assistant","content":"Để em xem.","tool_calls":[
            {"id":"call_a","type":"function","function":{"name":"thoi_tiet","arguments":"{\"o\":\"HN\"}"}},
            {"id":"call_b","type":"function","function":{"name":"thoi_tiet","arguments":"{\"o\":\"SG\"}"}}]}}],
        "usage":{"prompt_tokens":10,"completion_tokens":4,"total_tokens":14,"prompt_tokens_details":{"cached_tokens":3}}});
    let (_t, kb, app, _h) = dung("r_json", Some((200, chat.to_string(), None))).await;
    let (st, _, b) = goi_r(&app, KHOA_QT_GIA, json!({
        "model":"grok-api/grok-4","instructions":"Trả lời ngắn","max_output_tokens":50,"reasoning":{"effort":"low"},
        "tools":[{"type":"function","name":"thoi_tiet","description":"d","parameters":{"type":"object"},"strict":true}],
        "tool_choice":{"type":"function","name":"thoi_tiet"},
        "text":{"format":{"type":"json_schema","name":"k","schema":{"type":"object"},"strict":true}},
        "input":[
            {"role":"developer","content":"dev"},
            {"role":"user","content":[{"type":"input_text","text":"xem ảnh"},{"type":"input_image","image_url":"data:image/png;base64,AA==","detail":"low"}]},
            {"type":"reasoning","id":"rs_1","summary":[]},
            {"type":"message","role":"assistant","content":[{"type":"output_text","text":"một"},{"type":"output_text","text":"hai"}]},
            {"type":"function_call","call_id":"c1","name":"thoi_tiet","arguments":"{}"},
            {"type":"function_call","call_id":"c2","name":"thoi_tiet","arguments":"{}"},
            {"type":"function_call_output","call_id":"c1","output":"nắng"},
            {"type":"function_call_output","call_id":"c2","output":[{"type":"input_text","text":"mưa"}]}
        ]})).await;
    assert_eq!(st, StatusCode::OK, "{b}");
    let gui = kb.thay.lock().expect("lock")[0].1.clone();
    assert_eq!(gui, json!({
        "model":"grok-4","max_tokens":50,"reasoning_effort":"low","stream":false,
        "tools":[{"type":"function","function":{"name":"thoi_tiet","description":"d","parameters":{"type":"object"},"strict":true}}],
        "tool_choice":{"type":"function","function":{"name":"thoi_tiet"}},
        "response_format":{"type":"json_schema","json_schema":{"name":"k","schema":{"type":"object"},"strict":true}},
        "messages":[
            {"role":"system","content":"Trả lời ngắn"},
            {"role":"system","content":"dev"},
            {"role":"user","content":[{"type":"text","text":"xem ảnh"},{"type":"image_url","image_url":{"url":"data:image/png;base64,AA==","detail":"low"}}]},
            {"role":"assistant","content":"một\nhai","tool_calls":[
                {"id":"c1","type":"function","function":{"name":"thoi_tiet","arguments":"{}"}},
                {"id":"c2","type":"function","function":{"name":"thoi_tiet","arguments":"{}"}}]},
            {"role":"tool","tool_call_id":"c1","content":"nắng"},
            {"role":"tool","tool_call_id":"c2","content":"mưa"}
        ]}));
    let r = js(&b);
    assert_eq!((&r["object"], &r["status"], &r["model"]), (&json!("response"), &json!("completed"), &json!("grok-api/grok-4")));
    assert!(r["id"].as_str().expect("id").starts_with("resp_"));
    assert_eq!(r["output"][0]["content"][0]["text"], json!("Để em xem."));
    assert_eq!(r["output"][1]["call_id"], json!("call_a"));
    assert_eq!(r["output"][2]["call_id"], json!("call_b"));
    assert_eq!(r["output"][2]["arguments"], json!("{\"o\":\"SG\"}"));
    assert_eq!(r["usage"]["input_tokens"], json!(10));
    assert_eq!(r["usage"]["input_tokens_details"]["cached_tokens"], json!(3));
    assert_eq!(r["store"], json!(false));
}

#[tokio::test]
async fn test_stream_phat_dung_chuoi_su_kien_chu_roi_hai_loi_goi_cung_index() {
    let khuc = [
        json!({"choices":[{"index":0,"delta":{"role":"assistant","content":""}}]}),
        json!({"choices":[{"index":0,"delta":{"content":"xin "}}]}),
        json!({"choices":[{"index":0,"delta":{"content":"chào"}}]}),
        json!({"choices":[{"index":0,"delta":{"tool_calls":[{"index":0,"id":"a","function":{"name":"f","arguments":"{\"x\""}}]}}]}),
        json!({"choices":[{"index":0,"delta":{"tool_calls":[{"index":0,"function":{"arguments":":1}"}}]}}]}),
        json!({"choices":[{"index":0,"delta":{"tool_calls":[{"index":0,"id":"b","function":{"name":"g","arguments":"{}"}}]}}]}),
        json!({"choices":[{"index":0,"delta":{},"finish_reason":"tool_calls"}]}),
        json!({"choices":[],"usage":{"prompt_tokens":2,"completion_tokens":3}}),
    ];
    let sse: String = khuc.iter().map(|k| format!("data: {k}\n\n")).chain(["data: [DONE]\n\n".to_string()]).collect();
    let (_t, kb, app, _h) = dung("r_sse", Some((200, sse, None))).await;
    let (st, h, b) = goi_r(&app, KHOA_QT_GIA, json!({"model":"grok-api/grok-4","input":"hi","stream":true})).await;
    assert_eq!(st, StatusCode::OK, "{b}");
    assert!(h["content-type"].to_str().expect("ct").starts_with("text/event-stream"));
    assert_eq!(kb.thay.lock().expect("lock")[0].1["stream_options"], json!({"include_usage":true}));
    let ds = su_kien(&b);
    assert_eq!(ten(&ds), [
        "created", "in_progress",
        "output_item.added", "content_part.added", "output_text.delta", "output_text.delta",
        "output_text.done", "content_part.done", "output_item.done",
        "output_item.added", "function_call_arguments.delta", "function_call_arguments.delta",
        "function_call_arguments.done", "output_item.done",
        "output_item.added", "function_call_arguments.delta", "function_call_arguments.done", "output_item.done",
        "completed",
    ]);
    let r = &ds.last().expect("cuối").1["response"];
    assert_eq!(r["output"][0]["content"][0]["text"], json!("xin chào"));
    assert_eq!((&r["output"][1]["name"], &r["output"][1]["arguments"]), (&json!("f"), &json!("{\"x\":1}")));
    assert_eq!((&r["output"][2]["name"], &r["output"][2]["call_id"]), (&json!("g"), &json!("b")));
    assert_eq!(r["usage"]["total_tokens"], json!(5));
    assert_eq!(ds[13].1["item"], r["output"][1], "mục trong output_item.done khớp đối tượng cuối");
}

#[tokio::test]
async fn test_stream_chu_toi_ngay_va_nguon_dut_thi_bao_failed() {
    use futures_util::StreamExt;
    let han = std::time::Duration::from_secs(5);
    let tmp = ThuMucTam::tao("r_dut");
    let mo = Arc::new(tokio::sync::Notify::new());
    let (cong, _h) = may_chu_nho_giot(Arc::clone(&mo), true).await;
    ghi_module_grok(tmp.path(), cong, &["khoa-aaaa-0001"]);
    let app = app_grok(tmp.path());
    let req = Request::builder().method(Method::POST).uri("/v1/responses").header("Authorization", format!("Bearer {KHOA_QT_GIA}"))
        .body(Body::from(json!({"model":"grok-api/grok-4","input":"hi","stream":true}).to_string())).expect("req");
    let resp = tokio::time::timeout(han, app.oneshot(req)).await.expect("tiêu đề ngay").expect("resp");
    let mut luong = resp.into_body().into_data_stream();
    let dau = tokio::time::timeout(han, luong.next()).await.expect("tới ngay").expect("có").expect("tốt");
    let mut s = String::from_utf8_lossy(&dau).to_string();
    assert!(s.starts_with("event: response.created\n"), "{s}");
    mo.notify_one();
    while let Some(k) = tokio::time::timeout(han, luong.next()).await.expect("không treo") {
        s.push_str(&String::from_utf8_lossy(&k.expect("tốt")));
    }
    let ds = su_kien(&s);
    let (cuoi, d) = ds.last().expect("cuối");
    assert_eq!(cuoi, "response.failed");
    assert_eq!(d["response"]["error"]["code"], json!("stream_interrupted"));
}

#[tokio::test]
async fn test_het_token_tra_incomplete_va_module_bo_qua_stream_van_du_su_kien() {
    let chat = json!({"choices":[{"index":0,"finish_reason":"length","message":{"role":"assistant","content":"dở"}}]}).to_string();
    let (_t, _kb, app, _h) = dung("r_len", Some((200, chat.clone(), None))).await;
    let (_, _, b) = goi_r(&app, KHOA_QT_GIA, json!({"model":"grok-api/grok-4","input":"hi"})).await;
    let r = js(&b);
    assert_eq!(r["status"], json!("incomplete"));
    assert_eq!(r["incomplete_details"], json!({"reason":"max_output_tokens"}));
    assert_eq!(r["error"], Value::Null);

    let tmp = ThuMucTam::tao("r_json_khi_xin_stream");
    let kb = KichBan::default();
    kb.theo_khoa.lock().expect("lock").insert("khoa-dich-gia-0001".into(), (200, chat, None));
    let (cong, _h2) = may_chu_gia(kb).await;
    fs::write(tmp.path().join("tu_xa.json"), serde_json::to_vec(&json!({"modules":[{
        "id":"tu-xa-a","ten":"A","tien_to":"txa","base_url":format!("http://127.0.0.1:{cong}/v1"),"bat":true}]})).expect("ser")).expect("ghi");
    fs::create_dir_all(tmp.path().join("bi_mat")).expect("bi_mat");
    fs::write(tmp.path().join("bi_mat").join("tu-xa-a.json"), br#"{"api_key":"khoa-dich-gia-0001"}"#).expect("ghi bm");
    let (_, _, b) = goi_r(&app_grok(tmp.path()), KHOA_QT_GIA, json!({"model":"txa/m","input":"hi","stream":true})).await;
    let ds = su_kien(&b);
    assert_eq!(ds.last().expect("cuối").0, "response.incomplete");
    assert!(ten(&ds).contains(&"output_text.delta"));
}

#[tokio::test]
async fn test_thu_khong_ho_tro_tra_400_ro_ly_do_va_khong_goi_nguon() {
    let (_t, kb, app, _h) = dung("r_400", None).await;
    let ca = [
        (json!({"input":"x","previous_response_id":"resp_1"}), "unsupported_parameter"),
        (json!({"input":"x","conversation":"c"}), "unsupported_parameter"),
        (json!({"input":"x","background":true}), "unsupported_parameter"),
        (json!({"input":"x","tools":[{"type":"web_search"}]}), "unsupported_tool"),
        (json!({"input":"x","stream":"co"}), "invalid_value"),
        (json!({}), "invalid_input"),
        (json!({"input":[{"type":"item_reference","id":"m"}]}), "unsupported_input"),
        (json!({"input":[{"role":"user","content":[{"type":"input_file","file_id":"f"}]}]}), "unsupported_input"),
        (json!({"input":[{"role":"user","content":[{"type":"input_image","file_id":"f"}]}]}), "unsupported_input"),
        (json!({"input":[{"role":"khac","content":"x"}]}), "invalid_value"),
        (json!({"input":[5]}), "invalid_input"),
    ];
    for (mut than, code) in ca {
        than["model"] = json!("grok-api/grok-4");
        let (st, _, b) = goi_r(&app, KHOA_QT_GIA, than.clone()).await;
        assert_eq!(st, StatusCode::BAD_REQUEST, "{than} {b}");
        assert_eq!(js(&b)["error"]["code"], json!(code), "{than}");
    }
    assert!(kb.thay.lock().expect("lock").is_empty());
}

#[tokio::test]
async fn test_cong_xac_thuc_pham_vi_phuong_thuc_va_loi_nguon_giu_nguyen_ma() {
    let loi = json!({"error":{"message":"hết lượt","code":"rate_limit_exceeded"}}).to_string();
    let (t, kb, app, _h) = dung("r_cong", Some((429, loi, Some("9".into())))).await;
    ghi_khoa_khach(t.path(), json!({"khoa":[{"id":"kk1","nhan":"Chỉ nhúng","bat":true,"pham_vi":["nhung"],"bam":BAM_1}]}));
    let than = json!({"model":"grok-api/grok-4","input":"x"});
    let (st, _, _) = goi_r(&app, "khoa-sai", than.clone()).await;
    assert_eq!(st, StatusCode::UNAUTHORIZED);
    let (st, _, b) = goi_r(&app, KHOA_KHACH_1, than.clone()).await;
    assert_eq!(st, StatusCode::FORBIDDEN, "{b}");
    assert!(kb.thay.lock().expect("lock").is_empty(), "chưa được phép thì không gọi nguồn");
    let get = Request::builder().uri("/v1/responses").header("Authorization", format!("Bearer {KHOA_QT_GIA}")).body(Body::empty()).expect("req");
    assert_eq!(app.clone().oneshot(get).await.expect("resp").status(), StatusCode::METHOD_NOT_ALLOWED);
    let (st, h, b) = goi_r(&app, KHOA_QT_GIA, than).await;
    assert_eq!(st, StatusCode::TOO_MANY_REQUESTS, "{b}");
    assert!(h.contains_key("retry-after"));
    assert!(!b.contains("khoa-aaaa-0001"));
}
