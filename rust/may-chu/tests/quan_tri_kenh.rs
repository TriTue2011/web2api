#![forbid(unsafe_code)]

mod chung_module;

use std::fs;
use std::net::{Ipv4Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use axum::Router;
use axum::body::{Body, to_bytes};
use axum::extract::ConnectInfo;
use axum::http::{HeaderMap, Request, StatusCode, header};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use hmac::{Hmac, Mac};
use may_chu::crypto::sha256_hex;
use may_chu::quan_tri::gui_ra::{BoxFuture, KenhDich, KenhRaProvider};
use may_chu::quan_tri::webhook::{CauHinhWebhook, WebhookProvider, kiem_url_webhook_an_toan};
use may_chu::ssrf::kiem_va_phan_giai_url_cong_khai;
use may_chu::{AppState, cau_hinh::CauHinh, tao_router};
use serde_json::{Value, json};
use sha2::Sha256;
use tower::ServiceExt;

type HmacSha256 = Hmac<Sha256>;

/// Bài thử đường quản trị vai `/api/vai`, ghép vào tệp test kênh có sẵn.
mod vai_thu {
use super::chung_module;
use std::fs;
use std::net::{Ipv4Addr, SocketAddr};

use axum::body::{Body, to_bytes};
use axum::extract::ConnectInfo;
use axum::http::{HeaderMap, Request, header};
use may_chu::{AppState, tao_router};
use serde_json::{Value, json};
use tower::ServiceExt;

/// Bốn đường quản trị vai, kèm thân hợp lệ cho PUT để lỗi quyền không lẫn lỗi thân.
const BON_DUONG: [(&str, &str); 4] = [
    ("GET", "/api/vai"),
    ("PUT", "/api/vai"),
    ("DELETE", "/api/vai?module=mod-gui&nguoi_id=nguoi_1"),
    ("GET", "/api/vai/lua-chon"),
];

fn than_mau(pt: &str) -> Value {
    if pt == "PUT" {
        json!({"module": "mod-gui", "nguoi_id": "nguoi_1", "nghe": {"ten_goi": "Anh Một"}})
    } else {
        json!({})
    }
}

/// Hai người có bản ghi kênh sẵn, để PUT vai qua module kênh được nhận.
fn ghi_kenh(tam: &chung_module::Tam) {
    tam.ghi(
        "kenh_vao.json",
        &json!({"nguoi": [
            {"module": "mod-gui", "nguoi_id": "nguoi_1", "vai": "nguoi_dung", "ten": "Người Một"},
            {"module": "mod-gui", "nguoi_id": "nguoi_2", "vai": "nguoi_dung", "ten": "Người Hai"},
        ]}),
    );
}

fn chua(v: &Value, chu: &str) -> bool {
    v.to_string().contains(chu)
}

/// Tìm một khoá ở bất cứ tầng nào của phản hồi, để bài thử không bám chặt khuôn bọc ngoài.
fn tim_khoa<'a>(v: &'a Value, khoa: &str) -> Option<&'a Value> {
    match v {
        Value::Object(o) => o.get(khoa).or_else(|| o.values().find_map(|x| tim_khoa(x, khoa))),
        Value::Array(ds) => ds.iter().find_map(|x| tim_khoa(x, khoa)),
        _ => None,
    }
}

/// Tự dựng yêu cầu mang cookie + csrf như `quan_tri_kenh`, vì `chung_module::goi` không gửi cookie
/// và không trả tiêu đề để lấy cookie đăng nhập.
async fn goi_tu_dung(
    st: &AppState,
    pt: &str,
    duong: &str,
    cookie: &str,
    csrf: &str,
    than: Value,
) -> (u16, HeaderMap, Value) {
    let mut b = Request::builder()
        .method(pt)
        .uri(duong)
        .header(header::HOST, "127.0.0.1")
        .header(header::CONTENT_TYPE, "application/json")
        .extension(ConnectInfo(SocketAddr::from((Ipv4Addr::LOCALHOST, 12345))));
    if !cookie.is_empty() {
        b = b.header(header::COOKIE, cookie);
    }
    if !csrf.is_empty() {
        b = b.header("x-csrf-token", csrf);
    }
    let r = tao_router(st.clone())
        .oneshot(b.body(Body::from(than.to_string())).expect("yêu cầu"))
        .await
        .expect("gọi");
    let (dau, than_ra) = r.into_parts();
    let tho = to_bytes(than_ra, 4 << 20).await.expect("thân");
    (dau.status.as_u16(), dau.headers, serde_json::from_slice(&tho).unwrap_or(Value::Null))
}

#[tokio::test]
async fn khong_khoa_401_khoa_khach_403_ca_bon_duong() {
    let tam = chung_module::Tam::tao(&[]);
    ghi_kenh(&tam);
    let khoa_khach = chung_module::khoa_khach(&tam);
    let st = tam.trang_thai();

    // Quản trị vào được, để 401/403 dưới đây không phải do đường không tồn tại.
    let (ma, j) = chung_module::goi(&st, "GET", "/api/vai/lua-chon", Some(chung_module::KHOA_QT), json!({})).await;
    assert_eq!(ma, 200, "{j}");

    for (pt, duong) in BON_DUONG {
        let (ma, j) = chung_module::goi(&st, pt, duong, None, than_mau(pt)).await;
        assert_eq!(ma, 401, "không khoá {pt} {duong}: {j}");
        let (ma, j) = chung_module::goi(&st, pt, duong, Some(&khoa_khach), than_mau(pt)).await;
        assert_eq!(ma, 403, "khoá khách {pt} {duong}: {j}");
    }
}

#[tokio::test]
async fn tai_khoan_thuong_403_ca_bon_duong() {
    let tam = chung_module::Tam::tao(&[]);
    ghi_kenh(&tam);
    let st = tam.trang_thai();

    // Tạo tài khoản thường rồi đăng nhập lấy cookie + csrf, đúng cách của quan_tri_kenh.
    let (ma, tao) = chung_module::qt(&st, "POST", "/api/nguoi-dung", json!({"ten_dang_nhap": "khach-gia", "vai": "user"})).await;
    assert!((200..300).contains(&ma), "{tao}");
    let id = tao["nguoi_dung"]["id"].as_str().expect("mã người dùng").to_string();
    let (_, dat) = chung_module::qt(&st, "POST", &format!("/api/nguoi-dung/{id}/dat-lai-mat-khau"), json!({})).await;
    let mat_khau_moi = dat["mat_khau_moi"].clone();
    let (ma, dau, j) = goi_tu_dung(
        &st,
        "POST",
        "/api/dang-nhap",
        "",
        "",
        json!({
            "mat_khau": mat_khau_moi,
            "ten_dang_nhap": "khach-gia",
        }),
    )
    .await;
    assert_eq!(ma, 200, "{j}");
    let cookie = dau
        .get_all(header::SET_COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .map(|v| v.split(';').next().unwrap_or_default().to_string())
        .collect::<Vec<_>>()
        .join("; ");
    assert!(!cookie.is_empty(), "đăng nhập phải trả cookie");
    let csrf = j["csrf"].as_str().expect("csrf").to_string();

    for (pt, duong) in BON_DUONG {
        let (ma, _, j) = goi_tu_dung(&st, pt, duong, &cookie, &csrf, than_mau(pt)).await;
        assert_eq!(ma, 403, "tài khoản thường {pt} {duong}: {j}");
    }

    // Chính tài khoản đó, quản trị đặt vai qua module web thì được nhận.
    let (ma, j) = chung_module::qt(
        &st,
        "PUT",
        "/api/vai",
        json!({"module": "web", "nguoi_id": id, "nghe": {"ten_goi": "Khách Giả"}}),
    )
    .await;
    assert_eq!(ma, 200, "{j}");
    assert!(chua(&j, "Khách Giả"), "{j}");
    assert!(tim_khoa(&j, "xem_truoc").and_then(Value::as_str).is_some(), "{j}");
}

#[tokio::test]
async fn vai_put_mau_loi_ten_cat_va_bo_bot_rieng() {
    let tam = chung_module::Tam::tao(&[]);
    ghi_kenh(&tam);
    tam.ghi(
        "vai.json",
        &json!({"bang_rieng": {"mau": {"Mẫu tuổi lỗi": {"bot": {"tuoi": 2}, "net": "nét mẫu lỗi"}}}}),
    );
    let st = tam.trang_thai();

    let (ma, j) = chung_module::qt(&st, "PUT", "/api/vai", json!({"chung": {"bot": {"tong": "Lịch sự"}}})).await;
    assert_eq!(ma, 200, "{j}");
    // Tuổi lấy từ mẫu riêng cũng phải qua kiểm như tuổi đặt trực tiếp.
    let (ma, j) = chung_module::qt(
        &st,
        "PUT",
        "/api/vai",
        json!({"module": "mod-gui", "nguoi_id": "nguoi_1", "bot": {"mau": "Mẫu tuổi lỗi"}}),
    )
    .await;
    assert_eq!(ma, 400, "{j}");
    // Tên 60 ký tự thêm dấu cách cuối được lưu đã cắt, không giữ ô 61 ký tự.
    let (ma, j) = chung_module::qt(
        &st,
        "PUT",
        "/api/vai",
        json!({"module": "mod-gui", "nguoi_id": "nguoi_1", "nghe": {"ten_goi": format!("{} ", "a".repeat(60))}}),
    )
    .await;
    assert_eq!(ma, 200, "{j}");
    assert_eq!(j["nghe"]["ten_goi"].as_str().expect("tên gọi").chars().count(), 60, "{j}");
    // Bỏ ô cuối của vai riêng thì vai riêng biến mất, xem trước theo vai chung.
    let (ma, j) = chung_module::qt(
        &st,
        "PUT",
        "/api/vai",
        json!({"module": "mod-gui", "nguoi_id": "nguoi_1", "bot": {"tong": "Hài hước"}}),
    )
    .await;
    assert_eq!(ma, 200, "{j}");
    assert!(chua(&j, "Hài hước"), "{j}");
    let (ma, j) = chung_module::qt(
        &st,
        "PUT",
        "/api/vai",
        json!({"module": "mod-gui", "nguoi_id": "nguoi_1", "bot": {"tong": null}}),
    )
    .await;
    assert_eq!(ma, 200, "{j}");
    assert!(j.get("bot").is_none_or(Value::is_null), "{j}");
    assert!(chua(&j, "Lịch sự"), "{j}");
}

#[tokio::test]
async fn nguoi_la_404_khoa_la_va_o_qua_dai_400() {
    let tam = chung_module::Tam::tao(&[]);
    ghi_kenh(&tam);
    let st = tam.trang_thai();

    // Người lạ: id web không có tài khoản, người kênh không có bản ghi trong sổ người nhắn.
    for than in [
        json!({"module": "web", "nguoi_id": "id-la-123", "nghe": {"ten_goi": "Người Lạ"}}),
        json!({"module": "mod-gui", "nguoi_id": "nguoi_khong_co", "nghe": {"ten_goi": "Người Lạ"}}),
    ] {
        let (ma, j) = chung_module::qt(&st, "PUT", "/api/vai", than).await;
        assert_eq!(ma, 404, "{j}");
    }
    // Xoá bản ghi chưa có cũng 404.
    let (ma, j) = chung_module::qt(&st, "DELETE", "/api/vai?module=mod-gui&nguoi_id=nguoi_1", json!({})).await;
    assert_eq!(ma, 404, "{j}");

    // Khoá lạ ở mọi tầng (kể cả ô quyền chen vào), ô quá dài, sai khuôn module/nguoi_id, tuổi ngoài khoảng.
    for than in [
        json!({"module": "mod-gui", "nguoi_id": "nguoi_1", "quyen": {"tab": "lam"}}),
        json!({"module": "mod-gui", "nguoi_id": "nguoi_1", "nghe": {"ten_goi": "Anh Một", "khoa_la": "x"}}),
        json!({"module": "mod-gui", "nguoi_id": "nguoi_1", "bot": {"vung": "Miền Tây", "khoa_la": "x"}}),
        json!({"chung": {"bot": {"khoa_la": "x"}}}),
        json!({"module": "mod-gui", "nguoi_id": "nguoi_1", "nghe": {"ten_goi": "a".repeat(61)}}),
        json!({"module": "mod-gui", "nguoi_id": "nguoi_1", "bot": {"vung": "a".repeat(61)}}),
        json!({"module": "mod-gui", "nguoi_id": "nguoi_1", "bot": {"tu_viet": "a".repeat(4001)}}),
        json!({"module": "Web!", "nguoi_id": "nguoi_1", "nghe": {"ten_goi": "Anh Một"}}),
        json!({"module": "mod-gui", "nguoi_id": "nguoi 1", "nghe": {"ten_goi": "Anh Một"}}),
        json!({"module": "mod-gui", "nguoi_id": "nguoi_1", "nghe": {"nam_sinh": 1800}}),
        json!({"module": "mod-gui", "nguoi_id": "nguoi_1", "bot": {"tuoi": 2}}),
    ] {
        let (ma, j) = chung_module::qt(&st, "PUT", "/api/vai", than).await;
        assert_eq!(ma, 400, "{j}");
    }

    // Không lần hỏng nào được ghi vào sổ.
    let (ma, j) = chung_module::qt(&st, "GET", "/api/vai", json!({})).await;
    assert_eq!(ma, 200, "{j}");
    assert!(!chua(&j, "khoa_la") && !chua(&j, "Người Lạ"), "{j}");
}

#[tokio::test]
async fn put_hai_lan_khac_o_khong_mat_nhau_va_quyen_tep_0600() {
    let tam = chung_module::Tam::tao(&[]);
    ghi_kenh(&tam);
    let st = tam.trang_thai();

    let (ma, j) = chung_module::qt(
        &st,
        "PUT",
        "/api/vai",
        json!({"module": "mod-gui", "nguoi_id": "nguoi_1", "nghe": {"ten_goi": "Anh Một", "gioi": "Nam"}}),
    )
    .await;
    assert_eq!(ma, 200, "{j}");
    let xem = tim_khoa(&j, "xem_truoc").and_then(Value::as_str).expect("xem_truoc").to_string();
    assert!(xem.contains("<nhan_vat>") && xem.contains("</nhan_vat>") && xem.contains("Anh Một"), "{xem}");

    // Lần hai đặt ô bot, lần ba đặt ô khác trong nghe: ô cũ ở cả hai tầng phải còn nguyên.
    let (ma, j) = chung_module::qt(
        &st,
        "PUT",
        "/api/vai",
        json!({"module": "mod-gui", "nguoi_id": "nguoi_1", "bot": {"vung": "Miền Tây", "tong": "Thân thiện"}}),
    )
    .await;
    assert_eq!(ma, 200, "{j}");
    let (ma, j) = chung_module::qt(
        &st,
        "PUT",
        "/api/vai",
        json!({"module": "mod-gui", "nguoi_id": "nguoi_1", "nghe": {"quan_he": "hàng xóm"}}),
    )
    .await;
    assert_eq!(ma, 200, "{j}");

    let (ma, j) = chung_module::qt(&st, "GET", "/api/vai", json!({})).await;
    assert_eq!(ma, 200, "{j}");
    for chu in ["Anh Một", "hàng xóm", "Miền Tây", "Thân thiện"] {
        assert!(chua(&j, chu), "thiếu «{chu}»: {j}");
    }

    // null thì bỏ đúng trường đó, nghe vẫn còn.
    let (ma, j) = chung_module::qt(&st, "PUT", "/api/vai", json!({"module": "mod-gui", "nguoi_id": "nguoi_1", "bot": null})).await;
    assert_eq!(ma, 200, "{j}");
    let (_, j) = chung_module::qt(&st, "GET", "/api/vai", json!({})).await;
    assert!(chua(&j, "Anh Một") && !chua(&j, "Miền Tây"), "{j}");

    // Vai chung đặt qua khoá chung.
    let (ma, j) = chung_module::qt(&st, "PUT", "/api/vai", json!({"chung": {"bot": {"mau": "Cô gái miền Tây"}}})).await;
    assert_eq!(ma, 200, "{j}");
    assert!(tim_khoa(&j, "xem_truoc").and_then(Value::as_str).is_some(), "{j}");

    // Tệp kho chỉ chủ đọc ghi được.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = fs::metadata(tam.duong("vai.json")).expect("vai.json").permissions().mode();
        assert_eq!(mode & 0o777, 0o600, "quyền tệp {mode:o}");
    }

    // Xoá bản ghi người thì mất khỏi sổ, xoá lại là 404.
    let (ma, j) = chung_module::qt(&st, "DELETE", "/api/vai?module=mod-gui&nguoi_id=nguoi_1", json!({})).await;
    assert_eq!(ma, 200, "{j}");
    let (_, j) = chung_module::qt(&st, "GET", "/api/vai", json!({})).await;
    assert!(!chua(&j, "Anh Một"), "{j}");
    let (ma, j) = chung_module::qt(&st, "DELETE", "/api/vai?module=mod-gui&nguoi_id=nguoi_1", json!({})).await;
    assert_eq!(ma, 404, "{j}");
}

#[tokio::test]
async fn put_dong_thoi_khac_o_khong_mat_nhau() {
    let tam = chung_module::Tam::tao(&[]);
    ghi_kenh(&tam);
    let st = tam.trang_thai();

    // Hai lần sửa cùng lúc, khác ô của cùng một người: khoá ghi phải giữ cả hai.
    let ((ma1, j1), (ma2, j2)) = tokio::join!(
        chung_module::qt(&st, "PUT", "/api/vai", json!({"module": "mod-gui", "nguoi_id": "nguoi_1", "nghe": {"ten_goi": "Anh Một"}})),
        chung_module::qt(&st, "PUT", "/api/vai", json!({"module": "mod-gui", "nguoi_id": "nguoi_1", "bot": {"vung": "Hà Nội"}})),
    );
    assert_eq!(ma1, 200, "{j1}");
    assert_eq!(ma2, 200, "{j2}");
    let (_, j) = chung_module::qt(&st, "GET", "/api/vai", json!({})).await;
    assert!(chua(&j, "Anh Một") && chua(&j, "Hà Nội"), "{j}");
}

#[tokio::test]
async fn vai_json_hong_put_500_tep_giu_nguyen_tung_byte() {
    let tam = chung_module::Tam::tao(&[]);
    ghi_kenh(&tam);
    let hong: &[u8] = b"{ \"nguoi\": [ hong";
    fs::write(tam.duong("vai.json"), hong).expect("ghi tệp hỏng");
    let st = tam.trang_thai();

    let (ma, j) = chung_module::qt(&st, "PUT", "/api/vai", than_mau("PUT")).await;
    assert_eq!(ma, 500, "{j}");
    assert_eq!(fs::read(tam.duong("vai.json")).expect("đọc lại"), hong, "tệp hỏng bị ghi đè");

    // Đọc sổ hỏng cũng phải báo lỗi, không coi như sổ trống, và vẫn không đụng vào tệp.
    let (ma, j) = chung_module::qt(&st, "GET", "/api/vai", json!({})).await;
    assert!(ma >= 500, "{ma} {j}");
    assert_eq!(fs::read(tam.duong("vai.json")).expect("đọc lại"), hong, "tệp hỏng bị ghi đè");
}

/// Cắt đúng nhánh chứa nét cần thay trong bảng lua-chon trả về, để dựng `bang_rieng` chỉ gồm mục ghi đè
/// mà không phụ thuộc bảng dùng map hay mảng mục. Trường scalar tên ascii (ten, net…) được giữ làm định danh.
fn cat_nhanh(v: &Value, dich: &str, dau: &str) -> Option<Value> {
    match v {
        Value::String(s) if s.contains(dich) => Some(json!(dau)),
        Value::Array(ds) => {
            let giu: Vec<Value> = ds.iter().filter_map(|x| cat_nhanh(x, dich, dau)).collect();
            (!giu.is_empty()).then_some(Value::Array(giu))
        }
        Value::Object(o) => {
            let mut giu = serde_json::Map::new();
            for (k, x) in o {
                if let Some(y) = cat_nhanh(x, dich, dau) {
                    giu.insert(k.clone(), y);
                }
            }
            if giu.is_empty() {
                return None;
            }
            for (k, x) in o {
                let la_truong = !k.is_empty() && k.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_');
                if la_truong && !x.is_object() && !x.is_array() {
                    giu.entry(k.clone()).or_insert_with(|| x.clone());
                }
            }
            Some(Value::Object(giu))
        }
        _ => None,
    }
}

#[tokio::test]
async fn bang_rieng_thang_bang_kem_theo_qua_lua_chon() {
    let tam = chung_module::Tam::tao(&[]);
    ghi_kenh(&tam);
    let st = tam.trang_thai();

    // Bảng kèm theo có tông Thân thiện với nét gốc.
    let (ma, bang) = chung_module::qt(&st, "GET", "/api/vai/lua-chon", json!({})).await;
    assert_eq!(ma, 200, "{bang}");
    assert!(chua(&bang, "Thân thiện") && chua(&bang, "gần gũi, hay hỏi han"), "{bang}");

    // bang_rieng chỉ ghi đè đúng mục đó, cùng khuôn với bảng lua-chon trả về (bỏ lớp bọc nếu có).
    let goc = bang.get("bang").or_else(|| bang.get("lua_chon")).unwrap_or(&bang);
    let rieng = cat_nhanh(goc, "gần gũi, hay hỏi han", "NET-RIENG-THAN-THIEN").expect("nhánh tông Thân thiện");
    tam.ghi("vai.json", &json!({"bang_rieng": rieng}));

    let (ma, bang) = chung_module::qt(&st, "GET", "/api/vai/lua-chon", json!({})).await;
    assert_eq!(ma, 200, "{bang}");
    // Mục riêng thắng mục kèm theo trùng tên…
    assert!(chua(&bang, "NET-RIENG-THAN-THIEN"), "{bang}");
    assert!(!chua(&bang, "gần gũi, hay hỏi han"), "nét gốc còn sót: {bang}");
    // …nhưng các mục khác của bảng kèm theo vẫn còn sau khi gộp.
    assert!(chua(&bang, "Nghiêm túc") && chua(&bang, "đi thẳng việc"), "{bang}");
    assert!(chua(&bang, "Miền Tây"), "{bang}");
}
}

const KHOA_QT_GIA: &str = "AIzaSyKIEMNGHIEM-000000000000000000009";
const BI_MAT_WEBHOOK: &str = "bi-mat-webhook-thu-nghiem-0123456789";

struct ThuMucTam(PathBuf);

impl ThuMucTam {
    fn tao() -> Self {
        static DEM: AtomicU64 = AtomicU64::new(0_u64);
        let so = DEM.fetch_add(1_u64, Ordering::Relaxed);
        let p = std::env::temp_dir().join(format!(
            "w2a-may-chu-qt-kenh-{}-{so}",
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

fn tao_state(du_lieu: &Path, tuy_chon: &[(&str, &str)]) -> AppState {
    let cau_hinh = CauHinh::tu_tra_cuu(|ten| {
        if ten == "WEB2API_DATA" {
            return Some(du_lieu.to_string_lossy().into_owned());
        }
        tuy_chon
            .iter()
            .find(|(bien, _)| *bien == ten)
            .map(|(_, v)| (*v).to_owned())
    });
    AppState::moi(cau_hinh).unwrap()
}

fn yeu_cau(phuong_thuc: &str, duong: &str) -> axum::http::request::Builder {
    Request::builder()
        .method(phuong_thuc)
        .uri(duong)
        .header(header::HOST, "testserver")
        .extension(ConnectInfo(SocketAddr::from((Ipv4Addr::LOCALHOST, 12345))))
}

async fn goi_tho(app: &Router, req: Request<Body>) -> (StatusCode, HeaderMap, Vec<u8>) {
    let r = app.clone().oneshot(req).await.unwrap();
    let (dau, than) = r.into_parts();
    let bytes = to_bytes(than, 1024 * 1024).await.unwrap();
    (dau.status, dau.headers, bytes.to_vec())
}

async fn goi_json(
    app: &Router,
    yc: axum::http::request::Builder,
    than: Value,
) -> (StatusCode, HeaderMap, Value) {
    let req = yc
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(than.to_string()))
        .unwrap();
    let (ma, dau, bytes) = goi_tho(app, req).await;
    let json = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    (ma, dau, json)
}

async fn goi_trong(app: &Router, yc: axum::http::request::Builder) -> (StatusCode, HeaderMap, Value) {
    let req = yc.body(Body::empty()).unwrap();
    let (ma, dau, bytes) = goi_tho(app, req).await;
    let json = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    (ma, dau, json)
}

#[tokio::test]
async fn webhook_giu_ma_khi_dang_goi_va_nha_ma_khi_huy() {
    struct WebhookCho {
        so_lan: AtomicU64,
        da_vao: tokio::sync::Notify,
    }

    impl WebhookProvider for WebhookCho {
        fn id(&self) -> &str {
            "webhook-cho"
        }

        fn cau_hinh(&self) -> CauHinhWebhook {
            CauHinhWebhook {
                bi_mat: Some("ma_thu".to_string()),
                ..CauHinhWebhook::default()
            }
        }

        fn id_su_kien(&self, body: &Value) -> Option<String> {
            body.get("id")?.as_str().map(str::to_string)
        }

        fn xu_ly(&self, _: Value) -> BoxFuture<'_, Result<Value, String>> {
            Box::pin(async move {
                if self.so_lan.fetch_add(1, Ordering::SeqCst) == 0 {
                    self.da_vao.notify_one();
                    std::future::pending::<()>().await;
                }
                Ok(json!({"ok": true}))
            })
        }
    }

    let tam = ThuMucTam::tao();
    let state = tao_state(&tam.0, &[]);
    fs::create_dir_all(tam.0.join("bi_mat")).unwrap();
    fs::write(
        tam.0.join("bi_mat/webhook-cho.json"),
        json!({"ma_thu": BI_MAT_WEBHOOK}).to_string(),
    ).unwrap();
    let provider = Arc::new(WebhookCho {
        so_lan: AtomicU64::new(0),
        da_vao: tokio::sync::Notify::new(),
    });
    state.quan_tri.webhook.dang_ky(provider.clone());
    let app = tao_router(state);
    let duong = format!("/api/webhook/webhook-cho/{BI_MAT_WEBHOOK}");
    let gui = || goi_json(&app, yeu_cau("POST", &duong), json!({"id": "su-kien-gia"}));

    {
        let dau = gui();
        tokio::pin!(dau);
        tokio::select! {
            _ = provider.da_vao.notified() => {}
            _ = &mut dau => panic!("Yêu cầu đầu chưa chờ module"),
        }
        let (ma, _, v) = gui().await;
        assert_eq!(ma, StatusCode::OK);
        assert_eq!(v, Value::Null);
        assert_eq!(provider.so_lan.load(Ordering::SeqCst), 1);
        // Ra khỏi khối sẽ huỷ yêu cầu đầu ngay tại lượt chờ module.
    }

    let (ma, _, v) = gui().await;
    assert_eq!(ma, StatusCode::OK);
    assert_eq!(v["ok"], true);
    assert_eq!(provider.so_lan.load(Ordering::SeqCst), 2);

    let (ma, _, v) = gui().await;
    assert_eq!(ma, StatusCode::OK);
    assert_eq!(v, Value::Null);
    assert_eq!(provider.so_lan.load(Ordering::SeqCst), 2);
}

fn nhat_ky_thu() -> (chung_module::Tam, Router, PathBuf) {
    let tam = chung_module::Tam::tao(&[]);
    let app = tao_router(tam.trang_thai());
    let thu_muc = tam.duong("nhat_ky");
    fs::create_dir_all(&thu_muc).unwrap();
    (tam, app, thu_muc)
}

async fn goi_nhat_ky(app: &Router, pt: &str, duong: &str) -> (StatusCode, HeaderMap, Value) {
    goi_trong(
        app,
        yeu_cau(pt, duong)
            .header(header::AUTHORIZATION, format!("Bearer {}", chung_module::KHOA_QT)),
    ).await
}

async fn sao_luu_thu(app: &Router, than: Value) -> (StatusCode, Value) {
    let (ma, _, v) = goi_json(
        app,
        yeu_cau("POST", "/api/sao-luu")
            .header(header::AUTHORIZATION, format!("Bearer {}", chung_module::KHOA_QT)),
        than,
    ).await;
    (ma, v)
}

async fn khoi_phuc_thu(
    app: &Router,
    goi: &[u8],
    che_do: &str,
    sha256: Option<&str>,
    dau_trang_thai: Option<&str>,
) -> (StatusCode, Value) {
    let bien = "----w2a-thu-khoi-phuc";
    let mut than: Vec<u8> = Vec::new();
    let mut them_truong = |than: &mut Vec<u8>, ten: &str, gia_tri: &str| {
        than.extend_from_slice(
            format!(
                "--{bien}\r\nContent-Disposition: form-data; name=\"{ten}\"\r\n\r\n{gia_tri}\r\n"
            )
            .as_bytes(),
        );
    };
    them_truong(&mut than, "che_do", che_do);
    if let Some(sha) = sha256 {
        them_truong(&mut than, "sha256", sha);
    }
    if che_do == "kiem" && dau_trang_thai == Some("") {
        them_truong(&mut than, "ho_tro_dau_trang_thai", "true");
    } else if let Some(dau) = dau_trang_thai {
        them_truong(&mut than, "dau_trang_thai", dau);
    }
    than.extend_from_slice(
        format!(
            "--{bien}\r\nContent-Disposition: form-data; name=\"tep\"; \
             filename=\"sao-luu.w2a\"\r\nContent-Type: application/octet-stream\r\n\r\n"
        )
        .as_bytes(),
    );
    than.extend_from_slice(goi);
    than.extend_from_slice(format!("\r\n--{bien}--\r\n").as_bytes());
    let req = yeu_cau("POST", "/api/khoi-phuc")
        .header(header::AUTHORIZATION, format!("Bearer {}", chung_module::KHOA_QT))
        .header(
            header::CONTENT_TYPE,
            format!("multipart/form-data; boundary={bien}"),
        )
        .body(Body::from(than))
        .unwrap();
    let (ma, _, bytes) = goi_tho(app, req).await;
    let v = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    (ma, v)
}

#[tokio::test]
async fn khoi_phuc_client_moi_kiem_lai_khong_lam_mat_luot_client_cu() {
    let tam = chung_module::Tam::tao(&[]);
    let app = tao_router(tam.trang_thai());
    let tep = tam.duong("tu_xa.json");
    fs::write(&tep, br#"{"modules":[]}"#).unwrap();

    let req = yeu_cau("POST", "/api/sao-luu")
        .header(header::AUTHORIZATION, format!("Bearer {}", chung_module::KHOA_QT))
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from("{}"))
        .unwrap();
    let (ma, _, goi) = goi_tho(&app, req).await;
    assert_eq!(ma, StatusCode::OK);

    for doi in [false, true] {
        let (ma, cu) = khoi_phuc_thu(&app, &goi, "kiem", None, None).await;
        assert_eq!(ma, StatusCode::OK, "{cu}");
        let sha = cu["sha256"].as_str().unwrap();
        if doi {
            fs::write(&tep, br#"{"modules":[{"id":"thu-moi"}]}"#).unwrap();
        }

        let (ma, moi) = khoi_phuc_thu(&app, &goi, "kiem", None, Some("")).await;
        assert_eq!(ma, StatusCode::OK, "{moi}");
        assert_eq!(cu["dau_trang_thai"] != moi["dau_trang_thai"], doi);

        let (ma, v) = khoi_phuc_thu(&app, &goi, "ap_dung", Some(sha), None).await;
        if doi {
            assert_eq!(ma, StatusCode::CONFLICT, "{v}");
            assert_eq!(v["error"]["code"], "cau_hinh_da_doi");
            assert_eq!(fs::read(&tep).unwrap(), br#"{"modules":[{"id":"thu-moi"}]}"#);
        } else {
            assert_eq!(ma, StatusCode::OK, "{v}");
            assert_eq!(v["ok"], true);
        }
    }
}

#[tokio::test]
async fn khoi_phuc_qua_api_dung_ban_ghi_kiem_phia_may_chu() {
    // g091 A1 qua đường người dùng: chưa kiểm tra thì 409, đã kiểm tra thì
    // client cũ không gửi dấu vẫn áp dụng được khi trạng thái không đổi,
    // còn cấu hình đổi sau lúc kiểm tra thì 409 và không ghi.
    let tam = chung_module::Tam::tao(&[]);
    let app = tao_router(tam.trang_thai());
    fs::write(tam.duong("tu_xa.json"), br#"{"modules":[]}"#).unwrap();

    let req = yeu_cau("POST", "/api/sao-luu")
        .header(header::AUTHORIZATION, format!("Bearer {}", chung_module::KHOA_QT))
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from("{}"))
        .unwrap();
    let (ma, _, goi) = goi_tho(&app, req).await;
    assert_eq!(ma, StatusCode::OK);
    assert!(!goi.is_empty());

    // Chưa kiểm tra đúng tệp này: áp dụng bị chặn ngay.
    let sha_goi = sha256_hex(&goi);
    let (ma, j_chua_kiem) =
        khoi_phuc_thu(&app, &goi, "ap_dung", Some(&sha_goi), None).await;
    assert_eq!(ma, StatusCode::CONFLICT, "{j_chua_kiem}");
    assert_eq!(j_chua_kiem["error"]["code"], "chua_kiem_dung_tep");

    let (ma, j_kiem) = khoi_phuc_thu(&app, &goi, "kiem", None, None).await;
    assert_eq!(ma, StatusCode::OK, "{j_kiem}");
    let sha256 = j_kiem["sha256"].as_str().expect("sha256 lượt kiểm").to_owned();
    let dau = j_kiem["dau_trang_thai"]
        .as_str()
        .expect("dau_trang_thai lượt kiểm")
        .to_owned();

    // Gửi dấu lệch bản ghi đã duyệt phía máy chủ thì 409.
    let (ma, _) =
        khoi_phuc_thu(&app, &goi, "ap_dung", Some(&sha256), Some("dau-sai")).await;
    assert_eq!(ma, StatusCode::CONFLICT);

    // Client cũ không gửi dấu: máy chủ dùng bản ghi lượt kiểm, trạng thái
    // không đổi thì áp dụng được.
    let (ma, j_ap) = khoi_phuc_thu(&app, &goi, "ap_dung", Some(&sha256), None).await;
    assert_eq!(ma, StatusCode::OK, "{j_ap}");

    // Thêm module sau lúc kiểm tra: dấu cũ không còn khớp, không ghi đè.
    let moi = r#"{"modules":[{"id":"thu-xa","ten":"Module thử","tien_to":"thuxa","base_url":"https://dich-vu.invalid","bat":true}]}"#;
    fs::write(tam.duong("tu_xa.json"), moi).unwrap();
    let (ma, _) =
        khoi_phuc_thu(&app, &goi, "ap_dung", Some(&sha256), Some(&dau)).await;
    assert_eq!(ma, StatusCode::CONFLICT);
    assert_eq!(fs::read_to_string(tam.duong("tu_xa.json")).unwrap(), moi);

    // Bản ghi lượt kiểm vẫn chặn ghi đè module chưa được duyệt ở trên.
}

#[tokio::test]
async fn khoi_phuc_client_cu_kiem_lai_thay_luot_truoc() {
    let tam = chung_module::Tam::tao(&[]);
    let app = tao_router(tam.trang_thai());
    let tep = tam.duong("tu_xa.json");
    fs::write(&tep, br#"{"modules":[]}"#).unwrap();

    let req = yeu_cau("POST", "/api/sao-luu")
        .header(header::AUTHORIZATION, format!("Bearer {}", chung_module::KHOA_QT))
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from("{}"))
        .unwrap();
    let (ma, _, goi) = goi_tho(&app, req).await;
    assert_eq!(ma, StatusCode::OK);

    let (ma, cu) = khoi_phuc_thu(&app, &goi, "kiem", None, None).await;
    assert_eq!(ma, StatusCode::OK, "{cu}");
    let sha = cu["sha256"].as_str().unwrap();
    let moi = r#"{"modules":[{"id":"thu-xa","ten":"Module thử","tien_to":"thuxa","base_url":"https://dich-vu.invalid","bat":true}]}"#;
    fs::write(&tep, moi).unwrap();

    let (ma, j) = khoi_phuc_thu(&app, &goi, "ap_dung", Some(sha), None).await;
    assert_eq!(ma, StatusCode::CONFLICT, "{j}");
    assert_eq!(fs::read_to_string(&tep).unwrap(), moi);

    let (ma, lai) = khoi_phuc_thu(&app, &goi, "kiem", None, None).await;
    assert_eq!(ma, StatusCode::OK, "{lai}");
    assert_eq!(lai["sha256"], sha);
    assert_ne!(lai["dau_trang_thai"], cu["dau_trang_thai"]);
    assert_eq!(lai["khac_biet"]["tu_xa_se_go"], json!(["thu-xa"]));

    let (ma, j) = khoi_phuc_thu(&app, &goi, "ap_dung", Some(sha), None).await;
    assert_eq!(ma, StatusCode::OK, "{j}");
    let da_ghi: Value = serde_json::from_slice(&fs::read(&tep).unwrap()).unwrap();
    assert_eq!(da_ghi["modules"], json!([]));

    // Lượt đã áp dụng không dùng lại được.
    let (ma, j) = khoi_phuc_thu(&app, &goi, "ap_dung", Some(sha), None).await;
    assert_eq!(ma, StatusCode::CONFLICT, "{j}");
    assert_eq!(j["error"]["code"], "chua_kiem_dung_tep");
}

#[tokio::test]
async fn khoi_phuc_hai_tab_khong_dung_nham_luot_kiem() {
    let tam = chung_module::Tam::tao(&[]);
    let app = tao_router(tam.trang_thai());
    let tep = tam.duong("tu_xa.json");
    fs::write(&tep, br#"{"modules":[]}"#).unwrap();

    let req = yeu_cau("POST", "/api/sao-luu")
        .header(header::AUTHORIZATION, format!("Bearer {}", chung_module::KHOA_QT))
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from("{}"))
        .unwrap();
    let (ma, _, goi) = goi_tho(&app, req).await;
    assert_eq!(ma, StatusCode::OK);

    let (ma, tab_mot) = khoi_phuc_thu(&app, &goi, "kiem", None, Some("")).await;
    assert_eq!(ma, StatusCode::OK, "{tab_mot}");
    let sha = tab_mot["sha256"].as_str().unwrap();
    let dau_mot = tab_mot["dau_trang_thai"].as_str().unwrap();

    // Ngay cả khi chỉ có một tab, đã báo hỗ trợ dấu thì phải gửi dấu.
    let (ma, j) = khoi_phuc_thu(&app, &goi, "ap_dung", Some(sha), None).await;
    assert_eq!(ma, StatusCode::CONFLICT, "{j}");

    let moi = r#"{"modules":[{"id":"thu-xa","ten":"Module thử","tien_to":"thuxa","base_url":"https://dich-vu.invalid","bat":true}]}"#;
    fs::write(&tep, moi).unwrap();
    let (ma, tab_hai) = khoi_phuc_thu(&app, &goi, "kiem", None, Some("")).await;
    assert_eq!(ma, StatusCode::OK, "{tab_hai}");
    assert_eq!(tab_hai["sha256"], sha);
    let dau_hai = tab_hai["dau_trang_thai"].as_str().unwrap();
    assert_ne!(dau_mot, dau_hai);

    // Tab một chưa duyệt việc gỡ module, không được mượn dấu của tab hai.
    for dau in [None, Some(dau_mot)] {
        let (ma, j) = khoi_phuc_thu(&app, &goi, "ap_dung", Some(sha), dau).await;
        assert_eq!(ma, StatusCode::CONFLICT, "{j}");
        assert_eq!(fs::read_to_string(&tep).unwrap(), moi);
    }

    let (ma, j) =
        khoi_phuc_thu(&app, &goi, "ap_dung", Some(sha), Some(dau_hai)).await;
    assert_eq!(ma, StatusCode::OK, "{j}");
    let da_ghi: Value = serde_json::from_slice(&fs::read(&tep).unwrap()).unwrap();
    assert_eq!(da_ghi["modules"], json!([]));
}

#[tokio::test]
async fn khoi_phuc_tu_choi_khi_mat_tep_dung_de_doi_chieu() {
    let tam = chung_module::Tam::tao(&[]);
    let app = tao_router(tam.trang_thai());
    let tep = tam.duong("tu_xa.json");
    fs::write(&tep, br#"{"modules":[]}"#).unwrap();

    let req = yeu_cau("POST", "/api/sao-luu")
        .header(header::AUTHORIZATION, format!("Bearer {}", chung_module::KHOA_QT))
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from("{}"))
        .unwrap();
    let (ma, _, goi) = goi_tho(&app, req).await;
    assert_eq!(ma, StatusCode::OK);

    let cu = r#"{"modules":[{"id":"thu-xa","ten":"Module thử","tien_to":"thuxa","base_url":"https://dich-vu.invalid","bat":true}]}"#;
    fs::write(&tep, cu).unwrap();
    let (ma, j) = khoi_phuc_thu(&app, &goi, "kiem", None, None).await;
    assert_eq!(ma, StatusCode::OK, "{j}");
    let sha = j["sha256"].as_str().unwrap();
    let dau = j["dau_trang_thai"].as_str().unwrap();

    fs::remove_file(&tep).unwrap();
    let (ma, j) = khoi_phuc_thu(&app, &goi, "ap_dung", Some(sha), Some(dau)).await;
    assert_eq!(ma, StatusCode::CONFLICT, "{j}");
    assert_eq!(j["error"]["code"], "cau_hinh_da_doi");
    assert!(!tep.exists());
}

#[tokio::test]
async fn sao_luu_qua_api_tinh_ca_manifest() {
    let tam = chung_module::Tam::tao(&[]);
    let app = tao_router(tam.trang_thai());
    let noi_dung = format!("{{\"pad\":\"{}\"}}", "a".repeat(1_048_400 - 10));
    fs::write(tam.duong("modules.json"), &noi_dung).unwrap();
    fs::write(tam.duong("model.json"), &noi_dung).unwrap();
    let (ma, v) = sao_luu_thu(&app, json!({})).await;
    assert_eq!(ma, StatusCode::BAD_REQUEST);
    assert_eq!(v["error"]["code"], "sao_luu_qua_lon");
    assert_eq!(v["error"]["message"], "Tổng dữ liệu kèm manifest vượt trần khôi phục.");
}

#[tokio::test]
async fn sao_luu_qua_api_khong_bo_bi_mat_w2a1_hong() {
    let tam = chung_module::Tam::tao(&[]);
    let app = tao_router(tam.trang_thai());
    fs::create_dir_all(tam.duong("bi_mat")).unwrap();
    fs::write(tam.duong("bi_mat/thu.json"), b"W2A1").unwrap();
    let (ma, v) = sao_luu_thu(&app, json!({
        "mat_khau": "mat-khau-gia-de-thu",
    })).await;
    assert_eq!(ma, StatusCode::BAD_REQUEST);
    assert_eq!(
        v["error"]["message"],
        "Không đọc/giải mã được tệp bi_mat/thu.json khi sao lưu."
    );
}

#[cfg(unix)]
#[tokio::test]
async fn sao_luu_qua_api_khong_bo_tep_mat_quyen_doc() {
    use std::os::unix::fs::PermissionsExt;

    let tam = chung_module::Tam::tao(&[]);
    let app = tao_router(tam.trang_thai());
    let p = tam.duong("model.json");
    fs::write(&p, b"{}").unwrap();
    fs::set_permissions(&p, fs::Permissions::from_mode(0o000)).unwrap();
    let ket_qua_doc = fs::read(&p);
    let (ma, v) = sao_luu_thu(&app, json!({})).await;
    fs::set_permissions(&p, fs::Permissions::from_mode(0o600)).unwrap();
    // Chạy bằng root thì quyền 000 vẫn đọc được, bài này không đo được.
    if ket_qua_doc.is_ok() {
        return;
    }
    assert_eq!(ma, StatusCode::BAD_REQUEST);
    assert_eq!(
        v["error"]["message"],
        "Không đọc/giải mã được tệp model.json khi sao lưu."
    );
}

#[cfg(unix)]
#[tokio::test]
async fn sao_luu_qua_api_khong_bo_thu_muc_phien_mat_quyen_liet_ke() {
    use std::os::unix::fs::PermissionsExt;

    let tam = chung_module::Tam::tao(&[]);
    let app = tao_router(tam.trang_thai());
    let p = tam.duong("bi_mat/phien/thu");
    fs::create_dir_all(&p).unwrap();
    fs::write(p.join("thu.json"), b"{}").unwrap();
    fs::set_permissions(&p, fs::Permissions::from_mode(0o000)).unwrap();
    let ket_qua_doc = fs::read_dir(&p);
    let (ma, v) = sao_luu_thu(&app, json!({
        "mat_khau": "mat-khau-gia-de-thu",
        "kem_phien": true,
    })).await;
    fs::set_permissions(&p, fs::Permissions::from_mode(0o700)).unwrap();
    // Chạy bằng root thì quyền 000 vẫn đọc được, bài này không đo được.
    if ket_qua_doc.is_ok() {
        return;
    }
    assert_eq!(ma, StatusCode::BAD_REQUEST);
    assert_eq!(
        v["error"]["message"],
        "Không liệt kê được thư mục bi_mat/phien/thu khi sao lưu."
    );
}

#[cfg(unix)]
#[tokio::test]
async fn nhat_ky_mat_quyen_doc_tra_loi_qua_api() {
    use std::os::unix::fs::PermissionsExt;

    let (_tam, app, thu_muc) = nhat_ky_thu();
    let p = thu_muc.join("nhat_ky.1.jsonl");
    fs::write(&p, "{\"luc\":\"2000-01-01T00:00:00Z\"}\n").unwrap();
    fs::set_permissions(&p, fs::Permissions::from_mode(0o000)).unwrap();
    // Tiến trình có đặc quyền vẫn đọc được tệp không cấp quyền.
    if fs::File::open(&p).is_ok() {
        return;
    }
    assert_eq!(fs::File::open(&p).unwrap_err().kind(), std::io::ErrorKind::PermissionDenied);
    for (pt, duong) in [
        ("GET", "/api/nhat-ky"),
        ("GET", "/api/nhat-ky/kenh"),
        ("GET", "/api/nhat-ky/chuoi"),
        ("DELETE", "/api/nhat-ky?truoc_ngay=1"),
    ] {
        let (ma, _, v) = goi_nhat_ky(&app, pt, duong).await;
        assert_eq!(ma, StatusCode::INTERNAL_SERVER_ERROR, "{duong}");
        assert_eq!(v["error"]["code"], "internal_error");
    }
    assert!(p.is_file());
}

#[tokio::test]
async fn combo_json_hong_tra_500_khong_phai_danh_sach_trong() {
    let tam = chung_module::Tam::tao(&[]);
    let app = tao_router(tam.trang_thai());
    fs::write(tam.duong("combo.json"), "{hong").unwrap();
    for duong in ["/api/combo", "/api/combo/trang-thai", "/api/combo/ten-gia"] {
        let (ma, _, v) = goi_trong(
            &app,
            yeu_cau("GET", duong)
                .header(header::AUTHORIZATION, format!("Bearer {}", chung_module::KHOA_QT)),
        )
        .await;
        assert_eq!(ma, StatusCode::INTERNAL_SERVER_ERROR, "{duong}");
        assert_eq!(v["error"]["code"], "internal_error", "{duong}");
    }
}

#[tokio::test]
async fn nhat_ky_khong_bo_qua_duong_tep_cu_la_thu_muc() {
    let (_tam, app, thu_muc) = nhat_ky_thu();
    let p = thu_muc.join("nhat_ky.1.jsonl");
    fs::create_dir(&p).unwrap();
    for (pt, duong) in [
        ("GET", "/api/nhat-ky"),
        ("GET", "/api/nhat-ky/kenh"),
        ("GET", "/api/nhat-ky/chuoi"),
        ("DELETE", "/api/nhat-ky?truoc_ngay=1"),
    ] {
        let (ma, _, v) = goi_nhat_ky(&app, pt, duong).await;
        assert_eq!(ma, StatusCode::INTERNAL_SERVER_ERROR, "{duong}");
        assert_eq!(v["error"]["code"], "internal_error");
    }
    fs::remove_dir(p).unwrap();
    assert_eq!(goi_nhat_ky(&app, "GET", "/api/nhat-ky/chuoi").await.0, StatusCode::OK);
}

#[tokio::test]
async fn tat_roi_bat_lai_nguoi_dung_khong_lam_song_lai_phien_cu() {
    let tam = chung_module::Tam::tao(&[]);
    let st = tam.trang_thai();
    let app = tao_router(st.clone());
    let (ma, _, tao) = goi_json(
        &app,
        yeu_cau("POST", "/api/nguoi-dung")
            .header(header::AUTHORIZATION, format!("Bearer {}", chung_module::KHOA_QT)),
        json!({"ten_dang_nhap": "khach-gia", "vai": "user"}),
    ).await;
    assert!(ma.is_success());
    let id = tao["nguoi_dung"]["id"].as_str().expect("mã người dùng");
    let duong = format!("/api/nguoi-dung/{id}");
    let (ma, _, dat) = goi_json(
        &app,
        yeu_cau("POST", &format!("{duong}/dat-lai-mat-khau"))
            .header(header::AUTHORIZATION, format!("Bearer {}", chung_module::KHOA_QT)),
        json!({}),
    ).await;
    assert_eq!(ma, StatusCode::OK);
    let (ma, dau, _) = goi_json(
        &app,
        yeu_cau("POST", "/api/dang-nhap"),
        json!({"ten_dang_nhap": "khach-gia", "mat_khau": dat["mat_khau_moi"]}),
    ).await;
    assert_eq!(ma, StatusCode::OK);
    let cookie = dau.get_all(header::SET_COOKIE).iter()
        .map(|v| v.to_str().unwrap().split(';').next().unwrap())
        .collect::<Vec<_>>().join("; ");
    assert!(!cookie.is_empty());
    let toi = || yeu_cau("GET", "/api/toi").header(header::COOKIE, &cookie);
    assert_eq!(goi_trong(&app, toi()).await.0, StatusCode::OK);
    for bat in [false, true] {
        let (ma, _, nd) = goi_json(
            &app,
            yeu_cau("PATCH", &duong)
                .header(header::AUTHORIZATION, format!("Bearer {}", chung_module::KHOA_QT)),
            json!({"bat": bat}),
        ).await;
        assert_eq!(ma, StatusCode::OK);
        assert_eq!(nd["nguoi_dung"]["bat"], bat);
    }
    assert_eq!(goi_trong(&app, toi()).await.0, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn nhat_ky_api_bao_dung_dong_cuoi_ghi_do() {
    let (_tam, app, thu_muc) = nhat_ky_thu();
    fs::write(
        thu_muc.join("nhat_ky.jsonl"),
        "{\"kenh\":\"thu\"}\n \n{\"kenh\":",
    ).unwrap();
    let (ma, _, v) = goi_nhat_ky(&app, "GET", "/api/nhat-ky/chuoi").await;
    assert_eq!(ma, StatusCode::OK);
    assert_eq!(v["ok"], false);
    assert_eq!(v["so_loi"], 1);
    assert_eq!(v["loi"][0]["tep"], "nhat_ky.jsonl");
    assert_eq!(v["loi"][0]["dong"], 3);
    assert_eq!(v["loi"][0]["ly_do"], "ban_ghi_hong");
}

#[tokio::test]
async fn nhat_ky_lat_trang_bang_tieu_de_khong_mat_dong_trung_luc() {
    let (_tam, app, thu_muc) = nhat_ky_thu();
    let luc = "2024-01-01T00:00:00Z";
    let dong = |so| json!({"luc": luc, "kenh": "thu", "so": so}).to_string();
    fs::write(
        thu_muc.join("nhat_ky.1.jsonl"),
        format!("{}\n{}\n", dong(1), dong(2)),
    ).unwrap();
    fs::write(thu_muc.join("nhat_ky.jsonl"), format!("{}\n", dong(3))).unwrap();

    let goc = "/api/nhat-ky?kenh=thu&gioi_han=1";
    let mut duong = goc.to_string();
    for so in [3, 2, 1] {
        let (ma, dau, v) = goi_nhat_ky(&app, "GET", &duong).await;
        assert_eq!(ma, StatusCode::OK);
        assert_eq!(v.as_array().unwrap().len(), 1);
        assert_eq!(v[0]["so"], so);
        let truoc = dau["x-nhat-ky-truoc"].to_str().unwrap().replace('|', "%7C");
        duong = format!("{goc}&truoc={truoc}");
    }
    let (ma, _, v) = goi_nhat_ky(&app, "GET", &duong).await;
    assert_eq!(ma, StatusCode::OK);
    assert_eq!(v, json!([]));

    let (ma, _, v) = goi_nhat_ky(&app, "GET", &format!("{goc}&truoc={luc}")).await;
    assert_eq!(ma, StatusCode::OK);
    assert_eq!(v, json!([]));
}

#[tokio::test]
async fn nhat_ky_con_tro_co_thoi_diem_va_thu_tu_dong_trung_nhau() {
    let (_tam, app, thu_muc) = nhat_ky_thu();
    let luc = "2024-01-01T00:00:00.123456Z";
    let dong = json!({"luc": luc, "kenh": "thu"}).to_string();
    fs::write(thu_muc.join("nhat_ky.jsonl"), format!("{dong}\n{dong}\n")).unwrap();

    let goc = "/api/nhat-ky?gioi_han=1";
    let mut duong = goc.to_string();
    for lan in [1, 2] {
        let (ma, dau, v) = goi_nhat_ky(&app, "GET", &duong).await;
        assert_eq!(ma, StatusCode::OK);
        assert_eq!(v.as_array().unwrap().len(), 1);
        assert_eq!(v[0]["luc"], luc);
        let truoc = dau["x-nhat-ky-truoc"].to_str().unwrap();
        assert_eq!(truoc, format!("{luc}|{}|{lan}", sha256_hex(dong.as_bytes())));
        duong = format!("{goc}&truoc={}", truoc.replace('|', "%7C"));
    }
    let (ma, _, v) = goi_nhat_ky(&app, "GET", &duong).await;
    assert_eq!(ma, StatusCode::OK);
    assert_eq!(v, json!([]));
}

#[tokio::test]
async fn nhat_ky_lat_qua_dong_thieu_luc_va_dong_giong_het_nhau() {
    let (_tam, app, thu_muc) = nhat_ky_thu();
    fs::write(
        thu_muc.join("nhat_ky.jsonl"),
        "{\"so\":1}\n{\"so\":2}\n{\"so\":2}\n{\"so\":3,\"luc\":\"sai\"}\n",
    ).unwrap();
    let goc = "/api/nhat-ky?gioi_han=1";
    let mut duong = goc.to_string();
    for so in [3, 2, 2, 1] {
        let (ma, dau, v) = goi_nhat_ky(&app, "GET", &duong).await;
        assert_eq!(ma, StatusCode::OK);
        assert_eq!(v.as_array().unwrap().len(), 1);
        assert_eq!(v[0]["so"], so);
        let truoc = dau["x-nhat-ky-truoc"].to_str().unwrap().replace('|', "%7C");
        duong = format!("{goc}&truoc={truoc}");
    }
    let (ma, _, v) = goi_nhat_ky(&app, "GET", &duong).await;
    assert_eq!(ma, StatusCode::OK);
    assert_eq!(v, json!([]));
}

#[tokio::test]
async fn nhat_ky_xoa_mot_phan_giu_loi_va_ghi_kiem_toan() {
    let (_tam, app, thu_muc) = nhat_ky_thu();
    let cu = thu_muc.join("nhat_ky.2.jsonl");
    let hong = thu_muc.join("nhat_ky.1.jsonl");
    fs::write(&cu, "{\"luc\":\"2000-01-01T00:00:00Z\"}\n").unwrap();
    fs::create_dir(&hong).unwrap();

    let (ma, _, v) = goi_nhat_ky(&app, "DELETE", "/api/nhat-ky?truoc_ngay=1").await;
    assert_eq!(ma, StatusCode::INTERNAL_SERVER_ERROR);
    assert_eq!(v["error"]["code"], "internal_error");
    assert_eq!(v["error"]["type"], "server_error");
    assert_eq!(v["error"]["message"], "Không xoá được nhật ký cũ");
    assert_eq!(v["mot_phan"], true);
    assert_eq!(v["da_xoa"], 1);
    assert!(!cu.exists());

    fs::remove_dir(hong).unwrap();
    let (ma, _, ds) = goi_nhat_ky(&app, "GET", "/api/nhat-ky?kenh=quan_tri").await;
    assert_eq!(ma, StatusCode::OK);
    assert!(ds.as_array().unwrap().iter().any(|m| {
        m["them"]["mot_phan"] == true && m["them"]["da_xoa"] == 1
            && m["tom_tat"].as_str().is_some_and(|s| s.contains("chỉ xoá được một phần"))
    }));
}

#[tokio::test]
async fn nhat_ky_api_giu_dong_qua_tuoi_khi_dong_ho_lui() {
    let (_tam, app, thu_muc) = nhat_ky_thu();
    let mut truoc = "GOC".to_string();
    let mut dong = Vec::new();
    for luc in [
        "2000-01-01T00:00:00Z",
        "2099-01-01T00:00:00Z",
        "2000-01-02T00:00:00Z",
        "2099-01-02T00:00:00Z",
    ] {
        let mut rec = json!({"luc": luc, "truoc": truoc});
        let bam = sha256_hex(format!("{truoc}{rec}").as_bytes());
        rec["bam"] = json!(bam);
        truoc = bam;
        dong.push(rec.to_string());
    }
    fs::write(
        thu_muc.join("nhat_ky.1.jsonl"),
        format!("{}\n{}\n", dong[0], dong[1]),
    ).unwrap();
    fs::write(
        thu_muc.join("nhat_ky.jsonl"),
        format!("{}\n{}\n", dong[2], dong[3]),
    ).unwrap();

    let (ma, _, v) = goi_nhat_ky(&app, "GET", "/api/nhat-ky/chuoi").await;
    assert_eq!(ma, StatusCode::OK);
    assert_eq!(v["ok"], true);
    let (ma, _, v) = goi_nhat_ky(&app, "DELETE", "/api/nhat-ky?truoc_ngay=1").await;
    assert_eq!(ma, StatusCode::OK);
    assert_eq!(v["ok"], true);
    assert_eq!(v["da_xoa"], 1);
    assert_eq!(v["giu_qua_tuoi"], 1);
    let (ma, _, v) = goi_nhat_ky(&app, "GET", "/api/nhat-ky/chuoi").await;
    assert_eq!(ma, StatusCode::OK);
    assert_eq!(v["ok"], true);
    assert_eq!(v["neo_dau"], serde_json::from_str::<Value>(&dong[0]).unwrap()["bam"]);
}

fn khoa_khach_mau(ky_tu: char) -> String {
    format!("w2a_{}", std::iter::repeat_n(ky_tu, 43).collect::<String>())
}

fn ghi_khoa_khach(du_lieu: &Path, muc: &[(&str, &str, &[&str])]) {
    let ds: Vec<Value> = muc
        .iter()
        .map(|(id, tho, pham_vi)| {
            json!({
                "id": id,
                "nhan": id,
                "bat": true,
                "pham_vi": pham_vi,
                "bam": sha256_hex(tho.as_bytes()),
                "so_luot": 0_u64,
            })
        })
        .collect();
    fs::write(
        du_lieu.join("khoa_khach.json"),
        json!({ "khoa": ds }).to_string(),
    )
    .unwrap();
}

fn ghi_manifest_mod_gui(du_lieu: &Path) {
    let thu_muc = du_lieu.join("modules").join("mod-gui");
    fs::create_dir_all(&thu_muc).unwrap();
    fs::write(
        thu_muc.join("manifest.json"),
        json!({
            "id": "mod-gui",
            "ten": "Module gửi thử",
            "tien_to": "modgui",
            "cung_cap": ["kenh_ra"],
        })
        .to_string(),
    )
    .unwrap();
}

fn ghi_bi_mat_webhook(du_lieu: &Path, module: &str, bi_mat: &str) {
    let thu_muc = du_lieu.join("bi_mat");
    fs::create_dir_all(&thu_muc).unwrap();
    fs::write(
        thu_muc.join(format!("{module}.json")),
        json!({ "webhook_secret": bi_mat }).to_string(),
    )
    .unwrap();
}

fn ky_hmac_sha256_hex(bi_mat: &str, than: &[u8]) -> String {
    let mut mac = HmacSha256::new_from_slice(bi_mat.as_bytes()).unwrap();
    mac.update(than);
    let digest = mac.finalize().into_bytes();
    let mut out = String::with_capacity(64);
    for b in digest {
        use std::fmt::Write as _;
        let _ = write!(&mut out, "{b:02x}");
    }
    out
}

fn tao_multipart(boundary: &str, kenh_id: &str, noi_dung_json: &str, ten_tep: &str, du_lieu_tep: &[u8]) -> Vec<u8> {
    let mut body = Vec::new();
    body.extend_from_slice(format!("--{boundary}\r\n").as_bytes());
    body.extend_from_slice(b"Content-Disposition: form-data; name=\"kenh_id\"\r\n\r\n");
    body.extend_from_slice(kenh_id.as_bytes());
    body.extend_from_slice(b"\r\n");

    body.extend_from_slice(format!("--{boundary}\r\n").as_bytes());
    body.extend_from_slice(b"Content-Disposition: form-data; name=\"noi_dung\"\r\n\r\n");
    body.extend_from_slice(noi_dung_json.as_bytes());
    body.extend_from_slice(b"\r\n");

    body.extend_from_slice(format!("--{boundary}\r\n").as_bytes());
    body.extend_from_slice(
        format!(
            "Content-Disposition: form-data; name=\"tep\"; filename=\"{ten_tep}\"\r\nContent-Type: text/plain\r\n\r\n"
        )
        .as_bytes(),
    );
    body.extend_from_slice(du_lieu_tep);
    body.extend_from_slice(b"\r\n");

    body.extend_from_slice(format!("--{boundary}--\r\n").as_bytes());
    body
}

struct MockKenhRa {
    id: String,
    kenh: Vec<KenhDich>,
    da_gui: Arc<Mutex<Vec<(KenhDich, Value)>>>,
}

impl MockKenhRa {
    fn moi(id: &str, kenh: Vec<KenhDich>) -> (Arc<Self>, Arc<Mutex<Vec<(KenhDich, Value)>>>) {
        let da_gui = Arc::new(Mutex::new(Vec::new()));
        let prov = Arc::new(Self {
            id: id.to_string(),
            kenh,
            da_gui: Arc::clone(&da_gui),
        });
        (prov, da_gui)
    }
}

impl KenhRaProvider for MockKenhRa {
    fn id(&self) -> &str {
        &self.id
    }

    fn kenh_ra(&self) -> Result<Vec<KenhDich>, String> {
        Ok(self.kenh.clone())
    }

    fn gui_tin(&self, dich: KenhDich, noi_dung: Value) -> BoxFuture<'_, Result<Value, String>> {
        let da_gui = Arc::clone(&self.da_gui);
        Box::pin(async move {
            da_gui.lock().unwrap().push((dich, noi_dung));
            Ok(json!({ "ok": true }))
        })
    }
}

struct MockWebhook {
    id: String,
    cfg: CauHinhWebhook,
    tin_vao: Vec<Value>,
    da_goi: Arc<Mutex<Vec<Value>>>,
}

impl MockWebhook {
    fn moi(
        id: &str,
        cfg: CauHinhWebhook,
        tin_vao: Vec<Value>,
    ) -> (Arc<Self>, Arc<Mutex<Vec<Value>>>) {
        let da_goi = Arc::new(Mutex::new(Vec::new()));
        let prov = Arc::new(Self {
            id: id.to_string(),
            cfg,
            tin_vao,
            da_goi: Arc::clone(&da_goi),
        });
        (prov, da_goi)
    }
}

impl WebhookProvider for MockWebhook {
    fn id(&self) -> &str {
        &self.id
    }

    fn cau_hinh(&self) -> CauHinhWebhook {
        self.cfg.clone()
    }

    fn id_su_kien(&self, body: &Value) -> Option<String> {
        body.get("event_id").and_then(Value::as_str).map(str::to_string)
    }

    fn xu_ly(&self, payload: Value) -> BoxFuture<'_, Result<Value, String>> {
        let da_goi = Arc::clone(&self.da_goi);
        let tin_vao = self.tin_vao.clone();
        Box::pin(async move {
            da_goi.lock().unwrap().push(payload);
            Ok(json!({
                "ok": true,
                "da_nhan": true,
                "tin_vao": tin_vao,
            }))
        })
    }
}

fn hai_kenh_mau() -> Vec<KenhDich> {
    vec![
        KenhDich {
            kenh_id: "kenh-1".to_string(),
            ten: Some("Kênh chính".to_string()),
        },
        KenhDich {
            kenh_id: "kenh-2".to_string(),
            ten: Some("Kênh phụ".to_string()),
        },
    ]
}

const TUYEN_SO_THIET_BI: &[(&str, &str)] = &[
    ("GET", "/api/so-thiet-bi"),
    ("GET", "/api/so-thiet-bi/trang-thai"),
    ("POST", "/api/so-thiet-bi/chot"),
    ("POST", "/api/so-thiet-bi/tiep-tuc"),
    ("GET", "/api/so-thiet-bi/bao"),
    ("PUT", "/api/so-thiet-bi/bao"),
    ("POST", "/api/so-thiet-bi/bao/thu"),
    ("PATCH", "/api/so-thiet-bi/08:11:22:33:44:55"),
    ("DELETE", "/api/so-thiet-bi/08:11:22:33:44:55"),
];

const TUYEN_KENH_VAO: &[(&str, &str)] = &[
    ("GET", "/api/kenh-vao/nguoi"),
    ("PUT", "/api/kenh-vao/nguoi"),
    ("DELETE", "/api/kenh-vao/nguoi/mod-gui/nguoi_1"),
    ("GET", "/api/kenh-vao/la"),
    ("GET", "/api/kenh-vao/lenh"),
    ("GET", "/api/kenh-vao/trang-thai"),
];

#[tokio::test]
async fn ssrf_chan_dai_noi_bo_metadata_userinfo_va_ipv4_mapped() {
    let url_bi_chan = [
        "http://127.0.0.1/x",
        "http://10.0.0.1/x",
        "http://172.16.0.1/x",
        "http://192.168.1.1/x",
        "http://169.254.169.254/latest/meta-data",
        "http://100.64.0.1/x",
        "http://[::1]/x",
        "http://[fc00::1]/x",
        "http://[fe80::1]/x",
        "file:///etc/passwd",
        "https://user:pass@example.com/hook",
        "http://[::ffff:127.0.0.1]/x",
        "http://[::ffff:192.168.1.1]/x",
    ];

    for url in url_bi_chan {
        assert!(
            kiem_va_phan_giai_url_cong_khai(url, false).await.is_err(),
            "kiem_va_phan_giai_url_cong_khai phải chặn {url}"
        );
        assert!(
            kiem_url_webhook_an_toan(url, false).await.is_err(),
            "kiem_url_webhook_an_toan phải chặn {url}"
        );
    }

    assert!(
        kiem_va_phan_giai_url_cong_khai("http://127.0.0.1:8080/hook", false)
            .await
            .is_err()
    );
    assert!(
        kiem_url_webhook_an_toan("http://127.0.0.1:8080/hook", false)
            .await
            .is_err()
    );
    assert!(
        kiem_va_phan_giai_url_cong_khai("http://127.0.0.1:8080/hook", true)
            .await
            .is_ok()
    );
    assert!(
        kiem_url_webhook_an_toan("http://127.0.0.1:8080/hook", true)
            .await
            .is_ok()
    );

    assert!(
        kiem_va_phan_giai_url_cong_khai("https://1.1.1.1/hook", false)
            .await
            .is_ok()
    );
    assert!(
        kiem_url_webhook_an_toan("https://1.1.1.1/hook", false)
            .await
            .is_ok()
    );
}

#[tokio::test]
async fn gui_ra_kiem_xac_thuc_pham_vi_json_multipart_gioi_han_va_tran_byte() {
    let tam = ThuMucTam::tao();
    let khoa_wildcard = khoa_khach_mau('a');
    let khoa_chat = khoa_khach_mau('b');
    let khoa_gui_khac = khoa_khach_mau('c');
    let khoa_gui_dung = khoa_khach_mau('d');
    ghi_khoa_khach(
        &tam.0,
        &[
            ("kk_wild", &khoa_wildcard, &["*"]),
            ("kk_chat", &khoa_chat, &["chat"]),
            ("kk_khac", &khoa_gui_khac, &["gui:khac"]),
            ("kk_dung", &khoa_gui_dung, &["gui:mod_gui"]),
        ],
    );

    let state = tao_state(&tam.0, &[("WEB2API_ADMIN_KEY", KHOA_QT_GIA)]);
    let (prov, da_gui) = MockKenhRa::moi("mod-gui", hai_kenh_mau());
    state.quan_tri.gui_ra.dang_ky(prov);
    let app = tao_router(state);

    // 401 thiếu xác thực
    let (ma, _, _) = goi_json(
        &app,
        yeu_cau("POST", "/api/gui/mod-gui"),
        json!({ "kenh_id": "kenh-1", "noi_dung": { "van_ban": "hi" } }),
    )
    .await;
    assert_eq!(ma, StatusCode::UNAUTHORIZED);

    // 403 khoá khách wildcard, chat, và gui:khac
    for (ten, khoa) in [
        ("wildcard", &khoa_wildcard),
        ("chat", &khoa_chat),
        ("gui:khac", &khoa_gui_khac),
    ] {
        let (ma, _, j) = goi_json(
            &app,
            yeu_cau("POST", "/api/gui/mod-gui")
                .header(header::AUTHORIZATION, format!("Bearer {khoa}")),
            json!({ "kenh_id": "kenh-1", "noi_dung": { "van_ban": "hi" } }),
        )
        .await;
        assert_eq!(ma, StatusCode::FORBIDDEN, "phải chặn khoá {ten}");
        assert_eq!(j["error"]["code"], "insufficient_scope", "{ten}");
    }

    // 200 JSON hợp lệ với khoá đúng phạm vi
    let (ma, dau, j) = goi_json(
        &app,
        yeu_cau("POST", "/api/gui/mod-gui")
            .header(header::AUTHORIZATION, format!("Bearer {khoa_gui_dung}")),
        json!({ "kenh_id": "kenh-2", "noi_dung": { "van_ban": "xin chao" } }),
    )
    .await;
    assert_eq!(ma, StatusCode::OK);
    assert_eq!(dau[header::CACHE_CONTROL], "no-store");
    assert_eq!(j, json!({ "ok": true, "kenh": "kenh-2" }));

    // 200 multipart/form-data kèm tệp đính kèm
    let boundary = "----w2a-test-boundary-001";
    let du_lieu_tep = b"noi-dung-tep-thu-nghiem";
    let mp_body = tao_multipart(
        boundary,
        "kenh-1",
        r#"{"van_ban":"co tep"}"#,
        "ghi-chu.txt",
        du_lieu_tep,
    );
    let mp_req = yeu_cau("POST", "/api/gui/mod-gui")
        .header(header::AUTHORIZATION, format!("Bearer {khoa_gui_dung}"))
        .header(
            header::CONTENT_TYPE,
            format!("multipart/form-data; boundary={boundary}"),
        )
        .body(Body::from(mp_body))
        .unwrap();
    let (ma, _, bytes) = goi_tho(&app, mp_req).await;
    assert_eq!(ma, StatusCode::OK);
    let j_mp: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(j_mp, json!({ "ok": true, "kenh": "kenh-1" }));
    {
        let log = da_gui.lock().unwrap();
        assert_eq!(log.len(), 2);
        assert_eq!(log[1].0.kenh_id, "kenh-1");
        assert_eq!(log[1].1["van_ban"], "co tep");
        let tep_arr = log[1].1["_tep"].as_array().unwrap();
        assert_eq!(tep_arr.len(), 1);
        assert_eq!(tep_arr[0]["ten"], "ghi-chu.txt");
        assert_eq!(tep_arr[0]["kieu"], "text/plain");
        assert_eq!(tep_arr[0]["du_lieu"], STANDARD.encode(du_lieu_tep));
    }

    // 404 module không tồn tại / kenh_id không tồn tại
    let (ma, _, j) = goi_json(
        &app,
        yeu_cau("POST", "/api/gui/mod-khong-co")
            .header(header::AUTHORIZATION, format!("Bearer {KHOA_QT_GIA}")),
        json!({ "kenh_id": "kenh-1", "noi_dung": {} }),
    )
    .await;
    assert_eq!(ma, StatusCode::NOT_FOUND);
    assert_eq!(j["error"]["code"], "module_khong_co");

    let (ma, _, j) = goi_json(
        &app,
        yeu_cau("POST", "/api/gui/mod-gui")
            .header(header::AUTHORIZATION, format!("Bearer {khoa_gui_dung}")),
        json!({ "kenh_id": "kenh-la", "noi_dung": {} }),
    )
    .await;
    assert_eq!(ma, StatusCode::NOT_FOUND);
    assert_eq!(j["error"]["code"], "kenh_khong_co");

    // 400 thiếu kenh_id khi provider có > 1 kênh
    let (ma, _, j) = goi_json(
        &app,
        yeu_cau("POST", "/api/gui/mod-gui")
            .header(header::AUTHORIZATION, format!("Bearer {khoa_gui_dung}")),
        json!({ "noi_dung": { "van_ban": "thieu kenh" } }),
    )
    .await;
    assert_eq!(ma, StatusCode::BAD_REQUEST);
    assert_eq!(j["error"]["code"], "kenh_required");

    // 413 thân JSON vượt 16384 byte
    let lon = "x".repeat(17_000);
    let (ma, _, j) = goi_json(
        &app,
        yeu_cau("POST", "/api/gui/mod-gui")
            .header(header::AUTHORIZATION, format!("Bearer {khoa_gui_dung}")),
        json!({ "kenh_id": "kenh-1", "noi_dung": { "van_ban": lon } }),
    )
    .await;
    assert_eq!(ma, StatusCode::PAYLOAD_TOO_LARGE);
    assert_eq!(j["error"]["code"], "request_too_large");

    // 429 hạn dòng 20 lượt/phút theo (nguoi_goi, module) — đã gửi 2 lượt thành công ở trên
    for luot in 3_u32..=20_u32 {
        let (ma, _, _) = goi_json(
            &app,
            yeu_cau("POST", "/api/gui/mod-gui")
                .header(header::AUTHORIZATION, format!("Bearer {khoa_gui_dung}")),
            json!({ "kenh_id": "kenh-1", "noi_dung": { "van_ban": format!("tin {luot}") } }),
        )
        .await;
        assert_eq!(ma, StatusCode::OK, "lượt thứ {luot} phải thành công");
    }
    let (ma, dau_429, j_429) = goi_json(
        &app,
        yeu_cau("POST", "/api/gui/mod-gui")
            .header(header::AUTHORIZATION, format!("Bearer {khoa_gui_dung}")),
        json!({ "kenh_id": "kenh-1", "noi_dung": { "van_ban": "vuot tran" } }),
    )
    .await;
    assert_eq!(ma, StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(j_429["error"]["code"], "rate_limit_exceeded");
    assert!(dau_429.get(header::RETRY_AFTER).is_some());
}

#[tokio::test]
async fn webhook_bao_mat_hmac_anti_oracle_phat_lai_va_chuyen_kenh_vao() {
    let tam = ThuMucTam::tao();
    let khoa_khach = khoa_khach_mau('e');
    ghi_khoa_khach(&tam.0, &[("kk_wh", &khoa_khach, &["chat"])]);

    let state = tao_state(&tam.0, &[("WEB2API_ADMIN_KEY", KHOA_QT_GIA)]);
    let cfg = CauHinhWebhook {
        bi_mat: Some("webhook_secret".to_string()),
        chu_ky: Some("header:X-Hub-Sig".to_string()),
        thuat_toan: "hmac-sha256".to_string(),
        tran_byte: Some(256),
    };
    let tin_vao_mau = vec![json!({
        "id_tin": "tin-wh-1",
        "nguoi_gui": "nguoi_la_1",
        "noi_gui": "kenh-1",
        "van_ban": "xin chao tu webhook",
        "ten_tu_khai": "Khach La",
    })];
    let (prov, da_goi) = MockWebhook::moi("mod-wh", cfg, tin_vao_mau);
    state.quan_tri.webhook.dang_ky(prov);
    let app = tao_router(state);

    // 403 khoá khách Bearer bị chặn bởi chan_khach
    let (ma, _, _) = goi_json(
        &app,
        yeu_cau("POST", &format!("/api/webhook/mod-wh/{BI_MAT_WEBHOOK}"))
            .header(header::AUTHORIZATION, format!("Bearer {khoa_khach}")),
        json!({ "event_id": "evt-0" }),
    )
    .await;
    assert_eq!(ma, StatusCode::FORBIDDEN);

    // 404 thân rỗng (0 byte) cho module không tồn tại (anti-oracle)
    let req_khong_co = yeu_cau("POST", "/api/webhook/mod-khong-co/ma-bat-ky")
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from("{}"))
        .unwrap();
    let (ma, dau, bytes) = goi_tho(&app, req_khong_co).await;
    assert_eq!(ma, StatusCode::NOT_FOUND);
    assert_eq!(dau[header::CACHE_CONTROL], "no-store");
    assert!(bytes.is_empty(), "404 anti-oracle phải rỗng");

    // 503 webhook_chua_cau_hinh khi thiếu bí mật trong bi_mat/<module>.json
    let (ma, _, j) = goi_json(
        &app,
        yeu_cau("POST", &format!("/api/webhook/mod-wh/{BI_MAT_WEBHOOK}")),
        json!({ "event_id": "evt-1" }),
    )
    .await;
    assert_eq!(ma, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(j["error"]["code"], "webhook_chua_cau_hinh");

    // Ghi bí mật cho mod-wh
    ghi_bi_mat_webhook(&tam.0, "mod-wh", BI_MAT_WEBHOOK);

    // 404 thân rỗng khi sai mã trên URL
    let req_sai_ma = yeu_cau("POST", "/api/webhook/mod-wh/ma-sai")
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from("{}"))
        .unwrap();
    let (ma, _, bytes) = goi_tho(&app, req_sai_ma).await;
    assert_eq!(ma, StatusCode::NOT_FOUND);
    assert!(bytes.is_empty());

    let than_hop_le = br#"{"event_id":"evt-1","noi":"ok"}"#;
    let chu_ky_dung = format!("sha256={}", ky_hmac_sha256_hex(BI_MAT_WEBHOOK, than_hop_le));

    // 404 thân rỗng khi thiếu chữ ký HMAC
    let req_thieu_sig = yeu_cau("POST", &format!("/api/webhook/mod-wh/{BI_MAT_WEBHOOK}"))
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(than_hop_le.as_slice()))
        .unwrap();
    let (ma, _, bytes) = goi_tho(&app, req_thieu_sig).await;
    assert_eq!(ma, StatusCode::NOT_FOUND);
    assert!(bytes.is_empty());

    // 404 thân rỗng khi sai chữ ký HMAC
    let req_sai_sig = yeu_cau("POST", &format!("/api/webhook/mod-wh/{BI_MAT_WEBHOOK}"))
        .header(header::CONTENT_TYPE, "application/json")
        .header("X-Hub-Sig", format!("sha256={}", "0".repeat(64)))
        .body(Body::from(than_hop_le.as_slice()))
        .unwrap();
    let (ma, _, bytes) = goi_tho(&app, req_sai_sig).await;
    assert_eq!(ma, StatusCode::NOT_FOUND);
    assert!(bytes.is_empty());

    // 404 thân rỗng khi JSON hỏng (nhưng chữ ký hợp lệ)
    let than_hong = b"{khong-phai-json";
    let sig_hong = format!("sha256={}", ky_hmac_sha256_hex(BI_MAT_WEBHOOK, than_hong));
    let req_hong = yeu_cau("POST", &format!("/api/webhook/mod-wh/{BI_MAT_WEBHOOK}"))
        .header(header::CONTENT_TYPE, "application/json")
        .header("X-Hub-Sig", sig_hong)
        .body(Body::from(than_hong.as_slice()))
        .unwrap();
    let (ma, _, bytes) = goi_tho(&app, req_hong).await;
    assert_eq!(ma, StatusCode::NOT_FOUND);
    assert!(bytes.is_empty());

    // 413 thân vượt tran_byte (256 byte)
    let than_lon = format!(r#"{{"event_id":"evt-big","pad":"{}"}}"#, "a".repeat(300));
    let sig_lon = format!(
        "sha256={}",
        ky_hmac_sha256_hex(BI_MAT_WEBHOOK, than_lon.as_bytes())
    );
    let req_lon = yeu_cau("POST", &format!("/api/webhook/mod-wh/{BI_MAT_WEBHOOK}"))
        .header(header::CONTENT_TYPE, "application/json")
        .header("X-Hub-Sig", sig_lon)
        .body(Body::from(than_lon))
        .unwrap();
    let (ma, _, bytes) = goi_tho(&app, req_lon).await;
    assert_eq!(ma, StatusCode::PAYLOAD_TOO_LARGE);
    let j_lon: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(j_lon["error"]["code"], "request_too_large");

    // 200 hợp lệ: tước tin_vao khỏi phản hồi và chuyển tiếp tới kenh_vao
    let req_ok = yeu_cau("POST", &format!("/api/webhook/mod-wh/{BI_MAT_WEBHOOK}"))
        .header(header::CONTENT_TYPE, "application/json")
        .header("X-Hub-Sig", &chu_ky_dung)
        .body(Body::from(than_hop_le.as_slice()))
        .unwrap();
    let (ma, dau, bytes) = goi_tho(&app, req_ok).await;
    assert_eq!(ma, StatusCode::OK);
    assert_eq!(dau[header::CACHE_CONTROL], "no-store");
    let j_ok: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(j_ok["ok"], true);
    assert_eq!(j_ok["da_nhan"], true);
    assert!(j_ok.get("tin_vao").is_none(), "phản hồi không được chứa tin_vao");
    {
        let log = da_goi.lock().unwrap();
        assert_eq!(log.len(), 1);
        assert_eq!(log[0]["nguon_ngoai"], true);
    }

    // Xác minh tin_vao đã được chuyển tới kenh_vao (người lạ xuất hiện ở GET /api/kenh-vao/la)
    let (ma, _, j_la) = goi_trong(
        &app,
        yeu_cau("GET", "/api/kenh-vao/la")
            .header(header::AUTHORIZATION, format!("Bearer {KHOA_QT_GIA}")),
    )
    .await;
    assert_eq!(ma, StatusCode::OK);
    let ds_la = j_la.as_array().unwrap();
    assert_eq!(ds_la.len(), 1);
    assert_eq!(ds_la[0]["module"], "mod-wh");
    assert_eq!(ds_la[0]["nguoi_id"], "nguoi_la_1");
    assert_eq!(ds_la[0]["ten_tu_khai"], "Khach La");

    // 200 thân rỗng khi phát lại cùng event_id
    let req_replay = yeu_cau("POST", &format!("/api/webhook/mod-wh/{BI_MAT_WEBHOOK}"))
        .header(header::CONTENT_TYPE, "application/json")
        .header("X-Hub-Sig", chu_ky_dung)
        .body(Body::from(than_hop_le.as_slice()))
        .unwrap();
    let (ma, _, bytes) = goi_tho(&app, req_replay).await;
    assert_eq!(ma, StatusCode::OK);
    assert!(bytes.is_empty(), "phát lại phải trả 200 thân rỗng");
    assert_eq!(da_goi.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn so_thiet_bi_du_9_tuyen_bao_thu_sua_xoa_va_kho_hong() {
    let tam = ThuMucTam::tao();
    let khoa_khach = khoa_khach_mau('f');
    ghi_khoa_khach(&tam.0, &[("kk_stb", &khoa_khach, &["*"])]);

    let state = tao_state(&tam.0, &[("WEB2API_ADMIN_KEY", KHOA_QT_GIA)]);
    let (prov, da_gui) = MockKenhRa::moi("mod-gui", hai_kenh_mau());
    state.quan_tri.gui_ra.dang_ky(prov);
    let app = tao_router(state);

    // 401/403 trên cả 9 tuyến
    for &(pp, duong) in TUYEN_SO_THIET_BI {
        let (ma, _, _) = goi_json(&app, yeu_cau(pp, duong), json!({})).await;
        assert_eq!(ma, StatusCode::UNAUTHORIZED, "{pp} {duong}");
        let (ma, _, _) = goi_json(
            &app,
            yeu_cau(pp, duong).header(header::AUTHORIZATION, format!("Bearer {khoa_khach}")),
            json!({}),
        )
        .await;
        assert_eq!(ma, StatusCode::FORBIDDEN, "khách {pp} {duong}");
    }

    let admin_hdr = format!("Bearer {KHOA_QT_GIA}");

    // Gieo dữ liệu so_thiet_bi.json
    let so_mau = json!({
        "da_chot": false,
        "tam_dung": true,
        "cau_hinh_bao": {
            "bat": false,
            "dich": [],
            "bao_mac_ngau_nhien": "gop",
        },
        "trang_thai_nguon": {},
        "thiet_bi": {
            "08:11:22:33:44:55": {
                "mac": "08:11:22:33:44:55",
                "ip": "192.168.1.10",
                "ten": "Máy chủ Đèn",
                "trang_thai": "la",
                "da_bao": {},
            },
            "aa:bb:cc:dd:ee:02": {
                "mac": "aa:bb:cc:dd:ee:02",
                "ip": "192.168.1.11",
                "ten": "Điện thoại",
                "trang_thai": "la",
                "da_bao": {},
            },
            "0c:11:22:33:44:66": {
                "mac": "0c:11:22:33:44:66",
                "ip": "192.168.1.12",
                "ten": "Tủ lạnh",
                "trang_thai": "quen",
                "da_bao": {},
            },
        },
    });
    fs::write(tam.0.join("so_thiet_bi.json"), so_mau.to_string()).unwrap();

    // GET /api/so-thiet-bi lọc trang_thai và q không phân biệt dấu
    let (ma, _, j_la) = goi_trong(
        &app,
        yeu_cau("GET", "/api/so-thiet-bi?trang_thai=la").header(header::AUTHORIZATION, &admin_hdr),
    )
    .await;
    assert_eq!(ma, StatusCode::OK);
    assert_eq!(j_la.as_array().unwrap().len(), 2);

    let (ma, _, j_q) = goi_trong(
        &app,
        yeu_cau("GET", "/api/so-thiet-bi?q=den").header(header::AUTHORIZATION, &admin_hdr),
    )
    .await;
    assert_eq!(ma, StatusCode::OK);
    let ds_q = j_q.as_array().unwrap();
    assert_eq!(ds_q.len(), 1);
    assert_eq!(ds_q[0]["mac"], "08:11:22:33:44:55");

    // GET /api/so-thiet-bi/trang-thai
    let (ma, _, j_tt) = goi_trong(
        &app,
        yeu_cau("GET", "/api/so-thiet-bi/trang-thai").header(header::AUTHORIZATION, &admin_hdr),
    )
    .await;
    assert_eq!(ma, StatusCode::OK);
    assert_eq!(j_tt["tong"], 3);
    assert_eq!(j_tt["la"], 2);
    assert_eq!(j_tt["quen"], 1);
    assert_eq!(j_tt["bo_qua"], 0);
    assert_eq!(j_tt["chua_bao"], 2);
    assert_eq!(j_tt["da_chot"], false);
    assert_eq!(j_tt["tam_dung"], true);
    assert_eq!(j_tt["loi_kho"], false);

    // POST /api/so-thiet-bi/tiep-tuc xoá tam_dung
    let (ma, _, j_tiep) = goi_trong(
        &app,
        yeu_cau("POST", "/api/so-thiet-bi/tiep-tuc").header(header::AUTHORIZATION, &admin_hdr),
    )
    .await;
    assert_eq!(ma, StatusCode::OK);
    assert_eq!(j_tiep, json!({ "ok": true, "tam_dung": false }));

    // POST /api/so-thiet-bi/chot chuyển la -> quen và đặt da_chot = true
    let (ma, _, j_chot) = goi_trong(
        &app,
        yeu_cau("POST", "/api/so-thiet-bi/chot").header(header::AUTHORIZATION, &admin_hdr),
    )
    .await;
    assert_eq!(ma, StatusCode::OK);
    assert_eq!(j_chot["da_chot"], true);
    assert_eq!(j_chot["so_luong"], 2);

    let (ma, _, j_tt_sau) = goi_trong(
        &app,
        yeu_cau("GET", "/api/so-thiet-bi/trang-thai").header(header::AUTHORIZATION, &admin_hdr),
    )
    .await;
    assert_eq!(ma, StatusCode::OK);
    assert_eq!(j_tt_sau["la"], 0);
    assert_eq!(j_tt_sau["quen"], 3);
    assert_eq!(j_tt_sau["da_chot"], true);
    assert_eq!(j_tt_sau["tam_dung"], false);

    // PUT /api/so-thiet-bi/bao kiểm bao_mac_ngau_nhien và đích hợp lệ
    let (ma, _, _) = goi_json(
        &app,
        yeu_cau("PUT", "/api/so-thiet-bi/bao").header(header::AUTHORIZATION, &admin_hdr),
        json!({ "bat": true, "bao_mac_ngau_nhien": "sai", "dich": [] }),
    )
    .await;
    assert_eq!(ma, StatusCode::BAD_REQUEST);

    let (ma, _, j_mod_sai) = goi_json(
        &app,
        yeu_cau("PUT", "/api/so-thiet-bi/bao").header(header::AUTHORIZATION, &admin_hdr),
        json!({ "bat": true, "dich": [{ "module": "khong-co", "kenh_id": "kenh-1" }] }),
    )
    .await;
    assert_eq!(ma, StatusCode::BAD_REQUEST);
    assert_eq!(j_mod_sai["error"]["code"], "module_khong_co");

    let (ma, _, j_kenh_sai) = goi_json(
        &app,
        yeu_cau("PUT", "/api/so-thiet-bi/bao").header(header::AUTHORIZATION, &admin_hdr),
        json!({ "bat": true, "dich": [{ "module": "mod-gui", "kenh_id": "kenh-sai" }] }),
    )
    .await;
    assert_eq!(ma, StatusCode::BAD_REQUEST);
    assert_eq!(j_kenh_sai["error"]["code"], "kenh_khong_co");

    let (ma, _, j_bao_ok) = goi_json(
        &app,
        yeu_cau("PUT", "/api/so-thiet-bi/bao").header(header::AUTHORIZATION, &admin_hdr),
        json!({
            "bat": true,
            "bao_mac_ngau_nhien": "co",
            "dich": [{ "module": "mod-gui", "kenh_id": "kenh-1" }],
        }),
    )
    .await;
    assert_eq!(ma, StatusCode::OK);
    assert_eq!(j_bao_ok["bat"], true);

    let tho_tren_dia = fs::read_to_string(tam.0.join("so_thiet_bi.json")).unwrap();
    assert!(!tho_tren_dia.contains("hop_le"));

    // GET /api/so-thiet-bi/bao trả hop_le: true
    let (ma, _, j_bao_get) = goi_trong(
        &app,
        yeu_cau("GET", "/api/so-thiet-bi/bao").header(header::AUTHORIZATION, &admin_hdr),
    )
    .await;
    assert_eq!(ma, StatusCode::OK);
    assert_eq!(j_bao_get["dich"][0]["hop_le"], true);

    // POST /api/so-thiet-bi/bao/thu gửi qua mock KenhRaProvider
    let (ma, _, j_thu) = goi_trong(
        &app,
        yeu_cau("POST", "/api/so-thiet-bi/bao/thu").header(header::AUTHORIZATION, &admin_hdr),
    )
    .await;
    assert_eq!(ma, StatusCode::OK);
    assert_eq!(j_thu["ok"], true);
    assert_eq!(j_thu["ket_qua"][0]["ok"], true);
    assert_eq!(da_gui.lock().unwrap().len(), 1);
    assert_eq!(da_gui.lock().unwrap()[0].0.kenh_id, "kenh-1");

    // PATCH /api/so-thiet-bi/{mac}
    let (ma, _, j_mac_loi) = goi_json(
        &app,
        yeu_cau("PATCH", "/api/so-thiet-bi/khong-hop-le")
            .header(header::AUTHORIZATION, &admin_hdr),
        json!({ "ten": "Thu" }),
    )
    .await;
    assert_eq!(ma, StatusCode::NOT_FOUND);
    assert_eq!(j_mac_loi["error"]["code"], "mac_khong_hop_le");

    let (ma, _, j_mac_thieu) = goi_json(
        &app,
        yeu_cau("PATCH", "/api/so-thiet-bi/08:11:22:33:44:99")
            .header(header::AUTHORIZATION, &admin_hdr),
        json!({ "ten": "Thu" }),
    )
    .await;
    assert_eq!(ma, StatusCode::NOT_FOUND);
    assert_eq!(j_mac_thieu["error"]["code"], "thiet_bi_khong_co");

    let (ma, _, j_sua) = goi_json(
        &app,
        yeu_cau("PATCH", "/api/so-thiet-bi/08:11:22:33:44:55")
            .header(header::AUTHORIZATION, &admin_hdr),
        json!({ "ten": "May chinh", "trang_thai": "bo_qua" }),
    )
    .await;
    assert_eq!(ma, StatusCode::OK);
    assert_eq!(j_sua["ten"], "May chinh");
    assert_eq!(j_sua["trang_thai"], "bo_qua");

    // DELETE /api/so-thiet-bi/{mac}
    let (ma, _, j_xoa) = goi_trong(
        &app,
        yeu_cau("DELETE", "/api/so-thiet-bi/08:11:22:33:44:55")
            .header(header::AUTHORIZATION, &admin_hdr),
    )
    .await;
    assert_eq!(ma, StatusCode::OK);
    assert_eq!(j_xoa, json!({ "ok": true, "mac": "08:11:22:33:44:55" }));

    let (ma, _, j_xoa_lai) = goi_trong(
        &app,
        yeu_cau("DELETE", "/api/so-thiet-bi/08:11:22:33:44:55")
            .header(header::AUTHORIZATION, &admin_hdr),
    )
    .await;
    assert_eq!(ma, StatusCode::NOT_FOUND);
    assert_eq!(j_xoa_lai["error"]["code"], "thiet_bi_khong_co");

    // Kho hỏng -> 503 kho_loi trên /api/so-thiet-bi và 200 loi_kho: true trên /trang-thai
    fs::write(tam.0.join("so_thiet_bi.json"), "{json-hong").unwrap();
    let (ma, _, j_loi) = goi_trong(
        &app,
        yeu_cau("GET", "/api/so-thiet-bi").header(header::AUTHORIZATION, &admin_hdr),
    )
    .await;
    assert_eq!(ma, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(j_loi["error"]["code"], "kho_loi");

    let (ma, _, j_tt_loi) = goi_trong(
        &app,
        yeu_cau("GET", "/api/so-thiet-bi/trang-thai").header(header::AUTHORIZATION, &admin_hdr),
    )
    .await;
    assert_eq!(ma, StatusCode::OK);
    assert_eq!(j_tt_loi["loi_kho"], true);
}

#[tokio::test]
async fn kenh_vao_du_6_tuyen_nguoi_lenh_la_va_kho_hong() {
    let tam = ThuMucTam::tao();
    let khoa_khach = khoa_khach_mau('g');
    ghi_khoa_khach(&tam.0, &[("kk_kv", &khoa_khach, &["*"])]);
    ghi_manifest_mod_gui(&tam.0);

    let state = tao_state(&tam.0, &[("WEB2API_ADMIN_KEY", KHOA_QT_GIA)]);
    let (prov, _da_gui) = MockKenhRa::moi("mod-gui", hai_kenh_mau());
    state.quan_tri.gui_ra.dang_ky(prov);
    let app = tao_router(state);

    // 401/403 trên cả 6 tuyến
    for &(pp, duong) in TUYEN_KENH_VAO {
        let (ma, _, _) = goi_json(&app, yeu_cau(pp, duong), json!({})).await;
        assert_eq!(ma, StatusCode::UNAUTHORIZED, "{pp} {duong}");
        let (ma, _, _) = goi_json(
            &app,
            yeu_cau(pp, duong).header(header::AUTHORIZATION, format!("Bearer {khoa_khach}")),
            json!({}),
        )
        .await;
        assert_eq!(ma, StatusCode::FORBIDDEN, "khách {pp} {duong}");
    }

    let admin_hdr = format!("Bearer {KHOA_QT_GIA}");

    // GET /api/kenh-vao/lenh trả 3 lệnh tích hợp: bo-qua, may-la, quen
    let (ma, _, j_lenh) = goi_trong(
        &app,
        yeu_cau("GET", "/api/kenh-vao/lenh").header(header::AUTHORIZATION, &admin_hdr),
    )
    .await;
    assert_eq!(ma, StatusCode::OK);
    let ten_lenh: Vec<&str> = j_lenh
        .as_array()
        .unwrap()
        .iter()
        .map(|l| l["ten"].as_str().unwrap())
        .collect();
    assert_eq!(ten_lenh, vec!["bo-qua", "may-la", "quen"]);

    // PUT /api/kenh-vao/nguoi kiểm khuôn regex (400) và module không tồn tại (404)
    for than_sai in [
        json!({ "module": "BAD!", "nguoi_id": "nguoi_1", "vai": "quan_tri" }),
        json!({ "module": "mod-gui", "nguoi_id": "sai ky tu!", "vai": "quan_tri" }),
        json!({ "module": "mod-gui", "nguoi_id": "nguoi_1", "vai": "SAI-VAI" }),
    ] {
        let (ma, _, _) = goi_json(
            &app,
            yeu_cau("PUT", "/api/kenh-vao/nguoi").header(header::AUTHORIZATION, &admin_hdr),
            than_sai,
        )
        .await;
        assert_eq!(ma, StatusCode::BAD_REQUEST);
    }

    let (ma, _, j_mod_la) = goi_json(
        &app,
        yeu_cau("PUT", "/api/kenh-vao/nguoi").header(header::AUTHORIZATION, &admin_hdr),
        json!({ "module": "mod-khong-co", "nguoi_id": "nguoi_1", "vai": "quan_tri" }),
    )
    .await;
    assert_eq!(ma, StatusCode::NOT_FOUND);
    assert_eq!(j_mod_la["error"]["code"], "module_khong_co");

    // 200 thêm và cập nhật (upsert) người dùng
    let (ma, _, j_them) = goi_json(
        &app,
        yeu_cau("PUT", "/api/kenh-vao/nguoi").header(header::AUTHORIZATION, &admin_hdr),
        json!({ "module": "mod-gui", "nguoi_id": "nguoi_1", "vai": "nguoi_dung", "ten": "Chu nha" }),
    )
    .await;
    assert_eq!(ma, StatusCode::OK);
    assert_eq!(j_them["module"], "mod-gui");
    assert_eq!(j_them["nguoi_id"], "nguoi_1");
    assert_eq!(j_them["vai"], "nguoi_dung");

    // Vai đúng khuôn nhưng không được hỗ trợ không được ghi đè vai cũ.
    let (ma, _, j_sai_vai) = goi_json(
        &app,
        yeu_cau("PUT", "/api/kenh-vao/nguoi").header(header::AUTHORIZATION, &admin_hdr),
        json!({ "module": "mod-gui", "nguoi_id": "nguoi_1", "vai": "nguoi_dun" }),
    )
    .await;
    assert_eq!(ma, StatusCode::BAD_REQUEST);
    assert_eq!(j_sai_vai["error"]["code"], "invalid_request");
    let (ma, _, j_giu_vai) = goi_trong(
        &app,
        yeu_cau("GET", "/api/kenh-vao/nguoi").header(header::AUTHORIZATION, &admin_hdr),
    )
    .await;
    assert_eq!(ma, StatusCode::OK);
    assert_eq!(j_giu_vai, json!([j_them]));

    let (ma, _, _) = goi_json(
        &app,
        yeu_cau("PUT", "/api/kenh-vao/nguoi").header(header::AUTHORIZATION, &admin_hdr),
        json!({ "module": "mod-gui", "nguoi_id": "nguoi_1", "vai": "quan_tri", "ten": "Admin" }),
    )
    .await;
    assert_eq!(ma, StatusCode::OK);

    let (ma, _, j_ds) = goi_trong(
        &app,
        yeu_cau("GET", "/api/kenh-vao/nguoi").header(header::AUTHORIZATION, &admin_hdr),
    )
    .await;
    assert_eq!(ma, StatusCode::OK);
    let ds = j_ds.as_array().unwrap();
    assert_eq!(ds.len(), 1);
    assert_eq!(ds[0]["vai"], "quan_tri");
    assert_eq!(ds[0]["ten"], "Admin");

    // DELETE kiểm tra invalid_id (400), xoá thành công (200), xoá lại (404)
    for duong_xau in [
        "/api/kenh-vao/nguoi/mod-gui/a..b",
        "/api/kenh-vao/nguoi/mod-gui/a%2Fb",
        "/api/kenh-vao/nguoi/mod-gui/bad!id",
        "/api/kenh-vao/nguoi/BAD!/nguoi_1",
    ] {
        let (ma, _, j_bad) = goi_trong(
            &app,
            yeu_cau("DELETE", duong_xau).header(header::AUTHORIZATION, &admin_hdr),
        )
        .await;
        assert_eq!(ma, StatusCode::BAD_REQUEST, "{duong_xau}");
        assert_eq!(j_bad["error"]["code"], "invalid_id", "{duong_xau}");
    }

    let (ma, _, j_xoa) = goi_trong(
        &app,
        yeu_cau("DELETE", "/api/kenh-vao/nguoi/mod-gui/nguoi_1")
            .header(header::AUTHORIZATION, &admin_hdr),
    )
    .await;
    assert_eq!(ma, StatusCode::OK);
    assert_eq!(j_xoa, json!({ "ok": true }));

    let (ma, _, j_xoa_lai) = goi_trong(
        &app,
        yeu_cau("DELETE", "/api/kenh-vao/nguoi/mod-gui/nguoi_1")
            .header(header::AUTHORIZATION, &admin_hdr),
    )
    .await;
    assert_eq!(ma, StatusCode::NOT_FOUND);
    assert_eq!(j_xoa_lai["error"]["code"], "nguoi_khong_co");

    // GET /api/kenh-vao/la và /api/kenh-vao/trang-thai
    let (ma, _, j_la) = goi_trong(
        &app,
        yeu_cau("GET", "/api/kenh-vao/la").header(header::AUTHORIZATION, &admin_hdr),
    )
    .await;
    assert_eq!(ma, StatusCode::OK);
    assert_eq!(j_la, json!([]));

    let (ma, _, j_tt) = goi_trong(
        &app,
        yeu_cau("GET", "/api/kenh-vao/trang-thai").header(header::AUTHORIZATION, &admin_hdr),
    )
    .await;
    assert_eq!(ma, StatusCode::OK);
    assert_eq!(j_tt["loi_kho"], false);

    // Kho hỏng -> 200 loi_kho: true trên trang-thai, 503 kho_loi trên nguoi
    fs::write(tam.0.join("kenh_vao.json"), "{json-hong").unwrap();
    let (ma, _, j_tt_loi) = goi_trong(
        &app,
        yeu_cau("GET", "/api/kenh-vao/trang-thai").header(header::AUTHORIZATION, &admin_hdr),
    )
    .await;
    assert_eq!(ma, StatusCode::OK);
    assert_eq!(j_tt_loi["loi_kho"], true);

    let (ma, _, j_nguoi_loi) = goi_trong(
        &app,
        yeu_cau("GET", "/api/kenh-vao/nguoi").header(header::AUTHORIZATION, &admin_hdr),
    )
    .await;
    assert_eq!(ma, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(j_nguoi_loi["error"]["code"], "kho_loi");
}

#[tokio::test]
async fn quyen_theo_tab_goi_han_va_giu_truong_cu() {
    let tam = ThuMucTam::tao();
    let khoa_khach = khoa_khach_mau('g');
    ghi_khoa_khach(&tam.0, &[("kk_kv", &khoa_khach, &["*"])]);
    ghi_manifest_mod_gui(&tam.0);
    // Sổ cũ: bản ghi không có quyen, kèm trường lạ phải giữ nguyên từng trường.
    let so_cu = json!({ "nguoi": [
        { "module": "mod-gui", "nguoi_id": "nguoi_cu", "vai": "chi_xem", "ten": "Người Cũ", "truong_la": { "a": 1 } },
        { "module": "mod-gui", "nguoi_id": "nguoi_1", "vai": "nguoi_dung", "ten": "Người Một" },
    ] });
    fs::write(tam.0.join("kenh_vao.json"), so_cu.to_string()).unwrap();
    let state = tao_state(&tam.0, &[("WEB2API_ADMIN_KEY", KHOA_QT_GIA)]);
    let (prov, _da_gui) = MockKenhRa::moi("mod-gui", hai_kenh_mau());
    state.quan_tri.gui_ra.dang_ky(prov);
    let app = tao_router(state);
    let admin = format!("Bearer {KHOA_QT_GIA}");
    let khach = format!("Bearer {khoa_khach}");
    let doc_so = || fs::read(tam.0.join("kenh_vao.json")).unwrap();

    // a. Không khoá 401; khoá khách 403; sổ không đổi byte nào.
    let truoc = doc_so();
    for (pp, duong) in [("PUT", "/api/kenh-vao/nguoi"), ("GET", "/api/quyen/bang")] {
        let (ma, _, _) = goi_json(&app, yeu_cau(pp, duong), json!({})).await;
        assert_eq!(ma, StatusCode::UNAUTHORIZED, "{pp} {duong}");
        let (ma, _, _) = goi_json(&app, yeu_cau(pp, duong).header(header::AUTHORIZATION, &khach), json!({})).await;
        assert_eq!(ma, StatusCode::FORBIDDEN, "khách {pp} {duong}");
    }
    assert_eq!(doc_so(), truoc);

    // Bảng tab/gói cho web.
    let (ma, _, bang) = goi_trong(&app, yeu_cau("GET", "/api/quyen/bang").header(header::AUTHORIZATION, &admin)).await;
    assert_eq!(ma, StatusCode::OK, "{bang}");
    let ma_tab: Vec<&str> = bang["tab"].as_array().unwrap().iter().map(|t| t["ma"].as_str().unwrap()).collect();
    assert!(ma_tab.contains(&"tro_ly.tro_chuyen") && ma_tab.contains(&"doi_song.hoc_tap"), "{ma_tab:?}");
    assert!(!ma_tab.iter().any(|m| m.starts_with("he_thong")), "{ma_tab:?}");
    assert_eq!(bang["goi"][0]["ma"], "khach");
    assert_eq!(bang["goi"][0]["quyen"]["doi_song.tin_tuc"], "xem");

    // b. Mã lạ, mã chỉ quản trị, mức lạ, hạn sai, gói khác quyền, quản trị kèm quyền: 400, sổ không đổi.
    for than_sai in [
        json!({ "module": "mod-gui", "nguoi_id": "nguoi_1", "vai": "nguoi_dung", "quyen": { "tab.la": "lam" } }),
        json!({ "module": "mod-gui", "nguoi_id": "nguoi_1", "vai": "nguoi_dung", "quyen": { "he_thong.bao_mat": "lam" } }),
        json!({ "module": "mod-gui", "nguoi_id": "nguoi_1", "vai": "nguoi_dung", "quyen": { "tro_ly.anh": "sua" } }),
        json!({ "module": "mod-gui", "nguoi_id": "nguoi_1", "vai": "nguoi_dung", "het_han_giay": -5 }),
        json!({ "module": "mod-gui", "nguoi_id": "nguoi_1", "vai": "nguoi_dung", "het_han_giay": 31_536_001 }),
        json!({ "module": "mod-gui", "nguoi_id": "nguoi_1", "vai": "nguoi_dung", "goi": "khach", "quyen": { "tro_ly.anh": "lam" } }),
        json!({ "module": "mod-gui", "nguoi_id": "nguoi_1", "vai": "quan_tri", "quyen": { "tro_ly.anh": "lam" } }),
        json!({ "module": "mod-gui", "nguoi_id": "nguoi_1", "vai": "quan_tri", "het_han_giay": 3600 }),
    ] {
        let (ma, _, j) = goi_json(&app, yeu_cau("PUT", "/api/kenh-vao/nguoi").header(header::AUTHORIZATION, &admin), than_sai).await;
        assert_eq!(ma, StatusCode::BAD_REQUEST, "{j}");
        assert_eq!(doc_so(), truoc);
    }

    // Gửi gói thì máy tự điền quyền; kèm hạn.
    let (ma, _, j) = goi_json(
        &app,
        yeu_cau("PUT", "/api/kenh-vao/nguoi").header(header::AUTHORIZATION, &admin),
        json!({ "module": "mod-gui", "nguoi_id": "nguoi_1", "goi": "khach", "het_han_giay": 3600 }),
    )
    .await;
    assert_eq!(ma, StatusCode::OK, "{j}");
    assert_eq!(j["vai"], "nguoi_dung");
    assert_eq!(j["goi"], "khach");
    assert_eq!(j["quyen"]["tro_ly.tai_lieu"], "lam");
    assert!(j["het_han"].as_i64().unwrap() > 0);
    let het_han = j["het_han"].clone();
    let quyen = j["quyen"].clone();

    // c. Đổi tên: quyền, gói, hạn, vai còn nguyên. g. Bản ghi cũ còn lại giữ nguyên kể cả trường lạ.
    let (ma, _, j) = goi_json(
        &app,
        yeu_cau("PUT", "/api/kenh-vao/nguoi").header(header::AUTHORIZATION, &admin),
        json!({ "module": "mod-gui", "nguoi_id": "nguoi_1", "ten": "Tên Mới" }),
    )
    .await;
    assert_eq!(ma, StatusCode::OK, "{j}");
    assert_eq!(j["ten"], "Tên Mới");
    assert_eq!(j["vai"], "nguoi_dung");
    assert_eq!(j["goi"], "khach");
    assert_eq!(j["quyen"], quyen);
    assert_eq!(j["het_han"], het_han);

    let (ma, _, ds) = goi_trong(&app, yeu_cau("GET", "/api/kenh-vao/nguoi").header(header::AUTHORIZATION, &admin)).await;
    assert_eq!(ma, StatusCode::OK);
    assert_eq!(ds[0], so_cu["nguoi"][0]);

    // Vai chặn đặt được; bỏ hạn bằng null.
    let (ma, _, j) = goi_json(
        &app,
        yeu_cau("PUT", "/api/kenh-vao/nguoi").header(header::AUTHORIZATION, &admin),
        json!({ "module": "mod-gui", "nguoi_id": "nguoi_1", "vai": "chan", "het_han_giay": null }),
    )
    .await;
    assert_eq!(ma, StatusCode::OK, "{j}");
    assert_eq!(j["vai"], "chan");
    assert!(j.get("het_han").is_none());

    let sua = |than: Value| {
        let (app, admin) = (app.clone(), admin.clone());
        async move {
            let mut m = json!({ "module": "mod-gui", "nguoi_id": "nguoi_2" });
            m.as_object_mut().unwrap().extend(than.as_object().unwrap().clone());
            let (ma, _, j) = goi_json(&app, yeu_cau("PUT", "/api/kenh-vao/nguoi").header(header::AUTHORIZATION, &admin), m).await;
            (ma, j)
        }
    };
    // Chặn người đang có quyền và hạn: gỡ cả quyền lẫn hạn, không thì hết hạn là tự hết chặn.
    sua(json!({ "vai": "nguoi_dung", "goi": "nguoi_nha", "het_han_giay": 60 })).await;
    let (ma, j) = sua(json!({ "vai": "chan" })).await;
    assert_eq!(ma, StatusCode::OK, "{j}");
    assert_eq!(j, json!({ "module": "mod-gui", "nguoi_id": "nguoi_2", "vai": "chan", "ten": "" }));
    assert_eq!(sua(json!({ "goi": "khach" })).await.0, StatusCode::BAD_REQUEST);
    // «Tự chọn» mà chưa tích gì là không có quyền, không phải chạy như vai cũ.
    let (_, j) = sua(json!({ "vai": "nguoi_dung", "goi": "tu_chon", "quyen": null })).await;
    assert_eq!(j["quyen"], json!({}));

    // Hết hạn mà việc nền chưa dọn: cấp lại thì không dính hạn cũ; chỉ đổi tên thì vẫn hết quyền.
    let mut so: Value = serde_json::from_slice(&doc_so()).unwrap();
    for x in so["nguoi"].as_array_mut().unwrap() {
        x["vai"] = json!("nguoi_dung");
        x["het_han"] = json!(1);
    }
    fs::write(tam.0.join("kenh_vao.json"), so.to_string()).unwrap();
    let (_, j) = sua(json!({ "vai": "nguoi_dung" })).await;
    assert_eq!((&j["vai"], j.get("het_han"), j.get("quyen")), (&json!("nguoi_dung"), None, None));
    fs::write(tam.0.join("kenh_vao.json"), so.to_string()).unwrap();
    assert_eq!(sua(json!({ "ten": "Tên Khác" })).await.1["vai"], "la");
    // Đã gỡ rồi thì gia hạn phải báo lỗi; vừa hết mà chưa dọn thì gia hạn giữ nguyên quyền cũ.
    assert_eq!(sua(json!({ "het_han_giay": 600 })).await.0, StatusCode::BAD_REQUEST);
    sua(json!({ "vai": "nguoi_dung", "goi": "khach", "het_han_giay": 600 })).await;
    let mut so: Value = serde_json::from_slice(&doc_so()).unwrap();
    for x in so["nguoi"].as_array_mut().unwrap() {
        x["het_han"] = json!(1);
    }
    fs::write(tam.0.join("kenh_vao.json"), so.to_string()).unwrap();
    let (ma, j) = sua(json!({ "het_han_giay": 600 })).await;
    assert_eq!((ma, &j["vai"], &j["goi"]), (StatusCode::OK, &json!("nguoi_dung"), &json!("khach")), "{j}");
    assert!(j["het_han"].as_i64().unwrap() > 1, "{j}");
}

/// Tài khoản web thường (không phải khoá khách) cũng không xem, không sửa được sổ quyền, kể cả tự cấp cho mình.
#[tokio::test]
async fn tai_khoan_thuong_khong_dung_duoc_so_quyen() {
    let tam = chung_module::Tam::tao(&[]);
    let app = tao_router(tam.trang_thai());
    let qt = format!("Bearer {}", chung_module::KHOA_QT);
    let (ma, _, tao) = goi_json(
        &app,
        yeu_cau("POST", "/api/nguoi-dung").header(header::AUTHORIZATION, &qt),
        json!({"ten_dang_nhap": "khach-gia", "vai": "user"}),
    ).await;
    assert!(ma.is_success());
    let id = tao["nguoi_dung"]["id"].as_str().expect("mã người dùng");
    let (_, _, dat) = goi_json(
        &app,
        yeu_cau("POST", &format!("/api/nguoi-dung/{id}/dat-lai-mat-khau")).header(header::AUTHORIZATION, &qt),
        json!({}),
    ).await;
    let (ma, dau, j) = goi_json(
        &app,
        yeu_cau("POST", "/api/dang-nhap"),
        json!({"ten_dang_nhap": "khach-gia", "mat_khau": dat["mat_khau_moi"]}),
    ).await;
    assert_eq!(ma, StatusCode::OK);
    let cookie = dau.get_all(header::SET_COOKIE).iter()
        .map(|v| v.to_str().unwrap().split(';').next().unwrap())
        .collect::<Vec<_>>().join("; ");
    let csrf = j["csrf"].as_str().expect("csrf").to_string();
    for (pp, duong) in [("GET", "/api/quyen/bang"), ("GET", "/api/kenh-vao/nguoi"), ("PUT", "/api/kenh-vao/nguoi")] {
        let (ma, _, j) = goi_json(
            &app,
            yeu_cau(pp, duong).header(header::COOKIE, &cookie).header("x-csrf-token", &csrf),
            json!({"module": "mod-gui", "nguoi_id": id, "vai": "quan_tri"}),
        ).await;
        assert_eq!(ma, StatusCode::FORBIDDEN, "{pp} {duong}: {j}");
    }
}

#[tokio::test]
async fn webhook_chuyen_het_tin_vao_va_chong_phat_lai_dong_thoi() {
    // g096 A1/B3: 25 tin_vao phải chuyển hết, không mất 5 tin sau trần đợt 20.
    // g096 B2: hai webhook trùng id_su_kien tới đồng thời chỉ xử lý một lần.
    let tam = ThuMucTam::tao();
    let state = tao_state(&tam.0, &[("WEB2API_ADMIN_KEY", KHOA_QT_GIA)]);
    let cfg = CauHinhWebhook {
        bi_mat: Some("webhook_secret".to_string()),
        chu_ky: None,
        thuat_toan: "hmac-sha256".to_string(),
        tran_byte: Some(65_536),
    };
    let tin_vao: Vec<Value> = (1..=25)
        .map(|i| {
            json!({
                "id_tin": format!("tin-{i}"),
                "nguoi_gui": format!("nguoi_{i}"),
                "noi_gui": "kenh-1",
                "van_ban": "xin chao",
            })
        })
        .collect();
    let (prov, da_goi) = MockWebhook::moi("mod-wh", cfg, tin_vao);
    state.quan_tri.webhook.dang_ky(prov);
    ghi_bi_mat_webhook(&tam.0, "mod-wh", BI_MAT_WEBHOOK);
    let app = tao_router(state);

    let duong = format!("/api/webhook/mod-wh/{BI_MAT_WEBHOOK}");
    let (ma, _, _) = goi_json(&app, yeu_cau("POST", &duong), json!({ "event_id": "evt-25" })).await;
    assert_eq!(ma, StatusCode::OK);
    let (ma, _, j_la) = goi_trong(
        &app,
        yeu_cau("GET", "/api/kenh-vao/la")
            .header(header::AUTHORIZATION, format!("Bearer {KHOA_QT_GIA}")),
    )
    .await;
    assert_eq!(ma, StatusCode::OK);
    assert_eq!(j_la.as_array().unwrap().len(), 25_usize);

    // Hai yêu cầu trùng mã sự kiện chạy song song: provider chỉ được gọi thêm một lần.
    let truoc = da_goi.lock().unwrap().len();
    let than = json!({ "event_id": "evt-trung" });
    let (r1, r2) = tokio::join!(
        goi_json(&app, yeu_cau("POST", &duong), than.clone()),
        goi_json(&app, yeu_cau("POST", &duong), than),
    );
    assert_eq!(r1.0, StatusCode::OK);
    assert_eq!(r2.0, StatusCode::OK);
    assert_eq!(da_goi.lock().unwrap().len(), truoc + 1_usize);
}

#[tokio::test]
async fn tim_kiem_noi_ro_chua_tim_o_nguon_nao() {
    // g096 A2: chỉ có chuoi, không nguồn nào: rỗng kèm lời báo chưa tìm.
    // g096 B1: muc khách tự gửi được lọc, cắt, đếm nhưng ghi rõ không phải kết quả tìm.
    // g096 A7: cấu hình chi_muc không được trả thay kết quả đã đếm.
    let tam = ThuMucTam::tao();
    let state = tao_state(&tam.0, &[("WEB2API_ADMIN_KEY", KHOA_QT_GIA)]);
    let app = tao_router(state);
    let admin_hdr = format!("Bearer {KHOA_QT_GIA}");

    let (ma, _, j) = goi_json(
        &app,
        yeu_cau("POST", "/api/tim-kiem").header(header::AUTHORIZATION, &admin_hdr),
        json!({ "chuoi": "huong dan camera" }),
    )
    .await;
    assert_eq!(ma, StatusCode::OK);
    assert_eq!((&j["muc"], &j["da_tim"]), (&json!([]), &json!(false)));
    assert!(j["canh_bao"].as_str().is_some_and(|c| c.contains("chưa tìm gì")), "{j}");

    let (ma, _, j) = goi_json(
        &app,
        yeu_cau("POST", "/api/tim-kiem").header(header::AUTHORIZATION, &admin_hdr),
        json!({
            "chuoi": "an",
            "muc": [{ "tieu_de": "An" }],
            "chi_muc": { "truong": "tieu_de" },
            "pheu": [{ "ten": "cat", "kha_nang": "cat", "tham_so": { "so_luong": 10 } }],
        }),
    )
    .await;
    assert_eq!(ma, StatusCode::OK);
    assert_eq!(j["muc"], json!([{ "tieu_de": "An", "nguon": "khong_ro", "nguon_ngoai": true }]));
    assert_eq!(j["da_tim"], json!(false));
    assert!(j["canh_bao"].as_str().is_some_and(|c| c.contains("dữ liệu gửi kèm")), "{j}");
    assert_eq!(j["chi_muc"], json!({ "A": 1 }));
}
