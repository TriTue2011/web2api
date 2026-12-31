#![forbid(unsafe_code)]

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::net::{Ipv4Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use axum::Router;
use axum::body::{Body, to_bytes};
use axum::extract::ConnectInfo;
use axum::http::{HeaderMap, Request, StatusCode, header};
use may_chu::crypto::sha256_hex;
use may_chu::quan_tri::cong_cu::{chuan_hoa_ten_openai, lam_sach_luoc_do, sinh_cong_cu};
use may_chu::quan_tri::thiet_bi::{
    BoxFuture, NguonThucThe, RUI_RO_HOP_LE, dong_sse, ly_do_qua_dai, ma_bo_loc, ma_su_kien_hop_le,
    rui_ro_hop_le,
};
use may_chu::xac_thuc::LoaiNguoiGoi;
use may_chu::{AppState, cau_hinh::CauHinh, tao_router};
use serde_json::{Map, Value, json};
use tower::ServiceExt;

const KHOA_QT_GIA: &str = "AIzaSyKIEMNGHIEM-THIETBI-0000000000000001";
const MK_ADMIN: &str = "MatKhauAdminMau-2026";

struct ThuMucTam(PathBuf);

impl ThuMucTam {
    fn tao() -> Self {
        static DEM: AtomicU64 = AtomicU64::new(0_u64);
        let so = DEM.fetch_add(1_u64, Ordering::Relaxed);
        let p = std::env::temp_dir().join(format!(
            "w2a-may-chu-qt-thiet-bi-{}-{so}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&p);
        fs::create_dir_all(&p).unwrap();
        Self(p)
    }
}

impl Drop for ThuMucTam {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn tao_app(du_lieu: &Path, tuy_chon: &[(&str, &str)]) -> (AppState, Router) {
    let cau_hinh = CauHinh::tu_tra_cuu(|ten| {
        if ten == "WEB2API_DATA" {
            return Some(du_lieu.to_string_lossy().into_owned());
        }
        tuy_chon
            .iter()
            .find(|(bien, _)| *bien == ten)
            .map(|(_, v)| (*v).to_owned())
    });
    let state = AppState::moi(cau_hinh).unwrap();
    let app = tao_router(state.clone());
    (state, app)
}

fn yeu_cau(phuong_thuc: &str, duong: &str) -> axum::http::request::Builder {
    Request::builder()
        .method(phuong_thuc)
        .uri(duong)
        .header(header::HOST, "testserver")
        .extension(ConnectInfo(SocketAddr::from((Ipv4Addr::LOCALHOST, 12345_u16))))
}

async fn goi(
    app: &Router,
    yc: axum::http::request::Builder,
    than: Value,
) -> (StatusCode, HeaderMap, Value) {
    let request = yc
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(than.to_string()))
        .unwrap();
    ket_qua_json(app, request).await
}

async fn ket_qua_json(app: &Router, yc: Request<Body>) -> (StatusCode, HeaderMap, Value) {
    let r = app.clone().oneshot(yc).await.unwrap();
    let (dau, than) = r.into_parts();
    let bytes = to_bytes(than, 1024_usize * 1024_usize).await.unwrap();
    let json = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    (dau.status, dau.headers, json)
}

async fn ket_qua_text(app: &Router, yc: Request<Body>) -> (StatusCode, HeaderMap, String) {
    let r = app.clone().oneshot(yc).await.unwrap();
    let (dau, than) = r.into_parts();
    let bytes = to_bytes(than, 1024_usize * 1024_usize).await.unwrap();
    let text = String::from_utf8_lossy(&bytes).into_owned();
    (dau.status, dau.headers, text)
}

/// Đọc khung đầu tiên của luồng SSE rồi đóng thân: luồng thật không tự kết thúc nên
/// không chờ EOF như `ket_qua_text`; đóng thân cũng nhả slot người nghe.
async fn ket_qua_khung_dau(app: &Router, yc: Request<Body>) -> (StatusCode, HeaderMap, String) {
    use axum::body::HttpBody as _;

    let r = app.clone().oneshot(yc).await.unwrap();
    let (dau, mut than) = r.into_parts();
    let khung = tokio::time::timeout(
        std::time::Duration::from_secs(20),
        std::future::poll_fn(|cx| std::pin::Pin::new(&mut than).poll_frame(cx)),
    )
    .await
    .expect("luồng SSE phải gửi khung đầu tiên")
    .expect("luồng SSE không được đóng ngay")
    .unwrap();
    let bytes = khung.into_data().unwrap();
    let text = String::from_utf8_lossy(&bytes).into_owned();
    drop(than);
    (dau.status, dau.headers, text)
}

async fn doc_khung_sse(than: &mut Body) -> Option<String> {
    use axum::body::HttpBody as _;
    use std::pin::Pin;

    let khung = tokio::time::timeout(
        std::time::Duration::from_secs(2),
        std::future::poll_fn(|cx| Pin::new(&mut *than).poll_frame(cx)),
    )
    .await
    .expect("Luồng phải trả khung hoặc đóng khi tới hạn kiểm quyền")?;
    let bytes = khung.unwrap().into_data().unwrap();
    Some(String::from_utf8(bytes.to_vec()).unwrap())
}

#[tokio::test]
async fn sse_giu_nguoi_nghe_den_tran_va_nha_khi_dong_than() {
    let tam = ThuMucTam::tao();
    let (_state, app) = tao_app(&tam.0, &[("WEB2API_ADMIN_KEY", KHOA_QT_GIA)]);
    let mo = || {
        let yc = yeu_cau("GET", "/api/thiet-bi/su-kien")
            .header(header::AUTHORIZATION, format!("Bearer {KHOA_QT_GIA}"))
            .body(Body::empty())
            .unwrap();
        app.clone().oneshot(yc)
    };

    let mut cac_than = Vec::new();
    let r = loop {
        let r = mo().await.unwrap();
        if r.status() == StatusCode::TOO_MANY_REQUESTS {
            break r;
        }
        assert_eq!(r.status(), StatusCode::OK);
        cac_than.push(r.into_body());
        assert!(cac_than.len() < 1024, "Không chạm trần người nghe SSE");
    };
    assert_eq!(r.headers()[header::RETRY_AFTER], "30");
    let bytes = to_bytes(r.into_body(), 8192).await.unwrap();
    let loi: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(loi["error"]["code"], "too_many_listeners");

    drop(cac_than.pop().unwrap());
    let r = mo().await.unwrap();
    assert_eq!(r.status(), StatusCode::OK);
    cac_than.push(r.into_body());
    assert_eq!(mo().await.unwrap().status(), StatusCode::TOO_MANY_REQUESTS);
}

#[tokio::test]
async fn sse_kiem_lai_khoa_truoc_khi_gui_su_kien_dang_cho() {
    let tam = ThuMucTam::tao();
    let k = tao_ma_khoa_khach("sse_thu_hoi_");
    ghi_khoa_khach(&tam.0, &[("kk_sse", &k, &["thiet_bi:su_kien_doc"])]);
    let (state, app) = tao_app(&tam.0, &[("WEB2API_ADMIN_KEY", KHOA_QT_GIA)]);
    state.quan_tri.thiet_bi.dang_ky_nguon(MockNguon::mac_dinh());

    let yc = yeu_cau("GET", "/api/thiet-bi/su-kien")
        .header(header::AUTHORIZATION, format!("Bearer {k}"))
        .body(Body::empty())
        .unwrap();
    let r = app.clone().oneshot(yc).await.unwrap();
    assert_eq!(r.status(), StatusCode::OK);
    let mut than = r.into_body();
    assert_eq!(doc_khung_sse(&mut than).await.as_deref(), Some(": giu_ket_noi\n\n"));

    for thu_hoi in [false, true] {
        if thu_hoi {
            ghi_khoa_khach(&tam.0, &[]);
        }
        // Không đọc thân trong lúc chờ để tới hạn kiểm quyền hàng đợi vẫn có dữ liệu.
        let (ma, _, _) = goi(
            &app,
            yeu_cau("POST", "/api/thiet-bi/su-kien")
                .header(header::AUTHORIZATION, format!("Bearer {KHOA_QT_GIA}")),
            json!({"id": "nha.den_khach", "loai": "trang_thai", "gia_tri": thu_hoi}),
        )
        .await;
        assert_eq!(ma, StatusCode::OK);
        tokio::time::sleep(std::time::Duration::from_secs(15)).await;

        let khung = doc_khung_sse(&mut than).await;
        if thu_hoi {
            assert!(khung.is_none(), "Khoá đã thu hồi không được nhận sự kiện đang chờ");
        } else {
            let sk = khung.expect("Khoá còn quyền phải tiếp tục nhận sự kiện");
            assert!(sk.contains("nha.den_khach"));
            assert!(sk.contains("trang_thai"));
        }
    }
}

fn tao_ma_khoa_khach(nhan_ngan: &str) -> String {
    assert!(nhan_ngan.len() <= 43_usize);
    let pad = "0".repeat(43_usize - nhan_ngan.len());
    format!("w2a_{nhan_ngan}{pad}")
}

fn ghi_khoa_khach(du_lieu: &Path, danh_sach: &[(&str, &str, &[&str])]) {
    let mut mang = Vec::with_capacity(danh_sach.len());
    for &(id, token, pham_vi) in danh_sach {
        mang.push(json!({
            "id": id,
            "nhan": id,
            "bat": true,
            "pham_vi": pham_vi,
            "bam": sha256_hex(token.as_bytes()),
            "so_luot": 0_u64,
        }));
    }
    fs::write(
        du_lieu.join("khoa_khach.json"),
        json!({"khoa": mang}).to_string(),
    )
    .unwrap();
}

fn ghi_manifest_tim_kiem(du_lieu: &Path, mod_id: &str, tien_to: &str) {
    let tm = du_lieu.join("modules").join(mod_id);
    fs::create_dir_all(&tm).unwrap();
    fs::write(
        tm.join("manifest.json"),
        json!({
            "id": mod_id,
            "ten": "Kho Tri Thức Mẫu",
            "tien_to": tien_to,
            "cung_cap": ["tim_kiem"],
            "so_do_tim_kiem": ["cay", "muc_luc"],
        })
        .to_string(),
    )
    .unwrap();
}

#[derive(Default)]
struct MockNguon {
    id: String,
    tien_to: String,
    entities: Mutex<Vec<Value>>,
    states: Mutex<BTreeMap<String, Value>>,
    calls: Mutex<Vec<(String, String, Map<String, Value>)>>,
    /// Module đang hỏng: hỏi danh sách thiết bị là lỗi.
    hong: std::sync::atomic::AtomicBool,
}

impl MockNguon {
    fn mac_dinh() -> Arc<Self> {
        let entities = vec![
            json!({
                "id": "nha.cam_bien",
                "ten": "Cảm biến Nhiệt độ",
                "loai": "cam_bien",
                "khu": "phong_khach",
                "nhom": "nhiet_do",
                "rui_ro_mac_dinh": "doc",
                "tinh_nang": [],
            }),
            json!({
                "id": "nha.den_khach",
                "ten": "Đèn Phòng Khách",
                "loai": "den",
                "khu": "phong_khach",
                "nhom": "anh_sang",
                "rui_ro_mac_dinh": "doc",
                "tinh_nang": [
                    {
                        "hanh_dong": "xem",
                        "rui_ro_mac_dinh": "doc",
                    }
                ],
            }),
            json!({
                "id": "nha.cong_tac",
                "ten": "Công tắc Bếp",
                "loai": "cong_tac",
                "khu": "bep",
                "rui_ro_mac_dinh": "ghi",
                "tinh_nang": [
                    {
                        "hanh_dong": "bat",
                        "rui_ro_mac_dinh": "ghi",
                        "tham_so": {
                            "type": "object",
                            "required": ["muc"],
                            "additionalProperties": false,
                            "properties": {
                                "muc": {
                                    "type": "integer",
                                    "minimum": 0,
                                    "maximum": 100,
                                    "description": "nen_bi_bo_trong_cong_cu",
                                },
                                "xac_nhan": {
                                    "type": "boolean",
                                },
                                "ma_pin": {
                                    "type": "string",
                                    "bi_mat": true,
                                },
                            },
                        },
                    }
                ],
            }),
            json!({
                "id": "nha.khoa_cua",
                "ten": "Khóa Cửa Chính",
                "loai": "khoa",
                "khu": "cong",
                "rui_ro_mac_dinh": "nguy_hiem",
                "tinh_nang": [
                    {
                        "hanh_dong": "mo",
                        "rui_ro_mac_dinh": "nguy_hiem",
                        "tham_so": {
                            "type": "object",
                            "required": ["ma"],
                            "properties": {
                                "ma": {
                                    "type": "string",
                                    "bi_mat": true,
                                },
                                "ghi_chu": {
                                    "type": "string",
                                },
                            },
                        },
                    }
                ],
            }),
            json!({
                "id": "sai_tien_to.bi_bo_qua",
                "ten": "Thực thể sai tiền tố",
                "loai": "den",
                "rui_ro_mac_dinh": "doc",
                "tinh_nang": [],
            }),
        ];
        let mut states = BTreeMap::new();
        states.insert("nha.cam_bien".to_owned(), json!({"nhiet_do": 27.5}));
        states.insert("nha.den_khach".to_owned(), json!({"trang_thai": "tat"}));
        states.insert("nha.cong_tac".to_owned(), json!({"muc": 20}));
        states.insert("nha.khoa_cua".to_owned(), json!({"khoa": true}));

        Arc::new(Self {
            id: "nha_mau".to_owned(),
            tien_to: "nha".to_owned(),
            entities: Mutex::new(entities),
            states: Mutex::new(states),
            calls: Mutex::new(Vec::new()),
            hong: Default::default(),
        })
    }

    fn so_lan_goi(&self) -> usize {
        self.calls.lock().unwrap().len()
    }
}

impl NguonThucThe for MockNguon {
    fn id(&self) -> &str {
        &self.id
    }

    fn tien_to(&self) -> &str {
        &self.tien_to
    }

    fn thuc_the(&self) -> BoxFuture<'_, Result<Vec<Value>, String>> {
        let ds = self.entities.lock().unwrap().clone();
        let hong = self.hong.load(std::sync::atomic::Ordering::SeqCst);
        Box::pin(async move { if hong { Err("mất kết nối".into()) } else { Ok(ds) } })
    }

    fn trang_thai(
        &self,
        ids: Vec<String>,
    ) -> BoxFuture<'_, Result<BTreeMap<String, Value>, String>> {
        let map = self.states.lock().unwrap();
        let mut kq = BTreeMap::new();
        for id in ids {
            if let Some(v) = map.get(&id) {
                kq.insert(id, v.clone());
            }
        }
        Box::pin(async move { Ok(kq) })
    }

    fn thuc_hien(
        &self,
        id_thuc_the: String,
        hanh_dong: String,
        tham_so: Map<String, Value>,
    ) -> BoxFuture<'_, Result<Value, String>> {
        self.calls
            .lock()
            .unwrap()
            .push((id_thuc_the.clone(), hanh_dong.clone(), tham_so.clone()));
        Box::pin(async move {
            Ok(json!({
                "ok": true,
                "id": id_thuc_the,
                "hanh_dong": hanh_dong,
                "tham_so": tham_so,
            }))
        })
    }
}

const TAT_CA_TUYEN: &[(&str, &str)] = &[
    ("GET", "/api/thiet-bi"),
    ("GET", "/api/thiet-bi/su-kien"),
    ("POST", "/api/thiet-bi/su-kien"),
    ("GET", "/api/thiet-bi/nha.den_khach"),
    ("PUT", "/api/thiet-bi/nha.den_khach/rui-ro"),
    ("POST", "/api/thiet-bi/nha.den_khach/xac-nhan"),
    ("POST", "/api/thiet-bi/nha.den_khach/hanh-dong"),
    ("GET", "/api/phe-duyet"),
    ("POST", "/api/phe-duyet/pd_000000000000/duyet"),
    ("POST", "/api/phe-duyet/pd_000000000000/tu-choi"),
    ("GET", "/api/tim-kiem/nguon"),
    ("POST", "/api/tim-kiem"),
    ("POST", "/api/tim-kiem/muc-luc"),
    ("GET", "/api/cong-cu"),
];

#[tokio::test]
async fn moi_tuyen_tra_401_khi_thieu_xac_thuc() {
    let tam = ThuMucTam::tao();
    let (_state, app) = tao_app(&tam.0, &[("WEB2API_ADMIN_KEY", KHOA_QT_GIA)]);
    for &(pp, duong) in TAT_CA_TUYEN {
        let (ma, dau, _) = goi(&app, yeu_cau(pp, duong), json!({})).await;
        assert_eq!(ma, StatusCode::UNAUTHORIZED, "{pp} {duong}");
        assert_eq!(dau[header::CACHE_CONTROL], "no-store");
    }
}

#[tokio::test]
async fn thiet_bi_doc_loc_va_kho_hong_503() {
    let tam = ThuMucTam::tao();
    let k_chat = tao_ma_khoa_khach("k_chat_");
    let k_doc = tao_ma_khoa_khach("k_tb_doc_");
    ghi_khoa_khach(
        &tam.0,
        &[
            ("kk_chat", &k_chat, &["chat"][..]),
            ("kk_doc", &k_doc, &["thiet_bi:doc"][..]),
        ],
    );

    let (state, app) = tao_app(&tam.0, &[("WEB2API_ADMIN_KEY", KHOA_QT_GIA)]);
    let mock = MockNguon::mac_dinh();
    state.quan_tri.thiet_bi.dang_ky_nguon(mock);

    // Khách không có thiet_bi:doc/ghi -> 403
    let (ma, _, _) = goi(
        &app,
        yeu_cau("GET", "/api/thiet-bi").header(header::AUTHORIZATION, format!("Bearer {k_chat}")),
        Value::Null,
    )
    .await;
    assert_eq!(ma, StatusCode::FORBIDDEN);
    let (ma, _, _) = goi(
        &app,
        yeu_cau("GET", "/api/thiet-bi/nha.cam_bien")
            .header(header::AUTHORIZATION, format!("Bearer {k_chat}")),
        Value::Null,
    )
    .await;
    assert_eq!(ma, StatusCode::FORBIDDEN);

    // Khách có thiet_bi:doc -> 200, bỏ thực thể sai tiền tố
    let (ma, dau, j) = goi(
        &app,
        yeu_cau("GET", "/api/thiet-bi").header(header::AUTHORIZATION, format!("Bearer {k_doc}")),
        Value::Null,
    )
    .await;
    assert_eq!(ma, StatusCode::OK);
    assert_eq!(dau[header::CACHE_CONTROL], "no-store");
    let ds = j["thuc_the"].as_array().unwrap();
    assert_eq!(ds.len(), 4_usize);
    assert!(ds.iter().all(|e| e["id"] != "sai_tien_to.bi_bo_qua"));
    let cb = ds.iter().find(|e| e["id"] == "nha.cam_bien").unwrap();
    assert_eq!(cb["rui_ro"], "doc");
    assert_eq!(cb["cho_xac_nhan"], false);
    // Thực thể có tính năng chưa xác nhận phải fail-closed về nguy_hiem
    let den = ds.iter().find(|e| e["id"] == "nha.den_khach").unwrap();
    assert_eq!(den["rui_ro"], "nguy_hiem");
    assert_eq!(den["cho_xac_nhan"], true);

    // Lọc q không dấu, loai, khu, module, rui_ro
    let (ma, _, j_q) = goi(
        &app,
        yeu_cau("GET", "/api/thiet-bi?q=den%20phong%20khach")
            .header(header::AUTHORIZATION, format!("Bearer {k_doc}")),
        Value::Null,
    )
    .await;
    assert_eq!(ma, StatusCode::OK);
    assert_eq!(j_q["thuc_the"].as_array().unwrap().len(), 1_usize);
    assert_eq!(j_q["thuc_the"][0]["id"], "nha.den_khach");

    let (ma, _, j_loc) = goi(
        &app,
        yeu_cau("GET", "/api/thiet-bi?loai=cam_bien&khu=phong_khach&module=nha_mau&rui_ro=doc")
            .header(header::AUTHORIZATION, format!("Bearer {k_doc}")),
        Value::Null,
    )
    .await;
    assert_eq!(ma, StatusCode::OK);
    assert_eq!(j_loc["thuc_the"].as_array().unwrap().len(), 1_usize);
    assert_eq!(j_loc["thuc_the"][0]["id"], "nha.cam_bien");

    // GET /api/thiet-bi/{id}: 404 và 200
    let (ma, _, j_404) = goi(
        &app,
        yeu_cau("GET", "/api/thiet-bi/nha.khong_co")
            .header(header::AUTHORIZATION, format!("Bearer {k_doc}")),
        Value::Null,
    )
    .await;
    assert_eq!(ma, StatusCode::NOT_FOUND);
    assert_eq!(j_404["error"]["code"], "not_found");

    let (ma, _, j_ct) = goi(
        &app,
        yeu_cau("GET", "/api/thiet-bi/nha.cam_bien")
            .header(header::AUTHORIZATION, format!("Bearer {k_doc}")),
        Value::Null,
    )
    .await;
    assert_eq!(ma, StatusCode::OK);
    assert_eq!(j_ct["thuc_the"]["id"], "nha.cam_bien");
    assert_eq!(j_ct["trang_thai"]["nhiet_do"], 27.5_f64);

    // PUT /api/thiet-bi/{id}/rui-ro & POST /api/thiet-bi/{id}/xac-nhan
    let (ma, _, _) = goi(
        &app,
        yeu_cau("PUT", "/api/thiet-bi/nha.den_khach/rui-ro")
            .header(header::AUTHORIZATION, format!("Bearer {k_doc}")),
        json!({"rui_ro": "doc"}),
    )
    .await;
    assert_eq!(ma, StatusCode::FORBIDDEN);
    let (ma, _, _) = goi(
        &app,
        yeu_cau("POST", "/api/thiet-bi/nha.den_khach/xac-nhan")
            .header(header::AUTHORIZATION, format!("Bearer {k_doc}")),
        json!({}),
    )
    .await;
    assert_eq!(ma, StatusCode::FORBIDDEN);

    let (ma, _, _) = goi(
        &app,
        yeu_cau("PUT", "/api/thiet-bi/nha.den_khach/rui-ro")
            .header(header::AUTHORIZATION, format!("Bearer {KHOA_QT_GIA}")),
        json!({"rui_ro": "sai"}),
    )
    .await;
    assert_eq!(ma, StatusCode::BAD_REQUEST);

    // Ghi đè rủi ro vẫn thành công dù thực thể không tồn tại
    let (ma, _, j_rr) = goi(
        &app,
        yeu_cau("PUT", "/api/thiet-bi/nha.chua_co/rui-ro")
            .header(header::AUTHORIZATION, format!("Bearer {KHOA_QT_GIA}")),
        json!({"rui_ro": "ghi"}),
    )
    .await;
    assert_eq!(ma, StatusCode::OK);
    assert_eq!(j_rr, json!({"ok": true, "id": "nha.chua_co", "rui_ro": "ghi"}));

    // Xác nhận thực thể không tồn tại -> 404
    let (ma, _, _) = goi(
        &app,
        yeu_cau("POST", "/api/thiet-bi/nha.chua_co/xac-nhan")
            .header(header::AUTHORIZATION, format!("Bearer {KHOA_QT_GIA}")),
        json!({}),
    )
    .await;
    assert_eq!(ma, StatusCode::NOT_FOUND);

    // Xác nhận thực thể có thật -> cập nhật thiet_bi.json và hạ về doc
    let (ma, _, j_xn) = goi(
        &app,
        yeu_cau("POST", "/api/thiet-bi/nha.den_khach/xac-nhan")
            .header(header::AUTHORIZATION, format!("Bearer {KHOA_QT_GIA}")),
        json!({}),
    )
    .await;
    assert_eq!(ma, StatusCode::OK);
    assert_eq!(j_xn["ok"], true);
    let kho_tb: Value =
        serde_json::from_slice(&fs::read(tam.0.join("thiet_bi.json")).unwrap()).unwrap();
    assert!(kho_tb["da_xac_nhan"]["nha.den_khach"].is_string());

    let (ma, _, j_den_sau) = goi(
        &app,
        yeu_cau("GET", "/api/thiet-bi/nha.den_khach")
            .header(header::AUTHORIZATION, format!("Bearer {k_doc}")),
        Value::Null,
    )
    .await;
    assert_eq!(ma, StatusCode::OK);
    assert_eq!(j_den_sau["thuc_the"]["rui_ro"], "doc");
    assert_eq!(j_den_sau["thuc_the"]["cho_xac_nhan"], false);

    // Kho thiet_bi.json hỏng -> 503 store_unreadable
    fs::write(tam.0.join("thiet_bi.json"), "{khong hop le").unwrap();
    let (ma, _, j_503) = goi(
        &app,
        yeu_cau("GET", "/api/thiet-bi").header(header::AUTHORIZATION, format!("Bearer {k_doc}")),
        Value::Null,
    )
    .await;
    assert_eq!(ma, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(j_503["error"]["code"], "store_unreadable");
}

#[tokio::test]
async fn sse_su_kien_an_phe_duyet_ghi_de_nguon_va_tran_nguoi_nghe() {
    let tam = ThuMucTam::tao();
    let k_sao = tao_ma_khoa_khach("k_sao_");
    let k_chat = tao_ma_khoa_khach("k_chat_");
    let k_sk = tao_ma_khoa_khach("k_sk_");
    ghi_khoa_khach(
        &tam.0,
        &[
            ("kk_sao", &k_sao, &["*"][..]),
            ("kk_chat", &k_chat, &["chat"][..]),
            (
                "kk_sk",
                &k_sk,
                &["thiet_bi:su_kien_doc", "thiet_bi:su_kien", "thiet_bi:ghi"][..],
            ),
        ],
    );

    let (state, app) = tao_app(&tam.0, &[("WEB2API_ADMIN_KEY", KHOA_QT_GIA)]);
    state
        .quan_tri
        .thiet_bi
        .dang_ky_nguon(MockNguon::mac_dinh());

    // GET /api/thiet-bi/su-kien: 403 thiếu quyền
    let (ma, _, _) = goi(
        &app,
        yeu_cau("GET", "/api/thiet-bi/su-kien")
            .header(header::AUTHORIZATION, format!("Bearer {k_chat}")),
        Value::Null,
    )
    .await;
    assert_eq!(ma, StatusCode::FORBIDDEN);

    // GET /api/thiet-bi/su-kien: 200 kèm tiêu đề SSE chuẩn
    let (ma, dau, than) = ket_qua_khung_dau(
        &app,
        yeu_cau("GET", "/api/thiet-bi/su-kien")
            .header(header::AUTHORIZATION, format!("Bearer {KHOA_QT_GIA}"))
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(ma, StatusCode::OK);
    assert_eq!(dau[header::CONTENT_TYPE], "text/event-stream; charset=utf-8");
    assert_eq!(dau[header::CACHE_CONTROL], "no-cache");
    assert_eq!(dau["x-accel-buffering"], "no");
    assert_eq!(than, ": giu_ket_noi\n\n");

    // POST /api/thiet-bi/su-kien: wildcard * bị từ chối vì là quyền nguy hiểm
    let (ma, _, j_sao) = goi(
        &app,
        yeu_cau("POST", "/api/thiet-bi/su-kien")
            .header(header::AUTHORIZATION, format!("Bearer {k_sao}")),
        json!({"id": "nha.cam_bien", "loai": "trang_thai", "gia_tri": {"ok": true}}),
    )
    .await;
    assert_eq!(ma, StatusCode::FORBIDDEN);
    assert_eq!(j_sao["error"]["code"], "insufficient_scope");

    // Lỗi dữ liệu: thiếu id, loại sai, gia_tri lồng quá sâu, gia_tri > 4096 byte, thực thể không có
    let (ma, _, _) = goi(
        &app,
        yeu_cau("POST", "/api/thiet-bi/su-kien")
            .header(header::AUTHORIZATION, format!("Bearer {k_sk}")),
        json!({"loai": "trang_thai"}),
    )
    .await;
    assert_eq!(ma, StatusCode::BAD_REQUEST);

    let (ma, _, _) = goi(
        &app,
        yeu_cau("POST", "/api/thiet-bi/su-kien")
            .header(header::AUTHORIZATION, format!("Bearer {k_sk}")),
        json!({"id": "nha.cam_bien", "loai": "sai\nloai"}),
    )
    .await;
    assert_eq!(ma, StatusCode::BAD_REQUEST);

    let (ma, _, _) = goi(
        &app,
        yeu_cau("POST", "/api/thiet-bi/su-kien")
            .header(header::AUTHORIZATION, format!("Bearer {k_sk}")),
        json!({"id": "nha.cam_bien", "gia_tri": {"a": {"b": {"c": {"d": {"e": 1}}}}}}),
    )
    .await;
    assert_eq!(ma, StatusCode::BAD_REQUEST);

    let (ma, _, j_413) = goi(
        &app,
        yeu_cau("POST", "/api/thiet-bi/su-kien")
            .header(header::AUTHORIZATION, format!("Bearer {k_sk}")),
        json!({"id": "nha.cam_bien", "gia_tri": "x".repeat(4100_usize)}),
    )
    .await;
    assert_eq!(ma, StatusCode::PAYLOAD_TOO_LARGE);
    assert_eq!(j_413["error"]["code"], "payload_too_large");

    let (ma, _, _) = goi(
        &app,
        yeu_cau("POST", "/api/thiet-bi/su-kien")
            .header(header::AUTHORIZATION, format!("Bearer {k_sk}")),
        json!({"id": "nha.khong_co", "loai": "trang_thai"}),
    )
    .await;
    assert_eq!(ma, StatusCode::NOT_FOUND);

    // Giữ listener admin & khách để xác minh phân phối, ghi đè nguồn và ẩn phe_duyet* khỏi khách
    let nghe_qt = state
        .quan_tri
        .thiet_bi
        .giu_listener_tam(LoaiNguoiGoi::QuanTri, "quan_tri")
        .unwrap();
    let nghe_khach = state
        .quan_tri
        .thiet_bi
        .giu_listener_tam(LoaiNguoiGoi::Khach, "kk_sk")
        .unwrap();

    let (ma, _, j_ok) = goi(
        &app,
        yeu_cau("POST", "/api/thiet-bi/su-kien")
            .header(header::AUTHORIZATION, format!("Bearer {k_sk}")),
        json!({
            "id": "nha.cam_bien",
            "loai": "cap_nhat:nhiet_do",
            "nguon": "gia_mao_tu_client",
            "gia_tri": {"nhiet_do": 28},
        }),
    )
    .await;
    assert_eq!(ma, StatusCode::OK);
    assert_eq!(j_ok, json!({"ok": true}));

    let sk_qt = nghe_qt.rut_su_kien();
    let sk_khach = nghe_khach.rut_su_kien();
    assert_eq!(sk_qt.len(), 1_usize);
    assert_eq!(sk_khach.len(), 1_usize);
    assert_eq!(sk_qt[0]["nguon"], "khach:kk_sk");
    assert_eq!(sk_khach[0]["nguon"], "khach:kk_sk");
    let sse_text = dong_sse(&serde_json::to_string(&sk_qt[0]).unwrap());
    assert!(sse_text.starts_with("data: ") && sse_text.ends_with("\n\n"));

    // Phát sự kiện phê duyệt bằng thao tác nguy hiểm của khách -> chỉ admin nhận được
    let (ma, _, j_pd) = goi(
        &app,
        yeu_cau("POST", "/api/thiet-bi/nha.khoa_cua/hanh-dong")
            .header(header::AUTHORIZATION, format!("Bearer {k_sk}")),
        json!({"hanh_dong": "mo", "tham_so": {"ma": "9999", "ghi_chu": "mo cua"}}),
    )
    .await;
    assert_eq!(ma, StatusCode::ACCEPTED);
    assert_eq!(j_pd["trang_thai"], "cho_phe_duyet");

    let sk_qt_pd = nghe_qt.rut_su_kien();
    let sk_khach_pd = nghe_khach.rut_su_kien();
    assert_eq!(sk_qt_pd.len(), 1_usize);
    assert_eq!(sk_qt_pd[0]["loai"], "phe_duyet_moi");
    assert_eq!(sk_qt_pd[0]["muc"]["tham_so"]["ma"], "…che");
    assert!(sk_khach_pd.is_empty(), "khách không được nhận sự kiện phe_duyet*");

    drop(nghe_qt);
    drop(nghe_khach);

    // Trần người nghe SSE: 8 slot trên cùng danh tính -> lượt thứ 9 nhận 429 too_many_listeners
    let mut giu_ds = Vec::new();
    for _ in 0..8_usize {
        giu_ds.push(
            state
                .quan_tri
                .thiet_bi
                .giu_listener_tam(LoaiNguoiGoi::Khach, "kk_sk")
                .unwrap(),
        );
    }
    let (ma, dau_429, j_429) = goi(
        &app,
        yeu_cau("GET", "/api/thiet-bi/su-kien")
            .header(header::AUTHORIZATION, format!("Bearer {k_sk}")),
        Value::Null,
    )
    .await;
    assert_eq!(ma, StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(j_429["error"]["code"], "too_many_listeners");
    assert_eq!(dau_429[header::RETRY_AFTER], "30");

    drop(giu_ds);
    let (ma, _, _) = ket_qua_khung_dau(
        &app,
        yeu_cau("GET", "/api/thiet-bi/su-kien")
            .header(header::AUTHORIZATION, format!("Bearer {k_sk}"))
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(ma, StatusCode::OK);
}

#[tokio::test]
async fn hanh_dong_step_up_xac_nhan_schema_va_gioi_han_tan_suat_khach() {
    let tam = ThuMucTam::tao();
    let k_sao = tao_ma_khoa_khach("k_sao_");
    let k_ghi = tao_ma_khoa_khach("k_ghi_");
    let k_burst = tao_ma_khoa_khach("k_burst_");
    ghi_khoa_khach(
        &tam.0,
        &[
            ("kk_sao", &k_sao, &["*"][..]),
            ("kk_ghi", &k_ghi, &["thiet_bi:ghi", "thiet_bi:doc"][..]),
            ("kk_burst", &k_burst, &["thiet_bi:ghi"][..]),
        ],
    );

    let (state, app) = tao_app(&tam.0, &[("WEB2API_ADMIN_KEY", KHOA_QT_GIA)]);
    let mock = MockNguon::mac_dinh();
    let nguon: Arc<MockNguon> = Arc::clone(&mock);
    state.quan_tri.thiet_bi.dang_ky_nguon(nguon);

    // Khách có wildcard * bị từ chối vì thiet_bi:ghi nguy hiểm
    let (ma, _, j_sao) = goi(
        &app,
        yeu_cau("POST", "/api/thiet-bi/nha.cong_tac/hanh-dong")
            .header(header::AUTHORIZATION, format!("Bearer {k_sao}")),
        json!({"hanh_dong": "bat", "tham_so": {"muc": 50}}),
    )
    .await;
    assert_eq!(ma, StatusCode::FORBIDDEN);
    assert_eq!(j_sao["error"]["code"], "insufficient_scope");

    // Xác nhận nha.cong_tac để hạ từ fail-closed nguy_hiem về ghi
    let (ma, _, _) = goi(
        &app,
        yeu_cau("POST", "/api/thiet-bi/nha.cong_tac/xac-nhan")
            .header(header::AUTHORIZATION, format!("Bearer {KHOA_QT_GIA}")),
        json!({}),
    )
    .await;
    assert_eq!(ma, StatusCode::OK);

    // Lỗi hành động lạ và lỗi lược đồ tham số
    let (ma, _, j_hd) = goi(
        &app,
        yeu_cau("POST", "/api/thiet-bi/nha.cong_tac/hanh-dong")
            .header(header::AUTHORIZATION, format!("Bearer {KHOA_QT_GIA}")),
        json!({"hanh_dong": "khong_ton_tai"}),
    )
    .await;
    assert_eq!(ma, StatusCode::BAD_REQUEST);
    assert_eq!(j_hd["error"]["code"], "invalid_action");

    let (ma, _, _) = goi(
        &app,
        yeu_cau("POST", "/api/thiet-bi/nha.cong_tac/hanh-dong")
            .header(header::AUTHORIZATION, format!("Bearer {KHOA_QT_GIA}")),
        json!({"hanh_dong": "bat", "tham_so": {"muc": 101}}),
    )
    .await;
    assert_eq!(ma, StatusCode::BAD_REQUEST);

    let (ma, _, _) = goi(
        &app,
        yeu_cau("POST", "/api/thiet-bi/nha.cong_tac/hanh-dong")
            .header(header::AUTHORIZATION, format!("Bearer {KHOA_QT_GIA}")),
        json!({"hanh_dong": "bat", "tham_so": {"muc": 25, "la": 1}}),
    )
    .await;
    assert_eq!(ma, StatusCode::BAD_REQUEST);

    // Admin Bearer thiếu xac_nhan: true trên thực thể nguy_hiem -> 409 can_xac_nhan
    let (ma, _, j_409) = goi(
        &app,
        yeu_cau("POST", "/api/thiet-bi/nha.khoa_cua/hanh-dong")
            .header(header::AUTHORIZATION, format!("Bearer {KHOA_QT_GIA}")),
        json!({"hanh_dong": "mo", "tham_so": {"ma": "1234"}}),
    )
    .await;
    assert_eq!(ma, StatusCode::CONFLICT);
    assert_eq!(j_409["error"]["code"], "can_xac_nhan");
    assert_eq!(mock.so_lan_goi(), 0_usize);

    // Admin Bearer kèm xac_nhan: true -> 200
    let (ma, _, j_ok) = goi(
        &app,
        yeu_cau("POST", "/api/thiet-bi/nha.khoa_cua/hanh-dong")
            .header(header::AUTHORIZATION, format!("Bearer {KHOA_QT_GIA}")),
        json!({"hanh_dong": "mo", "tham_so": {"ma": "1234"}, "xac_nhan": true}),
    )
    .await;
    assert_eq!(ma, StatusCode::OK);
    assert_eq!(j_ok["ok"], true);
    assert_eq!(mock.so_lan_goi(), 1_usize);

    // Phiên web admin chưa step-up gọi hành động nguy_hiem -> 403 step_up_required
    let (ma, dau_tl, j_tl) = goi(
        &app,
        yeu_cau("POST", "/api/thiet-lap"),
        json!({
            "ma_thiet_lap": KHOA_QT_GIA,
            "ten_dang_nhap": "admin-mau",
            "mat_khau": MK_ADMIN,
        }),
    )
    .await;
    assert_eq!(ma, StatusCode::OK);
    let cookie = dau_tl[header::SET_COOKIE]
        .to_str()
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_owned();
    let csrf = j_tl["csrf"].as_str().unwrap().to_owned();

    let (ma, _, j_su) = goi(
        &app,
        yeu_cau("POST", "/api/thiet-bi/nha.khoa_cua/hanh-dong")
            .header(header::COOKIE, &cookie)
            .header("x-csrf-token", &csrf),
        json!({"hanh_dong": "mo", "tham_so": {"ma": "1234"}, "xac_nhan": true}),
    )
    .await;
    assert_eq!(ma, StatusCode::FORBIDDEN);
    assert_eq!(j_su["error"]["code"], "step_up_required");

    // Khách gọi thực thể nguy_hiem -> 202 cho_phe_duyet
    let (ma, _, j_202) = goi(
        &app,
        yeu_cau("POST", "/api/thiet-bi/nha.khoa_cua/hanh-dong")
            .header(header::AUTHORIZATION, format!("Bearer {k_ghi}")),
        json!({"hanh_dong": "mo", "tham_so": {"ma": "5678"}, "ly_do": "khach yeu cau"}),
    )
    .await;
    assert_eq!(ma, StatusCode::ACCEPTED);
    assert_eq!(j_202["trang_thai"], "cho_phe_duyet");
    assert_eq!(j_202["cho_phe_duyet"], true);

    // Giới hạn tần suất khách: 8 lệnh nhanh thành công, lệnh thứ 9 -> 429
    for i in 0..8_usize {
        let (ma, _, _) = goi(
            &app,
            yeu_cau("POST", "/api/thiet-bi/nha.cong_tac/hanh-dong")
                .header(header::AUTHORIZATION, format!("Bearer {k_burst}")),
            json!({"hanh_dong": "bat", "tham_so": {"muc": i}}),
        )
        .await;
        assert_eq!(ma, StatusCode::OK, "lệnh nhanh thứ {i}");
    }
    let (ma, dau_429, j_429) = goi(
        &app,
        yeu_cau("POST", "/api/thiet-bi/nha.cong_tac/hanh-dong")
            .header(header::AUTHORIZATION, format!("Bearer {k_burst}")),
        json!({"hanh_dong": "bat", "tham_so": {"muc": 9}}),
    )
    .await;
    assert_eq!(ma, StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(j_429["error"]["code"], "rate_limit_exceeded");
    assert!(dau_429.get(header::RETRY_AFTER).is_some());
}

/// Quản trị đã hạ mức thực thể, hành động vẫn tự khai nguy hiểm: yêu cầu vào hàng chờ thì phải duyệt được.
#[tokio::test]
async fn duyet_duoc_hanh_dong_nguy_hiem_cua_thuc_the_da_ha_muc() {
    let tam = ThuMucTam::tao();
    let k_ghi = tao_ma_khoa_khach("k_hd_");
    ghi_khoa_khach(&tam.0, &[("kk_hd", &k_ghi, &["thiet_bi:ghi"][..])]);
    let (state, app) = tao_app(&tam.0, &[("WEB2API_ADMIN_KEY", KHOA_QT_GIA)]);
    let mock = MockNguon::mac_dinh();
    for e in mock.entities.lock().unwrap().iter_mut().filter(|e| e["id"] == "nha.cong_tac") {
        e["tinh_nang"][0]["rui_ro"] = json!("nguy_hiem");
    }
    let nguon: Arc<MockNguon> = Arc::clone(&mock);
    state.quan_tri.thiet_bi.dang_ky_nguon(nguon);
    let goi_voi = |pp: &'static str, duong: String, khoa: String, than: Value| {
        let app = app.clone();
        async move { goi(&app, yeu_cau(pp, &duong).header(header::AUTHORIZATION, format!("Bearer {khoa}")), than).await }
    };
    let qt = KHOA_QT_GIA.to_owned();
    let (ma, _, j) = goi_voi("PUT", "/api/thiet-bi/nha.cong_tac/rui-ro".into(), qt.clone(), json!({"rui_ro": "ghi"})).await;
    assert_eq!(ma, StatusCode::OK, "{j}");
    let than = json!({"hanh_dong": "bat", "tham_so": {"muc": 5}});
    let (ma, _, j) = goi_voi("POST", "/api/thiet-bi/nha.cong_tac/hanh-dong".into(), k_ghi, than).await;
    assert_eq!(ma, StatusCode::ACCEPTED, "{j}");
    let (_, _, ds) = goi_voi("GET", "/api/phe-duyet".into(), qt.clone(), Value::Null).await;
    let (id, bam) = (ds["hang_cho"][0]["id"].as_str().unwrap(), &ds["hang_cho"][0]["bam"]);
    let (ma, _, j) = goi_voi("POST", format!("/api/phe-duyet/{id}/duyet"), qt, json!({"bam": bam})).await;
    assert_eq!((ma, mock.so_lan_goi()), (StatusCode::OK, 1), "{j}");
}

#[tokio::test]
async fn phe_duyet_sanitized_bam_lech_duyet_tu_choi_va_kho_hong_503() {
    let tam = ThuMucTam::tao();
    let k_ghi = tao_ma_khoa_khach("k_pd_");
    ghi_khoa_khach(&tam.0, &[("kk_pd", &k_ghi, &["thiet_bi:ghi"][..])]);

    let (state, app) = tao_app(&tam.0, &[("WEB2API_ADMIN_KEY", KHOA_QT_GIA)]);
    let mock = MockNguon::mac_dinh();
    let nguon: Arc<MockNguon> = Arc::clone(&mock);
    state.quan_tri.thiet_bi.dang_ky_nguon(nguon);

    // Khách không được gọi /api/phe-duyet*
    for &(pp, duong) in &[
        ("GET", "/api/phe-duyet"),
        ("POST", "/api/phe-duyet/pd_000000000000/duyet"),
        ("POST", "/api/phe-duyet/pd_000000000000/tu-choi"),
    ] {
        let (ma, _, _) = goi(
            &app,
            yeu_cau(pp, duong).header(header::AUTHORIZATION, format!("Bearer {k_ghi}")),
            json!({}),
        )
        .await;
        assert_eq!(ma, StatusCode::FORBIDDEN, "{pp} {duong}");
    }

    // Tạo mục phê duyệt thứ 1
    let (ma, _, j_pd1) = goi(
        &app,
        yeu_cau("POST", "/api/thiet-bi/nha.khoa_cua/hanh-dong")
            .header(header::AUTHORIZATION, format!("Bearer {k_ghi}")),
        json!({
            "hanh_dong": "mo",
            "tham_so": {"ma": "bi-mat-4321", "ghi_chu": "mo cong"},
            "ly_do": "can vao nha",
        }),
    )
    .await;
    assert_eq!(ma, StatusCode::ACCEPTED);
    let pd_id = j_pd1["phe_duyet_id"].as_str().unwrap().to_owned();

    // GET /api/phe-duyet trả mục đã làm sạch tham_so
    let (ma, _, j_ds) = goi(
        &app,
        yeu_cau("GET", "/api/phe-duyet")
            .header(header::AUTHORIZATION, format!("Bearer {KHOA_QT_GIA}")),
        Value::Null,
    )
    .await;
    assert_eq!(ma, StatusCode::OK);
    let ds = j_ds["hang_cho"].as_array().unwrap();
    assert_eq!(ds.len(), 1_usize);
    assert_eq!(ds[0]["id"], pd_id);
    assert_eq!(ds[0]["tham_so"]["ma"], "…che");
    assert_eq!(ds[0]["tham_so"]["ghi_chu"], "mo cong");
    let bam_dung = ds[0]["bam"].as_str().unwrap().to_owned();

    // Duyệt với băm sai -> 409 conflict và KHÔNG xoá mục khỏi hàng chờ
    let (ma, _, j_lech) = goi(
        &app,
        yeu_cau("POST", &format!("/api/phe-duyet/{pd_id}/duyet"))
            .header(header::AUTHORIZATION, format!("Bearer {KHOA_QT_GIA}")),
        json!({"bam": "0".repeat(64_usize)}),
    )
    .await;
    assert_eq!(ma, StatusCode::CONFLICT);
    assert_eq!(j_lech["error"]["code"], "conflict");
    assert_eq!(mock.so_lan_goi(), 0_usize);

    let (ma, _, j_con) = goi(
        &app,
        yeu_cau("GET", "/api/phe-duyet")
            .header(header::AUTHORIZATION, format!("Bearer {KHOA_QT_GIA}")),
        Value::Null,
    )
    .await;
    assert_eq!(ma, StatusCode::OK);
    assert_eq!(j_con["hang_cho"].as_array().unwrap().len(), 1_usize);

    // Module mất kết nối đúng lúc duyệt -> 503, chưa chạy gì và mục vẫn còn để duyệt lại
    mock.hong.store(true, std::sync::atomic::Ordering::SeqCst);
    let (ma, _, j) = goi(
        &app,
        yeu_cau("POST", &format!("/api/phe-duyet/{pd_id}/duyet"))
            .header(header::AUTHORIZATION, format!("Bearer {KHOA_QT_GIA}")),
        json!({"bam": bam_dung}),
    )
    .await;
    assert_eq!((ma, mock.so_lan_goi()), (StatusCode::SERVICE_UNAVAILABLE, 0_usize), "{j}");
    mock.hong.store(false, std::sync::atomic::Ordering::SeqCst);

    // Duyệt với băm khớp -> 200, thực thi hành động, xoá mục; gọi lại -> 404
    let (ma, _, j_duyet) = goi(
        &app,
        yeu_cau("POST", &format!("/api/phe-duyet/{pd_id}/duyet"))
            .header(header::AUTHORIZATION, format!("Bearer {KHOA_QT_GIA}")),
        json!({"bam": bam_dung}),
    )
    .await;
    assert_eq!(ma, StatusCode::OK);
    assert_eq!(j_duyet["ok"], true);
    assert_eq!(j_duyet["id"], pd_id);
    assert_eq!(mock.so_lan_goi(), 1_usize);

    let (ma, _, _) = goi(
        &app,
        yeu_cau("POST", &format!("/api/phe-duyet/{pd_id}/duyet"))
            .header(header::AUTHORIZATION, format!("Bearer {KHOA_QT_GIA}")),
        json!({"bam": bam_dung}),
    )
    .await;
    assert_eq!(ma, StatusCode::NOT_FOUND);

    // Tạo mục phê duyệt thứ 2 và từ chối
    let (ma, _, j_pd2) = goi(
        &app,
        yeu_cau("POST", "/api/thiet-bi/nha.khoa_cua/hanh-dong")
            .header(header::AUTHORIZATION, format!("Bearer {k_ghi}")),
        json!({"hanh_dong": "mo", "tham_so": {"ma": "0000"}}),
    )
    .await;
    assert_eq!(ma, StatusCode::ACCEPTED);
    let pd_id2 = j_pd2["phe_duyet_id"].as_str().unwrap().to_owned();

    let (ma, _, j_tc) = goi(
        &app,
        yeu_cau("POST", &format!("/api/phe-duyet/{pd_id2}/tu-choi"))
            .header(header::AUTHORIZATION, format!("Bearer {KHOA_QT_GIA}")),
        json!({}),
    )
    .await;
    assert_eq!(ma, StatusCode::OK);
    assert_eq!(j_tc, json!({"ok": true, "id": pd_id2, "da_tu_choi": true}));

    let (ma, _, _) = goi(
        &app,
        yeu_cau("POST", &format!("/api/phe-duyet/{pd_id2}/tu-choi"))
            .header(header::AUTHORIZATION, format!("Bearer {KHOA_QT_GIA}")),
        json!({}),
    )
    .await;
    assert_eq!(ma, StatusCode::NOT_FOUND);

    // Kho phe_duyet.json hỏng -> 503 store_unreadable
    fs::write(tam.0.join("phe_duyet.json"), "{hong").unwrap();
    let (ma, _, j_503) = goi(
        &app,
        yeu_cau("GET", "/api/phe-duyet")
            .header(header::AUTHORIZATION, format!("Bearer {KHOA_QT_GIA}")),
        Value::Null,
    )
    .await;
    assert_eq!(ma, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(j_503["error"]["code"], "store_unreadable");
}

#[tokio::test]
async fn tim_kiem_nguon_pheu_toan_tu_thuan_va_muc_luc() {
    let tam = ThuMucTam::tao();
    let k_chat = tao_ma_khoa_khach("k_chat_");
    let k_tk = tao_ma_khoa_khach("k_tk_");
    ghi_khoa_khach(
        &tam.0,
        &[
            ("kk_chat", &k_chat, &["chat"][..]),
            ("kk_tk", &k_tk, &["tim_kiem"][..]),
        ],
    );
    ghi_manifest_tim_kiem(&tam.0, "kho_tri_thuc", "tri_thuc");

    let (_state, app) = tao_app(&tam.0, &[("WEB2API_ADMIN_KEY", KHOA_QT_GIA)]);

    // GET /api/tim-kiem/nguon: 403 khách, 200 admin thấy manifest
    let (ma, _, _) = goi(
        &app,
        yeu_cau("GET", "/api/tim-kiem/nguon")
            .header(header::AUTHORIZATION, format!("Bearer {k_tk}")),
        Value::Null,
    )
    .await;
    assert_eq!(ma, StatusCode::FORBIDDEN);

    let (ma, _, j_ng) = goi(
        &app,
        yeu_cau("GET", "/api/tim-kiem/nguon")
            .header(header::AUTHORIZATION, format!("Bearer {KHOA_QT_GIA}")),
        Value::Null,
    )
    .await;
    assert_eq!(ma, StatusCode::OK);
    let ng = j_ng["nguon"].as_array().unwrap();
    assert_eq!(ng.len(), 1_usize);
    assert_eq!(ng[0]["id"], "kho_tri_thuc");
    assert_eq!(ng[0]["tien_to"], "tri_thuc");

    // POST /api/tim-kiem: 403 thiếu quyền tim_kiem
    let (ma, _, _) = goi(
        &app,
        yeu_cau("POST", "/api/tim-kiem")
            .header(header::AUTHORIZATION, format!("Bearer {k_chat}")),
        json!({}),
    )
    .await;
    assert_eq!(ma, StatusCode::FORBIDDEN);

    // so_luong sai kiểu (bool / string) -> 400
    for sai in [json!(true), json!("5")] {
        let (ma, _, _) = goi(
            &app,
            yeu_cau("POST", "/api/tim-kiem")
                .header(header::AUTHORIZATION, format!("Bearer {k_tk}")),
            json!({"so_luong": sai}),
        )
        .await;
        assert_eq!(ma, StatusCode::BAD_REQUEST);
    }

    // Quá 8 tầng -> 400 too_many_steps
    let pheu_9: Vec<Value> = (0..9_usize)
        .map(|_| json!({"kha_nang": "gop"}))
        .collect();
    let (ma, _, j_9) = goi(
        &app,
        yeu_cau("POST", "/api/tim-kiem")
            .header(header::AUTHORIZATION, format!("Bearer {k_tk}")),
        json!({"pheu": pheu_9}),
    )
    .await;
    assert_eq!(ma, StatusCode::BAD_REQUEST);
    assert_eq!(j_9["error"]["code"], "too_many_steps");

    // Khả năng lạ: khoá thường -> 403 insufficient_scope, quản trị -> 400 unknown_capability
    let (ma, _, j_la_tk) = goi(
        &app,
        yeu_cau("POST", "/api/tim-kiem")
            .header(header::AUTHORIZATION, format!("Bearer {k_tk}")),
        json!({"pheu": [{"kha_nang": "khong_ton_tai"}]}),
    )
    .await;
    assert_eq!(ma, StatusCode::FORBIDDEN);
    assert_eq!(j_la_tk["error"]["code"], "insufficient_scope");

    let (ma, _, j_la) = goi(
        &app,
        yeu_cau("POST", "/api/tim-kiem")
            .header(header::AUTHORIZATION, format!("Bearer {KHOA_QT_GIA}")),
        json!({"pheu": [{"kha_nang": "khong_ton_tai"}]}),
    )
    .await;
    assert_eq!(ma, StatusCode::BAD_REQUEST);
    assert_eq!(j_la["error"]["code"], "unknown_capability");

    // Quy trình mặc định rỗng -> 200
    let (ma, _, j_def) = goi(
        &app,
        yeu_cau("POST", "/api/tim-kiem")
            .header(header::AUTHORIZATION, format!("Bearer {k_tk}")),
        json!({"chuoi": "test"}),
    )
    .await;
    assert_eq!(ma, StatusCode::OK);
    assert_eq!(j_def["muc"], json!([]));
    assert_eq!(j_def["tong"], 0_u64);
    assert!(j_def["bao_cao"].as_array().unwrap().len() >= 5_usize);

    // Chỉ định nguon cụ thể chưa sẵn sàng -> 404 module_not_ready
    let (ma, _, j_404) = goi(
        &app,
        yeu_cau("POST", "/api/tim-kiem")
            .header(header::AUTHORIZATION, format!("Bearer {k_tk}")),
        json!({
            "nguon": "kho_tri_thuc",
            "pheu": [{"ten": "truy_hoi", "kha_nang": "tim_kiem", "nguon": "kho_tri_thuc"}],
        }),
    )
    .await;
    assert_eq!(ma, StatusCode::NOT_FOUND);
    assert_eq!(j_404["error"]["code"], "module_not_ready");

    // Chạy chuỗi toán tử thuần qua HTTP: gop -> loc -> cay -> chi_muc -> cat -> gop_ngu_canh + mat
    let (ma, _, j_tt) = goi(
        &app,
        yeu_cau("POST", "/api/tim-kiem")
            .header(header::AUTHORIZATION, format!("Bearer {k_tk}")),
        json!({
            "danh_sach": [
                [
                    {
                        "id": "d1",
                        "tieu_de": "Đất Việt",
                        "doan": "1234567890",
                        "nguon": "kho_tri_thuc",
                        "truong": {"nam": 2024, "loai": "bai", "duong_dan": "tailieu/a/1"},
                    },
                    {
                        "id": "d2",
                        "tieu_de": "Ánh sáng",
                        "doan": "12345",
                        "nguon": "kho_tri_thuc",
                        "truong": {"nam": 2020, "loai": "sach", "duong_dan": "tailieu/b/1"},
                    },
                ],
                [
                    {
                        "id": "d3",
                        "tieu_de": "Điều lệ",
                        "doan": "12345678901234567890",
                        "nguon": "kho_tri_thuc",
                        "truong": {"nam": 2025, "loai": "bai", "duong_dan": "tailieu/a/2"},
                    },
                    {
                        "id": "d1",
                        "tieu_de": "Đất Việt",
                        "doan": "1234567890",
                        "nguon": "kho_tri_thuc",
                        "truong": {"nam": 2024, "loai": "bai", "duong_dan": "tailieu/a/1"},
                    },
                ],
            ],
            "mat": ["loai"],
            "pheu": [
                {"kha_nang": "gop", "tham_so": {"k": 60}},
                {"kha_nang": "loc", "tham_so": {"nam": {"tu": 2022}}},
                {"kha_nang": "cay", "tham_so": {"truong": "duong_dan", "goc": "tailieu", "dem": true}},
                {"kha_nang": "chi_muc", "tham_so": {"truong": "tieu_de"}},
                {"kha_nang": "cat", "tham_so": {"so_luong": 2}},
                {"kha_nang": "gop_ngu_canh", "tham_so": {"tran_ky_tu": 15}},
            ],
        }),
    )
    .await;
    assert_eq!(ma, StatusCode::OK);
    let muc = j_tt["muc"].as_array().unwrap();
    assert_eq!(muc.len(), 1_usize);
    assert_eq!(muc[0]["id"], "d1");
    assert_eq!(muc[0]["nguon_ngoai"], true);
    assert_eq!(j_tt["chi_muc"]["D"], 2_u64);
    assert_eq!(j_tt["cay_nut"][0]["duong"], "tailieu/a");
    assert_eq!(j_tt["cay_nut"][0]["so_muc"], 2_u64);
    assert_eq!(j_tt["mat"]["loai"]["bai"], 2_u64);

    // POST /api/tim-kiem/muc-luc: 403, 400 thiếu nguon/tai_lieu/do_sau sai, 404 module_not_ready
    let (ma, _, _) = goi(
        &app,
        yeu_cau("POST", "/api/tim-kiem/muc-luc")
            .header(header::AUTHORIZATION, format!("Bearer {k_chat}")),
        json!({"nguon": "kho_tri_thuc", "tai_lieu": "tl_1"}),
    )
    .await;
    assert_eq!(ma, StatusCode::FORBIDDEN);

    for bad in [
        json!({"tai_lieu": "tl_1"}),
        json!({"nguon": "kho_tri_thuc"}),
        json!({"nguon": "kho_tri_thuc", "tai_lieu": "tl_1", "do_sau": true}),
        json!({"nguon": "kho_tri_thuc", "tai_lieu": "tl_1", "do_sau": 0}),
    ] {
        let (ma, _, _) = goi(
            &app,
            yeu_cau("POST", "/api/tim-kiem/muc-luc")
                .header(header::AUTHORIZATION, format!("Bearer {k_tk}")),
            bad,
        )
        .await;
        assert_eq!(ma, StatusCode::BAD_REQUEST);
    }

    let (ma, _, j_ml) = goi(
        &app,
        yeu_cau("POST", "/api/tim-kiem/muc-luc")
            .header(header::AUTHORIZATION, format!("Bearer {k_tk}")),
        json!({"nguon": "kho_tri_thuc", "tai_lieu": "tl_1", "do_sau": 3}),
    )
    .await;
    assert_eq!(ma, StatusCode::NOT_FOUND);
    assert_eq!(j_ml["error"]["code"], "module_not_ready");
}

#[tokio::test]
async fn chi_tiet_phan_biet_loi_nguon_qua_han_va_khong_tim_thay() {
    let tam = ThuMucTam::tao();
    let (state, app) = tao_app(&tam.0, &[("WEB2API_ADMIN_KEY", KHOA_QT_GIA)]);
    let mock = MockNguon::mac_dinh();
    state.quan_tri.thiet_bi.dang_ky_nguon(mock.clone());
    let doc = |duong: &str| {
        goi(
            &app,
            yeu_cau("GET", duong)
                .header(header::AUTHORIZATION, format!("Bearer {KHOA_QT_GIA}")),
            Value::Null,
        )
    };

    assert_eq!(doc("/api/thiet-bi/nha.khong_co").await.0, StatusCode::NOT_FOUND);
    assert_eq!(doc("/api/thiet-bi/ngoai.den").await.0, StatusCode::NOT_FOUND);

    mock.hong.store(true, Ordering::SeqCst);
    let (ma, _, j) = doc("/api/thiet-bi/nha.den_khach").await;
    assert_eq!(ma, StatusCode::BAD_GATEWAY);
    assert_eq!(j["error"]["code"], "module_unavailable");
    assert!(!j.to_string().contains("mất kết nối"));

    state.quan_tri.thiet_bi.dang_ky_nguon(Arc::new(NguonTrangThaiHong {
        trong: mock,
    }));
    let (ma, _, j) = doc("/api/thiet-bi/nha.den_khach").await;
    assert_eq!(ma, StatusCode::GATEWAY_TIMEOUT);
    assert_eq!(j["error"]["code"], "module_unavailable");
}

#[tokio::test]
async fn danh_sach_thieu_trang_thai_khong_phai_loi_module() {
    let tam = ThuMucTam::tao();
    let (state, app) = tao_app(&tam.0, &[("WEB2API_ADMIN_KEY", KHOA_QT_GIA)]);
    let mock = MockNguon::mac_dinh();
    mock.states.lock().unwrap().clear();
    state.quan_tri.thiet_bi.dang_ky_nguon(mock);

    let (ma, _, j) = goi(
        &app,
        yeu_cau("GET", "/api/thiet-bi")
            .header(header::AUTHORIZATION, format!("Bearer {KHOA_QT_GIA}")),
        Value::Null,
    )
    .await;
    assert_eq!(ma, StatusCode::OK);
    assert_eq!(j["loi_module"], json!([]));
    let ds = j["thuc_the"].as_array().unwrap();
    let den = ds.iter().find(|m| m["id"] == "nha.den_khach").unwrap();
    assert_eq!(den.get("trang_thai"), Some(&Value::Null));
}

#[tokio::test]
async fn cong_cu_loc_theo_pham_vi_va_loai_bo_xac_nhan() {
    let tam = ThuMucTam::tao();
    let k_chat = tao_ma_khoa_khach("k_chat_");
    let k_doc = tao_ma_khoa_khach("k_doc_");
    ghi_khoa_khach(
        &tam.0,
        &[
            ("kk_chat", &k_chat, &["chat"][..]),
            ("kk_doc", &k_doc, &["thiet_bi:doc"][..]),
        ],
    );

    let (state, app) = tao_app(&tam.0, &[("WEB2API_ADMIN_KEY", KHOA_QT_GIA)]);
    state
        .quan_tri
        .thiet_bi
        .dang_ky_nguon(MockNguon::mac_dinh());

    // Xác nhận den_khach (doc) và cong_tac (ghi); khoa_cua giữ nguy_hiem
    for id in ["nha.den_khach", "nha.cong_tac"] {
        let (ma, _, _) = goi(
            &app,
            yeu_cau("POST", &format!("/api/thiet-bi/{id}/xac-nhan"))
                .header(header::AUTHORIZATION, format!("Bearer {KHOA_QT_GIA}")),
            json!({}),
        )
        .await;
        assert_eq!(ma, StatusCode::OK);
    }

    // Khách không có thiet_bi:doc/ghi -> 403
    let (ma, _, _) = goi(
        &app,
        yeu_cau("GET", "/api/cong-cu").header(header::AUTHORIZATION, format!("Bearer {k_chat}")),
        Value::Null,
    )
    .await;
    assert_eq!(ma, StatusCode::FORBIDDEN);

    // Khách có thiet_bi:doc CHỈ thấy tool rui_ro == "doc"
    let (ma, _, j_doc) = goi(
        &app,
        yeu_cau("GET", "/api/cong-cu").header(header::AUTHORIZATION, format!("Bearer {k_doc}")),
        Value::Null,
    )
    .await;
    assert_eq!(ma, StatusCode::OK);
    assert_eq!(j_doc["object"], "list");
    assert_eq!(j_doc["nguon_ngoai"], true);
    let data_doc = j_doc["data"].as_array().unwrap();
    assert_eq!(data_doc.len(), 1_usize);
    assert_eq!(data_doc[0]["x_web2api"]["rui_ro"], "doc");
    assert_eq!(data_doc[0]["x_web2api"]["loai"], "den");

    // Admin thấy đủ doc/ghi/nguy_hiem và tham_so đã bị loại xac_nhan
    let (ma, _, j_qt) = goi(
        &app,
        yeu_cau("GET", "/api/cong-cu")
            .header(header::AUTHORIZATION, format!("Bearer {KHOA_QT_GIA}")),
        Value::Null,
    )
    .await;
    assert_eq!(ma, StatusCode::OK);
    assert_eq!(j_qt["object"], "list");
    assert_eq!(j_qt["nguon_ngoai"], true);
    let data_qt = j_qt["data"].as_array().unwrap();
    assert_eq!(data_qt.len(), 3_usize);

    let rui_ro_tap: BTreeSet<&str> = data_qt
        .iter()
        .map(|t| t["x_web2api"]["rui_ro"].as_str().unwrap())
        .collect();
    assert_eq!(
        rui_ro_tap,
        ["doc", "ghi", "nguy_hiem"].into_iter().collect()
    );

    let tool_ct = data_qt
        .iter()
        .find(|t| t["x_web2api"]["loai"] == "cong_tac")
        .unwrap();
    let props = tool_ct["function"]["parameters"]["properties"]["tham_so"]["properties"]
        .as_object()
        .unwrap();
    assert!(!props.contains_key("xac_nhan"));
    assert!(props.contains_key("muc"));
    assert!(props["muc"].get("description").is_none());
}



#[tokio::test]
async fn danh_sach_loc_ca_thiet_bi_va_loi_trang_thai_theo_quyen_module() {
    struct NguonGia {
        id: &'static str,
        tien_to: &'static str,
        qua_han: bool,
    }

    impl NguonThucThe for NguonGia {
        fn id(&self) -> &str {
            self.id
        }

        fn tien_to(&self) -> &str {
            self.tien_to
        }

        fn thuc_the(&self) -> BoxFuture<'_, Result<Vec<Value>, String>> {
            let id = format!("{}.den", self.tien_to);
            Box::pin(async move {
                Ok(vec![json!({
                    "id": id,
                    "ten": "Đèn mẫu",
                    "loai": "den",
                    "rui_ro_mac_dinh": "doc",
                    "tinh_nang": [],
                })])
            })
        }

        fn trang_thai(
            &self,
            _ids: Vec<String>,
        ) -> BoxFuture<'_, Result<BTreeMap<String, Value>, String>> {
            if self.qua_han {
                return Box::pin(std::future::pending());
            }
            Box::pin(async { Err("Lỗi nguồn giả".to_string()) })
        }

        fn thuc_hien(
            &self,
            _id_thuc_the: String,
            _hanh_dong: String,
            _tham_so: Map<String, Value>,
        ) -> BoxFuture<'_, Result<Value, String>> {
            Box::pin(async { unreachable!() })
        }
    }

    let tam = ThuMucTam::tao();
    let k = tao_ma_khoa_khach("doc_module_a_");
    ghi_khoa_khach(&tam.0, &[("kk_doc_a", &k, &["thiet_bi:doc:module_a"])]);
    let (state, app) = tao_app(&tam.0, &[("WEB2API_ADMIN_KEY", KHOA_QT_GIA)]);
    state.quan_tri.thiet_bi.dang_ky_nguon(Arc::new(NguonGia {
        id: "module_a",
        tien_to: "mau_a",
        qua_han: false,
    }));

    for qua_han in [false, true] {
        state.quan_tri.thiet_bi.dang_ky_nguon(Arc::new(NguonGia {
            id: "module_b",
            tien_to: "mau_b",
            qua_han,
        }));

        let (ma, _, j) = goi(
            &app,
            yeu_cau("GET", "/api/thiet-bi")
                .header(header::AUTHORIZATION, format!("Bearer {k}")),
            Value::Null,
        )
        .await;
        assert_eq!(ma, StatusCode::OK);
        assert_eq!(j["thuc_the"].as_array().unwrap().len(), 1);
        assert_eq!(j["thuc_the"][0]["id"], "mau_a.den");
        assert_eq!(j["module"], json!(["module_a"]));
        assert_eq!(j["loi_module"], json!([{
            "module": "module_a",
            "loi": "không đọc được trạng thái thiết bị",
        }]));
        assert!(!j.to_string().contains("module_b"));
        assert!(!j.to_string().contains("mau_b.den"));

        let (ma, _, j) = goi(
            &app,
            yeu_cau("GET", "/api/thiet-bi")
                .header(header::AUTHORIZATION, format!("Bearer {KHOA_QT_GIA}")),
            Value::Null,
        )
        .await;
        assert_eq!(ma, StatusCode::OK);
        let ds = j["thuc_the"].as_array().unwrap();
        assert_eq!(ds.len(), 2);
        assert!(ds.iter().any(|e| e["id"] == "mau_a.den"));
        assert!(ds.iter().any(|e| e["id"] == "mau_b.den"));
        let loi = j["loi_module"].as_array().unwrap();
        assert_eq!(loi.len(), 2);
        assert!(loi.iter().any(|e| {
            e["module"] == "module_a" && e["loi"] == "không đọc được trạng thái thiết bị"
        }));
        let loi_b = if qua_han {
            "quá hạn đọc trạng thái thiết bị"
        } else {
            "không đọc được trạng thái thiết bị"
        };
        assert!(loi.iter().any(|e| e["module"] == "module_b" && e["loi"] == loi_b));
    }
}

/// Nguồn giả lỗi trạng thái; khi bật `hong` thì không trả danh sách.
struct NguonTrangThaiHong {
    trong: Arc<MockNguon>,
}

impl NguonThucThe for NguonTrangThaiHong {
    fn id(&self) -> &str {
        self.trong.id()
    }

    fn tien_to(&self) -> &str {
        self.trong.tien_to()
    }

    fn thuc_the(&self) -> BoxFuture<'_, Result<Vec<Value>, String>> {
        if self.trong.hong.load(Ordering::Relaxed) {
            return Box::pin(std::future::pending());
        }
        self.trong.thuc_the()
    }

    fn trang_thai(
        &self,
        _ids: Vec<String>,
    ) -> BoxFuture<'_, Result<BTreeMap<String, Value>, String>> {
        Box::pin(async { Err("loi-goc-cua-nguon-khong-duoc-lo".to_string()) })
    }

    fn thuc_hien(
        &self,
        id_thuc_the: String,
        hanh_dong: String,
        tham_so: Map<String, Value>,
    ) -> BoxFuture<'_, Result<Value, String>> {
        self.trong.thuc_hien(id_thuc_the, hanh_dong, tham_so)
    }
}

#[tokio::test]
async fn danh_sach_loi_trang_thai_van_du_thiet_bi_va_bao_loi_module() {
    let tam = ThuMucTam::tao();
    let (state, app) = tao_app(&tam.0, &[("WEB2API_ADMIN_KEY", KHOA_QT_GIA)]);
    let mock = MockNguon::mac_dinh();
    let so_thiet_bi = mock
        .entities
        .lock()
        .unwrap()
        .iter()
        .filter(|e| {
            e.get("id")
                .and_then(Value::as_str)
                .is_some_and(|id| id.starts_with(&format!("{}.", mock.tien_to())))
        })
        .count();
    state.quan_tri.thiet_bi.dang_ky_nguon(Arc::new(NguonTrangThaiHong {
        trong: Arc::clone(&mock),
    }));

    let (ma, _, j) = goi(
        &app,
        yeu_cau("GET", "/api/thiet-bi")
            .header(header::AUTHORIZATION, format!("Bearer {KHOA_QT_GIA}")),
        Value::Null,
    )
    .await;
    assert_eq!(ma, StatusCode::OK, "{j}");
    let ds = j["thuc_the"].as_array().unwrap();
    assert_eq!(ds.len(), so_thiet_bi, "{j}");
    assert!(ds.iter().all(|e| e["trang_thai"].is_null()), "{j}");
    let loi = j["loi_module"].as_array().unwrap();
    assert_eq!(loi.len(), 1_usize, "{j}");
    assert_eq!(loi[0]["module"], mock.id(), "{j}");
    assert!(
        !j.to_string().contains("loi-goc-cua-nguon-khong-duoc-lo"),
        "{j}"
    );
}

#[tokio::test]
async fn sse_nhan_su_kien_phat_sau_khi_mo_luong() {
    // Đăng ký nguồn giả cho app của bài này để thực thể mẫu có trong danh mục lõi;
    // thiếu bước này thì POST sự kiện bị 404 trước khi luồng kịp nhận sự kiện.
    let tao_app = |du_lieu: &Path, tuy_chon: &[(&str, &str)]| {
        let (state, app) = tao_app(du_lieu, tuy_chon);
        state
            .quan_tri
            .thiet_bi
            .dang_ky_nguon(MockNguon::mac_dinh());
        (state, app)
    };
    use axum::body::HttpBody as _;
    use std::pin::Pin;

    let tam = ThuMucTam::tao();
    let (_state, app) = tao_app(&tam.0, &[("WEB2API_ADMIN_KEY", KHOA_QT_GIA)]);
    let resp = app
        .clone()
        .oneshot(
            yeu_cau("GET", "/api/thiet-bi/su-kien")
                .header(header::AUTHORIZATION, format!("Bearer {KHOA_QT_GIA}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let mut than = resp.into_body();
    let khung_dau = tokio::time::timeout(
        std::time::Duration::from_secs(5),
        std::future::poll_fn(|cx| Pin::new(&mut than).poll_frame(cx)),
    )
    .await
    .expect("luồng SSE phải gửi khung đầu")
    .expect("luồng SSE không được đóng ngay")
    .unwrap();
    assert!(
        String::from_utf8_lossy(&khung_dau.into_data().unwrap()).contains("giu_ket_noi")
    );

    let (ma, _, j) = goi(
        &app,
        yeu_cau("POST", "/api/thiet-bi/su-kien")
            .header(header::AUTHORIZATION, format!("Bearer {KHOA_QT_GIA}")),
        json!({"ma": "thiet_bi_thay_doi", "id": "nha.cam_bien", "gia_tri": {"dau": "kiem-tra-sse-va70"}}),
    )
    .await;
    assert!(ma.is_success(), "{ma} {j}");

    let khung_sau = tokio::time::timeout(
        std::time::Duration::from_secs(5),
        std::future::poll_fn(|cx| Pin::new(&mut than).poll_frame(cx)),
    )
    .await
    .expect("sự kiện phát sau khi mở luồng phải tới người nghe")
    .expect("luồng SSE không được đóng trước sự kiện")
    .unwrap();
    let chu = String::from_utf8_lossy(&khung_sau.into_data().unwrap()).into_owned();
    assert!(chu.contains("kiem-tra-sse-va70"), "{chu}");
}


#[tokio::test]
async fn sse_giu_ket_noi_va_tra_slot_khi_dong_than() {
    use axum::body::HttpBody as _;
    use std::pin::Pin;

    let tam = ThuMucTam::tao();
    let (_state, app) = tao_app(&tam.0, &[("WEB2API_ADMIN_KEY", KHOA_QT_GIA)]);

    let mo_luong = |app: &Router| {
        let app = app.clone();
        async move {
            app.oneshot(
                yeu_cau("GET", "/api/thiet-bi/su-kien")
                    .header(header::AUTHORIZATION, format!("Bearer {KHOA_QT_GIA}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap()
        }
    };

    let r = mo_luong(&app).await;
    assert_eq!(r.status(), StatusCode::OK);
    assert!(
        r.headers()[header::CONTENT_TYPE]
            .to_str()
            .unwrap()
            .contains("text/event-stream")
    );
    let mut than = r.into_body();
    // Luồng đúng không tự đóng: khung đầu tiên là nhịp giữ kết nối sau ~15 giây.
    let khung = tokio::time::timeout(
        std::time::Duration::from_secs(20),
        std::future::poll_fn(|cx| Pin::new(&mut than).poll_frame(cx)),
    )
    .await
    .expect("luồng SSE phải còn mở và gửi nhịp giữ kết nối")
    .expect("luồng SSE không được đóng ngay")
    .unwrap();
    assert_eq!(&khung.into_data().unwrap()[..], b": giu_ket_noi\n\n");
    drop(than);

    // Đóng thân phải trả slot: mở đi mở lại quá trần mỗi danh tính vẫn được.
    for _ in 0..10 {
        let r = mo_luong(&app).await;
        assert_eq!(r.status(), StatusCode::OK);
        drop(r.into_body());
    }
}

#[tokio::test]
async fn danh_sach_thieu_trang_thai_khong_bao_loi_module() {
    let tam = ThuMucTam::tao();
    let (state, app) = tao_app(&tam.0, &[("WEB2API_ADMIN_KEY", KHOA_QT_GIA)]);
    state
        .quan_tri
        .thiet_bi
        .dang_ky_nguon(MockNguon::mac_dinh());

    let (ma, _, j) = goi(
        &app,
        yeu_cau("GET", "/api/thiet-bi")
            .header(header::AUTHORIZATION, format!("Bearer {KHOA_QT_GIA}")),
        Value::Null,
    )
    .await;
    assert_eq!(ma, StatusCode::OK);
    assert_eq!(j["loi_module"], json!([]));
    let ds = j["thuc_the"].as_array().unwrap();
    assert!(!ds.is_empty());
    assert!(ds.iter().all(|m| m.get("trang_thai_loi").is_none()));
}

#[test]
fn kiem_ham_thuan_cong_khai_thiet_bi_va_cong_cu() {
    assert_eq!(
        ma_bo_loc(vec!["z".to_owned(), "a".to_owned(), "z".to_owned()]),
        vec!["a", "z"]
    );
    assert!(ma_su_kien_hop_le("cap_nhat:1.0-ok"));
    assert!(!ma_su_kien_hop_le(""));
    assert_eq!(dong_sse(r#"{"x":1}"#), "data: {\"x\":1}\n\n");
    assert!(rui_ro_hop_le("ghi", RUI_RO_HOP_LE));
    assert!(!rui_ro_hop_le("khac", RUI_RO_HOP_LE));
    assert!(!ly_do_qua_dai(&"a".repeat(500_usize)));
    assert!(ly_do_qua_dai(&"a".repeat(501_usize)));

    let mut da_dung = BTreeSet::new();
    let t1 = chuan_hoa_ten_openai("Đèn", "bật", &mut da_dung);
    let t2 = chuan_hoa_ten_openai("den", "bat", &mut da_dung);
    assert_eq!(t1, "den_bat");
    assert_ne!(t1, t2);
    assert!(t2.starts_with("den_bat_"));

    let sach = lam_sach_luoc_do(&json!({
        "type": "object",
        "required": ["xac_nhan", "muc"],
        "properties": {
            "xac_nhan": {"type": "boolean"},
            "muc": {"type": "integer", "description": "bo"},
        },
    }));
    assert!(sach["properties"].get("xac_nhan").is_none());
    assert!(sach["properties"]["muc"].get("description").is_none());

    let mut e = Map::new();
    e.insert("loai".to_owned(), json!("den"));
    e.insert("rui_ro".to_owned(), json!("doc"));
    e.insert("tinh_nang".to_owned(), json!(["xem"]));
    let kq = sinh_cong_cu(&[e], false);
    assert_eq!(kq.tong, 1_usize);
    assert!(!kq.bi_cat);
}
