//! Tạo tệp trình chiếu và PSD qua API thật của lõi, với nhà cung cấp AI giả.

mod chung_module;

use std::io::Cursor;
use std::sync::Arc;
use std::time::Duration;

use axum::body::{Body, to_bytes};
use axum::http::{HeaderMap, Request};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as B64;
use chung_module::{Tam, goi, qt};
use image::{ImageFormat, Rgba, RgbaImage};
use may_chu::kho_web::bam_sha256;
use may_chu::nha_cung_cap::{BoxFutureChat, BoxFutureTho, NhaCungCapChat, PhanHoiChat, PhanHoiTho, ThongTinModel};
use may_chu::yeu_cau_tep::YeuCauTep;
use may_chu::{AppState, tao_router};
use serde_json::{Value, json};
use tower::ServiceExt;

fn png(a: &RgbaImage) -> Vec<u8> {
    let mut c = Cursor::new(Vec::new());
    a.write_to(&mut c, ImageFormat::Png).expect("png");
    c.into_inner()
}

fn tra_anh(a: &RgbaImage) -> PhanHoiTho {
    PhanHoiTho { ma: 200, kieu: "application/json".into(), than: json!({"data": [{"b64_json": B64.encode(png(a))}]}).to_string().into_bytes(), retry_after: None }
}

/// Nền xanh; `hop` thì có thêm ô đỏ ở (20..60, 10..40).
fn canh(hop: bool) -> RgbaImage {
    RgbaImage::from_fn(120, 80, |x, y| if hop && (20..60).contains(&x) && (10..40).contains(&y) { Rgba([200, 20, 20, 255]) } else { Rgba([20, 60, 200, 255]) })
}

/// AI giả: soạn dàn ý, chỉ ra ô đỏ, vẽ cảnh có ô đỏ và xoá ô đỏ khi được nhờ sửa.
struct AiGia {
    cham: Duration,
}

impl NhaCungCapChat for AiGia {
    fn id(&self) -> &str {
        "gia"
    }
    fn ten(&self) -> &str {
        "Giả"
    }
    fn tien_to(&self) -> &str {
        "gia"
    }
    fn cung_cap(&self) -> Vec<String> {
        ["chat", "anh", "anh_sua"].map(str::to_string).to_vec()
    }
    fn danh_sach_models(&self) -> Vec<ThongTinModel> {
        [("gia/chu", "chat"), ("gia/ve", "anh")].map(|(id, k)| ThongTinModel { id: id.into(), nhan: None, kha_nang: vec![k.into()], muc: vec![] }).to_vec()
    }
    fn chat<'a>(&'a self, than: &'a Value, _: bool) -> BoxFutureChat<'a> {
        Box::pin(async move {
            tokio::time::sleep(self.cham).await;
            let c = if than["messages"][0]["content"].as_str().is_some_and(|c| c.contains("slide decks")) {
                "Đây:\n```json\n{\"title\": \"An toàn điện & <gas>\", \"subtitle\": \"Tổ dân phố\", \"cover\": \"a house\", \"slides\": [{\"title\": \"Kiểm tra\", \"bullets\": [\"Xem ổ cắm\", \"Khoá van\"], \"image\": \"a socket\"}, {\"title\": \"Ảnh nhà\", \"bullets\": [\"Bếp\"], \"photo\": 1}]}\n```"
            } else {
                "{\"elements\": [{\"name\": \"Ô đỏ\", \"box_2d\": [125, 166, 500, 500]}]}"
            };
            Ok(PhanHoiChat::Json(json!({"choices": [{"message": {"role": "assistant", "content": c}, "finish_reason": "stop"}]}).to_string().into_bytes()))
        })
    }
    fn goi_kha_nang<'a>(&'a self, _: &'a str, _: &'a Value) -> BoxFutureTho<'a> {
        Box::pin(async { Ok(tra_anh(&canh(true))) })
    }
    fn goi_kha_nang_tep<'a>(&'a self, _: &'a str, yc: &'a YeuCauTep) -> BoxFutureTho<'a> {
        Box::pin(async move {
            assert!(yc.truong_dau("prompt").is_some_and(|p| p.contains("Ô đỏ")));
            Ok(tra_anh(&canh(false)))
        })
    }
}

/// Hai khoá khách: `a` đủ quyền, `b` đủ quyền, `c` chỉ trò chuyện, `d` không có quyền nào ở đây.
fn khoa(tam: &Tam) -> [String; 4] {
    let ds = ["a", "b", "c", "d"].map(|c| format!("w2a_{}", c.repeat(43)));
    let muc: Vec<Value> = ds.iter().zip([json!(["*"]), json!(["*"]), json!(["chat"]), json!(["noi"])]).enumerate()
        .map(|(i, (k, pv))| json!({"id": format!("kh_{i}"), "nhan": "k", "bat": true, "pham_vi": pv, "bam": bam_sha256(k.as_bytes()), "so_luot": 0})).collect();
    tam.ghi("khoa_khach.json", &json!({"khoa": muc}));
    ds
}

fn may(tam: &Tam, cham: u64) -> AppState {
    let st = tam.trang_thai();
    st.nha_cung_cap.dang_ky(Arc::new(AiGia { cham: Duration::from_millis(cham) }));
    st
}

/// Chỉ trả video khi bài kiểm thử cho phép.
struct VideoGia {
    bat_dau: tokio::sync::Notify,
    xong: tokio::sync::Notify,
    hong: bool,
}

impl NhaCungCapChat for VideoGia {
    fn id(&self) -> &str { "phim" }
    fn ten(&self) -> &str { "Phim giả" }
    fn tien_to(&self) -> &str { "phim" }
    fn cung_cap(&self) -> Vec<String> { vec!["video".into()] }
    fn danh_sach_models(&self) -> Vec<ThongTinModel> {
        vec![ThongTinModel { id: "phim/ve".into(), nhan: None, kha_nang: vec!["video".into()], muc: vec![] }]
    }
    fn chat<'a>(&'a self, _: &'a Value, _: bool) -> BoxFutureChat<'a> {
        Box::pin(async { panic!("không gọi chat ở nguồn video") })
    }
    fn goi_kha_nang<'a>(&'a self, kha_nang: &'a str, _: &'a Value) -> BoxFutureTho<'a> {
        Box::pin(async move {
            assert_eq!(kha_nang, "video");
            self.bat_dau.notify_one();
            if self.hong {
                return Ok(PhanHoiTho { ma: 500, kieu: "application/json".into(), than: Vec::new(), retry_after: None });
            }
            self.xong.notified().await;
            Ok(PhanHoiTho { ma: 200, kieu: "video/mp4".into(), than: vec![1, 2, 3], retry_after: None })
        })
    }
}

async fn cho_xong(st: &AppState, khoa: &str, id: &str) -> Value {
    for _ in 0..200 {
        let (_, v) = goi(st, "GET", &format!("/v1/editable-file-tasks?ids={id}"), Some(khoa), Value::Null).await;
        if v["items"][0]["is_active"] == false {
            return v["items"][0].clone();
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    panic!("quá lâu");
}

async fn tai(st: &AppState, duong: &str) -> (u16, HeaderMap, Vec<u8>) {
    let r = tao_router(st.clone()).oneshot(Request::builder().uri(duong).header("host", "127.0.0.1").body(Body::empty()).expect("yêu cầu")).await.expect("gọi");
    (r.status().as_u16(), r.headers().clone(), to_bytes(r.into_body(), 8 << 20).await.expect("thân").to_vec())
}

/// Chỉ đổi kích thước trong đầu JPEG, không cấp phát ảnh lớn.
fn dau_jpeg(rong: u16, cao: u16) -> Vec<u8> {
    let mut c = Cursor::new(Vec::new());
    image::RgbImage::new(1, 1).write_to(&mut c, ImageFormat::Jpeg).expect("jpeg");
    let mut b = c.into_inner();
    let i = b.windows(2).position(|w| w == [0xff, 0xc0]).expect("khung JPEG");
    b[i + 5..i + 7].copy_from_slice(&cao.to_be_bytes());
    b[i + 7..i + 9].copy_from_slice(&rong.to_be_bytes());
    let kich = image::ImageReader::new(Cursor::new(&b)).with_guessed_format().expect("định dạng").into_dimensions().expect("kích thước");
    assert_eq!(kich, (u32::from(rong), u32::from(cao)));
    b
}

#[tokio::test]
async fn ppt_va_psd_tu_choi_anh_qua_nhieu_diem_truoc_khi_tao_tac_vu() {
    let tam = Tam::tao(&[]);
    let [a, ..] = khoa(&tam);
    let st = may(&tam, 0);
    let nho = B64.encode(png(&canh(true)));
    let to = B64.encode(dau_jpeg(4001, 4000));
    for duong in ["/v1/ppt/generations", "/v1/psd/generations"] {
        for ds in [json!([to]), json!([nho, format!("data:image/jpeg;base64,{to}")])] {
            let than = json!({"prompt": "Ô đỏ", "base64_images": ds});
            let (ma, v) = goi(&st, "POST", duong, Some(&a), than).await;
            assert_eq!(ma, 400, "{duong} {v}");
            assert_eq!(v["error"]["code"], "image_too_many_pixels", "{duong} {v}");
            assert!(v["error"]["message"].as_str().is_some_and(|s| s.contains("vượt giới hạn") && s.contains("điểm ảnh")), "{v}");
        }
    }
    let (ma, v) = goi(&st, "GET", "/v1/editable-file-tasks", Some(&a), Value::Null).await;
    assert_eq!(ma, 200, "{v}");
    assert_eq!(v["items"], json!([]), "{v}");
}

#[tokio::test]
async fn anh_hong_va_anh_qua_nhieu_diem_bi_tu_choi_ngay() {
    let tam = Tam::tao(&[]);
    let [a, ..] = khoa(&tam);
    let st = may(&tam, 0);
    // Vượt trần điểm ảnh trong giới hạn cạnh bị từ chối ngay; giới hạn cạnh kiểm riêng ở mo_anh.
    let than = json!({"prompt": "Ô đỏ", "base64_images": [B64.encode(dau_jpeg(4001, 4000))]});
    let (ma, v) = goi(&st, "POST", "/v1/editable-file-tasks", Some(&a), than).await;
    assert_eq!(ma, 400, "{v}");
    assert_eq!(v["error"]["code"], "image_too_many_pixels", "{v}");
    let hong = b"\x89PNG\r\n\x1a\n";
    let than = json!({"prompt": "Ô đỏ", "base64_images": [B64.encode(hong)]});
    let (ma, v) = goi(&st, "POST", "/v1/editable-file-tasks", Some(&a), than).await;
    assert_eq!(ma, 400, "{v}");
    assert_eq!(v["error"]["code"], "invalid_images", "{v}");
    let (ma, v) = goi(&st, "GET", "/v1/editable-file-tasks", Some(&a), Value::Null).await;
    assert_eq!(ma, 200, "{v}");
    assert_eq!(v["items"], json!([]), "{v}");
}

#[tokio::test]
async fn psd_nhan_anh_nho_hop_le() {
    let tam = Tam::tao(&[]);
    let [a, ..] = khoa(&tam);
    let st = may(&tam, 0);
    let than = json!({"base64_images": [B64.encode(png(&canh(true)))]});
    let (ma, v) = goi(&st, "POST", "/v1/psd/generations", Some(&a), than).await;
    assert_eq!(ma, 200, "{v}");
    let v = cho_xong(&st, &a, v["id"].as_str().expect("mã")).await;
    assert_eq!(v["status"], "success", "{v}");
}

#[tokio::test]
async fn trinh_chieu_co_chu_sua_duoc_va_anh() {
    let tam = Tam::tao(&[]);
    let [a, ..] = khoa(&tam);
    let st = may(&tam, 0);
    let than = json!({"prompt": "An toàn điện", "client_task_id": "bai-1", "base64_images": [B64.encode(png(&canh(true)))]});
    let (ma, v) = goi(&st, "POST", "/v1/ppt/generations", Some(&a), than.clone()).await;
    assert_eq!((ma, v["id"].as_str(), v["status"].as_str(), v["kind"].as_str()), (200, Some("bai-1"), Some("running"), Some("ppt")), "{v}");
    let v = cho_xong(&st, &a, "bai-1").await;
    assert_eq!((v["status"].as_str(), v["can_download"].as_bool(), v["result"]["model"].as_str()), (Some("success"), Some(true), Some("gia/chu")), "{v}");
    // Gửi lại cùng mã thì trả tác vụ cũ.
    assert_eq!(goi(&st, "POST", "/v1/editable-file-tasks", Some(&a), than).await.1["status"], "success");

    let (ma, h, b) = tai(&st, v["result"]["primary_url"].as_str().expect("link")).await;
    assert_eq!((ma, h["x-content-type-options"].to_str().ok()), (200, Some("nosniff")));
    assert!(h["content-disposition"].to_str().is_ok_and(|c| c.starts_with("attachment")));
    let mut z = zip::ZipArchive::new(Cursor::new(b)).expect("zip");
    let ten: Vec<String> = z.file_names().map(|t| t.expect("tên").into_owned()).collect();
    for can in ["ppt/slides/slide3.xml", "ppt/slideLayouts/slideLayout3.xml", "ppt/theme/theme1.xml", "ppt/media/anh1.png", "ppt/media/anh2.png", "ppt/media/anh3.png"] {
        assert!(ten.iter().any(|t| t == can), "{can} {ten:?}");
    }
    let mut doc = |t: &str| std::io::read_to_string(z.by_name(t).expect("có")).expect("chữ");
    // Mọi phần XML phải đọc được và mọi liên kết phải trỏ tới phần có thật.
    for t in ten.iter().filter(|t| t.ends_with(".xml") || t.ends_with(".rels")) {
        let chu = doc(t);
        let cay = roxmltree::Document::parse(&chu).unwrap_or_else(|e| panic!("{t}: {e}"));
        let Some((cha, _)) = t.split_once("_rels/") else { continue };
        for d in cay.descendants().filter_map(|n| n.attribute("Target")) {
            let mut duong: Vec<&str> = cha.split('/').filter(|p| !p.is_empty()).collect();
            for p in d.split('/') {
                if p == ".." { duong.pop(); } else { duong.push(p); }
            }
            assert!(ten.contains(&duong.join("/")), "{t} -> {d}");
        }
    }
    assert!(doc("ppt/slides/slide1.xml").contains("<a:t>An toàn điện &amp; &lt;gas&gt;</a:t>"));
    let s2 = doc("ppt/slides/slide2.xml");
    assert!(s2.contains("type=\"title\"") && s2.contains("<a:t>Khoá van</a:t>") && s2.contains("r:embed=\"rId2\""));
    let (ma, _, b) = tai(&st, v["result"]["zip_url"].as_str().expect("link")).await;
    assert_eq!(ma, 200);
    assert!(zip::ZipArchive::new(Cursor::new(b)).expect("zip").file_names().any(|t| t.is_ok_and(|t| t == "trinh-chieu.pptx")));
}

#[tokio::test]
async fn psd_tach_lop_dung_cho() {
    let tam = Tam::tao(&[]);
    let [a, ..] = khoa(&tam);
    let st = may(&tam, 0);
    let (ma, v) = goi(&st, "POST", "/v1/psd/generations", Some(&a), json!({"prompt": "một ô đỏ"})).await;
    assert_eq!(ma, 200, "{v}");
    let v = cho_xong(&st, &a, v["id"].as_str().expect("mã")).await;
    assert_eq!(v["status"], "success", "{v}");
    let (ma, _, b) = tai(&st, v["result"]["primary_url"].as_str().expect("link")).await;
    assert!(ma == 200 && b.starts_with(b"8BPS\0\x01"));
    let (_, _, b) = tai(&st, v["result"]["zip_url"].as_str().expect("link")).await;
    let mut z = zip::ZipArchive::new(Cursor::new(b)).expect("zip");
    let mut anh = |t: &str| {
        let mut b = Vec::new();
        std::io::Read::read_to_end(&mut z.by_name(t).expect("có"), &mut b).expect("đọc");
        image::load_from_memory(&b).expect("ảnh").into_rgba8()
    };
    assert_eq!(anh("lop/01.png").get_pixel(40, 25), &Rgba([20, 60, 200, 255]), "nền sạch ô đỏ");
    let o = anh("lop/02.png");
    assert!(o.dimensions().0 < 60 && o.pixels().any(|p| p == &Rgba([200, 20, 20, 255])) && o.pixels().any(|p| p[3] == 0));
}

#[tokio::test]
async fn quyen_va_tai_nguyen_cua_nguoi_khac() {
    let tam = Tam::tao(&[]);
    let [a, b, c, d] = khoa(&tam);
    let st = may(&tam, 300);
    let than = json!({"prompt": "x", "client_task_id": "chung"});
    for (pt, duong) in [("POST", "/v1/ppt/generations"), ("POST", "/v1/psd/generations"), ("POST", "/v1/editable-file-tasks"), ("POST", "/v1/search"), ("GET", "/v1/editable-file-tasks"), ("DELETE", "/v1/editable-file-tasks/chung")] {
        assert_eq!(goi(&st, pt, duong, None, than.clone()).await.0, 401, "{pt} {duong}");
        assert_eq!(goi(&st, pt, duong, Some(&d), than.clone()).await.0, 403, "{pt} {duong}");
    }
    // Khoá chỉ có trò chuyện không tiêu được lượt sửa ảnh.
    assert_eq!(goi(&st, "POST", "/v1/psd/generations", Some(&c), than.clone()).await.0, 403);
    assert_eq!(goi(&st, "POST", "/v1/editable-file-tasks", Some(&c), json!({"prompt": "x", "kind": "psd"})).await.0, 403);

    assert_eq!(goi(&st, "POST", "/v1/ppt/generations", Some(&a), than.clone()).await.0, 200);
    assert_eq!(goi(&st, "DELETE", "/v1/editable-file-tasks/chung", Some(&a), Value::Null).await.0, 409, "đang chạy thì chưa xoá");
    // Cùng mã nhưng của người khác: không thấy, không xoá được, và được tạo tác vụ riêng.
    let (_, v) = goi(&st, "GET", "/v1/editable-file-tasks?ids=chung", Some(&b), Value::Null).await;
    assert_eq!(v, json!({"items": [], "missing_ids": ["chung"]}));
    assert_eq!(goi(&st, "DELETE", "/v1/editable-file-tasks/chung", Some(&b), Value::Null).await.0, 404);
    assert_eq!(qt(&st, "GET", "/v1/editable-file-tasks", Value::Null).await.1["items"], json!([]));

    let v = cho_xong(&st, &a, "chung").await;
    let link = v["result"]["primary_url"].as_str().expect("link").to_string();
    assert_eq!(tai(&st, &link).await.0, 200);
    let ma = link.split('/').nth(3).expect("mã").to_string();
    for hong in [link.replace("/ppt/", "/psd/"), link.replace("trinh-chieu.pptx", "tac_vu.json"), link.replace(&ma, &"A".repeat(43)), link.replace(&ma, ".."), link.replace("trinh-chieu.pptx", "..%2Ftac_vu.json")] {
        let (st_, _, b) = tai(&st, &hong).await;
        assert!(st_ == 404 && !String::from_utf8_lossy(&b).contains("kh_0"), "{hong}");
    }
    assert_eq!(goi(&st, "DELETE", "/v1/editable-file-tasks/chung", Some(&a), Value::Null).await, (200, json!({"task_id": "chung", "deleted": true})));
    assert_eq!(tai(&st, &link).await.0, 404);
}

#[tokio::test]
async fn video_nen_theo_tran_dong_thoi_ma_khong_chan_hoi_trang_thai() {
    let tam = Tam::tao(&[]);
    let [a, b, ..] = khoa(&tam);
    let mut st = may(&tam, 0);
    st.cau_hinh.khach_dong_thoi = Some(1);
    st.bo_dem_dong_thoi = may_chu::xac_thuc::BoDemDongThoi::moi(None, Some(1));
    let phim = Arc::new(VideoGia { bat_dau: tokio::sync::Notify::new(), xong: tokio::sync::Notify::new(), hong: false });
    st.nha_cung_cap.dang_ky(phim.clone());
    let (ma, v) = goi(&st, "POST", "/v1/videos", Some(&a), json!({"model": "phim/ve", "prompt": "Ô đỏ"})).await;
    assert_eq!(ma, 200, "{v}");
    let duong = format!("/v1/videos/{}", v["id"].as_str().expect("mã video"));
    tokio::time::timeout(Duration::from_secs(5), phim.bat_dau.notified()).await.expect("đã bắt đầu tạo video");
    let chat = json!({"model": "gia/chu", "messages": [{"role": "user", "content": "Ô đỏ"}]});
    let video = json!({"model": "phim/ve", "prompt": "Ô xanh"});
    let (ma, v) = goi(&st, "POST", "/v1/videos", Some(&a), video.clone()).await;
    assert_eq!((ma, v["error"]["code"].as_str()), (429, Some("too_many_videos")), "{v}");
    // Video chạy nền không giữ chỗ của khoá: vẫn hỏi được trạng thái và trò chuyện.
    let (ma, v) = goi(&st, "GET", &duong, Some(&a), Value::Null).await;
    assert_eq!((ma, v["status"].as_str()), (200, Some("in_progress")), "{v}");
    assert_eq!(goi(&st, "POST", "/v1/chat/completions", Some(&a), chat.clone()).await.0, 200);
    assert_eq!(goi(&st, "POST", "/v1/chat/completions", Some(&b), chat).await.0, 200);
    phim.xong.notify_one();
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let (ma, v) = goi(&st, "GET", &duong, Some(&a), Value::Null).await;
            if ma == 200 && v["status"] == "completed" {
                break;
            }
            assert!(ma == 200 && v["status"] == "in_progress", "{ma} {v}");
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }).await.expect("video xong");
    assert_eq!(goi(&st, "POST", "/v1/videos", Some(&a), video).await.0, 200, "xong rồi thì tạo tiếp được");
}

#[tokio::test]
async fn video_hong_bao_nguyen_nhan_khong_bao_cho() {
    let tam = Tam::tao(&[]);
    let [a, ..] = khoa(&tam);
    let st = may(&tam, 0);
    let phim = Arc::new(VideoGia { bat_dau: tokio::sync::Notify::new(), xong: tokio::sync::Notify::new(), hong: true });
    st.nha_cung_cap.dang_ky(phim);
    let (ma, v) = goi(&st, "POST", "/v1/videos", Some(&a), json!({"model": "phim/ve", "prompt": "Ô đỏ"})).await;
    assert_eq!(ma, 200, "{v}");
    let duong = format!("/v1/videos/{}", v["id"].as_str().expect("mã video"));
    let mut trang_thai = Value::Null;
    for _ in 0..200 {
        let (ma, v) = goi(&st, "GET", &duong, Some(&a), Value::Null).await;
        assert_eq!(ma, 200, "{v}");
        if v["status"] == "failed" {
            trang_thai = v;
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(trang_thai["status"], "failed", "{trang_thai}");
    let (ma, v) = goi(&st, "GET", &format!("{duong}/content"), Some(&a), Value::Null).await;
    assert_eq!(ma, 409, "{v}");
    assert_eq!(v["error"]["code"], "video_failed", "{v}");
    let tin = v["error"]["message"].as_str().expect("nguyên nhân");
    assert!(tin.contains("Nhà cung cấp không trả về tệp video"), "{tin}");
    assert!(!tin.contains("completed"), "{tin}");
}

#[tokio::test]
async fn dau_vao_sai_het_han_va_khoi_dong_lai() {
    let tam = Tam::tao(&[]);
    let [a, ..] = khoa(&tam);
    let st = may(&tam, 0);
    for than in [json!({}), json!({"prompt": "x", "kind": "doc"}), json!({"prompt": "x", "base64_images": ["aGk="]}), json!({"prompt": "x", "base64_images": "x"}), json!({"prompt": "x", "client_task_id": "../x"})] {
        assert_eq!(goi(&st, "POST", "/v1/editable-file-tasks", Some(&a), than.clone()).await.0, 400, "{than}");
    }
    assert_eq!(goi(&st, "GET", "/v1/editable-file-tasks?limit=999", Some(&a), Value::Null).await.0, 400);
    // Ảnh quá nhiều điểm bị từ chối ngay khi nhận, trước khi giải mã: không tạo tác vụ nào.
    let to = B64.encode(png(&RgbaImage::from_pixel(4100, 4100, Rgba([9, 9, 9, 255]))));
    let (ma, v) = goi(&st, "POST", "/v1/psd/generations", Some(&a), json!({"base64_images": [to], "client_task_id": "to"})).await;
    assert_eq!((ma, v["error"]["code"].as_str()), (400, Some("image_too_many_pixels")), "{v}");
    assert_eq!(goi(&st, "GET", "/v1/editable-file-tasks", Some(&a), Value::Null).await.1["items"], json!([]));

    let luc = i64::try_from(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).expect("giờ").as_secs()).expect("số");
    let ghi = |c: &str, tao: i64, tt: &str, tep: Value| {
        let ma = c.repeat(43);
        tam.ghi(&format!("tep_tao/{ma}/tac_vu.json"), &json!({"ma": ma, "id": c, "chu": "khach:kh_0", "loai": "ppt", "trang_thai": tt, "lan_chay": "cu", "tao": tao, "sua": tao, "tep": tep}));
        ma
    };
    let het = ghi("h", luc - 8 * 86_400, "success", json!(["trinh-chieu.pptx", "trinh-chieu.zip"]));
    ghi("d", luc - 60, "running", json!([]));
    assert_eq!(tai(&st, &format!("/files/ppt/{het}/trinh-chieu.pptx")).await.0, 404);
    let (_, v) = goi(&st, "GET", "/v1/editable-file-tasks", Some(&a), Value::Null).await;
    let ds = v["items"].as_array().expect("danh sách");
    assert!(ds.len() == 1 && ds[0]["id"] == "d" && ds[0]["status"] == "error" && ds[0]["error"].as_str().is_some_and(|e| e.contains("khởi động lại")), "{v}");
}
