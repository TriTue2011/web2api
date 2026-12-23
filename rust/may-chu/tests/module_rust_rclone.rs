#![forbid(unsafe_code)]
//! rclone chạy bằng Rust với dịch vụ phụ GIẢ trên 127.0.0.1.

mod chung_module;

use std::sync::{Arc, Mutex};

use axum::Router;
use axum::body::Bytes;
use axum::extract::State;
use axum::http::{HeaderMap, Method, StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use chung_module::{Tam, goi, khoa_khach, qt};
use serde_json::{Value, json};

const CAI: &str = "/api/modules/rclone/cai";
const KHOA: &str = "khoa-dich-vu-gia-0123456789";

type SoGoi = Arc<Mutex<Vec<(String, Vec<u8>)>>>;

async fn tra_loi(State(so): State<SoGoi>, pt: Method, u: Uri, h: HeaderMap, than: Bytes) -> Response {
    if h.get("authorization").is_none_or(|v| *v != format!("Bearer {KHOA}")) {
        return (StatusCode::UNAUTHORIZED, json!({"loi": "khong_xac_thuc"}).to_string()).into_response();
    }
    so.lock().expect("khoá").push((format!("{pt} {u}"), than.to_vec()));
    let v: Value = serde_json::from_slice(&than).unwrap_or(Value::Null);
    let ra = match (u.path(), v["lenh"].as_str().unwrap_or("")) {
        ("/tep-xuong/00ab", _) => return "nội dung".into_response(),
        ("/tep-len", _) => json!({"ok": true, "id_tep": "00cd"}),
        (_, "trang_thai") => json!({"ok": true, "remotes": [{"name": "nha", "type": "drive"}]}),
        (_, "tai_ve") if v["tham_so"]["duong_dan"] == "nha:la" => json!({"ok": true, "id_tep": "../../bi_mat", "ten": "x"}),
        (_, "tai_ve") => json!({"ok": true, "id_tep": "00ab", "ten": "a.txt"}),
        (_, "xoa") => json!({"ok": false, "error": "không có tệp"}),
        _ => json!({"ok": true}),
    };
    ra.to_string().into_response()
}

#[tokio::test]
async fn doc_ghi_xoa_dung_quyen_va_khong_ra_ngoai_thu_muc() {
    let nghe = tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("mở cổng");
    let goc = format!("http://{}", nghe.local_addr().expect("cổng"));
    let so = SoGoi::default();
    let app = Router::new().fallback(tra_loi).with_state(so.clone());
    tokio::spawn(async move { axum::serve(nghe, app).await });

    let (tam, ngoai) = (Tam::tao(&["rclone"]), Tam::tao(&[]));
    let khach = khoa_khach(&tam);
    let st = tam.trang_thai();
    let len = ngoai.trang_thai().cau_hinh.data_dir.join("len");
    let len_chu = len.to_string_lossy().into_owned();
    ngoai.ghi("len/a.txt", &json!("tệp thử"));
    ngoai.ghi("rieng.txt", &json!("bí mật"));
    std::os::unix::fs::symlink(len.join("../rieng.txt"), len.join("lien.txt")).expect("liên kết");
    let ch = |sua: Value| {
        let mut c = json!({"dich_vu_url": goc, "khoa_dich_vu": KHOA});
        for (k, v) in sua.as_object().expect("đối tượng") {
            c[k] = v.clone();
        }
        json!({"cau_hinh": c})
    };
    let du_lieu = st.cau_hinh.data_dir.to_string_lossy().into_owned();
    assert_eq!(goi(&st, "POST", CAI, None, ch(json!({}))).await.0, 401);
    assert_eq!(goi(&st, "POST", CAI, Some(&khach), ch(json!({}))).await.0, 403);
    for (sua, mong) in [
        (json!({"khoa_dich_vu": "sai-khoa-0123456789-0123456789"}), "không nhận khoá"),
        (json!({"dich_vu_url": "http://8.8.8.8"}), "bị chặn"),
        (json!({"dich_vu_url": "http://169.254.169.254"}), "bị chặn"),
        (json!({"thu_muc_len": "/"}), "nơi có các khoá"),
        (json!({"thu_muc_len": format!("{du_lieu}/bi_mat")}), "nơi có các khoá"),
        (json!({"thu_muc_len": "len"}), "đường dẫn đầy đủ"),
        (json!({"thu_muc_len": format!("{len_chu}/a.txt")}), "đường dẫn đầy đủ"),
    ] {
        let (ma, v) = qt(&st, "POST", CAI, ch(sua)).await;
        assert!(ma == 400 && v["loi"].as_str().is_some_and(|l| l.contains(mong)), "{mong}: {ma} {v}");
    }

    // Chưa bật ghi: chỉ có thiết bị đọc.
    assert_eq!(qt(&st, "POST", CAI, ch(json!({}))).await.0, 200);
    let (_, v) = qt(&st, "GET", "/api/thiet-bi?module=rclone", Value::Null).await;
    assert_eq!(v["thuc_the"].as_array().map(Vec::len), Some(1), "{v}");
    assert_eq!(v["thuc_the"][0]["trang_thai"]["gia_tri"], 1, "{v}");

    let (ma, v) = qt(&st, "POST", CAI, ch(json!({"ghi_bat": "1", "thu_muc_len": len_chu}))).await;
    assert_eq!(ma, 200, "{v}");
    for id in ["doc", "ghi", "xoa", "cau_hinh"] {
        let (ma, v) = qt(&st, "POST", &format!("/api/thiet-bi/rclone.{id}/xac-nhan"), json!({"rui_ro": "doc"})).await;
        assert_eq!(ma, 200, "{v}");
    }
    let lam = async |id: &str, hd: &str, ts: Value, xn: bool| {
        so.lock().expect("khoá").clear();
        qt(&st, "POST", &format!("/api/thiet-bi/rclone.{id}/hanh-dong"), json!({"hanh_dong": hd, "tham_so": ts, "xac_nhan": xn})).await
    };
    let (ma, v) = lam("doc", "tai_ve", json!({"duong_dan": "nha:a.txt"}), false).await;
    assert_eq!((ma, &v["du_lieu_b64"]), (200, &json!("buG7mWkgZHVuZw==")), "{v}");
    assert_eq!(lam("doc", "tai_ve", json!({"duong_dan": "nha:la"}), false).await.0, 502, "mã tệp lạ không được ghép vào đường dẫn");
    assert_eq!(so.lock().expect("khoá").len(), 1);

    assert_eq!(lam("ghi", "gui_len", json!({"duong_dan_tep": "a.txt", "thu_muc": "nha:b"}), false).await.0, 200);
    let goi_ra: Vec<(String, String)> =
        so.lock().expect("khoá").iter().map(|(d, t)| (d.clone(), String::from_utf8_lossy(t).into_owned())).collect();
    assert_eq!(goi_ra[0], ("POST /tep-len".into(), "\"tệp thử\"".into()));
    let v: Value = serde_json::from_str(&goi_ra[1].1).expect("JSON");
    assert_eq!(v["tham_so"], json!({"id_tep": "00cd", "thu_muc": "nha:b", "ten": "a.txt"}));
    for tep in ["../rieng.txt", "lien.txt", "/etc/passwd", ".", "khong-co"] {
        let (ma, v) = lam("ghi", "gui_len", json!({"duong_dan_tep": tep, "thu_muc": "nha:b"}), false).await;
        assert!(ma == 502 && v.to_string().contains("Không thấy tệp"), "{tep}: {v}");
        assert!(so.lock().expect("khoá").is_empty(), "{tep}");
    }

    // Đã hạ mức thiết bị xuống «đọc» mà xoá và đổi cấu hình vẫn phải đồng ý từng lần.
    assert_eq!(lam("xoa", "xoa", json!({"duong_dan": "nha:a"}), false).await.0, 409);
    let (ma, v) = lam("xoa", "xoa", json!({"duong_dan": "nha:a"}), true).await;
    assert!(ma == 502 && v.to_string().contains("không có tệp"), "{v}");
    let them = json!({"ten": "k2", "loai": "s3", "tham_so": {"secret_access_key": "lo-khoa-gia"}});
    assert_eq!(lam("cau_hinh", "them_remote", them.clone(), false).await.0, 409);
    assert_eq!(lam("cau_hinh", "them_remote", them, true).await.0, 200);
    assert_eq!(lam("cau_hinh", "config_ghi", json!({"noi_dung": "x".repeat(50_000)}), true).await.0, 200);
    let (_, v) = qt(&st, "GET", "/api/nhat-ky?kenh=thiet_bi", Value::Null).await;
    assert!(v.to_string().contains("them_remote") && !v.to_string().contains("lo-khoa-gia"), "{v}");
}

#[tokio::test]
async fn khach_khong_cham_duoc_cau_hinh_kho() {
    let tam = Tam::tao(&["rclone"]);
    let khoa = khoa_khach(&tam);
    let mut kho: Value = serde_json::from_str(&tam.doc("khoa_khach.json")).expect("JSON");
    kho["khoa"][0]["pham_vi"] = json!(["thiet_bi:ghi@rclone"]);
    tam.ghi("khoa_khach.json", &kho);
    let nghe = tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("mở cổng");
    let goc = format!("http://{}", nghe.local_addr().expect("cổng"));
    let so = SoGoi::default();
    let app = Router::new().fallback(tra_loi).with_state(so.clone());
    tokio::spawn(async move { axum::serve(nghe, app).await });
    let st = tam.trang_thai();
    let c = json!({"cau_hinh": {"dich_vu_url": goc, "khoa_dich_vu": KHOA, "ghi_bat": "true"}});
    assert_eq!(qt(&st, "POST", CAI, c).await.0, 200);
    so.lock().expect("khoá").clear();
    for (id, hd, ts, mong) in [
        ("cau_hinh", "config_ghi", json!({"noi_dung": "x"}), 403),
        ("doc", "config_xem", json!({}), 403),
        ("xoa", "xoa_remote", json!({"ten": "nha"}), 403),
        ("xoa", "xoa", json!({"duong_dan": "nha:a"}), 202),
        ("doc", "tai_ve", json!({"duong_dan": "nha:a"}), 202),
    ] {
        let than = json!({"hanh_dong": hd, "tham_so": ts, "xac_nhan": true});
        let duong = format!("/api/thiet-bi/rclone.{id}/hanh-dong");
        assert_eq!(goi(&st, "POST", &duong, Some(&khoa), than).await.0, mong, "{hd}");
    }
    let hanh_dong = so.lock().expect("khoá").iter().filter(|(_, t)| !String::from_utf8_lossy(t).contains("trang_thai")).count();
    assert_eq!(hanh_dong, 0, "khách chưa được duyệt thì không lệnh nào tới dịch vụ phụ");
}
