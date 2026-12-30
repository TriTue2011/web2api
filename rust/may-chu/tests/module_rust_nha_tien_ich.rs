//! Module nha-tien-ich qua API thật của lõi: thiết bị giả là một nguồn đăng ký vào lõi, máy chủ NUT giả nghe trên loopback.

mod chung_module;

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use chung_module::{Tam, goi, khoa_khach, qt};
use may_chu::AppState;
use may_chu::quan_tri::gui_ra::{KenhDich, KenhRaProvider};
use may_chu::quan_tri::thiet_bi::{BoxFuture, NguonThucThe};
use serde_json::{Map, Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

#[derive(Default)]
struct Nha {
    lenh: Mutex<Vec<(String, String, Value)>>,
}

impl NguonThucThe for Nha {
    fn id(&self) -> &str {
        "nha-gia"
    }
    fn tien_to(&self) -> &str {
        "gia"
    }
    fn thuc_the(&self) -> BoxFuture<'_, Result<Vec<Value>, String>> {
        let bat = json!([{"hanh_dong": "bat", "tham_so": {"type": "object", "additionalProperties": false,
            "properties": {"do_sang": {"type": "integer", "minimum": 0, "maximum": 100}}}}]);
        Box::pin(async move {
            Ok(vec![
                json!({"id": "gia.den", "ten": "Đèn", "loai": "light", "rui_ro_mac_dinh": "ghi", "tinh_nang": bat}),
                json!({"id": "gia.hong", "ten": "Đèn hỏng", "loai": "light", "rui_ro_mac_dinh": "ghi", "tinh_nang": bat}),
                json!({"id": "gia.la", "ten": "Đèn mới, chưa xác nhận", "loai": "light", "rui_ro_mac_dinh": "ghi", "tinh_nang": bat}),
                json!({"id": "gia.khoa", "ten": "Khoá", "loai": "lock", "rui_ro_mac_dinh": "ghi", "tinh_nang": [
                    {"hanh_dong": "mo", "rui_ro": "nguy_hiem"}, {"hanh_dong": "doi_ma", "chi_quan_tri": true}]}),
                json!({"id": "gia.co_nguoi", "ten": "Phòng khách", "loai": "binary_sensor", "rui_ro_mac_dinh": "doc",
                    "thuoc_tinh": {"device_class": "occupancy"}, "tinh_nang": []}),
            ])
        })
    }
    fn trang_thai(&self, ids: Vec<String>) -> BoxFuture<'_, Result<BTreeMap<String, Value>, String>> {
        Box::pin(async move {
            let mot = |id: String| {
                let mat = id == "gia.hong";
                let v = json!({"gia_tri": if mat { "unavailable" } else { "on" }, "hop_le": !mat, "mat_ket_noi": mat});
                (id, v)
            };
            Ok(ids.into_iter().map(mot).collect())
        })
    }
    fn thuc_hien(&self, id: String, viec: String, ts: Map<String, Value>) -> BoxFuture<'_, Result<Value, String>> {
        Box::pin(async move {
            if id == "gia.hong" {
                return Ok(json!({"ok": false, "loi": "Đèn mất kết nối."}));
            }
            self.lenh.lock().expect("khoá").push((id, viec, Value::Object(ts)));
            Ok(json!({"ok": true}))
        })
    }
}

#[derive(Default)]
struct Kenh {
    hong: AtomicBool,
    tin: Mutex<Vec<String>>,
}

impl KenhRaProvider for Kenh {
    fn id(&self) -> &str {
        "kenh-gia"
    }
    fn kenh_ra(&self) -> Result<Vec<KenhDich>, String> {
        Ok(vec![serde_json::from_value(json!({"kenh_id": "chu", "ten": "Chủ nhà"})).expect("kênh")])
    }
    fn gui_tin(&self, _: KenhDich, noi_dung: Value) -> BoxFuture<'_, Result<Value, String>> {
        Box::pin(async move {
            if self.hong.load(Ordering::SeqCst) {
                return Err("mất mạng".into());
            }
            self.tin.lock().expect("khoá").push(noi_dung["van_ban"].as_str().unwrap_or("").to_string());
            Ok(json!({"ok": true}))
        })
    }
}

/// Máy chủ NUT giả: trả trạng thái đang đặt.
async fn may_nut(trang_thai: Arc<Mutex<&'static str>>) -> String {
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("mở cổng");
    let dc = l.local_addr().expect("địa chỉ").to_string();
    tokio::spawn(async move {
        while let Ok((mut s, _)) = l.accept().await {
            let mut b = [0_u8; 200];
            let n = s.read(&mut b).await.unwrap_or(0);
            let st = *trang_thai.lock().expect("khoá");
            let ra = if &b[..n] == b"LIST VAR ups\n" {
                format!("BEGIN LIST VAR ups\nVAR ups battery.charge \"70\"\nVAR ups ups.status \"{st}\"\nEND LIST VAR ups\n")
            } else {
                "ERR UNKNOWN-UPS\n".into()
            };
            let _ = s.write_all(ra.as_bytes()).await;
        }
    });
    dc
}

async fn lam(st: &AppState, muc: &str, viec: &str, ts: Value) -> (u16, Value) {
    let than = json!({"hanh_dong": viec, "tham_so": ts});
    qt(st, "POST", &format!("/api/thiet-bi/nhatienich.{muc}/hanh-dong"), than).await
}

async fn chuan_bi(tam: &Tam, cau_hinh: Value) -> (AppState, Arc<Nha>, Arc<Kenh>) {
    tam.ghi("modules/kenh-gia/manifest.json", &json!({"id": "kenh-gia", "ten": "Kênh giả", "tien_to": "kenhgia", "truong_cau_hinh": []}));
    let st = tam.trang_thai();
    let (nha, kenh) = (Arc::new(Nha::default()), Arc::new(Kenh::default()));
    st.quan_tri.thiet_bi.dang_ky_nguon(nha.clone());
    st.quan_tri.gui_ra.dang_ky(kenh.clone());
    let (ma, v) = qt(&st, "POST", "/api/modules/nha-tien-ich/cai", json!({"cau_hinh": cau_hinh})).await;
    assert_eq!(ma, 200, "{v}");
    for id in ["gia.den", "gia.hong", "gia.khoa", "nhatienich.kich_ban", "nhatienich.canh_bao"] {
        let (ma, v) = qt(&st, "POST", &format!("/api/thiet-bi/{id}/xac-nhan"), json!({})).await;
        assert_eq!(ma, 200, "{id}: {v}");
    }
    (st, nha, kenh)
}

async fn khai_noi_nhan(st: &AppState) {
    let than = json!({"bat": false, "dich": [{"module": "kenh-gia", "kenh_id": "chu"}]});
    let (ma, v) = qt(st, "PUT", "/api/so-thiet-bi/bao", than).await;
    assert_eq!(ma, 200, "{v}");
}

#[tokio::test]
async fn kich_ban_kiem_luc_luu_va_khong_bao_gio_vuot_xac_nhan() {
    let tam = Tam::tao(&["nha-tien-ich"]);
    let (st, nha, _) = chuan_bi(&tam, json!({})).await;
    for (buoc, can) in [
        ("gia.khong_co bat", "không có thiết bị này"),
        ("gia.den nhay", "không có hành động"),
        ("gia.den bat do_sang=500", "bước 1"),
        ("gia.khoa mo", "xác nhận từng lần"),
        ("gia.la bat", "xác nhận từng lần"),
        ("gia.khoa doi_ma", "quản trị phải tự làm"),
        ("nhatienich.kich_ban chay ten=x", "chính module này"),
        ("gia.den", "Bước 1"),
    ] {
        let (ma, v) = lam(&st, "kich_ban", "dinh_nghia", json!({"ten": "Thử", "cac_buoc": buoc})).await;
        assert!(ma == 502 && v["error"]["message"].as_str().is_some_and(|m| m.contains(can)), "{buoc}: {ma} {v}");
    }
    let (ma, v) = lam(&st, "kich_ban", "dinh_nghia", json!({"ten": "Đi ngủ", "cac_buoc": "gia.hong bat | gia.den bat do_sang=5"})).await;
    assert_eq!((ma, v["so_buoc"].as_u64()), (200, Some(2)), "{v}");
    let (_, v) = lam(&st, "kich_ban", "xem_truoc", json!({"ten": "đi ngủ"})).await;
    assert_eq!(v["se_lam"][1]["chay_duoc"], true, "{v}");
    assert!(nha.lenh.lock().expect("khoá").is_empty(), "xem trước không chạm thiết bị");

    let (ma, v) = lam(&st, "kich_ban", "chay", json!({"ten": "di ngu"})).await;
    assert_eq!((ma, v["that_bai"].as_u64()), (200, Some(1)), "{v}");
    assert!(v["thong_bao"].as_str().is_some_and(|m| m.contains("1/2") && m.contains("Đèn mất kết nối")), "{v}");
    assert_eq!(*nha.lenh.lock().expect("khoá"), [("gia.den".to_string(), "bat".to_string(), json!({"do_sang": 5}))]);

    // Mức rủi ro bị nâng sau khi lưu: lúc chạy bị chặn.
    assert_eq!(qt(&st, "PUT", "/api/thiet-bi/gia.den/rui-ro", json!({"rui_ro": "nguy_hiem"})).await.0, 200);
    assert_eq!(lam(&st, "kich_ban", "chay", json!({"ten": "di ngu"})).await.0, 502);
    assert_eq!(nha.lenh.lock().expect("khoá").len(), 1);

    // Khởi động lại vẫn còn; xoá thì hết.
    let st = tam.trang_thai();
    may_chu::module_rust::nap_tu_dia(&st);
    let (_, v) = lam(&st, "kich_ban", "danh_sach", json!({})).await;
    assert_eq!(v["kich_ban"][0]["ten"], "Đi ngủ", "{v}");
    assert_eq!(lam(&st, "kich_ban", "xoa", json!({"ten": "Đi ngủ"})).await.0, 200);
    assert_eq!(lam(&st, "kich_ban", "chay", json!({"ten": "Đi ngủ"})).await.0, 502);
}

#[tokio::test]
async fn khoa_khach_khong_nhin_ca_nha_va_khong_chay_kich_ban() {
    let tam = Tam::tao(&["nha-tien-ich"]);
    let khach = khoa_khach(&tam);
    tam.ghi("khoa_khach.json", &{
        let mut k: Value = serde_json::from_str(&tam.doc("khoa_khach.json")).expect("JSON");
        k["khoa"][0]["pham_vi"] = json!(["thiet_bi:ghi"]);
        k
    });
    let (st, nha, _) = chuan_bi(&tam, json!({})).await;
    lam(&st, "kich_ban", "dinh_nghia", json!({"ten": "a", "cac_buoc": "gia.den bat"})).await;
    for (muc, viec, ts) in [
        ("kich_ban", "chay", json!({"ten": "a"})),
        ("kich_ban", "dinh_nghia", json!({"ten": "b", "cac_buoc": "gia.den bat"})),
        ("kich_ban", "xoa", json!({"ten": "a"})),
        ("kich_ban", "xem_truoc", json!({"ten": "a"})),
        ("kich_ban", "danh_sach", json!({})),
        ("canh_bao", "dang_bao", json!({})),
        ("canh_bao", "lich_su", json!({})),
        ("canh_bao", "gui_thu", json!({})),
        ("canh_bao", "xem_noi_nhan", json!({})),
        ("canh_bao", "dat_noi_nhan", json!({"noi_nhan": "kenh-gia/chu"})),
        ("ngoi_nha", "co_nguoi", json!({})),
        ("ngoi_nha", "mat_ket_noi", json!({})),
        ("ngoi_nha", "chan_doan", json!({"thiet_bi": "gia.den"})),
    ] {
        let duong = format!("/api/thiet-bi/nhatienich.{muc}/hanh-dong");
        let than = json!({"hanh_dong": viec, "tham_so": ts, "xac_nhan": true});
        assert_eq!(goi(&st, "POST", &duong, None, than.clone()).await.0, 401, "{viec}");
        let (ma, v) = goi(&st, "POST", &duong, Some(&khach), than).await;
        assert_eq!(ma, 403, "{viec}: {v}");
    }
    assert!(nha.lenh.lock().expect("khoá").is_empty());
    for (pt, d) in [("POST", "cai"), ("GET", "suc-khoe")] {
        let duong = format!("/api/modules/nha-tien-ich/{d}");
        assert_eq!(goi(&st, pt, &duong, Some(&khach), json!({"cau_hinh": {}})).await.0, 403);
    }
    let (_, v) = goi(&st, "GET", "/api/thiet-bi?module=nha-tien-ich", Some(&khach), Value::Null).await;
    assert!(!v.to_string().contains("Phòng khách"), "trạng thái không kể chuyện trong nhà: {v}");
}

#[tokio::test]
async fn canh_bao_gui_that_gom_trung_va_giu_lai_khi_mat_mang() {
    let tam = Tam::tao(&["nha-tien-ich"]);
    let (st, _, kenh) = chuan_bi(&tam, json!({})).await;
    let tin = json!({"thiet_bi": "Tủ lạnh", "loai": "nóng", "muc_do": "cao", "noi_dung": "12 độ"});
    let (ma, v) = lam(&st, "canh_bao", "gui_thu", json!({})).await;
    assert!(ma == 502 && v.to_string().contains("chưa khai nơi nhận"), "{v}");

    let (_, v) = lam(&st, "canh_bao", "xem_noi_nhan", json!({})).await;
    assert_eq!(v["co_the_chon"], json!([{"noi_nhan": "kenh-gia/chu", "ten": "Chủ nhà"}]), "{v}");
    let dat = |noi: &str, xn: bool| {
        let than = json!({"hanh_dong": "dat_noi_nhan", "tham_so": {"noi_nhan": noi}, "xac_nhan": xn});
        let st = st.clone();
        async move { qt(&st, "POST", "/api/thiet-bi/nhatienich.canh_bao/hanh-dong", than).await }
    };
    assert_eq!(dat("kenh-gia/chu", false).await.0, 409, "đổi nơi nhận phải xác nhận từng lần");
    let (ma, v) = dat("kenh-gia/khac", true).await;
    assert!(ma == 502 && v.to_string().contains("Chủ nhà"), "{v}");
    let (ma, v) = dat("kenh-gia/chu", true).await;
    assert_eq!(ma, 200, "{v}");
    kenh.hong.store(true, Ordering::SeqCst);
    let (ma, v) = lam(&st, "canh_bao", "gui", tin.clone()).await;
    assert_eq!((ma, v["trang_thai"].as_str()), (200, Some("cho_gui")), "{v}");
    kenh.hong.store(false, Ordering::SeqCst);
    assert_eq!(lam(&st, "canh_bao", "gui", tin.clone()).await.1["trang_thai"], "da_gom");
    let mut khac = tin.clone();
    khac["loai"] = json!("hở cửa");
    assert_eq!(lam(&st, "canh_bao", "gui", khac).await.1["trang_thai"], "da_gui");
    assert_eq!(*kenh.tin.lock().expect("khoá"), ["⚠️ Tủ lạnh: 12 độ", "⚠️ Tủ lạnh: 12 độ"], "tin bị giữ đi trước");

    assert_eq!(lam(&st, "canh_bao", "dang_bao", json!({})).await.1["dang_bao"].as_array().map(Vec::len), Some(2));
    lam(&st, "canh_bao", "het", json!({"thiet_bi": "Tủ lạnh", "loai": "nóng"})).await;
    assert_eq!(lam(&st, "canh_bao", "gui", tin).await.1["trang_thai"], "da_gui", "hết rồi lại có thì báo ngay");
    let (_, v) = lam(&st, "canh_bao", "lich_su", json!({})).await;
    assert!(v["lich_su"].as_array().is_some_and(|d| d.len() == 3 && d.iter().all(|t| t["cho_gui"] == false)), "{v}");
}

#[derive(Default)]
struct NguonChatGia {
    da_nhan: Mutex<Vec<Value>>,
    ly_do: Option<&'static str>,
    xen_ke: bool,
}

impl may_chu::nha_cung_cap::NhaCungCapChat for NguonChatGia {
    fn id(&self) -> &str {
        "chat-gia"
    }

    fn ten(&self) -> &str {
        "Nguồn chat giả"
    }

    fn tien_to(&self) -> &str {
        "chatgia"
    }

    fn cung_cap(&self) -> Vec<String> {
        vec!["chat".into()]
    }

    fn cong_cu_goc(&self, _: &str) -> bool {
        true
    }

    fn danh_sach_models(&self) -> Vec<may_chu::nha_cung_cap::ThongTinModel> {
        vec![may_chu::nha_cung_cap::ThongTinModel {
            id: "m".into(),
            nhan: None,
            kha_nang: vec!["chat".into(), "tools".into()],
            muc: vec![],
        }]
    }

    fn chat<'a>(&'a self, than: &'a Value, stream: bool) -> may_chu::nha_cung_cap::BoxFutureChat<'a> {
        self.da_nhan.lock().expect("khoá").push(than.clone());
        Box::pin(async move {
            use may_chu::nha_cung_cap::PhanHoiChat;

            if let Some(ly_do) = self.ly_do {
                if self.xen_ke {
                    let a = json!({"id": "a", "type": "function",
                        "function": {"name": "doc_nhiet_do", "arguments": "{\"phong\":\"khach\"}"}});
                    let b = json!({"id": "b", "type": "function",
                        "function": {"name": "doc_nhiet_do", "arguments": "{\"phong\":\"ngu\"}"}});
                    if stream {
                        let mut luong = Vec::new();
                        for (i, mut goi) in [a, b].into_iter().enumerate() {
                            goi["index"] = json!(i);
                            let khuc = json!({"choices": [{"index": 0, "delta": {"tool_calls": [goi]}}]});
                            luong.push(format!("data: {khuc}\n\n").into_bytes());
                        }
                        let cuoi = json!({"choices": [{"index": 0, "delta": {}, "finish_reason": ly_do}]});
                        luong.push(format!("data: {cuoi}\n\n").into_bytes());
                        luong.push(b"data: [DONE]\n\n".to_vec());
                        return Ok(PhanHoiChat::Sse(luong));
                    }
                    let v = json!({"choices": [{"index": 0, "message": {
                        "role": "assistant", "content": null, "tool_calls": [a, b]
                    }, "finish_reason": ly_do}]});
                    return Ok(PhanHoiChat::Json(v.to_string().into_bytes()));
                }
                let goi = json!({"id": "a", "type": "function",
                    "function": {"name": "doc_nhiet_do", "arguments": ""}});
                if stream {
                    let mut goi = goi;
                    goi["index"] = json!(0);
                    let dau = json!({"choices": [{"index": 0, "delta": {
                        "role": "assistant", "tool_calls": [goi]
                    }}]});
                    let cuoi = json!({"choices": [{"index": 0, "delta": {}, "finish_reason": ly_do}]});
                    return Ok(PhanHoiChat::Sse(vec![
                        format!("data: {dau}\n\n").into_bytes(),
                        format!("data: {cuoi}\n\n").into_bytes(),
                        b"data: [DONE]\n\n".to_vec(),
                    ]));
                }
                let v = json!({"choices": [{"index": 0, "message": {
                    "role": "assistant", "content": null, "tool_calls": [goi]
                }, "finish_reason": ly_do}]});
                return Ok(PhanHoiChat::Json(v.to_string().into_bytes()));
            }
            let v = json!({"choices": [{"index": 0, "message": {
                "role": "assistant", "content": "Đã nhận"
            }, "finish_reason": "stop"}]});
            Ok(PhanHoiChat::Json(v.to_string().into_bytes()))
        })
    }
}

#[tokio::test]
async fn ollama_ket_qua_cung_ten_can_ma_loi_goi() {
    let tam = Tam::tao(&[]);
    let st = tam.trang_thai();
    let nguon = Arc::new(NguonChatGia::default());
    st.nha_cung_cap.dang_ky(nguon.clone());
    let mut yc = json!({"model": "chatgia/m", "stream": false, "messages": [
        {"role": "user", "content": "Đọc nhiệt độ"},
        {"role": "assistant", "tool_calls": [
            {"id": "a", "function": {"name": "doc_nhiet_do", "arguments": {"phong": "khach"}}},
            {"id": "b", "function": {"name": "doc_nhiet_do", "arguments": {"phong": "ngu"}}}
        ]},
        {"role": "tool", "tool_name": "doc_nhiet_do", "content": "24"},
        {"role": "tool", "tool_name": "doc_nhiet_do", "content": "28"}
    ]});
    let (ma, v) = qt(&st, "POST", "/api/chat", yc.clone()).await;
    assert_eq!(ma, 400, "{v}");
    assert_eq!(v["error"], "Nhiều lời gọi công cụ cùng khớp, cần «tool_call_id»");
    yc["messages"][2]["tool_call_id"] = json!("c");
    let (ma, v) = qt(&st, "POST", "/api/chat", yc.clone()).await;
    assert_eq!(ma, 400, "{v}");
    assert_eq!(v["error"], "Kết quả công cụ không khớp lời gọi");
    assert!(nguon.da_nhan.lock().expect("khoá").is_empty());

    yc["messages"][2]["tool_call_id"] = json!("b");
    let (ma, v) = qt(&st, "POST", "/api/chat", yc).await;
    assert_eq!(ma, 200, "{v}");
    let ds = nguon.da_nhan.lock().expect("khoá");
    assert_eq!(ds.len(), 1);
    let tin = &ds[0]["messages"];
    assert_eq!(tin[2]["tool_call_id"], "b");
    assert_eq!(tin[2]["content"], "24");
    assert_eq!(tin[3]["tool_call_id"], "a");
    assert_eq!(tin[3]["content"], "28");
}

#[tokio::test]
async fn ollama_chi_phat_loi_goi_da_hoan_tat_qua_api_chat() {
    use axum::body::{Body, to_bytes};
    use axum::http::Request;
    use tower::ServiceExt;

    let tam = Tam::tao(&[]);
    let khach = khoa_khach(&tam);
    tam.ghi("khoa_khach.json", &{
        let mut k: Value = serde_json::from_str(&tam.doc("khoa_khach.json")).expect("JSON");
        k["khoa"][0]["pham_vi"] = json!(["chat"]);
        k
    });
    let st = tam.trang_thai();
    let app = may_chu::tao_router(st.clone());
    for ly_do in ["length", "content_filter", "tool_calls"] {
        let nguon = Arc::new(NguonChatGia {
            ly_do: Some(ly_do),
            ..Default::default()
        });
        st.nha_cung_cap.dang_ky(nguon.clone());
        for stream in [false, true] {
            let yc = json!({"model": "chatgia/m", "stream": stream,
                "messages": [{"role": "user", "content": "Đọc nhiệt độ"}],
                "tools": [{"type": "function", "function": {"name": "doc_nhiet_do"}}]});
            let req = Request::post("/api/chat")
                .header("authorization", format!("Bearer {khach}"))
                .header("content-type", "application/json")
                .body(Body::from(yc.to_string())).expect("yêu cầu");
            let resp = app.clone().oneshot(req).await.expect("phản hồi");
            assert_eq!(resp.status(), 200, "{ly_do} {stream}");
            let ra = to_bytes(resp.into_body(), 1 << 20).await.expect("đọc phản hồi");
            let ds: Vec<Value> = serde_json::Deserializer::from_slice(&ra).into_iter()
                .collect::<Result<_, _>>().expect("JSON hoặc NDJSON");
            if !stream {
                assert_eq!(ds.len(), 1);
            }
            let cuoi = ds.last().expect("dòng cuối");
            assert_eq!(cuoi["done"], true);
            let goi: Vec<_> = ds.iter().filter_map(|v| v["message"].get("tool_calls")).collect();
            if ly_do == "tool_calls" {
                assert_eq!(cuoi["done_reason"], "stop");
                assert_eq!(goi.len(), 1);
                assert_eq!(goi[0].as_array().expect("danh sách lời gọi").len(), 1);
                assert_eq!(goi[0][0]["function"]["name"], "doc_nhiet_do");
                assert_eq!(goi[0][0]["function"]["arguments"], json!({}));
            } else {
                assert_eq!(cuoi["done_reason"], ly_do);
                assert!(goi.is_empty(), "{ly_do} {stream}");
            }
        }
        assert_eq!(nguon.da_nhan.lock().expect("khoá").len(), 2);
    }
}

#[tokio::test]
async fn ollama_khong_phat_loi_goi_xen_ke_chua_duoc_xac_nhan() {
    use axum::body::{Body, to_bytes};
    use axum::http::Request;
    use tower::ServiceExt;

    let tam = Tam::tao(&[]);
    let khach = khoa_khach(&tam);
    tam.ghi("khoa_khach.json", &{
        let mut k: Value = serde_json::from_str(&tam.doc("khoa_khach.json")).expect("JSON");
        k["khoa"][0]["pham_vi"] = json!(["chat"]);
        k
    });
    let st = tam.trang_thai();
    let app = may_chu::tao_router(st.clone());
    for ly_do in ["length", "content_filter"] {
        let nguon = Arc::new(NguonChatGia {
            ly_do: Some(ly_do),
            xen_ke: true,
            ..Default::default()
        });
        st.nha_cung_cap.dang_ky(nguon.clone());
        for stream in [false, true] {
            let yc = json!({"model": "chatgia/m", "stream": stream,
                "messages": [{"role": "user", "content": "Đọc nhiệt độ hai phòng"}],
                "tools": [{"type": "function", "function": {"name": "doc_nhiet_do",
                    "parameters": {"type": "object", "properties": {"phong": {"type": "string"}}}}}]});
            let req = Request::post("/api/chat")
                .header("authorization", format!("Bearer {khach}"))
                .header("content-type", "application/json")
                .body(Body::from(yc.to_string())).expect("yêu cầu");
            let resp = app.clone().oneshot(req).await.expect("phản hồi");
            assert_eq!(resp.status(), 200, "{ly_do} {stream}");
            let ra = to_bytes(resp.into_body(), 1 << 20).await.expect("đọc phản hồi");
            let ds: Vec<Value> = serde_json::Deserializer::from_slice(&ra).into_iter()
                .collect::<Result<_, _>>().expect("JSON hoặc NDJSON");
            if !stream {
                assert_eq!(ds.len(), 1);
            }
            assert!(ds.iter().all(|v| v["message"].get("tool_calls").is_none()), "{ly_do} {stream}");
            let cuoi = ds.last().expect("dòng cuối");
            assert_eq!(cuoi["done"], true);
            assert_eq!(cuoi["done_reason"], ly_do);
        }
        assert_eq!(nguon.da_nhan.lock().expect("khoá").len(), 2);
    }
}

#[tokio::test]
async fn ollama_chuyen_tuy_chon_lay_mau_toi_nguon() {
    let tam = Tam::tao(&[]);
    let st = tam.trang_thai();
    let nguon = Arc::new(NguonChatGia::default());
    st.nha_cung_cap.dang_ky(nguon.clone());
    let mut yc = json!({"model": "chatgia/m", "stream": false,
        "messages": [{"role": "user", "content": "Thử"}]});
    for k in ["top_k", "min_p", "repeat_penalty"] {
        yc["options"] = json!({(k): 1});
        let (ma, v) = qt(&st, "POST", "/api/chat", yc.clone()).await;
        assert_eq!(ma, 400, "{v}");
        assert_eq!(v["error"], format!("Tuyến chat chưa hỗ trợ tuỳ chọn lấy mẫu «{k}»"));
    }
    for sai in [json!({"top_p": "0.8"}), json!({"seed": 1.5}),
        json!({"num_predict": true}), json!({"stop": [1]})] {
        yc["options"] = sai;
        let (ma, v) = qt(&st, "POST", "/api/chat", yc.clone()).await;
        assert_eq!(ma, 400, "{v}");
    }
    assert!(nguon.da_nhan.lock().expect("khoá").is_empty());

    yc["options"] = json!({"temperature": 0.2, "top_p": 0.8, "frequency_penalty": 0.3,
        "presence_penalty": 0.4, "num_predict": 32, "seed": 7, "stop": ["Hết"]});
    let (ma, v) = qt(&st, "POST", "/api/chat", yc.clone()).await;
    assert_eq!(ma, 200, "{v}");
    let ds = nguon.da_nhan.lock().expect("khoá");
    assert_eq!(ds.len(), 1);
    for k in ["temperature", "top_p", "frequency_penalty", "presence_penalty", "seed", "stop"] {
        assert_eq!(ds[0][k], yc["options"][k], "{k}");
    }
    assert_eq!(ds[0]["max_tokens"], 32);
    assert!(ds[0].get("num_predict").is_none());
}

#[tokio::test]
async fn hoi_tinh_trang_ngoi_nha() {
    let tam = Tam::tao(&["nha-tien-ich"]);
    let (st, ..) = chuan_bi(&tam, json!({})).await;
    let (ma, v) = lam(&st, "ngoi_nha", "co_nguoi", json!({})).await;
    assert_eq!(ma, 409, "thiết bị mới phải được quản trị xác nhận: {v}");
    qt(&st, "POST", "/api/thiet-bi/nhatienich.ngoi_nha/xac-nhan", json!({})).await;
    let (_, v) = lam(&st, "ngoi_nha", "co_nguoi", json!({})).await;
    assert_eq!(v["ket_qua"], "co", "{v}");
    let (_, v) = lam(&st, "ngoi_nha", "mat_ket_noi", json!({})).await;
    assert_eq!((v["so_thiet_bi_mat"].as_u64(), v["theo_module"][0]["tong"].as_u64()), (Some(1), Some(5)), "{v}");
    for (id, can) in [("gia.hong", "thiet_bi_mat"), ("gia.den", "van_ket_noi"), ("gia.khong", "khong_con")] {
        let (_, v) = lam(&st, "ngoi_nha", "chan_doan", json!({"thiet_bi": id})).await;
        assert_eq!(v["nguyen_nhan"], can, "{v}");
    }
}

#[tokio::test]
async fn bo_luu_dien_kiem_luc_cai_va_bao_khi_pin_yeu() {
    let tam = Tam::tao(&["nha-tien-ich"]);
    let dien = Arc::new(Mutex::new("OL"));
    let may = may_nut(dien.clone()).await;
    let (st, _, kenh) = chuan_bi(&tam, json!({"nut": format!("ups@{may}")})).await;
    khai_noi_nhan(&st).await;
    for sai in [format!("khac@{may}"), "ups".into(), "ups@8.8.8.8".into(), "ups@localhost".into(), format!("u\nx@{may}")] {
        let (ma, v) = qt(&st, "POST", "/api/modules/nha-tien-ich/cai", json!({"cau_hinh": {"nut": sai}})).await;
        assert_eq!(ma, 400, "{sai}: {v}");
    }
    assert_eq!(qt(&st, "POST", "/api/modules/nha-tien-ich/cai", json!({"cau_hinh": {"hang_rao_bat": "0"}})).await.0, 400);

    *dien.lock().expect("khoá") = "OB LB";
    tokio::time::timeout(Duration::from_secs(15), async {
        while kenh.tin.lock().expect("khoá").len() < 2 {
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    })
    .await
    .expect("phải báo mất điện");
    let tin = kenh.tin.lock().expect("khoá").clone();
    assert!(tin[0].contains("Mất điện") && tin[1].contains("sắp cạn"), "{tin:?}");
    let (_, v) = qt(&st, "GET", "/api/thiet-bi/nhatienich.dien", Value::Null).await;
    assert!(v.to_string().contains("đang chạy pin, pin yếu, pin còn 70%"), "{v}");
}
