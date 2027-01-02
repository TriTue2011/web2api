#![forbid(unsafe_code)]

use std::collections::BTreeMap;
use std::fs;
use std::net::{Ipv4Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use axum::Router;
use axum::body::{Body, to_bytes};
use axum::extract::ConnectInfo;
use axum::http::{HeaderMap, Request, StatusCode, header};
use may_chu::thoi_gian::ghi_iso_utc_secs;
use may_chu::{AppState, cau_hinh::CauHinh, tao_router};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tokio::net::TcpListener;
use tower::ServiceExt;

const KHOA_QT_GIA: &str = "khoa-quan-tri-mau-0000000000000000000001";
const KHOA_KHACH_GIA: &str = "w2a_KhachTest0000000000000000000000000000000001";
const MK_ADMIN: &str = "MatKhauAdminMau-2026";
const MK_SAO_LUU: &str = "MatKhauSaoLuu-2026-Dai";

struct ThuMucTam(PathBuf);

impl ThuMucTam {
    fn tao() -> Self {
        static DEM: AtomicU64 = AtomicU64::new(0_u64);
        let so = DEM.fetch_add(1_u64, Ordering::Relaxed);
        let p = std::env::temp_dir().join(format!(
            "w2a-may-chu-qt-co-ban-{}-{so}",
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

fn sha256_hex(du_lieu: &[u8]) -> String {
    format!("{:x}", Sha256::digest(du_lieu))
}

fn ghi_khoa_khach(du_lieu: &Path) {
    let duoi = KHOA_KHACH_GIA.strip_prefix("w2a_").unwrap();
    assert_eq!(duoi.len(), 43_usize, "khoa khach phai co dung 43 ky tu sau w2a_");
    let noi_dung = json!({
        "khoa": [{
            "id": "kk_khachtest01",
            "nhan": "Khoa khach kiem thu",
            "bat": true,
            "pham_vi": ["chat"],
            "bam": sha256_hex(KHOA_KHACH_GIA.as_bytes()),
        }]
    });
    fs::write(
        du_lieu.join("khoa_khach.json"),
        serde_json::to_vec_pretty(&noi_dung).unwrap(),
    )
    .unwrap();
}

fn tao_app(du_lieu: &Path, tuy_chon: &[(&str, &str)]) -> Router {
    let cau_hinh = CauHinh::tu_tra_cuu(|ten| {
        if ten == "WEB2API_DATA" {
            return Some(du_lieu.to_string_lossy().into_owned());
        }
        tuy_chon
            .iter()
            .find(|(bien, _)| *bien == ten)
            .map(|(_, v)| (*v).to_owned())
    });
    tao_router(AppState::moi(cau_hinh).unwrap())
}

fn yeu_cau(phuong_thuc: &str, duong: &str) -> axum::http::request::Builder {
    Request::builder()
        .method(phuong_thuc)
        .uri(duong)
        .header(header::HOST, "testserver")
        .extension(ConnectInfo(SocketAddr::from((Ipv4Addr::LOCALHOST, 12345))))
}

fn yc_admin(phuong_thuc: &str, duong: &str) -> axum::http::request::Builder {
    yeu_cau(phuong_thuc, duong).header(header::AUTHORIZATION, format!("Bearer {KHOA_QT_GIA}"))
}

fn yc_khach(phuong_thuc: &str, duong: &str) -> axum::http::request::Builder {
    yeu_cau(phuong_thuc, duong).header(header::AUTHORIZATION, format!("Bearer {KHOA_KHACH_GIA}"))
}

async fn goi_bytes(
    app: &Router,
    yc: axum::http::request::Builder,
    than: Vec<u8>,
) -> (StatusCode, HeaderMap, Vec<u8>) {
    let req = yc.body(Body::from(than)).unwrap();
    let resp = app.clone().oneshot(req).await.unwrap();
    let (dau, than_resp) = resp.into_parts();
    let bytes = to_bytes(than_resp, 2_usize * 1024_usize * 1024_usize)
        .await
        .unwrap();
    (dau.status, dau.headers, bytes.to_vec())
}

async fn goi_json(
    app: &Router,
    yc: axum::http::request::Builder,
    than: Value,
) -> (StatusCode, HeaderMap, Value) {
    let (ma, dau, bytes) = goi_bytes(
        app,
        yc.header(header::CONTENT_TYPE, "application/json"),
        than.to_string().into_bytes(),
    )
    .await;
    let json = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    (ma, dau, json)
}

async fn goi_rong(
    app: &Router,
    yc: axum::http::request::Builder,
) -> (StatusCode, HeaderMap, Value) {
    let (ma, dau, bytes) = goi_bytes(app, yc, Vec::new()).await;
    let json = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    (ma, dau, json)
}

fn tao_multipart_body(boundary: &str, truong: &[(&str, &str)], tep: Option<(&str, &str, &[u8])>) -> Vec<u8> {
    let mut out = Vec::new();
    for &(ten, gia_tri) in truong {
        out.extend_from_slice(format!("--{boundary}\r\n").as_bytes());
        out.extend_from_slice(
            format!("Content-Disposition: form-data; name=\"{ten}\"\r\n\r\n").as_bytes(),
        );
        out.extend_from_slice(gia_tri.as_bytes());
        out.extend_from_slice(b"\r\n");
    }
    if let Some((ten_truong, ten_tep, du_lieu)) = tep {
        out.extend_from_slice(format!("--{boundary}\r\n").as_bytes());
        out.extend_from_slice(
            format!(
                "Content-Disposition: form-data; name=\"{ten_truong}\"; filename=\"{ten_tep}\"\r\nContent-Type: application/octet-stream\r\n\r\n"
            )
            .as_bytes(),
        );
        out.extend_from_slice(du_lieu);
        out.extend_from_slice(b"\r\n");
    }
    out.extend_from_slice(format!("--{boundary}--\r\n").as_bytes());
    out
}

async fn khoi_chay_mock_http(
    ma: u16,
    _ly_do: &'static str,
    than_json: Value,
) -> (String, tokio::task::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let status = StatusCode::from_u16(ma).unwrap();
    let mock = Router::new().fallback(move || {
        let body = than_json.clone();
        async move { (status, axum::Json(body)) }
    });
    let handle = tokio::spawn(async move {
        let _ = axum::serve(listener, mock).await;
    });
    (format!("http://127.0.0.1:{}/v1", addr.port()), handle)
}

fn tao_ban_ghi_chuoi(truoc: &str, kenh: &str, muc: &str, luc: &str, tom_tat: &str) -> (String, String) {
    let mut dong: BTreeMap<&'static str, Value> = BTreeMap::new();
    dong.insert("kenh", Value::String(kenh.to_owned()));
    dong.insert("luc", Value::String(luc.to_owned()));
    dong.insert("ms", Value::Null);
    dong.insert("muc", Value::String(muc.to_owned()));
    dong.insert("them", json!({}));
    dong.insert("tom_tat", Value::String(tom_tat.to_owned()));
    dong.insert("truoc", Value::String(truoc.to_owned()));
    let chuan = serde_json::to_string(&dong).unwrap();
    let bam = sha256_hex(format!("{truoc}{chuan}").as_bytes());
    dong.insert("bam", Value::String(bam.clone()));
    (serde_json::to_string(&dong).unwrap(), bam)
}

fn ghi_tu_xa_va_bi_mat(du_lieu: &Path, cac_module: &[(&str, &str, &str, &str)]) {
    let ds: Vec<Value> = cac_module
        .iter()
        .map(|&(id, ten, tien_to, base_url)| {
            json!({
                "id": id,
                "ten": ten,
                "tien_to": tien_to,
                "base_url": base_url,
                "bat": true,
            })
        })
        .collect();
    fs::write(
        du_lieu.join("tu_xa.json"),
        serde_json::to_vec_pretty(&json!({ "modules": ds })).unwrap(),
    )
    .unwrap();
    let bi_mat_dir = du_lieu.join("bi_mat");
    fs::create_dir_all(&bi_mat_dir).unwrap();
    for &(id, _, _, _) in cac_module {
        fs::write(
            bi_mat_dir.join(format!("{id}.json")),
            serde_json::to_vec(&json!({ "api_key": "sk-test-secret-key-9876" })).unwrap(),
        )
        .unwrap();
    }
}

#[tokio::test]
async fn moi_tuyen_quan_tri_co_ban_tra_401_va_403_cho_khoa_khach() {
    let tam = ThuMucTam::tao();
    ghi_khoa_khach(&tam.0);
    let app = tao_app(&tam.0, &[("WEB2API_ADMIN_KEY", KHOA_QT_GIA)]);

    let cac_tuyen: &[(&str, &str)] = &[
        ("GET", "/api/dia-chi"),
        ("PUT", "/api/dia-chi"),
        ("GET", "/api/ket-noi"),
        ("GET", "/api/nhat-ky"),
        ("DELETE", "/api/nhat-ky"),
        ("GET", "/api/nhat-ky/kenh"),
        ("GET", "/api/nhat-ky/chuoi"),
        ("GET", "/api/combo"),
        ("GET", "/api/combo/trang-thai"),
        ("GET", "/api/combo/goi-y"),
        ("GET", "/api/combo/chinh"),
        ("PUT", "/api/combo/chinh"),
        ("DELETE", "/api/combo/chinh"),
        ("POST", "/api/sao-luu"),
        ("POST", "/api/khoi-phuc"),
        ("POST", "/api/he-thong/do-tai-nguyen"),
        ("GET", "/api/modules/khong-co/suc-khoe"),
    ];

    for &(pp, duong) in cac_tuyen {
        let (ma_401, _, _) = goi_json(&app, yeu_cau(pp, duong), json!({})).await;
        assert_eq!(ma_401, StatusCode::UNAUTHORIZED, "thieu xac thuc {pp} {duong}");

        let (ma_403, _, _) = goi_json(&app, yc_khach(pp, duong), json!({})).await;
        assert_eq!(ma_403, StatusCode::FORBIDDEN, "khoa khach {pp} {duong}");
    }
}

#[tokio::test]
async fn dia_chi_va_huong_dan_ket_noi() {
    let tam = ThuMucTam::tao();
    let app = tao_app(&tam.0, &[("WEB2API_ADMIN_KEY", KHOA_QT_GIA)]);

    let (ma, dau, j) = goi_rong(&app, yc_admin("GET", "/api/dia-chi")).await;
    assert_eq!(ma, StatusCode::OK);
    assert_eq!(dau[header::CACHE_CONTROL], "no-store");
    assert_eq!(j["nguon"], "suy_ra");
    assert_eq!(j["dang_doan"], true);
    assert!(!j["canh_bao"].as_array().unwrap().is_empty());

    let dau_vao_sai = [
        json!({"url": "ftp://example.com"}),
        json!({"url": "https://user:pass@example.com"}),
        json!({"url": "https://example.com?a=1"}),
        json!({"url": "https://example.com#frag"}),
        json!({}),
        json!({"url": 123}),
    ];
    for than in dau_vao_sai {
        let (ma, _, err) = goi_json(&app, yc_admin("PUT", "/api/dia-chi"), than.clone()).await;
        assert_eq!(ma, StatusCode::BAD_REQUEST, "phai tu choi {than}");
        assert_eq!(err["error"]["code"], "invalid_request");
    }

    let (ma, _, j_dat) = goi_json(
        &app,
        yc_admin("PUT", "/api/dia-chi"),
        json!({"url": "https://api.example.com/"}),
    )
    .await;
    assert_eq!(ma, StatusCode::OK);
    assert_eq!(j_dat["url"], "https://api.example.com");
    assert_eq!(j_dat["nguon"], "da_dat");
    assert_eq!(j_dat["dang_doan"], false);
    assert!(tam.0.join("dia_chi.json").is_file());

    let (ma, _, j_kn) = goi_rong(&app, yc_admin("GET", "/api/ket-noi")).await;
    assert_eq!(ma, StatusCode::OK);
    assert_eq!(j_kn["base_url"], "https://api.example.com/v1");
    assert_eq!(j_kn["ung_dung"]["api_key"], "<KHOÁ>");
    let kn_text = j_kn.to_string();
    assert!(kn_text.contains("<KHOÁ>"));
    assert!(!kn_text.contains(KHOA_QT_GIA));

    let (ma, _, j_xoa) = goi_json(&app, yc_admin("PUT", "/api/dia-chi"), json!({"url": null})).await;
    assert_eq!(ma, StatusCode::OK);
    assert_eq!(j_xoa["nguon"], "suy_ra");
    assert!(!tam.0.join("dia_chi.json").exists());
}

#[tokio::test]
async fn nhat_ky_doc_loc_kenh_chuoi_bam_va_xoa_cu() {
    let tam = ThuMucTam::tao();
    let app = tao_app(&tam.0, &[("WEB2API_ADMIN_KEY", KHOA_QT_GIA)]);

    let now_secs = i64::try_from(
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_secs(),
    )
    .unwrap();
    let moc_cu = format!(
        "{}.000000Z",
        ghi_iso_utc_secs(now_secs - 5_i64 * 86_400_i64)
            .strip_suffix("+00:00")
            .unwrap()
    );
    let moc_giua = format!(
        "{}.000000Z",
        ghi_iso_utc_secs(now_secs - 3_600_i64)
            .strip_suffix("+00:00")
            .unwrap()
    );
    let moc_moi = format!(
        "{}.000000Z",
        ghi_iso_utc_secs(now_secs - 60_i64)
            .strip_suffix("+00:00")
            .unwrap()
    );

    let nk_dir = tam.0.join("nhat_ky");
    fs::create_dir_all(&nk_dir).unwrap();
    let (dong1, bam1) = tao_ban_ghi_chuoi("GOC", "quan_tri", "thong_tin", &moc_cu, "Su kien cu alpha");
    let (dong2, bam2) = tao_ban_ghi_chuoi(&bam1, "combo", "canh_bao", &moc_giua, "Su kien beta");
    let (dong3, _) = tao_ban_ghi_chuoi(&bam2, "quan_tri", "loi", &moc_moi, "Su kien moi gamma");
    let nk_tep = nk_dir.join("nhat_ky.jsonl");
    fs::write(&nk_tep, format!("{dong1}\n{dong2}\n{dong3}\n")).unwrap();

    let (ma, _, j_chuoi_ok) = goi_rong(&app, yc_admin("GET", "/api/nhat-ky/chuoi")).await;
    assert_eq!(ma, StatusCode::OK);
    assert_eq!(j_chuoi_ok["ok"], true);
    assert_eq!(j_chuoi_ok["so_ban_ghi"], 3_u64);
    assert_eq!(j_chuoi_ok["so_loi"], 0_u64);

    let (ma, _, j_loc) = goi_rong(
        &app,
        yc_admin(
            "GET",
            &format!("/api/nhat-ky?kenh=quan_tri&muc=thong_tin&q=ALPHA&truoc={moc_moi}&gioi_han=5"),
        ),
    )
    .await;
    assert_eq!(ma, StatusCode::OK);
    let ds_loc = j_loc.as_array().unwrap();
    assert_eq!(ds_loc.len(), 1_usize);
    assert_eq!(ds_loc[0]["tom_tat"], "Su kien cu alpha");

    let (ma, _, _) = goi_rong(&app, yc_admin("GET", "/api/nhat-ky?truoc=khong-phai-iso")).await;
    assert_eq!(ma, StatusCode::BAD_REQUEST);

    let (ma, _, j_kenh) = goi_rong(&app, yc_admin("GET", "/api/nhat-ky/kenh")).await;
    assert_eq!(ma, StatusCode::OK);
    let kenh_ds = j_kenh.as_array().unwrap();
    assert_eq!(kenh_ds.len(), 2_usize);
    assert_eq!(kenh_ds[0]["kenh"], "combo");
    assert_eq!(kenh_ds[0]["so_dong"], 1_u64);
    assert_eq!(kenh_ds[1]["kenh"], "quan_tri");
    assert_eq!(kenh_ds[1]["so_dong"], 2_u64);

    let (ma, _, _) = goi_rong(&app, yc_admin("DELETE", "/api/nhat-ky")).await;
    assert_eq!(ma, StatusCode::BAD_REQUEST);
    let (ma, _, _) = goi_rong(&app, yc_admin("DELETE", "/api/nhat-ky?truoc_ngay=0.5")).await;
    assert_eq!(ma, StatusCode::BAD_REQUEST);

    let (ma, _, j_xoa) = goi_rong(&app, yc_admin("DELETE", "/api/nhat-ky?truoc_ngay=1")).await;
    assert_eq!(ma, StatusCode::OK);
    assert_eq!(j_xoa["ok"], true);
    assert_eq!(j_xoa["da_xoa"], 1_u64);
    let sau_xoa = fs::read_to_string(&nk_tep).unwrap();
    assert!(sau_xoa.contains("Xoá nhật ký kiểm toán cũ hơn 1 ngày"));

    let hong = dong2.replace("Su kien beta", "Su kien bi sua");
    fs::write(&nk_tep, format!("{dong1}\n{hong}\n{dong3}\n")).unwrap();
    let (ma, _, j_chuoi_hong) = goi_rong(&app, yc_admin("GET", "/api/nhat-ky/chuoi")).await;
    assert_eq!(ma, StatusCode::OK);
    assert_eq!(j_chuoi_hong["ok"], false);
    assert_eq!(j_chuoi_hong["loi"][0]["ly_do"], "bam_sai");
}

#[tokio::test]
async fn combo_crud_trang_thai_goi_y_va_kiem_loi() {
    let tam = ThuMucTam::tao();
    ghi_tu_xa_va_bi_mat(&tam.0, &[("tx1", "May mot", "p1", "http://127.0.0.1:9/v1")]);
    let app = tao_app(&tam.0, &[("WEB2API_ADMIN_KEY", KHOA_QT_GIA)]);

    let (ma, _, j_ds) = goi_rong(&app, yc_admin("GET", "/api/combo")).await;
    assert_eq!(ma, StatusCode::OK);
    assert_eq!(j_ds["combos"], json!([]));
    assert_eq!(j_ds["so_muc_hong"], 0_u64);

    let (ma, _, j_goi_y) = goi_rong(&app, yc_admin("GET", "/api/combo/goi-y")).await;
    assert_eq!(ma, StatusCode::OK);
    assert!(j_goi_y["goi_y"].is_array());
    assert!(j_goi_y["bo_qua"].is_array());

    for ten_sai in ["combo", "trang-thai", "UPPER", "p1"] {
        let (ma, _, err) = goi_json(
            &app,
            yc_admin("PUT", &format!("/api/combo/{ten_sai}")),
            json!({"buoc": [{"model": "p1/m1"}]}),
        )
        .await;
        assert_eq!(ma, StatusCode::BAD_REQUEST, "ten sai {ten_sai}");
        assert_eq!(err["error"]["code"], "invalid_name");
    }

    let (ma, _, err_long) = goi_json(
        &app,
        yc_admin("PUT", "/api/combo/chinh"),
        json!({"buoc": [{"model": "combo/khac"}]}),
    )
    .await;
    assert_eq!(ma, StatusCode::BAD_REQUEST);
    assert_eq!(err_long["error"]["code"], "invalid_request");

    let (ma, _, j_put) = goi_json(
        &app,
        yc_admin("PUT", "/api/combo/chinh"),
        json!({
            "mo_ta": "Combo chinh",
            "buoc": [{"model": "p1/m1", "bat": true}]
        }),
    )
    .await;
    assert_eq!(ma, StatusCode::OK);
    assert_eq!(j_put["ok"], true);
    assert_eq!(j_put["combo"]["ten"], "chinh");

    let (ma, _, j_get) = goi_rong(&app, yc_admin("GET", "/api/combo/chinh")).await;
    assert_eq!(ma, StatusCode::OK);
    assert_eq!(j_get["mo_ta"], "Combo chinh");

    let (ma, _, j_tt) = goi_rong(&app, yc_admin("GET", "/api/combo/trang-thai")).await;
    assert_eq!(ma, StatusCode::OK);
    assert_eq!(j_tt["trang_thai"][0]["ten"], "chinh");

    let (ma, _, err_404) = goi_rong(&app, yc_admin("GET", "/api/combo/khong-co")).await;
    assert_eq!(ma, StatusCode::NOT_FOUND);
    assert_eq!(err_404["error"]["code"], "not_found");

    let (ma, _, j_del) = goi_rong(&app, yc_admin("DELETE", "/api/combo/chinh")).await;
    assert_eq!(ma, StatusCode::OK);
    assert_eq!(j_del["ok"], true);

    let (ma, _, _) = goi_rong(&app, yc_admin("DELETE", "/api/combo/chinh")).await;
    assert_eq!(ma, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn combo_chat_failover_500_sang_200_va_hai_loi_400_tra_400_dau() {
    let tam1 = ThuMucTam::tao();
    let (url_500, h1) = khoi_chay_mock_http(
        500_u16,
        "Internal Server Error",
        json!({"error": {"message": "upstream 1 hong"}}),
    )
    .await;
    let (url_200, h2) = khoi_chay_mock_http(
        200_u16,
        "OK",
        json!({
            "id": "chatcmpl-mock-2",
            "object": "chat.completion",
            "created": 1_700_000_000_u64,
            "model": "m2",
            "choices": [{
                "index": 0_u64,
                "message": {"role": "assistant", "content": "xin chao tu tx2"},
                "finish_reason": "stop"
            }]
        }),
    )
    .await;
    ghi_tu_xa_va_bi_mat(
        &tam1.0,
        &[("tx1", "May mot", "p1", &url_500), ("tx2", "May hai", "p2", &url_200)],
    );
    fs::write(
        tam1.0.join("combo.json"),
        serde_json::to_vec(&json!({
            "chinh": {
                "buoc": [
                    {"model": "p1/m1", "bat": true},
                    {"model": "p2/m2", "bat": true}
                ]
            }
        }))
        .unwrap(),
    )
    .unwrap();

    let app1 = tao_app(
        &tam1.0,
        &[
            ("WEB2API_ADMIN_KEY", KHOA_QT_GIA),
            ("WEB2API_TEST_CHO_PHEP_LOOPBACK", "1"),
        ],
    );
    let (ma, dau, j_ok) = goi_json(
        &app1,
        yc_admin("POST", "/v1/chat/completions"),
        json!({
            "model": "combo/chinh",
            "messages": [{"role": "user", "content": "chao"}]
        }),
    )
    .await;
    assert_eq!(ma, StatusCode::OK);
    assert_eq!(dau["x-web2api-combo"], "chinh");
    assert_eq!(dau["x-web2api-route"], "p2/m2");
    let duong = dau["x-web2api-duong"].to_str().unwrap();
    assert!(duong.contains("p1/m1:500") && duong.contains("p2/m2:200"), "{duong}");
    assert_eq!(j_ok["choices"][0]["message"]["content"], "xin chao tu tx2");

    h1.abort();
    h2.abort();

    let tam2 = ThuMucTam::tao();
    let (url_400_a, h3) = khoi_chay_mock_http(
        400_u16,
        "Bad Request",
        json!({"error": {"message": "loi 400 dau tien", "code": "bad_first"}}),
    )
    .await;
    let (url_400_b, h4) = khoi_chay_mock_http(
        400_u16,
        "Bad Request",
        json!({"error": {"message": "loi 400 thu hai", "code": "bad_second"}}),
    )
    .await;
    ghi_tu_xa_va_bi_mat(
        &tam2.0,
        &[("tx1", "May mot", "p1", &url_400_a), ("tx2", "May hai", "p2", &url_400_b)],
    );
    fs::write(
        tam2.0.join("combo.json"),
        serde_json::to_vec(&json!({
            "chinh": {
                "buoc": [
                    {"model": "p1/m1", "bat": true},
                    {"model": "p2/m2", "bat": true}
                ]
            }
        }))
        .unwrap(),
    )
    .unwrap();

    let app2 = tao_app(
        &tam2.0,
        &[
            ("WEB2API_ADMIN_KEY", KHOA_QT_GIA),
            ("WEB2API_TEST_CHO_PHEP_LOOPBACK", "1"),
        ],
    );
    let (ma_400, dau_400, j_400) = goi_json(
        &app2,
        yc_admin("POST", "/v1/chat/completions"),
        json!({
            "model": "combo/chinh",
            "messages": [{"role": "user", "content": "chao"}]
        }),
    )
    .await;
    assert_eq!(ma_400, StatusCode::BAD_REQUEST);
    assert_eq!(dau_400["x-web2api-combo"], "chinh");
    assert_eq!(dau_400["x-web2api-route"], "p1/m1");
    assert_eq!(j_400["error"]["message"], "loi 400 dau tien");
    assert_eq!(j_400["error"]["code"], "bad_first");

    h3.abort();
    h4.abort();
}

#[tokio::test]
async fn sao_luu_step_up_ma_hoa_va_khoi_phuc_kiem_ap_dung() {
    let tam = ThuMucTam::tao();
    let app = tao_app(&tam.0, &[("WEB2API_ADMIN_KEY", KHOA_QT_GIA)]);

    // Cookie admin chưa xác nhận lại phải bị chặn step_up_required.
    let (ma, dau_tl, j_tl) = goi_json(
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

    let (ma, _, err_step) = goi_json(
        &app,
        yeu_cau("POST", "/api/sao-luu")
            .header(header::COOKIE, &cookie)
            .header("x-csrf-token", &csrf),
        json!({}),
    )
    .await;
    assert_eq!(ma, StatusCode::FORBIDDEN);
    assert_eq!(err_step["error"]["code"], "step_up_required");

    let (ma, _, _) = goi_json(
        &app,
        yeu_cau("POST", "/api/toi/xac-nhan-lai")
            .header(header::COOKIE, &cookie)
            .header("x-csrf-token", &csrf),
        json!({"mat_khau": MK_ADMIN}),
    )
    .await;
    assert_eq!(ma, StatusCode::OK);

    // Tạo dữ liệu cấu hình để sao lưu và khôi phục.
    let (ma, _, _) = goi_json(
        &app,
        yc_admin("PUT", "/api/dia-chi"),
        json!({"url": "https://backup.example.com"}),
    )
    .await;
    assert_eq!(ma, StatusCode::OK);

    let (ma, _, err_ngan) = goi_json(
        &app,
        yc_admin("POST", "/api/sao-luu"),
        json!({"mat_khau": "ngan123"}),
    )
    .await;
    assert_eq!(ma, StatusCode::BAD_REQUEST);
    assert_eq!(err_ngan["error"]["code"], "mat_khau_ngan");

    let (ma, dau_tho, goi_tho) = goi_bytes(
        &app,
        yeu_cau("POST", "/api/sao-luu")
            .header(header::COOKIE, &cookie)
            .header("x-csrf-token", &csrf)
            .header(header::CONTENT_TYPE, "application/json"),
        b"{}".to_vec(),
    )
    .await;
    assert_eq!(ma, StatusCode::OK);
    assert_eq!(dau_tho[header::CONTENT_TYPE], "application/octet-stream");
    assert!(
        dau_tho[header::CONTENT_DISPOSITION]
            .to_str()
            .unwrap()
            .starts_with("attachment; filename=\"web2api-sao-luu-")
    );
    assert!(goi_tho.starts_with(b"W2ABACKUP\x01\x00"));

    let (ma, _, goi_mh) = goi_bytes(
        &app,
        yc_admin("POST", "/api/sao-luu").header(header::CONTENT_TYPE, "application/json"),
        json!({"mat_khau": MK_SAO_LUU}).to_string().into_bytes(),
    )
    .await;
    assert_eq!(ma, StatusCode::OK);
    assert!(goi_mh.starts_with(b"W2ABACKUP\x01\x01"));

    // Bản đầy đủ phải nêu rõ và phải có mật khẩu.
    let (ma, _, loi) = goi_json(&app, yc_admin("POST", "/api/sao-luu"), json!({"day_du": true})).await;
    assert_eq!((ma, loi["error"]["code"].as_str()), (StatusCode::BAD_REQUEST, Some("can_mat_khau")));
    let (ma, dau, goi_dd) = goi_bytes(
        &app,
        yc_admin("POST", "/api/sao-luu").header(header::CONTENT_TYPE, "application/json"),
        json!({"mat_khau": MK_SAO_LUU, "day_du": true}).to_string().into_bytes(),
    )
    .await;
    assert_eq!(ma, StatusCode::OK);
    assert!(goi_dd.starts_with(b"W2ABACKUP\x02\x01"));
    assert_eq!(dau[header::CONTENT_LENGTH], goi_dd.len().to_string().as_str());
    assert!(
        !fs::read_dir(&tam.0).unwrap().flatten().any(|e| e.file_name().to_string_lossy().starts_with(".sao-luu-tam-")),
        "thư mục tạm phải được dọn khi gửi xong"
    );

    // Sai Content-Type -> 415.
    let (ma, _, err_415) = goi_json(&app, yc_admin("POST", "/api/khoi-phuc"), json!({})).await;
    assert_eq!(ma, StatusCode::UNSUPPORTED_MEDIA_TYPE);
    assert_eq!(err_415["error"]["code"], "unsupported_media_type");

    // Sai mật khẩu trên bản mã hoá -> 400 sao_luu_khong_hop_le.
    let boundary = "w2a-test-boundary-123";
    let body_sai_mk = tao_multipart_body(
        boundary,
        &[("che_do", "kiem"), ("mat_khau", "MatKhauSai-2026-Khac")],
        Some(("tep", "backup.w2a", &goi_mh)),
    );
    let (ma, _, err_mk_raw) = goi_bytes(
        &app,
        yc_admin("POST", "/api/khoi-phuc").header(
            header::CONTENT_TYPE,
            format!("multipart/form-data; boundary={boundary}"),
        ),
        body_sai_mk,
    )
    .await;
    assert_eq!(ma, StatusCode::BAD_REQUEST);
    let err_mk: Value = serde_json::from_slice(&err_mk_raw).unwrap();
    assert_eq!(err_mk["error"]["code"], "sao_luu_khong_hop_le");

    // Kiểm tra bản sao lưu không mã hoá -> 200.
    let body_kiem = tao_multipart_body(
        boundary,
        &[("che_do", "kiem")],
        Some(("tep", "backup.w2a", &goi_tho)),
    );
    let (ma, _, j_kiem_raw) = goi_bytes(
        &app,
        yc_admin("POST", "/api/khoi-phuc").header(
            header::CONTENT_TYPE,
            format!("multipart/form-data; boundary={boundary}"),
        ),
        body_kiem,
    )
    .await;
    assert_eq!(ma, StatusCode::OK);
    let j_kiem: Value = serde_json::from_slice(&j_kiem_raw).unwrap();
    assert_eq!(j_kiem["ok"], true);
    assert_eq!(j_kiem["che_do"], "kiem");
    assert_eq!(j_kiem["co_the_ap_dung"], true);
    let sha = j_kiem["sha256"].as_str().unwrap().to_owned();
    assert_eq!(sha.len(), 64_usize);

    // Áp dụng sai sha256 -> 409 chua_kiem_dung_tep.
    let sha_sai = "0".repeat(64_usize);
    let body_sha_sai = tao_multipart_body(
        boundary,
        &[("che_do", "ap_dung"), ("sha256", &sha_sai)],
        Some(("tep", "backup.w2a", &goi_tho)),
    );
    let (ma, _, err_409_raw) = goi_bytes(
        &app,
        yc_admin("POST", "/api/khoi-phuc").header(
            header::CONTENT_TYPE,
            format!("multipart/form-data; boundary={boundary}"),
        ),
        body_sha_sai,
    )
    .await;
    assert_eq!(ma, StatusCode::CONFLICT);
    let err_409: Value = serde_json::from_slice(&err_409_raw).unwrap();
    assert_eq!(err_409["error"]["code"], "chua_kiem_dung_tep");

    // Xoá dia_chi.json rồi khôi phục bằng đúng sha256.
    fs::remove_file(tam.0.join("dia_chi.json")).unwrap();
    let body_ap_dung = tao_multipart_body(
        boundary,
        &[("che_do", "ap_dung"), ("sha256", &sha)],
        Some(("tep", "backup.w2a", &goi_tho)),
    );
    let (ma, _, j_ad_raw) = goi_bytes(
        &app,
        yc_admin("POST", "/api/khoi-phuc").header(
            header::CONTENT_TYPE,
            format!("multipart/form-data; boundary={boundary}"),
        ),
        body_ap_dung,
    )
    .await;
    assert_eq!(ma, StatusCode::OK);
    let j_ad: Value = serde_json::from_slice(&j_ad_raw).unwrap();
    assert_eq!(j_ad["ok"], true);
    let thu_muc_truoc = j_ad["ban_truoc"]["thu_muc"].as_str().unwrap();
    assert!(thu_muc_truoc.starts_with(".truoc-khoi-phuc-"));
    assert!(tam.0.join(thu_muc_truoc).is_dir());

    let dc_sau: Value = serde_json::from_slice(&fs::read(tam.0.join("dia_chi.json")).unwrap()).unwrap();
    assert_eq!(dc_sau["url"], "https://backup.example.com");
}

#[tokio::test]
async fn khoi_phuc_v2_kiem_ap_dung_cho_khoi_dong_va_xoa_cho() {
    let tam = ThuMucTam::tao();
    ghi_khoa_khach(&tam.0);
    fs::write(tam.0.join("nguoi_dung.json"), "{\"nguoi\":[]}").unwrap();
    fs::write(tam.0.join("chi_tieu.json"), "{\"so\":1}").unwrap();
    fs::write(tam.0.join("tep_la.txt"), "cu").unwrap();
    fs::create_dir_all(tam.0.join("bi_mat/mo-dun/x/y")).unwrap();
    fs::write(tam.0.join("bi_mat/khoa_van_tay"), "van-tay-cu").unwrap();
    fs::write(tam.0.join("bi_mat/mo-dun/x/y/z.log"), "log-cu").unwrap();
    {
        let ket_noi = rusqlite::Connection::open(tam.0.join("kho.db")).unwrap();
        ket_noi
            .execute_batch("CREATE TABLE t (v TEXT); INSERT INTO t VALUES ('cu');")
            .unwrap();
    }
    let app = tao_app(&tam.0, &[("WEB2API_ADMIN_KEY", KHOA_QT_GIA)]);
    let boundary = "w2a-test-boundary-v2";
    let goi_khoi_phuc = |truong: Vec<(&str, &str)>, goi: &[u8]| {
        tao_multipart_body(boundary, &truong, Some(("tep", "backup.w2a", goi)))
    };
    let duong_khoi_phuc = format!("multipart/form-data; boundary={boundary}");

    let (ma, _, goi_dd) = goi_bytes(
        &app,
        yc_admin("POST", "/api/sao-luu").header(header::CONTENT_TYPE, "application/json"),
        json!({"mat_khau": MK_SAO_LUU, "day_du": true}).to_string().into_bytes(),
    )
    .await;
    assert_eq!(ma, StatusCode::OK);
    assert!(goi_dd.starts_with(b"W2ABACKUP\x02\x01"));

    // Đổi dữ liệu sau khi sao lưu.
    fs::write(tam.0.join("chi_tieu.json"), "{\"so\":2}").unwrap();
    fs::write(tam.0.join("tep_la.txt"), "moi").unwrap();
    {
        let ket_noi = rusqlite::Connection::open(tam.0.join("kho.db")).unwrap();
        ket_noi.execute("UPDATE t SET v='moi'", []).unwrap();
    }

    // Sai mật khẩu: từ chối, không để lại thư mục chờ.
    let (ma, _, _) = goi_bytes(
        &app,
        yc_admin("POST", "/api/khoi-phuc").header(header::CONTENT_TYPE, &duong_khoi_phuc),
        goi_khoi_phuc(
            vec![("che_do", "kiem"), ("mat_khau", "MatKhauSai-2026-Khac")],
            &goi_dd,
        ),
    )
    .await;
    assert_eq!(ma, StatusCode::BAD_REQUEST);
    assert!(!tam.0.join(".khoi-phuc-cho").exists());

    // Áp dụng chưa kiểm: 409.
    let sha_goi = sha256_hex(&goi_dd);
    let (ma, _, _) = goi_bytes(
        &app,
        yc_admin("POST", "/api/khoi-phuc").header(header::CONTENT_TYPE, &duong_khoi_phuc),
        goi_khoi_phuc(
            vec![
                ("che_do", "ap_dung"),
                ("mat_khau", MK_SAO_LUU),
                ("sha256", &sha_goi),
            ],
            &goi_dd,
        ),
    )
    .await;
    assert_eq!(ma, StatusCode::CONFLICT);
    assert!(!tam.0.join(".khoi-phuc-cho").exists());

    // Gói cắt cụt và sửa một byte: từ chối, không để lại .khoi-phuc-*.
    let mut goi_hong = goi_dd.clone();
    let cuoi = goi_hong.len() - 1;
    goi_hong[cuoi] ^= 1;
    for goi_xau in [&goi_dd[..goi_dd.len() / 2], goi_hong.as_slice()] {
        let (ma, _, _) = goi_bytes(
            &app,
            yc_admin("POST", "/api/khoi-phuc").header(header::CONTENT_TYPE, &duong_khoi_phuc),
            goi_khoi_phuc(vec![("che_do", "kiem"), ("mat_khau", MK_SAO_LUU)], goi_xau),
        )
        .await;
        assert_eq!(ma, StatusCode::BAD_REQUEST);
        assert!(
            !fs::read_dir(&tam.0).unwrap().flatten().any(|e| {
                e.file_name().to_string_lossy().starts_with(".khoi-phuc-")
            }),
            "không để lại thư mục chờ/tạm"
        );
    }

    // Kiểm: danh sách mục sẽ thay, không nội dung.
    let (ma, _, j_raw) = goi_bytes(
        &app,
        yc_admin("POST", "/api/khoi-phuc").header(header::CONTENT_TYPE, &duong_khoi_phuc),
        goi_khoi_phuc(
            vec![("che_do", "kiem"), ("mat_khau", MK_SAO_LUU)],
            &goi_dd,
        ),
    )
    .await;
    assert_eq!(ma, StatusCode::OK);
    let j: Value = serde_json::from_slice(&j_raw).unwrap();
    assert_eq!(j["sha256"], sha_goi);
    let se_ap_dung: Vec<&str> = j["se_ap_dung"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(Value::as_str)
        .collect();
    assert!(se_ap_dung.contains(&"chi_tieu.json") && se_ap_dung.contains(&"kho.db"));
    assert!(!se_ap_dung.contains(&"bi_mat/khoa_van_tay"));
    assert!(!se_ap_dung.contains(&"thong_tin.json"), "thong_tin.json không vào danh sách tráo");

    // Áp dụng: chỉ sẵn sàng chờ khởi động, dữ liệu đang dùng chưa đổi.
    let (ma, _, j_raw) = goi_bytes(
        &app,
        yc_admin("POST", "/api/khoi-phuc").header(header::CONTENT_TYPE, &duong_khoi_phuc),
        goi_khoi_phuc(
            vec![
                ("che_do", "ap_dung"),
                ("mat_khau", MK_SAO_LUU),
                ("sha256", &sha_goi),
            ],
            &goi_dd,
        ),
    )
    .await;
    assert_eq!(ma, StatusCode::OK);
    let j: Value = serde_json::from_slice(&j_raw).unwrap();
    assert_eq!(j["can_khoi_dong_lai"], true);
    assert_eq!(fs::read_to_string(tam.0.join("chi_tieu.json")).unwrap(), "{\"so\":2}");
    assert!(tam.0.join(".khoi-phuc-cho/SAN_SANG.json").is_file());

    // Xem lượt chờ: khách 403, không khoá 401, quản trị 200.
    let (ma, _, _) = goi_bytes(&app, yc_khach("GET", "/api/khoi-phuc/cho"), Vec::new()).await;
    assert_eq!(ma, StatusCode::FORBIDDEN);
    let (ma, _, _) = goi_bytes(&app, yeu_cau("GET", "/api/khoi-phuc/cho"), Vec::new()).await;
    assert_eq!(ma, StatusCode::UNAUTHORIZED);
    let (ma, _, j_raw) = goi_bytes(&app, yc_admin("GET", "/api/khoi-phuc/cho"), Vec::new()).await;
    assert_eq!(ma, StatusCode::OK);
    let j: Value = serde_json::from_slice(&j_raw).unwrap();
    assert_eq!(j["cho"], true);
    assert!(j["tao_luc"].is_string());
    assert_eq!(j["loi"], Value::Null);

    // Kiểm lại rồi áp dụng sai mật khẩu: lượt chờ hợp lệ cũ còn nguyên.
    for (che_do, mk, ma_mong) in [
        ("kiem", MK_SAO_LUU, StatusCode::OK),
        ("ap_dung", "MatKhauSai-2026-Khac", StatusCode::BAD_REQUEST),
    ] {
        let mut truong = vec![("che_do", che_do), ("mat_khau", mk)];
        if che_do == "ap_dung" {
            truong.push(("sha256", &sha_goi));
        }
        let (ma, _, _) = goi_bytes(
            &app,
            yc_admin("POST", "/api/khoi-phuc").header(header::CONTENT_TYPE, &duong_khoi_phuc),
            goi_khoi_phuc(truong, &goi_dd),
        )
        .await;
        assert_eq!(ma, ma_mong, "{che_do}");
    }
    assert!(tam.0.join(".khoi-phuc-cho/SAN_SANG.json").is_file(), "sai mật khẩu không mất lượt chờ cũ");
    assert!(
        !fs::read_dir(&tam.0).unwrap().flatten().any(|e| {
            e.file_name().to_string_lossy().starts_with(".khoi-phuc-moi-")
        }),
        "thư mục mới dở phải được dọn"
    );

    // Mật khẩu không nằm trên ổ ở bất kỳ tệp nào dưới data_dir.
    fn chua_mat_khau(p: &Path) -> bool {
        if p.is_dir() {
            return fs::read_dir(p).unwrap().flatten().any(|e| chua_mat_khau(&e.path()));
        }
        fs::read(p).is_ok_and(|raw| {
            raw.windows(MK_SAO_LUU.len()).any(|w| w == MK_SAO_LUU.as_bytes())
        })
    }
    assert!(!chua_mat_khau(&tam.0), "mật khẩu dạng rõ không được nằm trên ổ");

    // Xoá lượt chờ: khách 403, không khoá 401, quản trị 200.
    let (ma, _, _) = goi_bytes(&app, yc_khach("DELETE", "/api/khoi-phuc/cho"), Vec::new()).await;
    assert_eq!(ma, StatusCode::FORBIDDEN);
    let (ma, _, _) = goi_bytes(&app, yeu_cau("DELETE", "/api/khoi-phuc/cho"), Vec::new()).await;
    assert_eq!(ma, StatusCode::UNAUTHORIZED);
    let (ma, _, _) = goi_bytes(&app, yc_admin("DELETE", "/api/khoi-phuc/cho"), Vec::new()).await;
    assert_eq!(ma, StatusCode::OK);
    assert!(!tam.0.join(".khoi-phuc-cho").exists());

    // Kiểm + áp dụng lại rồi tráo lúc khởi động.
    for che_do in ["kiem", "ap_dung"] {
        let mut truong = vec![("che_do", che_do), ("mat_khau", MK_SAO_LUU)];
        if che_do == "ap_dung" {
            truong.push(("sha256", &sha_goi));
        }
        let (ma, _, _) = goi_bytes(
            &app,
            yc_admin("POST", "/api/khoi-phuc").header(header::CONTENT_TYPE, &duong_khoi_phuc),
            goi_khoi_phuc(truong, &goi_dd),
        )
        .await;
        assert_eq!(ma, StatusCode::OK, "{che_do}");
    }
    may_chu::quan_tri::sao_luu::khoi_phuc_v2::ap_dung_khoi_phuc_cho(&tam.0).unwrap();
    assert_eq!(fs::read_to_string(tam.0.join("chi_tieu.json")).unwrap(), "{\"so\":1}");
    assert_eq!(fs::read_to_string(tam.0.join("tep_la.txt")).unwrap(), "cu");
    assert_eq!(
        fs::read_to_string(tam.0.join("bi_mat/khoa_van_tay")).unwrap(),
        "van-tay-cu"
    );
    assert_eq!(
        fs::read_to_string(tam.0.join("bi_mat/mo-dun/x/y/z.log")).unwrap(),
        "log-cu"
    );
    let ket_noi = rusqlite::Connection::open(tam.0.join("kho.db")).unwrap();
    let v: String = ket_noi
        .query_row("SELECT v FROM t", [], |h| h.get(0))
        .unwrap();
    assert_eq!(v, "cu");
    assert!(!tam.0.join("thong_tin.json").exists());
    let (ma, _, j_raw) = goi_bytes(&app, yc_admin("GET", "/api/khoi-phuc/cho"), Vec::new()).await;
    assert_eq!(ma, StatusCode::OK);
    let j: Value = serde_json::from_slice(&j_raw).unwrap();
    assert_eq!(j["cho"], false);
    assert_eq!(j["tao_luc"], Value::Null);
}

#[tokio::test]
async fn khoi_phuc_v2_ap_dung_can_xac_minh_lai_va_phien_nguoi_da_xoa_bi_tu_choi() {
    let tam = ThuMucTam::tao();
    ghi_khoa_khach(&tam.0);
    let app = tao_app(&tam.0, &[("WEB2API_ADMIN_KEY", KHOA_QT_GIA)]);
    let (ma, dau_tl, j_tl) = goi_json(
        &app,
        yeu_cau("POST", "/api/thiet-lap"),
        json!({"ma_thiet_lap": KHOA_QT_GIA, "ten_dang_nhap": "admin-mau", "mat_khau": MK_ADMIN}),
    )
    .await;
    assert_eq!(ma, StatusCode::OK);
    let cookie = dau_tl[header::SET_COOKIE].to_str().unwrap().split(';').next().unwrap().to_owned();
    let csrf = j_tl["csrf"].as_str().unwrap().to_owned();

    let (ma, _, goi_dd) = goi_bytes(
        &app,
        yc_admin("POST", "/api/sao-luu").header(header::CONTENT_TYPE, "application/json"),
        json!({"mat_khau": MK_SAO_LUU, "day_du": true}).to_string().into_bytes(),
    )
    .await;
    assert_eq!(ma, StatusCode::OK);
    let boundary = "w2a-test-boundary-v2-stepup";
    let duong = format!("multipart/form-data; boundary={boundary}");
    let sha_goi = sha256_hex(&goi_dd);
    let (ma, _, _) = goi_bytes(
        &app,
        yc_admin("POST", "/api/khoi-phuc").header(header::CONTENT_TYPE, &duong),
        tao_multipart_body(boundary, &[("che_do", "kiem"), ("mat_khau", MK_SAO_LUU)], Some(("tep", "backup.w2a", &goi_dd))),
    )
    .await;
    assert_eq!(ma, StatusCode::OK);

    // Phiên web chưa xác minh lại: áp dụng đời 2 bị từ chối 403.
    let (ma, _, err_raw) = goi_bytes(
        &app,
        yeu_cau("POST", "/api/khoi-phuc")
            .header(header::COOKIE, &cookie)
            .header("x-csrf-token", &csrf)
            .header(header::CONTENT_TYPE, &duong),
        tao_multipart_body(
            boundary,
            &[("che_do", "ap_dung"), ("mat_khau", MK_SAO_LUU), ("sha256", &sha_goi)],
            Some(("tep", "backup.w2a", &goi_dd)),
        ),
    )
    .await;
    assert_eq!(ma, StatusCode::FORBIDDEN);
    let err: Value = serde_json::from_slice(&err_raw).unwrap();
    assert_eq!(err["error"]["code"], "step_up_required");
    assert!(!tam.0.join(".khoi-phuc-cho").exists());

    // Người dùng không còn trong nguoi_dung.json mới: phiên cũ bị từ chối.
    fs::write(tam.0.join("nguoi_dung.json"), "{\"nguoi\":[]}").unwrap();
    let (ma, _, _) = goi_bytes(
        &app,
        yeu_cau("GET", "/api/khoi-phuc/cho").header(header::COOKIE, &cookie),
        Vec::new(),
    )
    .await;
    assert_eq!(ma, StatusCode::UNAUTHORIZED);
}
#[tokio::test]
async fn sao_luu_khong_mat_khau_khong_co_du_lieu_rieng_va_chan_khach() {
    let tam = ThuMucTam::tao();
    ghi_khoa_khach(&tam.0);
    fs::write(
        tam.0.join("nguoi_dung.json"),
        "{\"dau_rieng\":\"khong-duoc-lo\"}",
    )
    .unwrap();
    fs::write(tam.0.join("vai.json"), "{\"vai\":{}}").unwrap();
    let app = tao_app(&tam.0, &[("WEB2API_ADMIN_KEY", KHOA_QT_GIA)]);

    // Không mật khẩu: đời 1, không dữ liệu riêng nào.
    let (ma, _, goi) = goi_bytes(
        &app,
        yc_admin("POST", "/api/sao-luu").header(header::CONTENT_TYPE, "application/json"),
        b"{}".to_vec(),
    )
    .await;
    assert_eq!(ma, StatusCode::OK);
    assert!(goi.starts_with(b"W2ABACKUP\x01\x00"));
    let chu = String::from_utf8_lossy(&goi);
    assert!(!chu.contains("khong-duoc-lo") && !chu.contains("nguoi_dung.json"));

    // Không khoá: 401. Khoá khách: 403.
    let (ma, _, _) = goi_bytes(
        &app,
        yeu_cau("POST", "/api/sao-luu").header(header::CONTENT_TYPE, "application/json"),
        b"{}".to_vec(),
    )
    .await;
    assert_eq!(ma, StatusCode::UNAUTHORIZED);
    let (ma, _, _) = goi_bytes(
        &app,
        yc_khach("POST", "/api/sao-luu").header(header::CONTENT_TYPE, "application/json"),
        b"{}".to_vec(),
    )
    .await;
    assert_eq!(ma, StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn do_tai_nguyen_tra_shape_va_gioi_han_429() {
    let tam = ThuMucTam::tao();
    let app = tao_app(&tam.0, &[("WEB2API_ADMIN_KEY", KHOA_QT_GIA)]);

    let (ma, dau, j) = goi_rong(&app, yc_admin("POST", "/api/he-thong/do-tai-nguyen")).await;
    assert_eq!(ma, StatusCode::OK);
    assert_eq!(dau[header::CACHE_CONTROL], "no-store");
    assert!(j["luc"].is_string());
    assert!(j["cua_so_cpu_giay"].is_number());
    assert!(j["module"].is_object());
    assert!(j["tong"].is_object());
    assert!(j["do_chuan"].is_object());

    let (ma_2, dau_2, _) = goi_rong(&app, yc_admin("POST", "/api/he-thong/do-tai-nguyen")).await;
    assert_eq!(ma_2, StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(dau_2[header::RETRY_AFTER], "1");
    assert_eq!(dau_2[header::CACHE_CONTROL], "no-store");
}

#[tokio::test]
async fn suc_khoe_module_404_501_va_tu_xa_200() {
    let tam = ThuMucTam::tao();
    let (mock_url, handle) = khoi_chay_mock_http(
        200_u16,
        "OK",
        json!({"data": [{"id": "m1"}]}),
    )
    .await;

    let mod_cuc_bo = tam.0.join("modules").join("mod_cuc_bo");
    fs::create_dir_all(&mod_cuc_bo).unwrap();
    fs::write(
        mod_cuc_bo.join("manifest.json"),
        serde_json::to_vec(&json!({
            "id": "mod_cuc_bo",
            "ten": "Module cuc bo",
            "tien_to": "cb",
            "cung_cap": ["chat"]
        }))
        .unwrap(),
    )
    .unwrap();
    fs::write(
        tam.0.join("modules.json"),
        serde_json::to_vec(&json!({
            "modules": [{"id": "mod_cuc_bo"}]
        }))
        .unwrap(),
    )
    .unwrap();
    ghi_tu_xa_va_bi_mat(&tam.0, &[("tx_ok", "May tu xa", "tx", &mock_url)]);

    let app = tao_app(
        &tam.0,
        &[
            ("WEB2API_ADMIN_KEY", KHOA_QT_GIA),
            ("WEB2API_TEST_CHO_PHEP_LOOPBACK", "1"),
        ],
    );

    let (ma_404, _, j_404) = goi_rong(&app, yc_admin("GET", "/api/modules/khong-co/suc-khoe")).await;
    assert_eq!(ma_404, StatusCode::NOT_FOUND);
    assert_eq!(j_404["error"]["code"], "not_found");

    let (ma_501, _, j_501) = goi_rong(&app, yc_admin("GET", "/api/modules/mod_cuc_bo/suc-khoe")).await;
    assert_eq!(ma_501, StatusCode::NOT_IMPLEMENTED);
    assert_eq!(j_501["error"]["code"], "not_yet_ported");

    let (ma_200, _, j_200) = goi_rong(&app, yc_admin("GET", "/api/modules/tx_ok/suc-khoe")).await;
    assert_eq!(ma_200, StatusCode::OK);
    assert_eq!(j_200["ok"], true);
    assert_eq!(j_200["khoa"][0]["so_model"], 1_u64);
    assert_eq!(j_200["khoa"][0]["khoa"], "…9876");
    assert!(!j_200.to_string().contains("sk-test-secret-key-9876"));

    handle.abort();
}
