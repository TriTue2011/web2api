//! Hợp đồng `response_format` qua `/v1/chat/completions` với nhà cung cấp dựng sẵn giả.

mod chung_module;

use std::sync::{Arc, Mutex};

use axum::body::{Body, to_bytes};
use axum::http::Request;
use chung_module::{KHOA_QT, Tam, qt};
use may_chu::{AppState, tao_router};
use may_chu::nha_cung_cap::{BoxFutureChat, NhaCungCapChat, PhanHoiChat, ThongTinModel};
use serde_json::{Value, json};
use tower::ServiceExt;

/// Nguồn giả luôn trả `tra_loi`, ghi lại thân nhận được.
struct Gia {
    ten: &'static str,
    bao_dam: bool,
    tra_loi: &'static str,
    nhan: Mutex<Vec<Value>>,
}

impl Gia {
    fn gan(st: &AppState, ten: &'static str, bao_dam: bool, tra_loi: &'static str) -> Arc<Self> {
        let a = Arc::new(Self { ten, bao_dam, tra_loi, nhan: Mutex::new(Vec::new()) });
        st.nha_cung_cap.dang_ky(a.clone());
        a
    }
    fn tin_cuoi(&self) -> String {
        let g = self.nhan.lock().expect("khoá");
        let t = &g.last().expect("đã gọi")["messages"];
        t[t.as_array().expect("tin").len() - 1]["content"].as_str().expect("chữ").to_string()
    }
}

impl NhaCungCapChat for Gia {
    fn id(&self) -> &str {
        self.ten
    }
    fn ten(&self) -> &str {
        self.ten
    }
    fn tien_to(&self) -> &str {
        self.ten
    }
    fn cung_cap(&self) -> Vec<String> {
        vec!["chat".into()]
    }
    fn bao_dam_response_format(&self, _model: &str) -> bool {
        self.bao_dam
    }
    fn danh_sach_models(&self) -> Vec<ThongTinModel> {
        vec![ThongTinModel { id: format!("{}/mot", self.ten), nhan: None, kha_nang: vec!["chat".into()] }]
    }
    fn chat<'a>(&'a self, than: &'a Value, stream: bool) -> BoxFutureChat<'a> {
        Box::pin(async move {
            self.nhan.lock().expect("khoá").push(than.clone());
            let tra = json!({"id": "c1", "choices": [{"index": 0, "message": {"role": "assistant", "content": self.tra_loi}, "finish_reason": "stop"}]});
            Ok(if stream {
                let khuc = json!({"choices": [{"index": 0, "delta": {"content": self.tra_loi}, "finish_reason": "stop"}]});
                PhanHoiChat::Sse(vec![format!("data: {khuc}\n\n").into_bytes(), b"data: [DONE]\n\n".to_vec()])
            } else {
                PhanHoiChat::Json(tra.to_string().into_bytes())
            })
        })
    }
}

const BOC: &str = "```json\n{\"ten\": \"Mướp\"}\n```";

fn than(model: &str, rf: Option<Value>, stream: bool) -> Value {
    let mut t = json!({"model": model, "stream": stream, "messages": [{"role": "system", "content": "s"}, {"role": "user", "content": "mèo"}]});
    if let Some(rf) = rf {
        t["response_format"] = rf;
    }
    t
}

/// Gọi stream, gom chữ trong các khúc.
async fn goi_stream(st: &AppState, t: Value) -> (u16, String, bool) {
    let yc = Request::builder().method("POST").uri("/v1/chat/completions").header("host", "127.0.0.1")
        .header("content-type", "application/json").header("authorization", format!("Bearer {KHOA_QT}"))
        .body(Body::from(t.to_string())).expect("yêu cầu");
    let r = tao_router(st.clone()).oneshot(yc).await.expect("gọi");
    let ma = r.status().as_u16();
    let tho = String::from_utf8(to_bytes(r.into_body(), 1 << 20).await.expect("thân").to_vec()).expect("utf8");
    let chu = tho.lines().filter_map(|l| l.strip_prefix("data: ")).filter_map(|l| serde_json::from_str::<Value>(l).ok())
        .filter_map(|k| k["choices"][0]["delta"]["content"].as_str().map(str::to_string)).collect();
    (ma, chu, tho.trim_end().ends_with("data: [DONE]"))
}

#[tokio::test]
async fn nguon_bo_qua_response_format_duoc_dan_va_go_khoi_boc() {
    let tam = Tam::tao(&[]);
    let st = tam.trang_thai();
    let a = Gia::gan(&st, "a", false, BOC);

    let (ma, v) = qt(&st, "POST", "/v1/chat/completions", than("a/mot", Some(json!({"type": "json_object"})), false)).await;
    assert_eq!((ma, v["choices"][0]["message"]["content"].as_str()), (200, Some("{\"ten\": \"Mướp\"}")), "{v}");
    let cuoi = a.tin_cuoi();
    assert!(cuoi.starts_with("mèo\n\n") && cuoi.contains("JSON"), "lời dặn nối vào tin người dùng cuối: {cuoi}");

    let khuon = json!({"type": "object", "properties": {"ten": {"type": "string"}}});
    let rf = json!({"type": "json_schema", "json_schema": {"name": "meo", "schema": khuon}});
    let (ma, chu, done) = goi_stream(&st, than("a/mot", Some(rf), true)).await;
    assert_eq!((ma, chu.as_str(), done), (200, "{\"ten\": \"Mướp\"}", true));
    assert!(a.tin_cuoi().contains("\"properties\""), "khuôn của khách nằm trong lời dặn");
    assert_eq!(a.nhan.lock().expect("khoá").last().expect("gọi")["stream"], json!(true), "thân gốc giữ nguyên trường stream");
}

/// Nguồn đưa response_format vào chế độ JSON gốc của API: lõi không dặn, không gom luồng, không sửa đầu ra.
#[tokio::test]
async fn nguon_tu_bao_dam_thi_lo_de_nguyen() {
    let tam = Tam::tao(&[]);
    let st = tam.trang_thai();
    let b = Gia::gan(&st, "b", true, BOC);
    let (ma, chu, done) = goi_stream(&st, than("b/mot", Some(json!({"type": "json_object"})), true)).await;
    assert_eq!((ma, chu.as_str(), done), (200, BOC, true));
    let nhan = b.nhan.lock().expect("khoá").last().cloned().expect("gọi");
    assert_eq!((nhan["messages"][1]["content"].as_str(), &nhan["stream"]), (Some("mèo"), &json!(true)));
}

#[tokio::test]
async fn khong_xin_json_thi_khong_dung_gi() {
    let tam = Tam::tao(&[]);
    let st = tam.trang_thai();
    let c = Gia::gan(&st, "c", false, BOC);
    let (ma, v) = qt(&st, "POST", "/v1/chat/completions", than("c/mot", None, false)).await;
    assert_eq!((ma, v["choices"][0]["message"]["content"].as_str()), (200, Some(BOC)));
    let (_, chu, _) = goi_stream(&st, than("c/mot", Some(json!({"type": "text"})), true)).await;
    assert_eq!(chu, BOC);
    assert_eq!(c.tin_cuoi(), "mèo");
    // Văn xuôi dù xin JSON: trả nguyên văn, không bịa.
    let d = Gia::gan(&st, "d", false, "Con mèo tên Mướp.");
    let (ma, v) = qt(&st, "POST", "/v1/chat/completions", than("d/mot", Some(json!({"type": "json_object"})), false)).await;
    assert_eq!((ma, v["choices"][0]["message"]["content"].as_str()), (200, Some("Con mèo tên Mướp.")));
    assert_eq!(d.nhan.lock().expect("khoá").len(), 1, "không tự hỏi lại");
}

/// Giá trị riêng tư có dấu nháy, xuống dòng: câu trả lời JSON vẫn đúng sau khi điền lại, cả khi nguồn bọc ```, cả khi
/// nguồn tự bảo đảm JSON và trả luồng.
#[tokio::test]
async fn dien_nhan_rieng_tu_van_ra_json_dung() {
    let tam = Tam::tao(&[]);
    let st = tam.trang_thai();
    assert_eq!(qt(&st, "PUT", "/api/rieng-tu", json!({"tu_rieng": ["Quán \"Cây Đa\""]})).await.0, 200);
    let mut t = than("e/mot", Some(json!({"type": "json_object"})), false);
    t["messages"][1]["content"] = json!("tới Quán \"Cây Đa\" thì sao");
    let e = Gia::gan(&st, "e", false, "```json\n{\"noi\": \"[[RIENG_1]]\"}\n```");
    let (ma, v) = qt(&st, "POST", "/v1/chat/completions", t.clone()).await;
    let chu = v["choices"][0]["message"]["content"].as_str().expect("chữ").to_string();
    let j: Value = serde_json::from_str(&chu).unwrap_or_else(|_| panic!("vẫn là JSON: {chu}"));
    assert_eq!((ma, j["noi"].as_str()), (200, Some("Quán \"Cây Đa\"")));
    assert!(!e.tin_cuoi().contains("Cây Đa"), "nguồn chỉ thấy nhãn");

    let _f = Gia::gan(&st, "f", true, "{\"noi\": \"[[RIENG_1]]\"}");
    t["model"] = json!("f/mot");
    t["stream"] = json!(true);
    let (ma, chu, _) = goi_stream(&st, t).await;
    let j: Value = serde_json::from_str(&chu).unwrap_or_else(|_| panic!("luồng vẫn là JSON: {chu}"));
    assert_eq!((ma, j["noi"].as_str()), (200, Some("Quán \"Cây Đa\"")));
}
