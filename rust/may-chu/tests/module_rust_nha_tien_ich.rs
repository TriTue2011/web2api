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
    vang: AtomicBool,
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
                if id == "gia.co_nguoi" && self.vang.load(Ordering::SeqCst) {
                    return (id, json!({"gia_tri": "off", "hop_le": true, "mat_ket_noi": false}));
                }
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
    /// Cho gửi chừng này tin rồi mới báo lỗi, để dựng lượt gửi thành công một phần.
    hong_sau: Mutex<Option<usize>>,
    giu_tin: AtomicBool,
    da_vao: tokio::sync::Notify,
    cho_gui: tokio::sync::Notify,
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
            {
                let mut con = self.hong_sau.lock().expect("khoá");
                if let Some(n) = *con {
                    if n == 0 {
                        return Err("mất mạng giữa chừng".into());
                    }
                    *con = Some(n - 1);
                }
            }
            if self.giu_tin.swap(false, Ordering::SeqCst) {
                self.da_vao.notify_one();
                self.cho_gui.notified().await;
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
        ("ngoi_nha", "pin", json!({})),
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
async fn het_thi_huy_dung_tin_dang_cho() {
    let tam = Tam::tao(&["nha-tien-ich"]);
    let (st, _, kenh) = chuan_bi(&tam, json!({})).await;
    khai_noi_nhan(&st).await;
    kenh.hong.store(true, Ordering::SeqCst);
    let mut tin = json!({"thiet_bi": "Bếp", "loai": "rò nước", "muc_do": "cao", "noi_dung": "Sàn ướt"});
    assert_eq!(lam(&st, "canh_bao", "gui", tin.clone()).await.1["trang_thai"], "cho_gui");
    tin["loai"] = json!("nóng");
    tin["noi_dung"] = json!("Nhiệt độ cao");
    assert_eq!(lam(&st, "canh_bao", "gui", tin.clone()).await.1["trang_thai"], "cho_gui");
    let (_, v) = lam(&st, "canh_bao", "het", json!({"thiet_bi": "Bếp", "loai": "rò nước"})).await;
    assert_eq!(v["dang_bao_truoc_do"], true);
    let (_, v) = lam(&st, "canh_bao", "lich_su", json!({})).await;
    assert_eq!(v["lich_su"][0]["cho_gui"], true);
    assert_eq!(v["lich_su"][1]["cho_gui"], false);
    kenh.hong.store(false, Ordering::SeqCst);
    tin["loai"] = json!("khói");
    tin["noi_dung"] = json!("Có khói");
    assert_eq!(lam(&st, "canh_bao", "gui", tin).await.1["trang_thai"], "da_gui");
    assert_eq!(*kenh.tin.lock().expect("khoá"), ["⚠️ Bếp: Nhiệt độ cao", "⚠️ Bếp: Có khói"]);
}

#[tokio::test]
async fn het_huy_tin_phia_sau_khi_tin_dau_dang_cho_xac_nhan() {
    let tam = Tam::tao(&["nha-tien-ich"]);
    let (st, _, kenh) = chuan_bi(&tam, json!({})).await;
    khai_noi_nhan(&st).await;
    kenh.hong.store(true, Ordering::SeqCst);
    let tin = |loai: &str| json!({"thiet_bi": "Bếp", "loai": loai, "muc_do": "cao", "noi_dung": loai});
    for loai in ["nóng", "rò nước"] {
        assert_eq!(lam(&st, "canh_bao", "gui", tin(loai)).await.1["trang_thai"], "cho_gui");
    }
    kenh.giu_tin.store(true, Ordering::SeqCst);
    kenh.hong.store(false, Ordering::SeqCst);
    let gui = lam(&st, "canh_bao", "gui", tin("khói"));
    tokio::pin!(gui);
    tokio::select! {
        _ = kenh.da_vao.notified() => {}
        v = &mut gui => panic!("chưa xác nhận tin đầu: {v:?}"),
        _ = tokio::time::sleep(Duration::from_secs(5)) => panic!("chưa bắt đầu gửi"),
    }
    let het = lam(&st, "canh_bao", "het", json!({"thiet_bi": "Bếp", "loai": "rò nước"}));
    let (ma, v) = tokio::time::timeout(Duration::from_secs(2), het).await.expect("hết cảnh báo không phải đợi kênh gửi");
    assert_eq!(ma, 200, "{v}");
    assert_eq!(v["dang_bao_truoc_do"], true);
    kenh.cho_gui.notify_one();
    assert_eq!(gui.await.1["trang_thai"], "da_gui");
    assert_eq!(*kenh.tin.lock().expect("khoá"), ["⚠️ Bếp: nóng", "⚠️ Bếp: khói"]);
}

#[tokio::test]
async fn huy_chinh_tin_dang_cho_khong_bao_da_gui() {
    let tam = Tam::tao(&["nha-tien-ich"]);
    let (st, _, kenh) = chuan_bi(&tam, json!({})).await;
    khai_noi_nhan(&st).await;
    let tin = |loai: &str| json!({"thiet_bi": "Bếp", "loai": loai, "muc_do": "cao", "noi_dung": loai});
    kenh.hong.store(true, Ordering::SeqCst);
    assert_eq!(lam(&st, "canh_bao", "gui", tin("nóng")).await.1["trang_thai"], "cho_gui");
    kenh.giu_tin.store(true, Ordering::SeqCst);
    kenh.hong.store(false, Ordering::SeqCst);
    let gui = lam(&st, "canh_bao", "gui", tin("rò nước"));
    tokio::pin!(gui);
    tokio::select! {
        _ = kenh.da_vao.notified() => {}
        v = &mut gui => panic!("chưa xác nhận tin đầu: {v:?}"),
        _ = tokio::time::sleep(Duration::from_secs(5)) => panic!("chưa bắt đầu gửi"),
    }
    let het = lam(&st, "canh_bao", "het", json!({"thiet_bi": "Bếp", "loai": "rò nước"}));
    let (ma, v) = tokio::time::timeout(Duration::from_secs(2), het).await.expect("không đợi kênh gửi");
    assert_eq!(ma, 200, "{v}");
    assert_eq!(v["dang_bao_truoc_do"], true);
    kenh.cho_gui.notify_one();
    let (ma, v) = gui.await;
    assert_eq!((ma, v["trang_thai"].as_str()), (200, Some("da_huy")), "{v}");
    assert_eq!(*kenh.tin.lock().expect("khoá"), ["⚠️ Bếp: nóng"]);
}

#[tokio::test]
async fn xac_nhan_tin_cu_khong_xoa_tin_bao_lai_giong_het() {
    let tam = Tam::tao(&["nha-tien-ich"]);
    let (st, _, kenh) = chuan_bi(&tam, json!({})).await;
    khai_noi_nhan(&st).await;
    let tin = json!({"thiet_bi": "Bếp", "loai": "nóng", "muc_do": "cao", "noi_dung": "Nóng"});
    kenh.giu_tin.store(true, Ordering::SeqCst);
    let cu = lam(&st, "canh_bao", "gui", tin.clone());
    tokio::pin!(cu);
    tokio::select! {
        _ = kenh.da_vao.notified() => {}
        v = &mut cu => panic!("chưa xác nhận tin cũ: {v:?}"),
        _ = tokio::time::sleep(Duration::from_secs(5)) => panic!("chưa bắt đầu gửi"),
    }
    let (_, v) = lam(&st, "canh_bao", "het", json!({"thiet_bi": "Bếp", "loai": "nóng"})).await;
    assert_eq!(v["dang_bao_truoc_do"], true);
    let moi = lam(&st, "canh_bao", "gui", tin);
    tokio::pin!(moi);
    tokio::select! {
        v = &mut moi => panic!("tin mới phải đợi kênh: {v:?}"),
        _ = async {
            loop {
                let (_, v) = lam(&st, "canh_bao", "lich_su", json!({})).await;
                if v["lich_su"].as_array().is_some_and(|ds| ds.len() == 2) {
                    break;
                }
                tokio::task::yield_now().await;
            }
        } => {}
        _ = tokio::time::sleep(Duration::from_secs(5)) => panic!("chưa xếp tin mới"),
    }
    kenh.cho_gui.notify_one();
    let (cu, moi) = tokio::join!(cu, moi);
    assert_eq!(cu.1["trang_thai"], "da_gui");
    assert_eq!(moi.1["trang_thai"], "da_gui");
    assert_eq!(*kenh.tin.lock().expect("khoá"), ["⚠️ Bếp: Nóng", "⚠️ Bếp: Nóng"]);
}

#[tokio::test]
async fn het_khong_kich_hoat_gui_cac_tin_khac() {
    let tam = Tam::tao(&["nha-tien-ich"]);
    let (st, _, kenh) = chuan_bi(&tam, json!({})).await;
    khai_noi_nhan(&st).await;
    kenh.hong.store(true, Ordering::SeqCst);
    for loai in ["nóng", "rò nước"] {
        let tin = json!({"thiet_bi": "Bếp", "loai": loai, "muc_do": "cao", "noi_dung": loai});
        assert_eq!(lam(&st, "canh_bao", "gui", tin).await.1["trang_thai"], "cho_gui");
    }
    kenh.hong.store(false, Ordering::SeqCst);
    let (_, v) = lam(&st, "canh_bao", "het", json!({"thiet_bi": "Bếp", "loai": "rò nước"})).await;
    assert_eq!(v["dang_bao_truoc_do"], true);
    assert!(kenh.tin.lock().expect("khoá").is_empty());
    let (_, v) = lam(&st, "canh_bao", "lich_su", json!({})).await;
    assert_eq!(v["lich_su"][0]["cho_gui"], false);
    assert_eq!(v["lich_su"][1]["cho_gui"], true);
}

/// Máy chủ chỉ cho gửi 20 tin mỗi phút, bài dọn hết hàng 50 tin thì chờ rất lâu. Trần đọc từ biến môi trường nên chạy lại đúng
/// bài này ở tiến trình con; `true` khi đang ở tiến trình con.
fn tran_tin_cao(bai: &str) -> bool {
    const BIEN: &str = "WEB2API_GUI_TIN_PHUT";
    if std::env::var_os(BIEN).is_some() {
        return true;
    }
    let ket = std::process::Command::new(std::env::current_exe().expect("tệp thử")).args([bai, "--exact", "--nocapture"]).env(BIEN, "1000").status();
    assert!(ket.expect("chạy lại bài thử").success(), "{bai} hỏng ở tiến trình con, xem lỗi phía trên");
    false
}

async fn lap_day_hang_doi(st: &AppState, kenh: &Kenh) {
    khai_noi_nhan(st).await;
    kenh.hong.store(true, Ordering::SeqCst);
    for i in 0..50 {
        let muc = if i == 0 { "khan_cap" } else { "thap" };
        let tin = json!({"thiet_bi": "Cảm biến", "loai": format!("thử {i}"), "muc_do": muc, "noi_dung": format!("Tin {i}")});
        let (ma, v) = lam(st, "canh_bao", "gui", tin).await;
        assert_eq!((ma, v["trang_thai"].as_str()), (200, Some("cho_gui")), "{v}");
    }
}

#[tokio::test]
async fn hang_doi_day_bao_loi_va_khong_mat_tin_dau() {
    if !tran_tin_cao("hang_doi_day_bao_loi_va_khong_mat_tin_dau") {
        return;
    }
    let tam = Tam::tao(&["nha-tien-ich"]);
    let (st, _, kenh) = chuan_bi(&tam, json!({})).await;
    lap_day_hang_doi(&st, &kenh).await;
    let tin = json!({"thiet_bi": "Cảm biến", "loai": "thử 50", "muc_do": "thap", "noi_dung": "Tin 50"});
    let (ma, v) = lam(&st, "canh_bao", "gui", tin.clone()).await;
    assert!(ma == 502 && v.to_string().contains("đã đầy"), "{ma}: {v}");
    let (_, v) = lam(&st, "canh_bao", "dang_bao", json!({})).await;
    assert_eq!(v["dang_bao"].as_array().map(Vec::len), Some(50));
    let (_, v) = lam(&st, "canh_bao", "het", json!({"thiet_bi": "Cảm biến", "loai": "thử 49"})).await;
    assert_eq!(v["dang_bao_truoc_do"], true);
    kenh.hong.store(false, Ordering::SeqCst);
    assert_eq!(lam(&st, "canh_bao", "gui", tin).await.1["trang_thai"], "da_gui");
    let ds = kenh.tin.lock().expect("khoá");
    assert_eq!(ds.len(), 50);
    // Gửi chậm thì tin có thêm nhãn gửi trễ.
    assert!(ds[0].starts_with("🚨 Cảm biến: Tin 0"), "{}", ds[0]);
    assert!(ds[49].starts_with("ℹ️ Cảm biến: Tin 50"), "{}", ds[49]);
}

#[tokio::test]
async fn hang_doi_day_tu_choi_tin_thuong_nhung_nhan_tin_khan_cap() {
    if !tran_tin_cao("hang_doi_day_tu_choi_tin_thuong_nhung_nhan_tin_khan_cap") {
        return;
    }
    let tam = Tam::tao(&["nha-tien-ich"]);
    let (st, _, kenh) = chuan_bi(&tam, json!({})).await;
    lap_day_hang_doi(&st, &kenh).await;
    let (_, truoc) = lam(&st, "canh_bao", "lich_su", json!({})).await;
    let (_, dang_bao) = lam(&st, "canh_bao", "dang_bao", json!({})).await;
    assert!(truoc["lich_su"].as_array().is_some_and(|ds| ds.len() == 50 && ds.iter().all(|t| t["cho_gui"] == true)));
    // Tin thường không được đẩy tin đã hẹn gửi: từ chối, không đổi gì.
    let thuong = json!({"thiet_bi": "Bếp", "loai": "quạt", "muc_do": "thap", "noi_dung": "Quạt bụi"});
    let (ma, v) = lam(&st, "canh_bao", "gui", thuong).await;
    assert!(ma == 502 && v.to_string().contains("đã đầy"), "{ma}: {v}");
    assert_eq!(lam(&st, "canh_bao", "lich_su", json!({})).await.1, truoc);
    assert_eq!(lam(&st, "canh_bao", "dang_bao", json!({})).await.1, dang_bao);
    // Báo khói thì phải vào được dù kênh đang hỏng: tin thường cũ nhất nhường chỗ, tin khẩn cũ giữ nguyên.
    let khoi = |loai: &str, chu: &str| json!({"thiet_bi": "Bếp", "loai": loai, "muc_do": "khan_cap", "noi_dung": chu});
    let (ma, v) = lam(&st, "canh_bao", "gui", khoi("khói", "Có khói")).await;
    assert!(!v.to_string().contains("đã đầy"), "{ma}: {v}");
    assert!(kenh.tin.lock().expect("khoá").is_empty());

    kenh.hong.store(false, Ordering::SeqCst);
    assert_eq!(lam(&st, "canh_bao", "gui", khoi("lửa", "Có lửa")).await.1["trang_thai"], "da_gui");
    let ds = kenh.tin.lock().expect("khoá");
    assert_eq!(ds.len(), 50);
    for (vi_tri, i) in (0..50).filter(|i| ![1, 2].contains(i)).enumerate() {
        let dau = if i == 0 { "🚨" } else { "ℹ️" };
        assert_eq!(ds[vi_tri].split(" (tin lúc ").next().unwrap(), format!("{dau} Cảm biến: Tin {i}"));
    }
    assert!(ds[48].starts_with("🚨 Bếp: Có khói") && ds[49].starts_with("🚨 Bếp: Có lửa"), "{} | {}", ds[48], ds[49]);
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

struct NguonHong;

impl NguonThucThe for NguonHong {
    fn id(&self) -> &str {
        "nguon-hong"
    }
    fn tien_to(&self) -> &str {
        "nguonhong"
    }
    fn thuc_the(&self) -> BoxFuture<'_, Result<Vec<Value>, String>> {
        Box::pin(async { Err("Không trả lời.".into()) })
    }
    fn trang_thai(&self, _: Vec<String>) -> BoxFuture<'_, Result<BTreeMap<String, Value>, String>> {
        Box::pin(async { Err("Không trả lời.".into()) })
    }
    fn thuc_hien(&self, _: String, _: String, _: Map<String, Value>) -> BoxFuture<'_, Result<Value, String>> {
        Box::pin(async { Err("Không trả lời.".into()) })
    }
}

#[tokio::test]
async fn thieu_module_khong_ket_luan_vang_nha() {
    let tam = Tam::tao(&["nha-tien-ich"]);
    let (st, nha, _) = chuan_bi(&tam, json!({})).await;
    assert_eq!(qt(&st, "POST", "/api/thiet-bi/nhatienich.ngoi_nha/xac-nhan", json!({})).await.0, 200);
    nha.vang.store(true, Ordering::SeqCst);
    assert_eq!(lam(&st, "ngoi_nha", "co_nguoi", json!({})).await.1["ket_qua"], "vang");
    st.quan_tri.thiet_bi.dang_ky_nguon(Arc::new(NguonHong));
    let (ma, v) = lam(&st, "ngoi_nha", "mat_ket_noi", json!({})).await;
    assert_eq!(ma, 200, "{v}");
    assert!(v["module_khong_tra_loi"].as_array().is_some_and(|ds| !ds.is_empty()), "{v}");
    let (ma, v) = lam(&st, "ngoi_nha", "co_nguoi", json!({})).await;
    assert_eq!((ma, v["ket_qua"].as_str()), (200, Some("khong_ro")), "{v}");
    nha.vang.store(false, Ordering::SeqCst);
    assert_eq!(lam(&st, "ngoi_nha", "co_nguoi", json!({})).await.1["ket_qua"], "co");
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

#[tokio::test]
async fn bo_luu_dien_bao_loi_kho_va_thu_lai_su_kien_chua_luu() {
    if !tran_tin_cao("bo_luu_dien_bao_loi_kho_va_thu_lai_su_kien_chua_luu") {
        return;
    }
    let tam = Tam::tao(&["nha-tien-ich"]);
    let dien = Arc::new(Mutex::new("OL"));
    let may = may_nut(dien.clone()).await;
    let (st, _, kenh) = chuan_bi(&tam, json!({"nut": format!("ups@{may}")})).await;
    lap_day_hang_doi(&st, &kenh).await;
    *dien.lock().expect("khoá") = "OB LB";
    let duong = "/api/modules/nha-tien-ich/suc-khoe";
    tokio::time::timeout(Duration::from_secs(15), async {
        loop {
            let (_, v) = qt(&st, "GET", duong, Value::Null).await;
            if v["ok"] == false && v.to_string().contains("chưa lưu được") && v.to_string().contains("còn 2 tin chờ lưu") {
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    }).await.expect("phải báo lỗi lưu tin dù kho vẫn đọc được");
    let (ma, v) = qt(&st, "GET", "/api/thiet-bi/nhatienich.dien", Value::Null).await;
    assert_eq!(ma, 200, "{v}");
    assert!(v.to_string().contains("đang chạy pin, pin yếu, pin còn 70%"), "{v}");
    assert!(!v.to_string().contains("Không đọc được bộ lưu điện"), "{v}");
    let (_, v) = lam(&st, "canh_bao", "lich_su", json!({})).await;
    assert!(v["lich_su"].as_array().is_some_and(|ds| ds.len() == 50 && ds.iter().all(|t| t["cho_gui"] == true)));
    *dien.lock().expect("khoá") = "OL";
    // Một chỗ chưa đủ cho cả hai tin UPS.
    let (_, v) = lam(&st, "canh_bao", "het", json!({"thiet_bi": "Cảm biến", "loai": "thử 49"})).await;
    assert_eq!(v["dang_bao_truoc_do"], true);
    cho_mau_dien_ve(&st).await;
    assert_eq!(qt(&st, "GET", duong, Value::Null).await.1["ok"], false);
    let (_, v) = lam(&st, "canh_bao", "lich_su", json!({})).await;
    assert!(!v.to_string().contains("Mất điện") && !v.to_string().contains("sắp cạn"), "{v}");
    // Huỷ xong mới mở kênh, để nền không gửi tin 48 trước khi huỷ.
    let (_, v) = lam(&st, "canh_bao", "het", json!({"thiet_bi": "Cảm biến", "loai": "thử 48"})).await;
    assert_eq!(v["dang_bao_truoc_do"], true);
    kenh.hong.store(false, Ordering::SeqCst);
    cho_tin_bo_luu_dien(&st, &kenh).await;
    let ds = kenh.tin.lock().expect("khoá");
    for i in 0..48 {
        assert!(ds[i].starts_with(&format!("{} Cảm biến: Tin {i}", if i == 0 { "🚨" } else { "ℹ️" })));
    }
    assert!(ds[48].contains("Mất điện") && ds[49].contains("sắp cạn"));
}

#[test]
fn bo_luu_dien_khoi_dong_lai_khi_hang_day_van_con_ca_lo() {
    if !tran_tin_cao("bo_luu_dien_khoi_dong_lai_khi_hang_day_van_con_ca_lo") {
        return;
    }
    let tam = Tam::tao(&["nha-tien-ich"]);
    let chay = || tokio::runtime::Builder::new_current_thread().enable_all().build().expect("tạo máy chạy");
    // Dừng hẳn vòng nền cũ sau khi điện đã về, trước khi hàng có chỗ.
    chay().block_on(async {
        let dien = Arc::new(Mutex::new("OL"));
        let may = may_nut(dien.clone()).await;
        let (st, _, kenh) = chuan_bi(&tam, json!({"nut": format!("ups@{may}")})).await;
        lap_day_hang_doi(&st, &kenh).await;
        *dien.lock().expect("khoá") = "OB LB";
        let duong = "/api/modules/nha-tien-ich/suc-khoe";
        tokio::time::timeout(Duration::from_secs(15), async {
            loop {
                let (_, v) = qt(&st, "GET", duong, Value::Null).await;
                if v["ok"] == false && v.to_string().contains("còn 2 tin chờ lưu") {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
        }).await.expect("phải nhận lô mất điện");
        *dien.lock().expect("khoá") = "OL";
        cho_mau_dien_ve(&st).await;
        let (_, v) = qt(&st, "GET", duong, Value::Null).await;
        assert!(v["ok"] == false && v.to_string().contains("còn 3 tin chờ lưu"), "{v}");
        assert!(kenh.tin.lock().expect("khoá").is_empty());
    });
    chay().block_on(async {
        let may = may_nut(Arc::new(Mutex::new("OL"))).await;
        let (st, _, kenh) = chuan_bi(&tam, json!({"nut": format!("ups@{may}")})).await;
        tokio::time::timeout(Duration::from_secs(20), async {
            loop {
                if kenh.tin.lock().expect("khoá").len() >= 53 {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
        }).await.expect("phải gửi lại cả lô mất điện và điện về sau khởi động");
        let ds = kenh.tin.lock().expect("khoá");
        assert_eq!(ds.len(), 53);
        assert!(ds[0].starts_with("🚨 Cảm biến: Tin 0"));
        assert!(ds[49].starts_with("ℹ️ Cảm biến: Tin 49"));
        assert!(ds[50].contains("Mất điện"));
        assert!(ds[51].contains("sắp cạn"));
        assert!(!ds[52].contains("Cảm biến:") && !ds[52].contains("Mất điện") && !ds[52].contains("sắp cạn"));
    });
}

#[tokio::test]
async fn bo_luu_dien_gui_mot_phan_thi_luu_lo_va_thu_lai() {
    if !tran_tin_cao("bo_luu_dien_gui_mot_phan_thi_luu_lo_va_thu_lai") {
        return;
    }
    let tam = Tam::tao(&["nha-tien-ich"]);
    let dien = Arc::new(Mutex::new("OL"));
    let may = may_nut(dien.clone()).await;
    let (st, _, kenh) = chuan_bi(&tam, json!({"nut": format!("ups@{may}")})).await;
    lap_day_hang_doi(&st, &kenh).await;
    *dien.lock().expect("khoá") = "OB LB";
    let duong = "/api/modules/nha-tien-ich/suc-khoe";
    tokio::time::timeout(Duration::from_secs(15), async {
        loop {
            let (_, v) = qt(&st, "GET", duong, Value::Null).await;
            if v["ok"] == false && v.to_string().contains("chưa lưu được") && v.to_string().contains("còn 2 tin chờ lưu") {
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    }).await.expect("phải báo lỗi lưu tin khi hàng đầy");
    *dien.lock().expect("khoá") = "OL";
    let (_, v) = lam(&st, "canh_bao", "het", json!({"thiet_bi": "Cảm biến", "loai": "thử 49"})).await;
    assert_eq!(v["dang_bao_truoc_do"], true);
    cho_mau_dien_ve(&st).await;
    // Huỷ đủ chỗ cho cả lô mất điện rồi mới mở kênh; kênh chỉ gửi được 5 tin đầu.
    let (_, v) = lam(&st, "canh_bao", "het", json!({"thiet_bi": "Cảm biến", "loai": "thử 48"})).await;
    assert_eq!(v["dang_bao_truoc_do"], true);
    *kenh.hong_sau.lock().expect("khoá") = Some(5);
    kenh.hong.store(false, Ordering::SeqCst);
    tokio::time::timeout(Duration::from_secs(15), async {
        loop {
            let da_gui = kenh.tin.lock().expect("khoá").len() == 5;
            if da_gui && qt(&st, "GET", duong, Value::Null).await.1["ok"] == true {
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    }).await.expect("gửi một phần xong phải lưu được lô điện về và hết lỗi kho");
    *kenh.hong_sau.lock().expect("khoá") = None;
    cho_tin_bo_luu_dien(&st, &kenh).await;
    let ds = kenh.tin.lock().expect("khoá");
    assert!(ds[48].contains("Mất điện") && ds[49].contains("sắp cạn"), "{ds:?}");
}

#[tokio::test]
async fn bo_luu_dien_giu_du_cac_lan_chuyen_khi_kho_con_day() {
    if !tran_tin_cao("bo_luu_dien_giu_du_cac_lan_chuyen_khi_kho_con_day") {
        return;
    }
    let tam = Tam::tao(&["nha-tien-ich"]);
    let dien = Arc::new(Mutex::new("OL"));
    let may = may_nut(dien.clone()).await;
    let (st, _, kenh) = chuan_bi(&tam, json!({"nut": format!("ups@{may}")})).await;
    lap_day_hang_doi(&st, &kenh).await;
    let suc_khoe = "/api/modules/nha-tien-ich/suc-khoe";
    for lan in 0..2 {
        *dien.lock().expect("khoá") = "OB LB";
        tokio::time::timeout(Duration::from_secs(15), async {
            loop {
                let (_, v) = qt(&st, "GET", "/api/thiet-bi/nhatienich.dien", Value::Null).await;
                if v.to_string().contains("đang chạy pin, pin yếu") {
                    let (_, sk) = qt(&st, "GET", suc_khoe, Value::Null).await;
                    let so_tin = if lan == 0 { 2 } else { 5 };
                    if sk.to_string().contains(&format!("còn {so_tin} tin chờ lưu")) {
                        break;
                    }
                }
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
        }).await.expect("phải nhận mẫu mất điện");
        let (_, v) = qt(&st, "GET", suc_khoe, Value::Null).await;
        assert!(v["ok"] == false && v.to_string().contains("chưa lưu được"), "{v}");
        if lan == 0 {
            *dien.lock().expect("khoá") = "OL";
            cho_mau_dien_ve(&st).await;
            assert_eq!(qt(&st, "GET", suc_khoe, Value::Null).await.1["ok"], false);
        }
    }
    for i in 44..50 {
        let (_, v) = lam(&st, "canh_bao", "het", json!({"thiet_bi": "Cảm biến", "loai": format!("thử {i}")})).await;
        assert_eq!(v["dang_bao_truoc_do"], true);
    }
    kenh.hong.store(false, Ordering::SeqCst);
    tokio::time::timeout(Duration::from_secs(20), async {
        loop {
            let du = kenh.tin.lock().expect("khoá").iter().filter(|t| t.contains("Mất điện")).count() == 2;
            if du && qt(&st, "GET", suc_khoe, Value::Null).await.1["ok"] == true {
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    }).await.expect("phải giữ cả hai lần mất điện và lần điện về ở giữa");
    let ds = kenh.tin.lock().expect("khoá");
    let mat: Vec<_> = ds.iter().enumerate().filter(|(_, t)| t.contains("Mất điện")).map(|(i, _)| i).collect();
    assert_eq!(mat.len(), 2);
    assert_eq!(mat[0], 44);
    assert!(ds[mat[0] + 1].contains("sắp cạn"));
    assert!(mat[1] > mat[0] + 2, "thiếu tin điện về giữa hai lần mất điện");
    assert!(ds[mat[1] + 1].contains("sắp cạn"));
}

async fn cho_mau_dien_ve(st: &AppState) {
    tokio::time::timeout(Duration::from_secs(15), async {
        loop {
            let (ma, v) = qt(st, "GET", "/api/thiet-bi/nhatienich.dien", Value::Null).await;
            let chu = v.to_string();
            if ma == 200 && chu.contains("pin còn 70%") && !chu.contains("đang chạy pin") {
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    }).await.expect("phải đọc được mẫu điện về dù lô cũ chưa lưu");
}

async fn cho_tin_bo_luu_dien(st: &AppState, kenh: &Kenh) {
    let duong = "/api/modules/nha-tien-ich/suc-khoe";
    let da_nhan = || {
        let ds = kenh.tin.lock().expect("khoá");
        (ds.iter().any(|t| t.contains("Mất điện")), ds.iter().any(|t| t.contains("sắp cạn")))
    };
    let xong = tokio::time::timeout(Duration::from_secs(15), async {
        loop {
            if da_nhan() == (true, true) && qt(st, "GET", duong, Value::Null).await.1["ok"] == true {
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    }).await;
    if xong.is_err() {
        let (_, suc_khoe) = qt(st, "GET", duong, Value::Null).await;
        let (_, v) = lam(st, "canh_bao", "lich_su", json!({})).await;
        let cho = v["lich_su"].as_array().map(|ds| ds.iter().filter(|t| t["cho_gui"] == true).count());
        let (mat_dien, pin_yeu) = da_nhan();
        panic!("phải gửi lại tin mất điện và hết lỗi kho: sức khoẻ={suc_khoe}, tin chờ={cho:?}, mất điện={mat_dien}, pin yếu={pin_yeu}");
    }
}
