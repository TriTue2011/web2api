#![forbid(unsafe_code)]

use std::fs;
use std::net::{Ipv4Addr, SocketAddr};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use axum::Router;
use axum::body::{Body, to_bytes};
use axum::extract::ConnectInfo;
use axum::http::{Request, StatusCode, header};
use may_chu::ky_nang::{chon, danh_sach_bat};
use may_chu::{AppState, cau_hinh::CauHinh, tao_router};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tower::ServiceExt;

const KHOA_QT_GIA: &str = "khoa-quan-tri-mau-0000000000000000000001";
const KHOA_KHACH_GIA: &str = "w2a_KhachTest0000000000000000000000000000000001";
const DANH_SACH: &str = "/api/ky-nang";
const DUONG: &str = "/api/ky-nang/thu-1";
const TU_LIEN_KET: &str = "/api/ky-nang/tu-lien-ket";

struct ThuMucTam(PathBuf);

impl Drop for ThuMucTam {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn bam(b: &[u8]) -> String {
    format!("{:x}", Sha256::digest(b))
}

fn tao_app() -> (ThuMucTam, Router) {
    static DEM: AtomicU64 = AtomicU64::new(0);
    let so = DEM.fetch_add(1, Ordering::Relaxed);
    let p = std::env::temp_dir().join(format!("w2a-ky-nang-{}-{so}", std::process::id()));
    let _ = fs::remove_dir_all(&p);
    fs::create_dir_all(&p).unwrap();
    let tam = ThuMucTam(p);
    let khach = json!({
        "khoa": [{
            "id": "kk_khachtest01",
            "nhan": "Khoá khách kiểm thử",
            "bat": true,
            "pham_vi": ["chat"],
            "bam": bam(KHOA_KHACH_GIA.as_bytes()),
        }]
    });
    fs::write(tam.0.join("khoa_khach.json"), serde_json::to_vec(&khach).unwrap()).unwrap();
    let cau_hinh = CauHinh::tu_tra_cuu(|ten| match ten {
        "WEB2API_DATA" => Some(tam.0.to_string_lossy().into_owned()),
        "WEB2API_ADMIN_KEY" => Some(KHOA_QT_GIA.to_string()),
        _ => None,
    });
    let app = tao_router(AppState::moi(cau_hinh).unwrap());
    (tam, app)
}

fn ky_nang(ten: &str, chu: &str) -> String {
    format!("---\nname: {ten}\ndescription: Mẫu: kiểm thử\nallowed-tools: none\n---\n{chu}\n")
}

async fn goi(
    app: &Router,
    pp: &str,
    duong: &str,
    khoa: Option<&str>,
    than: Value,
) -> (StatusCode, Value) {
    let mut yc = Request::builder()
        .method(pp)
        .uri(duong)
        .header(header::HOST, "testserver")
        .header(header::CONTENT_TYPE, "application/json")
        .extension(ConnectInfo(SocketAddr::from((Ipv4Addr::LOCALHOST, 12345))));
    if let Some(khoa) = khoa {
        yc = yc.header(header::AUTHORIZATION, format!("Bearer {khoa}"));
    }
    let than = if than.is_null() { Body::empty() } else { Body::from(than.to_string()) };
    let resp = app.clone().oneshot(yc.body(than).unwrap()).await.unwrap();
    let ma = resp.status();
    let b = to_bytes(resp.into_body(), 2 * 1024 * 1024).await.unwrap();
    (ma, serde_json::from_slice(&b).unwrap_or(Value::Null))
}

async fn quan_tri(app: &Router, pp: &str, duong: &str, than: Value) -> Value {
    let (ma, v) = goi(app, pp, duong, Some(KHOA_QT_GIA), than).await;
    assert_eq!(ma, StatusCode::OK, "{pp} {duong}: {v}");
    v
}

#[tokio::test]
async fn moi_tuyen_deu_can_quan_tri() {
    let (_tam, app) = tao_app();
    for (pp, duong) in [("GET", DANH_SACH), ("GET", DUONG), ("PUT", DUONG), ("DELETE", DUONG)] {
        let (ma, _) = goi(&app, pp, duong, None, json!({})).await;
        assert_eq!(ma, StatusCode::UNAUTHORIZED, "{pp} {duong}");
        let (ma, _) = goi(&app, pp, duong, Some(KHOA_KHACH_GIA), json!({})).await;
        assert_eq!(ma, StatusCode::FORBIDDEN, "{pp} {duong}");
    }
}

async fn tao_app_raw() -> (
    ThuMucTam,
    Router,
    tokio::sync::mpsc::UnboundedReceiver<(String, bool)>,
    tokio::task::JoinHandle<()>,
) {
    use axum::response::IntoResponse;
    use may_chu::ky_nang::GocRawThu;

    let (tam, _) = tao_app();
    let (gui, nhan) = tokio::sync::mpsc::unbounded_channel();
    let may = Router::new().fallback(move |yc: axum::extract::Request| {
        let gui = gui.clone();
        async move {
            let duong = yc.uri().to_string();
            let co_khoa = yc.headers().contains_key(header::AUTHORIZATION)
                || yc.headers().contains_key(header::COOKIE);
            gui.send((format!("{} {duong}", yc.method()), co_khoa)).unwrap();
            match duong.as_str() {
                "/mau/kho/chinh/muc/SKILL.md" => {
                    ky_nang("'thu-1'", "Chỉ là chữ.").into_response()
                }
                "/mau/kho/chinh/chuyen/SKILL.md" => {
                    (
                        StatusCode::FOUND,
                        [(header::LOCATION, "/mau/kho/chinh/muc/SKILL.md")],
                        "Chữ riêng của máy giả",
                    ).into_response()
                }
                "/mau/kho/chinh/lon/SKILL.md" => {
                    let mut chu = ky_nang("thu-1", "Thử");
                    chu.push_str(&"x".repeat(64 * 1024 + 1 - chu.len()));
                    chu.into_response()
                }
                "/mau/kho/chinh/sai/SKILL.md" => {
                    ky_nang("TEN-SAI", "Chữ riêng của máy giả").into_response()
                }
                "/mau/kho/chinh/trung/SKILL.md" => {
                    ky_nang("tu-lien-ket", "Thử").into_response()
                }
                "/mau/kho/chinh/phan%25tram/SKILL.md" => {
                    ky_nang("'thu-1'", "Chỉ là chữ.").into_response()
                }
                _ => (StatusCode::NOT_FOUND, "Chữ riêng của máy giả").into_response(),
            }
        }
    });
    let lang_nghe = tokio::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
    let SocketAddr::V4(goc) = lang_nghe.local_addr().unwrap() else {
        panic!("Cần địa chỉ IPv4.");
    };
    let viec = tokio::spawn(async move {
        axum::serve(lang_nghe, may).await.unwrap();
    });
    let mut cau_hinh = CauHinh::tu_tra_cuu(|ten| match ten {
        "WEB2API_DATA" => Some(tam.0.to_string_lossy().into_owned()),
        "WEB2API_ADMIN_KEY" => Some(KHOA_QT_GIA.to_string()),
        _ => None,
    });
    cau_hinh.cho_phep_loopback = true;
    let app = tao_router(AppState::moi(cau_hinh).unwrap())
        .layer(axum::Extension(GocRawThu(goc)));
    (tam, app, nhan, viec)
}

#[tokio::test]
async fn xem_truoc_can_quan_tri_va_khong_tai_lien_ket_sai() {
    let (tam, app, mut nhan, viec) = tao_app_raw().await;
    let dung = json!({"lien_ket": "https://github.com/mau/kho/tree/chinh/muc"});
    for (khoa, ma) in [
        (None, StatusCode::UNAUTHORIZED),
        (Some(KHOA_KHACH_GIA), StatusCode::FORBIDDEN),
    ] {
        assert_eq!(goi(&app, "POST", TU_LIEN_KET, khoa, dung.clone()).await.0, ma);
    }
    for lien_ket in [
        "https://ngoai.test/mau/kho/tree/chinh/muc",
        "http://github.com/mau/kho/tree/chinh/muc",
        "https://gia@github.com/mau/kho/tree/chinh/muc",
        "https://gia:gia@github.com/mau/kho/tree/chinh/muc",
        "https://@github.com/mau/kho/tree/chinh/muc",
        "https://github.com.evil.test/mau/kho/tree/chinh/muc",
        "https://github.com:8443/mau/kho/tree/chinh/muc",
        "https://github.com/mau/kho/tree/chinh/bo/../muc",
        "https://github.com/mau/kho/tree/chinh/bo/%2e%2e/muc",
        "https://github.com/mau/kho/tree/chinh//muc",
        "https://github.com/mau/kho/tree/chinh/bo%2fmuc",
        "https://github.com/mau/kho/blob/chinh/muc/khac.md",
        "https://raw.githubusercontent.com/mau/kho/chinh/muc/khac.md",
        "https://raw.githubusercontent.com/mau/kho/chinh/muc/SKILL.md?tham_so=gia",
    ] {
        let (ma, v) = goi(
            &app, "POST", TU_LIEN_KET, Some(KHOA_QT_GIA), json!({"lien_ket": lien_ket}),
        ).await;
        assert_eq!(ma, StatusCode::BAD_REQUEST, "{lien_ket}");
        assert!(!v.to_string().contains(lien_ket));
    }
    assert!(nhan.try_recv().is_err());
    assert!(!tam.0.join("ky_nang").exists());
    viec.abort();
}

#[tokio::test]
async fn ba_dang_lien_ket_chi_xem_truoc_mot_tep() {
    let (tam, app, mut nhan, viec) = tao_app_raw().await;
    let chu = ky_nang("'thu-1'", "Chỉ là chữ.");
    for lien_ket in [
        "https://github.com/mau/kho/blob/chinh/muc/SKILL.md",
        "https://github.com/mau/kho/tree/chinh/muc",
        "https://raw.githubusercontent.com/mau/kho/chinh/muc/SKILL.md",
    ] {
        let v = quan_tri(&app, "POST", TU_LIEN_KET, json!({"lien_ket": lien_ket})).await;
        assert_eq!(v, json!({
            "ten": "thu-1",
            "mo_ta": "Mẫu: kiểm thử",
            "noi_dung": chu,
            "co": chu.len(),
            "sha256": bam(chu.as_bytes()),
            "lien_ket": lien_ket,
        }));
        assert_eq!(
            nhan.try_recv().unwrap(),
            ("GET /mau/kho/chinh/muc/SKILL.md".to_string(), false),
        );
        assert!(nhan.try_recv().is_err());
        assert!(!tam.0.join("ky_nang").exists());
        assert!(danh_sach_bat(&tam.0).unwrap().is_empty());
    }
    viec.abort();
}

#[tokio::test]
async fn khong_theo_chuyen_huong_va_tu_choi_tep_sai() {
    let (tam, app, mut nhan, viec) = tao_app_raw().await;
    for (muc, cho) in [
        ("chuyen", StatusCode::BAD_GATEWAY),
        ("khong-co", StatusCode::BAD_GATEWAY),
        ("lon", StatusCode::PAYLOAD_TOO_LARGE),
        ("sai", StatusCode::BAD_REQUEST),
        ("trung", StatusCode::BAD_REQUEST),
    ] {
        let lien_ket = format!("https://github.com/mau/kho/tree/chinh/{muc}");
        let (ma, v) = goi(
            &app, "POST", TU_LIEN_KET, Some(KHOA_QT_GIA), json!({"lien_ket": lien_ket}),
        ).await;
        assert_eq!(ma, cho, "{muc}: {v}");
        assert!(!v.to_string().contains(&lien_ket));
        assert!(!v.to_string().contains("Chữ riêng của máy giả"));
        assert_eq!(
            nhan.try_recv().unwrap(),
            (format!("GET /mau/kho/chinh/{muc}/SKILL.md"), false),
        );
        assert!(nhan.try_recv().is_err());
    }
    // Chưa có kỹ năng cũ cùng tên thì PUT vẫn bị cấm tạo mới, không phải 405.
    let (ma, _) = goi(
        &app, "PUT", TU_LIEN_KET, Some(KHOA_QT_GIA),
        json!({"noi_dung": ky_nang("tu-lien-ket", "Thử")}),
    ).await;
    assert_eq!(ma, StatusCode::BAD_REQUEST);
    assert!(!tam.0.join("ky_nang").exists());

    // Thư mục có dấu phần trăm thật: liên kết biểu diễn bằng %25 vẫn tải được.
    let v = quan_tri(&app, "POST", TU_LIEN_KET,
        json!({"lien_ket": "https://github.com/mau/kho/tree/chinh/phan%25tram"})).await;
    assert_eq!(v["ten"], "thu-1");
    assert_eq!(
        nhan.try_recv().unwrap(),
        ("GET /mau/kho/chinh/phan%25tram/SKILL.md".to_string(), false),
    );
    viec.abort();
}

#[tokio::test]
async fn ky_nang_cu_ten_tu_lien_ket_van_xem_sua_xoa_duoc() {
    let (tam, app) = tao_app();
    let muc = tam.0.join("ky_nang/tu-lien-ket");
    fs::create_dir_all(&muc).unwrap();
    let cu = ky_nang("tu-lien-ket", "Bản cũ");
    fs::write(muc.join("SKILL.md"), &cu).unwrap();

    let v = quan_tri(&app, "GET", TU_LIEN_KET, Value::Null).await;
    assert_eq!(v["noi_dung"], cu);
    let ds = quan_tri(&app, "GET", DANH_SACH, Value::Null).await;
    assert_eq!(ds["ky_nang"][0]["ten"], "tu-lien-ket");

    let moi = ky_nang("tu-lien-ket", "Bản mới");
    quan_tri(&app, "PUT", TU_LIEN_KET, json!({"noi_dung": moi, "bat": true, "sha256_cu": v["sha256"]})).await;
    assert_eq!(quan_tri(&app, "GET", TU_LIEN_KET, Value::Null).await["noi_dung"], moi);
    assert_eq!(danh_sach_bat(&tam.0).unwrap().len(), 1);
    assert_eq!(chon(&tam.0, &["tu-lien-ket"], usize::MAX).unwrap(), vec![moi]);

    quan_tri(&app, "DELETE", TU_LIEN_KET, Value::Null).await;
    assert!(!muc.join("SKILL.md").exists());
    let (ma, _) = goi(&app, "GET", TU_LIEN_KET, Some(KHOA_QT_GIA), Value::Null).await;
    assert_eq!(ma, StatusCode::NOT_FOUND);
    // Xoá xong không tạo lại được bằng tên đã dành cho đường xem trước.
    let (ma, _) = goi(&app, "PUT", TU_LIEN_KET, Some(KHOA_QT_GIA),
        json!({"noi_dung": ky_nang("tu-lien-ket", "Thử")})).await;
    assert_eq!(ma, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn xoa_giua_luc_put_dang_doc_than_thi_khong_tao_lai_ten_danh_rieng() {
    use futures_util::StreamExt;

    let (tam, app) = tao_app();
    let muc = tam.0.join("ky_nang/tu-lien-ket");
    fs::create_dir_all(&muc).unwrap();
    fs::write(muc.join("SKILL.md"), ky_nang("tu-lien-ket", "Bản cũ")).unwrap();

    // Thân PUT gửi làm hai khúc: khúc đầu tới trước, khúc sau chỉ gửi sau khi DELETE xong.
    let than = json!({"noi_dung": ky_nang("tu-lien-ket", "Bản mới")}).to_string();
    let mut cat = than.len() / 2;
    while !than.is_char_boundary(cat) {
        cat += 1;
    }
    let (gui, nhan) = tokio::sync::mpsc::unbounded_channel::<String>();
    gui.send(than[..cat].to_string()).unwrap();
    let dong = futures_util::stream::unfold(nhan, |mut nhan| async move {
        nhan.recv().await.map(|khuc| (Ok::<_, std::io::Error>(khuc), nhan))
    });
    let yc = Request::builder()
        .method("PUT")
        .uri(TU_LIEN_KET)
        .header(header::HOST, "testserver")
        .header(header::CONTENT_TYPE, "application/json")
        .header(header::AUTHORIZATION, format!("Bearer {KHOA_QT_GIA}"))
        .extension(ConnectInfo(SocketAddr::from((Ipv4Addr::LOCALHOST, 12345))))
        .body(Body::from_stream(dong.map(|k| k)))
        .unwrap();
    let viec = tokio::spawn(app.clone().oneshot(yc));
    // Chờ PUT qua bước kiểm tên và đang chờ khúc thân còn lại.
    tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    quan_tri(&app, "DELETE", TU_LIEN_KET, Value::Null).await;
    gui.send(than[cat..].to_string()).unwrap();
    drop(gui);
    let resp = viec.await.unwrap().unwrap();
    assert_eq!(resp.status(), StatusCode::BAD_REQUEST);
    assert!(!muc.join("SKILL.md").exists(), "không tạo lại kỹ năng bằng tên đã dành riêng");
}

#[tokio::test]
async fn them_doc_sua_xoa() {
    let (tam, app) = tao_app();
    let tep = tam.0.join("ky_nang/thu-1/SKILL.md");
    let so = tam.0.join("ky_nang/bat.json");
    let chu = ky_nang("thu-1", "# Nội dung\n\nChỉ là chữ.");
    let v = quan_tri(&app, "PUT", DUONG, json!({"noi_dung": chu})).await;
    assert_eq!(v["bat"], false);
    assert_eq!(fs::read_to_string(&tep).unwrap(), chu);
    assert!(danh_sach_bat(&tam.0).unwrap().is_empty());

    let v = quan_tri(&app, "PUT", DUONG, json!({"noi_dung": chu, "bat": true, "sha256_cu": v["sha256"]})).await;
    assert_eq!(v["bat"], true);
    let b = bam(chu.as_bytes());
    let so_bat: Value = serde_json::from_slice(&fs::read(&so).unwrap()).unwrap();
    assert_eq!(so_bat, json!({"thu-1": b}));

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        for p in [&tep, &so] {
            assert_eq!(fs::metadata(p).unwrap().permissions().mode() & 0o777, 0o600);
        }
    }

    let ds = quan_tri(&app, "GET", DANH_SACH, Value::Null).await;
    assert_eq!(ds["ky_nang"], json!([{
        "ten": "thu-1", "mo_ta": "Mẫu: kiểm thử", "bat": true,
        "co": chu.len(), "sha256": b,
    }]));
    let v = quan_tri(&app, "GET", DUONG, Value::Null).await;
    assert_eq!(v["noi_dung"], chu);
    assert_eq!(v["bat"], true);
    let ds = danh_sach_bat(&tam.0).unwrap();
    assert_eq!(ds.len(), 1);
    assert_eq!(ds[0].ten, "thu-1");
    assert_eq!(ds[0].noi_dung, chu);

    let moi = ky_nang("thu-1", "Nội dung mới.");
    let v = quan_tri(&app, "PUT", DUONG, json!({"noi_dung": moi, "bat": true, "sha256_cu": v["sha256"]})).await;
    assert_eq!(v["bat"], true);
    assert_eq!(fs::read_to_string(&tep).unwrap(), moi);
    let v = quan_tri(&app, "GET", DUONG, Value::Null).await;
    assert_eq!(v["noi_dung"], moi);
    assert_eq!(v["sha256"], bam(moi.as_bytes()));

    let v = quan_tri(&app, "DELETE", DUONG, Value::Null).await;
    assert_eq!(v["ok"], true);
    assert!(!tep.exists());
    let so_bat: Value = serde_json::from_slice(&fs::read(&so).unwrap()).unwrap();
    assert_eq!(so_bat, json!({}));
    assert!(danh_sach_bat(&tam.0).unwrap().is_empty());
    let ds = quan_tri(&app, "GET", DANH_SACH, Value::Null).await;
    assert_eq!(ds["ky_nang"], json!([]));
    for pp in ["GET", "DELETE"] {
        let (ma, _) = goi(&app, pp, DUONG, Some(KHOA_QT_GIA), Value::Null).await;
        assert_eq!(ma, StatusCode::NOT_FOUND);
    }
}

#[tokio::test]
async fn sua_dong_thoi_bam_cu_thi_409_khong_ghi_de() {
    let (tam, app) = tao_app();
    let tep = tam.0.join("ky_nang/thu-1/SKILL.md");
    let cu = ky_nang("thu-1", "Bản đầu");
    let cua_a = ky_nang("thu-1", "A sửa nội dung");
    let cua_b = ky_nang("thu-1", "B sửa từ bản cũ");
    quan_tri(&app, "PUT", DUONG, json!({"noi_dung": cu})).await;

    // Cả hai mở cùng một phiên bản trước khi A lưu.
    let a = quan_tri(&app, "GET", DUONG, Value::Null).await;
    let b = quan_tri(&app, "GET", DUONG, Value::Null).await;
    assert_eq!(a["noi_dung"], cu);
    assert_eq!(b["noi_dung"], cu);
    assert_eq!(a["sha256"], bam(cu.as_bytes()));
    assert_eq!(b["sha256"], a["sha256"]);
    quan_tri(&app, "PUT", DUONG, json!({"noi_dung": cua_a, "sha256_cu": a["sha256"]})).await;
    // B còn cầm băm cũ: 409 và bản của A nguyên vẹn.
    let (ma, _) = goi(
        &app, "PUT", DUONG, Some(KHOA_QT_GIA),
        json!({"noi_dung": cua_b, "sha256_cu": b["sha256"]}),
    ).await;
    assert_eq!(ma, StatusCode::CONFLICT);
    assert_eq!(fs::read_to_string(&tep).unwrap(), cua_a);
    // Thiếu băm khi cập nhật cũng 409.
    let (ma, _) = goi(&app, "PUT", DUONG, Some(KHOA_QT_GIA), json!({"noi_dung": cua_b})).await;
    assert_eq!(ma, StatusCode::CONFLICT);
    assert_eq!(fs::read_to_string(&tep).unwrap(), cua_a);

    // Đã bị xoá từ lúc đọc: gửi lại kèm băm cũ không tạo lại lặng lẽ.
    let da_mo = quan_tri(&app, "GET", DUONG, Value::Null).await;
    assert_eq!(da_mo["noi_dung"], cua_a);
    quan_tri(&app, "DELETE", DUONG, Value::Null).await;
    let (ma, _) = goi(
        &app, "PUT", DUONG, Some(KHOA_QT_GIA),
        json!({"noi_dung": cua_b, "sha256_cu": da_mo["sha256"]}),
    ).await;
    assert_eq!(ma, StatusCode::CONFLICT);
    assert!(!tep.exists());
}

#[tokio::test]
async fn tu_choi_ten_va_phan_dau_sai() {
    let (tam, app) = tao_app();
    for (duong, chu) in [
        ("/api/ky-nang/..%2Fx", ky_nang("../x", "Thử")),
        ("/api/ky-nang/A%20B", ky_nang("A B", "Thử")),
        (DUONG, ky_nang("ten-khac", "Thử")),
        (DUONG, "---\nname: thu-1\n---\nThử".to_string()),
        (DUONG, "---\nname: thu-1\ndescription:   \n---\nThử".to_string()),
        (DUONG, "---\ndescription: Thử\n---\nThử".to_string()),
        (DUONG, format!("\n{}", ky_nang("thu-1", "Thử"))),
        (DUONG, "---\nname: thu-1\ndescription: Thử\n".to_string()),
        (DUONG, "---\nname: thu-1\nname: thu-1\ndescription: Thử\n---\n".to_string()),
    ] {
        let (ma, _) = goi(&app, "PUT", duong, Some(KHOA_QT_GIA), json!({"noi_dung": chu, "bat": true})).await;
        assert_eq!(ma, StatusCode::BAD_REQUEST, "{duong}");
    }
    let ten = "a".repeat(65);
    let (ma, _) = goi(
        &app, "PUT", &format!("{DANH_SACH}/{ten}"), Some(KHOA_QT_GIA),
        json!({"noi_dung": ky_nang(&ten, "Thử")}),
    ).await;
    assert_eq!(ma, StatusCode::BAD_REQUEST);
    assert!(!tam.0.join("x/SKILL.md").exists());
    assert_eq!(quan_tri(&app, "GET", DANH_SACH, Value::Null).await["ky_nang"], json!([]));
}

#[tokio::test]
async fn tran_tinh_theo_byte_cua_ca_tep() {
    let (tam, app) = tao_app();
    let mut chu = ky_nang("thu-1", "Chữ có dấu");
    chu.push_str(&"x".repeat(64 * 1024 - chu.len()));
    quan_tri(&app, "PUT", DUONG, json!({"noi_dung": chu})).await;
    let (ma, _) = goi(
        &app, "PUT", DUONG, Some(KHOA_QT_GIA),
        json!({"noi_dung": format!("{chu}x"), "bat": true}),
    ).await;
    assert_eq!(ma, StatusCode::PAYLOAD_TOO_LARGE);
    assert_eq!(fs::read_to_string(tam.0.join("ky_nang/thu-1/SKILL.md")).unwrap(), chu);
    assert!(danh_sach_bat(&tam.0).unwrap().is_empty());
}

#[tokio::test]
async fn du_200_van_sua_duoc_nhung_khong_them_duoc() {
    let (tam, app) = tao_app();
    for i in 0..200 {
        let ten = format!("thu-{i}");
        let p = tam.0.join("ky_nang").join(&ten);
        fs::create_dir_all(&p).unwrap();
        fs::write(p.join("SKILL.md"), ky_nang(&ten, "Thử")).unwrap();
    }
    let (ma, _) = goi(
        &app, "PUT", "/api/ky-nang/moi", Some(KHOA_QT_GIA),
        json!({"noi_dung": ky_nang("moi", "Thử")}),
    ).await;
    assert_eq!(ma, StatusCode::CONFLICT);
    assert!(!tam.0.join("ky_nang/moi/SKILL.md").exists());
    let da_mo = quan_tri(&app, "GET", DUONG, Value::Null).await;
    let chu = ky_nang("thu-1", "Đã sửa");
    quan_tri(&app, "PUT", DUONG, json!({"noi_dung": chu, "sha256_cu": da_mo["sha256"]})).await;
    assert_eq!(quan_tri(&app, "GET", DUONG, Value::Null).await["noi_dung"], chu);
}

#[tokio::test]
async fn doi_chu_phai_bat_lai() {
    let (tam, app) = tao_app();
    let cu = ky_nang("thu-1", "Bản đầu");
    let moi = ky_nang("thu-1", "Bản sau");
    let v = quan_tri(&app, "PUT", DUONG, json!({"noi_dung": cu, "bat": true})).await;
    let v = quan_tri(&app, "PUT", DUONG, json!({"noi_dung": cu, "sha256_cu": v["sha256"]})).await;
    assert_eq!(v["bat"], true);
    let v = quan_tri(&app, "PUT", DUONG, json!({"noi_dung": moi, "sha256_cu": v["sha256"]})).await;
    assert_eq!(v["bat"], false);
    let v = quan_tri(&app, "GET", DUONG, Value::Null).await;
    assert_eq!(v["bat"], false);
    assert!(danh_sach_bat(&tam.0).unwrap().is_empty());
    assert!(chon(&tam.0, &["thu-1"], usize::MAX).unwrap().is_empty());

    quan_tri(&app, "PUT", DUONG, json!({"noi_dung": moi, "bat": true, "sha256_cu": v["sha256"]})).await;
    fs::write(tam.0.join("ky_nang/thu-1/SKILL.md"), &cu).unwrap();
    let v = quan_tri(&app, "GET", DUONG, Value::Null).await;
    assert_eq!(v["bat"], false);
    assert!(danh_sach_bat(&tam.0).unwrap().is_empty());
    assert!(chon(&tam.0, &["thu-1"], usize::MAX).unwrap().is_empty());

    // Ghi lại bản từng bật cũng không được tự khôi phục băm cũ.
    let v = quan_tri(&app, "PUT", DUONG, json!({"noi_dung": moi, "sha256_cu": v["sha256"]})).await;
    assert_eq!(v["bat"], false);
    assert!(danh_sach_bat(&tam.0).unwrap().is_empty());
}

#[tokio::test]
async fn tep_hong_khong_chan_ky_nang_khac() {
    let (tam, app) = tao_app();
    let a = ky_nang("a", "Một");
    let b = ky_nang("b", "Hai");
    for (ten, chu) in [("a", &a), ("b", &b)] {
        quan_tri(&app, "PUT", &format!("{DANH_SACH}/{ten}"), json!({"noi_dung": chu, "bat": true})).await;
    }
    let kho = tam.0.join("ky_nang");
    fs::create_dir(kho.join("c")).unwrap();
    fs::write(kho.join("c/SKILL.md"), "Thiếu phần đầu").unwrap();
    for hong in [b"---\nname: a\n---\n".to_vec(), vec![0xff], vec![b'x'; 64 * 1024 + 1]] {
        fs::write(kho.join("a/SKILL.md"), hong).unwrap();
        let ds = quan_tri(&app, "GET", DANH_SACH, Value::Null).await;
        assert_eq!(ds["hong"], json!(["a", "c"]));
        assert_eq!(ds["ky_nang"].as_array().unwrap().len(), 1);
        assert_eq!(ds["ky_nang"][0]["ten"], "b");
        assert_eq!(ds["ky_nang"][0]["bat"], true);
        let bat = danh_sach_bat(&tam.0).unwrap();
        assert_eq!(bat.len(), 1);
        assert_eq!(bat[0].ten, "b");
        // Kỹ năng a hỏng không chặn b đang bật.
        assert_eq!(chon(&tam.0, &["a", "b"], usize::MAX).unwrap(), vec![b.clone()]);
    }
}

#[tokio::test]
async fn chon_bo_qua_tep_dang_bat_khong_doc_duoc() {
    let (tam, app) = tao_app();
    let chu = ky_nang("thu-1", "Bản hợp lệ");
    quan_tri(&app, "PUT", DUONG, json!({"noi_dung": chu, "bat": true})).await;
    let tep = tam.0.join("ky_nang/thu-1/SKILL.md");
    fs::remove_file(&tep).unwrap();
    assert!(chon(&tam.0, &["thu-1"], usize::MAX).unwrap().is_empty());
    fs::create_dir(&tep).unwrap();
    assert!(chon(&tam.0, &["thu-1"], usize::MAX).unwrap().is_empty());
    fs::remove_dir(&tep).unwrap();
    fs::write(&tep, &chu).unwrap();
    assert_eq!(chon(&tam.0, &["thu-1"], usize::MAX).unwrap(), vec![chu]);
}

#[cfg(unix)]
#[tokio::test]
async fn chon_bao_loi_khi_tep_dang_bat_mat_quyen_doc() {
    use std::os::unix::fs::PermissionsExt;

    let (tam, app) = tao_app();
    let chu = ky_nang("thu-1", "Bản hợp lệ");
    quan_tri(&app, "PUT", DUONG, json!({"noi_dung": chu, "bat": true})).await;
    let tep = tam.0.join("ky_nang/thu-1/SKILL.md");
    let quyen = fs::metadata(&tep).unwrap().permissions();
    fs::set_permissions(&tep, fs::Permissions::from_mode(0o000)).unwrap();
    let doc_duoc = fs::File::open(&tep).is_ok();
    let kq = chon(&tam.0, &["thu-1"], usize::MAX);
    fs::set_permissions(&tep, quyen).unwrap();
    // Tài khoản đặc quyền vẫn có thể đọc tệp.
    if !doc_duoc {
        assert_eq!(kq.unwrap_err().ma, 503);
    }
    assert_eq!(chon(&tam.0, &["thu-1"], usize::MAX).unwrap(), vec![chu]);
}

#[tokio::test]
async fn thay_tep_qua_co_khong_tu_bat_lai() {
    let (tam, app) = tao_app();
    let tep = tam.0.join("ky_nang/thu-1/SKILL.md");
    let chu = ky_nang("thu-1", "Bản hợp lệ");
    quan_tri(&app, "PUT", DUONG, json!({"noi_dung": chu, "bat": true})).await;
    fs::write(&tep, vec![b'x'; 64 * 1024 + 1]).unwrap();

    let ds = quan_tri(&app, "GET", DANH_SACH, Value::Null).await;
    assert_eq!(ds["hong"], json!(["thu-1"]));
    let v = quan_tri(&app, "PUT", DUONG, json!({"noi_dung": chu, "sha256_cu": ds["sha256_hong"]["thu-1"]})).await;
    assert_eq!(v["bat"], false);
    assert_eq!(fs::read_to_string(&tep).unwrap(), chu);
    assert_eq!(quan_tri(&app, "GET", DUONG, Value::Null).await["bat"], false);
    assert!(danh_sach_bat(&tam.0).unwrap().is_empty());

    fs::write(&tep, vec![b'x'; 64 * 1024 + 1]).unwrap();
    let ds = quan_tri(&app, "GET", DANH_SACH, Value::Null).await;
    let v = quan_tri(&app, "PUT", DUONG, json!({"noi_dung": chu, "bat": true, "sha256_cu": ds["sha256_hong"]["thu-1"]})).await;
    assert_eq!(v["bat"], true);
    assert_eq!(chon(&tam.0, &["thu-1"], usize::MAX).unwrap(), vec![chu.clone()]);

    // Tệp cũ lớn hơn 16 * TRAN_BYTE vẫn sửa được khi gửi đúng băm của nó.
    let lon = vec![b'x'; 16 * 64 * 1024 + 1];
    fs::write(&tep, &lon).unwrap();
    let ds = quan_tri(&app, "GET", DANH_SACH, Value::Null).await;
    let v = quan_tri(&app, "PUT", DUONG, json!({"noi_dung": chu, "bat": true, "sha256_cu": ds["sha256_hong"]["thu-1"]})).await;
    assert_eq!(v["bat"], true);
    assert_eq!(fs::read_to_string(&tep).unwrap(), chu);
}

#[tokio::test]
async fn sua_tep_sai_utf8_hoac_phan_dau_bang_bam_tu_danh_sach() {
    let (tam, app) = tao_app();
    let tep = tam.0.join("ky_nang/thu-1/SKILL.md");
    let chu = ky_nang("thu-1", "Bản hợp lệ");
    let mut v = quan_tri(&app, "PUT", DUONG, json!({"noi_dung": chu, "bat": true})).await;
    for hong in [vec![0xff], b"---\nname: thu-1\n---\n".to_vec()] {
        assert_eq!(v["bat"], true);
        fs::write(&tep, &hong).unwrap();
        let ds = quan_tri(&app, "GET", DANH_SACH, Value::Null).await;
        assert_eq!(ds["hong"], json!(["thu-1"]));
        assert_eq!(ds["ky_nang"], json!([]));
        assert_eq!(ds["sha256_hong"], json!({"thu-1": bam(&hong)}));

        let (ma, _) = goi(&app, "PUT", DUONG, Some(KHOA_QT_GIA), json!({"noi_dung": chu})).await;
        assert_eq!(ma, StatusCode::CONFLICT);
        assert_eq!(fs::read(&tep).unwrap(), hong);

        let sua = quan_tri(&app, "PUT", DUONG,
            json!({"noi_dung": chu, "sha256_cu": ds["sha256_hong"]["thu-1"]})).await;
        assert_eq!(sua["bat"], false);
        assert_eq!(fs::read_to_string(&tep).unwrap(), chu);
        assert_eq!(quan_tri(&app, "GET", DUONG, Value::Null).await["bat"], false);
        assert!(danh_sach_bat(&tam.0).unwrap().is_empty());

        fs::write(&tep, &hong).unwrap();
        let ds = quan_tri(&app, "GET", DANH_SACH, Value::Null).await;
        v = quan_tri(&app, "PUT", DUONG,
            json!({"noi_dung": chu, "bat": true, "sha256_cu": ds["sha256_hong"]["thu-1"]})).await;
        assert_eq!(v["bat"], true);
        assert_eq!(chon(&tam.0, &["thu-1"], usize::MAX).unwrap(), vec![chu.clone()]);
    }
}

#[tokio::test]
async fn xem_tep_hong_tra_bam_de_put_thay_the() {
    let (tam, app) = tao_app();
    let tep = tam.0.join("ky_nang/thu-1/SKILL.md");
    let chu = ky_nang("thu-1", "Bản hợp lệ");
    quan_tri(&app, "PUT", DUONG, json!({"noi_dung": chu, "bat": true})).await;
    // Quá cỡ, sai UTF-8 và sai phần đầu đều phải đọc được băm qua API xem từng kỹ năng.
    for hong in [vec![b'x'; 64 * 1024 + 1], vec![0xff], b"---\nname: thu-1\n---\n".to_vec()] {
        fs::write(&tep, &hong).unwrap();
        let xem = quan_tri(&app, "GET", DUONG, Value::Null).await;
        assert_eq!(xem["ten"], "thu-1");
        assert_eq!(xem["hong"], true);
        assert_eq!(xem["bat"], false);
        assert!(xem["loi"].as_str().is_some_and(|loi| !loi.is_empty()));
        // Lấy băm từ phản hồi của API, không tự tính từ tệp trên đĩa.
        let bam_hong = xem["sha256"].clone();
        assert!(bam_hong.as_str().is_some_and(|bam| bam.len() == 64));

        // PUT thiếu băm vẫn bị 409 và không ghi đè tệp hỏng.
        let (ma, _) = goi(&app, "PUT", DUONG, Some(KHOA_QT_GIA), json!({"noi_dung": chu})).await;
        assert_eq!(ma, StatusCode::CONFLICT);
        assert_eq!(fs::read(&tep).unwrap(), hong);

        // Gửi lại đúng băm API vừa trả thì thay thế được.
        let sua = quan_tri(&app, "PUT", DUONG,
            json!({"noi_dung": chu, "bat": true, "sha256_cu": bam_hong})).await;
        assert_eq!(sua["bat"], true);
        assert_eq!(fs::read_to_string(&tep).unwrap(), chu);
        assert_eq!(quan_tri(&app, "GET", DUONG, Value::Null).await["bat"], true);
    }
}

#[tokio::test]
async fn tep_hong_doi_sau_khi_xem_danh_sach_thi_409() {
    let (tam, app) = tao_app();
    let muc = tam.0.join("ky_nang/thu-1");
    fs::create_dir_all(&muc).unwrap();
    let tep = muc.join("SKILL.md");
    let chu = ky_nang("thu-1", "Bản sửa");
    let moi = ky_nang("thu-1", "Bản vừa được lưu");
    for hong in [vec![0xff], "Thiếu phần đầu".as_bytes().to_vec(), vec![b'x'; 64 * 1024 + 1]] {
        fs::write(&tep, hong).unwrap();
        let ds = quan_tri(&app, "GET", DANH_SACH, Value::Null).await;
        let bam_cu = ds["sha256_hong"]["thu-1"].as_str().expect("băm tệp hỏng");
        quan_tri(&app, "PUT", DUONG, json!({"noi_dung": moi, "bat": true, "sha256_cu": bam_cu})).await;

        let (ma, _) = goi(&app, "PUT", DUONG, Some(KHOA_QT_GIA),
            json!({"noi_dung": chu, "sha256_cu": bam_cu})).await;
        assert_eq!(ma, StatusCode::CONFLICT);
        assert_eq!(fs::read_to_string(&tep).unwrap(), moi);
        assert_eq!(chon(&tam.0, &["thu-1"], usize::MAX).unwrap(), vec![moi.clone()]);
    }
}

#[tokio::test]
async fn don_so_khi_tep_bi_xoa_ngoai_kho() {
    let (tam, app) = tao_app();
    let kho = tam.0.join("ky_nang");
    let mut so = json!({});
    for i in 0..200 {
        let ten = format!("thu-{i}");
        let chu = ky_nang(&ten, "Thử");
        let muc = kho.join(&ten);
        fs::create_dir_all(&muc).unwrap();
        fs::write(muc.join("SKILL.md"), &chu).unwrap();
        so[&ten] = json!(bam(chu.as_bytes()));
    }
    let tep_so = kho.join("bat.json");
    fs::write(&tep_so, serde_json::to_vec(&so).unwrap()).unwrap();
    fs::remove_file(kho.join("thu-0/SKILL.md")).unwrap();

    let moi = ky_nang("moi", "Mới");
    let v = quan_tri(&app, "PUT", "/api/ky-nang/moi", json!({"noi_dung": moi, "bat": true})).await;
    assert_eq!(v["bat"], true);
    let mut da_ghi: Value = serde_json::from_slice(&fs::read(&tep_so).unwrap()).unwrap();
    assert_eq!(da_ghi.as_object().unwrap().len(), 200);
    assert!(da_ghi.get("thu-0").is_none());
    assert_eq!(da_ghi["moi"], bam(moi.as_bytes()));
    assert_eq!(danh_sach_bat(&tam.0).unwrap().len(), 200);
    assert_eq!(chon(&tam.0, &["moi"], usize::MAX).unwrap(), vec![moi]);

    // Sổ vượt trần do bản cũ ghi vẫn đọc được khi chỉ thừa mục đã mất.
    da_ghi["thu-0"] = so["thu-0"].clone();
    fs::write(&tep_so, serde_json::to_vec(&da_ghi).unwrap()).unwrap();
    assert_eq!(danh_sach_bat(&tam.0).unwrap().len(), 200);
    assert_eq!(quan_tri(&app, "GET", DUONG, Value::Null).await["bat"], true);
}

#[cfg(unix)]
#[tokio::test]
async fn ghi_va_xoa_that_bai_khong_lam_tat_ky_nang() {
    use std::os::unix::fs::PermissionsExt;

    let (tam, app) = tao_app();
    let cu = ky_nang("thu-1", "Bản đầu");
    quan_tri(&app, "PUT", DUONG, json!({"noi_dung": cu, "bat": true})).await;
    let muc = tam.0.join("ky_nang/thu-1");
    let tep = muc.join("SKILL.md");
    let quyen = fs::metadata(&muc).unwrap().permissions();
    fs::set_permissions(&muc, fs::Permissions::from_mode(0o500)).unwrap();

    // Tài khoản đặc quyền vẫn có thể ghi vào thư mục chỉ đọc.
    let thu = muc.join("thu-quyen");
    if fs::File::create_new(&thu).is_ok() {
        fs::remove_file(thu).unwrap();
        fs::set_permissions(&muc, quyen).unwrap();
        return;
    }
    for pp in ["PUT", "DELETE"] {
        let than = json!({"noi_dung": ky_nang("thu-1", "Bản sau"), "sha256_cu": bam(cu.as_bytes())});
        let (ma, _) = goi(&app, pp, DUONG, Some(KHOA_QT_GIA), than).await;
        assert_eq!(ma, StatusCode::SERVICE_UNAVAILABLE, "{pp}");
        assert_eq!(fs::read_to_string(&tep).unwrap(), cu);
        assert_eq!(quan_tri(&app, "GET", DUONG, Value::Null).await["bat"], true);
        assert_eq!(chon(&tam.0, &["thu-1"], usize::MAX).unwrap(), vec![cu.clone()]);
    }
    fs::set_permissions(&muc, quyen).unwrap();
}

#[tokio::test]
async fn ghi_so_that_bai_khong_lam_mat_noi_dung_cu() {
    let (tam, app) = tao_app();
    let cu = ky_nang("thu-1", "Bản đầu");
    let moi = ky_nang("thu-1", "Bản sau");
    quan_tri(&app, "PUT", DUONG, json!({"noi_dung": cu})).await;

    let kho = tam.0.join("ky_nang");
    let tep = kho.join("thu-1/SKILL.md");
    let tep_so = kho.join("bat.json");
    // Sổ còn đọc được nhưng thêm băm mới sẽ vượt trần ghi.
    let so = serde_json::to_vec(&json!({"thu-2": "a".repeat(64 * 1024 - 32)})).unwrap();
    assert!(so.len() <= 64 * 1024);
    fs::write(&tep_so, &so).unwrap();
    let (ma, _) = goi(
        &app, "PUT", DUONG, Some(KHOA_QT_GIA),
        json!({"noi_dung": moi, "bat": true, "sha256_cu": bam(cu.as_bytes())}),
    ).await;
    assert_eq!(ma, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(fs::read_to_string(&tep).unwrap(), cu);
    assert_eq!(fs::read(&tep_so).unwrap(), so);
    assert_eq!(fs::read_dir(kho.join("thu-1")).unwrap().count(), 1);
    let v = quan_tri(&app, "GET", DUONG, Value::Null).await;
    assert_eq!(v["noi_dung"], cu);
    assert_eq!(v["bat"], false);
}

#[tokio::test]
async fn chon_dung_thu_tu_va_tran_ky_tu() {
    let (tam, app) = tao_app();
    let a = ky_nang("a", "Một");
    let b = ky_nang("b", "Hai chữ có dấu");
    let c = ky_nang("c", "Đang tắt");
    for (ten, chu, bat) in [("a", &a, true), ("b", &b, true), ("c", &c, false)] {
        quan_tri(
            &app, "PUT", &format!("{DANH_SACH}/{ten}"),
            json!({"noi_dung": chu, "bat": bat}),
        ).await;
    }
    let ten = ["c", "khong-co", "b", "a"];
    let dau = b.chars().count();
    let tong = dau + a.chars().count();
    assert!(chon(&tam.0, &ten, 0).unwrap().is_empty());
    assert!(chon(&tam.0, &ten, dau - 1).unwrap().is_empty());
    assert_eq!(chon(&tam.0, &ten, dau).unwrap(), vec![b.clone()]);
    assert_eq!(chon(&tam.0, &ten, tong - 1).unwrap(), vec![b.clone()]);
    assert_eq!(chon(&tam.0, &ten, tong).unwrap(), vec![b, a]);
}

#[cfg(unix)]
#[tokio::test]
async fn bo_qua_lien_ket_va_tep_khong_thuong_khi_liet_ke() {
    use std::os::unix::fs::symlink;

    let (tam, app) = tao_app();
    let kho = tam.0.join("ky_nang");
    let ngoai = tam.0.join("ngoai");
    fs::write(&ngoai, ky_nang("a", "Không đọc")).unwrap();
    fs::create_dir_all(kho.join("a")).unwrap();
    symlink(&ngoai, kho.join("a/SKILL.md")).unwrap();
    fs::create_dir_all(kho.join("b/SKILL.md")).unwrap();
    assert_eq!(quan_tri(&app, "GET", DANH_SACH, Value::Null).await["ky_nang"], json!([]));
    assert!(danh_sach_bat(&tam.0).unwrap().is_empty());

    let chu = ky_nang("thu-1", "Hợp lệ");
    quan_tri(&app, "PUT", DUONG, json!({"noi_dung": chu, "bat": true})).await;
    let ds = quan_tri(&app, "GET", DANH_SACH, Value::Null).await;
    assert_eq!(ds["ky_nang"].as_array().unwrap().len(), 1);
    assert_eq!(ds["ky_nang"][0]["ten"], "thu-1");
    assert_eq!(danh_sach_bat(&tam.0).unwrap().len(), 1);
}

#[cfg(unix)]
#[tokio::test]
async fn tu_choi_lien_ket_ngay_thu_muc_kho() {
    use std::os::unix::fs::symlink;

    let (tam, app) = tao_app();
    let ngoai = tam.0.join("ngoai");
    fs::create_dir_all(ngoai.join("thu-1")).unwrap();
    let cu = ky_nang("thu-1", "Không được thay đổi");
    fs::write(ngoai.join("thu-1/SKILL.md"), &cu).unwrap();
    symlink(&ngoai, tam.0.join("ky_nang")).unwrap();
    let than = json!({"noi_dung": ky_nang("thu-1", "Bản mới"), "bat": true});
    for (pp, duong) in [("GET", DANH_SACH), ("GET", DUONG), ("PUT", DUONG), ("DELETE", DUONG)] {
        let (ma, _) = goi(&app, pp, duong, Some(KHOA_QT_GIA), than.clone()).await;
        assert!(!ma.is_success(), "{pp} {duong}");
    }
    assert_eq!(fs::read_to_string(ngoai.join("thu-1/SKILL.md")).unwrap(), cu);
    assert!(!ngoai.join("bat.json").exists());
}

#[cfg(unix)]
#[tokio::test]
async fn khong_theo_lien_ket_tuong_trung() {
    use std::os::unix::fs::symlink;

    let (tam, app) = tao_app();
    let kho = tam.0.join("ky_nang");
    let ngoai = tam.0.join("ngoai");
    let tep = ngoai.join("SKILL.md");
    let cu = ky_nang("thu-1", "Không được thay đổi");
    fs::create_dir_all(&ngoai).unwrap();
    fs::write(&tep, &cu).unwrap();
    fs::create_dir_all(&kho).unwrap();
    let muc = kho.join("thu-1");
    symlink(&ngoai, &muc).unwrap();
    let than = json!({"noi_dung": ky_nang("thu-1", "Bản mới"), "bat": true});
    for pp in ["GET", "PUT", "DELETE"] {
        let (ma, _) = goi(&app, pp, DUONG, Some(KHOA_QT_GIA), than.clone()).await;
        assert!(!ma.is_success(), "{pp}");
    }
    assert_eq!(fs::read_to_string(&tep).unwrap(), cu);
    fs::remove_file(&muc).unwrap();
    fs::create_dir(&muc).unwrap();
    symlink(&tep, muc.join("SKILL.md")).unwrap();
    for pp in ["GET", "PUT", "DELETE"] {
        let (ma, _) = goi(&app, pp, DUONG, Some(KHOA_QT_GIA), than.clone()).await;
        assert!(!ma.is_success(), "{pp}");
    }
    assert_eq!(fs::read_to_string(&tep).unwrap(), cu);
    fs::remove_file(muc.join("SKILL.md")).unwrap();
    let so_ngoai = ngoai.join("bat.json");
    fs::write(&so_ngoai, "{}").unwrap();
    symlink(&so_ngoai, kho.join("bat.json")).unwrap();
    let (ma, _) = goi(&app, "PUT", DUONG, Some(KHOA_QT_GIA), than).await;
    assert!(!ma.is_success());
    assert_eq!(fs::read_to_string(so_ngoai).unwrap(), "{}");
    assert!(!muc.join("SKILL.md").exists());
}
