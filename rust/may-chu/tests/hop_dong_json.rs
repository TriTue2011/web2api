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
        vec![
            ThongTinModel { id: format!("{}/mot", self.ten), nhan: None, kha_nang: vec!["chat".into()], muc: vec![] },
            ThongTinModel { id: format!("{}/ve", self.ten), nhan: None, kha_nang: vec!["anh".into()], muc: vec![] },
        ]
    }
    fn chat<'a>(&'a self, than: &'a Value, stream: bool) -> BoxFutureChat<'a> {
        Box::pin(async move {
            self.nhan.lock().expect("khoá").push(than.clone());
            let dau = than["messages"].as_array().into_iter().flatten().rev()
                .filter(|m| m["role"] == "user")
                .filter_map(|m| m["content"].as_str())
                .find_map(|s| s.split_once("```command-").and_then(|(_, du)| du.get(..8)))
                .filter(|s| s.bytes().all(|b| b.is_ascii_hexdigit()));
            let noi_dung = match dau {
                Some(dau) => self.tra_loi.replace("```command\n", &format!("```command-{dau}\n")),
                None => self.tra_loi.to_owned(),
            };
            let tra = json!({"id": "c1", "choices": [{"index": 0, "message": {"role": "assistant", "content": noi_dung}, "finish_reason": "stop"}]});
            Ok(if stream {
                let khuc = json!({"choices": [{"index": 0, "delta": {"content": noi_dung}, "finish_reason": "stop"}]});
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

/// Gọi stream, giữ cả các khúc công cụ và lượng dùng để kiểm tra.
async fn goi_stream_tho(st: &AppState, t: Value) -> (u16, String) {
    let yc = Request::builder().method("POST").uri("/v1/chat/completions").header("host", "127.0.0.1")
        .header("content-type", "application/json").header("authorization", format!("Bearer {KHOA_QT}"))
        .body(Body::from(t.to_string())).expect("yêu cầu");
    let r = tao_router(st.clone()).oneshot(yc).await.expect("gọi");
    let ma = r.status().as_u16();
    let tho = String::from_utf8(to_bytes(r.into_body(), 1 << 20).await.expect("thân").to_vec()).expect("utf8");
    (ma, tho)
}

/// Gọi stream, gom chữ trong các khúc.
async fn goi_stream(st: &AppState, t: Value) -> (u16, String, bool) {
    let (ma, tho) = goi_stream_tho(st, t).await;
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

#[tokio::test]
async fn cong_cu_bat_buoc_khong_goi_tra_502() {
    let tam = Tam::tao(&[]);
    let st = tam.trang_thai();
    Gia::gan(&st, "chu", false, "Trời đẹp.");
    let mut t = than("chu/mot", None, false);
    t["tools"] = json!([
        {"type": "function", "function": {"name": "doc", "description": "Đọc", "parameters": {"type": "object"}}}
    ]);
    t["tool_choice"] = json!("required");
    let (ma, v) = qt(&st, "POST", "/v1/chat/completions", t).await;
    assert_eq!(ma, 502, "{v}");
    assert_eq!(v["error"]["code"], "tool_choice_required");
}

#[tokio::test]
async fn cong_cu_qua_router_hai_luot_va_usage() {
    let tam = Tam::tao(&[]);
    let st = tam.trang_thai();
    let a = Gia::gan(&st, "lenh", false, "```command\n{\"name\":\"doc\",\"arguments\":{\"x\":1}}\n```\n```command\n{\"name\":\"ghi\",\"arguments\":{}}\n```");
    let mut t = than("lenh/mot", None, false);
    t["tools"] = json!([
        {"type": "function", "function": {"name": "doc", "description": "Đọc", "parameters": {"type": "object"}}},
        {"type": "function", "function": {"name": "ghi", "description": "Ghi", "parameters": {"type": "object"}}}
    ]);
    t["tool_choice"] = json!("required");
    let (ma, v) = qt(&st, "POST", "/v1/chat/completions", t.clone()).await;
    assert_eq!(ma, 200, "{v}");
    let c = &v["choices"][0];
    assert_eq!(c["finish_reason"], "tool_calls");
    let m = &c["message"];
    assert!(m["content"].is_null());
    let ds = m["tool_calls"].as_array().expect("lời gọi");
    assert_eq!(ds.len(), 2);
    assert_eq!(ds[0]["function"]["name"], "doc");
    assert_eq!(ds[0]["function"]["arguments"], "{\"x\":1}");
    assert_eq!(ds[1]["function"]["name"], "ghi");
    assert_eq!(v["usage"]["uoc_tinh"], true);
    assert!(v["usage"]["prompt_tokens"].as_u64().is_some_and(|n| n > 0));
    assert!(v["usage"]["completion_tokens"].as_u64().is_some_and(|n| n > 0));
    let gui = a.nhan.lock().expect("khoá").last().cloned().expect("đã gọi");
    assert!(gui.get("tools").is_none() && gui.get("tool_choice").is_none());
    assert_eq!(gui["stream"], false);
    assert!(a.tin_cuoi().starts_with("[Output protocol]"));
    assert!(a.tin_cuoi().contains("You must run at least one command in this reply."));

    t["stream"] = json!(true);
    t["stream_options"] = json!({"include_usage": true});
    t["parallel_tool_calls"] = json!(false);
    t["tool_choice"] = json!({"type": "function", "function": {"name": "doc"}});
    t["response_format"] = json!({"type": "json_object"});
    let (ma, tho) = goi_stream_tho(&st, t.clone()).await;
    assert_eq!(ma, 200, "{tho}");
    assert!(tho.trim_end().ends_with("data: [DONE]"));
    let khuc: Vec<Value> = tho.lines().filter_map(|s| s.strip_prefix("data: "))
        .filter_map(|s| serde_json::from_str(s).ok()).collect();
    let goi = khuc[0]["choices"][0]["delta"]["tool_calls"].as_array().expect("lời gọi");
    assert_eq!(goi.len(), 1);
    assert_eq!(goi[0]["index"], 0);
    assert_eq!(goi[0]["function"]["name"], "doc");
    assert_eq!(khuc[1]["choices"][0]["finish_reason"], "tool_calls");
    assert_eq!(khuc.last().expect("lượng dùng")["usage"]["uoc_tinh"], true);
    assert_eq!(khuc.last().expect("lượng dùng")["choices"], json!([]));
    assert!(a.tin_cuoi().contains("You must run the command \"doc\" in this reply."));
    assert!(a.tin_cuoi().contains("Run at most one command in this reply."));
    assert!(a.tin_cuoi().contains("final answer"));
    assert_eq!(a.nhan.lock().expect("khoá").len(), 2, "mỗi lượt chỉ hỏi nguồn một lần");

    let b = Gia::gan(&st, "ketqua", false, BOC);
    t["model"] = json!("ketqua/mot");
    t["stream"] = json!(false);
    t.as_object_mut().expect("thân").remove("stream_options");
    let tin = t["messages"].as_array_mut().expect("tin");
    tin.push(m.clone());
    tin.push(json!({"role": "tool", "tool_call_id": ds[0]["id"], "content": "một"}));
    tin.push(json!({"role": "tool", "tool_call_id": ds[1]["id"], "content": "hai"}));
    let (ma, v) = qt(&st, "POST", "/v1/chat/completions", t.clone()).await;
    assert_eq!(ma, 200, "{v}");
    assert_eq!(v["choices"][0]["message"]["content"], "{\"ten\": \"Mướp\"}");
    let cuoi = b.tin_cuoi();
    assert!(cuoi.starts_with("[Output protocol]"));
    assert!(cuoi.contains("Command result 1 (doc):\nmột\nCommand result 2 (ghi):\nhai\nContinue."));
    assert!(cuoi.contains("final answer"));
    let gui = b.nhan.lock().expect("khoá").last().cloned().expect("đã gọi");
    assert!(gui["messages"].as_array().expect("tin").iter().all(|m| m["role"] != "tool" && m.get("tool_calls").is_none()));
    let dau = cuoi.split_once("```command-").expect("dấu lượt").1.get(..8).expect("8 ký tự");
    assert!(gui["messages"].as_array().expect("tin").iter().any(|m| {
        m["role"] == "assistant" && m["content"].as_str().is_some_and(|s| s.matches(&format!("```command-{dau}")).count() == 2)
    }));

    t["tool_choice"] = json!("none");
    t.as_object_mut().expect("thân").remove("response_format");
    let (ma, _) = qt(&st, "POST", "/v1/chat/completions", t.clone()).await;
    assert_eq!(ma, 200);
    assert_eq!(b.tin_cuoi(), "Command result 1 (doc):\nmột\nCommand result 2 (ghi):\nhai\nContinue.");
    for k in ["tools", "tool_choice", "parallel_tool_calls"] {
        t.as_object_mut().expect("thân").remove(k);
    }
    t["stream"] = json!(true);
    t["stream_options"] = json!({"include_usage": true});
    let (ma, tho) = goi_stream_tho(&st, t).await;
    assert_eq!(ma, 200, "{tho}");
    assert!(tho.contains("\"uoc_tinh\":true"));
    assert!(tho.trim_end().ends_with("data: [DONE]"));
    assert_eq!(b.tin_cuoi(), "Command result 1 (doc):\nmột\nCommand result 2 (ghi):\nhai\nContinue.");
    assert_eq!(b.nhan.lock().expect("khoá").len(), 3);
}

/// Giá trị riêng tư có dấu nháy và tên công cụ bị che: tách lời gọi lúc còn nhãn rồi mới điền, đối số vẫn là JSON đúng.
#[tokio::test]
async fn cong_cu_dien_nhan_rieng_tu_sau_khi_tach() {
    let tam = Tam::tao(&[]);
    let st = tam.trang_thai();
    assert_eq!(qt(&st, "PUT", "/api/rieng-tu", json!({"tu_rieng": ["Quán \"Cây Đa\"", "bep_nha"]})).await.0, 200);
    let g = Gia::gan(&st, "g", false, "Xem [[RIENG_1]]\n```command\n{\"name\":\"[[RIENG_2]]\",\"arguments\":{\"noi\":\"[[RIENG_1]]\"}}\n```");
    for stream in [false, true] {
        let mut t = than("g/mot", None, stream);
        t["messages"][1]["content"] = json!("tới Quán \"Cây Đa\" bằng bep_nha");
        t["tools"] = json!([{"type": "function", "function": {"name": "bep_nha", "parameters": {"type": "object"}}}]);
        let m = if stream {
            t["stream_options"] = json!({"include_usage": true});
            let (_, tho) = goi_stream_tho(&st, t).await;
            let gui = g.nhan.lock().expect("khoá").last().cloned().expect("đã gọi");
            assert_eq!(gui["stream"], true);
            assert_eq!(gui["stream_options"], json!({"include_usage": true}));
            let khuc: Vec<Value> = tho.lines()
                .filter_map(|l| serde_json::from_str(l.strip_prefix("data: ")?).ok()).collect();
            let mut chu = String::new();
            let mut goi = Vec::new();
            for k in &khuc {
                let d = &k["choices"][0]["delta"];
                if let Some(s) = d["content"].as_str() {
                    chu.push_str(s);
                }
                if let Some(ds) = d["tool_calls"].as_array() {
                    goi.extend(ds.iter().cloned());
                }
            }
            assert_eq!(goi.len(), 1);
            assert_eq!(goi[0]["index"], 0);
            assert!(khuc.iter().any(|k| k["choices"][0]["finish_reason"] == "tool_calls"));
            assert!(khuc.iter().any(|k| k["usage"]["uoc_tinh"] == true));
            json!({"content": chu, "tool_calls": goi})
        } else {
            qt(&st, "POST", "/v1/chat/completions", t).await.1["choices"][0]["message"].clone()
        };
        let f = &m["tool_calls"][0]["function"];
        assert_eq!(f["name"], "bep_nha", "{m}");
        let a: Value = serde_json::from_str(f["arguments"].as_str().expect("đối số")).expect("đối số là JSON");
        assert_eq!(a["noi"], "Quán \"Cây Đa\"");
        assert!(m["content"].as_str().is_some_and(|c| c.starts_with("Xem Quán \"Cây Đa\"")), "{m}");
        assert!(!g.tin_cuoi().contains("Cây Đa") && !g.tin_cuoi().contains("bep_nha"), "nguồn chỉ thấy nhãn");
    }
}

/// Phần mềm gửi `tools` ở mọi lượt, kể cả lượt vẽ: lời dặn không được lẫn vào lời tả ảnh.
#[tokio::test]
async fn model_ve_anh_khong_nhan_loi_dan_cong_cu() {
    let tam = Tam::tao(&[]);
    let st = tam.trang_thai();
    let h = Gia::gan(&st, "h", false, "xong");
    let mut t = than("h/ve", None, false);
    t["tools"] = json!([{"type": "function", "function": {"name": "doc"}}]);
    assert_eq!(qt(&st, "POST", "/v1/chat/completions", t).await.0, 200);
    assert_eq!(h.tin_cuoi(), "mèo");
}
