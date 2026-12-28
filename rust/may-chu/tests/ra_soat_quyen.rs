//! Tự rà quyền trên MỌI đường của máy chủ. Danh sách đường đọc thẳng từ mã nguồn, nên thêm đường mới mà quên kiểm
//! quyền thì bài này đỏ, không cần ai nhớ bổ sung.

mod chung_module;

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use regex::Regex;
use serde_json::json;

use chung_module::{Tam, goi, khoa_khach};
use may_chu::kho_web::bam_sha256;

/// Đường cố ý mở, kèm lý do.
const MO: &[(&str, &str)] = &[
    ("/api/thiet-lap", "tạo quản trị viên đầu tiên: đòi mã thiết lập hoặc khoá quản trị, đã có quản trị viên thì 409"),
    ("/novnc/dang-nhap", "đổi vé dùng một lần lấy phiên xem trình duyệt; không có vé thì 400"),
];
/// Khoá khách được cấp MỌI phạm vi gọi được các đường này; mỗi đường tự kiểm phạm vi, nên khoá chỉ có quyền chat phải bị chặn.
const KHACH_DU_PHAM_VI: &[&str] = &["/api/cong-cu", "/api/thiet-bi", "/api/tim-kiem", "/api/tim-kiem/muc-luc"];

fn gom(thu_muc: &Path, ra: &mut String) {
    for t in std::fs::read_dir(thu_muc).expect("đọc mã nguồn").flatten() {
        let p = t.path();
        if p.is_dir() {
            gom(&p, ra);
        } else if p.extension().is_some_and(|x| x == "rs") {
            let ma = std::fs::read_to_string(&p).expect("đọc tệp");
            ra.push_str(ma.split("#[cfg(test)]\nmod ").next().unwrap_or_default());
        }
    }
}

fn moi_duong() -> BTreeSet<String> {
    let mut ma = String::new();
    gom(&Path::new(env!("CARGO_MANIFEST_DIR")).join("src"), &mut ma);
    let chuoi = Regex::new(r#""(/(?:api|v1|m|novnc|files)(?:/[A-Za-z0-9_\-{}*/.]*)?)""#).expect("mẫu");
    let bien = Regex::new(r"\{\*?[a-z_]*\}").expect("mẫu");
    chuoi.captures_iter(&ma).map(|c| bien.replace_all(&c[1], "x").trim_end_matches('/').to_string()).collect()
}

#[tokio::test]
async fn khong_khoa_khong_vao_duoc_dau_khoa_khach_khong_cham_quan_tri() {
    let tam = Tam::tao(&["grok-api"]);
    let khach = khoa_khach(&tam);
    // Khoá thứ hai chỉ được chat.
    let chi_chat = format!("w2a_{}", "c".repeat(43));
    let khoa = |id: &str, k: &str, pv: &str| json!({"id": id, "nhan": "khách", "bat": true, "pham_vi": [pv], "bam": bam_sha256(k.as_bytes()), "so_luot": 0});
    tam.ghi("khoa_khach.json", &json!({"khoa": [khoa("kh_1", &khach, "*"), khoa("kh_2", &chi_chat, "chat")]}));
    let duong = moi_duong();
    assert!(duong.len() > 150, "đọc mã nguồn thiếu: {} đường", duong.len());
    let (mut mo, mut leo) = (BTreeMap::new(), BTreeMap::new());
    for d in &duong {
        // Mỗi đường một máy chủ mới, kẻo bộ chống dò khoá (429) trả lời thay cho phép kiểm quyền.
        let st = tam.trang_thai();
        for pt in ["GET", "POST", "PUT", "PATCH", "DELETE"] {
            let (ma, _) = goi(&st, pt, d, None, json!({})).await;
            let tuong_thich = matches!((pt, d.as_str()),
                ("GET", "/api/tags" | "/api/version") | ("POST", "/api/show" | "/api/chat"));
            if tuong_thich {
                assert_eq!(ma, 401, "{pt} {d} phải xác thực như /v1");
            }
            if pt == "POST" && d == "/v1/audio/music" {
                assert_eq!(ma, 401, "{pt} {d} phải xác thực");
            }
            // 404 và 405 là không có đường hay phương thức đó; 501 là chưa chuyển sang Rust.
            if !matches!(ma, 401 | 404 | 405 | 501) && !MO.iter().any(|m| m.0 == d) {
                mo.insert(format!("{pt} {d}"), ma);
            }
            for (ten, k) in [("đủ phạm vi", &khach), ("chỉ chat", &chi_chat)] {
                let (ma, _) = goi(&st, pt, d, Some(k), json!({})).await;
                if tuong_thich {
                    assert_eq!(ma, if pt == "GET" { 200 } else { 400 }, "{pt} {d} ({ten})");
                }
                if pt == "POST" && d == "/v1/audio/music" && k == &chi_chat {
                    assert_eq!(ma, 403, "{pt} {d} ({ten})");
                }
                let cho_phep = tuong_thich || MO.iter().any(|m| m.0 == d) || (k == &khach && KHACH_DU_PHAM_VI.contains(&d.as_str()));
                if !d.starts_with("/v1") && !matches!(ma, 401 | 403 | 404 | 405 | 501) && !cho_phep {
                    leo.insert(format!("{pt} {d} ({ten})"), ma);
                }
            }
        }
    }
    // Đường này cần biết nguồn mới xét được phạm vi nên thân rỗng bị báo 400 trước; nêu nguồn thì phải là 403.
    assert_eq!(leo.remove("POST /api/tim-kiem/muc-luc (chỉ chat)"), Some(400));
    assert_eq!(goi(&tam.trang_thai(), "POST", "/api/tim-kiem/muc-luc", Some(&chi_chat), json!({"nguon": "x", "tai_lieu": "y"})).await.0, 403);
    assert!(mo.is_empty() && leo.is_empty(), "không khoá mà vào được: {mo:#?}\nkhoá khách mà vượt quyền: {leo:#?}");
}
