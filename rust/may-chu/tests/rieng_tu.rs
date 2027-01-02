//! Cổng riêng tư: máy giả đóng vai AI trên mạng, ghi lại đúng những byte nó nhận được.

mod chung_module;

use std::sync::{Arc, Mutex};

use axum::Router;
use axum::body::{Body, Bytes, to_bytes};
use axum::extract::Request;
use axum::http::Uri;
use axum::response::{IntoResponse, Response};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as B64;
use may_chu::{AppState, tao_router};
use serde_json::{Value, json};
use tower::ServiceExt;

use chung_module::{KHOA_QT, Tam, goi, khoa_khach, qt};

const THU: &str = "an.binh@example.com";
const SO: &str = "0912345678";

/// AI giả: chép lại câu người dùng vừa hỏi, mỗi khúc ba ký tự.
fn tra(duong: &str, than: &Value) -> Response {
    if duong.ends_with("/models") {
        return axum::Json(json!({"data": [{"id": "m"}]})).into_response();
    }
    let cuoi = &than["messages"].as_array().and_then(|a| a.last()).cloned().unwrap_or_default()["content"];
    let chu = cuoi.as_str().or_else(|| cuoi[0]["text"].as_str()).unwrap_or("").to_string();
    let khuc = |d: Value, k: Value| format!("data: {}\n\n", json!({"id": "x", "object": "chat.completion.chunk", "choices": [{"index": 0, "delta": d, "finish_reason": k}]}));
    if than["stream"] == true {
        let ds: Vec<char> = chu.chars().collect();
        let than: String = ds.chunks(3).map(|c| khuc(json!({"content": c.iter().collect::<String>()}), Value::Null)).collect();
        return ([("content-type", "text/event-stream")], than + &khuc(json!({}), json!("stop")) + "data: [DONE]\n\n").into_response();
    }
    axum::Json(json!({"id": "x", "object": "chat.completion", "choices": [{"index": 0, "message": {"role": "assistant", "content": chu,
        "tool_calls": [{"id": "1", "type": "function", "function": {"name": "gui", "arguments": json!({"toi": chu}).to_string()}}]}, "finish_reason": "stop"}]}))
    .into_response()
}

async fn may() -> (String, Arc<Mutex<Vec<String>>>) {
    let tai = tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("mở cổng");
    let goc = format!("http://{}/v1", tai.local_addr().expect("địa chỉ"));
    let so: Arc<Mutex<Vec<String>>> = Arc::default();
    let s = so.clone();
    let app = Router::new().fallback(move |uri: Uri, than: Bytes| {
        let s = s.clone();
        async move {
            if uri.path().ends_with("/models") {
                return tra(uri.path(), &Value::Null);
            }
            let than = String::from_utf8_lossy(&than).into_owned();
            let r = tra(uri.path(), &serde_json::from_str(&than).unwrap_or_default());
            s.lock().expect("khoá").push(than);
            r
        }
    });
    tokio::spawn(async move { axum::serve(tai, app).await });
    (goc, so)
}

async fn dung() -> (Tam, AppState, Arc<Mutex<Vec<String>>>, String) {
    let (goc, so) = may().await;
    let tam = Tam::tao(&["grok-api"]);
    let khach = khoa_khach(&tam);
    let st = tam.trang_thai();
    let (ma, v) = qt(&st, "POST", "/api/modules/grok-api/cai", json!({"cau_hinh": {"api_keys": ["khoa-gia-0000000001"], "base_url": goc}})).await;
    assert_eq!(ma, 200, "{v}");
    (tam, st, so, khach)
}

fn cuoi(so: &Arc<Mutex<Vec<String>>>) -> String {
    so.lock().expect("khoá").last().cloned().unwrap_or_default()
}

async fn luong(st: &AppState, than: Value) -> String {
    let b = Request::builder().method("POST").uri("/v1/chat/completions").header("host", "127.0.0.1").header("content-type", "application/json").header("authorization", format!("Bearer {KHOA_QT}"));
    let r = tao_router(st.clone()).oneshot(b.body(Body::from(than.to_string())).expect("yêu cầu")).await.expect("gọi");
    assert_eq!(r.status().as_u16(), 200);
    let tho = to_bytes(r.into_body(), 4 << 20).await.expect("thân");
    String::from_utf8_lossy(&tho).lines().filter_map(|d| serde_json::from_str::<Value>(d.strip_prefix("data: ")?).ok()).filter_map(|v| v["choices"][0]["delta"]["content"].as_str().map(str::to_string)).collect()
}

fn hoi(content: Value) -> Value {
    json!({"model": "grok-api/m", "messages": [{"role": "user", "content": content}]})
}

mod so_luot {
    use super::*;
    use futures_util::StreamExt;
    use may_chu::nha_cung_cap::{BoxFutureChat, BoxFutureLuong, KetQuaLuong, NhaCungCapChat, PhanHoiChat, ThongTinModel};

    const EMAIL: &str = "tai-khoan-gia@example.com";

    fn ma_tk() -> String {
        format!("tk-{}", &may_chu::crypto::bam_sha256(EMAIL.as_bytes())[..16])
    }

    struct Nguon;

    impl NhaCungCapChat for Nguon {
        fn id(&self) -> &str {
            "nguon-gia"
        }

        fn ten(&self) -> &str {
            "Nguồn giả"
        }

        fn tien_to(&self) -> &str {
            "nguon-gia"
        }

        fn cung_cap(&self) -> Vec<String> {
            vec!["chat".into()]
        }

        fn danh_sach_models(&self) -> Vec<ThongTinModel> {
            vec![ThongTinModel { id: "nguon-gia/m".into(), nhan: None, kha_nang: vec!["chat".into()], muc: vec![] }]
        }

        fn dang_dung(&self) -> bool {
            true
        }

        fn chat<'a>(&'a self, than: &'a Value, _stream: bool) -> BoxFutureChat<'a> {
            Box::pin(async move {
                may_chu::luong_dung::bao_phuc_vu(EMAIL);
                if than["messages"][0]["content"] == "nguồn 499" {
                    return Err(may_chu::loi::LoiApi::new(499, "Lỗi nguồn giả.", Some("api_error"), Some("upstream_error")));
                }
                let mut v = json!({"id":"x","object":"chat.completion","choices":[{"index":0,
                    "message":{"role":"assistant","content":"đã trả lời"},"finish_reason":"stop"}]});
                if than["temperature"].is_number() {
                    v["choices"][0]["message"]["content"] = json!("{\"ok\":true}");
                }
                if than["messages"][0]["content"] == "có số" || than["temperature"].is_number() {
                    v["usage"] = json!({"prompt_tokens":11,"completion_tokens":7,"total_tokens":18});
                }
                Ok(PhanHoiChat::Json(v.to_string().into_bytes()))
            })
        }

        fn chat_luong<'a>(&'a self, than: &'a Value) -> BoxFutureLuong<'a> {
            Box::pin(async move {
                if than["temperature"].is_number() {
                    return self.chat(than, false).await.map(KetQuaLuong::Dem);
                }
                may_chu::luong_dung::bao_phuc_vu(EMAIL);
                let dau = "data: {\"id\":\"x\",\"object\":\"chat.completion.chunk\",\"choices\":[{\"index\":0,\"delta\":{\"content\":\"đầu\"}}]}\n\n";
                let dung = "data: {\"choices\":[],\"usage\":{\"prompt_tokens\":13,\"completion_tokens\":5,\"total_tokens\":18}}\r\n\r\n";
                let mut ds = vec![Ok::<Bytes, std::io::Error>(Bytes::from_static(dau.as_bytes()))];
                let ca = than["messages"][0]["content"].as_str().unwrap_or_default();
                match ca {
                    "xong" => {
                        ds.push(Ok(Bytes::from_static(&dung.as_bytes()[..17])));
                        ds.push(Ok(Bytes::from(format!("{}{dung}data: [DO", &dung[17..]))));
                        ds.push(Ok(Bytes::from_static(b"NE]\r\n\r\n")));
                    }
                    "xuống dòng CR" => {
                        ds.push(Ok(Bytes::from(dung.replace("\r\n", "\r"))));
                        ds.push(Ok(Bytes::from_static(b"data: [DO")));
                        ds.push(Ok(Bytes::from_static(b"NE]\r\r")));
                    }
                    "lỗi CR" => ds.push(Ok(Bytes::from_static(b"event: error\rdata: {}\r\rdata: [DONE]\r\r"))),
                    "lỗi" => ds.push(Ok(Bytes::from_static(b"data: {\"error\":{\"code\":\"loi_gia\"}}\n\ndata: [DONE]\n\n"))),
                    "lỗi đọc" => ds.push(Err(std::io::Error::other("lỗi giả"))),
                    "không số" => ds.push(Ok(Bytes::from_static(b"data: [DONE]\n\n"))),
                    _ => {}
                }
                let l = futures_util::stream::iter(ds);
                if ca == "khách ngắt" {
                    return Ok(KetQuaLuong::Luong(Box::pin(l.chain(futures_util::stream::pending()))));
                }
                Ok(KetQuaLuong::Luong(Box::pin(l)))
            })
        }
    }

    fn dung_so() -> (Tam, AppState) {
        let tam = Tam::tao(&[]);
        // Kho chỉ nhận bản ghi có mã tính từ email; sai mã thì cả kho bị từ chối và không lượt nào được ghi.
        tam.ghi("bi_mat/_tai_khoan_da_luu.json", &json!({(ma_tk()): {"module_id": "nguon-gia", "email": EMAIL, "mat_khau": "", "loai": "lien_ket"}}));
        let st = tam.trang_thai();
        st.nha_cung_cap.dang_ky(Arc::new(Nguon));
        (tam, st)
    }

    fn doc(tam: &Tam) -> Value {
        let Ok(b) = std::fs::read(tam.duong("luong_dung_tai_khoan.json")) else { return Value::Null };
        let v: Value = serde_json::from_slice(&b).expect("sổ");
        let ngay = v["tai_khoan"][ma_tk()]["ngay"].as_object().expect("ngày");
        ngay.values().next_back().expect("ô ngày").clone()
    }

    fn cau(ca: &str, stream: bool) -> Value {
        let mut v = json!({"model":"nguon-gia/m","messages":[{"role":"user","content":ca}],"stream":stream});
        if stream {
            v["stream_options"] = json!({"include_usage":true});
        }
        v
    }

    async fn mo(st: &AppState, ca: &str) -> Body {
        mo_than(st, cau(ca, true)).await
    }

    async fn mo_than(st: &AppState, than: Value) -> Body {
        let req = Request::builder()
            .method("POST")
            .uri("/v1/chat/completions")
            .header("host", "127.0.0.1")
            .header("content-type", "application/json")
            .header("authorization", format!("Bearer {KHOA_QT}"))
            .body(Body::from(than.to_string()))
            .expect("yêu cầu");
        let r = tao_router(st.clone()).oneshot(req).await.expect("gọi");
        assert_eq!(r.status().as_u16(), 200);
        r.into_body()
    }

    #[tokio::test]
    async fn json_phat_lai_thanh_luong_van_ghi_token_khi_khach_khong_xin() {
        for (json, cong_cu) in [(true, false), (false, true), (true, true)] {
            let (tam, st) = dung_so();
            let mut than = cau("trả JSON", false);
            than["stream"] = json!(true);
            than["temperature"] = json!(0);
            if json {
                than["response_format"] = json!({"type":"json_object"});
            }
            if cong_cu {
                than["tools"] = json!([{"type":"function","function":{"name":"thu","parameters":{"type":"object","properties":{}}}}]);
            }
            let b = to_bytes(mo_than(&st, than).await, 1 << 20).await.expect("đọc");
            let s = String::from_utf8_lossy(&b);
            assert!(s.contains("[DONE]"), "{s}");
            assert!(!s.contains("\"usage\""), "{s}");
            let o = doc(&tam);
            assert_eq!(o["luot"], 1, "JSON={json}, công cụ={cong_cu}: {o}");
            assert_eq!(o["token_vao"], 11, "JSON={json}, công cụ={cong_cu}: {o}");
            assert_eq!(o["token_ra"], 7, "JSON={json}, công cụ={cong_cu}: {o}");
            assert_eq!(o["loi_khac"], 0);
        }
    }

    #[tokio::test]
    async fn luong_xong_cong_token_dung_mot_lan() {
        let (tam, st) = dung_so();
        let than = mo(&st, "xong").await;
        assert!(doc(&tam).is_null(), "chưa đọc luồng thì chưa được ghi thành công");
        let b = to_bytes(than, 1 << 20).await.expect("đọc");
        assert!(String::from_utf8_lossy(&b).contains("[DONE]"));
        let o = doc(&tam);
        assert_eq!((o["luot"].as_u64(), o["token_vao"].as_u64(), o["token_ra"].as_u64()), (Some(1), Some(13), Some(5)));
        assert_eq!(o["loi_khac"], 0);
        assert_eq!(o["khach_ngat"], 0);

        let b = to_bytes(mo(&st, "không số").await, 1 << 20).await.expect("đọc");
        assert!(String::from_utf8_lossy(&b).contains("uoc_tinh"));
        let o = doc(&tam);
        assert_eq!(o["luot"], 2);
        assert_eq!(o["token_vao"], 13);
        assert_eq!(o["token_ra"], 5);
    }

    #[tokio::test]
    async fn luong_xuong_dong_cr_van_nhan_usage_va_ket_thuc() {
        let (tam, st) = dung_so();
        let b = to_bytes(mo(&st, "xuống dòng CR").await, 1 << 20).await.expect("đọc");
        assert!(String::from_utf8_lossy(&b).contains("[DONE]"));
        let o = doc(&tam);
        assert_eq!(o["luot"], 1);
        assert_eq!(o["token_vao"], 13);
        assert_eq!(o["token_ra"], 5);
        assert_eq!(o["loi_khac"], 0);
        assert_eq!(o["khach_ngat"], 0);
    }

    #[tokio::test]
    async fn nguon_tra_499_khong_phai_khach_ngat() {
        let (tam, st) = dung_so();
        let (ma, _) = qt(&st, "POST", "/v1/chat/completions", cau("nguồn 499", false)).await;
        assert_eq!(ma, 499);
        let o = doc(&tam);
        assert_eq!(o["loi_khac"], 1);
        assert_eq!(o["khach_ngat"], 0);
        assert_eq!(o["luot"], 0);
    }

    #[tokio::test]
    async fn luong_loi_hoac_dut_khong_tinh_thanh_cong() {
        for ca in ["lỗi", "đứt", "lỗi đọc", "lỗi CR"] {
            let (tam, st) = dung_so();
            let _ = to_bytes(mo(&st, ca).await, 1 << 20).await;
            let o = doc(&tam);
            assert_eq!(o["luot"], 0, "{ca}: {o}");
            assert_eq!(o["loi_khac"], 1, "{ca}: {o}");
            assert_eq!(o["khach_ngat"], 0, "{ca}: {o}");
        }
    }

    #[tokio::test]
    async fn khach_ngat_khong_tinh_loi_nguon() {
        use std::time::Duration;

        let (tam, st) = dung_so();
        let mut l = mo(&st, "khách ngắt").await.into_data_stream();
        let b = tokio::time::timeout(Duration::from_secs(5), l.next()).await.expect("khúc đầu").expect("có khúc").expect("đọc");
        assert!(!b.is_empty());
        assert!(doc(&tam).is_null());
        drop(l);
        tokio::time::timeout(Duration::from_secs(5), async {
            while doc(&tam).is_null() {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        }).await.expect("ghi khách ngắt");
        let o = doc(&tam);
        assert_eq!(o["khach_ngat"], 1);
        assert_eq!(o["luot"], 0);
        assert_eq!(o["loi_khac"], 0);
    }

    #[tokio::test]
    async fn khong_stream_van_dem_va_khong_cong_so_uoc_tinh() {
        let (tam, st) = dung_so();
        for ca in ["có số", "không số"] {
            let (ma, v) = qt(&st, "POST", "/v1/chat/completions", cau(ca, false)).await;
            assert_eq!(ma, 200, "{v}");
            if ca == "không số" {
                assert_eq!(v["usage"]["uoc_tinh"], true);
            }
        }
        let o = doc(&tam);
        assert_eq!(o["luot"], 2);
        assert_eq!(o["token_vao"], 11);
        assert_eq!(o["token_ra"], 7);
        assert_eq!(o["loi_khac"], 0);
    }
}

#[tokio::test]
async fn ai_ngoai_nha_khong_thay_thong_tin_rieng_con_nguoi_hoi_van_nhan_du() {
    let (_tam, st, so, _) = dung().await;
    let cau = format!("Nhắn bé Bông ở Ngõ Cây Đa, số {SO}, thư {THU}");
    assert_eq!(qt(&st, "PUT", "/api/rieng-tu", json!({"tu_rieng": ["bé Bông", "Ngõ Cây Đa"]})).await.0, 200);

    let (ma, v) = qt(&st, "POST", "/v1/chat/completions", hoi(json!(cau))).await;
    let m = &v["choices"][0]["message"];
    assert_eq!((ma, m["content"].as_str()), (200, Some(cau.as_str())), "{v}");
    let doi: Value = serde_json::from_str(m["tool_calls"][0]["function"]["arguments"].as_str().expect("chuỗi")).expect("JSON");
    assert_eq!(doi["toi"], cau);
    let mut than = hoi(json!(cau));
    than["stream"] = json!(true);
    assert_eq!(luong(&st, than).await, cau);

    // Qua combo cũng phải đi đúng cổng này.
    let (ma, v) = qt(&st, "PUT", "/api/combo/nha", json!({"buoc": [{"model": "grok-api/m"}]})).await;
    assert!(ma == 200 || ma == 201, "{ma} {v}");
    let (ma, v) = qt(&st, "POST", "/v1/chat/completions", json!({"model": "combo/nha", "messages": [{"role": "user", "content": cau}]})).await;
    assert_eq!((ma, v["choices"][0]["message"]["content"].as_str()), (200, Some(cau.as_str())), "{v}");

    let nhan = so.lock().expect("khoá").clone();
    assert_eq!(nhan.len(), 3);
    for t in &nhan {
        assert!(![SO, THU, "Bông", "Cây Đa"].iter().any(|x| t.contains(x)), "lộ ra ngoài: {t}");
        assert!(t.contains("[[SDT_1]]") && t.contains("[[EMAIL_1]]") && t.contains("[[RIENG_1]]"), "{t}");
        assert!(!t.contains("null"), "không thêm trường rỗng vào thân: {t}");
    }

    // Câu không có gì riêng thì đi nguyên văn, không kèm lời dặn.
    qt(&st, "POST", "/v1/chat/completions", hoi(json!("mấy giờ rồi"))).await;
    assert_eq!(serde_json::from_str::<Value>(&cuoi(&so)).expect("JSON")["messages"], json!([{"role": "user", "content": "mấy giờ rồi"}]));
}

#[tokio::test]
async fn khuon_chi_mien_che_kieu_va_dia_chi_json_schema() {
    let (_tam, st, so, _) = dung().await;
    let rieng = "mục giả";
    assert_eq!(qt(&st, "PUT", "/api/rieng-tu", json!({"tu_rieng": [rieng, "object", "json-schema.org"]})).await.0, 200);
    let mut than = hoi(json!("thử"));
    than["tools"] = json!([{"type": "function", "function": {"name": "thu", "parameters": {
        "type": "object",
        "$schema": "https://json-schema.org/draft/2020-12/schema",
        "properties": {"type": {"type": "string"}, (rieng): {"type": "string"}},
        "dependentRequired": {"type": [rieng], "$schema": [rieng]}
    }}}]);
    assert_eq!(qt(&st, "POST", "/v1/chat/completions", than).await.0, 200);
    let gui: Value = serde_json::from_str(&cuoi(&so)).expect("thân gửi");
    let khuon = &gui["tools"][0]["function"]["parameters"];
    assert_eq!(khuon["type"], "object");
    assert_eq!(khuon["$schema"], "https://json-schema.org/draft/2020-12/schema");
    assert!(!khuon.to_string().contains(rieng));
    let nhan = khuon["dependentRequired"]["type"][0].as_str().expect("nhãn");
    assert_eq!(khuon["dependentRequired"]["$schema"][0], nhan);
    assert_eq!(khuon["properties"][nhan]["type"], "string");
}

#[tokio::test]
async fn du_lieu_trong_khuon_che_ca_khoa_va_gia_tri_nhu_doi_so() {
    let (_tam, st, so, _) = dung().await;
    assert_eq!(qt(&st, "PUT", "/api/rieng-tu", json!({"tu_rieng": ["mục giả", "246813"]})).await.0, 200);
    let mut than = hoi(json!("thử"));
    let mau = json!({"mục giả": {"type": "mục giả", "ma": 246813}});
    than["tools"] = json!([{"type": "function", "function": {"name": "thu", "parameters": {
        "type": "object", "default": mau, "const": mau, "enum": [mau], "example": mau, "examples": [mau]
    }}}]);
    assert_eq!(qt(&st, "POST", "/v1/chat/completions", than).await.0, 200);
    let gui: Value = serde_json::from_str(&cuoi(&so)).expect("thân gửi");
    let khuon = &gui["tools"][0]["function"]["parameters"];
    for muc in [&khuon["default"], &khuon["const"], &khuon["enum"][0], &khuon["example"], &khuon["examples"][0]] {
        let (k, v) = muc.as_object().expect("bảng").iter().next().expect("mục");
        assert!(k.starts_with("[[RIENG_"));
        assert_eq!(v["type"].as_str(), Some(k.as_str()));
        assert!(v["ma"].is_number());
        assert_ne!(v["ma"], 246813);
        assert!(!muc.to_string().contains("246813"));
    }
}

#[tokio::test]
async fn anh_mat_vi_tri_va_cam_duoc_tep_ra_ngoai() {
    let (tam, st, so, khach) = dung().await;
    let k = |ten: &[u8], du: &[u8]| [&u32::try_from(du.len()).expect("ngắn").to_be_bytes()[..], ten, du, b"crc!"].concat();
    let sach = [&b"\x89PNG\r\n\x1a\n"[..], &k(b"IHDR", b"kich"), &k(b"IEND", b"")].concat();
    let anh = [&b"\x89PNG\r\n\x1a\n"[..], &k(b"IHDR", b"kich"), &k(b"eXIf", b"VI-DO-NHA"), &k(b"IEND", b"")].concat();
    let hoi_anh = |a: &[u8]| hoi(json!([{"type": "text", "text": "ảnh gì"}, {"type": "image_url", "image_url": {"url": format!("data:image/png;base64,{}", B64.encode(a))}}]));
    assert_eq!(qt(&st, "POST", "/v1/chat/completions", hoi_anh(&anh)).await.0, 200);
    assert_eq!(serde_json::from_str::<Value>(&cuoi(&so)).expect("JSON"), hoi_anh(&sach).as_object().map(|o| { let mut o = o.clone(); o["model"] = json!("m"); Value::Object(o) }).expect("đối tượng"));

    assert_eq!(qt(&st, "PUT", "/api/rieng-tu", json!({"tep_ra_ngoai": false})).await.0, 200);
    let truoc = so.lock().expect("khoá").len();
    let (ma, v) = qt(&st, "POST", "/v1/chat/completions", hoi_anh(&anh)).await;
    assert_eq!((ma, v["error"]["code"].as_str()), (403, Some("privacy_blocked")), "{v}");
    assert_eq!(so.lock().expect("khoá").len(), truoc, "không được gửi gì đi");
    assert_eq!(qt(&st, "POST", "/v1/chat/completions", hoi(json!("chữ thì vẫn hỏi được"))).await.0, 200);

    // Chỉ quản trị xem và đổi được; khách không tự nới được.
    for (pt, d) in [("GET", "/api/rieng-tu"), ("PUT", "/api/rieng-tu"), ("POST", "/api/rieng-tu/thu")] {
        assert_eq!(goi(&st, pt, d, None, json!({"tep_ra_ngoai": true, "van_ban": "a"})).await.0, 401, "{pt} {d}");
        assert_eq!(goi(&st, pt, d, Some(&khach), json!({"tep_ra_ngoai": true, "van_ban": "a"})).await.0, 403, "{pt} {d}");
    }
    let (_, v) = qt(&st, "GET", "/api/rieng-tu", Value::Null).await;
    assert_eq!(v, json!({"che_chu": true, "tep_ra_ngoai": false, "tu_rieng": []}));
    let (_, v) = qt(&st, "POST", "/api/rieng-tu/thu", json!({"van_ban": format!("số {SO}")})).await;
    assert_eq!(v, json!({"gui_di": "số [[SDT_1]]", "da_che": {"SDT": 1}}));
    for xau in [json!({"che_chu": 1}), json!({"tu_rieng": ["a"]}), json!({"tu_rieng": "bé Bông"}), json!({"tu_rieng": ["x[[EMAIL_1]]"]})] {
        assert_eq!(qt(&st, "PUT", "/api/rieng-tu", xau.clone()).await.0, 400, "{xau}");
    }

    // Kho cài đặt hỏng thì dừng, không gửi như thể chưa cấm gì.
    std::fs::write(tam.duong("bi_mat/_rieng_tu.json"), "hong").expect("ghi");
    let truoc = so.lock().expect("khoá").len();
    assert_eq!(qt(&st, "POST", "/v1/chat/completions", hoi(json!("chào"))).await.0, 503);
    assert_eq!(so.lock().expect("khoá").len(), truoc);
}

#[tokio::test]
async fn khong_gui_dia_chi_anh_chua_go_thong_tin_an() {
    let (_tam, st, so, _) = dung().await;
    let url = "https://anh.invalid/anh-gia.jpg";
    for anh in [json!({"url": url}), json!(url)] {
        let than = hoi(json!([{"type": "text", "text": "xem ảnh"}, {"type": "image_url", "image_url": anh}]));
        let (ma, v) = qt(&st, "POST", "/v1/chat/completions", than).await;
        assert_eq!((ma, v["error"]["code"].as_str()), (400, Some("image_metadata")), "{v}");
        assert!(!v.to_string().contains(url));
    }
    assert!(so.lock().expect("khoá").is_empty(), "không chuyển địa chỉ cho AI");
    assert_eq!(qt(&st, "POST", "/v1/chat/completions", hoi(json!(url))).await.0, 200, "địa chỉ trong văn bản không phải ảnh đính kèm");
}

#[tokio::test]
async fn thu_khi_tat_che_chu_giong_noi_dung_gui_di() {
    let (_tam, st, so, _) = dung().await;
    let chu = "đọc cụm giả";
    assert_eq!(qt(&st, "PUT", "/api/rieng-tu", json!({"che_chu": false, "tu_rieng": ["cụm giả"]})).await.0, 200);
    let (ma, v) = qt(&st, "POST", "/api/rieng-tu/thu", json!({"van_ban": chu})).await;
    assert_eq!(ma, 200);
    assert_eq!(v, json!({"gui_di": chu, "da_che": {}}));
    assert_eq!(qt(&st, "POST", "/v1/chat/completions", hoi(json!(chu))).await.0, 200);
    assert_eq!(serde_json::from_str::<Value>(&cuoi(&so)).expect("JSON")["messages"][0]["content"], v["gui_di"]);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn hai_luot_doi_rieng_tu_khong_ghi_de_nhau() {
    let tam = Tam::tao(&[]);
    let st = tam.trang_thai();
    for i in 0..20 {
        let cum = format!("cụm giả {i}");
        assert_eq!(qt(&st, "PUT", "/api/rieng-tu", json!({"che_chu": true, "tep_ra_ngoai": true, "tu_rieng": []})).await.0, 200);
        let cho = Arc::new(tokio::sync::Barrier::new(2));
        let doi = |than: Value| {
            let st = st.clone();
            let cho = cho.clone();
            tokio::spawn(async move {
                cho.wait().await;
                qt(&st, "PUT", "/api/rieng-tu", than).await.0
            })
        };
        let a = doi(json!({"che_chu": false}));
        let b = doi(json!({"tu_rieng": [cum]}));
        assert_eq!(a.await.expect("đổi che chữ"), 200);
        assert_eq!(b.await.expect("đổi cụm riêng"), 200);
        let (ma, v) = qt(&st, "GET", "/api/rieng-tu", Value::Null).await;
        assert_eq!(ma, 200);
        assert_eq!(v, json!({"che_chu": false, "tep_ra_ngoai": true, "tu_rieng": [cum]}));
    }
}
